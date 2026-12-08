//! Fees: `/fees/...`, `/payments`, `/charges`, and a student's
//! `/students/{id}/fees`, `/charges`, `/payments`.
//!
//! The front desk adds charges and takes payments. Cancelling either is
//! for owners and managers ("adjust fees"), with a reason.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::Json;
use ncrm_core::access::Capability;
use ncrm_core::db::TenantTx;
use ncrm_core::fees::{
    self, BackfillRequest, BackfillResult, Dues, DuesQuery, FeeOverviewQuery, FeeOverviewSummary,
    FeeSettings, FeeStatusFilter, FeesSummary, NewCharge, NewPayment, NewPaymentLink, PaymentLink,
    Payments, PaymentsQuery, RazorpaySettings, RazorpaySettingsEdit, Receipt, ReminderOverview,
    ReminderSettings, SendReceiptResult, StudentFees, Void, WaiveCharge,
};
use serde::Deserialize;

use crate::error::ApiError;
use crate::extract::{parse_id, Body, Params, Staff};
use crate::inbox::send_soon;
use crate::AppState;

#[derive(Debug, Default, Deserialize)]
pub struct SendReceiptBody {
    #[serde(default)]
    pub template_id: Option<uuid::Uuid>,
}

/// `GET /fees/summary`
pub async fn summary(
    State(state): State<AppState>,
    who: Staff,
) -> Result<Json<FeesSummary>, ApiError> {
    who.require(Capability::ManageFees)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let summary = fees::summary(&mut tx, who.actor()).await?;
    // Committed: the first look in a month creates that month's fees.
    tx.commit().await?;
    Ok(Json(summary))
}

/// `PUT /fees/settings`
pub async fn set_settings(
    State(state): State<AppState>,
    who: Staff,
    Body(body): Body<FeeSettings>,
) -> Result<Json<FeesSummary>, ApiError> {
    who.require(Capability::ManageClasses)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let summary = fees::set_settings(&mut tx, who.actor(), body).await?;
    tx.commit().await?;
    Ok(Json(summary))
}

/// `GET /fees/dues?branch_id=&q=&overdue_only=&limit=&offset=`
pub async fn dues(
    State(state): State<AppState>,
    who: Staff,
    Params(query): Params<DuesQuery>,
) -> Result<Json<Dues>, ApiError> {
    who.require(Capability::ManageFees)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let dues = fees::dues(&mut tx, who.actor(), query).await?;
    tx.commit().await?;
    Ok(Json(dues))
}

/// `GET /payments?from=&to=&limit=&offset=`
pub async fn payments(
    State(state): State<AppState>,
    who: Staff,
    Params(query): Params<PaymentsQuery>,
) -> Result<Json<Payments>, ApiError> {
    who.require(Capability::ManageFees)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let list = fees::payments(&mut tx, who.actor(), query).await?;
    tx.commit().await?;
    Ok(Json(list))
}

/// `GET /payments/{id}`: the receipt.
pub async fn receipt(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
) -> Result<Json<Receipt>, ApiError> {
    who.require(Capability::ManageFees)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let receipt = fees::receipt(&mut tx, who.actor(), id).await?;
    tx.commit().await?;
    Ok(Json(receipt))
}

/// `POST /payments/{id}/void`
pub async fn void_payment(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
    Body(body): Body<Void>,
) -> Result<Json<StudentFees>, ApiError> {
    who.require(Capability::AdjustFees)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let fees = fees::void_payment(&mut tx, who.actor(), id, body).await?;
    tx.commit().await?;
    Ok(Json(fees))
}

/// `POST /charges/{id}/void`
pub async fn void_charge(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
    Body(body): Body<Void>,
) -> Result<Json<StudentFees>, ApiError> {
    who.require(Capability::AdjustFees)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let fees = fees::void_charge(&mut tx, who.actor(), id, body).await?;
    tx.commit().await?;
    Ok(Json(fees))
}

/// `GET /students/{id}/fees`
pub async fn for_student(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
) -> Result<Json<StudentFees>, ApiError> {
    who.require(Capability::ManageFees)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let fees = fees::for_student(&mut tx, who.actor(), id).await?;
    tx.commit().await?;
    Ok(Json(fees))
}

/// `POST /students/{id}/charges`
pub async fn add_charge(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
    Body(body): Body<NewCharge>,
) -> Result<(StatusCode, Json<StudentFees>), ApiError> {
    who.require(Capability::ManageFees)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let fees = fees::add_charge(&mut tx, who.actor(), id, body).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(fees)))
}

/// `POST /students/{id}/payments`: returns the receipt.
pub async fn record_payment(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
    Body(body): Body<NewPayment>,
) -> Result<(StatusCode, Json<Receipt>), ApiError> {
    who.require(Capability::ManageFees)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let receipt = fees::record_payment(&mut tx, who.actor(), id, body).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(receipt)))
}

/// `POST /charges/{id}/waive`: record a discount or partial waiver.
pub async fn waive_charge(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
    Body(body): Body<WaiveCharge>,
) -> Result<Json<StudentFees>, ApiError> {
    who.require(Capability::AdjustFees)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let fees = fees::waive_charge(&mut tx, who.actor(), id, body).await?;
    tx.commit().await?;
    Ok(Json(fees))
}

/// `POST /fees/backfill`: create monthly charges for earlier months.
pub async fn backfill(
    State(state): State<AppState>,
    who: Staff,
    Body(body): Body<BackfillRequest>,
) -> Result<Json<BackfillResult>, ApiError> {
    who.require(Capability::ManageClasses)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let res = fees::backfill_months(&mut tx, who.actor(), body).await?;
    tx.commit().await?;
    Ok(Json(res))
}

/// `POST /payments/{id}/whatsapp`: send a receipt on WhatsApp.
pub async fn send_whatsapp_receipt(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
    Body(body): Body<SendReceiptBody>,
) -> Result<Json<SendReceiptResult>, ApiError> {
    who.require(Capability::ManageFees)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let res = fees::send_receipt_whatsapp(&mut tx, who.actor(), id, body.template_id).await?;
    tx.commit().await?;
    send_soon(&state, who.0.org_id);
    Ok(Json(res))
}

/// `GET /fees/razorpay`
pub async fn razorpay_settings(
    State(state): State<AppState>,
    who: Staff,
) -> Result<Json<RazorpaySettings>, ApiError> {
    who.require(Capability::ManageFees)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let res = fees::razorpay_settings(&mut tx, who.actor()).await?;
    tx.commit().await?;
    Ok(Json(res))
}

/// `PUT /fees/razorpay`
pub async fn set_razorpay_settings(
    State(state): State<AppState>,
    who: Staff,
    Body(body): Body<RazorpaySettingsEdit>,
) -> Result<Json<RazorpaySettings>, ApiError> {
    who.require(Capability::ManageBilling)?;
    let key = state.auth.encryption_key();
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let res = fees::set_razorpay_settings(&mut tx, who.actor(), &key, body).await?;
    tx.commit().await?;
    Ok(Json(res))
}

/// `POST /students/{id}/payment-links`
pub async fn create_payment_link(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
    Body(body): Body<NewPaymentLink>,
) -> Result<(StatusCode, Json<PaymentLink>), ApiError> {
    who.require(Capability::ManageFees)?;
    let id = parse_id(&id)?;
    let key = state.auth.encryption_key();
    let link = fees::create_payment_link(
        &state.pool,
        who.0.org_id,
        who.actor(),
        &key,
        &state.razorpay_base,
        id,
        body,
    )
    .await?;
    Ok((StatusCode::CREATED, Json(link)))
}

/// `GET /fees/reminders`
pub async fn reminders(
    State(state): State<AppState>,
    who: Staff,
) -> Result<Json<ReminderOverview>, ApiError> {
    who.require(Capability::ManageFees)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let ov = fees::reminder_overview(&mut tx, who.actor()).await?;
    tx.commit().await?;
    Ok(Json(ov))
}

/// `PUT /fees/reminders`
pub async fn set_reminders(
    State(state): State<AppState>,
    who: Staff,
    Body(body): Body<ReminderSettings>,
) -> Result<Json<ReminderOverview>, ApiError> {
    who.require(Capability::ManageClasses)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let ov = fees::set_reminder_settings(&mut tx, who.actor(), body).await?;
    tx.commit().await?;
    Ok(Json(ov))
}

/// `GET /fees/overview?month=YYYY-MM&status=all|paid|pending|overdue&branch_id=&q=`
pub async fn overview(
    State(state): State<AppState>,
    who: Staff,
    Params(query): Params<FeeOverviewQuery>,
) -> Result<Json<FeeOverviewSummary>, ApiError> {
    who.require(Capability::ManageFees)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let summary = fees::student_fee_dashboard(&mut tx, who.actor(), query).await?;
    tx.commit().await?;
    Ok(Json(summary))
}

#[derive(Debug, Deserialize)]
pub struct OverviewExportQuery {
    #[serde(default)]
    pub month: Option<String>,
    #[serde(default)]
    pub status: Option<FeeStatusFilter>,
    #[serde(default)]
    pub branch_id: Option<uuid::Uuid>,
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub format: Option<String>,
}

/// `GET /fees/overview/export?month=&status=&branch_id=&q=&format=csv|xlsx`
pub async fn export_overview(
    State(state): State<AppState>,
    who: Staff,
    Params(q): Params<OverviewExportQuery>,
) -> Result<Response, ApiError> {
    who.require(Capability::ManageFees)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let query = FeeOverviewQuery {
        month: q.month,
        status: q.status,
        branch_id: q.branch_id,
        q: q.q,
    };
    if q.format.as_deref() == Some("xlsx") {
        let bytes = fees::export_fee_overview_xlsx(&mut tx, who.actor(), query).await?;
        tx.commit().await?;
        return Ok(crate::integrations::xlsx_response(
            "ncrm-fee-recovery.xlsx",
            bytes,
        ));
    }
    let csv = fees::export_fee_overview_csv(&mut tx, who.actor(), query).await?;
    tx.commit().await?;
    Ok(crate::integrations::csv_response(
        "ncrm-fee-recovery.csv",
        csv,
    ))
}
