import { useT } from "../hooks/useT";
import type { KeyboardLayout, Profile } from "../types/keyboard";

interface KeyInspectorProps {
  code: string | null;
  layout: KeyboardLayout;
  profile: Profile | undefined;
  profileName: string;
  disabledKeys: string[];
  catLock: boolean;
  onToggle: (code: string) => void;
  onRemap: () => void;
  onMacro: () => void;
  onRules: () => void;
  onClose: () => void;
}

/** Context work area for the selected key (mockup Screen 2):
 * what the key does in this profile, and the actions on it. */
export function KeyInspector({
  code,
  layout,
  profile,
  profileName,
  disabledKeys,
  catLock,
  onToggle,
  onRemap,
  onMacro,
  onRules,
  onClose,
}: KeyInspectorProps) {
  const t = useT();
  if (!code) {
    return (
      <div className="rounded-xl border border-border bg-panel px-4 py-3 text-sm text-muted">
        {t("inspectorHint")}
      </div>
    );
  }
  const keyDef = layout.keys.find((k) => k.code === code);
  const label = keyDef?.label || code;
  const disabled = disabledKeys.includes(code);
  const remap = profile?.remappings.find((r) => r.from === code);
  const macro = profile?.macros.find((m) => m.trigger === code);
  const layer = profile?.layers.find((l) => l.switchKey === code);
  const remapLabel = remap
    ? (layout.keys.find((k) => k.code === remap.to)?.label ?? remap.to)
    : null;

  const status = catLock
    ? t("catLockBigTitle")
    : remap
      ? t("inspectorRemapped", { profile: profileName, to: remapLabel ?? "" })
      : macro
        ? t("inspectorMacro", { profile: profileName, name: macro.name })
        : layer
          ? t("inspectorLayer", { profile: profileName, name: layer.name })
          : disabled
            ? t("inspectorOff", { profile: profileName })
            : t("inspectorOn", { profile: profileName });

  return (
    <div className="rounded-xl border border-border bg-panel px-4 py-3">
      <div className="flex items-start justify-between gap-3">
        <div>
          <h3 className="text-sm font-medium">{label}</h3>
          <p className="mt-0.5 text-xs leading-relaxed text-muted">{status}</p>
        </div>
        <button
          type="button"
          onClick={onClose}
          aria-label={t("inspectorClose")}
          className="kg-press text-xs text-muted"
        >
          ✕
        </button>
      </div>
      <div className="mt-3 flex flex-wrap gap-2">
        <button
          type="button"
          className="kg-btn-primary"
          disabled={catLock}
          onClick={() => onToggle(code)}
        >
          {disabled ? t("inspectorTurnOn") : t("inspectorTurnOff")}
        </button>
        <button type="button" className="kg-btn" onClick={onRemap}>
          {t("inspectorRemap")}
        </button>
        <button type="button" className="kg-btn" onClick={onMacro}>
          {t("inspectorMacroAction")}
        </button>
        <button type="button" className="kg-btn-ghost" onClick={onRules}>
          {t("inspectorRules")}
        </button>
      </div>
    </div>
  );
}
