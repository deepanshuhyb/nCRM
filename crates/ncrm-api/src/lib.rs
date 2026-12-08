//! HTTP API for ncrm.
//!
//! Layout:
//! - `extract`: who is calling and in which studio (cookies → session →
//!   staff context), plus JSON bodies with our error shape.
//! - `error`: the one JSON error format.
//! - `security`: origin check, per-IP rate limits, client address.
//! - `sign_in`: `/auth/*`.
//! - `branches`: the first studio-scoped resource, and the pattern the rest
//!   follow.
//! - `team`, `students`, `summary`: the team, students with contacts, and
//!   the home-screen counts.

pub mod attendance;
pub mod billing;
pub mod branches;
pub mod calls;
pub mod classes;
pub mod enrollments;
pub mod error;
pub mod events;
pub mod extract;
pub mod fees;
pub mod import;
pub mod inbox;
pub mod integrations;
pub mod leads;
pub mod onboarding;
pub mod plans;
pub mod reports;
pub mod security;
pub mod sign_in;
pub mod students;
pub mod summary;
pub mod team;
pub mod webhook;

use std::sync::Arc;
use std::time::Duration;

use axum::extract::{DefaultBodyLimit, State};
use axum::http::{header, HeaderName, HeaderValue, StatusCode};
use axum::middleware;
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};
use ncrm_core::auth::{AuthConfig, CodeSender};
use ncrm_core::billing::PlatformBillingConfig;
use ncrm_core::bot::Ai;
use ncrm_core::email::EmailSender;
use ncrm_core::google_auth::GoogleOAuthConfig;
use ncrm_core::whatsapp::{MessageSender, MetaOAuthConfig, WebhookConfig};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::timeout::TimeoutLayer;
use tower_http::trace::TraceLayer;

use security::{RateLimiter, SecurityConfig};

/// Largest request body accepted. Every request is small JSON.
pub const MAX_BODY_BYTES: usize = 64 * 1024;

/// Longest a request may take before it is cut off.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Shared state handed to every request handler.
#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub auth: Arc<AuthConfig>,
    pub sender: CodeSender,
    pub email_sender: EmailSender,
    /// Mark the session cookie Secure (HTTPS only) and give it the
    /// `__Host-` prefix. Off only for local development over plain http.
    pub cookie_secure: bool,
    pub security: Arc<SecurityConfig>,
    pub limiter: Arc<RateLimiter>,
    /// How studio WhatsApp messages leave. `Test` (nothing is really
    /// sent) unless WhatsApp is configured.
    pub messages: MessageSender,
    /// The AI the bot may use, when `AI_API_KEY` is set.
    pub ai: Option<Ai>,
    /// What the WhatsApp webhook needs. Without it the webhook is closed.
    pub webhook: Option<Arc<WebhookConfig>>,
    /// Allow `http://127.0.0.1` AI base URLs (tests only).
    pub allow_loopback_ai_base: bool,
    /// Allow `http://127.0.0.1` webhook URLs (tests only).
    pub allow_loopback_webhooks: bool,
    /// Razorpay REST API origin (`https://api.razorpay.com/v1` in production; local mock in tests).
    pub razorpay_base: String,
    /// Shared secret verifying signed billing webhooks (test/live).
    pub billing_webhook_secret: Option<String>,
    /// Allow public `POST /onboarding/signup` (can be disabled during invite-only pilot).
    pub allow_self_serve_signup: bool,
    /// Meta Embedded Signup OAuth configuration (`META_APP_ID` + `WHATSAPP_APP_SECRET`).
    pub meta_oauth: Option<MetaOAuthConfig>,
    /// Google OAuth / OIDC login configuration (`GOOGLE_CLIENT_ID` + `GOOGLE_CLIENT_SECRET`).
    pub google_oauth: Option<GoogleOAuthConfig>,
    /// Live SaaS platform subscription & credit-pack gateway (Razorpay).
    pub platform_billing: Option<PlatformBillingConfig>,
    /// Shared secret verifying signed inbound email-to-lead webhooks.
    pub inbound_email_secret: Option<String>,
}

impl AppState {
    pub fn new(pool: PgPool, auth: AuthConfig, sender: CodeSender) -> Self {
        Self::with_security(pool, auth, sender, SecurityConfig::default())
    }

    pub fn with_security(
        pool: PgPool,
        auth: AuthConfig,
        sender: CodeSender,
        security: SecurityConfig,
    ) -> Self {
        Self {
            pool,
            auth: Arc::new(auth),
            sender,
            email_sender: EmailSender::Log,
            cookie_secure: true,
            limiter: Arc::new(RateLimiter::new(security.window)),
            security: Arc::new(security),
            messages: MessageSender::Test,
            ai: None,
            webhook: None,
            allow_loopback_ai_base: false,
            allow_loopback_webhooks: false,
            razorpay_base: ncrm_core::fees::DEFAULT_RAZORPAY_BASE.to_string(),
            billing_webhook_secret: None,
            allow_self_serve_signup: true,
            meta_oauth: None,
            google_oauth: None,
            platform_billing: None,
            inbound_email_secret: None,
        }
    }

    /// The session cookie's name. Over HTTPS it carries the `__Host-`
    /// prefix, which browsers only accept from the exact host, over HTTPS,
    /// with `Path=/` and no `Domain`, so no subdomain can plant or
    /// overwrite it.
    pub fn session_cookie_name(&self) -> &'static str {
        if self.cookie_secure {
            "__Host-ncrm_session"
        } else {
            "ncrm_session"
        }
    }

    /// Configured public dashboard origin (never inferred from request Host headers).
    pub fn public_origin(&self) -> String {
        self.security
            .allowed_origins
            .first()
            .cloned()
            .unwrap_or_else(|| "http://127.0.0.1:3000".into())
    }
}

/// Build the application's routes and protective layers.
pub fn router(state: AppState) -> Router {
    let code = post(sign_in::request_code).route_layer(middleware::from_fn_with_state(
        state.clone(),
        security::limit_code_requests,
    ));
    let verify = post(sign_in::verify).route_layer(middleware::from_fn_with_state(
        state.clone(),
        security::limit_verify_requests,
    ));
    let login = post(sign_in::login).route_layer(middleware::from_fn_with_state(
        state.clone(),
        security::limit_verify_requests,
    ));
    let forgot_pw = post(sign_in::forgot_password).route_layer(middleware::from_fn_with_state(
        state.clone(),
        security::limit_code_requests,
    ));
    let reset_pw = post(sign_in::reset_password).route_layer(middleware::from_fn_with_state(
        state.clone(),
        security::limit_verify_requests,
    ));
    let send_verify_email = post(sign_in::send_email_verification).route_layer(
        middleware::from_fn_with_state(state.clone(), security::limit_code_requests),
    );
    let verify_email = post(sign_in::verify_email).route_layer(middleware::from_fn_with_state(
        state.clone(),
        security::limit_verify_requests,
    ));
    let google_start = post(sign_in::google_start).route_layer(middleware::from_fn_with_state(
        state.clone(),
        security::limit_code_requests,
    ));
    let google_exchange = post(sign_in::google_exchange).route_layer(
        middleware::from_fn_with_state(state.clone(), security::limit_verify_requests),
    );
    let google_ticket = get(sign_in::google_ticket).route_layer(middleware::from_fn_with_state(
        state.clone(),
        security::limit_verify_requests,
    ));
    let signup = get(onboarding::signup_status)
        .post(onboarding::signup)
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            security::limit_signup_requests,
        ));
    let public_lead = get(leads::public_studio)
        .post(leads::public_form)
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            security::limit_public_lead_requests,
        ));

    Router::new()
        .route("/healthz", get(healthz))
        .route("/onboarding/signup", signup)
        .route(
            "/onboarding/whatsapp/auth-url",
            get(onboarding::whatsapp_auth_url),
        )
        .route("/onboarding/whatsapp", post(onboarding::connect_whatsapp))
        .route("/public/leads/{slug}", public_lead)
        .route("/billing", get(billing::get))
        .route("/billing/invoices/{id}", get(billing::invoice))
        .route("/billing/subscribe", post(billing::subscribe))
        .route("/billing/checkout", post(billing::checkout))
        .route("/billing/cancel", post(billing::cancel))
        .route("/billing/tax", put(billing::set_tax))
        .route("/leads", get(leads::list).post(leads::create))
        .route("/leads/analytics", get(leads::analytics))
        .route("/leads/trial-sessions", get(leads::trial_sessions))
        .route("/leads/export", get(leads::export))
        .route(
            "/leads/import/preview",
            post(leads::import_preview).layer(DefaultBodyLimit::max(import::IMPORT_BODY_LIMIT)),
        )
        .route(
            "/leads/import",
            post(leads::import_commit).layer(DefaultBodyLimit::max(import::IMPORT_BODY_LIMIT)),
        )
        .route("/leads/import/template", get(leads::import_template))
        .route("/leads/{id}", patch(leads::patch))
        .route("/leads/{id}/status", put(leads::update_status))
        .route("/leads/{id}/messages", get(inbox::lead_messages))
        .route("/leads/{id}/trial", post(leads::book_trial))
        .route("/leads/{id}/convert", post(leads::convert))
        .route("/reports/accounting", get(integrations::accounting_export))
        .route("/integrations/sheets", get(integrations::sheets_feed))
        .route(
            "/integrations/api-keys",
            get(integrations::list_api_keys).post(integrations::create_api_key),
        )
        .route(
            "/integrations/api-keys/{id}",
            delete(integrations::revoke_api_key),
        )
        .route(
            "/integrations/webhooks",
            get(integrations::list_webhooks).post(integrations::create_webhook),
        )
        .route(
            "/integrations/webhooks/failures",
            get(integrations::list_webhook_failures),
        )
        .route(
            "/integrations/webhooks/deliveries/{id}/retry",
            post(integrations::retry_webhook_delivery),
        )
        .route(
            "/integrations/webhooks/{id}",
            delete(integrations::delete_webhook),
        )
        .route(
            "/integrations/webhooks/{id}/test",
            post(integrations::test_webhook),
        )
        .route("/auth/login", login)
        .route("/auth/code", code)
        .route("/auth/verify", verify)
        .route("/auth/password/forgot", forgot_pw)
        .route("/auth/password/reset", reset_pw)
        .route("/auth/password/change", post(sign_in::change_password))
        .route("/auth/email/send-verification", send_verify_email)
        .route("/auth/email/verify", verify_email)
        .route("/auth/google/status", get(sign_in::google_status))
        .route("/auth/google/start", google_start)
        .route("/auth/google/exchange", google_exchange)
        .route("/auth/google/ticket", google_ticket)
        .route("/auth/me", get(sign_in::me))
        .route("/auth/studio", post(sign_in::select_studio))
        .route("/auth/sign-out", post(sign_in::sign_out))
        .route("/branches", get(branches::list).post(branches::create))
        .route("/branches/{id}", put(branches::update))
        .route(
            "/studio",
            get(branches::studio).put(branches::update_studio),
        )
        .route("/summary", get(summary::get))
        .route("/staff", get(team::list).post(team::hire))
        .route("/staff/{id}", put(team::update))
        .route("/students", get(students::list).post(students::create))
        .route("/contacts", get(students::list_contacts))
        .route("/contacts/{id}", put(students::rename_contact))
        .route("/contacts/{id}/merge", post(students::merge_contacts))
        // Spreadsheets are bigger than any JSON body: these two routes
        // override the 64 KB limit set for everything below.
        .route(
            "/students/import/preview",
            post(import::preview).layer(DefaultBodyLimit::max(import::IMPORT_BODY_LIMIT)),
        )
        .route(
            "/students/import",
            post(import::commit).layer(DefaultBodyLimit::max(import::IMPORT_BODY_LIMIT)),
        )
        .route("/students/{id}", get(students::get).put(students::update))
        .route("/students/{id}/contacts", post(students::add_contact))
        .route(
            "/students/{id}/contacts/{contact_id}",
            delete(students::remove_contact),
        )
        .route(
            "/students/{id}/enrollments",
            get(enrollments::list).post(enrollments::enroll),
        )
        .route("/enrollments/{id}/end", post(enrollments::end))
        .route("/students/{id}/credits", get(enrollments::credits))
        .route("/students/{id}/credits/sell", post(enrollments::sell))
        .route("/students/{id}/credits/give", post(enrollments::give))
        .route(
            "/students/{id}/credits/take-back",
            post(enrollments::take_back),
        )
        .route(
            "/students/{id}/credits/makeup",
            post(enrollments::issue_makeup),
        )
        .route(
            "/students/{id}/consent",
            get(students::list_consents).post(students::record_consent),
        )
        .route(
            "/students/{id}/progress",
            get(students::list_progress).post(students::add_progress),
        )
        .route(
            "/erasure-jobs",
            get(students::list_erasure_jobs).post(students::erase_person),
        )
        .route("/events", get(events::list).post(events::create))
        .route("/events/{id}", get(events::get))
        .route("/events/{id}/register", post(events::register))
        .route(
            "/events/{id}/registrations/{reg_id}",
            put(events::update_registration),
        )
        .route("/students/{id}/attendance", get(attendance::for_student))
        .route(
            "/students/{id}/breaks",
            get(attendance::list_breaks).post(attendance::create_break),
        )
        .route("/students/{id}/messages", get(inbox::student_messages))
        .route("/breaks/{id}", delete(attendance::remove_break))
        .route("/sessions", get(attendance::day).post(attendance::create))
        .route(
            "/sessions/{id}",
            get(attendance::get).put(attendance::reschedule),
        )
        .route("/sessions/{id}/bookings", post(attendance::book))
        .route("/bookings/{id}", delete(attendance::cancel_booking))
        .route("/sessions/{id}/attendance", put(attendance::mark))
        .route("/sessions/{id}/drop-ins", post(attendance::add_drop_in))
        .route(
            "/sessions/{id}/drop-ins/{student_id}",
            delete(attendance::remove_drop_in),
        )
        .route(
            "/sessions/{id}/trials/{lead_id}",
            put(attendance::mark_trial),
        )
        .route("/sessions/{id}/teacher", put(attendance::set_teacher))
        .route("/sessions/{id}/cancel", post(attendance::cancel))
        .route("/sessions/{id}/restore", post(attendance::restore))
        .route("/attendance/alerts", get(attendance::alerts))
        .route(
            "/attendance/teachers/summary",
            get(attendance::teacher_summary),
        )
        .route(
            "/attendance/teachers/summary/export",
            get(attendance::export_teacher_summary),
        )
        .route(
            "/attendance/teachers/leaves",
            get(attendance::list_teacher_leaves).post(attendance::add_teacher_leave),
        )
        .route(
            "/attendance/teachers/leaves/{id}",
            delete(attendance::delete_teacher_leave),
        )
        .route("/reports/attendance", get(reports::attendance))
        .route("/reports/students", get(reports::students))
        .route("/reports/fees", get(reports::fees))
        .route("/reports/range", get(reports::range))
        .route("/reports/summary", get(reports::range))
        .route("/reports/monthly-rollup", get(reports::monthly_rollup))
        .route("/reports/export", get(reports::export))
        .route(
            "/reports/morning-summary",
            get(reports::morning_summary).put(reports::set_morning_summary),
        )
        .route("/batches/{id}/history", get(reports::class_history))
        .route("/fees/summary", get(fees::summary))
        .route("/fees/overview", get(fees::overview))
        .route("/fees/overview/export", get(fees::export_overview))
        .route("/fees/settings", put(fees::set_settings))
        .route("/fees/backfill", post(fees::backfill))
        .route(
            "/fees/razorpay",
            get(fees::razorpay_settings).put(fees::set_razorpay_settings),
        )
        .route(
            "/fees/reminders",
            get(fees::reminders).put(fees::set_reminders),
        )
        .route("/fees/dues", get(fees::dues))
        .route("/payments", get(fees::payments))
        .route("/payments/{id}", get(fees::receipt))
        .route("/payments/{id}/void", post(fees::void_payment))
        .route("/payments/{id}/whatsapp", post(fees::send_whatsapp_receipt))
        .route("/charges/{id}/void", post(fees::void_charge))
        .route("/charges/{id}/waive", post(fees::waive_charge))
        .route("/students/{id}/fees", get(fees::for_student))
        .route("/students/{id}/charges", post(fees::add_charge))
        .route("/students/{id}/payments", post(fees::record_payment))
        .route(
            "/students/{id}/payment-links",
            post(fees::create_payment_link),
        )
        .route("/rooms", get(classes::list_rooms))
        .route("/rooms/{id}", put(classes::update_room))
        .route("/branches/{id}/rooms", post(classes::create_room))
        .route("/batches", get(classes::list).post(classes::create))
        .route("/batches/{id}", get(classes::get).put(classes::update))
        .route("/plans", get(plans::list).post(plans::create))
        .route("/plans/{id}", put(plans::update))
        .route("/inbox", get(inbox::list))
        .route("/inbox/start", post(inbox::start))
        .route(
            "/inbox/quick-replies",
            get(inbox::list_quick_replies).post(inbox::create_quick_reply),
        )
        .route(
            "/inbox/quick-replies/{id}",
            patch(inbox::update_quick_reply).delete(inbox::delete_quick_reply),
        )
        .route("/inbox/media/{id}", get(inbox::media))
        .route(
            "/inbox/{id}/media",
            post(inbox::upload_media).layer(DefaultBodyLimit::max(
                ncrm_core::messaging::MAX_OUTBOUND_MEDIA_BYTES + 4 * 1024,
            )),
        )
        .route("/inbox/{id}", get(inbox::thread))
        .route("/inbox/{id}/reply", post(inbox::reply))
        .route("/inbox/{id}/template", post(inbox::send_template))
        .route("/inbox/{id}/link-contact", post(inbox::link_contact))
        .route("/inbox/{id}/hand-back", post(inbox::hand_back))
        .route(
            "/messaging/settings",
            get(inbox::settings).put(inbox::set_settings),
        )
        .route("/messaging/ai", put(inbox::set_ai))
        .route(
            "/messaging/templates",
            get(inbox::list_templates).post(inbox::create_template),
        )
        .route("/messaging/templates/{id}", delete(inbox::delete_template))
        .route("/messaging/wallet", get(inbox::wallet))
        .route("/messaging/wallet/top-up", post(inbox::top_up_wallet))
        .route("/messaging/wallet/checkout", post(inbox::checkout_wallet))
        .route(
            "/studio/telephony",
            get(calls::get_settings).put(calls::put_settings),
        )
        .route("/calls/dial", post(calls::dial))
        .route("/calls/ringing", get(calls::ringing))
        .route("/calls/logs", get(calls::logs))
        .route("/calls/logs/{id}", patch(calls::patch_log))
        .route(
            "/calls/campaigns",
            get(calls::list_campaigns).post(calls::create_campaign),
        )
        .route("/calls/campaigns/preview", post(calls::preview_campaign))
        .route(
            "/calls/campaigns/{id}/action",
            post(calls::control_campaign),
        )
        .layer(middleware::from_fn_with_state(
            state.clone(),
            security::subscription_write_guard,
        ))
        // Layers run outside-in for requests: the last one added runs first.
        .layer(middleware::from_fn_with_state(
            state.clone(),
            security::origin_guard,
        ))
        // Added after the origin guard, so it isn't covered by it: Meta /
        // Razorpay webhooks trust their cryptographic signatures instead.
        .route(
            "/webhooks/whatsapp",
            get(webhook::verify).post(webhook::deliver),
        )
        .route(
            "/webhooks/instagram",
            get(webhook::verify).post(webhook::deliver_instagram),
        )
        .route("/webhooks/razorpay", post(webhook::razorpay))
        .route("/webhooks/leads", post(leads::meta_webhook))
        .route(
            "/webhooks/email-inbound",
            post(leads::email_inbound_webhook),
        )
        .route("/webhooks/telephony/{provider}", post(calls::webhook))
        .route("/webhooks/billing", post(billing::webhook))
        .route("/v1/students", get(integrations::v1_students))
        .route("/v1/classes", get(integrations::v1_classes))
        .route("/v1/leads", post(integrations::v1_create_lead))
        .route("/v1/sheets/{dataset}", get(integrations::v1_sheets))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            REQUEST_TIMEOUT,
        ))
        // Every response is personal or operational: never cache it, never
        // sniff it, never leak the URL onward, never render it as a page.
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::REFERRER_POLICY,
            HeaderValue::from_static("no-referrer"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("default-src 'none'; frame-ancestors 'none'"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            HeaderName::from_static("cross-origin-resource-policy"),
            HeaderValue::from_static("same-origin"),
        ))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

/// Liveness and database check, for uptime monitors and deploys.
async fn healthz(State(state): State<AppState>) -> (StatusCode, Json<Value>) {
    let db_ok = sqlx::query_scalar::<_, i32>("SELECT 1")
        .fetch_one(&state.pool)
        .await
        .is_ok();
    if db_ok {
        (StatusCode::OK, Json(json!({ "status": "ok" })))
    } else {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "status": "database unavailable" })),
        )
    }
}
