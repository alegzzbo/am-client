pub mod background;
pub mod engine;
pub mod queue_worker;

#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};

use crate::core::db::Database;
use crate::core::db::models::{NewSyncQueueItem, SyncQueueItem};
use crate::core::db::sync_queue::enqueue_sync_action;
use crate::core::error::{CoreError, CoreResult};
use crate::core::smtp::OutgoingEmail;

pub use engine::{
    AccountSyncReport, DEFAULT_MAX_MESSAGES_PER_SYNC, FolderSyncReport, sync_account,
    sync_folder_messages, sync_folders,
};
pub use queue_worker::{
    BackoffConfig, QueueProcessOptions, QueueRunReport, process_account_queue_once,
};

pub(crate) async fn cache_part(dir: &std::path::Path, data: &[u8]) -> CoreResult<String> {
    tokio::fs::create_dir_all(dir).await?;
    let path = dir.join(uuid::Uuid::new_v4().to_string());
    tokio::fs::write(&path, data).await?;
    Ok(path.to_string_lossy().into_owned())
}

/// Typed payload for `action_type = "send_email"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendEmailPayload {
    /// Only the automatic undo window can be skipped. Older rows may be scheduled.
    #[serde(default)]
    pub undo_send: bool,
    /// Frozen MIME, encoded once before queueing. The email retains only envelope data.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protected_rfc822: Option<String>,
    pub email: OutgoingEmail,
    #[serde(default)]
    pub draft_message_id: Option<String>,
    #[serde(default)]
    pub sent_folder_remote: Option<String>,
    /// Optional crypto protection (S/MIME or PGP sign/encrypt).
    #[serde(default)]
    pub protection: Option<crate::core::crypto::ProtectionOptions>,
}

/// Typed payload for `action_type = "set_read"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetReadPayload {
    pub folder_remote: String,
    pub remote_uid: u32,
    pub is_read: bool,
}

/// Typed payload for `action_type = "set_flagged"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetFlaggedPayload {
    pub folder_remote: String,
    pub remote_uid: u32,
    pub is_flagged: bool,
}

/// Typed payload for `action_type = "set_pinned"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetPinnedPayload {
    pub folder_remote: String,
    pub remote_uid: u32,
    pub is_pinned: bool,
}

/// Typed payload for `action_type = "move_message"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveMessagePayload {
    pub from_folder_remote: String,
    pub to_folder_remote: String,
    pub remote_uid: u32,
}

/// Typed payload for `action_type = "copy_message"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CopyMessagePayload {
    pub from_folder_remote: String,
    pub to_folder_remote: String,
    pub remote_uid: u32,
}

/// Typed payload for `action_type = "sync_draft"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncDraftPayload {
    pub draft_message_id: String,
    pub expected_message_id_header: String,
    #[serde(default)]
    pub drafts_folder_remote: Option<String>,
    #[serde(default)]
    pub superseded_message_ids: Vec<String>,
}

/// Typed payload for `action_type = "delete_message"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteMessagePayload {
    pub folder_remote: String,
    pub remote_uid: u32,
}

/// Strongly-typed outgoing synchronization action stored in SQLite `sync_queue`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncAction {
    SendEmail(Box<SendEmailPayload>),
    SetRead(SetReadPayload),
    SetFlagged(SetFlaggedPayload),
    SetPinned(SetPinnedPayload),
    MoveMessage(MoveMessagePayload),
    CopyMessage(CopyMessagePayload),
    DeleteMessage(DeleteMessagePayload),
    SyncDraft(Box<SyncDraftPayload>),
}

impl SyncAction {
    pub fn action_type(&self) -> &'static str {
        match self {
            Self::SendEmail(_) => "send_email",
            Self::SetRead(_) => "set_read",
            Self::SetFlagged(_) => "set_flagged",
            Self::SetPinned(_) => "set_pinned",
            Self::MoveMessage(_) => "move_message",
            Self::CopyMessage(_) => "copy_message",
            Self::DeleteMessage(_) => "delete_message",
            Self::SyncDraft(_) => "sync_draft",
        }
    }

    pub fn to_payload_json(&self) -> CoreResult<String> {
        let json = match self {
            Self::SendEmail(p) => serde_json::to_string(p)?,
            Self::SetRead(p) => serde_json::to_string(p)?,
            Self::SetFlagged(p) => serde_json::to_string(p)?,
            Self::SetPinned(p) => serde_json::to_string(p)?,
            Self::MoveMessage(p) => serde_json::to_string(p)?,
            Self::CopyMessage(p) => serde_json::to_string(p)?,
            Self::DeleteMessage(p) => serde_json::to_string(p)?,
            Self::SyncDraft(p) => serde_json::to_string(p)?,
        };
        Ok(json)
    }

    pub fn from_queue_item(item: &SyncQueueItem) -> CoreResult<Self> {
        match item.action_type.as_str() {
            "send_email" => Ok(Self::SendEmail(Box::new(serde_json::from_str(
                &item.payload_json,
            )?))),
            "set_read" => Ok(Self::SetRead(serde_json::from_str(&item.payload_json)?)),
            "set_flagged" => Ok(Self::SetFlagged(serde_json::from_str(&item.payload_json)?)),
            "set_pinned" => Ok(Self::SetPinned(serde_json::from_str(&item.payload_json)?)),
            "move_message" => Ok(Self::MoveMessage(serde_json::from_str(&item.payload_json)?)),
            "copy_message" => Ok(Self::CopyMessage(serde_json::from_str(&item.payload_json)?)),
            "delete_message" => Ok(Self::DeleteMessage(serde_json::from_str(&item.payload_json)?)),
            "sync_draft" => Ok(Self::SyncDraft(Box::new(serde_json::from_str(
                &item.payload_json,
            )?))),
            other => Err(CoreError::InvalidInput(format!(
                "unsupported sync_queue action_type: {other}"
            ))),
        }
    }
}

/// Queue the server deletion in the same transaction that removes a draft locally.
pub(crate) fn enqueue_draft_delete(
    conn: &rusqlite::Connection,
    account_id: &str,
    folder_remote: &str,
    remote_uid: u32,
) -> CoreResult<()> {
    let action = SyncAction::DeleteMessage(DeleteMessagePayload {
        folder_remote: folder_remote.to_owned(),
        remote_uid,
    });
    enqueue_sync_action(conn, &NewSyncQueueItem {
        id: None,
        account_id: account_id.to_owned(),
        action_type: action.action_type().to_owned(),
        payload_json: action.to_payload_json()?,
        next_retry_at: None,
        created_at: None,
    })?;
    Ok(())
}

/// Persists a [`SyncAction`] into the account's `sync_queue`.
pub async fn enqueue_action(
    db: &Database,
    account_id: impl Into<String>,
    action: &SyncAction,
    next_retry_at: Option<i64>,
) -> CoreResult<SyncQueueItem> {
    let account_id = account_id.into();
    let action_type = action.action_type().to_owned();
    let payload_json = action.to_payload_json()?;

    db.with_tx_async(move |tx| {
        enqueue_sync_action(
            tx,
            &NewSyncQueueItem {
                id: None,
                account_id,
                action_type,
                payload_json,
                next_retry_at,
                created_at: None,
            },
        )
    })
    .await
}
