"use client";

import { useRouter } from "next/navigation";
import { useEffect, useRef, useState, useTransition, type FormEvent } from "react";

import { QuickRepliesBar } from "@/components/quick-replies-bar";
import { ApiError, apiSend } from "@/lib/api-client";
import { channelLabel } from "@/lib/inbox-words";
import type { ApiErrorBody, InboxChannel, QuickReply, WaTemplate } from "@/lib/types";

/** Write back as the studio, upload media, pick quick replies, or send an approved template. */
export function ReplyForm({
  id,
  channel = "whatsapp",
  canReply,
  who,
  recipientName,
  studioName,
  studioSlug,
  canManage,
  templates,
  quickReplies,
}: {
  id: string;
  channel?: InboxChannel;
  canReply: boolean;
  who: string;
  recipientName?: string | null;
  studioName: string;
  studioSlug?: string;
  canManage: boolean;
  templates: WaTemplate[];
  quickReplies: QuickReply[];
}) {
  const approved = templates.filter((t) => t.approved);
  const router = useRouter();
  const [text, setText] = useState("");
  const [templateId, setTemplateId] = useState(approved[0]?.id ?? "");
  const [params, setParams] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [mediaFile, setMediaFile] = useState<File | null>(null);
  const fileRef = useRef<HTMLInputElement>(null);
  const [, startTransition] = useTransition();
  const end = useRef<HTMLDivElement>(null);

  const selected = approved.find((t) => t.id === templateId) ?? approved[0];
  const paramValues = selected
    ? Array.from({ length: selected.param_count }, (_, i) => params[i] ?? "")
    : [];

  // Open on the newest message, like any chat.
  useEffect(() => {
    end.current?.scrollIntoView({ block: "end" });
  }, []);

  async function sendText(bodyText: string) {
    if (!bodyText.trim()) return setError("Write a message first.");
    setBusy(true);
    setError(null);
    try {
      await apiSend("POST", `/inbox/${id}/reply`, { text: bodyText.trim() });
      setText("");
      startTransition(() => router.refresh());
    } catch (err) {
      setError(err instanceof ApiError ? err.message : "Couldn't send that. Try again.");
    } finally {
      setBusy(false);
    }
  }

  async function sendMedia() {
    if (!mediaFile) return;
    setBusy(true);
    setError(null);
    try {
      const qs = new URLSearchParams({ filename: mediaFile.name });
      if (text.trim()) qs.set("caption", text.trim());
      const res = await fetch(`/api/inbox/${encodeURIComponent(id)}/media?${qs.toString()}`, {
        method: "POST",
        headers: { "content-type": mediaFile.type || "application/octet-stream" },
        body: mediaFile,
      });
      if (!res.ok) {
        const body = (await res.json().catch(() => null)) as ApiErrorBody | null;
        throw new ApiError(res.status, body?.error?.code ?? "unknown", body?.error?.message ?? "Couldn't upload media.");
      }
      setText("");
      setMediaFile(null);
      if (fileRef.current) fileRef.current.value = "";
      startTransition(() => router.refresh());
    } catch (err) {
      setError(err instanceof ApiError ? err.message : "Couldn't upload that attachment.");
    } finally {
      setBusy(false);
    }
  }

  async function send(e: FormEvent) {
    e.preventDefault();
    if (mediaFile) {
      await sendMedia();
      return;
    }
    await sendText(text);
  }

  async function sendTemplate(e: FormEvent) {
    e.preventDefault();
    if (!selected) return setError("No approved template available.");
    setBusy(true);
    setError(null);
    try {
      await apiSend("POST", `/inbox/${id}/template`, {
        template_id: selected.id,
        params: paramValues,
      });
      setParams([]);
      startTransition(() => router.refresh());
    } catch (err) {
      setError(err instanceof ApiError ? err.message : "Couldn't send that template.");
    } finally {
      setBusy(false);
    }
  }

  if (!canReply) {
    return (
      <div ref={end} className="panel flex flex-col gap-3 p-4">
        <div>
          <p className="m-0 text-sm font-semibold">24-hour free-form window closed</p>
          <p className="soft m-0 mt-1 text-sm">
            {channel === "instagram"
              ? `Meta only delivers Instagram DM replies within 24 hours of ${who}'s last message.`
              : `WhatsApp only delivers free-form replies within 24 hours of ${who}'s last message. You can still send an approved template.`}
          </p>
        </div>
        {channel === "whatsapp" ? (
          approved.length === 0 ? (
            <p className="caption m-0">No approved templates configured yet — add one on the Inbox page.</p>
          ) : (
          <form onSubmit={sendTemplate} className="flex flex-col gap-3 border-t border-(--line) pt-3">
            <label className="flex flex-col gap-1">
              <span className="field-label">Approved template</span>
              <select
                className="select w-full"
                style={{ minHeight: 50 }}
                value={selected?.id ?? ""}
                onChange={(e) => {
                  setTemplateId(e.target.value);
                  setParams([]);
                }}
              >
                {approved.map((t) => (
                  <option key={t.id} value={t.id}>
                    {t.name} ({t.language})
                  </option>
                ))}
              </select>
            </label>
            {selected && selected.param_count > 0 ? (
              <div className="grid gap-2 sm:grid-cols-2">
                {paramValues.map((val, idx) => (
                  <label key={idx} className="flex flex-col gap-1">
                    <span className="field-label">{`Value {{${idx + 1}}}`}</span>
                    <input
                      className="field"
                      value={val}
                      onChange={(e) => {
                        const next = [...paramValues];
                        next[idx] = e.target.value;
                        setParams(next);
                      }}
                      required
                    />
                  </label>
                ))}
              </div>
            ) : null}
            {selected ? (
              <p className="soft m-0 rounded-lg border border-(--line) p-3 text-sm whitespace-pre-wrap">
                {paramValues.reduce(
                  (acc, val, idx) => acc.replaceAll(`{{${idx + 1}}}`, val.trim() || `{{${idx + 1}}}`),
                  selected.body,
                )}
              </p>
            ) : null}
            <div className="flex flex-wrap items-center justify-between gap-2">
              <p role="alert" className="field-error m-0">
                {error}
              </p>
              <button type="submit" className="btn btn-primary" disabled={busy}>
                {busy ? "Sending…" : "Send template on WhatsApp"}
              </button>
            </div>
          </form>
        )
        ) : null}
        <QuickRepliesBar
          quickReplies={quickReplies}
          canManage={canManage}
          recipientName={recipientName ?? who}
          studioName={studioName}
          studioSlug={studioSlug}
          busy={busy}
          canReply={false}
        />
      </div>
    );
  }

  return (
    <div className="flex flex-col gap-3">
      <form onSubmit={send} noValidate className="panel flex flex-col gap-2.5 p-4">
        <label htmlFor="reply-text" className="field-label">
          Reply to {who}
        </label>
        <textarea
          id="reply-text"
          className="field min-h-[88px]"
          maxLength={1000}
          value={text}
          placeholder={mediaFile ? "Optional caption for attachment" : "Write a message"}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            // Ctrl or Cmd + Enter sends, as in most chat tools.
            if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) e.currentTarget.form?.requestSubmit();
          }}
        />
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex flex-wrap items-center gap-2">
            <label className="btn btn-quiet min-h-[40px] cursor-pointer text-xs">
              <span>{mediaFile ? `Attached: ${mediaFile.name}` : "Attach image / PDF"}</span>
              <input
                ref={fileRef}
                type="file"
                className="sr-only"
                accept="image/png,image/jpeg,image/webp,application/pdf,audio/mpeg,audio/ogg,video/mp4"
                onChange={(e) => setMediaFile(e.target.files?.[0] ?? null)}
              />
            </label>
            {mediaFile ? (
              <button
                type="button"
                className="btn btn-ghost min-h-[40px] text-xs"
                onClick={() => {
                  setMediaFile(null);
                  if (fileRef.current) fileRef.current.value = "";
                }}
              >
                Clear file
              </button>
            ) : null}
          </div>
          <button type="submit" className="btn btn-primary min-h-[40px]" disabled={busy}>
            {busy ? "Sending…" : mediaFile ? "Send attachment" : `Send on ${channelLabel(channel)}`}
          </button>
        </div>
        {error ? (
          <p role="alert" className="field-error m-0">
            {error}
          </p>
        ) : null}
        <div ref={end} />
      </form>

      <QuickRepliesBar
        quickReplies={quickReplies}
        canManage={canManage}
        recipientName={recipientName ?? who}
        studioName={studioName}
        studioSlug={studioSlug}
        busy={busy}
        canReply={true}
        onInsert={(resolved) => setText(resolved)}
        onQuickSend={sendText}
      />
    </div>
  );
}

/** Link a phone number onto an unlinked omnichannel / Instagram thread. */
export function LinkContactForm({ id }: { id: string }) {
  const router = useRouter();
  const [phone, setPhone] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function link(e: FormEvent) {
    e.preventDefault();
    if (!phone.trim()) {
      setError("Enter a 10-digit mobile number.");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await apiSend("POST", `/inbox/${id}/link-contact`, { phone: phone.trim() });
      setPhone("");
      router.refresh();
    } catch (err) {
      setError(err instanceof ApiError ? err.message : "Couldn't link that number.");
    } finally {
      setBusy(false);
    }
  }

  return (
    <form onSubmit={link} className="panel flex flex-wrap items-end gap-2.5 p-3.5 sm:p-4">
      <label className="flex min-w-0 flex-1 flex-col gap-1">
        <span className="field-label">Link mobile number (connect to student / CRM lead)</span>
        <input
          type="tel"
          className="field min-h-[40px]"
          placeholder="10-digit mobile"
          value={phone}
          onChange={(e) => setPhone(e.target.value)}
        />
      </label>
      <button type="submit" className="btn btn-quiet min-h-[40px] text-sm" disabled={busy}>
        {busy ? "Linking…" : "Link phone"}
      </button>
      {error ? (
        <p role="alert" className="field-error m-0 w-full text-sm">
          {error}
        </p>
      ) : null}
    </form>
  );
}

/** Let the bot answer in this conversation again. */
export function HandBack({ id }: { id: string }) {
  const router = useRouter();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function handBack() {
    setBusy(true);
    setError(null);
    try {
      await apiSend("POST", `/inbox/${id}/hand-back`);
      router.refresh();
    } catch (err) {
      setError(err instanceof ApiError ? err.message : "Couldn't do that. Try again.");
    } finally {
      setBusy(false);
    }
  }

  return (
    <span className="flex flex-wrap items-center gap-2">
      {error ? (
        <span role="alert" className="field-error">
          {error}
        </span>
      ) : null}
      <button type="button" className="btn btn-ghost" disabled={busy} onClick={handBack}>
        {busy ? "Handing back…" : "Hand back to the bot"}
      </button>
    </span>
  );
}
