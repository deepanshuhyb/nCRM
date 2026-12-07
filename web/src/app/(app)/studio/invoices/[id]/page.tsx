import type { Metadata } from "next";
import Link from "next/link";

import { NotAllowed } from "@/components/not-allowed";
import { PrintButton } from "@/components/print-button";
import { Page } from "@/components/ui";
import { getBillingInvoice, getMe } from "@/lib/api-server";
import { formatDate, formatRupees } from "@/lib/format";

export const metadata: Metadata = { title: "GST Invoice" };

const PLAN_LABELS: Record<string, string> = {
  trial: "Trial",
  starter: "Starter Plan (Monthly)",
  growth: "Growth Plan (Monthly)",
  pro: "Studio Pro Plan (Monthly)",
  wallet_topup: "WhatsApp Message Credit Pack",
};

export default async function BillingInvoicePage({
  params,
}: PageProps<"/studio/invoices/[id]">) {
  const me = await getMe();
  if (!me.studio!.capabilities.includes("manage_billing")) {
    return <NotAllowed what="billing invoices" />;
  }
  const { id } = await params;
  const { invoice, studio_name, gstin, gst_rate_bps } = await getBillingInvoice(id);
  const dateStr = (invoice.paid_at ?? invoice.created_at).slice(0, 10);

  return (
    <Page narrow>
      <div className="no-print flex flex-wrap items-center justify-between gap-3">
        <Link href="/studio" className="back-link self-start">
          Billing &amp; API
        </Link>
        <PrintButton />
      </div>

      <article aria-labelledby="inv-title" className="receipt flex flex-col gap-5 p-7">
        <header className="flex flex-wrap items-start justify-between gap-3">
          <div>
            <p className="font-display m-0 text-[22px] leading-tight font-semibold">ncrm</p>
            <h1 id="inv-title" className="m-0 mt-1 text-sm font-semibold">
              Tax Invoice {invoice.invoice_no}
              {invoice.test_mode ? " (Test)" : ""}
            </h1>
          </div>
          <p className="m-0 text-right text-sm">
            {formatDate(dateStr)}
            <span className="tag tag-good mt-1 block">{invoice.status}</span>
          </p>
        </header>

        <div>
          <p className="muted m-0 text-[13px]">Billed to</p>
          <p className="m-0 text-lg font-bold">{studio_name}</p>
          {gstin ? <p className="soft m-0 text-sm">GSTIN: {gstin}</p> : null}
        </div>

        <table className="w-full border-collapse text-sm">
          <caption className="sr-only">Invoice line items</caption>
          <thead>
            <tr>
              <th scope="col" className="muted pb-2 text-left text-[13px] font-medium">
                Description
              </th>
              <th scope="col" className="muted pb-2 text-right text-[13px] font-medium">
                Amount
              </th>
            </tr>
          </thead>
          <tbody>
            <tr className="receipt-line">
              <td className="py-2">{PLAN_LABELS[invoice.plan_code] ?? invoice.plan_code}</td>
              <td className="py-2 text-right font-semibold tabular-nums">
                {formatRupees(invoice.amount_paise)}
              </td>
            </tr>
            <tr className="receipt-line">
              <td className="py-2">GST ({(gst_rate_bps / 100).toFixed(gst_rate_bps % 100 === 0 ? 0 : 2)}%)</td>
              <td className="py-2 text-right font-semibold tabular-nums">
                {formatRupees(invoice.gst_paise)}
              </td>
            </tr>
            <tr>
              <td className="pt-3 font-bold">Total paid</td>
              <td className="pt-3 text-right font-display text-xl font-bold tabular-nums">
                {formatRupees(invoice.total_paise)}
              </td>
            </tr>
          </tbody>
        </table>

        {invoice.gateway_payment_id ? (
          <p className="muted m-0 border-t border-(--line) pt-3 text-xs">
            Payment reference: <code>{invoice.gateway_payment_id}</code>
          </p>
        ) : null}
      </article>
    </Page>
  );
}
