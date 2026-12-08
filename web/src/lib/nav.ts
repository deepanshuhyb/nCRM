import type { IconName } from "@/components/icons";
import type { Capability } from "./types";

export type NavSection = "daily" | "schedule" | "studio";

export type NavItem = {
  href: string;
  label: string;
  icon: IconName;
  section: NavSection;
  description: string;
};

export type NavGroup = {
  id: NavSection;
  label: string;
  items: NavItem[];
};

/** How many items the phone's bottom bar shows before "More". */
export const BOTTOM_NAV_SLOTS = 4;

const SECTION_LABELS: { id: NavSection; label: string }[] = [
  { id: "daily", label: "Daily" },
  { id: "schedule", label: "Schedule & growth" },
  { id: "studio", label: "Studio" },
];

/**
 * The pages a role can open, ordered so phones get daily work in the first
 * four bottom-bar slots. Hiding a page here is convenience; the API enforces
 * capabilities independently.
 */
export function navFor(capabilities: Capability[]): NavItem[] {
  const can = new Set(capabilities);
  const items: (NavItem | false)[] = [
    {
      href: "/",
      label: "Home",
      icon: "home",
      section: "daily",
      description: "Today’s snapshot, urgent tasks, and studio health.",
    },
    {
      href: "/attendance",
      label: "Today",
      icon: "today",
      section: "daily",
      description: "Mark classes, track teacher check-ins, and book drop-ins.",
    },
    can.has("manage_students") && {
      href: "/students",
      label: "Students",
      icon: "students",
      section: "daily",
      description: "Search active students, contacts, enrollments, and attendance.",
    },
    can.has("manage_fees") && {
      href: "/fees",
      label: "Fees",
      icon: "fees",
      section: "daily",
      description: "Who owes, today’s receipts, reminders, and fee setup.",
    },
    can.has("use_inbox") && {
      href: "/inbox",
      label: "Inbox",
      icon: "inbox",
      section: "daily",
      description: "WhatsApp parent conversations, bot mode, and templates.",
    },
    {
      href: "/classes",
      label: "Classes",
      icon: "classes",
      section: "schedule",
      description: "Weekly timetable, class rosters, prices, and WhatsApp teacher schedules.",
    },
    {
      href: "/events",
      label: "Events",
      icon: "events",
      section: "schedule",
      description: "Workshops, showcases, recitals, and registrations.",
    },
    {
      href: "/attendance/teachers",
      label: "Teacher logs",
      icon: "team",
      section: "schedule",
      description: "Instructor attendance, classes taught, substitutes, and leave dates.",
    },
    can.has("manage_students") && {
      href: "/leads",
      label: "Leads",
      icon: "leads",
      section: "schedule",
      description: "Walk-in, Instagram, WhatsApp, and website enquiries.",
    },
    can.has("use_inbox") && {
      href: "/calls",
      label: "Calls",
      icon: "phone",
      section: "schedule",
      description: "Click-to-call dialer, outbound campaigns, and call logs.",
    },
    {
      href: "/reports",
      label: "Reports",
      icon: "reports",
      section: "schedule",
      description: "Attendance trends, revenue reports, and CSV exports.",
    },
    can.has("manage_staff") && {
      href: "/team",
      label: "Team",
      icon: "team",
      section: "studio",
      description: "Instructors, front desk, managers, and sign-in access.",
    },
    {
      href: "/branches",
      label: "Branches",
      icon: "branches",
      section: "studio",
      description: "Teaching locations, rooms, studio name, and timezone.",
    },
    can.has("manage_billing") && {
      href: "/studio",
      label: "Billing & API",
      icon: "studio",
      section: "studio",
      description: "Subscription plan, GST settings, Google Sheets, and webhooks.",
    },
  ];
  return items.filter((i): i is NavItem => i !== false);
}

/** Group permitted navigation items into labelled sidebar sections. */
export function groupedNavFor(capabilities: Capability[]): NavGroup[] {
  const items = navFor(capabilities);
  return SECTION_LABELS.map((sec) => ({
    ...sec,
    items: items.filter((i) => i.section === sec.id),
  })).filter((g) => g.items.length > 0);
}
