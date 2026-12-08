import { describe, expect, it } from "vitest";

import { feeStatusMeta, monthLabel, recentMonthsList, recoveryRatePercent } from "./fees-overview";

describe("fees-overview helpers", () => {
  it("maps paid vs pending vs overdue statuses to accessible Green and Red tags", () => {
    expect(feeStatusMeta("paid")).toEqual({ label: "Paid", tagClass: "tag-good" });
    expect(feeStatusMeta("pending")).toEqual({ label: "Pending", tagClass: "tag-attn" });
    expect(feeStatusMeta("overdue")).toEqual({ label: "Overdue", tagClass: "tag-attn" });
  });

  it("builds recent YYYY-MM options and computes safe recovery percentages", () => {
    const months = recentMonthsList("2026-12-08", 6);
    expect(months[0]).toBe("2026-12");
    expect(months[1]).toBe("2026-11");
    expect(months).toHaveLength(6);
    expect(monthLabel("2026-12")).toBe("Dec 2026");

    expect(recoveryRatePercent(0, 0)).toBe(100);
    expect(recoveryRatePercent(200_000, 150_000)).toBe(75);
  });
});
