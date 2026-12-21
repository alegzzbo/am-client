use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::core::db::now_unix_secs;
use crate::core::error::{CoreError, CoreResult};

/// Persisted Saved Search / Smart Folder (SPEC.md §9).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedSearch {
    pub id: String,
    pub name: String,
    pub account_id: Option<String>,
    pub query: String,
    pub created_at: i64,
}

/// Input DTO for creating a Saved Search.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewSavedSearch {
    pub name: String,
    #[serde(default)]
    pub account_id: Option<String>,
    pub query: String,
}

/// Tag summary including how many messages currently carry this tag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagSummary {
    pub id: String,
    pub name: String,
    pub color: String,
    pub message_count: i64,
}

pub fn create_saved_search(conn: &Connection, input: &NewSavedSearch) -> CoreResult<SavedSearch> {
    let name = input.name.trim();
    let query = input.query.trim();
    if name.is_empty() {
        return Err(CoreError::InvalidInput(
            "saved search name cannot be empty".into(),
        ));
    }
    if query.is_empty() {
        return Err(CoreError::InvalidInput(
            "saved search query cannot be empty".into(),
        ));
    }

    let id = Uuid::new_v4().to_string();
    let created_at = now_unix_secs();

    conn.execute(
        "INSERT INTO saved_searches (id, name, account_id, query, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![id, name, input.account_id, query, created_at],
    )?;

    get_saved_search(conn, &id)
}

pub fn get_saved_search(conn: &Connection, id: &str) -> CoreResult<SavedSearch> {
    conn.query_row(
        "SELECT id, name, account_id, query, created_at FROM saved_searches WHERE id = ?1",
        params![id],
        |row| {
            Ok(SavedSearch {
                id: row.get(0)?,
                name: row.get(1)?,
                account_id: row.get(2)?,
                query: row.get(3)?,
                created_at: row.get(4)?,
            })
        },
    )
    .optional()?
    .ok_or_else(|| CoreError::NotFound(format!("saved_search {id}")))
}

pub fn list_saved_searches(
    conn: &Connection,
    account_id: Option<&str>,
) -> CoreResult<Vec<SavedSearch>> {
    let mut items = Vec::new();
    match account_id {
        Some(acc_id) => {
            let mut stmt = conn.prepare(
                "SELECT id, name, account_id, query, created_at
                 FROM saved_searches
                 WHERE account_id IS NULL OR account_id = ?1
                 ORDER BY name COLLATE NOCASE ASC, created_at ASC",
            )?;
            let rows = stmt.query_map(params![acc_id], |row| {
                Ok(SavedSearch {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    account_id: row.get(2)?,
                    query: row.get(3)?,
                    created_at: row.get(4)?,
                })
            })?;
            for row in rows {
                items.push(row?);
            }
        }
        None => {
            let mut stmt = conn.prepare(
                "SELECT id, name, account_id, query, created_at
                 FROM saved_searches
                 ORDER BY name COLLATE NOCASE ASC, created_at ASC",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok(SavedSearch {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    account_id: row.get(2)?,
                    query: row.get(3)?,
                    created_at: row.get(4)?,
                })
            })?;
            for row in rows {
                items.push(row?);
            }
        }
    }
    Ok(items)
}

pub fn delete_saved_search(conn: &Connection, id: &str) -> CoreResult<()> {
    let affected = conn.execute("DELETE FROM saved_searches WHERE id = ?1", params![id])?;
    if affected == 0 {
        return Err(CoreError::NotFound(format!("saved_search {id}")));
    }
    Ok(())
}

/// Lists all tags with message counts (scoped to `account_id` if provided).
pub fn list_tags(conn: &Connection, account_id: Option<&str>) -> CoreResult<Vec<TagSummary>> {
    let mut tags = Vec::new();
    match account_id {
        Some(acc_id) => {
            let mut stmt = conn.prepare(
                "SELECT t.id, t.name, t.color,
                        COUNT(m.id) AS msg_count
                 FROM tags t
                 LEFT JOIN message_tags mt ON mt.tag_id = t.id
                 LEFT JOIN messages m ON m.id = mt.message_id AND m.account_id = ?1
                 GROUP BY t.id, t.name, t.color
                 ORDER BY t.name COLLATE NOCASE ASC",
            )?;
            let rows = stmt.query_map(params![acc_id], |row| {
                Ok(TagSummary {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    color: row.get(2)?,
                    message_count: row.get(3)?,
                })
            })?;
            for row in rows {
                tags.push(row?);
            }
        }
        None => {
            let mut stmt = conn.prepare(
                "SELECT t.id, t.name, t.color,
                        COUNT(mt.message_id) AS msg_count
                 FROM tags t
                 LEFT JOIN message_tags mt ON mt.tag_id = t.id
                 GROUP BY t.id, t.name, t.color
                 ORDER BY t.name COLLATE NOCASE ASC",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok(TagSummary {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    color: row.get(2)?,
                    message_count: row.get(3)?,
                })
            })?;
            for row in rows {
                tags.push(row?);
            }
        }
    }
    Ok(tags)
}

pub fn create_tag(conn: &Connection, name: &str, color: Option<&str>) -> CoreResult<TagSummary> {
    let clean_name = name.trim();
    if clean_name.is_empty() {
        return Err(CoreError::InvalidInput("tag name cannot be empty".into()));
    }
    let clean_color = color
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("#3b82f6");
    let id = Uuid::new_v4().to_string();

    conn.execute(
        "INSERT INTO tags (id, name, color) VALUES (?1, ?2, ?3)
         ON CONFLICT(name) DO UPDATE SET color = excluded.color",
        params![id, clean_name, clean_color],
    )?;

    conn.query_row(
        "SELECT t.id, t.name, t.color, COUNT(mt.message_id)
         FROM tags t
         LEFT JOIN message_tags mt ON mt.tag_id = t.id
         WHERE t.name = ?1
         GROUP BY t.id, t.name, t.color",
        params![clean_name],
        |row| {
            Ok(TagSummary {
                id: row.get(0)?,
                name: row.get(1)?,
                color: row.get(2)?,
                message_count: row.get(3)?,
            })
        },
    )
    .map_err(Into::into)
}

pub fn delete_tag(conn: &Connection, tag_id: &str) -> CoreResult<()> {
    let affected = conn.execute("DELETE FROM tags WHERE id = ?1", params![tag_id])?;
    if affected == 0 {
        return Err(CoreError::NotFound(format!("tag {tag_id}")));
    }
    Ok(())
}

pub fn remove_tag_from_message(
    conn: &Connection,
    message_id: &str,
    tag_id: &str,
) -> CoreResult<()> {
    conn.execute(
        "DELETE FROM message_tags WHERE message_id = ?1 AND tag_id = ?2",
        params![message_id, tag_id],
    )?;
    Ok(())
}
