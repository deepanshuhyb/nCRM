//! Scheduled breaks for students between two dates.
//!
//! While a student is on a break (`starts_on..=ends_on`), attendance rosters,
//! expected counts, and absence streak alerts skip them on those dates,
//! without taking them out of their classes. Adding a break also tries to
//! promote any waitlisted guests into the newly freed member seat for future
//! sessions during the break.

use serde::{Deserialize, Serialize};
use serde_json::json;
use time::{Date, Duration, OffsetDateTime};
use uuid::Uuid;

use crate::access::{Actor, Capability};
use crate::audit::{self, NewAuditEntry};
use crate::db::TenantTx;
use crate::students::StudentStatus;
use crate::{attendance, validate, Error, Result};

const MAX_BREAK_DAYS: i64 = 366;
const MAX_DAYS_PAST: i64 = 90;
const MAX_DAYS_AHEAD: i64 = 365;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct StudentBreak {
    pub id: Uuid,
    pub student_id: Uuid,
    pub starts_on: Date,
    pub ends_on: Date,
    pub reason: Option<String>,
    pub active_now: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewBreak {
    pub starts_on: Date,
    pub ends_on: Date,
    #[serde(default)]
    pub reason: Option<String>,
}

/// Breaks for one student, newest start date first.
pub async fn list_for_student(
    tx: &mut TenantTx,
    actor: Actor,
    student_id: Uuid,
) -> Result<Vec<StudentBreak>> {
    actor.require(Capability::ManageStudents)?;
    let exists: Option<Uuid> = sqlx::query_scalar("SELECT id FROM students WHERE id = $1")
        .bind(student_id)
        .fetch_optional(tx.conn())
        .await?;
    if exists.is_none() {
        return Err(Error::NotFound);
    }
    let today = tx.studio_today().await?;
    let rows = sqlx::query_as::<_, StudentBreak>(
        "SELECT id, student_id, starts_on, ends_on, reason,
                ($2::date BETWEEN starts_on AND ends_on) AS active_now,
                created_at
           FROM student_breaks
          WHERE student_id = $1
          ORDER BY starts_on DESC, created_at DESC",
    )
    .bind(student_id)
    .bind(today)
    .fetch_all(tx.conn())
    .await?;
    Ok(rows)
}

/// Add a break between two inclusive dates.
pub async fn create(
    tx: &mut TenantTx,
    actor: Actor,
    student_id: Uuid,
    new: NewBreak,
) -> Result<StudentBreak> {
    actor.require(Capability::ManageStudents)?;
    if new.ends_on < new.starts_on {
        return Err(Error::Invalid(
            "The break can't end before it starts.".into(),
        ));
    }
    let span = (new.ends_on - new.starts_on).whole_days();
    if span > MAX_BREAK_DAYS {
        return Err(Error::Invalid(format!(
            "A single break can last at most {MAX_BREAK_DAYS} days."
        )));
    }
    let today = tx.studio_today().await?;
    if new.starts_on < today - Duration::days(MAX_DAYS_PAST)
        || new.ends_on > today + Duration::days(MAX_DAYS_AHEAD)
    {
        return Err(Error::Invalid(
            "Break dates must be within three months ago to a year ahead.".into(),
        ));
    }
    let reason = validate::optional(new.reason, 200, "The reason")?;

    // Global lock order: batches -> sessions -> students.
    let batch_ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT b.id
           FROM enrollments e
           JOIN batches b ON b.org_id = e.org_id AND b.id = e.batch_id
          WHERE e.student_id = $1 AND e.ended_on IS NULL
          ORDER BY b.id
          FOR UPDATE OF b",
    )
    .bind(student_id)
    .fetch_all(tx.conn())
    .await?;

    let status: StudentStatus =
        sqlx::query_scalar("SELECT status FROM students WHERE id = $1 FOR UPDATE")
            .bind(student_id)
            .fetch_one(tx.conn())
            .await?;
    if status == StudentStatus::Left {
        return Err(Error::Invalid(
            "They've left the studio. Set them as active first.".into(),
        ));
    }

    let overlapping: bool = sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT 1 FROM student_breaks
             WHERE student_id = $1
               AND daterange(starts_on, ends_on, '[]') && daterange($2::date, $3::date, '[]')
        )",
    )
    .bind(student_id)
    .bind(new.starts_on)
    .bind(new.ends_on)
    .fetch_one(tx.conn())
    .await?;
    if overlapping {
        return Err(Error::Conflict(
            "They already have a break covering some of those dates.".into(),
        ));
    }

    let row = sqlx::query_as::<_, StudentBreak>(
        "INSERT INTO student_breaks (org_id, student_id, starts_on, ends_on, reason, created_by)
         VALUES ($1, $2, $3, $4, $5, $6)
         RETURNING id, student_id, starts_on, ends_on, reason,
                   ($7::date BETWEEN starts_on AND ends_on) AS active_now,
                   created_at",
    )
    .bind(tx.org_id())
    .bind(student_id)
    .bind(new.starts_on)
    .bind(new.ends_on)
    .bind(&reason)
    .bind(actor.staff_id)
    .bind(today)
    .fetch_one(tx.conn())
    .await?;

    if !batch_ids.is_empty() && new.ends_on >= today {
        let from = new.starts_on.max(today);
        let candidate_sessions: Vec<Uuid> = sqlx::query_scalar(
            "SELECT s.id
               FROM sessions s
              WHERE s.batch_id = ANY($1)
                AND s.status = 'scheduled'
                AND s.on_date BETWEEN $2 AND $3
                AND EXISTS (
                    SELECT 1 FROM session_bookings sb
                     WHERE sb.org_id = s.org_id AND sb.session_id = s.id AND sb.status = 'waitlisted'
                )
              ORDER BY s.on_date, s.starts_at, s.id",
        )
        .bind(&batch_ids)
        .bind(from)
        .bind(new.ends_on)
        .fetch_all(tx.conn())
        .await?;
        for sid in candidate_sessions {
            attendance::promote_waitlist_for_locked_batch(tx, actor, sid).await?;
        }
    }

    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "student.break_added".into(),
            entity: "student".into(),
            entity_id: Some(student_id),
            detail: json!({
                "break_id": row.id,
                "starts_on": row.starts_on.to_string(),
                "ends_on": row.ends_on.to_string(),
            }),
        },
    )
    .await?;
    Ok(row)
}

/// Cancel an upcoming break or end an active break from yesterday on.
pub async fn remove(tx: &mut TenantTx, actor: Actor, id: Uuid) -> Result<()> {
    actor.require(Capability::ManageStudents)?;
    let (student_id, starts_on, ends_on): (Uuid, Date, Date) =
        sqlx::query_as("SELECT student_id, starts_on, ends_on FROM student_breaks WHERE id = $1")
            .bind(id)
            .fetch_one(tx.conn())
            .await?;
    let _: Uuid = sqlx::query_scalar("SELECT id FROM students WHERE id = $1 FOR UPDATE")
        .bind(student_id)
        .fetch_one(tx.conn())
        .await?;
    let today = tx.studio_today().await?;
    if ends_on < today {
        return Err(Error::Invalid(
            "Finished breaks are kept for attendance history.".into(),
        ));
    }
    if starts_on >= today {
        sqlx::query("DELETE FROM student_breaks WHERE id = $1")
            .bind(id)
            .execute(tx.conn())
            .await?;
    } else {
        sqlx::query("UPDATE student_breaks SET ends_on = $2 WHERE id = $1")
            .bind(id)
            .bind(today - Duration::days(1))
            .execute(tx.conn())
            .await?;
    }
    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "student.break_removed".into(),
            entity: "student".into(),
            entity_id: Some(student_id),
            detail: json!({ "break_id": id }),
        },
    )
    .await?;
    Ok(())
}
