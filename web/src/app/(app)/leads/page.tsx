import type { Metadata } from "next";
import Link from "next/link";

import { NotAllowed } from "@/components/not-allowed";
import { Page, PageHeader, Stat } from "@/components/ui";
import { getMe, getStudio, listBranches, listLeads } from "@/lib/api-server";
import { formatPhone } from "@/lib/format";
import { filterLeads, type LeadTab } from "@/lib/leads-filter";
import { LEAD_SOURCE_LABEL, LEAD_STATUS_LABEL } from "@/lib/types";

import { LeadRowActions, NewLeadForm, PublicInquiryCard } from "./leads-client";

export const metadata: Metadata = { title: "Leads" };

const TABS: { value: LeadTab; label: string }[] = [
  { value: "open", label: "Open" },
  { value: "converted", label: "Converted" },
  { value: "lost", label: "Lost" },
  { value: "all", label: "All" },
];

export default async function LeadsPage({ searchParams }: PageProps<"/leads">) {
  const me = await getMe();
  const can = new Set(me.studio!.capabilities);
  if (!can.has("manage_students")) return <NotAllowed what="leads" />;

  const params = await searchParams;
  const q = typeof params.q === "string" ? params.q.trim().slice(0, 80) : "";
  const rawTab = typeof params.status === "string" ? params.status : "open";
  const statusTab: LeadTab = TABS.some((t) => t.value === rawTab) ? (rawTab as LeadTab) : "open";
  const branchParam = typeof params.branch === "string" ? params.branch : undefined;

  const [leads, branches, studio] = await Promise.all([listLeads(), listBranches(), getStudio()]);
  const branch = branches.find((b) => b.id === branchParam);
  const filtered = filterLeads({ leads, statusTab, branchId: branch?.id, q });

  const activeCount = leads.filter((l) => l.status !== "converted" && l.status !== "lost").length;
  const convertedCount = leads.filter((l) => l.status === "converted").length;

  const href = (next: { status?: LeadTab; branch?: string | null; q?: string }) => {
    const sp = new URLSearchParams();
    const s = next.status ?? statusTab;
    if (s !== "open") sp.set("status", s);
    const b = next.branch === undefined ? branch?.id : next.branch;
    if (b) sp.set("branch", b);
    const nextQ = next.q !== undefined ? next.q : q;
    if (nextQ) sp.set("q", nextQ);
    const qs = sp.toString();
    return `/leads${qs ? `?${qs}` : ""}`;
  };

  return (
    <Page>
      <PageHeader
        title={<h1 className="h-page">Leads</h1>}
        lead="Inquiries from your website form, Instagram, Meta Lead Ads, and walk-ins."
      >
        <a href="/api/integrations/sheets?dataset=leads" download className="btn btn-ghost text-sm">
          Export leads CSV
        </a>
      </PageHeader>
      <div className="grid grid-cols-2 gap-3 sm:grid-cols-3">
        <Stat label="Open inquiries" value={activeCount} note="Waiting for trial or join" />
        <Stat label="Converted" value={convertedCount} note="Became active students" />
      </div>
      <PublicInquiryCard slug={studio.slug} />
      <NewLeadForm branches={branches} />

      <div className="flex flex-wrap items-center gap-3">
        <form action="/leads" method="get" role="search" className="flex min-w-[240px] flex-1 gap-2">
          <label htmlFor="lead-search" className="sr-only">
            Search leads
          </label>
          <input
            id="lead-search"
            name="q"
            type="search"
            defaultValue={q}
            placeholder="Name, phone, or style"
            className="field"
            maxLength={80}
            autoComplete="off"
          />
          {statusTab !== "open" ? <input type="hidden" name="status" value={statusTab} /> : null}
          {branch ? <input type="hidden" name="branch" value={branch.id} /> : null}
          <button type="submit" className="btn btn-dark">
            Search
          </button>
          {q ? (
            <Link href={href({ q: "" })} className="btn btn-ghost">
              Clear
            </Link>
          ) : null}
        </form>
        <nav aria-label="Filter leads by stage" className="segmented">
          {TABS.map((t) => (
            <Link key={t.value} href={href({ status: t.value })} aria-current={t.value === statusTab ? "page" : undefined}>
              {t.label}
            </Link>
          ))}
        </nav>
      </div>

      {branches.length > 1 ? (
        <nav aria-label="Filter leads by branch" className="segmented self-start">
          <Link href={href({ branch: null })} aria-current={!branch ? "page" : undefined}>
            All branches
          </Link>
          {branches
            .filter((b) => b.active)
            .map((b) => (
              <Link key={b.id} href={href({ branch: b.id })} aria-current={branch?.id === b.id ? "page" : undefined}>
                {b.name}
              </Link>
            ))}
        </nav>
      ) : null}

      <section className="panel flex flex-col gap-3 p-5 sm:p-6">
        {filtered.length === 0 ? (
          <p className="soft m-0">
            {leads.length === 0
              ? "No leads yet."
              : q || branch
                ? "No leads match these filters."
                : statusTab === "open"
                  ? "No open inquiries right now."
                  : `No ${statusTab} leads.`}
          </p>
        ) : (
          <ul className="m-0 flex list-none flex-col gap-2 p-0">
            {filtered.map((lead) => (
              <li key={lead.id} className="row flex flex-wrap items-center justify-between gap-3 p-4">
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="font-bold">{lead.name}</span>
                    <span className="tag tag-quiet">{LEAD_SOURCE_LABEL[lead.source]}</span>
                    <span
                      className={`tag ${
                        lead.status === "converted"
                          ? "tag-good"
                          : lead.status === "lost"
                            ? "tag-attn"
                            : "tag-quiet"
                      }`}
                    >
                      {LEAD_STATUS_LABEL[lead.status]}
                    </span>
                  </div>
                  <p className="muted m-0 mt-1 text-sm">
                    {formatPhone(lead.phone)}
                    {lead.interested_style ? ` · ${lead.interested_style}` : ""}
                    {lead.notes ? ` · ${lead.notes}` : ""}
                  </p>
                  {lead.converted_student_id ? (
                    <p className="m-0 mt-1 text-sm">
                      <Link href={`/students/${lead.converted_student_id}`} className="font-semibold underline">
                        Open student record →
                      </Link>
                    </p>
                  ) : null}
                </div>
                <LeadRowActions lead={lead} branches={branches} studioName={me.studio!.org_name} />
              </li>
            ))}
          </ul>
        )}
      </section>
    </Page>
  );
}
