import { useEffect, useState } from "react";
import { Keyboard } from "./components/Keyboard/Keyboard";
import { AgentBar } from "./components/AgentBar";
import { AppRulesPanel } from "./components/AppRulesPanel";
import { RemapPanel } from "./components/RemapPanel";
import { MacroPanel } from "./components/MacroPanel";
import { LayerPanel } from "./components/LayerPanel";
import { QmkImportDialog } from "./components/QmkImportDialog";
import { LayoutImportDialog } from "./components/LayoutImportDialog";
import { Onboarding } from "./components/Onboarding";
import { KeyInspector } from "./components/KeyInspector";
import { SettingsDrawer } from "./components/SettingsDrawer";
import { StartCards } from "./components/StartCards";
import { StatusHeader } from "./components/StatusHeader";
import { Toast } from "./components/Toast";
import { StatusBar } from "./components/StatusBar";
import { TitleBar } from "./components/TitleBar";
import { CatLockButton } from "./components/CatLockButton";
import { getLayout, layoutHint, layoutName, profileLabel } from "./lib/layouts";
import { hasAnyRules } from "./lib/gui-model";
import * as api from "./lib/tauri";
import { useAppStore } from "./stores/appStore";
import { useLocale, useT } from "./hooks/useT";

export default function App() {
  const store = useAppStore();
  const t = useT();
  const locale = useLocale();
  const layout = getLayout(store.layoutId);
  const profile = store.profiles.find((item) => item.id === store.profileId);
  const [importOpen, setImportOpen] = useState(false);
  const [qmkOpen, setQmkOpen] = useState(false);
  const [agentOpen, setAgentOpen] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [diffKeys, setDiffKeys] = useState<string[]>([]);
  const [workTab, setWorkTab] = useState<"remap" | "appRules" | "macros" | "layers" | null>(null);

  // Ctrl+K opens the agent bar from anywhere in the window.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "k") {
        event.preventDefault();
        setAgentOpen((v) => !v);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  useEffect(() => {
    let cancelled = false;
    const unlisteners: Array<() => void> = [];

    store.hydrate().catch((err) => {
      useAppStore.setState({ error: String(err), hydrated: true });
    });

    const onWindowDown = (event: KeyboardEvent) => {
      if (event.repeat || !event.code) return;
      useAppStore.getState().notePress(event.code, true);
    };
    const onWindowUp = (event: KeyboardEvent) => {
      if (!event.code) return;
      useAppStore.getState().notePress(event.code, false);
    };
    // HF-04: key-up events can be missed while the window is hidden or the
    // machine sleeps. Reconcile with the native pressed snapshot instead
    // of trusting the (lossy) event stream alone.
    const resync = () => {
      void useAppStore.getState().resyncPressed();
    };
    const onFocus = () => resync();
    const onVisibility = () => {
      if (document.visibilityState === "visible") resync();
    };
    window.addEventListener("keydown", onWindowDown, true);
    window.addEventListener("keyup", onWindowUp, true);
    window.addEventListener("focus", onFocus);
    document.addEventListener("visibilitychange", onVisibility);

    // HF-09/HF-05: subscribe independently. If any listener fails, the ones
    // that already registered are unlistened again instead of leaking, and
    // the failure is surfaced (previously Promise.all dropped everything
    // silently on a single rejection).
    const subscribe = (async () => {
      const results = await Promise.allSettled([
        api.onKeyDown((code, seq) => useAppStore.getState().notePress(code, true, seq)),
        api.onKeyUp((code, seq) => useAppStore.getState().notePress(code, false, seq)),
        // P3: state-affecting native events go through the ordering gate —
        // a late/duplicate event can never overwrite newer state.
        api.onStateChanged((payload) =>
          useAppStore
            .getState()
            .applyNativeEvent(
              { disabledKeys: payload.keys },
              payload.safetyEpoch,
              payload.runtimeRevision,
            ),
        ),
        api.onEmergencyUnlock((payload) => {
          useAppStore.getState().showEmergency(payload);
          void useAppStore.getState().hydrate();
          void useAppStore.getState().resyncPressed();
        }),
        api.onProfileChanged(() => {
          void useAppStore.getState().hydrate();
        }),
        api.onCatLock((payload) =>
          useAppStore
            .getState()
            .applyNativeEvent(
              { catLock: payload.locked },
              payload.safetyEpoch,
              payload.runtimeRevision,
            ),
        ),
        // HF-07: the hook thread died on its own — flip the status bar and
        // the unavailable banner without waiting for a snapshot poll.
        api.onHookStatusChanged((payload) =>
          useAppStore.getState().setHookStatus(payload.hookActive, payload.hookError),
        ),
        // S5: the foreground observer switched the effective profile —
        // apply through the P3 ordering gate so a late switch can never
        // overwrite newer (manual or post-emergency) state.
        api.onAutoSwitched((payload) => useAppStore.getState().applyAutoSwitched(payload)),
        // S7: the device observer reports list changes, attributed
        // presses, and its own death. List/input go through the P3
        // ordering gate; death is monotonic and ungated, like the hook
        // status.
        api.onDevicesChanged((payload) => useAppStore.getState().applyDevices(payload)),
        api.onDeviceInput((payload) => useAppStore.getState().applyDeviceInput(payload)),
        api.onDeviceStatusChanged((payload) =>
          useAppStore.getState().setDeviceStatus(payload.available, payload.error),
        ),
      ]);
      const fns: Array<() => void> = [];
      let failure: unknown = null;
      for (const result of results) {
        if (result.status === "fulfilled") {
          fns.push(result.value);
        } else if (failure === null) {
          failure = result.reason;
        }
      }
      if (cancelled || failure !== null) {
        for (const fn of fns) {
          try {
            fn();
          } catch {
            // Best effort: never let cleanup itself throw.
          }
        }
        if (failure !== null && !cancelled) {
          useAppStore.setState({ eventError: t("eventSubscribeFailed") });
        }
        return;
      }
      unlisteners.push(...fns);
    })();
    void subscribe.catch(() => {
      // allSettled never rejects; this is unreachable by construction, but
      // a rejected promise must never escape silently (HF-05).
    });

    return () => {
      cancelled = true;
      window.removeEventListener("keydown", onWindowDown, true);
      window.removeEventListener("keyup", onWindowUp, true);
      window.removeEventListener("focus", onFocus);
      document.removeEventListener("visibilitychange", onVisibility);
      useAppStore.getState().clearPressTracking();
      unlisteners.forEach((fn) => fn());
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  if (!store.hydrated) {
    return (
      <div className="flex h-screen flex-col bg-bg">
        <TitleBar />
        <div className="grid flex-1 place-items-center text-muted">{t("starting")}</div>
      </div>
    );
  }

  if (!store.onboarded) {
    return (
      <div className="flex h-screen flex-col bg-bg">
        <TitleBar />
        <Onboarding onChoose={(id) => store.markOnboarded(id)} />
      </div>
    );
  }

  const profileName = profile ? profileLabel(profile, locale) : t("profile.default");
  const showStartCards =
    store.density === "simple" && !hasAnyRules(store.profiles, store.appRules.length);

  const toggleWithToast = (code: string) => {
    const wasDisabled = store.disabledKeys.includes(code);
    const label = layout.keys.find((k) => k.code === code)?.label || code;
    void store.toggleKey(code).then(() => {
      store.showToast(
        t(wasDisabled ? "toastKeyOn" : "toastKeyOff", { key: label, profile: profileName }),
        { key: code },
      );
    });
  };

  const undoToast = () => {
    const toast = store.toast;
    if (!toast) return;
    store.clearToast();
    if (toast.undoChangeId) {
      void store
        .undoChange(toast.undoChangeId)
        .then((receipt) => store.showToast(t("toastUndone", { summary: receipt.summary })))
        .catch(() => {});
    } else if (toast.undoKey) {
      void store.toggleKey(toast.undoKey);
    }
  };

  const panels = (
    <>
      <RemapPanel
        rules={profile?.remappings ?? []}
        layout={layout}
        onSave={store.saveRemapRule}
        onDelete={store.removeRemapRule}
      />
      <AppRulesPanel
        rules={store.appRules}
        profiles={store.profiles}
        autoEnabled={store.autoProfileEnabled}
        paused={store.autoProfilePaused}
        matchReason={store.matchReason}
        activeExe={store.activeExe}
        activeProfileId={store.profileId}
        onSave={store.saveAppRule}
        onDelete={store.removeAppRule}
        onToggleAuto={store.setAutoProfileEnabled}
        onResume={store.resumeAuto}
      />
      <MacroPanel
        macros={profile?.macros ?? []}
        layout={layout}
        onSave={store.saveMacro}
        onDelete={store.removeMacro}
      />
      <LayerPanel
        layers={profile?.layers ?? []}
        activeLayerId={store.activeLayerId}
        layout={layout}
        onSave={store.saveLayer}
        onDelete={store.removeLayer}
      />
    </>
  );

  const tabPanel =
    workTab === "remap" ? (
      <RemapPanel
        rules={profile?.remappings ?? []}
        layout={layout}
        onSave={store.saveRemapRule}
        onDelete={store.removeRemapRule}
      />
    ) : workTab === "appRules" ? (
      <AppRulesPanel
        rules={store.appRules}
        profiles={store.profiles}
        autoEnabled={store.autoProfileEnabled}
        paused={store.autoProfilePaused}
        matchReason={store.matchReason}
        activeExe={store.activeExe}
        activeProfileId={store.profileId}
        onSave={store.saveAppRule}
        onDelete={store.removeAppRule}
        onToggleAuto={store.setAutoProfileEnabled}
        onResume={store.resumeAuto}
      />
    ) : workTab === "macros" ? (
      <MacroPanel
        macros={profile?.macros ?? []}
        layout={layout}
        onSave={store.saveMacro}
        onDelete={store.removeMacro}
      />
    ) : workTab === "layers" ? (
      <LayerPanel
        layers={profile?.layers ?? []}
        activeLayerId={store.activeLayerId}
        layout={layout}
        onSave={store.saveLayer}
        onDelete={store.removeLayer}
      />
    ) : null;

  return (
    <div className="grid h-screen grid-rows-[44px_minmax(0,1fr)_auto] bg-bg" data-kg-theme="graphite-lime">
      <TitleBar />
      <main className="flex min-h-0 flex-col overflow-hidden px-6 pb-2 pt-4">
        <StatusHeader
          hookActive={store.hookActive}
          profileName={profileName}
          matchReason={store.matchReason}
          activeExe={store.activeExe}
          disabledCount={store.disabledKeys.length}
          density={store.density}
          onDensity={store.setDensity}
          onOpenAgent={() => setAgentOpen(true)}
          onOpenSettings={() => setSettingsOpen(true)}
        />

        {store.catLock && (
          <div className="mt-3 flex flex-shrink-0 items-center justify-between gap-4 rounded-xl border border-orange-400/40 bg-orange-500/15 px-4 py-3">
            <span className="text-base font-medium">{t("catLockBigTitle")}</span>
            <span className="text-xs text-muted">
              {t("catLockBigHint", { shortcut: store.emergencyShortcut })}
            </span>
          </div>
        )}

        {store.emergencyNotice && (
          <div className="mt-3 flex flex-shrink-0 items-center justify-between rounded-xl border border-lime/25 bg-lime/10 px-4 py-3 text-sm">
            <span>{t("emergencyNotice")}</span>
            <button className="text-xs text-muted" onClick={store.clearEmergency}>
              {t("dismiss")}
            </button>
          </div>
        )}

        {!store.hookActive && (
          <div className="mt-3 flex-shrink-0 rounded-xl border border-danger/30 bg-danger/10 px-4 py-3 text-sm text-danger">
            {t("hookInactive")}
            {store.hookError ? ` ${store.hookError}` : ""}
          </div>
        )}

        {(store.error || store.eventError || (!store.persisted && store.persistError)) && (
          <div className="mt-3 flex flex-shrink-0 items-center justify-between gap-4 rounded-xl border border-danger/30 bg-danger/10 px-4 py-3 text-sm text-danger">
            <span>
              {store.eventError
                ? store.eventError
                : store.persistErrorKind === "newer_version"
                  ? t("newerVersionSettings")
                  : store.error
                    ? `${t("settingsSaveFailed")} ${store.error}`
                    : `${t("settingsUnsaved")} ${store.persistError ?? ""}`}
            </span>
            {!store.eventError && (
              <span className="flex flex-shrink-0 gap-2">
                <button
                  className="h-8 rounded-lg border border-danger/40 px-3 text-xs hover:bg-danger/10"
                  onClick={() => void store.retryPersist()}
                >
                  {t("retry")}
                </button>
                <button
                  className="h-8 rounded-lg border border-danger/40 px-3 text-xs hover:bg-danger/10"
                  onClick={() => void store.enableAll()}
                >
                  {t("enableAll")}
                </button>
              </span>
            )}
          </div>
        )}

        {/* Fixed keyboard stage: never pushed off-screen by panels.
            The work area below scrolls on its own. */}
        <section className="kg-stage mt-3 flex h-[46%] min-h-[240px] flex-shrink-0 flex-col overflow-hidden rounded-2xl border p-4">
          <div className="mb-2 flex flex-shrink-0 items-center justify-between gap-3 text-[11px] uppercase tracking-[0.14em] text-muted">
            <span>
              {layoutName(layout.id, locale)}
              {` · ${layoutHint(layout.id, locale)}`} · {t("keysCount", { n: layout.keys.length })}
            </span>
            <PressHint layout={layout} code={store.lastPressed} pressed={store.pressedKeys} />
          </div>
          <div className="min-h-0 flex-1">
            <Keyboard
              layout={layout}
              disabledKeys={store.disabledKeys}
              pressedKeys={store.pressedKeys}
              staleKeys={store.staleKeys}
              catLock={store.catLock}
              selectedKey={store.selectedKey}
              diffKeys={diffKeys}
              onToggle={(code) =>
                store.selectKey(store.selectedKey === code ? null : code)
              }
            />
          </div>
        </section>

        {/* Context work area: start cards / inspector / rule tabs in
            simple density; every panel stacked in list density. */}
        <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain pb-1 pt-3">
          {store.density === "list" ? (
            <>
              <KeyInspector
                code={store.selectedKey}
                layout={layout}
                profile={profile}
                profileName={profileName}
                disabledKeys={store.disabledKeys}
                catLock={store.catLock}
                onToggle={toggleWithToast}
                onRemap={() => setWorkTab("remap")}
                onMacro={() => setWorkTab("macros")}
                onRules={() => setWorkTab("remap")}
                onClose={() => store.selectKey(null)}
              />
              {panels}
            </>
          ) : (
            <div className="flex flex-col gap-3">
              {showStartCards && (
                <StartCards
                  emergencyShortcut={store.emergencyShortcut}
                  trustDismissed={store.trustDismissed}
                  onDismissTrust={store.dismissTrust}
                  onDisableCaps={() => toggleWithToast("CapsLock")}
                  onDisableInsert={() => toggleWithToast("Insert")}
                  onCapsToControl={() =>
                    void store.saveRemapRule({ from: "CapsLock", to: "ControlLeft" })
                  }
                  onCatLock={() => void store.toggleCatLock()}
                  onQmk={() => setQmkOpen(true)}
                />
              )}
              <KeyInspector
                code={store.selectedKey}
                layout={layout}
                profile={profile}
                profileName={profileName}
                disabledKeys={store.disabledKeys}
                catLock={store.catLock}
                onToggle={toggleWithToast}
                onRemap={() => setWorkTab("remap")}
                onMacro={() => setWorkTab("macros")}
                onRules={() => setWorkTab("remap")}
                onClose={() => store.selectKey(null)}
              />
              <div
                className="flex flex-wrap gap-1.5"
                role="tablist"
                aria-label={t("workTabRemap")}
              >
                {(
                  [
                    ["remap", t("workTabRemap")],
                    ["appRules", t("workTabAppRules")],
                    ["macros", t("workTabMacros")],
                    ["layers", t("workTabLayers")],
                  ] as const
                ).map(([tab, label]) => (
                  <button
                    key={tab}
                    type="button"
                    role="tab"
                    aria-selected={workTab === tab}
                    onClick={() => setWorkTab(workTab === tab ? null : tab)}
                    className={`kg-press rounded-lg border px-3 py-1.5 text-xs transition-colors duration-150 ${
                      workTab === tab
                        ? "border-lime/40 bg-lime/10 text-lime"
                        : "border-border bg-panel-2 text-muted"
                    }`}
                  >
                    {label}
                  </button>
                ))}
              </div>
              {tabPanel}
            </div>
          )}
        </div>

        <div className="flex flex-shrink-0 flex-wrap items-center justify-between gap-3 pt-2">
          <div className="flex items-center gap-5 text-xs text-muted">
            <Legend swatch="enabled" label={t("legendOn")} />
            <Legend swatch="disabled" label={t("legendOff")} />
            <Legend swatch="pressed" label={t("legendPressed")} />
          </div>
          <CatLockButton
            locked={store.catLock}
            emergencyShortcut={store.emergencyShortcut}
            onToggle={() => void store.toggleCatLock()}
          />
        </div>
      </main>
      <StatusBar
        hookActive={store.hookActive}
        hookError={store.hookError}
        layoutName={layoutName(layout.id, locale)}
        profileName={profileName}
        disabledCount={store.disabledKeys.length}
        emergencyShortcut={store.emergencyShortcut}
      />
      <div className="pointer-events-none fixed bottom-16 left-6 z-40">
        <Toast toast={store.toast} onUndo={undoToast} onClear={store.clearToast} />
      </div>
      <AgentBar
        open={agentOpen}
        layout={layout}
        profiles={store.profiles}
        profileId={store.profileId}
        emergencyMainKey={store.emergencyShortcutConfig.key}
        onClose={() => setAgentOpen(false)}
        onDiffKeys={setDiffKeys}
      />
      <SettingsDrawer
        open={settingsOpen}
        onClose={() => setSettingsOpen(false)}
        onImportLayout={() => {
          setSettingsOpen(false);
          setImportOpen(true);
        }}
        onQmk={() => {
          setSettingsOpen(false);
          setQmkOpen(true);
        }}
      />
      {importOpen && <LayoutImportDialog onClose={() => setImportOpen(false)} />}
      {qmkOpen && <QmkImportDialog layout={layout} onClose={() => setQmkOpen(false)} />}
    </div>
  );
}

function PressHint({
  layout,
  code,
  pressed,
}: {
  layout: ReturnType<typeof getLayout>;
  code: string | null;
  pressed: string[];
}) {
  const t = useT();
  if (pressed.length === 0 && !code) {
    return <span className="normal-case tracking-normal text-muted">{t("pressHintIdle")}</span>;
  }
  const active = pressed[pressed.length - 1] ?? code;
  const key = layout.keys.find((item) => item.code === active);
  const label = key?.label || active || "";
  const holding = pressed.length > 0;
  return (
    <span className={`normal-case tracking-normal ${holding ? "text-lime" : "text-muted"}`}>
      {holding ? t("pressing") : t("lastInput")}: {label || active}
    </span>
  );
}

function Legend({ swatch, label }: { swatch: "enabled" | "disabled" | "pressed"; label: string }) {
  const styles: Record<string, string> = {
    enabled: "bg-lime/80 shadow-[0_0_8px_rgba(182,242,92,0.7)]",
    disabled: "bg-[#2a2d34] opacity-70",
    pressed: "bg-lime shadow-[0_0_10px_rgba(182,242,92,1)]",
  };
  return (
    <span className="inline-flex items-center gap-2">
      <span className={`h-2.5 w-2.5 rounded-full ${styles[swatch]}`} />
      {label}
    </span>
  );
}
