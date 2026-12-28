use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tracing::{debug, warn};

use crate::core::crypto::{CryptoProviderExt, MessageCryptoStatus, wire::detect};
use crate::core::db::Database;
use crate::core::db::folders::{
    get_folder, recalculate_unread_count, set_folder_special_use, update_folder_sync_state,
    upsert_folder,
};
use crate::core::db::messages::{get_message_header, save_message_full};
use crate::core::db::models::{Folder, NewAttachment, NewFolder};
use crate::core::db::now_unix_secs;
use crate::core::error::{CoreError, CoreResult};
use crate::core::imap::{ImapClient, RemoteMessage};
use crate::core::mime::{ParsedEmail, parse_eml};
use crate::core::notifications::NotificationCandidate;
use crate::core::rules::{apply_rules_to_message, list_rules};

/// Default cap for initial or incremental sync per folder (SPEC.md §5 Stage 1).
pub const DEFAULT_MAX_MESSAGES_PER_SYNC: usize = 500;

const FETCH_BATCH_SIZE: usize = 50;

async fn imap_request<T>(
    operation: &str,
    seconds: u64,
    request: impl std::future::Future<Output = CoreResult<T>>,
) -> CoreResult<T> {
    tokio::time::timeout(std::time::Duration::from_secs(seconds), request)
        .await
        .map_err(|_| CoreError::Imap(format!("Сервер не ответил на {operation} за {seconds} с")))?
}

/// Summary of synchronizing a single folder.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderSyncReport {
    pub folder_id: String,
    pub remote_name: String,
    pub uid_validity_reset: bool,
    pub is_initial_sync: bool,
    pub fetched_messages: usize,
    pub parse_errors: usize,
    pub last_synced_uid: i64,
    #[serde(default)]
    pub notification_candidates: Vec<NotificationCandidate>,
}

/// Summary of synchronizing all folders for an account.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountSyncReport {
    pub account_id: String,
    pub synced_folders: usize,
    pub total_fetched_messages: usize,
    pub total_parse_errors: usize,
    pub folders: Vec<FolderSyncReport>,
}

/// Fetches the IMAP folder tree and upserts all selectable mailboxes into SQLite.
pub async fn sync_folders<I: ImapClient + ?Sized>(
    db: &Database,
    account_id: &str,
    imap: &mut I,
) -> CoreResult<Vec<Folder>> {
    let remote_folders = imap_request("LIST", 30, imap.list_folders()).await?;
    let account_id_owned = account_id.to_owned();

    db.with_tx_async(move |tx| {
        let mut saved = Vec::new();
        for rf in remote_folders {
            if !rf.selectable {
                continue;
            }
            let mut folder = upsert_folder(
                tx,
                &NewFolder {
                    id: None,
                    account_id: account_id_owned.clone(),
                    name: rf.name,
                    remote_name: rf.remote_name,
                    folder_type: rf.folder_type,
                    unread_count: 0,
                    uid_validity: None,
                    last_synced_uid: 0,
                },
            )?;
            // LIST carries no unread count. Restore it even if no new UIDs are fetched.
            set_folder_special_use(tx, &folder.id, rf.has_special_use)?;
            folder.unread_count = recalculate_unread_count(tx, &folder.id)?;
            saved.push(folder);
        }
        Ok(saved)
    })
    .await
}

struct PreparedMessage {
    security: Option<MessageCryptoStatus>,
    remote: RemoteMessage,
    parsed: ParsedEmail,
    attachments: Vec<NewAttachment>,
}

/// Synchronizes new messages for a single folder into SQLite (`messages`, `message_bodies`,
/// `attachments`, and `messages_fts`), handling `UIDVALIDITY` resets and batched MIME parsing.
pub async fn sync_folder_messages<I: ImapClient + ?Sized>(
    db: &Database,
    account_id: &str,
    folder_id: &str,
    imap: &mut I,
    crypto_engine: Option<Arc<dyn CryptoProviderExt>>,
    max_messages: usize,
) -> CoreResult<FolderSyncReport> {
    sync_folder_messages_cached(db, account_id, folder_id, imap, crypto_engine, max_messages, SyncFolderMessagesOptions::default()).await
}

#[derive(Default)]
pub(crate) struct SyncFolderMessagesOptions<'a> {
    pub cache: Option<&'a std::path::Path>,
    pub progress: Option<&'a (dyn Fn(usize, usize) + Sync + 'a)>,
}

pub(crate) async fn sync_folder_messages_cached<I: ImapClient + ?Sized>(
    db: &Database,
    account_id: &str,
    folder_id: &str,
    imap: &mut I,
    _crypto_engine: Option<Arc<dyn CryptoProviderExt>>,
    max_messages: usize,
    options: SyncFolderMessagesOptions<'_>,
) -> CoreResult<FolderSyncReport> {
    let folder_id_owned = folder_id.to_owned();
    let folder = db
        .with_conn_async(move |conn| get_folder(conn, &folder_id_owned))
        .await?;

    let mb_state = imap_request("SELECT", 30, imap.select_folder(&folder.remote_name)).await?;
    let remote_uid_validity = mb_state.uid_validity.map(i64::from);

    let uid_validity_reset = matches!(
        (folder.uid_validity, remote_uid_validity),
        (Some(stored), Some(remote)) if stored != remote
    );
    let is_initial_sync = folder.last_synced_uid <= 0 || uid_validity_reset;

    let mut effective_last_uid: u32 = if uid_validity_reset {
        0
    } else {
        u32::try_from(folder.last_synced_uid.max(0)).unwrap_or(0)
    };

    if uid_validity_reset {
        let reset_folder_id = folder.id.clone();
        db.with_tx_async(move |tx| {
            // Preserve local drafts (remote_uid IS NULL), remove stale remote UIDs.
            tx.execute(
                "DELETE FROM messages WHERE folder_id = ?1 AND remote_uid IS NOT NULL",
                params![reset_folder_id],
            )?;
            update_folder_sync_state(tx, &reset_folder_id, remote_uid_validity, 0)?;
            recalculate_unread_count(tx, &reset_folder_id)?;
            Ok(())
        })
        .await?;
    }

    let limit = if max_messages == 0 {
        DEFAULT_MAX_MESSAGES_PER_SYNC
    } else {
        max_messages
    };
    let previous_cursor = effective_last_uid;
    let full_history = limit == usize::MAX;
    // A limited page can't tell us which messages were moved or expunged elsewhere.
    // Use one complete sorted UID snapshot, including when the last message vanished.
    let history = imap_request("UID SEARCH UNDELETED", 90,
        imap.list_uids_after(&folder.remote_name, 0, 0)).await?;
    let mut uids: Vec<_> = if is_initial_sync {
        history[history.len().saturating_sub(limit)..].to_vec()
    } else {
        history.iter().copied().filter(|uid| *uid > previous_cursor).take(limit).collect()
    };
    if full_history && is_initial_sync {
        uids.reverse();
    }
    if !is_initial_sync {
        let fid = folder.id.clone();
        let acc_for_flags = account_id.to_owned();
        let remote_for_flags = folder.remote_name.clone();
        let (cached, active_set_read, queue_watermark) = db.with_conn_async(move |conn| {
            let mut stmt = conn.prepare(
                "SELECT remote_uid, is_read FROM messages
                 WHERE folder_id = ?1 AND remote_uid IS NOT NULL ORDER BY remote_uid"
            )?;
            let rows = stmt.query_map([fid], |row| Ok((row.get::<_, u32>(0)?, row.get::<_, bool>(1)?)))?;
            let cached = rows.collect::<rusqlite::Result<std::collections::BTreeMap<_, _>>>()?;
            drop(stmt);

            let mut active_stmt = conn.prepare(
                "SELECT DISTINCT CAST(json_extract(payload_json, '$.remote_uid') AS INTEGER)
                 FROM sync_queue
                 WHERE account_id = ?1
                   AND status IN ('pending', 'in_progress')
                   AND action_type = 'set_read'
                   AND json_extract(payload_json, '$.folder_remote') = ?2
                   AND json_extract(payload_json, '$.remote_uid') IS NOT NULL"
            )?;
            let active_rows = active_stmt.query_map(params![acc_for_flags, remote_for_flags], |row| {
                row.get::<_, i64>(0)
            })?;
            let mut active_set_read = std::collections::HashSet::new();
            for row in active_rows {
                if let Ok(uid) = u32::try_from(row?) {
                    active_set_read.insert(uid);
                }
            }
            drop(active_stmt);

            let queue_watermark: i64 = conn.query_row(
                "SELECT COALESCE(MAX(rowid), 0) FROM sync_queue WHERE account_id = ?1",
                params![acc_for_flags],
                |row| row.get(0),
            )?;
            Ok((cached, active_set_read, queue_watermark))
        }).await?;
        {
            let (known, missing): (Vec<_>, Vec<_>) = cached.keys().copied()
                .partition(|uid| history.binary_search(uid).is_ok());
            let mut changes = Vec::new();
            for batch in known.chunks(5000) {
                changes.extend(imap_request("UID FETCH FLAGS", 90, imap.read_flags(&folder.remote_name, batch)).await?);
            }
            changes.retain(|(uid, read)| {
                !active_set_read.contains(uid) && cached.get(uid).is_some_and(|old| old != read)
            });
            if !changes.is_empty() || !missing.is_empty() {
                let fid = folder.id.clone();
                let remote = folder.remote_name.clone();
                let updated_flags = db.with_tx_async(move |tx| {
                    let mut remove = tx.prepare(
                        "DELETE FROM messages WHERE folder_id = ?1 AND remote_uid = ?2"
                    )?;
                    for uid in missing {
                        remove.execute(params![fid, uid])?;
                    }
                    // Keep pending local edits and edits queued or completed while FETCH was in flight.
                    let mut update = tx.prepare(
                        "UPDATE messages SET is_read = ?1 WHERE folder_id = ?2 AND remote_uid = ?3
                         AND is_read <> ?1 AND NOT EXISTS (
                           SELECT 1 FROM sync_queue q WHERE q.account_id = messages.account_id
                           AND (q.status IN ('pending', 'in_progress') OR q.rowid > ?5)
                           AND q.action_type = 'set_read'
                           AND json_extract(q.payload_json, '$.folder_remote') = ?4
                           AND json_extract(q.payload_json, '$.remote_uid') = ?3)"
                    )?;
                    let mut updated = 0usize;
                    for (uid, read) in changes {
                        updated += update.execute(params![read, fid, uid, remote, queue_watermark])?;
                    }
                    recalculate_unread_count(tx, &fid)?;
                    Ok(updated)
                }).await?;
                if updated_flags > 0 {
                    debug!(
                        account_id = %account_id,
                        folder = %folder.remote_name,
                        updated_flags,
                        "reconciled server Seen flags into local SQLite"
                    );
                }
            }
            // Fill gaps in the requested history window without evicting older cached rows.
            let remaining = limit.saturating_sub(uids.len());
            uids.extend(history.iter().rev().take(limit).copied()
                .filter(|uid| *uid <= previous_cursor && !cached.contains_key(uid)).take(remaining));
        }
    }

    if uids.is_empty() {
        if remote_uid_validity.is_some() && folder.uid_validity != remote_uid_validity {
            let fid = folder.id.clone();
            let last_uid = i64::from(effective_last_uid);
            db.with_tx_async(move |tx| {
                update_folder_sync_state(tx, &fid, remote_uid_validity, last_uid)?;
                Ok(())
            })
            .await?;
        }
        return Ok(FolderSyncReport {
            folder_id: folder.id,
            remote_name: folder.remote_name,
            uid_validity_reset,
            is_initial_sync,
            fetched_messages: 0,
            parse_errors: 0,
            last_synced_uid: i64::from(effective_last_uid),
            notification_candidates: Vec::new(),
        });
    }

    let mut fetched_messages = 0usize;
    let mut parse_errors = 0usize;
    let mut notification_candidates = Vec::new();

    for chunk in uids.chunks(FETCH_BATCH_SIZE) {
        let raw_messages = imap_request("UID FETCH", 180, imap.fetch_messages(&folder.remote_name, chunk)).await?;
        if raw_messages.is_empty() {
            continue;
        }

        let chunk_max_uid = raw_messages
            .iter()
            .map(|m| m.uid)
            .max()
            .unwrap_or(effective_last_uid);

        // Parse MIME off the async executor via spawn_blocking.
        let (mut prepared, batch_parse_errors) = tokio::task::spawn_blocking(move || {
            let mut ok_list = Vec::with_capacity(raw_messages.len());
            let mut errs = 0usize;
            for remote in raw_messages {
                match parse_eml(&remote.raw_rfc822) {
                    Ok(parsed) => ok_list.push(PreparedMessage {
                        security: detect(&remote.raw_rfc822),
                        remote, attachments: parsed.to_new_attachments(), parsed,
                    }),
                    Err(err) => {
                        warn!(uid = remote.uid, error = %err, "failed to parse fetched MIME message");
                        errs += 1;
                    }
                }
            }
            (ok_list, errs)
        })
        .await?;

        if let Some(dir) = options.cache {
            for item in &mut prepared {
                for (att, part) in item.attachments.iter_mut().zip(&item.parsed.attachments) {
                    // Large non-inline files are fetched on demand.
                    if part.size_bytes > 5 * 1024 * 1024 && part.content_id.is_none() {
                        continue;
                    }
                    match super::cache_part(dir, &part.data).await {
                        Ok(path) => {
                            att.local_path = Some(path);
                            att.is_downloaded = true;
                        }
                        Err(err) => warn!(error = %err, "attachment deferred until opened"),
                    }
                }
            }
        }
        parse_errors += batch_parse_errors;
        let saved_count = prepared.len();
        let next_last_uid = effective_last_uid.max(chunk_max_uid);

        let acc_id = account_id.to_owned();
        let fid = folder.id.clone();
        let folder_name_for_notif = folder.name.clone();
        let folder_remote = folder.remote_name.clone();
        let folder_type_for_notif = folder.folder_type;
        let validity_to_store = remote_uid_validity.or(folder.uid_validity);
        let batch_candidates = db
            .with_tx_async(move |tx| {
                let fallback_now = now_unix_secs();
                let active_rules: Vec<_> = list_rules(tx, Some(&acc_id))?
                    .into_iter()
                    .filter(|r| r.enabled)
                    .collect();
                let mut candidates = Vec::new();

                for item in prepared {
                    let fallback_ts = item.remote.internal_date_ts.unwrap_or(fallback_now);
                    let mut header = item.parsed.to_upsert_message(
                        acc_id.clone(),
                        fid.clone(),
                        Some(i64::from(item.remote.uid)),
                        item.remote.is_read,
                        item.remote.is_flagged,
                        item.remote.is_pinned,
                        fallback_ts,
                    )?;
                    if item.remote.raw_size > 0 {
                        header.raw_size = item.remote.raw_size;
                    }
                    if folder_type_for_notif == crate::core::db::models::FolderType::Drafts {
                        // History backfill can fetch a UID again before the queued deletion runs.
                        let deleting: bool = tx.query_row(
                            "SELECT EXISTS(SELECT 1 FROM sync_queue
                             WHERE account_id = ?1 AND action_type = 'delete_message'
                               AND status IN ('pending', 'in_progress')
                               AND json_extract(payload_json, '$.folder_remote') = ?2
                               AND json_extract(payload_json, '$.remote_uid') = ?3)",
                            params![acc_id, folder_remote, item.remote.uid],
                            |row| row.get(0),
                        )?;
                        if deleting {
                            continue;
                        }
                        if let Some(id) = header.message_id_header.as_deref().filter(|id| id.starts_with("<draft-")) {
                            let discarded = tx.execute(
                                "DELETE FROM discarded_draft_revisions WHERE account_id = ?1 AND message_id_header = ?2",
                                params![acc_id, id],
                            )?;
                            if discarded != 0 {
                                super::enqueue_draft_delete(tx, &acc_id, &folder_remote, item.remote.uid)?;
                                continue;
                            }
                        }
                    }
                    if let Some(local_is_read) = crate::core::db::messages::reconcile_move(tx, &header)? {
                        if local_is_read != item.remote.is_read {
                            let action = crate::core::sync::SyncAction::SetRead(
                                crate::core::sync::SetReadPayload {
                                    folder_remote: folder_remote.clone(),
                                    remote_uid: item.remote.uid,
                                    is_read: local_is_read,
                                },
                            );
                            let _ = crate::core::db::sync_queue::supersede_pending_set_read(
                                tx,
                                &acc_id,
                                &folder_remote,
                                item.remote.uid,
                            )?;
                            crate::core::db::sync_queue::enqueue_sync_action(
                                tx,
                                &crate::core::db::models::NewSyncQueueItem {
                                    id: None,
                                    account_id: acc_id.clone(),
                                    action_type: action.action_type().to_owned(),
                                    payload_json: action.to_payload_json()?,
                                    next_retry_at: None,
                                    created_at: None,
                                },
                            )?;
                            debug!(
                                account_id = %acc_id,
                                folder = %folder_remote,
                                remote_uid = item.remote.uid,
                                local_is_read,
                                server_is_read = item.remote.is_read,
                                "queued set_read after reconcile_move preserved local read state"
                            );
                        }
                        continue;
                    }
                    if crate::core::db::messages::reconcile_synced_draft(tx, &header)? {
                        continue;
                    }
                    if let Some(info) = &item.security {
                        header.crypto_scheme = info.scheme as i64;
                        header.is_signed = info.is_signed;
                        header.is_encrypted = info.is_encrypted;
                        header.signature_state = info.signature_state as i64;
                    }
                    let saved = save_message_full(
                        tx,
                        &header,
                        item.parsed.text_plain.as_deref(),
                        item.parsed.text_html.as_deref(),
                        None,
                        None,
                        &item.attachments,
                    )?;

                    if item.security.is_some() {
                        tx.execute(
                            "INSERT OR REPLACE INTO message_security(message_id, original_mime) VALUES (?1, ?2)",
                            rusqlite::params![saved.header.id, item.remote.raw_rfc822],
                        )?;
                    } else {
                        tx.execute("DELETE FROM message_security WHERE message_id = ?1 AND original_mime IS NOT NULL", [&saved.header.id])?;
                    }

                    // Backfilled history is searchable but must not trigger rules or new-mail alerts.
                    if item.remote.uid <= previous_cursor || (full_history && is_initial_sync && (folder.uid_validity.is_none() || uid_validity_reset)) {
                        continue;
                    }
                    // Execute mail filtering rules (SPEC.md §8) immediately on newly synced messages.
                    let rule_outcome = if active_rules.is_empty() {
                        Default::default()
                    } else {
                        apply_rules_to_message(tx, &active_rules, &saved.header.id)?
                    };

                    if !rule_outcome.deleted {
                        let final_hdr = get_message_header(tx, &saved.header.id)?;
                        let (target_folder_name, target_folder_type) =
                            if final_hdr.folder_id == fid {
                                (folder_name_for_notif.clone(), folder_type_for_notif)
                            } else {
                                let moved_folder = get_folder(tx, &final_hdr.folder_id)?;
                                (moved_folder.name, moved_folder.folder_type)
                            };
                        candidates.push(NotificationCandidate {
                            account_id: final_hdr.account_id,
                            folder_id: final_hdr.folder_id,
                            folder_name: target_folder_name,
                            folder_type: target_folder_type,
                            message_id: final_hdr.id,
                            from_addr: final_hdr.from_addr,
                            subject: final_hdr.subject,
                            snippet: final_hdr.snippet,
                            date_ts: final_hdr.date_ts,
                            is_read: final_hdr.is_read,
                            is_flagged: final_hdr.is_flagged,
                            suppressed_by_rule: rule_outcome.suppress_notification,
                            sound_file: rule_outcome.sound_file,
                        });
                    }
                }
                update_folder_sync_state(tx, &fid, validity_to_store, i64::from(next_last_uid))?;
                Ok(candidates)
            })
            .await?;

        effective_last_uid = next_last_uid;
        fetched_messages += saved_count;
        if let Some(update) = options.progress {
            update(fetched_messages, uids.len());
        }
        notification_candidates.extend(batch_candidates);
    }

    debug!(
        folder = %folder.remote_name,
        fetched_messages,
        parse_errors,
        last_synced_uid = effective_last_uid,
        "folder sync complete"
    );

    Ok(FolderSyncReport {
        folder_id: folder.id,
        remote_name: folder.remote_name,
        uid_validity_reset,
        is_initial_sync,
        fetched_messages,
        parse_errors,
        last_synced_uid: i64::from(effective_last_uid),
        notification_candidates,
    })
}

/// Synchronizes folder list and recent messages for every selectable folder of an account.
pub async fn sync_account<I: ImapClient + ?Sized>(
    db: &Database,
    account_id: &str,
    imap: &mut I,
    crypto_engine: Option<Arc<dyn CryptoProviderExt>>,
    max_messages_per_folder: usize,
) -> CoreResult<AccountSyncReport> {
    let folders = sync_folders(db, account_id, imap).await?;
    let mut reports = Vec::with_capacity(folders.len());
    let mut total_fetched = 0usize;
    let mut total_errors = 0usize;

    for folder in folders {
        let report = sync_folder_messages(
            db,
            account_id,
            &folder.id,
            imap,
            crypto_engine.clone(),
            max_messages_per_folder,
        )
        .await?;
        total_fetched += report.fetched_messages;
        total_errors += report.parse_errors;
        reports.push(report);
    }

    Ok(AccountSyncReport {
        account_id: account_id.to_owned(),
        synced_folders: reports.len(),
        total_fetched_messages: total_fetched,
        total_parse_errors: total_errors,
        folders: reports,
    })
}
