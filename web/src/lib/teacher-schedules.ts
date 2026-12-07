import { addDays, formatDay, isoWeekday } from "./format";
import type { BatchSummary, StaffMember } from "./types";
import { whatsAppShareUrl } from "./whatsapp";

export { whatsAppShareUrl };

/** A single dated class meeting within a teacher's weekly WhatsApp schedule. */
export type TeacherScheduleSlot = {
  batchId: string;
  batchName: string;
  style: string | null;
  weekday: number;
  date: string;
  startsAt: string;
  endsAt: string;
  branchName: string;
  roomName: string | null;
};

/** One teacher's formatted weekly schedule and WhatsApp click-to-chat payload. */
export type TeacherSchedule = {
  staffId: string;
  name: string;
  phone: string;
  slots: TeacherScheduleSlot[];
  message: string;
  whatsappUrl: string | null;
};

/** Aggregated weekly teaching schedules for all active assigned teachers. */
export type TeacherSchedulesWeek = {
  weekStart: string;
  weekEnd: string;
  label: string;
  teachers: TeacherSchedule[];
  unassignedClasses: string[];
  freeInstructors: string[];
};

/** Return the Monday (`YYYY-MM-DD`) of the Monday–Sunday ISO week containing `isoDate`. */
export function weekMondayFor(isoDate: string): string {
  const wd = isoWeekday(isoDate) ?? 1;
  return addDays(isoDate, 1 - wd);
}

function formatSlotLine(slot: TeacherScheduleSlot, showBranch: boolean): string {
  const place = showBranch
    ? [slot.branchName, slot.roomName].filter(Boolean).join(" · ")
    : slot.roomName;
  const where = place ? ` (${place})` : "";
  return `• ${formatDay(slot.date)}, ${slot.startsAt}–${slot.endsAt} — ${slot.batchName}${where}`;
}

function compareSlots(a: TeacherScheduleSlot, b: TeacherScheduleSlot): number {
  return (
    a.date.localeCompare(b.date) ||
    a.startsAt.localeCompare(b.startsAt) ||
    a.endsAt.localeCompare(b.endsAt) ||
    a.batchName.localeCompare(b.batchName)
  );
}

/**
 * Group weekly timetable classes teacher-wise for `weekStart` (Monday) through `weekEnd` (Sunday),
 * respecting batch start/end dates, active flags, and active staff records.
 */
export function buildTeacherSchedules({
  weekStart,
  studioName,
  batches,
  staff,
  showBranch,
  branchName,
}: {
  weekStart: string;
  studioName: string;
  batches: BatchSummary[];
  staff: StaffMember[];
  showBranch: boolean;
  branchName?: string;
}): TeacherSchedulesWeek {
  const weekEnd = addDays(weekStart, 6);
  const label = `${formatDay(weekStart)} – ${formatDay(weekEnd)}`;
  const activeStaff = new Map<string, StaffMember>();
  for (const member of staff) {
    if (member.active) activeStaff.set(member.id, member);
  }

  const slotsByStaff = new Map<string, TeacherScheduleSlot[]>();
  const unassignedSet = new Set<string>();

  for (const b of batches) {
    if (!b.active) continue;
    for (const slot of b.slots) {
      if (slot.weekday < 1 || slot.weekday > 7) continue;
      const date = addDays(weekStart, slot.weekday - 1);
      if (b.starts_on > date) continue;
      if (b.ends_on !== null && b.ends_on < date) continue;

      if (!b.instructor_id) {
        unassignedSet.add(b.name);
        continue;
      }
      if (!activeStaff.has(b.instructor_id)) continue;

      const list = slotsByStaff.get(b.instructor_id) ?? [];
      list.push({
        batchId: b.id,
        batchName: b.name,
        style: b.style,
        weekday: slot.weekday,
        date,
        startsAt: slot.starts_at,
        endsAt: slot.ends_at,
        branchName: b.branch_name,
        roomName: b.room_name,
      });
      slotsByStaff.set(b.instructor_id, list);
    }
  }

  const branchScope = branchName ? ` (${branchName})` : "";
  const teachers: TeacherSchedule[] = [];

  for (const [staffId, rawSlots] of slotsByStaff.entries()) {
    const member = activeStaff.get(staffId);
    if (!member) continue;
    const slots = [...rawSlots].sort(compareSlots);
    const lines = slots.map((s) => formatSlotLine(s, showBranch));
    const message = `Hi ${member.name},\n\nHere is your class schedule at ${studioName}${branchScope} for ${label}:\n\n${lines.join("\n")}`;
    teachers.push({
      staffId: member.id,
      name: member.name,
      phone: member.phone,
      slots,
      message,
      whatsappUrl: whatsAppShareUrl(member.phone, message),
    });
  }

  teachers.sort((a, b) => a.name.localeCompare(b.name));

  const freeInstructors = staff
    .filter((s) => s.active && s.role === "instructor" && !slotsByStaff.has(s.id))
    .map((s) => s.name)
    .sort((a, b) => a.localeCompare(b));

  const unassignedClasses = [...unassignedSet].sort((a, b) => a.localeCompare(b));

  return {
    weekStart,
    weekEnd,
    label,
    teachers,
    unassignedClasses,
    freeInstructors,
  };
}
