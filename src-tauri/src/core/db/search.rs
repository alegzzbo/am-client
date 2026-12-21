use mail_parser::DateTime as MailDateTime;
use rusqlite::types::Value;
use rusqlite::{params_from_iter, Connection};

use crate::core::db::folders::folder_label;
use crate::core::db::messages::{map_message_header, qualified_message_columns};
use crate::core::db::models::{SearchFilter, SearchHit};
use crate::core::error::{CoreError, CoreResult};
use crate::core::imap::decode_mailbox_name;

/// Parses a smart search query string (SPEC.md §9) into a structured, parameterized [`SearchFilter`].
///
/// Supported operators:
/// - `from:<value>`, `to:<value>`, `subject:<value>` / `subj:<value>`
/// - `has:attachment` / `has:attachments`
/// - `ext:<extension>`, `filename:<part>`
/// - `is:unread`, `is:read`, `is:flagged`, `is:pinned`
/// - `in:<folder_type_or_name>` (`inbox`, `sent`, `drafts`, `trash`, `spam`, `archive`, custom name)
/// - `after:YYYY-MM-DD`, `before:YYYY-MM-DD`
/// - `"exact phrase in quotes"` and plain full-text tokens (forwarded to FTS5)
pub fn parse_search_query(raw: &str) -> SearchFilter {
    let mut filter = SearchFilter::default();
    let mut fts_tokens: Vec<String> = Vec::new();

    for token in tokenize_search_input(raw) {
        if token.quoted {
            if !token.text.trim().is_empty() {
                fts_tokens.push(format!("\"{}\"", token.text.replace('"', "\"\"")));
            }
            continue;
        }

        if let Some((raw_key, raw_val)) = token.text.split_once(':') {
            let key = raw_key.to_ascii_lowercase();
            let val = raw_val.trim();
            if val.is_empty() {
                continue;
            }
            match key.as_str() {
                "from" => {
                    filter.from_contains = Some(val.to_owned());
                    continue;
                }
                "to" => {
                    filter.to_contains = Some(val.to_owned());
                    continue;
                }
                "subject" | "subj" => {
                    filter.subject_contains = Some(val.to_owned());
                    continue;
                }
                "has" => {
                    let lower = val.to_ascii_lowercase();
                    if lower == "attachment" || lower == "attachments" {
                        filter.has_attachments = Some(true);
                        continue;
                    }
                }
                "ext" => {
                    let cleaned = val.trim_start_matches('.').to_ascii_lowercase();
                    if !cleaned.is_empty() {
                        filter.attachment_ext = Some(cleaned);
                        continue;
                    }
                }
                "filename" => {
                    filter.attachment_filename_contains = Some(val.to_owned());
                    continue;
                }
                "is" => match val.to_ascii_lowercase().as_str() {
                    "unread" => {
                        filter.is_read = Some(false);
                        continue;
                    }
                    "read" => {
                        filter.is_read = Some(true);
                        continue;
                    }
                    "flagged" | "starred" => {
                        filter.is_flagged = Some(true);
                        continue;
                    }
                    "pinned" => {
                        filter.is_pinned = Some(true);
                        continue;
                    }
                    _ => {}
                },
                "in" => {
                    filter.folder_query = Some(val.to_owned());
                    continue;
                }
                "tag" | "label" => {
                    filter.tag_name = Some(val.to_owned());
                    continue;
                }
                "after" => {
                    if let Some(ts) = parse_ymd_day_bound(val, false) {
                        filter.after_ts = Some(ts);
                        continue;
                    }
                }
                "before" => {
                    if let Some(ts) = parse_ymd_day_bound(val, true) {
                        filter.before_ts = Some(ts);
                        continue;
                    }
                }
                _ => {}
            }
        }

        fts_tokens.push(token.text);
    }

    filter.query = fts_tokens.join(" ");
    filter
}

struct QueryToken {
    text: String,
    quoted: bool,
}

fn tokenize_search_input(raw: &str) -> Vec<QueryToken> {
    let mut tokens = Vec::new();
    let mut chars = raw.chars().peekable();

    while let Some(&ch) = chars.peek() {
        if ch.is_whitespace() {
            chars.next();
            continue;
        }

        if ch == '"' {
            chars.next();
            let mut phrase = String::new();
            for c in chars.by_ref() {
                if c == '"' {
                    break;
                }
                phrase.push(c);
            }
            tokens.push(QueryToken {
                text: phrase,
                quoted: true,
            });
            continue;
        }

        // Read unquoted token, allowing `key:"quoted value"` as a single operator token.
        let mut buf = String::new();
        while let Some(&c) = chars.peek() {
            if c.is_whitespace() {
                break;
            }
            if c == '"' {
                // If preceded by ':', consume quoted operator value directly.
                if buf.ends_with(':') {
                    chars.next();
                    for qc in chars.by_ref() {
                        if qc == '"' {
                            break;
                        }
                        buf.push(qc);
                    }
                    break;
                } else {
                    break;
                }
            }
            buf.push(c);
            chars.next();
        }
        if !buf.is_empty() {
            tokens.push(QueryToken {
                text: buf,
                quoted: false,
            });
        }
    }

    tokens
}

fn parse_ymd_day_bound(ymd: &str, end_of_day: bool) -> Option<i64> {
    let suffix = if end_of_day {
        "T23:59:59Z"
    } else {
        "T00:00:00Z"
    };
    let candidate = if ymd.len() == 10 {
        format!("{ymd}{suffix}")
    } else {
        ymd.to_owned()
    };
    let dt = MailDateTime::parse_rfc3339(&candidate)?;
    if dt.is_valid() {
        Some(dt.to_timestamp())
    } else {
        None
    }
}

fn push_fts_term(terms: &mut Vec<String>, raw: &str, prefix: bool) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }
    let escaped = trimmed.replace('"', "\"\"");
    if prefix {
        terms.push(format!("\"{escaped}\"*"));
    } else {
        terms.push(format!("\"{escaped}\""));
    }
}

/// Converts user search text into a safe FTS5 MATCH expression.
/// Quoted phrases stay exact; unquoted tokens are individually double-quoted so characters
/// like `@`, `.`, `-`, `:`, or `+` never trigger FTS5 syntax errors.
pub fn build_fts_match_expr(raw_query: &str) -> Option<String> {
    let trimmed = raw_query.trim();
    if trimmed.is_empty() {
        return None;
    }

    let mut terms = Vec::new();
    let mut chars = trimmed.chars().peekable();

    while let Some(&ch) = chars.peek() {
        if ch.is_whitespace() {
            chars.next();
            continue;
        }

        if ch == '"' {
            chars.next();
            let mut phrase = String::new();
            for c in chars.by_ref() {
                if c == '"' {
                    break;
                }
                phrase.push(c);
            }
            push_fts_term(&mut terms, &phrase, false);
        } else {
            let mut token = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_whitespace() || c == '"' {
                    break;
                }
                token.push(c);
                chars.next();
            }
            push_fts_term(&mut terms, token.trim_end_matches('*'), true);
        }
    }

    if terms.is_empty() {
        None
    } else {
        Some(terms.join(" "))
    }
}

fn push_like_filter(
    column: &str,
    needle: Option<&str>,
    clauses: &mut Vec<String>,
    params: &mut Vec<Value>,
) {
    if let Some(value) = needle.map(str::trim).filter(|s| !s.is_empty()) {
        let idx = params.len() + 1;
        clauses.push(format!("instr(mail_lower({column}), ?{idx}) > 0"));
        params.push(Value::Text(value.to_lowercase()));
    }
}

struct MessageQuery {
    params: Vec<Value>,
    clauses: Vec<String>,
    index: Option<&'static str>,
}

impl MessageQuery {
    fn restrict_ids(&mut self, column: &str, ids: &[String]) {
        let mut placeholders = Vec::with_capacity(ids.len());
        for id in ids {
            self.params.push(Value::Text(id.clone()));
            placeholders.push(format!("?{}", self.params.len()));
        }
        self.clauses.push(format!("{column} IN ({})", placeholders.join(", ")));
    }

    fn source(&self) -> String {
        let mut source = match self.index {
            Some(index) => format!("{index} JOIN messages m ON m.rowid = {index}.rowid"),
            None => "messages m".to_owned(),
        };
        if !self.clauses.is_empty() {
            source.push_str(" WHERE ");
            source.push_str(&self.clauses.join(" AND "));
        }
        source
    }

    fn snippet(&self) -> String {
        self.index.map_or_else(|| "NULL".into(), |index| {
            format!("snippet({index}, -1, '<mark>', '</mark>', '...', 48)")
        })
    }
}

fn message_query(conn: &Connection, filter: &SearchFilter) -> CoreResult<MessageQuery> {
    let mut params: Vec<Value> = Vec::new();
    let mut clauses: Vec<String> = Vec::new();
    let mut words = Vec::new();
    let mut fragments = Vec::new();
    let mut short = Vec::new();
    for token in tokenize_search_input(&filter.query) {
        if token.quoted || token.text.ends_with('*') {
            push_fts_term(&mut words, token.text.trim_end_matches('*'), !token.quoted);
        } else if token.text.chars().count() >= 3 {
            push_fts_term(&mut fragments, &token.text, false);
        } else {
            short.push(token.text.to_lowercase());
        }
    }

    // Ordinary terms match anywhere. Keep whole-word phrases and explicit prefix queries.
    let index = if !fragments.is_empty() {
        params.push(Value::Text(fragments.join(" ")));
        clauses.push("message_fragments MATCH ?1".to_owned());
        if !words.is_empty() {
            params.push(Value::Text(words.join(" ")));
            clauses.push("m.rowid IN (SELECT rowid FROM messages_fts WHERE messages_fts MATCH ?2)".into());
        }
        Some("message_fragments")
    } else if !words.is_empty() {
        params.push(Value::Text(words.join(" ")));
        clauses.push("messages_fts MATCH ?1".to_owned());
        Some("messages_fts")
    } else {
        None
    };
    // Trigrams cannot represent one or two characters. Restrict the scan to matching rows.
    for term in short {
        let idx = params.len() + 1;
        clauses.push(format!(
            "EXISTS (SELECT 1 FROM messages_fts f WHERE f.rowid = m.rowid AND (
             instr(mail_lower(f.subject), ?{idx}) OR instr(mail_lower(f.from_addr), ?{idx})
             OR instr(mail_lower(f.to_addrs), ?{idx}) OR instr(mail_lower(f.text_plain), ?{idx})))"
        ));
        params.push(Value::Text(term));
    }

    if let Some(ref account_id) = filter.account_id {
        let idx = params.len() + 1;
        clauses.push(format!("m.account_id = ?{idx}"));
        params.push(Value::Text(account_id.clone()));
    }
    if let Some(ref folder_id) = filter.folder_id {
        let idx = params.len() + 1;
        clauses.push(format!("m.folder_id = ?{idx}"));
        params.push(Value::Text(folder_id.clone()));
    }
    if let Some(ref folder_query) = filter.folder_query {
        let trimmed = folder_query.trim().to_lowercase();
        if !trimmed.is_empty() {
            // SQLite LOWER only folds ASCII. Resolve the matching IDs once, including
            // labels from pre-UTF-7 caches, before querying potentially many messages.
            let mut stmt = conn.prepare(
                "SELECT id, name, remote_name, folder_type FROM folders
                 WHERE ?1 IS NULL OR account_id = ?1",
            )?;
            let mut rows = stmt.query([filter.account_id.as_deref()])?;
            let mut placeholders = Vec::new();
            while let Some(row) = rows.next()? {
                let name: String = row.get(1)?;
                let remote: String = row.get(2)?;
                let kind: String = row.get(3)?;
                let label = folder_label(&name, &remote).to_lowercase();
                if kind == trimmed || label == trimmed || name.to_lowercase() == trimmed
                    || remote.to_lowercase() == trimmed
                    || decode_mailbox_name(&remote).to_lowercase() == trimmed
                    || (trimmed == "archive" && label == "архив")
                {
                    params.push(Value::Text(row.get(0)?));
                    placeholders.push(format!("?{}", params.len()));
                }
            }
            if placeholders.is_empty() {
                clauses.push("1 = 0".into());
            } else {
                clauses.push(format!("m.folder_id IN ({})", placeholders.join(", ")));
            }
        }
    }

    push_like_filter(
        "m.from_addr",
        filter.from_contains.as_deref(),
        &mut clauses,
        &mut params,
    );
    push_like_filter(
        "m.to_addrs_json",
        filter.to_contains.as_deref(),
        &mut clauses,
        &mut params,
    );
    push_like_filter(
        "m.subject",
        filter.subject_contains.as_deref(),
        &mut clauses,
        &mut params,
    );

    if let Some(ref ext) = filter.attachment_ext {
        let cleaned = ext.trim().trim_start_matches('.').to_lowercase();
        if !cleaned.is_empty() {
            let escaped = cleaned
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_");
            let idx = params.len() + 1;
            clauses.push(format!(
                "EXISTS (
                    SELECT 1 FROM attachments a
                    WHERE a.message_id = m.id
                      AND LOWER(a.filename) LIKE ?{idx} ESCAPE '\\'
                )"
            ));
            params.push(Value::Text(format!("%.{}", escaped)));
        }
    }
    if let Some(ref fname) = filter.attachment_filename_contains {
        let trimmed = fname.trim();
        if !trimmed.is_empty() {
            let escaped = trimmed
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_");
            let idx = params.len() + 1;
            clauses.push(format!(
                "EXISTS (
                    SELECT 1 FROM attachments a
                    WHERE a.message_id = m.id
                      AND a.filename LIKE ?{idx} ESCAPE '\\'
                )"
            ));
            params.push(Value::Text(format!("%{escaped}%")));
        }
    }
    if let Some(ref tag_name) = filter.tag_name {
        let needle_lower = tag_name.trim().to_lowercase();
        if !needle_lower.is_empty() {
            // Perform Unicode-aware case-insensitive matching in Rust so Cyrillic tags
            // (e.g. `tag:важно` matching `Важно`) work identically to ASCII.
            let mut tag_stmt = conn.prepare("SELECT id, name FROM tags")?;
            let mut matching_tag_ids = Vec::new();
            let tag_rows = tag_stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for row in tag_rows {
                let (tid, tname) = row?;
                if tname.to_lowercase() == needle_lower {
                    matching_tag_ids.push(tid);
                }
            }

            if matching_tag_ids.is_empty() {
                clauses.push("1 = 0".to_owned());
            } else {
                let mut placeholders = Vec::with_capacity(matching_tag_ids.len());
                for tid in matching_tag_ids {
                    let idx = params.len() + 1;
                    placeholders.push(format!("?{idx}"));
                    params.push(Value::Text(tid));
                }
                clauses.push(format!(
                    "EXISTS (
                        SELECT 1 FROM message_tags mt
                        WHERE mt.message_id = m.id
                          AND mt.tag_id IN ({})
                    )",
                    placeholders.join(", ")
                ));
            }
        }
    }

    if let Some(is_read) = filter.is_read {
        let idx = params.len() + 1;
        clauses.push(format!("m.is_read = ?{idx}"));
        params.push(Value::Integer(i64::from(is_read)));
    }
    if let Some(is_flagged) = filter.is_flagged {
        let idx = params.len() + 1;
        clauses.push(format!("m.is_flagged = ?{idx}"));
        params.push(Value::Integer(i64::from(is_flagged)));
    }
    if let Some(is_pinned) = filter.is_pinned {
        let idx = params.len() + 1;
        clauses.push(format!("m.is_pinned = ?{idx}"));
        params.push(Value::Integer(i64::from(is_pinned)));
    }
    if let Some(has_attachments) = filter.has_attachments {
        let idx = params.len() + 1;
        clauses.push(format!("m.has_attachments = ?{idx}"));
        params.push(Value::Integer(i64::from(has_attachments)));
    }
    if let Some(after_ts) = filter.after_ts {
        let idx = params.len() + 1;
        clauses.push(format!("m.date_ts >= ?{idx}"));
        params.push(Value::Integer(after_ts));
    }
    if let Some(before_ts) = filter.before_ts {
        let idx = params.len() + 1;
        clauses.push(format!("m.date_ts <= ?{idx}"));
        params.push(Value::Integer(before_ts));
    }

    Ok(MessageQuery { params, clauses, index })
}

/// Searches messages using FTS5 full-text matching combined with parameterized metadata filters.
pub fn search_messages(conn: &Connection, filter: &SearchFilter) -> CoreResult<Vec<SearchHit>> {
    let limit = i64::try_from(if filter.limit == 0 { 100 } else { filter.limit })
        .map_err(|_| CoreError::InvalidInput("limit out of range".into()))?;
    let offset = i64::try_from(filter.offset)
        .map_err(|_| CoreError::InvalidInput("offset out of range".into()))?;
    let query = message_query(conn, filter)?;
    let source = query.source();
    let snippet = query.snippet();
    let rank = query.index.map_or_else(|| "0.0".into(), |i| format!("bm25({i})"));
    let mut params = query.params;
    let limit_idx = params.len() + 1;
    params.push(Value::Integer(limit));
    let offset_idx = params.len() + 1;
    params.push(Value::Integer(offset));

    let msg_cols = qualified_message_columns("m");
    let sql = format!(
        "SELECT {msg_cols}, {snippet} AS match_snippet, {rank} AS rank
         FROM {source} ORDER BY rank ASC, m.date_ts DESC, m.id DESC
         LIMIT ?{limit_idx} OFFSET ?{offset_idx}"
    );

    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(params.iter()), |row| {
        let message = map_message_header(row)?;
        let match_snippet: Option<String> = row.get("match_snippet")?;
        let rank: f64 = row.get("rank")?;
        Ok(SearchHit {
            message,
            match_snippet,
            rank,
        })
    })?;

    let mut hits = Vec::new();
    for row in rows {
        hits.push(row?);
    }
    Ok(hits)
}

/// Only ordering, thread membership and state cross IPC for offscreen messages.
#[derive(serde::Serialize)]
pub struct MessageIndexEntry {
    pub id: String,
    pub folder_id: String,
    pub thread_id: Option<String>,
    pub date_ts: i64,
    pub is_read: bool,
    pub is_flagged: bool,
    pub is_pinned: bool,
    pub has_attachments: bool,
}

pub fn message_index(
    conn: &Connection,
    filter: &SearchFilter,
    folders: &[String],
    searching: bool,
) -> CoreResult<Vec<MessageIndexEntry>> {
    let mut query = message_query(conn, filter)?;
    if !folders.is_empty() {
        query.restrict_ids("m.folder_id", folders);
    } else if !searching {
        return Ok(Vec::new());
    }
    let order = if searching {
        query.index.map_or_else(String::new, |index| format!("bm25({index}) ASC, "))
    } else {
        query.params.push(Value::Integer(super::now_unix_secs()));
        query.clauses.push(format!(
            "(m.snoozed_until_ts IS NULL OR m.snoozed_until_ts <= ?{})",
            query.params.len()
        ));
        "m.is_pinned DESC, ".to_owned()
    };
    let sql = format!(
        "SELECT m.id, m.folder_id, m.thread_id, m.date_ts, m.is_read, m.is_flagged,
                m.is_pinned, m.has_attachments FROM {}
         ORDER BY {order}m.date_ts DESC, m.id DESC",
        query.source()
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(query.params.iter()), |row| {
        Ok(MessageIndexEntry {
            id: row.get(0)?,
            folder_id: row.get(1)?,
            thread_id: row.get(2)?,
            date_ts: row.get(3)?,
            is_read: row.get(4)?,
            is_flagged: row.get(5)?,
            is_pinned: row.get(6)?,
            has_attachments: row.get(7)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

#[derive(serde::Serialize)]
pub struct MessagePreview {
    pub id: String,
    pub subject: String,
    pub from_addr: String,
    pub snippet: String,
    pub match_snippet: Option<String>,
    pub snoozed_until_ts: Option<i64>,
}

/// Address visible rows by stable IDs. Incoming mail cannot shift a pending page.
pub fn message_previews(
    conn: &Connection,
    ids: &[String],
    search: &str,
) -> CoreResult<Vec<MessagePreview>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    if ids.len() > 200 {
        return Err(CoreError::InvalidInput("Too many message previews".into()));
    }
    // The index already applied metadata filters. Only FTS terms affect snippets.
    let filter = SearchFilter {
        query: parse_search_query(search).query,
        ..Default::default()
    };
    let mut query = message_query(conn, &filter)?;
    query.restrict_ids("m.id", ids);
    let sql = format!(
        "SELECT m.id, m.subject, m.from_addr, m.snippet, {}, m.snoozed_until_ts FROM {}",
        query.snippet(), query.source()
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(query.params.iter()), |row| {
        Ok(MessagePreview {
            id: row.get(0)?,
            subject: row.get(1)?,
            from_addr: row.get(2)?,
            snippet: row.get(3)?,
            match_snippet: row.get(4)?,
            snoozed_until_ts: row.get(5)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}
