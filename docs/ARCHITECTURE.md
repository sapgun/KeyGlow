# KeyGlow architecture

```
KeyGlow
│
├── Frontend (React + TypeScript + Vite + Tailwind + Zustand)
│   ├── Keyboard renderer (data-driven)
│   ├── Layout / profile selectors
│   ├── Status, tray-adjacent window chrome
│   └── layouts/*.json
│
├── Tauri IPC
│   ├── commands: get_app_state, set_key_enabled, enable_all_keys,
│   │             profiles, layout, autostart
│   └── events: keyboard:key-down, keyboard:key-up,
│               keyboard:state-changed, keyboard:emergency-unlock,
│               profile:changed
│
├── Rust core
│   ├── keyboard/keycodes.rs   stable IDs ↔ Windows VK/scan
│   ├── keyboard/engine.rs     enable/disable + stuck-key state machine
│   ├── keyboard/hook.rs       WH_KEYBOARD_LL callback + hook thread
│   ├── keyboard/safety.rs     emergency-unlock safety epoch + claim
│   ├── profiles/              JSON persistence
│   └── commands/              IPC
│
└── Platform
    └── Windows input backend (SetWindowsHookExW)
```

## Windows APIs actually used

| API | Role |
| --- | --- |
| `SetWindowsHookExW(WH_KEYBOARD_LL, …)` | Install the low-level keyboard hook |
| `CallNextHookEx` | Forward events that should reach Windows |
| `UnhookWindowsHookEx` | Clean shutdown |
| `GetMessageW` / `TranslateMessage` / `DispatchMessageW` | Hook thread message loop |
| `PostThreadMessageW(WM_QUIT)` | Ask the hook thread to exit |
| `KBDLLHOOKSTRUCT` (`vkCode`, `scanCode`, `flags`) | Identify the physical key |

| `SendInput` | Inject a remapped target key (S8; scancode, one `INPUT` per event, synchronous in the callback) |
| `GetAsyncKeyState` | Startup stuck-key sweep: skip keys reported as physically held (S8) |

No registry remapping, no kernel driver, no `MapVirtualKey` injection.
`SendInput` arrived with S8 remapping (userspace only); it is the only
synthetic-input API in the app.

## How a disabled key is intercepted

1. The UI calls `set_key_enabled(code, false)`.
2. Rust stores that key in `FilterEngine.disabled` (a 104-slot boolean array).
3. The same list is saved on the active profile in `settings.json`.
4. The next `WH_KEYBOARD_LL` callback maps `(vk, scan, extended)` to a `KeyCode`.
5. If the key is disabled and this is a down/repeat whose matching down was not previously forwarded, the callback **returns 1** and does not call `CallNextHookEx`.
6. Ordinary applications therefore receive nothing.

## Key-down / key-up state machine

Each key tracks:

- `physical_down` — the key is currently held on the hardware
- `forwarded_down` — a down event was already delivered to Windows

| Event | Rule |
| --- | --- |
| Down, enabled | Forward, set `forwarded_down` |
| Down, disabled | Consume |
| Repeat while held after disable | Consume extra repeats, keep `forwarded_down` |
| Up, down was forwarded | **Always forward** (prevents stuck Ctrl/Shift/Alt/Win) |
| Up, down was consumed | Consume |
| Up with no prior down | Forward (safer than swallowing an unmatched up) |

## Emergency unlock

`Ctrl + Shift + F12` is evaluated from **physical** down state, even if those keys are disabled. The chord itself cannot be turned off in a profile. Completing the chord:

1. `enable_all()` inside the hook — physical input recovers immediately, on the hook thread.
2. The hook bumps the **safety epoch** (one atomic increment) and wakes the safety worker over an unbounded channel. No blocking sends, no file or UI work in the callback.
3. The **safety worker** (`keyglow-safety` thread) converges config + controller + persist on its own thread, then posts UI/tray updates to the main thread. It claims each epoch exactly once, so rapid repeated presses coalesce and a delayed UI thread can never lose the unlock.
4. The `EmergencyUnlock` queue event is only a best-effort UI hint now: if the event queue is saturated and drops it, the epoch latch is authoritative. The event pump keeps an exactly-once fallback claim in case the worker is gone.

Converged state: Default profile selected, its disabled list cleared, all keys enabled, settings persisted (best-effort: a persist failure is logged but never re-blocks input), UI notice + tray refreshed.

### Stale commands after emergency

Mutating commands (`set_key_enabled`, `enable_all_keys`, `set_cat_lock`, profile select/create/duplicate/delete/reset) record the safety epoch on entry and re-check it after mutating and after persisting. If an emergency press landed in between, the command's intent is discarded and the safe state is force re-asserted (controller + config + persist + UI/tray), so a stale profile/key-disable command can never re-disable keys after the unlock — including on the next launch (a stale write that raced the worker's persist is repaired, not left on disk).

## Profiles

Stored as JSON. Layout and disabled-key set are separate fields. Built-in profiles:

- Default — all keys enabled
- Gaming — Left/Right Windows disabled (demonstration)
- Coding — all keys enabled

## Concurrency

- Hook callback: `parking_lot::Mutex<FilterEngine>` held only for the decision. On emergency the callback additionally performs exactly one atomic epoch increment, one non-blocking wake send, and one `try_send` — never file, network, UI, or blocking channel work.
- Events: `sync_channel(1024)` + `try_send` (drops if the UI is stuck; input is never delayed). Key down/up pulses are lossy by design; the emergency signal is not — it rides the safety epoch latch.
- Safety wake: unbounded `mpsc::channel::<()>`; `send` from the hook never blocks.
- Persistence: only from command/event/safety-worker threads, never from the hook.
- Convergence protocol (P2): `SafetyState` separates election from completion.
  `claim_reconcile(epoch)` elects a converger (exactly once per epoch);
  the actual work runs under `convergence_lock()` (blocking) or
  `try_convergence_lock()` (never blocks; UI thread), and only then does
  `complete_reconcile(epoch)` advance the truthful completion marker
  (`reconciled_epoch()`). The worker loops on `pending_epoch()`, so an
  epoch elected-but-never-worked is never silently lost, and convergence
  work for different epochs never overlaps. See "ADR: safety convergence
  claim/completion (P2)" below.

## ADR: safety convergence claim/completion (P2)

**Defect (reproduced):** `claim_reconcile` advanced the completion marker
(`reconciled_epoch()`) before the config/controller work actually ran.
Claim unit tests passing did not prove that different epochs' full
convergence was serialized — and the worker's claim-then-skip pattern meant
an epoch elected-but-never-worked could be silently lost.

**Design:** `SafetyState` now carries three markers:

- `epoch` — bumped by the hook (one atomic increment).
- `claimed` — election marker, written by `claim_reconcile` (exactly-once).
- `completed` — truthful completion marker, written only by
  `complete_reconcile`, after the work, under the convergence lock.
  Monotonic: a late straggler never moves it backwards.

Plus `convergence: Mutex<()>` serializing the work across the safety
worker, the event-pump fallback, and the stale-command path:

- Worker (background thread): loops on `pending_epoch()`; takes the
  blocking lock; re-checks; claims; runs `emergency_unlock()`; completes;
  repeats if a newer epoch landed mid-work.
- Pump fallback (UI thread): only if `reconciled_epoch() < epoch`, and only
  via `try_convergence_lock()` — never blocks the UI. If the worker is
  mid-convergence, the pump skips; the worker picks up the latest epoch.
- Stale-command path (command pool): takes the blocking lock and forces
  re-convergence, then completes.

**Wake channel evaluation (P2):** the wake path is an unbounded
`std::mpsc::Sender<()>`. It never blocks the hook (no capacity to wait on),
but it is *not* allocation-free (one node allocation per `send`) and *not*
lock-free (brief internal queue lock). The worker's `try_recv` drain
coalesces rapid presses, so the queue stays ~empty at human press rates; a
failed `send` (worker gone) is ignored because the epoch latch plus the pump
fallback still converge. Measured on Linux (std mpsc, release): 2000 rapid
`trigger()+send()` calls cost p50 90ns / p99 230ns / max 6.7us per call —
negligible against the hook timeout, but the stress run also showed the
queue reaching depth 938 when the worker is slow, proving it is *not*
bounded. No change: the cost is negligible at human press rates and the
hook already does more (engine lock, key identification). Do not claim
allocation-free/lock-free/bounded.

## ADR: UI snapshot/event ordering (P3)

**Defect (reproduced in tests):** the local command counter (`cmdRev`)
could not order `hydrate()` or native events — they bypass it. A hydrate
requested before an emergency but resolved after it overwrote the safe
state with pre-emergency disabled keys; a `keyboard:state-changed` event
from the previous profile arriving after a profile switch overwrote the
new profile's state; and a pressed-snapshot response older than an
already-processed key-down dropped the physically held key.

**Design:** native issues one ordering stamp; the UI applies data only
when the stamp is not older than what is displayed.

Native (`AppState`):

- `safety.epoch()` — latest emergency recorded by the hook.
- `safety.reconciled_epoch()` — highest epoch fully converged (P2).
- `runtime_revision: AtomicU64` — bumped once per runtime-state mutation
  (every mutating command, emergency convergence), regardless of whether
  the change reached the disk.

`AppSnapshot` carries `safetyEpoch`, `safetyReconciled`, `runtimeRevision`.
State-affecting events carry the same stamp:

- `keyboard:state-changed` → `{ keys, safetyEpoch, runtimeRevision }`
- `keyboard:cat-lock` → `{ locked, safetyEpoch, runtimeRevision }`
- `keyboard:emergency-unlock` → `{ epoch, runtimeRevision }` — emitted
  only after the epoch fully converged, so it is authoritative truth.
- `keyboard:key-down` / `keyboard:key-up` → `{ code, seq }` — the
  engine's event sequence for that press.

UI rule (single rule, applied to command responses, hydrate snapshots,
and native events): apply only if
`(epoch, rev) >= (appliedEpoch, appliedRev)`, epoch compared first.
Otherwise discard. The emergency event floors the stamp to the converged
epoch, so anything older (a late hydrate, a stale response) is dropped
instead of overwriting the safe state.

Two revisions, never confused:

- `runtimeRevision` — orders runtime state for the UI. Bumped on every
  mutation, even when persist fails (emergency best-effort) or never
  happens (cat lock). Never compare against `configRevision`.
- `configRevision` (`persisted_revision`) — counts successful disk writes
  only. Answers "is the file in sync?", not "what is the newest state?".

Pressed keys live in a separate sequence domain: the UI keeps the last
native `seq` per key. A snapshot older than a processed key event must
not drop that key (order inversion); a newer snapshot governs. Missing
events are recovered by the next snapshot, which always carries a stamp
at least as new as any event it postdates.

Command responses for the three value-returning commands
(`set_key_enabled`, `enable_all_keys`, `set_cat_lock`) now return their
payload with the stamp (`{ keys, safetyEpoch, runtimeRevision }` /
`{ locked, safetyEpoch, runtimeRevision }`) and go through the same gate
— no separate "response is newer than the event" logic, no extra IPC.

**Not claimed:** physical 10-second hold display and dropped key-up
recovery are covered by automated ordering tests
(`scripts/test-store-contract.mjs`, run in CI via `npm test`), but the
real 10s hold and the real dropped key-up still need the physical rig
(Test 13/14) — automated and physical are recorded separately.

## ADR: safe settings replace (HF-02)

`profiles/storage.rs::atomic_write` replaces `settings.json` as follows:

1. Serialize to a temp file **next to the target** (same volume) under a
   unique name (`settings.json.tmp.<pid>.<counter>.<nanos>`). Concurrent
   writers never share a temp file.
2. `sync_all` the temp file (best-effort durability, not a power-loss
   proof — do not claim power-loss durability from unit tests).
3. `std::fs::rename` the temp over the target. On Windows this maps to
   `MoveFileExW` with `MOVEFILE_REPLACE_EXISTING`; on the same volume the
   destination is replaced atomically — readers see either the old or the
   new file, never a torn or missing one.
4. The existing file is **never deleted first**. If the rename fails, the
   original is untouched, the temp is cleaned up, and an error is returned.

All writes go through `AppState::persist`, which holds a single writer
mutex across the config clone + save, so concurrent commands serialize
instead of interleaving. Each successful persist bumps
`persisted_revision`; failures are recorded (`persist_error`,
`persist_error_kind`) and surfaced to the UI with a retry action — the
physical input state is never rolled back because the disk write failed.

## ADR: settings migration and activation policy (HF-06)

- `AppConfig::migrate` runs at load: older versions normalize to the
  current schema (sequential per-version arms can be added later);
  **newer versions are never silently downgraded** — the config is kept
  read-only in memory (`future_version`), and `persist` refuses to
  overwrite the file until the app is updated.
- `AppConfig::normalize` repairs a current-version file: profiles exist,
  profile ids are unique, the Default profile is restored if missing,
  per-profile layouts are validated, unknown key ids are dropped, and the
  selected profile exists.
- Activation invariant: `selected_layout == current_profile.layout`,
  enforced by the single `AppConfig::activate_profile` policy used by
  select / duplicate / create / delete-fallback / emergency unlock.

## Rollback policy (HF-03)

- Normal edits apply optimistically to runtime + in-memory config, then
  persist. On persist failure the applied state stays (it is the truth the
  user sees) and the UI shows an error banner with Retry and Enable-All
  actions; the unsaved state persists across hydrates until a retry
  succeeds. Restart loads the last good file from disk.
- Emergency unlock and Enable-All are never cancelled by a persist
  failure: physical input recovery is unconditional (HF-01 contract).

## Pressed-state sync (HF-04)

- The 8-second UI timer is NOT a release timer anymore. After 8s without a
  key-up, the UI marks the key stale (dashed pulse + "verifying hold" label)
  and queries the native pressed snapshot (`get_pressed_snapshot` IPC).
- The native side exposes `FilterEngine::pressed_keys()` (the hook's
  `physical_down` array) and a per-event `event_seq` sequence number through
  the `KeyboardController` trait. The snapshot is authoritative; the event
  channel stays lossy for glow hints.
- Native confirmation keeps the glow and re-arms the check; a native
  "released" answer clears it. A failed query keeps the glow and retries:
  the UI never drops a physically held key on suspicion.
- `resyncPressed()` reconciles on window focus, visibility change, and
  after emergency unlock — the moments key-up events are most likely lost.
- Repeat events are still not emitted by the engine (first-down pulse
  only); long holds are covered by the stale-check loop instead.

## Command revision guard (HF-05)

- Every mutating store command takes a monotonically increasing revision
  (`cmdRev`) when it starts and applies its response only if no newer
  command began meanwhile. Rapid double-clicks therefore always converge to
  the latest click; a late response can never overwrite fresher state.
- `showEmergency()` invalidates all in-flight commands, mirroring the
  native `discard_stale_command` at the UI layer: a stale toggle response
  can never undo an emergency unlock.
- Authoritative snapshots (`hydrate`, native `state-changed` events) bypass
  the guard — they are the truth, not a guess.
- `setLocale`/`setTheme`/`setAutostart` roll back to the previous value on
  failure (HF-03 pattern reused).
- Event subscription uses `Promise.allSettled`: a single failing listener
  no longer leaks the already-registered ones, and the failure is shown in
  a translated banner (HF-09 follow-up).

## ADR: Content Security Policy (deferred — HF-09)

`tauri.conf.json` ships with `csp: null`, meaning Tauri injects no CSP.
This is a deliberate deferral, not an oversight.

2026-11-18 finding — the old candidate policy is **disproven**, not just
unverified. Evidence from the pinned toolchain itself:

- Tauri 2.11.5 (Cargo.lock) `scripts/ipc-protocol.js`: every `invoke`
  goes through `fetch(convertFileSrc(cmd, 'ipc'))`, i.e. a `POST` to
  `ipc://localhost/<cmd>` (`src/ipc/protocol.rs` handles that URI).
  `fetch` is governed by CSP `connect-src`, which falls back to
  `default-src`.
- `default-src 'self'` covers only the app origin
  (`https://tauri.localhost` in production,
  `http://127.0.0.1:5173` in dev). `ipc://localhost` is a different
  scheme and is **not** covered by `'self'`.
- The pinned `@tauri-apps/api` 2.11.1 says so itself (`core.js:207`):
  example CSP `"default-src 'self' ipc: http://ipc.localhost; img-src
  'self' asset: http://asset.localhost"`.
- Consequence of applying the old candidate
  (`default-src 'self'; script-src 'self'; style-src 'self'
  'unsafe-inline'`): every invoke fetch would be CSP-blocked and the
  runtime would silently fall back to the `postMessage` IPC path for
  every call (`ipc-protocol.js` has that fallback, with only a console
  warning). The app would keep working on a degraded path with no test
  catching it — exactly the silent-breakage risk this ADR warned about.

Static surface re-checked 2026-11-18 (still clean): no inline scripts,
no `innerHTML`/`dangerouslySetInnerHTML`, no `eval`/`new Function`, no
external URLs, no `<img>` tags, no `convertFileSrc`/`asset:` use in
`src/`; the Vite production bundle is one external module script plus
one external stylesheet, favicon is same-origin `/icon.png`. So
`script-src 'self'` and `style-src 'self' 'unsafe-inline'` remain
plausible; the blocker is `connect-src` / the `ipc:` scheme.

- Decision: keep `csp: null`. Do not apply either the old candidate or
  the corrected one below without a real Windows Tauri run.
- Corrected candidate to verify (do not apply blind):
  `default-src 'self' ipc: http://ipc.localhost; script-src 'self';
  style-src 'self' 'unsafe-inline'; img-src 'self' asset:
  http://asset.localhost` (Tauri's own example, extended with the
  existing style rule; `asset:` is included defensively — the app
  currently uses no asset-protocol images, confirm and tighten if
  possible).
- Verification gate (all required before keeping any CSP): real Windows
  `tauri build`; open DevTools and confirm zero CSP violations; confirm
  IPC uses the fetch path (no "IPC custom protocol failed" warning,
  which would mean the policy silently forced the postMessage
  fallback); smoke-test every IPC command (`get_pressed_snapshot`,
  profile CRUD, autostart, locale/theme) plus the Cat Lock and
  emergency flows; repeat for dev (`http://127.0.0.1:5173`) and
  production (`https://tauri.localhost`) origins.

## ADR: hook lifecycle contract (HF-07)

The keyboard hook thread (`keyboard/hook.rs`) has exactly one supported
lifecycle per process: `Idle -> Starting -> Running -> Stopping -> Stopped`,
with `Failed` reachable from `Starting` (install failed) or from
`Running`/`Stopping` (the thread died on its own). The transition table is
owned by `keyboard/hook_lifecycle.rs` and unit-tested without Windows
(`cargo test` runs it on Windows CI too).

Decisions and why:

- **No in-process restart.** `SHARED` is a `OnceLock` and `WH_KEYBOARD_LL`
  is process-global; teardown/reinstall races (in-flight callbacks during
  `UnhookWindowsHookEx`, the message-queue race below) make restart unsafe.
  A second `start_hook` is rejected with an explicit error telling the
  operator to restart the app. The old code silently ignored the new
  handles via `OnceLock::set`, which would have left a caller believing its
  engine was hooked.
- **Queue-readiness race closed.** `PostThreadMessageW` to a thread without
  a message queue fails and the message is *lost* (not delivered later).
  The thread now calls `PeekMessageW(..., PM_NOREMOVE)` to force-create its
  queue *before* reporting ready, so a shutdown issued right after start
  cannot lose `WM_QUIT` and hang the `JoinHandle` join. A failed post is
  still logged loudly instead of silently.
- **Unexpected thread death is surfaced, not silent.** The thread reports
  its terminal state exactly once (`HookExit { requested, error }`), panics
  included (the body runs inside `catch_unwind`; thread death also makes
  Windows drop the low-level hook with it). A watcher thread records the
  exit in the lifecycle machine and, on a newly surfaced failure, flips
  `hook_active` to false, sets `hook_error`, and emits
  `hook:status-changed` so the UI updates without waiting for a snapshot
  poll. The ready handshake intentionally has no timeout: `SetWindowsHookExW`
  is synchronous and non-blocking, and a timeout would orphan the thread
  with the hook installed and no owner.
- **The hook callback is untouched.** No disk, network, UI, or blocking
  channel work was added to the hot path; the exit report and the watcher
  run once at thread teardown.

Detection limits (documented honestly, not claimed otherwise):

- A dead hook *thread* is detectable (above). But Windows can also
  **silently remove the hook while our thread keeps running** (e.g. under
  timeout pressure), and there is no userspace API that reports "my
  `WH_KEYBOARD_LL` hook is still installed". A heartbeat only proves the
  thread is alive, not that Windows still calls the hook — we do not claim
  otherwise.
- Consequence: if keyboard control silently stops working, the UI may still
  show "active". The recovery guidance is to restart the app (tray Exit,
  then relaunch); the emergency shortcut itself depends on the hook, so a
  silently-removed hook also disables emergency unlock until restart. This
  is a platform limitation, not something a userspace watchdog can fix.

## ADR: per-app profiles (S5)

The foreground observer (`platform/foreground.rs`) and the rule resolver
(`profiles/app_profiles.rs`) switch the effective profile when the
foreground app changes. The hook callback is untouched: it never looks up
a process or evaluates a rule. The observer runs on its own thread and the
resolver is pure logic; only the outcome (which profile is effective) is
applied to the engine.

Decisions and why:

- **Polling, not a WinEventHook.** The observer polls
  `GetForegroundWindow` every 50ms and debounces 200ms before committing
  a change. A `WinEventHook` callback would run on a system thread and
  need the same debounce plus cross-thread delivery anyway; polling keeps
  the whole path on one thread we own, and a missed poll costs at most
  50ms. The debounce (not the poll) is what stops Alt+Tab flurries from
  thrashing profiles: only the app still in front after 200ms wins.
- **Match on the exe path only, never the window title.** Titles change
  with the open document and are user-controlled text; the normalized exe
  path (lowercased, `/` → `\`, trimmed) is stable. A rule stores the full
  path as typed; matching compares normalized forms, so
  `C:/Games/Game.EXE` and `c:\games\game.exe` are the same rule.
- **Effective profile is runtime-only; `selected_profile` is the manual
  choice.** Foreground switches change only the controller key state and
  the in-memory runtime; `settings.json` is never written for a switch
  (a state test asserts the file bytes are unchanged). The persisted
  `selected_profile` keeps its meaning: what the user picked by hand.
- **Priority: Cat Lock > safety pause > manual > app rule > Default.**
  Cat Lock is engine-level and no switch can clear it. After an
  emergency unlock the runtime is paused on Default until the user
  explicitly resumes — a foreground change must never silently undo an
  emergency. A manual selection beats any rule and survives foreground
  changes; only `resume_auto_profile` clears both the manual override and
  the pause, then re-evaluates the current app immediately.
- **Duplicate rules: highest priority wins; ties go to the first rule in
  the list.** An exact duplicate (same exe + same profile + same enabled
  state) is collapsed to the first entry at normalize time, so the stored
  list never carries dead copies.
- **Validation at the boundary.** Saving a rule that points at a profile
  that does not exist is rejected; deleting a profile removes the rules
  that reference it. An unknown, inaccessible, or exited foreground
  process resolves to no match, which falls back to Default — never to an
  error state, and never to the previous app's profile.
- **UI propagation follows the P3 contract.** The snapshot's `profile_id`
  is the effective profile and carries `matchReason`,
  `autoProfilePaused`, `manualOverride`, `activeExe`, `appRules`, and
  `autoProfileEnabled`. A switch also emits `profile:auto-switched` with
  the P3 stamp (`safetyEpoch`, `runtimeRevision`); the store applies it
  through the same ordering gate as every other native event, so a late
  switch can never overwrite newer manual or post-emergency state.

Detection limits (documented honestly, not claimed otherwise):

- The observer sees only the foreground *window's* process. A process
  that spawns a helper exe in front (e.g. a launcher handing off to a
  game exe) switches on the helper until the game window takes focus;
  that is the correct behavior for "the app in front", not a bug.
- `QueryFullProcessImageNameW` can fail for protected processes; those
  fall back to Default. There is no userspace way to identify such a
  process's exe reliably, and guessing from the window title is
  explicitly out of scope.

## ADR: layout registry, ISO/JIS, and layout import (S6)

Builtin layouts are generated JSON under `src/layouts/`
(`scripts/generate-layouts.mjs`): 5 ANSI layouts plus fullsize ISO
(105 keys) and fullsize JIS (109 keys). The registry owns the id list
(`src-tauri/src/profiles/layout_registry.rs`,
`src/lib/layouts.ts`); the old `VALID_LAYOUT_IDS` constant is now an
alias of it. Layout packs (HHKB, Alice, split) extend the registry
later by adding ids and JSON files — no other code changes.

Decisions and why:

- **One physical key, one code; layouts differ by label.** Scan 0x2B
  is the ANSI Backslash, the ISO `#`, and the JIS `]` key. The hook
  reports all three as `Backslash`; ISO/JIS only relabel it. There is
  no `IntlHash` code.
- **Shared VKs are disambiguated by scan code.** VK_OEM_102 (0xE2)
  is the ISO extra key at scan 0x56 and the JIS ro key at scan 0x73;
  VK_OEM_5 (0xDC) is Backslash at scan 0x2B and the JIS yen key at
  scan 0x7D. `identify_key` branches on the scan code for both.
- **The tall L-shaped ISO/JIS Enter is one 1.25u x 2u rectangle.**
  The renderer draws plain rectangles, so the true L shape is
  approximated at x=13.75, which leaves a 0.25u visual gap on the Q
  row. Documented in the generator; a real L-shaped key is a renderer
  change, not a layout change.
- **JIS reuses ANSI codes by position, with JIS legends.** Backquote
  is 半角/全角, Equal is `^`, BracketLeft is `@`, BracketRight is `[`,
  Backslash is `]`. New codes are only the five extra scan codes:
  `IntlYen` (0x7D, VK_OEM_5 provisional), `IntlRo` (0x73),
  `Convert` (0x79, VK_CONVERT), `NonConvert` (0x7B, VK_NONCONVERT),
  `KanaMode` (0x70, VK_KANA).
- **Import validates twice, stores only validated JSON.** The dialog
  validates with the TS mirror (`src/lib/layout-import.ts`) so the
  user sees the reason immediately; the backend re-validates
  (`src-tauri/src/profiles/layout_import.rs`) before persisting.
  Limits: 64 KiB, 120 keys, coordinates in [0, 64], key size in
  (0, 16], id `^[a-z0-9][a-z0-9-]{0,63}$`, no builtin id collision,
  no unknown fields, no duplicate codes, no overlaps, declared
  width/height must match the keys. A failed import leaves the config
  and the selected layout untouched.
- **Preview is local state, not a layout change.** The store holds the
  validated layout in `importPreview`; applying it imports and then
  selects it. Cancelling (or closing the dialog) drops the preview;
  the original layout was never touched.
- **Custom layouts are revalidated at load.** `AppConfig::normalize`
  drops stored custom layouts that fail validation (or collide with a
  builtin id, or duplicate an id), and profiles pointing at a dropped
  layout fall back to Default. Deleting a custom layout is refused
  while any profile uses it, so no profile is left dangling.
- **The 5 ANSI layouts are pinned by golden hashes.**
  `scripts/validate-layouts.mjs` fails if any ANSI file's bytes
  change; the hashes are updated only deliberately, after review.

## ADR: layout packs — HHKB, Alice, split (Ergodox)

Builtin packs ship as generated JSON under `src/layouts/`
(`scripts/generate-layouts.mjs`): HHKB (60 keys), Alice (66 keys),
split / Ergodox EZ (76 keys). The Rust registry treats them as
builtin ids (`layout_registry.rs`); the frontend registers them
through `registerLayoutPack` (`src/lib/layout-packs.ts`, imported by
`main.tsx` before the app renders) instead of `BUILTIN_LAYOUTS`, so
the pack concept stays separate from the 5 ANSI + ISO + JIS
builtins. Pack names use the i18n `layout.<id>.*` messages when they
exist and fall back to the JSON strings otherwise. The importer
refuses pack ids as collisions on both sides; the backend
re-validates.

Sources (all geometry and key order verified against QMK, not drawn
from memory):

- HHKB: QMK `keyboards/hhkb/ansi/info.json` (LAYOUT, 60 keys) and
  its default keymap. The Deskthority wiki KLE raw data agrees,
  except the bottom row starts at x=1.5 here (the KLE author wrote
  1.55). No CapsLock key exists; ControlLeft sits in the Caps
  position. The bottom row is 11u wide starting at x=1.5.
- Alice: QMK `keyboards/tgr/alice/keyboard.json`
  (LAYOUT_alice_split_bs, 66 keys) and its default keymap. Two
  halves with a 2u centre gap and a 1u outer column at x=0 (Esc,
  PageUp, PageDown). No F row, no dedicated arrow keys (arrows live
  on the Fn layer). Split spacebar 2u + 2.75u.
- Split: QMK `keyboards/ergodox_ez/info.json` (LAYOUT_ergodox, 76
  keys) and its default keymap (LAYOUT_ergodox_pretty, same
  positions). Two 7-column halves with a 2u gap, staggered columns
  (fractional y), 1.5u-tall inner-column keys, thumb clusters.

Decisions and why:

- **One scan code, two physical keys: share the code.** Some boards
  send the same scan code from two keys, and the hook cannot tell
  them apart. Alice shares Backquote (GESC + GRV), KeyB (one per
  half), Space (both spacebars), MetaLeft (one per side of the
  spacebars). Split shares ArrowLeft, ArrowRight, Backspace, Quote,
  ShiftLeft, and Fn. Both keys carry the same code in the JSON, so
  disabling or glowing by code covers both — which is the correct
  behavior, since pressing either key reports the same code. The
  validators allow exactly these duplicates per layout
  (`duplicateAllowed` in `scripts/validate-layouts.mjs`,
  `shared_code` in `lib.rs::layouts_are_valid`); anything else is
  still a duplicate error. The importer stays strict: it rejects
  duplicate codes in custom layouts, so a user cannot import an
  Alice-style JSON — builtin packs bypass the importer.
- **Keys that send no HID code are Fn (unsupported).** Split has
  five: TG(SYMB) x2, TT(SYMB), HYPR_T(KC_NO), MEH_T(KC_NO). Mod-tap
  keys map to their tap key (CTL_T(KC_Z) -> KeyZ, LALT(KC_LSFT) ->
  ShiftLeft, LT(SYMB,KC_GRV) -> Backquote, ALT_T(KC_APP) ->
  ContextMenu). No new KeyCode was added; the 110-code catalog is
  unchanged.
- **Thumb clusters are unrotated rectangles.** The real Ergodox
  rotates them about 30 degrees; this renderer draws plain
  rectangles, so the rotation is dropped and the positions kept.
  A real rotated render is a renderer change, not a layout change.
- **The HHKB key above Enter is Delete.** That is the PFU hardware
  default (DIP switch 3 swaps it with Backspace). QMK's default
  keymap uses Backspace there instead, so the hook's scan/VK pair
  for that key must be confirmed on real hardware (Test 26).

## ADR: device identification research (S7)

Implemented (PR `codex/s7-device-observer`): `keyboard/devices.rs`
(device list state + VID/PID parsing), `platform/device_observer.rs`
(observer thread + message-only window + HID name lookup),
`commands/keyboard.rs` (`get_devices`, `device:list-changed`,
`device:key-pressed`, `device:status-changed`), `components/DevicesPanel.tsx`.
Observation only — it identifies keyboards and attributes presses;
it never blocks input. Full research findings in
`docs/DEVICE-RESEARCH.md`. Conclusions:

- **Identification is feasible; blocking is not, via Raw Input.**
  `GetRawInputDeviceList` + `GetRawInputDeviceInfo` enumerate
  keyboards with stable interface-path identities and VID/PID;
  friendly names come from SetupAPI or the HID API. A keyboard
  TLC registration (`0x01`/`0x06`, `RIDEV_INPUTSINK |
  RIDEV_DEVNOTIFY`) delivers per-device `WM_INPUT` in the
  background, with hotplug via `WM_INPUT_DEVICE_CHANGE`.
- **Raw Input cannot block input.** `RIDEV_NOLEGACY` only
  suppresses legacy messages for the registering app's own
  windows. Per-device blocking needs either a hook + Raw Input
  correlation heuristic (best-effort, racy, unproven — a
  hook-consumed key may never produce a `WM_INPUT`) or a kernel
  filter driver (robust, but driver install + signing + admin,
  against the project's no-driver premise). Do not promise
  per-device blocking; the S8 ADR must decide.
- **Integration shape, when an observer is built:** a dedicated
  invisible window on its own thread (the hook thread has no
  window, so `WM_INPUT` cannot go there), observation only,
  no touch on `SafetyState`, no `convergence_lock()`, no work
  added to the hook callback. Device attribution reaching the
  UI must carry the P3 `(safetyEpoch, runtimeRevision)` stamp
  and pass the ordering gate.
- **As built:** the observer thread (`keyglow-devices`) owns a
  message-only window (`KeyGlowDeviceObserver`), registers the
  keyboard TLC (`0x01`/`0x06`, `RIDEV_INPUTSINK |
  RIDEV_DEVNOTIFY`), and reports via the foreground observer's
  `run_on_main_thread` + direct-emit fallback. Device identity
  is the interface path (never the raw `hDevice`); friendly
  names come from `HidD_GetManufacturerString` /
  `HidD_GetProductString`, falling back to a `VID:PID` label.
  Injected input (`hDevice` NULL) and key releases are ignored;
  an unknown handle triggers a re-enumeration and one retry.
  If the thread dies or cannot start, `device:status-changed`
  fires once and the UI shows the error instead of a stale
  list. The structural limit stands: a key the hook swallows
  may never produce a `WM_INPUT`, so the observer can go blind
  exactly when filtering is active — the Devices panel says so.
- **Caveats:** phantom keyboards pollute enumeration (filter to
  devices that actually produced input); `hDevice` values are
  not stable identities; nothing in the device info says ISO
  vs JIS; friendly names are best-effort with a manual-override
  fallback.

Detection limits (documented honestly, not claimed otherwise):

- `IntlYen`'s VK_OEM_5 is provisional (AHK documents vkDCsc07D).
  The scan/VK pairs for all six new codes are unconfirmed until a
  real ISO/JIS keyboard is tested on Windows; see the S6 physical
  checklist (Test 22).
- The registry cannot tell whether a connected keyboard is actually
  ISO or JIS; the user picks the layout. A wrong pick renders fine
  but maps the extra keys to the wrong legends.

## ADR: key remapping (S8)

Implemented (PR `codex/feature-s8-remapping`): `keyboard/engine.rs`
(remap rules, held mapping, target refcount), `keyboard/inject.rs`
(`SendInput` + startup sweep), `profiles/models.rs` (validation +
load-time revalidation), `commands/profiles.rs`
(`save_remap_rule` / `delete_remap_rule`), `components/RemapPanel.tsx`.
Full decisions in `docs/ADR-REMAPPING.md`. Headlines:

- **Scope:** 1:1 single-key remaps, per-profile rules, session-global
  (not per-device). Chord remaps, macros, layers are S9. No driver,
  no admin, no registry — userspace `SendInput` only.
- **Loop prevention by construction:** the callback skips every event
  with `LLKHF_INJECTED` / `LLKHF_LOWER_IL_INJECTED` set, so an
  injected target never remaps again; no chaining (`A→B`, `B→C`
  types `b`). Injection is synchronous in the callback, at most one
  `INPUT` per event; failure fails open (forwards the physical key).
- **Pairing:** per-source held mapping snapshotted at down time plus
  a per-target refcount (shared targets allowed). Rule changes,
  profile switches, and emergency flush held remaps first; new rules
  apply to the next press only.
- **Emergency:** evaluated from physical state before any remap
  decision, always wins; flushes held remaps; rules survive the
  unlock. Cat Lock beats remap. Injected events never count toward
  the chord and never glow.
- **Cleanup:** pre-unhook flush on tray Exit; startup sweep (batched
  `SendInput` ups for all codes, skipping keys `GetAsyncKeyState`
  reports as held) covers force-kill. Hook-thread death cannot
  flush — documented residual risk.
- **Validation:** one rule per source; no disabled participants
  (either direction); `Pause` excluded both ways; toggle keys
  excluded as targets; scan-code injection with a
  `to_vk_scan`/`identify_key` roundtrip over all 110 codes.
- **Limits:** UIPI may keep injected keys from elevated apps;
  Win+L / Ctrl+Alt+Del are not remappable; no per-device remapping.

## ADR: macros, layers, QMK/VIA (S9)

Implemented (PR `codex/feature-s9-macro-layer-qmk-via`): `keyboard/macro_runner.rs`
(pure virtual-clock state machine), `keyboard/engine.rs` (evaluation
order, layer tables, tick), `profiles/qmk.rs` (QMK/VIA import/export),
`profiles/models.rs` (validation + load-time revalidation),
`commands/profiles.rs` (`save_macro` / `delete_macro` / `save_layer` /
`delete_layer`), `commands/keyboard.rs` (QMK/VIA commands),
`components/MacroPanel.tsx`, `components/LayerPanel.tsx`,
`components/QmkImportDialog.tsx`. Full format details in
`docs/QMK-VIA.md`. Headlines:

- **Scope:** per-profile macros and layers; QMK keymap.json / VIA
  JSON import/export of the base keymap and layers only. Macros are
  never imported (QMK macros are C code, not JSON). Actual QMK
  firmware flashing is out of scope: this is a Windows keyboard
  control app, not a firmware tool.
- **One key, one role:** a remap source/target, a macro trigger, a
  macro cancel key, and a layer switch key never overlap — except a
  remap target may be a macro cancel key (an injected Escape is just
  Escape, it does not cancel). The cancel key works even when the
  profile disables it.
- **Macros:** steps are `{key, action: down|up, delayMs}` (delay is
  the wait before that step). Caps: 64 steps, 5000 ms per step,
  30,000 ms per run, 16 macros per profile. A second trigger during
  a run is consumed and ignored; other physical keys keep working
  (interleaving allowed). Cancel key or emergency stops the run
  immediately and releases held step keys in reverse order. The
  same release happens on app exit, profile switch, and Cat Lock
  on. Macro output is injected input, so it never remaps (S8) — but
  it still passes the injected-lane disable / Cat Lock checks, so a
  disabled step key is dropped at the hook.
- **Clock and tick:** one shared monotonic clock
  (`engine::macro_now_ms`, process-start `Instant`) for the hook and
  the tick thread. The tick thread (`keyglow-macro`, 25 ms polling)
  calls `macro_tick_execute` with the engine lock held, so tick and
  `SendInput` are atomic (same pattern as the S8 callback).
- **Layers:** the base keymap is the profile's own disabled/remap
  table. Activating a layer replaces the current table with the
  layer's; deactivating restores the base. Hold mode activates on
  switch down and deactivates on up; toggle mode toggles on switch
  down and consumes the up. The switch key itself is consumed.
  Layer switches flush held keys first (S8 rule) and never cancel a
  running macro. A layer remap source works even if the base
  disables it (QMK meaning: the layer replaces the base keymap at
  that position) — so layer validation only rejects disabled
  *targets*. Editing rules while a layer is active resets to the
  base. The active layer id is in `AppSnapshot.activeLayerId` and
  shown in the UI.
- **QMK/VIA:** keymap.json `{"keyboard", "keymap", "layout",
  "layers": [[...]]}`; `XXXXXXX` = `KC_NO`, `_______` = `KC_TRNS`
  (inherited from the layer below; nothing at layer 0). Import
  replaces the profile's base keymap (from layer 0) and layers;
  macros are untouched. `KC_MO(n)` / `KC_TG(n)` become the layer's
  switch key (hold/toggle); a layer above 0 without a switch key,
  a switch key that only appears inside its own layer, `MO(0)` /
  `TG(0)`, and two different switch keys on one layer are all
  rejected. Unsupported (rejected with a reason): `TO` / `DF` /
  `OSL` / `LT` / `LM` / `TT` / `MT` / mod-tap and other compound
  keycodes, QMK macros, unknown `KC_*`. VIA: hex keycodes for basic
  keys only (`0x04`–`0xE7`); 16-bit layer keycodes are rejected
  (their values vary by QMK version). VIA export is refused for
  profiles with layers. The frontend never holds a KC table: the
  backend validates and previews.
- **Contracts kept:** P2 safety untouched; P3 `runtime_revision`
  bumps once per macro/layer change (held state excluded from the
  snapshot); P4 hook lifecycle untouched; S5 profile scope; S6
  layouts are display only. `hook.rs` / `safety.rs` /
  `hook_lifecycle.rs` changed only for the shared clock and the
  macro-cancel-on-shutdown path — see the S9 report for the diff.
- **Limits:** macro timing is 25 ms polling, not sample-accurate;
  a macro step key that the profile disables is dropped at the
  hook (not at validation time for the cancel path); UIPI applies
  to macro injection the same as to remap injection (S8).
