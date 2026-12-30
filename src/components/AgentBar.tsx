import { useEffect, useMemo, useState } from "react";
import { useT } from "../hooks/useT";
import { PRESET_PLANS, planDiffKeys, planTouchesEmergencyKey } from "../lib/gui-model";
import { parseAgentError } from "../lib/tauri";
import { profileLabel } from "../lib/layouts";
import { useLocale } from "../hooks/useT";
import { useAppStore } from "../stores/appStore";
import type {
  ChangeReceipt,
  KeyboardLayout,
  PlanOperation,
  PlanPreview,
  Profile,
} from "../types/keyboard";

interface AgentBarProps {
  open: boolean;
  layout: KeyboardLayout;
  profiles: Profile[];
  profileId: string;
  emergencyMainKey: string;
  onClose: () => void;
  onDiffKeys: (keys: string[]) => void;
}

type Phase =
  | { kind: "pick" }
  | { kind: "policy" }
  | { kind: "preview"; preview: PlanPreview; operations: PlanOperation[] }
  | { kind: "applied"; receipt: ChangeReceipt }
  | { kind: "error"; message: string; conflict: boolean };

/** Ctrl+K agent bar (mockup Screen 3). Structured presets and a
 * small builder produce plan operations; the GUI never interprets
 * natural language. Preview shows the backend diff and invariant
 * checks; nothing applies until the user confirms, and the receipt
 * keeps undo available. Emergency-unlock changes are refused with
 * the physical-only policy. */
export function AgentBar({
  open,
  layout,
  profiles,
  profileId,
  emergencyMainKey,
  onClose,
  onDiffKeys,
}: AgentBarProps) {
  const t = useT();
  const locale = useLocale();
  const previewPlan = useAppStore((s) => s.previewPlan);
  const applyPlan = useAppStore((s) => s.applyPlan);
  const undoChange = useAppStore((s) => s.undoChange);
  const showToast = useAppStore((s) => s.showToast);

  const [phase, setPhase] = useState<Phase>({ kind: "pick" });
  const [busy, setBusy] = useState(false);
  const [action, setAction] = useState<"disable" | "enable" | "remap" | "profile">("disable");
  const keyOptions = useMemo(
    () => layout.keys.filter((k) => !k.unsupported),
    [layout],
  );
  const [key, setKey] = useState("CapsLock");
  const [remapTo, setRemapTo] = useState("ControlLeft");
  const [targetProfile, setTargetProfile] = useState(profileId);

  useEffect(() => {
    if (open) {
      setPhase({ kind: "pick" });
      setTargetProfile(profileId);
    } else {
      onDiffKeys([]);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  useEffect(() => {
    if (!open) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open, onClose]);

  if (!open) return null;

  const runPreview = async (operations: PlanOperation[]) => {
    if (planTouchesEmergencyKey(operations, emergencyMainKey)) {
      setPhase({ kind: "policy" });
      onDiffKeys([]);
      return;
    }
    setBusy(true);
    try {
      const preview = await previewPlan(operations);
      setPhase({ kind: "preview", preview, operations });
      onDiffKeys(planDiffKeys(operations));
    } catch (err) {
      const agentError = parseAgentError(err);
      setPhase({
        kind: "error",
        message: agentError.message,
        conflict: agentError.code === "conflict",
      });
      onDiffKeys([]);
    } finally {
      setBusy(false);
    }
  };

  const buildOperations = (): PlanOperation[] => {
    switch (action) {
      case "disable":
        return [{ op: "key.disable", profileId, key }];
      case "enable":
        return [{ op: "key.enable", profileId, key }];
      case "remap":
        return [{ op: "remap.set", profileId, from: key, to: remapTo }];
      case "profile":
        return [{ op: "profile.activate", profileId: targetProfile, mode: "pinned" }];
    }
  };

  const apply = async () => {
    if (phase.kind !== "preview") return;
    setBusy(true);
    try {
      const receipt = await applyPlan(phase.preview);
      setPhase({ kind: "applied", receipt });
      onDiffKeys([]);
      showToast(t("toastApplied", { summary: receipt.summary }), {
        changeId: receipt.undoable ? receipt.changeId : undefined,
      });
    } catch (err) {
      const agentError = parseAgentError(err);
      setPhase({
        kind: "error",
        message: agentError.message,
        conflict: agentError.code === "conflict",
      });
      onDiffKeys([]);
    } finally {
      setBusy(false);
    }
  };

  const undo = async (changeId: string) => {
    setBusy(true);
    try {
      const receipt = await undoChange(changeId);
      showToast(t("toastUndone", { summary: receipt.summary }));
      onClose();
    } catch (err) {
      const agentError = parseAgentError(err);
      setPhase({ kind: "error", message: agentError.message, conflict: false });
    } finally {
      setBusy(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-40 grid place-items-start justify-center bg-black/50 pt-[10vh]"
      onClick={onClose}
    >
      <div
        role="dialog"
        aria-label={t("agentBarTitle")}
        className="kg-pop w-[min(620px,92vw)] rounded-2xl border border-lime/30 bg-panel p-4 shadow-2xl"
        onClick={(event) => event.stopPropagation()}
      >
        <div className="flex items-center gap-2">
          <span className="rounded border border-border bg-panel-2 px-1.5 py-0.5 text-[11px] text-muted">
            Ctrl+K
          </span>
          <h2 className="text-sm font-medium">{t("agentBarTitle")}</h2>
          <span className="flex-1" />
          <button type="button" onClick={onClose} className="kg-press text-xs text-muted">
            {t("agentClose")} ✕
          </button>
        </div>
        <p className="mt-1 text-xs leading-relaxed text-muted">{t("agentBarHint")}</p>

        {phase.kind === "pick" && (
          <div className="mt-3 flex flex-col gap-3">
            <div className="flex flex-col gap-1.5">
              <PresetButton
                label={t("agentPresetDisableCaps")}
                disabled={busy}
                onClick={() => void runPreview(PRESET_PLANS.disableCapsLock(profileId))}
              />
              <PresetButton
                label={t("agentPresetDisableWin")}
                disabled={busy}
                onClick={() => void runPreview(PRESET_PLANS.disableWinKeys(profileId))}
              />
              <PresetButton
                label={t("agentPresetCapsCtrl")}
                disabled={busy}
                onClick={() => void runPreview(PRESET_PLANS.capsToControl(profileId))}
              />
              <PresetButton
                label={t("agentPresetCatLock")}
                disabled={busy}
                onClick={() => void runPreview([{ op: "cat_lock.enable" }])}
              />
              <PresetButton
                label={t("agentPresetEmergency")}
                disabled={busy}
                onClick={() => setPhase({ kind: "policy" })}
              />
            </div>
            <div className="rounded-xl border border-border bg-panel-2 p-3">
              <div className="mb-2 text-xs font-medium">{t("agentBuildTitle")}</div>
              <div className="flex flex-wrap items-end gap-2">
                <label className="flex flex-col gap-1 text-[11px] text-muted">
                  {t("agentBuildTitle")}
                  <select
                    value={action}
                    onChange={(e) => setAction(e.target.value as typeof action)}
                    className="kg-select"
                  >
                    <option value="disable">{t("agentActionDisable")}</option>
                    <option value="enable">{t("agentActionEnable")}</option>
                    <option value="remap">{t("agentActionRemap")}</option>
                    <option value="profile">{t("agentActionProfile")}</option>
                  </select>
                </label>
                {action !== "profile" && (
                  <label className="flex flex-col gap-1 text-[11px] text-muted">
                    {t("agentKey")}
                    <select value={key} onChange={(e) => setKey(e.target.value)} className="kg-select">
                      {keyOptions.map((k) => (
                        <option key={`${k.code}:${k.x}:${k.y}`} value={k.code}>
                          {k.label || k.code}
                        </option>
                      ))}
                    </select>
                  </label>
                )}
                {action === "remap" && (
                  <label className="flex flex-col gap-1 text-[11px] text-muted">
                    {t("agentRemapTo")}
                    <select
                      value={remapTo}
                      onChange={(e) => setRemapTo(e.target.value)}
                      className="kg-select"
                    >
                      {keyOptions.map((k) => (
                        <option key={`${k.code}:${k.x}:${k.y}`} value={k.code}>
                          {k.label || k.code}
                        </option>
                      ))}
                    </select>
                  </label>
                )}
                {action === "profile" && (
                  <label className="flex flex-col gap-1 text-[11px] text-muted">
                    {t("agentProfile")}
                    <select
                      value={targetProfile}
                      onChange={(e) => setTargetProfile(e.target.value)}
                      className="kg-select"
                    >
                      {profiles.map((p) => (
                        <option key={p.id} value={p.id}>
                          {profileLabel(p, locale)}
                        </option>
                      ))}
                    </select>
                  </label>
                )}
                <button
                  type="button"
                  className="kg-btn-primary"
                  disabled={busy}
                  onClick={() => void runPreview(buildOperations())}
                >
                  {busy ? t("agentPreviewing") : t("agentPreview")}
                </button>
              </div>
            </div>
          </div>
        )}

        {phase.kind === "policy" && (
          <div className="mt-3 rounded-xl border border-danger/30 bg-danger/10 px-4 py-3 text-sm leading-relaxed">
            {t("agentEmergencyPolicy")}
            <div className="mt-3">
              <button type="button" className="kg-btn" onClick={() => setPhase({ kind: "pick" })}>
                {t("agentCancel")}
              </button>
            </div>
          </div>
        )}

        {phase.kind === "preview" && (
          <div className="mt-3 rounded-xl border border-lime/25 bg-panel-2 p-3.5">
            <div className="flex items-center justify-between">
              <h3 className="text-sm font-medium">{t("agentDiffTitle")}</h3>
              <span className="text-xs text-muted">
                {t("agentDiffCount", { n: phase.preview.changeCount })}
              </span>
            </div>
            <ul className="mt-2 flex flex-col gap-1 text-sm leading-relaxed">
              {phase.preview.diff.map((entry) => (
                <li key={entry.operationIndex} className={entry.changed ? "" : "text-muted"}>
                  <span className={entry.changed ? "text-lime" : ""}>
                    {entry.changed ? "+ " : "· "}
                  </span>
                  {entry.summary}
                </li>
              ))}
              {phase.preview.changeCount === 0 && (
                <li className="text-muted">{t("agentDiffNoChange")}</li>
              )}
            </ul>
            <p className="mt-2 text-xs text-muted">
              {phase.preview.invariants.every((c) => c.ok)
                ? t("agentInvariantsOk")
                : phase.preview.invariants
                    .filter((c) => !c.ok)
                    .map((c) => c.detail)
                    .join(" ")}
            </p>
            <p className="mt-1 text-xs text-muted">
              {phase.preview.undoable ? t("agentUndoableNote") : t("agentNotUndoableNote")}
            </p>
            <div className="mt-3 flex gap-2">
              <button
                type="button"
                className="kg-btn-primary"
                disabled={busy}
                onClick={() => void apply()}
              >
                {busy ? t("agentApplying") : t("agentApply")}
              </button>
              <button
                type="button"
                className="kg-btn"
                disabled={busy}
                onClick={() => {
                  setPhase({ kind: "pick" });
                  onDiffKeys([]);
                }}
              >
                {t("agentCancel")}
              </button>
            </div>
          </div>
        )}

        {phase.kind === "applied" && (
          <div className="mt-3 rounded-xl border border-lime/25 bg-lime/10 px-4 py-3 text-sm">
            {t("toastApplied", { summary: phase.receipt.summary })}
            <div className="mt-3 flex gap-2">
              {phase.receipt.undoable && (
                <button
                  type="button"
                  className="kg-btn"
                  disabled={busy}
                  onClick={() => void undo(phase.receipt.changeId)}
                >
                  {t("toastUndo")}
                </button>
              )}
              <button type="button" className="kg-btn-primary" onClick={onClose}>
                {t("agentClose")}
              </button>
            </div>
          </div>
        )}

        {phase.kind === "error" && (
          <div className="mt-3 rounded-xl border border-danger/30 bg-danger/10 px-4 py-3 text-sm leading-relaxed">
            {phase.conflict ? t("agentConflict") : t("agentError", { message: phase.message })}
            <div className="mt-3">
              <button type="button" className="kg-btn" onClick={() => setPhase({ kind: "pick" })}>
                {t("agentCancel")}
              </button>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}

function PresetButton({
  label,
  disabled,
  onClick,
}: {
  label: string;
  disabled: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      disabled={disabled}
      onClick={onClick}
      className="kg-press rounded-lg border border-border bg-panel-2 px-3 py-2 text-left text-sm transition-colors duration-150 hover:border-lime/40 disabled:opacity-50"
    >
      {label}
    </button>
  );
}
