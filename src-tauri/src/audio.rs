//! Theme sound PoC (ASMR themes, docs/THEME-AUDIO-POC.md).
//!
//! Procedural key sounds with no sample files: River Pebble (low round
//! click) and Snap Brick (bright plastic snap). The hook callback only
//! calls [`try_push_key`], which reads three atomics and does one
//! lock-free bounded-queue push (dropped when full) — no disk, network,
//! UI, or blocking send, per the hook contract. A dedicated audio
//! thread owns WASAPI shared-mode output (Windows) and all DSP.
//!
//! Leak rules (design synthesis 2026-12-30): default OFF; physical
//! first key-down only (the engine decides audibility — repeats,
//! injected input, macro output, disabled/Cat-Locked keys, and the
//! emergency chord never reach this module); no per-key-code timbre,
//! pitch, or panning — only a size-class bucket (normal / wide /
//! space) plus small random pitch/gain variation, so a listener
//! cannot reconstruct which key was pressed. Nothing is recorded.

use crate::keyboard::KeyCode;
use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoundTheme {
    Pebble,
    Brick,
}

impl SoundTheme {
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "pebble" => Some(Self::Pebble),
            "brick" => Some(Self::Brick),
            _ => None,
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Self::Pebble => "pebble",
            Self::Brick => "brick",
        }
    }
    fn as_u8(self) -> u8 {
        match self {
            Self::Pebble => 0,
            Self::Brick => 1,
        }
    }
    fn from_u8(v: u8) -> Self {
        if v == 1 {
            Self::Brick
        } else {
            Self::Pebble
        }
    }
}

/// Size class only — deliberately coarse so the sound does not encode
/// the key code (leak rule). Wide = keys physically wider than 1u.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SizeBucket {
    Normal,
    Wide,
    Space,
}

pub fn bucket_for_key(key: KeyCode) -> SizeBucket {
    match key {
        KeyCode::Space => SizeBucket::Space,
        KeyCode::Backspace
        | KeyCode::Tab
        | KeyCode::CapsLock
        | KeyCode::Enter
        | KeyCode::NumpadEnter
        | KeyCode::ShiftLeft
        | KeyCode::ShiftRight
        | KeyCode::ControlLeft
        | KeyCode::ControlRight
        | KeyCode::AltLeft
        | KeyCode::AltRight
        | KeyCode::MetaLeft
        | KeyCode::MetaRight => SizeBucket::Wide,
        _ => SizeBucket::Normal,
    }
}

// ---------------------------------------------------------------- DSP

/// Deterministic xorshift32 — variation and noise only, never seeded
/// from anything identifying.
fn xorshift32(state: &mut u32) -> u32 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    *state = x;
    x
}

fn rand_unit(state: &mut u32) -> f32 {
    (xorshift32(state) >> 8) as f32 / (1u32 << 24) as f32
}

/// Random per-press variation. Pitch ±6%, gain 0.85..1.0. Bounds are
/// unit-tested; the variation exists so identical keys never sound
/// like a fixed code.
pub fn variation(seed: u32) -> (f32, f32) {
    let mut s = seed | 1;
    let pitch = 0.94 + rand_unit(&mut s) * 0.12;
    let gain = 0.85 + rand_unit(&mut s) * 0.15;
    (pitch, gain)
}

struct SynthParams {
    freq: f32,
    /// Exponential decay time constant, seconds.
    tau: f32,
    duration: f32,
    sine_gain: f32,
    harmonic_gain: f32,
    harmonic_ratio: f32,
    noise_gain: f32,
    /// One-pole lowpass coefficient for noise (pebble) — brick uses
    /// the complementary highpass (noise minus lowpassed noise).
    noise_lp: f32,
    noise_highpass: bool,
}

fn synth_params(theme: SoundTheme, bucket: SizeBucket) -> SynthParams {
    match (theme, bucket) {
        (SoundTheme::Pebble, SizeBucket::Normal) => SynthParams {
            freq: 185.0,
            tau: 0.045,
            duration: 0.20,
            sine_gain: 0.85,
            harmonic_gain: 0.18,
            harmonic_ratio: 2.02,
            noise_gain: 0.45,
            noise_lp: 0.18,
            noise_highpass: false,
        },
        (SoundTheme::Pebble, SizeBucket::Wide) => SynthParams {
            freq: 145.0,
            tau: 0.055,
            duration: 0.24,
            sine_gain: 0.9,
            harmonic_gain: 0.15,
            harmonic_ratio: 2.02,
            noise_gain: 0.4,
            noise_lp: 0.14,
            noise_highpass: false,
        },
        (SoundTheme::Pebble, SizeBucket::Space) => SynthParams {
            freq: 98.0,
            tau: 0.07,
            duration: 0.30,
            sine_gain: 1.0,
            harmonic_gain: 0.12,
            harmonic_ratio: 2.0,
            noise_gain: 0.35,
            noise_lp: 0.10,
            noise_highpass: false,
        },
        (SoundTheme::Brick, SizeBucket::Normal) => SynthParams {
            freq: 1450.0,
            tau: 0.016,
            duration: 0.09,
            sine_gain: 0.55,
            harmonic_gain: 0.35,
            harmonic_ratio: 2.76,
            noise_gain: 0.7,
            noise_lp: 0.35,
            noise_highpass: true,
        },
        (SoundTheme::Brick, SizeBucket::Wide) => SynthParams {
            freq: 1150.0,
            tau: 0.02,
            duration: 0.11,
            sine_gain: 0.6,
            harmonic_gain: 0.32,
            harmonic_ratio: 2.76,
            noise_gain: 0.65,
            noise_lp: 0.3,
            noise_highpass: true,
        },
        (SoundTheme::Brick, SizeBucket::Space) => SynthParams {
            freq: 820.0,
            tau: 0.028,
            duration: 0.14,
            sine_gain: 0.7,
            harmonic_gain: 0.28,
            harmonic_ratio: 2.7,
            noise_gain: 0.55,
            noise_lp: 0.25,
            noise_highpass: true,
        },
    }
}

/// One sounding key press. Pure sample generation: no I/O, no locks.
pub struct Voice {
    params: SynthParams,
    sample_rate: f32,
    pos: usize,
    total: usize,
    gain: f32,
    noise_state: u32,
    noise_lp_state: f32,
}

impl Voice {
    pub fn new(
        theme: SoundTheme,
        bucket: SizeBucket,
        volume: f32,
        seed: u32,
        sample_rate: u32,
    ) -> Self {
        let mut params = synth_params(theme, bucket);
        let (pitch, gain_var) = variation(seed);
        params.freq *= pitch;
        let sr = sample_rate.max(8_000) as f32;
        Self {
            total: (params.duration * sr) as usize,
            params,
            sample_rate: sr,
            pos: 0,
            gain: volume.clamp(0.0, 1.0) * gain_var,
            noise_state: seed | 1,
            noise_lp_state: 0.0,
        }
    }

    pub fn finished(&self) -> bool {
        self.pos >= self.total
    }

    pub fn next_sample(&mut self) -> f32 {
        if self.finished() {
            return 0.0;
        }
        let t = self.pos as f32 / self.sample_rate;
        self.pos += 1;
        let env = (-t / self.params.tau).exp();
        // 1ms attack ramp avoids a click discontinuity at onset.
        let attack = (t / 0.001).min(1.0);
        let phase = std::f32::consts::TAU * self.params.freq * t;
        let tone = phase.sin() * self.params.sine_gain
            + (phase * self.params.harmonic_ratio).sin() * self.params.harmonic_gain;
        let white = rand_unit(&mut self.noise_state) * 2.0 - 1.0;
        self.noise_lp_state += self.params.noise_lp * (white - self.noise_lp_state);
        let noise = if self.params.noise_highpass {
            white - self.noise_lp_state
        } else {
            self.noise_lp_state
        } * self.params.noise_gain;
        (tone + noise) * env * attack * self.gain
    }
}

/// Soft-clip limiter: output magnitude never exceeds 1.
pub fn soft_clip(x: f32) -> f32 {
    x.tanh()
}

pub const MAX_VOICES: usize = 16;

/// Fixed voice pool. Adding beyond capacity steals the voice closest
/// to finishing (largest position), which is the least audible cut.
pub struct Mixer {
    voices: [Option<Voice>; MAX_VOICES],
}

impl Default for Mixer {
    fn default() -> Self {
        Self::new()
    }
}

impl Mixer {
    pub fn new() -> Self {
        Self {
            voices: std::array::from_fn(|_| None),
        }
    }

    pub fn active(&self) -> usize {
        self.voices.iter().filter(|v| v.is_some()).count()
    }

    pub fn add(&mut self, voice: Voice) {
        if let Some(slot) = self.voices.iter_mut().find(|v| v.is_none()) {
            *slot = Some(voice);
            return;
        }
        let steal = self
            .voices
            .iter()
            .enumerate()
            .max_by_key(|(_, v)| v.as_ref().map_or(0, |v| v.pos))
            .map(|(i, _)| i)
            .unwrap_or(0);
        self.voices[steal] = Some(voice);
    }

    /// Render mono into `out` (overwritten), through the limiter.
    pub fn render(&mut self, out: &mut [f32]) {
        for sample in out.iter_mut() {
            let mut sum = 0.0f32;
            for slot in self.voices.iter_mut() {
                if let Some(voice) = slot {
                    sum += voice.next_sample();
                    if voice.finished() {
                        *slot = None;
                    }
                }
            }
            *sample = soft_clip(sum);
        }
    }
}

// ------------------------------------------------- lock-free MPMC queue

/// Bounded lock-free MPMC queue (Vyukov). `try_push` never blocks and
/// returns false when full — the hook drops the sound in that case.
pub struct BoundedQueue<T: Copy, const N: usize> {
    cells: [Cell<T>; N],
    enqueue_pos: AtomicU64,
    dequeue_pos: AtomicU64,
}

struct Cell<T: Copy> {
    sequence: AtomicU64,
    data: UnsafeCell<Option<T>>,
}

// SAFETY: cell access is arbitrated by the sequence protocol; a cell's
// data is only touched by the producer/consumer that claimed its cycle.
unsafe impl<T: Copy, const N: usize> Sync for BoundedQueue<T, N> {}
unsafe impl<T: Copy, const N: usize> Send for BoundedQueue<T, N> {}

impl<T: Copy, const N: usize> BoundedQueue<T, N> {
    pub fn new() -> Self {
        assert!(N.is_power_of_two() && N >= 2);
        Self {
            cells: std::array::from_fn(|i| Cell {
                sequence: AtomicU64::new(i as u64),
                data: UnsafeCell::new(None),
            }),
            enqueue_pos: AtomicU64::new(0),
            dequeue_pos: AtomicU64::new(0),
        }
    }

    pub fn try_push(&self, value: T) -> bool {
        let mask = (N - 1) as u64;
        let mut pos = self.enqueue_pos.load(Ordering::Relaxed);
        loop {
            let cell = &self.cells[(pos & mask) as usize];
            let seq = cell.sequence.load(Ordering::Acquire);
            let diff = seq as i64 - pos as i64;
            if diff == 0 {
                match self.enqueue_pos.compare_exchange_weak(
                    pos,
                    pos + 1,
                    Ordering::Relaxed,
                    Ordering::Relaxed,
                ) {
                    Ok(_) => {
                        // SAFETY: we claimed this cell cycle exclusively.
                        unsafe { *cell.data.get() = Some(value) };
                        cell.sequence.store(pos + 1, Ordering::Release);
                        return true;
                    }
                    Err(actual) => pos = actual,
                }
            } else if diff < 0 {
                return false; // full
            } else {
                pos = self.enqueue_pos.load(Ordering::Relaxed);
            }
        }
    }

    pub fn try_pop(&self) -> Option<T> {
        let mask = (N - 1) as u64;
        let mut pos = self.dequeue_pos.load(Ordering::Relaxed);
        loop {
            let cell = &self.cells[(pos & mask) as usize];
            let seq = cell.sequence.load(Ordering::Acquire);
            let diff = seq as i64 - (pos + 1) as i64;
            if diff == 0 {
                match self.dequeue_pos.compare_exchange_weak(
                    pos,
                    pos + 1,
                    Ordering::Relaxed,
                    Ordering::Relaxed,
                ) {
                    Ok(_) => {
                        // SAFETY: we claimed this cell cycle exclusively.
                        let value = unsafe { (*cell.data.get()).take() };
                        cell.sequence.store(pos + N as u64, Ordering::Release);
                        return value;
                    }
                    Err(actual) => pos = actual,
                }
            } else if diff < 0 {
                return None; // empty
            } else {
                pos = self.dequeue_pos.load(Ordering::Relaxed);
            }
        }
    }
}

// ------------------------------------------------------------ globals

#[derive(Clone, Copy)]
struct SoundEvent {
    bucket: SizeBucket,
    theme: SoundTheme,
    volume: f32,
    enqueued: Instant,
}

const QUEUE_CAPACITY: usize = 64;

fn queue() -> &'static BoundedQueue<SoundEvent, QUEUE_CAPACITY> {
    static QUEUE: OnceLock<BoundedQueue<SoundEvent, QUEUE_CAPACITY>> = OnceLock::new();
    QUEUE.get_or_init(BoundedQueue::new)
}

static ENABLED: AtomicBool = AtomicBool::new(false);
static THEME: AtomicU8 = AtomicU8::new(0);
static VOLUME_BITS: AtomicU32 = AtomicU32::new(0.5f32.to_bits());
static SEED_COUNTER: AtomicU64 = AtomicU64::new(0x9E37_79B9);
static THREAD_RUNNING: AtomicBool = AtomicBool::new(false);

/// Apply persisted settings to the hook-visible atomics. Called at
/// startup and from the settings command; never from the hook.
pub fn apply_settings(enabled: bool, theme_id: &str, volume: f32) {
    THEME.store(
        SoundTheme::from_id(theme_id)
            .unwrap_or(SoundTheme::Pebble)
            .as_u8(),
        Ordering::Relaxed,
    );
    VOLUME_BITS.store(volume.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    ENABLED.store(enabled, Ordering::Relaxed);
    if enabled {
        ensure_thread();
    }
}

/// Hook entry point. The engine has already decided this press is
/// audible (physical first down, not blocked, not emergency). This
/// only reads atomics and try-pushes; a full queue drops the sound.
pub fn try_push_key(key: KeyCode) {
    if !ENABLED.load(Ordering::Relaxed) {
        return;
    }
    let _ = queue().try_push(SoundEvent {
        bucket: bucket_for_key(key),
        theme: SoundTheme::from_u8(THEME.load(Ordering::Relaxed)),
        volume: f32::from_bits(VOLUME_BITS.load(Ordering::Relaxed)),
        enqueued: Instant::now(),
    });
}

/// Explicit preview from the settings drawer. Plays even while the
/// toggle is off (that is the point of a preview) at the given
/// theme/volume; nothing else can trigger sound while disabled.
pub fn preview(theme_id: &str, volume: f32) {
    ensure_thread();
    let _ = queue().try_push(SoundEvent {
        bucket: SizeBucket::Normal,
        theme: SoundTheme::from_id(theme_id).unwrap_or(SoundTheme::Pebble),
        volume: volume.clamp(0.0, 1.0),
        enqueued: Instant::now(),
    });
}

fn next_seed() -> u32 {
    let n = SEED_COUNTER.fetch_add(0x85EB_CA6B, Ordering::Relaxed);
    (n ^ (n >> 32)) as u32 | 1
}

// ------------------------------------------------------- latency stats

/// Enqueue-to-voice-start latency histogram (ms upper bounds). The
/// audio thread records; p95 is read for the periodic log line. This
/// measures queue + WASAPI period wait, not DAC/output latency.
const LATENCY_BOUNDS_MS: [u64; 13] = [1, 2, 3, 5, 8, 12, 16, 20, 25, 30, 40, 60, 100];
static LATENCY_BUCKETS: [AtomicU64; 14] = [const { AtomicU64::new(0) }; 14];
static LATENCY_TOTAL: AtomicU64 = AtomicU64::new(0);
static LATENCY_MAX_US: AtomicU64 = AtomicU64::new(0);

fn record_latency(enqueued: Instant) {
    let us = enqueued.elapsed().as_micros() as u64;
    let ms = us / 1000;
    let idx = LATENCY_BOUNDS_MS
        .iter()
        .position(|&bound| ms <= bound)
        .unwrap_or(LATENCY_BOUNDS_MS.len());
    LATENCY_BUCKETS[idx].fetch_add(1, Ordering::Relaxed);
    LATENCY_TOTAL.fetch_add(1, Ordering::Relaxed);
    LATENCY_MAX_US.fetch_max(us, Ordering::Relaxed);
}

/// (events, approx p95 ms, max ms) since process start.
pub fn latency_stats() -> (u64, u64, u64) {
    let total = LATENCY_TOTAL.load(Ordering::Relaxed);
    if total == 0 {
        return (0, 0, 0);
    }
    let target = (total * 95).div_ceil(100);
    let mut seen = 0u64;
    let mut p95 = LATENCY_BOUNDS_MS[LATENCY_BOUNDS_MS.len() - 1];
    for (i, bucket) in LATENCY_BUCKETS.iter().enumerate() {
        seen += bucket.load(Ordering::Relaxed);
        if seen >= target {
            p95 = if i < LATENCY_BOUNDS_MS.len() {
                LATENCY_BOUNDS_MS[i]
            } else {
                LATENCY_MAX_US.load(Ordering::Relaxed) / 1000
            };
            break;
        }
    }
    (total, p95, LATENCY_MAX_US.load(Ordering::Relaxed) / 1000)
}

// --------------------------------------------------------- audio thread

fn ensure_thread() {
    if THREAD_RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("keyglow-audio".into())
        .spawn(audio_thread_main);
    if let Err(err) = spawned {
        THREAD_RUNNING.store(false, Ordering::SeqCst);
        tracing::error!("theme sound: failed to start audio thread: {err}");
    }
}

fn audio_thread_main() {
    #[cfg(windows)]
    {
        // Retry while enabled (device unplug / sleep-resume surfaces as
        // a stream error); exit when disabled and idle so the default
        // OFF state holds no audio device.
        loop {
            match wasapi::run_stream() {
                Ok(()) => break, // idle shutdown
                Err(err) => {
                    tracing::warn!("theme sound: WASAPI stream ended: {err}");
                    if !ENABLED.load(Ordering::Relaxed) {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_secs(2));
                }
            }
        }
    }
    #[cfg(not(windows))]
    {
        // No output backend off Windows: drain so preview does not
        // fill the queue, then exit. Sound is Windows-only for now.
        while queue().try_pop().is_some() {}
    }
    THREAD_RUNNING.store(false, Ordering::SeqCst);
}

/// Drain queued events into the mixer, recording latency. Returns how
/// many events were consumed.
fn drain_into(mixer: &mut Mixer, sample_rate: u32) -> usize {
    let mut count = 0;
    while let Some(event) = queue().try_pop() {
        record_latency(event.enqueued);
        mixer.add(Voice::new(
            event.theme,
            event.bucket,
            event.volume,
            next_seed(),
            sample_rate,
        ));
        count += 1;
    }
    if count > 0 {
        let (total, p95, max) = latency_stats();
        if total % 128 < count as u64 {
            tracing::info!(
                "theme sound latency: events={total} p95~{p95}ms max={max}ms (enqueue to voice start)"
            );
        }
    }
    count
}

#[cfg(windows)]
mod wasapi {
    //! WASAPI shared-mode, event-driven render via windows-sys.
    //! windows-sys ships no COM interfaces, so the four vtable layouts
    //! used here are declared locally; they are stable documented ABI
    //! (IUnknown + the interface methods in IDL order). No new crate.

    use super::{drain_into, Mixer, ENABLED};
    use std::ffi::c_void;
    use std::time::{Duration, Instant};
    use windows_sys::core::GUID;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Media::Audio::{
        eConsole, eRender, MMDeviceEnumerator, AUDCLNT_SHAREMODE_SHARED,
        AUDCLNT_STREAMFLAGS_EVENTCALLBACK, WAVEFORMATEX,
    };
    use windows_sys::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_MULTITHREADED,
    };
    use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

    type HResult = i32;

    #[repr(C)]
    struct IUnknownVtbl {
        query_interface:
            unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HResult,
        add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
    }

    #[repr(C)]
    struct IMMDeviceEnumeratorVtbl {
        base: IUnknownVtbl,
        enum_audio_endpoints:
            unsafe extern "system" fn(*mut c_void, i32, u32, *mut *mut c_void) -> HResult,
        get_default_audio_endpoint:
            unsafe extern "system" fn(*mut c_void, i32, i32, *mut *mut c_void) -> HResult,
        get_device: unsafe extern "system" fn(*mut c_void, *const u16, *mut *mut c_void) -> HResult,
        register_endpoint_notification_callback:
            unsafe extern "system" fn(*mut c_void, *mut c_void) -> HResult,
        unregister_endpoint_notification_callback:
            unsafe extern "system" fn(*mut c_void, *mut c_void) -> HResult,
    }

    #[repr(C)]
    struct IMMDeviceVtbl {
        base: IUnknownVtbl,
        activate: unsafe extern "system" fn(
            *mut c_void,
            *const GUID,
            u32,
            *const c_void,
            *mut *mut c_void,
        ) -> HResult,
        open_property_store:
            unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HResult,
        get_id: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> HResult,
        get_state: unsafe extern "system" fn(*mut c_void, *mut u32) -> HResult,
    }

    #[repr(C)]
    struct IAudioClientVtbl {
        base: IUnknownVtbl,
        initialize: unsafe extern "system" fn(
            *mut c_void,
            i32,
            u32,
            i64,
            i64,
            *const WAVEFORMATEX,
            *const GUID,
        ) -> HResult,
        get_buffer_size: unsafe extern "system" fn(*mut c_void, *mut u32) -> HResult,
        get_stream_latency: unsafe extern "system" fn(*mut c_void, *mut i64) -> HResult,
        get_current_padding: unsafe extern "system" fn(*mut c_void, *mut u32) -> HResult,
        is_format_supported: unsafe extern "system" fn(
            *mut c_void,
            i32,
            *const WAVEFORMATEX,
            *mut *mut WAVEFORMATEX,
        ) -> HResult,
        get_mix_format: unsafe extern "system" fn(*mut c_void, *mut *mut WAVEFORMATEX) -> HResult,
        get_device_period: unsafe extern "system" fn(*mut c_void, *mut i64, *mut i64) -> HResult,
        start: unsafe extern "system" fn(*mut c_void) -> HResult,
        stop: unsafe extern "system" fn(*mut c_void) -> HResult,
        reset: unsafe extern "system" fn(*mut c_void) -> HResult,
        set_event_handle: unsafe extern "system" fn(*mut c_void, HANDLE) -> HResult,
        get_service:
            unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HResult,
    }

    #[repr(C)]
    struct IAudioRenderClientVtbl {
        base: IUnknownVtbl,
        get_buffer: unsafe extern "system" fn(*mut c_void, u32, *mut *mut u8) -> HResult,
        release_buffer: unsafe extern "system" fn(*mut c_void, u32, u32) -> HResult,
    }

    const IID_IMM_DEVICE_ENUMERATOR: GUID = GUID::from_u128(0xa95664d2_9614_4f35_a746_de8db63617e6);
    const IID_I_AUDIO_CLIENT: GUID = GUID::from_u128(0x1cb9ad4c_dbfa_4c32_b178_c2f568a703b2);
    const IID_I_AUDIO_RENDER_CLIENT: GUID = GUID::from_u128(0xf294acfc_3146_4483_a7bf_addca7c260e2);
    /// KSDATAFORMAT_SUBTYPE_IEEE_FLOAT.
    const SUBTYPE_IEEE_FLOAT: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);

    /// windows-sys GUID has no PartialEq; compare fields.
    fn guid_eq(a: &GUID, b: &GUID) -> bool {
        a.data1 == b.data1 && a.data2 == b.data2 && a.data3 == b.data3 && a.data4 == b.data4
    }
    const WAVE_FORMAT_PCM: u16 = 1;
    const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
    const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;

    unsafe fn release<T>(obj: *mut c_void) {
        if !obj.is_null() {
            let vtbl = *(obj as *const *const IUnknownVtbl);
            ((*vtbl).release)(obj);
            let _ = std::marker::PhantomData::<T>;
        }
    }

    fn check(hr: HResult, what: &str) -> Result<(), String> {
        if hr < 0 {
            Err(format!("{what} failed (HRESULT 0x{:08x})", hr as u32))
        } else {
            Ok(())
        }
    }

    #[derive(Clone, Copy, PartialEq)]
    enum SampleFormat {
        F32,
        I16,
    }

    /// Run one stream until idle shutdown (Ok) or error (Err). Idle =
    /// disabled, queue empty, no active voices for 2 seconds.
    pub fn run_stream() -> Result<(), String> {
        unsafe {
            let hr = CoInitializeEx(std::ptr::null(), COINIT_MULTITHREADED as u32);
            // S_FALSE (already initialized on this thread) is fine.
            check(hr, "CoInitializeEx")?;
            let result = run_stream_inner();
            CoUninitialize();
            result
        }
    }

    unsafe fn run_stream_inner() -> Result<(), String> {
        let mut enumerator: *mut c_void = std::ptr::null_mut();
        check(
            CoCreateInstance(
                &MMDeviceEnumerator,
                std::ptr::null_mut(),
                CLSCTX_ALL,
                &IID_IMM_DEVICE_ENUMERATOR,
                &mut enumerator,
            ),
            "CoCreateInstance(MMDeviceEnumerator)",
        )?;
        let enum_vtbl = *(enumerator as *const *const IMMDeviceEnumeratorVtbl);
        let mut device: *mut c_void = std::ptr::null_mut();
        let hr =
            ((*enum_vtbl).get_default_audio_endpoint)(enumerator, eRender, eConsole, &mut device);
        release::<()>(enumerator);
        check(hr, "GetDefaultAudioEndpoint")?;

        let device_vtbl = *(device as *const *const IMMDeviceVtbl);
        let mut client: *mut c_void = std::ptr::null_mut();
        let hr = ((*device_vtbl).activate)(
            device,
            &IID_I_AUDIO_CLIENT,
            CLSCTX_ALL,
            std::ptr::null(),
            &mut client,
        );
        release::<()>(device);
        check(hr, "IMMDevice::Activate(IAudioClient)")?;
        let client_vtbl = *(client as *const *const IAudioClientVtbl);

        let mut format_ptr: *mut WAVEFORMATEX = std::ptr::null_mut();
        let hr = ((*client_vtbl).get_mix_format)(client, &mut format_ptr);
        if hr < 0 || format_ptr.is_null() {
            release::<()>(client);
            return Err(format!("GetMixFormat failed (HRESULT 0x{:08x})", hr as u32));
        }
        // WAVEFORMATEX is packed(1) in windows-sys: read fields unaligned.
        let format = std::ptr::read_unaligned(format_ptr);
        let channels = format.nChannels.max(1) as usize;
        let sample_rate = format.nSamplesPerSec;
        let sample_format = if format.wFormatTag == WAVE_FORMAT_IEEE_FLOAT
            || (format.wFormatTag == WAVE_FORMAT_EXTENSIBLE
                && format.cbSize >= 22
                && guid_eq(
                    &std::ptr::read_unaligned((format_ptr as *const u8).add(24) as *const GUID),
                    &SUBTYPE_IEEE_FLOAT,
                )) {
            SampleFormat::F32
        } else if format.wFormatTag == WAVE_FORMAT_PCM && format.wBitsPerSample == 16 {
            SampleFormat::I16
        } else {
            CoTaskMemFree(format_ptr as *const c_void);
            release::<()>(client);
            return Err(format!(
                "unsupported mix format tag {} bits {}",
                format.wFormatTag, format.wBitsPerSample
            ));
        };

        let mut default_period: i64 = 0;
        let mut min_period: i64 = 0;
        let hr = ((*client_vtbl).get_device_period)(client, &mut default_period, &mut min_period);
        if hr < 0 || default_period <= 0 {
            default_period = 100_000; // 10ms in 100ns units
        }
        let hr = ((*client_vtbl).initialize)(
            client,
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
            default_period,
            0,
            format_ptr,
            std::ptr::null(),
        );
        CoTaskMemFree(format_ptr as *const c_void);
        if hr < 0 {
            release::<()>(client);
            return Err(format!(
                "IAudioClient::Initialize failed (HRESULT 0x{:08x})",
                hr as u32
            ));
        }

        let event = CreateEventW(std::ptr::null(), 0, 0, std::ptr::null());
        if event.is_null() {
            release::<()>(client);
            return Err("CreateEventW failed".into());
        }
        let mut render: *mut c_void = std::ptr::null_mut();
        let mut buffer_frames: u32 = 0;
        let setup = (|| -> Result<(), String> {
            check(
                ((*client_vtbl).set_event_handle)(client, event),
                "SetEventHandle",
            )?;
            check(
                ((*client_vtbl).get_service)(client, &IID_I_AUDIO_RENDER_CLIENT, &mut render),
                "GetService(IAudioRenderClient)",
            )?;
            check(
                ((*client_vtbl).get_buffer_size)(client, &mut buffer_frames),
                "GetBufferSize",
            )?;
            check(((*client_vtbl).start)(client), "IAudioClient::Start")?;
            Ok(())
        })();
        if let Err(err) = setup {
            release::<()>(render);
            CloseHandle(event);
            release::<()>(client);
            return Err(err);
        }
        let render_vtbl = *(render as *const *const IAudioRenderClientVtbl);
        tracing::info!(
            "theme sound: WASAPI shared stream open ({sample_rate}Hz, {channels}ch, buffer {buffer_frames} frames)"
        );

        let mut mixer = Mixer::new();
        let mut mono: Vec<f32> = vec![0.0; buffer_frames as usize];
        let mut last_activity = Instant::now();
        let result = loop {
            let wait = WaitForSingleObject(event, 100);
            if wait == 0xFFFF_FFFF {
                break Err("WaitForSingleObject failed".to_string());
            }
            if drain_into(&mut mixer, sample_rate) > 0 || mixer.active() > 0 {
                last_activity = Instant::now();
            }
            let mut padding: u32 = 0;
            let hr = ((*client_vtbl).get_current_padding)(client, &mut padding);
            if hr < 0 {
                break Err(format!(
                    "GetCurrentPadding failed (HRESULT 0x{:08x})",
                    hr as u32
                ));
            }
            let available = buffer_frames.saturating_sub(padding);
            if available > 0 {
                let mut data: *mut u8 = std::ptr::null_mut();
                let hr = ((*render_vtbl).get_buffer)(render, available, &mut data);
                if hr < 0 || data.is_null() {
                    break Err(format!("GetBuffer failed (HRESULT 0x{:08x})", hr as u32));
                }
                let frames = available as usize;
                mixer.render(&mut mono[..frames]);
                match sample_format {
                    SampleFormat::F32 => {
                        let out =
                            std::slice::from_raw_parts_mut(data as *mut f32, frames * channels);
                        for (i, frame) in out.chunks_exact_mut(channels).enumerate() {
                            frame.fill(mono[i]);
                        }
                    }
                    SampleFormat::I16 => {
                        let out =
                            std::slice::from_raw_parts_mut(data as *mut i16, frames * channels);
                        for (i, frame) in out.chunks_exact_mut(channels).enumerate() {
                            frame.fill((mono[i] * i16::MAX as f32) as i16);
                        }
                    }
                }
                let hr = ((*render_vtbl).release_buffer)(render, available, 0);
                if hr < 0 {
                    break Err(format!(
                        "ReleaseBuffer failed (HRESULT 0x{:08x})",
                        hr as u32
                    ));
                }
            }
            if !ENABLED.load(std::sync::atomic::Ordering::Relaxed)
                && mixer.active() == 0
                && last_activity.elapsed() > Duration::from_secs(2)
            {
                break Ok(());
            }
        };

        ((*client_vtbl).stop)(client);
        release::<()>(render);
        CloseHandle(event);
        release::<()>(client);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bucket_is_size_class_only() {
        assert_eq!(bucket_for_key(KeyCode::KeyA), SizeBucket::Normal);
        assert_eq!(bucket_for_key(KeyCode::Digit1), SizeBucket::Normal);
        assert_eq!(bucket_for_key(KeyCode::ShiftLeft), SizeBucket::Wide);
        assert_eq!(bucket_for_key(KeyCode::Enter), SizeBucket::Wide);
        assert_eq!(bucket_for_key(KeyCode::Space), SizeBucket::Space);
    }

    #[test]
    fn variation_stays_in_bounds() {
        for seed in 1..10_000u32 {
            let (pitch, gain) = variation(seed.wrapping_mul(2654435761));
            assert!((0.94..=1.06).contains(&pitch), "pitch {pitch}");
            assert!((0.85..=1.0).contains(&gain), "gain {gain}");
        }
    }

    #[test]
    fn voice_decays_and_finishes() {
        for theme in [SoundTheme::Pebble, SoundTheme::Brick] {
            let mut voice = Voice::new(theme, SizeBucket::Normal, 1.0, 42, 48_000);
            let mut early_peak = 0.0f32;
            let mut late_peak = 0.0f32;
            let total = voice.total;
            for i in 0..total {
                let s = voice.next_sample().abs();
                if i < total / 4 {
                    early_peak = early_peak.max(s);
                } else if i > total * 3 / 4 {
                    late_peak = late_peak.max(s);
                }
            }
            assert!(voice.finished());
            assert_eq!(voice.next_sample(), 0.0);
            assert!(early_peak > 0.05, "{theme:?} too quiet: {early_peak}");
            assert!(
                late_peak < early_peak * 0.25,
                "{theme:?} does not decay: early {early_peak} late {late_peak}"
            );
        }
    }

    #[test]
    fn space_bucket_is_lower_and_longer_than_normal() {
        let normal = synth_params(SoundTheme::Pebble, SizeBucket::Normal);
        let space = synth_params(SoundTheme::Pebble, SizeBucket::Space);
        assert!(space.freq < normal.freq);
        assert!(space.duration > normal.duration);
    }

    #[test]
    fn limiter_bounds_output() {
        assert!(soft_clip(100.0) <= 1.0);
        assert!(soft_clip(-100.0) >= -1.0);
        assert_eq!(soft_clip(0.0), 0.0);
        // 16 simultaneous full-volume voices still stay in range.
        let mut mixer = Mixer::new();
        for i in 0..MAX_VOICES {
            mixer.add(Voice::new(
                SoundTheme::Brick,
                SizeBucket::Space,
                1.0,
                100 + i as u32,
                48_000,
            ));
        }
        assert_eq!(mixer.active(), MAX_VOICES);
        let mut out = vec![0.0f32; 4_800];
        mixer.render(&mut out);
        assert!(out.iter().all(|s| s.abs() <= 1.0));
    }

    #[test]
    fn mixer_steals_oldest_when_full() {
        let mut mixer = Mixer::new();
        for i in 0..MAX_VOICES + 4 {
            mixer.add(Voice::new(
                SoundTheme::Pebble,
                SizeBucket::Normal,
                0.5,
                7 + i as u32,
                48_000,
            ));
        }
        assert_eq!(mixer.active(), MAX_VOICES);
    }

    #[test]
    fn queue_push_pop_and_full_drop() {
        let queue = BoundedQueue::<u32, 4>::new();
        assert!(queue.try_push(1));
        assert!(queue.try_push(2));
        assert_eq!(queue.try_pop(), Some(1));
        assert!(queue.try_push(3));
        assert!(queue.try_push(4));
        assert!(queue.try_push(5));
        assert!(!queue.try_push(6), "full queue must drop, not block");
        assert_eq!(queue.try_pop(), Some(2));
        assert_eq!(queue.try_pop(), Some(3));
        assert_eq!(queue.try_pop(), Some(4));
        assert_eq!(queue.try_pop(), Some(5));
        assert_eq!(queue.try_pop(), None);
        // Wrap-around cycles keep working.
        for i in 0..100u32 {
            assert!(queue.try_push(i));
            assert_eq!(queue.try_pop(), Some(i));
        }
    }

    #[test]
    fn queue_concurrent_producers() {
        use std::sync::Arc;
        let queue = Arc::new(BoundedQueue::<u32, 64>::new());
        let mut handles = Vec::new();
        for t in 0..4u32 {
            let q = queue.clone();
            handles.push(std::thread::spawn(move || {
                let mut pushed = 0;
                for i in 0..250u32 {
                    if q.try_push(t * 1000 + i) {
                        pushed += 1;
                    }
                }
                pushed
            }));
        }
        let pushed: u32 = handles.into_iter().map(|h| h.join().unwrap()).sum();
        let mut popped = 0;
        while queue.try_pop().is_some() {
            popped += 1;
        }
        assert_eq!(pushed, popped);
        assert!(pushed > 0);
    }
}
