use ncrm_core::access::Actor;
use ncrm_core::bot;
use ncrm_core::db::{TenantTx, MIGRATOR};
use ncrm_core::instagram::{self, WebhookDm};
use ncrm_core::leads::{self, LeadSource};
use ncrm_core::messaging::{self, Channel, IncomingInstagram, LinkContact, Reply};
use ncrm_core::orgs::{self, NewOrganization};
use ncrm_core::plans::{self, NewPlan, PlanKind};
use ncrm_core::staff::{self, NewStaff, StaffRole};
use ncrm_core::students::{self, NewContact, NewStudent, Relation};
use ncrm_core::whatsapp::SendError;
use ncrm_core::Error;
use serde_json::json;
use sqlx::PgPool;

#[test]
fn ig_webhook_parser_handles_text_skips_echo_and_extracts_attachment() {
    let payload = json!({
        "object": "instagram",
        "entry": [{
            "id": "page_123",
            "messaging": [
                {
                    "sender": { "id": "ig_sender_1" },
                    "recipient": { "id": "ig_biz_99" },
                    "timestamp": 1700000001000_i64,
                    "message": { "mid": "mid.1", "text": "Hi! What are Kathak fees?" }
                },
                {
                    "sender": { "id": "ig_biz_99" },
                    "recipient": { "id": "ig_sender_1" },
                    "message": { "mid": "mid.echo", "text": "echoed", "is_echo": true }
                },
                {
                    "sender": { "id": "ig_sender_2" },
                    "recipient": { "id": "ig_biz_99" },
                    "message": {
                        "mid": "mid.2",
                        "attachments": [{
                            "type": "image",
                            "payload": { "url": "https://lookaside.fbsbx.com/img.jpg" }
                        }]
                    }
                }
            ]
        }]
    });

    let events = instagram::parse_webhook(&payload);
    assert_eq!(events.len(), 2);
    assert_eq!(
        events[0],
        WebhookDm {
            recipient_id: "ig_biz_99".into(),
            sender_ig_id: "ig_sender_1".into(),
            message_id: "mid.1".into(),
            text: "Hi! What are Kathak fees?".into(),
            attachment_url: None,
            attachment_type: None,
        }
    );
    assert_eq!(events[1].sender_ig_id, "ig_sender_2");
    assert_eq!(events[1].attachment_type.as_deref(), Some("image"));
    assert!(events[1]
        .attachment_url
        .as_deref()
        .unwrap()
        .contains("img.jpg"));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn ig_receive_bot_auto_lead_and_link_contact_with_rls(pool: PgPool) {
    let org = orgs::create(
        &pool,
        NewOrganization {
            name: "Mudra Dance".into(),
            slug: "mudra-ig".into(),
            timezone: None,
        },
    )
    .await
    .unwrap();
    let other = orgs::create(
        &pool,
        NewOrganization {
            name: "Other Dance".into(),
            slug: "other-ig".into(),
            timezone: None,
        },
    )
    .await
    .unwrap();

    let mut tx = TenantTx::begin(&pool, org.id).await.unwrap();
    let owner = staff::create(
        &mut tx,
        NewStaff {
            name: "Asha".into(),
            phone: "+919800000101".into(),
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
            phone: "+919800000102".into(),
            role: StaffRole::FrontDesk,
            branch_id: None,
        },
    )
    .await
    .unwrap();
    let me = Actor {
        staff_id: owner.id,
        role: owner.role,
    };
    plans::create(
        &mut tx,
        me,
        NewPlan {
            name: "Kathak Monthly".into(),
            kind: PlanKind::Monthly,
            price_paise: 250_000,
            classes: None,
            valid_days: None,
        },
    )
    .await
    .unwrap();
    let student = students::create(
        &mut tx,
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
                phone: "+919811100001".into(),
                relation: Relation::Mother,
                is_primary: true,
            }],
        },
    )
    .await
    .unwrap()
    .student;

    let lead = leads::ensure_from_inbound_instagram(
        &mut tx,
        "ig_user_9001",
        Some("rhea.dances"),
        "What is the fee structure?",
    )
    .await
    .unwrap()
    .expect("first IG DM creates lead");
    assert_eq!(lead.source, LeadSource::Instagram);
    assert_eq!(lead.ig_user_id.as_deref(), Some("ig_user_9001"));

    let incoming = IncomingInstagram {
        sender_ig_id: "ig_user_9001".into(),
        message_id: "ig.mid.1".into(),
        text: "What is the fee structure?".into(),
        profile_name: Some("Rhea".into()),
        external_handle: Some("rhea.dances".into()),
        lead_id: Some(lead.id),
    };
    let got = messaging::receive_instagram_incoming(&mut tx, &incoming, None)
        .await
        .unwrap();
    assert!(got.new && got.first_contact);
    let dup = messaging::receive_instagram_incoming(&mut tx, &incoming, None)
        .await
        .unwrap();
    assert!(!dup.new);
    tx.commit().await.unwrap();

    // Bot answers IG inquiry with public plans without leaking Aarav.
    bot::answer(&pool, org.id, got.conversation_id, None)
        .await
        .unwrap();

    let mut t2 = TenantTx::begin(&pool, org.id).await.unwrap();
    let desk_actor = Actor {
        staff_id: desk.id,
        role: desk.role,
    };
    let thread = messaging::thread(&mut t2, desk_actor, got.conversation_id)
        .await
        .unwrap();
    assert_eq!(thread.conversation.channel, Channel::Instagram);
    assert_eq!(thread.conversation.phone, None);
    assert_eq!(
        thread.conversation.external_handle.as_deref(),
        Some("rhea.dances")
    );
    assert_eq!(thread.conversation.lead_id, Some(lead.id));
    let bot_msg = thread
        .messages
        .iter()
        .find(|m| m.author == messaging::Author::Bot)
        .unwrap();
    assert!(bot_msg.body.contains("Kathak Monthly") && bot_msg.body.contains("₹2,500"));
    assert!(!bot_msg.body.contains("Aarav"));

    // Lead message log returns this IG thread before any phone number is linked.
    let lead_logs = messaging::lead_messages(&mut t2, desk_actor, lead.id)
        .await
        .unwrap();
    assert_eq!(lead_logs.threads.len(), 1);
    assert_eq!(
        lead_logs.threads[0].conversation.channel,
        Channel::Instagram
    );

    // Invalid phone rejected on link_conversation_contact.
    let bad = messaging::link_conversation_contact(
        &mut t2,
        desk_actor,
        got.conversation_id,
        LinkContact {
            phone: "abc".into(),
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(bad, Error::Invalid(_)));

    // Valid phone links parent Meena onto IG conversation -> student_messages now includes IG history.
    let linked = messaging::link_conversation_contact(
        &mut t2,
        desk_actor,
        got.conversation_id,
        LinkContact {
            phone: "9811100001".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(linked.conversation.phone.as_deref(), Some("+919811100001"));
    assert_eq!(linked.conversation.contact_name.as_deref(), Some("Meena"));
    let st_logs = messaging::student_messages(&mut t2, desk_actor, student.id)
        .await
        .unwrap();
    assert_eq!(st_logs.threads.len(), 1);
    t2.commit().await.unwrap();

    // RLS prevents other studio from viewing or replying to this IG conversation.
    let mut otx = TenantTx::begin(&pool, other.id).await.unwrap();
    let other_owner = staff::create(
        &mut otx,
        NewStaff {
            name: "Other".into(),
            phone: "+919800000201".into(),
            role: StaffRole::Owner,
            branch_id: None,
        },
    )
    .await
    .unwrap();
    let err = messaging::reply(
        &mut otx,
        Actor {
            staff_id: other_owner.id,
            role: other_owner.role,
        },
        got.conversation_id,
        Reply {
            text: "Hi from wrong studio".into(),
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(err, Error::NotFound));
    let _ = SendError::Unreachable;
}
