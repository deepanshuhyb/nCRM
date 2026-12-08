//! Fees through the HTTP API: charges, payments, receipts, cancelling,
//! each role, bad input, another studio.

mod common;

use axum::http::{Method, StatusCode};
use common::{hire, studio, TestApp};
use ncrm_core::db::MIGRATOR;
use ncrm_core::staff::StaffRole;
use serde_json::{json, Value};
use sqlx::PgPool;

const OWNER: &str = "+919800000001";
const DESK: &str = "+919800000003";
const TEACHER: &str = "+919800000004";
const ELSEWHERE: &str = "+919800000009";

#[sqlx::test(migrator = "MIGRATOR")]
async fn taking_money_at_the_front_desk(pool: PgPool) {
    let alpha = studio(&pool, "alpha").await;
    for (phone, role) in [
        (OWNER, StaffRole::Owner),
        (DESK, StaffRole::FrontDesk),
        (TEACHER, StaffRole::Instructor),
    ] {
        hire(&pool, &alpha, phone, role).await;
    }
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
    let send = |method: Method, path: String, body: Value, who: String| {
        let app = &app;
        async move { app.call(method, &path, Some(body), Some(&who)).await }
    };

    // Who may cancel is a capability the dashboard can read.
    let caps = |me: Value| {
        me["studio"]["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c == "adjust_fees")
    };
    assert!(caps(get("/auth/me".into(), owner.clone()).await.json));
    assert!(!caps(get("/auth/me".into(), desk.clone()).await.json));

    let kid = send(
        Method::POST,
        "/students".into(),
        json!({ "name": "Bela" }),
        desk.clone(),
    )
    .await
    .json["id"]
        .as_str()
        .unwrap()
        .to_string();

    // A charge, then a part payment.
    let charged = send(
        Method::POST,
        format!("/students/{kid}/charges"),
        json!({ "description": "Costume", "amount_paise": 50000 }),
        desk.clone(),
    )
    .await;
    assert_eq!(charged.status, StatusCode::CREATED, "{:?}", charged.json);
    assert_eq!(charged.json["due_paise"], 50000);
    let charge_id = charged.json["charges"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let paid = send(
        Method::POST,
        format!("/students/{kid}/payments"),
        json!({ "amount_paise": 30000, "method": "upi", "reference": "UPI 991" }),
        desk.clone(),
    )
    .await;
    assert_eq!(paid.status, StatusCode::CREATED, "{:?}", paid.json);
    assert_eq!(paid.json["payment"]["receipt_no"], 1);
    assert_eq!(paid.json["payment"]["method"], "upi");
    assert_eq!(paid.json["lines"][0]["description"], "Costume");
    assert_eq!(paid.json["lines"][0]["amount_paise"], 30000);
    assert_eq!(paid.json["still_due_paise"], 20000);
    assert_eq!(paid.json["studio_name"], alpha.name);
    let payment_id = paid.json["payment"]["id"].as_str().unwrap().to_string();

    // The receipt can be opened again.
    let again = get(format!("/payments/{payment_id}"), desk.clone()).await;
    assert_eq!(again.status, StatusCode::OK);
    assert_eq!(again.json["payment"]["student_name"], "Bela");

    // Bodies that don't make sense get a sentence, not a stack trace.
    for (body, needle) in [
        (
            json!({ "amount_paise": 100, "method": "bitcoin" }),
            "method",
        ),
        (
            json!({ "amount_paise": "lots", "method": "cash" }),
            "amount_paise",
        ),
        (json!({ "method": "cash" }), "amount_paise"),
    ] {
        let r = send(
            Method::POST,
            format!("/students/{kid}/payments"),
            body,
            desk.clone(),
        )
        .await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{:?}", r.json);
        let message = r.json["error"]["message"].as_str().unwrap_or_default();
        assert!(message.contains(needle), "{message}");
    }
    let zero = send(
        Method::POST,
        format!("/students/{kid}/payments"),
        json!({ "amount_paise": 0, "method": "cash" }),
        desk.clone(),
    )
    .await;
    assert_eq!(zero.status, StatusCode::BAD_REQUEST);
    assert_eq!(zero.error_code(), "invalid_input");

    // The lists.
    let dues = get("/fees/dues".into(), desk.clone()).await;
    assert_eq!(dues.status, StatusCode::OK);
    assert_eq!(dues.json["total"], 1);
    assert_eq!(dues.json["items"][0]["student_name"], "Bela");
    assert_eq!(dues.json["items"][0]["due_paise"], 20000);
    let today = get("/payments".into(), desk.clone()).await;
    assert_eq!(today.json["collected_paise"], 30000);
    assert_eq!(today.json["by_method"][0]["method"], "upi");
    assert_eq!(
        get("/payments?from=yesterday".into(), desk.clone())
            .await
            .status,
        StatusCode::BAD_REQUEST
    );
    let home = get("/summary".into(), desk.clone()).await.json;
    assert_eq!(
        (home["dues_paise"].as_i64(), home["students_owing"].as_i64()),
        (Some(20000), Some(1))
    );
    assert_eq!(
        get("/fees/summary".into(), desk.clone()).await.json["collected_this_month_paise"],
        Value::Null
    );
    assert_eq!(
        get("/fees/summary".into(), owner.clone()).await.json["collected_this_month_paise"],
        30000
    );

    // Teachers see none of it, and their home page has no money on it.
    let home = get("/summary".into(), teacher.clone()).await.json;
    assert_eq!(home["dues_paise"], Value::Null);
    for path in [
        "/fees/summary".to_string(),
        "/fees/dues".to_string(),
        "/payments".to_string(),
        format!("/payments/{payment_id}"),
        format!("/students/{kid}/fees"),
    ] {
        let r = get(path.clone(), teacher.clone()).await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{path}");
    }
    let r = send(
        Method::POST,
        format!("/students/{kid}/payments"),
        json!({ "amount_paise": 100, "method": "cash" }),
        teacher.clone(),
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);

    // Cancelling: not the front desk; with a reason; once.
    let reason = json!({ "reason": "Entered twice" });
    for path in [
        format!("/payments/{payment_id}/void"),
        format!("/charges/{charge_id}/void"),
    ] {
        let r = send(Method::POST, path, reason.clone(), desk.clone()).await;
        assert_eq!(r.status, StatusCode::FORBIDDEN);
    }
    let no_reason = send(
        Method::POST,
        format!("/payments/{payment_id}/void"),
        json!({ "reason": "" }),
        owner.clone(),
    )
    .await;
    assert_eq!(no_reason.status, StatusCode::BAD_REQUEST);
    let voided = send(
        Method::POST,
        format!("/payments/{payment_id}/void"),
        reason.clone(),
        owner.clone(),
    )
    .await;
    assert_eq!(voided.status, StatusCode::OK, "{:?}", voided.json);
    assert_eq!(voided.json["due_paise"], 50000);
    assert_eq!(voided.json["payments"][0]["void_reason"], "Entered twice");
    let twice = send(
        Method::POST,
        format!("/payments/{payment_id}/void"),
        reason.clone(),
        owner.clone(),
    )
    .await;
    assert_eq!(twice.status, StatusCode::CONFLICT);

    // Another studio can't see, cancel or pay into any of it; ids that
    // aren't ids are simply not found.
    for path in [
        format!("/payments/{payment_id}"),
        format!("/students/{kid}/fees"),
        "/payments/not-an-id".to_string(),
    ] {
        let r = get(path.clone(), elsewhere.clone()).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{path}");
    }
    for path in [
        format!("/charges/{charge_id}/void"),
        format!("/payments/{payment_id}/void"),
    ] {
        let r = send(Method::POST, path, reason.clone(), elsewhere.clone()).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND);
    }
    let r = send(
        Method::POST,
        format!("/students/{kid}/payments"),
        json!({ "amount_paise": 100, "method": "cash" }),
        elsewhere.clone(),
    )
    .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(
        get("/fees/dues".into(), elsewhere.clone()).await.json["total"],
        0
    );

    // Monthly fees are switched on by owners and managers.
    let home = get("/summary".into(), owner.clone()).await.json;
    let month = format!("{}-01", &home["today"].as_str().unwrap()[..7]);
    let settings = json!({ "fees_from": month, "fee_due_day": 10 });
    let r = send(
        Method::PUT,
        "/fees/settings".into(),
        settings.clone(),
        desk.clone(),
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let on = send(
        Method::PUT,
        "/fees/settings".into(),
        settings,
        owner.clone(),
    )
    .await;
    assert_eq!(on.status, StatusCode::OK, "{:?}", on.json);
    assert_eq!(on.json["fees_from"], month);
    assert_eq!(on.json["fee_due_day"], 10);

    // Selling a pack and taking the money in one go.
    let plan = send(
        Method::POST,
        "/plans".into(),
        json!({ "name": "Four classes", "kind": "pack", "price_paise": 120000, "classes": 4, "valid_days": 30 }),
        owner.clone(),
    )
    .await;
    assert_eq!(plan.status, StatusCode::CREATED, "{:?}", plan.json);
    let plan_id = plan.json["id"].as_str().unwrap().to_string();
    let sold = send(
        Method::POST,
        format!("/students/{kid}/credits/sell"),
        json!({ "plan_id": plan_id, "paid": { "method": "cash" } }),
        desk.clone(),
    )
    .await;
    assert!(sold.status.is_success(), "{:?}", sold.json);
    let fees = get(format!("/students/{kid}/fees"), desk.clone())
        .await
        .json;
    // ₹1,200 came in for the pack and pays the pack; the costume is still
    // owed.
    assert_eq!(fees["due_paise"], 50000);
    let paid_of = |what: &str| {
        fees["charges"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["description"] == what)
            .map(|c| c["paid_paise"].as_i64().unwrap())
    };
    assert_eq!(paid_of("Four classes"), Some(120000));
    assert_eq!(paid_of("Costume"), Some(0));
    assert_eq!(fees["payments"][0]["receipt_no"], 2);
    assert_eq!(fees["payments"][0]["amount_paise"], 120000);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn razorpay_links_webhook_waivers_backfill_reminders_wallet_and_wa_receipt(pool: PgPool) {
    use axum::body::Body;
    use axum::extract::State as AxumState;
    use axum::http::{header, Request};
    use axum::routing::post;
    use axum::{Json, Router};
    use common::test_security;
    use std::sync::{Arc, Mutex};
    use tower::ServiceExt;

    #[derive(Clone, Default)]
    struct MockRzp {
        auth: Arc<Mutex<Vec<String>>>,
        created: Arc<Mutex<u32>>,
    }
    let mock_rzp = MockRzp::default();
    let rzp_router = Router::new()
        .route(
            "/payment_links",
            post(
                |AxumState(st): AxumState<MockRzp>,
                 headers: axum::http::HeaderMap,
                 Json(body): Json<Value>| async move {
                    let auth = headers
                        .get(header::AUTHORIZATION)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_string();
                    st.auth.lock().unwrap().push(auth);
                    let mut n = st.created.lock().unwrap();
                    *n += 1;
                    let idx = *n;
                    Json(json!({
                        "id": format!("plink_test_{idx}"),
                        "short_url": format!("https://rzp.io/i/test{idx}"),
                        "status": "created",
                        "amount": body["amount"]
                    }))
                },
            ),
        )
        .with_state(mock_rzp.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let rzp_port = l.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(l, rzp_router).await.unwrap() });

    let alpha = studio(&pool, "phase4").await;
    hire(&pool, &alpha, OWNER, StaffRole::Owner).await;
    hire(&pool, &alpha, DESK, StaffRole::FrontDesk).await;
    hire(&pool, &alpha, "+919800000005", StaffRole::Manager).await;
    let app = TestApp::with_state(pool.clone(), test_security(), |st| {
        st.razorpay_base = format!("http://127.0.0.1:{rzp_port}");
    });
    let owner = app.sign_in(OWNER).await.1;
    let manager = app.sign_in("+919800000005").await.1;
    let desk = app.sign_in(DESK).await.1;

    // Create student with primary contact so WhatsApp receipt can be queued.
    let kid = app
        .call(
            Method::POST,
            "/students",
            Some(json!({
                "name": "Tara",
                "contacts": [{ "name": "Priya", "phone": "+919811199999", "relation": "mother", "is_primary": true }]
            })),
            Some(&desk),
        )
        .await
        .json["id"]
        .as_str()
        .unwrap()
        .to_string();

    // Charge + partial waiver via HTTP.
    let charged = app
        .call(
            Method::POST,
            &format!("/students/{kid}/charges"),
            Some(json!({ "description": "Annual term", "amount_paise": 200000 })),
            Some(&desk),
        )
        .await;
    let cid = charged.json["charges"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        app.call(
            Method::POST,
            &format!("/charges/{cid}/waive"),
            Some(json!({ "kind": "discount", "amount_paise": 50000, "reason": "Sibling" })),
            Some(&desk),
        )
        .await
        .status,
        StatusCode::FORBIDDEN
    );
    let waived = app
        .call(
            Method::POST,
            &format!("/charges/{cid}/waive"),
            Some(json!({ "kind": "discount", "amount_paise": 50000, "reason": "Sibling" })),
            Some(&owner),
        )
        .await;
    assert_eq!(waived.status, StatusCode::OK, "{:?}", waived.json);
    assert_eq!(waived.json["due_paise"], 150000);
    assert_eq!(waived.json["charges"][0]["waived_paise"], 50000);

    // Only Owner can set Razorpay keys or top up wallet.
    assert_eq!(
        app.call(
            Method::PUT,
            "/fees/razorpay",
            Some(json!({ "key_id": "rzp_test_1", "key_secret": "sec_1", "webhook_secret": "whsec_1" })),
            Some(&manager),
        )
        .await
        .status,
        StatusCode::FORBIDDEN
    );
    let set_rzp = app
        .call(
            Method::PUT,
            "/fees/razorpay",
            Some(json!({ "key_id": "rzp_test_1", "key_secret": "sec_1", "webhook_secret": "whsec_1" })),
            Some(&owner),
        )
        .await;
    assert_eq!(set_rzp.status, StatusCode::OK, "{:?}", set_rzp.json);
    assert_eq!(set_rzp.json["configured"], true);
    assert!(!set_rzp.json.to_string().contains("sec_1"));

    // Create payment link for remaining ₹1,500 due.
    let link = app
        .call(
            Method::POST,
            &format!("/students/{kid}/payment-links"),
            Some(json!({})),
            Some(&desk),
        )
        .await;
    assert_eq!(link.status, StatusCode::CREATED, "{:?}", link.json);
    assert_eq!(link.json["amount_paise"], 150000);
    assert_eq!(link.json["provider_link_id"], "plink_test_1");

    // Signed Razorpay webhook marks link paid & creates receipt once.
    let payload = json!({
        "event": "payment_link.paid",
        "payload": {
            "payment_link": { "entity": { "id": "plink_test_1", "amount": 150000 } },
            "payment": { "entity": { "id": "pay_rzp_001", "method": "upi" } }
        }
    })
    .to_string();

    // Bad signature refused.
    let bad_req = Request::builder()
        .method(Method::POST)
        .uri("/webhooks/razorpay")
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-razorpay-signature", "deadbeef")
        .body(Body::from(payload.clone()))
        .unwrap();
    assert_eq!(
        app.router.clone().oneshot(bad_req).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );

    let sig = ncrm_core::fees::razorpay_signature("whsec_1", payload.as_bytes());
    for _ in 0..2 {
        let ok_req = Request::builder()
            .method(Method::POST)
            .uri("/webhooks/razorpay")
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-razorpay-signature", &sig)
            .body(Body::from(payload.clone()))
            .unwrap();
        assert_eq!(
            app.router.clone().oneshot(ok_req).await.unwrap().status(),
            StatusCode::OK
        );
    }

    let fees_after = app
        .call(
            Method::GET,
            &format!("/students/{kid}/fees"),
            None,
            Some(&desk),
        )
        .await;
    assert_eq!(fees_after.json["due_paise"], 0);
    assert_eq!(fees_after.json["payments"].as_array().unwrap().len(), 1);
    let pid = fees_after.json["payments"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();

    // Create approved `fee_receipt` template, send WhatsApp receipt, check wallet metering & reminders.
    assert_eq!(
        app.call(
            Method::POST,
            "/messaging/templates",
            Some(json!({ "name": "fee_receipt", "body": "Hi {{1}}, paid {{2}} (#{{3}}). Due: {{4}}" })),
            Some(&owner),
        )
        .await
        .status,
        StatusCode::CREATED
    );
    let wa_res = app
        .call(
            Method::POST,
            &format!("/payments/{pid}/whatsapp"),
            Some(json!({})),
            Some(&desk),
        )
        .await;
    assert_eq!(wa_res.status, StatusCode::OK, "{:?}", wa_res.json);

    assert_eq!(
        app.call(
            Method::PUT,
            "/fees/reminders",
            Some(json!({ "enabled": true, "upcoming_days": 3, "overdue_days": 3, "escalate_days": 7 })),
            Some(&owner),
        )
        .await
        .status,
        StatusCode::OK
    );
    assert_eq!(
        app.call(Method::GET, "/messaging/wallet", None, Some(&owner),)
            .await
            .status,
        StatusCode::OK
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn dues_query_filters_and_role_guards(pool: PgPool) {
    let alpha = studio(&pool, "alpha-dues").await;
    hire(&pool, &alpha, OWNER, StaffRole::Owner).await;
    hire(&pool, &alpha, DESK, StaffRole::FrontDesk).await;
    hire(&pool, &alpha, TEACHER, StaffRole::Instructor).await;
    let app = TestApp::new(pool.clone());
    let owner = app.sign_in(OWNER).await.1;
    let desk = app.sign_in(DESK).await.1;
    let teacher = app.sign_in(TEACHER).await.1;

    let created_kid = app
        .call(
            Method::POST,
            "/students",
            Some(json!({ "name": "Riya Verma", "contacts": [{ "name": "Mom", "phone": "9811155443", "relation": "mother", "is_primary": true }] })),
            Some(&owner),
        )
        .await;
    assert_eq!(created_kid.status, StatusCode::CREATED);
    let kid = created_kid.json["id"].as_str().unwrap().to_string();

    let today_str = app
        .call(Method::GET, "/summary", None, Some(&owner))
        .await
        .json["today"]
        .as_str()
        .unwrap()
        .to_string();
    let due_past = (time::Date::parse(
        &today_str,
        &time::format_description::well_known::Iso8601::DEFAULT,
    )
    .unwrap()
        - time::Duration::days(5))
    .to_string();

    let charge_res = app
        .call(
            Method::POST,
            &format!("/students/{kid}/charges"),
            Some(json!({ "description": "Old tuition", "amount_paise": 150_000, "due_on": due_past })),
            Some(&desk),
        )
        .await;
    assert_eq!(
        charge_res.status,
        StatusCode::CREATED,
        "{:?}",
        charge_res.json
    );

    let filtered = app
        .call(
            Method::GET,
            "/fees/dues?overdue_only=true&q=55443",
            None,
            Some(&desk),
        )
        .await;
    assert_eq!(filtered.status, StatusCode::OK);
    assert_eq!(filtered.json["total"], 1);
    assert_eq!(filtered.json["items"][0]["student_name"], "Riya Verma");

    let empty_q = app
        .call(
            Method::GET,
            "/fees/dues?overdue_only=true&q=nobody",
            None,
            Some(&desk),
        )
        .await;
    assert_eq!(empty_q.status, StatusCode::OK);
    assert_eq!(empty_q.json["total"], 0);

    let too_long = app
        .call(
            Method::GET,
            &format!("/fees/dues?q={}", "a".repeat(81)),
            None,
            Some(&desk),
        )
        .await;
    assert_eq!(too_long.status, StatusCode::BAD_REQUEST);
    assert_eq!(too_long.json["error"]["code"], "invalid_input");

    let forbidden = app
        .call(
            Method::GET,
            "/fees/dues?overdue_only=true",
            None,
            Some(&teacher),
        )
        .await;
    assert_eq!(forbidden.status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn phase_c_fees_overview_and_export_api(pool: PgPool) {
    let alpha = studio(&pool, "alpha-ov").await;
    for (phone, role) in [
        (OWNER, StaffRole::Owner),
        (DESK, StaffRole::FrontDesk),
        (TEACHER, StaffRole::Instructor),
    ] {
        hire(&pool, &alpha, phone, role).await;
    }
    let app = TestApp::new(pool.clone());
    let desk = app.sign_in(DESK).await.1;
    let teacher = app.sign_in(TEACHER).await.1;

    let priya_id = app
        .call(
            Method::POST,
            "/students",
            Some(json!({ "name": "Priya Kapoor" })),
            Some(&desk),
        )
        .await
        .json["id"]
        .as_str()
        .unwrap()
        .to_string();
    let asha_id = app
        .call(
            Method::POST,
            "/students",
            Some(json!({ "name": "Asha Paid" })),
            Some(&desk),
        )
        .await
        .json["id"]
        .as_str()
        .unwrap()
        .to_string();
    app.call(
        Method::POST,
        &format!("/students/{priya_id}/charges"),
        Some(json!({ "description": "Monthly Fee", "amount_paise": 250000 })),
        Some(&desk),
    )
    .await;

    let all_ov = app
        .call(Method::GET, "/fees/overview", None, Some(&desk))
        .await;
    assert_eq!(all_ov.status, StatusCode::OK, "{:?}", all_ov.json);
    assert!(all_ov.json["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["student_id"] == priya_id && r["status"] != "paid"));

    let paid_ov = app
        .call(Method::GET, "/fees/overview?status=paid", None, Some(&desk))
        .await;
    assert_eq!(paid_ov.status, StatusCode::OK);
    assert!(paid_ov.json["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["student_id"] == asha_id && r["status"] == "paid"));

    let bad_month = app
        .call(
            Method::GET,
            "/fees/overview?month=2026-13",
            None,
            Some(&desk),
        )
        .await;
    assert_eq!(bad_month.status, StatusCode::BAD_REQUEST);

    let instr_ov = app
        .call(Method::GET, "/fees/overview", None, Some(&teacher))
        .await;
    assert_eq!(instr_ov.status, StatusCode::FORBIDDEN);

    let ov_xlsx = app
        .call(
            Method::GET,
            "/fees/overview/export?format=xlsx",
            None,
            Some(&desk),
        )
        .await;
    assert_eq!(ov_xlsx.status, StatusCode::OK);
    assert!(ov_xlsx
        .header("content-type")
        .unwrap_or("")
        .contains("spreadsheetml"));
}
