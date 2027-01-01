export type AuthType = "password" | "oauth2";
export type ProviderId = "gmail" | "yandex" | "mail_ru" | "outlook" | "custom";
export type FolderType = "inbox" | "sent" | "drafts" | "trash" | "spam" | "custom";
export type SyncStatus = "pending" | "in_progress" | "completed" | "failed";
export type ImapSecurity = "tls" | "start_tls" | "plain";
export type SmtpSecurity = "tls" | "start_tls" | "plain";

export interface OAuthProviderConfig {
  auth_url: string;
  token_url: string;
  scopes: string[];
  client_id: string | null;
  has_client_secret: boolean;
  redirect_port: number | null;
  client_id_env: string;
  default_redirect_path: string;
  extra_auth_params: [string, string][];
  console_url: string;
  console_hint: string;
}

export interface SaveOAuthProviderAppRequest {
  provider_id: ProviderId;
  client_id: string;
  client_secret?: string | null;
  redirect_port?: number | null;
}

export interface ProviderProfile {
  id: ProviderId;
  display_name: string;
  domains: string[];
  imap_host: string;
  imap_port: number;
  imap_security: ImapSecurity;
  smtp_host: string;
  smtp_port: number;
  smtp_security: SmtpSecurity;
  supports_oauth2: boolean;
  recommended_auth: AuthType;
  app_password_url: string | null;
  app_password_hint: string | null;
  oauth: OAuthProviderConfig | null;
}

export interface StartOAuthLoginRequest {
  email?: string | null;
  provider_id?: ProviderId | null;
  client_id?: string | null;
  client_secret?: string | null;
  redirect_port?: number | null;
  auth_url?: string | null;
  token_url?: string | null;
  scopes?: string[] | null;
  open_browser?: boolean | null;
  timeout_secs?: number | null;
  save_client_config?: boolean | null;
}

export interface OAuthLoginStartResponse {
  session_id: string;
  provider_id: ProviderId;
  auth_url: string;
  redirect_uri: string;
}

export interface OAuthLoginResult {
  provider_id: ProviderId;
  token_json: string;
  expires_at_ts: number | null;
  has_refresh_token: boolean;
  scope: string | null;
  email: string | null;
}
export type SyncStage =
  | "started"
  | "queue_processed"
  | "folders_synced"
  | "downloading"
  | "folder_synced"
  | "completed"
  | "failed";

export interface CommandError {
  code: string;
  message: string;
}

export interface Account {
  id: string;
  email: string;
  display_name: string;
  imap_host: string;
  imap_port: number;
  smtp_host: string;
  smtp_port: number;
  auth_type: AuthType;
  credential_ref: string;
  created_at: number;
  // Crypto settings
  crypto_scheme: number; // 0=none, 1=pgp, 2=smime
  auto_sign: boolean;
  auto_encrypt: boolean;
  sign_cert_thumbprint?: string | null;
  auto_decrypt: boolean;
  auto_verify: boolean;
}

export interface CreateAccountRequest {
  email: string;
  display_name: string;
  imap_host: string;
  imap_port: number;
  smtp_host: string;
  smtp_port: number;
  auth_type: AuthType;
  secret: string;
  imap_security?: ImapSecurity | null;
  smtp_security?: SmtpSecurity | null;
  verify_connection?: boolean | null;
  // Crypto settings
  crypto_scheme?: number; // 0=none, 1=pgp, 2=smime
  auto_sign?: boolean;
  auto_encrypt?: boolean;
  sign_cert_thumbprint?: string | null;
  auto_decrypt?: boolean;
  auto_verify?: boolean;
}

export interface UpdateAccountRequest {
  id: string;
  email: string;
  display_name: string;
  imap_host: string;
  imap_port: number;
  smtp_host: string;
  smtp_port: number;
  auth_type: AuthType;
  secret?: string | null;
  imap_security?: ImapSecurity | null;
  smtp_security?: SmtpSecurity | null;
  verify_connection?: boolean | null;
  // Crypto settings
  crypto_scheme?: number; // 0=none, 1=pgp, 2=smime
  auto_sign?: boolean;
  auto_encrypt?: boolean;
  sign_cert_thumbprint?: string | null;
  auto_decrypt?: boolean;
  auto_verify?: boolean;
}

export interface Folder {
  id: string;
  account_id: string;
  name: string;
  remote_name: string;
  folder_type: FolderType;
  unread_count: number;
  uid_validity: number | null;
  last_synced_uid: number;
  is_favorite?: boolean;
  sort_order?: number;
}

export interface MessageHeader {
  id: string;
  account_id: string;
  folder_id: string;
  remote_uid: number | null;
  message_id_header: string | null;
  in_reply_to: string | null;
  references_header: string | null;
  thread_id: string | null;
  subject: string;
  from_addr: string;
  to_addrs_json: string;
  cc_addrs_json: string;
  date_ts: number;
  snippet: string;
  is_read: boolean;
  is_flagged: boolean;
  is_pinned: boolean;
  snoozed_until_ts: number | null;
  has_attachments: boolean;
  raw_size: number;
  // Crypto fields
  crypto_scheme: number;
  is_signed: boolean;
  is_encrypted: boolean;
  signature_state: number;
  signature_summary: string;
}

export type MessageIndexEntry = Pick<MessageHeader,
  "id" | "folder_id" | "thread_id" | "date_ts" | "is_read" | "is_flagged" | "is_pinned" | "has_attachments"
>;

export type MessagePreview = Pick<MessageHeader,
  "id" | "subject" | "from_addr" | "snippet" | "snoozed_until_ts"
> & { match_snippet: string | null };

export interface MessageBody {
  message_id: string;
  text_plain: string | null;
  text_html_sanitized: string | null;
  // Decrypted content (for S/MIME/PGP decryption)
  text_plain_decrypted: string | null;
  text_html_decrypted: string | null;
}

export interface AttachedEmail {
  subject: string;
  from_display: string;
  to: { email: string }[];
  cc: { email: string }[];
  date_ts: number | null;
  text_plain: string | null;
  text_html: string | null;
  attachments: Pick<Attachment, "filename" | "content_type" | "content_id" | "size_bytes">[];
}

export interface Attachment {
  id: string;
  message_id: string;
  filename: string;
  content_type: string;
  size_bytes: number;
  content_id: string | null;
  local_path: string | null;
  is_downloaded: boolean;
}

export interface OpenedMessage {
  status: MessageCryptoStatus;
  text_plain: string | null;
  text_html: string | null;
  attachments: (OutgoingAttachment & { content_id: string | null })[];
}

export interface MessageDetail {
  draft_protection?: ProtectionOptions;
  header: MessageHeader;
  body: MessageBody | null;
  attachments: Attachment[];
}

export interface AttachmentPayload {
  metadata: Attachment;
  bytes: number[] | null;
}

export interface ListMessagesRequest {
  folder_id: string;
  unread_only?: boolean;
  flagged_only?: boolean;
  pinned_only?: boolean;
  with_attachments_only?: boolean;
  include_snoozed?: boolean;
  limit?: number;
  offset?: number;
}

export interface MessagePage {
  items: MessageHeader[];
  total: number;
  limit: number;
  offset: number;
  has_more: boolean;
}

export interface SearchMessagesRequest {
  query: string;
  account_id?: string | null;
  folder_id?: string | null;
  unread_only?: boolean;
  flagged_only?: boolean;
  pinned_only?: boolean;
  with_attachments_only?: boolean;
  limit?: number;
  offset?: number;
}

export interface SearchHit {
  message: MessageHeader;
  match_snippet: string | null;
  rank: number;
}

export interface OutgoingAttachment {
  filename: string;
  content_type: string;
  data: number[];
}

export interface OutgoingEmail {
  from: string;
  to: string[];
  cc: string[];
  bcc: string[];
  reply_to?: string | null;
  in_reply_to?: string | null;
  references?: string | null;
  subject: string;
  text_plain?: string | null;
  text_html?: string | null;
  attachments: OutgoingAttachment[];
  read_receipt_to?: string | null;
}

export type CryptoScheme = "none" | "smime" | "pgp";

export interface SmimeOptions {
  sign: boolean;
  encrypt: boolean;
  sign_cert_thumbprint?: string | null;
  // Mapping of recipient email -> certificate thumbprint for encryption
  recipient_certs?: Record<string, string>;
}

export interface PgpOptions {
  sign: boolean;
  encrypt: boolean;
  sign_key_fingerprint?: string | null;
}

export type ProtectionOptions =
  | { scheme: "none" }
  | { scheme: "smime"; options: SmimeOptions }
  | { scheme: "pgp"; options: PgpOptions };

export interface SendEmailRequest {
  attached_message_id?: string | null;
  account_id: string;
  email: OutgoingEmail;
  draft_message_id?: string | null;
  send_at_ts?: number | null;
  protection?: ProtectionOptions;
}

export interface SaveDraftRequest {
  protection?: ProtectionOptions;
  account_id: string;
  draft_id?: string | null;
  to: string[];
  cc: string[];
  in_reply_to?: string | null;
  references?: string | null;
  subject: string;
  text_plain?: string | null;
  text_html?: string | null;
}

export interface DeleteMessageResult {
  message_id: string;
  moved_to_trash: boolean;
  trash_folder_id: string | null;
}

export interface SyncQueueItem {
  id: string;
  account_id: string;
  action_type: string;
  payload_json: string;
  status: SyncStatus;
  retry_count: number;
  last_error: string | null;
  next_retry_at: number | null;
  created_at: number;
}

export interface SyncStatusSummary {
  account_id: string;
  pending_count: number;
  in_progress_count: number;
  completed_count: number;
  failed_count: number;
  last_error: string | null;
  items: SyncQueueItem[];
}

export interface QueueRunReport {
  picked_up: number;
  completed: number;
  rescheduled: number;
  failed: number;
}

export interface FolderSyncReport {
  folder_id: string;
  remote_name: string;
  uid_validity_reset: boolean;
  fetched_messages: number;
  parse_errors: number;
  last_synced_uid: number;
}

export interface AccountSyncReport {
  account_id: string;
  synced_folders: number;
  total_fetched_messages: number;
  total_parse_errors: number;
  folders: FolderSyncReport[];
}

export interface ManualSyncResult {
  queue: QueueRunReport;
  sync: AccountSyncReport;
  unsnoozed_count: number;
}

export interface SyncProgressEvent {
  account_id: string;
  stage: SyncStage;
  folder_name: string | null;
  processed_folders: number;
  total_folders: number;
  fetched_messages: number;
  error: string | null;
}

export interface NewMessagesEvent {
  account_id: string;
  folder_id: string;
  folder_name: string;
  count: number;
}

export interface QueueUpdatedEvent {
  account_id: string;
  released_send_ids: string[];
  pending_count: number;
  in_progress_count: number;
  failed_count: number;
  last_error: string | null;
}

export interface SyncErrorEvent {
  account_id: string;
  message: string;
}

export interface DesktopNotificationEvent {
  account_id: string;
  folder_id: string;
  message_id: string | null;
  title: string;
  body: string;
  is_summary: boolean;
  count: number;
  play_sound: boolean;
  sound_only?: boolean;
  sound_file?: string | null;
}

// -----------------------------------------------------------------------------
// Mail Rules (SPEC.md §8) & Notification Settings (SPEC.md §10)
// -----------------------------------------------------------------------------

export type RuleMatchMode = "all" | "any";

export type RuleCondition =
  | { type: "from_equals"; value: string }
  | { type: "from_contains"; value: string }
  | { type: "from_regex"; value: string }
  | { type: "to_cc_contains"; value: string }
  | { type: "subject_contains"; value: string }
  | { type: "body_contains"; value: string }
  | { type: "has_attachments"; value: boolean }
  | { type: "account_id"; value: string };

export type RuleAction =
  | { type: "move_to_folder"; folder_id: string }
  | { type: "copy_to_folder"; folder_id: string }
  | { type: "mark_as_read" }
  | { type: "set_flag" }
  | { type: "add_tag"; tag_name: string; color?: string | null }
  | { type: "move_to_trash" }
  | { type: "move_to_spam" }
  | { type: "delete_permanent" }
  | { type: "play_sound"; file: string }
  | { type: "suppress_notification" };

export interface MailRule {
  id: string;
  name: string;
  account_id: string | null;
  priority: number;
  enabled: boolean;
  match_mode: RuleMatchMode;
  stop_processing: boolean;
  conditions: RuleCondition[];
  actions: RuleAction[];
  created_at: number;
  updated_at: number;
}

export interface UpsertMailRuleRequest {
  name: string;
  account_id?: string | null;
  priority: number;
  enabled: boolean;
  match_mode: RuleMatchMode;
  stop_processing: boolean;
  conditions: RuleCondition[];
  actions: RuleAction[];
}

export interface RunRulesRequest {
  account_id: string;
  folder_id?: string | null;
  rule_id?: string | null;
}

export interface RetroactiveRunReport {
  scanned_messages: number;
  matched_messages: number;
  actions_applied: number;
}

export interface Tag {
  id: string;
  name: string;
  color: string;
}

export interface TagSummary extends Tag {
  message_count: number;
}

export interface SavedSearch {
  id: string;
  name: string;
  account_id: string | null;
  query: string;
  created_at: number;
}

export interface NewSavedSearch {
  name: string;
  account_id?: string | null;
  query: string;
}

export type BulkActionKind =
  | { type: "mark_read" }
  | { type: "mark_unread" }
  | { type: "set_flagged"; is_flagged: boolean }
  | { type: "move_to_folder"; target_folder_id: string }
  | { type: "delete"; permanent?: boolean }
  | { type: "add_tag"; tag_name: string; color?: string | null }
  | { type: "remove_tag"; tag_id: string };

export interface BulkActionRequest {
  message_ids: string[];
  action: BulkActionKind;
}

export interface BulkActionReport {
  processed: number;
  failed: number;
}

export interface CancelSendResult {
  queue_item_id: string;
  cancelled: boolean;
}

export interface ReplyTemplate {
  id: string;
  name: string;
  account_id: string | null;
  subject_prefix: string | null;
  to_recipients: string;
  cc_recipients: string;
  body_html: string;
  body_plain: string;
  created_at: number;
  updated_at: number;
}

export interface SaveReplyTemplate {
  id?: string | null;
  name: string;
  account_id?: string | null;
  subject_prefix?: string | null;
  to_recipients: string;
  cc_recipients: string;
  body_html: string;
  body_plain: string;
}

export interface Signature {
  id: string;
  account_id: string;
  name: string;
  body_html: string;
  body_plain: string;
  is_default_new: boolean;
  is_default_reply: boolean;
  created_at: number;
  updated_at: number;
}

export interface SaveSignature {
  id?: string | null;
  account_id: string;
  name: string;
  body_html: string;
  body_plain: string;
  is_default_new: boolean;
  is_default_reply: boolean;
}

export interface ExportedEml {
  filename: string;
  content_type: string;
  data: number[];
  size_bytes: number;
}

export interface BackupReport {
  path: string;
  size_bytes: number;
  created_at: number;
}

export interface AllAttachmentItem {
  id: string;
  message_id: string;
  account_id: string;
  folder_id: string;
  folder_name: string;
  filename: string;
  content_type: string;
  size_bytes: number;
  is_downloaded: boolean;
  message_subject: string;
  from_addr: string;
  date_ts: number;
}

export interface AllAttachmentsFilter {
  account_id?: string | null;
  extension?: string | null;
  query?: string | null;
  min_size_bytes?: number | null;
  limit?: number;
  offset?: number;
}

export interface SenderHistoryReport {
  sender_email: string;
  total_messages: number;
  messages: MessageHeader[];
  attachments: AllAttachmentItem[];
}

export interface Contact {
  id: string;
  email: string;
  display_name: string;
  company: string;
  phone: string;
  notes: string;
  is_vip: boolean;
  created_at: number;
  updated_at: number;
}

export interface SaveContact {
  id?: string | null;
  email: string;
  display_name: string;
  company: string;
  phone: string;
  notes: string;
  is_vip: boolean;
}

export type ContactSuggestionSource = "address_book" | "history";

export interface ContactSuggestion {
  email: string;
  display_name: string;
  source: ContactSuggestionSource;
  message_count: number;
  last_seen_ts: number;
  is_vip: boolean;
}

export interface ImportContactsReport {
  imported: number;
  skipped_existing: number;
}

export type CalendarEventStatus = "confirmed" | "tentative" | "cancelled";
export type RsvpStatus = "needs_action" | "accepted" | "tentative" | "declined";

export interface CalendarEvent {
  id: string;
  account_id: string | null;
  uid: string;
  summary: string;
  description: string;
  location: string;
  organizer: string;
  attendees: string[];
  start_ts: number;
  end_ts: number;
  all_day: boolean;
  status: CalendarEventStatus;
  rsvp_status: RsvpStatus;
  source_message_id: string | null;
  created_at: number;
  updated_at: number;
}

export interface SaveCalendarEvent {
  id?: string | null;
  account_id?: string | null;
  uid?: string | null;
  summary: string;
  description: string;
  location: string;
  organizer: string;
  attendees: string[];
  start_ts: number;
  end_ts: number;
  all_day: boolean;
  status?: CalendarEventStatus;
  rsvp_status?: RsvpStatus;
  source_message_id?: string | null;
}

export interface ParsedIcsEvent {
  uid: string;
  summary: string;
  description: string;
  location: string;
  organizer: string;
  attendees: string[];
  start_ts: number;
  end_ts: number;
  all_day: boolean;
  status: CalendarEventStatus;
  method: string | null;
}

export interface ImportIcsRequest {
  account_id?: string | null;
  source_message_id?: string | null;
  ics_text?: string | null;
  rsvp_status?: RsvpStatus;
}

export type TaskStatus = "todo" | "in_progress" | "done";
export type TaskPriority = "low" | "normal" | "high";

export interface TaskItem {
  id: string;
  account_id: string | null;
  title: string;
  description: string;
  status: TaskStatus;
  priority: TaskPriority;
  due_ts: number | null;
  source_message_id: string | null;
  created_at: number;
  updated_at: number;
}

export interface SaveTaskRequest {
  id?: string | null;
  account_id?: string | null;
  title: string;
  description: string;
  status?: TaskStatus;
  priority?: TaskPriority;
  due_ts?: number | null;
  source_message_id?: string | null;
}

export interface NoteItem {
  id: string;
  account_id: string | null;
  title: string;
  content: string;
  color: string;
  is_pinned: boolean;
  created_at: number;
  updated_at: number;
}

export interface SaveNoteRequest {
  id?: string | null;
  account_id?: string | null;
  title: string;
  content: string;
  color?: string | null;
  is_pinned: boolean;
}

export interface QuickAction {
  id: string;
  account_id: string | null;
  name: string;
  shortcut_slot: number | null;
  mark_read: boolean | null;
  set_flagged: boolean | null;
  move_to_folder_id: string | null;
  add_tag_name: string | null;
  delete_message: boolean;
  created_at: number;
}

export interface SaveQuickAction {
  id?: string | null;
  account_id?: string | null;
  name: string;
  shortcut_slot?: number | null;
  mark_read?: boolean | null;
  set_flagged?: boolean | null;
  move_to_folder_id?: string | null;
  add_tag_name?: string | null;
  delete_message?: boolean;
}

export interface WatchedThread {
  thread_id: string;
  account_id: string;
  subject: string;
  created_at: number;
}

export interface AttachmentIndexReport {
  scanned: number;
  indexed: number;
  skipped: number;
}

export interface AttachmentSearchHit {
  item: AllAttachmentItem;
  match_snippet: string | null;
}

export type SignatureState = "not_signed" | "unverified" | "valid" | "invalid";

export interface MessageCryptoStatus {
  scheme: CryptoScheme;
  is_signed: boolean;
  is_encrypted: boolean;
  signature_state: SignatureState;
  summary: string;
}

export type NotificationScopeFilter =
  | "inbox_only"
  | "all_folders"
  | "important_only";

export interface NotificationSettings {
  download_all?: boolean;
  undo_send_seconds?: number;
  paste_plain_text?: boolean;
  sync_interval_minutes: number;
  messages_per_folder: number;
  scope_id: string;
  enabled: boolean;
  sound_enabled: boolean;
  sound_file?: string | null;
  quiet_hours_enabled: boolean;
  quiet_start_minute: number;
  quiet_end_minute: number;
  scope_filter: NotificationScopeFilter;
  storm_threshold: number;
}

export type QuickFilter = "all" | "unread" | "flagged" | "attachments" | "pinned";

export type ComposerMode = "new" | "reply" | "forward";

export interface ComposerDraft {
  attachments?: OutgoingAttachment[];
  requestReadReceipt?: boolean;
  attachedMessage?: { id: string; subject: string };
  mode: ComposerMode;
  accountId: string;
  draftId: string | null;
  to: string;
  cc: string;
  bcc: string;
  subject: string;
  html: string;
  inReplyTo: string | null;
  references: string | null;
  protection?: ProtectionOptions;
}
