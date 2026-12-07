//! `/auth/*`: asking for a code, signing in, picking a studio, signing out.

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use ncrm_core::access::Capability;
use ncrm_core::auth::{self, AccountSnapshot, Membership, Session};
use ncrm_core::email;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::error::ApiError;
use crate::extract::{Body, Params, SignedIn};
use crate::AppState;

#[derive(Deserialize)]
pub struct CodeRequest {
    #[serde(alias = "phone")]
    pub identifier: String,
}

#[derive(Deserialize)]
pub struct VerifyRequest {
    #[serde(alias = "phone")]
    pub identifier: String,
    pub code: String,
}

#[derive(Deserialize)]
pub struct LoginRequest {
    pub identifier: String,
    pub password: String,
}

#[derive(Deserialize)]
pub struct ForgotPasswordRequest {
    pub identifier: String,
}

#[derive(Deserialize)]
pub struct ResetPasswordRequest {
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub code: Option<String>,
    pub password: String,
}

#[derive(Deserialize)]
pub struct ChangePasswordRequest {
    #[serde(default)]
    pub current_password: Option<String>,
    pub new_password: String,
}

#[derive(Deserialize)]
pub struct SendVerificationRequest {
    #[serde(default)]
    pub email: Option<String>,
}

#[derive(Deserialize)]
pub struct VerifyEmailRequest {
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub code: Option<String>,
}

#[derive(Deserialize)]
pub struct StudioRequest {
    pub org_id: Uuid,
}

/// What the dashboard needs to know about the signed-in person.
#[derive(Serialize)]
pub struct Me {
    pub phone: String,
    pub email: Option<String>,
    pub email_verified: bool,
    pub has_password: bool,
    pub google_linked: bool,
    /// The studio this session is in, or null if one must be picked.
    pub studio: Option<CurrentStudio>,
    /// Every studio this phone works at, for the studio switcher.
    pub memberships: Vec<Membership>,
}

#[derive(Serialize)]
pub struct CurrentStudio {
    pub org_id: Uuid,
    pub org_name: String,
    pub staff_id: Uuid,
    pub staff_name: String,
    pub role: ncrm_core::staff::StaffRole,
    /// What the role may do, so the UI can hide what it can't.
    pub capabilities: Vec<Capability>,
    pub plan_code: String,
    pub subscription_status: String,
    pub subscription_active: bool,
    pub whatsapp_connected: bool,
}

/// `POST /auth/login` — sign in with email or phone + password.
pub async fn login(
    State(state): State<AppState>,
    jar: CookieJar,
    Body(body): Body<LoginRequest>,
) -> Result<(CookieJar, Json<Me>), ApiError> {
    let signed_in =
        auth::login_with_password(&state.pool, &state.auth, &body.identifier, &body.password)
            .await?;
    let cookie = session_cookie(&state, signed_in.token.clone());
    let me = describe_with_account(
        &state,
        &signed_in.session,
        signed_in.memberships,
        signed_in.account,
    )
    .await?;
    Ok((jar.add(cookie), Json(me)))
}

/// `POST /auth/code` — always answers 202 the same way, whether or not the
/// phone/email is active staff, and delivers in the background.
pub async fn request_code(
    State(state): State<AppState>,
    Body(body): Body<CodeRequest>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let ident = body.identifier.trim();
    if ident.contains('@') {
        if let Some(pending) =
            auth::request_email_login_code(&state.pool, &state.auth, ident).await?
        {
            let sender = state.email_sender.clone();
            tokio::spawn(async move {
                let msg = email::login_code_email(&pending.email, &pending.code);
                if let Err(e) = sender.send(msg).await {
                    tracing::error!(error = %e, "could not deliver email sign-in code");
                }
            });
        }
    } else if let Some(pending) = auth::request_code(&state.pool, &state.auth, ident).await? {
        let sender = state.sender.clone();
        tokio::spawn(async move {
            if let Err(e) = sender.send(pending).await {
                tracing::error!(error = %e, "could not deliver sign-in code");
            }
        });
    }
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({ "status": "If this account belongs to a studio, a code is on its way." })),
    ))
}

/// `POST /auth/verify` — checks the 6-digit phone or email code, sets the session cookie.
pub async fn verify(
    State(state): State<AppState>,
    jar: CookieJar,
    Body(body): Body<VerifyRequest>,
) -> Result<(CookieJar, Json<Me>), ApiError> {
    let ident = body.identifier.trim();
    let signed_in = if ident.contains('@') {
        auth::verify_email_login_code(&state.pool, &state.auth, ident, &body.code).await?
    } else {
        auth::verify_code(&state.pool, &state.auth, ident, &body.code).await?
    };
    let cookie = session_cookie(&state, signed_in.token.clone());
    let me = describe(&state, &signed_in.session, signed_in.memberships).await?;
    Ok((jar.add(cookie), Json(me)))
}

/// `POST /auth/password/forgot` — always answers 202 uniformly to block enumeration.
pub async fn forgot_password(
    State(state): State<AppState>,
    Body(body): Body<ForgotPasswordRequest>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    if let Some(pending) =
        auth::request_password_reset(&state.pool, &state.auth, &body.identifier).await?
    {
        let sender = state.email_sender.clone();
        let origin = state.public_origin();
        tokio::spawn(async move {
            let msg =
                email::password_reset_email(&pending.email, &origin, &pending.token, &pending.code);
            if let Err(e) = sender.send(msg).await {
                tracing::error!(error = %e, "could not send password reset email");
            }
        });
    }
    Ok((
        StatusCode::ACCEPTED,
        Json(
            json!({ "status": "If an active studio account has an email on file, a reset link is on its way." }),
        ),
    ))
}

/// `POST /auth/password/reset` — completes reset via email link token OR email + 6-digit code.
pub async fn reset_password(
    State(state): State<AppState>,
    jar: CookieJar,
    Body(body): Body<ResetPasswordRequest>,
) -> Result<(CookieJar, Json<Me>), ApiError> {
    let signed_in = if let Some(tok) = body
        .token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        auth::reset_password_with_token(&state.pool, &state.auth, tok, &body.password).await?
    } else if let (Some(em), Some(code)) = (
        body.email
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
        body.code
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
    ) {
        auth::reset_password_with_code(&state.pool, &state.auth, em, code, &body.password).await?
    } else {
        return Err(ApiError::Invalid(
            "Provide either a reset token or your email and 6-digit code.".into(),
        ));
    };
    let cookie = session_cookie(&state, signed_in.token.clone());
    let me = describe_with_account(
        &state,
        &signed_in.session,
        signed_in.memberships,
        signed_in.account,
    )
    .await?;
    Ok((jar.add(cookie), Json(me)))
}

/// `POST /auth/password/change` — change or initially set password for the signed-in user.
pub async fn change_password(
    State(state): State<AppState>,
    who: SignedIn,
    Body(body): Body<ChangePasswordRequest>,
) -> Result<StatusCode, ApiError> {
    auth::change_password(
        &state.pool,
        &who.session,
        body.current_password.as_deref(),
        &body.new_password,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /auth/email/send-verification` — update/resend verification email for signed-in user.
pub async fn send_email_verification(
    State(state): State<AppState>,
    who: SignedIn,
    Body(body): Body<SendVerificationRequest>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let pending = auth::request_email_verification(
        &state.pool,
        &state.auth,
        &who.session.phone,
        body.email.as_deref(),
    )
    .await?;
    let email_addr = pending.as_ref().map(|p| p.email.clone());
    if let Some(pending) = pending {
        let sender = state.email_sender.clone();
        let origin = state.public_origin();
        tokio::spawn(async move {
            let msg =
                email::verification_email(&pending.email, &origin, &pending.token, &pending.code);
            if let Err(e) = sender.send(msg).await {
                tracing::error!(error = %e, "could not send verification email");
            }
        });
    }
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({ "sent": true, "email": email_addr })),
    ))
}

/// `POST /auth/email/verify` — verifies an email using token or email + 6-digit code.
pub async fn verify_email(
    State(state): State<AppState>,
    Body(body): Body<VerifyEmailRequest>,
) -> Result<Json<AccountSnapshot>, ApiError> {
    let snapshot = if let Some(tok) = body
        .token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        auth::verify_email_token(&state.pool, &state.auth, tok).await?
    } else if let (Some(em), Some(code)) = (
        body.email
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
        body.code
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
    ) {
        auth::verify_email_code(&state.pool, &state.auth, em, code).await?
    } else {
        return Err(ApiError::Invalid(
            "Provide a verification token or your email and 6-digit code.".into(),
        ));
    };
    Ok(Json(snapshot))
}

#[derive(Deserialize)]
pub struct GoogleStartRequest {
    #[serde(default)]
    pub redirect_uri: Option<String>,
    #[serde(default)]
    pub next: Option<String>,
}

#[derive(Deserialize)]
pub struct GoogleExchangeRequest {
    pub code: String,
    pub state: String,
    pub redirect_uri: String,
}

#[derive(Deserialize)]
pub struct GoogleTicketQuery {
    pub token: String,
}

/// `GET /auth/google/status` — reports whether Google sign-in is enabled.
pub async fn google_status(State(state): State<AppState>) -> Json<Value> {
    Json(json!({ "enabled": state.google_oauth.is_some() }))
}

/// `POST /auth/google/start` — builds a PKCE Google OAuth authorization URL.
pub async fn google_start(
    State(state): State<AppState>,
    Body(body): Body<GoogleStartRequest>,
) -> Result<Json<Value>, ApiError> {
    let Some(ref google) = state.google_oauth else {
        return Err(ApiError::NotFound);
    };
    let candidate = match body.redirect_uri.as_deref() {
        Some(uri) if !uri.trim().is_empty() => uri.trim().to_string(),
        _ => {
            let origin =
                state.security.allowed_origins.first().ok_or_else(|| {
                    ApiError::Invalid("ALLOWED_ORIGINS is not configured.".into())
                })?;
            format!("{origin}/auth/google/callback")
        }
    };
    let redirect_uri =
        ncrm_core::validate::oauth_redirect_uri(&candidate, &state.security.allowed_origins)?;
    let next_path = body.next.as_deref().unwrap_or("/");
    let started =
        auth::start_google_oauth(&state.pool, &state.auth, google, &redirect_uri, next_path)
            .await?;
    Ok(Json(json!({
        "auth_url": started.auth_url,
        "state": started.state,
    })))
}

/// `POST /auth/google/exchange` — verifies state + PKCE code with Google and either sets an
/// authenticated session cookie or issues a single-use prefilled studio signup token.
pub async fn google_exchange(
    State(state): State<AppState>,
    jar: CookieJar,
    Body(body): Body<GoogleExchangeRequest>,
) -> Result<(CookieJar, Json<Value>), ApiError> {
    let Some(ref google) = state.google_oauth else {
        return Err(ApiError::NotFound);
    };
    let redirect_uri = ncrm_core::validate::oauth_redirect_uri(
        &body.redirect_uri,
        &state.security.allowed_origins,
    )?;
    let (code_verifier, next_path) =
        auth::consume_google_oauth_state(&state.pool, &state.auth, &body.state, &redirect_uri)
            .await?;
    let identity = google
        .exchange_code(&body.code, &redirect_uri, &code_verifier)
        .await?;
    let outcome = auth::complete_google_login(
        &state.pool,
        &state.auth,
        identity,
        next_path,
        state.allow_self_serve_signup,
    )
    .await?;

    match outcome {
        auth::GoogleLoginOutcome::SignedIn {
            signed_in,
            next_path,
        } => {
            let cookie = session_cookie(&state, signed_in.token.clone());
            let me = describe_with_account(
                &state,
                &signed_in.session,
                signed_in.memberships,
                signed_in.account,
            )
            .await?;
            Ok((
                jar.add(cookie),
                Json(json!({
                    "status": "signed_in",
                    "next_path": next_path,
                    "me": me,
                })),
            ))
        }
        auth::GoogleLoginOutcome::NeedsSignup {
            signup_token,
            email,
            name,
        } => Ok((
            jar,
            Json(json!({
                "status": "needs_signup",
                "signup_token": signup_token,
                "email": email,
                "name": name,
            })),
        )),
    }
}

/// `GET /auth/google/ticket?token=...` — fetches verified Google profile fields for `/sign-up`.
pub async fn google_ticket(
    State(state): State<AppState>,
    Params(query): Params<GoogleTicketQuery>,
) -> Result<Json<Value>, ApiError> {
    let ticket = auth::inspect_google_signup_token(&state.pool, &state.auth, &query.token).await?;
    Ok(Json(json!({
        "email": ticket.email,
        "name": ticket.name,
    })))
}

/// `GET /auth/me`
pub async fn me(State(state): State<AppState>, who: SignedIn) -> Result<Json<Me>, ApiError> {
    let memberships = auth::memberships(&state.pool, &who.session.phone).await?;
    Ok(Json(describe(&state, &who.session, memberships).await?))
}

/// `POST /auth/studio` — pick or switch studio.
pub async fn select_studio(
    State(state): State<AppState>,
    who: SignedIn,
    Body(body): Body<StudioRequest>,
) -> Result<Json<Me>, ApiError> {
    let session = auth::select_studio(&state.pool, &who.session, body.org_id).await?;
    let memberships = auth::memberships(&state.pool, &session.phone).await?;
    Ok(Json(describe(&state, &session, memberships).await?))
}

/// `POST /auth/sign-out` — ends the session if there is one, and always
/// clears the cookie.
pub async fn sign_out(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<(StatusCode, CookieJar), ApiError> {
    let jar = CookieJar::from_headers(&headers);
    let name = state.session_cookie_name();
    if let Some(cookie) = jar.get(name) {
        auth::sign_out(&state.pool, cookie.value()).await?;
    }
    let jar = jar.remove(
        Cookie::build(name)
            .path("/")
            .secure(state.cookie_secure)
            .http_only(true),
    );
    Ok((StatusCode::NO_CONTENT, jar))
}

async fn describe(
    state: &AppState,
    session: &Session,
    memberships: Vec<Membership>,
) -> Result<Me, ApiError> {
    let account = auth::account_for_phone(&state.pool, &session.phone)
        .await
        .map_err(ApiError::from)?;
    describe_with_account(state, session, memberships, account).await
}

async fn describe_with_account(
    state: &AppState,
    session: &Session,
    memberships: Vec<Membership>,
    account: AccountSnapshot,
) -> Result<Me, ApiError> {
    let studio = match auth::staff_context(&state.pool, session).await? {
        Some(ctx) => {
            let mut tx = ncrm_core::db::TenantTx::begin(&state.pool, ctx.org_id).await?;
            let snap = ncrm_core::billing::current_subscription(&mut tx).await?;
            let whatsapp_connected: bool = sqlx::query_scalar(
                "SELECT wa_phone_number_id IS NOT NULL FROM organizations WHERE id = $1",
            )
            .bind(ctx.org_id)
            .fetch_one(tx.conn())
            .await
            .map_err(ncrm_core::Error::from)?;
            tx.commit().await?;
            Some(CurrentStudio {
                org_id: ctx.org_id,
                org_name: ctx.org_name,
                staff_id: ctx.staff_id,
                staff_name: ctx.staff_name,
                role: ctx.role,
                capabilities: ctx.role.capabilities(),
                plan_code: snap.plan_code,
                subscription_status: snap.status,
                subscription_active: snap.is_active,
                whatsapp_connected,
            })
        }
        None => None,
    };
    Ok(Me {
        phone: session.phone.clone(),
        email: account.email,
        email_verified: account.email_verified,
        has_password: account.has_password,
        google_linked: account.google_linked,
        studio,
        memberships,
    })
}

/// The session cookie: unreadable from JavaScript, only sent over HTTPS in
/// production (with the `__Host-` prefix), and not sent on cross-site POSTs.
/// Together with the origin check and JSON-only bodies this blocks CSRF.
pub(crate) fn session_cookie(state: &AppState, token: String) -> Cookie<'static> {
    Cookie::build((state.session_cookie_name(), token))
        .http_only(true)
        .secure(state.cookie_secure)
        .same_site(SameSite::Lax)
        .path("/")
        .max_age(time::Duration::seconds(state.auth.session_ttl_secs))
        .build()
}
