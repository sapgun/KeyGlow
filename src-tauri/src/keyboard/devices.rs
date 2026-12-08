//! Device observation state (S7): identification only, never blocking.
//!
//! The observer enumerates keyboards, attributes input to the device
//! that produced it, and reports hotplug. It never touches `SafetyState`,
//! never holds `convergence_lock()`, never writes `settings.json`, and
//! never changes what the hook blocks. Per-device *filtering* is not
//! possible from Raw Input alone (see `docs/DEVICE-RESEARCH.md` §3);
//! this module is the identification half only.
//!
//! Identity: the device interface path (`RIDI_DEVICENAME`) is the only
//! stable key. Raw `hDevice` values are recycled across reconnects and
//! must never be stored or shown as an identity.

use serde::Serialize;

/// One keyboard as the observer sees it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInfo {
    /// Device interface path (stable identity).
    pub id: String,
    /// Friendly name (HID manufacturer + product), or a VID/PID
    /// fallback when the device reports none.
    pub name: String,
    pub vendor_id: Option<u16>,
    pub product_id: Option<u16>,
    /// Total keys reported by the device, when it reports one.
    pub keys_total: Option<u32>,
    /// Whether this device has produced input since the app started.
    /// Enumeration is full of phantom keyboards (embedded controllers,
    /// virtual keyboards); this flag is how the UI tells a real
    /// keyboard from a phantom entry.
    pub has_input: bool,
    /// Last KeyCode attributed to this device, if any.
    pub last_key: Option<String>,
    /// Monotonic ms timestamp of the last attributed input.
    pub last_seen_ms: Option<u64>,
}

/// Mutable device state, owned by `AppState`. Only the device observer
/// thread writes it (behind its lock); the `get_devices` command reads it.
#[derive(Default)]
pub struct DeviceState {
    devices: Vec<DeviceInfo>,
    /// False before the first successful enumeration, or after the
    /// observer thread died. The UI shows the error instead of an
    /// empty list in that case.
    pub available: bool,
    pub error: Option<String>,
}

impl DeviceState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Replace the device list with a fresh enumeration, preserving
    /// attribution (`has_input` / `last_key` / `last_seen_ms`) for ids
    /// that survive, keyed by interface path. Devices that vanished
    /// drop out; their attribution is forgotten with them.
    pub fn replace_list(&mut self, fresh: Vec<DeviceInfo>) {
        let mut next = fresh;
        for device in next.iter_mut() {
            if let Some(old) = self.devices.iter().find(|d| d.id == device.id) {
                device.has_input = old.has_input;
                device.last_key = old.last_key.clone();
                device.last_seen_ms = old.last_seen_ms;
            }
        }
        self.devices = next;
        self.available = true;
        self.error = None;
    }

    /// Attribute one key press to a device by interface path. Returns
    /// false (and changes nothing) for an unknown id: a press from a
    /// device that vanished from the enumeration is not invented into
    /// the list.
    pub fn note_input(&mut self, id: &str, key: &str, now_ms: u64) -> bool {
        let Some(device) = self.devices.iter_mut().find(|d| d.id == id) else {
            return false;
        };
        device.has_input = true;
        device.last_key = Some(key.to_string());
        device.last_seen_ms = Some(now_ms);
        true
    }

    pub fn snapshot(&self) -> Vec<DeviceInfo> {
        self.devices.clone()
    }

    /// The observer thread died or could not start: keep the last list
    /// (if any) but mark it unavailable so the UI says so instead of
    /// silently showing stale devices as live.
    pub fn mark_unavailable(&mut self, error: String) {
        self.available = false;
        self.error = Some(error);
    }
}

/// Parse VID/PID out of a device interface path
/// (`\\?\HID#VID_046D&PID_C33B&MI_00#...`). Case-insensitive hex;
/// a missing or malformed field yields `None` for that half.
pub fn parse_vid_pid(path: &str) -> (Option<u16>, Option<u16>) {
    fn field(path: &str, key: &str) -> Option<u16> {
        let upper = path.to_ascii_uppercase();
        let start = upper.find(key)? + key.len();
        let hex = upper.get(start..start + 4)?;
        u16::from_str_radix(hex, 16).ok()
    }
    (field(path, "VID_"), field(path, "PID_"))
}

/// Fallback display name when the device reports no friendly name.
pub fn fallback_name(vendor_id: Option<u16>, product_id: Option<u16>) -> String {
    match (vendor_id, product_id) {
        (Some(v), Some(p)) => format!("Keyboard VID_{v:04X} PID_{p:04X}"),
        _ => "Unknown keyboard".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: &str) -> DeviceInfo {
        DeviceInfo {
            id: id.to_string(),
            name: "Test".to_string(),
            vendor_id: None,
            product_id: None,
            keys_total: None,
            has_input: false,
            last_key: None,
            last_seen_ms: None,
        }
    }

    #[test]
    fn parse_vid_pid_typical_path() {
        let (vid, pid) = parse_vid_pid(
            r"\\?\HID#VID_046D&PID_C33B&MI_00#7&1a2b3c4d&0&0000#{884b96c3-56ef-11d1-bc8c-00a0c91405dd}",
        );
        assert_eq!(vid, Some(0x046D));
        assert_eq!(pid, Some(0xC33B));
    }

    #[test]
    fn parse_vid_pid_lowercase_hex() {
        let (vid, pid) = parse_vid_pid(r"\\?\HID#VID_046d&PID_c33b&MI_00#1&2&3");
        assert_eq!(vid, Some(0x046D));
        assert_eq!(pid, Some(0xC33B));
    }

    #[test]
    fn parse_vid_pid_missing_fields() {
        assert_eq!(parse_vid_pid(r"\\?\HID#MI_00#1&2&3"), (None, None));
        assert_eq!(
            parse_vid_pid(r"\\?\HID#VID_046D&MI_00#1&2&3"),
            (Some(0x046D), None)
        );
        // Truncated hex is not a VID.
        assert_eq!(
            parse_vid_pid(r"\\?\HID#VID_046&PID_C33B#1"),
            (None, Some(0xC33B))
        );
    }

    #[test]
    fn fallback_name_formats() {
        assert_eq!(
            fallback_name(Some(0x046D), Some(0xC33B)),
            "Keyboard VID_046D PID_C33B"
        );
        assert_eq!(fallback_name(None, None), "Unknown keyboard");
        assert_eq!(fallback_name(Some(0x046D), None), "Unknown keyboard");
    }

    #[test]
    fn replace_list_preserves_attribution_for_survivors() {
        let mut state = DeviceState::new();
        state.replace_list(vec![device("a"), device("b")]);
        assert!(state.note_input("a", "KeyA", 100));
        state.replace_list(vec![device("a"), device("c")]);
        let snap = state.snapshot();
        assert_eq!(snap.len(), 2);
        let a = snap.iter().find(|d| d.id == "a").unwrap();
        assert!(a.has_input);
        assert_eq!(a.last_key.as_deref(), Some("KeyA"));
        assert_eq!(a.last_seen_ms, Some(100));
        // "c" is fresh: no attribution carried over.
        let c = snap.iter().find(|d| d.id == "c").unwrap();
        assert!(!c.has_input);
        assert_eq!(c.last_key, None);
    }

    #[test]
    fn note_input_unknown_id_is_ignored() {
        let mut state = DeviceState::new();
        state.replace_list(vec![device("a")]);
        assert!(!state.note_input("gone", "KeyA", 100));
        assert_eq!(state.snapshot().len(), 1);
        assert!(!state.snapshot()[0].has_input);
    }

    #[test]
    fn mark_unavailable_keeps_last_list() {
        let mut state = DeviceState::new();
        state.replace_list(vec![device("a")]);
        assert!(state.available);
        state.mark_unavailable("observer died".to_string());
        assert!(!state.available);
        assert_eq!(state.error.as_deref(), Some("observer died"));
        assert_eq!(state.snapshot().len(), 1);
    }
}
