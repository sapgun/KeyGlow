//! keyglow-cli: the agent-native surface of KeyGlow (stage 1, read-only).
//!
//! Talks NDJSON to the running app over the per-session named pipe
//! (`\\.\pipe\KeyGlow.v1.<session-id>`). Human output by default,
//! `--json` for machines. `watch` always streams NDJSON events.
//! `schema` answers from embedded copies and works with the app closed.
//!
//! Exit codes: 0 success, 2 usage/validation, 3 boundary refusal
//! (unknown or forbidden method), 4 app not running, 1 other errors.
//! Structured errors go to stderr as one JSON object.

use keyglow_protocol::{
    encode_frame, ErrorCode, Request, Response, StructuredError, PROTOCOL_VERSION,
};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::ExitCode;

const SETTINGS_SCHEMA: &str = include_str!("../../../docs/schema/settings.schema.json");
const PROTOCOL_SCHEMA: &str = include_str!("../../../docs/schema/protocol.schema.json");

const USAGE: &str = "\
keyglow-cli - KeyGlow agent-native CLI (stage 1, read-only)

USAGE:
    keyglow-cli <command> [--json]

COMMANDS:
    status        Runtime state: hook, effective profile, Cat Lock, layer
    devices       Observed keyboards (identity only, no key data)
    watch         Stream state-meta events as NDJSON (Ctrl+C to stop)
    doctor        No-keylog diagnostics with observed/inferred evidence
    schema [settings|protocol]
                  Print the published JSON Schema (embedded, app not needed)
    capabilities  Protocol version, methods, and features

OPTIONS:
    --json        Machine-readable JSON output (watch is always NDJSON)
    -h, --help    This help

EXIT CODES:
    0 success, 2 usage/validation, 3 boundary refusal,
    4 app not running, 1 other errors

Stage 1 is read-only by design: there is no command to unlock, release
Cat Lock, reset the safety epoch, or inject keys. See
docs/AGENT-NATIVE.md in the KeyGlow repository.
";

#[derive(Clone, Debug, PartialEq)]
struct Args {
    command: String,
    arg: Option<String>,
    json: bool,
}

fn parse_args(argv: &[String]) -> Result<Args, StructuredError> {
    let mut json = false;
    let mut positional: Vec<String> = Vec::new();
    for arg in argv {
        match arg.as_str() {
            "--json" => json = true,
            "-h" | "--help" => positional.push("help".to_string()),
            other if other.starts_with('-') => {
                return Err(StructuredError::new(
                    ErrorCode::InvalidRequest,
                    format!("unknown option: {other}"),
                ));
            }
            other => positional.push(other.to_string()),
        }
    }
    let Some(command) = positional.first().cloned() else {
        return Err(StructuredError::new(
            ErrorCode::InvalidRequest,
            "missing command (try --help)",
        ));
    };
    match command.as_str() {
        "status" | "devices" | "watch" | "doctor" | "capabilities" | "help" => {
            if positional.len() > 1 {
                return Err(StructuredError::new(
                    ErrorCode::InvalidRequest,
                    format!("{command} takes no argument"),
                ));
            }
            Ok(Args {
                command,
                arg: None,
                json,
            })
        }
        "schema" => {
            let name = positional
                .get(1)
                .cloned()
                .unwrap_or_else(|| "settings".into());
            if positional.len() > 2 || !matches!(name.as_str(), "settings" | "protocol") {
                return Err(StructuredError::new(
                    ErrorCode::InvalidRequest,
                    "schema expects [settings|protocol]",
                ));
            }
            Ok(Args {
                command,
                arg: Some(name),
                json,
            })
        }
        other => Err(StructuredError::new(
            ErrorCode::InvalidRequest,
            format!("unknown command: {other} (try --help)"),
        )),
    }
}

/// NDJSON client over any duplex stream. The pipe is one transport;
/// tests drive the same code over a loopback socket.
struct Client<S: Read + Write> {
    reader: BufReader<S>,
    next_id: u64,
}

impl<S: Read + Write> Client<S> {
    fn new(stream: S) -> Self {
        Self {
            reader: BufReader::new(stream),
            next_id: 1,
        }
    }

    fn call(&mut self, method: &str, params: Value) -> Result<Value, StructuredError> {
        let id = self.next_id;
        self.next_id += 1;
        let frame = encode_frame(&Request::with_params(id, method, params))?;
        self.reader
            .get_mut()
            .write_all(frame.as_bytes())
            .and_then(|()| self.reader.get_mut().flush())
            .map_err(|err| io_error("write to KeyGlow pipe failed", err))?;
        let line = self.read_line()?;
        let response: Response = serde_json::from_str(line.trim()).map_err(|err| {
            StructuredError::new(ErrorCode::Internal, format!("invalid response: {err}"))
        })?;
        if response.v != PROTOCOL_VERSION {
            return Err(StructuredError::new(
                ErrorCode::VersionMismatch,
                format!(
                    "server protocol v{} does not match client v{PROTOCOL_VERSION}",
                    response.v
                ),
            ));
        }
        if response.ok {
            Ok(response.result.unwrap_or(Value::Null))
        } else {
            Err(response.error.unwrap_or_else(|| {
                StructuredError::new(ErrorCode::Internal, "error response without an error body")
            }))
        }
    }

    fn read_line(&mut self) -> Result<String, StructuredError> {
        let mut line = String::new();
        let read = self
            .reader
            .read_line(&mut line)
            .map_err(|err| io_error("read from KeyGlow pipe failed", err))?;
        if read == 0 {
            return Err(StructuredError::new(
                ErrorCode::Internal,
                "KeyGlow closed the pipe unexpectedly",
            ));
        }
        if line.len() > keyglow_protocol::MAX_FRAME_BYTES {
            return Err(StructuredError::new(
                ErrorCode::Internal,
                "server frame exceeds the protocol size cap",
            ));
        }
        Ok(line)
    }

    fn hello(&mut self) -> Result<Value, StructuredError> {
        self.call(
            "hello",
            json!({"client": "keyglow-cli", "protocolVersion": PROTOCOL_VERSION}),
        )
    }
}

fn io_error(context: &str, err: std::io::Error) -> StructuredError {
    StructuredError::new(ErrorCode::Internal, format!("{context}: {err}"))
}

/// Open the per-session pipe. A missing pipe means the app is not
/// running in this session (exit 4), which agents must be able to
/// tell apart from a refused or malformed request.
#[cfg(windows)]
fn connect() -> Result<std::fs::File, StructuredError> {
    let session = current_session_id();
    let path = keyglow_protocol::pipe_name_for_session(session);
    // ERROR_PIPE_BUSY (231): all instances are connected; the server
    // creates the next instance immediately, so retry briefly.
    for attempt in 0..20 {
        match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
        {
            Ok(file) => return Ok(file),
            Err(err) if err.raw_os_error() == Some(231) && attempt < 19 => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Err(StructuredError::new(
                    ErrorCode::AppNotRunning,
                    format!("KeyGlow is not running in this session (pipe {path} not found)"),
                ));
            }
            Err(err) => return Err(io_error("open KeyGlow pipe failed", err)),
        }
    }
    Err(StructuredError::new(
        ErrorCode::Internal,
        "KeyGlow pipe stayed busy",
    ))
}

#[cfg(windows)]
fn current_session_id() -> u32 {
    use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    let mut session: u32 = 0;
    // SAFETY: plain Win32 query; `session` is a valid out pointer.
    let ok = unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) };
    if ok == 0 {
        0
    } else {
        session
    }
}

#[cfg(not(windows))]
fn connect() -> Result<std::fs::File, StructuredError> {
    Err(StructuredError::new(
        ErrorCode::AppNotRunning,
        "KeyGlow runs on Windows; the control pipe does not exist on this OS",
    ))
}

fn print_result(args: &Args, value: &Value) {
    if args.json {
        println!(
            "{}",
            serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
        );
        return;
    }
    match args.command.as_str() {
        "status" => print_status(value),
        "devices" => print_devices(value),
        "doctor" => print_doctor(value),
        "capabilities" => print_capabilities(value),
        _ => println!(
            "{}",
            serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
        ),
    }
}

fn s<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("-")
}

fn b(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn n(value: &Value, key: &str) -> u64 {
    value.get(key).and_then(Value::as_u64).unwrap_or(0)
}

fn print_status(v: &Value) {
    println!(
        "hook: {}",
        if b(v, "hookActive") {
            "active".to_string()
        } else {
            format!("inactive ({})", s(v, "hookError"))
        }
    );
    println!(
        "profile: {} (selected {}, reason {})",
        s(v, "effectiveProfileId"),
        s(v, "selectedProfileId"),
        s(v, "matchReason")
    );
    if b(v, "safetyPaused") {
        println!("safety: paused after emergency unlock; resume in the app");
    }
    println!("layout: {}", s(v, "layoutId"));
    println!("cat lock: {}", if b(v, "catLock") { "on" } else { "off" });
    println!("active layer: {}", s(v, "activeLayerId"));
    println!("disabled keys: {}", n(v, "disabledKeyCount"));
    println!(
        "epoch {} revision {} config revision {} persisted {}",
        n(v, "safetyEpoch"),
        n(v, "runtimeRevision"),
        n(v, "configRevision"),
        b(v, "persisted")
    );
    println!(
        "devices: {} (observer {})",
        n(v, "deviceCount"),
        if b(v, "devicesAvailable") {
            "available"
        } else {
            "unavailable"
        }
    );
}

fn print_devices(v: &Value) {
    if !b(v, "available") {
        println!("device observer unavailable: {}", s(v, "error"));
    }
    let empty = Vec::new();
    let devices = v.get("devices").and_then(Value::as_array).unwrap_or(&empty);
    if devices.is_empty() {
        println!("no keyboards observed");
    }
    for device in devices {
        let vid_pid = match (
            device.get("vendorId").and_then(Value::as_u64),
            device.get("productId").and_then(Value::as_u64),
        ) {
            (Some(vid), Some(pid)) => format!("VID_{vid:04X} PID_{pid:04X}"),
            _ => "no VID/PID".to_string(),
        };
        println!(
            "{} [{}] keys={} input={}",
            s(device, "name"),
            vid_pid,
            device
                .get("keysTotal")
                .and_then(Value::as_u64)
                .map(|k| k.to_string())
                .unwrap_or_else(|| "-".into()),
            if b(device, "hasInput") { "yes" } else { "no" }
        );
        println!("  {}", s(device, "id"));
    }
}

fn print_doctor(v: &Value) {
    println!(
        "KeyGlow {} protocol v{}",
        s(v, "serverVersion"),
        n(v, "protocolVersion")
    );
    let empty = Vec::new();
    for check in v.get("checks").and_then(Value::as_array).unwrap_or(&empty) {
        println!(
            "[{}] {} ({}): {}",
            s(check, "status"),
            s(check, "name"),
            s(check, "evidence"),
            s(check, "detail")
        );
    }
    println!(
        "profile {} (reason {}), cat lock {}, layer {}",
        s(v, "effectiveProfileId"),
        s(v, "matchReason"),
        if b(v, "catLock") { "on" } else { "off" },
        s(v, "activeLayerId")
    );
    println!(
        "epoch {} revision {} config revision {} persisted {}",
        n(v, "safetyEpoch"),
        n(v, "runtimeRevision"),
        n(v, "configRevision"),
        b(v, "persisted")
    );
    println!(
        "devices {} ({} with input, observer {})",
        n(v, "deviceCount"),
        n(v, "devicesWithInput"),
        if b(v, "devicesAvailable") {
            "available"
        } else {
            "unavailable"
        }
    );
    let recent = v
        .get("recentChanges")
        .and_then(Value::as_array)
        .unwrap_or(&empty);
    if !recent.is_empty() {
        println!("recent changes:");
        for change in recent {
            println!(
                "  seq {} {} epoch {} revision {}",
                n(change, "seq"),
                s(change, "type"),
                n(change, "epoch"),
                n(change, "revision")
            );
        }
    }
}

fn print_capabilities(v: &Value) {
    println!(
        "protocol v{} server {}",
        n(v, "protocolVersion"),
        s(v, "serverVersion")
    );
    let join = |key: &str| {
        v.get(key)
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default()
    };
    println!("methods: {}", join("methods"));
    println!("features: {}", join("features"));
}

fn run(args: &Args) -> Result<(), StructuredError> {
    if args.command == "help" {
        print!("{USAGE}");
        return Ok(());
    }
    if args.command == "schema" {
        let text = match args.arg.as_deref() {
            Some("protocol") => PROTOCOL_SCHEMA,
            _ => SETTINGS_SCHEMA,
        };
        print!("{text}");
        if !text.ends_with('\n') {
            println!();
        }
        return Ok(());
    }

    let stream = connect()?;
    let mut client = Client::new(stream);
    let caps = client.hello()?;

    match args.command.as_str() {
        "capabilities" => {
            print_result(args, &caps);
            Ok(())
        }
        "status" => {
            let value = client.call("status", Value::Null)?;
            print_result(args, &value);
            Ok(())
        }
        "devices" => {
            let value = client.call("devices.list", Value::Null)?;
            print_result(args, &value);
            Ok(())
        }
        "doctor" => {
            let value = client.call("doctor", Value::Null)?;
            print_result(args, &value);
            Ok(())
        }
        "watch" => {
            let snapshot = client.call("events.subscribe", Value::Null)?;
            // First line: the subscribe response carries the snapshot,
            // so a consumer can start from a consistent state and then
            // apply events by seq.
            println!(
                "{}",
                json!({"type": "snapshot", "data": snapshot}).to_string()
            );
            let stdout = std::io::stdout();
            loop {
                let line = client.read_line()?;
                let mut out = stdout.lock();
                out.write_all(line.as_bytes())
                    .and_then(|()| out.flush())
                    .map_err(|err| io_error("write event stream failed", err))?;
            }
        }
        other => Err(StructuredError::new(
            ErrorCode::InvalidRequest,
            format!("unknown command: {other}"),
        )),
    }
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let result = parse_args(&argv).and_then(|args| run(&args));
    match result {
        Ok(()) => ExitCode::from(0),
        Err(err) => {
            // Structured error on stderr; stdout stays clean for pipes.
            eprintln!(
                "{}",
                json!({"error": {"code": err.code.as_str(), "message": err.message}})
            );
            ExitCode::from(err.code.exit_code() as u8)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream};

    #[test]
    fn parse_args_accepts_commands_and_json_anywhere() {
        let args = parse_args(&["status".into(), "--json".into()]).unwrap();
        assert_eq!(args.command, "status");
        assert!(args.json);
        let args = parse_args(&["--json".into(), "devices".into()]).unwrap();
        assert_eq!(args.command, "devices");
        let args = parse_args(&["schema".into()]).unwrap();
        assert_eq!(args.arg.as_deref(), Some("settings"));
        let args = parse_args(&["schema".into(), "protocol".into()]).unwrap();
        assert_eq!(args.arg.as_deref(), Some("protocol"));
    }

    #[test]
    fn parse_args_rejects_usage_errors_with_exit_2() {
        for argv in [
            vec![],
            vec!["bogus".into()],
            vec!["status".into(), "extra".into()],
            vec!["schema".into(), "bogus".into()],
            vec!["--bogus".into()],
        ] {
            let err = parse_args(&argv).unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidRequest, "{argv:?}");
            assert_eq!(err.code.exit_code(), 2);
        }
    }

    #[test]
    fn embedded_schemas_parse_and_carry_identity() {
        for text in [SETTINGS_SCHEMA, PROTOCOL_SCHEMA] {
            let value: Value = serde_json::from_str(text).unwrap();
            assert!(value.get("$schema").is_some());
            assert!(value.get("$defs").is_some());
        }
        let settings: Value = serde_json::from_str(SETTINGS_SCHEMA).unwrap();
        assert_eq!(
            settings["properties"]["version"]["const"],
            json!(2),
            "settings schema must track config version 2"
        );
    }

    /// Minimal in-memory protocol server over loopback TCP: answers
    /// hello/status, refuses everything else as unknown_method.
    fn mock_server() -> TcpStream {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream);
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 {
                    break;
                }
                let req: Request = serde_json::from_str(line.trim()).unwrap();
                let resp = match req.method.as_str() {
                    "hello" => Response::ok(
                        req.id,
                        serde_json::to_value(keyglow_protocol::Capabilities::stage1("0.1.0"))
                            .unwrap(),
                    ),
                    "status" => Response::ok(
                        req.id,
                        json!({"effectiveProfileId": "default", "hookActive": true}),
                    ),
                    _ => Response::err(
                        req.id,
                        StructuredError::new(
                            ErrorCode::UnknownMethod,
                            format!("unknown method: {}", req.method),
                        ),
                    ),
                };
                let frame = encode_frame(&resp).unwrap();
                reader.get_mut().write_all(frame.as_bytes()).unwrap();
                reader.get_mut().flush().unwrap();
            }
        });
        TcpStream::connect(addr).unwrap()
    }

    #[test]
    fn client_hello_status_and_refusal() {
        let mut client = Client::new(mock_server());
        let caps = client.hello().unwrap();
        assert_eq!(caps["protocolVersion"], json!(1));
        let status = client.call("status", Value::Null).unwrap();
        assert_eq!(status["effectiveProfileId"], json!("default"));
        // A write attempt in stage 1 is a boundary refusal (exit 3),
        // not a crash and not a silent success.
        let err = client.call("profiles.activate", Value::Null).unwrap_err();
        assert_eq!(err.code, ErrorCode::UnknownMethod);
        assert_eq!(err.code.exit_code(), 3);
    }

    #[test]
    fn human_status_names_the_effective_profile() {
        // Smoke: formatting must not panic on a partial payload and
        // must surface the profile id an agent/human scans for.
        let value = json!({
            "hookActive": true, "effectiveProfileId": "gaming",
            "selectedProfileId": "default", "matchReason": "app-rule",
            "layoutId": "tkl-ansi", "catLock": false,
            "disabledKeyCount": 2, "safetyEpoch": 1,
            "runtimeRevision": 5, "configRevision": 3,
            "persisted": true, "deviceCount": 3, "devicesAvailable": true
        });
        print_status(&value);
        let _ = std::io::stdout().flush();
    }
}
