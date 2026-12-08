//! The operator's CLI for studio provisioning and WhatsApp numbers.
//!
//! Each studio has its own WhatsApp number. Which number belongs to which
//! studio is set here, by whoever runs the server, and not from the
//! dashboard: if a studio could type in a number itself, it could claim
//! another studio's and receive their parents' messages.
//!
//! ```sh
//! ncrm-admin studio list
//! ncrm-admin studio create <slug> "<studio name>" <owner-phone> "<owner name>" [timezone]
//! ncrm-admin whatsapp list
//! ncrm-admin whatsapp set <studio-slug> <phone-number-id> "<number as shown>"
//! ncrm-admin whatsapp clear <studio-slug>
//! ncrm-admin whatsapp say <studio-slug> <from-number> "<text>"
//! ```
//!
//! `say` is for trying the bot and the inbox without a Meta account: it
//! acts as if `<from-number>` had written to the studio, lets the bot
//! answer, and prints the answer. Nothing is sent anywhere. Refused when
//! WhatsApp is really configured, so it can't put made-up messages into a
//! live studio's inbox.
//!
//! Needs `DATABASE_URL`. Runs outside studio scope by design
//! (see docs/ARCHITECTURE.md, "Queries that look across studios").

use anyhow::{bail, Context};
use ncrm_core::access::Actor;
use ncrm_core::bot::{self, Ai, AiConfig};
use ncrm_core::db::{self, TenantTx};
use ncrm_core::leads::{self, InboundEmailPayload};
use ncrm_core::messaging::{self, Incoming, IncomingInstagram};
use ncrm_core::orgs::{self, ProvisionStudio};
use ncrm_core::phone;
use ncrm_core::staff::StaffRole;
use ncrm_core::students;
use ncrm_core::telephony;
use ncrm_core::whatsapp::{MessageSender, WhatsAppConfig};
use uuid::Uuid;

const USAGE: &str = "usage:
  ncrm-admin studio list
  ncrm-admin studio create <slug> \"<studio name>\" <owner-phone> \"<owner name>\" [timezone]
  ncrm-admin person erase <studio-slug> <student-id> <owner-phone> \"<reason>\"
  ncrm-admin whatsapp list
  ncrm-admin whatsapp set <studio-slug> <phone-number-id> \"<number as shown>\"
  ncrm-admin whatsapp clear <studio-slug>
  ncrm-admin whatsapp say <studio-slug> <from-number> \"<text>\"
  ncrm-admin instagram list
  ncrm-admin instagram set <studio-slug> <ig-account-id> [meta-page-id] [handle]
  ncrm-admin instagram clear <studio-slug>
  ncrm-admin instagram say <studio-slug> <sender-ig-id> \"<text>\"
  ncrm-admin email say <studio-slug> <from-email> \"<subject>\" \"<body>\"
  ncrm-admin call ring <studio-slug> <from-phone> [pstn|whatsapp_voice] [\"caller name\"]";

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let database_url = std::env::var("DATABASE_URL").context("DATABASE_URL is not set")?;
    let pool = db::connect(&database_url, 2)
        .await
        .context("could not connect to the database")?;

    match args.as_slice() {
        ["studio", "list"] => {
            let rows: Vec<(String, String, String, i64)> = sqlx::query_as(
                "SELECT o.slug, o.name, o.timezone,
                        (SELECT count(*) FROM staff s WHERE s.org_id = o.id AND s.active)
                   FROM organizations o ORDER BY o.name",
            )
            .fetch_all(&pool)
            .await?;
            for (slug, name, tz, team) in rows {
                println!("{slug}  {name}  ({tz}, {team} active staff)");
            }
        }
        ["studio", "create", slug, name, owner_phone, owner_name] => {
            create_studio(&pool, slug, name, owner_phone, owner_name, None).await?;
        }
        ["studio", "create", slug, name, owner_phone, owner_name, timezone] => {
            create_studio(&pool, slug, name, owner_phone, owner_name, Some(timezone)).await?;
        }
        ["person", "erase", slug, student_id, owner_phone, reason] => {
            erase_person(&pool, slug, student_id, owner_phone, reason).await?;
        }
        ["whatsapp", "list"] => {
            let rows: Vec<(String, String, Option<String>, Option<String>)> = sqlx::query_as(
                "SELECT slug, name, wa_phone_number_id, wa_display_phone
                   FROM organizations ORDER BY name",
            )
            .fetch_all(&pool)
            .await?;
            for (slug, name, id, shown) in rows {
                match id {
                    Some(id) => println!(
                        "{slug}  {name}  number id {id}  {}",
                        shown.unwrap_or_default()
                    ),
                    None => println!("{slug}  {name}  (no WhatsApp number)"),
                }
            }
        }
        ["whatsapp", "set", slug, number_id, shown] => {
            if !(5..=25).contains(&number_id.len())
                || !number_id.chars().all(|c| c.is_ascii_digit())
            {
                bail!("the phone number id is the id Meta shows for the number (digits only), not the phone number itself");
            }
            let shown = shown.trim();
            if shown.is_empty() || shown.len() > 30 {
                bail!("give the number as people see it, for example \"+91 98110 00000\"");
            }
            let taken: Option<String> = sqlx::query_scalar(
                "SELECT slug FROM organizations WHERE wa_phone_number_id = $1 AND slug <> $2",
            )
            .bind(number_id)
            .bind(slug)
            .fetch_optional(&pool)
            .await?;
            if let Some(other) = taken {
                bail!("that number already belongs to {other}. Clear it there first.");
            }
            let done = sqlx::query(
                "UPDATE organizations SET wa_phone_number_id = $2, wa_display_phone = $3 WHERE slug = $1",
            )
            .bind(slug)
            .bind(number_id)
            .bind(shown)
            .execute(&pool)
            .await?;
            if done.rows_affected() == 0 {
                bail!("no studio with the slug {slug:?}. Run: ncrm-admin whatsapp list");
            }
            println!(
                "{slug} now receives WhatsApp messages sent to {shown} (number id {number_id})."
            );
        }
        ["whatsapp", "clear", slug] => {
            let done = sqlx::query(
                "UPDATE organizations SET wa_phone_number_id = NULL, wa_display_phone = NULL WHERE slug = $1",
            )
            .bind(slug)
            .execute(&pool)
            .await?;
            if done.rows_affected() == 0 {
                bail!("no studio with the slug {slug:?}. Run: ncrm-admin whatsapp list");
            }
            println!("{slug} no longer has a WhatsApp number. Its conversations are kept.");
        }
        ["whatsapp", "say", slug, from, text] => {
            let live = WhatsAppConfig::from_vars(|name| std::env::var(name).ok())
                .map_err(|why| anyhow::anyhow!("WhatsApp settings: {why}"))?
                .is_some();
            if live {
                bail!("WhatsApp is configured here (WHATSAPP_TOKEN is set), so this is a real studio's inbox. `say` only runs in test mode.");
            }
            let org_id: Uuid = sqlx::query_scalar("SELECT id FROM organizations WHERE slug = $1")
                .bind(slug)
                .fetch_optional(&pool)
                .await?
                .with_context(|| {
                    format!("no studio with the slug {slug:?}. Run: ncrm-admin whatsapp list")
                })?;
            let from = phone::normalize(from)
                .map_err(|_| anyhow::anyhow!("{from:?} is not a phone number"))?;
            let ai = AiConfig::from_vars(|name| std::env::var(name).ok())
                .map_err(|why| anyhow::anyhow!("AI settings: {why}"))?
                .map(Ai::new);

            let mut tx = TenantTx::begin(&pool, org_id).await?;
            let got = messaging::receive(
                &mut tx,
                &Incoming {
                    from: from.clone(),
                    wa_message_id: format!("test.{}", Uuid::new_v4()),
                    text: text.to_string(),
                    profile_name: None,
                },
            )
            .await?;
            if got.new {
                let _ = leads::ensure_from_inbound_whatsapp(&mut tx, &from, None, text).await;
            }
            tx.commit().await?;
            println!("{from}: {text}");

            let answered = bot::answer(&pool, org_id, got.conversation_id, ai.as_ref()).await?;
            if answered {
                let mut tx = TenantTx::begin(&pool, org_id).await?;
                let reply: String = sqlx::query_scalar(
                    "SELECT body FROM messages
                      WHERE conversation_id = $1 AND author = 'bot'
                      ORDER BY created_at DESC LIMIT 1",
                )
                .bind(got.conversation_id)
                .fetch_one(tx.conn())
                .await?;
                tx.commit().await?;
                println!("bot: {reply}");
                messaging::send_queued(&pool, org_id, &MessageSender::Test).await?;
            } else {
                println!("(The bot stayed quiet: it is off, or this conversation is waiting for staff. See the inbox.)");
            }
        }
        ["instagram", "list"] => {
            type IgRow = (
                String,
                String,
                Option<String>,
                Option<String>,
                Option<String>,
            );
            let rows: Vec<IgRow> = sqlx::query_as(
                "SELECT slug, name, ig_account_id, meta_page_id, ig_username
                       FROM organizations ORDER BY name",
            )
            .fetch_all(&pool)
            .await?;
            for (slug, name, ig, page, handle) in rows {
                match ig {
                    Some(ig) => println!(
                        "{slug}  {name}  ig_account={ig}  page={}  handle={}",
                        page.unwrap_or_default(),
                        handle.unwrap_or_default()
                    ),
                    None => println!("{slug}  {name}  (no Instagram channel)"),
                }
            }
        }
        ["instagram", "set", slug, ig_account_id, rest @ ..] => {
            let org_id = studio_id(&pool, slug).await?;
            let meta_page_id = rest.first().copied();
            let handle = rest.get(1).copied();
            orgs::set_instagram_channel(
                &pool,
                org_id,
                meta_page_id,
                ig_account_id,
                handle,
                None,
                &[0u8; 32],
            )
            .await
            .map_err(|e| anyhow::anyhow!("{e}"))?;
            println!("Linked Instagram {ig_account_id} to {slug}.");
        }
        ["instagram", "clear", slug] => {
            let org_id = studio_id(&pool, slug).await?;
            orgs::clear_instagram_channel(&pool, org_id).await?;
            println!("Cleared Instagram channel on {slug}.");
        }
        ["instagram", "say", slug, sender_ig_id, text] => {
            if WhatsAppConfig::from_vars(|name| std::env::var(name).ok())
                .ok()
                .flatten()
                .is_some()
            {
                bail!("WHATSAPP_API is configured; instagram `say` is test-mode only.");
            }
            let org_id = studio_id(&pool, slug).await?;
            let ai = AiConfig::from_vars(|name| std::env::var(name).ok())
                .map_err(|why| anyhow::anyhow!("AI settings: {why}"))?
                .map(Ai::new);
            let mut tx = TenantTx::begin(&pool, org_id).await?;
            let lead = leads::ensure_from_inbound_instagram(
                &mut tx,
                sender_ig_id,
                Some(sender_ig_id),
                text,
            )
            .await?;
            let got = messaging::receive_instagram_incoming(
                &mut tx,
                &IncomingInstagram {
                    sender_ig_id: (*sender_ig_id).into(),
                    message_id: format!("ig-test.{}", Uuid::new_v4()),
                    text: (*text).into(),
                    profile_name: Some((*sender_ig_id).into()),
                    external_handle: Some(sender_ig_id.trim_start_matches('@').into()),
                    lead_id: lead.map(|l| l.id),
                },
                None,
            )
            .await?;
            tx.commit().await?;
            println!("IG @{}: {text}", sender_ig_id.trim_start_matches('@'));
            let answered = bot::answer(&pool, org_id, got.conversation_id, ai.as_ref()).await?;
            if answered {
                let mut tx = TenantTx::begin(&pool, org_id).await?;
                let reply: String = sqlx::query_scalar(
                    "SELECT body FROM messages
                      WHERE conversation_id = $1 AND author = 'bot'
                      ORDER BY created_at DESC LIMIT 1",
                )
                .bind(got.conversation_id)
                .fetch_one(tx.conn())
                .await?;
                tx.commit().await?;
                println!("bot (IG): {reply}");
                messaging::send_queued(&pool, org_id, &MessageSender::Test).await?;
            } else {
                println!("(The bot stayed quiet: see the inbox.)");
            }
        }
        ["email", "say", slug, from_email, subject, body] => {
            let lead = leads::receive_inbound_email(
                &pool,
                InboundEmailPayload {
                    to: format!("info+{slug}@inbound.local"),
                    from: (*from_email).into(),
                    from_name: None,
                    subject: Some((*subject).into()),
                    text: Some((*body).into()),
                    message_id: Some(format!("cli.{}@inbound.local", Uuid::new_v4())),
                },
            )
            .await?;
            match lead {
                Some(l) => println!("Created email lead {} ({})", l.name, l.id),
                None => bail!("no studio matched {slug:?}"),
            }
        }
        ["call", "ring", slug, from_phone, rest @ ..] => {
            let org_id = studio_id(&pool, slug).await?;
            let channel = rest.first().copied().unwrap_or("pstn");
            let caller_name = rest.get(1).copied();
            let mut tx = TenantTx::begin(&pool, org_id).await?;
            let log = telephony::simulate_ring(&mut tx, channel, from_phone, caller_name).await?;
            tx.commit().await?;
            println!(
                "Ringing ({}) from {} [call {}]",
                log.channel,
                log.from_phone.as_deref().unwrap_or(from_phone),
                log.id
            );
        }
        _ => bail!("{USAGE}"),
    }
    Ok(())
}

async fn studio_id(pool: &sqlx::PgPool, slug: &str) -> anyhow::Result<Uuid> {
    sqlx::query_scalar("SELECT id FROM organizations WHERE slug = $1")
        .bind(slug)
        .fetch_optional(pool)
        .await?
        .with_context(|| format!("no studio with the slug {slug:?}"))
}

async fn create_studio(
    pool: &sqlx::PgPool,
    slug: &str,
    name: &str,
    owner_phone: &str,
    owner_name: &str,
    timezone: Option<&str>,
) -> anyhow::Result<()> {
    let (org, owner) = orgs::provision(
        pool,
        ProvisionStudio {
            name: name.to_string(),
            slug: slug.to_string(),
            owner_phone: owner_phone.to_string(),
            owner_name: owner_name.to_string(),
            timezone: timezone.map(str::to_string),
        },
    )
    .await
    .map_err(|e| anyhow::anyhow!("{e}"))?;
    println!(
        "Created studio {} ({}, {}). Owner: {} ({}).",
        org.name, org.slug, org.timezone, owner.name, owner.phone
    );
    Ok(())
}

async fn erase_person(
    pool: &sqlx::PgPool,
    slug: &str,
    student_id_raw: &str,
    owner_phone_raw: &str,
    reason: &str,
) -> anyhow::Result<()> {
    let org_id: Uuid = sqlx::query_scalar("SELECT id FROM organizations WHERE slug = $1")
        .bind(slug)
        .fetch_optional(pool)
        .await?
        .with_context(|| {
            format!("no studio with the slug {slug:?}. Run: ncrm-admin studio list")
        })?;
    let student_id: Uuid = student_id_raw
        .parse()
        .with_context(|| format!("invalid student id {student_id_raw:?}"))?;
    let owner_phone = phone::normalize(owner_phone_raw)
        .map_err(|_| anyhow::anyhow!("{owner_phone_raw:?} is not a phone number"))?;

    let mut tx = TenantTx::begin(pool, org_id).await?;
    let owner_staff_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM staff WHERE phone = $1 AND role = 'owner' AND active LIMIT 1",
    )
    .bind(&owner_phone)
    .fetch_optional(tx.conn())
    .await?
    .with_context(|| format!("no active owner with phone {owner_phone} in {slug}"))?;

    let job = students::erase_person(
        &mut tx,
        Actor {
            staff_id: owner_staff_id,
            role: StaffRole::Owner,
        },
        student_id,
        reason,
    )
    .await
    .map_err(|e| anyhow::anyhow!("{e}"))?;
    tx.commit().await?;

    println!(
        "Erased student {student_id} in {slug} (job {}, contacts removed: {}).",
        job.id, job.contacts_removed
    );
    Ok(())
}
