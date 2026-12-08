//! Accounting GST ledger export, Google Sheets CSV sync feeds, scoped
//! public API keys (`/v1/*`), and SSRF-safe HMAC outbound webhooks.

use std::net::IpAddr;
use std::time::Duration;

use reqwest::redirect::Policy;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use crate::access::{Actor, Capability};
use crate::audit::{self, NewAuditEntry};
use crate::crypto;
use crate::db::TenantTx;
use crate::reports::sanitize_csv_cell;
use crate::staff::StaffRole;
use crate::{validate, Error, Result};

// ------------------------------------------------------- Accounting export

#[derive(Debug, Clone, Serialize)]
pub struct AccountingRow {
    pub entry_date: Date,
    pub category: String,
    pub reference_no: String,
    pub counterparty: String,
    pub net_paise: i64,
    pub cgst_paise: i64,
    pub sgst_paise: i64,
    pub gross_paise: i64,
    pub method_or_status: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct AccountingReport {
    pub from: Date,
    pub to: Date,
    pub gst_rate_bps: i32,
    pub gstin: Option<String>,
    pub total_gross_paise: i64,
    pub total_gst_paise: i64,
    pub rows: Vec<AccountingRow>,
}

pub async fn accounting_report(
    tx: &mut TenantTx,
    actor: Actor,
    from: Date,
    to: Date,
) -> Result<AccountingReport> {
    actor.require(Capability::ViewFinancials)?;
    if to < from || (to - from).whole_days() > 366 {
        return Err(Error::Invalid("Choose a date range up to 366 days.".into()));
    }
    let (gstin, gst_rate_bps): (Option<String>, i32) =
        sqlx::query_as("SELECT gstin, gst_rate_bps FROM organizations WHERE id = $1")
            .bind(tx.org_id())
            .fetch_one(tx.conn())
            .await?;

    let pay_rows: Vec<(Date, String, String, i64, String, bool)> = sqlx::query_as(
        "SELECT p.received_on, p.receipt_no, s.name, p.amount_paise, p.method::text,
                (p.voided_at IS NOT NULL)
           FROM payments p
           JOIN students s ON s.org_id = p.org_id AND s.id = p.student_id
          WHERE p.received_on BETWEEN $1 AND $2
          ORDER BY p.received_on, p.receipt_no",
    )
    .bind(from)
    .bind(to)
    .fetch_all(tx.conn())
    .await?;

    let mut rows = Vec::with_capacity(pay_rows.len());
    let mut total_gross_paise = 0i64;
    let mut total_gst_paise = 0i64;

    for (entry_date, receipt_no, student_name, amount_paise, method, voided) in pay_rows {
        let sign = if voided { -1 } else { 1 };
        let gross = amount_paise * sign;
        let gst = if gst_rate_bps > 0 {
            (gross * i64::from(gst_rate_bps)) / (10_000 + i64::from(gst_rate_bps))
        } else {
            0
        };
        let cgst = gst / 2;
        let sgst = gst - cgst;
        let net = gross - gst;
        if !voided {
            total_gross_paise += gross;
            total_gst_paise += gst;
        }
        rows.push(AccountingRow {
            entry_date,
            category: if voided {
                "receipt_reversal".into()
            } else {
                "tuition_receipt".into()
            },
            reference_no: receipt_no,
            counterparty: student_name,
            net_paise: net,
            cgst_paise: cgst,
            sgst_paise: sgst,
            gross_paise: gross,
            method_or_status: if voided {
                format!("{method} (void)")
            } else {
                method
            },
        });
    }

    Ok(AccountingReport {
        from,
        to,
        gst_rate_bps,
        gstin,
        total_gross_paise,
        total_gst_paise,
        rows,
    })
}

pub async fn accounting_csv(
    tx: &mut TenantTx,
    actor: Actor,
    from: Date,
    to: Date,
) -> Result<String> {
    let report = accounting_report(tx, actor, from, to).await?;
    let mut wtr = csv::Writer::from_writer(Vec::new());
    wtr.write_record([
        "entry_date",
        "category",
        "reference_no",
        "counterparty",
        "net_inr",
        "cgst_inr",
        "sgst_inr",
        "gross_inr",
        "method_or_status",
    ])
    .map_err(|_| Error::Invalid("CSV export failed.".into()))?;

    for r in report.rows {
        wtr.write_record([
            r.entry_date.to_string(),
            r.category,
            sanitize_csv_cell(&r.reference_no),
            sanitize_csv_cell(&r.counterparty),
            format!("{:.2}", r.net_paise as f64 / 100.0),
            format!("{:.2}", r.cgst_paise as f64 / 100.0),
            format!("{:.2}", r.sgst_paise as f64 / 100.0),
            format!("{:.2}", r.gross_paise as f64 / 100.0),
            sanitize_csv_cell(&r.method_or_status),
        ])
        .map_err(|_| Error::Invalid("CSV export failed.".into()))?;
    }
    let bytes = wtr
        .into_inner()
        .map_err(|_| Error::Invalid("CSV export failed.".into()))?;
    String::from_utf8(bytes).map_err(|_| Error::Invalid("CSV export failed.".into()))
}

// ------------------------------------------------------ Google Sheets sync

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SheetsDataset {
    Students,
    Fees,
    Attendance,
    Leads,
}

pub async fn sheets_feed(
    tx: &mut TenantTx,
    actor: Actor,
    dataset: SheetsDataset,
) -> Result<String> {
    crate::billing::require_feature(tx, crate::billing::Feature::Integrations).await?;
    let mut wtr = csv::Writer::from_writer(Vec::new());
    match dataset {
        SheetsDataset::Students => {
            actor.require(Capability::ManageStudents)?;
            wtr.write_record([
                "id",
                "name",
                "status",
                "joined_on",
                "parental_consent",
                "branch_name",
            ])
            .map_err(|_| Error::Invalid("CSV export failed.".into()))?;
            let rows: Vec<(Uuid, String, String, Date, String, Option<String>)> = sqlx::query_as(
                "SELECT s.id, s.name, s.status::text, s.joined_on, s.parental_consent_status, b.name
                   FROM students s
                   LEFT JOIN branches b ON b.org_id = s.org_id AND b.id = s.branch_id
                  WHERE s.erased_at IS NULL
                  ORDER BY lower(s.name)
                  LIMIT 1000",
            )
            .fetch_all(tx.conn())
            .await?;
            for (id, name, status, joined_on, consent, branch) in rows {
                wtr.write_record([
                    id.to_string(),
                    sanitize_csv_cell(&name),
                    status,
                    joined_on.to_string(),
                    consent,
                    sanitize_csv_cell(branch.as_deref().unwrap_or("")),
                ])
                .map_err(|_| Error::Invalid("CSV export failed.".into()))?;
            }
        }
        SheetsDataset::Leads => {
            actor.require(Capability::ManageStudents)?;
            wtr.write_record([
                "id",
                "name",
                "opportunity_name",
                "phone",
                "email",
                "society",
                "source",
                "source_tag",
                "interested_style",
                "expected_revenue_inr",
                "priority",
                "status",
                "created_at",
            ])
            .map_err(|_| Error::Invalid("CSV export failed.".into()))?;
            #[derive(sqlx::FromRow)]
            struct LeadSheetRow {
                id: Uuid,
                name: String,
                opportunity_name: Option<String>,
                phone: Option<String>,
                email: Option<String>,
                society: Option<String>,
                source: String,
                source_tag: Option<String>,
                interested_style: Option<String>,
                expected_revenue_paise: Option<i64>,
                priority: i16,
                status: String,
                created_at: OffsetDateTime,
            }
            let rows = sqlx::query_as::<_, LeadSheetRow>(
                "SELECT id, name, opportunity_name, phone, email, society, source, source_tag,
                        interested_style, expected_revenue_paise, priority, status, created_at
                       FROM studio_leads
                      ORDER BY created_at DESC
                      LIMIT 1000",
            )
            .fetch_all(tx.conn())
            .await?;
            for r in rows {
                let rev = r
                    .expected_revenue_paise
                    .map(|p| format!("{:.2}", p as f64 / 100.0))
                    .unwrap_or_default();
                wtr.write_record([
                    r.id.to_string(),
                    sanitize_csv_cell(&r.name),
                    sanitize_csv_cell(r.opportunity_name.as_deref().unwrap_or("")),
                    sanitize_csv_cell(r.phone.as_deref().unwrap_or("")),
                    sanitize_csv_cell(r.email.as_deref().unwrap_or("")),
                    sanitize_csv_cell(r.society.as_deref().unwrap_or("")),
                    r.source,
                    sanitize_csv_cell(r.source_tag.as_deref().unwrap_or("")),
                    sanitize_csv_cell(r.interested_style.as_deref().unwrap_or("")),
                    rev,
                    r.priority.to_string(),
                    r.status,
                    r.created_at.date().to_string(),
                ])
                .map_err(|_| Error::Invalid("CSV export failed.".into()))?;
            }
        }
        SheetsDataset::Fees => {
            actor.require(Capability::ManageFees)?;
            wtr.write_record([
                "student_id",
                "student_name",
                "charged_inr",
                "paid_inr",
                "due_inr",
            ])
            .map_err(|_| Error::Invalid("CSV export failed.".into()))?;
            let rows: Vec<(Uuid, String, i64, i64)> = sqlx::query_as(
                "SELECT s.id, s.name,
                        coalesce((SELECT sum(c.amount_paise)::bigint FROM charges c WHERE c.org_id = s.org_id AND c.student_id = s.id AND c.voided_at IS NULL), 0),
                        coalesce((SELECT sum(p.amount_paise)::bigint FROM payments p WHERE p.org_id = s.org_id AND p.student_id = s.id AND p.voided_at IS NULL), 0)
                   FROM students s
                  ORDER BY lower(s.name)
                  LIMIT 1000",
            )
            .fetch_all(tx.conn())
            .await?;
            for (id, name, charged, paid) in rows {
                let due = (charged - paid).max(0);
                wtr.write_record([
                    id.to_string(),
                    sanitize_csv_cell(&name),
                    format!("{:.2}", charged as f64 / 100.0),
                    format!("{:.2}", paid as f64 / 100.0),
                    format!("{:.2}", due as f64 / 100.0),
                ])
                .map_err(|_| Error::Invalid("CSV export failed.".into()))?;
            }
        }
        SheetsDataset::Attendance => {
            actor.require(Capability::ViewStudio)?;
            wtr.write_record(["date", "came", "away", "joined", "left"])
                .map_err(|_| Error::Invalid("CSV export failed.".into()))?;
            let rows: Vec<(Date, i64, i64, i64, i64)> = sqlx::query_as(
                "SELECT on_date, came, away, joined_count, left_count
                   FROM daily_studio_rollups
                  ORDER BY on_date DESC
                  LIMIT 365",
            )
            .fetch_all(tx.conn())
            .await?;
            for (day, came, away, joined, left) in rows {
                wtr.write_record([
                    day.to_string(),
                    came.to_string(),
                    away.to_string(),
                    joined.to_string(),
                    left.to_string(),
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

// ------------------------------------------------------ Scoped API Keys

const VALID_SCOPES: &[&str] = &[
    "students:read",
    "leads:write",
    "classes:read",
    "reports:read",
];

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct ApiKey {
    pub id: Uuid,
    pub name: String,
    pub key_prefix: String,
    pub scopes: Vec<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_used_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub revoked_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, Serialize)]
pub struct IssuedApiKey {
    #[serde(flatten)]
    pub api_key: ApiKey,
    pub plaintext_token: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewApiKey {
    pub name: String,
    pub scopes: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ApiKeyContext {
    pub key_id: Uuid,
    pub org_id: Uuid,
    pub scopes: Vec<String>,
    pub created_by: Uuid,
}

impl ApiKeyContext {
    pub fn has_scope(&self, scope: &str) -> bool {
        self.scopes.iter().any(|s| s == scope)
    }
}

fn sha256_hex(raw: &str) -> String {
    let mut h = Sha256::new();
    h.update(raw.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

pub async fn list_api_keys(tx: &mut TenantTx, actor: Actor) -> Result<Vec<ApiKey>> {
    actor.require(Capability::ManageBilling)?;
    let rows = sqlx::query_as::<_, ApiKey>(
        "SELECT id, name, key_prefix, scopes, last_used_at, revoked_at, created_at
           FROM api_keys
          ORDER BY created_at DESC",
    )
    .fetch_all(tx.conn())
    .await?;
    Ok(rows)
}

pub async fn create_api_key(
    tx: &mut TenantTx,
    actor: Actor,
    req: NewApiKey,
) -> Result<IssuedApiKey> {
    actor.require(Capability::ManageBilling)?;
    crate::billing::require_feature(tx, crate::billing::Feature::Integrations).await?;
    let name = validate::required(&req.name, 80, "API key name")?;
    if req.scopes.is_empty() {
        return Err(Error::Invalid("Pick at least one API scope.".into()));
    }
    let mut scopes = Vec::new();
    for s in &req.scopes {
        if !VALID_SCOPES.contains(&s.as_str()) {
            return Err(Error::Invalid(format!("Unsupported API scope: {s}")));
        }
        if !scopes.contains(s) {
            scopes.push(s.clone());
        }
    }

    let raw_token = format!(
        "ncrm_sk_{}{}",
        Uuid::new_v4().simple(),
        Uuid::new_v4().simple()
    );
    let prefix = raw_token.chars().take(16).collect::<String>();
    let hash = sha256_hex(&raw_token);

    let api_key = sqlx::query_as::<_, ApiKey>(
        "INSERT INTO api_keys (org_id, name, key_prefix, key_hash, scopes, created_by)
         VALUES ($1, $2, $3, $4, $5, $6)
         RETURNING id, name, key_prefix, scopes, last_used_at, revoked_at, created_at",
    )
    .bind(tx.org_id())
    .bind(&name)
    .bind(&prefix)
    .bind(&hash)
    .bind(&scopes)
    .bind(actor.staff_id)
    .fetch_one(tx.conn())
    .await?;

    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "api_key.created".into(),
            entity: "api_key".into(),
            entity_id: Some(api_key.id),
            detail: json!({ "prefix": api_key.key_prefix, "scopes": api_key.scopes }),
        },
    )
    .await?;

    Ok(IssuedApiKey {
        api_key,
        plaintext_token: raw_token,
    })
}

pub async fn revoke_api_key(tx: &mut TenantTx, actor: Actor, id: Uuid) -> Result<()> {
    actor.require(Capability::ManageBilling)?;
    let res =
        sqlx::query("UPDATE api_keys SET revoked_at = now() WHERE id = $1 AND revoked_at IS NULL")
            .bind(id)
            .execute(tx.conn())
            .await?;
    if res.rows_affected() == 0 {
        return Err(Error::NotFound);
    }
    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "api_key.revoked".into(),
            entity: "api_key".into(),
            entity_id: Some(id),
            detail: json!({}),
        },
    )
    .await?;
    Ok(())
}

/// Resolve an API bearer token across studios (pool owner role).
/// Updates `last_used_at` and never sees or trusts caller-supplied org_id.
pub async fn authenticate_api_key(pool: &PgPool, raw_token: &str) -> Result<Option<ApiKeyContext>> {
    let trimmed = raw_token.trim();
    if !trimmed.starts_with("ncrm_sk_") || trimmed.len() > 128 {
        return Ok(None);
    }
    let hash = sha256_hex(trimmed);
    let row: Option<(Uuid, Uuid, Vec<String>, Uuid)> = sqlx::query_as(
        "UPDATE api_keys
            SET last_used_at = now()
          WHERE key_hash = $1 AND revoked_at IS NULL
          RETURNING id, org_id, scopes, created_by",
    )
    .bind(&hash)
    .fetch_optional(pool)
    .await?;
    Ok(
        row.map(|(key_id, org_id, scopes, created_by)| ApiKeyContext {
            key_id,
            org_id,
            scopes,
            created_by,
        }),
    )
}

pub async fn api_key_actor(tx: &mut TenantTx, ctx: &ApiKeyContext) -> Result<Option<Actor>> {
    let row: Option<(StaffRole, bool)> =
        sqlx::query_as("SELECT role, active FROM staff WHERE id = $1")
            .bind(ctx.created_by)
            .fetch_optional(tx.conn())
            .await?;
    Ok(match row {
        Some((role, true)) => Some(Actor {
            staff_id: ctx.created_by,
            role,
        }),
        _ => None,
    })
}

// ------------------------------------------------------ Outgoing Webhooks

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct StudioWebhook {
    pub id: Uuid,
    pub url: String,
    pub events: Vec<String>,
    pub active: bool,
    pub failed_deliveries: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct FailedWebhookDelivery {
    pub id: Uuid,
    pub webhook_id: Uuid,
    pub webhook_url: String,
    pub event_type: String,
    pub attempts: i32,
    pub last_status_code: Option<i32>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewWebhook {
    pub url: String,
    pub events: Vec<String>,
    pub secret: String,
}

#[derive(Debug, Clone, Default)]
pub struct WebhookDeliveryStats {
    pub delivered: u32,
    pub failed: u32,
}

fn is_forbidden_host(host: &str) -> bool {
    let h = host
        .trim_matches(|c| c == '[' || c == ']')
        .to_ascii_lowercase();
    if h == "localhost" || h.ends_with(".local") || h.ends_with(".internal") {
        return true;
    }
    if let Ok(ip) = h.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => {
                v4.is_loopback()
                    || v4.is_private()
                    || v4.is_link_local()
                    || v4.is_unspecified()
                    || v4.is_multicast()
            }
            IpAddr::V6(v6) => v6.is_loopback() || v6.is_unspecified() || v6.is_multicast(),
        };
    }
    false
}

pub fn validate_webhook_url(raw: &str, allow_loopback: bool) -> Result<String> {
    let trimmed = validate::required(raw, 500, "Webhook URL")?;
    if trimmed.contains('@') || trimmed.contains(char::is_whitespace) {
        return Err(Error::Invalid("Webhook URL is not valid.".into()));
    }
    let parsed = reqwest::Url::parse(&trimmed)
        .map_err(|_| Error::Invalid("Webhook URL must be a valid https:// address.".into()))?;
    let host = parsed
        .host_str()
        .ok_or_else(|| Error::Invalid("Webhook URL needs a host name.".into()))?;
    let is_loopback = matches!(host, "127.0.0.1" | "::1" | "[::1]" | "localhost");
    if allow_loopback && is_loopback && (parsed.scheme() == "http" || parsed.scheme() == "https") {
        return Ok(trimmed);
    }
    if parsed.scheme() != "https" || is_forbidden_host(host) {
        return Err(Error::Invalid(
            "Webhook URL must be a public https:// address.".into(),
        ));
    }
    Ok(trimmed)
}

pub async fn list_webhooks(tx: &mut TenantTx, actor: Actor) -> Result<Vec<StudioWebhook>> {
    actor.require(Capability::ManageBilling)?;
    let rows = sqlx::query_as::<_, StudioWebhook>(
        "SELECT id, url, events, active,
                (SELECT count(*)::bigint
                   FROM webhook_deliveries d
                  WHERE d.org_id = studio_webhooks.org_id
                    AND d.webhook_id = studio_webhooks.id
                    AND d.status = 'failed') AS failed_deliveries,
                created_at
           FROM studio_webhooks
          ORDER BY created_at DESC",
    )
    .fetch_all(tx.conn())
    .await?;
    Ok(rows)
}

pub async fn list_failed_webhook_deliveries(
    tx: &mut TenantTx,
    actor: Actor,
) -> Result<Vec<FailedWebhookDelivery>> {
    actor.require(Capability::ManageBilling)?;
    let rows = sqlx::query_as::<_, FailedWebhookDelivery>(
        "SELECT d.id, d.webhook_id, w.url AS webhook_url, d.event_type,
                d.attempts, d.last_status_code, d.created_at
           FROM webhook_deliveries d
           JOIN studio_webhooks w ON w.org_id = d.org_id AND w.id = d.webhook_id
          WHERE d.status = 'failed'
          ORDER BY d.created_at DESC, d.id DESC
          LIMIT 25",
    )
    .fetch_all(tx.conn())
    .await?;
    Ok(rows)
}

pub async fn retry_webhook_delivery(
    tx: &mut TenantTx,
    actor: Actor,
    delivery_id: Uuid,
) -> Result<()> {
    actor.require(Capability::ManageBilling)?;
    crate::billing::require_feature(tx, crate::billing::Feature::Integrations).await?;
    let res = sqlx::query(
        "UPDATE webhook_deliveries
            SET status = 'pending', attempts = 0, next_attempt_at = now()
          WHERE id = $1 AND status = 'failed'",
    )
    .bind(delivery_id)
    .execute(tx.conn())
    .await?;
    if res.rows_affected() == 0 {
        return Err(Error::NotFound);
    }
    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "integration.webhook_retried".into(),
            entity: "webhook_delivery".into(),
            entity_id: Some(delivery_id),
            detail: json!({}),
        },
    )
    .await?;
    Ok(())
}

pub async fn create_webhook(
    tx: &mut TenantTx,
    actor: Actor,
    key: &[u8],
    allow_loopback: bool,
    req: NewWebhook,
) -> Result<StudioWebhook> {
    actor.require(Capability::ManageBilling)?;
    crate::billing::require_feature(tx, crate::billing::Feature::Integrations).await?;
    let url = validate_webhook_url(&req.url, allow_loopback)?;
    if req.events.is_empty() {
        return Err(Error::Invalid("Subscribe to at least one event.".into()));
    }
    let secret = validate::required(&req.secret, 128, "Webhook secret")?;
    if secret.len() < 12 {
        return Err(Error::Invalid(
            "Webhook secret must be at least 12 characters.".into(),
        ));
    }
    let enc = crypto::seal(key, tx.org_id(), "webhook_secret", &secret)?;
    let hook = sqlx::query_as::<_, StudioWebhook>(
        "INSERT INTO studio_webhooks (org_id, url, events, secret_encrypted, created_by)
         VALUES ($1, $2, $3, $4, $5)
         RETURNING id, url, events, active, 0::bigint AS failed_deliveries, created_at",
    )
    .bind(tx.org_id())
    .bind(&url)
    .bind(&req.events)
    .bind(&enc)
    .bind(actor.staff_id)
    .fetch_one(tx.conn())
    .await?;

    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "webhook.created".into(),
            entity: "studio_webhook".into(),
            entity_id: Some(hook.id),
            detail: json!({ "events": hook.events }),
        },
    )
    .await?;
    Ok(hook)
}

pub async fn delete_webhook(tx: &mut TenantTx, actor: Actor, id: Uuid) -> Result<()> {
    actor.require(Capability::ManageBilling)?;
    let res = sqlx::query("DELETE FROM studio_webhooks WHERE id = $1")
        .bind(id)
        .execute(tx.conn())
        .await?;
    if res.rows_affected() == 0 {
        return Err(Error::NotFound);
    }
    Ok(())
}

pub async fn enqueue_webhook(tx: &mut TenantTx, event_type: &str, payload: Value) -> Result<()> {
    let matching: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM studio_webhooks
          WHERE active AND ($1 = ANY(events) OR '*' = ANY(events))",
    )
    .bind(event_type)
    .fetch_all(tx.conn())
    .await?;

    for hook_id in matching {
        sqlx::query(
            "INSERT INTO webhook_deliveries (org_id, webhook_id, event_type, payload)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(tx.org_id())
        .bind(hook_id)
        .bind(event_type)
        .bind(&payload)
        .execute(tx.conn())
        .await?;
    }
    Ok(())
}

pub async fn trigger_test_webhook(
    tx: &mut TenantTx,
    actor: Actor,
    webhook_id: Uuid,
) -> Result<Uuid> {
    actor.require(Capability::ManageBilling)?;
    crate::billing::require_feature(tx, crate::billing::Feature::Integrations).await?;
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM studio_webhooks WHERE id = $1)")
            .bind(webhook_id)
            .fetch_one(tx.conn())
            .await?;
    if !exists {
        return Err(Error::NotFound);
    }
    let delivery_id: Uuid = sqlx::query_scalar(
        "INSERT INTO webhook_deliveries (org_id, webhook_id, event_type, payload)
         VALUES ($1, $2, 'webhook.test', $3)
         RETURNING id",
    )
    .bind(tx.org_id())
    .bind(webhook_id)
    .bind(json!({ "ok": true, "event": "webhook.test" }))
    .fetch_one(tx.conn())
    .await?;
    Ok(delivery_id)
}

/// Claim and deliver due outbound webhooks across studios safely.
pub async fn deliver_pending_webhooks(
    pool: &PgPool,
    key: &[u8],
    allow_loopback: bool,
) -> Result<WebhookDeliveryStats> {
    let org_ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT DISTINCT org_id FROM webhook_deliveries
          WHERE status = 'pending' AND next_attempt_at <= now()
          LIMIT 100",
    )
    .fetch_all(pool)
    .await?;

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .redirect(Policy::none())
        .build()
        .map_err(|_| Error::Unavailable("Could not initialize HTTP client.".into()))?;

    let mut stats = WebhookDeliveryStats::default();

    for org_id in org_ids {
        let mut tx = TenantTx::begin(pool, org_id).await?;
        #[derive(sqlx::FromRow)]
        struct DueWebhookRow {
            id: Uuid,
            event_type: String,
            payload: Value,
            attempts: i32,
            url: String,
            secret_encrypted: Vec<u8>,
        }
        let due = sqlx::query_as::<_, DueWebhookRow>(
            "SELECT d.id, d.event_type, d.payload, d.attempts, w.url, w.secret_encrypted
               FROM webhook_deliveries d
               JOIN studio_webhooks w ON w.org_id = d.org_id AND w.id = d.webhook_id
              WHERE d.status = 'pending' AND d.next_attempt_at <= now() AND w.active
              ORDER BY d.next_attempt_at
              LIMIT 25
              FOR UPDATE OF d SKIP LOCKED",
        )
        .fetch_all(tx.conn())
        .await?;

        for row in due {
            let delivery_id = row.id;
            let event_type = row.event_type;
            let payload = row.payload;
            let attempts = row.attempts;
            let url = row.url;
            let enc = row.secret_encrypted;
            if validate_webhook_url(&url, allow_loopback).is_err() {
                sqlx::query(
                    "UPDATE webhook_deliveries SET status = 'failed', attempts = attempts + 1 WHERE id = $1",
                )
                .bind(delivery_id)
                .execute(tx.conn())
                .await?;
                stats.failed += 1;
                continue;
            }
            let Ok(secret) = crypto::open(key, org_id, "webhook_secret", &enc) else {
                sqlx::query(
                    "UPDATE webhook_deliveries SET status = 'failed', attempts = attempts + 1 WHERE id = $1",
                )
                .bind(delivery_id)
                .execute(tx.conn())
                .await?;
                stats.failed += 1;
                continue;
            };
            let body = serde_json::to_vec(&payload).unwrap_or_else(|_| b"{}".to_vec());
            let sig = format!(
                "sha256={}",
                crypto::hmac_sha256_hex(secret.as_bytes(), &body)
            );

            let outcome = client
                .post(&url)
                .header("content-type", "application/json")
                .header("x-ncrm-event", &event_type)
                .header("x-ncrm-delivery", delivery_id.to_string())
                .header("x-ncrm-signature", sig)
                .body(body)
                .send()
                .await;

            match outcome {
                Ok(resp) if resp.status().is_success() => {
                    let code = i32::from(resp.status().as_u16());
                    sqlx::query(
                        "UPDATE webhook_deliveries
                            SET status = 'delivered', attempts = attempts + 1,
                                last_status_code = $2, delivered_at = now()
                          WHERE id = $1",
                    )
                    .bind(delivery_id)
                    .bind(code)
                    .execute(tx.conn())
                    .await?;
                    stats.delivered += 1;
                }
                Ok(resp) => {
                    let code = i32::from(resp.status().as_u16());
                    let next_attempts = attempts + 1;
                    let final_fail = next_attempts >= 5;
                    sqlx::query(
                        "UPDATE webhook_deliveries
                            SET status = CASE WHEN $3 THEN 'failed' ELSE 'pending' END,
                                attempts = $2,
                                last_status_code = $4,
                                next_attempt_at = now() + (interval '60 seconds' * $2)
                          WHERE id = $1",
                    )
                    .bind(delivery_id)
                    .bind(next_attempts)
                    .bind(final_fail)
                    .bind(code)
                    .execute(tx.conn())
                    .await?;
                    if final_fail {
                        stats.failed += 1;
                    }
                }
                Err(_) => {
                    let next_attempts = attempts + 1;
                    let final_fail = next_attempts >= 5;
                    sqlx::query(
                        "UPDATE webhook_deliveries
                            SET status = CASE WHEN $3 THEN 'failed' ELSE 'pending' END,
                                attempts = $2,
                                next_attempt_at = now() + (interval '60 seconds' * $2)
                          WHERE id = $1",
                    )
                    .bind(delivery_id)
                    .bind(next_attempts)
                    .bind(final_fail)
                    .execute(tx.conn())
                    .await?;
                    if final_fail {
                        stats.failed += 1;
                    }
                }
            }
        }
        tx.commit().await?;
    }

    Ok(stats)
}
