use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::core::db::now_unix_secs;
use crate::core::error::{CoreError, CoreResult};

/// User-defined macro chaining multiple message actions triggered by button or `Ctrl+Shift+[1-9]` (SPEC.md §12).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickAction {
    pub id: String,
    pub account_id: Option<String>,
    pub name: String,
    /// Optional hotkey digit `1..=9` (`Ctrl+Shift+[1-9]`).
    pub shortcut_slot: Option<u8>,
    pub mark_read: Option<bool>,
    pub set_flagged: Option<bool>,
    pub move_to_folder_id: Option<String>,
    pub add_tag_name: Option<String>,
    pub delete_message: bool,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveQuickAction {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub account_id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub shortcut_slot: Option<u8>,
    #[serde(default)]
    pub mark_read: Option<bool>,
    #[serde(default)]
    pub set_flagged: Option<bool>,
    #[serde(default)]
    pub move_to_folder_id: Option<String>,
    #[serde(default)]
    pub add_tag_name: Option<String>,
    #[serde(default)]
    pub delete_message: bool,
}

fn map_quick_action(row: &rusqlite::Row<'_>) -> rusqlite::Result<QuickAction> {
    let slot_opt: Option<i64> = row.get(3)?;
    let mark_read_opt: Option<i64> = row.get(4)?;
    let set_flagged_opt: Option<i64> = row.get(5)?;
    Ok(QuickAction {
        id: row.get(0)?,
        account_id: row.get(1)?,
        name: row.get(2)?,
        shortcut_slot: slot_opt.and_then(|v| u8::try_from(v).ok()),
        mark_read: mark_read_opt.map(|v| v != 0),
        set_flagged: set_flagged_opt.map(|v| v != 0),
        move_to_folder_id: row.get(6)?,
        add_tag_name: row.get(7)?,
        delete_message: row.get::<_, i64>(8)? != 0,
        created_at: row.get(9)?,
    })
}

pub fn list_quick_actions(
    conn: &Connection,
    account_id: Option<&str>,
) -> CoreResult<Vec<QuickAction>> {
    let mut items = Vec::new();
    if let Some(acc_id) = account_id.map(str::trim).filter(|s| !s.is_empty()) {
        let mut stmt = conn.prepare(
            "SELECT id, account_id, name, shortcut_slot, mark_read, set_flagged,
                    move_to_folder_id, add_tag_name, delete_message, created_at
             FROM quick_actions
             WHERE account_id IS NULL OR account_id = ?1
             ORDER BY COALESCE(shortcut_slot, 99) ASC, name COLLATE NOCASE ASC",
        )?;
        let rows = stmt.query_map(params![acc_id], map_quick_action)?;
        for row in rows {
            items.push(row?);
        }
    } else {
        let mut stmt = conn.prepare(
            "SELECT id, account_id, name, shortcut_slot, mark_read, set_flagged,
                    move_to_folder_id, add_tag_name, delete_message, created_at
             FROM quick_actions
             ORDER BY COALESCE(shortcut_slot, 99) ASC, name COLLATE NOCASE ASC",
        )?;
        let rows = stmt.query_map([], map_quick_action)?;
        for row in rows {
            items.push(row?);
        }
    }
    Ok(items)
}

pub fn get_quick_action(conn: &Connection, id: &str) -> CoreResult<Option<QuickAction>> {
    let item = conn
        .query_row(
            "SELECT id, account_id, name, shortcut_slot, mark_read, set_flagged,
                    move_to_folder_id, add_tag_name, delete_message, created_at
             FROM quick_actions
             WHERE id = ?1",
            params![id],
            map_quick_action,
        )
        .optional()?;
    Ok(item)
}

pub fn upsert_quick_action(conn: &Connection, req: &SaveQuickAction) -> CoreResult<QuickAction> {
    let name = req.name.trim();
    if name.is_empty() {
        return Err(CoreError::InvalidInput(
            "quick action name cannot be empty".into(),
        ));
    }
    if let Some(slot) = req.shortcut_slot {
        if !(1..=9).contains(&slot) {
            return Err(CoreError::InvalidInput(
                "shortcut_slot must be between 1 and 9".into(),
            ));
        }
        // Keep shortcut slot unambiguous by clearing the same slot on other actions in scope.
        conn.execute(
            "UPDATE quick_actions SET shortcut_slot = NULL
             WHERE shortcut_slot = ?1 AND (account_id IS ?2 OR account_id IS NULL)",
            params![i64::from(slot), req.account_id],
        )?;
    }

    let tag_name = req
        .add_tag_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let move_folder = req
        .move_to_folder_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    if req.mark_read.is_none()
        && req.set_flagged.is_none()
        && move_folder.is_none()
        && tag_name.is_none()
        && !req.delete_message
    {
        return Err(CoreError::InvalidInput(
            "quick action must configure at least one step".into(),
        ));
    }

    let slot_i = req.shortcut_slot.map(i64::from);
    let mark_read_i = req.mark_read.map(i64::from);
    let set_flagged_i = req.set_flagged.map(i64::from);
    let delete_i = i64::from(req.delete_message);

    if let Some(id) = req
        .id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(prev) = get_quick_action(conn, id)? {
            conn.execute(
                "UPDATE quick_actions
                 SET account_id = ?1, name = ?2, shortcut_slot = ?3, mark_read = ?4,
                     set_flagged = ?5, move_to_folder_id = ?6, add_tag_name = ?7, delete_message = ?8
                 WHERE id = ?9",
                params![
                    req.account_id,
                    name,
                    slot_i,
                    mark_read_i,
                    set_flagged_i,
                    move_folder,
                    tag_name,
                    delete_i,
                    prev.id,
                ],
            )?;
            return get_quick_action(conn, &prev.id)?
                .ok_or_else(|| CoreError::NotFound(format!("quick action {}", prev.id)));
        }
    }

    let id = Uuid::new_v4().to_string();
    let now = now_unix_secs();
    conn.execute(
        "INSERT INTO quick_actions
         (id, account_id, name, shortcut_slot, mark_read, set_flagged, move_to_folder_id, add_tag_name, delete_message, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            id,
            req.account_id,
            name,
            slot_i,
            mark_read_i,
            set_flagged_i,
            move_folder,
            tag_name,
            delete_i,
            now,
        ],
    )?;
    get_quick_action(conn, &id)?.ok_or_else(|| CoreError::NotFound(format!("quick action {id}")))
}

pub fn delete_quick_action(conn: &Connection, id: &str) -> CoreResult<bool> {
    let affected = conn.execute("DELETE FROM quick_actions WHERE id = ?1", params![id])?;
    Ok(affected > 0)
}
