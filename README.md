<div align="center">

[English](README.md) | [한국어](README.ko.md) | [日本語](README.ja.md)

  <img src="public/icon.png" alt="KeyGlow icon" width="112" />

# KeyGlow

### See your keyboard. Control every key.

A lightweight, local-first visual keyboard controller for Windows.

Click a key in the on-screen keyboard to disable it. Click again to bring it back. KeyGlow enforces the state at the Windows input layer — not just in the UI.

[![Windows 10/11](https://img.shields.io/badge/Windows-10%20%7C%2011-0078D4?logo=windows11&logoColor=white)](#supported-platforms)
[![Tauri 2](https://img.shields.io/badge/Tauri-2-24C8DB?logo=tauri&logoColor=white)](https://tauri.app/)
[![Rust](https://img.shields.io/badge/Rust-native%20input-000000?logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![React](https://img.shields.io/badge/React-19-61DAFB?logo=react&logoColor=111)](https://react.dev/)
[![Local First](https://img.shields.io/badge/privacy-local--first-B6F25C)](#privacy)

[Website](https://keyglow.trenchclub.dev/) · [X @0xSAPGUN](https://x.com/0xSAPGUN) · [GitHub](https://github.com/sapgun/KeyGlow)

> **Status:** v0.1.0, pre-release. No public release has been published yet; build from source or grab a CI artifact. Physical-key verification on real hardware is still in progress.

</div>

<p align="center">
  <img src="docs/assets/keyglow-gui-2026-12-30.jpg" alt="KeyGlow main window with the fixed keyboard stage, status bar, and settings drawer open" width="100%" />
</p>

---

## Why KeyGlow?

Most keyboard software is tied to one manufacturer. KeyGlow takes a different approach: the visual controller is independent from Logitech, Razer, Keychron, Leopold, Akko, or any other specific vendor.

Choose the keyboard type closest to the physical keyboard you use, then control individual keys visually.

- Click a key → disable it
- Click again → enable it
- Press a physical key → see it light up in real time
- Switch keyboard types without restarting
- Save different profiles for work, gaming, or custom setups
- Keep everything local — no account, telemetry, or cloud required

> KeyGlow is a real input controller, not a keyboard mockup. Disabled keys are intercepted with a Windows low-level keyboard hook.

## Interface

KeyGlow is designed around one simple mental model:

| State | Meaning |
| --- | --- |
| 🟢 Glowing | Key is enabled |
| ✨ Bright / pressed | Physical key is currently being pressed |
| ⚫ Dark | Key is disabled |

## Features

### Visual per-key control

Click any supported key on the fixed keyboard stage to inspect what it does in the current profile, then turn it on or off, remap it, or attach a macro from the inspector. The status bar always shows why the active profile is active (manual pin, app-rule match, or default). First run shows purpose cards (disable a stray key, ready-made remaps, Cat Lock, QMK/VIA import) with a plain-language trust banner; a simple/list density toggle keeps every rule panel one click away, and layout, devices, and the emergency shortcut live in the settings drawer.

Press **Ctrl+K** to ask for a change: pick a preset or build one, review the simulated diff (changed keys light up amber on the stage), then apply or cancel. Applied changes keep an undo. The same validated plan service backs the agent CLI, and emergency-unlock changes are refused with the physical-only policy.

### Real-time key glow

Physical key-down and key-up events are reflected in the UI so the virtual keyboard behaves like a live control surface.

### Multiple keyboard types

KeyGlow separates the physical keyboard type from the behavior profile.

| Keyboard type | Description |
| --- | --- |
| Desktop keyboard | Standard PC keyboard with a number pad |
| Slim desktop | Desktop keyboard without a number pad |
| Compact keyboard | Smaller layout with arrow keys and a function-key row |
| Mini keyboard | Compact layout with arrow keys and no dedicated function-key row |
| Laptop-style keyboard | Smallest layout, without dedicated arrow or function-key rows |
| Full-size ISO keyboard | 105 keys, with the extra key beside Left Shift and a tall Enter |
| Full-size JIS keyboard | 109 keys, with conversion, non-conversion, and kana keys |
| HHKB-style keyboard | 60 keys, Control in the Caps Lock position, Delete above Enter |
| Alice-style keyboard | 66 keys, split ergonomic layout with two B keys and two spacebars |
| Split keyboard | 76 keys, two separate halves with thumb clusters |

The UI intentionally uses familiar keyboard-type names instead of enthusiast percentage labels such as TKL, 75%, 65%, or 60%.

Internally, these remain data-driven layout definitions such as `fullsize-ansi`, `tkl-ansi`, `75-ansi`, `65-ansi`, and `60-ansi`, so additional keyboard types can be added without rebuilding the renderer. The HHKB, Alice, and split layouts ship as layout packs (`hhkb`, `alice`, `split`) registered through `registerLayoutPack`.

A custom layout can be imported from a validated JSON file (up to 64 KiB, 120 keys) and previewed before applying. Imported layouts are marked "imported" in the layout list.

### Profiles

Keep separate key states for different situations.

- Default
- Gaming
- Coding
- Custom profiles

Profiles can be created, duplicated, renamed, reset, and persisted across restarts.

### Per-app profiles

KeyGlow can switch the effective profile automatically when the foreground app changes. Add a rule that maps an app's executable to a profile; the foreground is checked every 50 ms with a 200 ms debounce, and rules match the executable path (never the window title).

Priority: Cat Lock > post-emergency pause > manual selection > app rule > Default. A manual selection survives foreground changes; use "Resume automatic switching" to go back to automatic switching. Switches never write `settings.json` — the persisted profile stays the one you picked by hand.

### Key remapping

Remap one key to another, per profile. The replacement is injected with `SendInput` in user mode — no driver, no admin rights, no registry change. Injected keys never remap again, so chains cannot loop, and a failed injection forwards the original physical key. The emergency shortcut and Cat Lock always win over a remap.

### Macros and layers

A macro is a sequence of key down/up steps with a delay before each step: up to 16 macros per profile, 64 steps per macro, 5,000 ms per step, 30,000 ms per run. Pressing the trigger again during a run is ignored; other keys keep working. Esc (or a chosen cancel key) stops a run immediately and releases any held step keys.

Layers replace the base keymap while active. A layer switch key works in hold mode (active while held) or toggle mode (toggles on press); the switch key itself is consumed.

### QMK / VIA import and export

Import a QMK `keymap.json` or VIA JSON file into a profile (base keymap and layers; macros are not imported), and export a profile back out. Flashing firmware to a keyboard is out of scope — KeyGlow controls keys on Windows, it does not write firmware.

### 🐈 Cat Lock

A small but practical feature: if a cat, child, cleaning cloth, or anything else lands on the keyboard, Cat Lock blocks every key immediately.

Unlock with the Cat button or your emergency shortcut (configurable; `Ctrl + Shift + F12` by default).

<p align="center">
  <img src="docs/assets/keyglow-cat-lock.jpg" alt="A cat sitting on a glowing keyboard — Cat Lock keeps its paws from typing" width="100%" />
</p>

### Emergency unlock

`Ctrl + Shift + F12` cannot be disabled by a normal profile. It immediately re-enables all keys and switches back to the Default profile.

You can change the shortcut in Settings: pick at least two of Ctrl / Shift / Alt plus a main key (for example `Ctrl + Shift + U` if your keyboard has no working F12). `Ctrl + Shift + F12` always stays available as a fallback.

### System tray

Closing the main window hides KeyGlow to the tray. Exiting from the tray unloads the keyboard hook and restores normal keyboard behavior.

### Multilingual UI

Current UI languages:

- English
- 한국어
- 日本語

### Connected keyboards (observation only)

The settings drawer lists connected keyboards (interface path, VID/PID, friendly name when Windows provides one) and attributes presses to the keyboard they came from, updating on hotplug. This is observation only: per-device blocking is impossible without a driver, so KeyGlow does not promise it. A key the hook swallows may never produce a `WM_INPUT`, so the observer can go blind while filtering is active. System/phantom entries are folded away from the keyboard count.

### Agent CLI

`keyglow-cli.exe` lets an AI agent or script read KeyGlow state and
make validated changes without clicking the GUI: `status`,
`devices`, `doctor`, `watch` (NDJSON state-meta events), `schema`,
`capabilities`, plus plan-based writes (`plan preview` dry-run diff,
`plan apply` with optimistic-concurrency revision check and
idempotency key, `undo` by change id), `profile activate`
(pinned/auto), `profile resume-auto`, and `cat-lock enable`
(optional TTL). Every write returns a change receipt. It talks to
the running app over a local named pipe (owner-only DACL, no
network). By design there is no command to emergency-unlock,
release Cat Lock, reset the safety epoch, or inject keys, a plan
cannot disable or remap the emergency escape keys, and no keystroke
data is exposed. Live pipe behavior on real hardware is still being
verified (Tests 27–28). See
[docs/AGENT-NATIVE.md](docs/AGENT-NATIVE.md). An agent-facing
skill package lives in [skills/keyglow](skills/keyglow/SKILL.md),
and the published JSON Schemas are in
[docs/schema](docs/schema/protocol.schema.json).

```text
keyglow-cli status --json
keyglow-cli doctor
keyglow-cli plan preview --file plan.json --json
keyglow-cli plan apply --plan-id ID --expected-revision N --json
keyglow-cli undo --change-id ID
keyglow-cli profile activate gaming --pinned
keyglow-cli cat-lock enable --ttl 600
```

Preview first, check the diff, then apply with the preview's
revision. A `conflict` means state moved — re-preview instead of
forcing. Exit codes: 0 success, 2 validation/conflict, 3 boundary
refusal, 4 app not running.

## How it works

```text
Physical keyboard
        ↓
WH_KEYBOARD_LL  (SetWindowsHookExW)
        ↓
KeyGlow FilterEngine
        ↓
    disabled?
      /    \
    yes     no
     ↓       ↓
 consume   CallNextHookEx
  event         ↓
           Windows apps
```

The hook callback is deliberately minimal:

- no disk I/O
- no network requests
- no persistent key logging
- no React work inside the callback
- only inexpensive in-memory state lookup and event routing

UI updates are delivered asynchronously so keyboard filtering stays responsive.

## Supported platforms

| Platform | Status |
| --- | --- |
| Windows 11 | ✅ Supported |
| Windows 10 | ✅ Supported |
| macOS | ⏳ Not yet |
| Linux | ⏳ Not yet |

Windows-specific input code is isolated behind the native platform layer to leave room for future ports.

## Quick start

### Requirements

- Node.js 20+
- Rust stable 1.77+
- WebView2
- Visual Studio Build Tools with the MSVC C++ toolchain

### Development

```bash
git clone https://github.com/sapgun/KeyGlow.git
cd KeyGlow
npm install
npm run tauri dev
```

Regenerate keyboard layout JSON after editing the layout generator:

```bash
npm run gen:layouts
```

Run all tests:

```bash
npm run test:all
```

### Continuous integration

Every push to `main` (and PRs) runs `.github/workflows/ci.yml` on
`windows-latest`: version consistency check (package.json / Cargo.toml /
tauri.conf.json), `npm ci` → `npm test` → `npm run test:rust` →
`npm run build`, then a full `tauri build` producing the NSIS installer
and portable exe with SHA256 sums uploaded as artifacts. The workflow
never publishes a release on its own — see `docs/RELEASE-DRAFT.md` for
the manual release gates.

## Build for Windows

```bash
npm run tauri build
```

Expected outputs:

```text
src-tauri/target/release/bundle/nsis/KeyGlow_0.1.0_x64-setup.exe
release/KeyGlow_0.1.0_x64-setup.exe

src-tauri/target/release/keyglow.exe
release/KeyGlow.exe
```

The current installer uses a per-user installation and does not require administrator rights for normal use.

## Privacy

KeyGlow is intentionally local-first.

- No telemetry
- No analytics
- No cloud account
- No network dependency
- No typed-key history written to disk
- No registry-based permanent key disabling

Real-time key-down/up events exist only so the local keyboard UI can light up.

Settings are stored locally, typically at:

```text
%APPDATA%\com.keyglow.app\settings.json
```

## Safety & limitations

KeyGlow intentionally stays in normal user mode.

- Filtering currently applies globally to the Windows session, not independently per physical keyboard.
- Key remapping, macros, and layers inject keystrokes with `SendInput` (user mode, no driver). Injected keys may not reach elevated apps (UIPI), and they never re-trigger a remap or count toward the emergency shortcut.
- `Ctrl + Alt + Delete` and Secure Attention Sequence behavior remain protected by Windows.
- `Fn` is firmware-controlled on most keyboards and usually cannot be intercepted as a normal Windows key.
- If KeyGlow exits or crashes, its hook disappears and normal keyboard behavior returns.

More details: [docs/LIMITATIONS.md](docs/LIMITATIONS.md)

## Project docs

- [Architecture](docs/ARCHITECTURE.md)
- [Known limitations](docs/LIMITATIONS.md)
- [Manual test checklist](docs/TEST-CHECKLIST.md)
- [Agent-native surface](docs/AGENT-NATIVE.md)
- [Agent skill package](skills/keyglow/SKILL.md)
- [JSON Schemas](docs/schema/protocol.schema.json)
- [QMK / VIA](docs/QMK-VIA.md)
- [Emergency shortcut](docs/EMERGENCY-SHORTCUT.md)
- [Device research](docs/DEVICE-RESEARCH.md)
- [Remapping ADR](docs/ADR-REMAPPING.md)

## Roadmap

What is still ahead:

- **ASMR theme sounds** (in progress, not merged yet): procedural
  key sounds with texture themes — River Pebble and Snap Brick —
  off by default, physical key-down only, no per-key pitch that
  could leak what you typed. Visual skins, a theme maker, and
  profile-linked themes come after the audio core.
- **MCP adapter**: a thin `keyglow-cli mcp` stdio layer over the
  same validated plan service, so MCP clients get the same
  preview/apply/undo flow and the same hard boundaries.
- **Per-key RGB / reactive lighting / OpenRGB**: not implemented.
  KeyGlow controls key behavior today, not keyboard lighting.
- **macOS / Linux**: not yet. The input layer is Windows-specific.

<p align="center">
  <img src="docs/assets/keyglow-theme-teaser.jpg" alt="Theme teaser: pebble keycaps on the left half, brick keycaps on the right, lime glow — your keyboard, your vibe" width="100%" />
</p>

## Contributing

Issues, bug reports, keyboard type/layout contributions, UX feedback, and pull requests are welcome.

When reporting keyboard-hook bugs, include:

- Windows version
- keyboard type / profile
- affected key(s)
- whether the issue reproduces after emergency unlock

## ❤️ Support KeyGlow

If KeyGlow is useful to you, you can support continued development by starring the repository, reporting reproducible bugs, contributing keyboard layouts, sharing the project, or sending a donation.

[![Ko-fi](https://img.shields.io/badge/Ko--fi-Support%20KeyGlow-FF5E5B?logo=kofi&logoColor=white)](https://ko-fi.com/sapgun)

### Crypto

| Network / method | Donation address |
| --- | --- |
| Ethereum | `0xDF2930264Cf2285eB76C232b3a1233f0c5D4b471` |
| Solana | `BzsE914REG8op1uonEv7rz2NxiS9k3Jcrivz84NdNd5H` |
| Tether ID | `sapgun98@tether.me` |

> Please verify the destination and network before sending. Crypto transfers are irreversible. For the Ethereum address, use the Ethereum network; for the Solana address, use the Solana network. Use the Tether ID only from a service that explicitly supports `tether.me` identifiers.

PayPal support can be added once a public PayPal payment or PayPal.Me URL is available. A PayPal account dashboard URL is not a public donation link.

---

<div align="center">

Built with Tauri · Rust · React · TypeScript

**KeyGlow — See your keyboard. Control every key.**

[Website](https://keyglow.trenchclub.dev/) · [X @0xSAPGUN](https://x.com/0xSAPGUN) · [Update post (EN)](https://x.com/0xSAPGUN/status/2138063232548094081) · [업데이트 글 (KO)](https://x.com/0xSAPGUN/status/2138130884826148986)

</div>
