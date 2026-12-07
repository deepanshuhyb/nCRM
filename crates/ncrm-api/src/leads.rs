//! `/leads`, `/public/leads/{slug}`, and `/webhooks/leads`.

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use ncrm_core::access::Capability;
use ncrm_core::db::TenantTx;
use ncrm_core::leads::{self, ConvertLead, LeadSource, LeadStatus, NewLead, StudioLead};
use ncrm_core::orgs::{self, ChannelKind};
use ncrm_core::whatsapp::MessageSender;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::error::ApiError;
use crate::extract::{parse_id, Body, Params, Staff};
use crate::AppState;

#[derive(Deserialize)]
pub struct ListQuery {
    #[serde(default)]
    pub status: Option<LeadStatus>,
}

/// `GET /leads?status=`
pub async fn list(
    State(state): State<AppState>,
    who: Staff,
    Params(q): Params<ListQuery>,
) -> Result<Json<Vec<StudioLead>>, ApiError> {
    who.require(Capability::ManageStudents)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let rows = leads::list(&mut tx, who.actor(), q.status).await?;
    tx.commit().await?;
    Ok(Json(rows))
}

/// `POST /leads`
pub async fn create(
    State(state): State<AppState>,
    who: Staff,
    Body(body): Body<NewLead>,
) -> Result<(StatusCode, Json<StudioLead>), ApiError> {
    who.require(Capability::ManageStudents)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let row = leads::create(&mut tx, who.actor(), body).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(row)))
}

#[derive(Deserialize)]
pub struct StatusBody {
    pub status: LeadStatus,
    #[serde(default)]
    pub notes: Option<String>,
}

/// `PUT /leads/{id}/status`
pub async fn update_status(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
    Body(body): Body<StatusBody>,
) -> Result<Json<StudioLead>, ApiError> {
    who.require(Capability::ManageStudents)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let row = leads::update_status(&mut tx, who.actor(), id, body.status, body.notes).await?;
    tx.commit().await?;
    Ok(Json(row))
}

/// `POST /leads/{id}/convert`
pub async fn convert(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
    Body(body): Body<ConvertLead>,
) -> Result<Json<StudioLead>, ApiError> {
    who.require(Capability::ManageStudents)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let row = leads::convert_to_student(&mut tx, who.actor(), id, body).await?;
    tx.commit().await?;
    Ok(Json(row))
}

#[derive(Deserialize)]
pub struct PublicLeadForm {
    pub name: String,
    pub phone: String,
    #[serde(default)]
    pub interested_style: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub website: Option<String>,
}

/// `GET /public/leads/{slug}` — unauthenticated studio name lookup for the hosted inquiry page.
pub async fn public_studio(
    State(state): State<AppState>,
    Path(slug): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let org = orgs::find_by_slug(&state.pool, &slug)
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(Json(json!({
        "slug": org.slug,
        "studio_name": org.name,
    })))
}

/// `POST /public/leads/{slug}` — unauthenticated rate-limited website inquiry intake.
pub async fn public_form(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Body(body): Body<PublicLeadForm>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    if body
        .website
        .as_deref()
        .is_some_and(|w| !w.trim().is_empty())
    {
        return Err(ApiError::Invalid("Invalid form submission.".into()));
    }
    let org = orgs::find_by_slug(&state.pool, &slug)
        .await?
        .ok_or(ApiError::NotFound)?;
    let mut tx = TenantTx::begin(&state.pool, org.id).await?;
    let lead = leads::capture(
        &mut tx,
        NewLead {
            name: body.name,
            phone: body.phone,
            source: LeadSource::Form,
            interested_style: body.interested_style,
            notes: body.notes,
            branch_id: None,
            external_lead_id: None,
        },
    )
    .await?;
    tx.commit().await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "id": lead.id, "status": lead.status })),
    ))
}

/// `POST /webhooks/leads` — HMAC-signed Meta Lead Ads & Instagram lead intake.
/// Routes strictly using stored Meta Page ID or Instagram Account ID.
pub async fn meta_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, ApiError> {
    let Some(hook) = state.webhook.as_ref() else {
        return Ok(StatusCode::NOT_FOUND);
    };
    let sig = headers
        .get("x-hub-signature-256")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !hook.signature_is_valid(&body, sig) {
        return Ok(StatusCode::UNAUTHORIZED);
    }

    let Ok(json) = serde_json::from_slice::<Value>(&body) else {
        return Ok(StatusCode::OK);
    };
    let entries = json
        .get("entry")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten();

    for entry in entries {
        let entry_id = entry.get("id").and_then(|v| v.as_str()).unwrap_or("");
        for change in entry
            .get("changes")
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
        {
            let field = change.get("field").and_then(|v| v.as_str()).unwrap_or("");
            let val = change.get("value").unwrap_or(&Value::Null);
            if field == "leadgen" {
                let page_id = val
                    .get("page_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or(entry_id);
                let Some(org_id) =
                    orgs::studio_for_channel(&state.pool, ChannelKind::MetaPage, page_id).await?
                else {
                    continue;
                };
                let ext_id = val
                    .get("leadgen_id")
                    .and_then(|v| v.as_str())
                    .map(str::to_string);
                if let Some(phone) = val.get("phone_number").and_then(|v| v.as_str()) {
                    let name = val
                        .get("full_name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Meta Lead");
                    let style = val
                        .get("campaign_name")
                        .and_then(|v| v.as_str())
                        .map(str::to_string);
                    let mut tx = TenantTx::begin(&state.pool, org_id).await?;
                    let _ = leads::capture(
                        &mut tx,
                        NewLead {
                            name: name.to_string(),
                            phone: phone.to_string(),
                            source: LeadSource::MetaLeadAd,
                            interested_style: style,
                            notes: None,
                            branch_id: None,
                            external_lead_id: ext_id,
                        },
                    )
                    .await;
                    let _ = tx.commit().await;
                } else if let (Some(leadgen_id), MessageSender::Cloud(base_client)) =
                    (ext_id, &state.messages)
                {
                    let campaign_hint = val
                        .get("campaign_name")
                        .and_then(|v| v.as_str())
                        .map(str::to_string);
                    hydrate_meta_lead_soon(
                        &state,
                        org_id,
                        base_client.clone(),
                        leadgen_id,
                        campaign_hint,
                    );
                }
            } else if field == "instagram_lead" {
                let ig_id = val
                    .get("ig_account_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or(entry_id);
                let Some(org_id) =
                    orgs::studio_for_channel(&state.pool, ChannelKind::IgAccount, ig_id).await?
                else {
                    continue;
                };
                let Some(phone) = val.get("phone_number").and_then(|v| v.as_str()) else {
                    continue;
                };
                let name = val
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Instagram Lead");
                let ext_id = val
                    .get("lead_id")
                    .and_then(|v| v.as_str())
                    .map(str::to_string);
                let mut tx = TenantTx::begin(&state.pool, org_id).await?;
                let _ = leads::capture(
                    &mut tx,
                    NewLead {
                        name: name.to_string(),
                        phone: phone.to_string(),
                        source: LeadSource::Instagram,
                        interested_style: None,
                        notes: val
                            .get("notes")
                            .and_then(|v| v.as_str())
                            .map(str::to_string),
                        branch_id: None,
                        external_lead_id: ext_id,
                    },
                )
                .await;
                let _ = tx.commit().await;
            }
        }
    }

    Ok(StatusCode::OK)
}

fn hydrate_meta_lead_soon(
    state: &AppState,
    org_id: Uuid,
    base_client: ncrm_core::whatsapp::WhatsApp,
    leadgen_id: String,
    campaign_hint: Option<String>,
) {
    let pool = state.pool.clone();
    let key = state.auth.encryption_key();
    tokio::spawn(async move {
        let mut tx = match TenantTx::begin(&pool, org_id).await {
            Ok(tx) => tx,
            Err(err) => {
                tracing::warn!(%org_id, %err, "could not start tx for Meta lead hydration");
                return;
            }
        };
        let studio_tok = orgs::decrypted_waba_token(&mut tx, &key)
            .await
            .ok()
            .flatten();
        let _ = tx.commit().await;

        let client = match studio_tok.as_deref() {
            Some(tok) => base_client.with_token(tok),
            None => base_client,
        };
        let fetched = match client.fetch_lead(&leadgen_id).await {
            Ok(f) => f,
            Err(err) => {
                tracing::warn!(%org_id, %err, "Meta Graph lead fetch failed");
                return;
            }
        };
        let Some(phone) = fetched.phone_number else {
            return;
        };
        let name = fetched.full_name.unwrap_or_else(|| "Meta Lead".to_string());
        let style = fetched.campaign_name.or(campaign_hint);
        if let Ok(mut wtx) = TenantTx::begin(&pool, org_id).await {
            let _ = leads::capture(
                &mut wtx,
                NewLead {
                    name,
                    phone,
                    source: LeadSource::MetaLeadAd,
                    interested_style: style,
                    notes: None,
                    branch_id: None,
                    external_lead_id: Some(leadgen_id),
                },
            )
            .await;
            let _ = wtx.commit().await;
        }
    });
}
