import type { Metadata } from "next";
import Link from "next/link";

import { NotAllowed } from "@/components/not-allowed";
import { Page, PageHeader, Stat } from "@/components/ui";
import {
  getMe,
  getTelephonySettings,
  listBranches,
  listCallCampaigns,
  listCallLogs,
} from "@/lib/api-server";

import { CallsClient } from "./calls-client";

export const metadata: Metadata = { title: "Calls & campaigns" };

export default async function CallsPage() {
  const me = await getMe();
  const can = new Set(me.studio!.capabilities);
  if (!can.has("use_inbox")) return <NotAllowed what="calls and outbound campaigns" />;

  const canManageBilling = can.has("manage_billing");
  const [branches, campaigns, logs, telephony] = await Promise.all([
    listBranches(),
    listCallCampaigns(),
    listCallLogs(50),
    canManageBilling ? getTelephonySettings().catch(() => null) : Promise.resolve(null),
  ]);

  const ringingCount = logs.filter((l) => l.status === "ringing").length;
  const runningCampaigns = campaigns.filter((c) => c.status === "running").length;

  return (
    <Page>
      <PageHeader
        title={<h1 className="h-page">Calls &amp; campaigns</h1>}
        lead="Click-to-call dialer, bulk outbound lead campaigns, and inbound Phone / WhatsApp call logs."
      >
        {canManageBilling ? (
          <Link href="/studio" className="btn btn-ghost inline-flex min-h-[40px] items-center text-sm">
            {telephony ? `Provider: ${telephony.provider}` : "Telephony setup"}
          </Link>
        ) : null}
      </PageHeader>

      <div className="grid grid-cols-3 gap-2.5 sm:gap-[18px]">
        <Stat
          label="Call logs"
          value={logs.length}
          note={ringingCount > 0 ? `${ringingCount} ringing now` : "Recent activity"}
          tone={ringingCount > 0 ? "attn" : undefined}
        />
        <Stat
          label="Campaigns"
          value={campaigns.length}
          note={runningCampaigns > 0 ? `${runningCampaigns} active` : "Bulk queues"}
          tone={runningCampaigns > 0 ? "good" : undefined}
        />
        <Stat
          label="Connected channel"
          value={telephony?.provider === "twilio" ? "Twilio" : telephony?.provider === "exotel" ? "Exotel" : telephony?.provider === "ozonetel" ? "Ozonetel" : "Test / SIM"}
          note={telephony?.caller_id ? telephony.caller_id : "Desk & WhatsApp Voice"}
        />
      </div>

      <CallsClient
        initialCampaigns={campaigns}
        initialLogs={logs}
        branches={branches.map((b) => ({ id: b.id, name: b.name }))}
      />
    </Page>
  );
}
