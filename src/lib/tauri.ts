import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  AgentError,
  AppProfileStatus,
  ChangeReceipt,
  AppRule,
  AppSnapshot,
  AutoSwitchedPayload,
  CatLockPayload,
  DeviceInfo,
  DeviceInputPayload,
  DeviceSnapshot,
  DeviceStatusPayload,
  EmergencyPayload,
  EmergencyShortcutConfig,
  HookStatusPayload,
  KeyboardLayout,
  LayerDef,
  MacroDef,
  PlanOperation,
  PlanPreview,
  PressedSnapshot,
  Profile,
  QmkImportPreview,
  RemapRule,
  StateChangedPayload,
} from "../types/keyboard";

export function getAppState() {
  return invoke<AppSnapshot>("get_app_state");
}

/** Observed keyboards (S7). Read-only; the list is never persisted. */
export function getDevices() {
  return invoke<DeviceSnapshot>("get_devices");
}

export function getPressedSnapshot() {
  return invoke<PressedSnapshot>("get_pressed_snapshot");
}

export function setKeyEnabled(code: string, enabled: boolean) {
  // P3: the response carries the native ordering stamp (keys + stamp),
  // applied through the same gate as events/snapshots.
  return invoke<StateChangedPayload>("set_key_enabled", { code, enabled });
}

export function enableAllKeys() {
  return invoke<StateChangedPayload>("enable_all_keys");
}

export function setCatLock(locked: boolean) {
  return invoke<CatLockPayload>("set_cat_lock", { locked });
}

export function setEmergencyShortcut(shortcut: EmergencyShortcutConfig) {
  return invoke<AppSnapshot>("set_emergency_shortcut", { shortcut });
}

export function selectLayout(id: string) {
  return invoke<void>("select_layout", { id });
}

// S6: layout import. The backend validates again and persists; the
// returned layout is the stored one.
export function importLayout(json: string) {
  return invoke<KeyboardLayout>("import_layout", { json });
}

export function deleteCustomLayout(id: string) {
  return invoke<void>("delete_custom_layout", { id });
}

export function listCustomLayouts() {
  return invoke<KeyboardLayout[]>("list_custom_layouts");
}

export function selectProfile(id: string) {
  return invoke<Profile>("select_profile", { id });
}

export function createProfile(name: string) {
  return invoke<Profile>("create_profile", { name });
}

export function duplicateProfile(id: string) {
  return invoke<Profile>("duplicate_profile", { id });
}

export function renameProfile(id: string, name: string) {
  return invoke<Profile>("rename_profile", { id, name });
}

export function deleteProfile(id: string) {
  return invoke<void>("delete_profile", { id });
}

export function resetProfile(id: string) {
  return invoke<Profile>("reset_profile", { id });
}

// S5: app-profile rules and automation control.
export function getAppRules() {
  return invoke<AppRule[]>("get_app_rules");
}

export function getAppProfileStatus() {
  return invoke<AppProfileStatus>("get_app_profile_status");
}

export function saveAppRule(rule: AppRule) {
  return invoke<AppRule>("save_app_rule", { rule });
}

// S8: remap rules (1:1, per profile). The backend validates and persists.
// S9 fix: the backend command takes (profile_id, from, to) — the earlier
// client sent { rule } and the invoke always failed on a real backend.
export function saveRemapRule(profileId: string, rule: RemapRule) {
  return invoke<RemapRule>("save_remap_rule", {
    profile_id: profileId,
    from: rule.from,
    to: rule.to,
  });
}

export function deleteRemapRule(profileId: string, from: string) {
  return invoke<void>("delete_remap_rule", { profile_id: profileId, from });
}

// S9: macros (per profile). The backend validates (balanced steps, one
// key one role) and persists; a running macro is cancelled on save.
export function saveMacro(profileId: string, macroDef: MacroDef) {
  return invoke<MacroDef>("save_macro", {
    profile_id: profileId,
    macro_def: macroDef,
  });
}

export function deleteMacro(profileId: string, macroId: string) {
  return invoke<void>("delete_macro", { profile_id: profileId, macro_id: macroId });
}

// S9: layers (per profile). The backend validates and persists; an
// active layer is deactivated before the new definitions install.
export function saveLayer(profileId: string, layer: LayerDef) {
  return invoke<LayerDef>("save_layer", { profile_id: profileId, layer });
}

export function deleteLayer(profileId: string, layerId: string) {
  return invoke<void>("delete_layer", { profile_id: profileId, layer_id: layerId });
}

// S9: QMK / VIA keymap import and export. `keyOrder` is the layout's
// position order (row-major, (y, x) sorted) from the layout registry;
// the backend never has to know a layout's geometry. Import replaces
// the profile's base keymap and layers; macros are untouched.
export function validateQmkKeymap(
  profileId: string,
  json: string,
  layoutId: string,
  keyOrder: string[],
) {
  return invoke<QmkImportPreview>("validate_qmk_keymap", {
    profile_id: profileId,
    json,
    layout_id: layoutId,
    key_order: keyOrder,
  });
}

export function importQmkKeymap(
  profileId: string,
  json: string,
  layoutId: string,
  keyOrder: string[],
) {
  return invoke<StateChangedPayload>("import_qmk_keymap", {
    profile_id: profileId,
    json,
    layout_id: layoutId,
    key_order: keyOrder,
  });
}

export function validateViaKeymap(
  profileId: string,
  json: string,
  layoutId: string,
  keyOrder: string[],
) {
  return invoke<QmkImportPreview>("validate_via_keymap", {
    profile_id: profileId,
    json,
    layout_id: layoutId,
    key_order: keyOrder,
  });
}

export function importViaKeymap(
  profileId: string,
  json: string,
  layoutId: string,
  keyOrder: string[],
) {
  return invoke<StateChangedPayload>("import_via_keymap", {
    profile_id: profileId,
    json,
    layout_id: layoutId,
    key_order: keyOrder,
  });
}

export function exportQmkKeymap(
  profileId: string,
  layoutId: string,
  keyOrder: string[],
  keyboard?: string,
  keymap?: string,
) {
  return invoke<string>("export_qmk_keymap", {
    profile_id: profileId,
    layout_id: layoutId,
    key_order: keyOrder,
    keyboard: keyboard ?? null,
    keymap: keymap ?? null,
  });
}

export function exportViaKeymap(profileId: string, layoutId: string, keyOrder: string[]) {
  return invoke<string>("export_via_keymap", {
    profile_id: profileId,
    layout_id: layoutId,
    key_order: keyOrder,
  });
}

export function deleteAppRule(id: string) {
  return invoke<void>("delete_app_rule", { id });
}

export function setAutoProfileEnabled(enabled: boolean) {
  return invoke<boolean>("set_auto_profile_enabled", { enabled });
}

export function resumeAutoProfile() {
  return invoke<AppProfileStatus>("resume_auto_profile");
}

export function retryPersist() {
  return invoke<void>("retry_persist", {});
}

export function setOnboarded(onboarded: boolean) {
  return invoke<void>("set_onboarded", { onboarded });
}

export function setStartWithWindows(enabled: boolean) {
  return invoke<boolean>("set_start_with_windows", { enabled });
}

export function setLocale(locale: string) {
  return invoke<string>("set_locale", { locale });
}

export function setTheme(theme: string) {
  return invoke<string>("set_theme", { theme });
}

export function setThemeSound(enabled: boolean, themeId: string, volume: number) {
  return invoke<{ enabled: boolean; themeId: string; volume: number }>(
    "set_theme_sound",
    { enabled, themeId, volume },
  );
}

export function previewThemeSound(themeId: string, volume: number) {
  return invoke<void>("preview_theme_sound", { themeId, volume });
}

function payloadCode(payload: unknown): string | null {
  if (typeof payload === "string" && payload.length > 0) {
    return payload;
  }
  if (payload && typeof payload === "object" && "code" in payload) {
    const code = (payload as { code: unknown }).code;
    if (typeof code === "string" && code.length > 0) {
      return code;
    }
  }
  return null;
}

/** Extract {code, seq} from a key event payload (P3). Legacy bare-string
 * payloads yield an undefined seq, which the store treats as unordered. */
function payloadPress(payload: unknown): { code: string; seq?: number } | null {
  const code = payloadCode(payload);
  if (!code) return null;
  if (payload && typeof payload === "object" && "seq" in payload) {
    const seq = (payload as { seq: unknown }).seq;
    if (typeof seq === "number" && Number.isFinite(seq)) {
      return { code, seq };
    }
  }
  return { code };
}

function payloadStateChanged(payload: unknown): StateChangedPayload | null {
  if (payload && typeof payload === "object" && "keys" in payload) {
    const p = payload as Partial<StateChangedPayload>;
    if (
      Array.isArray(p.keys) &&
      typeof p.safetyEpoch === "number" &&
      typeof p.runtimeRevision === "number"
    ) {
      return { keys: p.keys, safetyEpoch: p.safetyEpoch, runtimeRevision: p.runtimeRevision };
    }
  }
  return null;
}

function payloadCatLock(payload: unknown): CatLockPayload | null {
  if (payload && typeof payload === "object" && "locked" in payload) {
    const p = payload as Partial<CatLockPayload>;
    if (
      typeof p.locked === "boolean" &&
      typeof p.safetyEpoch === "number" &&
      typeof p.runtimeRevision === "number"
    ) {
      return { locked: p.locked, safetyEpoch: p.safetyEpoch, runtimeRevision: p.runtimeRevision };
    }
  }
  return null;
}

function payloadEmergency(payload: unknown): EmergencyPayload | null {
  if (payload && typeof payload === "object" && "epoch" in payload) {
    const p = payload as Partial<EmergencyPayload>;
    if (typeof p.epoch === "number" && typeof p.runtimeRevision === "number") {
      return { epoch: p.epoch, runtimeRevision: p.runtimeRevision };
    }
  }
  return null;
}

export function onKeyDown(handler: (code: string, seq?: number) => void): Promise<UnlistenFn> {
  return listen<unknown>("keyboard:key-down", (event) => {
    const press = payloadPress(event.payload);
    if (press) handler(press.code, press.seq);
  });
}

export function onKeyUp(handler: (code: string, seq?: number) => void): Promise<UnlistenFn> {
  return listen<unknown>("keyboard:key-up", (event) => {
    const press = payloadPress(event.payload);
    if (press) handler(press.code, press.seq);
  });
}

export function onStateChanged(
  handler: (payload: StateChangedPayload) => void,
): Promise<UnlistenFn> {
  return listen<unknown>("keyboard:state-changed", (event) => {
    const payload = payloadStateChanged(event.payload);
    if (payload) handler(payload);
  });
}

export function onEmergencyUnlock(handler: (payload: EmergencyPayload) => void): Promise<UnlistenFn> {
  return listen<unknown>("keyboard:emergency-unlock", (event) => {
    const payload = payloadEmergency(event.payload);
    // The event always carries the converged epoch; a missing payload
    // means a protocol mismatch, which must not silently unlock.
    if (payload) handler(payload);
  });
}

export function onProfileChanged(handler: () => void): Promise<UnlistenFn> {
  return listen("profile:changed", () => handler());
}

export function onCatLock(handler: (payload: CatLockPayload) => void): Promise<UnlistenFn> {
  return listen<unknown>("keyboard:cat-lock", (event) => {
    const payload = payloadCatLock(event.payload);
    if (payload) handler(payload);
  });
}

function payloadHookStatus(payload: unknown): HookStatusPayload | null {
  if (payload && typeof payload === "object" && "hookActive" in payload) {
    const p = payload as Partial<HookStatusPayload>;
    if (
      typeof p.hookActive === "boolean" &&
      (typeof p.hookError === "string" || p.hookError === null)
    ) {
      return { hookActive: p.hookActive, hookError: p.hookError ?? null };
    }
  }
  return null;
}

function payloadAutoSwitched(payload: unknown): AutoSwitchedPayload | null {
  if (payload && typeof payload === "object" && "profileId" in payload) {
    const p = payload as Partial<AutoSwitchedPayload>;
    if (
      typeof p.profileId === "string" &&
      (p.matchReason === "manual" ||
        p.matchReason === "app-rule" ||
        p.matchReason === "default" ||
        p.matchReason === "safety-paused") &&
      (typeof p.activeExe === "string" || p.activeExe === null) &&
      typeof p.safetyEpoch === "number" &&
      typeof p.runtimeRevision === "number"
    ) {
      return {
        profileId: p.profileId,
        matchReason: p.matchReason,
        activeExe: p.activeExe ?? null,
        safetyEpoch: p.safetyEpoch,
        runtimeRevision: p.runtimeRevision,
      };
    }
  }
  return null;
}

export function onHookStatusChanged(
  handler: (payload: HookStatusPayload) => void,
): Promise<UnlistenFn> {
  return listen<unknown>("hook:status-changed", (event) => {
    const payload = payloadHookStatus(event.payload);
    // The backend only emits this when the hook thread died on its own;
    // a missing payload means a protocol mismatch and is dropped.
    if (payload) handler(payload);
  });
}

export function onAutoSwitched(
  handler: (payload: AutoSwitchedPayload) => void,
): Promise<UnlistenFn> {
  return listen<unknown>("profile:auto-switched", (event) => {
    const payload = payloadAutoSwitched(event.payload);
    // The backend only emits this when the observer switched the
    // effective profile; a malformed payload is dropped.
    if (payload) handler(payload);
  });
}

function payloadDevice(payload: unknown): DeviceInfo | null {
  if (payload && typeof payload === "object" && "id" in payload) {
    const p = payload as Partial<DeviceInfo>;
    if (
      typeof p.id === "string" &&
      typeof p.name === "string" &&
      (typeof p.vendorId === "number" || p.vendorId === null) &&
      (typeof p.productId === "number" || p.productId === null) &&
      (typeof p.keysTotal === "number" || p.keysTotal === null) &&
      typeof p.hasInput === "boolean" &&
      (typeof p.lastKey === "string" || p.lastKey === null) &&
      (typeof p.lastSeenMs === "number" || p.lastSeenMs === null)
    ) {
      return {
        id: p.id,
        name: p.name,
        vendorId: p.vendorId ?? null,
        productId: p.productId ?? null,
        keysTotal: p.keysTotal ?? null,
        hasInput: p.hasInput,
        lastKey: p.lastKey ?? null,
        lastSeenMs: p.lastSeenMs ?? null,
      };
    }
  }
  return null;
}

function payloadDeviceSnapshot(payload: unknown): DeviceSnapshot | null {
  if (payload && typeof payload === "object" && "devices" in payload) {
    const p = payload as Partial<DeviceSnapshot>;
    if (
      Array.isArray(p.devices) &&
      typeof p.available === "boolean" &&
      (typeof p.error === "string" || p.error === null) &&
      typeof p.safetyEpoch === "number" &&
      typeof p.runtimeRevision === "number"
    ) {
      const devices: DeviceInfo[] = [];
      for (const item of p.devices) {
        const device = payloadDevice(item);
        if (!device) return null;
        devices.push(device);
      }
      return {
        devices,
        available: p.available,
        error: p.error ?? null,
        safetyEpoch: p.safetyEpoch,
        runtimeRevision: p.runtimeRevision,
      };
    }
  }
  return null;
}

function payloadDeviceInput(payload: unknown): DeviceInputPayload | null {
  if (payload && typeof payload === "object" && "deviceId" in payload) {
    const p = payload as Partial<DeviceInputPayload>;
    if (
      typeof p.deviceId === "string" &&
      typeof p.key === "string" &&
      typeof p.lastSeenMs === "number" &&
      typeof p.safetyEpoch === "number" &&
      typeof p.runtimeRevision === "number"
    ) {
      return {
        deviceId: p.deviceId,
        key: p.key,
        lastSeenMs: p.lastSeenMs,
        safetyEpoch: p.safetyEpoch,
        runtimeRevision: p.runtimeRevision,
      };
    }
  }
  return null;
}

function payloadDeviceStatus(payload: unknown): DeviceStatusPayload | null {
  if (payload && typeof payload === "object" && "available" in payload) {
    const p = payload as Partial<DeviceStatusPayload>;
    if (
      typeof p.available === "boolean" &&
      (typeof p.error === "string" || p.error === null)
    ) {
      return { available: p.available, error: p.error ?? null };
    }
  }
  return null;
}

export function onDevicesChanged(
  handler: (payload: DeviceSnapshot) => void,
): Promise<UnlistenFn> {
  return listen<unknown>("device:list-changed", (event) => {
    const payload = payloadDeviceSnapshot(event.payload);
    if (payload) handler(payload);
  });
}

export function onDeviceInput(
  handler: (payload: DeviceInputPayload) => void,
): Promise<UnlistenFn> {
  return listen<unknown>("device:input", (event) => {
    const payload = payloadDeviceInput(event.payload);
    if (payload) handler(payload);
  });
}

export function onDeviceStatusChanged(
  handler: (payload: DeviceStatusPayload) => void,
): Promise<UnlistenFn> {
  return listen<unknown>("device:status-changed", (event) => {
    const payload = payloadDeviceStatus(event.payload);
    // The backend only emits this when the observer died or could not
    // start; a malformed payload is dropped.
    if (payload) handler(payload);
  });
}

// Ctrl+K agent bar: the stage-2 write service over Tauri commands.
// Same validation, invariants, and receipts as the named pipe.
export function agentPlanPreview(operations: PlanOperation[]) {
  return invoke<PlanPreview>("agent_plan_preview", { operations });
}

export function agentPlanApply(
  planId: string,
  expectedRevision: number,
  requestId: string,
) {
  return invoke<ChangeReceipt>("agent_plan_apply", {
    plan_id: planId,
    expected_revision: expectedRevision,
    request_id: requestId,
  });
}

export function agentChangeUndo(changeId: string, requestId: string) {
  return invoke<ChangeReceipt>("agent_change_undo", {
    change_id: changeId,
    request_id: requestId,
  });
}

/** Agent commands reject with the structured {code, message} JSON;
 * anything else is normalized so the UI always has a code to show. */
export function parseAgentError(err: unknown): AgentError {
  if (err && typeof err === "object" && "code" in err && "message" in err) {
    const e = err as { code: unknown; message: unknown };
    if (typeof e.code === "string" && typeof e.message === "string") {
      return { code: e.code, message: e.message };
    }
  }
  return { code: "internal", message: String(err) };
}
