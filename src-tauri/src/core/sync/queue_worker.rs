use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::time::{timeout, Duration};
use tracing::{debug, warn};

use crate::core::crypto::{CryptoProviderExt, WireEngine};
use crate::core::db::Database;
use crate::core::db::messages::delete_message;
use crate::core::db::models::SyncStatus;
use crate::core::db::sync_queue::{
    fetch_ready_sync_items, mark_completed, mark_retry_or_failed, try_claim,
};
use crate::core::error::{CoreError, CoreResult};
use crate::core::imap::ImapClient;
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
        let exec_result = if matches!(action, SyncAction::SendEmail(_)) {
            execute_action(db, imap, smtp, crypto_engine.clone(), action).await
        } else {
            match timeout(Duration::from_secs(45), execute_action(db, imap, smtp, crypto_engine.clone(), action)).await {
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

async fn execute_action<I, S>(
    db: &Database,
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
            // Determine sender email from the From address
            let sender_email = payload.email.from.trim().to_string();
            
            // Protect the email if crypto is requested
            let (formatted_rfc822, _protected) = if let Some(ref protection) = payload.protection {
                // Crypto protection requested
                if let Some(ref engine) = crypto_engine {
                    let wire = WireEngine::new(engine.clone());
                    let protected_email = wire.protect(&payload.email, &sender_email, protection.clone()).await
                        .map_err(|e| CoreError::Sync(e.to_string()))?;
                    (protected_email.rfc822_bytes, true)
                } else {
                    // No crypto engine available, fall back to plain
                    let message = crate::core::smtp::build_lettre_message(&payload.email)?;
                    (message.formatted(), false)
                }
            } else {
                // No protection requested
                let message = crate::core::smtp::build_lettre_message(&payload.email)?;
                (message.formatted(), false)
            };

            let mut copy_error = None;

            // Send via SMTP
            timeout(Duration::from_secs(90), smtp.send_email_raw(&formatted_rfc822))
                .await.map_err(|_| CoreError::DeliveryUnknown(
                    "SMTP не подтвердил отправку. Проверьте доставку перед повторной отправкой.".into()
                ))??;

            // SMTP has already delivered the email; post-send housekeeping must not trigger
            // duplicate SMTP retries if APPEND or local draft cleanup fails.
            if let Some(sent_folder) = payload
                .sent_folder_remote
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                // Use the same formatted bytes (protected or plain) for Sent folder
                let append = imap.append_message(sent_folder, Some(r"(\Seen)"), &formatted_rfc822);
                match timeout(Duration::from_secs(30), append).await {
                    Ok(Ok(())) => {}
                    Ok(Err(err)) => copy_error = Some(err.to_string()),
                    Err(_) => copy_error = Some("сервер IMAP не ответил за 30 секунд".into()),
                }
            }

            if let Some(draft_id) = payload.draft_message_id {
                let delete_res = db
                    .with_tx_async(move |tx| match delete_message(tx, &draft_id) {
                        Ok(()) | Err(CoreError::NotFound(_)) => Ok(()),
                        Err(err) => Err(err),
                    })
                    .await;
                if let Err(err) = delete_res {
                    warn!(error = %err, "SMTP send succeeded, but local draft deletion failed");
                }
            }
            if let Some(message) = copy_error {
                return Err(CoreError::SentCopy(message));
            }
            Ok(())
        }
        SyncAction::SetRead(payload) => {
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
    }
}
