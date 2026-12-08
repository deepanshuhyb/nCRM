"use client";

import { useRouter } from "next/navigation";
import { useState, type FormEvent } from "react";

import { ApiError, apiSend } from "@/lib/api-client";
import { addDays } from "@/lib/format";
import type { Branch, MorningSummarySettings } from "@/lib/types";

/** Custom date range selector, branch filter, and safe CSV/XLSX export actions for /reports. */
export function ReportsRangeControls({
  from,
  to,
  today,
  branches,
  branchId,
  canFees,
  canFinancials,
}: {
  from: string;
  to: string;
  today: string;
  branches: Branch[];
  branchId?: string;
  canFees: boolean;
  canFinancials: boolean;
}) {
  const router = useRouter();
  const [start, setStart] = useState(from);
  const [end, setEnd] = useState(to);
  const [selectedBranch, setSelectedBranch] = useState(branchId ?? "");
  const [rangeError, setRangeError] = useState<string | null>(null);

  function go(f: string, t: string, br: string) {
    setRangeError(null);
    const sp = new URLSearchParams({ from: f, to: t });
    if (br) sp.set("branch", br);
    router.push(`/reports?${sp.toString()}`);
  }

  function apply(e: FormEvent) {
    e.preventDefault();
    if (!start || !end) return setRangeError("Choose both start and end dates.");
    if (end < start) return setRangeError("End date must be on or after the start date.");
    go(start, end, selectedBranch);
  }

  const thisMonth = `${today.slice(0, 7)}-01`;
  const presets = [
    { label: "Last 7 days", from: addDays(today, -6), to: today },
    { label: "Last 30 days", from: addDays(today, -29), to: today },
    { label: "This month", from: thisMonth, to: today },
    { label: "Last 90 days", from: addDays(today, -89), to: today },
  ];

  const exportParams = new URLSearchParams({ from, to });
  if (branchId) exportParams.set("branch_id", branchId);
  const qs = exportParams.toString();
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
                  go(p.from, p.to, selectedBranch);
                }}
              >
                {p.label}
              </button>
            );
          })}
        </div>
        <div className="flex flex-wrap gap-2">
          <a href={`/api/reports/export?kind=attendance&format=csv&${qs}`} download className="btn btn-ghost text-sm">
            Attendance CSV
          </a>
          <a href={`/api/reports/export?kind=attendance&format=xlsx&${qs}`} download className="btn btn-ghost text-sm">
            Attendance Excel
          </a>
          {canFees ? (
            <>
              <a href={`/api/reports/export?kind=dues&format=csv&${qs}`} download className="btn btn-ghost text-sm">
                Dues CSV
              </a>
              <a href={`/api/reports/export?kind=dues&format=xlsx&${qs}`} download className="btn btn-ghost text-sm">
                Dues Excel
              </a>
            </>
          ) : null}
          {canFinancials ? (
            <>
              <a href={`/api/reports/export?kind=payments&format=csv&${qs}`} download className="btn btn-ghost text-sm">
                Payments CSV
              </a>
              <a href={`/api/reports/export?kind=payments&format=xlsx&${qs}`} download className="btn btn-ghost text-sm">
                Payments Excel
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
          {branches.length > 1 ? (
            <label className="flex flex-col gap-1">
              <span className="field-label">Branch</span>
              <select
                className="select"
                style={{ minHeight: 46 }}
                value={selectedBranch}
                onChange={(e) => {
                  const next = e.target.value;
                  setSelectedBranch(next);
                  go(start, end, next);
                }}
              >
                <option value="">All branches</option>
                {branches
                  .filter((b) => b.active)
                  .map((b) => (
                    <option key={b.id} value={b.id}>
                      {b.name}
                    </option>
                  ))}
              </select>
            </label>
          ) : null}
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
