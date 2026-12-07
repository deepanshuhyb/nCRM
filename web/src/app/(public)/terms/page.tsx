import type { Metadata } from "next";

export const metadata: Metadata = { title: "Terms of service" };

export default function TermsPage() {
  return (
    <article className="panel flex flex-col gap-4 p-6 sm:p-8">
      <header>
        <p className="caption m-0">Effective 2026</p>
        <h1 className="h-page mt-1">Terms of Service</h1>
      </header>
      <p className="soft m-0">
        These terms govern access to the ncrm dashboard, API, and WhatsApp automation platform for
        studio owners, staff, and prospective inquiries.
      </p>
      <section className="flex flex-col gap-2">
        <h2 className="h-section">Studio accounts &amp; responsibilities</h2>
        <p className="soft m-0">
          Each studio owner is responsible for managing staff roles accurately, obtaining required
          parental/guardian consent, and sending WhatsApp templates and messages in compliance with
          applicable anti-spam regulations and Meta WhatsApp Business policies.
        </p>
      </section>
      <section className="flex flex-col gap-2">
        <h2 className="h-section">Subscriptions, quotas &amp; third-party gateways</h2>
        <p className="soft m-0">
          Paid plans are billed monthly on a recurring cycle unless cancelled before renewal. You may
          export your student, attendance, lead, and accounting ledgers in CSV format at any time.
          Third-party services connected by your studio (Meta WhatsApp Cloud API, Razorpay, or AI
          model providers) remain subject to their respective provider terms.
        </p>
      </section>
      <section className="flex flex-col gap-2">
        <h2 className="h-section">Acceptable use</h2>
        <p className="soft m-0">
          Do not probe cross-tenant endpoints, share OTPs, bypass rate limits, or upload malware. We
          may suspend accounts that abuse messaging limits or attempt unauthorized access.
        </p>
      </section>
    </article>
  );
}
