//! Instagram Messaging (Meta Graph API): incoming DM webhook parsing and
//! outbound Direct Message replies within the 24-hour customer service window.
//!
//! Security & privacy rules:
//! - Webhook payloads are parsed strictly after HMAC signature verification.
//! - Echo messages (`is_echo: true`) are ignored to avoid reply loops.
//! - User tokens and message contents are never logged.

use serde_json::json;

use crate::whatsapp::SendError;

pub const DEFAULT_API_BASE: &str = "https://graph.facebook.com/v21.0";

/// Parsed inbound Instagram Direct Message from a Meta webhook delivery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebhookDm {
    pub recipient_id: String,
    pub sender_ig_id: String,
    pub message_id: String,
    pub text: String,
    pub attachment_url: Option<String>,
    pub attachment_type: Option<String>,
}

/// Extract inbound DM events from a Meta Instagram webhook payload.
pub fn parse_webhook(payload: &serde_json::Value) -> Vec<WebhookDm> {
    let mut out = Vec::new();
    let Some(entries) = payload.get("entry").and_then(|v| v.as_array()) else {
        return out;
    };
    for entry in entries {
        let Some(events) = entry.get("messaging").and_then(|v| v.as_array()) else {
            continue;
        };
        for ev in events {
            let Some(msg) = ev.get("message") else {
                continue;
            };
            if msg.get("is_echo").and_then(|v| v.as_bool()) == Some(true) {
                continue;
            }
            let Some(sender) = ev
                .pointer("/sender/id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let Some(recipient) = ev
                .pointer("/recipient/id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let Some(mid) = msg
                .get("mid")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let text_raw = msg.get("text").and_then(|v| v.as_str()).unwrap_or("");
            let att = msg
                .get("attachments")
                .and_then(|v| v.as_array())
                .and_then(|arr| arr.first());
            let att_type = att
                .and_then(|a| a.get("type"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let att_url = att
                .and_then(|a| a.pointer("/payload/url"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());

            let text = if !text_raw.trim().is_empty() {
                text_raw.to_string()
            } else if let Some(ref kind) = att_type {
                format!("[Instagram {kind} attachment]")
            } else {
                continue;
            };

            out.push(WebhookDm {
                recipient_id: recipient.to_string(),
                sender_ig_id: sender.to_string(),
                message_id: mid.to_string(),
                text,
                attachment_url: att_url,
                attachment_type: att_type,
            });
        }
    }
    out
}

/// Send an outbound text DM via Meta Graph Messaging API (`POST /{sender_id}/messages`).
pub async fn send_dm(
    http: &reqwest::Client,
    api_base: &str,
    token: &str,
    sender_page_or_ig_id: &str,
    recipient_ig_id: &str,
    text: &str,
) -> Result<String, SendError> {
    let url = format!(
        "{}/{}/messages",
        api_base.trim_end_matches('/'),
        sender_page_or_ig_id
    );
    let body = json!({
        "recipient": { "id": recipient_ig_id },
        "message": { "text": text },
        "messaging_type": "RESPONSE",
    });
    let response = http
        .post(url)
        .bearer_auth(token)
        .json(&body)
        .send()
        .await
        .map_err(|_| SendError::Unreachable)?;
    let status = response.status();
    let reply = response.json::<serde_json::Value>().await.ok();
    if status.is_success() {
        return Ok(reply
            .as_ref()
            .and_then(|v| v.get("message_id")?.as_str())
            .unwrap_or_default()
            .to_string());
    }
    let code = reply.and_then(|v| v.get("error")?.get("code")?.as_i64());
    Err(SendError::Refused {
        status: status.as_u16(),
        code,
    })
}

/// Best-effort profile lookup (`name`, `username`) for an Instagram scoped user ID.
pub async fn fetch_profile(
    http: &reqwest::Client,
    api_base: &str,
    token: &str,
    sender_ig_id: &str,
) -> (Option<String>, Option<String>) {
    if sender_ig_id.is_empty()
        || !sender_ig_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    {
        return (None, None);
    }
    let url = format!(
        "{}/{}?fields=name,username",
        api_base.trim_end_matches('/'),
        sender_ig_id
    );
    let Ok(resp) = http.get(url).bearer_auth(token).send().await else {
        return (None, None);
    };
    if !resp.status().is_success() {
        return (None, None);
    }
    let Ok(val) = resp.json::<serde_json::Value>().await else {
        return (None, None);
    };
    let name = val
        .get("name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(120).collect());
    let username = val
        .get("username")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .map(|s| s.trim_start_matches('@'))
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(120).collect());
    (name, username)
}
