"use client";

import { useState } from "react";

import { ApiError, apiSend } from "@/lib/api-client";

/** Send a payment receipt to the student's primary WhatsApp contact. */
export function SendReceiptWhatsapp({ id, disabled }: { id: string; disabled?: boolean }) {
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  async function send() {
    setBusy(true);
    setStatus(null);
    setError(null);
    try {
      const res = await apiSend<{ via_template: boolean }>("POST", `/payments/${id}/whatsapp`, {});
      setStatus(res.via_template ? "Sent on WhatsApp via template." : "Sent on WhatsApp.");
    } catch (err) {
      setError(err instanceof ApiError ? err.message : "Couldn't queue WhatsApp receipt.");
    } finally {
      setBusy(false);
    }
  }

  return (
    <span className="no-print inline-flex flex-wrap items-center gap-2">
      <button type="button" className="btn btn-ghost" disabled={busy || disabled} onClick={send}>
        {busy ? "Queuing…" : "Send receipt on WhatsApp"}
      </button>
      {status ? <span role="status" className="soft text-sm font-semibold">{status}</span> : null}
      {error ? <span role="alert" className="field-error">{error}</span> : null}
    </span>
  );
}
