//! Fees: what students owe, what they paid, receipts and the dues list.
//!
//! Three tables (see migration 0007):
//! - a *charge* is money owed: a month's fee for a class, a pack that was
//!   sold, or anything else the front desk adds (costume, registration);
//! - a *payment* is money received, with a receipt number;
//! - an *allocation* says how much of a payment went to which charge.
//!
//! Money is always whole paise in an `i64`. Amounts are never edited: a
//! mistake is *voided* with a reason (owners and managers only) and entered
//! again. The front desk takes money; it can't make money disappear.
//!
//! Payments settle the oldest dues first, automatically (`settle`). Money
//! left over stays on the payment as an advance and is used by the next
//! charge.
//!
//! Monthly fees are created on demand, like class sessions: the first time
//! anyone opens fees in a month, `ensure_current_month` creates one charge
//! per student per class on a monthly plan. Nothing is created until the
//! studio switches monthly fees on (`organizations.fees_from`).

use std::time::Duration as StdDuration;

use hmac::{KeyInit, Mac};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::Sha256;
use time::{Date, Duration, Month, OffsetDateTime};
use uuid::Uuid;

use crate::access::{Actor, Capability};
use crate::audit::{self, NewAuditEntry};
use crate::db::TenantTx;
use crate::staff::StaffRole;
use crate::{crypto, messaging, phone, validate, Error, Result};

/// The most one charge or payment can be: ₹10,00,000.
pub const MAX_AMOUNT_PAISE: i64 = 100_000_000;
/// A payment can be dated this many days back (money found in the drawer).
pub const PAYMENT_DAYS_BACK: i64 = 60;
/// Default Razorpay REST API origin.
pub const DEFAULT_RAZORPAY_BASE: &str = "https://api.razorpay.com/v1";
/// Without "view financials", the payments list goes back this far: enough
/// to tally the cash at the end of the day and reprint a receipt.
pub const FRONT_DESK_DAYS_BACK: i64 = 7;
/// The longest stretch the payments list covers in one request.
const MAX_RANGE_DAYS: i64 = 366;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[sqlx(type_name = "charge_kind", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum ChargeKind {
    Monthly,
    Pack,
    DropIn,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, sqlx::Type)]
#[sqlx(type_name = "payment_method", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum PaymentMethod {
    Cash,
    Upi,
    Card,
    BankTransfer,
    Cheque,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[sqlx(type_name = "adjustment_kind", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum AdjustmentKind {
    Discount,
    Waiver,
}

#[derive(Debug, Clone, Deserialize)]
pub struct WaiveCharge {
    pub kind: AdjustmentKind,
    pub amount_paise: i64,
    pub reason: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BackfillRequest {
    pub from_month: Date,
    #[serde(default)]
    pub to_month: Option<Date>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BackfillResult {
    pub created: u64,
    pub months: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct SendReceiptResult {
    pub conversation_id: Uuid,
    pub via_template: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct RazorpaySettings {
    pub configured: bool,
    pub key_id: Option<String>,
    pub has_key_secret: bool,
    pub has_webhook_secret: bool,
}

#[derive(Clone, Deserialize)]
pub struct RazorpaySettingsEdit {
    #[serde(default)]
    pub key_id: Option<String>,
    #[serde(default)]
    pub key_secret: Option<String>,
    #[serde(default)]
    pub webhook_secret: Option<String>,
    #[serde(default)]
    pub clear: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewPaymentLink {
    #[serde(default)]
    pub amount_paise: Option<i64>,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct PaymentLink {
    pub id: Uuid,
    pub student_id: Uuid,
    pub amount_paise: i64,
    pub description: String,
    pub provider_link_id: String,
    pub short_url: String,
    pub status: String,
    pub payment_id: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReminderSettings {
    pub enabled: bool,
    pub upcoming_days: i16,
    pub overdue_days: i16,
    pub escalate_days: i16,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct ReminderFallback {
    pub id: Uuid,
    pub student_id: Uuid,
    pub student_name: String,
    pub charge_id: Uuid,
    pub description: String,
    pub stage: i16,
    pub channel: String,
    pub amount_paise: i64,
    pub due_on: Date,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReminderOverview {
    pub settings: ReminderSettings,
    pub fallbacks: Vec<ReminderFallback>,
}

#[derive(Debug, Clone, Default)]
pub struct ReminderCounts {
    pub sent_whatsapp: u32,
    pub sent_template: u32,
    pub escalated: u32,
    pub fallback_recorded: u32,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Charge {
    pub id: Uuid,
    pub kind: ChargeKind,
    pub description: String,
    pub amount_paise: i64,
    /// Total discounts and part waivers on this charge.
    pub waived_paise: i64,
    /// How much of it payments have covered so far.
    pub paid_paise: i64,
    pub due_on: Date,
    /// Monthly fees: the first day of the month it's for.
    pub period_start: Option<Date>,
    /// Past its due date with something still to pay.
    pub overdue: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub voided_at: Option<OffsetDateTime>,
    pub void_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Payment {
    pub id: Uuid,
    pub student_id: Uuid,
    pub student_name: String,
    pub receipt_no: i64,
    pub amount_paise: i64,
    /// Not yet used by any charge: an advance.
    pub unallocated_paise: i64,
    pub method: PaymentMethod,
    pub reference: Option<String>,
    pub note: Option<String>,
    pub received_on: Date,
    pub received_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub voided_at: Option<OffsetDateTime>,
    pub void_reason: Option<String>,
}

/// Everything about one student's money.
#[derive(Debug, Clone, Serialize)]
pub struct StudentFees {
    /// Still to pay, across all charges.
    pub due_paise: i64,
    /// The part of that which is past its due date.
    pub overdue_paise: i64,
    /// Paid ahead and not used yet.
    pub advance_paise: i64,
    /// Newest first, up to 60.
    pub charges: Vec<Charge>,
    /// Newest first, up to 60.
    pub payments: Vec<Payment>,
    /// Latest Razorpay payment links for this student.
    pub payment_links: Vec<PaymentLink>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewCharge {
    pub description: String,
    pub amount_paise: i64,
    /// Defaults to today.
    #[serde(default)]
    pub due_on: Option<Date>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewPayment {
    pub amount_paise: i64,
    pub method: PaymentMethod,
    #[serde(default)]
    pub reference: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
    /// The day the money came in. Defaults to today.
    #[serde(default)]
    pub received_on: Option<Date>,
}

/// "They paid on the spot", when selling a pack.
#[derive(Debug, Clone, Deserialize)]
pub struct PaidNow {
    pub method: PaymentMethod,
    #[serde(default)]
    pub reference: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Void {
    /// Why, for the record. Required.
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct ReceiptLine {
    pub description: String,
    pub amount_paise: i64,
}

/// What a printed receipt shows.
#[derive(Debug, Clone, Serialize)]
pub struct Receipt {
    pub payment: Payment,
    pub studio_name: String,
    /// What the money went to. Empty when all of it is an advance.
    pub lines: Vec<ReceiptLine>,
    /// What the student still owes after this.
    pub still_due_paise: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DuesQuery {
    #[serde(default)]
    pub branch_id: Option<Uuid>,
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub overdue_only: Option<bool>,
    #[serde(default)]
    pub limit: Option<i64>,
    #[serde(default)]
    pub offset: Option<i64>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct DueRow {
    pub student_id: Uuid,
    pub student_name: String,
    pub branch_name: Option<String>,
    pub due_paise: i64,
    pub overdue_paise: i64,
    /// The due date of the oldest unpaid charge.
    pub oldest_due_on: Date,
}

#[derive(Debug, Clone, Serialize)]
pub struct Dues {
    pub items: Vec<DueRow>,
    pub total: i64,
    pub limit: i64,
    pub offset: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct FeesSummary {
    /// Monthly fees are created from this month on. `None`: switched off.
    pub fees_from: Option<Date>,
    pub fee_due_day: i16,
    pub due_paise: i64,
    pub overdue_paise: i64,
    pub students_owing: i64,
    /// Only for roles that may see financial reports.
    pub collected_this_month_paise: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FeeSettings {
    /// First day of the first month to charge, or `None` to stop.
    pub fees_from: Option<Date>,
    pub fee_due_day: i16,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PaymentsQuery {
    /// Defaults to today.
    #[serde(default)]
    pub from: Option<Date>,
    /// Defaults to `from`.
    #[serde(default)]
    pub to: Option<Date>,
    #[serde(default)]
    pub limit: Option<i64>,
    #[serde(default)]
    pub offset: Option<i64>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct MethodTotal {
    pub method: PaymentMethod,
    pub amount_paise: i64,
    pub payments: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Payments {
    pub from: Date,
    pub to: Date,
    pub items: Vec<Payment>,
    pub total: i64,
    pub limit: i64,
    pub offset: i64,
    /// Money actually kept (voided payments left out), by how it came in.
    pub by_method: Vec<MethodTotal>,
    pub collected_paise: i64,
}

// ---------------------------------------------------------------- helpers

/// One student's fees change one at a time. The allocation trigger takes
/// the same lock, so the database agrees with us about who goes first.
async fn lock_student(tx: &mut TenantTx, student_id: Uuid) -> Result<()> {
    tx.lock_studio(&format!("fees:{student_id}")).await
}

fn amount(paise: i64, what: &str) -> Result<i64> {
    if !(1..=MAX_AMOUNT_PAISE).contains(&paise) {
        return Err(Error::Invalid(format!(
            "{what} must be between ₹1 and {}.",
            validate::rupees(MAX_AMOUNT_PAISE)
        )));
    }
    Ok(paise)
}

fn first_of_month(date: Date) -> Date {
    date.replace_day(1).expect("every month has a first day")
}

fn month_label(date: Date) -> String {
    let name = match date.month() {
        Month::January => "January",
        Month::February => "February",
        Month::March => "March",
        Month::April => "April",
        Month::May => "May",
        Month::June => "June",
        Month::July => "July",
        Month::August => "August",
        Month::September => "September",
        Month::October => "October",
        Month::November => "November",
        Month::December => "December",
    };
    format!("{name} {}", date.year())
}

async fn student_name(tx: &mut TenantTx, student_id: Uuid) -> Result<String> {
    let name: Option<String> = sqlx::query_scalar("SELECT name FROM students WHERE id = $1")
        .bind(student_id)
        .fetch_optional(tx.conn())
        .await?;
    name.ok_or(Error::NotFound)
}

const CHARGE_SELECT: &str = "
    SELECT c.id, c.kind, c.description, c.amount_paise,
           coalesce(w.waived, 0)::bigint AS waived_paise,
           coalesce(a.paid, 0)::bigint AS paid_paise,
           c.due_on, c.period_start,
           (c.voided_at IS NULL AND c.due_on < $1
            AND c.amount_paise - coalesce(w.waived, 0) > coalesce(a.paid, 0)) AS overdue,
           c.created_at, c.voided_at, c.void_reason
      FROM charges c
      LEFT JOIN LATERAL (
        SELECT sum(ca.amount_paise) AS waived FROM charge_adjustments ca
         WHERE ca.org_id = c.org_id AND ca.charge_id = c.id
      ) w ON true
      LEFT JOIN LATERAL (
        SELECT sum(pa.amount_paise) AS paid FROM payment_allocations pa
         WHERE pa.org_id = c.org_id AND pa.charge_id = c.id
      ) a ON true";

const PAYMENT_SELECT: &str = "
    SELECT p.id, p.student_id, su.name AS student_name, p.receipt_no, p.amount_paise,
           (CASE WHEN p.voided_at IS NULL
                 THEN p.amount_paise - coalesce(a.used, 0) ELSE 0 END)::bigint AS unallocated_paise,
           p.method, p.reference, p.note, p.received_on, st.name AS received_by_name,
           p.created_at, p.voided_at, p.void_reason
      FROM payments p
      JOIN students su ON su.org_id = p.org_id AND su.id = p.student_id
      JOIN staff st ON st.org_id = p.org_id AND st.id = p.received_by
      LEFT JOIN LATERAL (
        SELECT sum(pa.amount_paise) AS used FROM payment_allocations pa
         WHERE pa.org_id = p.org_id AND pa.payment_id = p.id
      ) a ON true";

/// Use money that isn't allocated yet on charges that aren't paid yet,
/// oldest first on both sides. Safe to call any number of times. The
/// caller holds the student's lock.
async fn settle(tx: &mut TenantTx, student_id: Uuid) -> Result<()> {
    let mut money: Vec<(Uuid, i64)> = sqlx::query_as(
        "SELECT p.id, (p.amount_paise - coalesce((
                    SELECT sum(a.amount_paise) FROM payment_allocations a
                     WHERE a.org_id = p.org_id AND a.payment_id = p.id), 0))::bigint
           FROM payments p
          WHERE p.student_id = $1 AND p.voided_at IS NULL
          ORDER BY p.received_on, p.receipt_no",
    )
    .bind(student_id)
    .fetch_all(tx.conn())
    .await?;
    money.retain(|(_, left)| *left > 0);
    if money.is_empty() {
        return Ok(());
    }
    let open: Vec<(Uuid, i64)> = sqlx::query_as(
        "SELECT c.id, (c.amount_paise
                    - coalesce((
                      SELECT sum(ca.amount_paise) FROM charge_adjustments ca
                       WHERE ca.org_id = c.org_id AND ca.charge_id = c.id), 0)
                    - coalesce((
                      SELECT sum(a.amount_paise) FROM payment_allocations a
                       WHERE a.org_id = c.org_id AND a.charge_id = c.id), 0))::bigint
           FROM charges c
          WHERE c.student_id = $1 AND c.voided_at IS NULL
          ORDER BY c.due_on, c.created_at, c.id",
    )
    .bind(student_id)
    .fetch_all(tx.conn())
    .await?;

    let mut m = 0;
    for (charge_id, mut owed) in open {
        while owed > 0 && m < money.len() {
            let take = owed.min(money[m].1);
            sqlx::query(
                "INSERT INTO payment_allocations (org_id, student_id, payment_id, charge_id, amount_paise)
                 VALUES ($1, $2, $3, $4, $5)",
            )
            .bind(tx.org_id())
            .bind(student_id)
            .bind(money[m].0)
            .bind(charge_id)
            .bind(take)
            .execute(tx.conn())
            .await?;
            owed -= take;
            money[m].1 -= take;
            if money[m].1 == 0 {
                m += 1;
            }
        }
        if m == money.len() {
            break;
        }
    }
    Ok(())
}

/// (due, overdue, advance) for one student.
async fn balance(tx: &mut TenantTx, student_id: Uuid, today: Date) -> Result<(i64, i64, i64)> {
    let (due, overdue): (i64, i64) = sqlx::query_as(
        "SELECT coalesce(sum(o.open), 0)::bigint,
                coalesce(sum(o.open) FILTER (WHERE o.due_on < $2), 0)::bigint
           FROM (
             SELECT c.due_on,
                    c.amount_paise
                    - coalesce((
                      SELECT sum(ca.amount_paise) FROM charge_adjustments ca
                       WHERE ca.org_id = c.org_id AND ca.charge_id = c.id), 0)
                    - coalesce((
                      SELECT sum(a.amount_paise) FROM payment_allocations a
                       WHERE a.org_id = c.org_id AND a.charge_id = c.id), 0) AS open
               FROM charges c
              WHERE c.student_id = $1 AND c.voided_at IS NULL
           ) o",
    )
    .bind(student_id)
    .bind(today)
    .fetch_one(tx.conn())
    .await?;
    let advance: i64 = sqlx::query_scalar(
        "SELECT coalesce(sum(p.amount_paise - coalesce((
                    SELECT sum(a.amount_paise) FROM payment_allocations a
                     WHERE a.org_id = p.org_id AND a.payment_id = p.id), 0)), 0)::bigint
           FROM payments p
          WHERE p.student_id = $1 AND p.voided_at IS NULL",
    )
    .bind(student_id)
    .fetch_one(tx.conn())
    .await?;
    Ok((due, overdue, advance))
}

// ----------------------------------------------------------- monthly fees

/// Create this month's fee for every student in a class on a monthly plan,
/// if the studio has switched monthly fees on. Safe to call any number of
/// times: one fee per class membership per month, ever (a waived fee
/// doesn't come back). Returns how many were created.
///
/// Call this before taking any student's fee lock: it locks the students
/// it charges, in id order, and a caller already holding one could
/// deadlock with it.
pub async fn ensure_current_month(tx: &mut TenantTx) -> Result<u64> {
    let (fees_from, due_day): (Option<Date>, i16) =
        sqlx::query_as("SELECT fees_from, fee_due_day FROM organizations WHERE id = $1")
            .bind(tx.org_id())
            .fetch_one(tx.conn())
            .await?;
    let today = tx.studio_today().await?;
    let month = first_of_month(today);
    let Some(from) = fees_from else {
        return Ok(0);
    };
    if month < from {
        return Ok(0);
    }
    // Two page loads at once: the second waits here, then finds nothing
    // left to create.
    tx.lock_studio("fees-month").await?;
    let due_on = month + Duration::days(i64::from(due_day) - 1);
    let mut charged: Vec<Uuid> = sqlx::query_scalar(
        "INSERT INTO charges (org_id, student_id, kind, description, amount_paise, due_on,
                              enrollment_id, period_start)
         SELECT e.org_id, e.student_id, 'monthly', left(b.name || ', ' || $2::text, 120),
                p.price_paise, greatest($3::date, e.starts_on), e.id, $1::date
           FROM enrollments e
           JOIN plans p ON p.org_id = e.org_id AND p.id = e.plan_id
           JOIN batches b ON b.org_id = e.org_id AND b.id = e.batch_id
           JOIN students s ON s.org_id = e.org_id AND s.id = e.student_id
          WHERE p.kind = 'monthly' AND p.price_paise > 0
            AND s.status = 'active'
            AND e.starts_on <= $4
            AND (e.ended_on IS NULL OR e.ended_on > $1::date)
         ON CONFLICT (org_id, enrollment_id, period_start) WHERE enrollment_id IS NOT NULL
         DO NOTHING
         RETURNING student_id",
    )
    .bind(month)
    .bind(month_label(month))
    .bind(due_on)
    .bind(today)
    .fetch_all(tx.conn())
    .await?;
    let created = charged.len() as u64;
    if created == 0 {
        return Ok(0);
    }
    // Money paid ahead settles the new fee straight away.
    charged.sort_unstable();
    charged.dedup();
    for student_id in charged {
        lock_student(tx, student_id).await?;
        settle(tx, student_id).await?;
    }
    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: None,
            action: "fees.month_created".into(),
            entity: "organization".into(),
            entity_id: Some(tx.org_id()),
            detail: json!({ "month": month.to_string(), "charges": created }),
        },
    )
    .await?;
    Ok(created)
}

/// Switch monthly fees on from a month (or off), and set the due day.
pub async fn set_settings(
    tx: &mut TenantTx,
    actor: Actor,
    settings: FeeSettings,
) -> Result<FeesSummary> {
    actor.require(Capability::ManageClasses)?;
    if !(1..=28).contains(&settings.fee_due_day) {
        return Err(Error::Invalid(
            "The due day must be between 1 and 28, so every month has it.".into(),
        ));
    }
    let today = tx.studio_today().await?;
    let this_month = first_of_month(today);
    if let Some(from) = settings.fees_from {
        if from.day() != 1 {
            return Err(Error::Invalid(
                "Fees start from the first day of a month.".into(),
            ));
        }
        // Earlier months aren't created after the fact: add those by hand.
        let current: Option<Date> =
            sqlx::query_scalar("SELECT fees_from FROM organizations WHERE id = $1")
                .bind(tx.org_id())
                .fetch_one(tx.conn())
                .await?;
        if from < this_month && current != Some(from) {
            return Err(Error::Invalid(
                "Fees can start from this month or a later one.".into(),
            ));
        }
        if from > this_month + Duration::days(366) {
            return Err(Error::Invalid(
                "That's more than a year away. Pick a nearer month.".into(),
            ));
        }
    }
    sqlx::query("UPDATE organizations SET fees_from = $2, fee_due_day = $3 WHERE id = $1")
        .bind(tx.org_id())
        .bind(settings.fees_from)
        .bind(settings.fee_due_day)
        .execute(tx.conn())
        .await?;
    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "fees.settings_changed".into(),
            entity: "organization".into(),
            entity_id: Some(tx.org_id()),
            detail: json!({
                "fees_from": settings.fees_from.map(|d| d.to_string()),
                "fee_due_day": settings.fee_due_day,
            }),
        },
    )
    .await?;
    summary(tx, actor).await
}

// ---------------------------------------------------------------- charges

/// Add a charge by hand: registration, a costume, an old balance.
pub async fn add_charge(
    tx: &mut TenantTx,
    actor: Actor,
    student_id: Uuid,
    new: NewCharge,
) -> Result<StudentFees> {
    actor.require(Capability::ManageFees)?;
    student_name(tx, student_id).await?;
    let description = validate::required(&new.description, 120, "What it's for")?;
    let amount_paise = amount(new.amount_paise, "The amount")?;
    let today = tx.studio_today().await?;
    let due_on = new.due_on.unwrap_or(today);
    if due_on < today - Duration::days(366) || due_on > today + Duration::days(366) {
        return Err(Error::Invalid(
            "The due date must be within a year of today.".into(),
        ));
    }
    lock_student(tx, student_id).await?;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO charges (org_id, student_id, kind, description, amount_paise, due_on, created_by)
         VALUES ($1, $2, 'other', $3, $4, $5, $6)
         RETURNING id",
    )
    .bind(tx.org_id())
    .bind(student_id)
    .bind(&description)
    .bind(amount_paise)
    .bind(due_on)
    .bind(actor.staff_id)
    .fetch_one(tx.conn())
    .await?;
    settle(tx, student_id).await?;
    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "fees.charge_added".into(),
            entity: "student".into(),
            entity_id: Some(student_id),
            detail: json!({ "charge_id": id, "amount_paise": amount_paise, "kind": "other" }),
        },
    )
    .await?;
    student_fees(tx, student_id).await
}

/// A pack or drop-in that was just sold.
pub(crate) struct Sale {
    pub lot_id: Uuid,
    pub kind: ChargeKind,
    pub description: String,
    pub amount_paise: i64,
    /// Set when they paid on the spot.
    pub paid: Option<PaidNow>,
}

/// The charge for a sale, and its payment when they paid on the spot.
/// Called by `credits::sell`, which has already checked the role.
pub(crate) async fn charge_for_sale(
    tx: &mut TenantTx,
    actor: Actor,
    student_id: Uuid,
    sale: Sale,
) -> Result<()> {
    let Sale {
        lot_id,
        kind,
        description,
        amount_paise,
        paid,
    } = sale;
    if amount_paise <= 0 {
        return Ok(()); // a free pack: nothing to collect
    }
    lock_student(tx, student_id).await?;
    let today = tx.studio_today().await?;
    let description: String = description.chars().take(120).collect();
    let charge_id: Uuid = sqlx::query_scalar(
        "INSERT INTO charges (org_id, student_id, kind, description, amount_paise, due_on,
                              credit_lot_id, created_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
         RETURNING id",
    )
    .bind(tx.org_id())
    .bind(student_id)
    .bind(kind)
    .bind(&description)
    .bind(amount_paise)
    .bind(today)
    .bind(lot_id)
    .bind(actor.staff_id)
    .fetch_one(tx.conn())
    .await?;
    match paid {
        Some(now) => {
            take_payment(
                tx,
                actor,
                student_id,
                NewPayment {
                    amount_paise,
                    method: now.method,
                    reference: now.reference,
                    note: None,
                    received_on: None,
                },
                Some(charge_id),
            )
            .await?;
        }
        None => settle(tx, student_id).await?,
    }
    Ok(())
}

/// Cancel a charge (a waiver, or one entered by mistake). The money that
/// had paid it is freed for the student's other dues, or kept as advance.
pub async fn void_charge(
    tx: &mut TenantTx,
    actor: Actor,
    charge_id: Uuid,
    void: Void,
) -> Result<StudentFees> {
    actor.require(Capability::AdjustFees)?;
    let reason = validate::required(&void.reason, 200, "The reason")?;
    let found: Option<(Uuid, i64, bool)> = sqlx::query_as(
        "SELECT student_id, amount_paise, voided_at IS NOT NULL FROM charges WHERE id = $1",
    )
    .bind(charge_id)
    .fetch_optional(tx.conn())
    .await?;
    let Some((student_id, amount_paise, _)) = found else {
        return Err(Error::NotFound);
    };
    lock_student(tx, student_id).await?;
    // Read again under the lock: someone else may have just cancelled it.
    let already: bool =
        sqlx::query_scalar("SELECT voided_at IS NOT NULL FROM charges WHERE id = $1")
            .bind(charge_id)
            .fetch_one(tx.conn())
            .await?;
    if already {
        return Err(Error::Conflict("That charge was already cancelled.".into()));
    }
    sqlx::query(
        "UPDATE charges SET voided_at = now(), voided_by = $2, void_reason = $3 WHERE id = $1",
    )
    .bind(charge_id)
    .bind(actor.staff_id)
    .bind(&reason)
    .execute(tx.conn())
    .await?;
    settle(tx, student_id).await?;
    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "fees.charge_voided".into(),
            entity: "student".into(),
            entity_id: Some(student_id),
            detail: json!({ "charge_id": charge_id, "amount_paise": amount_paise, "reason": reason }),
        },
    )
    .await?;
    student_fees(tx, student_id).await
}

// --------------------------------------------------------------- payments

/// Insert a payment and settle. The caller has checked the role and holds
/// (or is about to share) the student's lock.
///
/// `towards` is a charge this money was handed over for (a pack bought and
/// paid on the spot). It's paid first, so the receipt says what the
/// customer thinks they paid for; anything left follows the usual
/// oldest-first rule.
async fn take_payment(
    tx: &mut TenantTx,
    actor: Actor,
    student_id: Uuid,
    new: NewPayment,
    towards: Option<Uuid>,
) -> Result<Uuid> {
    let amount_paise = amount(new.amount_paise, "The amount")?;
    let reference = validate::optional(new.reference, 80, "The reference")?;
    let note = validate::optional(new.note, 200, "The note")?;
    let today = tx.studio_today().await?;
    let received_on = new.received_on.unwrap_or(today);
    if received_on > today {
        return Err(Error::Invalid(
            "The payment date can't be in the future.".into(),
        ));
    }
    if received_on < today - Duration::days(PAYMENT_DAYS_BACK) {
        return Err(Error::Invalid(format!(
            "The payment date can be up to {PAYMENT_DAYS_BACK} days back."
        )));
    }
    lock_student(tx, student_id).await?;
    // The next receipt number. The row lock on the counter makes two
    // payments at once take turns; a rollback gives the number back.
    let receipt_no: i64 = sqlx::query_scalar(
        "INSERT INTO receipt_counters (org_id, last_no) VALUES ($1, 1)
         ON CONFLICT (org_id) DO UPDATE SET last_no = receipt_counters.last_no + 1
         RETURNING last_no",
    )
    .bind(tx.org_id())
    .fetch_one(tx.conn())
    .await?;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO payments (org_id, student_id, receipt_no, amount_paise, method, reference,
                               note, received_on, received_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
         RETURNING id",
    )
    .bind(tx.org_id())
    .bind(student_id)
    .bind(receipt_no)
    .bind(amount_paise)
    .bind(new.method)
    .bind(&reference)
    .bind(&note)
    .bind(received_on)
    .bind(actor.staff_id)
    .fetch_one(tx.conn())
    .await?;
    if let Some(charge_id) = towards {
        let open: i64 = sqlx::query_scalar(
            "SELECT (c.amount_paise
                        - coalesce((
                          SELECT sum(ca.amount_paise) FROM charge_adjustments ca
                           WHERE ca.org_id = c.org_id AND ca.charge_id = c.id), 0)
                        - coalesce((
                          SELECT sum(a.amount_paise) FROM payment_allocations a
                           WHERE a.org_id = c.org_id AND a.charge_id = c.id), 0))::bigint
               FROM charges c
              WHERE c.id = $1 AND c.student_id = $2 AND c.voided_at IS NULL",
        )
        .bind(charge_id)
        .bind(student_id)
        .fetch_optional(tx.conn())
        .await?
        .unwrap_or(0);
        let take = open.min(amount_paise);
        if take > 0 {
            sqlx::query(
                "INSERT INTO payment_allocations (org_id, student_id, payment_id, charge_id, amount_paise)
                 VALUES ($1, $2, $3, $4, $5)",
            )
            .bind(tx.org_id())
            .bind(student_id)
            .bind(id)
            .bind(charge_id)
            .bind(take)
            .execute(tx.conn())
            .await?;
        }
    }
    settle(tx, student_id).await?;
    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "fees.payment_recorded".into(),
            entity: "student".into(),
            entity_id: Some(student_id),
            // No reference number here: the audit log isn't a place to
            // collect UPI ids.
            detail: json!({
                "payment_id": id,
                "receipt_no": receipt_no,
                "amount_paise": amount_paise,
                "method": new.method,
                "backdated": received_on < today,
            }),
        },
    )
    .await?;
    Ok(id)
}

/// Record money received. Settles the oldest dues first; anything left
/// over is kept as an advance.
pub async fn record_payment(
    tx: &mut TenantTx,
    actor: Actor,
    student_id: Uuid,
    new: NewPayment,
) -> Result<Receipt> {
    actor.require(Capability::ManageFees)?;
    student_name(tx, student_id).await?;
    let id = take_payment(tx, actor, student_id, new, None).await?;
    receipt(tx, actor, id).await
}

/// Cancel a recorded payment (entered by mistake, a bounced cheque, a
/// refund). Its receipt number is kept and never reused.
pub async fn void_payment(
    tx: &mut TenantTx,
    actor: Actor,
    payment_id: Uuid,
    void: Void,
) -> Result<StudentFees> {
    actor.require(Capability::AdjustFees)?;
    let reason = validate::required(&void.reason, 200, "The reason")?;
    let found: Option<(Uuid, i64, i64)> =
        sqlx::query_as("SELECT student_id, amount_paise, receipt_no FROM payments WHERE id = $1")
            .bind(payment_id)
            .fetch_optional(tx.conn())
            .await?;
    let Some((student_id, amount_paise, receipt_no)) = found else {
        return Err(Error::NotFound);
    };
    lock_student(tx, student_id).await?;
    let already: bool =
        sqlx::query_scalar("SELECT voided_at IS NOT NULL FROM payments WHERE id = $1")
            .bind(payment_id)
            .fetch_one(tx.conn())
            .await?;
    if already {
        return Err(Error::Conflict(
            "That payment was already cancelled.".into(),
        ));
    }
    sqlx::query(
        "UPDATE payments SET voided_at = now(), voided_by = $2, void_reason = $3 WHERE id = $1",
    )
    .bind(payment_id)
    .bind(actor.staff_id)
    .bind(&reason)
    .execute(tx.conn())
    .await?;
    // Other money the student paid ahead may now cover what this one did.
    settle(tx, student_id).await?;
    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "fees.payment_voided".into(),
            entity: "student".into(),
            entity_id: Some(student_id),
            detail: json!({
                "payment_id": payment_id,
                "receipt_no": receipt_no,
                "amount_paise": amount_paise,
                "reason": reason,
            }),
        },
    )
    .await?;
    student_fees(tx, student_id).await
}

/// One payment as a receipt. `NotFound` when it isn't this studio's.
pub async fn receipt(tx: &mut TenantTx, actor: Actor, payment_id: Uuid) -> Result<Receipt> {
    actor.require(Capability::ManageFees)?;
    let payment = sqlx::query_as::<_, Payment>(sqlx::AssertSqlSafe(format!(
        "{PAYMENT_SELECT} WHERE p.id = $1"
    )))
    .bind(payment_id)
    .fetch_optional(tx.conn())
    .await?
    .ok_or(Error::NotFound)?;
    let lines = sqlx::query_as::<_, ReceiptLine>(
        "SELECT c.description, sum(pa.amount_paise)::bigint AS amount_paise
           FROM payment_allocations pa
           JOIN charges c ON c.org_id = pa.org_id AND c.id = pa.charge_id
          WHERE pa.payment_id = $1
          GROUP BY c.id, c.description, c.due_on
          ORDER BY c.due_on, c.description",
    )
    .bind(payment_id)
    .fetch_all(tx.conn())
    .await?;
    let studio_name: String = sqlx::query_scalar("SELECT name FROM organizations WHERE id = $1")
        .bind(tx.org_id())
        .fetch_one(tx.conn())
        .await?;
    let today = tx.studio_today().await?;
    let (still_due_paise, _, _) = balance(tx, payment.student_id, today).await?;
    Ok(Receipt {
        payment,
        studio_name,
        lines,
        still_due_paise,
    })
}

/// Payments received between two dates, newest first, with totals by
/// method for the cash tally.
pub async fn payments(tx: &mut TenantTx, actor: Actor, query: PaymentsQuery) -> Result<Payments> {
    actor.require(Capability::ManageFees)?;
    let today = tx.studio_today().await?;
    let from = query.from.unwrap_or(today);
    let to = query.to.unwrap_or(from);
    if to < from {
        return Err(Error::Invalid(
            "The end date is before the start date.".into(),
        ));
    }
    if (to - from).whole_days() > MAX_RANGE_DAYS {
        return Err(Error::Invalid("Pick a range of a year or less.".into()));
    }
    if !actor.role.can(Capability::ViewFinancials)
        && from < today - Duration::days(FRONT_DESK_DAYS_BACK)
    {
        return Err(Error::Invalid(format!(
            "You can look back {FRONT_DESK_DAYS_BACK} days. Ask a manager for older payments."
        )));
    }
    let limit = query.limit.unwrap_or(50).clamp(1, 200);
    let offset = query.offset.unwrap_or(0).max(0);
    let items = sqlx::query_as::<_, Payment>(sqlx::AssertSqlSafe(format!(
        "{PAYMENT_SELECT}
          WHERE p.received_on BETWEEN $1 AND $2
          ORDER BY p.received_on DESC, p.receipt_no DESC
          LIMIT $3 OFFSET $4"
    )))
    .bind(from)
    .bind(to)
    .bind(limit)
    .bind(offset)
    .fetch_all(tx.conn())
    .await?;
    let total: i64 =
        sqlx::query_scalar("SELECT count(*) FROM payments WHERE received_on BETWEEN $1 AND $2")
            .bind(from)
            .bind(to)
            .fetch_one(tx.conn())
            .await?;
    let by_method = sqlx::query_as::<_, MethodTotal>(
        "SELECT method, sum(amount_paise)::bigint AS amount_paise, count(*) AS payments
           FROM payments
          WHERE received_on BETWEEN $1 AND $2 AND voided_at IS NULL
          GROUP BY method
          ORDER BY sum(amount_paise) DESC",
    )
    .bind(from)
    .bind(to)
    .fetch_all(tx.conn())
    .await?;
    let collected_paise = by_method.iter().map(|m| m.amount_paise).sum();
    Ok(Payments {
        from,
        to,
        items,
        total,
        limit,
        offset,
        by_method,
        collected_paise,
    })
}

// ------------------------------------------------------------------ views

async fn student_fees(tx: &mut TenantTx, student_id: Uuid) -> Result<StudentFees> {
    let today = tx.studio_today().await?;
    let (due_paise, overdue_paise, advance_paise) = balance(tx, student_id, today).await?;
    let charges = sqlx::query_as::<_, Charge>(sqlx::AssertSqlSafe(format!(
        "{CHARGE_SELECT}
          WHERE c.student_id = $2
          ORDER BY (c.voided_at IS NOT NULL), c.due_on DESC, c.created_at DESC, c.id
          LIMIT 60"
    )))
    .bind(today)
    .bind(student_id)
    .fetch_all(tx.conn())
    .await?;
    let payments = sqlx::query_as::<_, Payment>(sqlx::AssertSqlSafe(format!(
        "{PAYMENT_SELECT}
          WHERE p.student_id = $1
          ORDER BY p.received_on DESC, p.receipt_no DESC
          LIMIT 60"
    )))
    .bind(student_id)
    .fetch_all(tx.conn())
    .await?;
    let payment_links = sqlx::query_as::<_, PaymentLink>(
        "SELECT id, student_id, amount_paise, description, provider_link_id,
                short_url, status, payment_id, created_at
           FROM payment_links
          WHERE student_id = $1
          ORDER BY created_at DESC, id DESC
          LIMIT 20",
    )
    .bind(student_id)
    .fetch_all(tx.conn())
    .await?;
    Ok(StudentFees {
        due_paise,
        overdue_paise,
        advance_paise,
        charges,
        payments,
        payment_links,
    })
}

/// One student's charges, payments and balance. `NotFound` when they
/// aren't in this studio.
pub async fn for_student(tx: &mut TenantTx, actor: Actor, student_id: Uuid) -> Result<StudentFees> {
    actor.require(Capability::ManageFees)?;
    student_name(tx, student_id).await?;
    ensure_current_month(tx).await?;
    student_fees(tx, student_id).await
}

/// Totals over every student: (due, overdue, how many students owe).
async fn totals(tx: &mut TenantTx, today: Date) -> Result<(i64, i64, i64)> {
    let row: (i64, i64, i64) = sqlx::query_as(
        "SELECT coalesce(sum(o.open), 0)::bigint,
                coalesce(sum(o.open) FILTER (WHERE o.due_on < $1), 0)::bigint,
                count(DISTINCT o.student_id)
           FROM (
             SELECT c.student_id, c.due_on,
                    c.amount_paise
                    - coalesce((
                      SELECT sum(ca.amount_paise) FROM charge_adjustments ca
                       WHERE ca.org_id = c.org_id AND ca.charge_id = c.id), 0)
                    - coalesce((
                      SELECT sum(a.amount_paise) FROM payment_allocations a
                       WHERE a.org_id = c.org_id AND a.charge_id = c.id), 0) AS open
               FROM charges c
              WHERE c.voided_at IS NULL
           ) o
          WHERE o.open > 0",
    )
    .bind(today)
    .fetch_one(tx.conn())
    .await?;
    Ok(row)
}

/// The numbers at the top of the fees page.
pub async fn summary(tx: &mut TenantTx, actor: Actor) -> Result<FeesSummary> {
    actor.require(Capability::ManageFees)?;
    ensure_current_month(tx).await?;
    let today = tx.studio_today().await?;
    let (fees_from, fee_due_day): (Option<Date>, i16) =
        sqlx::query_as("SELECT fees_from, fee_due_day FROM organizations WHERE id = $1")
            .bind(tx.org_id())
            .fetch_one(tx.conn())
            .await?;
    let (due_paise, overdue_paise, students_owing) = totals(tx, today).await?;
    let collected_this_month_paise = if actor.role.can(Capability::ViewFinancials) {
        let sum: i64 = sqlx::query_scalar(
            "SELECT coalesce(sum(amount_paise), 0)::bigint FROM payments
              WHERE voided_at IS NULL AND received_on BETWEEN $1 AND $2",
        )
        .bind(first_of_month(today))
        .bind(today)
        .fetch_one(tx.conn())
        .await?;
        Some(sum)
    } else {
        None
    };
    Ok(FeesSummary {
        fees_from,
        fee_due_day,
        due_paise,
        overdue_paise,
        students_owing,
        collected_this_month_paise,
    })
}

/// For the home page: (still to collect, how many students owe).
pub async fn home_counts(tx: &mut TenantTx) -> Result<(i64, i64)> {
    ensure_current_month(tx).await?;
    let today = tx.studio_today().await?;
    let (due, _, owing) = totals(tx, today).await?;
    Ok((due, owing))
}

/// Students who owe money, the most overdue first.
pub async fn dues(tx: &mut TenantTx, actor: Actor, query: DuesQuery) -> Result<Dues> {
    actor.require(Capability::ManageFees)?;
    ensure_current_month(tx).await?;
    let today = tx.studio_today().await?;
    let limit = query.limit.unwrap_or(50).clamp(1, 200);
    let offset = query.offset.unwrap_or(0).max(0);
    let q = query.q.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if q.is_some_and(|s| s.chars().count() > 80) {
        return Err(Error::Invalid("Search for at most 80 characters.".into()));
    }
    let name_pattern = q.map(|s| crate::students::escape_like(&s.to_lowercase()));
    let digits: Option<String> = q
        .map(|s| s.chars().filter(char::is_ascii_digit).collect::<String>())
        .filter(|d| d.len() >= 4);
    let overdue_only = query.overdue_only.unwrap_or(false);
    const FROM: &str = "
          FROM students s
          LEFT JOIN branches br ON br.org_id = s.org_id AND br.id = s.branch_id
          JOIN LATERAL (
            SELECT sum(o.open)::bigint AS due_paise,
                   coalesce(sum(o.open) FILTER (WHERE o.due_on < $1), 0)::bigint AS overdue_paise,
                   min(o.due_on) AS oldest_due_on
              FROM (
                SELECT c.due_on,
                       c.amount_paise
                       - coalesce((
                         SELECT sum(ca.amount_paise) FROM charge_adjustments ca
                          WHERE ca.org_id = c.org_id AND ca.charge_id = c.id), 0)
                       - coalesce((
                         SELECT sum(a.amount_paise) FROM payment_allocations a
                          WHERE a.org_id = c.org_id AND a.charge_id = c.id), 0) AS open
                  FROM charges c
                 WHERE c.org_id = s.org_id AND c.student_id = s.id AND c.voided_at IS NULL
              ) o
             WHERE o.open > 0
          ) d ON d.due_paise > 0
         WHERE ($2::uuid IS NULL OR s.branch_id = $2)
           AND (NOT $3 OR d.overdue_paise > 0)
           AND (
             $4::text IS NULL
             OR lower(s.name) LIKE '%' || $4 || '%' ESCAPE '\\'
             OR ($5::text IS NOT NULL AND EXISTS (
                   SELECT 1 FROM student_contacts x
                     JOIN contacts c ON c.org_id = x.org_id AND c.id = x.contact_id
                    WHERE x.org_id = s.org_id AND x.student_id = s.id
                      AND c.phone LIKE '%' || $5 || '%'))
           )";
    let items = sqlx::query_as::<_, DueRow>(sqlx::AssertSqlSafe(format!(
        "SELECT s.id AS student_id, s.name AS student_name, br.name AS branch_name,
                d.due_paise, d.overdue_paise, d.oldest_due_on
         {FROM}
         ORDER BY d.overdue_paise DESC, d.oldest_due_on, lower(s.name)
         LIMIT $6 OFFSET $7"
    )))
    .bind(today)
    .bind(query.branch_id)
    .bind(overdue_only)
    .bind(&name_pattern)
    .bind(&digits)
    .bind(limit)
    .bind(offset)
    .fetch_all(tx.conn())
    .await?;
    let total: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) {FROM}")))
        .bind(today)
        .bind(query.branch_id)
        .bind(overdue_only)
        .bind(&name_pattern)
        .bind(&digits)
        .fetch_one(tx.conn())
        .await?;
    Ok(Dues {
        items,
        total,
        limit,
        offset,
    })
}

// ------------------------------------------------ discounts, backfill & WhatsApp

/// Record an append-only discount or partial waiver against an open charge.
pub async fn waive_charge(
    tx: &mut TenantTx,
    actor: Actor,
    charge_id: Uuid,
    waive: WaiveCharge,
) -> Result<StudentFees> {
    actor.require(Capability::AdjustFees)?;
    let amt = amount(waive.amount_paise, "Discount amount")?;
    let reason = validate::required(&waive.reason, 200, "The reason")?;
    let found: Option<(Uuid, i64, bool)> = sqlx::query_as(
        "SELECT student_id, amount_paise, voided_at IS NOT NULL FROM charges WHERE id = $1",
    )
    .bind(charge_id)
    .fetch_optional(tx.conn())
    .await?;
    let Some((student_id, gross, _)) = found else {
        return Err(Error::NotFound);
    };
    lock_student(tx, student_id).await?;
    let (voided, already_paid, already_waived): (bool, i64, i64) = sqlx::query_as(
        "SELECT voided_at IS NOT NULL,
                coalesce((SELECT sum(pa.amount_paise) FROM payment_allocations pa
                           WHERE pa.org_id = charges.org_id AND pa.charge_id = charges.id), 0)::bigint,
                coalesce((SELECT sum(ca.amount_paise) FROM charge_adjustments ca
                           WHERE ca.org_id = charges.org_id AND ca.charge_id = charges.id), 0)::bigint
           FROM charges WHERE id = $1",
    )
    .bind(charge_id)
    .fetch_one(tx.conn())
    .await?;
    if voided {
        return Err(Error::Conflict(
            "A cancelled charge can't be discounted.".into(),
        ));
    }
    let remaining = gross - already_paid - already_waived;
    if amt > remaining {
        return Err(Error::Conflict(
            "That's more than is left open on this charge.".into(),
        ));
    }
    sqlx::query(
        "INSERT INTO charge_adjustments (org_id, student_id, charge_id, kind, amount_paise, reason, created_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(tx.org_id())
    .bind(student_id)
    .bind(charge_id)
    .bind(waive.kind)
    .bind(amt)
    .bind(&reason)
    .bind(actor.staff_id)
    .execute(tx.conn())
    .await?;
    settle(tx, student_id).await?;
    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "fees.charge_adjusted".into(),
            entity: "student".into(),
            entity_id: Some(student_id),
            detail: json!({
                "charge_id": charge_id,
                "kind": waive.kind,
                "amount_paise": amt,
                "reason": reason,
            }),
        },
    )
    .await?;
    student_fees(tx, student_id).await
}

fn next_month(m: Date) -> Date {
    if m.month() == Month::December {
        Date::from_calendar_date(m.year() + 1, Month::January, 1).expect("valid Jan 1")
    } else {
        Date::from_calendar_date(m.year(), m.month().next(), 1).expect("valid 1st")
    }
}

/// Create monthly fees for earlier months (e.g. a studio joining mid-year).
/// Respects `charges_one_per_month` so existing or voided charges are skipped.
pub async fn backfill_months(
    tx: &mut TenantTx,
    actor: Actor,
    req: BackfillRequest,
) -> Result<BackfillResult> {
    actor.require(Capability::ManageClasses)?;
    if req.from_month.day() != 1 {
        return Err(Error::Invalid("Pick the first day of a month.".into()));
    }
    let today = tx.studio_today().await?;
    let this_month = first_of_month(today);
    let to_month = req.to_month.unwrap_or(this_month);
    if to_month.day() != 1 {
        return Err(Error::Invalid("Pick the first day of a month.".into()));
    }
    if to_month < req.from_month || to_month > this_month {
        return Err(Error::Invalid(
            "Backfill range must end at or before this month.".into(),
        ));
    }

    let due_day: i16 = sqlx::query_scalar("SELECT fee_due_day FROM organizations WHERE id = $1")
        .bind(tx.org_id())
        .fetch_one(tx.conn())
        .await?;

    let mut months_list = Vec::new();
    let mut cur = req.from_month;
    while cur <= to_month {
        months_list.push(cur);
        if months_list.len() > 12 {
            return Err(Error::Invalid(
                "You can backfill up to 12 months at a time.".into(),
            ));
        }
        cur = next_month(cur);
    }

    tx.lock_studio("fees-month").await?;
    let mut created = 0u64;
    let mut affected = Vec::new();
    for month in &months_list {
        let month_end = next_month(*month);
        let due_on = *month + Duration::days(i64::from(due_day) - 1);
        let charged: Vec<Uuid> = sqlx::query_scalar(
            "INSERT INTO charges (org_id, student_id, kind, description, amount_paise, due_on,
                                  enrollment_id, period_start)
             SELECT e.org_id, e.student_id, 'monthly', left(b.name || ', ' || $2::text, 120),
                    p.price_paise, greatest($3::date, e.starts_on), e.id, $1::date
               FROM enrollments e
               JOIN plans p ON p.org_id = e.org_id AND p.id = e.plan_id
               JOIN batches b ON b.org_id = e.org_id AND b.id = e.batch_id
               JOIN students s ON s.org_id = e.org_id AND s.id = e.student_id
              WHERE p.kind = 'monthly' AND p.price_paise > 0
                AND s.status = 'active'
                AND e.starts_on < $4::date
                AND (e.ended_on IS NULL OR e.ended_on > $1::date)
             ON CONFLICT (org_id, enrollment_id, period_start) WHERE enrollment_id IS NOT NULL
             DO NOTHING
             RETURNING student_id",
        )
        .bind(*month)
        .bind(month_label(*month))
        .bind(due_on)
        .bind(month_end)
        .fetch_all(tx.conn())
        .await?;
        created += charged.len() as u64;
        affected.extend(charged);
    }
    affected.sort();
    affected.dedup();
    for student_id in affected {
        lock_student(tx, student_id).await?;
        settle(tx, student_id).await?;
    }
    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "fees.backfilled".into(),
            entity: "organization".into(),
            entity_id: Some(tx.org_id()),
            detail: json!({
                "from_month": req.from_month.to_string(),
                "to_month": to_month.to_string(),
                "months": months_list.len(),
                "created": created,
            }),
        },
    )
    .await?;
    Ok(BackfillResult {
        created,
        months: months_list.len() as u32,
    })
}

async fn primary_contact_phone(tx: &mut TenantTx, student_id: Uuid) -> Result<Option<String>> {
    let phone: Option<String> = sqlx::query_scalar(
        "SELECT c.phone
           FROM student_contacts sc
           JOIN contacts c ON c.org_id = sc.org_id AND c.id = sc.contact_id
          WHERE sc.student_id = $1
          ORDER BY sc.is_primary DESC, c.id
          LIMIT 1",
    )
    .bind(student_id)
    .fetch_optional(tx.conn())
    .await?;
    Ok(phone)
}

/// Queue a payment receipt message on WhatsApp for a student's primary contact.
pub async fn send_receipt_whatsapp(
    tx: &mut TenantTx,
    actor: Actor,
    payment_id: Uuid,
    template_id: Option<Uuid>,
) -> Result<SendReceiptResult> {
    actor.require(Capability::ManageFees)?;
    let rc = receipt(tx, actor, payment_id).await?;
    if rc.payment.voided_at.is_some() {
        return Err(Error::Invalid(
            "Cancelled payments can't be sent as receipts.".into(),
        ));
    }
    let Some(phone_str) = primary_contact_phone(tx, rc.payment.student_id).await? else {
        return Err(Error::Invalid(
            "Add a phone number on this student's record first.".into(),
        ));
    };
    let in_window = messaging::can_reply_in_window(tx, &phone_str).await?;
    let amount_str = validate::rupees(rc.payment.amount_paise);
    let due_str = if rc.still_due_paise > 0 {
        validate::rupees(rc.still_due_paise)
    } else {
        "₹0".into()
    };
    let rcpt_no = rc.payment.receipt_no.to_string();

    if let Some(tid) = template_id {
        let tpl = messaging::get_template_by_id(tx, tid)
            .await?
            .ok_or_else(|| Error::Invalid("Choose an approved template.".into()))?;
        let candidate = [
            rc.payment.student_name.clone(),
            amount_str,
            rcpt_no,
            due_str,
        ];
        let params: Vec<String> = candidate
            .into_iter()
            .take(tpl.param_count as usize)
            .collect();
        let (body, params_json) = messaging::render_approved_template(&tpl, &params).await?;
        let (conv_id, _) = messaging::queue_for_phone(
            tx,
            &phone_str,
            messaging::Author::Staff,
            Some(actor.staff_id),
            &body,
            Some(&tpl.name),
            Some(&tpl.language),
            Some(&params_json),
            false,
        )
        .await?;
        return Ok(SendReceiptResult {
            conversation_id: conv_id,
            via_template: true,
        });
    }

    if in_window {
        let items = if rc.lines.is_empty() {
            "Advance payment".to_string()
        } else {
            rc.lines
                .iter()
                .map(|l| format!("{} ({})", l.description, validate::rupees(l.amount_paise)))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let body = format!(
            "Receipt #{} from {}: received {} for {} ({}). Remaining due: {}.",
            rcpt_no,
            rc.studio_name,
            amount_str,
            rc.payment.student_name,
            items,
            if rc.still_due_paise > 0 {
                due_str
            } else {
                "Nothing".into()
            }
        );
        let (conv_id, _) = messaging::queue_for_phone(
            tx,
            &phone_str,
            messaging::Author::Staff,
            Some(actor.staff_id),
            &body,
            None,
            None,
            None,
            false,
        )
        .await?;
        return Ok(SendReceiptResult {
            conversation_id: conv_id,
            via_template: false,
        });
    }

    if let Some(tpl) = messaging::find_approved_template(tx, "fee_receipt").await? {
        let candidate = [
            rc.payment.student_name.clone(),
            amount_str,
            rcpt_no,
            due_str,
        ];
        let params: Vec<String> = candidate
            .into_iter()
            .take(tpl.param_count as usize)
            .collect();
        let (body, params_json) = messaging::render_approved_template(&tpl, &params).await?;
        let (conv_id, _) = messaging::queue_for_phone(
            tx,
            &phone_str,
            messaging::Author::Staff,
            Some(actor.staff_id),
            &body,
            Some(&tpl.name),
            Some(&tpl.language),
            Some(&params_json),
            false,
        )
        .await?;
        return Ok(SendReceiptResult {
            conversation_id: conv_id,
            via_template: true,
        });
    }

    Err(Error::Invalid(
        "They haven't written in the last 24 hours. Add an approved 'fee_receipt' WhatsApp template first, or start a chat from the Inbox.".into(),
    ))
}

// -------------------------------------------------------------- Razorpay links

pub async fn razorpay_settings(tx: &mut TenantTx, actor: Actor) -> Result<RazorpaySettings> {
    actor.require(Capability::ManageFees)?;
    let (key_id, has_key_secret, has_webhook_secret): (Option<String>, bool, bool) =
        sqlx::query_as(
            "SELECT rzp_key_id, rzp_key_secret_enc IS NOT NULL, rzp_webhook_secret_enc IS NOT NULL
               FROM organizations WHERE id = $1",
        )
        .bind(tx.org_id())
        .fetch_one(tx.conn())
        .await?;
    let configured = key_id.is_some() && has_key_secret && has_webhook_secret;
    Ok(RazorpaySettings {
        configured,
        key_id,
        has_key_secret,
        has_webhook_secret,
    })
}

pub async fn set_razorpay_settings(
    tx: &mut TenantTx,
    actor: Actor,
    secret: &[u8],
    edit: RazorpaySettingsEdit,
) -> Result<RazorpaySettings> {
    actor.require(Capability::ManageBilling)?;
    if !edit.clear {
        crate::billing::require_feature(tx, crate::billing::Feature::PaymentLinks).await?;
    }
    if edit.clear {
        sqlx::query(
            "UPDATE organizations
                SET rzp_key_id = NULL, rzp_key_secret_enc = NULL, rzp_webhook_secret_enc = NULL
              WHERE id = $1",
        )
        .bind(tx.org_id())
        .execute(tx.conn())
        .await?;
        return razorpay_settings(tx, actor).await;
    }
    let key_id = validate::required(edit.key_id.as_deref().unwrap_or(""), 80, "Razorpay key id")?;
    if key_id.len() < 4 {
        return Err(Error::Invalid("Razorpay key id is too short.".into()));
    }
    let (cur_sec, cur_wh): (Option<Vec<u8>>, Option<Vec<u8>>) = sqlx::query_as(
        "SELECT rzp_key_secret_enc, rzp_webhook_secret_enc FROM organizations WHERE id = $1",
    )
    .bind(tx.org_id())
    .fetch_one(tx.conn())
    .await?;
    let sec_enc = match edit
        .key_secret
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        Some(raw) => crypto::seal(secret, tx.org_id(), "rzp_key", &raw)?,
        None => cur_sec.ok_or_else(|| Error::Invalid("Enter your Razorpay key secret.".into()))?,
    };
    let wh_enc = match edit
        .webhook_secret
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        Some(raw) => crypto::seal(secret, tx.org_id(), "rzp_webhook", &raw)?,
        None => {
            cur_wh.ok_or_else(|| Error::Invalid("Enter your Razorpay webhook secret.".into()))?
        }
    };
    sqlx::query(
        "UPDATE organizations
            SET rzp_key_id = $2, rzp_key_secret_enc = $3, rzp_webhook_secret_enc = $4
          WHERE id = $1",
    )
    .bind(tx.org_id())
    .bind(&key_id)
    .bind(sec_enc)
    .bind(wh_enc)
    .execute(tx.conn())
    .await?;
    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "fees.razorpay_configured".into(),
            entity: "organization".into(),
            entity_id: Some(tx.org_id()),
            detail: json!({ "key_id_prefix": key_id.chars().take(12).collect::<String>() }),
        },
    )
    .await?;
    razorpay_settings(tx, actor).await
}

/// Create a Razorpay Payment Link without holding a Postgres transaction open
/// during the external HTTP call.
pub async fn create_payment_link(
    pool: &sqlx::PgPool,
    org_id: Uuid,
    actor: Actor,
    secret: &[u8],
    razorpay_base: &str,
    student_id: Uuid,
    req: NewPaymentLink,
) -> Result<PaymentLink> {
    actor.require(Capability::ManageFees)?;
    let mut tx = TenantTx::begin(pool, org_id).await?;
    crate::billing::require_feature(&mut tx, crate::billing::Feature::PaymentLinks).await?;
    let name = student_name(&mut tx, student_id).await?;
    let today = tx.studio_today().await?;
    let (due_paise, _, _) = balance(&mut tx, student_id, today).await?;
    let amount_paise = req.amount_paise.unwrap_or(due_paise);
    if !(100..=MAX_AMOUNT_PAISE).contains(&amount_paise) {
        return Err(Error::Invalid(
            "Enter at least ₹1 (or check the student's open balance).".into(),
        ));
    }
    let desc = match validate::optional(req.description, 200, "Description")? {
        Some(d) => d,
        None => format!("Studio fees for {name}"),
    };
    let contact = primary_contact_phone(&mut tx, student_id).await?;
    let (key_id, key_sec_enc): (Option<String>, Option<Vec<u8>>) =
        sqlx::query_as("SELECT rzp_key_id, rzp_key_secret_enc FROM organizations WHERE id = $1")
            .bind(org_id)
            .fetch_one(tx.conn())
            .await?;
    let (Some(key_id), Some(enc)) = (key_id, key_sec_enc) else {
        return Err(Error::Invalid(
            "Configure Razorpay keys on the Fees page first.".into(),
        ));
    };
    let key_secret = crypto::open(secret, org_id, "rzp_key", &enc)?;
    tx.commit().await?;

    let client = reqwest::Client::builder()
        .timeout(StdDuration::from_secs(15))
        .connect_timeout(StdDuration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| Error::Invalid("Could not initialize HTTP client.".into()))?;
    let url = format!("{}/payment_links", razorpay_base.trim_end_matches('/'));
    let mut customer = json!({ "name": name });
    if let Some(ref p) = contact {
        customer["contact"] = json!(phone::normalize(p)
            .map(|n| n.as_str().to_string())
            .unwrap_or_else(|_| p.clone()));
    }
    let resp = client
        .post(url)
        .basic_auth(&key_id, Some(&key_secret))
        .json(&json!({
            "amount": amount_paise,
            "currency": "INR",
            "description": desc,
            "customer": customer,
            "notify": { "sms": false, "email": false },
            "notes": {
                "org_id": org_id.to_string(),
                "student_id": student_id.to_string(),
            }
        }))
        .send()
        .await
        .map_err(|_| Error::Invalid("Could not reach Razorpay right now.".into()))?;
    if !resp.status().is_success() {
        return Err(Error::Invalid(
            "Razorpay refused that payment link request.".into(),
        ));
    }
    let body: serde_json::Value = resp
        .json()
        .await
        .map_err(|_| Error::Invalid("Unexpected reply from Razorpay.".into()))?;
    let provider_link_id = body
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| Error::Invalid("Razorpay reply missing link id.".into()))?;
    let short_url = body
        .get("short_url")
        .and_then(|v| v.as_str())
        .ok_or_else(|| Error::Invalid("Razorpay reply missing URL.".into()))?;

    let mut tx = TenantTx::begin(pool, org_id).await?;
    let link = sqlx::query_as::<_, PaymentLink>(
        "INSERT INTO payment_links
            (org_id, student_id, amount_paise, description, provider_link_id, short_url, created_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7)
         RETURNING id, student_id, amount_paise, description, provider_link_id,
                   short_url, status, payment_id, created_at",
    )
    .bind(org_id)
    .bind(student_id)
    .bind(amount_paise)
    .bind(&desc)
    .bind(provider_link_id)
    .bind(short_url)
    .bind(actor.staff_id)
    .fetch_one(tx.conn())
    .await?;
    audit::record(
        &mut tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "fees.payment_link_created".into(),
            entity: "student".into(),
            entity_id: Some(student_id),
            detail: json!({ "link_id": link.id, "amount_paise": amount_paise }),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(link)
}

pub fn razorpay_signature(secret: &str, body: &[u8]) -> String {
    let mut mac = <hmac::Hmac<Sha256>>::new_from_slice(secret.as_bytes())
        .expect("hmac accepts any key length");
    mac.update(body);
    mac.finalize()
        .into_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn verify_razorpay_signature(secret: &str, body: &[u8], signature: &str) -> bool {
    let sig = signature.trim();
    if sig.len() != 64 || !sig.is_ascii() {
        return false;
    }
    let Some(given): Option<Vec<u8>> = (0..sig.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&sig[i..i + 2], 16).ok())
        .collect()
    else {
        return false;
    };
    let mut mac = <hmac::Hmac<Sha256>>::new_from_slice(secret.as_bytes())
        .expect("hmac accepts any key length");
    mac.update(body);
    mac.verify_slice(&given).is_ok()
}

/// Platform lookup of which studio owns a `plink_...` id (returns id only).
pub async fn org_for_razorpay_link(
    pool: &sqlx::PgPool,
    provider_link_id: &str,
) -> Result<Option<Uuid>> {
    let org_id = sqlx::query_scalar("SELECT org_id FROM payment_links WHERE provider_link_id = $1")
        .bind(provider_link_id)
        .fetch_optional(pool)
        .await?;
    Ok(org_id)
}

/// Verify Razorpay HMAC signature against the owning studio's secret and
/// idempotently match a paid link to a receipt. Returns `Ok(Some(payment_id))`
/// when a payment was created, `Ok(None)` when ignored or already processed.
pub async fn process_razorpay_webhook(
    pool: &sqlx::PgPool,
    secret: &[u8],
    body: &[u8],
    signature: &str,
) -> Result<Option<Uuid>> {
    if signature.trim().is_empty() {
        return Err(Error::Forbidden);
    }
    let Ok(payload) = serde_json::from_slice::<serde_json::Value>(body) else {
        return Ok(None);
    };
    let Some(link_id) = payload
        .pointer("/payload/payment_link/entity/id")
        .and_then(|v| v.as_str())
    else {
        return Ok(None);
    };
    let Some(org_id) = org_for_razorpay_link(pool, link_id).await? else {
        return Ok(None);
    };

    let mut tx = TenantTx::begin(pool, org_id).await?;
    let wh_enc: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT rzp_webhook_secret_enc FROM organizations WHERE id = $1")
            .bind(org_id)
            .fetch_one(tx.conn())
            .await?;
    let Some(wh_enc) = wh_enc else {
        return Err(Error::Forbidden);
    };
    let wh_secret = crypto::open(secret, org_id, "rzp_webhook", &wh_enc)?;
    if !verify_razorpay_signature(&wh_secret, body, signature) {
        return Err(Error::Forbidden);
    }

    let event = payload.get("event").and_then(|v| v.as_str()).unwrap_or("");
    if event != "payment_link.paid" {
        return Ok(None);
    }

    tx.lock_studio(&format!("rzp:{link_id}")).await?;
    let row: Option<(Uuid, Uuid, i64, String, Uuid)> = sqlx::query_as(
        "SELECT id, student_id, amount_paise, status, created_by
           FROM payment_links
          WHERE provider_link_id = $1
          FOR UPDATE",
    )
    .bind(link_id)
    .fetch_optional(tx.conn())
    .await?;
    let Some((id, student_id, link_amount, status, created_by)) = row else {
        return Ok(None);
    };
    if status == "paid" {
        return Ok(None);
    }

    let paid_amount = payload
        .pointer("/payload/payment_link/entity/amount")
        .and_then(|v| v.as_i64())
        .filter(|a| *a > 0 && *a <= MAX_AMOUNT_PAISE)
        .unwrap_or(link_amount);
    let rzp_pay_id = payload
        .pointer("/payload/payment/entity/id")
        .and_then(|v| v.as_str())
        .map(|s| s.chars().take(80).collect::<String>());
    let method = match payload
        .pointer("/payload/payment/entity/method")
        .and_then(|v| v.as_str())
    {
        Some("upi") => PaymentMethod::Upi,
        Some("card") => PaymentMethod::Card,
        Some("netbanking") => PaymentMethod::BankTransfer,
        _ => PaymentMethod::Other,
    };

    let actor = Actor {
        staff_id: created_by,
        role: StaffRole::Owner,
    };
    let payment_id = take_payment(
        &mut tx,
        actor,
        student_id,
        NewPayment {
            amount_paise: paid_amount,
            method,
            reference: rzp_pay_id,
            note: Some("Razorpay payment link".into()),
            received_on: None,
        },
        None,
    )
    .await?;
    sqlx::query(
        "UPDATE payment_links
            SET status = 'paid', payment_id = $2, paid_at = now()
          WHERE id = $1",
    )
    .bind(id)
    .bind(payment_id)
    .execute(tx.conn())
    .await?;

    // Best-effort automatic WhatsApp receipt (never fails payment matching).
    let _ = send_receipt_whatsapp(&mut tx, actor, payment_id, None).await;
    tx.commit().await?;
    Ok(Some(payment_id))
}

// ------------------------------------------------------ reminder schedule + job

pub async fn reminder_overview(tx: &mut TenantTx, actor: Actor) -> Result<ReminderOverview> {
    actor.require(Capability::ManageFees)?;
    let (enabled, upcoming_days, overdue_days, escalate_days): (bool, i16, i16, i16) =
        sqlx::query_as(
            "SELECT reminders_enabled, reminder_upcoming_days, reminder_overdue_days, reminder_escalate_days
               FROM organizations WHERE id = $1",
        )
        .bind(tx.org_id())
        .fetch_one(tx.conn())
        .await?;
    let fallbacks = sqlx::query_as::<_, ReminderFallback>(
        "SELECT l.id, l.student_id, s.name AS student_name, l.charge_id,
                c.description, l.stage, l.channel, c.amount_paise, c.due_on, l.created_at
           FROM fee_reminder_logs l
           JOIN students s ON s.org_id = l.org_id AND s.id = l.student_id
           JOIN charges c ON c.org_id = l.org_id AND c.id = l.charge_id
          WHERE l.channel = 'desk_fallback' AND c.voided_at IS NULL
          ORDER BY l.created_at DESC
          LIMIT 50",
    )
    .fetch_all(tx.conn())
    .await?;
    Ok(ReminderOverview {
        settings: ReminderSettings {
            enabled,
            upcoming_days,
            overdue_days,
            escalate_days,
        },
        fallbacks,
    })
}

pub async fn set_reminder_settings(
    tx: &mut TenantTx,
    actor: Actor,
    edit: ReminderSettings,
) -> Result<ReminderOverview> {
    actor.require(Capability::ManageClasses)?;
    if edit.enabled {
        crate::billing::require_feature(tx, crate::billing::Feature::Reminders).await?;
    }
    if !(0..=30).contains(&edit.upcoming_days)
        || !(1..=30).contains(&edit.overdue_days)
        || !(1..=90).contains(&edit.escalate_days)
    {
        return Err(Error::Invalid(
            "Reminder day offsets are out of range.".into(),
        ));
    }
    sqlx::query(
        "UPDATE organizations
            SET reminders_enabled = $2,
                reminder_upcoming_days = $3,
                reminder_overdue_days = $4,
                reminder_escalate_days = $5
          WHERE id = $1",
    )
    .bind(tx.org_id())
    .bind(edit.enabled)
    .bind(edit.upcoming_days)
    .bind(edit.overdue_days)
    .bind(edit.escalate_days)
    .execute(tx.conn())
    .await?;
    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "fees.reminders_changed".into(),
            entity: "organization".into(),
            entity_id: Some(tx.org_id()),
            detail: json!({ "enabled": edit.enabled }),
        },
    )
    .await?;
    reminder_overview(tx, actor).await
}

/// Evaluate open charges in one studio and enqueue WhatsApp reminders or
/// record desk fallbacks idempotently per `(charge_id, stage)`.
pub async fn run_reminders(tx: &mut TenantTx) -> Result<ReminderCounts> {
    tx.lock_studio("fee-reminders").await?;
    if !crate::billing::has_feature(tx, crate::billing::Feature::Reminders).await? {
        return Ok(ReminderCounts::default());
    }
    let (enabled, upcoming_days, overdue_days, escalate_days): (bool, i16, i16, i16) =
        sqlx::query_as(
            "SELECT reminders_enabled, reminder_upcoming_days, reminder_overdue_days, reminder_escalate_days
               FROM organizations WHERE id = $1",
        )
        .bind(tx.org_id())
        .fetch_one(tx.conn())
        .await?;
    if !enabled {
        return Ok(ReminderCounts::default());
    }
    let today = tx.studio_today().await?;
    let template = messaging::find_approved_template(tx, "fee_reminder").await?;

    #[derive(sqlx::FromRow)]
    struct OpenCharge {
        charge_id: Uuid,
        student_id: Uuid,
        student_name: String,
        description: String,
        due_on: Date,
        open_paise: i64,
    }
    let open = sqlx::query_as::<_, OpenCharge>(
        "SELECT o.charge_id, o.student_id, o.student_name, o.description, o.due_on, o.open_paise
           FROM (
             SELECT c.id AS charge_id, c.student_id, s.name AS student_name,
                    c.description, c.due_on,
                    (c.amount_paise
                     - coalesce((SELECT sum(ca.amount_paise) FROM charge_adjustments ca
                                  WHERE ca.org_id = c.org_id AND ca.charge_id = c.id), 0)
                     - coalesce((SELECT sum(a.amount_paise) FROM payment_allocations a
                                  WHERE a.org_id = c.org_id AND a.charge_id = c.id), 0))::bigint AS open_paise
               FROM charges c
               JOIN students s ON s.org_id = c.org_id AND s.id = c.student_id
              WHERE c.voided_at IS NULL AND s.status <> 'left'
           ) o
          WHERE o.open_paise > 0
          ORDER BY o.due_on, o.student_name",
    )
    .fetch_all(tx.conn())
    .await?;

    let mut counts = ReminderCounts::default();
    for item in open {
        let days_past = (today - item.due_on).whole_days();
        let stage: Option<i16> = if days_past >= i64::from(escalate_days) {
            Some(4)
        } else if days_past >= i64::from(overdue_days) {
            Some(3)
        } else if days_past == 0 {
            Some(2)
        } else if days_past < 0 && upcoming_days > 0 && -days_past <= i64::from(upcoming_days) {
            Some(1)
        } else {
            None
        };
        let Some(stage) = stage else {
            continue;
        };

        let already: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM fee_reminder_logs WHERE charge_id = $1 AND stage = $2)",
        )
        .bind(item.charge_id)
        .bind(stage)
        .fetch_one(tx.conn())
        .await?;
        if already {
            continue;
        }

        let phone_opt = primary_contact_phone(tx, item.student_id).await?;
        let (channel, msg_id) = if let Some(ref phone_str) = phone_opt {
            let in_win = messaging::can_reply_in_window(tx, phone_str).await?;
            let rupees_str = validate::rupees(item.open_paise);
            let escalate = stage == 4;
            if in_win {
                let text = match stage {
                    1 => format!(
                        "Reminder for {}: {} ({}) is due on {}.",
                        item.student_name, rupees_str, item.description, item.due_on
                    ),
                    2 => format!(
                        "{}: {} ({}) is due today ({}).",
                        item.student_name, rupees_str, item.description, item.due_on
                    ),
                    3 => format!(
                        "Overdue reminder for {}: {} ({}) was due on {}. Please reach out at the desk if you need help.",
                        item.student_name, rupees_str, item.description, item.due_on
                    ),
                    _ => format!(
                        "Final fee reminder for {}: {} ({}) has been overdue since {}. Our team will also follow up with you here.",
                        item.student_name, rupees_str, item.description, item.due_on
                    ),
                };
                let (_, mid) = messaging::queue_for_phone(
                    tx,
                    phone_str,
                    messaging::Author::Bot,
                    None,
                    &text,
                    None,
                    None,
                    None,
                    escalate,
                )
                .await?;
                counts.sent_whatsapp += 1;
                if escalate {
                    counts.escalated += 1;
                }
                ("whatsapp_text", Some(mid))
            } else if let Some(ref tpl) = template {
                let candidate = [
                    item.student_name.clone(),
                    rupees_str,
                    item.description.clone(),
                    item.due_on.to_string(),
                ];
                let params: Vec<String> = candidate
                    .into_iter()
                    .take(tpl.param_count as usize)
                    .collect();
                let (body, params_json) = messaging::render_approved_template(tpl, &params).await?;
                let (_, mid) = messaging::queue_for_phone(
                    tx,
                    phone_str,
                    messaging::Author::Bot,
                    None,
                    &body,
                    Some(&tpl.name),
                    Some(&tpl.language),
                    Some(&params_json),
                    escalate,
                )
                .await?;
                counts.sent_template += 1;
                if escalate {
                    counts.escalated += 1;
                }
                ("whatsapp_template", Some(mid))
            } else {
                counts.fallback_recorded += 1;
                ("desk_fallback", None)
            }
        } else {
            counts.fallback_recorded += 1;
            ("desk_fallback", None)
        };

        sqlx::query(
            "INSERT INTO fee_reminder_logs (org_id, student_id, charge_id, stage, channel, message_id)
             VALUES ($1, $2, $3, $4, $5, $6)
             ON CONFLICT (org_id, charge_id, stage) DO NOTHING",
        )
        .bind(tx.org_id())
        .bind(item.student_id)
        .bind(item.charge_id)
        .bind(stage)
        .bind(channel)
        .bind(msg_id)
        .execute(tx.conn())
        .await?;
    }
    Ok(counts)
}

// ------------------------- unified student fee overview & month-wise recovery

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FeeStatusFilter {
    #[default]
    All,
    Paid,
    Pending,
    Overdue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StudentFeeStatus {
    Paid,
    Pending,
    Overdue,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct FeeOverviewQuery {
    #[serde(default)]
    pub month: Option<String>,
    #[serde(default)]
    pub status: Option<FeeStatusFilter>,
    #[serde(default)]
    pub branch_id: Option<Uuid>,
    #[serde(default)]
    pub q: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct StudentFeeOverviewRow {
    pub student_id: Uuid,
    pub student_name: String,
    pub student_status: String,
    pub branch_id: Option<Uuid>,
    pub branch_name: Option<String>,
    pub phone: Option<String>,
    pub total_paise: i64,
    pub paid_paise: i64,
    pub pending_paise: i64,
    pub overdue_paise: i64,
    pub advance_paise: i64,
    pub last_paid_on: Option<Date>,
    pub status: StudentFeeStatus,
}

#[derive(Debug, Clone, Serialize)]
pub struct FeeOverviewSummary {
    pub month: Option<String>,
    pub total_billed_paise: i64,
    pub recovered_paise: i64,
    pub pending_recovery_paise: i64,
    pub recovery_percent: f64,
    pub paid_students: i64,
    pub pending_students: i64,
    pub overdue_students: i64,
    pub items: Vec<StudentFeeOverviewRow>,
}

fn parse_year_month(raw: Option<&str>) -> Result<(Option<String>, Option<Date>)> {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty() && *s != "all") else {
        return Ok((None, None));
    };
    let parts: Vec<&str> = trimmed.split('-').collect();
    if parts.len() != 2 || parts[0].len() != 4 || parts[1].len() != 2 {
        return Err(Error::Invalid(
            "Choose a valid month in YYYY-MM format.".into(),
        ));
    }
    let year: i32 = parts[0]
        .parse()
        .map_err(|_| Error::Invalid("Choose a valid month in YYYY-MM format.".into()))?;
    let month_num: u8 = parts[1]
        .parse()
        .map_err(|_| Error::Invalid("Choose a valid month in YYYY-MM format.".into()))?;
    if !(2000..=2100).contains(&year) || !(1..=12).contains(&month_num) {
        return Err(Error::Invalid(
            "Choose a valid month in YYYY-MM format.".into(),
        ));
    }
    let month = time::Month::try_from(month_num)
        .map_err(|_| Error::Invalid("Choose a valid month in YYYY-MM format.".into()))?;
    let first = Date::from_calendar_date(year, month, 1)
        .map_err(|_| Error::Invalid("Choose a valid month in YYYY-MM format.".into()))?;
    Ok((Some(format!("{year:04}-{month_num:02}")), Some(first)))
}

/// Unified fee recovery dashboard across all active students (plus non-active
/// students with open balances/advances), supporting Red (Pending/Overdue) vs
/// Green (Paid) status pills and month-wise fee recovery breakdown.
pub async fn student_fee_dashboard(
    tx: &mut TenantTx,
    actor: Actor,
    query: FeeOverviewQuery,
) -> Result<FeeOverviewSummary> {
    actor.require(Capability::ManageFees)?;
    if let Some(bid) = query.branch_id {
        let valid: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM branches WHERE id = $1)")
                .bind(bid)
                .fetch_one(tx.conn())
                .await?;
        if !valid {
            return Err(Error::NotFound);
        }
    }
    let (month_key, month_start) = parse_year_month(query.month.as_deref())?;
    let q_clean = query.q.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if q_clean.is_some_and(|s| s.chars().count() > 80) {
        return Err(Error::Invalid("Search for at most 80 characters.".into()));
    }
    let name_pattern = q_clean.map(|s| crate::students::escape_like(&s.to_lowercase()));
    let digits: Option<String> = q_clean
        .map(|s| s.chars().filter(char::is_ascii_digit).collect::<String>())
        .filter(|d| d.len() >= 4);

    ensure_current_month(tx).await?;
    let today = tx.studio_today().await?;

    #[derive(sqlx::FromRow)]
    struct OverviewSqlRow {
        student_id: Uuid,
        student_name: String,
        student_status: String,
        branch_id: Option<Uuid>,
        branch_name: Option<String>,
        phone: Option<String>,
        total_paise: i64,
        paid_paise: i64,
        overdue_paise: i64,
        advance_paise: i64,
        last_paid_on: Option<Date>,
    }

    let rows = sqlx::query_as::<_, OverviewSqlRow>(
        "WITH filtered_charges AS (
           SELECT c.org_id,
                  c.student_id,
                  c.due_on,
                  greatest(0, c.amount_paise - coalesce((
                      SELECT sum(ca.amount_paise) FROM charge_adjustments ca
                       WHERE ca.org_id = c.org_id AND ca.charge_id = c.id
                  ), 0)) AS effective_paise,
                  coalesce((
                      SELECT sum(pa.amount_paise) FROM payment_allocations pa
                       WHERE pa.org_id = c.org_id AND pa.charge_id = c.id
                  ), 0) AS alloc_paise
             FROM charges c
            WHERE c.voided_at IS NULL
              AND ($1::date IS NULL OR coalesce(c.period_start, date_trunc('month', c.due_on)::date) = $1)
         ),
         student_charge_totals AS (
           SELECT fc.org_id,
                  fc.student_id,
                  coalesce(sum(fc.effective_paise), 0)::bigint AS total_paise,
                  coalesce(sum(least(fc.effective_paise, fc.alloc_paise)), 0)::bigint AS paid_paise,
                  coalesce(sum(greatest(0, fc.effective_paise - fc.alloc_paise)) FILTER (WHERE fc.due_on < $2), 0)::bigint AS overdue_paise
             FROM filtered_charges fc
            GROUP BY fc.org_id, fc.student_id
         ),
         student_pay AS (
           SELECT p.org_id,
                  p.student_id,
                  max(p.received_on) AS last_paid_on,
                  coalesce(sum(greatest(0, p.amount_paise - coalesce((
                      SELECT sum(pa.amount_paise) FROM payment_allocations pa
                       WHERE pa.org_id = p.org_id AND pa.payment_id = p.id
                  ), 0))), 0)::bigint AS advance_paise
             FROM payments p
            WHERE p.voided_at IS NULL
            GROUP BY p.org_id, p.student_id
         )
         SELECT s.id AS student_id,
                s.name AS student_name,
                s.status::text AS student_status,
                s.branch_id,
                br.name AS branch_name,
                (
                  SELECT c.phone
                    FROM student_contacts sc
                    JOIN contacts c ON c.org_id = sc.org_id AND c.id = sc.contact_id
                   WHERE sc.org_id = s.org_id AND sc.student_id = s.id
                   ORDER BY sc.is_primary DESC, sc.contact_id
                   LIMIT 1
                ) AS phone,
                coalesce(sct.total_paise, 0)::bigint AS total_paise,
                coalesce(sct.paid_paise, 0)::bigint AS paid_paise,
                coalesce(sct.overdue_paise, 0)::bigint AS overdue_paise,
                coalesce(sp.advance_paise, 0)::bigint AS advance_paise,
                sp.last_paid_on
           FROM students s
           LEFT JOIN branches br ON br.org_id = s.org_id AND br.id = s.branch_id
           LEFT JOIN student_charge_totals sct ON sct.org_id = s.org_id AND sct.student_id = s.id
           LEFT JOIN student_pay sp ON sp.org_id = s.org_id AND sp.student_id = s.id
          WHERE ($3::uuid IS NULL OR s.branch_id = $3)
            AND (
              s.status = 'active'
              OR coalesce(sct.total_paise, 0) > coalesce(sct.paid_paise, 0)
              OR ($1::date IS NOT NULL AND coalesce(sct.total_paise, 0) > 0)
              OR coalesce(sp.advance_paise, 0) > 0
            )
            AND (
              $4::text IS NULL
              OR lower(s.name) LIKE '%' || $4 || '%' ESCAPE '\\'
              OR ($5::text IS NOT NULL AND EXISTS (
                    SELECT 1 FROM student_contacts x
                      JOIN contacts c ON c.org_id = x.org_id AND c.id = x.contact_id
                     WHERE x.org_id = s.org_id AND x.student_id = s.id
                       AND c.phone LIKE '%' || $5 || '%'))
            )
          ORDER BY (coalesce(sct.total_paise, 0) - coalesce(sct.paid_paise, 0)) DESC,
                   coalesce(sct.overdue_paise, 0) DESC,
                   lower(s.name),
                   s.id
          LIMIT 2000",
    )
    .bind(month_start)
    .bind(today)
    .bind(query.branch_id)
    .bind(&name_pattern)
    .bind(&digits)
    .fetch_all(tx.conn())
    .await?;

    let mut total_billed_paise = 0i64;
    let mut recovered_paise = 0i64;
    let mut pending_recovery_paise = 0i64;
    let mut paid_students = 0i64;
    let mut pending_students = 0i64;
    let mut overdue_students = 0i64;

    let status_filter = query.status.unwrap_or_default();
    let mut items = Vec::with_capacity(rows.len());

    for r in rows {
        let pending_paise = (r.total_paise - r.paid_paise).max(0);
        let st = if pending_paise == 0 {
            StudentFeeStatus::Paid
        } else if r.overdue_paise > 0 {
            StudentFeeStatus::Overdue
        } else {
            StudentFeeStatus::Pending
        };

        total_billed_paise += r.total_paise;
        recovered_paise += r.paid_paise;
        pending_recovery_paise += pending_paise;
        match st {
            StudentFeeStatus::Paid => paid_students += 1,
            StudentFeeStatus::Pending => pending_students += 1,
            StudentFeeStatus::Overdue => {
                pending_students += 1;
                overdue_students += 1;
            }
        }

        let include = match status_filter {
            FeeStatusFilter::All => true,
            FeeStatusFilter::Paid => st == StudentFeeStatus::Paid,
            FeeStatusFilter::Pending => {
                st == StudentFeeStatus::Pending || st == StudentFeeStatus::Overdue
            }
            FeeStatusFilter::Overdue => st == StudentFeeStatus::Overdue,
        };
        if include {
            items.push(StudentFeeOverviewRow {
                student_id: r.student_id,
                student_name: r.student_name,
                student_status: r.student_status,
                branch_id: r.branch_id,
                branch_name: r.branch_name,
                phone: r.phone,
                total_paise: r.total_paise,
                paid_paise: r.paid_paise,
                pending_paise,
                overdue_paise: r.overdue_paise,
                advance_paise: r.advance_paise,
                last_paid_on: r.last_paid_on,
                status: st,
            });
        }
    }

    let recovery_percent = if total_billed_paise > 0 {
        ((recovered_paise as f64 / total_billed_paise as f64) * 1000.0).round() / 10.0
    } else {
        100.0
    };

    Ok(FeeOverviewSummary {
        month: month_key,
        total_billed_paise,
        recovered_paise,
        pending_recovery_paise,
        recovery_percent,
        paid_students,
        pending_students,
        overdue_students,
        items,
    })
}

fn fee_overview_table(ov: &FeeOverviewSummary) -> crate::reports::ExportTable {
    let rows = ov
        .items
        .iter()
        .map(|r| {
            let status = match r.status {
                StudentFeeStatus::Paid => "paid",
                StudentFeeStatus::Pending => "pending",
                StudentFeeStatus::Overdue => "overdue",
            };
            vec![
                r.student_name.clone(),
                r.branch_name.clone().unwrap_or_default(),
                r.phone.clone().unwrap_or_default(),
                format!("{:.2}", r.total_paise as f64 / 100.0),
                format!("{:.2}", r.paid_paise as f64 / 100.0),
                format!("{:.2}", r.pending_paise as f64 / 100.0),
                format!("{:.2}", r.overdue_paise as f64 / 100.0),
                format!("{:.2}", r.advance_paise as f64 / 100.0),
                r.last_paid_on.map(|d| d.to_string()).unwrap_or_default(),
                status.to_string(),
            ]
        })
        .collect();
    crate::reports::ExportTable {
        sheet_name: "Fee Recovery",
        headers: vec![
            "student_name",
            "branch",
            "phone",
            "total_fee_inr",
            "amount_paid_inr",
            "pending_balance_inr",
            "overdue_inr",
            "advance_inr",
            "last_paid_on",
            "status",
        ],
        rows,
    }
}

pub async fn export_fee_overview_csv(
    tx: &mut TenantTx,
    actor: Actor,
    query: FeeOverviewQuery,
) -> Result<String> {
    let ov = student_fee_dashboard(tx, actor, query).await?;
    fee_overview_table(&ov).to_csv()
}

pub async fn export_fee_overview_xlsx(
    tx: &mut TenantTx,
    actor: Actor,
    query: FeeOverviewQuery,
) -> Result<Vec<u8>> {
    let ov = student_fee_dashboard(tx, actor, query).await?;
    fee_overview_table(&ov).to_xlsx()
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    #[test]
    fn months_are_named_and_start_on_the_first() {
        assert_eq!(first_of_month(date!(2026 - 11 - 23)), date!(2026 - 11 - 01));
        assert_eq!(month_label(date!(2026 - 12 - 01)), "December 2026");
    }

    #[test]
    fn amounts_must_be_sensible() {
        assert!(amount(0, "The amount").is_err());
        assert!(amount(-500, "The amount").is_err());
        assert!(amount(MAX_AMOUNT_PAISE + 1, "The amount").is_err());
        assert_eq!(amount(150_000, "The amount").unwrap(), 150_000);
    }
}
