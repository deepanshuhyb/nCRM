"use client";

import { useRouter } from "next/navigation";
import { useMemo, useState, useTransition, type FormEvent } from "react";

import { ApiError, apiSend } from "@/lib/api-client";
import type { Thread, WaTemplate } from "@/lib/types";

function renderPreview(body: string, params: string[]): string {
  return params.reduce((acc, val, idx) => acc.replaceAll(`{{${idx + 1}}}`, val.trim() || `{{${idx + 1}}}`), body);
}

/** Start a conversation with an approved template, and manage studio templates. */
export function StartAndTemplates({
  templates,
  canManage,
}: {
  templates: WaTemplate[];
  canManage: boolean;
}) {
  const router = useRouter();
  const approved = useMemo(() => templates.filter((t) => t.approved), [templates]);
  const [phone, setPhone] = useState("");
  const [templateId, setTemplateId] = useState(approved[0]?.id ?? "");
  const [params, setParams] = useState<string[]>([]);
  const [startError, setStartError] = useState<string | null>(null);
  const [starting, setStarting] = useState(false);

  const [tplName, setTplName] = useState("");
  const [tplLang, setTplLang] = useState("en");
  const [tplCategory, setTplCategory] = useState<"utility" | "marketing" | "authentication">("utility");
  const [tplBody, setTplBody] = useState("");
  const [tplError, setTplError] = useState<string | null>(null);
  const [savingTpl, setSavingTpl] = useState(false);
  const [, startTransition] = useTransition();

  const selected = approved.find((t) => t.id === templateId) ?? approved[0];
  const paramValues = selected
    ? Array.from({ length: selected.param_count }, (_, i) => params[i] ?? "")
    : [];

  async function startChat(e: FormEvent) {
    e.preventDefault();
    if (!selected) return setStartError("Add an approved template first.");
    setStartError(null);
    setStarting(true);
    try {
      const thread = await apiSend<Thread>("POST", "/inbox/start", {
        phone,
        template_id: selected.id,
        params: paramValues,
      });
      setPhone("");
      setParams([]);
      router.push(`/inbox/${thread.id}`);
    } catch (err) {
      setStartError(err instanceof ApiError ? err.message : "Couldn't start that conversation.");
    } finally {
      setStarting(false);
    }
  }

  async function createTpl(e: FormEvent) {
    e.preventDefault();
    setTplError(null);
    setSavingTpl(true);
    try {
      await apiSend<WaTemplate>("POST", "/messaging/templates", {
        name: tplName,
        language: tplLang,
        category: tplCategory,
        body: tplBody,
      });
      setTplName("");
      setTplBody("");
      startTransition(() => router.refresh());
    } catch (err) {
      setTplError(err instanceof ApiError ? err.message : "Couldn't save template.");
    } finally {
      setSavingTpl(false);
    }
  }

  async function removeTpl(id: string) {
    setTplError(null);
    try {
      await apiSend("DELETE", `/messaging/templates/${id}`);
      startTransition(() => router.refresh());
    } catch (err) {
      setTplError(err instanceof ApiError ? err.message : "Couldn't remove template.");
    }
  }

  return (
    <div className="flex flex-col gap-3">
      <details className="panel disclosure">
        <summary className="flex min-h-[56px] items-center justify-between gap-2 px-5 font-semibold">
          <span>Start a conversation</span>
          <span className="tag tag-quiet">{approved.length} templates</span>
        </summary>
        <div className="flex flex-col gap-3 px-5 pb-5">
          {approved.length === 0 ? (
            <p className="soft m-0 text-sm">
              WhatsApp requires an approved message template to message someone first. {canManage ? "Add a template below to start conversations." : "Ask an owner or manager to add an approved template."}
            </p>
          ) : (
            <form onSubmit={startChat} className="flex flex-col gap-3">
              <div className="grid gap-3 sm:grid-cols-2">
                <label className="flex flex-col gap-1">
                  <span className="field-label">Phone number</span>
                  <input
                    className="field"
                    type="tel"
                    placeholder="+91 98110 00000"
                    value={phone}
                    onChange={(e) => setPhone(e.target.value)}
                    required
                  />
                </label>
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
              </div>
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
                  {renderPreview(selected.body, paramValues)}
                </p>
              ) : null}
              <div className="flex flex-wrap items-center justify-between gap-2">
                <p role="alert" className="field-error m-0">
                  {startError}
                </p>
                <button type="submit" className="btn btn-primary" disabled={starting}>
                  {starting ? "Sending…" : "Start chat with template"}
                </button>
              </div>
            </form>
          )}
        </div>
      </details>

      {canManage ? (
        <details className="panel disclosure">
          <summary className="flex min-h-[56px] items-center gap-3 px-5 font-semibold">
            <span>Approved WhatsApp templates</span>
            <span className="ml-auto tag tag-quiet">{templates.length}</span>
          </summary>
          <div className="flex flex-col gap-4 px-5 pb-5">
            {templates.length > 0 ? (
              <ul className="m-0 flex list-none flex-col gap-2 p-0">
                {templates.map((t) => (
                  <li key={t.id} className="flex flex-wrap items-start justify-between gap-2 rounded-lg border border-(--line) p-3">
                    <div className="min-w-0 flex-1">
                      <p className="m-0 text-sm font-semibold">
                        {t.name} <span className="soft font-normal">({t.language} · {t.category})</span>
                      </p>
                      <p className="soft m-0 mt-1 text-sm whitespace-pre-wrap">{t.body}</p>
                    </div>
                    <button type="button" className="btn btn-ghost text-sm" onClick={() => removeTpl(t.id)}>
                      Remove
                    </button>
                  </li>
                ))}
              </ul>
            ) : null}

            <form onSubmit={createTpl} className="flex flex-col gap-3 border-t border-(--line) pt-3">
              <p className="m-0 text-sm font-semibold">Register an approved template</p>
              <div className="grid gap-3 sm:grid-cols-3">
                <label className="flex flex-col gap-1">
                  <span className="field-label">Template name</span>
                  <input
                    className="field"
                    placeholder="fee_reminder"
                    pattern="[a-z0-9_]+"
                    value={tplName}
                    onChange={(e) => setTplName(e.target.value)}
                    required
                  />
                </label>
                <label className="flex flex-col gap-1">
                  <span className="field-label">Language</span>
                  <input className="field" value={tplLang} onChange={(e) => setTplLang(e.target.value)} required />
                </label>
                <label className="flex flex-col gap-1">
                  <span className="field-label">Category</span>
                  <select
                    className="select w-full"
                    style={{ minHeight: 50 }}
                    value={tplCategory}
                    onChange={(e) => setTplCategory(e.target.value as "utility" | "marketing" | "authentication")}
                  >
                    <option value="utility">Utility</option>
                    <option value="marketing">Marketing</option>
                    <option value="authentication">Authentication</option>
                  </select>
                </label>
              </div>
              <label className="flex flex-col gap-1">
                <span className="field-label">Template wording (use {"{{1}}"}, {"{{2}}"} for fields)</span>
                <textarea
                  className="field min-h-[72px]"
                  placeholder="Hi {{1}}, your class starts tomorrow at {{2}}."
                  value={tplBody}
                  onChange={(e) => setTplBody(e.target.value)}
                  required
                />
              </label>
              <div className="flex flex-wrap items-center justify-between gap-2">
                <p role="alert" className="field-error m-0">
                  {tplError}
                </p>
                <button type="submit" className="btn btn-ghost" disabled={savingTpl}>
                  {savingTpl ? "Saving…" : "Save template"}
                </button>
              </div>
            </form>
          </div>
        </details>
      ) : null}
    </div>
  );
}
