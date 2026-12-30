import { useT } from "../hooks/useT";

interface StartCardsProps {
  emergencyShortcut: string;
  trustDismissed: boolean;
  onDismissTrust: () => void;
  onDisableCaps: () => void;
  onDisableInsert: () => void;
  onCapsToControl: () => void;
  onCatLock: () => void;
  onQmk: () => void;
}

/** First-run home (mockup Screen 1): trust banner + purpose cards.
 * Shown expanded while no rules exist; the parent folds it away
 * once the user has configured something. */
export function StartCards({
  emergencyShortcut,
  trustDismissed,
  onDismissTrust,
  onDisableCaps,
  onDisableInsert,
  onCapsToControl,
  onCatLock,
  onQmk,
}: StartCardsProps) {
  const t = useT();
  return (
    <div className="flex flex-col gap-3">
      {!trustDismissed && (
        <div className="relative rounded-xl border border-lime/25 bg-lime/10 px-4 py-3 text-sm leading-relaxed">
          <button
            type="button"
            onClick={onDismissTrust}
            aria-label={t("dismiss")}
            className="kg-press absolute right-3 top-2 text-xs text-muted"
          >
            {t("dismiss")} ✕
          </button>
          <b>{t("trustTitle")}</b>
          <br />
          {t("trustBody1")}
          <br />
          {t("trustBody2", { shortcut: emergencyShortcut })}
        </div>
      )}
      <div className="text-[11px] uppercase tracking-[0.14em] text-muted">
        {t("startCardsTitle")}
      </div>
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 xl:grid-cols-4">
        <Card tag={t("cardTagOneClick")} title={t("cardDisableTitle")} body={t("cardDisableBody")}>
          <div className="flex flex-wrap gap-2">
            <button type="button" className="kg-btn-primary" onClick={onDisableCaps}>
              {t("cardDisableCaps")}
            </button>
            <button type="button" className="kg-btn" onClick={onDisableInsert}>
              {t("cardDisableInsert")}
            </button>
          </div>
        </Card>
        <Card tag={t("cardTagPreset")} title={t("cardRemapTitle")} body={t("cardRemapBody")}>
          <button type="button" className="kg-btn-primary" onClick={onCapsToControl}>
            {t("cardRemapCaps")}
          </button>
        </Card>
        <Card tag={t("cardTagSafety")} title={t("cardCatTitle")} body={t("cardCatBody")} muted>
          <button type="button" className="kg-btn" onClick={onCatLock}>
            {t("catLock")}
          </button>
        </Card>
        <Card tag={t("cardTagImport")} title={t("cardQmkTitle")} body={t("cardQmkBody")} muted>
          <button type="button" className="kg-btn" onClick={onQmk}>
            {t("qmkOpen")}
          </button>
        </Card>
      </div>
    </div>
  );
}

function Card({
  tag,
  title,
  body,
  muted,
  children,
}: {
  tag: string;
  title: string;
  body: string;
  muted?: boolean;
  children: React.ReactNode;
}) {
  return (
    <div className="flex min-h-[118px] flex-col rounded-xl border border-border bg-panel p-4">
      <span
        className={`mb-2 inline-block w-fit rounded px-1.5 py-0.5 text-[11px] font-bold ${
          muted ? "bg-panel-2 text-muted" : "bg-lime text-[#141a0c]"
        }`}
      >
        {tag}
      </span>
      <h3 className="mb-1 text-sm font-medium">{title}</h3>
      <p className="mb-3 flex-1 text-xs leading-relaxed text-muted">{body}</p>
      {children}
    </div>
  );
}
