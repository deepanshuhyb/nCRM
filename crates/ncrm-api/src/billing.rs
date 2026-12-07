//! `/billing`: Owner-only studio subscription billing (test & live Razorpay) + GST invoices.

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use ncrm_core::access::Capability;
use ncrm_core::billing::{
    self, BillingInvoiceDetail, BillingSummary, SubscriptionCheckoutResult, TaxProfileEdit,
};
use ncrm_core::crypto::verify_hmac_sha256_hex;
use ncrm_core::db::TenantTx;
use serde::Deserialize;

use crate::error::ApiError;
use crate::extract::{parse_id, Body, Staff};
use crate::AppState;

#[derive(Deserialize)]
pub struct SubscribeBody {
    pub plan_code: String,
}

/// `GET /billing`
pub async fn get(
    State(state): State<AppState>,
    who: Staff,
) -> Result<Json<BillingSummary>, ApiError> {
    who.require(Capability::ManageBilling)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let summary =
        billing::get_summary_for_mode(&mut tx, who.actor(), state.platform_billing.is_some())
            .await?;
    tx.commit().await?;
    Ok(Json(summary))
}

/// `GET /billing/invoices/{id}`
pub async fn invoice(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
) -> Result<Json<BillingInvoiceDetail>, ApiError> {
    who.require(Capability::ManageBilling)?;
    let invoice_id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let detail = billing::get_invoice(&mut tx, who.actor(), invoice_id).await?;
    tx.commit().await?;
    Ok(Json(detail))
}

/// `POST /billing/subscribe` (test mode only; disabled when live Razorpay billing is active).
pub async fn subscribe(
    State(state): State<AppState>,
    who: Staff,
    Body(body): Body<SubscribeBody>,
) -> Result<Json<BillingSummary>, ApiError> {
    who.require(Capability::ManageBilling)?;
    if state.platform_billing.is_some() {
        return Err(ApiError::Invalid(
            "Test-mode subscription is disabled while live billing is enabled.".into(),
        ));
    }
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let summary = billing::subscribe_test_mode(&mut tx, who.actor(), &body.plan_code).await?;
    tx.commit().await?;
    Ok(Json(summary))
}

/// `POST /billing/checkout` (live Razorpay Subscriptions hosted checkout).
pub async fn checkout(
    State(state): State<AppState>,
    who: Staff,
    Body(body): Body<SubscribeBody>,
) -> Result<Json<SubscriptionCheckoutResult>, ApiError> {
    who.require(Capability::ManageBilling)?;
    let Some(ref cfg) = state.platform_billing else {
        return Err(ApiError::Invalid(
            "Live Razorpay billing is not configured on this server.".into(),
        ));
    };
    let res =
        billing::start_live_checkout(&state.pool, who.0.org_id, who.actor(), cfg, &body.plan_code)
            .await?;
    Ok(Json(res))
}

/// `POST /billing/cancel`
pub async fn cancel(
    State(state): State<AppState>,
    who: Staff,
) -> Result<Json<BillingSummary>, ApiError> {
    who.require(Capability::ManageBilling)?;
    let summary = billing::cancel_with_gateway(
        &state.pool,
        who.0.org_id,
        who.actor(),
        state.platform_billing.as_ref(),
    )
    .await?;
    Ok(Json(summary))
}

/// `PUT /billing/tax`
pub async fn set_tax(
    State(state): State<AppState>,
    who: Staff,
    Body(body): Body<TaxProfileEdit>,
) -> Result<Json<BillingSummary>, ApiError> {
    who.require(Capability::ManageBilling)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let _ = billing::set_tax_profile(&mut tx, who.actor(), body).await?;
    let summary =
        billing::get_summary_for_mode(&mut tx, who.actor(), state.platform_billing.is_some())
            .await?;
    tx.commit().await?;
    Ok(Json(summary))
}

/// `POST /webhooks/billing`: signed billing provider callback (test/live Razorpay).
pub async fn webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, ApiError> {
    let Some(ref secret) = state.billing_webhook_secret else {
        return Ok(StatusCode::NOT_FOUND);
    };
    let sig = headers
        .get("x-razorpay-signature")
        .or_else(|| headers.get("x-billing-signature"))
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("sha256=").or(Some(s)))
        .unwrap_or("");
    if !verify_hmac_sha256_hex(secret.as_bytes(), &body, sig) {
        return Ok(StatusCode::UNAUTHORIZED);
    }
    let event_id = headers
        .get("x-razorpay-event-id")
        .and_then(|v| v.to_str().ok());
    billing::process_webhook(
        &state.pool,
        state.platform_billing.as_ref(),
        event_id,
        &body,
    )
    .await?;
    Ok(StatusCode::OK)
}
