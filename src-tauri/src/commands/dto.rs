use serde::{Deserialize, Serialize};

use crate::core::error::CoreError;
use crate::core::imap::ImapSecurity;
use crate::core::smtp::SmtpSecurity;

/// Serializable error payload returned by all Tauri commands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandError {
    pub code: String,
    pub message: String,
}

impl From<CoreError> for CommandError {
    fn from(err: CoreError) -> Self {
        let code = match &err {
            CoreError::Database(_) => "database",
            CoreError::Serialization(_) => "serialization",
            CoreError::TaskJoin(_) => "task_join",
            CoreError::NotFound(_) => "not_found",
            CoreError::InvalidInput(_) => "invalid_input",
            CoreError::Migration(_) => "migration",
            CoreError::MimeParse(_) => "mime_parse",
            CoreError::Imap(_) => "imap",
            CoreError::Smtp(_) => "smtp",
            CoreError::SentCopy(_) => "sent_copy",
            CoreError::DeliveryUnknown(_) => "delivery_unknown",
            CoreError::Tls(_) => "tls",
            CoreError::Sync(_) => "sync",
            CoreError::Credentials(_) => "credentials",
            CoreError::SignInRequired(_) => "sign_in_required",
            CoreError::OAuth(_) => "oauth",
            CoreError::Io(_) => "io",
        };
        Self {
            code: code.to_owned(),
            message: err.to_string(),
        }
    }
}

/// Request DTO for toggling message read status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetReadRequest {
    pub message_id: String,
    pub is_read: bool,
}

/// Request DTO for toggling message flagged status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetFlaggedRequest {
    pub message_id: String,
    pub is_flagged: bool,
}

/// Request DTO for toggling message pinned status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetPinnedRequest {
    pub message_id: String,
    pub is_pinned: bool,
}

/// Request DTO for setting or clearing a message snooze timestamp.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetSnoozedRequest {
    pub message_id: String,
    pub snoozed_until_ts: Option<i64>,
}

/// Request DTO for moving a message to another folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveMessageRequest {
    pub message_id: String,
    pub target_folder_id: String,
}

/// Request DTO for deleting a message (move to Trash or permanent delete).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteMessageRequest {
    pub message_id: String,
    #[serde(default)]
    pub permanent: bool,
}

/// Request DTO for triggering a manual account synchronization.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncAccountRequest {
    pub account_id: String,
    #[serde(default)]
    pub max_messages_per_folder: Option<usize>,
    #[serde(default)]
    pub imap_security: Option<ImapSecurity>,
    #[serde(default)]
    pub smtp_security: Option<SmtpSecurity>,
}

/// Request DTO for draining an account's outgoing `sync_queue`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessQueueRequest {
    pub account_id: String,
    #[serde(default)]
    pub imap_security: Option<ImapSecurity>,
    #[serde(default)]
    pub smtp_security: Option<SmtpSecurity>,
}
