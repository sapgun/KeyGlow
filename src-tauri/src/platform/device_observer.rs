//! Raw Input device observer (S7): observation only.
//!
//! A dedicated thread owns a message-only window, registers the
//! keyboard top-level collection (`0x01`/`0x06`, `RIDEV_INPUTSINK |
//! RIDEV_DEVNOTIFY`), and attributes each `WM_INPUT` to the keyboard
//! that produced it. Hotplug arrives as `WM_INPUT_DEVICE_CHANGE`.
//!
//! Why a separate thread: `WM_INPUT` is delivered to a window's
//! message queue, and the hook thread deliberately has no window
//! (P4). Bolting Raw Input onto the hook thread is impossible; reusing
//! the Tauri main window would couple observation to the UI window's
//! lifetime and needs framework plumbing. This thread mirrors the
//! foreground observer's shape instead: its own thread, its own
//! queue, a daemon lifetime (it ends with the process, like the
//! foreground observer), and no shared mutable state with the hook,
//! the safety worker, or the foreground observer.
//!
//! What it does NOT do (by design, see `docs/DEVICE-RESEARCH.md` §3):
//! block, suppress, or redirect any input. Raw Input is a notification
//! channel; a key the hook swallows may never produce a `WM_INPUT` at
//! all, so the observer can go blind exactly for blocked keys. The UI
//! says so. Injected input (`SendInput`) arrives with a NULL device
//! handle and is ignored, not attributed to a device.
//!
//! Failure mode: if the window cannot be created, registration fails,
//! or the message loop errors, the thread marks the device state
//! unavailable and emits `device:status-changed` once — a dead
//! observer is reported, never a silent stall — and then exits. It
//! never takes the hook down with it.

use tauri::AppHandle;

#[cfg(windows)]
use crate::commands::keyboard::{DeviceInputPayload, DeviceSnapshot, DeviceStatusPayload};
#[cfg(windows)]
use crate::keyboard::devices::{fallback_name, parse_vid_pid, DeviceInfo};
#[cfg(windows)]
use crate::keyboard::keycodes::identify_key;
#[cfg(windows)]
use crate::state::AppState;
#[cfg(windows)]
use std::collections::HashMap;
#[cfg(windows)]
use std::panic::AssertUnwindSafe;
#[cfg(windows)]
use std::time::Instant;
#[cfg(windows)]
use tauri::{Emitter, Manager};

/// RI_KEY_BREAK / RI_KEY_E0 from WinUser.h. windows-sys 0.59 does not
/// export these two as constants.
const RI_KEY_BREAK: u16 = 0x01;
const RI_KEY_E0: u16 = 0x02;

/// Start the observer thread (Windows only). On other platforms this
/// is a no-op: `get_devices` reports the observer as unavailable.
pub fn spawn_device_observer(app: AppHandle) {
    #[cfg(windows)]
    {
        std::thread::Builder::new()
            .name("keyglow-devices".into())
            .spawn(move || {
                let result = std::panic::catch_unwind(AssertUnwindSafe(|| observer_main(&app)));
                if result.is_err() {
                    // A panic must not silently kill observation.
                    tracing::error!("device observer thread panicked");
                    if let Some(state) = app.try_state::<AppState>() {
                        state
                            .devices
                            .lock()
                            .mark_unavailable("device observer stopped unexpectedly".to_string());
                    }
                    emit_status(&app, false, Some("device observer stopped unexpectedly"));
                }
            })
            .expect("failed to start device observer thread");
    }
    #[cfg(not(windows))]
    {
        let _ = app;
    }
}

/// Emit one event from the observer thread. Mirrors the foreground
/// observer: WebView2 delivery goes through the UI thread, with a
/// direct-emit fallback.
#[cfg(windows)]
fn emit<T: serde::Serialize + Clone + Send + 'static>(
    app: &AppHandle,
    event: &'static str,
    payload: T,
) {
    let posted = app.clone();
    let payload2 = payload.clone();
    let event2 = event;
    let emit_all = move || {
        let _ = posted.emit(event2, payload2);
    };
    if app.clone().run_on_main_thread(emit_all).is_err() {
        let _ = app.emit(event, payload);
    }
}

#[cfg(windows)]
fn emit_status(app: &AppHandle, available: bool, error: Option<&str>) {
    emit(
        app,
        "device:status-changed",
        DeviceStatusPayload {
            available,
            error: error.map(str::to_string),
        },
    );
}

/// Mark the state unavailable and tell the UI, exactly once per failure.
#[cfg(windows)]
fn report_unavailable(app: &AppHandle, why: &str) {
    tracing::error!("device observer unavailable: {why}");
    if let Some(state) = app.try_state::<AppState>() {
        state.devices.lock().mark_unavailable(why.to_string());
    }
    emit_status(app, false, Some(why));
}

/// Announce the full device list with its P3 stamp.
#[cfg(windows)]
fn emit_list(app: &AppHandle) {
    if let Some(state) = app.try_state::<AppState>() {
        let (safety_epoch, runtime_revision) = state.event_stamp();
        // Clone under the lock, then emit after dropping it: emitting
        // posts to the UI thread and must never hold observer state.
        let (devices, available, error) = {
            let guard = state.devices.lock();
            (guard.snapshot(), guard.available, guard.error.clone())
        };
        emit(
            app,
            "device:list-changed",
            DeviceSnapshot {
                devices,
                available,
                error,
                safety_epoch,
                runtime_revision,
            },
        );
    }
}

#[cfg(windows)]
fn observer_main(app: &AppHandle) {
    use windows_sys::core::w;
    use windows_sys::Win32::Foundation::{GetLastError, HWND, LPARAM, WPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, GetMessageW, RegisterClassExW, HWND_MESSAGE, WM_INPUT,
        WM_INPUT_DEVICE_CHANGE, WNDCLASSEXW,
    };

    unsafe extern "system" fn observer_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> isize {
        // Input is handled in the message loop below, before dispatch,
        // so this proc only needs the default behaviour.
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    let start = Instant::now();
    let hwnd = unsafe {
        let hinstance =
            windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null());
        let class_name = w!("KeyGlowDeviceObserver");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(observer_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class_name,
            hIconSm: std::ptr::null_mut(),
        };
        if RegisterClassExW(&wc) == 0 {
            report_unavailable(
                app,
                &format!(
                    "could not register device observer window (error {})",
                    GetLastError()
                ),
            );
            return;
        }
        let hwnd = CreateWindowExW(
            0,
            class_name,
            w!(""),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            std::ptr::null_mut(),
            hinstance,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            report_unavailable(
                app,
                &format!(
                    "could not create device observer window (error {})",
                    GetLastError()
                ),
            );
            return;
        }
        hwnd
    };

    if !register_keyboard_sink(hwnd) {
        report_unavailable(app, "could not register for Raw Input keyboard events");
        return;
    }

    // Initial enumeration, announced before any input arrives.
    let mut handles: HashMap<isize, String> = HashMap::new();
    refresh_devices(app, &mut handles);
    emit_list(app);

    // Message loop. WM_INPUT / WM_INPUT_DEVICE_CHANGE are handled
    // here, before DispatchMessageW, so no WndProc state plumbing
    // is needed. Everything else goes to the default proc.
    loop {
        let mut msg: windows_sys::Win32::UI::WindowsAndMessaging::MSG =
            unsafe { std::mem::zeroed() };
        let ret = unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) };
        if ret == 0 {
            // WM_QUIT: requested shutdown (never posted today; the
            // thread is a daemon, but handle it like a real exit).
            break;
        }
        if ret < 0 {
            report_unavailable(app, "device observer message loop failed");
            break;
        }
        if msg.message == WM_INPUT {
            handle_raw_input(app, msg.lParam, &mut handles, start);
        } else if msg.message == WM_INPUT_DEVICE_CHANGE {
            // wParam is GIDC_ARRIVAL or GIDC_REMOVAL; re-enumerate
            // either way — the list is small and the event is rare.
            refresh_devices(app, &mut handles);
            emit_list(app);
        }
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::TranslateMessage(&msg);
            windows_sys::Win32::UI::WindowsAndMessaging::DispatchMessageW(&msg);
        }
    }
}

/// Register the keyboard top-level collection on the observer window:
/// usage page 0x01 (Generic Desktop), usage 0x06 (Keyboard),
/// `RIDEV_INPUTSINK` (background delivery while trayed) +
/// `RIDEV_DEVNOTIFY` (hotplug notifications).
#[cfg(windows)]
fn register_keyboard_sink(hwnd: windows_sys::Win32::Foundation::HWND) -> bool {
    use windows_sys::Win32::UI::Input::{
        RegisterRawInputDevices, RAWINPUTDEVICE, RIDEV_DEVNOTIFY, RIDEV_INPUTSINK,
    };
    let device = RAWINPUTDEVICE {
        usUsagePage: 0x01,
        usUsage: 0x06,
        dwFlags: RIDEV_INPUTSINK | RIDEV_DEVNOTIFY,
        hwndTarget: hwnd,
    };
    let ok = unsafe {
        RegisterRawInputDevices(&device, 1, std::mem::size_of::<RAWINPUTDEVICE>() as u32)
    };
    ok != 0
}

/// Re-enumerate keyboards into shared state and rebuild the
/// handle -> interface-path cache. Attribution for surviving ids is
/// preserved by `DeviceState::replace_list`.
#[cfg(windows)]
fn refresh_devices(app: &AppHandle, handles: &mut HashMap<isize, String>) {
    let found = enumerate_devices();
    handles.clear();
    let mut infos = Vec::with_capacity(found.len());
    for (handle, info) in found {
        handles.insert(handle, info.id.clone());
        infos.push(info);
    }
    if let Some(state) = app.try_state::<AppState>() {
        state.devices.lock().replace_list(infos);
    }
}

/// Attribute one `WM_INPUT` to its keyboard. Injected input (NULL
/// device handle) and releases are ignored; only key-downs attribute.
#[cfg(windows)]
fn handle_raw_input(
    app: &AppHandle,
    lparam: windows_sys::Win32::Foundation::LPARAM,
    handles: &mut HashMap<isize, String>,
    start: Instant,
) {
    use windows_sys::Win32::UI::Input::{
        GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTHEADER, RID_INPUT, RIM_TYPEKEYBOARD,
    };

    let hraw = lparam as HRAWINPUT;
    unsafe {
        let mut size: u32 = 0;
        let ret = GetRawInputData(
            hraw,
            RID_INPUT,
            std::ptr::null_mut(),
            &mut size,
            std::mem::size_of::<RAWINPUTHEADER>() as u32,
        );
        if ret == u32::MAX || size == 0 {
            return;
        }
        let mut buf = vec![0u8; size as usize];
        let ret = GetRawInputData(
            hraw,
            RID_INPUT,
            buf.as_mut_ptr() as *mut core::ffi::c_void,
            &mut size,
            std::mem::size_of::<RAWINPUTHEADER>() as u32,
        );
        if ret == u32::MAX {
            return;
        }
        let raw = &*(buf.as_ptr() as *const RAWINPUT);
        if raw.header.dwType != RIM_TYPEKEYBOARD {
            return;
        }
        // NULL device handle: injected input (SendInput). It has no
        // source keyboard; never attribute it to a device.
        if raw.header.hDevice.is_null() {
            return;
        }
        let keyboard = raw.data.keyboard;
        if keyboard.Flags & RI_KEY_BREAK != 0 {
            return; // release: attribution happens on press only
        }
        let extended = keyboard.Flags & RI_KEY_E0 != 0;
        let Some(code) = identify_key(keyboard.VKey as u32, keyboard.MakeCode as u32, extended)
        else {
            return;
        };
        // Unknown handle (device arrived after the last enumeration):
        // refresh once and retry instead of dropping the press.
        let handle_key = raw.header.hDevice as isize;
        if !handles.contains_key(&handle_key) {
            refresh_devices(app, handles);
        }
        let Some(id) = handles.get(&handle_key).cloned() else {
            return;
        };
        if let Some(state) = app.try_state::<AppState>() {
            let now_ms = start.elapsed().as_millis() as u64;
            let attributed = state.devices.lock().note_input(&id, code.as_str(), now_ms);
            if attributed {
                let (safety_epoch, runtime_revision) = state.event_stamp();
                emit(
                    app,
                    "device:input",
                    DeviceInputPayload {
                        device_id: id,
                        key: code.as_str().to_string(),
                        last_seen_ms: now_ms,
                        safety_epoch,
                        runtime_revision,
                    },
                );
            }
        }
    }
}

/// Enumerate attached keyboards: (raw handle address, `DeviceInfo`).
/// The handle address is only a lookup key for this process run; the
/// `DeviceInfo.id` (interface path) is the stored identity.
#[cfg(windows)]
fn enumerate_devices() -> Vec<(isize, DeviceInfo)> {
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::UI::Input::{
        GetRawInputDeviceInfoW, GetRawInputDeviceList, RAWINPUTDEVICELIST, RIDI_DEVICEINFO,
        RIDI_DEVICENAME, RID_DEVICE_INFO, RIM_TYPEKEYBOARD,
    };

    unsafe {
        let mut count: u32 = 0;
        let ret = GetRawInputDeviceList(
            std::ptr::null_mut(),
            &mut count,
            std::mem::size_of::<RAWINPUTDEVICELIST>() as u32,
        );
        if ret == u32::MAX || count == 0 {
            return Vec::new();
        }
        let mut list = vec![
            RAWINPUTDEVICELIST {
                hDevice: std::ptr::null_mut(),
                dwType: 0,
            };
            count as usize
        ];
        let ret = GetRawInputDeviceList(
            list.as_mut_ptr(),
            &mut count,
            std::mem::size_of::<RAWINPUTDEVICELIST>() as u32,
        );
        if ret == u32::MAX {
            return Vec::new();
        }
        let mut out = Vec::new();
        for entry in list.iter().take(count as usize) {
            if entry.dwType != RIM_TYPEKEYBOARD {
                continue;
            }
            let Some((path, keys_total)) = device_details(entry.hDevice) else {
                continue;
            };
            let (vendor_id, product_id) = parse_vid_pid(&path);
            let name = resolve_name(&path, vendor_id, product_id);
            out.push((
                entry.hDevice as isize,
                DeviceInfo {
                    id: path,
                    name,
                    vendor_id,
                    product_id,
                    keys_total,
                    has_input: false,
                    last_key: None,
                    last_seen_ms: None,
                },
            ));
        }
        out
    }
}

/// Buffer length, in u16 elements, for a `RIDI_DEVICENAME` query
/// whose reported size is `reported_size`. The reported size is a
/// character count for this uiCommand only (see `device_details`),
/// so the element count equals the reported size — dividing by two
/// as if it were bytes is the heap-overflow bug this pins down.
#[cfg(any(windows, test))]
fn devicename_buf_len(reported_size: u32) -> usize {
    reported_size as usize
}

/// Interface path + total key count for one keyboard handle.
#[cfg(windows)]
fn device_details(
    hdevice: windows_sys::Win32::Foundation::HANDLE,
) -> Option<(String, Option<u32>)> {
    use windows_sys::Win32::UI::Input::{
        GetRawInputDeviceInfoW, RIDI_DEVICEINFO, RIDI_DEVICENAME, RID_DEVICE_INFO, RIM_TYPEKEYBOARD,
    };

    unsafe {
        // Name first: a keyboard with no readable name still has a path.
        let mut size: u32 = 0;
        let ret = GetRawInputDeviceInfoW(hdevice, RIDI_DEVICENAME, std::ptr::null_mut(), &mut size);
        if ret == u32::MAX || size == 0 {
            return None;
        }
        // RIDI_DEVICENAME is the one uiCommand whose size is a
        // character count (WCHARs, terminator included), not a byte
        // count. Allocating size/2 u16 elements here halved the
        // buffer while `size` still told Windows the full character
        // count, so the second call overran the heap and the process
        // died with STATUS_HEAP_CORRUPTION on launch whenever a real
        // keyboard enumerated (found in physical verification,
        // 2026-12-30). The buffer must hold `size` u16 elements.
        let mut buf = vec![0u16; devicename_buf_len(size)];
        let ret = GetRawInputDeviceInfoW(
            hdevice,
            RIDI_DEVICENAME,
            buf.as_mut_ptr() as *mut core::ffi::c_void,
            &mut size,
        );
        if ret == u32::MAX {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let path = String::from_utf16_lossy(&buf[..end]);

        // Key count, best-effort: a device that will not report it
        // still enumerates, just without the count.
        let mut info = RID_DEVICE_INFO {
            cbSize: std::mem::size_of::<RID_DEVICE_INFO>() as u32,
            dwType: 0,
            Anonymous: std::mem::zeroed(),
        };
        let mut info_size = std::mem::size_of::<RID_DEVICE_INFO>() as u32;
        let ret = GetRawInputDeviceInfoW(
            hdevice,
            RIDI_DEVICEINFO,
            &mut info as *mut RID_DEVICE_INFO as *mut core::ffi::c_void,
            &mut info_size,
        );
        let keys_total = if ret != u32::MAX && info.dwType == RIM_TYPEKEYBOARD {
            Some(info.Anonymous.keyboard.dwNumberOfKeysTotal)
        } else {
            None
        };
        Some((path, keys_total))
    }
}

/// Friendly name via the HID API (manufacturer + product strings),
/// falling back to a VID/PID name when the device cannot be opened
/// or reports no strings. Opening is read-only and best-effort:
/// some devices refuse `CreateFile` without admin rights.
#[cfg(windows)]
fn resolve_name(path: &str, vendor_id: Option<u16>, product_id: Option<u16>) -> String {
    use windows_sys::Win32::Devices::HumanInterfaceDevice::{
        HidD_GetManufacturerString, HidD_GetProductString,
    };
    use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_READ, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };

    unsafe {
        let wide: Vec<u16> = path.encode_utf16().chain([0]).collect();
        let handle = CreateFileW(
            wide.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        );
        if handle == INVALID_HANDLE_VALUE || handle.is_null() {
            return fallback_name(vendor_id, product_id);
        }
        let manufacturer = hid_string(handle, HidD_GetManufacturerString);
        let product = hid_string(handle, HidD_GetProductString);
        CloseHandle(handle);
        match (manufacturer, product) {
            (Some(m), Some(p)) if !m.is_empty() && !p.is_empty() => format!("{m} {p}"),
            (_, Some(p)) if !p.is_empty() => p,
            (Some(m), _) if !m.is_empty() => m,
            _ => fallback_name(vendor_id, product_id),
        }
    }
}

#[cfg(windows)]
fn hid_string(
    handle: windows_sys::Win32::Foundation::HANDLE,
    f: unsafe extern "system" fn(
        windows_sys::Win32::Foundation::HANDLE,
        *mut core::ffi::c_void,
        u32,
    ) -> windows_sys::Win32::Foundation::BOOLEAN,
) -> Option<String> {
    let mut buf = [0u16; 128];
    let ok = unsafe {
        f(
            handle,
            buf.as_mut_ptr() as *mut core::ffi::c_void,
            (buf.len() * 2) as u32,
        )
    };
    if ok == 0 {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let s = String::from_utf16_lossy(&buf[..end]).trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

#[cfg(test)]
mod tests {
    use super::devicename_buf_len;

    #[test]
    fn devicename_size_is_characters_not_bytes() {
        // A typical interface path reports ~90-120 characters. The
        // buffer must hold that many u16 elements; size/2 was the
        // heap overflow that crashed launch on a real keyboard.
        assert_eq!(devicename_buf_len(104), 104);
        assert_eq!(devicename_buf_len(1), 1);
    }
}
