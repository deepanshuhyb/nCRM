import { describe, expect, it } from "vitest";

import { fillQuickReplyVariables, filterQuickReplies } from "./quick-replies";
import type { QuickReply } from "./types";

describe("quick-replies helpers", () => {
  it("expands placeholders in a single pass without re-interpolating values", () => {
    const out = fillQuickReplyVariables(
      "Hi {{name}}, welcome to {{studio}}! Enroll via {{inquiry_url}}.",
      {
        name: "{{studio}} Guest",
        studio: "Nrityoddha Academy",
        inquiryUrl: "/inquire/nrityoddha",
      },
    );
    expect(out).toBe(
      "Hi {{studio}} Guest, welcome to Nrityoddha Academy! Enroll via /inquire/nrityoddha.",
    );
  });

  it("falls back to 'there' when recipient name is empty", () => {
    expect(fillQuickReplyVariables("Hi {{name}}", { name: "   ", studio: "Studio" })).toBe("Hi there");
    expect(fillQuickReplyVariables("Hi {{name}}", { studio: "Studio" })).toBe("Hi there");
  });

  it("filters quick replies by query and category", () => {
    const items: QuickReply[] = [
      {
        id: "1",
        title: "Fee Structure",
        category: "fees",
        body: "Monthly plans start at ₹2,000.",
        sort_order: 1,
        created_at: "2026-12-08T00:00:00Z",
      },
      {
        id: "2",
        title: "Book Trial",
        category: "trial",
        body: "Join our weekend trial session.",
        sort_order: 2,
        created_at: "2026-12-08T00:00:00Z",
      },
    ];
    expect(filterQuickReplies(items, "trial", "all").map((i) => i.id)).toEqual(["2"]);
    expect(filterQuickReplies(items, "", "fees").map((i) => i.id)).toEqual(["1"]);
    expect(filterQuickReplies(items, "2,000", "fees").map((i) => i.id)).toEqual(["1"]);
  });
});
