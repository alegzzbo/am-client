use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};

use crate::commands::AppState;
use crate::commands::dto::CommandError;
use crate::commands::events::TauriEventSink;
use crate::core::calendar::{CalendarEvent, ParsedIcsEvent, RsvpStatus, SaveCalendarEvent};
use crate::core::crypto::MessageCryptoStatus;
use crate::core::db::attachments_fts::{AttachmentIndexReport, AttachmentSearchHit};
use crate::core::db::contacts::{Contact, ContactSuggestion, ImportContactsReport, SaveContact};
use crate::core::db::insights::{AllAttachmentItem, AllAttachmentsFilter, SenderHistoryReport};
use crate::core::db::models::{Folder, MessageDetail};
use crate::core::db::quick_actions::{QuickAction, SaveQuickAction};
use crate::core::db::tags::{NewSavedSearch, SavedSearch, TagSummary};
use crate::core::db::templates::{ReplyTemplate, SaveReplyTemplate, SaveSignature, Signature};
use crate::core::db::workspace::{
    NoteItem, SaveNoteRequest, SaveTaskRequest, TaskItem, TaskStatus, WatchedThread,
};
use crate::core::export::{BackupReport, ExportedEml};
use crate::core::rules::Tag;
use crate::core::service::{BulkActionReport, BulkActionRequest, CancelSendResult};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateTagRequest {
    pub name: String,
    #[serde(default)]
    pub color: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddMessageTagRequest {
    pub message_id: String,
    pub tag_name: String,
    #[serde(default)]
    pub color: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoveMessageTagRequest {
    pub message_id: String,
    pub tag_id: String,
}

#[tauri::command]
pub async fn list_tags(
    state: State<'_, AppState>,
    account_id: Option<String>,
) -> Result<Vec<TagSummary>, CommandError> {
    state.service.list_tags(account_id).await.map_err(Into::into)
}

#[tauri::command]
pub async fn create_tag(
    state: State<'_, AppState>,
    request: CreateTagRequest,
) -> Result<TagSummary, CommandError> {
    state
        .service
        .create_tag(request.name, request.color)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn delete_tag(
    state: State<'_, AppState>,
    tag_id: String,
) -> Result<(), CommandError> {
    state.service.delete_tag(&tag_id).await.map_err(Into::into)
}

#[tauri::command]
pub async fn add_message_tag(
    state: State<'_, AppState>,
    request: AddMessageTagRequest,
) -> Result<Tag, CommandError> {
    state
        .service
        .add_message_tag(&request.message_id, request.tag_name, request.color)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn remove_message_tag(
    state: State<'_, AppState>,
    request: RemoveMessageTagRequest,
) -> Result<(), CommandError> {
    state
        .service
        .remove_message_tag(&request.message_id, &request.tag_id)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn list_saved_searches(
    state: State<'_, AppState>,
    account_id: Option<String>,
) -> Result<Vec<SavedSearch>, CommandError> {
    state
        .service
        .list_saved_searches(account_id)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn create_saved_search(
    state: State<'_, AppState>,
    request: NewSavedSearch,
) -> Result<SavedSearch, CommandError> {
    state
        .service
        .create_saved_search(request)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn delete_saved_search(
    state: State<'_, AppState>,
    id: String,
) -> Result<(), CommandError> {
    state
        .service
        .delete_saved_search(&id)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn bulk_message_action(
    app: AppHandle,
    state: State<'_, AppState>,
    request: BulkActionRequest,
) -> Result<BulkActionReport, CommandError> {
    let sink = TauriEventSink::new(app);
    state
        .service
        .bulk_message_action(request, &sink)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn cancel_pending_send(
    app: AppHandle,
    state: State<'_, AppState>,
    queue_item_id: String,
) -> Result<CancelSendResult, CommandError> {
    let sink = TauriEventSink::new(app);
    state
        .service
        .cancel_pending_send(&queue_item_id, &sink)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn list_reply_templates(
    state: State<'_, AppState>,
    account_id: Option<String>,
) -> Result<Vec<ReplyTemplate>, CommandError> {
    state
        .service
        .list_reply_templates(account_id)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn save_reply_template(
    state: State<'_, AppState>,
    request: SaveReplyTemplate,
) -> Result<ReplyTemplate, CommandError> {
    state
        .service
        .save_reply_template(request)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn delete_reply_template(
    state: State<'_, AppState>,
    id: String,
) -> Result<(), CommandError> {
    state
        .service
        .delete_reply_template(&id)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn list_signatures(
    state: State<'_, AppState>,
    account_id: Option<String>,
) -> Result<Vec<Signature>, CommandError> {
    state
        .service
        .list_signatures(account_id)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn save_signature(
    state: State<'_, AppState>,
    request: SaveSignature,
) -> Result<Signature, CommandError> {
    state
        .service
        .save_signature(request)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn delete_signature(
    state: State<'_, AppState>,
    id: String,
) -> Result<(), CommandError> {
    state
        .service
        .delete_signature(&id)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn export_message_eml(
    state: State<'_, AppState>,
    message_id: String,
) -> Result<ExportedEml, CommandError> {
    state
        .service
        .export_message_eml(&message_id)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn backup_database(
    state: State<'_, AppState>,
    destination_path: Option<String>,
) -> Result<BackupReport, CommandError> {
    state
        .service
        .backup_database(destination_path)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn list_all_attachments(
    state: State<'_, AppState>,
    filter: AllAttachmentsFilter,
) -> Result<Vec<AllAttachmentItem>, CommandError> {
    state
        .service
        .list_all_attachments(filter)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn get_sender_history(
    state: State<'_, AppState>,
    account_id: Option<String>,
    sender_email: String,
    limit: Option<usize>,
) -> Result<SenderHistoryReport, CommandError> {
    state
        .service
        .get_sender_history(account_id, sender_email, limit)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn list_contacts(
    state: State<'_, AppState>,
    query: Option<String>,
) -> Result<Vec<Contact>, CommandError> {
    state.service.list_contacts(query).await.map_err(Into::into)
}

#[tauri::command]
pub async fn save_contact(
    state: State<'_, AppState>,
    request: SaveContact,
) -> Result<Contact, CommandError> {
    state.service.save_contact(request).await.map_err(Into::into)
}

#[tauri::command]
pub async fn delete_contact(
    state: State<'_, AppState>,
    id: String,
) -> Result<(), CommandError> {
    state.service.delete_contact(&id).await.map_err(Into::into)
}

#[tauri::command]
pub async fn suggest_contacts(
    state: State<'_, AppState>,
    account_id: Option<String>,
    query: Option<String>,
    limit: Option<usize>,
) -> Result<Vec<ContactSuggestion>, CommandError> {
    state
        .service
        .suggest_contacts(account_id, query, limit)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn import_contacts_from_history(
    state: State<'_, AppState>,
    account_id: Option<String>,
) -> Result<ImportContactsReport, CommandError> {
    state
        .service
        .import_contacts_from_history(account_id)
        .await
        .map_err(Into::into)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportIcsRequest {
    #[serde(default)]
    pub account_id: Option<String>,
    #[serde(default)]
    pub source_message_id: Option<String>,
    #[serde(default)]
    pub ics_text: Option<String>,
    #[serde(default)]
    pub rsvp_status: Option<RsvpStatus>,
}

#[tauri::command]
pub async fn list_calendar_events(
    state: State<'_, AppState>,
    account_id: Option<String>,
    from_ts: Option<i64>,
    to_ts: Option<i64>,
) -> Result<Vec<CalendarEvent>, CommandError> {
    state
        .service
        .list_calendar_events(account_id, from_ts, to_ts)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn save_calendar_event(
    state: State<'_, AppState>,
    request: SaveCalendarEvent,
) -> Result<CalendarEvent, CommandError> {
    state
        .service
        .save_calendar_event(request)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn set_event_rsvp(
    state: State<'_, AppState>,
    id: String,
    rsvp_status: RsvpStatus,
) -> Result<CalendarEvent, CommandError> {
    state
        .service
        .set_event_rsvp(&id, rsvp_status)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn delete_calendar_event(
    state: State<'_, AppState>,
    id: String,
) -> Result<(), CommandError> {
    state
        .service
        .delete_calendar_event(&id)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn parse_message_ics(
    state: State<'_, AppState>,
    message_id: String,
) -> Result<Vec<ParsedIcsEvent>, CommandError> {
    state
        .service
        .parse_message_ics(&message_id)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn import_ics_events(
    state: State<'_, AppState>,
    request: ImportIcsRequest,
) -> Result<Vec<CalendarEvent>, CommandError> {
    state
        .service
        .import_ics_events(
            request.account_id,
            request.source_message_id,
            request.ics_text,
            request.rsvp_status,
        )
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn list_tasks(
    state: State<'_, AppState>,
    account_id: Option<String>,
) -> Result<Vec<TaskItem>, CommandError> {
    state
        .service
        .list_tasks(account_id)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn save_task(
    state: State<'_, AppState>,
    request: SaveTaskRequest,
) -> Result<TaskItem, CommandError> {
    state.service.save_task(request).await.map_err(Into::into)
}

#[tauri::command]
pub async fn set_task_status(
    state: State<'_, AppState>,
    id: String,
    status: TaskStatus,
) -> Result<TaskItem, CommandError> {
    state
        .service
        .set_task_status(&id, status)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn delete_task(
    state: State<'_, AppState>,
    id: String,
) -> Result<(), CommandError> {
    state.service.delete_task(&id).await.map_err(Into::into)
}

#[tauri::command]
pub async fn list_notes(
    state: State<'_, AppState>,
    account_id: Option<String>,
    query: Option<String>,
) -> Result<Vec<NoteItem>, CommandError> {
    state
        .service
        .list_notes(account_id, query)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn save_note(
    state: State<'_, AppState>,
    request: SaveNoteRequest,
) -> Result<NoteItem, CommandError> {
    state.service.save_note(request).await.map_err(Into::into)
}

#[tauri::command]
pub async fn delete_note(
    state: State<'_, AppState>,
    id: String,
) -> Result<(), CommandError> {
    state.service.delete_note(&id).await.map_err(Into::into)
}

#[tauri::command]
pub async fn set_folder_favorite(
    state: State<'_, AppState>,
    folder_id: String,
    is_favorite: bool,
) -> Result<Folder, CommandError> {
    state
        .service
        .set_folder_favorite(&folder_id, is_favorite)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn reorder_folders(
    state: State<'_, AppState>,
    account_id: String,
    ordered_folder_ids: Vec<String>,
) -> Result<Vec<Folder>, CommandError> {
    state
        .service
        .reorder_folders(&account_id, ordered_folder_ids)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn list_quick_actions(
    state: State<'_, AppState>,
    account_id: Option<String>,
) -> Result<Vec<QuickAction>, CommandError> {
    state
        .service
        .list_quick_actions(account_id)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn save_quick_action(
    state: State<'_, AppState>,
    request: SaveQuickAction,
) -> Result<QuickAction, CommandError> {
    state
        .service
        .save_quick_action(request)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn delete_quick_action(
    state: State<'_, AppState>,
    id: String,
) -> Result<(), CommandError> {
    state
        .service
        .delete_quick_action(&id)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn run_quick_action(
    app: AppHandle,
    state: State<'_, AppState>,
    action_id: String,
    message_ids: Vec<String>,
) -> Result<BulkActionReport, CommandError> {
    let sink = TauriEventSink::new(app);
    state
        .service
        .run_quick_action(&action_id, message_ids, &sink)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn set_thread_watched(
    state: State<'_, AppState>,
    account_id: String,
    thread_id: String,
    subject: String,
    watched: bool,
) -> Result<bool, CommandError> {
    state
        .service
        .set_thread_watched(&account_id, &thread_id, &subject, watched)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn list_watched_threads(
    state: State<'_, AppState>,
    account_id: Option<String>,
) -> Result<Vec<WatchedThread>, CommandError> {
    state
        .service
        .list_watched_threads(account_id)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn index_downloaded_attachments(
    state: State<'_, AppState>,
    account_id: Option<String>,
    limit: Option<usize>,
) -> Result<AttachmentIndexReport, CommandError> {
    state
        .service
        .index_downloaded_attachments(account_id, limit)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn search_attachments_text(
    state: State<'_, AppState>,
    account_id: Option<String>,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<AttachmentSearchHit>, CommandError> {
    state
        .service
        .search_attachments_text(account_id, query, limit)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn inspect_message_crypto(
    state: State<'_, AppState>,
    message_id: String,
) -> Result<MessageCryptoStatus, CommandError> {
    state
        .service
        .inspect_message_crypto(&message_id)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn import_eml_into_folder(
    state: State<'_, AppState>,
    account_id: String,
    folder_id: String,
    raw_bytes: Vec<u8>,
) -> Result<MessageDetail, CommandError> {
    state
        .service
        .import_eml_into_folder(&account_id, &folder_id, raw_bytes)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn import_vcards(
    state: State<'_, AppState>,
    raw_vcf: String,
) -> Result<ImportContactsReport, CommandError> {
    state
        .service
        .import_vcards(raw_vcf)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn export_vcards(state: State<'_, AppState>) -> Result<String, CommandError> {
    state.service.export_vcards().await.map_err(Into::into)
}

#[tauri::command]
pub async fn export_calendar_ics(
    state: State<'_, AppState>,
    account_id: Option<String>,
) -> Result<String, CommandError> {
    state
        .service
        .export_calendar_ics(account_id)
        .await
        .map_err(Into::into)
}
