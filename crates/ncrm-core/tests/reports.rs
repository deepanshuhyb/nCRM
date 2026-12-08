//! The dashboard's aggregates against real Postgres: the numbers add up,
//! each role sees what it should, and another studio's data never counts.

use ncrm_core::access::Actor;
use ncrm_core::attendance::{self, AttendanceStatus, Cancel, DayQuery, Mark, Marks, SessionStatus};
use ncrm_core::batches::{self, NewBatch, Slot};
use ncrm_core::branches::{self, NewBranch};
use ncrm_core::db::{TenantTx, MIGRATOR};
use ncrm_core::enrollments::{self, NewEnrollment};
use ncrm_core::fees::{self, NewCharge, NewPayment, PaymentMethod, Void};
use ncrm_core::orgs::{self, NewOrganization, Organization};
use ncrm_core::reports::{self, AttendanceQuery, RangeQuery};
use ncrm_core::staff::{self, NewStaff, Staff, StaffRole};
use ncrm_core::students::{self, NewStudent, StudentEdit, StudentStatus};
use ncrm_core::Error;
use sqlx::PgPool;
use time::macros::time;
use time::{Date, Duration};
use uuid::Uuid;

struct World {
    org: Organization,
    owner: Staff,
    desk: Staff,
    teacher: Staff,
    batch: Uuid,
    kids: Vec<Uuid>,
    today: Date,
}

fn actor(s: &Staff) -> Actor {
    Actor {
        staff_id: s.id,
        role: s.role,
    }
}

/// A class that meets every day just after midnight with three students,
/// two of whom joined 40 days ago and one today.
async fn world(pool: &PgPool, slug: &str) -> World {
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
    let person = |name: &str, phone: &str, role| NewStaff {
        name: name.into(),
        phone: phone.into(),
        role,
        branch_id: None,
    };
    let owner = staff::create(&mut t, person("Asha", "+919800000001", StaffRole::Owner))
        .await
        .unwrap();
    let desk = staff::create(
        &mut t,
        person("Farah", "+919800000002", StaffRole::FrontDesk),
    )
    .await
    .unwrap();
    let teacher = staff::create(
        &mut t,
        person("Ritu", "+919800000003", StaffRole::Instructor),
    )
    .await
    .unwrap();
    let me = actor(&owner);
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
            instructor_id: Some(teacher.id),
            capacity: None,
            drop_in_capacity: None,
            starts_on: Some(today - Duration::days(60)),
            ends_on: None,
            slots: (1..=7)
                .map(|weekday| Slot {
                    weekday,
                    starts_at: time!(00:00),
                    ends_at: time!(00:01),
                })
                .collect(),
        },
    )
    .await
    .unwrap()
    .summary
    .batch
    .id;
    let mut kids = Vec::new();
    for (name, joined) in [
        ("Asha Kid", today - Duration::days(40)),
        ("Bela", today - Duration::days(40)),
        ("Chirag", today),
    ] {
        let id = students::create(
            &mut t,
            me,
            NewStudent {
                name: name.into(),
                email: None,
                society: None,
                date_of_birth: None,
                branch_id: None,
                notes: None,
                joined_on: Some(joined),
                contacts: vec![],
            },
        )
        .await
        .unwrap()
        .student
        .id;
        enrollments::enroll(
            &mut t,
            me,
            id,
            NewEnrollment {
                batch_id: batch,
                plan_id: None,
                starts_on: Some(joined),
            },
        )
        .await
        .unwrap();
        kids.push(id);
    }
    t.commit().await.unwrap();
    World {
        org,
        owner,
        desk,
        teacher,
        batch,
        kids,
        today,
    }
}

async fn tx(pool: &PgPool, w: &World) -> TenantTx {
    TenantTx::begin(pool, w.org.id).await.unwrap()
}

async fn mark(t: &mut TenantTx, w: &World, date: Date, list: &[(usize, AttendanceStatus)]) -> Uuid {
    let desk = actor(&w.desk);
    let day = attendance::day(
        t,
        desk,
        DayQuery {
            date: Some(date),
            branch_id: None,
        },
    )
    .await
    .unwrap();
    let id = day[0].id;
    attendance::mark(
        t,
        desk,
        id,
        Marks {
            marks: list
                .iter()
                .map(|(kid, status)| Mark {
                    student_id: w.kids[*kid],
                    status: *status,
                })
                .collect(),
        },
    )
    .await
    .unwrap();
    id
}

use AttendanceStatus::{Absent, Excused, Late, Present};

#[sqlx::test(migrator = "MIGRATOR")]
async fn attendance_is_counted_per_day_with_no_gaps(pool: PgPool) {
    let w = world(&pool, "alpha").await;
    let other = world(&pool, "beta").await;
    let mut t = tx(&pool, &w).await;
    mark(&mut t, &w, w.today, &[(0, Present), (1, Late), (2, Absent)]).await;
    mark(
        &mut t,
        &w,
        w.today - Duration::days(2),
        &[(0, Excused), (1, Present)],
    )
    .await;
    // A cancelled class doesn't count, whatever was marked before.
    let cancelled = mark(&mut t, &w, w.today - Duration::days(3), &[(0, Present)]).await;
    attendance::cancel(
        &mut t,
        actor(&w.desk),
        cancelled,
        Cancel {
            reason: "Rain".into(),
        },
    )
    .await
    .unwrap();
    t.commit().await.unwrap();
    // The other studio marks too; none of it may show up in ours.
    let mut o = tx(&pool, &other).await;
    mark(&mut o, &other, other.today, &[(0, Present), (1, Present)]).await;
    o.commit().await.unwrap();

    let mut t = tx(&pool, &w).await;
    // Teachers may see it: it's counts, not names.
    let days = reports::attendance_by_day(&mut t, actor(&w.teacher), AttendanceQuery::default())
        .await
        .unwrap();
    assert_eq!(days.len(), 28, "one row per day");
    assert_eq!(days[0].date, w.today - Duration::days(27));
    let on = |back: i64| {
        let d = days
            .iter()
            .find(|d| d.date == w.today - Duration::days(back))
            .unwrap();
        (d.came, d.away)
    };
    assert_eq!(on(0), (2, 1));
    assert_eq!(on(1), (0, 0), "a day nobody marked is zeros, not missing");
    assert_eq!(on(2), (1, 1));
    assert_eq!(on(3), (0, 0), "cancelled");

    let week =
        reports::attendance_by_day(&mut t, actor(&w.owner), AttendanceQuery { days: Some(7) })
            .await
            .unwrap();
    assert_eq!(week.len(), 7);
    for bad in [0, 6, 93, -5] {
        let r = reports::attendance_by_day(
            &mut t,
            actor(&w.owner),
            AttendanceQuery { days: Some(bad) },
        )
        .await;
        assert!(matches!(r, Err(Error::Invalid(_))), "{bad}: {r:?}");
    }
}

async fn left_on(t: &mut TenantTx, id: Uuid) -> Option<Date> {
    sqlx::query_scalar("SELECT left_on FROM students WHERE id = $1")
        .bind(id)
        .fetch_one(t.conn())
        .await
        .unwrap()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn joining_and_leaving_are_counted_by_month(pool: PgPool) {
    let w = world(&pool, "alpha").await;
    let mut t = tx(&pool, &w).await;
    let owner = actor(&w.owner);
    let edit = |status| StudentEdit {
        name: "Bela".into(),
        email: None,
        society: None,
        date_of_birth: None,
        branch_id: None,
        status,
        notes: None,
        joined_on: w.today - Duration::days(40),
    };
    students::update(&mut t, owner, w.kids[1], edit(StudentStatus::Left))
        .await
        .unwrap();
    assert_eq!(left_on(&mut t, w.kids[1]).await, Some(w.today));
    let months = reports::students_by_month(&mut t, actor(&w.teacher))
        .await
        .unwrap();
    assert_eq!(months.len(), 6);
    let this_month = w.today.replace_day(1).unwrap();
    assert_eq!(months[5].month, this_month);
    assert_eq!(months[5].left, 1);
    let joined: i64 = months.iter().map(|m| m.joined).sum();
    assert_eq!(joined, 3, "two 40 days ago, one today");
    assert!(months[5].joined >= 1);

    // Coming back clears the date; a break isn't leaving.
    students::update(&mut t, owner, w.kids[1], edit(StudentStatus::Active))
        .await
        .unwrap();
    assert_eq!(left_on(&mut t, w.kids[1]).await, None);
    students::update(&mut t, owner, w.kids[1], edit(StudentStatus::Paused))
        .await
        .unwrap();
    assert_eq!(left_on(&mut t, w.kids[1]).await, None);
    let months = reports::students_by_month(&mut t, owner).await.unwrap();
    assert_eq!(months[5].left, 0);

    // The database keeps status and date in step even if the app forgets.
    let r = sqlx::query("UPDATE students SET status = 'left' WHERE id = $1")
        .bind(w.kids[0])
        .execute(t.conn())
        .await;
    let err = r.expect_err("left without a date");
    assert_eq!(
        err.as_database_error().and_then(|e| e.constraint()),
        Some("students_left_on_matches_status")
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_fees_report_ages_dues_and_hides_collection_from_the_front_desk(pool: PgPool) {
    let w = world(&pool, "alpha").await;
    let other = world(&pool, "beta").await;
    let mut t = tx(&pool, &w).await;
    let desk = actor(&w.desk);
    let charge = |what: &str, paise, days_back| NewCharge {
        description: what.into(),
        amount_paise: paise,
        due_on: Some(w.today - Duration::days(days_back)),
    };
    fees::add_charge(&mut t, desk, w.kids[0], charge("Due today", 10_000, 0))
        .await
        .unwrap();
    fees::add_charge(&mut t, desk, w.kids[0], charge("A few days", 20_000, 3))
        .await
        .unwrap();
    fees::add_charge(&mut t, desk, w.kids[1], charge("Weeks", 30_000, 20))
        .await
        .unwrap();
    let f = fees::add_charge(&mut t, desk, w.kids[2], charge("Months", 40_000, 45))
        .await
        .unwrap();
    let months_old = f.charges[0].id;
    let pay = |paise| NewPayment {
        amount_paise: paise,
        method: PaymentMethod::Cash,
        reference: None,
        note: None,
        received_on: None,
    };
    // Kid 0 pays ₹250: the older ₹200 in full and ₹50 of today's.
    fees::record_payment(&mut t, desk, w.kids[0], pay(25_000))
        .await
        .unwrap();
    // A cancelled payment and a cancelled charge count for nothing.
    let gone = fees::record_payment(&mut t, desk, w.kids[1], pay(5_000))
        .await
        .unwrap()
        .payment
        .id;
    fees::void_payment(
        &mut t,
        actor(&w.owner),
        gone,
        Void {
            reason: "Mistake".into(),
        },
    )
    .await
    .unwrap();
    fees::void_charge(
        &mut t,
        actor(&w.owner),
        months_old,
        Void {
            reason: "Waived".into(),
        },
    )
    .await
    .unwrap();
    t.commit().await.unwrap();
    let mut o = tx(&pool, &other).await;
    fees::add_charge(
        &mut o,
        actor(&other.desk),
        other.kids[0],
        charge("Theirs", 99_000, 10),
    )
    .await
    .unwrap();
    fees::record_payment(&mut o, actor(&other.desk), other.kids[0], pay(1_000))
        .await
        .unwrap();
    o.commit().await.unwrap();

    let mut t = tx(&pool, &w).await;
    let for_owner = reports::fees(&mut t, actor(&w.owner)).await.unwrap();
    let ageing: Vec<(&str, i64, i64)> = for_owner
        .ageing
        .iter()
        .map(|b| (b.key, b.due_paise, b.students))
        .collect();
    assert_eq!(
        ageing,
        [
            ("not_due", 5_000, 1),
            ("week", 0, 0),
            ("month", 30_000, 1),
            ("older", 0, 0)
        ]
    );
    let c = for_owner.collection.expect("owners see collection");
    assert_eq!(c.collected_paise, 25_000);
    assert_eq!(c.days.last().unwrap().date, w.today);
    assert_eq!(c.days.last().unwrap().collected_paise, 25_000);
    assert_eq!(c.days[0].date, for_owner.month);
    assert_eq!(c.days.len() as u8, w.today.day());

    let for_desk = reports::fees(&mut t, desk).await.unwrap();
    assert_eq!(for_desk.ageing, for_owner.ageing);
    assert!(
        for_desk.collection.is_none(),
        "the month's takings need view financials"
    );
    assert!(matches!(
        reports::fees(&mut t, actor(&w.teacher)).await,
        Err(Error::Forbidden)
    ));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_classs_history_shows_marked_meetings_only(pool: PgPool) {
    let w = world(&pool, "alpha").await;
    let other = world(&pool, "beta").await;
    let mut t = tx(&pool, &w).await;
    for back in [9, 5, 1] {
        mark(
            &mut t,
            &w,
            w.today - Duration::days(back),
            &[(0, Present), (1, Absent)],
        )
        .await;
    }
    let off = mark(&mut t, &w, w.today - Duration::days(3), &[(0, Present)]).await;
    attendance::cancel(
        &mut t,
        actor(&w.desk),
        off,
        Cancel {
            reason: "Holiday".into(),
        },
    )
    .await
    .unwrap();
    // Looked at, never marked: not history.
    attendance::day(
        &mut t,
        actor(&w.desk),
        DayQuery {
            date: Some(w.today - Duration::days(2)),
            branch_id: None,
        },
    )
    .await
    .unwrap();

    let history = reports::class_history(&mut t, actor(&w.teacher), w.batch)
        .await
        .unwrap();
    let seen: Vec<(i64, SessionStatus, i64, i64)> = history
        .iter()
        .map(|m| ((w.today - m.on_date).whole_days(), m.status, m.came, m.away))
        .collect();
    assert_eq!(
        seen,
        [
            (9, SessionStatus::Scheduled, 1, 1),
            (5, SessionStatus::Scheduled, 1, 1),
            (3, SessionStatus::Cancelled, 0, 0),
            (1, SessionStatus::Scheduled, 1, 1),
        ],
        "oldest first"
    );

    // Someone else's class, or one that doesn't exist, is not found.
    for id in [other.batch, Uuid::new_v4()] {
        let r = reports::class_history(&mut t, actor(&w.owner), id).await;
        assert!(matches!(r, Err(Error::NotFound)), "{r:?}");
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn daily_rollup_tables_stay_identical_to_live_queries_and_isolate_studios(pool: PgPool) {
    use ncrm_core::reports::RangeQuery;
    let w = world(&pool, "rollup-a").await;
    let other = world(&pool, "rollup-b").await;
    let mut t = tx(&pool, &w).await;
    let d1 = w.today - Duration::days(3);
    let d2 = w.today - Duration::days(1);

    mark(&mut t, &w, d1, &[(0, Present), (1, Absent)]).await;
    mark(&mut t, &w, d2, &[(0, Late), (1, Excused)]).await;
    fees::add_charge(
        &mut t,
        actor(&w.desk),
        w.kids[0],
        NewCharge {
            description: "Term".into(),
            amount_paise: 150_000,
            due_on: Some(d1),
        },
    )
    .await
    .unwrap();
    let paid = fees::record_payment(
        &mut t,
        actor(&w.desk),
        w.kids[0],
        NewPayment {
            amount_paise: 80_000,
            method: PaymentMethod::Upi,
            reference: None,
            note: None,
            received_on: Some(d2),
        },
    )
    .await
    .unwrap();
    let void_me = fees::record_payment(
        &mut t,
        actor(&w.desk),
        w.kids[1],
        NewPayment {
            amount_paise: 20_000,
            method: PaymentMethod::Cash,
            reference: None,
            note: None,
            received_on: Some(d2),
        },
    )
    .await
    .unwrap();
    fees::void_payment(
        &mut t,
        actor(&w.owner),
        void_me.payment.id,
        Void {
            reason: "Mistake".into(),
        },
    )
    .await
    .unwrap();

    reports::refresh_rollups(&mut t, w.today - Duration::days(7), w.today)
        .await
        .unwrap();

    let (r_came, r_away, r_paid, r_cnt): (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT coalesce(sum(came), 0)::bigint,
                coalesce(sum(away), 0)::bigint,
                coalesce(sum(collected_paise), 0)::bigint,
                coalesce(sum(payments_count), 0)::bigint
           FROM daily_studio_rollups
          WHERE on_date BETWEEN $1 AND $2",
    )
    .bind(w.today - Duration::days(7))
    .bind(w.today)
    .fetch_one(t.conn())
    .await
    .unwrap();
    assert_eq!((r_came, r_away, r_paid, r_cnt), (2, 2, 80_000, 1));

    let for_owner = reports::range(
        &mut t,
        actor(&w.owner),
        RangeQuery {
            from: Some(w.today - Duration::days(7)),
            to: Some(w.today),
            ..RangeQuery::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(for_owner.days.len(), 8);
    assert_eq!(for_owner.total_came, r_came);
    assert_eq!(for_owner.total_away, r_away);
    assert_eq!(
        for_owner.collection.as_ref().unwrap().collected_paise,
        paid.payment.amount_paise
    );

    // Front desk sees attendance/students/dues, NOT collection! Instructor sees attendance/students only!
    let for_desk = reports::range(
        &mut t,
        actor(&w.desk),
        RangeQuery {
            from: Some(w.today - Duration::days(7)),
            to: Some(w.today),
            ..RangeQuery::default()
        },
    )
    .await
    .unwrap();
    assert!(for_desk.collection.is_none());
    assert!(for_desk.dues.is_some());
    let for_teacher = reports::range(
        &mut t,
        actor(&w.teacher),
        RangeQuery {
            from: Some(w.today - Duration::days(7)),
            to: Some(w.today),
            ..RangeQuery::default()
        },
    )
    .await
    .unwrap();
    assert!(for_teacher.collection.is_none());
    assert!(for_teacher.dues.is_none());

    // Other studio's rollups stay isolated at zero.
    let mut tb = tx(&pool, &other).await;
    let b_paid: i64 = sqlx::query_scalar(
        "SELECT coalesce(sum(collected_paise), 0)::bigint FROM daily_studio_rollups",
    )
    .fetch_one(tb.conn())
    .await
    .unwrap();
    assert_eq!(b_paid, 0);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn csv_export_neutralizes_formula_injection_and_enforces_roles(pool: PgPool) {
    use ncrm_core::reports::{ExportKind, RangeQuery};
    let w = world(&pool, "csvsafe").await;
    let mut t = tx(&pool, &w).await;

    // Formula-injection hazards in student name and charge description.
    let evil = students::create(
        &mut t,
        actor(&w.desk),
        NewStudent {
            name: "=cmd|'/c calc'!A0".into(),
            email: None,
            society: None,
            date_of_birth: None,
            branch_id: None,
            notes: None,
            joined_on: None,
            contacts: vec![],
        },
    )
    .await
    .unwrap()
    .student
    .id;
    fees::add_charge(
        &mut t,
        actor(&w.desk),
        evil,
        NewCharge {
            description: "+SUM(1,2)".into(),
            amount_paise: 50_000,
            due_on: Some(w.today),
        },
    )
    .await
    .unwrap();
    fees::record_payment(
        &mut t,
        actor(&w.desk),
        evil,
        NewPayment {
            amount_paise: 10_000,
            method: PaymentMethod::Upi,
            reference: Some("@malicious".into()),
            note: None,
            received_on: Some(w.today),
        },
    )
    .await
    .unwrap();

    let dues_csv = reports::export_csv(
        &mut t,
        actor(&w.owner),
        ExportKind::Dues,
        RangeQuery {
            from: Some(w.today),
            to: Some(w.today),
            ..RangeQuery::default()
        },
    )
    .await
    .unwrap();
    assert!(dues_csv.contains("'=cmd|'/c calc'!A0"), "{dues_csv}");
    assert!(!dues_csv.contains("\n=cmd"), "{dues_csv}");

    let pay_csv = reports::export_csv(
        &mut t,
        actor(&w.owner),
        ExportKind::Payments,
        RangeQuery {
            from: Some(w.today),
            to: Some(w.today),
            ..RangeQuery::default()
        },
    )
    .await
    .unwrap();
    assert!(pay_csv.contains("'=cmd"), "{pay_csv}");

    assert!(matches!(
        reports::export_csv(
            &mut t,
            actor(&w.desk),
            ExportKind::Payments,
            RangeQuery::default()
        )
        .await,
        Err(Error::Forbidden)
    ));
    assert!(matches!(
        reports::export_csv(
            &mut t,
            actor(&w.teacher),
            ExportKind::Dues,
            RangeQuery::default()
        )
        .await,
        Err(Error::Forbidden)
    ));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn morning_summary_whatsapp_queues_once_per_day_for_owners(pool: PgPool) {
    use ncrm_core::jobs;
    use ncrm_core::messaging::{self, Incoming};
    let w = world(&pool, "morn").await;
    let mut t = tx(&pool, &w).await;
    let owner = actor(&w.owner);

    // Enable morning summary & open 24h inbox window for the owner's phone.
    reports::set_morning_summary(&mut t, owner, true)
        .await
        .unwrap();
    messaging::receive(
        &mut t,
        &Incoming {
            from: w.owner.phone.clone(),
            wa_message_id: "wamid.owner.hi".into(),
            text: "hi".into(),
            profile_name: Some("Asha".into()),
        },
    )
    .await
    .unwrap();
    mark(
        &mut t,
        &w,
        w.today - Duration::days(1),
        &[(0, Present), (1, Absent)],
    )
    .await;
    fees::record_payment(
        &mut t,
        actor(&w.desk),
        w.kids[0],
        NewPayment {
            amount_paise: 150_000,
            method: PaymentMethod::Cash,
            reference: None,
            note: None,
            received_on: Some(w.today - Duration::days(1)),
        },
    )
    .await
    .unwrap();
    t.commit().await.unwrap();

    let first = jobs::send_morning_summaries(&pool).await.unwrap();
    assert_eq!(first.sent, 1, "{first:?}");
    let again = jobs::send_morning_summaries(&pool).await.unwrap();
    assert_eq!(again.sent, 0, "idempotent: once per day per studio");

    let mut t = tx(&pool, &w).await;
    let body: String = sqlx::query_scalar(
        "SELECT m.body FROM messages m
           JOIN conversations c ON c.org_id = m.org_id AND c.id = m.conversation_id
          WHERE c.phone = $1 AND m.direction = 'out'
          ORDER BY m.created_at DESC LIMIT 1",
    )
    .bind(&w.owner.phone)
    .fetch_one(t.conn())
    .await
    .unwrap();
    assert!(body.contains("Morning summary"), "{body}");
    assert!(body.contains("₹1,500"), "{body}");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn attendance_sheets_feed_and_large_exports_are_not_broken_or_truncated(pool: PgPool) {
    use ncrm_core::billing;
    use ncrm_core::integrations::{self, SheetsDataset};
    use ncrm_core::reports::{ExportKind, RangeQuery};

    let w = world(&pool, "bigexp").await;
    let mut t = tx(&pool, &w).await;
    let owner = actor(&w.owner);
    let desk = actor(&w.desk);
    billing::subscribe_test_mode(&mut t, owner, "pro")
        .await
        .unwrap();

    // Refresh rollups and verify Sheets Attendance CSV succeeds without SQL column mismatch.
    reports::range(&mut t, owner, RangeQuery::default())
        .await
        .unwrap();
    let att_csv = integrations::sheets_feed(&mut t, owner, SheetsDataset::Attendance)
        .await
        .expect("attendance sheets feed must match daily_studio_rollups columns");
    assert!(
        att_csv.starts_with("date,came,away,joined,left\n"),
        "{att_csv}"
    );

    // Seed 225 students with open charges and payments so >200 rows must export cleanly.
    for i in 1..=225 {
        let sid = students::create(
            &mut t,
            desk,
            NewStudent {
                name: format!("Bulk Student {i:03}"),
                email: None,
                society: None,
                date_of_birth: None,
                branch_id: None,
                notes: None,
                joined_on: Some(w.today),
                contacts: vec![],
            },
        )
        .await
        .unwrap()
        .student
        .id;
        fees::add_charge(
            &mut t,
            desk,
            sid,
            NewCharge {
                description: "Monthly fee".into(),
                amount_paise: 100_000,
                due_on: Some(w.today),
            },
        )
        .await
        .unwrap();
        fees::record_payment(
            &mut t,
            desk,
            sid,
            NewPayment {
                amount_paise: 20_000,
                method: PaymentMethod::Cash,
                reference: None,
                note: None,
                received_on: Some(w.today),
            },
        )
        .await
        .unwrap();
    }

    let dues_csv = reports::export_csv(
        &mut t,
        owner,
        ExportKind::Dues,
        RangeQuery {
            from: Some(w.today),
            to: Some(w.today),
            ..RangeQuery::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(dues_csv.lines().count(), 226, "header + 225 owing rows");

    let pay_csv = reports::export_csv(
        &mut t,
        owner,
        ExportKind::Payments,
        RangeQuery {
            from: Some(w.today),
            to: Some(w.today),
            ..RangeQuery::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(pay_csv.lines().count(), 226, "header + 225 payment rows");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn phase_c_branch_filtered_range_and_monthly_rollup(pool: PgPool) {
    use ncrm_core::billing;

    let w = world(&pool, "phase-c-rep").await;
    let other = world(&pool, "phase-c-rep-other").await;
    let mut t = tx(&pool, &w).await;
    let owner = actor(&w.owner);
    let desk = actor(&w.desk);

    billing::subscribe_test_mode(&mut t, owner, "growth")
        .await
        .unwrap();
    let south = branches::create(
        &mut t,
        NewBranch {
            name: "South Branch".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap();

    // Mark attendance in w.batch (first branch) and check south stays at 0 came.
    let sids = attendance::day(
        &mut t,
        desk,
        DayQuery {
            date: Some(w.today),
            branch_id: None,
        },
    )
    .await
    .unwrap();
    let sid = sids[0].id;
    let main_branch_id = sids[0].branch_id;
    attendance::mark(
        &mut t,
        desk,
        sid,
        Marks {
            marks: vec![Mark {
                student_id: w.kids[0],
                status: AttendanceStatus::Present,
            }],
        },
    )
    .await
    .unwrap();

    let north_r = reports::range(
        &mut t,
        owner,
        RangeQuery {
            from: Some(w.today),
            to: Some(w.today),
            branch_id: Some(main_branch_id),
        },
    )
    .await
    .unwrap();
    assert_eq!(north_r.total_came, 1);

    let south_r = reports::range(
        &mut t,
        owner,
        RangeQuery {
            from: Some(w.today),
            to: Some(w.today),
            branch_id: Some(south.id),
        },
    )
    .await
    .unwrap();
    assert_eq!(south_r.total_came, 0);

    // Foreign branch returns NotFound.
    let other_sid: Uuid = {
        let mut ot = tx(&pool, &other).await;
        sqlx::query_scalar("SELECT id FROM branches LIMIT 1")
            .fetch_one(ot.conn())
            .await
            .unwrap()
    };
    let foreign_err = reports::range(
        &mut t,
        owner,
        RangeQuery {
            from: Some(w.today),
            to: Some(w.today),
            branch_id: Some(other_sid),
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(foreign_err, Error::NotFound));

    // Monthly rollup returns 6 rows, with financial collection hidden from FrontDesk.
    let owner_rollups = reports::monthly_rollup(&mut t, owner, 6, Some(main_branch_id))
        .await
        .unwrap();
    assert_eq!(owner_rollups.len(), 6);
    assert_eq!(owner_rollups[5].came, 1);
    assert!(owner_rollups[5].collected_paise.is_some());

    let desk_rollups = reports::monthly_rollup(&mut t, desk, 6, None)
        .await
        .unwrap();
    assert_eq!(desk_rollups.len(), 6);
    assert!(desk_rollups[5].collected_paise.is_none());
}
