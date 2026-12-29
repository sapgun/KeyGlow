//! Named-pipe server: accept loop + per-connection NDJSON handler.
//!
//! Blocking I/O on dedicated threads (no async runtime). Each
//! connection must start with `hello`; after that, read methods are
//! dispatched to `control::service` and validated writes to
//! `control::write`. `events.subscribe` answers with a snapshot,
//! then streams hub events plus a 30 s heartbeat so dead clients
//! are detected on write. Frame size is capped; a malformed or
//! oversized frame closes only that connection.

use super::acl;
use super::events::EventHub;
use crate::control::{service, write};
use keyglow_protocol::{
    decode_request, encode_frame, event_type, is_forbidden_method, parse_operations,
    pipe_name_for_session, ErrorCode, Event, PlanOperation, Request, Response, StructuredError,
    MAX_FRAME_BYTES, PROTOCOL_VERSION,
};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::io::FromRawHandle;
use std::sync::Arc;
use std::time::Duration;
use tauri::{Emitter, Manager};
use windows_sys::Win32::Foundation::{GetLastError, ERROR_PIPE_CONNECTED};
use windows_sys::Win32::System::Pipes::{ConnectNamedPipe, DisconnectNamedPipe};

const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(30);

pub fn spawn(app: tauri::AppHandle, hub: Arc<EventHub>) {
    std::thread::Builder::new()
        .name("keyglow-ipc".into())
        .spawn(move || accept_loop(app, hub))
        .expect("failed to start IPC server thread");
}

fn accept_loop(app: tauri::AppHandle, hub: Arc<EventHub>) {
    let pipe_name = pipe_name_for_session(acl::current_session_id());
    let mut first = true;
    loop {
        let handle = match acl::create_named_pipe(&pipe_name, first) {
            Ok(handle) => handle,
            Err(err) => {
                // Includes the squatting case (first instance already
                // owned). Keyboard control never depends on this
                // surface, so log and stop rather than retry-spin.
                tracing::error!("agent IPC pipe {pipe_name} unavailable: {err}");
                return;
            }
        };
        first = false;
        // SAFETY: handle is a live pipe instance from CreateNamedPipeW.
        // Blocking connect on this dedicated thread; a client that
        // connected between create and connect reports
        // ERROR_PIPE_CONNECTED, which is success here.
        let connected = unsafe { ConnectNamedPipe(handle, std::ptr::null_mut()) };
        if connected == 0 {
            // SAFETY: thread-local last-error after the failed call.
            let code = unsafe { GetLastError() };
            if code != ERROR_PIPE_CONNECTED {
                tracing::warn!("agent IPC connect failed (error {code}); recreating pipe");
                // SAFETY: handle is ours and not connected.
                unsafe {
                    DisconnectNamedPipe(handle);
                }
                // Close via File drop to avoid a raw CloseHandle import
                // dance; ownership transfers here and ends immediately.
                // SAFETY: handle is a valid owned pipe handle.
                drop(unsafe { std::fs::File::from_raw_handle(handle as _) });
                continue;
            }
        }
        // SAFETY: handle is a connected pipe instance; File takes
        // ownership and closes it when the handler finishes.
        let file = unsafe { std::fs::File::from_raw_handle(handle as _) };
        let app = app.clone();
        let hub = hub.clone();
        let spawned = std::thread::Builder::new()
            .name("keyglow-ipc-conn".into())
            .spawn(move || handle_connection(app, hub, file));
        if let Err(err) = spawned {
            tracing::error!("agent IPC connection thread failed to start: {err}");
        }
    }
}

/// Read one NDJSON line with the frame cap enforced during the read,
/// so a client cannot make the server buffer unboundedly.
fn read_frame(reader: &mut BufReader<std::fs::File>) -> std::io::Result<Option<String>> {
    let mut line = String::new();
    let mut limited = reader.by_ref().take((MAX_FRAME_BYTES + 2) as u64);
    let read = limited.read_line(&mut line)?;
    if read == 0 {
        return Ok(None);
    }
    Ok(Some(line))
}

fn write_frame(file: &mut std::fs::File, frame: &str) -> std::io::Result<()> {
    file.write_all(frame.as_bytes())?;
    file.flush()
}

fn handle_connection(app: tauri::AppHandle, hub: Arc<EventHub>, file: std::fs::File) {
    let mut writer = match file.try_clone() {
        Ok(writer) => writer,
        Err(err) => {
            tracing::warn!("agent IPC pipe clone failed: {err}");
            return;
        }
    };
    let mut reader = BufReader::new(file);
    let mut greeted = false;

    loop {
        let line = match read_frame(&mut reader) {
            Ok(Some(line)) => line,
            Ok(None) => return,
            Err(err) => {
                tracing::debug!("agent IPC read ended: {err}");
                return;
            }
        };
        let request = match decode_request(&line) {
            Ok(request) => request,
            Err(error) => {
                let frame = encode_frame(&Response::err(0, error)).unwrap_or_default();
                let _ = write_frame(&mut writer, &frame);
                return;
            }
        };
        if request.v != PROTOCOL_VERSION {
            let frame = encode_frame(&Response::err(
                request.id,
                StructuredError::new(
                    ErrorCode::VersionMismatch,
                    format!(
                        "client protocol v{} does not match server v{PROTOCOL_VERSION}",
                        request.v
                    ),
                ),
            ))
            .unwrap_or_default();
            let _ = write_frame(&mut writer, &frame);
            return;
        }
        if !greeted && request.method != "hello" {
            let frame = encode_frame(&Response::err(
                request.id,
                StructuredError::new(
                    ErrorCode::InvalidRequest,
                    "first request on a connection must be hello",
                ),
            ))
            .unwrap_or_default();
            let _ = write_frame(&mut writer, &frame);
            continue;
        }
        if request.method == "hello" {
            greeted = true;
        }
        if request.method == "events.subscribe" {
            // Answer with a snapshot first (consistent starting
            // state), then stream. The subscription is registered
            // before the snapshot is taken so no transition between
            // snapshot and stream is lost; duplicates are ordered by
            // seq/epoch/revision on the client.
            let queue = hub.subscribe();
            let response = dispatch(&app, &hub, &request);
            let frame = match encode_frame(&response) {
                Ok(frame) => frame,
                Err(_) => {
                    queue.close();
                    return;
                }
            };
            if write_frame(&mut writer, &frame).is_err() {
                queue.close();
                return;
            }
            stream_events(&app, &hub, queue, &mut writer);
            return;
        }
        let response = dispatch(&app, &hub, &request);
        let frame = match encode_frame(&response) {
            Ok(frame) => frame,
            Err(error) => encode_frame(&Response::err(request.id, error)).unwrap_or_default(),
        };
        if write_frame(&mut writer, &frame).is_err() {
            return;
        }
    }
}

fn stream_events(
    app: &tauri::AppHandle,
    hub: &Arc<EventHub>,
    queue: Arc<super::events::SubscriberQueue>,
    writer: &mut std::fs::File,
) {
    loop {
        match queue.pop_timeout(HEARTBEAT_INTERVAL) {
            Some(event) => {
                let frame = match encode_frame(&event) {
                    Ok(frame) => frame,
                    Err(_) => continue,
                };
                if write_frame(writer, &frame).is_err() {
                    break;
                }
            }
            None => {
                // Timeout with an empty queue. Only this handler
                // closes the queue, so None here always means
                // heartbeat time, never a closed subscription.
                let (epoch, revision) = app
                    .try_state::<crate::state::AppState>()
                    .map(|state| state.event_stamp())
                    .unwrap_or((0, 0));
                let heartbeat = Event::new(
                    hub.current_seq(),
                    epoch,
                    revision,
                    event_type::HEARTBEAT,
                    json!({}),
                );
                let frame = match encode_frame(&heartbeat) {
                    Ok(frame) => frame,
                    Err(_) => continue,
                };
                if write_frame(writer, &frame).is_err() {
                    break;
                }
            }
        }
    }
    queue.close();
}

fn dispatch(app: &tauri::AppHandle, hub: &Arc<EventHub>, request: &Request) -> Response {
    let id = request.id;
    let result: Result<Value, StructuredError> = (|| {
        match request.method.as_str() {
            "hello" | "capabilities" => {
                let client_version = request
                    .params
                    .get("protocolVersion")
                    .and_then(Value::as_u64);
                if let Some(version) = client_version {
                    if version != PROTOCOL_VERSION as u64 {
                        return Err(StructuredError::new(
                            ErrorCode::VersionMismatch,
                            format!(
                                "client protocol v{version} does not match server v{PROTOCOL_VERSION}"
                            ),
                        ));
                    }
                }
                Ok(serde_json::to_value(service::capabilities()).map_err(internal)?)
            }
            "status" => {
                let state = app_state(app)?;
                Ok(serde_json::to_value(service::status(&*state)).map_err(internal)?)
            }
            "devices.list" => {
                let state = app_state(app)?;
                Ok(serde_json::to_value(service::devices(&*state)).map_err(internal)?)
            }
            "doctor" => {
                let state = app_state(app)?;
                Ok(
                    serde_json::to_value(service::doctor(&*state, hub.recent_changes()))
                        .map_err(internal)?,
                )
            }
            "schema.get" => {
                let name = request
                    .params
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("settings");
                service::schema(name).ok_or_else(|| {
                    StructuredError::new(
                        ErrorCode::InvalidRequest,
                        format!("unknown schema: {name} (expected settings|protocol)"),
                    )
                })
            }
            "events.subscribe" => {
                let state = app_state(app)?;
                Ok(serde_json::to_value(service::status(&*state)).map_err(internal)?)
            }
            "plan.preview" => {
                let state = app_state(app)?;
                let operations = parse_operations(
                    request.params.get("operations").unwrap_or(&Value::Null),
                )?;
                Ok(serde_json::to_value(write::plan_preview(&state, &operations)?)
                    .map_err(internal)?)
            }
            "plan.apply" => {
                let state = app_state(app)?;
                let plan_id = required_str(&request.params, "planId")?;
                let expected_revision = request
                    .params
                    .get("expectedRevision")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| {
                        StructuredError::new(
                            ErrorCode::InvalidRequest,
                            "plan.apply requires expectedRevision (the preview baseRevision)",
                        )
                    })?;
                let request_id = required_str(&request.params, "requestId")?;
                let outcome = write::plan_apply(&state, plan_id, expected_revision, request_id)
                    .map_err(|failure| write_failure(app, &state, failure))?;
                after_write(app, &state, &outcome);
                Ok(serde_json::to_value(outcome.receipt).map_err(internal)?)
            }
            "change.undo" => {
                let state = app_state(app)?;
                let change_id = required_str(&request.params, "changeId")?;
                let request_id = optional_str(&request.params, "requestId");
                let outcome = write::change_undo(&state, change_id, request_id)
                    .map_err(|failure| write_failure(app, &state, failure))?;
                after_write(app, &state, &outcome);
                Ok(serde_json::to_value(outcome.receipt).map_err(internal)?)
            }
            "profiles.activate" => {
                let state = app_state(app)?;
                let profile_id = required_str(&request.params, "profileId")?.to_string();
                let mode = request
                    .params
                    .get("mode")
                    .and_then(Value::as_str)
                    .unwrap_or("pinned")
                    .to_string();
                if !matches!(mode.as_str(), "pinned" | "auto") {
                    return Err(StructuredError::new(
                        ErrorCode::InvalidRequest,
                        "profiles.activate mode must be pinned|auto",
                    ));
                }
                let request_id = optional_str(&request.params, "requestId");
                let outcome = write::apply_direct(
                    &state,
                    PlanOperation::ProfileActivate { profile_id, mode },
                    request_id,
                )
                .map_err(|failure| write_failure(app, &state, failure))?;
                after_write(app, &state, &outcome);
                Ok(serde_json::to_value(outcome.receipt).map_err(internal)?)
            }
            "profiles.resume_auto" => {
                let state = app_state(app)?;
                let request_id = optional_str(&request.params, "requestId");
                let outcome = write::apply_direct(
                    &state,
                    PlanOperation::ProfileResumeAuto {},
                    request_id,
                )
                .map_err(|failure| write_failure(app, &state, failure))?;
                after_write(app, &state, &outcome);
                Ok(serde_json::to_value(outcome.receipt).map_err(internal)?)
            }
            "cat_lock.enable" => {
                let state = app_state(app)?;
                // Reuse plan-operation parsing for the TTL cap.
                let ttl = request.params.get("ttlSec").cloned().unwrap_or(Value::Null);
                let operations = parse_operations(&json!([
                    {"op": "cat_lock.enable", "ttlSec": ttl}
                ]))?;
                let request_id = optional_str(&request.params, "requestId");
                let outcome = write::apply_direct(
                    &state,
                    operations.into_iter().next().expect("one operation"),
                    request_id,
                )
                .map_err(|failure| write_failure(app, &state, failure))?;
                after_write(app, &state, &outcome);
                Ok(serde_json::to_value(outcome.receipt).map_err(internal)?)
            }
            other if is_forbidden_method(other) => Err(StructuredError::new(
                ErrorCode::Forbidden,
                format!(
                    "{other} crosses a boundary the protocol never opens: emergency unlock and Cat Lock release are physical-only, and key injection is not exposed"
                ),
            )),
            other => Err(StructuredError::new(
                ErrorCode::UnknownMethod,
                format!("unknown method: {other} (see capabilities)"),
            )),
        }
    })();
    match result {
        Ok(value) => Response::ok(id, value),
        Err(error) => Response::err(id, error),
    }
}

fn app_state(
    app: &tauri::AppHandle,
) -> Result<tauri::State<'_, crate::state::AppState>, StructuredError> {
    app.try_state::<crate::state::AppState>()
        .ok_or_else(|| StructuredError::new(ErrorCode::Internal, "app state is not ready yet"))
}

fn internal(err: serde_json::Error) -> StructuredError {
    StructuredError::new(ErrorCode::Internal, format!("encode failed: {err}"))
}

fn required_str<'a>(params: &'a Value, field: &str) -> Result<&'a str, StructuredError> {
    params.get(field).and_then(Value::as_str).ok_or_else(|| {
        StructuredError::new(
            ErrorCode::InvalidRequest,
            format!("missing required string param: {field}"),
        )
    })
}

fn optional_str(params: &Value, field: &str) -> Option<String> {
    params
        .get(field)
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// A write that raced an emergency press must force safety
/// convergence before the error goes back, exactly like a stale
/// GUI command (P2).
fn write_failure(
    app: &tauri::AppHandle,
    state: &crate::state::AppState,
    failure: write::WriteFailure,
) -> StructuredError {
    if failure.superseded {
        crate::discard_stale_command(app, state, "agent write superseded mid-apply");
    }
    failure.error
}

/// GUI/tray notification after an agent write, mirroring the emits
/// GUI commands send, plus arming the Cat Lock TTL timer thread.
fn after_write(
    app: &tauri::AppHandle,
    state: &crate::state::AppState,
    outcome: &write::WriteOutcome,
) {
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
                let Some(state) = app.try_state::<crate::state::AppState>() else {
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
