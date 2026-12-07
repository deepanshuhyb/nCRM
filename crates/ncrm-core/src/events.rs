//! Studio events & workshops (`studio_events`, `event_registrations`).

use serde::{Deserialize, Serialize};
use serde_json::json;
use time::{Date, OffsetDateTime, Time};
use uuid::Uuid;

use crate::access::{Actor, Capability};
use crate::audit::{self, NewAuditEntry};
use crate::db::TenantTx;
use crate::fees::{self, NewCharge};
use crate::{validate, Error, Result};

time::serde::format_description!(hhmm, Time, "[hour]:[minute]");

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct StudioEvent {
    pub id: Uuid,
    pub branch_id: Uuid,
    pub branch_name: String,
    pub title: String,
    pub description: Option<String>,
    pub event_date: Date,
    #[serde(with = "hhmm")]
    pub starts_at: Time,
    #[serde(with = "hhmm")]
    pub ends_at: Time,
    pub capacity: Option<i32>,
    pub fee_paise: i64,
    pub active: bool,
    pub registered_count: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct EventRegistration {
    pub id: Uuid,
    pub event_id: Uuid,
    pub student_id: Uuid,
    pub student_name: String,
    pub status: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, Serialize)]
pub struct EventDetail {
    #[serde(flatten)]
    pub event: StudioEvent,
    pub registrations: Option<Vec<EventRegistration>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewEvent {
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    pub branch_id: Uuid,
    pub event_date: Date,
    #[serde(with = "hhmm")]
    pub starts_at: Time,
    #[serde(with = "hhmm")]
    pub ends_at: Time,
    #[serde(default)]
    pub capacity: Option<i32>,
    #[serde(default)]
    pub fee_paise: i64,
}

const EVENT_SELECT: &str = "
    SELECT e.id, e.branch_id, br.name AS branch_name, e.title, e.description,
           e.event_date, e.starts_at, e.ends_at, e.capacity, e.fee_paise, e.active,
           (SELECT count(*) FROM event_registrations r
             WHERE r.org_id = e.org_id AND r.event_id = e.id AND r.status <> 'cancelled') AS registered_count,
           e.created_at
      FROM studio_events e
      JOIN branches br ON br.org_id = e.org_id AND br.id = e.branch_id";

pub async fn list(tx: &mut TenantTx, actor: Actor) -> Result<Vec<StudioEvent>> {
    actor.require(Capability::ViewStudio)?;
    let rows = sqlx::query_as::<_, StudioEvent>(sqlx::AssertSqlSafe(format!(
        "{EVENT_SELECT} WHERE e.active ORDER BY e.event_date, e.starts_at, lower(e.title) LIMIT 100"
    )))
    .fetch_all(tx.conn())
    .await?;
    Ok(rows)
}

pub async fn get(tx: &mut TenantTx, actor: Actor, event_id: Uuid) -> Result<EventDetail> {
    actor.require(Capability::ViewStudio)?;
    let event = sqlx::query_as::<_, StudioEvent>(sqlx::AssertSqlSafe(format!(
        "{EVENT_SELECT} WHERE e.id = $1"
    )))
    .bind(event_id)
    .fetch_optional(tx.conn())
    .await?
    .ok_or(Error::NotFound)?;

    let registrations = if actor.role.can(Capability::ManageStudents) {
        let rows = sqlx::query_as::<_, EventRegistration>(
            "SELECT r.id, r.event_id, r.student_id, s.name AS student_name, r.status, r.created_at
               FROM event_registrations r
               JOIN students s ON s.org_id = r.org_id AND s.id = r.student_id
              WHERE r.event_id = $1
              ORDER BY lower(s.name), r.created_at",
        )
        .bind(event_id)
        .fetch_all(tx.conn())
        .await?;
        Some(rows)
    } else {
        None
    };
    Ok(EventDetail {
        event,
        registrations,
    })
}

pub async fn create(tx: &mut TenantTx, actor: Actor, new: NewEvent) -> Result<StudioEvent> {
    actor.require(Capability::ManageClasses)?;
    let title = validate::required(&new.title, 120, "Event title")?;
    let description = validate::optional(new.description, 500, "Description")?;
    if new.ends_at <= new.starts_at {
        return Err(Error::Invalid("End time must be after start time.".into()));
    }
    if let Some(cap) = new.capacity {
        if !(1..=5000).contains(&cap) {
            return Err(Error::Invalid(
                "Capacity must be between 1 and 5,000.".into(),
            ));
        }
    }
    if !(0..=fees::MAX_AMOUNT_PAISE).contains(&new.fee_paise) {
        return Err(Error::Invalid("Fee amount is out of range.".into()));
    }
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO studio_events
            (org_id, branch_id, title, description, event_date, starts_at, ends_at, capacity, fee_paise)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
         RETURNING id",
    )
    .bind(tx.org_id())
    .bind(new.branch_id)
    .bind(&title)
    .bind(&description)
    .bind(new.event_date)
    .bind(new.starts_at)
    .bind(new.ends_at)
    .bind(new.capacity)
    .bind(new.fee_paise)
    .fetch_one(tx.conn())
    .await?;
    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "event.created".into(),
            entity: "studio_event".into(),
            entity_id: Some(id),
            detail: json!({ "title": title, "event_date": new.event_date.to_string() }),
        },
    )
    .await?;
    Ok(get(tx, actor, id).await?.event)
}

pub async fn register(
    tx: &mut TenantTx,
    actor: Actor,
    event_id: Uuid,
    student_id: Uuid,
) -> Result<EventDetail> {
    actor.require(Capability::ManageStudents)?;
    let student_erased: Option<Option<OffsetDateTime>> =
        sqlx::query_scalar("SELECT erased_at FROM students WHERE id = $1")
            .bind(student_id)
            .fetch_optional(tx.conn())
            .await?;
    let Some(erased_at) = student_erased else {
        return Err(Error::NotFound);
    };
    if erased_at.is_some() {
        return Err(Error::Invalid(
            "An erased student cannot be registered for an event.".into(),
        ));
    }
    tx.lock_studio(&format!("event:{event_id}")).await?;
    let ev: Option<(String, Option<i32>, i64, Date, bool)> = sqlx::query_as(
        "SELECT title, capacity, fee_paise, event_date, active FROM studio_events WHERE id = $1 FOR UPDATE",
    )
    .bind(event_id)
    .fetch_optional(tx.conn())
    .await?;
    let Some((title, capacity, fee_paise, event_date, active)) = ev else {
        return Err(Error::NotFound);
    };
    if !active {
        return Err(Error::Invalid("This event is no longer open.".into()));
    }
    if let Some(cap) = capacity {
        let taken: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM event_registrations WHERE event_id = $1 AND status <> 'cancelled'",
        )
        .bind(event_id)
        .fetch_one(tx.conn())
        .await?;
        if taken >= i64::from(cap) {
            return Err(Error::Conflict(format!(
                "{title} is full ({taken} of {cap})."
            )));
        }
    }
    let already: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM event_registrations WHERE event_id = $1 AND student_id = $2)",
    )
    .bind(event_id)
    .bind(student_id)
    .fetch_one(tx.conn())
    .await?;
    if already {
        return Err(Error::Conflict(
            "They're already registered for this event.".into(),
        ));
    }
    let reg_id: Uuid = sqlx::query_scalar(
        "INSERT INTO event_registrations (org_id, event_id, student_id)
         VALUES ($1, $2, $3)
         RETURNING id",
    )
    .bind(tx.org_id())
    .bind(event_id)
    .bind(student_id)
    .fetch_one(tx.conn())
    .await?;
    if fee_paise > 0 {
        let today = tx.studio_today().await?;
        let due_on = event_date.max(today);
        fees::add_charge(
            tx,
            actor,
            student_id,
            NewCharge {
                description: title.chars().take(120).collect(),
                amount_paise: fee_paise,
                due_on: Some(due_on),
            },
        )
        .await?;
    }
    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "event.registered".into(),
            entity: "studio_event".into(),
            entity_id: Some(event_id),
            detail: json!({ "registration_id": reg_id, "student_id": student_id }),
        },
    )
    .await?;
    get(tx, actor, event_id).await
}

pub async fn update_registration(
    tx: &mut TenantTx,
    actor: Actor,
    event_id: Uuid,
    reg_id: Uuid,
    status: &str,
) -> Result<EventDetail> {
    actor.require(Capability::ManageStudents)?;
    if !matches!(status, "registered" | "attended" | "cancelled") {
        return Err(Error::Invalid(
            "Choose registered, attended, or cancelled.".into(),
        ));
    }
    let done =
        sqlx::query("UPDATE event_registrations SET status = $3 WHERE id = $1 AND event_id = $2")
            .bind(reg_id)
            .bind(event_id)
            .bind(status)
            .execute(tx.conn())
            .await?
            .rows_affected();
    if done == 0 {
        return Err(Error::NotFound);
    }
    get(tx, actor, event_id).await
}
