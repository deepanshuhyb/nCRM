import type { Metadata } from "next";
import Link from "next/link";

import { QuickRepliesBar } from "@/components/quick-replies-bar";
import { NotAllowed } from "@/components/not-allowed";
import { TravelLink, Travels } from "@/components/travel";
import { EmptyState, Page, PageHeader, SectionHeader } from "@/components/ui";
import { getMe, getMessageWallet, getMessagingSettings, getStudio, getSummary, listInbox, listQuickReplies, listTemplates } from "@/lib/api-server";
import { formatPhone } from "@/lib/format";

import { BotSettings } from "./bot-settings";
import { KeepFresh } from "./keep-fresh";
import { StartAndTemplates } from "./templates-and-start";
import { MessageWalletCard } from "./wallet-card";
import { channelLabel, whenShort, whoIs } from "./words";

export const metadata: Metadata = { title: "Inbox" };

export default async function InboxPage({ searchParams }: PageProps<"/inbox">) {
  const me = await getMe();
  const studio = me.studio!;
  if (!studio.capabilities.includes("use_inbox")) return <NotAllowed what="the inbox" />;
  const canManage = studio.capabilities.includes("manage_messaging");
  const [params, inbox, settings, summary, templates, quickReplies, studioMeta, wallet] = await Promise.all([
    searchParams,
    listInbox(),
    getMessagingSettings(),
    getSummary(),
    listTemplates(),
    listQuickReplies(),
    getStudio().catch(() => null),
    canManage ? getMessageWallet() : null,
  ]);
  const filter =
    params.filter === "needs_you" ||
    params.filter === "undelivered" ||
    params.filter === "whatsapp" ||
    params.filter === "instagram"
      ? params.filter
      : "all";
  const waiting = inbox.filter((c) => c.needs_staff).length;
  const undelivered = inbox.filter((c) => c.failed_messages > 0).length;
  const waCount = inbox.filter((c) => c.channel === "whatsapp").length;
  const igCount = inbox.filter((c) => c.channel === "instagram").length;
  const visible =
    filter === "needs_you"
      ? inbox.filter((c) => c.needs_staff)
      : filter === "undelivered"
        ? inbox.filter((c) => c.failed_messages > 0)
        : filter === "whatsapp"
          ? inbox.filter((c) => c.channel === "whatsapp")
          : filter === "instagram"
            ? inbox.filter((c) => c.channel === "instagram")
            : inbox;

  return (
    <Page narrow>
      <KeepFresh />
      <PageHeader
        title="Inbox"
        lead={
          inbox.length === 0
            ? "WhatsApp and Instagram messages to the studio land here."
            : waiting > 0
              ? `${waiting} ${waiting === 1 ? "conversation is" : "conversations are"} waiting for a person.`
              : "Nobody is waiting. The bot is answering what it can."
        }
      />

      {!settings.connected && !settings.ig_connected ? (
        <p className="panel panel-attn m-0 p-4 text-sm">
          <strong>This studio has no WhatsApp or Instagram channel yet.</strong> Connect one in{" "}
          <Link href="/studio" className="font-semibold underline">
            Billing &amp; API
          </Link>
          . Until then nothing arrives here.
        </p>
      ) : settings.meta_token_expired ? (
        <p className="panel panel-attn m-0 p-4 text-sm">
          <strong>Meta access token expired (error 190).</strong> Reconnect your Meta channel in{" "}
          <Link href="/studio" className="font-semibold underline">
            Billing &amp; API
          </Link>{" "}
          to resume sending.
        </p>
      ) : !settings.live ? (
        <p className="panel m-0 p-4 text-sm">
          <strong>Test mode.</strong> External Meta channels aren&apos;t connected on this server, so WhatsApp &amp; Instagram replies are saved here and reach nobody.
          {settings.ig_connected ? ` Instagram linked${settings.ig_username ? ` (@${settings.ig_username})` : ""}.` : ""}
        </p>
      ) : null}

      <section aria-label="Conversations" className="panel flex flex-col gap-2 p-3 sm:p-4">
        <nav aria-label="Conversation filters" className="flex flex-wrap gap-1.5 px-1 pb-1">
          <Link
            href="/inbox"
            className={`btn min-h-[40px] text-sm ${filter === "all" ? "btn-dark" : "btn-ghost"}`}
          >
            All ({inbox.length})
          </Link>
          <Link
            href="/inbox?filter=whatsapp"
            className={`btn min-h-[40px] text-sm ${filter === "whatsapp" ? "btn-dark" : "btn-ghost"}`}
          >
            WhatsApp ({waCount})
          </Link>
          <Link
            href="/inbox?filter=instagram"
            className={`btn min-h-[40px] text-sm ${filter === "instagram" ? "btn-dark" : "btn-ghost"}`}
          >
            Instagram ({igCount})
          </Link>
          <Link
            href="/inbox?filter=needs_you"
            className={`btn min-h-[40px] text-sm ${filter === "needs_you" ? "btn-dark" : "btn-ghost"}`}
          >
            Needs you ({waiting})
          </Link>
          <Link
            href="/inbox?filter=undelivered"
            className={`btn min-h-[40px] text-sm ${filter === "undelivered" ? "btn-dark" : "btn-ghost"}`}
          >
            Undelivered ({undelivered})
          </Link>
        </nav>
        {inbox.length === 0 && filter === "all" ? (
          <EmptyState title="No messages yet">When a parent or student writes to the studio&apos;s number, it shows up here.</EmptyState>
        ) : visible.length === 0 ? (
          <EmptyState title={filter === "undelivered" ? "No undelivered messages" : "Nobody is waiting"}>
            {filter === "undelivered"
              ? "Every outgoing WhatsApp message sent without a delivery failure."
              : "Every conversation has been answered or handled by the bot."}
          </EmptyState>
        ) : (
          <ul className="m-0 flex list-none flex-col gap-1.5 p-0" data-live>
            {visible.map((c) => {
              const who = whoIs(c);
              return (
                <li key={c.id}>
                  <TravelLink
                    kind="chat"
                    id={c.id}
                    label={who}
                    href={`/inbox/${c.id}`}
                    className="row grid min-h-[64px] grid-cols-[minmax(0,1fr)_auto] items-center gap-x-3 gap-y-0.5 px-3.5 py-2.5 no-underline"
                  >
                    <span className="flex min-w-0 items-baseline gap-2">
                      <Travels kind="chat" id={c.id}>
                        <span className={`min-w-0 flex-[0_1_auto] truncate ${c.unread > 0 ? "font-extrabold" : "font-bold"}`}>{who}</span>
                      </Travels>
                      {/* The name keeps its room; this line gives way first. */}
                      <span className="caption min-w-0 flex-[1_20_0%] truncate">
                        {c.students ??
                          (c.channel === "instagram"
                            ? c.external_handle
                              ? `@${c.external_handle}`
                              : "Instagram DM"
                            : c.phone
                              ? formatPhone(c.phone)
                              : "Not in your records")}
                      </span>
                    </span>
                    <span className="caption tabular-nums" title={c.last_message_at}>
                      {whenShort(c, summary.today)}
                    </span>
                    <span className={`truncate text-sm ${c.unread > 0 ? "font-semibold" : "soft"}`}>{c.preview ?? ""}</span>
                    <span className="flex items-center justify-end gap-1.5">
                      <span className="tag tag-quiet">{channelLabel(c.channel)}</span>
                      {c.failed_messages > 0 ? <span className="tag tag-attn">Undelivered</span> : null}
                      {c.needs_staff ? <span className="tag tag-attn">Needs you</span> : null}
                      {c.unread > 0 ? (
                        <span className="tag tag-dark tabular-nums">
                          {c.unread}
                          <span className="sr-only"> unread</span>
                        </span>
                      ) : null}
                    </span>
                  </TravelLink>
                </li>
              );
            })}
          </ul>
        )}
      </section>

      <section aria-labelledby="inbox-tools-title" className="flex flex-col gap-3">
        <SectionHeader id="inbox-tools-title" title="Start chats, quick replies, bot &amp; credits" />
        <QuickRepliesBar
          quickReplies={quickReplies}
          canManage={canManage}
          studioName={studio.org_name}
          studioSlug={studioMeta?.slug}
          canReply={false}
        />
        <StartAndTemplates templates={templates} canManage={canManage} />
        <BotSettings settings={settings} canChange={canManage} />
        {wallet ? <MessageWalletCard wallet={wallet} canTopUp={studio.capabilities.includes("manage_billing")} /> : null}
      </section>
    </Page>
  );
}
