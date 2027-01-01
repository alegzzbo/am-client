use serde::{Deserialize, Serialize};

/// Event channel names shared between core event models and the Tauri `Emitter` bridge.
pub const EVENT_SYNC_PROGRESS: &str = "mail:sync-progress";
pub const EVENT_NEW_MESSAGES: &str = "mail:new-messages";
pub const EVENT_QUEUE_UPDATED: &str = "mail:queue-updated";
pub const EVENT_SYNC_ERROR: &str = "mail:sync-error";
pub const EVENT_DESKTOP_NOTIFICATION: &str = "mail:desktop-notification";
pub const EVENT_UNREAD_COUNT_UPDATED: &str = "mail:unread-count-updated";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncStage {
    Started,
    QueueProcessed,
    FoldersSynced,
    Downloading,
    FolderSynced,
    Completed,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncProgressEvent {
    pub account_id: String,
    pub stage: SyncStage,
    pub folder_name: Option<String>,
    pub processed_folders: usize,
    pub total_folders: usize,
    pub fetched_messages: usize,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewMessagesEvent {
    pub account_id: String,
    pub folder_id: String,
    pub folder_name: String,
    pub count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueUpdatedEvent {
    pub account_id: String,
    #[serde(default)]
    pub released_send_ids: Vec<String>,
    pub pending_count: usize,
    pub in_progress_count: usize,
    pub failed_count: usize,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncErrorEvent {
    pub account_id: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopNotificationEvent {
    pub account_id: String,
    pub folder_id: String,
    pub message_id: Option<String>,
    pub title: String,
    pub body: String,
    pub is_summary: bool,
    pub count: usize,
    pub play_sound: bool,
    #[serde(default)]
    pub sound_file: Option<String>,
    #[serde(default)]
    pub sound_only: bool,
}

/// Transport-agnostic event sink implemented by Tauri's `AppHandle` (`Emitter`) in `commands/`
/// and by in-memory recorders in unit tests.
pub trait SyncEventSink: Send + Sync {
    fn emit_sync_progress(&self, event: SyncProgressEvent);
    fn emit_new_messages(&self, event: NewMessagesEvent);
    fn emit_queue_updated(&self, event: QueueUpdatedEvent);
    fn emit_sync_error(&self, event: SyncErrorEvent);
    fn emit_desktop_notification(&self, _event: DesktopNotificationEvent) {}
    fn emit_total_unread_changed(&self, _total_unread: i64) {}
}

/// No-op sink for callers that do not subscribe to push events.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopEventSink;

impl SyncEventSink for NoopEventSink {
    fn emit_sync_progress(&self, _event: SyncProgressEvent) {}
    fn emit_new_messages(&self, _event: NewMessagesEvent) {}
    fn emit_queue_updated(&self, _event: QueueUpdatedEvent) {}
    fn emit_sync_error(&self, _event: SyncErrorEvent) {}
}
