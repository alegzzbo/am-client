use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use lettre::Message;
use lettre::message::{Mailbox, MultiPart, SinglePart};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

use crate::core::db::models::{Attachment, MessageDetail, MessageHeader};
use crate::core::db::now_unix_secs;
use crate::core::error::{CoreError, CoreResult};

/// Exported RFC 5322 `.eml` payload returned to the UI or written to disk (SPEC.md §11).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportedEml {
    pub filename: String,
    pub content_type: String,
    pub data: Vec<u8>,
    pub size_bytes: usize,
}

/// Result of a hot SQLite database backup via `VACUUM INTO` (SPEC.md §11 & §12).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupReport {
    pub path: String,
    pub size_bytes: u64,
    pub created_at: i64,
}

/// Builds a sanitized `.eml` filename derived from the message subject or ID.
pub fn suggested_eml_filename(header: &MessageHeader) -> String {
    let cleaned: String = header
        .subject
        .trim()
        .chars()
        .map(|ch| match ch {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\r' | '\n' | '\t' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = collapsed.trim_matches(|c: char| c == '.' || c == '_' || c == ' ');

    let stem = if trimmed.is_empty() {
        let short_id: String = header.id.chars().take(12).collect();
        format!("message-{short_id}")
    } else {
        trimmed.chars().take(80).collect()
    };

    format!("{stem}.eml")
}

fn stored_recipients(json: &str) -> Vec<Mailbox> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum StoredAddress {
        Raw(String),
        Structured(crate::core::mime::EmailAddress),
    }
    serde_json::from_str::<Vec<StoredAddress>>(json)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|addr| match addr {
            StoredAddress::Raw(raw) => try_parse_mailbox(&raw),
            StoredAddress::Structured(addr) => Some(Mailbox::new(addr.name, addr.email.parse().ok()?)),
        })
        .collect()
}

/// Reconstruct an RFC 5322 message from the local message and all its MIME parts.
pub fn export_message_to_eml(
    detail: &MessageDetail,
    attachments_data: &[(Attachment, Vec<u8>)],
) -> CoreResult<ExportedEml> {
    let header = &detail.header;
    let from_mb = parse_mailbox_or_fallback(&header.from_addr, "unknown@local.invalid")?;

    let mut builder = Message::builder()
        .from(from_mb)
        .subject(&header.subject);

    if header.date_ts > 0 {
        let dt = SystemTime::UNIX_EPOCH + Duration::from_secs(header.date_ts as u64);
        builder = builder.date(dt);
    }

    if let Some(msg_id) = normalize_angle_id(header.message_id_header.as_deref()) {
        builder = builder.message_id(Some(msg_id));
    }
    if let Some(in_reply_to) = normalize_angle_id(header.in_reply_to.as_deref()) {
        builder = builder.in_reply_to(in_reply_to);
    }
    if let Some(refs) = header
        .references_header
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        builder = builder.references(refs.to_owned());
    }

    let mut added_recipient = false;
    for mb in stored_recipients(&header.to_addrs_json) {
        builder = builder.to(mb);
        added_recipient = true;
    }
    for mb in stored_recipients(&header.cc_addrs_json) {
        builder = builder.cc(mb);
        added_recipient = true;
    }
    if !added_recipient {
        let fallback_to = parse_mailbox_or_fallback("undisclosed@local.invalid", "undisclosed@local.invalid")?;
        builder = builder.to(fallback_to);
    }

    let plain = detail
        .body
        .as_ref()
        .and_then(|b| b.text_plain.as_deref())
        .unwrap_or("");
    let html = detail
        .body
        .as_ref()
        .and_then(|b| b.text_html_sanitized.as_deref())
        .filter(|s| !s.trim().is_empty());

    let message = if attachments_data.is_empty() {
        match html {
            Some(html_body) => builder.multipart(MultiPart::alternative_plain_html(
                plain.to_owned(),
                html_body.to_owned(),
            )),
            None => builder.singlepart(SinglePart::plain(plain.to_owned())),
        }
    } else {
        let mut mixed = match html {
            Some(html_body) => MultiPart::mixed().multipart(MultiPart::alternative_plain_html(
                plain.to_owned(),
                html_body.to_owned(),
            )),
            None => MultiPart::mixed().singlepart(SinglePart::plain(plain.to_owned())),
        };

        for (meta, bytes) in attachments_data {
            let part = crate::core::smtp::file_part(
                &meta.filename, &meta.content_type, meta.content_id.as_deref(), bytes,
            )?;
            mixed = mixed.singlepart(part);
        }

        builder.multipart(mixed)
    }
    .map_err(|err| CoreError::InvalidInput(format!("failed to compose .eml message: {err}")))?;

    let data = message.formatted();
    let size_bytes = data.len();
    Ok(ExportedEml {
        filename: suggested_eml_filename(header),
        content_type: "message/rfc822".to_owned(),
        data,
        size_bytes,
    })
}

/// Builds RFC 5322 bytes suitable for `IMAP APPEND (\Draft \Seen)` without leaving a synthetic
/// placeholder `To: undisclosed@local.invalid` header when a draft has no recipients yet.
pub fn build_draft_eml_bytes(detail: &MessageDetail) -> CoreResult<Vec<u8>> {
    let has_valid_recipient = !stored_recipients(&detail.header.to_addrs_json).is_empty()
        || !stored_recipients(&detail.header.cc_addrs_json).is_empty();
    let raw = export_message_to_eml(detail, &[])?.data;
    if has_valid_recipient {
        return Ok(raw);
    }
    let split_pos = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|p| p + 2);
    let Some(header_end) = split_pos else {
        return Ok(raw);
    };
    let placeholder = b"To: undisclosed@local.invalid\r\n";
    let headers = &raw[..header_end];
    if let Some(pos) = headers
        .windows(placeholder.len())
        .position(|w| w.eq_ignore_ascii_case(placeholder))
    {
        // Match only at start of header block or right after CRLF.
        if pos == 0 || (pos >= 2 && &headers[pos - 2..pos] == b"\r\n") {
            let mut stripped = Vec::with_capacity(raw.len() - placeholder.len());
            stripped.extend_from_slice(&raw[..pos]);
            stripped.extend_from_slice(&raw[pos + placeholder.len()..]);
            return Ok(stripped);
        }
    }
    Ok(raw)
}

/// Performs a consistent online (hot) SQLite backup using SQLite's native `VACUUM INTO ?1`.
pub fn backup_database_to_path(conn: &Connection, dest_path: &Path) -> CoreResult<BackupReport> {
    if dest_path.as_os_str().is_empty() {
        return Err(CoreError::InvalidInput(
            "backup destination path cannot be empty".into(),
        ));
    }
    if dest_path.exists() {
        if dest_path.is_dir() {
            return Err(CoreError::InvalidInput(format!(
                "backup destination {} is a directory",
                dest_path.display()
            )));
        }
        fs::remove_file(dest_path)?;
    }

    if let Some(parent) = dest_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let dest_str = dest_path
        .to_str()
        .ok_or_else(|| CoreError::InvalidInput("backup path must be valid UTF-8".into()))?;

    conn.execute("VACUUM INTO ?1", params![dest_str])?;

    let meta = fs::metadata(dest_path)?;
    Ok(BackupReport {
        path: dest_str.to_owned(),
        size_bytes: meta.len(),
        created_at: now_unix_secs(),
    })
}

/// Retains the newest `keep_latest` `am-client-backup-*.db` files in `backups_dir` and removes older ones.
pub fn prune_old_backups(backups_dir: &Path, keep_latest: usize) -> CoreResult<usize> {
    if !backups_dir.exists() {
        return Ok(0);
    }
    let mut files: Vec<(String, std::path::PathBuf)> = Vec::new();
    for entry in fs::read_dir(backups_dir)? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with("am-client-backup-") && name.ends_with(".db") {
            files.push((name.to_owned(), path));
        }
    }
    // Lexicographical descending order on unix-ts suffix puts newest backups first.
    files.sort_by(|a, b| b.0.cmp(&a.0));

    let mut removed = 0usize;
    for (_, path) in files.into_iter().skip(keep_latest) {
        if fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    Ok(removed)
}

fn try_parse_mailbox(raw: &str) -> Option<Mailbox> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(mb) = trimmed.parse::<Mailbox>() {
        return Some(mb);
    }
    if let (Some(start), Some(end)) = (trimmed.find('<'), trimmed.rfind('>')) {
        if end > start + 1 {
            let addr_part = trimmed[start + 1..end].trim();
            if let Ok(addr) = addr_part.parse() {
                let name = trimmed[..start].trim().trim_matches('"');
                let display = if name.is_empty() {
                    None
                } else {
                    Some(name.to_owned())
                };
                return Some(Mailbox::new(display, addr));
            }
        }
    }
    None
}

fn parse_mailbox_or_fallback(raw: &str, fallback_addr: &str) -> CoreResult<Mailbox> {
    if let Some(mb) = try_parse_mailbox(raw) {
        return Ok(mb);
    }
    let addr = fallback_addr
        .parse()
        .map_err(|err| CoreError::InvalidInput(format!("invalid fallback address: {err}")))?;
    let name = raw.trim();
    let display = if name.is_empty() {
        None
    } else {
        Some(name.to_owned())
    };
    Ok(Mailbox::new(display, addr))
}

fn normalize_angle_id(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with('<') && trimmed.ends_with('>') {
        Some(trimmed.to_owned())
    } else {
        Some(format!("<{}>", trimmed.trim_matches(|c| c == '<' || c == '>')))
    }
}
