//! WhatsApp conversations: the inbox staff read, the messages in it, and
//! the queue of messages waiting to go out.
//!
//! A *conversation* is one phone number talking to one studio. Messages
//! come in through the webhook (`receive`), and go out by being written
//! as `queued` rows that the worker sends (`send_queued`). Nothing here
//! talks to WhatsApp directly except `send_queued`.
//!
//! Three rules shape the code:
//! - WhatsApp only lets a business write freely for 24 hours after the
//!   person last wrote. `reply` refuses outside that window instead of
//!   queueing something Meta would reject.
//! - Meta delivers webhooks at least once. An incoming message carries
//!   WhatsApp's own id; a second copy hits a unique index and is ignored.
//! - When staff reply, the bot goes quiet in that conversation for a
//!   while, so a person and the bot never talk over each other.

use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use crate::access::{Actor, Capability};
use crate::bot::{
    AiConfig, AiProvider, DEFAULT_AI_BASE, DEFAULT_AI_MODEL, DEFAULT_OPENAI_BASE,
    DEFAULT_OPENAI_MODEL,
};
use crate::db::TenantTx;
use crate::whatsapp::{InboundMedia, MessageSender, SendError};
use crate::{crypto, phone, validate, Error, Result};

/// How long the bot stays quiet after a person on the team replies.
pub const STAFF_TAKEOVER_HOURS: i64 = 12;
/// WhatsApp's customer-service window.
pub const REPLY_WINDOW_HOURS: i64 = 24;
/// How many times sending one message is tried.
const MAX_ATTEMPTS: i16 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[sqlx(type_name = "bot_mode", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum BotMode {
    Off,
    Menu,
    Ai,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, sqlx::Type)]
#[sqlx(type_name = "message_direction", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    In,
    Out,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, sqlx::Type)]
#[sqlx(type_name = "message_author", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum Author {
    Contact,
    Bot,
    Staff,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, sqlx::Type)]
#[sqlx(type_name = "message_status", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum MessageStatus {
    Received,
    Queued,
    Sending,
    Sent,
    Delivered,
    Read,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    Whatsapp,
    Instagram,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Conversation {
    pub id: Uuid,
    pub channel: Channel,
    pub phone: Option<String>,
    pub external_user_id: Option<String>,
    pub external_handle: Option<String>,
    pub lead_id: Option<Uuid>,
    /// The contact's name from the studio's own records, when the number
    /// is one of theirs.
    pub contact_name: Option<String>,
    /// What WhatsApp calls them. Unverified.
    pub profile_name: Option<String>,
    /// Their students' names, comma-separated.
    pub students: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub last_message_at: OffsetDateTime,
    /// The same moment on the studio's calendar and clock ("18:05"), so
    /// the dashboard never has to guess a time zone.
    pub last_on: Date,
    pub last_at: String,
    /// The latest message, cut short.
    pub preview: Option<String>,
    pub unread: i32,
    pub needs_staff: bool,
    /// Staff have taken over and the bot is quiet.
    pub bot_paused: bool,
    /// Whether a free-text reply would be delivered right now.
    pub can_reply: bool,
    pub failed_messages: i64,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Message {
    pub id: Uuid,
    pub direction: Direction,
    pub author: Author,
    pub staff_name: Option<String>,
    pub body: String,
    pub status: MessageStatus,
    pub error_code: Option<i32>,
    pub media_id: Option<String>,
    pub media_mime: Option<String>,
    pub media_filename: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    /// The studio's date and clock time for `created_at`.
    pub on_date: Date,
    pub at_time: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Thread {
    #[serde(flatten)]
    pub conversation: Conversation,
    /// Oldest first, the latest 200.
    pub messages: Vec<Message>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Reply {
    pub text: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LinkContact {
    pub phone: String,
}

#[derive(Debug, Clone)]
pub struct IncomingInstagram {
    pub sender_ig_id: String,
    pub message_id: String,
    pub text: String,
    pub profile_name: Option<String>,
    pub external_handle: Option<String>,
    pub lead_id: Option<Uuid>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct QuickReply {
    pub id: Uuid,
    pub title: String,
    pub category: String,
    pub body: String,
    pub sort_order: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewQuickReply {
    pub title: String,
    #[serde(default = "default_qr_cat")]
    pub category: String,
    pub body: String,
    #[serde(default)]
    pub sort_order: Option<i32>,
}

fn default_qr_cat() -> String {
    "general".into()
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct QuickReplyEdit {
    pub title: Option<String>,
    pub category: Option<String>,
    pub body: Option<String>,
    pub sort_order: Option<i32>,
}

#[derive(Debug, Clone)]
pub struct SendMedia {
    pub mime_type: String,
    pub filename: String,
    pub caption: Option<String>,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Serialize)]
pub struct EntityMessages {
    pub threads: Vec<Thread>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Settings {
    /// The studio has a WhatsApp number set.
    pub connected: bool,
    pub display_phone: Option<String>,
    pub bot_mode: BotMode,
    /// Messages really go out (WhatsApp is configured on the server).
    /// When false they are only written to the server's log.
    pub live: bool,
    /// Either a platform key or the studio's own key is configured.
    pub ai_available: bool,
    pub ai_provider: AiProvider,
    pub ai_model: Option<String>,
    pub ai_base_url: Option<String>,
    pub has_own_ai_key: bool,
    pub has_studio_waba_token: bool,
    pub meta_token_expired: bool,
    pub ig_connected: bool,
    pub ig_account_id: Option<String>,
    pub ig_username: Option<String>,
    pub meta_page_id: Option<String>,
    pub waiting: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SettingsEdit {
    pub bot_mode: BotMode,
}

#[derive(Clone, Deserialize)]
pub struct AiSettingsEdit {
    pub provider: AiProvider,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub clear_api_key: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct WaTemplate {
    pub id: Uuid,
    pub name: String,
    pub language: String,
    pub category: String,
    pub body: String,
    pub param_count: i16,
    pub approved: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewTemplate {
    pub name: String,
    #[serde(default = "default_lang")]
    pub language: String,
    #[serde(default = "default_cat")]
    pub category: String,
    pub body: String,
}

fn default_lang() -> String {
    "en".into()
}

fn default_cat() -> String {
    "utility".into()
}

#[derive(Debug, Clone, Deserialize)]
pub struct StartConversation {
    pub phone: String,
    pub template_id: Uuid,
    #[serde(default)]
    pub params: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SendTemplate {
    pub template_id: Uuid,
    #[serde(default)]
    pub params: Vec<String>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct WalletEntry {
    pub id: Uuid,
    pub kind: String,
    pub credits: i32,
    pub category: Option<String>,
    pub note: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, Serialize)]
pub struct MessageWallet {
    pub credits_balance: i32,
    pub used_this_month: i64,
    pub entries: Vec<WalletEntry>,
    pub live_billing: bool,
    pub packs: &'static [crate::billing::WalletPack],
}

#[derive(Debug, Clone, Deserialize)]
pub struct TopUpWallet {
    pub credits: i32,
    #[serde(default)]
    pub note: Option<String>,
}

const CONVERSATION_SELECT: &str = "
    SELECT c.id, c.channel, c.phone, c.external_user_id, c.external_handle, c.lead_id,
           k.name AS contact_name, c.profile_name,
           (SELECT string_agg(s.name, ', ' ORDER BY s.name)
              FROM student_contacts sc
              JOIN students s ON s.org_id = sc.org_id AND s.id = sc.student_id
             WHERE sc.org_id = k.org_id AND sc.contact_id = k.id) AS students,
           c.last_message_at,
           studio_date(c.org_id, c.last_message_at) AS last_on,
           to_char(c.last_message_at AT TIME ZONE o.timezone, 'HH24:MI') AS last_at,
           (SELECT left(m.body, 120) FROM messages m
             WHERE m.org_id = c.org_id AND m.conversation_id = c.id
             ORDER BY m.created_at DESC, m.id DESC LIMIT 1) AS preview,
           c.unread, c.needs_staff,
           coalesce(c.bot_paused_until > now(), false) AS bot_paused,
           coalesce(c.last_inbound_at > now() - make_interval(hours => $1), false) AS can_reply,
           (SELECT count(*)::bigint
              FROM messages m
             WHERE m.org_id = c.org_id
               AND m.conversation_id = c.id
               AND m.direction = 'out'
               AND m.status = 'failed') AS failed_messages
      FROM conversations c
      JOIN organizations o ON o.id = c.org_id
      LEFT JOIN contacts k ON k.org_id = c.org_id AND k.phone = c.phone";

// ------------------------------------------------------------------ inbox

/// Conversations, the ones waiting for a person first, then the newest.
pub async fn inbox(tx: &mut TenantTx, actor: Actor) -> Result<Vec<Conversation>> {
    inbox_filtered(tx, actor, None).await
}

/// Conversations optionally filtered by channel (`whatsapp` | `instagram`).
pub async fn inbox_filtered(
    tx: &mut TenantTx,
    actor: Actor,
    channel: Option<Channel>,
) -> Result<Vec<Conversation>> {
    actor.require(Capability::UseInbox)?;
    let rows = sqlx::query_as::<_, Conversation>(sqlx::AssertSqlSafe(format!(
        "{CONVERSATION_SELECT}
          WHERE ($2::text IS NULL OR c.channel = $2)
          ORDER BY c.needs_staff DESC, c.last_message_at DESC
          LIMIT 200"
    )))
    .bind(REPLY_WINDOW_HOURS as i32)
    .bind(channel)
    .fetch_all(tx.conn())
    .await?;
    Ok(rows)
}

async fn conversation(tx: &mut TenantTx, id: Uuid) -> Result<Conversation> {
    sqlx::query_as::<_, Conversation>(sqlx::AssertSqlSafe(format!(
        "{CONVERSATION_SELECT} WHERE c.id = $2"
    )))
    .bind(REPLY_WINDOW_HOURS as i32)
    .bind(id)
    .fetch_optional(tx.conn())
    .await?
    .ok_or(Error::NotFound)
}

/// Serialize replies against concurrent bot turns on this conversation and verify the 24h window.
async fn lock_conversation_for_reply(tx: &mut TenantTx, id: Uuid) -> Result<Conversation> {
    let exists: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM conversations WHERE id = $1 FOR NO KEY UPDATE")
            .bind(id)
            .fetch_optional(tx.conn())
            .await?;
    if exists.is_none() {
        return Err(Error::NotFound);
    }
    let c = conversation(tx, id).await?;
    if !c.can_reply {
        return Err(Error::Invalid(format!(
            "They last wrote more than {REPLY_WINDOW_HOURS} hours ago. WhatsApp only delivers a reply within {REPLY_WINDOW_HOURS} hours of their message."
        )));
    }
    Ok(c)
}

async fn load_thread(tx: &mut TenantTx, id: Uuid) -> Result<Thread> {
    let conversation = conversation(tx, id).await?;
    let mut messages = sqlx::query_as::<_, Message>(
        "SELECT m.id, m.direction, m.author, st.name AS staff_name, m.body, m.status, m.error_code,
                m.media_id, m.media_mime, m.media_filename, m.created_at,
                studio_date(m.org_id, m.created_at) AS on_date,
                to_char(m.created_at AT TIME ZONE o.timezone, 'HH24:MI') AS at_time
           FROM messages m
           JOIN organizations o ON o.id = m.org_id
           LEFT JOIN staff st ON st.org_id = m.org_id AND st.id = m.staff_id
          WHERE m.conversation_id = $1
          ORDER BY m.created_at DESC, m.id DESC
          LIMIT 200",
    )
    .bind(id)
    .fetch_all(tx.conn())
    .await?;
    messages.reverse();
    Ok(Thread {
        conversation,
        messages,
    })
}

/// One conversation with its messages. Opening it marks it read.
pub async fn thread(tx: &mut TenantTx, actor: Actor, id: Uuid) -> Result<Thread> {
    actor.require(Capability::UseInbox)?;
    sqlx::query("UPDATE conversations SET unread = 0 WHERE id = $1 AND unread > 0")
        .bind(id)
        .execute(tx.conn())
        .await?;
    load_thread(tx, id).await
}

/// A person on the team replies. The bot goes quiet in this conversation
/// for `STAFF_TAKEOVER_HOURS`.
pub async fn reply(tx: &mut TenantTx, actor: Actor, id: Uuid, reply: Reply) -> Result<Thread> {
    actor.require(Capability::UseInbox)?;
    let text = validate::required(&reply.text, 1000, "The message")?;
    let _c = lock_conversation_for_reply(tx, id).await?;
    insert_outgoing(tx, id, Author::Staff, Some(actor.staff_id), &text).await?;
    sqlx::query(
        "UPDATE conversations
            SET needs_staff = false, unread = 0,
                last_message_at = GREATEST(last_message_at, clock_timestamp()),
                bot_paused_until = clock_timestamp() + make_interval(hours => $2)
          WHERE id = $1",
    )
    .bind(id)
    .bind(STAFF_TAKEOVER_HOURS as i32)
    .execute(tx.conn())
    .await?;
    thread(tx, actor, id).await
}

/// Let the bot answer again, and clear "needs a person".
pub async fn hand_back(tx: &mut TenantTx, actor: Actor, id: Uuid) -> Result<Thread> {
    actor.require(Capability::UseInbox)?;
    let done = sqlx::query(
        "UPDATE conversations SET bot_paused_until = NULL, needs_staff = false WHERE id = $1",
    )
    .bind(id)
    .execute(tx.conn())
    .await?
    .rows_affected();
    if done == 0 {
        return Err(Error::NotFound);
    }
    thread(tx, actor, id).await
}

async fn insert_outgoing(
    tx: &mut TenantTx,
    conversation_id: Uuid,
    author: Author,
    staff_id: Option<Uuid>,
    text: &str,
) -> Result<Uuid> {
    insert_outgoing_full(
        tx,
        conversation_id,
        author,
        staff_id,
        text,
        None,
        None,
        None,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn insert_outgoing_full(
    tx: &mut TenantTx,
    conversation_id: Uuid,
    author: Author,
    staff_id: Option<Uuid>,
    text: &str,
    template: Option<&str>,
    template_language: Option<&str>,
    template_params: Option<&serde_json::Value>,
) -> Result<Uuid> {
    let id = sqlx::query_scalar(
        "INSERT INTO messages
            (org_id, conversation_id, direction, author, staff_id, body,
             template, template_language, template_params, status, created_at)
         VALUES ($1, $2, 'out', $3, $4, $5, $6, $7, $8, 'queued', clock_timestamp())
         RETURNING id",
    )
    .bind(tx.org_id())
    .bind(conversation_id)
    .bind(author)
    .bind(staff_id)
    .bind(text)
    .bind(template)
    .bind(template_language)
    .bind(template_params)
    .fetch_one(tx.conn())
    .await?;
    Ok(id)
}

/// Media attachment info for `GET /inbox/media/{message_id}`.
pub async fn media_info(
    tx: &mut TenantTx,
    actor: Actor,
    message_id: Uuid,
) -> Result<(String, Option<String>, Option<String>)> {
    actor.require(Capability::UseInbox)?;
    let found: Option<(Option<String>, Option<String>, Option<String>)> =
        sqlx::query_as("SELECT media_id, media_mime, media_filename FROM messages WHERE id = $1")
            .bind(message_id)
            .fetch_optional(tx.conn())
            .await?;
    let Some((Some(media_id), mime, filename)) = found else {
        return Err(Error::NotFound);
    };
    Ok((media_id, mime, filename))
}

const ALLOWED_OUTBOUND_MIME: &[&str] = &[
    "image/jpeg",
    "image/png",
    "image/webp",
    "application/pdf",
    "audio/mpeg",
    "audio/ogg",
    "video/mp4",
];
pub const MAX_OUTBOUND_MEDIA_BYTES: usize = 2 * 1024 * 1024;

fn clean_media_filename(raw: &str, mime: &str) -> String {
    let base = std::path::Path::new(raw.trim())
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let safe: String = base
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' '))
        .take(120)
        .collect();
    let trimmed = safe.trim();
    if !trimmed.is_empty() {
        return trimmed.to_string();
    }
    match mime {
        "image/png" => "image.png",
        "image/jpeg" => "image.jpg",
        "image/webp" => "image.webp",
        "application/pdf" => "document.pdf",
        "audio/mpeg" => "audio.mp3",
        "audio/ogg" => "audio.ogg",
        "video/mp4" => "video.mp4",
        _ => "attachment.bin",
    }
    .into()
}

/// Queue an outbound attachment (`image/*`, `application/pdf`, audio/mp4 <= 2 MiB)
/// within the 24-hour conversation window.
pub async fn send_media(
    tx: &mut TenantTx,
    actor: Actor,
    id: Uuid,
    media: SendMedia,
) -> Result<Thread> {
    actor.require(Capability::UseInbox)?;
    let mime = media
        .mime_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if !ALLOWED_OUTBOUND_MIME.contains(&mime.as_str()) {
        return Err(Error::Invalid(
            "Allowed attachments: JPEG, PNG, WebP images, PDF, MP3/OGG audio, or MP4 video.".into(),
        ));
    }
    if media.bytes.is_empty() || media.bytes.len() > MAX_OUTBOUND_MEDIA_BYTES {
        return Err(Error::Invalid(
            "Attachment must be between 1 byte and 2 MB.".into(),
        ));
    }
    let filename = clean_media_filename(&media.filename, &mime);
    let _c = lock_conversation_for_reply(tx, id).await?;
    let body = match validate::optional(media.caption, 1000, "Caption")? {
        Some(cap) => cap,
        None => format!("Attachment: {filename}"),
    };
    let msg_id: Uuid = sqlx::query_scalar(
        "INSERT INTO messages
            (org_id, conversation_id, direction, author, staff_id, body,
             media_id, media_mime, media_filename, status, created_at)
         VALUES ($1, $2, 'out', 'staff', $3, $4, $5, $6, $7, 'queued', clock_timestamp())
         RETURNING id",
    )
    .bind(tx.org_id())
    .bind(id)
    .bind(actor.staff_id)
    .bind(&body)
    .bind(format!("test-media-{}", Uuid::new_v4().simple()))
    .bind(&mime)
    .bind(&filename)
    .fetch_one(tx.conn())
    .await?;
    sqlx::query(
        "INSERT INTO outbound_media_blobs (message_id, org_id, bytes)
         VALUES ($1, $2, $3)",
    )
    .bind(msg_id)
    .bind(tx.org_id())
    .bind(&media.bytes)
    .execute(tx.conn())
    .await?;
    sqlx::query(
        "UPDATE conversations
            SET needs_staff = false, unread = 0,
                last_message_at = GREATEST(last_message_at, clock_timestamp()),
                bot_paused_until = clock_timestamp() + make_interval(hours => $2)
          WHERE id = $1",
    )
    .bind(id)
    .bind(STAFF_TAKEOVER_HOURS as i32)
    .execute(tx.conn())
    .await?;
    thread(tx, actor, id).await
}

/// Fetch locally cached outbound media bytes (used by TestMode preview/download).
pub async fn local_media_blob(
    tx: &mut TenantTx,
    actor: Actor,
    message_id: Uuid,
) -> Result<Option<Vec<u8>>> {
    actor.require(Capability::UseInbox)?;
    let bytes: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT bytes FROM outbound_media_blobs WHERE message_id = $1")
            .bind(message_id)
            .fetch_optional(tx.conn())
            .await?;
    Ok(bytes)
}

// --------------------------------------------------------- saved quick replies

fn check_qr_category(raw: &str) -> Result<String> {
    let cat = raw.trim().to_ascii_lowercase();
    if matches!(cat.as_str(), "fees" | "trial" | "schedule" | "general") {
        Ok(cat)
    } else {
        Err(Error::Invalid(
            "Choose fees, trial, schedule, or general.".into(),
        ))
    }
}

pub async fn list_quick_replies(tx: &mut TenantTx, actor: Actor) -> Result<Vec<QuickReply>> {
    actor.require(Capability::UseInbox)?;
    let rows = sqlx::query_as::<_, QuickReply>(
        "SELECT id, title, category, body, sort_order, created_at
           FROM quick_replies
          ORDER BY sort_order, lower(title), created_at",
    )
    .fetch_all(tx.conn())
    .await?;
    Ok(rows)
}

pub async fn create_quick_reply(
    tx: &mut TenantTx,
    actor: Actor,
    new: NewQuickReply,
) -> Result<QuickReply> {
    actor.require(Capability::ManageMessaging)?;
    let title = validate::required(&new.title, 80, "Quick reply title")?;
    let category = check_qr_category(&new.category)?;
    let body = validate::required(&new.body, 1000, "Quick reply text")?;
    let sort_order = new.sort_order.unwrap_or(0);
    let row = sqlx::query_as::<_, QuickReply>(
        "INSERT INTO quick_replies (org_id, title, category, body, sort_order)
         VALUES ($1, $2, $3, $4, $5)
         RETURNING id, title, category, body, sort_order, created_at",
    )
    .bind(tx.org_id())
    .bind(&title)
    .bind(&category)
    .bind(&body)
    .bind(sort_order)
    .fetch_one(tx.conn())
    .await?;
    Ok(row)
}

pub async fn update_quick_reply(
    tx: &mut TenantTx,
    actor: Actor,
    id: Uuid,
    edit: QuickReplyEdit,
) -> Result<QuickReply> {
    actor.require(Capability::ManageMessaging)?;
    let existing = sqlx::query_as::<_, QuickReply>(
        "SELECT id, title, category, body, sort_order, created_at FROM quick_replies WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(tx.conn())
    .await?
    .ok_or(Error::NotFound)?;

    let title = match edit.title {
        Some(t) => validate::required(&t, 80, "Quick reply title")?,
        None => existing.title,
    };
    let category = match edit.category {
        Some(c) => check_qr_category(&c)?,
        None => existing.category,
    };
    let body = match edit.body {
        Some(b) => validate::required(&b, 1000, "Quick reply text")?,
        None => existing.body,
    };
    let sort_order = edit.sort_order.unwrap_or(existing.sort_order);
    let updated = sqlx::query_as::<_, QuickReply>(
        "UPDATE quick_replies
            SET title = $2, category = $3, body = $4, sort_order = $5, updated_at = now()
          WHERE id = $1
         RETURNING id, title, category, body, sort_order, created_at",
    )
    .bind(id)
    .bind(&title)
    .bind(&category)
    .bind(&body)
    .bind(sort_order)
    .fetch_one(tx.conn())
    .await?;
    Ok(updated)
}

pub async fn delete_quick_reply(tx: &mut TenantTx, actor: Actor, id: Uuid) -> Result<()> {
    actor.require(Capability::ManageMessaging)?;
    let done = sqlx::query("DELETE FROM quick_replies WHERE id = $1")
        .bind(id)
        .execute(tx.conn())
        .await?
        .rows_affected();
    if done == 0 {
        return Err(Error::NotFound);
    }
    Ok(())
}

/// Starter quick-reply templates seeded when a new studio is provisioned.
pub(crate) async fn seed_default_quick_replies(tx: &mut TenantTx) -> Result<()> {
    let existing: i64 = sqlx::query_scalar("SELECT count(*) FROM quick_replies")
        .fetch_one(tx.conn())
        .await?;
    if existing > 0 {
        return Ok(());
    }
    let defaults = [
        (
            "Fee Structure & Plans",
            "fees",
            "Hi {{name}}, thank you for reaching out to {{studio}}! Our monthly batch fees & class packs vary by style and branch. Reply with your preferred dance style or book a trial via {{inquiry_url}} and our team will share exact plans.",
            1,
        ),
        (
            "Book a Trial Class",
            "trial",
            "Hi {{name}}, we'd love to welcome you for a trial class at {{studio}}! Please share your preferred branch, dance style, and convenient time slot — or book directly at {{inquiry_url}}.",
            2,
        ),
        (
            "Fee Payment Reminder",
            "fees",
            "Hi {{name}}, gentle reminder from {{studio}} regarding the upcoming fee due. You can pay via UPI, card, or cash at the front desk. Let us know if you need a payment link!",
            3,
        ),
        (
            "Studio Timings & Location",
            "schedule",
            "Hi {{name}}, our classes run across morning & evening batches at {{studio}}. Share your age group and dance style so we can suggest the best batch timing!",
            4,
        ),
    ];
    for (title, cat, body, order) in defaults {
        sqlx::query(
            "INSERT INTO quick_replies (org_id, title, category, body, sort_order)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(tx.org_id())
        .bind(title)
        .bind(cat)
        .bind(body)
        .bind(order)
        .execute(tx.conn())
        .await?;
    }
    Ok(())
}

/// Centralized communication log across all linked contacts and converted IG leads for one student.
pub async fn student_messages(
    tx: &mut TenantTx,
    actor: Actor,
    student_id: Uuid,
) -> Result<EntityMessages> {
    actor.require(Capability::ManageStudents)?;
    actor.require(Capability::UseInbox)?;
    let exists: bool = sqlx::query_scalar("SELECT exists(SELECT 1 FROM students WHERE id = $1)")
        .bind(student_id)
        .fetch_one(tx.conn())
        .await?;
    if !exists {
        return Err(Error::NotFound);
    }
    let conv_ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT DISTINCT c.id
           FROM conversations c
          WHERE c.phone IN (
              SELECT k.phone
                FROM student_contacts sc
                JOIN contacts k ON k.org_id = sc.org_id AND k.id = sc.contact_id
               WHERE sc.student_id = $1
          )
             OR c.lead_id IN (
              SELECT l.id FROM studio_leads l WHERE l.converted_student_id = $1
          )",
    )
    .bind(student_id)
    .fetch_all(tx.conn())
    .await?;
    let mut threads = Vec::with_capacity(conv_ids.len());
    for cid in conv_ids {
        threads.push(load_thread(tx, cid).await?);
    }
    threads.sort_by(|a, b| {
        b.conversation
            .last_message_at
            .cmp(&a.conversation.last_message_at)
    });
    Ok(EntityMessages { threads })
}

/// Centralized communication log for one lead (matched by lead link or normalized phone).
pub async fn lead_messages(
    tx: &mut TenantTx,
    actor: Actor,
    lead_id: Uuid,
) -> Result<EntityMessages> {
    actor.require(Capability::UseInbox)?;
    let row_opt: Option<(Option<String>, Option<String>)> =
        sqlx::query_as("SELECT phone, ig_user_id FROM studio_leads WHERE id = $1")
            .bind(lead_id)
            .fetch_optional(tx.conn())
            .await?;
    let Some((maybe_phone, maybe_ig)) = row_opt else {
        return Err(Error::NotFound);
    };
    let norm_phone = maybe_phone
        .as_deref()
        .and_then(|p| phone::normalize(p).ok());
    let conv_ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id
           FROM conversations
          WHERE lead_id = $1
             OR ($2::text IS NOT NULL AND phone = $2)
             OR ($3::text IS NOT NULL AND channel = 'instagram' AND external_user_id = $3)
          ORDER BY last_message_at DESC",
    )
    .bind(lead_id)
    .bind(norm_phone.as_deref())
    .bind(maybe_ig.as_deref())
    .fetch_all(tx.conn())
    .await?;
    let mut threads = Vec::with_capacity(conv_ids.len());
    for cid in conv_ids {
        threads.push(load_thread(tx, cid).await?);
    }
    Ok(EntityMessages { threads })
}

/// Associate an E.164 contact phone number onto an omnichannel/Instagram conversation.
pub async fn link_conversation_contact(
    tx: &mut TenantTx,
    actor: Actor,
    conversation_id: Uuid,
    req: LinkContact,
) -> Result<Thread> {
    actor.require(Capability::UseInbox)?;
    let conv = conversation(tx, conversation_id).await?;
    let norm_phone = phone::normalize(&req.phone)?;

    if conv.channel == Channel::Whatsapp && conv.phone.as_deref() != Some(norm_phone.as_str()) {
        return Err(Error::Invalid(
            "WhatsApp conversations are already keyed by their phone number.".into(),
        ));
    }

    sqlx::query("UPDATE conversations SET phone = $2 WHERE id = $1")
        .bind(conversation_id)
        .bind(norm_phone.as_str())
        .execute(tx.conn())
        .await?;

    if let Some(lid) = conv.lead_id {
        sqlx::query(
            "UPDATE studio_leads SET phone = coalesce(phone, $2), updated_at = now()
              WHERE id = $1",
        )
        .bind(lid)
        .bind(norm_phone.as_str())
        .execute(tx.conn())
        .await?;
    }

    load_thread(tx, conversation_id).await
}

// --------------------------------------------------------- approved templates

fn template_param_count(body: &str) -> Result<i16> {
    let mut max_n: usize = 0;
    let mut rest = body;
    while let Some(pos) = rest.find("{{") {
        rest = &rest[pos + 2..];
        let Some(end) = rest.find("}}") else {
            return Err(Error::Invalid("Unclosed template placeholder `{{`.".into()));
        };
        let num_str = rest[..end].trim();
        let Ok(n) = num_str.parse::<usize>() else {
            return Err(Error::Invalid(
                "Template placeholders must be numbers like {{1}}, {{2}}.".into(),
            ));
        };
        if !(1..=10).contains(&n) {
            return Err(Error::Invalid(
                "Template placeholders must be between {{1}} and {{10}}.".into(),
            ));
        }
        max_n = max_n.max(n);
        rest = &rest[end + 2..];
    }
    Ok(max_n as i16)
}

fn render_template_body(body: &str, expected: i16, params: &[String]) -> Result<String> {
    if params.len() != expected as usize {
        return Err(Error::Invalid(format!(
            "This template needs {expected} value(s)."
        )));
    }
    let mut out = body.to_string();
    for (idx, val) in params.iter().enumerate() {
        let clean = validate::required(val, 250, "Template value")?;
        out = out.replace(&format!("{{{{{}}}}}", idx + 1), &clean);
    }
    Ok(out)
}

pub async fn list_templates(tx: &mut TenantTx, actor: Actor) -> Result<Vec<WaTemplate>> {
    actor.require(Capability::UseInbox)?;
    let rows = sqlx::query_as::<_, WaTemplate>(
        "SELECT id, name, language, category, body, param_count, approved, created_at
           FROM wa_templates
          ORDER BY name, language",
    )
    .fetch_all(tx.conn())
    .await?;
    Ok(rows)
}

pub async fn create_template(
    tx: &mut TenantTx,
    actor: Actor,
    new: NewTemplate,
) -> Result<WaTemplate> {
    actor.require(Capability::ManageMessaging)?;
    let name = new.name.trim().to_string();
    if name.is_empty()
        || name.len() > 128
        || !name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    {
        return Err(Error::Invalid(
            "Template names use lowercase letters, digits and underscores only.".into(),
        ));
    }
    let language = validate::required(&new.language, 16, "Language")?;
    if !matches!(
        new.category.as_str(),
        "utility" | "marketing" | "authentication"
    ) {
        return Err(Error::Invalid(
            "Choose utility, marketing, or authentication.".into(),
        ));
    }
    let body = validate::required(&new.body, 1024, "Template wording")?;
    let param_count = template_param_count(&body)?;
    let tpl = sqlx::query_as::<_, WaTemplate>(
        "INSERT INTO wa_templates (org_id, name, language, category, body, param_count)
         VALUES ($1, $2, $3, $4, $5, $6)
         RETURNING id, name, language, category, body, param_count, approved, created_at",
    )
    .bind(tx.org_id())
    .bind(&name)
    .bind(&language)
    .bind(&new.category)
    .bind(&body)
    .bind(param_count)
    .fetch_one(tx.conn())
    .await?;
    crate::audit::record(
        tx,
        crate::audit::NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "messaging.template_created".into(),
            entity: "wa_template".into(),
            entity_id: Some(tpl.id),
            detail: serde_json::json!({ "name": tpl.name }),
        },
    )
    .await?;
    Ok(tpl)
}

pub async fn delete_template(tx: &mut TenantTx, actor: Actor, id: Uuid) -> Result<()> {
    actor.require(Capability::ManageMessaging)?;
    let done = sqlx::query("DELETE FROM wa_templates WHERE id = $1")
        .bind(id)
        .execute(tx.conn())
        .await?
        .rows_affected();
    if done == 0 {
        return Err(Error::NotFound);
    }
    Ok(())
}

/// Start (or reopen) a WhatsApp conversation using an approved template.
pub async fn start_conversation(
    tx: &mut TenantTx,
    actor: Actor,
    req: StartConversation,
) -> Result<Thread> {
    actor.require(Capability::UseInbox)?;
    let formatted_phone = phone::normalize(&req.phone)?;
    let tpl = sqlx::query_as::<_, WaTemplate>(
        "SELECT id, name, language, category, body, param_count, approved, created_at
           FROM wa_templates WHERE id = $1",
    )
    .bind(req.template_id)
    .fetch_optional(tx.conn())
    .await?
    .ok_or_else(|| Error::Invalid("Choose an approved template.".into()))?;
    if !tpl.approved {
        return Err(Error::Invalid("This template is not approved yet.".into()));
    }
    let rendered = render_template_body(&tpl.body, tpl.param_count, &req.params)?;
    let conv_id: Uuid = sqlx::query_scalar(
        "INSERT INTO conversations (org_id, channel, phone, bot_paused_until, last_message_at)
         VALUES ($1, 'whatsapp', $2, now() + make_interval(hours => $3), now())
         ON CONFLICT (org_id, phone) WHERE channel = 'whatsapp' AND phone IS NOT NULL DO UPDATE
            SET bot_paused_until = now() + make_interval(hours => $3),
                last_message_at = now(),
                needs_staff = false
         RETURNING id",
    )
    .bind(tx.org_id())
    .bind(&formatted_phone)
    .bind(STAFF_TAKEOVER_HOURS as i32)
    .fetch_one(tx.conn())
    .await?;
    let params_json = serde_json::to_value(&req.params).unwrap_or(serde_json::json!([]));
    insert_outgoing_full(
        tx,
        conv_id,
        Author::Staff,
        Some(actor.staff_id),
        &rendered,
        Some(&tpl.name),
        Some(&tpl.language),
        Some(&params_json),
    )
    .await?;
    thread(tx, actor, conv_id).await
}

/// Send an approved template on an existing conversation (works even after 24h).
pub async fn send_template_in_thread(
    tx: &mut TenantTx,
    actor: Actor,
    conversation_id: Uuid,
    req: SendTemplate,
) -> Result<Thread> {
    actor.require(Capability::UseInbox)?;
    let conv = conversation(tx, conversation_id).await?;
    if conv.channel != Channel::Whatsapp {
        return Err(Error::Invalid(
            "Approved WhatsApp templates can only be sent on WhatsApp threads.".into(),
        ));
    }
    let tpl = sqlx::query_as::<_, WaTemplate>(
        "SELECT id, name, language, category, body, param_count, approved, created_at
           FROM wa_templates WHERE id = $1",
    )
    .bind(req.template_id)
    .fetch_optional(tx.conn())
    .await?
    .ok_or_else(|| Error::Invalid("Choose an approved template.".into()))?;
    if !tpl.approved {
        return Err(Error::Invalid("This template is not approved yet.".into()));
    }
    let rendered = render_template_body(&tpl.body, tpl.param_count, &req.params)?;
    let params_json = serde_json::to_value(&req.params).unwrap_or(serde_json::json!([]));
    insert_outgoing_full(
        tx,
        conversation_id,
        Author::Staff,
        Some(actor.staff_id),
        &rendered,
        Some(&tpl.name),
        Some(&tpl.language),
        Some(&params_json),
    )
    .await?;
    sqlx::query(
        "UPDATE conversations
            SET needs_staff = false, unread = 0, last_message_at = now(),
                bot_paused_until = now() + make_interval(hours => $2)
          WHERE id = $1",
    )
    .bind(conversation_id)
    .bind(STAFF_TAKEOVER_HOURS as i32)
    .execute(tx.conn())
    .await?;
    thread(tx, actor, conversation_id).await
}

pub(crate) async fn find_approved_template(
    tx: &mut TenantTx,
    name: &str,
) -> Result<Option<WaTemplate>> {
    let tpl = sqlx::query_as::<_, WaTemplate>(
        "SELECT id, name, language, category, body, param_count, approved, created_at
           FROM wa_templates
          WHERE name = $1 AND approved
          ORDER BY (language = 'en') DESC, created_at
          LIMIT 1",
    )
    .bind(name)
    .fetch_optional(tx.conn())
    .await?;
    Ok(tpl)
}

pub(crate) async fn get_template_by_id(
    tx: &mut TenantTx,
    template_id: Uuid,
) -> Result<Option<WaTemplate>> {
    let tpl = sqlx::query_as::<_, WaTemplate>(
        "SELECT id, name, language, category, body, param_count, approved, created_at
           FROM wa_templates
          WHERE id = $1",
    )
    .bind(template_id)
    .fetch_optional(tx.conn())
    .await?;
    Ok(tpl)
}

pub(crate) async fn render_approved_template(
    tpl: &WaTemplate,
    params: &[String],
) -> Result<(String, serde_json::Value)> {
    if !tpl.approved {
        return Err(Error::Invalid("This template is not approved yet.".into()));
    }
    let rendered = render_template_body(&tpl.body, tpl.param_count, params)?;
    let params_json = serde_json::to_value(params).unwrap_or(serde_json::json!([]));
    Ok((rendered, params_json))
}

pub(crate) async fn can_reply_in_window(tx: &mut TenantTx, phone_str: &str) -> Result<bool> {
    let formatted = phone::normalize(phone_str)?;
    let ok: Option<bool> = sqlx::query_scalar(
        "SELECT coalesce(last_inbound_at > now() - make_interval(hours => $2), false)
           FROM conversations WHERE channel = 'whatsapp' AND phone = $1",
    )
    .bind(formatted.as_str())
    .bind(REPLY_WINDOW_HOURS as i32)
    .fetch_optional(tx.conn())
    .await?;
    Ok(ok.unwrap_or(false))
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn queue_for_phone(
    tx: &mut TenantTx,
    phone_str: &str,
    author: Author,
    staff_id: Option<Uuid>,
    body: &str,
    template: Option<&str>,
    template_language: Option<&str>,
    template_params: Option<&serde_json::Value>,
    mark_needs_staff: bool,
) -> Result<(Uuid, Uuid)> {
    let formatted = phone::normalize(phone_str)?;
    let conv_id: Uuid = sqlx::query_scalar(
        "INSERT INTO conversations (org_id, channel, phone, last_message_at, needs_staff)
         VALUES ($1, 'whatsapp', $2, now(), $3)
         ON CONFLICT (org_id, phone) WHERE channel = 'whatsapp' AND phone IS NOT NULL DO UPDATE
            SET last_message_at = now(),
                needs_staff = conversations.needs_staff OR EXCLUDED.needs_staff
         RETURNING id",
    )
    .bind(tx.org_id())
    .bind(formatted.as_str())
    .bind(mark_needs_staff)
    .fetch_one(tx.conn())
    .await?;
    let msg_id = insert_outgoing_full(
        tx,
        conv_id,
        author,
        staff_id,
        body,
        template,
        template_language,
        template_params,
    )
    .await?;
    Ok((conv_id, msg_id))
}

/// Studio WhatsApp message wallet balance and recent transactions.
pub async fn wallet(tx: &mut TenantTx, actor: Actor) -> Result<MessageWallet> {
    wallet_for_mode(tx, actor, false).await
}

pub async fn wallet_for_mode(
    tx: &mut TenantTx,
    actor: Actor,
    live_billing: bool,
) -> Result<MessageWallet> {
    actor.require(Capability::ManageMessaging)?;
    sqlx::query(
        "INSERT INTO message_wallets (org_id, credits_balance)
         VALUES ($1, 250)
         ON CONFLICT (org_id) DO NOTHING",
    )
    .bind(tx.org_id())
    .execute(tx.conn())
    .await?;
    let credits_balance: i32 =
        sqlx::query_scalar("SELECT credits_balance FROM message_wallets WHERE org_id = $1")
            .bind(tx.org_id())
            .fetch_one(tx.conn())
            .await?;
    let today = tx.studio_today().await?;
    let month_start = today.replace_day(1).expect("every month has a first day");
    let used_this_month: i64 = sqlx::query_scalar(
        "SELECT coalesce(sum(-credits), 0)::bigint
           FROM wallet_entries
          WHERE kind = 'usage' AND studio_date(org_id, created_at) >= $1",
    )
    .bind(month_start)
    .fetch_one(tx.conn())
    .await?;
    let entries = sqlx::query_as::<_, WalletEntry>(
        "SELECT id, kind, credits, category, note, created_at
           FROM wallet_entries
          ORDER BY created_at DESC, id DESC
          LIMIT 40",
    )
    .fetch_all(tx.conn())
    .await?;
    Ok(MessageWallet {
        credits_balance,
        used_this_month,
        entries,
        live_billing,
        packs: crate::billing::WALLET_PACKS,
    })
}

/// Add message credits to the studio's wallet (`ManageBilling` / owner only).
pub async fn top_up_wallet(
    tx: &mut TenantTx,
    actor: Actor,
    credits: i32,
    note: Option<String>,
) -> Result<MessageWallet> {
    actor.require(Capability::ManageBilling)?;
    if !(1..=50_000).contains(&credits) {
        return Err(Error::Invalid(
            "Credits must be between 1 and 50,000.".into(),
        ));
    }
    let note = validate::optional(note, 200, "Note")?;
    sqlx::query(
        "INSERT INTO message_wallets (org_id, credits_balance)
         VALUES ($1, 250)
         ON CONFLICT (org_id) DO NOTHING",
    )
    .bind(tx.org_id())
    .execute(tx.conn())
    .await?;
    sqlx::query(
        "UPDATE message_wallets
            SET credits_balance = credits_balance + $2, updated_at = now()
          WHERE org_id = $1",
    )
    .bind(tx.org_id())
    .bind(credits)
    .execute(tx.conn())
    .await?;
    sqlx::query(
        "INSERT INTO wallet_entries (org_id, kind, credits, note, created_by)
         VALUES ($1, 'top_up', $2, $3, $4)",
    )
    .bind(tx.org_id())
    .bind(credits)
    .bind(&note)
    .bind(actor.staff_id)
    .execute(tx.conn())
    .await?;
    crate::audit::record(
        tx,
        crate::audit::NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "messaging.wallet_topped_up".into(),
            entity: "organization".into(),
            entity_id: Some(tx.org_id()),
            detail: serde_json::json!({ "credits": credits }),
        },
    )
    .await?;
    wallet(tx, actor).await
}

// --------------------------------------------------------------- settings

#[derive(sqlx::FromRow)]
struct SettingsRow {
    wa_phone_number_id: Option<String>,
    wa_display_phone: Option<String>,
    ig_account_id: Option<String>,
    ig_username: Option<String>,
    meta_page_id: Option<String>,
    bot_mode: BotMode,
    ai_provider: String,
    ai_model: Option<String>,
    ai_base_url: Option<String>,
    has_own_key: bool,
    has_studio_waba_token: bool,
}

pub async fn settings(
    tx: &mut TenantTx,
    actor: Actor,
    live: bool,
    platform_ai_available: bool,
) -> Result<Settings> {
    actor.require(Capability::UseInbox)?;
    let row = sqlx::query_as::<_, SettingsRow>(
        "SELECT wa_phone_number_id, wa_display_phone, ig_account_id, ig_username, meta_page_id,
                bot_mode, ai_provider, ai_model, ai_base_url,
                (ai_api_key_enc IS NOT NULL) AS has_own_key,
                (wa_access_token_encrypted IS NOT NULL) AS has_studio_waba_token
           FROM organizations WHERE id = $1",
    )
    .bind(tx.org_id())
    .fetch_one(tx.conn())
    .await?;
    let waiting: i64 = sqlx::query_scalar("SELECT count(*) FROM conversations WHERE needs_staff")
        .fetch_one(tx.conn())
        .await?;
    let latest_out_error: Option<i32> = sqlx::query_scalar(
        "SELECT error_code
           FROM messages
          WHERE org_id = $1 AND direction = 'out' AND status IN ('sent', 'delivered', 'read', 'failed')
          ORDER BY sent_at DESC NULLS LAST, created_at DESC
          LIMIT 1",
    )
    .bind(tx.org_id())
    .fetch_optional(tx.conn())
    .await?
    .flatten();
    let ai_provider = AiProvider::parse(&row.ai_provider).unwrap_or(AiProvider::Platform);
    let ai_available = match ai_provider {
        AiProvider::Platform => platform_ai_available,
        AiProvider::Anthropic | AiProvider::OpenAi => row.has_own_key,
        AiProvider::OpenAiCompatible => row.ai_base_url.is_some() && row.has_own_key,
    };
    Ok(Settings {
        connected: row.wa_phone_number_id.is_some(),
        display_phone: row.wa_display_phone,
        bot_mode: row.bot_mode,
        live,
        ai_available,
        ai_provider,
        ai_model: row.ai_model,
        ai_base_url: row.ai_base_url,
        has_own_ai_key: row.has_own_key,
        has_studio_waba_token: row.has_studio_waba_token,
        meta_token_expired: latest_out_error == Some(190),
        ig_connected: row.ig_account_id.is_some() || row.meta_page_id.is_some(),
        ig_account_id: row.ig_account_id,
        ig_username: row.ig_username,
        meta_page_id: row.meta_page_id,
        waiting,
    })
}

/// Update per-studio AI provider, model, base URL and optional encrypted API key.
pub async fn set_ai_settings(
    tx: &mut TenantTx,
    actor: Actor,
    secret: &[u8],
    allow_loopback_base: bool,
    edit: AiSettingsEdit,
) -> Result<()> {
    actor.require(Capability::ManageMessaging)?;
    crate::billing::require_feature(tx, crate::billing::Feature::AiBot).await?;
    let model = validate::optional(edit.model, 80, "Model name")?;
    let base_url = validate::optional(edit.base_url, 200, "AI endpoint URL")?
        .map(|u| u.trim_end_matches('/').to_string());
    if let Some(ref url) = base_url {
        let https = url.starts_with("https://");
        let loopback = allow_loopback_base && url.starts_with("http://127.0.0.1");
        let lower = url.to_ascii_lowercase();
        let private_host = lower.contains("://localhost")
            || lower.contains("://127.")
            || lower.contains("://0.0.0.0")
            || lower.contains("://[::1]")
            || lower.contains("169.254.");
        if (!https && !loopback)
            || url.contains('@')
            || url.contains(char::is_whitespace)
            || (!allow_loopback_base && private_host)
        {
            return Err(Error::Invalid(
                "AI endpoint URL must be a valid https:// address.".into(),
            ));
        }
    }
    if edit.provider == AiProvider::OpenAiCompatible && base_url.is_none() {
        return Err(Error::Invalid(
            "An OpenAI-compatible provider needs a base URL.".into(),
        ));
    }

    let current_has_key: bool =
        sqlx::query_scalar("SELECT ai_api_key_enc IS NOT NULL FROM organizations WHERE id = $1")
            .bind(tx.org_id())
            .fetch_one(tx.conn())
            .await?;

    let new_key_clean = edit
        .api_key
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty());
    let next_enc: Option<Vec<u8>> = if edit.provider == AiProvider::Platform || edit.clear_api_key {
        None
    } else if let Some(raw_key) = new_key_clean {
        if raw_key.len() > 300 {
            return Err(Error::Invalid("API key is too long.".into()));
        }
        Some(crypto::seal(secret, tx.org_id(), "ai_key", &raw_key)?)
    } else if current_has_key {
        sqlx::query_scalar("SELECT ai_api_key_enc FROM organizations WHERE id = $1")
            .bind(tx.org_id())
            .fetch_one(tx.conn())
            .await?
    } else {
        None
    };

    if edit.provider != AiProvider::Platform && next_enc.is_none() {
        return Err(Error::Invalid(
            "Enter an API key for your studio's AI provider.".into(),
        ));
    }

    sqlx::query(
        "UPDATE organizations
            SET ai_provider = $2, ai_model = $3, ai_base_url = $4, ai_api_key_enc = $5
          WHERE id = $1",
    )
    .bind(tx.org_id())
    .bind(edit.provider.as_str())
    .bind(&model)
    .bind(&base_url)
    .bind(next_enc)
    .execute(tx.conn())
    .await?;

    crate::audit::record(
        tx,
        crate::audit::NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "messaging.ai_settings_changed".into(),
            entity: "organization".into(),
            entity_id: Some(tx.org_id()),
            detail: serde_json::json!({
                "provider": edit.provider.as_str(),
                "model": model,
            }),
        },
    )
    .await?;
    Ok(())
}

/// Resolve runtime AI configuration for `bot::answer_with_secret`.
pub(crate) async fn studio_ai_config(
    tx: &mut TenantTx,
    secret: &[u8],
    platform_ai: Option<&AiConfig>,
) -> Result<Option<AiConfig>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        ai_provider: String,
        ai_model: Option<String>,
        ai_base_url: Option<String>,
        ai_api_key_enc: Option<Vec<u8>>,
    }
    let row = sqlx::query_as::<_, Row>(
        "SELECT ai_provider, ai_model, ai_base_url, ai_api_key_enc
           FROM organizations WHERE id = $1",
    )
    .bind(tx.org_id())
    .fetch_one(tx.conn())
    .await?;

    let provider = AiProvider::parse(&row.ai_provider).unwrap_or(AiProvider::Platform);
    if provider == AiProvider::Platform {
        return Ok(platform_ai.cloned());
    }
    let Some(enc) = row.ai_api_key_enc else {
        return Ok(None);
    };
    let Ok(key) = crypto::open(secret, tx.org_id(), "ai_key", &enc) else {
        return Ok(None);
    };
    let (default_base, default_model) = match provider {
        AiProvider::Anthropic | AiProvider::Platform => (DEFAULT_AI_BASE, DEFAULT_AI_MODEL),
        AiProvider::OpenAi | AiProvider::OpenAiCompatible => {
            (DEFAULT_OPENAI_BASE, DEFAULT_OPENAI_MODEL)
        }
    };
    let api_base = row.ai_base_url.unwrap_or_else(|| default_base.to_string());
    let model = row.ai_model.unwrap_or_else(|| default_model.to_string());
    Ok(Some(AiConfig {
        provider,
        api_base,
        key,
        model,
    }))
}

/// Choose how the bot answers.
pub async fn set_bot_mode(tx: &mut TenantTx, actor: Actor, edit: SettingsEdit) -> Result<()> {
    actor.require(Capability::ManageMessaging)?;
    if edit.bot_mode == BotMode::Ai {
        crate::billing::require_feature(tx, crate::billing::Feature::AiBot).await?;
    }
    sqlx::query("UPDATE organizations SET bot_mode = $2 WHERE id = $1")
        .bind(tx.org_id())
        .bind(edit.bot_mode)
        .execute(tx.conn())
        .await?;
    crate::audit::record(
        tx,
        crate::audit::NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "messaging.bot_mode_changed".into(),
            entity: "organization".into(),
            entity_id: Some(tx.org_id()),
            detail: serde_json::json!({ "bot_mode": edit.bot_mode }),
        },
    )
    .await?;
    Ok(())
}

/// How many conversations are waiting for a person, for the home page.
pub async fn waiting(tx: &mut TenantTx) -> Result<i64> {
    let n = sqlx::query_scalar("SELECT count(*) FROM conversations WHERE needs_staff")
        .fetch_one(tx.conn())
        .await?;
    Ok(n)
}

// ---------------------------------------------------------------- incoming

/// A text message as the webhook hands it over.
#[derive(Debug, Clone)]
pub struct Incoming {
    /// The sender, E.164 with the plus.
    pub from: String,
    /// WhatsApp's id for this message.
    pub wa_message_id: String,
    pub text: String,
    pub profile_name: Option<String>,
}

/// What `receive` did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Received {
    pub conversation_id: Uuid,
    /// False when this message had already been stored (a retry).
    pub new: bool,
    /// The conversation was created by this message.
    pub first_contact: bool,
}

/// The studio a WhatsApp number belongs to. One of the documented
/// cross-studio lookups: it runs before any studio is known, by
/// definition, and returns an id only.
pub async fn studio_for_number(pool: &PgPool, phone_number_id: &str) -> Result<Option<Uuid>> {
    let id = sqlx::query_scalar("SELECT id FROM organizations WHERE wa_phone_number_id = $1")
        .bind(phone_number_id)
        .fetch_optional(pool)
        .await?;
    Ok(id)
}

/// Resolve which studio owns an Instagram Business / Meta Page ID. Cross-studio
/// lookup running outside tenant scope (returns `org_id` only).
pub async fn studio_for_instagram(pool: &PgPool, recipient_id: &str) -> Result<Option<Uuid>> {
    let clean = recipient_id.trim();
    if clean.is_empty() {
        return Ok(None);
    }
    let id = sqlx::query_scalar(
        "SELECT id FROM organizations WHERE ig_account_id = $1 OR meta_page_id = $1 LIMIT 1",
    )
    .bind(clean)
    .fetch_optional(pool)
    .await?;
    Ok(id)
}

/// Store an incoming WhatsApp message. Safe to call twice with the same message.
pub async fn receive(tx: &mut TenantTx, incoming: &Incoming) -> Result<Received> {
    receive_incoming(tx, incoming, None).await
}

/// Store an incoming WhatsApp message and optional inbound Meta media metadata.
pub async fn receive_incoming(
    tx: &mut TenantTx,
    incoming: &Incoming,
    media: Option<&InboundMedia>,
) -> Result<Received> {
    let text: String = incoming.text.chars().take(4096).collect();
    let text = if text.trim().is_empty() {
        "(empty message)".to_string()
    } else {
        text
    };
    let name = incoming
        .profile_name
        .as_deref()
        .map(|n| n.chars().take(120).collect::<String>())
        .filter(|n| !n.trim().is_empty());
    let (conversation_id, first_contact): (Uuid, bool) = sqlx::query_as(
        "INSERT INTO conversations (org_id, channel, phone, profile_name)
         VALUES ($1, 'whatsapp', $2, $3)
         ON CONFLICT (org_id, phone) WHERE channel = 'whatsapp' AND phone IS NOT NULL
         DO UPDATE SET profile_name = coalesce(EXCLUDED.profile_name, conversations.profile_name)
         RETURNING id, (xmax = 0)",
    )
    .bind(tx.org_id())
    .bind(&incoming.from)
    .bind(&name)
    .fetch_one(tx.conn())
    .await?;
    let inserted = sqlx::query(
        "INSERT INTO messages
            (org_id, conversation_id, direction, author, body, status, wa_message_id,
             media_id, media_mime, media_filename, created_at)
         VALUES ($1, $2, 'in', 'contact', $3, 'received', $4, $5, $6, $7, clock_timestamp())
         ON CONFLICT (org_id, wa_message_id) WHERE wa_message_id IS NOT NULL DO NOTHING",
    )
    .bind(tx.org_id())
    .bind(conversation_id)
    .bind(&text)
    .bind(&incoming.wa_message_id)
    .bind(media.map(|m| m.wa_media_id.as_str()))
    .bind(media.and_then(|m| m.mime_type.as_deref()))
    .bind(media.and_then(|m| m.filename.as_deref()))
    .execute(tx.conn())
    .await?
    .rows_affected();
    if inserted == 1 {
        sqlx::query(
            "UPDATE conversations
                SET last_message_at = now(), last_inbound_at = now(), unread = unread + 1
              WHERE id = $1",
        )
        .bind(conversation_id)
        .execute(tx.conn())
        .await?;
    }
    Ok(Received {
        conversation_id,
        new: inserted == 1,
        first_contact,
    })
}

/// Store an incoming Instagram Direct Message idempotently by `sender_ig_id` and `message_id`.
pub async fn receive_instagram_incoming(
    tx: &mut TenantTx,
    incoming: &IncomingInstagram,
    media: Option<&InboundMedia>,
) -> Result<Received> {
    let ext_user = validate::required(&incoming.sender_ig_id, 128, "Instagram user ID")?;
    let mid = validate::required(&incoming.message_id, 200, "Message ID")?;
    let text: String = incoming.text.chars().take(4096).collect();
    let text = if text.trim().is_empty() {
        "(empty message)".to_string()
    } else {
        text
    };
    let name = incoming
        .profile_name
        .as_deref()
        .map(|n| n.chars().take(120).collect::<String>())
        .filter(|n| !n.trim().is_empty());
    let handle = incoming
        .external_handle
        .as_deref()
        .map(|h| {
            h.trim_start_matches('@')
                .chars()
                .take(128)
                .collect::<String>()
        })
        .filter(|h| !h.trim().is_empty());
    let (conversation_id, first_contact): (Uuid, bool) = sqlx::query_as(
        "INSERT INTO conversations
            (org_id, channel, external_user_id, external_handle, profile_name, lead_id)
         VALUES ($1, 'instagram', $2, $3, $4, $5)
         ON CONFLICT (org_id, external_user_id) WHERE channel = 'instagram' AND external_user_id IS NOT NULL
         DO UPDATE SET
            external_handle = coalesce(EXCLUDED.external_handle, conversations.external_handle),
            profile_name = coalesce(EXCLUDED.profile_name, conversations.profile_name),
            lead_id = coalesce(conversations.lead_id, EXCLUDED.lead_id)
         RETURNING id, (xmax = 0)",
    )
    .bind(tx.org_id())
    .bind(&ext_user)
    .bind(&handle)
    .bind(&name)
    .bind(incoming.lead_id)
    .fetch_one(tx.conn())
    .await?;

    let inserted = sqlx::query(
        "INSERT INTO messages
            (org_id, conversation_id, direction, author, body, status, wa_message_id,
             media_id, media_mime, media_filename, created_at)
         VALUES ($1, $2, 'in', 'contact', $3, 'received', $4, $5, $6, $7, clock_timestamp())
         ON CONFLICT (org_id, wa_message_id) WHERE wa_message_id IS NOT NULL DO NOTHING",
    )
    .bind(tx.org_id())
    .bind(conversation_id)
    .bind(&text)
    .bind(&mid)
    .bind(media.map(|m| m.wa_media_id.as_str()))
    .bind(media.and_then(|m| m.mime_type.as_deref()))
    .bind(media.and_then(|m| m.filename.as_deref()))
    .execute(tx.conn())
    .await?
    .rows_affected();
    if inserted == 1 {
        sqlx::query(
            "UPDATE conversations
                SET last_message_at = now(), last_inbound_at = now(), unread = unread + 1
              WHERE id = $1",
        )
        .bind(conversation_id)
        .execute(tx.conn())
        .await?;
    }
    Ok(Received {
        conversation_id,
        new: inserted == 1,
        first_contact,
    })
}

/// Whether the bot may answer in this conversation right now.
pub async fn bot_may_answer(tx: &mut TenantTx, conversation_id: Uuid) -> Result<bool> {
    if !crate::billing::is_active(tx).await? {
        return Ok(false);
    }
    let ok: bool = sqlx::query_scalar(
        "SELECT NOT needs_staff AND coalesce(bot_paused_until <= now(), true)
           FROM conversations WHERE id = $1
            FOR NO KEY UPDATE",
    )
    .bind(conversation_id)
    .fetch_one(tx.conn())
    .await?;
    Ok(ok)
}

/// Queue the bot's answer, and flag the conversation when a person is
/// needed.
pub async fn bot_says(
    tx: &mut TenantTx,
    conversation_id: Uuid,
    text: &str,
    needs_staff: bool,
) -> Result<()> {
    let text: String = text.chars().take(1500).collect();
    if !text.trim().is_empty() {
        insert_outgoing(tx, conversation_id, Author::Bot, None, &text).await?;
    }
    sqlx::query(
        "UPDATE conversations
            SET last_message_at = GREATEST(last_message_at, clock_timestamp()),
                needs_staff = needs_staff OR $2
          WHERE id = $1",
    )
    .bind(conversation_id)
    .bind(needs_staff)
    .execute(tx.conn())
    .await?;
    Ok(())
}

/// A delivery report from WhatsApp for a message we sent. Reports can
/// arrive out of order, so the status only ever moves forward.
pub async fn delivery_report(
    tx: &mut TenantTx,
    wa_message_id: &str,
    status: MessageStatus,
    error_code: Option<i32>,
) -> Result<bool> {
    let done = sqlx::query(
        "UPDATE messages
            SET status = $2, error_code = coalesce($3, error_code)
          WHERE wa_message_id = $1 AND direction = 'out'
            AND (($2 = 'failed' AND status <> 'read')
                 OR ($2 = 'delivered' AND status IN ('sent'))
                 OR ($2 = 'read' AND status IN ('sent', 'delivered'))
                 OR ($2 = 'sent' AND status = 'sending'))",
    )
    .bind(wa_message_id)
    .bind(status)
    .bind(error_code)
    .execute(tx.conn())
    .await?
    .rows_affected();
    Ok(done > 0)
}

// ---------------------------------------------------------------- outgoing

#[derive(Debug, sqlx::FromRow)]
struct Outgoing {
    id: Uuid,
    channel: Channel,
    phone: Option<String>,
    external_user_id: Option<String>,
    body: String,
    template: Option<String>,
    template_language: Option<String>,
    template_params: Option<serde_json::Value>,
    media_mime: Option<String>,
    media_filename: Option<String>,
    attempts: i16,
}

#[derive(sqlx::FromRow)]
struct ChannelCredentials {
    wa_phone_number_id: Option<String>,
    ig_account_id: Option<String>,
    meta_page_id: Option<String>,
}

/// What one sending pass did for one studio.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Sent {
    pub sent: u32,
    pub failed: u32,
    pub retrying: u32,
}

/// Send this studio's queued messages. Called by the worker.
///
/// Each message is claimed in a short transaction (`queued` → `sending`),
/// sent with no transaction open, then marked in another. A worker that
/// dies in between leaves the message `sending`; after two minutes it is
/// picked up again, so a message is sent at least once and very rarely
/// twice, never lost.
pub async fn send_queued(pool: &PgPool, org_id: Uuid, sender: &MessageSender) -> Result<Sent> {
    send_queued_with_key(pool, org_id, sender, None).await
}

/// Same as `send_queued`, additionally decrypting per-studio WABA access tokens
/// stored via Meta Embedded Signup when `encryption_key` is supplied.
pub async fn send_queued_with_key(
    pool: &PgPool,
    org_id: Uuid,
    sender: &MessageSender,
    encryption_key: Option<&[u8]>,
) -> Result<Sent> {
    let mut tx = TenantTx::begin(pool, org_id).await?;
    if !crate::billing::is_active(&mut tx).await? {
        return Ok(Sent::default());
    }
    let (from, ig_from, studio_token, ig_token) = {
        let row: ChannelCredentials = sqlx::query_as(
            "SELECT wa_phone_number_id, ig_account_id, meta_page_id
               FROM organizations WHERE id = $1",
        )
        .bind(org_id)
        .fetch_one(tx.conn())
        .await?;
        let wa_tok = match encryption_key {
            Some(key) => crate::orgs::decrypted_waba_token(&mut tx, key).await?,
            None => None,
        };
        let ig_tok = match encryption_key {
            Some(key) => crate::orgs::decrypted_ig_token(&mut tx, key).await?,
            None => None,
        };
        (
            row.wa_phone_number_id,
            row.ig_account_id.or(row.meta_page_id),
            wa_tok,
            ig_tok,
        )
    };
    let batch = sqlx::query_as::<_, Outgoing>(
        "UPDATE messages m
            SET status = 'sending', attempts = attempts + 1, sent_at = now()
           FROM conversations c
          WHERE c.org_id = m.org_id AND c.id = m.conversation_id
            AND m.id IN (
              SELECT id FROM messages
               WHERE status = 'queued'
                  OR (status = 'sending' AND sent_at < now() - interval '2 minutes')
               ORDER BY created_at
               LIMIT 20
               FOR UPDATE SKIP LOCKED)
         RETURNING m.id, c.channel, c.phone, c.external_user_id, m.body, m.template,
                   m.template_language, m.template_params, m.media_mime, m.media_filename, m.attempts",
    )
    .fetch_all(tx.conn())
    .await?;
    tx.commit().await?;

    let mut done = Sent::default();
    for message in batch {
        // Reserve 1 credit before dispatching so empty wallets never go negative.
        let mut rtx = TenantTx::begin(pool, org_id).await?;
        let reserved: Option<i32> = sqlx::query_scalar(
            "UPDATE message_wallets
                SET credits_balance = credits_balance - 1, updated_at = now()
              WHERE org_id = $1 AND credits_balance >= 1
             RETURNING credits_balance",
        )
        .bind(org_id)
        .fetch_optional(rtx.conn())
        .await?;
        if reserved.is_none() {
            sqlx::query("UPDATE messages SET status = 'failed', error_code = 402 WHERE id = $1")
                .bind(message.id)
                .execute(rtx.conn())
                .await?;
            rtx.commit().await?;
            done.failed += 1;
            continue;
        }
        rtx.commit().await?;

        let outcome = match (message.channel, sender) {
            (Channel::Whatsapp, MessageSender::Test) => {
                // Test mode: nothing leaves the server. The line says
                // that something would have gone out, not what or to
                // whom: test mode is also what a real deployment runs
                // until WhatsApp is set up, and its logs must not collect
                // parents' numbers and fee reminders. The inbox shows the
                // message itself.
                let tail: String = message
                    .phone
                    .as_deref()
                    .unwrap_or("")
                    .chars()
                    .rev()
                    .take(2)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                eprintln!(
                    "[ncrm test mode] a WhatsApp message to a number ending {tail} was not really sent ({} characters). See it in the inbox.",
                    message.body.chars().count()
                );
                Ok(format!("test-{}", message.id))
            }
            (Channel::Instagram, MessageSender::Test) => {
                eprintln!(
                    "[ncrm test mode] an Instagram DM was not really sent ({} characters). See it in the inbox.",
                    message.body.chars().count()
                );
                Ok(format!("ig-test-{}", message.id))
            }
            (Channel::Instagram, MessageSender::Cloud(base_client)) => {
                match (&ig_from, &message.external_user_id) {
                    (Some(sender_id), Some(recipient_id)) => {
                        let tok = ig_token.as_deref().unwrap_or_else(|| base_client.token());
                        crate::instagram::send_dm(
                            base_client.http(),
                            base_client.api_base(),
                            tok,
                            sender_id,
                            recipient_id,
                            &message.body,
                        )
                        .await
                    }
                    _ => Err(SendError::Refused {
                        status: 0,
                        code: None,
                    }),
                }
            }
            (Channel::Whatsapp, MessageSender::Cloud(base_client)) => {
                match (&from, &message.phone) {
                    (Some(from), Some(phone)) => {
                        let client = match studio_token.as_deref() {
                            Some(tok) => base_client.with_token(tok),
                            None => base_client.clone(),
                        };
                        if let Some(ref mime) = message.media_mime {
                            let mut mtx = TenantTx::begin(pool, org_id).await?;
                            let blob: Option<Vec<u8>> = sqlx::query_scalar(
                                "SELECT bytes FROM outbound_media_blobs WHERE message_id = $1",
                            )
                            .bind(message.id)
                            .fetch_optional(mtx.conn())
                            .await?;
                            mtx.commit().await?;
                            if let Some(bytes) = blob {
                                let fname =
                                    message.media_filename.as_deref().unwrap_or("attachment");
                                let kind = if mime.starts_with("image/") {
                                    "image"
                                } else if mime.starts_with("audio/") {
                                    "audio"
                                } else if mime.starts_with("video/") {
                                    "video"
                                } else {
                                    "document"
                                };
                                match client.upload_media(from, mime, fname, &bytes).await {
                                    Ok(uploaded_id) => {
                                        let mut utx = TenantTx::begin(pool, org_id).await?;
                                        sqlx::query(
                                            "UPDATE messages SET media_id = $2 WHERE id = $1",
                                        )
                                        .bind(message.id)
                                        .bind(&uploaded_id)
                                        .execute(utx.conn())
                                        .await?;
                                        utx.commit().await?;
                                        client
                                            .send_media(
                                                from,
                                                phone,
                                                kind,
                                                &uploaded_id,
                                                Some(&message.body),
                                                message.media_filename.as_deref(),
                                            )
                                            .await
                                    }
                                    Err(e) => Err(e),
                                }
                            } else {
                                client.send_text(from, phone, &message.body).await
                            }
                        } else {
                            match &message.template {
                                Some(template) => {
                                    let params: Vec<String> = message
                                        .template_params
                                        .as_ref()
                                        .and_then(|v| serde_json::from_value(v.clone()).ok())
                                        .unwrap_or_default();
                                    match message.template_language.as_deref() {
                                        Some(lang) => {
                                            client
                                                .send_template_lang(
                                                    from, phone, template, lang, &params,
                                                )
                                                .await
                                        }
                                        None => {
                                            client
                                                .send_template(from, phone, template, &params)
                                                .await
                                        }
                                    }
                                }
                                None => client.send_text(from, phone, &message.body).await,
                            }
                        }
                    }
                    _ => Err(SendError::Refused {
                        status: 0,
                        code: None,
                    }),
                }
            }
        };
        let mut tx = TenantTx::begin(pool, org_id).await?;
        match outcome {
            Ok(wa_id) => {
                sqlx::query(
                    "UPDATE messages SET status = 'sent', wa_message_id = nullif($2, ''), sent_at = now()
                      WHERE id = $1 AND status = 'sending'",
                )
                .bind(message.id)
                .bind(&wa_id)
                .execute(tx.conn())
                .await?;
                let category = if message.template.is_some() {
                    "utility"
                } else {
                    "service"
                };
                sqlx::query(
                    "INSERT INTO wallet_entries (org_id, kind, credits, category, message_id)
                     VALUES ($1, 'usage', -1, $2, $3)
                     ON CONFLICT (org_id, message_id) WHERE message_id IS NOT NULL DO NOTHING",
                )
                .bind(org_id)
                .bind(category)
                .bind(message.id)
                .execute(tx.conn())
                .await?;
                done.sent += 1;
            }
            // Meta said no: refund reserved credit; trying again won't change its mind.
            Err(SendError::Refused { code, .. }) => {
                sqlx::query(
                    "UPDATE message_wallets SET credits_balance = credits_balance + 1, updated_at = now() WHERE org_id = $1",
                )
                .bind(org_id)
                .execute(tx.conn())
                .await?;
                sqlx::query("UPDATE messages SET status = 'failed', error_code = $2 WHERE id = $1")
                    .bind(message.id)
                    .bind(code.map(|c| c as i32))
                    .execute(tx.conn())
                    .await?;
                done.failed += 1;
            }
            // Couldn't reach Meta: refund reserved credit and back in the queue.
            Err(SendError::Unreachable) => {
                sqlx::query(
                    "UPDATE message_wallets SET credits_balance = credits_balance + 1, updated_at = now() WHERE org_id = $1",
                )
                .bind(org_id)
                .execute(tx.conn())
                .await?;
                let give_up = message.attempts >= MAX_ATTEMPTS;
                sqlx::query("UPDATE messages SET status = $2 WHERE id = $1")
                    .bind(message.id)
                    .bind(if give_up {
                        MessageStatus::Failed
                    } else {
                        MessageStatus::Queued
                    })
                    .execute(tx.conn())
                    .await?;
                if give_up {
                    done.failed += 1;
                } else {
                    done.retrying += 1;
                }
            }
        }
        tx.commit().await?;
    }
    Ok(done)
}
