use tauri::{AppHandle, State};

use crate::commands::AppState;
use crate::commands::dto::{
    CommandError, DeleteMessageRequest, MoveMessageRequest, SetFlaggedRequest, SetPinnedRequest,
    SetReadRequest, SetSnoozedRequest,
};
use crate::commands::events::TauriEventSink;
use crate::core::db::models::{Folder, MessageDetail, MessageHeader, SearchHit, SyncQueueItem};
use crate::core::service::{
    AttachmentPayload, DeleteMessageResult, ListMessagesRequest, MessagePage, SaveDraftRequest,
    SearchMessagesRequest, SendEmailRequest,
};

#[tauri::command]
pub async fn list_folders(
    state: State<'_, AppState>,
    account_id: String,
) -> Result<Vec<Folder>, CommandError> {
    state
        .service
        .list_folders(&account_id)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn list_messages(
    state: State<'_, AppState>,
    request: ListMessagesRequest,
) -> Result<MessagePage, CommandError> {
    state
        .service
        .list_messages(request)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn search_messages(
    state: State<'_, AppState>,
    request: SearchMessagesRequest,
) -> Result<Vec<SearchHit>, CommandError> {
    state
        .service
        .search_messages(request)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn get_message_detail(
    state: State<'_, AppState>,
    message_id: String,
) -> Result<MessageDetail, CommandError> {
    state
        .service
        .get_message_detail(&message_id)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn list_thread_messages(
    state: State<'_, AppState>,
    account_id: String,
    thread_id: String,
) -> Result<Vec<MessageHeader>, CommandError> {
    state
        .service
        .list_thread_messages(&account_id, &thread_id)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn save_draft(
    state: State<'_, AppState>,
    request: SaveDraftRequest,
) -> Result<MessageDetail, CommandError> {
    state
        .service
        .save_draft(request)
        .await
        .map_err(Into::into)
}

async fn load_file(state: &AppState, id: &str) -> Result<Vec<u8>, CommandError> {
    let payload = state.service.get_attachment(id).await?;
    payload.bytes.ok_or_else(|| CommandError {
        code: "not_found".into(),
        message: "Вложение недоступно локально и на сервере".into(),
    })
}

#[tauri::command]
pub async fn preview_attached_email(
    state: State<'_, AppState>,
    attachment_id: String,
) -> Result<crate::core::mime::ParsedEmail, CommandError> {
    let data = load_file(&state, &attachment_id).await?;
    let mut mail = crate::core::mime::parse_eml_async(data).await?;
    // Send only metadata over JSON. Fetch individual parts via binary IPC on demand.
    for file in &mut mail.attachments {
        file.data = Vec::new();
    }
    Ok(mail)
}

#[tauri::command]
pub async fn attachment_bytes(
    state: State<'_, AppState>,
    attachment_id: String,
    nested_index: Option<usize>,
) -> Result<tauri::ipc::Response, CommandError> {
    let mut data = load_file(&state, &attachment_id).await?;
    if let Some(index) = nested_index {
        let mail = crate::core::mime::parse_eml_async(data).await?;
        data = mail.attachments.into_iter().nth(index).ok_or_else(|| CommandError {
            code: "not_found".into(),
            message: "Файл не найден во вложенном письме".into(),
        })?.data;
    }
    Ok(tauri::ipc::Response::new(data))
}

#[tauri::command]
pub async fn get_attachment(
    state: State<'_, AppState>,
    attachment_id: String,
) -> Result<AttachmentPayload, CommandError> {
    state
        .service
        .get_attachment(&attachment_id)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn send_email(
    app: AppHandle,
    state: State<'_, AppState>,
    request: SendEmailRequest,
) -> Result<SyncQueueItem, CommandError> {
    let sink = TauriEventSink::new(app);
    let mut item = state.service.send_email(request, &sink).await?;
    // The composer needs the queue ID for Undo, not a second copy of every attachment.
    item.payload_json = "{}".into();
    Ok(item)
}

#[tauri::command]
pub async fn set_message_read(
    app: AppHandle,
    state: State<'_, AppState>,
    request: SetReadRequest,
) -> Result<MessageHeader, CommandError> {
    let sink = TauriEventSink::new(app);
    state
        .service
        .set_message_read(&request.message_id, request.is_read, &sink)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn set_message_flagged(
    app: AppHandle,
    state: State<'_, AppState>,
    request: SetFlaggedRequest,
) -> Result<MessageHeader, CommandError> {
    let sink = TauriEventSink::new(app);
    state
        .service
        .set_message_flagged(&request.message_id, request.is_flagged, &sink)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn set_message_pinned(
    app: AppHandle,
    state: State<'_, AppState>,
    request: SetPinnedRequest,
) -> Result<MessageHeader, CommandError> {
    let sink = TauriEventSink::new(app);
    state
        .service
        .set_message_pinned(&request.message_id, request.is_pinned, &sink)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn set_message_snoozed(
    state: State<'_, AppState>,
    request: SetSnoozedRequest,
) -> Result<MessageHeader, CommandError> {
    state
        .service
        .set_message_snoozed(&request.message_id, request.snoozed_until_ts)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn move_message(
    app: AppHandle,
    state: State<'_, AppState>,
    request: MoveMessageRequest,
) -> Result<MessageHeader, CommandError> {
    let sink = TauriEventSink::new(app);
    state
        .service
        .move_message(&request.message_id, &request.target_folder_id, &sink)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn delete_message(
    app: AppHandle,
    state: State<'_, AppState>,
    request: DeleteMessageRequest,
) -> Result<DeleteMessageResult, CommandError> {
    let sink = TauriEventSink::new(app);
    state
        .service
        .delete_message(&request.message_id, request.permanent, &sink)
        .await
        .map_err(Into::into)
}
