import type { Metadata } from "next";
import Link from "next/link";

import { Travels } from "@/components/travel";
import { Page, PageHeader } from "@/components/ui";
import { getMe, getSession, getSummary, listRooms, listStaff } from "@/lib/api-server";
import { formatDay } from "@/lib/format";

import {
  BookingsPanel,
  CancelClass,
  MarkSheet,
  RescheduleSession,
  TeacherCheckIn,
  TrialProspectsPanel,
} from "./mark-sheet";

export const metadata: Metadata = { title: "Attendance" };

export default async function SessionPage({ params }: PageProps<"/attendance/[id]">) {
  const { id } = await params;
  const [me, session, summary] = await Promise.all([getMe(), getSession(id), getSummary()]);
  const studio = me.studio!;
  const can = new Set(studio.capabilities);
  const markAny = can.has("mark_any_attendance");
  const [team, rooms] = await Promise.all([
    markAny && can.has("manage_staff") ? listStaff() : Promise.resolve([]),
    markAny ? listRooms() : Promise.resolve([]),
  ]);
  const cancelled = session.status === "cancelled";
  const isFuture = session.on_date > summary.today;
  const backHref = session.on_date === summary.today ? "/attendance" : `/attendance?date=${session.on_date}`;
  const branchRooms = rooms.filter((r) => (r.active || r.id === session.room_id) && r.branch_id === session.branch_id);
  const activeTeam = team.filter((t) => t.active || t.id === session.instructor_id).map((t) => ({ id: t.id, name: t.name }));

  return (
    <Page narrow>
      <PageHeader
        back={{ href: backHref, label: session.on_date === summary.today ? "Today" : formatDay(session.on_date) }}
        title={
          <Travels kind="session" id={session.id}>
            <h1 className="h-page">{session.batch_name}</h1>
          </Travels>
        }
        lead={
          <>
            {formatDay(session.on_date)}, {session.starts_at}–{session.ends_at} · {[session.branch_name, session.room_name].filter(Boolean).join(" · ")} ·{" "}
            <Link href={`/classes/${session.batch_id}`}>Class page</Link>
          </>
        }
      >
        {session.manual ? <span className="tag tag-quiet">Adjusted</span> : null}
        {cancelled ? <span className="tag tag-attn">Cancelled</span> : null}
      </PageHeader>

      {cancelled && session.cancel_reason ? <p className="attn-text m-0 font-semibold">Reason: {session.cancel_reason}</p> : null}

      {!cancelled && !isFuture && session.can_mark ? (
        <section aria-label="Teacher" className="panel p-3 sm:p-4">
          <TeacherCheckIn
            sessionId={session.id}
            instructorId={session.instructor_id}
            instructorName={session.instructor_id === studio.staff_id ? "You" : session.instructor_name}
            present={session.teacher_present}
            canMarkAny={markAny}
            team={activeTeam}
          />
        </section>
      ) : null}

      {!cancelled && session.on_date >= summary.today && markAny && session.bookings ? (
        <BookingsPanel
          sessionId={session.id}
          bookings={session.bookings}
          expected={session.expected}
          capacity={session.capacity}
          dropInCapacity={session.drop_in_capacity}
          canFindStudents={can.has("manage_students")}
        />
      ) : null}

      {!cancelled && session.trials && session.trials.length > 0 ? (
        <TrialProspectsPanel
          sessionId={session.id}
          trials={session.trials}
          canMark={session.can_mark}
          isFuture={isFuture}
        />
      ) : null}

      {session.roster === null ? (
        <section className="panel p-6">
          <p className="m-0 font-semibold">
            {session.expected} {session.expected === 1 ? "student is" : "students are"} expected
            {!isFuture ? `, ${session.came} came` : ""}. The class&apos;s teacher and the front desk mark attendance.
          </p>
        </section>
      ) : cancelled ? (
        <section className="panel p-6">
          <p className="m-0 font-semibold">This class didn&apos;t happen, so there&apos;s nothing to mark.</p>
        </section>
      ) : isFuture ? (
        <section aria-labelledby="expected-title" className="panel flex flex-col gap-3 p-4 sm:p-6">
          <h2 id="expected-title" className="h-section">
            {session.roster.length === 0 ? "Nobody expected yet" : `${session.roster.length} expected`}
          </h2>
          <p className="soft m-0 text-sm">Attendance opens on {formatDay(session.on_date)}.</p>
          {session.roster.length > 0 ? (
            <ul className="m-0 flex list-none flex-col gap-1.5 p-0">
              {session.roster.map((r) => (
                <li key={r.student_id} className="row flex items-center justify-between gap-2 px-3 py-2.5">
                  <span className="font-bold">
                    {r.student_name}
                    {r.drop_in ? <span className="tag tag-quiet ml-2">Booked guest</span> : null}
                  </span>
                  {r.pays_with_credits ? (
                    <span className={r.credits_left === 0 ? "attn-text text-[13px] font-semibold" : "muted text-[13px]"}>
                      {r.credits_left} {r.credits_left === 1 ? "credit" : "credits"} left
                    </span>
                  ) : null}
                </li>
              ))}
            </ul>
          ) : null}
        </section>
      ) : (
        <MarkSheet sessionId={session.id} roster={session.roster} canMark={session.can_mark} canFindStudents={can.has("manage_students")} />
      )}

      {!cancelled && markAny ? (
        <RescheduleSession
          sessionId={session.id}
          today={summary.today}
          onDate={session.on_date}
          startsAt={session.starts_at}
          endsAt={session.ends_at}
          roomId={session.room_id}
          instructorId={session.instructor_id}
          hasMarks={session.has_marks}
          rooms={branchRooms.map((r) => ({ id: r.id, name: r.name }))}
          team={activeTeam}
        />
      ) : null}

      {markAny ? <CancelClass sessionId={session.id} cancelled={cancelled} name={session.batch_name} /> : null}
    </Page>
  );
}
