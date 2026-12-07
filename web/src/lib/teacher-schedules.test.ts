import { describe, expect, it } from "vitest";

import type { BatchSummary, StaffMember } from "./types";
import { buildTeacherSchedules, weekMondayFor, whatsAppShareUrl } from "./teacher-schedules";

function staff(overrides: Partial<StaffMember> = {}): StaffMember {
  return {
    id: "staff-1",
    org_id: "org-1",
    branch_id: null,
    phone: "+919811122233",
    name: "Meera Nair",
    role: "instructor",
    active: true,
    created_at: "2026-01-01T00:00:00Z",
    ...overrides,
  };
}

function batch(overrides: Partial<BatchSummary> = {}): BatchSummary {
  return {
    id: "batch-1",
    org_id: "org-1",
    branch_id: "branch-1",
    room_id: "room-1",
    instructor_id: "staff-1",
    name: "Kathak Beginners",
    style: "Kathak",
    capacity: 20,
    drop_in_capacity: 2,
    starts_on: "2026-01-01",
    ends_on: null,
    active: true,
    version: 1,
    created_at: "2026-01-01T00:00:00Z",
    updated_at: "2026-01-01T00:00:00Z",
    branch_name: "Hauz Khas",
    room_name: "Studio A",
    instructor_name: "Meera Nair",
    enrolled: 12,
    slots: [{ weekday: 1, starts_at: "17:00", ends_at: "18:00" }],
    ...overrides,
  };
}

describe("weekMondayFor", () => {
  it("returns the Monday of the ISO week containing the date", () => {
    expect(weekMondayFor("2026-11-23")).toBe("2026-11-23"); // Monday
    expect(weekMondayFor("2026-11-27")).toBe("2026-11-23"); // Friday
    expect(weekMondayFor("2026-11-29")).toBe("2026-11-23"); // Sunday
  });
});

describe("whatsAppShareUrl", () => {
  it("strips formatting and builds an encoded wa.me URL", () => {
    const url = whatsAppShareUrl("+91 98111-22233", "Hi Meera\nLine & 2?");
    expect(url).toBe("https://wa.me/919811122233?text=Hi%20Meera%0ALine%20%26%202%3F");
  });

  it("handles 00-prefixed international digits cleanly", () => {
    expect(whatsAppShareUrl("00919811122233", "Hello")).toBe("https://wa.me/919811122233?text=Hello");
  });

  it("returns null for missing, too-short, or oversized phone values", () => {
    expect(whatsAppShareUrl("", "Hello")).toBeNull();
    expect(whatsAppShareUrl("12345", "Hello")).toBeNull();
    expect(whatsAppShareUrl("1234567890123456", "Hello")).toBeNull();
  });
});

describe("buildTeacherSchedules", () => {
  it("groups weekly slots per active teacher, sorted chronologically with studio context", () => {
    const teachers: StaffMember[] = [
      staff({ id: "s1", name: "Meera Nair", phone: "+919811122233", role: "instructor" }),
      staff({ id: "s2", name: "Aarav Verma", phone: "+919811100000", role: "manager" }),
      staff({ id: "s3", name: "Kiran Rao", phone: "+919811199999", role: "instructor" }),
      staff({ id: "s4", name: "Nisha Desk", phone: "+919811188888", role: "front_desk" }),
    ];

    const batches: BatchSummary[] = [
      batch({
        id: "b1",
        name: "Kathak Beginners",
        instructor_id: "s1",
        branch_name: "Hauz Khas",
        room_name: "Room 1",
        slots: [
          { weekday: 5, starts_at: "18:00", ends_at: "19:00" }, // Fri 27 Nov
          { weekday: 1, starts_at: "17:00", ends_at: "18:00" }, // Mon 23 Nov
        ],
      }),
      batch({
        id: "b2",
        name: "Morning Stretch",
        instructor_id: "s1",
        branch_name: "Noida 18",
        room_name: null,
        slots: [{ weekday: 1, starts_at: "08:00", ends_at: "09:00" }], // Mon 23 Nov earlier
      }),
      batch({
        id: "b3",
        name: "Choreography Lab",
        instructor_id: "s2", // Manager who also teaches
        branch_name: "Hauz Khas",
        room_name: "Room 2",
        slots: [{ weekday: 3, starts_at: "19:00", ends_at: "20:30" }],
      }),
    ];

    const result = buildTeacherSchedules({
      weekStart: "2026-11-23",
      studioName: "Rhythm House",
      batches,
      staff: teachers,
      showBranch: true,
    });

    expect(result.weekStart).toBe("2026-11-23");
    expect(result.weekEnd).toBe("2026-11-29");
    expect(result.label).toBe("Monday 23 Nov – Sunday 29 Nov");
    expect(result.unassignedClasses).toEqual([]);
    // Only instructors with 0 classes (not front_desk) appear in freeInstructors
    expect(result.freeInstructors).toEqual(["Kiran Rao"]);

    expect(result.teachers.map((t) => t.name)).toEqual(["Aarav Verma", "Meera Nair"]);

    const meera = result.teachers[1];
    expect(meera.slots.map((s) => `${s.date} ${s.startsAt} ${s.batchName}`)).toEqual([
      "2026-11-23 08:00 Morning Stretch",
      "2026-11-23 17:00 Kathak Beginners",
      "2026-11-27 18:00 Kathak Beginners",
    ]);
    expect(meera.message).toContain("Hi Meera Nair,");
    expect(meera.message).toContain("Rhythm House for Monday 23 Nov – Sunday 29 Nov:");
    expect(meera.message).toContain("• Monday 23 Nov, 08:00–09:00 — Morning Stretch (Noida 18)");
    expect(meera.message).toContain("• Monday 23 Nov, 17:00–18:00 — Kathak Beginners (Hauz Khas · Room 1)");
    expect(meera.whatsappUrl).toBe(
      `https://wa.me/919811122233?text=${encodeURIComponent(meera.message)}`,
    );
  });

  it("respects batch active flag, mid-week start/end dates, inactive staff, and unassigned classes", () => {
    const teachers: StaffMember[] = [
      staff({ id: "s1", name: "Meera Nair", active: true }),
      staff({ id: "s2", name: "Departed Teacher", active: false }),
    ];

    const batches: BatchSummary[] = [
      // Starts Thursday Nov 26 -> Monday slot excluded, Thursday slot included
      batch({
        id: "b1",
        name: "Midweek Start",
        instructor_id: "s1",
        starts_on: "2026-11-26",
        ends_on: "2026-11-27",
        slots: [
          { weekday: 1, starts_at: "10:00", ends_at: "11:00" }, // Nov 23 (before starts_on)
          { weekday: 4, starts_at: "10:00", ends_at: "11:00" }, // Nov 26 (active)
          { weekday: 6, starts_at: "10:00", ends_at: "11:00" }, // Nov 28 (after ends_on)
        ],
      }),
      // Inactive batch ignored
      batch({
        id: "b2",
        name: "Archived Class",
        instructor_id: "s1",
        active: false,
        slots: [{ weekday: 2, starts_at: "10:00", ends_at: "11:00" }],
      }),
      // Departed instructor ignored
      batch({
        id: "b3",
        name: "Old Instructor Batch",
        instructor_id: "s2",
        slots: [{ weekday: 2, starts_at: "12:00", ends_at: "13:00" }],
      }),
      // Unassigned active batch surfaced in unassignedClasses
      batch({
        id: "b4",
        name: "Open Jam",
        instructor_id: null,
        slots: [{ weekday: 5, starts_at: "16:00", ends_at: "17:00" }],
      }),
    ];

    const result = buildTeacherSchedules({
      weekStart: "2026-11-23",
      studioName: "Rhythm House",
      batches,
      staff: teachers,
      showBranch: false,
      branchName: "Hauz Khas",
    });

    expect(result.teachers).toHaveLength(1);
    expect(result.teachers[0].slots.map((s) => s.date)).toEqual(["2026-11-26"]);
    expect(result.teachers[0].message).toContain("at Rhythm House (Hauz Khas)");
    expect(result.teachers[0].message).toContain("— Midweek Start (Studio A)");
    expect(result.teachers[0].message).not.toContain("Hauz Khas · Studio A");
    expect(result.unassignedClasses).toEqual(["Open Jam"]);
  });
});
