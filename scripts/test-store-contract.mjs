// P3 contract tests: the REAL src/stores/appStore.ts and src/lib/tauri.ts
// run against a programmable fake IPC layer (scripts/test-mocks/).
//
// These are not replicas of a counter function: they drive the actual store
// actions, the actual IPC payload parsing, and the actual ordering gates,
// with native timing simulated (deferred promises, late/duplicate events).
//
// Run: node scripts/test-store-contract.mjs   (.ts is transpiled by scripts/test-mocks/loader.mjs)
// CI: wired into `npm test`.
import { register } from "node:module";
import { readFileSync } from "node:fs";

register("./test-mocks/loader.mjs", import.meta.url);

// Minimal browser globals the store touches at import/call time.
globalThis.window = globalThis;
globalThis.document = { documentElement: { lang: "", dataset: {} } };
const lsStore = new Map();
globalThis.localStorage = {
  getItem: (k) => (lsStore.has(k) ? lsStore.get(k) : null),
  setItem: (k, v) => lsStore.set(k, String(v)),
  removeItem: (k) => lsStore.delete(k),
};

const core = await import("./test-mocks/mock-tauri-core.mjs");
const events = await import("./test-mocks/mock-tauri-event.mjs");
const { __mockInvoke, __resetInvoke } = core;
const { __fire, __resetEvents } = events;

let caseNo = 0;
/** Fresh store module instance per test (module-level ordering state). */
async function freshStore() {
  caseNo += 1;
  const mod = await import(`../src/stores/appStore.ts?case=${caseNo}`);
  return mod.useAppStore;
}

function deferred() {
  let resolve, reject;
  const promise = new Promise((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

/** Full AppSnapshot-shaped object with the P3 ordering fields. */
const snap = (over = {}) => ({
  hookActive: true,
  hookError: null,
  layoutId: "tkl-ansi",
  profileId: "default",
  profiles: [],
  customLayouts: [],
  disabledKeys: [],
  onboarded: true,
  startWithWindows: false,
  deviceName: "Generic Keyboard",
  emergencyShortcut: "Ctrl+Shift+F12",
  catLock: false,
  locale: "en",
  theme: "dark",
  persisted: true,
  persistError: null,
  persistErrorKind: null,
  configRevision: 1,
  safetyEpoch: 0,
  safetyReconciled: 0,
  runtimeRevision: 1,
  matchReason: "default",
  autoProfilePaused: false,
  manualOverride: null,
  activeExe: null,
  appRules: [],
  autoProfileEnabled: true,
  ...over,
});

let passed = 0;
function check(name, cond) {
  if (!cond) {
    console.error(`FAIL: ${name}`);
    process.exitCode = 1;
  } else {
    passed += 1;
    console.log(`ok: ${name}`);
  }
}
const eq = (a, b) => JSON.stringify(a) === JSON.stringify(b);

// ---------------------------------------------------------------- T1
// A hydrate requested BEFORE an emergency must not overwrite the safe
// state when its response lands AFTER the emergency.
{
  const useAppStore = await freshStore();
  __resetInvoke();
  const d = deferred();
  __mockInvoke("get_app_state", () => d.promise);
  const hp = useAppStore.getState().hydrate(); // requested pre-emergency
  useAppStore.getState().showEmergency({ epoch: 6, runtimeRevision: 101 });
  d.resolve(snap({ safetyEpoch: 5, safetyReconciled: 5, runtimeRevision: 100, disabledKeys: ["KeyA"] }));
  await hp;
  const s = useAppStore.getState();
  check("T1 late hydrate after emergency does not restore disabled keys", eq(s.disabledKeys, []));
  check("T1 late hydrate does not clear the emergency floor", s.profileId === "default");
}

// ---------------------------------------------------------------- T2
// A state-changed event from an older revision (e.g. the previous profile)
// arriving after a newer one is dropped; a newer one applies.
{
  const useAppStore = await freshStore();
  const st = useAppStore.getState();
  st.applyNativeEvent({ disabledKeys: ["KeyA"] }, 5, 100);
  check("T2 newer event applies", eq(useAppStore.getState().disabledKeys, ["KeyA"]));
  st.applyNativeEvent({ disabledKeys: ["KeyB"] }, 5, 90); // stale
  check("T2 stale event (older rev) dropped", eq(useAppStore.getState().disabledKeys, ["KeyA"]));
  st.applyNativeEvent({ disabledKeys: [] }, 5, 101);
  check("T2 newest event applies", eq(useAppStore.getState().disabledKeys, []));
}

// ---------------------------------------------------------------- T3
// Rapid toggle invalidated by an emergency: the late command response must
// not undo the unlock, and no recovery fetch may resurrect it.
{
  const useAppStore = await freshStore();
  __resetInvoke();
  let getStateCalls = 0;
  const d = deferred();
  __mockInvoke("set_key_enabled", () => d.promise);
  __mockInvoke("get_app_state", () => {
    getStateCalls += 1;
    return Promise.resolve(snap());
  });
  const p = useAppStore.getState().toggleKey("KeyA"); // optimistic: [KeyA]
  check("T3 optimistic update applied", eq(useAppStore.getState().disabledKeys, ["KeyA"]));
  useAppStore.getState().showEmergency({ epoch: 6, runtimeRevision: 101 });
  d.resolve({ keys: ["KeyA"], safetyEpoch: 5, runtimeRevision: 100 });
  await p;
  check("T3 stale toggle response does not undo the unlock", eq(useAppStore.getState().disabledKeys, []));
  check("T3 no recovery fetch after invalidated command", getStateCalls === 0);
}

// ---------------------------------------------------------------- T4
// A failed command rolls back its optimistic update; the stale recovery
// snapshot must not overwrite newer state, but the error is still shown.
{
  const useAppStore = await freshStore();
  __resetInvoke();
  const st = useAppStore.getState();
  st.applyNativeEvent({ disabledKeys: ["KeyB"] }, 5, 103); // newer truth
  __mockInvoke("set_key_enabled", () => Promise.reject(new Error("boom")));
  __mockInvoke("get_app_state", () =>
    Promise.resolve(snap({ safetyEpoch: 5, runtimeRevision: 100, disabledKeys: ["KeyA"] })),
  );
  await useAppStore.getState().toggleKey("KeyC");
  const s = useAppStore.getState();
  check("T4 optimistic update rolled back on failure", eq(s.disabledKeys, ["KeyB"]));
  check("T4 stale recovery snapshot did not overwrite newer state", eq(s.disabledKeys, ["KeyB"]));
  check("T4 error still surfaced", typeof s.error === "string" && s.error.includes("boom"));
}

// ---------------------------------------------------------------- T5
// A command response stamped older than the displayed state is dropped
// (e.g. a newer profile switch already applied).
{
  const useAppStore = await freshStore();
  __resetInvoke();
  const st = useAppStore.getState();
  st.applyNativeEvent({ disabledKeys: ["KeyA"] }, 5, 102);
  __mockInvoke("set_key_enabled", () =>
    Promise.resolve({ keys: [], safetyEpoch: 5, runtimeRevision: 100 }),
  );
  await useAppStore.getState().toggleKey("KeyB");
  check(
    "T5 stale command response dropped; optimistic state stands",
    eq(useAppStore.getState().disabledKeys, ["KeyA", "KeyB"]),
  );
}

// ---------------------------------------------------------------- T6
// Pressed-snapshot order inversion: a snapshot taken BEFORE a processed
// key-down must not drop that key; a newer snapshot governs.
{
  const useAppStore = await freshStore();
  __resetInvoke();
  const st = useAppStore.getState();
  st.notePress("KeyB", true, 105);
  check("T6 key-down tracked", useAppStore.getState().pressedKeys.includes("KeyB"));
  __mockInvoke("get_pressed_snapshot", () => Promise.resolve({ pressed: ["KeyA"], sequence: 100 }));
  await st.resyncPressed();
  const afterOld = useAppStore.getState().pressedKeys;
  check(
    "T6 older snapshot does not drop the newer key-down",
    afterOld.includes("KeyA") && afterOld.includes("KeyB"),
  );
  __mockInvoke("get_pressed_snapshot", () => Promise.resolve({ pressed: ["KeyA"], sequence: 110 }));
  await useAppStore.getState().resyncPressed();
  check(
    "T6 newer snapshot drops the released key",
    eq(useAppStore.getState().pressedKeys, ["KeyA"]),
  );
  // Stale / duplicate key events are ignored.
  const s2 = useAppStore.getState();
  s2.notePress("KeyC", true, 120);
  s2.notePress("KeyC", false, 125);
  s2.notePress("KeyC", true, 122); // stale: older than the key-up
  check("T6 stale key-down ignored", !useAppStore.getState().pressedKeys.includes("KeyC"));
}

// ---------------------------------------------------------------- T7
// Epoch dominates revision: an older epoch never wins, even with a huge rev.
{
  const useAppStore = await freshStore();
  const st = useAppStore.getState();
  st.showEmergency({ epoch: 6, runtimeRevision: 101 });
  st.applyNativeEvent({ disabledKeys: ["KeyX"] }, 5, 9999);
  check("T7 older epoch dropped despite higher rev", eq(useAppStore.getState().disabledKeys, []));
  st.applyNativeEvent({ disabledKeys: ["KeyY"] }, 6, 101); // same stamp: applies
  check("T7 same stamp applies", eq(useAppStore.getState().disabledKeys, ["KeyY"]));
}

// ---------------------------------------------------------------- T8
// IPC payload parsing in the real tauri.ts: sequenced key events, legacy
// bare-string payloads, and strict validation of stamped payloads. A
// malformed emergency payload must never trigger the unlock path.
{
  const tauri = await import(`../src/lib/tauri.ts?case=payload`);
  __resetEvents();
  let got = "unset";
  await tauri.onKeyDown((code, seq) => {
    got = [code, seq];
  });
  __fire("keyboard:key-down", { code: "KeyA", seq: 42 });
  check("T8 key-down carries seq", eq(got, ["KeyA", 42]));
  __fire("keyboard:key-down", "KeyB"); // legacy native without seq
  check("T8 legacy string payload still works", eq(got, ["KeyB", undefined]));
  got = "unset";
  __fire("keyboard:key-down", { nope: 1 });
  check("T8 malformed key payload ignored", got === "unset");

  let sc = "unset";
  await tauri.onStateChanged((p) => {
    sc = p;
  });
  __fire("keyboard:state-changed", { keys: ["KeyA"], safetyEpoch: 5, runtimeRevision: 100 });
  check("T8 state-changed parsed", eq(sc, { keys: ["KeyA"], safetyEpoch: 5, runtimeRevision: 100 }));
  sc = "unset";
  __fire("keyboard:state-changed", { keys: ["KeyA"] }); // missing stamp
  check("T8 unstamped state-changed ignored", sc === "unset");
  __fire("keyboard:state-changed", ["KeyA"]); // legacy shape
  check("T8 legacy array state-changed ignored", sc === "unset");

  let em = "unset";
  await tauri.onEmergencyUnlock((p) => {
    em = p;
  });
  __fire("keyboard:emergency-unlock", { epoch: 7, runtimeRevision: 200 });
  check("T8 emergency payload parsed", eq(em, { epoch: 7, runtimeRevision: 200 }));
  em = "unset";
  __fire("keyboard:emergency-unlock", {});
  check("T8 malformed emergency payload never unlocks", em === "unset");

  let cl = "unset";
  await tauri.onCatLock((p) => {
    cl = p;
  });
  __fire("keyboard:cat-lock", { locked: true, safetyEpoch: 5, runtimeRevision: 100 });
  check("T8 cat-lock parsed", eq(cl, { locked: true, safetyEpoch: 5, runtimeRevision: 100 }));
  cl = "unset";
  __fire("keyboard:cat-lock", true); // legacy boolean
  check("T8 legacy boolean cat-lock ignored", cl === "unset");

  let as = "unset";
  await tauri.onAutoSwitched((p) => {
    as = p;
  });
  __fire("profile:auto-switched", {
    profileId: "gaming",
    matchReason: "app-rule",
    activeExe: "c:\\games\\game.exe",
    safetyEpoch: 5,
    runtimeRevision: 100,
  });
  check(
    "T8 auto-switched parsed",
    eq(as, {
      profileId: "gaming",
      matchReason: "app-rule",
      activeExe: "c:\\games\\game.exe",
      safetyEpoch: 5,
      runtimeRevision: 100,
    }),
  );
  as = "unset";
  __fire("profile:auto-switched", { profileId: "gaming", matchReason: "bogus" });
  check("T8 malformed auto-switched ignored", as === "unset");
  __fire("profile:auto-switched", { profileId: "gaming" }); // missing stamp
  check("T8 unstamped auto-switched ignored", as === "unset");
}

// ---------------------------------------------------------------- T9
// S5: the snapshot carries the app-profile status, and the auto-switch
// event applies through the same P3 ordering gate as every other native
// event — a late switch can never overwrite newer (manual or
// post-emergency) state.
{
  const useAppStore = await freshStore();
  __resetInvoke();
  const rule = {
    id: "r1",
    executablePath: "C:\\Games\\game.exe",
    profileId: "gaming",
    enabled: true,
    priority: 0,
  };
  __mockInvoke("get_app_state", () =>
    snap({
      profileId: "gaming",
      matchReason: "app-rule",
      autoProfilePaused: false,
      manualOverride: null,
      activeExe: "c:\\games\\game.exe",
      appRules: [rule],
      autoProfileEnabled: true,
      runtimeRevision: 10,
    }),
  );
  await useAppStore.getState().hydrate();
  const s = useAppStore.getState();
  check("T9 snapshot carries match reason", s.matchReason === "app-rule");
  check("T9 snapshot carries active exe", s.activeExe === "c:\\games\\game.exe");
  check("T9 snapshot carries rules", eq(s.appRules, [rule]));
  check("T9 snapshot carries auto enabled", s.autoProfileEnabled === true);
  check("T9 snapshot effective profile", s.profileId === "gaming");
}

// T9b/c: auto-switch event gating.
{
  const useAppStore = await freshStore();
  const st = useAppStore.getState();
  st.applyAutoSwitched({
    profileId: "gaming",
    matchReason: "app-rule",
    activeExe: "c:\\games\\game.exe",
    safetyEpoch: 0,
    runtimeRevision: 5,
  });
  check("T9 fresh auto-switch applies", useAppStore.getState().profileId === "gaming");
  check("T9 auto-switch reason applies", useAppStore.getState().matchReason === "app-rule");
  check("T9 auto-switch exe applies", useAppStore.getState().activeExe === "c:\\games\\game.exe");
  // A stale switch (older stamp) is dropped.
  st.applyAutoSwitched({
    profileId: "coding",
    matchReason: "app-rule",
    activeExe: "c:\\windows\\notepad.exe",
    safetyEpoch: 0,
    runtimeRevision: 3,
  });
  check("T9 stale auto-switch dropped", useAppStore.getState().profileId === "gaming");
  // An emergency floors the stamp: anything older is dropped.
  st.showEmergency({ epoch: 6, runtimeRevision: 101 });
  st.applyAutoSwitched({
    profileId: "gaming",
    matchReason: "app-rule",
    activeExe: "c:\\games\\game.exe",
    safetyEpoch: 0,
    runtimeRevision: 200,
  });
  check("T9 auto-switch after emergency dropped", useAppStore.getState().profileId === "default");
}

// T9d: rule CRUD store actions drive the real invoke layer and refresh.
{
  const useAppStore = await freshStore();
  __resetInvoke();
  const rule = {
    id: "r1",
    executablePath: "C:\\Games\\game.exe",
    profileId: "gaming",
    enabled: true,
    priority: 0,
  };
  let saved = null;
  __mockInvoke("save_app_rule", (args) => {
    saved = args.rule;
    return { ...args.rule, id: "r1" };
  });
  __mockInvoke("get_app_state", () => snap({ appRules: [rule], runtimeRevision: 7 }));
  await useAppStore.getState().saveAppRule(rule);
  check("T9 save rule invokes backend", eq(saved, rule));
  check("T9 save rule refreshes snapshot", eq(useAppStore.getState().appRules, [rule]));
  __mockInvoke("get_app_state", () => snap({ appRules: [], runtimeRevision: 8 }));
  __mockInvoke("delete_app_rule", () => undefined);
  await useAppStore.getState().removeAppRule("r1");
  check("T9 delete rule refreshes snapshot", eq(useAppStore.getState().appRules, []));
}

// ---------------------------------------------------------------- T10
// S6: import preview. The preview is pure local state: beginning it
// changes nothing about the selected layout, and cancelling leaves the
// original layout selected. Confirming persists through import_layout,
// refreshes the snapshot (custom layouts land in the store), and then
// selects the imported layout.
{
  const useAppStore = await freshStore();
  __resetInvoke();
  const preview = {
    id: "my-mini",
    name: "My Mini",
    category: "custom",
    unitWidth: 54,
    gap: 5,
    width: 2,
    height: 1,
    keys: [
      { code: "KeyA", vk: "VK_A", vkCode: 0x41, label: "A", x: 0, y: 0, w: 1, h: 1, category: "alpha" },
      { code: "KeyB", vk: "VK_B", vkCode: 0x42, label: "B", x: 1, y: 0, w: 1, h: 1, category: "alpha" },
    ],
  };
  const st = useAppStore.getState();
  st.beginImportPreview(preview);
  check("T10 preview held without changing layout", useAppStore.getState().importPreview === preview);
  check("T10 preview does not change selected layout", useAppStore.getState().layoutId === "tkl-ansi");
  st.cancelImportPreview();
  check("T10 cancel clears preview", useAppStore.getState().importPreview === null);
  check("T10 cancel keeps original layout", useAppStore.getState().layoutId === "tkl-ansi");

  // Confirm: import, refresh, select.
  let importedJson = null;
  let selectedId = null;
  __mockInvoke("import_layout", (args) => {
    importedJson = args.json;
    return JSON.parse(args.json);
  });
  __mockInvoke("select_layout", (args) => {
    selectedId = args.id;
    return undefined;
  });
  __mockInvoke("get_app_state", () =>
    snap({ customLayouts: [preview], layoutId: "tkl-ansi", runtimeRevision: 10 }),
  );
  st.beginImportPreview(preview);
  await useAppStore.getState().confirmImportPreview();
  const s = useAppStore.getState();
  check("T10 confirm sends preview JSON to backend", JSON.parse(importedJson).id === "my-mini");
  check("T10 confirm refreshes custom layouts", eq(s.customLayouts, [preview]));
  check("T10 confirm selects imported layout", s.layoutId === "my-mini");
  check("T10 confirm selects via backend", selectedId === "my-mini");
  check("T10 confirm clears preview", s.importPreview === null);

  // Hydrate carries custom layouts into the store (and the registry).
  __mockInvoke("get_app_state", () =>
    snap({ customLayouts: [preview], layoutId: "my-mini", runtimeRevision: 11 }),
  );
  await useAppStore.getState().hydrate();
  check("T10 hydrate carries custom layouts", eq(useAppStore.getState().customLayouts, [preview]));
  // Plain import (no query): the same layouts.ts instance the store
  // mirrors custom layouts into. A ?case= import would be a second
  // module instance with an empty registry.
  const { getLayout, setCustomLayouts } = await import(`../src/lib/layouts.ts`);
  check("T10 registry resolves imported layout", getLayout("my-mini").id === "my-mini");
  // Reset the shared registry so later tests see a clean builtin set.
  setCustomLayouts([]);

  // Delete: backend call + snapshot refresh.
  __mockInvoke("delete_custom_layout", () => undefined);
  __mockInvoke("get_app_state", () => snap({ customLayouts: [], runtimeRevision: 12 }));
  await useAppStore.getState().deleteCustomLayout("my-mini");
  check("T10 delete refreshes custom layouts", eq(useAppStore.getState().customLayouts, []));
}

// ---------------------------------------------------------------- T11
// S8: remap rule CRUD store actions drive the real invoke layer and
// refresh the snapshot (profiles carry remappings). A pending save
// invalidated by an emergency never pulls a stale snapshot afterwards.
{
  const useAppStore = await freshStore();
  __resetInvoke();
  const rule = { from: "KeyA", to: "KeyB" };
  const profileWithRule = {
    id: "default",
    name: "Default",
    layout: "tkl-ansi",
    disabledKeys: [],
    remappings: [rule],
    builtin: true,
  };
  const profileWithoutRule = { ...profileWithRule, remappings: [] };
  let saved = null;
  __mockInvoke("save_remap_rule", (args) => {
    saved = args;
    return undefined;
  });
  __mockInvoke("get_app_state", () =>
    snap({ profiles: [profileWithRule], runtimeRevision: 7 }),
  );
  await useAppStore.getState().saveRemapRule(rule);
  // S9 fix: the client sends (profile_id, from, to) — the earlier
  // { rule } payload made the invoke fail on a real backend.
  check(
    "T11 save remap invokes backend with profile id and keys",
    saved.profile_id === "default" && saved.from === "KeyA" && saved.to === "KeyB",
  );
  check(
    "T11 save remap refreshes snapshot",
    eq(useAppStore.getState().profiles[0]?.remappings, [rule]),
  );
  let deleted = null;
  __mockInvoke("delete_remap_rule", (args) => {
    deleted = args;
    return undefined;
  });
  __mockInvoke("get_app_state", () =>
    snap({ profiles: [profileWithoutRule], runtimeRevision: 8 }),
  );
  await useAppStore.getState().removeRemapRule("KeyA");
  check(
    "T11 delete remap invokes backend with profile id and key",
    deleted.profile_id === "default" && deleted.from === "KeyA",
  );
  check(
    "T11 delete remap refreshes snapshot",
    eq(useAppStore.getState().profiles[0]?.remappings, []),
  );

  // Emergency floors a pending save: the post-command snapshot pull still
  // happens (same as saveAppRule), but its result is dropped — the stale
  // snapshot must not overwrite the post-emergency state.
  __resetInvoke();
  const d = deferred();
  __mockInvoke("save_remap_rule", () => d.promise);
  __mockInvoke("get_app_state", () =>
    Promise.resolve(snap({ profiles: [], runtimeRevision: 1 })),
  );
  const p = useAppStore.getState().saveRemapRule({ from: "KeyC", to: "KeyD" });
  useAppStore.getState().showEmergency({ epoch: 6, runtimeRevision: 101 });
  d.resolve(undefined);
  await p;
  check("T11 stale post-save snapshot dropped", eq(useAppStore.getState().profiles, [profileWithoutRule]));
  check("T11 emergency floor holds profile", useAppStore.getState().profileId === "default");
}

// ---------------------------------------------------------------- T12
// S9: macro/layer CRUD and QMK import drive the real invoke layer with
// (profile_id, ...) args and refresh the snapshot (profiles carry
// macros/layers, snapshot carries activeLayerId). A pending save
// invalidated by an emergency never pulls a stale snapshot afterwards.
{
  const useAppStore = await freshStore();
  __resetInvoke();
  const macro = {
    id: "m1",
    name: "Hello",
    trigger: "F9",
    cancelKey: "Escape",
    steps: [
      { key: "KeyH", action: "down", delayMs: 0 },
      { key: "KeyH", action: "up", delayMs: 10 },
    ],
  };
  const layer = {
    id: "l1",
    name: "FN",
    switchKey: "CapsLock",
    mode: "hold",
    disabledKeys: ["KeyA"],
    remappings: [{ from: "KeyB", to: "KeyC" }],
  };
  const profileFull = {
    id: "default",
    name: "Default",
    layout: "tkl-ansi",
    disabledKeys: [],
    remappings: [],
    macros: [macro],
    layers: [layer],
    builtin: true,
  };
  const profileBare = { ...profileFull, macros: [], layers: [] };

  let savedMacro = null;
  __mockInvoke("save_macro", (args) => {
    savedMacro = args;
    return undefined;
  });
  __mockInvoke("get_app_state", () =>
    snap({ profiles: [profileFull], runtimeRevision: 20 }),
  );
  await useAppStore.getState().saveMacro(macro);
  check(
    "T12 save macro invokes backend with profile id and def",
    savedMacro.profile_id === "default" && eq(savedMacro.macro_def, macro),
  );
  check(
    "T12 save macro refreshes snapshot",
    eq(useAppStore.getState().profiles[0]?.macros, [macro]),
  );

  let deletedMacro = null;
  __mockInvoke("delete_macro", (args) => {
    deletedMacro = args;
    return undefined;
  });
  __mockInvoke("get_app_state", () =>
    snap({ profiles: [profileBare], runtimeRevision: 21 }),
  );
  await useAppStore.getState().removeMacro("m1");
  check(
    "T12 delete macro invokes backend with profile id and id",
    deletedMacro.profile_id === "default" && deletedMacro.macro_id === "m1",
  );
  check(
    "T12 delete macro refreshes snapshot",
    eq(useAppStore.getState().profiles[0]?.macros, []),
  );

  let savedLayer = null;
  __mockInvoke("save_layer", (args) => {
    savedLayer = args;
    return undefined;
  });
  __mockInvoke("get_app_state", () =>
    snap({ profiles: [profileFull], runtimeRevision: 22 }),
  );
  await useAppStore.getState().saveLayer(layer);
  check(
    "T12 save layer invokes backend with profile id and def",
    savedLayer.profile_id === "default" && eq(savedLayer.layer, layer),
  );
  check(
    "T12 save layer refreshes snapshot",
    eq(useAppStore.getState().profiles[0]?.layers, [layer]),
  );

  let deletedLayer = null;
  __mockInvoke("delete_layer", (args) => {
    deletedLayer = args;
    return undefined;
  });
  __mockInvoke("get_app_state", () =>
    snap({ profiles: [profileBare], runtimeRevision: 23 }),
  );
  await useAppStore.getState().removeLayer("l1");
  check(
    "T12 delete layer invokes backend with profile id and id",
    deletedLayer.profile_id === "default" && deletedLayer.layer_id === "l1",
  );
  check(
    "T12 delete layer refreshes snapshot",
    eq(useAppStore.getState().profiles[0]?.layers, []),
  );

  const qmkJson = JSON.stringify({
    keyboard: "keyglow",
    keymap: "default",
    layout: "LAYOUT_all",
    layers: [["KeyA", "KeyB"]],
  });
  let imported = null;
  __mockInvoke("import_qmk_keymap", (args) => {
    imported = args;
    return undefined;
  });
  __mockInvoke("get_app_state", () =>
    snap({ profiles: [profileFull], runtimeRevision: 24, activeLayerId: "l1" }),
  );
  await useAppStore.getState().importQmkKeymap(qmkJson, "tkl-ansi", ["KeyA", "KeyB"]);
  check(
    "T12 import qmk invokes backend with profile, json, layout, order",
    imported.profile_id === "default" &&
      imported.json === qmkJson &&
      imported.layout_id === "tkl-ansi" &&
      eq(imported.key_order, ["KeyA", "KeyB"]),
  );
  check(
    "T12 import qmk refreshes snapshot",
    eq(useAppStore.getState().profiles[0]?.layers, [layer]),
  );
  check(
    "T12 snapshot carries active layer",
    useAppStore.getState().activeLayerId === "l1",
  );

  // Emergency floors a pending macro save: the post-command snapshot
  // pull still happens, but its result is dropped.
  __resetInvoke();
  const d = deferred();
  __mockInvoke("save_macro", () => d.promise);
  __mockInvoke("get_app_state", () =>
    Promise.resolve(snap({ profiles: [], runtimeRevision: 1, activeLayerId: null })),
  );
  const p = useAppStore.getState().saveMacro(macro);
  useAppStore.getState().showEmergency({ epoch: 6, runtimeRevision: 101 });
  d.resolve(undefined);
  await p;
  check("T12 stale post-save snapshot dropped", eq(useAppStore.getState().profiles, [profileFull]));
  check("T12 emergency floor holds profile", useAppStore.getState().profileId === "default");
}

// T9: configurable shortcut uses the native snapshot, preserves ordering,
// and reports applied-but-unsaved runtime state truthfully.
{
  const store = await freshStore();
  __resetInvoke();
  const shortcut = { ctrl: true, shift: true, alt: false, key: "KeyU" };
  __mockInvoke("set_emergency_shortcut", ({ shortcut: sent }) => {
    check("T9 shortcut IPC sends chosen chord", eq(sent, shortcut));
    return snap({ runtimeRevision: 10, emergencyShortcut: "Ctrl + Shift + U", emergencyShortcutConfig: shortcut });
  });
  check("T9 shortcut save succeeds", await store.getState().setEmergencyShortcut(shortcut));
  check("T9 snapshot updates displayed and editable shortcut", store.getState().emergencyShortcut === "Ctrl + Shift + U" && eq(store.getState().emergencyShortcutConfig, shortcut));
  __mockInvoke("set_emergency_shortcut", () => { throw new Error("disk full"); });
  __mockInvoke("get_app_state", () => snap({ runtimeRevision: 11, emergencyShortcut: "Ctrl + Shift + U", emergencyShortcutConfig: shortcut, persisted: false, persistError: "disk full" }));
  check("T9 failed persistence does not report successful save", !(await store.getState().setEmergencyShortcut(shortcut)));
  check("T9 applied shortcut remains visible with unsaved state", !store.getState().persisted && store.getState().emergencyShortcutConfig.key === "KeyU" && store.getState().error.includes("disk full"));
}
// T13: layout packs register through registerLayoutPack, resolve as
// "pack", and show i18n names (EN/KO/JA); the importer refuses pack
// ids as collisions.
{
  const { allLayouts, getLayout, layoutSource, layoutName, layoutHint, layoutDescription, registerLayoutPack } =
    await import("../src/lib/layouts.ts");
  const { PACK_LAYOUTS } = await import("../src/lib/layout-packs.ts");
  const { validateImportedLayout } = await import("../src/lib/layout-import.ts");
  check("T13 packs register three layouts", PACK_LAYOUTS.length === 3);
  for (const id of ["hhkb", "alice", "split"]) {
    check(`T13 allLayouts includes ${id}`, allLayouts().some((l) => l.id === id));
    check(`T13 ${id} resolves as pack`, layoutSource(id) === "pack");
    check(`T13 getLayout resolves ${id}`, getLayout(id).id === id);
  }
  check("T13 hhkb key count", getLayout("hhkb").keys.length === 60);
  check("T13 alice key count", getLayout("alice").keys.length === 66);
  check("T13 split key count", getLayout("split").keys.length === 76);
  check("T13 hhkb name is i18n EN", layoutName("hhkb", "en") === "HHKB-style keyboard");
  check("T13 hhkb name is i18n KO", layoutName("hhkb", "ko") === "HHKB 스타일 키보드");
  check("T13 hhkb name is i18n JA", layoutName("hhkb", "ja") === "HHKBスタイルキーボード");
  check("T13 alice hint is i18n EN", layoutHint("alice", "en") === "66 keys · split ergonomic");
  check("T13 split description is i18n KO", layoutDescription("split", "ko").includes("Ergodox"));
  check("T13 unknown layout falls back to tkl", getLayout("no-such-layout").id === "tkl-ansi");
  let collided = false;
  try {
    registerLayoutPack([{ ...PACK_LAYOUTS[0] }]);
  } catch {
    collided = true;
  }
  check("T13 registerLayoutPack rejects a colliding id", collided);
  const isoJson = JSON.parse(readFileSync(new URL("../src/layouts/fullsize-iso.json", import.meta.url), "utf8"));
  for (const id of ["hhkb", "alice", "split"]) {
    check(
      `T13 importer rejects pack id ${id}`,
      validateImportedLayout({ ...isoJson, id }).ok === false,
    );
  }
}

// ---------------------------------------------------------------- T14
// S7: device observation. Hydrate pulls the device list; list/input
// events go through the P3 ordering gate; observer death is monotonic.
{
  const useAppStore = await freshStore();
  __resetInvoke();
  const devA = { id: "\\\\?\\HID#VID_046D&PID_C33B#1", name: "Logitech Keyboard", vendorId: 0x046d, productId: 0xc33b, keysTotal: 104, hasInput: false, lastKey: null, lastSeenMs: null };
  const devB = { id: "\\\\?\\HID#VID_05AC&PID_024F#2", name: "Apple Keyboard", vendorId: 0x05ac, productId: 0x024f, keysTotal: 78, hasInput: true, lastKey: "KeyA", lastSeenMs: 50 };
  const devSnap = (over = {}) => ({ devices: [devA, devB], available: true, error: null, safetyEpoch: 0, runtimeRevision: 2, ...over });
  __mockInvoke("get_app_state", () => snap({ runtimeRevision: 1 }));
  __mockInvoke("get_devices", () => devSnap());
  await useAppStore.getState().hydrate();
  const s = useAppStore.getState();
  check("T14 hydrate pulls the device list", s.devices.length === 2);
  check("T14 hydrate marks the observer available", s.devicesAvailable === true);
  check("T14 hydrate keeps attribution from the snapshot", s.devices[1].lastKey === "KeyA");

  // Stale list dropped, fresh list applied (P3 gate).
  s.applyDevices(devSnap({ devices: [], runtimeRevision: 1 }));
  check("T14 stale device list dropped", useAppStore.getState().devices.length === 2);
  s.applyDevices(devSnap({ devices: [devA], runtimeRevision: 3 }));
  check("T14 fresh device list applies", useAppStore.getState().devices.length === 1);

  // Attributed press updates only its own row.
  const st = useAppStore.getState();
  st.applyDeviceInput({ deviceId: devA.id, key: "KeyB", lastSeenMs: 120, safetyEpoch: 0, runtimeRevision: 4 });
  const row = useAppStore.getState().devices[0];
  check("T14 attributed press marks the row", row.hasInput && row.lastKey === "KeyB" && row.lastSeenMs === 120);
  st.applyDeviceInput({ deviceId: "gone", key: "KeyC", lastSeenMs: 130, safetyEpoch: 0, runtimeRevision: 5 });
  check("T14 press for an unknown device changes nothing", useAppStore.getState().devices.length === 1 && useAppStore.getState().devices[0].lastKey === "KeyB");
  st.applyDeviceInput({ deviceId: devA.id, key: "KeyD", lastSeenMs: 140, safetyEpoch: 0, runtimeRevision: 4 });
  check("T14 stale press dropped", useAppStore.getState().devices[0].lastKey === "KeyB");

  // Observer death is monotonic: it never revives.
  st.setDeviceStatus(false, "observer died");
  check("T14 observer death marks unavailable", useAppStore.getState().devicesAvailable === false && useAppStore.getState().deviceError === "observer died");
  st.setDeviceStatus(true, null);
  check("T14 dead observer never revives", useAppStore.getState().devicesAvailable === false);

  // Listener plumbing: malformed native payloads are dropped.
  const tauri = await import(`../src/lib/tauri.ts?case=devices`);
  let seen = null;
  await tauri.onDevicesChanged((p) => { seen = p; });
  __fire("device:list-changed", devSnap({ runtimeRevision: 6 }));
  check("T14 well-formed list event reaches the handler", seen !== null && seen.devices.length === 2);
  __fire("device:list-changed", { devices: [{ id: 1 }], available: true, error: null, safetyEpoch: 0, runtimeRevision: 7 });
  check("T14 malformed list event dropped", seen.runtimeRevision === 6);
  let input = null;
  await tauri.onDeviceInput((p) => { input = p; });
  __fire("device:input", { deviceId: devA.id, key: "KeyE", lastSeenMs: 150, safetyEpoch: 0, runtimeRevision: 8 });
  check("T14 well-formed input event reaches the handler", input !== null && input.key === "KeyE");
  __fire("device:input", { deviceId: devA.id, key: "KeyF" });
  check("T14 malformed input event dropped", input.key === "KeyE");
}

// ---------------------------------------------------------------- T15
// GUI revamp: status reason, phantom devices, start-card gating,
// density/toast store state, and the Ctrl+K plan flow over mock IPC.
{
  const gui = await import(`../src/lib/gui-model.ts?case=gui`);
  check("T15 reason manual", gui.profileReason("manual", null).kind === "manual");
  const appRule = gui.profileReason("app-rule", "Code.exe");
  check("T15 reason app-rule carries exe", appRule.kind === "app-rule" && appRule.exe === "Code.exe");
  check("T15 reason safety-paused", gui.profileReason("safety-paused", null).kind === "safety-paused");
  check("T15 reason default", gui.profileReason("default", null).kind === "default");

  const phantom = { id: "\\\\?\\Microsoft Keyboard RID\\0", name: "Unknown keyboard", vendorId: null, productId: null, keysTotal: 0, hasInput: false, lastKey: null, lastSeenMs: null };
  const real = { id: "\\\\?\\HID#VID_048D&PID_C966#1", name: "Keyboard VID_048D PID_C966", vendorId: 0x048d, productId: 0xc966, keysTotal: 488, hasInput: false, lastKey: null, lastSeenMs: null };
  check("T15 phantom RID entry folds away", gui.isPhantomDevice(phantom) === true);
  check("T15 real keyboard is not phantom", gui.isPhantomDevice(real) === false);
  check("T15 nonsense key total hidden", gui.displayKeysTotal(real) === null);
  check("T15 plausible key total shown", gui.displayKeysTotal({ ...real, keysTotal: 104 }) === 104);
  check("T15 zero key total hidden", gui.displayKeysTotal(phantom) === null);

  const emptyProfile = { id: "default", name: "Default", layout: "tkl-ansi", disabledKeys: [], remappings: [], macros: [], layers: [], builtin: true };
  check("T15 no rules shows start cards", gui.hasAnyRules([emptyProfile], 0) === false);
  check("T15 disabled key counts as a rule", gui.hasAnyRules([{ ...emptyProfile, disabledKeys: ["CapsLock"] }], 0) === true);
  check("T15 app rule counts as a rule", gui.hasAnyRules([emptyProfile], 1) === true);

  check("T15 emergency main key detected", gui.isEmergencyKey("KeyU", "KeyU") === true);
  check("T15 F12 backup detected", gui.isEmergencyKey("F12", "KeyU") === true);
  check("T15 ordinary key is not emergency", gui.isEmergencyKey("CapsLock", "KeyU") === false);
  check(
    "T15 plan disabling emergency key flagged",
    gui.planTouchesEmergencyKey([{ op: "key.disable", key: "F12" }], "KeyU") === true,
  );
  check(
    "T15 plan disabling Caps Lock is fine",
    gui.planTouchesEmergencyKey(gui.PRESET_PLANS.disableCapsLock("default"), "KeyU") === false,
  );
  check(
    "T15 diff keys from win preset",
    gui.planDiffKeys(gui.PRESET_PLANS.disableWinKeys("gaming")).join(",") === "MetaLeft,MetaRight",
  );

  const useAppStore = await freshStore();
  __resetInvoke();
  const preview = {
    planId: "plan-1", baseRevision: 7, expiresInSec: 300, changeCount: 1,
    diff: [{ operationIndex: 0, op: "key.disable", profileId: "default", summary: "disable CapsLock", before: "on", after: "off", changed: true }],
    invariants: [{ name: "emergency", ok: true, detail: "unaffected" }],
    undoable: true,
  };
  const receipt = {
    changeId: "change-1", planId: "plan-1", requestId: "gui-plan-1", undoesChangeId: null,
    baseRevision: 7, resultRevision: 8, summary: "disable CapsLock", changeCount: 1,
    undoable: true, accepted: true, applied: true, persisted: true, persistErrorKind: null, appliedAt: 1,
  };
  let applyArgs = null;
  let undoArgs = null;
  __mockInvoke("agent_plan_preview", (args) => {
    check("T15 preview sends operations", args.operations[0].op === "key.disable");
    return preview;
  });
  __mockInvoke("agent_plan_apply", (args) => { applyArgs = args; return receipt; });
  __mockInvoke("agent_change_undo", (args) => { undoArgs = args; return { ...receipt, changeId: "change-2", undoesChangeId: "change-1" }; });
  __mockInvoke("get_app_state", () => snap({ runtimeRevision: 8, disabledKeys: ["CapsLock"] }));
  __mockInvoke("get_devices", () => ({ devices: [], available: true, error: null, safetyEpoch: 0, runtimeRevision: 8 }));

  const st = useAppStore.getState();
  const gotPreview = await st.previewPlan(gui.PRESET_PLANS.disableCapsLock("default"));
  check("T15 preview returns diff", gotPreview.changeCount === 1 && gotPreview.diff[0].changed === true);
  const gotReceipt = await st.applyPlan(gotPreview);
  check("T15 apply sends plan id and revision", applyArgs.plan_id === "plan-1" && applyArgs.expected_revision === 7);
  check("T15 apply returns receipt", gotReceipt.changeId === "change-1" && gotReceipt.undoable === true);
  check("T15 apply hydrates new state", useAppStore.getState().disabledKeys.includes("CapsLock"));
  const undoReceipt = await st.undoChange("change-1");
  check("T15 undo sends change id", undoArgs.change_id === "change-1");
  check("T15 undo receipt links original", undoReceipt.undoesChangeId === "change-1");

  st.setDensity("list");
  check("T15 density toggle sticks", useAppStore.getState().density === "list");
  check("T15 density persists locally", localStorage.getItem("keyglow-density") === "list");
  st.selectKey("CapsLock");
  check("T15 inspector selection", useAppStore.getState().selectedKey === "CapsLock");
  st.showToast("Caps Lock off", { key: "CapsLock" });
  const toast = useAppStore.getState().toast;
  check("T15 toast carries undo key", toast !== null && toast.undoKey === "CapsLock");
  st.clearToast();
  check("T15 toast clears", useAppStore.getState().toast === null);
}

console.log(`\n${passed} assertions passed`);
// The store arms 8s stale-check timers (PRESS_STALE_CHECK_MS); they keep
// the event loop alive long after the tests finish. Exit explicitly.
process.exit(process.exitCode ?? 0);
