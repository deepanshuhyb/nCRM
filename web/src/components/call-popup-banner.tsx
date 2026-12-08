"use client";

import Link from "next/link";
import { useRouter } from "next/navigation";
import { startTransition, useEffect, useState } from "react";

import { Icon } from "@/components/icons";
import { ApiError, apiSend } from "@/lib/api-client";
import { CALL_DISPOSITIONS, callChannelLabel } from "@/lib/calls";
import { formatPhone } from "@/lib/format";
import type { CallLog, RingingPopup } from "@/lib/types";

export function CallPopupBanner() {
  const router = useRouter();
  const [popups, setPopups] = useState<RingingPopup[]>([]);
  const [dismissedIds, setDismissedIds] = useState<Record<string, boolean>>({});
  const [dispositionMap, setDispositionMap] = useState<Record<string, string>>({});
  const [busyId, setBusyId] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    async function poll() {
      try {
        const rows = await apiSend<RingingPopup[]>("GET", "/calls/ringing");
        if (active) setPopups(rows);
      } catch {
        // Silent retry on next poll interval.
      }
    }
    void poll();
    const timer = setInterval(() => void poll(), 5000);
    const onChanged = () => void poll();
    window.addEventListener("ncrm:calls-changed", onChanged);
    return () => {
      active = false;
      clearInterval(timer);
      window.removeEventListener("ncrm:calls-changed", onChanged);
    };
  }, []);

  const visible = popups.filter((p) => !dismissedIds[p.id]);
  if (visible.length === 0) return null;

  async function completeCall(call: RingingPopup) {
    setBusyId(call.id);
    setError(null);
    const disp = dispositionMap[call.id] || "Callback";
    try {
      await apiSend<CallLog>("PATCH", `/calls/logs/${call.id}`, {
        status: "completed",
        disposition: disp,
      });
      setPopups((prev) => prev.filter((p) => p.id !== call.id));
      window.dispatchEvent(new Event("ncrm:calls-changed"));
      startTransition(() => router.refresh());
    } catch (err) {
      setError(err instanceof ApiError ? err.message : "Could not update call log.");
    } finally {
      setBusyId(null);
    }
  }

  return (
    <div
      role="region"
      aria-label="Incoming calls"
      className="no-print mx-auto flex w-full max-w-[1240px] flex-col gap-2 px-4 pt-2 lg:px-9"
    >
      {visible.map((c) => {
        const displayCaller =
          c.lead_name ??
          c.student_name ??
          c.caller_name ??
          (c.from_phone ? formatPhone(c.from_phone) : "Unknown caller");
        const recordHref = c.student_id
          ? `/students/${c.student_id}`
          : c.lead_id
            ? `/leads?q=${encodeURIComponent(c.from_phone ?? c.lead_name ?? "")}`
            : "/calls";
        const recordLabel = c.student_id ? "Open student" : c.lead_id ? "Open lead" : "Open calls";

        return (
          <div
            key={c.id}
            className="panel flex flex-wrap items-center justify-between gap-3 border-2 border-[var(--accent)] p-3.5 sm:p-4"
          >
            <div className="min-w-0 flex-1">
              <div className="flex flex-wrap items-center gap-2">
                <span className="tag tag-accent inline-flex items-center gap-1">
                  <Icon name="phone" size={14} />
                  {callChannelLabel(c.channel)}
                </span>
                <strong className="text-base">{displayCaller}</strong>
                {c.from_phone ? (
                  <span className="muted text-sm tabular-nums">{formatPhone(c.from_phone)}</span>
                ) : null}
                {c.lead_status ? <span className="tag tag-quiet">Lead: {c.lead_status}</span> : null}
                {c.interested_style ? <span className="tag tag-quiet">{c.interested_style}</span> : null}
              </div>
              {error ? (
                <p role="alert" className="field-error m-0 mt-1 text-xs">
                  {error}
                </p>
              ) : null}
            </div>
            <div className="flex flex-wrap items-center gap-2">
              <select
                aria-label={`Disposition for ${displayCaller}`}
                className="select min-h-[40px] text-sm"
                value={dispositionMap[c.id] ?? "Callback"}
                onChange={(e) =>
                  setDispositionMap((prev) => ({ ...prev, [c.id]: e.target.value }))
                }
              >
                {CALL_DISPOSITIONS.map((d) => (
                  <option key={d} value={d}>
                    {d}
                  </option>
                ))}
              </select>
              <button
                type="button"
                className="btn btn-primary min-h-[40px] text-sm"
                disabled={busyId === c.id}
                onClick={() => void completeCall(c)}
              >
                {busyId === c.id ? "Saving…" : "Log & close"}
              </button>
              <Link
                href={recordHref}
                className="btn btn-ghost inline-flex min-h-[40px] items-center text-sm"
              >
                {recordLabel}
              </Link>
              <button
                type="button"
                className="btn btn-quiet min-h-[40px] text-sm"
                onClick={() => setDismissedIds((prev) => ({ ...prev, [c.id]: true }))}
              >
                Dismiss
              </button>
            </div>
          </div>
        );
      })}
    </div>
  );
}
