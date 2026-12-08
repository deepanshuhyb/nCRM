//! WhatsApp messaging against real Postgres: the inbox, the bot, the
//! outbox, and the ways each should refuse (wrong role, wrong studio, too
//! late to reply, a studio trying to claim a number).

use ncrm_core::access::Actor;
use ncrm_core::batches::{self, NewBatch, Slot};
use ncrm_core::bot::{self, AiProvider};
use ncrm_core::branches::{self, NewBranch};
use ncrm_core::crypto;
use ncrm_core::db::{TenantTx, MIGRATOR};
use ncrm_core::enrollments::{self, NewEnrollment};
use ncrm_core::fees::{self, NewCharge};
use ncrm_core::messaging::{
    self, AiSettingsEdit, Author, BotMode, Incoming, MessageStatus, NewTemplate, Reply,
    SendTemplate, SettingsEdit, StartConversation,
};
use ncrm_core::orgs::{self, NewOrganization, Organization};
use ncrm_core::staff::{self, NewStaff, Staff, StaffRole};
use ncrm_core::students::{self, NewContact, NewStudent, Relation};
use ncrm_core::whatsapp::MessageSender;
use ncrm_core::Error;
use sqlx::PgPool;
use time::macros::time;
use time::Duration;
use uuid::Uuid;

const PARENT: &str = "+919811100001";
const STRANGER: &str = "+919822200002";

struct World {
    org: Organization,
    owner: Staff,
    desk: Staff,
    teacher: Staff,
}

fn actor(s: &Staff) -> Actor {
    Actor {
        staff_id: s.id,
        role: s.role,
    }
}

/// A studio with one class (Mon and Wed at 6pm), one student in it whose
/// mother is `PARENT`, and ₹2,500 owed.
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
    let person = |name: &str, phone: &str, role| NewStaff {
        name: name.into(),
        phone: phone.into(),
        role,
        branch_id: None,
    };
    let n = slug.len() as u64 % 10;
    let owner = staff::create(
        &mut t,
        person("Asha", &format!("+91980000{n}001"), StaffRole::Owner),
    )
    .await
    .unwrap();
    let desk = staff::create(
        &mut t,
        person("Farah", &format!("+91980000{n}002"), StaffRole::FrontDesk),
    )
    .await
    .unwrap();
    let teacher = staff::create(
        &mut t,
        person("Ritu", &format!("+91980000{n}003"), StaffRole::Instructor),
    )
    .await
    .unwrap();
    let me = actor(&owner);
    let branch = branches::create(
        &mut t,
        NewBranch {
            name: "Hauz Khas".into(),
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
            name: "Hip-hop Beginners".into(),
            style: None,
            branch_id: branch,
            room_id: None,
            instructor_id: Some(teacher.id),
            capacity: None,
            drop_in_capacity: None,
            starts_on: None,
            ends_on: None,
            slots: [1, 3]
                .map(|weekday| Slot {
                    weekday,
                    starts_at: time!(18:00),
                    ends_at: time!(19:00),
                })
                .to_vec(),
        },
    )
    .await
    .unwrap()
    .summary
    .batch
    .id;
    let kid = students::create(
        &mut t,
        me,
        NewStudent {
            name: "Aarav".into(),
            email: None,
            society: None,
            date_of_birth: None,
            branch_id: None,
            notes: None,
            joined_on: None,
            contacts: vec![NewContact {
                name: "Meena".into(),
                phone: PARENT.into(),
                relation: Relation::Mother,
                is_primary: true,
            }],
        },
    )
    .await
    .unwrap()
    .student
    .id;
    enrollments::enroll(
        &mut t,
        me,
        kid,
        NewEnrollment {
            batch_id: batch,
            plan_id: None,
            starts_on: None,
        },
    )
    .await
    .unwrap();
    fees::add_charge(
        &mut t,
        me,
        kid,
        NewCharge {
            description: "Costume".into(),
            amount_paise: 250_000,
            due_on: None,
        },
    )
    .await
    .unwrap();
    t.commit().await.unwrap();
    World {
        org,
        owner,
        desk,
        teacher,
    }
}

fn says(from: &str, id: &str, text: &str) -> Incoming {
    Incoming {
        from: from.into(),
        wa_message_id: id.into(),
        text: text.into(),
        profile_name: Some("WhatsApp name".into()),
    }
}

/// Store an incoming message and let the bot answer it. Returns the
/// conversation.
async fn arrives(pool: &PgPool, w: &World, incoming: Incoming) -> Uuid {
    let mut t = TenantTx::begin(pool, w.org.id).await.unwrap();
    let got = messaging::receive(&mut t, &incoming).await.unwrap();
    t.commit().await.unwrap();
    bot::answer(pool, w.org.id, got.conversation_id, None)
        .await
        .unwrap();
    got.conversation_id
}

/// The bodies of the bot's messages in a conversation, oldest first.
async fn bot_lines(pool: &PgPool, w: &World, conversation: Uuid) -> Vec<String> {
    let mut t = TenantTx::begin(pool, w.org.id).await.unwrap();
    messaging::thread(&mut t, actor(&w.owner), conversation)
        .await
        .unwrap()
        .messages
        .into_iter()
        .filter(|m| m.author == Author::Bot)
        .map(|m| m.body)
        .collect()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_inbox_shows_who_wrote_and_staff_can_reply(pool: PgPool) {
    let w = world(&pool, "inbox").await;
    let mut t = TenantTx::begin(&pool, w.org.id).await.unwrap();
    let got = messaging::receive(&mut t, &says(PARENT, "wamid.1", "Is class on today?"))
        .await
        .unwrap();
    assert!(got.new && got.first_contact);

    let inbox = messaging::inbox(&mut t, actor(&w.desk)).await.unwrap();
    assert_eq!(inbox.len(), 1);
    let c = &inbox[0];
    assert_eq!(c.phone.as_deref(), Some(PARENT));
    // The studio's own name for them, not the WhatsApp profile name.
    assert_eq!(c.contact_name.as_deref(), Some("Meena"));
    assert_eq!(c.students.as_deref(), Some("Aarav"));
    assert_eq!((c.unread, c.can_reply), (1, true));
    assert_eq!(c.preview.as_deref(), Some("Is class on today?"));

    // Opening it marks it read.
    let thread = messaging::thread(&mut t, actor(&w.desk), c.id)
        .await
        .unwrap();
    assert_eq!(thread.conversation.unread, 0);
    assert_eq!(thread.messages.len(), 1);

    // A reply is queued under the person's name, and the bot steps back.
    let after = messaging::reply(
        &mut t,
        actor(&w.desk),
        c.id,
        Reply {
            text: "  Yes, 6pm as usual.  ".into(),
        },
    )
    .await
    .unwrap();
    let mine = after.messages.last().unwrap();
    assert_eq!(mine.body, "Yes, 6pm as usual.");
    assert_eq!(mine.author, Author::Staff);
    assert_eq!(mine.staff_name.as_deref(), Some("Farah"));
    assert_eq!(mine.status, MessageStatus::Queued);
    assert!(after.conversation.bot_paused);
    assert!(!messaging::bot_may_answer(&mut t, c.id).await.unwrap());

    // Handing back lets the bot answer again.
    let back = messaging::hand_back(&mut t, actor(&w.desk), c.id)
        .await
        .unwrap();
    assert!(!back.conversation.bot_paused);
    assert!(messaging::bot_may_answer(&mut t, c.id).await.unwrap());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_inbox_refuses_the_wrong_role_studio_and_input(pool: PgPool) {
    let w = world(&pool, "refuse").await;
    let other = world(&pool, "elsewhere").await;
    let conversation = arrives(&pool, &w, says(PARENT, "wamid.1", "hello")).await;
    let reply = || Reply {
        text: "Hello".into(),
    };

    let mut t = TenantTx::begin(&pool, w.org.id).await.unwrap();
    // Instructors don't read parents' messages.
    let teacher = actor(&w.teacher);
    assert!(matches!(
        messaging::inbox(&mut t, teacher).await,
        Err(Error::Forbidden)
    ));
    assert!(matches!(
        messaging::thread(&mut t, teacher, conversation).await,
        Err(Error::Forbidden)
    ));
    assert!(matches!(
        messaging::reply(&mut t, teacher, conversation, reply()).await,
        Err(Error::Forbidden)
    ));
    // Front desk uses the inbox but doesn't choose how the bot behaves.
    assert!(matches!(
        messaging::set_bot_mode(
            &mut t,
            actor(&w.desk),
            SettingsEdit {
                bot_mode: BotMode::Off
            }
        )
        .await,
        Err(Error::Forbidden)
    ));
    // Empty and oversized replies.
    for text in ["   ".to_string(), "x".repeat(1001)] {
        assert!(matches!(
            messaging::reply(&mut t, actor(&w.desk), conversation, Reply { text }).await,
            Err(Error::Invalid(_))
        ));
    }
    // WhatsApp won't deliver free text a day after their last message.
    sqlx::query("UPDATE conversations SET last_inbound_at = now() - interval '25 hours'")
        .execute(t.conn())
        .await
        .unwrap();
    let late = messaging::reply(&mut t, actor(&w.desk), conversation, reply()).await;
    assert!(matches!(late, Err(Error::Invalid(m)) if m.contains("24 hours")));
    drop(t);

    // Another studio sees nothing and can't reach the conversation.
    let mut t = TenantTx::begin(&pool, other.org.id).await.unwrap();
    assert!(messaging::inbox(&mut t, actor(&other.owner))
        .await
        .unwrap()
        .is_empty());
    assert!(matches!(
        messaging::thread(&mut t, actor(&other.owner), conversation).await,
        Err(Error::NotFound)
    ));
    assert!(matches!(
        messaging::reply(&mut t, actor(&other.owner), conversation, reply()).await,
        Err(Error::NotFound)
    ));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_message_delivered_twice_is_stored_once(pool: PgPool) {
    let w = world(&pool, "twice").await;
    let mut t = TenantTx::begin(&pool, w.org.id).await.unwrap();
    let first = messaging::receive(&mut t, &says(PARENT, "wamid.same", "hi"))
        .await
        .unwrap();
    let again = messaging::receive(&mut t, &says(PARENT, "wamid.same", "hi"))
        .await
        .unwrap();
    assert!(first.new && !again.new);
    assert_eq!(first.conversation_id, again.conversation_id);
    let thread = messaging::thread(&mut t, actor(&w.owner), first.conversation_id)
        .await
        .unwrap();
    assert_eq!(thread.messages.len(), 1);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_menu_bot_answers_a_parent_from_their_own_records(pool: PgPool) {
    let w = world(&pool, "menu").await;
    let c = arrives(&pool, &w, says(PARENT, "wamid.1", "Hi")).await;
    arrives(&pool, &w, says(PARENT, "wamid.2", "1")).await;
    arrives(&pool, &w, says(PARENT, "wamid.3", "2")).await;
    let lines = bot_lines(&pool, &w, c).await;
    assert_eq!(lines.len(), 3);
    assert!(lines[0].contains("Hi Meena, this is Studio menu"));
    assert!(lines[1].contains("Hip-hop Beginners: Mon, Wed 18:00–19:00 at Hauz Khas"));
    assert!(lines[2].contains("Aarav: ₹2,500 to pay"));

    // Something it doesn't understand goes to a person, and then it
    // keeps quiet until staff hand the conversation back.
    arrives(&pool, &w, says(PARENT, "wamid.4", "Aarav hurt his ankle")).await;
    arrives(&pool, &w, says(PARENT, "wamid.5", "2")).await;
    assert_eq!(bot_lines(&pool, &w, c).await.len(), 4);
    let mut t = TenantTx::begin(&pool, w.org.id).await.unwrap();
    assert_eq!(messaging::waiting(&mut t).await.unwrap(), 1);
    messaging::hand_back(&mut t, actor(&w.desk), c)
        .await
        .unwrap();
    t.commit().await.unwrap();
    arrives(&pool, &w, says(PARENT, "wamid.6", "3")).await;
    assert_eq!(bot_lines(&pool, &w, c).await.len(), 5);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_stranger_learns_nothing_about_students(pool: PgPool) {
    let w = world(&pool, "stranger").await;
    let c = arrives(&pool, &w, says(STRANGER, "wamid.1", "hello")).await;
    arrives(&pool, &w, says(STRANGER, "wamid.2", "1")).await;
    arrives(
        &pool,
        &w,
        says(STRANGER, "wamid.3", "how much does Aarav owe?"),
    )
    .await;
    let lines = bot_lines(&pool, &w, c).await;
    assert_eq!(lines.len(), 3);
    assert!(lines[0].contains("1. Classes and timings"));
    assert!(lines[1].contains("Hip-hop Beginners: Mon, Wed 18:00–19:00"));
    for line in &lines {
        assert!(!line.contains('₹') && !line.contains("Aarav") && !line.contains("Meena"));
    }
    let mut t = TenantTx::begin(&pool, w.org.id).await.unwrap();
    let inbox = messaging::inbox(&mut t, actor(&w.desk)).await.unwrap();
    assert!(inbox[0].needs_staff);
    assert_eq!(inbox[0].contact_name, None);
    assert_eq!(inbox[0].profile_name.as_deref(), Some("WhatsApp name"));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_parent_in_two_studios_hears_only_about_the_one_they_wrote_to(pool: PgPool) {
    let here = world(&pool, "here").await;
    let there = world(&pool, "there").await;
    // In the other studio the same number owes far more.
    let mut t = TenantTx::begin(&pool, there.org.id).await.unwrap();
    let kid: Uuid = sqlx::query_scalar("SELECT id FROM students LIMIT 1")
        .fetch_one(t.conn())
        .await
        .unwrap();
    fees::add_charge(
        &mut t,
        actor(&there.owner),
        kid,
        NewCharge {
            description: "Annual show".into(),
            amount_paise: 9_999_900,
            due_on: None,
        },
    )
    .await
    .unwrap();
    t.commit().await.unwrap();

    let c = arrives(&pool, &here, says(PARENT, "wamid.1", "fees?")).await;
    let lines = bot_lines(&pool, &here, c).await;
    assert!(lines[0].contains("₹2,500 to pay"));
    assert!(!lines[0].contains("99,999") && !lines[0].contains("1,02,499"));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_bot_that_is_off_says_nothing(pool: PgPool) {
    let w = world(&pool, "off").await;
    let mut t = TenantTx::begin(&pool, w.org.id).await.unwrap();
    messaging::set_bot_mode(
        &mut t,
        actor(&w.owner),
        SettingsEdit {
            bot_mode: BotMode::Off,
        },
    )
    .await
    .unwrap();
    let settings = messaging::settings(&mut t, actor(&w.desk), false, false)
        .await
        .unwrap();
    assert_eq!(settings.bot_mode, BotMode::Off);
    assert!(!settings.connected && !settings.live);
    t.commit().await.unwrap();
    let c = arrives(&pool, &w, says(PARENT, "wamid.1", "Hi")).await;
    assert!(bot_lines(&pool, &w, c).await.is_empty());
}

/// The status of the one outgoing message in a conversation.
async fn out_status(t: &mut TenantTx, conversation: Uuid) -> MessageStatus {
    sqlx::query_scalar(
        "SELECT status FROM messages WHERE conversation_id = $1 AND direction = 'out'",
    )
    .bind(conversation)
    .fetch_one(t.conn())
    .await
    .unwrap()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn queued_messages_are_sent_once_and_reports_only_move_forward(pool: PgPool) {
    let w = world(&pool, "send").await;
    let c = arrives(&pool, &w, says(PARENT, "wamid.1", "Hi")).await;

    // Test mode: nothing leaves the server, the message is marked sent.
    let sent = messaging::send_queued(&pool, w.org.id, &MessageSender::Test)
        .await
        .unwrap();
    assert_eq!((sent.sent, sent.failed, sent.retrying), (1, 0, 0));
    let again = messaging::send_queued(&pool, w.org.id, &MessageSender::Test)
        .await
        .unwrap();
    assert_eq!(again.sent, 0);

    let mut t = TenantTx::begin(&pool, w.org.id).await.unwrap();
    assert_eq!(out_status(&mut t, c).await, MessageStatus::Sent);
    sqlx::query("UPDATE messages SET wa_message_id = 'wamid.out' WHERE direction = 'out'")
        .execute(t.conn())
        .await
        .unwrap();
    // Reports can arrive out of order; the status never goes backwards.
    assert!(
        messaging::delivery_report(&mut t, "wamid.out", MessageStatus::Read, None)
            .await
            .unwrap()
    );
    assert!(
        !messaging::delivery_report(&mut t, "wamid.out", MessageStatus::Delivered, None)
            .await
            .unwrap()
    );
    assert_eq!(out_status(&mut t, c).await, MessageStatus::Read);
    // A report for a message that isn't ours changes nothing.
    assert!(
        !messaging::delivery_report(&mut t, "wamid.unknown", MessageStatus::Read, None)
            .await
            .unwrap()
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn only_the_operator_can_give_a_studio_a_number(pool: PgPool) {
    let w = world(&pool, "number").await;
    let other = world(&pool, "taker").await;

    // From inside a studio (the app's database role) the column can't be
    // written, so a studio can't point someone else's number at itself.
    let mut t = TenantTx::begin(&pool, other.org.id).await.unwrap();
    let claimed = sqlx::query("UPDATE organizations SET wa_phone_number_id = '123456789'")
        .execute(t.conn())
        .await;
    let denied = claimed.unwrap_err();
    assert_eq!(
        denied.as_database_error().and_then(|e| e.code()).as_deref(),
        Some("42501"),
        "expected permission denied, got {denied}"
    );
    drop(t);

    // The operator sets it; incoming messages for that number then find
    // the studio, and no other number does.
    sqlx::query("UPDATE organizations SET wa_phone_number_id = '123456789', wa_display_phone = '+91 98110 00000' WHERE id = $1")
        .bind(w.org.id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        messaging::studio_for_number(&pool, "123456789")
            .await
            .unwrap(),
        Some(w.org.id)
    );
    assert_eq!(
        messaging::studio_for_number(&pool, "987654321")
            .await
            .unwrap(),
        None
    );
    // And one number can't belong to two studios.
    let twice =
        sqlx::query("UPDATE organizations SET wa_phone_number_id = '123456789' WHERE id = $1")
            .bind(other.org.id)
            .execute(&pool)
            .await;
    assert!(twice.is_err());

    let mut t = TenantTx::begin(&pool, w.org.id).await.unwrap();
    let settings = messaging::settings(&mut t, actor(&w.owner), true, false)
        .await
        .unwrap();
    assert!(settings.connected && settings.live);
    assert_eq!(settings.display_phone.as_deref(), Some("+91 98110 00000"));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_worker_sends_what_is_waiting_in_every_studio(pool: PgPool) {
    use ncrm_core::jobs;
    let one = world(&pool, "one").await;
    let two = world(&pool, "second").await;
    let quiet = world(&pool, "quiet-studio").await;
    arrives(&pool, &one, says(PARENT, "wamid.1", "Hi")).await;
    arrives(&pool, &two, says(PARENT, "wamid.2", "Hi")).await;

    // Only the studios with something to send are opened.
    let mut waiting = jobs::studios_with_messages_to_send(&pool).await.unwrap();
    waiting.sort();
    let mut expected = vec![one.org.id, two.org.id];
    expected.sort();
    assert_eq!(waiting, expected);
    assert!(!waiting.contains(&quiet.org.id));

    let pass = jobs::send_messages(&pool, &MessageSender::Test)
        .await
        .unwrap();
    assert_eq!((pass.studios, pass.sent, pass.failed), (2, 2, 0));
    assert!(pass.errors.is_empty());
    // Nothing is left, so the next pass has no studio to visit.
    let again = jobs::send_messages(&pool, &MessageSender::Test)
        .await
        .unwrap();
    assert_eq!((again.studios, again.sent), (0, 0));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn parent_multi_child_disambiguation_book_and_absence(pool: PgPool) {
    let w = world(&pool, "multi").await;
    let me = actor(&w.owner);
    let mut t = TenantTx::begin(&pool, w.org.id).await.unwrap();
    let today = t.studio_today().await.unwrap();
    let branch_id: Uuid = sqlx::query_scalar("SELECT id FROM branches LIMIT 1")
        .fetch_one(t.conn())
        .await
        .unwrap();
    // Create an active daily Salsa class starting tomorrow so booking & excused tests are deterministic any day.
    let salsa = batches::create(
        &mut t,
        me,
        NewBatch {
            name: "Salsa Open".into(),
            style: None,
            branch_id,
            room_id: None,
            instructor_id: Some(w.teacher.id),
            capacity: Some(10),
            drop_in_capacity: Some(5),
            starts_on: Some(today - Duration::days(1)),
            ends_on: None,
            slots: (1..=7)
                .map(|weekday| Slot {
                    weekday,
                    starts_at: time!(17:00),
                    ends_at: time!(18:00),
                })
                .collect(),
        },
    )
    .await
    .unwrap()
    .summary
    .batch
    .id;
    let aarav: Uuid = sqlx::query_scalar("SELECT id FROM students WHERE name = 'Aarav'")
        .fetch_one(t.conn())
        .await
        .unwrap();
    enrollments::enroll(
        &mut t,
        me,
        aarav,
        NewEnrollment {
            batch_id: salsa,
            plan_id: None,
            starts_on: Some(today),
        },
    )
    .await
    .unwrap();

    // Add second child Anya for the same parent phone, enrolled in nothing yet, owing ₹1,000.
    let anya = students::create(
        &mut t,
        me,
        NewStudent {
            name: "Anya".into(),
            email: None,
            society: None,
            date_of_birth: None,
            branch_id: None,
            notes: None,
            joined_on: None,
            contacts: vec![NewContact {
                name: "Meena".into(),
                phone: PARENT.into(),
                relation: Relation::Mother,
                is_primary: true,
            }],
        },
    )
    .await
    .unwrap()
    .student
    .id;
    fees::add_charge(
        &mut t,
        me,
        anya,
        NewCharge {
            description: "Term fee".into(),
            amount_paise: 100_000,
            due_on: None,
        },
    )
    .await
    .unwrap();
    t.commit().await.unwrap();

    // 1. Asking "fees?" asks "Which child?", then "2" answers ONLY Anya.
    let conv = arrives(&pool, &w, says(PARENT, "wamid.m1", "fees?")).await;
    arrives(&pool, &w, says(PARENT, "wamid.m2", "2")).await;
    let lines = bot_lines(&pool, &w, conv).await;
    assert!(lines[0].contains("Which child"), "{}", lines[0]);
    assert!(lines[0].contains("Aarav") && lines[0].contains("Anya"));
    assert!(lines[1].contains("Anya: ₹1,000") && !lines[1].contains("2,500"));

    // 2. Book a drop-in class for Anya (option 6 / "book class" -> pick child "2" -> pick session "1").
    arrives(&pool, &w, says(PARENT, "wamid.m3", "book class")).await;
    arrives(&pool, &w, says(PARENT, "wamid.m4", "2")).await;
    arrives(&pool, &w, says(PARENT, "wamid.m5", "1")).await;
    let mut t = TenantTx::begin(&pool, w.org.id).await.unwrap();
    let booked_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM session_bookings WHERE student_id = $1 AND status = 'booked'",
    )
    .bind(anya)
    .fetch_one(t.conn())
    .await
    .unwrap();
    assert_eq!(booked_count, 1);

    // 3. Record an absence directly for Aarav ("Aarav can't come" -> pick session "1").
    drop(t);
    arrives(&pool, &w, says(PARENT, "wamid.m6", "Aarav can't come")).await;
    arrives(&pool, &w, says(PARENT, "wamid.m7", "1")).await;
    let mut t = TenantTx::begin(&pool, w.org.id).await.unwrap();
    let excused: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM attendance WHERE student_id = $1 AND status = 'excused'",
    )
    .bind(aarav)
    .fetch_one(t.conn())
    .await
    .unwrap();
    assert_eq!(excused, 1);
    let needs_staff: bool =
        sqlx::query_scalar("SELECT needs_staff FROM conversations WHERE id = $1")
            .bind(conv)
            .fetch_one(t.conn())
            .await
            .unwrap();
    assert!(!needs_staff, "self-service absence should not escalate");
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn teacher_whatsapp_marks_attendance_and_reports_leave(pool: PgPool) {
    let w = world(&pool, "teacher-wa").await;
    let me = actor(&w.owner);
    let mut t = TenantTx::begin(&pool, w.org.id).await.unwrap();
    let today = t.studio_today().await.unwrap();
    let branch_id: Uuid = sqlx::query_scalar("SELECT id FROM branches LIMIT 1")
        .fetch_one(t.conn())
        .await
        .unwrap();
    let other_teacher = staff::create(
        &mut t,
        NewStaff {
            name: "Kabir".into(),
            phone: "+919800009999".into(),
            role: StaffRole::Instructor,
            branch_id: None,
        },
    )
    .await
    .unwrap();
    // Use a dedicated instructor who teaches only Today Jazz so Mon/Wed runs don't collide
    // with world()'s [1, 3] Hip-hop Beginners batch assigned to w.teacher.
    let solo_teacher = staff::create(
        &mut t,
        NewStaff {
            name: "Neha".into(),
            phone: "+919800008888".into(),
            role: StaffRole::Instructor,
            branch_id: None,
        },
    )
    .await
    .unwrap();
    let ritu_batch = batches::create(
        &mut t,
        me,
        NewBatch {
            name: "Today Jazz".into(),
            style: None,
            branch_id,
            room_id: None,
            instructor_id: Some(solo_teacher.id),
            capacity: None,
            drop_in_capacity: None,
            starts_on: Some(today),
            ends_on: None,
            slots: (1..=7)
                .map(|weekday| Slot {
                    weekday,
                    starts_at: time!(00:01),
                    ends_at: time!(00:02),
                })
                .collect(),
        },
    )
    .await
    .unwrap()
    .summary
    .batch
    .id;
    let aarav: Uuid = sqlx::query_scalar("SELECT id FROM students WHERE name = 'Aarav'")
        .fetch_one(t.conn())
        .await
        .unwrap();
    enrollments::enroll(
        &mut t,
        me,
        aarav,
        NewEnrollment {
            batch_id: ritu_batch,
            plan_id: None,
            starts_on: Some(today),
        },
    )
    .await
    .unwrap();
    t.commit().await.unwrap();

    let teacher_phone = solo_teacher.phone.clone();
    // Another teacher must see no sessions to mark.
    let c_other = arrives(&pool, &w, says(&other_teacher.phone, "wamid.to1", "mark")).await;
    let other_lines = bot_lines(&pool, &w, c_other).await;
    assert!(!other_lines[0].contains("Today Jazz"));

    // Neha opens attendance menu -> single today session shows roster -> "all present" saves mark.
    let c = arrives(&pool, &w, says(&teacher_phone, "wamid.t1", "mark")).await;
    arrives(&pool, &w, says(&teacher_phone, "wamid.t2", "all present")).await;
    let lines = bot_lines(&pool, &w, c).await;
    assert!(lines[0].contains("Aarav"), "{}", lines[0]);
    assert!(lines[1].contains("Saved"), "{}", lines[1]);

    // Neha reports leave -> creates staff_leaves row and alerts front desk.
    arrives(&pool, &w, says(&teacher_phone, "wamid.t3", "leave")).await;
    arrives(&pool, &w, says(&teacher_phone, "wamid.t4", "1")).await;
    let all_lines = bot_lines(&pool, &w, c).await;
    let mut t = TenantTx::begin(&pool, w.org.id).await.unwrap();
    let leaves: i64 = sqlx::query_scalar("SELECT count(*) FROM staff_leaves WHERE staff_id = $1")
        .bind(solo_teacher.id)
        .fetch_one(t.conn())
        .await
        .unwrap();
    assert_eq!(leaves, 1, "replies={all_lines:?}");
    let flagged: bool = sqlx::query_scalar("SELECT needs_staff FROM conversations WHERE id = $1")
        .bind(c)
        .fetch_one(t.conn())
        .await
        .unwrap();
    assert!(flagged);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn templates_and_starting_conversations_from_inbox(pool: PgPool) {
    let w = world(&pool, "tpl").await;
    let mut t = TenantTx::begin(&pool, w.org.id).await.unwrap();
    // Front desk cannot manage templates; owner/manager can.
    let denied = messaging::create_template(
        &mut t,
        actor(&w.desk),
        NewTemplate {
            name: "fee_reminder".into(),
            language: "en".into(),
            category: "utility".into(),
            body: "Hi {{1}}, {{2}} is due.".into(),
        },
    )
    .await;
    assert!(matches!(denied, Err(Error::Forbidden)));
    let bad = messaging::create_template(
        &mut t,
        actor(&w.owner),
        NewTemplate {
            name: "Bad Name!".into(),
            language: "en".into(),
            category: "utility".into(),
            body: "Hi".into(),
        },
    )
    .await;
    assert!(matches!(bad, Err(Error::Invalid(_))));
    let tpl = messaging::create_template(
        &mut t,
        actor(&w.owner),
        NewTemplate {
            name: "fee_reminder".into(),
            language: "en".into(),
            category: "utility".into(),
            body: "Hi {{1}}, {{2}} is due.".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(tpl.param_count, 2);

    // Front desk starts a fresh conversation from the dashboard using the template.
    let thread = messaging::start_conversation(
        &mut t,
        actor(&w.desk),
        StartConversation {
            phone: "+919833300001".into(),
            template_id: tpl.id,
            params: vec!["Meena".into(), "₹2,500".into()],
        },
    )
    .await
    .unwrap();
    assert_eq!(thread.messages.len(), 1);
    assert_eq!(thread.messages[0].body, "Hi Meena, ₹2,500 is due.");
    assert_eq!(thread.messages[0].status, MessageStatus::Queued);

    // Force >24h old conversation: free reply fails, template reply succeeds.
    sqlx::query(
        "UPDATE conversations SET last_inbound_at = now() - interval '48 hours' WHERE id = $1",
    )
    .bind(thread.conversation.id)
    .execute(t.conn())
    .await
    .unwrap();
    let again = messaging::send_template_in_thread(
        &mut t,
        actor(&w.desk),
        thread.conversation.id,
        SendTemplate {
            template_id: tpl.id,
            params: vec!["Meena".into(), "₹2,500".into()],
        },
    )
    .await
    .unwrap();
    assert_eq!(again.messages.len(), 2);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn crypto_per_studio_ai_provider_and_encrypted_keys(pool: PgPool) {
    let w = world(&pool, "crypt").await;
    let other = world(&pool, "other-crypt").await;
    let secret = b"0123456789abcdef0123456789abcdef";

    let blob = crypto::seal(secret, w.org.id, "ai_key", "sk-studio-secret-999").unwrap();
    assert!(!String::from_utf8_lossy(&blob).contains("sk-studio-secret-999"));
    assert_eq!(
        crypto::open(secret, w.org.id, "ai_key", &blob).unwrap(),
        "sk-studio-secret-999"
    );
    assert!(
        crypto::open(secret, other.org.id, "ai_key", &blob).is_err(),
        "cross-studio AAD mismatch must refuse decryption"
    );

    let mut t = TenantTx::begin(&pool, w.org.id).await.unwrap();
    // Plain http URL refused in strict prod validation.
    let insecure = messaging::set_ai_settings(
        &mut t,
        actor(&w.owner),
        secret,
        false,
        AiSettingsEdit {
            provider: AiProvider::OpenAiCompatible,
            model: Some("gpt-4o-mini".into()),
            base_url: Some("http://192.168.1.50/v1".into()),
            api_key: Some("sk-studio-1".into()),
            clear_api_key: false,
        },
    )
    .await;
    assert!(matches!(insecure, Err(Error::Invalid(_))), "{insecure:?}");

    messaging::set_ai_settings(
        &mut t,
        actor(&w.owner),
        secret,
        false,
        AiSettingsEdit {
            provider: AiProvider::OpenAi,
            model: Some("gpt-4o-mini".into()),
            base_url: None,
            api_key: Some("sk-studio-1".into()),
            clear_api_key: false,
        },
    )
    .await
    .unwrap();
    let settings = messaging::settings(&mut t, actor(&w.owner), false, false)
        .await
        .unwrap();
    assert_eq!(settings.ai_provider, AiProvider::OpenAi);
    assert!(settings.has_own_ai_key);
    assert!(settings.ai_available);
    assert!(!format!("{settings:?}").contains("sk-studio-1"));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn phase_d_bot_shares_public_plans_and_trials_with_prospects_never_student_dues(
    pool: PgPool,
) {
    let w = world(&pool, "phase-d-bot").await;
    let mut t = TenantTx::begin(&pool, w.org.id).await.unwrap();
    ncrm_core::plans::create(
        &mut t,
        actor(&w.owner),
        ncrm_core::plans::NewPlan {
            name: "Monthly Kathak".into(),
            kind: ncrm_core::plans::PlanKind::Monthly,
            price_paise: 220_000,
            classes: None,
            valid_days: None,
        },
    )
    .await
    .unwrap();
    t.commit().await.unwrap();

    let mut rt = TenantTx::begin(&pool, w.org.id).await.unwrap();
    let facts = bot::facts(&mut rt, STRANGER).await.unwrap();
    rt.commit().await.unwrap();

    assert_eq!(facts.plans.len(), 1);
    assert_eq!(facts.plans[0].name, "Monthly Kathak");
    assert!(facts.branches.iter().any(|b| b == "Hauz Khas"));
    assert_eq!(facts.inquiry_url.as_deref(), Some("/inquire/phase-d-bot"));

    let fee_reply = bot::menu_reply(&facts, "what is the fee structure?");
    assert!(!fee_reply.needs_staff, "{fee_reply:?}");
    assert!(fee_reply.text.contains("Monthly Kathak"), "{fee_reply:?}");
    assert!(fee_reply.text.contains("₹2,200"), "{fee_reply:?}");
    assert!(
        fee_reply.text.contains("/inquire/phase-d-bot"),
        "{fee_reply:?}"
    );
    assert!(!fee_reply.text.contains("Aarav"));
    assert!(!fee_reply.text.contains("2,500"));

    let trial_reply = bot::menu_reply(&facts, "how can I book a trial class?");
    assert!(!trial_reply.needs_staff, "{trial_reply:?}");
    assert!(
        trial_reply.text.contains("/inquire/phase-d-bot"),
        "{trial_reply:?}"
    );
    assert!(trial_reply.text.contains("Hauz Khas"), "{trial_reply:?}");

    // Asking about a specific student's personal balance still refuses & hands over.
    let snoop = bot::menu_reply(&facts, "how much does Aarav owe?");
    assert!(snoop.needs_staff);
    assert!(!snoop.text.contains("2,500"));
    assert!(!snoop.text.contains('₹'));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn phase_d_quick_replies_crud_permissions_and_rls(pool: PgPool) {
    let w = world(&pool, "phase-d-qr").await;
    let other = world(&pool, "phase-d-qr-other").await;

    let mut t = TenantTx::begin(&pool, w.org.id).await.unwrap();
    // FrontDesk cannot create quick replies, only list them.
    let err = messaging::create_quick_reply(
        &mut t,
        actor(&w.desk),
        messaging::NewQuickReply {
            title: "Fee Structure".into(),
            category: "fees".into(),
            body: "Hi {{name}}, fees start at ₹2,200/month.".into(),
            sort_order: Some(1),
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(err, Error::Forbidden));

    let created = messaging::create_quick_reply(
        &mut t,
        actor(&w.owner),
        messaging::NewQuickReply {
            title: "Fee Structure".into(),
            category: "fees".into(),
            body: "Hi {{name}}, fees at {{studio}} start at ₹2,200/month.".into(),
            sort_order: Some(1),
        },
    )
    .await
    .unwrap();
    let updated = messaging::update_quick_reply(
        &mut t,
        actor(&w.owner),
        created.id,
        messaging::QuickReplyEdit {
            title: Some("Monthly Fee Structure".into()),
            category: None,
            body: None,
            sort_order: Some(2),
        },
    )
    .await
    .unwrap();
    assert_eq!(updated.title, "Monthly Fee Structure");
    assert_eq!(updated.sort_order, 2);

    let list_for_desk = messaging::list_quick_replies(&mut t, actor(&w.desk))
        .await
        .unwrap();
    assert_eq!(list_for_desk.len(), 1);
    t.commit().await.unwrap();

    // RLS prevents other studio from viewing or deleting it.
    let mut ot = TenantTx::begin(&pool, other.org.id).await.unwrap();
    assert!(messaging::list_quick_replies(&mut ot, actor(&other.owner))
        .await
        .unwrap()
        .is_empty());
    assert!(matches!(
        messaging::delete_quick_reply(&mut ot, actor(&other.owner), created.id).await,
        Err(Error::NotFound)
    ));
    ot.commit().await.unwrap();

    let mut t2 = TenantTx::begin(&pool, w.org.id).await.unwrap();
    messaging::delete_quick_reply(&mut t2, actor(&w.owner), created.id)
        .await
        .unwrap();
    assert!(messaging::list_quick_replies(&mut t2, actor(&w.desk))
        .await
        .unwrap()
        .is_empty());
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn phase_d_media_upload_and_student_lead_message_logs(pool: PgPool) {
    let w = world(&pool, "phase-d-logs").await;
    let conv_id = arrives(&pool, &w, says(PARENT, "wamid.parent-log-1", "Hi")).await;

    let mut t = TenantTx::begin(&pool, w.org.id).await.unwrap();
    // Unsafe MIME refused.
    let bad_mime = messaging::send_media(
        &mut t,
        actor(&w.desk),
        conv_id,
        messaging::SendMedia {
            mime_type: "text/html".into(),
            filename: "evil.html".into(),
            caption: None,
            bytes: b"<script>alert(1)</script>".to_vec(),
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(bad_mime, Error::Invalid(_)));

    // Safe PNG upload succeeds and keeps local bytes for TestMode proxy/worker.
    let thread = messaging::send_media(
        &mut t,
        actor(&w.desk),
        conv_id,
        messaging::SendMedia {
            mime_type: "image/png".into(),
            filename: "fee-card.png".into(),
            caption: Some("Fee card attached".into()),
            bytes: vec![0x89, b'P', b'N', b'G', 1, 2, 3],
        },
    )
    .await
    .unwrap();
    let media_msg = thread.messages.last().unwrap();
    assert_eq!(media_msg.media_mime.as_deref(), Some("image/png"));
    assert_eq!(media_msg.media_filename.as_deref(), Some("fee-card.png"));
    let stored = messaging::local_media_blob(&mut t, actor(&w.desk), media_msg.id)
        .await
        .unwrap();
    assert_eq!(stored, Some(vec![0x89, b'P', b'N', b'G', 1, 2, 3]));

    let kid: Uuid = sqlx::query_scalar("SELECT id FROM students LIMIT 1")
        .fetch_one(t.conn())
        .await
        .unwrap();
    let student_logs = messaging::student_messages(&mut t, actor(&w.desk), kid)
        .await
        .unwrap();
    assert_eq!(student_logs.threads.len(), 1);
    assert!(student_logs.threads[0]
        .messages
        .iter()
        .any(|m| m.id == media_msg.id));

    // Instructor lacks UseInbox and is refused.
    let denied = messaging::student_messages(&mut t, actor(&w.teacher), kid)
        .await
        .unwrap_err();
    assert!(matches!(denied, Error::Forbidden));

    let lead = ncrm_core::leads::create(
        &mut t,
        actor(&w.desk),
        ncrm_core::leads::NewLead {
            name: "Meena Lead".into(),
            phone: Some(PARENT.into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let lead_logs = messaging::lead_messages(&mut t, actor(&w.desk), lead.id)
        .await
        .unwrap();
    assert_eq!(lead_logs.threads.len(), 1);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn concurrent_bot_reply_and_staff_takeover_preserve_order_and_pause(pool: PgPool) {
    let w = world(&pool, "race").await;
    let c = arrives(&pool, &w, says(PARENT, "wamid.r1", "hello")).await;

    // Case 1: Staff starts send_media before bot_may_answer commits.
    // bot_may_answer must serialize on the conversation row and observe bot_paused_until.
    let mut staff_tx = TenantTx::begin(&pool, w.org.id).await.unwrap();
    let media_thread = messaging::send_media(
        &mut staff_tx,
        actor(&w.desk),
        c,
        messaging::SendMedia {
            mime_type: "image/png".into(),
            filename: "schedule.png".into(),
            caption: Some("First batch".into()),
            bytes: vec![0x89, b'P', b'N', b'G', 1, 2, 3],
        },
    )
    .await
    .unwrap();
    assert_eq!(
        media_thread
            .messages
            .last()
            .unwrap()
            .media_filename
            .as_deref(),
        Some("schedule.png")
    );

    let pool2 = pool.clone();
    let org_id = w.org.id;
    let conv_id = c;
    let mut bot_task = tokio::spawn(async move {
        let mut bot_tx = TenantTx::begin(&pool2, org_id).await.unwrap();
        let may = messaging::bot_may_answer(&mut bot_tx, conv_id)
            .await
            .unwrap();
        bot_tx.commit().await.unwrap();
        may
    });

    // While staff_tx holds the row lock, bot_may_answer must wait instead of reading stale NULL pause.
    let early = tokio::time::timeout(std::time::Duration::from_millis(60), &mut bot_task).await;
    assert!(
        early.is_err(),
        "bot_may_answer returned while staff_tx was holding the conversation lock"
    );
    staff_tx.commit().await.unwrap();
    let may = bot_task.await.unwrap();
    assert!(
        !may,
        "bot_may_answer must see bot_paused_until after commit"
    );

    // Case 2: Unpause bot, start staff_tx first (older BEGIN tx timestamp),
    // commit a bot reply while staff_tx has not yet inserted, then send_media.
    // The media message must sort AFTER the committed bot reply (not behind stale tx start time).
    let mut unpause = TenantTx::begin(&pool, w.org.id).await.unwrap();
    messaging::hand_back(&mut unpause, actor(&w.desk), c)
        .await
        .unwrap();
    unpause.commit().await.unwrap();

    let mut older_staff_tx = TenantTx::begin(&pool, w.org.id).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    let mut bot_tx = TenantTx::begin(&pool, w.org.id).await.unwrap();
    messaging::bot_says(&mut bot_tx, c, "Bot answer before takeover", false)
        .await
        .unwrap();
    bot_tx.commit().await.unwrap();

    let after = messaging::send_media(
        &mut older_staff_tx,
        actor(&w.desk),
        c,
        messaging::SendMedia {
            mime_type: "image/png".into(),
            filename: "after-bot.png".into(),
            caption: Some("Staff attachment".into()),
            bytes: vec![0x89, b'P', b'N', b'G', 4, 5, 6],
        },
    )
    .await
    .unwrap();
    older_staff_tx.commit().await.unwrap();
    assert_eq!(
        after.messages.last().unwrap().media_filename.as_deref(),
        Some("after-bot.png"),
        "staff media inserted after committed bot reply must sort last"
    );
}
