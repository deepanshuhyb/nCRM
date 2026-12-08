"use client";

import { useRouter } from "next/navigation";
import { startTransition, useState, type FormEvent } from "react";

import { ApiError, apiSend } from "@/lib/api-client";
import { formatDayShort } from "@/lib/format";
import type { StaffLeaveItem, TeacherSummaryRow } from "@/lib/types";

function errMsg(err: unknown) {
  return err instanceof ApiError ? err.message : "Something went wrong. Please try again.";
}

export function TeacherFiltersBar({
  from,
  to,
  today,
  branches,
  branchId,
}: {
  from: string;
  to: string;
  today: string;
  branches: { id: string; name: string; active: boolean }[];
  branchId?: string;
}) {
  const router = useRouter();
  const [start, setStart] = useState(from);
  const [end, setEnd] = useState(to);
  const [branch, setBranch] = useState(branchId ?? "");
  const [error, setError] = useState<string | null>(null);

  const exportParams = new URLSearchParams({ from, to });
  if (branchId) exportParams.set("branch_id", branchId);
  const qs = exportParams.toString();

  function apply(e: FormEvent) {
    e.preventDefault();
    if (!start || !end) return setError("Choose both start and end dates.");
    if (end < start) return setError("End date must be on or after start date.");
    setError(null);
    const sp = new URLSearchParams({ from: start, to: end });
    if (branch) sp.set("branch", branch);
    router.push(`/attendance/teachers?${sp.toString()}`);
  }

  return (
    <section aria-label="Filters and exports" className="panel flex flex-col gap-3 p-4 sm:p-5">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <p className="soft m-0 text-sm font-medium">
          Showing {formatDayShort(from)} to {formatDayShort(to)}
        </p>
        <div className="flex flex-wrap gap-2">
          <a href={`/api/attendance/teachers/summary/export?format=csv&${qs}`} download className="btn btn-ghost min-h-[40px] text-sm">
            Export CSV
          </a>
          <a href={`/api/attendance/teachers/summary/export?format=xlsx&${qs}`} download className="btn btn-ghost min-h-[40px] text-sm">
            Export Excel
          </a>
        </div>
      </div>

      <form onSubmit={apply} noValidate className="flex flex-wrap items-end gap-3 border-t border-(--line) pt-3">
        <label className="flex flex-col gap-1">
          <span className="field-label">From</span>
          <input className="field min-h-[42px]" type="date" value={start} max={today} onChange={(e) => setStart(e.target.value)} />
        </label>
        <label className="flex flex-col gap-1">
          <span className="field-label">To</span>
          <input className="field min-h-[42px]" type="date" value={end} max={today} onChange={(e) => setEnd(e.target.value)} />
        </label>
        {branches.length > 1 ? (
          <label className="flex flex-col gap-1">
            <span className="field-label">Branch</span>
            <select
              className="select min-h-[42px]"
              value={branch}
              onChange={(e) => setBranch(e.target.value)}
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
        <button type="submit" className="btn btn-dark min-h-[42px]">
          Apply filters
        </button>
      </form>
      {error ? (
        <p role="alert" className="field-error m-0 text-sm">
          {error}
        </p>
      ) : null}
    </section>
  );
}

export function TeacherLeavesPanel({
  initialLeaves,
  instructors,
  canMarkAny,
  selfStaffId,
  defaultDate,
}: {
  initialLeaves: StaffLeaveItem[];
  instructors: TeacherSummaryRow[];
  canMarkAny: boolean;
  selfStaffId: string;
  defaultDate: string;
}) {
  const router = useRouter();
  const [leaveOverride, setLeaveOverride] = useState<{ base: StaffLeaveItem[]; items: StaffLeaveItem[] } | null>(null);
  const [staffId, setStaffId] = useState(canMarkAny ? (instructors[0]?.staff_id ?? selfStaffId) : selfStaffId);
  const [leaveDate, setLeaveDate] = useState(defaultDate);
  const [reason, setReason] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const leaves = leaveOverride?.base === initialLeaves ? leaveOverride.items : initialLeaves;
  function updateLeaves(updater: (prev: StaffLeaveItem[]) => StaffLeaveItem[]) {
    setLeaveOverride((cur) => {
      const current = cur?.base === initialLeaves ? cur.items : initialLeaves;
      return { base: initialLeaves, items: updater(current) };
    });
  }

  async function addLeave(e: FormEvent) {
    e.preventDefault();
    if (!leaveDate) {
      setError("Pick a leave date.");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const created = await apiSend<StaffLeaveItem>("POST", "/attendance/teachers/leaves", {
        ...(canMarkAny ? { staff_id: staffId } : {}),
        leave_date: leaveDate,
        reason: reason.trim() || null,
      });
      updateLeaves((prev) => [created, ...prev]);
      setReason("");
      startTransition(() => router.refresh());
    } catch (err) {
      setError(errMsg(err));
    } finally {
      setBusy(false);
    }
  }

  async function removeLeave(id: string) {
    setBusy(true);
    setError(null);
    try {
      await apiSend("DELETE", `/attendance/teachers/leaves/${id}`);
      updateLeaves((prev) => prev.filter((l) => l.id !== id));
      startTransition(() => router.refresh());
    } catch (err) {
      setError(errMsg(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section aria-labelledby="teacher-leaves-title" className="panel flex flex-col gap-4 p-5 sm:p-6">
      <div>
        <h2 id="teacher-leaves-title" className="h-section m-0">
          Teacher leaves
        </h2>
        <p className="muted m-0 mt-1 text-sm">
          Log planned or reported teacher absences so classes can be assigned a substitute cleanly.
        </p>
      </div>

      <form onSubmit={addLeave} noValidate className="flex flex-wrap items-end gap-3">
        {canMarkAny ? (
          <label className="flex min-w-[180px] flex-1 flex-col gap-1">
            <span className="field-label">Instructor</span>
            <select className="select min-h-[42px]" value={staffId} onChange={(e) => setStaffId(e.target.value)}>
              {instructors.map((i) => (
                <option key={i.staff_id} value={i.staff_id}>
                  {i.staff_name}
                </option>
              ))}
            </select>
          </label>
        ) : null}
        <label className="flex flex-col gap-1">
          <span className="field-label">Leave date</span>
          <input className="field min-h-[42px]" type="date" value={leaveDate} onChange={(e) => setLeaveDate(e.target.value)} />
        </label>
        <label className="flex min-w-[200px] flex-1 flex-col gap-1">
          <span className="field-label">Reason (optional)</span>
          <input
            className="field min-h-[42px]"
            type="text"
            maxLength={200}
            value={reason}
            placeholder="Personal, workshop, health"
            onChange={(e) => setReason(e.target.value)}
          />
        </label>
        <button type="submit" className="btn btn-primary min-h-[42px]" disabled={busy}>
          {busy ? "Saving…" : "Record leave"}
        </button>
      </form>

      {error ? (
        <p role="alert" className="field-error m-0 text-sm">
          {error}
        </p>
      ) : null}

      {leaves.length === 0 ? (
        <p className="soft m-0 text-sm">No teacher leaves recorded in this date range.</p>
      ) : (
        <ul className="m-0 flex list-none flex-col gap-2 p-0">
          {leaves.map((l) => (
            <li key={l.id} className="row flex flex-wrap items-center justify-between gap-2 px-3.5 py-2.5">
              <div className="min-w-0">
                <span className="font-bold">{l.staff_name}</span>
                <span className="muted ml-2 text-sm">{formatDayShort(l.leave_date)}</span>
                {l.reason ? <span className="soft ml-2 text-sm">· {l.reason}</span> : null}
              </div>
              <button
                type="button"
                className="btn btn-quiet min-h-[40px] text-sm"
                disabled={busy}
                onClick={() => void removeLeave(l.id)}
              >
                Remove
              </button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
