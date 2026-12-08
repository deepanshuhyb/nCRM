//! Work the background worker does on a timer, for every studio.
//!
//! This is the second place (after `auth`) allowed to look across
//! studios, and it does so for exactly one thing: the list of studio ids.
//! Everything a job then does for a studio happens inside that studio's
//! own `TenantTx`, under row-level security, exactly like a request.
//!
//! Jobs only do what a page load would also do (create today's sessions,
//! create this month's fees), so running them twice, or alongside someone
//! using the dashboard, changes nothing. They exist so the numbers are
//! right even on a day nobody opens the dashboard: an unmarked class is
//! still listed, the first of the month still creates the fees.

use sqlx::PgPool;
use time::Duration;
use uuid::Uuid;

use crate::db::TenantTx;
use crate::whatsapp::MessageSender;
use crate::{attendance, auth, fees, messaging, reports, telephony, Result};

/// Every studio's id. The one cross-studio query jobs make; it returns
/// ids only.
pub async fn studio_ids(pool: &PgPool) -> Result<Vec<Uuid>> {
    let ids = sqlx::query_scalar("SELECT id FROM organizations ORDER BY created_at, id")
        .fetch_all(pool)
        .await?;
    Ok(ids)
}

/// Studios with WhatsApp messages waiting to go out (queued, or claimed
/// by a sender that seems to have died). A cross-studio query; it returns
/// ids only, and exists so the worker doesn't open every studio every few
/// seconds to find most of them have nothing to send.
pub async fn studios_with_messages_to_send(pool: &PgPool) -> Result<Vec<Uuid>> {
    let ids = sqlx::query_scalar(
        "SELECT DISTINCT org_id FROM messages WHERE status IN ('queued', 'sending')",
    )
    .fetch_all(pool)
    .await?;
    Ok(ids)
}

/// What one pass over the outbox did.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Outbox {
    pub studios: usize,
    pub sent: u32,
    pub failed: u32,
    pub retrying: u32,
    /// Studios whose pass failed, with why.
    pub errors: Vec<(Uuid, String)>,
}

/// Send every studio's queued WhatsApp messages. The API sends a message
/// the moment it is written; this is the safety net for when that didn't
/// work (WhatsApp was unreachable, the API restarted) and for retries.
pub async fn send_messages(pool: &PgPool, sender: &MessageSender) -> Result<Outbox> {
    send_messages_with_key(pool, sender, None).await
}

/// Same as `send_messages`, passing `encryption_key` so studios with per-tenant
/// Embedded Signup WABA tokens send with their own credentials.
pub async fn send_messages_with_key(
    pool: &PgPool,
    sender: &MessageSender,
    encryption_key: Option<&[u8]>,
) -> Result<Outbox> {
    let ids = studios_with_messages_to_send(pool).await?;
    let mut done = Outbox {
        studios: ids.len(),
        ..Outbox::default()
    };
    for org_id in ids {
        match messaging::send_queued_with_key(pool, org_id, sender, encryption_key).await {
            Ok(sent) => {
                done.sent += sent.sent;
                done.failed += sent.failed;
                done.retrying += sent.retrying;
            }
            Err(err) => done.errors.push((org_id, err.to_string())),
        }
    }
    Ok(done)
}

/// What one housekeeping pass did.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Housekeeping {
    pub cleanup: auth::Cleanup,
    pub studios: usize,
    /// Monthly fees created across all studios.
    pub fees_created: u64,
    /// Studios whose pass failed, with why. One studio's failure doesn't
    /// stop the others.
    pub failed: Vec<(Uuid, String)>,
}

/// For one studio: make sure the last week's class meetings exist (so
/// unmarked ones show up), create this month's fees, refresh rollups, and run fee reminders.
pub async fn studio_upkeep(pool: &PgPool, org_id: Uuid) -> Result<u64> {
    let mut tx = TenantTx::begin(pool, org_id).await?;
    tx.lock_studio("upkeep").await?;
    let today = tx.studio_today().await?;
    attendance::ensure(&mut tx, today - Duration::days(7), today).await?;
    let fees_created = fees::ensure_current_month(&mut tx).await?;
    reports::refresh_rollups(&mut tx, today - Duration::days(7), today).await?;
    let _ = fees::run_reminders(&mut tx).await?;
    tx.commit().await?;
    Ok(fees_created)
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MorningSummaryPass {
    pub studios: usize,
    pub sent: u32,
    pub errors: Vec<(Uuid, String)>,
}

/// Queue once-per-day WhatsApp morning summaries for studios that opted in.
pub async fn send_morning_summaries(pool: &PgPool) -> Result<MorningSummaryPass> {
    let ids = studio_ids(pool).await?;
    let mut pass = MorningSummaryPass {
        studios: ids.len(),
        ..MorningSummaryPass::default()
    };
    for org_id in ids {
        let res: Result<u32> = async {
            let mut tx = TenantTx::begin(pool, org_id).await?;
            let count = reports::send_morning_summary_if_due(&mut tx).await?;
            tx.commit().await?;
            Ok(count)
        }
        .await;
        match res {
            Ok(n) => pass.sent += n,
            Err(err) => pass.errors.push((org_id, err.to_string())),
        }
    }
    Ok(pass)
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReminderPass {
    pub studios: usize,
    pub sent_whatsapp: u32,
    pub sent_template: u32,
    pub escalated: u32,
    pub fallback_recorded: u32,
    pub errors: Vec<(Uuid, String)>,
}

/// Evaluate fee reminder schedules across every studio, queuing WhatsApp notices
/// or recording desk fallbacks idempotently.
pub async fn send_fee_reminders(pool: &PgPool) -> Result<ReminderPass> {
    let ids = studio_ids(pool).await?;
    let mut pass = ReminderPass {
        studios: ids.len(),
        ..ReminderPass::default()
    };
    for org_id in ids {
        let res: Result<fees::ReminderCounts> = async {
            let mut tx = TenantTx::begin(pool, org_id).await?;
            let counts = fees::run_reminders(&mut tx).await?;
            tx.commit().await?;
            Ok(counts)
        }
        .await;
        match res {
            Ok(c) => {
                pass.sent_whatsapp += c.sent_whatsapp;
                pass.sent_template += c.sent_template;
                pass.escalated += c.escalated;
                pass.fallback_recorded += c.fallback_recorded;
            }
            Err(err) => pass.errors.push((org_id, err.to_string())),
        }
    }
    Ok(pass)
}

/// One full pass: tidy sign-in records, then upkeep for every studio.
pub async fn housekeeping(pool: &PgPool) -> Result<Housekeeping> {
    let cleanup = auth::cleanup(pool).await?;
    let ids = studio_ids(pool).await?;
    let mut done = Housekeeping {
        cleanup,
        studios: ids.len(),
        ..Housekeeping::default()
    };
    for org_id in ids {
        match studio_upkeep(pool, org_id).await {
            Ok(created) => done.fees_created += created,
            Err(err) => done.failed.push((org_id, err.to_string())),
        }
    }
    Ok(done)
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CallCampaignPass {
    pub studios: usize,
    pub dialed: u32,
    pub skipped: u32,
    pub failed: u32,
    pub errors: Vec<(Uuid, String)>,
}

/// Dispatch one small paced batch per studio that has a running outbound calling campaign.
pub async fn advance_call_campaigns(pool: &PgPool, secret_key: &[u8]) -> Result<CallCampaignPass> {
    let ids = telephony::studios_with_running_campaigns(pool).await?;
    let mut pass = CallCampaignPass {
        studios: ids.len(),
        ..CallCampaignPass::default()
    };
    for org_id in ids {
        match telephony::advance_campaign_batch(pool, org_id, secret_key, 20).await {
            Ok(step) => {
                pass.dialed += step.dialed;
                pass.skipped += step.skipped;
                pass.failed += step.failed;
            }
            Err(err) => pass.errors.push((org_id, err.to_string())),
        }
    }
    Ok(pass)
}
