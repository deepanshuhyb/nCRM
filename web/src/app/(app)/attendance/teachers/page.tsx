import type { Metadata } from "next";
import Link from "next/link";

import { Page, PageHeader, Stat } from "@/components/ui";
import { getMe, getSummary, getTeacherSummary, listBranches, listTeacherLeaves } from "@/lib/api-server";

import { TeacherFiltersBar, TeacherLeavesPanel } from "./teachers-client";

export const metadata: Metadata = { title: "Teacher Attendance" };

export default async function TeacherAttendancePage({ searchParams }: PageProps<"/attendance/teachers">) {
  const sp = await searchParams;
  const from = typeof sp.from === "string" && /^\d{4}-\d{2}-\d{2}$/.test(sp.from) ? sp.from : undefined;
  const to = typeof sp.to === "string" && /^\d{4}-\d{2}-\d{2}$/.test(sp.to) ? sp.to : undefined;
  const branchParam = typeof sp.branch === "string" ? sp.branch : undefined;

  const [me, summary, branches] = await Promise.all([getMe(), getSummary(), listBranches()]);
  const studio = me.studio!;
  const can = new Set(studio.capabilities);
  const canMarkAny = can.has("mark_any_attendance");
  const branch = branches.find((b) => b.id === branchParam);

  const [teacherSummary, leaves] = await Promise.all([
    getTeacherSummary({ from, to, branchId: branch?.id }),
    listTeacherLeaves({ from, to }),
  ]);

  const totalTaught = teacherSummary.instructors.reduce((n, i) => n + i.taught_count, 0);
  const totalScheduled = teacherSummary.instructors.reduce((n, i) => n + i.scheduled_sessions, 0);
  const totalAbsent = teacherSummary.instructors.reduce((n, i) => n + i.absent_count, 0);
  const totalLeaves = teacherSummary.instructors.reduce((n, i) => n + i.leave_days, 0);

  return (
    <Page>
      <PageHeader
        title={<h1 className="h-page">Teacher Attendance</h1>}
        lead="Track how many classes and days each instructor attended, substituted, or took leave."
      >
        <nav aria-label="Attendance views" className="segmented max-w-full flex-wrap">
          <Link href="/attendance">Student attendance</Link>
          <Link href="/attendance/teachers" aria-current="page">
            Teacher attendance
          </Link>
        </nav>
      </PageHeader>

      <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
        <Stat label="Instructors" value={teacherSummary.instructors.length} note="Active teaching roster" />
        <Stat label="Classes taught" value={totalTaught} note={`Of ${totalScheduled} scheduled`} />
        <Stat label="Absent / missed" value={totalAbsent} note="Marked away by staff" />
        <Stat label="Leave days" value={totalLeaves} note="Reported in range" />
      </div>

      <TeacherFiltersBar
        from={teacherSummary.from}
        to={teacherSummary.to}
        today={summary.today}
        branches={branches}
        branchId={branch?.id}
      />

      <section aria-labelledby="teacher-table-title" className="panel flex flex-col gap-3 p-5 sm:p-6">
        <h2 id="teacher-table-title" className="h-section m-0">
          Instructor attendance log
        </h2>
        {teacherSummary.instructors.length === 0 ? (
          <p className="soft m-0 text-sm">No instructors or scheduled teaching sessions matched these filters.</p>
        ) : (
          <ul className="m-0 flex list-none flex-col gap-2 p-0">
            {teacherSummary.instructors.map((row) => (
              <li key={row.staff_id} className="row flex flex-col gap-3 p-4">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="font-bold">{row.staff_name}</span>
                    {row.staff_id === studio.staff_id ? <span className="tag tag-quiet">You</span> : null}
                    <span className="muted text-sm">{row.branch_name ?? "All branches"}</span>
                  </div>
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="tag tag-good">{row.taught_count} taught</span>
                    {row.absent_count > 0 ? (
                      <span className="tag tag-attn">{row.absent_count} absent</span>
                    ) : null}
                    {row.leave_days > 0 ? (
                      <span className="tag tag-quiet">{row.leave_days} leave {row.leave_days === 1 ? "day" : "days"}</span>
                    ) : null}
                  </div>
                </div>
                <div className="grid grid-cols-2 gap-2 text-sm sm:grid-cols-5">
                  <div>
                    <span className="muted block text-xs">Days taught</span>
                    <span className="font-semibold tabular-nums">{row.distinct_days_taught}</span>
                  </div>
                  <div>
                    <span className="muted block text-xs">Scheduled</span>
                    <span className="font-semibold tabular-nums">{row.scheduled_sessions}</span>
                  </div>
                  <div>
                    <span className="muted block text-xs">Substituted in</span>
                    <span className="font-semibold tabular-nums">{row.substituted_in_count}</span>
                  </div>
                  <div>
                    <span className="muted block text-xs">Unmarked</span>
                    <span className="font-semibold tabular-nums">{row.unmarked_count}</span>
                  </div>
                  <div>
                    <span className="muted block text-xs">Leave days</span>
                    <span className="font-semibold tabular-nums">{row.leave_days}</span>
                  </div>
                </div>
              </li>
            ))}
          </ul>
        )}
      </section>

      <TeacherLeavesPanel
        initialLeaves={leaves}
        instructors={teacherSummary.instructors}
        canMarkAny={canMarkAny}
        selfStaffId={studio.staff_id}
        defaultDate={summary.today}
      />
    </Page>
  );
}
