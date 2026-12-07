//! Gate 1 tests for the env-gated temporary test account bootstrap.
//!
//! Covers config parsing/redaction, idempotent + concurrent seeding against real
//! Postgres, password/email-OTP login, RLS preservation, and hijack refusals.

use ncrm_core::access::Actor;
use ncrm_core::attendance;
use ncrm_core::auth::{self, AuthConfig, TempTestAccountConfig};
use ncrm_core::batches;
use ncrm_core::branches;
use ncrm_core::db::{TenantTx, MIGRATOR};
use ncrm_core::events;
use ncrm_core::fees::{self, DuesQuery, PaymentsQuery};
use ncrm_core::leads;
use ncrm_core::messaging;
use ncrm_core::orgs::{self, ProvisionStudio};
use ncrm_core::plans;
use ncrm_core::staff::{self, StaffEdit, StaffRole};
use ncrm_core::students;
use ncrm_core::Error;
use sqlx::PgPool;

fn auth_cfg() -> AuthConfig {
    AuthConfig::new(vec![33u8; 32]).unwrap()
}

#[test]
fn config_is_disabled_by_default_redacts_password_and_refuses_bad_values() {
    assert!(TempTestAccountConfig::from_vars(|_| None)
        .unwrap()
        .is_none());

    for off in ["", "false", "0", "no", "off", "FALSE"] {
        assert!(
            TempTestAccountConfig::from_vars(|k| match k {
                "ENABLE_TEMP_TEST_ACCOUNT" => Some(off.into()),
                _ => None,
            })
            .unwrap()
            .is_none(),
            "{off:?} must disable temp account"
        );
    }

    assert!(TempTestAccountConfig::from_vars(|k| match k {
        "ENABLE_TEMP_TEST_ACCOUNT" => Some("maybe".into()),
        _ => None,
    })
    .is_err());

    let cfg = TempTestAccountConfig::from_vars(|k| match k {
        "ENABLE_TEMP_TEST_ACCOUNT" => Some("true".into()),
        _ => None,
    })
    .unwrap()
    .expect("enabled config");

    assert_eq!(cfg.studio_slug, "temp-test-studio");
    assert_eq!(cfg.email, "temp@ncrm.test");
    assert_eq!(cfg.phone, "+916000000099");
    assert_eq!(cfg.password, "TempTest#2026!");

    let dbg = format!("{cfg:?}");
    assert!(!dbg.contains(&cfg.password));
    assert!(dbg.contains("<hidden>"));

    // Empty overrides (as passed by docker-compose `${VAR:-}`) use defaults cleanly.
    let from_empty_overrides = TempTestAccountConfig::from_vars(|k| match k {
        "ENABLE_TEMP_TEST_ACCOUNT" => Some("true".into()),
        "TEMP_TEST_EMAIL"
        | "TEMP_TEST_PHONE"
        | "TEMP_TEST_PASSWORD"
        | "TEMP_TEST_STUDIO_SLUG"
        | "TEMP_TEST_STUDIO_NAME"
        | "TEMP_TEST_OWNER_NAME" => Some(String::new()),
        _ => None,
    })
    .unwrap()
    .expect("empty overrides should fall back to defaults");
    assert_eq!(from_empty_overrides.email, cfg.email);

    // Invalid overrides must fail loudly rather than falling back silently.
    for (bad_key, bad_val) in [
        ("TEMP_TEST_EMAIL", "not-an-email"),
        ("TEMP_TEST_PHONE", "123"),
        ("TEMP_TEST_PASSWORD", "short"),
        ("TEMP_TEST_STUDIO_SLUG", "Invalid Slug!"),
        ("TEMP_TEST_STUDIO_NAME", "   "),
        ("TEMP_TEST_OWNER_NAME", "   "),
    ] {
        let res = TempTestAccountConfig::from_vars(|k| match k {
            "ENABLE_TEMP_TEST_ACCOUNT" => Some("true".into()),
            key if key == bad_key => Some(bad_val.into()),
            _ => None,
        });
        assert!(res.is_err(), "{bad_key}={bad_val:?} must be refused");
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn seeds_temp_studio_and_account_idempotently_under_concurrency(pool: PgPool) {
    let cfg = TempTestAccountConfig::from_vars(|k| match k {
        "ENABLE_TEMP_TEST_ACCOUNT" => Some("true".into()),
        _ => None,
    })
    .unwrap()
    .unwrap();

    // Race two concurrent bootstrap calls (e.g. multi-instance startup).
    let (r1, r2) = tokio::join!(
        auth::ensure_temp_test_account(&pool, &cfg),
        auth::ensure_temp_test_account(&pool, &cfg)
    );
    let o1 = r1.expect("first concurrent seed");
    let o2 = r2.expect("second concurrent seed");
    assert_eq!(o1.org_id, o2.org_id);
    assert_eq!(o1.staff_id, o2.staff_id);
    assert_eq!(
        usize::from(o1.created_studio) + usize::from(o2.created_studio),
        1
    );

    // Repeating startup does not recreate anything or duplicate sample data.
    let o3 = auth::ensure_temp_test_account(&pool, &cfg).await.unwrap();
    assert!(!o3.created_studio);
    assert!(!o3.created_account);
    assert!(!o3.seeded_sample_data);

    let actor = Actor {
        staff_id: o1.staff_id,
        role: StaffRole::Owner,
    };
    let mut tx = TenantTx::begin(&pool, o1.org_id).await.unwrap();
    assert!(branches::list(&mut tx).await.unwrap().len() >= 2);
    assert!(staff::list(&mut tx).await.unwrap().len() >= 5);
    assert!(plans::list(&mut tx).await.unwrap().len() >= 4);
    assert!(
        batches::list(&mut tx, batches::ListQuery::default())
            .await
            .unwrap()
            .len()
            >= 4
    );
    assert!(
        students::list(&mut tx, students::ListQuery::default())
            .await
            .unwrap()
            .total
            >= 12
    );
    assert!(leads::list(&mut tx, actor, None).await.unwrap().len() >= 4);
    assert!(events::list(&mut tx, actor).await.unwrap().len() >= 2);
    let inbox = messaging::inbox(&mut tx, actor).await.unwrap();
    assert!(inbox.len() >= 3);
    assert!(inbox.iter().any(|c| c.needs_staff));
    let dues = fees::dues(&mut tx, actor, DuesQuery::default())
        .await
        .unwrap();
    assert!(!dues.items.is_empty());
    let payments = fees::payments(&mut tx, actor, PaymentsQuery::default())
        .await
        .unwrap();
    assert!(!payments.items.is_empty());
    let alerts = attendance::alerts(&mut tx, actor).await.unwrap();
    assert!(
        !alerts.unmarked.is_empty() || !alerts.streaks.is_empty(),
        "sample studio should have attendance alerts to display"
    );
    assert!(sqlx::query("SELECT 1 FROM platform.accounts")
        .fetch_optional(tx.conn())
        .await
        .is_err());
    drop(tx);

    // Both email + password and phone + password login work, and email is verified for OTP.
    let by_email = auth::login_with_password(&pool, &auth_cfg(), &cfg.email, &cfg.password)
        .await
        .unwrap();
    assert_eq!(by_email.session.org_id, Some(o1.org_id));
    assert!(by_email.account.email_verified);

    let by_phone = auth::login_with_password(&pool, &auth_cfg(), "6000000099", &cfg.password)
        .await
        .unwrap();
    assert_eq!(by_phone.session.staff_id, Some(o1.staff_id));

    let otp = auth::request_email_login_code(&pool, &auth_cfg(), &cfg.email)
        .await
        .unwrap();
    assert!(otp.is_some());

    // Updating TEMP_TEST_PASSWORD updates the stored password cleanly.
    let mut rotated = cfg.clone();
    rotated.password = "RotatedTemp#2026!".into();
    let o4 = auth::ensure_temp_test_account(&pool, &rotated)
        .await
        .unwrap();
    assert!(!o4.seeded_sample_data);
    assert!(
        auth::login_with_password(&pool, &auth_cfg(), &cfg.email, &cfg.password)
            .await
            .is_err()
    );
    assert!(
        auth::login_with_password(&pool, &auth_cfg(), &cfg.email, &rotated.password)
            .await
            .is_ok()
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn populates_existing_empty_temp_studio_once_only(pool: PgPool) {
    let mut cfg = TempTestAccountConfig::from_vars(|k| match k {
        "ENABLE_TEMP_TEST_ACCOUNT" => Some("true".into()),
        _ => None,
    })
    .unwrap()
    .unwrap();
    cfg.studio_slug = "empty-temp-studio".into();
    cfg.phone = "+916000000098".into();
    cfg.email = "empty-temp@ncrm.test".into();

    // Simulate an earlier empty temp studio (1 branch, 0 students/classes).
    let (org, owner) = orgs::provision(
        &pool,
        ProvisionStudio {
            name: cfg.studio_name.clone(),
            slug: cfg.studio_slug.clone(),
            owner_phone: cfg.phone.clone(),
            owner_name: cfg.owner_name.clone(),
            timezone: None,
        },
    )
    .await
    .unwrap();
    let mut tx = TenantTx::begin(&pool, org.id).await.unwrap();
    branches::create(
        &mut tx,
        branches::NewBranch {
            name: "Main Branch".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let first = auth::ensure_temp_test_account(&pool, &cfg).await.unwrap();
    assert!(!first.created_studio);
    assert!(first.seeded_sample_data);
    assert_eq!(first.staff_id, owner.id);

    let second = auth::ensure_temp_test_account(&pool, &cfg).await.unwrap();
    assert!(!second.seeded_sample_data);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn refuses_to_hijack_existing_real_accounts_or_studios(pool: PgPool) {
    let cfg = TempTestAccountConfig::from_vars(|k| match k {
        "ENABLE_TEMP_TEST_ACCOUNT" => Some("true".into()),
        _ => None,
    })
    .unwrap()
    .unwrap();

    // Case A: Real user owns `temp@ncrm.test` on a different phone.
    {
        let mut c = cfg.clone();
        c.studio_slug = "real-studio-a".into();
        let (_org, _owner) = orgs::provision(
            &pool,
            ProvisionStudio {
                name: "Real A".into(),
                slug: "real-a".into(),
                owner_phone: "9876543210".into(),
                owner_name: "Real Owner".into(),
                timezone: None,
            },
        )
        .await
        .unwrap();
        auth::upsert_account_on_signup(&pool, "+919876543210", Some(&c.email), Some("RealPass99!"))
            .await
            .unwrap();
        let res = auth::ensure_temp_test_account(&pool, &c).await;
        assert!(matches!(res, Err(Error::Conflict(_))), "{res:?}");
    }

    // Case B: Different phone already has an account with a different email.
    {
        let mut c = cfg.clone();
        c.studio_slug = "real-studio-b".into();
        c.phone = "+919811100001".into();
        c.email = "newtemp@ncrm.test".into();
        orgs::provision(
            &pool,
            ProvisionStudio {
                name: "Real B".into(),
                slug: "real-b".into(),
                owner_phone: "+919811100001".into(),
                owner_name: "Real B".into(),
                timezone: None,
            },
        )
        .await
        .unwrap();
        auth::upsert_account_on_signup(
            &pool,
            "+919811100001",
            Some("real-owner-b@studio.example"),
            Some("RealPass99!"),
        )
        .await
        .unwrap();
        let res = auth::ensure_temp_test_account(&pool, &c).await;
        assert!(matches!(res, Err(Error::Conflict(_))), "{res:?}");
    }

    // Case C: Existing studio uses `temp-test-studio` slug with a different owner phone.
    {
        let mut c = cfg.clone();
        c.email = "clean-temp@ncrm.test".into();
        c.phone = "+916000000088".into();
        orgs::provision(
            &pool,
            ProvisionStudio {
                name: "Existing Studio".into(),
                slug: c.studio_slug.clone(),
                owner_phone: "9822200000".into(),
                owner_name: "Existing Owner".into(),
                timezone: None,
            },
        )
        .await
        .unwrap();
        let res = auth::ensure_temp_test_account(&pool, &c).await;
        assert!(matches!(res, Err(Error::Conflict(_))), "{res:?}");
    }

    // Case D: Deactivated temp owner must not be silently re-activated.
    {
        let mut c = cfg.clone();
        c.studio_slug = "deactivated-temp-studio".into();
        c.email = "deactivated-temp@ncrm.test".into();
        c.phone = "+916000000077".into();
        let seeded = auth::ensure_temp_test_account(&pool, &c).await.unwrap();
        let mut tx = TenantTx::begin(&pool, seeded.org_id).await.unwrap();
        let second_owner = staff::hire(
            &mut tx,
            Actor {
                staff_id: seeded.staff_id,
                role: StaffRole::Owner,
            },
            staff::NewStaff {
                name: "Backup Owner".into(),
                phone: "9833300000".into(),
                role: StaffRole::Owner,
                branch_id: None,
            },
        )
        .await
        .unwrap();
        staff::update(
            &mut tx,
            Actor {
                staff_id: second_owner.id,
                role: StaffRole::Owner,
            },
            seeded.staff_id,
            StaffEdit {
                name: "Temp Test Owner".into(),
                phone: c.phone.clone(),
                role: StaffRole::Owner,
                branch_id: None,
                active: false,
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();

        let res = auth::ensure_temp_test_account(&pool, &c).await;
        assert!(matches!(res, Err(Error::Conflict(_))), "{res:?}");
    }
}
