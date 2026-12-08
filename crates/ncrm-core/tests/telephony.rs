use ncrm_core::access::Actor;
use ncrm_core::branches::{self, NewBranch};
use ncrm_core::db::{TenantTx, MIGRATOR};
use ncrm_core::leads::{self, LeadSource, LeadStatus, NewLead};
use ncrm_core::orgs::{self, NewOrganization};
use ncrm_core::staff::{self, NewStaff, StaffRole};
use ncrm_core::telephony::{
    self, CampaignAction, CampaignFilter, DialRequest, LogPatch, NewCampaign, TelephonyEdit,
    TelephonyProvider,
};
use ncrm_core::Error;
use sqlx::PgPool;
use std::collections::HashSet;

#[sqlx::test(migrator = "MIGRATOR")]
async fn click_to_call_respects_dnc_and_role_permissions_with_rls(pool: PgPool) {
    let org = orgs::create(
        &pool,
        NewOrganization {
            name: "Natya Studio".into(),
            slug: "tele-core-1".into(),
            timezone: None,
        },
    )
    .await
    .unwrap();
    let other = orgs::create(
        &pool,
        NewOrganization {
            name: "Other Studio".into(),
            slug: "tele-core-2".into(),
            timezone: None,
        },
    )
    .await
    .unwrap();

    sqlx::query("UPDATE subscriptions SET plan_code = 'pro', status = 'active' WHERE org_id = $1")
        .bind(org.id)
        .execute(&pool)
        .await
        .unwrap();

    let mut tx = TenantTx::begin(&pool, org.id).await.unwrap();
    let owner = staff::create(
        &mut tx,
        NewStaff {
            name: "Asha".into(),
            phone: "+919800003001".into(),
            role: StaffRole::Owner,
            branch_id: None,
        },
    )
    .await
    .unwrap();
    let desk = staff::create(
        &mut tx,
        NewStaff {
            name: "Farah".into(),
            phone: "+919800003002".into(),
            role: StaffRole::FrontDesk,
            branch_id: None,
        },
    )
    .await
    .unwrap();
    let teacher = staff::create(
        &mut tx,
        NewStaff {
            name: "Ritu".into(),
            phone: "+919800003003".into(),
            role: StaffRole::Instructor,
            branch_id: None,
        },
    )
    .await
    .unwrap();
    let desk_actor = Actor {
        staff_id: desk.id,
        role: desk.role,
    };
    let owner_actor = Actor {
        staff_id: owner.id,
        role: owner.role,
    };
    let teacher_actor = Actor {
        staff_id: teacher.id,
        role: teacher.role,
    };

    // Front desk cannot edit telephony credentials (Owner / ManageBilling only).
    assert!(matches!(
        telephony::save_settings(
            &mut tx,
            desk_actor,
            &[0u8; 32],
            true,
            TelephonyEdit {
                provider: TelephonyProvider::Twilio,
                account_sid: Some("AC123".into()),
                api_base: None,
                auth_token: Some("secret-tok".into()),
                webhook_secret: None,
                caller_id: Some("+918012345678".into()),
                calling_hours_start: 9,
                calling_hours_end: 21,
            }
        )
        .await,
        Err(Error::Forbidden)
    ));

    // Owner configures TestMode with encrypted secrets redacted from settings.
    let saved_cfg = telephony::save_settings(
        &mut tx,
        owner_actor,
        b"0123456789abcdef0123456789abcdef",
        false,
        TelephonyEdit {
            provider: TelephonyProvider::TestMode,
            account_sid: Some("TEST_SID".into()),
            api_base: None,
            auth_token: Some("super-secret-auth-token".into()),
            webhook_secret: Some("super-secret-hook".into()),
            caller_id: Some("+918012345678".into()),
            calling_hours_start: 9,
            calling_hours_end: 21,
        },
    )
    .await
    .unwrap();
    assert!(saved_cfg.has_auth_token && saved_cfg.has_webhook_secret);
    assert!(!format!("{saved_cfg:?}").contains("super-secret"));

    let lead = leads::capture(
        &mut tx,
        NewLead {
            name: "Kavya".into(),
            phone: Some("+919822200011".into()),
            source: LeadSource::MetaLeadAd,
            ..Default::default()
        },
    )
    .await
    .unwrap();

    // Instructor cannot dial.
    assert!(matches!(
        telephony::dial(
            &mut tx,
            teacher_actor,
            &[0u8; 32],
            DialRequest {
                lead_id: Some(lead.id),
                student_id: None,
                to_phone: None,
                agent_phone: None,
            }
        )
        .await,
        Err(Error::Forbidden)
    ));

    // Front desk dials successfully in TestMode and logs call.
    let log = telephony::dial(
        &mut tx,
        desk_actor,
        b"0123456789abcdef0123456789abcdef",
        DialRequest {
            lead_id: Some(lead.id),
            student_id: None,
            to_phone: None,
            agent_phone: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(log.to_phone.as_deref(), Some("+919822200011"));
    assert_eq!(log.lead_id, Some(lead.id));

    // Disposition marking DND refuses subsequent dial attempts.
    let patched = telephony::patch_log(
        &mut tx,
        desk_actor,
        log.id,
        LogPatch {
            status: Some("completed".into()),
            disposition: Some("Do Not Call".into()),
            notes: Some("Requested no more calls".into()),
            mark_do_not_call: Some(true),
        },
    )
    .await
    .unwrap();
    assert_eq!(patched.disposition.as_deref(), Some("Do Not Call"));

    let dnc_err = telephony::dial(
        &mut tx,
        desk_actor,
        b"0123456789abcdef0123456789abcdef",
        DialRequest {
            lead_id: Some(lead.id),
            student_id: None,
            to_phone: None,
            agent_phone: None,
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(dnc_err, Error::Invalid(_)));

    // Marking a raw dialed call (without lead_id) as DND also blocks existing leads matching that phone.
    let style_lead = leads::capture(
        &mut tx,
        NewLead {
            name: "Aditi Kathak".into(),
            phone: Some("+919822200088".into()),
            interested_style: Some("Kathak".into()),
            source: LeadSource::Instagram,
            source_tag: Some("IG-student".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let style_preview = telephony::preview_campaign(
        &mut tx,
        desk_actor,
        CampaignFilter {
            q: Some("kathak".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(
        style_preview
            .sample
            .iter()
            .any(|s| s.lead_id == style_lead.id),
        "campaign filter q must match interested_style"
    );

    let raw_dial = telephony::dial(
        &mut tx,
        desk_actor,
        b"0123456789abcdef0123456789abcdef",
        DialRequest {
            lead_id: None,
            student_id: None,
            to_phone: Some("+919822200088".into()),
            agent_phone: None,
        },
    )
    .await
    .unwrap();
    telephony::patch_log(
        &mut tx,
        desk_actor,
        raw_dial.id,
        LogPatch {
            status: Some("completed".into()),
            disposition: Some("Do Not Call".into()),
            notes: None,
            mark_do_not_call: Some(true),
        },
    )
    .await
    .unwrap();
    let updated_leads = leads::list(&mut tx, desk_actor, None).await.unwrap();
    let flagged = updated_leads
        .into_iter()
        .find(|l| l.id == style_lead.id)
        .unwrap();
    assert!(
        flagged.do_not_call,
        "StudioLead must expose do_not_call = true"
    );
    tx.commit().await.unwrap();

    // Cross-tenant RLS prevents other org from accessing logs or patching them.
    let mut otx = TenantTx::begin(&pool, other.id).await.unwrap();
    let other_owner = staff::create(
        &mut otx,
        NewStaff {
            name: "Other".into(),
            phone: "+919800003999".into(),
            role: StaffRole::Owner,
            branch_id: None,
        },
    )
    .await
    .unwrap();
    let oa = Actor {
        staff_id: other_owner.id,
        role: other_owner.role,
    };
    assert!(telephony::list_logs(&mut otx, oa, 50)
        .await
        .unwrap()
        .is_empty());
    assert!(matches!(
        telephony::patch_log(
            &mut otx,
            oa,
            log.id,
            LogPatch {
                status: Some("completed".into()),
                disposition: None,
                notes: None,
                mark_do_not_call: None,
            }
        )
        .await,
        Err(Error::NotFound)
    ));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn bulk_campaign_3k_of_5k_and_skip_locked_worker_safety(pool: PgPool) {
    let org = orgs::create(
        &pool,
        NewOrganization {
            name: "Bulk Call Academy".into(),
            slug: "tele-bulk".into(),
            timezone: None,
        },
    )
    .await
    .unwrap();

    sqlx::query("UPDATE subscriptions SET plan_code = 'pro', status = 'active' WHERE org_id = $1")
        .bind(org.id)
        .execute(&pool)
        .await
        .unwrap();

    let mut tx = TenantTx::begin(&pool, org.id).await.unwrap();
    let owner = staff::create(
        &mut tx,
        NewStaff {
            name: "Asha".into(),
            phone: "+919800004001".into(),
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
    let b1 = branches::create(
        &mut tx,
        NewBranch {
            name: "Branch A".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap()
    .id;
    let b2 = branches::create(
        &mut tx,
        NewBranch {
            name: "Branch B".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap()
    .id;

    // Seed 5,000 leads directly (3,000 in Branch A, 2,000 in Branch B) inside one batch insert.
    let total = 5_000_i32;
    sqlx::query(
        "INSERT INTO studio_leads (org_id, branch_id, name, phone, source, status)
         SELECT $1,
                CASE WHEN i <= 3000 THEN $2 ELSE $3 END,
                'Lead ' || i,
                '+9197' || lpad(i::text, 8, '0'),
                'form',
                'new'
           FROM generate_series(1, $4) AS g(i)",
    )
    .bind(org.id)
    .bind(b1)
    .bind(b2)
    .bind(total)
    .execute(tx.conn())
    .await
    .unwrap();

    // Preview & create campaign selecting strictly Branch A's 3,000 leads.
    let preview = telephony::preview_campaign(
        &mut tx,
        actor,
        CampaignFilter {
            branch_id: Some(b1),
            statuses: Some(vec![LeadStatus::New]),
            source: None,
            q: None,
            limit: Some(5000),
        },
    )
    .await
    .unwrap();
    assert_eq!(preview.matched_count, 3000);

    let campaign = telephony::create_campaign(
        &mut tx,
        actor,
        NewCampaign {
            name: "Branch A Followup 3k".into(),
            filter: CampaignFilter {
                branch_id: Some(b1),
                statuses: Some(vec![LeadStatus::New]),
                source: None,
                q: None,
                limit: Some(5000),
            },
            calls_per_minute: Some(60),
            agent_phone: Some("+919800004001".into()),
            start_immediately: Some(true),
        },
    )
    .await
    .unwrap();
    assert_eq!(campaign.total_items, 3000);
    assert_eq!(campaign.status, "running");

    // Configure TestMode & widen calling hours to 0..24 so local worker runs anytime of day.
    telephony::save_settings(
        &mut tx,
        actor,
        b"0123456789abcdef0123456789abcdef",
        false,
        TelephonyEdit {
            provider: TelephonyProvider::TestMode,
            account_sid: None,
            api_base: None,
            auth_token: None,
            webhook_secret: None,
            caller_id: Some("+918012340000".into()),
            calling_hours_start: 0,
            calling_hours_end: 24,
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    // Run two concurrent worker passes against the same campaign: verify SKIP LOCKED never double-dials any item.
    let (r1, r2) = tokio::join!(
        telephony::advance_campaign_batch(&pool, org.id, &[0u8; 32], 30),
        telephony::advance_campaign_batch(&pool, org.id, &[0u8; 32], 30),
    );
    let d1 = r1.unwrap();
    let d2 = r2.unwrap();
    assert_eq!(d1.dialed + d2.dialed, 60);

    let dialed_phones: Vec<String> = sqlx::query_scalar(
        "SELECT to_phone FROM call_logs WHERE org_id = $1 AND direction = 'outbound'",
    )
    .bind(org.id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(dialed_phones.len(), 60);
    let uniq: HashSet<&String> = dialed_phones.iter().collect();
    assert_eq!(uniq.len(), 60, "each lead must only be dialed once");

    // Pause / cancel campaign transitions.
    let mut t2 = TenantTx::begin(&pool, org.id).await.unwrap();
    let paused = telephony::control_campaign(&mut t2, actor, campaign.id, CampaignAction::Pause)
        .await
        .unwrap();
    assert_eq!(paused.status, "paused");
    let cancelled =
        telephony::control_campaign(&mut t2, actor, campaign.id, CampaignAction::Cancel)
            .await
            .unwrap();
    assert_eq!(cancelled.status, "cancelled");
}
