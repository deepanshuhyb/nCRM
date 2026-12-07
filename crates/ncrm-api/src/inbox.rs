//! `/inbox/...` and `/messaging/settings`: the WhatsApp conversations
//! staff read and answer, and how the bot is set.

use axum::body::Body as HttpBody;
use axum::extract::{Path, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use ncrm_core::access::Capability;
use ncrm_core::db::TenantTx;
use ncrm_core::messaging::{
    self, AiSettingsEdit, Conversation, MessageWallet, NewTemplate, Reply, SendTemplate, Settings,
    SettingsEdit, StartConversation, Thread, TopUpWallet, WaTemplate,
};
use ncrm_core::whatsapp::MessageSender;
use uuid::Uuid;

use crate::error::ApiError;
use crate::extract::{parse_id, Body, Staff};
use crate::AppState;

/// Send a studio's queued messages now, without making the request wait.
/// The worker does the same on its own schedule, so a failure here only
/// delays a message; it is never lost.
pub fn send_soon(state: &AppState, org_id: Uuid) {
    let (pool, sender, key) = (
        state.pool.clone(),
        state.messages.clone(),
        state.auth.encryption_key(),
    );
    tokio::spawn(async move {
        match messaging::send_queued_with_key(&pool, org_id, &sender, Some(&key)).await {
            Ok(sent) if sent.failed > 0 || sent.retrying > 0 => {
                tracing::warn!(%org_id, sent.failed, sent.retrying, "some WhatsApp messages did not go out")
            }
            Ok(_) => {}
            // Counts and the error only: never a number or a message.
            Err(error) => {
                tracing::warn!(%org_id, %error, "could not send queued WhatsApp messages")
            }
        }
    });
}

/// `GET /inbox`: conversations, the ones waiting for a person first.
pub async fn list(
    State(state): State<AppState>,
    who: Staff,
) -> Result<Json<Vec<Conversation>>, ApiError> {
    who.require(Capability::UseInbox)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let inbox = messaging::inbox(&mut tx, who.actor()).await?;
    tx.commit().await?;
    Ok(Json(inbox))
}

/// `GET /inbox/{id}`: one conversation. Opening it marks it read.
pub async fn thread(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
) -> Result<Json<Thread>, ApiError> {
    who.require(Capability::UseInbox)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let thread = messaging::thread(&mut tx, who.actor(), id).await?;
    tx.commit().await?;
    Ok(Json(thread))
}

/// `POST /inbox/{id}/reply`: answer as the studio. The bot then stays
/// out of this conversation for a while.
pub async fn reply(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
    Body(body): Body<Reply>,
) -> Result<(StatusCode, Json<Thread>), ApiError> {
    who.require(Capability::UseInbox)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let thread = messaging::reply(&mut tx, who.actor(), id, body).await?;
    tx.commit().await?;
    send_soon(&state, who.0.org_id);
    Ok((StatusCode::CREATED, Json(thread)))
}

/// `POST /inbox/{id}/hand-back`: let the bot answer here again.
pub async fn hand_back(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
) -> Result<Json<Thread>, ApiError> {
    who.require(Capability::UseInbox)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let thread = messaging::hand_back(&mut tx, who.actor(), id).await?;
    tx.commit().await?;
    Ok(Json(thread))
}

async fn read_settings(state: &AppState, who: &Staff) -> Result<Settings, ApiError> {
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let settings = messaging::settings(
        &mut tx,
        who.actor(),
        state.messages.is_live(),
        state.ai.is_some(),
    )
    .await?;
    tx.commit().await?;
    Ok(settings)
}

/// `GET /messaging/settings`
pub async fn settings(
    State(state): State<AppState>,
    who: Staff,
) -> Result<Json<Settings>, ApiError> {
    who.require(Capability::UseInbox)?;
    Ok(Json(read_settings(&state, &who).await?))
}

/// `PUT /messaging/settings`: choose how the bot answers.
pub async fn set_settings(
    State(state): State<AppState>,
    who: Staff,
    Body(body): Body<SettingsEdit>,
) -> Result<Json<Settings>, ApiError> {
    who.require(Capability::ManageMessaging)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    messaging::set_bot_mode(&mut tx, who.actor(), body).await?;
    tx.commit().await?;
    Ok(Json(read_settings(&state, &who).await?))
}

/// `PUT /messaging/ai`: configure the studio's own AI provider & encrypted key.
pub async fn set_ai(
    State(state): State<AppState>,
    who: Staff,
    Body(body): Body<AiSettingsEdit>,
) -> Result<Json<Settings>, ApiError> {
    who.require(Capability::ManageMessaging)?;
    let key = state.auth.encryption_key();
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    messaging::set_ai_settings(
        &mut tx,
        who.actor(),
        &key,
        state.allow_loopback_ai_base,
        body,
    )
    .await?;
    tx.commit().await?;
    Ok(Json(read_settings(&state, &who).await?))
}

/// `GET /messaging/templates`
pub async fn list_templates(
    State(state): State<AppState>,
    who: Staff,
) -> Result<Json<Vec<WaTemplate>>, ApiError> {
    who.require(Capability::UseInbox)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let items = messaging::list_templates(&mut tx, who.actor()).await?;
    tx.commit().await?;
    Ok(Json(items))
}

/// `POST /messaging/templates`
pub async fn create_template(
    State(state): State<AppState>,
    who: Staff,
    Body(body): Body<NewTemplate>,
) -> Result<(StatusCode, Json<WaTemplate>), ApiError> {
    who.require(Capability::ManageMessaging)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let tpl = messaging::create_template(&mut tx, who.actor(), body).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(tpl)))
}

/// `DELETE /messaging/templates/{id}`
pub async fn delete_template(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    who.require(Capability::ManageMessaging)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    messaging::delete_template(&mut tx, who.actor(), id).await?;
    tx.commit().await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// `POST /inbox/start`: start a WhatsApp conversation with an approved template.
pub async fn start(
    State(state): State<AppState>,
    who: Staff,
    Body(body): Body<StartConversation>,
) -> Result<(StatusCode, Json<Thread>), ApiError> {
    who.require(Capability::UseInbox)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let thread = messaging::start_conversation(&mut tx, who.actor(), body).await?;
    tx.commit().await?;
    send_soon(&state, who.0.org_id);
    Ok((StatusCode::CREATED, Json(thread)))
}

/// `POST /inbox/{id}/template`: send an approved template in an existing thread.
pub async fn send_template(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
    Body(body): Body<SendTemplate>,
) -> Result<(StatusCode, Json<Thread>), ApiError> {
    who.require(Capability::UseInbox)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let thread = messaging::send_template_in_thread(&mut tx, who.actor(), id, body).await?;
    tx.commit().await?;
    send_soon(&state, who.0.org_id);
    Ok((StatusCode::CREATED, Json(thread)))
}

fn is_safe_inline_mime(mime: &str) -> bool {
    matches!(
        mime.split(';').next().unwrap_or(mime).trim(),
        "image/jpeg"
            | "image/png"
            | "image/webp"
            | "image/gif"
            | "audio/ogg"
            | "audio/mpeg"
            | "audio/mp4"
            | "audio/aac"
            | "audio/webm"
            | "video/mp4"
    )
}

fn safe_attachment_filename(raw: Option<&str>, mime: &str) -> String {
    let fallback = if mime == "application/pdf" {
        "document.pdf"
    } else {
        "attachment.bin"
    };
    let clean: String = raw
        .unwrap_or(fallback)
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .take(80)
        .collect();
    if clean.is_empty() {
        fallback.into()
    } else {
        clean
    }
}

/// `GET /inbox/media/{id}`: authenticated studio-scoped proxy for WhatsApp media.
pub async fn media(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    who.require(Capability::UseInbox)?;
    let id = parse_id(&id)?;
    let key = state.auth.encryption_key();
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let (media_id, db_mime, filename) = messaging::media_info(&mut tx, who.actor(), id).await?;
    let studio_token = ncrm_core::orgs::decrypted_waba_token(&mut tx, &key).await?;
    tx.commit().await?;

    let MessageSender::Cloud(base_client) = &state.messages else {
        return Err(ncrm_core::Error::Invalid(
            "Media downloads are available once WhatsApp Cloud API is connected.".into(),
        )
        .into());
    };
    let client = match studio_token.as_deref() {
        Some(tok) => base_client.with_token(tok),
        None => base_client.clone(),
    };
    let downloaded = client.download_media(&media_id).await.map_err(|_| {
        ncrm_core::Error::Invalid("Could not fetch media from WhatsApp right now.".into())
    })?;
    let raw_mime = db_mime.unwrap_or(downloaded.mime_type);
    let inline = is_safe_inline_mime(&raw_mime);
    let content_type = if inline {
        raw_mime.as_str()
    } else if raw_mime == "application/pdf" {
        "application/pdf"
    } else {
        "application/octet-stream"
    };

    let mut resp = Response::builder().status(StatusCode::OK);
    if let Ok(v) = HeaderValue::from_str(content_type) {
        resp = resp.header(header::CONTENT_TYPE, v);
    }
    resp = resp
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(header::CACHE_CONTROL, "private, max-age=300")
        .header(
            header::HeaderName::from_static("content-security-policy"),
            "default-src 'none'",
        );
    if inline {
        resp = resp.header(header::CONTENT_DISPOSITION, "inline");
    } else {
        let name = safe_attachment_filename(filename.as_deref(), content_type);
        let disp = format!("attachment; filename=\"{name}\"");
        if let Ok(v) = HeaderValue::from_str(&disp) {
            resp = resp.header(header::CONTENT_DISPOSITION, v);
        }
    }
    Ok(resp
        .body(HttpBody::from(downloaded.bytes))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()))
}

/// `GET /messaging/wallet`
pub async fn wallet(
    State(state): State<AppState>,
    who: Staff,
) -> Result<Json<MessageWallet>, ApiError> {
    who.require(Capability::ManageMessaging)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let w =
        messaging::wallet_for_mode(&mut tx, who.actor(), state.platform_billing.is_some()).await?;
    tx.commit().await?;
    Ok(Json(w))
}

/// `POST /messaging/wallet/top-up` (test/dev billing mode only).
pub async fn top_up_wallet(
    State(state): State<AppState>,
    who: Staff,
    Body(body): Body<TopUpWallet>,
) -> Result<Json<MessageWallet>, ApiError> {
    who.require(Capability::ManageBilling)?;
    if state.platform_billing.is_some() {
        return Err(ApiError::Invalid(
            "Direct credit grants are disabled in live mode. Use paid wallet checkout.".into(),
        ));
    }
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let w = messaging::top_up_wallet(&mut tx, who.actor(), body.credits, body.note).await?;
    tx.commit().await?;
    Ok(Json(w))
}

#[derive(serde::Deserialize)]
pub struct WalletCheckoutBody {
    pub pack_code: String,
}

/// `POST /messaging/wallet/checkout`: create a paid Razorpay link for WhatsApp credits.
pub async fn checkout_wallet(
    State(state): State<AppState>,
    who: Staff,
    Body(body): Body<WalletCheckoutBody>,
) -> Result<Json<ncrm_core::billing::WalletCheckoutResult>, ApiError> {
    who.require(Capability::ManageBilling)?;
    let Some(ref cfg) = state.platform_billing else {
        return Err(ApiError::Invalid(
            "Live Razorpay billing is not configured on this server.".into(),
        ));
    };
    let res = ncrm_core::billing::start_wallet_checkout(
        &state.pool,
        who.0.org_id,
        who.actor(),
        cfg,
        &body.pack_code,
    )
    .await?;
    Ok(Json(res))
}
