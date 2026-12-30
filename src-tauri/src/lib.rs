mod audio;
mod commands;
mod control;
mod i18n;
mod ipc;
mod keyboard;
mod platform;
mod profiles;
mod state;
mod tray;

use commands::*;
use keyboard::hook::HookEvent;
use keyboard::hook_lifecycle::HookExit;
use keyboard::SafetyState;
use platform::device_observer::spawn_device_observer;
use platform::foreground::spawn_foreground_observer;
use platform::start_input_backend;
use state::AppState;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use tauri::{Emitter, Manager};

pub fn show_main(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

fn emit_key(app: &tauri::AppHandle, event: &str, code: &str, seq: u64) {
    static WARNED: AtomicBool = AtomicBool::new(false);
    // P3: the native event sequence travels with the key event so the UI
    // can order key events against pressed-snapshot responses. Without it,
    // a snapshot taken before a key-down but applied after would drop the
    // physically held key from the display.
    #[derive(serde::Serialize, Clone, Debug)]
    struct KeyPressPayload<'a> {
        code: &'a str,
        seq: u64,
    }
    if let Err(err) = app.emit(event, KeyPressPayload { code, seq }) {
        if !WARNED.swap(true, Ordering::Relaxed) {
            tracing::error!("failed to emit {event} to UI: {err}");
        }
    }
}

fn dispatch_hook_event(app: &tauri::AppHandle, event: HookEvent) {
    match event {
        HookEvent::KeyDown { code, seq } => emit_key(app, "keyboard:key-down", code.as_str(), seq),
        HookEvent::KeyUp { code, seq } => emit_key(app, "keyboard:key-up", code.as_str(), seq),
        HookEvent::EmergencyUnlock { epoch } => {
            if let Some(state) = app.try_state::<AppState>() {
                // Fallback path: converges only if the safety worker hasn't,
                // and never blocks the UI thread. If the worker is already
                // converging, it will pick up the latest epoch itself via
                // pending_epoch(), so skipping here loses nothing.
                if state.safety.reconciled_epoch() < epoch {
                    if let Some(_work) = state.safety.try_convergence_lock() {
                        // Re-check under the lock: the worker may have
                        // finished while we were deciding.
                        let target = state.safety.epoch();
                        if state.safety.reconciled_epoch() < target {
                            let _elected = state.safety.claim_reconcile(target);
                            state.emergency_unlock();
                            state.safety.complete_reconcile(target);
                            drop(_work);
                            emit_safety_converged(app);
                        }
                    }
                }
            }
        }
    }
}

/// Converge UI + tray to the post-emergency safe state. Idempotent: safe to
/// call from the worker, the event pump, or a stale-command path.
pub(crate) fn emit_safety_converged(app: &tauri::AppHandle) {
    use crate::commands::keyboard::{CatLockPayload, EmergencyPayload, StateChangedPayload};
    if let Some(state) = app.try_state::<AppState>() {
        // P3: every payload carries the ordering stamp. The emergency event
        // fires only after complete_reconcile, so its (epoch, revision) is
        // authoritative truth the UI can floor on: anything older is stale.
        let epoch = state.safety.epoch();
        let runtime_revision = state.runtime_revision.load(Ordering::SeqCst);
        let _ = app.emit(
            "keyboard:emergency-unlock",
            EmergencyPayload {
                epoch,
                runtime_revision,
            },
        );
        let _ = app.emit(
            "keyboard:state-changed",
            StateChangedPayload {
                keys: state.snapshot_disabled(),
                safety_epoch: epoch,
                runtime_revision,
            },
        );
        let _ = app.emit(
            "keyboard:cat-lock",
            CatLockPayload {
                locked: false,
                safety_epoch: epoch,
                runtime_revision,
            },
        );
        let _ = app.emit("profile:changed", state.config.lock().clone());
        tray::refresh(app);
        tracing::warn!("emergency unlock converged (Default profile, all keys enabled)");
    }
}

/// Discard a mutating command that was in flight while an emergency press
/// landed: its intent must not re-disable keys after the unlock.
///
/// Convergence here is forced, not claim-based: the stale command's own
/// mutations may have landed *after* the worker's convergence, so election
/// alone cannot be relied on to repair them. The work is serialized with the
/// worker/pump paths via the convergence lock (blocking is fine: command
/// handlers run on a thread pool, never on the hook callback or UI thread),
/// and the completion marker is advanced only after the work finished.
/// `emergency_unlock` is idempotent (controller enable-all, Default
/// selection, cleared disable set, best-effort persist), and this path only
/// runs on a genuine race, never once per press.
pub(crate) fn discard_stale_command(app: &tauri::AppHandle, state: &AppState, reason: &'static str) {
    {
        let _work = state.safety.convergence_lock();
        let target = state.safety.epoch();
        let _elected = state.safety.claim_reconcile(target);
        state.emergency_unlock();
        state.safety.complete_reconcile(target);
    }
    emit_safety_converged(app);
    tracing::warn!("command discarded after emergency unlock ({reason})");
}

fn spawn_event_pump(app: tauri::AppHandle, rx: std::sync::mpsc::Receiver<HookEvent>) {
    std::thread::Builder::new()
        .name("keyglow-events".into())
        .spawn(move || {
            while let Ok(event) = rx.recv() {
                let handle = app.clone();
                let posted = handle.clone();
                // WebView2 eval must run on the UI thread; emitting from the
                // hook pump thread otherwise never reaches the keyboard graphic.
                if handle
                    .run_on_main_thread(move || dispatch_hook_event(&posted, event))
                    .is_err()
                {
                    dispatch_hook_event(&app, event);
                }
            }
        })
        .expect("failed to start event pump thread");
}

/// Safety worker for emergency unlock (HF-01, P2).
///
/// The hook thread only bumps the safety epoch and wakes this worker over an
/// unbounded channel, so a saturated UI event queue (or a delayed UI thread)
/// can never lose the unlock: the epoch latch is authoritative and the worker
/// converges config + controller + persist on its own thread. UI/tray events
/// still go through the main thread, mirroring the event pump.
///
/// Convergence protocol (P2): the worker loops on `pending_epoch()` and, for
/// each pending epoch, takes the convergence lock (blocking is fine here:
/// this is a dedicated background thread, never the hook callback or the UI
/// thread), re-checks under the lock, runs the idempotent
/// `emergency_unlock()`, and only then advances the completion marker. A
/// newer trigger landing mid-work is picked up by the next loop iteration,
/// and convergence work never overlaps with the pump fallback or the
/// stale-command path.
fn spawn_safety_worker(
    app: tauri::AppHandle,
    safety: Arc<SafetyState>,
    wake: Receiver<()>,
) {
    std::thread::Builder::new()
        .name("keyglow-safety".into())
        .spawn(move || {
            while wake.recv().is_ok() {
                // Coalesce rapid repeated presses; the epoch decides the work.
                while wake.try_recv().is_ok() {}
                let Some(state) = app.try_state::<AppState>() else {
                    continue;
                };
                let mut did_work = false;
                loop {
                    if safety.pending_epoch().is_none() {
                        break;
                    }
                    {
                        let _work = safety.convergence_lock();
                        // Re-check under the lock: another path may have
                        // converged while we were waiting for it.
                        if safety.reconciled_epoch() >= safety.epoch() {
                            break;
                        }
                        let target = safety.epoch();
                        let _elected = safety.claim_reconcile(target);
                        state.emergency_unlock();
                        safety.complete_reconcile(target);
                        did_work = true;
                    }
                    // Loop again: a newer epoch may have landed during the work.
                }
                if did_work {
                    let handle = app.clone();
                    let posted = handle.clone();
                    if handle
                        .run_on_main_thread(move || emit_safety_converged(&posted))
                        .is_err()
                    {
                        emit_safety_converged(&app);
                    }
                }
            }
        })
        .expect("failed to start safety worker thread");
}

/// Watch the hook thread's terminal report (HF-07).
///
/// The hook thread reports exactly once on exit. A requested shutdown is
/// silent; an unexpected death flips `hook_active`/`hook_error` — no more
/// stale "keyboard control active" — and emits `hook:status-changed` so the
/// UI updates without waiting for the next snapshot poll. The update runs
/// on this dedicated watcher thread, never on the hook callback.
fn spawn_hook_watcher(app: tauri::AppHandle, exit_rx: Receiver<HookExit>) {
    std::thread::Builder::new()
        .name("keyglow-hook-watch".into())
        .spawn(move || {
            while let Ok(exit) = exit_rx.recv() {
                // Records the exit in the lifecycle machine; true only when
                // this newly surfaced a failure (announce-once).
                if !keyboard::hook::lifecycle_note_thread_exit(&exit) {
                    continue;
                }
                let reason = exit.error.unwrap_or_else(|| {
                    "keyboard hook stopped unexpectedly; restart the app to restore keyboard control"
                        .to_string()
                });
                tracing::error!("keyboard hook thread died: {reason}");
                if let Some(state) = app.try_state::<AppState>() {
                    state.hook_active.store(false, Ordering::SeqCst);
                    *state.hook_error.lock() = Some(reason.clone());
                }
                let _ = app.emit(
                    "hook:status-changed",
                    commands::keyboard::HookStatusPayload {
                        hook_active: false,
                        hook_error: Some(reason),
                    },
                );
            }
        })
        .expect("failed to start hook watcher thread");
}

/// S9: the macro tick thread. Polls the controller every 25ms when idle,
/// and wakes at the next due step (at most 25ms out) while a run is in
/// progress — so the first step of a run starts at most 25ms after its
/// trigger press. The tick and its `SendInput` run atomically inside the
/// controller (same lock discipline as the hook callback), so a cancel
/// key cannot interleave a down after the run's up. A daemon thread: it
/// ends with the process.
fn spawn_macro_tick_thread(controller: Arc<dyn keyboard::engine::KeyboardController>) {
    std::thread::Builder::new()
        .name("keyglow-macro".into())
        .spawn(move || loop {
            let now_ms = keyboard::engine::macro_now_ms();
            let (running, next_due) = controller.macro_tick_execute(now_ms);
            let sleep_ms = if running {
                next_due
                    .map(|due| due.saturating_sub(now_ms).max(1))
                    .unwrap_or(25)
                    .min(25)
            } else {
                25
            };
            std::thread::sleep(std::time::Duration::from_millis(sleep_ms));
        })
        .expect("failed to start macro tick thread");
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "keyglow=info,keyglow_lib=info".into()),
        )
        .with_target(false)
        .init();

    tracing::info!("KeyGlow starting");

    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main(app);
        }))
        .plugin(tauri_plugin_autostart::Builder::new().build())
        .invoke_handler(tauri::generate_handler![
            get_app_state,
            set_key_enabled,
            enable_all_keys,
            set_cat_lock,
            select_layout,
            import_layout,
            delete_custom_layout,
            list_custom_layouts,
            set_onboarded,
            set_start_with_windows,
            set_locale,
            set_theme,
            set_theme_sound,
            preview_theme_sound,
            show_main_window,
            get_profiles,
            select_profile,
            create_profile,
            duplicate_profile,
            rename_profile,
            delete_profile,
            reset_profile,
            get_app_rules,
            save_app_rule,
            delete_app_rule,
            save_remap_rule,
            delete_remap_rule,
            save_macro,
            delete_macro,
            save_layer,
            delete_layer,
            validate_qmk_keymap,
            import_qmk_keymap,
            validate_via_keymap,
            import_via_keymap,
            export_qmk_keymap,
            export_via_keymap,
            set_auto_profile_enabled,
            resume_auto_profile,
            get_app_profile_status,
            retry_persist,
            get_pressed_snapshot,
            get_devices,
            set_emergency_shortcut,
            agent_plan_preview,
            agent_plan_apply,
            agent_change_undo,
        ])
        .setup(|app| {
            let path = match app.path().app_config_dir() {
                Ok(dir) => dir.join("settings.json"),
                Err(err) => {
                    tracing::warn!("app config dir unavailable ({err}); using temp");
                    std::env::temp_dir().join("keyglow").join("settings.json")
                }
            };

            let config = crate::profiles::load(&path);
            // Theme sound PoC: publish persisted settings to the
            // hook-visible atomics (default OFF holds no device).
            audio::apply_settings(
                config.theme_sound.enabled,
                &config.theme_sound.theme_id,
                config.theme_sound.volume,
            );
            let backend = start_input_backend();
            if let Err(err) = backend.controller.set_emergency_shortcut(&config.emergency_shortcut) {
                tracing::error!("configured emergency shortcut invalid ({err}); retaining default escape");
            }

            let keys = config
                .current_profile()
                .map(|p| crate::state::parse_key_ids(&p.disabled_keys))
                .unwrap_or_default();
            backend.controller.set_disabled_keys(&keys);
            // S8: the current profile's remap rules apply from startup
            // (the engine is fresh, so the flush is empty).
            let rules = config
                .current_profile()
                .map(|p| crate::state::parse_remap_rules(&p.remappings))
                .unwrap_or_default();
            let _ = backend.controller.set_remap_rules(&rules);
            // S9: the current profile's macros and layers apply from
            // startup too (no run is in progress, no layer is active).
            let macros = config
                .current_profile()
                .map(|p| p.macros.clone())
                .unwrap_or_default();
            let _ = backend.controller.set_macros(&macros);
            let layers = config
                .current_profile()
                .map(|p| p.layers.clone())
                .unwrap_or_default();
            let _ = backend.controller.set_layers(&layers);

            if backend.hook_active {
                tracing::info!("keyboard control active");
            } else {
                tracing::error!(
                    "keyboard control unavailable: {:?}",
                    backend.hook_error
                );
            }

            let start_with_windows = config.start_with_windows;
            // S9: the macro tick thread needs the controller after it
            // moves into AppState.
            let macro_controller = backend.controller.clone();
            app.manage(AppState {
                controller: backend.controller,
                config: parking_lot::Mutex::new(config),
                config_path: path,
                hook_active: AtomicBool::new(backend.hook_active),
                hook_error: parking_lot::Mutex::new(backend.hook_error),
                shutdown: backend.shutdown,
                safety: backend.safety.clone(),
                persist_lock: parking_lot::Mutex::new(()),
                persisted_revision: AtomicU64::new(0),
                persist_error: parking_lot::Mutex::new(None),
                persist_error_kind: parking_lot::Mutex::new(None),
                runtime_revision: AtomicU64::new(0),
                app_profiles: parking_lot::Mutex::new(
                    crate::profiles::app_profiles::AppProfileRuntime::new(
                        crate::profiles::DEFAULT_PROFILE_ID,
                    ),
                ),
                devices: parking_lot::Mutex::new(crate::keyboard::devices::DeviceState::new()),
                agent_writes: parking_lot::Mutex::new(
                    crate::control::write::AgentWriteState::new(),
                ),
            });

            spawn_event_pump(app.handle().clone(), backend.events);
            spawn_safety_worker(
                app.handle().clone(),
                backend.safety,
                backend.safety_wake,
            );
            // S9: the macro tick thread (daemon; ends with the process).
            spawn_macro_tick_thread(macro_controller);
            if let Some(exit_rx) = backend.hook_exit {
                spawn_hook_watcher(app.handle().clone(), exit_rx);
            }
            // S5: the foreground observer runs on its own thread, away
            // from the hook callback. No-op off Windows.
            spawn_foreground_observer(app.handle().clone());
            // S7: the Raw Input device observer runs on its own thread
            // with its own message-only window. Observation only; it
            // never touches the hook, safety, or settings. No-op off
            // Windows.
            spawn_device_observer(app.handle().clone());
            // Agent-native stage 2: named-pipe IPC (reads + validated writes) + state
            // -meta event watcher on their own threads. Failure is
            // logged inside and never blocks keyboard control.
            let _ipc_hub = ipc::spawn(app.handle().clone());
            tray::setup(app.handle())?;

            if let Some(window) = app.get_webview_window("main") {
                if let Ok(size) = window.inner_size() {
                    if size.width < 1000 || size.height < 640 {
                        let _ = window.set_size(tauri::LogicalSize::new(1320.0, 860.0));
                    }
                }
                let _ = window.show();
                let _ = window.set_focus();
            }

            if start_with_windows {
                let _ = crate::commands::keyboard::apply_autostart(app.handle(), true);
            }

            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        });

    let app = builder
        .build(tauri::generate_context!())
        .expect("failed to build KeyGlow");

    app.run(|app_handle, event| {
        if let tauri::RunEvent::Exit = event {
            tracing::info!("KeyGlow exiting; releasing keyboard hook");
            if let Some(state) = app_handle.try_state::<AppState>() {
                (state.shutdown)();
            }
        }
    });
}

#[cfg(test)]
mod layout_tests {
    use crate::keyboard::KeyCode;
    use serde::Deserialize;
    use std::collections::HashSet;
    use std::fs;
    use std::path::PathBuf;

    #[derive(Deserialize)]
    struct Layout {
        id: String,
        keys: Vec<KeyDef>,
    }

    #[derive(Deserialize)]
    struct KeyDef {
        code: String,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        #[serde(default)]
        unsupported: bool,
    }

    #[test]
    fn layouts_are_valid() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../src/layouts");
        let mut found = 0;
        let mut ids = HashSet::new();
        for entry in fs::read_dir(&dir).expect("layouts dir") {
            let path = entry.unwrap().path();
            if path.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            found += 1;
            let layout: Layout =
                serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
            ids.insert(layout.id.clone());
            let mut codes = HashSet::new();
            for key in &layout.keys {
                assert!(key.w > 0.0 && key.h > 0.0, "{} has non-positive size", key.code);
                assert!(key.x >= 0.0 && key.y >= 0.0, "{} has negative origin", key.code);
                if !codes.insert(key.code.clone()) {
                    // Packs: a few codes are shared by two physical keys
                    // because the hardware sends one scan code from both
                    // (see scripts/validate-layouts.mjs duplicateAllowed).
                    assert!(
                        shared_code(&layout.id, &key.code),
                        "duplicate {} in {}",
                        key.code,
                        layout.id
                    );
                }
                if !key.unsupported {
                    assert!(
                        KeyCode::from_id(&key.code).is_some(),
                        "unknown code {} in {}",
                        key.code,
                        layout.id
                    );
                }
            }
        }
        assert_eq!(found, 10, "expected ten layout files");
        // S6: 5 ANSI + ISO + JIS. Packs: HHKB, Alice, split.
        for id in [
            "fullsize-ansi",
            "tkl-ansi",
            "75-ansi",
            "65-ansi",
            "60-ansi",
            "fullsize-iso",
            "fullsize-jis",
            "hhkb",
            "alice",
            "split",
        ] {
            assert!(ids.contains(id), "missing layout {id}");
        }
    }

    /// Codes two physical keys share in one pack layout (one scan code
    /// from both keys; the hook cannot tell them apart). Must match
    /// `duplicateAllowed` in scripts/validate-layouts.mjs.
    fn shared_code(layout_id: &str, code: &str) -> bool {
        match layout_id {
            "alice" => matches!(code, "Backquote" | "KeyB" | "Space" | "MetaLeft"),
            "split" => matches!(
                code,
                "ArrowLeft" | "ArrowRight" | "Backspace" | "Quote" | "ShiftLeft" | "Fn"
            ),
            _ => false,
        }
    }
}
