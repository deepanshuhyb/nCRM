import type { Metadata } from "next";

import { Bars } from "@/components/graphs";
import { Page, PageHeader } from "@/components/ui";
import { getMe, getMorningSummary, getRangeReport, getSummary } from "@/lib/api-server";
import { formatDayShort, formatPercent, formatRupees } from "@/lib/format";

import { MorningSummaryCard, ReportsRangeControls } from "./reports-controls";

export const metadata: Metadata = { title: "Reports" };

export default async function ReportsPage({ searchParams }: PageProps<"/reports">) {
  const me = await getMe();
  const can = new Set(me.studio!.capabilities);
  const sp = await searchParams;
  const from = typeof sp.from === "string" && /^\d{4}-\d{2}-\d{2}$/.test(sp.from) ? sp.from : undefined;
  const to = typeof sp.to === "string" && /^\d{4}-\d{2}-\d{2}$/.test(sp.to) ? sp.to : undefined;

  const canFinancials = can.has("view_financials");
  const canFees = can.has("manage_fees");

  const [summary, report, morning] = await Promise.all([
    getSummary(),
    getRangeReport({ from, to }),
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
        lead={`${formatDayShort(report.from)} to ${formatDayShort(report.to)} · ${report.days.length} days`}
      />

      <ReportsRangeControls
        from={report.from}
        to={report.to}
        today={summary.today}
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
    </Page>
  );
}
