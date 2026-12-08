//! `/calls/*`, `/studio/telephony`, and `/webhooks/telephony/{provider}` handlers.

use std::collections::HashMap;

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use ncrm_core::access::Capability;
use ncrm_core::db::TenantTx;
use ncrm_core::telephony::{
    self, CallCampaign, CallLog, CampaignAction, CampaignFilter, CampaignPreview, DialRequest,
    LogPatch, NewCampaign, RingingPopup, TelephonyEdit, TelephonySettings,
};
use ncrm_core::whatsapp::WebhookConfig;
use serde::Deserialize;
use uuid::Uuid;

use crate::error::ApiError;
use crate::extract::{parse_id, Body, Params, Staff};
use crate::AppState;

/// Dispatch an immediate kickoff pass for a running campaign without blocking the HTTP response.
fn advance_campaign_soon(state: &AppState, org_id: Uuid) {
    let pool = state.pool.clone();
    let key = state.auth.encryption_key();
    tokio::spawn(async move {
        match telephony::advance_campaign_kickoff(&pool, org_id, &key).await {
            Ok(pass) if pass.dialed > 0 || pass.failed > 0 => {
                tracing::info!(
                    %org_id,
                    pass.dialed,
                    pass.failed,
                    pass.skipped,
                    "campaign batch advanced"
                );
            }
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(%org_id, %error, "could not advance outbound call campaign")
            }
        }
    });
}

/// `GET /studio/telephony`
pub async fn get_settings(
    State(state): State<AppState>,
    who: Staff,
) -> Result<Json<TelephonySettings>, ApiError> {
    who.require(Capability::ManageBilling)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let got = telephony::settings(&mut tx, who.actor()).await?;
    tx.commit().await?;
    Ok(Json(got))
}

/// `PUT /studio/telephony`
pub async fn put_settings(
    State(state): State<AppState>,
    who: Staff,
    Body(edit): Body<TelephonyEdit>,
) -> Result<Json<TelephonySettings>, ApiError> {
    who.require(Capability::ManageBilling)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let key = state.auth.encryption_key();
    let got = telephony::save_settings(
        &mut tx,
        who.actor(),
        &key,
        state.allow_loopback_ai_base,
        edit,
    )
    .await?;
    tx.commit().await?;
    Ok(Json(got))
}

/// `POST /calls/dial`
pub async fn dial(
    State(state): State<AppState>,
    who: Staff,
    Body(req): Body<DialRequest>,
) -> Result<(StatusCode, Json<CallLog>), ApiError> {
    who.require(Capability::UseInbox)?;
    let key = state.auth.encryption_key();
    let log = telephony::dial_via_pool(&state.pool, who.0.org_id, who.actor(), &key, req).await?;
    Ok((StatusCode::CREATED, Json(log)))
}

/// `GET /calls/ringing`
pub async fn ringing(
    State(state): State<AppState>,
    who: Staff,
) -> Result<Json<Vec<RingingPopup>>, ApiError> {
    who.require(Capability::UseInbox)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let rows = telephony::list_ringing_popups(&mut tx, who.actor()).await?;
    tx.commit().await?;
    Ok(Json(rows))
}

#[derive(Deserialize)]
pub struct LogsQuery {
    #[serde(default)]
    pub limit: Option<i64>,
}

/// `GET /calls/logs`
pub async fn logs(
    State(state): State<AppState>,
    who: Staff,
    Params(q): Params<LogsQuery>,
) -> Result<Json<Vec<CallLog>>, ApiError> {
    who.require(Capability::UseInbox)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let rows = telephony::list_logs(&mut tx, who.actor(), q.limit.unwrap_or(50)).await?;
    tx.commit().await?;
    Ok(Json(rows))
}

/// `PATCH /calls/logs/{id}`
pub async fn patch_log(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
    Body(patch): Body<LogPatch>,
) -> Result<Json<CallLog>, ApiError> {
    who.require(Capability::UseInbox)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let updated = telephony::patch_log(&mut tx, who.actor(), id, patch).await?;
    tx.commit().await?;
    Ok(Json(updated))
}

/// `POST /calls/campaigns/preview`
pub async fn preview_campaign(
    State(state): State<AppState>,
    who: Staff,
    Body(filter): Body<CampaignFilter>,
) -> Result<Json<CampaignPreview>, ApiError> {
    who.require(Capability::UseInbox)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let preview = telephony::preview_campaign(&mut tx, who.actor(), filter).await?;
    tx.commit().await?;
    Ok(Json(preview))
}

/// `GET /calls/campaigns`
pub async fn list_campaigns(
    State(state): State<AppState>,
    who: Staff,
) -> Result<Json<Vec<CallCampaign>>, ApiError> {
    who.require(Capability::UseInbox)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let rows = telephony::list_campaigns(&mut tx, who.actor()).await?;
    tx.commit().await?;
    Ok(Json(rows))
}

/// `POST /calls/campaigns`
pub async fn create_campaign(
    State(state): State<AppState>,
    who: Staff,
    Body(req): Body<NewCampaign>,
) -> Result<(StatusCode, Json<CallCampaign>), ApiError> {
    who.require(Capability::UseInbox)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let camp = telephony::create_campaign(&mut tx, who.actor(), req).await?;
    tx.commit().await?;
    if camp.status == "running" {
        advance_campaign_soon(&state, who.0.org_id);
    }
    Ok((StatusCode::CREATED, Json(camp)))
}

#[derive(Deserialize)]
pub struct CampaignControlBody {
    pub action: CampaignAction,
}

/// `POST /calls/campaigns/{id}/action`
pub async fn control_campaign(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
    Body(body): Body<CampaignControlBody>,
) -> Result<Json<CallCampaign>, ApiError> {
    who.require(Capability::UseInbox)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let camp = telephony::control_campaign(&mut tx, who.actor(), id, body.action).await?;
    tx.commit().await?;
    if camp.status == "running" {
        advance_campaign_soon(&state, who.0.org_id);
    }
    Ok(Json(camp))
}

fn parse_webhook_fields(body: &[u8]) -> Option<HashMap<String, String>> {
    if let Ok(serde_json::Value::Object(map)) = serde_json::from_slice::<serde_json::Value>(body) {
        let mut out = HashMap::with_capacity(map.len());
        for (k, v) in map {
            let s = match v {
                serde_json::Value::String(s) => s,
                serde_json::Value::Number(n) => n.to_string(),
                _ => continue,
            };
            out.insert(k, s);
        }
        return Some(out);
    }
    let text = std::str::from_utf8(body).ok()?;
    if !text.contains('=') {
        return None;
    }
    let mut out = HashMap::new();
    for pair in text.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            out.insert(percent_decode_form(k), percent_decode_form(v));
        }
    }
    Some(out)
}

fn percent_decode_form(input: &str) -> String {
    let mut out = Vec::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                    out.push((h << 4) | l);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn pick<'a>(fields: &'a HashMap<String, String>, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|k| fields.get(*k))
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// `POST /webhooks/telephony/{provider}`: signed inbound/status callback from Twilio/Exotel/Ozonetel.
pub async fn webhook(
    Path(provider): Path<String>,
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, ApiError> {
    let Some(fields) = parse_webhook_fields(&body) else {
        return Ok(StatusCode::UNAUTHORIZED);
    };
    let to_phone = pick(&fields, &["To", "to", "Called", "CallTo", "to_phone"]);
    let from_phone = pick(
        &fields,
        &["From", "from", "Caller", "CallerId", "from_phone"],
    );
    let key = state.auth.encryption_key();
    let mut resolved = None;
    for candidate in [to_phone, from_phone].into_iter().flatten() {
        if let Some(hit) = telephony::resolve_webhook_studio(&state.pool, candidate, &key).await? {
            resolved = Some(hit);
            break;
        }
    }
    let Some((org_id, Some(secret))) = resolved else {
        return Ok(StatusCode::UNAUTHORIZED);
    };
    let sig = headers
        .get("x-webhook-signature")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let verifier = WebhookConfig {
        verify_token: String::new(),
        app_secret: secret,
    };
    if !verifier.signature_is_valid(&body, sig) {
        return Ok(StatusCode::UNAUTHORIZED);
    }

    let Some(call_sid) = pick(
        &fields,
        &["CallSid", "call_sid", "CallUUID", "sid", "call_id"],
    ) else {
        return Ok(StatusCode::OK);
    };
    let Some(from_val) = from_phone else {
        return Ok(StatusCode::OK);
    };
    let status = pick(
        &fields,
        &["CallStatus", "Status", "status", "event", "DialCallStatus"],
    )
    .unwrap_or("ringing");
    let duration_secs = pick(
        &fields,
        &[
            "CallDuration",
            "Duration",
            "ConversationDuration",
            "duration_secs",
        ],
    )
    .and_then(|d| d.parse::<i32>().ok());

    let mut tx = TenantTx::begin(&state.pool, org_id).await?;
    telephony::receive_telephony_webhook_with_duration(
        &mut tx,
        &provider,
        call_sid,
        from_val,
        to_phone,
        status,
        duration_secs,
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::OK)
}
