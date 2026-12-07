//! Studio lead capture pipeline: forms, Instagram DMs, Meta lead ads,
//! walk-ins, deduplication, and atomic conversion into Student records.

use serde::{Deserialize, Serialize};
use serde_json::json;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::access::{Actor, Capability};
use crate::audit::{self, NewAuditEntry};
use crate::db::TenantTx;
use crate::students::{self, NewContact, NewStudent, Relation};
use crate::{phone, validate, Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum LeadSource {
    Form,
    Instagram,
    MetaLeadAd,
    Whatsapp,
    WalkIn,
}

impl LeadSource {
    pub fn as_str(self) -> &'static str {
        match self {
            LeadSource::Form => "form",
            LeadSource::Instagram => "instagram",
            LeadSource::MetaLeadAd => "meta_lead_ad",
            LeadSource::Whatsapp => "whatsapp",
            LeadSource::WalkIn => "walk_in",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum LeadStatus {
    New,
    Contacted,
    TrialScheduled,
    Converted,
    Lost,
}

impl LeadStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            LeadStatus::New => "new",
            LeadStatus::Contacted => "contacted",
            LeadStatus::TrialScheduled => "trial_scheduled",
            LeadStatus::Converted => "converted",
            LeadStatus::Lost => "lost",
        }
    }
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct StudioLead {
    pub id: Uuid,
    pub org_id: Uuid,
    pub branch_id: Option<Uuid>,
    pub name: String,
    pub phone: String,
    pub source: LeadSource,
    pub interested_style: Option<String>,
    pub notes: Option<String>,
    pub external_lead_id: Option<String>,
    pub status: LeadStatus,
    pub converted_student_id: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewLead {
    pub name: String,
    pub phone: String,
    pub source: LeadSource,
    #[serde(default)]
    pub interested_style: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub branch_id: Option<Uuid>,
    #[serde(default)]
    pub external_lead_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ConvertLead {
    #[serde(default)]
    pub branch_id: Option<Uuid>,
    #[serde(default)]
    pub joined_on: Option<time::Date>,
}

const LEAD_COLS: &str = "
    id, org_id, branch_id, name, phone, source, interested_style, notes,
    external_lead_id, status, converted_student_id, created_at, updated_at";

pub async fn capture(tx: &mut TenantTx, new: NewLead) -> Result<StudioLead> {
    let name = validate::required(&new.name, 120, "Lead name")?;
    let phone = phone::normalize(&new.phone)?;
    let style = validate::optional(new.interested_style, 80, "Style")?;
    let notes = validate::optional(new.notes, 500, "Notes")?;
    let ext = validate::optional(new.external_lead_id, 120, "External ID")?;

    if let Some(ref ext_id) = ext {
        if let Some(existing) = sqlx::query_as::<_, StudioLead>(sqlx::AssertSqlSafe(format!(
            "SELECT {LEAD_COLS} FROM studio_leads WHERE source = $1 AND external_lead_id = $2"
        )))
        .bind(new.source.as_str())
        .bind(ext_id)
        .fetch_optional(tx.conn())
        .await?
        {
            return Ok(existing);
        }
    }

    let lead = sqlx::query_as::<_, StudioLead>(sqlx::AssertSqlSafe(format!(
        "INSERT INTO studio_leads
            (org_id, branch_id, name, phone, source, interested_style, notes, external_lead_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
         RETURNING {LEAD_COLS}"
    )))
    .bind(tx.org_id())
    .bind(new.branch_id)
    .bind(&name)
    .bind(&phone)
    .bind(new.source.as_str())
    .bind(&style)
    .bind(&notes)
    .bind(&ext)
    .fetch_one(tx.conn())
    .await?;

    crate::integrations::enqueue_webhook(
        tx,
        "lead.created",
        json!({
            "lead_id": lead.id,
            "name": lead.name,
            "source": lead.source,
            "interested_style": lead.interested_style,
        }),
    )
    .await?;

    Ok(lead)
}

pub async fn create(tx: &mut TenantTx, actor: Actor, new: NewLead) -> Result<StudioLead> {
    actor.require(Capability::ManageStudents)?;
    capture(tx, new).await
}

pub async fn list(
    tx: &mut TenantTx,
    actor: Actor,
    status: Option<LeadStatus>,
) -> Result<Vec<StudioLead>> {
    actor.require(Capability::ManageStudents)?;
    let rows = sqlx::query_as::<_, StudioLead>(sqlx::AssertSqlSafe(format!(
        "SELECT {LEAD_COLS} FROM studio_leads
          WHERE ($1::text IS NULL OR status = $1)
          ORDER BY created_at DESC, id DESC
          LIMIT 200"
    )))
    .bind(status.map(|s| s.as_str()))
    .fetch_all(tx.conn())
    .await?;
    Ok(rows)
}

pub async fn update_status(
    tx: &mut TenantTx,
    actor: Actor,
    lead_id: Uuid,
    status: LeadStatus,
    notes: Option<String>,
) -> Result<StudioLead> {
    actor.require(Capability::ManageStudents)?;
    let existing = sqlx::query_as::<_, StudioLead>(sqlx::AssertSqlSafe(format!(
        "SELECT {LEAD_COLS} FROM studio_leads WHERE id = $1 FOR UPDATE"
    )))
    .bind(lead_id)
    .fetch_optional(tx.conn())
    .await?
    .ok_or(Error::NotFound)?;

    if existing.status == LeadStatus::Converted {
        return Err(Error::Conflict(
            "Converted leads cannot change status.".into(),
        ));
    }
    if status == LeadStatus::Converted {
        return Err(Error::Invalid(
            "Use convert to turn a lead into a student.".into(),
        ));
    }
    let clean_notes = match notes {
        Some(n) => validate::optional(Some(n), 500, "Notes")?,
        None => existing.notes,
    };

    let updated = sqlx::query_as::<_, StudioLead>(sqlx::AssertSqlSafe(format!(
        "UPDATE studio_leads
            SET status = $2, notes = $3, updated_at = now()
          WHERE id = $1
          RETURNING {LEAD_COLS}"
    )))
    .bind(lead_id)
    .bind(status.as_str())
    .bind(&clean_notes)
    .fetch_one(tx.conn())
    .await?;
    Ok(updated)
}

pub async fn convert_to_student(
    tx: &mut TenantTx,
    actor: Actor,
    lead_id: Uuid,
    req: ConvertLead,
) -> Result<StudioLead> {
    actor.require(Capability::ManageStudents)?;
    let existing = sqlx::query_as::<_, StudioLead>(sqlx::AssertSqlSafe(format!(
        "SELECT {LEAD_COLS} FROM studio_leads WHERE id = $1 FOR UPDATE"
    )))
    .bind(lead_id)
    .fetch_optional(tx.conn())
    .await?
    .ok_or(Error::NotFound)?;

    if existing.status == LeadStatus::Converted {
        return Err(Error::Conflict(
            "This lead has already been converted to a student.".into(),
        ));
    }

    let branch_id = req.branch_id.or(existing.branch_id);
    let student_id = students::create_via(
        tx,
        actor,
        NewStudent {
            name: existing.name.clone(),
            date_of_birth: None,
            branch_id,
            notes: existing.notes.clone(),
            joined_on: req.joined_on,
            contacts: vec![NewContact {
                name: existing.name.clone(),
                phone: existing.phone.clone(),
                relation: Relation::Myself,
                is_primary: true,
            }],
        },
        "lead",
    )
    .await?;

    let updated = sqlx::query_as::<_, StudioLead>(sqlx::AssertSqlSafe(format!(
        "UPDATE studio_leads
            SET status = 'converted',
                converted_student_id = $2,
                branch_id = coalesce($3, branch_id),
                updated_at = now()
          WHERE id = $1
          RETURNING {LEAD_COLS}"
    )))
    .bind(lead_id)
    .bind(student_id)
    .bind(branch_id)
    .fetch_one(tx.conn())
    .await?;

    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "lead.converted".into(),
            entity: "studio_lead".into(),
            entity_id: Some(lead_id),
            detail: json!({ "student_id": student_id }),
        },
    )
    .await?;

    crate::integrations::enqueue_webhook(
        tx,
        "lead.converted",
        json!({
            "lead_id": lead_id,
            "student_id": student_id,
        }),
    )
    .await?;

    Ok(updated)
}
