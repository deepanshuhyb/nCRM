//! Studio SaaS subscription billing (test-mode & live Razorpay Subscriptions + GST invoicing).

use std::fmt;
use std::time::Duration as StdDuration;

use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::access::{Actor, Capability};
use crate::audit::{self, NewAuditEntry};
use crate::db::TenantTx;
use crate::{Error, Result};

pub const DEFAULT_PLATFORM_RAZORPAY_BASE: &str = "https://api.razorpay.com/v1";

#[derive(Clone)]
pub struct PlatformBillingConfig {
    pub api_base: String,
    pub key_id: String,
    pub key_secret: String,
    pub starter_plan_id: String,
    pub growth_plan_id: String,
    pub pro_plan_id: String,
}

impl fmt::Debug for PlatformBillingConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PlatformBillingConfig")
            .field("api_base", &self.api_base)
            .field("key_id", &self.key_id)
            .field("key_secret", &"<hidden>")
            .field("starter_plan_id", &self.starter_plan_id)
            .field("growth_plan_id", &self.growth_plan_id)
            .field("pro_plan_id", &self.pro_plan_id)
            .finish()
    }
}

impl PlatformBillingConfig {
    /// Reads platform SaaS Razorpay credentials when `BILLING_PROVIDER=razorpay`
    /// (or `live`). In `test` mode (or when unset with no keys) returns `Ok(None)`.
    pub fn from_vars(
        get: impl Fn(&str) -> Option<String>,
    ) -> std::result::Result<Option<Self>, String> {
        let var = |name: &str| {
            get(name)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let provider = var("BILLING_PROVIDER").unwrap_or_else(|| "test".to_string());
        match provider.to_ascii_lowercase().as_str() {
            "test" => return Ok(None),
            "razorpay" | "live" => {}
            other => {
                return Err(format!(
                    "unknown BILLING_PROVIDER {other:?}; use \"test\" or \"razorpay\""
                ))
            }
        }
        let req = |name: &str| {
            var(name).ok_or_else(|| format!("BILLING_PROVIDER=razorpay requires {name}"))
        };
        let api_base =
            var("PLATFORM_RAZORPAY_BASE").unwrap_or_else(|| DEFAULT_PLATFORM_RAZORPAY_BASE.into());
        if !(api_base.starts_with("https://") || api_base.starts_with("http://127.0.0.1")) {
            return Err("PLATFORM_RAZORPAY_BASE must use https".into());
        }
        let wh_secret = req("BILLING_WEBHOOK_SECRET")?;
        if wh_secret.len() < 16 {
            return Err("BILLING_WEBHOOK_SECRET must be at least 16 characters".into());
        }
        Ok(Some(Self {
            api_base: api_base.trim_end_matches('/').to_string(),
            key_id: req("PLATFORM_RAZORPAY_KEY_ID")?,
            key_secret: req("PLATFORM_RAZORPAY_KEY_SECRET")?,
            starter_plan_id: req("PLATFORM_RZP_PLAN_STARTER")?,
            growth_plan_id: req("PLATFORM_RZP_PLAN_GROWTH")?,
            pro_plan_id: req("PLATFORM_RZP_PLAN_PRO")?,
        }))
    }

    pub fn rzp_plan_id(&self, plan_code: &str) -> Option<&str> {
        match plan_code {
            "starter" => Some(&self.starter_plan_id),
            "growth" => Some(&self.growth_plan_id),
            "pro" => Some(&self.pro_plan_id),
            _ => None,
        }
    }

    pub fn plan_code_for_rzp_id(&self, rzp_id: &str) -> Option<&'static str> {
        if rzp_id == self.starter_plan_id {
            Some("starter")
        } else if rzp_id == self.growth_plan_id {
            Some("growth")
        } else if rzp_id == self.pro_plan_id {
            Some("pro")
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct WalletPack {
    pub code: &'static str,
    pub label: &'static str,
    pub credits: i32,
    pub price_paise: i64,
}

pub const WALLET_PACKS: &[WalletPack] = &[
    WalletPack {
        code: "pack_250",
        label: "250 WhatsApp credits",
        credits: 250,
        price_paise: 25_000,
    },
    WalletPack {
        code: "pack_1000",
        label: "1,000 WhatsApp credits",
        credits: 1_000,
        price_paise: 90_000,
    },
    WalletPack {
        code: "pack_5000",
        label: "5,000 WhatsApp credits",
        credits: 5_000,
        price_paise: 400_000,
    },
];

#[derive(Debug, Clone, Serialize)]
pub struct PlanTier {
    pub code: &'static str,
    pub name: &'static str,
    pub price_paise: i64,
    pub max_branches: Option<i32>,
    pub max_students: Option<i32>,
    pub description: &'static str,
}

pub const PLAN_CATALOG: &[PlanTier] = &[
    PlanTier {
        code: "trial",
        name: "14-Day Trial",
        price_paise: 0,
        max_branches: Some(1),
        max_students: Some(50),
        description: "Full studio evaluation for up to 50 students",
    },
    PlanTier {
        code: "starter",
        name: "Starter",
        price_paise: 99_900,
        max_branches: Some(1),
        max_students: Some(100),
        description: "Single branch, up to 100 active students, WhatsApp inbox",
    },
    PlanTier {
        code: "growth",
        name: "Growth",
        price_paise: 249_900,
        max_branches: Some(3),
        max_students: Some(400),
        description: "Up to 3 branches, 400 students, AI bot, Razorpay & reminders",
    },
    PlanTier {
        code: "pro",
        name: "Studio Pro",
        price_paise: 499_900,
        max_branches: None,
        max_students: None,
        description: "Unlimited branches & students, public API, Sheets & webhooks",
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Feature {
    AiBot,
    PaymentLinks,
    Reminders,
    Integrations,
}

#[derive(Debug, Clone)]
pub struct SubscriptionSnapshot {
    pub plan_code: String,
    pub status: String,
    pub is_active: bool,
    pub tier: &'static PlanTier,
}

fn plan_tier(plan_code: &str) -> &'static PlanTier {
    PLAN_CATALOG
        .iter()
        .find(|t| t.code == plan_code)
        .unwrap_or(&PLAN_CATALOG[0])
}

fn tier_has_feature(plan_code: &str, feature: Feature) -> bool {
    match plan_code {
        "trial" | "pro" => true,
        "growth" => !matches!(feature, Feature::Integrations),
        "starter" => false,
        _ => false,
    }
}

pub async fn current_subscription(tx: &mut TenantTx) -> Result<SubscriptionSnapshot> {
    let row: Option<(String, String, bool)> = sqlx::query_as(
        "SELECT plan_code, status,
                (status = 'active' OR (status = 'trialing' AND current_period_end >= now())) AS is_active
           FROM subscriptions
          WHERE org_id = $1",
    )
    .bind(tx.org_id())
    .fetch_optional(tx.conn())
    .await?;

    let (plan_code, status, is_active) =
        row.unwrap_or_else(|| ("trial".to_string(), "trialing".to_string(), true));
    let tier = plan_tier(&plan_code);
    Ok(SubscriptionSnapshot {
        plan_code,
        status,
        is_active,
        tier,
    })
}

pub async fn is_active(tx: &mut TenantTx) -> Result<bool> {
    Ok(current_subscription(tx).await?.is_active)
}

pub async fn require_active(tx: &mut TenantTx) -> Result<SubscriptionSnapshot> {
    let snap = current_subscription(tx).await?;
    if !snap.is_active {
        let msg = if snap.status == "trialing" {
            "Your 14-day free trial has ended. Choose a plan under Studio settings to continue."
        } else {
            "Your studio subscription is past due or cancelled. Renew under Studio settings to continue."
        };
        return Err(Error::PaymentRequired(msg.into()));
    }
    Ok(snap)
}

pub async fn has_feature(tx: &mut TenantTx, feature: Feature) -> Result<bool> {
    let snap = current_subscription(tx).await?;
    Ok(snap.is_active && tier_has_feature(&snap.plan_code, feature))
}

pub async fn require_feature(tx: &mut TenantTx, feature: Feature) -> Result<()> {
    let snap = require_active(tx).await?;
    if !tier_has_feature(&snap.plan_code, feature) {
        let msg = match feature {
            Feature::AiBot => {
                "AI WhatsApp bot requires Growth or Studio Pro. Upgrade your plan under Studio settings."
            }
            Feature::PaymentLinks => {
                "Razorpay payment links require Growth or Studio Pro. Upgrade your plan under Studio settings."
            }
            Feature::Reminders => {
                "Automated fee reminders require Growth or Studio Pro. Upgrade your plan under Studio settings."
            }
            Feature::Integrations => {
                "Public API keys, Google Sheets sync, and webhooks require Studio Pro. Upgrade your plan under Studio settings."
            }
        };
        return Err(Error::PaymentRequired(msg.into()));
    }
    Ok(())
}

pub async fn enforce_branch_quota(tx: &mut TenantTx) -> Result<()> {
    tx.lock_studio("quota_branches").await?;
    let snap = require_active(tx).await?;
    if let Some(limit) = snap.tier.max_branches {
        let current: i64 = sqlx::query_scalar(
            "SELECT count(*)::bigint FROM branches WHERE org_id = $1 AND active",
        )
        .bind(tx.org_id())
        .fetch_one(tx.conn())
        .await?;
        if current >= i64::from(limit) {
            let unit = if limit == 1 { "branch" } else { "branches" };
            return Err(Error::PaymentRequired(format!(
                "Your {} plan allows up to {limit} active {unit}. Upgrade under Studio settings to add more.",
                snap.tier.name
            )));
        }
    }
    Ok(())
}

pub async fn enforce_student_quota(tx: &mut TenantTx, adding: i64) -> Result<()> {
    tx.lock_studio("quota_students").await?;
    let snap = require_active(tx).await?;
    if adding <= 0 {
        return Ok(());
    }
    if let Some(limit) = snap.tier.max_students {
        let current: i64 = sqlx::query_scalar(
            "SELECT count(*)::bigint
               FROM students
              WHERE org_id = $1 AND status = 'active' AND erased_at IS NULL",
        )
        .bind(tx.org_id())
        .fetch_one(tx.conn())
        .await?;
        if current + adding > i64::from(limit) {
            return Err(Error::PaymentRequired(format!(
                "Your {} plan allows up to {limit} active students ({current} currently active). Upgrade under Studio settings to add more.",
                snap.tier.name
            )));
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Subscription {
    pub id: Uuid,
    pub plan_code: String,
    pub status: String,
    pub price_paise: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub current_period_start: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub current_period_end: OffsetDateTime,
    pub cancel_at_period_end: bool,
    pub gateway_subscription_id: Option<String>,
    pub gateway_checkout_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct BillingInvoice {
    pub id: Uuid,
    pub invoice_no: String,
    pub plan_code: String,
    pub amount_paise: i64,
    pub gst_paise: i64,
    pub total_paise: i64,
    pub status: String,
    pub gateway_payment_id: Option<String>,
    pub test_mode: bool,
    #[serde(with = "time::serde::rfc3339::option")]
    pub paid_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, Serialize)]
pub struct BillingSummary {
    pub subscription: Subscription,
    pub plans: &'static [PlanTier],
    pub invoices: Vec<BillingInvoice>,
    pub gstin: Option<String>,
    pub gst_rate_bps: i32,
    pub live_mode: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct BillingInvoiceDetail {
    pub invoice: BillingInvoice,
    pub studio_name: String,
    pub gstin: Option<String>,
    pub gst_rate_bps: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct SubscriptionCheckoutResult {
    pub checkout_url: String,
    pub summary: BillingSummary,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct WalletTopup {
    pub id: Uuid,
    pub credits: i32,
    pub amount_paise: i64,
    pub gst_paise: i64,
    pub total_paise: i64,
    pub provider_link_id: Option<String>,
    pub short_url: Option<String>,
    pub status: String,
    #[serde(with = "time::serde::rfc3339::option")]
    pub paid_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, Serialize)]
pub struct WalletCheckoutResult {
    pub checkout_url: String,
    pub topup: WalletTopup,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TaxProfileEdit {
    #[serde(default)]
    pub gstin: Option<String>,
    pub gst_rate_bps: i32,
}

pub async fn get_summary(tx: &mut TenantTx, actor: Actor) -> Result<BillingSummary> {
    get_summary_for_mode(tx, actor, false).await
}

pub async fn get_summary_for_mode(
    tx: &mut TenantTx,
    actor: Actor,
    live_mode: bool,
) -> Result<BillingSummary> {
    actor.require(Capability::ManageBilling)?;
    let (gstin, gst_rate_bps): (Option<String>, i32) =
        sqlx::query_as("SELECT gstin, gst_rate_bps FROM organizations WHERE id = $1")
            .bind(tx.org_id())
            .fetch_one(tx.conn())
            .await?;

    let subscription = sqlx::query_as::<_, Subscription>(
        "INSERT INTO subscriptions (org_id) VALUES ($1)
         ON CONFLICT (org_id) DO UPDATE SET org_id = EXCLUDED.org_id
         RETURNING id, plan_code, status, price_paise, current_period_start,
                   current_period_end, cancel_at_period_end,
                   gateway_subscription_id, gateway_checkout_url",
    )
    .bind(tx.org_id())
    .fetch_one(tx.conn())
    .await?;

    let invoices = sqlx::query_as::<_, BillingInvoice>(
        "SELECT id, invoice_no, plan_code, amount_paise, gst_paise, total_paise,
                status, gateway_payment_id, test_mode, paid_at, created_at
           FROM billing_invoices
          ORDER BY created_at DESC, id DESC
          LIMIT 24",
    )
    .fetch_all(tx.conn())
    .await?;

    Ok(BillingSummary {
        subscription,
        plans: PLAN_CATALOG,
        invoices,
        gstin,
        gst_rate_bps,
        live_mode,
    })
}

pub async fn get_invoice(
    tx: &mut TenantTx,
    actor: Actor,
    invoice_id: Uuid,
) -> Result<BillingInvoiceDetail> {
    actor.require(Capability::ManageBilling)?;
    let invoice = sqlx::query_as::<_, BillingInvoice>(
        "SELECT id, invoice_no, plan_code, amount_paise, gst_paise, total_paise,
                status, gateway_payment_id, test_mode, paid_at, created_at
           FROM billing_invoices
          WHERE id = $1",
    )
    .bind(invoice_id)
    .fetch_optional(tx.conn())
    .await?
    .ok_or(Error::NotFound)?;

    let (studio_name, gstin, gst_rate_bps): (String, Option<String>, i32) =
        sqlx::query_as("SELECT name, gstin, gst_rate_bps FROM organizations WHERE id = $1")
            .bind(tx.org_id())
            .fetch_one(tx.conn())
            .await?;

    Ok(BillingInvoiceDetail {
        invoice,
        studio_name,
        gstin,
        gst_rate_bps,
    })
}

/// Switch or activate a paid studio plan in test mode (creates paid test invoice).
pub async fn subscribe_test_mode(
    tx: &mut TenantTx,
    actor: Actor,
    plan_code: &str,
) -> Result<BillingSummary> {
    actor.require(Capability::ManageBilling)?;
    let tier = PLAN_CATALOG
        .iter()
        .find(|p| p.code == plan_code && p.code != "trial")
        .ok_or_else(|| Error::Invalid("Choose starter, growth, or pro.".into()))?;

    let gst_rate_bps: i32 =
        sqlx::query_scalar("SELECT gst_rate_bps FROM organizations WHERE id = $1")
            .bind(tx.org_id())
            .fetch_one(tx.conn())
            .await?;
    let amount_paise = tier.price_paise;
    let gst_paise = (amount_paise * i64::from(gst_rate_bps) + 5_000) / 10_000;
    let total_paise = amount_paise + gst_paise;

    let sub_id = format!("test_sub_{}", &Uuid::new_v4().simple().to_string()[..12]);
    let pay_id = format!("test_pay_{}", &Uuid::new_v4().simple().to_string()[..12]);
    let invoice_no = format!(
        "NCRM-{}",
        Uuid::new_v4().simple().to_string()[..10].to_uppercase()
    );

    sqlx::query(
        "INSERT INTO subscriptions
            (org_id, plan_code, status, price_paise, current_period_start, current_period_end, cancel_at_period_end, gateway_subscription_id)
         VALUES ($1, $2, 'active', $3, now(), now() + interval '30 days', false, $4)
         ON CONFLICT (org_id) DO UPDATE
            SET plan_code = EXCLUDED.plan_code,
                status = 'active',
                price_paise = EXCLUDED.price_paise,
                current_period_start = now(),
                current_period_end = now() + interval '30 days',
                cancel_at_period_end = false,
                gateway_subscription_id = EXCLUDED.gateway_subscription_id,
                updated_at = now()",
    )
    .bind(tx.org_id())
    .bind(tier.code)
    .bind(amount_paise)
    .bind(&sub_id)
    .execute(tx.conn())
    .await?;

    sqlx::query(
        "INSERT INTO billing_invoices
            (org_id, invoice_no, plan_code, amount_paise, gst_paise, total_paise, status, gateway_payment_id, test_mode, paid_at)
         VALUES ($1, $2, $3, $4, $5, $6, 'paid', $7, true, now())",
    )
    .bind(tx.org_id())
    .bind(&invoice_no)
    .bind(tier.code)
    .bind(amount_paise)
    .bind(gst_paise)
    .bind(total_paise)
    .bind(&pay_id)
    .execute(tx.conn())
    .await?;

    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "billing.subscribed".into(),
            entity: "subscription".into(),
            entity_id: None,
            detail: json!({
                "plan_code": tier.code,
                "total_paise": total_paise,
                "test_mode": true,
            }),
        },
    )
    .await?;

    get_summary(tx, actor).await
}

pub async fn cancel(tx: &mut TenantTx, actor: Actor) -> Result<BillingSummary> {
    actor.require(Capability::ManageBilling)?;
    sqlx::query(
        "UPDATE subscriptions
            SET cancel_at_period_end = true, updated_at = now()
          WHERE org_id = $1",
    )
    .bind(tx.org_id())
    .execute(tx.conn())
    .await?;

    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "billing.cancelled".into(),
            entity: "subscription".into(),
            entity_id: None,
            detail: json!({ "cancel_at_period_end": true }),
        },
    )
    .await?;

    get_summary(tx, actor).await
}

pub async fn set_tax_profile(
    tx: &mut TenantTx,
    actor: Actor,
    edit: TaxProfileEdit,
) -> Result<BillingSummary> {
    actor.require(Capability::ManageBilling)?;
    if !(0..=5000).contains(&edit.gst_rate_bps) {
        return Err(Error::Invalid(
            "GST rate must be between 0% and 50% (0–5000 bps).".into(),
        ));
    }
    let gstin = edit
        .gstin
        .map(|g| g.trim().to_ascii_uppercase())
        .filter(|g| !g.is_empty());
    if let Some(ref g) = gstin {
        if g.len() != 15 || !g.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err(Error::Invalid(
                "GSTIN must be 15 alphanumeric characters.".into(),
            ));
        }
    }
    sqlx::query("UPDATE organizations SET gstin = $2, gst_rate_bps = $3 WHERE id = $1")
        .bind(tx.org_id())
        .bind(&gstin)
        .bind(edit.gst_rate_bps)
        .execute(tx.conn())
        .await?;

    get_summary(tx, actor).await
}

fn platform_http_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(StdDuration::from_secs(15))
        .connect_timeout(StdDuration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| Error::Invalid("Could not initialize billing HTTP client.".into()))
}

fn next_invoice_no() -> String {
    format!(
        "NCRM-{}",
        Uuid::new_v4().simple().to_string()[..10].to_uppercase()
    )
}

fn gst_split(amount_paise: i64, gst_rate_bps: i32) -> (i64, i64) {
    let gst_paise = (amount_paise * i64::from(gst_rate_bps) + 5_000) / 10_000;
    (gst_paise, amount_paise + gst_paise)
}

/// Create a live Razorpay hosted Subscription checkout without leaving a Postgres
/// transaction open across the external HTTP request.
pub async fn start_live_checkout(
    pool: &PgPool,
    org_id: Uuid,
    actor: Actor,
    cfg: &PlatformBillingConfig,
    plan_code: &str,
) -> Result<SubscriptionCheckoutResult> {
    actor.require(Capability::ManageBilling)?;
    let tier = PLAN_CATALOG
        .iter()
        .find(|p| p.code == plan_code && p.code != "trial")
        .ok_or_else(|| Error::Invalid("Choose starter, growth, or pro.".into()))?;
    let rzp_plan_id = cfg
        .rzp_plan_id(tier.code)
        .ok_or_else(|| Error::Invalid("Unknown billing plan.".into()))?;

    let client = platform_http_client()?;
    let url = format!("{}/subscriptions", cfg.api_base.trim_end_matches('/'));
    let resp = client
        .post(url)
        .basic_auth(&cfg.key_id, Some(&cfg.key_secret))
        .json(&json!({
            "plan_id": rzp_plan_id,
            "total_count": 120,
            "customer_notify": 1,
            "notes": {
                "org_id": org_id.to_string(),
                "plan_code": tier.code,
            }
        }))
        .send()
        .await
        .map_err(|_| Error::Invalid("Could not reach the billing gateway right now.".into()))?;
    if !resp.status().is_success() {
        return Err(Error::Invalid(
            "Billing gateway refused the subscription request.".into(),
        ));
    }
    let body: serde_json::Value = resp
        .json()
        .await
        .map_err(|_| Error::Invalid("Unexpected reply from billing gateway.".into()))?;
    let gateway_sub_id = body
        .get("id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| Error::Invalid("Billing gateway reply missing subscription id.".into()))?;
    let checkout_url = body
        .get("short_url")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| s.starts_with("https://"))
        .ok_or_else(|| Error::Invalid("Billing gateway reply missing checkout URL.".into()))?;

    let mut tx = TenantTx::begin(pool, org_id).await?;
    sqlx::query(
        "INSERT INTO subscriptions (org_id, gateway_subscription_id, gateway_checkout_url)
         VALUES ($1, $2, $3)
         ON CONFLICT (org_id) DO UPDATE
            SET gateway_subscription_id = EXCLUDED.gateway_subscription_id,
                gateway_checkout_url = EXCLUDED.gateway_checkout_url,
                updated_at = now()",
    )
    .bind(org_id)
    .bind(gateway_sub_id)
    .bind(checkout_url)
    .execute(tx.conn())
    .await?;

    audit::record(
        &mut tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "billing.checkout_created".into(),
            entity: "subscription".into(),
            entity_id: None,
            detail: json!({ "plan_code": tier.code }),
        },
    )
    .await?;
    let summary = get_summary_for_mode(&mut tx, actor, true).await?;
    tx.commit().await?;
    Ok(SubscriptionCheckoutResult {
        checkout_url: checkout_url.to_string(),
        summary,
    })
}

/// Cancel renewal both on the live billing gateway (if active on Razorpay) and in Postgres.
pub async fn cancel_with_gateway(
    pool: &PgPool,
    org_id: Uuid,
    actor: Actor,
    cfg: Option<&PlatformBillingConfig>,
) -> Result<BillingSummary> {
    actor.require(Capability::ManageBilling)?;
    let mut tx = TenantTx::begin(pool, org_id).await?;
    let gateway_sub_id: Option<String> =
        sqlx::query_scalar("SELECT gateway_subscription_id FROM subscriptions WHERE org_id = $1")
            .bind(org_id)
            .fetch_optional(tx.conn())
            .await?
            .flatten();
    tx.commit().await?;

    if let (Some(cfg), Some(sub_id)) = (cfg, gateway_sub_id.as_deref()) {
        if !sub_id.starts_with("test_sub_") {
            let client = platform_http_client()?;
            let url = format!(
                "{}/subscriptions/{}/cancel",
                cfg.api_base.trim_end_matches('/'),
                sub_id
            );
            let resp = client
                .post(url)
                .basic_auth(&cfg.key_id, Some(&cfg.key_secret))
                .json(&json!({ "cancel_at_cycle_end": 1 }))
                .send()
                .await
                .map_err(|_| {
                    Error::Invalid("Could not reach the billing gateway right now.".into())
                })?;
            if !resp.status().is_success() {
                return Err(Error::Invalid(
                    "Billing gateway could not schedule cancellation.".into(),
                ));
            }
        }
    }

    let mut tx = TenantTx::begin(pool, org_id).await?;
    let _ = cancel(&mut tx, actor).await?;
    let summary = get_summary_for_mode(&mut tx, actor, cfg.is_some()).await?;
    tx.commit().await?;
    Ok(summary)
}

/// Create a Razorpay payment link to purchase WhatsApp message wallet credits.
pub async fn start_wallet_checkout(
    pool: &PgPool,
    org_id: Uuid,
    actor: Actor,
    cfg: &PlatformBillingConfig,
    pack_code: &str,
) -> Result<WalletCheckoutResult> {
    actor.require(Capability::ManageBilling)?;
    let pack = WALLET_PACKS
        .iter()
        .find(|p| p.code == pack_code)
        .ok_or_else(|| Error::Invalid("Choose a valid message credit pack.".into()))?;

    let mut tx = TenantTx::begin(pool, org_id).await?;
    let (studio_name, gst_rate_bps): (String, i32) =
        sqlx::query_as("SELECT name, gst_rate_bps FROM organizations WHERE id = $1")
            .bind(org_id)
            .fetch_one(tx.conn())
            .await?;
    tx.commit().await?;

    let (gst_paise, total_paise) = gst_split(pack.price_paise, gst_rate_bps);
    let client = platform_http_client()?;
    let url = format!("{}/payment_links", cfg.api_base.trim_end_matches('/'));
    let resp = client
        .post(url)
        .basic_auth(&cfg.key_id, Some(&cfg.key_secret))
        .json(&json!({
            "amount": total_paise,
            "currency": "INR",
            "description": format!("{} ({})", pack.label, studio_name),
            "notify": { "sms": false, "email": false },
            "notes": {
                "org_id": org_id.to_string(),
                "kind": "wallet_topup",
                "pack_code": pack.code,
            }
        }))
        .send()
        .await
        .map_err(|_| Error::Invalid("Could not reach the billing gateway right now.".into()))?;
    if !resp.status().is_success() {
        return Err(Error::Invalid(
            "Billing gateway refused the credit pack link request.".into(),
        ));
    }
    let body: serde_json::Value = resp
        .json()
        .await
        .map_err(|_| Error::Invalid("Unexpected reply from billing gateway.".into()))?;
    let link_id = body
        .get("id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| Error::Invalid("Billing gateway reply missing link id.".into()))?;
    let short_url = body
        .get("short_url")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| s.starts_with("https://"))
        .ok_or_else(|| Error::Invalid("Billing gateway reply missing checkout URL.".into()))?;

    let mut tx = TenantTx::begin(pool, org_id).await?;
    let topup = sqlx::query_as::<_, WalletTopup>(
        "INSERT INTO wallet_topups
            (org_id, staff_id, credits, amount_paise, gst_paise, total_paise, provider_link_id, short_url)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
         RETURNING id, credits, amount_paise, gst_paise, total_paise,
                   provider_link_id, short_url, status, paid_at, created_at",
    )
    .bind(org_id)
    .bind(actor.staff_id)
    .bind(pack.credits)
    .bind(pack.price_paise)
    .bind(gst_paise)
    .bind(total_paise)
    .bind(link_id)
    .bind(short_url)
    .fetch_one(tx.conn())
    .await?;
    audit::record(
        &mut tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "messaging.wallet_checkout_created".into(),
            entity: "wallet_topup".into(),
            entity_id: Some(topup.id),
            detail: json!({ "credits": pack.credits, "total_paise": total_paise }),
        },
    )
    .await?;
    tx.commit().await?;

    Ok(WalletCheckoutResult {
        checkout_url: short_url.to_string(),
        topup,
    })
}

/// Reconcile verified Razorpay subscription & wallet top-up webhooks idempotently.
pub async fn process_webhook(
    pool: &PgPool,
    cfg: Option<&PlatformBillingConfig>,
    event_id_header: Option<&str>,
    raw_body: &[u8],
) -> Result<()> {
    let Ok(payload) = serde_json::from_slice::<serde_json::Value>(raw_body) else {
        return Ok(());
    };
    let event = payload
        .get("event")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    if event.is_empty() {
        return Ok(());
    }
    let event_id = event_id_header
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            let mut hasher = Sha256::new();
            hasher.update(raw_body);
            format!(
                "sha256:{}",
                hasher
                    .finalize()
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>()
            )
        });

    let seen: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM platform.billing_webhook_events WHERE event_id = $1)",
    )
    .bind(&event_id)
    .fetch_one(pool)
    .await?;
    if seen {
        return Ok(());
    }

    match event {
        "subscription.activated" | "subscription.charged" => {
            let Some(sub_entity) = payload.pointer("/payload/subscription/entity") else {
                return Ok(());
            };
            let Some(gateway_sub_id) = sub_entity.get("id").and_then(|v| v.as_str()) else {
                return Ok(());
            };
            let Some((org_id, current_plan)) = sqlx::query_as::<_, (Uuid, String)>(
                "SELECT org_id, plan_code FROM subscriptions WHERE gateway_subscription_id = $1",
            )
            .bind(gateway_sub_id)
            .fetch_optional(pool)
            .await?
            else {
                return Ok(());
            };

            let plan_from_id = sub_entity
                .get("plan_id")
                .and_then(|v| v.as_str())
                .and_then(|id| cfg.and_then(|c| c.plan_code_for_rzp_id(id)));
            let plan_from_notes = sub_entity
                .pointer("/notes/plan_code")
                .and_then(|v| v.as_str())
                .filter(|c| {
                    PLAN_CATALOG
                        .iter()
                        .any(|p| p.code == *c && p.code != "trial")
                });
            let plan_code = plan_from_id
                .or(plan_from_notes)
                .unwrap_or(current_plan.as_str());
            let tier_price = PLAN_CATALOG
                .iter()
                .find(|p| p.code == plan_code)
                .map(|p| p.price_paise)
                .unwrap_or(0);

            let period_start = sub_entity
                .get("current_start")
                .and_then(|v| v.as_i64())
                .and_then(|ts| OffsetDateTime::from_unix_timestamp(ts).ok())
                .unwrap_or_else(OffsetDateTime::now_utc);
            let period_end = sub_entity
                .get("current_end")
                .and_then(|v| v.as_i64())
                .and_then(|ts| OffsetDateTime::from_unix_timestamp(ts).ok())
                .unwrap_or_else(|| period_start + time::Duration::days(30));

            let mut tx = TenantTx::begin(pool, org_id).await?;
            sqlx::query(
                "UPDATE subscriptions
                    SET plan_code = $2,
                        status = 'active',
                        price_paise = $3,
                        current_period_start = $4,
                        current_period_end = $5,
                        cancel_at_period_end = false,
                        gateway_checkout_url = NULL,
                        updated_at = now()
                  WHERE org_id = $1",
            )
            .bind(org_id)
            .bind(plan_code)
            .bind(tier_price)
            .bind(period_start)
            .bind(period_end)
            .execute(tx.conn())
            .await?;

            if let Some(payment_id) = payload
                .pointer("/payload/payment/entity/id")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
            {
                let gst_rate_bps: i32 =
                    sqlx::query_scalar("SELECT gst_rate_bps FROM organizations WHERE id = $1")
                        .bind(org_id)
                        .fetch_one(tx.conn())
                        .await?;
                let (gst_paise, total_paise) = gst_split(tier_price, gst_rate_bps);
                sqlx::query(
                    "INSERT INTO billing_invoices
                        (org_id, invoice_no, plan_code, amount_paise, gst_paise, total_paise, status, gateway_payment_id, test_mode, paid_at)
                     VALUES ($1, $2, $3, $4, $5, $6, 'paid', $7, false, now())
                     ON CONFLICT (org_id, gateway_payment_id) WHERE gateway_payment_id IS NOT NULL DO NOTHING",
                )
                .bind(org_id)
                .bind(next_invoice_no())
                .bind(plan_code)
                .bind(tier_price)
                .bind(gst_paise)
                .bind(total_paise)
                .bind(payment_id)
                .execute(tx.conn())
                .await?;
            }
            audit::record(
                &mut tx,
                NewAuditEntry {
                    actor_staff_id: None,
                    action: format!("billing.{event}"),
                    entity: "subscription".into(),
                    entity_id: None,
                    detail: json!({ "plan_code": plan_code }),
                },
            )
            .await?;
            tx.commit().await?;
        }
        "subscription.pending" | "subscription.halted" => {
            let Some(gateway_sub_id) = payload
                .pointer("/payload/subscription/entity/id")
                .and_then(|v| v.as_str())
            else {
                return Ok(());
            };
            let Some(org_id): Option<Uuid> = sqlx::query_scalar(
                "SELECT org_id FROM subscriptions WHERE gateway_subscription_id = $1",
            )
            .bind(gateway_sub_id)
            .fetch_optional(pool)
            .await?
            else {
                return Ok(());
            };
            let mut tx = TenantTx::begin(pool, org_id).await?;
            sqlx::query(
                "UPDATE subscriptions SET status = 'past_due', updated_at = now() WHERE org_id = $1",
            )
            .bind(org_id)
            .execute(tx.conn())
            .await?;
            tx.commit().await?;
        }
        "subscription.cancelled" => {
            let Some(gateway_sub_id) = payload
                .pointer("/payload/subscription/entity/id")
                .and_then(|v| v.as_str())
            else {
                return Ok(());
            };
            let Some(org_id): Option<Uuid> = sqlx::query_scalar(
                "SELECT org_id FROM subscriptions WHERE gateway_subscription_id = $1",
            )
            .bind(gateway_sub_id)
            .fetch_optional(pool)
            .await?
            else {
                return Ok(());
            };
            let mut tx = TenantTx::begin(pool, org_id).await?;
            sqlx::query(
                "UPDATE subscriptions
                    SET status = 'cancelled', cancel_at_period_end = true, updated_at = now()
                  WHERE org_id = $1",
            )
            .bind(org_id)
            .execute(tx.conn())
            .await?;
            tx.commit().await?;
        }
        "payment_link.paid" => {
            let Some(link_id) = payload
                .pointer("/payload/payment_link/entity/id")
                .and_then(|v| v.as_str())
            else {
                return Ok(());
            };
            let Some(org_id): Option<Uuid> =
                sqlx::query_scalar("SELECT org_id FROM wallet_topups WHERE provider_link_id = $1")
                    .bind(link_id)
                    .fetch_optional(pool)
                    .await?
            else {
                return Ok(());
            };
            let mut tx = TenantTx::begin(pool, org_id).await?;
            let claimed: Option<(Uuid, i32, i64, i64, i64)> = sqlx::query_as(
                "UPDATE wallet_topups
                    SET status = 'paid', paid_at = now()
                  WHERE provider_link_id = $1 AND status = 'pending'
                 RETURNING id, credits, amount_paise, gst_paise, total_paise",
            )
            .bind(link_id)
            .fetch_optional(tx.conn())
            .await?;
            if let Some((topup_id, credits, amount_paise, gst_paise, total_paise)) = claimed {
                sqlx::query(
                    "INSERT INTO message_wallets (org_id, credits_balance)
                     VALUES ($1, 250)
                     ON CONFLICT (org_id) DO NOTHING",
                )
                .bind(org_id)
                .execute(tx.conn())
                .await?;
                sqlx::query(
                    "UPDATE message_wallets
                        SET credits_balance = credits_balance + $2, updated_at = now()
                      WHERE org_id = $1",
                )
                .bind(org_id)
                .bind(credits)
                .execute(tx.conn())
                .await?;
                sqlx::query(
                    "INSERT INTO wallet_entries (org_id, kind, credits, note)
                     VALUES ($1, 'top_up', $2, $3)",
                )
                .bind(org_id)
                .bind(credits)
                .bind(format!("Online pack purchase ({credits} credits)"))
                .execute(tx.conn())
                .await?;
                let pay_id = payload
                    .pointer("/payload/payment/entity/id")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(link_id);
                sqlx::query(
                    "INSERT INTO billing_invoices
                        (org_id, invoice_no, plan_code, amount_paise, gst_paise, total_paise, status, gateway_payment_id, test_mode, paid_at)
                     VALUES ($1, $2, 'wallet_topup', $3, $4, $5, 'paid', $6, false, now())
                     ON CONFLICT (org_id, gateway_payment_id) WHERE gateway_payment_id IS NOT NULL DO NOTHING",
                )
                .bind(org_id)
                .bind(next_invoice_no())
                .bind(amount_paise)
                .bind(gst_paise)
                .bind(total_paise)
                .bind(pay_id)
                .execute(tx.conn())
                .await?;
                audit::record(
                    &mut tx,
                    NewAuditEntry {
                        actor_staff_id: None,
                        action: "messaging.wallet_paid".into(),
                        entity: "wallet_topup".into(),
                        entity_id: Some(topup_id),
                        detail: json!({ "credits": credits, "total_paise": total_paise }),
                    },
                )
                .await?;
            }
            tx.commit().await?;
        }
        _ => {}
    }

    sqlx::query(
        "INSERT INTO platform.billing_webhook_events (event_id, event_type)
         VALUES ($1, $2)
         ON CONFLICT (event_id) DO NOTHING",
    )
    .bind(&event_id)
    .bind(event)
    .execute(pool)
    .await?;

    Ok(())
}
