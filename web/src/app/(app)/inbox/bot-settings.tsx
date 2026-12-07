"use client";

import { useRouter } from "next/navigation";
import { useState, useTransition, type FormEvent } from "react";

import { ApiError, apiSend } from "@/lib/api-client";
import type { AiProvider, BotMode, MessagingSettings } from "@/lib/types";

const MODES: { value: BotMode; label: string; detail: string }[] = [
  { value: "menu", label: "Menu", detail: "A fixed menu: classes, fees, classes left, can't come, book a class, talk to the team. The same answer every time." },
  { value: "ai", label: "AI", detail: "Answers in its own words, from the same facts the menu shows. Parents can also book drop-ins or record absences; hands over when unsure." },
  { value: "off", label: "Off", detail: "Nothing is answered automatically. Every message waits for a person." },
];

const PROVIDERS: { value: AiProvider; label: string; defaultModel: string }[] = [
  { value: "platform", label: "Platform default", defaultModel: "Server default" },
  { value: "anthropic", label: "Anthropic (studio key)", defaultModel: "claude-haiku-4-5" },
  { value: "openai", label: "OpenAI (studio key)", defaultModel: "gpt-4o-mini" },
  { value: "openai_compatible", label: "OpenAI-compatible endpoint", defaultModel: "Custom model" },
];

/** How the bot answers, and which AI provider/key the studio uses. */
export function BotSettings({ settings, canChange }: { settings: MessagingSettings; canChange: boolean }) {
  const router = useRouter();
  const [mode, setMode] = useState(settings.bot_mode);
  const [provider, setProvider] = useState<AiProvider>(settings.ai_provider);
  const [model, setModel] = useState(settings.ai_model ?? "");
  const [baseUrl, setBaseUrl] = useState(settings.ai_base_url ?? "");
  const [apiKey, setApiKey] = useState("");
  const [clearKey, setClearKey] = useState(false);
  const [aiMessage, setAiMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [aiError, setAiError] = useState<string | null>(null);
  const [savingAi, setSavingAi] = useState(false);
  const [pending, startTransition] = useTransition();
  const current = MODES.find((m) => m.value === mode)!;

  async function choose(next: BotMode) {
    if (next === mode) return;
    const before = mode;
    setMode(next);
    setError(null);
    try {
      await apiSend<MessagingSettings>("PUT", "/messaging/settings", { bot_mode: next });
      startTransition(() => router.refresh());
    } catch (err) {
      setMode(before);
      setError(err instanceof ApiError ? err.message : "Couldn't save that. Try again.");
    }
  }

  async function saveAi(e: FormEvent) {
    e.preventDefault();
    setAiError(null);
    setAiMessage(null);
    setSavingAi(true);
    try {
      const updated = await apiSend<MessagingSettings>("PUT", "/messaging/ai", {
        provider,
        model: model.trim() || null,
        base_url: provider === "openai_compatible" ? baseUrl.trim() || null : null,
        api_key: apiKey.trim() || null,
        clear_api_key: clearKey,
      });
      setApiKey("");
      setClearKey(false);
      setProvider(updated.ai_provider);
      setAiMessage("Saved AI provider settings.");
      startTransition(() => router.refresh());
    } catch (err) {
      setAiError(err instanceof ApiError ? err.message : "Couldn't save AI settings.");
    } finally {
      setSavingAi(false);
    }
  }

  return (
    <details className="panel disclosure">
      <summary className="flex min-h-[56px] items-center gap-2 px-5 font-semibold">
        <span>The bot</span>
        <span className="ml-auto flex items-center gap-2">
          <span className="tag tag-quiet">{current.label}</span>
          {mode === "ai" && settings.has_own_ai_key ? (
            <span className="tag tag-quiet">{PROVIDERS.find((p) => p.value === settings.ai_provider)?.label ?? settings.ai_provider}</span>
          ) : null}
        </span>
      </summary>
      <div className="flex flex-col gap-4 px-5 pb-5">
        <div className="segmented self-start" role="group" aria-label="How the bot answers">
          {MODES.map((m) => (
            <button key={m.value} type="button" aria-pressed={mode === m.value} disabled={!canChange || pending} onClick={() => choose(m.value)}>
              {m.label}
            </button>
          ))}
        </div>
        <p className="soft m-0 text-sm">{current.detail}</p>
        {mode === "ai" && !settings.ai_available ? (
          <p className="attn-text m-0 text-sm font-semibold">No AI key is active yet, so the menu answers for now.</p>
        ) : null}
        {mode === "ai" ? (
          <p className="caption m-0">
            In AI mode the person&apos;s message, their students&apos; names, classes and fees, and the timetable are sent to the configured AI provider to write each reply.
          </p>
        ) : null}
        {!canChange ? <p className="caption m-0">The owner or a manager can change this.</p> : null}
        <p role="alert" className="field-error m-0 empty:hidden">
          {error}
        </p>

        {canChange ? (
          <form onSubmit={saveAi} className="mt-1 flex flex-col gap-3 border-t border-(--line) pt-3">
            <p className="m-0 text-sm font-semibold">AI provider &amp; studio key</p>
            <div className="grid gap-3 sm:grid-cols-2">
              <label className="flex flex-col gap-1">
                <span className="field-label">Provider</span>
                <select
                  className="select w-full"
                  style={{ minHeight: 50 }}
                  value={provider}
                  onChange={(e) => setProvider(e.target.value as AiProvider)}
                >
                  {PROVIDERS.map((p) => (
                    <option key={p.value} value={p.value}>
                      {p.label}
                    </option>
                  ))}
                </select>
              </label>
              {provider !== "platform" ? (
                <label className="flex flex-col gap-1">
                  <span className="field-label">Model (optional)</span>
                  <input
                    className="field"
                    value={model}
                    placeholder={PROVIDERS.find((p) => p.value === provider)?.defaultModel}
                    onChange={(e) => setModel(e.target.value)}
                  />
                </label>
              ) : null}
            </div>

            {provider === "openai_compatible" ? (
              <label className="flex flex-col gap-1">
                <span className="field-label">Endpoint URL (https://...)</span>
                <input
                  className="field"
                  type="url"
                  value={baseUrl}
                  placeholder="https://api.example.com/v1"
                  onChange={(e) => setBaseUrl(e.target.value)}
                />
              </label>
            ) : null}

            {provider !== "platform" ? (
              <label className="flex flex-col gap-1">
                <span className="field-label">API key {settings.has_own_ai_key ? "(saved — enter new key to replace)" : "(encrypted at rest)"}</span>
                <input
                  className="field"
                  type="password"
                  autoComplete="off"
                  value={apiKey}
                  placeholder={settings.has_own_ai_key ? "•••••••• saved" : "Paste your provider key"}
                  onChange={(e) => setApiKey(e.target.value)}
                />
              </label>
            ) : settings.has_own_ai_key ? (
              <label className="flex items-center gap-2 text-sm">
                <input type="checkbox" checked={clearKey} onChange={(e) => setClearKey(e.target.checked)} />
                Remove stored studio key and use the platform default
              </label>
            ) : null}

            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="text-sm">
                {aiError ? <span role="alert" className="field-error">{aiError}</span> : null}
                {aiMessage ? <span className="soft">{aiMessage}</span> : null}
              </div>
              <button type="submit" className="btn btn-ghost" disabled={savingAi}>
                {savingAi ? "Saving…" : "Save AI settings"}
              </button>
            </div>
          </form>
        ) : null}
      </div>
    </details>
  );
}
