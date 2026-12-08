//! Attendance: who came to each class meeting, and whether the teacher did.
//!
//! A *session* is one meeting of a class on one date. Sessions are created
//! on demand from the weekly slots, only for today and the past, so editing
//! a class's schedule never leaves wrong future sessions behind.
//!
//! Who may mark: staff with "mark any attendance" (owner, manager, front
//! desk), and an instructor for a session they teach (as the class's usual
//! teacher or that day's substitute).
//!
//! Credits: a student who pays with class credits (no monthly plan on the
//! enrollment) or who drops in spends one credit when marked present or
//! late. Changing the mark gives the credit back to the same lot. With no
//! credit left the mark is still saved, flagged `owes_credit`, and settled
//! automatically by the next pack they buy (`settle_owed`).

use serde::{Deserialize, Serialize};
use serde_json::json;
use time::{Date, Duration, OffsetDateTime, Time};
use uuid::Uuid;

use crate::access::{Actor, Capability};
use crate::audit::{self, NewAuditEntry};
use crate::credits;
use crate::db::TenantTx;
use crate::students::StudentStatus;
use crate::{validate, Error, Result};

time::serde::format_description!(hhmm, Time, "[hour]:[minute]");

/// How far back the day view and marking go.
pub const MAX_DAYS_BACK: i64 = 90;
/// How far ahead sessions from weekly classes are created on demand for booking.
pub const BOOKING_DAYS_AHEAD: i64 = 30;
/// How far ahead one-off extra or rescheduled meetings can be placed.
pub const MAX_EXTRA_DAYS_AHEAD: i64 = 90;
/// Instructors can correct their own classes this many days back; older
/// corrections need the front desk.
pub const INSTRUCTOR_DAYS_BACK: i64 = 7;
/// Alerts look at this many days.
const ALERT_DAYS: i64 = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[sqlx(type_name = "attendance_status", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum AttendanceStatus {
    Present,
    Late,
    Absent,
    /// Away with notice. Doesn't count towards absence streaks.
    Excused,
}

impl AttendanceStatus {
    /// Came to the class (and so uses a credit).
    pub fn attended(self) -> bool {
        matches!(self, AttendanceStatus::Present | AttendanceStatus::Late)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[sqlx(type_name = "session_status", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum SessionStatus {
    Scheduled,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[sqlx(type_name = "booking_status", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum BookingStatus {
    Booked,
    Waitlisted,
    Cancelled,
}

/// A session with the names and counts a day view shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct SessionSummary {
    pub id: Uuid,
    pub batch_id: Uuid,
    pub batch_name: String,
    pub branch_id: Uuid,
    pub branch_name: String,
    pub room_id: Option<Uuid>,
    pub room_name: Option<String>,
    pub on_date: Date,
    #[serde(with = "hhmm")]
    pub starts_at: Time,
    #[serde(with = "hhmm")]
    pub ends_at: Time,
    pub status: SessionStatus,
    pub cancel_reason: Option<String>,
    /// True for a one-off extra meeting or a rescheduled meeting.
    pub manual: bool,
    pub capacity: Option<i32>,
    pub drop_in_capacity: Option<i32>,
    pub instructor_id: Option<Uuid>,
    pub instructor_name: Option<String>,
    /// `None` until the teacher's attendance is marked.
    pub teacher_present: Option<bool>,
    /// Members and confirmed booked guests expected.
    pub expected: i64,
    /// Came: present or late, drop-ins included.
    pub came: i64,
    /// Marked absent or excused.
    pub away: i64,
    /// Expected students nobody has marked yet.
    pub unmarked: i64,
    /// Confirmed future/day guest bookings.
    pub booked: i64,
    /// Guests waiting for a spot to open.
    pub waitlisted: i64,
    /// The class is over, by the studio's clock.
    pub ended: bool,
}

/// One student on a session's roster.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct RosterMark {
    pub student_id: Uuid,
    pub student_name: String,
    pub status: Option<AttendanceStatus>,
    pub drop_in: bool,
    /// Coming to this class spends a class credit.
    pub pays_with_credits: bool,
    /// Credits usable on the session's date.
    pub credits_left: i32,
    pub owes_credit: bool,
    /// Absences in a row in this class before this session.
    pub absences_in_a_row: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct SessionBooking {
    pub id: Uuid,
    pub student_id: Uuid,
    pub student_name: String,
    pub status: BookingStatus,
    pub credits_left: i32,
    pub waitlist_position: Option<i32>,
    #[serde(with = "time::serde::rfc3339")]
    pub booked_at: OffsetDateTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrialOutcome {
    Pending,
    Attended,
    NoShow,
}

impl TrialOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            TrialOutcome::Pending => "pending",
            TrialOutcome::Attended => "attended",
            TrialOutcome::NoShow => "no_show",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct SessionTrial {
    pub lead_id: Uuid,
    pub name: String,
    pub phone: Option<String>,
    pub interested_style: Option<String>,
    pub status: String,
    pub trial_outcome: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct TrialSessionOption {
    pub id: Uuid,
    pub batch_id: Uuid,
    pub batch_name: String,
    pub branch_id: Uuid,
    pub branch_name: String,
    pub style: Option<String>,
    pub on_date: Date,
    #[serde(with = "hhmm")]
    pub starts_at: Time,
    #[serde(with = "hhmm")]
    pub ends_at: Time,
    pub instructor_name: Option<String>,
    pub capacity: Option<i32>,
    pub spots_taken: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SessionDetail {
    #[serde(flatten)]
    pub summary: SessionSummary,
    /// Whether the person asking may mark this session.
    pub can_mark: bool,
    /// Whether any student or teacher attendance has been recorded yet.
    pub has_marks: bool,
    /// `None` when they may not see who's in the class.
    pub roster: Option<Vec<RosterMark>>,
    /// Upcoming / active drop-in bookings & waitlist. `None` when hidden.
    pub bookings: Option<Vec<SessionBooking>>,
    /// Prospective students booked into this session as a trial lead. `None` when hidden.
    pub trials: Option<Vec<SessionTrial>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewSession {
    pub batch_id: Uuid,
    pub on_date: Date,
    #[serde(with = "hhmm")]
    pub starts_at: Time,
    #[serde(with = "hhmm")]
    pub ends_at: Time,
    #[serde(default)]
    pub room_id: Option<Uuid>,
    #[serde(default)]
    pub instructor_id: Option<Uuid>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SessionEdit {
    pub on_date: Date,
    #[serde(with = "hhmm")]
    pub starts_at: Time,
    #[serde(with = "hhmm")]
    pub ends_at: Time,
    pub room_id: Option<Uuid>,
    pub instructor_id: Option<Uuid>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewBooking {
    pub student_id: Uuid,
    #[serde(default = "default_true")]
    pub waitlist_if_full: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct BookingOutcome {
    pub booking: SessionBooking,
    pub session: SessionDetail,
}

#[derive(Debug, Clone, Serialize)]
pub struct CancelBookingOutcome {
    pub promoted_student_id: Option<Uuid>,
    pub promoted_student_name: Option<String>,
    pub session: SessionDetail,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Mark {
    pub student_id: Uuid,
    pub status: AttendanceStatus,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Marks {
    pub marks: Vec<Mark>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DropIn {
    pub student_id: Uuid,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TeacherMark {
    pub present: bool,
    /// Who taught, when it wasn't the usual teacher. `None` keeps whoever
    /// is set.
    #[serde(default)]
    pub instructor_id: Option<Uuid>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Cancel {
    pub reason: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DayQuery {
    /// `None` means today.
    pub date: Option<Date>,
    pub branch_id: Option<Uuid>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct Streak {
    pub student_id: Uuid,
    pub student_name: String,
    pub batch_id: Uuid,
    pub batch_name: String,
    pub absences: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Alerts {
    /// Classes in the last week that are over and not fully marked.
    pub unmarked: Vec<SessionSummary>,
    /// Students absent three or more times in a row.
    pub streaks: Vec<Streak>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct PastMark {
    pub id: Uuid,
    pub on_date: Date,
    pub batch_name: String,
    pub status: AttendanceStatus,
    pub drop_in: bool,
    pub has_makeup: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StudentAttendance {
    /// In the last 30 days.
    pub came: i64,
    pub missed: i64,
    pub recent: Vec<PastMark>,
}

// --------------------------------------------------------------- sessions

/// Create the sessions the weekly timetable implies for `from..=to`, up to
/// `BOOKING_DAYS_AHEAD` days from today. Safe to call any number of times.
/// Slots that were manually rescheduled (`origin_date`, `origin_starts_at`)
/// are not recreated.
pub async fn ensure(tx: &mut TenantTx, from: Date, to: Date) -> Result<()> {
    let today = tx.studio_today().await?;
    let to = to.min(today + Duration::days(BOOKING_DAYS_AHEAD));
    if from > to {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO sessions (org_id, batch_id, room_id, on_date, starts_at, ends_at, instructor_id)
         SELECT b.org_id, b.id, b.room_id, d::date, s.starts_at, s.ends_at, b.instructor_id
           FROM generate_series($1::date, $2::date, interval '1 day') AS d
           JOIN batch_slots s ON s.weekday = extract(isodow FROM d)::int
           JOIN batches b ON b.org_id = s.org_id AND b.id = s.batch_id
          WHERE b.active
            AND b.starts_on <= d::date
            AND (b.ends_on IS NULL OR b.ends_on >= d::date)
            AND NOT EXISTS (
                SELECT 1 FROM sessions mv
                 WHERE mv.org_id = b.org_id AND mv.batch_id = b.id
                   AND mv.origin_date = d::date AND mv.origin_starts_at = s.starts_at
            )
         ON CONFLICT (org_id, batch_id, on_date, starts_at) DO NOTHING",
    )
    .bind(from)
    .bind(to)
    .execute(tx.conn())
    .await?;
    Ok(())
}

/// Remove a class's untouched generated sessions from today on, after its
/// schedule changed, so they're created again from the new slots. Manually
/// added/rescheduled meetings and sessions with marks or bookings are kept.
pub(crate) async fn forget_untouched(tx: &mut TenantTx, batch_id: Uuid) -> Result<()> {
    let today = tx.studio_today().await?;
    sqlx::query(
        "DELETE FROM sessions s
          WHERE s.batch_id = $1 AND s.on_date >= $2
            AND s.status = 'scheduled' AND NOT s.manual AND s.teacher_present IS NULL
            AND NOT EXISTS (SELECT 1 FROM attendance a
                             WHERE a.org_id = s.org_id AND a.session_id = s.id)
            AND NOT EXISTS (SELECT 1 FROM session_bookings sb
                             WHERE sb.org_id = s.org_id AND sb.session_id = s.id)
            AND NOT EXISTS (SELECT 1 FROM studio_leads sl
                             WHERE sl.org_id = s.org_id AND sl.trial_session_id = s.id
                               AND sl.status = 'trial_booked')",
    )
    .bind(batch_id)
    .bind(today)
    .execute(tx.conn())
    .await?;
    Ok(())
}

/// Members on the session's date who aren't on a break plus confirmed
/// bookings, as a SQL fragment over session alias `s`. `$1` is today's date,
/// `$2` the time now.
const SUMMARY_SELECT: &str = "
    SELECT s.id, s.batch_id, b.name AS batch_name, b.branch_id, br.name AS branch_name,
           s.room_id, r.name AS room_name, s.on_date, s.starts_at, s.ends_at, s.status,
           s.cancel_reason, s.manual,
           CASE
             WHEN b.capacity IS NOT NULL AND r.capacity IS NOT NULL THEN least(b.capacity, r.capacity)
             ELSE coalesce(b.capacity, r.capacity)
           END AS capacity,
           b.drop_in_capacity,
           s.instructor_id, st.name AS instructor_name, s.teacher_present,
           (m.expected + bk.booked) AS expected, k.came, k.away,
           (m.unmarked + bk.booked_unmarked) AS unmarked,
           bk.booked, bk.waitlisted,
           (s.on_date < $1 OR (s.on_date = $1 AND s.ends_at <= $2)) AS ended
      FROM sessions s
      JOIN batches b ON b.org_id = s.org_id AND b.id = s.batch_id
      JOIN branches br ON br.org_id = b.org_id AND br.id = b.branch_id
      LEFT JOIN rooms r ON r.org_id = s.org_id AND r.id = s.room_id
      LEFT JOIN staff st ON st.org_id = s.org_id AND st.id = s.instructor_id
      CROSS JOIN LATERAL (
        SELECT count(*) AS expected,
               count(*) FILTER (WHERE a.id IS NULL) AS unmarked
          FROM enrollments e
          JOIN students su ON su.org_id = e.org_id AND su.id = e.student_id
          LEFT JOIN attendance a
            ON a.org_id = e.org_id AND a.session_id = s.id AND a.student_id = e.student_id
         WHERE e.org_id = s.org_id AND e.batch_id = s.batch_id
           AND e.starts_on <= s.on_date AND (e.ended_on IS NULL OR s.on_date < e.ended_on)
           AND (
             a.id IS NOT NULL
             OR (
               su.status <> 'paused'
               AND NOT EXISTS (
                 SELECT 1 FROM student_breaks sb
                  WHERE sb.org_id = e.org_id
                    AND sb.student_id = e.student_id
                    AND s.on_date BETWEEN sb.starts_on AND sb.ends_on
               )
             )
           )
      ) m
      CROSS JOIN LATERAL (
        SELECT count(*) FILTER (WHERE a.status IN ('present', 'late')) AS came,
               count(*) FILTER (WHERE a.status IN ('absent', 'excused')) AS away
          FROM attendance a WHERE a.org_id = s.org_id AND a.session_id = s.id
      ) k
      CROSS JOIN LATERAL (
        SELECT count(*) FILTER (WHERE sbk.status = 'booked') AS booked,
               count(*) FILTER (WHERE sbk.status = 'booked' AND a.id IS NULL) AS booked_unmarked,
               count(*) FILTER (WHERE sbk.status = 'waitlisted') AS waitlisted
          FROM session_bookings sbk
          LEFT JOIN attendance a
            ON a.org_id = sbk.org_id AND a.session_id = sbk.session_id AND a.student_id = sbk.student_id
         WHERE sbk.org_id = s.org_id AND sbk.session_id = s.id
           AND sbk.status IN ('booked', 'waitlisted')
           AND NOT EXISTS (
             SELECT 1 FROM enrollments e
               JOIN students su ON su.org_id = e.org_id AND su.id = e.student_id
              WHERE e.org_id = s.org_id AND e.batch_id = s.batch_id
                AND e.student_id = sbk.student_id
                AND e.starts_on <= s.on_date AND (e.ended_on IS NULL OR s.on_date < e.ended_on)
                AND su.status <> 'paused'
                AND NOT EXISTS (
                  SELECT 1 FROM student_breaks sb
                   WHERE sb.org_id = e.org_id AND sb.student_id = e.student_id
                     AND s.on_date BETWEEN sb.starts_on AND sb.ends_on
                )
           )
      ) bk";

/// The sessions of one day (today by default), earliest first.
pub async fn day(tx: &mut TenantTx, actor: Actor, query: DayQuery) -> Result<Vec<SessionSummary>> {
    actor.require(Capability::ViewStudio)?;
    let (today, now) = tx.studio_now().await?;
    let date = query.date.unwrap_or(today);
    if date > today + Duration::days(BOOKING_DAYS_AHEAD) {
        return Err(Error::Invalid(format!(
            "Upcoming classes go up to {BOOKING_DAYS_AHEAD} days ahead."
        )));
    }
    if date < today - Duration::days(MAX_DAYS_BACK) {
        return Err(Error::Invalid(format!(
            "Attendance goes back {MAX_DAYS_BACK} days."
        )));
    }
    ensure(tx, date, date).await?;
    let rows = sqlx::query_as::<_, SessionSummary>(sqlx::AssertSqlSafe(format!(
        "{SUMMARY_SELECT}
          WHERE s.on_date = $3 AND ($4::uuid IS NULL OR b.branch_id = $4)
          ORDER BY s.starts_at, lower(b.name)"
    )))
    .bind(today)
    .bind(now)
    .bind(date)
    .bind(query.branch_id)
    .fetch_all(tx.conn())
    .await?;
    Ok(rows)
}

async fn summary(tx: &mut TenantTx, id: Uuid) -> Result<SessionSummary> {
    let (today, now) = tx.studio_now().await?;
    let row = sqlx::query_as::<_, SessionSummary>(sqlx::AssertSqlSafe(format!(
        "{SUMMARY_SELECT} WHERE s.id = $3"
    )))
    .bind(today)
    .bind(now)
    .bind(id)
    .fetch_one(tx.conn())
    .await?;
    Ok(row)
}

/// Whether `actor` may mark this session.
async fn may_mark(tx: &mut TenantTx, actor: Actor, s: &SessionSummary) -> Result<bool> {
    if actor.role.can(Capability::MarkAnyAttendance) {
        return Ok(true);
    }
    if !actor.role.can(Capability::MarkOwnAttendance) {
        return Ok(false);
    }
    if s.instructor_id == Some(actor.staff_id) {
        return Ok(true);
    }
    let usual: Option<Uuid> = sqlx::query_scalar("SELECT instructor_id FROM batches WHERE id = $1")
        .bind(s.batch_id)
        .fetch_one(tx.conn())
        .await?;
    Ok(usual == Some(actor.staff_id))
}

/// One session, with its roster and bookings when `actor` may see them.
pub async fn get(tx: &mut TenantTx, actor: Actor, id: Uuid) -> Result<SessionDetail> {
    actor.require(Capability::ViewStudio)?;
    let summary = summary(tx, id).await?;
    let can_mark = may_mark(tx, actor, &summary).await?;
    let may_see = can_mark || actor.role.can(Capability::ManageStudents);
    let roster = if may_see {
        Some(roster(tx, &summary).await?)
    } else {
        None
    };
    let bookings = if may_see {
        Some(bookings(tx, id, summary.on_date).await?)
    } else {
        None
    };
    let trials = if may_see {
        Some(session_trials(tx, id).await?)
    } else {
        None
    };
    let today = tx.studio_today().await?;
    let has_marks = summary.teacher_present.is_some()
        || sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (
                SELECT 1 FROM attendance a
                JOIN sessions s ON s.org_id = a.org_id AND s.id = a.session_id
                WHERE a.session_id = $1 AND (s.on_date <= $2 OR a.status <> 'excused')
            )",
        )
        .bind(id)
        .bind(today)
        .fetch_one(tx.conn())
        .await?;
    Ok(SessionDetail {
        summary,
        can_mark,
        has_marks,
        roster,
        bookings,
        trials,
    })
}

async fn roster(tx: &mut TenantTx, s: &SessionSummary) -> Result<Vec<RosterMark>> {
    let rows = sqlx::query_as::<_, RosterMark>(
        "WITH members AS (
           SELECT DISTINCT ON (e.student_id) e.student_id, (e.plan_id IS NULL) AS pays_with_credits
             FROM enrollments e
            WHERE e.batch_id = $2 AND e.starts_on <= $3 AND (e.ended_on IS NULL OR $3 < e.ended_on)
            ORDER BY e.student_id, e.starts_on DESC
         ), active_members AS (
           SELECT m.student_id, m.pays_with_credits
             FROM members m
             JOIN students su ON su.id = m.student_id
            WHERE su.status <> 'paused'
              AND NOT EXISTS (
                SELECT 1 FROM student_breaks sb
                 WHERE sb.org_id = su.org_id AND sb.student_id = m.student_id
                   AND $3::date BETWEEN sb.starts_on AND sb.ends_on
              )
         ), booked AS (
           SELECT student_id FROM session_bookings
            WHERE session_id = $1 AND status = 'booked'
         ), marks AS (
           SELECT student_id, status, drop_in, owes_credit FROM attendance WHERE session_id = $1
         ), everyone AS (
           SELECT student_id FROM active_members
           UNION SELECT student_id FROM booked
           UNION SELECT student_id FROM marks
         )
         SELECT su.id AS student_id, su.name AS student_name, mk.status,
                coalesce(mk.drop_in, bk.student_id IS NOT NULL AND am.student_id IS NULL) AS drop_in,
                coalesce(am.pays_with_credits, true) AS pays_with_credits,
                coalesce((
                  SELECT sum(l.classes + coalesce((SELECT sum(mv.change) FROM credit_moves mv
                                                     WHERE mv.org_id = l.org_id AND mv.lot_id = l.id), 0))
                    FROM credit_lots l
                   WHERE l.org_id = su.org_id AND l.student_id = su.id
                     AND (l.expires_on IS NULL OR l.expires_on >= $3)
                ), 0)::int4 AS credits_left,
                coalesce(mk.owes_credit, false) AS owes_credit,
                (SELECT count(*) FROM (
                   SELECT count(*) FILTER (WHERE a.status <> 'absent')
                            OVER (ORDER BY s2.on_date DESC, s2.starts_at DESC) AS not_absent_so_far
                     FROM attendance a
                     JOIN sessions s2 ON s2.org_id = a.org_id AND s2.id = a.session_id
                    WHERE a.student_id = su.id AND s2.batch_id = $2
                      AND (s2.on_date, s2.starts_at) < ($3, $4)
                 ) x WHERE x.not_absent_so_far = 0) AS absences_in_a_row
           FROM everyone ev
           JOIN students su ON su.id = ev.student_id
           LEFT JOIN active_members am ON am.student_id = ev.student_id
           LEFT JOIN booked bk ON bk.student_id = ev.student_id
           LEFT JOIN marks mk ON mk.student_id = ev.student_id
          ORDER BY coalesce(mk.drop_in, bk.student_id IS NOT NULL AND am.student_id IS NULL),
                   lower(su.name)",
    )
    .bind(s.id)
    .bind(s.batch_id)
    .bind(s.on_date)
    .bind(s.starts_at)
    .fetch_all(tx.conn())
    .await?;
    Ok(rows)
}

async fn bookings(
    tx: &mut TenantTx,
    session_id: Uuid,
    on_date: Date,
) -> Result<Vec<SessionBooking>> {
    let rows = sqlx::query_as::<_, SessionBooking>(
        "SELECT sb.id, sb.student_id, su.name AS student_name, sb.status,
                coalesce((
                  SELECT sum(l.classes + coalesce((SELECT sum(mv.change) FROM credit_moves mv
                                                     WHERE mv.org_id = l.org_id AND mv.lot_id = l.id), 0))
                    FROM credit_lots l
                   WHERE l.org_id = su.org_id AND l.student_id = su.id
                     AND (l.expires_on IS NULL OR l.expires_on >= $2)
                ), 0)::int4 AS credits_left,
                CASE WHEN sb.status = 'waitlisted' THEN
                  row_number() OVER (
                    PARTITION BY sb.status
                    ORDER BY sb.booked_at, sb.id
                  )::int4
                ELSE NULL END AS waitlist_position,
                sb.booked_at
           FROM session_bookings sb
           JOIN students su ON su.org_id = sb.org_id AND su.id = sb.student_id
          WHERE sb.session_id = $1 AND sb.status IN ('booked', 'waitlisted')
          ORDER BY (sb.status = 'waitlisted'), sb.booked_at, sb.id",
    )
    .bind(session_id)
    .bind(on_date)
    .fetch_all(tx.conn())
    .await?;
    Ok(rows)
}

async fn session_trials(tx: &mut TenantTx, session_id: Uuid) -> Result<Vec<SessionTrial>> {
    let rows = sqlx::query_as::<_, SessionTrial>(
        "SELECT id AS lead_id, name, phone, interested_style, status,
                coalesce(trial_outcome, 'pending') AS trial_outcome
           FROM studio_leads
          WHERE trial_session_id = $1
          ORDER BY lower(name), id",
    )
    .bind(session_id)
    .fetch_all(tx.conn())
    .await?;
    Ok(rows)
}

pub(crate) async fn session_summary_for_trial(
    tx: &mut TenantTx,
    session_id: Uuid,
) -> Result<(SessionSummary, bool)> {
    let row: Option<(Uuid, bool)> = sqlx::query_as(
        "SELECT s.batch_id, b.active
           FROM sessions s
           JOIN batches b ON b.org_id = s.org_id AND b.id = s.batch_id
          WHERE s.id = $1",
    )
    .bind(session_id)
    .fetch_optional(tx.conn())
    .await?;
    let Some((batch_id, batch_active)) = row else {
        return Err(Error::NotFound);
    };
    // Lock batches -> sessions in global lock order before studio_leads.
    let _: Uuid = sqlx::query_scalar("SELECT id FROM batches WHERE id = $1 FOR UPDATE")
        .bind(batch_id)
        .fetch_one(tx.conn())
        .await?;
    let _: Uuid = sqlx::query_scalar("SELECT id FROM sessions WHERE id = $1 FOR UPDATE")
        .bind(session_id)
        .fetch_one(tx.conn())
        .await?;
    let s = summary(tx, session_id).await?;
    Ok((s, batch_active))
}

/// Mark a trial prospect linked to `session_id` as Attended / No-show / Pending.
/// Marking `Attended` automatically advances a `trial_booked` lead to `trial_attended`.
pub async fn mark_trial(
    tx: &mut TenantTx,
    actor: Actor,
    session_id: Uuid,
    lead_id: Uuid,
    outcome: TrialOutcome,
) -> Result<SessionDetail> {
    let _ = markable(tx, actor, session_id).await?;
    let existing: Option<String> = sqlx::query_scalar(
        "SELECT status FROM studio_leads
          WHERE id = $1 AND trial_session_id = $2
          FOR UPDATE",
    )
    .bind(lead_id)
    .bind(session_id)
    .fetch_optional(tx.conn())
    .await?;
    let Some(current_status) = existing else {
        return Err(Error::NotFound);
    };

    let next_status = if outcome == TrialOutcome::Attended && current_status == "trial_booked" {
        "trial_attended"
    } else {
        current_status.as_str()
    };

    sqlx::query(
        "UPDATE studio_leads
            SET trial_outcome = $2,
                status = $3,
                updated_at = now()
          WHERE id = $1",
    )
    .bind(lead_id)
    .bind(outcome.as_str())
    .bind(next_status)
    .execute(tx.conn())
    .await?;

    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "lead.trial_marked".into(),
            entity: "studio_lead".into(),
            entity_id: Some(lead_id),
            detail: json!({
                "session_id": session_id,
                "outcome": outcome.as_str(),
                "status": next_status,
            }),
        },
    )
    .await?;

    get(tx, actor, session_id).await
}

/// Upcoming non-cancelled classes over the next 14 days for booking lead trials.
pub async fn upcoming_trial_sessions(
    tx: &mut TenantTx,
    actor: Actor,
    branch_id: Option<Uuid>,
) -> Result<Vec<TrialSessionOption>> {
    actor.require(Capability::ManageStudents)?;
    let today = tx.studio_today().await?;
    let end = today + Duration::days(BOOKING_DAYS_AHEAD);
    ensure(tx, today, end).await?;
    let rows = sqlx::query_as::<_, TrialSessionOption>(
        "SELECT s.id, s.batch_id, b.name AS batch_name, b.branch_id, br.name AS branch_name,
                b.style, s.on_date, s.starts_at, s.ends_at, st.name AS instructor_name,
                CASE
                  WHEN b.capacity IS NOT NULL AND r.capacity IS NOT NULL THEN least(b.capacity, r.capacity)
                  ELSE coalesce(b.capacity, r.capacity)
                END AS capacity,
                (
                  (SELECT count(DISTINCT e.student_id)
                     FROM enrollments e
                     JOIN students su ON su.org_id = e.org_id AND su.id = e.student_id
                    WHERE e.org_id = s.org_id AND e.batch_id = s.batch_id
                      AND e.starts_on <= s.on_date AND (e.ended_on IS NULL OR s.on_date < e.ended_on)
                      AND su.status <> 'paused')
                  +
                  (SELECT count(*)
                     FROM session_bookings sb
                    WHERE sb.org_id = s.org_id AND sb.session_id = s.id AND sb.status = 'booked')
                  +
                  (SELECT count(*)
                     FROM studio_leads sl
                    WHERE sl.org_id = s.org_id AND sl.trial_session_id = s.id AND sl.status = 'trial_booked')
                ) AS spots_taken
           FROM sessions s
           JOIN batches b ON b.org_id = s.org_id AND b.id = s.batch_id
           JOIN branches br ON br.org_id = b.org_id AND br.id = b.branch_id
           LEFT JOIN rooms r ON r.org_id = s.org_id AND r.id = s.room_id
           LEFT JOIN staff st ON st.org_id = s.org_id AND st.id = s.instructor_id
          WHERE s.on_date BETWEEN $1 AND $2
            AND b.active
            AND s.status = 'scheduled'
            AND ($3::uuid IS NULL OR b.branch_id = $3)
          ORDER BY s.on_date, s.starts_at, lower(b.name)
          LIMIT 100",
    )
    .bind(today)
    .bind(end)
    .bind(branch_id)
    .fetch_all(tx.conn())
    .await?;
    Ok(rows)
}

// ---------------------------------------------------------------- marking

/// The session, checked for cancel/restore/edit by `actor`: allowed and not too old.
async fn editable_session(tx: &mut TenantTx, actor: Actor, id: Uuid) -> Result<SessionSummary> {
    // Lock batches -> sessions to preserve global lock ordering across bookings/enrollments.
    let batch_id: Uuid = sqlx::query_scalar("SELECT batch_id FROM sessions WHERE id = $1")
        .bind(id)
        .fetch_one(tx.conn())
        .await?;
    let _: Uuid = sqlx::query_scalar("SELECT id FROM batches WHERE id = $1 FOR UPDATE")
        .bind(batch_id)
        .fetch_one(tx.conn())
        .await?;
    let _: Uuid = sqlx::query_scalar("SELECT id FROM sessions WHERE id = $1 FOR UPDATE")
        .bind(id)
        .fetch_one(tx.conn())
        .await?;
    let s = summary(tx, id).await?;
    if !may_mark(tx, actor, &s).await? {
        return Err(Error::Forbidden);
    }
    let today = tx.studio_today().await?;
    if s.on_date < today - Duration::days(INSTRUCTOR_DAYS_BACK)
        && !actor.role.can(Capability::MarkAnyAttendance)
    {
        return Err(Error::Invalid(
            "This class is more than a week old. Ask the front desk to change it.".into(),
        ));
    }
    if s.on_date < today - Duration::days(MAX_DAYS_BACK) {
        return Err(Error::Invalid(format!(
            "Attendance older than {MAX_DAYS_BACK} days can't be changed."
        )));
    }
    Ok(s)
}

/// The session, checked for marking attendance/teacher by `actor`.
async fn markable(tx: &mut TenantTx, actor: Actor, id: Uuid) -> Result<SessionSummary> {
    let s = editable_session(tx, actor, id).await?;
    if s.status == SessionStatus::Cancelled {
        return Err(Error::Invalid(
            "This class was cancelled. Bring it back before marking.".into(),
        ));
    }
    let today = tx.studio_today().await?;
    if s.on_date > today {
        return Err(Error::Invalid(
            "That class hasn't happened yet. Book a spot instead, or mark it on the day.".into(),
        ));
    }
    Ok(s)
}

/// Save one student's mark, spending or giving back a credit as needed.
async fn save_mark(
    tx: &mut TenantTx,
    actor: Actor,
    s: &SessionSummary,
    student_id: Uuid,
    status: AttendanceStatus,
    drop_in: bool,
    pays_with_credits: bool,
) -> Result<()> {
    let before: Option<(AttendanceStatus, Option<Uuid>)> = sqlx::query_as(
        "SELECT status, credit_lot_id FROM attendance WHERE session_id = $1 AND student_id = $2",
    )
    .bind(s.id)
    .bind(student_id)
    .fetch_optional(tx.conn())
    .await?;
    let was_attended = before.is_some_and(|(st, _)| st.attended());
    let mut lot = before.and_then(|(_, lot)| lot);
    let mut owes = false;

    if pays_with_credits {
        if status.attended() {
            if lot.is_none() {
                lot = credits::use_one(tx, actor, student_id, s.on_date).await?;
            }
            owes = lot.is_none();
        } else if was_attended || lot.is_some() {
            if let Some(lot_id) = lot.take() {
                credits::return_one(tx, actor, lot_id).await?;
            }
        }
    }

    sqlx::query(
        "INSERT INTO attendance (org_id, session_id, student_id, status, drop_in,
                                 credit_lot_id, owes_credit, marked_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
         ON CONFLICT (org_id, session_id, student_id) DO UPDATE
            SET status = EXCLUDED.status, credit_lot_id = EXCLUDED.credit_lot_id,
                owes_credit = EXCLUDED.owes_credit, marked_by = EXCLUDED.marked_by,
                marked_at = now()",
    )
    .bind(tx.org_id())
    .bind(s.id)
    .bind(student_id)
    .bind(status)
    .bind(drop_in)
    .bind(lot)
    .bind(owes)
    .bind(actor.staff_id)
    .execute(tx.conn())
    .await?;
    Ok(())
}

/// Mark students. Each mark replaces that student's earlier one.
pub async fn mark(
    tx: &mut TenantTx,
    actor: Actor,
    id: Uuid,
    marks: Marks,
) -> Result<SessionDetail> {
    let s = markable(tx, actor, id).await?;
    if marks.marks.len() > 600 {
        return Err(Error::Invalid("That's too many marks at once.".into()));
    }
    let roster = roster(tx, &s).await?;
    let mut counts = std::collections::BTreeMap::new();
    for m in &marks.marks {
        let Some(row) = roster.iter().find(|r| r.student_id == m.student_id) else {
            return Err(Error::Invalid(
                "Someone in that list isn't in this class. Add them as a drop-in first.".into(),
            ));
        };
        save_mark(
            tx,
            actor,
            &s,
            m.student_id,
            m.status,
            row.drop_in,
            row.pays_with_credits,
        )
        .await?;
        *counts
            .entry(format!("{:?}", m.status).to_lowercase())
            .or_insert(0) += 1;
    }
    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "attendance.marked".into(),
            entity: "session".into(),
            entity_id: Some(id),
            detail: json!({ "marks": counts }),
        },
    )
    .await?;
    get(tx, actor, id).await
}

/// Add someone who isn't a member of the class, as present. Spends a credit.
pub async fn add_drop_in(
    tx: &mut TenantTx,
    actor: Actor,
    id: Uuid,
    drop_in: DropIn,
) -> Result<SessionDetail> {
    let s = markable(tx, actor, id).await?;
    let found: Option<(String, StudentStatus)> =
        sqlx::query_as("SELECT name, status FROM students WHERE id = $1")
            .bind(drop_in.student_id)
            .fetch_optional(tx.conn())
            .await?;
    let Some((name, status)) = found else {
        return Err(Error::Invalid("Choose one of your students.".into()));
    };
    if status == StudentStatus::Left {
        return Err(Error::Invalid(format!(
            "{name} has left. Set them as active first."
        )));
    }
    let roster = roster(tx, &s).await?;
    if roster.iter().any(|r| r.student_id == drop_in.student_id) {
        return Err(Error::Conflict(format!("{name} is already on this list.")));
    }
    if s.drop_in_capacity == Some(0) {
        return Err(Error::Invalid(
            "Drop-ins aren't enabled for this class.".into(),
        ));
    }
    let (members, drop_ins) = occupancy(tx, id, s.batch_id, s.on_date).await?;
    if s.capacity
        .is_some_and(|c| members + drop_ins >= i64::from(c))
        || s.drop_in_capacity
            .is_some_and(|dc| drop_ins >= i64::from(dc))
    {
        return Err(Error::Conflict(
            "This class has reached its capacity for drop-ins.".into(),
        ));
    }
    sqlx::query(
        "UPDATE session_bookings
            SET status = 'cancelled', cancelled_at = now()
          WHERE session_id = $1 AND student_id = $2 AND status = 'waitlisted'",
    )
    .bind(id)
    .bind(drop_in.student_id)
    .execute(tx.conn())
    .await?;
    save_mark(
        tx,
        actor,
        &s,
        drop_in.student_id,
        AttendanceStatus::Present,
        true,
        true,
    )
    .await?;
    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "attendance.drop_in_added".into(),
            entity: "session".into(),
            entity_id: Some(id),
            detail: json!({ "student_id": drop_in.student_id }),
        },
    )
    .await?;
    get(tx, actor, id).await
}

/// Take a drop-in off the list (added by mistake or pre-booked). Gives the
/// credit back and cancels any open booking for them.
pub async fn remove_drop_in(
    tx: &mut TenantTx,
    actor: Actor,
    id: Uuid,
    student_id: Uuid,
) -> Result<SessionDetail> {
    let s = markable(tx, actor, id).await?;
    let row: Option<(bool, Option<Uuid>)> = sqlx::query_as(
        "SELECT drop_in, credit_lot_id FROM attendance WHERE session_id = $1 AND student_id = $2",
    )
    .bind(id)
    .bind(student_id)
    .fetch_optional(tx.conn())
    .await?;
    let had_attendance = match row {
        Some((true, lot)) => {
            if let Some(lot_id) = lot {
                credits::return_one(tx, actor, lot_id).await?;
            }
            sqlx::query("DELETE FROM attendance WHERE session_id = $1 AND student_id = $2")
                .bind(id)
                .bind(student_id)
                .execute(tx.conn())
                .await?;
            true
        }
        Some((false, _)) => {
            return Err(Error::Invalid(
                "They're a member of this class. Mark them absent instead.".into(),
            ));
        }
        None => false,
    };

    let booking_cancelled = sqlx::query(
        "UPDATE session_bookings
            SET status = 'cancelled', cancelled_at = now()
          WHERE session_id = $1 AND student_id = $2 AND status = 'booked'",
    )
    .bind(id)
    .bind(student_id)
    .execute(tx.conn())
    .await?
    .rows_affected();

    if !had_attendance && booking_cancelled == 0 {
        return Err(Error::NotFound);
    }
    if booking_cancelled > 0 && s.status == SessionStatus::Scheduled {
        promote_waitlist_for_locked_batch(tx, actor, id).await?;
    }
    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "attendance.drop_in_removed".into(),
            entity: "session".into(),
            entity_id: Some(id),
            detail: json!({ "student_id": student_id }),
        },
    )
    .await?;
    get(tx, actor, id).await
}

/// Mark the teacher present or absent, and optionally say who taught.
/// Instructors can check themselves in; anything else needs the front desk.
pub async fn set_teacher(
    tx: &mut TenantTx,
    actor: Actor,
    id: Uuid,
    mark: TeacherMark,
) -> Result<SessionDetail> {
    let s = markable(tx, actor, id).await?;
    let any = actor.role.can(Capability::MarkAnyAttendance);
    let mut instructor = s.instructor_id;
    if let Some(who) = mark.instructor_id {
        if Some(who) != s.instructor_id {
            if !any {
                return Err(Error::Forbidden);
            }
            let active: Option<bool> = sqlx::query_scalar("SELECT active FROM staff WHERE id = $1")
                .bind(who)
                .fetch_optional(tx.conn())
                .await?;
            if active != Some(true) {
                return Err(Error::Invalid("Choose someone active on your team.".into()));
            }
            instructor = Some(who);
        }
    }
    if !any && !mark.present {
        // "I wasn't there" from the teacher themselves is the front desk's call.
        return Err(Error::Forbidden);
    }
    sqlx::query(
        "UPDATE sessions
            SET teacher_present = $2, instructor_id = $3, teacher_marked_by = $4,
                teacher_marked_at = now()
          WHERE id = $1",
    )
    .bind(id)
    .bind(mark.present)
    .bind(instructor)
    .bind(actor.staff_id)
    .execute(tx.conn())
    .await?;
    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "attendance.teacher_marked".into(),
            entity: "session".into(),
            entity_id: Some(id),
            detail: json!({
                "present": mark.present,
                "instructor_id": instructor,
                "substitute": instructor != s.instructor_id,
            }),
        },
    )
    .await?;
    get(tx, actor, id).await
}

/// Cancel a class meeting. Marks are cleared, credits given back, and any
/// future bookings cancelled.
pub async fn cancel(
    tx: &mut TenantTx,
    actor: Actor,
    id: Uuid,
    cancel: Cancel,
) -> Result<SessionDetail> {
    actor.require(Capability::MarkAnyAttendance)?;
    let reason = validate::required(&cancel.reason, 200, "The reason")?;
    let s = editable_session(tx, actor, id).await?;
    let lots: Vec<Uuid> = sqlx::query_scalar(
        "SELECT credit_lot_id FROM attendance WHERE session_id = $1 AND credit_lot_id IS NOT NULL",
    )
    .bind(id)
    .fetch_all(tx.conn())
    .await?;
    for lot in &lots {
        credits::return_one(tx, actor, *lot).await?;
    }
    sqlx::query("DELETE FROM attendance WHERE session_id = $1")
        .bind(id)
        .execute(tx.conn())
        .await?;
    let bookings_cancelled = sqlx::query(
        "UPDATE session_bookings
            SET status = 'cancelled', cancelled_at = now()
          WHERE session_id = $1 AND status IN ('booked', 'waitlisted')",
    )
    .bind(id)
    .execute(tx.conn())
    .await?
    .rows_affected();
    sqlx::query(
        "UPDATE sessions SET status = 'cancelled', cancel_reason = $2, teacher_present = NULL
          WHERE id = $1",
    )
    .bind(id)
    .bind(&reason)
    .execute(tx.conn())
    .await?;
    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "session.cancelled".into(),
            entity: "session".into(),
            entity_id: Some(id),
            detail: json!({
                "batch_id": s.batch_id,
                "credits_returned": lots.len(),
                "bookings_cancelled": bookings_cancelled,
            }),
        },
    )
    .await?;
    get(tx, actor, id).await
}

/// Undo a cancellation.
pub async fn restore(tx: &mut TenantTx, actor: Actor, id: Uuid) -> Result<SessionDetail> {
    actor.require(Capability::MarkAnyAttendance)?;
    let s = editable_session(tx, actor, id).await?;
    if s.status != SessionStatus::Cancelled {
        return get(tx, actor, id).await;
    }
    sqlx::query(
        "UPDATE sessions SET status = 'scheduled', cancel_reason = NULL
          WHERE id = $1 AND status = 'cancelled'",
    )
    .bind(id)
    .execute(tx.conn())
    .await?;
    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "session.restored".into(),
            entity: "session".into(),
            entity_id: Some(id),
            detail: json!({}),
        },
    )
    .await?;
    get(tx, actor, id).await
}

// --------------------------------------------------- extra & rescheduled

/// Schedule a one-off extra meeting for an existing class.
pub async fn create_session(
    tx: &mut TenantTx,
    actor: Actor,
    new: NewSession,
) -> Result<SessionDetail> {
    actor.require(Capability::MarkAnyAttendance)?;
    tx.lock_studio("schedule").await?;
    let today = tx.studio_today().await?;
    check_session_time(new.on_date, new.starts_at, new.ends_at, today)?;

    #[derive(sqlx::FromRow)]
    struct BatchMeta {
        branch_id: Uuid,
        room_id: Option<Uuid>,
        instructor_id: Option<Uuid>,
        capacity: Option<i32>,
        active: bool,
        name: String,
    }
    let batch = sqlx::query_as::<_, BatchMeta>(
        "SELECT branch_id, room_id, instructor_id, capacity, active, name
           FROM batches WHERE id = $1 FOR UPDATE",
    )
    .bind(new.batch_id)
    .fetch_optional(tx.conn())
    .await?;
    let Some(meta) = batch else {
        return Err(Error::Invalid("Choose one of your classes.".into()));
    };
    if !meta.active {
        return Err(Error::Invalid(format!(
            "{} is archived. Reopen it first.",
            meta.name
        )));
    }
    let room_id = new.room_id.or(meta.room_id);
    let instructor_id = new.instructor_id.or(meta.instructor_id);
    let members = count_expected_members(tx, new.batch_id, new.on_date).await?;
    let min_cap = meta
        .capacity
        .unwrap_or(0)
        .max(i32::try_from(members).unwrap_or(i32::MAX));
    let room_name = check_room_and_teacher(
        tx,
        meta.branch_id,
        room_id,
        instructor_id,
        if members > 0 { Some(min_cap) } else { None },
    )
    .await?;
    check_session_clash(
        tx,
        None,
        new.batch_id,
        new.on_date,
        new.starts_at,
        new.ends_at,
        room_id,
        instructor_id,
        room_name.as_deref(),
    )
    .await?;

    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO sessions (org_id, batch_id, room_id, on_date, starts_at, ends_at,
                               instructor_id, manual)
         VALUES ($1, $2, $3, $4, $5, $6, $7, true)
         RETURNING id",
    )
    .bind(tx.org_id())
    .bind(new.batch_id)
    .bind(room_id)
    .bind(new.on_date)
    .bind(new.starts_at)
    .bind(new.ends_at)
    .bind(instructor_id)
    .fetch_one(tx.conn())
    .await?;

    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "session.created".into(),
            entity: "session".into(),
            entity_id: Some(id),
            detail: json!({
                "batch_id": new.batch_id,
                "on_date": new.on_date.to_string(),
                "starts_at": format!("{:02}:{:02}", new.starts_at.hour(), new.starts_at.minute()),
            }),
        },
    )
    .await?;
    get(tx, actor, id).await
}

/// Move one meeting to another date, time, room or substitute teacher.
pub async fn reschedule_session(
    tx: &mut TenantTx,
    actor: Actor,
    id: Uuid,
    edit: SessionEdit,
) -> Result<SessionDetail> {
    actor.require(Capability::MarkAnyAttendance)?;
    tx.lock_studio("schedule").await?;

    #[derive(sqlx::FromRow)]
    struct Current {
        batch_id: Uuid,
        on_date: Date,
        starts_at: Time,
        ends_at: Time,
        status: SessionStatus,
        manual: bool,
        teacher_present: Option<bool>,
        origin_date: Option<Date>,
        origin_starts_at: Option<Time>,
    }
    let meta = sqlx::query_as::<_, Current>(
        "SELECT batch_id, on_date, starts_at, ends_at, status, manual,
                teacher_present, origin_date, origin_starts_at
           FROM sessions WHERE id = $1",
    )
    .bind(id)
    .fetch_one(tx.conn())
    .await?;
    let (branch_id, active): (Uuid, bool) =
        sqlx::query_as("SELECT branch_id, active FROM batches WHERE id = $1 FOR UPDATE")
            .bind(meta.batch_id)
            .fetch_one(tx.conn())
            .await?;
    let _: Uuid = sqlx::query_scalar("SELECT id FROM sessions WHERE id = $1 FOR UPDATE")
        .bind(id)
        .fetch_one(tx.conn())
        .await?;

    if meta.status == SessionStatus::Cancelled {
        return Err(Error::Invalid(
            "This class was cancelled. Bring it back before changing it.".into(),
        ));
    }
    if !active {
        return Err(Error::Invalid(
            "This class is archived. Reopen it first.".into(),
        ));
    }
    let today = tx.studio_today().await?;
    check_session_time(edit.on_date, edit.starts_at, edit.ends_at, today)?;

    let has_marks: bool = sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT 1 FROM attendance a
            JOIN sessions s ON s.org_id = a.org_id AND s.id = a.session_id
            WHERE a.session_id = $1 AND (s.on_date <= $2 OR a.status <> 'excused')
        )",
    )
    .bind(id)
    .bind(today)
    .fetch_one(tx.conn())
    .await?;
    if (has_marks || meta.teacher_present.is_some())
        && (edit.on_date != meta.on_date
            || edit.starts_at != meta.starts_at
            || edit.ends_at != meta.ends_at)
    {
        return Err(Error::Invalid(
            "Attendance has already been marked for this meeting, so its date and time can't change.".into(),
        ));
    }

    let (members, drop_ins) = occupancy(tx, id, meta.batch_id, edit.on_date).await?;
    let required = i32::try_from(members + drop_ins).unwrap_or(i32::MAX);
    let room_name = check_room_and_teacher(
        tx,
        branch_id,
        edit.room_id,
        edit.instructor_id,
        (required > 0).then_some(required),
    )
    .await?;
    check_session_clash(
        tx,
        Some(id),
        meta.batch_id,
        edit.on_date,
        edit.starts_at,
        edit.ends_at,
        edit.room_id,
        edit.instructor_id,
        room_name.as_deref(),
    )
    .await?;

    // Remember which weekly slot was moved so `ensure` doesn't regenerate it.
    let (origin_date, origin_starts_at) = if meta.manual {
        (meta.origin_date, meta.origin_starts_at)
    } else {
        (Some(meta.on_date), Some(meta.starts_at))
    };

    sqlx::query(
        "UPDATE sessions
            SET on_date = $2, starts_at = $3, ends_at = $4, room_id = $5, instructor_id = $6,
                manual = true, origin_date = $7, origin_starts_at = $8
          WHERE id = $1",
    )
    .bind(id)
    .bind(edit.on_date)
    .bind(edit.starts_at)
    .bind(edit.ends_at)
    .bind(edit.room_id)
    .bind(edit.instructor_id)
    .bind(origin_date)
    .bind(origin_starts_at)
    .execute(tx.conn())
    .await?;

    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "session.rescheduled".into(),
            entity: "session".into(),
            entity_id: Some(id),
            detail: json!({
                "on_date": edit.on_date.to_string(),
                "starts_at": format!("{:02}:{:02}", edit.starts_at.hour(), edit.starts_at.minute()),
                "room_id": edit.room_id,
            }),
        },
    )
    .await?;
    get(tx, actor, id).await
}

fn check_session_time(on_date: Date, starts_at: Time, ends_at: Time, today: Date) -> Result<()> {
    if ends_at <= starts_at {
        return Err(Error::Invalid(
            "The class has to end after it starts.".into(),
        ));
    }
    if ends_at - starts_at > Duration::hours(6) {
        return Err(Error::Invalid(
            "A class can be at most 6 hours long.".into(),
        ));
    }
    if on_date < today - Duration::days(MAX_DAYS_BACK) {
        return Err(Error::Invalid(format!(
            "Meetings can't be scheduled more than {MAX_DAYS_BACK} days in the past."
        )));
    }
    if on_date > today + Duration::days(MAX_EXTRA_DAYS_AHEAD) {
        return Err(Error::Invalid(format!(
            "Meetings can be scheduled up to {MAX_EXTRA_DAYS_AHEAD} days ahead."
        )));
    }
    Ok(())
}

async fn check_room_and_teacher(
    tx: &mut TenantTx,
    branch_id: Uuid,
    room_id: Option<Uuid>,
    instructor_id: Option<Uuid>,
    min_capacity: Option<i32>,
) -> Result<Option<String>> {
    let mut room_name = None;
    if let Some(rid) = room_id {
        let room: Option<(Uuid, String, Option<i32>, bool)> =
            sqlx::query_as("SELECT branch_id, name, capacity, active FROM rooms WHERE id = $1")
                .bind(rid)
                .fetch_optional(tx.conn())
                .await?;
        let Some((rbranch, rname, rcap, ractive)) = room else {
            return Err(Error::Invalid("Choose one of your rooms.".into()));
        };
        if rbranch != branch_id {
            return Err(Error::Invalid(format!("{rname} is in a different branch.")));
        }
        if !ractive {
            return Err(Error::Invalid(format!("{rname} is closed.")));
        }
        if let (Some(need), Some(rc)) = (min_capacity, rcap) {
            if rc < need {
                return Err(Error::Invalid(format!(
                    "{rname} holds {rc} people, so it's too small for the {need} already attending."
                )));
            }
        }
        room_name = Some(rname);
    }
    if let Some(tid) = instructor_id {
        let staff: Option<(String, bool)> =
            sqlx::query_as("SELECT name, active FROM staff WHERE id = $1")
                .bind(tid)
                .fetch_optional(tx.conn())
                .await?;
        match staff {
            None => return Err(Error::Invalid("Choose someone on your team.".into())),
            Some((name, false)) => return Err(Error::Invalid(format!("{name} is deactivated."))),
            Some((_, true)) => {}
        }
    }
    Ok(room_name)
}

#[allow(clippy::too_many_arguments)]
async fn check_session_clash(
    tx: &mut TenantTx,
    session_id: Option<Uuid>,
    batch_id: Uuid,
    on_date: Date,
    starts_at: Time,
    ends_at: Time,
    room_id: Option<Uuid>,
    instructor_id: Option<Uuid>,
    room_name: Option<&str>,
) -> Result<()> {
    let same_batch: bool = sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT 1 FROM sessions
             WHERE batch_id = $1 AND on_date = $2 AND starts_at = $3
               AND id IS DISTINCT FROM $4
        )",
    )
    .bind(batch_id)
    .bind(on_date)
    .bind(starts_at)
    .bind(session_id)
    .fetch_one(tx.conn())
    .await?;
    if same_batch {
        return Err(Error::Conflict(
            "This class already has a meeting at that time.".into(),
        ));
    }

    if room_id.is_none() && instructor_id.is_none() {
        return Ok(());
    }

    let clash_session: Option<(String, bool, Option<String>, Time, Time)> = sqlx::query_as(
        "SELECT b.name,
                coalesce($2::uuid IS NOT NULL AND s.room_id = $2, false) AS same_room,
                st.name, s.starts_at, s.ends_at
           FROM sessions s
           JOIN batches b ON b.org_id = s.org_id AND b.id = s.batch_id
           LEFT JOIN staff st ON st.org_id = s.org_id AND st.id = s.instructor_id
          WHERE s.id IS DISTINCT FROM $1
            AND s.status = 'scheduled'
            AND s.on_date = $4
            AND s.starts_at < $6 AND $5 < s.ends_at
            AND (($2::uuid IS NOT NULL AND s.room_id = $2)
                 OR ($3::uuid IS NOT NULL AND s.instructor_id = $3))
          ORDER BY same_room DESC, s.starts_at
          LIMIT 1",
    )
    .bind(session_id)
    .bind(room_id)
    .bind(instructor_id)
    .bind(on_date)
    .bind(starts_at)
    .bind(ends_at)
    .fetch_optional(tx.conn())
    .await?;

    let found = if clash_session.is_some() {
        clash_session
    } else {
        // Also check unmaterialized future weekly slots, excluding slots that were
        // already overridden or cancelled on `on_date`.
        sqlx::query_as(
            "SELECT b.name,
                    coalesce($1::uuid IS NOT NULL AND b.room_id = $1, false) AS same_room,
                    st.name, bs.starts_at, bs.ends_at
               FROM batch_slots bs
               JOIN batches b ON b.org_id = bs.org_id AND b.id = bs.batch_id
               LEFT JOIN staff st ON st.org_id = b.org_id AND st.id = b.instructor_id
              WHERE b.active
                AND b.starts_on <= $3 AND (b.ends_on IS NULL OR b.ends_on >= $3)
                AND bs.weekday = extract(isodow FROM $3)::int
                AND bs.starts_at < $5 AND $4 < bs.ends_at
                AND (($1::uuid IS NOT NULL AND b.room_id = $1)
                     OR ($2::uuid IS NOT NULL AND b.instructor_id = $2))
                AND NOT EXISTS (
                    SELECT 1 FROM sessions sx
                     WHERE sx.org_id = b.org_id AND sx.batch_id = b.id
                       AND ((sx.origin_date = $3 AND sx.origin_starts_at = bs.starts_at)
                            OR (sx.on_date = $3 AND sx.starts_at = bs.starts_at))
                )
              ORDER BY same_room DESC, bs.starts_at
              LIMIT 1",
        )
        .bind(room_id)
        .bind(instructor_id)
        .bind(on_date)
        .bind(starts_at)
        .bind(ends_at)
        .fetch_optional(tx.conn())
        .await?
    };

    if let Some((other, same_room, teacher, s_at, e_at)) = found {
        let range = format!(
            "{:02}:{:02}–{:02}:{:02}",
            s_at.hour(),
            s_at.minute(),
            e_at.hour(),
            e_at.minute()
        );
        if same_room {
            return Err(Error::Conflict(format!(
                "{} is booked for {other} on {on_date} ({range}).",
                room_name.unwrap_or("That room")
            )));
        }
        return Err(Error::Conflict(format!(
            "{} teaches {other} on {on_date} ({range}).",
            teacher.as_deref().unwrap_or("That instructor")
        )));
    }
    Ok(())
}

// --------------------------------------------------- bookings & waitlist

async fn count_expected_members(tx: &mut TenantTx, batch_id: Uuid, on_date: Date) -> Result<i64> {
    let n: i64 = sqlx::query_scalar(
        "SELECT count(*)
           FROM enrollments e
           JOIN students su ON su.org_id = e.org_id AND su.id = e.student_id
          WHERE e.batch_id = $1
            AND e.starts_on <= $2 AND (e.ended_on IS NULL OR $2 < e.ended_on)
            AND su.status <> 'paused'
            AND NOT EXISTS (
              SELECT 1 FROM student_breaks sb
               WHERE sb.org_id = e.org_id AND sb.student_id = e.student_id
                 AND $2::date BETWEEN sb.starts_on AND sb.ends_on
            )",
    )
    .bind(batch_id)
    .bind(on_date)
    .fetch_one(tx.conn())
    .await?;
    Ok(n)
}

pub(crate) async fn occupancy(
    tx: &mut TenantTx,
    session_id: Uuid,
    batch_id: Uuid,
    on_date: Date,
) -> Result<(i64, i64)> {
    let members = count_expected_members(tx, batch_id, on_date).await?;
    let drop_ins: i64 = sqlx::query_scalar(
        "SELECT count(DISTINCT guest_id) FROM (
            SELECT student_id AS guest_id FROM session_bookings
             WHERE session_id = $1 AND status = 'booked'
            UNION ALL
            SELECT student_id AS guest_id FROM attendance
             WHERE session_id = $1 AND drop_in
         ) g
         WHERE NOT EXISTS (
           SELECT 1 FROM enrollments e
           JOIN students su ON su.org_id = e.org_id AND su.id = e.student_id
           WHERE e.org_id = su.org_id AND e.batch_id = $2 AND e.student_id = g.guest_id
             AND e.starts_on <= $3 AND (e.ended_on IS NULL OR $3 < e.ended_on)
             AND su.status <> 'paused'
             AND NOT EXISTS (
               SELECT 1 FROM student_breaks sb
                WHERE sb.org_id = e.org_id AND sb.student_id = e.student_id
                  AND $3::date BETWEEN sb.starts_on AND sb.ends_on
             )
         )",
    )
    .bind(session_id)
    .bind(batch_id)
    .bind(on_date)
    .fetch_one(tx.conn())
    .await?;
    Ok((members, drop_ins))
}

pub(crate) struct ParentBookingResult {
    pub status: BookingStatus,
    pub waitlist_position: Option<i32>,
    pub batch_name: String,
    pub on_date: Date,
    pub starts_at: Time,
}

/// Book a student into today's or a future class (or place them on the waitlist
/// if capacity is reached and `waitlist_if_full` is true).
pub async fn book(
    tx: &mut TenantTx,
    actor: Actor,
    session_id: Uuid,
    req: NewBooking,
) -> Result<BookingOutcome> {
    actor.require(Capability::MarkAnyAttendance)?;
    let (booking_id, _) = book_inner(tx, Some(actor.staff_id), session_id, req, "staff").await?;
    let session = get(tx, actor, session_id).await?;
    let booking = session
        .bookings
        .as_ref()
        .and_then(|list| list.iter().find(|b| b.id == booking_id).cloned())
        .expect("newly inserted booking must be returned");
    Ok(BookingOutcome { booking, session })
}

pub(crate) async fn book_for_parent(
    tx: &mut TenantTx,
    student_id: Uuid,
    session_id: Uuid,
) -> Result<ParentBookingResult> {
    let today = tx.studio_today().await?;
    let open_future: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM session_bookings sb
          JOIN sessions s ON s.org_id = sb.org_id AND s.id = sb.session_id
         WHERE sb.student_id = $1 AND sb.status IN ('booked', 'waitlisted') AND s.on_date >= $2",
    )
    .bind(student_id)
    .bind(today)
    .fetch_one(tx.conn())
    .await?;
    if open_future >= 5 {
        return Err(Error::Conflict(
            "They already have 5 upcoming bookings. Reply 5 if you need more help.".into(),
        ));
    }
    let (booking_id, summary) = book_inner(
        tx,
        None,
        session_id,
        NewBooking {
            student_id,
            waitlist_if_full: true,
        },
        "whatsapp_parent",
    )
    .await?;
    let b = bookings(tx, session_id, summary.on_date)
        .await?
        .into_iter()
        .find(|row| row.id == booking_id)
        .expect("newly inserted booking must exist");
    Ok(ParentBookingResult {
        status: b.status,
        waitlist_position: b.waitlist_position,
        batch_name: summary.batch_name,
        on_date: summary.on_date,
        starts_at: summary.starts_at,
    })
}

async fn book_inner(
    tx: &mut TenantTx,
    actor_staff_id: Option<Uuid>,
    session_id: Uuid,
    req: NewBooking,
    via: &str,
) -> Result<(Uuid, SessionSummary)> {
    let batch_id: Uuid = sqlx::query_scalar("SELECT batch_id FROM sessions WHERE id = $1")
        .bind(session_id)
        .fetch_one(tx.conn())
        .await?;
    let batch_active: bool =
        sqlx::query_scalar("SELECT active FROM batches WHERE id = $1 FOR UPDATE")
            .bind(batch_id)
            .fetch_one(tx.conn())
            .await?;
    let _: Uuid = sqlx::query_scalar("SELECT id FROM sessions WHERE id = $1 FOR UPDATE")
        .bind(session_id)
        .fetch_one(tx.conn())
        .await?;
    let s = summary(tx, session_id).await?;
    if !batch_active {
        return Err(Error::Invalid(
            "This class is archived. Reopen it first.".into(),
        ));
    }
    if s.status == SessionStatus::Cancelled {
        return Err(Error::Invalid(
            "This class was cancelled. Bring it back before booking.".into(),
        ));
    }
    let today = tx.studio_today().await?;
    if s.on_date < today {
        return Err(Error::Invalid(
            "Bookings are for today and upcoming classes. Mark past drop-ins directly.".into(),
        ));
    }
    if s.drop_in_capacity == Some(0) {
        return Err(Error::Invalid(
            "Drop-ins aren't enabled for this class.".into(),
        ));
    }

    let found: Option<(String, StudentStatus)> =
        sqlx::query_as("SELECT name, status FROM students WHERE id = $1")
            .bind(req.student_id)
            .fetch_optional(tx.conn())
            .await?;
    let Some((name, student_status)) = found else {
        return Err(Error::Invalid("Choose one of your students.".into()));
    };
    if student_status == StudentStatus::Left {
        return Err(Error::Invalid(format!(
            "{name} has left. Set them as active first."
        )));
    }

    let already_member: bool = sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT 1 FROM enrollments e
            JOIN students su ON su.org_id = e.org_id AND su.id = e.student_id
            WHERE e.batch_id = $1 AND e.student_id = $2
              AND e.starts_on <= $3 AND (e.ended_on IS NULL OR $3 < e.ended_on)
              AND su.status <> 'paused'
              AND NOT EXISTS (
                SELECT 1 FROM student_breaks sb
                 WHERE sb.org_id = e.org_id AND sb.student_id = e.student_id
                   AND $3::date BETWEEN sb.starts_on AND sb.ends_on
              )
        )",
    )
    .bind(batch_id)
    .bind(req.student_id)
    .bind(s.on_date)
    .fetch_one(tx.conn())
    .await?;
    if already_member {
        return Err(Error::Conflict(format!(
            "{name} is already a regular member of this class on {}.",
            s.on_date
        )));
    }

    let existing: Option<BookingStatus> = sqlx::query_scalar(
        "SELECT status FROM session_bookings
          WHERE session_id = $1 AND student_id = $2 AND status <> 'cancelled'",
    )
    .bind(session_id)
    .bind(req.student_id)
    .fetch_optional(tx.conn())
    .await?;
    if existing.is_some() {
        return Err(Error::Conflict(format!(
            "{name} already has a place or waitlist entry for this class."
        )));
    }

    let (members, drop_ins) = occupancy(tx, session_id, batch_id, s.on_date).await?;
    let is_full = s
        .capacity
        .is_some_and(|c| members + drop_ins >= i64::from(c))
        || s.drop_in_capacity
            .is_some_and(|dc| drop_ins >= i64::from(dc));
    if is_full && !req.waitlist_if_full {
        return Err(Error::Conflict(format!("{} is full.", s.batch_name)));
    }
    let status = if is_full {
        BookingStatus::Waitlisted
    } else {
        BookingStatus::Booked
    };

    let booking_id: Uuid = sqlx::query_scalar(
        "INSERT INTO session_bookings (org_id, session_id, student_id, status, created_by)
         VALUES ($1, $2, $3, $4, $5)
         RETURNING id",
    )
    .bind(tx.org_id())
    .bind(session_id)
    .bind(req.student_id)
    .bind(status)
    .bind(actor_staff_id)
    .fetch_one(tx.conn())
    .await?;

    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id,
            action: if status == BookingStatus::Booked {
                "session.booked".into()
            } else {
                "session.waitlisted".into()
            },
            entity: "session".into(),
            entity_id: Some(session_id),
            detail: json!({
                "booking_id": booking_id,
                "student_id": req.student_id,
                "via": via,
            }),
        },
    )
    .await?;

    Ok((booking_id, s))
}

/// Self-reported absence from a parent on WhatsApp: cancels an open
/// drop-in booking if one exists, or records `excused` on an enrolled class.
pub(crate) async fn mark_excused_for_parent(
    tx: &mut TenantTx,
    student_id: Uuid,
    session_id: Uuid,
) -> Result<(bool, String, Date, Time)> {
    let batch_id: Uuid = sqlx::query_scalar("SELECT batch_id FROM sessions WHERE id = $1")
        .bind(session_id)
        .fetch_one(tx.conn())
        .await?;
    let _: Uuid = sqlx::query_scalar("SELECT id FROM batches WHERE id = $1 FOR UPDATE")
        .bind(batch_id)
        .fetch_one(tx.conn())
        .await?;
    let _: Uuid = sqlx::query_scalar("SELECT id FROM sessions WHERE id = $1 FOR UPDATE")
        .bind(session_id)
        .fetch_one(tx.conn())
        .await?;
    let s = summary(tx, session_id).await?;
    if s.status == SessionStatus::Cancelled {
        return Err(Error::Invalid("That class is already cancelled.".into()));
    }
    let today = tx.studio_today().await?;
    if s.on_date < today {
        return Err(Error::Invalid("That class is already in the past.".into()));
    }

    // If they only had a booked/waitlisted drop-in spot, cancel that instead.
    let booked: Option<(Uuid, BookingStatus)> = sqlx::query_as(
        "SELECT id, status FROM session_bookings
          WHERE session_id = $1 AND student_id = $2 AND status IN ('booked', 'waitlisted')",
    )
    .bind(session_id)
    .bind(student_id)
    .fetch_optional(tx.conn())
    .await?;
    if let Some((bid, bstatus)) = booked {
        sqlx::query(
            "UPDATE session_bookings SET status = 'cancelled', cancelled_at = now() WHERE id = $1",
        )
        .bind(bid)
        .execute(tx.conn())
        .await?;
        audit::record(
            tx,
            NewAuditEntry {
                actor_staff_id: None,
                action: "session.booking_cancelled".into(),
                entity: "session".into(),
                entity_id: Some(session_id),
                detail: json!({
                    "booking_id": bid,
                    "student_id": student_id,
                    "via": "whatsapp_parent",
                }),
            },
        )
        .await?;
        if bstatus == BookingStatus::Booked {
            promote_waitlist_inner(tx, None, session_id).await?;
        }
        return Ok((true, s.batch_name, s.on_date, s.starts_at));
    }

    let enrolled: bool = sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT 1 FROM enrollments e
            WHERE e.batch_id = $1 AND e.student_id = $2
              AND e.starts_on <= $3 AND (e.ended_on IS NULL OR $3 < e.ended_on)
        )",
    )
    .bind(batch_id)
    .bind(student_id)
    .bind(s.on_date)
    .fetch_one(tx.conn())
    .await?;
    if !enrolled {
        return Err(Error::Invalid("They aren't enrolled in that class.".into()));
    }

    let existing: Option<AttendanceStatus> = sqlx::query_scalar(
        "SELECT status FROM attendance WHERE session_id = $1 AND student_id = $2",
    )
    .bind(session_id)
    .bind(student_id)
    .fetch_optional(tx.conn())
    .await?;
    if existing.is_some_and(|st| st.attended()) {
        return Err(Error::Conflict(
            "They've already been marked present for that class.".into(),
        ));
    }

    sqlx::query(
        "INSERT INTO attendance (org_id, session_id, student_id, status, drop_in,
                                 credit_lot_id, owes_credit, marked_by, self_reported)
         VALUES ($1, $2, $3, 'excused', false, NULL, false, NULL, true)
         ON CONFLICT (org_id, session_id, student_id) DO UPDATE
            SET status = 'excused', credit_lot_id = NULL, owes_credit = false,
                marked_by = NULL, self_reported = true, marked_at = now()",
    )
    .bind(tx.org_id())
    .bind(session_id)
    .bind(student_id)
    .execute(tx.conn())
    .await?;

    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: None,
            action: "attendance.excused_self_reported".into(),
            entity: "session".into(),
            entity_id: Some(session_id),
            detail: json!({ "student_id": student_id }),
        },
    )
    .await?;
    Ok((false, s.batch_name, s.on_date, s.starts_at))
}

/// Cancel a booking or waitlist entry and promote the oldest waitlisted student
/// if a confirmed spot just opened.
pub async fn cancel_booking(
    tx: &mut TenantTx,
    actor: Actor,
    booking_id: Uuid,
) -> Result<CancelBookingOutcome> {
    actor.require(Capability::MarkAnyAttendance)?;
    #[derive(sqlx::FromRow)]
    struct Row {
        session_id: Uuid,
        batch_id: Uuid,
        student_id: Uuid,
        status: BookingStatus,
        on_date: Date,
        session_status: SessionStatus,
    }
    let row = sqlx::query_as::<_, Row>(
        "SELECT sb.session_id, s.batch_id, sb.student_id, sb.status, s.on_date,
                s.status AS session_status
           FROM session_bookings sb
           JOIN sessions s ON s.org_id = sb.org_id AND s.id = sb.session_id
          WHERE sb.id = $1",
    )
    .bind(booking_id)
    .fetch_one(tx.conn())
    .await?;

    // Global lock order: batches -> sessions.
    let _: Uuid = sqlx::query_scalar("SELECT id FROM batches WHERE id = $1 FOR UPDATE")
        .bind(row.batch_id)
        .fetch_one(tx.conn())
        .await?;
    let _: Uuid = sqlx::query_scalar("SELECT id FROM sessions WHERE id = $1 FOR UPDATE")
        .bind(row.session_id)
        .fetch_one(tx.conn())
        .await?;

    let current_status: BookingStatus =
        sqlx::query_scalar("SELECT status FROM session_bookings WHERE id = $1 FOR UPDATE")
            .bind(booking_id)
            .fetch_one(tx.conn())
            .await?;
    if current_status == BookingStatus::Cancelled {
        return Err(Error::Conflict(
            "That booking was already cancelled.".into(),
        ));
    }

    sqlx::query(
        "UPDATE session_bookings
            SET status = 'cancelled', cancelled_at = now()
          WHERE id = $1",
    )
    .bind(booking_id)
    .execute(tx.conn())
    .await?;

    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "session.booking_cancelled".into(),
            entity: "session".into(),
            entity_id: Some(row.session_id),
            detail: json!({ "booking_id": booking_id, "student_id": row.student_id }),
        },
    )
    .await?;

    let today = tx.studio_today().await?;
    let promoted = if row.status == BookingStatus::Booked
        && row.on_date >= today
        && row.session_status == SessionStatus::Scheduled
    {
        promote_waitlist_for_locked_batch(tx, actor, row.session_id).await?
    } else {
        None
    };

    let session = get(tx, actor, row.session_id).await?;
    Ok(CancelBookingOutcome {
        promoted_student_id: promoted.as_ref().map(|(id, _)| *id),
        promoted_student_name: promoted.map(|(_, name)| name),
        session,
    })
}

/// Promote the earliest waitlisted guest onto `session_id` if capacity now
/// allows it. Caller must already hold `FOR UPDATE` on the session's batch.
pub(crate) async fn promote_waitlist_for_locked_batch(
    tx: &mut TenantTx,
    actor: Actor,
    session_id: Uuid,
) -> Result<Option<(Uuid, String)>> {
    promote_waitlist_inner(tx, Some(actor.staff_id), session_id).await
}

async fn promote_waitlist_inner(
    tx: &mut TenantTx,
    actor_staff_id: Option<Uuid>,
    session_id: Uuid,
) -> Result<Option<(Uuid, String)>> {
    let _: Uuid = sqlx::query_scalar("SELECT id FROM sessions WHERE id = $1 FOR UPDATE")
        .bind(session_id)
        .fetch_one(tx.conn())
        .await?;
    let s = summary(tx, session_id).await?;
    let today = tx.studio_today().await?;
    if s.status != SessionStatus::Scheduled || s.on_date < today || s.drop_in_capacity == Some(0) {
        return Ok(None);
    }
    let (members, drop_ins) = occupancy(tx, session_id, s.batch_id, s.on_date).await?;
    let has_spot = s.capacity.is_none_or(|c| members + drop_ins < i64::from(c))
        && s.drop_in_capacity.is_none_or(|dc| drop_ins < i64::from(dc));
    if !has_spot {
        return Ok(None);
    }

    let next: Option<(Uuid, Uuid, String)> = sqlx::query_as(
        "SELECT sb.id, sb.student_id, su.name
           FROM session_bookings sb
           JOIN students su ON su.org_id = sb.org_id AND su.id = sb.student_id
          WHERE sb.session_id = $1 AND sb.status = 'waitlisted' AND su.status <> 'left'
          ORDER BY sb.booked_at, sb.id
          LIMIT 1",
    )
    .bind(session_id)
    .fetch_optional(tx.conn())
    .await?;
    let Some((booking_id, student_id, student_name)) = next else {
        return Ok(None);
    };
    sqlx::query("UPDATE session_bookings SET status = 'booked' WHERE id = $1")
        .bind(booking_id)
        .execute(tx.conn())
        .await?;
    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id,
            action: "session.booking_promoted".into(),
            entity: "session".into(),
            entity_id: Some(session_id),
            detail: json!({ "booking_id": booking_id, "student_id": student_id }),
        },
    )
    .await?;
    Ok(Some((student_id, student_name)))
}

/// Pay for classes attended without a credit, oldest first, from credits
/// the student has now. Called when credits arrive. Returns how many were
/// settled.
pub(crate) async fn settle_owed(tx: &mut TenantTx, actor: Actor, student_id: Uuid) -> Result<u64> {
    let owed: Vec<(Uuid, Date)> = sqlx::query_as(
        "SELECT a.id, s.on_date
           FROM attendance a
           JOIN sessions s ON s.org_id = a.org_id AND s.id = a.session_id
          WHERE a.student_id = $1 AND a.owes_credit
          ORDER BY s.on_date, s.starts_at",
    )
    .bind(student_id)
    .fetch_all(tx.conn())
    .await?;
    let mut settled = 0;
    for (attendance_id, on_date) in owed {
        let Some(lot) = credits::use_one(tx, actor, student_id, on_date).await? else {
            break;
        };
        sqlx::query("UPDATE attendance SET credit_lot_id = $2, owes_credit = false WHERE id = $1")
            .bind(attendance_id)
            .bind(lot)
            .execute(tx.conn())
            .await?;
        settled += 1;
    }
    Ok(settled)
}

// ----------------------------------------------------------------- alerts

/// What needs someone's attention: classes that are over and not fully
/// marked, and students missing class after class. Instructors see their
/// own classes only.
pub async fn alerts(tx: &mut TenantTx, actor: Actor) -> Result<Alerts> {
    actor.require(Capability::ViewStudio)?;
    let (today, now) = tx.studio_now().await?;
    let from = today - Duration::days(ALERT_DAYS);
    ensure(tx, from, today).await?;
    let only_mine = (!actor.role.can(Capability::MarkAnyAttendance)).then_some(actor.staff_id);

    let unmarked = sqlx::query_as::<_, SessionSummary>(sqlx::AssertSqlSafe(format!(
        "{SUMMARY_SELECT}
          WHERE s.on_date >= $3 AND s.on_date <= $1 AND s.status = 'scheduled'
            AND (s.on_date < $1 OR (s.on_date = $1 AND s.ends_at <= $2))
            AND m.unmarked + bk.booked_unmarked > 0
            AND ($4::uuid IS NULL OR s.instructor_id = $4 OR b.instructor_id = $4)
          ORDER BY s.on_date DESC, s.starts_at DESC
          LIMIT 50"
    )))
    .bind(today)
    .bind(now)
    .bind(from)
    .bind(only_mine)
    .fetch_all(tx.conn())
    .await?;

    // For each student still in a class (and not currently on a break): how
    // many of their latest marks in that class are absences, counting back
    // until one that isn't.
    let streaks = sqlx::query_as::<_, Streak>(
        "SELECT su.id AS student_id, su.name AS student_name, b.id AS batch_id,
                b.name AS batch_name, x.absences
           FROM enrollments e
           JOIN students su ON su.org_id = e.org_id AND su.id = e.student_id
           JOIN batches b ON b.org_id = e.org_id AND b.id = e.batch_id
           CROSS JOIN LATERAL (
             SELECT count(*) AS absences FROM (
               SELECT count(*) FILTER (WHERE a.status <> 'absent')
                        OVER (ORDER BY s.on_date DESC, s.starts_at DESC) AS not_absent_so_far
                 FROM attendance a
                 JOIN sessions s ON s.org_id = a.org_id AND s.id = a.session_id
                WHERE a.org_id = e.org_id AND a.student_id = e.student_id AND s.batch_id = e.batch_id
             ) y WHERE y.not_absent_so_far = 0
           ) x
          WHERE e.ended_on IS NULL AND su.status = 'active' AND b.active AND x.absences >= 3
            AND NOT EXISTS (
              SELECT 1 FROM student_breaks sb
               WHERE sb.org_id = e.org_id AND sb.student_id = e.student_id
                 AND $2::date BETWEEN sb.starts_on AND sb.ends_on
            )
            AND ($1::uuid IS NULL OR b.instructor_id = $1)
          ORDER BY x.absences DESC, lower(su.name)
          LIMIT 50",
    )
    .bind(only_mine)
    .bind(today)
    .fetch_all(tx.conn())
    .await?;
    Ok(Alerts { unmarked, streaks })
}

/// Today's class count and how many recent classes still need marking,
/// for the home page.
pub async fn counts(tx: &mut TenantTx) -> Result<(i64, i64)> {
    let (today, now) = tx.studio_now().await?;
    ensure(tx, today - Duration::days(ALERT_DAYS), today).await?;
    let today_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sessions WHERE on_date = $1 AND status = 'scheduled'",
    )
    .bind(today)
    .fetch_one(tx.conn())
    .await?;
    let unmarked: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT count(*) FROM ({SUMMARY_SELECT}
          WHERE s.on_date >= $3 AND s.on_date <= $1 AND s.status = 'scheduled'
            AND (s.on_date < $1 OR (s.on_date = $1 AND s.ends_at <= $2))
            AND m.unmarked + bk.booked_unmarked > 0) q"
    )))
    .bind(today)
    .bind(now)
    .bind(today - Duration::days(ALERT_DAYS))
    .fetch_one(tx.conn())
    .await?;
    Ok((today_count, unmarked))
}

/// A student's recent attendance. `NotFound` when they aren't in this studio.
pub async fn for_student(tx: &mut TenantTx, student_id: Uuid) -> Result<StudentAttendance> {
    let _: Uuid = sqlx::query_scalar("SELECT id FROM students WHERE id = $1")
        .bind(student_id)
        .fetch_one(tx.conn())
        .await?;
    let today = tx.studio_today().await?;
    let (came, missed): (i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE a.status IN ('present', 'late')),
                count(*) FILTER (WHERE a.status = 'absent')
           FROM attendance a
           JOIN sessions s ON s.org_id = a.org_id AND s.id = a.session_id
          WHERE a.student_id = $1 AND s.on_date > $2 AND s.on_date <= $3",
    )
    .bind(student_id)
    .bind(today - Duration::days(30))
    .bind(today)
    .fetch_one(tx.conn())
    .await?;
    let recent = sqlx::query_as::<_, PastMark>(
        "SELECT a.id, s.on_date, b.name AS batch_name, a.status, a.drop_in,
                EXISTS(SELECT 1 FROM credit_lots cl
                        WHERE cl.org_id = a.org_id AND cl.source_attendance_id = a.id) AS has_makeup
           FROM attendance a
           JOIN sessions s ON s.org_id = a.org_id AND s.id = a.session_id
           JOIN batches b ON b.org_id = s.org_id AND b.id = s.batch_id
          WHERE a.student_id = $1
          ORDER BY s.on_date DESC, s.starts_at DESC
          LIMIT 40",
    )
    .bind(student_id)
    .fetch_all(tx.conn())
    .await?;
    Ok(StudentAttendance {
        came,
        missed,
        recent,
    })
}

// ------------------------------------------------ teacher attendance & leaves

#[derive(Debug, Clone, Default, Deserialize)]
pub struct TeacherSummaryQuery {
    #[serde(default)]
    pub from: Option<Date>,
    #[serde(default)]
    pub to: Option<Date>,
    #[serde(default)]
    pub branch_id: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct TeacherSummaryRow {
    pub staff_id: Uuid,
    pub staff_name: String,
    pub role: String,
    pub branch_id: Option<Uuid>,
    pub branch_name: Option<String>,
    pub scheduled_sessions: i64,
    pub taught_count: i64,
    pub absent_count: i64,
    pub unmarked_count: i64,
    pub substituted_in_count: i64,
    pub distinct_days_taught: i64,
    pub leave_days: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct TeacherAttendanceSummary {
    pub from: Date,
    pub to: Date,
    pub instructors: Vec<TeacherSummaryRow>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct StaffLeaveQuery {
    #[serde(default)]
    pub from: Option<Date>,
    #[serde(default)]
    pub to: Option<Date>,
    #[serde(default)]
    pub staff_id: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct StaffLeaveItem {
    pub id: Uuid,
    pub staff_id: Uuid,
    pub staff_name: String,
    pub leave_date: Date,
    pub reason: Option<String>,
    pub status: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewStaffLeave {
    #[serde(default)]
    pub staff_id: Option<Uuid>,
    pub leave_date: Date,
    #[serde(default)]
    pub reason: Option<String>,
}

fn resolve_teacher_range(
    today: Date,
    from: Option<Date>,
    to: Option<Date>,
) -> Result<(Date, Date)> {
    let default_from = Date::from_calendar_date(today.year(), today.month(), 1)
        .map_err(|_| Error::Invalid("Could not determine start of month.".into()))?;
    let to_d = to.unwrap_or(today);
    let from_d = from.unwrap_or(default_from);
    if to_d < from_d {
        return Err(Error::Invalid(
            "End date must be on or after the start date.".into(),
        ));
    }
    if (to_d - from_d).whole_days() > 366 {
        return Err(Error::Invalid(
            "Choose a teacher attendance range of up to 366 days.".into(),
        ));
    }
    Ok((from_d, to_d))
}

async fn check_branch_or_not_found(tx: &mut TenantTx, branch_id: Option<Uuid>) -> Result<()> {
    if let Some(bid) = branch_id {
        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM branches WHERE id = $1)")
                .bind(bid)
                .fetch_one(tx.conn())
                .await?;
        if !exists {
            return Err(Error::NotFound);
        }
    }
    Ok(())
}

/// Instructor attendance summary: sessions scheduled, taught, absent, unmarked,
/// substitute classes covered, distinct days taught, and recorded leave days.
/// Instructors see strictly their own row.
pub async fn teacher_summary(
    tx: &mut TenantTx,
    actor: Actor,
    query: TeacherSummaryQuery,
) -> Result<TeacherAttendanceSummary> {
    actor.require(Capability::ViewStudio)?;
    check_branch_or_not_found(tx, query.branch_id).await?;
    let today = tx.studio_today().await?;
    let (from, to) = resolve_teacher_range(today, query.from, query.to)?;
    if from <= today {
        ensure(tx, from, to.min(today)).await?;
    }

    let self_only = (!actor.role.can(Capability::MarkAnyAttendance)).then_some(actor.staff_id);
    let instructors = sqlx::query_as::<_, TeacherSummaryRow>(
        "SELECT st.id AS staff_id,
                st.name AS staff_name,
                st.role::text AS role,
                st.branch_id,
                br.name AS branch_name,
                coalesce(agg.scheduled_sessions, 0)::bigint AS scheduled_sessions,
                coalesce(agg.taught_count, 0)::bigint AS taught_count,
                coalesce(agg.absent_count, 0)::bigint AS absent_count,
                coalesce(agg.unmarked_count, 0)::bigint AS unmarked_count,
                coalesce(agg.substituted_in_count, 0)::bigint AS substituted_in_count,
                coalesce(agg.distinct_days_taught, 0)::bigint AS distinct_days_taught,
                coalesce((
                    SELECT count(DISTINCT sl.leave_date)
                      FROM staff_leaves sl
                     WHERE sl.org_id = st.org_id
                       AND sl.staff_id = st.id
                       AND sl.leave_date BETWEEN $1 AND $2
                ), 0)::bigint AS leave_days
           FROM staff st
           LEFT JOIN branches br ON br.org_id = st.org_id AND br.id = st.branch_id
           LEFT JOIN LATERAL (
             SELECT count(*) FILTER (WHERE s.instructor_id = st.id OR b.instructor_id = st.id) AS scheduled_sessions,
                    count(*) FILTER (WHERE s.instructor_id = st.id AND s.teacher_present IS TRUE) AS taught_count,
                    count(*) FILTER (WHERE s.instructor_id = st.id AND s.teacher_present IS FALSE) AS absent_count,
                    count(*) FILTER (WHERE s.instructor_id = st.id AND s.teacher_present IS NULL AND s.on_date <= $4) AS unmarked_count,
                    count(*) FILTER (WHERE s.instructor_id = st.id AND b.instructor_id IS DISTINCT FROM st.id AND s.teacher_present IS TRUE) AS substituted_in_count,
                    count(DISTINCT s.on_date) FILTER (WHERE s.instructor_id = st.id AND s.teacher_present IS TRUE) AS distinct_days_taught
               FROM sessions s
               JOIN batches b ON b.org_id = s.org_id AND b.id = s.batch_id
              WHERE s.org_id = st.org_id
                AND s.on_date BETWEEN $1 AND $2
                AND s.status = 'scheduled'
                AND ($3::uuid IS NULL OR b.branch_id = $3)
                AND (s.instructor_id = st.id OR b.instructor_id = st.id)
           ) agg ON true
          WHERE st.active
            AND ($5::uuid IS NULL OR st.id = $5)
            AND ($3::uuid IS NULL OR st.branch_id IS NULL OR st.branch_id = $3 OR coalesce(agg.scheduled_sessions, 0) > 0)
            AND (
              $5::uuid IS NOT NULL
              OR st.role = 'instructor'
              OR coalesce(agg.scheduled_sessions, 0) > 0
            )
          ORDER BY lower(st.name), st.id",
    )
    .bind(from)
    .bind(to)
    .bind(query.branch_id)
    .bind(today)
    .bind(self_only)
    .fetch_all(tx.conn())
    .await?;

    Ok(TeacherAttendanceSummary {
        from,
        to,
        instructors,
    })
}

fn teacher_export_table(summary: &TeacherAttendanceSummary) -> crate::reports::ExportTable {
    let rows = summary
        .instructors
        .iter()
        .map(|r| {
            vec![
                r.staff_name.clone(),
                r.role.clone(),
                r.branch_name.clone().unwrap_or_default(),
                r.scheduled_sessions.to_string(),
                r.taught_count.to_string(),
                r.absent_count.to_string(),
                r.unmarked_count.to_string(),
                r.substituted_in_count.to_string(),
                r.distinct_days_taught.to_string(),
                r.leave_days.to_string(),
            ]
        })
        .collect();
    crate::reports::ExportTable {
        sheet_name: "Teacher Attendance",
        headers: vec![
            "instructor",
            "role",
            "branch",
            "scheduled_sessions",
            "taught_sessions",
            "absent_sessions",
            "unmarked_sessions",
            "substituted_in",
            "distinct_days_taught",
            "leave_days",
        ],
        rows,
    }
}

pub async fn export_teacher_summary_csv(
    tx: &mut TenantTx,
    actor: Actor,
    query: TeacherSummaryQuery,
) -> Result<String> {
    let summary = teacher_summary(tx, actor, query).await?;
    teacher_export_table(&summary).to_csv()
}

pub async fn export_teacher_summary_xlsx(
    tx: &mut TenantTx,
    actor: Actor,
    query: TeacherSummaryQuery,
) -> Result<Vec<u8>> {
    let summary = teacher_summary(tx, actor, query).await?;
    teacher_export_table(&summary).to_xlsx()
}

pub async fn list_teacher_leaves(
    tx: &mut TenantTx,
    actor: Actor,
    query: StaffLeaveQuery,
) -> Result<Vec<StaffLeaveItem>> {
    actor.require(Capability::MarkOwnAttendance)?;
    let today = tx.studio_today().await?;
    let (from, to) = resolve_teacher_range(today, query.from, query.to)?;
    let target_staff = if actor.role.can(Capability::MarkAnyAttendance) {
        query.staff_id
    } else {
        if query.staff_id.is_some_and(|sid| sid != actor.staff_id) {
            return Err(Error::Forbidden);
        }
        Some(actor.staff_id)
    };
    let rows = sqlx::query_as::<_, StaffLeaveItem>(
        "SELECT sl.id, sl.staff_id, st.name AS staff_name, sl.leave_date,
                sl.reason, sl.status::text AS status, sl.created_at
           FROM staff_leaves sl
           JOIN staff st ON st.org_id = sl.org_id AND st.id = sl.staff_id
          WHERE sl.leave_date BETWEEN $1 AND $2
            AND ($3::uuid IS NULL OR sl.staff_id = $3)
          ORDER BY sl.leave_date DESC, lower(st.name), sl.id DESC
          LIMIT 200",
    )
    .bind(from)
    .bind(to)
    .bind(target_staff)
    .fetch_all(tx.conn())
    .await?;
    Ok(rows)
}

pub async fn add_teacher_leave(
    tx: &mut TenantTx,
    actor: Actor,
    req: NewStaffLeave,
) -> Result<StaffLeaveItem> {
    actor.require(Capability::MarkOwnAttendance)?;
    let target_staff_id = match req.staff_id {
        Some(sid) if sid != actor.staff_id => {
            if !actor.role.can(Capability::MarkAnyAttendance) {
                return Err(Error::Forbidden);
            }
            sid
        }
        Some(sid) => sid,
        None => actor.staff_id,
    };
    let active: Option<bool> = sqlx::query_scalar("SELECT active FROM staff WHERE id = $1")
        .bind(target_staff_id)
        .fetch_optional(tx.conn())
        .await?;
    if active != Some(true) {
        return Err(Error::Invalid("Choose an active staff member.".into()));
    }
    let reason = validate::optional(req.reason, 200, "Reason")?;

    let leave_id: Uuid = sqlx::query_scalar(
        "INSERT INTO staff_leaves (org_id, staff_id, leave_date, reason)
         VALUES ($1, $2, $3, $4)
         RETURNING id",
    )
    .bind(tx.org_id())
    .bind(target_staff_id)
    .bind(req.leave_date)
    .bind(&reason)
    .fetch_one(tx.conn())
    .await?;

    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "teacher.leave_added".into(),
            entity: "staff_leave".into(),
            entity_id: Some(leave_id),
            detail: json!({
                "staff_id": target_staff_id,
                "leave_date": req.leave_date.to_string(),
            }),
        },
    )
    .await?;

    let item = sqlx::query_as::<_, StaffLeaveItem>(
        "SELECT sl.id, sl.staff_id, st.name AS staff_name, sl.leave_date,
                sl.reason, sl.status::text AS status, sl.created_at
           FROM staff_leaves sl
           JOIN staff st ON st.org_id = sl.org_id AND st.id = sl.staff_id
          WHERE sl.id = $1",
    )
    .bind(leave_id)
    .fetch_one(tx.conn())
    .await?;
    Ok(item)
}

pub async fn delete_teacher_leave(tx: &mut TenantTx, actor: Actor, leave_id: Uuid) -> Result<()> {
    actor.require(Capability::MarkOwnAttendance)?;
    let owner_staff_id: Option<Uuid> =
        sqlx::query_scalar("SELECT staff_id FROM staff_leaves WHERE id = $1")
            .bind(leave_id)
            .fetch_optional(tx.conn())
            .await?;
    let Some(staff_id) = owner_staff_id else {
        return Err(Error::NotFound);
    };
    if staff_id != actor.staff_id && !actor.role.can(Capability::MarkAnyAttendance) {
        return Err(Error::Forbidden);
    }
    sqlx::query("DELETE FROM staff_leaves WHERE id = $1")
        .bind(leave_id)
        .execute(tx.conn())
        .await?;
    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "teacher.leave_deleted".into(),
            entity: "staff_leave".into(),
            entity_id: Some(leave_id),
            detail: json!({ "staff_id": staff_id }),
        },
    )
    .await?;
    Ok(())
}
