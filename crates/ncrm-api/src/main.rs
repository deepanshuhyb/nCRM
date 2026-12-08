use std::net::SocketAddr;

use anyhow::{bail, Context};
use axum::http::HeaderName;
use ncrm_api::security::SecurityConfig;
use ncrm_api::{router, AppState};
use ncrm_core::auth::{AuthConfig, CodeSender, TempTestAccountConfig};
use ncrm_core::billing::PlatformBillingConfig;
use ncrm_core::bot::{Ai, AiConfig};
use ncrm_core::db;
use ncrm_core::email::{EmailClient, EmailConfig, EmailSender};
use ncrm_core::google_auth::GoogleOAuthConfig;
use ncrm_core::whatsapp::{
    MessageSender, MetaOAuthConfig, WebhookConfig, WhatsApp, WhatsAppConfig,
};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt::init();

    let database_url = std::env::var("DATABASE_URL").context("DATABASE_URL is not set")?;
    let bind_addr = std::env::var("BIND_ADDR").unwrap_or_else(|_| "0.0.0.0:8080".to_string());
    let run_migrations = env_flag("RUN_MIGRATIONS", false);
    let cookie_secure = env_flag("COOKIE_SECURE", true);
    let allow_self_serve_signup = env_flag("ALLOW_SELF_SERVE_SIGNUP", true);

    let secret = std::env::var("AUTH_SECRET")
        .context("AUTH_SECRET is not set (generate one with: openssl rand -base64 48)")?;
    let auth = AuthConfig::new(secret.into_bytes())?;

    let whatsapp = WhatsAppConfig::from_vars(|name| std::env::var(name).ok())
        .map_err(|why| anyhow::anyhow!("WhatsApp settings: {why}"))?;
    // Studio messages (inbox replies, the bot, reminders) really go out
    // only when WhatsApp is configured. Otherwise they are stored, shown
    // in the inbox and marked sent, and a line is logged: "test mode".
    let messages = match &whatsapp {
        Some(config) => MessageSender::Cloud(WhatsApp::new(config.clone())),
        None => {
            tracing::warn!(
                "WhatsApp is not configured: studio messages run in test mode and reach nobody"
            );
            MessageSender::Test
        }
    };
    let webhook = WebhookConfig::from_vars(|name| std::env::var(name).ok())
        .map_err(|why| anyhow::anyhow!("WhatsApp webhook settings: {why}"))?;
    let meta_oauth = MetaOAuthConfig::from_vars(|name| std::env::var(name).ok())
        .map_err(|why| anyhow::anyhow!("Meta OAuth settings: {why}"))?;
    let google_oauth = GoogleOAuthConfig::from_vars(|name| std::env::var(name).ok())
        .map_err(|why| anyhow::anyhow!("Google OAuth settings: {why}"))?;
    let temp_test_account = TempTestAccountConfig::from_vars(|name| std::env::var(name).ok())
        .map_err(|why| anyhow::anyhow!("Temporary test account settings: {why}"))?;
    let platform_billing = PlatformBillingConfig::from_vars(|name| std::env::var(name).ok())
        .map_err(|why| anyhow::anyhow!("Billing provider settings: {why}"))?;
    if webhook.is_none() {
        tracing::warn!("WHATSAPP_VERIFY_TOKEN and WHATSAPP_APP_SECRET are not set: incoming WhatsApp messages are refused");
    }
    let ai = AiConfig::from_vars(|name| std::env::var(name).ok())
        .map_err(|why| anyhow::anyhow!("AI settings: {why}"))?;
    match &ai {
        Some(config) => tracing::info!(?config, "the bot's AI mode is available"),
        None => tracing::info!("AI_API_KEY is not set: a bot in AI mode answers with the menu"),
    }
    let sender = match std::env::var("CODE_SENDER").as_deref() {
        Ok("log") | Err(_) => {
            tracing::warn!("sign-in codes are written to this log (CODE_SENDER=log): fine for development, not for real use");
            CodeSender::Log
        }
        Ok("whatsapp") => match whatsapp {
            Some(config) => {
                tracing::info!(?config, "sign-in codes go out over WhatsApp");
                CodeSender::WhatsApp(WhatsApp::new(config))
            }
            None => bail!("CODE_SENDER=whatsapp needs WHATSAPP_TOKEN and WHATSAPP_PHONE_NUMBER_ID"),
        },
        Ok(other) => bail!("unknown CODE_SENDER {other:?}; use \"log\" or \"whatsapp\""),
    };
    let email_cfg = EmailConfig::from_vars(|name| std::env::var(name).ok())
        .map_err(|why| anyhow::anyhow!("Email settings: {why}"))?;
    let email_sender = match &email_cfg {
        Some(cfg) => {
            tracing::info!(?cfg, "transactional email enabled");
            EmailSender::Live(EmailClient::new(cfg.clone()))
        }
        None => {
            tracing::warn!(
                "EMAIL_PROVIDER is not configured: verification and reset emails run in log mode"
            );
            EmailSender::Log
        }
    };

    let pool = db::connect(&database_url, 10)
        .await
        .context("could not connect to the database")?;
    if run_migrations {
        db::migrate(&pool).await.context("migrations failed")?;
        tracing::info!("migrations applied");
    }
    if let Some(ref temp_cfg) = temp_test_account {
        tracing::warn!("ENABLE_TEMP_TEST_ACCOUNT is enabled: temporary test credentials are active; disable and remove before production");
        ncrm_core::auth::ensure_temp_test_account(&pool, temp_cfg)
            .await
            .context("could not provision temporary test account")?;
    }

    let mut security = SecurityConfig {
        allowed_origins: std::env::var("ALLOWED_ORIGINS")
            .unwrap_or_default()
            .split(',')
            .map(|o| o.trim().trim_end_matches('/').to_string())
            .filter(|o| !o.is_empty())
            .collect(),
        ..SecurityConfig::default()
    };
    if let Ok(name) = std::env::var("CLIENT_IP_HEADER") {
        if !name.trim().is_empty() {
            security.client_ip_header = Some(
                HeaderName::from_bytes(name.trim().to_ascii_lowercase().as_bytes())
                    .context("CLIENT_IP_HEADER is not a valid header name")?,
            );
        }
    }
    if security.allowed_origins.is_empty() {
        tracing::warn!(
            "ALLOWED_ORIGINS is empty: browsers will not be able to sign in or make changes"
        );
    }

    let mut state = AppState::with_security(pool, auth, sender, security);
    state.email_sender = email_sender;
    state.cookie_secure = cookie_secure;
    state.allow_self_serve_signup = allow_self_serve_signup;
    state.messages = messages;
    state.webhook = webhook.map(std::sync::Arc::new);
    state.meta_oauth = meta_oauth;
    state.google_oauth = google_oauth;
    state.platform_billing = platform_billing;
    state.ai = ai.map(Ai::new);
    state.billing_webhook_secret = std::env::var("BILLING_WEBHOOK_SECRET")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| s.len() >= 16);
    state.inbound_email_secret = std::env::var("INBOUND_EMAIL_WEBHOOK_SECRET")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| s.len() >= 16);
    if !cookie_secure {
        tracing::warn!("COOKIE_SECURE is off; only do this for local development over http");
    }

    let listener = tokio::net::TcpListener::bind(&bind_addr)
        .await
        .with_context(|| format!("could not listen on {bind_addr}"))?;
    tracing::info!("ncrm-api listening on {bind_addr}");

    // ConnectInfo gives handlers the TCP peer address, used for per-IP rate
    // limits when no trusted proxy header is configured.
    let app = router(state).into_make_service_with_connect_info::<SocketAddr>();
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}

fn env_flag(name: &str, default: bool) -> bool {
    match std::env::var(name) {
        Ok(v) => matches!(v.as_str(), "1" | "true" | "yes" | "on"),
        Err(_) => default,
    }
}
