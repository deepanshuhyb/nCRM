import { whatsAppShareUrl } from "./whatsapp";

export type StudentFeeStatusValue = "paid" | "pending" | "overdue";

export function feeStatusMeta(status: StudentFeeStatusValue): { label: string; tagClass: string } {
  switch (status) {
    case "paid":
      return { label: "Paid", tagClass: "tag-good" };
    case "overdue":
      return { label: "Overdue", tagClass: "tag-attn" };
    case "pending":
      return { label: "Pending", tagClass: "tag-attn" };
  }
}

export function recentMonthsList(todayIso: string, count = 12): string[] {
  const match = /^(\d{4})-(\d{2})/.exec(todayIso);
  let y = match ? Number(match[1]) : 2026;
  let m = match ? Number(match[2]) : 12;
  const out: string[] = [];
  for (let i = 0; i < count; i += 1) {
    out.push(`${String(y).padStart(4, "0")}-${String(m).padStart(2, "0")}`);
    if (m === 1) {
      y -= 1;
      m = 12;
    } else {
      m -= 1;
    }
  }
  return out;
}

const SHORT_MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

export function monthLabel(ym: string): string {
  const match = /^(\d{4})-(\d{2})$/.exec(ym.trim());
  if (!match) return ym;
  const monthIdx = Number(match[2]) - 1;
  return `${SHORT_MONTHS[monthIdx] ?? match[2]} ${match[1]}`;
}

export function recoveryRatePercent(billedPaise: number, recoveredPaise: number): number {
  if (billedPaise <= 0) return 100;
  return Math.round((recoveredPaise / billedPaise) * 1000) / 10;
}

export function feeReminderWhatsAppUrl({
  phone,
  studentName,
  studioName,
  pendingRupeesText,
  monthText,
}: {
  phone: string;
  studentName: string;
  studioName: string;
  pendingRupeesText: string;
  monthText?: string;
}): string | null {
  const period = monthText ? ` for ${monthText}` : "";
  return whatsAppShareUrl(
    phone,
    `Hi, gentle reminder from ${studioName}: fee balance of ${pendingRupeesText}${period} is pending for ${studentName}. Let us know if you'd like the payment link!`,
  );
}
