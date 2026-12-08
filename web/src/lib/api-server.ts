import "server-only";

import { cookies } from "next/headers";
import { cache } from "react";
import { notFound, redirect } from "next/navigation";

import { apiOrigin } from "@/lib/env";
import type {
  ApiErrorBody,
  ApiKey,
  AttendanceAlerts,
  BatchDetail,
  BatchSummary,
  BillingInvoiceDetail,
  BillingSummary,
  Branch,
  CallCampaign,
  CallLog,
  Conversation,
  Credits,
  DayAttendance,
  DueRow,
  EntityMessages,
  EventDetail,
  FailedWebhookDelivery,
  FeeOverviewSummary,
  FeeStatusFilter,
  FeesReport,
  FeesSummary,
  LeadAnalytics,
  Me,
  MeetingCount,
  MessageWallet,
  MessagingSettings,
  MonthStudents,
  MonthlyRollup,
  MorningSummarySettings,
  Page,
  ParentalConsent,
  PaymentsList,
  Plan,
  QuickReply,
  RangeReport,
  RazorpaySettings,
  Receipt,
  ReminderOverview,
  Room,
  SessionDetail,
  SessionSummary,
  StaffLeaveItem,
  StaffMember,
  StudentAttendance,
  StudentBreak,
  StudentDetail,
  StudentEnrollment,
  StudentFees,
  StudentListItem,
  StudentProgress,
  Studio,
  StudioEvent,
  StudioLead,
  StudioWebhook,
  Summary,
  TeacherAttendanceSummary,
  TelephonySettings,
  Thread,
  TrialSessionOption,
  WaTemplate,
} from "@/lib/types";

/**
 * Calls the Rust API from Server Components, on behalf of the person whose
 * request is being rendered. Only their session cookie is forwarded; the
 * API decides what they may see.
 *
 * Failures that mean "go somewhere else" (not signed in, no studio picked)
 * become redirects. Anything else throws and lands on the error page,
 * which shows a generic message.
 */
const SESSION_COOKIES = ["__Host-ncrm_session", "ncrm_session"];

async function sessionCookieHeader(): Promise<string | null> {
  const jar = await cookies();
  for (const name of SESSION_COOKIES) {
    const value = jar.get(name)?.value;
    if (value) return `${name}=${value}`;
  }
  return null;
}

export class ApiRequestError extends Error {
  constructor(
    public status: number,
    public code: string,
  ) {
    super(`API request failed: ${status} ${code}`);
  }
}

async function apiGet<T>(path: string): Promise<T> {
  const cookie = await sessionCookieHeader();
  if (!cookie) redirect("/sign-in");

  const res = await fetch(new URL(path, apiOrigin()), {
    headers: { cookie, accept: "application/json" },
    cache: "no-store",
    redirect: "manual",
    signal: AbortSignal.timeout(15_000),
  });

  if (res.ok) return (await res.json()) as T;

  const code = ((await res.json().catch(() => null)) as ApiErrorBody | null)?.error?.code ?? "unknown";
  if (code === "not_signed_in") redirect("/sign-in");
  if (code === "choose_studio") redirect("/choose-studio");
  if (code === "not_found") notFound();
  throw new ApiRequestError(res.status, code);
}

/**
 * The signed-in person, or a redirect to sign-in. `cache` makes repeated
 * calls during one render (layout + page) share a single API request.
 */
export const getMe = cache((): Promise<Me> => apiGet<Me>("/auth/me"));

/** Branches of the current studio. */
export function listBranches(): Promise<Branch[]> {
  return apiGet<Branch[]>("/branches");
}

/** Current studio settings. */
export function getStudio(): Promise<Studio> {
  return apiGet<Studio>("/studio");
}

/** Home-screen counts. */
export function getSummary(): Promise<Summary> {
  return apiGet<Summary>("/summary");
}

/** The studio's team. Owners and managers only. */
export function listStaff(): Promise<StaffMember[]> {
  return apiGet<StaffMember[]>("/staff");
}

export type StudentQuery = { q?: string; status?: string; branchId?: string; offset?: number; limit?: number };

/** A page of students. Values are passed as query parameters, never as path. */
export function listStudents(query: StudentQuery): Promise<Page<StudentListItem>> {
  const params = new URLSearchParams();
  if (query.q) params.set("q", query.q.slice(0, 80));
  if (query.status) params.set("status", query.status);
  if (query.branchId && UUID.test(query.branchId)) params.set("branch_id", query.branchId);
  if (query.offset) params.set("offset", String(query.offset));
  params.set("limit", String(query.limit ?? 50));
  return apiGet<Page<StudentListItem>>(`/students?${params.toString()}`);
}

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

/** Ids come from the URL: anything that isn't a UUID is a 404 without asking the API. */
function checkedId(id: string): string {
  if (!UUID.test(id)) notFound();
  return id;
}

/** One student. */
export function getStudent(id: string): Promise<StudentDetail> {
  return apiGet<StudentDetail>(`/students/${checkedId(id)}`);
}

/** A student's classes, current first. */
export function getStudentEnrollments(id: string): Promise<StudentEnrollment[]> {
  return apiGet<StudentEnrollment[]>(`/students/${checkedId(id)}/enrollments`);
}

/** A student's class credits. */
export function getStudentCredits(id: string): Promise<Credits> {
  return apiGet<Credits>(`/students/${checkedId(id)}/credits`);
}

/** Every room in the studio. */
export function listRooms(): Promise<Room[]> {
  return apiGet<Room[]>("/rooms");
}

/** Classes for the timetable. */
export function listBatches(query: { branchId?: string; archived?: boolean } = {}): Promise<BatchSummary[]> {
  const params = new URLSearchParams();
  if (query.branchId && UUID.test(query.branchId)) params.set("branch_id", query.branchId);
  if (query.archived) params.set("archived", "true");
  const qs = params.toString();
  return apiGet<BatchSummary[]>(`/batches${qs ? `?${qs}` : ""}`);
}

/** One class, with its roster when the person may see it. */
export function getBatch(id: string): Promise<BatchDetail> {
  return apiGet<BatchDetail>(`/batches/${checkedId(id)}`);
}

/** Prices. Front desk and up. */
export function listPlans(): Promise<Plan[]> {
  return apiGet<Plan[]>("/plans");
}

/** One day's class meetings (today when no date is given). */
export function listSessions(query: { date?: string; branchId?: string } = {}): Promise<SessionSummary[]> {
  const params = new URLSearchParams();
  if (query.date && /^\d{4}-\d{2}-\d{2}$/.test(query.date)) params.set("date", query.date);
  if (query.branchId && UUID.test(query.branchId)) params.set("branch_id", query.branchId);
  const qs = params.toString();
  return apiGet<SessionSummary[]>(`/sessions${qs ? `?${qs}` : ""}`);
}

/** One class meeting, with its roster when the person may mark it. */
export function getSession(id: string): Promise<SessionDetail> {
  return apiGet<SessionDetail>(`/sessions/${checkedId(id)}`);
}

/** Unmarked classes and absence streaks. */
export function getAttendanceAlerts(): Promise<AttendanceAlerts> {
  return apiGet<AttendanceAlerts>("/attendance/alerts");
}

/** A student's recent attendance. */
export function getStudentAttendance(id: string): Promise<StudentAttendance> {
  return apiGet<StudentAttendance>(`/students/${checkedId(id)}/attendance`);
}

/** A student's scheduled breaks. */
export function getStudentBreaks(id: string): Promise<StudentBreak[]> {
  return apiGet<StudentBreak[]>(`/students/${checkedId(id)}/breaks`);
}

// ------------------------------------------------------------------ fees

export const getFeesSummary = (): Promise<FeesSummary> => apiGet<FeesSummary>("/fees/summary");

export function listDues(
  filters: { branchId?: string; q?: string; overdueOnly?: boolean; limit?: number; offset?: number } = {},
): Promise<Page<DueRow>> {
  const params = new URLSearchParams();
  if (filters.branchId && UUID.test(filters.branchId)) params.set("branch_id", filters.branchId);
  if (filters.q) params.set("q", filters.q.slice(0, 80));
  if (filters.overdueOnly) params.set("overdue_only", "true");
  if (filters.limit) params.set("limit", String(filters.limit));
  if (filters.offset) params.set("offset", String(filters.offset));
  const qs = params.toString();
  return apiGet<Page<DueRow>>(`/fees/dues${qs ? `?${qs}` : ""}`);
}

/** Payments received on one day, with totals by method. */
export function listPayments(day: string): Promise<PaymentsList> {
  const params = new URLSearchParams({ from: day, to: day, limit: "200" });
  return apiGet<PaymentsList>(`/payments?${params.toString()}`);
}

export const getReceipt = (paymentId: string): Promise<Receipt> =>
  apiGet<Receipt>(`/payments/${encodeURIComponent(paymentId)}`);

export const getStudentFees = (studentId: string): Promise<StudentFees> =>
  apiGet<StudentFees>(`/students/${encodeURIComponent(studentId)}/fees`);

export const getRazorpaySettings = (): Promise<RazorpaySettings> =>
  apiGet<RazorpaySettings>("/fees/razorpay");

export const getFeeReminders = (): Promise<ReminderOverview> =>
  apiGet<ReminderOverview>("/fees/reminders");

export function getFeeOverview(query: {
  month?: string;
  status?: FeeStatusFilter;
  branchId?: string;
  q?: string;
} = {}): Promise<FeeOverviewSummary> {
  const params = new URLSearchParams();
  if (query.month && /^\d{4}-\d{2}$/.test(query.month)) params.set("month", query.month);
  if (query.status && query.status !== "all") params.set("status", query.status);
  if (query.branchId && UUID.test(query.branchId)) params.set("branch_id", query.branchId);
  if (query.q) params.set("q", query.q.slice(0, 80));
  const qs = params.toString();
  return apiGet<FeeOverviewSummary>(`/fees/overview${qs ? `?${qs}` : ""}`);
}

export function getTeacherSummary(query: {
  from?: string;
  to?: string;
  branchId?: string;
} = {}): Promise<TeacherAttendanceSummary> {
  const params = new URLSearchParams();
  if (query.from && /^\d{4}-\d{2}-\d{2}$/.test(query.from)) params.set("from", query.from);
  if (query.to && /^\d{4}-\d{2}-\d{2}$/.test(query.to)) params.set("to", query.to);
  if (query.branchId && UUID.test(query.branchId)) params.set("branch_id", query.branchId);
  const qs = params.toString();
  return apiGet<TeacherAttendanceSummary>(`/attendance/teachers/summary${qs ? `?${qs}` : ""}`);
}

export function listTeacherLeaves(query: { from?: string; to?: string } = {}): Promise<StaffLeaveItem[]> {
  const params = new URLSearchParams();
  if (query.from && /^\d{4}-\d{2}-\d{2}$/.test(query.from)) params.set("from", query.from);
  if (query.to && /^\d{4}-\d{2}-\d{2}$/.test(query.to)) params.set("to", query.to);
  const qs = params.toString();
  return apiGet<StaffLeaveItem[]>(`/attendance/teachers/leaves${qs ? `?${qs}` : ""}`);
}

// --------------------------------------------------------------- reports

/** Marks per day across the studio for the last `days` days, oldest first. */
export const getAttendanceReport = (days = 28): Promise<DayAttendance[]> => apiGet<DayAttendance[]>(`/reports/attendance?days=${days}`);

/** Joined and left per month, last six months, oldest first. */
export const getStudentsReport = (): Promise<MonthStudents[]> => apiGet<MonthStudents[]>("/reports/students");

/** Dues by age; this month's collection for roles allowed to see it. */
export const getFeesReport = (): Promise<FeesReport> => apiGet<FeesReport>("/reports/fees");

/** A class's last eight marked meetings, oldest first. */
export const getClassHistory = (batchId: string): Promise<MeetingCount[]> =>
  apiGet<MeetingCount[]>(`/batches/${encodeURIComponent(batchId)}/history`);

export function getRangeReport(query: { from?: string; to?: string; branchId?: string } = {}): Promise<RangeReport> {
  const params = new URLSearchParams();
  if (query.from && /^\d{4}-\d{2}-\d{2}$/.test(query.from)) params.set("from", query.from);
  if (query.to && /^\d{4}-\d{2}-\d{2}$/.test(query.to)) params.set("to", query.to);
  if (query.branchId && UUID.test(query.branchId)) params.set("branch_id", query.branchId);
  const qs = params.toString();
  return apiGet<RangeReport>(`/reports/range${qs ? `?${qs}` : ""}`);
}

export function getReportMonthlyRollup(query: { months?: number; branchId?: string } = {}): Promise<MonthlyRollup[]> {
  const params = new URLSearchParams();
  if (query.months) params.set("months", String(query.months));
  if (query.branchId && UUID.test(query.branchId)) params.set("branch_id", query.branchId);
  const qs = params.toString();
  return apiGet<MonthlyRollup[]>(`/reports/monthly-rollup${qs ? `?${qs}` : ""}`);
}

export const getMorningSummary = (): Promise<MorningSummarySettings> =>
  apiGet<MorningSummarySettings>("/reports/morning-summary");

// ---------------------------------------------------------------- WhatsApp

export const listInbox = (): Promise<Conversation[]> => apiGet<Conversation[]>("/inbox");
export const getThread = (id: string): Promise<Thread> => apiGet<Thread>(`/inbox/${encodeURIComponent(id)}`);
export const getMessagingSettings = (): Promise<MessagingSettings> => apiGet<MessagingSettings>("/messaging/settings");
export const listTemplates = (): Promise<WaTemplate[]> => apiGet<WaTemplate[]>("/messaging/templates");
export const listQuickReplies = (): Promise<QuickReply[]> => apiGet<QuickReply[]>("/inbox/quick-replies");
export const getStudentMessages = (id: string): Promise<EntityMessages> =>
  apiGet<EntityMessages>(`/students/${encodeURIComponent(id)}/messages`);
export const getLeadMessages = (id: string): Promise<EntityMessages> =>
  apiGet<EntityMessages>(`/leads/${encodeURIComponent(id)}/messages`);
export const getMessageWallet = (): Promise<MessageWallet> => apiGet<MessageWallet>("/messaging/wallet");

// -------------------------------------------------------- compliance & events

export const listStudentConsents = (id: string): Promise<ParentalConsent[]> =>
  apiGet<ParentalConsent[]>(`/students/${encodeURIComponent(id)}/consent`);

export const listStudentProgress = (id: string): Promise<StudentProgress[]> =>
  apiGet<StudentProgress[]>(`/students/${encodeURIComponent(id)}/progress`);

export const listEvents = (): Promise<StudioEvent[]> => apiGet<StudioEvent[]>("/events");

export const getEvent = (id: string): Promise<EventDetail> =>
  apiGet<EventDetail>(`/events/${encodeURIComponent(id)}`);

// -------------------------------------------------- onboarding, leads, SaaS

export const getBilling = (): Promise<BillingSummary> => apiGet<BillingSummary>("/billing");
export const getBillingInvoice = (id: string): Promise<BillingInvoiceDetail> =>
  apiGet<BillingInvoiceDetail>(`/billing/invoices/${encodeURIComponent(id)}`);
export const listLeads = (): Promise<StudioLead[]> => apiGet<StudioLead[]>("/leads");
export const getLeadAnalytics = (branchId?: string): Promise<LeadAnalytics> =>
  apiGet<LeadAnalytics>(branchId ? `/leads/analytics?branch_id=${encodeURIComponent(branchId)}` : "/leads/analytics");
export const listTrialSessions = (branchId?: string): Promise<TrialSessionOption[]> =>
  apiGet<TrialSessionOption[]>(
    branchId ? `/leads/trial-sessions?branch_id=${encodeURIComponent(branchId)}` : "/leads/trial-sessions",
  );
export const listApiKeys = (): Promise<ApiKey[]> => apiGet<ApiKey[]>("/integrations/api-keys");
export const listWebhooks = (): Promise<StudioWebhook[]> =>
  apiGet<StudioWebhook[]>("/integrations/webhooks");
export const listFailedWebhookDeliveries = (): Promise<FailedWebhookDelivery[]> =>
  apiGet<FailedWebhookDelivery[]>("/integrations/webhooks/failures");

// ------------------------------------------------------------------ Calling

export const getTelephonySettings = (): Promise<TelephonySettings> =>
  apiGet<TelephonySettings>("/studio/telephony");

export const listCallLogs = (limit = 50): Promise<CallLog[]> =>
  apiGet<CallLog[]>(`/calls/logs?limit=${encodeURIComponent(String(limit))}`);

export const listCallCampaigns = (): Promise<CallCampaign[]> =>
  apiGet<CallCampaign[]>("/calls/campaigns");

export type PublicStudioInfo = {
  slug: string;
  studio_name: string;
  branches: { id: string; name: string }[];
  styles: string[];
};

/** Unauthenticated public lookup for the hosted `/inquire/[slug]` lead page. */
export async function getPublicStudio(slug: string): Promise<PublicStudioInfo | null> {
  if (!/^[A-Za-z0-9_-]{1,64}$/.test(slug)) return null;
  const res = await fetch(new URL(`/public/leads/${encodeURIComponent(slug)}`, apiOrigin()), {
    headers: { accept: "application/json" },
    cache: "no-store",
    redirect: "manual",
    signal: AbortSignal.timeout(10_000),
  });
  if (res.status === 404) return null;
  if (!res.ok) throw new ApiRequestError(res.status, "public_lookup_failed");
  return (await res.json()) as PublicStudioInfo;
}

async function getPublicFlag(path: `/${string}`, fallback: boolean): Promise<boolean> {
  try {
    const res = await fetch(new URL(path, apiOrigin()), {
      headers: { accept: "application/json" },
      cache: "no-store",
      redirect: "manual",
      signal: AbortSignal.timeout(5_000),
    });
    if (!res.ok) return fallback;
    const data = (await res.json()) as { enabled?: boolean };
    return Boolean(data.enabled);
  } catch {
    return fallback;
  }
}

/** Public check on whether self-serve studio signup is open. */
export async function getSignupEnabled(): Promise<boolean> {
  return getPublicFlag("/onboarding/signup", true);
}

/** Public check on whether Google OAuth sign-in is configured. */
export async function getGoogleAuthEnabled(): Promise<boolean> {
  return getPublicFlag("/auth/google/status", false);
}
