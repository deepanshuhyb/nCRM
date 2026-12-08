//! Organizations: one per studio business.

use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::access::{Actor, Capability};
use crate::audit::{self, NewAuditEntry};
use crate::crypto;
use crate::db::TenantTx;
use crate::staff::Staff;
use crate::{phone, validate, Error, Result};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct Organization {
    pub id: Uuid,
    pub name: String,
    pub slug: String,
    pub timezone: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone)]
pub struct NewOrganization {
    pub name: String,
    /// Short lowercase handle, letters, digits and hyphens.
    pub slug: String,
    /// IANA timezone name. Defaults to Asia/Kolkata when `None`.
    pub timezone: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct StudioEdit {
    pub name: String,
    pub timezone: String,
}

#[derive(Debug, Clone)]
pub struct ProvisionStudio {
    pub name: String,
    pub slug: String,
    pub owner_phone: String,
    pub owner_name: String,
    pub timezone: Option<String>,
}

/// Create a studio.
///
/// This is the one write that cannot happen inside a studio's scope, because
/// the studio does not exist yet. It takes the pool directly and must only be
/// called from signup or support tooling.
pub async fn create(pool: &PgPool, new: NewOrganization) -> Result<Organization> {
    let org = sqlx::query_as::<_, Organization>(
        "INSERT INTO organizations (name, slug, timezone)
         VALUES ($1, $2, coalesce($3, 'Asia/Kolkata'))
         RETURNING id, name, slug, timezone, created_at",
    )
    .bind(new.name.trim())
    .bind(new.slug.trim().to_lowercase())
    .bind(new.timezone)
    .fetch_one(pool)
    .await?;
    Ok(org)
}

/// Create a new studio and its first owner inside one transaction.
///
/// Used by operator tooling (`ncrm-admin studio create`) until self-serve
/// signup exists. Like `create`, this runs across studios because the new
/// studio does not exist before this call.
pub async fn provision(pool: &PgPool, spec: ProvisionStudio) -> Result<(Organization, Staff)> {
    let tx = pool.begin().await?;
    let (org, owner, tenant_tx) = provision_in_tx(tx, spec).await?;
    tenant_tx.commit().await?;
    Ok((org, owner))
}

/// Provision a studio and first owner inside an existing owner transaction,
/// returning the `TenantTx` locked to the newly created studio.
pub(crate) async fn provision_in_tx(
    mut tx: sqlx::Transaction<'static, sqlx::Postgres>,
    spec: ProvisionStudio,
) -> Result<(Organization, Staff, TenantTx)> {
    let name = validate::required(&spec.name, 120, "Studio name")?;
    let slug = clean_slug(&spec.slug)?;
    let owner_name = validate::required(&spec.owner_name, 120, "Owner name")?;
    let owner_phone = phone::normalize(&spec.owner_phone)?;
    let tz = match spec
        .timezone
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(tz) => check_timezone(&mut *tx, tz).await?,
        None => "Asia/Kolkata".to_string(),
    };

    let org = sqlx::query_as::<_, Organization>(
        "INSERT INTO organizations (name, slug, timezone)
         VALUES ($1, $2, $3)
         RETURNING id, name, slug, timezone, created_at",
    )
    .bind(&name)
    .bind(&slug)
    .bind(&tz)
    .fetch_one(&mut *tx)
    .await?;

    // Switch into studio scope for creating the owner and audit entry so
    // the exact same RLS rules apply inside the rest of the transaction.
    let mut tenant_tx = TenantTx::from_owner_tx(tx, org.id).await?;

    let owner = sqlx::query_as::<_, Staff>(
        "INSERT INTO staff (org_id, branch_id, phone, name, role)
         VALUES ($1, NULL, $2, $3, 'owner')
         RETURNING id, org_id, branch_id, phone, email, name, role, active, created_at",
    )
    .bind(org.id)
    .bind(&owner_phone)
    .bind(&owner_name)
    .fetch_one(tenant_tx.conn())
    .await?;

    audit::record(
        &mut tenant_tx,
        NewAuditEntry {
            actor_staff_id: None,
            action: "organization.provisioned".into(),
            entity: "organization".into(),
            entity_id: Some(org.id),
            detail: json!({ "slug": org.slug, "owner_id": owner.id }),
        },
    )
    .await?;

    crate::messaging::seed_default_quick_replies(&mut tenant_tx).await?;

    Ok((org, owner, tenant_tx))
}

/// Find a studio by its slug. Like `create`, this runs outside any studio,
/// so it is only for signup and support or development tooling.
pub async fn find_by_slug(pool: &PgPool, slug: &str) -> Result<Option<Organization>> {
    let org = sqlx::query_as::<_, Organization>(
        "SELECT id, name, slug, timezone, created_at FROM organizations WHERE slug = $1",
    )
    .bind(slug.trim().to_lowercase())
    .fetch_optional(pool)
    .await?;
    Ok(org)
}

/// The studio this transaction is scoped to.
pub async fn current(tx: &mut TenantTx) -> Result<Organization> {
    let org = sqlx::query_as::<_, Organization>(
        "SELECT id, name, slug, timezone, created_at FROM organizations",
    )
    .fetch_one(tx.conn())
    .await?;
    Ok(org)
}

/// Rename the current studio.
pub async fn rename(tx: &mut TenantTx, name: &str) -> Result<Organization> {
    let name = validate::required(name, 120, "Studio name")?;
    let org = sqlx::query_as::<_, Organization>(
        "UPDATE organizations SET name = $1
         RETURNING id, name, slug, timezone, created_at",
    )
    .bind(&name)
    .fetch_one(tx.conn())
    .await?;
    Ok(org)
}

/// Update the studio's name and timezone.
pub async fn update(tx: &mut TenantTx, actor: Actor, edit: StudioEdit) -> Result<Organization> {
    actor.require(Capability::ManageBranches)?;
    let name = validate::required(&edit.name, 120, "Studio name")?;
    let raw_tz = validate::required(&edit.timezone, 80, "Timezone")?;
    let tz = check_timezone(tx.conn(), &raw_tz).await?;

    let before = current(tx).await?;
    let org = sqlx::query_as::<_, Organization>(
        "UPDATE organizations SET name = $2, timezone = $3
          WHERE id = $1
         RETURNING id, name, slug, timezone, created_at",
    )
    .bind(tx.org_id())
    .bind(&name)
    .bind(&tz)
    .fetch_one(tx.conn())
    .await?;

    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "organization.updated".into(),
            entity: "organization".into(),
            entity_id: Some(org.id),
            detail: json!({
                "name_changed": before.name != org.name,
                "timezone_changed": before.timezone != org.timezone,
            }),
        },
    )
    .await?;
    Ok(org)
}

pub(crate) fn clean_slug(raw: &str) -> Result<String> {
    let slug = raw.trim().to_lowercase();
    let valid = !slug.is_empty()
        && slug.len() <= 64
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !slug.starts_with('-')
        && !slug.ends_with('-');
    if !valid {
        return Err(Error::Invalid(
            "Studio handles use lowercase letters, digits and hyphens (e.g. rhythm-house).".into(),
        ));
    }
    Ok(slug)
}

/// Map legacy IANA aliases emitted by browsers (notably `Asia/Calcutta` on
/// Chrome/macOS) to the canonical names present in Alpine/PostgreSQL `tzdata`.
pub fn canonical_timezone_name(raw: &str) -> &str {
    match raw.trim() {
        "Asia/Calcutta" | "Asia/Bombay" | "Asia/Madras" => "Asia/Kolkata",
        "Asia/Rangoon" => "Asia/Yangon",
        "Asia/Saigon" => "Asia/Ho_Chi_Minh",
        "Asia/Katmandu" => "Asia/Kathmandu",
        "Asia/Dacca" => "Asia/Dhaka",
        "Europe/Kiev" => "Europe/Kyiv",
        "America/Buenos_Aires" => "America/Argentina/Buenos_Aires",
        "Pacific/Enderbury" => "Pacific/Kanton",
        "Etc/GMT" => "UTC",
        other => other,
    }
}

async fn check_timezone<'c, E>(executor: E, raw: &str) -> Result<String>
where
    E: sqlx::Executor<'c, Database = sqlx::Postgres>,
{
    let tz = canonical_timezone_name(raw);
    if tz.is_empty() || tz.chars().count() > 80 {
        return Err(Error::Invalid(
            "Choose a real timezone name, like Asia/Kolkata.".into(),
        ));
    }
    let valid: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM pg_timezone_names WHERE name = $1)")
            .bind(tz)
            .fetch_one(executor)
            .await?;
    if !valid {
        return Err(Error::Invalid(
            "Choose a real timezone name, like Asia/Kolkata.".into(),
        ));
    }
    Ok(tz.to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelKind {
    WhatsApp,
    MetaPage,
    IgAccount,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ConnectWhatsApp {
    pub phone_number_id: String,
    pub display_phone: String,
    #[serde(default)]
    pub waba_id: Option<String>,
    #[serde(default)]
    pub waba_token: Option<String>,
    #[serde(default)]
    pub meta_page_id: Option<String>,
    #[serde(default)]
    pub ig_account_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct WhatsAppConnectOutcome {
    pub connected: bool,
    pub phone_number_id: String,
    pub display_phone: String,
    pub waba_id: Option<String>,
    pub meta_page_id: Option<String>,
    pub ig_account_id: Option<String>,
}

/// Owner-only Meta Embedded Signup connection helper. Uses pool owner privileges
/// safely under conflict checks so arbitrary staff cannot claim another studio's
/// WhatsApp number, Meta Page ID, or Instagram handle.
pub async fn connect_whatsapp(
    pool: &PgPool,
    key: &[u8],
    actor: Actor,
    org_id: Uuid,
    req: ConnectWhatsApp,
) -> Result<WhatsAppConnectOutcome> {
    actor.require(Capability::ManageBilling)?;
    let phone_number_id = req.phone_number_id.trim().to_string();
    if !(5..=25).contains(&phone_number_id.len())
        || !phone_number_id.chars().all(|c| c.is_ascii_digit())
    {
        return Err(Error::Invalid(
            "WhatsApp phone number ID must be 5 to 25 digits from Meta.".into(),
        ));
    }
    let display_phone = validate::required(&req.display_phone, 30, "Display phone")?;
    let waba_id = validate::optional(req.waba_id, 30, "WABA ID")?;
    if let Some(ref w) = waba_id {
        if !w.chars().all(|c| c.is_ascii_digit()) {
            return Err(Error::Invalid("WABA ID must be digits only.".into()));
        }
    }
    let meta_page_id = validate::optional(req.meta_page_id, 64, "Meta Page ID")?;
    let ig_account_id = validate::optional(req.ig_account_id, 64, "Instagram Account ID")?;
    let encrypted_tok = req
        .waba_token
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .map(|t| crypto::seal(key, org_id, "wa_waba_token", &t))
        .transpose()?;

    let mut tx = pool.begin().await?;
    let taken_wa: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM organizations WHERE wa_phone_number_id = $1 AND id <> $2",
    )
    .bind(&phone_number_id)
    .bind(org_id)
    .fetch_optional(&mut *tx)
    .await?;
    if taken_wa.is_some() {
        return Err(Error::Conflict(
            "That WhatsApp number already belongs to another studio.".into(),
        ));
    }

    if let Some(ref pid) = meta_page_id {
        let taken_page: Option<Uuid> =
            sqlx::query_scalar("SELECT id FROM organizations WHERE meta_page_id = $1 AND id <> $2")
                .bind(pid)
                .bind(org_id)
                .fetch_optional(&mut *tx)
                .await?;
        if taken_page.is_some() {
            return Err(Error::Conflict(
                "That Meta Page ID already belongs to another studio.".into(),
            ));
        }
    }
    if let Some(ref ig) = ig_account_id {
        let taken_ig: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM organizations WHERE ig_account_id = $1 AND id <> $2",
        )
        .bind(ig)
        .bind(org_id)
        .fetch_optional(&mut *tx)
        .await?;
        if taken_ig.is_some() {
            return Err(Error::Conflict(
                "That Instagram account already belongs to another studio.".into(),
            ));
        }
    }

    sqlx::query(
        "UPDATE organizations
            SET wa_phone_number_id = $2,
                wa_display_phone = $3,
                wa_waba_id = coalesce($4, wa_waba_id),
                wa_access_token_encrypted = coalesce($5, wa_access_token_encrypted),
                meta_page_id = coalesce($6, meta_page_id),
                ig_account_id = coalesce($7, ig_account_id)
          WHERE id = $1",
    )
    .bind(org_id)
    .bind(&phone_number_id)
    .bind(&display_phone)
    .bind(&waba_id)
    .bind(&encrypted_tok)
    .bind(&meta_page_id)
    .bind(&ig_account_id)
    .execute(&mut *tx)
    .await?;

    sqlx::query("SET LOCAL ROLE ncrm_app")
        .execute(&mut *tx)
        .await?;
    sqlx::query("SELECT set_config('app.org_id', $1, true)")
        .bind(org_id.to_string())
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO audit_log (org_id, actor_staff_id, action, entity, entity_id, detail)
         VALUES ($1, $2, 'studio.whatsapp_connected', 'organization', $1, $3)",
    )
    .bind(org_id)
    .bind(actor.staff_id)
    .bind(json!({
        "has_waba": waba_id.is_some(),
        "has_meta_page": meta_page_id.is_some(),
        "has_ig_account": ig_account_id.is_some(),
    }))
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(WhatsAppConnectOutcome {
        connected: true,
        phone_number_id,
        display_phone,
        waba_id,
        meta_page_id,
        ig_account_id,
    })
}

/// Resolve which studio owns a WhatsApp number, Meta Page ID, or Instagram handle.
pub async fn studio_for_channel(
    pool: &PgPool,
    kind: ChannelKind,
    external_id: &str,
) -> Result<Option<Uuid>> {
    let ext = external_id.trim();
    if ext.is_empty() {
        return Ok(None);
    }
    let org_id: Option<Uuid> = match kind {
        ChannelKind::WhatsApp => {
            sqlx::query_scalar("SELECT id FROM organizations WHERE wa_phone_number_id = $1")
                .bind(ext)
                .fetch_optional(pool)
                .await?
        }
        ChannelKind::MetaPage => {
            sqlx::query_scalar("SELECT id FROM organizations WHERE meta_page_id = $1")
                .bind(ext)
                .fetch_optional(pool)
                .await?
        }
        ChannelKind::IgAccount => {
            sqlx::query_scalar("SELECT id FROM organizations WHERE ig_account_id = $1")
                .bind(ext)
                .fetch_optional(pool)
                .await?
        }
    };
    Ok(org_id)
}

/// Decrypt the active studio's per-tenant Meta WABA token if one was saved via
/// Embedded Signup; returns `None` if the studio uses the platform token.
pub async fn decrypted_waba_token(tx: &mut TenantTx, key: &[u8]) -> Result<Option<String>> {
    let enc: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT wa_access_token_encrypted FROM organizations WHERE id = $1")
            .bind(tx.org_id())
            .fetch_optional(tx.conn())
            .await?
            .flatten();
    enc.map(|bytes| crypto::open(key, tx.org_id(), "wa_waba_token", &bytes))
        .transpose()
}

/// Decrypt a studio's Instagram Messaging access token, falling back to its Meta
/// Embedded Signup token if stored in `wa_access_token_encrypted`.
pub async fn decrypted_ig_token(tx: &mut TenantTx, key: &[u8]) -> Result<Option<String>> {
    let ig_enc: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT ig_access_token_enc FROM organizations WHERE id = $1")
            .bind(tx.org_id())
            .fetch_optional(tx.conn())
            .await?
            .flatten();
    if let Some(bytes) = ig_enc {
        return Ok(Some(crypto::open(key, tx.org_id(), "ig_token", &bytes)?));
    }
    decrypted_waba_token(tx, key).await
}

/// Connect or update a studio's Instagram Business channel identifiers (runs
/// cross-tenant via pool so `ncrm-app` cannot claim another studio's IG account).
pub async fn set_instagram_channel(
    pool: &PgPool,
    org_id: Uuid,
    meta_page_id: Option<&str>,
    ig_account_id: &str,
    ig_username: Option<&str>,
    access_token: Option<&str>,
    key: &[u8],
) -> Result<()> {
    let ig_id = validate::required(ig_account_id, 64, "Instagram Account ID")?;
    let page_id = validate::optional(meta_page_id.map(str::to_string), 64, "Meta Page ID")?;
    let username = validate::optional(
        ig_username.map(|u| u.trim_start_matches('@').to_string()),
        128,
        "Instagram handle",
    )?;
    let token_enc = access_token
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(|t| crypto::seal(key, org_id, "ig_token", t))
        .transpose()?;

    let mut tx = pool.begin().await?;
    let taken_ig: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM organizations WHERE ig_account_id = $1 AND id <> $2")
            .bind(&ig_id)
            .bind(org_id)
            .fetch_optional(&mut *tx)
            .await?;
    if taken_ig.is_some() {
        return Err(Error::Conflict(
            "That Instagram account already belongs to another studio.".into(),
        ));
    }
    if let Some(ref pid) = page_id {
        let taken_page: Option<Uuid> =
            sqlx::query_scalar("SELECT id FROM organizations WHERE meta_page_id = $1 AND id <> $2")
                .bind(pid)
                .bind(org_id)
                .fetch_optional(&mut *tx)
                .await?;
        if taken_page.is_some() {
            return Err(Error::Conflict(
                "That Meta Page ID already belongs to another studio.".into(),
            ));
        }
    }
    sqlx::query(
        "UPDATE organizations
            SET ig_account_id = $2,
                meta_page_id = coalesce($3, meta_page_id),
                ig_username = coalesce($4, ig_username),
                ig_access_token_enc = coalesce($5, ig_access_token_enc)
          WHERE id = $1",
    )
    .bind(org_id)
    .bind(&ig_id)
    .bind(&page_id)
    .bind(&username)
    .bind(&token_enc)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Disconnect a studio's Instagram Business identifiers and stored token.
pub async fn clear_instagram_channel(pool: &PgPool, org_id: Uuid) -> Result<()> {
    sqlx::query(
        "UPDATE organizations
            SET ig_account_id = NULL, ig_username = NULL, ig_access_token_enc = NULL
          WHERE id = $1",
    )
    .bind(org_id)
    .execute(pool)
    .await?;
    Ok(())
}

fn extract_email_addr(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let candidate = if let (Some(start), Some(end)) = (trimmed.rfind('<'), trimmed.rfind('>')) {
        if end > start + 1 {
            &trimmed[start + 1..end]
        } else {
            trimmed
        }
    } else {
        trimmed
    };
    validate::optional_email(Some(candidate.to_string()))
        .ok()
        .flatten()
}

/// Resolve which studio owns an inbound email recipient address.
///
/// Cross-studio lookup (documented in `docs/ARCHITECTURE.md`): checks explicit
/// `organizations.inbound_email_address` first, then plus-addressed `<local>+<slug>@...`
/// or local-part `<slug>@...` studio handles. Returns `org_id` only.
pub async fn studio_for_inbound_email(pool: &PgPool, recipient: &str) -> Result<Option<Uuid>> {
    let Some(email) = extract_email_addr(recipient) else {
        return Ok(None);
    };
    if let Some(org_id) = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM organizations WHERE lower(inbound_email_address) = $1",
    )
    .bind(&email)
    .fetch_optional(pool)
    .await?
    {
        return Ok(Some(org_id));
    }

    let Some((local, _domain)) = email.split_once('@') else {
        return Ok(None);
    };
    if let Some((_, slug_part)) = local.split_once('+') {
        if let Ok(slug) = clean_slug(slug_part) {
            if let Some(org_id) =
                sqlx::query_scalar::<_, Uuid>("SELECT id FROM organizations WHERE slug = $1")
                    .bind(&slug)
                    .fetch_optional(pool)
                    .await?
            {
                return Ok(Some(org_id));
            }
        }
    }
    if let Ok(slug) = clean_slug(local) {
        return Ok(
            sqlx::query_scalar::<_, Uuid>("SELECT id FROM organizations WHERE slug = $1")
                .bind(&slug)
                .fetch_optional(pool)
                .await?,
        );
    }
    Ok(None)
}

/// Owner-only helper to assign or clear the studio's dedicated inbound email-to-lead address.
pub async fn set_inbound_email_address(
    pool: &PgPool,
    actor: Actor,
    org_id: Uuid,
    address: Option<&str>,
) -> Result<Option<String>> {
    actor.require(Capability::ManageBilling)?;
    let clean = validate::optional_email(address.map(str::to_string))?;
    let mut tx = pool.begin().await?;
    if let Some(ref addr) = clean {
        let taken: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM organizations WHERE lower(inbound_email_address) = $1 AND id <> $2",
        )
        .bind(addr)
        .bind(org_id)
        .fetch_optional(&mut *tx)
        .await?;
        if taken.is_some() {
            return Err(Error::Conflict(
                "That inbound email address already belongs to another studio.".into(),
            ));
        }
    }
    sqlx::query("UPDATE organizations SET inbound_email_address = $2 WHERE id = $1")
        .bind(org_id)
        .bind(&clean)
        .execute(&mut *tx)
        .await?;
    sqlx::query("SET LOCAL ROLE ncrm_app")
        .execute(&mut *tx)
        .await?;
    sqlx::query("SELECT set_config('app.org_id', $1, true)")
        .bind(org_id.to_string())
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO audit_log (org_id, actor_staff_id, action, entity, entity_id, detail)
         VALUES ($1, $2, 'studio.inbound_email_updated', 'organization', $1, $3)",
    )
    .bind(org_id)
    .bind(actor.staff_id)
    .bind(json!({ "configured": clean.is_some() }))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(clean)
}
