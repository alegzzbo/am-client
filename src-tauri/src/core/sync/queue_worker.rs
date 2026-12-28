use std::collections::HashMap;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::time::{timeout, Duration};
use tracing::{debug, warn};

use crate::core::crypto::{CryptoProviderExt, WireEngine};
use crate::core::db::Database;
use crate::core::db::folders::{
    SentFolderCandidate, get_folder, is_primary_sent_scope, list_sent_folder_stats,
    rank_sent_candidates,
};
use crate::core::db::messages::{delete_message, get_message_detail};
use crate::core::db::models::{FolderType, SyncStatus};
use crate::core::db::sync_queue::{
    fetch_ready_sync_items, mark_completed, mark_retry_or_failed, try_claim,
};
use crate::core::error::{CoreError, CoreResult};
use crate::core::imap::{
    ImapClient, drafts_leaf_priority, is_drafts_leaf_name, is_sent_leaf_name, sent_leaf_priority,
    split_decoded_mailbox_path,
};
use crate::core::smtp::SmtpClient;
use crate::core::sync::SyncAction;

/// Exponential backoff and retry policy for `sync_queue` worker execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackoffConfig {
    pub base_delay_secs: i64,
    pub max_delay_secs: i64,
    pub max_retries: i64,
}

impl Default for BackoffConfig {
    fn default() -> Self {
        Self {
            base_delay_secs: 5,
            max_delay_secs: 3600,
            max_retries: 5,
        }
    }
}

impl BackoffConfig {
    /// Computes exponential backoff `base_delay_secs * 2^retry_count`, capped at `max_delay_secs`.
    pub fn delay_secs(&self, retry_count: i64) -> i64 {
        let base = self.base_delay_secs.max(1);
        let cap = self.max_delay_secs.max(base);
        let shift = u32::try_from(retry_count.max(0)).unwrap_or(30).min(30);
        let factor = 1_i64.checked_shl(shift).unwrap_or(i64::MAX);
        base.saturating_mul(factor).min(cap)
    }
}

/// Summary returned by a single pass of [`process_account_queue_once`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueRunReport {
    pub picked_up: usize,
    pub completed: usize,
    pub rescheduled: usize,
    pub failed: usize,
}

/// Execution parameters for [`process_account_queue_once`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct QueueProcessOptions {
    pub now_ts: i64,
    pub batch_size: usize,
}

/// Processes a batch of ready `sync_queue` actions for an account using the supplied IMAP/SMTP clients.
pub async fn process_account_queue_once<I, S>(
    db: &Database,
    account_id: &str,
    imap: &mut I,
    smtp: &S,
    crypto_engine: Option<Arc<dyn CryptoProviderExt>>,
    options: QueueProcessOptions,
    backoff: BackoffConfig,
) -> CoreResult<QueueRunReport>
where
    I: ImapClient + ?Sized,
    S: SmtpClient + ?Sized,
{
    let now_ts = options.now_ts;
    let batch_size = options.batch_size;
    let acc_id = account_id.to_owned();
    let ready_items = db
        .with_conn_async(move |conn| fetch_ready_sync_items(conn, &acc_id, now_ts, batch_size))
        .await?;

    let mut report = QueueRunReport::default();

    for item in ready_items {
        let item_id = item.id.clone();
        let retries = item.retry_count;
        if !db.with_tx_async(move |tx| try_claim(tx, &item_id, now_ts, retries)).await? {
            continue;
        }
        report.picked_up += 1;

        let action = match SyncAction::from_queue_item(&item) {
            Ok(action) => action,
            Err(err) => {
                // Malformed queue payloads cannot succeed on retry: mark permanently failed.
                let err_msg = err.to_string();
                let fail_id = item.id.clone();
                let fail_threshold = item.retry_count.saturating_add(1);
                db.with_tx_async(move |tx| {
                    mark_retry_or_failed(tx, &fail_id, &err_msg, None, fail_threshold)?;
                    Ok(())
                })
                .await?;
                report.failed += 1;
                continue;
            }
        };

        // Never time out the entire send-and-file operation as one unit. After SMTP
        // acceptance the only outstanding work is filing a copy and deleting the draft.
        let exec_result = if matches!(action, SyncAction::SendEmail(_) | SyncAction::SyncDraft(_)) {
            execute_action(db, account_id, imap, smtp, crypto_engine.clone(), action).await
        } else {
            match timeout(Duration::from_secs(45), execute_action(db, account_id, imap, smtp, crypto_engine.clone(), action)).await {
                Ok(result) => result,
                Err(_) => {
                    let err = CoreError::Imap("Сервер не ответил при обработке очереди".into());
                    let message = err.to_string();
                    let next = now_ts.saturating_add(backoff.delay_secs(retries));
                    db.with_tx_async(move |tx| {
                        mark_retry_or_failed(tx, &item.id, &message, Some(next), backoff.max_retries)?;
                        Ok(())
                    }).await?;
                    return Err(err);
                }
            }
        };

        match exec_result {
            Ok(()) => {
                let done_id = item.id.clone();
                db.with_tx_async(move |tx| {
                    mark_completed(tx, &done_id)?;
                    Ok(())
                })
                .await?;
                report.completed += 1;
                debug!(queue_item_id = %item.id, action = %item.action_type, "sync queue item completed");
            }
            Err(CoreError::SentCopy(message)) => {
                // Discard the interrupted IMAP session. The SMTP delivery is final.
                db.with_tx_async(move |tx| mark_completed(tx, &item.id)).await?;
                return Err(CoreError::SentCopy(message));
            }
            Err(CoreError::DeliveryUnknown(message)) => {
                let detail = message.clone();
                db.with_tx_async(move |tx| {
                    mark_retry_or_failed(tx, &item.id, &detail, None, retries.saturating_add(1))?;
                    Ok(())
                }).await?;
                return Err(CoreError::DeliveryUnknown(message));
            }
            Err(err) => {
                let delay = backoff.delay_secs(item.retry_count);
                let next_retry_at = Some(now_ts.saturating_add(delay));
                let err_msg = err.to_string();
                let fail_id = item.id.clone();
                let max_retries = backoff.max_retries.max(1);

                let updated = db
                    .with_tx_async(move |tx| {
                        mark_retry_or_failed(tx, &fail_id, &err_msg, next_retry_at, max_retries)
                    })
                    .await?;

                if updated.status == SyncStatus::Failed {
                    warn!(
                        queue_item_id = %item.id,
                        action = %item.action_type,
                        retries = updated.retry_count,
                        error = %err,
                        "sync queue item permanently failed"
                    );
                    report.failed += 1;
                } else {
                    warn!(
                        queue_item_id = %item.id,
                        action = %item.action_type,
                        retries = updated.retry_count,
                        next_retry_at = ?updated.next_retry_at,
                        error = %err,
                        "sync queue item rescheduled with backoff"
                    );
                    report.rescheduled += 1;
                }
            }
        }
    }

    Ok(report)
}

fn matches_special_leaf(target_type: FolderType, leaf_lower: &str) -> bool {
    match target_type {
        FolderType::Sent => is_sent_leaf_name(leaf_lower),
        FolderType::Drafts => is_drafts_leaf_name(leaf_lower),
        _ => false,
    }
}

fn special_leaf_priority(target_type: FolderType, leaf_lower: &str) -> u8 {
    match target_type {
        FolderType::Sent => sent_leaf_priority(leaf_lower),
        FolderType::Drafts => drafts_leaf_priority(leaf_lower),
        _ => 0,
    }
}

async fn resolve_special_append_targets<I: ImapClient + ?Sized>(
    db: &Database,
    account_id: &str,
    imap: &mut I,
    target_type: FolderType,
    hinted: Option<&str>,
) -> Vec<String> {
    let acc_id = account_id.to_owned();
    let db_stats = db
        .with_conn_async(move |conn| list_sent_folder_stats(conn, &acc_id))
        .await
        .unwrap_or_default();

    let mut db_by_remote: HashMap<String, (bool, i64, i64)> = HashMap::new();
    let mut db_candidates = Vec::new();
    for (folder, is_special_use, msg_count) in db_stats {
        db_by_remote.insert(
            folder.remote_name.clone(),
            (is_special_use, msg_count, folder.last_synced_uid),
        );
        let (_, leaf) = split_decoded_mailbox_path(&folder.remote_name);
        let leaf_lower = leaf.to_lowercase();
        if folder.folder_type == target_type
            || matches_special_leaf(target_type, &folder.name.trim().to_lowercase())
            || matches_special_leaf(target_type, &leaf_lower)
        {
            let leaf_tier = special_leaf_priority(target_type, &leaf_lower);
            let name_tier = if leaf_tier > 0 {
                leaf_tier
            } else {
                special_leaf_priority(target_type, &folder.name.trim().to_lowercase())
            };
            db_candidates.push(SentFolderCandidate {
                is_primary_scope: is_primary_sent_scope(&folder.remote_name),
                remote_name: folder.remote_name,
                is_special_use,
                msg_count,
                last_synced_uid: folder.last_synced_uid,
                name_tier,
            });
        }
    }

    let mut targets = match timeout(Duration::from_secs(15), imap.list_folders()).await {
        Ok(Ok(remote_folders)) => {
            let live_candidates: Vec<SentFolderCandidate> = remote_folders
                .into_iter()
                .filter(|rf| {
                    let (_, leaf) = split_decoded_mailbox_path(&rf.remote_name);
                    rf.selectable
                        && (rf.folder_type == target_type
                            || matches_special_leaf(target_type, &leaf.to_lowercase()))
                })
                .map(|rf| {
                    let (db_special, msg_count, last_synced_uid) = db_by_remote
                        .get(&rf.remote_name)
                        .copied()
                        .unwrap_or((false, 0, 0));
                    let (_, leaf) = split_decoded_mailbox_path(&rf.remote_name);
                    let leaf_tier = special_leaf_priority(target_type, &leaf.to_lowercase());
                    let name_tier = if leaf_tier > 0 {
                        leaf_tier
                    } else {
                        special_leaf_priority(target_type, &rf.name.trim().to_lowercase())
                    };
                    SentFolderCandidate {
                        is_primary_scope: is_primary_sent_scope(&rf.remote_name),
                        remote_name: rf.remote_name,
                        is_special_use: rf.has_special_use || db_special,
                        msg_count,
                        last_synced_uid,
                        name_tier,
                    }
                })
                .collect();
            if live_candidates.is_empty() {
                rank_sent_candidates(db_candidates)
            } else {
                rank_sent_candidates(live_candidates)
            }
        }
        _ => rank_sent_candidates(db_candidates),
    };

    if let Some(hint) = hinted
        .map(str::trim)
        .filter(|s| !s.is_empty() && !targets.iter().any(|t| t == s))
    {
        targets.push(hint.to_owned());
    }
    targets
}

async fn execute_action<I, S>(
    db: &Database,
    account_id: &str,
    imap: &mut I,
    smtp: &S,
    crypto_engine: Option<Arc<dyn CryptoProviderExt>>,
    action: SyncAction,
) -> CoreResult<()>
where
    I: ImapClient + ?Sized,
    S: SmtpClient + ?Sized,
{
    match action {
        SyncAction::SendEmail(payload) => {
            let protected = match (payload.protected_rfc822, payload.protection) {
                (Some(encoded), Some(options)) if options.active() => {
                    use base64::Engine;
                    let bytes = base64::engine::general_purpose::STANDARD.decode(encoded)
                        .map_err(|_| CoreError::InvalidInput("Повреждено защищённое письмо".into()))?;
                    let valid = crate::core::crypto::wire::detect(&bytes).is_some_and(|info| {
                        info.scheme == options.scheme() && info.is_encrypted == options.encrypted()
                            && (info.is_encrypted || info.is_signed)
                    });
                    if !valid {
                        return Err(CoreError::InvalidInput("Защита письма не соответствует параметрам отправки".into()));
                    }
                    Some(bytes)
                }
                (Some(_), _) => return Err(CoreError::InvalidInput("Не указана защита письма".into())),
                (None, Some(options)) if options.active() => {
                    let engine = crypto_engine.ok_or_else(|| CoreError::InvalidInput(
                        "Защита почты недоступна. Отправка остановлена.".into()))?;
                    let protected = WireEngine::new(engine)
                        .protect(&payload.email, &payload.email.from, options)
                        .await.map_err(|err| CoreError::InvalidInput(err.to_string()))?;
                    Some(protected.rfc822_bytes)
                }
                _ => None,
            };

            let formatted_rfc822 = timeout(Duration::from_secs(90), async {
                if let Some(bytes) = protected {
                    smtp.send_email_raw(&payload.email, &bytes).await?;
                    Ok(bytes)
                } else {
                    smtp.send_email(&payload.email).await
                }
            }).await.map_err(|_| CoreError::DeliveryUnknown(
                "SMTP не подтвердил отправку. Проверьте доставку перед повторной отправкой.".into()
            ))??;

            let mut copy_error = None;

            // SMTP has already delivered the email; post-send housekeeping must not trigger
            // duplicate SMTP retries if APPEND or local draft cleanup fails.
            let sent_targets = resolve_special_append_targets(
                db,
                account_id,
                imap,
                FolderType::Sent,
                payload.sent_folder_remote.as_deref(),
            )
            .await;
            for sent_folder in sent_targets {
                let append = imap.append_message(&sent_folder, Some(r"(\Seen)"), &formatted_rfc822);
                match timeout(Duration::from_secs(30), append).await {
                    Ok(Ok(())) => {
                        copy_error = None;
                        break;
                    }
                    Ok(Err(err)) => {
                        warn!(
                            account_id = %account_id,
                            folder = %sent_folder,
                            error = %err,
                            "IMAP APPEND to Sent folder failed"
                        );
                        copy_error = Some(err.to_string());
                    }
                    Err(_) => {
                        copy_error = Some("сервер IMAP не ответил за 30 секунд".into());
                        break;
                    }
                }
            }

            if let Some(draft_id) = payload.draft_message_id {
                let delete_res = db
                    .with_tx_async(move |tx| {
                        let remote_info: Option<(String, Option<i64>)> = tx
                            .query_row(
                                "SELECT f.remote_name, m.remote_uid
                                 FROM messages m
                                 JOIN folders f ON f.id = m.folder_id
                                 WHERE m.id = ?1",
                                params![&draft_id],
                                |row| Ok((row.get(0)?, row.get(1)?)),
                            )
                            .optional()?;
                        match delete_message(tx, &draft_id) {
                            Ok(()) | Err(CoreError::NotFound(_)) => Ok(remote_info),
                            Err(err) => Err(err),
                        }
                    })
                    .await;
                match delete_res {
                    Ok(Some((folder_remote, Some(uid_i64)))) => {
                        if let Ok(uid) = u32::try_from(uid_i64) {
                            let _ = timeout(
                                Duration::from_secs(15),
                                imap.delete_message(&folder_remote, uid),
                            )
                            .await;
                        }
                    }
                    Ok(_) => {}
                    Err(err) => {
                        warn!(error = %err, "SMTP send succeeded, but local draft deletion failed");
                    }
                }
            }
            if let Some(message) = copy_error {
                return Err(CoreError::SentCopy(message));
            }
            Ok(())
        }
        SyncAction::SetRead(payload) => {
            debug!(
                account_id = %account_id,
                folder = %payload.folder_remote,
                remote_uid = payload.remote_uid,
                is_read = payload.is_read,
                "syncing IMAP Seen flag"
            );
            imap.set_flags(
                &payload.folder_remote,
                payload.remote_uid,
                Some(payload.is_read),
                None,
                None,
            )
            .await
        }
        SyncAction::SetFlagged(payload) => {
            imap.set_flags(
                &payload.folder_remote,
                payload.remote_uid,
                None,
                Some(payload.is_flagged),
                None,
            )
            .await
        }
        SyncAction::SetPinned(payload) => {
            imap.set_flags(
                &payload.folder_remote,
                payload.remote_uid,
                None,
                None,
                Some(payload.is_pinned),
            )
            .await
        }
        SyncAction::MoveMessage(payload) => {
            imap.move_message(
                &payload.from_folder_remote,
                payload.remote_uid,
                &payload.to_folder_remote,
            )
            .await
        }
        SyncAction::CopyMessage(payload) => {
            imap.copy_message(
                &payload.from_folder_remote,
                payload.remote_uid,
                &payload.to_folder_remote,
            )
            .await
        }
        SyncAction::DeleteMessage(payload) => {
            imap.delete_message(&payload.folder_remote, payload.remote_uid)
                .await
        }
        SyncAction::SyncDraft(payload) => {
            for old_msg_id in payload.superseded_message_ids {
                let acc = account_id.to_owned();
                let keep_id = payload.draft_message_id.clone();
                let stale_rows: Vec<(String, String, Option<i64>)> = db
                    .with_conn_async(move |conn| {
                        let mut stmt = conn.prepare(
                            "SELECT m.id, f.remote_name, m.remote_uid
                             FROM messages m
                             JOIN folders f ON f.id = m.folder_id
                             WHERE m.account_id = ?1
                               AND m.message_id_header = ?2
                               AND m.id <> ?3",
                        )?;
                        let rows = stmt.query_map(params![acc, old_msg_id, keep_id], |r| {
                            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                        })?;
                        let mut out = Vec::new();
                        for r in rows {
                            out.push(r?);
                        }
                        Ok(out)
                    })
                    .await
                    .unwrap_or_default();
                for (stale_id, folder_remote, remote_uid) in stale_rows {
                    if let Some(uid) = remote_uid.and_then(|u| u32::try_from(u).ok()) {
                        let _ = timeout(
                            Duration::from_secs(15),
                            imap.delete_message(&folder_remote, uid),
                        )
                        .await;
                    }
                    let _ = db
                        .with_tx_async(move |tx| match delete_message(tx, &stale_id) {
                            Ok(()) | Err(CoreError::NotFound(_)) => Ok(()),
                            Err(err) => Err(err),
                        })
                        .await;
                }
            }

            let draft_id = payload.draft_message_id.clone();
            let expected_id = payload.expected_message_id_header.clone();
            let current = db
                .with_conn_async(move |conn| {
                    let detail = match get_message_detail(conn, &draft_id) {
                        Ok(d) => d,
                        Err(CoreError::NotFound(_)) => return Ok(None),
                        Err(err) => return Err(err),
                    };
                    let folder = get_folder(conn, &detail.header.folder_id)?;
                    Ok(Some((detail, folder)))
                })
                .await?;
            let Some((detail, folder)) = current else {
                return Ok(());
            };
            if folder.folder_type != FolderType::Drafts
                || detail.draft_protection.as_ref().is_some_and(|o| o.encrypted())
                || detail.header.remote_uid.is_some()
                || detail.header.message_id_header.as_deref() != Some(expected_id.as_str())
            {
                return Ok(());
            }

            let raw_rfc822 = crate::core::export::build_draft_eml_bytes(&detail)?;
            let mut drafts_targets = resolve_special_append_targets(
                db,
                account_id,
                imap,
                FolderType::Drafts,
                payload.drafts_folder_remote.as_deref(),
            )
            .await;
            if drafts_targets.is_empty() {
                drafts_targets.push("Drafts".to_owned());
            }

            let mut last_err = None;
            for target in drafts_targets {
                match timeout(
                    Duration::from_secs(30),
                    imap.append_message(&target, Some(r"(\Draft \Seen)"), &raw_rfc822),
                )
                .await
                {
                    Ok(Ok(())) => return Ok(()),
                    Ok(Err(err)) => {
                        warn!(
                            account_id = %account_id,
                            folder = %target,
                            error = %err,
                            "IMAP APPEND to Drafts folder failed"
                        );
                        last_err = Some(err);
                    }
                    Err(_) => {
                        return Err(CoreError::Imap(
                            "сервер IMAP не ответил за 30 секунд при сохранении черновика".into(),
                        ));
                    }
                }
            }
            Err(last_err.unwrap_or_else(|| {
                CoreError::Imap("не удалось сохранить черновик на сервере".into())
            }))
        }
    }
}
