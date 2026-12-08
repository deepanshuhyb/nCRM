//! Sending WhatsApp messages through Meta's Cloud API.
//!
//! Two kinds of message go through here:
//! - a sign-in code, using an *authentication template* (Meta only allows
//!   one-time codes through templates of that category, and they must
//!   have a "copy code" button), sent from the platform's own number;
//! - a studio's messages (replies, the bot, reminders), sent from that
//!   studio's number. One access token serves every number in the
//!   WhatsApp Business account, so the caller says which number to send
//!   from.
//!
//! Rules this module keeps:
//! - The code is sent and forgotten. It is never logged, and an error from
//!   Meta is reduced to its status and error number before it leaves this
//!   module, so a response that echoed the request could not leak it.
//! - Every call has a timeout. Sign-in must not hang on Meta.
//!
//! Configuration is `WhatsAppConfig`, filled from the environment by the
//! API (`WHATSAPP_*`, see `.env.example`).

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;

/// Meta's Graph API. The version is part of the path; change it with
/// `WHATSAPP_API_BASE` when Meta retires this one.
pub const DEFAULT_API_BASE: &str = "https://graph.facebook.com/v21.0";

/// OAuth settings for Meta Embedded Signup (`META_APP_ID` + `WHATSAPP_APP_SECRET`).
#[derive(Clone)]
pub struct MetaOAuthConfig {
    pub app_id: String,
    pub app_secret: String,
    pub api_base: String,
}

impl fmt::Debug for MetaOAuthConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MetaOAuthConfig")
            .field("app_id", &self.app_id)
            .field("app_secret", &"<hidden>")
            .field("api_base", &self.api_base)
            .finish()
    }
}

impl MetaOAuthConfig {
    pub fn from_vars(get: impl Fn(&str) -> Option<String>) -> Result<Option<Self>, String> {
        let var = |name: &str| {
            get(name)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let Some(app_id) = var("META_APP_ID") else {
            return Ok(None);
        };
        let Some(app_secret) = var("WHATSAPP_APP_SECRET").or_else(|| var("META_APP_SECRET")) else {
            return Err("META_APP_ID is set but WHATSAPP_APP_SECRET is not".into());
        };
        let api_base = var("WHATSAPP_API_BASE").unwrap_or_else(|| DEFAULT_API_BASE.to_string());
        if !(api_base.starts_with("https://") || api_base.starts_with("http://127.0.0.1")) {
            return Err("WHATSAPP_API_BASE must be an https address".into());
        }
        Ok(Some(Self {
            app_id,
            app_secret,
            api_base: api_base.trim_end_matches('/').to_string(),
        }))
    }

    pub fn auth_url(&self, redirect_uri: &str, csrf_state: &str) -> Result<String, SendError> {
        let mut url =
            reqwest::Url::parse("https://www.facebook.com/v21.0/dialog/oauth").map_err(|_| {
                SendError::Refused {
                    status: 400,
                    code: None,
                }
            })?;
        url.query_pairs_mut()
            .append_pair("client_id", &self.app_id)
            .append_pair("redirect_uri", redirect_uri)
            .append_pair("state", csrf_state)
            .append_pair(
                "scope",
                "whatsapp_business_management,whatsapp_business_messaging,leads_retrieval",
            )
            .append_pair("response_type", "code");
        Ok(url.into())
    }

    pub fn validate_redirect_uri(
        redirect_uri: &str,
        allowed_origins: &[String],
    ) -> Result<String, &'static str> {
        crate::validate::oauth_redirect_uri(redirect_uri, allowed_origins)
            .map_err(|_| "Redirect URI must belong to this dashboard origin.")
    }

    pub fn random_state() -> String {
        use rand::RngExt;
        let bytes: [u8; 16] = rand::rng().random();
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    pub async fn exchange_code(
        &self,
        code: &str,
        redirect_uri: Option<&str>,
    ) -> Result<String, SendError> {
        let trimmed = code.trim();
        if trimmed.is_empty()
            || trimmed.len() > 1024
            || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(SendError::Refused {
                status: 400,
                code: None,
            });
        }
        let endpoint = format!("{}/oauth/access_token", self.api_base);
        let mut url = reqwest::Url::parse(&endpoint).map_err(|_| SendError::Refused {
            status: 400,
            code: None,
        })?;
        {
            let mut pairs = url.query_pairs_mut();
            pairs
                .append_pair("client_id", &self.app_id)
                .append_pair("client_secret", &self.app_secret)
                .append_pair("code", trimmed);
            if let Some(redir) = redirect_uri.filter(|s| !s.trim().is_empty()) {
                pairs.append_pair("redirect_uri", redir.trim());
            }
        }
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .connect_timeout(Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| SendError::Unreachable)?;
        let resp = http
            .get(url)
            .send()
            .await
            .map_err(|_| SendError::Unreachable)?;
        let status = resp.status();
        let body = resp.json::<serde_json::Value>().await.ok();
        if !status.is_success() {
            let code = body.and_then(|v| v.get("error")?.get("code")?.as_i64());
            return Err(SendError::Refused {
                status: status.as_u16(),
                code,
            });
        }
        let token = body
            .as_ref()
            .and_then(|v| v.get("access_token")?.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or(SendError::Refused {
                status: 502,
                code: None,
            })?;
        Ok(token.to_string())
    }
}

/// Extracted Lead Ads fields from Meta Graph API `GET /{leadgen_id}`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MetaLeadFields {
    pub full_name: Option<String>,
    pub phone_number: Option<String>,
    pub campaign_name: Option<String>,
}

#[derive(Clone)]
pub struct WhatsAppConfig {
    /// Where the API lives. Overridden in tests to point at a stand-in.
    pub api_base: String,
    /// A System User access token with `whatsapp_business_messaging`.
    pub token: String,
    /// The id of the sending number (not the number itself).
    pub phone_number_id: String,
    /// Name of the approved authentication template for sign-in codes.
    pub otp_template: String,
    /// That template's language code, exactly as approved (`en`, `en_US`).
    pub template_lang: String,
}

// Written by hand so the token can never end up in a log line.
impl fmt::Debug for WhatsAppConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WhatsAppConfig")
            .field("api_base", &self.api_base)
            .field("token", &"<hidden>")
            .field("phone_number_id", &self.phone_number_id)
            .field("otp_template", &self.otp_template)
            .field("template_lang", &self.template_lang)
            .finish()
    }
}

impl WhatsAppConfig {
    /// Read the settings through `get` (the environment, in production).
    /// `Ok(None)` when WhatsApp isn't configured at all; an error naming
    /// what's missing when it is half configured.
    pub fn from_vars(get: impl Fn(&str) -> Option<String>) -> Result<Option<Self>, String> {
        let var = |name: &str| {
            get(name)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let token = var("WHATSAPP_TOKEN");
        let phone_number_id = var("WHATSAPP_PHONE_NUMBER_ID");
        let (token, phone_number_id) = match (token, phone_number_id) {
            (None, None) => return Ok(None),
            (Some(t), Some(p)) => (t, p),
            (None, Some(_)) => {
                return Err("WHATSAPP_PHONE_NUMBER_ID is set but WHATSAPP_TOKEN is not".into())
            }
            (Some(_), None) => {
                return Err("WHATSAPP_TOKEN is set but WHATSAPP_PHONE_NUMBER_ID is not".into())
            }
        };
        if !phone_number_id.chars().all(|c| c.is_ascii_digit()) {
            return Err(
                "WHATSAPP_PHONE_NUMBER_ID should be the number's id from Meta (digits only), not the phone number".into(),
            );
        }
        let api_base = var("WHATSAPP_API_BASE").unwrap_or_else(|| DEFAULT_API_BASE.to_string());
        if !(api_base.starts_with("https://") || api_base.starts_with("http://127.0.0.1")) {
            return Err("WHATSAPP_API_BASE must be an https address".into());
        }
        Ok(Some(WhatsAppConfig {
            api_base: api_base.trim_end_matches('/').to_string(),
            token,
            phone_number_id,
            otp_template: var("WHATSAPP_OTP_TEMPLATE")
                .unwrap_or_else(|| "ncrm_sign_in_code".into()),
            template_lang: var("WHATSAPP_TEMPLATE_LANG").unwrap_or_else(|| "en".into()),
        }))
    }
}

/// Why a send failed. Deliberately small: nothing from the request, and
/// from the response only the status and Meta's error number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SendError {
    /// Couldn't reach Meta, or it didn't answer in time.
    Unreachable,
    /// Meta refused. `code` is its error number when it gave one
    /// (190: token expired, 131026: number not on WhatsApp, 132001:
    /// template missing or not approved in that language).
    Refused { status: u16, code: Option<i64> },
}

impl fmt::Display for SendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SendError::Unreachable => write!(f, "WhatsApp could not be reached"),
            SendError::Refused {
                status,
                code: Some(code),
            } => write!(
                f,
                "WhatsApp refused the message (HTTP {status}, error {code})"
            ),
            SendError::Refused { status, code: None } => {
                write!(f, "WhatsApp refused the message (HTTP {status})")
            }
        }
    }
}

impl std::error::Error for SendError {}

/// A client for one sending number. Cheap to clone.
#[derive(Clone, Debug)]
pub struct WhatsApp {
    http: reqwest::Client,
    config: Arc<WhatsAppConfig>,
}

impl WhatsApp {
    pub fn new(config: WhatsAppConfig) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .connect_timeout(Duration::from_secs(5))
            // Never follow a redirect with the token attached.
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("a plain HTTP client can always be built");
        WhatsApp {
            http,
            config: Arc::new(config),
        }
    }

    /// Reuse this client's connection pool & API base with a studio-specific token.
    pub fn with_token(&self, token: impl Into<String>) -> Self {
        let mut cfg = (*self.config).clone();
        cfg.token = token.into();
        WhatsApp {
            http: self.http.clone(),
            config: Arc::new(cfg),
        }
    }

    pub fn http(&self) -> &reqwest::Client {
        &self.http
    }

    pub fn api_base(&self) -> &str {
        &self.config.api_base
    }

    pub fn token(&self) -> &str {
        &self.config.token
    }

    /// Fetch Lead Ads form submission fields from Meta Graph API (`GET /{leadgen_id}`).
    pub async fn fetch_lead(&self, leadgen_id: &str) -> Result<MetaLeadFields, SendError> {
        let clean = leadgen_id.trim();
        if clean.is_empty()
            || clean.len() > 120
            || !clean
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Err(SendError::Refused {
                status: 400,
                code: None,
            });
        }
        let endpoint = format!("{}/{}", self.config.api_base, clean);
        let mut url = reqwest::Url::parse(&endpoint).map_err(|_| SendError::Refused {
            status: 400,
            code: None,
        })?;
        url.query_pairs_mut()
            .append_pair("fields", "field_data,campaign_name");
        let resp = self
            .http
            .get(url)
            .bearer_auth(&self.config.token)
            .send()
            .await
            .map_err(|_| SendError::Unreachable)?;
        let status = resp.status();
        let body = resp.json::<serde_json::Value>().await.ok();
        if !status.is_success() {
            let code = body.and_then(|v| v.get("error")?.get("code")?.as_i64());
            return Err(SendError::Refused {
                status: status.as_u16(),
                code,
            });
        }
        let Some(json) = body else {
            return Err(SendError::Unreachable);
        };
        let mut out = MetaLeadFields {
            campaign_name: json
                .get("campaign_name")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            ..MetaLeadFields::default()
        };
        let mut first_name = None::<String>;
        let mut last_name = None::<String>;
        for entry in json
            .get("field_data")
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
        {
            let key = entry
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            let val = entry
                .get("values")
                .and_then(|v| v.as_array())
                .and_then(|arr| arr.first())
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            let Some(v) = val else {
                continue;
            };
            match key.as_str() {
                "full_name" | "name" => out.full_name = Some(v),
                "first_name" => first_name = Some(v),
                "last_name" => last_name = Some(v),
                "phone_number" | "phone" | "mobile" | "whatsapp" => out.phone_number = Some(v),
                "campaign_name" | "style" | "interested_style" if out.campaign_name.is_none() => {
                    out.campaign_name = Some(v);
                }
                _ => {}
            }
        }
        if out.full_name.is_none() {
            out.full_name = match (first_name, last_name) {
                (Some(f), Some(l)) => Some(format!("{f} {l}")),
                (Some(f), None) => Some(f),
                (None, Some(l)) => Some(l),
                (None, None) => None,
            };
        }
        Ok(out)
    }

    /// Send a sign-in code to `phone` (international format, `+91…`).
    pub async fn send_sign_in_code(&self, phone: &str, code: &str) -> Result<(), SendError> {
        let body = json!({
            "messaging_product": "whatsapp",
            "to": phone.trim_start_matches('+'),
            "type": "template",
            "template": {
                "name": self.config.otp_template,
                "language": { "code": self.config.template_lang },
                // Authentication templates take the code twice: once in
                // the text, once for the "copy code" button.
                "components": [
                    { "type": "body", "parameters": [{ "type": "text", "text": code }] },
                    { "type": "button", "sub_type": "url", "index": "0",
                      "parameters": [{ "type": "text", "text": code }] }
                ]
            }
        });
        self.post(&self.config.phone_number_id, &body)
            .await
            .map(|_| ())
    }

    /// Send ordinary text from a studio's number. WhatsApp only delivers
    /// this within 24 hours of the person's last message to that number;
    /// outside that window it must be a template (`send_template`).
    /// Returns WhatsApp's id for the message, which delivery reports quote.
    pub async fn send_text(
        &self,
        from_number_id: &str,
        phone: &str,
        text: &str,
    ) -> Result<String, SendError> {
        let body = json!({
            "messaging_product": "whatsapp",
            "to": phone.trim_start_matches('+'),
            "type": "text",
            "text": { "body": text, "preview_url": false }
        });
        self.post(from_number_id, &body).await
    }

    /// Upload media bytes to Meta Graph API (`POST /{from_number_id}/media`),
    /// returning Meta's `media_id` without exposing filenames containing CR/LF/quotes.
    pub async fn upload_media(
        &self,
        from_number_id: &str,
        mime_type: &str,
        filename: &str,
        bytes: &[u8],
    ) -> Result<String, SendError> {
        let clean_name: String = filename
            .chars()
            .filter(|c| !matches!(c, '"' | '\r' | '\n' | '\\' | '/'))
            .take(120)
            .collect();
        let clean_name = if clean_name.is_empty() {
            "attachment".to_string()
        } else {
            clean_name
        };
        let boundary = format!("----ncrmBoundary{}", uuid::Uuid::new_v4().simple());
        let mut payload = Vec::with_capacity(bytes.len() + 512);
        payload.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"messaging_product\"\r\n\r\nwhatsapp\r\n\
                 --{boundary}\r\nContent-Disposition: form-data; name=\"type\"\r\n\r\n{mime_type}\r\n\
                 --{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{clean_name}\"\r\nContent-Type: {mime_type}\r\n\r\n"
            )
            .as_bytes(),
        );
        payload.extend_from_slice(bytes);
        payload.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

        let url = format!("{}/{}/media", self.config.api_base, from_number_id);
        let response = self
            .http
            .post(url)
            .bearer_auth(&self.config.token)
            .header(
                reqwest::header::CONTENT_TYPE,
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(payload)
            .send()
            .await
            .map_err(|_| SendError::Unreachable)?;
        let status = response.status();
        let reply = response.json::<serde_json::Value>().await.ok();
        if status.is_success() {
            return reply
                .as_ref()
                .and_then(|v| v.get("id")?.as_str())
                .map(|s| s.to_string())
                .ok_or(SendError::Refused {
                    status: 502,
                    code: None,
                });
        }
        let code = reply.and_then(|v| v.get("error")?.get("code")?.as_i64());
        Err(SendError::Refused {
            status: status.as_u16(),
            code,
        })
    }

    /// Send an uploaded media message (`image`, `document`, `audio`, `video`).
    pub async fn send_media(
        &self,
        from_number_id: &str,
        phone: &str,
        kind: &str,
        media_id: &str,
        caption: Option<&str>,
        filename: Option<&str>,
    ) -> Result<String, SendError> {
        let mut inner = serde_json::Map::new();
        inner.insert("id".into(), json!(media_id));
        if let Some(cap) = caption.filter(|c| !c.trim().is_empty()) {
            if matches!(kind, "image" | "document" | "video") {
                inner.insert("caption".into(), json!(cap));
            }
        }
        if kind == "document" {
            if let Some(name) = filename {
                inner.insert("filename".into(), json!(name));
            }
        }
        let mut body = serde_json::Map::new();
        body.insert("messaging_product".into(), json!("whatsapp"));
        body.insert("to".into(), json!(phone.trim_start_matches('+')));
        body.insert("type".into(), json!(kind));
        body.insert(kind.into(), serde_json::Value::Object(inner));
        self.post(from_number_id, &serde_json::Value::Object(body))
            .await
    }

    /// Send an approved template with its `{{1}}, {{2}}…` filled in, in
    /// order. This is how a studio writes first (reminders, receipts).
    pub async fn send_template(
        &self,
        from_number_id: &str,
        phone: &str,
        template: &str,
        params: &[String],
    ) -> Result<String, SendError> {
        self.send_template_lang(
            from_number_id,
            phone,
            template,
            &self.config.template_lang,
            params,
        )
        .await
    }

    /// Send an approved template using an explicit language code.
    pub async fn send_template_lang(
        &self,
        from_number_id: &str,
        phone: &str,
        template: &str,
        language: &str,
        params: &[String],
    ) -> Result<String, SendError> {
        let mut spec = json!({
            "name": template,
            "language": { "code": language },
        });
        if !params.is_empty() {
            let filled: Vec<_> = params
                .iter()
                .map(|p| json!({ "type": "text", "text": p }))
                .collect();
            spec["components"] = json!([{ "type": "body", "parameters": filled }]);
        }
        let body = json!({
            "messaging_product": "whatsapp",
            "to": phone.trim_start_matches('+'),
            "type": "template",
            "template": spec
        });
        self.post(from_number_id, &body).await
    }

    /// Fetch media bytes from Meta Graph API (`GET /{media_id}` -> `GET url`),
    /// capping size at 16 MiB and refusing untrusted redirects or non-HTTPS URLs.
    pub async fn download_media(&self, media_id: &str) -> Result<MediaDownload, SendError> {
        if media_id.is_empty()
            || media_id.len() > 200
            || !media_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Err(SendError::Refused {
                status: 400,
                code: None,
            });
        }
        let meta_url = format!("{}/{}", self.config.api_base, media_id);
        let meta_resp = self
            .http
            .get(meta_url)
            .bearer_auth(&self.config.token)
            .send()
            .await
            .map_err(|_| SendError::Unreachable)?;
        if !meta_resp.status().is_success() {
            return Err(SendError::Refused {
                status: meta_resp.status().as_u16(),
                code: None,
            });
        }
        let meta: serde_json::Value = meta_resp.json().await.map_err(|_| SendError::Unreachable)?;
        let dl_url = meta
            .get("url")
            .and_then(|v| v.as_str())
            .filter(|u| {
                !u.contains('@')
                    && !u.contains(char::is_whitespace)
                    && !u.contains("169.254.")
                    && (u.starts_with("https://")
                        || (self.config.api_base.starts_with("http://127.0.0.1")
                            && u.starts_with(&format!("{}/", self.config.api_base))))
            })
            .ok_or(SendError::Refused {
                status: 502,
                code: None,
            })?;
        let resp = self
            .http
            .get(dl_url)
            .bearer_auth(&self.config.token)
            .send()
            .await
            .map_err(|_| SendError::Unreachable)?;
        if !resp.status().is_success() {
            return Err(SendError::Refused {
                status: resp.status().as_u16(),
                code: None,
            });
        }
        if resp
            .content_length()
            .is_some_and(|n| n > MAX_MEDIA_BYTES as u64)
        {
            return Err(SendError::Refused {
                status: 413,
                code: None,
            });
        }
        let header_mime = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.split(';').next().unwrap_or(s).trim().to_string());
        let meta_mime = meta
            .get("mime_type")
            .and_then(|v| v.as_str())
            .map(|s| s.split(';').next().unwrap_or(s).trim().to_string());
        let bytes = resp.bytes().await.map_err(|_| SendError::Unreachable)?;
        if bytes.len() > MAX_MEDIA_BYTES {
            return Err(SendError::Refused {
                status: 413,
                code: None,
            });
        }
        Ok(MediaDownload {
            bytes: bytes.to_vec(),
            mime_type: meta_mime
                .or(header_mime)
                .unwrap_or_else(|| "application/octet-stream".into()),
        })
    }

    /// One call to `/{number id}/messages`. On success, WhatsApp's id for
    /// the message (empty if it didn't give one). On failure only the
    /// status and Meta's error number: never the request or the reply.
    async fn post(
        &self,
        from_number_id: &str,
        body: &serde_json::Value,
    ) -> Result<String, SendError> {
        let url = format!("{}/{}/messages", self.config.api_base, from_number_id);
        let response = self
            .http
            .post(url)
            .bearer_auth(&self.config.token)
            .json(body)
            .send()
            .await
            .map_err(|_| SendError::Unreachable)?;
        let status = response.status();
        let reply = response.json::<serde_json::Value>().await.ok();
        if status.is_success() {
            return Ok(reply
                .as_ref()
                .and_then(|v| v.get("messages")?.get(0)?.get("id")?.as_str())
                .unwrap_or_default()
                .to_string());
        }
        // Keep the error number, drop everything else.
        let code = reply.and_then(|v| v.get("error")?.get("code")?.as_i64());
        Err(SendError::Refused {
            status: status.as_u16(),
            code,
        })
    }
}

// ---------------------------------------------------------------------------
// Incoming: the webhook
// ---------------------------------------------------------------------------

/// What the webhook needs to trust and answer Meta.
#[derive(Clone)]
pub struct WebhookConfig {
    /// A string we choose and give to Meta when subscribing; Meta sends
    /// it back once to prove the address is ours (`WHATSAPP_VERIFY_TOKEN`).
    pub verify_token: String,
    /// The Meta app's secret. Every delivery is signed with it
    /// (`WHATSAPP_APP_SECRET`).
    pub app_secret: String,
}

impl fmt::Debug for WebhookConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("WebhookConfig { verify_token: <hidden>, app_secret: <hidden> }")
    }
}

impl WebhookConfig {
    /// `Ok(None)` when neither is set (the webhook then answers 404);
    /// an error when only one is, or when they are too short to be real.
    pub fn from_vars(get: impl Fn(&str) -> Option<String>) -> Result<Option<Self>, String> {
        let var = |name: &str| {
            get(name)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        match (var("WHATSAPP_VERIFY_TOKEN"), var("WHATSAPP_APP_SECRET")) {
            (None, None) => Ok(None),
            (Some(verify_token), Some(app_secret)) => {
                if verify_token.len() < 16 {
                    return Err(
                        "WHATSAPP_VERIFY_TOKEN should be at least 16 characters (openssl rand -hex 24)".into(),
                    );
                }
                if app_secret.len() < 16 {
                    return Err("WHATSAPP_APP_SECRET doesn't look like a Meta app secret".into());
                }
                Ok(Some(WebhookConfig {
                    verify_token,
                    app_secret,
                }))
            }
            (Some(_), None) => {
                Err("WHATSAPP_VERIFY_TOKEN is set but WHATSAPP_APP_SECRET is not".into())
            }
            (None, Some(_)) => {
                Err("WHATSAPP_APP_SECRET is set but WHATSAPP_VERIFY_TOKEN is not".into())
            }
        }
    }

    /// Is this the token we gave Meta? Compared in constant time.
    pub fn token_matches(&self, given: &str) -> bool {
        let mut a = HmacSha256::new_from_slice(b"ncrm-verify").expect("any key length");
        a.update(self.verify_token.as_bytes());
        let mut b = HmacSha256::new_from_slice(b"ncrm-verify").expect("any key length");
        b.update(given.as_bytes());
        a.verify_slice(&b.finalize().into_bytes()).is_ok()
    }

    /// The signature Meta would put on `body`: `sha256=<hex>`. Used by
    /// the tests and by the local tool that plays Meta's part
    /// (`ncrm-dev-whatsapp`); the server itself only ever checks.
    pub fn sign(&self, body: &[u8]) -> String {
        let mut mac =
            HmacSha256::new_from_slice(self.app_secret.as_bytes()).expect("any key length");
        mac.update(body);
        let hex: String = mac
            .finalize()
            .into_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        format!("sha256={hex}")
    }

    /// Did Meta send this body? `header` is `X-Hub-Signature-256`
    /// (`sha256=<hex>`): an HMAC of the exact bytes received, keyed with
    /// the app secret. Anyone can find a webhook's address; only Meta can
    /// sign for it.
    pub fn signature_is_valid(&self, body: &[u8], header: &str) -> bool {
        let Some(hex) = header.trim().strip_prefix("sha256=") else {
            return false;
        };
        let Some(given) = decode_hex(hex) else {
            return false;
        };
        let mut mac =
            HmacSha256::new_from_slice(self.app_secret.as_bytes()).expect("any key length");
        mac.update(body);
        // verify_slice compares in constant time.
        mac.verify_slice(&given).is_ok()
    }
}

type HmacSha256 = hmac::Hmac<sha2::Sha256>;
use hmac::{KeyInit, Mac};

fn decode_hex(hex: &str) -> Option<Vec<u8>> {
    if hex.len() != 64 || !hex.is_ascii() {
        return None;
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
        .collect()
}

const MAX_MEDIA_BYTES: usize = 16 * 1024 * 1024;

/// Media attachment carried on an inbound WhatsApp webhook message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboundMedia {
    pub wa_media_id: String,
    pub mime_type: Option<String>,
    pub filename: Option<String>,
}

/// Binary media fetched from Meta Graph API.
#[derive(Debug, Clone)]
pub struct MediaDownload {
    pub bytes: Vec<u8>,
    pub mime_type: String,
}

/// One thing in a webhook delivery that we act on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WebhookEvent {
    /// Someone wrote to one of our numbers.
    Message {
        /// The id of the number they wrote to: which studio this is for.
        to_number_id: String,
        /// The sender, with the plus.
        from: String,
        wa_message_id: String,
        text: String,
        profile_name: Option<String>,
        media: Option<InboundMedia>,
    },
    /// News about a message we sent.
    Status {
        to_number_id: String,
        wa_message_id: String,
        /// `sent`, `delivered`, `read` or `failed`.
        status: String,
        error_code: Option<i64>,
    },
    /// Incoming WhatsApp Business Calling notification (`field: "calls"`).
    Call {
        to_number_id: String,
        call_id: String,
        from: String,
        /// e.g. `connect`, `terminate`, `miss`.
        event: String,
        profile_name: Option<String>,
    },
}

/// Pick the events out of a delivery. Anything unrecognised is skipped:
/// Meta adds fields and event kinds over time, and a webhook that rejects
/// what it doesn't know gets switched off.
pub fn parse_webhook(body: &serde_json::Value) -> Vec<WebhookEvent> {
    let mut events = Vec::new();
    let entries = body.get("entry").and_then(|e| e.as_array());
    for change in entries
        .into_iter()
        .flatten()
        .filter_map(|e| e.get("changes")?.as_array())
        .flatten()
    {
        let Some(value) = change.get("value") else {
            continue;
        };
        let Some(to_number_id) = value
            .get("metadata")
            .and_then(|m| m.get("phone_number_id"))
            .and_then(|v| v.as_str())
            .filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()))
        else {
            continue;
        };
        let name_of = |wa_id: &str| {
            value
                .get("contacts")?
                .as_array()?
                .iter()
                .find(|c| c.get("wa_id").and_then(|v| v.as_str()) == Some(wa_id))?
                .get("profile")?
                .get("name")?
                .as_str()
                .map(|n| n.chars().take(80).collect::<String>())
        };
        for m in value
            .get("messages")
            .and_then(|m| m.as_array())
            .into_iter()
            .flatten()
        {
            let (Some(from), Some(id)) = (
                m.get("from").and_then(|v| v.as_str()),
                m.get("id").and_then(|v| v.as_str()),
            ) else {
                continue;
            };
            if !(8..=15).contains(&from.len())
                || !from.chars().all(|c| c.is_ascii_digit())
                || id.is_empty()
                || id.len() > 200
            {
                continue;
            }
            let kind = m.get("type").and_then(|v| v.as_str()).unwrap_or("");
            let at = |path: &[&str]| {
                path.iter()
                    .try_fold(m, |v, key| v.get(key))
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
            };
            let media = if matches!(kind, "image" | "audio" | "voice" | "video" | "document") {
                at(&[kind, "id"])
                    .filter(|mid| {
                        !mid.is_empty()
                            && mid.len() <= 200
                            && mid
                                .chars()
                                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                    })
                    .map(|wa_media_id| {
                        let filename = at(&[kind, "filename"]).and_then(|name| {
                            let clean: String = name
                                .rsplit(['/', '\\'])
                                .next()
                                .unwrap_or(&name)
                                .chars()
                                .filter(|c| !c.is_control())
                                .take(160)
                                .collect();
                            (!clean.is_empty()).then_some(clean)
                        });
                        InboundMedia {
                            wa_media_id,
                            mime_type: at(&[kind, "mime_type"])
                                .map(|s| s.chars().take(120).collect()),
                            filename,
                        }
                    })
            } else {
                None
            };
            // Text as typed; caption if present on media; for a tapped button, what it said;
            // otherwise a short readable description.
            let text = match kind {
                "text" => at(&["text", "body"]),
                "button" => at(&["button", "text"]),
                "interactive" => at(&["interactive", "button_reply", "title"])
                    .or_else(|| at(&["interactive", "list_reply", "title"])),
                "image" | "video" | "document" => at(&[kind, "caption"]),
                _ => None,
            }
            .unwrap_or_else(|| match kind {
                "image" => "(photo)".into(),
                "audio" | "voice" => "(voice message)".into(),
                "video" => "(video)".into(),
                "document" => media
                    .as_ref()
                    .and_then(|md| md.filename.as_deref())
                    .map(|f| format!("(document: {f})"))
                    .unwrap_or_else(|| "(document)".into()),
                "location" => "(sent a location)".into(),
                "sticker" => "(sent a sticker)".into(),
                _ => "(sent something that can't be shown here yet)".into(),
            });
            events.push(WebhookEvent::Message {
                to_number_id: to_number_id.to_string(),
                from: format!("+{from}"),
                wa_message_id: id.to_string(),
                text,
                profile_name: name_of(from),
                media,
            });
        }
        for s in value
            .get("statuses")
            .and_then(|s| s.as_array())
            .into_iter()
            .flatten()
        {
            let (Some(id), Some(status)) = (
                s.get("id").and_then(|v| v.as_str()),
                s.get("status").and_then(|v| v.as_str()),
            ) else {
                continue;
            };
            if id.is_empty() || id.len() > 200 {
                continue;
            }
            let error_code = s
                .get("errors")
                .and_then(|e| e.get(0))
                .and_then(|e| e.get("code"))
                .and_then(|c| c.as_i64());
            events.push(WebhookEvent::Status {
                to_number_id: to_number_id.to_string(),
                wa_message_id: id.to_string(),
                status: status.to_string(),
                error_code,
            });
        }
        for c in value
            .get("calls")
            .and_then(|c| c.as_array())
            .into_iter()
            .flatten()
        {
            let (Some(call_id), Some(from)) = (
                c.get("id").and_then(|v| v.as_str()),
                c.get("from").and_then(|v| v.as_str()),
            ) else {
                continue;
            };
            if call_id.is_empty()
                || call_id.len() > 200
                || !(8..=15).contains(&from.len())
                || !from.chars().all(|ch| ch.is_ascii_digit())
            {
                continue;
            }
            if c.get("direction").and_then(|v| v.as_str()) == Some("BUSINESS_INITIATED") {
                continue;
            }
            let event = c
                .get("event")
                .and_then(|v| v.as_str())
                .or_else(|| c.get("status").and_then(|v| v.as_str()))
                .unwrap_or("connect");
            events.push(WebhookEvent::Call {
                to_number_id: to_number_id.to_string(),
                call_id: call_id.to_string(),
                from: format!("+{from}"),
                event: event.chars().take(40).collect(),
                profile_name: name_of(from),
            });
        }
    }
    events
}

/// How studio messages leave the server.
///
/// `Test` is what runs when WhatsApp isn't configured: messages are
/// stored and marked sent, and a line is printed, but nothing reaches
/// anyone. It lets the inbox, the bot and reminders be used and tested
/// without a Meta account.
#[derive(Clone, Debug)]
pub enum MessageSender {
    Test,
    Cloud(WhatsApp),
}

impl MessageSender {
    /// True when messages really go out.
    pub fn is_live(&self) -> bool {
        matches!(self, MessageSender::Cloud(_))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn vars(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |name| map.get(name).cloned()
    }

    #[test]
    fn unset_means_off_and_half_set_is_an_error() {
        assert!(WhatsAppConfig::from_vars(vars(&[])).unwrap().is_none());
        assert!(WhatsAppConfig::from_vars(vars(&[("WHATSAPP_TOKEN", "  ")]))
            .unwrap()
            .is_none());
        for half in [
            [("WHATSAPP_TOKEN", "t")],
            [("WHATSAPP_PHONE_NUMBER_ID", "123")],
        ] {
            let err = WhatsAppConfig::from_vars(vars(&half)).unwrap_err();
            assert!(err.contains("is not"), "{err}");
        }
    }

    #[test]
    fn settings_are_checked_and_defaults_filled() {
        let ok = WhatsAppConfig::from_vars(vars(&[
            ("WHATSAPP_TOKEN", "secret-token"),
            ("WHATSAPP_PHONE_NUMBER_ID", "1055512345"),
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(ok.api_base, DEFAULT_API_BASE);
        assert_eq!(
            (ok.otp_template.as_str(), ok.template_lang.as_str()),
            ("ncrm_sign_in_code", "en")
        );
        assert!(
            !format!("{ok:?}").contains("secret-token"),
            "the token must not print"
        );

        // The phone number itself instead of its id is the usual mistake.
        let wrong = WhatsAppConfig::from_vars(vars(&[
            ("WHATSAPP_TOKEN", "t"),
            ("WHATSAPP_PHONE_NUMBER_ID", "+919599195718"),
        ]));
        assert!(wrong.unwrap_err().contains("digits only"));
        let plain = WhatsAppConfig::from_vars(vars(&[
            ("WHATSAPP_TOKEN", "t"),
            ("WHATSAPP_PHONE_NUMBER_ID", "1"),
            ("WHATSAPP_API_BASE", "http://example.com"),
        ]));
        assert!(plain.unwrap_err().contains("https"));
    }

    #[test]
    fn errors_say_little() {
        let e = SendError::Refused {
            status: 401,
            code: Some(190),
        };
        assert_eq!(
            e.to_string(),
            "WhatsApp refused the message (HTTP 401, error 190)"
        );
    }

    fn hook() -> WebhookConfig {
        WebhookConfig {
            verify_token: "a-long-verify-token-123".into(),
            app_secret: "0123456789abcdef0123456789abcdef".into(),
        }
    }

    fn sign(secret: &str, body: &[u8]) -> String {
        let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).unwrap();
        mac.update(body);
        let hex: String = mac
            .finalize()
            .into_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        format!("sha256={hex}")
    }

    #[test]
    fn only_bodies_signed_with_the_app_secret_are_trusted() {
        let hook = hook();
        let body = br#"{"entry":[]}"#;
        assert!(hook.signature_is_valid(body, &sign(&hook.app_secret, body)));
        // Signed with another secret, a changed body, or not signed at all.
        assert!(!hook.signature_is_valid(body, &sign("someone-elses-secret-0000", body)));
        assert!(!hook.signature_is_valid(br#"{"entry":[1]}"#, &sign(&hook.app_secret, body)));
        assert!(!hook.signature_is_valid(body, ""));
        assert!(!hook.signature_is_valid(body, "sha256=zz"));
        assert!(!hook.signature_is_valid(
            body,
            &sign(&hook.app_secret, body).replace("sha256=", "sha1=")
        ));
        assert!(hook.token_matches("a-long-verify-token-123"));
        assert!(!hook.token_matches("a-long-verify-token-124"));
        assert!(!format!("{hook:?}").contains("0123456789abcdef"));
    }

    #[test]
    fn webhook_settings_come_as_a_pair() {
        let with = |pairs: &'static [(&'static str, &'static str)]| {
            WebhookConfig::from_vars(move |name| {
                pairs
                    .iter()
                    .find(|(k, _)| *k == name)
                    .map(|(_, v)| v.to_string())
            })
        };
        assert!(with(&[]).unwrap().is_none());
        assert!(with(&[("WHATSAPP_VERIFY_TOKEN", "a-long-verify-token-123")]).is_err());
        assert!(with(&[
            ("WHATSAPP_VERIFY_TOKEN", "short"),
            ("WHATSAPP_APP_SECRET", "0123456789abcdef0123456789abcdef")
        ])
        .is_err());
        assert!(with(&[
            ("WHATSAPP_VERIFY_TOKEN", "a-long-verify-token-123"),
            ("WHATSAPP_APP_SECRET", "0123456789abcdef0123456789abcdef")
        ])
        .unwrap()
        .is_some());
    }

    #[test]
    fn a_delivery_is_read_into_messages_and_reports() {
        let body = serde_json::json!({
            "object": "whatsapp_business_account",
            "entry": [{ "id": "1", "changes": [{ "field": "messages", "value": {
                "metadata": { "display_phone_number": "919811000000", "phone_number_id": "555" },
                "contacts": [{ "profile": { "name": "Meena" }, "wa_id": "919811100001" }],
                "messages": [
                    { "from": "919811100001", "id": "wamid.A", "type": "text", "text": { "body": "Hi" } },
                    { "from": "919811100001", "id": "wamid.B", "type": "image", "image": { "id": "x" } },
                    { "from": "919811100001", "id": "wamid.C", "type": "interactive",
                      "interactive": { "type": "button_reply", "button_reply": { "id": "2", "title": "Fees due" } } },
                    { "from": "not-a-number", "id": "wamid.D", "type": "text", "text": { "body": "x" } },
                    { "id": "wamid.E", "type": "text" }
                ],
                "statuses": [
                    { "id": "wamid.out", "status": "delivered" },
                    { "id": "wamid.bad", "status": "failed", "errors": [{ "code": 131026 }] }
                ]
            }}]}]
        });
        let events = parse_webhook(&body);
        assert_eq!(events.len(), 5);
        assert_eq!(
            events[0],
            WebhookEvent::Message {
                to_number_id: "555".into(),
                from: "+919811100001".into(),
                wa_message_id: "wamid.A".into(),
                text: "Hi".into(),
                profile_name: Some("Meena".into()),
                media: None,
            }
        );
        assert!(matches!(
            &events[1],
            WebhookEvent::Message {
                text,
                media: Some(InboundMedia { wa_media_id, .. }),
                ..
            } if text.contains("photo") && wa_media_id == "x"
        ));
        assert!(matches!(&events[2], WebhookEvent::Message { text, .. } if text == "Fees due"));
        assert_eq!(
            events[4],
            WebhookEvent::Status {
                to_number_id: "555".into(),
                wa_message_id: "wamid.bad".into(),
                status: "failed".into(),
                error_code: Some(131026),
            }
        );
        // Junk is ignored, not an error.
        assert!(parse_webhook(&serde_json::json!({ "entry": "nope" })).is_empty());
        assert!(parse_webhook(&serde_json::json!([1, 2])).is_empty());
        assert!(parse_webhook(&serde_json::json!({ "entry": [{ "changes": [{ "value": {
            "metadata": { "phone_number_id": "abc" },
            "messages": [{ "from": "919811100001", "id": "w", "type": "text", "text": { "body": "x" } }]
        }}]}]}))
        .is_empty());

        let call_body = serde_json::json!({
            "object": "whatsapp_business_account",
            "entry": [{ "id": "1", "changes": [{ "field": "calls", "value": {
                "metadata": { "phone_number_id": "555" },
                "contacts": [{ "profile": { "name": "Priya" }, "wa_id": "919844400001" }],
                "calls": [{ "id": "wacid.9", "from": "919844400001", "event": "connect", "direction": "USER_INITIATED" }]
            }}]}]
        });
        let call_events = parse_webhook(&call_body);
        assert_eq!(call_events.len(), 1);
        assert_eq!(
            call_events[0],
            WebhookEvent::Call {
                to_number_id: "555".into(),
                call_id: "wacid.9".into(),
                from: "+919844400001".into(),
                event: "connect".into(),
                profile_name: Some("Priya".into()),
            }
        );
    }
}
