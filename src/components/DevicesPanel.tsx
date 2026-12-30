import { useState } from "react";
import type { DeviceInfo } from "../types/keyboard";
import { displayKeysTotal, isPhantomDevice } from "../lib/gui-model";
import { useT } from "../hooks/useT";

interface DevicesPanelProps {
  devices: DeviceInfo[];
  available: boolean;
  error: string | null;
}

function vidPid(device: DeviceInfo): string | null {
  if (device.vendorId === null || device.productId === null) return null;
  const hex = (n: number) => n.toString(16).toUpperCase().padStart(4, "0");
  return `VID_${hex(device.vendorId)} PID_${hex(device.productId)}`;
}

/** S7: observed keyboards, identification only. Collapsible so the
 * main keyboard view stays the focus; the device list is secondary.
 * A row's "last key" only updates for keys the hook lets through:
 * a blocked key may never produce a Raw Input event (see the hint),
 * so absence here is not proof a keyboard is silent. */
export function DevicesPanel({ devices, available, error }: DevicesPanelProps) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const [showSystem, setShowSystem] = useState(false);
  // Trust fix: phantom/system entries fold away; the header counts
  // only real keyboards, and the pre-enumeration state reads as
  // "checking" instead of "unavailable".
  const real = devices.filter((d) => !isPhantomDevice(d));
  const system = devices.filter((d) => isPhantomDevice(d));
  const checking = !available && !error;

  return (
    <section className="mt-3 flex-shrink-0 rounded-2xl border border-border bg-panel px-4 py-3">
      <button
        className="flex w-full items-center justify-between text-left text-sm"
        onClick={() => setOpen((v) => !v)}
      >
        <span className="font-medium">{t("devicesTitle")}</span>
        <span className="text-xs text-muted">
          {available
            ? t("devicesCount", { n: real.length })
            : checking
              ? t("devicesChecking")
              : t("devicesUnavailable")}
          <span className="ml-2">{open ? "▾" : "▸"}</span>
        </span>
      </button>

      {open && (
        <div className="mt-3">
          <p className="text-xs leading-relaxed text-muted">{t("devicesHint")}</p>

          {!available && !checking && (
            <p className="mt-3 text-sm text-danger">
              {t("devicesUnavailable")}
              {error ? ` ${error}` : ""}
            </p>
          )}
          {checking && <p className="mt-3 text-sm text-muted">{t("devicesChecking")}</p>}

          {available && real.length === 0 && system.length === 0 && (
            <p className="mt-3 text-sm text-muted">{t("devicesEmpty")}</p>
          )}

          {available && real.length > 0 && (
            <ul className="mt-3 flex flex-col gap-2">
              {real.map((device) => {
                const id = vidPid(device);
                return (
                  <li
                    key={device.id}
                    className="rounded-xl border border-border bg-panel-2 px-3 py-2"
                  >
                    <div className="flex items-center justify-between gap-3">
                      <span className="text-sm font-medium">{device.name}</span>
                      <span
                        className={`flex-shrink-0 text-xs ${device.hasInput ? "text-lime" : "text-muted"}`}
                      >
                        {device.hasInput && device.lastKey
                          ? t("devicesLastKey", { key: device.lastKey })
                          : t("devicesNoInput")}
                      </span>
                    </div>
                    {(id !== null || displayKeysTotal(device) !== null) && (
                      <div className="mt-1 text-xs text-muted">
                        {id ?? ""}
                        {id !== null && displayKeysTotal(device) !== null ? " · " : ""}
                        {displayKeysTotal(device) !== null
                          ? t("keysCount", { n: displayKeysTotal(device) as number })
                          : ""}
                      </div>
                    )}
                    <div
                      className="mt-0.5 break-all text-[11px] text-muted/70"
                      title={device.id}
                    >
                      {device.id}
                    </div>
                  </li>
                );
              })}
            </ul>
          )}
          {available && system.length > 0 && (
            <div className="mt-3">
              <button
                type="button"
                className="text-xs text-muted"
                onClick={() => setShowSystem((v) => !v)}
                aria-expanded={showSystem}
              >
                {t("devicesSystemItems", { n: system.length })}
                <span className="ml-1">{showSystem ? "▾" : "▸"}</span>
              </button>
              {showSystem && (
                <>
                  <p className="mt-1 text-xs leading-relaxed text-muted">
                    {t("devicesSystemHint")}
                  </p>
                  <ul className="mt-2 flex flex-col gap-1.5 opacity-60">
                    {system.map((device) => (
                      <li
                        key={device.id}
                        className="rounded-lg border border-dashed border-border px-3 py-1.5 text-xs text-muted"
                      >
                        {device.name}
                        <span className="ml-2 break-all text-[11px]">{device.id}</span>
                      </li>
                    ))}
                  </ul>
                </>
              )}
            </div>
          )}
        </div>
      )}
    </section>
  );
}
