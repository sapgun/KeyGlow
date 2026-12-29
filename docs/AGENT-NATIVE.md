# Agent-native surface (stage 1: read-only)

KeyGlow exposes a local control surface so an AI agent (or a script)
can read runtime state without clicking the GUI. Stage 1 is
read-only by design. This document is the contract; the wire types
live in `crates/keyglow-protocol`, the published schemas in
`docs/schema/`, and an agent-facing skill in `skills/keyglow/`.

## Shape

```text
agent / script
  -> keyglow-cli.exe (console subsystem, separate binary)
  -> NDJSON over \\.\pipe\KeyGlow.v1.<session-id>
  -> ipc server threads -> control::service -> AppState (read-only)
```

- The CLI is a separate console-subsystem binary because the Tauri
  app is `windows_subsystem = "windows"`, where shell stdout piping
  and exit waiting are unreliable.
- `crates/keyglow-protocol` is the shared contract (envelope,
  structured errors, capabilities, state/device/doctor schemas). It
  is a detached crate (`[workspace]` table) so the Tauri crate keeps
  its target dir and CI installer paths. `keyglow-cli` is detached
  the same way.
- No daemon, no Windows service: the hook and Raw Input require an
  interactive session, so the tray-resident app process owns the
  pipe. No TCP port, no account, no cloud, no telemetry.
- settings.json stays app-written only. Agents read the published
  JSON Schema to understand it; they do not edit it under the app.

## Transport and trust model

- One named pipe per interactive session:
  `\\.\pipe\KeyGlow.v1.<session-id>`.
- DACL from SDDL `D:P(A;;GA;;;OW)`: the owner only. Other local
  users get nothing. `PIPE_REJECT_REMOTE_CLIENTS` refuses network
  clients. The first instance uses `FILE_FLAG_FIRST_PIPE_INSTANCE`
  so a pre-created squatting pipe is detected; if the name is taken,
  the IPC surface stays down and keyboard control is unaffected.
- Same-user processes are trusted to connect. A pipe ACL is not
  agent identity authentication, and this document does not claim
  otherwise. The real boundary is the protocol: read-only methods,
  and boundary methods that do not exist at any privilege.
- NDJSON frames, one JSON object per line, 64 KiB cap enforced on
  read and write. First request on a connection must be `hello`
  (protocol version + capabilities negotiation). Fields are
  additive-only within v1; unknown fields are ignored.

## Methods (stage 1)

| Method | Result | Notes |
| --- | --- | --- |
| `hello` | capabilities | Must be first. `params.protocolVersion` mismatch is `version_mismatch`. |
| `capabilities` | capabilities | Protocol version, server version, methods, features. |
| `status` | state snapshot | Hook, effective/selected profile, match reason, Cat Lock, layer, counts, epoch/revision stamps. |
| `devices.list` | device list | Identity only. No last-key or last-seen field exists. |
| `doctor` | doctor report | No-keylog diagnostics; each check labels evidence `observed` or `inferred`. |
| `schema.get` | JSON Schema | `params.name`: `settings` or `protocol`. |
| `events.subscribe` | state snapshot, then event stream | Snapshot first, then NDJSON events with monotonic `seq` and epoch/revision stamps, 30 s heartbeat. |

CLI mapping: `status`, `devices`, `watch`, `doctor`,
`schema [settings|protocol]`, `capabilities`. Human output by
default, `--json` for machines, `watch` always NDJSON. `schema`
answers from embedded copies and works with the app closed.

Exit codes: 0 success, 2 usage/validation, 3 boundary refusal
(unknown or forbidden method), 4 app not running, 1 other errors.
Structured errors go to stderr as one JSON object
(`{"error":{"code":...,"message":...}}`); branch on `code`.

## Events

State metadata only: `snapshot`, `state_changed`,
`profile_changed`, `layer_changed`, `cat_lock_changed`,
`device_changed`, `hook_status_changed`,
`emergency_epoch_bumped`, `resync_required`, `heartbeat`.

Events are derived by diffing service snapshots on a watcher thread
(250 ms), not by subscribing to GUI emit sites: emits are scattered
across command handlers and physical layer switches have no emit
site, so diffing is the only uniform source. Publishing is a bounded
in-memory queue push (64 per subscriber); a lagged subscriber gets
`resync_required` with a fresh snapshot instead of backpressuring
anyone. The hook callback is never involved.

No keystroke, scan-code, pressed-key, or input-timing data exists in
any event, device, status, or doctor payload. A protocol-crate test
pins the field names.

## Boundaries that never open

- Emergency unlock trigger or bypass, safety-epoch reset: physical
  chord only; injected input never counts, and no protocol method
  changes that. Names like `emergency.unlock` return `forbidden`,
  not `unknown_method`, so the boundary reads as deliberate.
- Cat Lock release: GUI button or physical emergency chord only.
  (Stage 2 may add enable-only; release stays physical.)
- Arbitrary key injection (`SendInput` as a service): never. Rules
  are declarative; the keyboard does not become an emulator API.
- Raw keystroke stream or usage statistics: never. Key frequency is
  a typing fingerprint.
- Per-device input attribution over the protocol: the hook has no
  device handle, so real-time attribution cannot be guaranteed
  without a driver. Device identity and connection state only.

## Doctor evidence labels

`observed` means directly measured (hook thread alive, observer
enumerated N devices, persist succeeded). `inferred` means the best
available signal with a known blind spot: Windows can silently
remove a low-level hook and userspace cannot detect it, so doctor
never claims "every key is being seen". Agents must not upgrade
inferred checks into observed facts when reporting.

## Roadmap

- Stage 2 (writes, not in this change): profile activation with
  pinned/auto modes, rule CRUD with dry-run/diff/apply against the
  published schema, `simulate` on the shared engine, change receipts
  with limited undo, Cat Lock enable-only with optional TTL. Undo,
  rollback, automation, and TTL must never restore or release an
  emergency unlock or Cat Lock: that latch is one-way.
- Stage 3: `keyglow-cli mcp` stdio adapter over the same pipe.
- NSIS bundling of `keyglow-cli.exe` is not wired yet; CI ships it in
  the `keyglow-windows` artifact next to the portable exe with
  SHA256 sums. Wiring it into the installer needs a sidecar/resource
  decision so local `tauri build` does not break without a prebuilt
  CLI.

## Verification status

Protocol and CLI crates have unit tests (envelope, error codes,
no-keystroke field pinning, arg parsing, mock-server client flow,
embedded schema identity). The app-side schema sync test pins
`docs/schema/settings.schema.json` to the serialized model. Live
pipe behavior on a real Windows session (status/devices/watch,
other-account refusal, emergency event delivery) is Test 27 in
`docs/TEST-CHECKLIST.md` and is not yet verified on hardware.
