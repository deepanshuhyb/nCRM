//! Google OAuth 2.0 / OIDC sign-in with PKCE (`GOOGLE_CLIENT_ID` + `GOOGLE_CLIENT_SECRET`).
//!
//! Secrets are redacted in `Debug`, outbound HTTP requests disable redirects
//! with short timeouts, and unverified Google emails are rejected.

use std::fmt;
use std::time::Duration;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use ring::digest::{digest, SHA256};
use serde::Deserialize;

use crate::{Error, Result};

pub const DEFAULT_GOOGLE_AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
pub const DEFAULT_GOOGLE_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
pub const DEFAULT_GOOGLE_USERINFO_URL: &str = "https://openidconnect.googleapis.com/v1/userinfo";

#[derive(Clone)]
pub struct GoogleOAuthConfig {
    pub client_id: String,
    pub client_secret: String,
    pub auth_url: String,
    pub token_url: String,
    pub userinfo_url: String,
}

impl fmt::Debug for GoogleOAuthConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GoogleOAuthConfig")
            .field("client_id", &self.client_id)
            .field("client_secret", &"<hidden>")
            .field("auth_url", &self.auth_url)
            .field("token_url", &self.token_url)
            .field("userinfo_url", &self.userinfo_url)
            .finish()
    }
}

fn check_endpoint(raw: String, name: &str) -> std::result::Result<String, String> {
    let trimmed = raw.trim().trim_end_matches('/').to_string();
    let parsed =
        reqwest::Url::parse(&trimmed).map_err(|_| format!("{name} must be a valid URL"))?;
    let is_loopback =
        parsed.scheme() == "http" && matches!(parsed.host_str(), Some("127.0.0.1" | "localhost"));
    if parsed.scheme() != "https" && !is_loopback {
        return Err(format!("{name} must use https"));
    }
    Ok(trimmed)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoogleIdentity {
    pub sub: String,
    pub email: String,
    pub email_verified: bool,
    pub name: String,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
}

#[derive(Deserialize)]
struct UserInfoResponse {
    sub: String,
    email: String,
    #[serde(default)]
    email_verified: bool,
    #[serde(default)]
    name: Option<String>,
}

impl GoogleOAuthConfig {
    pub fn from_vars(
        get: impl Fn(&str) -> Option<String>,
    ) -> std::result::Result<Option<Self>, String> {
        let var = |name: &str| {
            get(name)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let Some(client_id) = var("GOOGLE_CLIENT_ID") else {
            return Ok(None);
        };
        let Some(client_secret) = var("GOOGLE_CLIENT_SECRET") else {
            return Err("GOOGLE_CLIENT_ID is set but GOOGLE_CLIENT_SECRET is not".into());
        };
        let auth_url = check_endpoint(
            var("GOOGLE_AUTH_URL").unwrap_or_else(|| DEFAULT_GOOGLE_AUTH_URL.into()),
            "GOOGLE_AUTH_URL",
        )?;
        let token_url = check_endpoint(
            var("GOOGLE_TOKEN_URL").unwrap_or_else(|| DEFAULT_GOOGLE_TOKEN_URL.into()),
            "GOOGLE_TOKEN_URL",
        )?;
        let userinfo_url = check_endpoint(
            var("GOOGLE_USERINFO_URL").unwrap_or_else(|| DEFAULT_GOOGLE_USERINFO_URL.into()),
            "GOOGLE_USERINFO_URL",
        )?;
        Ok(Some(Self {
            client_id,
            client_secret,
            auth_url,
            token_url,
            userinfo_url,
        }))
    }

    pub fn pkce_challenge(verifier: &str) -> String {
        let sum = digest(&SHA256, verifier.as_bytes());
        URL_SAFE_NO_PAD.encode(sum.as_ref())
    }

    pub fn auth_url(
        &self,
        redirect_uri: &str,
        state: &str,
        code_challenge: &str,
    ) -> Result<String> {
        let mut url = reqwest::Url::parse(&self.auth_url)
            .map_err(|_| Error::Invalid("Could not build Google OAuth URL.".into()))?;
        url.query_pairs_mut()
            .append_pair("client_id", &self.client_id)
            .append_pair("redirect_uri", redirect_uri)
            .append_pair("response_type", "code")
            .append_pair("scope", "openid email profile")
            .append_pair("state", state)
            .append_pair("code_challenge", code_challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("prompt", "select_account");
        Ok(url.into())
    }

    pub async fn exchange_code(
        &self,
        code: &str,
        redirect_uri: &str,
        code_verifier: &str,
    ) -> Result<GoogleIdentity> {
        let trimmed = code.trim();
        if trimmed.is_empty() || trimmed.len() > 2048 || trimmed.chars().any(|c| c.is_control()) {
            return Err(Error::InvalidCode);
        }

        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| Error::Unavailable("Could not contact Google.".into()))?;

        let token_res = http
            .post(&self.token_url)
            .form(&[
                ("grant_type", "authorization_code"),
                ("code", trimmed),
                ("client_id", self.client_id.as_str()),
                ("client_secret", self.client_secret.as_str()),
                ("redirect_uri", redirect_uri),
                ("code_verifier", code_verifier),
            ])
            .send()
            .await
            .map_err(|_| Error::Unavailable("Could not reach Google sign-in.".into()))?;

        if !token_res.status().is_success() {
            return Err(Error::InvalidCode);
        }
        let token_body: TokenResponse = token_res.json().await.map_err(|_| Error::InvalidCode)?;
        if token_body.access_token.trim().is_empty() {
            return Err(Error::InvalidCode);
        }

        let info_res = http
            .get(&self.userinfo_url)
            .bearer_auth(&token_body.access_token)
            .send()
            .await
            .map_err(|_| Error::Unavailable("Could not reach Google profile service.".into()))?;

        if !info_res.status().is_success() {
            return Err(Error::InvalidCode);
        }
        let info: UserInfoResponse = info_res.json().await.map_err(|_| Error::InvalidCode)?;
        let sub = info.sub.trim().to_string();
        if sub.is_empty() || sub.len() > 255 || !info.email_verified {
            return Err(Error::Invalid(
                "Google did not return a verified email address.".into(),
            ));
        }
        let email = crate::auth::normalize_email(&info.email)?;
        let display_name = info
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(80).collect::<String>())
            .unwrap_or_default();

        Ok(GoogleIdentity {
            sub,
            email,
            email_verified: true,
            name: display_name,
        })
    }
}
