import type { Metadata } from "next";

export const metadata: Metadata = { title: "Privacy policy" };

export default function PrivacyPage() {
  return (
    <article className="panel flex flex-col gap-4 p-6 sm:p-8">
      <header>
        <p className="caption m-0">Effective 2026</p>
        <h1 className="h-page mt-1">Privacy Policy</h1>
      </header>
      <p className="soft m-0">
        ncrm helps dance and class-based studios manage classes, attendance, fees, leads, and parent
        communication over WhatsApp. Each studio controls its own roster and operates in an isolated
        tenant workspace protected by PostgreSQL row-level security.
      </p>
      <section className="flex flex-col gap-2">
        <h2 className="h-section">What we collect</h2>
        <p className="soft m-0">
          Depending on what a studio records, ncrm stores staff mobile numbers, student names and
          join dates, parent/guardian phone numbers, attendance logs, fee charges and payment
          receipts, lead inquiries, and WhatsApp conversation threads.
        </p>
      </section>
      <section className="flex flex-col gap-2">
        <h2 className="h-section">WhatsApp, payments &amp; AI processing</h2>
        <p className="soft m-0">
          When a studio connects WhatsApp Cloud API, sign-in verification codes and opted-in parent or
          staff messages are transmitted via Meta Platforms. Optional Razorpay payment links are
          generated per studio without storing raw card numbers in ncrm. If a studio enables the AI
          assistant, only that contact&apos;s relevant class, attendance, and fee facts are shared
          with the studio&apos;s configured AI provider to draft a reply.
        </p>
      </section>
      <section className="flex flex-col gap-2">
        <h2 className="h-section">Security &amp; retention</h2>
        <p className="soft m-0">
          Integration secrets and tokens are encrypted at rest with per-organization keys. Sign-in
          sessions use HTTP-only, first-party cookies with strict origin checks. Staff numbers and
          parent phone numbers are redacted from application logs.
        </p>
      </section>
      <section className="flex flex-col gap-2">
        <h2 className="h-section">Parental consent &amp; data erasure (DPDP Act 2023)</h2>
        <p className="soft m-0">
          Studios record verifiable parental consent for students under 18. Parents or students may
          request access, correction, consent withdrawal, or erasure by contacting their studio
          owner directly; studio owners execute audited erasure requests while preserving mandatory
          tax and financial ledger records where required by law.
        </p>
      </section>
    </article>
  );
}
