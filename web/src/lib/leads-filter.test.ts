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
    phone: "+919811122233",
    source: "walk_in",
    interested_style: "Kathak",
    notes: null,
    external_lead_id: null,
    status: "new",
    converted_student_id: null,
    created_at: "2026-11-20T10:00:00Z",
    updated_at: "2026-11-20T10:00:00Z",
    ...overrides,
  };
}

describe("filterLeads", () => {
  const sample = [
    lead({ id: "l-1", name: "Priya Sharma", phone: "+919811122233", status: "new", branch_id: "b-1" }),
    lead({ id: "l-2", name: "Rohan Das", phone: "+919822233344", status: "trial_scheduled", branch_id: "b-2", interested_style: "Hip-hop" }),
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
