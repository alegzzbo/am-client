use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, params_from_iter};
use serde::{Deserialize, Serialize};

use crate::core::db::models::MessageHeader;
use crate::core::error::{CoreError, CoreResult};

/// Enriched attachment row returned by the All Attachments View & Sender History (SPEC.md §12).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AllAttachmentItem {
    pub id: String,
    pub message_id: String,
    pub account_id: String,
    pub folder_id: String,
    pub folder_name: String,
    pub filename: String,
    pub content_type: String,
    pub size_bytes: i64,
    pub is_downloaded: bool,
    pub message_subject: String,
    pub from_addr: String,
    pub date_ts: i64,
}

/// Filter criteria for the global All Attachments View.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AllAttachmentsFilter {
    #[serde(default)]
    pub account_id: Option<String>,
    /// Exact extension (e.g. `"pdf"`) or category (`"images"`, `"documents"`, `"archives"`).
    #[serde(default)]
    pub extension: Option<String>,
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub min_size_bytes: Option<i64>,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub offset: Option<usize>,
}

/// Correspondence history and exchanged files for a given email address (SPEC.md §12).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SenderHistoryReport {
    pub sender_email: String,
    pub total_messages: usize,
    pub messages: Vec<MessageHeader>,
    pub attachments: Vec<AllAttachmentItem>,
}

const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "ico", "heic"];
const DOCUMENT_EXTS: &[&str] = &[
    "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "rtf", "txt", "csv", "md",
];
const ARCHIVE_EXTS: &[&str] = &["zip", "rar", "7z", "tar", "gz", "tgz", "bz2", "xz"];

fn map_all_attachment_item(row: &rusqlite::Row<'_>) -> rusqlite::Result<AllAttachmentItem> {
    Ok(AllAttachmentItem {
        id: row.get(0)?,
        message_id: row.get(1)?,
        account_id: row.get(2)?,
        folder_id: row.get(3)?,
        folder_name: row.get(4)?,
        filename: row.get(5)?,
        content_type: row.get(6)?,
        size_bytes: row.get(7)?,
        is_downloaded: row.get::<_, i64>(8)? != 0,
        message_subject: row.get(9)?,
        from_addr: row.get(10)?,
        date_ts: row.get(11)?,
    })
}

fn map_message_header_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<MessageHeader> {
    Ok(MessageHeader {
        id: row.get(0)?,
        account_id: row.get(1)?,
        folder_id: row.get(2)?,
        remote_uid: row.get(3)?,
        message_id_header: row.get(4)?,
        in_reply_to: row.get(5)?,
        references_header: row.get(6)?,
        thread_id: row.get(7)?,
        subject: row.get(8)?,
        from_addr: row.get(9)?,
        to_addrs_json: row.get(10)?,
        cc_addrs_json: row.get(11)?,
        date_ts: row.get(12)?,
        snippet: row.get(13)?,
        is_read: row.get::<_, i64>(14)? != 0,
        is_flagged: row.get::<_, i64>(15)? != 0,
        is_pinned: row.get::<_, i64>(16)? != 0,
        snoozed_until_ts: row.get(17)?,
        has_attachments: row.get::<_, i64>(18)? != 0,
        raw_size: row.get(19)?,
        crypto_scheme: row.get(20)?,
        is_signed: row.get::<_, i64>(21)? != 0,
        is_encrypted: row.get::<_, i64>(22)? != 0,
        signature_state: row.get(23)?,
        signature_summary: row.get(24)?,
    })
}

fn file_extension_lower(filename: &str) -> Option<String> {
    let (_, ext) = filename.rsplit_once('.')?;
    let trimmed = ext.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_lowercase())
    }
}

fn matches_extension_filter(item: &AllAttachmentItem, filter_ext: &str) -> bool {
    let normalized = filter_ext.trim().trim_start_matches('.').to_lowercase();
    if normalized.is_empty() || normalized == "all" {
        return true;
    }
    let ext = file_extension_lower(&item.filename);
    let ct = item.content_type.to_lowercase();
    match normalized.as_str() {
        "images" | "image" => {
            ct.starts_with("image/")
                || ext.as_deref().is_some_and(|e| IMAGE_EXTS.contains(&e))
        }
        "documents" | "docs" => {
            ct == "application/pdf"
                || ct.contains("word")
                || ct.contains("excel")
                || ct.contains("spreadsheet")
                || ct.contains("presentation")
                || ext.as_deref().is_some_and(|e| DOCUMENT_EXTS.contains(&e))
        }
        "archives" | "archive" => {
            ct.contains("zip")
                || ct.contains("compressed")
                || ct.contains("tar")
                || ext.as_deref().is_some_and(|e| ARCHIVE_EXTS.contains(&e))
        }
        specific => ext.as_deref() == Some(specific),
    }
}

/// Lists attachments across folders/accounts with optional extension/category, size, and Unicode search filtering.
pub fn list_all_attachments(
    conn: &Connection,
    filter: &AllAttachmentsFilter,
) -> CoreResult<Vec<AllAttachmentItem>> {
    let mut clauses: Vec<String> = Vec::new();
    let mut params: Vec<SqlValue> = Vec::new();

    if let Some(ref acc_id) = filter.account_id {
        let trimmed = acc_id.trim();
        if !trimmed.is_empty() {
            params.push(SqlValue::Text(trimmed.to_owned()));
            clauses.push(format!("m.account_id = ?{}", params.len()));
        }
    }

    if let Some(min_size) = filter.min_size_bytes {
        if min_size > 0 {
            params.push(SqlValue::Integer(min_size));
            clauses.push(format!("a.size_bytes >= ?{}", params.len()));
        }
    }

    let where_sql = if clauses.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", clauses.join(" AND "))
    };

    let sql = format!(
        "SELECT a.id, a.message_id, m.account_id, m.folder_id, f.name,
                a.filename, a.content_type, a.size_bytes, a.is_downloaded,
                m.subject, m.from_addr, m.date_ts
         FROM attachments a
         INNER JOIN messages m ON m.id = a.message_id
         INNER JOIN folders f ON f.id = m.folder_id
         {where_sql}
         ORDER BY m.date_ts DESC, a.id ASC"
    );

    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(params.iter()), map_all_attachment_item)?;

    let ext_filter = filter
        .extension
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let query_lower = filter
        .query
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase);

    let offset = filter.offset.unwrap_or(0);
    let limit = filter.limit.unwrap_or(200).clamp(1, 1000);

    let mut items = Vec::new();
    let mut matched_idx = 0usize;
    for row in rows {
        let item = row?;
        if let Some(ext) = ext_filter {
            if !matches_extension_filter(&item, ext) {
                continue;
            }
        }
        if let Some(ref q) = query_lower {
            let matches_text = item.filename.to_lowercase().contains(q)
                || item.from_addr.to_lowercase().contains(q)
                || item.message_subject.to_lowercase().contains(q)
                || item.content_type.to_lowercase().contains(q);
            if !matches_text {
                continue;
            }
        }

        if matched_idx >= offset && items.len() < limit {
            items.push(item);
        }
        matched_idx += 1;
        if items.len() >= limit {
            break;
        }
    }

    Ok(items)
}

/// Extracts a normalized lowercase email address from `"Name <user@domain>"` or `"user@domain"`.
pub fn normalize_email_address(raw: &str) -> String {
    let trimmed = raw.trim();
    if let (Some(start), Some(end)) = (trimmed.find('<'), trimmed.rfind('>')) {
        if end > start + 1 {
            return trimmed[start + 1..end].trim().to_lowercase();
        }
    }
    trimmed.to_lowercase()
}

fn contains_email_token(haystack: &str, needle_lower: &str) -> bool {
    let lower = haystack.to_lowercase();
    let mut start = 0usize;
    while let Some(rel) = lower[start..].find(needle_lower) {
        let pos = start + rel;
        let end = pos + needle_lower.len();
        let before_ok = pos == 0
            || lower[..pos]
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_alphanumeric() && c != '.' && c != '_' && c != '-' && c != '+');
        let after_ok = end == lower.len()
            || lower[end..]
                .chars()
                .next()
                .is_none_or(|c| !c.is_alphanumeric() && c != '.' && c != '_' && c != '-' && c != '+');
        if before_ok && after_ok {
            return true;
        }
        start = pos + needle_lower.len();
    }
    false
}

/// Fetches correspondence history (messages and attachments) exchanged with a given sender email.
pub fn get_sender_history(
    conn: &Connection,
    account_id: Option<&str>,
    sender_email: &str,
    limit: usize,
) -> CoreResult<SenderHistoryReport> {
    let normalized = normalize_email_address(sender_email);
    if normalized.is_empty() {
        return Err(CoreError::InvalidInput(
            "sender_email cannot be empty".into(),
        ));
    }

    let like_pattern = format!("%{normalized}%");
    let mut params: Vec<SqlValue> = Vec::new();
    let mut clauses: Vec<String> = Vec::new();

    if let Some(acc_id) = account_id.map(str::trim).filter(|s| !s.is_empty()) {
        params.push(SqlValue::Text(acc_id.to_owned()));
        clauses.push(format!("account_id = ?{}", params.len()));
    }

    params.push(SqlValue::Text(like_pattern));
    let p_idx = params.len();
    clauses.push(format!(
        "(LOWER(from_addr) LIKE ?{p_idx} OR LOWER(to_addrs_json) LIKE ?{p_idx} OR LOWER(cc_addrs_json) LIKE ?{p_idx})"
    ));

    let sql = format!(
        "SELECT id, account_id, folder_id, remote_uid, message_id_header, in_reply_to,
                references_header, thread_id, subject, from_addr, to_addrs_json, cc_addrs_json,
                date_ts, snippet, is_read, is_flagged, is_pinned, snoozed_until_ts,
                has_attachments, raw_size, crypto_scheme, is_signed, is_encrypted,
                signature_state, signature_summary
         FROM messages
         WHERE {}
         ORDER BY date_ts DESC, id DESC",
        clauses.join(" AND ")
    );

    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(params.iter()), map_message_header_row)?;

    let cap = limit.clamp(1, 200);
    let mut all_matching_ids: Vec<String> = Vec::new();
    let mut messages: Vec<MessageHeader> = Vec::new();

    for row in rows {
        let header = row?;
        let is_match = contains_email_token(&header.from_addr, &normalized)
            || contains_email_token(&header.to_addrs_json, &normalized)
            || contains_email_token(&header.cc_addrs_json, &normalized);
        if !is_match {
            continue;
        }
        all_matching_ids.push(header.id.clone());
        if messages.len() < cap {
            messages.push(header);
        }
    }

    let total_messages = all_matching_ids.len();
    let mut attachments = Vec::new();

    if !all_matching_ids.is_empty() {
        let id_slice = &all_matching_ids[..all_matching_ids.len().min(cap)];
        let placeholders: Vec<String> = (1..=id_slice.len()).map(|i| format!("?{i}")).collect();
        let att_sql = format!(
            "SELECT a.id, a.message_id, m.account_id, m.folder_id, f.name,
                    a.filename, a.content_type, a.size_bytes, a.is_downloaded,
                    m.subject, m.from_addr, m.date_ts
             FROM attachments a
             INNER JOIN messages m ON m.id = a.message_id
             INNER JOIN folders f ON f.id = m.folder_id
             WHERE a.message_id IN ({})
             ORDER BY m.date_ts DESC, a.id ASC
             LIMIT 100",
            placeholders.join(", ")
        );
        let att_params: Vec<SqlValue> = id_slice.iter().cloned().map(SqlValue::Text).collect();
        let mut att_stmt = conn.prepare(&att_sql)?;
        let att_rows =
            att_stmt.query_map(params_from_iter(att_params.iter()), map_all_attachment_item)?;
        for row in att_rows {
            attachments.push(row?);
        }
    }

    Ok(SenderHistoryReport {
        sender_email: normalized,
        total_messages,
        messages,
        attachments,
    })
}
