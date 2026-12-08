//! TEMPORARY SAMPLE DATA SEEDER (REMOVE BEFORE PRODUCTION).
//!
//! Populates a temporary test/demo studio with realistic branches, rooms, team,
//! classes, plans, students, 14 days of attendance, monthly fees/payments,
//! leads, events, and test-mode WhatsApp inbox conversations through normal
//! `TenantTx`-scoped domain functions (`docs/TEMP_TEST_CREDENTIALS.md`).

use std::collections::HashMap;

use time::{Date, Duration, Time};
use uuid::Uuid;

use crate::access::Actor;
use crate::attendance::{self, AttendanceStatus, DayQuery, Mark, Marks, TeacherMark};
use crate::batches::{self, NewBatch, Slot};
use crate::branches::{self, NewBranch};
use crate::breaks::{self, NewBreak};
use crate::credits::{self, GiveCredits, SellPack};
use crate::db::TenantTx;
use crate::enrollments::{self, NewEnrollment};
use crate::events::{self, NewEvent};
use crate::fees::{
    self, AdjustmentKind, DuesQuery, FeeSettings, NewCharge, NewPayment, PaymentMethod, WaiveCharge,
};
use crate::leads::{self, LeadSource, LeadStatus, NewLead};
use crate::messaging::{self, Incoming};
use crate::plans::{self, NewPlan, PlanKind};
use crate::rooms::{self, NewRoom};
use crate::staff::{self, NewStaff, StaffRole};
use crate::students::{self, NewContact, NewStudent, Relation};
use crate::whatsapp::MessageSender;
use crate::Result;

struct SampleClassSpec {
    name: &'static str,
    style: &'static str,
    branch_key: &'static str,
    room_key: &'static str,
    teacher_key: &'static str,
    capacity: Option<i32>,
    weekdays: &'static [i16],
    starts_at: (u8, u8),
    ends_at: (u8, u8),
}

const SAMPLE_CLASSES: &[SampleClassSpec] = &[
    SampleClassSpec {
        name: "Hip-hop Beginners",
        style: "Hip-hop",
        branch_key: "main",
        room_key: "Studio A",
        teacher_key: "Riya",
        capacity: Some(18),
        weekdays: &[1, 3, 5],
        starts_at: (18, 0),
        ends_at: (19, 0),
    },
    SampleClassSpec {
        name: "Contemporary Flow",
        style: "Contemporary",
        branch_key: "main",
        room_key: "Studio A",
        teacher_key: "Kabir",
        capacity: Some(14),
        weekdays: &[2, 4, 6],
        starts_at: (19, 15),
        ends_at: (20, 15),
    },
    SampleClassSpec {
        name: "Bollywood Kids",
        style: "Bollywood",
        branch_key: "main",
        room_key: "Studio B",
        teacher_key: "Riya",
        capacity: Some(12),
        weekdays: &[2, 4, 6],
        starts_at: (17, 0),
        ends_at: (18, 0),
    },
    SampleClassSpec {
        name: "Kathak Foundations",
        style: "Kathak",
        branch_key: "indiranagar",
        room_key: "Indiranagar Hall",
        teacher_key: "Kabir",
        capacity: Some(16),
        weekdays: &[3, 6, 7],
        starts_at: (10, 0),
        ends_at: (11, 30),
    },
];

/// Populate an empty temporary test studio inside `tx` with realistic sample data.
/// Returns `Ok(false)` without changing anything if students or classes already exist.
pub async fn seed_temp_studio(tx: &mut TenantTx, actor: Actor) -> Result<bool> {
    let has_data: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM students) OR EXISTS (SELECT 1 FROM batches)",
    )
    .fetch_one(tx.conn())
    .await?;
    if has_data {
        return Ok(false);
    }

    let sub = crate::billing::current_subscription(tx).await?;
    if sub.plan_code != "pro" || !sub.is_active {
        crate::billing::subscribe_test_mode(tx, actor, "pro").await?;
    }

    let today = tx.studio_today().await?;
    let (main_branch, indiranagar, rooms) = seed_branches_and_rooms(tx, actor).await?;
    let team = seed_staff(tx, actor).await?;
    let plans = seed_plans(tx, actor).await?;
    let class_ids = seed_classes(tx, actor, today, main_branch, indiranagar, &rooms, &team).await?;
    let kids = seed_students(
        tx,
        actor,
        today,
        main_branch,
        indiranagar,
        &plans,
        &class_ids,
    )
    .await?;

    seed_attendance_history(tx, actor, today, &kids).await?;
    seed_fees_and_payments(tx, actor, today, &kids).await?;
    seed_leads(tx, actor, main_branch, indiranagar).await?;
    seed_events(tx, actor, today, main_branch, indiranagar, &kids).await?;
    seed_inbox(tx).await?;

    Ok(true)
}

/// Ensure sample leads, events, and inbox threads exist on a dev-seeded studio
/// without duplicating rows if already populated.
pub async fn ensure_dev_extras(pool: &sqlx::PgPool, org_id: Uuid, actor: Actor) -> Result<()> {
    let mut tx = TenantTx::begin(pool, org_id).await?;
    let today = tx.studio_today().await?;

    let branch_ids: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM branches WHERE active ORDER BY created_at LIMIT 2")
            .fetch_all(tx.conn())
            .await?;
    let Some(&main_branch) = branch_ids.first() else {
        return Ok(());
    };
    let second_branch = *branch_ids.get(1).unwrap_or(&main_branch);
    let kids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM students WHERE status = 'active' ORDER BY created_at LIMIT 6",
    )
    .fetch_all(tx.conn())
    .await?;

    let lead_count: i64 = sqlx::query_scalar("SELECT count(*) FROM studio_leads")
        .fetch_one(tx.conn())
        .await?;
    if lead_count == 0 {
        seed_leads(&mut tx, actor, main_branch, second_branch).await?;
    }

    let event_count: i64 = sqlx::query_scalar("SELECT count(*) FROM studio_events")
        .fetch_one(tx.conn())
        .await?;
    if event_count == 0 && !kids.is_empty() {
        seed_events(&mut tx, actor, today, main_branch, second_branch, &kids).await?;
    }

    let chat_count: i64 = sqlx::query_scalar("SELECT count(*) FROM conversations")
        .fetch_one(tx.conn())
        .await?;
    let mut seeded_chat = false;
    if chat_count == 0 {
        seed_inbox(&mut tx).await?;
        seeded_chat = true;
    }

    messaging::seed_default_quick_replies(&mut tx).await?;

    tx.commit().await?;
    if seeded_chat {
        let _ = messaging::send_queued(pool, org_id, &MessageSender::Test).await?;
    }
    Ok(())
}

async fn seed_branches_and_rooms(
    tx: &mut TenantTx,
    actor: Actor,
) -> Result<(Uuid, Uuid, HashMap<&'static str, Uuid>)> {
    let existing = branches::list(tx).await?;
    let main_branch = match existing.first() {
        Some(b) => b.id,
        None => {
            branches::create(
                tx,
                NewBranch {
                    name: "Main Branch".into(),
                    address: Some("100 Feet Road, Koramangala".into()),
                    timezone: None,
                },
            )
            .await?
            .id
        }
    };
    let indiranagar = match existing.iter().find(|b| b.name == "Indiranagar") {
        Some(b) => b.id,
        None => {
            branches::create(
                tx,
                NewBranch {
                    name: "Indiranagar".into(),
                    address: Some("12th Main, Indiranagar".into()),
                    timezone: None,
                },
            )
            .await?
            .id
        }
    };

    let existing_rooms = rooms::list(tx).await?;
    let mut rooms_map = HashMap::new();
    for (branch_id, name, capacity) in [
        (main_branch, "Studio A", 18),
        (main_branch, "Studio B", 12),
        (indiranagar, "Indiranagar Hall", 20),
    ] {
        if let Some(found) = existing_rooms
            .iter()
            .find(|r| r.branch_id == branch_id && r.name == name)
        {
            rooms_map.insert(name, found.id);
        } else {
            let created = rooms::create(
                tx,
                actor,
                branch_id,
                NewRoom {
                    name: name.into(),
                    capacity: Some(capacity),
                },
            )
            .await?;
            rooms_map.insert(name, created.id);
        }
    }
    Ok((main_branch, indiranagar, rooms_map))
}

async fn seed_staff(tx: &mut TenantTx, actor: Actor) -> Result<HashMap<&'static str, Uuid>> {
    let existing = staff::list(tx).await?;
    let mut team = HashMap::new();
    for (key, name, phone, role) in [
        ("Aarav", "Aarav Mehta", "+916000000091", StaffRole::Manager),
        ("Neha", "Neha Verma", "+916000000092", StaffRole::FrontDesk),
        (
            "Riya",
            "Riya Kapoor",
            "+916000000093",
            StaffRole::Instructor,
        ),
        (
            "Kabir",
            "Kabir Nair",
            "+916000000094",
            StaffRole::Instructor,
        ),
    ] {
        if let Some(found) = existing.iter().find(|s| s.phone == phone) {
            team.insert(key, found.id);
        } else {
            let created = staff::hire(
                tx,
                actor,
                NewStaff {
                    name: name.into(),
                    phone: phone.into(),
                    role,
                    branch_id: None,
                },
            )
            .await?;
            team.insert(key, created.id);
        }
    }
    Ok(team)
}

async fn seed_plans(tx: &mut TenantTx, actor: Actor) -> Result<HashMap<&'static str, Uuid>> {
    let mut map = HashMap::new();
    for (name, kind, price, classes, days) in [
        (
            "Monthly, twice a week",
            PlanKind::Monthly,
            250_000,
            None,
            None,
        ),
        ("Monthly, unlimited", PlanKind::Monthly, 380_000, None, None),
        ("8 classes", PlanKind::Pack, 320_000, Some(8), Some(45)),
        ("Drop-in", PlanKind::DropIn, 50_000, None, Some(30)),
    ] {
        let p = plans::create(
            tx,
            actor,
            NewPlan {
                name: name.into(),
                kind,
                price_paise: price,
                classes,
                valid_days: days,
            },
        )
        .await?;
        map.insert(name, p.id);
    }
    Ok(map)
}

async fn seed_classes(
    tx: &mut TenantTx,
    actor: Actor,
    today: Date,
    main_branch: Uuid,
    indiranagar: Uuid,
    rooms: &HashMap<&'static str, Uuid>,
    team: &HashMap<&'static str, Uuid>,
) -> Result<Vec<Uuid>> {
    let mut ids = Vec::new();
    for spec in SAMPLE_CLASSES {
        let branch_id = if spec.branch_key == "main" {
            main_branch
        } else {
            indiranagar
        };
        let created = batches::create(
            tx,
            actor,
            NewBatch {
                name: spec.name.into(),
                style: Some(spec.style.into()),
                branch_id,
                room_id: Some(rooms[spec.room_key]),
                instructor_id: Some(team[spec.teacher_key]),
                capacity: spec.capacity,
                drop_in_capacity: Some(3),
                starts_on: Some(today - Duration::days(30)),
                ends_on: None,
                slots: spec
                    .weekdays
                    .iter()
                    .map(|&weekday| Slot {
                        weekday,
                        starts_at: Time::from_hms(spec.starts_at.0, spec.starts_at.1, 0)
                            .expect("valid time"),
                        ends_at: Time::from_hms(spec.ends_at.0, spec.ends_at.1, 0)
                            .expect("valid time"),
                    })
                    .collect(),
            },
        )
        .await?;
        ids.push(created.summary.batch.id);
    }
    Ok(ids)
}

async fn seed_students(
    tx: &mut TenantTx,
    actor: Actor,
    today: Date,
    main_branch: Uuid,
    indiranagar: Uuid,
    plans: &HashMap<&'static str, Uuid>,
    class_ids: &[Uuid],
) -> Result<Vec<Uuid>> {
    let names = [
        "Aarav Sharma",
        "Anya Sharma",
        "Diya Nair",
        "Farhan Ali",
        "Ira Kapoor",
        "Kavya Pillai",
        "Laksh Arora",
        "Mira Desai",
        "Nikhil Seth",
        "Rhea Thomas",
        "Sahil Khanna",
        "Tara Menon",
    ];
    let mut kids = Vec::with_capacity(names.len());
    for (i, name) in names.iter().enumerate() {
        let first = name.split(' ').next().unwrap_or(name);
        let branch_id = if i >= 9 { indiranagar } else { main_branch };
        let phone = format!("+9160002{:05}", if i == 1 { 1 } else { i + 1 });
        let created = students::create(
            tx,
            actor,
            NewStudent {
                name: (*name).into(),
                email: None,
                society: None,
                date_of_birth: None,
                branch_id: Some(branch_id),
                notes: (i == 0).then(|| "Showcase lead performer".into()),
                joined_on: Some(
                    today - Duration::days(if i % 4 == 0 { 95 } else { 24 + i as i64 }),
                ),
                contacts: vec![NewContact {
                    name: format!("Parent of {first}"),
                    phone,
                    relation: if i % 2 == 0 {
                        Relation::Mother
                    } else {
                        Relation::Father
                    },
                    is_primary: true,
                }],
            },
        )
        .await?;
        kids.push(created.student.id);
    }

    // Two students use packs/credits; the remaining 10 pay monthly.
    credits::sell(
        tx,
        actor,
        kids[10],
        SellPack {
            plan_id: plans["8 classes"],
            paid: None,
        },
    )
    .await?;
    credits::sell(
        tx,
        actor,
        kids[11],
        SellPack {
            plan_id: plans["Drop-in"],
            paid: None,
        },
    )
    .await?;
    credits::give(
        tx,
        actor,
        kids[10],
        GiveCredits {
            classes: 1,
            expires_on: None,
            note: "Complimentary trial make-up class".into(),
        },
    )
    .await?;

    let monthly_basic = plans["Monthly, twice a week"];
    let monthly_unlim = plans["Monthly, unlimited"];
    for (i, &student_id) in kids.iter().enumerate() {
        let primary_class = class_ids[i % class_ids.len()];
        let plan_id = if i >= 10 {
            None
        } else if i % 3 == 0 {
            Some(monthly_unlim)
        } else {
            Some(monthly_basic)
        };
        enrollments::enroll(
            tx,
            actor,
            student_id,
            NewEnrollment {
                batch_id: primary_class,
                plan_id,
                starts_on: Some(today - Duration::days(20)),
            },
        )
        .await?;
        if i < 3 {
            let extra_class = class_ids[(i + 1) % class_ids.len()];
            enrollments::enroll(
                tx,
                actor,
                student_id,
                NewEnrollment {
                    batch_id: extra_class,
                    plan_id: Some(monthly_basic),
                    starts_on: Some(today - Duration::days(20)),
                },
            )
            .await?;
        }
    }

    // One student is on a scheduled break starting tomorrow so the break badge & roster skip show.
    breaks::create(
        tx,
        actor,
        kids[8],
        NewBreak {
            starts_on: today + Duration::days(1),
            ends_on: today + Duration::days(6),
            reason: Some("Family travel".into()),
        },
    )
    .await?;

    Ok(kids)
}

async fn seed_attendance_history(
    tx: &mut TenantTx,
    actor: Actor,
    today: Date,
    kids: &[Uuid],
) -> Result<()> {
    let mut past_sessions = Vec::new();
    for back in (1..=14).rev() {
        let date = today - Duration::days(back);
        let sessions = attendance::day(
            tx,
            actor,
            DayQuery {
                date: Some(date),
                branch_id: None,
            },
        )
        .await?;
        for s in sessions {
            past_sessions.push((back, s.id));
        }
    }

    // Leave the single newest past session unmarked so Unmarked Classes alert is populated.
    let unmarked_id = past_sessions.last().map(|(_, id)| *id);
    let streak_student = kids[1];

    for (idx, (back, session_id)) in past_sessions.into_iter().enumerate() {
        if Some(session_id) == unmarked_id {
            continue;
        }
        let detail = attendance::get(tx, actor, session_id).await?;
        let Some(roster) = detail.roster else {
            continue;
        };
        let marks: Vec<Mark> = roster
            .iter()
            .enumerate()
            .filter(|(_, r)| r.status.is_none())
            .map(|(j, r)| {
                let status = if r.student_id == streak_student && back <= 8 {
                    AttendanceStatus::Absent
                } else if (idx + j) % 9 == 0 {
                    AttendanceStatus::Late
                } else if (idx + j) % 11 == 0 {
                    AttendanceStatus::Absent
                } else {
                    AttendanceStatus::Present
                };
                Mark {
                    student_id: r.student_id,
                    status,
                }
            })
            .collect();
        if !marks.is_empty() {
            attendance::mark(tx, actor, session_id, Marks { marks }).await?;
            attendance::set_teacher(
                tx,
                actor,
                session_id,
                TeacherMark {
                    present: true,
                    instructor_id: None,
                },
            )
            .await?;
        }
    }

    // Ensure today's sessions exist so /attendance opens populated immediately.
    let _ = attendance::day(
        tx,
        actor,
        DayQuery {
            date: Some(today),
            branch_id: None,
        },
    )
    .await?;

    Ok(())
}

async fn seed_fees_and_payments(
    tx: &mut TenantTx,
    actor: Actor,
    today: Date,
    kids: &[Uuid],
) -> Result<()> {
    let month = today.replace_day(1).expect("day 1 is always valid");
    fees::set_settings(
        tx,
        actor,
        FeeSettings {
            fees_from: Some(month),
            fee_due_day: 5,
        },
    )
    .await?;

    // Add one extra costume charge and apply a sibling discount so discounts appear in student fees.
    let updated_fees = fees::add_charge(
        tx,
        actor,
        kids[0],
        NewCharge {
            description: "Annual Showcase Costume".into(),
            amount_paise: 120_000,
            due_on: Some(today + Duration::days(3)),
        },
    )
    .await?;
    if let Some(costume_charge) = updated_fees
        .charges
        .iter()
        .find(|c| c.description == "Annual Showcase Costume")
    {
        fees::waive_charge(
            tx,
            actor,
            costume_charge.id,
            WaiveCharge {
                kind: AdjustmentKind::Discount,
                amount_paise: 20_000,
                reason: "Sibling costume discount".into(),
            },
        )
        .await?;
    }

    let owing = fees::dues(
        tx,
        actor,
        DuesQuery {
            limit: Some(50),
            ..DuesQuery::default()
        },
    )
    .await?;
    let span = i64::from(today.day()).max(1);
    for (idx, d) in owing.items.into_iter().take(8).enumerate() {
        let method = match idx % 3 {
            0 => PaymentMethod::Upi,
            1 => PaymentMethod::Card,
            _ => PaymentMethod::Cash,
        };
        let amount_paise = if idx == 7 && d.due_paise >= 200 {
            d.due_paise / 2
        } else {
            d.due_paise
        };
        fees::record_payment(
            tx,
            actor,
            d.student_id,
            NewPayment {
                amount_paise,
                method,
                reference: None,
                note: None,
                received_on: Some(today - Duration::days((idx as i64) % span)),
            },
        )
        .await?;
    }
    Ok(())
}

async fn seed_leads(
    tx: &mut TenantTx,
    actor: Actor,
    main_branch: Uuid,
    indiranagar: Uuid,
) -> Result<()> {
    let trial_lead = leads::create(
        tx,
        actor,
        NewLead {
            name: "Ananya Iyer".into(),
            phone: Some("9845011223".into()),
            opportunity_name: Some("Contemporary Evening Batch".into()),
            source: LeadSource::Instagram,
            source_tag: Some("IG-student".into()),
            interested_style: Some("Contemporary".into()),
            notes: Some("Wants evening batch trial this Friday".into()),
            branch_id: Some(main_branch),
            expected_revenue_paise: Some(300_000),
            priority: Some(4),
            ..Default::default()
        },
    )
    .await?;
    leads::update_status(tx, actor, trial_lead.id, LeadStatus::TrialBooked, None).await?;

    let contacted_lead = leads::create(
        tx,
        actor,
        NewLead {
            name: "Rohan Malhotra".into(),
            phone: Some("9845011224".into()),
            opportunity_name: Some("Hip-hop Beginner Trial".into()),
            source: LeadSource::Form,
            interested_style: Some("Hip-hop".into()),
            notes: Some("Asked about beginner fees".into()),
            branch_id: Some(main_branch),
            expected_revenue_paise: Some(250_000),
            priority: Some(3),
            ..Default::default()
        },
    )
    .await?;
    leads::update_status(tx, actor, contacted_lead.id, LeadStatus::Qualified, None).await?;

    let _ = leads::create(
        tx,
        actor,
        NewLead {
            name: "Mehek Gupta".into(),
            phone: Some("9845011225".into()),
            opportunity_name: Some("Kathak Weekend Enquiry".into()),
            source: LeadSource::MetaLeadAd,
            interested_style: Some("Kathak".into()),
            notes: Some("Looking for weekend morning batch".into()),
            branch_id: Some(indiranagar),
            society: Some("Supertech Livingston".into()),
            expected_revenue_paise: Some(300_000),
            priority: Some(4),
            ..Default::default()
        },
    )
    .await?;

    let _ = leads::create(
        tx,
        actor,
        NewLead {
            name: "Vivaan Rao".into(),
            phone: Some("9845011226".into()),
            opportunity_name: Some("Bollywood Kids Admission".into()),
            source: LeadSource::WalkIn,
            interested_style: Some("Bollywood".into()),
            notes: Some("Visited for 8-year-old son".into()),
            branch_id: Some(main_branch),
            priority: Some(2),
            ..Default::default()
        },
    )
    .await?;

    Ok(())
}

async fn seed_events(
    tx: &mut TenantTx,
    actor: Actor,
    today: Date,
    main_branch: Uuid,
    indiranagar: Uuid,
    kids: &[Uuid],
) -> Result<()> {
    let workshop = events::create(
        tx,
        actor,
        NewEvent {
            title: "Weekend Hip-hop Intensive".into(),
            description: Some("2-hour choreography lab with guest choreographer".into()),
            branch_id: main_branch,
            event_date: today + Duration::days(5),
            starts_at: Time::from_hms(16, 0, 0).expect("valid time"),
            ends_at: Time::from_hms(18, 0, 0).expect("valid time"),
            capacity: Some(25),
            fee_paise: 75_000,
        },
    )
    .await?;
    let showcase = events::create(
        tx,
        actor,
        NewEvent {
            title: "Studio Open House Showcase".into(),
            description: Some("Free parent & prospect showcase evening".into()),
            branch_id: indiranagar,
            event_date: today + Duration::days(12),
            starts_at: Time::from_hms(17, 30, 0).expect("valid time"),
            ends_at: Time::from_hms(19, 30, 0).expect("valid time"),
            capacity: Some(40),
            fee_paise: 0,
        },
    )
    .await?;

    for &student_id in kids.iter().take(3) {
        events::register(tx, actor, workshop.id, student_id).await?;
    }
    for &student_id in kids.iter().skip(2).take(2) {
        events::register(tx, actor, showcase.id, student_id).await?;
    }
    Ok(())
}

async fn seed_inbox(tx: &mut TenantTx) -> Result<()> {
    let c1 = messaging::receive(
        tx,
        &Incoming {
            from: "+916000200001".into(),
            wa_message_id: format!("seed-in-{}", Uuid::new_v4()),
            text: "Hi! Can Anya swap Thursday's Bollywood batch to Saturday morning this week?"
                .into(),
            profile_name: Some("Parent of Aarav".into()),
        },
    )
    .await?;
    messaging::bot_says(
        tx,
        c1.conversation_id,
        "I've flagged your reschedule request for the studio team and someone will reply shortly.",
        true,
    )
    .await?;

    let c2 = messaging::receive(
        tx,
        &Incoming {
            from: "+916000200003".into(),
            wa_message_id: format!("seed-in-{}", Uuid::new_v4()),
            text: "2".into(),
            profile_name: Some("Parent of Diya".into()),
        },
    )
    .await?;
    messaging::bot_says(
        tx,
        c2.conversation_id,
        "Diya Nair has no pending fees due right now. Reply 0 anytime for the main menu.",
        false,
    )
    .await?;

    let _ = messaging::receive(
        tx,
        &Incoming {
            from: "+916000200050".into(),
            wa_message_id: format!("seed-in-{}", Uuid::new_v4()),
            text: "Hi, do you have beginner Hip-hop trials for adults this weekend?".into(),
            profile_name: Some("Siddharth Rao".into()),
        },
    )
    .await?;
    Ok(())
}
