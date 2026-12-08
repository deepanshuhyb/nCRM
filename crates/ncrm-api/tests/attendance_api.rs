//! Attendance through the HTTP API: the day, marking, roles, another studio.

mod common;

use axum::http::{Method, StatusCode};
use common::{branch, hire, studio, TestApp};
use ncrm_core::db::MIGRATOR;
use ncrm_core::staff::StaffRole;
use serde_json::{json, Value};
use sqlx::PgPool;

const OWNER: &str = "+919800000001";
const DESK: &str = "+919800000003";
const TEACHER: &str = "+919800000004";
const OTHER_TEACHER: &str = "+919800000005";
const ELSEWHERE: &str = "+919800000009";

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_day_of_attendance(pool: PgPool) {
    let alpha = studio(&pool, "alpha").await;
    for (phone, role) in [
        (OWNER, StaffRole::Owner),
        (DESK, StaffRole::FrontDesk),
        (TEACHER, StaffRole::Instructor),
        (OTHER_TEACHER, StaffRole::Instructor),
    ] {
        hire(&pool, &alpha, phone, role).await;
    }
    branch(&pool, &alpha, "North").await;
    let beta = studio(&pool, "beta").await;
    hire(&pool, &beta, ELSEWHERE, StaffRole::Owner).await;
    let app = TestApp::new(pool.clone());
    let owner = app.sign_in(OWNER).await.1;
    let desk = app.sign_in(DESK).await.1;
    let teacher = app.sign_in(TEACHER).await.1;
    let other_teacher = app.sign_in(OTHER_TEACHER).await.1;
    let elsewhere = app.sign_in(ELSEWHERE).await.1;
    let get = |path: String, who: String| {
        let app = &app;
        async move { app.call(Method::GET, &path, None, Some(&who)).await }
    };
    let send = |method: Method, path: String, body: Value, who: String| {
        let app = &app;
        async move { app.call(method, &path, Some(body), Some(&who)).await }
    };

    let north = get("/branches".into(), owner.clone()).await.json[0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let staff = get("/staff".into(), owner.clone()).await.json;
    let teacher_id = staff
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["phone"] == TEACHER)
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    // A class every day just after midnight, so today's is already over.
    let slots: Vec<Value> = (1..=7)
        .map(|d| json!({ "weekday": d, "starts_at": "00:00", "ends_at": "00:01" }))
        .collect();
    let class = send(
        Method::POST,
        "/batches".into(),
        json!({ "name": "Hip-hop", "branch_id": north, "instructor_id": teacher_id, "slots": slots }),
        owner.clone(),
    )
    .await;
    assert_eq!(class.status, StatusCode::CREATED, "{:?}", class.json);
    let batch = class.json["id"].as_str().unwrap().to_string();
    let mut kids = Vec::new();
    for name in ["Aarav", "Bela"] {
        let id = send(
            Method::POST,
            "/students".into(),
            json!({ "name": name }),
            desk.clone(),
        )
        .await
        .json["id"]
            .as_str()
            .unwrap()
            .to_string();
        send(
            Method::POST,
            format!("/students/{id}/enrollments"),
            json!({ "batch_id": batch }),
            desk.clone(),
        )
        .await;
        kids.push(id);
    }

    // The day: one class, two expected, nobody marked, already over.
    let day = get("/sessions".into(), teacher.clone()).await;
    assert_eq!(day.status, StatusCode::OK, "{:?}", day.json);
    let s = &day.json[0];
    assert_eq!(
        (
            s["expected"].as_i64(),
            s["unmarked"].as_i64(),
            s["ended"].as_bool()
        ),
        (Some(2), Some(2), Some(true))
    );
    assert_eq!(s["starts_at"], "00:00");
    let id = s["id"].as_str().unwrap().to_string();
    let summary = get("/summary".into(), desk.clone()).await.json;
    assert_eq!(
        (
            summary["classes_today"].as_i64(),
            summary["unmarked"].as_i64()
        ),
        (Some(1), Some(1))
    );
    assert_eq!(
        get("/sessions?date=2099-01-01".into(), desk.clone())
            .await
            .status,
        StatusCode::BAD_REQUEST
    );

    // The teacher marks; both pay with credits and have none, so they owe.
    let marks = json!({ "marks": [
        { "student_id": kids[0], "status": "present" },
        { "student_id": kids[1], "status": "absent" }
    ]});
    let other = send(
        Method::PUT,
        format!("/sessions/{id}/attendance"),
        marks.clone(),
        other_teacher.clone(),
    )
    .await;
    assert_eq!(other.status, StatusCode::FORBIDDEN);
    assert_eq!(
        get(format!("/sessions/{id}"), other_teacher.clone())
            .await
            .json["roster"],
        Value::Null
    );
    let marked = send(
        Method::PUT,
        format!("/sessions/{id}/attendance"),
        marks,
        teacher.clone(),
    )
    .await;
    assert_eq!(marked.status, StatusCode::OK, "{:?}", marked.json);
    assert_eq!(
        (
            marked.json["came"].as_i64(),
            marked.json["away"].as_i64(),
            marked.json["unmarked"].as_i64()
        ),
        (Some(1), Some(1), Some(0))
    );
    assert_eq!(marked.json["roster"][0]["owes_credit"], true);
    let bad = send(
        Method::PUT,
        format!("/sessions/{id}/attendance"),
        json!({ "marks": [{ "student_id": kids[0], "status": "vanished" }] }),
        teacher.clone(),
    )
    .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);

    // Teacher checks in; only the front desk cancels.
    let checked = send(
        Method::PUT,
        format!("/sessions/{id}/teacher"),
        json!({ "present": true }),
        teacher.clone(),
    )
    .await;
    assert_eq!(checked.json["teacher_present"], true);
    let r = send(
        Method::POST,
        format!("/sessions/{id}/cancel"),
        json!({ "reason": "Rain" }),
        teacher.clone(),
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = send(
        Method::POST,
        format!("/sessions/{id}/cancel"),
        json!({ "reason": "Rain" }),
        desk.clone(),
    )
    .await;
    assert_eq!(r.json["status"], "cancelled");
    let r = send(
        Method::POST,
        format!("/sessions/{id}/restore"),
        json!({}),
        desk.clone(),
    )
    .await;
    assert_eq!(r.json["status"], "scheduled");

    // Alerts and a student's history.
    let alerts = get("/attendance/alerts".into(), desk.clone()).await;
    assert_eq!(alerts.status, StatusCode::OK);
    assert!(
        alerts.json["unmarked"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["id"] == id.as_str()),
        "restored and unmarked again"
    );
    assert_eq!(
        get(format!("/students/{}/attendance", kids[0]), teacher.clone())
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        get(format!("/students/{}/attendance", kids[0]), desk.clone())
            .await
            .status,
        StatusCode::OK
    );

    // Another studio.
    assert_eq!(
        get("/sessions".into(), elsewhere.clone()).await.json,
        json!([])
    );
    assert_eq!(
        get(format!("/sessions/{id}"), elsewhere.clone())
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    let r = send(
        Method::PUT,
        format!("/sessions/{id}/attendance"),
        json!({ "marks": [] }),
        elsewhere.clone(),
    )
    .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn future_bookings_reschedule_and_breaks_through_http(pool: PgPool) {
    let alpha = studio(&pool, "alpha").await;
    for (phone, role) in [
        (OWNER, StaffRole::Owner),
        (DESK, StaffRole::FrontDesk),
        (TEACHER, StaffRole::Instructor),
    ] {
        hire(&pool, &alpha, phone, role).await;
    }
    branch(&pool, &alpha, "North").await;
    let beta = studio(&pool, "beta").await;
    hire(&pool, &beta, ELSEWHERE, StaffRole::Owner).await;
    let app = TestApp::new(pool.clone());
    let owner = app.sign_in(OWNER).await.1;
    let desk = app.sign_in(DESK).await.1;
    let teacher = app.sign_in(TEACHER).await.1;
    let elsewhere = app.sign_in(ELSEWHERE).await.1;

    let get = |path: String, who: String| {
        let app = &app;
        async move { app.call(Method::GET, &path, None, Some(&who)).await }
    };
    let send = |method: Method, path: String, body: Option<Value>, who: String| {
        let app = &app;
        async move { app.call(method, &path, body, Some(&who)).await }
    };

    let branches = get("/branches".into(), owner.clone()).await.json;
    let north = branches[0]["id"].as_str().unwrap().to_string();
    let room = send(
        Method::POST,
        format!("/branches/{north}/rooms"),
        Some(json!({ "name": "Main Hall", "capacity": 10 })),
        owner.clone(),
    )
    .await
    .json["id"]
        .as_str()
        .unwrap()
        .to_string();
    let slots: Vec<Value> = (1..=7)
        .map(|d| json!({ "weekday": d, "starts_at": "18:00", "ends_at": "19:00" }))
        .collect();
    let batch = send(
        Method::POST,
        "/batches".into(),
        Some(json!({
            "name": "Salsa",
            "branch_id": north,
            "room_id": room,
            "capacity": 2,
            "drop_in_capacity": 1,
            "slots": slots
        })),
        owner.clone(),
    )
    .await
    .json["id"]
        .as_str()
        .unwrap()
        .to_string();

    let today = get("/summary".into(), desk.clone()).await.json["today"]
        .as_str()
        .unwrap()
        .to_string();
    let today_d = time::Date::parse(
        &today,
        &time::format_description::well_known::Iso8601::DEFAULT,
    )
    .unwrap();
    let tomorrow = (today_d + time::Duration::days(1)).to_string();
    let day_after = (today_d + time::Duration::days(2)).to_string();

    let s_member = send(
        Method::POST,
        "/students".into(),
        Some(json!({ "name": "Mira" })),
        desk.clone(),
    )
    .await
    .json["id"]
        .as_str()
        .unwrap()
        .to_string();
    send(
        Method::POST,
        format!("/students/{s_member}/enrollments"),
        Some(json!({ "batch_id": batch })),
        desk.clone(),
    )
    .await;
    let s_guest1 = send(
        Method::POST,
        "/students".into(),
        Some(json!({ "name": "Rohan" })),
        desk.clone(),
    )
    .await
    .json["id"]
        .as_str()
        .unwrap()
        .to_string();
    let s_guest2 = send(
        Method::POST,
        "/students".into(),
        Some(json!({ "name": "Tina" })),
        desk.clone(),
    )
    .await
    .json["id"]
        .as_str()
        .unwrap()
        .to_string();

    // Extra session endpoint & role check.
    assert_eq!(
        send(
            Method::POST,
            "/sessions".into(),
            Some(json!({
                "batch_id": batch,
                "on_date": day_after,
                "starts_at": "16:00",
                "ends_at": "17:00"
            })),
            teacher.clone()
        )
        .await
        .status,
        StatusCode::FORBIDDEN
    );
    let extra = send(
        Method::POST,
        "/sessions".into(),
        Some(json!({
            "batch_id": batch,
            "on_date": day_after,
            "starts_at": "16:00",
            "ends_at": "17:00"
        })),
        desk.clone(),
    )
    .await;
    assert_eq!(extra.status, StatusCode::CREATED, "{:?}", extra.json);
    let extra_id = extra.json["id"].as_str().unwrap().to_string();

    // Reschedule endpoint & clash check.
    let resched = send(
        Method::PUT,
        format!("/sessions/{extra_id}"),
        Some(json!({
            "on_date": day_after,
            "starts_at": "16:30",
            "ends_at": "17:30",
            "room_id": room,
            "instructor_id": null
        })),
        desk.clone(),
    )
    .await;
    assert_eq!(resched.status, StatusCode::OK, "{:?}", resched.json);
    assert_eq!(resched.json["starts_at"], "16:30");

    // Future day booking + waitlist + promotion + alerts safety.
    let fut = get(format!("/sessions?date={tomorrow}"), desk.clone()).await;
    assert_eq!(fut.status, StatusCode::OK, "{:?}", fut.json);
    let fut_id = fut.json[0]["id"].as_str().unwrap().to_string();
    let b1 = send(
        Method::POST,
        format!("/sessions/{fut_id}/bookings"),
        Some(json!({ "student_id": s_guest1 })),
        desk.clone(),
    )
    .await;
    assert_eq!(b1.status, StatusCode::CREATED, "{:?}", b1.json);
    assert_eq!(b1.json["booking"]["status"], "booked");
    let b1_id = b1.json["booking"]["id"].as_str().unwrap().to_string();
    let b2 = send(
        Method::POST,
        format!("/sessions/{fut_id}/bookings"),
        Some(json!({ "student_id": s_guest2 })),
        desk.clone(),
    )
    .await;
    assert_eq!(b2.status, StatusCode::CREATED, "{:?}", b2.json);
    assert_eq!(b2.json["booking"]["status"], "waitlisted");

    // Cancel booking 1 -> booking 2 promoted.
    let del_b1 = send(
        Method::DELETE,
        format!("/bookings/{b1_id}"),
        None,
        desk.clone(),
    )
    .await;
    assert_eq!(del_b1.status, StatusCode::OK, "{:?}", del_b1.json);
    assert_eq!(del_b1.json["promoted_student_id"], s_guest2);

    // Student break API & role checks + cross-studio 404.
    assert_eq!(
        send(
            Method::POST,
            format!("/students/{s_member}/breaks"),
            Some(json!({ "starts_on": today, "ends_on": tomorrow, "reason": "Holiday" })),
            teacher.clone()
        )
        .await
        .status,
        StatusCode::FORBIDDEN
    );
    let br = send(
        Method::POST,
        format!("/students/{s_member}/breaks"),
        Some(json!({ "starts_on": today, "ends_on": tomorrow, "reason": "Holiday" })),
        desk.clone(),
    )
    .await;
    assert_eq!(br.status, StatusCode::CREATED, "{:?}", br.json);
    let br_id = br.json["id"].as_str().unwrap().to_string();
    assert_eq!(
        get(format!("/students/{s_member}/breaks"), elsewhere.clone())
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    let del_br = send(
        Method::DELETE,
        format!("/breaks/{br_id}"),
        None,
        desk.clone(),
    )
    .await;
    assert_eq!(del_br.status, StatusCode::OK, "{:?}", del_br.json);

    // Phase C: Teacher attendance summary & leaves role boundaries
    let sum_desk = get("/attendance/teachers/summary".into(), desk.clone()).await;
    assert_eq!(sum_desk.status, StatusCode::OK, "{:?}", sum_desk.json);
    assert!(!sum_desk.json["instructors"].as_array().unwrap().is_empty());

    let sum_teacher = get("/attendance/teachers/summary".into(), teacher.clone()).await;
    assert_eq!(sum_teacher.status, StatusCode::OK);
    assert_eq!(sum_teacher.json["instructors"].as_array().unwrap().len(), 1);

    let bad_leave = send(
        Method::POST,
        "/attendance/teachers/leaves".into(),
        Some(json!({ "staff_id": uuid::Uuid::new_v4(), "leave_date": today })),
        teacher.clone(),
    )
    .await;
    assert_eq!(bad_leave.status, StatusCode::FORBIDDEN);

    let own_leave = send(
        Method::POST,
        "/attendance/teachers/leaves".into(),
        Some(json!({ "leave_date": today, "reason": "Personal" })),
        teacher.clone(),
    )
    .await;
    assert_eq!(
        own_leave.status,
        StatusCode::CREATED,
        "{:?}",
        own_leave.json
    );
    let leave_id = own_leave.json["id"].as_str().unwrap().to_string();

    let foreign_del = app
        .call(
            Method::DELETE,
            &format!("/attendance/teachers/leaves/{leave_id}"),
            None,
            Some(&elsewhere),
        )
        .await;
    assert_eq!(foreign_del.status, StatusCode::NOT_FOUND);

    let ok_del = app
        .call(
            Method::DELETE,
            &format!("/attendance/teachers/leaves/{leave_id}"),
            None,
            Some(&desk),
        )
        .await;
    assert_eq!(ok_del.status, StatusCode::OK);
}
