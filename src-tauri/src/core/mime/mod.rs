#[cfg(test)]
mod tests;

use std::collections::HashSet;

use mail_parser::decoders::charsets::Charset;
use mail_parser::{AddressList, MessageParser, MessagePart, MessageRef, PartKind, html_to_text};
use serde::{Deserialize, Serialize};

use crate::core::db::models::{NewAttachment, UpsertMessage};
use crate::core::error::{CoreError, CoreResult};

const SNIPPET_MAX_CHARS: usize = 200;

/// Owned representation of a parsed RFC 5322 mailbox (`name` + `email`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmailAddress {
    pub name: Option<String>,
    pub email: String,
}

impl EmailAddress {
    /// Formats the mailbox as `"Display Name <user@example.com>"` or `"user@example.com"`.
    pub fn format_display(&self) -> String {
        match self.name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(name) if !self.email.is_empty() => format!("{name} <{}>", self.email),
            Some(name) => name.to_owned(),
            None => self.email.clone(),
        }
    }
}

/// Owned representation of a parsed MIME attachment or inline media part.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedAttachment {
    pub filename: String,
    pub content_type: String,
    pub size_bytes: usize,
    pub content_id: Option<String>,
    pub is_inline: bool,
    pub data: Vec<u8>,
}

/// Summary of an embedded `message/rfc822` (or `message/global`) nested email.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NestedEmail {
    pub subject: String,
    pub from: Option<EmailAddress>,
    pub date_ts: Option<i64>,
    pub text_plain: Option<String>,
}

/// Fully owned parsed email without borrowed lifetimes, safe to pass across threads and Tokio tasks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedEmail {
    pub subject: String,
    pub from: Option<EmailAddress>,
    pub from_display: String,
    pub to: Vec<EmailAddress>,
    pub cc: Vec<EmailAddress>,
    pub date_ts: Option<i64>,
    pub message_id_header: Option<String>,
    pub in_reply_to: Option<String>,
    pub references_header: Option<String>,
    pub thread_id: Option<String>,
    pub text_plain: Option<String>,
    pub text_html: Option<String>,
    pub snippet: String,
    pub attachments: Vec<ParsedAttachment>,
    pub nested_messages: Vec<NestedEmail>,
    pub raw_size: usize,
}

impl ParsedEmail {
    /// Serializes `to` addresses to JSON for `messages.to_addrs_json`.
    pub fn to_addrs_json(&self) -> CoreResult<String> {
        Ok(serde_json::to_string(&self.to)?)
    }

    /// Serializes `cc` addresses to JSON for `messages.cc_addrs_json`.
    pub fn cc_addrs_json(&self) -> CoreResult<String> {
        Ok(serde_json::to_string(&self.cc)?)
    }

    /// Converts parsed metadata into an `UpsertMessage` ready for SQLite persistence.
    #[allow(clippy::too_many_arguments)]
    pub fn to_upsert_message(
        &self,
        account_id: impl Into<String>,
        folder_id: impl Into<String>,
        remote_uid: Option<i64>,
        is_read: bool,
        is_flagged: bool,
        is_pinned: bool,
        fallback_date_ts: i64,
    ) -> CoreResult<UpsertMessage> {
        let has_attachments = self.attachments.iter().any(|att| !att.is_inline);
        let raw_size = i64::try_from(self.raw_size).unwrap_or(i64::MAX);
        Ok(UpsertMessage {
            id: None,
            account_id: account_id.into(),
            folder_id: folder_id.into(),
            remote_uid,
            message_id_header: self.message_id_header.clone(),
            in_reply_to: self.in_reply_to.clone(),
            references_header: self.references_header.clone(),
            thread_id: self.thread_id.clone(),
            subject: self.subject.clone(),
            from_addr: self.from_display.clone(),
            to_addrs_json: self.to_addrs_json()?,
            cc_addrs_json: self.cc_addrs_json()?,
            date_ts: self.date_ts.unwrap_or(fallback_date_ts),
            snippet: self.snippet.clone(),
            is_read,
            is_flagged,
            is_pinned,
            snoozed_until_ts: None,
            has_attachments,
            raw_size,
            // Crypto fields (set during sync if crypto engine is available)
            crypto_scheme: 0,
            is_signed: false,
            is_encrypted: false,
            signature_state: 0,
            signature_summary: String::new(),
        })
    }

    /// Converts parsed attachments into database metadata structs (`NewAttachment`).
    pub fn to_new_attachments(&self) -> Vec<NewAttachment> {
        self.attachments
            .iter()
            .map(|att| NewAttachment {
                id: None,
                filename: att.filename.clone(),
                content_type: att.content_type.clone(),
                size_bytes: i64::try_from(att.size_bytes).unwrap_or(i64::MAX),
                content_id: att.content_id.clone(),
                local_path: None,
                is_downloaded: false,
            })
            .collect()
    }
}

/// Parses raw RFC 5322 / `.eml` bytes into an owned [`ParsedEmail`].
pub fn parse_eml(raw: &[u8]) -> CoreResult<ParsedEmail> {
    parse_eml_with_charset(raw, None)
}

pub fn parse_eml_with_charset(raw: &[u8], override_label: Option<&str>) -> CoreResult<ParsedEmail> {
    let charset = match override_label {
        None | Some("auto") => None,
        Some("windows-1251") => Some(Charset::Windows1251),
        Some("koi8-r") => Some(Charset::Koi8R),
        Some("iso-8859-5") => Some(Charset::Iso8859_5),
        Some("utf-8") => Some(Charset::Utf8),
        _ => return Err(CoreError::InvalidInput("Неизвестная кодировка".into())),
    };
    if raw.is_empty() {
        return Err(CoreError::MimeParse("empty email payload".into()));
    }

    let parsed = MessageParser::new()
        .parse(raw)
        .ok_or_else(|| CoreError::MimeParse("failed to parse RFC 5322 message".into()))?;

    let root = parsed.root();

    let subject = root.subject().unwrap_or_default().trim().to_owned();
    let from_list = extract_addresses(root.from());
    let from = from_list.into_iter().next();
    let from_display = from
        .as_ref()
        .map(EmailAddress::format_display)
        .unwrap_or_default();
    let to = extract_addresses(root.to());
    let cc = extract_addresses(root.cc());
    let date_ts = root.date().map(|dt| dt.to_timestamp());

    let message_id_header = root.message_id().map(format_angle_id);
    let in_reply_to = root
        .in_reply_to()
        .and_then(|list| list.first())
        .map(format_angle_id);

    let references_ids: Vec<String> = root
        .references()
        .map(|list| list.iter().map(format_angle_id).collect())
        .unwrap_or_default();
    let references_header = if references_ids.is_empty() {
        None
    } else {
        Some(references_ids.join(" "))
    };

    // Deterministic thread root: first entry in References, else In-Reply-To, else Message-ID.
    let thread_id = references_ids
        .first()
        .cloned()
        .or_else(|| in_reply_to.clone())
        .or_else(|| message_id_header.clone());

    let text_html = extract_html_body(root, charset);
    let explicit_plain = extract_plain_body(root, charset);
    let text_plain = explicit_plain.or_else(|| {
        text_html
            .as_deref()
            .map(html_to_text)
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
    });

    let snippet = build_snippet(text_plain.as_deref(), text_html.as_deref());

    let (attachments, nested_messages) = extract_attachments_and_nested(root);

    Ok(ParsedEmail {
        subject,
        from,
        from_display,
        to,
        cc,
        date_ts,
        message_id_header,
        in_reply_to,
        references_header,
        thread_id,
        text_plain,
        text_html,
        snippet,
        attachments,
        nested_messages,
        raw_size: raw.len(),
    })
}

/// Runs [`parse_eml`] on Tokio's blocking thread pool so large MIME payloads never block async workers.
pub async fn parse_eml_async(raw: Vec<u8>) -> CoreResult<ParsedEmail> {
    tokio::task::spawn_blocking(move || parse_eml(&raw)).await?
}

fn format_angle_id(raw_id: &str) -> String {
    let trimmed = raw_id.trim();
    if trimmed.starts_with('<') && trimmed.ends_with('>') {
        trimmed.to_owned()
    } else {
        format!("<{trimmed}>")
    }
}

fn extract_addresses(list: Option<AddressList<'_>>) -> Vec<EmailAddress> {
    let Some(list) = list else {
        return Vec::new();
    };
    list.mailboxes()
        .filter_map(|mailbox| {
            let email = mailbox.address().map(str::trim).unwrap_or_default();
            let name = mailbox
                .name()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            if email.is_empty() && name.is_none() {
                None
            } else {
                Some(EmailAddress {
                    name,
                    email: email.to_owned(),
                })
            }
        })
        .collect()
}

fn body_text(part: &MessagePart<'_>, forced: Option<Charset>) -> Option<String> {
    if let Some(charset) = forced {
        return Some(charset.decode(&part.decoded()).into_owned());
    }
    let text = part.text()?;
    let label = part.content_type().and_then(|ct| ct.attribute("charset"))
        .unwrap_or_default().to_ascii_lowercase();
    let western = matches!(label.as_str(), "iso-8859-1" | "windows-1252" | "latin1" | "us-ascii");
    let damaged = text.contains('\u{fffd}');
    if !damaged && !western && !matches!(label.as_str(), "windows-1251" | "cp1251") {
        return Some(text.into_owned());
    }
    // Work on transfer-decoded bytes, never on a string after lossy UTF-8 conversion.
    let bytes = part.decoded();
    if let Ok(utf8) = std::str::from_utf8(&bytes) {
        if utf8.chars().any(|c| matches!(c, 'А'..='я' | 'ё' | 'Ё')) {
            return Some(utf8.to_owned());
        }
        return Some(text.into_owned());
    }
    if matches!(part.kind(), PartKind::Html) {
        static META: std::sync::LazyLock<Option<regex::Regex>> = std::sync::LazyLock::new(|| {
            regex::Regex::new(r#"(?i)<meta\b[^>]*?charset\s*=\s*["']?([a-z0-9._-]+)"#)
                .ok()
        });
        let head = String::from_utf8_lossy(&bytes[..bytes.len().min(8192)]);
        if let Some(declared) = META.as_ref().and_then(|re| re.captures(&head))
            .and_then(|cap| Charset::from_label(cap[1].as_bytes())) {
            let (decoded, malformed) = declared.decode_checked(&bytes);
            if !malformed && !decoded.contains('\u{fffd}') {
                return Some(decoded.into_owned());
            }
        }
    }
    if !damaged && !western {
        return Some(text.into_owned());
    }
    let fallback = Charset::Windows1251.decode(&bytes);
    let mut run = 0;
    let mut longest = 0;
    for c in fallback.chars() {
        run = if matches!(c, 'А'..='я' | 'ё' | 'Ё') { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    if longest >= 3 && !fallback.contains('\u{fffd}') {
        return Some(fallback.into_owned());
    }
    Some(text.into_owned())
}

fn extract_plain_body(root: MessageRef<'_>, charset: Option<Charset>) -> Option<String> {
    let mut chunks = Vec::new();
    for part in root.text_body() {
        if matches!(part.kind(), PartKind::Text) {
            if let Some(text) = body_text(&part, charset) {
                let normalized = text.replace("\r\n", "\n");
                if !normalized.trim().is_empty() {
                    chunks.push(normalized);
                }
            }
        }
    }
    if chunks.is_empty() {
        None
    } else {
        Some(chunks.join("\n"))
    }
}

fn extract_html_body(root: MessageRef<'_>, charset: Option<Charset>) -> Option<String> {
    let mut chunks = Vec::new();
    for part in root.html_body() {
        if matches!(part.kind(), PartKind::Html) {
            if let Some(html) = body_text(&part, charset) {
                if !html.trim().is_empty() {
                    chunks.push(html);
                }
            }
        }
    }
    if chunks.is_empty() {
        None
    } else {
        Some(chunks.join("\n"))
    }
}

fn extract_attachments_and_nested(
    root: MessageRef<'_>,
) -> (Vec<ParsedAttachment>, Vec<NestedEmail>) {
    let mut attachments = Vec::new();
    let mut nested_messages = Vec::new();
    let mut seen_part_ids = HashSet::new();
    let mut unnamed_counter = 0usize;

    let mut push_part = |part: MessagePart<'_>| {
        if !seen_part_ids.insert(part.id()) {
            return;
        }

        if let PartKind::Message(nested) = part.kind() {
            let nested_from = extract_addresses(nested.from()).into_iter().next();
            let nested_plain = extract_plain_body(nested, None).or_else(|| {
                extract_html_body(nested, None)
                    .as_deref()
                    .map(html_to_text)
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty())
            });
            nested_messages.push(NestedEmail {
                subject: nested.subject().unwrap_or_default().trim().to_owned(),
                from: nested_from,
                date_ts: nested.date().map(|d| d.to_timestamp()),
                text_plain: nested_plain,
            });

            // Also expose the embedded .eml as a downloadable attachment.
            let raw_bytes = nested.raw().to_vec();
            let filename = part
                .attachment_name()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    unnamed_counter += 1;
                    format!("attached-message-{unnamed_counter}.eml")
                });
            attachments.push(ParsedAttachment {
                filename,
                content_type: format_content_type(part, "message/rfc822"),
                size_bytes: raw_bytes.len(),
                content_id: part.content_id().map(str::to_owned),
                is_inline: part.is_inline(),
                data: raw_bytes,
            });
            return;
        }

        let data = part.decoded().into_owned();
        let content_type = format_content_type(part, "application/octet-stream");
        let filename = part
            .attachment_name()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| {
                unnamed_counter += 1;
                let ext = default_extension_for_mime(&content_type);
                if let Some(cid) = part.content_id().filter(|s| !s.is_empty()) {
                    let sanitized: String = cid
                        .chars()
                        .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' { c } else { '_' })
                        .collect();
                    if sanitized.contains('.') {
                        sanitized
                    } else {
                        format!("{sanitized}.{ext}")
                    }
                } else {
                    format!("attachment-{unnamed_counter}.{ext}")
                }
            });

        attachments.push(ParsedAttachment {
            filename,
            content_type,
            size_bytes: data.len(),
            content_id: part.content_id().map(str::to_owned),
            is_inline: part.is_inline(),
            data,
        });
    };

    // 1. Standard RFC 8621 attachments list from mail-parser.
    for part in root.attachments() {
        push_part(part);
    }

    // 2. Any inline binary/media parts (e.g. cid: images inside multipart/related) not in attachments().
    for part in root.parts() {
        let is_media_or_nested = matches!(
            part.kind(),
            PartKind::Binary | PartKind::InlineBinary | PartKind::Message(_)
        );
        if is_media_or_nested
            && (part.is_attachment()
                || part.is_inline()
                || part.content_id().is_some()
                || matches!(part.kind(), PartKind::Message(_)))
        {
            push_part(part);
        }
    }

    (attachments, nested_messages)
}

fn format_content_type(part: MessagePart<'_>, fallback: &str) -> String {
    match part.content_type() {
        Some(ct) => match ct.subtype() {
            Some(sub) => format!("{}/{}", ct.ctype(), sub),
            None => ct.ctype().to_owned(),
        },
        None => fallback.to_owned(),
    }
}

fn default_extension_for_mime(mime: &str) -> &'static str {
    match mime.to_ascii_lowercase().as_str() {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "application/pdf" => "pdf",
        "text/plain" => "txt",
        "text/html" => "html",
        "message/rfc822" => "eml",
        _ => "bin",
    }
}

fn build_snippet(text_plain: Option<&str>, text_html: Option<&str>) -> String {
    let source = match text_plain {
        Some(plain) if !plain.trim().is_empty() => plain.to_owned(),
        _ => match text_html {
            Some(html) => html_to_text(html),
            None => String::new(),
        },
    };

    let mut normalized = String::new();
    let mut prev_space = true;
    let mut char_count = 0usize;

    for ch in source.chars() {
        if ch.is_whitespace() {
            if !prev_space {
                normalized.push(' ');
                char_count += 1;
                prev_space = true;
            }
        } else {
            normalized.push(ch);
            char_count += 1;
            prev_space = false;
        }
        if char_count >= SNIPPET_MAX_CHARS {
            break;
        }
    }

    normalized.trim().to_owned()
}
