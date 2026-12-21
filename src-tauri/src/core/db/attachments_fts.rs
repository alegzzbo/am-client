use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, params, params_from_iter};
use serde::{Deserialize, Serialize};

use crate::core::db::insights::AllAttachmentItem;
use crate::core::db::search::build_fts_match_expr;
use crate::core::error::CoreResult;

const MAX_INDEXED_TEXT_BYTES: usize = 512 * 1024;
const INDEXABLE_TEXT_EXTS: &[&str] = &[
    "txt", "md", "markdown", "csv", "tsv", "json", "xml", "yaml", "yml", "log", "ini", "toml",
    "ics", "vcf", "eml", "html", "htm", "sql", "rs", "ts", "js", "py",
];

/// Result of indexing locally downloaded text attachments into `attachments_fts` (SPEC.md §12).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentIndexReport {
    pub scanned: usize,
    pub indexed: usize,
    pub skipped: usize,
}

/// Enriched FTS5 attachment search hit with snippet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentSearchHit {
    pub item: AllAttachmentItem,
    pub match_snippet: Option<String>,
}

/// Extracts UTF-8 searchable text from plain-text/markup attachment payloads.
pub fn extract_searchable_text(
    filename: &str,
    content_type: &str,
    bytes: &[u8],
) -> Option<String> {
    if bytes.is_empty() {
        return None;
    }
    let ct = content_type.trim().to_ascii_lowercase();
    let ext = filename
        .rsplit_once('.')
        .map(|(_, e)| e.trim().to_ascii_lowercase());

    let is_text_mime = ct.starts_with("text/")
        || ct == "application/json"
        || ct == "application/xml"
        || ct == "application/csv"
        || ct == "application/ics";
    let is_text_ext = ext
        .as_deref()
        .is_some_and(|e| INDEXABLE_TEXT_EXTS.contains(&e));

    if !is_text_mime && !is_text_ext {
        return None;
    }

    let slice = if bytes.len() > MAX_INDEXED_TEXT_BYTES {
        &bytes[..MAX_INDEXED_TEXT_BYTES]
    } else {
        bytes
    };

    // Skip binary files containing NUL bytes.
    if slice.contains(&0) {
        return None;
    }

    let raw = String::from_utf8_lossy(slice);
    let cleaned = if ct == "text/html" || matches!(ext.as_deref(), Some("html" | "htm")) {
        strip_html_tags(&raw)
    } else {
        raw.into_owned()
    };

    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

fn strip_html_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut inside_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => {
                inside_tag = true;
                out.push(' ');
            }
            '>' => {
                inside_tag = false;
            }
            c if !inside_tag => out.push(c),
            _ => {}
        }
    }
    out
}

/// Upserts extracted text for an attachment into the `attachments_fts` FTS5 index.
pub fn upsert_attachment_fts(
    conn: &Connection,
    attachment_id: &str,
    message_id: &str,
    filename: &str,
    content_text: &str,
) -> CoreResult<()> {
    conn.execute(
        "DELETE FROM attachments_fts WHERE attachment_id = ?1",
        params![attachment_id],
    )?;
    conn.execute(
        "INSERT INTO attachments_fts (attachment_id, message_id, filename, content_text)
         VALUES (?1, ?2, ?3, ?4)",
        params![attachment_id, message_id, filename, content_text],
    )?;
    Ok(())
}

/// Unindexed downloaded attachment metadata row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnindexedAttachmentRow {
    pub id: String,
    pub message_id: String,
    pub filename: String,
    pub content_type: String,
    pub local_path: String,
}

/// Returns unindexed downloaded attachments not yet present in `attachments_fts`.
pub fn list_unindexed_downloaded_attachments(
    conn: &Connection,
    account_id: Option<&str>,
    limit: usize,
) -> CoreResult<Vec<UnindexedAttachmentRow>> {
    let cap = i64::try_from(limit.clamp(1, 500)).unwrap_or(500);
    let mut rows_out = Vec::new();
    let map_row = |r: &rusqlite::Row<'_>| {
        Ok(UnindexedAttachmentRow {
            id: r.get(0)?,
            message_id: r.get(1)?,
            filename: r.get(2)?,
            content_type: r.get(3)?,
            local_path: r.get(4)?,
        })
    };
    if let Some(acc_id) = account_id.map(str::trim).filter(|s| !s.is_empty()) {
        let mut stmt = conn.prepare(
            "SELECT a.id, a.message_id, a.filename, a.content_type, a.local_path
             FROM attachments a
             INNER JOIN messages m ON m.id = a.message_id
             WHERE m.account_id = ?1
               AND a.is_downloaded = 1
               AND a.local_path IS NOT NULL
               AND NOT EXISTS (
                   SELECT 1 FROM attachments_fts f WHERE f.attachment_id = a.id
               )
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![acc_id, cap], map_row)?;
        for row in rows {
            rows_out.push(row?);
        }
    } else {
        let mut stmt = conn.prepare(
            "SELECT a.id, a.message_id, a.filename, a.content_type, a.local_path
             FROM attachments a
             WHERE a.is_downloaded = 1
               AND a.local_path IS NOT NULL
               AND NOT EXISTS (
                   SELECT 1 FROM attachments_fts f WHERE f.attachment_id = a.id
               )
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![cap], map_row)?;
        for row in rows {
            rows_out.push(row?);
        }
    }
    Ok(rows_out)
}

/// Full-text searches indexed attachment content via `attachments_fts`.
pub fn search_attachments_fts(
    conn: &Connection,
    account_id: Option<&str>,
    query: &str,
    limit: usize,
) -> CoreResult<Vec<AttachmentSearchHit>> {
    let Some(match_expr) = build_fts_match_expr(query) else {
        return Ok(Vec::new());
    };

    let cap = i64::try_from(limit.clamp(1, 200)).unwrap_or(100);
    let mut params: Vec<SqlValue> = vec![SqlValue::Text(match_expr)];
    let mut extra_where = String::new();
    if let Some(acc_id) = account_id.map(str::trim).filter(|s| !s.is_empty()) {
        params.push(SqlValue::Text(acc_id.to_owned()));
        extra_where = format!("AND m.account_id = ?{}", params.len());
    }
    params.push(SqlValue::Integer(cap));
    let limit_param = params.len();

    let sql = format!(
        "SELECT a.id, a.message_id, m.account_id, m.folder_id, fld.name,
                a.filename, a.content_type, a.size_bytes, a.is_downloaded,
                m.subject, m.from_addr, m.date_ts,
                snippet(attachments_fts, 3, '<mark>', '</mark>', '…', 18)
         FROM attachments_fts
         INNER JOIN attachments a ON a.id = attachments_fts.attachment_id
         INNER JOIN messages m ON m.id = a.message_id
         INNER JOIN folders fld ON fld.id = m.folder_id
         WHERE attachments_fts MATCH ?1 {extra_where}
         ORDER BY bm25(attachments_fts), m.date_ts DESC
         LIMIT ?{limit_param}"
    );

    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(params.iter()), |row| {
        Ok(AttachmentSearchHit {
            item: AllAttachmentItem {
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
            },
            match_snippet: row.get(12)?,
        })
    })?;

    let mut hits = Vec::new();
    for row in rows {
        hits.push(row?);
    }
    Ok(hits)
}
