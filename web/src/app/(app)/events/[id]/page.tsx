import type { Metadata } from "next";
import Link from "next/link";

import { Page, PageHeader, Stat } from "@/components/ui";
import { getEvent, getMe, listStudents } from "@/lib/api-server";
import { formatDate, formatRupees } from "@/lib/format";

import { RegisterStudentForm, RegStatusButtons } from "../events-client";

export const metadata: Metadata = { title: "Event details" };

export default async function EventDetailPage({ params }: { params: Promise<{ id: string }> }) {
  const me = await getMe();
  const can = new Set(me.studio!.capabilities);
  const canManageStudents = can.has("manage_students");
  const { id } = await params;

  const [detail, studentPage] = await Promise.all([
    getEvent(id),
    canManageStudents ? listStudents({ status: "active", limit: 100 }) : Promise.resolve(null),
  ]);

  const regs = detail.registrations ?? [];

  return (
    <Page>
      <PageHeader
        back={{ href: "/events", label: "All events" }}
        title={<h1 className="h-page">{detail.title}</h1>}
        lead={`${formatDate(detail.event_date)} · ${detail.starts_at}–${detail.ends_at} · ${detail.branch_name}`}
      />
      <div className="grid grid-cols-2 gap-3 sm:grid-cols-3">
        <Stat
          label="Registered"
          value={detail.registered_count}
          note={detail.capacity !== null ? `of ${detail.capacity} spots` : "Open capacity"}
        />
        <Stat label="Entry fee" value={detail.fee_paise > 0 ? formatRupees(detail.fee_paise) : "Free"} note={detail.fee_paise > 0 ? "Added to student ledger" : "No fee charge"} />
      </div>
      {detail.description ? (
        <section className="panel p-5 sm:p-6">
          <p className="m-0 whitespace-pre-line">{detail.description}</p>
        </section>
      ) : null}
      {canManageStudents ? (
        <section className="panel flex flex-col gap-4 p-5 sm:p-6">
          <h2 className="h-section">Registrations</h2>
          {studentPage ? (
            <RegisterStudentForm
              eventId={detail.id}
              students={studentPage.items.map((s) => ({ id: s.id, name: s.name }))}
              alreadyIds={regs.map((r) => r.student_id)}
            />
          ) : null}
          {regs.length === 0 ? (
            <p className="soft m-0">No students registered yet.</p>
          ) : (
            <ul className="m-0 flex list-none flex-col gap-2 p-0">
              {regs.map((r) => (
                <li key={r.id} className="row flex flex-wrap items-center justify-between gap-3 p-3.5">
                  <div>
                    <Link href={`/students/${r.student_id}`} className="font-bold">
                      {r.student_name}
                    </Link>
                    <span className={`ml-2 tag ${r.status === "attended" ? "tag-good" : r.status === "cancelled" ? "tag-attn" : "tag-quiet"}`}>
                      {r.status}
                    </span>
                  </div>
                  <RegStatusButtons eventId={detail.id} regId={r.id} current={r.status} />
                </li>
              ))}
            </ul>
          )}
        </section>
      ) : null}
    </Page>
  );
}
