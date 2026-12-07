//! `/onboarding/*`: Self-serve studio signup and Meta Embedded Signup (test-mode safe).

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use axum_extra::extract::cookie::CookieJar;
use ncrm_core::access::Capability;
use ncrm_core::auth;
use ncrm_core::email;
use ncrm_core::orgs::{self, ConnectWhatsApp, ProvisionStudio, WhatsAppConnectOutcome};
use ncrm_core::whatsapp::MetaOAuthConfig;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::error::ApiError;
use crate::extract::{Body, Params, Staff};
use crate::sign_in;
use crate::AppState;

#[derive(Deserialize)]
pub struct SignupRequest {
    pub studio_name: String,
    pub slug: String,
    pub owner_name: String,
    pub owner_phone: String,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub google_signup_token: Option<String>,
    #[serde(default)]
    pub timezone: Option<String>,
}

/// `GET /onboarding/signup` — read-only flag showing whether self-serve studio creation is open.
pub async fn signup_status(State(state): State<AppState>) -> Json<Value> {
    Json(json!({ "enabled": state.allow_self_serve_signup }))
}

/// `POST /onboarding/signup` — public IP-rate-limited self-serve studio creation.
/// When password is supplied, creates/links the platform account, signs in cleanly,
/// and sends an email verification link/code; otherwise keeps OTP dispatch.
pub async fn signup(
    State(state): State<AppState>,
    jar: CookieJar,
    Body(body): Body<SignupRequest>,
) -> Result<(StatusCode, CookieJar, Json<Value>), ApiError> {
    if !state.allow_self_serve_signup {
        return Err(ApiError::NotAllowed);
    }

    let google_token_opt = body
        .google_signup_token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let mut email_opt = body
        .email
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let password_opt = body.password.filter(|s| !s.trim().is_empty());

    // Validate token / password / account conflicts before committing the organization.
    if let Some(ref gtok) = google_token_opt {
        let ticket = auth::precheck_google_signup(
            &state.pool,
            &state.auth,
            gtok,
            &body.owner_phone,
            password_opt.as_deref(),
        )
        .await?;
        email_opt = Some(ticket.email);
    } else if email_opt.is_some() || password_opt.is_some() {
        auth::precheck_signup_account(
            &state.pool,
            &body.owner_phone,
            email_opt.as_deref(),
            password_opt.as_deref(),
        )
        .await?;
    }

    let (org, owner) = orgs::provision(
        &state.pool,
        ProvisionStudio {
            name: body.studio_name,
            slug: body.slug,
            owner_phone: body.owner_phone,
            owner_name: body.owner_name,
            timezone: body.timezone,
        },
    )
    .await?;

    if let Some(ref em) = email_opt {
        let mut tx = ncrm_core::db::TenantTx::begin(&state.pool, org.id).await?;
        let _ = ncrm_core::staff::set_email(&mut tx, owner.id, Some(em)).await?;
        tx.commit().await?;
    }

    if let Some(ref gtok) = google_token_opt {
        let signed_in = auth::complete_google_signup_account(
            &state.pool,
            &state.auth,
            &owner.phone,
            gtok,
            password_opt.as_deref(),
        )
        .await?;
        let jar = jar.add(sign_in::session_cookie(&state, signed_in.token));
        return Ok((
            StatusCode::CREATED,
            jar,
            Json(json!({
                "studio": org,
                "owner_id": owner.id,
                "signed_in": true,
                "email_verified": true,
                "next_step": "dashboard"
            })),
        ));
    }

    if email_opt.is_some() || password_opt.is_some() {
        let acc = auth::upsert_account_on_signup(
            &state.pool,
            &owner.phone,
            email_opt.as_deref(),
            password_opt.as_deref(),
        )
        .await?;

        if acc.email.is_some() && !acc.email_verified {
            if let Ok(Some(pending)) =
                auth::request_email_verification(&state.pool, &state.auth, &owner.phone, None).await
            {
                let sender = state.email_sender.clone();
                let origin = state.public_origin();
                tokio::spawn(async move {
                    let msg = email::verification_email(
                        &pending.email,
                        &origin,
                        &pending.token,
                        &pending.code,
                    );
                    if let Err(e) = sender.send(msg).await {
                        tracing::error!(error = %e, "could not send signup verification email");
                    }
                });
            }
        }

        if acc.has_password {
            let signed_in =
                auth::mint_session_for_phone(&state.pool, &state.auth, &owner.phone).await?;
            let jar = jar.add(sign_in::session_cookie(&state, signed_in.token));
            return Ok((
                StatusCode::CREATED,
                jar,
                Json(json!({
                    "studio": org,
                    "owner_id": owner.id,
                    "signed_in": true,
                    "email_verified": acc.email_verified,
                    "next_step": if acc.email_verified { "dashboard" } else { "verify_email" }
                })),
            ));
        }
    }

    if let Ok(Some(pending)) = auth::request_code(&state.pool, &state.auth, &owner.phone).await {
        let sender = state.sender.clone();
        tokio::spawn(async move {
            if let Err(e) = sender.send(pending).await {
                tracing::error!(error = %e, "could not send signup sign-in code");
            }
        });
    }

    Ok((
        StatusCode::CREATED,
        jar,
        Json(json!({
            "studio": org,
            "owner_id": owner.id,
            "signed_in": false,
            "next_step": "verify_otp"
        })),
    ))
}

#[derive(Deserialize)]
pub struct EmbeddedAuthUrlQuery {
    #[serde(default)]
    pub redirect_uri: Option<String>,
}

/// `GET /onboarding/whatsapp/auth-url` — Owner-only Meta Embedded Signup OAuth URL builder.
pub async fn whatsapp_auth_url(
    State(state): State<AppState>,
    who: Staff,
    Params(q): Params<EmbeddedAuthUrlQuery>,
) -> Result<Json<Value>, ApiError> {
    who.require(Capability::ManageBilling)?;
    let Some(ref oauth) = state.meta_oauth else {
        return Ok(Json(json!({
            "configured": false,
            "auth_url": Value::Null,
        })));
    };
    let candidate = match q.redirect_uri.as_deref() {
        Some(uri) if !uri.trim().is_empty() => uri.to_string(),
        _ => {
            let origin =
                state.security.allowed_origins.first().ok_or_else(|| {
                    ApiError::Invalid("ALLOWED_ORIGINS is not configured.".into())
                })?;
            format!("{origin}/studio")
        }
    };
    let redirect_uri =
        MetaOAuthConfig::validate_redirect_uri(&candidate, &state.security.allowed_origins)
            .map_err(|why| ApiError::Invalid(why.into()))?;
    let csrf_state = MetaOAuthConfig::random_state();
    let auth_url = oauth
        .auth_url(&redirect_uri, &csrf_state)
        .map_err(|_| ApiError::Invalid("Could not build Meta OAuth URL.".into()))?;
    Ok(Json(json!({
        "configured": true,
        "auth_url": auth_url,
        "state": csrf_state,
    })))
}

#[derive(Deserialize)]
pub struct EmbeddedWhatsAppRequest {
    pub phone_number_id: String,
    pub display_phone: String,
    #[serde(default)]
    pub waba_id: Option<String>,
    #[serde(default)]
    pub waba_token: Option<String>,
    #[serde(default)]
    pub oauth_code: Option<String>,
    #[serde(default)]
    pub redirect_uri: Option<String>,
    #[serde(default)]
    pub meta_page_id: Option<String>,
    #[serde(default)]
    pub ig_account_id: Option<String>,
}

/// `POST /onboarding/whatsapp` — Owner-only Meta Embedded Signup completion.
pub async fn connect_whatsapp(
    State(state): State<AppState>,
    who: Staff,
    Body(body): Body<EmbeddedWhatsAppRequest>,
) -> Result<Json<WhatsAppConnectOutcome>, ApiError> {
    who.require(Capability::ManageBilling)?;
    let key = state.auth.encryption_key();
    let direct_token = body
        .waba_token
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty());
    let token = match direct_token {
        Some(t) => Some(t),
        None => match body
            .oauth_code
            .as_deref()
            .map(str::trim)
            .filter(|c| !c.is_empty())
        {
            Some(code) => {
                let Some(ref oauth) = state.meta_oauth else {
                    return Err(ApiError::Invalid(
                        "Meta Embedded Signup OAuth is not configured on this server.".into(),
                    ));
                };
                let checked_redirect = match body
                    .redirect_uri
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                {
                    Some(uri) => Some(
                        MetaOAuthConfig::validate_redirect_uri(
                            uri,
                            &state.security.allowed_origins,
                        )
                        .map_err(|why| ApiError::Invalid(why.into()))?,
                    ),
                    None => None,
                };
                let exchanged = oauth
                    .exchange_code(code, checked_redirect.as_deref())
                    .await
                    .map_err(|_| {
                        ApiError::Invalid(
                            "Could not verify the Meta authorization code. Try connecting again."
                                .into(),
                        )
                    })?;
                Some(exchanged)
            }
            None => None,
        },
    };
    let out = orgs::connect_whatsapp(
        &state.pool,
        &key,
        who.actor(),
        who.0.org_id,
        ConnectWhatsApp {
            phone_number_id: body.phone_number_id,
            display_phone: body.display_phone,
            waba_id: body.waba_id,
            waba_token: token,
            meta_page_id: body.meta_page_id,
            ig_account_id: body.ig_account_id,
        },
    )
    .await?;
    Ok(Json(out))
}
