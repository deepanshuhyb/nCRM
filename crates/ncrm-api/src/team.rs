//! `/staff` — the studio's team. Owners and managers only; the rules on who
//! may change whom live in `ncrm_core::staff`.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use ncrm_core::access::Capability;
use ncrm_core::auth;
use ncrm_core::db::TenantTx;
use ncrm_core::email;
use ncrm_core::staff::{self, NewStaff, Staff, StaffEdit, StaffRole};
use serde::Deserialize;
use uuid::Uuid;

use crate::error::ApiError;
use crate::extract::{parse_id, Body, Staff as Acting};
use crate::AppState;

#[derive(Deserialize)]
pub struct Hire {
    pub name: String,
    pub phone: String,
    #[serde(default)]
    pub email: Option<String>,
    pub role: StaffRole,
    pub branch_id: Option<Uuid>,
}

#[derive(Deserialize)]
pub struct StaffUpdateBody {
    pub name: String,
    pub phone: String,
    #[serde(default)]
    pub email: Option<String>,
    pub role: StaffRole,
    pub branch_id: Option<Uuid>,
    pub active: bool,
}

/// `GET /staff`
pub async fn list(
    State(state): State<AppState>,
    who: Acting,
) -> Result<Json<Vec<Staff>>, ApiError> {
    who.require(Capability::ManageStaff)?;
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let team = staff::list(&mut tx).await?;
    tx.commit().await?;
    Ok(Json(team))
}

/// `POST /staff`
pub async fn hire(
    State(state): State<AppState>,
    who: Acting,
    Body(body): Body<Hire>,
) -> Result<(StatusCode, Json<Staff>), ApiError> {
    who.require(Capability::ManageStaff)?;
    let clean_email = match body
        .email
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(auth::normalize_email(raw)?),
        None => None,
    };
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let mut hired = staff::hire(
        &mut tx,
        who.actor(),
        NewStaff {
            name: body.name,
            phone: body.phone,
            role: body.role,
            branch_id: body.branch_id,
        },
    )
    .await?;
    if let Some(ref em) = clean_email {
        hired = staff::set_email(&mut tx, hired.id, Some(em)).await?;
    }
    tx.commit().await?;

    if let Some(ref em) = clean_email {
        if let Ok(Some(pending)) =
            auth::ensure_invited_staff_account(&state.pool, &state.auth, &hired.phone, em).await
        {
            let sender = state.email_sender.clone();
            let origin = state.public_origin();
            tokio::spawn(async move {
                let msg = email::password_reset_email(
                    &pending.email,
                    &origin,
                    &pending.token,
                    &pending.code,
                );
                if let Err(e) = sender.send(msg).await {
                    tracing::error!(error = %e, "could not send staff invite setup email");
                }
            });
        }
    }
    Ok((StatusCode::CREATED, Json(hired)))
}

/// `PUT /staff/{id}`
pub async fn update(
    State(state): State<AppState>,
    who: Acting,
    Path(id): Path<String>,
    Body(body): Body<StaffUpdateBody>,
) -> Result<Json<Staff>, ApiError> {
    who.require(Capability::ManageStaff)?;
    let id = parse_id(&id)?;
    let clean_email = match body
        .email
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(auth::normalize_email(raw)?),
        None => None,
    };
    let mut tx = TenantTx::begin(&state.pool, who.0.org_id).await?;
    let updated = staff::update(
        &mut tx,
        who.actor(),
        id,
        StaffEdit {
            name: body.name,
            phone: body.phone,
            role: body.role,
            branch_id: body.branch_id,
            active: body.active,
        },
    )
    .await?;
    let updated = if body.email.is_some() {
        staff::set_email(&mut tx, id, clean_email.as_deref()).await?
    } else {
        updated
    };
    tx.commit().await?;
    Ok(Json(updated))
}
