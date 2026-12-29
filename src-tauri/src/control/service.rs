//! Read-only conversions from `AppState` to protocol types.
//!
//! Lock discipline: each function takes short-lived read locks in the
//! same spirit as the existing snapshot commands and never holds one
//! lock across another subsystem's lock. No function here blocks on
//! the hook, the safety convergence lock, or disk I/O.

use crate::profiles::app_profiles::MatchReason;
use crate::state::AppState;
use keyglow_protocol::{
    Capabilities, DeviceInfo as ProtocolDevice, DeviceList, DoctorCheck, DoctorReport,
    ProfileSummary, RecentChange, StateSnapshot, PROTOCOL_VERSION,
};
use std::sync::atomic::Ordering;

pub fn capabilities() -> Capabilities {
    Capabilities::current(env!("CARGO_PKG_VERSION"))
}

fn match_reason_str(reason: MatchReason) -> &'static str {
    match reason {
        MatchReason::Manual => "manual",
        MatchReason::AppRule => "app-rule",
        MatchReason::Default => "default",
        MatchReason::SafetyPaused => "safety-paused",
    }
}

/// Foreground exe as a file name only. The runtime tracks the
/// normalized full path for rule matching; the agent surface never
/// needs the directory part, so it does not get it.
fn exe_file_name(path: Option<String>) -> Option<String> {
    path.map(|p| p.rsplit(['\\', '/']).next().unwrap_or(&p).to_string())
}

pub fn status(state: &AppState) -> StateSnapshot {
    let (effective, manual_override, reason, safety_paused, current_exe, _rt_revision) =
        state.app_profile_status();
    let (persisted, _persist_error, persist_error_kind, config_revision) = state.persist_state();
    let (layout_id, selected_profile_id, auto_profile_enabled, profiles) = {
        let cfg = state.config.lock();
        let profiles = cfg
            .profiles
            .iter()
            .map(|p| ProfileSummary {
                id: p.id.clone(),
                name: p.name.clone(),
                layout: p.layout.clone(),
                builtin: p.builtin,
                effective: p.id == effective,
                disabled_key_count: p.disabled_keys.len(),
                remap_count: p.remappings.len(),
                macro_count: p.macros.len(),
                layer_count: p.layers.len(),
            })
            .collect();
        (
            cfg.selected_layout.clone(),
            cfg.selected_profile.clone(),
            cfg.auto_profile_enabled,
            profiles,
        )
    };
    let (device_count, devices_available) = {
        let devices = state.devices.lock();
        (devices.snapshot().len(), devices.available)
    };
    StateSnapshot {
        hook_active: state.is_hook_active(),
        hook_error: state.hook_error(),
        layout_id,
        effective_profile_id: effective,
        selected_profile_id,
        match_reason: match_reason_str(reason).to_string(),
        manual_override,
        safety_paused,
        foreground_exe: exe_file_name(current_exe),
        auto_profile_enabled,
        cat_lock: state.controller.is_cat_locked(),
        active_layer_id: state.controller.active_layer_id(),
        disabled_key_count: state.snapshot_disabled().len(),
        profiles,
        persisted,
        persist_error_kind,
        config_revision,
        safety_epoch: state.safety_epoch(),
        runtime_revision: state.runtime_revision.load(Ordering::SeqCst),
        device_count,
        devices_available,
    }
}

pub fn devices(state: &AppState) -> DeviceList {
    let (safety_epoch, runtime_revision) = state.event_stamp();
    let devices = state.devices.lock();
    DeviceList {
        available: devices.available,
        error: devices.error.clone(),
        // last_key / last_seen_ms are deliberately dropped here: input
        // attribution is keystroke-adjacent and stays inside the app.
        devices: devices
            .snapshot()
            .into_iter()
            .map(|d| ProtocolDevice {
                id: d.id,
                name: d.name,
                vendor_id: d.vendor_id,
                product_id: d.product_id,
                keys_total: d.keys_total,
                has_input: d.has_input,
            })
            .collect(),
        safety_epoch,
        runtime_revision,
    }
}

/// No-keylog diagnostics. `recent_changes` comes from the IPC event
/// hub (state-meta transitions only); everything else is read live.
pub fn doctor(state: &AppState, recent_changes: Vec<RecentChange>) -> DoctorReport {
    let snap = status(state);
    let device_list = devices(state);
    let devices_with_input = device_list.devices.iter().filter(|d| d.has_input).count();

    let mut checks = Vec::new();
    checks.push(if snap.hook_active {
        DoctorCheck {
            name: "keyboard hook".into(),
            status: "ok".into(),
            // Observed: the hook thread installed WH_KEYBOARD_LL and
            // has not reported an exit. Inferred limit: Windows can
            // silently remove a low-level hook; userspace cannot
            // detect that, so "active" is never claimed as proof
            // that every key is being seen.
            evidence: "observed".into(),
            detail: "hook thread alive and WH_KEYBOARD_LL installed; silent removal by Windows is not detectable from userspace".into(),
        }
    } else {
        DoctorCheck {
            name: "keyboard hook".into(),
            status: "error".into(),
            evidence: "observed".into(),
            detail: snap
                .hook_error
                .clone()
                .unwrap_or_else(|| "hook is not active".into()),
        }
    });
    checks.push(DoctorCheck {
        name: "effective profile".into(),
        status: if snap.safety_paused { "warn" } else { "ok" }.into(),
        evidence: "observed".into(),
        detail: if snap.safety_paused {
            format!(
                "{} is effective with automation safety-paused after an emergency unlock; resume in the app",
                snap.effective_profile_id
            )
        } else {
            format!(
                "{} is effective (selected {}, reason {})",
                snap.effective_profile_id, snap.selected_profile_id, snap.match_reason
            )
        },
    });
    checks.push(DoctorCheck {
        name: "settings persistence".into(),
        status: if snap.persisted { "ok" } else { "warn" }.into(),
        evidence: "observed".into(),
        detail: if snap.persisted {
            format!(
                "on-disk settings match memory (config revision {})",
                snap.config_revision
            )
        } else {
            format!(
                "last persist failed ({}); runtime state is still authoritative",
                snap.persist_error_kind.as_deref().unwrap_or("unknown")
            )
        },
    });
    checks.push(DoctorCheck {
        name: "device observer".into(),
        status: if device_list.available { "ok" } else { "warn" }.into(),
        evidence: "observed".into(),
        detail: if device_list.available {
            format!(
                "{} keyboards enumerated, {} with input since start",
                device_list.devices.len(),
                devices_with_input
            )
        } else {
            device_list
                .error
                .clone()
                .unwrap_or_else(|| "observer unavailable".into())
        },
    });
    checks.push(DoctorCheck {
        name: "emergency escape".into(),
        status: "ok".into(),
        // The chord itself is configuration; that a physical press
        // converges is proven by the safety worker design and the
        // epoch counter, not by anything doctor can press itself.
        evidence: "inferred".into(),
        detail: format!(
            "physical chord only; injected input never counts. Safety epoch {} so far",
            snap.safety_epoch
        ),
    });

    DoctorReport {
        server_version: env!("CARGO_PKG_VERSION").to_string(),
        protocol_version: PROTOCOL_VERSION,
        hook_active: snap.hook_active,
        hook_error: snap.hook_error.clone(),
        effective_profile_id: snap.effective_profile_id.clone(),
        selected_profile_id: snap.selected_profile_id.clone(),
        match_reason: snap.match_reason.clone(),
        safety_paused: snap.safety_paused,
        manual_override: snap.manual_override.clone(),
        foreground_exe: snap.foreground_exe.clone(),
        cat_lock: snap.cat_lock,
        active_layer_id: snap.active_layer_id.clone(),
        safety_epoch: snap.safety_epoch,
        runtime_revision: snap.runtime_revision,
        config_revision: snap.config_revision,
        persisted: snap.persisted,
        persist_error_kind: snap.persist_error_kind.clone(),
        devices_available: device_list.available,
        device_count: device_list.devices.len(),
        devices_with_input,
        recent_changes,
        checks,
    }
}

/// Published JSON Schemas, embedded so `schema.get` and the CLI agree
/// byte for byte with `docs/schema/`.
pub fn schema(name: &str) -> Option<serde_json::Value> {
    let text = match name {
        "settings" => include_str!("../../../docs/schema/settings.schema.json"),
        "protocol" => include_str!("../../../docs/schema/protocol.schema.json"),
        _ => return None,
    };
    serde_json::from_str(text).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::models::AppConfig;
    use std::collections::BTreeSet;

    fn schema_property_keys(
        schema: &serde_json::Value,
        defs_key: Option<&str>,
    ) -> BTreeSet<String> {
        let node = match defs_key {
            Some(key) => &schema["$defs"][key],
            None => schema,
        };
        node["properties"]
            .as_object()
            .expect("schema properties")
            .keys()
            .cloned()
            .collect()
    }

    fn json_keys(value: &serde_json::Value) -> BTreeSet<String> {
        value
            .as_object()
            .expect("json object")
            .keys()
            .cloned()
            .collect()
    }

    /// The published settings schema must not drift from the model:
    /// every serialized AppConfig/Profile field is documented, and
    /// the schema documents nothing the model does not emit at the
    /// top level. (Optional nested fields with serde defaults are
    /// checked by presence in the schema, not by emission.)
    #[test]
    fn settings_schema_matches_model_fields() {
        let schema = schema("settings").expect("settings schema parses");
        let config = serde_json::to_value(AppConfig::default()).unwrap();
        assert_eq!(
            json_keys(&config),
            schema_property_keys(&schema, None),
            "AppConfig fields and settings.schema.json top-level properties diverged"
        );
        assert_eq!(config["version"], serde_json::json!(2));
        assert_eq!(
            schema["properties"]["version"]["const"],
            serde_json::json!(2)
        );

        let profile = &config["profiles"][0];
        let documented = schema_property_keys(&schema, Some("profile"));
        for key in json_keys(profile) {
            assert!(
                documented.contains(&key),
                "profile field {key} missing from settings schema"
            );
        }
        // Nested definitions exist for every collection the model has.
        for def in [
            "emergencyShortcut",
            "remapRule",
            "macro",
            "macroStep",
            "layer",
            "profile",
            "appRule",
            "importedLayout",
            "importedKey",
        ] {
            assert!(
                schema["$defs"].get(def).is_some(),
                "settings schema missing $defs/{def}"
            );
        }
    }

    #[test]
    fn protocol_schema_methods_match_protocol_crate() {
        let schema = schema("protocol").expect("protocol schema parses");
        let methods: BTreeSet<String> = schema["$defs"]["request"]["properties"]["method"]["enum"]
            .as_array()
            .expect("method enum")
            .iter()
            .filter_map(|m| m.as_str().map(str::to_string))
            .collect();
        let table: BTreeSet<String> = keyglow_protocol::METHODS
            .iter()
            .map(|m| m.to_string())
            .collect();
        assert_eq!(methods, table);

        // Stage 2: plan operation vocabulary and error codes are
        // pinned the same way.
        let operations: BTreeSet<String> = schema["$defs"]["planOperation"]["oneOf"]
            .as_array()
            .expect("planOperation oneOf")
            .iter()
            .filter_map(|op| {
                op["properties"]["op"]["const"]
                    .as_str()
                    .map(str::to_string)
            })
            .collect();
        let operation_table: BTreeSet<String> = keyglow_protocol::OPERATIONS
            .iter()
            .map(|o| o.to_string())
            .collect();
        assert_eq!(operations, operation_table);

        let codes: BTreeSet<String> =
            schema["$defs"]["structuredError"]["properties"]["code"]["enum"]
                .as_array()
                .expect("error code enum")
                .iter()
                .filter_map(|c| c.as_str().map(str::to_string))
                .collect();
        let code_table: BTreeSet<String> = [
            keyglow_protocol::ErrorCode::InvalidRequest,
            keyglow_protocol::ErrorCode::UnknownMethod,
            keyglow_protocol::ErrorCode::Forbidden,
            keyglow_protocol::ErrorCode::VersionMismatch,
            keyglow_protocol::ErrorCode::AppNotRunning,
            keyglow_protocol::ErrorCode::Conflict,
            keyglow_protocol::ErrorCode::UnknownOperation,
            keyglow_protocol::ErrorCode::ValidationFailed,
            keyglow_protocol::ErrorCode::NotFound,
            keyglow_protocol::ErrorCode::Internal,
        ]
        .iter()
        .map(|c| c.as_str().to_string())
        .collect();
        assert_eq!(codes, code_table);
    }

    #[test]
    fn exe_file_name_strips_directories() {
        assert_eq!(
            exe_file_name(Some(r"C:\Games\game.exe".into())).as_deref(),
            Some("game.exe")
        );
        assert_eq!(
            exe_file_name(Some("game.exe".into())).as_deref(),
            Some("game.exe")
        );
        assert_eq!(exe_file_name(None), None);
    }
}
