//! Gate 1 HTTP API tests for email/phone + password authentication,
//! verification, reset, team invite links, email OTP, and refusal paths.

mod common;

use axum::http::{Method, StatusCode};
use common::{TestApp, DASHBOARD};
use ncrm_core::db::MIGRATOR;
use serde_json::json;
use sqlx::PgPool;

fn extract_token(body: &str, path: &str) -> Option<String> {
    let marker = format!("{path}?token=");
    let start = body.find(&marker)? + marker.len();
    let tail = &body[start..];
    let tok: String = tail
        .chars()
        .take_while(|c| !c.is_whitespace() && *c != '"' && *c != '<')
        .collect();
    (!tok.is_empty()).then_some(tok)
}

fn extract_code(body: &str) -> Option<String> {
    for word in body.split(|c: char| !c.is_ascii_digit()) {
        if word.len() == 6 {
            return Some(word.to_string());
        }
    }
    None
}

async fn wait_for_email_count(app: &TestApp, want: usize) {
    for _ in 0..40 {
        if app.emails.lock().unwrap().len() >= want {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(15)).await;
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn signup_with_email_password_verifies_logs_in_and_enforces_refusals(pool: PgPool) {
    let app = TestApp::new(pool);

    // Unverified signup with email + password succeeds, issues cookie, dispatches verification email.
    let res = app
        .call(
            Method::POST,
            "/onboarding/signup",
            Some(json!({
                "studio_name": "Kala Studio",
                "slug": "kala-studio",
                "owner_name": "Ananya",
                "owner_phone": "98765 43210",
                "email": "Owner@Kala.example",
                "password": "StrongPassword99!"
            })),
            None,
        )
        .await;
    assert_eq!(res.status, StatusCode::CREATED, "{:?}", res.json);
    assert_eq!(res.json["signed_in"], true);
    let cookie = res
        .set_cookie
        .clone()
        .expect("signup with password must issue session cookie");
    assert!(cookie.starts_with("__Host-ncrm_session="));

    wait_for_email_count(&app, 1).await;
    let verify_mail = app.emails.lock().unwrap()[0].clone();
    assert_eq!(verify_mail.to, "owner@kala.example");
    assert!(verify_mail.text.starts_with("Verify") || verify_mail.text.contains(DASHBOARD));
    let verify_token = extract_token(&verify_mail.text, "/verify-email").expect("verify link");

    // Duplicate email across a different studio/phone is refused cleanly with 409.
    let dup = app
        .call(
            Method::POST,
            "/onboarding/signup",
            Some(json!({
                "studio_name": "Other Studio",
                "slug": "other-studio",
                "owner_name": "Other",
                "owner_phone": "98765 11111",
                "email": "owner@kala.example",
                "password": "StrongPassword99!"
            })),
            None,
        )
        .await;
    assert_eq!(dup.status, StatusCode::CONFLICT);
    assert_eq!(dup.error_code(), "conflict");

    // /auth/me reports unverified before verifying, then verified after /auth/email/verify.
    let me0 = app.call(Method::GET, "/auth/me", None, Some(&cookie)).await;
    assert_eq!(me0.status, StatusCode::OK);
    assert_eq!(me0.json["email"], "owner@kala.example");
    assert_eq!(me0.json["email_verified"], false);
    assert_eq!(me0.json["has_password"], true);

    let verified = app
        .call(
            Method::POST,
            "/auth/email/verify",
            Some(json!({ "token": verify_token })),
            None,
        )
        .await;
    assert_eq!(verified.status, StatusCode::OK, "{:?}", verified.json);
    assert_eq!(verified.json["email_verified"], true);

    // Replaying the same verification token is refused.
    let replay = app
        .call(
            Method::POST,
            "/auth/email/verify",
            Some(json!({ "token": verify_token })),
            None,
        )
        .await;
    assert_eq!(replay.status, StatusCode::UNAUTHORIZED);
    assert_eq!(replay.error_code(), "invalid_code");

    // Bad origin on /auth/login is refused.
    let bad_origin = app
        .call_with(
            Method::POST,
            "/auth/login",
            Some(json!({ "identifier": "owner@kala.example", "password": "StrongPassword99!" })),
            None,
            Some("https://evil.example"),
            &[],
        )
        .await;
    assert_eq!(bad_origin.status, StatusCode::FORBIDDEN);
    assert_eq!(bad_origin.error_code(), "bad_origin");

    // Wrong password vs unknown identifier answer identically.
    let bad_pw = app
        .call(
            Method::POST,
            "/auth/login",
            Some(json!({ "identifier": "owner@kala.example", "password": "WrongPassword99!" })),
            None,
        )
        .await;
    let bad_user = app
        .call(
            Method::POST,
            "/auth/login",
            Some(json!({ "identifier": "nobody@kala.example", "password": "StrongPassword99!" })),
            None,
        )
        .await;
    assert_eq!(bad_pw.status, StatusCode::BAD_REQUEST);
    assert_eq!(bad_user.status, StatusCode::BAD_REQUEST);
    assert_eq!(bad_pw.json, bad_user.json);

    // Valid password login works by both email and phone.
    let login_email = app
        .call(
            Method::POST,
            "/auth/login",
            Some(json!({ "identifier": "OWNER@KALA.EXAMPLE", "password": "StrongPassword99!" })),
            None,
        )
        .await;
    assert_eq!(login_email.status, StatusCode::OK);
    assert!(login_email.set_cookie.is_some());

    let login_phone = app
        .call(
            Method::POST,
            "/auth/login",
            Some(json!({ "identifier": "9876543210", "password": "StrongPassword99!" })),
            None,
        )
        .await;
    assert_eq!(login_phone.status, StatusCode::OK);
    assert!(login_phone.set_cookie.is_some());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn forgot_reset_change_password_and_team_invites_enforce_security(pool: PgPool) {
    let app = TestApp::new(pool);

    let signup = app
        .call(
            Method::POST,
            "/onboarding/signup",
            Some(json!({
                "studio_name": "Mudra",
                "slug": "mudra",
                "owner_name": "Kavita",
                "owner_phone": "98222 11111",
                "email": "kavita@mudra.example",
                "password": "FirstPassword12!"
            })),
            None,
        )
        .await;
    let owner_cookie = signup.set_cookie.clone().unwrap();
    wait_for_email_count(&app, 1).await;

    // Spoofed Host header on forgot password must never poison the reset link domain.
    let forgot = app
        .call_with(
            Method::POST,
            "/auth/password/forgot",
            Some(json!({ "identifier": "kavita@mudra.example" })),
            None,
            Some(DASHBOARD),
            &[("host", "evil-phish.example")],
        )
        .await;
    assert_eq!(forgot.status, StatusCode::ACCEPTED);
    wait_for_email_count(&app, 2).await;

    let reset_mail = app.emails.lock().unwrap()[1].clone();
    assert!(
        reset_mail.text.contains(DASHBOARD),
        "reset URL must use server origin, got: {}",
        reset_mail.text
    );
    assert!(!reset_mail.text.contains("evil-phish.example"));
    let reset_code = extract_code(&reset_mail.text).expect("6-digit code");

    // Reset with fallback 6-digit code revokes old cookie and sets a fresh session.
    let reset_res = app
        .call(
            Method::POST,
            "/auth/password/reset",
            Some(json!({
                "email": "kavita@mudra.example",
                "code": reset_code,
                "password": "SecondPassword34!"
            })),
            None,
        )
        .await;
    assert_eq!(reset_res.status, StatusCode::OK, "{:?}", reset_res.json);
    let new_cookie = reset_res.set_cookie.clone().unwrap();

    // Old session revoked!
    let old_me = app
        .call(Method::GET, "/auth/me", None, Some(&owner_cookie))
        .await;
    assert_eq!(old_me.status, StatusCode::UNAUTHORIZED);

    // Password change requires current password.
    let bad_change = app
        .call(
            Method::POST,
            "/auth/password/change",
            Some(json!({ "current_password": "wrong", "new_password": "ThirdPassword56!" })),
            Some(&new_cookie),
        )
        .await;
    assert_eq!(bad_change.status, StatusCode::BAD_REQUEST);

    let ok_change = app
        .call(
            Method::POST,
            "/auth/password/change",
            Some(json!({ "current_password": "SecondPassword34!", "new_password": "ThirdPassword56!" })),
            Some(&new_cookie),
        )
        .await;
    assert_eq!(ok_change.status, StatusCode::NO_CONTENT);

    // Owner hires a teammate with work email -> invite email lets them set password cleanly.
    let hire = app
        .call(
            Method::POST,
            "/staff",
            Some(json!({
                "name": "Priya",
                "phone": "98111 22233",
                "email": "priya@mudra.example",
                "role": "instructor"
            })),
            Some(&new_cookie),
        )
        .await;
    assert_eq!(hire.status, StatusCode::CREATED, "{:?}", hire.json);
    assert_eq!(hire.json["email"], "priya@mudra.example");
    wait_for_email_count(&app, 3).await;

    let invite_mail = app.emails.lock().unwrap()[2].clone();
    assert_eq!(invite_mail.to, "priya@mudra.example");
    let invite_tok = extract_token(&invite_mail.text, "/reset-password").expect("invite link");

    let priya_set = app
        .call(
            Method::POST,
            "/auth/password/reset",
            Some(json!({ "token": invite_tok, "password": "PriyaPassword88!" })),
            None,
        )
        .await;
    assert_eq!(priya_set.status, StatusCode::OK, "{:?}", priya_set.json);
    let priya_cookie = priya_set.set_cookie.unwrap();

    // Verified email OTP login works cleanly too.
    let otp_req = app
        .call(
            Method::POST,
            "/auth/code",
            Some(json!({ "identifier": "priya@mudra.example" })),
            None,
        )
        .await;
    assert_eq!(otp_req.status, StatusCode::ACCEPTED);
    wait_for_email_count(&app, 4).await;
    let otp_mail = app.emails.lock().unwrap()[3].clone();
    let otp_code = extract_code(&otp_mail.text).expect("otp code");

    let otp_verify = app
        .call(
            Method::POST,
            "/auth/verify",
            Some(json!({ "identifier": "priya@mudra.example", "code": otp_code })),
            None,
        )
        .await;
    assert_eq!(otp_verify.status, StatusCode::OK, "{:?}", otp_verify.json);

    // Instructor cannot hire staff.
    let forbid = app
        .call(
            Method::POST,
            "/staff",
            Some(json!({ "name": "Other", "phone": "98000 00001", "role": "instructor" })),
            Some(&priya_cookie),
        )
        .await;
    assert_eq!(forbid.status, StatusCode::FORBIDDEN);
}
