//! Branches: a studio's physical locations.

use serde::{Deserialize, Serialize};
use serde_json::json;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::access::{Actor, Capability};
use crate::audit::{self, NewAuditEntry};
use crate::db::TenantTx;
use crate::{validate, Error, Result};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct Branch {
    pub id: Uuid,
    pub org_id: Uuid,
    pub name: String,
    pub address: Option<String>,
    pub timezone: Option<String>,
    pub active: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, Default)]
pub struct NewBranch {
    pub name: String,
    pub address: Option<String>,
    pub timezone: Option<String>,
}

/// Everything editable about a branch, sent whole (PUT).
#[derive(Debug, Clone, Deserialize)]
pub struct BranchEdit {
    pub name: String,
    pub address: Option<String>,
    pub active: bool,
}

const COLUMNS: &str = "id, org_id, name, address, timezone, active, created_at";

pub async fn create(tx: &mut TenantTx, new: NewBranch) -> Result<Branch> {
    crate::billing::enforce_branch_quota(tx).await?;
    let org_id = tx.org_id();
    let name = validate::required(&new.name, 80, "Branch names")?;
    let address = validate::optional(new.address, 200, "Addresses")?;
    let branch = sqlx::query_as::<_, Branch>(sqlx::AssertSqlSafe(format!(
        "INSERT INTO branches (org_id, name, address, timezone)
         VALUES ($1, $2, $3, $4)
         RETURNING {COLUMNS}"
    )))
    .bind(org_id)
    .bind(&name)
    .bind(address)
    .bind(new.timezone)
    .fetch_one(tx.conn())
    .await?;
    Ok(branch)
}

/// All branches of the current studio, by name.
pub async fn list(tx: &mut TenantTx) -> Result<Vec<Branch>> {
    let branches = sqlx::query_as::<_, Branch>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM branches ORDER BY name"
    )))
    .fetch_all(tx.conn())
    .await?;
    Ok(branches)
}

/// One branch. Returns `NotFound` when it does not exist or belongs to
/// another studio.
pub async fn get(tx: &mut TenantTx, id: Uuid) -> Result<Branch> {
    let branch = sqlx::query_as::<_, Branch>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM branches WHERE id = $1"
    )))
    .bind(id)
    .fetch_one(tx.conn())
    .await?;
    Ok(branch)
}

/// Rename, update the address, or close/reopen a branch. Refuses closing a
/// branch while an active class still runs there.
pub async fn update(tx: &mut TenantTx, actor: Actor, id: Uuid, edit: BranchEdit) -> Result<Branch> {
    actor.require(Capability::ManageBranches)?;
    let name = validate::required(&edit.name, 80, "Branch names")?;
    let address = validate::optional(edit.address, 200, "Addresses")?;

    let existing = get(tx, id).await?;
    if !existing.active && edit.active {
        crate::billing::enforce_branch_quota(tx).await?;
    }
    let taken: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM branches
                         WHERE lower(name) = lower($1) AND id IS DISTINCT FROM $2)",
    )
    .bind(&name)
    .bind(id)
    .fetch_one(tx.conn())
    .await?;
    if taken {
        return Err(Error::Conflict(
            "There's already a branch with that name.".into(),
        ));
    }

    if !edit.active {
        let active_class: Option<String> = sqlx::query_scalar(
            "SELECT name FROM batches WHERE branch_id = $1 AND active ORDER BY name LIMIT 1",
        )
        .bind(id)
        .fetch_optional(tx.conn())
        .await?;
        if let Some(class_name) = active_class {
            return Err(Error::Invalid(format!(
                "{class_name} still meets at this branch. Archive or move it first."
            )));
        }
    }

    let branch = sqlx::query_as::<_, Branch>(sqlx::AssertSqlSafe(format!(
        "UPDATE branches SET name = $2, address = $3, active = $4
          WHERE id = $1
         RETURNING {COLUMNS}"
    )))
    .bind(id)
    .bind(&name)
    .bind(&address)
    .bind(edit.active)
    .fetch_one(tx.conn())
    .await?;

    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "branch.updated".into(),
            entity: "branch".into(),
            entity_id: Some(id),
            detail: json!({ "name": branch.name, "active": branch.active }),
        },
    )
    .await?;
    Ok(branch)
}
