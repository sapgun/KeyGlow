# Agent-native surface (stage 2: reads + validated writes)

KeyGlow exposes a local control surface so an AI agent (or a script)
can read runtime state and make validated changes without clicking
the GUI. Stage 1 was read-only; stage 2 adds plan preview/apply/undo,
profile activation, and Cat Lock enable-only. This document is the
contract; the wire types live in `crates/keyglow-protocol`, the
published schemas in `docs/schema/`, and an agent-facing skill in
`skills/keyglow/`.

## Shape

```text
agent / script
  -> keyglow-cli.exe (console subsystem, separate binary)
  -> NDJSON over \\.\pipe\KeyGlow.v1.<session-id>
  -> ipc server threads -> control::service (reads)
                        -> control::write (validated writes)
                        -> AppState (same paths as GUI commands)
```

- The CLI is a separate console-subsystem binary because the Tauri
  app is `windows_subsystem = "windows"`, where shell stdout piping
  and exit waiting are unreliable.
- `crates/keyglow-protocol` is the shared contract (envelope,
  structured errors, capabilities, plan operations, state/device/
  doctor schemas). It is a detached crate (`[workspace]` table) so
  the Tauri crate keeps its target dir and CI installer paths.
  `keyglow-cli` is detached the same way.
- No daemon, no Windows service: the hook and Raw Input require an
  interactive session, so the tray-resident app process owns the
  pipe. No TCP port, no account, no cloud, no telemetry.
- settings.json stays app-written only. Agents read the published
  JSON Schema to understand it; they change settings through plans,
  never by editing the file under the app.
- Writes run on IPC connection threads through the same validation,
  profile-apply, persist, and runtime-revision ordering as GUI
  commands. The hook callback is never involved. The GUI receives
  the same `profile:changed` / `keyboard:state-changed` /
  `keyboard:cat-lock` events a GUI command would emit.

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
  otherwise. The real boundary is the protocol: validated writes
  only, and boundary methods that do not exist at any privilege.
- NDJSON frames, one JSON object per line, 64 KiB cap enforced on
  read and write. First request on a connection must be `hello`
  (protocol version + capabilities negotiation). Fields are
  additive-only within v1; unknown fields are ignored.
- Capabilities advertise `methods`, `operations`, `forbidden`
  (representative boundary names), `features`, `planTtlSec`, and
  `catLockTtlMaxSec`. Stage 1 advertised a `read_only` feature;
  its absence plus `write`/`plans`/`undo` features mark stage 2.

## Read methods

| Method | Result | Notes |
| --- | --- | --- |
| `hello` | capabilities | Must be first. `params.protocolVersion` mismatch is `version_mismatch`. |
| `capabilities` | capabilities | Protocol version, server version, methods, operations, forbidden names, features. |
| `status` | state snapshot | Hook, effective/selected profile, match reason, Cat Lock, layer, counts, epoch/revision stamps. |
| `devices.list` | device list | Identity only. No last-key or last-seen field exists. |
| `doctor` | doctor report | No-keylog diagnostics; each check labels evidence `observed` or `inferred`. |
| `schema.get` | JSON Schema | `params.name`: `settings` or `protocol`. |
| `events.subscribe` | state snapshot, then event stream | Snapshot first, then NDJSON events with monotonic `seq` and epoch/revision stamps, 30 s heartbeat. |

## Write methods

| Method | Params | Result |
| --- | --- | --- |
| `plan.preview` | `{operations: [...]}` | plan preview (below). Side-effect free. |
| `plan.apply` | `{planId, expectedRevision, requestId}` | change receipt |
| `change.undo` | `{changeId, requestId?}` | change receipt for the undo |
| `profiles.activate` | `{profileId, mode: pinned\|auto, requestId?}` | change receipt |
| `profiles.resume_auto` | `{requestId?}` | change receipt |
| `cat_lock.enable` | `{ttlSec?, requestId?}` | change receipt (never undoable) |

The direct methods are one-operation writes sharing the plan
machinery: same validation, receipt, and undo rules. Prefer
preview/apply for anything multi-step or destructive; the diff is
the review surface.

### Plans

A plan is an `operations` array (max 64). Operation vocabulary:

| Operation | Fields | Meaning |
| --- | --- | --- |
| `key.disable` | `profileId?`, `key` | Disable a key on a profile (default: effective profile). |
| `key.enable` | `profileId?`, `key` | Re-enable a key. |
| `remap.set` | `profileId?`, `from`, `to` | Create or replace the rule for `from`. |
| `remap.delete` | `profileId?`, `from` | Delete the rule for `from`. |
| `profile.activate` | `profileId`, `mode` | `pinned`: manual override. `auto`: selection becomes the fallback and automation resumes. |
| `profile.resume_auto` | — | Clear manual override and safety pause; re-evaluate the current app. |
| `cat_lock.enable` | `ttlSec?` | Enable Cat Lock, optionally with an auto-release timer (1–3600 s). |

Macro and layer operations do not exist in stage 2 and return
`unknown_operation`. Boundary operations (`cat_lock.disable`,
`emergency.unlock`, key injection, epoch reset) return `forbidden`
under any name.

`plan.preview` simulates the operations in order against a copy of
the current configuration using the GUI validators (one key, one
role across remap/macro/layer/disabled) and returns:

- `planId`, `baseRevision` (runtime revision validated against),
  `expiresInSec` (300),
- `diff`: one entry per operation with `summary`, `before`,
  `after`, `changed` (no-ops are shown and do not count),
- `changeCount`, `invariants` check lines, `undoable`.

Safety invariants, checked at preview and again at apply: a plan
cannot disable or remap the emergency chord's main key or the
legacy backup F12. The physical escape hatch stays reachable no
matter what a plan does. (The GUI can still do this by hand; the
agent surface is deliberately stricter.)

`plan.apply` requires the `planId`, `expectedRevision` equal to the
preview `baseRevision`, and a `requestId` idempotency key. If the
runtime revision or safety epoch moved since preview (GUI edit,
app-rule switch, emergency unlock), apply returns `conflict` and
nothing is applied; re-preview. A retry with the same `requestId`
returns the original receipt instead of applying twice. Plans
expire after 300 s (`not_found` afterwards) and are consumed by a
successful apply. Plans and receipts are runtime-only and die with
the process.

The change receipt distinguishes `accepted` (validated and taken),
`applied` (runtime state mutated), and `persisted` (settings.json
written), and carries `changeId`, `baseRevision`,
`resultRevision`, `summary`, `changeCount`, `undoable`, and
`appliedAt` (unix seconds). A disk failure still leaves the change
applied, exactly like a GUI command; `persisted: false` with
`persistErrorKind` says so instead of hiding it.

### Undo

`change.undo` restores exactly the fields the original change
touched (per-profile disabled keys and remappings, profile
selection and manual override) as a new change with its own
receipt (`undoesChangeId` set); the undo is itself undoable.
Later unrelated edits survive. Undo is refused (`validation_failed`)
when restoring would now conflict, for example a key that gained a
macro/layer role since the change.

One-way latches stay one-way:

- A plan containing `cat_lock.enable` is never undoable, including
  its other operations. Split the plan if the rest needs undo.
- A change that cleared a safety pause (`profile.resume_auto` or
  `profile.activate` with `mode: auto` while paused) is not
  undoable: undo cannot re-pause automation.
- Undo never touches the safety epoch, and while automation is
  safety-paused it restores configuration only; the effective
  profile stays Default until an explicit resume.

### Cat Lock TTL

`cat_lock.enable` with `ttlSec` arms an auto-release timer in the
app (cap 3600 s). Expiry releases the lock through the normal
runtime path with GUI events. The physical emergency chord and the
GUI button always win sooner: any manual toggle, emergency
convergence, or newer agent enable invalidates the armed timer, so
it can never release a lock it did not arm. Without `ttlSec`, the
lock stays until the GUI button or the physical chord releases it.
There is no release method at any privilege.

### Profile activation modes

- `pinned` mirrors a GUI profile selection: the profile becomes
  the persisted selection and a manual override that outranks app
  rules until an explicit resume. It does not clear a safety pause.
- `auto` makes the profile the persisted fallback selection and
  resumes automation: manual override and safety pause clear, and
  the current foreground app is re-evaluated immediately, so an app
  rule may immediately make a different profile effective.
- `profiles.resume_auto` is the resume half on its own (same as
  the GUI resume button).

## CLI

```text
keyglow-cli status|devices|watch|doctor|capabilities [--json]
keyglow-cli schema [settings|protocol]
keyglow-cli plan preview [--file plan.json] [--json]   # stdin without --file
keyglow-cli plan apply --plan-id ID --expected-revision N [--request-id ID] [--json]
keyglow-cli undo --change-id ID [--request-id ID] [--json]
keyglow-cli profile activate <id> [--pinned|--auto] [--json]
keyglow-cli profile resume-auto [--json]
keyglow-cli cat-lock enable [--ttl SECONDS] [--json]
```

Human output by default, `--json` for machines, `watch` always
NDJSON. `schema` answers from embedded copies and works with the
app closed. Plan JSON is `{"operations":[...]}` or a bare array.
`plan apply` generates a request id when omitted and prints it in
the receipt.

Exit codes: 0 success, 2 usage/validation/conflict, 3 boundary
refusal (unknown or forbidden method), 4 app not running, 1 other
errors. Structured errors go to stderr as one JSON object
(`{"error":{"code":...,"message":...}}`); branch on `code`. Codes:
`invalid_request`, `unknown_method`, `forbidden`,
`version_mismatch`, `app_not_running` (client-side only),
`conflict`, `unknown_operation`, `validation_failed`, `not_found`,
`internal`.

## Events

State metadata only: `snapshot`, `state_changed`,
`profile_changed`, `layer_changed`, `cat_lock_changed`,
`device_changed`, `hook_status_changed`,
`emergency_epoch_bumped`, `resync_required`, `heartbeat`.

Events are derived by diffing service snapshots on a watcher thread
(250 ms), not by subscribing to GUI emit sites: emits are scattered
across command handlers and physical layer switches have no emit
site, so diffing is the only uniform source. Agent writes therefore
appear in the stream like any other state change. Publishing is a
bounded in-memory queue push (64 per subscriber); a lagged
subscriber gets `resync_required` with a fresh snapshot instead of
backpressuring anyone. The hook callback is never involved.

No keystroke, scan-code, pressed-key, or input-timing data exists in
any event, device, status, or doctor payload. A protocol-crate test
pins the field names.

## Boundaries that never open

- Emergency unlock trigger or bypass, safety-epoch reset: physical
  chord only; injected input never counts, and no protocol method
  or plan operation changes that. Names like `emergency.unlock`
  return `forbidden`, not `unknown_method`, so the boundary reads
  as deliberate.
- Cat Lock release: GUI button, physical emergency chord, or TTL
  expiry of a lock the agent itself armed. Enable-only over the
  protocol.
- Arbitrary key injection (`SendInput` as a service): never. Rules
  are declarative; the keyboard does not become an emulator API.
  Macros cannot be triggered remotely either.
- Raw keystroke stream or usage statistics: never. Key frequency is
  a typing fingerprint.
- Per-device input attribution over the protocol: the hook has no
  device handle, so real-time attribution cannot be guaranteed
  without a driver. Device identity and connection state only.
- Emergency escape keys in plans: a plan cannot disable or remap
  the configured emergency main key or the backup F12.

## Doctor evidence labels

`observed` means directly measured (hook thread alive, observer
enumerated N devices, persist succeeded). `inferred` means the best
available signal with a known blind spot: Windows can silently
remove a low-level hook and userspace cannot detect it, so doctor
never claims "every key is being seen". Agents must not upgrade
inferred checks into observed facts when reporting.

## Roadmap

- Stage 3: `keyglow-cli mcp` stdio adapter over the same pipe;
  macro/layer plan operations and `simulate` on the shared engine
  are candidates, each behind the same preview/apply contract.
- NSIS bundling of `keyglow-cli.exe` is not wired yet; CI ships it in
  the `keyglow-windows` artifact next to the portable exe with
  SHA256 sums. Wiring it into the installer needs a sidecar/resource
  decision so local `tauri build` does not break without a prebuilt
  CLI.

## Verification status

Protocol and CLI crates have unit tests (envelope, error codes,
no-keystroke field pinning, plan parsing/invariants, arg parsing,
mock-server preview/apply/undo/conflict/idempotency flow, embedded
schema identity). The app-side schema sync test pins
`docs/schema/settings.schema.json` to the serialized model and the
protocol schema's method/operation/error-code tables to the
protocol crate. App-side write-service tests cover preview/apply,
idempotency, revision conflict, invariant rejection, undo scope,
Cat Lock TTL expiry, and profile activation modes. Live pipe
behavior on a real Windows session is Test 27 (reads) and Test 28
(writes) in `docs/TEST-CHECKLIST.md` and is not yet verified on
hardware.
