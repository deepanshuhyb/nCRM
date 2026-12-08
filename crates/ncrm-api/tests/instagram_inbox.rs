mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderMap, Method, Request, StatusCode};
use axum::routing::post;
use axum::{Json, Router};
use common::{hire, studio, test_security, TestApp};
use ncrm_core::db::MIGRATOR;
use ncrm_core::orgs;
use ncrm_core::staff::StaffRole;
use ncrm_core::whatsapp::{MessageSender, WebhookConfig, WhatsApp, WhatsAppConfig};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;

const IG_ACCOUNT_ID: &str = "1784140000112233";
const META_PAGE_ID: &str = "1029384756001122";
const OWNER: &str = "+919800001001";
const DESK: &str = "+919800001002";
const TEACHER: &str = "+919800001003";

fn hook() -> WebhookConfig {
    WebhookConfig {
        verify_token: "a-long-verify-token-123".into(),
        app_secret: "0123456789abcdef0123456789abcdef".into(),
    }
}

async fn count(pool: &PgPool, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

async fn wait_for(pool: &PgPool, sql: &'static str, at_least: i64) {
    for _ in 0..100 {
        if count(pool, sql).await >= at_least {
            return;
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    let rows: Vec<(String, String, String, Option<i32>, i16, String)> = sqlx::query_as(
        "SELECT direction::text, author::text, status::text, error_code, attempts, body FROM messages",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    panic!("never reached {at_least}: {sql}; rows={rows:?}");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn instagram_webhook_auto_lead_reply_and_channel_filtering(pool: PgPool) {
    let closed = TestApp::new(pool.clone());
    assert_eq!(
        closed
            .call(
                Method::GET,
                "/webhooks/instagram?hub.mode=subscribe&hub.verify_token=x&hub.challenge=9",
                None,
                None
            )
            .await
            .status,
        StatusCode::NOT_FOUND
    );

    #[derive(Clone, Default)]
    struct MockGraph {
        sent: Arc<Mutex<Vec<(String, Value)>>>,
    }
    let graph = MockGraph::default();
    let graph_router = Router::new()
        .route(
            "/{id}/messages",
            post(
                |axum::extract::Path(id): axum::extract::Path<String>,
                 State(st): State<MockGraph>,
                 Json(body): Json<Value>| async move {
                    let mut guard = st.sent.lock().unwrap();
                    guard.push((id, body));
                    let n = guard.len();
                    Json(json!({ "recipient_id": "ig_prospect_1", "message_id": format!("m_ig_out_{n}") }))
                },
            ),
        )
        .with_state(graph.clone());
    let g_l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let g_port = g_l.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(g_l, graph_router).await.unwrap() });

    let org = studio(&pool, "ig-api").await;
    let other = studio(&pool, "ig-other").await;
    hire(&pool, &org, OWNER, StaffRole::Owner).await;
    hire(&pool, &org, DESK, StaffRole::FrontDesk).await;
    hire(&pool, &org, TEACHER, StaffRole::Instructor).await;
    hire(&pool, &other, "+919800002001", StaffRole::Owner).await;

    let wa_cfg = WhatsAppConfig::from_vars(|k| match k {
        "WHATSAPP_TOKEN" => Some("meta-token".into()),
        "WHATSAPP_PHONE_NUMBER_ID" => Some("555000111".into()),
        "WHATSAPP_VERIFY_TOKEN" => Some("a-long-verify-token-123".into()),
        "WHATSAPP_APP_SECRET" => Some("0123456789abcdef0123456789abcdef".into()),
        "WHATSAPP_API_BASE" => Some(format!("http://127.0.0.1:{g_port}")),
        _ => None,
    })
    .unwrap()
    .unwrap();

    let app = TestApp::with_state(pool.clone(), test_security(), |state| {
        state.webhook = Some(Arc::new(hook()));
        state.messages = MessageSender::Cloud(WhatsApp::new(wa_cfg));
    });
    orgs::set_instagram_channel(
        &pool,
        org.id,
        Some(META_PAGE_ID),
        IG_ACCOUNT_ID,
        Some("mudra.dance"),
        None,
        b"0123456789abcdef0123456789abcdef",
    )
    .await
    .unwrap();

    // Verify challenge endpoint.
    let ok_get = app
        .call(
            Method::GET,
            "/webhooks/instagram?hub.mode=subscribe&hub.verify_token=a-long-verify-token-123&hub.challenge=777",
            None,
            None,
        )
        .await;
    assert_eq!(ok_get.status, StatusCode::OK);
    assert_eq!(ok_get.json, json!(777));

    // Invalid signature refused with 401.
    let dm_body = json!({
        "object": "instagram",
        "entry": [{
            "id": META_PAGE_ID,
            "messaging": [{
                "sender": { "id": "ig_prospect_1" },
                "recipient": { "id": IG_ACCOUNT_ID },
                "message": { "mid": "m_in_1", "text": "Can you tell me about your Kathak batch?" }
            }]
        }]
    });
    let raw = serde_json::to_vec(&dm_body).unwrap();
    let bad = Request::builder()
        .method(Method::POST)
        .uri("/webhooks/instagram")
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-hub-signature-256", "sha256=deadbeef")
        .body(Body::from(raw.clone()))
        .unwrap();
    assert_eq!(
        app.router.clone().oneshot(bad).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );

    let sig = hook().sign(&raw);
    let good = Request::builder()
        .method(Method::POST)
        .uri("/webhooks/instagram")
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-hub-signature-256", sig)
        .body(Body::from(raw))
        .unwrap();
    assert_eq!(
        app.router.clone().oneshot(good).await.unwrap().status(),
        StatusCode::OK
    );

    // Lead automatically captured with source = instagram.
    let (_, desk) = app.sign_in(DESK).await;
    let (_, teacher) = app.sign_in(TEACHER).await;
    let (_, outsider) = app.sign_in("+919800002001").await;

    let leads = app.call(Method::GET, "/leads", None, Some(&desk)).await;
    assert!(leads
        .json
        .as_array()
        .unwrap()
        .iter()
        .any(|l| l["source"] == "instagram" && l["ig_user_id"] == "ig_prospect_1"));

    // Inbox filter separates instagram from whatsapp.
    let ig_inbox = app
        .call(Method::GET, "/inbox?channel=instagram", None, Some(&desk))
        .await;
    assert_eq!(ig_inbox.status, StatusCode::OK);
    assert_eq!(ig_inbox.json.as_array().unwrap().len(), 1);
    let conv_id = ig_inbox.json[0]["id"].as_str().unwrap().to_string();
    assert_eq!(ig_inbox.json[0]["channel"], "instagram");

    let wa_inbox = app
        .call(Method::GET, "/inbox?channel=whatsapp", None, Some(&desk))
        .await;
    assert_eq!(wa_inbox.json.as_array().unwrap().len(), 0);

    // Staff reply dispatches via Graph Mock and refuses Teacher / cross-org.
    assert_eq!(
        app.call(
            Method::POST,
            &format!("/inbox/{conv_id}/reply"),
            Some(json!({ "text": "nope" })),
            Some(&teacher)
        )
        .await
        .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.call(
            Method::POST,
            &format!("/inbox/{conv_id}/reply"),
            Some(json!({ "text": "nope" })),
            Some(&outsider)
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );

    let reply = app
        .call(
            Method::POST,
            &format!("/inbox/{conv_id}/reply"),
            Some(json!({ "text": "Hi! Kathak classes run Mon & Wed at 6pm." })),
            Some(&desk),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.json);
    wait_for(
        &pool,
        "SELECT count(*) FROM messages WHERE direction = 'out' AND author = 'staff' AND status = 'sent'",
        1,
    )
    .await;
    {
        let calls = graph.sent.lock().unwrap();
        assert_eq!(calls.len(), 2, "{calls:?}");
        assert_eq!(calls[1].1["recipient"]["id"], "ig_prospect_1");
        assert_eq!(
            calls[1].1["message"]["text"],
            "Hi! Kathak classes run Mon & Wed at 6pm."
        );
    }

    // Link contact phone onto IG thread.
    let linked = app
        .call(
            Method::POST,
            &format!("/inbox/{conv_id}/link-contact"),
            Some(json!({ "phone": "9811199900" })),
            Some(&desk),
        )
        .await;
    assert_eq!(linked.status, StatusCode::OK, "{:?}", linked.json);
    assert_eq!(linked.json["phone"], "+919811199900");
    let _ = HeaderMap::new();
}
