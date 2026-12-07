//! Gate 1 HTTP API tests verifying the env-gated temporary test credentials
//! sign in cleanly through `/auth/login` and enforce standard auth & role checks.

mod common;

use axum::http::{Method, StatusCode};
use common::{cookie_pair, TestApp};
use ncrm_core::auth::{self, TempTestAccountConfig};
use ncrm_core::db::MIGRATOR;
use serde_json::json;
use sqlx::PgPool;

#[sqlx::test(migrator = "MIGRATOR")]
async fn temp_test_account_logs_in_over_http_and_uses_owner_endpoints(pool: PgPool) {
    let cfg = TempTestAccountConfig::from_vars(|k| match k {
        "ENABLE_TEMP_TEST_ACCOUNT" => Some("true".into()),
        _ => None,
    })
    .unwrap()
    .unwrap();
    let seeded = auth::ensure_temp_test_account(&pool, &cfg).await.unwrap();
    let app = TestApp::new(pool);

    // Wrong password fails cleanly with generic refusal.
    let bad = app
        .call(
            Method::POST,
            "/auth/login",
            Some(json!({ "identifier": cfg.email, "password": "WrongPassword99!" })),
            None,
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    assert_eq!(bad.error_code(), "invalid_input");

    // Email + password works and lands directly in the seeded studio as owner.
    let ok = app
        .call(
            Method::POST,
            "/auth/login",
            Some(json!({ "identifier": cfg.email, "password": cfg.password })),
            None,
        )
        .await;
    assert_eq!(ok.status, StatusCode::OK, "{:?}", ok.json);
    assert_eq!(ok.json["email"], cfg.email);
    assert_eq!(ok.json["email_verified"], true);
    assert_eq!(ok.json["studio"]["org_id"], seeded.org_id.to_string());
    assert_eq!(ok.json["studio"]["role"], "owner");
    let cookie = cookie_pair(ok.set_cookie.as_deref().expect("session cookie"));

    // Owner can list seeded branch and create a second branch (pro plan active).
    let list = app
        .call(Method::GET, "/branches", None, Some(&cookie))
        .await;
    assert_eq!(list.status, StatusCode::OK);
    assert_eq!(list.json.as_array().unwrap().len(), 1);

    let created = app
        .call(
            Method::POST,
            "/branches",
            Some(json!({ "name": "Temp South" })),
            Some(&cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.json);
}
