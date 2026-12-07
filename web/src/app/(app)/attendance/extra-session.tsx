"use client";

import Link from "next/link";
import { useRouter } from "next/navigation";
import { useState, type FormEvent } from "react";

import { ApiError, apiSend } from "@/lib/api-client";
import { addDays } from "@/lib/format";
import type { SessionDetail } from "@/lib/types";

type BatchOption = { id: string; name: string; branch_id: string; room_id: string | null; instructor_id: string | null };
type RoomOption = { id: string; name: string; branch_id: string };
type StaffOption = { id: string; name: string };

/** Add a one-off extra meeting without editing weekly timetable slots. */
export function AddExtraSession({
  defaultDate,
  today,
  batches,
  rooms,
  team,
}: {
  defaultDate: string;
  today: string;
  batches: BatchOption[];
  rooms: RoomOption[];
  team: StaffOption[];
}) {
  const router = useRouter();
  const first = batches[0];
  const [batchId, setBatchId] = useState(first?.id ?? "");
  const [onDate, setOnDate] = useState(defaultDate);
  const [startsAt, setStartsAt] = useState("17:00");
  const [endsAt, setEndsAt] = useState("18:00");
  const [roomId, setRoomId] = useState(first?.room_id ?? "");
  const [instructorId, setInstructorId] = useState(first?.instructor_id ?? "");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const selectedBatch = batches.find((b) => b.id === batchId);
  const branchRooms = rooms.filter((r) => !selectedBatch || r.branch_id === selectedBatch.branch_id);

  function selectBatch(nextId: string) {
    setBatchId(nextId);
    const next = batches.find((b) => b.id === nextId);
    if (next) {
      setRoomId(next.room_id ?? "");
      setInstructorId(next.instructor_id ?? "");
    }
  }

  async function submit(e: FormEvent) {
    e.preventDefault();
    setError(null);
    if (!batchId) return setError("Choose a class.");
    if (!onDate) return setError("Choose the date.");
    setBusy(true);
    try {
      const created = await apiSend<SessionDetail>("POST", "/sessions", {
        batch_id: batchId,
        on_date: onDate,
        starts_at: startsAt,
        ends_at: endsAt,
        room_id: roomId || null,
        instructor_id: team.length > 0 ? instructorId || null : selectedBatch?.instructor_id ?? null,
      });
      router.push(`/attendance/${created.id}`);
      router.refresh();
    } catch (err) {
      setError(err instanceof ApiError ? err.message : "Something went wrong. Try again.");
    } finally {
      setBusy(false);
    }
  }

  return (
    <details className="panel disclosure">
      <summary className="flex min-h-[56px] items-center px-6 font-semibold">Add a one-off extra class</summary>
      <form onSubmit={submit} noValidate className="flex flex-col gap-3 px-6 pb-6">
        <p className="soft m-0 text-sm">
          Schedules a single extra session for one date. For a recurring weekly class,{" "}
          <Link href="/classes/new" className="underline">
            create it in Classes
          </Link>
          .
        </p>
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <div>
            <label htmlFor="extra-batch" className="field-label">
              Class
            </label>
            <select id="extra-batch" className="select w-full" style={{ minHeight: 50 }} value={batchId} onChange={(e) => selectBatch(e.target.value)}>
              {batches.map((b) => (
                <option key={b.id} value={b.id}>
                  {b.name}
                </option>
              ))}
            </select>
          </div>
          <div>
            <label htmlFor="extra-date" className="field-label">
              Date
            </label>
            <input
              id="extra-date"
              type="date"
              className="field"
              value={onDate}
              min={addDays(today, -90)}
              max={addDays(today, 90)}
              onChange={(e) => setOnDate(e.target.value)}
            />
          </div>
        </div>
        <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
          <div>
            <label htmlFor="extra-from" className="field-label">
              From
            </label>
            <input id="extra-from" type="time" step={300} className="field" value={startsAt} onChange={(e) => setStartsAt(e.target.value)} />
          </div>
          <div>
            <label htmlFor="extra-to" className="field-label">
              To
            </label>
            <input id="extra-to" type="time" step={300} className="field" value={endsAt} onChange={(e) => setEndsAt(e.target.value)} />
          </div>
          <div>
            <label htmlFor="extra-room" className="field-label">
              Room
            </label>
            <select id="extra-room" className="select w-full" style={{ minHeight: 50 }} value={roomId} onChange={(e) => setRoomId(e.target.value)}>
              <option value="">No room</option>
              {branchRooms.map((r) => (
                <option key={r.id} value={r.id}>
                  {r.name}
                </option>
              ))}
            </select>
          </div>
          {team.length > 0 ? (
            <div>
              <label htmlFor="extra-teacher" className="field-label">
                Teacher
              </label>
              <select id="extra-teacher" className="select w-full" style={{ minHeight: 50 }} value={instructorId} onChange={(e) => setInstructorId(e.target.value)}>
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
        <button type="submit" className="btn btn-primary self-start" disabled={busy}>
          {busy ? "Scheduling…" : "Add extra class"}
        </button>
      </form>
    </details>
  );
}
