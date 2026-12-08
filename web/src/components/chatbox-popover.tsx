"use client";

import Link from "next/link";
import { useEffect, useState, type FormEvent } from "react";

import { Icon } from "@/components/icons";
import { QuickRepliesBar } from "@/components/quick-replies-bar";
import { ApiError, apiSend } from "@/lib/api-client";
import { formatPhone } from "@/lib/format";
import { channelLabel, whoIs } from "@/lib/inbox-words";
import type { Conversation, QuickReply, Thread } from "@/lib/types";

function displayTitle(c: Pick<Conversation, "channel" | "contact_name" | "profile_name" | "external_handle" | "external_user_id" | "phone">): string {
  return whoIs(c);
}

export function ChatboxPopover({
  studioName,
  studioSlug,
  canManageMessaging,
}: {
  studioName: string;
  studioSlug?: string;
  canManageMessaging: boolean;
}) {
  const [open, setOpen] = useState(false);
  const [filter, setFilter] = useState<"all" | "whatsapp" | "instagram" | "needs_you">("all");
  const [inbox, setInbox] = useState<Conversation[]>([]);
  const [quickReplies, setQuickReplies] = useState<QuickReply[]>([]);
  const [activeThread, setActiveThread] = useState<Thread | null>(null);
  const [replyText, setReplyText] = useState("");
  const [showTemplates, setShowTemplates] = useState(false);
  const [loading, setLoading] = useState(false);
  const [sending, setSending] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const activeThreadId = activeThread?.id ?? null;

  useEffect(() => {
    let mounted = true;
    const loadSummary = () => {
      apiSend<Conversation[]>("GET", "/inbox")
        .then((rows) => {
          if (mounted) setInbox(rows);
        })
        .catch(() => {});
      if (open && activeThreadId) {
        apiSend<Thread>("GET", `/inbox/${activeThreadId}`)
          .then((t) => {
            if (mounted) setActiveThread(t);
          })
          .catch(() => {});
      }
    };
    loadSummary();
    const timer = setInterval(loadSummary, open ? 5_000 : 30_000);
    return () => {
      mounted = false;
      clearInterval(timer);
    };
  }, [open, activeThreadId]);

  useEffect(() => {
    if (!open) return;
    function onKey(e: KeyboardEvent) {
      if (e.key === "Escape") setOpen(false);
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open]);

  async function refreshAll() {
    setLoading(true);
    setError(null);
    try {
      const [rows, qrs] = await Promise.all([
        apiSend<Conversation[]>("GET", "/inbox"),
        apiSend<QuickReply[]>("GET", "/inbox/quick-replies"),
      ]);
      setInbox(rows);
      setQuickReplies(qrs);
    } catch (err) {
      setError(err instanceof ApiError ? err.message : "Couldn't load conversations.");
    } finally {
      setLoading(false);
    }
  }

  function toggleOpen() {
    const next = !open;
    setOpen(next);
    if (next) {
      void refreshAll();
    }
  }

  async function openThread(id: string) {
    setLoading(true);
    setError(null);
    try {
      const t = await apiSend<Thread>("GET", `/inbox/${id}`);
      setActiveThread(t);
      setReplyText("");
      setInbox((prev) => prev.map((c) => (c.id === id ? { ...c, unread: 0 } : c)));
    } catch (err) {
      setError(err instanceof ApiError ? err.message : "Couldn't open conversation.");
    } finally {
      setLoading(false);
    }
  }

  async function sendText(text: string) {
    if (!activeThread || !text.trim()) return;
    setSending(true);
    setError(null);
    try {
      const updated = await apiSend<Thread>("POST", `/inbox/${activeThread.id}/reply`, {
        text: text.trim(),
      });
      setActiveThread(updated);
      setReplyText("");
      setInbox((prev) =>
        prev.map((c) =>
          c.id === updated.id
            ? {
                ...c,
                needs_staff: updated.needs_staff,
                unread: updated.unread,
                bot_paused: updated.bot_paused,
                last_message_at: updated.last_message_at,
                last_on: updated.last_on,
                last_at: updated.last_at,
                preview: updated.preview,
              }
            : c,
        ),
      );
    } catch (err) {
      setError(err instanceof ApiError ? err.message : "Couldn't send reply.");
    } finally {
      setSending(false);
    }
  }

  async function onSubmitReply(e: FormEvent) {
    e.preventDefault();
    if (!replyText.trim()) {
      setError("Write a message first.");
      return;
    }
    await sendText(replyText);
  }

  async function handBack() {
    if (!activeThread) return;
    setSending(true);
    setError(null);
    try {
      const updated = await apiSend<Thread>("POST", `/inbox/${activeThread.id}/hand-back`);
      setActiveThread(updated);
      setInbox((prev) =>
        prev.map((c) =>
          c.id === updated.id
            ? { ...c, needs_staff: updated.needs_staff, bot_paused: updated.bot_paused }
            : c,
        ),
      );
    } catch (err) {
      setError(err instanceof ApiError ? err.message : "Couldn't hand back to bot.");
    } finally {
      setSending(false);
    }
  }

  const unreadTotal = inbox.reduce((acc, c) => acc + c.unread, 0);
  const waitingTotal = inbox.filter((c) => c.needs_staff).length;
  const visibleThreads =
    filter === "needs_you"
      ? inbox.filter((c) => c.needs_staff)
      : filter === "whatsapp"
        ? inbox.filter((c) => c.channel === "whatsapp")
        : filter === "instagram"
          ? inbox.filter((c) => c.channel === "instagram")
          : inbox;

  return (
    <div className="relative inline-flex items-center">
      <button
        type="button"
        className="btn btn-quiet min-h-[40px] gap-2"
        onClick={toggleOpen}
        aria-expanded={open}
        aria-haspopup="dialog"
      >
        <Icon name="inbox" size={18} />
        <span>Chatbox</span>
        {unreadTotal > 0 ? (
          <span className="tag tag-accent">{unreadTotal}</span>
        ) : waitingTotal > 0 ? (
          <span className="tag tag-attn">{waitingTotal} waiting</span>
        ) : null}
      </button>

      {open ? (
        <div
          role="dialog"
          aria-modal="false"
          aria-label="Academy Chatbox"
          className="panel fixed right-3 top-14 z-50 flex max-h-[calc(100dvh-4.5rem)] w-[min(430px,calc(100vw-1.5rem))] flex-col gap-3 overflow-y-auto p-4 shadow-xl"
        >
          <div className="flex flex-wrap items-center justify-between gap-2 border-b border-(--line) pb-2.5">
            {activeThread ? (
              <div className="flex flex-wrap items-center gap-2">
                <button
                  type="button"
                  className="btn btn-quiet min-h-[40px] text-xs"
                  onClick={() => setActiveThread(null)}
                >
                  Back
                </button>
                <div className="min-w-0">
                  <p className="m-0 text-sm font-bold break-words">
                    {displayTitle(activeThread)}{" "}
                    <span className="tag tag-quiet ml-1">{channelLabel(activeThread.channel)}</span>
                  </p>
                  <p className="muted m-0 text-xs">
                    {activeThread.phone
                      ? formatPhone(activeThread.phone)
                      : activeThread.external_handle
                        ? `@${activeThread.external_handle}`
                        : "Instagram DM"}
                  </p>
                </div>
              </div>
            ) : (
              <div>
                <h2 className="h-card m-0">Chatbox</h2>
                <p className="muted m-0 text-xs">WhatsApp &amp; Instagram DMs across your studio</p>
              </div>
            )}
            <div className="flex items-center gap-1.5">
              <Link
                href={activeThread ? `/inbox/${activeThread.id}` : "/inbox"}
                onClick={() => setOpen(false)}
                className="btn btn-ghost min-h-[40px] inline-flex items-center text-xs"
              >
                {activeThread ? "Full thread" : "Full inbox"}
              </Link>
              <button
                type="button"
                className="btn btn-quiet min-h-[40px] text-xs"
                onClick={() => setOpen(false)}
              >
                Close
              </button>
            </div>
          </div>

          {error ? (
            <p role="alert" className="field-error m-0 text-sm">
              {error}
            </p>
          ) : null}

          {!activeThread ? (
            <>
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex flex-wrap gap-1.5">
                  <button
                    type="button"
                    className={`btn min-h-[40px] text-xs ${filter === "all" ? "btn-dark" : "btn-quiet"}`}
                    onClick={() => setFilter("all")}
                  >
                    All ({inbox.length})
                  </button>
                  <button
                    type="button"
                    className={`btn min-h-[40px] text-xs ${filter === "whatsapp" ? "btn-dark" : "btn-quiet"}`}
                    onClick={() => setFilter("whatsapp")}
                  >
                    WhatsApp
                  </button>
                  <button
                    type="button"
                    className={`btn min-h-[40px] text-xs ${filter === "instagram" ? "btn-dark" : "btn-quiet"}`}
                    onClick={() => setFilter("instagram")}
                  >
                    Instagram
                  </button>
                  <button
                    type="button"
                    className={`btn min-h-[40px] text-xs ${filter === "needs_you" ? "btn-dark" : "btn-quiet"}`}
                    onClick={() => setFilter("needs_you")}
                  >
                    Needs team ({waitingTotal})
                  </button>
                </div>
                <button
                  type="button"
                  className="btn btn-ghost min-h-[40px] text-xs"
                  disabled={loading}
                  onClick={() => void refreshAll()}
                >
                  {loading ? "Refreshing…" : "Refresh"}
                </button>
              </div>

              {visibleThreads.length === 0 ? (
                <p className="soft m-0 py-4 text-sm">
                  {loading ? "Loading conversations…" : "No conversations in this view."}
                </p>
              ) : (
                <ul className="m-0 flex list-none flex-col gap-2 p-0">
                  {visibleThreads.slice(0, 20).map((c) => (
                    <li key={c.id}>
                      <button
                        type="button"
                        onClick={() => void openThread(c.id)}
                        className="row flex w-full min-h-[44px] flex-col items-stretch gap-1 p-3 text-left"
                      >
                        <div className="flex flex-wrap items-center justify-between gap-2">
                          <span className="text-sm font-bold break-words">{displayTitle(c)}</span>
                          <span className="muted text-xs">{c.last_at}</span>
                        </div>
                        <div className="flex flex-wrap items-center justify-between gap-2">
                          <span className="soft text-xs break-words">
                            {c.preview ?? "No messages yet"}
                          </span>
                          <span className="flex flex-wrap gap-1">
                            <span className="tag tag-quiet">{channelLabel(c.channel)}</span>
                            {c.unread > 0 ? <span className="tag tag-accent">{c.unread}</span> : null}
                            {c.needs_staff ? <span className="tag tag-attn">Needs reply</span> : null}
                          </span>
                        </div>
                      </button>
                    </li>
                  ))}
                </ul>
              )}
            </>
          ) : (
            <div className="flex flex-col gap-3">
              {activeThread.needs_staff || activeThread.bot_paused ? (
                <div className="panel panel-attn flex flex-wrap items-center justify-between gap-2 p-2.5 text-xs">
                  <span>{activeThread.needs_staff ? "Bot handed over to team." : "Bot paused during staff reply."}</span>
                  <button
                    type="button"
                    className="btn btn-ghost min-h-[40px] text-xs"
                    disabled={sending}
                    onClick={() => void handBack()}
                  >
                    Hand back to bot
                  </button>
                </div>
              ) : null}

              <ol className="m-0 flex max-h-56 list-none flex-col gap-2 overflow-y-auto rounded-lg border border-(--line) p-2.5">
                {activeThread.messages.map((m) => (
                  <li
                    key={m.id}
                    className="bubble"
                    data-from={m.direction === "in" ? "them" : m.author === "bot" ? "bot" : "us"}
                  >
                    <p className="m-0 whitespace-pre-wrap break-words text-sm">{m.body}</p>
                    <p className="bubble-meta m-0">
                      {m.direction === "out" ? `${m.author === "bot" ? "Bot" : (m.staff_name ?? "Team")} · ` : ""}
                      {m.at_time}
                    </p>
                  </li>
                ))}
              </ol>

              {activeThread.can_reply ? (
                <form onSubmit={onSubmitReply} className="flex flex-col gap-2">
                  <textarea
                    aria-label={`Reply to ${displayTitle(activeThread)}`}
                    className="field min-h-[68px]"
                    maxLength={1000}
                    placeholder={
                      activeThread.channel === "instagram"
                        ? "Write an Instagram DM reply…"
                        : "Write a quick WhatsApp reply…"
                    }
                    value={replyText}
                    onChange={(e) => setReplyText(e.target.value)}
                  />
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <button
                      type="button"
                      className="btn btn-quiet min-h-[40px] text-xs"
                      onClick={() => setShowTemplates((v) => !v)}
                    >
                      {showTemplates ? "Hide quick replies" : `Quick replies (${quickReplies.length})`}
                    </button>
                    <button type="submit" className="btn btn-primary min-h-[40px] text-sm" disabled={sending}>
                      {sending ? "Sending…" : `Send on ${channelLabel(activeThread.channel)}`}
                    </button>
                  </div>
                </form>
              ) : (
                <p className="soft m-0 text-xs">
                  {activeThread.channel === "instagram" ? (
                    <>
                      24-hour Instagram DM reply window closed — wait for {displayTitle(activeThread)} to message again or view the{" "}
                      <Link href={`/inbox/${activeThread.id}`} onClick={() => setOpen(false)} className="underline">
                        full thread
                      </Link>
                      .
                    </>
                  ) : (
                    <>
                      24-hour reply window closed — open the{" "}
                      <Link href={`/inbox/${activeThread.id}`} onClick={() => setOpen(false)} className="underline">
                        full thread
                      </Link>{" "}
                      to send an approved WhatsApp template.
                    </>
                  )}
                </p>
              )}

              {showTemplates ? (
                <QuickRepliesBar
                  quickReplies={quickReplies}
                  canManage={canManageMessaging}
                  recipientName={activeThread.contact_name ?? activeThread.profile_name}
                  studioName={studioName}
                  studioSlug={studioSlug}
                  busy={sending}
                  canReply={activeThread.can_reply}
                  onInsert={(txt) => setReplyText(txt)}
                  onQuickSend={sendText}
                  onQuickRepliesChanged={setQuickReplies}
                />
              ) : null}
            </div>
          )}
        </div>
      ) : null}
    </div>
  );
}
