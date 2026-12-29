// Pure GUI model helpers for the revamped home (fixed stage +
// purpose cards + inspector + Ctrl+K agent bar). Kept free of React
// and Tauri so the contract tests can drive them directly.

import type {
  DeviceInfo,
  MatchReason,
  PlanOperation,
  Profile,
} from "../types/keyboard";

/** Why the effective profile is active, as a status-bar reason.
 * `exe` is set only for an app-rule match with a known foreground
 * app; the UI renders the localized label from `kind`. */
export type ProfileReason =
  | { kind: "manual" }
  | { kind: "app-rule"; exe: string | null }
  | { kind: "default" }
  | { kind: "safety-paused" };

export function profileReason(
  matchReason: MatchReason,
  activeExe: string | null,
): ProfileReason {
  switch (matchReason) {
    case "manual":
      return { kind: "manual" };
    case "app-rule":
      return { kind: "app-rule", exe: activeExe };
    case "safety-paused":
      return { kind: "safety-paused" };
    default:
      return { kind: "default" };
  }
}

/** S7 trust fix: Windows reports phantom keyboard collections (the
 * "Microsoft Keyboard RID" 0-key entry, ACPI placeholders with no
 * keys). They are system entries, not keyboards the user can point
 * at, so the panel folds them away instead of listing them as
 * peers of real devices. */
export function isPhantomDevice(device: DeviceInfo): boolean {
  if (device.hasInput) return false;
  if (device.id.includes("Microsoft Keyboard RID")) return true;
  if (device.keysTotal === 0) return true;
  return false;
}

/** S7 trust fix: some devices report nonsense key totals (488 on a
 * laptop keyboard). Show the count only when it is plausible for a
 * physical keyboard; otherwise omit it rather than print fiction. */
export function displayKeysTotal(device: DeviceInfo): number | null {
  const n = device.keysTotal;
  if (n === null || n <= 0 || n > 200) return null;
  return n;
}

/** Any user-authored rule anywhere: disabled keys, remappings,
 * macros, layers, or app rules. Drives whether the start cards
 * show expanded (first run / nothing configured) or folded. */
export function hasAnyRules(
  profiles: Profile[],
  appRuleCount: number,
): boolean {
  if (appRuleCount > 0) return true;
  return profiles.some(
    (p) =>
      p.disabledKeys.length > 0 ||
      p.remappings.length > 0 ||
      p.macros.length > 0 ||
      p.layers.length > 0,
  );
}

/** Keys the emergency chord depends on: the configured main key
 * plus the F12 backup. The agent bar refuses plans that would
 * disable or remap them and shows the physical-only policy
 * instead (the backend invariant rejects them too). */
export function isEmergencyKey(code: string, emergencyMainKey: string): boolean {
  return code === emergencyMainKey || code === "F12";
}

/** True when any operation would disable or remap-as-source an
 * emergency key. Used to show the policy refusal before preview;
 * the backend check remains authoritative. */
export function planTouchesEmergencyKey(
  operations: PlanOperation[],
  emergencyMainKey: string,
): boolean {
  return operations.some((op) => {
    if (op.op === "key.disable") return isEmergencyKey(op.key, emergencyMainKey);
    if (op.op === "remap.set" || op.op === "remap.delete") {
      return isEmergencyKey(op.from, emergencyMainKey);
    }
    return false;
  });
}

/** Preset plans offered by the start cards and the agent bar.
 * Structured operations only: the GUI never interprets natural
 * language (that is the external agent's job). */
export const PRESET_PLANS = {
  disableCapsLock: (profileId: string): PlanOperation[] => [
    { op: "key.disable", profileId, key: "CapsLock" },
  ],
  disableInsert: (profileId: string): PlanOperation[] => [
    { op: "key.disable", profileId, key: "Insert" },
  ],
  capsToControl: (profileId: string): PlanOperation[] => [
    { op: "remap.set", profileId, from: "CapsLock", to: "ControlLeft" },
  ],
  disableWinKeys: (profileId: string): PlanOperation[] => [
    { op: "key.disable", profileId, key: "MetaLeft" },
    { op: "key.disable", profileId, key: "MetaRight" },
  ],
} as const;

/** Keys a plan would change, for diff highlighting on the stage. */
export function planDiffKeys(operations: PlanOperation[]): string[] {
  const keys: string[] = [];
  for (const op of operations) {
    if (op.op === "key.disable" || op.op === "key.enable") keys.push(op.key);
    if (op.op === "remap.set") keys.push(op.from, op.to);
    if (op.op === "remap.delete") keys.push(op.from);
  }
  return [...new Set(keys)];
}
