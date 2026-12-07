mod common;

use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode};
use axum::routing::{get, post};
use axum::{Form, Json, Router};
use common::{TestApp, DASHBOARD};
use ncrm_core::db::MIGRATOR;
use ncrm_core::google_auth::GoogleOAuthConfig;
use serde_json::{json, Value};
use sqlx::PgPool;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;

#[derive(Clone)]
struct MockOAuthServer {
    identity: Arc<Mutex<Value>>,
}

async fn mock_token(Form(form): Form<HashMap<String, String>>) -> (StatusCode, Json<Value>) {
    if form.get("code").map(String::as_str) != Some("valid_code") {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid" })));
    }
    (
        StatusCode::OK,
        Json(json!({ "access_token": "tok_ok", "token_type": "Bearer" })),
    )
}

async fn mock_userinfo(
    State(st): State<MockOAuthServer>,
    headers: HeaderMap,
) -> (StatusCode, Json<Value>) {
    let authz = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if authz != "Bearer tok_ok" {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "unauthorized" })),
        );
    }
    (StatusCode::OK, Json(st.identity.lock().unwrap().clone()))
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn google_auth_status_start_exchange_and_signup_flow(pool: PgPool) {
    let app_unconfigured = TestApp::new(pool.clone());
    let status_off = app_unconfigured
        .call(Method::GET, "/auth/google/status", None, None)
        .await;
    assert_eq!(status_off.status, StatusCode::OK);
    assert_eq!(status_off.json["enabled"], false);

    let identity = Arc::new(Mutex::new(json!({
        "sub": "g-sub-new-owner",
        "email": "anika.google@studio.example",
        "email_verified": true,
        "name": "Anika Joshi"
    })));
    let mock = Router::new()
        .route("/token", post(mock_token))
        .route("/userinfo", get(mock_userinfo))
        .with_state(MockOAuthServer {
            identity: identity.clone(),
        });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });

    let app = TestApp::with_state(pool, common::test_security(), |s| {
        s.google_oauth = Some(GoogleOAuthConfig {
            client_id: "g-client".into(),
            client_secret: "g-secret".into(),
            auth_url: "https://accounts.google.com/o/oauth2/v2/auth".into(),
            token_url: format!("http://{mock_addr}/token"),
            userinfo_url: format!("http://{mock_addr}/userinfo"),
        });
    });

    let status_on = app
        .call(Method::GET, "/auth/google/status", None, None)
        .await;
    assert_eq!(status_on.status, StatusCode::OK);
    assert_eq!(status_on.json["enabled"], true);

    // 1. Foreign redirect_uri must be rejected cleanly.
    let bad_start = app
        .call(
            Method::POST,
            "/auth/google/start",
            Some(json!({ "redirect_uri": "https://evil.example/auth/google/callback" })),
            None,
        )
        .await;
    assert_eq!(bad_start.status, StatusCode::BAD_REQUEST);

    // 2. Start OAuth for configured dashboard origin.
    let redirect_uri = format!("{DASHBOARD}/auth/google/callback");
    let started = app
        .call(
            Method::POST,
            "/auth/google/start",
            Some(json!({ "redirect_uri": redirect_uri, "next": "/leads" })),
            None,
        )
        .await;
    assert_eq!(started.status, StatusCode::OK);
    let state = started.json["state"].as_str().unwrap().to_string();

    // 3. Exchange code -> new user gets needs_signup + single-use signup_token.
    let ex = app
        .call(
            Method::POST,
            "/auth/google/exchange",
            Some(json!({ "code": "valid_code", "state": state, "redirect_uri": redirect_uri })),
            None,
        )
        .await;
    assert_eq!(ex.status, StatusCode::OK);
    assert_eq!(ex.json["status"], "needs_signup");
    assert_eq!(ex.json["email"], "anika.google@studio.example");
    assert_eq!(ex.json["name"], "Anika Joshi");
    let signup_token = ex.json["signup_token"].as_str().unwrap().to_string();

    // 4. Ticket lookup returns verified email & name.
    let ticket = app
        .call(
            Method::GET,
            &format!("/auth/google/ticket?token={signup_token}"),
            None,
            None,
        )
        .await;
    assert_eq!(ticket.status, StatusCode::OK);
    assert_eq!(ticket.json["email"], "anika.google@studio.example");
    assert_eq!(ticket.json["name"], "Anika Joshi");

    // 5. Complete signup WITHOUT password (Google verified!) -> 201 + session cookie + email_verified=true.
    let signup = app
        .call(
            Method::POST,
            "/onboarding/signup",
            Some(json!({
                "studio_name": "Anika Movement Lab",
                "slug": "anika-lab",
                "owner_name": "Anika Joshi",
                "owner_phone": "9820012345",
                "google_signup_token": signup_token,
                "timezone": "Asia/Calcutta"
            })),
            None,
        )
        .await;
    assert_eq!(signup.status, StatusCode::CREATED);
    assert_eq!(signup.json["signed_in"], true);
    assert_eq!(signup.json["email_verified"], true);
    assert_eq!(signup.json["next_step"], "dashboard");
    assert!(signup.set_cookie.is_some());

    // Replaying consumed signup_token fails.
    let replay = app
        .call(
            Method::POST,
            "/onboarding/signup",
            Some(json!({
                "studio_name": "Dup Studio",
                "slug": "dup-studio-google",
                "owner_name": "Anika Joshi",
                "owner_phone": "9820012346",
                "google_signup_token": signup_token
            })),
            None,
        )
        .await;
    assert_eq!(replay.status, StatusCode::UNAUTHORIZED);

    // 6. Returning sign-in with Google logs directly into existing studio with next_path preserved.
    let st2 = app
        .call(
            Method::POST,
            "/auth/google/start",
            Some(json!({ "redirect_uri": redirect_uri, "next": "/leads" })),
            None,
        )
        .await
        .json["state"]
        .as_str()
        .unwrap()
        .to_string();
    let login = app
        .call(
            Method::POST,
            "/auth/google/exchange",
            Some(json!({ "code": "valid_code", "state": st2, "redirect_uri": redirect_uri })),
            None,
        )
        .await;
    assert_eq!(login.status, StatusCode::OK);
    assert_eq!(login.json["status"], "signed_in");
    assert_eq!(login.json["next_path"], "/leads");
    assert_eq!(login.json["me"]["google_linked"], true);
    assert_eq!(login.json["me"]["email_verified"], true);
    assert!(login.set_cookie.is_some());
}
