use std::sync::{Arc, Mutex};

use ncrm_core::access::Actor;
use ncrm_core::auth::{self, AuthConfig};
use ncrm_core::db::TenantTx;
use ncrm_core::google_auth::GoogleOAuthConfig;
use ncrm_core::orgs::{self, ProvisionStudio};
use ncrm_core::staff::{self, NewStaff, StaffRole};
use ncrm_core::Error;
use serde_json::{json, Value};
use sqlx::PgPool;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn auth_cfg() -> AuthConfig {
    AuthConfig::new(b"test-secret-for-google-oauth-integration-32-bytes!".to_vec()).unwrap()
}

async fn start_mock_google(
    expected_code: &'static str,
    userinfo: Arc<Mutex<Value>>,
    captured_verifier: Arc<Mutex<Option<String>>>,
) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let ui = userinfo.clone();
            let cv = captured_verifier.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                let (status, body) = if first_line.starts_with("POST /token") {
                    let body_part = req.split("\r\n\r\n").nth(1).unwrap_or("");
                    let mut got_code = None;
                    let mut got_verifier = None;
                    for pair in body_part.split('&') {
                        if let Some((k, v)) = pair.split_once('=') {
                            if k == "code" {
                                got_code = Some(v.to_string());
                            } else if k == "code_verifier" {
                                got_verifier = Some(v.to_string());
                            }
                        }
                    }
                    if got_code.as_deref() == Some(expected_code) {
                        *cv.lock().unwrap() = got_verifier;
                        (
                            "200 OK",
                            json!({ "access_token": "mock_google_access_token", "token_type": "Bearer" }).to_string(),
                        )
                    } else {
                        (
                            "400 Bad Request",
                            json!({ "error": "invalid_grant" }).to_string(),
                        )
                    }
                } else if first_line.starts_with("GET /userinfo") {
                    let has_bearer = req.lines().any(|l| {
                        l.eq_ignore_ascii_case("authorization: Bearer mock_google_access_token")
                    });
                    if has_bearer {
                        ("200 OK", ui.lock().unwrap().clone().to_string())
                    } else {
                        (
                            "401 Unauthorized",
                            json!({ "error": "invalid_token" }).to_string(),
                        )
                    }
                } else {
                    ("404 Not Found", "{}".to_string())
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });
    format!("http://{addr}")
}

#[test]
fn google_oauth_config_validates_and_hides_secret() {
    let none = GoogleOAuthConfig::from_vars(|_| None).unwrap();
    assert!(none.is_none());

    let missing_secret = GoogleOAuthConfig::from_vars(|k| match k {
        "GOOGLE_CLIENT_ID" => Some("client-123".into()),
        _ => None,
    });
    assert!(missing_secret.is_err());

    let cfg = GoogleOAuthConfig::from_vars(|k| match k {
        "GOOGLE_CLIENT_ID" => Some("client-123".into()),
        "GOOGLE_CLIENT_SECRET" => Some("super-secret-xyz".into()),
        _ => None,
    })
    .unwrap()
    .expect("configured");

    let debug_str = format!("{cfg:?}");
    assert!(!debug_str.contains("super-secret-xyz"));
    assert!(debug_str.contains("<hidden>"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn google_oauth_pkce_state_exchange_linking_and_security_refusals(pool: PgPool) {
    let expected_verifier = Arc::new(Mutex::new(None));
    let userinfo = Arc::new(Mutex::new(json!({
        "sub": "google-sub-001",
        "email": "Riya.Sen@Studio.Example",
        "email_verified": true,
        "name": "Riya Sen"
    })));
    let base = start_mock_google(
        "good_auth_code",
        userinfo.clone(),
        expected_verifier.clone(),
    )
    .await;

    let gcfg = GoogleOAuthConfig {
        client_id: "client-id-1".into(),
        client_secret: "client-secret-1".into(),
        auth_url: "https://accounts.google.com/o/oauth2/v2/auth".into(),
        token_url: format!("{base}/token"),
        userinfo_url: format!("{base}/userinfo"),
    };
    let redirect = "http://localhost:3000/auth/google/callback";

    // 1. Start OAuth issues PKCE S256 URL and single-use state.
    let started = auth::start_google_oauth(&pool, &auth_cfg(), &gcfg, redirect, "/classes")
        .await
        .unwrap();
    assert!(started.auth_url.contains("code_challenge_method=S256"));
    assert!(started.auth_url.contains("scope=openid"));

    // Wrong redirect URI is refused cleanly.
    let bad_redirect = auth::consume_google_oauth_state(
        &pool,
        &auth_cfg(),
        &started.state,
        "https://evil.example/auth/google/callback",
    )
    .await;
    assert!(matches!(bad_redirect, Err(Error::InvalidCode)));

    // Re-issue clean state and consume once.
    let started2 = auth::start_google_oauth(&pool, &auth_cfg(), &gcfg, redirect, "/classes")
        .await
        .unwrap();
    let (verifier, next_path) =
        auth::consume_google_oauth_state(&pool, &auth_cfg(), &started2.state, redirect)
            .await
            .unwrap();
    assert_eq!(next_path, "/classes");
    assert!(matches!(
        auth::consume_google_oauth_state(&pool, &auth_cfg(), &started2.state, redirect).await,
        Err(Error::InvalidCode)
    ));

    // Exchange good code verifies PKCE code_verifier traveled to Google token endpoint.
    let identity = gcfg
        .exchange_code("good_auth_code", redirect, &verifier)
        .await
        .unwrap();
    assert_eq!(
        expected_verifier.lock().unwrap().as_deref(),
        Some(verifier.as_str())
    );
    assert_eq!(identity.email, "riya.sen@studio.example");
    assert!(identity.email_verified);

    // 2. Unknown email when self-serve signup is disabled must be refused (Forbidden).
    let closed =
        auth::complete_google_login(&pool, &auth_cfg(), identity.clone(), "/".into(), false).await;
    assert!(matches!(closed, Err(Error::Forbidden)));

    // 3. Unknown email when signup is open returns NeedsSignup with single-use signup token.
    let outcome =
        auth::complete_google_login(&pool, &auth_cfg(), identity.clone(), "/".into(), true)
            .await
            .unwrap();
    let auth::GoogleLoginOutcome::NeedsSignup {
        signup_token,
        email,
        name,
    } = outcome
    else {
        panic!("expected NeedsSignup");
    };
    assert_eq!(email, "riya.sen@studio.example");
    assert_eq!(name, "Riya Sen");
    assert!(!signup_token.is_empty());

    // 4. Unverified Google email must be rejected.
    *userinfo.lock().unwrap() = json!({
        "sub": "google-sub-unverified",
        "email": "unverified@studio.example",
        "email_verified": false,
        "name": "Fake"
    });
    let st3 = auth::start_google_oauth(&pool, &auth_cfg(), &gcfg, redirect, "/")
        .await
        .unwrap();
    let (v3, _) = auth::consume_google_oauth_state(&pool, &auth_cfg(), &st3.state, redirect)
        .await
        .unwrap();
    assert!(gcfg
        .exchange_code("good_auth_code", redirect, &v3)
        .await
        .is_err());

    // 5. Auto-linking existing studio account + hired team member by email:
    let (org, owner) = orgs::provision(
        &pool,
        ProvisionStudio {
            name: "Google Studio".into(),
            slug: "google-studio".into(),
            owner_phone: "9811100111".into(),
            owner_name: "Riya Owner".into(),
            timezone: None,
        },
    )
    .await
    .unwrap();
    let mut tx = TenantTx::begin(&pool, org.id).await.unwrap();
    let _ = staff::set_email(&mut tx, owner.id, Some("riya.sen@studio.example"))
        .await
        .unwrap();
    let hired = staff::hire(
        &mut tx,
        Actor {
            staff_id: owner.id,
            role: owner.role,
        },
        NewStaff {
            phone: "9811100222".into(),
            name: "Maya Teacher".into(),
            role: StaffRole::Instructor,
            branch_id: None,
        },
    )
    .await
    .unwrap();
    let _ = staff::set_email(&mut tx, hired.id, Some("maya.teacher@studio.example"))
        .await
        .unwrap();
    tx.commit().await.unwrap();

    auth::upsert_account_on_signup(
        &pool,
        &owner.phone,
        Some("riya.sen@studio.example"),
        Some("StrongPass99!"),
    )
    .await
    .unwrap();

    // Auto-links google_sub onto owner's existing account and marks email_verified!
    let signed_owner = auth::complete_google_login(
        &pool,
        &auth_cfg(),
        identity.clone(),
        "/students".into(),
        true,
    )
    .await
    .unwrap();
    let auth::GoogleLoginOutcome::SignedIn {
        signed_in,
        next_path,
    } = signed_owner
    else {
        panic!("expected SignedIn for existing account");
    };
    assert_eq!(next_path, "/students");
    assert!(signed_in.account.email_verified);
    assert!(signed_in.account.google_linked);

    // Different Google sub claiming same email must be refused.
    let hijack = auth::complete_google_login(
        &pool,
        &auth_cfg(),
        auth::GoogleIdentity {
            sub: "attacker-sub-999".into(),
            email: "riya.sen@studio.example".into(),
            email_verified: true,
            name: "Attacker".into(),
        },
        "/".into(),
        true,
    )
    .await;
    assert!(matches!(hijack, Err(Error::Conflict(_))));

    // Hired staff without prior platform.accounts row can sign in directly via Google work email!
    let hired_login = auth::complete_google_login(
        &pool,
        &auth_cfg(),
        auth::GoogleIdentity {
            sub: "google-sub-maya".into(),
            email: "maya.teacher@studio.example".into(),
            email_verified: true,
            name: "Maya Teacher".into(),
        },
        "/".into(),
        true,
    )
    .await
    .unwrap();
    let auth::GoogleLoginOutcome::SignedIn {
        signed_in: maya_si, ..
    } = hired_login
    else {
        panic!("expected SignedIn for hired team member");
    };
    assert_eq!(maya_si.session.phone, hired.phone);
    assert!(maya_si.account.google_linked);
}
