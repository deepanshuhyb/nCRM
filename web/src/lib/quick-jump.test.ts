import { describe, expect, it } from "vitest";

import { navFor } from "./nav";
import { filterNavTargets } from "./quick-jump";
import type { Capability } from "./types";

const OWNER_CAPS: Capability[] = [
  "view_studio",
  "manage_branches",
  "manage_staff",
  "manage_students",
  "manage_classes",
  "manage_fees",
  "adjust_fees",
  "mark_any_attendance",
  "mark_own_attendance",
  "view_financials",
  "manage_billing",
  "use_inbox",
  "manage_messaging",
];

describe("filterNavTargets", () => {
  const items = navFor(OWNER_CAPS);

  it("returns all items when query is blank and matches labels/descriptions cleanly", () => {
    expect(filterNavTargets(items, "")).toHaveLength(items.length);
    expect(filterNavTargets(items, "whatsapp").map((i) => i.href)).toEqual(["/inbox", "/classes", "/leads"]);
    expect(filterNavTargets(items, "timezone").map((i) => i.href)).toEqual(["/branches"]);
  });

  it("excludes routes the user has no access to when given filtered nav items", () => {
    const teacherItems = navFor(["view_studio", "mark_own_attendance"]);
    expect(filterNavTargets(teacherItems, "fees")).toEqual([]);
    expect(filterNavTargets(teacherItems, "students")).toEqual([]);
  });
});
