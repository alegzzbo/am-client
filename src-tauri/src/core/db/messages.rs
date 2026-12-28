use rusqlite::types::Value as SqlValue;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension, Row};
use serde_json::Value;
use uuid::Uuid;

use crate::core::db::folders::recalculate_unread_count;
use crate::core::db::models::{
    Attachment, MessageBody, MessageDetail, MessageHeader, MessageListFilter, NewAttachment,
    UpsertMessage,
};
use crate::core::db::now_unix_secs;
use crate::core::error::{CoreError, CoreResult};

pub(crate) const MESSAGE_COLUMNS: &str = "id, account_id, folder_id, remote_uid, message_id_header, in_reply_to, references_header, thread_id, subject, from_addr, to_addrs_json, cc_addrs_json, date_ts, snippet, is_read, is_flagged, is_pinned, snoozed_until_ts, has_attachments, raw_size, crypto_scheme, is_signed, is_encrypted, signature_state, signature_summary";

const ATTACHMENT_COLUMNS: &str =
    "id, message_id, filename, content_type, size_bytes, content_id, local_path, is_downloaded";

pub(crate) fn qualified_message_columns(alias: &str) -> String {
    MESSAGE_COLUMNS
        .split(", ")
        .map(|col| format!("{alias}.{col}"))
        .collect::<Vec<_>>()
        .join(", ")
}

pub(crate) fn map_message_header(row: &Row<'_>) -> rusqlite::Result<MessageHeader> {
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

fn map_attachment(row: &Row<'_>) -> rusqlite::Result<Attachment> {
    Ok(Attachment {
        id: row.get(0)?,
        message_id: row.get(1)?,
        filename: row.get(2)?,
        content_type: row.get(3)?,
        size_bytes: row.get(4)?,
        content_id: row.get(5)?,
        local_path: row.get(6)?,
        is_downloaded: row.get::<_, i64>(7)? != 0,
    })
}

fn extract_searchable_addrs(raw_json: &str) -> String {
    let Ok(parsed) = serde_json::from_str::<Value>(raw_json) else {
        return raw_json.to_owned();
    };
    let mut parts = Vec::new();
    collect_json_strings(&parsed, &mut parts);
    if parts.is_empty() {
        raw_json.to_owned()
    } else {
        parts.join(" ")
    }
}

fn collect_json_strings(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(s) => {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                out.push(trimmed.to_owned());
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_json_strings(item, out);
            }
        }
        Value::Object(map) => {
            for key in ["name", "email", "address"] {
                if let Some(val) = map.get(key) {
                    collect_json_strings(val, out);
                }
            }
        }
        _ => {}
    }
}

/// Synchronizes the `messages_fts` entry for a message using its SQLite `rowid` for O(log N) updates.
pub fn sync_message_fts(conn: &Connection, message_id: &str) -> CoreResult<()> {
    let row_data: Option<(i64, String, String, String, String)> = conn
        .query_row(
            "SELECT m.rowid, m.subject, m.from_addr, m.to_addrs_json, COALESCE(b.text_plain, '')
             FROM messages m
             LEFT JOIN message_bodies b ON b.message_id = m.id
             WHERE m.id = ?1",
            params![message_id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .optional()?;

    let Some((rowid, subject, from_addr, to_addrs_json, text_plain)) = row_data else {
        return Err(CoreError::NotFound(format!("message {message_id}")));
    };

    let to_addrs = extract_searchable_addrs(&to_addrs_json);
    conn.execute("DELETE FROM message_fragments WHERE rowid = ?1", params![rowid])?;
    conn.execute("DELETE FROM messages_fts WHERE rowid = ?1", params![rowid])?;
    conn.execute(
        "INSERT INTO messages_fts (rowid, message_id, subject, from_addr, to_addrs, text_plain)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![rowid, message_id, subject, from_addr, to_addrs, text_plain],
    )?;
    conn.execute(
        "INSERT INTO message_fragments (rowid, subject, from_addr, to_addrs, text_plain)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![rowid, subject, from_addr, to_addrs, text_plain],
    )?;
    Ok(())
}

/// Inserts or updates a message header. If `input.id` matches an existing row, that row is
/// updated in place; otherwise `(folder_id, remote_uid)` acts as the natural conflict key when
/// `remote_uid` is `Some`, preserving the existing message `id`.
pub fn upsert_message(conn: &Connection, input: &UpsertMessage) -> CoreResult<MessageHeader> {
    let existing: Option<(&str, String)> = match input.id.as_deref() {
        Some(explicit_id) => conn
            .query_row(
                "SELECT folder_id FROM messages WHERE id = ?1",
                params![explicit_id],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .map(|old_folder_id| (explicit_id, old_folder_id)),
        None => None,
    };

    let (resolved_id, previous_folder_id): (String, Option<String>) =
        if let Some((id, old_folder_id)) = existing {
            conn.execute(
                "UPDATE messages SET
                    account_id = ?2,
                    folder_id = ?3,
                    remote_uid = ?4,
                    message_id_header = COALESCE(?5, message_id_header),
                    in_reply_to = COALESCE(?6, in_reply_to),
                    references_header = COALESCE(?7, references_header),
                    thread_id = COALESCE(?8, thread_id),
                    subject = ?9,
                    from_addr = ?10,
                    to_addrs_json = ?11,
                    cc_addrs_json = ?12,
                    date_ts = ?13,
                    snippet = ?14,
                    is_read = ?15,
                    is_flagged = ?16,
                    is_pinned = ?17,
                    snoozed_until_ts = ?18,
                    has_attachments = ?19,
                    raw_size = ?20,
                    crypto_scheme = ?21,
                    is_signed = ?22,
                    is_encrypted = ?23,
                    signature_state = ?24,
                    signature_summary = ?25
                 WHERE id = ?1",
                params![
                    id,
                    input.account_id,
                    input.folder_id,
                    input.remote_uid,
                    input.message_id_header,
                    input.in_reply_to,
                    input.references_header,
                    input.thread_id,
                    input.subject,
                    input.from_addr,
                    input.to_addrs_json,
                    input.cc_addrs_json,
                    input.date_ts,
                    input.snippet,
                    i64::from(input.is_read),
                    i64::from(input.is_flagged),
                    i64::from(input.is_pinned),
                    input.snoozed_until_ts,
                    i64::from(input.has_attachments),
                    input.raw_size,
                    input.crypto_scheme,
                    i64::from(input.is_signed),
                    i64::from(input.is_encrypted),
                    input.signature_state,
                    input.signature_summary,
                ],
            )?;
            (id.to_owned(), Some(old_folder_id))
        } else {
            let candidate_id = input
                .id
                .clone()
                .unwrap_or_else(|| Uuid::new_v4().to_string());

            let id: String = conn.query_row(
                "INSERT INTO messages (
                    id, account_id, folder_id, remote_uid, message_id_header, in_reply_to,
                    references_header, thread_id, subject, from_addr, to_addrs_json, cc_addrs_json,
                    date_ts, snippet, is_read, is_flagged, is_pinned, snoozed_until_ts,
                    has_attachments, raw_size,
                    crypto_scheme, is_signed, is_encrypted, signature_state, signature_summary
                 ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20,
                    ?21, ?22, ?23, ?24, ?25
                 )
                 ON CONFLICT(folder_id, remote_uid) DO UPDATE SET
                    account_id = excluded.account_id,
                    message_id_header = COALESCE(excluded.message_id_header, messages.message_id_header),
                    in_reply_to = COALESCE(excluded.in_reply_to, messages.in_reply_to),
                    references_header = COALESCE(excluded.references_header, messages.references_header),
                    thread_id = COALESCE(excluded.thread_id, messages.thread_id),
                    subject = excluded.subject,
                    from_addr = excluded.from_addr,
                    to_addrs_json = excluded.to_addrs_json,
                    cc_addrs_json = excluded.cc_addrs_json,
                    date_ts = excluded.date_ts,
                    snippet = excluded.snippet,
                    is_read = excluded.is_read,
                    is_flagged = excluded.is_flagged,
                    is_pinned = excluded.is_pinned,
                    snoozed_until_ts = excluded.snoozed_until_ts,
                    has_attachments = excluded.has_attachments,
                    raw_size = excluded.raw_size,
                    crypto_scheme = excluded.crypto_scheme,
                    is_signed = excluded.is_signed,
                    is_encrypted = excluded.is_encrypted,
                    signature_state = excluded.signature_state,
                    signature_summary = excluded.signature_summary
                 RETURNING id",
                params![
                    candidate_id,
                    input.account_id,
                    input.folder_id,
                    input.remote_uid,
                    input.message_id_header,
                    input.in_reply_to,
                    input.references_header,
                    input.thread_id,
                    input.subject,
                    input.from_addr,
                    input.to_addrs_json,
                    input.cc_addrs_json,
                    input.date_ts,
                    input.snippet,
                    i64::from(input.is_read),
                    i64::from(input.is_flagged),
                    i64::from(input.is_pinned),
                    input.snoozed_until_ts,
                    i64::from(input.has_attachments),
                    input.raw_size,
                    input.crypto_scheme,
                    i64::from(input.is_signed),
                    i64::from(input.is_encrypted),
                    input.signature_state,
                    input.signature_summary,
                ],
                |row| row.get(0),
            )?;
            (id, None)
        };

    sync_message_fts(conn, &resolved_id)?;
    recalculate_unread_count(conn, &input.folder_id)?;
    if let Some(old_folder_id) = previous_folder_id {
        if old_folder_id != input.folder_id {
            recalculate_unread_count(conn, &old_folder_id)?;
        }
    }
    get_message_header(conn, &resolved_id)
}

pub fn upsert_message_body(
    conn: &Connection,
    message_id: &str,
    text_plain: Option<&str>,
    text_html_sanitized: Option<&str>,
    text_plain_decrypted: Option<&str>,
    text_html_decrypted: Option<&str>,
) -> CoreResult<MessageBody> {
    conn.execute(
        "INSERT INTO message_bodies (message_id, text_plain, text_html_sanitized, text_plain_decrypted, text_html_decrypted)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(message_id) DO UPDATE SET
             text_plain = excluded.text_plain,
             text_html_sanitized = excluded.text_html_sanitized,
             text_plain_decrypted = excluded.text_plain_decrypted,
             text_html_decrypted = excluded.text_html_decrypted",
        params![message_id, text_plain, text_html_sanitized, text_plain_decrypted, text_html_decrypted],
    )?;

    sync_message_fts(conn, message_id)?;

    Ok(MessageBody {
        message_id: message_id.to_owned(),
        text_plain: text_plain.map(str::to_owned),
        text_html_sanitized: text_html_sanitized.map(str::to_owned),
        text_plain_decrypted: text_plain_decrypted.map(str::to_owned),
        text_html_decrypted: text_html_decrypted.map(str::to_owned),
    })
}

pub fn replace_message_attachments(
    conn: &Connection,
    message_id: &str,
    attachments: &[NewAttachment],
) -> CoreResult<Vec<Attachment>> {
    conn.execute(
        "DELETE FROM attachments WHERE message_id = ?1",
        params![message_id],
    )?;

    for item in attachments {
        let id = item
            .id
            .clone()
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        conn.execute(
            "INSERT INTO attachments (id, message_id, filename, content_type, size_bytes, content_id, local_path, is_downloaded)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                id,
                message_id,
                item.filename,
                item.content_type,
                item.size_bytes,
                item.content_id,
                item.local_path,
                i64::from(item.is_downloaded),
            ],
        )?;
    }

    conn.execute(
        "UPDATE messages SET has_attachments = ?2 WHERE id = ?1",
        params![message_id, i64::from(!attachments.is_empty())],
    )?;

    list_attachments(conn, message_id)
}

/// Atomically stores message header, optional body, and attachments, keeping FTS5 in sync.
pub fn save_message_full(
    conn: &Connection,
    header_input: &UpsertMessage,
    text_plain: Option<&str>,
    text_html_sanitized: Option<&str>,
    text_plain_decrypted: Option<&str>,
    text_html_decrypted: Option<&str>,
    attachments: &[NewAttachment],
) -> CoreResult<MessageDetail> {
    let mut header = upsert_message(conn, header_input)?;
    let body = if text_plain.is_some() || text_html_sanitized.is_some() {
        Some(upsert_message_body(
            conn,
            &header.id,
            text_plain,
            text_html_sanitized,
            text_plain_decrypted,
            text_html_decrypted,
        )?)
    } else {
        get_message_body(conn, &header.id)?
    };

    let saved_attachments = if !attachments.is_empty() {
        let list = replace_message_attachments(conn, &header.id, attachments)?;
        header = get_message_header(conn, &header.id)?;
        list
    } else if !header.has_attachments {
        conn.execute(
            "DELETE FROM attachments WHERE message_id = ?1",
            params![header.id],
        )?;
        Vec::new()
    } else {
        list_attachments(conn, &header.id)?
    };

    Ok(MessageDetail {
        draft_protection: None,
        header,
        body,
        attachments: saved_attachments,
    })
}

pub fn get_message_header(conn: &Connection, message_id: &str) -> CoreResult<MessageHeader> {
    let sql = format!("SELECT {MESSAGE_COLUMNS} FROM messages WHERE id = ?1");
    conn.query_row(&sql, params![message_id], map_message_header)
        .optional()?
        .ok_or_else(|| CoreError::NotFound(format!("message {message_id}")))
}

pub fn get_message_body(conn: &Connection, message_id: &str) -> CoreResult<Option<MessageBody>> {
    Ok(conn
        .query_row(
            "SELECT message_id, text_plain, text_html_sanitized, text_plain_decrypted, text_html_decrypted FROM message_bodies WHERE message_id = ?1",
            params![message_id],
            |row| {
                Ok(MessageBody {
                    message_id: row.get(0)?,
                    text_plain: row.get(1)?,
                    text_html_sanitized: row.get(2)?,
                    text_plain_decrypted: row.get(3)?,
                    text_html_decrypted: row.get(4)?,
                })
            },
        )
        .optional()?)
}

pub fn get_attachment(conn: &Connection, attachment_id: &str) -> CoreResult<Attachment> {
    let sql = format!("SELECT {ATTACHMENT_COLUMNS} FROM attachments WHERE id = ?1");
    conn.query_row(&sql, params![attachment_id], map_attachment)
        .optional()?
        .ok_or_else(|| CoreError::NotFound(format!("attachment {attachment_id}")))
}

/// MIME parts were inserted in source order. The display list is sorted independently.
pub(crate) fn attachments_in_mime_order(conn: &Connection, message_id: &str) -> CoreResult<Vec<Attachment>> {
    let sql = format!("SELECT {ATTACHMENT_COLUMNS} FROM attachments WHERE message_id = ?1 ORDER BY rowid");
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([message_id], map_attachment)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn list_attachments(conn: &Connection, message_id: &str) -> CoreResult<Vec<Attachment>> {
    let sql = format!(
        "SELECT {ATTACHMENT_COLUMNS} FROM attachments WHERE message_id = ?1 ORDER BY filename ASC, id ASC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![message_id], map_attachment)?;
    let mut items = Vec::new();
    for row in rows {
        items.push(row?);
    }
    Ok(items)
}

pub fn get_message_detail(conn: &Connection, message_id: &str) -> CoreResult<MessageDetail> {
    let header = get_message_header(conn, message_id)?;
    let body = get_message_body(conn, message_id)?;
    let attachments = list_attachments(conn, message_id)?;
    let options: Option<String> = conn.query_row(
        "SELECT draft_options FROM message_security WHERE message_id = ?1 AND draft_options IS NOT NULL",
        [message_id], |row| row.get(0),
    ).optional()?;
    Ok(MessageDetail {
        draft_protection: options.as_deref().map(serde_json::from_str).transpose()?,
        header,
        body,
        attachments,
    })
}

pub fn list_messages(
    conn: &Connection,
    folder_id: &str,
    filter: &MessageListFilter,
) -> CoreResult<Vec<MessageHeader>> {
    let limit = i64::try_from(if filter.limit == 0 { 100 } else { filter.limit })
        .map_err(|_| CoreError::InvalidInput("limit out of range".into()))?;
    let offset = i64::try_from(filter.offset)
        .map_err(|_| CoreError::InvalidInput("offset out of range".into()))?;

    let mut params = vec![SqlValue::Text(folder_id.to_owned())];
    let mut clauses = vec!["folder_id = ?1".to_owned()];

    if filter.unread_only {
        clauses.push("is_read = 0".to_owned());
    }
    if filter.flagged_only {
        clauses.push("is_flagged = 1".to_owned());
    }
    if filter.pinned_only {
        clauses.push("is_pinned = 1".to_owned());
    }
    if filter.with_attachments_only {
        clauses.push("has_attachments = 1".to_owned());
    }
    if !filter.include_snoozed {
        let now_ts = filter.now_ts.unwrap_or_else(now_unix_secs);
        let idx = params.len() + 1;
        clauses.push(format!(
            "(snoozed_until_ts IS NULL OR snoozed_until_ts <= ?{idx})"
        ));
        params.push(SqlValue::Integer(now_ts));
    }

    let limit_idx = params.len() + 1;
    params.push(SqlValue::Integer(limit));
    let offset_idx = params.len() + 1;
    params.push(SqlValue::Integer(offset));

    let sql = format!(
        "SELECT {MESSAGE_COLUMNS} FROM messages
         WHERE {}
         ORDER BY is_pinned DESC, date_ts DESC, id DESC
         LIMIT ?{limit_idx} OFFSET ?{offset_idx}",
        clauses.join(" AND ")
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(params.iter()), map_message_header)?;
    let mut messages = Vec::new();
    for row in rows {
        messages.push(row?);
    }
    Ok(messages)
}

pub fn count_messages(
    conn: &Connection,
    folder_id: &str,
    filter: &MessageListFilter,
) -> CoreResult<usize> {
    let mut params = vec![SqlValue::Text(folder_id.to_owned())];
    let mut clauses = vec!["folder_id = ?1".to_owned()];

    if filter.unread_only {
        clauses.push("is_read = 0".to_owned());
    }
    if filter.flagged_only {
        clauses.push("is_flagged = 1".to_owned());
    }
    if filter.pinned_only {
        clauses.push("is_pinned = 1".to_owned());
    }
    if filter.with_attachments_only {
        clauses.push("has_attachments = 1".to_owned());
    }
    if !filter.include_snoozed {
        let now_ts = filter.now_ts.unwrap_or_else(now_unix_secs);
        let idx = params.len() + 1;
        clauses.push(format!(
            "(snoozed_until_ts IS NULL OR snoozed_until_ts <= ?{idx})"
        ));
        params.push(SqlValue::Integer(now_ts));
    }

    let sql = format!(
        "SELECT COUNT(*) FROM messages WHERE {}",
        clauses.join(" AND ")
    );
    let count: i64 = conn.query_row(&sql, params_from_iter(params.iter()), |row| row.get(0))?;
    Ok(usize::try_from(count.max(0)).unwrap_or(0))
}

pub fn list_thread_messages(
    conn: &Connection,
    account_id: &str,
    thread_id: &str,
) -> CoreResult<Vec<MessageHeader>> {
    let sql = format!(
        "SELECT {MESSAGE_COLUMNS} FROM messages
         WHERE account_id = ?1 AND thread_id = ?2
         ORDER BY date_ts ASC, id ASC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![account_id, thread_id], map_message_header)?;
    let mut messages = Vec::new();
    for row in rows {
        messages.push(row?);
    }
    Ok(messages)
}

pub fn set_message_read(
    conn: &Connection,
    message_id: &str,
    is_read: bool,
) -> CoreResult<MessageHeader> {
    let folder_id: String = conn
        .query_row(
            "SELECT folder_id FROM messages WHERE id = ?1",
            params![message_id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or_else(|| CoreError::NotFound(format!("message {message_id}")))?;

    conn.execute(
        "UPDATE messages SET is_read = ?2 WHERE id = ?1",
        params![message_id, i64::from(is_read)],
    )?;
    recalculate_unread_count(conn, &folder_id)?;
    get_message_header(conn, message_id)
}

pub fn set_message_flagged(
    conn: &Connection,
    message_id: &str,
    is_flagged: bool,
) -> CoreResult<MessageHeader> {
    let affected = conn.execute(
        "UPDATE messages SET is_flagged = ?2 WHERE id = ?1",
        params![message_id, i64::from(is_flagged)],
    )?;
    if affected == 0 {
        return Err(CoreError::NotFound(format!("message {message_id}")));
    }
    get_message_header(conn, message_id)
}

pub fn set_message_pinned(
    conn: &Connection,
    message_id: &str,
    is_pinned: bool,
) -> CoreResult<MessageHeader> {
    let affected = conn.execute(
        "UPDATE messages SET is_pinned = ?2 WHERE id = ?1",
        params![message_id, i64::from(is_pinned)],
    )?;
    if affected == 0 {
        return Err(CoreError::NotFound(format!("message {message_id}")));
    }
    get_message_header(conn, message_id)
}

pub fn set_message_snoozed(
    conn: &Connection,
    message_id: &str,
    snoozed_until_ts: Option<i64>,
) -> CoreResult<MessageHeader> {
    let affected = conn.execute(
        "UPDATE messages SET snoozed_until_ts = ?2 WHERE id = ?1",
        params![message_id, snoozed_until_ts],
    )?;
    if affected == 0 {
        return Err(CoreError::NotFound(format!("message {message_id}")));
    }
    get_message_header(conn, message_id)
}

/// Clears `snoozed_until_ts` for all messages whose snooze timer has elapsed and returns them.
pub fn unsnooze_due_messages(conn: &Connection, now_ts: i64) -> CoreResult<Vec<MessageHeader>> {
    let sql = format!(
        "SELECT {MESSAGE_COLUMNS} FROM messages
         WHERE snoozed_until_ts IS NOT NULL AND snoozed_until_ts <= ?1
         ORDER BY snoozed_until_ts ASC, id ASC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![now_ts], map_message_header)?;
    let mut due = Vec::new();
    for row in rows {
        let mut header = row?;
        header.snoozed_until_ts = None;
        due.push(header);
    }

    if !due.is_empty() {
        conn.execute(
            "UPDATE messages SET snoozed_until_ts = NULL
             WHERE snoozed_until_ts IS NOT NULL AND snoozed_until_ts <= ?1",
            params![now_ts],
        )?;
    }
    Ok(due)
}

/// Bind the new server UID to the optimistic local row. Drafts never participate.
/// Returns the local `is_read` state when a row was reconciled.
pub(crate) fn reconcile_move(conn: &Connection, message: &UpsertMessage) -> CoreResult<Option<bool>> {
    let Some(uid) = message.remote_uid else { return Ok(None) };
    let local_is_read: Option<i64> = conn
        .query_row(
            "UPDATE messages SET remote_uid = ?1, awaiting_move = 0
             WHERE id = (SELECT id FROM messages WHERE folder_id = ?2 AND awaiting_move = 1
                         AND remote_uid IS NULL AND message_id_header IS ?3 AND from_addr = ?4
                         AND subject = ?5 AND raw_size = ?6 AND (?3 IS NOT NULL OR snippet = ?7)
                         ORDER BY rowid LIMIT 1)
               AND NOT EXISTS (SELECT 1 FROM messages WHERE folder_id = ?2 AND remote_uid = ?1)
             RETURNING is_read",
            params![uid, message.folder_id, message.message_id_header, message.from_addr,
                    message.subject, message.raw_size, message.snippet],
            |row| row.get(0),
        )
        .optional()?;
    Ok(local_is_read.map(|v| v != 0))
}

/// Binds the newly APPENDed server UID (and target folder_id) onto a locally saved draft row
/// matching its `<draft-...>` Message-ID header, preventing duplicate draft rows on sync.
pub(crate) fn reconcile_synced_draft(conn: &Connection, message: &UpsertMessage) -> CoreResult<bool> {
    let (Some(uid), Some(msg_id)) = (message.remote_uid, message.message_id_header.as_deref()) else {
        return Ok(false);
    };
    if !msg_id.starts_with("<draft-") {
        return Ok(false);
    }
    let changed = conn.execute(
        "UPDATE messages SET folder_id = ?1, remote_uid = ?2
         WHERE id = (
             SELECT id FROM messages
             WHERE account_id = ?3
               AND remote_uid IS NULL
               AND message_id_header = ?4
             ORDER BY rowid LIMIT 1
         )
         AND NOT EXISTS (SELECT 1 FROM messages WHERE folder_id = ?1 AND remote_uid = ?2)",
        params![message.folder_id, uid, message.account_id, msg_id],
    )?;
    Ok(changed != 0)
}

pub fn move_message_to_folder(
    conn: &Connection,
    message_id: &str,
    target_folder_id: &str,
    new_remote_uid: Option<i64>,
) -> CoreResult<MessageHeader> {
    let source_folder_id: String = conn
        .query_row(
            "SELECT folder_id FROM messages WHERE id = ?1",
            params![message_id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or_else(|| CoreError::NotFound(format!("message {message_id}")))?;

    if source_folder_id == target_folder_id {
        return get_message_header(conn, message_id);
    }
    conn.execute(
        "UPDATE messages SET folder_id = ?2, remote_uid = ?3,
         awaiting_move = (remote_uid IS NOT NULL AND ?3 IS NULL) WHERE id = ?1",
        params![message_id, target_folder_id, new_remote_uid],
    )?;

    recalculate_unread_count(conn, &source_folder_id)?;
    recalculate_unread_count(conn, target_folder_id)?;

    get_message_header(conn, message_id)
}

pub fn set_attachment_downloaded(
    conn: &Connection,
    attachment_id: &str,
    local_path: &str,
) -> CoreResult<Attachment> {
    let affected = conn.execute(
        "UPDATE attachments SET local_path = ?2, is_downloaded = 1 WHERE id = ?1",
        params![attachment_id, local_path],
    )?;
    if affected == 0 {
        return Err(CoreError::NotFound(format!("attachment {attachment_id}")));
    }
    let sql = format!("SELECT {ATTACHMENT_COLUMNS} FROM attachments WHERE id = ?1");
    conn.query_row(&sql, params![attachment_id], map_attachment)
        .optional()?
        .ok_or_else(|| CoreError::NotFound(format!("attachment {attachment_id}")))
}

pub fn delete_message(conn: &Connection, message_id: &str) -> CoreResult<()> {
    let folder_id: Option<String> = conn
        .query_row(
            "SELECT folder_id FROM messages WHERE id = ?1",
            params![message_id],
            |row| row.get(0),
        )
        .optional()?;

    let Some(folder_id) = folder_id else {
        return Err(CoreError::NotFound(format!("message {message_id}")));
    };

    conn.execute("DELETE FROM messages WHERE id = ?1", params![message_id])?;
    recalculate_unread_count(conn, &folder_id)?;
    Ok(())
}
