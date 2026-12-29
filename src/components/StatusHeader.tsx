import { profileReason } from "../lib/gui-model";
import { useT } from "../hooks/useT";
import type { MatchReason } from "../types/keyboard";

interface StatusHeaderProps {
  hookActive: boolean;
  profileName: string;
  matchReason: MatchReason;
  activeExe: string | null;
  disabledCount: number;
  density: "simple" | "list";
  onDensity: (density: "simple" | "list") => void;
  onOpenAgent: () => void;
  onOpenSettings: () => void;
}

/** Top status bar (mockup Screen 2): control state, active profile
 * with the reason it is active, disabled count, density toggle. */
export function StatusHeader({
  hookActive,
  profileName,
  matchReason,
  activeExe,
  disabledCount,
  density,
  onDensity,
  onOpenAgent,
  onOpenSettings,
}: StatusHeaderProps) {
  const t = useT();
  const reason = profileReason(matchReason, activeExe);
  const reasonText =
    reason.kind === "manual"
      ? t("reasonManual")
      : reason.kind === "app-rule"
        ? reason.exe
          ? t("reasonAppRule", { exe: reason.exe })
          : t("reasonAppRuleUnknown")
        : reason.kind === "safety-paused"
          ? t("reasonSafetyPaused")
          : t("reasonDefault");

  return (
    <div className="flex flex-shrink-0 flex-wrap items-center gap-2">
      <span
        className={`inline-flex items-center gap-2 rounded-full border px-3 py-1 text-xs ${
          hookActive
            ? "border-lime/40 text-lime"
            : "border-danger/40 text-danger"
        }`}
      >
        <span
          className="h-2 w-2 rounded-full"
          style={{
            background: hookActive ? "var(--kg-lime)" : "var(--kg-danger)",
            boxShadow: hookActive ? "0 0 8px var(--kg-lime)" : "none",
          }}
        />
        {hookActive ? t("controlOn") : t("controlOff")}
      </span>
      <span className="inline-flex items-center gap-1.5 rounded-full border border-border bg-panel-2 px-3 py-1 text-xs">
        <b className="font-medium">{profileName}</b>
        <span className="text-muted">· {reasonText}</span>
      </span>
      <span className="inline-flex items-center rounded-full border border-border bg-panel-2 px-3 py-1 text-xs text-muted">
        {t("keysDisabled", { n: disabledCount })}
      </span>
      <span className="flex-1" />
      <span
        className="inline-flex rounded-lg border border-border bg-panel p-0.5"
        role="group"
        aria-label={t("densitySimple")}
      >
        {(["simple", "list"] as const).map((mode) => (
          <button
            key={mode}
            type="button"
            aria-pressed={density === mode}
            onClick={() => onDensity(mode)}
            className={`kg-press rounded-md px-3 py-1 text-xs transition-colors duration-150 ${
              density === mode ? "bg-panel-2 text-[var(--kg-text)]" : "text-muted"
            }`}
          >
            {mode === "simple" ? t("densitySimple") : t("densityList")}
          </button>
        ))}
      </span>
      <button
        type="button"
        onClick={onOpenAgent}
        className="kg-press h-8 rounded-lg border border-lime/40 bg-lime/10 px-3 text-xs text-lime"
        title={t("agentOpen")}
      >
        Ctrl+K
      </button>
      <button
        type="button"
        onClick={onOpenSettings}
        className="kg-press h-8 rounded-lg border border-border bg-panel-2 px-3 text-xs hover:border-lime/40"
        aria-label={t("settingsOpen")}
        title={t("settingsOpen")}
      >
        ⚙ {t("settingsOpen")}
      </button>
    </div>
  );
}
