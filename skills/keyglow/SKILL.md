---
name: keyglow
description: Read KeyGlow keyboard-controller state as an agent. Use keyglow-cli for status, devices, doctor diagnostics, event watching, and published JSON Schemas. Stage 1 is read-only; never attempt to unlock, release Cat Lock, or inject keys through it.
---

# KeyGlow agent skill (stage 1, read-only)

KeyGlow is a Windows keyboard controller (per-key disable, remap,
macros, layers, per-app profiles, Cat Lock). Its agent surface is
`keyglow-cli.exe`, talking NDJSON to the running app over a local
named pipe. Full contract: `docs/AGENT-NATIVE.md` in the KeyGlow
repository.

## Commands

```text
keyglow-cli status --json        runtime state snapshot
keyglow-cli devices --json       observed keyboards (identity only)
keyglow-cli doctor --json        no-keylog diagnostics
keyglow-cli watch                NDJSON event stream (snapshot first)
keyglow-cli capabilities --json  protocol version, methods, features
keyglow-cli schema settings      settings.json JSON Schema (embedded)
keyglow-cli schema protocol      wire protocol JSON Schema (embedded)
```

Always pass `--json` when parsing. `watch` is always NDJSON: first
line is `{"type":"snapshot","data":{...}}`, then events with
monotonic `seq` and `epoch`/`revision` stamps. On
`resync_required`, replace your state with the attached snapshot and
continue. Heartbeats arrive every 30 s.

## Exit codes and errors

- 0 success. 2 usage/validation. 3 boundary refusal (unknown or
  forbidden method). 4 app not running in this session. 1 other.
- Errors are one JSON object on stderr:
  `{"error":{"code":"app_not_running","message":"..."}}`.
  Branch on `code`, never on `message` text.
- Exit 4 means start KeyGlow (or ask the user to); do not retry in a
  tight loop.

## Reading state correctly

- `effectiveProfileId` is what filters keys now;
  `selectedProfileId` is the persisted manual choice. `matchReason`
  explains the difference: `manual`, `app-rule`, `default`,
  `safety-paused`.
- `safetyPaused: true` means an emergency unlock happened and
  automation is paused until the user resumes in the app. Report it;
  you cannot resume it.
- `catLock: true` means every key is blocked. You cannot release it.
  Tell the user to use the GUI button or the physical emergency
  chord.
- `hookActive` is observed (hook thread alive), not proof Windows
  has not silently removed the hook. Doctor checks label evidence
  `observed` or `inferred`; never upgrade inferred to observed when
  reporting.
- Device `hasInput: false` usually means a phantom enumeration
  entry, not a broken keyboard. There is no last-key data by design;
  do not ask for it or infer typing from event timing.

## Hard boundaries

Never attempt, suggest workarounds for, or claim success at:

- Emergency unlock or epoch reset through any API. Physical chord
  only; injected input never counts.
- Cat Lock release through the CLI. Enable is not in stage 1 either.
- Key injection, macros triggered remotely, or keystroke streaming.
  These methods do not exist; names like `emergency.unlock` return
  `forbidden` on purpose.
- Editing `settings.json` while the app runs. The app is the only
  writer. Read `keyglow-cli schema settings` to understand the file.

Stage 2 will add validated writes (dry-run/diff/apply, simulate,
change receipts). Until then, propose changes to the user as text
and let them apply in the GUI.
