//! KeyGlow agent-native control protocol, version 1 (stage 2: writes).
//!
//! This crate is the single contract shared by the KeyGlow app (named-pipe
//! server), `keyglow-cli`, and later adapters (MCP). It carries no state
//! and no I/O: only the wire types, the method/capability tables, the
//! structured error vocabulary, and the pure plan validation that does
//! not need app state. See `docs/AGENT-NATIVE.md`.
//!
//! Safety boundary, by construction:
//! - Stage 2 adds validated writes (plan preview/apply/undo, profile
//!   activation, Cat Lock enable-only). There is still no method or
//!   plan operation for emergency unlock, Cat Lock release, epoch
//!   reset, or arbitrary key injection, under any name; boundary names
//!   return `forbidden`, and adding such a method is a protocol-major
//!   change.
//! - Event and device payloads carry state metadata only. No keystroke,
//!   scan-code, or last-pressed-key field exists in any type here; a
//!   schema test pins that.
//! - Fields are additive-only within v1. Unknown fields must be ignored
//!   by both sides.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Wire protocol major version. Carried in every envelope (`v`) and in
/// the pipe name, so a mismatched client fails before any command runs.
pub const PROTOCOL_VERSION: u32 = 1;

/// Maximum NDJSON frame size accepted by either side (64 KiB). Larger
/// frames are a protocol error, never a reason to allocate unboundedly.
pub const MAX_FRAME_BYTES: usize = 64 * 1024;

/// Named-pipe path for one interactive session. The session id keeps
/// fast-user-switching sessions apart; the pipe DACL (owner SID only)
/// and `PIPE_REJECT_REMOTE_CLIENTS` do the actual access control.
pub fn pipe_name_for_session(session_id: u32) -> String {
    format!(r"\\.\pipe\KeyGlow.v{PROTOCOL_VERSION}.{session_id}")
}

/// Methods served in stage 2. `hello` must be the first request on a
/// connection; `events.subscribe` turns the connection into an event
/// stream after its response. Writes go through plan preview/apply
/// (or the single-operation direct methods, which share the same
/// validation, receipt, and undo machinery server-side).
pub const METHODS: &[&str] = &[
    "hello",
    "capabilities",
    "status",
    "devices.list",
    "doctor",
    "schema.get",
    "events.subscribe",
    "plan.preview",
    "plan.apply",
    "change.undo",
    "profiles.activate",
    "profiles.resume_auto",
    "cat_lock.enable",
];

/// Plan operation vocabulary (stage 2). Macro and layer operations do
/// not exist yet and return `unknown_operation`; boundary operations
/// (emergency unlock, Cat Lock release, key injection) return
/// `forbidden` under any name.
pub const OPERATIONS: &[&str] = &[
    "key.disable",
    "key.enable",
    "remap.set",
    "remap.delete",
    "profile.activate",
    "profile.resume_auto",
    "cat_lock.enable",
];

/// Boundary names advertised in capabilities so an agent learns the
/// boundary is deliberate. This is a representative list, not the
/// matcher: `is_forbidden_method` / `is_forbidden_operation` decide.
pub const FORBIDDEN: &[&str] = &[
    "emergency.unlock",
    "cat_lock.disable",
    "cat_lock.release",
    "epoch.reset",
    "keys.inject",
    "send_input",
];

/// Feature flags advertised in the hello handshake. Additive-only.
/// (`read_only` was advertised in stage 1 and is gone in stage 2:
/// its absence is how a client detects the write surface.)
pub const FEATURES: &[&str] = &["events", "doctor", "schema", "write", "plans", "undo"];

/// How long a previewed plan stays applicable, in seconds.
pub const PLAN_TTL_SEC: u64 = 300;

/// Upper bound for `cat_lock.enable` TTL, in seconds (1 hour). A TTL
/// lock always expires on its own; the physical emergency chord and
/// the GUI button can release it sooner, and nothing can extend it
/// past this cap in one operation.
pub const CAT_LOCK_TTL_MAX_SEC: u64 = 3600;

/// Maximum operations in one plan. Plans are reviewable units, not
/// bulk imports; the frame cap already bounds the wire size.
pub const MAX_PLAN_OPERATIONS: usize = 64;

/// Event type vocabulary. State metadata only; see module docs.
pub mod event_type {
    pub const SNAPSHOT: &str = "snapshot";
    pub const STATE_CHANGED: &str = "state_changed";
    pub const PROFILE_CHANGED: &str = "profile_changed";
    pub const LAYER_CHANGED: &str = "layer_changed";
    pub const CAT_LOCK_CHANGED: &str = "cat_lock_changed";
    pub const DEVICE_CHANGED: &str = "device_changed";
    pub const HOOK_STATUS_CHANGED: &str = "hook_status_changed";
    pub const EMERGENCY_EPOCH_BUMPED: &str = "emergency_epoch_bumped";
    pub const RESYNC_REQUIRED: &str = "resync_required";
    pub const HEARTBEAT: &str = "heartbeat";
}

/// One client request (one NDJSON line).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub v: u32,
    /// Client-chosen correlation id, echoed in the response.
    pub id: u64,
    pub method: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub params: Value,
}

impl Request {
    pub fn new(id: u64, method: &str) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            id,
            method: method.to_string(),
            params: Value::Null,
        }
    }

    pub fn with_params(id: u64, method: &str, params: Value) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            id,
            method: method.to_string(),
            params,
        }
    }
}

/// One server response (one NDJSON line). Exactly one of `result` /
/// `error` is present, selected by `ok`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub v: u32,
    pub id: u64,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<StructuredError>,
}

impl Response {
    pub fn ok(id: u64, result: Value) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            id,
            ok: true,
            result: Some(result),
            error: None,
        }
    }

    pub fn err(id: u64, error: StructuredError) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            id,
            ok: false,
            result: None,
            error: Some(error),
        }
    }
}

/// Stable machine-readable error codes. Agents branch on `code`, never
/// on `message` text. Additive-only within v1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// Malformed frame, bad params, or a frame over the size cap.
    InvalidRequest,
    /// Method not in the v1 table.
    UnknownMethod,
    /// The request names a boundary the protocol never crosses
    /// (emergency unlock, Cat Lock release, key injection).
    Forbidden,
    /// Client protocol major differs from the server's.
    VersionMismatch,
    /// Client-side only: the pipe does not exist (app not running in
    /// this session). Never sent by the server.
    AppNotRunning,
    /// Optimistic-concurrency failure: the runtime revision moved
    /// since preview (or an emergency unlock landed), so the plan no
    /// longer describes the current state. Re-preview and retry.
    Conflict,
    /// A plan operation kind that does not exist in this stage
    /// (for example macro or layer operations).
    UnknownOperation,
    /// The plan or operation failed validation against current state
    /// (unknown profile/key, rule conflict, safety invariant).
    ValidationFailed,
    /// The named plan or change does not exist (unknown, expired, or
    /// already consumed).
    NotFound,
    /// Server-side failure that is not the caller's fault.
    Internal,
}

impl ErrorCode {
    pub fn as_str(&self) -> &'static str {
        match self {
            ErrorCode::InvalidRequest => "invalid_request",
            ErrorCode::UnknownMethod => "unknown_method",
            ErrorCode::Forbidden => "forbidden",
            ErrorCode::VersionMismatch => "version_mismatch",
            ErrorCode::AppNotRunning => "app_not_running",
            ErrorCode::Conflict => "conflict",
            ErrorCode::UnknownOperation => "unknown_operation",
            ErrorCode::ValidationFailed => "validation_failed",
            ErrorCode::NotFound => "not_found",
            ErrorCode::Internal => "internal",
        }
    }

    /// CLI exit code for this error (docs/AGENT-NATIVE.md):
    /// 2 usage/validation, 3 boundary refusal, 4 app not running,
    /// 1 anything else.
    pub fn exit_code(&self) -> i32 {
        match self {
            ErrorCode::InvalidRequest
            | ErrorCode::VersionMismatch
            | ErrorCode::Conflict
            | ErrorCode::UnknownOperation
            | ErrorCode::ValidationFailed
            | ErrorCode::NotFound => 2,
            ErrorCode::UnknownMethod | ErrorCode::Forbidden => 3,
            ErrorCode::AppNotRunning => 4,
            ErrorCode::Internal => 1,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StructuredError {
    pub code: ErrorCode,
    pub message: String,
}

impl StructuredError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

/// Hello handshake result / `capabilities` result.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    pub protocol_version: u32,
    pub server_version: String,
    pub methods: Vec<String>,
    pub features: Vec<String>,
    pub max_frame_bytes: usize,
    /// Plan operation vocabulary (stage 2). Empty from a stage-1
    /// server; defaulted so older payloads still parse.
    #[serde(default)]
    pub operations: Vec<String>,
    /// Representative boundary names that always return `forbidden`.
    #[serde(default)]
    pub forbidden: Vec<String>,
    /// Plan preview lifetime in seconds (stage 2).
    #[serde(default)]
    pub plan_ttl_sec: u64,
    /// Cat Lock TTL cap in seconds (stage 2).
    #[serde(default)]
    pub cat_lock_ttl_max_sec: u64,
}

impl Capabilities {
    pub fn current(server_version: &str) -> Self {
        Self {
            protocol_version: PROTOCOL_VERSION,
            server_version: server_version.to_string(),
            methods: METHODS.iter().map(|m| m.to_string()).collect(),
            features: FEATURES.iter().map(|f| f.to_string()).collect(),
            max_frame_bytes: MAX_FRAME_BYTES,
            operations: OPERATIONS.iter().map(|o| o.to_string()).collect(),
            forbidden: FORBIDDEN.iter().map(|f| f.to_string()).collect(),
            plan_ttl_sec: PLAN_TTL_SEC,
            cat_lock_ttl_max_sec: CAT_LOCK_TTL_MAX_SEC,
        }
    }
}

/// One streamed event (one NDJSON line after `events.subscribe`).
/// `seq` is monotonic per server instance; `epoch`/`revision` are the
/// P3 ordering stamp (safety epoch, runtime revision) at publish time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub v: u32,
    pub seq: u64,
    pub epoch: u64,
    pub revision: u64,
    #[serde(rename = "type")]
    pub event_type: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub data: Value,
}

impl Event {
    pub fn new(seq: u64, epoch: u64, revision: u64, event_type: &str, data: Value) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            seq,
            epoch,
            revision,
            event_type: event_type.to_string(),
            data,
        }
    }
}

/// Summary of one profile. Counts only: the full rule bodies stay in
/// settings.json (stage 2 adds validated read/write of rules).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileSummary {
    pub id: String,
    pub name: String,
    pub layout: String,
    pub builtin: bool,
    /// True for the profile actually filtering keys right now.
    pub effective: bool,
    pub disabled_key_count: usize,
    pub remap_count: usize,
    pub macro_count: usize,
    pub layer_count: usize,
}

/// `status` result: the runtime state an agent needs to reason about
/// what the keyboard is doing, without any keystroke data.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StateSnapshot {
    pub hook_active: bool,
    pub hook_error: Option<String>,
    pub layout_id: String,
    /// Profile actually filtering keys now (may differ from selected).
    pub effective_profile_id: String,
    /// Persisted manual selection.
    pub selected_profile_id: String,
    /// Why the effective profile was chosen: manual | app-rule |
    /// default | safety-paused.
    pub match_reason: String,
    pub manual_override: Option<String>,
    pub safety_paused: bool,
    /// Foreground executable file name only (never a full path).
    pub foreground_exe: Option<String>,
    pub auto_profile_enabled: bool,
    pub cat_lock: bool,
    pub active_layer_id: Option<String>,
    pub disabled_key_count: usize,
    pub profiles: Vec<ProfileSummary>,
    /// Whether on-disk settings match the in-memory config.
    pub persisted: bool,
    pub persist_error_kind: Option<String>,
    /// Successful disk writes so far (distinct from runtime revision).
    pub config_revision: u64,
    pub safety_epoch: u64,
    pub runtime_revision: u64,
    pub device_count: usize,
    pub devices_available: bool,
}

/// One observed keyboard. Deliberately has no last-key or last-seen
/// field: input attribution timing is keystroke-adjacent data and
/// stays inside the app (docs/AGENT-NATIVE.md).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInfo {
    /// Device interface path (stable identity).
    pub id: String,
    pub name: String,
    pub vendor_id: Option<u16>,
    pub product_id: Option<u16>,
    pub keys_total: Option<u32>,
    /// Whether this device has produced input since app start. This is
    /// how phantom enumeration entries are told from real keyboards.
    pub has_input: bool,
}

/// `devices.list` result.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceList {
    pub available: bool,
    pub error: Option<String>,
    pub devices: Vec<DeviceInfo>,
    pub safety_epoch: u64,
    pub runtime_revision: u64,
}

/// One recent state-meta change, for `doctor`. Types and stamps only.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentChange {
    pub seq: u64,
    #[serde(rename = "type")]
    pub event_type: String,
    pub epoch: u64,
    pub revision: u64,
}

/// One doctor check line. `evidence` separates what was directly
/// observed from what is inferred, so an agent never over-claims
/// (for example: hook thread alive is observed; Windows silently
/// removing the hook is not detectable from userspace).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DoctorCheck {
    pub name: String,
    /// ok | warn | error
    pub status: String,
    /// observed | inferred
    pub evidence: String,
    pub detail: String,
}

/// `doctor` result: no-keylog diagnostics.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DoctorReport {
    pub server_version: String,
    pub protocol_version: u32,
    pub hook_active: bool,
    pub hook_error: Option<String>,
    pub effective_profile_id: String,
    pub selected_profile_id: String,
    pub match_reason: String,
    pub safety_paused: bool,
    pub manual_override: Option<String>,
    pub foreground_exe: Option<String>,
    pub cat_lock: bool,
    pub active_layer_id: Option<String>,
    pub safety_epoch: u64,
    pub runtime_revision: u64,
    pub config_revision: u64,
    pub persisted: bool,
    pub persist_error_kind: Option<String>,
    pub devices_available: bool,
    pub device_count: usize,
    pub devices_with_input: usize,
    pub recent_changes: Vec<RecentChange>,
    pub checks: Vec<DoctorCheck>,
}

/// One plan operation. Wire form is tagged by `op`:
/// `{"op":"key.disable","profileId":"gaming","key":"MetaLeft"}`.
/// `profileId` is optional on key/remap operations and resolves to
/// the effective profile at preview time (the resolved id is what
/// the diff reports). Macro and layer operations do not exist in
/// stage 2; see `parse_operations`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all_fields = "camelCase")]
pub enum PlanOperation {
    #[serde(rename = "key.disable")]
    KeyDisable {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile_id: Option<String>,
        key: String,
    },
    #[serde(rename = "key.enable")]
    KeyEnable {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile_id: Option<String>,
        key: String,
    },
    #[serde(rename = "remap.set")]
    RemapSet {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile_id: Option<String>,
        from: String,
        to: String,
    },
    #[serde(rename = "remap.delete")]
    RemapDelete {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile_id: Option<String>,
        from: String,
    },
    #[serde(rename = "profile.activate")]
    ProfileActivate {
        profile_id: String,
        /// pinned (manual override) | auto (selection becomes the
        /// fallback and automation resumes).
        mode: String,
    },
    #[serde(rename = "profile.resume_auto")]
    ProfileResumeAuto {},
    #[serde(rename = "cat_lock.enable")]
    CatLockEnable {
        /// Optional auto-release timer, capped at
        /// `CAT_LOCK_TTL_MAX_SEC`. Absent means until the GUI button
        /// or the physical emergency chord releases it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ttl_sec: Option<u64>,
    },
}

impl PlanOperation {
    pub fn kind(&self) -> &'static str {
        match self {
            PlanOperation::KeyDisable { .. } => "key.disable",
            PlanOperation::KeyEnable { .. } => "key.enable",
            PlanOperation::RemapSet { .. } => "remap.set",
            PlanOperation::RemapDelete { .. } => "remap.delete",
            PlanOperation::ProfileActivate { .. } => "profile.activate",
            PlanOperation::ProfileResumeAuto {} => "profile.resume_auto",
            PlanOperation::CatLockEnable { .. } => "cat_lock.enable",
        }
    }
}

/// True when an operation name asks for a boundary the protocol never
/// crosses. Such names get `forbidden`, not `unknown_operation`.
pub fn is_forbidden_operation(op: &str) -> bool {
    let m = op.to_ascii_lowercase();
    m.contains("emergency")
        || m.contains("unlock")
        || m.contains("inject")
        || m.contains("send_input")
        || m.contains("sendinput")
        || m.contains("cat_lock.disable")
        || m.contains("cat_lock.release")
        || m.contains("cat_lock.off")
        || m.contains("catlock.disable")
        || m.contains("epoch.reset")
        || m.contains("reset_epoch")
}

/// Parse the `operations` array of a plan. Unknown kinds are
/// `unknown_operation` (macro/layer operations land here in stage 2),
/// boundary kinds are `forbidden`, and malformed entries are
/// `invalid_request`. Pure shape validation only: profile/key
/// existence and rule conflicts are checked server-side against
/// current state.
pub fn parse_operations(value: &Value) -> Result<Vec<PlanOperation>, StructuredError> {
    let items = value.as_array().ok_or_else(|| {
        StructuredError::new(
            ErrorCode::InvalidRequest,
            "plan operations must be an array",
        )
    })?;
    if items.is_empty() {
        return Err(StructuredError::new(
            ErrorCode::InvalidRequest,
            "plan has no operations",
        ));
    }
    if items.len() > MAX_PLAN_OPERATIONS {
        return Err(StructuredError::new(
            ErrorCode::InvalidRequest,
            format!(
                "plan has {} operations; the cap is {MAX_PLAN_OPERATIONS}",
                items.len()
            ),
        ));
    }
    let mut operations = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let kind = item.get("op").and_then(Value::as_str).ok_or_else(|| {
            StructuredError::new(
                ErrorCode::InvalidRequest,
                format!("operation {index} has no string \"op\" field"),
            )
        })?;
        if is_forbidden_operation(kind) {
            return Err(StructuredError::new(
                ErrorCode::Forbidden,
                format!(
                    "operation {kind} crosses a boundary the protocol never opens: emergency unlock and Cat Lock release are physical-only, and key injection is not exposed"
                ),
            ));
        }
        if !OPERATIONS.contains(&kind) {
            return Err(StructuredError::new(
                ErrorCode::UnknownOperation,
                format!(
                    "unknown operation: {kind} (stage 2 supports {}; macro and layer operations are not available yet)",
                    OPERATIONS.join(", ")
                ),
            ));
        }
        let operation: PlanOperation = serde_json::from_value(item.clone()).map_err(|err| {
            StructuredError::new(
                ErrorCode::InvalidRequest,
                format!("operation {index} ({kind}) is malformed: {err}"),
            )
        })?;
        // Shape rules that need no app state.
        match &operation {
            PlanOperation::ProfileActivate { mode, .. }
                if !matches!(mode.as_str(), "pinned" | "auto") =>
            {
                return Err(StructuredError::new(
                    ErrorCode::InvalidRequest,
                    format!("operation {index}: profile.activate mode must be pinned|auto"),
                ));
            }
            PlanOperation::CatLockEnable { ttl_sec: Some(ttl) }
                if *ttl == 0 || *ttl > CAT_LOCK_TTL_MAX_SEC =>
            {
                return Err(StructuredError::new(
                    ErrorCode::ValidationFailed,
                    format!(
                        "operation {index}: cat_lock.enable ttlSec must be 1..={CAT_LOCK_TTL_MAX_SEC}"
                    ),
                ));
            }
            _ => {}
        }
        operations.push(operation);
    }
    Ok(operations)
}

/// Safety invariants every plan must satisfy, checked at preview and
/// again at apply. The emergency chord's main key and the legacy
/// backup F12 can never be disabled or remapped away by an agent
/// plan: the physical escape hatch must stay reachable no matter
/// what a plan does. (The GUI can still do this by hand; the agent
/// surface is deliberately stricter.)
pub fn check_safety_invariants(
    operations: &[PlanOperation],
    emergency_main_key: &str,
) -> Result<(), StructuredError> {
    for operation in operations {
        let (verb, key) = match operation {
            PlanOperation::KeyDisable { key, .. } => ("disable", key.as_str()),
            PlanOperation::RemapSet { from, .. } => ("remap", from.as_str()),
            _ => continue,
        };
        if key == emergency_main_key || key == "F12" {
            return Err(StructuredError::new(
                ErrorCode::ValidationFailed,
                format!(
                    "safety invariant: a plan cannot {verb} {key}; it is part of the emergency escape chord"
                ),
            ));
        }
    }
    Ok(())
}

/// One diff line from `plan.preview`: what one operation would
/// change, with before/after values. No-op operations appear with
/// `changed: false` and do not count toward `changeCount`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffEntry {
    pub operation_index: usize,
    pub op: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
    pub summary: String,
    pub before: Value,
    pub after: Value,
    pub changed: bool,
}

/// One safety-invariant check line from `plan.preview`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InvariantCheck {
    pub name: String,
    pub ok: bool,
    pub detail: String,
}

/// `plan.preview` result. Side-effect free: nothing is applied until
/// `plan.apply` presents this `planId` with `baseRevision` as the
/// expected revision, before the plan expires.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanPreview {
    pub plan_id: String,
    /// Runtime revision the plan was validated against. Apply must
    /// present it as `expectedRevision`; any state change since
    /// (GUI edit, profile switch, emergency unlock) conflicts.
    pub base_revision: u64,
    pub expires_in_sec: u64,
    pub change_count: usize,
    pub diff: Vec<DiffEntry>,
    pub invariants: Vec<InvariantCheck>,
    /// Whether applying this plan would produce an undoable change.
    /// Plans containing `cat_lock.enable` are never undoable.
    pub undoable: bool,
}

/// `plan.apply` / `change.undo` / direct-write result: the change
/// receipt. `accepted` (validated and taken), `applied` (runtime
/// state mutated), and `persisted` (settings.json written) are
/// distinct: a disk failure still leaves the change applied, exactly
/// like a GUI command, and the receipt says so instead of hiding it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeReceipt {
    pub change_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    /// Set when this change is the undo of an earlier change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undoes_change_id: Option<String>,
    pub base_revision: u64,
    pub result_revision: u64,
    pub summary: String,
    pub change_count: usize,
    pub undoable: bool,
    pub accepted: bool,
    pub applied: bool,
    pub persisted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persist_error_kind: Option<String>,
    /// Unix seconds when the change was applied.
    pub applied_at: u64,
}

/// Serialize one NDJSON frame (JSON + newline). Fails if the frame
/// would exceed the cap, so a bug cannot emit an unbounded line.
pub fn encode_frame<T: Serialize>(value: &T) -> Result<String, StructuredError> {
    let mut line = serde_json::to_string(value).map_err(|err| {
        StructuredError::new(ErrorCode::Internal, format!("encode failed: {err}"))
    })?;
    if line.len() > MAX_FRAME_BYTES {
        return Err(StructuredError::new(
            ErrorCode::Internal,
            format!("frame too large: {} bytes", line.len()),
        ));
    }
    line.push('\n');
    Ok(line)
}

/// Parse one NDJSON request line with the size cap enforced.
pub fn decode_request(line: &str) -> Result<Request, StructuredError> {
    if line.len() > MAX_FRAME_BYTES {
        return Err(StructuredError::new(
            ErrorCode::InvalidRequest,
            format!("frame too large: {} bytes", line.len()),
        ));
    }
    serde_json::from_str(line.trim()).map_err(|err| {
        StructuredError::new(ErrorCode::InvalidRequest, format!("invalid request: {err}"))
    })
}

/// True when a method name asks for a boundary the protocol never
/// crosses. Such names get `forbidden`, not `unknown_method`, so an
/// agent learns the boundary is deliberate rather than unimplemented.
pub fn is_forbidden_method(method: &str) -> bool {
    let m = method.to_ascii_lowercase();
    m.contains("emergency")
        || m.contains("unlock")
        || m.contains("inject")
        || m.contains("send_input")
        || m.contains("sendinput")
        || m.contains("cat_lock.disable")
        || m.contains("cat_lock.release")
        || m.contains("cat_lock.off")
        || m.contains("catlock.disable")
        || m.contains("epoch.reset")
        || m.contains("reset_epoch")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pipe_name_carries_version_and_session() {
        assert_eq!(pipe_name_for_session(1), r"\\.\pipe\KeyGlow.v1.1");
        assert_eq!(pipe_name_for_session(42), r"\\.\pipe\KeyGlow.v1.42");
    }

    #[test]
    fn request_response_roundtrip() {
        let req = Request::with_params(7, "schema.get", json!({"name": "settings"}));
        let line = encode_frame(&req).unwrap();
        assert!(line.ends_with('\n'));
        let back = decode_request(&line).unwrap();
        assert_eq!(back, req);

        let resp = Response::ok(7, json!({"a": 1}));
        let text = serde_json::to_string(&resp).unwrap();
        let back: Response = serde_json::from_str(&text).unwrap();
        assert_eq!(back, resp);
        assert!(back.error.is_none());

        let err = Response::err(
            7,
            StructuredError::new(ErrorCode::UnknownMethod, "no such method"),
        );
        let text = serde_json::to_string(&err).unwrap();
        assert!(text.contains("\"unknown_method\""));
        let back: Response = serde_json::from_str(&text).unwrap();
        assert_eq!(back.error.unwrap().code, ErrorCode::UnknownMethod);
    }

    #[test]
    fn decode_rejects_oversized_and_garbage() {
        let big = "x".repeat(MAX_FRAME_BYTES + 1);
        assert_eq!(
            decode_request(&big).unwrap_err().code,
            ErrorCode::InvalidRequest
        );
        assert_eq!(
            decode_request("not json").unwrap_err().code,
            ErrorCode::InvalidRequest
        );
    }

    #[test]
    fn method_table_has_writes_but_no_boundary() {
        // Stage 2 adds validated writes; the boundary methods must
        // never appear in the table under any name.
        for method in METHODS {
            assert!(
                !is_forbidden_method(method),
                "forbidden method in table: {method}"
            );
        }
        for write in [
            "plan.preview",
            "plan.apply",
            "change.undo",
            "profiles.activate",
            "profiles.resume_auto",
            "cat_lock.enable",
        ] {
            assert!(METHODS.contains(&write), "missing write method {write}");
        }
        let caps = Capabilities::current("0.1.0");
        assert_eq!(caps.methods.len(), METHODS.len());
        assert_eq!(caps.operations.len(), OPERATIONS.len());
        assert!(!caps.forbidden.is_empty());
        assert!(caps.features.contains(&"write".to_string()));
        assert!(!caps.features.contains(&"read_only".to_string()));
    }

    #[test]
    fn forbidden_method_names_are_recognized() {
        for name in [
            "emergency.unlock",
            "emergency_unlock",
            "cat_lock.disable",
            "cat_lock.release",
            "keys.inject",
            "send_input",
            "epoch.reset",
        ] {
            assert!(is_forbidden_method(name), "{name}");
        }
        for name in [
            "status",
            "devices.list",
            "doctor",
            "events.subscribe",
            "plan.preview",
            "plan.apply",
            "change.undo",
            "profiles.activate",
            "profiles.resume_auto",
            "cat_lock.enable",
        ] {
            assert!(!is_forbidden_method(name), "{name}");
        }
    }

    #[test]
    fn event_and_device_payloads_have_no_keystroke_fields() {
        // Pin the no-keylog boundary at the schema level: serialized
        // field names must never mention keys pressed, scan codes, or
        // attribution timing.
        let event = Event::new(
            1,
            2,
            3,
            event_type::PROFILE_CHANGED,
            json!({"effectiveProfileId": "gaming", "matchReason": "app-rule"}),
        );
        let device = DeviceInfo {
            id: "path".into(),
            name: "Keyboard".into(),
            vendor_id: Some(1),
            product_id: Some(2),
            keys_total: Some(104),
            has_input: true,
        };
        for value in [
            serde_json::to_value(&event).unwrap(),
            serde_json::to_value(&device).unwrap(),
        ] {
            let text = value.to_string().to_ascii_lowercase();
            for banned in [
                "lastkey",
                "last_key",
                "scancode",
                "scan_code",
                "keycode",
                "pressed",
            ] {
                assert!(!text.contains(banned), "{banned} leaked in {text}");
            }
        }
    }

    #[test]
    fn error_exit_codes_match_cli_contract() {
        assert_eq!(ErrorCode::InvalidRequest.exit_code(), 2);
        assert_eq!(ErrorCode::VersionMismatch.exit_code(), 2);
        assert_eq!(ErrorCode::Conflict.exit_code(), 2);
        assert_eq!(ErrorCode::UnknownOperation.exit_code(), 2);
        assert_eq!(ErrorCode::ValidationFailed.exit_code(), 2);
        assert_eq!(ErrorCode::NotFound.exit_code(), 2);
        assert_eq!(ErrorCode::UnknownMethod.exit_code(), 3);
        assert_eq!(ErrorCode::Forbidden.exit_code(), 3);
        assert_eq!(ErrorCode::AppNotRunning.exit_code(), 4);
        assert_eq!(ErrorCode::Internal.exit_code(), 1);
    }

    #[test]
    fn plan_operations_parse_and_roundtrip() {
        let ops = parse_operations(&json!([
            {"op": "key.disable", "profileId": "gaming", "key": "MetaLeft"},
            {"op": "key.enable", "key": "CapsLock"},
            {"op": "remap.set", "from": "CapsLock", "to": "ControlLeft"},
            {"op": "remap.delete", "from": "CapsLock"},
            {"op": "profile.activate", "profileId": "gaming", "mode": "pinned"},
            {"op": "profile.resume_auto"},
            {"op": "cat_lock.enable", "ttlSec": 600}
        ]))
        .unwrap();
        assert_eq!(ops.len(), 7);
        assert_eq!(ops[0].kind(), "key.disable");
        assert_eq!(ops[6].kind(), "cat_lock.enable");
        // Wire form round-trips through the tagged enum.
        let value = serde_json::to_value(&ops).unwrap();
        assert_eq!(value[0]["op"], json!("key.disable"));
        assert_eq!(value[0]["profileId"], json!("gaming"));
        assert_eq!(value[6]["ttlSec"], json!(600));
        let back = parse_operations(&value).unwrap();
        assert_eq!(back, ops);
    }

    #[test]
    fn plan_operations_reject_unknown_forbidden_and_malformed() {
        // Macro/layer operations do not exist in stage 2.
        for op in ["macro.set", "macro.delete", "layer.set", "profile.create"] {
            let err = parse_operations(&json!([{"op": op}])).unwrap_err();
            assert_eq!(err.code, ErrorCode::UnknownOperation, "{op}");
        }
        // Boundary operations are forbidden under any name.
        for op in [
            "cat_lock.disable",
            "cat_lock.release",
            "emergency.unlock",
            "keys.inject",
            "epoch.reset",
        ] {
            let err = parse_operations(&json!([{"op": op}])).unwrap_err();
            assert_eq!(err.code, ErrorCode::Forbidden, "{op}");
        }
        // Malformed shapes.
        assert_eq!(
            parse_operations(&json!([])).unwrap_err().code,
            ErrorCode::InvalidRequest
        );
        assert_eq!(
            parse_operations(&json!({"op": "key.disable"}))
                .unwrap_err()
                .code,
            ErrorCode::InvalidRequest
        );
        assert_eq!(
            parse_operations(&json!([{"key": "KeyA"}]))
                .unwrap_err()
                .code,
            ErrorCode::InvalidRequest
        );
        assert_eq!(
            parse_operations(&json!([{"op": "key.disable"}]))
                .unwrap_err()
                .code,
            ErrorCode::InvalidRequest
        );
        assert_eq!(
            parse_operations(&json!([
                {"op": "profile.activate", "profileId": "gaming", "mode": "sometimes"}
            ]))
            .unwrap_err()
            .code,
            ErrorCode::InvalidRequest
        );
        // TTL cap is a validation failure, not a shape error.
        assert_eq!(
            parse_operations(&json!([{"op": "cat_lock.enable", "ttlSec": 3601}]))
                .unwrap_err()
                .code,
            ErrorCode::ValidationFailed
        );
        assert_eq!(
            parse_operations(&json!([{"op": "cat_lock.enable", "ttlSec": 0}]))
                .unwrap_err()
                .code,
            ErrorCode::ValidationFailed
        );
    }

    #[test]
    fn safety_invariants_protect_emergency_keys() {
        // Configured main key KeyU plus legacy backup F12.
        for ops in [
            json!([{"op": "key.disable", "key": "KeyU"}]),
            json!([{"op": "key.disable", "key": "F12"}]),
            json!([{"op": "remap.set", "from": "KeyU", "to": "KeyA"}]),
            json!([{"op": "remap.set", "from": "F12", "to": "KeyA"}]),
        ] {
            let parsed = parse_operations(&ops).unwrap();
            let err = check_safety_invariants(&parsed, "KeyU").unwrap_err();
            assert_eq!(err.code, ErrorCode::ValidationFailed, "{ops}");
        }
        // Enabling, remapping *to* F12, and unrelated keys are fine:
        // injected input never counts toward the emergency chord.
        let ok = parse_operations(&json!([
            {"op": "key.enable", "key": "F12"},
            {"op": "remap.set", "from": "KeyA", "to": "F12"},
            {"op": "key.disable", "key": "MetaLeft"}
        ]))
        .unwrap();
        assert!(check_safety_invariants(&ok, "KeyU").is_ok());
    }

    #[test]
    fn unknown_fields_are_ignored() {
        // Additive-only evolution: a newer client field must not break
        // an older server parser.
        let line = r#"{"v":1,"id":1,"method":"status","futureField":true}"#;
        let req = decode_request(line).unwrap();
        assert_eq!(req.method, "status");
    }
}
