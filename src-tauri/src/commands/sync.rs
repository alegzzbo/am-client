use tauri::{AppHandle, State};

use crate::commands::AppState;
use crate::commands::dto::{CommandError, ProcessQueueRequest, SyncAccountRequest};
use crate::commands::events::TauriEventSink;
use crate::core::service::{ManualSyncResult, SyncStatusSummary};
use crate::core::sync::QueueRunReport;

#[tauri::command]
pub async fn sync_account_now(
    app: AppHandle,
    state: State<'_, AppState>,
    request: SyncAccountRequest,
) -> Result<ManualSyncResult, CommandError> {
    let sink = TauriEventSink::new(app);
    state
        .service
        .sync_account_now(
            &request.account_id,
            request.max_messages_per_folder,
            request.imap_security,
            request.smtp_security,
            &sink,
        )
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn process_queue_now(
    app: AppHandle,
    state: State<'_, AppState>,
    request: ProcessQueueRequest,
) -> Result<QueueRunReport, CommandError> {
    let sink = TauriEventSink::new(app);
    state
        .service
        .process_queue_now(
            &request.account_id,
            request.imap_security,
            request.smtp_security,
            &sink,
        )
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn get_sync_status(
    state: State<'_, AppState>,
    account_id: String,
) -> Result<SyncStatusSummary, CommandError> {
    state
        .service
        .get_sync_status(&account_id)
        .await
        .map_err(Into::into)
}
