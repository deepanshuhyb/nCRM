import type { StudioLead } from "./types";

export type LeadTab = "open" | "converted" | "lost" | "all";

/** Filter studio leads by workflow tab, branch, and search text/phone digits. */
export function filterLeads({
  leads,
  statusTab,
  branchId,
  q = "",
}: {
  leads: StudioLead[];
  statusTab: LeadTab;
  branchId?: string;
  q?: string;
}): StudioLead[] {
  const query = q.trim().toLowerCase();
  const digits = query.replace(/\D/g, "");

  return leads.filter((lead) => {
    if (statusTab === "open" && (lead.status === "converted" || lead.status === "lost")) return false;
    if (statusTab === "converted" && lead.status !== "converted") return false;
    if (statusTab === "lost" && lead.status !== "lost") return false;
    if (branchId && lead.branch_id !== branchId) return false;
    if (!query) return true;

    const hay = `${lead.name} ${lead.interested_style ?? ""} ${lead.notes ?? ""}`.toLowerCase();
    if (hay.includes(query)) return true;
    if (digits.length >= 2 && lead.phone.replace(/\D/g, "").includes(digits)) return true;
    return false;
  });
}

/** Pre-filled WhatsApp click-to-chat follow-up text for an open studio inquiry. */
export function leadWhatsAppMessage({
  leadName,
  studioName,
  interestedStyle,
}: {
  leadName: string;
  studioName: string;
  interestedStyle?: string | null;
}): string {
  const stylePart = interestedStyle ? ` about ${interestedStyle}` : "";
  return `Hi ${leadName}, thank you for contacting ${studioName}${stylePart}! When would you like to drop by for a trial class?`;
}

/** Pre-filled WhatsApp click-to-chat receipt message when API sending isn't configured. */
export function receiptWhatsAppMessage({
  studentName,
  studioName,
  receiptNo,
  amountText,
}: {
  studentName: string;
  studioName: string;
  receiptNo: number;
  amountText: string;
}): string {
  return `Hi, thank you for your payment of ${amountText} for ${studentName} at ${studioName} (Receipt #${receiptNo}).`;
}
