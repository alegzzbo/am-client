use std::str::FromStr;

use rusqlite::{params, Connection, OptionalExtension, Row};
use uuid::Uuid;

use crate::core::db::models::{NewSyncQueueItem, SyncQueueItem, SyncStatus};
use crate::core::db::now_unix_secs;
use crate::core::error::{CoreError, CoreResult};

const SYNC_QUEUE_COLUMNS: &str =
    "id, account_id, action_type, payload_json, status, retry_count, last_error, next_retry_at, created_at";

fn map_sync_item(row: &Row<'_>) -> rusqlite::Result<SyncQueueItem> {
    let status_raw: String = row.get(4)?;
    let status = SyncStatus::from_str(&status_raw).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Text, Box::new(err))
    })?;

    Ok(SyncQueueItem {
        id: row.get(0)?,
        account_id: row.get(1)?,
        action_type: row.get(2)?,
        payload_json: row.get(3)?,
        status,
        retry_count: row.get(5)?,
        last_error: row.get(6)?,
        next_retry_at: row.get(7)?,
        created_at: row.get(8)?,
    })
}

pub fn enqueue_sync_action(
    conn: &Connection,
    input: &NewSyncQueueItem,
) -> CoreResult<SyncQueueItem> {
    if input.action_type.trim().is_empty() {
        return Err(CoreError::InvalidInput(
            "action_type cannot be empty".into(),
        ));
    }

    let id = input
        .id
        .clone()
        .unwrap_or_else(|| Uuid::new_v4().to_string());
    let created_at = input.created_at.unwrap_or_else(now_unix_secs);

    conn.execute(
        "INSERT INTO sync_queue (id, account_id, action_type, payload_json, status, retry_count, last_error, next_retry_at, created_at)
         VALUES (?1, ?2, ?3, ?4, 'pending', 0, NULL, ?5, ?6)",
        params![
            id,
            input.account_id,
            input.action_type.trim(),
            input.payload_json,
            input.next_retry_at,
            created_at,
        ],
    )?;

    get_sync_item(conn, &id)
}

pub fn get_sync_item(conn: &Connection, id: &str) -> CoreResult<SyncQueueItem> {
    let sql = format!("SELECT {SYNC_QUEUE_COLUMNS} FROM sync_queue WHERE id = ?1");
    conn.query_row(&sql, params![id], map_sync_item)
        .optional()?
        .ok_or_else(|| CoreError::NotFound(format!("sync_queue item {id}")))
}

/// End only the first, automatic undo delay. Keep scheduled mail and retry backoff intact.
pub fn release_undo_sends(conn: &Connection, account_id: &str, now_ts: i64) -> CoreResult<Vec<String>> {
    let mut stmt = conn.prepare(
        "UPDATE sync_queue SET next_retry_at = NULL
         WHERE account_id = ?1 AND status = 'pending' AND action_type = 'send_email'
           AND retry_count = 0 AND next_retry_at > ?2
           AND json_extract(payload_json, '$.undo_send') = 1
         RETURNING id",
    )?;
    let ids = stmt.query_map(params![account_id, now_ts], |row| row.get(0))?;
    Ok(ids.collect::<rusqlite::Result<Vec<String>>>()?)
}

pub fn fetch_ready_sync_items(
    conn: &Connection,
    account_id: &str,
    now_ts: i64,
    limit: usize,
) -> CoreResult<Vec<SyncQueueItem>> {
    let limit_i64 = i64::try_from(if limit == 0 { 50 } else { limit })
        .map_err(|_| CoreError::InvalidInput("limit out of range".into()))?;
    let sql = format!(
        "SELECT {SYNC_QUEUE_COLUMNS}
         FROM sync_queue
         WHERE account_id = ?1
           AND status = 'pending'
           AND (next_retry_at IS NULL OR next_retry_at <= ?2)
         ORDER BY (action_type = 'send_email') DESC, created_at ASC, rowid ASC
         LIMIT ?3"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![account_id, now_ts, limit_i64], map_sync_item)?;
    let mut items = Vec::new();
    for row in rows {
        items.push(row?);
    }
    Ok(items)
}

/// Claim only a pending item in its original retry window. Another worker may have
/// sent, deferred or cancelled it since we read the ready list.
pub fn try_claim(conn: &Connection, id: &str, now_ts: i64, retry_count: i64) -> CoreResult<bool> {
    let updated = conn.execute(
        "UPDATE sync_queue SET status = 'in_progress'
         WHERE id = ?1 AND status = 'pending' AND retry_count = ?2
           AND (next_retry_at IS NULL OR next_retry_at <= ?3)",
        params![id, retry_count, now_ts],
    )?;
    Ok(updated == 1)
}

pub fn mark_in_progress(conn: &Connection, id: &str) -> CoreResult<SyncQueueItem> {
    let affected = conn.execute(
        "UPDATE sync_queue SET status = 'in_progress' WHERE id = ?1",
        params![id],
    )?;
    if affected == 0 {
        return Err(CoreError::NotFound(format!("sync_queue item {id}")));
    }
    get_sync_item(conn, id)
}

pub fn mark_completed(conn: &Connection, id: &str) -> CoreResult<SyncQueueItem> {
    let affected = conn.execute(
        "UPDATE sync_queue SET status = 'completed', last_error = NULL WHERE id = ?1",
        params![id],
    )?;
    if affected == 0 {
        return Err(CoreError::NotFound(format!("sync_queue item {id}")));
    }
    get_sync_item(conn, id)
}

pub fn mark_retry_or_failed(
    conn: &Connection,
    id: &str,
    error_message: &str,
    next_retry_at: Option<i64>,
    max_retries: i64,
) -> CoreResult<SyncQueueItem> {
    let current = get_sync_item(conn, id)?;
    let next_count = current.retry_count + 1;
    let next_status = if next_count >= max_retries {
        SyncStatus::Failed
    } else {
        SyncStatus::Pending
    };

    conn.execute(
        "UPDATE sync_queue
         SET status = ?2, retry_count = ?3, last_error = ?4, next_retry_at = ?5
         WHERE id = ?1",
        params![
            id,
            next_status.as_str(),
            next_count,
            error_message,
            next_retry_at,
        ],
    )?;

    get_sync_item(conn, id)
}

/// Status only. Reading the queue for the sidebar must not load serialized mail
/// and attachments from the last 100 operations on every progress update.
pub fn list_sync_items(
    conn: &Connection,
    account_id: &str,
    limit: usize,
) -> CoreResult<Vec<SyncQueueItem>> {
    let limit_i64 = i64::try_from(if limit == 0 { 100 } else { limit })
        .map_err(|_| CoreError::InvalidInput("limit out of range".into()))?;
    let mut stmt = conn.prepare(
        "SELECT id, account_id, action_type, '{}' AS payload_json, status, retry_count,
                last_error, next_retry_at, created_at
         FROM sync_queue WHERE account_id = ?1
         ORDER BY created_at DESC, rowid DESC LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![account_id, limit_i64], map_sync_item)?;
    let mut items = Vec::new();
    for row in rows {
        items.push(row?);
    }
    Ok(items)
}

pub fn purge_completed(conn: &Connection, account_id: &str) -> CoreResult<usize> {
    let deleted = conn.execute(
        "DELETE FROM sync_queue WHERE account_id = ?1 AND status = 'completed'",
        params![account_id],
    )?;
    Ok(deleted)
}

/// Atomically cancels a queued action if it is still `pending` (used for Undo Send, SPEC.md §11).
/// Returns `Ok(true)` if the item was cancelled before transmission, or `Ok(false)` if it was
/// already picked up, sent, or removed.
pub fn cancel_pending_sync_item(conn: &Connection, id: &str) -> CoreResult<bool> {
    let deleted = conn.execute(
        "DELETE FROM sync_queue WHERE id = ?1 AND status = 'pending'",
        params![id],
    )?;
    Ok(deleted > 0)
}

/// Removes superseded pending `sync_draft` items for `draft_message_id` and returns all
/// `Message-ID` headers they tracked so any already-uploaded revisions can still be cleaned up.
pub fn supersede_pending_draft_syncs(
    conn: &Connection,
    account_id: &str,
    draft_message_id: &str,
) -> CoreResult<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT payload_json
         FROM sync_queue
         WHERE account_id = ?1
           AND status = 'pending'
           AND action_type = 'sync_draft'
           AND json_extract(payload_json, '$.draft_message_id') = ?2",
    )?;
    let rows = stmt.query_map(params![account_id, draft_message_id], |row| {
        row.get::<_, String>(0)
    })?;

    #[derive(serde::Deserialize)]
    struct DraftIds {
        #[serde(default)]
        expected_message_id_header: Option<String>,
        #[serde(default)]
        superseded_message_ids: Vec<String>,
    }

    let mut collected = Vec::new();
    for row in rows {
        let json = row?;
        if let Ok(parsed) = serde_json::from_str::<DraftIds>(&json) {
            if let Some(expected) = parsed
                .expected_message_id_header
                .filter(|s| !s.trim().is_empty())
            {
                if !collected.contains(&expected) {
                    collected.push(expected);
                }
            }
            for prev in parsed.superseded_message_ids {
                if !prev.trim().is_empty() && !collected.contains(&prev) {
                    collected.push(prev);
                }
            }
        }
    }
    drop(stmt);

    conn.execute(
        "DELETE FROM sync_queue
         WHERE account_id = ?1
           AND status = 'pending'
           AND action_type = 'sync_draft'
           AND json_extract(payload_json, '$.draft_message_id') = ?2",
        params![account_id, draft_message_id],
    )?;

    Ok(collected)
}

/// Removes superseded pending `set_read` items for the same `(account_id, folder_remote, remote_uid)`.
pub fn supersede_pending_set_read(
    conn: &Connection,
    account_id: &str,
    folder_remote: &str,
    remote_uid: u32,
) -> CoreResult<usize> {
    let deleted = conn.execute(
        "DELETE FROM sync_queue
         WHERE account_id = ?1
           AND status = 'pending'
           AND action_type = 'set_read'
           AND json_extract(payload_json, '$.folder_remote') = ?2
           AND json_extract(payload_json, '$.remote_uid') = ?3",
        params![account_id, folder_remote, remote_uid],
    )?;
    Ok(deleted)
}

/// Summary of `in_progress` queue entries recovered during application startup.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InterruptedQueueRecovery {
    pub requeued_actions: usize,
    pub failed_sends: usize,
}

/// Counts outgoing `send_email` items that are currently transmitting or due within `due_before_ts`.
pub fn count_active_outgoing_emails(conn: &Connection, due_before_ts: i64) -> CoreResult<usize> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sync_queue
         WHERE action_type = 'send_email'
           AND (
             status = 'in_progress'
             OR (status = 'pending' AND (next_retry_at IS NULL OR next_retry_at <= ?1))
           )",
        params![due_before_ts],
        |row| row.get(0),
    )?;
    Ok(usize::try_from(count.max(0)).unwrap_or(0))
}

/// Recovers queue entries left in `in_progress` by an unexpected shutdown or restart.
/// Interrupted `send_email` rows are marked `failed` (never auto-retried blindly to avoid duplicates),
/// while idempotent actions are returned to `pending`.
pub fn recover_interrupted_sync_items(conn: &Connection) -> CoreResult<InterruptedQueueRecovery> {
    let failed_sends = conn.execute(
        "UPDATE sync_queue
         SET status = 'failed',
             last_error = ?1,
             next_retry_at = NULL
         WHERE status = 'in_progress'
           AND action_type = 'send_email'",
        params![
            "Отправка письма была прервана при перезапуске приложения. Проверьте папку «Отправленные» перед повторной отправкой."
        ],
    )?;
    let requeued_actions = conn.execute(
        "UPDATE sync_queue
         SET status = 'pending',
             next_retry_at = NULL
         WHERE status = 'in_progress'
           AND action_type <> 'send_email'",
        [],
    )?;
    Ok(InterruptedQueueRecovery {
        requeued_actions,
        failed_sends,
    })
}
