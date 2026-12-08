"use client";

import { useRouter } from "next/navigation";
import { useEffect, useState, useTransition, type FormEvent } from "react";

import { ApiError, apiSend } from "@/lib/api-client";
import { addDays, formatPhone } from "@/lib/format";
import {
  ATTENDANCE_LABEL,
  type AttendanceStatus,
  type BookingOutcome,
  type CancelBookingOutcome,
  type Page,
  type RosterMark,
  type SessionBooking,
  type SessionDetail,
  type SessionTrial,
  type StudentListItem,
} from "@/lib/types";

const STATUSES: { value: AttendanceStatus; tone?: "good" | "attn" }[] = [
  { value: "present", tone: "good" },
  { value: "late", tone: "good" },
  { value: "absent", tone: "attn" },
  { value: "excused" },
];

function message(err: unknown) {
  return err instanceof ApiError ? err.message : "Something went wrong. Try again.";
}

function creditNote(r: RosterMark, status: AttendanceStatus | null): { text: string; attention: boolean } | null {
  if (!r.pays_with_credits) return null;
  if (r.owes_credit) return { text: "Came without a credit: owes a class", attention: true };
  const coming = status === "present" || status === "late";
  if (r.credits_left === 0 && !(r.status === "present" || r.status === "late")) {
    return { text: coming ? "No credits left: this class will be owed" : "No credits left", attention: true };
  }
  return { text: `Pays per class, ${r.credits_left} ${r.credits_left === 1 ? "credit" : "credits"} left`, attention: false };
}

/** The roster with four big buttons per student and one Save. */
export function MarkSheet({
  sessionId,
  roster,
  canMark,
  canFindStudents,
}: {
  sessionId: string;
  roster: RosterMark[];
  canMark: boolean;
  canFindStudents: boolean;
}) {
  const router = useRouter();
  // Only what's been tapped and not saved yet. Everything else shows the
  // saved mark, so a refreshed roster (a new drop-in, someone else's save)
  // is never hidden by stale local state.
  const [edits, setEdits] = useState<Record<string, AttendanceStatus>>({});
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  // The refresh runs as a transition so the taps are cleared in the same
  // paint as the saved marks arrive. Clearing them earlier would flash the
  // whole class back to "not marked" for a moment.
  const [refreshing, startRefresh] = useTransition();
  const busy = saving || refreshing;

  const statusOf = (r: RosterMark): AttendanceStatus | null => edits[r.student_id] ?? r.status;
  const changed = roster.filter((r) => edits[r.student_id] !== undefined && edits[r.student_id] !== r.status);
  const unmarked = roster.filter((r) => statusOf(r) === null).length;
  const came = roster.filter((r) => statusOf(r) === "present" || statusOf(r) === "late").length;

  useEffect(() => {
    if (changed.length === 0) return;
    const onBeforeUnload = (e: BeforeUnloadEvent) => {
      e.preventDefault();
      e.returnValue = "";
    };
    window.addEventListener("beforeunload", onBeforeUnload);
    return () => window.removeEventListener("beforeunload", onBeforeUnload);
  }, [changed.length]);

  function set(studentId: string, status: AttendanceStatus) {
    setDone(null);
    setEdits({ ...edits, [studentId]: status });
  }

  async function save() {
    setError(null);
    setSaving(true);
    try {
      await apiSend("PUT", `/sessions/${sessionId}/attendance`, {
        marks: changed.map((r) => ({ student_id: r.student_id, status: edits[r.student_id] })),
      });
      startRefresh(() => {
        router.refresh();
        setEdits({});
        setDone("Saved.");
      });
    } catch (err) {
      setError(message(err));
    } finally {
      setSaving(false);
    }
  }

  async function removeDropIn(studentId: string) {
    setError(null);
    try {
      await apiSend("DELETE", `/sessions/${sessionId}/drop-ins/${studentId}`);
      router.refresh();
    } catch (err) {
      setError(message(err));
    }
  }

  return (
    <section aria-labelledby="roster-title" className="panel flex flex-col gap-3 p-4 sm:p-6">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <h2 id="roster-title" className="h-section">
          {roster.length === 0 ? "Nobody in this class yet" : `${came} of ${roster.length} came`}
        </h2>
        {canMark && unmarked > 0 ? (
          <button
            type="button"
            className="btn btn-dark"
            onClick={() => {
              setDone(null);
              setEdits(Object.fromEntries(roster.map((r) => [r.student_id, statusOf(r) ?? "present"])));
            }}
          >
            {unmarked === roster.length ? "Everyone's here" : `Mark the other ${unmarked} present`}
          </button>
        ) : null}
      </div>

      <ul className="m-0 flex list-none flex-col gap-1.5 p-0" data-live>
        {roster.map((r) => {
          const status = statusOf(r);
          const note = creditNote(r, status);
          return (
            <li key={r.student_id} className="row flex flex-col gap-1.5 px-3 py-2.5 sm:flex-row sm:items-center sm:justify-between">
              <span className="min-w-0">
                <span className="block font-bold">
                  {r.student_name}
                  {r.drop_in ? <span className="tag tag-quiet ml-2">Drop-in</span> : null}
                </span>
                <span className="flex flex-wrap gap-x-3 text-[13px]">
                  {note ? <span className={note.attention ? "attn-text font-semibold" : "muted"}>{note.text}</span> : null}
                  {r.absences_in_a_row >= 2 ? (
                    <span className="attn-text font-semibold">Missed the last {r.absences_in_a_row}</span>
                  ) : null}
                </span>
              </span>
              <span className="flex items-center gap-2">
                <span className="marks min-w-0 flex-1 sm:w-[340px] sm:flex-none" role="group" aria-label={`Mark ${r.student_name}`}>
                  {STATUSES.map((s) => (
                    <button
                      key={s.value}
                      type="button"
                      data-tone={s.tone}
                      aria-pressed={status === s.value}
                      disabled={!canMark || busy}
                      onClick={() => set(r.student_id, s.value)}
                    >
                      {ATTENDANCE_LABEL[s.value]}
                    </button>
                  ))}
                </span>
                {r.drop_in && canMark ? (
                  <button type="button" className="btn btn-quiet" onClick={() => removeDropIn(r.student_id)} aria-label={`Take ${r.student_name} off this class`}>
                    Remove
                  </button>
                ) : null}
              </span>
            </li>
          );
        })}
      </ul>

      {canMark && canFindStudents ? <AddDropIn sessionId={sessionId} onList={roster.map((r) => r.student_id)} /> : null}

      {canMark ? (
        <div className="save-bar row flex flex-wrap items-center justify-between gap-3 p-3">
          <span className="min-w-0 text-sm font-semibold" role="status" aria-live="polite">
            {error ? (
              <span className="attn-text">{error}</span>
            ) : changed.length > 0 ? (
              <>
                <span className="tag tag-attn mr-2">Unsaved</span>
                <span>{changed.length === 1 ? "1 change — tap Save attendance" : `${changed.length} changes — tap Save attendance`}</span>
              </>
            ) : (
              (done ?? (unmarked > 0 ? `${unmarked} not marked yet` : "All marked"))
            )}
          </span>
          <button type="button" className="btn btn-primary" disabled={busy || changed.length === 0} onClick={save}>
            {busy ? "Saving…" : "Save attendance"}
          </button>
        </div>
      ) : null}
    </section>
  );
}

/** Add someone who isn't in the class, for this one meeting. */
function AddDropIn({ sessionId, onList }: { sessionId: string; onList: string[] }) {
  const router = useRouter();
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [settled, setSettled] = useState<{ q: string; items: StudentListItem[] } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const trimmed = query.trim();
  const searching = open && trimmed.length >= 2 && settled?.q !== trimmed;

  useEffect(() => {
    if (!open || trimmed.length < 2) return;
    let stale = false;
    const timer = setTimeout(async () => {
      try {
        const params = new URLSearchParams({ q: trimmed.slice(0, 80), limit: "8" });
        const page = await apiSend<Page<StudentListItem>>("GET", `/students?${params.toString()}`);
        if (!stale) setSettled({ q: trimmed, items: page.items.filter((s) => s.status !== "left") });
      } catch {
        if (!stale) setSettled({ q: trimmed, items: [] });
      }
    }, 250);
    return () => {
      stale = true;
      clearTimeout(timer);
    };
  }, [trimmed, open]);

  if (!open) {
    return (
      <button type="button" className="btn btn-ghost self-start" onClick={() => setOpen(true)}>
        Add a drop-in
      </button>
    );
  }

  async function add(studentId: string) {
    setError(null);
    setBusy(true);
    try {
      await apiSend("POST", `/sessions/${sessionId}/drop-ins`, { student_id: studentId });
      setQuery("");
      setSettled(null);
      setOpen(false);
      router.refresh();
    } catch (err) {
      setError(message(err));
    } finally {
      setBusy(false);
    }
  }

  const shown = trimmed.length >= 2 && settled?.q === trimmed ? settled.items : [];
  return (
    <div className="row flex flex-col gap-2 p-4">
      <label htmlFor="drop-in-search" className="field-label">
        Who dropped in?
      </label>
      <input
        id="drop-in-search"
        className="field"
        type="search"
        value={query}
        maxLength={80}
        placeholder="Name or phone number"
        autoComplete="off"
        onChange={(e) => setQuery(e.target.value)}
      />
      <p className="muted m-0 text-[13px]">They&apos;re marked present and one class credit is used.</p>
      {searching ? (
        <p className="muted m-0 text-sm">Searching…</p>
      ) : shown.length > 0 ? (
        <ul className="m-0 flex list-none flex-col gap-1 p-0" aria-label="Matching students">
          {shown.map((s) => (
            <li key={s.id}>
              <button type="button" className="btn btn-ghost w-full justify-between" disabled={busy || onList.includes(s.id)} onClick={() => add(s.id)}>
                <span>{s.name}</span>
                <span className="muted text-[13px] font-medium">{onList.includes(s.id) ? "Already on the list" : (s.branch_name ?? "")}</span>
              </button>
            </li>
          ))}
        </ul>
      ) : trimmed.length >= 2 ? (
        <p className="muted m-0 text-sm">No matching students found for &ldquo;{trimmed}&rdquo;. New people are added under Students first.</p>
      ) : null}
      {error ? (
        <p role="alert" className="field-error m-0">
          {error}
        </p>
      ) : null}
      <button type="button" className="btn btn-quiet self-start" onClick={() => setOpen(false)}>
        Cancel
      </button>
    </div>
  );
}

/** Was the teacher there, and who taught. */
export function TeacherCheckIn({
  sessionId,
  instructorId,
  instructorName,
  present,
  canMarkAny,
  team,
}: {
  sessionId: string;
  instructorId: string | null;
  instructorName: string | null;
  present: boolean | null;
  canMarkAny: boolean;
  team: { id: string; name: string }[];
}) {
  const router = useRouter();
  const [who, setWho] = useState(instructorId ?? "");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  async function mark(isPresent: boolean) {
    setError(null);
    setBusy(true);
    try {
      await apiSend("PUT", `/sessions/${sessionId}/teacher`, { present: isPresent, instructor_id: who || null });
      router.refresh();
    } catch (err) {
      setError(message(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="flex flex-wrap items-end justify-between gap-x-3 gap-y-2.5">
      <span className="min-w-0 flex-[1_1_180px]">
        <span className="caption block">Teacher</span>
        {canMarkAny && team.length > 0 ? (
          <>
            <label htmlFor="session-teacher" className="sr-only">
              Who taught
            </label>
            <select id="session-teacher" className="select w-full sm:w-auto" value={who} onChange={(e) => setWho(e.target.value)}>
              <option value="">Not decided</option>
              {team.map((t) => (
                <option key={t.id} value={t.id}>
                  {t.name}
                </option>
              ))}
            </select>
          </>
        ) : (
          <span className="font-bold">{instructorName ?? "Not decided"}</span>
        )}
      </span>
      {/* One control with two answers; the chosen one is filled in. */}
      <span className="flex flex-[1_1_220px] items-center gap-2 sm:flex-none" role="group" aria-label="Was the teacher here">
        <button
          type="button"
          className={`btn flex-1 sm:flex-none ${present === true ? "btn-primary" : "btn-ghost"}`}
          aria-pressed={present === true}
          disabled={busy}
          onClick={() => mark(true)}
        >
          {canMarkAny ? "Teacher was here" : "I'm here"}
        </button>
        {canMarkAny ? (
          <button
            type="button"
            className={`btn flex-1 sm:flex-none ${present === false ? "btn-dark" : "btn-ghost"}`}
            aria-pressed={present === false}
            disabled={busy}
            onClick={() => mark(false)}
          >
            Was absent
          </button>
        ) : null}
      </span>
      {error ? (
        <p role="alert" className="field-error m-0 w-full">
          {error}
        </p>
      ) : null}
    </div>
  );
}

/** Cancel this one meeting (with a reason), or bring it back. */
export function CancelClass({ sessionId, cancelled, name }: { sessionId: string; cancelled: boolean; name: string }) {
  const router = useRouter();
  const [reason, setReason] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  async function send(path: "cancel" | "restore", body: unknown) {
    setError(null);
    setBusy(true);
    try {
      await apiSend("POST", `/sessions/${sessionId}/${path}`, body);
      setReason("");
      router.refresh();
    } catch (err) {
      setError(message(err));
    } finally {
      setBusy(false);
    }
  }

  if (cancelled) {
    return (
      <div className="flex flex-wrap items-center gap-3">
        <button type="button" className="btn btn-dark" disabled={busy} onClick={() => send("restore", {})}>
          Bring this class back
        </button>
        {error ? (
          <span role="alert" className="field-error m-0">
            {error}
          </span>
        ) : null}
      </div>
    );
  }

  function submit(e: FormEvent) {
    e.preventDefault();
    if (!reason.trim()) return setError("Say why, for the record.");
    void send("cancel", { reason: reason.trim() });
  }

  return (
    <details className="panel disclosure">
      <summary className="flex min-h-[56px] items-center px-6 font-semibold">This class didn&apos;t happen</summary>
      <form onSubmit={submit} noValidate className="flex flex-col gap-3 px-6 pb-6">
        <p className="soft m-0 text-sm">Cancelling clears today&apos;s marks for {name} and gives back any class credits used.</p>
        <div>
          <label htmlFor="cancel-reason" className="field-label">
            Why
          </label>
          <input id="cancel-reason" className="field" maxLength={200} value={reason} placeholder="Teacher unwell" onChange={(e) => setReason(e.target.value)} />
        </div>
        <p role="alert" className="field-error m-0 min-h-[1.2em]">
          {error}
        </p>
        <button type="submit" className="btn btn-dark self-start" disabled={busy}>
          {busy ? "Cancelling…" : "Cancel this class"}
        </button>
      </form>
    </details>
  );
}

/** Book drop-in spots (with waitlist when full) for today or upcoming classes. */
export function BookingsPanel({
  sessionId,
  bookings,
  expected,
  capacity,
  dropInCapacity,
  canFindStudents,
}: {
  sessionId: string;
  bookings: SessionBooking[];
  expected: number;
  capacity: number | null;
  dropInCapacity: number | null;
  canFindStudents: boolean;
}) {
  const router = useRouter();
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<StudentListItem[]>([]);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const booked = bookings.filter((b) => b.status === "booked");
  const waitlisted = bookings.filter((b) => b.status === "waitlisted");
  const dropInClosed = dropInCapacity === 0;
  const spotsLeftByTotal = capacity !== null ? Math.max(0, capacity - expected) : null;
  const spotsLeftByCap = dropInCapacity !== null ? Math.max(0, dropInCapacity - booked.length) : null;
  const seatsLeft =
    spotsLeftByTotal !== null && spotsLeftByCap !== null
      ? Math.min(spotsLeftByTotal, spotsLeftByCap)
      : (spotsLeftByTotal ?? spotsLeftByCap);

  useEffect(() => {
    const q = query.trim();
    if (!open || q.length < 2) return;
    let stale = false;
    const timer = setTimeout(async () => {
      try {
        const params = new URLSearchParams({ q: q.slice(0, 80), limit: "8" });
        const page = await apiSend<Page<StudentListItem>>("GET", `/students?${params.toString()}`);
        if (!stale) setResults(page.items.filter((s) => s.status !== "left"));
      } catch {
        if (!stale) setResults([]);
      }
    }, 250);
    return () => {
      stale = true;
      clearTimeout(timer);
    };
  }, [query, open]);

  async function bookStudent(studentId: string) {
    setError(null);
    setNotice(null);
    setBusy(true);
    try {
      const res = await apiSend<BookingOutcome>("POST", `/sessions/${sessionId}/bookings`, {
        student_id: studentId,
        waitlist_if_full: true,
      });
      setNotice(
        res.booking.status === "waitlisted"
          ? `${res.booking.student_name} added to waitlist (#${res.booking.waitlist_position ?? waitlisted.length + 1}).`
          : `Spot confirmed for ${res.booking.student_name}.`,
      );
      setQuery("");
      setResults([]);
      setOpen(false);
      router.refresh();
    } catch (err) {
      setError(message(err));
    } finally {
      setBusy(false);
    }
  }

  async function cancelBooking(bookingId: string) {
    setError(null);
    setNotice(null);
    setBusy(true);
    try {
      const res = await apiSend<CancelBookingOutcome>("DELETE", `/bookings/${bookingId}`);
      if (res.promoted_student_name) {
        setNotice(`Spot vacated — ${res.promoted_student_name} moved from the waitlist.`);
      } else {
        setNotice("Booking cancelled.");
      }
      router.refresh();
    } catch (err) {
      setError(message(err));
    } finally {
      setBusy(false);
    }
  }

  const alreadyIds = new Set(bookings.map((b) => b.student_id));
  const shown = query.trim().length >= 2 ? results : [];

  return (
    <section aria-labelledby="bookings-title" className="panel flex flex-col gap-3 p-4 sm:p-6">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h2 id="bookings-title" className="h-section">
            Bookings & waitlist
          </h2>
          <p className="muted m-0 mt-0.5 text-sm">
            {dropInClosed
              ? "Drop-ins are disabled for this class."
              : seatsLeft !== null
                ? seatsLeft === 0
                  ? "Class is full — new bookings join the waitlist."
                  : `${seatsLeft} drop-in ${seatsLeft === 1 ? "spot" : "spots"} left.`
                : "No limit on drop-in spots."}
          </p>
        </div>
        {canFindStudents && !dropInClosed && !open ? (
          <button type="button" className="btn btn-ghost" onClick={() => setOpen(true)}>
            {seatsLeft === 0 ? "Join waitlist" : "Book a spot"}
          </button>
        ) : null}
      </div>

      {notice ? (
        <p role="status" className="accent-text m-0 text-sm font-semibold">
          {notice}
        </p>
      ) : null}

      {bookings.length > 0 ? (
        <ul className="m-0 flex list-none flex-col gap-1.5 p-0" aria-label="Bookings">
          {bookings.map((b) => (
            <li key={b.id} className="row flex flex-wrap items-center justify-between gap-2 px-3 py-2.5">
              <span className="min-w-0">
                <span className="font-bold">{b.student_name}</span>
                {b.status === "waitlisted" ? (
                  <span className="tag tag-attn ml-2">Waitlist #{b.waitlist_position}</span>
                ) : (
                  <span className="tag tag-good ml-2">Confirmed</span>
                )}
                <span className={b.credits_left === 0 ? "attn-text ml-2 text-[13px] font-semibold" : "muted ml-2 text-[13px]"}>
                  {b.credits_left} {b.credits_left === 1 ? "credit" : "credits"}
                </span>
              </span>
              <button type="button" className="btn btn-quiet" disabled={busy} onClick={() => cancelBooking(b.id)}>
                Cancel
              </button>
            </li>
          ))}
        </ul>
      ) : null}

      {open ? (
        <div className="row flex flex-col gap-2 p-4">
          <label htmlFor="booking-search" className="field-label">
            Book which student?
          </label>
          <input
            id="booking-search"
            className="field"
            type="search"
            value={query}
            maxLength={80}
            placeholder="Name or phone number"
            autoComplete="off"
            onChange={(e) => setQuery(e.target.value)}
          />
          {shown.length > 0 ? (
            <ul className="m-0 flex list-none flex-col gap-1 p-0" aria-label="Matching students">
              {shown.map((s) => (
                <li key={s.id}>
                  <button
                    type="button"
                    className="btn btn-ghost w-full justify-between"
                    disabled={busy || alreadyIds.has(s.id)}
                    onClick={() => bookStudent(s.id)}
                  >
                    <span>{s.name}</span>
                    <span className="muted text-[13px] font-medium">
                      {alreadyIds.has(s.id) ? "Already booked" : seatsLeft === 0 ? "Add to waitlist" : (s.branch_name ?? "Book spot")}
                    </span>
                  </button>
                </li>
              ))}
            </ul>
          ) : query.trim().length >= 2 ? (
            <p className="muted m-0 text-sm">No matching students found.</p>
          ) : null}
          <button type="button" className="btn btn-quiet self-start" onClick={() => setOpen(false)}>
            Close
          </button>
        </div>
      ) : null}

      {error ? (
        <p role="alert" className="field-error m-0">
          {error}
        </p>
      ) : null}
    </section>
  );
}

/** Prospective leads scheduled for a trial class in this meeting. */
export function TrialProspectsPanel({
  sessionId,
  trials,
  canMark,
  isFuture,
}: {
  sessionId: string;
  trials: SessionTrial[];
  canMark: boolean;
  isFuture: boolean;
}) {
  const router = useRouter();
  const [override, setOverride] = useState<{ base: SessionTrial[]; items: SessionTrial[] } | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [, startTransition] = useTransition();

  const items = override?.base === trials ? override.items : trials;
  if (items.length === 0) return null;

  async function markTrial(leadId: string, outcome: "attended" | "no_show") {
    setBusyId(leadId);
    setError(null);
    try {
      const updated = await apiSend<SessionDetail>("PUT", `/sessions/${sessionId}/trials/${leadId}`, { outcome });
      if (updated.trials) setOverride({ base: trials, items: updated.trials });
      startTransition(() => router.refresh());
    } catch (err) {
      setError(message(err));
    } finally {
      setBusyId(null);
    }
  }

  return (
    <section aria-labelledby="trials-title" className="panel flex flex-col gap-3 p-4 sm:p-6">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h2 id="trials-title" className="h-section">
            Trial prospects
          </h2>
          <p className="muted m-0 mt-0.5 text-sm">
            {isFuture
              ? "Prospective students scheduled for this trial session. Attendance opens on class day."
              : "Marking a trial as attended automatically advances their lead to Trial Attended."}
          </p>
        </div>
      </div>

      <ul className="m-0 flex list-none flex-col gap-1.5 p-0" aria-label="Trial prospects">
        {items.map((t) => (
          <li key={t.lead_id} className="row flex flex-wrap items-center justify-between gap-2 px-3 py-2.5">
            <span className="min-w-0">
              <span className="font-bold">{t.name}</span>
              <span
                className={`tag ml-2 ${
                  t.trial_outcome === "attended"
                    ? "tag-good"
                    : t.trial_outcome === "no_show"
                      ? "tag-attn"
                      : "tag-quiet"
                }`}
              >
                {t.trial_outcome === "attended"
                  ? "Attended"
                  : t.trial_outcome === "no_show"
                    ? "No-show"
                    : "Pending"}
              </span>
              {t.interested_style || t.phone ? (
                <span className="muted ml-2 text-[13px]">
                  {[t.interested_style, t.phone ? formatPhone(t.phone) : null].filter(Boolean).join(" · ")}
                </span>
              ) : null}
            </span>
            {canMark && !isFuture ? (
              <div className="flex flex-wrap gap-1.5">
                <button
                  type="button"
                  className={t.trial_outcome === "attended" ? "btn btn-primary min-h-[40px] text-sm" : "btn btn-quiet min-h-[40px] text-sm"}
                  disabled={busyId === t.lead_id}
                  onClick={() => void markTrial(t.lead_id, "attended")}
                >
                  Attended
                </button>
                <button
                  type="button"
                  className={t.trial_outcome === "no_show" ? "btn btn-dark min-h-[40px] text-sm" : "btn btn-quiet min-h-[40px] text-sm"}
                  disabled={busyId === t.lead_id}
                  onClick={() => void markTrial(t.lead_id, "no_show")}
                >
                  No-show
                </button>
              </div>
            ) : null}
          </li>
        ))}
      </ul>

      {error ? (
        <p role="alert" className="field-error m-0">
          {error}
        </p>
      ) : null}
    </section>
  );
}

/** Reschedule one meeting's date, time, room or teacher without changing the weekly schedule. */
export function RescheduleSession({
  sessionId,
  today,
  onDate,
  startsAt,
  endsAt,
  roomId,
  instructorId,
  hasMarks,
  rooms,
  team,
}: {
  sessionId: string;
  today: string;
  onDate: string;
  startsAt: string;
  endsAt: string;
  roomId: string | null;
  instructorId: string | null;
  hasMarks: boolean;
  rooms: { id: string; name: string }[];
  team: { id: string; name: string }[];
}) {
  const router = useRouter();
  const [date, setDate] = useState(onDate);
  const [from, setFrom] = useState(startsAt);
  const [to, setTo] = useState(endsAt);
  const [room, setRoom] = useState(roomId ?? "");
  const [teacher, setTeacher] = useState(instructorId ?? "");
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);
  const [busy, setBusy] = useState(false);

  async function submit(e: FormEvent) {
    e.preventDefault();
    setError(null);
    setSaved(false);
    setBusy(true);
    try {
      await apiSend<SessionDetail>("PUT", `/sessions/${sessionId}`, {
        on_date: date,
        starts_at: from,
        ends_at: to,
        room_id: room || null,
        instructor_id: team.length > 0 ? teacher || null : instructorId,
      });
      setSaved(true);
      router.refresh();
    } catch (err) {
      setError(message(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <details className="panel disclosure">
      <summary className="flex min-h-[56px] items-center px-6 font-semibold">Move this meeting or change room</summary>
      <form onSubmit={submit} noValidate className="flex flex-col gap-3 px-6 pb-6">
        <p className="soft m-0 text-sm">
          {hasMarks
            ? "Attendance has already been marked, so only the room or teacher can be changed."
            : "Changes apply to this meeting only. The rest of the weekly schedule stays as is."}
        </p>
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
          <div>
            <label htmlFor="resched-date" className="field-label">
              Date
            </label>
            <input
              id="resched-date"
              type="date"
              className="field"
              value={date}
              disabled={hasMarks}
              min={addDays(today, -90)}
              max={addDays(today, 90)}
              onChange={(e) => setDate(e.target.value)}
            />
          </div>
          <div>
            <label htmlFor="resched-from" className="field-label">
              From
            </label>
            <input
              id="resched-from"
              type="time"
              step={300}
              className="field"
              value={from}
              disabled={hasMarks}
              onChange={(e) => setFrom(e.target.value)}
            />
          </div>
          <div>
            <label htmlFor="resched-to" className="field-label">
              To
            </label>
            <input
              id="resched-to"
              type="time"
              step={300}
              className="field"
              value={to}
              disabled={hasMarks}
              onChange={(e) => setTo(e.target.value)}
            />
          </div>
        </div>
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <div>
            <label htmlFor="resched-room" className="field-label">
              Room
            </label>
            <select id="resched-room" className="select w-full" style={{ minHeight: 50 }} value={room} onChange={(e) => setRoom(e.target.value)}>
              <option value="">No room</option>
              {rooms.map((r) => (
                <option key={r.id} value={r.id}>
                  {r.name}
                </option>
              ))}
            </select>
          </div>
          {team.length > 0 ? (
            <div>
              <label htmlFor="resched-teacher" className="field-label">
                Teacher
              </label>
              <select id="resched-teacher" className="select w-full" style={{ minHeight: 50 }} value={teacher} onChange={(e) => setTeacher(e.target.value)}>
                <option value="">Not decided</option>
                {team.map((t) => (
                  <option key={t.id} value={t.id}>
                    {t.name}
                  </option>
                ))}
              </select>
            </div>
          ) : null}
        </div>
        <p role="alert" className="field-error m-0 min-h-[1.2em]">
          {error}
        </p>
        <p role="status" className="accent-text m-0 text-sm font-semibold empty:hidden">
          {saved ? "Meeting updated." : ""}
        </p>
        <button type="submit" className="btn btn-primary self-start" disabled={busy}>
          {busy ? "Saving…" : "Save change"}
        </button>
      </form>
    </details>
  );
}
