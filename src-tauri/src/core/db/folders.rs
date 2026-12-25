use std::collections::{HashMap, HashSet};
use std::str::FromStr;

use rusqlite::{params, Connection, OptionalExtension, Row};
use uuid::Uuid;

use crate::core::db::models::{Folder, FolderType, NewFolder};
use crate::core::error::{CoreError, CoreResult};
use crate::core::imap::{
    decode_mailbox_name, drafts_leaf_priority, is_drafts_leaf_name, is_sent_leaf_name,
    sent_leaf_priority, split_decoded_mailbox_path,
};

const FOLDER_COLUMNS: &str =
    "id, account_id, name, remote_name, folder_type, unread_count, uid_validity, last_synced_uid, is_favorite, sort_order";

pub(super) fn folder_label(name: &str, remote_name: &str) -> String {
    // Older caches stored the encoded leaf. Don't decode an already decoded label twice.
    let label = if name.contains('&') && remote_name.ends_with(name) {
        decode_mailbox_name(name)
    } else {
        name.to_owned()
    };
    match label.to_lowercase().as_str() {
        "inbox" => "Входящие".into(),
        "sent" | "sent items" | "sent mail" | "sent messages"
        | "отправленные" | "отправленные элементы" | "отправленная почта" | "отправленные сообщения" => "Отправленные".into(),
        "drafts" | "draft" | "черновики" | "черновик" => "Черновики".into(),
        "trash" | "deleted" | "deleted items" | "bin"
        | "удаленные" | "удалённые" | "удаленные элементы" => "Корзина".into(),
        "spam" | "junk" | "junk e-mail" | "junk email" | "нежелательная почта" => "Спам".into(),
        "archive" | "archives" => "Архив".into(),
        _ => label,
    }
}

fn map_folder(row: &Row<'_>) -> rusqlite::Result<Folder> {
    let type_raw: String = row.get(4)?;
    let folder_type = FolderType::from_str(&type_raw).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Text, Box::new(err))
    })?;

    let name: String = row.get(2)?;
    let remote_name: String = row.get(3)?;
    Ok(Folder {
        id: row.get(0)?,
        account_id: row.get(1)?,
        name: folder_label(&name, &remote_name),
        remote_name,
        folder_type,
        unread_count: row.get(5)?,
        uid_validity: row.get(6)?,
        last_synced_uid: row.get(7)?,
        is_favorite: row.get::<_, i64>(8)? != 0,
        sort_order: row.get(9)?,
    })
}

/// Inserts or updates a folder identified by `(account_id, remote_name)`.
pub fn upsert_folder(conn: &Connection, input: &NewFolder) -> CoreResult<Folder> {
    if input.name.trim().is_empty() || input.remote_name.trim().is_empty() {
        return Err(CoreError::InvalidInput(
            "folder name and remote_name cannot be empty".into(),
        ));
    }

    let candidate_id = input
        .id
        .clone()
        .unwrap_or_else(|| Uuid::new_v4().to_string());

    conn.execute(
        "INSERT INTO folders (id, account_id, name, remote_name, folder_type, unread_count, uid_validity, last_synced_uid)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(account_id, remote_name) DO UPDATE SET
             name = excluded.name,
             folder_type = excluded.folder_type,
             unread_count = excluded.unread_count,
             uid_validity = COALESCE(excluded.uid_validity, folders.uid_validity),
             last_synced_uid = MAX(folders.last_synced_uid, excluded.last_synced_uid)",
        params![
            candidate_id,
            input.account_id,
            input.name.trim(),
            input.remote_name.trim(),
            input.folder_type.as_str(),
            input.unread_count,
            input.uid_validity,
            input.last_synced_uid,
        ],
    )?;

    let sql = format!(
        "SELECT {FOLDER_COLUMNS} FROM folders WHERE account_id = ?1 AND remote_name = ?2"
    );
    conn.query_row(
        &sql,
        params![input.account_id, input.remote_name.trim()],
        map_folder,
    )
    .optional()?
    .ok_or_else(|| CoreError::NotFound(format!("folder {}", input.remote_name)))
}

pub fn get_folder(conn: &Connection, id: &str) -> CoreResult<Folder> {
    let sql = format!("SELECT {FOLDER_COLUMNS} FROM folders WHERE id = ?1");
    conn.query_row(&sql, params![id], map_folder)
        .optional()?
        .ok_or_else(|| CoreError::NotFound(format!("folder {id}")))
}

pub fn list_folders(conn: &Connection, account_id: &str) -> CoreResult<Vec<Folder>> {
    let sql = format!(
        "SELECT {FOLDER_COLUMNS} FROM folders WHERE account_id = ?1
         ORDER BY CASE WHEN sort_order > 0 THEN 0 ELSE 1 END ASC,
                  sort_order ASC,
                  CASE folder_type
                      WHEN 'inbox' THEN 0
                      WHEN 'drafts' THEN 1
                      WHEN 'sent' THEN 2
                      WHEN 'spam' THEN 3
                      WHEN 'trash' THEN 4
                      ELSE 5
                  END,
                  is_special_use DESC,
                  (SELECT COUNT(*) FROM messages m WHERE m.folder_id = folders.id) DESC,
                  last_synced_uid DESC,
                  name COLLATE NOCASE ASC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![account_id], map_folder)?;
    let mut folders = Vec::new();
    let mut counts = HashMap::new();
    for row in rows {
        let folder = row?;
        *counts.entry(folder.name.clone()).or_insert(0) += 1;
        folders.push(folder);
    }
    // Distinct mailboxes may share a leaf or a translation. Keep every folder accessible.
    let mut used = HashMap::new();
    for folder in &mut folders {
        if counts[&folder.name] > 1 {
            let path = decode_mailbox_name(&folder.remote_name);
            if let Some((parent, _)) = path.rsplit_once(['/', '.', '\\']) {
                let parent = parent.split(['/', '.', '\\'])
                    .map(|part| folder_label(part, ""))
                    .collect::<Vec<_>>().join(" / ");
                folder.name = format!("{} · {parent}", folder.name);
            }
            let occurrence = used.entry(folder.name.clone()).or_insert(0);
            *occurrence += 1;
            if *occurrence > 1 {
                folder.name = format!("{} ({occurrence})", folder.name);
            }
        }
    }
    Ok(folders)
}

pub fn update_folder_sync_state(
    conn: &Connection,
    folder_id: &str,
    uid_validity: Option<i64>,
    last_synced_uid: i64,
) -> CoreResult<Folder> {
    let affected = conn.execute(
        "UPDATE folders SET uid_validity = ?2, last_synced_uid = ?3 WHERE id = ?1",
        params![folder_id, uid_validity, last_synced_uid],
    )?;
    if affected == 0 {
        return Err(CoreError::NotFound(format!("folder {folder_id}")));
    }
    get_folder(conn, folder_id)
}

pub fn recalculate_unread_count(conn: &Connection, folder_id: &str) -> CoreResult<i64> {
    let unread: i64 = conn.query_row(
        "SELECT COALESCE(SUM(CASE WHEN is_read = 0 THEN 1 ELSE 0 END), 0)
         FROM messages
         WHERE folder_id = ?1",
        params![folder_id],
        |row| row.get(0),
    )?;
    let affected = conn.execute(
        "UPDATE folders SET unread_count = ?2 WHERE id = ?1",
        params![folder_id, unread],
    )?;
    if affected == 0 {
        return Err(CoreError::NotFound(format!("folder {folder_id}")));
    }
    Ok(unread)
}

pub fn delete_folder(conn: &Connection, id: &str) -> CoreResult<()> {
    let affected = conn.execute("DELETE FROM folders WHERE id = ?1", params![id])?;
    if affected == 0 {
        return Err(CoreError::NotFound(format!("folder {id}")));
    }
    Ok(())
}

/// Marks or unmarks a folder as Favorite in the sidebar (SPEC.md §12).
pub fn set_folder_favorite(
    conn: &Connection,
    folder_id: &str,
    is_favorite: bool,
) -> CoreResult<Folder> {
    let affected = conn.execute(
        "UPDATE folders SET is_favorite = ?2 WHERE id = ?1",
        params![folder_id, i64::from(is_favorite)],
    )?;
    if affected == 0 {
        return Err(CoreError::NotFound(format!("folder {folder_id}")));
    }
    get_folder(conn, folder_id)
}

/// Persists manual drag-and-drop folder ordering (`sort_order` = 1..=N) for an account (SPEC.md §12).
pub fn reorder_folders(
    conn: &Connection,
    account_id: &str,
    ordered_folder_ids: &[String],
) -> CoreResult<Vec<Folder>> {
    for (idx, folder_id) in ordered_folder_ids.iter().enumerate() {
        let rank = i64::try_from(idx + 1).unwrap_or(i64::MAX);
        conn.execute(
            "UPDATE folders SET sort_order = ?1 WHERE id = ?2 AND account_id = ?3",
            params![rank, folder_id, account_id],
        )?;
    }
    list_folders(conn, account_id)
}

pub fn set_folder_special_use(
    conn: &Connection,
    folder_id: &str,
    is_special_use: bool,
) -> CoreResult<()> {
    conn.execute(
        "UPDATE folders SET is_special_use = ?2 WHERE id = ?1",
        params![folder_id, i64::from(is_special_use)],
    )?;
    Ok(())
}

/// Metadata used to pick the best Sent mailbox when an account has multiple Sent folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentFolderCandidate {
    pub remote_name: String,
    pub is_special_use: bool,
    pub msg_count: i64,
    pub last_synced_uid: i64,
    pub is_primary_scope: bool,
    pub name_tier: u8,
}

pub fn is_primary_sent_scope(remote_name: &str) -> bool {
    let (parent, _) = split_decoded_mailbox_path(remote_name);
    match parent {
        None => true,
        Some(p) => matches!(p.trim().to_lowercase().as_str(), "inbox" | "[gmail]" | "[google mail]"),
    }
}

pub fn rank_sent_candidates(mut candidates: Vec<SentFolderCandidate>) -> Vec<String> {
    let max_primary_msgs = candidates
        .iter()
        .filter(|c| c.is_primary_scope)
        .map(|c| c.msg_count)
        .max()
        .unwrap_or(0);
    candidates.sort_by(|a, b| {
        let a_key = (
            a.is_primary_scope,
            a.is_special_use && (a.msg_count > 0 || max_primary_msgs == 0),
            a.msg_count,
            a.name_tier,
            a.last_synced_uid,
        );
        let b_key = (
            b.is_primary_scope,
            b.is_special_use && (b.msg_count > 0 || max_primary_msgs == 0),
            b.msg_count,
            b.name_tier,
            b.last_synced_uid,
        );
        b_key.cmp(&a_key)
    });
    let mut seen = HashSet::new();
    let mut ranked = Vec::with_capacity(candidates.len());
    for candidate in candidates {
        if !candidate.remote_name.trim().is_empty() && seen.insert(candidate.remote_name.clone()) {
            ranked.push(candidate.remote_name);
        }
    }
    ranked
}

pub fn list_sent_folder_stats(
    conn: &Connection,
    account_id: &str,
) -> CoreResult<Vec<(Folder, bool, i64)>> {
    let sql = format!(
        "SELECT {FOLDER_COLUMNS}, is_special_use,
                (SELECT COUNT(*) FROM messages m WHERE m.folder_id = folders.id)
         FROM folders
         WHERE account_id = ?1"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![account_id], |row| {
        let folder = map_folder(row)?;
        let is_special_use = row.get::<_, i64>(10)? != 0;
        let msg_count: i64 = row.get(11)?;
        Ok((folder, is_special_use, msg_count))
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

pub fn resolve_sent_folder_remote(
    conn: &Connection,
    account_id: &str,
) -> CoreResult<Option<String>> {
    let stats = list_sent_folder_stats(conn, account_id)?;
    let candidates = stats
        .into_iter()
        .filter(|(folder, _, _)| {
            let (_, leaf) = split_decoded_mailbox_path(&folder.remote_name);
            folder.folder_type == FolderType::Sent
                || is_sent_leaf_name(&folder.name.trim().to_lowercase())
                || is_sent_leaf_name(&leaf.to_lowercase())
        })
        .map(|(folder, is_special_use, msg_count)| {
            let (_, leaf) = split_decoded_mailbox_path(&folder.remote_name);
            let leaf_tier = sent_leaf_priority(&leaf.to_lowercase());
            let name_tier = if leaf_tier > 0 {
                leaf_tier
            } else {
                sent_leaf_priority(&folder.name.trim().to_lowercase())
            };
            SentFolderCandidate {
                is_primary_scope: is_primary_sent_scope(&folder.remote_name),
                remote_name: folder.remote_name,
                is_special_use,
                msg_count,
                last_synced_uid: folder.last_synced_uid,
                name_tier,
            }
        })
        .collect();
    Ok(rank_sent_candidates(candidates).into_iter().next())
}

pub fn resolve_drafts_folder(
    conn: &Connection,
    account_id: &str,
) -> CoreResult<Option<Folder>> {
    let stats = list_sent_folder_stats(conn, account_id)?;
    let mut drafts_by_remote: HashMap<String, Folder> = HashMap::new();
    let mut candidates = Vec::new();
    for (folder, is_special_use, msg_count) in stats {
        let (_, leaf) = split_decoded_mailbox_path(&folder.remote_name);
        let leaf_lower = leaf.to_lowercase();
        let name_lower = folder.name.trim().to_lowercase();
        if folder.folder_type == FolderType::Drafts
            || is_drafts_leaf_name(&name_lower)
            || is_drafts_leaf_name(&leaf_lower)
        {
            let leaf_tier = drafts_leaf_priority(&leaf_lower);
            let name_tier = if leaf_tier > 0 {
                leaf_tier
            } else {
                drafts_leaf_priority(&name_lower)
            };
            candidates.push(SentFolderCandidate {
                is_primary_scope: is_primary_sent_scope(&folder.remote_name),
                remote_name: folder.remote_name.clone(),
                is_special_use,
                msg_count,
                last_synced_uid: folder.last_synced_uid,
                name_tier,
            });
            drafts_by_remote.entry(folder.remote_name.clone()).or_insert(folder);
        }
    }
    let best = rank_sent_candidates(candidates).into_iter().next();
    Ok(best.and_then(|remote| drafts_by_remote.remove(&remote)))
}

/// Returns total unread message count across all Inbox folders (or all folders) for the tray badge.
pub fn total_unread_count(conn: &Connection) -> CoreResult<i64> {
    let total: i64 = conn.query_row(
        "SELECT COALESCE(SUM(unread_count), 0)
         FROM folders
         WHERE folder_type NOT IN ('trash', 'spam', 'drafts', 'sent')",
        [],
        |row| row.get(0),
    )?;
    Ok(total.max(0))
}
