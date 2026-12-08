import { describe, expect, it } from "vitest";

import { filterLeads, leadWhatsAppMessage, receiptWhatsAppMessage } from "./leads-filter";
import type { StudioLead } from "./types";
import { whatsAppShareUrl } from "./whatsapp";

function lead(overrides: Partial<StudioLead> = {}): StudioLead {
  return {
    id: "l-1",
    org_id: "org-1",
    branch_id: "b-1",
    name: "Priya Sharma",
    opportunity_name: null,
    phone: "+919811122233",
    email: null,
    expected_revenue_paise: null,
    priority: 2,
    society: null,
    source: "walk_in",
    source_tag: null,
    interested_style: "Kathak",
    notes: null,
    external_lead_id: null,
    ig_user_id: null,
    do_not_call: false,
    status: "new",
    trial_session_id: null,
    trial_outcome: null,
    trial_session_date: null,
    trial_starts_at: null,
    trial_class_name: null,
    converted_student_id: null,
    converted_at: null,
    created_at: "2026-11-20T10:00:00Z",
    updated_at: "2026-11-20T10:00:00Z",
    ...overrides,
  };
}

describe("filterLeads", () => {
  const sample = [
    lead({ id: "l-1", name: "Priya Sharma", phone: "+919811122233", status: "new", branch_id: "b-1" }),
    lead({ id: "l-2", name: "Rohan Das", phone: "+919822233344", status: "trial_booked", branch_id: "b-2", interested_style: "Hip-hop" }),
    lead({ id: "l-3", name: "Ananya Roy", phone: "+919833344455", status: "converted", branch_id: "b-1" }),
    lead({ id: "l-4", name: "Kabir Malhotra", phone: "+919844455566", status: "lost", branch_id: "b-2" }),
  ];

  it("filters open vs converted vs lost vs all status tabs", () => {
    expect(filterLeads({ leads: sample, statusTab: "open" }).map((l) => l.id)).toEqual(["l-1", "l-2"]);
    expect(filterLeads({ leads: sample, statusTab: "converted" }).map((l) => l.id)).toEqual(["l-3"]);
    expect(filterLeads({ leads: sample, statusTab: "lost" }).map((l) => l.id)).toEqual(["l-4"]);
    expect(filterLeads({ leads: sample, statusTab: "all" }).map((l) => l.id)).toEqual(["l-1", "l-2", "l-3", "l-4"]);
  });

  it("filters by branch and searches across name, style, and phone digits", () => {
    expect(filterLeads({ leads: sample, statusTab: "open", branchId: "b-2" }).map((l) => l.id)).toEqual(["l-2"]);
    expect(filterLeads({ leads: sample, statusTab: "all", q: "hip-hop" }).map((l) => l.id)).toEqual(["l-2"]);
    expect(filterLeads({ leads: sample, statusTab: "all", q: "98222" }).map((l) => l.id)).toEqual(["l-2"]);
    expect(filterLeads({ leads: sample, statusTab: "all", q: "33344" }).map((l) => l.id)).toEqual(["l-2", "l-3"]);
    expect(filterLeads({ leads: sample, statusTab: "open", q: "ANANYA" })).toEqual([]);
  });

  it("matches opportunity_name, email, society, and source_tag on 7-stage leads", () => {
    const rich = [
      lead({
        id: "l-rich",
        name: "Diya",
        phone: null,
        email: "diya@example.com",
        opportunity_name: "Kathak Evening Batch Enquiry",
        society: "Supertech Livingston",
        source: "email",
        source_tag: "IG-student",
        status: "trial_attended",
      }),
    ];
    expect(filterLeads({ leads: rich, statusTab: "open", q: "livingston" }).map((l) => l.id)).toEqual(["l-rich"]);
    expect(filterLeads({ leads: rich, statusTab: "open", q: "diya@example" }).map((l) => l.id)).toEqual(["l-rich"]);
    expect(filterLeads({ leads: rich, statusTab: "open", q: "ig-student" }).map((l) => l.id)).toEqual(["l-rich"]);
    expect(filterLeads({ leads: rich, statusTab: "open", q: "evening batch" }).map((l) => l.id)).toEqual(["l-rich"]);
  });
});

describe("WhatsApp quick messages", () => {
  it("builds friendly lead and receipt click-to-chat payloads", () => {
    const msg = leadWhatsAppMessage({
      leadName: "Priya Sharma",
      studioName: "Rhythm House",
      interestedStyle: "Kathak",
    });
    expect(msg).toContain("Hi Priya Sharma,");
    expect(msg).toContain("Rhythm House");
    expect(msg).toContain("Kathak");

    const receiptMsg = receiptWhatsAppMessage({
      studentName: "Aarav",
      studioName: "Rhythm House",
      receiptNo: 42,
      amountText: "₹2,000",
    });
    expect(receiptMsg).toContain("Receipt #42");
    expect(receiptMsg).toContain("₹2,000");

    expect(whatsAppShareUrl("+91 98111-22233", msg)).toContain("https://wa.me/919811122233?text=");
  });
});

describe("Kanban pipeline helpers", () => {
  it("exposes 7 left-to-right pipeline stages with Video 1 descriptions", async () => {
    const mod = await import("./leads-filter");
    expect(mod.KANBAN_STAGES).toHaveLength(7);
    expect(mod.KANBAN_STAGES.map((s) => s.status)).toEqual([
      "new",
      "qualified",
      "trial_booked",
      "trial_attended",
      "follow_up",
      "converted",
      "lost",
    ]);
    for (const s of mod.KANBAN_STAGES) {
      expect(s.description.length).toBeGreaterThan(15);
    }
  });

  it("groups leads by stage and sums expected INR revenue cleanly", async () => {
    const mod = await import("./leads-filter");
    const sample: StudioLead[] = [
      lead({ id: "l-1", status: "new", expected_revenue_paise: 300000, priority: 4 }),
      lead({ id: "l-2", status: "new", expected_revenue_paise: 150000, priority: 2 }),
      lead({ id: "l-3", status: "trial_booked", expected_revenue_paise: null }),
    ];
    const grouped = mod.groupLeadsByStage(sample);
    expect(grouped.new.map((l) => l.id)).toEqual(["l-1", "l-2"]);
    expect(grouped.trial_booked.map((l) => l.id)).toEqual(["l-3"]);
    expect(mod.stageRevenuePaise(grouped.new)).toBe(450000);
    expect(mod.priorityStars(4)).toBe("★★★★☆");
    expect(mod.canDragToStage("new", "converted")).toBe(false);
    expect(mod.canDragToStage("converted", "follow_up")).toBe(false);
    expect(mod.canDragToStage("follow_up", "trial_attended")).toBe(true);
  });
});
