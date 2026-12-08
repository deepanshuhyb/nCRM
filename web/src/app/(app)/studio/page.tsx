import type { Metadata } from "next";

import { NotAllowed } from "@/components/not-allowed";
import { Page, PageHeader } from "@/components/ui";
import {
  getBilling,
  getMe,
  getMessagingSettings,
  getStudio,
  getTelephonySettings,
  listApiKeys,
  listFailedWebhookDeliveries,
  listWebhooks,
} from "@/lib/api-server";

import { StudioForm } from "../branches/branch-editors";
import {
  ApiAndWebhooksCard,
  BillingPanel,
  EmbeddedWhatsAppCard,
  TelephonySettingsCard,
} from "./studio-client";

export const metadata: Metadata = { title: "Billing & integrations" };

export default async function StudioSettingsPage({ searchParams }: PageProps<"/studio">) {
  const me = await getMe();
  const can = new Set(me.studio!.capabilities);
  if (!can.has("manage_billing")) return <NotAllowed what="billing and integrations" />;

  const canManageStudio = can.has("manage_branches");
  const canUseInbox = can.has("use_inbox");
  const [params, billing, apiKeys, webhooks, failedDeliveries, studio, messaging, telephony] = await Promise.all([
    searchParams,
    getBilling(),
    listApiKeys(),
    listWebhooks(),
    listFailedWebhookDeliveries(),
    canManageStudio ? getStudio() : Promise.resolve(null),
    canUseInbox ? getMessagingSettings() : Promise.resolve(null),
    getTelephonySettings().catch(() => null),
  ]);
  const oauthCode = typeof params.code === "string" ? params.code.slice(0, 1024) : null;
  const oauthState = typeof params.state === "string" ? params.state.slice(0, 128) : null;

  return (
    <Page>
      <PageHeader
        title={<h1 className="h-page">Billing &amp; integrations</h1>}
        lead="Subscription plan, studio name & timezone, exports, WhatsApp channels, and developer keys."
      />

      <BillingPanel billing={billing} />
      {studio ? <StudioForm studio={studio} /> : null}

      <section aria-labelledby="sheets-title" className="panel flex flex-col gap-3 p-5 sm:p-6">
        <h2 id="sheets-title" className="h-section">
          Spreadsheet &amp; accounting exports
        </h2>
        <p className="muted m-0 text-sm">
          Download formula-safe CSV exports anytime for Google Sheets or your accountant.
        </p>
        <div className="flex flex-wrap gap-2">
          <a href="/api/integrations/sheets?dataset=students" download className="btn btn-ghost text-sm">
            Students CSV
          </a>
          <a href="/api/integrations/sheets?dataset=fees" download className="btn btn-ghost text-sm">
            Fees &amp; dues CSV
          </a>
          <a href="/api/integrations/sheets?dataset=attendance" download className="btn btn-ghost text-sm">
            Attendance CSV
          </a>
          <a href="/api/integrations/sheets?dataset=leads" download className="btn btn-ghost text-sm">
            Leads CSV
          </a>
          <a href="/api/reports/accounting?format=csv" download className="btn btn-ghost text-sm">
            Accounting GST CSV
          </a>
        </div>
      </section>

      <EmbeddedWhatsAppCard
        oauthCode={oauthCode}
        oauthState={oauthState}
        tokenExpired={messaging?.meta_token_expired ?? false}
        hasStudioToken={messaging?.has_studio_waba_token ?? false}
        igConnected={messaging?.ig_connected ?? false}
        igAccountId={messaging?.ig_account_id ?? null}
        igUsername={messaging?.ig_username ?? null}
        metaPageId={messaging?.meta_page_id ?? null}
      />
      {telephony ? <TelephonySettingsCard settings={telephony} /> : null}
      <ApiAndWebhooksCard
        apiKeys={apiKeys}
        webhooks={webhooks}
        failedDeliveries={failedDeliveries}
      />
    </Page>
  );
}
