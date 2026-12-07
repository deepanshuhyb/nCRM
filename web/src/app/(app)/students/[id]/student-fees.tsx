"use client";

import Link from "next/link";
import { useRouter } from "next/navigation";
import { useState, useTransition, type FormEvent } from "react";

import { ApiError, apiSend } from "@/lib/api-client";
import { addDays, formatRupees, parseRupees } from "@/lib/format";
import { receiptWhatsAppMessage } from "@/lib/leads-filter";
import { PAYMENT_METHOD_LABEL, PAYMENT_METHODS, type PaymentLink, type PaymentMethod, type Receipt } from "@/lib/types";
import { whatsAppShareUrl } from "@/lib/whatsapp";

function message(err: unknown) {
  return err instanceof ApiError ? err.message : "Something went wrong. Try again.";
}

/** Record money received. Says what will happen to it before saving. */
export function TakePaymentForm({
  studentId,
  duePaise,
  today,
  studentName = "this student",
  studioName = "Studio",
  primaryPhone = null,
}: {
  studentId: string;
  duePaise: number;
  today: string;
  studentName?: string;
  studioName?: string;
  primaryPhone?: string | null;
}) {
  const router = useRouter();
  // null means "not typed yet": the field then shows whatever is due, and
  // keeps following it when the page refreshes (a charge added, a payment
  // saved). State holds only what the person typed; see docs/NOTES.md.
  const [typed, setTyped] = useState<string | null>(null);
  const amount = typed ?? (duePaise > 0 ? String(duePaise / 100) : "");
  const [method, setMethod] = useState<PaymentMethod>("cash");
  const [reference, setReference] = useState("");
  const [receivedOn, setReceivedOn] = useState(today);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [refreshing, startRefresh] = useTransition();
  const busy = saving || refreshing;
  const [done, setDone] = useState<Receipt | null>(null);
  const [waSent, setWaSent] = useState<string | null>(null);

  const paise = parseRupees(amount);
  const hint =
    paise === null || paise === 0
      ? null
      : duePaise === 0
        ? `Nothing is due, so ${formatRupees(paise)} will be kept as advance.`
        : paise > duePaise
          ? `${formatRupees(paise - duePaise)} more than is due. The extra is kept as advance.`
          : paise < duePaise
            ? `${formatRupees(duePaise - paise)} will still be due.`
            : "Clears everything due.";

  async function submit(e: FormEvent) {
    e.preventDefault();
    if (paise === null || paise === 0) return setError("Enter the amount received, like 1500.");
    setError(null);
    setSaving(true);
    try {
      const receipt = await apiSend<Receipt>("POST", `/students/${studentId}/payments`, {
        amount_paise: paise,
        method,
        reference: reference.trim() || null,
        received_on: receivedOn,
      });
      // One paint: the new balance arrives and the form goes back to
      // "whatever is still due" together.
      startRefresh(() => {
        router.refresh();
        setDone(receipt);
        setTyped(null);
        setReference("");
        setReceivedOn(today);
      });
    } catch (err) {
      setError(message(err));
    } finally {
      setSaving(false);
    }
  }

  return (
    <form onSubmit={submit} noValidate className="row flex flex-col gap-3 p-4">
      <h3 className="m-0 text-base font-bold">Take a payment</h3>
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
        <div>
          <label htmlFor="pay-amount" className="field-label">
            Amount received (₹)
          </label>
          <input
            id="pay-amount"
            className="field"
            inputMode="decimal"
            autoComplete="off"
            value={amount}
            placeholder="1500"
            aria-describedby="pay-hint"
            onChange={(e) => {
              setDone(null);
              setTyped(e.target.value);
            }}
          />
        </div>
        <div>
          <label htmlFor="pay-method" className="field-label">
            How
          </label>
          <select id="pay-method" className="select w-full" value={method} onChange={(e) => setMethod(e.target.value as PaymentMethod)}>
            {PAYMENT_METHODS.map((m) => (
              <option key={m} value={m}>
                {PAYMENT_METHOD_LABEL[m]}
              </option>
            ))}
          </select>
        </div>
        <div>
          <label htmlFor="pay-ref" className="field-label">
            Reference <span className="muted font-normal">(optional)</span>
          </label>
          <input
            id="pay-ref"
            className="field"
            maxLength={80}
            autoComplete="off"
            value={reference}
            placeholder={method === "cheque" ? "Cheque number" : "UPI or bank reference"}
            onChange={(e) => setReference(e.target.value)}
          />
        </div>
        <div>
          <label htmlFor="pay-date" className="field-label">
            Received on
          </label>
          <input
            id="pay-date"
            className="field"
            type="date"
            value={receivedOn}
            max={today}
            min={addDays(today, -60)}
            onChange={(e) => setReceivedOn(e.target.value || today)}
          />
        </div>
      </div>
      <p id="pay-hint" className="soft m-0 min-h-[1.2em] text-sm">
        {hint}
        {receivedOn < today ? " Dated in the past." : ""}
      </p>
      <div className="flex flex-wrap items-center gap-3">
        <button type="submit" className="btn btn-primary" disabled={busy}>
          {busy ? "Saving…" : paise ? `Record ${formatRupees(paise)}` : "Record payment"}
        </button>
        <span role="status" aria-live="polite" className="text-sm font-semibold">
          {done ? (
            <span className="inline-flex flex-wrap items-center gap-2">
              Saved. <Link href={`/fees/receipts/${done.payment.id}`}>Receipt {done.payment.receipt_no}</Link>
              <button
                type="button"
                className="btn btn-ghost min-h-[40px] text-sm"
                onClick={async () => {
                  setError(null);
                  setWaSent(null);
                  try {
                    await apiSend("POST", `/payments/${done.payment.id}/whatsapp`, {});
                    setWaSent("Sent on WhatsApp.");
                  } catch (err) {
                    setError(message(err));
                  }
                }}
              >
                Send on WhatsApp
              </button>
              {primaryPhone
                ? (() => {
                    const url = whatsAppShareUrl(
                      primaryPhone,
                      receiptWhatsAppMessage({
                        studentName,
                        studioName,
                        receiptNo: done.payment.receipt_no,
                        amountText: formatRupees(done.payment.amount_paise),
                      }),
                    );
                    return url ? (
                      <a href={url} target="_blank" rel="noopener noreferrer" className="btn btn-quiet min-h-[40px] text-sm">
                        Open in WhatsApp
                      </a>
                    ) : null;
                  })()
                : null}
              {waSent ? <span className="soft text-sm">{waSent}</span> : null}
            </span>
          ) : null}
        </span>
      </div>
      <p role="alert" className="field-error m-0 min-h-[1.2em]">
        {error}
      </p>
    </form>
  );
}

/** Add a charge by hand: registration, a costume, an old balance. */
export function AddChargeForm({ studentId, today }: { studentId: string; today: string }) {
  const router = useRouter();
  const [description, setDescription] = useState("");
  const [amount, setAmount] = useState("");
  const [dueOn, setDueOn] = useState(today);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  async function submit(e: FormEvent) {
    e.preventDefault();
    setSaved(null);
    const paise = parseRupees(amount);
    if (!description.trim()) {
      document.getElementById("charge-what")?.focus();
      return setError("Say what it's for.");
    }
    if (paise === null || paise === 0) {
      document.getElementById("charge-amount")?.focus();
      return setError("Enter the amount, like 1500.");
    }
    setError(null);
    setBusy(true);
    try {
      await apiSend("POST", `/students/${studentId}/charges`, { description: description.trim(), amount_paise: paise, due_on: dueOn });
      setDescription("");
      setAmount("");
      setDueOn(today);
      setSaved("Charge added.");
      router.refresh();
    } catch (err) {
      setError(message(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <details className="disclosure">
      <summary className="flex min-h-[44px] items-center text-sm font-semibold">Add a charge</summary>
      <form onSubmit={submit} noValidate className="flex flex-col gap-3 pt-2">
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
          <div>
            <label htmlFor="charge-what" className="field-label">
              What it&apos;s for
            </label>
            <input
              id="charge-what"
              className="field"
              maxLength={120}
              value={description}
              placeholder="Costume for the annual show"
              onChange={(e) => setDescription(e.target.value)}
            />
          </div>
          <div>
            <label htmlFor="charge-amount" className="field-label">
              Amount (₹)
            </label>
            <input id="charge-amount" className="field" inputMode="decimal" autoComplete="off" value={amount} placeholder="1500" onChange={(e) => setAmount(e.target.value)} />
          </div>
          <div>
            <label htmlFor="charge-due" className="field-label">
              Due on
            </label>
            <input
              id="charge-due"
              className="field"
              type="date"
              value={dueOn}
              min={addDays(today, -365)}
              max={addDays(today, 365)}
              onChange={(e) => setDueOn(e.target.value || today)}
            />
          </div>
        </div>
        <p role="alert" className="field-error m-0 min-h-[1.2em]">
          {error}
        </p>
        <p role="status" className="accent-text m-0 text-sm font-semibold empty:hidden">
          {saved}
        </p>
        <button type="submit" className="btn btn-dark self-start" disabled={busy}>
          {busy ? "Adding…" : "Add charge"}
        </button>
      </form>
    </details>
  );
}

/** Cancel a charge or a payment, with a reason (owners and managers). */
export function CancelEntry({ kind, id, label }: { kind: "charge" | "payment"; id: string; label: string }) {
  const router = useRouter();
  const [open, setOpen] = useState(false);
  const [reason, setReason] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const field = `cancel-${kind}-${id}`;

  async function submit(e: FormEvent) {
    e.preventDefault();
    if (!reason.trim()) return setError("Say why, for the record.");
    setError(null);
    setBusy(true);
    try {
      await apiSend("POST", `/${kind === "charge" ? "charges" : "payments"}/${id}/void`, { reason: reason.trim() });
      setOpen(false);
      setReason("");
      router.refresh();
    } catch (err) {
      setError(message(err));
    } finally {
      setBusy(false);
    }
  }

  if (!open) {
    return (
      <button type="button" className="btn btn-quiet" onClick={() => setOpen(true)} aria-label={`Cancel ${label}`}>
        Cancel
      </button>
    );
  }
  return (
    <form onSubmit={submit} noValidate className="flex w-full flex-col gap-2 pt-1">
      <label htmlFor={field} className="field-label">
        Why cancel {label}?
      </label>
      <input
        id={field}
        className="field"
        maxLength={200}
        value={reason}
        placeholder={kind === "charge" ? "Sibling discount" : "Entered twice"}
        onChange={(e) => setReason(e.target.value)}
      />
      <p className="muted m-0 text-[13px]">
        {kind === "charge"
          ? "Money already paid towards it moves to their other dues, or is kept as advance."
          : "It stays on the record as cancelled. What it had paid becomes due again."}
      </p>
      <p role="alert" className="field-error m-0 min-h-[1.2em]">
        {error}
      </p>
      <div className="flex gap-2">
        <button type="submit" className="btn btn-dark" disabled={busy}>
          {busy ? "Cancelling…" : `Cancel this ${kind}`}
        </button>
        <button type="button" className="btn btn-quiet" onClick={() => setOpen(false)}>
          Keep it
        </button>
      </div>
    </form>
  );
}

/** Apply a sibling discount or part waiver on an open charge (owners & managers). */
export function WaiveEntry({ id, label, maxPaise }: { id: string; label: string; maxPaise: number }) {
  const router = useRouter();
  const [open, setOpen] = useState(false);
  const [kind, setKind] = useState<"discount" | "waiver">("discount");
  const [amount, setAmount] = useState("");
  const [reason, setReason] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  async function submit(e: FormEvent) {
    e.preventDefault();
    const paise = parseRupees(amount);
    if (paise === null || paise <= 0 || paise > maxPaise) {
      return setError(`Enter between ₹1 and ${formatRupees(maxPaise)}.`);
    }
    if (!reason.trim()) return setError("Say why, for the record.");
    setError(null);
    setBusy(true);
    try {
      await apiSend("POST", `/charges/${id}/waive`, {
        kind,
        amount_paise: paise,
        reason: reason.trim(),
      });
      setOpen(false);
      setAmount("");
      setReason("");
      router.refresh();
    } catch (err) {
      setError(message(err));
    } finally {
      setBusy(false);
    }
  }

  if (!open) {
    return (
      <button type="button" className="btn btn-quiet" onClick={() => setOpen(true)} aria-label={`Discount ${label}`}>
        Discount
      </button>
    );
  }
  return (
    <form onSubmit={submit} noValidate className="flex w-full flex-col gap-2 pt-2">
      <div className="grid grid-cols-1 gap-2 sm:grid-cols-3">
        <select className="select" value={kind} onChange={(e) => setKind(e.target.value as "discount" | "waiver")}>
          <option value="discount">Discount</option>
          <option value="waiver">Part waiver</option>
        </select>
        <input
          className="field"
          inputMode="decimal"
          placeholder="Amount ₹"
          value={amount}
          onChange={(e) => setAmount(e.target.value)}
        />
        <input
          className="field"
          maxLength={200}
          placeholder="Reason (e.g. Sibling discount)"
          value={reason}
          onChange={(e) => setReason(e.target.value)}
        />
      </div>
      <p role="alert" className="field-error m-0 empty:hidden">
        {error}
      </p>
      <div className="flex gap-2">
        <button type="submit" className="btn btn-dark" disabled={busy}>
          {busy ? "Saving…" : "Apply"}
        </button>
        <button type="button" className="btn btn-quiet" onClick={() => setOpen(false)}>
          Cancel
        </button>
      </div>
    </form>
  );
}

/** Generate and view Razorpay payment links for this student. */
export function PaymentLinksCard({
  studentId,
  duePaise,
  configured,
  links,
}: {
  studentId: string;
  duePaise: number;
  configured: boolean;
  links: PaymentLink[];
}) {
  const router = useRouter();
  const [amount, setAmount] = useState(duePaise > 0 ? String(duePaise / 100) : "");
  const [description, setDescription] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [copiedId, setCopiedId] = useState<string | null>(null);

  async function createLink(e: FormEvent) {
    e.preventDefault();
    const paise = parseRupees(amount);
    if (paise === null || paise < 100) return setError("Enter at least ₹1.");
    setBusy(true);
    setError(null);
    try {
      await apiSend<PaymentLink>("POST", `/students/${studentId}/payment-links`, {
        amount_paise: paise,
        description: description.trim() || null,
      });
      setDescription("");
      router.refresh();
    } catch (err) {
      setError(message(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <details className="disclosure mt-3">
      <summary className="flex min-h-[44px] items-center justify-between text-sm font-semibold">
        <span>Razorpay payment links</span>
        {links.length > 0 ? <span className="tag tag-quiet">{links.length}</span> : null}
      </summary>
      <div className="flex flex-col gap-3 pt-2">
        {!configured ? (
          <p className="soft m-0 text-sm">
            Razorpay keys haven&apos;t been added yet. An owner can connect Razorpay on the Fees page.
          </p>
        ) : (
          <form onSubmit={createLink} noValidate className="flex flex-col gap-2">
            <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
              <input
                className="field"
                inputMode="decimal"
                placeholder="Amount ₹"
                value={amount}
                onChange={(e) => setAmount(e.target.value)}
              />
              <input
                className="field"
                maxLength={120}
                placeholder="Description (optional)"
                value={description}
                onChange={(e) => setDescription(e.target.value)}
              />
            </div>
            <div className="flex flex-wrap items-center justify-between gap-2">
              <p role="alert" className="field-error m-0 empty:hidden">
                {error}
              </p>
              <button type="submit" className="btn btn-ghost" disabled={busy}>
                {busy ? "Creating…" : "Create Razorpay link"}
              </button>
            </div>
          </form>
        )}

        {links.length > 0 ? (
          <ul className="m-0 flex list-none flex-col gap-1.5 p-0">
            {links.map((l) => (
              <li key={l.id} className="row flex flex-wrap items-center justify-between gap-2 p-2.5 text-sm">
                <div className="min-w-0 flex-1">
                  <p className="m-0 font-semibold">
                    {formatRupees(l.amount_paise)} · {l.description}
                  </p>
                  <p className="muted m-0 truncate text-xs">{l.short_url}</p>
                </div>
                <span className={`tag ${l.status === "paid" ? "tag-good" : "tag-quiet"}`}>{l.status}</span>
                <button
                  type="button"
                  className="btn btn-quiet text-xs"
                  onClick={() => {
                    void navigator.clipboard?.writeText(l.short_url);
                    setCopiedId(l.id);
                  }}
                >
                  {copiedId === l.id ? "Copied" : "Copy link"}
                </button>
              </li>
            ))}
          </ul>
        ) : null}
      </div>
    </details>
  );
}
