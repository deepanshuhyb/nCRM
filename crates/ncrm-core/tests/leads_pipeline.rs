//! Phase A core tests against real Postgres: expanded 7-stage leads schema,
//! custom fields (opportunity name, email, expected revenue, priority, society),
//! WhatsApp auto-lead capture, inbound Email-to-Lead idempotency, bulk leads
//! import, student import extensions (email, society, opening balance, credits),
//! .xlsx exports, and RLS isolation.

use ncrm_core::access::Actor;
use ncrm_core::batches::{self, NewBatch, Slot};
use ncrm_core::billing;
use ncrm_core::branches::{self, NewBranch};
use ncrm_core::credits;
use ncrm_core::db::{TenantTx, MIGRATOR};
use ncrm_core::fees;
use ncrm_core::import::{self, ImportOptions};
use ncrm_core::leads::{self, ConvertLead, InboundEmailPayload, LeadSource, LeadStatus, NewLead};
use ncrm_core::leads_import::{self, LeadImportOptions, LeadImportOutcome};
use ncrm_core::orgs::{self, NewOrganization};
use ncrm_core::reports::{self, ExportKind, RangeQuery};
use ncrm_core::staff::{self, NewStaff, StaffRole};
use ncrm_core::students;
use ncrm_core::Error;
use sqlx::PgPool;
use time::macros::time;

#[sqlx::test(migrator = "MIGRATOR")]
async fn seven_stage_leads_intake_import_and_xlsx_exports(pool: PgPool) {
    let org_a = orgs::create(
        &pool,
        NewOrganization {
            name: "Nrityoddha Academy".into(),
            slug: "nrityoddha-a".into(),
            timezone: Some("Asia/Kolkata".into()),
        },
    )
    .await
    .unwrap();
    let org_b = orgs::create(
        &pool,
        NewOrganization {
            name: "Other Studio".into(),
            slug: "other-b".into(),
            timezone: Some("Asia/Kolkata".into()),
        },
    )
    .await
    .unwrap();

    // Seed branches & staff in both studios.
    let mut tx_b = TenantTx::begin(&pool, org_b.id).await.unwrap();
    let foreign_branch = branches::create(
        &mut tx_b,
        NewBranch {
            name: "Foreign Branch".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    tx_b.commit().await.unwrap();

    let mut tx = TenantTx::begin(&pool, org_a.id).await.unwrap();
    let owner = staff::create(
        &mut tx,
        NewStaff {
            name: "Owner".into(),
            phone: "+919800001001".into(),
            role: StaffRole::Owner,
            branch_id: None,
        },
    )
    .await
    .unwrap();
    let desk = staff::create(
        &mut tx,
        NewStaff {
            name: "Desk".into(),
            phone: "+919800001002".into(),
            role: StaffRole::FrontDesk,
            branch_id: None,
        },
    )
    .await
    .unwrap();
    let teacher = staff::create(
        &mut tx,
        NewStaff {
            name: "Instructor".into(),
            phone: "+919800001003".into(),
            role: StaffRole::Instructor,
            branch_id: None,
        },
    )
    .await
    .unwrap();
    let a_owner = Actor {
        staff_id: owner.id,
        role: owner.role,
    };
    let a_desk = Actor {
        staff_id: desk.id,
        role: desk.role,
    };
    let a_teacher = Actor {
        staff_id: teacher.id,
        role: teacher.role,
    };

    billing::subscribe_test_mode(&mut tx, a_owner, "growth")
        .await
        .unwrap();
    let branch_1 = branches::create(
        &mut tx,
        NewBranch {
            name: "Supertech Noida".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    batches::create(
        &mut tx,
        a_owner,
        NewBatch {
            name: "Evening Kathak".into(),
            style: Some("Kathak".into()),
            branch_id: branch_1.id,
            room_id: None,
            instructor_id: Some(teacher.id),
            capacity: Some(20),
            drop_in_capacity: None,
            starts_on: None,
            ends_on: None,
            slots: vec![Slot {
                weekday: 1,
                starts_at: time!(18:00),
                ends_at: time!(19:00),
            }],
        },
    )
    .await
    .unwrap();

    // 1. Capture rejects cross-org branch_id cleanly.
    let foreign_err = leads::capture(
        &mut tx,
        NewLead {
            name: "Cross Org".into(),
            phone: Some("+919811100001".into()),
            source: LeadSource::Form,
            branch_id: Some(foreign_branch.id),
            ..Default::default()
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(foreign_err, Error::Invalid(_)), "{foreign_err:?}");

    // 2. Capture rich lead with Call source, priority 5, ₹4,500 revenue, society, email & opportunity name.
    let rich = leads::create(
        &mut tx,
        a_desk,
        NewLead {
            name: "Meera Kapoor".into(),
            phone: Some("9811122233".into()),
            source: LeadSource::Call,
            opportunity_name: Some("Kathak Weekend Batch Admission".into()),
            email: Some("Meera@Example.com".into()),
            expected_revenue_paise: Some(450_000),
            priority: Some(5),
            society: Some("Supertech Livingston".into()),
            interested_style: Some("Kathak".into()),
            source_tag: Some("Calling Data Sheet".into()),
            notes: Some("Requested Saturday 5pm batch".into()),
            branch_id: Some(branch_1.id),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(rich.status, LeadStatus::New);
    assert_eq!(rich.email.as_deref(), Some("meera@example.com"));
    assert_eq!(rich.priority, 5);
    assert_eq!(rich.expected_revenue_paise, Some(450_000));
    assert_eq!(rich.society.as_deref(), Some("Supertech Livingston"));

    // 3. Stage transitions cover Qualified -> TrialBooked -> TrialAttended -> FollowUp -> Converted.
    let s1 = leads::update_status(&mut tx, a_desk, rich.id, LeadStatus::Qualified, None)
        .await
        .unwrap();
    assert_eq!(s1.status, LeadStatus::Qualified);
    let s2 = leads::update_status(&mut tx, a_desk, rich.id, LeadStatus::TrialBooked, None)
        .await
        .unwrap();
    assert_eq!(s2.status, LeadStatus::TrialBooked);
    let s3 = leads::update_status(&mut tx, a_desk, rich.id, LeadStatus::TrialAttended, None)
        .await
        .unwrap();
    assert_eq!(s3.status, LeadStatus::TrialAttended);
    let s4 = leads::update_status(&mut tx, a_desk, rich.id, LeadStatus::FollowUp, None)
        .await
        .unwrap();
    assert_eq!(s4.status, LeadStatus::FollowUp);

    let converted = leads::convert_to_student(&mut tx, a_desk, rich.id, ConvertLead::default())
        .await
        .unwrap();
    assert_eq!(converted.status, LeadStatus::Converted);
    assert!(converted.converted_at.is_some());
    let st = students::get(&mut tx, converted.converted_student_id.unwrap())
        .await
        .unwrap();
    assert_eq!(st.student.email.as_deref(), Some("meera@example.com"));
    assert_eq!(st.student.society.as_deref(), Some("Supertech Livingston"));

    // 4. Unknown WhatsApp message auto-creates once, skips existing contacts.
    let wa_lead = leads::ensure_from_inbound_whatsapp(
        &mut tx,
        "+919822233344",
        Some("Kavya Verma"),
        "Hi, I want beginner hip-hop fees",
    )
    .await
    .unwrap()
    .expect("stranger should create a lead");
    assert_eq!(wa_lead.source, LeadSource::Whatsapp);
    assert_eq!(wa_lead.status, LeadStatus::New);
    // Repeat message from same open lead doesn't create a duplicate.
    assert!(leads::ensure_from_inbound_whatsapp(
        &mut tx,
        "+919822233344",
        Some("Kavya Verma"),
        "Any evening timings?",
    )
    .await
    .unwrap()
    .is_none());
    // Existing student parent phone doesn't create a lead.
    assert!(leads::ensure_from_inbound_whatsapp(
        &mut tx,
        "+919811122233",
        Some("Meera Kapoor"),
        "Fee receipt?",
    )
    .await
    .unwrap()
    .is_none());

    // 5. Bulk leads CSV import preview + commit + dedup, instructor forbidden.
    let csv = b"Name,Opportunity Name,Phone,Email,Society,Branch,Style,Source,Tag,Expected Revenue,Priority,Notes\n\
Riya Jain,Hip-hop Enquiry,9833344455,riya@example.com,Gaur City,Supertech Noida,Hip-hop,Instagram,IG-student,3000,4,DM lead\n\
Meera Duplicate,,9811122233,meera@example.com,,,,,,,,\n\
No Contact At All,,,,,,,,,,,\n";
    let lead_sheet = import::read_sheet(csv).unwrap();
    assert!(leads_import::preview(
        &mut tx,
        a_teacher,
        &lead_sheet,
        &LeadImportOptions::default()
    )
    .await
    .is_err());
    let prev = leads_import::preview(&mut tx, a_desk, &lead_sheet, &LeadImportOptions::default())
        .await
        .unwrap();
    assert_eq!(prev.ready, 1, "{prev:?}");
    assert_eq!(prev.already_here, 1, "{prev:?}");
    assert_eq!(prev.cannot_import, 1, "{prev:?}");
    assert_eq!(prev.rows[0].outcome, LeadImportOutcome::Ready);

    let imp_res = leads_import::commit(&mut tx, a_desk, &lead_sheet, &LeadImportOptions::default())
        .await
        .unwrap();
    assert_eq!(imp_res.added, 1);

    // 6. Expanded student import (Email, Society, Opening balance, Pack credits).
    let stu_csv = b"Name,Phone,Email,Society,Branch,Opening Balance,Pack Credits\n\
Tara Active,9844455566,tara@example.com,Mahagun Moderne,Supertech Noida,1500,8\n";
    let stu_sheet = import::read_sheet(stu_csv).unwrap();
    // Front desk cannot import Pack Credits (requires ManageClasses).
    let desk_credits_err = import::commit(&mut tx, a_desk, &stu_sheet, &ImportOptions::default())
        .await
        .unwrap_err();
    assert!(
        matches!(desk_credits_err, Error::Forbidden),
        "{desk_credits_err:?}"
    );

    let stu_res = import::commit(&mut tx, a_owner, &stu_sheet, &ImportOptions::default())
        .await
        .unwrap();
    assert_eq!(stu_res.added, 1);
    let tara = students::list(
        &mut tx,
        students::ListQuery {
            q: Some("Tara Active".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let tara_id = tara.items[0].id;
    let tara_detail = students::get(&mut tx, tara_id).await.unwrap();
    assert_eq!(
        tara_detail.student.email.as_deref(),
        Some("tara@example.com")
    );
    assert_eq!(
        tara_detail.student.society.as_deref(),
        Some("Mahagun Moderne")
    );
    let tara_fees = fees::for_student(&mut tx, a_owner, tara_id).await.unwrap();
    assert_eq!(tara_fees.due_paise, 150_000);
    let tara_credits = credits::summary(&mut tx, tara_id).await.unwrap();
    assert_eq!(tara_credits.available, 8);

    // 7. XLSX exports work cleanly for Leads and Reports.
    let leads_xlsx = leads::export_xlsx(&mut tx, a_desk, None, None)
        .await
        .unwrap();
    assert!(leads_xlsx.starts_with(b"PK\x03\x04"));
    let parsed_leads = import::read_sheet(&leads_xlsx).unwrap();
    assert!(parsed_leads.rows.len() >= 3);

    let dues_xlsx = reports::export_xlsx(&mut tx, a_owner, ExportKind::Dues, RangeQuery::default())
        .await
        .unwrap();
    assert!(dues_xlsx.starts_with(b"PK\x03\x04"));
    tx.commit().await.unwrap();

    // 8. Inbound Email-to-Lead with plus addressing + Message-ID deduplication.
    let email_lead = leads::receive_inbound_email(
        &pool,
        InboundEmailPayload {
            to: "leads+nrityoddha-a@mail.example.com".into(),
            from: "arjun.mehta@example.com".into(),
            from_name: Some("Arjun Mehta".into()),
            subject: Some("Admission inquiry for Bollywood batch".into()),
            text: Some("Hi, please share monthly fee structure for kids.".into()),
            message_id: Some("<msg-001@mail.example.com>".into()),
        },
    )
    .await
    .unwrap()
    .expect("first inbound email should create lead");
    assert_eq!(email_lead.source, LeadSource::Email);
    assert!(email_lead.phone.is_none());
    assert_eq!(email_lead.email.as_deref(), Some("arjun.mehta@example.com"));
    assert_eq!(
        email_lead.opportunity_name.as_deref(),
        Some("Admission inquiry for Bollywood batch")
    );

    // Duplicate RFC Message-ID is idempotent.
    let dup_email = leads::receive_inbound_email(
        &pool,
        InboundEmailPayload {
            to: "leads+nrityoddha-a@mail.example.com".into(),
            from: "arjun.mehta@example.com".into(),
            from_name: Some("Arjun Mehta".into()),
            subject: Some("Admission inquiry for Bollywood batch".into()),
            text: Some("Hi, please share monthly fee structure for kids.".into()),
            message_id: Some("<msg-001@mail.example.com>".into()),
        },
    )
    .await
    .unwrap();
    assert!(dup_email.is_none());

    // Email-only lead refuses conversion until a phone is supplied, then succeeds cleanly.
    let mut tx = TenantTx::begin(&pool, org_a.id).await.unwrap();
    let no_phone_err =
        leads::convert_to_student(&mut tx, a_desk, email_lead.id, ConvertLead::default())
            .await
            .unwrap_err();
    assert!(matches!(no_phone_err, Error::Invalid(_)));
    let conv_email = leads::convert_to_student(
        &mut tx,
        a_desk,
        email_lead.id,
        ConvertLead {
            phone: Some("9855566677".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(conv_email.status, LeadStatus::Converted);
    tx.commit().await.unwrap();
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn phase_b_kanban_stages_trial_concurrency_attendance_and_analytics(pool: PgPool) {
    use ncrm_core::attendance::{self, TrialOutcome};
    use ncrm_core::leads::{AnalyticsQuery, PatchLead};

    let org_a = orgs::create(
        &pool,
        NewOrganization {
            name: "Kanban Dance Studio".into(),
            slug: "kanban-a".into(),
            timezone: Some("Asia/Kolkata".into()),
        },
    )
    .await
    .unwrap();
    let org_b = orgs::create(
        &pool,
        NewOrganization {
            name: "Other Kanban Studio".into(),
            slug: "kanban-b".into(),
            timezone: Some("Asia/Kolkata".into()),
        },
    )
    .await
    .unwrap();

    // Seed Org B session + branch to test cross-tenant barriers.
    let mut tx_b = TenantTx::begin(&pool, org_b.id).await.unwrap();
    let b_branch = branches::create(
        &mut tx_b,
        NewBranch {
            name: "Other Branch".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let b_teacher = staff::create(
        &mut tx_b,
        NewStaff {
            name: "B Teacher".into(),
            phone: "+919800009001".into(),
            role: StaffRole::Instructor,
            branch_id: None,
        },
    )
    .await
    .unwrap();
    let today_b = tx_b.studio_today().await.unwrap();
    let owner_b = staff::create(
        &mut tx_b,
        NewStaff {
            name: "B Owner".into(),
            phone: "+919800009000".into(),
            role: StaffRole::Owner,
            branch_id: None,
        },
    )
    .await
    .unwrap();
    let a_b_owner = Actor {
        staff_id: owner_b.id,
        role: owner_b.role,
    };
    let b_batch = batches::create(
        &mut tx_b,
        a_b_owner,
        NewBatch {
            branch_id: b_branch.id,
            room_id: None,
            instructor_id: Some(b_teacher.id),
            name: "Foreign Salsa".into(),
            style: Some("Salsa".into()),
            capacity: Some(10),
            drop_in_capacity: Some(5),
            starts_on: None,
            ends_on: None,
            slots: vec![Slot {
                weekday: today_b.weekday().number_from_monday() as i16,
                starts_at: time!(17:00),
                ends_at: time!(18:00),
            }],
        },
    )
    .await
    .unwrap();
    let b_sessions = attendance::day(
        &mut tx_b,
        a_b_owner,
        attendance::DayQuery {
            date: Some(today_b),
            branch_id: None,
        },
    )
    .await
    .unwrap();
    let foreign_session_id = b_sessions
        .into_iter()
        .find(|s| s.batch_id == b_batch.summary.batch.id)
        .unwrap()
        .id;
    tx_b.commit().await.unwrap();

    // Seed Org A studio with two branches, staff, and classes.
    let mut tx = TenantTx::begin(&pool, org_a.id).await.unwrap();
    let owner = staff::create(
        &mut tx,
        NewStaff {
            name: "A Owner".into(),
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
            name: "A Desk".into(),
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
            name: "A Teacher".into(),
            phone: "+919800003003".into(),
            role: StaffRole::Instructor,
            branch_id: None,
        },
    )
    .await
    .unwrap();
    let a_owner = Actor {
        staff_id: owner.id,
        role: owner.role,
    };
    let a_desk = Actor {
        staff_id: desk.id,
        role: desk.role,
    };
    let a_teacher = Actor {
        staff_id: teacher.id,
        role: teacher.role,
    };

    billing::subscribe_test_mode(&mut tx, a_owner, "growth")
        .await
        .unwrap();

    let br_main = branches::create(
        &mut tx,
        NewBranch {
            name: "Sector 18".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let br_second = branches::create(
        &mut tx,
        NewBranch {
            name: "Crossings".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap();

    let today = tx.studio_today().await.unwrap();
    let tomorrow = today + time::Duration::days(1);

    let full_batch = batches::create(
        &mut tx,
        a_owner,
        NewBatch {
            branch_id: br_main.id,
            room_id: None,
            instructor_id: Some(teacher.id),
            name: "One-Seat Kathak Trial".into(),
            style: Some("Kathak".into()),
            capacity: Some(1),
            drop_in_capacity: Some(1),
            starts_on: None,
            ends_on: None,
            slots: vec![Slot {
                weekday: tomorrow.weekday().number_from_monday() as i16,
                starts_at: time!(18:00),
                ends_at: time!(19:00),
            }],
        },
    )
    .await
    .unwrap();

    let today_batch = batches::create(
        &mut tx,
        a_owner,
        NewBatch {
            branch_id: br_main.id,
            room_id: None,
            instructor_id: Some(teacher.id),
            name: "Today Bollywood Trial".into(),
            style: Some("Bollywood".into()),
            capacity: Some(10),
            drop_in_capacity: Some(5),
            starts_on: None,
            ends_on: None,
            slots: vec![Slot {
                weekday: today.weekday().number_from_monday() as i16,
                starts_at: time!(19:00),
                ends_at: time!(20:00),
            }],
        },
    )
    .await
    .unwrap();

    let tomorrow_sessions = attendance::day(
        &mut tx,
        a_owner,
        attendance::DayQuery {
            date: Some(tomorrow),
            branch_id: None,
        },
    )
    .await
    .unwrap();
    let race_session_id = tomorrow_sessions
        .into_iter()
        .find(|s| s.batch_id == full_batch.summary.batch.id)
        .unwrap()
        .id;

    let today_sessions = attendance::day(
        &mut tx,
        a_owner,
        attendance::DayQuery {
            date: Some(today),
            branch_id: None,
        },
    )
    .await
    .unwrap();
    let today_session_id = today_sessions
        .into_iter()
        .find(|s| s.batch_id == today_batch.summary.batch.id)
        .unwrap()
        .id;

    // 1. Patch custom fields & enforce foreign branch + priority guards.
    let l1 = leads::create(
        &mut tx,
        a_desk,
        NewLead {
            name: "Meera Pipeline".into(),
            phone: Some("9811100011".into()),
            expected_revenue_paise: Some(300_000),
            priority: Some(2),
            source: LeadSource::Instagram,
            source_tag: Some("IG-student".into()),
            branch_id: Some(br_main.id),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let l2 = leads::create(
        &mut tx,
        a_desk,
        NewLead {
            name: "Raghav Race".into(),
            phone: Some("9811100022".into()),
            expected_revenue_paise: Some(250_000),
            branch_id: Some(br_main.id),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let l3 = leads::create(
        &mut tx,
        a_desk,
        NewLead {
            name: "Simran Today".into(),
            phone: Some("9811100033".into()),
            expected_revenue_paise: Some(400_000),
            branch_id: Some(br_second.id),
            source: LeadSource::Whatsapp,
            ..Default::default()
        },
    )
    .await
    .unwrap();

    let bad_branch = leads::patch(
        &mut tx,
        a_desk,
        l1.id,
        PatchLead {
            branch_id: Some(b_branch.id),
            ..Default::default()
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(bad_branch, Error::Invalid(_)));

    let patched = leads::patch(
        &mut tx,
        a_desk,
        l1.id,
        PatchLead {
            opportunity_name: Some("Senior Kathak Trial".into()),
            society: Some("Supertech Livingston".into()),
            priority: Some(5),
            expected_revenue_paise: Some(350_000),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(patched.priority, 5);
    assert_eq!(patched.society.as_deref(), Some("Supertech Livingston"));
    assert_eq!(patched.expected_revenue_paise, Some(350_000));

    // 2. Stage transitions: reversible across stages, cannot jump directly to Converted.
    let err_conv = leads::move_stage(&mut tx, a_desk, l1.id, LeadStatus::Converted, None)
        .await
        .unwrap_err();
    assert!(matches!(err_conv, Error::Invalid(_)));

    let q = leads::move_stage(&mut tx, a_desk, l1.id, LeadStatus::Qualified, None)
        .await
        .unwrap();
    assert_eq!(q.status, LeadStatus::Qualified);

    // Cross-tenant trial session returns NotFound.
    let foreign_trial = leads::book_trial(&mut tx, a_desk, l1.id, foreign_session_id, None)
        .await
        .unwrap_err();
    assert!(matches!(foreign_trial, Error::NotFound));

    // Book l3 onto today's Bollywood trial class.
    let l3_booked = leads::book_trial(
        &mut tx,
        a_desk,
        l3.id,
        today_session_id,
        Some("Parents dropping at 7pm".into()),
    )
    .await
    .unwrap();
    assert_eq!(l3_booked.status, LeadStatus::TrialBooked);
    assert_eq!(l3_booked.trial_session_id, Some(today_session_id));
    assert_eq!(l3_booked.trial_outcome.as_deref(), Some("pending"));
    assert_eq!(
        l3_booked.trial_class_name.as_deref(),
        Some("Today Bollywood Trial")
    );

    // Attendance session exposes trial prospect & marking attended auto-advances stage to trial_attended.
    let detail = attendance::get(&mut tx, a_teacher, today_session_id)
        .await
        .unwrap();
    assert_eq!(detail.trials.as_ref().map(|v| v.len()), Some(1));
    let after_mark = attendance::mark_trial(
        &mut tx,
        a_teacher,
        today_session_id,
        l3.id,
        TrialOutcome::Attended,
    )
    .await
    .unwrap();
    assert_eq!(
        after_mark.trials.as_ref().unwrap()[0].trial_outcome,
        "attended"
    );

    // Convert l3 to student so analytics measures open + converted + lost + financials accurately.
    let conv_l3 = leads::convert_to_student(&mut tx, a_desk, l3.id, ConvertLead::default())
        .await
        .unwrap();
    assert_eq!(conv_l3.status, LeadStatus::Converted);

    // Analytics checks role capability gating for financial rollups.
    let owner_an = leads::analytics(&mut tx, a_owner, AnalyticsQuery::default())
        .await
        .unwrap();
    assert_eq!(owner_an.converted_leads, 1);
    assert!(owner_an.total_open_pipeline_paise.is_some());
    assert_eq!(owner_an.won_revenue_paise, Some(400_000));

    let desk_an = leads::analytics(&mut tx, a_desk, AnalyticsQuery::default())
        .await
        .unwrap();
    assert!(desk_an.total_open_pipeline_paise.is_none());
    assert!(desk_an.won_revenue_paise.is_none());
    assert_eq!(desk_an.converted_leads, 1);

    let instr_err = leads::analytics(&mut tx, a_teacher, AnalyticsQuery::default())
        .await
        .unwrap_err();
    assert!(matches!(instr_err, Error::Forbidden));
    tx.commit().await.unwrap();

    // 3. Two-transaction concurrency race on a 1-capacity session: only 1 lead may book the trial.
    let (res_a, res_b) = tokio::join!(
        async {
            let mut tx1 = TenantTx::begin(&pool, org_a.id).await.unwrap();
            let r = leads::book_trial(&mut tx1, a_desk, l1.id, race_session_id, None).await;
            if r.is_ok() {
                tx1.commit().await.unwrap();
            }
            r
        },
        async {
            let mut tx2 = TenantTx::begin(&pool, org_a.id).await.unwrap();
            let r = leads::book_trial(&mut tx2, a_desk, l2.id, race_session_id, None).await;
            if r.is_ok() {
                tx2.commit().await.unwrap();
            }
            r
        }
    );
    let ok_count = [&res_a, &res_b].iter().filter(|r| r.is_ok()).count();
    let conflict_count = [&res_a, &res_b]
        .iter()
        .filter(|r| matches!(r, Err(Error::Conflict(_))))
        .count();
    assert_eq!(
        ok_count, 1,
        "one booking must succeed: {res_a:?} / {res_b:?}"
    );
    assert_eq!(
        conflict_count, 1,
        "second concurrent booking must hit capacity conflict: {res_a:?} / {res_b:?}"
    );
}
