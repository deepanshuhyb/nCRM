//! `/students`: students and their contacts. Owners, managers and front
//! desk. Instructors see the students of their own classes through
//! `/batches/{id}` instead, and never contacts.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use ncrm_core::access::Capability;
use ncrm_core::db::TenantTx;
use ncrm_core::students::{
    self, ConsentRequest, ContactSummary, ErasureJob, ListQuery, MergeContacts, NewContact,
    NewErasure, NewProgress, NewStudent, Page, ParentalConsent, RenameContact, StudentDetail,
    StudentEdit, StudentListItem, StudentProgress,
};
use serde::Deserialize;

use crate::error::ApiError;
use crate::extract::{parse_id, Body, Params, Staff};
use crate::AppState;

/// `GET /students?q=&status=&branch_id=&limit=&offset=`
pub async fn list(
    State(state): State<AppState>,
    who: Staff,
    Params(query): Params<ListQuery>,
) -> Result<Json<Page<StudentListItem>>, ApiError> {
    who.require(Capability::ManageStudents)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let page = students::list(&mut tx, query).await?;
    tx.commit().await?;
    Ok(Json(page))
}

/// `POST /students`
pub async fn create(
    State(state): State<AppState>,
    who: Staff,
    Body(body): Body<NewStudent>,
) -> Result<(StatusCode, Json<StudentDetail>), ApiError> {
    who.require(Capability::ManageStudents)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let created = students::create(&mut tx, who.actor(), body).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(created)))
}

/// `GET /students/{id}`
pub async fn get(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
) -> Result<Json<StudentDetail>, ApiError> {
    who.require(Capability::ManageStudents)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let detail = students::get(&mut tx, id).await?;
    tx.commit().await?;
    Ok(Json(detail))
}

#[derive(Deserialize)]
pub struct ApiStudentEdit {
    #[serde(flatten)]
    pub edit: StudentEdit,
    #[serde(default)]
    pub version: Option<i32>,
}

/// `PUT /students/{id}`
pub async fn update(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
    Body(body): Body<ApiStudentEdit>,
) -> Result<Json<StudentDetail>, ApiError> {
    who.require(Capability::ManageStudents)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let detail =
        students::update_with_version(&mut tx, who.actor(), id, body.edit, body.version).await?;
    tx.commit().await?;
    Ok(Json(detail))
}

/// `POST /students/{id}/contacts`
pub async fn add_contact(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
    Body(body): Body<NewContact>,
) -> Result<(StatusCode, Json<StudentDetail>), ApiError> {
    who.require(Capability::ManageStudents)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let detail = students::add_contact(&mut tx, who.actor(), id, body).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(detail)))
}

/// `DELETE /students/{id}/contacts/{contact_id}`
pub async fn remove_contact(
    State(state): State<AppState>,
    who: Staff,
    Path((id, contact_id)): Path<(String, String)>,
) -> Result<Json<StudentDetail>, ApiError> {
    who.require(Capability::ManageStudents)?;
    let id = parse_id(&id)?;
    let contact_id = parse_id(&contact_id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let detail = students::remove_contact(&mut tx, who.actor(), id, contact_id).await?;
    tx.commit().await?;
    Ok(Json(detail))
}

#[derive(Deserialize)]
pub struct ContactQuery {
    pub q: Option<String>,
}

/// `GET /contacts?q=`
pub async fn list_contacts(
    State(state): State<AppState>,
    who: Staff,
    Params(query): Params<ContactQuery>,
) -> Result<Json<Vec<ContactSummary>>, ApiError> {
    who.require(Capability::ManageStudents)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let rows = students::list_contacts(&mut tx, who.actor(), query.q.as_deref()).await?;
    tx.commit().await?;
    Ok(Json(rows))
}

/// `PUT /contacts/{id}`
pub async fn rename_contact(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
    Body(body): Body<RenameContact>,
) -> Result<Json<ContactSummary>, ApiError> {
    who.require(Capability::ManageStudents)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let updated = students::rename_contact(&mut tx, who.actor(), id, &body.name).await?;
    tx.commit().await?;
    Ok(Json(updated))
}

/// `POST /contacts/{id}/merge`
pub async fn merge_contacts(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
    Body(body): Body<MergeContacts>,
) -> Result<Json<ContactSummary>, ApiError> {
    who.require(Capability::ManageStudents)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let kept = students::merge_contacts(&mut tx, who.actor(), id, body.source_contact_id).await?;
    tx.commit().await?;
    Ok(Json(kept))
}

/// `GET /students/{id}/consent`
pub async fn list_consents(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
) -> Result<Json<Vec<ParentalConsent>>, ApiError> {
    who.require(Capability::ManageStudents)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let rows = students::list_consents(&mut tx, who.actor(), id).await?;
    tx.commit().await?;
    Ok(Json(rows))
}

/// `POST /students/{id}/consent`
pub async fn record_consent(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
    Body(body): Body<ConsentRequest>,
) -> Result<Json<StudentDetail>, ApiError> {
    who.require(Capability::ManageStudents)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let detail = students::record_consent(&mut tx, who.actor(), id, body).await?;
    tx.commit().await?;
    Ok(Json(detail))
}

/// `GET /erasure-jobs` (Owner only)
pub async fn list_erasure_jobs(
    State(state): State<AppState>,
    who: Staff,
) -> Result<Json<Vec<ErasureJob>>, ApiError> {
    who.require(Capability::ManageBilling)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let jobs = students::list_erasure_jobs(&mut tx, who.actor()).await?;
    tx.commit().await?;
    Ok(Json(jobs))
}

/// `POST /erasure-jobs` (Owner only — DPDP person erasure)
pub async fn erase_person(
    State(state): State<AppState>,
    who: Staff,
    Body(body): Body<NewErasure>,
) -> Result<Json<ErasureJob>, ApiError> {
    who.require(Capability::ManageBilling)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let job = students::erase_person(&mut tx, who.actor(), body.student_id, &body.reason).await?;
    tx.commit().await?;
    Ok(Json(job))
}

/// `GET /students/{id}/progress`
pub async fn list_progress(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
) -> Result<Json<Vec<StudentProgress>>, ApiError> {
    who.require(Capability::ViewStudio)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let rows = students::list_progress(&mut tx, who.actor(), id).await?;
    tx.commit().await?;
    Ok(Json(rows))
}

/// `POST /students/{id}/progress`
pub async fn add_progress(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
    Body(body): Body<NewProgress>,
) -> Result<(StatusCode, Json<StudentProgress>), ApiError> {
    who.require(Capability::ViewStudio)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let row = students::add_progress(&mut tx, who.actor(), id, body).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(row)))
}
