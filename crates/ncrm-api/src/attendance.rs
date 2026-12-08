//! `/sessions` and `/attendance`: today's classes, marking who came,
//! teacher check-in, drop-ins, cancelling, and alerts.
//!
//! Everyone can see the day's sessions. Marking needs "mark own
//! attendance" here (every role has it), and the core then checks the finer
//! rule: the front desk and up mark anything, an instructor only a session
//! they teach.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::Json;
use ncrm_core::access::Capability;
use ncrm_core::attendance::{
    self, Alerts, BookingOutcome, Cancel, CancelBookingOutcome, DayQuery, DropIn, Marks,
    NewBooking, NewSession, NewStaffLeave, SessionDetail, SessionEdit, SessionSummary,
    StaffLeaveItem, StaffLeaveQuery, StudentAttendance, TeacherAttendanceSummary, TeacherMark,
    TeacherSummaryQuery, TrialOutcome,
};
use ncrm_core::breaks::{self, NewBreak, StudentBreak};
use ncrm_core::db::TenantTx;
use serde::Deserialize;

use crate::error::ApiError;
use crate::extract::{parse_id, Body, Params, Staff};
use crate::AppState;

/// `GET /sessions?date=&branch_id=`
pub async fn day(
    State(state): State<AppState>,
    who: Staff,
    Params(query): Params<DayQuery>,
) -> Result<Json<Vec<SessionSummary>>, ApiError> {
    who.require(Capability::ViewStudio)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let sessions = attendance::day(&mut tx, who.actor(), query).await?;
    // Committed: looking at a day creates its sessions from the timetable.
    tx.commit().await?;
    Ok(Json(sessions))
}

/// `GET /sessions/{id}`
pub async fn get(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
) -> Result<Json<SessionDetail>, ApiError> {
    who.require(Capability::ViewStudio)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let detail = attendance::get(&mut tx, who.actor(), id).await?;
    tx.commit().await?;
    Ok(Json(detail))
}

/// `PUT /sessions/{id}/attendance`
pub async fn mark(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
    Body(body): Body<Marks>,
) -> Result<Json<SessionDetail>, ApiError> {
    who.require(Capability::MarkOwnAttendance)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let detail = attendance::mark(&mut tx, who.actor(), id, body).await?;
    tx.commit().await?;
    Ok(Json(detail))
}

/// `POST /sessions/{id}/drop-ins`
pub async fn add_drop_in(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
    Body(body): Body<DropIn>,
) -> Result<(StatusCode, Json<SessionDetail>), ApiError> {
    who.require(Capability::MarkOwnAttendance)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let detail = attendance::add_drop_in(&mut tx, who.actor(), id, body).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(detail)))
}

/// `DELETE /sessions/{id}/drop-ins/{student_id}`
pub async fn remove_drop_in(
    State(state): State<AppState>,
    who: Staff,
    Path((id, student_id)): Path<(String, String)>,
) -> Result<Json<SessionDetail>, ApiError> {
    who.require(Capability::MarkOwnAttendance)?;
    let id = parse_id(&id)?;
    let student_id = parse_id(&student_id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let detail = attendance::remove_drop_in(&mut tx, who.actor(), id, student_id).await?;
    tx.commit().await?;
    Ok(Json(detail))
}

/// `PUT /sessions/{id}/teacher`
pub async fn set_teacher(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
    Body(body): Body<TeacherMark>,
) -> Result<Json<SessionDetail>, ApiError> {
    who.require(Capability::MarkOwnAttendance)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let detail = attendance::set_teacher(&mut tx, who.actor(), id, body).await?;
    tx.commit().await?;
    Ok(Json(detail))
}

/// `POST /sessions/{id}/cancel`
pub async fn cancel(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
    Body(body): Body<Cancel>,
) -> Result<Json<SessionDetail>, ApiError> {
    who.require(Capability::MarkAnyAttendance)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let detail = attendance::cancel(&mut tx, who.actor(), id, body).await?;
    tx.commit().await?;
    Ok(Json(detail))
}

/// `POST /sessions/{id}/restore`
pub async fn restore(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
) -> Result<Json<SessionDetail>, ApiError> {
    who.require(Capability::MarkAnyAttendance)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let detail = attendance::restore(&mut tx, who.actor(), id).await?;
    tx.commit().await?;
    Ok(Json(detail))
}

/// `GET /attendance/alerts`
pub async fn alerts(State(state): State<AppState>, who: Staff) -> Result<Json<Alerts>, ApiError> {
    who.require(Capability::ViewStudio)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let alerts = attendance::alerts(&mut tx, who.actor()).await?;
    tx.commit().await?;
    Ok(Json(alerts))
}

/// `GET /students/{id}/attendance`
pub async fn for_student(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
) -> Result<Json<StudentAttendance>, ApiError> {
    who.require(Capability::ManageStudents)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let history = attendance::for_student(&mut tx, id).await?;
    tx.commit().await?;
    Ok(Json(history))
}

/// `POST /sessions`
pub async fn create(
    State(state): State<AppState>,
    who: Staff,
    Body(body): Body<NewSession>,
) -> Result<(StatusCode, Json<SessionDetail>), ApiError> {
    who.require(Capability::MarkAnyAttendance)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let detail = attendance::create_session(&mut tx, who.actor(), body).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(detail)))
}

/// `PUT /sessions/{id}`
pub async fn reschedule(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
    Body(body): Body<SessionEdit>,
) -> Result<Json<SessionDetail>, ApiError> {
    who.require(Capability::MarkAnyAttendance)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let detail = attendance::reschedule_session(&mut tx, who.actor(), id, body).await?;
    tx.commit().await?;
    Ok(Json(detail))
}

/// `POST /sessions/{id}/bookings`
pub async fn book(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
    Body(body): Body<NewBooking>,
) -> Result<(StatusCode, Json<BookingOutcome>), ApiError> {
    who.require(Capability::MarkAnyAttendance)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let outcome = attendance::book(&mut tx, who.actor(), id, body).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(outcome)))
}

/// `DELETE /bookings/{id}`
pub async fn cancel_booking(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
) -> Result<Json<CancelBookingOutcome>, ApiError> {
    who.require(Capability::MarkAnyAttendance)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let outcome = attendance::cancel_booking(&mut tx, who.actor(), id).await?;
    tx.commit().await?;
    Ok(Json(outcome))
}

/// `GET /students/{id}/breaks`
pub async fn list_breaks(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
) -> Result<Json<Vec<StudentBreak>>, ApiError> {
    who.require(Capability::ManageStudents)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let items = breaks::list_for_student(&mut tx, who.actor(), id).await?;
    tx.commit().await?;
    Ok(Json(items))
}

/// `POST /students/{id}/breaks`
pub async fn create_break(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
    Body(body): Body<NewBreak>,
) -> Result<(StatusCode, Json<StudentBreak>), ApiError> {
    who.require(Capability::ManageStudents)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let item = breaks::create(&mut tx, who.actor(), id, body).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(item)))
}

#[derive(Deserialize)]
pub struct TrialMarkBody {
    pub outcome: TrialOutcome,
}

/// `PUT /sessions/{id}/trials/{lead_id}`
pub async fn mark_trial(
    State(state): State<AppState>,
    who: Staff,
    Path((id, lead_id)): Path<(String, String)>,
    Body(body): Body<TrialMarkBody>,
) -> Result<Json<SessionDetail>, ApiError> {
    who.require(Capability::MarkOwnAttendance)?;
    let id = parse_id(&id)?;
    let lead_id = parse_id(&lead_id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let detail = attendance::mark_trial(&mut tx, who.actor(), id, lead_id, body.outcome).await?;
    tx.commit().await?;
    Ok(Json(detail))
}

/// `DELETE /breaks/{id}`
pub async fn remove_break(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    who.require(Capability::ManageStudents)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    breaks::remove(&mut tx, who.actor(), id).await?;
    tx.commit().await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// `GET /attendance/teachers/summary?from=&to=&branch_id=`
pub async fn teacher_summary(
    State(state): State<AppState>,
    who: Staff,
    Params(query): Params<TeacherSummaryQuery>,
) -> Result<Json<TeacherAttendanceSummary>, ApiError> {
    who.require(Capability::ViewStudio)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let sum = attendance::teacher_summary(&mut tx, who.actor(), query).await?;
    tx.commit().await?;
    Ok(Json(sum))
}

#[derive(Deserialize)]
pub struct TeacherExportQuery {
    #[serde(default)]
    pub from: Option<time::Date>,
    #[serde(default)]
    pub to: Option<time::Date>,
    #[serde(default)]
    pub branch_id: Option<uuid::Uuid>,
    #[serde(default)]
    pub format: Option<String>,
}

/// `GET /attendance/teachers/summary/export?from=&to=&branch_id=&format=csv|xlsx`
pub async fn export_teacher_summary(
    State(state): State<AppState>,
    who: Staff,
    Params(q): Params<TeacherExportQuery>,
) -> Result<Response, ApiError> {
    who.require(Capability::ViewStudio)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let query = TeacherSummaryQuery {
        from: q.from,
        to: q.to,
        branch_id: q.branch_id,
    };
    if q.format.as_deref() == Some("xlsx") {
        let bytes = attendance::export_teacher_summary_xlsx(&mut tx, who.actor(), query).await?;
        tx.commit().await?;
        return Ok(crate::integrations::xlsx_response(
            "ncrm-teacher-attendance.xlsx",
            bytes,
        ));
    }
    let csv = attendance::export_teacher_summary_csv(&mut tx, who.actor(), query).await?;
    tx.commit().await?;
    Ok(crate::integrations::csv_response(
        "ncrm-teacher-attendance.csv",
        csv,
    ))
}

/// `GET /attendance/teachers/leaves?from=&to=&staff_id=`
pub async fn list_teacher_leaves(
    State(state): State<AppState>,
    who: Staff,
    Params(query): Params<StaffLeaveQuery>,
) -> Result<Json<Vec<StaffLeaveItem>>, ApiError> {
    who.require(Capability::MarkOwnAttendance)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let rows = attendance::list_teacher_leaves(&mut tx, who.actor(), query).await?;
    tx.commit().await?;
    Ok(Json(rows))
}

/// `POST /attendance/teachers/leaves`
pub async fn add_teacher_leave(
    State(state): State<AppState>,
    who: Staff,
    Body(body): Body<NewStaffLeave>,
) -> Result<(StatusCode, Json<StaffLeaveItem>), ApiError> {
    who.require(Capability::MarkOwnAttendance)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let row = attendance::add_teacher_leave(&mut tx, who.actor(), body).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(row)))
}

/// `DELETE /attendance/teachers/leaves/{id}`
pub async fn delete_teacher_leave(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    who.require(Capability::MarkOwnAttendance)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    attendance::delete_teacher_leave(&mut tx, who.actor(), id).await?;
    tx.commit().await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}
