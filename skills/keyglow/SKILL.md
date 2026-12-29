---
name: keyglow
description: Read and safely change KeyGlow keyboard-controller state as an agent. Use keyglow-cli for status, devices, doctor diagnostics, event watching, published JSON Schemas, plan preview/apply/undo writes, profile activation, and Cat Lock enable. Never attempt to emergency-unlock, release Cat Lock, reset the safety epoch, or inject keys; those paths do not exist.
---

# KeyGlow agent skill (stage 2: reads + validated writes)

KeyGlow is a Windows keyboard controller (key disabling, remapping,
macros, layers, app profiles, Cat Lock). It exposes a local,
owner-only named pipe; `keyglow-cli` is the client. The full
contract is `docs/AGENT-NATIVE.md` in the KeyGlow repository.

## Commands

Reads:

```text
keyglow-cli status [--json]
keyglow-cli devices [--json]
keyglow-cli doctor [--json]
keyglow-cli watch                 # NDJSON state-meta events
keyglow-cli capabilities [--json]
keyglow-cli schema [settings|protocol]   # works with the app closed
```

Writes (every write returns a change receipt with a changeId):

```text
keyglow-cli plan preview --file plan.json [--json]   # or stdin
keyglow-cli plan apply --plan-id ID --expected-revision N [--request-id ID] [--json]
keyglow-cli undo --change-id ID [--request-id ID] [--json]
keyglow-cli profile activate <id> [--pinned|--auto] [--json]
keyglow-cli profile resume-auto [--json]
keyglow-cli cat-lock enable [--ttl SECONDS] [--json]
```

Exit codes: 0 success, 2 usage/validation/conflict, 3 boundary
refusal (unknown/forbidden method), 4 app not running, 1 other.
Errors are one JSON object on stderr; branch on `error.code`, never
on the message. Always pass `--json` when parsing output.

## Making changes: preview, then apply

Never apply blind. Write a plan, preview it, check the diff, then
apply with the preview's planId and baseRevision:

```json
{"operations":[
  {"op":"key.disable","profileId":"gaming","key":"MetaLeft"},
  {"op":"remap.set","from":"CapsLock","to":"ControlLeft"},
  {"op":"profile.activate","profileId":"gaming","mode":"pinned"}
]}
```

Operations: `key.disable`, `key.enable`, `remap.set`,
`remap.delete`, `profile.activate` (mode `pinned`|`auto`),
`profile.resume_auto`, `cat_lock.enable` (optional `ttlSec`,
1–3600). `profileId` on key/remap operations defaults to the
effective profile. Macro and layer operations do not exist yet and
return `unknown_operation`.

Apply rules:

- `expectedRevision` must equal the preview `baseRevision`. A
  `conflict` error means state moved (GUI edit, app-rule switch,
  emergency unlock): re-preview, do not force.
- Plans expire after 300 seconds and are consumed by a successful
  apply. `not_found` means preview again.
- Pass a stable `--request-id` per intended change. Retrying apply
  with the same request id returns the original receipt instead of
  applying twice. Keep the receipt's `changeId` for undo.
- The receipt distinguishes `accepted` / `applied` / `persisted`.
  `persisted: false` means the change is live but settings.json
  could not be written; report that, do not silently retry.

## Undo

`keyglow-cli undo --change-id ID` restores only the fields that
change touched, as a new change (itself undoable). Limits:

- A plan containing `cat_lock.enable` is never undoable, including
  its other operations. Split plans when the rest needs undo.
- A change that cleared a safety pause is not undoable.
- Undo never rewinds the safety epoch and never releases Cat Lock.

## Profiles and safety pause

`status` reports `effectiveProfileId` (what is actually applied),
`selectedProfileId` (persisted selection), `matchReason`
(`manual` / `app-rule` / `default` / `safety-paused`), and
`safetyPaused`.

- `profile activate <id>` (pinned) sets a manual override that
  outranks app rules until an explicit resume. It does not clear a
  safety pause.
- `profile activate <id> --auto` makes the profile the fallback
  selection and resumes automation; an app rule may immediately
  make a different profile effective. Re-check `status` after.
- `profile resume-auto` clears the manual override and the safety
  pause and re-evaluates the current app. If `safetyPaused` is
  true, a physical emergency unlock happened; resuming automation
  is a real decision, not a cleanup step. Do it when the user asked
  for automation back, and say so in your report.

## Cat Lock

`cat-lock enable` blocks all keys. There is no release command:
only the GUI button, the physical emergency chord, or `--ttl`
expiry (max 3600 s) releases it. Enabling without a TTL locks the
user out of their keyboard until they act physically. Default to a
TTL, and warn the user before enabling at all unless they asked.

## Hard boundaries

These do not exist and must not be worked around:

- Emergency unlock, safety-epoch reset. Physical chord only.
- Cat Lock release (other than TTL expiry of a lock you armed).
- Key injection or remote macro triggering.
- Disabling or remapping the emergency escape keys (the configured
  emergency main key and backup F12) through a plan; the app
  rejects such plans with `validation_failed`.

Boundary names return `forbidden`. Do not retry them under other
spellings; the refusal is the design.

## Interpreting state honestly

- `doctor` checks carry `evidence: observed | inferred`. Inferred
  checks have blind spots (for example, Windows can silently drop
  a low-level hook). Never report an inferred check as observed
  fact.
- Device entries carry identity only (`id`, `name`, `vendorId`,
  `productId`, `keysTotal`, `hasInput`). `hasInput: false` devices
  may be phantom enumeration entries. There is no per-device key
  attribution; do not invent one.
- No payload contains keystrokes, scan codes, or pressed-key data.
  If a task needs that, it is out of scope for this surface.
- `foregroundExe` is an executable file name only, never a path or
  window title.
- Epoch/revision stamps order events: a safety-epoch bump means a
  physical emergency unlock (or equivalent convergence) happened;
  state before it is stale.

## Settings file

Do not edit KeyGlow's `settings.json` while the app runs; the app
is the only writer and will overwrite or ignore outside edits. Use
plans. `keyglow-cli schema settings` documents the file format for
understanding, not for editing.
