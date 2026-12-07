import type { Metadata } from "next";
import Link from "next/link";

import { Page, PageHeader } from "@/components/ui";
import { getMe, getSummary, listBranches, listEvents } from "@/lib/api-server";
import { formatDate, formatRupees } from "@/lib/format";

import { NewEventForm } from "./events-client";

export const metadata: Metadata = { title: "Events & workshops" };

export default async function EventsPage() {
  const me = await getMe();
  const can = new Set(me.studio!.capabilities);
  const canManageClasses = can.has("manage_classes");
  const [events, branches, summary] = await Promise.all([
    listEvents(),
    canManageClasses ? listBranches() : Promise.resolve([]),
    getSummary(),
  ]);

  return (
    <Page>
      <PageHeader
        title={<h1 className="h-page">Events &amp; workshops</h1>}
        lead="Showcases, recitals, and intensive workshops."
      />
      {canManageClasses && branches.length > 0 ? <NewEventForm branches={branches} today={summary.today} /> : null}
      <section className="panel flex flex-col gap-3 p-5 sm:p-6">
        {events.length === 0 ? (
          <p className="soft m-0">No active events yet.</p>
        ) : (
          <ul className="m-0 flex list-none flex-col gap-2 p-0">
            {events.map((ev) => (
              <li key={ev.id} className="row flex flex-wrap items-center justify-between gap-3 p-4">
                <div className="min-w-0 flex-1">
                  <Link href={`/events/${ev.id}`} className="stretch block font-bold">
                    {ev.title}
                  </Link>
                  <p className="muted m-0 mt-0.5 text-sm">
                    {formatDate(ev.event_date)} · {ev.starts_at}–{ev.ends_at} · {ev.branch_name}
                  </p>
                </div>
                <div className="flex flex-wrap items-center gap-2">
                  <span className="tag tag-quiet">
                    {ev.registered_count}
                    {ev.capacity !== null ? ` / ${ev.capacity}` : ""} registered
                  </span>
                  <span className="font-bold tabular-nums">
                    {ev.fee_paise > 0 ? formatRupees(ev.fee_paise) : "Free"}
                  </span>
                </div>
              </li>
            ))}
          </ul>
        )}
      </section>
    </Page>
  );
}
