import { useState } from "react";
import type { DeviceInfo } from "../types/keyboard";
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

  return (
    <section className="mt-3 flex-shrink-0 rounded-2xl border border-border bg-panel px-4 py-3">
      <button
        className="flex w-full items-center justify-between text-left text-sm"
        onClick={() => setOpen((v) => !v)}
      >
        <span className="font-medium">{t("devicesTitle")}</span>
        <span className="text-xs text-muted">
          {available ? t("devicesCount", { n: devices.length }) : t("devicesUnavailable")}
          <span className="ml-2">{open ? "▾" : "▸"}</span>
        </span>
      </button>

      {open && (
        <div className="mt-3">
          <p className="text-xs leading-relaxed text-muted">{t("devicesHint")}</p>

          {!available && (
            <p className="mt-3 text-sm text-danger">
              {t("devicesUnavailable")}
              {error ? ` ${error}` : ""}
            </p>
          )}

          {available && devices.length === 0 && (
            <p className="mt-3 text-sm text-muted">{t("devicesEmpty")}</p>
          )}

          {available && devices.length > 0 && (
            <ul className="mt-3 flex flex-col gap-2">
              {devices.map((device) => {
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
                    {(id !== null || device.keysTotal !== null) && (
                      <div className="mt-1 text-xs text-muted">
                        {id ?? ""}
                        {id !== null && device.keysTotal !== null ? " · " : ""}
                        {device.keysTotal !== null
                          ? t("keysCount", { n: device.keysTotal })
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
        </div>
      )}
    </section>
  );
}
