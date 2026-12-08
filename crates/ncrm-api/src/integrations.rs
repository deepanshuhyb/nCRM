//! Accounting export, Google Sheets sync, API keys, webhooks, and `/v1/*` public API.

use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use ncrm_core::access::{Actor, Capability};
use ncrm_core::batches::{self, BatchSummary, ListQuery as BatchQuery};
use ncrm_core::db::TenantTx;
use ncrm_core::integrations::{
    self, ApiKey, ApiKeyContext, FailedWebhookDelivery, IssuedApiKey, NewApiKey, NewWebhook,
    SheetsDataset, StudioWebhook,
};
use ncrm_core::leads::{self, LeadSource, NewLead, StudioLead};
use ncrm_core::students::{self, ListQuery as StudentQuery, Page, StudentListItem};
use serde::Deserialize;
use serde_json::{json, Value};
use time::{Date, Duration};

use crate::error::ApiError;
use crate::extract::{parse_id, Body, Params, Staff};
use crate::AppState;

pub(crate) fn csv_response(filename: &str, body: String) -> Response {
    let disp = format!("attachment; filename=\"{filename}\"");
    let mut resp = Response::builder().status(StatusCode::OK);
    resp = resp
        .header(header::CONTENT_TYPE, "text/csv; charset=utf-8")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    if let Ok(v) = HeaderValue::from_str(&disp) {
        resp = resp.header(header::CONTENT_DISPOSITION, v);
    }
    resp.body(axum::body::Body::from(body))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

pub(crate) fn xlsx_response(filename: &str, body: Vec<u8>) -> Response {
    let disp = format!("attachment; filename=\"{filename}\"");
    let mut resp = Response::builder().status(StatusCode::OK);
    resp = resp
        .header(
            header::CONTENT_TYPE,
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        )
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    if let Ok(v) = HeaderValue::from_str(&disp) {
        resp = resp.header(header::CONTENT_DISPOSITION, v);
    }
    resp.body(axum::body::Body::from(body))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

#[derive(Debug, Deserialize)]
pub struct AccountingQuery {
    #[serde(default)]
    pub from: Option<Date>,
    #[serde(default)]
    pub to: Option<Date>,
    #[serde(default)]
    pub format: Option<String>,
}

/// `GET /reports/accounting?from=&to=&format=csv|json`
pub async fn accounting_export(
    State(state): State<AppState>,
    who: Staff,
    Params(q): Params<AccountingQuery>,
) -> Result<Response, ApiError> {
    who.require(Capability::ViewFinancials)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let today = tx.studio_today().await?;
    let from = q.from.unwrap_or_else(|| today - Duration::days(30));
    let to = q.to.unwrap_or(today);

    if q.format.as_deref() == Some("csv") {
        let csv = integrations::accounting_csv(&mut tx, who.actor(), from, to).await?;
        tx.commit().await?;
        return Ok(csv_response("ncrm-accounting-ledger.csv", csv));
    }
    let report = integrations::accounting_report(&mut tx, who.actor(), from, to).await?;
    tx.commit().await?;
    Ok(Json(report).into_response())
}

#[derive(Debug, Deserialize)]
pub struct SheetsQuery {
    pub dataset: SheetsDataset,
}

/// `GET /integrations/sheets?dataset=students|fees|attendance|leads`
pub async fn sheets_feed(
    State(state): State<AppState>,
    who: Staff,
    Params(q): Params<SheetsQuery>,
) -> Result<Response, ApiError> {
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let csv = integrations::sheets_feed(&mut tx, who.actor(), q.dataset).await?;
    tx.commit().await?;
    let name = match q.dataset {
        SheetsDataset::Students => "ncrm-sheets-students.csv",
        SheetsDataset::Fees => "ncrm-sheets-fees.csv",
        SheetsDataset::Attendance => "ncrm-sheets-attendance.csv",
        SheetsDataset::Leads => "ncrm-sheets-leads.csv",
    };
    Ok(csv_response(name, csv))
}

/// `GET /integrations/api-keys`
pub async fn list_api_keys(
    State(state): State<AppState>,
    who: Staff,
) -> Result<Json<Vec<ApiKey>>, ApiError> {
    who.require(Capability::ManageBilling)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let rows = integrations::list_api_keys(&mut tx, who.actor()).await?;
    tx.commit().await?;
    Ok(Json(rows))
}

/// `POST /integrations/api-keys`
pub async fn create_api_key(
    State(state): State<AppState>,
    who: Staff,
    Body(body): Body<NewApiKey>,
) -> Result<(StatusCode, Json<IssuedApiKey>), ApiError> {
    who.require(Capability::ManageBilling)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let created = integrations::create_api_key(&mut tx, who.actor(), body).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(created)))
}

/// `DELETE /integrations/api-keys/{id}`
pub async fn revoke_api_key(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    who.require(Capability::ManageBilling)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    integrations::revoke_api_key(&mut tx, who.actor(), id).await?;
    tx.commit().await?;
    Ok(Json(json!({ "revoked": true })))
}

/// `GET /integrations/webhooks`
pub async fn list_webhooks(
    State(state): State<AppState>,
    who: Staff,
) -> Result<Json<Vec<StudioWebhook>>, ApiError> {
    who.require(Capability::ManageBilling)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let rows = integrations::list_webhooks(&mut tx, who.actor()).await?;
    tx.commit().await?;
    Ok(Json(rows))
}

/// `POST /integrations/webhooks`
pub async fn create_webhook(
    State(state): State<AppState>,
    who: Staff,
    Body(body): Body<NewWebhook>,
) -> Result<(StatusCode, Json<StudioWebhook>), ApiError> {
    who.require(Capability::ManageBilling)?;
    let key = state.auth.encryption_key();
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let hook = integrations::create_webhook(
        &mut tx,
        who.actor(),
        &key,
        state.allow_loopback_webhooks,
        body,
    )
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(hook)))
}

/// `DELETE /integrations/webhooks/{id}`
pub async fn delete_webhook(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    who.require(Capability::ManageBilling)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    integrations::delete_webhook(&mut tx, who.actor(), id).await?;
    tx.commit().await?;
    Ok(Json(json!({ "deleted": true })))
}

/// `POST /integrations/webhooks/{id}/test`
pub async fn test_webhook(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    who.require(Capability::ManageBilling)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let delivery_id = integrations::trigger_test_webhook(&mut tx, who.actor(), id).await?;
    tx.commit().await?;
    Ok(Json(json!({ "queued": true, "delivery_id": delivery_id })))
}

/// `GET /integrations/webhooks/failures`
pub async fn list_webhook_failures(
    State(state): State<AppState>,
    who: Staff,
) -> Result<Json<Vec<FailedWebhookDelivery>>, ApiError> {
    who.require(Capability::ManageBilling)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let rows = integrations::list_failed_webhook_deliveries(&mut tx, who.actor()).await?;
    tx.commit().await?;
    Ok(Json(rows))
}

/// `POST /integrations/webhooks/deliveries/{id}/retry`
pub async fn retry_webhook_delivery(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    who.require(Capability::ManageBilling)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    integrations::retry_webhook_delivery(&mut tx, who.actor(), id).await?;
    tx.commit().await?;
    Ok(Json(json!({ "queued": true })))
}

// ------------------------------------------------------ Scoped /v1/* API

async fn auth_v1(
    state: &AppState,
    headers: &HeaderMap,
    required_scope: &str,
) -> Result<(ApiKeyContext, TenantTx, Actor), ApiError> {
    let raw = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .ok_or(ApiError::NotSignedIn)?;

    let ctx = integrations::authenticate_api_key(&state.pool, raw)
        .await?
        .ok_or(ApiError::NotSignedIn)?;

    if !ctx.has_scope(required_scope) {
        return Err(ApiError::NotAllowed);
    }

    let mut tx = TenantTx::begin(&state.pool, ctx.org_id).await?;
    ncrm_core::billing::require_feature(&mut tx, ncrm_core::billing::Feature::Integrations).await?;
    let Some(actor) = integrations::api_key_actor(&mut tx, &ctx).await? else {
        return Err(ApiError::NotSignedIn);
    };
    Ok((ctx, tx, actor))
}

/// `GET /v1/students`
pub async fn v1_students(
    State(state): State<AppState>,
    headers: HeaderMap,
    Params(q): Params<StudentQuery>,
) -> Result<Json<Page<StudentListItem>>, ApiError> {
    let (_ctx, mut tx, _actor) = auth_v1(&state, &headers, "students:read").await?;
    let page = students::list(&mut tx, q).await?;
    tx.commit().await?;
    Ok(Json(page))
}

/// `GET /v1/classes`
pub async fn v1_classes(
    State(state): State<AppState>,
    headers: HeaderMap,
    Params(q): Params<BatchQuery>,
) -> Result<Json<Vec<BatchSummary>>, ApiError> {
    let (_ctx, mut tx, _actor) = auth_v1(&state, &headers, "classes:read").await?;
    let rows = batches::list(&mut tx, q).await?;
    tx.commit().await?;
    Ok(Json(rows))
}

#[derive(Deserialize)]
pub struct V1NewLead {
    pub name: String,
    pub phone: String,
    #[serde(default)]
    pub interested_style: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub external_lead_id: Option<String>,
}

/// `POST /v1/leads`
pub async fn v1_create_lead(
    State(state): State<AppState>,
    headers: HeaderMap,
    Body(body): Body<V1NewLead>,
) -> Result<(StatusCode, Json<StudioLead>), ApiError> {
    let (_ctx, mut tx, _actor) = auth_v1(&state, &headers, "leads:write").await?;
    let lead = leads::capture(
        &mut tx,
        NewLead {
            name: body.name,
            phone: Some(body.phone),
            source: LeadSource::Form,
            interested_style: body.interested_style,
            notes: body.notes,
            external_lead_id: body.external_lead_id,
            ..Default::default()
        },
    )
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(lead)))
}

/// `GET /v1/sheets/{dataset}`
pub async fn v1_sheets(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(dataset): Path<String>,
) -> Result<Response, ApiError> {
    let ds = match dataset.as_str() {
        "students" => SheetsDataset::Students,
        "fees" => SheetsDataset::Fees,
        "attendance" => SheetsDataset::Attendance,
        "leads" => SheetsDataset::Leads,
        _ => {
            return Err(ApiError::Invalid(
                "Choose students, fees, attendance, or leads.".into(),
            ))
        }
    };
    let (_ctx, mut tx, actor) = auth_v1(&state, &headers, "reports:read").await?;
    let csv = integrations::sheets_feed(&mut tx, actor, ds).await?;
    tx.commit().await?;
    Ok(csv_response(&format!("ncrm-{dataset}.csv"), csv))
}
