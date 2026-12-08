//! The worker's jobs against real Postgres: they tidy what is old, create
//! what is due, change nothing the second time, and keep studios apart.

use ncrm_core::access::Actor;
use ncrm_core::batches::{self, NewBatch, Slot};
use ncrm_core::branches::{self, NewBranch};
use ncrm_core::db::{TenantTx, MIGRATOR};
use ncrm_core::enrollments::{self, NewEnrollment};
use ncrm_core::fees::{self, FeeSettings};
use ncrm_core::orgs::{self, NewOrganization};
use ncrm_core::plans::{self, NewPlan, PlanKind};
use ncrm_core::staff::{self, NewStaff, StaffRole};
use ncrm_core::students::{self, NewStudent};
use ncrm_core::{auth, jobs};
use sqlx::PgPool;
use time::macros::time;
use time::Duration;
use uuid::Uuid;

/// A studio with a daily class, one student on a monthly plan, and monthly
/// fees switched on (but not yet created: nobody has looked).
async fn studio(pool: &PgPool, slug: &str) -> (Uuid, Actor) {
    let org = orgs::create(
        pool,
        NewOrganization {
            name: format!("Studio {slug}"),
            slug: slug.into(),
            timezone: None,
        },
    )
    .await
    .unwrap();
    let mut t = TenantTx::begin(pool, org.id).await.unwrap();
    let today = t.studio_today().await.unwrap();
    let owner = staff::create(
        &mut t,
        NewStaff {
            name: "Asha".into(),
            phone: "+919800000001".into(),
            role: StaffRole::Owner,
            branch_id: None,
        },
    )
    .await
    .unwrap();
    let me = Actor {
        staff_id: owner.id,
        role: owner.role,
    };
    let branch = branches::create(
        &mut t,
        NewBranch {
            name: "North".into(),
            ..NewBranch::default()
        },
    )
    .await
    .unwrap()
    .id;
    let batch = batches::create(
        &mut t,
        me,
        NewBatch {
            name: "Hip-hop".into(),
            style: None,
            branch_id: branch,
            room_id: None,
            instructor_id: None,
            capacity: None,
            drop_in_capacity: None,
            starts_on: Some(today - Duration::days(30)),
            ends_on: None,
            slots: (1..=7)
                .map(|weekday| Slot {
                    weekday,
                    starts_at: time!(18:00),
                    ends_at: time!(19:00),
                })
                .collect(),
        },
    )
    .await
    .unwrap()
    .summary
    .batch
    .id;
    let monthly = plans::create(
        &mut t,
        me,
        NewPlan {
            name: "Monthly".into(),
            kind: PlanKind::Monthly,
            price_paise: 200_000,
            classes: None,
            valid_days: None,
        },
    )
    .await
    .unwrap()
    .id;
    let kid = students::create(
        &mut t,
        me,
        NewStudent {
            name: "Bela".into(),
            email: None,
            society: None,
            date_of_birth: None,
            branch_id: None,
            notes: None,
            joined_on: Some(today - Duration::days(20)),
            contacts: vec![],
        },
    )
    .await
    .unwrap()
    .student
    .id;
    // Fees are off while they join, so nothing is charged yet.
    enrollments::enroll(
        &mut t,
        me,
        kid,
        NewEnrollment {
            batch_id: batch,
            plan_id: Some(monthly),
            starts_on: Some(today - Duration::days(20)),
        },
    )
    .await
    .unwrap();
    // Switched on directly, so the charge is left for the job to create.
    sqlx::query("UPDATE organizations SET fees_from = $2 WHERE id = $1")
        .bind(org.id)
        .bind(today.replace_day(1).unwrap())
        .execute(t.conn())
        .await
        .unwrap();
    t.commit().await.unwrap();
    (org.id, me)
}

async fn count(pool: &PgPool, org_id: Uuid, sql: &str) -> i64 {
    let mut t = TenantTx::begin(pool, org_id).await.unwrap();
    sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_string()))
        .fetch_one(t.conn())
        .await
        .unwrap()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn housekeeping_creates_what_is_due_once_and_keeps_studios_apart(pool: PgPool) {
    let (alpha, me) = studio(&pool, "alpha").await;
    let (beta, _) = studio(&pool, "beta").await;
    assert_eq!(
        count(&pool, alpha, "SELECT count(*) FROM sessions").await,
        0
    );
    assert_eq!(count(&pool, alpha, "SELECT count(*) FROM charges").await, 0);

    let first = jobs::housekeeping(&pool).await.unwrap();
    assert_eq!(first.studios, 2);
    assert_eq!(first.fees_created, 2, "one fee in each studio");
    assert!(first.failed.is_empty(), "{:?}", first.failed);
    // Eight days of a daily class: a week back, and today.
    for org in [alpha, beta] {
        assert_eq!(count(&pool, org, "SELECT count(*) FROM sessions").await, 8);
        assert_eq!(count(&pool, org, "SELECT count(*) FROM charges").await, 1);
    }

    // The second pass has nothing left to do.
    let second = jobs::housekeeping(&pool).await.unwrap();
    assert_eq!(second.fees_created, 0);
    assert_eq!(
        count(&pool, alpha, "SELECT count(*) FROM sessions").await,
        8
    );
    assert_eq!(count(&pool, alpha, "SELECT count(*) FROM charges").await, 1);

    // The dashboard agrees with what the job made.
    let mut t = TenantTx::begin(&pool, alpha).await.unwrap();
    let summary = fees::summary(&mut t, me).await.unwrap();
    assert_eq!((summary.due_paise, summary.students_owing), (200_000, 1));
    // Switching fees off stops the job creating more (nothing new anyway).
    fees::set_settings(
        &mut t,
        me,
        FeeSettings {
            fees_from: None,
            fee_due_day: 5,
        },
    )
    .await
    .unwrap();
    t.commit().await.unwrap();
    assert_eq!(jobs::studio_upkeep(&pool, alpha).await.unwrap(), 0);

    // A studio that doesn't exist fails by itself.
    assert!(jobs::studio_upkeep(&pool, Uuid::new_v4()).await.is_err());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn cleanup_removes_only_what_is_old(pool: PgPool) {
    let hash = vec![7u8; 32];
    for (age, expires) in [
        ("2 days", "2 days"),
        ("2 hours", "2 hours"),
        ("0 minutes", "-10 minutes"),
    ] {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO platform.login_codes (phone, code_hash, created_at, expires_at)
             VALUES ('+919800000001', $1, now() - interval '{age}', now() - interval '{expires}')"
        )))
        .bind(&hash)
        .execute(&pool)
        .await
        .unwrap();
    }
    let before: i64 = sqlx::query_scalar("SELECT count(*) FROM platform.login_codes")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(before, 3);

    let done = auth::cleanup(&pool).await.unwrap();
    assert_eq!(done.codes, 1, "only the two-day-old code");
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM platform.login_codes")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        left, 2,
        "the last hour's codes still count towards the limit"
    );
    assert_eq!(
        auth::cleanup(&pool).await.unwrap(),
        auth::Cleanup::default()
    );

    // Sessions: live ones stay, as do ones that only just expired or were
    // signed out; older ones go.
    let rows = [
        (1u8, "now() + interval '20 days'", "NULL"),
        (2, "now() - interval '1 day'", "NULL"),
        (3, "now() - interval '8 days'", "NULL"),
        (4, "now() + interval '20 days'", "now() - interval '9 days'"),
        (5, "now() + interval '20 days'", "now() - interval '1 hour'"),
    ];
    for (n, expires, revoked) in rows {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO platform.sessions (token_hash, phone, expires_at, revoked_at)
             VALUES ($1, '+919800000001', {expires}, {revoked})"
        )))
        .bind(vec![n; 32])
        .execute(&pool)
        .await
        .unwrap();
    }
    let done = auth::cleanup(&pool).await.unwrap();
    assert_eq!((done.codes, done.sessions), (0, 2));
    let kept: Vec<Vec<u8>> =
        sqlx::query_scalar("SELECT token_hash FROM platform.sessions ORDER BY token_hash")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(kept.iter().map(|h| h[0]).collect::<Vec<_>>(), [1, 2, 5]);

    // Stale distributed rate-limit rows older than 1 day are swept cleanly while fresh ones remain.
    sqlx::query(
        "INSERT INTO platform.rate_limits (bucket, client_key, window_started_at, hits)
         VALUES ('code', '198.51.100.1', now() - interval '2 days', 5),
                ('code', '198.51.100.2', now() - interval '10 minutes', 2)",
    )
    .execute(&pool)
    .await
    .unwrap();
    let _ = auth::cleanup(&pool).await.unwrap();
    let remaining_ips: Vec<String> =
        sqlx::query_scalar("SELECT client_key FROM platform.rate_limits ORDER BY client_key")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(remaining_ips, ["198.51.100.2"]);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn concurrent_worker_ticks_never_duplicate_reminders_or_morning_summaries(pool: PgPool) {
    let (org_id, me) = studio(&pool, "workers").await;
    // Trigger fee reminders + morning summary simultaneously across two worker tasks.
    let mut t = TenantTx::begin(&pool, org_id).await.unwrap();
    let student_id: Uuid = sqlx::query_scalar("SELECT id FROM students LIMIT 1")
        .fetch_one(t.conn())
        .await
        .unwrap();
    let today = t.studio_today().await.unwrap();
    students::add_contact(
        &mut t,
        me,
        student_id,
        ncrm_core::students::NewContact {
            name: "Parent".into(),
            phone: "+919877700001".into(),
            relation: ncrm_core::students::Relation::Mother,
            is_primary: true,
        },
    )
    .await
    .unwrap();
    ncrm_core::messaging::receive(
        &mut t,
        &ncrm_core::messaging::Incoming {
            from: "+919877700001".into(),
            wa_message_id: "wamid.worker.1".into(),
            text: "hi".into(),
            profile_name: Some("Parent".into()),
        },
    )
    .await
    .unwrap();
    ncrm_core::messaging::receive(
        &mut t,
        &ncrm_core::messaging::Incoming {
            from: "+919800000001".into(),
            wa_message_id: "wamid.worker.owner".into(),
            text: "morning".into(),
            profile_name: Some("Asha Owner".into()),
        },
    )
    .await
    .unwrap();
    fees::set_reminder_settings(
        &mut t,
        me,
        fees::ReminderSettings {
            enabled: true,
            upcoming_days: 30,
            overdue_days: 1,
            escalate_days: 30,
        },
    )
    .await
    .unwrap();
    ncrm_core::reports::set_morning_summary(&mut t, me, true)
        .await
        .unwrap();
    // Ensure overdue charge falls inside reminder window.
    let _ = today;
    sqlx::query("UPDATE organizations SET fee_due_day = 1 WHERE id = $1")
        .bind(org_id)
        .execute(t.conn())
        .await
        .unwrap();
    fees::ensure_current_month(&mut t).await.unwrap();
    t.commit().await.unwrap();
    sqlx::query("UPDATE charges SET due_on = $1 WHERE org_id = $2")
        .bind(today - Duration::days(3))
        .bind(org_id)
        .execute(&pool)
        .await
        .unwrap();

    // Two concurrent upkeep ticks + two reminder ticks + two morning summary ticks.
    let (u1, u2) = tokio::join!(
        jobs::studio_upkeep(&pool, org_id),
        jobs::studio_upkeep(&pool, org_id)
    );
    assert!(u1.is_ok() && u2.is_ok(), "upkeep: {u1:?} {u2:?}");

    let (r1, r2) = tokio::join!(
        jobs::send_fee_reminders(&pool),
        jobs::send_fee_reminders(&pool)
    );
    let r1 = r1.unwrap();
    let r2 = r2.unwrap();
    assert!(r1.errors.is_empty() && r2.errors.is_empty());

    let (m1, m2) = tokio::join!(
        jobs::send_morning_summaries(&pool),
        jobs::send_morning_summaries(&pool)
    );
    let m1 = m1.unwrap();
    let m2 = m2.unwrap();
    assert!(m1.errors.is_empty() && m2.errors.is_empty());

    let reminder_logs = count(&pool, org_id, "SELECT count(*) FROM fee_reminder_logs").await;
    let out_messages = count(
        &pool,
        org_id,
        "SELECT count(*) FROM messages WHERE direction = 'out'",
    )
    .await;
    assert_eq!(reminder_logs, 1, "must log reminder once");
    assert_eq!(
        out_messages, 2,
        "expected exactly 1 fee reminder + 1 morning summary queued"
    );
}
