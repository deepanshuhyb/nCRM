import type { Metadata } from "next";

import { NotAllowed } from "@/components/not-allowed";
import { Travels } from "@/components/travel";
import { Page, PageHeader } from "@/components/ui";
import { getMe, getStudio, getSummary, getThread, listQuickReplies, listTemplates } from "@/lib/api-server";
import { formatPhone } from "@/lib/format";
import type { ChatMessage } from "@/lib/types";

import { KeepFresh } from "../keep-fresh";
import { channelLabel, dayLabel, whoIs } from "../words";
import { HandBack, LinkContactForm, ReplyForm } from "./reply-form";
import { ClickToCallButton } from "@/components/click-to-call-button";

export const metadata: Metadata = { title: "Conversation" };

const STATUS: Record<ChatMessage["status"], string> = {
  received: "",
  queued: "Sending…",
  sending: "Sending…",
  sent: "Sent",
  delivered: "Delivered",
  read: "Read",
  failed: "Not delivered",
};

function failedReason(code: number | null): string | null {
  if (code === null) return null;
  if (code === 402) return "Out of WhatsApp credits — top up on Inbox or Studio";
  if (code === 190) return "WhatsApp token expired — reconnect on Studio settings";
  if (code === 131026) return "Number is not registered on WhatsApp";
  if (code === 131047) return "24-hour reply window closed — send an approved template";
  return `Error ${code}`;
}

export default async function ThreadPage({ params }: { params: Promise<{ id: string }> }) {
  const { id } = await params;
  const me = await getMe();
  const studio = me.studio!;
  if (!studio.capabilities.includes("use_inbox")) return <NotAllowed what="the inbox" />;
  const [thread, summary, templates, quickReplies, studioMeta] = await Promise.all([
    getThread(id),
    getSummary(),
    listTemplates(),
    listQuickReplies(),
    getStudio().catch(() => null),
  ]);
  const who = whoIs(thread);

  // Messages grouped under the day they were sent, in the studio's time.
  const days: { day: string; messages: ChatMessage[] }[] = [];
  for (const m of thread.messages) {
    const day = m.on_date;
    if (days.length === 0 || days[days.length - 1].day !== day) days.push({ day, messages: [] });
    days[days.length - 1].messages.push(m);
  }

  return (
    <Page narrow>
      <KeepFresh />
      <PageHeader
        back={{ href: "/inbox", label: "Inbox" }}
        title={
          <Travels kind="chat" id={thread.id}>
            <h1 className="h-page">{who}</h1>
          </Travels>
        }
        lead={
          thread.contact_name
            ? `${thread.students ? `${thread.students} · ` : ""}${thread.phone ? formatPhone(thread.phone) : thread.external_handle ? `@${thread.external_handle}` : ""}`
            : thread.channel === "instagram"
              ? `Instagram DM${thread.external_handle ? ` (@${thread.external_handle})` : ""}${thread.phone ? ` · ${formatPhone(thread.phone)}` : " · no phone linked yet"}`
              : `Not in your records${thread.profile_name ? `. On WhatsApp they go by "${thread.profile_name}"` : ""}.`
        }
      >
        <span className="tag tag-quiet">{channelLabel(thread.channel)}</span>
        {thread.phone ? <ClickToCallButton toPhone={thread.phone} label="Call" /> : null}
      </PageHeader>

      {thread.channel === "instagram" && !thread.phone ? <LinkContactForm id={thread.id} /> : null}

      {thread.needs_staff || thread.bot_paused ? (
        <div className={`panel flex flex-wrap items-center justify-between gap-3 p-4 ${thread.needs_staff ? "panel-attn" : ""}`}>
          <p className="m-0 text-sm font-semibold">
            {thread.needs_staff ? "The bot passed this to you and is staying quiet." : "You're answering here, so the bot is staying quiet."}
          </p>
          <HandBack id={thread.id} />
        </div>
      ) : null}

      <section aria-label="Messages" className="panel flex flex-col gap-4 p-4 sm:p-5">
        {days.map((d) => (
          <div key={d.day} className="flex flex-col gap-2">
            <p className="caption m-0 text-center font-semibold">{d.day === summary.today ? "Today" : dayLabel(d.day)}</p>
            <ol className="m-0 flex list-none flex-col gap-2 p-0">
              {d.messages.map((m) => (
                <li key={m.id} className="bubble" data-from={m.direction === "in" ? "them" : m.author === "bot" ? "bot" : "us"}>
                  <p className="m-0 whitespace-pre-wrap break-words">{m.body}</p>
                  {m.media_id ? (
                    m.media_mime?.startsWith("image/") ? (
                      <a href={`/api/inbox/media/${m.id}`} target="_blank" rel="noreferrer" className="mt-2 block">
                        {/* eslint-disable-next-line @next/next/no-img-element */}
                        <img
                          src={`/api/inbox/media/${m.id}`}
                          alt={m.media_filename ?? "Photo attachment"}
                          className="max-h-64 max-w-full rounded-lg border border-(--line) object-contain"
                        />
                      </a>
                    ) : m.media_mime?.startsWith("audio/") ? (
                      <audio controls preload="none" src={`/api/inbox/media/${m.id}`} className="mt-2 max-w-full" />
                    ) : m.media_mime === "video/mp4" ? (
                      <video controls preload="none" src={`/api/inbox/media/${m.id}`} className="mt-2 max-h-64 max-w-full rounded-lg" />
                    ) : (
                      <a
                        href={`/api/inbox/media/${m.id}`}
                        className="mt-2 inline-flex items-center gap-2 rounded-lg border border-(--line-strong) px-3 py-1.5 text-sm font-medium underline"
                        download={m.media_filename ?? "attachment"}
                      >
                        {m.media_filename ?? "Download attachment"}
                      </a>
                    )
                  ) : null}
                  <p className="bubble-meta m-0">
                    {m.direction === "out" ? `${m.author === "bot" ? "Bot" : (m.staff_name ?? "Team")} · ` : ""}
                    {m.at_time}
                    {STATUS[m.status] ? ` · ${STATUS[m.status]}` : ""}
                    {m.status === "failed" && failedReason(m.error_code) ? ` (${failedReason(m.error_code)})` : ""}
                  </p>
                </li>
              ))}
            </ol>
          </div>
        ))}
      </section>

      <ReplyForm
        id={thread.id}
        channel={thread.channel}
        canReply={thread.can_reply}
        who={who}
        recipientName={thread.contact_name ?? thread.profile_name}
        studioName={studio.org_name}
        studioSlug={studioMeta?.slug}
        canManage={studio.capabilities.includes("manage_messaging")}
        templates={templates}
        quickReplies={quickReplies}
      />
    </Page>
  );
}
