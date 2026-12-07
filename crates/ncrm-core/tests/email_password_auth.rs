//! Gate 1 tests for email/phone + password login, email verification,
//! password reset, account linking guards, concurrency, and transactional email config.

use std::sync::Arc;

use ncrm_core::auth::{self, AuthConfig};
use ncrm_core::db::{TenantTx, MIGRATOR};
use ncrm_core::email::{self, EmailConfig, EmailMessage, EmailSender};
use ncrm_core::orgs::{self, NewOrganization, Organization};
use ncrm_core::staff::{self, NewStaff, StaffRole};
use ncrm_core::Error;
use serde_json::Value;
use sqlx::PgPool;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const PHONE_A: &str = "+919876543210";
const PHONE_B: &str = "+919876500001";
const EMAIL_A: &str = "Ananya.Rao@Studio.example";
const PASS_A: &str = "CorrectHorse99!";

fn cfg() -> AuthConfig {
    AuthConfig::new(vec![42u8; 32]).unwrap()
}

async fn studio(pool: &PgPool, slug: &str) -> Organization {
    orgs::create(
        pool,
        NewOrganization {
            name: format!("Studio {slug}"),
            slug: slug.into(),
            timezone: None,
        },
    )
    .await
    .unwrap()
}

async fn hire(
    pool: &PgPool,
    org: &Organization,
    phone: &str,
    email: Option<&str>,
    role: StaffRole,
) -> staff::Staff {
    let mut tx = TenantTx::begin(pool, org.id).await.unwrap();
    let s = staff::create(
        &mut tx,
        NewStaff {
            name: "Ananya".into(),
            phone: phone.into(),
            role,
            branch_id: None,
        },
    )
    .await
    .unwrap();
    let s = if email.is_some() {
        staff::set_email(&mut tx, s.id, email).await.unwrap()
    } else {
        s
    };
    tx.commit().await.unwrap();
    s
}

#[test]
fn email_validation_normalizes_and_rejects_header_injection() {
    assert_eq!(
        auth::normalize_email("  Alice.Test@Example.COM  ").unwrap(),
        "alice.test@example.com"
    );
    for bad in [
        "",
        "   ",
        "not-an-email",
        "a@b",
        "a@.com",
        "a@domain.",
        "bad@ex ample.com",
        "inject@example.com\r\nBcc:evil@x.com",
        "two@@example.com",
        &format!("{}@example.com", "a".repeat(250)),
    ] {
        assert!(auth::normalize_email(bad).is_err(), "{bad:?} must fail");
    }
}

#[test]
fn password_policy_and_pbkdf2_hashing_work_cleanly() {
    for weak in ["", "   ", "short7", "1234567", &"x".repeat(129)] {
        assert!(auth::validate_password(weak).is_err(), "{weak:?} must fail");
    }
    assert!(auth::validate_password(PASS_A).is_ok());

    let h1 = auth::hash_password(PASS_A).unwrap();
    let h2 = auth::hash_password(PASS_A).unwrap();
    assert_ne!(h1, h2, "each hash must use a fresh random salt");
    assert!(h1.starts_with("$pbkdf2-sha256$i=600000$"));
    assert!(auth::verify_password(PASS_A, &h1));
    assert!(!auth::verify_password("WrongPass123", &h1));
}

#[test]
fn email_config_validates_providers_and_hides_secrets_in_debug() {
    let none = EmailConfig::from_vars(|_| None).unwrap();
    assert!(none.is_none());

    let missing_key = EmailConfig::from_vars(|k| match k {
        "EMAIL_PROVIDER" => Some("resend".into()),
        "EMAIL_FROM" => Some("ncrm <noreply@studio.test>".into()),
        _ => None,
    });
    assert!(missing_key.is_err());

    let missing_cf_acct = EmailConfig::from_vars(|k| match k {
        "EMAIL_PROVIDER" => Some("cloudflare".into()),
        "CLOUDFLARE_API_TOKEN" => Some("cf_secret_tok".into()),
        "EMAIL_FROM" => Some("noreply@studio.test".into()),
        _ => None,
    });
    assert!(missing_cf_acct.is_err());

    let insecure_smtp = EmailConfig::from_vars(|k| match k {
        "EMAIL_PROVIDER" => Some("smtp".into()),
        "SMTP_HOST" => Some("smtp.mail.example".into()),
        "SMTP_TLS" => Some("plain".into()),
        "EMAIL_FROM" => Some("noreply@studio.test".into()),
        _ => None,
    });
    assert!(insecure_smtp.is_err());

    let resend_cfg = EmailConfig::from_vars(|k| match k {
        "EMAIL_PROVIDER" => Some("resend".into()),
        "RESEND_API_KEY" => Some("re_live_super_secret".into()),
        "EMAIL_FROM" => Some("noreply@studio.test".into()),
        _ => None,
    })
    .unwrap()
    .unwrap();
    assert!(!format!("{resend_cfg:?}").contains("re_live_super_secret"));
}

#[tokio::test]
async fn resend_and_cloudflare_email_clients_send_expected_requests() {
    let captured: Arc<tokio::sync::Mutex<Vec<(String, Value)>>> =
        Arc::new(tokio::sync::Mutex::new(Vec::new()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let cap = captured.clone();
    tokio::spawn(async move {
        for _ in 0..2 {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 8192];
            let n = sock.read(&mut buf).await.unwrap();
            let raw = String::from_utf8_lossy(&buf[..n]).to_string();
            let (_, body) = raw.split_once("\r\n\r\n").unwrap();
            let json: Value = serde_json::from_str(body).unwrap();
            cap.lock().await.push((raw, json));
            let resp = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 12\r\n\r\n{\"id\":\"ok1\"}";
            sock.write_all(resp.as_bytes()).await.unwrap();
        }
    });

    let base = format!("http://{addr}");
    let resend = EmailConfig::from_vars(|k| match k {
        "EMAIL_PROVIDER" => Some("resend".into()),
        "RESEND_API_KEY" => Some("re_secret_123".into()),
        "RESEND_API_BASE" => Some(base.clone()),
        "EMAIL_FROM" => Some("ncrm <noreply@studio.test>".into()),
        _ => None,
    })
    .unwrap()
    .unwrap();
    EmailSender::Live(email::EmailClient::new(resend))
        .send(EmailMessage {
            to: "owner@studio.test".into(),
            subject: "Verify".into(),
            text: "Code: 123456".into(),
            html: "<p>Code: 123456</p>".into(),
        })
        .await
        .unwrap();

    let cf = EmailConfig::from_vars(|k| match k {
        "EMAIL_PROVIDER" => Some("cloudflare".into()),
        "CLOUDFLARE_API_TOKEN" => Some("cf_secret_123".into()),
        "CLOUDFLARE_ACCOUNT_ID" => Some("acct_999".into()),
        "CLOUDFLARE_API_BASE" => Some(base.clone()),
        "EMAIL_FROM" => Some("noreply@studio.test".into()),
        _ => None,
    })
    .unwrap()
    .unwrap();
    EmailSender::Live(email::EmailClient::new(cf))
        .send(EmailMessage {
            to: "owner@studio.test".into(),
            subject: "Reset".into(),
            text: "Link".into(),
            html: "<p>Link</p>".into(),
        })
        .await
        .unwrap();

    let reqs = captured.lock().await;
    assert_eq!(reqs.len(), 2);
    assert!(reqs[0].0.starts_with("POST /emails "));
    assert!(reqs[0].0.contains("Bearer re_secret_123"));
    assert_eq!(reqs[0].1["to"], serde_json::json!(["owner@studio.test"]));

    assert!(reqs[1]
        .0
        .starts_with("POST /accounts/acct_999/email/sending/send "));
    assert!(reqs[1].0.contains("Bearer cf_secret_123"));
    assert_eq!(reqs[1].1["to"], "owner@studio.test");
    assert_eq!(reqs[1].1["from"], "noreply@studio.test");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn email_or_phone_password_login_lockout_and_studio_scoping(pool: PgPool) {
    let org = studio(&pool, "alpha").await;
    hire(&pool, &org, PHONE_A, Some(EMAIL_A), StaffRole::Owner).await;

    auth::upsert_account_on_signup(&pool, PHONE_A, Some(EMAIL_A), Some(PASS_A))
        .await
        .unwrap();

    // Sign in by email (mixed case) OR phone (local format) works.
    let by_email = auth::login_with_password(&pool, &cfg(), "ananya.rao@studio.example", PASS_A)
        .await
        .unwrap();
    assert_eq!(by_email.session.org_id, Some(org.id));
    assert_eq!(
        by_email.account.email.as_deref(),
        Some("ananya.rao@studio.example")
    );
    assert!(!by_email.account.email_verified);

    let by_phone = auth::login_with_password(&pool, &cfg(), "98765 43210", PASS_A)
        .await
        .unwrap();
    assert_eq!(by_phone.session.phone, PHONE_A);

    // Wrong password vs unknown identifier produce the same generic refusal.
    let unknown = auth::login_with_password(&pool, &cfg(), "nobody@studio.example", PASS_A)
        .await
        .unwrap_err();
    let wrong = auth::login_with_password(&pool, &cfg(), EMAIL_A, "WrongPass99!")
        .await
        .unwrap_err();
    assert_eq!(unknown.to_string(), wrong.to_string());

    // 4 more wrong attempts lock the account (5 total), blocking even the right password.
    for _ in 0..4 {
        let _ = auth::login_with_password(&pool, &cfg(), EMAIL_A, "WrongPass99!").await;
    }
    let locked = auth::login_with_password(&pool, &cfg(), EMAIL_A, PASS_A).await;
    assert!(
        locked.is_err(),
        "locked account must reject even right password"
    );

    // Conflicting phone/email linking must be refused.
    let dup_email =
        auth::upsert_account_on_signup(&pool, PHONE_B, Some(EMAIL_A), Some(PASS_A)).await;
    assert!(matches!(dup_email, Err(Error::Conflict(_))));
    let hijack_phone =
        auth::upsert_account_on_signup(&pool, PHONE_A, Some(EMAIL_A), Some("NewPass99!")).await;
    assert!(hijack_phone.is_err());

    // Studio role ncrm_app must never see platform.accounts or platform.email_tokens.
    let mut tx = TenantTx::begin(&pool, org.id).await.unwrap();
    assert!(sqlx::query("SELECT 1 FROM platform.accounts")
        .fetch_optional(tx.conn())
        .await
        .is_err());
    assert!(sqlx::query("SELECT 1 FROM platform.email_tokens")
        .fetch_optional(tx.conn())
        .await
        .is_err());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn email_verification_password_reset_and_session_revocation_races(pool: PgPool) {
    let org = studio(&pool, "alpha").await;
    hire(&pool, &org, PHONE_A, Some(EMAIL_A), StaffRole::Owner).await;
    auth::upsert_account_on_signup(&pool, PHONE_A, Some(EMAIL_A), Some(PASS_A))
        .await
        .unwrap();

    // Unverified email MUST NOT receive Email OTP login codes.
    let otp_unverified = auth::request_email_login_code(&pool, &cfg(), EMAIL_A)
        .await
        .unwrap();
    assert!(otp_unverified.is_none());

    // Issue email verification and race two concurrent confirmations: only ONE wins.
    let verify_tok = auth::request_email_verification(&pool, &cfg(), PHONE_A, None)
        .await
        .unwrap()
        .expect("token issued");
    let c = cfg();
    let (r1, r2) = tokio::join!(
        auth::verify_email_token(&pool, &c, &verify_tok.token),
        auth::verify_email_token(&pool, &c, &verify_tok.token)
    );
    assert_eq!(
        usize::from(r1.is_ok()) + usize::from(r2.is_ok()),
        1,
        "verification token must be single-use under concurrency"
    );

    // Verified email can now request Email OTP login code.
    let otp = auth::request_email_login_code(&pool, &cfg(), EMAIL_A)
        .await
        .unwrap()
        .expect("verified account gets email OTP");
    let s1 = auth::verify_email_login_code(&pool, &cfg(), EMAIL_A, &otp.code)
        .await
        .unwrap();
    let s2 = auth::login_with_password(&pool, &cfg(), EMAIL_A, PASS_A)
        .await
        .unwrap();

    // Changing password preserves s1 when called by s1, and revokes s2.
    let new_pw = "BrandNewPass123!";
    auth::change_password(&pool, &s1.session, Some(PASS_A), new_pw)
        .await
        .unwrap();
    assert!(auth::session_from_token(&pool, &s1.token)
        .await
        .unwrap()
        .is_some());
    assert!(auth::session_from_token(&pool, &s2.token)
        .await
        .unwrap()
        .is_none());

    // Forgot + reset password revokes ALL existing sessions (including s1) and allows new password.
    let reset = auth::request_password_reset(&pool, &cfg(), EMAIL_A)
        .await
        .unwrap()
        .expect("reset issued");
    let unknown_reset = auth::request_password_reset(&pool, &cfg(), "ghost@studio.example")
        .await
        .unwrap();
    assert!(unknown_reset.is_none());

    let final_pw = "FinalResetPass99!";
    auth::reset_password_with_token(&pool, &cfg(), &reset.token, final_pw)
        .await
        .unwrap();
    assert!(auth::session_from_token(&pool, &s1.token)
        .await
        .unwrap()
        .is_none());
    assert!(auth::login_with_password(&pool, &cfg(), EMAIL_A, final_pw)
        .await
        .is_ok());
    // Replaying the reset token fails.
    assert!(matches!(
        auth::reset_password_with_token(&pool, &cfg(), &reset.token, "AnotherPass99!").await,
        Err(Error::InvalidCode)
    ));
}

#[sqlx::test(migrations = "../../migrations")]
async fn canonical_timezone_aliases_resolve_cleanly(pool: PgPool) {
    assert_eq!(
        orgs::canonical_timezone_name("Asia/Calcutta"),
        "Asia/Kolkata"
    );
    assert_eq!(orgs::canonical_timezone_name("Europe/Kiev"), "Europe/Kyiv");

    let (org, _) = orgs::provision(
        &pool,
        orgs::ProvisionStudio {
            name: "Calcutta Alias Studio".into(),
            slug: "calcutta-alias".into(),
            owner_phone: "9811198222".into(),
            owner_name: "Rhea Bose".into(),
            timezone: Some("Asia/Calcutta".into()),
        },
    )
    .await
    .unwrap();
    assert_eq!(org.timezone, "Asia/Kolkata");

    let bad = orgs::provision(
        &pool,
        orgs::ProvisionStudio {
            name: "Bad Tz".into(),
            slug: "bad-tz-studio".into(),
            owner_phone: "9811198223".into(),
            owner_name: "Bad Owner".into(),
            timezone: Some("Mars/Olympus".into()),
        },
    )
    .await;
    assert!(matches!(bad, Err(Error::Invalid(_))));
}
