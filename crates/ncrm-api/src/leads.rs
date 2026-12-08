//! `/leads`, `/leads/export`, `/leads/import*`, `/public/leads/{slug}`,
//! `/webhooks/leads`, and `/webhooks/email-inbound`.

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::Response;
use axum::Json;
use ncrm_core::access::Capability;
use ncrm_core::attendance::{self, TrialSessionOption};
use ncrm_core::crypto;
use ncrm_core::db::TenantTx;
use ncrm_core::leads::{
    self, AnalyticsQuery, ConvertLead, InboundEmailPayload, LeadAnalytics, LeadSource, LeadStatus,
    NewLead, PatchLead, StudioLead,
};
use ncrm_core::leads_import::{self, LeadImportOptions, LeadImportResult, LeadPreview};
use ncrm_core::orgs::{self, ChannelKind};
use ncrm_core::whatsapp::MessageSender;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::error::ApiError;
use crate::extract::{parse_id, Body, Params, Staff};
use crate::import::Upload;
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

/// `PATCH /leads/{id}`
pub async fn patch(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
    Body(body): Body<PatchLead>,
) -> Result<Json<StudioLead>, ApiError> {
    who.require(Capability::ManageStudents)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let row = leads::patch(&mut tx, who.actor(), id, body).await?;
    tx.commit().await?;
    Ok(Json(row))
}

#[derive(Deserialize)]
pub struct BookTrialBody {
    pub session_id: Uuid,
    #[serde(default)]
    pub notes: Option<String>,
}

/// `POST /leads/{id}/trial`
pub async fn book_trial(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
    Body(body): Body<BookTrialBody>,
) -> Result<Json<StudioLead>, ApiError> {
    who.require(Capability::ManageStudents)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let row = leads::book_trial(&mut tx, who.actor(), id, body.session_id, body.notes).await?;
    tx.commit().await?;
    Ok(Json(row))
}

#[derive(Deserialize)]
pub struct TrialSessionsQuery {
    #[serde(default)]
    pub branch_id: Option<Uuid>,
}

/// `GET /leads/trial-sessions?branch_id=`
pub async fn trial_sessions(
    State(state): State<AppState>,
    who: Staff,
    Params(q): Params<TrialSessionsQuery>,
) -> Result<Json<Vec<TrialSessionOption>>, ApiError> {
    who.require(Capability::ManageStudents)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let rows = attendance::upcoming_trial_sessions(&mut tx, who.actor(), q.branch_id).await?;
    tx.commit().await?;
    Ok(Json(rows))
}

/// `GET /leads/analytics?from=&to=&branch_id=`
pub async fn analytics(
    State(state): State<AppState>,
    who: Staff,
    Params(q): Params<AnalyticsQuery>,
) -> Result<Json<LeadAnalytics>, ApiError> {
    who.require(Capability::ManageStudents)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let summary = leads::analytics(&mut tx, who.actor(), q).await?;
    tx.commit().await?;
    Ok(Json(summary))
}

#[derive(Deserialize)]
pub struct ExportLeadsQuery {
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub status: Option<LeadStatus>,
    #[serde(default)]
    pub branch_id: Option<Uuid>,
}

/// `GET /leads/export?format=csv|xlsx&status=&branch_id=`
pub async fn export(
    State(state): State<AppState>,
    who: Staff,
    Params(q): Params<ExportLeadsQuery>,
) -> Result<Response, ApiError> {
    who.require(Capability::ManageStudents)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    if q.format.as_deref() == Some("xlsx") {
        let bytes = leads::export_xlsx(&mut tx, who.actor(), q.status, q.branch_id).await?;
        tx.commit().await?;
        return Ok(crate::integrations::xlsx_response("ncrm-leads.xlsx", bytes));
    }
    let csv = leads::export_csv(&mut tx, who.actor(), q.status, q.branch_id).await?;
    tx.commit().await?;
    Ok(crate::integrations::csv_response("ncrm-leads.csv", csv))
}

async fn read_lead_sheet(bytes: Bytes) -> Result<ncrm_core::import::Sheet, ApiError> {
    tokio::task::spawn_blocking(move || leads_import::read_lead_sheet(&bytes))
        .await
        .map_err(|e| ApiError::Internal(format!("spreadsheet reader stopped: {e}")))?
        .map_err(ApiError::from)
}

/// `POST /leads/import/preview?branch_id=`
pub async fn import_preview(
    State(state): State<AppState>,
    who: Staff,
    Params(options): Params<LeadImportOptions>,
    Upload(bytes): Upload,
) -> Result<Json<LeadPreview>, ApiError> {
    who.require(Capability::ManageStudents)?;
    let sheet = read_lead_sheet(bytes).await?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let preview = leads_import::preview(&mut tx, who.actor(), &sheet, &options).await?;
    tx.rollback().await?;
    Ok(Json(preview))
}

/// `POST /leads/import?branch_id=`
pub async fn import_commit(
    State(state): State<AppState>,
    who: Staff,
    Params(options): Params<LeadImportOptions>,
    Upload(bytes): Upload,
) -> Result<(StatusCode, Json<LeadImportResult>), ApiError> {
    who.require(Capability::ManageStudents)?;
    let sheet = read_lead_sheet(bytes).await?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let res = leads_import::commit(&mut tx, who.actor(), &sheet, &options).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(res)))
}

#[derive(Deserialize)]
pub struct TemplateQuery {
    #[serde(default)]
    pub format: Option<String>,
}

/// `GET /leads/import/template?format=csv|xlsx`
pub async fn import_template(
    _who: Staff,
    Params(q): Params<TemplateQuery>,
) -> Result<Response, ApiError> {
    if q.format.as_deref() == Some("xlsx") {
        let bytes = leads_import::template_xlsx()?;
        return Ok(crate::integrations::xlsx_response(
            "ncrm-leads-template.xlsx",
            bytes,
        ));
    }
    let csv = leads_import::template_csv()?;
    Ok(crate::integrations::csv_response(
        "ncrm-leads-template.csv",
        csv,
    ))
}

#[derive(Deserialize)]
pub struct PublicLeadForm {
    pub name: String,
    #[serde(default)]
    pub phone: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub opportunity_name: Option<String>,
    #[serde(default)]
    pub society: Option<String>,
    #[serde(default)]
    pub branch_id: Option<Uuid>,
    #[serde(default)]
    pub interested_style: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub website: Option<String>,
}

/// `GET /public/leads/{slug}` — unauthenticated studio name, active branches & styles for inquiry page.
pub async fn public_studio(
    State(state): State<AppState>,
    Path(slug): Path<String>,
) -> Result<Json<ncrm_core::leads::PublicStudioMeta>, ApiError> {
    let meta = leads::public_studio_meta(&state.pool, &slug)
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(Json(meta))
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
            email: body.email,
            opportunity_name: body.opportunity_name,
            society: body.society,
            source: LeadSource::Form,
            interested_style: body.interested_style,
            notes: body.notes,
            branch_id: body.branch_id,
            ..Default::default()
        },
    )
    .await?;
    tx.commit().await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "id": lead.id, "status": lead.status })),
    ))
}

/// `POST /webhooks/email-inbound` — signed inbound Email-to-Lead intake (outside origin_guard).
pub async fn email_inbound_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, ApiError> {
    let Some(secret) = state.inbound_email_secret.as_deref() else {
        return Ok(StatusCode::NOT_FOUND);
    };
    let hmac_ok = headers
        .get("x-email-signature-256")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|sig| {
            let hex = sig.strip_prefix("sha256=").unwrap_or(sig);
            crypto::verify_hmac_sha256_hex(secret.as_bytes(), &body, hex)
        });
    let bearer_ok = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .is_some_and(|tok| crypto::verify_secret_constant_time(secret, tok.trim()));
    if !hmac_ok && !bearer_ok {
        return Ok(StatusCode::UNAUTHORIZED);
    }

    let Ok(payload) = serde_json::from_slice::<InboundEmailPayload>(&body) else {
        return Ok(StatusCode::OK);
    };
    let _ = leads::receive_inbound_email(&state.pool, payload).await?;
    Ok(StatusCode::OK)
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
                let phone = val
                    .get("phone_number")
                    .and_then(|v| v.as_str())
                    .map(str::to_string);
                let email = val
                    .get("email")
                    .and_then(|v| v.as_str())
                    .map(str::to_string);
                if phone.is_some() || email.is_some() {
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
                            phone,
                            email,
                            source: LeadSource::MetaLeadAd,
                            interested_style: style,
                            external_lead_id: ext_id,
                            ..Default::default()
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
                        LeadSource::MetaLeadAd,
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
                let phone = val
                    .get("phone_number")
                    .and_then(|v| v.as_str())
                    .map(str::to_string);
                let email = val
                    .get("email")
                    .and_then(|v| v.as_str())
                    .map(str::to_string);
                let ext_id = val
                    .get("lead_id")
                    .or_else(|| val.get("leadgen_id"))
                    .and_then(|v| v.as_str())
                    .map(str::to_string);
                if phone.is_some() || email.is_some() {
                    let name = val
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Instagram Lead");
                    let mut tx = TenantTx::begin(&state.pool, org_id).await?;
                    let _ = leads::capture(
                        &mut tx,
                        NewLead {
                            name: name.to_string(),
                            phone,
                            email,
                            source: LeadSource::Instagram,
                            source_tag: Some("IG-student".into()),
                            notes: val
                                .get("notes")
                                .and_then(|v| v.as_str())
                                .map(str::to_string),
                            external_lead_id: ext_id,
                            ..Default::default()
                        },
                    )
                    .await;
                    let _ = tx.commit().await;
                } else if let (Some(leadgen_id), MessageSender::Cloud(base_client)) =
                    (ext_id, &state.messages)
                {
                    hydrate_meta_lead_soon(
                        &state,
                        org_id,
                        base_client.clone(),
                        leadgen_id,
                        None,
                        LeadSource::Instagram,
                    );
                }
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
    source: LeadSource,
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
                    phone: Some(phone),
                    source,
                    interested_style: style,
                    external_lead_id: Some(leadgen_id),
                    ..Default::default()
                },
            )
            .await;
            let _ = wtx.commit().await;
        }
    });
}
