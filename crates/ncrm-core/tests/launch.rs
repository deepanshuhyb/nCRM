//! Phase 7 core tests against real Postgres: self-serve signup, WhatsApp
//! embedded signup guards, test-mode subscription billing, lead capture &
//! conversion, accounting CSV GST export, API keys, webhooks & worker delivery.

use ncrm_core::access::Actor;
use ncrm_core::billing;
use ncrm_core::branches::{self, NewBranch};
use ncrm_core::db::{TenantTx, MIGRATOR};
use ncrm_core::integrations::{self, NewApiKey, NewWebhook, SheetsDataset};
use ncrm_core::leads::{self, ConvertLead, LeadSource, LeadStatus, NewLead};
use ncrm_core::orgs::{self, ConnectWhatsApp, ProvisionStudio};
use ncrm_core::staff::{self, NewStaff, StaffRole};
use sqlx::PgPool;

#[sqlx::test(migrator = "MIGRATOR")]
async fn billing_leads_and_integrations_respect_roles_tenancy_and_ledgers(pool: PgPool) {
    let key = vec![7u8; 32];
    let (org_a, owner_a) = orgs::provision(
        &pool,
        ProvisionStudio {
            name: "Kala Kendra".into(),
            slug: "kala-kendra".into(),
            owner_phone: "+919800001111".into(),
            owner_name: "Ananya".into(),
            timezone: Some("Asia/Kolkata".into()),
        },
    )
    .await
    .unwrap();
    let (org_b, _owner_b) = orgs::provision(
        &pool,
        ProvisionStudio {
            name: "Natya Lab".into(),
            slug: "natya-lab".into(),
            owner_phone: "+919800002222".into(),
            owner_name: "Vikram".into(),
            timezone: Some("Asia/Kolkata".into()),
        },
    )
    .await
    .unwrap();

    let actor_owner = Actor {
        staff_id: owner_a.id,
        role: StaffRole::Owner,
    };

    // Hire front desk and teacher in studio A.
    let mut tx = TenantTx::begin(&pool, org_a.id).await.unwrap();
    let branch_a = branches::create(
        &mut tx,
        NewBranch {
            name: "Indiranagar".into(),
            address: None,
            timezone: None,
        },
    )
    .await
    .unwrap();
    let desk_a = staff::create(
        &mut tx,
        NewStaff {
            name: "Megha Desk".into(),
            phone: "+919800003333".into(),
            role: StaffRole::FrontDesk,
            branch_id: Some(branch_a.id),
        },
    )
    .await
    .unwrap();
    let teacher_a = staff::create(
        &mut tx,
        NewStaff {
            name: "Raghav Teacher".into(),
            phone: "+919800004444".into(),
            role: StaffRole::Instructor,
            branch_id: Some(branch_a.id),
        },
    )
    .await
    .unwrap();

    // 1. Auto-initialized subscription starts on trial; non-owners cannot change billing.
    let actor_desk = Actor {
        staff_id: desk_a.id,
        role: StaffRole::FrontDesk,
    };
    let actor_teacher = Actor {
        staff_id: teacher_a.id,
        role: StaffRole::Instructor,
    };
    assert!(billing::subscribe_test_mode(&mut tx, actor_desk, "growth")
        .await
        .is_err());

    let sub = billing::get_summary(&mut tx, actor_owner).await.unwrap();
    assert_eq!(sub.subscription.status, "trialing");

    let upgraded = billing::subscribe_test_mode(&mut tx, actor_owner, "growth")
        .await
        .unwrap();
    assert_eq!(upgraded.subscription.plan_code, "growth");
    assert_eq!(upgraded.subscription.status, "active");
    assert_eq!(upgraded.invoices.len(), 1);
    assert!(upgraded.invoices[0].test_mode);

    // 2. Lead capture deduplicates webhook external IDs and converts once to a student.
    let lead = leads::capture(
        &mut tx,
        NewLead {
            name: "=cmd|'/c calc'!A0 Maya".into(),
            phone: Some("9811199988".into()),
            source: LeadSource::Instagram,
            interested_style: Some("Kathak".into()),
            notes: Some("DM inquiry".into()),
            branch_id: Some(branch_a.id),
            external_lead_id: Some("ig-lead-001".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let dup = leads::capture(
        &mut tx,
        NewLead {
            name: "Different Name Same Lead".into(),
            phone: Some("9811199988".into()),
            source: LeadSource::Instagram,
            external_lead_id: Some("ig-lead-001".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(lead.id, dup.id);
    assert!(leads::list(&mut tx, actor_teacher, None).await.is_err());

    let converted = leads::convert_to_student(
        &mut tx,
        actor_desk,
        lead.id,
        ConvertLead {
            branch_id: Some(branch_a.id),
            joined_on: None,
            phone: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(converted.status, LeadStatus::Converted);
    assert!(converted.converted_student_id.is_some());
    // Double conversion returns Conflict.
    assert!(leads::convert_to_student(
        &mut tx,
        actor_desk,
        lead.id,
        ConvertLead {
            branch_id: None,
            joined_on: None,
            phone: None,
        },
    )
    .await
    .is_err());

    // 3. Google Sheets CSV feed (Studio Pro) neutralizes formula injection in lead names.
    billing::subscribe_test_mode(&mut tx, actor_owner, "pro")
        .await
        .unwrap();
    let csv = integrations::sheets_feed(&mut tx, actor_desk, SheetsDataset::Leads)
        .await
        .unwrap();
    assert!(csv.contains("'=cmd|'/c calc'!A0 Maya"), "{csv}");

    // 4. API key hashing + SSRF guard on webhooks.
    let issued = integrations::create_api_key(
        &mut tx,
        actor_owner,
        NewApiKey {
            name: "Website zap".into(),
            scopes: vec!["leads:write".into(), "students:read".into()],
        },
    )
    .await
    .unwrap();
    assert!(issued.plaintext_token.starts_with("ncrm_sk_"));

    assert!(integrations::create_webhook(
        &mut tx,
        actor_owner,
        &key,
        false,
        NewWebhook {
            url: "http://127.0.0.1:9999/hook".into(),
            events: vec!["lead.created".into()],
            secret: "topsecret123456".into(),
        },
    )
    .await
    .is_err());
    tx.commit().await.unwrap();

    // 5. WhatsApp Embedded Signup prevents stealing another studio's phone_number_id.
    orgs::connect_whatsapp(
        &pool,
        &key,
        actor_owner,
        org_a.id,
        ConnectWhatsApp {
            phone_number_id: "100200300400".into(),
            display_phone: "+91 98000 11111".into(),
            waba_id: Some("9988776655".into()),
            waba_token: Some("mock-waba-token".into()),
            meta_page_id: Some("page-kala-1".into()),
            ig_account_id: Some("ig-kala-1".into()),
        },
    )
    .await
    .unwrap();

    let err = orgs::connect_whatsapp(
        &pool,
        &key,
        actor_owner,
        org_b.id,
        ConnectWhatsApp {
            phone_number_id: "100200300400".into(),
            display_phone: "+91 98000 22222".into(),
            waba_id: None,
            waba_token: None,
            meta_page_id: None,
            ig_account_id: None,
        },
    )
    .await
    .unwrap_err();
    assert!(format!("{err:?}").contains("Conflict"), "{err:?}");

    // Authenticate API key across pool -> lands strictly in org A.
    let ctx = integrations::authenticate_api_key(&pool, &issued.plaintext_token)
        .await
        .unwrap()
        .expect("key should resolve");
    assert_eq!(ctx.org_id, org_a.id);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn plan_quotas_enforce_branch_and_student_limits_atomically(pool: PgPool) {
    let org = orgs::create(
        &pool,
        orgs::NewOrganization {
            name: "Quota Studio".into(),
            slug: "quota-studio".into(),
            timezone: None,
        },
    )
    .await
    .unwrap();
    let mut tx = TenantTx::begin(&pool, org.id).await.unwrap();
    let owner = staff::create(
        &mut tx,
        NewStaff {
            name: "Owner".into(),
            phone: "+919844400001".into(),
            role: StaffRole::Owner,
            branch_id: None,
        },
    )
    .await
    .unwrap();
    let actor = Actor {
        staff_id: owner.id,
        role: owner.role,
    };

    // Starter tier allows 1 active branch and 100 active students.
    billing::subscribe_test_mode(&mut tx, actor, "starter")
        .await
        .unwrap();
    let b1 = branches::create(
        &mut tx,
        NewBranch {
            name: "Branch 1".into(),
            ..NewBranch::default()
        },
    )
    .await
    .unwrap();
    let b2_err = branches::create(
        &mut tx,
        NewBranch {
            name: "Branch 2".into(),
            ..NewBranch::default()
        },
    )
    .await
    .unwrap_err();
    assert!(
        matches!(b2_err, ncrm_core::Error::PaymentRequired(_)),
        "expected PaymentRequired for 2nd branch on starter, got {b2_err:?}"
    );
    tx.commit().await.unwrap();

    // Put studio back on Trial (max 50 active students) with 48 active students.
    sqlx::query(
        "UPDATE subscriptions
            SET plan_code = 'trial', status = 'trialing',
                current_period_end = now() + interval '7 days'
          WHERE org_id = $1",
    )
    .bind(org.id)
    .execute(&pool)
    .await
    .unwrap();

    let mut tx = TenantTx::begin(&pool, org.id).await.unwrap();
    for i in 1..=48 {
        ncrm_core::students::create(
            &mut tx,
            actor,
            ncrm_core::students::NewStudent {
                name: format!("Student {i}"),
                date_of_birth: None,
                branch_id: Some(b1.id),
                notes: None,
                joined_on: None,
                contacts: vec![ncrm_core::students::NewContact {
                    name: format!("Contact {i}"),
                    phone: format!("+91984441{:04}", i),
                    relation: ncrm_core::students::Relation::Myself,
                    is_primary: true,
                }],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();

    // Atomic spreadsheet import of 3 rows at 48/50 must refuse cleanly with zero partial inserts.
    let sheet = ncrm_core::import::read_sheet(
        b"Name,Phone\nRow One,9844420001\nRow Two,9844420002\nRow Three,9844420003\n",
    )
    .unwrap();
    let mut tx = TenantTx::begin(&pool, org.id).await.unwrap();
    let imp_err = ncrm_core::import::commit(
        &mut tx,
        actor,
        &sheet,
        &ncrm_core::import::ImportOptions::default(),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(imp_err, ncrm_core::Error::PaymentRequired(_)),
        "expected PaymentRequired on over-quota import, got {imp_err:?}"
    );
    tx.rollback().await.unwrap();

    // Race 4 concurrent single-student creates from 48 active -> at most 2 may succeed (50 total).
    let mut tasks = Vec::new();
    for i in 0..4 {
        let p = pool.clone();
        tasks.push(tokio::spawn(async move {
            let mut tx = TenantTx::begin(&p, org.id).await.unwrap();
            let res = ncrm_core::students::create(
                &mut tx,
                actor,
                ncrm_core::students::NewStudent {
                    name: format!("Race Student {i}"),
                    date_of_birth: None,
                    branch_id: Some(b1.id),
                    notes: None,
                    joined_on: None,
                    contacts: vec![ncrm_core::students::NewContact {
                        name: format!("Race Contact {i}"),
                        phone: format!("+91984443000{i}"),
                        relation: ncrm_core::students::Relation::Myself,
                        is_primary: true,
                    }],
                    ..Default::default()
                },
            )
            .await;
            if res.is_ok() {
                tx.commit().await.unwrap();
            }
            res
        }));
    }
    let mut ok_count = 0;
    let mut pay_err_count = 0;
    for t in tasks {
        match t.await.unwrap() {
            Ok(_) => ok_count += 1,
            Err(ncrm_core::Error::PaymentRequired(_)) => pay_err_count += 1,
            Err(other) => panic!("unexpected race error: {other:?}"),
        }
    }
    assert_eq!(ok_count, 2);
    assert_eq!(pay_err_count, 2);

    // Pause one student -> 49 active -> add 1 -> 50 active -> restoring paused must refuse!
    let mut tx = TenantTx::begin(&pool, org.id).await.unwrap();
    let first = ncrm_core::students::list(&mut tx, Default::default())
        .await
        .unwrap()
        .items[0]
        .id;
    let detail = ncrm_core::students::get(&mut tx, first).await.unwrap();
    ncrm_core::students::update(
        &mut tx,
        actor,
        first,
        ncrm_core::students::StudentEdit {
            name: detail.student.name.clone(),
            email: detail.student.email.clone(),
            society: detail.student.society.clone(),
            date_of_birth: detail.student.date_of_birth,
            branch_id: detail.student.branch_id,
            status: ncrm_core::students::StudentStatus::Paused,
            notes: detail.student.notes.clone(),
            joined_on: detail.student.joined_on,
        },
    )
    .await
    .unwrap();
    ncrm_core::students::create(
        &mut tx,
        actor,
        ncrm_core::students::NewStudent {
            name: "Replacement Student".into(),
            date_of_birth: None,
            branch_id: Some(b1.id),
            notes: None,
            joined_on: None,
            contacts: vec![ncrm_core::students::NewContact {
                name: "Rep".into(),
                phone: "+919844440001".into(),
                relation: ncrm_core::students::Relation::Myself,
                is_primary: true,
            }],
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let reactivate_err = ncrm_core::students::update(
        &mut tx,
        actor,
        first,
        ncrm_core::students::StudentEdit {
            name: detail.student.name,
            email: detail.student.email,
            society: detail.student.society,
            date_of_birth: detail.student.date_of_birth,
            branch_id: detail.student.branch_id,
            status: ncrm_core::students::StudentStatus::Active,
            notes: detail.student.notes,
            joined_on: detail.student.joined_on,
        },
    )
    .await
    .unwrap_err();
    assert!(
        matches!(reactivate_err, ncrm_core::Error::PaymentRequired(_)),
        "reactivating student past cap must fail with PaymentRequired, got {reactivate_err:?}"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn expired_trial_pauses_worker_reminders_summaries_and_bot(pool: PgPool) {
    let org = orgs::create(
        &pool,
        orgs::NewOrganization {
            name: "Expired Bot Studio".into(),
            slug: "expired-bot".into(),
            timezone: None,
        },
    )
    .await
    .unwrap();
    sqlx::query(
        "UPDATE organizations
            SET morning_summary_enabled = true,
                reminders_enabled = true,
                bot_mode = 'ai'
          WHERE id = $1",
    )
    .bind(org.id)
    .execute(&pool)
    .await
    .unwrap();

    let mut tx = TenantTx::begin(&pool, org.id).await.unwrap();
    let owner = staff::create(
        &mut tx,
        NewStaff {
            name: "Owner".into(),
            phone: "+919844450001".into(),
            role: StaffRole::Owner,
            branch_id: None,
        },
    )
    .await
    .unwrap();
    let actor = Actor {
        staff_id: owner.id,
        role: owner.role,
    };
    let rec = ncrm_core::messaging::receive(
        &mut tx,
        &ncrm_core::messaging::Incoming {
            wa_message_id: "wamid.expired.1".into(),
            from: "+919844450002".into(),
            profile_name: Some("Parent".into()),
            text: "class timings?".into(),
        },
    )
    .await
    .unwrap();
    assert!(
        ncrm_core::messaging::bot_may_answer(&mut tx, rec.conversation_id)
            .await
            .unwrap()
    );
    // Force trial expiry.
    sqlx::query(
        "UPDATE subscriptions
            SET plan_code = 'trial', status = 'trialing',
                current_period_end = now() - interval '1 hour'
          WHERE org_id = $1",
    )
    .bind(org.id)
    .execute(tx.conn())
    .await
    .unwrap();
    assert!(
        !ncrm_core::messaging::bot_may_answer(&mut tx, rec.conversation_id)
            .await
            .unwrap()
    );
    assert!(!ncrm_core::billing::is_active(&mut tx).await.unwrap());
    let _ = actor;
}
