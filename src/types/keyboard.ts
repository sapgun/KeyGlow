export type KeyCategory =
  | "alpha"
  | "modifier"
  | "navigation"
  | "function"
  | "system"
  | "numpad"
  | "punctuation";

export type VisualKeyState = "enabled" | "pressed" | "disabled";

export interface KeyDef {
  code: string;
  vk: string;
  vkCode: number;
  label: string;
  subLabel?: string;
  x: number;
  y: number;
  w: number;
  h: number;
  category: KeyCategory;
  unsupported?: boolean;
}

export interface KeyboardLayout {
  id: string;
  name: string;
  hint?: string;
  description?: string;
  category: string;
  unitWidth: number;
  gap: number;
  width: number;
  height: number;
  keys: KeyDef[];
}

export interface Profile {
  id: string;
  name: string;
  layout: string;
  disabledKeys: string[];
  /** 1:1 key remapping rules for this profile (S8). */
  remappings: RemapRule[];
  /** Macros for this profile (S9). */
  macros: MacroDef[];
  /** Layers for this profile (S9). */
  layers: LayerDef[];
  builtin: boolean;
}

/** One remap rule (S8): pressing `from` sends `to` instead, 1:1. */
export interface RemapRule {
  from: string;
  to: string;
}

/** One step of a macro (S9): a key down or up, `delayMs` after the
 * previous step. */
export interface MacroStepDef {
  key: string;
  action: "down" | "up";
  delayMs: number;
}

/** A macro (S9): `trigger` starts the timed step sequence; `cancelKey`
 * (default Escape) stops it mid-run. */
export interface MacroDef {
  id: string;
  name: string;
  trigger: string;
  cancelKey: string;
  steps: MacroStepDef[];
}

/** How a layer's switch key behaves (S9). */
export type LayerMode = "hold" | "toggle";

/** A layer (S9): while active, its `disabledKeys` and `remappings`
 * replace the profile's base keymap. */
export interface LayerDef {
  id: string;
  name: string;
  switchKey: string;
  mode: LayerMode;
  disabledKeys: string[];
  remappings: RemapRule[];
}

/** One layer of a QMK/VIA import preview (S9). */
export interface QmkLayerSummary {
  index: number;
  switchKey: string | null;
  switchMode: string | null;
  remapCount: number;
  disabledCount: number;
}

/** What the QMK/VIA import dialog shows before applying (S9). */
export interface QmkImportPreview {
  keyboard: string | null;
  keymap: string | null;
  layout: string;
  layers: QmkLayerSummary[];
  baseRemapCount: number;
  baseDisabledCount: number;
}

/** One app rule (S5): foreground exe -> profile. */
export interface AppRule {
  id: string;
  executablePath: string;
  profileId: string;
  enabled: boolean;
  priority: number;
}

/** Why the effective profile is active (S5). */
export type MatchReason = "manual" | "app-rule" | "default" | "safety-paused";

/** Runtime app-profile status (S5). */
export interface AppProfileStatus {
  activeProfileId: string;
  manualOverride: string | null;
  matchReason: MatchReason;
  safetyPaused: boolean;
  autoEnabled: boolean;
  currentExe: string | null;
  revision: number;
  safetyEpoch: number;
  runtimeRevision: number;
}

export interface PressedSnapshot {
  pressed: string[];
  sequence: number;
}

export interface EmergencyShortcutConfig {
  ctrl: boolean;
  shift: boolean;
  alt: boolean;
  key: string;
}

export interface ThemeSoundSettings {
  enabled: boolean;
  themeId: "pebble" | "brick";
  volume: number;
}

export interface AppSnapshot {  hookActive: boolean;
  hookError: string | null;
  layoutId: string;
  /** Effective profile (S5): what actually filters keys now. */
  profileId: string;
  profiles: Profile[];
  /** Imported custom layouts (S6). Builtin layouts come from the frontend registry. */
  customLayouts: KeyboardLayout[];
  disabledKeys: string[];
  onboarded: boolean;
  startWithWindows: boolean;
  deviceName: string;
  emergencyShortcut: string;
  emergencyShortcutConfig: EmergencyShortcutConfig;
  catLock: boolean;
  locale: string;
  theme: string;
  themeSound: ThemeSoundSettings;
  persisted: boolean;
  persistError: string | null;
  persistErrorKind: string | null;
  configRevision: number;
  /** Latest emergency epoch recorded by native at snapshot time (P3). */
  safetyEpoch: number;
  /** Highest emergency epoch fully converged at snapshot time (P3). */
  safetyReconciled: number;
  /**
   * Monotonic runtime-state revision (P3). Orders runtime state for the
   * UI; deliberately distinct from configRevision, which only tracks
   * successful disk writes. Never compare the two against each other.
   */
  runtimeRevision: number;
  /** Why the effective profile is active (S5). */
  matchReason: MatchReason;
  /** Automation paused after an emergency until an explicit resume (S5). */
  autoProfilePaused: boolean;
  /** The manual selection, if any (S5). Null when automation decides. */
  manualOverride: string | null;
  /** Normalized exe of the current foreground app, if known (S5). */
  activeExe: string | null;
  /** Persisted app rules (S5). */
  appRules: AppRule[];
  /** Master switch for automatic profile switching (S5). */
  autoProfileEnabled: boolean;
  /** Id of the currently active layer, if any (S9). */
  activeLayerId: string | null;
}

/**
 * Ordering envelope on state-affecting native events (P3). The UI applies
 * an event only when (safetyEpoch, runtimeRevision) is not older than what
 * it already shows.
 */
export interface StateChangedPayload {
  keys: string[];
  safetyEpoch: number;
  runtimeRevision: number;
}

export interface CatLockPayload {
  locked: boolean;
  safetyEpoch: number;
  runtimeRevision: number;
}

/** Emitted only after an emergency epoch fully converged (P3). */
export interface EmergencyPayload {
  epoch: number;
  runtimeRevision: number;
}

/** Hook thread health (HF-07). Emitted once when the thread dies on its own. */
export interface HookStatusPayload {
  hookActive: boolean;
  hookError: string | null;
}

/** Physical key event with the native event sequence (P3). */
export interface KeyPressPayload {
  code: string;
  seq: number;
}

/** Foreground observer switched the effective profile (S5). */
export interface AutoSwitchedPayload {
  profileId: string;
  matchReason: MatchReason;
  activeExe: string | null;
  safetyEpoch: number;
  runtimeRevision: number;
}

/**
 * One observed keyboard (S7). `id` is the device interface path — the
 * only stable identity. Display only: identification, never blocking.
 */
export interface DeviceInfo {
  id: string;
  name: string;
  vendorId: number | null;
  productId: number | null;
  keysTotal: number | null;
  hasInput: boolean;
  lastKey: string | null;
  lastSeenMs: number | null;
}

/** Observed keyboards (S7), with the P3 ordering stamp. */
export interface DeviceSnapshot {
  devices: DeviceInfo[];
  available: boolean;
  error: string | null;
  safetyEpoch: number;
  runtimeRevision: number;
}

/** One attributed key press (S7): which keyboard produced it. */
export interface DeviceInputPayload {
  deviceId: string;
  key: string;
  lastSeenMs: number;
  safetyEpoch: number;
  runtimeRevision: number;
}

/** Device observer health (S7). Emitted once when it dies or cannot start. */
export interface DeviceStatusPayload {
  available: boolean;
  error: string | null;
}

/** Stage-2 plan operation (agent bar / Ctrl+K). Wire shape matches
 * the keyglow-protocol vocabulary; boundary operations (emergency
 * unlock, Cat Lock release, key injection) have no representation. */
export type PlanOperation =
  | { op: "key.disable"; profileId?: string; key: string }
  | { op: "key.enable"; profileId?: string; key: string }
  | { op: "remap.set"; profileId?: string; from: string; to: string }
  | { op: "remap.delete"; profileId?: string; from: string }
  | { op: "profile.activate"; profileId: string; mode: "pinned" | "auto" }
  | { op: "profile.resume_auto" }
  | { op: "cat_lock.enable"; ttlSec?: number };

export interface PlanDiffEntry {
  operationIndex: number;
  op: string;
  profileId: string | null;
  summary: string;
  before: unknown;
  after: unknown;
  changed: boolean;
}

export interface PlanInvariantCheck {
  name: string;
  ok: boolean;
  detail: string;
}

/** plan.preview result: validated diff, nothing applied yet. */
export interface PlanPreview {
  planId: string;
  baseRevision: number;
  expiresInSec: number;
  changeCount: number;
  diff: PlanDiffEntry[];
  invariants: PlanInvariantCheck[];
  undoable: boolean;
}

/** plan.apply / change.undo receipt. */
export interface ChangeReceipt {
  changeId: string;
  planId: string | null;
  requestId: string | null;
  undoesChangeId: string | null;
  baseRevision: number;
  resultRevision: number;
  summary: string;
  changeCount: number;
  undoable: boolean;
  accepted: boolean;
  applied: boolean;
  persisted: boolean;
  persistErrorKind: string | null;
  /** Unix seconds when the change was applied. */
  appliedAt: number;
}

/** Structured agent error crossing the Tauri boundary. */
export interface AgentError {
  code: string;
  message: string;
}
