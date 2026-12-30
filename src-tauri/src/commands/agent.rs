//! GUI agent bar commands (Ctrl+K): the same stage-2 write service
//! the named-pipe IPC exposes, surfaced to the frontend so the GUI
//! can preview a structured plan, show its diff, apply it, and undo
//! it. No new write paths: preview/apply/undo delegate to
//! `control::write`, so validation, safety invariants, receipts, and
//! the physical-only emergency/Cat Lock boundaries are identical.
//!
//! Errors cross as the protocol's structured error JSON
//! (`{code, message}`) so the GUI can show the boundary policy for
//! `forbidden` / invariant rejections instead of a bare string.

use crate::control::write::{self, WriteFailure, WriteOutcome};
use crate::state::AppState;
use keyglow_protocol::{ChangeReceipt, PlanOperation, PlanPreview, StructuredError};
use serde_json::Value;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};

fn structured(error: StructuredError) -> Value {
    serde_json::to_value(error).unwrap_or_else(|_| {
        serde_json::json!({ "code": "internal", "message": "structured error encode failed" })
    })
}

/// A write that raced an emergency press must force safety
/// convergence before the error goes back, exactly like a stale
/// GUI command (P2). Shared by the IPC layer and the GUI commands.
pub(crate) fn write_failure(
    app: &AppHandle,
    state: &AppState,
    failure: WriteFailure,
) -> StructuredError {
    if failure.superseded {
        crate::discard_stale_command(app, state, "agent write superseded mid-apply");
    }
    failure.error
}

/// GUI/tray notification after an agent write, mirroring the emits
/// GUI commands send, plus arming the Cat Lock TTL timer thread.
/// Shared by the IPC layer and the GUI commands so both surfaces
/// leave the UI in the same state.
pub(crate) fn after_agent_write(app: &AppHandle, state: &AppState, outcome: &WriteOutcome) {
    let _ = app.emit("profile:changed", state.config.lock().clone());
    let _ = app.emit(
        "keyboard:state-changed",
        crate::commands::keyboard::state_changed_payload(state),
    );
    let (safety_epoch, runtime_revision) = state.event_stamp();
    let _ = app.emit(
        "keyboard:cat-lock",
        crate::commands::keyboard::CatLockPayload {
            locked: state.controller.is_cat_locked(),
            safety_epoch,
            runtime_revision,
        },
    );
    crate::tray::refresh(app);
    if let Some((ttl_sec, generation)) = outcome.cat_lock_ttl {
        let app = app.clone();
        let spawned = std::thread::Builder::new()
            .name("keyglow-cat-lock-ttl".into())
            .spawn(move || {
                std::thread::sleep(Duration::from_secs(ttl_sec));
                let Some(state) = app.try_state::<AppState>() else {
                    return;
                };
                // Generation check inside: a GUI toggle, emergency
                // convergence, or newer agent enable since arming
                // makes this a no-op. The physical chord always wins.
                if write::expire_cat_lock(&state, generation) {
                    let (safety_epoch, runtime_revision) = state.event_stamp();
                    let _ = app.emit(
                        "keyboard:cat-lock",
                        crate::commands::keyboard::CatLockPayload {
                            locked: false,
                            safety_epoch,
                            runtime_revision,
                        },
                    );
                    let _ = app.emit(
                        "keyboard:state-changed",
                        crate::commands::keyboard::state_changed_payload(&state),
                    );
                    crate::tray::refresh(&app);
                }
            });
        if let Err(err) = spawned {
            tracing::error!("cat lock TTL timer thread failed to start: {err}");
        }
    }
}

/// Ctrl+K preview: validate + diff, no side effects apart from the
/// stored plan. Operations arrive in the protocol's wire shape
/// (`{"op": "key.disable", ...}`); unknown operation kinds fail
/// deserialization here, and boundary operations do not exist in
/// the vocabulary at all.
#[tauri::command]
pub fn agent_plan_preview(
    state: State<'_, AppState>,
    operations: Vec<PlanOperation>,
) -> Result<PlanPreview, Value> {
    write::plan_preview(&state, &operations).map_err(structured)
}

/// Ctrl+K apply: consume a previewed plan. Idempotent on
/// `request_id`, conflict when state moved since preview.
#[tauri::command]
pub fn agent_plan_apply(
    app: AppHandle,
    state: State<'_, AppState>,
    plan_id: String,
    expected_revision: u64,
    request_id: String,
) -> Result<ChangeReceipt, Value> {
    let outcome = write::plan_apply(&state, &plan_id, expected_revision, &request_id)
        .map_err(|failure| structured(write_failure(&app, &state, failure)))?;
    after_agent_write(&app, &state, &outcome);
    Ok(outcome.receipt)
}

/// Ctrl+K undo: restore the fields one change touched, as a new
/// change. Cat Lock enables and safety-pause resumes refuse here,
/// exactly as over the pipe.
#[tauri::command]
pub fn agent_change_undo(
    app: AppHandle,
    state: State<'_, AppState>,
    change_id: String,
    request_id: Option<String>,
) -> Result<ChangeReceipt, Value> {
    let outcome = write::change_undo(&state, &change_id, request_id)
        .map_err(|failure| structured(write_failure(&app, &state, failure)))?;
    after_agent_write(&app, &state, &outcome);
    Ok(outcome.receipt)
}

#[cfg(test)]
mod tests {
    use super::*;
    use keyglow_protocol::ErrorCode;

    #[test]
    fn structured_error_crosses_as_code_and_message() {
        let value = structured(StructuredError::new(
            ErrorCode::Forbidden,
            "emergency unlock is physical-only",
        ));
        assert_eq!(value["code"], "forbidden");
        assert_eq!(value["message"], "emergency unlock is physical-only");
    }

    #[test]
    fn boundary_operations_have_no_wire_shape() {
        // The GUI cannot even express an emergency unlock or a Cat
        // Lock release: deserialization of the operation vocabulary
        // rejects those names outright.
        for op in ["emergency.unlock", "cat_lock.disable", "keys.inject"] {
            let parsed: Result<PlanOperation, _> =
                serde_json::from_value(serde_json::json!({ "op": op }));
            assert!(parsed.is_err(), "{op} must not parse as an operation");
        }
    }
}
