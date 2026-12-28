import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

import type {
  Account,
  AllAttachmentItem,
  AllAttachmentsFilter,
  AttachmentIndexReport,
  AttachmentPayload,
  AttachmentSearchHit,
  BackupReport,
  BulkActionReport,
  BulkActionRequest,
  CalendarEvent,
  CancelSendResult,
  CommandError,
  Contact,
  ContactSuggestion,
  CreateAccountRequest,
  DeleteMessageResult,
  DesktopNotificationEvent,
  ExportedEml,
  Folder,
  ImportContactsReport,
  ImportIcsRequest,
  ListMessagesRequest,
  MailRule,
  ManualSyncResult,
  MessageCryptoStatus,
  OpenedMessage,
  MessageDetail,
  MessageHeader,
  MessageIndexEntry,
  MessagePreview,
  MessagePage,
  NewMessagesEvent,
  NewSavedSearch,
  NoteItem,
  NotificationSettings,
  OAuthLoginResult,
  OAuthLoginStartResponse,
  ParsedIcsEvent,
  ProviderId,
  ProviderProfile,
  QueueRunReport,
  QueueUpdatedEvent,
  QuickAction,
  ReplyTemplate,
  RetroactiveRunReport,
  RsvpStatus,
  RunRulesRequest,
  SaveCalendarEvent,
  SaveContact,
  SaveDraftRequest,
  SaveNoteRequest,
  SaveOAuthProviderAppRequest,
  SaveQuickAction,
  SaveReplyTemplate,
  SaveSignature,
  SaveTaskRequest,
  SavedSearch,
  SearchHit,
  SearchMessagesRequest,
  SendEmailRequest,
  AttachedEmail,
  SenderHistoryReport,
  Signature,
  StartOAuthLoginRequest,
  SyncErrorEvent,
  SyncProgressEvent,
  SyncQueueItem,
  SyncStatusSummary,
  Tag,
  TagSummary,
  TaskItem,
  TaskStatus,
  UpdateAccountRequest,
  UpsertMailRuleRequest,
  WatchedThread,
} from "../types/mail";

export const TAURI_EVENTS = {
  SYNC_PROGRESS: "mail:sync-progress",
  NEW_MESSAGES: "mail:new-messages",
  QUEUE_UPDATED: "mail:queue-updated",
  SYNC_ERROR: "mail:sync-error",
  DESKTOP_NOTIFICATION: "mail:desktop-notification",
  UNREAD_COUNT_UPDATED: "mail:unread-count-updated",
} as const;

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export function formatCommandError(err: unknown): string {
  if (typeof err === "string") return err;
  if (err && typeof err === "object") {
    const maybe = err as Partial<CommandError> & { message?: unknown };
    if (typeof maybe.message === "string" && maybe.message.trim().length > 0) {
      return maybe.message;
    }
  }
  return "Неизвестная ошибка операции";
}

export const mailApi = {
  appUpdate: (install: string | null = null) => invoke<string | null>("app_update", { install }),
  healthCheck: () => invoke<string>("health_check"),

  // Accounts & Providers / OAuth2
  listAccounts: () => invoke<Account[]>("list_accounts"),
  createAccount: (request: CreateAccountRequest) =>
    invoke<Account>("create_account", { request }),
  updateAccount: (request: UpdateAccountRequest) =>
    invoke<Account>("update_account", { request }),
  deleteAccount: (accountId: string) =>
    invoke<void>("delete_account", { accountId }),
  listMailProviders: () => invoke<ProviderProfile[]>("list_mail_providers"),
  detectMailProvider: (email: string) =>
    invoke<ProviderProfile | null>("detect_mail_provider", { email }),
  saveOAuthProviderApp: (request: SaveOAuthProviderAppRequest) =>
    invoke<ProviderProfile>("save_oauth_provider_app", { request }),
  clearOAuthProviderApp: (providerId: ProviderId) =>
    invoke<void>("clear_oauth_provider_app", { providerId }),
  startOAuthLogin: (request: StartOAuthLoginRequest) =>
    invoke<OAuthLoginStartResponse>("start_oauth_login", { request }),
  completeOAuthLogin: (sessionId: string, timeoutSecs?: number | null) =>
    invoke<OAuthLoginResult>("complete_oauth_login", {
      sessionId,
      timeoutSecs: timeoutSecs ?? null,
    }),
  cancelOAuthLogin: (sessionId: string) =>
    invoke<void>("cancel_oauth_login", { sessionId }),
  openExternalUrl: (url: string) => invoke<void>("open_external_url", { url }),

  // S/MIME Certificates & Keys
  importSmimeCertificate: (data: Uint8Array, password: string) =>
    invoke<void>("import_smime_certificate", { data: Array.from(data), password }),
  listSmimeCertificates: () =>
    invoke<Array<{
      thumbprint: string;
      email: string;
      display_name: string;
      expiry: string;
      has_private_key: boolean;
    }>>("list_smime_certificates"),

  // PGP Keys
  importPgpKey: (data: Uint8Array) =>
    invoke<void>("import_pgp_key", { data: Array.from(data) }),
  listPgpKeys: () =>
    invoke<Array<{
      fingerprint: string;
      email: string;
      display_name: string;
      expiry: string;
      can_sign: boolean;
      can_encrypt: boolean;
      has_secret_key: boolean;
    }>>("list_pgp_keys"),
  exportPgpKey: (fingerprint: string) =>
    invoke<string>("export_pgp_key", { fingerprint }),

  // Folders & Messages
  listFolders: (accountId: string) =>
    invoke<Folder[]>("list_folders", { accountId }),
  listMessages: (request: ListMessagesRequest) =>
    invoke<MessagePage>("list_messages", { request }),
  searchMessages: (request: SearchMessagesRequest) =>
    invoke<SearchHit[]>("search_messages", { request }),
  messageIndex: (request: SearchMessagesRequest, folders: string[]) =>
    invoke<MessageIndexEntry[]>("message_index", { request, folders }),
  messagePreviews: (ids: string[], query: string) =>
    invoke<MessagePreview[]>("message_previews", { ids, query }),
  getMessageDetail: (messageId: string) =>
    invoke<MessageDetail>("get_message_detail", { messageId }),
  redecodeMessage: (messageId: string, charset: string) =>
    invoke<MessageDetail>("redecode_message", { messageId, charset }),
  openMessageWindow: (messageId: string) =>
    invoke<void>("open_message_window", { messageId }),
  listThreadMessages: (accountId: string, threadId: string) =>
    invoke<MessageHeader[]>("list_thread_messages", { accountId, threadId }),
  discardDraft: (accountId: string, draftId: string) =>
    invoke<void>("discard_draft", { accountId, draftId }),
  saveDraft: (request: SaveDraftRequest) =>
    invoke<MessageDetail>("save_draft", { request }),
  getAttachment: (attachmentId: string) =>
    invoke<AttachmentPayload>("get_attachment", { attachmentId }),
  openAttachment: (attachmentId: string, nestedIndex?: number) =>
    invoke<void>("open_attachment", { attachmentId, nestedIndex }),
  copyAttachment: (attachmentId: string, nestedIndex?: number) =>
    invoke<void>("open_attachment", { attachmentId, nestedIndex, copy: true }),
  attachmentBytes: (attachmentId: string, nestedIndex?: number) =>
    invoke<ArrayBuffer>("attachment_bytes", { attachmentId, nestedIndex }),
  previewAttachedEmail: (attachmentId: string) =>
    invoke<AttachedEmail>("preview_attached_email", { attachmentId }),
  decryptMessage: (messageId: string, verify = true) =>
    invoke<OpenedMessage>("decrypt_message", { messageId, verify }),

  // Optimistic actions & outgoing send
  sendEmail: (request: SendEmailRequest) =>
    invoke<SyncQueueItem>("send_email", { request }),
  setMessageRead: (messageId: string, isRead: boolean) =>
    invoke<MessageHeader>("set_message_read", {
      request: { message_id: messageId, is_read: isRead },
    }),
  setMessageFlagged: (messageId: string, isFlagged: boolean) =>
    invoke<MessageHeader>("set_message_flagged", {
      request: { message_id: messageId, is_flagged: isFlagged },
    }),
  setMessagePinned: (messageId: string, isPinned: boolean) =>
    invoke<MessageHeader>("set_message_pinned", {
      request: { message_id: messageId, is_pinned: isPinned },
    }),
  setMessageSnoozed: (messageId: string, snoozedUntilTs: number | null) =>
    invoke<MessageHeader>("set_message_snoozed", {
      request: { message_id: messageId, snoozed_until_ts: snoozedUntilTs },
    }),
  moveMessage: (messageId: string, targetFolderId: string) =>
    invoke<MessageHeader>("move_message", {
      request: { message_id: messageId, target_folder_id: targetFolderId },
    }),
  deleteMessage: (messageId: string, permanent = false) =>
    invoke<DeleteMessageResult>("delete_message", {
      request: { message_id: messageId, permanent },
    }),

  // Sync & Queue
  syncAccountNow: (accountId: string, maxMessagesPerFolder?: number) =>
    invoke<ManualSyncResult>("sync_account_now", {
      request: {
        account_id: accountId,
        max_messages_per_folder: maxMessagesPerFolder ?? null,
      },
    }),
  processQueueNow: (accountId: string) =>
    invoke<QueueRunReport>("process_queue_now", {
      request: { account_id: accountId },
    }),
  getSyncStatus: (accountId: string) =>
    invoke<SyncStatusSummary>("get_sync_status", { accountId }),

  // Rules & Tags
  listMailRules: (accountId?: string | null) =>
    invoke<MailRule[]>("list_mail_rules", { accountId: accountId ?? null }),
  createMailRule: (request: UpsertMailRuleRequest) =>
    invoke<MailRule>("create_mail_rule", { request }),
  updateMailRule: (ruleId: string, request: UpsertMailRuleRequest) =>
    invoke<MailRule>("update_mail_rule", { ruleId, request }),
  deleteMailRule: (ruleId: string) =>
    invoke<void>("delete_mail_rule", { ruleId }),
  runMailRules: (request: RunRulesRequest) =>
    invoke<RetroactiveRunReport>("run_mail_rules", { request }),
  listMessageTags: (messageId: string) =>
    invoke<Tag[]>("list_message_tags", { messageId }),

  // Notifications & Window Focus
  windowsStartup: (enabled?: boolean) => invoke<boolean>("windows_startup", { enabled }),
  exportSettings: () => invoke<import("./settingsFile").SettingsFile>("export_settings"),
  exportBackup: (password: string, includeOauth: boolean) =>
    invoke<{ archive: string; requires_login: string[] }>("export_backup", { password, includeOauth }),
  importBackup: (password: string, archive: string) =>
    invoke<{ added: number; existing: number; requires_login: string[] }>("import_backup", { password, archive }),
  importSettings: (file: import("./settingsFile").SettingsFile) => invoke<void>("import_settings", { file }),
  getNotificationSettings: (scopeId?: string | null) =>
    invoke<NotificationSettings>("get_notification_settings", {
      scopeId: scopeId ?? null,
    }),
  saveNotificationSettings: (settings: NotificationSettings) =>
    invoke<NotificationSettings>("save_notification_settings", { settings }),
  importSound: (name: string, pcm: string) => invoke<string>("import_sound", { name, pcm }),
  testNotification: (file: string | null, sound: boolean, banner: boolean) =>
    invoke<void>("test_notification", { file, sound, banner }),
  getTotalUnreadCount: () => invoke<number>("get_total_unread_count"),
  focusMainWindow: () => invoke<void>("focus_main_window"),

  // Tags, Saved Searches, Bulk Actions & Undo Send (SPEC.md §§9, 11)
  listTags: (accountId?: string | null) =>
    invoke<TagSummary[]>("list_tags", { accountId: accountId ?? null }),
  createTag: (name: string, color?: string | null) =>
    invoke<TagSummary>("create_tag", {
      request: { name, color: color ?? null },
    }),
  deleteTag: (tagId: string) => invoke<void>("delete_tag", { tagId }),
  addMessageTag: (messageId: string, tagName: string, color?: string | null) =>
    invoke<Tag>("add_message_tag", {
      request: {
        message_id: messageId,
        tag_name: tagName,
        color: color ?? null,
      },
    }),
  removeMessageTag: (messageId: string, tagId: string) =>
    invoke<void>("remove_message_tag", {
      request: { message_id: messageId, tag_id: tagId },
    }),

  listSavedSearches: (accountId?: string | null) =>
    invoke<SavedSearch[]>("list_saved_searches", {
      accountId: accountId ?? null,
    }),
  createSavedSearch: (request: NewSavedSearch) =>
    invoke<SavedSearch>("create_saved_search", { request }),
  deleteSavedSearch: (id: string) => invoke<void>("delete_saved_search", { id }),

  bulkMessageAction: (request: BulkActionRequest) =>
    invoke<BulkActionReport>("bulk_message_action", { request }),

  cancelPendingSend: (queueItemId: string) =>
    invoke<CancelSendResult>("cancel_pending_send", { queueItemId }),

  listReplyTemplates: (accountId?: string | null) =>
    invoke<ReplyTemplate[]>("list_reply_templates", {
      accountId: accountId ?? null,
    }),
  saveReplyTemplate: (request: SaveReplyTemplate) =>
    invoke<ReplyTemplate>("save_reply_template", { request }),
  deleteReplyTemplate: (id: string) =>
    invoke<void>("delete_reply_template", { id }),

  listSignatures: (accountId?: string | null) =>
    invoke<Signature[]>("list_signatures", {
      accountId: accountId ?? null,
    }),
  saveSignature: (request: SaveSignature) =>
    invoke<Signature>("save_signature", { request }),
  deleteSignature: (id: string) => invoke<void>("delete_signature", { id }),

  exportMessageEml: (messageId: string) =>
    invoke<ExportedEml>("export_message_eml", { messageId }),
  backupDatabase: (destinationPath?: string | null) =>
    invoke<BackupReport>("backup_database", {
      destinationPath: destinationPath ?? null,
    }),

  listAllAttachments: (filter: AllAttachmentsFilter) =>
    invoke<AllAttachmentItem[]>("list_all_attachments", { filter }),
  getSenderHistory: (
    senderEmail: string,
    accountId?: string | null,
    limit?: number,
  ) =>
    invoke<SenderHistoryReport>("get_sender_history", {
      accountId: accountId ?? null,
      senderEmail,
      limit: limit ?? 50,
    }),

  listContacts: (query?: string | null) =>
    invoke<Contact[]>("list_contacts", { query: query ?? null }),
  saveContact: (request: SaveContact) =>
    invoke<Contact>("save_contact", { request }),
  deleteContact: (id: string) => invoke<void>("delete_contact", { id }),
  suggestContacts: (
    query?: string | null,
    accountId?: string | null,
    limit?: number,
  ) =>
    invoke<ContactSuggestion[]>("suggest_contacts", {
      accountId: accountId ?? null,
      query: query ?? null,
      limit: limit ?? 15,
    }),
  importContactsFromHistory: (accountId?: string | null) =>
    invoke<ImportContactsReport>("import_contacts_from_history", {
      accountId: accountId ?? null,
    }),

  listCalendarEvents: (
    accountId?: string | null,
    fromTs?: number | null,
    toTs?: number | null,
  ) =>
    invoke<CalendarEvent[]>("list_calendar_events", {
      accountId: accountId ?? null,
      fromTs: fromTs ?? null,
      toTs: toTs ?? null,
    }),
  saveCalendarEvent: (request: SaveCalendarEvent) =>
    invoke<CalendarEvent>("save_calendar_event", { request }),
  setEventRsvp: (id: string, rsvpStatus: RsvpStatus) =>
    invoke<CalendarEvent>("set_event_rsvp", { id, rsvpStatus }),
  deleteCalendarEvent: (id: string) =>
    invoke<void>("delete_calendar_event", { id }),
  parseMessageIcs: (messageId: string) =>
    invoke<ParsedIcsEvent[]>("parse_message_ics", { messageId }),
  importIcsEvents: (request: ImportIcsRequest) =>
    invoke<CalendarEvent[]>("import_ics_events", { request }),

  listTasks: (accountId?: string | null) =>
    invoke<TaskItem[]>("list_tasks", { accountId: accountId ?? null }),
  saveTask: (request: SaveTaskRequest) =>
    invoke<TaskItem>("save_task", { request }),
  setTaskStatus: (id: string, status: TaskStatus) =>
    invoke<TaskItem>("set_task_status", { id, status }),
  deleteTask: (id: string) => invoke<void>("delete_task", { id }),

  listNotes: (accountId?: string | null, query?: string | null) =>
    invoke<NoteItem[]>("list_notes", {
      accountId: accountId ?? null,
      query: query ?? null,
    }),
  saveNote: (request: SaveNoteRequest) =>
    invoke<NoteItem>("save_note", { request }),
  deleteNote: (id: string) => invoke<void>("delete_note", { id }),

  setFolderFavorite: (folderId: string, isFavorite: boolean) =>
    invoke<Folder>("set_folder_favorite", { folderId, isFavorite }),
  reorderFolders: (accountId: string, orderedFolderIds: string[]) =>
    invoke<Folder[]>("reorder_folders", { accountId, orderedFolderIds }),

  listQuickActions: (accountId?: string | null) =>
    invoke<QuickAction[]>("list_quick_actions", {
      accountId: accountId ?? null,
    }),
  saveQuickAction: (request: SaveQuickAction) =>
    invoke<QuickAction>("save_quick_action", { request }),
  deleteQuickAction: (id: string) =>
    invoke<void>("delete_quick_action", { id }),
  runQuickAction: (actionId: string, messageIds: string[]) =>
    invoke<BulkActionReport>("run_quick_action", { actionId, messageIds }),

  setThreadWatched: (
    accountId: string,
    threadId: string,
    subject: string,
    watched: boolean,
  ) =>
    invoke<boolean>("set_thread_watched", {
      accountId,
      threadId,
      subject,
      watched,
    }),
  listWatchedThreads: (accountId?: string | null) =>
    invoke<WatchedThread[]>("list_watched_threads", {
      accountId: accountId ?? null,
    }),

  indexDownloadedAttachments: (
    accountId?: string | null,
    limit?: number,
  ) =>
    invoke<AttachmentIndexReport>("index_downloaded_attachments", {
      accountId: accountId ?? null,
      limit: limit ?? 200,
    }),
  searchAttachmentsText: (
    query: string,
    accountId?: string | null,
    limit?: number,
  ) =>
    invoke<AttachmentSearchHit[]>("search_attachments_text", {
      accountId: accountId ?? null,
      query,
      limit: limit ?? 100,
    }),
  inspectMessageCrypto: (messageId: string) =>
    invoke<MessageCryptoStatus>("inspect_message_crypto", { messageId }),

  importEmlIntoFolder: (
    accountId: string,
    folderId: string,
    rawBytes: number[],
  ) =>
    invoke<MessageDetail>("import_eml_into_folder", {
      accountId,
      folderId,
      rawBytes,
    }),
  importVcards: (rawVcf: string) =>
    invoke<ImportContactsReport>("import_vcards", { rawVcf }),
  exportVcards: () => invoke<string>("export_vcards"),
  exportCalendarIcs: (accountId?: string | null) =>
    invoke<string>("export_calendar_ics", { accountId: accountId ?? null }),
};

export interface MailEventHandlers {
  onSyncProgress?: (event: SyncProgressEvent) => void;
  onNewMessages?: (event: NewMessagesEvent) => void;
  onQueueUpdated?: (event: QueueUpdatedEvent) => void;
  onSyncError?: (event: SyncErrorEvent) => void;
  onDesktopNotification?: (event: DesktopNotificationEvent) => void;
  onNotificationClick?: (event: DesktopNotificationEvent) => void;
  onUnreadCountUpdated?: (totalUnread: number) => void;
}

export async function subscribeToMailEvents(
  handlers: MailEventHandlers,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    return () => {};
  }

  const unlisteners: UnlistenFn[] = [];

  if (handlers.onSyncProgress) {
    const cb = handlers.onSyncProgress;
    unlisteners.push(
      await listen<SyncProgressEvent>(TAURI_EVENTS.SYNC_PROGRESS, (ev) =>
        cb(ev.payload),
      ),
    );
  }
  if (handlers.onNewMessages) {
    const cb = handlers.onNewMessages;
    unlisteners.push(
      await listen<NewMessagesEvent>(TAURI_EVENTS.NEW_MESSAGES, (ev) =>
        cb(ev.payload),
      ),
    );
  }
  if (handlers.onQueueUpdated) {
    const cb = handlers.onQueueUpdated;
    unlisteners.push(
      await listen<QueueUpdatedEvent>(TAURI_EVENTS.QUEUE_UPDATED, (ev) =>
        cb(ev.payload),
      ),
    );
  }
  if (handlers.onSyncError) {
    const cb = handlers.onSyncError;
    unlisteners.push(
      await listen<SyncErrorEvent>(TAURI_EVENTS.SYNC_ERROR, (ev) =>
        cb(ev.payload),
      ),
    );
  }
  if (handlers.onDesktopNotification) {
    const cb = handlers.onDesktopNotification;
    unlisteners.push(
      await listen<DesktopNotificationEvent>(
        TAURI_EVENTS.DESKTOP_NOTIFICATION,
        (ev) => cb(ev.payload),
      ),
    );
  }
  if (handlers.onNotificationClick) {
    const cb = handlers.onNotificationClick;
    unlisteners.push(await listen<DesktopNotificationEvent>("mail:notification-click", (ev) => cb(ev.payload)));
  }
  if (handlers.onUnreadCountUpdated) {
    const cb = handlers.onUnreadCountUpdated;
    unlisteners.push(
      await listen<number>(TAURI_EVENTS.UNREAD_COUNT_UPDATED, (ev) =>
        cb(ev.payload),
      ),
    );
  }

  return () => {
    for (const unlisten of unlisteners) {
      unlisten();
    }
  };
}
