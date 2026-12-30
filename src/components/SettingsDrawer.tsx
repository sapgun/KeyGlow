import { useEffect } from "react";
import { DevicesPanel } from "./DevicesPanel";
import { EmergencyShortcutSettings } from "./EmergencyShortcutSettings";
import { LayoutSelector } from "./LayoutSelector";
import { ProfileSelector } from "./ProfileSelector";
import { useT } from "../hooks/useT";
import { useAppStore } from "../stores/appStore";

interface SettingsDrawerProps {
  open: boolean;
  onClose: () => void;
  onImportLayout: () => void;
  onQmk: () => void;
}

/** Settings drawer (progressive disclosure tier 3): layout, profile
 * management, devices, emergency shortcut, QMK, autostart. Every
 * pre-revamp control stays reachable here or in the work tabs. */
export function SettingsDrawer({ open, onClose, onImportLayout, onQmk }: SettingsDrawerProps) {
  const t = useT();
  const store = useAppStore();

  useEffect(() => {
    if (!open) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open, onClose]);

  if (!open) return null;
  return (
    <div className="fixed inset-0 z-30 bg-black/40" onClick={onClose}>
      <aside
        role="dialog"
        aria-label={t("settingsTitle")}
        className="kg-drawer absolute right-0 top-0 flex h-full w-[min(420px,92vw)] flex-col border-l border-border bg-panel shadow-2xl"
        onClick={(event) => event.stopPropagation()}
      >
        <div className="flex flex-shrink-0 items-center justify-between border-b border-border px-4 py-3">
          <h2 className="text-sm font-medium">{t("settingsTitle")}</h2>
          <button
            type="button"
            onClick={onClose}
            aria-label={t("settingsClose")}
            className="kg-press text-xs text-muted"
          >
            {t("agentClose")} ✕
          </button>
        </div>
        <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain px-4 pb-4">
          <div className="mt-3 flex flex-wrap items-end gap-3">
            <LayoutSelector value={store.layoutId} onChange={store.chooseLayout} />
            <button type="button" className="kg-btn" onClick={onImportLayout}>
              {t("importLayout")}
            </button>
          </div>
          <div className="mt-4">
            <ProfileSelector
              profiles={store.profiles}
              value={store.profileId}
              onChange={store.chooseProfile}
              onCreate={store.newProfile}
              onDuplicate={store.copyProfile}
              onRename={store.renameCurrent}
              onDelete={store.removeProfile}
            />
          </div>
          <DevicesPanel
            devices={store.devices}
            available={store.devicesAvailable}
            error={store.deviceError}
          />
          <div className="mt-3 flex flex-wrap items-center gap-2">
            <EmergencyShortcutSettings />
            <button type="button" className="kg-btn" onClick={onQmk}>
              {t("qmkOpen")}
            </button>
          </div>
          <label className="mt-4 flex items-center gap-2 text-xs text-muted">
            <input
              type="checkbox"
              checked={store.startWithWindows}
              onChange={(event) => store.setAutostart(event.target.checked)}
            />
            {t("startWithWindows")}
          </label>
          <section className="mt-5 border-t border-border pt-4" aria-label={t("themeSoundTitle")}>
            <label className="flex items-center gap-2 text-xs text-muted">
              <input
                type="checkbox"
                checked={store.themeSound.enabled}
                onChange={(event) =>
                  void store.setThemeSound({ ...store.themeSound, enabled: event.target.checked })
                }
              />
              <span className="font-medium text-inherit">{t("themeSoundTitle")}</span>
            </label>
            <p className="mt-1 text-xs leading-relaxed text-muted">{t("themeSoundHelp")}</p>
            <div className="mt-3 flex flex-wrap items-center gap-2">
              {(["pebble", "brick"] as const).map((id) => (
                <button
                  key={id}
                  type="button"
                  className="kg-btn"
                  aria-pressed={store.themeSound.themeId === id}
                  style={
                    store.themeSound.themeId === id
                      ? { borderColor: "var(--kg-theme-glow, #B6F25C)" }
                      : undefined
                  }
                  onClick={() => void store.setThemeSound({ ...store.themeSound, themeId: id })}
                >
                  {t(id === "pebble" ? "themeSoundPebble" : "themeSoundBrick")}
                </button>
              ))}
              <button
                type="button"
                className="kg-btn"
                onClick={() => void store.previewThemeSound()}
              >
                {t("themeSoundPreview")}
              </button>
            </div>
            <label className="mt-3 flex items-center gap-2 text-xs text-muted">
              {t("themeSoundVolume")}
              <input
                type="range"
                min={0}
                max={100}
                value={Math.round(store.themeSound.volume * 100)}
                onChange={(event) =>
                  void store.setThemeSound({
                    ...store.themeSound,
                    volume: Number(event.target.value) / 100,
                  })
                }
                className="flex-1"
              />
              <span>{Math.round(store.themeSound.volume * 100)}%</span>
            </label>
          </section>
          <div className="mt-4 flex flex-wrap gap-2">
            <button type="button" className="kg-btn" onClick={() => void store.enableAll()}>
              {t("enableAll")}
            </button>
            <button type="button" className="kg-btn" onClick={() => void store.resetCurrent()}>
              {t("resetProfile")}
            </button>
          </div>
        </div>
      </aside>
    </div>
  );
}
