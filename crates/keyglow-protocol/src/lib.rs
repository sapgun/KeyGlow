//! KeyGlow agent-native control protocol, version 1 (stage 1: read-only).
//!
//! This crate is the single contract shared by the KeyGlow app (named-pipe
//! server), `keyglow-cli`, and later adapters (MCP). It carries no state
//! and no I/O: only the wire types, the method/capability tables, and the
//! structured error vocabulary. See `docs/AGENT-NATIVE.md`.
//!
//! Safety boundary, by construction:
//! - The method table contains read operations only. There is no method
//!   for emergency unlock, Cat Lock release, epoch reset, or arbitrary
//!   key injection, and adding one is a protocol-major change.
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

/// Read-only methods served in stage 1. `hello` must be the first
/// request on a connection; `events.subscribe` turns the connection
/// into an event stream after its response.
pub const METHODS: &[&str] = &[
    "hello",
    "capabilities",
    "status",
    "devices.list",
    "doctor",
    "schema.get",
    "events.subscribe",
];

/// Feature flags advertised in the hello handshake. Additive-only.
pub const FEATURES: &[&str] = &["read_only", "events", "doctor", "schema"];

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
    /// Method not in the v1 table (includes every write attempt in
    /// stage 1: the method does not exist, by design).
    UnknownMethod,
    /// The request names a boundary the protocol never crosses
    /// (emergency unlock, Cat Lock release, key injection).
    Forbidden,
    /// Client protocol major differs from the server's.
    VersionMismatch,
    /// Client-side only: the pipe does not exist (app not running in
    /// this session). Never sent by the server.
    AppNotRunning,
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
            ErrorCode::Internal => "internal",
        }
    }

    /// CLI exit code for this error (docs/AGENT-NATIVE.md):
    /// 2 usage/validation, 3 boundary refusal, 4 app not running,
    /// 1 anything else.
    pub fn exit_code(&self) -> i32 {
        match self {
            ErrorCode::InvalidRequest | ErrorCode::VersionMismatch => 2,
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
}

impl Capabilities {
    pub fn stage1(server_version: &str) -> Self {
        Self {
            protocol_version: PROTOCOL_VERSION,
            server_version: server_version.to_string(),
            methods: METHODS.iter().map(|m| m.to_string()).collect(),
            features: FEATURES.iter().map(|f| f.to_string()).collect(),
            max_frame_bytes: MAX_FRAME_BYTES,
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
        || m == "cat_lock.disable"
        || m == "catlock.disable"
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
    fn stage1_methods_are_read_only() {
        // The stage-1 table must never grow a write or boundary method
        // by accident; stage 2 adds writes as a deliberate change here.
        for method in METHODS {
            assert!(
                !is_forbidden_method(method),
                "forbidden method in table: {method}"
            );
            for verb in [
                "set", "save", "delete", "create", "enable", "disable", "activate",
            ] {
                assert!(
                    !method.contains(verb),
                    "write-looking method in stage-1 table: {method}"
                );
            }
        }
        let caps = Capabilities::stage1("0.1.0");
        assert_eq!(caps.methods.len(), METHODS.len());
        assert!(caps.features.contains(&"read_only".to_string()));
    }

    #[test]
    fn forbidden_method_names_are_recognized() {
        for name in [
            "emergency.unlock",
            "emergency_unlock",
            "cat_lock.disable",
            "keys.inject",
            "send_input",
            "epoch.reset",
        ] {
            assert!(is_forbidden_method(name), "{name}");
        }
        for name in ["status", "devices.list", "doctor", "events.subscribe"] {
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
        assert_eq!(ErrorCode::UnknownMethod.exit_code(), 3);
        assert_eq!(ErrorCode::Forbidden.exit_code(), 3);
        assert_eq!(ErrorCode::AppNotRunning.exit_code(), 4);
        assert_eq!(ErrorCode::Internal.exit_code(), 1);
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
