"use client";

import { useState, type FormEvent } from "react";

import { ApiError, apiSend } from "@/lib/api-client";
import { fillQuickReplyVariables, filterQuickReplies, QUICK_REPLY_CATEGORY_LABEL } from "@/lib/quick-replies";
import type { QuickReply, QuickReplyCategory } from "@/lib/types";

const CATEGORIES: { value: QuickReplyCategory | "all"; label: string }[] = [
  { value: "all", label: "All" },
  { value: "fees", label: "Fees" },
  { value: "trial", label: "Trial" },
  { value: "schedule", label: "Schedule" },
  { value: "general", label: "General" },
];

export function QuickRepliesBar({
  quickReplies: initialItems,
  canManage,
  recipientName,
  studioName,
  studioSlug,
  busy = false,
  canReply = true,
  onInsert,
  onQuickSend,
  onQuickRepliesChanged,
}: {
  quickReplies: QuickReply[];
  canManage: boolean;
  recipientName?: string | null;
  studioName: string;
  studioSlug?: string;
  busy?: boolean;
  canReply?: boolean;
  onInsert?: (resolvedText: string) => void;
  onQuickSend?: (resolvedText: string) => Promise<void>;
  onQuickRepliesChanged?: (next: QuickReply[]) => void;
}) {
  const [override, setOverride] = useState<{ base: QuickReply[]; items: QuickReply[] } | null>(null);
  const [open, setOpen] = useState(true);
  const [search, setSearch] = useState("");
  const [category, setCategory] = useState<QuickReplyCategory | "all">("all");
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);
  const [title, setTitle] = useState("");
  const [newCategory, setNewCategory] = useState<QuickReplyCategory>("fees");
  const [body, setBody] = useState("");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const items = override?.base === initialItems ? override.items : initialItems;
  const visible = filterQuickReplies(items, search, category);
  const inquiryUrl = studioSlug ? `/inquire/${studioSlug}` : "";

  function updateItems(next: QuickReply[]) {
    setOverride({ base: initialItems, items: next });
    onQuickRepliesChanged?.(next);
  }

  async function copyText(id: string, text: string) {
    try {
      await navigator.clipboard.writeText(text);
      setCopiedId(id);
      setTimeout(() => {
        setCopiedId((cur) => (cur === id ? null : cur));
      }, 1500);
    } catch {
      setError("Could not copy to clipboard.");
    }
  }

  async function createItem(e: FormEvent) {
    e.preventDefault();
    if (!title.trim() || !body.trim()) {
      setError("Enter both a title and message wording.");
      return;
    }
    setSaving(true);
    setError(null);
    try {
      const created = await apiSend<QuickReply>("POST", "/inbox/quick-replies", {
        title: title.trim(),
        category: newCategory,
        body: body.trim(),
      });
      updateItems([...items, created]);
      setTitle("");
      setBody("");
      setAdding(false);
    } catch (err) {
      setError(err instanceof ApiError ? err.message : "Could not save quick reply.");
    } finally {
      setSaving(false);
    }
  }

  async function removeItem(id: string) {
    setSaving(true);
    setError(null);
    try {
      await apiSend("DELETE", `/inbox/quick-replies/${id}`);
      updateItems(items.filter((i) => i.id !== id));
    } catch (err) {
      setError(err instanceof ApiError ? err.message : "Could not delete quick reply.");
    } finally {
      setSaving(false);
    }
  }

  return (
    <div className="panel flex flex-col gap-3 p-3.5 sm:p-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-2">
          <button
            type="button"
            className="btn btn-quiet min-h-[40px] text-sm font-semibold"
            onClick={() => setOpen((v) => !v)}
            aria-expanded={open}
          >
            {open ? "Hide saved quick replies" : `Saved quick replies (${items.length})`}
          </button>
        </div>
        {canManage ? (
          <button
            type="button"
            className="btn btn-ghost min-h-[40px] text-sm"
            onClick={() => {
              setAdding((v) => !v);
              setOpen(true);
            }}
          >
            {adding ? "Cancel" : "Add template"}
          </button>
        ) : null}
      </div>

      {adding && canManage ? (
        <form onSubmit={createItem} className="flex flex-col gap-2.5 rounded-lg border border-(--line) p-3">
          <div className="grid gap-2.5 sm:grid-cols-3">
            <label className="flex flex-col gap-1 sm:col-span-2">
              <span className="field-label">Template title</span>
              <input
                type="text"
                className="field min-h-[40px]"
                maxLength={80}
                placeholder="e.g. Monthly Fee Details"
                value={title}
                onChange={(e) => setTitle(e.target.value)}
              />
            </label>
            <label className="flex flex-col gap-1">
              <span className="field-label">Category</span>
              <select
                className="select min-h-[40px]"
                value={newCategory}
                onChange={(e) => setNewCategory(e.target.value as QuickReplyCategory)}
              >
                <option value="fees">Fees</option>
                <option value="trial">Trial</option>
                <option value="schedule">Schedule</option>
                <option value="general">General</option>
              </select>
            </label>
          </div>
          <label className="flex flex-col gap-1">
            <span className="field-label">Message text (supports {"{{name}}"}, {"{{studio}}"}, {"{{inquiry_url}}"})</span>
            <textarea
              className="field min-h-[72px]"
              maxLength={1000}
              placeholder="Hi {{name}}, fees at {{studio}} start at ₹2,000/month."
              value={body}
              onChange={(e) => setBody(e.target.value)}
            />
          </label>
          <div className="flex flex-wrap items-center justify-between gap-2">
            {error ? (
              <p role="alert" className="field-error m-0 text-sm">
                {error}
              </p>
            ) : (
              <span className="caption">Available to all inbox agents immediately.</span>
            )}
            <button type="submit" className="btn btn-primary min-h-[40px] text-sm" disabled={saving}>
              {saving ? "Saving…" : "Save quick reply"}
            </button>
          </div>
        </form>
      ) : null}

      {open ? (
        <>
          <div className="flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between">
            <input
              type="search"
              aria-label="Search quick replies"
              placeholder="Search saved replies…"
              className="field min-h-[40px] sm:max-w-xs"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
            />
            <div className="flex flex-wrap gap-1.5">
              {CATEGORIES.map((c) => (
                <button
                  key={c.value}
                  type="button"
                  onClick={() => setCategory(c.value)}
                  className={`btn min-h-[40px] text-xs ${category === c.value ? "btn-dark" : "btn-quiet"}`}
                >
                  {c.label}
                </button>
              ))}
            </div>
          </div>

          {!adding && error ? (
            <p role="alert" className="field-error m-0 text-sm">
              {error}
            </p>
          ) : null}

          {visible.length === 0 ? (
            <p className="soft m-0 text-sm">
              {items.length === 0 ? "No saved quick replies yet." : "No quick replies match this filter."}
            </p>
          ) : (
            <ul className="m-0 flex max-h-60 list-none flex-col gap-2 overflow-y-auto p-0">
              {visible.map((item) => {
                const resolved = fillQuickReplyVariables(item.body, {
                  name: recipientName,
                  studio: studioName,
                  inquiryUrl,
                });
                return (
                  <li key={item.id} className="row flex flex-col gap-2 p-3">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="text-sm font-bold">{item.title}</span>
                        <span className="tag tag-quiet">{QUICK_REPLY_CATEGORY_LABEL[item.category]}</span>
                      </div>
                      <div className="flex flex-wrap items-center gap-1.5">
                        {onInsert && canReply ? (
                          <button
                            type="button"
                            className="btn btn-quiet min-h-[40px] text-xs"
                            disabled={busy}
                            onClick={() => onInsert(resolved)}
                          >
                            Insert
                          </button>
                        ) : null}
                        <button
                          type="button"
                          className="btn btn-quiet min-h-[40px] text-xs"
                          disabled={busy}
                          onClick={() => copyText(item.id, resolved)}
                        >
                          {copiedId === item.id ? "Copied" : "Copy"}
                        </button>
                        {onQuickSend && canReply ? (
                          <button
                            type="button"
                            className="btn btn-primary min-h-[40px] text-xs"
                            disabled={busy}
                            onClick={() => onQuickSend(resolved)}
                          >
                            Send
                          </button>
                        ) : null}
                        {canManage ? (
                          <button
                            type="button"
                            className="btn btn-ghost min-h-[40px] text-xs"
                            disabled={saving}
                            onClick={() => removeItem(item.id)}
                          >
                            Delete
                          </button>
                        ) : null}
                      </div>
                    </div>
                    <p className="soft m-0 whitespace-pre-wrap break-words text-sm">{resolved}</p>
                  </li>
                );
              })}
            </ul>
          )}
        </>
      ) : null}
    </div>
  );
}
