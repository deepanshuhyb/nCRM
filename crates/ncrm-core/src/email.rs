//! Transactional email delivery for account verification, password resets,
//! staff setup links, and email sign-in codes.
//!
//! Supported providers (`EMAIL_PROVIDER`):
//! - unset / `"log"` → logs a dev-only line to stderr (never use in live SaaS)
//! - `"resend"`      → Resend HTTPS API (`POST /emails`)
//! - `"cloudflare"`  → Cloudflare Email Sending REST API
//! - `"smtp"`        → SMTP over STARTTLS / TLS (`lettre` + `rustls`)
//!
//! Secrets are hidden from `Debug`, HTTP clients never follow redirects, and
//! live providers never log tokens, codes, or recipient addresses.

use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lettre::message::{Mailbox, MultiPart};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use serde_json::json;

use crate::{Error, Result};

pub const DEFAULT_RESEND_BASE: &str = "https://api.resend.com";
pub const DEFAULT_CLOUDFLARE_BASE: &str = "https://api.cloudflare.com/client/v4";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmtpTls {
    StartTls,
    Tls,
    Plain,
}

#[derive(Clone)]
pub enum EmailProviderKind {
    Resend {
        api_key: String,
        api_base: String,
    },
    Cloudflare {
        api_token: String,
        account_id: String,
        api_base: String,
    },
    Smtp {
        host: String,
        port: u16,
        user: Option<String>,
        pass: Option<String>,
        tls: SmtpTls,
    },
}

impl fmt::Debug for EmailProviderKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EmailProviderKind::Resend { api_base, .. } => f
                .debug_struct("Resend")
                .field("api_key", &"<hidden>")
                .field("api_base", api_base)
                .finish(),
            EmailProviderKind::Cloudflare {
                account_id,
                api_base,
                ..
            } => f
                .debug_struct("Cloudflare")
                .field("api_token", &"<hidden>")
                .field("account_id", account_id)
                .field("api_base", api_base)
                .finish(),
            EmailProviderKind::Smtp {
                host,
                port,
                user,
                tls,
                ..
            } => f
                .debug_struct("Smtp")
                .field("host", host)
                .field("port", port)
                .field("user", &user.as_ref().map(|_| "<set>"))
                .field("pass", &"<hidden>")
                .field("tls", tls)
                .finish(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct EmailConfig {
    pub from: String,
    pub provider: EmailProviderKind,
}

impl EmailConfig {
    pub fn from_vars(
        get: impl Fn(&str) -> Option<String>,
    ) -> std::result::Result<Option<Self>, String> {
        let var = |name: &str| {
            get(name)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let provider_raw = var("EMAIL_PROVIDER")
            .unwrap_or_else(|| "log".into())
            .to_ascii_lowercase();
        if provider_raw == "log" {
            return Ok(None);
        }

        let from = var("EMAIL_FROM")
            .ok_or_else(|| format!("EMAIL_PROVIDER={provider_raw} requires EMAIL_FROM"))?;
        if from.contains(['\r', '\n']) || from.parse::<Mailbox>().is_err() {
            return Err("EMAIL_FROM must be a valid sender address (for example `ncrm <noreply@yourdomain.com>`).".into());
        }

        let provider = match provider_raw.as_str() {
            "resend" => {
                let api_key = var("RESEND_API_KEY")
                    .ok_or_else(|| "EMAIL_PROVIDER=resend requires RESEND_API_KEY".to_string())?;
                let api_base = check_http_base(
                    var("RESEND_API_BASE").unwrap_or_else(|| DEFAULT_RESEND_BASE.into()),
                    "RESEND_API_BASE",
                )?;
                EmailProviderKind::Resend { api_key, api_base }
            }
            "cloudflare" => {
                let api_token = var("CLOUDFLARE_API_TOKEN").ok_or_else(|| {
                    "EMAIL_PROVIDER=cloudflare requires CLOUDFLARE_API_TOKEN".to_string()
                })?;
                let account_id = var("CLOUDFLARE_ACCOUNT_ID").ok_or_else(|| {
                    "EMAIL_PROVIDER=cloudflare requires CLOUDFLARE_ACCOUNT_ID".to_string()
                })?;
                let api_base = check_http_base(
                    var("CLOUDFLARE_API_BASE").unwrap_or_else(|| DEFAULT_CLOUDFLARE_BASE.into()),
                    "CLOUDFLARE_API_BASE",
                )?;
                EmailProviderKind::Cloudflare {
                    api_token,
                    account_id,
                    api_base,
                }
            }
            "smtp" => {
                let host = var("SMTP_HOST")
                    .ok_or_else(|| "EMAIL_PROVIDER=smtp requires SMTP_HOST".to_string())?;
                if host.contains(['\r', '\n', ' ']) {
                    return Err("SMTP_HOST contains invalid characters.".into());
                }
                let tls = match var("SMTP_TLS")
                    .unwrap_or_else(|| "starttls".into())
                    .to_ascii_lowercase()
                    .as_str()
                {
                    "starttls" => SmtpTls::StartTls,
                    "tls" | "smtps" => SmtpTls::Tls,
                    "plain" => {
                        if host != "127.0.0.1" && host != "localhost" {
                            return Err(
                                "SMTP_TLS=plain is only allowed for localhost testing.".into()
                            );
                        }
                        SmtpTls::Plain
                    }
                    other => {
                        return Err(format!("unknown SMTP_TLS {other:?}; use starttls or tls"))
                    }
                };
                let default_port = if tls == SmtpTls::Tls { 465 } else { 587 };
                let port = match var("SMTP_PORT") {
                    Some(raw) => raw
                        .parse::<u16>()
                        .map_err(|_| "SMTP_PORT must be a valid port number".to_string())?,
                    None => default_port,
                };
                let user = var("SMTP_USER");
                let pass = var("SMTP_PASS");
                if user.is_some() != pass.is_some() {
                    return Err("Set both SMTP_USER and SMTP_PASS, or leave both empty.".into());
                }
                EmailProviderKind::Smtp {
                    host,
                    port,
                    user,
                    pass,
                    tls,
                }
            }
            other => {
                return Err(format!(
                    "unknown EMAIL_PROVIDER {other:?}; use log, resend, cloudflare, or smtp"
                ))
            }
        };

        Ok(Some(Self { from, provider }))
    }
}

fn check_http_base(raw: String, name: &str) -> std::result::Result<String, String> {
    let trimmed = raw.trim().trim_end_matches('/').to_string();
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://127.0.0.1")) {
        return Err(format!("{name} must be an https address"));
    }
    Ok(trimmed)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmailMessage {
    pub to: String,
    pub subject: String,
    pub text: String,
    pub html: String,
}

#[derive(Clone, Debug)]
pub struct EmailClient {
    config: EmailConfig,
    http: reqwest::Client,
}

impl EmailClient {
    pub fn new(config: EmailConfig) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("reqwest client builds");
        Self { config, http }
    }

    pub async fn send(&self, msg: EmailMessage) -> Result<()> {
        match &self.config.provider {
            EmailProviderKind::Resend { api_key, api_base } => {
                let res = self
                    .http
                    .post(format!("{api_base}/emails"))
                    .bearer_auth(api_key)
                    .json(&json!({
                        "from": self.config.from,
                        "to": [msg.to],
                        "subject": msg.subject,
                        "text": msg.text,
                        "html": msg.html,
                    }))
                    .send()
                    .await
                    .map_err(|_| Error::Unavailable("Could not reach email provider.".into()))?;
                if !res.status().is_success() {
                    return Err(Error::Unavailable(format!(
                        "Email provider returned HTTP {}.",
                        res.status().as_u16()
                    )));
                }
                Ok(())
            }
            EmailProviderKind::Cloudflare {
                api_token,
                account_id,
                api_base,
            } => {
                let res = self
                    .http
                    .post(format!(
                        "{api_base}/accounts/{account_id}/email/sending/send"
                    ))
                    .bearer_auth(api_token)
                    .json(&json!({
                        "to": msg.to,
                        "from": self.config.from,
                        "subject": msg.subject,
                        "text": msg.text,
                        "html": msg.html,
                    }))
                    .send()
                    .await
                    .map_err(|_| Error::Unavailable("Could not reach email provider.".into()))?;
                if !res.status().is_success() {
                    return Err(Error::Unavailable(format!(
                        "Email provider returned HTTP {}.",
                        res.status().as_u16()
                    )));
                }
                Ok(())
            }
            EmailProviderKind::Smtp {
                host,
                port,
                user,
                pass,
                tls,
            } => {
                let from_mb: Mailbox = self
                    .config
                    .from
                    .parse()
                    .map_err(|_| Error::Invalid("Invalid EMAIL_FROM address.".into()))?;
                let to_mb: Mailbox = msg
                    .to
                    .parse()
                    .map_err(|_| Error::Invalid("Invalid recipient email address.".into()))?;
                let email = Message::builder()
                    .from(from_mb)
                    .to(to_mb)
                    .subject(msg.subject)
                    .multipart(MultiPart::alternative_plain_html(msg.text, msg.html))
                    .map_err(|_| Error::Invalid("Could not build email message.".into()))?;

                let mut builder = match tls {
                    SmtpTls::StartTls => AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(host)
                        .map_err(|_| Error::Unavailable("Invalid SMTP host.".into()))?,
                    SmtpTls::Tls => AsyncSmtpTransport::<Tokio1Executor>::relay(host)
                        .map_err(|_| Error::Unavailable("Invalid SMTP host.".into()))?,
                    SmtpTls::Plain => AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(host),
                };
                builder = builder.port(*port).timeout(Some(Duration::from_secs(10)));
                if let (Some(u), Some(p)) = (user, pass) {
                    builder = builder.credentials(Credentials::new(u.clone(), p.clone()));
                }
                let mailer = builder.build();
                mailer
                    .send(email)
                    .await
                    .map_err(|_| Error::Unavailable("SMTP delivery failed.".into()))?;
                Ok(())
            }
        }
    }
}

#[derive(Clone, Debug)]
pub enum EmailSender {
    Log,
    Live(EmailClient),
    Capture(Arc<Mutex<Vec<EmailMessage>>>),
}

impl EmailSender {
    pub fn capture() -> (Self, Arc<Mutex<Vec<EmailMessage>>>) {
        let store = Arc::new(Mutex::new(Vec::new()));
        (EmailSender::Capture(store.clone()), store)
    }

    pub fn is_live(&self) -> bool {
        matches!(self, EmailSender::Live(_))
    }

    pub async fn send(&self, msg: EmailMessage) -> Result<()> {
        match self {
            EmailSender::Log => {
                eprintln!(
                    "[ncrm dev] email to {}: [{}] {}",
                    msg.to, msg.subject, msg.text
                );
                Ok(())
            }
            EmailSender::Live(client) => client.send(msg).await,
            EmailSender::Capture(store) => {
                store.lock().expect("email capture poisoned").push(msg);
                Ok(())
            }
        }
    }
}

pub fn verification_email(to: &str, origin: &str, token: &str, code: &str) -> EmailMessage {
    let url = format!(
        "{}/verify-email?token={token}",
        origin.trim_end_matches('/')
    );
    let safe_url = escape_html(&url);
    let safe_code = escape_html(code);
    EmailMessage {
        to: to.to_string(),
        subject: "Verify your ncrm email".into(),
        text: format!(
            "Verify your ncrm email address by opening:\n{url}\n\nOr enter this 6-digit code: {code}\n\nThis link expires in 30 minutes."
        ),
        html: format!(
            "<p>Verify your <strong>ncrm</strong> email address:</p><p><a href=\"{safe_url}\">Verify email</a></p><p>Or enter this 6-digit code: <strong>{safe_code}</strong></p><p>This expires in 30 minutes.</p>"
        ),
    }
}

pub fn password_reset_email(to: &str, origin: &str, token: &str, code: &str) -> EmailMessage {
    let url = format!(
        "{}/reset-password?token={token}",
        origin.trim_end_matches('/')
    );
    let safe_url = escape_html(&url);
    let safe_code = escape_html(code);
    EmailMessage {
        to: to.to_string(),
        subject: "Reset your ncrm password".into(),
        text: format!(
            "Reset or set your ncrm password by opening:\n{url}\n\nOr enter this 6-digit code: {code}\n\nThis expires in 30 minutes. If you didn't ask for this, ignore this email."
        ),
        html: format!(
            "<p>Reset or set your <strong>ncrm</strong> password:</p><p><a href=\"{safe_url}\">Set password</a></p><p>Or enter this 6-digit code: <strong>{safe_code}</strong></p><p>This expires in 30 minutes.</p>"
        ),
    }
}

pub fn login_code_email(to: &str, code: &str) -> EmailMessage {
    let safe_code = escape_html(code);
    EmailMessage {
        to: to.to_string(),
        subject: "Your ncrm sign-in code".into(),
        text: format!("Your ncrm sign-in code is: {code}\n\nIt works for 10 minutes."),
        html: format!(
            "<p>Your <strong>ncrm</strong> sign-in code is: <strong>{safe_code}</strong></p><p>It works for 10 minutes.</p>"
        ),
    }
}

fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}
