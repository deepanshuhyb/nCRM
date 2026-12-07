"use client";

import { useRouter } from "next/navigation";
import { useState, type FormEvent } from "react";

import { ApiError, apiSend } from "@/lib/api-client";
import type { Branch, StudioEvent } from "@/lib/types";

function msg(err: unknown) {
  return err instanceof ApiError ? err.message : "Something went wrong. Try again.";
}

export function NewEventForm({
  branches,
  today,
}: {
  branches: Branch[];
  today: string;
}) {
  const router = useRouter();
  const [title, setTitle] = useState("");
  const [branchId, setBranchId] = useState(branches[0]?.id ?? "");
  const [eventDate, setEventDate] = useState(today);
  const [startsAt, setStartsAt] = useState("16:00");
  const [endsAt, setEndsAt] = useState("18:00");
  const [capacity, setCapacity] = useState("");
  const [feeRupees, setFeeRupees] = useState("0");
  const [description, setDescription] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function submit(e: FormEvent) {
    e.preventDefault();
    setError(null);
    if (!title.trim()) {
      document.getElementById("ev-title")?.focus();
      return setError("Give the event a title.");
    }
    if (!branchId) {
      document.getElementById("ev-branch")?.focus();
      return setError("Choose a branch.");
    }
    const cap = capacity.trim() ? Number(capacity.trim()) : null;
    if (cap !== null && (!Number.isInteger(cap) || cap < 1)) {
      document.getElementById("ev-cap")?.focus();
      return setError("Capacity must be a positive whole number.");
    }
    const fee = Math.round((Number(feeRupees) || 0) * 100);
    if (!Number.isFinite(fee) || fee < 0) {
      document.getElementById("ev-fee")?.focus();
      return setError("Enter a valid fee amount.");
    }
    setBusy(true);
    try {
      const created = await apiSend<StudioEvent>("POST", "/events", {
        title: title.trim(),
        description: description.trim() || null,
        branch_id: branchId,
        event_date: eventDate,
        starts_at: startsAt,
        ends_at: endsAt,
        capacity: cap,
        fee_paise: fee,
      });
      setTitle("");
      setDescription("");
      router.push(`/events/${created.id}`);
      router.refresh();
    } catch (err) {
      setError(msg(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <details className="panel disclosure">
      <summary className="flex min-h-[60px] items-center px-6 font-semibold">Add workshop or recital</summary>
      <form onSubmit={submit} noValidate className="flex flex-col gap-4 px-6 pb-6">
        <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
          <div>
            <label htmlFor="ev-title" className="field-label">
              Event title
            </label>
            <input
              id="ev-title"
              className="field"
              maxLength={120}
              placeholder="Annual Showcase / Kathak Intensive"
              value={title}
              onChange={(e) => setTitle(e.target.value)}
            />
          </div>
          <div>
            <label htmlFor="ev-branch" className="field-label">
              Branch
            </label>
            <select
              id="ev-branch"
              className="select w-full"
              style={{ minHeight: 52 }}
              value={branchId}
              onChange={(e) => setBranchId(e.target.value)}
            >
              {branches.map((b) => (
                <option key={b.id} value={b.id}>
                  {b.name}
                </option>
              ))}
            </select>
          </div>
        </div>
        <div className="grid grid-cols-1 gap-4 sm:grid-cols-4">
          <div>
            <label htmlFor="ev-date" className="field-label">
              Date
            </label>
            <input id="ev-date" type="date" className="field" value={eventDate} onChange={(e) => setEventDate(e.target.value)} />
          </div>
          <div>
            <label htmlFor="ev-start" className="field-label">
              Starts
            </label>
            <input id="ev-start" type="time" className="field" value={startsAt} onChange={(e) => setStartsAt(e.target.value)} />
          </div>
          <div>
            <label htmlFor="ev-end" className="field-label">
              Ends
            </label>
            <input id="ev-end" type="time" className="field" value={endsAt} onChange={(e) => setEndsAt(e.target.value)} />
          </div>
          <div>
            <label htmlFor="ev-cap" className="field-label">
              Capacity <span className="muted font-normal">(optional)</span>
            </label>
            <input id="ev-cap" className="field" inputMode="numeric" placeholder="Unlimited" value={capacity} onChange={(e) => setCapacity(e.target.value)} />
          </div>
        </div>
        <div className="grid grid-cols-1 gap-4 sm:grid-cols-3">
          <div>
            <label htmlFor="ev-fee" className="field-label">
              Fee (₹)
            </label>
            <input id="ev-fee" className="field" inputMode="decimal" value={feeRupees} onChange={(e) => setFeeRupees(e.target.value)} />
          </div>
          <div className="sm:col-span-2">
            <label htmlFor="ev-desc" className="field-label">
              Notes <span className="muted font-normal">(optional)</span>
            </label>
            <input id="ev-desc" className="field" maxLength={500} value={description} onChange={(e) => setDescription(e.target.value)} />
          </div>
        </div>
        <p role="alert" className="field-error m-0 empty:hidden">
          {error}
        </p>
        <div>
          <button type="submit" className="btn btn-primary" disabled={busy}>
            {busy ? "Creating…" : "Create event"}
          </button>
        </div>
      </form>
    </details>
  );
}

export function RegisterStudentForm({
  eventId,
  students,
  alreadyIds,
}: {
  eventId: string;
  students: { id: string; name: string }[];
  alreadyIds: string[];
}) {
  const router = useRouter();
  const registered = new Set(alreadyIds);
  const available = students.filter((s) => !registered.has(s.id));
  const [studentId, setStudentId] = useState(available[0]?.id ?? "");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function submit(e: FormEvent) {
    e.preventDefault();
    if (!studentId) return;
    setBusy(true);
    setError(null);
    try {
      await apiSend("POST", `/events/${eventId}/register`, { student_id: studentId });
      const next = available.filter((s) => s.id !== studentId);
      setStudentId(next[0]?.id ?? "");
      router.refresh();
    } catch (err) {
      setError(msg(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <form onSubmit={submit} className="flex flex-wrap items-end gap-3">
      <div className="min-w-[220px] flex-1">
        <label htmlFor="reg-student" className="field-label">
          Register student
        </label>
        <select
          id="reg-student"
          className="select w-full"
          style={{ minHeight: 46 }}
          value={studentId}
          onChange={(e) => setStudentId(e.target.value)}
        >
          {available.length === 0 ? (
            <option value="">Everyone active is registered</option>
          ) : (
            available.map((s) => (
              <option key={s.id} value={s.id}>
                {s.name}
              </option>
            ))
          )}
        </select>
      </div>
      <button type="submit" className="btn btn-primary" disabled={busy || available.length === 0}>
        {busy ? "Registering…" : "Register"}
      </button>
      <p role="alert" className="field-error m-0 w-full empty:hidden">
        {error}
      </p>
    </form>
  );
}

export function RegStatusButtons({
  eventId,
  regId,
  current,
}: {
  eventId: string;
  regId: string;
  current: "registered" | "attended" | "cancelled";
}) {
  const router = useRouter();
  const [busy, setBusy] = useState(false);

  async function setStatus(status: "registered" | "attended" | "cancelled") {
    setBusy(true);
    try {
      await apiSend("PUT", `/events/${eventId}/registrations/${regId}`, { status });
      router.refresh();
    } finally {
      setBusy(false);
    }
  }

  return (
    <span className="inline-flex flex-wrap gap-1.5">
      {current !== "attended" ? (
        <button type="button" className="btn btn-quiet min-h-[40px] text-xs" disabled={busy} onClick={() => setStatus("attended")}>
          Attended
        </button>
      ) : null}
      {current !== "cancelled" ? (
        <button type="button" className="btn btn-quiet min-h-[40px] text-xs" disabled={busy} onClick={() => setStatus("cancelled")}>
          Cancel
        </button>
      ) : (
        <button type="button" className="btn btn-quiet min-h-[40px] text-xs" disabled={busy} onClick={() => setStatus("registered")}>
          Restore
        </button>
      )}
    </span>
  );
}
