//! `/reports/...` and `/batches/{id}/history`: the aggregates the
//! dashboard draws as graphs. Counts and sums, never names.

use axum::extract::{Path, State};
use axum::response::Response;
use axum::Json;
use ncrm_core::access::Capability;
use ncrm_core::db::TenantTx;
use ncrm_core::reports::{
    self, AttendanceQuery, DayAttendance, ExportKind, FeesReport, MeetingCount, MonthStudents,
    MonthlyRollup, MorningSummarySettings, RangeQuery, RangeReport,
};
use serde::Deserialize;
use time::Date;
use uuid::Uuid;

use crate::error::ApiError;
use crate::extract::{parse_id, Body, Params, Staff};
use crate::AppState;

#[derive(Debug, Deserialize)]
pub struct ExportQuery {
    pub kind: ExportKind,
    #[serde(default)]
    pub from: Option<Date>,
    #[serde(default)]
    pub to: Option<Date>,
    #[serde(default)]
    pub branch_id: Option<Uuid>,
    #[serde(default)]
    pub format: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct RollupQuery {
    #[serde(default)]
    pub months: Option<i64>,
    #[serde(default)]
    pub branch_id: Option<Uuid>,
}

#[derive(Debug, Deserialize)]
pub struct MorningSummaryEdit {
    pub enabled: bool,
}

/// `GET /reports/attendance?days=`
pub async fn attendance(
    State(state): State<AppState>,
    who: Staff,
    Params(query): Params<AttendanceQuery>,
) -> Result<Json<Vec<DayAttendance>>, ApiError> {
    who.require(Capability::ViewStudio)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let days = reports::attendance_by_day(&mut tx, who.actor(), query).await?;
    tx.commit().await?;
    Ok(Json(days))
}

/// `GET /reports/students`
pub async fn students(
    State(state): State<AppState>,
    who: Staff,
) -> Result<Json<Vec<MonthStudents>>, ApiError> {
    who.require(Capability::ViewStudio)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let months = reports::students_by_month(&mut tx, who.actor()).await?;
    tx.commit().await?;
    Ok(Json(months))
}

/// `GET /reports/fees`
pub async fn fees(State(state): State<AppState>, who: Staff) -> Result<Json<FeesReport>, ApiError> {
    who.require(Capability::ManageFees)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let report = reports::fees(&mut tx, who.actor()).await?;
    // Committed: like the fees pages, the first look in a month creates
    // that month's fees.
    tx.commit().await?;
    Ok(Json(report))
}

/// `GET /batches/{id}/history`
pub async fn class_history(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
) -> Result<Json<Vec<MeetingCount>>, ApiError> {
    who.require(Capability::ViewStudio)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let meetings = reports::class_history(&mut tx, who.actor(), id).await?;
    tx.commit().await?;
    Ok(Json(meetings))
}

/// `GET /reports/range?from=&to=`
pub async fn range(
    State(state): State<AppState>,
    who: Staff,
    Params(query): Params<RangeQuery>,
) -> Result<Json<RangeReport>, ApiError> {
    who.require(Capability::ViewStudio)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let report = reports::range(&mut tx, who.actor(), query).await?;
    tx.commit().await?;
    Ok(Json(report))
}

/// `GET /reports/export?kind=attendance|payments|dues&from=&to=&format=csv|xlsx`
pub async fn export(
    State(state): State<AppState>,
    who: Staff,
    Params(query): Params<ExportQuery>,
) -> Result<Response, ApiError> {
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let range_query = RangeQuery {
        from: query.from,
        to: query.to,
        branch_id: query.branch_id,
    };
    let kind_name = match query.kind {
        ExportKind::Attendance => "attendance",
        ExportKind::Payments => "payments",
        ExportKind::Dues => "dues",
    };
    if query.format.as_deref() == Some("xlsx") {
        let bytes = reports::export_xlsx(&mut tx, who.actor(), query.kind, range_query).await?;
        tx.commit().await?;
        return Ok(crate::integrations::xlsx_response(
            &format!("ncrm-{kind_name}-report.xlsx"),
            bytes,
        ));
    }
    let csv = reports::export_csv(&mut tx, who.actor(), query.kind, range_query).await?;
    tx.commit().await?;
    Ok(crate::integrations::csv_response(
        &format!("ncrm-{kind_name}-report.csv"),
        csv,
    ))
}

/// `GET /reports/morning-summary`
pub async fn morning_summary(
    State(state): State<AppState>,
    who: Staff,
) -> Result<Json<MorningSummarySettings>, ApiError> {
    who.require(Capability::ViewFinancials)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let ms = reports::morning_summary_settings(&mut tx, who.actor()).await?;
    tx.commit().await?;
    Ok(Json(ms))
}

/// `PUT /reports/morning-summary`
pub async fn set_morning_summary(
    State(state): State<AppState>,
    who: Staff,
    Body(body): Body<MorningSummaryEdit>,
) -> Result<Json<MorningSummarySettings>, ApiError> {
    who.require(Capability::ViewFinancials)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let ms = reports::set_morning_summary(&mut tx, who.actor(), body.enabled).await?;
    tx.commit().await?;
    Ok(Json(ms))
}

/// `GET /reports/monthly-rollup?months=&branch_id=`
pub async fn monthly_rollup(
    State(state): State<AppState>,
    who: Staff,
    Params(q): Params<RollupQuery>,
) -> Result<Json<Vec<MonthlyRollup>>, ApiError> {
    who.require(Capability::ViewStudio)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let rows =
        reports::monthly_rollup(&mut tx, who.actor(), q.months.unwrap_or(6), q.branch_id).await?;
    tx.commit().await?;
    Ok(Json(rows))
}
