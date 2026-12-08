import type { Metadata } from "next";
import Link from "next/link";

import { NotAllowed } from "@/components/not-allowed";
import { Page, PageHeader, Stat } from "@/components/ui";
import { getLeadAnalytics, getMe, getStudio, listBranches, listLeads } from "@/lib/api-server";
import { formatDate, formatPhone, formatRupees } from "@/lib/format";
import { filterLeads, type LeadTab } from "@/lib/leads-filter";
import { LEAD_SOURCE_LABEL, LEAD_STATUS_LABEL } from "@/lib/types";

import { LeadAnalyticsPanel, KanbanBoard } from "./kanban-board";
import { LeadRowActions, NewLeadForm, PublicInquiryCard } from "./leads-client";

export const metadata: Metadata = { title: "Leads" };

type LeadView = "kanban" | "list" | "analytics";

const VIEWS: { value: LeadView; label: string }[] = [
  { value: "kanban", label: "Kanban board" },
  { value: "list", label: "List" },
  { value: "analytics", label: "Analytics" },
];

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
  const canViewFinancials = can.has("view_financials");
  const canUseInbox = can.has("use_inbox");

  const params = await searchParams;
  const q = typeof params.q === "string" ? params.q.trim().slice(0, 80) : "";
  const rawView = typeof params.view === "string" ? params.view : "kanban";
  const view: LeadView = VIEWS.some((v) => v.value === rawView) ? (rawView as LeadView) : "kanban";
  const rawTab = typeof params.status === "string" ? params.status : "open";
  const statusTab: LeadTab = TABS.some((t) => t.value === rawTab) ? (rawTab as LeadTab) : "open";
  const branchParam = typeof params.branch === "string" ? params.branch : undefined;

  const branches = await listBranches();
  const branch = branches.find((b) => b.id === branchParam);
  const [leads, studio, analytics] = await Promise.all([
    listLeads(),
    getStudio(),
    getLeadAnalytics(branch?.id),
  ]);
  const filtered = filterLeads({
    leads,
    statusTab: view === "list" ? statusTab : "all",
    branchId: branch?.id,
    q,
  });

  const activeCount = leads.filter((l) => l.status !== "converted" && l.status !== "lost").length;
  const convertedCount = leads.filter((l) => l.status === "converted").length;

  const href = (next: { view?: LeadView; status?: LeadTab; branch?: string | null; q?: string }) => {
    const sp = new URLSearchParams();
    const v = next.view ?? view;
    if (v !== "kanban") sp.set("view", v);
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
        lead="7-stage academy pipeline across web inquiries, Instagram, Meta Lead Ads, WhatsApp, calls, and email."
      >
        <div className="flex flex-wrap gap-2">
          <Link href="/leads/import" className="btn btn-quiet text-sm">
            Import leads
          </Link>
          <a href="/api/leads/export?format=csv" download className="btn btn-ghost text-sm">
            Export CSV
          </a>
          <a href="/api/leads/export?format=xlsx" download className="btn btn-ghost text-sm">
            Export Excel
          </a>
        </div>
      </PageHeader>
      <div className="grid grid-cols-2 gap-3 sm:grid-cols-3">
        <Stat label="Open inquiries" value={activeCount} note="Across New to Follow Up" />
        <Stat label="Converted" value={convertedCount} note="Admission confirmed" />
        {canViewFinancials && analytics.total_open_pipeline_paise !== null ? (
          <Stat label="Open pipeline" value={formatRupees(analytics.total_open_pipeline_paise)} note="90-day expected value" />
        ) : null}
      </div>
      <PublicInquiryCard slug={studio.slug} />
      <NewLeadForm branches={branches} />

      <div className="flex flex-wrap items-center justify-between gap-3">
        <nav aria-label="Lead views" className="segmented max-w-full flex-wrap">
          {VIEWS.map((v) => (
            <Link key={v.value} href={href({ view: v.value })} aria-current={v.value === view ? "page" : undefined}>
              {v.label}
            </Link>
          ))}
        </nav>

        {view !== "analytics" ? (
          <form action="/leads" method="get" role="search" className="flex min-w-[240px] flex-1 gap-2">
            <label htmlFor="lead-search" className="sr-only">
              Search leads
            </label>
            <input
              id="lead-search"
              name="q"
              type="search"
              defaultValue={q}
              placeholder="Name, phone, society, or style"
              className="field"
              maxLength={80}
              autoComplete="off"
            />
            {view !== "kanban" ? <input type="hidden" name="view" value={view} /> : null}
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
        ) : null}
      </div>

      <div className="flex flex-wrap items-center justify-between gap-3">
        {view === "list" ? (
          <nav aria-label="Filter leads by stage" className="segmented max-w-full flex-wrap">
            {TABS.map((t) => (
              <Link key={t.value} href={href({ status: t.value })} aria-current={t.value === statusTab ? "page" : undefined}>
                {t.label}
              </Link>
            ))}
          </nav>
        ) : null}

        {branches.length > 1 ? (
          <nav aria-label="Filter leads by branch" className="segmented max-w-full flex-wrap">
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
      </div>

      {view === "analytics" ? (
        <LeadAnalyticsPanel analytics={analytics} />
      ) : view === "kanban" ? (
        <KanbanBoard
          initialLeads={filtered}
          branches={branches}
          studioName={me.studio!.org_name}
          canViewFinancials={canViewFinancials}
          canUseInbox={canUseInbox}
        />
      ) : (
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
                      {lead.opportunity_name ? (
                        <span className="soft text-sm font-medium">{lead.opportunity_name}</span>
                      ) : null}
                      <span className="tag tag-quiet">{LEAD_SOURCE_LABEL[lead.source]}</span>
                      {lead.source_tag ? <span className="tag tag-quiet">{lead.source_tag}</span> : null}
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
                      {lead.priority >= 4 ? (
                        <span className="tag tag-accent">Priority {lead.priority}/5</span>
                      ) : null}
                      {lead.expected_revenue_paise !== null ? (
                        <span className="tag tag-quiet">{formatRupees(lead.expected_revenue_paise)}</span>
                      ) : null}
                      {lead.do_not_call ? <span className="tag tag-attn">DND</span> : null}
                    </div>
                    <p className="muted m-0 mt-1 text-sm">
                      {[
                        lead.phone ? formatPhone(lead.phone) : null,
                        lead.email,
                        lead.society,
                        lead.interested_style,
                        lead.notes,
                      ]
                        .filter(Boolean)
                        .join(" · ") || `Added ${formatDate(lead.created_at.slice(0, 10))}`}
                    </p>
                    {lead.trial_session_id ? (
                      <p className="accent-text m-0 mt-1 text-sm font-semibold">
                        Trial: {lead.trial_session_date ? formatDate(lead.trial_session_date) : ""} {lead.trial_starts_at ?? ""}{" "}
                        {lead.trial_class_name ? `· ${lead.trial_class_name}` : ""}
                      </p>
                    ) : null}
                    {lead.converted_student_id ? (
                      <p className="m-0 mt-1 text-sm">
                        <Link href={`/students/${lead.converted_student_id}`} className="font-semibold underline">
                          Open student record →
                        </Link>
                      </p>
                    ) : null}
                  </div>
                  <LeadRowActions lead={lead} branches={branches} studioName={me.studio!.org_name} canUseInbox={canUseInbox} />
                </li>
              ))}
            </ul>
          )}
        </section>
      )}
    </Page>
  );
}
