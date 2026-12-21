use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::core::db::now_unix_secs;
use crate::core::error::{CoreError, CoreResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Todo,
    InProgress,
    Done,
}

impl TaskStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Todo => "todo",
            Self::InProgress => "in_progress",
            Self::Done => "done",
        }
    }

    pub fn parse_str(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "in_progress" => Self::InProgress,
            "done" => Self::Done,
            _ => Self::Todo,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskPriority {
    Low,
    Normal,
    High,
}

impl TaskPriority {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Normal => "normal",
            Self::High => "high",
        }
    }

    pub fn parse_str(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "low" => Self::Low,
            "high" => Self::High,
            _ => Self::Normal,
        }
    }
}

/// Local task item optionally linked to a source email (SPEC.md §12).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskItem {
    pub id: String,
    pub account_id: Option<String>,
    pub title: String,
    pub description: String,
    pub status: TaskStatus,
    pub priority: TaskPriority,
    pub due_ts: Option<i64>,
    pub source_message_id: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveTaskRequest {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub account_id: Option<String>,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub status: Option<TaskStatus>,
    #[serde(default)]
    pub priority: Option<TaskPriority>,
    #[serde(default)]
    pub due_ts: Option<i64>,
    #[serde(default)]
    pub source_message_id: Option<String>,
}

/// Local sticky/workspace note (SPEC.md §12).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteItem {
    pub id: String,
    pub account_id: Option<String>,
    pub title: String,
    pub content: String,
    pub color: String,
    pub is_pinned: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveNoteRequest {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub account_id: Option<String>,
    pub title: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub is_pinned: bool,
}

fn map_task(row: &rusqlite::Row<'_>) -> rusqlite::Result<TaskItem> {
    let status_raw: String = row.get(4)?;
    let priority_raw: String = row.get(5)?;
    Ok(TaskItem {
        id: row.get(0)?,
        account_id: row.get(1)?,
        title: row.get(2)?,
        description: row.get(3)?,
        status: TaskStatus::parse_str(&status_raw),
        priority: TaskPriority::parse_str(&priority_raw),
        due_ts: row.get(6)?,
        source_message_id: row.get(7)?,
        created_at: row.get(8)?,
        updated_at: row.get(9)?,
    })
}

fn map_note(row: &rusqlite::Row<'_>) -> rusqlite::Result<NoteItem> {
    Ok(NoteItem {
        id: row.get(0)?,
        account_id: row.get(1)?,
        title: row.get(2)?,
        content: row.get(3)?,
        color: row.get(4)?,
        is_pinned: row.get::<_, i64>(5)? != 0,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
    })
}

pub fn list_tasks(conn: &Connection, account_id: Option<&str>) -> CoreResult<Vec<TaskItem>> {
    let mut items = Vec::new();
    if let Some(acc_id) = account_id.map(str::trim).filter(|s| !s.is_empty()) {
        let mut stmt = conn.prepare(
            "SELECT id, account_id, title, description, status, priority, due_ts, source_message_id, created_at, updated_at
             FROM tasks
             WHERE account_id IS NULL OR account_id = ?1
             ORDER BY CASE status WHEN 'done' THEN 1 ELSE 0 END ASC,
                      CASE priority WHEN 'high' THEN 0 WHEN 'normal' THEN 1 ELSE 2 END ASC,
                      COALESCE(due_ts, 9223372036854775807) ASC,
                      created_at DESC",
        )?;
        let rows = stmt.query_map(params![acc_id], map_task)?;
        for row in rows {
            items.push(row?);
        }
    } else {
        let mut stmt = conn.prepare(
            "SELECT id, account_id, title, description, status, priority, due_ts, source_message_id, created_at, updated_at
             FROM tasks
             ORDER BY CASE status WHEN 'done' THEN 1 ELSE 0 END ASC,
                      CASE priority WHEN 'high' THEN 0 WHEN 'normal' THEN 1 ELSE 2 END ASC,
                      COALESCE(due_ts, 9223372036854775807) ASC,
                      created_at DESC",
        )?;
        let rows = stmt.query_map([], map_task)?;
        for row in rows {
            items.push(row?);
        }
    }
    Ok(items)
}

pub fn get_task(conn: &Connection, id: &str) -> CoreResult<Option<TaskItem>> {
    let item = conn
        .query_row(
            "SELECT id, account_id, title, description, status, priority, due_ts, source_message_id, created_at, updated_at
             FROM tasks
             WHERE id = ?1",
            params![id],
            map_task,
        )
        .optional()?;
    Ok(item)
}

pub fn upsert_task(conn: &Connection, req: &SaveTaskRequest) -> CoreResult<TaskItem> {
    let title = req.title.trim();
    if title.is_empty() {
        return Err(CoreError::InvalidInput("task title cannot be empty".into()));
    }
    let now = now_unix_secs();
    let status = req.status.unwrap_or(TaskStatus::Todo);
    let priority = req.priority.unwrap_or(TaskPriority::Normal);

    if let Some(id) = req
        .id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(prev) = get_task(conn, id)? {
            conn.execute(
                "UPDATE tasks
                 SET account_id = ?1, title = ?2, description = ?3, status = ?4,
                     priority = ?5, due_ts = ?6, source_message_id = COALESCE(?7, source_message_id),
                     updated_at = ?8
                 WHERE id = ?9",
                params![
                    req.account_id,
                    title,
                    req.description.trim(),
                    status.as_str(),
                    priority.as_str(),
                    req.due_ts,
                    req.source_message_id,
                    now,
                    prev.id,
                ],
            )?;
            return get_task(conn, &prev.id)?
                .ok_or_else(|| CoreError::NotFound(format!("task {}", prev.id)));
        }
    }

    let id = Uuid::new_v4().to_string();
    conn.execute(
        "INSERT INTO tasks
         (id, account_id, title, description, status, priority, due_ts, source_message_id, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            id,
            req.account_id,
            title,
            req.description.trim(),
            status.as_str(),
            priority.as_str(),
            req.due_ts,
            req.source_message_id,
            now,
            now,
        ],
    )?;
    get_task(conn, &id)?.ok_or_else(|| CoreError::NotFound(format!("task {id}")))
}

pub fn set_task_status(conn: &Connection, id: &str, status: TaskStatus) -> CoreResult<TaskItem> {
    let now = now_unix_secs();
    let affected = conn.execute(
        "UPDATE tasks SET status = ?1, updated_at = ?2 WHERE id = ?3",
        params![status.as_str(), now, id],
    )?;
    if affected == 0 {
        return Err(CoreError::NotFound(format!("task {id}")));
    }
    get_task(conn, id)?.ok_or_else(|| CoreError::NotFound(format!("task {id}")))
}

pub fn delete_task(conn: &Connection, id: &str) -> CoreResult<bool> {
    let affected = conn.execute("DELETE FROM tasks WHERE id = ?1", params![id])?;
    Ok(affected > 0)
}

pub fn list_notes(
    conn: &Connection,
    account_id: Option<&str>,
    query: Option<&str>,
) -> CoreResult<Vec<NoteItem>> {
    let mut raw_items = Vec::new();
    if let Some(acc_id) = account_id.map(str::trim).filter(|s| !s.is_empty()) {
        let mut stmt = conn.prepare(
            "SELECT id, account_id, title, content, color, is_pinned, created_at, updated_at
             FROM notes
             WHERE account_id IS NULL OR account_id = ?1
             ORDER BY is_pinned DESC, updated_at DESC",
        )?;
        let rows = stmt.query_map(params![acc_id], map_note)?;
        for row in rows {
            raw_items.push(row?);
        }
    } else {
        let mut stmt = conn.prepare(
            "SELECT id, account_id, title, content, color, is_pinned, created_at, updated_at
             FROM notes
             ORDER BY is_pinned DESC, updated_at DESC",
        )?;
        let rows = stmt.query_map([], map_note)?;
        for row in rows {
            raw_items.push(row?);
        }
    }

    let q_lower = query
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase);
    if let Some(q) = q_lower {
        raw_items.retain(|n| {
            n.title.to_lowercase().contains(&q) || n.content.to_lowercase().contains(&q)
        });
    }
    Ok(raw_items)
}

pub fn get_note(conn: &Connection, id: &str) -> CoreResult<Option<NoteItem>> {
    let item = conn
        .query_row(
            "SELECT id, account_id, title, content, color, is_pinned, created_at, updated_at
             FROM notes
             WHERE id = ?1",
            params![id],
            map_note,
        )
        .optional()?;
    Ok(item)
}

pub fn upsert_note(conn: &Connection, req: &SaveNoteRequest) -> CoreResult<NoteItem> {
    let title = req.title.trim();
    if title.is_empty() {
        return Err(CoreError::InvalidInput("note title cannot be empty".into()));
    }
    let color = req
        .color
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("#334155")
        .to_owned();
    let now = now_unix_secs();

    if let Some(id) = req
        .id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(prev) = get_note(conn, id)? {
            conn.execute(
                "UPDATE notes
                 SET account_id = ?1, title = ?2, content = ?3, color = ?4, is_pinned = ?5, updated_at = ?6
                 WHERE id = ?7",
                params![
                    req.account_id,
                    title,
                    req.content,
                    color,
                    i64::from(req.is_pinned),
                    now,
                    prev.id,
                ],
            )?;
            return get_note(conn, &prev.id)?
                .ok_or_else(|| CoreError::NotFound(format!("note {}", prev.id)));
        }
    }

    let id = Uuid::new_v4().to_string();
    conn.execute(
        "INSERT INTO notes (id, account_id, title, content, color, is_pinned, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            id,
            req.account_id,
            title,
            req.content,
            color,
            i64::from(req.is_pinned),
            now,
            now,
        ],
    )?;
    get_note(conn, &id)?.ok_or_else(|| CoreError::NotFound(format!("note {id}")))
}

pub fn delete_note(conn: &Connection, id: &str) -> CoreResult<bool> {
    let affected = conn.execute("DELETE FROM notes WHERE id = ?1", params![id])?;
    Ok(affected > 0)
}

/// Thread watched for incoming replies with priority desktop notifications (SPEC.md §12).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchedThread {
    pub thread_id: String,
    pub account_id: String,
    pub subject: String,
    pub created_at: i64,
}

pub fn set_thread_watched(
    conn: &Connection,
    account_id: &str,
    thread_id: &str,
    subject: &str,
    watched: bool,
) -> CoreResult<bool> {
    let tid = thread_id.trim();
    if tid.is_empty() {
        return Err(CoreError::InvalidInput("thread_id cannot be empty".into()));
    }
    if watched {
        let now = now_unix_secs();
        conn.execute(
            "INSERT INTO watched_threads (thread_id, account_id, subject, created_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(thread_id) DO UPDATE SET subject = excluded.subject",
            params![tid, account_id, subject.trim(), now],
        )?;
        Ok(true)
    } else {
        conn.execute("DELETE FROM watched_threads WHERE thread_id = ?1", params![tid])?;
        Ok(false)
    }
}

pub fn list_watched_threads(
    conn: &Connection,
    account_id: Option<&str>,
) -> CoreResult<Vec<WatchedThread>> {
    let mut items = Vec::new();
    if let Some(acc_id) = account_id.map(str::trim).filter(|s| !s.is_empty()) {
        let mut stmt = conn.prepare(
            "SELECT thread_id, account_id, subject, created_at
             FROM watched_threads
             WHERE account_id = ?1
             ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map(params![acc_id], |r| {
            Ok(WatchedThread {
                thread_id: r.get(0)?,
                account_id: r.get(1)?,
                subject: r.get(2)?,
                created_at: r.get(3)?,
            })
        })?;
        for row in rows {
            items.push(row?);
        }
    } else {
        let mut stmt = conn.prepare(
            "SELECT thread_id, account_id, subject, created_at
             FROM watched_threads
             ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(WatchedThread {
                thread_id: r.get(0)?,
                account_id: r.get(1)?,
                subject: r.get(2)?,
                created_at: r.get(3)?,
            })
        })?;
        for row in rows {
            items.push(row?);
        }
    }
    Ok(items)
}

/// Returns the set of `message_id`s whose `thread_id` is currently watched for replies.
pub fn find_watched_message_ids(
    conn: &Connection,
    account_id: &str,
    message_ids: &[String],
) -> CoreResult<std::collections::HashSet<String>> {
    let mut watched_ids = std::collections::HashSet::new();
    if message_ids.is_empty() {
        return Ok(watched_ids);
    }
    let mut stmt = conn.prepare(
        "SELECT m.id
         FROM messages m
         INNER JOIN watched_threads w ON w.thread_id = m.thread_id AND w.account_id = m.account_id
         WHERE m.account_id = ?1 AND m.id = ?2",
    )?;
    for mid in message_ids {
        let found: Option<String> = stmt.query_row(params![account_id, mid], |r| r.get(0)).optional()?;
        if let Some(id) = found {
            watched_ids.insert(id);
        }
    }
    Ok(watched_ids)
}
