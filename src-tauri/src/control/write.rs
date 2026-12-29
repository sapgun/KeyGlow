//! Stage 2 write service: plan preview/apply/undo and the direct
//! single-operation writes, over the same `AppState` mutation paths
//! the GUI commands use (config edit -> apply effective profile ->
//! persist, with P3 runtime-revision bumps and P2 stale-epoch
//! checks). Tauri-independent: the IPC layer owns GUI emits, tray
//! refresh, stale-command discard, and the Cat Lock TTL timer thread.
//!
//! Concurrency model: one agent-write lock serializes preview
//! storage, apply, undo, and idempotency. A plan is validated
//! against a config clone at preview; apply re-validates against
//! current state and requires the runtime revision (and safety
//! epoch) to be unchanged since preview, so a GUI edit, an
//! app-rule switch, or an emergency unlock in between conflicts
//! instead of being silently overwritten.
//!
//! Boundaries: there is no operation here for emergency unlock,
//! Cat Lock release, epoch reset, or key injection. Undo restores
//! config/profile fields only; it never touches the safety epoch,
//! never re-pauses or un-pauses automation on its own, and a plan
//! containing `cat_lock.enable` is not undoable at all.

use crate::keyboard::KeyCode;
use crate::profiles::models::{validate_disable_key, validate_remap_rule, AppConfig, RemapRule};
use crate::state::AppState;
use keyglow_protocol::{
    check_safety_invariants, ChangeReceipt, DiffEntry, ErrorCode, InvariantCheck, PlanOperation,
    PlanPreview, StructuredError, PLAN_TTL_SEC,
};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MAX_STORED_PLANS: usize = 64;
const MAX_STORED_CHANGES: usize = 128;

/// Runtime-only agent write bookkeeping. Never persisted: plans and
/// receipts die with the process, like the manual override.
pub struct AgentWriteState {
    plans: HashMap<String, StoredPlan>,
    plan_order: VecDeque<String>,
    changes: HashMap<String, StoredChange>,
    change_order: VecDeque<String>,
    /// request_id -> change_id, for idempotent apply/undo retries.
    request_index: HashMap<String, String>,
    counter: u64,
    /// Bumped whenever the Cat Lock state is set by anything other
    /// than the armed TTL timer itself (GUI toggle, emergency
    /// convergence, a newer agent enable), so a stale timer can
    /// never release a lock it did not arm.
    cat_lock_timer_generation: u64,
}

impl AgentWriteState {
    pub fn new() -> Self {
        Self {
            plans: HashMap::new(),
            plan_order: VecDeque::new(),
            changes: HashMap::new(),
            change_order: VecDeque::new(),
            request_index: HashMap::new(),
            counter: 0,
            cat_lock_timer_generation: 0,
        }
    }

    pub fn invalidate_cat_lock_timer(&mut self) {
        self.cat_lock_timer_generation = self.cat_lock_timer_generation.wrapping_add(1);
    }

    pub fn cat_lock_timer_generation(&self) -> u64 {
        self.cat_lock_timer_generation
    }

    fn next_id(&mut self, prefix: &str) -> String {
        self.counter += 1;
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        format!(
            "{prefix}-{:x}-{}-{}",
            nanos,
            std::process::id(),
            self.counter
        )
    }

    fn store_plan(&mut self, plan_id: String, plan: StoredPlan) {
        self.plans.insert(plan_id.clone(), plan);
        self.plan_order.push_back(plan_id);
        while self.plan_order.len() > MAX_STORED_PLANS {
            if let Some(old) = self.plan_order.pop_front() {
                self.plans.remove(&old);
            }
        }
    }

    fn store_change(&mut self, change: StoredChange) {
        let change_id = change.receipt.change_id.clone();
        if let Some(request_id) = &change.receipt.request_id {
            self.request_index
                .insert(request_id.clone(), change_id.clone());
        }
        self.changes.insert(change_id.clone(), change);
        self.change_order.push_back(change_id);
        while self.change_order.len() > MAX_STORED_CHANGES {
            if let Some(old) = self.change_order.pop_front() {
                if let Some(evicted) = self.changes.remove(&old) {
                    if let Some(request_id) = &evicted.receipt.request_id {
                        self.request_index.remove(request_id);
                    }
                }
            }
        }
    }

    fn receipt_for_request(&self, request_id: &str) -> Option<ChangeReceipt> {
        let change_id = self.request_index.get(request_id)?;
        self.changes.get(change_id).map(|c| c.receipt.clone())
    }
}

impl Default for AgentWriteState {
    fn default() -> Self {
        Self::new()
    }
}

struct StoredPlan {
    /// Operations with profile ids resolved at preview time.
    operations: Vec<PlanOperation>,
    base_revision: u64,
    epoch: u64,
    expires_at: Instant,
}

struct StoredChange {
    receipt: ChangeReceipt,
    undo: Option<UndoSnapshot>,
    undone: bool,
}

/// The fields one change touched, as they were before it. Undo
/// restores exactly these and nothing else.
struct UndoSnapshot {
    /// (profile id, disabled_keys, remappings) before the change.
    profiles: Vec<(String, Vec<String>, Vec<RemapRule>)>,
    /// Selection before the change; `Some` only when the plan had a
    /// profile operation.
    selected_profile: Option<String>,
    manual_override: Option<String>,
}

/// A successful write. The IPC layer uses `cat_lock_ttl` to arm the
/// auto-release timer thread.
pub struct WriteOutcome {
    pub receipt: ChangeReceipt,
    /// (ttl seconds, timer generation) when this write armed a
    /// Cat Lock TTL.
    pub cat_lock_ttl: Option<(u64, u64)>,
}

/// A failed write. `superseded` means an emergency press landed
/// mid-apply: the IPC layer must force safety convergence
/// (`discard_stale_command`) before answering.
pub struct WriteFailure {
    pub error: StructuredError,
    pub superseded: bool,
}

impl From<StructuredError> for WriteFailure {
    fn from(error: StructuredError) -> Self {
        Self {
            error,
            superseded: false,
        }
    }
}

fn validation(message: String) -> StructuredError {
    StructuredError::new(ErrorCode::ValidationFailed, message)
}

fn conflict(message: String) -> StructuredError {
    StructuredError::new(ErrorCode::Conflict, message)
}

/// Result of simulating operations against a config clone.
struct Simulation {
    /// Operations with profile ids resolved.
    operations: Vec<PlanOperation>,
    diff: Vec<DiffEntry>,
    change_count: usize,
    summary: String,
    undoable: bool,
    /// Profiles whose disabled/remap fields the plan touches.
    touched_profiles: Vec<String>,
    has_profile_op: bool,
    has_config_op: bool,
    cat_lock_ttl: Option<u64>,
}

/// Validate and simulate operations against current state without
/// mutating anything. Shared by preview (store the plan) and apply
/// (re-validate, so a plan can never apply against state it was not
/// checked against).
fn simulate(state: &AppState, operations: &[PlanOperation]) -> Result<Simulation, StructuredError> {
    let (effective, manual_override, _reason, safety_paused, _exe, _rev) =
        state.app_profile_status();
    let mut cfg: AppConfig = state.config.lock().clone();
    check_safety_invariants(operations, &cfg.emergency_shortcut.key)?;

    let mut resolved = Vec::with_capacity(operations.len());
    let mut diff = Vec::with_capacity(operations.len());
    let mut touched_profiles: Vec<String> = Vec::new();
    let mut has_profile_op = false;
    let mut has_config_op = false;
    let mut cat_lock_ttl: Option<u64> = None;
    let mut undoable = true;
    // Runtime view that profile operations mutate during simulation.
    let mut sim_selected = cfg.selected_profile.clone();
    let mut sim_override = manual_override.clone();
    let mut sim_paused = safety_paused;
    let mut sim_cat_lock = state.controller.is_cat_locked();

    for (index, operation) in operations.iter().enumerate() {
        let fail = |message: String| validation(format!("operation {index}: {message}"));
        match operation {
            PlanOperation::KeyDisable { profile_id, key } => {
                let profile_id = profile_id.clone().unwrap_or_else(|| effective.clone());
                let profile = cfg
                    .profile(&profile_id)
                    .ok_or_else(|| fail(format!("unknown profile: {profile_id}")))?;
                validate_disable_key(profile, key).map_err(fail)?;
                let was_disabled = profile.disabled_keys.iter().any(|k| k == key);
                if let Some(profile) = cfg.profile_mut(&profile_id) {
                    profile.disabled_keys.retain(|k| k != key);
                    profile.disabled_keys.push(key.clone());
                    profile.disabled_keys.sort();
                    profile.disabled_keys.dedup();
                }
                if !touched_profiles.contains(&profile_id) {
                    touched_profiles.push(profile_id.clone());
                }
                has_config_op = true;
                diff.push(DiffEntry {
                    operation_index: index,
                    op: operation.kind().into(),
                    profile_id: Some(profile_id.clone()),
                    summary: format!("disable {key} on {profile_id}"),
                    before: json!({"disabled": was_disabled}),
                    after: json!({"disabled": true}),
                    changed: !was_disabled,
                });
                resolved.push(PlanOperation::KeyDisable {
                    profile_id: Some(profile_id),
                    key: key.clone(),
                });
            }
            PlanOperation::KeyEnable { profile_id, key } => {
                let profile_id = profile_id.clone().unwrap_or_else(|| effective.clone());
                if KeyCode::from_id(key).is_none() {
                    return Err(fail(format!("unknown key: {key}")));
                }
                let profile = cfg
                    .profile(&profile_id)
                    .ok_or_else(|| fail(format!("unknown profile: {profile_id}")))?;
                let was_disabled = profile.disabled_keys.iter().any(|k| k == key);
                if let Some(profile) = cfg.profile_mut(&profile_id) {
                    profile.disabled_keys.retain(|k| k != key);
                }
                if !touched_profiles.contains(&profile_id) {
                    touched_profiles.push(profile_id.clone());
                }
                has_config_op = true;
                diff.push(DiffEntry {
                    operation_index: index,
                    op: operation.kind().into(),
                    profile_id: Some(profile_id.clone()),
                    summary: format!("enable {key} on {profile_id}"),
                    before: json!({"disabled": was_disabled}),
                    after: json!({"disabled": false}),
                    changed: was_disabled,
                });
                resolved.push(PlanOperation::KeyEnable {
                    profile_id: Some(profile_id),
                    key: key.clone(),
                });
            }
            PlanOperation::RemapSet {
                profile_id,
                from,
                to,
            } => {
                let profile_id = profile_id.clone().unwrap_or_else(|| effective.clone());
                let profile = cfg
                    .profile(&profile_id)
                    .ok_or_else(|| fail(format!("unknown profile: {profile_id}")))?;
                let existing = profile
                    .remappings
                    .iter()
                    .find(|r| &r.from == from)
                    .map(|r| r.to.clone());
                // Replace semantics: validate against the profile
                // without the rule being replaced (same probe pattern
                // as save_macro), so changing a target is one op.
                let mut probe = profile.clone();
                probe.remappings.retain(|r| &r.from != from);
                validate_remap_rule(from, to, &probe).map_err(fail)?;
                if let Some(profile) = cfg.profile_mut(&profile_id) {
                    profile.remappings.retain(|r| &r.from != from);
                    profile.remappings.push(RemapRule {
                        from: from.clone(),
                        to: to.clone(),
                    });
                }
                if !touched_profiles.contains(&profile_id) {
                    touched_profiles.push(profile_id.clone());
                }
                has_config_op = true;
                diff.push(DiffEntry {
                    operation_index: index,
                    op: operation.kind().into(),
                    profile_id: Some(profile_id.clone()),
                    summary: format!("remap {from} -> {to} on {profile_id}"),
                    before: json!({"to": existing}),
                    after: json!({"to": to}),
                    changed: existing.as_deref() != Some(to.as_str()),
                });
                resolved.push(PlanOperation::RemapSet {
                    profile_id: Some(profile_id),
                    from: from.clone(),
                    to: to.clone(),
                });
            }
            PlanOperation::RemapDelete { profile_id, from } => {
                let profile_id = profile_id.clone().unwrap_or_else(|| effective.clone());
                let profile = cfg
                    .profile(&profile_id)
                    .ok_or_else(|| fail(format!("unknown profile: {profile_id}")))?;
                let existing = profile
                    .remappings
                    .iter()
                    .find(|r| &r.from == from)
                    .map(|r| r.to.clone())
                    .ok_or_else(|| fail(format!("unknown remap rule: {from}")))?;
                if let Some(profile) = cfg.profile_mut(&profile_id) {
                    profile.remappings.retain(|r| &r.from != from);
                }
                if !touched_profiles.contains(&profile_id) {
                    touched_profiles.push(profile_id.clone());
                }
                has_config_op = true;
                diff.push(DiffEntry {
                    operation_index: index,
                    op: operation.kind().into(),
                    profile_id: Some(profile_id.clone()),
                    summary: format!("delete remap {from} -> {existing} on {profile_id}"),
                    before: json!({"to": existing}),
                    after: json!({"to": Value::Null}),
                    changed: true,
                });
                resolved.push(PlanOperation::RemapDelete {
                    profile_id: Some(profile_id),
                    from: from.clone(),
                });
            }
            PlanOperation::ProfileActivate { profile_id, mode } => {
                if cfg.profile(profile_id).is_none() {
                    return Err(fail(format!("unknown profile: {profile_id}")));
                }
                let before = json!({
                    "selectedProfileId": sim_selected,
                    "manualOverride": sim_override,
                    "safetyPaused": sim_paused,
                });
                let changed = if mode == "pinned" {
                    let changed =
                        sim_selected != *profile_id || sim_override.as_deref() != Some(profile_id);
                    sim_selected = profile_id.clone();
                    sim_override = Some(profile_id.clone());
                    changed
                } else {
                    // auto: selection becomes the fallback, automation
                    // resumes (override and safety pause cleared,
                    // current app re-evaluated at apply time).
                    let changed =
                        sim_selected != *profile_id || sim_override.is_some() || sim_paused;
                    if sim_paused {
                        // Undo cannot re-pause automation.
                        undoable = false;
                    }
                    sim_selected = profile_id.clone();
                    sim_override = None;
                    sim_paused = false;
                    changed
                };
                cfg.activate_profile(profile_id).map_err(fail)?;
                has_profile_op = true;
                has_config_op = true;
                diff.push(DiffEntry {
                    operation_index: index,
                    op: operation.kind().into(),
                    profile_id: Some(profile_id.clone()),
                    summary: format!("activate profile {profile_id} ({mode})"),
                    before,
                    after: json!({
                        "selectedProfileId": sim_selected,
                        "manualOverride": sim_override,
                        "safetyPaused": sim_paused,
                    }),
                    changed,
                });
                resolved.push(operation.clone());
            }
            PlanOperation::ProfileResumeAuto {} => {
                let before = json!({
                    "manualOverride": sim_override,
                    "safetyPaused": sim_paused,
                });
                let changed = sim_override.is_some() || sim_paused;
                if sim_paused {
                    undoable = false;
                }
                sim_override = None;
                sim_paused = false;
                has_profile_op = true;
                diff.push(DiffEntry {
                    operation_index: index,
                    op: operation.kind().into(),
                    profile_id: None,
                    summary: "resume automatic profile switching".into(),
                    before,
                    after: json!({"manualOverride": Value::Null, "safetyPaused": false}),
                    changed,
                });
                resolved.push(operation.clone());
            }
            PlanOperation::CatLockEnable { ttl_sec } => {
                // One-way latch: a plan containing this is never
                // undoable, even for its other operations. Split the
                // plan if the rest needs undo.
                undoable = false;
                let changed = !sim_cat_lock || ttl_sec.is_some();
                diff.push(DiffEntry {
                    operation_index: index,
                    op: operation.kind().into(),
                    profile_id: None,
                    summary: match ttl_sec {
                        Some(ttl) => format!("enable Cat Lock for {ttl}s"),
                        None => "enable Cat Lock".into(),
                    },
                    before: json!({"catLock": sim_cat_lock}),
                    after: json!({"catLock": true, "ttlSec": ttl_sec}),
                    changed,
                });
                sim_cat_lock = true;
                cat_lock_ttl = *ttl_sec;
                resolved.push(operation.clone());
            }
        }
    }

    let change_count = diff.iter().filter(|d| d.changed).count();
    let summary = diff
        .iter()
        .filter(|d| d.changed)
        .map(|d| d.summary.clone())
        .collect::<Vec<_>>()
        .join("; ");
    let summary = if summary.is_empty() {
        "no changes".to_string()
    } else {
        summary
    };
    Ok(Simulation {
        operations: resolved,
        diff,
        change_count,
        summary,
        undoable,
        touched_profiles,
        has_profile_op,
        has_config_op,
        cat_lock_ttl,
    })
}

fn invariant_checks(state: &AppState) -> Vec<InvariantCheck> {
    let main_key = state.config.lock().emergency_shortcut.key.clone();
    vec![
        InvariantCheck {
            name: "emergency escape keys stay reachable".into(),
            ok: true,
            detail: format!("plan does not disable or remap {main_key} or the backup F12"),
        },
        InvariantCheck {
            name: "one key, one role".into(),
            ok: true,
            detail: "remap/macro/layer/disabled conflicts checked with the GUI validators".into(),
        },
        InvariantCheck {
            name: "no boundary operation".into(),
            ok: true,
            detail: "no emergency unlock, Cat Lock release, epoch reset, or key injection".into(),
        },
    ]
}

/// `plan.preview`: validate + diff, store the plan for apply.
/// Side-effect free apart from the stored plan itself.
pub fn plan_preview(
    state: &AppState,
    operations: &[PlanOperation],
) -> Result<PlanPreview, StructuredError> {
    let simulation = simulate(state, operations)?;
    let base_revision = state.runtime_revision.load(Ordering::SeqCst);
    let epoch = state.safety_epoch();
    let mut writes = state.agent_writes.lock();
    let plan_id = writes.next_id("plan");
    writes.store_plan(
        plan_id.clone(),
        StoredPlan {
            operations: simulation.operations,
            base_revision,
            epoch,
            expires_at: Instant::now() + Duration::from_secs(PLAN_TTL_SEC),
        },
    );
    Ok(PlanPreview {
        plan_id,
        base_revision,
        expires_in_sec: PLAN_TTL_SEC,
        change_count: simulation.change_count,
        diff: simulation.diff,
        invariants: invariant_checks(state),
        undoable: simulation.undoable,
    })
}

fn undo_snapshot(state: &AppState, simulation: &Simulation) -> UndoSnapshot {
    let cfg = state.config.lock();
    let profiles = simulation
        .touched_profiles
        .iter()
        .filter_map(|id| {
            cfg.profile(id)
                .map(|p| (id.clone(), p.disabled_keys.clone(), p.remappings.clone()))
        })
        .collect();
    let (_eff, manual_override, _reason, safety_paused, _exe, _rev) = state.app_profile_status();
    UndoSnapshot {
        profiles,
        selected_profile: if simulation.has_profile_op {
            Some(cfg.selected_profile.clone())
        } else {
            None
        },
        manual_override,
        safety_paused,
    }
}

/// Apply validated operations. Caller holds the agent-write lock.
/// `expected` is (base_revision, epoch) for plan apply; direct
/// writes pass `None` and apply against current state after the
/// same re-validation.
fn apply_operations(
    state: &AppState,
    writes: &mut AgentWriteState,
    operations: &[PlanOperation],
    expected: Option<(u64, u64)>,
    plan_id: Option<String>,
    request_id: Option<String>,
) -> Result<WriteOutcome, WriteFailure> {
    let entered_epoch = state.safety_epoch();
    if let Some((base_revision, epoch)) = expected {
        if epoch != entered_epoch {
            return Err(conflict(
                "an emergency unlock happened since preview; re-preview the plan".into(),
            )
            .into());
        }
        let current = state.runtime_revision.load(Ordering::SeqCst);
        if current != base_revision {
            return Err(conflict(format!(
                "state changed since preview (revision {base_revision} -> {current}); re-preview the plan"
            ))
            .into());
        }
    }
    let base_revision = state.runtime_revision.load(Ordering::SeqCst);
    // Re-validate against current state even for plan apply: the
    // revision check makes this a formality, but a plan must never
    // apply on the strength of a stale simulation alone.
    let simulation = simulate(state, operations)?;
    let undo = if simulation.undoable {
        Some(undo_snapshot(state, &simulation))
    } else {
        None
    };

    // Config mutations, same fields the GUI commands edit.
    {
        let mut cfg = state.config.lock();
        for operation in &simulation.operations {
            match operation {
                PlanOperation::KeyDisable { profile_id, key } => {
                    if let Some(profile) =
                        cfg.profile_mut(profile_id.as_deref().unwrap_or_default())
                    {
                        profile.disabled_keys.retain(|k| k != key);
                        profile.disabled_keys.push(key.clone());
                        profile.disabled_keys.sort();
                        profile.disabled_keys.dedup();
                    }
                }
                PlanOperation::KeyEnable { profile_id, key } => {
                    if let Some(profile) =
                        cfg.profile_mut(profile_id.as_deref().unwrap_or_default())
                    {
                        profile.disabled_keys.retain(|k| k != key);
                    }
                }
                PlanOperation::RemapSet {
                    profile_id,
                    from,
                    to,
                } => {
                    if let Some(profile) =
                        cfg.profile_mut(profile_id.as_deref().unwrap_or_default())
                    {
                        profile.remappings.retain(|r| &r.from != from);
                        profile.remappings.push(RemapRule {
                            from: from.clone(),
                            to: to.clone(),
                        });
                    }
                }
                PlanOperation::RemapDelete { profile_id, from } => {
                    if let Some(profile) =
                        cfg.profile_mut(profile_id.as_deref().unwrap_or_default())
                    {
                        profile.remappings.retain(|r| &r.from != from);
                    }
                }
                PlanOperation::ProfileActivate { profile_id, .. } => {
                    // Validated in simulation; ignore the error path.
                    let _ = cfg.activate_profile(profile_id);
                }
                PlanOperation::ProfileResumeAuto {} | PlanOperation::CatLockEnable { .. } => {}
            }
        }
    }

    // Runtime effects, in operation order for profile/cat-lock ops.
    let mut cat_lock_ttl: Option<(u64, u64)> = None;
    for operation in &simulation.operations {
        match operation {
            PlanOperation::ProfileActivate { profile_id, mode } => {
                if mode == "pinned" {
                    state.set_manual_override(profile_id);
                } else {
                    state.resume_auto();
                }
            }
            PlanOperation::ProfileResumeAuto {} => {
                state.resume_auto();
            }
            PlanOperation::CatLockEnable { .. } => {
                writes.invalidate_cat_lock_timer();
                state.controller.set_cat_lock(true);
                // Same as the GUI command: a running macro would
                // type into the lock, so cancel it cleanly.
                let release = state.controller.cancel_macro();
                if !release.is_empty() {
                    if let Err(err) = crate::keyboard::inject::execute_injections(&release) {
                        tracing::error!(
                            "cat-lock macro cancel failed ({err}); a macro key may stick"
                        );
                    }
                }
                if let Some(ttl) = simulation.cat_lock_ttl {
                    cat_lock_ttl = Some((ttl, writes.cat_lock_timer_generation()));
                }
            }
            _ => {}
        }
    }
    // Re-apply the effective profile's keys/rules/macros/layers when
    // the plan touched them or switched profiles (flush + install,
    // same path as GUI rule CRUD and profile select).
    let effective = state.effective_profile_id();
    if simulation.has_profile_op || simulation.touched_profiles.contains(&effective) {
        state.apply_effective_profile_keys();
    }
    state.bump_runtime_revision();

    if state.safety_epoch() != entered_epoch {
        return Err(WriteFailure {
            error: conflict(
                "an emergency unlock landed during apply; the change was discarded".into(),
            ),
            superseded: true,
        });
    }

    let (persisted, persist_error_kind) = if simulation.has_config_op {
        match state.persist() {
            Ok(()) => (true, None),
            Err(_) => (false, state.persist_state().2),
        }
    } else {
        let (persisted, _err, kind, _rev) = state.persist_state();
        (persisted, kind)
    };
    if state.safety_epoch() != entered_epoch {
        return Err(WriteFailure {
            error: conflict(
                "an emergency unlock landed during apply; the change was discarded".into(),
            ),
            superseded: true,
        });
    }

    let receipt = ChangeReceipt {
        change_id: writes.next_id("change"),
        plan_id,
        request_id,
        undoes_change_id: None,
        base_revision,
        result_revision: state.runtime_revision.load(Ordering::SeqCst),
        summary: simulation.summary.clone(),
        change_count: simulation.change_count,
        undoable: simulation.undoable,
        accepted: true,
        applied: true,
        persisted,
        persist_error_kind,
        applied_at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
    };
    writes.store_change(StoredChange {
        receipt: receipt.clone(),
        undo,
        undone: false,
    });
    tracing::info!("agent change applied: {}", receipt.summary);
    Ok(WriteOutcome {
        receipt,
        cat_lock_ttl,
    })
}

/// `plan.apply`: consume a previewed plan. Idempotent on
/// `request_id`: a retry returns the original receipt instead of
/// applying twice.
pub fn plan_apply(
    state: &AppState,
    plan_id: &str,
    expected_revision: u64,
    request_id: &str,
) -> Result<WriteOutcome, WriteFailure> {
    let mut writes = state.agent_writes.lock();
    if let Some(receipt) = writes.receipt_for_request(request_id) {
        return Ok(WriteOutcome {
            receipt,
            cat_lock_ttl: None,
        });
    }
    let plan = writes.plans.remove(plan_id).ok_or_else(|| {
        StructuredError::new(
            ErrorCode::NotFound,
            format!("unknown plan: {plan_id} (never previewed, expired, or already applied)"),
        )
    })?;
    writes.plan_order.retain(|id| id != plan_id);
    if plan.expires_at < Instant::now() {
        return Err(StructuredError::new(
            ErrorCode::NotFound,
            format!("plan {plan_id} expired; re-preview it"),
        )
        .into());
    }
    if expected_revision != plan.base_revision {
        return Err(conflict(format!(
            "expectedRevision {expected_revision} does not match the plan base revision {}; re-preview the plan",
            plan.base_revision
        ))
        .into());
    }
    apply_operations(
        state,
        &mut writes,
        &plan.operations,
        Some((plan.base_revision, plan.epoch)),
        Some(plan_id.to_string()),
        Some(request_id.to_string()),
    )
}

/// Direct single-operation writes (`profiles.activate`,
/// `profiles.resume_auto`, `cat_lock.enable`): same validation,
/// receipt, and undo machinery as a one-operation plan, applied
/// immediately against current state.
pub fn apply_direct(
    state: &AppState,
    operation: PlanOperation,
    request_id: Option<String>,
) -> Result<WriteOutcome, WriteFailure> {
    let mut writes = state.agent_writes.lock();
    if let Some(request_id) = &request_id {
        if let Some(receipt) = writes.receipt_for_request(request_id) {
            return Ok(WriteOutcome {
                receipt,
                cat_lock_ttl: None,
            });
        }
    }
    apply_operations(state, &mut writes, &[operation], None, None, request_id)
}

/// `change.undo`: restore the fields one change touched, as a new
/// change with its own receipt (itself undoable). Never touches the
/// safety epoch or the Cat Lock latch; a change that cleared a
/// safety pause or enabled Cat Lock is not undoable at all.
pub fn change_undo(
    state: &AppState,
    change_id: &str,
    request_id: Option<String>,
) -> Result<WriteOutcome, WriteFailure> {
    let mut writes = state.agent_writes.lock();
    if let Some(request_id) = &request_id {
        if let Some(receipt) = writes.receipt_for_request(request_id) {
            return Ok(WriteOutcome {
                receipt,
                cat_lock_ttl: None,
            });
        }
    }
    let entered_epoch = state.safety_epoch();
    let base_revision = state.runtime_revision.load(Ordering::SeqCst);

    // Take the snapshot out so the borrow ends before mutation;
    // put it back if validation refuses the undo.
    let (snapshot, original_summary) = {
        let change = writes.changes.get_mut(change_id).ok_or_else(|| {
            StructuredError::new(
                ErrorCode::NotFound,
                format!("unknown change: {change_id} (receipts are runtime-only)"),
            )
        })?;
        if change.undone {
            return Err(conflict(format!("change {change_id} was already undone")).into());
        }
        if !change.receipt.undoable || change.undo.is_none() {
            return Err(validation(format!(
                "change {change_id} is not undoable (Cat Lock enable and safety-pause resume are one-way)"
            ))
            .into());
        }
        (
            change.undo.take().expect("checked above"),
            change.receipt.summary.clone(),
        )
    };

    // Validate the restore against current macros/layers: a key that
    // gained a role since the change cannot go back to disabled.
    let restore_check = (|| -> Result<(), StructuredError> {
        let cfg = state.config.lock();
        for (profile_id, disabled_keys, remappings) in &snapshot.profiles {
            let profile = cfg.profile(profile_id).ok_or_else(|| {
                validation(format!(
                    "profile {profile_id} no longer exists; undo refused"
                ))
            })?;
            let mut probe = profile.clone();
            probe.disabled_keys = disabled_keys.clone();
            probe.remappings = remappings.clone();
            for key in disabled_keys {
                validate_disable_key(&probe, key).map_err(validation)?;
            }
            for rule in remappings {
                let mut rule_probe = probe.clone();
                rule_probe.remappings.retain(|r| r.from != rule.from);
                validate_remap_rule(&rule.from, &rule.to, &rule_probe).map_err(validation)?;
            }
        }
        if let Some(selected) = &snapshot.selected_profile {
            if cfg.profile(selected).is_none() {
                return Err(validation(format!(
                    "profile {selected} no longer exists; undo refused"
                )));
            }
        }
        Ok(())
    })();
    if let Err(error) = restore_check {
        if let Some(change) = writes.changes.get_mut(change_id) {
            change.undo = Some(snapshot);
        }
        return Err(error.into());
    }

    // Snapshot the current fields so the undo itself is undoable.
    let redo = {
        let cfg = state.config.lock();
        let profiles = snapshot
            .profiles
            .iter()
            .filter_map(|(id, _, _)| {
                cfg.profile(id)
                    .map(|p| (id.clone(), p.disabled_keys.clone(), p.remappings.clone()))
            })
            .collect();
        let (_eff, manual_override, _reason, safety_paused, _exe, _rev) =
            state.app_profile_status();
        UndoSnapshot {
            profiles,
            selected_profile: snapshot
                .selected_profile
                .as_ref()
                .map(|_| cfg.selected_profile.clone()),
            manual_override,
            safety_paused,
        }
    };

    {
        let mut cfg = state.config.lock();
        for (profile_id, disabled_keys, remappings) in &snapshot.profiles {
            if let Some(profile) = cfg.profile_mut(profile_id) {
                profile.disabled_keys = disabled_keys.clone();
                profile.remappings = remappings.clone();
            }
        }
        if let Some(selected) = &snapshot.selected_profile {
            let _ = cfg.activate_profile(selected);
        }
    }

    // Runtime selection restore. While automation is safety-paused,
    // undo must not defeat the pause: config selection is restored
    // but the effective profile stays Default until an explicit
    // resume, exactly like a GUI edit during the pause.
    let (_eff, _manual, _reason, safety_paused_now, _exe, _rev) = state.app_profile_status();
    if snapshot.selected_profile.is_some() && !safety_paused_now {
        match &snapshot.manual_override {
            Some(id) => {
                state.set_manual_override(id);
            }
            None => {
                state.resume_auto();
            }
        }
    }
    let effective = state.effective_profile_id();
    if snapshot.selected_profile.is_some()
        || snapshot.profiles.iter().any(|(id, _, _)| *id == effective)
    {
        state.apply_effective_profile_keys();
    }
    state.bump_runtime_revision();

    if state.safety_epoch() != entered_epoch {
        return Err(WriteFailure {
            error: conflict(
                "an emergency unlock landed during undo; the undo was discarded".into(),
            ),
            superseded: true,
        });
    }
    let (persisted, persist_error_kind) = match state.persist() {
        Ok(()) => (true, None),
        Err(_) => (false, state.persist_state().2),
    };
    if state.safety_epoch() != entered_epoch {
        return Err(WriteFailure {
            error: conflict(
                "an emergency unlock landed during undo; the undo was discarded".into(),
            ),
            superseded: true,
        });
    }

    if let Some(change) = writes.changes.get_mut(change_id) {
        change.undone = true;
    }
    let receipt = ChangeReceipt {
        change_id: writes.next_id("change"),
        plan_id: None,
        request_id,
        undoes_change_id: Some(change_id.to_string()),
        base_revision,
        result_revision: state.runtime_revision.load(Ordering::SeqCst),
        summary: format!("undo: {original_summary}"),
        change_count: snapshot.profiles.len() + usize::from(snapshot.selected_profile.is_some()),
        undoable: true,
        accepted: true,
        applied: true,
        persisted,
        persist_error_kind,
        applied_at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
    };
    writes.store_change(StoredChange {
        receipt: receipt.clone(),
        undo: Some(redo),
        undone: false,
    });
    tracing::info!("agent change undone: {}", receipt.summary);
    Ok(WriteOutcome {
        receipt,
        cat_lock_ttl: None,
    })
}

/// Cat Lock TTL expiry, called by the IPC timer thread. Releases
/// the lock only if this timer is still the armed generation; a
/// GUI toggle, emergency convergence, or newer agent enable bumps
/// the generation and turns this into a no-op. Returns true when
/// the lock was released (the caller emits GUI events).
pub fn expire_cat_lock(state: &AppState, generation: u64) -> bool {
    let mut writes = state.agent_writes.lock();
    if writes.cat_lock_timer_generation() != generation {
        return false;
    }
    if !state.controller.is_cat_locked() {
        return false;
    }
    writes.invalidate_cat_lock_timer();
    drop(writes);
    state.controller.set_cat_lock(false);
    state.bump_runtime_revision();
    tracing::info!("cat lock TTL expired; released");
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keyboard::devices::DeviceState;
    use crate::keyboard::engine::KeyboardController;
    use crate::keyboard::{FilterEngine, SafetyState};
    use crate::profiles::app_profiles::AppProfileRuntime;
    use crate::profiles::models::DEFAULT_PROFILE_ID;
    use crate::profiles::{LayerDef, MacroDef};
    use parking_lot::Mutex;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, AtomicU64};
    use std::sync::Arc;

    struct TestController {
        engine: Mutex<FilterEngine>,
    }

    impl KeyboardController for TestController {
        fn set_emergency_shortcut(
            &self,
            shortcut: &crate::keyboard::shortcut::EmergencyShortcut,
        ) -> Result<(), String> {
            self.engine.lock().set_emergency_shortcut(shortcut)
        }
        fn enable_key(&self, key: KeyCode) {
            self.engine.lock().enable_key(key);
        }
        fn disable_key(&self, key: KeyCode) {
            self.engine.lock().disable_key(key);
        }
        fn enable_all(&self) -> Vec<crate::keyboard::InjectAction> {
            self.engine.lock().enable_all()
        }
        fn is_enabled(&self, key: KeyCode) -> bool {
            self.engine.lock().is_enabled(key)
        }
        fn set_disabled_keys(&self, keys: &[KeyCode]) -> Vec<crate::keyboard::InjectAction> {
            self.engine.lock().set_disabled_keys(keys)
        }
        fn disabled_keys(&self) -> Vec<KeyCode> {
            self.engine.lock().disabled_keys()
        }
        fn set_cat_lock(&self, locked: bool) {
            self.engine.lock().set_cat_lock(locked);
        }
        fn is_cat_locked(&self) -> bool {
            self.engine.lock().is_cat_locked()
        }
        fn pressed_keys(&self) -> Vec<KeyCode> {
            self.engine.lock().pressed_keys()
        }
        fn event_sequence(&self) -> u64 {
            self.engine.lock().event_sequence()
        }
        fn set_remap_rules(
            &self,
            rules: &[(KeyCode, KeyCode)],
        ) -> Vec<crate::keyboard::InjectAction> {
            self.engine.lock().set_remap_rules(rules)
        }
        fn flush_remaps(&self) -> Vec<crate::keyboard::InjectAction> {
            self.engine.lock().flush_remaps()
        }
        fn set_macros(&self, defs: &[MacroDef]) -> Vec<crate::keyboard::InjectAction> {
            self.engine.lock().set_macros(defs)
        }
        fn set_layers(&self, defs: &[LayerDef]) -> Vec<crate::keyboard::InjectAction> {
            self.engine.lock().set_layers(defs)
        }
        fn macro_tick_execute(&self, now_ms: u64) -> (bool, Option<u64>) {
            let mut engine = self.engine.lock();
            let _ = engine.macro_tick(now_ms);
            (engine.macro_running(), engine.macro_next_due_ms())
        }
        fn active_layer_id(&self) -> Option<String> {
            self.engine.lock().active_layer_id()
        }
        fn cancel_macro(&self) -> Vec<crate::keyboard::InjectAction> {
            self.engine.lock().macro_cancel()
        }
    }

    fn test_state(tag: &str) -> (AppState, PathBuf) {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("keyglow-write-test-{tag}-{stamp}"));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        let state = AppState {
            controller: Arc::new(TestController {
                engine: Mutex::new(FilterEngine::new()),
            }),
            config: Mutex::new(AppConfig::default()),
            config_path: path.clone(),
            hook_active: AtomicBool::new(false),
            hook_error: Mutex::new(None),
            shutdown: Arc::new(|| {}),
            safety: Arc::new(SafetyState::new()),
            persist_lock: Mutex::new(()),
            persisted_revision: AtomicU64::new(0),
            runtime_revision: AtomicU64::new(0),
            persist_error: Mutex::new(None),
            persist_error_kind: Mutex::new(None),
            app_profiles: Mutex::new(AppProfileRuntime::new(DEFAULT_PROFILE_ID)),
            devices: Mutex::new(DeviceState::new()),
            agent_writes: Mutex::new(AgentWriteState::new()),
        };
        (state, dir)
    }

    fn ops(value: Value) -> Vec<PlanOperation> {
        keyglow_protocol::parse_operations(&value).unwrap()
    }

    #[test]
    fn preview_is_side_effect_free_and_apply_persists() {
        let (state, dir) = test_state("preview-apply");
        let preview = plan_preview(
            &state,
            &ops(json!([
                {"op": "key.disable", "profileId": "gaming", "key": "CapsLock"},
                {"op": "remap.set", "profileId": "gaming", "from": "KeyA", "to": "KeyB"}
            ])),
        )
        .unwrap();
        assert_eq!(preview.change_count, 2);
        assert!(preview.undoable);
        // Nothing applied yet.
        assert!(state
            .config
            .lock()
            .profile("gaming")
            .unwrap()
            .disabled_keys
            .iter()
            .all(|k| k != "CapsLock"));

        let outcome = plan_apply(&state, &preview.plan_id, preview.base_revision, "req-1")
            .map_err(|f| f.error)
            .unwrap();
        assert!(outcome.receipt.accepted);
        assert!(outcome.receipt.applied);
        assert!(outcome.receipt.persisted);
        assert!(outcome.receipt.undoable);
        assert!(outcome.receipt.result_revision > outcome.receipt.base_revision);
        let gaming = state.config.lock().profile("gaming").unwrap().clone();
        assert!(gaming.disabled_keys.contains(&"CapsLock".to_string()));
        assert_eq!(gaming.remappings.len(), 1);
        // On disk too.
        let raw = std::fs::read_to_string(dir.join("settings.json")).unwrap();
        assert!(raw.contains("CapsLock"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_is_idempotent_on_request_id() {
        let (state, dir) = test_state("idempotent");
        let preview = plan_preview(
            &state,
            &ops(json!([{"op": "key.disable", "key": "MetaLeft"}])),
        )
        .unwrap();
        let first = plan_apply(&state, &preview.plan_id, preview.base_revision, "req-x")
            .map_err(|f| f.error)
            .unwrap();
        // Retry with the same request id (plan already consumed):
        // the original receipt comes back, nothing re-applies.
        let retry = plan_apply(&state, &preview.plan_id, preview.base_revision, "req-x")
            .map_err(|f| f.error)
            .unwrap();
        assert_eq!(retry.receipt.change_id, first.receipt.change_id);
        assert_eq!(retry.receipt.result_revision, first.receipt.result_revision);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_conflicts_when_state_moved_since_preview() {
        let (state, dir) = test_state("conflict");
        let preview = plan_preview(
            &state,
            &ops(json!([{"op": "key.disable", "key": "MetaLeft"}])),
        )
        .unwrap();
        // A GUI-side mutation bumps the runtime revision.
        state.bump_runtime_revision();
        let err = plan_apply(&state, &preview.plan_id, preview.base_revision, "req-c")
            .err()
            .expect("must conflict")
            .error;
        assert_eq!(err.code, ErrorCode::Conflict);
        assert_eq!(err.code.exit_code(), 2);
        // Wrong expected revision also conflicts.
        let preview2 = plan_preview(
            &state,
            &ops(json!([{"op": "key.disable", "key": "MetaRight"}])),
        )
        .unwrap();
        let err = plan_apply(
            &state,
            &preview2.plan_id,
            preview2.base_revision + 9,
            "req-d",
        )
        .err()
        .expect("must conflict")
        .error;
        assert_eq!(err.code, ErrorCode::Conflict);
        // Unknown plan is not_found.
        let err = plan_apply(&state, "plan-nope", 0, "req-e")
            .err()
            .expect("must be not found")
            .error;
        assert_eq!(err.code, ErrorCode::NotFound);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn preview_rejects_invariant_and_rule_violations() {
        let (state, dir) = test_state("reject");
        // Emergency main key is F12 by default; backup is also F12.
        let err =
            plan_preview(&state, &ops(json!([{"op": "key.disable", "key": "F12"}]))).unwrap_err();
        assert_eq!(err.code, ErrorCode::ValidationFailed);
        // Unknown profile / key.
        assert_eq!(
            plan_preview(
                &state,
                &ops(json!([{"op": "key.disable", "profileId": "nope", "key": "KeyA"}]))
            )
            .unwrap_err()
            .code,
            ErrorCode::ValidationFailed
        );
        assert_eq!(
            plan_preview(
                &state,
                &ops(json!([{"op": "key.disable", "key": "NotAKey"}]))
            )
            .unwrap_err()
            .code,
            ErrorCode::ValidationFailed
        );
        // One key, one role: disable then remap the same key in one
        // plan fails at the remap (sequential simulation).
        assert_eq!(
            plan_preview(
                &state,
                &ops(json!([
                    {"op": "key.disable", "key": "KeyA"},
                    {"op": "remap.set", "from": "KeyA", "to": "KeyB"}
                ]))
            )
            .unwrap_err()
            .code,
            ErrorCode::ValidationFailed
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn undo_restores_touched_fields_only() {
        let (state, dir) = test_state("undo");
        let preview = plan_preview(
            &state,
            &ops(json!([
                {"op": "key.disable", "profileId": "gaming", "key": "CapsLock"},
                {"op": "remap.set", "profileId": "gaming", "from": "KeyA", "to": "KeyB"}
            ])),
        )
        .unwrap();
        let applied = plan_apply(&state, &preview.plan_id, preview.base_revision, "req-u")
            .map_err(|f| f.error)
            .unwrap();
        // A later unrelated edit on another profile must survive undo.
        state
            .config
            .lock()
            .profile_mut("coding")
            .unwrap()
            .disabled_keys
            .push("KeyZ".into());

        let undone = change_undo(&state, &applied.receipt.change_id, None)
            .map_err(|f| f.error)
            .unwrap();
        assert_eq!(
            undone.receipt.undoes_change_id.as_deref(),
            Some(applied.receipt.change_id.as_str())
        );
        let cfg = state.config.lock();
        let gaming = cfg.profile("gaming").unwrap();
        assert!(!gaming.disabled_keys.contains(&"CapsLock".to_string()));
        assert!(gaming.remappings.is_empty());
        assert!(cfg
            .profile("coding")
            .unwrap()
            .disabled_keys
            .contains(&"KeyZ".to_string()));
        drop(cfg);
        // Second undo of the same change conflicts.
        let err = change_undo(&state, &applied.receipt.change_id, None)
            .err()
            .expect("already undone")
            .error;
        assert_eq!(err.code, ErrorCode::Conflict);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cat_lock_enable_is_not_undoable_and_ttl_expires() {
        let (state, dir) = test_state("catlock");
        let outcome = apply_direct(
            &state,
            PlanOperation::CatLockEnable { ttl_sec: Some(60) },
            None,
        )
        .map_err(|f| f.error)
        .unwrap();
        assert!(!outcome.receipt.undoable);
        assert!(state.controller.is_cat_locked());
        let (ttl, generation) = outcome.cat_lock_ttl.expect("ttl armed");
        assert_eq!(ttl, 60);
        // Undo refused.
        let err = change_undo(&state, &outcome.receipt.change_id, None)
            .err()
            .expect("not undoable")
            .error;
        assert_eq!(err.code, ErrorCode::ValidationFailed);
        // Timer expiry releases.
        assert!(expire_cat_lock(&state, generation));
        assert!(!state.controller.is_cat_locked());
        // A stale generation does nothing.
        state.controller.set_cat_lock(true);
        assert!(!expire_cat_lock(&state, generation));
        assert!(state.controller.is_cat_locked());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn profile_activate_pinned_and_resume_auto() {
        let (state, dir) = test_state("profile");
        let outcome = apply_direct(
            &state,
            PlanOperation::ProfileActivate {
                profile_id: "gaming".into(),
                mode: "pinned".into(),
            },
            None,
        )
        .map_err(|f| f.error)
        .unwrap();
        assert_eq!(state.effective_profile_id(), "gaming");
        assert_eq!(state.config.lock().selected_profile, "gaming");
        assert_eq!(
            state.app_profile_status().1.as_deref(),
            Some("gaming"),
            "pinned sets the manual override"
        );
        // Undo restores selection and clears the override.
        change_undo(&state, &outcome.receipt.change_id, None)
            .map_err(|f| f.error)
            .unwrap();
        assert_eq!(state.config.lock().selected_profile, "default");
        assert_eq!(state.app_profile_status().1, None);

        // resume_auto after a pin clears the override.
        apply_direct(
            &state,
            PlanOperation::ProfileActivate {
                profile_id: "coding".into(),
                mode: "pinned".into(),
            },
            None,
        )
        .map_err(|f| f.error)
        .unwrap();
        apply_direct(&state, PlanOperation::ProfileResumeAuto {}, None)
            .map_err(|f| f.error)
            .unwrap();
        assert_eq!(state.app_profile_status().1, None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
