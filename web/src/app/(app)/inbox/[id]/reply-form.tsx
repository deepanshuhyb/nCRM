"use client";

import { useRouter } from "next/navigation";
import { useEffect, useRef, useState, useTransition, type FormEvent } from "react";

import { ApiError, apiSend } from "@/lib/api-client";
import type { WaTemplate } from "@/lib/types";

/** Write back as the studio, or send an approved template outside the 24h window. */
export function ReplyForm({
  id,
  canReply,
  who,
  templates,
}: {
  id: string;
  canReply: boolean;
  who: string;
  templates: WaTemplate[];
}) {
  const approved = templates.filter((t) => t.approved);
  const router = useRouter();
  const [text, setText] = useState("");
  const [templateId, setTemplateId] = useState(approved[0]?.id ?? "");
  const [params, setParams] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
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

  async function send(e: FormEvent) {
    e.preventDefault();
    if (!text.trim()) return setError("Write a message first.");
    setBusy(true);
    setError(null);
    try {
      await apiSend("POST", `/inbox/${id}/reply`, { text });
      setText("");
      startTransition(() => router.refresh());
    } catch (err) {
      setError(err instanceof ApiError ? err.message : "Couldn't send that. Try again.");
    } finally {
      setBusy(false);
    }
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
            WhatsApp only delivers free-form replies within 24 hours of {who}&apos;s last message. You can still send an approved template.
          </p>
        </div>
        {approved.length === 0 ? (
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
        )}
      </div>
    );
  }

  return (
    <form onSubmit={send} noValidate className="panel flex flex-col gap-2 p-4">
      <label htmlFor="reply-text" className="field-label">
        Reply to {who}
      </label>
      <textarea
        id="reply-text"
        className="field min-h-[88px]"
        maxLength={1000}
        value={text}
        placeholder="Write a message"
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => {
          // Ctrl or Cmd + Enter sends, as in most chat tools.
          if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) e.currentTarget.form?.requestSubmit();
        }}
      />
      <div className="flex flex-wrap items-center justify-between gap-3">
        <p role="alert" className="field-error m-0 min-h-[1.2em]">
          {error}
        </p>
        <button type="submit" className="btn btn-primary" disabled={busy}>
          {busy ? "Sending…" : "Send on WhatsApp"}
        </button>
      </div>
      <div ref={end} />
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
