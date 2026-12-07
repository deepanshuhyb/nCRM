"use client";

import { useRouter } from "next/navigation";
import { useState, type FormEvent } from "react";

import { ApiError, apiSend } from "@/lib/api-client";
import { addDays } from "@/lib/format";
import type { MorningSummarySettings } from "@/lib/types";

/** Custom date range selector and safe CSV export actions for /reports. */
export function ReportsRangeControls({
  from,
  to,
  today,
  canFees,
  canFinancials,
}: {
  from: string;
  to: string;
  today: string;
  canFees: boolean;
  canFinancials: boolean;
}) {
  const router = useRouter();
  const [start, setStart] = useState(from);
  const [end, setEnd] = useState(to);
  const [rangeError, setRangeError] = useState<string | null>(null);

  function go(f: string, t: string) {
    setRangeError(null);
    router.push(`/reports?from=${encodeURIComponent(f)}&to=${encodeURIComponent(t)}`);
  }

  function apply(e: FormEvent) {
    e.preventDefault();
    if (!start || !end) return setRangeError("Choose both start and end dates.");
    if (end < start) return setRangeError("End date must be on or after the start date.");
    go(start, end);
  }

  const thisMonth = `${today.slice(0, 7)}-01`;
  const presets = [
    { label: "Last 7 days", from: addDays(today, -6), to: today },
    { label: "Last 30 days", from: addDays(today, -29), to: today },
    { label: "This month", from: thisMonth, to: today },
    { label: "Last 90 days", from: addDays(today, -89), to: today },
  ];

  const qs = `from=${encodeURIComponent(from)}&to=${encodeURIComponent(to)}`;
  const activePreset = presets.find((p) => from === p.from && to === p.to)?.label;

  return (
    <section aria-label="Date range and exports" className="panel flex flex-col gap-3 p-4 sm:p-5">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap gap-1.5">
          {presets.map((p) => {
            const active = activePreset === p.label;
            return (
              <button
                key={p.label}
                type="button"
                aria-pressed={active}
                className={`btn min-h-[40px] text-sm ${active ? "btn-primary" : "btn-quiet"}`}
                onClick={() => {
                  setStart(p.from);
                  setEnd(p.to);
                  go(p.from, p.to);
                }}
              >
                {p.label}
              </button>
            );
          })}
        </div>
        <div className="flex flex-wrap gap-2">
          <a href={`/api/reports/export?kind=attendance&${qs}`} download className="btn btn-ghost text-sm">
            Export attendance CSV
          </a>
          {canFees ? (
            <a href={`/api/reports/export?kind=dues&${qs}`} download className="btn btn-ghost text-sm">
              Export dues CSV
            </a>
          ) : null}
          {canFinancials ? (
            <>
              <a href={`/api/reports/export?kind=payments&${qs}`} download className="btn btn-ghost text-sm">
                Export payments CSV
              </a>
              <a href={`/api/reports/accounting?format=csv&${qs}`} download className="btn btn-ghost text-sm">
                Accounting GST CSV
              </a>
            </>
          ) : null}
        </div>
      </div>

      <form onSubmit={apply} noValidate className="flex flex-col gap-2 border-t border-(--line) pt-3">
        <div className="flex flex-wrap items-end gap-3">
          <label className="flex flex-col gap-1">
            <span className="field-label">From</span>
            <input
              className="field"
              type="date"
              value={start}
              max={today}
              onChange={(e) => {
                setRangeError(null);
                setStart(e.target.value);
              }}
            />
          </label>
          <label className="flex flex-col gap-1">
            <span className="field-label">To</span>
            <input
              className="field"
              type="date"
              value={end}
              max={today}
              onChange={(e) => {
                setRangeError(null);
                setEnd(e.target.value);
              }}
            />
          </label>
          <button type="submit" className="btn btn-dark">
            Show range
          </button>
        </div>
        {rangeError ? (
          <p role="alert" className="field-error m-0">
            {rangeError}
          </p>
        ) : null}
      </form>
    </section>
  );
}

/** Daily owner WhatsApp morning summary toggle and message preview. */
export function MorningSummaryCard({ initial }: { initial: MorningSummarySettings }) {
  const router = useRouter();
  const [enabled, setEnabled] = useState(initial.enabled);
  const [preview, setPreview] = useState(initial.preview);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function toggle() {
    const next = !enabled;
    setBusy(true);
    setError(null);
    try {
      const updated = await apiSend<MorningSummarySettings>("PUT", "/reports/morning-summary", { enabled: next });
      setEnabled(updated.enabled);
      setPreview(updated.preview);
      router.refresh();
    } catch (err) {
      setError(err instanceof ApiError ? err.message : "Couldn't save morning summary preference.");
    } finally {
      setBusy(false);
    }
  }

  return (
    <details className="panel disclosure">
      <summary className="flex min-h-[56px] items-center gap-3 px-5 font-semibold">
        <span>Morning summary on WhatsApp</span>
        <span className={`ml-auto tag ${enabled ? "tag-good" : "tag-quiet"}`}>{enabled ? "On" : "Off"}</span>
      </summary>
      <div className="flex flex-col gap-3 px-5 pb-5">
        <p className="soft m-0 text-sm">
          Sends active studio owners one concise daily summary with today&apos;s schedule, yesterday&apos;s attendance &amp; collection, open dues, and inbox items waiting.
        </p>
        <pre className="soft m-0 overflow-x-auto whitespace-pre-wrap rounded-lg border border-(--line) p-3 font-sans text-sm">
          {preview}
        </pre>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <p role="alert" className="field-error m-0">
            {error}
          </p>
          <button type="button" className="btn btn-ghost" disabled={busy} onClick={toggle}>
            {busy ? "Saving…" : enabled ? "Turn off morning summary" : "Turn on morning summary"}
          </button>
        </div>
      </div>
    </details>
  );
}
