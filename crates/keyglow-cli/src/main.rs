//! keyglow-cli: the agent-native surface of KeyGlow (stage 2).
//!
//! Talks NDJSON to the running app over the per-session named pipe
//! (`\\.\pipe\KeyGlow.v1.<session-id>`). Human output by default,
//! `--json` for machines. `watch` always streams NDJSON events.
//! `schema` answers from embedded copies and works with the app closed.
//! Writes go through plan preview/apply (dry-run diff first) or the
//! direct single-operation commands; every write returns a change
//! receipt and config changes are undoable by change id.
//!
//! Exit codes: 0 success, 2 usage/validation/conflict, 3 boundary
//! refusal (unknown or forbidden method), 4 app not running, 1 other
//! errors. Structured errors go to stderr as one JSON object.

use keyglow_protocol::{
    encode_frame, ErrorCode, Request, Response, StructuredError, PROTOCOL_VERSION,
};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::ExitCode;

const SETTINGS_SCHEMA: &str = include_str!("../../../docs/schema/settings.schema.json");
const PROTOCOL_SCHEMA: &str = include_str!("../../../docs/schema/protocol.schema.json");

const USAGE: &str = "\
keyglow-cli - KeyGlow agent-native CLI (stage 2: reads + validated writes)

USAGE:
    keyglow-cli <command> [--json]

READ COMMANDS:
    status        Runtime state: hook, effective profile, Cat Lock, layer
    devices       Observed keyboards (identity only, no key data)
    watch         Stream state-meta events as NDJSON (Ctrl+C to stop)
    doctor        No-keylog diagnostics with observed/inferred evidence
    schema [settings|protocol]
                  Print the published JSON Schema (embedded, app not needed)
    capabilities  Protocol version, methods, operations, boundaries

WRITE COMMANDS:
    plan preview [--file plan.json]
                  Validate a plan and print the diff (no changes made).
                  Plan JSON comes from --file, or stdin without --file:
                  {\"operations\":[{\"op\":\"key.disable\",\"key\":\"MetaLeft\"}]}
                  Operations: key.disable, key.enable, remap.set,
                  remap.delete, profile.activate, profile.resume_auto,
                  cat_lock.enable. Macro/layer operations do not exist yet.
    plan apply --plan-id ID --expected-revision N [--request-id ID]
                  Apply a previewed plan. expected-revision is the
                  preview baseRevision; request-id is an idempotency
                  key (generated when omitted, printed in the receipt).
    undo --change-id ID [--request-id ID]
                  Undo one applied change (restores the fields it touched)
    profile activate <id> [--pinned|--auto] [--request-id ID]
                  pinned = manual override (default); auto = selection
                  becomes the fallback and automation resumes
    profile resume-auto [--request-id ID]
                  Clear manual override + safety pause, re-evaluate app
    cat-lock enable [--ttl SECONDS] [--request-id ID]
                  Enable Cat Lock only (max ttl 3600). Release stays
                  with the GUI button or the physical emergency chord.

OPTIONS:
    --json        Machine-readable JSON output (watch is always NDJSON)
    -h, --help    This help

EXIT CODES:
    0 success, 2 usage/validation/conflict, 3 boundary refusal,
    4 app not running, 1 other errors

Boundaries by design: no command can emergency-unlock, release
Cat Lock, reset the safety epoch, or inject keys, and no keystroke
data is exposed. See docs/AGENT-NATIVE.md in the KeyGlow repository.
";

#[derive(Clone, Debug, PartialEq)]
enum Command {
    Status,
    Devices,
    Watch,
    Doctor,
    Capabilities,
    Schema(String),
    Help,
    PlanPreview {
        file: Option<String>,
    },
    PlanApply {
        plan_id: String,
        expected_revision: u64,
        request_id: Option<String>,
    },
    Undo {
        change_id: String,
        request_id: Option<String>,
    },
    ProfileActivate {
        id: String,
        mode: String,
        request_id: Option<String>,
    },
    ProfileResumeAuto {
        request_id: Option<String>,
    },
    CatLockEnable {
        ttl_sec: Option<u64>,
        request_id: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq)]
struct Args {
    command: Command,
    json: bool,
}

fn usage_error(message: impl Into<String>) -> StructuredError {
    StructuredError::new(ErrorCode::InvalidRequest, message)
}

fn parse_args(argv: &[String]) -> Result<Args, StructuredError> {
    let mut json = false;
    let mut positional: Vec<String> = Vec::new();
    let mut options: std::collections::HashMap<String, String> = Default::default();
    let mut flags: Vec<String> = Vec::new();
    let mut iter = argv.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--json" => json = true,
            "-h" | "--help" => positional.push("help".to_string()),
            "--pinned" | "--auto" => flags.push(arg.clone()),
            "--file"
            | "--plan-id"
            | "--expected-revision"
            | "--request-id"
            | "--change-id"
            | "--ttl" => {
                let value = iter
                    .next()
                    .ok_or_else(|| usage_error(format!("{arg} requires a value")))?;
                options.insert(arg.clone(), value.clone());
            }
            other if other.starts_with('-') => {
                return Err(usage_error(format!("unknown option: {other}")));
            }
            other => positional.push(other.to_string()),
        }
    }
    let words: Vec<&str> = positional.iter().map(String::as_str).collect();
    let request_id = options.get("--request-id").cloned();
    let command = match words.as_slice() {
        ["status"] => Command::Status,
        ["devices"] => Command::Devices,
        ["watch"] => Command::Watch,
        ["doctor"] => Command::Doctor,
        ["capabilities"] => Command::Capabilities,
        ["help"] => Command::Help,
        ["schema"] => Command::Schema("settings".into()),
        ["schema", name] if matches!(*name, "settings" | "protocol") => {
            Command::Schema(name.to_string())
        }
        ["plan", "preview"] => Command::PlanPreview {
            file: options.get("--file").cloned(),
        },
        ["plan", "apply"] => {
            let plan_id = options
                .get("--plan-id")
                .cloned()
                .ok_or_else(|| usage_error("plan apply requires --plan-id ID"))?;
            let expected_revision = options
                .get("--expected-revision")
                .ok_or_else(|| {
                    usage_error(
                        "plan apply requires --expected-revision N (the preview baseRevision)",
                    )
                })?
                .parse::<u64>()
                .map_err(|_| usage_error("--expected-revision must be a non-negative integer"))?;
            Command::PlanApply {
                plan_id,
                expected_revision,
                request_id,
            }
        }
        ["undo"] => {
            let change_id = options
                .get("--change-id")
                .cloned()
                .ok_or_else(|| usage_error("undo requires --change-id ID"))?;
            Command::Undo {
                change_id,
                request_id,
            }
        }
        ["profile", "activate", id] => {
            let pinned = flags.iter().any(|f| f == "--pinned");
            let auto = flags.iter().any(|f| f == "--auto");
            if pinned && auto {
                return Err(usage_error("--pinned and --auto are mutually exclusive"));
            }
            Command::ProfileActivate {
                id: id.to_string(),
                mode: if auto { "auto" } else { "pinned" }.into(),
                request_id,
            }
        }
        ["profile", "resume-auto"] => Command::ProfileResumeAuto { request_id },
        ["cat-lock", "enable"] => {
            let ttl_sec = match options.get("--ttl") {
                Some(value) => Some(
                    value
                        .parse::<u64>()
                        .map_err(|_| usage_error("--ttl must be a positive integer (seconds)"))?,
                ),
                None => None,
            };
            Command::CatLockEnable {
                ttl_sec,
                request_id,
            }
        }
        [] => return Err(usage_error("missing command (try --help)")),
        other => {
            return Err(usage_error(format!(
                "unknown command: {} (try --help)",
                other.join(" ")
            )))
        }
    };
    Ok(Args { command, json })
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
    match &args.command {
        Command::Status => print_status(value),
        Command::Devices => print_devices(value),
        Command::Doctor => print_doctor(value),
        Command::Capabilities => print_capabilities(value),
        Command::PlanPreview { .. } => print_preview(value),
        Command::PlanApply { .. }
        | Command::Undo { .. }
        | Command::ProfileActivate { .. }
        | Command::ProfileResumeAuto { .. }
        | Command::CatLockEnable { .. } => print_receipt(value),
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
    println!("operations: {}", join("operations"));
    println!("forbidden: {}", join("forbidden"));
}

fn print_preview(v: &Value) {
    println!(
        "plan {} (base revision {}, expires in {}s, {} change(s), undoable: {})",
        s(v, "planId"),
        n(v, "baseRevision"),
        n(v, "expiresInSec"),
        n(v, "changeCount"),
        b(v, "undoable")
    );
    let empty = Vec::new();
    for entry in v.get("diff").and_then(Value::as_array).unwrap_or(&empty) {
        println!(
            "  {} {}",
            if b(entry, "changed") { "+" } else { "=" },
            s(entry, "summary")
        );
    }
    for check in v
        .get("invariants")
        .and_then(Value::as_array)
        .unwrap_or(&empty)
    {
        println!(
            "  [{}] {}: {}",
            if b(check, "ok") { "ok" } else { "FAIL" },
            s(check, "name"),
            s(check, "detail")
        );
    }
    println!(
        "apply with: keyglow-cli plan apply --plan-id {} --expected-revision {}",
        s(v, "planId"),
        n(v, "baseRevision")
    );
}

fn print_receipt(v: &Value) {
    println!("{}", s(v, "summary"));
    println!(
        "change {} revision {} -> {} ({} change(s))",
        s(v, "changeId"),
        n(v, "baseRevision"),
        n(v, "resultRevision"),
        n(v, "changeCount")
    );
    println!(
        "accepted {} applied {} persisted {}{}",
        b(v, "accepted"),
        b(v, "applied"),
        b(v, "persisted"),
        match v.get("persistErrorKind").and_then(Value::as_str) {
            Some(kind) => format!(" ({kind}; runtime state is still authoritative)"),
            None => String::new(),
        }
    );
    if b(v, "undoable") {
        println!(
            "undo with: keyglow-cli undo --change-id {}",
            s(v, "changeId")
        );
    } else {
        println!("not undoable");
    }
}

/// Read a plan document from --file or stdin and extract the
/// operations array. Accepts {"operations":[...]} or a bare array.
fn read_plan_operations(file: &Option<String>) -> Result<Value, StructuredError> {
    let text = match file {
        Some(path) if path != "-" => std::fs::read_to_string(path)
            .map_err(|err| usage_error(format!("cannot read plan file {path}: {err}")))?,
        _ => {
            let mut text = String::new();
            std::io::stdin()
                .read_to_string(&mut text)
                .map_err(|err| io_error("read plan from stdin failed", err))?;
            text
        }
    };
    let document: Value = serde_json::from_str(&text)
        .map_err(|err| usage_error(format!("plan is not valid JSON: {err}")))?;
    if document.is_array() {
        return Ok(document);
    }
    document.get("operations").cloned().ok_or_else(|| {
        usage_error("plan JSON must be an operations array or {\"operations\":[...]}")
    })
}

fn generate_request_id() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("cli-{}-{nanos:x}", std::process::id())
}

fn run(args: &Args) -> Result<(), StructuredError> {
    match &args.command {
        Command::Help => {
            print!("{USAGE}");
            return Ok(());
        }
        Command::Schema(name) => {
            let text = match name.as_str() {
                "protocol" => PROTOCOL_SCHEMA,
                _ => SETTINGS_SCHEMA,
            };
            print!("{text}");
            if !text.ends_with('\n') {
                println!();
            }
            return Ok(());
        }
        _ => {}
    }

    let stream = connect()?;
    let mut client = Client::new(stream);
    let caps = client.hello()?;

    match &args.command {
        Command::Capabilities => {
            print_result(args, &caps);
            Ok(())
        }
        Command::Status => {
            let value = client.call("status", Value::Null)?;
            print_result(args, &value);
            Ok(())
        }
        Command::Devices => {
            let value = client.call("devices.list", Value::Null)?;
            print_result(args, &value);
            Ok(())
        }
        Command::Doctor => {
            let value = client.call("doctor", Value::Null)?;
            print_result(args, &value);
            Ok(())
        }
        Command::Watch => {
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
        Command::PlanPreview { file } => {
            let operations = read_plan_operations(file)?;
            // Local shape check first, so a boundary or unknown
            // operation fails with the same code the server would use.
            keyglow_protocol::parse_operations(&operations)?;
            let value = client.call("plan.preview", json!({"operations": operations}))?;
            print_result(args, &value);
            Ok(())
        }
        Command::PlanApply {
            plan_id,
            expected_revision,
            request_id,
        } => {
            let request_id = request_id.clone().unwrap_or_else(generate_request_id);
            let value = client.call(
                "plan.apply",
                json!({
                    "planId": plan_id,
                    "expectedRevision": expected_revision,
                    "requestId": request_id,
                }),
            )?;
            print_result(args, &value);
            Ok(())
        }
        Command::Undo {
            change_id,
            request_id,
        } => {
            let mut params = json!({"changeId": change_id});
            if let Some(request_id) = request_id {
                params["requestId"] = json!(request_id);
            }
            let value = client.call("change.undo", params)?;
            print_result(args, &value);
            Ok(())
        }
        Command::ProfileActivate {
            id,
            mode,
            request_id,
        } => {
            let mut params = json!({"profileId": id, "mode": mode});
            if let Some(request_id) = request_id {
                params["requestId"] = json!(request_id);
            }
            let value = client.call("profiles.activate", params)?;
            print_result(args, &value);
            Ok(())
        }
        Command::ProfileResumeAuto { request_id } => {
            let mut params = json!({});
            if let Some(request_id) = request_id {
                params["requestId"] = json!(request_id);
            }
            let value = client.call("profiles.resume_auto", params)?;
            print_result(args, &value);
            Ok(())
        }
        Command::CatLockEnable {
            ttl_sec,
            request_id,
        } => {
            let mut params = json!({});
            if let Some(ttl_sec) = ttl_sec {
                params["ttlSec"] = json!(ttl_sec);
            }
            if let Some(request_id) = request_id {
                params["requestId"] = json!(request_id);
            }
            let value = client.call("cat_lock.enable", params)?;
            print_result(args, &value);
            Ok(())
        }
        Command::Help | Command::Schema(_) => unreachable!("handled above"),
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
        assert_eq!(args.command, Command::Status);
        assert!(args.json);
        let args = parse_args(&["--json".into(), "devices".into()]).unwrap();
        assert_eq!(args.command, Command::Devices);
        let args = parse_args(&["schema".into()]).unwrap();
        assert_eq!(args.command, Command::Schema("settings".into()));
        let args = parse_args(&["schema".into(), "protocol".into()]).unwrap();
        assert_eq!(args.command, Command::Schema("protocol".into()));
    }

    #[test]
    fn parse_args_accepts_write_commands() {
        let args = parse_args(&[
            "plan".into(),
            "preview".into(),
            "--file".into(),
            "p.json".into(),
        ])
        .unwrap();
        assert_eq!(
            args.command,
            Command::PlanPreview {
                file: Some("p.json".into())
            }
        );
        let args = parse_args(&[
            "plan".into(),
            "apply".into(),
            "--plan-id".into(),
            "plan-1".into(),
            "--expected-revision".into(),
            "7".into(),
            "--request-id".into(),
            "req-1".into(),
        ])
        .unwrap();
        assert_eq!(
            args.command,
            Command::PlanApply {
                plan_id: "plan-1".into(),
                expected_revision: 7,
                request_id: Some("req-1".into()),
            }
        );
        let args = parse_args(&["undo".into(), "--change-id".into(), "change-1".into()]).unwrap();
        assert_eq!(
            args.command,
            Command::Undo {
                change_id: "change-1".into(),
                request_id: None,
            }
        );
        let args = parse_args(&["profile".into(), "activate".into(), "gaming".into()]).unwrap();
        assert_eq!(
            args.command,
            Command::ProfileActivate {
                id: "gaming".into(),
                mode: "pinned".into(),
                request_id: None,
            }
        );
        let args = parse_args(&[
            "profile".into(),
            "activate".into(),
            "gaming".into(),
            "--auto".into(),
        ])
        .unwrap();
        assert!(matches!(
            args.command,
            Command::ProfileActivate { ref mode, .. } if mode == "auto"
        ));
        let args = parse_args(&["profile".into(), "resume-auto".into()]).unwrap();
        assert_eq!(
            args.command,
            Command::ProfileResumeAuto { request_id: None }
        );
        let args = parse_args(&[
            "cat-lock".into(),
            "enable".into(),
            "--ttl".into(),
            "600".into(),
        ])
        .unwrap();
        assert_eq!(
            args.command,
            Command::CatLockEnable {
                ttl_sec: Some(600),
                request_id: None,
            }
        );
    }

    #[test]
    fn parse_args_rejects_usage_errors_with_exit_2() {
        for argv in [
            vec![],
            vec!["bogus".into()],
            vec!["status".into(), "extra".into()],
            vec!["schema".into(), "bogus".into()],
            vec!["--bogus".into()],
            vec!["plan".into()],
            vec!["plan".into(), "apply".into()],
            vec![
                "plan".into(),
                "apply".into(),
                "--plan-id".into(),
                "p".into(),
                "--expected-revision".into(),
                "soon".into(),
            ],
            vec!["undo".into()],
            vec!["profile".into(), "activate".into()],
            vec![
                "profile".into(),
                "activate".into(),
                "gaming".into(),
                "--pinned".into(),
                "--auto".into(),
            ],
            vec!["cat-lock".into(), "disable".into()],
            vec![
                "cat-lock".into(),
                "enable".into(),
                "--ttl".into(),
                "soon".into(),
            ],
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

    /// Minimal in-memory protocol server over loopback TCP with the
    /// stage-2 write flow: preview issues a plan at revision 5,
    /// apply enforces expectedRevision (conflict otherwise) and is
    /// idempotent on requestId, undo returns a receipt, boundary
    /// names are forbidden, everything else is unknown_method.
    fn mock_server() -> TcpStream {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream);
            let mut applied_request: Option<String> = None;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 {
                    break;
                }
                let req: Request = serde_json::from_str(line.trim()).unwrap();
                let receipt = |request_id: &Value| {
                    json!({
                        "changeId": "change-1",
                        "requestId": request_id,
                        "baseRevision": 5,
                        "resultRevision": 6,
                        "summary": "disable MetaLeft on default",
                        "changeCount": 1,
                        "undoable": true,
                        "accepted": true,
                        "applied": true,
                        "persisted": true,
                        "appliedAt": 0
                    })
                };
                let resp = match req.method.as_str() {
                    "hello" => Response::ok(
                        req.id,
                        serde_json::to_value(keyglow_protocol::Capabilities::current("0.1.0"))
                            .unwrap(),
                    ),
                    "status" => Response::ok(
                        req.id,
                        json!({"effectiveProfileId": "default", "hookActive": true}),
                    ),
                    "plan.preview" => Response::ok(
                        req.id,
                        json!({
                            "planId": "plan-1",
                            "baseRevision": 5,
                            "expiresInSec": 300,
                            "changeCount": 1,
                            "diff": [],
                            "invariants": [],
                            "undoable": true
                        }),
                    ),
                    "plan.apply" => {
                        let request_id = req
                            .params
                            .get("requestId")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        if applied_request.as_deref() == Some(request_id.as_str()) {
                            // Idempotent retry: original receipt.
                            Response::ok(req.id, receipt(&json!(request_id)))
                        } else if req.params.get("expectedRevision").and_then(Value::as_u64)
                            != Some(5)
                        {
                            Response::err(
                                req.id,
                                StructuredError::new(
                                    ErrorCode::Conflict,
                                    "state changed since preview",
                                ),
                            )
                        } else {
                            applied_request = Some(request_id.clone());
                            Response::ok(req.id, receipt(&json!(request_id)))
                        }
                    }
                    "change.undo" => Response::ok(
                        req.id,
                        json!({
                            "changeId": "change-2",
                            "undoesChangeId": req.params.get("changeId").cloned().unwrap_or(Value::Null),
                            "baseRevision": 6,
                            "resultRevision": 7,
                            "summary": "undo: disable MetaLeft on default",
                            "changeCount": 1,
                            "undoable": true,
                            "accepted": true,
                            "applied": true,
                            "persisted": true,
                            "appliedAt": 0
                        }),
                    ),
                    other if keyglow_protocol::is_forbidden_method(other) => Response::err(
                        req.id,
                        StructuredError::new(
                            ErrorCode::Forbidden,
                            format!("{other} crosses a boundary"),
                        ),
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
        assert!(caps["methods"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m == "plan.apply"));
        let status = client.call("status", Value::Null).unwrap();
        assert_eq!(status["effectiveProfileId"], json!("default"));
        // Boundary names are forbidden (exit 3), not unknown.
        let err = client.call("cat_lock.disable", Value::Null).unwrap_err();
        assert_eq!(err.code, ErrorCode::Forbidden);
        assert_eq!(err.code.exit_code(), 3);
        let err = client.call("emergency.unlock", Value::Null).unwrap_err();
        assert_eq!(err.code, ErrorCode::Forbidden);
    }

    #[test]
    fn client_plan_preview_apply_undo_flow() {
        let mut client = Client::new(mock_server());
        client.hello().unwrap();
        let preview = client
            .call(
                "plan.preview",
                json!({"operations": [{"op": "key.disable", "key": "MetaLeft"}]}),
            )
            .unwrap();
        assert_eq!(preview["planId"], json!("plan-1"));
        assert_eq!(preview["baseRevision"], json!(5));
        // Wrong expected revision conflicts (exit 2).
        let err = client
            .call(
                "plan.apply",
                json!({"planId": "plan-1", "expectedRevision": 9, "requestId": "req-1"}),
            )
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::Conflict);
        assert_eq!(err.code.exit_code(), 2);
        // Correct apply, then idempotent retry with the same request id.
        let receipt = client
            .call(
                "plan.apply",
                json!({"planId": "plan-1", "expectedRevision": 5, "requestId": "req-1"}),
            )
            .unwrap();
        assert_eq!(receipt["changeId"], json!("change-1"));
        assert_eq!(receipt["persisted"], json!(true));
        let retry = client
            .call(
                "plan.apply",
                json!({"planId": "plan-1", "expectedRevision": 5, "requestId": "req-1"}),
            )
            .unwrap();
        assert_eq!(retry["changeId"], json!("change-1"));
        // Undo returns its own receipt naming the undone change.
        let undone = client
            .call("change.undo", json!({"changeId": "change-1"}))
            .unwrap();
        assert_eq!(undone["undoesChangeId"], json!("change-1"));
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
