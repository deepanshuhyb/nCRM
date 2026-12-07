//! Team and students through the HTTP API: roles, bad input, other studios.

mod common;

use axum::http::{Method, StatusCode};
use common::{hire, studio, TestApp};
use ncrm_core::db::MIGRATOR;
use ncrm_core::staff::StaffRole;
use serde_json::{json, Value};
use sqlx::PgPool;

const OWNER: &str = "+919800000001";
const MANAGER: &str = "+919800000002";
const DESK: &str = "+919800000003";
const TEACHER: &str = "+919800000004";

async fn setup(pool: &PgPool) -> TestApp {
    let alpha = studio(pool, "alpha").await;
    hire(pool, &alpha, OWNER, StaffRole::Owner).await;
    hire(pool, &alpha, MANAGER, StaffRole::Manager).await;
    hire(pool, &alpha, DESK, StaffRole::FrontDesk).await;
    hire(pool, &alpha, TEACHER, StaffRole::Instructor).await;
    TestApp::new(pool.clone())
}

fn new_student() -> Value {
    json!({
        "name": "Aarav Sharma",
        "date_of_birth": "2015-03-04",
        "notes": "Shy at first",
        "contacts": [
            { "name": "Priya Sharma", "phone": "98111 22233", "relation": "mother" },
            { "name": "Rohit Sharma", "phone": "98111 22234", "relation": "father" }
        ]
    })
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn front_desk_runs_students_end_to_end(pool: PgPool) {
    let app = setup(&pool).await;
    let (_, desk) = app.sign_in(DESK).await;

    let created = app
        .call(Method::POST, "/students", Some(new_student()), Some(&desk))
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:?}", created.json);
    assert_eq!(created.json["date_of_birth"], "2015-03-04");
    assert_eq!(created.json["status"], "active");
    let contacts = created.json["contacts"].as_array().unwrap();
    assert_eq!(contacts.len(), 2);
    assert_eq!(contacts[0]["phone"], "+919811122233");
    assert_eq!(contacts[0]["is_primary"], true);
    let id = created.json["id"].as_str().unwrap().to_string();

    let list = app
        .call(Method::GET, "/students?q=aarav", None, Some(&desk))
        .await;
    assert_eq!(list.status, StatusCode::OK);
    assert_eq!(list.json["total"], 1);
    assert_eq!(
        list.json["items"][0]["primary_contact_name"],
        "Priya Sharma"
    );

    let edited = app
        .call(
            Method::PUT,
            &format!("/students/{id}"),
            Some(json!({ "name": "Aarav S.", "date_of_birth": null, "branch_id": null, "status": "paused", "notes": null, "joined_on": "2024-03-03" })),
            Some(&desk),
        )
        .await;
    assert_eq!(edited.status, StatusCode::OK, "{:?}", edited.json);
    assert_eq!(edited.json["status"], "paused");
    assert!(edited.json["date_of_birth"].is_null());
    // Backdated: joined before the day the record was entered.
    assert_eq!(edited.json["joined_on"], "2024-03-03");
    assert!(edited.json["entered_on"].as_str().unwrap() > "2024-03-03");

    let father = contacts[1]["contact_id"].as_str().unwrap();
    let removed = app
        .call(
            Method::DELETE,
            &format!("/students/{id}/contacts/{father}"),
            None,
            Some(&desk),
        )
        .await;
    assert_eq!(removed.status, StatusCode::OK);
    assert_eq!(removed.json["contacts"].as_array().unwrap().len(), 1);

    let added = app
        .call(
            Method::POST,
            &format!("/students/{id}/contacts"),
            Some(json!({ "name": "Nani", "phone": "98111 22235", "relation": "guardian", "is_primary": true })),
            Some(&desk),
        )
        .await;
    assert_eq!(added.status, StatusCode::CREATED);
    assert_eq!(added.json["contacts"][0]["name"], "Nani");

    // Front desk can't see or change the team.
    let team = app.call(Method::GET, "/staff", None, Some(&desk)).await;
    assert_eq!(team.status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn instructors_see_the_summary_but_not_student_records(pool: PgPool) {
    let app = setup(&pool).await;
    let (_, desk) = app.sign_in(DESK).await;
    app.call(Method::POST, "/students", Some(new_student()), Some(&desk))
        .await;

    let (_, teacher) = app.sign_in(TEACHER).await;
    for (method, path, body) in [
        (Method::GET, "/students", None),
        (Method::POST, "/students", Some(new_student())),
    ] {
        let r = app.call(method, path, body, Some(&teacher)).await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{path}");
    }
    let summary = app
        .call(Method::GET, "/summary", None, Some(&teacher))
        .await;
    assert_eq!(summary.status, StatusCode::OK);
    assert_eq!(summary.json["active_students"], 1);
    assert_eq!(summary.json["active_team"], 4);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn managers_build_the_team_but_cannot_make_owners(pool: PgPool) {
    let app = setup(&pool).await;
    let (me, manager) = app.sign_in(MANAGER).await;
    let my_id = me.json["studio"]["staff_id"].as_str().unwrap().to_string();

    let owner = app
        .call(
            Method::POST,
            "/staff",
            Some(json!({ "name": "Sneaky", "phone": "9800000099", "role": "owner" })),
            Some(&manager),
        )
        .await;
    assert_eq!(owner.status, StatusCode::FORBIDDEN);
    assert_eq!(owner.error_code(), "not_allowed");

    let teacher = app
        .call(
            Method::POST,
            "/staff",
            Some(json!({ "name": "Ravi", "phone": "9800000098", "role": "instructor" })),
            Some(&manager),
        )
        .await;
    assert_eq!(teacher.status, StatusCode::CREATED, "{:?}", teacher.json);
    assert_eq!(teacher.json["phone"], "+919800000098");

    let dup = app
        .call(
            Method::POST,
            "/staff",
            Some(json!({ "name": "Ravi again", "phone": "+91 98000 00098", "role": "instructor" })),
            Some(&manager),
        )
        .await;
    assert_eq!(dup.status, StatusCode::CONFLICT);

    let promote_self = app
        .call(
            Method::PUT,
            &format!("/staff/{my_id}"),
            Some(json!({ "name": "Manager", "phone": MANAGER, "role": "owner", "branch_id": null, "active": true })),
            Some(&manager),
        )
        .await;
    assert_eq!(promote_self.status, StatusCode::FORBIDDEN);

    let list = app.call(Method::GET, "/staff", None, Some(&manager)).await;
    assert_eq!(list.json.as_array().unwrap().len(), 5);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn bad_input_gets_clear_errors(pool: PgPool) {
    let app = setup(&pool).await;
    let (_, desk) = app.sign_in(DESK).await;

    let cases = [
        json!({ "name": "", "contacts": [] }),
        json!({ "name": "X", "date_of_birth": "2999-01-01" }),
        json!({ "name": "X", "date_of_birth": "not a date" }),
        json!({ "name": "X", "contacts": [{ "name": "P", "phone": "12", "relation": "mother" }] }),
        json!({ "name": "X", "contacts": [{ "name": "P", "phone": "9811122233", "relation": "neighbour" }] }),
        json!({ "name": "X".repeat(121) }),
    ];
    for body in cases {
        let r = app
            .call(Method::POST, "/students", Some(body.clone()), Some(&desk))
            .await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(r.error_code(), "invalid_input", "{body}");
    }

    for path in [
        "/students?status=gone",
        "/students?limit=lots",
        "/students?branch_id=nope",
    ] {
        let r = app.call(Method::GET, path, None, Some(&desk)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{path}");
    }

    for path in [
        "/students/not-a-uuid",
        "/students/00000000-0000-0000-0000-000000000000",
    ] {
        let r = app.call(Method::GET, path, None, Some(&desk)).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{path}");
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn another_studios_students_are_invisible(pool: PgPool) {
    let app = setup(&pool).await;
    let beta = studio(&pool, "beta").await;
    let beta_desk = "+919800000020";
    hire(&pool, &beta, beta_desk, StaffRole::FrontDesk).await;

    let (_, desk) = app.sign_in(DESK).await;
    let created = app
        .call(Method::POST, "/students", Some(new_student()), Some(&desk))
        .await;
    let id = created.json["id"].as_str().unwrap().to_string();
    let contact = created.json["contacts"][0]["contact_id"]
        .as_str()
        .unwrap()
        .to_string();

    let (_, other) = app.sign_in(beta_desk).await;
    let get = app
        .call(Method::GET, &format!("/students/{id}"), None, Some(&other))
        .await;
    assert_eq!(get.status, StatusCode::NOT_FOUND);
    let put = app
        .call(
            Method::PUT,
            &format!("/students/{id}"),
            Some(json!({ "name": "Taken", "date_of_birth": null, "branch_id": null, "status": "left", "notes": null, "joined_on": "2024-03-03" })),
            Some(&other),
        )
        .await;
    assert_eq!(put.status, StatusCode::NOT_FOUND);
    let del = app
        .call(
            Method::DELETE,
            &format!("/students/{id}/contacts/{contact}"),
            None,
            Some(&other),
        )
        .await;
    assert_eq!(del.status, StatusCode::NOT_FOUND);
    let list = app.call(Method::GET, "/students", None, Some(&other)).await;
    assert_eq!(list.json["total"], 0);

    // And the original is untouched.
    let mine = app
        .call(Method::GET, &format!("/students/{id}"), None, Some(&desk))
        .await;
    assert_eq!(mine.json["name"], "Aarav Sharma");
    assert_eq!(mine.json["contacts"].as_array().unwrap().len(), 2);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn contacts_can_be_listed_renamed_and_merged(pool: PgPool) {
    let app = setup(&pool).await;
    let beta = studio(&pool, "beta").await;
    hire(&pool, &beta, "+919800000020", StaffRole::FrontDesk).await;

    let (_, desk) = app.sign_in(DESK).await;
    let (_, teacher) = app.sign_in(TEACHER).await;
    let (_, other) = app.sign_in("+919800000020").await;

    // Create two students: Aarav has Mom Old (primary) + Mom New (secondary);
    // Anya only has Mom Old.
    let s1 = app
        .call(
            Method::POST,
            "/students",
            Some(json!({
                "name": "Aarav Sharma",
                "contacts": [
                    { "name": "Priya Old", "phone": "98111 00001", "relation": "mother", "is_primary": true },
                    { "name": "Priya New", "phone": "98111 00002", "relation": "mother", "is_primary": false }
                ]
            })),
            Some(&desk),
        )
        .await;
    assert_eq!(s1.status, StatusCode::CREATED);
    let aarav_id = s1.json["id"].as_str().unwrap().to_string();
    let old_id = s1.json["contacts"][0]["contact_id"]
        .as_str()
        .unwrap()
        .to_string();
    let new_id = s1.json["contacts"][1]["contact_id"]
        .as_str()
        .unwrap()
        .to_string();

    let s2 = app
        .call(
            Method::POST,
            "/students",
            Some(json!({
                "name": "Anya Sharma",
                "contacts": [
                    { "name": "Priya Old", "phone": "98111 00001", "relation": "mother" }
                ]
            })),
            Some(&desk),
        )
        .await;
    assert_eq!(s2.status, StatusCode::CREATED);
    let anya_id = s2.json["id"].as_str().unwrap().to_string();

    // Instructor cannot list, rename, or merge contacts.
    let forbidden_list = app
        .call(Method::GET, "/contacts", None, Some(&teacher))
        .await;
    assert_eq!(forbidden_list.status, StatusCode::FORBIDDEN);
    let forbidden_rename = app
        .call(
            Method::PUT,
            &format!("/contacts/{new_id}"),
            Some(json!({ "name": "Priya Sharma" })),
            Some(&teacher),
        )
        .await;
    assert_eq!(forbidden_rename.status, StatusCode::FORBIDDEN);

    // Cross-studio contact looks like 404.
    let other_rename = app
        .call(
            Method::PUT,
            &format!("/contacts/{new_id}"),
            Some(json!({ "name": "Hacked" })),
            Some(&other),
        )
        .await;
    assert_eq!(other_rename.status, StatusCode::NOT_FOUND);

    // Rename propagates to linked views.
    let bad_rename = app
        .call(
            Method::PUT,
            &format!("/contacts/{new_id}"),
            Some(json!({ "name": "   " })),
            Some(&desk),
        )
        .await;
    assert_eq!(bad_rename.status, StatusCode::BAD_REQUEST);

    let renamed = app
        .call(
            Method::PUT,
            &format!("/contacts/{new_id}"),
            Some(json!({ "name": "Priya Sharma" })),
            Some(&desk),
        )
        .await;
    assert_eq!(renamed.status, StatusCode::OK, "{:?}", renamed.json);
    assert_eq!(renamed.json["name"], "Priya Sharma");

    // Self-merge refused.
    let self_merge = app
        .call(
            Method::POST,
            &format!("/contacts/{new_id}/merge"),
            Some(json!({ "source_contact_id": new_id })),
            Some(&desk),
        )
        .await;
    assert_eq!(self_merge.status, StatusCode::BAD_REQUEST);

    // Cross-studio merge refused with 404.
    let other_merge = app
        .call(
            Method::POST,
            &format!("/contacts/{new_id}/merge"),
            Some(json!({ "source_contact_id": old_id })),
            Some(&other),
        )
        .await;
    assert_eq!(other_merge.status, StatusCode::NOT_FOUND);

    // Merge old_id into new_id.
    let merged = app
        .call(
            Method::POST,
            &format!("/contacts/{new_id}/merge"),
            Some(json!({ "source_contact_id": old_id })),
            Some(&desk),
        )
        .await;
    assert_eq!(merged.status, StatusCode::OK, "{:?}", merged.json);
    assert_eq!(merged.json["student_count"], 2);

    // Aarav keeps one contact (Priya Sharma), promoted to primary because old was primary.
    let aarav = app
        .call(
            Method::GET,
            &format!("/students/{aarav_id}"),
            None,
            Some(&desk),
        )
        .await;
    assert_eq!(aarav.json["contacts"].as_array().unwrap().len(), 1);
    assert_eq!(aarav.json["contacts"][0]["contact_id"], new_id);
    assert_eq!(aarav.json["contacts"][0]["name"], "Priya Sharma");
    assert_eq!(aarav.json["contacts"][0]["is_primary"], true);

    // Anya now points to new_id too.
    let anya = app
        .call(
            Method::GET,
            &format!("/students/{anya_id}"),
            None,
            Some(&desk),
        )
        .await;
    assert_eq!(anya.json["contacts"].as_array().unwrap().len(), 1);
    assert_eq!(anya.json["contacts"][0]["contact_id"], new_id);

    // Search contacts finds only the surviving contact.
    let search = app
        .call(Method::GET, "/contacts?q=00001", None, Some(&desk))
        .await;
    assert_eq!(search.status, StatusCode::OK);
    assert_eq!(search.json.as_array().unwrap().len(), 0);
    let search_new = app
        .call(Method::GET, "/contacts?q=Priya", None, Some(&desk))
        .await;
    assert_eq!(search_new.json.as_array().unwrap().len(), 1);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn branches_and_studio_can_be_updated_with_guards(pool: PgPool) {
    let app = setup(&pool).await;
    let beta = studio(&pool, "beta").await;
    hire(&pool, &beta, "+919800000020", StaffRole::Owner).await;

    let (_, owner) = app.sign_in(OWNER).await;
    let (_, desk) = app.sign_in(DESK).await;
    let (_, other_owner) = app.sign_in("+919800000020").await;

    let b1 = app
        .call(
            Method::POST,
            "/branches",
            Some(json!({ "name": "Hauz Khas", "address": "Old addr" })),
            Some(&owner),
        )
        .await;
    assert_eq!(b1.status, StatusCode::CREATED);
    let b1_id = b1.json["id"].as_str().unwrap().to_string();

    app.call(
        Method::POST,
        "/billing/subscribe",
        Some(json!({ "plan_code": "growth" })),
        Some(&owner),
    )
    .await;

    let b2 = app
        .call(
            Method::POST,
            "/branches",
            Some(json!({ "name": "Noida 18" })),
            Some(&owner),
        )
        .await;
    assert_eq!(b2.status, StatusCode::CREATED);

    // Front desk cannot edit branch or studio.
    let desk_branch = app
        .call(
            Method::PUT,
            &format!("/branches/{b1_id}"),
            Some(json!({ "name": "HK", "address": null, "active": true })),
            Some(&desk),
        )
        .await;
    assert_eq!(desk_branch.status, StatusCode::FORBIDDEN);
    let desk_studio = app
        .call(
            Method::PUT,
            "/studio",
            Some(json!({ "name": "Nope", "timezone": "Asia/Kolkata" })),
            Some(&desk),
        )
        .await;
    assert_eq!(desk_studio.status, StatusCode::FORBIDDEN);

    // Cross-studio branch edit returns 404.
    let cross = app
        .call(
            Method::PUT,
            &format!("/branches/{b1_id}"),
            Some(json!({ "name": "HK", "address": null, "active": true })),
            Some(&other_owner),
        )
        .await;
    assert_eq!(cross.status, StatusCode::NOT_FOUND);

    // Duplicate branch name returns 409.
    let dup = app
        .call(
            Method::PUT,
            &format!("/branches/{b1_id}"),
            Some(json!({ "name": "Noida 18", "address": null, "active": true })),
            Some(&owner),
        )
        .await;
    assert_eq!(dup.status, StatusCode::CONFLICT);

    // Cannot close branch while an active class uses it.
    let batch = app
        .call(
            Method::POST,
            "/batches",
            Some(json!({
                "name": "Hip-hop",
                "branch_id": b1_id,
                "slots": [{ "weekday": 1, "starts_at": "18:00", "ends_at": "19:00" }]
            })),
            Some(&owner),
        )
        .await;
    assert_eq!(batch.status, StatusCode::CREATED);
    let close_busy = app
        .call(
            Method::PUT,
            &format!("/branches/{b1_id}"),
            Some(json!({ "name": "Hauz Khas", "address": "New addr", "active": false })),
            Some(&owner),
        )
        .await;
    assert_eq!(close_busy.status, StatusCode::BAD_REQUEST);

    // Rename & address update works.
    let edited = app
        .call(
            Method::PUT,
            &format!("/branches/{b1_id}"),
            Some(json!({ "name": "Hauz Khas Main", "address": "Aurobindo Marg", "active": true })),
            Some(&owner),
        )
        .await;
    assert_eq!(edited.status, StatusCode::OK, "{:?}", edited.json);
    assert_eq!(edited.json["name"], "Hauz Khas Main");
    assert_eq!(edited.json["address"], "Aurobindo Marg");

    // Studio read & update validates timezone.
    let studio_get = app.call(Method::GET, "/studio", None, Some(&desk)).await;
    assert_eq!(studio_get.status, StatusCode::OK);
    assert_eq!(studio_get.json["name"], "Studio alpha");

    let bad_tz = app
        .call(
            Method::PUT,
            "/studio",
            Some(json!({ "name": "Rhythm House", "timezone": "Mars/Olympus" })),
            Some(&owner),
        )
        .await;
    assert_eq!(bad_tz.status, StatusCode::BAD_REQUEST);

    let studio_put = app
        .call(
            Method::PUT,
            "/studio",
            Some(json!({ "name": "Rhythm House", "timezone": "Asia/Kolkata" })),
            Some(&owner),
        )
        .await;
    assert_eq!(studio_put.status, StatusCode::OK, "{:?}", studio_put.json);
    assert_eq!(studio_put.json["name"], "Rhythm House");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn dpdp_parental_consent_optimistic_locking_and_erasure_job(pool: PgPool) {
    let app = setup(&pool).await;
    let (_, owner) = app.sign_in(OWNER).await;
    let (_, manager) = app.sign_in(MANAGER).await;
    let (_, desk) = app.sign_in(DESK).await;

    // 1. Create under-18 student + sibling sharing parent phone + orphan contact.
    let s1 = app
        .call(
            Method::POST,
            "/students",
            Some(json!({
                "name": "Meera Kid",
                "date_of_birth": "2016-05-10",
                "contacts": [
                    { "name": "Mom Shared", "phone": "+919811122233", "relation": "mother", "is_primary": true },
                    { "name": "Uncle Unique", "phone": "+919811122244", "relation": "guardian" }
                ]
            })),
            Some(&desk),
        )
        .await;
    assert_eq!(s1.status, StatusCode::CREATED, "{:?}", s1.json);
    assert_eq!(s1.json["parental_consent_status"], "pending");
    assert_eq!(s1.json["version"], 1);
    let meera_id = s1.json["id"].as_str().unwrap().to_string();
    let mom_id = s1.json["contacts"][0]["contact_id"]
        .as_str()
        .unwrap()
        .to_string();

    let s2 = app
        .call(
            Method::POST,
            "/students",
            Some(json!({
                "name": "Rohan Sibling",
                "date_of_birth": "2018-02-01",
                "contacts": [
                    { "name": "Mom Shared", "phone": "+919811122233", "relation": "mother", "is_primary": true }
                ]
            })),
            Some(&desk),
        )
        .await;
    assert_eq!(s2.status, StatusCode::CREATED);

    // Record verifiable DPDP parental consent using guardian contact.
    let verified = app
        .call(
            Method::POST,
            &format!("/students/{meera_id}/consent"),
            Some(json!({
                "guardian_contact_id": mom_id,
                "method": "whatsapp_otp",
                "status": "verified",
                "proof_note": "OTP confirmed by guardian"
            })),
            Some(&desk),
        )
        .await;
    assert_eq!(verified.status, StatusCode::OK, "{:?}", verified.json);
    assert_eq!(verified.json["parental_consent_status"], "verified");

    // 2. Optimistic locking: update with current version succeeds -> bumps version; stale version -> 409 Conflict.
    let v1 = verified.json["version"].as_i64().unwrap();
    let joined_on = verified.json["joined_on"].as_str().unwrap().to_string();
    let upd1 = app
        .call(
            Method::PUT,
            &format!("/students/{meera_id}"),
            Some(json!({
                "name": "Meera K.",
                "date_of_birth": "2016-05-10",
                "status": "active",
                "joined_on": joined_on,
                "version": v1
            })),
            Some(&desk),
        )
        .await;
    assert_eq!(upd1.status, StatusCode::OK, "{:?}", upd1.json);
    assert_eq!(upd1.json["version"], v1 + 1);

    let stale = app
        .call(
            Method::PUT,
            &format!("/students/{meera_id}"),
            Some(json!({
                "name": "Stale Edit",
                "date_of_birth": "2016-05-10",
                "status": "active",
                "joined_on": joined_on,
                "version": v1
            })),
            Some(&desk),
        )
        .await;
    assert_eq!(stale.status, StatusCode::CONFLICT);

    // 3. Audited owner-role erasure job refuses manager/desk, scrubs student & orphan contact, keeps shared sibling contact.
    for non_owner in [&desk, &manager] {
        let denied = app
            .call(
                Method::POST,
                "/erasure-jobs",
                Some(json!({ "student_id": meera_id, "reason": "Parent request" })),
                Some(non_owner),
            )
            .await;
        assert_eq!(denied.status, StatusCode::FORBIDDEN);
    }
    let erased = app
        .call(
            Method::POST,
            "/erasure-jobs",
            Some(json!({ "student_id": meera_id, "reason": "Parent DPDP erasure request" })),
            Some(&owner),
        )
        .await;
    assert_eq!(erased.status, StatusCode::OK, "{:?}", erased.json);
    let after = app
        .call(
            Method::GET,
            &format!("/students/{meera_id}"),
            None,
            Some(&desk),
        )
        .await;
    assert_eq!(after.json["status"], "left");
    assert!(!after.json["name"].as_str().unwrap().contains("Meera"));
    assert_eq!(after.json["contacts"].as_array().unwrap().len(), 0);
    // Shared sibling's contact still exists, orphan contact removed.
    let contacts = app.call(Method::GET, "/contacts", None, Some(&desk)).await;
    let phones: Vec<&str> = contacts
        .json
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["phone"].as_str().unwrap())
        .collect();
    assert!(phones.contains(&"+919811122233"), "{phones:?}");
    assert!(!phones.contains(&"+919811122244"), "{phones:?}");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn events_makeup_credits_and_progress_tracking(pool: PgPool) {
    let app = setup(&pool).await;
    let (_, owner) = app.sign_in(OWNER).await;
    let (_, desk) = app.sign_in(DESK).await;
    let (_, teacher) = app.sign_in(TEACHER).await;

    let b = app
        .call(
            Method::POST,
            "/branches",
            Some(json!({ "name": "South" })),
            Some(&owner),
        )
        .await
        .json["id"]
        .as_str()
        .unwrap()
        .to_string();
    let tid: uuid::Uuid =
        sqlx::query_scalar("SELECT id FROM staff WHERE role = 'instructor' LIMIT 1")
            .fetch_one(&pool)
            .await
            .unwrap();
    let batch = app
        .call(
            Method::POST,
            "/batches",
            Some(json!({
                "name": "Kathak",
                "branch_id": b,
                "instructor_id": tid,
                "slots": (1..=7).map(|w| json!({ "weekday": w, "starts_at": "17:00", "ends_at": "18:00" })).collect::<Vec<_>>()
            })),
            Some(&owner),
        )
        .await;
    let batch_id = batch.json["id"].as_str().unwrap().to_string();
    let batch_v = batch.json["version"].as_i64().unwrap();
    // Stale version edit on batch returns 409 Conflict.
    assert_eq!(
        app.call(
            Method::PUT,
            &format!("/batches/{batch_id}"),
            Some(json!({
                "name": "Stale",
                "branch_id": b,
                "active": true,
                "starts_on": batch.json["starts_on"],
                "slots": batch.json["slots"],
                "version": batch_v + 5
            })),
            Some(&owner),
        )
        .await
        .status,
        StatusCode::CONFLICT
    );

    let kid = app
        .call(
            Method::POST,
            "/students",
            Some(json!({ "name": "Zoya" })),
            Some(&desk),
        )
        .await
        .json["id"]
        .as_str()
        .unwrap()
        .to_string();
    app.call(
        Method::POST,
        &format!("/students/{kid}/enrollments"),
        Some(json!({ "batch_id": batch_id })),
        Some(&desk),
    )
    .await;

    // 1. Events / workshops with capacity & fee charge on registration.
    let ev = app
        .call(
            Method::POST,
            "/events",
            Some(json!({
                "title": "Annual Showcase",
                "branch_id": b,
                "event_date": "2026-12-15",
                "starts_at": "16:00",
                "ends_at": "19:00",
                "capacity": 1,
                "fee_paise": 50000
            })),
            Some(&owner),
        )
        .await;
    assert_eq!(ev.status, StatusCode::CREATED, "{:?}", ev.json);
    let ev_id = ev.json["id"].as_str().unwrap().to_string();
    let reg = app
        .call(
            Method::POST,
            &format!("/events/{ev_id}/register"),
            Some(json!({ "student_id": kid })),
            Some(&desk),
        )
        .await;
    assert_eq!(reg.status, StatusCode::CREATED, "{:?}", reg.json);
    let kid_fees = app
        .call(
            Method::GET,
            &format!("/students/{kid}/fees"),
            None,
            Some(&desk),
        )
        .await;
    assert_eq!(kid_fees.json["due_paise"], 50000);

    // 2. Make-up credit tied idempotently to an excused absence.
    let sess_id = app
        .call(Method::GET, "/sessions", None, Some(&desk))
        .await
        .json[0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let marked = app
        .call(
            Method::PUT,
            &format!("/sessions/{sess_id}/attendance"),
            Some(json!({ "marks": [{ "student_id": kid, "status": "excused" }] })),
            Some(&desk),
        )
        .await;
    assert_eq!(marked.status, StatusCode::OK, "{:?}", marked.json);
    let att_id: uuid::Uuid =
        sqlx::query_scalar("SELECT id FROM attendance WHERE session_id = $1::uuid LIMIT 1")
            .bind(&sess_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    let mk = app
        .call(
            Method::POST,
            &format!("/students/{kid}/credits/makeup"),
            Some(json!({ "attendance_id": att_id, "reason": "Excused make-up" })),
            Some(&owner),
        )
        .await;
    assert_eq!(mk.status, StatusCode::CREATED, "{:?}", mk.json);
    assert_eq!(mk.json["available"], 1);
    // Second make-up for same absence refused cleanly.
    assert_eq!(
        app.call(
            Method::POST,
            &format!("/students/{kid}/credits/makeup"),
            Some(json!({ "attendance_id": att_id, "reason": "Duplicate" })),
            Some(&owner),
        )
        .await
        .status,
        StatusCode::CONFLICT
    );

    // 3. Progress tracking recorded by teacher/staff.
    let prog = app
        .call(
            Method::POST,
            &format!("/students/{kid}/progress"),
            Some(json!({
                "batch_id": batch_id,
                "skill": "Tatkaar footwork",
                "level": "proficient",
                "notes": "Steady laya across 16 beats"
            })),
            Some(&teacher),
        )
        .await;
    assert_eq!(prog.status, StatusCode::CREATED, "{:?}", prog.json);
    let list_p = app
        .call(
            Method::GET,
            &format!("/students/{kid}/progress"),
            None,
            Some(&teacher),
        )
        .await;
    assert_eq!(list_p.json.as_array().unwrap().len(), 1);
}
