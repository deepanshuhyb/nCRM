/** Shared pure helpers for cloud telephony, bulk campaigns, and call dispositions. */

export const CALL_DISPOSITIONS = [
  "Interested",
  "Trial booked",
  "Callback",
  "No answer",
  "Wrong number",
  "Do Not Call",
  "Completed",
] as const;

export function campaignProgressPct(total: number, completed: number): number {
  if (!Number.isFinite(total) || total <= 0) return 0;
  if (!Number.isFinite(completed) || completed <= 0) return 0;
  return Math.min(100, Math.max(0, Math.round((completed / total) * 100)));
}

export function dispositionBadgeTone(
  statusOrDisposition: string | null | undefined,
): "good" | "accent" | "attn" | "quiet" {
  const val = (statusOrDisposition ?? "").trim().toLowerCase();
  if (val === "answered" || val === "completed" || val === "trial booked" || val === "interested") {
    return "good";
  }
  if (val === "ringing" || val === "dialing" || val === "queued" || val === "running" || val === "callback") {
    return "accent";
  }
  if (val === "missed" || val === "failed" || val === "wrong number" || val === "do not call") {
    return "attn";
  }
  return "quiet";
}

export function callChannelLabel(channel: string): string {
  return channel === "whatsapp_voice" ? "WhatsApp Voice" : "Phone call";
}
