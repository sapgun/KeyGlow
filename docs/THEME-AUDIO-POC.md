# Theme audio PoC (ASMR themes)

Status: proof of concept, default OFF. This is the audio core for the
theme track (design synthesis 2026-12-30): procedural key sounds with
no sample files. Visual skins, theme packages (`.kgtheme`), the maker,
and suggestions are later stages and are not in this PoC.

## What ships in the PoC

- Two synthesized textures, generated per press in `src-tauri/src/audio.rs`:
  - **River Pebble** — low round click: decaying sine (185 Hz normal /
    145 Hz wide / 98 Hz space) plus low-passed noise, 200–300 ms.
  - **Snap Brick** — bright plastic snap: decaying tone (1450 / 1150 /
    820 Hz) with an inharmonic partial plus high-passed noise,
    90–140 ms.
- Settings drawer section: toggle (also the global mute), theme
  choice, volume slider, explicit Preview button. Persisted as
  `themeSound { enabled, themeId, volume }` in `settings.json`;
  missing/invalid values repair to off / pebble / 0.5.
- EN/KO/JA strings.

## Signal path and hook contract

The engine decides audibility (`EngineResult.audible`): only a
physical first key-down that took effect (forwarded, remapped, macro
trigger, layer switch) is audible. Repeats, injected input (including
macro output), disabled keys, Cat Lock, the macro cancel key, and the
emergency chord completion are never audible, so a blocked press
cannot leak through sound. Modifier presses before an emergency chord
completes sound like ordinary keys; the completing key is silent.

The hook callback then does exactly one thing: `audio::try_push_key`
reads three atomics and try-pushes into a bounded lock-free MPMC queue
(Vyukov, capacity 64). Full queue = dropped sound. No disk, network,
UI, or blocking send in the callback.

A dedicated `keyglow-audio` thread owns output: WASAPI shared mode,
event-driven, default render endpoint, mix format (float32 or PCM16).
windows-sys ships no COM interfaces, so the four vtable layouts used
(IMMDeviceEnumerator, IMMDevice, IAudioClient, IAudioRenderClient)
are declared locally in `audio.rs`; they are stable documented ABI.
No new crate was added. The thread starts only when sound is enabled
or Preview is pressed, exits after 2 s disabled-and-idle (the default
OFF state holds no audio device), and retries every 2 s while enabled
after a stream error (device unplug, sleep/resume).

Mixer: 16-voice fixed pool, oldest-voice stealing, tanh soft-clip
limiter, master volume from settings.

## Leak prevention

- Default OFF; the toggle is the global mute.
- No per-key-code timbre, pitch, or panning. Only a size-class bucket
  (normal / wide / space) plus small random variation (pitch ±6%,
  gain 0.85–1.0), so a listener cannot reconstruct which key was
  pressed. Even uniform sound exposes typing rhythm; that is inherent
  and is why the default is off.
- Nothing is recorded; no keystroke data leaves the queue event
  (bucket + theme + volume + enqueue instant).
- Follow-ups, not in this PoC: per-profile toggle, microphone-active
  auto-mute, sensitive-app profile sound-off recommendation.

## Latency measurement

Target p95 20–30 ms enqueue-to-voice-start. Each event carries its
enqueue `Instant`; the audio thread records elapsed time when the
voice starts into a histogram and logs every ~128 events:

```
theme sound latency: events=N p95~Xms max=Yms (enqueue to voice start)
```

This measures queue wait + WASAPI period wait, not DAC/output
latency. To measure on a real machine: enable theme sound, type
~200 keys, read the log line. Perceived latency also needs the
physical checklist (Test 30).

## Unverified (needs a real Windows session)

- Actual listening quality of both textures (levels, harshness,
  whether pebble reads as "pebble" and brick as "brick").
- Measured p95 latency on real hardware and perceived delay.
- Device switching while enabled (default endpoint change mid-stream
  surfaces as a stream error and a 2 s retry; untested).
- Sleep/resume recovery.
- Mix formats other than float32/PCM16 (rejected with a log line).
- Bluetooth output latency (expected to dominate; not fixable here).
