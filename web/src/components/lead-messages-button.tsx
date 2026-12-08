"use client";

import Link from "next/link";
import { useState } from "react";

import { ApiError, apiSend } from "@/lib/api-client";
import { formatPhone } from "@/lib/format";
import { channelLabel } from "@/lib/inbox-words";
import type { EntityMessages, Thread } from "@/lib/types";

export function LeadMessagesButton({
  leadId,
  leadName,
  hasPhone,
  hasIg = false,
}: {
  leadId: string;
  leadName: string;
  hasPhone: boolean;
  hasIg?: boolean;
}) {
  const [open, setOpen] = useState(false);
  const [loading, setLoading] = useState(false);
  const [threads, setThreads] = useState<Thread[]>([]);
  const [error, setError] = useState<string | null>(null);

  if (!hasPhone && !hasIg) return null;

  async function openDrawer() {
    setOpen(true);
    setLoading(true);
    setError(null);
    try {
      const res = await apiSend<EntityMessages>("GET", `/leads/${leadId}/messages`);
      setThreads(res.threads);
    } catch (err) {
      setError(err instanceof ApiError ? err.message : "Could not load messages.");
    } finally {
      setLoading(false);
    }
  }

  return (
    <>
      <button type="button" className="btn btn-quiet min-h-[40px] text-sm" onClick={() => void openDrawer()}>
        Messages
      </button>

      {open ? (
        <div
          role="dialog"
          aria-modal="true"
          aria-label={`Messages with ${leadName}`}
          className="fixed inset-0 z-50 flex items-center justify-center bg-black/55 p-4"
        >
          <div className="panel flex max-h-[85dvh] w-full max-w-lg flex-col gap-3 overflow-y-auto p-5">
            <div className="flex items-start justify-between gap-3 border-b border-(--line) pb-3">
              <div>
                <h2 className="h-section m-0">Messages · {leadName}</h2>
                <p className="muted m-0 mt-0.5 text-xs">Studio conversation log</p>
              </div>
              <button type="button" className="btn btn-quiet min-h-[40px]" onClick={() => setOpen(false)}>
                Close
              </button>
            </div>

            {error ? (
              <p role="alert" className="field-error m-0 text-sm">
                {error}
              </p>
            ) : loading ? (
              <p className="soft m-0 py-4 text-sm">Loading conversation log…</p>
            ) : threads.length === 0 ? (
              <p className="soft m-0 py-4 text-sm">
                No WhatsApp or Instagram messages logged for this lead yet.
              </p>
            ) : (
              <div className="flex flex-col gap-4">
                {threads.map((t) => (
                  <section key={t.id} className="flex flex-col gap-2 rounded-lg border border-(--line) p-3">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="tag tag-quiet">{channelLabel(t.channel)}</span>
                        <span className="text-sm font-bold">
                          {t.phone ? formatPhone(t.phone) : t.external_handle ? `@${t.external_handle}` : "Instagram DM"}
                        </span>
                      </div>
                      <Link
                        href={`/inbox/${t.id}`}
                        className="btn btn-quiet min-h-[40px] inline-flex items-center text-xs"
                        onClick={() => setOpen(false)}
                      >
                        Open in Inbox
                      </Link>
                    </div>
                    <ol className="m-0 flex max-h-60 list-none flex-col gap-2 overflow-y-auto p-0">
                      {t.messages.map((m) => (
                        <li
                          key={m.id}
                          className="bubble"
                          data-from={m.direction === "in" ? "them" : m.author === "bot" ? "bot" : "us"}
                        >
                          <p className="m-0 whitespace-pre-wrap break-words text-sm">{m.body}</p>
                          <p className="bubble-meta m-0">
                            {m.direction === "out" ? `${m.author === "bot" ? "Bot" : (m.staff_name ?? "Team")} · ` : ""}
                            {m.on_date} {m.at_time}
                          </p>
                        </li>
                      ))}
                    </ol>
                  </section>
                ))}
              </div>
            )}
          </div>
        </div>
      ) : null}
    </>
  );
}
