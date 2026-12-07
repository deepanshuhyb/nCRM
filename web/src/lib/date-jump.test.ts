import { describe, expect, it } from "vitest";

import { buildDateJumpHref, isValidJumpDate } from "./date-jump";

describe("isValidJumpDate", () => {
  it("accepts YYYY-MM-DD dates within [min, max]", () => {
    expect(isValidJumpDate("2026-11-27", "2026-08-29", "2026-12-27")).toBe(true);
    expect(isValidJumpDate("2026-08-29", "2026-08-29", "2026-12-27")).toBe(true);
    expect(isValidJumpDate("2026-12-27", "2026-08-29", "2026-12-27")).toBe(true);
  });

  it("rejects out-of-range or malformed dates", () => {
    expect(isValidJumpDate("", "2026-08-29", "2026-12-27")).toBe(false);
    expect(isValidJumpDate("2026-08-28", "2026-08-29", "2026-12-27")).toBe(false);
    expect(isValidJumpDate("2026-12-28", "2026-08-29", "2026-12-27")).toBe(false);
    expect(isValidJumpDate("27-11-2026", "2026-08-29", "2026-12-27")).toBe(false);
  });
});

describe("buildDateJumpHref", () => {
  it("preserves extra params and drops date query when returning to defaultDate", () => {
    expect(
      buildDateJumpHref({
        basePath: "/attendance",
        paramName: "date",
        nextDate: "2026-11-25",
        defaultDate: "2026-11-29",
        extraParams: { branch: "b-1" },
      }),
    ).toBe("/attendance?branch=b-1&date=2026-11-25");

    expect(
      buildDateJumpHref({
        basePath: "/attendance",
        paramName: "date",
        nextDate: "2026-11-29",
        defaultDate: "2026-11-29",
        extraParams: { branch: "b-1" },
      }),
    ).toBe("/attendance?branch=b-1");

    expect(
      buildDateJumpHref({
        basePath: "/fees",
        paramName: "day",
        nextDate: "2026-11-29",
        defaultDate: "2026-11-29",
      }),
    ).toBe("/fees");
  });
});
