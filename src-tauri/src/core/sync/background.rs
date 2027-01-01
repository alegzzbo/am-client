use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::sleep;
use tracing::{debug, info, warn};

use crate::core::db::folders::total_unread_count;
use crate::core::db::messages::unsnooze_due_messages;
use crate::core::db::now_unix_secs;
use crate::core::db::sync_queue::fetch_ready_sync_items;
use crate::core::error::{CoreError, CoreResult};
use crate::core::events::{NewMessagesEvent, SyncErrorEvent, SyncEventSink};
use crate::core::export::{BackupReport, prune_old_backups};
use crate::core::imap::{AsyncImapClient, IdleOutcome, ImapClient};
use crate::core::service::MailService;
use crate::core::sync::BackoffConfig;

/// Tuning parameters for background IMAP IDLE, polling fallback, queue processing, and snooze wakeups.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackgroundWorkerConfig {
    /// Interval for checking due snoozed messages, pending `sync_queue`, and newly added accounts.
    pub maintenance_interval_secs: u64,
    /// RFC 2177 keepalive duration for a single IDLE command (typically <= 29 min; default 15 min).
    pub idle_timeout_secs: u64,
    /// Reconnect exponential backoff configuration on IDLE network disconnects.
    pub reconnect_backoff: BackoffConfig,
    /// Interval for automatic rotating hot SQLite backups (`0` disables auto-backup; default 24h).
    pub auto_backup_interval_secs: u64,
    /// Maximum number of rotating backup files to retain on disk.
    pub auto_backup_keep_count: usize,
}

impl Default for BackgroundWorkerConfig {
    fn default() -> Self {
        Self {
            maintenance_interval_secs: 30,
            idle_timeout_secs: 15 * 60,
            reconnect_backoff: BackoffConfig {
                base_delay_secs: 5,
                max_delay_secs: 300,
                max_retries: i64::MAX,
            },
            auto_backup_interval_secs: 24 * 60 * 60,
            auto_backup_keep_count: 5,
        }
    }
}

/// Handle returned by [`spawn_background_workers`] to shut down all background loops cleanly.
pub struct BackgroundWorkerHandle {
    shutdown_tx: watch::Sender<bool>,
}

impl BackgroundWorkerHandle {
    pub fn shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
    }
}

impl Drop for BackgroundWorkerHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Summary of one periodic maintenance tick (unsnooze + ready queue account discovery).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MaintenanceTickReport {
    pub unsnoozed_messages: usize,
    pub accounts_with_ready_queue: Vec<String>,
    pub total_unread: i64,
}

/// Executes a deterministic maintenance pass (unsnooze due messages + identify accounts with ready
/// `sync_queue` items + broadcast total unread count). Easily testable without network servers.
pub async fn run_maintenance_tick(
    service: &MailService,
    sink: &dyn SyncEventSink,
    now_ts: i64,
) -> CoreResult<MaintenanceTickReport> {
    let woken = service
        .db()
        .with_tx_async(move |tx| unsnooze_due_messages(tx, now_ts))
        .await?;

    if !woken.is_empty() {
        for msg in &woken {
            sink.emit_new_messages(NewMessagesEvent {
                account_id: msg.account_id.clone(),
                folder_id: msg.folder_id.clone(),
                folder_name: "Отложенные".to_owned(),
                count: 1,
            });
        }
    }

    let accounts = service.list_accounts().await?;
    let mut ready_accounts = Vec::new();
    for acc in accounts {
        let acc_id = acc.id.clone();
        let ready = service
            .db()
            .with_conn_async(move |conn| fetch_ready_sync_items(conn, &acc_id, now_ts, 1))
            .await?;
        if !ready.is_empty() {
            ready_accounts.push(acc.id);
        }
    }

    let total_unread = service.db().with_conn_async(total_unread_count).await?;
    sink.emit_total_unread_changed(total_unread);

    Ok(MaintenanceTickReport {
        unsnoozed_messages: woken.len(),
        accounts_with_ready_queue: ready_accounts,
        total_unread,
    })
}

/// Runs a rotating hot SQLite backup (`VACUUM INTO`) when `interval_secs` has elapsed since `last_backup_ts`.
pub async fn run_scheduled_backup_if_due(
    service: &MailService,
    now_ts: i64,
    last_backup_ts: Option<i64>,
    interval_secs: u64,
    keep_latest: usize,
) -> CoreResult<Option<BackupReport>> {
    if interval_secs == 0 {
        return Ok(None);
    }
    if let Some(prev) = last_backup_ts {
        if now_ts.saturating_sub(prev) < i64::try_from(interval_secs).unwrap_or(i64::MAX) {
            return Ok(None);
        }
    }
    let report = service.backup_database(None).await?;
    let backups_dir = service
        .attachments_dir()
        .parent()
        .unwrap_or(service.attachments_dir().as_path())
        .join("backups");
    let _ = tokio::task::spawn_blocking(move || prune_old_backups(&backups_dir, keep_latest)).await;
    Ok(Some(report))
}

// Recalculate after every insert/cancellation, including scheduled mail restored at startup.
// Ignore expired deadlines already covered by this tick to avoid spinning if offline.
fn next_send_delay(conn: &rusqlite::Connection, tick: i64, now: std::time::SystemTime, interval: Duration) -> CoreResult<Duration> {
    let due: Option<i64> = conn.query_row(
        "SELECT MIN(next_retry_at) FROM sync_queue
         WHERE status = 'pending' AND action_type = 'send_email' AND next_retry_at > ?1",
        [tick], |r| r.get(0),
    )?;
    Ok(due.and_then(|ts| u64::try_from(ts).ok())
        .and_then(|ts| std::time::UNIX_EPOCH.checked_add(Duration::from_secs(ts)))
        .map(|deadline| deadline.duration_since(now).unwrap_or_default().min(interval))
        .unwrap_or(interval))
}

#[test]
fn send_deadline_wakes_before_maintenance_and_respects_cancellation() {
    let db = crate::core::db::Database::open_in_memory().expect("database");
    db.with_conn(|conn| {
        conn.execute_batch("CREATE TEMP TABLE sync_queue(status TEXT, action_type TEXT, next_retry_at INTEGER)")?;
        conn.execute("INSERT INTO sync_queue VALUES (?1, ?2, ?3)", rusqlite::params!["pending", "send_email", 107])?;
        let now = std::time::UNIX_EPOCH + Duration::from_millis(100_500);
        let normal = Duration::from_secs(30);
        assert_eq!(next_send_delay(conn, 100, now, normal)?, Duration::from_millis(6500));
        assert_eq!(next_send_delay(conn, 100, now + Duration::from_secs(7), normal)?, Duration::ZERO);
        conn.execute("DELETE FROM sync_queue WHERE next_retry_at = ?1", [107])?;
        assert_eq!(next_send_delay(conn, 100, now, normal)?, normal);
        Ok(())
    }).expect("deadline test");
}

/// Spawns the background supervisor handling periodic `sync_queue` processing, `snoozed_until_ts`
/// wakeups, and per-account `IMAP IDLE` (with auto-reconnect and polling fallback) on the
/// current Tokio runtime.
pub fn spawn_background_workers(
    service: Arc<MailService>,
    sink: Arc<dyn SyncEventSink>,
    config: BackgroundWorkerConfig,
) -> BackgroundWorkerHandle {
    spawn_background_workers_on(&tokio::runtime::Handle::current(), service, sink, config)
}

/// Spawns the background supervisor on an explicit Tokio runtime [`tokio::runtime::Handle`],
/// safe to call from synchronous GUI setup threads (such as Tauri's `.setup()` hook).
pub fn spawn_background_workers_on(
    handle: &tokio::runtime::Handle,
    service: Arc<MailService>,
    sink: Arc<dyn SyncEventSink>,
    config: BackgroundWorkerConfig,
) -> BackgroundWorkerHandle {
    let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
    let root_shutdown_rx = shutdown_rx.clone();
    let mut outbox = service.outbox_changed.subscribe();

    if config.auto_backup_interval_secs > 0 {
        let backup_service = Arc::clone(&service);
        let mut stop = shutdown_rx.clone();
        handle.spawn(async move {
            let dir = backup_service.attachments_dir().parent()
                .unwrap_or(backup_service.attachments_dir()).join("backups");
            let mut last = tokio::task::spawn_blocking(move || {
                std::fs::read_dir(dir).ok()?.flatten().filter_map(|entry| {
                    let name = entry.file_name();
                    let ts = name.to_str()?.strip_prefix("am-client-backup-")?
                        .strip_suffix(".db")?.parse::<i64>().ok()?;
                    (ts <= now_unix_secs() && entry.metadata().ok()?.len() != 0).then_some(ts)
                }).max()
            }).await.ok().flatten();
            let mut wait = 60;
            loop {
                tokio::select! {
                    _ = stop.changed() => break,
                    _ = sleep(Duration::from_secs(wait)) => {}
                }
                match run_scheduled_backup_if_due(
                    &backup_service, now_unix_secs(), last, config.auto_backup_interval_secs,
                    config.auto_backup_keep_count,
                ).await {
                    Ok(Some(report)) => {
                        last = Some(report.created_at);
                        info!(bytes = report.size_bytes, "automatic SQLite backup completed");
                    }
                    Ok(None) => {}
                    Err(err) => warn!(error = %err, "automatic SQLite backup failed"),
                }
                wait = config.auto_backup_interval_secs.clamp(1, 300);
            }
        });
    }

    handle.spawn(async move {
        let mut watched_accounts: HashSet<String> = HashSet::new();
        let interval = Duration::from_secs(config.maintenance_interval_secs.max(1));

        loop {
            if *shutdown_rx.borrow() {
                break;
            }

            // 1. Discover any new accounts and spawn dedicated IMAP IDLE / poll loops for them.
            if let Ok(accounts) = service.list_accounts().await {
                for acc in accounts {
                    if watched_accounts.insert(acc.id.clone()) {
                        let svc = Arc::clone(&service);
                        let ev_sink = Arc::clone(&sink);
                        let acc_shutdown = root_shutdown_rx.clone();
                        let acc_id = acc.id;
                        tokio::spawn(async move {
                            run_account_idle_loop(svc, acc_id, config, ev_sink, acc_shutdown).await;
                        });
                    }
                }
            }

            // 2. Wake due snoozed messages & process pending sync_queue batches.
            outbox.borrow_and_update();
            let tick = now_unix_secs();
            match run_maintenance_tick(&service, sink.as_ref(), tick).await {
                Ok(report) => {
                    for acc_id in report.accounts_with_ready_queue {
                        if *shutdown_rx.borrow() {
                            break;
                        }
                        if let Err(err) = service
                            .process_ready_queue(&acc_id, None, None, sink.as_ref())
                            .await
                        {
                            debug!(account_id = %acc_id, error = %err, "background queue drain deferred");
                        }
                    }
                }
                Err(err) => {
                    warn!(error = %err, "background maintenance tick failed");
                }
            }

            let delay = service.db().with_conn_async(move |conn| {
                next_send_delay(conn, tick, std::time::SystemTime::now(), interval)
            }).await.unwrap_or(interval);
            tokio::select! {
                _ = sleep(delay) => {}
                _ = outbox.changed() => {}
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                }
            }
        }
        info!("background sync supervisor stopped");
    });

    BackgroundWorkerHandle { shutdown_tx }
}

/// Runs an IMAP IDLE loop for a single account with automatic exponential backoff reconnect
/// and automatic fallback to periodic polling when IDLE is unavailable.
pub async fn run_account_idle_loop(
    service: Arc<MailService>,
    account_id: String,
    config: BackgroundWorkerConfig,
    sink: Arc<dyn SyncEventSink>,
    shutdown_rx: watch::Receiver<bool>,
) {
    let mut changed = service.schedule_changed.subscribe();
    let mut stop = shutdown_rx.clone();
    let mut failures = 0_i64;
    let mut idle = None;
    loop {
        changed.borrow_and_update();
        if *shutdown_rx.borrow() {
            return;
        }
        let Ok(accounts) = service.list_accounts().await else { return };
        if !accounts.iter().any(|a| a.id == account_id) {
            return;
        }
        let Ok(prefs) = service.get_notification_settings(None).await else { return };
        if prefs.sync_interval_minutes == 0 {
            idle = None;
            tokio::select! {
                _ = stop.changed() => return,
                _ = changed.changed() => continue,
            }
        }

        // Run immediately on startup, after a settings change and on each timer/IDLE event.
        let result = service.sync_account_now(
            &account_id, None, None, None, sink.as_ref(),
        ).await;
        // A missing login or rejected refresh token needs user action. Do not
        // replay a rejected token on every reconnect while other mailboxes sync.
        if let Err(err @ CoreError::SignInRequired(_)) = &result {
            idle = None;
            sink.emit_sync_error(SyncErrorEvent {
                account_id: account_id.clone(),
                message: err.to_string(),
            });
            tokio::select! {
                _ = stop.changed() => return,
                _ = changed.changed() => continue,
            }
        }
        let interval = Duration::from_secs(u64::from(prefs.sync_interval_minutes) * 60);
        let delay = if let Err(err) = result {
            idle = None;
            let seconds = config.reconnect_backoff.delay_secs(failures).max(5);
            failures = failures.saturating_add(1);
            warn!(account_id = %account_id, error = %err, "background sync failed");
            interval.min(Duration::from_secs(seconds as u64))
        } else {
            failures = 0;
            interval
        };
        let deadline = tokio::time::Instant::now() + delay;
        let wait_for_push = async {
            if failures != 0 {
                return;
            }
            if idle.is_none() {
                let Ok(cfg) = service.build_account_imap_config(&account_id, None).await else { return };
                let Ok(client) = AsyncImapClient::connect(&cfg).await else { return };
                idle = Some(client);
            }
            let Some(client) = idle.as_mut() else { return };
            if !client.supports_idle() {
                let _ = client.logout().await;
                idle = None;
                return;
            }
            loop {
                let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                if remaining.is_zero() { return; }
                let timeout = remaining.min(Duration::from_secs(config.idle_timeout_secs.max(10)));
                let mut stop = shutdown_rx.clone();
                match client.idle_once("INBOX", timeout, &mut stop).await {
                    Ok(IdleOutcome::Timeout) => continue,
                    Ok(IdleOutcome::NewData) => return,
                    _ => {
                        idle = None;
                        return;
                    }
                }
            }
        };
        // Changing the interval interrupts the wait, never an in-flight queue or DB write.
        tokio::select! {
            _ = stop.changed() => return,
            _ = changed.changed() => { idle = None; }
            _ = tokio::time::sleep_until(deadline) => { idle = None; }
            _ = wait_for_push => {
                if idle.is_none() {
                    tokio::select! {
                        _ = stop.changed() => return,
                        _ = changed.changed() => {},
                        _ = tokio::time::sleep_until(deadline) => {},
                    }
                }
            }
        }
    }
}
