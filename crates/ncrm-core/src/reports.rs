//! The numbers behind the dashboard's graphs.
//!
//! Counts and sums only: nothing here returns a name, a phone number or
//! anything about one person. That is why most of it needs no more than
//! "view the studio". Money follows the same split as the fees pages: what
//! is owed for anyone who handles fees, what was collected only for roles
//! that may see financial reports.
//!
//! Every series is zero-filled (a day with no classes is a row with
//! zeros), so the dashboard can draw it without guessing at gaps.

use serde::{Deserialize, Serialize};
use time::{Date, Duration, Time};
use uuid::Uuid;

use crate::access::{Actor, Capability};
use crate::attendance::SessionStatus;
use crate::audit::{self, NewAuditEntry};
use crate::db::TenantTx;
use crate::{fees, messaging, validate, Error, Result};

time::serde::format_description!(hhmm, Time, "[hour]:[minute]");

/// The longest attendance series one request can ask for.
pub const MAX_DAYS: i64 = 92;

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AttendanceQuery {
    /// How many days, ending today. 28 when left out.
    #[serde(default)]
    pub days: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct DayAttendance {
    pub date: Date,
    /// Marked present or late.
    pub came: i64,
    /// Marked absent or excused.
    pub away: i64,
}

/// Marks per day across the studio, oldest first, one row for every day.
pub async fn attendance_by_day(
    tx: &mut TenantTx,
    actor: Actor,
    query: AttendanceQuery,
) -> Result<Vec<DayAttendance>> {
    actor.require(Capability::ViewStudio)?;
    let days = query.days.unwrap_or(28);
    if !(7..=MAX_DAYS).contains(&days) {
        return Err(Error::Invalid(format!(
            "Ask for between 7 and {MAX_DAYS} days."
        )));
    }
    let today = tx.studio_today().await?;
    let rows = sqlx::query_as::<_, DayAttendance>(
        "SELECT d::date AS date,
                count(a.id) FILTER (WHERE a.status IN ('present', 'late')) AS came,
                count(a.id) FILTER (WHERE a.status IN ('absent', 'excused')) AS away
           FROM generate_series($1::date, $2::date, interval '1 day') AS d
           LEFT JOIN sessions s ON s.on_date = d::date AND s.status = 'scheduled'
           LEFT JOIN attendance a ON a.org_id = s.org_id AND a.session_id = s.id
          GROUP BY d
          ORDER BY d",
    )
    .bind(today - Duration::days(days - 1))
    .bind(today)
    .fetch_all(tx.conn())
    .await?;
    Ok(rows)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct MonthStudents {
    /// The first day of the month.
    pub month: Date,
    pub joined: i64,
    #[sqlx(rename = "left_count")]
    pub left: i64,
}

/// Students who joined and who left in each of the last six months,
/// oldest first.
pub async fn students_by_month(tx: &mut TenantTx, actor: Actor) -> Result<Vec<MonthStudents>> {
    actor.require(Capability::ViewStudio)?;
    let today = tx.studio_today().await?;
    let this_month = today.replace_day(1).expect("every month has a first day");
    let rows = sqlx::query_as::<_, MonthStudents>(
        "SELECT m::date AS month,
                (SELECT count(*) FROM students s
                  WHERE s.joined_on >= m::date
                    AND s.joined_on < (m + interval '1 month')::date) AS joined,
                (SELECT count(*) FROM students s
                  WHERE s.left_on >= m::date
                    AND s.left_on < (m + interval '1 month')::date) AS left_count
           FROM generate_series(($1::date - interval '5 months')::date, $1::date,
                                interval '1 month') AS m
          ORDER BY m",
    )
    .bind(this_month)
    .fetch_all(tx.conn())
    .await?;
    Ok(rows)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgeBucket {
    /// `not_due`, `week` (1 to 7 days late), `month` (8 to 30) or `older`.
    pub key: &'static str,
    pub due_paise: i64,
    pub students: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct DayCollected {
    pub date: Date,
    pub collected_paise: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Collection {
    /// Everything that falls due this month (cancelled charges left out).
    pub charged_paise: i64,
    /// Money received this month so far.
    pub collected_paise: i64,
    /// From the 1st to today, one row per day.
    pub days: Vec<DayCollected>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FeesReport {
    /// The first day of this month.
    pub month: Date,
    /// What is owed, by how late it is. Always four buckets, in order.
    pub ageing: Vec<AgeBucket>,
    /// `None` for roles that can't see financial reports.
    pub collection: Option<Collection>,
}

/// Dues by age, and this month's collection for those allowed to see it.
pub async fn fees(tx: &mut TenantTx, actor: Actor) -> Result<FeesReport> {
    actor.require(Capability::ManageFees)?;
    fees::ensure_current_month(tx).await?;
    let today = tx.studio_today().await?;
    let month = today.replace_day(1).expect("every month has a first day");

    let found: Vec<(String, i64, i64)> = sqlx::query_as(
        "SELECT o.bucket, coalesce(sum(o.open), 0)::bigint, count(DISTINCT o.student_id)
           FROM (
             SELECT c.student_id,
                    CASE WHEN c.due_on >= $1::date THEN 'not_due'
                         WHEN c.due_on >= $1::date - 7 THEN 'week'
                         WHEN c.due_on >= $1::date - 30 THEN 'month'
                         ELSE 'older' END AS bucket,
                    (c.amount_paise
                     - coalesce((
                       SELECT sum(ca.amount_paise) FROM charge_adjustments ca
                        WHERE ca.org_id = c.org_id AND ca.charge_id = c.id), 0)
                     - coalesce((
                       SELECT sum(a.amount_paise) FROM payment_allocations a
                        WHERE a.org_id = c.org_id AND a.charge_id = c.id), 0)) AS open
               FROM charges c
              WHERE c.voided_at IS NULL
           ) o
          WHERE o.open > 0
          GROUP BY o.bucket",
    )
    .bind(today)
    .fetch_all(tx.conn())
    .await?;
    let ageing = ["not_due", "week", "month", "older"]
        .into_iter()
        .map(|key| {
            let (due_paise, students) = found
                .iter()
                .find(|(bucket, _, _)| bucket == key)
                .map_or((0, 0), |(_, due, students)| (*due, *students));
            AgeBucket {
                key,
                due_paise,
                students,
            }
        })
        .collect();

    let collection = if actor.role.can(Capability::ViewFinancials) {
        let charged_paise: i64 = sqlx::query_scalar(
            "SELECT coalesce(sum(c.amount_paise - coalesce((
                      SELECT sum(ca.amount_paise) FROM charge_adjustments ca
                       WHERE ca.org_id = c.org_id AND ca.charge_id = c.id), 0)), 0)::bigint
               FROM charges c
              WHERE c.voided_at IS NULL
                AND c.due_on >= $1::date AND c.due_on < ($1::date + interval '1 month')::date",
        )
        .bind(month)
        .fetch_one(tx.conn())
        .await?;
        let days = sqlx::query_as::<_, DayCollected>(
            "SELECT d::date AS date, coalesce(sum(p.amount_paise), 0)::bigint AS collected_paise
               FROM generate_series($1::date, $2::date, interval '1 day') AS d
               LEFT JOIN payments p ON p.received_on = d::date AND p.voided_at IS NULL
              GROUP BY d
              ORDER BY d",
        )
        .bind(month)
        .bind(today)
        .fetch_all(tx.conn())
        .await?;
        Some(Collection {
            charged_paise,
            collected_paise: days.iter().map(|d| d.collected_paise).sum(),
            days,
        })
    } else {
        None
    };

    Ok(FeesReport {
        month,
        ageing,
        collection,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct MeetingCount {
    pub on_date: Date,
    #[serde(with = "hhmm")]
    pub starts_at: Time,
    pub status: SessionStatus,
    pub came: i64,
    pub away: i64,
}

/// How one class's last eight meetings went, oldest first. Only meetings
/// someone marked or cancelled: an unmarked meeting says nothing about
/// who came. `NotFound` when the class isn't in this studio.
pub async fn class_history(
    tx: &mut TenantTx,
    actor: Actor,
    batch_id: Uuid,
) -> Result<Vec<MeetingCount>> {
    actor.require(Capability::ViewStudio)?;
    let exists: Option<Uuid> = sqlx::query_scalar("SELECT id FROM batches WHERE id = $1")
        .bind(batch_id)
        .fetch_optional(tx.conn())
        .await?;
    if exists.is_none() {
        return Err(Error::NotFound);
    }
    let today = tx.studio_today().await?;
    let mut rows = sqlx::query_as::<_, MeetingCount>(
        "SELECT s.on_date, s.starts_at, s.status,
                (SELECT count(*) FROM attendance a
                  WHERE a.org_id = s.org_id AND a.session_id = s.id
                    AND a.status IN ('present', 'late')) AS came,
                (SELECT count(*) FROM attendance a
                  WHERE a.org_id = s.org_id AND a.session_id = s.id
                    AND a.status IN ('absent', 'excused')) AS away
           FROM sessions s
          WHERE s.batch_id = $1 AND s.on_date <= $2
            AND (s.status = 'cancelled'
                 OR EXISTS (SELECT 1 FROM attendance a
                             WHERE a.org_id = s.org_id AND a.session_id = s.id))
          ORDER BY s.on_date DESC, s.starts_at DESC
          LIMIT 8",
    )
    .bind(batch_id)
    .bind(today)
    .fetch_all(tx.conn())
    .await?;
    rows.reverse();
    Ok(rows)
}

// ---------------------------------------------- rollups, custom ranges, export

#[derive(Debug, Clone, Default, Deserialize)]
pub struct RangeQuery {
    #[serde(default)]
    pub from: Option<Date>,
    #[serde(default)]
    pub to: Option<Date>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct DaySummary {
    pub date: Date,
    pub came: i64,
    pub away: i64,
    pub joined: i64,
    pub left: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct RangeCollection {
    pub collected_paise: i64,
    pub payments_count: i64,
    pub days: Vec<DayCollected>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DuesSummary {
    pub due_paise: i64,
    pub overdue_paise: i64,
    pub students_owing: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct RangeReport {
    pub from: Date,
    pub to: Date,
    pub total_came: i64,
    pub total_away: i64,
    pub total_joined: i64,
    pub total_left: i64,
    pub days: Vec<DaySummary>,
    /// Present only for roles with `ViewFinancials`.
    pub collection: Option<RangeCollection>,
    /// Present only for roles with `ManageFees`.
    pub dues: Option<DuesSummary>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportKind {
    Attendance,
    Payments,
    Dues,
}

#[derive(Debug, Clone, Serialize)]
pub struct MorningSummarySettings {
    pub enabled: bool,
    pub preview: String,
}

fn resolve_range(today: Date, query: &RangeQuery) -> Result<(Date, Date)> {
    let to = query.to.unwrap_or(today);
    let from = query.from.unwrap_or(to - Duration::days(29));
    if to < from {
        return Err(Error::Invalid(
            "The end date is before the start date.".into(),
        ));
    }
    if (to - from).whole_days() > 365 {
        return Err(Error::Invalid("Pick a range of up to 366 days.".into()));
    }
    Ok((from, to))
}

/// Recompute daily rollup cache rows for one studio over `[from..=to]`.
pub async fn refresh_rollups(tx: &mut TenantTx, from: Date, to: Date) -> Result<()> {
    if to < from || (to - from).whole_days() > 365 {
        return Err(Error::Invalid("Invalid rollup range.".into()));
    }
    sqlx::query(
        "INSERT INTO daily_studio_rollups
            (org_id, on_date, came, away, collected_paise, payments_count, joined_count, left_count, updated_at)
         SELECT $1, d::date,
                coalesce(att.came, 0),
                coalesce(att.away, 0),
                coalesce(pmt.collected_paise, 0),
                coalesce(pmt.cnt, 0),
                coalesce(stu.joined_cnt, 0),
                coalesce(stu.left_cnt, 0),
                now()
           FROM generate_series($2::date, $3::date, interval '1 day') AS d
           LEFT JOIN LATERAL (
             SELECT count(*) FILTER (WHERE a.status IN ('present', 'late'))::bigint AS came,
                    count(*) FILTER (WHERE a.status IN ('absent', 'excused'))::bigint AS away
               FROM sessions s
               JOIN attendance a ON a.org_id = s.org_id AND a.session_id = s.id
              WHERE s.org_id = $1 AND s.on_date = d::date AND s.status = 'scheduled'
           ) att ON true
           LEFT JOIN LATERAL (
             SELECT coalesce(sum(p.amount_paise), 0)::bigint AS collected_paise,
                    count(*)::bigint AS cnt
               FROM payments p
              WHERE p.org_id = $1 AND p.received_on = d::date AND p.voided_at IS NULL
           ) pmt ON true
           LEFT JOIN LATERAL (
             SELECT count(*) FILTER (WHERE st.joined_on = d::date)::bigint AS joined_cnt,
                    count(*) FILTER (WHERE st.left_on = d::date)::bigint AS left_cnt
               FROM students st
              WHERE st.org_id = $1
           ) stu ON true
         ON CONFLICT (org_id, on_date) DO UPDATE
            SET came = EXCLUDED.came,
                away = EXCLUDED.away,
                collected_paise = EXCLUDED.collected_paise,
                payments_count = EXCLUDED.payments_count,
                joined_count = EXCLUDED.joined_count,
                left_count = EXCLUDED.left_count,
                updated_at = now()",
    )
    .bind(tx.org_id())
    .bind(from)
    .bind(to)
    .execute(tx.conn())
    .await?;
    Ok(())
}

/// Custom date-range report backed by `daily_studio_rollups` with role filtering.
pub async fn range(tx: &mut TenantTx, actor: Actor, query: RangeQuery) -> Result<RangeReport> {
    actor.require(Capability::ViewStudio)?;
    let today = tx.studio_today().await?;
    let (from, to) = resolve_range(today, &query)?;
    refresh_rollups(tx, from, to).await?;

    #[derive(sqlx::FromRow)]
    struct Row {
        on_date: Date,
        came: i64,
        away: i64,
        joined_count: i64,
        left_count: i64,
        collected_paise: i64,
        payments_count: i64,
    }
    let rows = sqlx::query_as::<_, Row>(
        "SELECT on_date, came, away, joined_count, left_count, collected_paise, payments_count
           FROM daily_studio_rollups
          WHERE on_date BETWEEN $1 AND $2
          ORDER BY on_date",
    )
    .bind(from)
    .bind(to)
    .fetch_all(tx.conn())
    .await?;

    let days: Vec<DaySummary> = rows
        .iter()
        .map(|r| DaySummary {
            date: r.on_date,
            came: r.came,
            away: r.away,
            joined: r.joined_count,
            left: r.left_count,
        })
        .collect();
    let total_came = days.iter().map(|d| d.came).sum();
    let total_away = days.iter().map(|d| d.away).sum();
    let total_joined = days.iter().map(|d| d.joined).sum();
    let total_left = days.iter().map(|d| d.left).sum();

    let collection = if actor.role.can(Capability::ViewFinancials) {
        let collected_paise = rows.iter().map(|r| r.collected_paise).sum();
        let payments_count = rows.iter().map(|r| r.payments_count).sum();
        let coll_days = rows
            .into_iter()
            .map(|r| DayCollected {
                date: r.on_date,
                collected_paise: r.collected_paise,
            })
            .collect();
        Some(RangeCollection {
            collected_paise,
            payments_count,
            days: coll_days,
        })
    } else {
        None
    };

    let dues = if actor.role.can(Capability::ManageFees) {
        let fs = fees::summary(tx, actor).await?;
        Some(DuesSummary {
            due_paise: fs.due_paise,
            overdue_paise: fs.overdue_paise,
            students_owing: fs.students_owing,
        })
    } else {
        None
    };

    Ok(RangeReport {
        from,
        to,
        total_came,
        total_away,
        total_joined,
        total_left,
        days,
        collection,
        dues,
    })
}

/// Prefix formula-trigger characters (`=`, `+`, `-`, `@`, `\t`, `\r`) to
/// prevent spreadsheet DDE / formula injection in exported CSV files.
pub fn sanitize_csv_cell(raw: &str) -> String {
    let trimmed = raw.trim_start_matches([' ', '\t', '\r', '\n']);
    let dangerous = raw.starts_with(['=', '+', '-', '@', '\t', '\r'])
        || trimmed.starts_with(['=', '+', '-', '@']);
    if dangerous {
        format!("'{raw}")
    } else {
        raw.to_string()
    }
}

/// Export role-gated, formula-safe CSV reports.
pub async fn export_csv(
    tx: &mut TenantTx,
    actor: Actor,
    kind: ExportKind,
    query: RangeQuery,
) -> Result<String> {
    let today = tx.studio_today().await?;
    let (from, to) = resolve_range(today, &query)?;
    let mut wtr = csv::Writer::from_writer(Vec::new());

    match kind {
        ExportKind::Attendance => {
            let report = range(tx, actor, query).await?;
            wtr.write_record(["date", "came", "away", "joined", "left"])
                .map_err(|_| Error::Invalid("CSV export failed.".into()))?;
            for d in report.days {
                wtr.write_record([
                    d.date.to_string(),
                    d.came.to_string(),
                    d.away.to_string(),
                    d.joined.to_string(),
                    d.left.to_string(),
                ])
                .map_err(|_| Error::Invalid("CSV export failed.".into()))?;
            }
        }
        ExportKind::Payments => {
            actor.require(Capability::ViewFinancials)?;
            let pmts = fees::payments(
                tx,
                actor,
                fees::PaymentsQuery {
                    from: Some(from),
                    to: Some(to),
                    limit: Some(200),
                    offset: Some(0),
                },
            )
            .await?;
            wtr.write_record([
                "receipt_no",
                "received_on",
                "student_name",
                "amount_inr",
                "method",
                "reference",
                "status",
            ])
            .map_err(|_| Error::Invalid("CSV export failed.".into()))?;
            for p in pmts.items {
                let amt = format!("{:.2}", p.amount_paise as f64 / 100.0);
                let method_str = match p.method {
                    fees::PaymentMethod::Cash => "cash",
                    fees::PaymentMethod::Upi => "upi",
                    fees::PaymentMethod::Card => "card",
                    fees::PaymentMethod::BankTransfer => "bank_transfer",
                    fees::PaymentMethod::Cheque => "cheque",
                    fees::PaymentMethod::Other => "other",
                };
                wtr.write_record([
                    p.receipt_no.to_string(),
                    p.received_on.to_string(),
                    sanitize_csv_cell(&p.student_name),
                    amt,
                    method_str.to_string(),
                    sanitize_csv_cell(p.reference.as_deref().unwrap_or("")),
                    if p.voided_at.is_some() {
                        "cancelled"
                    } else {
                        "active"
                    }
                    .to_string(),
                ])
                .map_err(|_| Error::Invalid("CSV export failed.".into()))?;
            }
        }
        ExportKind::Dues => {
            actor.require(Capability::ManageFees)?;
            let dues = fees::dues(
                tx,
                actor,
                fees::DuesQuery {
                    branch_id: None,
                    limit: Some(200),
                    offset: Some(0),
                    ..fees::DuesQuery::default()
                },
            )
            .await?;
            wtr.write_record([
                "student_name",
                "branch",
                "due_inr",
                "overdue_inr",
                "oldest_due_on",
            ])
            .map_err(|_| Error::Invalid("CSV export failed.".into()))?;
            for d in dues.items {
                wtr.write_record([
                    sanitize_csv_cell(&d.student_name),
                    sanitize_csv_cell(d.branch_name.as_deref().unwrap_or("")),
                    format!("{:.2}", d.due_paise as f64 / 100.0),
                    format!("{:.2}", d.overdue_paise as f64 / 100.0),
                    d.oldest_due_on.to_string(),
                ])
                .map_err(|_| Error::Invalid("CSV export failed.".into()))?;
            }
        }
    }

    let bytes = wtr
        .into_inner()
        .map_err(|_| Error::Invalid("CSV export failed.".into()))?;
    String::from_utf8(bytes).map_err(|_| Error::Invalid("CSV export failed.".into()))
}

async fn compose_morning_summary(tx: &mut TenantTx, today: Date) -> Result<String> {
    let yesterday = today - Duration::days(1);
    refresh_rollups(tx, yesterday, today).await?;
    let studio_name: String = sqlx::query_scalar("SELECT name FROM organizations WHERE id = $1")
        .bind(tx.org_id())
        .fetch_one(tx.conn())
        .await?;
    let (y_came, y_away, y_collected): (i64, i64, i64) = sqlx::query_as(
        "SELECT coalesce(came, 0), coalesce(away, 0), coalesce(collected_paise, 0)
           FROM daily_studio_rollups WHERE on_date = $1",
    )
    .bind(yesterday)
    .fetch_optional(tx.conn())
    .await?
    .unwrap_or((0, 0, 0));
    let today_classes: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sessions s JOIN batches b ON b.org_id = s.org_id AND b.id = s.batch_id
          WHERE b.active AND s.status = 'scheduled' AND s.on_date = $1",
    )
    .bind(today)
    .fetch_one(tx.conn())
    .await?;
    let waiting_inbox = messaging::waiting(tx).await?;
    let (due_paise, owing) = fees::home_counts(tx).await?;
    Ok(format!(
        "Morning summary · {studio_name} ({today})\nToday: {today_classes} classes scheduled\nYesterday: {y_came} came, {y_away} away · collected {}\nFees open: {} across {owing} students\nInbox waiting: {waiting_inbox}",
        validate::rupees(y_collected),
        validate::rupees(due_paise),
    ))
}

pub async fn morning_summary_settings(
    tx: &mut TenantTx,
    actor: Actor,
) -> Result<MorningSummarySettings> {
    actor.require(Capability::ViewFinancials)?;
    let enabled: bool =
        sqlx::query_scalar("SELECT morning_summary_enabled FROM organizations WHERE id = $1")
            .bind(tx.org_id())
            .fetch_one(tx.conn())
            .await?;
    let today = tx.studio_today().await?;
    let preview = compose_morning_summary(tx, today).await?;
    Ok(MorningSummarySettings { enabled, preview })
}

pub async fn set_morning_summary(
    tx: &mut TenantTx,
    actor: Actor,
    enabled: bool,
) -> Result<MorningSummarySettings> {
    actor.require(Capability::ViewFinancials)?;
    sqlx::query("UPDATE organizations SET morning_summary_enabled = $2 WHERE id = $1")
        .bind(tx.org_id())
        .bind(enabled)
        .execute(tx.conn())
        .await?;
    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "reports.morning_summary_changed".into(),
            entity: "organization".into(),
            entity_id: Some(tx.org_id()),
            detail: serde_json::json!({ "enabled": enabled }),
        },
    )
    .await?;
    morning_summary_settings(tx, actor).await
}

/// Queue the daily WhatsApp morning summary for active studio owners (at most once per studio date).
pub async fn send_morning_summary_if_due(tx: &mut TenantTx) -> Result<u32> {
    if !crate::billing::is_active(tx).await? {
        return Ok(0);
    }
    let today = tx.studio_today().await?;
    tx.lock_studio("morning-summary").await?;
    let (enabled, sent_on): (bool, Option<Date>) = sqlx::query_as(
        "SELECT morning_summary_enabled, morning_summary_sent_on
           FROM organizations WHERE id = $1",
    )
    .bind(tx.org_id())
    .fetch_one(tx.conn())
    .await?;
    if !enabled || sent_on == Some(today) {
        return Ok(0);
    }

    let summary = compose_morning_summary(tx, today).await?;
    let owners: Vec<String> = sqlx::query_scalar(
        "SELECT phone FROM staff WHERE role = 'owner' AND active ORDER BY created_at, id",
    )
    .fetch_all(tx.conn())
    .await?;
    let tpl = messaging::find_approved_template(tx, "morning_summary").await?;
    let mut queued = 0u32;
    for phone in owners {
        let in_win = messaging::can_reply_in_window(tx, &phone).await?;
        if in_win {
            messaging::queue_for_phone(
                tx,
                &phone,
                messaging::Author::Bot,
                None,
                &summary,
                None,
                None,
                None,
                false,
            )
            .await?;
            queued += 1;
        } else if let Some(ref t) = tpl {
            let params = vec![summary.chars().take(240).collect::<String>()]
                .into_iter()
                .take(t.param_count as usize)
                .collect::<Vec<_>>();
            let (body, params_json) = messaging::render_approved_template(t, &params).await?;
            messaging::queue_for_phone(
                tx,
                &phone,
                messaging::Author::Bot,
                None,
                &body,
                Some(&t.name),
                Some(&t.language),
                Some(&params_json),
                false,
            )
            .await?;
            queued += 1;
        }
    }
    sqlx::query("UPDATE organizations SET morning_summary_sent_on = $2 WHERE id = $1")
        .bind(tx.org_id())
        .bind(today)
        .execute(tx.conn())
        .await?;
    Ok(queued)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formula_injection_prefixes_are_neutralized() {
        assert_eq!(sanitize_csv_cell("=cmd|'/c calc'!A0"), "'=cmd|'/c calc'!A0");
        assert_eq!(sanitize_csv_cell("+SUM(1,1)"), "'+SUM(1,1)");
        assert_eq!(sanitize_csv_cell("-1+1"), "'-1+1");
        assert_eq!(sanitize_csv_cell("@SUM(1)"), "'@SUM(1)");
        assert_eq!(sanitize_csv_cell("\t=1"), "'\t=1");
        assert_eq!(sanitize_csv_cell("  =1"), "'  =1");
        assert_eq!(sanitize_csv_cell("Aarav"), "Aarav");
    }
}
