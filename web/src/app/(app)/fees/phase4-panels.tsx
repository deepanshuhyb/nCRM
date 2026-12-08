"use client";

import Link from "next/link";
import { useRouter } from "next/navigation";
import { useState, type FormEvent } from "react";

import { ApiError, apiSend } from "@/lib/api-client";
import { formatDayShort, formatRupees } from "@/lib/format";
import type { RazorpaySettings, ReminderOverview } from "@/lib/types";

const MONTHS = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

function monthOffset(today: string, deltaMonths: number): string {
  const year = Number(today.slice(0, 4));
  const month = Number(today.slice(5, 7)) - 1 + deltaMonths;
  return new Date(Date.UTC(year, month, 1)).toISOString().slice(0, 10);
}

function monthLabel(iso: string): string {
  return `${MONTHS[Number(iso.slice(5, 7)) - 1]} ${iso.slice(0, 4)}`;
}

/** Backfill monthly fees for earlier months when a studio joins mid-year. */
export function BackfillMonthsCard({ today }: { today: string }) {
  const router = useRouter();
  const options = Array.from({ length: 12 }, (_, i) => monthOffset(today, -i));
  const [fromMonth, setFromMonth] = useState(options[1] ?? options[0]);
  const [toMonth, setToMonth] = useState(options[1] ?? options[0]);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  async function submit(e: FormEvent) {
    e.preventDefault();
    setError(null);
    setMessage(null);
    setBusy(true);
    try {
      const res = await apiSend<{ created: number; months: number }>("POST", "/fees/backfill", {
        from_month: fromMonth,
        to_month: toMonth,
      });
      setMessage(res.created === 0 ? "All months in that range already exist." : `Created ${res.created} charge(s).`);
      router.refresh();
    } catch (err) {
      setError(err instanceof ApiError ? err.message : "Couldn't create earlier months.");
    } finally {
      setBusy(false);
    }
  }

  return (
    <details className="panel disclosure">
      <summary className="flex min-h-[56px] items-center px-6 font-semibold">
        Joined mid-year? Create earlier monthly fees
      </summary>
      <form onSubmit={submit} className="flex flex-col gap-3 px-6 pb-6">
        <p className="soft m-0 text-sm">
          Creates missing monthly charges for enrolled students between two months (skips months already created or cancelled).
        </p>
        <div className="flex flex-wrap items-end gap-3">
          <label className="flex flex-col gap-1">
            <span className="field-label">From month</span>
            <select className="select" value={fromMonth} onChange={(e) => setFromMonth(e.target.value)}>
              {options.map((m) => (
                <option key={m} value={m}>
                  {monthLabel(m)}
                </option>
              ))}
            </select>
          </label>
          <label className="flex flex-col gap-1">
            <span className="field-label">Through month</span>
            <select className="select" value={toMonth} onChange={(e) => setToMonth(e.target.value)}>
              {options.map((m) => (
                <option key={m} value={m}>
                  {monthLabel(m)}
                </option>
              ))}
            </select>
          </label>
          <button type="submit" className="btn btn-ghost" disabled={busy}>
            {busy ? "Creating…" : "Create missing fees"}
          </button>
        </div>
        {message ? <p role="status" className="soft m-0 text-sm font-semibold">{message}</p> : null}
        {error ? <p role="alert" className="field-error m-0">{error}</p> : null}
      </form>
    </details>
  );
}

/** Fee reminder schedule configuration and desk fallback list. */
export function FeeRemindersCard({
  overview,
  canEdit,
}: {
  overview: ReminderOverview;
  canEdit: boolean;
}) {
  const router = useRouter();
  const [enabled, setEnabled] = useState(overview.settings.enabled);
  const [upcoming, setUpcoming] = useState(String(overview.settings.upcoming_days));
  const [overdue, setOverdue] = useState(String(overview.settings.overdue_days));
  const [escalate, setEscalate] = useState(String(overview.settings.escalate_days));
  const [busy, setBusy] = useState(false);
  const [saved, setSaved] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  async function save(e: FormEvent) {
    e.preventDefault();
    setBusy(true);
    setSaved(null);
    setError(null);
    try {
      await apiSend("PUT", "/fees/reminders", {
        enabled,
        upcoming_days: Number(upcoming),
        overdue_days: Number(overdue),
        escalate_days: Number(escalate),
      });
      setSaved("Reminder schedule saved.");
      router.refresh();
    } catch (err) {
      setError(err instanceof ApiError ? err.message : "Couldn't save schedule.");
    } finally {
      setBusy(false);
    }
  }

  return (
    <details className="panel disclosure">
      <summary className="flex min-h-[56px] items-center gap-3 px-6 font-semibold">
        <span>Fee reminder schedule &amp; follow-ups</span>
        <span className="ml-auto flex items-center gap-2">
          <span className={`tag ${enabled ? "tag-good" : "tag-quiet"}`}>{enabled ? "On" : "Off"}</span>
          {overview.fallbacks.length > 0 ? <span className="tag tag-attn">{overview.fallbacks.length} manual</span> : null}
        </span>
      </summary>
      <div className="flex flex-col gap-4 px-6 pb-6">
        <form onSubmit={save} className="flex flex-col gap-3">
          <div className="flex flex-wrap items-center gap-2.5">
            <button
              type="button"
              role="switch"
              aria-checked={enabled}
              aria-label="Automatic WhatsApp fee reminders"
              className={`btn min-h-[40px] text-sm ${enabled ? "btn-primary" : "btn-ghost"}`}
              disabled={!canEdit || busy}
              onClick={() => setEnabled((v) => !v)}
            >
              {enabled ? "Reminders On" : "Reminders Off"}
            </button>
            <span className="text-sm font-semibold">
              Send WhatsApp reminders automatically (falls back to this list if no template or phone)
            </span>
          </div>
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
            <label className="flex flex-col gap-1">
              <span className="field-label">Days before due</span>
              <input
                className="field"
                type="number"
                min={0}
                max={30}
                disabled={!canEdit}
                value={upcoming}
                onChange={(e) => setUpcoming(e.target.value)}
              />
            </label>
            <label className="flex flex-col gap-1">
              <span className="field-label">Days overdue follow-up</span>
              <input
                className="field"
                type="number"
                min={1}
                max={30}
                disabled={!canEdit}
                value={overdue}
                onChange={(e) => setOverdue(e.target.value)}
              />
            </label>
            <label className="flex flex-col gap-1">
              <span className="field-label">Days overdue to escalate</span>
              <input
                className="field"
                type="number"
                min={1}
                max={90}
                disabled={!canEdit}
                value={escalate}
                onChange={(e) => setEscalate(e.target.value)}
              />
            </label>
          </div>
          {canEdit ? (
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="text-sm">
                {saved ? <span className="soft font-semibold">{saved}</span> : null}
                {error ? <span role="alert" className="field-error">{error}</span> : null}
              </div>
              <button type="submit" className="btn btn-ghost" disabled={busy}>
                {busy ? "Saving…" : "Save reminders"}
              </button>
            </div>
          ) : null}
        </form>

        {overview.fallbacks.length > 0 ? (
          <div className="border-t border-(--line) pt-3">
            <p className="m-0 mb-2 text-sm font-semibold">Needs manual follow-up (no WhatsApp window/template)</p>
            <ul className="m-0 flex list-none flex-col gap-1.5 p-0">
              {overview.fallbacks.map((f) => (
                <li key={f.id} className="row flex flex-wrap items-center justify-between gap-2 p-2.5 text-sm">
                  <span>
                    <Link href={`/students/${f.student_id}#fees`} className="font-semibold">
                      {f.student_name}
                    </Link>{" "}
                    · {f.description} (due {formatDayShort(f.due_on)})
                  </span>
                  <span className="font-bold tabular-nums">{formatRupees(f.amount_paise)}</span>
                </li>
              ))}
            </ul>
          </div>
        ) : null}
      </div>
    </details>
  );
}

/** Studio-scoped Razorpay credentials configuration (Owner only). */
export function RazorpaySettingsCard({
  settings,
  canEdit,
}: {
  settings: RazorpaySettings;
  canEdit: boolean;
}) {
  const router = useRouter();
  const [keyId, setKeyId] = useState(settings.key_id ?? "");
  const [keySecret, setKeySecret] = useState("");
  const [webhookSecret, setWebhookSecret] = useState("");
  const [busy, setBusy] = useState(false);
  const [saved, setSaved] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  async function save(e: FormEvent) {
    e.preventDefault();
    setBusy(true);
    setSaved(null);
    setError(null);
    try {
      await apiSend("PUT", "/fees/razorpay", {
        key_id: keyId.trim(),
        key_secret: keySecret.trim() || null,
        webhook_secret: webhookSecret.trim() || null,
      });
      setKeySecret("");
      setWebhookSecret("");
      setSaved("Razorpay keys saved.");
      router.refresh();
    } catch (err) {
      setError(err instanceof ApiError ? err.message : "Couldn't save Razorpay keys.");
    } finally {
      setBusy(false);
    }
  }

  return (
    <details className="panel disclosure">
      <summary className="flex min-h-[56px] items-center gap-3 px-6 font-semibold">
        <span>Razorpay payment links</span>
        <span className={`ml-auto tag ${settings.configured ? "tag-good" : "tag-quiet"}`}>
          {settings.configured ? "Connected" : "Not set up"}
        </span>
      </summary>
      <div className="flex flex-col gap-3 px-6 pb-6">
        {!canEdit ? (
          <p className="soft m-0 text-sm">Only the studio owner can view or update Razorpay API credentials.</p>
        ) : (
          <form onSubmit={save} className="flex flex-col gap-3">
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
              <label className="flex flex-col gap-1">
                <span className="field-label">Key ID</span>
                <input
                  className="field"
                  placeholder="rzp_test_..."
                  value={keyId}
                  onChange={(e) => setKeyId(e.target.value)}
                  required
                />
              </label>
              <label className="flex flex-col gap-1">
                <span className="field-label">Key secret {settings.has_key_secret ? "(saved)" : ""}</span>
                <input
                  className="field"
                  type="password"
                  autoComplete="off"
                  placeholder={settings.has_key_secret ? "•••• saved" : "Key secret"}
                  value={keySecret}
                  onChange={(e) => setKeySecret(e.target.value)}
                />
              </label>
              <label className="flex flex-col gap-1">
                <span className="field-label">Webhook secret {settings.has_webhook_secret ? "(saved)" : ""}</span>
                <input
                  className="field"
                  type="password"
                  autoComplete="off"
                  placeholder={settings.has_webhook_secret ? "•••• saved" : "Webhook secret"}
                  value={webhookSecret}
                  onChange={(e) => setWebhookSecret(e.target.value)}
                />
              </label>
            </div>
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="text-sm">
                {saved ? <span className="soft font-semibold">{saved}</span> : null}
                {error ? <span role="alert" className="field-error">{error}</span> : null}
              </div>
              <button type="submit" className="btn btn-ghost" disabled={busy}>
                {busy ? "Saving…" : "Save Razorpay keys"}
              </button>
            </div>
          </form>
        )}
      </div>
    </details>
  );
}
