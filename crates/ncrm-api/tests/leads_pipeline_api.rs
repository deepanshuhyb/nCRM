//! Phase A HTTP API tests: 7-stage leads CRUD, expanded public inquiry form
//! with branch & custom fields, inbound email-to-lead webhook security/idempotency,
//! bulk leads upload/template/export routes, and Excel (.xlsx) report exports.

mod common;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use common::{branch, hire, studio, TestApp};
use ncrm_core::crypto::hmac_sha256_hex;
use ncrm_core::db::MIGRATOR;
use ncrm_core::staff::StaffRole;
use serde_json::json;
use sqlx::PgPool;
use tower::ServiceExt;

const OWNER: &str = "+919800002001";
const DESK: &str = "+919800002002";
const TEACHER: &str = "+919800002003";

#[sqlx::test(migrator = "MIGRATOR")]
async fn phase_a_leads_intake_imports_and_xlsx_exports_api(pool: PgPool) {
    let alpha = studio(&pool, "alpha-a").await;
    let beta = studio(&pool, "beta-b").await;
    branch(&pool, &alpha, "Noida Sec 18").await;
    branch(&pool, &beta, "Foreign Branch").await;

    hire(&pool, &alpha, OWNER, StaffRole::Owner).await;
    hire(&pool, &alpha, DESK, StaffRole::FrontDesk).await;
    hire(&pool, &alpha, TEACHER, StaffRole::Instructor).await;
    hire(&pool, &beta, "+919800002099", StaffRole::Owner).await;

    let email_secret = "inbound_email_secret_xyz_123".to_string();
    let app = TestApp::with_state(pool.clone(), common::test_security(), |s| {
        s.inbound_email_secret = Some(email_secret.clone());
    });
    let (_, owner) = app.sign_in(OWNER).await;
    let (_, desk) = app.sign_in(DESK).await;
    let (_, teacher) = app.sign_in(TEACHER).await;
    let (_, beta_owner) = app.sign_in("+919800002099").await;

    let alpha_branches = app.call(Method::GET, "/branches", None, Some(&owner)).await;
    let b_alpha_id = alpha_branches.json[0]["id"].as_str().unwrap().to_string();
    let beta_branches = app
        .call(Method::GET, "/branches", None, Some(&beta_owner))
        .await;
    let b_beta_id = beta_branches.json[0]["id"].as_str().unwrap().to_string();

    // 1. Public studio metadata exposes active branches & refuses foreign branch on submit.
    let meta = app
        .call(Method::GET, "/public/leads/alpha-a", None, None)
        .await;
    assert_eq!(meta.status, StatusCode::OK, "{:?}", meta.json);
    assert_eq!(meta.json["branches"].as_array().unwrap().len(), 1);
    assert_eq!(meta.json["branches"][0]["name"], "Noida Sec 18");

    let cross_branch = app
        .call(
            Method::POST,
            "/public/leads/alpha-a",
            Some(json!({
                "name": "Bad Branch Visitor",
                "phone": "+919811199001",
                "branch_id": b_beta_id,
            })),
            None,
        )
        .await;
    assert_eq!(cross_branch.status, StatusCode::BAD_REQUEST);

    let ok_pub = app
        .call(
            Method::POST,
            "/public/leads/alpha-a",
            Some(json!({
                "name": "Priya Public",
                "phone": "+919811199002",
                "email": "priya@example.com",
                "opportunity_name": "Kathak Trial",
                "society": "Eldeco Inspire",
                "branch_id": b_alpha_id,
                "interested_style": "Kathak"
            })),
            None,
        )
        .await;
    assert_eq!(ok_pub.status, StatusCode::CREATED, "{:?}", ok_pub.json);

    // 2. Inbound email webhook enforces HMAC / Bearer auth and deduplicates Message-ID.
    let email_body = serde_json::to_vec(&json!({
        "to": "info+alpha-a@nrityoddha.example",
        "from": "sender@example.com",
        "from_name": "Karan Email",
        "subject": "Enquiry for Hip-hop kids",
        "text": "Call me back on 9811199003 for weekend timings.",
        "message_id": "<email-msg-101@example.com>"
    }))
    .unwrap();

    let unauth = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/webhooks/email-inbound")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(email_body.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    let sig = format!(
        "sha256={}",
        hmac_sha256_hex(email_secret.as_bytes(), &email_body)
    );
    let first = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/webhooks/email-inbound")
                .header(header::CONTENT_TYPE, "application/json")
                .header("x-email-signature-256", sig.clone())
                .body(Body::from(email_body.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(first.status(), StatusCode::OK);

    // Duplicate delivery returns 200 without adding a second lead.
    let dup = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/webhooks/email-inbound")
                .header(header::CONTENT_TYPE, "application/json")
                .header("x-email-signature-256", sig)
                .body(Body::from(email_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(dup.status(), StatusCode::OK);

    let listed = app.call(Method::GET, "/leads", None, Some(&desk)).await;
    assert_eq!(listed.status, StatusCode::OK);
    let items = listed.json.as_array().unwrap();
    assert_eq!(items.len(), 2, "{items:?}");
    let email_item = items.iter().find(|l| l["source"] == "email").unwrap();
    assert_eq!(email_item["phone"], "+919811199003");
    assert_eq!(email_item["opportunity_name"], "Enquiry for Hip-hop kids");

    // 3. Bulk leads import: instructor refused (403), oversized refused (413), front desk succeeds.
    let csv = b"Name,Phone,Email,Society,Source,Expected Revenue,Priority\n\
Aditi Bulk,9811199004,aditi@example.com,Cleo County,Call,2500,4\n"
        .to_vec();
    let instr_res = app
        .call_raw(
            "/leads/import/preview",
            csv.clone(),
            "text/csv",
            Some(&teacher),
        )
        .await;
    assert_eq!(instr_res.status, StatusCode::FORBIDDEN);

    let big_res = app
        .call_raw(
            "/leads/import",
            vec![b'a'; 3 * 1024 * 1024],
            "text/csv",
            Some(&desk),
        )
        .await;
    assert_eq!(big_res.status, StatusCode::PAYLOAD_TOO_LARGE);

    let imp = app
        .call_raw("/leads/import", csv, "text/csv", Some(&desk))
        .await;
    assert_eq!(imp.status, StatusCode::CREATED, "{:?}", imp.json);
    assert_eq!(imp.json["added"], 1);

    // 4. Leads export (.xlsx) and Reports export (.xlsx) work without Pro lock and respect roles.
    let leads_xlsx = app
        .call(Method::GET, "/leads/export?format=xlsx", None, Some(&desk))
        .await;
    assert_eq!(leads_xlsx.status, StatusCode::OK);
    assert!(leads_xlsx
        .header("content-type")
        .unwrap_or("")
        .contains("spreadsheetml"));

    let rep_xlsx_denied = app
        .call(
            Method::GET,
            "/reports/export?kind=payments&format=xlsx",
            None,
            Some(&desk),
        )
        .await;
    assert_eq!(rep_xlsx_denied.status, StatusCode::FORBIDDEN);

    let rep_xlsx = app
        .call(
            Method::GET,
            "/reports/export?kind=dues&format=xlsx",
            None,
            Some(&owner),
        )
        .await;
    assert_eq!(rep_xlsx.status, StatusCode::OK);
    assert!(rep_xlsx
        .header("content-type")
        .unwrap_or("")
        .contains("spreadsheetml"));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn phase_b_kanban_trials_and_analytics_api(pool: PgPool) {
    let alpha = studio(&pool, "kanban-alpha").await;
    let beta = studio(&pool, "kanban-beta").await;
    branch(&pool, &alpha, "Sector 18").await;
    branch(&pool, &beta, "Foreign Branch").await;

    hire(&pool, &alpha, OWNER, StaffRole::Owner).await;
    hire(&pool, &alpha, DESK, StaffRole::FrontDesk).await;
    hire(&pool, &alpha, TEACHER, StaffRole::Instructor).await;
    hire(&pool, &beta, "+919800002088", StaffRole::Owner).await;

    let app = TestApp::new(pool.clone());
    let (_, owner) = app.sign_in(OWNER).await;
    let (_, desk) = app.sign_in(DESK).await;
    let (_, teacher) = app.sign_in(TEACHER).await;
    let (_, beta_owner) = app.sign_in("+919800002088").await;

    let alpha_branches = app.call(Method::GET, "/branches", None, Some(&owner)).await;
    let br_alpha: uuid::Uuid = alpha_branches.json[0]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let beta_branches = app
        .call(Method::GET, "/branches", None, Some(&beta_owner))
        .await;
    let br_beta: uuid::Uuid = beta_branches.json[0]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let alpha_staff = app.call(Method::GET, "/staff", None, Some(&owner)).await;
    let staff_arr = alpha_staff.json.as_array().unwrap();
    let owner_staff_id: uuid::Uuid = staff_arr.iter().find(|s| s["role"] == "owner").unwrap()["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let teacher_staff_id: uuid::Uuid = staff_arr
        .iter()
        .find(|s| s["role"] == "instructor")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let beta_staff = app
        .call(Method::GET, "/staff", None, Some(&beta_owner))
        .await;
    let beta_owner_id: uuid::Uuid = beta_staff.json[0]["id"].as_str().unwrap().parse().unwrap();

    // Create today's batch/session in alpha & beta.
    let mut tx_a = ncrm_core::db::TenantTx::begin(&pool, alpha.id)
        .await
        .unwrap();
    let today = tx_a.studio_today().await.unwrap();
    let alpha_actor = ncrm_core::access::Actor {
        staff_id: owner_staff_id,
        role: StaffRole::Owner,
    };
    ncrm_core::batches::create(
        &mut tx_a,
        alpha_actor,
        ncrm_core::batches::NewBatch {
            branch_id: br_alpha,
            room_id: None,
            instructor_id: Some(teacher_staff_id),
            name: "Evening Kathak".into(),
            style: Some("Kathak".into()),
            capacity: Some(12),
            drop_in_capacity: Some(4),
            starts_on: None,
            ends_on: None,
            slots: vec![ncrm_core::batches::Slot {
                weekday: today.weekday().number_from_monday() as i16,
                starts_at: time::macros::time!(18:00),
                ends_at: time::macros::time!(19:00),
            }],
        },
    )
    .await
    .unwrap();
    tx_a.commit().await.unwrap();

    // Beta session (cross-org).
    let mut tx_b = ncrm_core::db::TenantTx::begin(&pool, beta.id)
        .await
        .unwrap();
    let beta_today = tx_b.studio_today().await.unwrap();
    let beta_actor = ncrm_core::access::Actor {
        staff_id: beta_owner_id,
        role: StaffRole::Owner,
    };
    ncrm_core::batches::create(
        &mut tx_b,
        beta_actor,
        ncrm_core::batches::NewBatch {
            branch_id: br_beta,
            room_id: None,
            instructor_id: None,
            name: "Beta Bach".into(),
            style: Some("Jazz".into()),
            capacity: Some(10),
            drop_in_capacity: Some(2),
            starts_on: None,
            ends_on: None,
            slots: vec![ncrm_core::batches::Slot {
                weekday: beta_today.weekday().number_from_monday() as i16,
                starts_at: time::macros::time!(17:00),
                ends_at: time::macros::time!(18:00),
            }],
        },
    )
    .await
    .unwrap();
    tx_b.commit().await.unwrap();
    let beta_sessions = app
        .call(
            Method::GET,
            &format!("/sessions?date={beta_today}"),
            None,
            Some(&beta_owner),
        )
        .await;
    let foreign_session_id = beta_sessions.json[0]["id"].as_str().unwrap().to_string();

    let created = app
        .call(
            Method::POST,
            "/leads",
            Some(json!({
                "name": "Kavya Kanban",
                "phone": "9811155001",
                "expected_revenue_paise": 300000,
                "priority": 3,
                "branch_id": br_alpha,
            })),
            Some(&desk),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.json);
    let lead_id = created.json["id"].as_str().unwrap();

    // 1. PATCH /leads/{id}: edit fields, forbid direct converted transition, forbid foreign branch.
    let bad_branch = app
        .call(
            Method::PATCH,
            &format!("/leads/{lead_id}"),
            Some(json!({ "branch_id": br_beta })),
            Some(&desk),
        )
        .await;
    assert_eq!(bad_branch.status, StatusCode::BAD_REQUEST);

    let bad_conv = app
        .call(
            Method::PATCH,
            &format!("/leads/{lead_id}"),
            Some(json!({ "status": "converted" })),
            Some(&desk),
        )
        .await;
    assert_eq!(bad_conv.status, StatusCode::BAD_REQUEST);

    let instr_patch = app
        .call(
            Method::PATCH,
            &format!("/leads/{lead_id}"),
            Some(json!({ "priority": 5 })),
            Some(&teacher),
        )
        .await;
    assert_eq!(instr_patch.status, StatusCode::FORBIDDEN);

    let patched = app
        .call(
            Method::PATCH,
            &format!("/leads/{lead_id}"),
            Some(json!({
                "opportunity_name": "Kathak Intensive",
                "society": "Eldeco Aamantran",
                "priority": 5,
                "expected_revenue_paise": 450000,
                "status": "qualified"
            })),
            Some(&desk),
        )
        .await;
    assert_eq!(patched.status, StatusCode::OK, "{:?}", patched.json);
    assert_eq!(patched.json["status"], "qualified");
    assert_eq!(patched.json["priority"], 5);

    // 2. Trial sessions list + POST /leads/{id}/trial + Instructor marks trial attended.
    let trial_sessions = app
        .call(Method::GET, "/leads/trial-sessions", None, Some(&desk))
        .await;
    assert_eq!(
        trial_sessions.status,
        StatusCode::OK,
        "{:?}",
        trial_sessions.json
    );
    let sessions_arr = trial_sessions.json.as_array().unwrap();
    assert!(!sessions_arr.is_empty());
    let today_session_id = sessions_arr[0]["id"].as_str().unwrap().to_string();

    let foreign_trial = app
        .call(
            Method::POST,
            &format!("/leads/{lead_id}/trial"),
            Some(json!({ "session_id": foreign_session_id })),
            Some(&desk),
        )
        .await;
    assert_eq!(foreign_trial.status, StatusCode::NOT_FOUND);

    let booked = app
        .call(
            Method::POST,
            &format!("/leads/{lead_id}/trial"),
            Some(json!({ "session_id": today_session_id })),
            Some(&desk),
        )
        .await;
    assert_eq!(booked.status, StatusCode::OK, "{:?}", booked.json);
    assert_eq!(booked.json["status"], "trial_booked");
    assert_eq!(booked.json["trial_session_id"], today_session_id);

    let session_detail = app
        .call(
            Method::GET,
            &format!("/sessions/{today_session_id}"),
            None,
            Some(&teacher),
        )
        .await;
    assert_eq!(session_detail.status, StatusCode::OK);
    assert_eq!(session_detail.json["trials"].as_array().unwrap().len(), 1);

    let marked_trial = app
        .call(
            Method::PUT,
            &format!("/sessions/{today_session_id}/trials/{lead_id}"),
            Some(json!({ "outcome": "attended" })),
            Some(&teacher),
        )
        .await;
    assert_eq!(
        marked_trial.status,
        StatusCode::OK,
        "{:?}",
        marked_trial.json
    );

    let list_after = app.call(Method::GET, "/leads", None, Some(&desk)).await;
    let found = list_after
        .json
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["id"] == lead_id)
        .unwrap();
    assert_eq!(found["status"], "trial_attended");
    assert_eq!(found["trial_outcome"], "attended");

    // 3. GET /leads/analytics checks role capability boundaries.
    let desk_an = app
        .call(Method::GET, "/leads/analytics", None, Some(&desk))
        .await;
    assert_eq!(desk_an.status, StatusCode::OK, "{:?}", desk_an.json);
    assert!(desk_an.json["total_open_pipeline_paise"].is_null());

    let owner_an = app
        .call(Method::GET, "/leads/analytics", None, Some(&owner))
        .await;
    assert_eq!(owner_an.status, StatusCode::OK, "{:?}", owner_an.json);
    assert_eq!(owner_an.json["total_open_pipeline_paise"], 450000);

    let instr_an = app
        .call(Method::GET, "/leads/analytics", None, Some(&teacher))
        .await;
    assert_eq!(instr_an.status, StatusCode::FORBIDDEN);
}
