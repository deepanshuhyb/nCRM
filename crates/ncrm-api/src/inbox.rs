//! `/inbox/...` and `/messaging/settings`: the WhatsApp conversations
//! staff read and answer, and how the bot is set.

use axum::body::{Body as HttpBody, Bytes};
use axum::extract::{FromRequest, Path, Query, Request, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use ncrm_core::access::Capability;
use ncrm_core::db::TenantTx;
use ncrm_core::messaging::{
    self, AiSettingsEdit, Channel, Conversation, EntityMessages, LinkContact, MessageWallet,
    NewQuickReply, NewTemplate, QuickReply, QuickReplyEdit, Reply, SendMedia, SendTemplate,
    Settings, SettingsEdit, StartConversation, Thread, TopUpWallet, WaTemplate,
};
use ncrm_core::whatsapp::MessageSender;
use uuid::Uuid;

use crate::error::ApiError;
use crate::extract::{parse_id, Body, Params, Staff};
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

#[derive(serde::Deserialize)]
pub struct InboxFilterQuery {
    #[serde(default)]
    pub channel: Option<Channel>,
}

/// `GET /inbox`: conversations, the ones waiting for a person first.
pub async fn list(
    State(state): State<AppState>,
    who: Staff,
    Params(q): Params<InboxFilterQuery>,
) -> Result<Json<Vec<Conversation>>, ApiError> {
    who.require(Capability::UseInbox)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let inbox = messaging::inbox_filtered(&mut tx, who.actor(), q.channel).await?;
    tx.commit().await?;
    Ok(Json(inbox))
}

/// `POST /inbox/{id}/link-contact`: associate an E.164 phone onto an IG conversation.
pub async fn link_contact(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
    Body(body): Body<LinkContact>,
) -> Result<Json<Thread>, ApiError> {
    who.require(Capability::UseInbox)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let thread = messaging::link_conversation_contact(&mut tx, who.actor(), id, body).await?;
    tx.commit().await?;
    Ok(Json(thread))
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

#[derive(serde::Deserialize)]
pub struct MediaUploadQuery {
    #[serde(default)]
    pub filename: Option<String>,
    #[serde(default)]
    pub caption: Option<String>,
}

/// Raw binary upload extractor for `POST /inbox/{id}/media`. Refuses HTML form
/// encodings just like `/students/import` (`multipart/form-data`,
/// `application/x-www-form-urlencoded`, `text/plain`).
pub struct MediaUpload {
    pub mime_type: String,
    pub bytes: Bytes,
}

impl<S> FromRequest<S> for MediaUpload
where
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let mime_type = req
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(';').next())
            .map(|v| v.trim().to_ascii_lowercase())
            .unwrap_or_default();
        if !matches!(
            mime_type.as_str(),
            "image/jpeg"
                | "image/png"
                | "image/webp"
                | "application/pdf"
                | "audio/mpeg"
                | "audio/ogg"
                | "video/mp4"
        ) {
            return Err(ApiError::Invalid(
                "Allowed attachments: JPEG, PNG, WebP images, PDF, MP3/OGG audio, or MP4 video."
                    .into(),
            ));
        }
        let bytes = match Bytes::from_request(req, state).await {
            Ok(b) => b,
            Err(r) if r.status() == StatusCode::PAYLOAD_TOO_LARGE => {
                return Err(ApiError::TooLarge)
            }
            Err(_) => {
                return Err(ApiError::Invalid(
                    "The attachment didn't arrive in one piece. Try again.".into(),
                ))
            }
        };
        if bytes.is_empty() || bytes.len() > messaging::MAX_OUTBOUND_MEDIA_BYTES {
            return Err(if bytes.len() > messaging::MAX_OUTBOUND_MEDIA_BYTES {
                ApiError::TooLarge
            } else {
                ApiError::Invalid("Choose a non-empty attachment.".into())
            });
        }
        Ok(Self { mime_type, bytes })
    }
}

/// `GET /inbox/quick-replies`: saved quick-reply templates ordered for staff handover.
pub async fn list_quick_replies(
    State(state): State<AppState>,
    who: Staff,
) -> Result<Json<Vec<QuickReply>>, ApiError> {
    who.require(Capability::UseInbox)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let items = messaging::list_quick_replies(&mut tx, who.actor()).await?;
    tx.commit().await?;
    Ok(Json(items))
}

/// `POST /inbox/quick-replies`: create a saved quick-reply template.
pub async fn create_quick_reply(
    State(state): State<AppState>,
    who: Staff,
    Body(body): Body<NewQuickReply>,
) -> Result<(StatusCode, Json<QuickReply>), ApiError> {
    who.require(Capability::ManageMessaging)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let item = messaging::create_quick_reply(&mut tx, who.actor(), body).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(item)))
}

/// `PATCH /inbox/quick-replies/{id}`: edit an existing quick reply.
pub async fn update_quick_reply(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
    Body(body): Body<QuickReplyEdit>,
) -> Result<Json<QuickReply>, ApiError> {
    who.require(Capability::ManageMessaging)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let item = messaging::update_quick_reply(&mut tx, who.actor(), id, body).await?;
    tx.commit().await?;
    Ok(Json(item))
}

/// `DELETE /inbox/quick-replies/{id}`
pub async fn delete_quick_reply(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    who.require(Capability::ManageMessaging)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    messaging::delete_quick_reply(&mut tx, who.actor(), id).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /inbox/{id}/media?filename=&caption=`: upload and queue an attachment in-thread.
pub async fn upload_media(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
    Query(query): Query<MediaUploadQuery>,
    upload: MediaUpload,
) -> Result<(StatusCode, Json<Thread>), ApiError> {
    who.require(Capability::UseInbox)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let thread = messaging::send_media(
        &mut tx,
        who.actor(),
        id,
        SendMedia {
            mime_type: upload.mime_type,
            filename: query.filename.unwrap_or_default(),
            caption: query.caption,
            bytes: upload.bytes.to_vec(),
        },
    )
    .await?;
    tx.commit().await?;
    send_soon(&state, who.0.org_id);
    Ok((StatusCode::CREATED, Json(thread)))
}

/// `GET /students/{id}/messages`: communication log across linked contacts.
pub async fn student_messages(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
) -> Result<Json<EntityMessages>, ApiError> {
    who.require(Capability::ManageStudents)?;
    who.require(Capability::UseInbox)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let logs = messaging::student_messages(&mut tx, who.actor(), id).await?;
    tx.commit().await?;
    Ok(Json(logs))
}

/// `GET /leads/{id}/messages`: communication log matching a lead's phone/channel.
pub async fn lead_messages(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
) -> Result<Json<EntityMessages>, ApiError> {
    who.require(Capability::UseInbox)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let logs = messaging::lead_messages(&mut tx, who.actor(), id).await?;
    tx.commit().await?;
    Ok(Json(logs))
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
    let local_bytes = messaging::local_media_blob(&mut tx, who.actor(), id).await?;
    let studio_token = if local_bytes.is_none() {
        ncrm_core::orgs::decrypted_waba_token(&mut tx, &key).await?
    } else {
        None
    };
    tx.commit().await?;

    let (bytes, fetched_mime) = if let Some(bytes) = local_bytes {
        (bytes, "application/octet-stream".to_string())
    } else {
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
        (downloaded.bytes, downloaded.mime_type)
    };
    let raw_mime = db_mime.unwrap_or(fetched_mime);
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
        .body(HttpBody::from(bytes))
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
