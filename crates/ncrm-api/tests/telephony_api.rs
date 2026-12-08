mod common;

use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{header, Method, Request, StatusCode};
use axum::routing::post;
use axum::{Json, Router};
use common::{hire, studio, test_security, TestApp};
use ncrm_core::db::MIGRATOR;
use ncrm_core::staff::StaffRole;
use ncrm_core::whatsapp::WebhookConfig;
use serde_json::json;
use sqlx::PgPool;
use tower::ServiceExt;

const OWNER: &str = "+919800005001";
const DESK: &str = "+919800005002";
const TEACHER: &str = "+919800005003";
const DID: &str = "+918012349999";

fn wa_hook() -> WebhookConfig {
    WebhookConfig {
        verify_token: "a-long-verify-token-123".into(),
        app_secret: "0123456789abcdef0123456789abcdef".into(),
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn telephony_click_to_call_bulk_campaign_inbound_popup_and_whatsapp_calls(pool: PgPool) {
    #[derive(Clone, Default)]
    struct MockProvider {
        calls: Arc<Mutex<Vec<(String, String)>>>,
    }
    let mock = MockProvider::default();
    let mock_router = Router::new()
        .route(
            "/Accounts/{sid}/Calls.json",
            post(
                |Path(sid): Path<String>, State(st): State<MockProvider>, body: String| async move {
                    let mut guard = st.calls.lock().unwrap();
                    guard.push((sid, body));
                    let n = guard.len();
                    Json(json!({ "sid": format!("CA_mock_{n}"), "status": "queued" }))
                },
            ),
        )
        .with_state(mock.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(l, mock_router).await.unwrap() });

    let org = studio(&pool, "tele-api").await;
    let other = studio(&pool, "tele-other").await;
    hire(&pool, &org, OWNER, StaffRole::Owner).await;
    hire(&pool, &org, DESK, StaffRole::FrontDesk).await;
    hire(&pool, &org, TEACHER, StaffRole::Instructor).await;
    hire(&pool, &other, "+919800006001", StaffRole::Owner).await;

    sqlx::query("UPDATE organizations SET wa_phone_number_id = '555999111' WHERE id = $1")
        .bind(org.id)
        .execute(&pool)
        .await
        .unwrap();

    let app = TestApp::with_state(pool.clone(), test_security(), |state| {
        state.webhook = Some(Arc::new(wa_hook()));
        state.allow_loopback_ai_base = true;
    });

    let (_, owner) = app.sign_in(OWNER).await;
    let (_, desk) = app.sign_in(DESK).await;
    let (_, teacher) = app.sign_in(TEACHER).await;
    let (_, outsider) = app.sign_in("+919800006001").await;

    // 1. Settings: Front desk refused (403); Owner configures Twilio loopback mock + webhook secret.
    assert_eq!(
        app.call(
            Method::PUT,
            "/studio/telephony",
            Some(json!({ "provider": "twilio" })),
            Some(&desk)
        )
        .await
        .status,
        StatusCode::FORBIDDEN
    );

    let cfg = app
        .call(
            Method::PUT,
            "/studio/telephony",
            Some(json!({
                "provider": "twilio",
                "account_sid": "AC_STUDIO_1",
                "api_base": format!("http://127.0.0.1:{port}"),
                "auth_token": "tok-super-secret",
                "webhook_secret": "telephony-hook-secret-123",
                "caller_id": DID,
                "calling_hours_start": 0,
                "calling_hours_end": 24
            })),
            Some(&owner),
        )
        .await;
    assert_eq!(cfg.status, StatusCode::OK, "{:?}", cfg.json);
    assert_eq!(cfg.json["has_auth_token"], true);
    assert!(!cfg.json.to_string().contains("tok-super-secret"));

    // 2. Click-to-call dial on a lead dispatches to mock Twilio bridge & logs call.
    let lead = app
        .call(
            Method::POST,
            "/leads",
            Some(json!({ "name": "Dial Lead", "phone": "+919822211122" })),
            Some(&desk),
        )
        .await;
    let lead_id = lead.json["id"].as_str().unwrap().to_string();

    assert_eq!(
        app.call(
            Method::POST,
            "/calls/dial",
            Some(json!({ "lead_id": lead_id })),
            Some(&teacher)
        )
        .await
        .status,
        StatusCode::FORBIDDEN
    );
    let dial = app
        .call(
            Method::POST,
            "/calls/dial",
            Some(json!({ "lead_id": lead_id })),
            Some(&desk),
        )
        .await;
    assert_eq!(dial.status, StatusCode::CREATED, "{:?}", dial.json);
    assert_eq!(dial.json["provider_call_sid"], "CA_mock_1");
    assert_eq!(dial.json["to_phone"], "+919822211122");
    assert_eq!(mock.calls.lock().unwrap().len(), 1);

    // 3. Bulk campaign creation & logs check.
    let camp = app
        .call(
            Method::POST,
            "/calls/campaigns",
            Some(json!({
                "name": "Morning Lead Callback",
                "filter": { "limit": 100 },
                "calls_per_minute": 30,
                "start_immediately": false
            })),
            Some(&desk),
        )
        .await;
    assert_eq!(camp.status, StatusCode::CREATED, "{:?}", camp.json);
    assert_eq!(camp.json["total_items"], 1);
    let camp_id = camp.json["id"].as_str().unwrap().to_string();
    assert_eq!(
        app.call(
            Method::POST,
            &format!("/calls/campaigns/{camp_id}/action"),
            Some(json!({ "action": "start" })),
            Some(&outsider)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );

    // 4. Inbound telephony webhook populates GET /calls/ringing pop-up feed (rejects invalid HMAC).
    let inbound_json = json!({
        "CallSid": "CA_in_999",
        "From": "+919822211122",
        "To": DID,
        "CallStatus": "ringing"
    });
    let raw_in = serde_json::to_vec(&inbound_json).unwrap();
    let forged = Request::builder()
        .method(Method::POST)
        .uri("/webhooks/telephony/twilio")
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-webhook-signature", "sha256=badbad")
        .body(Body::from(raw_in.clone()))
        .unwrap();
    assert_eq!(
        app.router.clone().oneshot(forged).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );

    let sig = WebhookConfig {
        verify_token: "verify-unused-1234".into(),
        app_secret: "telephony-hook-secret-123".into(),
    }
    .sign(&raw_in);
    let good_in = Request::builder()
        .method(Method::POST)
        .uri("/webhooks/telephony/twilio")
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-webhook-signature", sig)
        .body(Body::from(raw_in))
        .unwrap();
    assert_eq!(
        app.router.clone().oneshot(good_in).await.unwrap().status(),
        StatusCode::OK
    );

    let ringing = app
        .call(Method::GET, "/calls/ringing", None, Some(&desk))
        .await;
    assert_eq!(ringing.status, StatusCode::OK);
    let arr = ringing.json.as_array().unwrap();
    assert!(arr
        .iter()
        .any(|c| c["caller_name"] == "Dial Lead" && c["channel"] == "pstn"));

    // Other studio does not see this inbound pop-up.
    assert!(app
        .call(Method::GET, "/calls/ringing", None, Some(&outsider))
        .await
        .json
        .as_array()
        .unwrap()
        .is_empty());

    // 5. WhatsApp Business Calling webhook (`field: "calls"`) logs `whatsapp_voice` popup.
    let wa_call_payload = json!({
        "object": "whatsapp_business_account",
        "entry": [{
            "id": "1",
            "changes": [{
                "field": "calls",
                "value": {
                    "metadata": { "phone_number_id": "555999111" },
                    "contacts": [{ "profile": { "name": "WA Caller" }, "wa_id": "919844400001" }],
                    "calls": [{
                        "id": "wacall.101",
                        "from": "919844400001",
                        "event": "connect",
                        "direction": "USER_INITIATED"
                    }]
                }
            }]
        }]
    });
    let wa_raw = serde_json::to_vec(&wa_call_payload).unwrap();
    let wa_req = Request::builder()
        .method(Method::POST)
        .uri("/webhooks/whatsapp")
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-hub-signature-256", wa_hook().sign(&wa_raw))
        .body(Body::from(wa_raw))
        .unwrap();
    assert_eq!(
        app.router.clone().oneshot(wa_req).await.unwrap().status(),
        StatusCode::OK
    );

    let ringing2 = app
        .call(Method::GET, "/calls/ringing", None, Some(&desk))
        .await;
    assert!(ringing2
        .json
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["channel"] == "whatsapp_voice" && c["from_phone"] == "+919844400001"));

    // 6. Outbound telephony status webhook (From = studio DID, To = customer phone) updates existing log + duration.
    let outbound_cb = json!({
        "CallSid": "CA_mock_1",
        "From": DID,
        "To": "+919822211122",
        "CallStatus": "completed",
        "CallDuration": "45"
    });
    let raw_out = serde_json::to_vec(&outbound_cb).unwrap();
    let out_sig = WebhookConfig {
        verify_token: "verify-unused-1234".into(),
        app_secret: "telephony-hook-secret-123".into(),
    }
    .sign(&raw_out);
    let out_req = Request::builder()
        .method(Method::POST)
        .uri("/webhooks/telephony/twilio")
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-webhook-signature", out_sig)
        .body(Body::from(raw_out))
        .unwrap();
    assert_eq!(
        app.router.clone().oneshot(out_req).await.unwrap().status(),
        StatusCode::OK
    );
    let logs = app
        .call(Method::GET, "/calls/logs", None, Some(&desk))
        .await;
    let call1 = logs
        .json
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["provider_call_sid"] == "CA_mock_1")
        .expect("outbound call log present");
    assert_eq!(call1["status"], "completed");
    assert_eq!(call1["duration_secs"], 45);
}
