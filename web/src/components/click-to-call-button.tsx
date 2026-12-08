"use client";

import { useRouter } from "next/navigation";
import { startTransition, useState } from "react";

import { Icon } from "@/components/icons";
import { ApiError, apiSend } from "@/lib/api-client";
import type { CallLog } from "@/lib/types";

export function ClickToCallButton({
  leadId,
  studentId,
  toPhone,
  label = "Call",
  compact = false,
  disabled = false,
}: {
  leadId?: string;
  studentId?: string;
  toPhone?: string | null;
  label?: string;
  compact?: boolean;
  disabled?: boolean;
}) {
  const router = useRouter();
  const [busy, setBusy] = useState(false);
  const [statusMsg, setStatusMsg] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  if (!toPhone && !leadId && !studentId) return null;

  async function dial() {
    setBusy(true);
    setError(null);
    setStatusMsg(null);
    try {
      const log = await apiSend<CallLog>("POST", "/calls/dial", {
        lead_id: leadId ?? null,
        student_id: studentId ?? null,
        to_phone: toPhone ?? null,
      });
      setStatusMsg(log.status === "ringing" ? "Ringing…" : `Dialed (${log.status})`);
      window.dispatchEvent(new Event("ncrm:calls-changed"));
      startTransition(() => router.refresh());
    } catch (err) {
      setError(err instanceof ApiError ? err.message : "Could not place call.");
    } finally {
      setBusy(false);
    }
  }

  return (
    <span className="inline-flex flex-wrap items-center gap-1.5">
      <button
        type="button"
        className={
          compact
            ? "btn btn-quiet min-h-[40px] px-3 text-sm xl:px-2 xl:text-xs"
            : "btn btn-ghost min-h-[40px] text-sm"
        }
        disabled={busy || disabled}
        onClick={() => void dial()}
      >
        <Icon name="phone" size={compact ? 14 : 16} />
        {busy ? "Calling…" : label}
      </button>
      {statusMsg ? (
        <span role="status" className="tag tag-accent text-xs">
          {statusMsg}
        </span>
      ) : null}
      {error ? (
        <span role="alert" className="attn-text text-xs font-semibold">
          {error}
        </span>
      ) : null}
    </span>
  );
}
