import type { LeadStatus, StudioLead } from "./types";

export type LeadTab = "open" | "converted" | "lost" | "all";

export type KanbanStageInfo = {
  status: LeadStatus;
  title: string;
  shortTitle: string;
  description: string;
  tone: "quiet" | "accent" | "good" | "attn";
};

export const KANBAN_STAGES: KanbanStageInfo[] = [
  {
    status: "new",
    title: "New Enquiry",
    shortTitle: "New",
    description: "All incoming inquiries from forms, Meta ads, Instagram, WhatsApp, email, or calls land here first.",
    tone: "quiet",
  },
  {
    status: "qualified",
    title: "Qualified",
    shortTitle: "Qualified",
    description: "Staff has spoken with the lead and confirmed their dance style, preferred branch, and schedule interest.",
    tone: "quiet",
  },
  {
    status: "trial_booked",
    title: "TRIAL BOOKED",
    shortTitle: "Trial Booked",
    description: "A specific trial class meeting has been scheduled and held for the prospect.",
    tone: "accent",
  },
  {
    status: "trial_attended",
    title: "Trial Attended",
    shortTitle: "Attended",
    description: "The prospect attended their trial dance session in person.",
    tone: "accent",
  },
  {
    status: "follow_up",
    title: "Follow Up",
    shortTitle: "Follow Up",
    description: "Post-trial follow-ups, fee discussions, and batch placement are underway to close enrollment.",
    tone: "accent",
  },
  {
    status: "converted",
    title: "Admission Confirmed",
    shortTitle: "Confirmed",
    description: "Lead enrolled and converted atomically into an active student record.",
    tone: "good",
  },
  {
    status: "lost",
    title: "LOST",
    shortTitle: "Lost",
    description: "The prospect dropped off, moved away, or chose not to join.",
    tone: "attn",
  },
];

export function groupLeadsByStage(leads: StudioLead[]): Record<LeadStatus, StudioLead[]> {
  const buckets: Record<LeadStatus, StudioLead[]> = {
    new: [],
    qualified: [],
    trial_booked: [],
    trial_attended: [],
    follow_up: [],
    converted: [],
    lost: [],
  };
  for (const l of leads) {
    buckets[l.status].push(l);
  }
  return buckets;
}

export function stageRevenuePaise(leads: StudioLead[]): number {
  let sum = 0;
  for (const l of leads) {
    if (typeof l.expected_revenue_paise === "number" && l.expected_revenue_paise > 0) {
      sum += l.expected_revenue_paise;
    }
  }
  return sum;
}

export function priorityStars(priority: number): string {
  const clamped = Math.max(1, Math.min(5, Math.round(priority || 2)));
  return "★".repeat(clamped) + "☆".repeat(5 - clamped);
}

export function canDragToStage(from: LeadStatus, to: LeadStatus): boolean {
  if (from === to) return false;
  if (from === "converted" || to === "converted") return false;
  return true;
}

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

    const hay = `${lead.name} ${lead.opportunity_name ?? ""} ${lead.email ?? ""} ${lead.society ?? ""} ${lead.source_tag ?? ""} ${lead.interested_style ?? ""} ${lead.notes ?? ""}`.toLowerCase();
    if (hay.includes(query)) return true;
    if (digits.length >= 2 && (lead.phone ?? "").replace(/\D/g, "").includes(digits)) return true;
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
