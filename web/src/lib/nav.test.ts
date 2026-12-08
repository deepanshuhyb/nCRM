import { describe, expect, it } from "vitest";

import { BOTTOM_NAV_SLOTS, groupedNavFor, navFor } from "./nav";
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

const FRONT_DESK_CAPS: Capability[] = [
  "view_studio",
  "manage_students",
  "manage_fees",
  "mark_any_attendance",
  "use_inbox",
];

const INSTRUCTOR_CAPS: Capability[] = [
  "view_studio",
  "mark_own_attendance",
];

describe("navFor", () => {
  it("keeps Home, Today, Students, and Fees in the primary mobile bottom bar slots for desk and managers", () => {
    for (const caps of [OWNER_CAPS, FRONT_DESK_CAPS]) {
      const mobilePrimary = navFor(caps).slice(0, BOTTOM_NAV_SLOTS);
      expect(mobilePrimary.map((i) => i.href)).toEqual(["/", "/attendance", "/students", "/fees"]);
    }
  });

  it("shows Classes and Events in the bottom bar for instructors without privileged items", () => {
    const items = navFor(INSTRUCTOR_CAPS);
    expect(items.slice(0, BOTTOM_NAV_SLOTS).map((i) => i.href)).toEqual(["/", "/attendance", "/classes", "/events"]);
    expect(items.some((i) => i.href === "/fees" || i.href === "/students" || i.href === "/team")).toBe(false);
  });

  it("attaches a helpful description to every navigation item", () => {
    const items = navFor(OWNER_CAPS);
    expect(items.every((i) => typeof i.description === "string" && i.description.trim().length >= 8)).toBe(true);
  });
});

describe("groupedNavFor", () => {
  it("groups sidebar items cleanly without duplicates or empty groups", () => {
    const groups = groupedNavFor(OWNER_CAPS);
    expect(groups.length).toBeGreaterThanOrEqual(3);
    expect(groups.every((g) => g.items.length > 0)).toBe(true);
    const flat = groups.flatMap((g) => g.items.map((i) => i.href));
    expect(new Set(flat).size).toBe(flat.length);
    expect(flat).toHaveLength(navFor(OWNER_CAPS).length);

    const instructorGroups = groupedNavFor(INSTRUCTOR_CAPS);
    expect(instructorGroups.every((g) => g.items.length > 0)).toBe(true);
    expect(navFor(OWNER_CAPS).some((i) => i.href === "/attendance/teachers")).toBe(true);
    expect(navFor(INSTRUCTOR_CAPS).some((i) => i.href === "/attendance/teachers")).toBe(true);
    expect(navFor(OWNER_CAPS).some((i) => i.href === "/calls")).toBe(true);
    expect(navFor(FRONT_DESK_CAPS).some((i) => i.href === "/calls")).toBe(true);
    expect(navFor(INSTRUCTOR_CAPS).some((i) => i.href === "/calls")).toBe(false);
  });
});
