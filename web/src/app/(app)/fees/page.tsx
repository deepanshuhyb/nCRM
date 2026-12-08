import type { Metadata } from "next";
import Link from "next/link";

import { DateJump } from "@/components/date-jump";
import { NotAllowed } from "@/components/not-allowed";
import { Bars, Meter, Ranked } from "@/components/graphs";
import { TravelLink, Travels } from "@/components/travel";
import { Page, PageHeader, SectionHeader } from "@/components/ui";
import {
  getFeeOverview,
  getFeeReminders,
  getFeesReport,
  getFeesSummary,
  getMe,
  getRazorpaySettings,
  getSummary,
  listBranches,
  listPayments,
} from "@/lib/api-server";
import { feeReminderWhatsAppUrl, feeStatusMeta, monthLabel, recentMonthsList } from "@/lib/fees-overview";
import { addDays, formatDay, formatDayShort, formatPercent, formatRupees } from "@/lib/format";
import { PAYMENT_METHOD_LABEL, type FeeStatusFilter } from "@/lib/types";

import { MonthlyFeesSetup } from "./fee-settings";
import { BackfillMonthsCard, FeeRemindersCard, RazorpaySettingsCard } from "./phase4-panels";

export const metadata: Metadata = { title: "Fees" };

const AGE_LABEL = { not_due: "Not due yet", week: "Up to a week late", month: "Up to a month late", older: "More than a month late" } as const;

const DESK_DAYS = 7;
const FEE_STATUS_TABS: { value: FeeStatusFilter; label: string }[] = [
  { value: "all", label: "All students" },
  { value: "pending", label: "Pending" },
  { value: "paid", label: "Paid" },
  { value: "overdue", label: "Overdue" },
];

function monthName(iso: string): string {
  const months = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
  return months[Number(iso.slice(5, 7)) - 1] ?? "";
}

export default async function FeesPage({ searchParams }: PageProps<"/fees">) {
  const me = await getMe();
  const can = new Set(me.studio!.capabilities);
  if (!can.has("manage_fees")) return <NotAllowed what="fees" />;

  const params = await searchParams;
  const [fees, home, branches, report, reminders, razorpay] = await Promise.all([
    getFeesSummary(),
    getSummary(),
    listBranches(),
    getFeesReport(),
    getFeeReminders(),
    getRazorpaySettings(),
  ]);
  const today = home.today;
  const branch = branches.find((b) => b.id === params.branch);
  const duesQ = typeof params.dues_q === "string" ? params.dues_q.trim().slice(0, 80) : "";
  const overdueOnly = params.overdue_only === "1";
  const rawStatus = typeof params.status === "string" ? params.status : "";
  const statusFilter: FeeStatusFilter = overdueOnly
    ? "overdue"
    : FEE_STATUS_TABS.some((t) => t.value === rawStatus)
      ? (rawStatus as FeeStatusFilter)
      : "all";
  const monthOptions = recentMonthsList(today, 12);
  const monthParam = typeof params.month === "string" && /^\d{4}-\d{2}$/.test(params.month) ? params.month : undefined;
  const oldest = addDays(today, can.has("view_financials") ? -365 : -DESK_DAYS);
  const asked = typeof params.day === "string" && /^\d{4}-\d{2}-\d{2}$/.test(params.day) ? params.day : today;
  const day = asked > today || asked < oldest ? today : asked;
  const [overview, payments] = await Promise.all([
    getFeeOverview({
      month: monthParam,
      status: statusFilter,
      branchId: branch?.id,
      q: duesQ || undefined,
    }),
    listPayments(day),
  ]);

  const href = (next: {
    branch?: string | null;
    dues_q?: string;
    status?: FeeStatusFilter;
    overdue_only?: boolean;
    month?: string | null;
    day?: string;
  }) => {
    const sp = new URLSearchParams();
    const b = next.branch === undefined ? branch?.id : next.branch;
    if (b) sp.set("branch", b);
    const dq = next.dues_q !== undefined ? next.dues_q : duesQ;
    if (dq) sp.set("dues_q", dq);
    const st = next.overdue_only ? "overdue" : (next.status ?? statusFilter);
    if (st !== "all") sp.set("status", st);
    const mo = next.month === undefined ? monthParam : next.month;
    if (mo) sp.set("month", mo);
    const d = next.day ?? day;
    if (d !== today) sp.set("day", d);
    const qs = sp.toString();
    return `/fees${qs ? `?${qs}` : ""}`;
  };
  const exportQs = new URLSearchParams();
  if (monthParam) exportQs.set("month", monthParam);
  if (statusFilter !== "all") exportQs.set("status", statusFilter);
  if (branch?.id) exportQs.set("branch_id", branch.id);
  if (duesQ) exportQs.set("q", duesQ);
  const exportQuery = exportQs.toString();
  const thisMonth = monthName(today);

  const ageMax = Math.max(1, ...report.ageing.map((x) => x.due_paise));
  const collection = report.collection;
  const dayMax = collection ? Math.max(1, ...collection.days.map((d) => d.collected_paise)) : 1;
  const ageing = (
    <Ranked
      label="Fees owed by how late they are"
      rows={report.ageing.map((x) => ({
        key: x.key,
        name: AGE_LABEL[x.key],
        value: x.due_paise > 0 ? `${formatRupees(x.due_paise)} · ${x.students} ${x.students === 1 ? "student" : "students"}` : "None",
        share: x.due_paise / ageMax,
        tone: x.key === "not_due" ? ("neutral" as const) : ("attn" as const),
      }))}
    />
  );

  return (
    <Page>
      <PageHeader
        title="Fees"
        lead={
          fees.due_paise === 0
            ? "Nothing to collect right now."
            : `${formatRupees(fees.due_paise)} to collect from ${fees.students_owing} ${fees.students_owing === 1 ? "student" : "students"}.`
        }
      />

      <div className="grid grid-cols-1 gap-[18px] lg:grid-cols-3">
        <section aria-labelledby="fees-hero" className="hero flex flex-col gap-5 p-6 sm:p-8 lg:col-span-2">
          {collection ? (
            <>
              <h2 id="fees-hero" className="stat-label m-0 text-sm">
                Collected in {thisMonth}
              </h2>
              <div className="flex flex-wrap items-end gap-x-5 gap-y-2">
                <span className="num text-[44px] sm:text-[60px]">{formatRupees(collection.collected_paise)}</span>
                {collection.charged_paise > 0 ? (
                  <p className="m-0 max-w-[30ch] pb-2 font-semibold" style={{ color: "var(--hero-soft)" }}>
                    of {formatRupees(collection.charged_paise)} due this month, {formatPercent(Math.min(1, collection.collected_paise / collection.charged_paise))} in.
                  </p>
                ) : null}
              </div>
              {collection.charged_paise > 0 ? <Meter value={collection.collected_paise / collection.charged_paise} /> : null}
              <Bars
                height={110}
                bars={collection.days.map((d) => ({
                  key: formatDayShort(d.date),
                  value: d.collected_paise === 0 ? null : d.collected_paise / dayMax,
                  tip: `${formatDayShort(d.date)}: ${formatRupees(d.collected_paise)}`,
                }))}
                label={`Money received each day in ${thisMonth}, ${formatRupees(collection.collected_paise)} in all.`}
                from={`1 ${thisMonth.slice(0, 3)}`}
                to="Today"
              />
            </>
          ) : (
            <>
              <h2 id="fees-hero" className="stat-label m-0 text-sm">
                To collect
              </h2>
              <span className="num text-[44px] sm:text-[60px]">{formatRupees(fees.due_paise)}</span>
              <p className="m-0 font-semibold" style={{ color: "var(--hero-soft)" }}>
                {fees.overdue_paise > 0 ? `${formatRupees(fees.overdue_paise)} of it is past its due date.` : "Nothing is late."}
              </p>
            </>
          )}
        </section>

        <section aria-labelledby="age-title" className="panel flex flex-col gap-4 p-5 sm:p-6">
          <div>
            <h2 id="age-title" className="h-card">
              {fees.overdue_paise > 0
                ? `${formatRupees(fees.overdue_paise)} is overdue`
                : fees.due_paise > 0
                  ? "Nothing is overdue yet"
                  : "Nobody owes anything"}
            </h2>
            <p className="caption m-0 mt-1">
              What&apos;s owed, by how late it is
            </p>
          </div>
          {ageing}
        </section>
      </div>

      {fees.fees_from === null ? (
        can.has("manage_classes") ? (
          <MonthlyFeesSetup feesFrom={fees.fees_from} dueDay={fees.fee_due_day} today={today} />
        ) : (
          <p className="panel m-0 p-5 font-semibold">Monthly fees aren&apos;t being created yet. An owner or manager switches them on here.</p>
        )
      ) : null}

      <div className="grid grid-cols-1 items-start gap-[18px] lg:grid-cols-5">
        <section aria-labelledby="dues-title" className="panel flex min-w-0 flex-col gap-4 p-4 sm:p-6 lg:col-span-3">
          <div className="flex flex-wrap items-start justify-between gap-3">
            <div>
              <h2 id="dues-title" className="h-section m-0">
                {monthParam ? `${monthLabel(monthParam)} fee recovery` : "Student fee status & recovery"}
              </h2>
              <p className="caption m-0 mt-1">
                Green = paid / cleared · Red = pending or overdue balance.
              </p>
            </div>
            <div className="flex flex-wrap gap-2">
              <a
                href={`/api/fees/overview/export?format=csv${exportQuery ? `&${exportQuery}` : ""}`}
                download
                className="btn btn-ghost min-h-[40px] text-sm"
              >
                Export CSV
              </a>
              <a
                href={`/api/fees/overview/export?format=xlsx${exportQuery ? `&${exportQuery}` : ""}`}
                download
                className="btn btn-ghost min-h-[40px] text-sm"
              >
                Export Excel
              </a>
            </div>
          </div>

          <div className="row flex flex-col gap-2.5 p-3.5 sm:p-4">
            <div className="flex flex-wrap items-baseline justify-between gap-2">
              <span className="text-sm font-semibold">
                Recovered {formatRupees(overview.recovered_paise)} of {formatRupees(overview.total_billed_paise)} ({overview.recovery_percent}%)
              </span>
              <span className="text-sm font-semibold">
                <span className="tag tag-good mr-1.5">{overview.paid_students} Paid</span>
                <span className="tag tag-attn">{overview.pending_students} Pending</span>
              </span>
            </div>
            <Meter value={overview.recovery_percent / 100} />
          </div>

          <div className="flex flex-col gap-2.5">
            <form action="/fees" method="get" role="search" className="flex flex-wrap items-end gap-2">
              <label className="flex flex-col gap-1">
                <span className="field-label">Recovery cycle</span>
                <select name="month" className="select min-h-[40px] text-sm" defaultValue={monthParam ?? ""}>
                  <option value="">All months</option>
                  {monthOptions.map((m) => (
                    <option key={m} value={m}>
                      {monthLabel(m)}
                    </option>
                  ))}
                </select>
              </label>
              <div className="flex min-w-[200px] flex-1 gap-2">
                <label htmlFor="dues-search" className="sr-only">
                  Search student fee ledger
                </label>
                <input
                  id="dues-search"
                  name="dues_q"
                  type="search"
                  defaultValue={duesQ}
                  placeholder="Student name or phone"
                  className="field min-h-[40px]"
                  maxLength={80}
                  autoComplete="off"
                />
                {branch ? <input type="hidden" name="branch" value={branch.id} /> : null}
                {statusFilter !== "all" ? <input type="hidden" name="status" value={statusFilter} /> : null}
                {day !== today ? <input type="hidden" name="day" value={day} /> : null}
                <button type="submit" className="btn btn-dark min-h-[40px]">
                  Apply
                </button>
                {(duesQ || monthParam) ? (
                  <Link href={href({ dues_q: "", month: null })} className="btn btn-ghost min-h-[40px]">
                    Clear
                  </Link>
                ) : null}
              </div>
            </form>

            <nav aria-label="Fee status filter" className="segmented max-w-full flex-wrap">
              {FEE_STATUS_TABS.map((tab) => (
                <Link key={tab.value} href={href({ status: tab.value, overdue_only: false })} aria-current={statusFilter === tab.value ? "page" : undefined}>
                  {tab.label}
                </Link>
              ))}
            </nav>

            {branches.length > 1 ? (
              <nav aria-label="Branch" className="segmented max-w-full flex-wrap">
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

          {overview.items.length === 0 ? (
            <p className="soft m-0 text-sm">
              No student fee records match these filters.
            </p>
          ) : (
            <ul className="m-0 flex list-none flex-col gap-2 p-0" data-live>
              {overview.items.map((r) => {
                const meta = feeStatusMeta(r.status);
                const remindUrl =
                  r.pending_paise > 0 && r.phone
                    ? feeReminderWhatsAppUrl({
                        phone: r.phone,
                        studentName: r.student_name,
                        studioName: me.studio!.org_name,
                        pendingRupeesText: formatRupees(r.pending_paise),
                        monthText: monthParam ? monthLabel(monthParam) : undefined,
                      })
                    : null;

                return (
                  <li key={r.student_id} className="row flex flex-col gap-2.5 p-3.5">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="min-w-0 flex-1">
                        <div className="flex flex-wrap items-center gap-2">
                          <TravelLink
                            kind="student"
                            id={r.student_id}
                            label={r.student_name}
                            href={`/students/${r.student_id}#fees`}
                            className="inline-flex min-h-[40px] items-center font-bold underline"
                          >
                            <Travels kind="student" id={r.student_id}>
                              <span>{r.student_name}</span>
                            </Travels>
                          </TravelLink>
                          <span className={`tag ${meta.tagClass}`}>{meta.label}</span>
                        </div>
                        <p className="muted m-0 mt-0.5 text-xs">
                          {[
                            r.branch_name,
                            r.last_paid_on ? `Last paid ${formatDayShort(r.last_paid_on)}` : "No payment yet",
                          ]
                            .filter(Boolean)
                            .join(" · ")}
                        </p>
                      </div>
                      <div className="flex flex-wrap items-center gap-1.5">
                        {remindUrl ? (
                          <a href={remindUrl} target="_blank" rel="noopener noreferrer" className="btn btn-quiet min-h-[40px] px-3 text-sm">
                            Remind
                          </a>
                        ) : null}
                        <Link href={`/students/${r.student_id}#fees`} className="btn btn-ghost min-h-[40px] px-3 text-sm">
                          {r.pending_paise > 0 ? "Collect" : "Ledger"}
                        </Link>
                      </div>
                    </div>
                    <div className="grid grid-cols-3 gap-2 text-sm">
                      <div>
                        <span className="muted block text-xs">Total billed</span>
                        <span className="font-semibold tabular-nums">{formatRupees(r.total_paise)}</span>
                      </div>
                      <div>
                        <span className="muted block text-xs">Paid</span>
                        <span className="font-semibold tabular-nums">{formatRupees(r.paid_paise)}</span>
                      </div>
                      <div>
                        <span className="muted block text-xs">Pending</span>
                        <span className={`font-bold tabular-nums ${r.pending_paise > 0 ? "attn-text" : ""}`}>
                          {formatRupees(r.pending_paise)}
                        </span>
                      </div>
                    </div>
                  </li>
                );
              })}
            </ul>
          )}
        </section>

        <section aria-labelledby="payments-title" className="panel flex min-w-0 flex-col gap-3 p-4 sm:p-6 lg:col-span-2">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <h2 id="payments-title" className="h-section">
              {day === today ? "Received today" : `Received on ${formatDay(day)}`}
            </h2>
            <nav aria-label="Day" className="flex flex-wrap items-center gap-2">
              {day > oldest ? (
                <Link href={href({ day: addDays(day, -1) })} className="btn btn-quiet">
                  Day before
                </Link>
              ) : null}
              <DateJump
                basePath="/fees"
                paramName="day"
                value={day}
                min={oldest}
                max={today}
                defaultDate={today}
                extraParams={{
                  branch: branch?.id,
                  month: monthParam,
                  status: statusFilter !== "all" ? statusFilter : undefined,
                }}
                label="Jump to payment date"
              />
              {day < today ? (
                <Link href={href({ day: addDays(day, 1) })} className="btn btn-quiet">
                  Day after
                </Link>
              ) : null}
            </nav>
          </div>
          <p className="num m-0 text-[34px]">{formatRupees(payments.collected_paise)}</p>
          {payments.by_method.length > 0 ? (
            <ul className="m-0 flex list-none flex-wrap gap-1.5 p-0" aria-label="By method">
              {payments.by_method.map((m) => (
                <li key={m.method} className="chip">
                  {PAYMENT_METHOD_LABEL[m.method]} {formatRupees(m.amount_paise)}
                </li>
              ))}
            </ul>
          ) : null}
          {payments.items.length === 0 ? (
            <p className="soft m-0">No payments recorded for this day.</p>
          ) : (
            <ul className="m-0 flex list-none flex-col gap-1.5 p-0">
              {payments.items.map((p) => (
                <li key={p.id}>
                  <Link
                    href={`/fees/receipts/${p.id}`}
                    className="row flex items-center justify-between gap-3 p-3 no-underline"
                    style={{ color: "inherit" }}
                  >
                    <span className="min-w-0">
                      <span className="block font-semibold">{p.student_name}</span>
                      <span className="muted text-[13px]">
                        Receipt {p.receipt_no} · {PAYMENT_METHOD_LABEL[p.method]} · {p.received_by_name}
                      </span>
                    </span>
                    <span className="flex shrink-0 flex-col items-end">
                      <span className={`font-bold tabular-nums ${p.voided_at ? "muted line-through" : ""}`}>{formatRupees(p.amount_paise)}</span>
                      {p.voided_at ? <span className="tag tag-attn">Cancelled</span> : null}
                    </span>
                  </Link>
                </li>
              ))}
            </ul>
          )}
        </section>
      </div>

      <section aria-labelledby="fee-setup-title" className="flex flex-col gap-3">
        <SectionHeader id="fee-setup-title" title="Billing setup &amp; reminders" aside="Setup &amp; automation" />
        {fees.fees_from !== null && can.has("manage_classes") ? (
          <MonthlyFeesSetup feesFrom={fees.fees_from} dueDay={fees.fee_due_day} today={today} />
        ) : null}
        {can.has("manage_classes") ? <BackfillMonthsCard today={today} /> : null}
        <FeeRemindersCard overview={reminders} canEdit={can.has("manage_classes")} />
        <RazorpaySettingsCard settings={razorpay} canEdit={can.has("manage_billing")} />
      </section>
    </Page>
  );
}
