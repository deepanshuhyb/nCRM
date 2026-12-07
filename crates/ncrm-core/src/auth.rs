//! Signing in with a one-time code.
//!
//! The flow, end to end (see docs/ARCHITECTURE.md, "Signing in"):
//!
//! 1. `request_code`: a phone number asks for a code. A 6-digit code is
//!    generated, its HMAC is stored, and the code is handed back to the caller
//!    for delivery only if the phone belongs to active staff somewhere.
//! 2. `verify_code`: the person types the code. On success a session is
//!    created and a random token is returned for the browser's cookie.
//! 3. If the phone works at several studios, `select_studio` picks one.
//! 4. Every later request turns the cookie back into a session with
//!    `session_from_token`, then into a studio context with `staff_context`.
//!
//! Everything here runs as the database owner, outside any studio's scope,
//! because it happens before (or while) we learn which studio the person is
//! in. These are the only functions allowed to look across studios, and they
//! only ever look up the caller's own phone number.

use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};

use base64::Engine;
use hmac::{Hmac, KeyInit, Mac};
use ring::pbkdf2;
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

pub use crate::google_auth::{GoogleIdentity, GoogleOAuthConfig};
use crate::staff::StaffRole;
use crate::{phone, Error, Result};

type HmacSha256 = Hmac<Sha256>;

/// Settings for sign-in. Built once at startup.
#[derive(Clone)]
pub struct AuthConfig {
    secret: Vec<u8>,
    /// How long a code stays valid.
    pub code_ttl_secs: i64,
    /// How long a session lasts from sign-in.
    pub session_ttl_secs: i64,
    /// Codes one phone may request per rolling hour.
    pub max_codes_per_hour: i64,
    /// Wrong guesses allowed on one code before it is locked.
    pub max_attempts: i32,
}

impl std::fmt::Debug for AuthConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuthConfig")
            .field("secret", &"<hidden>")
            .field("code_ttl_secs", &self.code_ttl_secs)
            .field("session_ttl_secs", &self.session_ttl_secs)
            .field("max_codes_per_hour", &self.max_codes_per_hour)
            .field("max_attempts", &self.max_attempts)
            .finish()
    }
}

impl AuthConfig {
    /// Minimum length of the HMAC secret, in bytes.
    pub const MIN_SECRET_LEN: usize = 32;

    /// Default settings with the given secret. The secret must be at least
    /// 32 bytes; generate one with `openssl rand -base64 48`.
    pub fn new(secret: impl Into<Vec<u8>>) -> Result<Self> {
        let secret = secret.into();
        if secret.len() < Self::MIN_SECRET_LEN {
            return Err(Error::Invalid(format!(
                "AUTH_SECRET must be at least {} bytes",
                Self::MIN_SECRET_LEN
            )));
        }
        Ok(Self {
            secret,
            code_ttl_secs: 10 * 60,
            session_ttl_secs: 30 * 24 * 60 * 60,
            max_codes_per_hour: 5,
            max_attempts: 5,
        })
    }

    /// Derive a domain-separated 256-bit key for encrypting per-studio
    /// integration secrets (keeps the session signing secret isolated).
    pub fn encryption_key(&self) -> [u8; 32] {
        let mut mac =
            HmacSha256::new_from_slice(&self.secret).expect("HMAC accepts any key length");
        mac.update(b"ncrm.credential-encryption.v1");
        mac.finalize().into_bytes().into()
    }

    fn code_mac(&self, phone: &str, code: &str) -> HmacSha256 {
        let mut mac =
            HmacSha256::new_from_slice(&self.secret).expect("HMAC accepts any key length");
        // Binding the phone into the MAC means a stored hash is useless for
        // any other number.
        mac.update(phone.as_bytes());
        mac.update(b":");
        mac.update(code.as_bytes());
        mac
    }

    fn email_token_mac(&self, purpose: &str, raw_token: &str) -> Vec<u8> {
        let mut mac =
            HmacSha256::new_from_slice(&self.secret).expect("HMAC accepts any key length");
        mac.update(purpose.as_bytes());
        mac.update(b":tok:");
        mac.update(raw_token.as_bytes());
        mac.finalize().into_bytes().to_vec()
    }

    fn email_code_mac(&self, purpose: &str, email_lower: &str, code: &str) -> HmacSha256 {
        let mut mac =
            HmacSha256::new_from_slice(&self.secret).expect("HMAC accepts any key length");
        mac.update(purpose.as_bytes());
        mac.update(b":code:");
        mac.update(email_lower.as_bytes());
        mac.update(b":");
        mac.update(code.as_bytes());
        mac
    }
}

const PBKDF2_ITERS: u32 = 600_000;
const MAX_PASSWORD_FAILURES: i32 = 5;
const EMAIL_TOKEN_TTL_SECS: i64 = 30 * 60;
const INVITE_TOKEN_TTL_SECS: i64 = 24 * 60 * 60;
const BAD_CREDENTIALS_MSG: &str =
    "Check your email, mobile number, and password — or request a reset link.";

/// Normalize and validate an email address (rejects whitespace/newlines to block header injection).
pub fn normalize_email(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > 254
        || trimmed.chars().any(char::is_whitespace)
        || !trimmed.is_ascii()
    {
        return Err(Error::Invalid("Enter a valid email address.".into()));
    }
    let Some((local, domain)) = trimmed.split_once('@') else {
        return Err(Error::Invalid("Enter a valid email address.".into()));
    };
    if local.is_empty()
        || local.len() > 64
        || domain.contains('@')
        || !domain.contains('.')
        || domain.starts_with('.')
        || domain.ends_with('.')
        || domain.contains("..")
    {
        return Err(Error::Invalid("Enter a valid email address.".into()));
    }
    Ok(trimmed.to_ascii_lowercase())
}

/// Enforce password length policy (8..=128 chars).
pub fn validate_password(password: &str) -> Result<()> {
    let len = password.chars().count();
    if password.trim().is_empty() || !(8..=128).contains(&len) {
        return Err(Error::Invalid(
            "Passwords must be 8 to 128 characters.".into(),
        ));
    }
    Ok(())
}

/// Hash a password with a fresh 16-byte random salt using OWASP PBKDF2-HMAC-SHA256.
pub fn hash_password(password: &str) -> Result<String> {
    validate_password(password)?;
    let salt: [u8; 16] = rand::random();
    let mut dk = [0u8; 32];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        NonZeroU32::new(PBKDF2_ITERS).expect("non-zero iterations"),
        &salt,
        password.as_bytes(),
        &mut dk,
    );
    let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    Ok(format!(
        "$pbkdf2-sha256$i={PBKDF2_ITERS}${}${}",
        b64.encode(salt),
        b64.encode(dk)
    ))
}

/// Constant-time verification of a password against a stored PBKDF2-HMAC-SHA256 hash.
pub fn verify_password(password: &str, stored: &str) -> bool {
    if password.is_empty() || password.chars().count() > 128 {
        return false;
    }
    let parts: Vec<&str> = stored.split('$').collect();
    if parts.len() != 5 || parts[1] != "pbkdf2-sha256" {
        return false;
    }
    let Some(iter_str) = parts[2].strip_prefix("i=") else {
        return false;
    };
    let Ok(iters) = iter_str.parse::<u32>() else {
        return false;
    };
    let Some(nz_iters) =
        NonZeroU32::new(iters).filter(|v| v.get() >= 10_000 && v.get() <= 2_000_000)
    else {
        return false;
    };
    let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let (Ok(salt), Ok(dk)) = (b64.decode(parts[3]), b64.decode(parts[4])) else {
        return false;
    };
    pbkdf2::verify(
        pbkdf2::PBKDF2_HMAC_SHA256,
        nz_iters,
        &salt,
        password.as_bytes(),
        &dk,
    )
    .is_ok()
}

/// Safe public summary of a signed-in person's email/password status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AccountSnapshot {
    pub phone: String,
    pub email: Option<String>,
    pub email_verified: bool,
    pub has_password: bool,
    pub google_linked: bool,
}

/// Outcome of password or reset authentication.
#[derive(Debug, Clone)]
pub struct SignedInWithAccount {
    pub token: String,
    pub session: Session,
    pub memberships: Vec<Membership>,
    pub account: AccountSnapshot,
}

/// A verification, reset, or email login token waiting for delivery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingEmailToken {
    pub phone: String,
    pub email: String,
    pub token: String,
    pub code: String,
}

#[derive(sqlx::FromRow)]
struct AccountRow {
    phone: String,
    email: Option<String>,
    email_verified_at: Option<OffsetDateTime>,
    password_hash: Option<String>,
    failed_password_attempts: i32,
    locked_until: Option<OffsetDateTime>,
    google_sub: Option<String>,
}

impl AccountRow {
    fn snapshot(&self) -> AccountSnapshot {
        AccountSnapshot {
            phone: self.phone.clone(),
            email: self.email.clone(),
            email_verified: self.email_verified_at.is_some(),
            has_password: self.password_hash.is_some(),
            google_linked: self.google_sub.is_some(),
        }
    }
}

async fn check_signup_account_conflict(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    phone: &str,
    email: Option<&str>,
    password_plain: Option<&str>,
) -> Result<Option<AccountRow>> {
    if let Some(em) = email {
        let taken_by: Option<String> = sqlx::query_scalar(
            "SELECT phone FROM platform.accounts WHERE lower(email) = lower($1) AND phone <> $2",
        )
        .bind(em)
        .bind(phone)
        .fetch_optional(&mut **tx)
        .await?;
        if taken_by.is_some() {
            return Err(Error::Conflict(
                "An account with that email already exists.".into(),
            ));
        }
    }

    let existing = sqlx::query_as::<_, AccountRow>(
        "SELECT phone, email, email_verified_at, password_hash, failed_password_attempts, locked_until, google_sub
           FROM platform.accounts
          WHERE phone = $1
          FOR UPDATE",
    )
    .bind(phone)
    .fetch_optional(&mut **tx)
    .await?;

    if let Some(ref acc) = existing {
        if let Some(ref stored_hash) = acc.password_hash {
            let valid = password_plain.is_some_and(|pw| verify_password(pw, stored_hash));
            if !valid {
                return Err(Error::Invalid(
                    "That mobile number already has an account. Enter your existing password or sign in first."
                        .into(),
                ));
            }
            if let (Some(ref cur_email), Some(req_email)) = (&acc.email, email) {
                if !cur_email.eq_ignore_ascii_case(req_email) {
                    return Err(Error::Conflict(
                        "That mobile number is already linked to another email address.".into(),
                    ));
                }
            }
        }
    }
    Ok(existing)
}

/// Validate signup email/password and fail BEFORE provisioning an organization if they conflict.
pub async fn precheck_signup_account(
    pool: &PgPool,
    phone_as_typed: &str,
    email: Option<&str>,
    password: Option<&str>,
) -> Result<()> {
    let phone = phone::normalize(phone_as_typed)?;
    let email = match email.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => Some(normalize_email(raw)?),
        None => None,
    };
    let password_plain = password.filter(|s| !s.trim().is_empty());
    if let Some(pw) = password_plain {
        validate_password(pw)?;
    }
    let mut tx = pool.begin().await?;
    check_signup_account_conflict(&mut tx, &phone, email.as_deref(), password_plain).await?;
    Ok(())
}

/// Issue a fresh session for an already-authenticated signup phone without requiring OTP.
pub async fn mint_session_for_phone(
    pool: &PgPool,
    cfg: &AuthConfig,
    phone_as_typed: &str,
) -> Result<SignedIn> {
    let phone = phone::normalize(phone_as_typed)?;
    let mut tx = pool.begin().await?;
    let memberships = memberships_on(&mut tx, &phone).await?;
    if memberships.is_empty() {
        return Err(Error::NotFound);
    }
    let (token, session) = create_session_on(&mut tx, cfg, &phone, &memberships).await?;
    tx.commit().await?;
    Ok(SignedIn {
        token,
        session,
        memberships,
    })
}

/// Create or link a platform account during self-serve studio signup.
///
/// Refuses conflicting email ownership or silently overwriting an existing password.
pub async fn upsert_account_on_signup(
    pool: &PgPool,
    phone_as_typed: &str,
    email: Option<&str>,
    password: Option<&str>,
) -> Result<AccountSnapshot> {
    let phone = phone::normalize(phone_as_typed)?;
    let email = match email.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => Some(normalize_email(raw)?),
        None => None,
    };
    let password_plain = password.filter(|s| !s.trim().is_empty());
    let new_hash = match password_plain {
        Some(pw) => Some(hash_password(pw)?),
        None => None,
    };

    let mut tx = pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(&phone)
        .execute(&mut *tx)
        .await?;

    let existing =
        check_signup_account_conflict(&mut tx, &phone, email.as_deref(), password_plain).await?;

    let saved = if let Some(acc) = existing {
        if acc.password_hash.is_some() {
            acc.snapshot()
        } else {
            let next_email = acc.email.clone().or(email.clone());
            let row = sqlx::query_as::<_, AccountRow>(
                "UPDATE platform.accounts
                    SET email = $2,
                        password_hash = coalesce($3, password_hash),
                        updated_at = now()
                  WHERE phone = $1
                  RETURNING phone, email, email_verified_at, password_hash, failed_password_attempts, locked_until, google_sub",
            )
            .bind(&phone)
            .bind(next_email)
            .bind(new_hash)
            .fetch_one(&mut *tx)
            .await?;
            row.snapshot()
        }
    } else {
        let row = sqlx::query_as::<_, AccountRow>(
            "INSERT INTO platform.accounts (phone, email, password_hash)
             VALUES ($1, $2, $3)
             RETURNING phone, email, email_verified_at, password_hash, failed_password_attempts, locked_until, google_sub",
        )
        .bind(&phone)
        .bind(email)
        .bind(new_hash)
        .fetch_one(&mut *tx)
        .await?;
        row.snapshot()
    };

    tx.commit().await?;
    Ok(saved)
}

/// If a newly hired staff member has an email and no `platform.accounts` record yet,
/// create their placeholder account and issue a 24-hour password-setup link.
/// Never modifies existing accounts.
pub async fn ensure_invited_staff_account(
    pool: &PgPool,
    cfg: &AuthConfig,
    phone_as_typed: &str,
    email_raw: &str,
) -> Result<Option<PendingEmailToken>> {
    let phone = phone::normalize(phone_as_typed)?;
    let email = normalize_email(email_raw)?;
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(&phone)
        .execute(&mut *tx)
        .await?;

    let conflict: bool = sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT 1 FROM platform.accounts WHERE phone = $1 OR lower(email) = lower($2)
         )",
    )
    .bind(&phone)
    .bind(&email)
    .fetch_one(&mut *tx)
    .await?;
    if conflict {
        return Ok(None);
    }

    sqlx::query("INSERT INTO platform.accounts (phone, email) VALUES ($1, $2)")
        .bind(&phone)
        .bind(&email)
        .execute(&mut *tx)
        .await?;

    let token = issue_email_token(
        &mut tx,
        cfg,
        &phone,
        &email,
        "password_reset",
        INVITE_TOKEN_TTL_SECS,
    )
    .await?;
    tx.commit().await?;
    Ok(Some(token))
}

/// Authenticate using email or phone + password, enforcing per-account brute-force lockout.
pub async fn login_with_password(
    pool: &PgPool,
    cfg: &AuthConfig,
    identifier: &str,
    password: &str,
) -> Result<SignedInWithAccount> {
    let trimmed = identifier.trim();
    if trimmed.is_empty() || password.is_empty() || password.chars().count() > 128 {
        return Err(Error::Invalid(BAD_CREDENTIALS_MSG.into()));
    }

    let mut tx = pool.begin().await?;
    let account = if trimmed.contains('@') {
        let Ok(email) = normalize_email(trimmed) else {
            return Err(Error::Invalid(BAD_CREDENTIALS_MSG.into()));
        };
        sqlx::query_as::<_, AccountRow>(
            "SELECT phone, email, email_verified_at, password_hash, failed_password_attempts, locked_until, google_sub
               FROM platform.accounts
              WHERE lower(email) = lower($1)
              FOR UPDATE",
        )
        .bind(&email)
        .fetch_optional(&mut *tx)
        .await?
    } else {
        let Ok(phone) = phone::normalize(trimmed) else {
            return Err(Error::Invalid(BAD_CREDENTIALS_MSG.into()));
        };
        sqlx::query_as::<_, AccountRow>(
            "SELECT phone, email, email_verified_at, password_hash, failed_password_attempts, locked_until, google_sub
               FROM platform.accounts
              WHERE phone = $1
              FOR UPDATE",
        )
        .bind(&phone)
        .fetch_optional(&mut *tx)
        .await?
    };

    let Some(acc) = account else {
        return Err(Error::Invalid(BAD_CREDENTIALS_MSG.into()));
    };
    if acc
        .locked_until
        .is_some_and(|until| until > OffsetDateTime::now_utc())
    {
        return Err(Error::Invalid(BAD_CREDENTIALS_MSG.into()));
    }
    let Some(ref stored_hash) = acc.password_hash else {
        return Err(Error::Invalid(BAD_CREDENTIALS_MSG.into()));
    };

    if !verify_password(password, stored_hash) {
        let next_attempts = acc.failed_password_attempts + 1;
        sqlx::query(
            "UPDATE platform.accounts
                SET failed_password_attempts = $2,
                    locked_until = CASE WHEN $2 >= $3 THEN now() + interval '15 minutes' ELSE NULL END,
                    updated_at = now()
              WHERE phone = $1",
        )
        .bind(&acc.phone)
        .bind(next_attempts)
        .bind(MAX_PASSWORD_FAILURES)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        return Err(Error::Invalid(BAD_CREDENTIALS_MSG.into()));
    }

    let memberships = memberships_on(&mut tx, &acc.phone).await?;
    if memberships.is_empty() {
        return Err(Error::Invalid(BAD_CREDENTIALS_MSG.into()));
    }

    let refreshed = sqlx::query_as::<_, AccountRow>(
        "UPDATE platform.accounts
            SET failed_password_attempts = 0, locked_until = NULL, updated_at = now()
          WHERE phone = $1
          RETURNING phone, email, email_verified_at, password_hash, failed_password_attempts, locked_until, google_sub",
    )
    .bind(&acc.phone)
    .fetch_one(&mut *tx)
    .await?;

    let (token, session) = create_session_on(&mut tx, cfg, &acc.phone, &memberships).await?;
    tx.commit().await?;
    Ok(SignedInWithAccount {
        token,
        session,
        memberships,
        account: refreshed.snapshot(),
    })
}

/// Inspect a signed-in person's email & password state.
pub async fn account_for_phone(pool: &PgPool, phone_e164: &str) -> Result<AccountSnapshot> {
    let row = sqlx::query_as::<_, AccountRow>(
        "SELECT phone, email, email_verified_at, password_hash, failed_password_attempts, locked_until, google_sub
           FROM platform.accounts
          WHERE phone = $1",
    )
    .bind(phone_e164)
    .fetch_optional(pool)
    .await?;
    Ok(match row {
        Some(acc) => acc.snapshot(),
        None => AccountSnapshot {
            phone: phone_e164.to_string(),
            email: None,
            email_verified: false,
            has_password: false,
            google_linked: false,
        },
    })
}

/// Request an email verification token/code for a signed-in user (optionally updating their email first).
pub async fn request_email_verification(
    pool: &PgPool,
    cfg: &AuthConfig,
    phone_e164: &str,
    new_email: Option<&str>,
) -> Result<Option<PendingEmailToken>> {
    let next_email = match new_email.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => Some(normalize_email(raw)?),
        None => None,
    };

    let mut tx = pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(phone_e164)
        .execute(&mut *tx)
        .await?;

    if let Some(ref em) = next_email {
        let taken: Option<String> = sqlx::query_scalar(
            "SELECT phone FROM platform.accounts WHERE lower(email) = lower($1) AND phone <> $2",
        )
        .bind(em)
        .bind(phone_e164)
        .fetch_optional(&mut *tx)
        .await?;
        if taken.is_some() {
            return Err(Error::Conflict(
                "Another account already uses that email address.".into(),
            ));
        }
    }

    let current = sqlx::query_as::<_, AccountRow>(
        "SELECT phone, email, email_verified_at, password_hash, failed_password_attempts, locked_until, google_sub
           FROM platform.accounts
          WHERE phone = $1
          FOR UPDATE",
    )
    .bind(phone_e164)
    .fetch_optional(&mut *tx)
    .await?;

    let target_email = match (current, next_email) {
        (Some(acc), Some(em)) => {
            let changed = acc
                .email
                .as_deref()
                .is_none_or(|cur| !cur.eq_ignore_ascii_case(&em));
            if changed {
                sqlx::query(
                    "UPDATE platform.accounts
                        SET email = $2, email_verified_at = NULL, updated_at = now()
                      WHERE phone = $1",
                )
                .bind(phone_e164)
                .bind(&em)
                .execute(&mut *tx)
                .await?;
            }
            em
        }
        (Some(acc), None) => match acc.email {
            Some(em) => em,
            None => return Err(Error::Invalid("Add an email address first.".into())),
        },
        (None, Some(em)) => {
            sqlx::query("INSERT INTO platform.accounts (phone, email) VALUES ($1, $2)")
                .bind(phone_e164)
                .bind(&em)
                .execute(&mut *tx)
                .await?;
            em
        }
        (None, None) => return Err(Error::Invalid("Add an email address first.".into())),
    };

    let token = issue_email_token(
        &mut tx,
        cfg,
        phone_e164,
        &target_email,
        "verify_email",
        EMAIL_TOKEN_TTL_SECS,
    )
    .await?;
    tx.commit().await?;
    Ok(Some(token))
}

/// Verify an account's email using the single-use URL token.
pub async fn verify_email_token(
    pool: &PgPool,
    cfg: &AuthConfig,
    raw_token: &str,
) -> Result<AccountSnapshot> {
    let clean = raw_token.trim();
    if clean.is_empty() {
        return Err(Error::InvalidCode);
    }
    let mut tx = pool.begin().await?;
    let tok_hash = cfg.email_token_mac("verify_email", clean);
    let row: Option<(Uuid, String, String, bool)> = sqlx::query_as(
        "SELECT id, phone, email, expires_at > now()
           FROM platform.email_tokens
          WHERE token_hash = $1 AND purpose = 'verify_email' AND consumed_at IS NULL
          FOR UPDATE",
    )
    .bind(tok_hash)
    .fetch_optional(&mut *tx)
    .await?;

    let Some((tok_id, phone, email, live)) = row else {
        return Err(Error::InvalidCode);
    };
    if !live {
        return Err(Error::InvalidCode);
    }

    sqlx::query(
        "UPDATE platform.email_tokens SET consumed_at = now()
          WHERE (id = $1 OR (phone = $2 AND purpose = 'verify_email')) AND consumed_at IS NULL",
    )
    .bind(tok_id)
    .bind(&phone)
    .execute(&mut *tx)
    .await?;

    let updated = sqlx::query_as::<_, AccountRow>(
        "UPDATE platform.accounts
            SET email_verified_at = coalesce(email_verified_at, now()), updated_at = now()
          WHERE phone = $1 AND lower(email) = lower($2)
          RETURNING phone, email, email_verified_at, password_hash, failed_password_attempts, locked_until, google_sub",
    )
    .bind(&phone)
    .bind(&email)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(Error::InvalidCode)?;

    tx.commit().await?;
    Ok(updated.snapshot())
}

/// Verify an account's email using the 6-digit fallback code.
pub async fn verify_email_code(
    pool: &PgPool,
    cfg: &AuthConfig,
    email_raw: &str,
    code: &str,
) -> Result<AccountSnapshot> {
    let email = normalize_email(email_raw).map_err(|_| Error::InvalidCode)?;
    let (mut tx, phone) = consume_email_code(pool, cfg, &email, "verify_email", code).await?;
    let updated = sqlx::query_as::<_, AccountRow>(
        "UPDATE platform.accounts
            SET email_verified_at = coalesce(email_verified_at, now()), updated_at = now()
          WHERE phone = $1 AND lower(email) = lower($2)
          RETURNING phone, email, email_verified_at, password_hash, failed_password_attempts, locked_until, google_sub",
    )
    .bind(&phone)
    .bind(&email)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(Error::InvalidCode)?;
    tx.commit().await?;
    Ok(updated.snapshot())
}

/// Request a password reset email (uniformly silent if no active account with email exists).
pub async fn request_password_reset(
    pool: &PgPool,
    cfg: &AuthConfig,
    identifier: &str,
) -> Result<Option<PendingEmailToken>> {
    let trimmed = identifier.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let mut tx = pool.begin().await?;
    let account = if trimmed.contains('@') {
        let Ok(email) = normalize_email(trimmed) else {
            return Ok(None);
        };
        sqlx::query_as::<_, AccountRow>(
            "SELECT phone, email, email_verified_at, password_hash, failed_password_attempts, locked_until, google_sub
               FROM platform.accounts
              WHERE lower(email) = lower($1)",
        )
        .bind(&email)
        .fetch_optional(&mut *tx)
        .await?
    } else {
        let Ok(phone) = phone::normalize(trimmed) else {
            return Ok(None);
        };
        sqlx::query_as::<_, AccountRow>(
            "SELECT phone, email, email_verified_at, password_hash, failed_password_attempts, locked_until, google_sub
               FROM platform.accounts
              WHERE phone = $1",
        )
        .bind(&phone)
        .fetch_optional(&mut *tx)
        .await?
    };

    let Some(acc) = account else {
        return Ok(None);
    };
    let Some(email) = acc.email else {
        return Ok(None);
    };
    let active_staff: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM staff s JOIN organizations o ON o.id = s.org_id WHERE s.phone = $1 AND s.active)",
    )
    .bind(&acc.phone)
    .fetch_one(&mut *tx)
    .await?;
    if !active_staff {
        return Ok(None);
    }

    let token = issue_email_token(
        &mut tx,
        cfg,
        &acc.phone,
        &email,
        "password_reset",
        EMAIL_TOKEN_TTL_SECS,
    )
    .await?;
    tx.commit().await?;
    Ok(Some(token))
}

/// Reset password with single-use URL token, revoke all old sessions, and sign in.
pub async fn reset_password_with_token(
    pool: &PgPool,
    cfg: &AuthConfig,
    raw_token: &str,
    new_password: &str,
) -> Result<SignedInWithAccount> {
    let new_hash = hash_password(new_password)?;
    let clean = raw_token.trim();
    if clean.is_empty() {
        return Err(Error::InvalidCode);
    }

    let mut tx = pool.begin().await?;
    let tok_hash = cfg.email_token_mac("password_reset", clean);
    let row: Option<(Uuid, String, String, bool)> = sqlx::query_as(
        "SELECT id, phone, email, expires_at > now()
           FROM platform.email_tokens
          WHERE token_hash = $1 AND purpose = 'password_reset' AND consumed_at IS NULL
          FOR UPDATE",
    )
    .bind(tok_hash)
    .fetch_optional(&mut *tx)
    .await?;

    let Some((tok_id, phone, email, live)) = row else {
        return Err(Error::InvalidCode);
    };
    if !live {
        return Err(Error::InvalidCode);
    }

    sqlx::query(
        "UPDATE platform.email_tokens SET consumed_at = now()
          WHERE (id = $1 OR (phone = $2 AND purpose = 'password_reset')) AND consumed_at IS NULL",
    )
    .bind(tok_id)
    .bind(&phone)
    .execute(&mut *tx)
    .await?;

    finish_password_reset_on(tx, cfg, &phone, &email, &new_hash).await
}

/// Reset password with email + 6-digit fallback code, revoke all old sessions, and sign in.
pub async fn reset_password_with_code(
    pool: &PgPool,
    cfg: &AuthConfig,
    email_raw: &str,
    code: &str,
    new_password: &str,
) -> Result<SignedInWithAccount> {
    let new_hash = hash_password(new_password)?;
    let email = normalize_email(email_raw).map_err(|_| Error::InvalidCode)?;
    let (tx, phone) = consume_email_code(pool, cfg, &email, "password_reset", code).await?;
    finish_password_reset_on(tx, cfg, &phone, &email, &new_hash).await
}

async fn finish_password_reset_on(
    mut tx: sqlx::Transaction<'_, sqlx::Postgres>,
    cfg: &AuthConfig,
    phone: &str,
    email: &str,
    new_hash: &str,
) -> Result<SignedInWithAccount> {
    let refreshed = sqlx::query_as::<_, AccountRow>(
        "UPDATE platform.accounts
            SET password_hash = $2,
                failed_password_attempts = 0,
                locked_until = NULL,
                email_verified_at = coalesce(email_verified_at, now()),
                updated_at = now()
          WHERE phone = $1 AND lower(email) = lower($3)
          RETURNING phone, email, email_verified_at, password_hash, failed_password_attempts, locked_until, google_sub",
    )
    .bind(phone)
    .bind(new_hash)
    .bind(email)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(Error::InvalidCode)?;

    sqlx::query(
        "UPDATE platform.sessions SET revoked_at = now()
          WHERE phone = $1 AND revoked_at IS NULL",
    )
    .bind(phone)
    .execute(&mut *tx)
    .await?;

    let memberships = memberships_on(&mut tx, phone).await?;
    if memberships.is_empty() {
        return Err(Error::InvalidCode);
    }
    let (token, session) = create_session_on(&mut tx, cfg, phone, &memberships).await?;
    tx.commit().await?;
    Ok(SignedInWithAccount {
        token,
        session,
        memberships,
        account: refreshed.snapshot(),
    })
}

/// Request a 6-digit login code delivered to a *verified* email address.
pub async fn request_email_login_code(
    pool: &PgPool,
    cfg: &AuthConfig,
    email_raw: &str,
) -> Result<Option<PendingEmailToken>> {
    let Ok(email) = normalize_email(email_raw) else {
        return Ok(None);
    };
    let mut tx = pool.begin().await?;
    let acc = sqlx::query_as::<_, AccountRow>(
        "SELECT phone, email, email_verified_at, password_hash, failed_password_attempts, locked_until, google_sub
           FROM platform.accounts
          WHERE lower(email) = lower($1) AND email_verified_at IS NOT NULL",
    )
    .bind(&email)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(acc) = acc else {
        return Ok(None);
    };
    let active_staff: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM staff s JOIN organizations o ON o.id = s.org_id WHERE s.phone = $1 AND s.active)",
    )
    .bind(&acc.phone)
    .fetch_one(&mut *tx)
    .await?;
    if !active_staff {
        return Ok(None);
    }
    let tok = issue_email_token(
        &mut tx,
        cfg,
        &acc.phone,
        &email,
        "login_code",
        cfg.code_ttl_secs,
    )
    .await?;
    tx.commit().await?;
    Ok(Some(tok))
}

/// Sign in with email + 6-digit code.
pub async fn verify_email_login_code(
    pool: &PgPool,
    cfg: &AuthConfig,
    email_raw: &str,
    code: &str,
) -> Result<SignedIn> {
    let email = normalize_email(email_raw).map_err(|_| Error::InvalidCode)?;
    let (mut tx, phone) = consume_email_code(pool, cfg, &email, "login_code", code).await?;
    let verified_matches: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM platform.accounts WHERE phone = $1 AND lower(email) = lower($2) AND email_verified_at IS NOT NULL)",
    )
    .bind(&phone)
    .bind(&email)
    .fetch_one(&mut *tx)
    .await?;
    if !verified_matches {
        return Err(Error::InvalidCode);
    }
    let memberships = memberships_on(&mut tx, &phone).await?;
    if memberships.is_empty() {
        return Err(Error::InvalidCode);
    }
    let (token, session) = create_session_on(&mut tx, cfg, &phone, &memberships).await?;
    tx.commit().await?;
    Ok(SignedIn {
        token,
        session,
        memberships,
    })
}

/// Change or initially set password for a signed-in user; revokes all *other* sessions.
pub async fn change_password(
    pool: &PgPool,
    session: &Session,
    current_password: Option<&str>,
    new_password: &str,
) -> Result<()> {
    let new_hash = hash_password(new_password)?;
    let mut tx = pool.begin().await?;
    let acc = sqlx::query_as::<_, AccountRow>(
        "SELECT phone, email, email_verified_at, password_hash, failed_password_attempts, locked_until, google_sub
           FROM platform.accounts
          WHERE phone = $1
          FOR UPDATE",
    )
    .bind(&session.phone)
    .fetch_optional(&mut *tx)
    .await?;

    if let Some(ref existing) = acc {
        if let Some(ref stored) = existing.password_hash {
            let valid = current_password.is_some_and(|cur| verify_password(cur, stored));
            if !valid {
                return Err(Error::Invalid("Current password is incorrect.".into()));
            }
        }
        sqlx::query(
            "UPDATE platform.accounts
                SET password_hash = $2,
                    failed_password_attempts = 0,
                    locked_until = NULL,
                    updated_at = now()
              WHERE phone = $1",
        )
        .bind(&session.phone)
        .bind(&new_hash)
        .execute(&mut *tx)
        .await?;
    } else {
        sqlx::query("INSERT INTO platform.accounts (phone, password_hash) VALUES ($1, $2)")
            .bind(&session.phone)
            .bind(&new_hash)
            .execute(&mut *tx)
            .await?;
    }

    sqlx::query(
        "UPDATE platform.sessions SET revoked_at = now()
          WHERE phone = $1 AND id <> $2 AND revoked_at IS NULL",
    )
    .bind(&session.phone)
    .bind(session.id)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(())
}

async fn issue_email_token(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    cfg: &AuthConfig,
    phone: &str,
    email: &str,
    purpose: &str,
    ttl_secs: i64,
) -> Result<PendingEmailToken> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("{purpose}:{}", email.to_ascii_lowercase()))
        .execute(&mut **tx)
        .await?;

    let recent: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM platform.email_tokens
          WHERE lower(email) = lower($1) AND purpose = $2 AND created_at > now() - interval '1 hour'",
    )
    .bind(email)
    .bind(purpose)
    .fetch_one(&mut **tx)
    .await?;
    if recent >= cfg.max_codes_per_hour {
        return Err(Error::RateLimited);
    }

    let raw_token = new_token();
    let code = format!("{:06}", rand::random_range(0..1_000_000u32));
    let tok_hash = cfg.email_token_mac(purpose, &raw_token);
    let code_hash = cfg
        .email_code_mac(purpose, &email.to_ascii_lowercase(), &code)
        .finalize()
        .into_bytes()
        .to_vec();

    sqlx::query(
        "INSERT INTO platform.email_tokens (phone, email, purpose, token_hash, code_hash, expires_at)
         VALUES ($1, $2, $3, $4, $5, now() + make_interval(secs => $6))",
    )
    .bind(phone)
    .bind(email)
    .bind(purpose)
    .bind(tok_hash)
    .bind(code_hash)
    .bind(ttl_secs as f64)
    .execute(&mut **tx)
    .await?;

    Ok(PendingEmailToken {
        phone: phone.to_string(),
        email: email.to_string(),
        token: raw_token,
        code,
    })
}

async fn consume_email_code<'a>(
    pool: &PgPool,
    cfg: &AuthConfig,
    email_lower: &str,
    purpose: &str,
    code: &str,
) -> Result<(sqlx::Transaction<'a, sqlx::Postgres>, String)> {
    let code = code.trim();
    if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Error::InvalidCode);
    }
    let mut tx = pool.begin().await?;
    let latest: Option<(Uuid, String, Vec<u8>, i32, bool)> = sqlx::query_as(
        "SELECT id, phone, code_hash, attempts, expires_at > now()
           FROM platform.email_tokens
          WHERE lower(email) = lower($1) AND purpose = $2 AND consumed_at IS NULL
          ORDER BY created_at DESC
          LIMIT 1
          FOR UPDATE",
    )
    .bind(email_lower)
    .bind(purpose)
    .fetch_optional(&mut *tx)
    .await?;

    let Some((tok_id, phone, stored, attempts, live)) = latest else {
        return Err(Error::InvalidCode);
    };
    if !live {
        return Err(Error::InvalidCode);
    }
    if attempts >= cfg.max_attempts {
        return Err(Error::CodeLocked);
    }

    if cfg
        .email_code_mac(purpose, email_lower, code)
        .verify_slice(&stored)
        .is_err()
    {
        sqlx::query("UPDATE platform.email_tokens SET attempts = attempts + 1 WHERE id = $1")
            .bind(tok_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        return Err(Error::InvalidCode);
    }

    sqlx::query(
        "UPDATE platform.email_tokens SET consumed_at = now()
          WHERE lower(email) = lower($1) AND purpose = $2 AND consumed_at IS NULL",
    )
    .bind(email_lower)
    .bind(purpose)
    .execute(&mut *tx)
    .await?;

    Ok((tx, phone))
}

async fn create_session_on(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    cfg: &AuthConfig,
    phone: &str,
    memberships: &[Membership],
) -> Result<(String, Session)> {
    let picked = (memberships.len() == 1).then(|| &memberships[0]);
    let token = new_token();
    let session = sqlx::query_as::<_, Session>(
        "INSERT INTO platform.sessions (token_hash, phone, org_id, staff_id, expires_at)
         VALUES ($1, $2, $3, $4, now() + make_interval(secs => $5))
         RETURNING id, phone, org_id, staff_id, last_seen_at, expires_at",
    )
    .bind(token_hash(&token))
    .bind(phone)
    .bind(picked.map(|m| m.org_id))
    .bind(picked.map(|m| m.staff_id))
    .bind(cfg.session_ttl_secs as f64)
    .fetch_one(&mut **tx)
    .await?;
    Ok((token, session))
}

/// A code waiting to be delivered to a phone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingCode {
    pub phone: String,
    pub code: String,
}

/// How codes reach people.
///
/// An enum rather than a trait object keeps async simple.
#[derive(Clone, Debug)]
pub enum CodeSender {
    /// Write the code to the log. Development only.
    Log,
    /// Send it over WhatsApp. The code goes to Meta and nowhere else: it
    /// is not logged, and a failure reports only a status and error number.
    WhatsApp(crate::whatsapp::WhatsApp),
    /// Keep codes in memory so tests can read them.
    Capture(Arc<Mutex<Vec<PendingCode>>>),
}

impl CodeSender {
    pub fn capture() -> (Self, Arc<Mutex<Vec<PendingCode>>>) {
        let store = Arc::new(Mutex::new(Vec::new()));
        (CodeSender::Capture(store.clone()), store)
    }

    pub async fn send(&self, pending: PendingCode) -> Result<()> {
        match self {
            CodeSender::Log => {
                eprintln!(
                    "[ncrm dev] sign-in code for {}: {}",
                    pending.phone, pending.code
                );
                Ok(())
            }
            CodeSender::WhatsApp(client) => client
                .send_sign_in_code(&pending.phone, &pending.code)
                .await
                .map_err(|e| Error::Unavailable(e.to_string())),
            CodeSender::Capture(store) => {
                store.lock().expect("capture store poisoned").push(pending);
                Ok(())
            }
        }
    }
}

/// One studio a phone number works at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct Membership {
    pub org_id: Uuid,
    pub org_name: String,
    pub staff_id: Uuid,
    pub staff_name: String,
    pub role: StaffRole,
}

/// A signed-in session, as stored.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Session {
    pub id: Uuid,
    pub phone: String,
    pub org_id: Option<Uuid>,
    pub staff_id: Option<Uuid>,
    pub last_seen_at: OffsetDateTime,
    pub expires_at: OffsetDateTime,
}

/// The result of a successful `verify_code`.
#[derive(Debug, Clone)]
pub struct SignedIn {
    /// Goes in the browser's cookie. Never stored or logged.
    pub token: String,
    pub session: Session,
    pub memberships: Vec<Membership>,
}

/// Who is acting, inside which studio. Built for every studio-scoped request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct StaffContext {
    pub session_id: Uuid,
    pub org_id: Uuid,
    pub org_name: String,
    pub staff_id: Uuid,
    pub staff_name: String,
    pub phone: String,
    pub role: StaffRole,
}

/// Ask for a code.
///
/// Returns the code to deliver when the phone belongs to active staff, and
/// `None` when it does not. Callers should respond the same way in both
/// cases and deliver in the background, so the endpoint does not reveal who
/// is staff.
pub async fn request_code(
    pool: &PgPool,
    cfg: &AuthConfig,
    phone_as_typed: &str,
) -> Result<Option<PendingCode>> {
    let phone = phone::normalize(phone_as_typed)?;
    let mut tx = pool.begin().await?;

    // Serialize requests for the same phone so two parallel requests cannot
    // both slip under the hourly limit.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(&phone)
        .execute(&mut *tx)
        .await?;

    let recent: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM platform.login_codes
          WHERE phone = $1 AND created_at > now() - interval '1 hour'",
    )
    .bind(&phone)
    .fetch_one(&mut *tx)
    .await?;
    if recent >= cfg.max_codes_per_hour {
        return Err(Error::RateLimited);
    }

    let code = format!("{:06}", rand::random_range(0..1_000_000u32));
    let code_hash = cfg.code_mac(&phone, &code).finalize().into_bytes().to_vec();

    sqlx::query(
        "INSERT INTO platform.login_codes (phone, code_hash, expires_at)
         VALUES ($1, $2, now() + make_interval(secs => $3))",
    )
    .bind(&phone)
    .bind(code_hash)
    .bind(cfg.code_ttl_secs as f64)
    .execute(&mut *tx)
    .await?;

    let is_staff: bool = sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT 1 FROM staff s JOIN organizations o ON o.id = s.org_id
             WHERE s.phone = $1 AND s.active)",
    )
    .bind(&phone)
    .fetch_one(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(is_staff.then_some(PendingCode { phone, code }))
}

/// Check a code and, if it is right, start a session.
pub async fn verify_code(
    pool: &PgPool,
    cfg: &AuthConfig,
    phone_as_typed: &str,
    code: &str,
) -> Result<SignedIn> {
    let phone = phone::normalize(phone_as_typed).map_err(|_| Error::InvalidCode)?;
    let code = code.trim();
    if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Error::InvalidCode);
    }

    let mut tx = pool.begin().await?;

    // Only the newest unused code counts. FOR UPDATE stops two parallel
    // guesses from both reading the same attempt count.
    let latest: Option<(Uuid, Vec<u8>, i32, bool)> = sqlx::query_as(
        "SELECT id, code_hash, attempts, expires_at > now()
           FROM platform.login_codes
          WHERE phone = $1 AND consumed_at IS NULL
          ORDER BY created_at DESC
          LIMIT 1
          FOR UPDATE",
    )
    .bind(&phone)
    .fetch_optional(&mut *tx)
    .await?;

    let Some((code_id, stored, attempts, live)) = latest else {
        return Err(Error::InvalidCode);
    };
    if !live {
        return Err(Error::InvalidCode);
    }
    if attempts >= cfg.max_attempts {
        return Err(Error::CodeLocked);
    }

    // verify_slice compares in constant time.
    if cfg.code_mac(&phone, code).verify_slice(&stored).is_err() {
        sqlx::query("UPDATE platform.login_codes SET attempts = attempts + 1 WHERE id = $1")
            .bind(code_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        return Err(Error::InvalidCode);
    }

    // Right code. Use it up, along with any older unused ones.
    sqlx::query(
        "UPDATE platform.login_codes SET consumed_at = now()
          WHERE phone = $1 AND consumed_at IS NULL",
    )
    .bind(&phone)
    .execute(&mut *tx)
    .await?;

    let memberships = memberships_on(&mut tx, &phone).await?;
    if memberships.is_empty() {
        // A code was issued for a number that is not staff (or no longer is).
        tx.commit().await?;
        return Err(Error::InvalidCode);
    }
    let picked = (memberships.len() == 1).then(|| &memberships[0]);

    let token = new_token();
    let session = sqlx::query_as::<_, Session>(
        "INSERT INTO platform.sessions (token_hash, phone, org_id, staff_id, expires_at)
         VALUES ($1, $2, $3, $4, now() + make_interval(secs => $5))
         RETURNING id, phone, org_id, staff_id, last_seen_at, expires_at",
    )
    .bind(token_hash(&token))
    .bind(&phone)
    .bind(picked.map(|m| m.org_id))
    .bind(picked.map(|m| m.staff_id))
    .bind(cfg.session_ttl_secs as f64)
    .fetch_one(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(SignedIn {
        token,
        session,
        memberships,
    })
}

/// Studios this phone number works at, by studio name.
pub async fn memberships(pool: &PgPool, phone_e164: &str) -> Result<Vec<Membership>> {
    let mut conn = pool.acquire().await?;
    memberships_on(&mut conn, phone_e164).await
}

async fn memberships_on(
    conn: &mut sqlx::PgConnection,
    phone_e164: &str,
) -> Result<Vec<Membership>> {
    let rows = sqlx::query_as::<_, Membership>(
        "SELECT o.id AS org_id, o.name AS org_name, s.id AS staff_id,
                s.name AS staff_name, s.role
           FROM staff s JOIN organizations o ON o.id = s.org_id
          WHERE s.phone = $1 AND s.active
          ORDER BY o.name, o.id",
    )
    .bind(phone_e164)
    .fetch_all(conn)
    .await?;
    Ok(rows)
}

/// Turn a cookie token into a live session, or `None` if it is unknown,
/// expired or signed out.
pub async fn session_from_token(pool: &PgPool, token: &str) -> Result<Option<Session>> {
    let session = sqlx::query_as::<_, Session>(
        "SELECT id, phone, org_id, staff_id, last_seen_at, expires_at
           FROM platform.sessions
          WHERE token_hash = $1 AND revoked_at IS NULL AND expires_at > now()",
    )
    .bind(token_hash(token))
    .fetch_optional(pool)
    .await?;

    // Record activity at most every five minutes, so reads do not turn into
    // a write on every request.
    if let Some(s) = &session {
        if OffsetDateTime::now_utc() - s.last_seen_at > time::Duration::minutes(5) {
            sqlx::query("UPDATE platform.sessions SET last_seen_at = now() WHERE id = $1")
                .bind(s.id)
                .execute(pool)
                .await?;
        }
    }
    Ok(session)
}

/// The studio context for a session, or `None` if no studio is picked or the
/// person no longer works there (deactivated, or their number changed).
pub async fn staff_context(pool: &PgPool, session: &Session) -> Result<Option<StaffContext>> {
    let (Some(org_id), Some(staff_id)) = (session.org_id, session.staff_id) else {
        return Ok(None);
    };
    let ctx = sqlx::query_as::<_, StaffContext>(
        "SELECT $1::uuid AS session_id, o.id AS org_id, o.name AS org_name,
                s.id AS staff_id, s.name AS staff_name, s.phone, s.role
           FROM staff s JOIN organizations o ON o.id = s.org_id
          WHERE s.org_id = $2 AND s.id = $3 AND s.active AND s.phone = $4",
    )
    .bind(session.id)
    .bind(org_id)
    .bind(staff_id)
    .bind(&session.phone)
    .fetch_optional(pool)
    .await?;
    Ok(ctx)
}

/// Switch a session to one of the studios its phone works at.
pub async fn select_studio(pool: &PgPool, session: &Session, org_id: Uuid) -> Result<Session> {
    let staff_id: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM staff WHERE org_id = $1 AND phone = $2 AND active")
            .bind(org_id)
            .bind(&session.phone)
            .fetch_optional(pool)
            .await?;
    // Not working there looks the same as the studio not existing.
    let staff_id = staff_id.ok_or(Error::NotFound)?;

    let updated = sqlx::query_as::<_, Session>(
        "UPDATE platform.sessions SET org_id = $2, staff_id = $3
          WHERE id = $1 AND revoked_at IS NULL
          RETURNING id, phone, org_id, staff_id, last_seen_at, expires_at",
    )
    .bind(session.id)
    .bind(org_id)
    .bind(staff_id)
    .fetch_one(pool)
    .await?;
    Ok(updated)
}

/// End a session. Unknown tokens are ignored.
pub async fn sign_out(pool: &PgPool, token: &str) -> Result<()> {
    sqlx::query(
        "UPDATE platform.sessions SET revoked_at = now()
          WHERE token_hash = $1 AND revoked_at IS NULL",
    )
    .bind(token_hash(token))
    .execute(pool)
    .await?;
    Ok(())
}

fn new_token() -> String {
    let bytes: [u8; 32] = rand::random();
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

fn token_hash(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

fn opaque_state_hash(cfg: &AuthConfig, raw: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(&cfg.secret).expect("HMAC accepts any key length");
    mac.update(b"google-oauth:");
    mac.update(raw.as_bytes());
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes())
}

fn clean_google_next_path(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with('/')
        && !trimmed.starts_with("//")
        && !trimmed.starts_with("/\\")
        && !trimmed.starts_with("/api/")
        && !trimmed.contains(['\r', '\n'])
        && !trimmed.chars().any(|c| c.is_whitespace())
    {
        trimmed.to_string()
    } else {
        "/".to_string()
    }
}

#[derive(Debug, Clone)]
pub struct GoogleAuthStart {
    pub auth_url: String,
    pub state: String,
}

#[derive(Debug, Clone)]
pub struct GoogleSignupTicket {
    pub sub: String,
    pub email: String,
    pub name: String,
}

pub enum GoogleLoginOutcome {
    SignedIn {
        signed_in: SignedInWithAccount,
        next_path: String,
    },
    NeedsSignup {
        signup_token: String,
        email: String,
        name: String,
    },
}

/// Start a Google OAuth / OIDC login flow using PKCE S256 and single-use CSRF state.
pub async fn start_google_oauth(
    pool: &PgPool,
    cfg: &AuthConfig,
    google: &GoogleOAuthConfig,
    redirect_uri: &str,
    next_path: &str,
) -> Result<GoogleAuthStart> {
    let state = new_token();
    let pkce_verifier = new_token();
    let code_challenge = GoogleOAuthConfig::pkce_challenge(&pkce_verifier);
    let auth_url = google.auth_url(redirect_uri, &state, &code_challenge)?;
    let safe_next = clean_google_next_path(next_path);

    sqlx::query(
        "INSERT INTO platform.google_oauth_states (state_hash, pkce_verifier, redirect_uri, next_path, expires_at)
         VALUES ($1, $2, $3, $4, now() + interval '10 minutes')",
    )
    .bind(opaque_state_hash(cfg, &state))
    .bind(&pkce_verifier)
    .bind(redirect_uri)
    .bind(&safe_next)
    .execute(pool)
    .await?;

    Ok(GoogleAuthStart { auth_url, state })
}

/// Verify and atomically consume the single-use Google OAuth CSRF state, returning
/// `(pkce_verifier, next_path)`.
pub async fn consume_google_oauth_state(
    pool: &PgPool,
    cfg: &AuthConfig,
    state: &str,
    redirect_uri: &str,
) -> Result<(String, String)> {
    let clean_state = state.trim();
    if clean_state.is_empty() {
        return Err(Error::InvalidCode);
    }
    let row: Option<(String, String, String)> = sqlx::query_as(
        "DELETE FROM platform.google_oauth_states
          WHERE state_hash = $1 AND expires_at > clock_timestamp()
          RETURNING pkce_verifier, redirect_uri, next_path",
    )
    .bind(opaque_state_hash(cfg, clean_state))
    .fetch_optional(pool)
    .await?;

    let Some((pkce_verifier, expected_redirect, next_path)) = row else {
        return Err(Error::InvalidCode);
    };
    if expected_redirect != redirect_uri.trim() {
        return Err(Error::InvalidCode);
    }
    Ok((pkce_verifier, next_path))
}

/// Finish Google sign-in after verifying identity from Google.
/// - Matches by `google_sub`, or auto-links by verified `email` (on `platform.accounts` or
///   active `staff.email` records).
/// - If no active studio user matches and `allow_self_serve_signup` is true, mints a
///   single-use `google_signup_token` so `/sign-up` only asks for Studio name & Phone.
pub async fn complete_google_login(
    pool: &PgPool,
    cfg: &AuthConfig,
    identity: GoogleIdentity,
    next_path: String,
    allow_self_serve_signup: bool,
) -> Result<GoogleLoginOutcome> {
    if !identity.email_verified {
        return Err(Error::Invalid(
            "Google did not confirm your email address.".into(),
        ));
    }
    let email = normalize_email(&identity.email)?;
    let safe_next = clean_google_next_path(&next_path);

    let mut tx = pool.begin().await?;

    let by_sub = sqlx::query_as::<_, AccountRow>(
        "SELECT phone, email, email_verified_at, password_hash, failed_password_attempts, locked_until, google_sub
           FROM platform.accounts
          WHERE google_sub = $1
          FOR UPDATE",
    )
    .bind(&identity.sub)
    .fetch_optional(&mut *tx)
    .await?;

    let matched_account = if let Some(acc) = by_sub {
        Some(acc)
    } else {
        let by_email = sqlx::query_as::<_, AccountRow>(
            "SELECT phone, email, email_verified_at, password_hash, failed_password_attempts, locked_until, google_sub
               FROM platform.accounts
              WHERE lower(email) = lower($1)
              FOR UPDATE",
        )
        .bind(&email)
        .fetch_optional(&mut *tx)
        .await?;

        if let Some(acc) = by_email {
            if let Some(ref bound_sub) = acc.google_sub {
                if bound_sub != &identity.sub {
                    return Err(Error::Conflict(
                        "Another Google account is already linked to this email.".into(),
                    ));
                }
            }
            let updated = sqlx::query_as::<_, AccountRow>(
                "UPDATE platform.accounts
                    SET google_sub = $2,
                        email_verified_at = coalesce(email_verified_at, now()),
                        updated_at = now()
                  WHERE phone = $1
                  RETURNING phone, email, email_verified_at, password_hash, failed_password_attempts, locked_until, google_sub",
            )
            .bind(&acc.phone)
            .bind(&identity.sub)
            .fetch_one(&mut *tx)
            .await?;
            Some(updated)
        } else {
            let staff_phones: Vec<String> = sqlx::query_scalar(
                "SELECT DISTINCT s.phone
                   FROM staff s
                   JOIN organizations o ON o.id = s.org_id
                  WHERE lower(s.email) = lower($1) AND s.active = true",
            )
            .bind(&email)
            .fetch_all(&mut *tx)
            .await?;

            match staff_phones.len() {
                0 => None,
                1 => {
                    let staff_phone = &staff_phones[0];
                    let row_by_phone = sqlx::query_as::<_, AccountRow>(
                        "SELECT phone, email, email_verified_at, password_hash, failed_password_attempts, locked_until, google_sub
                           FROM platform.accounts
                          WHERE phone = $1
                          FOR UPDATE",
                    )
                    .bind(staff_phone)
                    .fetch_optional(&mut *tx)
                    .await?;

                    if let Some(acc) = row_by_phone {
                        if let Some(ref existing_em) = acc.email {
                            if existing_em.to_ascii_lowercase() != email {
                                return Err(Error::Conflict(
                                    "Your studio profile already uses a different sign-in email."
                                        .into(),
                                ));
                            }
                        }
                        if let Some(ref existing_sub) = acc.google_sub {
                            if existing_sub != &identity.sub {
                                return Err(Error::Conflict(
                                    "Another Google account is already linked to this studio profile."
                                        .into(),
                                ));
                            }
                        }
                        let linked = sqlx::query_as::<_, AccountRow>(
                            "UPDATE platform.accounts
                                SET email = coalesce(email, $2),
                                    email_verified_at = coalesce(email_verified_at, now()),
                                    google_sub = $3,
                                    updated_at = now()
                              WHERE phone = $1
                              RETURNING phone, email, email_verified_at, password_hash, failed_password_attempts, locked_until, google_sub",
                        )
                        .bind(staff_phone)
                        .bind(&email)
                        .bind(&identity.sub)
                        .fetch_one(&mut *tx)
                        .await?;
                        Some(linked)
                    } else {
                        let inserted = sqlx::query_as::<_, AccountRow>(
                            "INSERT INTO platform.accounts (phone, email, email_verified_at, google_sub)
                             VALUES ($1, $2, now(), $3)
                             RETURNING phone, email, email_verified_at, password_hash, failed_password_attempts, locked_until, google_sub",
                        )
                        .bind(staff_phone)
                        .bind(&email)
                        .bind(&identity.sub)
                        .fetch_one(&mut *tx)
                        .await?;
                        Some(inserted)
                    }
                }
                _ => {
                    return Err(Error::Conflict(
                        "Multiple studio profiles share this email. Sign in with your phone number."
                            .into(),
                    ));
                }
            }
        }
    };

    if let Some(acc) = matched_account {
        let memberships = memberships_on(&mut tx, &acc.phone).await?;
        if !memberships.is_empty() {
            let (token, session) =
                create_session_on(&mut tx, cfg, &acc.phone, &memberships).await?;
            tx.commit().await?;
            let resolved_next = if session.org_id.is_none() {
                "/choose-studio".to_string()
            } else {
                safe_next
            };
            return Ok(GoogleLoginOutcome::SignedIn {
                signed_in: SignedInWithAccount {
                    token,
                    session,
                    memberships,
                    account: acc.snapshot(),
                },
                next_path: resolved_next,
            });
        }
        let had_staff: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM staff WHERE phone = $1)")
                .bind(&acc.phone)
                .fetch_one(&mut *tx)
                .await?;
        if had_staff {
            return Err(Error::InvalidCode);
        }
    }

    if !allow_self_serve_signup {
        return Err(Error::Forbidden);
    }

    let signup_token = new_token();
    sqlx::query(
        "INSERT INTO platform.google_signup_tokens (token_hash, google_sub, email, display_name, expires_at)
         VALUES ($1, $2, $3, $4, now() + interval '15 minutes')",
    )
    .bind(opaque_state_hash(cfg, &signup_token))
    .bind(&identity.sub)
    .bind(&email)
    .bind(&identity.name)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(GoogleLoginOutcome::NeedsSignup {
        signup_token,
        email,
        name: identity.name,
    })
}

/// Inspect a single-use Google signup ticket (without consuming it yet).
pub async fn inspect_google_signup_token(
    pool: &PgPool,
    cfg: &AuthConfig,
    token: &str,
) -> Result<GoogleSignupTicket> {
    let clean = token.trim();
    if clean.is_empty() {
        return Err(Error::InvalidCode);
    }
    let row: Option<(String, String, String)> = sqlx::query_as(
        "SELECT google_sub, email, display_name
           FROM platform.google_signup_tokens
          WHERE token_hash = $1 AND consumed_at IS NULL AND expires_at > clock_timestamp()",
    )
    .bind(opaque_state_hash(cfg, clean))
    .fetch_optional(pool)
    .await?;

    let Some((sub, email, name)) = row else {
        return Err(Error::InvalidCode);
    };
    Ok(GoogleSignupTicket { sub, email, name })
}

/// Precheck a Google signup ticket + phone + optional password BEFORE creating an org.
pub async fn precheck_google_signup(
    pool: &PgPool,
    cfg: &AuthConfig,
    token: &str,
    phone_raw: &str,
    password_raw: Option<&str>,
) -> Result<GoogleSignupTicket> {
    let ticket = inspect_google_signup_token(pool, cfg, token).await?;
    precheck_signup_account(pool, phone_raw, Some(&ticket.email), password_raw).await?;
    let sub_taken: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM platform.accounts WHERE google_sub = $1)")
            .bind(&ticket.sub)
            .fetch_one(pool)
            .await?;
    if sub_taken {
        return Err(Error::Conflict(
            "This Google account is already linked to another studio.".into(),
        ));
    }
    Ok(ticket)
}

/// Consume the Google signup token, link the verified Google email/sub onto `platform.accounts`,
/// and mint an authenticated session.
pub async fn complete_google_signup_account(
    pool: &PgPool,
    cfg: &AuthConfig,
    phone_raw: &str,
    token: &str,
    password_raw: Option<&str>,
) -> Result<SignedInWithAccount> {
    let phone = phone::normalize(phone_raw)?;
    let pw_hash = match password_raw.map(str::trim).filter(|s| !s.is_empty()) {
        Some(pw) => {
            validate_password(pw)?;
            Some(hash_password(pw)?)
        }
        None => None,
    };

    let mut tx = pool.begin().await?;
    let consumed: Option<(String, String)> = sqlx::query_as(
        "UPDATE platform.google_signup_tokens
            SET consumed_at = clock_timestamp()
          WHERE token_hash = $1 AND consumed_at IS NULL AND expires_at > clock_timestamp()
          RETURNING google_sub, email",
    )
    .bind(opaque_state_hash(cfg, token.trim()))
    .fetch_optional(&mut *tx)
    .await?;
    let Some((google_sub, email)) = consumed else {
        return Err(Error::InvalidCode);
    };

    let existing_by_phone = sqlx::query_as::<_, AccountRow>(
        "SELECT phone, email, email_verified_at, password_hash, failed_password_attempts, locked_until, google_sub
           FROM platform.accounts
          WHERE phone = $1
          FOR UPDATE",
    )
    .bind(&phone)
    .fetch_optional(&mut *tx)
    .await?;

    let acc = if let Some(acc) = existing_by_phone {
        if acc.email.is_some() || acc.password_hash.is_some() || acc.google_sub.is_some() {
            return Err(Error::Conflict(
                "An account with this phone number already exists. Sign in instead.".into(),
            ));
        }
        sqlx::query_as::<_, AccountRow>(
            "UPDATE platform.accounts
                SET email = $2,
                    email_verified_at = now(),
                    google_sub = $3,
                    password_hash = coalesce($4, password_hash),
                    updated_at = now()
              WHERE phone = $1
              RETURNING phone, email, email_verified_at, password_hash, failed_password_attempts, locked_until, google_sub",
        )
        .bind(&phone)
        .bind(&email)
        .bind(&google_sub)
        .bind(pw_hash.as_deref())
        .fetch_one(&mut *tx)
        .await?
    } else {
        sqlx::query_as::<_, AccountRow>(
            "INSERT INTO platform.accounts (phone, email, email_verified_at, google_sub, password_hash)
             VALUES ($1, $2, now(), $3, $4)
             RETURNING phone, email, email_verified_at, password_hash, failed_password_attempts, locked_until, google_sub",
        )
        .bind(&phone)
        .bind(&email)
        .bind(&google_sub)
        .bind(pw_hash.as_deref())
        .fetch_one(&mut *tx)
        .await?
    };

    let memberships = memberships_on(&mut tx, &phone).await?;
    let (session_tok, session) = create_session_on(&mut tx, cfg, &phone, &memberships).await?;
    tx.commit().await?;
    Ok(SignedInWithAccount {
        token: session_tok,
        session,
        memberships,
        account: acc.snapshot(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_secrets_are_refused() {
        assert!(AuthConfig::new(vec![0u8; 31]).is_err());
        assert!(AuthConfig::new(vec![0u8; 32]).is_ok());
    }

    #[test]
    fn the_secret_never_shows_in_debug_output() {
        let cfg = AuthConfig::new(b"super-secret-value-that-is-32-bytes!".to_vec()).unwrap();
        assert!(!format!("{cfg:?}").contains("super-secret"));
    }

    #[test]
    fn a_code_hash_only_matches_its_own_phone() {
        let cfg = AuthConfig::new(vec![7u8; 32]).unwrap();
        let tag = cfg
            .code_mac("+919876543210", "123456")
            .finalize()
            .into_bytes();
        assert!(cfg
            .code_mac("+919876543210", "123456")
            .verify_slice(&tag)
            .is_ok());
        assert!(cfg
            .code_mac("+919876543211", "123456")
            .verify_slice(&tag)
            .is_err());
        assert!(cfg
            .code_mac("+919876543210", "123457")
            .verify_slice(&tag)
            .is_err());
    }

    #[test]
    fn tokens_are_long_random_and_url_safe() {
        let a = new_token();
        let b = new_token();
        assert_ne!(a, b);
        assert_eq!(a.len(), 43); // 32 bytes, base64 without padding
        assert!(a
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'));
        assert_eq!(token_hash(&a).len(), 32);
    }
}

/// What `cleanup` removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Cleanup {
    pub codes: u64,
    pub sessions: u64,
}

/// Delete sign-in records nobody needs any more: codes older than a day
/// (they stop working after ten minutes; a day keeps the "5 codes an hour"
/// limit honest), and sessions that expired or were signed out more than a
/// week ago.
///
/// Runs outside any studio, like the rest of this module: these tables
/// belong to no studio. Called by the worker (`jobs::housekeeping`).
pub async fn cleanup(pool: &PgPool) -> Result<Cleanup> {
    let codes =
        sqlx::query("DELETE FROM platform.login_codes WHERE created_at < now() - interval '1 day'")
            .execute(pool)
            .await?
            .rows_affected();
    let sessions = sqlx::query(
        "DELETE FROM platform.sessions
          WHERE expires_at < now() - interval '7 days'
             OR revoked_at < now() - interval '7 days'",
    )
    .execute(pool)
    .await?
    .rows_affected();
    let _ = sqlx::query(
        "DELETE FROM platform.email_tokens WHERE created_at < now() - interval '1 day'",
    )
    .execute(pool)
    .await;
    let _ = sqlx::query(
        "DELETE FROM platform.rate_limits WHERE window_started_at < now() - interval '1 day'",
    )
    .execute(pool)
    .await;
    let _ = sqlx::query(
        "DELETE FROM platform.google_oauth_states WHERE expires_at < now() - interval '1 day'",
    )
    .execute(pool)
    .await;
    let _ = sqlx::query(
        "DELETE FROM platform.google_signup_tokens WHERE expires_at < now() - interval '1 day'",
    )
    .execute(pool)
    .await;
    Ok(Cleanup { codes, sessions })
}

// ============================================================================
// TEMPORARY TEST ACCOUNT BOOTSTRAP (REMOVE BEFORE PRODUCTION)
// ============================================================================

pub const DEFAULT_TEMP_TEST_STUDIO_SLUG: &str = "temp-test-studio";
pub const DEFAULT_TEMP_TEST_STUDIO_NAME: &str = "Temp Test Studio";
pub const DEFAULT_TEMP_TEST_OWNER_NAME: &str = "Temp Test Owner";
pub const DEFAULT_TEMP_TEST_PHONE: &str = "+916000000099";
pub const DEFAULT_TEMP_TEST_EMAIL: &str = "temp@ncrm.test";
pub const DEFAULT_TEMP_TEST_PASSWORD: &str = "TempTest#2026!";

/// Env-gated temporary test account settings (`ENABLE_TEMP_TEST_ACCOUNT=true`).
/// Disabled by default; remove before production cutover (see `docs/TEMP_TEST_CREDENTIALS.md`).
#[derive(Clone)]
pub struct TempTestAccountConfig {
    pub studio_slug: String,
    pub studio_name: String,
    pub owner_name: String,
    pub phone: String,
    pub email: String,
    pub password: String,
}

impl std::fmt::Debug for TempTestAccountConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TempTestAccountConfig")
            .field("studio_slug", &self.studio_slug)
            .field("studio_name", &self.studio_name)
            .field("owner_name", &self.owner_name)
            .field("phone", &self.phone)
            .field("email", &self.email)
            .field("password", &"<hidden>")
            .finish()
    }
}

impl TempTestAccountConfig {
    /// Load temporary test account settings when `ENABLE_TEMP_TEST_ACCOUNT` is true.
    /// Returns `Ok(None)` when unset or false; fails loudly on unrecognized flags or invalid overrides.
    pub fn from_vars(
        get: impl Fn(&str) -> Option<String>,
    ) -> std::result::Result<Option<Self>, String> {
        let var = |name: &str| get(name).filter(|v| !v.is_empty());
        match var("ENABLE_TEMP_TEST_ACCOUNT")
            .map(|v| v.trim().to_ascii_lowercase())
            .as_deref()
        {
            None | Some("0" | "false" | "no" | "off") => return Ok(None),
            Some("1" | "true" | "yes" | "on") => {}
            Some(other) => {
                return Err(format!(
                    "ENABLE_TEMP_TEST_ACCOUNT={other:?} is invalid; use true or false"
                ))
            }
        }

        let studio_slug = crate::orgs::clean_slug(
            &var("TEMP_TEST_STUDIO_SLUG").unwrap_or_else(|| DEFAULT_TEMP_TEST_STUDIO_SLUG.into()),
        )
        .map_err(|e| e.to_string())?;
        let studio_name = crate::validate::required(
            &var("TEMP_TEST_STUDIO_NAME").unwrap_or_else(|| DEFAULT_TEMP_TEST_STUDIO_NAME.into()),
            120,
            "TEMP_TEST_STUDIO_NAME",
        )
        .map_err(|e| e.to_string())?;
        let owner_name = crate::validate::required(
            &var("TEMP_TEST_OWNER_NAME").unwrap_or_else(|| DEFAULT_TEMP_TEST_OWNER_NAME.into()),
            120,
            "TEMP_TEST_OWNER_NAME",
        )
        .map_err(|e| e.to_string())?;
        let phone = phone::normalize(
            &var("TEMP_TEST_PHONE").unwrap_or_else(|| DEFAULT_TEMP_TEST_PHONE.into()),
        )
        .map_err(|e| e.to_string())?;
        let email = normalize_email(
            &var("TEMP_TEST_EMAIL").unwrap_or_else(|| DEFAULT_TEMP_TEST_EMAIL.into()),
        )
        .map_err(|e| e.to_string())?;
        let password =
            var("TEMP_TEST_PASSWORD").unwrap_or_else(|| DEFAULT_TEMP_TEST_PASSWORD.into());
        validate_password(&password).map_err(|e| e.to_string())?;

        Ok(Some(Self {
            studio_slug,
            studio_name,
            owner_name,
            phone,
            email,
            password,
        }))
    }
}

/// Result of provisioning/verifying the temporary test studio and owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TempTestSeedOutcome {
    pub org_id: Uuid,
    pub staff_id: Uuid,
    pub studio_slug: String,
    pub created_studio: bool,
    pub created_account: bool,
    pub seeded_sample_data: bool,
}

/// Idempotently upsert `platform.accounts` credentials for the temporary test owner
/// without overwriting any real user's conflicting phone or email.
pub async fn upsert_temp_account_credentials(
    pool: &PgPool,
    phone_as_typed: &str,
    email_raw: &str,
    password: &str,
) -> Result<bool> {
    let phone = phone::normalize(phone_as_typed)?;
    let email = normalize_email(email_raw)?;
    validate_password(password)?;

    let mut tx = pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("ncrm:temp-account:{phone}"))
        .execute(&mut *tx)
        .await?;
    let created = upsert_temp_account_credentials_on(&mut tx, &phone, &email, password).await?;
    tx.commit().await?;
    Ok(created)
}

async fn upsert_temp_account_credentials_on(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    phone: &str,
    email: &str,
    password: &str,
) -> Result<bool> {
    let taken_by: Option<String> = sqlx::query_scalar(
        "SELECT phone FROM platform.accounts WHERE lower(email) = lower($1) AND phone <> $2 FOR UPDATE",
    )
    .bind(email)
    .bind(phone)
    .fetch_optional(&mut **tx)
    .await?;
    if taken_by.is_some() {
        return Err(Error::Conflict(
            "Temporary test email already belongs to another account.".into(),
        ));
    }

    let existing = sqlx::query_as::<_, AccountRow>(
        "SELECT phone, email, email_verified_at, password_hash, failed_password_attempts, locked_until, google_sub
           FROM platform.accounts
          WHERE phone = $1
          FOR UPDATE",
    )
    .bind(phone)
    .fetch_optional(&mut **tx)
    .await?;

    if let Some(acc) = existing {
        if acc
            .email
            .as_deref()
            .is_some_and(|cur| !cur.eq_ignore_ascii_case(email))
        {
            return Err(Error::Conflict(
                "Temporary test phone is already linked to a different email.".into(),
            ));
        }
        let pw_matches = acc
            .password_hash
            .as_deref()
            .is_some_and(|stored| verify_password(password, stored));
        if !pw_matches
            || acc.email.is_none()
            || acc.email_verified_at.is_none()
            || acc.failed_password_attempts > 0
            || acc.locked_until.is_some()
        {
            let next_hash = if pw_matches {
                None
            } else {
                Some(hash_password(password)?)
            };
            sqlx::query(
                "UPDATE platform.accounts
                    SET email = $2,
                        email_verified_at = coalesce(email_verified_at, now()),
                        password_hash = coalesce($3, password_hash),
                        failed_password_attempts = 0,
                        locked_until = NULL,
                        updated_at = now()
                  WHERE phone = $1",
            )
            .bind(phone)
            .bind(email)
            .bind(next_hash)
            .execute(&mut **tx)
            .await?;
        }
        Ok(false)
    } else {
        let pw_hash = hash_password(password)?;
        sqlx::query(
            "INSERT INTO platform.accounts (phone, email, email_verified_at, password_hash)
             VALUES ($1, $2, now(), $3)",
        )
        .bind(phone)
        .bind(email)
        .bind(pw_hash)
        .execute(&mut **tx)
        .await?;
        Ok(true)
    }
}

/// Idempotently seed the temporary test studio, owner, branch, and verified credentials
/// when `ENABLE_TEMP_TEST_ACCOUNT=true`. Refuses to hijack any pre-existing user or studio.
pub async fn ensure_temp_test_account(
    pool: &PgPool,
    cfg: &TempTestAccountConfig,
) -> Result<TempTestSeedOutcome> {
    let studio_slug = crate::orgs::clean_slug(&cfg.studio_slug)?;
    let studio_name = crate::validate::required(&cfg.studio_name, 120, "Studio name")?;
    let owner_name = crate::validate::required(&cfg.owner_name, 120, "Owner name")?;
    let phone = phone::normalize(&cfg.phone)?;
    let email = normalize_email(&cfg.email)?;
    validate_password(&cfg.password)?;

    let mut tx = pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("ncrm:temp-test-account:{studio_slug}"))
        .execute(&mut *tx)
        .await?;

    let created_account =
        upsert_temp_account_credentials_on(&mut tx, &phone, &email, &cfg.password).await?;

    let existing_org_id: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM organizations WHERE slug = $1 FOR UPDATE")
            .bind(&studio_slug)
            .fetch_optional(&mut *tx)
            .await?;

    if let Some(org_id) = existing_org_id {
        let staff_row: Option<(Uuid, StaffRole, bool, Option<String>)> = sqlx::query_as(
            "SELECT id, role, active, email FROM staff WHERE org_id = $1 AND phone = $2 FOR UPDATE",
        )
        .bind(org_id)
        .bind(&phone)
        .fetch_optional(&mut *tx)
        .await?;

        let Some((staff_id, role, active, staff_email)) = staff_row else {
            return Err(Error::Conflict(
                "Temporary test studio already exists with another owner.".into(),
            ));
        };
        if role != StaffRole::Owner || !active {
            return Err(Error::Conflict(
                "Temporary test staff member is inactive or not an owner.".into(),
            ));
        }

        let mut tenant_tx = crate::db::TenantTx::from_owner_tx(tx, org_id).await?;
        let actor = crate::access::Actor {
            staff_id,
            role: StaffRole::Owner,
        };
        if staff_email.as_deref() != Some(email.as_str()) {
            crate::staff::set_email(&mut tenant_tx, staff_id, Some(&email)).await?;
        }
        let seeded_sample_data = crate::demo_seed::seed_temp_studio(&mut tenant_tx, actor).await?;
        tenant_tx.commit().await?;
        if seeded_sample_data {
            let _ =
                crate::messaging::send_queued(pool, org_id, &crate::whatsapp::MessageSender::Test)
                    .await?;
        }
        return Ok(TempTestSeedOutcome {
            org_id,
            staff_id,
            studio_slug,
            created_studio: false,
            created_account,
            seeded_sample_data,
        });
    }

    let (org, owner, mut tenant_tx) = crate::orgs::provision_in_tx(
        tx,
        crate::orgs::ProvisionStudio {
            name: studio_name,
            slug: studio_slug.clone(),
            owner_phone: phone,
            owner_name,
            timezone: None,
        },
    )
    .await?;
    let actor = crate::access::Actor {
        staff_id: owner.id,
        role: owner.role,
    };
    crate::staff::set_email(&mut tenant_tx, owner.id, Some(&email)).await?;
    let seeded_sample_data = crate::demo_seed::seed_temp_studio(&mut tenant_tx, actor).await?;
    tenant_tx.commit().await?;
    if seeded_sample_data {
        let _ = crate::messaging::send_queued(pool, org.id, &crate::whatsapp::MessageSender::Test)
            .await?;
    }

    Ok(TempTestSeedOutcome {
        org_id: org.id,
        staff_id: owner.id,
        studio_slug,
        created_studio: true,
        created_account,
        seeded_sample_data,
    })
}
