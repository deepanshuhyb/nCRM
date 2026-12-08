/** Shapes returned by the Rust API. Keep in step with `crates/ncrm-api`. */

export type Role = "owner" | "manager" | "front_desk" | "instructor";

export type Capability =
  | "view_studio"
  | "manage_branches"
  | "manage_staff"
  | "manage_students"
  | "manage_classes"
  | "manage_fees"
  | "adjust_fees"
  | "mark_any_attendance"
  | "mark_own_attendance"
  | "view_financials"
  | "manage_billing"
  | "use_inbox"
  | "manage_messaging";

export type Membership = {
  org_id: string;
  org_name: string;
  staff_id: string;
  staff_name: string;
  role: Role;
};

export type CurrentStudio = Membership & {
  capabilities: Capability[];
  plan_code: string;
  subscription_status: string;
  subscription_active: boolean;
  whatsapp_connected: boolean;
};

export type Me = {
  phone: string;
  email: string | null;
  email_verified: boolean;
  has_password: boolean;
  google_linked?: boolean;
  studio: CurrentStudio | null;
  memberships: Membership[];
};

export type AccountSnapshot = {
  phone: string;
  email: string | null;
  email_verified: boolean;
  has_password: boolean;
  google_linked?: boolean;
};

export type SignupResponse = {
  studio: Studio;
  owner_id: string;
  signed_in: boolean;
  email_verified?: boolean;
  next_step: "verify_email" | "dashboard" | "verify_otp";
};

export type Studio = {
  id: string;
  name: string;
  slug: string;
  timezone: string;
  created_at: string;
};

export type Branch = {
  id: string;
  org_id: string;
  name: string;
  address: string | null;
  timezone: string | null;
  active: boolean;
  created_at: string;
};

export type ApiErrorBody = { error: { code: string; message: string } };

export const ROLE_LABEL: Record<Role, string> = {
  owner: "Owner",
  manager: "Manager",
  front_desk: "Front desk",
  instructor: "Instructor",
};

export type StaffMember = {
  id: string;
  org_id: string;
  branch_id: string | null;
  phone: string;
  email?: string | null;
  name: string;
  role: Role;
  active: boolean;
  created_at: string;
};

export type StudentStatus = "active" | "paused" | "left";
export type Relation = "self" | "mother" | "father" | "guardian" | "other";

export const STATUS_LABEL: Record<StudentStatus, string> = {
  active: "Active",
  paused: "On a break",
  left: "Left",
};

export const RELATION_LABEL: Record<Relation, string> = {
  self: "Themselves",
  mother: "Mother",
  father: "Father",
  guardian: "Guardian",
  other: "Other",
};

export type ContactLink = {
  contact_id: string;
  name: string;
  phone: string;
  relation: Relation;
  is_primary: boolean;
  student_count: number;
};

export type ContactSummary = {
  id: string;
  name: string;
  phone: string;
  student_count: number;
  student_names: string[];
};

export type Student = {
  id: string;
  org_id: string;
  branch_id: string | null;
  name: string;
  email: string | null;
  society: string | null;
  date_of_birth: string | null;
  status: StudentStatus;
  notes: string | null;
  joined_on: string;
  /** The studio's date when the record was entered; later than joined_on means backdated. */
  entered_on: string;
  created_at: string;
  updated_at: string;
  version: number;
  parental_consent_status: "not_required" | "pending" | "verified" | "withdrawn";
  erased_at: string | null;
};

export type StudentDetail = Student & { contacts: ContactLink[] };

export type StudentListItem = {
  id: string;
  name: string;
  status: StudentStatus;
  branch_id: string | null;
  branch_name: string | null;
  joined_on: string;
  primary_contact_name: string | null;
  primary_contact_phone: string | null;
};

export type Page<T> = { items: T[]; total: number; limit: number; offset: number };

export type Summary = {
  branches: number;
  open_branches: number;
  active_students: number;
  active_team: number;
  classes: number;
  plans: number;
  classes_today: number;
  /** Classes in the last week that are over and not fully marked. */
  unmarked: number;
  /** Fees still to collect; null for roles that don't handle fees. */
  dues_paise: number | null;
  students_owing: number | null;
  /** WhatsApp conversations waiting for a person; null without the inbox. */
  inbox_waiting: number | null;
  /** The studio's date, YYYY-MM-DD. */
  today: string;
};

export type Room = {
  id: string;
  org_id: string;
  branch_id: string;
  name: string;
  capacity: number | null;
  active: boolean;
  created_at: string;
};

/** One weekly meeting. 1 = Monday … 7 = Sunday; times are "HH:MM". */
export type Slot = { weekday: number; starts_at: string; ends_at: string };

export type Batch = {
  id: string;
  org_id: string;
  branch_id: string;
  room_id: string | null;
  instructor_id: string | null;
  name: string;
  style: string | null;
  capacity: number | null;
  drop_in_capacity: number | null;
  starts_on: string;
  ends_on: string | null;
  active: boolean;
  version: number;
  created_at: string;
  updated_at: string;
};

export type BatchSummary = Batch & {
  branch_name: string;
  room_name: string | null;
  instructor_name: string | null;
  enrolled: number;
  slots: Slot[];
};

export type RosterEntry = {
  enrollment_id: string;
  student_id: string;
  student_name: string;
  student_status: StudentStatus;
  plan_id: string | null;
  plan_name: string | null;
  starts_on: string;
  entered_on: string;
};

/** `roster` is null when the person may not see who's in the class. */
export type BatchDetail = BatchSummary & { roster: RosterEntry[] | null };

export type PlanKind = "monthly" | "pack" | "drop_in";

export const PLAN_KIND_LABEL: Record<PlanKind, string> = {
  monthly: "Monthly fee",
  pack: "Class pack",
  drop_in: "Drop-in",
};

export type Plan = {
  id: string;
  org_id: string;
  name: string;
  kind: PlanKind;
  price_paise: number;
  classes: number | null;
  valid_days: number | null;
  active: boolean;
  created_at: string;
  updated_at: string;
};

export type StudentEnrollment = {
  id: string;
  batch_id: string;
  batch_name: string;
  style: string | null;
  branch_name: string;
  plan_id: string | null;
  plan_name: string | null;
  plan_price_paise: number | null;
  starts_on: string;
  ended_on: string | null;
  entered_on: string;
  slots: Slot[];
};

export type CreditLot = {
  id: string;
  plan_id: string | null;
  plan_name: string | null;
  classes: number;
  remaining: number;
  price_paise: number;
  expires_on: string | null;
  expired: boolean;
  is_makeup: boolean;
  note: string | null;
  created_at: string;
};

export type Credits = {
  available: number;
  next_expiry: { on: string; classes: number } | null;
  lots: CreditLot[];
};

export type ImportOutcome = "ready" | "already_here" | "repeated" | "cannot_import";

export type ImportPreviewRow = {
  row: number;
  name: string;
  outcome: ImportOutcome;
  notes: string[];
  email: string | null;
  society: string | null;
  opening_balance_paise: number | null;
  pack_credits: number | null;
  branch_name: string | null;
  class_name: string | null;
  plan_name: string | null;
  joined_on: string;
  date_of_birth: string | null;
  contacts: { name: string; phone: string; relation: Relation }[];
};

export type ImportPreview = {
  sheet_name: string | null;
  columns: { title: string; used_as: string }[];
  ignored_columns: string[];
  total: number;
  ready: number;
  already_here: number;
  repeated: number;
  cannot_import: number;
  ready_with_notes: number;
  rows: ImportPreviewRow[];
};

export type ImportResult = { added: number; enrolled: number; skipped: number };

export type AttendanceStatus = "present" | "late" | "absent" | "excused";

export const ATTENDANCE_LABEL: Record<AttendanceStatus, string> = {
  present: "Present",
  late: "Late",
  absent: "Absent",
  excused: "Excused",
};

export type SessionSummary = {
  id: string;
  batch_id: string;
  batch_name: string;
  branch_id: string;
  branch_name: string;
  room_id: string | null;
  room_name: string | null;
  on_date: string;
  starts_at: string;
  ends_at: string;
  status: "scheduled" | "cancelled";
  cancel_reason: string | null;
  manual: boolean;
  capacity: number | null;
  drop_in_capacity: number | null;
  instructor_id: string | null;
  instructor_name: string | null;
  teacher_present: boolean | null;
  expected: number;
  came: number;
  away: number;
  unmarked: number;
  booked: number;
  waitlisted: number;
  ended: boolean;
};

export type BookingStatus = "booked" | "waitlisted" | "cancelled";

export type SessionBooking = {
  id: string;
  student_id: string;
  student_name: string;
  status: BookingStatus;
  credits_left: number;
  waitlist_position: number | null;
  booked_at: string;
};

export type RosterMark = {
  student_id: string;
  student_name: string;
  status: AttendanceStatus | null;
  drop_in: boolean;
  pays_with_credits: boolean;
  credits_left: number;
  owes_credit: boolean;
  absences_in_a_row: number;
};

export type SessionTrial = {
  lead_id: string;
  name: string;
  phone: string | null;
  interested_style: string | null;
  status: LeadStatus;
  trial_outcome: "pending" | "attended" | "no_show" | string;
};

export type TrialSessionOption = {
  id: string;
  batch_id: string;
  batch_name: string;
  branch_id: string;
  branch_name: string;
  style: string | null;
  on_date: string;
  starts_at: string;
  ends_at: string;
  instructor_name: string | null;
  capacity: number | null;
  spots_taken: number;
};

export type SessionDetail = SessionSummary & {
  can_mark: boolean;
  has_marks: boolean;
  roster: RosterMark[] | null;
  bookings: SessionBooking[] | null;
  trials: SessionTrial[] | null;
};

export type BookingOutcome = {
  booking: SessionBooking;
  session: SessionDetail;
};

export type CancelBookingOutcome = {
  promoted_student_id: string | null;
  promoted_student_name: string | null;
  session: SessionDetail;
};

export type StudentBreak = {
  id: string;
  student_id: string;
  starts_on: string;
  ends_on: string;
  reason: string | null;
  active_now: boolean;
  created_at: string;
};

export type AttendanceAlerts = {
  unmarked: SessionSummary[];
  streaks: { student_id: string; student_name: string; batch_id: string; batch_name: string; absences: number }[];
};

export type StudentAttendance = {
  came: number;
  missed: number;
  recent: { id: string; on_date: string; batch_name: string; status: AttendanceStatus; drop_in: boolean; has_makeup: boolean }[];
};

// ------------------------------------------------------------------ fees

export type ChargeKind = "monthly" | "pack" | "drop_in" | "other";
export type PaymentMethod = "cash" | "upi" | "card" | "bank_transfer" | "cheque" | "other";

export const PAYMENT_METHOD_LABEL: Record<PaymentMethod, string> = {
  cash: "Cash",
  upi: "UPI",
  card: "Card",
  bank_transfer: "Bank transfer",
  cheque: "Cheque",
  other: "Other",
};
export const PAYMENT_METHODS = Object.keys(PAYMENT_METHOD_LABEL) as PaymentMethod[];

export type Charge = {
  id: string;
  kind: ChargeKind;
  description: string;
  amount_paise: number;
  waived_paise: number;
  paid_paise: number;
  due_on: string;
  period_start: string | null;
  overdue: boolean;
  created_at: string;
  voided_at: string | null;
  void_reason: string | null;
};

export type PaymentLink = {
  id: string;
  student_id: string;
  amount_paise: number;
  description: string;
  provider_link_id: string;
  short_url: string;
  status: string;
  payment_id: string | null;
  created_at: string;
};

export type Payment = {
  id: string;
  student_id: string;
  student_name: string;
  receipt_no: number;
  amount_paise: number;
  /** Paid ahead: not used by any charge yet. */
  unallocated_paise: number;
  method: PaymentMethod;
  reference: string | null;
  note: string | null;
  received_on: string;
  received_by_name: string;
  created_at: string;
  voided_at: string | null;
  void_reason: string | null;
};

export type StudentFees = {
  due_paise: number;
  overdue_paise: number;
  advance_paise: number;
  charges: Charge[];
  payments: Payment[];
  payment_links: PaymentLink[];
};

export type RazorpaySettings = {
  configured: boolean;
  key_id: string | null;
  has_key_secret: boolean;
  has_webhook_secret: boolean;
};

export type ReminderSettings = {
  enabled: boolean;
  upcoming_days: number;
  overdue_days: number;
  escalate_days: number;
};

export type ReminderFallback = {
  id: string;
  student_id: string;
  student_name: string;
  charge_id: string;
  description: string;
  stage: number;
  channel: string;
  amount_paise: number;
  due_on: string;
  created_at: string;
};

export type ReminderOverview = {
  settings: ReminderSettings;
  fallbacks: ReminderFallback[];
};

export type WalletEntry = {
  id: string;
  kind: string;
  credits: number;
  category: string | null;
  note: string | null;
  created_at: string;
};

export type WalletPack = {
  code: string;
  label: string;
  credits: number;
  price_paise: number;
};

export type MessageWallet = {
  credits_balance: number;
  used_this_month: number;
  entries: WalletEntry[];
  live_billing: boolean;
  packs: WalletPack[];
};

export type Receipt = {
  payment: Payment;
  studio_name: string;
  lines: { description: string; amount_paise: number }[];
  still_due_paise: number;
};

export type DueRow = {
  student_id: string;
  student_name: string;
  branch_name: string | null;
  due_paise: number;
  overdue_paise: number;
  oldest_due_on: string;
};

export type FeesSummary = {
  /** First day of the first month monthly fees are created for; null when off. */
  fees_from: string | null;
  fee_due_day: number;
  due_paise: number;
  overdue_paise: number;
  students_owing: number;
  /** Null for roles that can't see financial reports. */
  collected_this_month_paise: number | null;
};

export type FeeStatusFilter = "all" | "paid" | "pending" | "overdue";
export type StudentFeeStatus = "paid" | "pending" | "overdue";

export type StudentFeeOverviewRow = {
  student_id: string;
  student_name: string;
  student_status: string;
  branch_id: string | null;
  branch_name: string | null;
  phone: string | null;
  total_paise: number;
  paid_paise: number;
  pending_paise: number;
  overdue_paise: number;
  advance_paise: number;
  last_paid_on: string | null;
  status: StudentFeeStatus;
};

export type FeeOverviewSummary = {
  month: string | null;
  total_billed_paise: number;
  recovered_paise: number;
  pending_recovery_paise: number;
  recovery_percent: number;
  paid_students: number;
  pending_students: number;
  overdue_students: number;
  items: StudentFeeOverviewRow[];
};

export type TeacherSummaryRow = {
  staff_id: string;
  staff_name: string;
  role: string;
  branch_id: string | null;
  branch_name: string | null;
  scheduled_sessions: number;
  taught_count: number;
  absent_count: number;
  unmarked_count: number;
  substituted_in_count: number;
  distinct_days_taught: number;
  leave_days: number;
};

export type TeacherAttendanceSummary = {
  from: string;
  to: string;
  instructors: TeacherSummaryRow[];
};

export type StaffLeaveItem = {
  id: string;
  staff_id: string;
  staff_name: string;
  leave_date: string;
  reason: string | null;
  status: string;
  created_at: string;
};

export type PaymentsList = {
  from: string;
  to: string;
  items: Payment[];
  total: number;
  limit: number;
  offset: number;
  by_method: { method: PaymentMethod; amount_paise: number; payments: number }[];
  collected_paise: number;
};

// --------------------------------------------------------------- reports

export type DayAttendance = { date: string; came: number; away: number };
export type MonthStudents = { month: string; joined: number; left: number };
export type AgeBucket = { key: "not_due" | "week" | "month" | "older"; due_paise: number; students: number };
export type FeesReport = {
  month: string;
  ageing: AgeBucket[];
  /** Null for roles that can't see financial reports. */
  collection: { charged_paise: number; collected_paise: number; days: { date: string; collected_paise: number }[] } | null;
};
export type MeetingCount = { on_date: string; starts_at: string; status: "scheduled" | "cancelled"; came: number; away: number };

export type DaySummary = {
  date: string;
  came: number;
  away: number;
  joined: number;
  left: number;
};

export type RangeReport = {
  from: string;
  to: string;
  total_came: number;
  total_away: number;
  total_joined: number;
  total_left: number;
  days: DaySummary[];
  collection: {
    collected_paise: number;
    payments_count: number;
    days: { date: string; collected_paise: number }[];
  } | null;
  dues: {
    due_paise: number;
    overdue_paise: number;
    students_owing: number;
  } | null;
};

export type MonthlyRollup = {
  month: string;
  came: number;
  away: number;
  attendance_rate_percent: number;
  joined: number;
  left: number;
  new_leads: number;
  converted_leads: number;
  billed_paise: number | null;
  collected_paise: number | null;
  pending_paise: number | null;
};

export type MorningSummarySettings = {
  enabled: boolean;
  preview: string;
};

// ---------------------------------------------------------------- WhatsApp

export type BotMode = "off" | "menu" | "ai";
export type AiProvider = "platform" | "anthropic" | "openai" | "openai_compatible";

export type WaTemplate = {
  id: string;
  name: string;
  language: string;
  category: "utility" | "marketing" | "authentication";
  body: string;
  param_count: number;
  approved: boolean;
  created_at: string;
};

export type InboxChannel = "whatsapp" | "instagram";

export type Conversation = {
  id: string;
  channel: InboxChannel;
  /** With the plus: "+919811100001". Nullable for unlinked Instagram DMs. */
  phone: string | null;
  external_user_id: string | null;
  external_handle: string | null;
  lead_id: string | null;
  /** The studio's own name for this number, when it is a contact. */
  contact_name: string | null;
  /** The name they use on WhatsApp. Shown only when we have no contact. */
  profile_name: string | null;
  /** Their students' names, comma-separated. */
  students: string | null;
  last_message_at: string;
  /** That moment on the studio's calendar (YYYY-MM-DD) and clock ("18:05"). */
  last_on: string;
  last_at: string;
  preview: string | null;
  unread: number;
  /** The bot handed this to staff, or didn't understand. */
  needs_staff: boolean;
  /** Staff are answering; the bot stays out. */
  bot_paused: boolean;
  /** WhatsApp only delivers a reply within 24 hours of their last message. */
  can_reply: boolean;
  failed_messages: number;
};

export type ChatMessage = {
  id: string;
  direction: "in" | "out";
  author: "contact" | "bot" | "staff" | "system";
  staff_name: string | null;
  body: string;
  status: "received" | "queued" | "sending" | "sent" | "delivered" | "read" | "failed";
  error_code: number | null;
  media_id: string | null;
  media_mime: string | null;
  media_filename: string | null;
  created_at: string;
  /** The studio's date (YYYY-MM-DD) and clock time ("18:05") for it. */
  on_date: string;
  at_time: string;
};

export type Thread = Conversation & { messages: ChatMessage[] };

export type QuickReplyCategory = "fees" | "trial" | "schedule" | "general";

export type QuickReply = {
  id: string;
  title: string;
  category: QuickReplyCategory;
  body: string;
  sort_order: number;
  created_at: string;
};

export type EntityMessages = {
  threads: Thread[];
};

export type MessagingSettings = {
  /** The studio has a WhatsApp number. */
  connected: boolean;
  display_phone: string | null;
  bot_mode: BotMode;
  /** Messages really go out. False means test mode. */
  live: boolean;
  /** Platform or studio AI credentials are configured. */
  ai_available: boolean;
  ai_provider: AiProvider;
  ai_model: string | null;
  ai_base_url: string | null;
  has_own_ai_key: boolean;
  has_studio_waba_token: boolean;
  meta_token_expired: boolean;
  ig_connected: boolean;
  ig_account_id: string | null;
  ig_username: string | null;
  meta_page_id: string | null;
  waiting: number;
};

// -------------------------------------------- Phase 6: compliance & events

export type ConsentMethod = "whatsapp_otp" | "signed_form" | "verified_guardian";
export type ConsentStatus = "not_required" | "pending" | "verified" | "withdrawn";

export type ParentalConsent = {
  id: string;
  student_id: string;
  guardian_contact_id: string | null;
  method: ConsentMethod;
  status: "pending" | "verified" | "withdrawn";
  proof_note: string | null;
  recorded_by: string;
  created_at: string;
};

export type ProgressLevel = "emerging" | "developing" | "proficient" | "performance_ready";

export const PROGRESS_LEVEL_LABEL: Record<ProgressLevel, string> = {
  emerging: "Emerging",
  developing: "Developing",
  proficient: "Proficient",
  performance_ready: "Performance ready",
};

export type StudentProgress = {
  id: string;
  student_id: string;
  batch_id: string | null;
  batch_name: string | null;
  recorded_by: string;
  recorded_by_name: string;
  skill: string;
  level: ProgressLevel;
  notes: string | null;
  recorded_on: string;
  created_at: string;
};

export type StudioEvent = {
  id: string;
  branch_id: string;
  branch_name: string;
  title: string;
  description: string | null;
  event_date: string;
  starts_at: string;
  ends_at: string;
  capacity: number | null;
  fee_paise: number;
  active: boolean;
  registered_count: number;
  created_at: string;
};

export type EventRegistration = {
  id: string;
  event_id: string;
  student_id: string;
  student_name: string;
  status: "registered" | "attended" | "cancelled";
  created_at: string;
};

export type EventDetail = StudioEvent & {
  registrations: EventRegistration[] | null;
};

// ----------------------------------------- Phase 7: onboarding, leads, SaaS

export type PlanTier = {
  code: string;
  name: string;
  price_paise: number;
  max_branches: number | null;
  max_students: number | null;
  description: string;
};

export type Subscription = {
  id: string;
  plan_code: string;
  status: "trialing" | "active" | "past_due" | "cancelled";
  price_paise: number;
  current_period_start: string;
  current_period_end: string;
  cancel_at_period_end: boolean;
  gateway_subscription_id: string | null;
  gateway_checkout_url: string | null;
};

export type BillingInvoice = {
  id: string;
  invoice_no: string;
  plan_code: string;
  amount_paise: number;
  gst_paise: number;
  total_paise: number;
  status: "open" | "paid" | "void";
  gateway_payment_id: string | null;
  test_mode: boolean;
  paid_at: string | null;
  created_at: string;
};

export type BillingSummary = {
  subscription: Subscription;
  plans: PlanTier[];
  invoices: BillingInvoice[];
  gstin: string | null;
  gst_rate_bps: number;
  live_mode: boolean;
};

export type BillingInvoiceDetail = {
  invoice: BillingInvoice;
  studio_name: string;
  gstin: string | null;
  gst_rate_bps: number;
};

export type LeadSource = "form" | "instagram" | "meta_lead_ad" | "whatsapp" | "walk_in" | "call" | "email";
export type LeadStatus =
  | "new"
  | "qualified"
  | "trial_booked"
  | "trial_attended"
  | "follow_up"
  | "converted"
  | "lost";

export const LEAD_SOURCE_LABEL: Record<LeadSource, string> = {
  form: "Web form",
  instagram: "Instagram",
  meta_lead_ad: "Meta Lead Ad",
  whatsapp: "WhatsApp",
  walk_in: "Walk-in",
  call: "Call",
  email: "Email",
};

export const LEAD_STATUS_LABEL: Record<LeadStatus, string> = {
  new: "New Enquiry",
  qualified: "Qualified",
  trial_booked: "TRIAL BOOKED",
  trial_attended: "Trial Attended",
  follow_up: "Follow Up",
  converted: "Admission Confirmed",
  lost: "LOST",
};

export type StudioLead = {
  id: string;
  org_id: string;
  branch_id: string | null;
  name: string;
  opportunity_name: string | null;
  phone: string | null;
  email: string | null;
  expected_revenue_paise: number | null;
  priority: number;
  society: string | null;
  source: LeadSource;
  source_tag: string | null;
  interested_style: string | null;
  notes: string | null;
  external_lead_id: string | null;
  ig_user_id: string | null;
  do_not_call: boolean;
  status: LeadStatus;
  trial_session_id: string | null;
  trial_outcome: string | null;
  trial_session_date: string | null;
  trial_starts_at: string | null;
  trial_class_name: string | null;
  converted_student_id: string | null;
  converted_at: string | null;
  created_at: string;
  updated_at: string;
};

export type LeadStageMetric = {
  status: LeadStatus;
  label: string;
  count: number;
  expected_revenue_paise: number | null;
};

export type LeadSourceMetric = {
  source: LeadSource;
  count: number;
  converted_count: number;
  expected_revenue_paise: number | null;
};

export type LeadAnalytics = {
  from: string;
  to: string;
  total_leads: number;
  open_leads: number;
  converted_leads: number;
  lost_leads: number;
  conversion_rate_percent: number;
  total_open_pipeline_paise: number | null;
  won_revenue_paise: number | null;
  stages: LeadStageMetric[];
  sources: LeadSourceMetric[];
};

export type LeadImportPreviewRow = {
  row: number;
  name: string;
  phone: string | null;
  email: string | null;
  source: LeadSource;
  status: LeadStatus;
  outcome: ImportOutcome;
  notes: string[];
};

export type LeadImportPreview = {
  sheet_name: string | null;
  columns: { title: string; used_as: string }[];
  ignored_columns: string[];
  total: number;
  ready: number;
  already_here: number;
  repeated: number;
  cannot_import: number;
  rows: LeadImportPreviewRow[];
};

export type LeadImportResult = { added: number; skipped: number };

export type ApiKey = {
  id: string;
  name: string;
  key_prefix: string;
  scopes: string[];
  last_used_at: string | null;
  revoked_at: string | null;
  created_at: string;
};

export type IssuedApiKey = ApiKey & {
  plaintext_token: string;
};

export type StudioWebhook = {
  id: string;
  url: string;
  events: string[];
  active: boolean;
  failed_deliveries: number;
  created_at: string;
};

export type FailedWebhookDelivery = {
  id: string;
  webhook_id: string;
  webhook_url: string;
  event_type: string;
  attempts: number;
  last_status_code: number | null;
  created_at: string;
};

export type TelephonyProvider = "test_mode" | "twilio" | "exotel" | "ozonetel";

export type TelephonySettings = {
  provider: TelephonyProvider;
  account_sid: string | null;
  api_base: string | null;
  caller_id: string | null;
  calling_hours_start: number;
  calling_hours_end: number;
  has_auth_token: boolean;
  has_webhook_secret: boolean;
};

export type CallLog = {
  id: string;
  direction: string;
  channel: string;
  provider: string;
  provider_call_sid: string | null;
  from_phone: string | null;
  to_phone: string | null;
  agent_phone: string | null;
  staff_id: string | null;
  lead_id: string | null;
  student_id: string | null;
  contact_id: string | null;
  campaign_item_id: string | null;
  caller_name: string | null;
  status: string;
  duration_secs: number | null;
  disposition: string | null;
  notes: string | null;
  started_at: string;
  ended_at: string | null;
};

export type RingingPopup = CallLog & {
  lead_name: string | null;
  lead_status: string | null;
  interested_style: string | null;
  student_name: string | null;
};

export type CampaignFilter = {
  statuses?: LeadStatus[];
  branch_id?: string | null;
  source?: LeadSource | null;
  q?: string | null;
  limit?: number;
};

export type CampaignPreviewTarget = {
  lead_id: string;
  name: string;
  phone: string;
  status: string;
};

export type CampaignPreview = {
  matched_count: number;
  sample: CampaignPreviewTarget[];
};

export type CallCampaign = {
  id: string;
  name: string;
  status: string;
  total_items: number;
  completed_items: number;
  answered_items: number;
  failed_items: number;
  calls_per_minute: number;
  agent_phone: string | null;
  started_at: string | null;
  completed_at: string | null;
  created_at: string;
};

export type CampaignAction = "start" | "pause" | "resume" | "cancel";
