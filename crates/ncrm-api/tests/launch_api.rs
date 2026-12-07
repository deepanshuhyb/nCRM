//! Phase 7 HTTP API tests: self-serve signup, WhatsApp embedded signup,
//! test-mode subscription billing, lead intake (public form, Meta webhook, conversion),
//! accounting export, Sheets sync, scoped public API `/v1/*`, and signed webhooks.

mod common;

use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode};
use axum::routing::post;
use axum::Router;
use common::{Reply, TestApp};
use ncrm_core::crypto::hmac_sha256_hex;
use ncrm_core::db::MIGRATOR;
use ncrm_core::whatsapp::WebhookConfig;
use serde_json::json;
use sqlx::PgPool;
use tokio::net::TcpListener;
use tower::ServiceExt;

#[sqlx::test(migrator = "MIGRATOR")]
async fn self_serve_signup_billing_leads_public_api_and_signed_webhooks(pool: PgPool) {
    let hook_secret = "meta_lead_secret_42".to_string();
    let app = TestApp::with_state(pool.clone(), common::test_security(), |s| {
        s.allow_loopback_webhooks = true;
        s.webhook = Some(Arc::new(WebhookConfig {
            verify_token: "verify-tok".into(),
            app_secret: hook_secret.clone(),
        }));
    });

    // 1. Self-serve signup creates org + owner + sends OTP.
    let signup = app
        .call(
            Method::POST,
            "/onboarding/signup",
            Some(json!({
                "studio_name": "Mudra Studio",
                "slug": "mudra-studio",
                "owner_name": "Kavita Iyer",
                "owner_phone": "+919822233344",
                "timezone": "Asia/Kolkata"
            })),
            None,
        )
        .await;
    assert_eq!(signup.status, StatusCode::CREATED, "{:?}", signup.json);
    assert_eq!(signup.json["studio"]["slug"], "mudra-studio");

    // Duplicate slug refused with 409.
    assert_eq!(
        app.call(
            Method::POST,
            "/onboarding/signup",
            Some(json!({
                "studio_name": "Mudra Copy",
                "slug": "mudra-studio",
                "owner_name": "Other",
                "owner_phone": "+919822233355"
            })),
            None,
        )
        .await
        .status,
        StatusCode::CONFLICT
    );

    // Owner signs in cleanly via OTP sent by self-serve signup.
    let owner = app.sign_in("+919822233344").await.1;

    // 2. Manual/test WABA setup works; oauth_code without configured Meta OAuth fails closed.
    let bad_oauth = app
        .call(
            Method::POST,
            "/onboarding/whatsapp",
            Some(json!({
                "phone_number_id": "555666777888",
                "display_phone": "+91 98222 33344",
                "waba_id": "111222333444",
                "oauth_code": "mock_code_123"
            })),
            Some(&owner),
        )
        .await;
    assert_eq!(bad_oauth.status, StatusCode::BAD_REQUEST);

    let wa = app
        .call(
            Method::POST,
            "/onboarding/whatsapp",
            Some(json!({
                "phone_number_id": "555666777888",
                "display_phone": "+91 98222 33344",
                "waba_id": "111222333444",
                "waba_token": "manual_waba_tok_123",
                "meta_page_id": "fb_page_mudra",
                "ig_account_id": "ig_mudra"
            })),
            Some(&owner),
        )
        .await;
    assert_eq!(wa.status, StatusCode::OK, "{:?}", wa.json);
    assert_eq!(wa.json["connected"], true);

    // 3. Test-mode SaaS subscription upgrade & tax profile.
    let b0 = app.call(Method::GET, "/billing", None, Some(&owner)).await;
    assert_eq!(b0.status, StatusCode::OK, "{:?}", b0.json);
    assert_eq!(b0.json["subscription"]["status"], "trialing");

    let upgraded = app
        .call(
            Method::POST,
            "/billing/subscribe",
            Some(json!({ "plan_code": "growth" })),
            Some(&owner),
        )
        .await;
    assert_eq!(upgraded.status, StatusCode::OK, "{:?}", upgraded.json);
    assert_eq!(upgraded.json["subscription"]["plan_code"], "growth");
    assert_eq!(upgraded.json["invoices"][0]["test_mode"], true);

    // Non-owner desk refused on billing/keys/webhooks.
    let b_resp = app
        .call(
            Method::POST,
            "/branches",
            Some(json!({ "name": "Main" })),
            Some(&owner),
        )
        .await;
    let branch_id = b_resp.json["id"].as_str().unwrap().to_string();
    app.call(
        Method::POST,
        "/staff",
        Some(json!({ "name": "Riya Desk", "phone": "+919822244455", "role": "front_desk", "branch_id": branch_id })),
        Some(&owner),
    )
    .await;
    let (_, desk) = app.sign_in("+919822244455").await;
    assert_eq!(
        app.call(
            Method::POST,
            "/billing/subscribe",
            Some(json!({ "plan_code": "pro" })),
            Some(&desk)
        )
        .await
        .status,
        StatusCode::FORBIDDEN
    );

    // 4. Lead capture: public lookup + public web form + honeypot + HMAC-signed Meta/Instagram lead webhook + conversion.
    let public_info = app
        .call(Method::GET, "/public/leads/mudra-studio", None, None)
        .await;
    assert_eq!(public_info.status, StatusCode::OK, "{:?}", public_info.json);
    assert_eq!(public_info.json["slug"], "mudra-studio");
    assert_eq!(public_info.json["studio_name"], "Mudra Studio");
    assert_eq!(
        app.call(Method::GET, "/public/leads/no-such-studio", None, None)
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        app.call(
            Method::POST,
            "/public/leads/mudra-studio",
            Some(json!({
                "name": "Bot Spam",
                "phone": "+919833344499",
                "website": "https://spam.example"
            })),
            None,
        )
        .await
        .status,
        StatusCode::BAD_REQUEST
    );

    let public_lead = app
        .call(
            Method::POST,
            "/public/leads/mudra-studio",
            Some(json!({
                "name": "Aarav Form",
                "phone": "+919833344455",
                "interested_style": "Bharatanatyam",
                "notes": "Website trial form"
            })),
            None,
        )
        .await;
    assert_eq!(
        public_lead.status,
        StatusCode::CREATED,
        "{:?}",
        public_lead.json
    );

    let meta_payload = json!({
        "entry": [{
            "id": "fb_page_mudra",
            "changes": [{
                "field": "leadgen",
                "value": {
                    "leadgen_id": "leadgen-777",
                    "page_id": "fb_page_mudra",
                    "full_name": "Tara Meta",
                    "phone_number": "+919833355566",
                    "campaign_name": "Kathak Trial Ad"
                }
            }]
        }]
    });
    let raw_bytes = serde_json::to_vec(&meta_payload).unwrap();
    let bad_req = axum::http::Request::builder()
        .method(Method::POST)
        .uri("/webhooks/leads")
        .header("content-type", "application/json")
        .header("x-hub-signature-256", "sha256=deadbeef")
        .body(axum::body::Body::from(raw_bytes.clone()))
        .unwrap();
    let bad_res = app.router.clone().oneshot(bad_req).await.unwrap();
    assert_eq!(bad_res.status(), StatusCode::UNAUTHORIZED);

    let good_sig = format!(
        "sha256={}",
        hmac_sha256_hex(hook_secret.as_bytes(), &raw_bytes)
    );
    let good_req = axum::http::Request::builder()
        .method(Method::POST)
        .uri("/webhooks/leads")
        .header("content-type", "application/json")
        .header("x-hub-signature-256", good_sig)
        .body(axum::body::Body::from(raw_bytes))
        .unwrap();
    let good_res = app.router.clone().oneshot(good_req).await.unwrap();
    assert_eq!(good_res.status(), StatusCode::OK);

    let leads_list = app.call(Method::GET, "/leads", None, Some(&desk)).await;
    assert_eq!(leads_list.status, StatusCode::OK);
    assert_eq!(leads_list.json.as_array().unwrap().len(), 2);
    let form_lead_id = public_lead.json["id"].as_str().unwrap();

    let conv = app
        .call(
            Method::POST,
            &format!("/leads/{form_lead_id}/convert"),
            Some(json!({ "branch_id": branch_id })),
            Some(&desk),
        )
        .await;
    assert_eq!(conv.status, StatusCode::OK, "{:?}", conv.json);
    assert_eq!(conv.json["status"], "converted");

    // 5. Accounting export & Google Sheets sync feed.
    let acct = app
        .call(
            Method::GET,
            "/reports/accounting?from=2026-01-01&to=2026-12-31&format=csv",
            None,
            Some(&owner),
        )
        .await;
    assert_eq!(acct.status, StatusCode::OK);
    let acct_body = acct.text_or_empty();
    assert!(
        acct_body.contains("entry_date") || acct_body.contains("category"),
        "{acct_body}"
    );

    let sheet = app
        .call(
            Method::POST,
            "/billing/subscribe",
            Some(json!({ "plan_code": "pro" })),
            Some(&owner),
        )
        .await;
    assert_eq!(sheet.status, StatusCode::OK, "{:?}", sheet.json);

    let sheet = app
        .call(
            Method::GET,
            "/integrations/sheets?dataset=leads",
            None,
            Some(&desk),
        )
        .await;
    assert_eq!(sheet.status, StatusCode::OK);

    // 6. Scoped Public API `/v1/*` authenticated by Bearer API key.
    let api_key = app
        .call(
            Method::POST,
            "/integrations/api-keys",
            Some(json!({ "name": "Zapier Sync", "scopes": ["students:read", "leads:write"] })),
            Some(&owner),
        )
        .await;
    assert_eq!(api_key.status, StatusCode::CREATED, "{:?}", api_key.json);
    let token = api_key.json["plaintext_token"]
        .as_str()
        .unwrap()
        .to_string();

    let v1_students_req = axum::http::Request::builder()
        .method(Method::GET)
        .uri("/v1/students")
        .header("authorization", format!("Bearer {token}"))
        .body(axum::body::Body::empty())
        .unwrap();
    let v1_students = app.router.clone().oneshot(v1_students_req).await.unwrap();
    assert_eq!(v1_students.status(), StatusCode::OK);

    // Missing `reports:read` scope refused with 403.
    let v1_denied_req = axum::http::Request::builder()
        .method(Method::GET)
        .uri("/v1/sheets/leads")
        .header("authorization", format!("Bearer {token}"))
        .body(axum::body::Body::empty())
        .unwrap();
    let v1_denied = app.router.clone().oneshot(v1_denied_req).await.unwrap();
    assert_eq!(v1_denied.status(), StatusCode::FORBIDDEN);

    // 7. Outgoing webhook subscription + local listener verifies HMAC delivery from worker.
    struct CapturedHook {
        event: String,
        sig: String,
        body: Vec<u8>,
    }
    type CapturedHooks = Arc<Mutex<Vec<CapturedHook>>>;
    let captured: CapturedHooks = Arc::new(Mutex::new(Vec::new()));
    let cap_clone = captured.clone();
    let hook_app = Router::new()
        .route(
            "/hook",
            post(
                |State(cap): State<CapturedHooks>, h: HeaderMap, body: Bytes| async move {
                    let sig = h
                        .get("x-ncrm-signature")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_string();
                    let event = h
                        .get("x-ncrm-event")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_string();
                    cap.lock().unwrap().push(CapturedHook {
                        event,
                        sig,
                        body: body.to_vec(),
                    });
                    StatusCode::OK
                },
            ),
        )
        .with_state(cap_clone);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, hook_app).await;
    });

    let webhook_secret = "whsec_studio_998877";
    let wh = app
        .call(
            Method::POST,
            "/integrations/webhooks",
            Some(json!({
                "url": format!("http://127.0.0.1:{}/hook", addr.port()),
                "events": ["lead.converted", "webhook.test"],
                "secret": webhook_secret
            })),
            Some(&owner),
        )
        .await;
    assert_eq!(wh.status, StatusCode::CREATED, "{:?}", wh.json);
    let wh_id = wh.json["id"].as_str().unwrap();

    let test_trig = app
        .call(
            Method::POST,
            &format!("/integrations/webhooks/{wh_id}/test"),
            Some(json!({})),
            Some(&owner),
        )
        .await;
    assert_eq!(test_trig.status, StatusCode::OK, "{:?}", test_trig.json);

    let key_bytes = ncrm_core::auth::AuthConfig::new(vec![9u8; 32])
        .unwrap()
        .encryption_key();
    let stats = ncrm_core::integrations::deliver_pending_webhooks(&pool, &key_bytes, true)
        .await
        .unwrap();
    assert!(stats.delivered >= 1, "{stats:?}");
    {
        let items = captured.lock().unwrap();
        assert!(!items.is_empty());
        let first = &items[0];
        assert!(!first.event.is_empty());
        let expected = format!(
            "sha256={}",
            hmac_sha256_hex(webhook_secret.as_bytes(), &first.body)
        );
        assert_eq!(first.sig, expected);
    }

    // 8. Role & key revocation refusals: front desk cannot manage keys, webhooks,
    // WhatsApp channels, or GST financial accounting exports; revoked keys get 401.
    assert_eq!(
        app.call(
            Method::POST,
            "/onboarding/whatsapp",
            Some(json!({ "phone_number_id": "999888777", "display_phone": "+91 99999 00000" })),
            Some(&desk),
        )
        .await
        .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.call(Method::GET, "/reports/accounting", None, Some(&desk))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    let key_id = api_key.json["id"].as_str().unwrap();
    assert_eq!(
        app.call(
            Method::DELETE,
            &format!("/integrations/api-keys/{key_id}"),
            None,
            Some(&desk),
        )
        .await
        .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.call(
            Method::DELETE,
            &format!("/integrations/api-keys/{key_id}"),
            None,
            Some(&owner),
        )
        .await
        .status,
        StatusCode::OK
    );
    let revoked_req = axum::http::Request::builder()
        .method(Method::GET)
        .uri("/v1/students")
        .header("authorization", format!("Bearer {token}"))
        .body(axum::body::Body::empty())
        .unwrap();
    assert_eq!(
        app.router
            .clone()
            .oneshot(revoked_req)
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn onboarding_signup_and_billing_webhook_guards(pool: PgPool) {
    let mut sec = common::test_security();
    sec.signup_requests_per_window = 2;
    let app = TestApp::with_state(pool, sec, |s| {
        s.billing_webhook_secret = Some("billing_whsec_test_12345".into());
    });

    for idx in 1..=2 {
        let r = app
            .call(
                Method::POST,
                "/onboarding/signup",
                Some(json!({
                    "studio_name": format!("Studio {idx}"),
                    "slug": format!("studio-{idx}"),
                    "owner_name": "Founder",
                    "owner_phone": format!("+91984440000{idx}")
                })),
                None,
            )
            .await;
        assert_eq!(r.status, StatusCode::CREATED);
    }
    let blocked = app
        .call(
            Method::POST,
            "/onboarding/signup",
            Some(json!({
                "studio_name": "Studio 3",
                "slug": "studio-3",
                "owner_name": "Founder",
                "owner_phone": "+919844400003"
            })),
            None,
        )
        .await;
    assert_eq!(blocked.status, StatusCode::TOO_MANY_REQUESTS);

    let payload = b"{\"event\":\"subscription.charged\"}";
    let bad = axum::http::Request::builder()
        .method(Method::POST)
        .uri("/webhooks/billing")
        .header("x-billing-signature", "sha256=bad")
        .body(axum::body::Body::from(payload.as_slice()))
        .unwrap();
    assert_eq!(
        app.router.clone().oneshot(bad).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    let good_sig = format!(
        "sha256={}",
        hmac_sha256_hex(b"billing_whsec_test_12345", payload)
    );
    let good = axum::http::Request::builder()
        .method(Method::POST)
        .uri("/webhooks/billing")
        .header("x-billing-signature", good_sig)
        .body(axum::body::Body::from(payload.as_slice()))
        .unwrap();
    assert_eq!(
        app.router.clone().oneshot(good).await.unwrap().status(),
        StatusCode::OK
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn self_serve_signup_can_be_closed_for_pilot(pool: PgPool) {
    let app = TestApp::with_state(pool.clone(), common::test_security(), |s| {
        s.allow_self_serve_signup = false;
    });

    let status_res = app
        .call(Method::GET, "/onboarding/signup", None, None)
        .await;
    assert_eq!(status_res.status, StatusCode::OK);
    assert_eq!(status_res.json["enabled"], false);

    let denied = app
        .call(
            Method::POST,
            "/onboarding/signup",
            Some(json!({
                "studio_name": "Closed Pilot",
                "slug": "closed-pilot",
                "owner_name": "Founder",
                "owner_phone": "+919844400099"
            })),
            None,
        )
        .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn meta_oauth_exchange_per_studio_token_sending_and_leadgen_hydration(pool: PgPool) {
    use axum::extract::Query;
    use axum::routing::get;
    use ncrm_core::db::TenantTx;
    use ncrm_core::messaging::{self, Incoming, NewTemplate};
    use ncrm_core::whatsapp::{InboundMedia, MetaOAuthConfig, WhatsApp, WhatsAppConfig};
    use std::collections::HashMap;

    #[derive(Clone, Default)]
    struct MockGraph {
        sent_auths: Arc<Mutex<Vec<(String, String)>>>,
        media_auths: Arc<Mutex<Vec<String>>>,
        lead_auths: Arc<Mutex<Vec<String>>>,
    }

    let state = MockGraph::default();
    let mock_router = Router::new()
        .route(
            "/oauth/access_token",
            get(|Query(q): Query<HashMap<String, String>>| async move {
                if q.get("client_id").map(String::as_str) != Some("meta_app_1")
                    || q.get("client_secret").map(String::as_str) != Some("meta_secret_1")
                {
                    return (
                        StatusCode::BAD_REQUEST,
                        axum::Json(json!({ "error": { "message": "bad app" } })),
                    );
                }
                match q.get("code").map(String::as_str) {
                    Some("good_code") => (
                        StatusCode::OK,
                        axum::Json(json!({ "access_token": "studio_custom_tok_42" })),
                    ),
                    _ => (
                        StatusCode::BAD_REQUEST,
                        axum::Json(json!({ "error": { "message": "invalid code" } })),
                    ),
                }
            }),
        )
        .route(
            "/{number_id}/messages",
            post(
                |State(g): State<MockGraph>,
                 axum::extract::Path(number_id): axum::extract::Path<String>,
                 headers: HeaderMap| async move {
                    let auth = headers
                        .get("authorization")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_string();
                    g.sent_auths.lock().unwrap().push((number_id, auth));
                    axum::Json(json!({ "messages": [{ "id": "wamid.out.1" }] }))
                },
            ),
        )
        .route(
            "/{id}",
            get(
                |State(g): State<MockGraph>,
                 axum::extract::Path(id): axum::extract::Path<String>,
                 headers: HeaderMap,
                 req_addr: axum::extract::OriginalUri| async move {
                    let auth = headers
                        .get("authorization")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_string();
                    if id == "media-custom-1" {
                        g.media_auths.lock().unwrap().push(auth);
                        let host = headers
                            .get("host")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("127.0.0.1");
                        return axum::Json(json!({
                            "url": format!("http://{host}/dl/media-custom-1"),
                            "mime_type": "image/png"
                        }));
                    }
                    if id == "leadgen-hydrate-99" {
                        g.lead_auths.lock().unwrap().push(auth);
                        return axum::Json(json!({
                            "id": "leadgen-hydrate-99",
                            "field_data": [
                                { "name": "full_name", "values": ["Neha Graph Lead"] },
                                { "name": "phone_number", "values": ["+919876501234"] },
                                { "name": "campaign_name", "values": ["Salsa Trial"] }
                            ]
                        }));
                    }
                    let _ = req_addr;
                    axum::Json(json!({}))
                },
            ),
        )
        .route(
            "/dl/media-custom-1",
            get(
                |State(g): State<MockGraph>, headers: HeaderMap| async move {
                    let auth = headers
                        .get("authorization")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_string();
                    g.media_auths.lock().unwrap().push(auth);
                    (
                        [(axum::http::header::CONTENT_TYPE, "image/png")],
                        b"pngbytes".as_slice(),
                    )
                },
            ),
        )
        .with_state(state.clone());

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{addr}");
    tokio::spawn(async move {
        axum::serve(listener, mock_router).await.unwrap();
    });

    let app_secret = "wa_app_secret_1234567890".to_string();
    let base_wa = base.clone();
    let wa_sender = ncrm_core::whatsapp::MessageSender::Cloud(WhatsApp::new(WhatsAppConfig {
        api_base: base_wa.clone(),
        token: "global_platform_tok".into(),
        phone_number_id: "1000000001".into(),
        otp_template: "ncrm_sign_in_code".into(),
        template_lang: "en".into(),
    }));
    let wh_cfg = Arc::new(WebhookConfig {
        verify_token: "verify_token_123456".into(),
        app_secret: app_secret.clone(),
    });
    let wa_sender_state = wa_sender.clone();
    let wh_cfg_state = wh_cfg.clone();
    let app = TestApp::with_state(pool.clone(), common::test_security(), |s| {
        s.messages = wa_sender_state;
        s.webhook = Some(wh_cfg_state);
        s.meta_oauth = Some(MetaOAuthConfig {
            app_id: "meta_app_1".into(),
            app_secret: "meta_secret_1".into(),
            api_base: base_wa.clone(),
        });
    });
    let key = ncrm_core::auth::AuthConfig::new(vec![9u8; 32])
        .unwrap()
        .encryption_key();

    // Provision Studio A (uses OAuth exchanged custom token) & Studio B (uses global fallback token).
    let (org_a, owner_a) = ncrm_core::orgs::provision(
        &pool,
        ncrm_core::orgs::ProvisionStudio {
            name: "Alpha Dance".into(),
            slug: "alpha-dance".into(),
            owner_phone: "+919855500001".into(),
            owner_name: "Alpha Owner".into(),
            timezone: Some("Asia/Kolkata".into()),
        },
    )
    .await
    .unwrap();
    let (org_b, owner_b) = ncrm_core::orgs::provision(
        &pool,
        ncrm_core::orgs::ProvisionStudio {
            name: "Beta Dance".into(),
            slug: "beta-dance".into(),
            owner_phone: "+919855500002".into(),
            owner_name: "Beta Owner".into(),
            timezone: Some("Asia/Kolkata".into()),
        },
    )
    .await
    .unwrap();

    let (_, alpha_cookie) = app.sign_in("+919855500001").await;

    // 1. OAuth dialog URL rejects foreign redirect_uri and accepts allowed origin.
    assert_eq!(
        app.call(
            Method::GET,
            "/onboarding/whatsapp/auth-url?redirect_uri=https://evil.example/studio",
            None,
            Some(&alpha_cookie),
        )
        .await
        .status,
        StatusCode::BAD_REQUEST
    );
    let auth_url = app
        .call(
            Method::GET,
            &format!(
                "/onboarding/whatsapp/auth-url?redirect_uri={}/studio",
                common::DASHBOARD
            ),
            None,
            Some(&alpha_cookie),
        )
        .await;
    assert_eq!(auth_url.status, StatusCode::OK, "{:?}", auth_url.json);
    assert_eq!(auth_url.json["configured"], true);
    assert!(auth_url.json["auth_url"]
        .as_str()
        .unwrap()
        .contains("meta_app_1"));

    // 2. Bad oauth_code refused cleanly; good_code exchanges & seals per-studio token.
    assert_eq!(
        app.call(
            Method::POST,
            "/onboarding/whatsapp",
            Some(json!({
                "phone_number_id": "222333444555",
                "display_phone": "+91 98555 00001",
                "oauth_code": "bad_code"
            })),
            Some(&alpha_cookie),
        )
        .await
        .status,
        StatusCode::BAD_REQUEST
    );
    let good_conn = app
        .call(
            Method::POST,
            "/onboarding/whatsapp",
            Some(json!({
                "phone_number_id": "222333444555",
                "display_phone": "+91 98555 00001",
                "waba_id": "999888777",
                "oauth_code": "good_code",
                "meta_page_id": "page_alpha_1"
            })),
            Some(&alpha_cookie),
        )
        .await;
    assert_eq!(good_conn.status, StatusCode::OK, "{:?}", good_conn.json);

    // Connect Studio B without a custom WABA token (falls back to global_platform_tok).
    ncrm_core::orgs::connect_whatsapp(
        &pool,
        &key,
        ncrm_core::access::Actor {
            staff_id: owner_b.id,
            role: ncrm_core::staff::StaffRole::Owner,
        },
        org_b.id,
        ncrm_core::orgs::ConnectWhatsApp {
            phone_number_id: "333444555666".into(),
            display_phone: "+91 98555 00002".into(),
            waba_id: None,
            waba_token: None,
            meta_page_id: None,
            ig_account_id: None,
        },
    )
    .await
    .unwrap();

    // 3. Outbound sending uses Studio A's custom decrypted token and Studio B's global token.
    let mut tx_a = TenantTx::begin(&pool, org_a.id).await.unwrap();
    let tpl_a = messaging::create_template(
        &mut tx_a,
        ncrm_core::access::Actor {
            staff_id: owner_a.id,
            role: ncrm_core::staff::StaffRole::Owner,
        },
        NewTemplate {
            name: "hi_a".into(),
            language: "en".into(),
            category: "utility".into(),
            body: "Hello {{1}}".into(),
        },
    )
    .await
    .unwrap();
    let rec_a = messaging::receive_incoming(
        &mut tx_a,
        &Incoming {
            from: "+919899900001".into(),
            wa_message_id: "wamid.in.a1".into(),
            text: "photo".into(),
            profile_name: Some("Parent A".into()),
        },
        Some(&InboundMedia {
            wa_media_id: "media-custom-1".into(),
            mime_type: Some("image/png".into()),
            filename: Some("proof.png".into()),
        }),
    )
    .await
    .unwrap();
    tx_a.commit().await.unwrap();

    app.call(
        Method::POST,
        "/inbox/start",
        Some(json!({
            "phone": "+919899900002",
            "template_id": tpl_a.id,
            "params": ["Parent"]
        })),
        Some(&alpha_cookie),
    )
    .await;

    let (_, beta_cookie) = app.sign_in("+919855500002").await;
    let mut tx_b = TenantTx::begin(&pool, org_b.id).await.unwrap();
    let tpl_b = messaging::create_template(
        &mut tx_b,
        ncrm_core::access::Actor {
            staff_id: owner_b.id,
            role: ncrm_core::staff::StaffRole::Owner,
        },
        NewTemplate {
            name: "hi_b".into(),
            language: "en".into(),
            category: "utility".into(),
            body: "Hi {{1}}".into(),
        },
    )
    .await
    .unwrap();
    tx_b.commit().await.unwrap();
    app.call(
        Method::POST,
        "/inbox/start",
        Some(json!({
            "phone": "+919899900003",
            "template_id": tpl_b.id,
            "params": ["ParentB"]
        })),
        Some(&beta_cookie),
    )
    .await;

    // Both explicit worker flush and background `send_soon` may race to claim queued rows.
    for _ in 0..40 {
        ncrm_core::jobs::send_messages_with_key(&pool, &wa_sender, Some(&key))
            .await
            .unwrap();
        let snap = state.sent_auths.lock().unwrap().clone();
        if snap.iter().any(|(n, _)| n == "222333444555")
            && snap.iter().any(|(n, _)| n == "333444555666")
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }

    let sent_auths = state.sent_auths.lock().unwrap().clone();
    assert!(
        sent_auths
            .iter()
            .any(|(num, auth)| num == "222333444555" && auth == "Bearer studio_custom_tok_42"),
        "expected Studio A to use its own WABA token, got {sent_auths:?}"
    );
    assert!(
        sent_auths
            .iter()
            .any(|(num, auth)| num == "333444555666" && auth == "Bearer global_platform_tok"),
        "expected Studio B to fall back to platform token, got {sent_auths:?}"
    );

    // 4. Authenticated media download uses Studio A's custom WABA token.
    let mut tx_a2 = TenantTx::begin(&pool, org_a.id).await.unwrap();
    let msg_id: uuid::Uuid = sqlx::query_scalar(
        "SELECT id FROM messages WHERE conversation_id = $1 AND media_id IS NOT NULL",
    )
    .bind(rec_a.conversation_id)
    .fetch_one(tx_a2.conn())
    .await
    .unwrap();
    tx_a2.commit().await.unwrap();
    let media_res = app
        .call(
            Method::GET,
            &format!("/inbox/media/{msg_id}"),
            None,
            Some(&alpha_cookie),
        )
        .await;
    assert_eq!(media_res.status, StatusCode::OK);
    let media_auths = state.media_auths.lock().unwrap().clone();
    assert!(
        media_auths.len() == 2
            && media_auths
                .iter()
                .all(|a| a == "Bearer studio_custom_tok_42"),
        "expected media proxy to use Studio A token, got {media_auths:?}"
    );

    // 5. Native Meta leadgen webhook (leadgen_id only, no inline phone_number) hydrates via Graph API.
    let leadgen_payload = json!({
        "entry": [{
            "id": "page_alpha_1",
            "changes": [{
                "field": "leadgen",
                "value": {
                    "leadgen_id": "leadgen-hydrate-99",
                    "page_id": "page_alpha_1"
                }
            }]
        }]
    });
    let raw_bytes = serde_json::to_vec(&leadgen_payload).unwrap();
    let wh_sig = wh_cfg.sign(&raw_bytes);
    let wh_req = axum::http::Request::builder()
        .method(Method::POST)
        .uri("/webhooks/leads")
        .header("x-hub-signature-256", wh_sig)
        .body(axum::body::Body::from(raw_bytes))
        .unwrap();
    assert_eq!(
        app.router.clone().oneshot(wh_req).await.unwrap().status(),
        StatusCode::OK
    );

    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    let leads_list = app
        .call(Method::GET, "/leads", None, Some(&alpha_cookie))
        .await;
    assert!(
        leads_list.json.as_array().unwrap().iter().any(
            |l| l["name"] == "Neha Graph Lead" && l["external_lead_id"] == "leadgen-hydrate-99"
        ),
        "expected Graph-hydrated lead, got {:?}",
        leads_list.json
    );
    let lead_auths = state.lead_auths.lock().unwrap().clone();
    assert_eq!(lead_auths, vec!["Bearer studio_custom_tok_42"]);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn live_saas_billing_checkout_webhooks_invoices_and_wallet_topups(pool: PgPool) {
    use ncrm_core::billing::PlatformBillingConfig;

    #[derive(Clone, Default)]
    struct MockRzp {
        sub_calls: Arc<Mutex<Vec<serde_json::Value>>>,
        cancel_calls: Arc<Mutex<Vec<String>>>,
        link_calls: Arc<Mutex<Vec<serde_json::Value>>>,
    }

    let rzp = MockRzp::default();
    let mock_router = Router::new()
        .route(
            "/subscriptions",
            post(
                |State(r): State<MockRzp>, axum::Json(body): axum::Json<serde_json::Value>| async move {
                    r.sub_calls.lock().unwrap().push(body);
                    axum::Json(json!({
                        "id": "sub_rzp_live_123",
                        "short_url": "https://rzp.io/i/sub_live_123"
                    }))
                },
            ),
        )
        .route(
            "/subscriptions/{id}/cancel",
            post(
                |State(r): State<MockRzp>, axum::extract::Path(id): axum::extract::Path<String>| async move {
                    r.cancel_calls.lock().unwrap().push(id);
                    axum::Json(json!({ "status": "active", "cancel_at_cycle_end": true }))
                },
            ),
        )
        .route(
            "/payment_links",
            post(
                |State(r): State<MockRzp>, axum::Json(body): axum::Json<serde_json::Value>| async move {
                    r.link_calls.lock().unwrap().push(body);
                    axum::Json(json!({
                        "id": "plink_wallet_1000",
                        "short_url": "https://rzp.io/i/wallet_1000"
                    }))
                },
            ),
        )
        .with_state(rzp.clone());

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let rzp_base = format!("http://{addr}");
    tokio::spawn(async move {
        axum::serve(listener, mock_router).await.unwrap();
    });

    let wh_secret = "billing_live_secret_12345";
    let app = TestApp::with_state(pool.clone(), common::test_security(), |s| {
        s.billing_webhook_secret = Some(wh_secret.into());
        s.platform_billing = Some(PlatformBillingConfig {
            api_base: rzp_base.clone(),
            key_id: "rzp_live_key_1".into(),
            key_secret: "rzp_live_sec_1".into(),
            starter_plan_id: "plan_starter_1".into(),
            growth_plan_id: "plan_growth_1".into(),
            pro_plan_id: "plan_pro_1".into(),
        });
    });

    let (org_a, _) = ncrm_core::orgs::provision(
        &pool,
        ncrm_core::orgs::ProvisionStudio {
            name: "Live Studio A".into(),
            slug: "live-studio-a".into(),
            owner_phone: "+919866600001".into(),
            owner_name: "Founder A".into(),
            timezone: Some("Asia/Kolkata".into()),
        },
    )
    .await
    .unwrap();
    let (_, _) = ncrm_core::orgs::provision(
        &pool,
        ncrm_core::orgs::ProvisionStudio {
            name: "Live Studio B".into(),
            slug: "live-studio-b".into(),
            owner_phone: "+919866600002".into(),
            owner_name: "Founder B".into(),
            timezone: Some("Asia/Kolkata".into()),
        },
    )
    .await
    .unwrap();

    let (_, owner_a) = app.sign_in("+919866600001").await;
    let (_, owner_b) = app.sign_in("+919866600002").await;

    // 1. Test-mode free upgrade & direct free wallet top-up are blocked in live billing mode.
    assert_eq!(
        app.call(
            Method::POST,
            "/billing/subscribe",
            Some(json!({ "plan_code": "growth" })),
            Some(&owner_a),
        )
        .await
        .status,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        app.call(
            Method::POST,
            "/messaging/wallet/top-up",
            Some(json!({ "credits": 500 })),
            Some(&owner_a),
        )
        .await
        .status,
        StatusCode::BAD_REQUEST
    );

    // 2. Live subscription checkout creates Gateway subscription & returns checkout URL without marking active yet.
    app.call(
        Method::PUT,
        "/billing/tax",
        Some(json!({ "gstin": "29ABCDE1234F1Z5", "gst_rate_bps": 1800 })),
        Some(&owner_a),
    )
    .await;

    let checkout = app
        .call(
            Method::POST,
            "/billing/checkout",
            Some(json!({ "plan_code": "growth" })),
            Some(&owner_a),
        )
        .await;
    assert_eq!(checkout.status, StatusCode::OK, "{:?}", checkout.json);
    assert_eq!(
        checkout.json["checkout_url"],
        "https://rzp.io/i/sub_live_123"
    );
    assert_eq!(checkout.json["summary"]["live_mode"], true);
    assert_eq!(
        checkout.json["summary"]["subscription"]["status"],
        "trialing"
    );
    assert_eq!(
        checkout.json["summary"]["subscription"]["gateway_subscription_id"],
        "sub_rzp_live_123"
    );

    // 3. Signed subscription.charged webhook activates subscription and mints a live GST invoice once.
    let sub_event = json!({
        "event": "subscription.charged",
        "payload": {
            "subscription": {
                "entity": {
                    "id": "sub_rzp_live_123",
                    "plan_id": "plan_growth_1",
                    "current_start": 1_764_633_600,
                    "current_end": 1_767_225_600,
                    "notes": { "org_id": org_a.id.to_string(), "plan_code": "growth" }
                }
            },
            "payment": {
                "entity": {
                    "id": "pay_rzp_live_9001",
                    "amount": 249_900
                }
            }
        }
    });
    let raw_sub = serde_json::to_vec(&sub_event).unwrap();
    let sig_sub = hmac_sha256_hex(wh_secret.as_bytes(), &raw_sub);
    for _ in 0..2 {
        let req = axum::http::Request::builder()
            .method(Method::POST)
            .uri("/webhooks/billing")
            .header("x-razorpay-signature", &sig_sub)
            .header("x-razorpay-event-id", "evt_sub_charged_1")
            .body(axum::body::Body::from(raw_sub.clone()))
            .unwrap();
        assert_eq!(
            app.router.clone().oneshot(req).await.unwrap().status(),
            StatusCode::OK
        );
    }

    let after_charge = app
        .call(Method::GET, "/billing", None, Some(&owner_a))
        .await;
    assert_eq!(after_charge.json["subscription"]["status"], "active");
    assert_eq!(after_charge.json["subscription"]["plan_code"], "growth");
    let invoices = after_charge.json["invoices"].as_array().unwrap();
    assert_eq!(invoices.len(), 1, "replay must not duplicate invoice");
    assert_eq!(invoices[0]["test_mode"], false);
    assert_eq!(invoices[0]["gateway_payment_id"], "pay_rzp_live_9001");
    let inv_id = invoices[0]["id"].as_str().unwrap().to_string();

    // Cross-studio invoice access returns 404; own studio returns GST invoice details.
    assert_eq!(
        app.call(
            Method::GET,
            &format!("/billing/invoices/{inv_id}"),
            None,
            Some(&owner_b)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );
    let inv_detail = app
        .call(
            Method::GET,
            &format!("/billing/invoices/{inv_id}"),
            None,
            Some(&owner_a),
        )
        .await;
    assert_eq!(inv_detail.status, StatusCode::OK);
    assert_eq!(inv_detail.json["studio_name"], "Live Studio A");
    assert_eq!(inv_detail.json["gstin"], "29ABCDE1234F1Z5");

    // 4. Paid wallet top-up checkout credits wallet once upon webhook settlement.
    let w0 = app
        .call(Method::GET, "/messaging/wallet", None, Some(&owner_a))
        .await;
    let initial_credits = w0.json["credits_balance"].as_i64().unwrap();
    assert_eq!(w0.json["live_billing"], true);

    let wallet_checkout = app
        .call(
            Method::POST,
            "/messaging/wallet/checkout",
            Some(json!({ "pack_code": "pack_1000" })),
            Some(&owner_a),
        )
        .await;
    assert_eq!(
        wallet_checkout.status,
        StatusCode::OK,
        "{:?}",
        wallet_checkout.json
    );
    assert_eq!(
        wallet_checkout.json["checkout_url"],
        "https://rzp.io/i/wallet_1000"
    );

    let wallet_event = json!({
        "event": "payment_link.paid",
        "payload": {
            "payment_link": {
                "entity": {
                    "id": "plink_wallet_1000",
                    "amount_paid": 106_200,
                    "notes": { "org_id": org_a.id.to_string(), "kind": "wallet_topup" }
                }
            },
            "payment": {
                "entity": {
                    "id": "pay_wallet_55"
                }
            }
        }
    });
    let raw_w = serde_json::to_vec(&wallet_event).unwrap();
    let sig_w = hmac_sha256_hex(wh_secret.as_bytes(), &raw_w);
    for _ in 0..2 {
        let req = axum::http::Request::builder()
            .method(Method::POST)
            .uri("/webhooks/billing")
            .header("x-razorpay-signature", &sig_w)
            .header("x-razorpay-event-id", "evt_wallet_paid_1")
            .body(axum::body::Body::from(raw_w.clone()))
            .unwrap();
        assert_eq!(
            app.router.clone().oneshot(req).await.unwrap().status(),
            StatusCode::OK
        );
    }

    let w1 = app
        .call(Method::GET, "/messaging/wallet", None, Some(&owner_a))
        .await;
    assert_eq!(w1.json["credits_balance"], initial_credits + 1000);

    // 5. Cancel calls Razorpay cancel endpoint and sets cancel_at_period_end; halted webhook marks past_due.
    let cancel_res = app
        .call(
            Method::POST,
            "/billing/cancel",
            Some(json!({})),
            Some(&owner_a),
        )
        .await;
    assert_eq!(cancel_res.status, StatusCode::OK);
    assert_eq!(
        cancel_res.json["subscription"]["cancel_at_period_end"],
        true
    );
    assert_eq!(
        rzp.cancel_calls.lock().unwrap().as_slice(),
        ["sub_rzp_live_123"]
    );

    let halted_event = json!({
        "event": "subscription.halted",
        "payload": {
            "subscription": {
                "entity": {
                    "id": "sub_rzp_live_123"
                }
            }
        }
    });
    let raw_h = serde_json::to_vec(&halted_event).unwrap();
    let sig_h = hmac_sha256_hex(wh_secret.as_bytes(), &raw_h);
    let h_req = axum::http::Request::builder()
        .method(Method::POST)
        .uri("/webhooks/billing")
        .header("x-razorpay-signature", &sig_h)
        .header("x-razorpay-event-id", "evt_sub_halted_1")
        .body(axum::body::Body::from(raw_h))
        .unwrap();
    assert_eq!(
        app.router.clone().oneshot(h_req).await.unwrap().status(),
        StatusCode::OK
    );
    let after_halted = app
        .call(Method::GET, "/billing", None, Some(&owner_a))
        .await;
    assert_eq!(after_halted.json["subscription"]["status"], "past_due");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn plan_quotas_feature_gates_and_expired_trial_enforcement(pool: PgPool) {
    let app = TestApp::new(pool.clone());
    let signup = app
        .call(
            Method::POST,
            "/onboarding/signup",
            Some(json!({
                "studio_name": "Kala Academy",
                "slug": "kala-academy",
                "owner_name": "Meera",
                "owner_phone": "+919855500001"
            })),
            None,
        )
        .await;
    assert_eq!(signup.status, StatusCode::CREATED, "{:?}", signup.json);
    let org_id: uuid::Uuid = signup.json["studio"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let code = app.code_for("+919855500001").await;
    let verified = app
        .call(
            Method::POST,
            "/auth/verify",
            Some(json!({ "phone": "+919855500001", "code": code })),
            None,
        )
        .await;
    assert_eq!(verified.status, StatusCode::OK, "{:?}", verified.json);
    let owner = verified
        .set_cookie
        .as_deref()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    let me = app.call(Method::GET, "/auth/me", None, Some(&owner)).await;
    assert_eq!(me.status, StatusCode::OK);
    assert_eq!(me.json["studio"]["plan_code"], "trial");
    assert_eq!(me.json["studio"]["subscription_active"], true);

    // Subscribe Starter: 1 branch, 100 students, no AI bot, Razorpay, Reminders, or Integrations.
    let sub_starter = app
        .call(
            Method::POST,
            "/billing/subscribe",
            Some(json!({ "plan_code": "starter" })),
            Some(&owner),
        )
        .await;
    assert_eq!(sub_starter.status, StatusCode::OK);

    let b1 = app
        .call(
            Method::POST,
            "/branches",
            Some(json!({ "name": "Koramangala" })),
            Some(&owner),
        )
        .await;
    assert_eq!(b1.status, StatusCode::CREATED);

    let b2 = app
        .call(
            Method::POST,
            "/branches",
            Some(json!({ "name": "Indiranagar" })),
            Some(&owner),
        )
        .await;
    assert_eq!(b2.status, StatusCode::PAYMENT_REQUIRED, "{:?}", b2.json);
    assert_eq!(b2.error_code(), "payment_required");

    // Starter feature refusals (402 payment_required).
    for (method, path, body) in [
        (
            Method::PUT,
            "/messaging/settings",
            json!({ "bot_mode": "ai" }),
        ),
        (
            Method::PUT,
            "/messaging/ai",
            json!({ "provider": "anthropic", "model": "claude-haiku-4-5", "api_key": "sk-test" }),
        ),
        (
            Method::PUT,
            "/fees/razorpay",
            json!({ "key_id": "rzp_test_1", "key_secret": "sec_1", "webhook_secret": "whsec_1" }),
        ),
        (
            Method::PUT,
            "/fees/reminders",
            json!({ "enabled": true, "upcoming_days": 3, "overdue_days": 3, "escalate_days": 10 }),
        ),
        (
            Method::POST,
            "/integrations/api-keys",
            json!({ "name": "ERP", "scopes": ["students:read"] }),
        ),
        (
            Method::POST,
            "/integrations/webhooks",
            json!({ "url": "https://example.com/hook", "events": ["lead.created"], "secret": "whsec_123456" }),
        ),
    ] {
        let res = app.call(method, path, Some(body), Some(&owner)).await;
        assert_eq!(
            res.status,
            StatusCode::PAYMENT_REQUIRED,
            "starter should refuse {path}: {:?}",
            res.json
        );
        assert_eq!(res.error_code(), "payment_required");
    }

    // Upgrade to Growth: up to 3 branches, unlocks AI bot/Razorpay/reminders, still blocks Integrations.
    app.call(
        Method::POST,
        "/billing/subscribe",
        Some(json!({ "plan_code": "growth" })),
        Some(&owner),
    )
    .await;
    assert_eq!(
        app.call(
            Method::POST,
            "/branches",
            Some(json!({ "name": "Indiranagar" })),
            Some(&owner),
        )
        .await
        .status,
        StatusCode::CREATED
    );
    assert_eq!(
        app.call(
            Method::POST,
            "/branches",
            Some(json!({ "name": "Jayanagar" })),
            Some(&owner),
        )
        .await
        .status,
        StatusCode::CREATED
    );
    assert_eq!(
        app.call(
            Method::POST,
            "/branches",
            Some(json!({ "name": "Whitefield" })),
            Some(&owner),
        )
        .await
        .status,
        StatusCode::PAYMENT_REQUIRED
    );
    assert_eq!(
        app.call(
            Method::PUT,
            "/messaging/settings",
            Some(json!({ "bot_mode": "ai" })),
            Some(&owner),
        )
        .await
        .status,
        StatusCode::OK
    );
    assert_eq!(
        app.call(
            Method::POST,
            "/integrations/api-keys",
            Some(json!({ "name": "ERP", "scopes": ["students:read"] })),
            Some(&owner),
        )
        .await
        .status,
        StatusCode::PAYMENT_REQUIRED
    );

    // Upgrade to Pro: unlocks 4th branch + Integrations & /v1/*.
    app.call(
        Method::POST,
        "/billing/subscribe",
        Some(json!({ "plan_code": "pro" })),
        Some(&owner),
    )
    .await;
    assert_eq!(
        app.call(
            Method::POST,
            "/branches",
            Some(json!({ "name": "Whitefield" })),
            Some(&owner),
        )
        .await
        .status,
        StatusCode::CREATED
    );
    let issued_key = app
        .call(
            Method::POST,
            "/integrations/api-keys",
            Some(json!({ "name": "ERP", "scopes": ["students:read"] })),
            Some(&owner),
        )
        .await;
    assert_eq!(issued_key.status, StatusCode::CREATED);
    let bearer = issued_key.json["plaintext_token"]
        .as_str()
        .unwrap()
        .to_string();

    // Expire trial/subscription -> GET + /billing/* succeed, workspace writes & /v1/* fail 402!
    sqlx::query(
        "UPDATE subscriptions
            SET plan_code = 'trial', status = 'trialing',
                current_period_end = now() - interval '2 hours'
          WHERE org_id = $1",
    )
    .bind(org_id)
    .execute(&pool)
    .await
    .unwrap();

    let me_expired = app.call(Method::GET, "/auth/me", None, Some(&owner)).await;
    assert_eq!(me_expired.json["studio"]["subscription_active"], false);

    assert_eq!(
        app.call(Method::GET, "/students", None, Some(&owner))
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        app.call(Method::GET, "/billing", None, Some(&owner))
            .await
            .status,
        StatusCode::OK
    );

    for (method, path, body) in [
        (
            Method::POST,
            "/students",
            json!({
                "name": "Blocked Student",
                "contacts": [{ "name": "Blocked", "phone": "+919855500099", "relation": "self", "is_primary": true }]
            }),
        ),
        (
            Method::POST,
            "/leads",
            json!({ "name": "Blocked Lead", "phone": "+919855500088" }),
        ),
    ] {
        let blocked = app.call(method, path, Some(body), Some(&owner)).await;
        assert_eq!(
            blocked.status,
            StatusCode::PAYMENT_REQUIRED,
            "expired trial must block {path}"
        );
        assert_eq!(blocked.error_code(), "payment_required");
    }

    let v1_req = axum::http::Request::builder()
        .method(Method::GET)
        .uri("/v1/students")
        .header("authorization", format!("Bearer {bearer}"))
        .body(axum::body::Body::empty())
        .unwrap();
    assert_eq!(
        app.router.clone().oneshot(v1_req).await.unwrap().status(),
        StatusCode::PAYMENT_REQUIRED
    );

    // Recovery via billing route succeeds even while expired!
    let recovered = app
        .call(
            Method::POST,
            "/billing/subscribe",
            Some(json!({ "plan_code": "starter" })),
            Some(&owner),
        )
        .await;
    assert_eq!(recovered.status, StatusCode::OK, "{:?}", recovered.json);

    assert_eq!(
        app.call(
            Method::POST,
            "/students",
            Some(json!({
                "name": "Restored Student",
                "contacts": [{ "name": "Restored", "phone": "+919855500099", "relation": "self", "is_primary": true }]
            })),
            Some(&owner),
        )
        .await
        .status,
        StatusCode::CREATED
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn concurrent_webhook_workers_and_failed_delivery_visibility(pool: PgPool) {
    let app = TestApp::with_state(pool.clone(), common::test_security(), |s| {
        s.allow_loopback_webhooks = true;
    });
    let org = common::studio(&pool, "failures-studio").await;
    let owner_phone = "+919866600001";
    common::hire(&pool, &org, owner_phone, ncrm_core::staff::StaffRole::Owner).await;
    let (_, owner) = app.sign_in(owner_phone).await;

    // Upgrade to Studio Pro for outbound webhooks.
    app.call(
        Method::POST,
        "/billing/subscribe",
        Some(json!({ "plan_code": "pro" })),
        Some(&owner),
    )
    .await;

    // Mock webhook receiver: initially returns 500, can flip to 200 OK.
    let allow_ok = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let deliveries = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let allow_flag = allow_ok.clone();
    let hit_count = deliveries.clone();
    let hook_app = Router::new().route(
        "/hook",
        post(move || {
            let allow_flag = allow_flag.clone();
            let hit_count = hit_count.clone();
            async move {
                hit_count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if allow_flag.load(std::sync::atomic::Ordering::SeqCst) {
                    StatusCode::OK
                } else {
                    StatusCode::INTERNAL_SERVER_ERROR
                }
            }
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, hook_app).await;
    });

    let wh = app
        .call(
            Method::POST,
            "/integrations/webhooks",
            Some(json!({
                "url": format!("http://127.0.0.1:{}/hook", addr.port()),
                "events": ["webhook.test"],
                "secret": "whsec_failures_12345"
            })),
            Some(&owner),
        )
        .await;
    assert_eq!(wh.status, StatusCode::CREATED, "{:?}", wh.json);
    let wh_id = wh.json["id"].as_str().unwrap().to_string();

    // Queue a test delivery and simulate terminal failure (attempts = 5, status = 'failed').
    let trig = app
        .call(
            Method::POST,
            &format!("/integrations/webhooks/{wh_id}/test"),
            Some(json!({})),
            Some(&owner),
        )
        .await;
    assert_eq!(trig.status, StatusCode::OK);
    let delivery_id: uuid::Uuid = trig.json["delivery_id"].as_str().unwrap().parse().unwrap();

    sqlx::query(
        "UPDATE webhook_deliveries
            SET status = 'failed', attempts = 5, last_status_code = 500
          WHERE org_id = $1 AND id = $2",
    )
    .bind(org.id)
    .bind(delivery_id)
    .execute(&pool)
    .await
    .unwrap();

    // Failed webhook delivery count surfaces on `/integrations/webhooks` & `/integrations/webhooks/failures`.
    let hooks = app
        .call(Method::GET, "/integrations/webhooks", None, Some(&owner))
        .await;
    assert_eq!(hooks.status, StatusCode::OK);
    assert_eq!(hooks.json[0]["failed_deliveries"], 1);

    let failures = app
        .call(
            Method::GET,
            "/integrations/webhooks/failures",
            None,
            Some(&owner),
        )
        .await;
    assert_eq!(failures.status, StatusCode::OK, "{:?}", failures.json);
    assert_eq!(failures.json.as_array().unwrap().len(), 1);
    assert_eq!(failures.json[0]["last_status_code"], 500);
    assert_eq!(failures.json[0]["attempts"], 5);

    // Flip receiver healthy, retry the failed delivery, and run two concurrent webhook workers -> delivered once!
    allow_ok.store(true, std::sync::atomic::Ordering::SeqCst);
    let retry = app
        .call(
            Method::POST,
            &format!("/integrations/webhooks/deliveries/{delivery_id}/retry"),
            Some(json!({})),
            Some(&owner),
        )
        .await;
    assert_eq!(retry.status, StatusCode::OK, "{:?}", retry.json);

    let key_bytes = ncrm_core::auth::AuthConfig::new(vec![9u8; 32])
        .unwrap()
        .encryption_key();
    let (s1, s2) = tokio::join!(
        ncrm_core::integrations::deliver_pending_webhooks(&pool, &key_bytes, true),
        ncrm_core::integrations::deliver_pending_webhooks(&pool, &key_bytes, true)
    );
    let total_delivered = s1.unwrap().delivered + s2.unwrap().delivered;
    assert_eq!(total_delivered, 1);
    assert_eq!(deliveries.load(std::sync::atomic::Ordering::SeqCst), 1);

    let failures_after = app
        .call(
            Method::GET,
            "/integrations/webhooks/failures",
            None,
            Some(&owner),
        )
        .await;
    assert_eq!(failures_after.json.as_array().unwrap().len(), 0);

    // Failed outbound WhatsApp message surfaces on `/inbox` (`failed_messages`) and `/inbox/{id}` (`error_code`).
    let mut tx = ncrm_core::db::TenantTx::begin(&pool, org.id).await.unwrap();
    let rec = ncrm_core::messaging::receive(
        &mut tx,
        &ncrm_core::messaging::Incoming {
            from: "+919866600002".into(),
            wa_message_id: "wamid.failvis.1".into(),
            text: "Hello".into(),
            profile_name: Some("Parent".into()),
        },
    )
    .await
    .unwrap();
    let failed_msg_id: uuid::Uuid = sqlx::query_scalar(
        "INSERT INTO messages (org_id, conversation_id, direction, author, body, status, error_code)
         VALUES ($1, $2, 'out', 'bot', 'Payment link', 'failed', 131026)
         RETURNING id",
    )
    .bind(org.id)
    .bind(rec.conversation_id)
    .fetch_one(tx.conn())
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let _ = failed_msg_id;

    let inbox = app.call(Method::GET, "/inbox", None, Some(&owner)).await;
    assert_eq!(inbox.status, StatusCode::OK);
    assert_eq!(inbox.json[0]["failed_messages"], 1, "{:?}", inbox.json);

    let thread = app
        .call(
            Method::GET,
            &format!("/inbox/{}", rec.conversation_id),
            None,
            Some(&owner),
        )
        .await;
    assert_eq!(thread.status, StatusCode::OK);
    let failed_msg = thread.json["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["status"] == "failed")
        .expect("failed message present");
    assert_eq!(failed_msg["error_code"], 131026);
}

trait ReplyExt {
    fn text_or_empty(&self) -> String;
}
impl ReplyExt for Reply {
    fn text_or_empty(&self) -> String {
        self.json.as_str().unwrap_or("").to_string()
    }
}
