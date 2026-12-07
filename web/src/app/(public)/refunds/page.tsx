import type { Metadata } from "next";

export const metadata: Metadata = { title: "Cancellation & refunds" };

export default function RefundsPage() {
  return (
    <article className="panel flex flex-col gap-4 p-6 sm:p-8">
      <header>
        <p className="caption m-0">Effective 2026</p>
        <h1 className="h-page mt-1">Cancellation &amp; Refund Policy</h1>
      </header>
      <section className="flex flex-col gap-2">
        <h2 className="h-section">ncrm SaaS subscriptions</h2>
        <p className="soft m-0">
          New studios begin with a free trial period before choosing a paid monthly plan. Studio
          owners can cancel renewal at any time from Billing &amp; API; access continues through the
          end of the current paid period with no additional charges thereafter. Duplicate or
          accidental subscription charges reported within 7 days of billing will be refunded in
          full to the original payment method.
        </p>
      </section>
      <section className="flex flex-col gap-2">
        <h2 className="h-section">Class fees paid to individual studios</h2>
        <p className="soft m-0">
          Class fees, event registrations, and payment links collected through ncrm are settled
          directly to each studio&apos;s own merchant account. Refunds or fee adjustments for studio
          classes follow that studio&apos;s own refund policy.
        </p>
      </section>
    </article>
  );
}
