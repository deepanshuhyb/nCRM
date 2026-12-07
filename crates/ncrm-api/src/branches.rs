//! `/branches` — the first studio-scoped resource. The pattern here is the
//! one every studio-scoped handler follows:
//!
//! 1. Take `Staff` (signed in, studio picked, still active).
//! 2. `require` the capability.
//! 3. Open `TenantTx` with the staff member's org id.
//! 4. Do the work and write the audit entry in the same transaction.
//! 5. Commit.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use ncrm_core::access::Capability;
use ncrm_core::audit::{self, NewAuditEntry};
use ncrm_core::branches::{self, Branch, BranchEdit, NewBranch};
use ncrm_core::db::TenantTx;
use ncrm_core::orgs::{self, Organization, StudioEdit};
use serde::Deserialize;
use serde_json::json;

use crate::error::ApiError;
use crate::extract::{parse_id, Body, Staff};
use crate::AppState;

#[derive(Deserialize)]
pub struct CreateBranch {
    pub name: String,
    pub address: Option<String>,
}

/// `GET /branches`
pub async fn list(
    State(state): State<AppState>,
    staff: Staff,
) -> Result<Json<Vec<Branch>>, ApiError> {
    staff.require(Capability::ViewStudio)?;
    let mut tx = TenantTx::begin(&state.pool, staff.0.org_id).await?;
    let all = branches::list(&mut tx).await?;
    tx.commit().await?;
    Ok(Json(all))
}

/// `POST /branches`
pub async fn create(
    State(state): State<AppState>,
    staff: Staff,
    Body(body): Body<CreateBranch>,
) -> Result<(StatusCode, Json<Branch>), ApiError> {
    staff.require(Capability::ManageBranches)?;
    if body.name.trim().is_empty() {
        return Err(ApiError::Invalid("Give the branch a name.".into()));
    }

    let mut tx = TenantTx::begin(&state.pool, staff.0.org_id).await?;
    let branch = branches::create(
        &mut tx,
        NewBranch {
            name: body.name,
            address: body.address,
            timezone: None,
        },
    )
    .await?;
    audit::record(
        &mut tx,
        NewAuditEntry {
            actor_staff_id: Some(staff.0.staff_id),
            action: "branch.created".into(),
            entity: "branch".into(),
            entity_id: Some(branch.id),
            detail: json!({ "name": branch.name, "address": branch.address }),
        },
    )
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(branch)))
}

/// `PUT /branches/{id}`
pub async fn update(
    State(state): State<AppState>,
    staff: Staff,
    Path(id): Path<String>,
    Body(body): Body<BranchEdit>,
) -> Result<Json<Branch>, ApiError> {
    staff.require(Capability::ManageBranches)?;
    let id = parse_id(&id)?;
    let mut tx = TenantTx::begin(&state.pool, staff.0.org_id).await?;
    let branch = branches::update(&mut tx, staff.actor(), id, body).await?;
    tx.commit().await?;
    Ok(Json(branch))
}

/// `GET /studio`
pub async fn studio(
    State(state): State<AppState>,
    staff: Staff,
) -> Result<Json<Organization>, ApiError> {
    staff.require(Capability::ViewStudio)?;
    let mut tx = TenantTx::begin(&state.pool, staff.0.org_id).await?;
    let org = orgs::current(&mut tx).await?;
    tx.commit().await?;
    Ok(Json(org))
}

/// `PUT /studio`
pub async fn update_studio(
    State(state): State<AppState>,
    staff: Staff,
    Body(body): Body<StudioEdit>,
) -> Result<Json<Organization>, ApiError> {
    staff.require(Capability::ManageBranches)?;
    let mut tx = TenantTx::begin(&state.pool, staff.0.org_id).await?;
    let org = orgs::update(&mut tx, staff.actor(), body).await?;
    tx.commit().await?;
    Ok(Json(org))
}
