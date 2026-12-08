import type { Metadata } from "next";
import Link from "next/link";

import { Bars } from "@/components/graphs";
import { Page, PageHeader } from "@/components/ui";
import {
  getMe,
  getMorningSummary,
  getRangeReport,
  getReportMonthlyRollup,
  getSummary,
  listBranches,
} from "@/lib/api-server";
import { monthLabel } from "@/lib/fees-overview";
import { formatDayShort, formatPercent, formatRupees } from "@/lib/format";

import { MorningSummaryCard, ReportsRangeControls } from "./reports-controls";

export const metadata: Metadata = { title: "Reports" };

export default async function ReportsPage({ searchParams }: PageProps<"/reports">) {
  const me = await getMe();
  const can = new Set(me.studio!.capabilities);
  const sp = await searchParams;
  const from = typeof sp.from === "string" && /^\d{4}-\d{2}-\d{2}$/.test(sp.from) ? sp.from : undefined;
  const to = typeof sp.to === "string" && /^\d{4}-\d{2}-\d{2}$/.test(sp.to) ? sp.to : undefined;
  const branchParam = typeof sp.branch === "string" ? sp.branch : undefined;

  const canFinancials = can.has("view_financials");
  const canFees = can.has("manage_fees");

  const branches = await listBranches();
  const branch = branches.find((b) => b.id === branchParam);

  const [summary, report, rollups, morning] = await Promise.all([
    getSummary(),
    getRangeReport({ from, to, branchId: branch?.id }),
    getReportMonthlyRollup({ months: 6, branchId: branch?.id }),
    canFinancials ? getMorningSummary() : null,
  ]);

  const attMax = Math.max(1, ...report.days.map((d) => d.came + d.away));
  const shownDays = report.days.slice(-45);
  const attTotal = report.total_came + report.total_away;
  const collDays = report.collection?.days.slice(-45) ?? [];
  const collMax = Math.max(1, ...collDays.map((d) => d.collected_paise));

  return (
    <Page>
      <PageHeader
        title="Reports"
        lead={`${formatDayShort(report.from)} to ${formatDayShort(report.to)} · ${report.days.length} days${branch ? ` · ${branch.name}` : ""}`}
      >
        <div className="flex flex-wrap gap-2">
          <Link href="/attendance/teachers" className="btn btn-quiet min-h-[40px] text-sm">
            Teacher attendance
          </Link>
          {can.has("manage_students") ? (
            <Link href="/leads?view=analytics" className="btn btn-quiet min-h-[40px] text-sm">
              Lead pipeline analytics
            </Link>
          ) : null}
        </div>
      </PageHeader>

      <ReportsRangeControls
        from={report.from}
        to={report.to}
        today={summary.today}
        branches={branches}
        branchId={branch?.id}
        canFees={canFees}
        canFinancials={canFinancials}
      />

      <div className="grid grid-cols-1 gap-[18px] sm:grid-cols-2 lg:grid-cols-4">
        <div className="panel p-5">
          <p className="stat-label m-0 text-sm">Attendance rate</p>
          <p className="num m-0 mt-2 text-[34px]">{attTotal > 0 ? formatPercent(report.total_came / attTotal) : "—"}</p>
          <p className="soft m-0 mt-1 text-sm">
            {report.total_came} came · {report.total_away} away
          </p>
        </div>
        <div className="panel p-5">
          <p className="stat-label m-0 text-sm">Student movement</p>
          <p className="num m-0 mt-2 text-[34px]">+{report.total_joined}</p>
          <p className="soft m-0 mt-1 text-sm">{report.total_left} left in this period</p>
        </div>
        {report.dues ? (
          <div className="panel p-5">
            <p className="stat-label m-0 text-sm">Open dues</p>
            <p className="num m-0 mt-2 text-[34px]">{formatRupees(report.dues.due_paise)}</p>
            <p className="soft m-0 mt-1 text-sm">
              {report.dues.overdue_paise > 0
                ? `${formatRupees(report.dues.overdue_paise)} overdue`
                : `${report.dues.students_owing} students owing`}
            </p>
          </div>
        ) : null}
        {report.collection ? (
          <div className="panel p-5">
            <p className="stat-label m-0 text-sm">Collected in range</p>
            <p className="num m-0 mt-2 text-[34px]">{formatRupees(report.collection.collected_paise)}</p>
            <p className="soft m-0 mt-1 text-sm">{report.collection.payments_count} receipts</p>
          </div>
        ) : null}
      </div>

      <section aria-labelledby="rep-att-title" className="panel flex flex-col gap-3 p-5 sm:p-6">
        <div className="flex flex-wrap items-baseline justify-between gap-2">
          <h2 id="rep-att-title" className="h-section">
            Daily attendance
          </h2>
          {report.days.length > shownDays.length ? (
            <span className="caption">Showing latest {shownDays.length} days on chart (CSV covers all {report.days.length} days)</span>
          ) : null}
        </div>
        <Bars
          height={140}
          bars={shownDays.map((d) => ({
            key: formatDayShort(d.date),
            value: d.came === 0 ? null : d.came / attMax,
            above: d.away === 0 ? undefined : d.away / attMax,
            tone: "soft" as const,
            tip: `${formatDayShort(d.date)}: ${d.came} came, ${d.away} away`,
          }))}
          label={`Daily attendance from ${report.from} to ${report.to}: ${report.total_came} came, ${report.total_away} away.`}
          from={formatDayShort(shownDays[0]?.date ?? report.from)}
          to={formatDayShort(shownDays[shownDays.length - 1]?.date ?? report.to)}
        />
      </section>

      {report.collection ? (
        <section aria-labelledby="rep-coll-title" className="panel flex flex-col gap-3 p-5 sm:p-6">
          <div className="flex flex-wrap items-baseline justify-between gap-2">
            <h2 id="rep-coll-title" className="h-section">
              Daily fee collection
            </h2>
            {report.collection.days.length > collDays.length ? (
              <span className="caption">
                Showing latest {collDays.length} days on chart (CSV covers all {report.collection.days.length} days)
              </span>
            ) : null}
          </div>
          <Bars
            height={140}
            bars={collDays.map((d) => ({
              key: formatDayShort(d.date),
              value: d.collected_paise === 0 ? null : d.collected_paise / collMax,
              tone: "soft" as const,
              tip: `${formatDayShort(d.date)}: ${formatRupees(d.collected_paise)}`,
            }))}
            label={`Daily collections from ${report.from} to ${report.to}: ${formatRupees(report.collection.collected_paise)} total.`}
            from={formatDayShort(collDays[0]?.date ?? report.from)}
            to={formatDayShort(collDays[collDays.length - 1]?.date ?? report.to)}
          />
        </section>
      ) : null}

      {morning ? <MorningSummaryCard initial={morning} /> : null}

      <section aria-labelledby="rep-rollup-title" className="panel flex flex-col gap-3 p-5 sm:p-6">
        <div>
          <h2 id="rep-rollup-title" className="h-section m-0">
            6-month comparative roll-up
          </h2>
          <p className="muted m-0 mt-1 text-sm">
            Month-by-month studio performance across attendance, admissions, leads, and fees{branch ? ` for ${branch.name}` : ""}.
          </p>
        </div>
        <ul className="m-0 flex list-none flex-col gap-2 p-0">
          {rollups.map((m) => (
            <li key={m.month} className="row flex flex-col gap-2.5 p-3.5 sm:p-4">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <span className="font-bold">{monthLabel(m.month)}</span>
                <div className="flex flex-wrap gap-1.5">
                  <span className="tag tag-quiet">{m.attendance_rate_percent}% attendance</span>
                  <span className="tag tag-good">+{m.joined} joined</span>
                  {m.left > 0 ? <span className="tag tag-attn">{m.left} left</span> : null}
                </div>
              </div>
              <div className="grid grid-cols-2 gap-2 text-sm sm:grid-cols-5">
                <div>
                  <span className="muted block text-xs">Marks (came / away)</span>
                  <span className="font-semibold tabular-nums">
                    {m.came} / {m.away}
                  </span>
                </div>
                <div>
                  <span className="muted block text-xs">Leads (new / won)</span>
                  <span className="font-semibold tabular-nums">
                    {m.new_leads} / {m.converted_leads}
                  </span>
                </div>
                {m.billed_paise !== null ? (
                  <div>
                    <span className="muted block text-xs">Fees billed</span>
                    <span className="font-semibold tabular-nums">{formatRupees(m.billed_paise)}</span>
                  </div>
                ) : null}
                {m.collected_paise !== null ? (
                  <div>
                    <span className="muted block text-xs">Collected</span>
                    <span className="font-semibold tabular-nums">{formatRupees(m.collected_paise)}</span>
                  </div>
                ) : null}
                {m.pending_paise !== null ? (
                  <div>
                    <span className="muted block text-xs">Still pending</span>
                    <span className={`font-bold tabular-nums ${m.pending_paise > 0 ? "attn-text" : ""}`}>
                      {formatRupees(m.pending_paise)}
                    </span>
                  </div>
                ) : null}
              </div>
            </li>
          ))}
        </ul>
      </section>
    </Page>
  );
}
