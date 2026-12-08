import { describe, expect, it } from "vitest";

import { campaignProgressPct, dispositionBadgeTone } from "./calls";

describe("calls helpers", () => {
  it("computes campaign progress safely including zero-total drafts", () => {
    expect(campaignProgressPct(0, 0)).toBe(0);
    expect(campaignProgressPct(3000, 1500)).toBe(50);
    expect(campaignProgressPct(10, 15)).toBe(100);
  });

  it("maps call status/disposition to clear semantic badge tones", () => {
    expect(dispositionBadgeTone("answered")).toBe("good");
    expect(dispositionBadgeTone("completed")).toBe("good");
    expect(dispositionBadgeTone("ringing")).toBe("accent");
    expect(dispositionBadgeTone("missed")).toBe("attn");
    expect(dispositionBadgeTone("failed")).toBe("attn");
  });
});
