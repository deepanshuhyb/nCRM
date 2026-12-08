//! Cloud Telephony (click-to-call bridge, bulk outbound campaigns, inbound call
//! pop-ups, DND enforcement, and WhatsApp Voice call hooks).
//!
//! Security & privacy rules:
//! - Provider auth tokens and webhook secrets are encrypted per studio with
//!   AES-256-GCM (`crypto::seal`) and never returned in API responses or logs.
//! - Outbound `api_base` URLs must use `https://` in production (loopback
//!   `127.0.0.1` permitted only when explicitly allowed in dev/test).
//! - HTTP calls run outside SQL transactions; `FOR UPDATE SKIP LOCKED` claims
//!   campaign items safely across concurrent workers.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::PgPool;
use std::collections::HashSet;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::access::{Actor, Capability};
use crate::audit::{self, NewAuditEntry};
use crate::crypto;
use crate::db::TenantTx;
use crate::leads::{self, LeadSource, LeadStatus, NewLead};
use crate::phone;
use crate::{validate, Error, Result};

const MAX_CAMPAIGN_ITEMS: i64 = 5_000;
pub const VALID_DISPOSITIONS: &[&str] = &[
    "Interested",
    "Trial booked",
    "Callback",
    "No answer",
    "Wrong number",
    "Do Not Call",
    "Completed",
];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TelephonyProvider {
    #[default]
    TestMode,
    Twilio,
    Exotel,
    Ozonetel,
}

impl TelephonyProvider {
    pub fn as_str(self) -> &'static str {
        match self {
            TelephonyProvider::TestMode => "test_mode",
            TelephonyProvider::Twilio => "twilio",
            TelephonyProvider::Exotel => "exotel",
            TelephonyProvider::Ozonetel => "ozonetel",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "test_mode" | "test" => Some(TelephonyProvider::TestMode),
            "twilio" => Some(TelephonyProvider::Twilio),
            "exotel" => Some(TelephonyProvider::Exotel),
            "ozonetel" => Some(TelephonyProvider::Ozonetel),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct TelephonySettings {
    pub provider: TelephonyProvider,
    pub account_sid: Option<String>,
    pub api_base: Option<String>,
    pub caller_id: Option<String>,
    pub calling_hours_start: i16,
    pub calling_hours_end: i16,
    pub has_auth_token: bool,
    pub has_webhook_secret: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TelephonyEdit {
    pub provider: TelephonyProvider,
    #[serde(default)]
    pub account_sid: Option<String>,
    #[serde(default)]
    pub api_base: Option<String>,
    #[serde(default)]
    pub auth_token: Option<String>,
    #[serde(default)]
    pub webhook_secret: Option<String>,
    #[serde(default)]
    pub caller_id: Option<String>,
    #[serde(default = "default_start_hour")]
    pub calling_hours_start: i16,
    #[serde(default = "default_end_hour")]
    pub calling_hours_end: i16,
}

fn default_start_hour() -> i16 {
    9
}

fn default_end_hour() -> i16 {
    21
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct DialRequest {
    #[serde(default)]
    pub lead_id: Option<Uuid>,
    #[serde(default)]
    pub student_id: Option<Uuid>,
    #[serde(default)]
    pub to_phone: Option<String>,
    #[serde(default)]
    pub agent_phone: Option<String>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct CallLog {
    pub id: Uuid,
    pub direction: String,
    pub channel: String,
    pub provider: String,
    pub provider_call_sid: Option<String>,
    pub from_phone: Option<String>,
    pub to_phone: Option<String>,
    pub agent_phone: Option<String>,
    pub staff_id: Option<Uuid>,
    pub lead_id: Option<Uuid>,
    pub student_id: Option<Uuid>,
    pub contact_id: Option<Uuid>,
    pub campaign_item_id: Option<Uuid>,
    pub caller_name: Option<String>,
    pub status: String,
    pub duration_secs: Option<i32>,
    pub disposition: Option<String>,
    pub notes: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub started_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub ended_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RingingPopup {
    #[serde(flatten)]
    pub call: CallLog,
    pub lead_name: Option<String>,
    pub lead_status: Option<String>,
    pub interested_style: Option<String>,
    pub student_name: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct LogPatch {
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub disposition: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub mark_do_not_call: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CampaignFilter {
    #[serde(default)]
    pub statuses: Option<Vec<LeadStatus>>,
    #[serde(default)]
    pub branch_id: Option<Uuid>,
    #[serde(default)]
    pub source: Option<LeadSource>,
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub limit: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CampaignPreviewTarget {
    pub lead_id: Uuid,
    pub name: String,
    pub phone: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct CampaignPreview {
    pub matched_count: i64,
    pub sample: Vec<CampaignPreviewTarget>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewCampaign {
    pub name: String,
    #[serde(default)]
    pub filter: CampaignFilter,
    #[serde(default)]
    pub calls_per_minute: Option<i32>,
    #[serde(default)]
    pub agent_phone: Option<String>,
    #[serde(default)]
    pub start_immediately: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CampaignAction {
    Start,
    Pause,
    Resume,
    Cancel,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct CallCampaign {
    pub id: Uuid,
    pub name: String,
    pub status: String,
    pub total_items: i32,
    pub completed_items: i32,
    pub answered_items: i32,
    pub failed_items: i32,
    pub calls_per_minute: i32,
    pub agent_phone: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub started_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub completed_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CampaignPass {
    pub dialed: u32,
    pub failed: u32,
    pub skipped: u32,
}

// ------------------------------------------------------------------ Settings

#[derive(sqlx::FromRow)]
struct ConfigRow {
    provider: String,
    account_sid: Option<String>,
    api_base: Option<String>,
    caller_id: Option<String>,
    calling_hours_start: i16,
    calling_hours_end: i16,
    has_auth_token: bool,
    has_webhook_secret: bool,
}

fn check_api_base(url: &str, allow_loopback: bool) -> Result<()> {
    let https = url.starts_with("https://");
    let loopback = allow_loopback && url.starts_with("http://127.0.0.1");
    let lower = url.to_ascii_lowercase();
    let private_host = lower.contains("://localhost")
        || lower.contains("://127.")
        || lower.contains("://0.0.0.0")
        || lower.contains("://[::1]")
        || lower.contains("169.254.");
    if (!https && !loopback)
        || url.contains('@')
        || url.contains(char::is_whitespace)
        || (!allow_loopback && private_host)
    {
        return Err(Error::Invalid(
            "Telephony API base URL must be a valid https:// address.".into(),
        ));
    }
    Ok(())
}

pub async fn settings(tx: &mut TenantTx, actor: Actor) -> Result<TelephonySettings> {
    actor.require(Capability::ManageBilling)?;
    let row: Option<ConfigRow> = sqlx::query_as(
        "SELECT provider, account_sid, api_base, caller_id, calling_hours_start, calling_hours_end,
                (auth_token_enc IS NOT NULL) AS has_auth_token,
                (webhook_secret_enc IS NOT NULL) AS has_webhook_secret
           FROM telephony_configs WHERE org_id = $1",
    )
    .bind(tx.org_id())
    .fetch_optional(tx.conn())
    .await?;

    Ok(match row {
        Some(r) => TelephonySettings {
            provider: TelephonyProvider::parse(&r.provider).unwrap_or_default(),
            account_sid: r.account_sid,
            api_base: r.api_base,
            caller_id: r.caller_id,
            calling_hours_start: r.calling_hours_start,
            calling_hours_end: r.calling_hours_end,
            has_auth_token: r.has_auth_token,
            has_webhook_secret: r.has_webhook_secret,
        },
        None => TelephonySettings {
            provider: TelephonyProvider::TestMode,
            account_sid: None,
            api_base: None,
            caller_id: None,
            calling_hours_start: 9,
            calling_hours_end: 21,
            has_auth_token: false,
            has_webhook_secret: false,
        },
    })
}

pub async fn save_settings(
    tx: &mut TenantTx,
    actor: Actor,
    secret_key: &[u8],
    allow_loopback: bool,
    edit: TelephonyEdit,
) -> Result<TelephonySettings> {
    actor.require(Capability::ManageBilling)?;
    if !(0..=23).contains(&edit.calling_hours_start)
        || !(1..=24).contains(&edit.calling_hours_end)
        || edit.calling_hours_end <= edit.calling_hours_start
    {
        return Err(Error::Invalid(
            "Calling hours end must be after start (between 0 and 24).".into(),
        ));
    }
    let account_sid = validate::optional(edit.account_sid, 128, "Account SID")?;
    let api_base = validate::optional(edit.api_base, 240, "Telephony API base")?
        .map(|u| u.trim_end_matches('/').to_string());
    if let Some(ref url) = api_base {
        check_api_base(url, allow_loopback)?;
    }
    let caller_id = match edit
        .caller_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(p) => Some(phone::normalize(p)?),
        None => None,
    };

    type EncryptedSecretPair = (Option<Vec<u8>>, Option<Vec<u8>>);
    let existing: Option<EncryptedSecretPair> = sqlx::query_as(
        "SELECT auth_token_enc, webhook_secret_enc FROM telephony_configs WHERE org_id = $1",
    )
    .bind(tx.org_id())
    .fetch_optional(tx.conn())
    .await?;

    let auth_enc = match edit
        .auth_token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(tok) => Some(crypto::seal(
            secret_key,
            tx.org_id(),
            "telephony_auth",
            tok,
        )?),
        None => existing.as_ref().and_then(|e| e.0.clone()),
    };
    let hook_enc = match edit
        .webhook_secret
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(sec) => Some(crypto::seal(
            secret_key,
            tx.org_id(),
            "telephony_hook",
            sec,
        )?),
        None => existing.as_ref().and_then(|e| e.1.clone()),
    };

    sqlx::query(
        "INSERT INTO telephony_configs
            (org_id, provider, account_sid, api_base, auth_token_enc, webhook_secret_enc,
             caller_id, calling_hours_start, calling_hours_end, updated_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, now())
         ON CONFLICT (org_id) DO UPDATE SET
            provider = EXCLUDED.provider,
            account_sid = EXCLUDED.account_sid,
            api_base = EXCLUDED.api_base,
            auth_token_enc = EXCLUDED.auth_token_enc,
            webhook_secret_enc = EXCLUDED.webhook_secret_enc,
            caller_id = EXCLUDED.caller_id,
            calling_hours_start = EXCLUDED.calling_hours_start,
            calling_hours_end = EXCLUDED.calling_hours_end,
            updated_at = now()",
    )
    .bind(tx.org_id())
    .bind(edit.provider.as_str())
    .bind(&account_sid)
    .bind(&api_base)
    .bind(&auth_enc)
    .bind(&hook_enc)
    .bind(&caller_id)
    .bind(edit.calling_hours_start)
    .bind(edit.calling_hours_end)
    .execute(tx.conn())
    .await?;

    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "telephony.settings_updated".into(),
            entity: "telephony_config".into(),
            entity_id: Some(tx.org_id()),
            detail: json!({ "provider": edit.provider.as_str() }),
        },
    )
    .await?;

    settings(tx, actor).await
}

#[derive(Clone)]
struct ResolvedProvider {
    provider: TelephonyProvider,
    account_sid: Option<String>,
    api_base: Option<String>,
    auth_token: Option<String>,
    caller_id: Option<String>,
    calling_hours_start: i16,
    calling_hours_end: i16,
}

async fn load_provider(tx: &mut TenantTx, secret_key: &[u8]) -> Result<ResolvedProvider> {
    #[derive(sqlx::FromRow)]
    struct Row {
        provider: String,
        account_sid: Option<String>,
        api_base: Option<String>,
        auth_token_enc: Option<Vec<u8>>,
        caller_id: Option<String>,
        calling_hours_start: i16,
        calling_hours_end: i16,
    }
    let row: Option<Row> = sqlx::query_as(
        "SELECT provider, account_sid, api_base, auth_token_enc, caller_id, calling_hours_start, calling_hours_end
           FROM telephony_configs WHERE org_id = $1",
    )
    .bind(tx.org_id())
    .fetch_optional(tx.conn())
    .await?;

    let Some(r) = row else {
        return Ok(ResolvedProvider {
            provider: TelephonyProvider::TestMode,
            account_sid: None,
            api_base: None,
            auth_token: None,
            caller_id: None,
            calling_hours_start: 9,
            calling_hours_end: 21,
        });
    };
    let auth_token = r
        .auth_token_enc
        .as_deref()
        .map(|b| crypto::open(secret_key, tx.org_id(), "telephony_auth", b))
        .transpose()?;
    Ok(ResolvedProvider {
        provider: TelephonyProvider::parse(&r.provider).unwrap_or_default(),
        account_sid: r.account_sid,
        api_base: r.api_base,
        auth_token,
        caller_id: r.caller_id,
        calling_hours_start: r.calling_hours_start,
        calling_hours_end: r.calling_hours_end,
    })
}

// ------------------------------------------------------------------ Click-to-call

struct PreparedDial {
    provider: ResolvedProvider,
    agent_phone: String,
    to_phone: String,
    lead_id: Option<Uuid>,
    student_id: Option<Uuid>,
    contact_id: Option<Uuid>,
    caller_name: Option<String>,
}

async fn prepare_dial(
    tx: &mut TenantTx,
    actor: Actor,
    secret_key: &[u8],
    req: DialRequest,
) -> Result<PreparedDial> {
    actor.require(Capability::UseInbox)?;

    let staff_phone: String = sqlx::query_scalar("SELECT phone FROM staff WHERE id = $1")
        .bind(actor.staff_id)
        .fetch_one(tx.conn())
        .await?;
    let agent_phone = match req
        .agent_phone
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(p) => phone::normalize(p)?,
        None => staff_phone,
    };

    let mut lead_id = req.lead_id;
    let mut student_id = req.student_id;
    let mut contact_id: Option<Uuid> = None;
    let mut caller_name: Option<String> = None;

    let raw_phone = if let Some(lid) = lead_id {
        let row: Option<(String, Option<String>, bool)> =
            sqlx::query_as("SELECT name, phone, do_not_call FROM studio_leads WHERE id = $1")
                .bind(lid)
                .fetch_optional(tx.conn())
                .await?;
        let Some((name, ph, dnc)) = row else {
            return Err(Error::NotFound);
        };
        if dnc {
            return Err(Error::Invalid("This contact is marked Do Not Call.".into()));
        }
        caller_name = Some(name);
        ph.ok_or_else(|| Error::Invalid("Lead has no mobile number on file.".into()))?
    } else if let Some(sid) = student_id {
        let st_name: Option<String> = sqlx::query_scalar("SELECT name FROM students WHERE id = $1")
            .bind(sid)
            .fetch_optional(tx.conn())
            .await?;
        let Some(sname) = st_name else {
            return Err(Error::NotFound);
        };
        let crow: Option<(Uuid, String, bool)> = sqlx::query_as(
            "SELECT c.id, c.phone, c.do_not_call
               FROM student_contacts sc
               JOIN contacts c ON c.org_id = sc.org_id AND c.id = sc.contact_id
              WHERE sc.student_id = $1
              ORDER BY sc.is_primary DESC, c.created_at
              LIMIT 1",
        )
        .bind(sid)
        .fetch_optional(tx.conn())
        .await?;
        let Some((cid, ph, dnc)) = crow else {
            return Err(Error::Invalid("Student has no linked phone number.".into()));
        };
        if dnc {
            return Err(Error::Invalid("This contact is marked Do Not Call.".into()));
        }
        contact_id = Some(cid);
        caller_name = Some(sname);
        ph
    } else if let Some(ref p) = req.to_phone {
        let norm = phone::normalize(p)?;
        let dnc_lead: bool = sqlx::query_scalar(
            "SELECT exists(SELECT 1 FROM studio_leads WHERE phone = $1 AND do_not_call)",
        )
        .bind(&norm)
        .fetch_one(tx.conn())
        .await?;
        let dnc_contact: bool = sqlx::query_scalar(
            "SELECT exists(SELECT 1 FROM contacts WHERE phone = $1 AND do_not_call)",
        )
        .bind(&norm)
        .fetch_one(tx.conn())
        .await?;
        if dnc_lead || dnc_contact {
            return Err(Error::Invalid("This number is marked Do Not Call.".into()));
        }
        if let Some((lid, lname)) = sqlx::query_as::<_, (Uuid, String)>(
            "SELECT id, name FROM studio_leads WHERE phone = $1 AND status <> 'lost' ORDER BY created_at DESC LIMIT 1",
        )
        .bind(&norm)
        .fetch_optional(tx.conn())
        .await?
        {
            lead_id = Some(lid);
            caller_name = Some(lname);
        } else if let Some((cid, sid, sname)) = sqlx::query_as::<_, (Uuid, Uuid, String)>(
            "SELECT c.id, s.id, s.name
               FROM contacts c
               JOIN student_contacts sc ON sc.org_id = c.org_id AND sc.contact_id = c.id
               JOIN students s ON s.org_id = sc.org_id AND s.id = sc.student_id
              WHERE c.phone = $1
              LIMIT 1",
        )
        .bind(&norm)
        .fetch_optional(tx.conn())
        .await?
        {
            contact_id = Some(cid);
            student_id = Some(sid);
            caller_name = Some(sname);
        }
        norm
    } else {
        return Err(Error::Invalid(
            "Choose a lead, student, or mobile number to dial.".into(),
        ));
    };

    let to_phone = phone::normalize(&raw_phone)?;
    let provider = load_provider(tx, secret_key).await?;
    Ok(PreparedDial {
        provider,
        agent_phone,
        to_phone,
        lead_id,
        student_id,
        contact_id,
        caller_name,
    })
}

async fn execute_provider_bridge(
    provider: &ResolvedProvider,
    agent_phone: &str,
    to_phone: &str,
) -> std::result::Result<(String, String), String> {
    match provider.provider {
        TelephonyProvider::TestMode => {
            let tail: String = to_phone
                .chars()
                .rev()
                .take(2)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            eprintln!("[ncrm test mode] bridge call to number ending {tail} initiated (simulated)");
            Ok((
                format!("test-call-{}", Uuid::new_v4().simple()),
                "answered".into(),
            ))
        }
        TelephonyProvider::Twilio => {
            let sid = provider
                .account_sid
                .as_deref()
                .ok_or_else(|| "Twilio Account SID is not configured.".to_string())?;
            let token = provider
                .auth_token
                .as_deref()
                .ok_or_else(|| "Twilio auth token is not configured.".to_string())?;
            let base = provider
                .api_base
                .as_deref()
                .unwrap_or("https://api.twilio.com/2010-04-01");
            let from = provider.caller_id.as_deref().unwrap_or(agent_phone);
            let url = format!("{base}/Accounts/{sid}/Calls.json");
            let http = reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(10))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|_| "HTTP client error".to_string())?;
            let resp = http
                .post(url)
                .basic_auth(sid, Some(token))
                .form(&[("From", from), ("To", to_phone)])
                .send()
                .await
                .map_err(|_| "Could not reach Twilio API.".to_string())?;
            let status = resp.status();
            let val: Value = resp.json().await.unwrap_or(Value::Null);
            if !status.is_success() {
                return Err(format!("Twilio refused call (HTTP {status})"));
            }
            let call_sid = val
                .get("sid")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            Ok((call_sid, "initiated".into()))
        }
        TelephonyProvider::Exotel => {
            let sid = provider
                .account_sid
                .as_deref()
                .ok_or_else(|| "Exotel SID is not configured.".to_string())?;
            let token = provider
                .auth_token
                .as_deref()
                .ok_or_else(|| "Exotel token is not configured.".to_string())?;
            let base = provider
                .api_base
                .as_deref()
                .unwrap_or("https://api.exotel.com/v1");
            let caller = provider.caller_id.as_deref().unwrap_or(agent_phone);
            let url = format!("{base}/Accounts/{sid}/Calls/connect.json");
            let http = reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(10))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|_| "HTTP client error".to_string())?;
            let resp = http
                .post(url)
                .basic_auth(sid, Some(token))
                .form(&[
                    ("From", agent_phone),
                    ("To", to_phone),
                    ("CallerId", caller),
                ])
                .send()
                .await
                .map_err(|_| "Could not reach Exotel API.".to_string())?;
            let status = resp.status();
            let val: Value = resp.json().await.unwrap_or(Value::Null);
            if !status.is_success() {
                return Err(format!("Exotel refused call (HTTP {status})"));
            }
            let call_sid = val
                .pointer("/Call/Sid")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            Ok((call_sid, "initiated".into()))
        }
        TelephonyProvider::Ozonetel => {
            let token = provider
                .auth_token
                .as_deref()
                .ok_or_else(|| "Ozonetel API key is not configured.".to_string())?;
            let base = provider
                .api_base
                .as_deref()
                .unwrap_or("https://in1-ccaas-api.ozonetel.com");
            let url = format!("{base}/CAServices/PhoneCall.php");
            let http = reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(10))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|_| "HTTP client error".to_string())?;
            let resp = http
                .post(url)
                .header("apiKey", token)
                .form(&[
                    ("customerNumber", to_phone),
                    ("agentPhoneNumber", agent_phone),
                ])
                .send()
                .await
                .map_err(|_| "Could not reach Ozonetel API.".to_string())?;
            let status = resp.status();
            let val: Value = resp.json().await.unwrap_or(Value::Null);
            if !status.is_success() {
                return Err(format!("Ozonetel refused call (HTTP {status})"));
            }
            let call_sid = val
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            Ok((call_sid, "initiated".into()))
        }
    }
}

async fn insert_outbound_call_log(
    tx: &mut TenantTx,
    staff_id: Option<Uuid>,
    prep: &PreparedDial,
    campaign_item_id: Option<Uuid>,
    call_sid: &str,
    status: &str,
) -> Result<CallLog> {
    let call_id: Uuid = sqlx::query_scalar(
        "INSERT INTO call_logs
            (org_id, direction, channel, provider, provider_call_sid,
             from_phone, to_phone, agent_phone, staff_id, lead_id, student_id,
             contact_id, campaign_item_id, caller_name, status)
         VALUES ($1, 'outbound', 'pstn', $2, nullif($3, ''), $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)
         RETURNING id",
    )
    .bind(tx.org_id())
    .bind(prep.provider.provider.as_str())
    .bind(call_sid)
    .bind(&prep.provider.caller_id)
    .bind(&prep.to_phone)
    .bind(&prep.agent_phone)
    .bind(staff_id)
    .bind(prep.lead_id)
    .bind(prep.student_id)
    .bind(prep.contact_id)
    .bind(campaign_item_id)
    .bind(&prep.caller_name)
    .bind(status)
    .fetch_one(tx.conn())
    .await?;
    fetch_call_log(tx, call_id).await
}

/// Core unit-friendly dial executing within an existing `TenantTx` (ideal for `TestMode`).
pub async fn dial(
    tx: &mut TenantTx,
    actor: Actor,
    secret_key: &[u8],
    req: DialRequest,
) -> Result<CallLog> {
    let prep = prepare_dial(tx, actor, secret_key, req).await?;
    let (sid, status) = execute_provider_bridge(&prep.provider, &prep.agent_phone, &prep.to_phone)
        .await
        .map_err(Error::Invalid)?;
    insert_outbound_call_log(tx, Some(actor.staff_id), &prep, None, &sid, &status).await
}

/// HTTP-safe dial splitting DB read, external telephony bridge, and DB write
/// so no SQL connection waits across remote provider requests.
pub async fn dial_via_pool(
    pool: &PgPool,
    org_id: Uuid,
    actor: Actor,
    secret_key: &[u8],
    req: DialRequest,
) -> Result<CallLog> {
    let mut tx = TenantTx::begin(pool, org_id).await?;
    let prep = prepare_dial(&mut tx, actor, secret_key, req).await?;
    tx.commit().await?;

    let (sid, status) = execute_provider_bridge(&prep.provider, &prep.agent_phone, &prep.to_phone)
        .await
        .map_err(Error::Invalid)?;

    let mut wtx = TenantTx::begin(pool, org_id).await?;
    let log = insert_outbound_call_log(&mut wtx, Some(actor.staff_id), &prep, None, &sid, &status)
        .await?;
    wtx.commit().await?;
    Ok(log)
}

async fn fetch_call_log(tx: &mut TenantTx, id: Uuid) -> Result<CallLog> {
    sqlx::query_as::<_, CallLog>(
        "SELECT id, direction, channel, provider, provider_call_sid, from_phone, to_phone,
                agent_phone, staff_id, lead_id, student_id, contact_id, campaign_item_id,
                caller_name, status, duration_secs, disposition, notes, started_at, ended_at
           FROM call_logs WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(tx.conn())
    .await?
    .ok_or(Error::NotFound)
}

pub async fn list_logs(tx: &mut TenantTx, actor: Actor, limit: i64) -> Result<Vec<CallLog>> {
    actor.require(Capability::UseInbox)?;
    let lim = limit.clamp(1, 200);
    let rows = sqlx::query_as::<_, CallLog>(
        "SELECT id, direction, channel, provider, provider_call_sid, from_phone, to_phone,
                agent_phone, staff_id, lead_id, student_id, contact_id, campaign_item_id,
                caller_name, status, duration_secs, disposition, notes, started_at, ended_at
           FROM call_logs
          ORDER BY started_at DESC
          LIMIT $1",
    )
    .bind(lim)
    .fetch_all(tx.conn())
    .await?;
    Ok(rows)
}

pub async fn list_ringing_popups(tx: &mut TenantTx, actor: Actor) -> Result<Vec<RingingPopup>> {
    actor.require(Capability::UseInbox)?;
    let logs = sqlx::query_as::<_, CallLog>(
        "SELECT id, direction, channel, provider, provider_call_sid, from_phone, to_phone,
                agent_phone, staff_id, lead_id, student_id, contact_id, campaign_item_id,
                caller_name, status, duration_secs, disposition, notes, started_at, ended_at
           FROM call_logs
          WHERE status IN ('ringing', 'in_progress')
            AND started_at > now() - interval '5 minutes'
          ORDER BY started_at DESC
          LIMIT 10",
    )
    .fetch_all(tx.conn())
    .await?;

    let mut popups = Vec::with_capacity(logs.len());
    for call in logs {
        let (lead_name, lead_status, interested_style) = if let Some(lid) = call.lead_id {
            sqlx::query_as::<_, (String, String, Option<String>)>(
                "SELECT name, status, interested_style FROM studio_leads WHERE id = $1",
            )
            .bind(lid)
            .fetch_optional(tx.conn())
            .await?
            .map(|(n, s, st)| (Some(n), Some(s), st))
            .unwrap_or((None, None, None))
        } else {
            (None, None, None)
        };
        let student_name = if let Some(sid) = call.student_id {
            sqlx::query_scalar("SELECT name FROM students WHERE id = $1")
                .bind(sid)
                .fetch_optional(tx.conn())
                .await?
        } else {
            None
        };
        popups.push(RingingPopup {
            call,
            lead_name,
            lead_status,
            interested_style,
            student_name,
        });
    }
    Ok(popups)
}

pub async fn patch_log(
    tx: &mut TenantTx,
    actor: Actor,
    id: Uuid,
    patch: LogPatch,
) -> Result<CallLog> {
    actor.require(Capability::UseInbox)?;
    let current = fetch_call_log(tx, id).await?;
    let next_status = match patch.status {
        Some(ref s) => {
            let clean = s.trim().to_ascii_lowercase();
            if !matches!(
                clean.as_str(),
                "initiated"
                    | "ringing"
                    | "in_progress"
                    | "answered"
                    | "completed"
                    | "missed"
                    | "busy"
                    | "failed"
                    | "no_answer"
            ) {
                return Err(Error::Invalid("Unsupported call status.".into()));
            }
            clean
        }
        None => current.status.clone(),
    };
    let disposition = match patch.disposition {
        Some(d) => validate::optional(Some(d), 80, "Disposition")?,
        None => current.disposition.clone(),
    };
    let notes = match patch.notes {
        Some(n) => validate::optional(Some(n), 500, "Call notes")?,
        None => current.notes.clone(),
    };
    let ended = if matches!(
        next_status.as_str(),
        "completed" | "missed" | "busy" | "failed" | "no_answer"
    ) {
        Some(OffsetDateTime::now_utc())
    } else {
        current.ended_at
    };

    sqlx::query(
        "UPDATE call_logs
            SET status = $2, disposition = $3, notes = $4, ended_at = coalesce($5, ended_at)
          WHERE id = $1",
    )
    .bind(id)
    .bind(&next_status)
    .bind(&disposition)
    .bind(&notes)
    .bind(ended)
    .execute(tx.conn())
    .await?;

    let dnc =
        patch.mark_do_not_call.unwrap_or(false) || disposition.as_deref() == Some("Do Not Call");
    if dnc {
        if let Some(lid) = current.lead_id {
            sqlx::query("UPDATE studio_leads SET do_not_call = true WHERE id = $1")
                .bind(lid)
                .execute(tx.conn())
                .await?;
        }
        if let Some(cid) = current.contact_id {
            sqlx::query("UPDATE contacts SET do_not_call = true WHERE id = $1")
                .bind(cid)
                .execute(tx.conn())
                .await?;
        }
        let target_phone = if current.direction == "inbound" {
            current.from_phone.as_deref()
        } else {
            current.to_phone.as_deref()
        };
        if let Some(ph) = target_phone {
            sqlx::query("UPDATE studio_leads SET do_not_call = true WHERE phone = $1")
                .bind(ph)
                .execute(tx.conn())
                .await?;
            sqlx::query("UPDATE contacts SET do_not_call = true WHERE phone = $1")
                .bind(ph)
                .execute(tx.conn())
                .await?;
        }
    }

    fetch_call_log(tx, id).await
}

// ------------------------------------------------------------------ Inbound webhooks

struct InboundCall<'a> {
    channel: &'a str,
    provider: &'a str,
    call_sid: &'a str,
    from_raw: &'a str,
    to_raw: Option<&'a str>,
    status: &'a str,
    caller_name_hint: Option<&'a str>,
}

async fn record_inbound(tx: &mut TenantTx, call: InboundCall<'_>) -> Result<CallLog> {
    let from_phone = phone::normalize(call.from_raw)?;
    let to_phone = call.to_raw.and_then(|p| phone::normalize(p).ok());

    // Look up matching lead or student contact.
    let mut lead_id: Option<Uuid> = None;
    let mut student_id: Option<Uuid> = None;
    let mut contact_id: Option<Uuid> = None;
    let mut resolved_name: Option<String> = call
        .caller_name_hint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(120).collect());

    if let Some((cid, sid, sname)) = sqlx::query_as::<_, (Uuid, Uuid, String)>(
        "SELECT c.id, s.id, s.name
           FROM contacts c
           JOIN student_contacts sc ON sc.org_id = c.org_id AND sc.contact_id = c.id
           JOIN students s ON s.org_id = sc.org_id AND s.id = sc.student_id
          WHERE c.phone = $1
          LIMIT 1",
    )
    .bind(&from_phone)
    .fetch_optional(tx.conn())
    .await?
    {
        contact_id = Some(cid);
        student_id = Some(sid);
        resolved_name = Some(sname);
    } else if let Some((lid, lname)) = sqlx::query_as::<_, (Uuid, String)>(
        "SELECT id, name FROM studio_leads WHERE phone = $1 AND status <> 'lost' ORDER BY created_at DESC LIMIT 1",
    )
    .bind(&from_phone)
    .fetch_optional(tx.conn())
    .await?
    {
        lead_id = Some(lid);
        resolved_name = Some(lname);
    } else {
        // Unknown inbound caller: auto-capture a Call lead so staff have a card right away.
        let created_lead = leads::capture(
            tx,
            NewLead {
                name: resolved_name
                    .clone()
                    .unwrap_or_else(|| "Inbound Caller".to_string()),
                phone: Some(from_phone.clone()),
                source: LeadSource::Call,
                source_tag: Some(if call.channel == "whatsapp_voice" {
                    "WhatsApp Call".into()
                } else {
                    "Inbound Call".into()
                }),
                ..Default::default()
            },
        )
        .await?;
        lead_id = Some(created_lead.id);
        resolved_name = Some(created_lead.name);
    }

    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO call_logs
            (org_id, direction, channel, provider, provider_call_sid,
             from_phone, to_phone, lead_id, student_id, contact_id, caller_name, status)
         VALUES ($1, 'inbound', $2, $3, nullif($4, ''), $5, $6, $7, $8, $9, $10, $11)
         ON CONFLICT (org_id, provider_call_sid) WHERE provider_call_sid IS NOT NULL
         DO UPDATE SET
            status = EXCLUDED.status,
            ended_at = CASE WHEN EXCLUDED.status IN ('completed','missed','busy','failed','no_answer') THEN now() ELSE call_logs.ended_at END
         RETURNING id",
    )
    .bind(tx.org_id())
    .bind(call.channel)
    .bind(call.provider)
    .bind(call.call_sid)
    .bind(&from_phone)
    .bind(&to_phone)
    .bind(lead_id)
    .bind(student_id)
    .bind(contact_id)
    .bind(&resolved_name)
    .bind(call.status)
    .fetch_one(tx.conn())
    .await?;

    fetch_call_log(tx, id).await
}

/// Cross-studio lookup for telephony webhook routing + HMAC secret verification.
pub async fn resolve_webhook_studio(
    pool: &PgPool,
    to_phone_raw: &str,
    secret_key: &[u8],
) -> Result<Option<(Uuid, Option<String>)>> {
    let Ok(norm) = phone::normalize(to_phone_raw) else {
        return Ok(None);
    };
    let row: Option<(Uuid, Option<Vec<u8>>)> = sqlx::query_as(
        "SELECT org_id, webhook_secret_enc FROM telephony_configs WHERE caller_id = $1 LIMIT 1",
    )
    .bind(&norm)
    .fetch_optional(pool)
    .await?;
    let Some((org_id, enc)) = row else {
        return Ok(None);
    };
    let secret = enc
        .as_deref()
        .map(|b| crypto::open(secret_key, org_id, "telephony_hook", b))
        .transpose()?;
    Ok(Some((org_id, secret)))
}

pub async fn receive_telephony_webhook(
    tx: &mut TenantTx,
    provider: &str,
    call_sid: &str,
    from_raw: &str,
    to_raw: Option<&str>,
    raw_status: &str,
) -> Result<CallLog> {
    receive_telephony_webhook_with_duration(
        tx, provider, call_sid, from_raw, to_raw, raw_status, None,
    )
    .await
}

pub async fn receive_telephony_webhook_with_duration(
    tx: &mut TenantTx,
    provider: &str,
    call_sid: &str,
    from_raw: &str,
    to_raw: Option<&str>,
    raw_status: &str,
    duration_secs: Option<i32>,
) -> Result<CallLog> {
    let status = match raw_status.trim().to_ascii_lowercase().as_str() {
        "ringing" | "queued" | "initiated" => "ringing",
        "in-progress" | "in_progress" | "answered" => "in_progress",
        "completed" => "completed",
        "busy" => "busy",
        "no-answer" | "no_answer" => "no_answer",
        "canceled" | "failed" => "failed",
        _ => "ringing",
    };
    let clean_duration = duration_secs.map(|d| d.clamp(0, 86_400));
    // First check if an outbound call already owns `provider_call_sid`.
    if !call_sid.is_empty() {
        if let Some(existing_id) = sqlx::query_scalar::<_, Uuid>(
            "SELECT id FROM call_logs WHERE provider_call_sid = $1 LIMIT 1",
        )
        .bind(call_sid)
        .fetch_optional(tx.conn())
        .await?
        {
            sqlx::query(
                "UPDATE call_logs
                    SET status = $2,
                        duration_secs = coalesce($3, duration_secs),
                        ended_at = CASE WHEN $2 IN ('completed','missed','busy','failed','no_answer') THEN now() ELSE ended_at END
                  WHERE id = $1",
            )
            .bind(existing_id)
            .bind(status)
            .bind(clean_duration)
            .execute(tx.conn())
            .await?;
            return fetch_call_log(tx, existing_id).await;
        }
    }
    record_inbound(
        tx,
        InboundCall {
            channel: "pstn",
            provider,
            call_sid,
            from_raw,
            to_raw,
            status,
            caller_name_hint: None,
        },
    )
    .await
}

/// Record inbound WhatsApp Voice Call webhook events (`field: "calls"`).
pub async fn record_whatsapp_call(
    tx: &mut TenantTx,
    from_raw: &str,
    call_id: &str,
    event: &str,
    profile_name: Option<&str>,
) -> Result<CallLog> {
    let status = match event.trim().to_ascii_lowercase().as_str() {
        "terminate" | "ended" | "reject" => "completed",
        "miss" | "missed" => "missed",
        _ => "ringing",
    };
    record_inbound(
        tx,
        InboundCall {
            channel: "whatsapp_voice",
            provider: "whatsapp",
            call_sid: call_id,
            from_raw,
            to_raw: None,
            status,
            caller_name_hint: profile_name,
        },
    )
    .await
}

/// Simulator / manual inbound ring pop-up trigger (`ncrm-admin call ring`).
pub async fn simulate_ring(
    tx: &mut TenantTx,
    channel: &str,
    from_raw: &str,
    caller_name: Option<&str>,
) -> Result<CallLog> {
    let sid = format!("sim-call-{}", Uuid::new_v4().simple());
    record_inbound(
        tx,
        InboundCall {
            channel: if channel == "whatsapp_voice" {
                "whatsapp_voice"
            } else {
                "pstn"
            },
            provider: "test_mode",
            call_sid: &sid,
            from_raw,
            to_raw: None,
            status: "ringing",
            caller_name_hint: caller_name,
        },
    )
    .await
}

// ------------------------------------------------------------------ Bulk campaigns

#[derive(sqlx::FromRow)]
struct TargetLeadRow {
    id: Uuid,
    name: String,
    phone: String,
    status: String,
}

async fn query_campaign_targets(
    tx: &mut TenantTx,
    filter: &CampaignFilter,
) -> Result<Vec<TargetLeadRow>> {
    let statuses: Vec<String> = filter
        .statuses
        .as_ref()
        .filter(|s| !s.is_empty())
        .map(|s| s.iter().map(|st| st.as_str().to_string()).collect())
        .unwrap_or_default();
    let has_statuses = !statuses.is_empty();
    let source = filter.source.map(|s| s.as_str().to_string());
    let q = filter
        .q
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| format!("%{}%", s.to_ascii_lowercase()));
    let lim = filter
        .limit
        .unwrap_or(MAX_CAMPAIGN_ITEMS)
        .clamp(1, MAX_CAMPAIGN_ITEMS);

    let rows = sqlx::query_as::<_, TargetLeadRow>(
        "SELECT id, name, phone, status
           FROM studio_leads
          WHERE phone IS NOT NULL
            AND NOT do_not_call
            AND status <> 'lost'
            AND ($1::uuid IS NULL OR branch_id = $1)
            AND ($2::text IS NULL OR source = $2)
            AND (NOT $3::bool OR status = ANY($4))
            AND ($5::text IS NULL OR lower(name) LIKE $5 OR phone LIKE $5
                 OR coalesce(lower(society), '') LIKE $5
                 OR coalesce(lower(interested_style), '') LIKE $5
                 OR coalesce(lower(source_tag), '') LIKE $5)
          ORDER BY priority DESC, created_at DESC
          LIMIT $6",
    )
    .bind(filter.branch_id)
    .bind(&source)
    .bind(has_statuses)
    .bind(&statuses)
    .bind(&q)
    .bind(lim)
    .fetch_all(tx.conn())
    .await?;

    // Deduplicate normalized phone numbers preserving filter order.
    let mut seen = HashSet::with_capacity(rows.len());
    let mut deduped = Vec::with_capacity(rows.len());
    for r in rows {
        if seen.insert(r.phone.clone()) {
            deduped.push(r);
        }
    }
    Ok(deduped)
}

pub async fn preview_campaign(
    tx: &mut TenantTx,
    actor: Actor,
    filter: CampaignFilter,
) -> Result<CampaignPreview> {
    actor.require(Capability::UseInbox)?;
    let rows = query_campaign_targets(tx, &filter).await?;
    let matched_count = rows.len() as i64;
    let sample = rows
        .into_iter()
        .take(15)
        .map(|r| CampaignPreviewTarget {
            lead_id: r.id,
            name: r.name,
            phone: r.phone,
            status: r.status,
        })
        .collect();
    Ok(CampaignPreview {
        matched_count,
        sample,
    })
}

pub async fn list_campaigns(tx: &mut TenantTx, actor: Actor) -> Result<Vec<CallCampaign>> {
    actor.require(Capability::UseInbox)?;
    let rows = sqlx::query_as::<_, CallCampaign>(
        "SELECT id, name, status, total_items, completed_items, answered_items, failed_items,
                calls_per_minute, agent_phone, started_at, completed_at, created_at
           FROM call_campaigns
          ORDER BY created_at DESC
          LIMIT 50",
    )
    .fetch_all(tx.conn())
    .await?;
    Ok(rows)
}

pub async fn create_campaign(
    tx: &mut TenantTx,
    actor: Actor,
    req: NewCampaign,
) -> Result<CallCampaign> {
    actor.require(Capability::UseInbox)?;
    let name = validate::required(&req.name, 120, "Campaign name")?;
    let cpm = req.calls_per_minute.unwrap_or(20).clamp(1, 120);
    let agent_phone = match req
        .agent_phone
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(p) => Some(phone::normalize(p)?),
        None => None,
    };

    let targets = query_campaign_targets(tx, &req.filter).await?;
    if targets.is_empty() {
        return Err(Error::Invalid(
            "No eligible callable leads matched those filters.".into(),
        ));
    }

    let start_now = req.start_immediately.unwrap_or(false);
    let initial_status = if start_now { "running" } else { "draft" };
    let filter_json = serde_json::to_value(&req.filter).unwrap_or_else(|_| json!({}));

    let campaign_id: Uuid = sqlx::query_scalar(
        "INSERT INTO call_campaigns
            (org_id, name, filter_json, status, total_items, calls_per_minute,
             agent_phone, created_by, started_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, CASE WHEN $4 = 'running' THEN now() ELSE NULL END)
         RETURNING id",
    )
    .bind(tx.org_id())
    .bind(&name)
    .bind(&filter_json)
    .bind(initial_status)
    .bind(targets.len() as i32)
    .bind(cpm)
    .bind(&agent_phone)
    .bind(actor.staff_id)
    .fetch_one(tx.conn())
    .await?;

    let mut lead_ids = Vec::with_capacity(targets.len());
    let mut names = Vec::with_capacity(targets.len());
    let mut phones = Vec::with_capacity(targets.len());
    for t in targets {
        lead_ids.push(t.id);
        names.push(t.name.chars().take(120).collect::<String>());
        phones.push(t.phone);
    }

    sqlx::query(
        "INSERT INTO call_campaign_items (org_id, campaign_id, lead_id, target_name, target_phone)
         SELECT $1, $2, u.lead_id, u.target_name, u.target_phone
           FROM unnest($3::uuid[], $4::text[], $5::text[])
                AS u(lead_id, target_name, target_phone)",
    )
    .bind(tx.org_id())
    .bind(campaign_id)
    .bind(&lead_ids)
    .bind(&names)
    .bind(&phones)
    .execute(tx.conn())
    .await?;

    get_campaign(tx, campaign_id).await
}

async fn get_campaign(tx: &mut TenantTx, id: Uuid) -> Result<CallCampaign> {
    sqlx::query_as::<_, CallCampaign>(
        "SELECT id, name, status, total_items, completed_items, answered_items, failed_items,
                calls_per_minute, agent_phone, started_at, completed_at, created_at
           FROM call_campaigns WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(tx.conn())
    .await?
    .ok_or(Error::NotFound)
}

pub async fn control_campaign(
    tx: &mut TenantTx,
    actor: Actor,
    id: Uuid,
    action: CampaignAction,
) -> Result<CallCampaign> {
    actor.require(Capability::UseInbox)?;
    let cur = get_campaign(tx, id).await?;
    let next = match (cur.status.as_str(), action) {
        ("draft", CampaignAction::Start) | ("paused", CampaignAction::Resume) => "running",
        ("running", CampaignAction::Pause) => "paused",
        ("draft" | "running" | "paused", CampaignAction::Cancel) => "cancelled",
        _ => {
            return Err(Error::Invalid(format!(
                "Cannot {:?} a campaign that is {}.",
                action, cur.status
            )));
        }
    };
    sqlx::query(
        "UPDATE call_campaigns
            SET status = $2,
                started_at = coalesce(started_at, CASE WHEN $2 = 'running' THEN now() ELSE NULL END),
                completed_at = CASE WHEN $2 = 'cancelled' THEN now() ELSE completed_at END,
                updated_at = now()
          WHERE id = $1",
    )
    .bind(id)
    .bind(next)
    .execute(tx.conn())
    .await?;
    get_campaign(tx, id).await
}

#[derive(sqlx::FromRow)]
struct ClaimedItem {
    id: Uuid,
    campaign_id: Uuid,
    lead_id: Option<Uuid>,
    student_id: Option<Uuid>,
    target_name: String,
    target_phone: String,
    agent_phone: Option<String>,
    dnc: bool,
}

/// Worker job pass for one studio: safely claim pending items from `running`
/// campaigns respecting studio calling hours and DND, dial outside DB tx, then commit results.
pub async fn advance_campaign_batch(
    pool: &PgPool,
    org_id: Uuid,
    secret_key: &[u8],
    batch_limit: i64,
) -> Result<CampaignPass> {
    let mut tx = TenantTx::begin(pool, org_id).await?;
    if !crate::billing::is_active(&mut tx).await? {
        return Ok(CampaignPass::default());
    }
    let provider = load_provider(&mut tx, secret_key).await?;
    let current_hour: i16 = sqlx::query_scalar(
        "SELECT extract(hour FROM now() AT TIME ZONE timezone)::smallint FROM organizations WHERE id = $1",
    )
    .bind(org_id)
    .fetch_one(tx.conn())
    .await?;
    if current_hour < provider.calling_hours_start || current_hour >= provider.calling_hours_end {
        return Ok(CampaignPass::default());
    }

    let owner_phone: Option<String> = sqlx::query_scalar(
        "SELECT phone FROM staff WHERE role = 'owner' AND active ORDER BY created_at LIMIT 1",
    )
    .fetch_optional(tx.conn())
    .await?;

    let claimed: Vec<ClaimedItem> = sqlx::query_as(
        "WITH pick AS (
            SELECT i.id
              FROM call_campaign_items i
              JOIN call_campaigns c ON c.org_id = i.org_id AND c.id = i.campaign_id
             WHERE c.status = 'running'
               AND i.status = 'pending'
             ORDER BY i.created_at, i.id
             LIMIT $1
             FOR UPDATE OF i SKIP LOCKED
         )
         UPDATE call_campaign_items i
            SET status = 'dialing', attempts = attempts + 1, dialed_at = now()
           FROM pick, call_campaigns c
          WHERE i.id = pick.id
            AND c.org_id = i.org_id AND c.id = i.campaign_id
         RETURNING i.id, i.campaign_id, i.lead_id, i.student_id, i.target_name, i.target_phone,
                   c.agent_phone,
                   coalesce((SELECT sl.do_not_call FROM studio_leads sl WHERE sl.id = i.lead_id), false) AS dnc",
    )
    .bind(batch_limit.clamp(1, 120))
    .fetch_all(tx.conn())
    .await?;
    tx.commit().await?;

    if claimed.is_empty() {
        return Ok(CampaignPass::default());
    }

    let mut pass = CampaignPass::default();
    let default_agent = owner_phone.or_else(|| provider.caller_id.clone());

    for item in claimed {
        if item.dnc {
            let mut stx = TenantTx::begin(pool, org_id).await?;
            sqlx::query("UPDATE call_campaign_items SET status = 'skipped' WHERE id = $1")
                .bind(item.id)
                .execute(stx.conn())
                .await?;
            sqlx::query(
                "UPDATE call_campaigns SET completed_items = completed_items + 1, updated_at = now() WHERE id = $1",
            )
            .bind(item.campaign_id)
            .execute(stx.conn())
            .await?;
            stx.commit().await?;
            pass.skipped += 1;
            continue;
        }

        let agent = item
            .agent_phone
            .clone()
            .or_else(|| default_agent.clone())
            .unwrap_or_else(|| "+919800000000".into());
        let outcome = execute_provider_bridge(&provider, &agent, &item.target_phone).await;

        let mut wtx = TenantTx::begin(pool, org_id).await?;
        match outcome {
            Ok((sid, status)) => {
                let prep = PreparedDial {
                    provider: provider.clone(),
                    agent_phone: agent,
                    to_phone: item.target_phone.clone(),
                    lead_id: item.lead_id,
                    student_id: item.student_id,
                    contact_id: None,
                    caller_name: Some(item.target_name),
                };
                let _ =
                    insert_outbound_call_log(&mut wtx, None, &prep, Some(item.id), &sid, &status)
                        .await?;
                sqlx::query("UPDATE call_campaign_items SET status = 'completed' WHERE id = $1")
                    .bind(item.id)
                    .execute(wtx.conn())
                    .await?;
                sqlx::query(
                    "UPDATE call_campaigns
                        SET completed_items = completed_items + 1,
                            answered_items = answered_items + CASE WHEN $2 IN ('answered', 'completed') THEN 1 ELSE 0 END,
                            updated_at = now()
                      WHERE id = $1",
                )
                .bind(item.campaign_id)
                .bind(&status)
                .execute(wtx.conn())
                .await?;
                pass.dialed += 1;
            }
            Err(why) => {
                let err_clean: String = why.chars().take(280).collect();
                sqlx::query(
                    "UPDATE call_campaign_items SET status = 'failed', error = $2 WHERE id = $1",
                )
                .bind(item.id)
                .bind(&err_clean)
                .execute(wtx.conn())
                .await?;
                sqlx::query(
                    "UPDATE call_campaigns
                        SET completed_items = completed_items + 1,
                            failed_items = failed_items + 1,
                            updated_at = now()
                      WHERE id = $1",
                )
                .bind(item.campaign_id)
                .execute(wtx.conn())
                .await?;
                pass.failed += 1;
            }
        }
        sqlx::query(
            "UPDATE call_campaigns c
                SET status = 'completed', completed_at = now(), updated_at = now()
              WHERE c.id = $1 AND c.status = 'running'
                AND NOT EXISTS (
                    SELECT 1 FROM call_campaign_items i
                     WHERE i.campaign_id = c.id AND i.status IN ('pending', 'dialing')
                )",
        )
        .bind(item.campaign_id)
        .execute(wtx.conn())
        .await?;
        wtx.commit().await?;
    }

    Ok(pass)
}

/// Cross-studio worker query: only studio IDs that currently have running campaigns.
pub async fn studios_with_running_campaigns(pool: &PgPool) -> Result<Vec<Uuid>> {
    let ids =
        sqlx::query_scalar("SELECT DISTINCT org_id FROM call_campaigns WHERE status = 'running'")
            .fetch_all(pool)
            .await?;
    Ok(ids)
}

/// Trigger an immediate kickoff pass for a running campaign: in `TestMode` drains
/// queued items cleanly across batches; for live providers dispatches an initial batch
/// and leaves paced cadence to `ncrm-worker`.
pub async fn advance_campaign_kickoff(
    pool: &PgPool,
    org_id: Uuid,
    secret_key: &[u8],
) -> Result<CampaignPass> {
    let mut tx = TenantTx::begin(pool, org_id).await?;
    let provider = load_provider(&mut tx, secret_key).await?;
    tx.commit().await?;

    if provider.provider != TelephonyProvider::TestMode {
        return advance_campaign_batch(pool, org_id, secret_key, 20).await;
    }

    let mut total = CampaignPass::default();
    for _ in 0..100 {
        let step = advance_campaign_batch(pool, org_id, secret_key, 50).await?;
        total.dialed += step.dialed;
        total.failed += step.failed;
        total.skipped += step.skipped;
        if step.dialed + step.failed + step.skipped == 0 {
            break;
        }
    }
    Ok(total)
}
