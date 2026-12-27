use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

use crate::core::error::CoreError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthType {
    Password,
    Oauth2,
}

impl AuthType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Password => "password",
            Self::Oauth2 => "oauth2",
        }
    }
}

impl fmt::Display for AuthType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for AuthType {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "password" => Ok(Self::Password),
            "oauth2" => Ok(Self::Oauth2),
            other => Err(CoreError::InvalidInput(format!(
                "unsupported auth_type: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub id: String,
    pub email: String,
    pub display_name: String,
    pub imap_host: String,
    pub imap_port: u16,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub auth_type: AuthType,
    pub credential_ref: String,
    pub created_at: i64,
    // Crypto settings
    pub crypto_scheme: i64,          // 0=none, 1=pgp, 2=smime
    pub auto_sign: bool,
    pub auto_encrypt: bool,
    pub sign_cert_thumbprint: Option<String>,
    pub auto_decrypt: bool,
    pub auto_verify: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewAccount {
    pub id: Option<String>,
    pub email: String,
    pub display_name: String,
    pub imap_host: String,
    pub imap_port: u16,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub auth_type: AuthType,
    pub credential_ref: String,
    pub created_at: Option<i64>,
    // Crypto settings
    pub crypto_scheme: Option<i64>,
    pub auto_sign: Option<bool>,
    pub auto_encrypt: Option<bool>,
    pub sign_cert_thumbprint: Option<String>,
    pub auto_decrypt: Option<bool>,
    pub auto_verify: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FolderType {
    Inbox,
    Sent,
    Drafts,
    Trash,
    Spam,
    Custom,
}

impl FolderType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Inbox => "inbox",
            Self::Sent => "sent",
            Self::Drafts => "drafts",
            Self::Trash => "trash",
            Self::Spam => "spam",
            Self::Custom => "custom",
        }
    }
}

impl fmt::Display for FolderType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for FolderType {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "inbox" => Ok(Self::Inbox),
            "sent" => Ok(Self::Sent),
            "drafts" => Ok(Self::Drafts),
            "trash" => Ok(Self::Trash),
            "spam" => Ok(Self::Spam),
            "custom" => Ok(Self::Custom),
            other => Err(CoreError::InvalidInput(format!(
                "unsupported folder_type: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folder {
    pub id: String,
    pub account_id: String,
    pub name: String,
    pub remote_name: String,
    pub folder_type: FolderType,
    pub unread_count: i64,
    pub uid_validity: Option<i64>,
    pub last_synced_uid: i64,
    #[serde(default)]
    pub is_favorite: bool,
    #[serde(default)]
    pub sort_order: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewFolder {
    pub id: Option<String>,
    pub account_id: String,
    pub name: String,
    pub remote_name: String,
    pub folder_type: FolderType,
    pub unread_count: i64,
    pub uid_validity: Option<i64>,
    pub last_synced_uid: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct MessageHeader {
    pub id: String,
    pub account_id: String,
    pub folder_id: String,
    pub remote_uid: Option<i64>,
    pub message_id_header: Option<String>,
    pub in_reply_to: Option<String>,
    pub references_header: Option<String>,
    pub thread_id: Option<String>,
    pub subject: String,
    pub from_addr: String,
    pub to_addrs_json: String,
    pub cc_addrs_json: String,
    pub date_ts: i64,
    pub snippet: String,
    pub is_read: bool,
    pub is_flagged: bool,
    pub is_pinned: bool,
    pub snoozed_until_ts: Option<i64>,
    pub has_attachments: bool,
    pub raw_size: i64,
    // Crypto fields
    pub crypto_scheme: i64,
    pub is_signed: bool,
    pub is_encrypted: bool,
    pub signature_state: i64,
    pub signature_summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct UpsertMessage {
    pub id: Option<String>,
    pub account_id: String,
    pub folder_id: String,
    pub remote_uid: Option<i64>,
    pub message_id_header: Option<String>,
    pub in_reply_to: Option<String>,
    pub references_header: Option<String>,
    pub thread_id: Option<String>,
    pub subject: String,
    pub from_addr: String,
    pub to_addrs_json: String,
    pub cc_addrs_json: String,
    pub date_ts: i64,
    pub snippet: String,
    pub is_read: bool,
    pub is_flagged: bool,
    pub is_pinned: bool,
    pub snoozed_until_ts: Option<i64>,
    pub has_attachments: bool,
    pub raw_size: i64,
    // Crypto fields
    pub crypto_scheme: i64,
    pub is_signed: bool,
    pub is_encrypted: bool,
    pub signature_state: i64,
    pub signature_summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageBody {
    pub message_id: String,
    pub text_plain: Option<String>,
    pub text_html_sanitized: Option<String>,
    // Decrypted content (for S/MIME/PGP decryption)
    pub text_plain_decrypted: Option<String>,
    pub text_html_decrypted: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    pub id: String,
    pub message_id: String,
    pub filename: String,
    pub content_type: String,
    pub size_bytes: i64,
    pub content_id: Option<String>,
    pub local_path: Option<String>,
    pub is_downloaded: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewAttachment {
    pub id: Option<String>,
    pub filename: String,
    pub content_type: String,
    pub size_bytes: i64,
    pub content_id: Option<String>,
    pub local_path: Option<String>,
    pub is_downloaded: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageDetail {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft_protection: Option<crate::core::crypto::ProtectionOptions>,
    pub header: MessageHeader,
    pub body: Option<MessageBody>,
    pub attachments: Vec<Attachment>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageListFilter {
    pub unread_only: bool,
    pub flagged_only: bool,
    pub pinned_only: bool,
    pub with_attachments_only: bool,
    pub include_snoozed: bool,
    pub now_ts: Option<i64>,
    pub limit: usize,
    pub offset: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchFilter {
    pub query: String,
    pub account_id: Option<String>,
    pub folder_id: Option<String>,
    pub folder_query: Option<String>,
    pub from_contains: Option<String>,
    pub to_contains: Option<String>,
    pub subject_contains: Option<String>,
    pub attachment_ext: Option<String>,
    pub attachment_filename_contains: Option<String>,
    pub tag_name: Option<String>,
    pub is_read: Option<bool>,
    pub is_flagged: Option<bool>,
    pub is_pinned: Option<bool>,
    pub has_attachments: Option<bool>,
    pub after_ts: Option<i64>,
    pub before_ts: Option<i64>,
    pub limit: usize,
    pub offset: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchHit {
    pub message: MessageHeader,
    pub match_snippet: Option<String>,
    pub rank: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncStatus {
    Pending,
    InProgress,
    Completed,
    Failed,
}

impl SyncStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::InProgress => "in_progress",
            Self::Completed => "completed",
            Self::Failed => "failed",
        }
    }
}

impl fmt::Display for SyncStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for SyncStatus {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "pending" => Ok(Self::Pending),
            "in_progress" => Ok(Self::InProgress),
            "completed" => Ok(Self::Completed),
            "failed" => Ok(Self::Failed),
            other => Err(CoreError::InvalidInput(format!(
                "unsupported sync_queue status: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncQueueItem {
    pub id: String,
    pub account_id: String,
    pub action_type: String,
    pub payload_json: String,
    pub status: SyncStatus,
    pub retry_count: i64,
    pub last_error: Option<String>,
    pub next_retry_at: Option<i64>,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewSyncQueueItem {
    pub id: Option<String>,
    pub account_id: String,
    pub action_type: String,
    pub payload_json: String,
    pub next_retry_at: Option<i64>,
    pub created_at: Option<i64>,
}
