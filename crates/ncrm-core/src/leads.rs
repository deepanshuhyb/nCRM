//! Studio lead capture pipeline: forms, Instagram DMs, Meta lead ads,
//! WhatsApp auto-leads, inbound Email-to-Lead, phone/walk-ins, deduplication,
//! exports, and atomic conversion into Student records.

use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use crate::access::{Actor, Capability};
use crate::audit::{self, NewAuditEntry};
use crate::db::TenantTx;
use crate::orgs;
use crate::reports::ExportTable;
use crate::students::{self, NewContact, NewStudent, Relation};
use crate::{phone, validate, Error, Result};

const MAX_REVENUE_PAISE: i64 = 1_000_000_000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum LeadSource {
    Form,
    Instagram,
    MetaLeadAd,
    Whatsapp,
    #[default]
    WalkIn,
    Call,
    Email,
}

impl LeadSource {
    pub fn as_str(self) -> &'static str {
        match self {
            LeadSource::Form => "form",
            LeadSource::Instagram => "instagram",
            LeadSource::MetaLeadAd => "meta_lead_ad",
            LeadSource::Whatsapp => "whatsapp",
            LeadSource::WalkIn => "walk_in",
            LeadSource::Call => "call",
            LeadSource::Email => "email",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum LeadStatus {
    #[default]
    New,
    #[serde(alias = "contacted")]
    Qualified,
    #[serde(alias = "trial_scheduled")]
    TrialBooked,
    TrialAttended,
    FollowUp,
    Converted,
    Lost,
}

impl LeadStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            LeadStatus::New => "new",
            LeadStatus::Qualified => "qualified",
            LeadStatus::TrialBooked => "trial_booked",
            LeadStatus::TrialAttended => "trial_attended",
            LeadStatus::FollowUp => "follow_up",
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
    pub opportunity_name: Option<String>,
    pub phone: Option<String>,
    pub email: Option<String>,
    pub expected_revenue_paise: Option<i64>,
    pub priority: i16,
    pub society: Option<String>,
    pub source: LeadSource,
    pub source_tag: Option<String>,
    pub interested_style: Option<String>,
    pub notes: Option<String>,
    pub external_lead_id: Option<String>,
    pub ig_user_id: Option<String>,
    pub do_not_call: bool,
    pub status: LeadStatus,
    pub trial_session_id: Option<Uuid>,
    pub trial_outcome: Option<String>,
    pub trial_session_date: Option<Date>,
    pub trial_starts_at: Option<String>,
    pub trial_class_name: Option<String>,
    pub converted_student_id: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub converted_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct NewLead {
    pub name: String,
    #[serde(default)]
    pub phone: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub opportunity_name: Option<String>,
    #[serde(default)]
    pub expected_revenue_paise: Option<i64>,
    #[serde(default)]
    pub priority: Option<i16>,
    #[serde(default)]
    pub society: Option<String>,
    #[serde(default)]
    pub source: LeadSource,
    #[serde(default)]
    pub source_tag: Option<String>,
    #[serde(default)]
    pub interested_style: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub branch_id: Option<Uuid>,
    #[serde(default)]
    pub external_lead_id: Option<String>,
    #[serde(default)]
    pub ig_user_id: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ConvertLead {
    #[serde(default)]
    pub branch_id: Option<Uuid>,
    #[serde(default)]
    pub joined_on: Option<time::Date>,
    /// Required only when converting an email-only / phone-less lead.
    #[serde(default)]
    pub phone: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct InboundEmailPayload {
    pub to: String,
    pub from: String,
    #[serde(default)]
    pub from_name: Option<String>,
    #[serde(default)]
    pub subject: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub message_id: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PatchLead {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub opportunity_name: Option<String>,
    #[serde(default)]
    pub phone: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub expected_revenue_paise: Option<i64>,
    #[serde(default)]
    pub clear_expected_revenue: bool,
    #[serde(default)]
    pub priority: Option<i16>,
    #[serde(default)]
    pub society: Option<String>,
    #[serde(default)]
    pub source_tag: Option<String>,
    #[serde(default)]
    pub interested_style: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub branch_id: Option<Uuid>,
    #[serde(default)]
    pub clear_branch: bool,
    #[serde(default)]
    pub status: Option<LeadStatus>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AnalyticsQuery {
    #[serde(default)]
    pub from: Option<Date>,
    #[serde(default)]
    pub to: Option<Date>,
    #[serde(default)]
    pub branch_id: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize)]
pub struct StageMetric {
    pub status: LeadStatus,
    pub label: &'static str,
    pub count: i64,
    pub expected_revenue_paise: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SourceMetric {
    pub source: LeadSource,
    pub count: i64,
    pub converted_count: i64,
    pub expected_revenue_paise: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LeadAnalytics {
    pub from: Date,
    pub to: Date,
    pub total_leads: i64,
    pub open_leads: i64,
    pub converted_leads: i64,
    pub lost_leads: i64,
    pub conversion_rate_percent: f64,
    pub total_open_pipeline_paise: Option<i64>,
    pub won_revenue_paise: Option<i64>,
    pub stages: Vec<StageMetric>,
    pub sources: Vec<SourceMetric>,
}

const LEAD_SELECT: &str = "
    SELECT l.id, l.org_id, l.branch_id, l.name, l.opportunity_name, l.phone, l.email,
           l.expected_revenue_paise, l.priority, l.society, l.source, l.source_tag,
           l.interested_style, l.notes, l.external_lead_id, l.ig_user_id, l.do_not_call, l.status, l.trial_session_id,
           l.trial_outcome,
           ts.on_date AS trial_session_date,
           to_char(ts.starts_at, 'HH24:MI') AS trial_starts_at,
           tb.name AS trial_class_name,
           l.converted_student_id, l.converted_at, l.created_at, l.updated_at
      FROM studio_leads l
      LEFT JOIN sessions ts ON ts.org_id = l.org_id AND ts.id = l.trial_session_id
      LEFT JOIN batches tb ON tb.org_id = ts.org_id AND tb.id = ts.batch_id";

async fn fetch_by_id(tx: &mut TenantTx, id: Uuid) -> Result<StudioLead> {
    sqlx::query_as::<_, StudioLead>(sqlx::AssertSqlSafe(format!(
        "{LEAD_SELECT} WHERE l.id = $1"
    )))
    .bind(id)
    .fetch_optional(tx.conn())
    .await?
    .ok_or(Error::NotFound)
}

async fn ensure_branch_belongs_here(tx: &mut TenantTx, branch_id: Option<Uuid>) -> Result<()> {
    if let Some(bid) = branch_id {
        let valid: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM branches WHERE id = $1 AND active)")
                .bind(bid)
                .fetch_one(tx.conn())
                .await?;
        if !valid {
            return Err(Error::Invalid("Choose one of your open branches.".into()));
        }
    }
    Ok(())
}

fn check_priority_and_revenue(
    priority: Option<i16>,
    expected_revenue_paise: Option<i64>,
) -> Result<(i16, Option<i64>)> {
    let pri = priority.unwrap_or(2);
    if !(1..=5).contains(&pri) {
        return Err(Error::Invalid(
            "Priority rating must be between 1 and 5.".into(),
        ));
    }
    if let Some(rev) = expected_revenue_paise {
        if !(0..=MAX_REVENUE_PAISE).contains(&rev) {
            return Err(Error::Invalid(
                "Expected revenue must be 0 or higher.".into(),
            ));
        }
    }
    Ok((pri, expected_revenue_paise))
}

pub async fn capture(tx: &mut TenantTx, new: NewLead) -> Result<StudioLead> {
    let name = validate::required(&new.name, 120, "Lead name")?;
    let phone = match new
        .phone
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        Some(p) => Some(phone::normalize(p)?),
        None => None,
    };
    let email = validate::optional_email(new.email)?;
    let opportunity_name = validate::optional(new.opportunity_name, 120, "Opportunity name")?;
    let society = validate::optional(new.society, 120, "Residential society")?;
    let source_tag = validate::optional(new.source_tag, 80, "Source tag")?;
    let style = validate::optional(new.interested_style, 80, "Style")?;
    let notes = validate::optional(new.notes, 500, "Notes")?;
    let ext = validate::optional(new.external_lead_id, 120, "External ID")?;
    let ig_user_id = validate::optional(new.ig_user_id, 128, "Instagram User ID")?;
    let (priority, expected_revenue_paise) =
        check_priority_and_revenue(new.priority, new.expected_revenue_paise)?;

    if phone.is_none() && email.is_none() && ext.is_none() && ig_user_id.is_none() {
        return Err(Error::Invalid(
            "Enter a mobile number or an email address.".into(),
        ));
    }
    ensure_branch_belongs_here(tx, new.branch_id).await?;

    if let Some(ref ext_id) = ext {
        if let Some(existing) = sqlx::query_as::<_, StudioLead>(sqlx::AssertSqlSafe(format!(
            "{LEAD_SELECT} WHERE l.source = $1 AND l.external_lead_id = $2"
        )))
        .bind(new.source.as_str())
        .bind(ext_id)
        .fetch_optional(tx.conn())
        .await?
        {
            return Ok(existing);
        }
    }

    let lead_id: Uuid = sqlx::query_scalar(
        "INSERT INTO studio_leads
            (org_id, branch_id, name, opportunity_name, phone, email,
             expected_revenue_paise, priority, society, source, source_tag,
             interested_style, notes, external_lead_id, ig_user_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)
         RETURNING id",
    )
    .bind(tx.org_id())
    .bind(new.branch_id)
    .bind(&name)
    .bind(&opportunity_name)
    .bind(&phone)
    .bind(&email)
    .bind(expected_revenue_paise)
    .bind(priority)
    .bind(&society)
    .bind(new.source.as_str())
    .bind(&source_tag)
    .bind(&style)
    .bind(&notes)
    .bind(&ext)
    .bind(&ig_user_id)
    .fetch_one(tx.conn())
    .await?;
    let lead = fetch_by_id(tx, lead_id).await?;

    crate::integrations::enqueue_webhook(
        tx,
        "lead.created",
        json!({
            "lead_id": lead.id,
            "name": lead.name,
            "opportunity_name": lead.opportunity_name,
            "source": lead.source,
            "source_tag": lead.source_tag,
            "interested_style": lead.interested_style,
            "priority": lead.priority,
        }),
    )
    .await?;

    Ok(lead)
}

/// Auto-capture or look up a non-lost lead for an inbound Instagram DM sender.
pub async fn ensure_from_inbound_instagram(
    tx: &mut TenantTx,
    ig_user_id: &str,
    handle_or_name: Option<&str>,
    text: &str,
) -> Result<Option<StudioLead>> {
    let clean_ig = validate::required(ig_user_id, 128, "Instagram User ID")?;
    if let Some(existing) = sqlx::query_as::<_, StudioLead>(sqlx::AssertSqlSafe(format!(
        "{LEAD_SELECT} WHERE l.ig_user_id = $1 AND l.status <> 'lost' ORDER BY l.created_at DESC LIMIT 1"
    )))
    .bind(&clean_ig)
    .fetch_optional(tx.conn())
    .await?
    {
        return Ok(Some(existing));
    }

    let clean_name = handle_or_name
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(|n| n.chars().take(120).collect::<String>())
        .unwrap_or_else(|| "Instagram DM Inquiry".to_string());
    let note = validate::optional(Some(text.chars().take(500).collect()), 500, "Notes")?;
    let lead = capture(
        tx,
        NewLead {
            name: clean_name,
            phone: None,
            source: LeadSource::Instagram,
            source_tag: Some("Instagram DM".into()),
            notes: note,
            external_lead_id: Some(format!("ig:{clean_ig}")),
            ig_user_id: Some(clean_ig),
            ..Default::default()
        },
    )
    .await?;
    Ok(Some(lead))
}

/// Auto-capture an inbound WhatsApp sender as a New Enquiry if they are neither
/// an existing studio contact nor an active/open lead. Safe to call repeatedly.
pub async fn ensure_from_inbound_whatsapp(
    tx: &mut TenantTx,
    from_phone: &str,
    profile_name: Option<&str>,
    text: &str,
) -> Result<Option<StudioLead>> {
    let phone = phone::normalize(from_phone)?;
    let is_contact: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM contacts WHERE phone = $1)")
            .bind(&phone)
            .fetch_one(tx.conn())
            .await?;
    if is_contact {
        return Ok(None);
    }
    let has_open_lead: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM studio_leads WHERE phone = $1 AND status <> 'lost')",
    )
    .bind(&phone)
    .fetch_one(tx.conn())
    .await?;
    if has_open_lead {
        return Ok(None);
    }
    let clean_name = profile_name
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(|n| n.chars().take(120).collect::<String>())
        .unwrap_or_else(|| "WhatsApp Inquiry".to_string());
    let note = validate::optional(Some(text.chars().take(500).collect()), 500, "Notes")?;
    let lead = capture(
        tx,
        NewLead {
            name: clean_name,
            phone: Some(phone),
            source: LeadSource::Whatsapp,
            source_tag: Some("WhatsApp Inbound".into()),
            notes: note,
            ..Default::default()
        },
    )
    .await?;
    Ok(Some(lead))
}

fn extract_email_parts(raw: &str) -> (Option<String>, Option<String>) {
    let trimmed = raw.trim();
    if let (Some(lt), Some(gt)) = (trimmed.rfind('<'), trimmed.rfind('>')) {
        if gt > lt + 1 {
            let name_part = trimmed[..lt].trim().trim_matches('"').trim();
            let addr_part = trimmed[lt + 1..gt].trim();
            let name = (!name_part.is_empty()).then(|| name_part.chars().take(120).collect());
            let addr = validate::optional_email(Some(addr_part.to_string()))
                .ok()
                .flatten();
            return (name, addr);
        }
    }
    let addr = validate::optional_email(Some(trimmed.to_string()))
        .ok()
        .flatten();
    (None, addr)
}

fn extract_phone_from_text(text: &str) -> Option<String> {
    let mut run = String::new();
    let flush = |cand: &str| -> Option<String> {
        let digits: String = cand.chars().filter(|c| c.is_ascii_digit()).collect();
        if digits.len() >= 10 {
            if let Ok(norm) = phone::normalize(cand) {
                return Some(norm);
            }
        }
        None
    };
    for ch in text.chars() {
        if ch.is_ascii_digit() || ch == '+' || ch == '-' || ch == ' ' {
            run.push(ch);
        } else {
            if let Some(p) = flush(&run) {
                return Some(p);
            }
            run.clear();
        }
    }
    flush(&run)
}

/// Receive an inbound email (e.g. forwarded from `info@...`), resolve its studio,
/// deduplicate on RFC `Message-ID`, and create a `New Enquiry` lead.
pub async fn receive_inbound_email(
    pool: &PgPool,
    payload: InboundEmailPayload,
) -> Result<Option<StudioLead>> {
    let Some(org_id) = orgs::studio_for_inbound_email(pool, &payload.to).await? else {
        return Ok(None);
    };
    let (parsed_name, from_email) = extract_email_parts(&payload.from);
    let Some(from_email) = from_email else {
        return Err(Error::Invalid(
            "Inbound email sender address is invalid.".into(),
        ));
    };

    let msg_id = match payload
        .message_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(id) => id.chars().take(255).collect::<String>(),
        None => {
            let mut h = Sha256::new();
            h.update(payload.to.as_bytes());
            h.update(b"|");
            h.update(from_email.as_bytes());
            h.update(b"|");
            h.update(payload.subject.as_deref().unwrap_or("").as_bytes());
            h.update(b"|");
            h.update(payload.text.as_deref().unwrap_or("").as_bytes());
            let digest = h.finalize();
            format!(
                "hash:{}",
                digest
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>()
            )
        }
    };

    let mut tx = TenantTx::begin(pool, org_id).await?;
    let inserted = sqlx::query(
        "INSERT INTO inbound_email_events (org_id, message_id)
         VALUES ($1, $2)
         ON CONFLICT (org_id, message_id) DO NOTHING",
    )
    .bind(org_id)
    .bind(&msg_id)
    .execute(tx.conn())
    .await?
    .rows_affected();
    if inserted == 0 {
        tx.commit().await?;
        return Ok(None);
    }

    let lead_name = payload
        .from_name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(|n| n.chars().take(120).collect::<String>())
        .or(parsed_name)
        .unwrap_or_else(|| {
            from_email
                .split('@')
                .next()
                .unwrap_or("Email Lead")
                .chars()
                .take(120)
                .collect()
        });
    let opportunity = payload
        .subject
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(120).collect::<String>());
    let text_body = payload.text.as_deref().unwrap_or("");
    let extracted_phone = extract_phone_from_text(text_body)
        .or_else(|| payload.subject.as_deref().and_then(extract_phone_from_text));
    let note = if !text_body.trim().is_empty() {
        Some(text_body.trim().chars().take(500).collect::<String>())
    } else {
        None
    };

    let lead = capture(
        &mut tx,
        NewLead {
            name: lead_name,
            phone: extracted_phone,
            email: Some(from_email),
            opportunity_name: opportunity,
            source: LeadSource::Email,
            source_tag: Some("Email-to-Lead".into()),
            notes: note,
            external_lead_id: Some(msg_id.chars().take(120).collect()),
            ..Default::default()
        },
    )
    .await?;
    tx.commit().await?;
    Ok(Some(lead))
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
        "{LEAD_SELECT}
          WHERE ($1::text IS NULL OR l.status = $1)
          ORDER BY l.created_at DESC, l.id DESC
          LIMIT 500"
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
    move_stage(tx, actor, lead_id, status, notes).await
}

pub async fn move_stage(
    tx: &mut TenantTx,
    actor: Actor,
    lead_id: Uuid,
    status: LeadStatus,
    notes: Option<String>,
) -> Result<StudioLead> {
    actor.require(Capability::ManageStudents)?;
    let existing = sqlx::query_as::<_, (LeadStatus, Option<String>)>(
        "SELECT status, notes FROM studio_leads WHERE id = $1 FOR UPDATE",
    )
    .bind(lead_id)
    .fetch_optional(tx.conn())
    .await?
    .ok_or(Error::NotFound)?;

    if existing.0 == LeadStatus::Converted {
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
        None => existing.1,
    };

    sqlx::query(
        "UPDATE studio_leads
            SET status = $2, notes = $3, updated_at = now()
          WHERE id = $1",
    )
    .bind(lead_id)
    .bind(status.as_str())
    .bind(&clean_notes)
    .execute(tx.conn())
    .await?;

    if existing.0 != status {
        audit::record(
            tx,
            NewAuditEntry {
                actor_staff_id: Some(actor.staff_id),
                action: "lead.stage_changed".into(),
                entity: "studio_lead".into(),
                entity_id: Some(lead_id),
                detail: json!({
                    "from": existing.0.as_str(),
                    "to": status.as_str(),
                }),
            },
        )
        .await?;
    }

    fetch_by_id(tx, lead_id).await
}

pub async fn patch(
    tx: &mut TenantTx,
    actor: Actor,
    lead_id: Uuid,
    edit: PatchLead,
) -> Result<StudioLead> {
    actor.require(Capability::ManageStudents)?;
    let existing = fetch_for_update(tx, lead_id).await?;

    if let Some(next_status) = edit.status {
        if next_status == LeadStatus::Converted && existing.status != LeadStatus::Converted {
            return Err(Error::Invalid(
                "Use convert to turn a lead into a student.".into(),
            ));
        }
        if existing.status == LeadStatus::Converted && next_status != LeadStatus::Converted {
            return Err(Error::Conflict(
                "Converted leads cannot change status.".into(),
            ));
        }
    }

    let name = match edit.name {
        Some(n) => validate::required(&n, 120, "Lead name")?,
        None => existing.name,
    };
    let phone = match edit.phone {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(phone::normalize(trimmed)?)
            }
        }
        None => existing.phone,
    };
    let email = match edit.email {
        Some(raw) => validate::optional_email(Some(raw))?,
        None => existing.email,
    };
    if phone.is_none() && email.is_none() && existing.external_lead_id.is_none() {
        return Err(Error::Invalid(
            "Keep either a mobile number or an email address on this lead.".into(),
        ));
    }

    let branch_id = if edit.clear_branch {
        None
    } else if let Some(bid) = edit.branch_id {
        ensure_branch_belongs_here(tx, Some(bid)).await?;
        Some(bid)
    } else {
        existing.branch_id
    };

    let opportunity_name = match edit.opportunity_name {
        Some(v) => validate::optional(Some(v), 120, "Opportunity name")?,
        None => existing.opportunity_name,
    };
    let society = match edit.society {
        Some(v) => validate::optional(Some(v), 120, "Residential society")?,
        None => existing.society,
    };
    let source_tag = match edit.source_tag {
        Some(v) => validate::optional(Some(v), 80, "Source tag")?,
        None => existing.source_tag,
    };
    let interested_style = match edit.interested_style {
        Some(v) => validate::optional(Some(v), 80, "Style")?,
        None => existing.interested_style,
    };
    let notes = match edit.notes {
        Some(v) => validate::optional(Some(v), 500, "Notes")?,
        None => existing.notes,
    };

    let (priority, _) = check_priority_and_revenue(
        Some(edit.priority.unwrap_or(existing.priority)),
        edit.expected_revenue_paise
            .or(existing.expected_revenue_paise),
    )?;
    let expected_revenue_paise = if edit.clear_expected_revenue {
        None
    } else if edit.expected_revenue_paise.is_some() {
        edit.expected_revenue_paise
    } else {
        existing.expected_revenue_paise
    };
    let status = edit.status.unwrap_or(existing.status);

    sqlx::query(
        "UPDATE studio_leads
            SET name = $2,
                opportunity_name = $3,
                phone = $4,
                email = $5,
                expected_revenue_paise = $6,
                priority = $7,
                society = $8,
                source_tag = $9,
                interested_style = $10,
                notes = $11,
                branch_id = $12,
                status = $13,
                updated_at = now()
          WHERE id = $1",
    )
    .bind(lead_id)
    .bind(&name)
    .bind(&opportunity_name)
    .bind(&phone)
    .bind(&email)
    .bind(expected_revenue_paise)
    .bind(priority)
    .bind(&society)
    .bind(&source_tag)
    .bind(&interested_style)
    .bind(&notes)
    .bind(branch_id)
    .bind(status.as_str())
    .execute(tx.conn())
    .await?;

    if existing.status != status {
        audit::record(
            tx,
            NewAuditEntry {
                actor_staff_id: Some(actor.staff_id),
                action: "lead.stage_changed".into(),
                entity: "studio_lead".into(),
                entity_id: Some(lead_id),
                detail: json!({
                    "from": existing.status.as_str(),
                    "to": status.as_str(),
                }),
            },
        )
        .await?;
    }

    fetch_by_id(tx, lead_id).await
}

/// Book a prospective student onto a studio session for a trial class,
/// enforcing global lock ordering (`batches -> sessions -> studio_leads`) and
/// class capacity limits.
pub async fn book_trial(
    tx: &mut TenantTx,
    actor: Actor,
    lead_id: Uuid,
    session_id: Uuid,
    notes: Option<String>,
) -> Result<StudioLead> {
    actor.require(Capability::ManageStudents)?;
    let (session, batch_active) =
        crate::attendance::session_summary_for_trial(tx, session_id).await?;
    let existing = fetch_for_update(tx, lead_id).await?;

    if existing.status == LeadStatus::Converted {
        return Err(Error::Conflict(
            "This lead has already been converted to a student.".into(),
        ));
    }
    if existing.status == LeadStatus::Lost {
        return Err(Error::Invalid(
            "Reopen a lost lead before booking a trial class.".into(),
        ));
    }
    if !batch_active {
        return Err(Error::Invalid(
            "This class is archived. Reopen it first.".into(),
        ));
    }
    if session.status == crate::attendance::SessionStatus::Cancelled {
        return Err(Error::Invalid(
            "This class was cancelled. Pick another meeting.".into(),
        ));
    }
    let today = tx.studio_today().await?;
    if session.on_date < today {
        return Err(Error::Invalid(
            "Trials can only be booked for today or an upcoming class.".into(),
        ));
    }

    let (members, drop_ins) =
        crate::attendance::occupancy(tx, session_id, session.batch_id, session.on_date).await?;
    let trials: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM studio_leads
          WHERE trial_session_id = $1 AND status = 'trial_booked' AND id <> $2",
    )
    .bind(session_id)
    .bind(lead_id)
    .fetch_one(tx.conn())
    .await?;

    if session
        .capacity
        .is_some_and(|c| members + drop_ins + trials >= i64::from(c))
    {
        return Err(Error::Conflict(
            "This class is full. Choose another session for this trial.".into(),
        ));
    }

    let clean_notes = match notes {
        Some(n) => validate::optional(Some(n), 500, "Notes")?,
        None => existing.notes,
    };

    sqlx::query(
        "UPDATE studio_leads
            SET status = 'trial_booked',
                trial_session_id = $2,
                trial_outcome = 'pending',
                notes = $3,
                updated_at = now()
          WHERE id = $1",
    )
    .bind(lead_id)
    .bind(session_id)
    .bind(&clean_notes)
    .execute(tx.conn())
    .await?;

    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "lead.trial_booked".into(),
            entity: "studio_lead".into(),
            entity_id: Some(lead_id),
            detail: json!({
                "session_id": session_id,
                "on_date": session.on_date.to_string(),
            }),
        },
    )
    .await?;

    fetch_by_id(tx, lead_id).await
}

pub async fn analytics(
    tx: &mut TenantTx,
    actor: Actor,
    query: AnalyticsQuery,
) -> Result<LeadAnalytics> {
    actor.require(Capability::ManageStudents)?;
    let today = tx.studio_today().await?;
    let from = query
        .from
        .unwrap_or_else(|| today - time::Duration::days(90));
    let to = query.to.unwrap_or(today);
    if from > to {
        return Err(Error::Invalid(
            "Analytics start date must be on or before end date.".into(),
        ));
    }
    if let Some(bid) = query.branch_id {
        ensure_branch_belongs_here(tx, Some(bid)).await?;
    }

    let show_revenue = actor.role.can(Capability::ViewFinancials);
    let tz: String = sqlx::query_scalar("SELECT timezone FROM organizations WHERE id = $1")
        .bind(tx.org_id())
        .fetch_one(tx.conn())
        .await?;

    #[derive(sqlx::FromRow)]
    struct StageRow {
        status: LeadStatus,
        cnt: i64,
        rev: i64,
    }
    let stage_rows = sqlx::query_as::<_, StageRow>(
        "SELECT status, count(*) AS cnt, coalesce(sum(expected_revenue_paise), 0)::bigint AS rev
           FROM studio_leads
          WHERE ((created_at AT TIME ZONE $1)::date BETWEEN $2 AND $3)
            AND ($4::uuid IS NULL OR branch_id = $4)
          GROUP BY status",
    )
    .bind(&tz)
    .bind(from)
    .bind(to)
    .bind(query.branch_id)
    .fetch_all(tx.conn())
    .await?;

    #[derive(sqlx::FromRow)]
    struct SourceRow {
        source: LeadSource,
        cnt: i64,
        conv_cnt: i64,
        rev: i64,
    }
    let source_rows = sqlx::query_as::<_, SourceRow>(
        "SELECT source,
                count(*) AS cnt,
                count(*) FILTER (WHERE status = 'converted') AS conv_cnt,
                coalesce(sum(expected_revenue_paise), 0)::bigint AS rev
           FROM studio_leads
          WHERE ((created_at AT TIME ZONE $1)::date BETWEEN $2 AND $3)
            AND ($4::uuid IS NULL OR branch_id = $4)
          GROUP BY source
          ORDER BY cnt DESC, source",
    )
    .bind(&tz)
    .bind(from)
    .bind(to)
    .bind(query.branch_id)
    .fetch_all(tx.conn())
    .await?;

    let ordered_stages = [
        (LeadStatus::New, "New Enquiry"),
        (LeadStatus::Qualified, "Qualified"),
        (LeadStatus::TrialBooked, "TRIAL BOOKED"),
        (LeadStatus::TrialAttended, "Trial Attended"),
        (LeadStatus::FollowUp, "Follow Up"),
        (LeadStatus::Converted, "Admission Confirmed"),
        (LeadStatus::Lost, "LOST"),
    ];

    let mut total_leads = 0i64;
    let mut open_leads = 0i64;
    let mut converted_leads = 0i64;
    let mut lost_leads = 0i64;
    let mut open_rev = 0i64;
    let mut won_rev = 0i64;

    let mut stages = Vec::with_capacity(ordered_stages.len());
    for (status, label) in ordered_stages {
        let row = stage_rows.iter().find(|r| r.status == status);
        let count = row.map_or(0, |r| r.cnt);
        let rev = row.map_or(0, |r| r.rev);
        total_leads += count;
        match status {
            LeadStatus::Converted => {
                converted_leads += count;
                won_rev += rev;
            }
            LeadStatus::Lost => {
                lost_leads += count;
            }
            _ => {
                open_leads += count;
                open_rev += rev;
            }
        }
        stages.push(StageMetric {
            status,
            label,
            count,
            expected_revenue_paise: show_revenue.then_some(rev),
        });
    }

    let conversion_rate_percent = if total_leads > 0 {
        ((converted_leads as f64 / total_leads as f64) * 1000.0).round() / 10.0
    } else {
        0.0
    };

    let sources = source_rows
        .into_iter()
        .map(|r| SourceMetric {
            source: r.source,
            count: r.cnt,
            converted_count: r.conv_cnt,
            expected_revenue_paise: show_revenue.then_some(r.rev),
        })
        .collect();

    Ok(LeadAnalytics {
        from,
        to,
        total_leads,
        open_leads,
        converted_leads,
        lost_leads,
        conversion_rate_percent,
        total_open_pipeline_paise: show_revenue.then_some(open_rev),
        won_revenue_paise: show_revenue.then_some(won_rev),
        stages,
        sources,
    })
}

async fn fetch_for_update(tx: &mut TenantTx, lead_id: Uuid) -> Result<StudioLead> {
    let locked_id: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM studio_leads WHERE id = $1 FOR UPDATE")
            .bind(lead_id)
            .fetch_optional(tx.conn())
            .await?;
    let Some(id) = locked_id else {
        return Err(Error::NotFound);
    };
    fetch_by_id(tx, id).await
}

pub async fn convert_to_student(
    tx: &mut TenantTx,
    actor: Actor,
    lead_id: Uuid,
    req: ConvertLead,
) -> Result<StudioLead> {
    actor.require(Capability::ManageStudents)?;
    let existing = fetch_for_update(tx, lead_id).await?;

    if existing.status == LeadStatus::Converted {
        return Err(Error::Conflict(
            "This lead has already been converted to a student.".into(),
        ));
    }

    let phone = match req.phone.or(existing.phone.clone()) {
        Some(p) if !p.trim().is_empty() => phone::normalize(&p)?,
        _ => {
            return Err(Error::Invalid(
                "Enter a mobile number before converting this lead to a student.".into(),
            ))
        }
    };

    let branch_id = req.branch_id.or(existing.branch_id);
    let student_id = students::create_via(
        tx,
        actor,
        NewStudent {
            name: existing.name.clone(),
            email: existing.email.clone(),
            society: existing.society.clone(),
            date_of_birth: None,
            branch_id,
            notes: existing.notes.clone(),
            joined_on: req.joined_on,
            contacts: vec![NewContact {
                name: existing.name.clone(),
                phone: phone.clone(),
                relation: Relation::Myself,
                is_primary: true,
            }],
        },
        "lead",
    )
    .await?;

    sqlx::query(
        "UPDATE studio_leads
            SET status = 'converted',
                phone = coalesce(phone, $4),
                converted_student_id = $2,
                converted_at = now(),
                branch_id = coalesce($3, branch_id),
                updated_at = now()
          WHERE id = $1",
    )
    .bind(lead_id)
    .bind(student_id)
    .bind(branch_id)
    .bind(&phone)
    .execute(tx.conn())
    .await?;
    let updated = fetch_by_id(tx, lead_id).await?;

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

async fn build_export_table(
    tx: &mut TenantTx,
    actor: Actor,
    status: Option<LeadStatus>,
    branch_id: Option<Uuid>,
) -> Result<ExportTable> {
    actor.require(Capability::ManageStudents)?;
    #[derive(sqlx::FromRow)]
    struct LeadExportRow {
        id: Uuid,
        name: String,
        opportunity_name: Option<String>,
        phone: Option<String>,
        email: Option<String>,
        society: Option<String>,
        branch_name: Option<String>,
        source: String,
        source_tag: Option<String>,
        interested_style: Option<String>,
        expected_revenue_paise: Option<i64>,
        priority: i16,
        status: String,
        notes: Option<String>,
        created_at: OffsetDateTime,
    }
    let rows = sqlx::query_as::<_, LeadExportRow>(
        "SELECT l.id, l.name, l.opportunity_name, l.phone, l.email, l.society,
                b.name AS branch_name, l.source, l.source_tag, l.interested_style,
                l.expected_revenue_paise, l.priority, l.status, l.notes, l.created_at
           FROM studio_leads l
           LEFT JOIN branches b ON b.org_id = l.org_id AND b.id = l.branch_id
          WHERE ($1::text IS NULL OR l.status = $1)
            AND ($2::uuid IS NULL OR l.branch_id = $2)
          ORDER BY l.created_at DESC, l.id DESC
          LIMIT 20000",
    )
    .bind(status.map(|s| s.as_str()))
    .bind(branch_id)
    .fetch_all(tx.conn())
    .await?;

    let body = rows
        .into_iter()
        .map(|r| {
            let rev = r
                .expected_revenue_paise
                .map(|p| format!("{:.2}", p as f64 / 100.0))
                .unwrap_or_default();
            vec![
                r.id.to_string(),
                r.name,
                r.opportunity_name.unwrap_or_default(),
                r.phone.unwrap_or_default(),
                r.email.unwrap_or_default(),
                r.society.unwrap_or_default(),
                r.branch_name.unwrap_or_default(),
                r.source,
                r.source_tag.unwrap_or_default(),
                r.interested_style.unwrap_or_default(),
                rev,
                r.priority.to_string(),
                r.status,
                r.notes.unwrap_or_default(),
                r.created_at.date().to_string(),
            ]
        })
        .collect();

    Ok(ExportTable {
        sheet_name: "Leads",
        headers: vec![
            "id",
            "name",
            "opportunity_name",
            "phone",
            "email",
            "society",
            "branch",
            "source",
            "source_tag",
            "dance_style",
            "expected_revenue_inr",
            "priority",
            "status",
            "notes",
            "created_on",
        ],
        rows: body,
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct PublicBranch {
    pub id: Uuid,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PublicStudioMeta {
    pub slug: String,
    pub studio_name: String,
    pub branches: Vec<PublicBranch>,
    pub styles: Vec<String>,
}

/// Public inquiry form metadata: active branch names and dance styles only (zero PII).
pub async fn public_studio_meta(pool: &PgPool, slug: &str) -> Result<Option<PublicStudioMeta>> {
    let Some(org) = orgs::find_by_slug(pool, slug).await? else {
        return Ok(None);
    };
    let mut tx = TenantTx::begin(pool, org.id).await?;
    let branches: Vec<(Uuid, String)> =
        sqlx::query_as("SELECT id, name FROM branches WHERE active ORDER BY created_at, name")
            .fetch_all(tx.conn())
            .await?;
    let styles: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT style FROM batches WHERE active AND style IS NOT NULL ORDER BY 1 LIMIT 30",
    )
    .fetch_all(tx.conn())
    .await?;
    tx.commit().await?;
    Ok(Some(PublicStudioMeta {
        slug: org.slug,
        studio_name: org.name,
        branches: branches
            .into_iter()
            .map(|(id, name)| PublicBranch { id, name })
            .collect(),
        styles,
    }))
}

/// Export leads CSV or Excel workbook.
pub async fn export_csv(
    tx: &mut TenantTx,
    actor: Actor,
    status: Option<LeadStatus>,
    branch_id: Option<Uuid>,
) -> Result<String> {
    build_export_table(tx, actor, status, branch_id)
        .await?
        .to_csv()
}

pub async fn export_xlsx(
    tx: &mut TenantTx,
    actor: Actor,
    status: Option<LeadStatus>,
    branch_id: Option<Uuid>,
) -> Result<Vec<u8>> {
    build_export_table(tx, actor, status, branch_id)
        .await?
        .to_xlsx()
}
