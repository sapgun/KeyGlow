import { useEffect } from "react";
import { useT } from "../hooks/useT";

interface ToastProps {
  toast: { id: number; text: string; undoChangeId: string | null; undoKey: string | null } | null;
  onUndo: () => void;
  onClear: () => void;
}

/** Transient confirmation with undo (mockup Screen 2 toast).
 * Auto-dismisses; undo stays available while it is visible. */
export function Toast({ toast, onUndo, onClear }: ToastProps) {
  const t = useT();
  useEffect(() => {
    if (!toast) return;
    const timer = window.setTimeout(onClear, 8000);
    return () => window.clearTimeout(timer);
  }, [toast, onClear]);

  if (!toast) return null;
  const canUndo = toast.undoChangeId !== null || toast.undoKey !== null;
  return (
    <div
      role="status"
      className="kg-toast pointer-events-auto flex items-center gap-3 rounded-lg border border-border bg-panel-2 px-3.5 py-2.5 text-sm shadow-lg"
    >
      <span>{toast.text}</span>
      {canUndo && (
        <button type="button" onClick={onUndo} className="kg-press font-medium text-lime">
          {t("toastUndo")}
        </button>
      )}
      <button
        type="button"
        onClick={onClear}
        aria-label={t("dismiss")}
        className="kg-press text-xs text-muted"
      >
        ✕
      </button>
    </div>
  );
}
