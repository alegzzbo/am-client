pub(crate) mod transfer;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex as AsyncMutex;
use tokio::task::JoinHandle;
use tokio::time::timeout;
use tracing::{debug, warn};
use uuid::Uuid;

use crate::core::calendar::{
    CalendarEvent, ParsedIcsEvent, RsvpStatus, SaveCalendarEvent,
    delete_calendar_event as db_delete_calendar_event, export_calendar_to_ics,
    list_calendar_events as db_list_calendar_events, parse_ics_events,
    set_event_rsvp as db_set_event_rsvp, upsert_calendar_event as db_upsert_calendar_event,
};
use crate::core::crypto::{CryptoProvider, CryptoProviderExt, MessageCryptoStatus, PassiveCryptoProvider};
use crate::core::db::Database;
use crate::core::db::accounts::{
    OAuthProviderAppRecord, create_account as db_create_account, delete_account as db_delete_account,
    delete_oauth_provider_app as db_delete_oauth_provider_app, get_account as db_get_account,
    get_oauth_provider_app as db_get_oauth_provider_app, list_accounts as db_list_accounts,
    list_oauth_provider_apps as db_list_oauth_provider_apps, update_account as db_update_account,
    upsert_oauth_provider_app as db_upsert_oauth_provider_app,
};
use crate::core::db::attachments_fts::{
    AttachmentIndexReport, AttachmentSearchHit, extract_searchable_text,
    list_unindexed_downloaded_attachments, search_attachments_fts, upsert_attachment_fts,
};
use crate::core::db::contacts::{
    Contact, ContactSuggestion, ImportContactsReport, SaveContact,
    delete_contact as db_delete_contact, export_vcards as db_export_vcards,
    import_contacts_from_history as db_import_contacts_from_history,
    import_vcards as db_import_vcards, list_contacts as db_list_contacts,
    suggest_contacts as db_suggest_contacts, upsert_contact as db_upsert_contact,
};
use crate::core::db::folders::{
    get_folder as db_get_folder, list_folders as db_list_folders,
    reorder_folders as db_reorder_folders, resolve_drafts_folder as db_resolve_drafts_folder,
    resolve_sent_folder_remote as db_resolve_sent_folder_remote,
    set_folder_favorite as db_set_folder_favorite, total_unread_count as db_total_unread_count,
    upsert_folder as db_upsert_folder,
};
use crate::core::db::insights::{
    AllAttachmentItem, AllAttachmentsFilter, SenderHistoryReport,
    get_sender_history as db_get_sender_history, list_all_attachments as db_list_all_attachments,
};
use crate::core::db::messages::{
    count_messages as db_count_messages, delete_message as db_delete_message,
    get_attachment as db_get_attachment, get_message_detail as db_get_message_detail,
    get_message_header as db_get_message_header, list_messages as db_list_messages,
    list_thread_messages as db_list_thread_messages,
    move_message_to_folder as db_move_message_to_folder, save_message_full as db_save_message_full,
    set_message_flagged as db_set_message_flagged, set_message_pinned as db_set_message_pinned,
    set_message_read as db_set_message_read, set_message_snoozed as db_set_message_snoozed,
    unsnooze_due_messages as db_unsnooze_due_messages,
};
use crate::core::db::models::{
    Account, Attachment, AuthType, Folder, FolderType, MessageDetail, MessageHeader,
    MessageListFilter, NewAccount, NewFolder, NewSyncQueueItem, SearchHit, SyncQueueItem, SyncStatus, UpsertMessage,
};
use crate::core::db::now_unix_secs;
use crate::core::db::quick_actions::{
    QuickAction, SaveQuickAction, delete_quick_action as db_delete_quick_action,
    get_quick_action as db_get_quick_action, list_quick_actions as db_list_quick_actions,
    upsert_quick_action as db_upsert_quick_action,
};
use crate::core::db::search::{parse_search_query, search_messages as db_search_messages};
use crate::core::db::sync_queue::{
    InterruptedQueueRecovery,
    cancel_pending_sync_item as db_cancel_pending_sync_item,
    count_active_outgoing_emails as db_count_active_outgoing_emails,
    enqueue_sync_action as db_enqueue_sync_action,
    get_sync_item as db_get_sync_item, list_sync_items as db_list_sync_items,
    recover_interrupted_sync_items as db_recover_interrupted_sync_items,
    release_undo_sends as db_release_undo_sends,
    supersede_pending_draft_syncs as db_supersede_pending_draft_syncs,
    supersede_pending_set_read as db_supersede_pending_set_read,
};
use crate::core::db::tags::{
    NewSavedSearch, SavedSearch, TagSummary, create_saved_search as db_create_saved_search,
    create_tag as db_create_tag, delete_saved_search as db_delete_saved_search,
    delete_tag as db_delete_tag, list_saved_searches as db_list_saved_searches,
    list_tags as db_list_tags, remove_tag_from_message as db_remove_tag_from_message,
};
use crate::core::db::templates::{
    ReplyTemplate, SaveReplyTemplate, SaveSignature, Signature,
    delete_reply_template as db_delete_reply_template, delete_signature as db_delete_signature,
    list_reply_templates as db_list_reply_templates, list_signatures as db_list_signatures,
    upsert_reply_template as db_upsert_reply_template, upsert_signature as db_upsert_signature,
};
use crate::core::db::workspace::{
    NoteItem, SaveNoteRequest, SaveTaskRequest, TaskItem, TaskStatus, WatchedThread,
    delete_note as db_delete_note, delete_task as db_delete_task,
    find_watched_message_ids as db_find_watched_message_ids, list_notes as db_list_notes,
    list_tasks as db_list_tasks, list_watched_threads as db_list_watched_threads,
    set_task_status as db_set_task_status, set_thread_watched as db_set_thread_watched,
    upsert_note as db_upsert_note, upsert_task as db_upsert_task,
};
use crate::core::error::{CoreError, CoreResult};
use crate::core::events::{
    NewMessagesEvent, QueueUpdatedEvent, SyncErrorEvent, SyncEventSink, SyncProgressEvent,
    SyncStage,
};
use crate::core::export::{
    BackupReport, ExportedEml, backup_database_to_path, export_message_to_eml,
};
use crate::core::imap::{AsyncImapClient, ImapAuth, ImapClient, ImapConfig, ImapSecurity};
use crate::core::mime::parse_eml;
use crate::core::notifications::{
    NotificationSettings, current_local_minute_of_day,
    evaluate_notifications, get_notification_settings as db_get_notification_settings,
    save_notification_settings as db_save_notification_settings,
};
use crate::core::oauth::{
    OAuthCallbackServer, OAuthClientConfig, OAuthTokenSet, build_authorization_url,
    exchange_code_for_tokens, extract_access_token_from_secret, generate_pkce,
    resolve_valid_access_token,
};
use crate::core::providers::{
    ProviderId, ProviderProfile, detect_provider_by_email, get_provider_by_id, list_providers,
};
use crate::core::rules::{
    MailRule, RetroactiveRunReport, Tag, UpsertMailRuleRequest,
    add_tag_to_message as db_add_tag_to_message, create_rule as db_create_rule,
    delete_rule as db_delete_rule, list_message_tags as db_list_message_tags,
    list_rules as db_list_rules, run_rules_retroactively as db_run_rules_retroactively,
    update_rule as db_update_rule,
};
use crate::core::secrets::{
    SecretStore, credential_key, delete_secret_async, get_secret_async, oauth_app_secret_key,
    set_secret_async,
};
use crate::core::smtp::{
    LettreSmtpClient, OutgoingEmail, SmtpClient, SmtpConfig, SmtpSecurity, build_lettre_message,
};
use crate::core::sync::{
    AccountSyncReport, BackoffConfig, DeleteMessagePayload, MoveMessagePayload,
    QueueProcessOptions, QueueRunReport, SendEmailPayload, SetFlaggedPayload, SetPinnedPayload,
    SetReadPayload, SyncAction, SyncDraftPayload, enqueue_action, process_account_queue_once,
    engine::{SyncFolderMessagesOptions, sync_folder_messages_cached},
    sync_folders,
};

/// Input DTO for creating a new email account and storing its credential in the OS keyring.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateAccountRequest {
    pub email: String,
    pub display_name: String,
    pub imap_host: String,
    pub imap_port: u16,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub auth_type: AuthType,
    pub secret: String,
    #[serde(default)]
    pub imap_security: Option<ImapSecurity>,
    #[serde(default)]
    pub smtp_security: Option<SmtpSecurity>,
    /// Defaults to `true` (SPEC.md §5 Stage 1: verify IMAP + SMTP before saving).
    #[serde(default)]
    pub verify_connection: Option<bool>,
    // Crypto settings
    #[serde(default)]
    pub crypto_scheme: Option<i64>,
    #[serde(default)]
    pub auto_sign: Option<bool>,
    #[serde(default)]
    pub auto_encrypt: Option<bool>,
    #[serde(default)]
    pub sign_cert_thumbprint: Option<String>,
    #[serde(default)]
    pub auto_decrypt: Option<bool>,
    #[serde(default)]
    pub auto_verify: Option<bool>,
}

/// Input DTO for updating an existing account and optionally rotating its keyring secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateAccountRequest {
    pub id: String,
    pub email: String,
    pub display_name: String,
    pub imap_host: String,
    pub imap_port: u16,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub auth_type: AuthType,
    #[serde(default)]
    pub secret: Option<String>,
    #[serde(default)]
    pub imap_security: Option<ImapSecurity>,
    #[serde(default)]
    pub smtp_security: Option<SmtpSecurity>,
    #[serde(default)]
    pub verify_connection: Option<bool>,
    // Crypto settings
    #[serde(default)]
    pub crypto_scheme: Option<i64>,
    #[serde(default)]
    pub auto_sign: Option<bool>,
    #[serde(default)]
    pub auto_encrypt: Option<bool>,
    #[serde(default)]
    pub sign_cert_thumbprint: Option<String>,
    #[serde(default)]
    pub auto_decrypt: Option<bool>,
    #[serde(default)]
    pub auto_verify: Option<bool>,
}

/// Input DTO for paginated folder message listing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListMessagesRequest {
    pub folder_id: String,
    #[serde(default)]
    pub unread_only: bool,
    #[serde(default)]
    pub flagged_only: bool,
    #[serde(default)]
    pub pinned_only: bool,
    #[serde(default)]
    pub with_attachments_only: bool,
    #[serde(default)]
    pub include_snoozed: bool,
    #[serde(default)]
    pub limit: usize,
    #[serde(default)]
    pub offset: usize,
}

/// Paginated list of message headers returned to the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessagePage {
    pub items: Vec<MessageHeader>,
    pub total: usize,
    pub limit: usize,
    pub offset: usize,
    pub has_more: bool,
}

/// Input DTO for smart query search (SPEC.md §9 operators + FTS5 + UI filter chips).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchMessagesRequest {
    pub query: String,
    #[serde(default)]
    pub account_id: Option<String>,
    #[serde(default)]
    pub folder_id: Option<String>,
    #[serde(default)]
    pub unread_only: bool,
    #[serde(default)]
    pub flagged_only: bool,
    #[serde(default)]
    pub pinned_only: bool,
    #[serde(default)]
    pub with_attachments_only: bool,
    #[serde(default)]
    pub limit: usize,
    #[serde(default)]
    pub offset: usize,
}

/// Input DTO for saving or updating a local draft message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveDraftRequest {
    #[serde(default)]
    pub protection: Option<crate::core::crypto::ProtectionOptions>,
    pub account_id: String,
    #[serde(default)]
    pub draft_id: Option<String>,
    #[serde(default)]
    pub to: Vec<String>,
    #[serde(default)]
    pub cc: Vec<String>,
    #[serde(default)]
    pub in_reply_to: Option<String>,
    #[serde(default)]
    pub references: Option<String>,
    pub subject: String,
    #[serde(default)]
    pub text_plain: Option<String>,
    #[serde(default)]
    pub text_html: Option<String>,
}

#[derive(Serialize)]
pub struct OpenedMessage {
    pub status: MessageCryptoStatus,
    pub text_plain: Option<String>,
    pub text_html: Option<String>,
    pub attachments: Vec<crate::core::mime::ParsedAttachment>,
}

/// Attachment metadata plus optional locally cached file bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentPayload {
    pub metadata: Attachment,
    pub bytes: Option<Vec<u8>>,
}

/// Input DTO for enqueueing an outgoing email via `sync_queue`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendEmailRequest {
    pub account_id: String,
    pub email: OutgoingEmail,
    #[serde(default)]
    pub draft_message_id: Option<String>,
    #[serde(default)]
    pub attached_message_id: Option<String>,
    #[serde(default)]
    pub send_at_ts: Option<i64>,
    /// Optional crypto protection (S/MIME or PGP sign/encrypt).
    #[serde(default)]
    pub protection: Option<crate::core::crypto::ProtectionOptions>,
}

/// Result of deleting a message (either moved to Trash or permanently deleted).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteMessageResult {
    pub message_id: String,
    pub moved_to_trash: bool,
    pub trash_folder_id: Option<String>,
}

/// Aggregated queue and error status for an account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncStatusSummary {
    pub account_id: String,
    pub pending_count: usize,
    pub in_progress_count: usize,
    pub completed_count: usize,
    pub failed_count: usize,
    pub last_error: Option<String>,
    pub items: Vec<SyncQueueItem>,
}

/// Input DTO for running mail rules retroactively on existing messages (SPEC.md §8).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunRulesRequest {
    pub account_id: String,
    #[serde(default)]
    pub folder_id: Option<String>,
    #[serde(default)]
    pub rule_id: Option<String>,
}

/// Supported bulk operations over multiple selected messages (SPEC.md §11).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BulkActionKind {
    MarkRead,
    MarkUnread,
    SetFlagged { is_flagged: bool },
    MoveToFolder { target_folder_id: String },
    Delete {
        #[serde(default)]
        permanent: bool,
    },
    AddTag {
        tag_name: String,
        #[serde(default)]
        color: Option<String>,
    },
    RemoveTag { tag_id: String },
}

/// Request DTO for executing a bulk action on selected message IDs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BulkActionRequest {
    pub message_ids: Vec<String>,
    pub action: BulkActionKind,
}

/// Summary of a bulk operation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BulkActionReport {
    pub processed: usize,
    pub failed: usize,
}

/// Result of attempting to cancel a pending queued email (Undo Send, SPEC.md §11).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CancelSendResult {
    pub queue_item_id: String,
    pub cancelled: bool,
}

/// Combined result of a manual account sync (`sync_queue` drain + IMAP folder/message sync).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManualSyncResult {
    pub queue: QueueRunReport,
    pub sync: AccountSyncReport,
    pub unsnoozed_count: usize,
}

/// Request DTO for saving per-provider OAuth2 app credentials (`client_id`, optional secret/port).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveOAuthProviderAppRequest {
    pub provider_id: ProviderId,
    pub client_id: String,
    #[serde(default)]
    pub client_secret: Option<String>,
    #[serde(default)]
    pub redirect_port: Option<u16>,
}

/// Request DTO for starting a browser OAuth2 PKCE login flow on `127.0.0.1`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartOAuthLoginRequest {
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub provider_id: Option<ProviderId>,
    #[serde(default)]
    pub client_id: Option<String>,
    #[serde(default)]
    pub client_secret: Option<String>,
    #[serde(default)]
    pub redirect_port: Option<u16>,
    #[serde(default)]
    pub auth_url: Option<String>,
    #[serde(default)]
    pub token_url: Option<String>,
    #[serde(default)]
    pub scopes: Option<Vec<String>>,
    #[serde(default)]
    pub open_browser: Option<bool>,
    #[serde(default)]
    pub timeout_secs: Option<u64>,
    #[serde(default)]
    pub save_client_config: Option<bool>,
}

/// Metadata returned synchronously when a local OAuth2 PKCE callback listener is ready.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthLoginStartResponse {
    pub session_id: String,
    pub provider_id: ProviderId,
    pub auth_url: String,
    pub redirect_uri: String,
}

/// Completed OAuth2 token bundle formatted for [`CreateAccountRequest::secret`] / keyring storage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthLoginResult {
    pub provider_id: ProviderId,
    pub token_json: String,
    pub expires_at_ts: Option<i64>,
    pub has_refresh_token: bool,
    pub scope: Option<String>,
    pub email: Option<String>,
}

struct PendingOAuthSession {
    provider_id: ProviderId,
    task: JoinHandle<CoreResult<OAuthTokenSet>>,
}

/// Core application service coordinating SQLite, OS keyring secrets, IMAP/SMTP clients,
/// smart search, optimistic offline-first actions, and sync events.
#[derive(Clone)]
pub struct MailService {
    db: Database,
    secrets: Arc<dyn SecretStore>,
    attachments_dir: PathBuf,
    oauth_sessions: Arc<AsyncMutex<HashMap<String, PendingOAuthSession>>>,
    sync_locks: Arc<AsyncMutex<HashMap<String, Arc<AsyncMutex<()>>>>>,
    pub(crate) schedule_changed: tokio::sync::watch::Sender<()>,
    pub(crate) outbox_changed: tokio::sync::watch::Sender<()>,
    attachment_fetch: Arc<AsyncMutex<()>>,
    /// Optional crypto engine for S/MIME and PGP operations.
    crypto_engine: Option<Arc<dyn CryptoProviderExt>>,
}

impl MailService {
    pub fn new(db: Database, secrets: Arc<dyn SecretStore>, attachments_dir: PathBuf) -> Self {
        Self {
            db,
            secrets,
            attachments_dir,
            oauth_sessions: Arc::new(AsyncMutex::new(HashMap::new())),
            sync_locks: Default::default(),
            schedule_changed: tokio::sync::watch::channel(()).0,
            outbox_changed: tokio::sync::watch::channel(()).0,
            attachment_fetch: Default::default(),
            crypto_engine: None,
        }
    }

    /// Sets the crypto engine for S/MIME and PGP operations.
    pub fn set_crypto_engine(&mut self, engine: Arc<dyn CryptoProviderExt>) {
        self.crypto_engine = Some(engine);
    }

    /// Returns a reference to the crypto engine if configured.
    pub fn crypto_engine(&self) -> Option<&Arc<dyn CryptoProviderExt>> {
        self.crypto_engine.as_ref()
    }

    pub fn db(&self) -> &Database {
        &self.db
    }

    pub fn attachments_dir(&self) -> &PathBuf {
        &self.attachments_dir
    }

    // -------------------------------------------------------------------------
    // Providers Autoconfig & OAuth2 PKCE Flow
    // -------------------------------------------------------------------------

    pub async fn list_mail_providers(&self) -> CoreResult<Vec<ProviderProfile>> {
        let saved = self
            .db
            .with_conn_async(db_list_oauth_provider_apps)
            .await?;
        let mut profiles = list_providers();
        for profile in &mut profiles {
            if let Some(record) = saved.iter().find(|r| r.provider_id == profile.id.as_str()) {
                apply_saved_oauth_record(profile, record);
            }
        }
        Ok(profiles)
    }

    pub async fn detect_mail_provider(&self, email: &str) -> CoreResult<Option<ProviderProfile>> {
        let Some(mut profile) = detect_provider_by_email(email) else {
            return Ok(None);
        };
        let pid = profile.id.as_str().to_owned();
        if let Some(record) = self
            .db
            .with_conn_async(move |conn| db_get_oauth_provider_app(conn, &pid))
            .await?
        {
            apply_saved_oauth_record(&mut profile, &record);
        }
        Ok(Some(profile))
    }

    pub async fn save_oauth_provider_app(
        &self,
        req: SaveOAuthProviderAppRequest,
    ) -> CoreResult<ProviderProfile> {
        if req.provider_id == ProviderId::Custom {
            return Err(CoreError::InvalidInput(
                "cannot persist custom provider OAuth credentials by generic id".into(),
            ));
        }
        let mut profile = get_provider_by_id(req.provider_id).ok_or_else(|| {
            CoreError::NotFound(format!("provider {} not found", req.provider_id.as_str()))
        })?;

        let pid = req.provider_id.as_str().to_owned();
        let cid = req.client_id.trim().to_owned();
        if cid.is_empty() {
            return Err(CoreError::InvalidInput(
                "OAuth2 Client ID cannot be empty".into(),
            ));
        }
        if req.redirect_port == Some(0) {
            return Err(CoreError::InvalidInput(
                "OAuth2 callback port must be between 1 and 65535".into(),
            ));
        }

        let explicit_secret = req
            .client_secret
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        let has_client_secret = if let Some(secret_val) = explicit_secret {
            set_secret_async(
                Arc::clone(&self.secrets),
                oauth_app_secret_key(&pid),
                secret_val,
            )
            .await?;
            true
        } else {
            let pid_lookup = pid.clone();
            let existing = self
                .db
                .with_conn_async(move |conn| db_get_oauth_provider_app(conn, &pid_lookup))
                .await?;
            existing.is_some_and(|r| r.has_client_secret)
                || profile
                    .oauth
                    .as_ref()
                    .is_some_and(|o| o.has_client_secret)
        };

        let pid_save = pid.clone();
        let redirect_port = req.redirect_port;
        let record = self
            .db
            .with_tx_async(move |tx| {
                db_upsert_oauth_provider_app(tx, &pid_save, &cid, has_client_secret, redirect_port)
            })
            .await?;

        apply_saved_oauth_record(&mut profile, &record);
        Ok(profile)
    }

    pub async fn clear_oauth_provider_app(&self, provider_id: ProviderId) -> CoreResult<()> {
        if provider_id == ProviderId::Custom {
            return Ok(());
        }
        let pid = provider_id.as_str().to_owned();
        let pid_del = pid.clone();
        self.db
            .with_tx_async(move |tx| db_delete_oauth_provider_app(tx, &pid_del))
            .await?;
        delete_secret_async(Arc::clone(&self.secrets), oauth_app_secret_key(&pid)).await?;
        Ok(())
    }

    pub async fn start_oauth_login(
        &self,
        req: StartOAuthLoginRequest,
    ) -> CoreResult<OAuthLoginStartResponse> {
        let profile = req
            .provider_id
            .and_then(get_provider_by_id)
            .or_else(|| {
                req.email
                    .as_deref()
                    .and_then(detect_provider_by_email)
            });

        let provider_id = req
            .provider_id
            .or_else(|| profile.as_ref().map(|p| p.id))
            .unwrap_or(ProviderId::Custom);

        let saved_app = if provider_id != ProviderId::Custom {
            let pid = provider_id.as_str().to_owned();
            self.db
                .with_conn_async(move |conn| db_get_oauth_provider_app(conn, &pid))
                .await?
        } else {
            None
        };

        let saved_secret = if saved_app.as_ref().is_some_and(|a| a.has_client_secret) {
            get_secret_async(
                Arc::clone(&self.secrets),
                oauth_app_secret_key(provider_id.as_str()),
            )
            .await?
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
        } else {
            None
        };

        let oauth_profile = profile.as_ref().and_then(|p| p.oauth.as_ref());

        let auth_url_base = req
            .auth_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| oauth_profile.map(|o| o.auth_url.clone()))
            .ok_or_else(|| {
                CoreError::OAuth(
                    "OAuth2 authorization URL is required for custom provider".into(),
                )
            })?;

        let token_url = req
            .token_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| oauth_profile.map(|o| o.token_url.clone()))
            .ok_or_else(|| {
                CoreError::OAuth("OAuth2 token URL is required for custom provider".into())
            })?;

        let explicit_client_id = req
            .client_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        let client_id = explicit_client_id
            .clone()
            .or_else(|| saved_app.as_ref().map(|a| a.client_id.clone()))
            .or_else(|| oauth_profile.and_then(|o| o.client_id.clone()))
            .ok_or_else(|| {
                let env_hint = oauth_profile
                    .map(|o| format!(" (или задайте переменную окружения {})", o.client_id_env))
                    .unwrap_or_default();
                CoreError::OAuth(format!(
                    "Не задан OAuth2 Client ID для провайдера{env_hint}."
                ))
            })?;

        let explicit_secret = req
            .client_secret
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        let client_secret = explicit_secret
            .clone()
            .or(saved_secret)
            .or_else(|| oauth_profile.and_then(|o| o.client_secret.clone()));

        let bind_port = req
            .redirect_port
            .or_else(|| saved_app.as_ref().and_then(|a| a.redirect_port))
            .unwrap_or(0);

        if req.save_client_config.unwrap_or(true)
            && provider_id != ProviderId::Custom
            && explicit_client_id.is_some()
        {
            self.save_oauth_provider_app(SaveOAuthProviderAppRequest {
                provider_id,
                client_id: client_id.clone(),
                client_secret: explicit_secret,
                redirect_port: req
                    .redirect_port
                    .or_else(|| saved_app.as_ref().and_then(|a| a.redirect_port)),
            })
            .await?;
        }

        let scopes = req
            .scopes
            .filter(|s| !s.is_empty())
            .or_else(|| oauth_profile.map(|o| o.scopes.clone()))
            .unwrap_or_default();

        let redirect_path = oauth_profile
            .map(|o| o.default_redirect_path.as_str())
            .unwrap_or("/oauth/callback");
        let extra_auth_params = oauth_profile
            .map(|o| o.extra_auth_params.clone())
            .unwrap_or_default();

        let pkce = generate_pkce();
        let callback_server = OAuthCallbackServer::bind_on_port(
            bind_port,
            redirect_path,
            pkce.state.clone(),
        )
        .await?;
        let redirect_uri = callback_server.redirect_uri();

        let client_cfg = OAuthClientConfig {
            provider_id,
            auth_url: auth_url_base,
            token_url,
            client_id,
            client_secret,
            redirect_uri: redirect_uri.clone(),
            scopes,
            login_hint: req
                .email
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            extra_auth_params,
        };

        let auth_url = build_authorization_url(&client_cfg, &pkce)?;
        let wait_secs = req.timeout_secs.unwrap_or(180).clamp(5, 600);
        let code_verifier = pkce.code_verifier.clone();

        let task = tokio::spawn(async move {
            let cb = callback_server
                .wait_for_code(Duration::from_secs(wait_secs))
                .await?;
            exchange_code_for_tokens(&client_cfg, &cb.code, &code_verifier, now_unix_secs()).await
        });

        let session_id = Uuid::new_v4().to_string();
        self.oauth_sessions.lock().await.insert(
            session_id.clone(),
            PendingOAuthSession { provider_id, task },
        );

        Ok(OAuthLoginStartResponse {
            session_id,
            provider_id,
            auth_url,
            redirect_uri,
        })
    }

    pub async fn complete_oauth_login(
        &self,
        session_id: &str,
        timeout_secs: Option<u64>,
    ) -> CoreResult<OAuthLoginResult> {
        let session = self
            .oauth_sessions
            .lock()
            .await
            .remove(session_id)
            .ok_or_else(|| CoreError::NotFound(format!("OAuth session not found: {session_id}")))?;

        let wait_secs = timeout_secs.unwrap_or(190).clamp(5, 620);
        let tokens = match timeout(Duration::from_secs(wait_secs), session.task).await {
            Ok(join_res) => join_res??,
            Err(_) => {
                return Err(CoreError::OAuth(format!(
                    "OAuth login timed out after {wait_secs}s"
                )));
            }
        };

        let has_refresh_token = tokens.refresh_token.is_some();
        let expires_at_ts = tokens.expires_at_ts;
        let scope = tokens.scope.clone();
        let email = tokens.email.clone();
        let token_json = tokens.to_secret_json()?;

        Ok(OAuthLoginResult {
            provider_id: session.provider_id,
            token_json,
            expires_at_ts,
            has_refresh_token,
            scope,
            email,
        })
    }

    pub async fn cancel_oauth_login(&self, session_id: &str) -> CoreResult<()> {
        if let Some(session) = self.oauth_sessions.lock().await.remove(session_id) {
            session.task.abort();
        }
        Ok(())
    }

    // -------------------------------------------------------------------------
    // Accounts & Secrets
    // -------------------------------------------------------------------------

    pub async fn list_accounts(&self) -> CoreResult<Vec<Account>> {
        self.db.with_conn_async(db_list_accounts).await
    }

    pub async fn create_account(&self, req: CreateAccountRequest) -> CoreResult<Account> {
        let email = req.email.trim().to_owned();
        if email.is_empty() {
            return Err(CoreError::InvalidInput("email cannot be empty".into()));
        }
        if req.imap_host.trim().is_empty() || req.smtp_host.trim().is_empty() {
            return Err(CoreError::InvalidInput(
                "imap_host and smtp_host cannot be empty".into(),
            ));
        }
        if req.secret.is_empty() {
            return Err(CoreError::InvalidInput(
                "account password/token cannot be empty".into(),
            ));
        }

        if req.verify_connection.unwrap_or(true) {
            let auth_secret = if req.auth_type == AuthType::Oauth2 {
                extract_access_token_from_secret(&req.secret)
            } else {
                req.secret.clone()
            };
            let imap_cfg = build_imap_config(
                &req.imap_host,
                req.imap_port,
                req.imap_security,
                req.auth_type,
                &email,
                &auth_secret,
            );
            let smtp_cfg = build_smtp_config(
                &req.smtp_host,
                req.smtp_port,
                req.smtp_security,
                req.auth_type,
                &email,
                &auth_secret,
            );
            verify_imap_and_smtp(&imap_cfg, &smtp_cfg).await?;
        }

        let account_id = Uuid::new_v4().to_string();
        let cred_ref = credential_key(&account_id);

        set_secret_async(Arc::clone(&self.secrets), cred_ref.clone(), req.secret).await?;

        let new_account = NewAccount {
            id: Some(account_id),
            email,
            display_name: req.display_name,
            imap_host: req.imap_host,
            imap_port: req.imap_port,
            smtp_host: req.smtp_host,
            smtp_port: req.smtp_port,
            auth_type: req.auth_type,
            credential_ref: cred_ref.clone(),
            created_at: None,
            crypto_scheme: req.crypto_scheme,
            auto_sign: req.auto_sign,
            auto_encrypt: req.auto_encrypt,
            sign_cert_thumbprint: req.sign_cert_thumbprint,
            auto_decrypt: req.auto_decrypt,
            auto_verify: req.auto_verify,
        };

        match self
            .db
            .with_tx_async(move |tx| db_create_account(tx, &new_account))
            .await
        {
            Ok(account) => Ok(account),
            Err(err) => {
                // Roll back the secret so failed inserts do not leak orphan keyring entries.
                if let Err(cleanup_err) =
                    delete_secret_async(Arc::clone(&self.secrets), cred_ref).await
                {
                    warn!(error = %cleanup_err, "failed to roll back keyring entry after DB error");
                }
                Err(err)
            }
        }
    }

    pub async fn update_account(&self, req: UpdateAccountRequest) -> CoreResult<Account> {
        let lookup_id = req.id.clone();
        let existing = self
            .db
            .with_conn_async(move |conn| db_get_account(conn, &lookup_id))
            .await?;

        let email = req.email.trim().to_owned();
        if email.is_empty() {
            return Err(CoreError::InvalidInput("email cannot be empty".into()));
        }

        if let Some(ref new_secret) = req.secret {
            if new_secret.is_empty() {
                return Err(CoreError::InvalidInput(
                    "account password/token cannot be empty".into(),
                ));
            }
            if req.verify_connection.unwrap_or(false) {
                let auth_secret = if req.auth_type == AuthType::Oauth2 {
                    extract_access_token_from_secret(new_secret)
                } else {
                    new_secret.clone()
                };
                let imap_cfg = build_imap_config(
                    &req.imap_host,
                    req.imap_port,
                    req.imap_security,
                    req.auth_type,
                    &email,
                    &auth_secret,
                );
                let smtp_cfg = build_smtp_config(
                    &req.smtp_host,
                    req.smtp_port,
                    req.smtp_security,
                    req.auth_type,
                    &email,
                    &auth_secret,
                );
                verify_imap_and_smtp(&imap_cfg, &smtp_cfg).await?;
            }
            set_secret_async(
                Arc::clone(&self.secrets),
                existing.credential_ref.clone(),
                new_secret.clone(),
            )
            .await?;
        }

        let updated = Account {
            id: existing.id,
            email,
            display_name: req.display_name,
            imap_host: req.imap_host,
            imap_port: req.imap_port,
            smtp_host: req.smtp_host,
            smtp_port: req.smtp_port,
            auth_type: req.auth_type,
            credential_ref: existing.credential_ref,
            created_at: existing.created_at,
            crypto_scheme: req.crypto_scheme.unwrap_or(existing.crypto_scheme),
            auto_sign: req.auto_sign.unwrap_or(existing.auto_sign),
            auto_encrypt: req.auto_encrypt.unwrap_or(existing.auto_encrypt),
            sign_cert_thumbprint: if req.crypto_scheme.is_some() { req.sign_cert_thumbprint } else { existing.sign_cert_thumbprint },
            auto_decrypt: req.auto_decrypt.unwrap_or(existing.auto_decrypt),
            auto_verify: req.auto_verify.unwrap_or(existing.auto_verify),
        };

        let account = self.db
            .with_tx_async(move |tx| db_update_account(tx, &updated))
            .await?;
        self.schedule_changed.send_replace(());
        Ok(account)
    }

    pub async fn delete_account(&self, account_id: &str) -> CoreResult<()> {
        let lookup_id = account_id.to_owned();
        let existing = self
            .db
            .with_conn_async(move |conn| db_get_account(conn, &lookup_id))
            .await?;

        let delete_id = existing.id.clone();
        self.db
            .with_tx_async(move |tx| db_delete_account(tx, &delete_id))
            .await?;

        delete_secret_async(Arc::clone(&self.secrets), existing.credential_ref).await?;
        Ok(())
    }

    // -------------------------------------------------------------------------
    // Folders, Messages, Search & Attachments
    // -------------------------------------------------------------------------

    pub async fn list_folders(&self, account_id: &str) -> CoreResult<Vec<Folder>> {
        let acc_id = account_id.to_owned();
        self.db
            .with_conn_async(move |conn| db_list_folders(conn, &acc_id))
            .await
    }

    pub async fn list_messages(&self, req: ListMessagesRequest) -> CoreResult<MessagePage> {
        let limit = if req.limit == 0 { 100 } else { req.limit };
        let offset = req.offset;
        let folder_id = req.folder_id;
        let filter = MessageListFilter {
            unread_only: req.unread_only,
            flagged_only: req.flagged_only,
            pinned_only: req.pinned_only,
            with_attachments_only: req.with_attachments_only,
            include_snoozed: req.include_snoozed,
            now_ts: Some(now_unix_secs()),
            limit,
            offset,
        };

        self.db
            .with_conn_async(move |conn| {
                let total = db_count_messages(conn, &folder_id, &filter)?;
                let items = db_list_messages(conn, &folder_id, &filter)?;
                let has_more = offset.saturating_add(items.len()) < total;
                Ok(MessagePage {
                    items,
                    total,
                    limit,
                    offset,
                    has_more,
                })
            })
            .await
    }

    pub(crate) fn search_filter(req: SearchMessagesRequest) -> crate::core::db::models::SearchFilter {
        let mut filter = parse_search_query(&req.query);
        if req.account_id.is_some() {
            filter.account_id = req.account_id;
        }
        if req.folder_id.is_some() {
            filter.folder_id = req.folder_id;
        }
        if req.unread_only {
            filter.is_read = Some(false);
        }
        if req.flagged_only {
            filter.is_flagged = Some(true);
        }
        if req.pinned_only {
            filter.is_pinned = Some(true);
        }
        if req.with_attachments_only {
            filter.has_attachments = Some(true);
        }
        filter.limit = if req.limit == 0 { 100 } else { req.limit };
        filter.offset = req.offset;
        filter
    }

    pub async fn search_messages(&self, req: SearchMessagesRequest) -> CoreResult<Vec<SearchHit>> {
        let filter = Self::search_filter(req);
        self.db
            .with_conn_async(move |conn| db_search_messages(conn, &filter))
            .await
    }

    pub async fn get_message_detail(&self, message_id: &str) -> CoreResult<MessageDetail> {
        let msg_id = message_id.to_owned();
        self.db
            .with_conn_async(move |conn| db_get_message_detail(conn, &msg_id))
            .await
    }

    pub async fn list_thread_messages(
        &self,
        account_id: &str,
        thread_id: &str,
    ) -> CoreResult<Vec<MessageHeader>> {
        let acc_id = account_id.to_owned();
        let tid = thread_id.to_owned();
        self.db
            .with_conn_async(move |conn| db_list_thread_messages(conn, &acc_id, &tid))
            .await
    }

    // Retire one revision on both edit and discard. APPEND can finish before
    // IMAP has reported its UID, including while a newer revision is saved.
    fn retire_draft_revision(
        tx: &rusqlite::Transaction<'_>,
        account_id: &str,
        draft_id: &str,
    ) -> CoreResult<Vec<String>> {
        let header = db_get_message_header(tx, draft_id)?;
        let folder = db_get_folder(tx, &header.folder_id)?;
        if header.account_id != account_id || folder.folder_type != FolderType::Drafts {
            return Err(CoreError::InvalidInput(
                "Письмо больше не находится в черновиках этого ящика".into(),
            ));
        }

        let mut revisions = db_supersede_pending_draft_syncs(tx, account_id, draft_id)?;
        if let Some(uid) = header.remote_uid {
            let uid = u32::try_from(uid)
                .map_err(|_| CoreError::InvalidInput("Некорректный UID черновика".into()))?;
            crate::core::sync::enqueue_draft_delete(tx, account_id, &folder.remote_name, uid)?;
        } else if let Some(id) = header.message_id_header.filter(|id| id.starts_with("<draft-")) {
            tx.execute(
                "DELETE FROM discarded_draft_revisions WHERE discarded_at < ?1",
                [now_unix_secs() - 30 * 86400],
            )?;
            tx.execute(
                "INSERT OR IGNORE INTO discarded_draft_revisions(account_id, message_id_header)
                 VALUES (?1, ?2)",
                rusqlite::params![account_id, id],
            )?;
            if !revisions.contains(&id) {
                revisions.push(id);
            }
        }
        Ok(revisions)
    }

    pub async fn save_draft(&self, mut req: SaveDraftRequest) -> CoreResult<MessageDetail> {
        let saved = self
            .db
            .with_tx_async(move |tx| {
                let account = db_get_account(tx, &req.account_id)?;
                if req.protection.is_none() && account.crypto_scheme != 0 {
                    req.protection = Some(crate::core::crypto::ProtectionOptions::account_default(&account));
                }
                let drafts_folder = match db_resolve_drafts_folder(tx, &req.account_id)? {
                    Some(f) => f,
                    None => db_upsert_folder(
                        tx,
                        &NewFolder {
                            id: None,
                            account_id: req.account_id.clone(),
                            name: "Черновики".to_owned(),
                            remote_name: "Drafts".to_owned(),
                            folder_type: FolderType::Drafts,
                            unread_count: 0,
                            uid_validity: None,
                            last_synced_uid: 0,
                        },
                    )?,
                };

                let superseded = match req.draft_id.as_deref() {
                    Some(id) => Self::retire_draft_revision(tx, &req.account_id, id)?,
                    None => Vec::new(),
                };

                let display_trimmed = account.display_name.trim();
                let from_addr = crate::core::mime::EmailAddress {
                    name: (!display_trimmed.is_empty()
                        && !display_trimmed.eq_ignore_ascii_case(&account.email))
                    .then(|| display_trimmed.to_owned()),
                    email: account.email.clone(),
                }
                .format_display();
                let domain = account
                    .email
                    .split('@')
                    .nth(1)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("local.invalid");
                let message_id_header = format!("<draft-{}@{domain}>", Uuid::new_v4());

                let to_addrs_json = serde_json::to_string(&req.to)?;
                let cc_addrs_json = serde_json::to_string(&req.cc)?;
                let snippet: String = req
                    .text_plain
                    .as_deref()
                    .unwrap_or_default()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .chars()
                    .take(180)
                    .collect();
                let raw_size = i64::try_from(
                    req.text_plain.as_ref().map_or(0, String::len)
                        + req.text_html.as_ref().map_or(0, String::len),
                )
                .unwrap_or(0);

                let upsert = UpsertMessage {
                    id: req.draft_id,
                    account_id: req.account_id.clone(),
                    folder_id: drafts_folder.id,
                    remote_uid: None,
                    message_id_header: Some(message_id_header.clone()),
                    in_reply_to: req.in_reply_to,
                    references_header: req.references,
                    thread_id: None,
                    subject: req.subject,
                    from_addr,
                    to_addrs_json,
                    cc_addrs_json,
                    date_ts: now_unix_secs(),
                    snippet,
                    is_read: true,
                    is_flagged: false,
                    is_pinned: false,
                    snoozed_until_ts: None,
                    has_attachments: false,
                    raw_size,
                    crypto_scheme: 0,
                    is_signed: false,
                    is_encrypted: false,
                    signature_state: 0,
                    signature_summary: String::new(),
                };

                let mut detail = db_save_message_full(
                    tx,
                    &upsert,
                    req.text_plain.as_deref(),
                    req.text_html.as_deref(),
                    None,
                    None,
                    &[],
                )?;

                let local_only = req.protection.as_ref().is_some_and(|o| o.encrypted());
                tx.execute(
                    "INSERT OR REPLACE INTO message_security(message_id, draft_options, local_only) VALUES (?1, ?2, ?3)",
                    rusqlite::params![detail.header.id, req.protection.as_ref().map(serde_json::to_string).transpose()?, local_only],
                )?;
                detail.draft_protection = req.protection;
                if local_only {
                    return Ok(detail);
                }

                let sync_action = SyncAction::SyncDraft(Box::new(SyncDraftPayload {
                    draft_message_id: detail.header.id.clone(),
                    expected_message_id_header: message_id_header,
                    drafts_folder_remote: Some(drafts_folder.remote_name),
                    superseded_message_ids: superseded,
                }));
                crate::core::db::sync_queue::enqueue_sync_action(
                    tx,
                    &crate::core::db::models::NewSyncQueueItem {
                        id: None,
                        account_id: req.account_id,
                        action_type: sync_action.action_type().to_owned(),
                        payload_json: sync_action.to_payload_json()?,
                        next_retry_at: None,
                        created_at: None,
                    },
                )?;
                Ok(detail)
            })
            .await?;
        self.outbox_changed.send_replace(());
        Ok(saved)
    }

    pub async fn discard_draft(&self, account_id: String, draft_id: String) -> CoreResult<()> {
        self.db.with_tx_async(move |tx| {
            match Self::retire_draft_revision(tx, &account_id, &draft_id) {
                Ok(_) => {}
                Err(CoreError::NotFound(_)) => return Ok(()),
                Err(err) => return Err(err),
            }
            db_delete_message(tx, &draft_id)
        }).await?;
        self.outbox_changed.send_replace(());
        Ok(())
    }

    async fn fetch_original(&self, id: String) -> CoreResult<(MessageHeader, u32, Vec<u8>)> {
        let (header, folder) = self.db.with_conn_async(move |conn| {
            let header = db_get_message_header(conn, &id)?;
            let folder = db_get_folder(conn, &header.folder_id)?;
            Ok((header, folder))
        }).await?;
        let uid = header.remote_uid.and_then(|v| u32::try_from(v).ok())
            .ok_or_else(|| CoreError::InvalidInput("Оригинал недоступен на сервере".into()))?;
        let cfg = self.build_account_imap_config(&header.account_id, None).await?;
        let remote = timeout(Duration::from_secs(90), async {
            let mut imap = AsyncImapClient::connect(&cfg).await?;
            let mailbox = imap.select_folder(&folder.remote_name).await?;
            if folder.uid_validity.is_some() && folder.uid_validity != mailbox.uid_validity.map(i64::from) {
                return Err(CoreError::Sync("Папка изменилась. Синхронизируйте почту.".into()));
            }
            let result = imap.fetch_messages(&folder.remote_name, &[uid]).await;
            let _ = imap.logout().await;
            result?.into_iter().find(|msg| msg.uid == uid)
                .ok_or_else(|| CoreError::NotFound("Письмо отсутствует на сервере".into()))
        }).await.map_err(|_| CoreError::Imap("Истекло время получения оригинала".into()))??;
        Ok((header, uid, remote.raw_rfc822))
    }

    pub async fn redecode_message(&self, id: String, charset: String) -> CoreResult<MessageDetail> {
        let (header, uid, raw) = self.fetch_original(id).await?;
        let auto = charset == "auto";
        let parsed = tokio::task::spawn_blocking(move ||
            crate::core::mime::parse_eml_with_charset(&raw, Some(&charset))
        ).await??;
        if parsed.message_id_header != header.message_id_header ||
            (parsed.text_plain.is_none() && parsed.text_html.is_none()) {
            return Err(CoreError::Sync("Не удалось подтвердить содержимое оригинала".into()));
        }
        if auto && parsed.snippet.contains('\u{fffd}') {
            return Err(CoreError::MimeParse("Выберите кодировку вручную.".into()));
        }
        self.db.with_tx_async(move |tx| {
            let changed = tx.execute(
                "UPDATE messages SET snippet = ?1 WHERE id = ?2 AND folder_id = ?3 AND remote_uid = ?4",
                rusqlite::params![parsed.snippet, header.id, header.folder_id, uid],
            )?;
            if changed != 1 {
                return Err(CoreError::Sync("Письмо перемещено или удалено".into()));
            }
            crate::core::db::messages::upsert_message_body(tx, &header.id,
                parsed.text_plain.as_deref(), parsed.text_html.as_deref(),
                None, None)?;
            db_get_message_detail(tx, &header.id)
        }).await
    }

    async fn protected_original(&self, id: String) -> CoreResult<Vec<u8>> {
        let lookup = id.clone();
        let cached: Option<Vec<u8>> = self.db.with_conn_async(move |conn| {
            use rusqlite::OptionalExtension;
            Ok(conn.query_row(
                "SELECT original_mime FROM message_security WHERE message_id = ?1 AND original_mime IS NOT NULL",
                [lookup], |r| r.get(0),
            ).optional()?)
        }).await?;
        if let Some(raw) = cached { return Ok(raw); }

        // Older databases did not preserve the signed octets. Never reconstruct them from text.
        let (header, uid, raw) = self.fetch_original(id).await?;
        let raw = tokio::task::spawn_blocking(move || {
            let parsed = parse_eml(&raw)?;
            if parsed.message_id_header != header.message_id_header || parsed.from_display != header.from_addr
                || crate::core::crypto::wire::detect(&raw).is_none() {
                return Err(CoreError::InvalidInput("Не удалось подтвердить оригинал защищённого письма".into()));
            }
            Ok(raw)
        }).await??;
        self.db.with_tx_async(move |tx| {
            let saved = tx.execute(
                "INSERT OR REPLACE INTO message_security(message_id, original_mime)
                 SELECT id, ?1 FROM messages WHERE id = ?2 AND folder_id = ?3 AND remote_uid = ?4",
                rusqlite::params![raw, header.id, header.folder_id, uid],
            )?;
            if saved != 1 {
                return Err(CoreError::Sync("Письмо перемещено или удалено".into()));
            }
            Ok(raw)
        }).await
    }

    pub async fn decrypt_message(&self, id: String, verify: bool) -> CoreResult<OpenedMessage> {
        let engine = self.crypto_engine.as_ref()
            .ok_or_else(|| CoreError::InvalidInput("Нет криптопровайдера".into()))?;
        let detail = self.get_message_detail(&id).await?;
        let account_id = detail.header.account_id;
        let account = self.db.with_conn_async(move |conn| db_get_account(conn, &account_id)).await?;
        let raw = self.protected_original(id).await?;
        let opened = crate::core::crypto::wire::open_message(engine.as_ref(), &raw, &account.email, verify)
            .await.map_err(|e| CoreError::InvalidInput(e.to_string()))?;
        let status = opened.crypto_status.ok_or_else(|| CoreError::InvalidInput(
            "Формат защищённого письма не поддерживается".into()))?;
        Ok(OpenedMessage {
            status,
            text_plain: opened.parsed.text_plain,
            text_html: opened.parsed.text_html,
            attachments: opened.parsed.attachments,
        })
    }

    pub async fn get_attachment(&self, attachment_id: &str) -> CoreResult<AttachmentPayload> {
        let cached = self.read_cached_attachment(attachment_id).await?;
        if cached.bytes.is_some() {
            return Ok(cached);
        }
        // A single BODY.PEEK fetch repairs every missing part for this message.
        // Other inline image requests can then reuse the cache.
        let _guard = self.attachment_fetch.lock().await;
        let cached = self.read_cached_attachment(attachment_id).await?;
        if cached.bytes.is_some() {
            return Ok(cached);
        }
        let message_id = cached.metadata.message_id.clone();
        let (header, folder) = self.db.with_conn_async(move |conn| {
            let header = db_get_message_header(conn, &message_id)?;
            let folder = db_get_folder(conn, &header.folder_id)?;
            Ok((header, folder))
        }).await?;
        let Some(uid) = header.remote_uid.and_then(|id| u32::try_from(id).ok()) else {
            return Ok(cached);
        };
        let cfg = self.build_account_imap_config(&header.account_id, None).await?;
        timeout(Duration::from_secs(90), async {
            let mut imap = AsyncImapClient::connect(&cfg).await?;
            let result = self.restore_attachments(&header, &folder, uid, &mut imap).await;
            let _ = imap.logout().await;
            result
        }).await.map_err(|_| CoreError::Imap("Истекло время загрузки вложения".into()))??;
        self.read_cached_attachment(attachment_id).await
    }

    pub(crate) async fn restore_attachments<I: ImapClient + ?Sized>(
        &self, header: &MessageHeader, folder: &Folder, uid: u32, imap: &mut I,
    ) -> CoreResult<()> {
        use crate::core::db::messages::{attachments_in_mime_order, set_attachment_downloaded};
        let mailbox = imap.select_folder(&folder.remote_name).await?;
        if folder.uid_validity.is_some() && folder.uid_validity != mailbox.uid_validity.map(i64::from) {
            return Err(CoreError::Sync("Папка изменилась. Синхронизируйте почту.".into()));
        }
        let remote = imap.fetch_messages(&folder.remote_name, &[uid]).await?
            .into_iter().find(|msg| msg.uid == uid)
            .ok_or_else(|| CoreError::NotFound("Письмо отсутствует на сервере".into()))?;
        let parsed = tokio::task::spawn_blocking(move || parse_eml(&remote.raw_rfc822)).await??;
        let id = header.id.clone();
        let stored = self.db.with_conn_async(move |conn| attachments_in_mime_order(conn, &id)).await?;
        if parsed.message_id_header != header.message_id_header || stored.len() != parsed.attachments.len() {
            return Err(CoreError::Sync("Содержимое письма изменилось".into()));
        }
        for (att, part) in stored.into_iter().zip(parsed.attachments) {
            if att.filename != part.filename || att.content_id != part.content_id
                || att.size_bytes != part.data.len() as i64 {
                return Err(CoreError::Sync("Вложение не совпадает с сохранённым описанием".into()));
            }
            if let Some(path) = &att.local_path {
                if att.is_downloaded && tokio::fs::try_exists(path).await? { continue; }
            }
            let path = crate::core::sync::cache_part(&self.attachments_dir, &part.data).await?;
            self.db.with_tx_async(move |tx| set_attachment_downloaded(tx, &att.id, &path)).await?;
        }
        Ok(())
    }

    async fn read_cached_attachment(&self, attachment_id: &str) -> CoreResult<AttachmentPayload> {
        let att_id = attachment_id.to_owned();
        let metadata = self
            .db
            .with_conn_async(move |conn| db_get_attachment(conn, &att_id))
            .await?;

        let bytes = if metadata.is_downloaded {
            if let Some(ref path) = metadata.local_path {
                match tokio::fs::read(path).await {
                    Ok(data) => Some(data),
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
                    Err(err) => return Err(CoreError::Io(err)),
                }
            } else {
                None
            }
        } else {
            None
        };

        Ok(AttachmentPayload { metadata, bytes })
    }

    // -------------------------------------------------------------------------
    // Optimistic Offline-First Actions + sync_queue
    // -------------------------------------------------------------------------

    pub async fn send_email(
        &self,
        mut req: SendEmailRequest,
        sink: &dyn SyncEventSink,
    ) -> CoreResult<SyncQueueItem> {
        if let Some(id) = req.attached_message_id {
            // Freeze the complete attachment before queueing, including for scheduled sends.
            let eml = self.export_message_eml(&id).await?;
            req.email.attachments.push(crate::core::smtp::OutgoingAttachment {
                filename: eml.filename,
                content_type: eml.content_type,
                data: eml.data,
            });
        }
        // Validate addresses & MIME structure eagerly before enqueueing.
        let sender = build_lettre_message(&req.email)?.envelope().from().map(ToString::to_string);
        let account_id = req.account_id.clone();
        let account = self.db.with_conn_async(move |conn| db_get_account(conn, &account_id)).await?;
        if req.protection.is_none() && account.crypto_scheme != 0 {
            req.protection = Some(crate::core::crypto::ProtectionOptions::account_default(&account));
        }
        let mut protected_rfc822 = None;
        if let Some(options) = req.protection.as_ref().filter(|o| o.active()) {
            use base64::Engine;
            if !sender.is_some_and(|s| s.eq_ignore_ascii_case(&account.email)) {
                return Err(CoreError::InvalidInput("Отправитель не совпадает с адресом защищённого ящика".into()));
            }
            let provider = self.crypto_engine.clone().ok_or_else(||
                CoreError::InvalidInput("Защита почты недоступна. Отправка остановлена.".into()))?;
            let protected = crate::core::crypto::WireEngine::new(provider)
                .protect(&req.email, &req.email.from, options.clone())
                .await.map_err(|err| CoreError::InvalidInput(err.to_string()))?;
            protected_rfc822 = Some(base64::engine::general_purpose::STANDARD.encode(protected.rfc822_bytes));
            req.email.text_plain = None;
            req.email.text_html = None;
            req.email.attachments.clear();
        }

        let acc_id = req.account_id.clone();
        let draft_to_supersede = req.draft_message_id.clone();
        let sent_folder_remote = self
            .db
            .with_tx_async(move |tx| {
                // Ensure account exists.
                let _ = db_get_account(tx, &acc_id)?;
                if let Some(draft_id) = draft_to_supersede.as_deref() {
                    let _ = db_supersede_pending_draft_syncs(tx, &acc_id, draft_id)?;
                }
                db_resolve_sent_folder_remote(tx, &acc_id)
            })
            .await?;

        // Start the cancellation window after preparing attachments. Its persisted
        // deadline also drives the countdown in the composer.
        let due = match req.send_at_ts {
            Some(timestamp) => Some(timestamp),
            None => {
                let seconds = self.get_notification_settings(None).await?.undo_send_seconds;
                (seconds > 0).then(|| now_unix_secs() + i64::from(seconds))
            }
        };
        let action = SyncAction::SendEmail(Box::new(SendEmailPayload {
            undo_send: req.send_at_ts.is_none() && due.is_some(),
            protected_rfc822,
            email: req.email,
            draft_message_id: req.draft_message_id,
            sent_folder_remote,
            protection: req.protection,
        }));
        let item = enqueue_action(&self.db, req.account_id.clone(), &action, due).await?;
        self.outbox_changed.send_replace(());
        self.emit_queue_status(&req.account_id, sink).await;
        Ok(item)
    }

    pub async fn set_message_read(
        &self,
        message_id: &str,
        is_read: bool,
        sink: &dyn SyncEventSink,
    ) -> CoreResult<MessageHeader> {
        let msg_id = message_id.to_owned();
        let (header, folder_remote, queued_uid, superseded) = self
            .db
            .with_tx_async(move |tx| {
                let updated = db_set_message_read(tx, &msg_id, is_read)?;
                let folder = db_get_folder(tx, &updated.folder_id)?;
                let mut queued_uid = None;
                let mut superseded = 0usize;
                if let Some(uid) = updated.remote_uid.and_then(|u| u32::try_from(u).ok()) {
                    let action = SyncAction::SetRead(SetReadPayload {
                        folder_remote: folder.remote_name.clone(),
                        remote_uid: uid,
                        is_read,
                    });
                    superseded = db_supersede_pending_set_read(
                        tx,
                        &updated.account_id,
                        &folder.remote_name,
                        uid,
                    )?;
                    db_enqueue_sync_action(
                        tx,
                        &NewSyncQueueItem {
                            id: None,
                            account_id: updated.account_id.clone(),
                            action_type: action.action_type().to_owned(),
                            payload_json: action.to_payload_json()?,
                            next_retry_at: None,
                            created_at: None,
                        },
                    )?;
                    queued_uid = Some(uid);
                }
                Ok((updated, folder.remote_name, queued_uid, superseded))
            })
            .await?;

        debug!(
            message_id = %header.id,
            account_id = %header.account_id,
            folder = %folder_remote,
            remote_uid = ?queued_uid,
            is_read = header.is_read,
            superseded,
            "updated message read state"
        );
        if queued_uid.is_some() {
            self.outbox_changed.send_replace(());
            self.emit_queue_status(&header.account_id, sink).await;
        }
        self.emit_unread_total(sink).await;
        Ok(header)
    }

    pub async fn set_message_flagged(
        &self,
        message_id: &str,
        is_flagged: bool,
        sink: &dyn SyncEventSink,
    ) -> CoreResult<MessageHeader> {
        let msg_id = message_id.to_owned();
        let (header, folder_remote) = self
            .db
            .with_tx_async(move |tx| {
                let updated = db_set_message_flagged(tx, &msg_id, is_flagged)?;
                let folder = db_get_folder(tx, &updated.folder_id)?;
                Ok((updated, folder.remote_name))
            })
            .await?;

        if let Some(uid) = header.remote_uid.and_then(|u| u32::try_from(u).ok()) {
            let action = SyncAction::SetFlagged(SetFlaggedPayload {
                folder_remote,
                remote_uid: uid,
                is_flagged,
            });
            enqueue_action(&self.db, header.account_id.clone(), &action, None).await?;
            self.emit_queue_status(&header.account_id, sink).await;
        }
        Ok(header)
    }

    pub async fn set_message_pinned(
        &self,
        message_id: &str,
        is_pinned: bool,
        sink: &dyn SyncEventSink,
    ) -> CoreResult<MessageHeader> {
        let msg_id = message_id.to_owned();
        let (header, folder_remote) = self
            .db
            .with_tx_async(move |tx| {
                let updated = db_set_message_pinned(tx, &msg_id, is_pinned)?;
                let folder = db_get_folder(tx, &updated.folder_id)?;
                Ok((updated, folder.remote_name))
            })
            .await?;

        if let Some(uid) = header.remote_uid.and_then(|u| u32::try_from(u).ok()) {
            let action = SyncAction::SetPinned(SetPinnedPayload {
                folder_remote,
                remote_uid: uid,
                is_pinned,
            });
            enqueue_action(&self.db, header.account_id.clone(), &action, None).await?;
            self.emit_queue_status(&header.account_id, sink).await;
        }
        Ok(header)
    }

    pub async fn set_message_snoozed(
        &self,
        message_id: &str,
        snoozed_until_ts: Option<i64>,
    ) -> CoreResult<MessageHeader> {
        let msg_id = message_id.to_owned();
        self.db
            .with_tx_async(move |tx| db_set_message_snoozed(tx, &msg_id, snoozed_until_ts))
            .await
    }

    pub async fn move_message(
        &self,
        message_id: &str,
        target_folder_id: &str,
        sink: &dyn SyncEventSink,
    ) -> CoreResult<MessageHeader> {
        let msg_id = message_id.to_owned();
        let target_id = target_folder_id.to_owned();
        let (moved, queued) = self
            .db
            .with_tx_async(move |tx| {
                let current = db_get_message_header(tx, &msg_id)?;
                let source_folder = db_get_folder(tx, &current.folder_id)?;
                let target_folder = db_get_folder(tx, &target_id)?;
                if current.account_id != target_folder.account_id {
                    return Err(CoreError::InvalidInput("Выберите папку в том же ящике".into()));
                }
                if current.folder_id == target_id {
                    return Ok((current, false));
                }
                let uid = current.remote_uid.and_then(|u| u32::try_from(u).ok());
                if let Some(remote_uid) = uid {
                    let action = SyncAction::MoveMessage(MoveMessagePayload {
                        from_folder_remote: source_folder.remote_name,
                        to_folder_remote: target_folder.remote_name,
                        remote_uid,
                    });
                    crate::core::db::sync_queue::enqueue_sync_action(tx,
                        &crate::core::db::models::NewSyncQueueItem {
                            id: None, account_id: current.account_id,
                            action_type: action.action_type().to_owned(),
                            payload_json: action.to_payload_json()?,
                            next_retry_at: None, created_at: None,
                        })?;
                } else if tx.query_row("SELECT awaiting_move FROM messages WHERE id = ?1",
                    [&msg_id], |r| r.get::<_, bool>(0))? {
                    return Err(CoreError::InvalidInput("Дождитесь синхронизации предыдущего перемещения".into()));
                }
                Ok((db_move_message_to_folder(tx, &msg_id, &target_id, None)?, uid.is_some()))
            })
            .await?;

        if queued {
            self.emit_queue_status(&moved.account_id, sink).await;
            self.outbox_changed.send_replace(());
        }
        self.emit_unread_total(sink).await;
        Ok(moved)
    }

    pub async fn delete_message(
        &self,
        message_id: &str,
        permanent: bool,
        sink: &dyn SyncEventSink,
    ) -> CoreResult<DeleteMessageResult> {
        let msg_id = message_id.to_owned();
        let (current, source_folder, trash_folder) = self
            .db
            .with_conn_async(move |conn| {
                let current = db_get_message_header(conn, &msg_id)?;
                let source_folder = db_get_folder(conn, &current.folder_id)?;
                let folders = db_list_folders(conn, &current.account_id)?;
                let trash = folders
                    .into_iter()
                    .find(|f| f.folder_type == FolderType::Trash);
                Ok((current, source_folder, trash))
            })
            .await?;

        if !permanent {
            if let Some(trash) = trash_folder {
                if source_folder.folder_type != FolderType::Trash && trash.id != source_folder.id {
                    let cancel_acc = current.account_id.clone();
                    let cancel_id = current.id.clone();
                    let _ = self
                        .db
                        .with_tx_async(move |tx| {
                            db_supersede_pending_draft_syncs(tx, &cancel_acc, &cancel_id)
                        })
                        .await;
                    self.move_message(&current.id, &trash.id, sink).await?;
                    return Ok(DeleteMessageResult {
                        message_id: current.id,
                        moved_to_trash: true,
                        trash_folder_id: Some(trash.id),
                    });
                }
            }
        }

        let del_id = current.id.clone();
        let del_acc_id = current.account_id.clone();
        self.db
            .with_tx_async(move |tx| {
                let _ = db_supersede_pending_draft_syncs(tx, &del_acc_id, &del_id)?;
                db_delete_message(tx, &del_id)
            })
            .await?;

        if let Some(uid) = current.remote_uid.and_then(|u| u32::try_from(u).ok()) {
            let action = SyncAction::DeleteMessage(DeleteMessagePayload {
                folder_remote: source_folder.remote_name,
                remote_uid: uid,
            });
            enqueue_action(&self.db, current.account_id.clone(), &action, None).await?;
            self.emit_queue_status(&current.account_id, sink).await;
        }
        self.emit_unread_total(sink).await;

        Ok(DeleteMessageResult {
            message_id: current.id,
            moved_to_trash: false,
            trash_folder_id: None,
        })
    }

    // -------------------------------------------------------------------------
    // Mail Rules, Tags & Notification Settings (SPEC.md §8 & §10)
    // -------------------------------------------------------------------------

    pub async fn list_mail_rules(&self, account_id: Option<String>) -> CoreResult<Vec<MailRule>> {
        self.db
            .with_conn_async(move |conn| db_list_rules(conn, account_id.as_deref()))
            .await
    }

    pub async fn create_mail_rule(&self, req: UpsertMailRuleRequest) -> CoreResult<MailRule> {
        self.db
            .with_tx_async(move |tx| db_create_rule(tx, &req))
            .await
    }

    pub async fn update_mail_rule(
        &self,
        rule_id: &str,
        req: UpsertMailRuleRequest,
    ) -> CoreResult<MailRule> {
        let id = rule_id.to_owned();
        self.db
            .with_tx_async(move |tx| db_update_rule(tx, &id, &req))
            .await
    }

    pub async fn delete_mail_rule(&self, rule_id: &str) -> CoreResult<()> {
        let id = rule_id.to_owned();
        self.db
            .with_tx_async(move |tx| db_delete_rule(tx, &id))
            .await
    }

    pub async fn run_mail_rules(
        &self,
        req: RunRulesRequest,
        sink: &dyn SyncEventSink,
    ) -> CoreResult<RetroactiveRunReport> {
        let acc_id = req.account_id.clone();
        let report = self
            .db
            .with_tx_async(move |tx| {
                db_run_rules_retroactively(
                    tx,
                    &req.account_id,
                    req.folder_id.as_deref(),
                    req.rule_id.as_deref(),
                )
            })
            .await?;
        self.emit_queue_status(&acc_id, sink).await;
        self.emit_unread_total(sink).await;
        Ok(report)
    }

    pub async fn list_message_tags(&self, message_id: &str) -> CoreResult<Vec<Tag>> {
        let id = message_id.to_owned();
        self.db
            .with_conn_async(move |conn| db_list_message_tags(conn, &id))
            .await
    }

    pub async fn list_tags(&self, account_id: Option<String>) -> CoreResult<Vec<TagSummary>> {
        self.db
            .with_conn_async(move |conn| db_list_tags(conn, account_id.as_deref()))
            .await
    }

    pub async fn create_tag(&self, name: String, color: Option<String>) -> CoreResult<TagSummary> {
        self.db
            .with_tx_async(move |tx| db_create_tag(tx, &name, color.as_deref()))
            .await
    }

    pub async fn delete_tag(&self, tag_id: &str) -> CoreResult<()> {
        let id = tag_id.to_owned();
        self.db
            .with_tx_async(move |tx| db_delete_tag(tx, &id))
            .await
    }

    pub async fn add_message_tag(
        &self,
        message_id: &str,
        tag_name: String,
        color: Option<String>,
    ) -> CoreResult<Tag> {
        let mid = message_id.to_owned();
        self.db
            .with_tx_async(move |tx| db_add_tag_to_message(tx, &mid, &tag_name, color.as_deref()))
            .await
    }

    pub async fn remove_message_tag(&self, message_id: &str, tag_id: &str) -> CoreResult<()> {
        let mid = message_id.to_owned();
        let tid = tag_id.to_owned();
        self.db
            .with_tx_async(move |tx| db_remove_tag_from_message(tx, &mid, &tid))
            .await
    }

    pub async fn list_saved_searches(
        &self,
        account_id: Option<String>,
    ) -> CoreResult<Vec<SavedSearch>> {
        self.db
            .with_conn_async(move |conn| db_list_saved_searches(conn, account_id.as_deref()))
            .await
    }

    pub async fn create_saved_search(&self, req: NewSavedSearch) -> CoreResult<SavedSearch> {
        self.db
            .with_tx_async(move |tx| db_create_saved_search(tx, &req))
            .await
    }

    pub async fn delete_saved_search(&self, id: &str) -> CoreResult<()> {
        let sid = id.to_owned();
        self.db
            .with_tx_async(move |tx| db_delete_saved_search(tx, &sid))
            .await
    }

    /// Cancels a pending `send_email` item in `sync_queue` before the Undo Send delay elapses.
    pub async fn cancel_pending_send(
        &self,
        queue_item_id: &str,
        sink: &dyn SyncEventSink,
    ) -> CoreResult<CancelSendResult> {
        let qid = queue_item_id.to_owned();
        let account_id_opt = self
            .db
            .with_conn_async(move |conn| match db_get_sync_item(conn, &qid) {
                Ok(item) => Ok(Some(item.account_id)),
                Err(CoreError::NotFound(_)) => Ok(None),
                Err(err) => Err(err),
            })
            .await?;

        let cancel_id = queue_item_id.to_owned();
        let cancelled = self
            .db
            .with_tx_async(move |tx| db_cancel_pending_sync_item(tx, &cancel_id))
            .await?;

        if cancelled {
            self.outbox_changed.send_replace(());
            if let Some(acc_id) = account_id_opt {
                self.emit_queue_status(&acc_id, sink).await;
            }
        }

        Ok(CancelSendResult {
            queue_item_id: queue_item_id.to_owned(),
            cancelled,
        })
    }

    /// Executes an optimistic bulk operation over multiple message IDs (SPEC.md §11).
    pub async fn bulk_message_action(
        &self,
        req: BulkActionRequest,
        sink: &dyn SyncEventSink,
    ) -> CoreResult<BulkActionReport> {
        let mut report = BulkActionReport::default();

        for msg_id in req.message_ids {
            let res: CoreResult<()> = match &req.action {
                BulkActionKind::MarkRead => {
                    self.set_message_read(&msg_id, true, sink).await.map(|_| ())
                }
                BulkActionKind::MarkUnread => self
                    .set_message_read(&msg_id, false, sink)
                    .await
                    .map(|_| ()),
                BulkActionKind::SetFlagged { is_flagged } => self
                    .set_message_flagged(&msg_id, *is_flagged, sink)
                    .await
                    .map(|_| ()),
                BulkActionKind::MoveToFolder { target_folder_id } => self
                    .move_message(&msg_id, target_folder_id, sink)
                    .await
                    .map(|_| ()),
                BulkActionKind::Delete { permanent } => self
                    .delete_message(&msg_id, *permanent, sink)
                    .await
                    .map(|_| ()),
                BulkActionKind::AddTag { tag_name, color } => self
                    .add_message_tag(&msg_id, tag_name.clone(), color.clone())
                    .await
                    .map(|_| ()),
                BulkActionKind::RemoveTag { tag_id } => {
                    self.remove_message_tag(&msg_id, tag_id).await
                }
            };

            if res.is_ok() {
                report.processed += 1;
            } else {
                report.failed += 1;
            }
        }

        Ok(report)
    }

    pub async fn get_notification_settings(
        &self,
        scope_id: Option<String>,
    ) -> CoreResult<NotificationSettings> {
        self.db
            .with_conn_async(move |conn| db_get_notification_settings(conn, scope_id.as_deref()))
            .await
    }

    pub async fn save_notification_settings(
        &self,
        settings: NotificationSettings,
    ) -> CoreResult<NotificationSettings> {
        let saved = self.db
            .with_tx_async(move |tx| db_save_notification_settings(tx, &settings))
            .await?;
        self.schedule_changed.send_replace(());
        Ok(saved)
    }

    pub async fn total_unread_count(&self) -> CoreResult<i64> {
        self.db.with_conn_async(db_total_unread_count).await
    }

    pub async fn build_account_imap_config(
        &self,
        account_id: &str,
        imap_security: Option<ImapSecurity>,
    ) -> CoreResult<ImapConfig> {
        let (account, secret) = self.load_account_with_secret(account_id).await?;
        Ok(build_imap_config(
            &account.imap_host,
            account.imap_port,
            imap_security,
            account.auth_type,
            &account.email,
            &secret,
        ))
    }

    // -------------------------------------------------------------------------
    // Sync Status, Queue Processing & Manual Sync
    // -------------------------------------------------------------------------

    pub async fn active_outgoing_email_count(&self) -> CoreResult<usize> {
        let due_before = now_unix_secs().saturating_add(65);
        self.db
            .with_conn_async(move |conn| db_count_active_outgoing_emails(conn, due_before))
            .await
    }

    pub fn recover_interrupted_queue(&self) -> CoreResult<InterruptedQueueRecovery> {
        self.db.with_tx(|tx| db_recover_interrupted_sync_items(tx))
    }

    pub async fn get_sync_status(&self, account_id: &str) -> CoreResult<SyncStatusSummary> {
        let acc_id = account_id.to_owned();
        self.db
            .with_conn_async(move |conn| {
                let _ = db_get_account(conn, &acc_id)?;
                let items = db_list_sync_items(conn, &acc_id, 100)?;
                let mut pending_count = 0usize;
                let mut in_progress_count = 0usize;
                let mut completed_count = 0usize;
                let mut failed_count = 0usize;
                let mut last_error: Option<String> = None;

                for item in &items {
                    match item.status {
                        SyncStatus::Pending => pending_count += 1,
                        SyncStatus::InProgress => in_progress_count += 1,
                        SyncStatus::Completed => completed_count += 1,
                        SyncStatus::Failed => failed_count += 1,
                    }
                    if last_error.is_none() && item.last_error.is_some() {
                        last_error = item.last_error.clone();
                    }
                }

                Ok(SyncStatusSummary {
                    account_id: acc_id,
                    pending_count,
                    in_progress_count,
                    completed_count,
                    failed_count,
                    last_error,
                    items,
                })
            })
            .await
    }

    pub async fn sync_account_now(
        &self,
        account_id: &str,
        max_messages_per_folder: Option<usize>,
        imap_security: Option<ImapSecurity>,
        smtp_security: Option<SmtpSecurity>,
        sink: &dyn SyncEventSink,
    ) -> CoreResult<ManualSyncResult> {
        let lock = self.sync_locks.lock().await.entry(account_id.to_owned()).or_default().clone();
        let _guard = lock.try_lock().map_err(|_| {
            CoreError::Sync("Ящик уже синхронизируется в фоне".into())
        })?;
        let limit = match max_messages_per_folder {
            Some(n) if n > 0 => n,
            _ => {
                let prefs = self.get_notification_settings(None).await?;
                if prefs.download_all { usize::MAX } else { prefs.messages_per_folder }
            }
        };
        let (account, secret) = self.load_account_with_secret(account_id).await?;
        let imap_cfg = build_imap_config(
            &account.imap_host,
            account.imap_port,
            imap_security,
            account.auth_type,
            &account.email,
            &secret,
        );
        let smtp_cfg = build_smtp_config(
            &account.smtp_host,
            account.smtp_port,
            smtp_security,
            account.auth_type,
            &account.email,
            &secret,
        );

        let mut imap = match AsyncImapClient::connect(&imap_cfg).await {
            Ok(client) => client,
            Err(err) => {
                sink.emit_sync_error(SyncErrorEvent {
                    account_id: account.id.clone(),
                    message: err.to_string(),
                });
                return Err(err);
            }
        };
        let smtp = match LettreSmtpClient::new(&smtp_cfg) {
            Ok(client) => client,
            Err(err) => {
                let _ = imap.logout().await;
                sink.emit_sync_error(SyncErrorEvent {
                    account_id: account.id.clone(),
                    message: err.to_string(),
                });
                return Err(err);
            }
        };

        let result = self
            .sync_account_with_clients(
                &account.id,
                &mut imap,
                &smtp,
                limit,
                sink,
            )
            .await;

        // Never send LOGOUT on a stream that may still expect an APPEND literal.
        if result.is_ok() {
            let _ = imap.logout().await;
        }
        smtp.shutdown().await;
        result
    }

    /// Explicit sidebar action. Background sync must respect the undo deadline.
    pub async fn process_queue_now(
        &self,
        account_id: &str,
        imap_security: Option<ImapSecurity>,
        smtp_security: Option<SmtpSecurity>,
        sink: &dyn SyncEventSink,
    ) -> CoreResult<QueueRunReport> {
        let id = account_id.to_owned();
        let released = self.db.with_tx_async(move |tx| {
            db_release_undo_sends(tx, &id, now_unix_secs())
        }).await?;
        if !released.is_empty() {
            self.emit_queue_update(account_id, sink, released).await;
        }
        self.process_ready_queue(account_id, imap_security, smtp_security, sink).await
    }

    pub(crate) async fn process_ready_queue(
        &self,
        account_id: &str,
        imap_security: Option<ImapSecurity>,
        smtp_security: Option<SmtpSecurity>,
        sink: &dyn SyncEventSink,
    ) -> CoreResult<QueueRunReport> {
        let (account, secret) = self.load_account_with_secret(account_id).await?;
        let imap_cfg = build_imap_config(
            &account.imap_host,
            account.imap_port,
            imap_security,
            account.auth_type,
            &account.email,
            &secret,
        );
        let smtp_cfg = build_smtp_config(
            &account.smtp_host,
            account.smtp_port,
            smtp_security,
            account.auth_type,
            &account.email,
            &secret,
        );

        let mut imap = AsyncImapClient::connect(&imap_cfg).await?;
        let smtp = LettreSmtpClient::new(&smtp_cfg)?;
        let report = process_account_queue_once(
            &self.db,
            &account.id,
            &mut imap,
            &smtp,
            self.crypto_engine.clone(),
            QueueProcessOptions {
                now_ts: now_unix_secs(),
                batch_size: 50,
            },
            BackoffConfig::default(),
        )
        .await;
        match &report {
            Err(err) => self.emit_sync_failure(&account.id, err, sink),
            Ok(q) => {
                if q.completed > 0 {
                    self.refresh_post_queue_folders(&account.id, &mut imap, sink)
                        .await;
                }
                let _ = imap.logout().await;
            }
        }
        smtp.shutdown().await;
        self.emit_queue_status(&account.id, sink).await;
        report
    }

    async fn enqueue_unsynced_local_drafts(&self, account_id: &str) {
        let acc_id = account_id.to_owned();
        let res = self
            .db
            .with_tx_async(move |tx| {
                let account = db_get_account(tx, &acc_id)?;
                let domain = account
                    .email
                    .split('@')
                    .nth(1)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("local.invalid");
                let mut stmt = tx.prepare(
                    "SELECT m.id, f.remote_name, m.message_id_header
                     FROM messages m
                     JOIN folders f ON f.id = m.folder_id
                     WHERE m.account_id = ?1
                       AND f.folder_type = 'drafts'
                       AND m.remote_uid IS NULL
                       AND m.awaiting_move = 0
                       AND NOT EXISTS (SELECT 1 FROM message_security s WHERE s.message_id = m.id AND s.local_only = 1)
                       AND NOT EXISTS (
                           SELECT 1 FROM sync_queue q
                           WHERE q.account_id = m.account_id
                             AND q.action_type = 'sync_draft'
                             AND q.status IN ('pending', 'in_progress')
                             AND json_extract(q.payload_json, '$.draft_message_id') = m.id
                       )",
                )?;
                let rows = stmt.query_map(rusqlite::params![&acc_id], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Option<String>>(2)?,
                    ))
                })?;
                let mut pending = Vec::new();
                for row in rows {
                    pending.push(row?);
                }
                drop(stmt);

                for (draft_id, folder_remote, existing_msg_id) in pending {
                    let msg_id = match existing_msg_id.filter(|s| s.starts_with("<draft-")) {
                        Some(id) => id,
                        None => {
                            let generated = format!("<draft-{}@{domain}>", Uuid::new_v4());
                            tx.execute(
                                "UPDATE messages SET message_id_header = ?1 WHERE id = ?2",
                                rusqlite::params![&generated, &draft_id],
                            )?;
                            generated
                        }
                    };
                    let action = SyncAction::SyncDraft(Box::new(SyncDraftPayload {
                        draft_message_id: draft_id,
                        expected_message_id_header: msg_id,
                        drafts_folder_remote: Some(folder_remote),
                        superseded_message_ids: Vec::new(),
                    }));
                    crate::core::db::sync_queue::enqueue_sync_action(
                        tx,
                        &crate::core::db::models::NewSyncQueueItem {
                            id: None,
                            account_id: acc_id.clone(),
                            action_type: action.action_type().to_owned(),
                            payload_json: action.to_payload_json()?,
                            next_retry_at: None,
                            created_at: None,
                        },
                    )?;
                }
                Ok(())
            })
            .await;
        if let Err(err) = res {
            warn!(account_id = %account_id, error = %err, "failed to enqueue unsynced local drafts");
        }
    }

    async fn refresh_post_queue_folders<I: ImapClient + ?Sized>(
        &self,
        account_id: &str,
        imap: &mut I,
        sink: &dyn SyncEventSink,
    ) {
        let acc_id = account_id.to_owned();
        let mut folders = match self
            .db
            .with_conn_async(move |conn| db_list_folders(conn, &acc_id))
            .await
        {
            Ok(list) => list,
            Err(_) => return,
        };
        let needs_folder_refresh = !folders.iter().any(|f| f.folder_type == FolderType::Sent)
            || !folders.iter().any(|f| f.folder_type == FolderType::Drafts);
        if needs_folder_refresh && sync_folders(&self.db, account_id, imap).await.is_ok() {
            let acc_id = account_id.to_owned();
            if let Ok(refreshed) = self
                .db
                .with_conn_async(move |conn| db_list_folders(conn, &acc_id))
                .await
            {
                folders = refreshed;
            }
        }
        for folder in folders
            .into_iter()
            .filter(|f| matches!(f.folder_type, FolderType::Sent | FolderType::Drafts))
        {
            let res = sync_folder_messages_cached(
                &self.db,
                account_id,
                &folder.id,
                imap,
                self.crypto_engine.clone(),
                50,
                SyncFolderMessagesOptions {
                    cache: Some(&self.attachments_dir),
                    progress: None,
                },
            )
            .await;
            match res {
                Ok(rep) if rep.fetched_messages > 0 => {
                    sink.emit_new_messages(NewMessagesEvent {
                        account_id: account_id.to_owned(),
                        folder_id: folder.id,
                        folder_name: folder.name,
                        count: rep.fetched_messages,
                    });
                }
                Ok(_) => {}
                Err(err) => {
                    warn!(
                        account_id = %account_id,
                        folder = %folder.remote_name,
                        error = %err,
                        "post-queue Sent/Drafts folder sync skipped"
                    );
                }
            }
        }
    }

    /// Orchestrates queue drain, folder/message sync, snooze wakeups, and push events using
    /// injected IMAP/SMTP clients (enables deterministic unit/integration testing).
    pub async fn sync_account_with_clients<I, S>(
        &self,
        account_id: &str,
        imap: &mut I,
        smtp: &S,
        max_messages_per_folder: usize,
        sink: &dyn SyncEventSink,
    ) -> CoreResult<ManualSyncResult>
    where
        I: ImapClient + ?Sized,
        S: SmtpClient + ?Sized,
    {
        sink.emit_sync_progress(SyncProgressEvent {
            account_id: account_id.to_owned(),
            stage: SyncStage::Started,
            folder_name: None,
            processed_folders: 0,
            total_folders: 0,
            fetched_messages: 0,
            error: None,
        });

        let now_ts = now_unix_secs();
        self.enqueue_unsynced_local_drafts(account_id).await;
        let queue_report = match process_account_queue_once(
            &self.db,
            account_id,
            imap,
            smtp,
            self.crypto_engine.clone(),
            QueueProcessOptions {
                now_ts,
                batch_size: 50,
            },
            BackoffConfig::default(),
        )
        .await
        {
            Ok(report) => report,
            Err(err) => {
                self.emit_queue_status(account_id, sink).await;
                self.emit_sync_failure(account_id, &err, sink);
                return Err(err);
            }
        };
        self.emit_queue_status(account_id, sink).await;

        sink.emit_sync_progress(SyncProgressEvent {
            account_id: account_id.to_owned(),
            stage: SyncStage::QueueProcessed,
            folder_name: None,
            processed_folders: 0,
            total_folders: 0,
            fetched_messages: 0,
            error: None,
        });

        let mut folders = match sync_folders(&self.db, account_id, imap).await {
            Ok(list) => list,
            Err(err) => {
                self.emit_sync_failure(account_id, &err, sink);
                return Err(err);
            }
        };

        // A large archive must not delay changes to the inbox on another device.
        folders.sort_by_key(|folder| !folder.remote_name.eq_ignore_ascii_case("INBOX"));
        let total_folders = folders.len();
        sink.emit_sync_progress(SyncProgressEvent {
            account_id: account_id.to_owned(),
            stage: SyncStage::FoldersSynced,
            folder_name: None,
            processed_folders: 0,
            total_folders,
            fetched_messages: 0,
            error: None,
        });

        let mut folder_reports = Vec::with_capacity(total_folders);
        let mut total_fetched = 0usize;
        let mut total_parse_errors = 0usize;

        for (idx, folder) in folders.into_iter().enumerate() {
            let progress = |loaded: usize, total: usize| {
                if total > 50 {
                    sink.emit_sync_progress(SyncProgressEvent {
                        account_id: account_id.to_owned(),
                        stage: SyncStage::Downloading,
                        folder_name: Some(format!("{} · {loaded}/{total}", folder.name)),
                        processed_folders: idx,
                        total_folders,
                        fetched_messages: total_fetched + loaded,
                        error: None,
                    });
                }
            };
            let report = match sync_folder_messages_cached(
                &self.db,
                account_id,
                &folder.id,
                imap,
                self.crypto_engine.clone(),
                max_messages_per_folder,
                SyncFolderMessagesOptions {
                    cache: Some(&self.attachments_dir),
                    progress: Some(&progress),
                },
            )
            .await
            {
                Ok(rep) => rep,
                Err(err) => {
                    self.emit_sync_failure(account_id, &err, sink);
                    return Err(err);
                }
            };

            total_fetched += report.fetched_messages;
            total_parse_errors += report.parse_errors;
            // A new folder must not cause old mail to be announced or silence other folders.
            let initial = report.uid_validity_reset || (report.is_initial_sync && folder.uid_validity.is_none());
            let mut all_candidates = Vec::new();
            for candidate in &report.notification_candidates {
                if !initial || candidate.date_ts >= now_ts {
                    all_candidates.push(candidate.clone());
                }
            }

            if report.fetched_messages > 0 {
                sink.emit_new_messages(NewMessagesEvent {
                    account_id: account_id.to_owned(),
                    folder_id: folder.id.clone(),
                    folder_name: folder.name.clone(),
                    count: report.fetched_messages,
                });
            }

            sink.emit_sync_progress(SyncProgressEvent {
                account_id: account_id.to_owned(),
                stage: SyncStage::FolderSynced,
                folder_name: Some(folder.name),
                processed_folders: idx + 1,
                total_folders,
                fetched_messages: total_fetched,
                error: None,
            });

            // Dispatch storm-protected desktop notifications for eligible newly arrived messages.
            if !all_candidates.is_empty() {
                // Boost incoming replies on watched threads (Watch for Replies, SPEC.md §12)
                // so they pass ImportantOnly filters with priority notification!
                let acc_watch = account_id.to_owned();
                let candidate_ids: Vec<String> =
                    all_candidates.iter().map(|c| c.message_id.clone()).collect();
                if let Ok(watched_ids) = self
                    .db
                    .with_conn_async(move |conn| {
                        db_find_watched_message_ids(conn, &acc_watch, &candidate_ids)
                    })
                    .await
                {
                    if !watched_ids.is_empty() {
                        for cand in &mut all_candidates {
                            if watched_ids.contains(&cand.message_id) {
                                cand.is_flagged = true;
                            }
                        }
                    }
                }

                let acc_scope = account_id.to_owned();
                if let Ok((notif_settings, local_minute)) = self
                    .db
                    .with_conn_async(move |conn| Ok((
                        db_get_notification_settings(conn, Some(&acc_scope))?,
                        current_local_minute_of_day(conn)?,
                    )))
                    .await
                {
                    for event in evaluate_notifications(
                        &notif_settings,
                        &all_candidates,
                        None,
                        initial,
                        local_minute,
                    ) {
                        sink.emit_desktop_notification(event);
                    }
                }
            }
            folder_reports.push(report);
        }

        let unsnoozed = self
            .db
            .with_tx_async(move |tx| db_unsnooze_due_messages(tx, now_ts))
            .await?;

        self.emit_unread_total(sink).await;

        sink.emit_sync_progress(SyncProgressEvent {
            account_id: account_id.to_owned(),
            stage: SyncStage::Completed,
            folder_name: None,
            processed_folders: total_folders,
            total_folders,
            fetched_messages: total_fetched,
            error: None,
        });

        Ok(ManualSyncResult {
            queue: queue_report,
            sync: AccountSyncReport {
                account_id: account_id.to_owned(),
                synced_folders: folder_reports.len(),
                total_fetched_messages: total_fetched,
                total_parse_errors,
                folders: folder_reports,
            },
            unsnoozed_count: unsnoozed.len(),
        })
    }

    async fn load_account_with_secret(&self, account_id: &str) -> CoreResult<(Account, String)> {
        let lookup_id = account_id.to_owned();
        let account = self
            .db
            .with_conn_async(move |conn| db_get_account(conn, &lookup_id))
            .await?;
        let secret = match account.auth_type {
            AuthType::Oauth2 => {
                resolve_valid_access_token(
                    Arc::clone(&self.secrets),
                    &account.credential_ref,
                    &account.email,
                    &account.imap_host,
                    now_unix_secs(),
                )
                .await?
            }
            AuthType::Password => get_secret_async(
                Arc::clone(&self.secrets),
                account.credential_ref.clone(),
            )
            .await?
            .ok_or_else(|| CoreError::SignInRequired(account.email.clone()))?,
        };
        Ok((account, secret))
    }

    async fn emit_queue_status(&self, account_id: &str, sink: &dyn SyncEventSink) {
        self.emit_queue_update(account_id, sink, Vec::new()).await;
    }

    async fn emit_queue_update(
        &self,
        account_id: &str,
        sink: &dyn SyncEventSink,
        released_send_ids: Vec<String>,
    ) {
        if let Ok(summary) = self.get_sync_status(account_id).await {
            sink.emit_queue_updated(QueueUpdatedEvent {
                account_id: summary.account_id,
                released_send_ids,
                pending_count: summary.pending_count,
                in_progress_count: summary.in_progress_count,
                failed_count: summary.failed_count,
                last_error: summary.last_error,
            });
        }
    }

    async fn emit_unread_total(&self, sink: &dyn SyncEventSink) {
        if let Ok(total) = self.total_unread_count().await {
            sink.emit_total_unread_changed(total);
        }
    }

    // -------------------------------------------------------------------------
    // Reply Templates, Signatures, EML Export & Hot SQLite Backup (§11 & §12)
    // -------------------------------------------------------------------------

    pub async fn list_reply_templates(
        &self,
        account_id: Option<String>,
    ) -> CoreResult<Vec<ReplyTemplate>> {
        self.db
            .with_conn_async(move |conn| db_list_reply_templates(conn, account_id.as_deref()))
            .await
    }

    pub async fn save_reply_template(
        &self,
        req: SaveReplyTemplate,
    ) -> CoreResult<ReplyTemplate> {
        self.db
            .with_tx_async(move |tx| db_upsert_reply_template(tx, &req))
            .await
    }

    pub async fn delete_reply_template(&self, id: &str) -> CoreResult<()> {
        let template_id = id.to_owned();
        let deleted = self
            .db
            .with_tx_async(move |tx| db_delete_reply_template(tx, &template_id))
            .await?;
        if !deleted {
            return Err(CoreError::NotFound(format!("reply template {id}")));
        }
        Ok(())
    }

    pub async fn list_signatures(&self, account_id: Option<String>) -> CoreResult<Vec<Signature>> {
        self.db
            .with_conn_async(move |conn| db_list_signatures(conn, account_id.as_deref()))
            .await
    }

    pub async fn save_signature(&self, req: SaveSignature) -> CoreResult<Signature> {
        self.db
            .with_tx_async(move |tx| {
                let _ = db_get_account(tx, &req.account_id)?;
                db_upsert_signature(tx, &req)
            })
            .await
    }

    pub async fn delete_signature(&self, id: &str) -> CoreResult<()> {
        let sig_id = id.to_owned();
        let deleted = self
            .db
            .with_tx_async(move |tx| db_delete_signature(tx, &sig_id))
            .await?;
        if !deleted {
            return Err(CoreError::NotFound(format!("signature {id}")));
        }
        Ok(())
    }

    pub async fn export_message_eml(&self, message_id: &str) -> CoreResult<ExportedEml> {
        let detail = self.get_message_detail(message_id).await?;
        if detail.header.crypto_scheme != 0 {
            let data = self.protected_original(message_id.to_owned()).await?;
            return Ok(ExportedEml {
                filename: crate::core::export::suggested_eml_filename(&detail.header),
                content_type: "message/rfc822".into(),
                size_bytes: data.len(),
                data,
            });
        }
        let mut loaded_attachments = Vec::new();
        for att in &detail.attachments {
            let bytes = self.get_attachment(&att.id).await?.bytes.ok_or_else(|| {
                CoreError::InvalidInput(format!("Не удалось загрузить вложение «{}»", att.filename))
            })?;
            loaded_attachments.push((att.clone(), bytes));
        }

        tokio::task::spawn_blocking(move || export_message_to_eml(&detail, &loaded_attachments))
            .await?
    }

    pub async fn backup_database(
        &self,
        destination_path: Option<String>,
    ) -> CoreResult<BackupReport> {
        let dest = match destination_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(custom) => PathBuf::from(custom),
            None => {
                let base_dir = self
                    .attachments_dir
                    .parent()
                    .unwrap_or(self.attachments_dir.as_path());
                base_dir
                    .join("backups")
                    .join(format!("am-client-backup-{}.db", now_unix_secs()))
            }
        };

        let source = self.db.with_conn_async(|conn| {
            Ok(conn.path().filter(|s| !s.is_empty()).map(PathBuf::from))
        }).await?;
        if let Some(path) = source {
            // In WAL mode a separate reader can take a consistent snapshot without
            // holding the UI connection's mutex for the entire VACUUM.
            return tokio::task::spawn_blocking(move || {
                if dest.exists() && dest.canonicalize()? == path.canonicalize()? {
                    return Err(CoreError::InvalidInput("Выберите другой файл для копии".into()));
                }
                let conn = rusqlite::Connection::open_with_flags(
                    path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
                )?;
                backup_database_to_path(&conn, &dest)
            }).await?;
        }
        self.db.with_conn_async(move |conn| backup_database_to_path(conn, &dest)).await
    }

    // -------------------------------------------------------------------------
    // All Attachments View & Sender Correspondence History (§12)
    // -------------------------------------------------------------------------

    pub async fn list_all_attachments(
        &self,
        filter: AllAttachmentsFilter,
    ) -> CoreResult<Vec<AllAttachmentItem>> {
        self.db
            .with_conn_async(move |conn| db_list_all_attachments(conn, &filter))
            .await
    }

    pub async fn get_sender_history(
        &self,
        account_id: Option<String>,
        sender_email: String,
        limit: Option<usize>,
    ) -> CoreResult<SenderHistoryReport> {
        let cap = limit.unwrap_or(50);
        self.db
            .with_conn_async(move |conn| {
                db_get_sender_history(conn, account_id.as_deref(), &sender_email, cap)
            })
            .await
    }

    // -------------------------------------------------------------------------
    // Contacts Address Book & Recipient Autocomplete (§5 Stage 4 & §9)
    // -------------------------------------------------------------------------

    pub async fn list_contacts(&self, query: Option<String>) -> CoreResult<Vec<Contact>> {
        self.db
            .with_conn_async(move |conn| db_list_contacts(conn, query.as_deref()))
            .await
    }

    pub async fn save_contact(&self, req: SaveContact) -> CoreResult<Contact> {
        self.db
            .with_tx_async(move |tx| db_upsert_contact(tx, &req))
            .await
    }

    pub async fn delete_contact(&self, id: &str) -> CoreResult<()> {
        let contact_id = id.to_owned();
        let deleted = self
            .db
            .with_tx_async(move |tx| db_delete_contact(tx, &contact_id))
            .await?;
        if !deleted {
            return Err(CoreError::NotFound(format!("contact {id}")));
        }
        Ok(())
    }

    pub async fn suggest_contacts(
        &self,
        account_id: Option<String>,
        query: Option<String>,
        limit: Option<usize>,
    ) -> CoreResult<Vec<ContactSuggestion>> {
        let cap = limit.unwrap_or(15);
        self.db
            .with_conn_async(move |conn| {
                db_suggest_contacts(conn, account_id.as_deref(), query.as_deref(), cap)
            })
            .await
    }

    pub async fn import_contacts_from_history(
        &self,
        account_id: Option<String>,
    ) -> CoreResult<ImportContactsReport> {
        self.db
            .with_tx_async(move |tx| db_import_contacts_from_history(tx, account_id.as_deref()))
            .await
    }

    // -------------------------------------------------------------------------
    // Calendar & RFC 5545 .ics Invitations (§5 Stage 4)
    // -------------------------------------------------------------------------

    pub async fn list_calendar_events(
        &self,
        account_id: Option<String>,
        from_ts: Option<i64>,
        to_ts: Option<i64>,
    ) -> CoreResult<Vec<CalendarEvent>> {
        self.db
            .with_conn_async(move |conn| {
                db_list_calendar_events(conn, account_id.as_deref(), from_ts, to_ts)
            })
            .await
    }

    pub async fn save_calendar_event(&self, req: SaveCalendarEvent) -> CoreResult<CalendarEvent> {
        self.db
            .with_tx_async(move |tx| db_upsert_calendar_event(tx, &req))
            .await
    }

    pub async fn set_event_rsvp(
        &self,
        id: &str,
        rsvp_status: RsvpStatus,
    ) -> CoreResult<CalendarEvent> {
        let event_id = id.to_owned();
        self.db
            .with_tx_async(move |tx| db_set_event_rsvp(tx, &event_id, rsvp_status))
            .await
    }

    pub async fn delete_calendar_event(&self, id: &str) -> CoreResult<()> {
        let event_id = id.to_owned();
        let deleted = self
            .db
            .with_tx_async(move |tx| db_delete_calendar_event(tx, &event_id))
            .await?;
        if !deleted {
            return Err(CoreError::NotFound(format!("calendar event {id}")));
        }
        Ok(())
    }

    /// Inspects a cached email's `.ics` / `text/calendar` attachments (or inline VCALENDAR)
    /// and returns parsed `VEVENT` previews without modifying the calendar yet.
    pub async fn parse_message_ics(&self, message_id: &str) -> CoreResult<Vec<ParsedIcsEvent>> {
        let detail = self.get_message_detail(message_id).await?;
        let mut raw_payloads: Vec<String> = Vec::new();

        for att in &detail.attachments {
            let ct_lower = att.content_type.to_ascii_lowercase();
            let name_lower = att.filename.to_ascii_lowercase();
            let is_ics = ct_lower.starts_with("text/calendar")
                || ct_lower == "application/ics"
                || name_lower.ends_with(".ics");
            if !is_ics || !att.is_downloaded {
                continue;
            }
            if let Some(ref path) = att.local_path {
                match tokio::fs::read(path).await {
                    Ok(bytes) => raw_payloads.push(String::from_utf8_lossy(&bytes).into_owned()),
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                    Err(err) => return Err(CoreError::Io(err)),
                }
            }
        }

        if let Some(plain) = detail.body.as_ref().and_then(|b| b.text_plain.as_deref()) {
            if plain.contains("BEGIN:VCALENDAR") {
                raw_payloads.push(plain.to_owned());
            }
        }

        let mut events: Vec<ParsedIcsEvent> = Vec::new();
        for raw in raw_payloads {
            for ev in parse_ics_events(&raw)? {
                if !events.iter().any(|existing| existing.uid == ev.uid) {
                    events.push(ev);
                }
            }
        }
        Ok(events)
    }

    /// Imports one or more RFC 5545 `VEVENT` entries from raw `.ics` text (or directly from a
    /// message's `.ics` attachments when `ics_text` is empty) into `calendar_events`.
    pub async fn import_ics_events(
        &self,
        account_id: Option<String>,
        source_message_id: Option<String>,
        ics_text: Option<String>,
        rsvp_status: Option<RsvpStatus>,
    ) -> CoreResult<Vec<CalendarEvent>> {
        let parsed = match ics_text
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(raw) => parse_ics_events(raw)?,
            None => match source_message_id.as_deref() {
                Some(msg_id) => self.parse_message_ics(msg_id).await?,
                None => {
                    return Err(CoreError::InvalidInput(
                        "either ics_text or source_message_id must be provided".into(),
                    ));
                }
            },
        };

        if parsed.is_empty() {
            return Err(CoreError::InvalidInput(
                "no valid VEVENT entries found in .ics data".into(),
            ));
        }

        let chosen_rsvp = rsvp_status.unwrap_or(RsvpStatus::Accepted);
        self.db
            .with_tx_async(move |tx| {
                let mut saved = Vec::with_capacity(parsed.len());
                for ev in parsed {
                    let req = SaveCalendarEvent {
                        id: None,
                        account_id: account_id.clone(),
                        uid: Some(ev.uid),
                        summary: ev.summary,
                        description: ev.description,
                        location: ev.location,
                        organizer: ev.organizer,
                        attendees: ev.attendees,
                        start_ts: ev.start_ts,
                        end_ts: ev.end_ts,
                        all_day: ev.all_day,
                        status: Some(ev.status),
                        rsvp_status: Some(chosen_rsvp),
                        source_message_id: source_message_id.clone(),
                    };
                    saved.push(db_upsert_calendar_event(tx, &req)?);
                }
                Ok(saved)
            })
            .await
    }

    // -------------------------------------------------------------------------
    // Local Tasks & Notes (§12)
    // -------------------------------------------------------------------------

    pub async fn list_tasks(&self, account_id: Option<String>) -> CoreResult<Vec<TaskItem>> {
        self.db
            .with_conn_async(move |conn| db_list_tasks(conn, account_id.as_deref()))
            .await
    }

    pub async fn save_task(&self, req: SaveTaskRequest) -> CoreResult<TaskItem> {
        self.db
            .with_tx_async(move |tx| db_upsert_task(tx, &req))
            .await
    }

    pub async fn set_task_status(&self, id: &str, status: TaskStatus) -> CoreResult<TaskItem> {
        let task_id = id.to_owned();
        self.db
            .with_tx_async(move |tx| db_set_task_status(tx, &task_id, status))
            .await
    }

    pub async fn delete_task(&self, id: &str) -> CoreResult<()> {
        let task_id = id.to_owned();
        let deleted = self
            .db
            .with_tx_async(move |tx| db_delete_task(tx, &task_id))
            .await?;
        if !deleted {
            return Err(CoreError::NotFound(format!("task {id}")));
        }
        Ok(())
    }

    pub async fn list_notes(
        &self,
        account_id: Option<String>,
        query: Option<String>,
    ) -> CoreResult<Vec<NoteItem>> {
        self.db
            .with_conn_async(move |conn| db_list_notes(conn, account_id.as_deref(), query.as_deref()))
            .await
    }

    pub async fn save_note(&self, req: SaveNoteRequest) -> CoreResult<NoteItem> {
        self.db
            .with_tx_async(move |tx| db_upsert_note(tx, &req))
            .await
    }

    pub async fn delete_note(&self, id: &str) -> CoreResult<()> {
        let note_id = id.to_owned();
        let deleted = self
            .db
            .with_tx_async(move |tx| db_delete_note(tx, &note_id))
            .await?;
        if !deleted {
            return Err(CoreError::NotFound(format!("note {id}")));
        }
        Ok(())
    }

    // -------------------------------------------------------------------------
    // Favorite Folders & Quick Actions Macros (§12)
    // -------------------------------------------------------------------------

    pub async fn set_folder_favorite(
        &self,
        folder_id: &str,
        is_favorite: bool,
    ) -> CoreResult<Folder> {
        let id = folder_id.to_owned();
        self.db
            .with_tx_async(move |tx| db_set_folder_favorite(tx, &id, is_favorite))
            .await
    }

    pub async fn reorder_folders(
        &self,
        account_id: &str,
        ordered_folder_ids: Vec<String>,
    ) -> CoreResult<Vec<Folder>> {
        let acc = account_id.to_owned();
        self.db
            .with_tx_async(move |tx| db_reorder_folders(tx, &acc, &ordered_folder_ids))
            .await
    }

    pub async fn list_quick_actions(
        &self,
        account_id: Option<String>,
    ) -> CoreResult<Vec<QuickAction>> {
        self.db
            .with_conn_async(move |conn| db_list_quick_actions(conn, account_id.as_deref()))
            .await
    }

    pub async fn save_quick_action(&self, req: SaveQuickAction) -> CoreResult<QuickAction> {
        self.db
            .with_tx_async(move |tx| db_upsert_quick_action(tx, &req))
            .await
    }

    pub async fn delete_quick_action(&self, id: &str) -> CoreResult<()> {
        let qa_id = id.to_owned();
        let deleted = self
            .db
            .with_tx_async(move |tx| db_delete_quick_action(tx, &qa_id))
            .await?;
        if !deleted {
            return Err(CoreError::NotFound(format!("quick action {id}")));
        }
        Ok(())
    }

    pub async fn run_quick_action(
        &self,
        action_id: &str,
        message_ids: Vec<String>,
        sink: &dyn SyncEventSink,
    ) -> CoreResult<BulkActionReport> {
        let id = action_id.to_owned();
        let action = self
            .db
            .with_conn_async(move |conn| db_get_quick_action(conn, &id))
            .await?
            .ok_or_else(|| CoreError::NotFound(format!("quick action {action_id}")))?;

        let mut report = BulkActionReport::default();
        for msg_id in message_ids {
            let mut failed_msg = false;
            if let Some(is_read) = action.mark_read {
                if self.set_message_read(&msg_id, is_read, sink).await.is_err() {
                    failed_msg = true;
                }
            }
            if !failed_msg {
                if let Some(is_flagged) = action.set_flagged {
                    if self.set_message_flagged(&msg_id, is_flagged, sink).await.is_err() {
                        failed_msg = true;
                    }
                }
            }
            if !failed_msg {
                if let Some(ref tag_name) = action.add_tag_name {
                    if self.add_message_tag(&msg_id, tag_name.clone(), None).await.is_err() {
                        failed_msg = true;
                    }
                }
            }
            if !failed_msg {
                if action.delete_message {
                    if self.delete_message(&msg_id, false, sink).await.is_err() {
                        failed_msg = true;
                    }
                } else if let Some(ref target_folder) = action.move_to_folder_id {
                    if self.move_message(&msg_id, target_folder, sink).await.is_err() {
                        failed_msg = true;
                    }
                }
            }

            if failed_msg {
                report.failed += 1;
            } else {
                report.processed += 1;
            }
        }
        Ok(report)
    }

    // -------------------------------------------------------------------------
    // Watch for Replies (§12)
    // -------------------------------------------------------------------------

    pub async fn set_thread_watched(
        &self,
        account_id: &str,
        thread_id: &str,
        subject: &str,
        watched: bool,
    ) -> CoreResult<bool> {
        let acc = account_id.to_owned();
        let tid = thread_id.to_owned();
        let subj = subject.to_owned();
        self.db
            .with_tx_async(move |tx| db_set_thread_watched(tx, &acc, &tid, &subj, watched))
            .await
    }

    pub async fn list_watched_threads(
        &self,
        account_id: Option<String>,
    ) -> CoreResult<Vec<WatchedThread>> {
        self.db
            .with_conn_async(move |conn| db_list_watched_threads(conn, account_id.as_deref()))
            .await
    }

    // -------------------------------------------------------------------------
    // Attachment Text FTS5 Indexing & Crypto Provider Inspection (§12)
    // -------------------------------------------------------------------------

    pub async fn index_downloaded_attachments(
        &self,
        account_id: Option<String>,
        limit: Option<usize>,
    ) -> CoreResult<AttachmentIndexReport> {
        let cap = limit.unwrap_or(200);
        let candidates = self
            .db
            .with_conn_async(move |conn| {
                list_unindexed_downloaded_attachments(conn, account_id.as_deref(), cap)
            })
            .await?;

        let mut report = AttachmentIndexReport {
            scanned: candidates.len(),
            indexed: 0,
            skipped: 0,
        };
        let mut ready: Vec<(String, String, String, String)> = Vec::new();

        for row in candidates {
            let bytes = match tokio::fs::read(&row.local_path).await {
                Ok(b) => b,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    report.skipped += 1;
                    continue;
                }
                Err(err) => return Err(CoreError::Io(err)),
            };
            if let Some(text) = extract_searchable_text(&row.filename, &row.content_type, &bytes) {
                ready.push((row.id, row.message_id, row.filename, text));
            } else {
                report.skipped += 1;
            }
        }

        if !ready.is_empty() {
            let count = ready.len();
            self.db
                .with_tx_async(move |tx| {
                    for (att_id, msg_id, filename, text) in &ready {
                        upsert_attachment_fts(tx, att_id, msg_id, filename, text)?;
                    }
                    Ok(())
                })
                .await?;
            report.indexed = count;
        }

        Ok(report)
    }

    pub async fn search_attachments_text(
        &self,
        account_id: Option<String>,
        query: String,
        limit: Option<usize>,
    ) -> CoreResult<Vec<AttachmentSearchHit>> {
        let cap = limit.unwrap_or(100);
        self.db
            .with_conn_async(move |conn| {
                search_attachments_fts(conn, account_id.as_deref(), &query, cap)
            })
            .await
    }

    pub async fn inspect_message_crypto(
        &self,
        message_id: &str,
    ) -> CoreResult<MessageCryptoStatus> {
        let detail = self.get_message_detail(message_id).await?;
        let h = &detail.header;
        if h.crypto_scheme != 0 && (h.is_signed || h.is_encrypted) {
            use crate::core::crypto::{CryptoScheme, SignatureState};
            return Ok(MessageCryptoStatus {
                scheme: if h.crypto_scheme == 1 { CryptoScheme::Pgp } else { CryptoScheme::Smime },
                is_signed: h.is_signed,
                is_encrypted: h.is_encrypted,
                signature_state: if h.is_signed {SignatureState::Unverified} else {SignatureState::NotSigned},
                summary: String::new(),
            });
        }
        PassiveCryptoProvider.inspect_message(&detail).await
    }

    // -------------------------------------------------------------------------
    // Import / Export (.eml, vCard .vcf, iCalendar .ics) (§5 Stage 4 & §11)
    // -------------------------------------------------------------------------

    pub async fn import_eml_into_folder(
        &self,
        account_id: &str,
        folder_id: &str,
        raw_bytes: Vec<u8>,
    ) -> CoreResult<MessageDetail> {
        let acc = account_id.to_owned();
        let fld = folder_id.to_owned();
        let folder = self
            .db
            .with_conn_async(move |conn| db_get_folder(conn, &fld))
            .await?;
        if folder.account_id != acc {
            return Err(CoreError::InvalidInput(format!(
                "folder {} does not belong to account {}",
                folder.id, acc
            )));
        }

        let (parsed, security, raw_bytes) = tokio::task::spawn_blocking(move || {
            parse_eml(&raw_bytes).map(|p| (p, crate::core::crypto::wire::detect(&raw_bytes), raw_bytes))
        }).await??;
        let fallback_ts = parsed.date_ts.unwrap_or_else(now_unix_secs);
        let mut upsert =
            parsed.to_upsert_message(&acc, &folder.id, None, false, false, false, fallback_ts)?;
        if let Some(info) = &security {
            upsert.crypto_scheme = info.scheme as i64;
            upsert.is_signed = info.is_signed;
            upsert.is_encrypted = info.is_encrypted;
            upsert.signature_state = info.signature_state as i64;
        }
        // Generate an explicit local ID so multiple imported .eml files don't collide on NULL remote_uid.
        upsert.id = Some(Uuid::new_v4().to_string());

        let mut attachments = parsed.to_new_attachments();
        if !parsed.attachments.is_empty() {
            tokio::fs::create_dir_all(&self.attachments_dir).await?;
            for (idx, att) in parsed.attachments.iter().enumerate() {
                let safe_name: String = att
                    .filename
                    .chars()
                    .map(|c| match c {
                        '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
                        c if c.is_control() => '_',
                        c => c,
                    })
                    .collect();
                let target_path = self
                    .attachments_dir
                    .join(format!("{}-{}", Uuid::new_v4(), safe_name));
                tokio::fs::write(&target_path, &att.data).await?;
                if let Some(meta) = attachments.get_mut(idx) {
                    meta.local_path = Some(target_path.to_string_lossy().into_owned());
                    meta.is_downloaded = true;
                }
            }
        }

        let text_plain = parsed.text_plain;
        let text_html = parsed.text_html;
        self.db
            .with_tx_async(move |tx| {
                let detail = db_save_message_full(
                    tx,
                    &upsert,
                    text_plain.as_deref(),
                    text_html.as_deref(),
                    None,
                    None,
                    &attachments,
                )?;
                if security.is_some() {
                    tx.execute(
                        "INSERT INTO message_security(message_id, original_mime) VALUES (?1, ?2)",
                        rusqlite::params![detail.header.id, raw_bytes],
                    )?;
                }
                Ok(detail)
            })
            .await
    }

    pub async fn import_vcards(&self, raw_vcf: String) -> CoreResult<ImportContactsReport> {
        self.db
            .with_tx_async(move |tx| db_import_vcards(tx, &raw_vcf))
            .await
    }

    pub async fn export_vcards(&self) -> CoreResult<String> {
        self.db
            .with_conn_async(|conn| {
                let contacts = db_list_contacts(conn, None)?;
                Ok(db_export_vcards(&contacts))
            })
            .await
    }

    pub async fn export_calendar_ics(&self, account_id: Option<String>) -> CoreResult<String> {
        self.db
            .with_conn_async(move |conn| {
                let events = db_list_calendar_events(conn, account_id.as_deref(), None, None)?;
                Ok(export_calendar_to_ics(&events))
            })
            .await
    }

    fn emit_sync_failure(&self, account_id: &str, err: &CoreError, sink: &dyn SyncEventSink) {
        let message = err.to_string();
        sink.emit_sync_progress(SyncProgressEvent {
            account_id: account_id.to_owned(),
            stage: SyncStage::Failed,
            folder_name: None,
            processed_folders: 0,
            total_folders: 0,
            fetched_messages: 0,
            error: Some(message.clone()),
        });
        sink.emit_sync_error(SyncErrorEvent {
            account_id: account_id.to_owned(),
            message,
        });
    }
}

pub fn default_imap_security(port: u16) -> ImapSecurity {
    match port {
        143 => ImapSecurity::StartTls,
        _ => ImapSecurity::Tls,
    }
}

pub fn default_smtp_security(port: u16) -> SmtpSecurity {
    match port {
        465 => SmtpSecurity::Tls,
        _ => SmtpSecurity::StartTls,
    }
}

fn build_imap_config(
    host: &str,
    port: u16,
    security: Option<ImapSecurity>,
    auth_type: AuthType,
    email: &str,
    secret: &str,
) -> ImapConfig {
    let auth = match auth_type {
        AuthType::Password => ImapAuth::Password {
            username: email.to_owned(),
            password: secret.to_owned(),
        },
        AuthType::Oauth2 => ImapAuth::OAuth2 {
            username: email.to_owned(),
            access_token: secret.to_owned(),
        },
    };
    ImapConfig {
        host: host.trim().to_owned(),
        port,
        security: security.unwrap_or_else(|| default_imap_security(port)),
        auth,
        connect_timeout_secs: 30,
    }
}

fn build_smtp_config(
    host: &str,
    port: u16,
    security: Option<SmtpSecurity>,
    auth_type: AuthType,
    email: &str,
    secret: &str,
) -> SmtpConfig {
    let resolved_security = security.unwrap_or_else(|| default_smtp_security(port));
    // Local plain SMTP test servers may omit authentication when secret is empty; here secret is non-empty.
    let (username, password) = if resolved_security == SmtpSecurity::Plain {
        (None, None)
    } else {
        (Some(email.to_owned()), Some(secret.to_owned()))
    };
    SmtpConfig {
        host: host.trim().to_owned(),
        port,
        security: resolved_security,
        username,
        password,
        use_xoauth2: auth_type == AuthType::Oauth2,
        timeout_secs: 30,
    }
}

async fn verify_imap_and_smtp(imap_cfg: &ImapConfig, smtp_cfg: &SmtpConfig) -> CoreResult<()> {
    let mut imap = AsyncImapClient::connect(imap_cfg).await?;
    imap.test_connection().await?;
    let _ = imap.logout().await;

    let smtp = LettreSmtpClient::new(smtp_cfg)?;
    let smtp_res = smtp.test_connection().await;
    smtp.shutdown().await;
    smtp_res
}

fn apply_saved_oauth_record(profile: &mut ProviderProfile, record: &OAuthProviderAppRecord) {
    if let Some(ref mut oauth) = profile.oauth {
        oauth.client_id = Some(record.client_id.clone());
        oauth.has_client_secret = oauth.has_client_secret || record.has_client_secret;
        oauth.redirect_port = record.redirect_port;
    }
}
