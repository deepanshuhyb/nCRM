//! `/events`: workshops, recitals & studio showcase events.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use ncrm_core::access::Capability;
use ncrm_core::db::TenantTx;
use ncrm_core::events::{self, EventDetail, NewEvent, StudioEvent};
use serde::Deserialize;
use uuid::Uuid;

use crate::error::ApiError;
use crate::extract::{parse_id, Body, Staff};
use crate::AppState;

/// `GET /events`
pub async fn list(
    State(state): State<AppState>,
    who: Staff,
) -> Result<Json<Vec<StudioEvent>>, ApiError> {
    who.require(Capability::ViewStudio)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let all = events::list(&mut tx, who.actor()).await?;
    tx.commit().await?;
    Ok(Json(all))
}

/// `POST /events`
pub async fn create(
    State(state): State<AppState>,
    who: Staff,
    Body(body): Body<NewEvent>,
) -> Result<(StatusCode, Json<StudioEvent>), ApiError> {
    who.require(Capability::ManageClasses)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let ev = events::create(&mut tx, who.actor(), body).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(ev)))
}

/// `GET /events/{id}`
pub async fn get(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
) -> Result<Json<EventDetail>, ApiError> {
    who.require(Capability::ViewStudio)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let ev = events::get(&mut tx, who.actor(), id).await?;
    tx.commit().await?;
    Ok(Json(ev))
}

#[derive(Deserialize)]
pub struct RegisterBody {
    pub student_id: Uuid,
}

/// `POST /events/{id}/register`
pub async fn register(
    State(state): State<AppState>,
    who: Staff,
    Path(id): Path<String>,
    Body(body): Body<RegisterBody>,
) -> Result<(StatusCode, Json<EventDetail>), ApiError> {
    who.require(Capability::ManageStudents)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let ev = events::register(&mut tx, who.actor(), id, body.student_id).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(ev)))
}

#[derive(Deserialize)]
pub struct UpdateRegBody {
    pub status: String,
}

/// `PUT /events/{id}/registrations/{reg_id}`
pub async fn update_registration(
    State(state): State<AppState>,
    who: Staff,
    Path((id, reg_id)): Path<(String, String)>,
    Body(body): Body<UpdateRegBody>,
) -> Result<Json<EventDetail>, ApiError> {
    who.require(Capability::ManageStudents)?;
    let id = parse_id(&id)?;
    let reg_id = parse_id(&reg_id)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let ev = events::update_registration(&mut tx, who.actor(), id, reg_id, &body.status).await?;
    tx.commit().await?;
    Ok(Json(ev))
}
