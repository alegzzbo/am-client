import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { keepPreviousData, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { X } from "lucide-react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { buildReplyRecipients, hasCalendarData, readDelay, resolveAutoMarkRead, resolveEscapeAction, undoDraft, type ReplyScope } from "./lib/reader";
import { mailboxViews, senderAddress } from "./lib/mailboxView";
import { mailApi } from "./lib/tauriApi";

import type { ExecutablePaletteItem } from "./components/CommandPaletteModal";
import { MessageListPane } from "./components/MessageListPane";
import { ReadingPane } from "./components/ReadingPane";
import { AttachmentPreview } from "./components/AttachmentPreview";
import { mailtoDraft } from "./lib/mailto";
import { opensInWindows } from "./lib/attachmentUtils";
import { droppedIds } from "./lib/messageDrag";
import { SearchToolbar } from "./components/SearchToolbar";
import { SidebarPane } from "./components/SidebarPane";
import { usePaneLayout } from "./components/usePaneLayout";

const AccountModal = lazy(() =>
  import("./components/AccountModal").then((m) => ({ default: m.AccountModal })),
);
const AllAttachmentsModal = lazy(() =>
  import("./components/AllAttachmentsModal").then((m) => ({
    default: m.AllAttachmentsModal,
  })),
);
const CalendarModal = lazy(() =>
  import("./components/CalendarModal").then((m) => ({ default: m.CalendarModal })),
);
const CommandPaletteModal = lazy(() =>
  import("./components/CommandPaletteModal").then((m) => ({
    default: m.CommandPaletteModal,
  })),
);
const ComposerPane = lazy(() =>
  import("./components/ComposerPane").then((m) => ({ default: m.ComposerPane })),
);
const ContactsModal = lazy(() =>
  import("./components/ContactsModal").then((m) => ({ default: m.ContactsModal })),
);
const NotificationSettingsModal = lazy(() =>
  import("./components/NotificationSettingsModal").then((m) => ({
    default: m.NotificationSettingsModal,
  })),
);
const QuickActionsModal = lazy(() =>
  import("./components/QuickActionsModal").then((m) => ({
    default: m.QuickActionsModal,
  })),
);
const RulesModal = lazy(() =>
  import("./components/RulesModal").then((m) => ({ default: m.RulesModal })),
);
const TasksNotesModal = lazy(() =>
  import("./components/TasksNotesModal").then((m) => ({
    default: m.TasksNotesModal,
  })),
);
const TemplatesSignaturesModal = lazy(() =>
  import("./components/TemplatesSignaturesModal").then((m) => ({
    default: m.TemplatesSignaturesModal,
  })),
);
import {
  buildThreadList,
  extractEmailAddress,
  extractSearchHighlightTerms,
  formatTagSearchToken,
  parseAddressJson,
  pushRecentSearch,
  quickFilterToFlags,
} from "./lib/searchUtils";
import {
  applySignatureToDraftHtml,
  resolveDefaultSignature,
} from "./lib/templateUtils";
import {
  formatCommandError,
  isTauriRuntime,
  subscribeToMailEvents,
} from "./lib/tauriApi";
import {
  THREAD_EXPANDED_STORAGE_KEY,
  THREAD_MODE_STORAGE_KEY,
  useMailStore,
  type PendingUndoSend,
} from "./store/useMailStore";
import type {
  AllAttachmentItem,
  Attachment,
  BulkActionKind,
  CreateAccountRequest,
  DesktopNotificationEvent,
  MessageDetail,
  NotificationSettings,
  RsvpStatus,
  RunRulesRequest,
  SaveCalendarEvent,
  SaveContact,
  SaveDraftRequest,
  SaveNoteRequest,
  SaveQuickAction,
  SaveReplyTemplate,
  SaveSignature,
  Signature,
  SaveTaskRequest,
  SendEmailRequest,
  TaskStatus,
  UpdateAccountRequest,
  UpsertMailRuleRequest,
} from "./types/mail";

export function App({ readerId = null }: { readerId?: string | null }) {
  const queryClient = useQueryClient();
  const searchInputRef = useRef<HTMLInputElement | null>(null);
  const messageListRef = useRef<HTMLDivElement | null>(null);
  const [debouncedQuery, setDebouncedQuery] = useState("");
  const [undoSecondsLeft, setUndoSecondsLeft] = useState(0);
  const [showSenderHistory, setShowSenderHistory] = useState(false);
  const [ruleSeed, setRuleSeed] = useState<{ sender: string; subject: string; spam: boolean } | null>(null);
  const [restoreFile, setRestoreFile] = useState<File | null>(null);
  const [previewFile, setPreviewFile] = useState<Attachment | AllAttachmentItem | null>(null);
  const [previewError, setPreviewError] = useState("");
  const openingFiles = useRef(new Set<string>());
  const [recentSearches, setRecentSearches] = useState<string[]>(() => {
    try {
      const raw = localStorage.getItem("am-client:recent-searches");
      const parsed = raw ? (JSON.parse(raw) as unknown) : [];
      return Array.isArray(parsed)
        ? parsed.filter((x): x is string => typeof x === "string")
        : [];
    } catch {
      return [];
    }
  });
  const tauriReady = isTauriRuntime();

  const {
    activeAccountId: mailboxAccountId,
    activeFolderId: mailboxFolderId,
    selectedMessageId: mailboxMessageId,
    selectedMessageIds,
    selectionAnchorId,
    searchQuery,
    quickFilter,
    threadMode,
    threadExpanded,
    composer,
    composerSession,
    readAfterSave,
    openForReading: handleSelectMessage,
    cancelReadAfterSave,
    accountModalOpen,
    editingAccount,
    rulesModalOpen,
    notificationsModalOpen,
    templatesModalOpen,
    commandPaletteOpen,
    attachmentsModalOpen,
    contactsModalOpen,
    calendarModalOpen,
    tasksNotesModalOpen,
    quickActionsModalOpen,
    allowedImageMessageIds,
    allowedImageSenders,
    syncProgressByAccount,
    toast,
    pendingUndoSend,
    setActiveAccount,
    setActiveFolder,
    setSelectedMessage,
    setSelectedMessageIds,
    clearSelectedMessages,
    setSearchQuery,
    setQuickFilter,
    setThreadMode,
    toggleThreadMode,
    setThreadExpanded,
    toggleThreadExpanded,
    openComposer,
    updateComposer,
    closeComposer,
    openAccountModal,
    closeAccountModal,
    openRulesModal,
    closeRulesModal,
    openNotificationsModal,
    closeNotificationsModal,
    openTemplatesModal,
    closeTemplatesModal,
    openCommandPalette,
    closeCommandPalette,
    openAttachmentsModal,
    closeAttachmentsModal,
    openContactsModal,
    closeContactsModal,
    openCalendarModal,
    closeCalendarModal,
    openTasksNotesModal,
    closeTasksNotesModal,
    openQuickActionsModal,
    closeQuickActionsModal,
    allowImagesForMessage,
    allowImagesForSender,
    setSyncProgress,
    showToast,
    clearToast,
    setPendingUndoSend,
  } = useMailStore();

  const selectedMessageId = readerId ?? mailboxMessageId;
  const detailQuery = useQuery({
    queryKey: ["messageDetail", selectedMessageId],
    queryFn: () => mailApi.getMessageDetail(selectedMessageId!),
    placeholderData: keepPreviousData,
    retry: false,
    enabled: tauriReady && Boolean(selectedMessageId),
  });
  const removed = (detailQuery.error as { code?: string } | null)?.code === "not_found";
  const selectedDetail = !selectedMessageId || removed ? null : detailQuery.data ?? null;
  const isCurrentDetail = Boolean(selectedMessageId) && selectedDetail?.header.id === selectedMessageId;
  const activeAccountId = readerId ? selectedDetail?.header.account_id ?? composer?.accountId ?? null : mailboxAccountId;
  const activeFolderId = readerId ? selectedDetail?.header.folder_id ?? null : mailboxFolderId;
  const openingWindows = useRef(new Set<string>());
  const popOut = useCallback(async (id: string) => {
    if (openingWindows.current.has(id)) return;
    openingWindows.current.add(id);
    try { await mailApi.openMessageWindow(id); }
    catch (err) { showToast("error", formatCommandError(err)); }
    finally { openingWindows.current.delete(id); }
  }, [showToast]);
  useEffect(() => {
    if (!readerId && removed) setSelectedMessage(null);
  }, [readerId, removed, setSelectedMessage]);

  useEffect(() => {
    if (!readerId) return;
    const listener = getCurrentWindow().onCloseRequested((event) => {
      const state = useMailStore.getState();
      if (state.composer && !window.confirm("Закрыть окно с незавершённым письмом? Несохранённые изменения могут быть потеряны.")) {
        event.preventDefault();
      } else if (state.pendingUndoSend && !window.confirm("Письмо в очереди. Закрыть окно и продолжить отправку?")) {
        event.preventDefault();
      }
    });
    return () => { void listener.then(stop => stop()); };
  }, [readerId]);

  // Debounce search query to avoid hammering SQLite FTS5 on every keystroke.
  useEffect(() => {
    const timer = setTimeout(() => setDebouncedQuery(searchQuery.trim()), 180);
    return () => clearTimeout(timer);
  }, [searchQuery]);

  // Auto-dismiss transient toast notifications.
  useEffect(() => {
    if (!toast) return;
    const timer = setTimeout(() => clearToast(), 4500);
    return () => clearTimeout(timer);
  }, [toast, clearToast]);

  // Keep thread grouping and expanded state synchronized across windows.
  useEffect(() => {
    const onStorage = (event: StorageEvent) => {
      if (
        event.key === THREAD_EXPANDED_STORAGE_KEY &&
        (event.newValue === "true" || event.newValue === "false")
      ) {
        setThreadExpanded(event.newValue === "true");
      } else if (
        event.key === THREAD_MODE_STORAGE_KEY &&
        (event.newValue === "true" || event.newValue === "false")
      ) {
        setThreadMode(event.newValue === "true");
      }
    };
    window.addEventListener("storage", onStorage);
    return () => window.removeEventListener("storage", onStorage);
  }, [setThreadExpanded, setThreadMode]);

  // Countdown timer for Undo Send banner (SPEC.md §11).
  useEffect(() => {
    if (!pendingUndoSend) {
      setUndoSecondsLeft(0);
      return;
    }
    const tick = () => {
      const remaining = Math.ceil((pendingUndoSend.expiresAtMs - Date.now()) / 1000);
      if (remaining <= 0) {
        setPendingUndoSend(null);
        setUndoSecondsLeft(0);
      } else {
        setUndoSecondsLeft(remaining);
      }
    };
    tick();
    const interval = setInterval(tick, 250);
    return () => clearInterval(interval);
  }, [pendingUndoSend, setPendingUndoSend]);

  const handleDesktopNotification = useCallback(
    (event: DesktopNotificationEvent, activated = false) => {
      const openTarget = () => {
        if (useMailStore.getState().composer && event.message_id) {
          void popOut(event.message_id);
          return;
        }
        if (tauriReady) {
          void mailApi.focusMainWindow();
        }
        setActiveAccount(event.account_id);
        setActiveFolder(event.folder_id);
        if (event.message_id) {
          setSelectedMessage(event.message_id);
        }
      };

      if (activated) {
        openTarget();
        return;
      }
      if (event.play_sound) {
        playNotificationChime();
      }
      if (event.sound_only) return;

      if (typeof Notification !== "undefined") {
        const showNative = () => {
          const n = new Notification(event.title, {
            silent: true,
            body: event.body,
            tag: event.message_id ?? `summary-${event.account_id}`,
          });
          n.onclick = () => {
            openTarget();
            n.close();
          };
        };

        if (Notification.permission === "granted") {
          showNative();
          return;
        }
        if (Notification.permission === "default") {
          void Notification.requestPermission().then((perm) => {
            if (perm === "granted") {
              showNative();
            } else {
              showToast("info", `${event.title}: ${event.body}`);
            }
          });
          return;
        }
      }

      showToast("info", `${event.title}: ${event.body}`);
    },
    [
      tauriReady,
      setActiveAccount,
      setActiveFolder,
      setSelectedMessage,
      popOut,
      showToast,
    ],
  );

  // Subscribe to Tauri backend push events (`tauri::Emitter`).
  useEffect(() => {
    let cleanup: (() => void) | undefined;
    let mounted = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const refresh = () => {
      timer = undefined;
      const keys = readerId
        ? ["folders", "messageDetail", "threadMessages"]
        : ["folders", "messages", "search", "messagePreviews", "messageDetail", "threadMessages", "syncStatus"];
      for (const key of keys) void queryClient.invalidateQueries({ queryKey: [key] });
    };
    const scheduleRefresh = (finished = false) => {
      if (!mounted) return;
      if (finished) clearTimeout(timer);
      if (finished || !timer) timer = setTimeout(refresh, finished ? 150 : 1500);
    };
    const activeMailbox = () => readerId
      ? queryClient.getQueryData<MessageDetail>(["messageDetail", readerId])?.header.account_id
      : useMailStore.getState().activeAccountId;

    void subscribeToMailEvents({
      onSyncProgress: (event) => {
        if (!readerId) setSyncProgress(event);
        if (event.account_id !== activeMailbox()) return;
        if (event.stage === "completed" || event.stage === "failed") {
          scheduleRefresh(true);
        } else if (!readerId && (event.stage === "folders_synced" || event.stage === "folder_synced" ||
              (event.stage === "downloading" && event.fetched_messages % 250 < 50))) {
          scheduleRefresh();
        }
      },
      onNewMessages: readerId ? undefined : (event) => {
        if (event.account_id === activeMailbox()) scheduleRefresh();
      },
      onQueueUpdated: (event) => {
        const state = useMailStore.getState();
        if (state.pendingUndoSend && event.released_send_ids.includes(state.pendingUndoSend.queueItemId)) {
          state.setPendingUndoSend(null);
        }
        if (!readerId && event.account_id === activeMailbox()) void queryClient.invalidateQueries({ queryKey: ["syncStatus"] });
      },
      onSyncError: readerId ? undefined : (event) => {
        showToast("error", `Ошибка синхронизации: ${event.message}`);
      },
      onNotificationClick: readerId ? undefined : (event) => handleDesktopNotification(event, true),
      onDesktopNotification: readerId ? undefined : handleDesktopNotification,
    }).then((unlisten) => {
      if (mounted) {
        cleanup = unlisten;
      } else {
        unlisten();
      }
    });

    return () => {
      mounted = false;
      clearTimeout(timer);
      cleanup?.();
    };
  }, [queryClient, setSyncProgress, showToast, handleDesktopNotification, readerId]);

  // Queries
  const accountsQuery = useQuery({
    queryKey: ["accounts"],
    queryFn: mailApi.listAccounts,
    enabled: tauriReady,
  });

  const accounts = useMemo(
    () => accountsQuery.data ?? [],
    [accountsQuery.data],
  );

  // Auto-select first account on load.
  useEffect(() => {
    if (readerId || !accountsQuery.isSuccess) return;
    if (accounts.length === 0) {
      if (activeAccountId !== null) setActiveAccount(null);
      return;
    }
    if (!activeAccountId || !accounts.some((a) => a.id === activeAccountId)) {
      setActiveAccount(accounts[0].id);
    }
  }, [accounts, activeAccountId, setActiveAccount, readerId, accountsQuery.isSuccess]);

  const activeAccount =
    accounts.find((a) => a.id === activeAccountId) ?? null;
  const senderId = composer?.accountId ?? activeAccountId;
  const senderAccount = accounts.find(account => account.id === senderId);

  const needsRecipientCerts = composer?.protection
    ? composer.protection.scheme === "smime" && composer.protection.options.encrypt
    : Boolean(composer && senderAccount?.crypto_scheme === 2 && senderAccount.auto_encrypt);
  const smimeCertsQuery = useQuery({
    queryKey: ["smimeCertificates", senderAccount?.id],
    queryFn: () => mailApi.listSmimeCertificates(),
    enabled: tauriReady && Boolean(senderAccount?.id) && needsRecipientCerts,
  });

  const foldersQuery = useQuery({
    queryKey: ["folders", activeAccountId],
    queryFn: () => mailApi.listFolders(activeAccountId!),
    enabled: tauriReady && Boolean(activeAccountId),
  });

  const folders = useMemo(() => mailboxViews(foldersQuery.data ?? []), [foldersQuery.data]);
  const activeView = folders.find((f) => f.memberIds.includes(activeFolderId ?? ""));
  const memberIds = activeView?.memberIds ?? (activeFolderId ? [activeFolderId] : []);

  // Auto-select Inbox (or first folder) when switching accounts.
  useEffect(() => {
    if (readerId || !foldersQuery.isSuccess) return;
    if (folders.length === 0) {
      if (activeFolderId !== null) setActiveFolder(null);
      return;
    }
    if (!activeFolderId || !folders.some((f) => f.memberIds.includes(activeFolderId))) {
      const inbox = folders.find((f) => f.remote_name.toUpperCase() === "INBOX")
        ?? folders.find((f) => f.folder_type === "inbox") ?? folders[0];
      setActiveFolder(inbox.id);
    }
  }, [folders, activeFolderId, setActiveFolder, readerId, foldersQuery.isSuccess]);

  const filterFlags = quickFilterToFlags(quickFilter);
  const isSearchActive = debouncedQuery.length > 0;

  const globalSearch = /(?:^|\s)(?:in|tag|label):/i.test(debouncedQuery);
  const listQuery = useQuery({
    queryKey: [isSearchActive ? "search" : "messages", activeAccountId, activeFolderId, quickFilter, debouncedQuery, memberIds],
    enabled: tauriReady && !readerId && Boolean(isSearchActive ? activeAccountId : activeFolderId),
    refetchOnWindowFocus: false,
    gcTime: 30_000,
    queryFn: () => mailApi.messageIndex({
      ...filterFlags, query: debouncedQuery, account_id: activeAccountId,
    }, globalSearch ? [] : memberIds),
  });

  const listItems = useMemo(
    () => buildThreadList(listQuery.data ?? [], threadMode),
    [listQuery.data, threadMode],
  );
  // Keep the conversation selected even when the reader shows an older reply.
  // Actions in the reader still target the actual open message.
  const threadId = selectedDetail?.header.thread_id;
  const selectedRowId = useMemo(() => {
    if (!threadMode || !threadId?.trim()) return selectedMessageId;
    return listItems.find(item => item.representative.thread_id === threadId)?.representative.id
      ?? selectedMessageId;
  }, [listItems, threadMode, threadId, selectedMessageId]);

  const threadQuery = useQuery({
    queryKey: [
      "threadMessages",
      activeAccountId,
      selectedDetail?.header.thread_id,
    ],
    queryFn: () =>
      mailApi.listThreadMessages(
        activeAccountId!,
        selectedDetail!.header.thread_id!,
      ),
    enabled:
      tauriReady &&
      threadMode &&
      Boolean(activeAccountId) &&
      Boolean(selectedDetail?.header.thread_id),
  });

  const syncStatusQuery = useQuery({
    queryKey: ["syncStatus", activeAccountId],
    queryFn: () => mailApi.getSyncStatus(activeAccountId!),
    enabled: tauriReady && !readerId && Boolean(activeAccountId),
    refetchInterval: 30_000,
  });

  const rulesQuery = useQuery({
    queryKey: ["mailRules", activeAccountId],
    queryFn: () => mailApi.listMailRules(activeAccountId),
    enabled: tauriReady && rulesModalOpen,
  });

  const notificationSettingsQuery = useQuery({
    queryKey: ["notificationSettings", "global"],
    queryFn: () => mailApi.getNotificationSettings("global"),
    enabled: tauriReady,
  });

  const savedSearchesQuery = useQuery({
    queryKey: ["savedSearches", activeAccountId],
    queryFn: () => mailApi.listSavedSearches(activeAccountId),
    enabled: tauriReady && !readerId,
  });

  const tagsQuery = useQuery({
    queryKey: ["tags", activeAccountId],
    queryFn: () => mailApi.listTags(activeAccountId),
    enabled: tauriReady && Boolean(activeAccountId),
  });

  const messageTagsQuery = useQuery({
    queryKey: ["messageTags", selectedMessageId],
    queryFn: () => mailApi.listMessageTags(selectedMessageId!),
    enabled: tauriReady && Boolean(selectedMessageId),
  });

  const templatesQuery = useQuery({
    queryKey: ["replyTemplates"],
    queryFn: () => mailApi.listReplyTemplates(null),
    enabled: tauriReady && Boolean(composer || templatesModalOpen),
  });

  const signaturesQuery = useQuery({
    queryKey: ["signatures"],
    queryFn: () => mailApi.listSignatures(null),
    enabled: tauriReady,
  });

  const activeTemplates = useMemo(
    () =>
      (templatesQuery.data ?? []).filter(
        (t) => !t.account_id || t.account_id === senderId,
      ),
    [templatesQuery.data, senderId],
  );

  const activeSignatures = useMemo(
    () =>
      (signaturesQuery.data ?? []).filter(
        (s) => s.account_id === senderId,
      ),
    [signaturesQuery.data, senderId],
  );

  const selectedSenderEmail = selectedDetail
    ? extractEmailAddress(selectedDetail.header.from_addr)
    : "";

  const senderHistoryQuery = useQuery({
    queryKey: ["senderHistory", activeAccountId, selectedSenderEmail],
    queryFn: () =>
      mailApi.getSenderHistory(selectedSenderEmail, activeAccountId, 40),
    enabled:
      tauriReady && showSenderHistory && Boolean(selectedSenderEmail),
  });

  const contactsQuery = useQuery({
    queryKey: ["contacts"],
    queryFn: () => mailApi.listContacts(null),
    enabled: tauriReady && contactsModalOpen,
  });

  const contactSuggestionsQuery = useQuery({
    queryKey: ["contactSuggestions", senderId],
    queryFn: () => mailApi.suggestContacts(null, senderId, 120),
    enabled: tauriReady && Boolean(composer),
    staleTime: 60_000,
  });

  const calendarEventsQuery = useQuery({
    queryKey: ["calendarEvents", activeAccountId],
    queryFn: () => mailApi.listCalendarEvents(activeAccountId, null, null),
    enabled: tauriReady && calendarModalOpen,
  });

  const messageIcsQuery = useQuery({
    queryKey: ["messageIcs", selectedMessageId],
    queryFn: () => mailApi.parseMessageIcs(selectedMessageId!),
    enabled: tauriReady && isCurrentDetail && hasCalendarData(selectedDetail),
    staleTime: 300_000,
  });

  const messageCryptoQuery = useQuery({
    queryKey: ["messageCrypto", selectedMessageId],
    queryFn: () => mailApi.inspectMessageCrypto(selectedMessageId!),
    enabled: tauriReady && Boolean(selectedMessageId),
    staleTime: 300_000,
  });

  const tasksQuery = useQuery({
    queryKey: ["tasks", activeAccountId],
    queryFn: () => mailApi.listTasks(activeAccountId),
    enabled: tauriReady && tasksNotesModalOpen,
  });

  const notesQuery = useQuery({
    queryKey: ["notes", activeAccountId],
    queryFn: () => mailApi.listNotes(activeAccountId, null),
    enabled: tauriReady && tasksNotesModalOpen,
  });

  const quickActionsQuery = useQuery({
    queryKey: ["quickActions", activeAccountId],
    queryFn: () => mailApi.listQuickActions(activeAccountId),
    enabled: tauriReady && Boolean(activeAccountId),
  });

  const watchedThreadsQuery = useQuery({
    queryKey: ["watchedThreads", activeAccountId],
    queryFn: () => mailApi.listWatchedThreads(activeAccountId),
    enabled: tauriReady && Boolean(activeAccountId),
  });

  const highlightTerms = useMemo(
    () => extractSearchHighlightTerms(debouncedQuery),
    [debouncedQuery],
  );

  const handleCommitSearch = useCallback((q: string) => {
    setRecentSearches((prev) => {
      const next = pushRecentSearch(prev, q, 8);
      try {
        localStorage.setItem("am-client:recent-searches", JSON.stringify(next));
      } catch {
        // Ignore storage quota errors.
      }
      return next;
    });
  }, []);

  // Mutations
  const invalidateMailData = useCallback(() => {
    void queryClient.invalidateQueries({ queryKey: ["messagePreviews"] });
    void queryClient.invalidateQueries({ queryKey: ["folders"] });
    void queryClient.invalidateQueries({ queryKey: ["messages"] });
    void queryClient.invalidateQueries({ queryKey: ["search"] });
    void queryClient.invalidateQueries({ queryKey: ["messageDetail"] });
    void queryClient.invalidateQueries({ queryKey: ["threadMessages"] });
    void queryClient.invalidateQueries({ queryKey: ["syncStatus"] });
    void queryClient.invalidateQueries({ queryKey: ["tags"] });
    void queryClient.invalidateQueries({ queryKey: ["messageTags"] });
  }, [queryClient]);

  // Every WebView has its own React Query cache. Exchange invalidation signals
  // only, without sending mail bodies, recipients or attachment data.
  useEffect(() => {
    if (!tauriReady || typeof BroadcastChannel === "undefined") return;
    const channel = new BroadcastChannel("am-client-mail");
    const unsubscribe = queryClient.getMutationCache().subscribe(event => {
      if (event.type === "updated" && event.action.type === "success") {
        channel.postMessage("changed");
      }
    });
    channel.onmessage = event => {
      if (event.data !== "changed") return;
      invalidateMailData();
      for (const key of ["replyTemplates", "signatures", "accounts", "quickActions", "watchedThreads"]) {
        void queryClient.invalidateQueries({ queryKey: [key] });
      }
    };
    return () => { unsubscribe(); channel.close(); };
  }, [tauriReady, queryClient, invalidateMailData]);

  const redecodeMut = useMutation({
    mutationFn: ({ id, charset }: { id: string; charset: string }) => mailApi.redecodeMessage(id, charset),
    onSuccess: (detail) => {
      queryClient.setQueryData(["messageDetail", detail.header.id], detail);
      invalidateMailData();
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });
  const repairAttempts = useRef(new Set<string>());
  useEffect(() => {
    const header = selectedDetail?.header;
    if (!header?.remote_uid || !header.snippet.includes("\uFFFD\uFFFD") ||
        repairAttempts.current.has(header.id) || redecodeMut.isPending) return;
    repairAttempts.current.add(header.id);
    redecodeMut.mutate({ id: header.id, charset: "auto" });
  }, [selectedDetail, redecodeMut]);

  const createAccountMut = useMutation({
    mutationFn: (req: CreateAccountRequest) => mailApi.createAccount(req),
    onSuccess: (created) => {
      void queryClient.invalidateQueries({ queryKey: ["accounts"] });
      setActiveAccount(created.id);
      showToast("success", `Аккаунт ${created.email} подключён`);
    },
  });

  const updateAccountMut = useMutation({
    mutationFn: (req: UpdateAccountRequest) => mailApi.updateAccount(req),
    onSuccess: (updated) => {
      void queryClient.invalidateQueries({ queryKey: ["accounts"] });
      showToast("success", `Настройки ${updated.email} обновлены`);
    },
  });

  const deleteAccountMut = useMutation({
    mutationFn: (accountId: string) => mailApi.deleteAccount(accountId),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["accounts"] });
      showToast("info", "Аккаунт удалён");
    },
  });

  const syncNowMut = useMutation({
    mutationFn: (accountId: string) => mailApi.syncAccountNow(accountId),
    onSuccess: (result) => {
      invalidateMailData();
      showToast(
        "success",
        `Синхронизация завершена: загружено ${result.sync.total_fetched_messages}`,
      );
    },
    onError: (err) => {
      showToast("error", formatCommandError(err));
    },
  });

  const processQueueMut = useMutation({
    mutationFn: (accountId: string) => mailApi.processQueueNow(accountId),
    onSuccess: (report) => {
      invalidateMailData();
      if (report.picked_up === 0) {
        showToast("info", "В очереди нет готовых к выполнению действий");
      } else if (report.failed || report.rescheduled) {
        showToast(report.failed ? "error" : "info",
          `Ошибок ${report.failed}, отложено для повтора ${report.rescheduled}, выполнено ${report.completed}`);
      } else {
        showToast("success", `Очередь обработана. Выполнено действий ${report.completed}`);
      }
    },
    onError: (err) => {
      showToast("error", formatCommandError(err));
    },
  });

  const toggleReadMut = useMutation({
    mutationFn: async ({ ids, isRead }: { ids: string[]; isRead: boolean }) => {
      const uniqueIds = Array.from(new Set(ids.filter(Boolean)));
      if (uniqueIds.length === 0) return;
      if (uniqueIds.length === 1) {
        await mailApi.setMessageRead(uniqueIds[0], isRead);
        return;
      }
      const report = await mailApi.bulkMessageAction({
        message_ids: uniqueIds,
        action: { type: isRead ? "mark_read" : "mark_unread" },
      });
      if (report.failed > 0) {
        throw new Error(`Не удалось обновить статус прочтения для ${report.failed} писем`);
      }
    },
    onSuccess: () => invalidateMailData(),
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const openedMessage = useRef<string | null>(null);
  const autoReadTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const markRead = toggleReadMut.mutate;
  const handleToggleRead = useCallback(
    (messageIds: string | string[], isRead: boolean) => {
      const ids = Array.isArray(messageIds) ? messageIds : [messageIds];
      if (selectedMessageId && ids.includes(selectedMessageId)) {
        if (autoReadTimer.current) {
          clearTimeout(autoReadTimer.current);
          autoReadTimer.current = null;
        }
        openedMessage.current = selectedMessageId;
      }
      markRead({ ids, isRead });
    },
    [selectedMessageId, markRead],
  );
  const delay = readDelay(readerId, filterFlags.unread_only, debouncedQuery);
  const detailMessageId = selectedDetail?.header.id ?? null;
  const isRead = selectedDetail?.header.is_read;
  const isPlaceholderData = detailQuery.isPlaceholderData;
  const isDetailFetching = detailQuery.isFetching;
  useEffect(() => {
    const action = resolveAutoMarkRead({
      selectedMessageId,
      openedMessageId: openedMessage.current,
      detailMessageId,
      detailIsRead: isRead,
      isPlaceholderData,
      isFetching: isDetailFetching,
    });
    if (action === "reset") {
      openedMessage.current = null;
      return;
    }
    if (action === "record_read") {
      openedMessage.current = selectedMessageId;
      return;
    }
    if (action !== "schedule_mark_read" || !selectedMessageId) {
      return;
    }
    autoReadTimer.current = setTimeout(() => {
      autoReadTimer.current = null;
      openedMessage.current = selectedMessageId;
      markRead({ ids: [selectedMessageId], isRead: true });
    }, delay);
    return () => {
      if (autoReadTimer.current) {
        clearTimeout(autoReadTimer.current);
        autoReadTimer.current = null;
      }
    };
  }, [
    selectedMessageId,
    detailMessageId,
    isRead,
    isPlaceholderData,
    isDetailFetching,
    delay,
    markRead,
  ]);

  const toggleFlagMut = useMutation({
    mutationFn: ({ id, isFlagged }: { id: string; isFlagged: boolean }) =>
      mailApi.setMessageFlagged(id, isFlagged),
    onSuccess: () => invalidateMailData(),
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const togglePinMut = useMutation({
    mutationFn: ({ id, isPinned }: { id: string; isPinned: boolean }) =>
      mailApi.setMessagePinned(id, isPinned),
    onSuccess: () => invalidateMailData(),
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const snoozeMut = useMutation({
    mutationFn: ({ id, until }: { id: string; until: number | null }) =>
      mailApi.setMessageSnoozed(id, until),
    onSuccess: (_res, vars) => {
      invalidateMailData();
      showToast(
        "info",
        vars.until ? "Письмо отложено" : "Отложение письма снято",
      );
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const moveMut = useMutation({
    mutationFn: ({ id, folderId }: { id: string; folderId: string }) =>
      mailApi.moveMessage(id, folderId),
    onSuccess: () => {
      invalidateMailData();
      showToast("info", "Письмо перемещено");
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const deleteMut = useMutation({
    mutationFn: ({ id, permanent }: { id: string; permanent: boolean }) =>
      mailApi.deleteMessage(id, permanent),
    onSuccess: (res) => {
      if (selectedMessageId === res.message_id) {
        setSelectedMessage(null);
      }
      invalidateMailData();
      showToast(
        "info",
        res.moved_to_trash
          ? "Письмо перемещено в корзину"
          : "Письмо удалено навсегда",
      );
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const sendEmailMut = useMutation({
    gcTime: 0,
    mutationFn: (req: SendEmailRequest) => mailApi.sendEmail(req),
    onSuccess: (queuedItem, variables) => {
      if (variables.send_at_ts) {
        const whenStr = new Date(variables.send_at_ts * 1000).toLocaleString(
          "ru-RU",
          { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" },
        );
        showToast("success", `Отправка запланирована на ${whenStr}`);
      } else if (composer && queuedItem.next_retry_at && queuedItem.next_retry_at * 1000 > Date.now()) {
        setPendingUndoSend({
          queueItemId: queuedItem.id,
          draft: undoDraft(composer, variables),
          expiresAtMs: queuedItem.next_retry_at * 1000,
        });
      } else {
        showToast("info", "Письмо передано на отправку");
      }
      closeComposer();
      invalidateMailData();
    },
    onError: (err) => {
      showToast("error", formatCommandError(err));
    },
  });

  const cancelSendMut = useMutation({
    gcTime: 0,
    mutationFn: (pending: PendingUndoSend) => mailApi.cancelPendingSend(pending.queueItemId),
    onSuccess: (res, pending) => {
      if (res.cancelled) {
        const state = useMailStore.getState();
        state.restoreCancelledDraft(pending.draft);
        showToast("info", state.composer
          ? "Отправка отменена. Черновик откроется после завершения текущего письма."
          : "Отправка отменена. Письмо возвращено в редактор.");
      } else {
        showToast("info", "Письмо уже передано на отправку");
      }
      invalidateMailData();
    },
    onError: (err) => showToast("error", formatCommandError(err)),
    onSettled: (res, _err, pending) => {
      if (res && useMailStore.getState().pendingUndoSend?.queueItemId === pending.queueItemId) {
        setPendingUndoSend(null);
      }
    },
  });

  const createSavedSearchMut = useMutation({
    mutationFn: ({ name, query }: { name: string; query: string }) =>
      mailApi.createSavedSearch({
        name,
        account_id: activeAccountId,
        query,
      }),
    onSuccess: (created) => {
      void queryClient.invalidateQueries({ queryKey: ["savedSearches"] });
      showToast("success", `Умная папка «${created.name}» сохранена`);
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const deleteSavedSearchMut = useMutation({
    mutationFn: (id: string) => mailApi.deleteSavedSearch(id),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["savedSearches"] });
      showToast("info", "Умная папка удалена");
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const createTagMut = useMutation({
    mutationFn: ({ name, color }: { name: string; color: string }) =>
      mailApi.createTag(name, color),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["tags"] });
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const deleteTagMut = useMutation({
    mutationFn: (tagId: string) => mailApi.deleteTag(tagId),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["tags"] });
      void queryClient.invalidateQueries({ queryKey: ["messageTags"] });
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const addMessageTagMut = useMutation({
    mutationFn: ({
      messageId,
      tagName,
      color,
    }: {
      messageId: string;
      tagName: string;
      color?: string;
    }) => mailApi.addMessageTag(messageId, tagName, color),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["tags"] });
      void queryClient.invalidateQueries({ queryKey: ["messageTags"] });
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const removeMessageTagMut = useMutation({
    mutationFn: ({ messageId, tagId }: { messageId: string; tagId: string }) =>
      mailApi.removeMessageTag(messageId, tagId),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["tags"] });
      void queryClient.invalidateQueries({ queryKey: ["messageTags"] });
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const bulkActionMut = useMutation({
    mutationFn: ({
      ids,
      action,
    }: {
      ids: string[];
      action: BulkActionKind;
    }) => mailApi.bulkMessageAction({ message_ids: ids, action }),
    onSuccess: (report, { ids, action }) => {
      clearSelectedMessages();
      invalidateMailData();
      if (action.type === "move_to_folder" && !report.failed && selectedMessageId && ids.includes(selectedMessageId)) {
        setSelectedMessage(null);
      }
      showToast(report.failed ? "error" : "info", (action.type === "move_to_folder" ? "Перемещено" : "Обработано") +
        " писем: " + report.processed + (report.failed ? ". Ошибок: " + report.failed : ""));
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const createRuleMut = useMutation({
    mutationFn: (req: UpsertMailRuleRequest) => mailApi.createMailRule(req),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["mailRules"] });
      showToast("success", "Правило создано");
    },
  });

  const updateRuleMut = useMutation({
    mutationFn: ({ id, req }: { id: string; req: UpsertMailRuleRequest }) =>
      mailApi.updateMailRule(id, req),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["mailRules"] });
      showToast("success", "Правило обновлено");
    },
  });

  const deleteRuleMut = useMutation({
    mutationFn: (id: string) => mailApi.deleteMailRule(id),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["mailRules"] });
      showToast("info", "Правило удалено");
    },
  });

  const runRulesMut = useMutation({
    mutationFn: (req: RunRulesRequest) => mailApi.runMailRules(req),
    onSuccess: () => {
      invalidateMailData();
    },
  });

  const saveNotifMut = useMutation({
    mutationFn: (settings: NotificationSettings) =>
      mailApi.saveNotificationSettings(settings),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["notificationSettings"] });
      showToast("success", "Настройки почты сохранены");
    },
  });

  const saveTemplateMut = useMutation({
    mutationFn: (req: SaveReplyTemplate) => mailApi.saveReplyTemplate(req),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["replyTemplates"] });
      showToast("success", "Шаблон сохранён");
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const deleteTemplateMut = useMutation({
    mutationFn: (id: string) => mailApi.deleteReplyTemplate(id),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["replyTemplates"] });
      showToast("info", "Шаблон удалён");
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const [signatureDialog, setSignatureDialog] = useState<{
    insert?: (signature: Signature) => void;
  } | null>(null);
  const openSignatures = (insert?: (signature: Signature) => void) => {
    setSignatureDialog({ insert });
    openTemplatesModal();
  };
  const closeTemplates = () => {
    setSignatureDialog(null);
    closeTemplatesModal();
  };

  const saveSignatureMut = useMutation({
    mutationFn: (req: SaveSignature) => mailApi.saveSignature(req),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["signatures"] });
      showToast("success", "Подпись сохранена");
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const deleteSignatureMut = useMutation({
    mutationFn: (id: string) => mailApi.deleteSignature(id),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["signatures"] });
      showToast("info", "Подпись удалена");
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const backupDbMut = useMutation({
    mutationFn: (destinationPath?: string | null) =>
      mailApi.backupDatabase(destinationPath),
    onSuccess: (report) => {
      showToast("success", `Бэкап создан: ${report.path}`);
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const saveContactMut = useMutation({
    mutationFn: (req: SaveContact) => mailApi.saveContact(req),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["contacts"] });
      void queryClient.invalidateQueries({ queryKey: ["contactSuggestions"] });
      showToast("success", "Контакт сохранён");
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const deleteContactMut = useMutation({
    mutationFn: (id: string) => mailApi.deleteContact(id),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["contacts"] });
      void queryClient.invalidateQueries({ queryKey: ["contactSuggestions"] });
      showToast("info", "Контакт удалён");
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const importContactsMut = useMutation({
    mutationFn: () => mailApi.importContactsFromHistory(activeAccountId),
    onSuccess: (report) => {
      void queryClient.invalidateQueries({ queryKey: ["contacts"] });
      void queryClient.invalidateQueries({ queryKey: ["contactSuggestions"] });
      showToast(
        "success",
        `Импортировано контактов: ${report.imported} (пропущено: ${report.skipped_existing})`,
      );
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const saveCalendarMut = useMutation({
    mutationFn: (req: SaveCalendarEvent) => mailApi.saveCalendarEvent(req),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["calendarEvents"] });
      showToast("success", "Событие сохранено в календаре");
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const setRsvpMut = useMutation({
    mutationFn: ({ id, rsvp }: { id: string; rsvp: RsvpStatus }) =>
      mailApi.setEventRsvp(id, rsvp),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["calendarEvents"] });
      showToast("success", "Статус участия обновлён");
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const deleteCalendarMut = useMutation({
    mutationFn: (id: string) => mailApi.deleteCalendarEvent(id),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["calendarEvents"] });
      showToast("info", "Событие удалено");
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const importIcsMut = useMutation({
    mutationFn: (vars: {
      sourceMessageId?: string | null;
      icsText?: string | null;
      rsvp?: RsvpStatus;
    }) =>
      mailApi.importIcsEvents({
        account_id: activeAccountId,
        source_message_id: vars.sourceMessageId ?? null,
        ics_text: vars.icsText ?? null,
        rsvp_status: vars.rsvp ?? "accepted",
      }),
    onSuccess: (imported) => {
      void queryClient.invalidateQueries({ queryKey: ["calendarEvents"] });
      showToast(
        "success",
        `Добавлено в календарь: ${imported.map((e) => e.summary).join(", ")}`,
      );
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const importEmlMut = useMutation({
    mutationFn: (rawBytes: number[]) => {
      if (!activeAccountId || !activeFolderId) {
        throw new Error("Выберите аккаунт и папку для импорта .eml");
      }
      return mailApi.importEmlIntoFolder(activeAccountId, activeFolderId, rawBytes);
    },
    onSuccess: (detail) => {
      invalidateMailData();
      setSelectedMessage(detail.header.id);
      showToast("success", `Письмо импортировано: ${detail.header.subject || "(Без темы)"}`);
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const importVcardsMut = useMutation({
    mutationFn: (rawVcf: string) => mailApi.importVcards(rawVcf),
    onSuccess: (report) => {
      void queryClient.invalidateQueries({ queryKey: ["contacts"] });
      void queryClient.invalidateQueries({ queryKey: ["contactSuggestions"] });
      showToast(
        "success",
        `Импорт vCard: добавлено ${report.imported}, обновлено ${report.skipped_existing}`,
      );
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const saveTaskMut = useMutation({
    mutationFn: (req: SaveTaskRequest) => mailApi.saveTask(req),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["tasks"] });
      showToast("success", "Задача сохранена");
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const setTaskStatusMut = useMutation({
    mutationFn: ({ id, status }: { id: string; status: TaskStatus }) =>
      mailApi.setTaskStatus(id, status),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["tasks"] });
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const deleteTaskMut = useMutation({
    mutationFn: (id: string) => mailApi.deleteTask(id),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["tasks"] });
      showToast("info", "Задача удалена");
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const saveNoteMut = useMutation({
    mutationFn: (req: SaveNoteRequest) => mailApi.saveNote(req),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["notes"] });
      showToast("success", "Заметка сохранена");
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const deleteNoteMut = useMutation({
    mutationFn: (id: string) => mailApi.deleteNote(id),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["notes"] });
      showToast("info", "Заметка удалена");
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const toggleFavoriteMut = useMutation({
    mutationFn: ({ folderId, isFavorite }: { folderId: string; isFavorite: boolean }) =>
      mailApi.setFolderFavorite(folderId, isFavorite),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["folders"] });
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const reorderFoldersMut = useMutation({
    mutationFn: ({ accountId, orderedIds }: { accountId: string; orderedIds: string[] }) =>
      mailApi.reorderFolders(accountId, orderedIds),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["folders"] });
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const saveQuickActionMut = useMutation({
    mutationFn: (req: SaveQuickAction) => mailApi.saveQuickAction(req),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["quickActions"] });
      showToast("success", "Макрос сохранён");
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const deleteQuickActionMut = useMutation({
    mutationFn: (id: string) => mailApi.deleteQuickAction(id),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["quickActions"] });
      showToast("info", "Макрос удалён");
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const runQuickActionMut = useMutation({
    mutationFn: ({ actionId, messageIds }: { actionId: string; messageIds: string[] }) =>
      mailApi.runQuickAction(actionId, messageIds),
    onSuccess: (report) => {
      clearSelectedMessages();
      invalidateMailData();
      showToast(
        "success",
        `Быстрое действие применено: ${report.processed}${report.failed > 0 ? ` (ошибок: ${report.failed})` : ""}`,
      );
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  const toggleWatchThreadMut = useMutation({
    mutationFn: (vars: {
      accountId: string;
      threadId: string;
      subject: string;
      watched: boolean;
    }) =>
      mailApi.setThreadWatched(
        vars.accountId,
        vars.threadId,
        vars.subject,
        vars.watched,
      ),
    onSuccess: (nowWatched) => {
      void queryClient.invalidateQueries({ queryKey: ["watchedThreads"] });
      showToast(
        "info",
        nowWatched
          ? "Отслеживание ответов включено для этой цепочки"
          : "Отслеживание ответов отключено",
      );
    },
    onError: (err) => showToast("error", formatCommandError(err)),
  });

  // Composer helpers
  const handleOpenNewCompose = useCallback(() => {
    if (useMailStore.getState().composer) {
      showToast("info", "Сначала завершите текущее письмо");
      return;
    }
    if (!activeAccount) {
      openAccountModal(null);
      return;
    }
    const defaultSig = resolveDefaultSignature(activeSignatures, "new");
    openComposer({
      mode: "new",
      accountId: activeAccount.id,
      draftId: null,
      to: "",
      cc: "",
      bcc: "",
      subject: "",
      html: applySignatureToDraftHtml("<p></p>", defaultSig),
      inReplyTo: null,
      references: null,
    });
  }, [activeAccount, activeSignatures, openAccountModal, openComposer, showToast]);

  const handleMailto = (href: string, accountId?: string): string | null => {
    if (useMailStore.getState().composer) return "Сначала завершите текущее письмо";
    if (!accountId || !accounts.some(account => account.id === accountId)) {
      return "Не удалось определить ящик для отправки письма.";
    }
    const draft = mailtoDraft(href, accountId, signaturesQuery.data ?? []);
    if (!draft) return "Не удалось прочитать адрес или текст почтовой ссылки.";
    openComposer(draft);
    return null;
  };

  const handleReply = useCallback(
    (detail: MessageDetail, scope: ReplyScope = "all") => {
      const replyAccount = accounts.find((a) => a.id === detail.header.account_id) ?? activeAccount;
      if (!replyAccount) return;
      const orig = detail.header;
      const { to, cc } = buildReplyRecipients(orig, replyAccount.email, scope);

      const subj = orig.subject.toLowerCase().startsWith("re:")
        ? orig.subject
        : `Re: ${orig.subject}`;
      const quoted = detail.body?.text_plain
        ? `<p></p><blockquote><p>${escapeHtml(detail.body.text_plain).replace(/\n/g, "<br/>")}</p></blockquote>`
        : "<p></p>";
      const defaultSig = resolveDefaultSignature(
        (signaturesQuery.data ?? []).filter((s) => s.account_id === replyAccount.id),
        "reply",
      );
      const refs = [orig.references_header, orig.message_id_header]
        .filter(Boolean)
        .join(" ");

      openComposer({
        mode: "reply",
        accountId: replyAccount.id,
        draftId: null,
        to: to.join(", "),
        cc: cc.join(", "),
        bcc: "",
        subject: subj,
        html: applySignatureToDraftHtml(quoted, defaultSig),
        inReplyTo: orig.message_id_header,
        references: refs || null,
      });
    },
    [accounts, activeAccount, signaturesQuery.data, openComposer],
  );

  const handleForward = useCallback(
    (detail: MessageDetail, asAttachment = false) => {
      if (!activeAccount) return;
      const orig = detail.header;
      const subj = orig.subject.toLowerCase().startsWith("fwd:")
        ? orig.subject
        : `Fwd: ${orig.subject}`;
      const forwardHeader = `---------- Пересылаемое сообщение ----------<br/>От: ${escapeHtml(orig.from_addr)}<br/>Тема: ${escapeHtml(orig.subject)}<br/><br/>`;
      const bodyPart = !asAttachment && detail.body?.text_plain
        ? escapeHtml(detail.body.text_plain).replace(/\n/g, "<br/>")
        : "";
      const defaultSig = resolveDefaultSignature(activeSignatures, "forward");

      openComposer({
        mode: "forward",
        attachedMessage: asAttachment ? { id: orig.id, subject: orig.subject } : undefined,
        accountId: activeAccount.id,
        draftId: null,
        to: "",
        cc: "",
        bcc: "",
        subject: subj,
        html: applySignatureToDraftHtml(
          asAttachment ? "<p></p>" : `<p></p><blockquote><p>${forwardHeader}${bodyPart}</p></blockquote>`,
          defaultSig,
        ),
        inReplyTo: null,
        references: null,
      });
    },
    [activeAccount, activeSignatures, openComposer],
  );

  const discardDraft = useMutation({
    mutationFn: ({ accountId, draftId }: { accountId: string; draftId: string }) =>
      mailApi.discardDraft(accountId, draftId),
    onSuccess: (_, { draftId }) => {
      if (!readerId && useMailStore.getState().selectedMessageId === draftId) setSelectedMessage(null);
      queryClient.removeQueries({ queryKey: ["messageDetail", draftId] });
      invalidateMailData();
    },
  });

  const handleSaveDraft = useCallback(
    async (req: SaveDraftRequest): Promise<string | null> => {
      if (!tauriReady) return null;
      try {
        const saved = await mailApi.saveDraft(req);
        void queryClient.invalidateQueries({ queryKey: ["folders"] });
        void queryClient.invalidateQueries({ queryKey: ["messages"] });
        void queryClient.invalidateQueries({ queryKey: ["messagePreviews"] });
        void queryClient.invalidateQueries({ queryKey: ["messageDetail"] });
        return saved.header.id;
      } catch (err) {
        showToast("error", "Не удалось сохранить черновик. " + formatCommandError(err));
        return null;
      }
    },
    [tauriReady, queryClient, showToast],
  );

  const isDraftMessage = Boolean(
    isCurrentDetail &&
      selectedDetail &&
      (foldersQuery.data ?? []).some(
        (f) => f.id === selectedDetail.header.folder_id && f.folder_type === "drafts",
      ),
  );

  const handleEditDraft = useCallback(
    (detail: MessageDetail) => {
      const h = detail.header;
      const toStr = parseAddressJson(h.to_addrs_json)
        .map((a) => (a.email ? senderAddress(a.email, a.name ?? "") : (a.name ?? "")))
        .filter(Boolean)
        .join(", ");
      const ccStr = parseAddressJson(h.cc_addrs_json)
        .map((a) => (a.email ? senderAddress(a.email, a.name ?? "") : (a.name ?? "")))
        .filter(Boolean)
        .join(", ");
      const rawHtml = detail.body?.text_html_sanitized?.trim();
      const rawPlain = detail.body?.text_plain ?? "";
      const html = rawHtml
        ? rawHtml
        : rawPlain
          ? rawPlain
              .split(/\r?\n\r?\n/)
              .map(
                (p) =>
                  `<p>${p
                    .replace(/&/g, "&amp;")
                    .replace(/</g, "&lt;")
                    .replace(/>/g, "&gt;")
                    .replace(/\r?\n/g, "<br>")}</p>`,
              )
              .join("")
          : "<p></p>";
      openComposer({
        mode: h.in_reply_to ? "reply" : "new",
        accountId: h.account_id,
        draftId: h.id,
        to: toStr,
        cc: ccStr,
        bcc: "",
        subject: h.subject,
        html,
        inReplyTo: h.in_reply_to,
        references: h.references_header,
        protection: detail.draft_protection,
      });
    },
    [openComposer],
  );

  const handleOpenAttachment = async (file: Attachment | AllAttachmentItem, windows = false) => {
    if (openingFiles.current.has(file.id)) return;
    setPreviewError("");
    if (!windows && !opensInWindows(file.filename)) {
      setPreviewFile(file);
      return;
    }
    openingFiles.current.add(file.id);
    showToast("info", "Открываем " + file.filename + "…");
    try {
      await mailApi.openAttachment(file.id);
    } catch (err) {
      setPreviewError(formatCommandError(err));
      setPreviewFile(file);
    } finally {
      openingFiles.current.delete(file.id);
    }
  };

  const handleDownloadAttachment = useCallback(
    async (att: { id: string; filename: string; content_type: string }) => {
      try {
        const bytes = await mailApi.attachmentBytes(att.id);
        const blob = new Blob([bytes], { type: "application/octet-stream" });
        const url = URL.createObjectURL(blob);
        const link = document.createElement("a");
        link.href = url;
        link.download = att.filename;
        link.click();
        setTimeout(() => URL.revokeObjectURL(url), 5000);
      } catch (err) {
        showToast("error", formatCommandError(err));
      }
    },
    [showToast],
  );

  const handleJumpToAttachmentMessage = useCallback(
    (item: AllAttachmentItem) => {
      if (readerId || composer) {
        void popOut(item.message_id);
        return;
      }
      setSearchQuery("");
      if (item.account_id !== activeAccountId) {
        setActiveAccount(item.account_id);
      }
      setActiveFolder(item.folder_id);
      setSelectedMessage(item.message_id);
    },
    [
      activeAccountId,
      readerId,
      composer,
      popOut,
      setActiveAccount,
      setActiveFolder,
      setSearchQuery,
      setSelectedMessage,
    ],
  );

  const handleExportEml = useCallback(
    async (messageId: string) => {
      try {
        const exported = await mailApi.exportMessageEml(messageId);
        const blob = new Blob([new Uint8Array(exported.data)], {
          type: exported.content_type || "message/rfc822",
        });
        const url = URL.createObjectURL(blob);
        const link = document.createElement("a");
        link.href = url;
        link.download = exported.filename;
        link.click();
        setTimeout(() => URL.revokeObjectURL(url), 5000);
        showToast("success", `Экспортировано: ${exported.filename}`);
      } catch (err) {
        showToast("error", formatCommandError(err));
      }
    },
    [showToast],
  );

  const handleExportVcards = useCallback(async () => {
    try {
      const vcf = await mailApi.exportVcards();
      const blob = new Blob([vcf], { type: "text/vcard;charset=utf-8" });
      const url = URL.createObjectURL(blob);
      const link = document.createElement("a");
      link.href = url;
      link.download = "am-client-contacts.vcf";
      link.click();
      setTimeout(() => URL.revokeObjectURL(url), 5000);
      showToast("success", "Контакты экспортированы в am-client-contacts.vcf");
    } catch (err) {
      showToast("error", formatCommandError(err));
    }
  }, [showToast]);

  const handleExportCalendarIcs = useCallback(async () => {
    try {
      const ics = await mailApi.exportCalendarIcs(activeAccountId);
      const blob = new Blob([ics], { type: "text/calendar;charset=utf-8" });
      const url = URL.createObjectURL(blob);
      const link = document.createElement("a");
      link.href = url;
      link.download = "am-client-calendar.ics";
      link.click();
      setTimeout(() => URL.revokeObjectURL(url), 5000);
      showToast("success", "Календарь экспортирован в am-client-calendar.ics");
    } catch (err) {
      showToast("error", formatCommandError(err));
    }
  }, [activeAccountId, showToast]);

  const hasBlockingOverlay = Boolean(
    previewFile ||
    accountModalOpen ||
    rulesModalOpen ||
    notificationsModalOpen ||
    templatesModalOpen ||
    commandPaletteOpen ||
    attachmentsModalOpen ||
    contactsModalOpen ||
    calendarModalOpen ||
    tasksNotesModalOpen ||
    quickActionsModalOpen,
  );

  const focusMessageList = useCallback(() => {
    if (readerId) return;
    requestAnimationFrame(() => {
      const container = messageListRef.current;
      if (!container) return;
      const selectedOption = container.querySelector<HTMLElement>(
        '[role="option"][aria-selected="true"]',
      );
      (selectedOption ?? container).focus({ preventScroll: true });
    });
  }, [readerId]);

  const handleCloseComposer = useCallback(() => {
    closeComposer();
    if (!useMailStore.getState().composer) {
      focusMessageList();
    }
  }, [closeComposer, focusMessageList]);

  const closeDetachedReader = useCallback(() => {
    if (!readerId || !tauriReady) return;
    if (
      document.querySelector("dialog[open]") ||
      (CSS.supports("selector(:popover-open)") && document.querySelector(":popover-open"))
    ) {
      return;
    }
    void getCurrentWindow().close();
  }, [readerId, tauriReady]);

  // Global keyboard shortcuts (SPEC.md §5 Stage 2)
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.isComposing || previewFile || e.defaultPrevented || document.querySelector("dialog[open]") ||
          (CSS.supports("selector(:popover-open)") && document.querySelector(":popover-open"))) return;

      const mod = e.ctrlKey || e.metaKey;
      const key = /^[а-яё]$/i.test(e.key) && /^Key[A-Z]$/.test(e.code)
        ? e.code.slice(3).toLowerCase() : e.key.toLowerCase();
      if (composer && !(mod && key === "n")) return;

      if (
        resolveEscapeAction({
          key: e.key,
          isComposing: e.isComposing,
          defaultPrevented: e.defaultPrevented,
          ctrlKey: e.ctrlKey,
          metaKey: e.metaKey,
          altKey: e.altKey,
          shiftKey: e.shiftKey,
          hasBlockingOverlay,
          isComposerOpen: Boolean(composer),
          readerId,
        }) === "close_reader_window"
      ) {
        e.preventDefault();
        closeDetachedReader();
        return;
      }

      if (readerId && mod && ["k", "n"].includes(key)) return;
      if (mod && key === "k") {
        e.preventDefault();
        if (commandPaletteOpen) {
          closeCommandPalette();
        } else {
          openCommandPalette();
        }
        return;
      }

      if (!readerId && mod && key === "f") {
        e.preventDefault();
        searchInputRef.current?.focus();
        searchInputRef.current?.select();
        return;
      }

      if (mod && key === "n") {
        e.preventDefault();
        handleOpenNewCompose();
        return;
      }

      // Quick Actions hotkeys: Ctrl+Shift+[1-9] (SPEC.md §12)
      if (mod && e.shiftKey && e.code.startsWith("Digit")) {
        const digit = Number(e.code.slice(5));
        if (digit >= 1 && digit <= 9) {
          const macro = (quickActionsQuery.data ?? []).find(
            (qa) => qa.shortcut_slot === digit,
          );
          const targets =
            selectedMessageIds.length > 0
              ? selectedMessageIds
              : selectedMessageId
                ? [selectedMessageId]
                : [];
          if (macro && targets.length > 0) {
            e.preventDefault();
            runQuickActionMut.mutate({ actionId: macro.id, messageIds: targets });
            return;
          }
        }
      }

      // Skip single-key navigation shortcuts while typing in inputs, textareas, or TipTap editor.
      const target = e.target as HTMLElement | null;
      if (
        target &&
        (target.tagName === "INPUT" ||
          target.tagName === "TEXTAREA" ||
          target.tagName === "SELECT" ||
          target.isContentEditable ||
          Boolean(target.closest(".ProseMirror")))
      ) {
        return;
      }
      if (
        accountModalOpen ||
        rulesModalOpen ||
        notificationsModalOpen ||
        templatesModalOpen ||
        commandPaletteOpen ||
        attachmentsModalOpen ||
        contactsModalOpen ||
        calendarModalOpen ||
        tasksNotesModalOpen ||
        quickActionsModalOpen
      )
        return;

      if (mod || composer || e.defaultPrevented) return;
      if (!readerId && e.key === "Enter" && selectedMessageId && !target?.closest("button, a, summary")) {
        e.preventDefault();
        void popOut(selectedMessageId);
      } else if (!readerId && (key === "j" || e.key === "ArrowDown")) {
        e.preventDefault();
        if (listItems.length === 0) return;
        const idx = listItems.findIndex(
          (i) => i.representative.id === selectedRowId,
        );
        const nextIdx = idx < 0 ? 0 : Math.min(listItems.length - 1, idx + 1);
        handleSelectMessage(listItems[nextIdx].representative.id);
      } else if (!readerId && (key === "k" || e.key === "ArrowUp")) {
        e.preventDefault();
        if (listItems.length === 0) return;
        const idx = listItems.findIndex(
          (i) => i.representative.id === selectedRowId,
        );
        const prevIdx = idx <= 0 ? 0 : idx - 1;
        handleSelectMessage(listItems[prevIdx].representative.id);
      } else if (key === "r" && selectedDetail && !composer) {
        e.preventDefault();
        handleReply(selectedDetail);
      } else if (key === "f" && selectedDetail && !composer) {
        e.preventDefault();
        handleForward(selectedDetail);
      } else if (e.key === "Delete" && selectedMessageId && !composer) {
        e.preventDefault();
        deleteMut.mutate({ id: selectedMessageId, permanent: e.shiftKey });
      }
    };

    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [
    previewFile,
    hasBlockingOverlay,
    closeDetachedReader,
    readerId,
    popOut,
    accountModalOpen,
    rulesModalOpen,
    notificationsModalOpen,
    templatesModalOpen,
    commandPaletteOpen,
    attachmentsModalOpen,
    contactsModalOpen,
    calendarModalOpen,
    tasksNotesModalOpen,
    quickActionsModalOpen,
    quickActionsQuery.data,
    runQuickActionMut,
    selectedMessageIds,
    openCommandPalette,
    closeCommandPalette,
    composer,
    deleteMut,
    handleForward,
    handleOpenNewCompose,
    handleReply,
    handleSelectMessage,
    listItems,
    selectedRowId,
    selectedDetail,
    selectedMessageId,
  ]);

  const layout = usePaneLayout();

  const allowExternalImages = selectedDetail
    ? Boolean(
        allowedImageMessageIds[selectedDetail.header.id] ||
          allowedImageSenders[
            extractEmailAddress(selectedDetail.header.from_addr)
          ],
      )
    : false;

  const activeSyncProgress = activeAccountId
    ? syncProgressByAccount[activeAccountId]
    : undefined;

  // Build Command Palette items (SPEC.md §12)
  const commandPaletteItems = useMemo<ExecutablePaletteItem[]>(() => {
    const items: ExecutablePaletteItem[] = [
      {
        id: "act:compose",
        category: "action",
        title: "Новое письмо",
        subtitle: "Открыть редактор создания письма",
        keywords: "compose write написать создать",
        shortcut: "Ctrl+N",
        onSelect: handleOpenNewCompose,
      },
      {
        id: "act:attachments",
        category: "action",
        title: "Все вложения",
        subtitle: "Просмотр и поиск файлов по всем ящикам",
        keywords: "attachments files pdf файлы вложения",
        onSelect: openAttachmentsModal,
      },
      {
        id: "act:contacts",
        category: "action",
        title: "Адресная книга (Контакты)",
        subtitle: "Управление контактами, VIP и импорт из истории",
        keywords: "contacts address book люди контакты адресная книга",
        onSelect: openContactsModal,
      },
      {
        id: "act:calendar",
        category: "action",
        title: "Календарь и приглашения (.ics)",
        subtitle: "События, расписание, RSVP и импорт RFC 5545",
        keywords: "calendar events ics meetings календарь встречи события",
        onSelect: openCalendarModal,
      },
      {
        id: "act:tasks-notes",
        category: "action",
        title: "Задачи и локальные заметки",
        subtitle: "Поручения по письмам, сроки и цветные заметки",
        keywords: "tasks notes todo задачи заметки чеклист",
        onSelect: openTasksNotesModal,
      },
      {
        id: "act:quick-actions",
        category: "action",
        title: "Быстрые действия (Макросы)",
        subtitle: "Настройка цепочек действий Ctrl+Shift+[1-9]",
        keywords: "quick actions macros hotkeys макросы быстрые действия",
        onSelect: openQuickActionsModal,
      },
      {
        id: "act:rules",
        category: "action",
        title: "Правила фильтрации",
        subtitle: "Настроить автоматическую сортировку писем",
        keywords: "rules filters фильтры правила",
        onSelect: openRulesModal,
      },
      {
        id: "act:templates",
        category: "action",
        title: "Шаблоны, подписи и бэкап БД",
        subtitle: "Быстрые ответы, подписи аккаунтов, VACUUM INTO",
        keywords: "templates signatures backup шаблоны подписи бэкап",
        onSelect: openTemplatesModal,
      },
      {
        id: "act:notifications",
        category: "action",
        title: "Синхронизация и уведомления",
        subtitle: "Тихие часы, звук и защита от шторма",
        keywords: "notifications dnd quiet уведомления",
        onSelect: openNotificationsModal,
      },
      {
        id: "act:threads",
        category: "action",
        title: threadMode ? "Отключить группировку в треды" : "Включить группировку в треды",
        keywords: "threads conversation треды цепочки",
        onSelect: toggleThreadMode,
      },
      {
        id: "act:add-account",
        category: "action",
        title: "Добавить почтовый аккаунт",
        subtitle: "Подключить новый ящик IMAP/SMTP",
        keywords: "account imap smtp аккаунт ящик",
        onSelect: () => openAccountModal(null),
      },
    ];

    if (activeAccountId) {
      items.push({
        id: "act:sync",
        category: "action",
        title: "Синхронизировать текущий аккаунт",
        keywords: "sync refresh обновить синхронизация",
        onSelect: () => syncNowMut.mutate(activeAccountId),
      });
    }

    for (const acc of accounts) {
      items.push({
        id: `acc:${acc.id}`,
        category: "account",
        title: acc.display_name || acc.email,
        subtitle: acc.email,
        keywords: "account switch аккаунт",
        onSelect: () => setActiveAccount(acc.id),
      });
    }

    for (const fld of folders) {
      items.push({
        id: `fld:${fld.id}`,
        category: "folder",
        title: fld.name,
        subtitle:
          fld.unread_count > 0
            ? `Непрочитанных: ${fld.unread_count}`
            : undefined,
        keywords: `folder ${fld.folder_type} ${fld.remote_name} папка`,
        onSelect: () => {
          setSearchQuery("");
          setActiveFolder(fld.id);
        },
      });
    }

    for (const ss of savedSearchesQuery.data ?? []) {
      items.push({
        id: `ss:${ss.id}`,
        category: "smart_folder",
        title: ss.name,
        subtitle: ss.query,
        keywords: "saved search smart folder умная папка поиск",
        onSelect: () => setSearchQuery(ss.query),
      });
    }

    for (const tag of tagsQuery.data ?? []) {
      items.push({
        id: `tag:${tag.id}`,
        category: "tag",
        title: `Метка: ${tag.name}`,
        subtitle: `Писем: ${tag.message_count}`,
        keywords: `tag label метка ${tag.name}`,
        onSelect: () => setSearchQuery(formatTagSearchToken(tag.name)),
      });
    }

    return items;
  }, [
    accounts,
    activeAccountId,
    folders,
    handleOpenNewCompose,
    openAccountModal,
    openAttachmentsModal,
    openCalendarModal,
    openContactsModal,
    openNotificationsModal,
    openQuickActionsModal,
    openRulesModal,
    openTasksNotesModal,
    openTemplatesModal,
    savedSearchesQuery.data,
    setActiveAccount,
    setActiveFolder,
    setSearchQuery,
    syncNowMut,
    tagsQuery.data,
    threadMode,
    toggleThreadMode,
  ]);

  return (
    <div className="flex h-screen w-screen flex-col overflow-hidden bg-slate-950 text-slate-100">
      {!tauriReady && (
        <div
          role="status"
          className="border-b border-amber-500/30 bg-amber-950/60 px-4 py-1.5 text-center text-xs text-amber-200"
        >
          Режим предпросмотра в браузере: команды Tauri активны при запуске через{" "}
          <code className="font-mono">npm run tauri dev</code>.
        </div>
      )}

      {/* Three-Column Resizable Workspace */}
      <div className="flex min-h-0 flex-1 overflow-hidden">
        {!readerId && <>
        {/* Column 1: Accounts, Folders, Smart Folders & Tags */}
        <SidebarPane
          width={layout.sidebar}
          accounts={accounts}
          activeAccountId={activeAccountId}
          folders={folders}
          activeFolderId={activeView?.id ?? activeFolderId}
          savedSearches={savedSearchesQuery.data ?? []}
          tags={tagsQuery.data ?? []}
          activeSearchQuery={searchQuery}
          syncProgress={activeSyncProgress?.stage === "completed" || activeSyncProgress?.stage === "failed"
            ? undefined : activeSyncProgress}
          syncStatus={syncStatusQuery.data}
          isSyncing={syncNowMut.isPending && syncNowMut.variables === activeAccountId}
          isProcessingQueue={processQueueMut.isPending && processQueueMut.variables === activeAccountId}
          isSending={sendEmailMut.isPending}
          onSelectAccount={setActiveAccount}
          onDropMessages={(raw, folderId) => {
            const target = folders.find(folder => folder.id === folderId);
            if (!target || bulkActionMut.isPending) return;
            const ids = droppedIds(raw, listItems.map(item => item.representative), target.memberIds);
            if (ids.length) bulkActionMut.mutate({ ids, action: { type: "move_to_folder", target_folder_id: target.id } });
          }}
          onSelectFolder={(folderId) => {
            setSearchQuery("");
            setActiveFolder(folderId);
          }}
          onToggleFolderFavorite={(folderId, isFavorite) =>
            toggleFavoriteMut.mutate({ folderId, isFavorite })
          }
          onReorderFolders={(orderedIds) => {
            if (activeAccountId) {
              reorderFoldersMut.mutate({ accountId: activeAccountId, orderedIds });
            }
          }}
          onSelectSavedSearch={(q) => setSearchQuery(q)}
          onDeleteSavedSearch={(id) => deleteSavedSearchMut.mutate(id)}
          onSelectTag={(tagName) => setSearchQuery(formatTagSearchToken(tagName))}
          onCreateTag={(name, color) => createTagMut.mutate({ name, color })}
          onDeleteTag={(id) => deleteTagMut.mutate(id)}
          onOpenCompose={handleOpenNewCompose}
          onOpenAddAccount={() => openAccountModal(null)}
          onEditAccount={(acc) => openAccountModal(acc)}
          onOpenRules={openRulesModal}
          onOpenNotifications={openNotificationsModal}
          onOpenTemplates={openTemplatesModal}
          onOpenSignatures={() => openSignatures()}
          onOpenAttachments={openAttachmentsModal}
          onOpenCommandPalette={openCommandPalette}
          onOpenContacts={openContactsModal}
          onOpenCalendar={openCalendarModal}
          onOpenTasksNotes={openTasksNotesModal}
          onSyncNow={() => {
            if (activeAccountId) syncNowMut.mutate(activeAccountId);
          }}
          onProcessQueue={() => {
            if (activeAccountId) processQueueMut.mutate(activeAccountId);
          }}
        />

        {/* Split Handle 1 */}
        <div {...layout.separator("sidebar")} />

        {/* Column 2: Search + Virtualized Message List */}
        <section
          style={{ width: layout.list }}
          aria-label="Поиск и список писем"
          className="flex h-full shrink-0 flex-col border-r border-slate-800 bg-slate-950"
        >
          <SearchToolbar
            inputRef={searchInputRef}
            query={searchQuery}
            quickFilter={quickFilter}
            threadMode={threadMode}
            recentSearches={recentSearches}
            frequentContacts={contactSuggestionsQuery.data ?? []}
            tags={tagsQuery.data ?? []}
            onQueryChange={setSearchQuery}
            onCommitSearch={handleCommitSearch}
            onFilterChange={setQuickFilter}
            onToggleThreads={toggleThreadMode}
            onSaveSearch={(name, q) =>
              createSavedSearchMut.mutate({ name, query: q })
            }
          />
          <MessageListPane
            listRef={messageListRef}
            onPopOut={popOut}
            key={JSON.stringify([activeFolderId, debouncedQuery, quickFilter, threadMode])}
            folderName={activeView?.name ?? "Почта"}
            items={listItems}
            selectedMessageId={selectedRowId}
            selectedMessageIds={selectedMessageIds}
            selectionAnchorId={selectionAnchorId}
            folders={folders}
            tags={tagsQuery.data ?? []}
            highlightTerms={highlightTerms}
            totalCount={listQuery.data?.length ?? 0}
            query={debouncedQuery}
            error={listQuery.error ? formatCommandError(listQuery.error) : null}
            onRetry={() => void listQuery.refetch()}
            isLoading={listQuery.isLoading}
            onSelectMessage={handleSelectMessage}
            onChangeSelection={setSelectedMessageIds}
            onClearSelection={clearSelectedMessages}
            onBulkAction={(ids, action) => {
              if (
                (action.type === "mark_read" || action.type === "mark_unread") &&
                selectedMessageId &&
                ids.includes(selectedMessageId)
              ) {
                if (autoReadTimer.current) {
                  clearTimeout(autoReadTimer.current);
                  autoReadTimer.current = null;
                }
                openedMessage.current = selectedMessageId;
              }
              bulkActionMut.mutate({ ids, action });
            }}
            onToggleRead={handleToggleRead}
            onToggleFlag={(id, isFlagged) =>
              toggleFlagMut.mutate({ id, isFlagged })
            }
            onTogglePin={(id, isPinned) =>
              togglePinMut.mutate({ id, isPinned })
            }
          />
        </section>

        {/* Split Handle 2 */}
        <div {...layout.separator("list")} />

        </>}
        {/* Column 3: Composer OR Reading Pane */}
        {composer && senderAccount ? (
          <Suspense
            fallback={
              <main className="flex flex-1 items-center justify-center bg-slate-950 text-xs text-slate-400">
                Загрузка редактора...
              </main>
            }
          >
            <ComposerPane
              key={composerSession}
              readRequested={Boolean(readAfterSave)}
              onCancelRead={cancelReadAfterSave}
              account={senderAccount}
              smimeCertificates={smimeCertsQuery.data ?? []}
              draft={composer}
              templates={activeTemplates}
              signatures={activeSignatures}
              contactSuggestions={contactSuggestionsQuery.data ?? []}
              isSending={sendEmailMut.isPending}
              pastePlainText={notificationSettingsQuery.data?.paste_plain_text ?? false}
              hasBlockingOverlay={hasBlockingOverlay}
              onUpdateDraft={updateComposer}
              onSaveDraft={handleSaveDraft}
              onDiscardDraft={(accountId, draftId) => discardDraft.mutateAsync({ accountId, draftId })}
              onSend={async (req) => {
                try {
                  await sendEmailMut.mutateAsync(req);
                } finally {
                  // Release the mutation's copy of large attachment references.
                  sendEmailMut.reset();
                }
              }}
              onOpenTemplatesManager={openTemplatesModal}
              onOpenSignaturesManager={openSignatures}
              onClose={handleCloseComposer}
            />
          </Suspense>
        ) : readerId && detailQuery.isError && !selectedDetail ? (
          <main className="flex flex-1 flex-col items-center justify-center gap-3 text-sm text-slate-300">
            {removed ? "Письмо удалено или больше недоступно" : formatCommandError(detailQuery.error)}
            <button type="button" className="text-blue-300" onClick={() => void detailQuery.refetch()}>Проверить ещё раз</button>
          </main>
        ) : (
          <ReadingPane
            onCreateFilter={spam => {
              if (!selectedDetail) return;
              setRuleSeed({ sender: selectedSenderEmail, subject: selectedDetail.header.subject, spam });
              openRulesModal();
            }}
            decoding={redecodeMut.isPending}
            onDecode={(id, charset) => redecodeMut.mutate({ id, charset })}
            onPopOut={readerId ? undefined : popOut}
            onEscape={readerId && !hasBlockingOverlay ? closeDetachedReader : undefined}
            detail={selectedDetail}
            isLoading={Boolean(selectedMessageId) && detailQuery.isLoading}
            folders={folders}
            allTags={tagsQuery.data ?? []}
            messageTags={isCurrentDetail ? (messageTagsQuery.data ?? []) : []}
            quickActions={quickActionsQuery.data ?? []}
            highlightTerms={highlightTerms}
            threadMessages={threadQuery.data ?? []}
            threadMode={threadMode}
            scopedFolderIds={isSearchActive ? undefined : memberIds}
            threadExpanded={threadExpanded}
            onToggleThreadExpanded={toggleThreadExpanded}
            icsInvites={isCurrentDetail ? (messageIcsQuery.data ?? []) : []}
            cryptoStatus={isCurrentDetail ? (messageCryptoQuery.data ?? null) : null}
            senderHistory={senderHistoryQuery.data ?? null}
            senderHistoryLoading={senderHistoryQuery.isLoading}
            showSenderHistory={showSenderHistory}
            isThreadWatched={Boolean(
              selectedDetail?.header.thread_id &&
                (watchedThreadsQuery.data ?? []).some(
                  (w) => w.thread_id === selectedDetail.header.thread_id,
                ),
            )}
            allowExternalImages={allowExternalImages}
            account={selectedDetail ? accounts.find(a => a.id === selectedDetail.header.account_id) ?? null : null}
            onToggleWatchThread={(accountId, threadId, subject, watched) =>
              toggleWatchThreadMut.mutate({
                accountId,
                threadId,
                subject,
                watched,
              })
            }
            onToggleSenderHistory={() => setShowSenderHistory((v) => !v)}
            onSelectMessage={handleSelectMessage}
            onDownloadHistoryAttachment={(item) =>
              void handleDownloadAttachment(item)
            }
            onRespondIcsInvite={(messageId, rsvp) =>
              importIcsMut.mutate({ sourceMessageId: messageId, rsvp })
            }
            onCreateTaskFromEmail={(detail) => {
              saveTaskMut.mutate({
                account_id: detail.header.account_id,
                title: detail.header.subject || "Задача по письму",
                description: `От: ${detail.header.from_addr}\n${detail.header.snippet}`.trim(),
                priority: "normal",
                source_message_id: detail.header.id,
              });
            }}
            onRunQuickAction={(actionId, messageId) =>
              runQuickActionMut.mutate({ actionId, messageIds: [messageId] })
            }
            onOpenQuickActionsManager={openQuickActionsModal}
            isDraftMessage={isDraftMessage}
            onEditDraft={handleEditDraft}
            onMailto={(href, accountId) => {
              const problem = handleMailto(href, accountId);
              if (problem) showToast("error", problem);
            }}
            onReply={handleReply}
            onForward={handleForward}
            onToggleRead={handleToggleRead}
            onToggleFlag={(id, isFlagged) =>
              toggleFlagMut.mutate({ id, isFlagged })
            }
            onTogglePin={(id, isPinned) =>
              togglePinMut.mutate({ id, isPinned })
            }
            onSnooze={(id, until) => snoozeMut.mutate({ id, until })}
            onMoveMessage={(id, folderId) => moveMut.mutate({ id, folderId })}
            onDeleteMessage={(id, permanent) =>
              deleteMut.mutate({ id, permanent })
            }
            onAddTag={(messageId, tagName, color) =>
              addMessageTagMut.mutate({ messageId, tagName, color })
            }
            onRemoveTag={(messageId, tagId) =>
              removeMessageTagMut.mutate({ messageId, tagId })
            }
            onOpenAttachment={handleOpenAttachment}
            onSaveAttachment={handleDownloadAttachment}
            onExportEml={(id) => void handleExportEml(id)}
            onAllowImagesForMessage={allowImagesForMessage}
            onAllowImagesForSender={allowImagesForSender}
          />
        )}
      </div>

      <Suspense fallback={null}>
        {/* Add / Edit Account Modal */}
        {previewFile && (
          <AttachmentPreview key={previewFile.id} file={previewFile} initialError={previewError}
            onClose={() => setPreviewFile(null)}
            onMailto={href => {
              const accountId = "account_id" in previewFile ? previewFile.account_id
                : selectedDetail?.header.id === previewFile.message_id ? selectedDetail.header.account_id : undefined;
              const problem = handleMailto(href, accountId);
              if (!problem && attachmentsModalOpen) closeAttachmentsModal();
              return problem;
            }}
          />
        )}
        {accountModalOpen && (
          <AccountModal
            open={accountModalOpen}
            editingAccount={editingAccount}
            isSubmitting={
              createAccountMut.isPending ||
              updateAccountMut.isPending ||
              deleteAccountMut.isPending
            }
            onCreate={async (req) => {
              await createAccountMut.mutateAsync(req);
            }}
            onUpdate={async (req) => {
              await updateAccountMut.mutateAsync(req);
            }}
            onDelete={async (id) => {
              await deleteAccountMut.mutateAsync(id);
            }}
            onClose={closeAccountModal}
            onRestore={file => {
              setRestoreFile(file);
              openNotificationsModal();
            }}
          />
        )}

        {/* Mail Rules Engine Modal (SPEC.md §8) */}
        {rulesModalOpen && (
          <RulesModal
            seed={ruleSeed}
            open={rulesModalOpen}
            accounts={accounts}
            activeAccountId={activeAccountId}
            activeFolderId={activeFolderId}
            folders={folders}
            rules={rulesQuery.data ?? []}
            isBusy={
              createRuleMut.isPending ||
              updateRuleMut.isPending ||
              deleteRuleMut.isPending ||
              runRulesMut.isPending
            }
            onCreateRule={async (req) => {
              await createRuleMut.mutateAsync(req);
            }}
            onUpdateRule={async (id, req) => {
              await updateRuleMut.mutateAsync({ id, req });
            }}
            onDeleteRule={async (id) => {
              await deleteRuleMut.mutateAsync(id);
            }}
            onRunRules={(req) => runRulesMut.mutateAsync(req)}
            onClose={() => { setRuleSeed(null); closeRulesModal(); }}
          />
        )}

        {/* Notification Preferences Modal (SPEC.md §10) */}
        {notificationsModalOpen && (
          <NotificationSettingsModal
            open={notificationsModalOpen}
            initialArchive={restoreFile}
            settings={notificationSettingsQuery.data ?? null}
            isSaving={saveNotifMut.isPending}
            onSave={async (settings) => {
              await saveNotifMut.mutateAsync(settings);
            }}
            onClose={() => {
              setRestoreFile(null);
              closeNotificationsModal();
            }}
          />
        )}

        {/* Reply Templates, Signatures, Backup & .eml Import Modal (SPEC.md §11 & §12) */}
        {templatesModalOpen && (
          <TemplatesSignaturesModal
            initialTab={signatureDialog ? "signatures" : "templates"}
            insertOnSave={!!signatureDialog?.insert}
            open={templatesModalOpen}
            accounts={accounts}
            activeAccountId={senderId}
            activeFolderId={activeFolderId}
            templates={templatesQuery.data ?? []}
            signatures={signaturesQuery.data ?? []}
            isBusy={
              saveTemplateMut.isPending ||
              deleteTemplateMut.isPending ||
              saveSignatureMut.isPending ||
              deleteSignatureMut.isPending ||
              backupDbMut.isPending ||
              importEmlMut.isPending
            }
            onSaveTemplate={async (req) => {
              await saveTemplateMut.mutateAsync(req);
            }}
            onDeleteTemplate={async (id) => {
              await deleteTemplateMut.mutateAsync(id);
            }}
            onSaveSignature={async (req) => {
              const saved = await saveSignatureMut.mutateAsync(req);
              if (signatureDialog?.insert && saved.account_id === senderId) {
                signatureDialog.insert(saved);
                closeTemplates();
              }
            }}
            onDeleteSignature={async (id) => {
              await deleteSignatureMut.mutateAsync(id);
            }}
            onBackupDatabase={(dest) => backupDbMut.mutateAsync(dest)}
            onImportEml={async (rawBytes) => {
              await importEmlMut.mutateAsync(rawBytes);
            }}
            onClose={closeTemplates}
          />
        )}

        {/* Command Palette (Ctrl+K, SPEC.md §12) */}
        {commandPaletteOpen && (
          <CommandPaletteModal
            open={commandPaletteOpen}
            items={commandPaletteItems}
            onClose={closeCommandPalette}
          />
        )}

        {/* All Attachments View (SPEC.md §12) */}
        {attachmentsModalOpen && (
          <AllAttachmentsModal
            open={attachmentsModalOpen}
            accounts={accounts}
            activeAccountId={activeAccountId}
            onDownloadAttachment={(item) => void handleDownloadAttachment(item)}
            onOpenAttachment={handleOpenAttachment}
            onJumpToMessage={handleJumpToAttachmentMessage}
            onClose={closeAttachmentsModal}
          />
        )}

        {/* Local Contacts & Autocomplete Manager (SPEC.md §5 Stage 4 & §11 vCard) */}
        {contactsModalOpen && (
          <ContactsModal
            open={contactsModalOpen}
            contacts={contactsQuery.data ?? []}
            isBusy={
              saveContactMut.isPending ||
              deleteContactMut.isPending ||
              importContactsMut.isPending ||
              importVcardsMut.isPending
            }
            onSaveContact={async (req) => {
              await saveContactMut.mutateAsync(req);
            }}
            onDeleteContact={async (id) => {
              await deleteContactMut.mutateAsync(id);
            }}
            onImportFromHistory={() => importContactsMut.mutateAsync()}
            onImportVcf={(vcf) => importVcardsMut.mutateAsync(vcf)}
            onExportVcf={handleExportVcards}
            onComposeTo={(formattedAddress) => {
              if (composer) {
                updateComposer({ to: [composer.to, formattedAddress].filter(Boolean).join("; ") });
                closeContactsModal();
                return;
              }
              if (!activeAccount) {
                openAccountModal(null);
                return;
              }
              const defaultSig = resolveDefaultSignature(activeSignatures, "new");
              openComposer({
                mode: "new",
                accountId: activeAccount.id,
                draftId: null,
                to: formattedAddress,
                cc: "",
                bcc: "",
                subject: "",
                html: applySignatureToDraftHtml("<p></p>", defaultSig),
                inReplyTo: null,
                references: null,
              });
            }}
            onClose={closeContactsModal}
          />
        )}

        {/* Calendar & RFC 5545 .ics Invitations Modal (SPEC.md §5 Stage 4) */}
        {calendarModalOpen && (
          <CalendarModal
            open={calendarModalOpen}
            activeAccountId={activeAccountId}
            events={calendarEventsQuery.data ?? []}
            isBusy={
              saveCalendarMut.isPending ||
              setRsvpMut.isPending ||
              deleteCalendarMut.isPending ||
              importIcsMut.isPending
            }
            onSaveEvent={async (req) => {
              await saveCalendarMut.mutateAsync(req);
            }}
            onSetRsvp={async (id, rsvp) => {
              await setRsvpMut.mutateAsync({ id, rsvp });
            }}
            onDeleteEvent={async (id) => {
              await deleteCalendarMut.mutateAsync(id);
            }}
            onImportIcsText={async (icsText) => {
              await importIcsMut.mutateAsync({ icsText, rsvp: "accepted" });
            }}
            onExportIcs={handleExportCalendarIcs}
            onClose={closeCalendarModal}
          />
        )}

        {/* Local Tasks & Notes Modal (SPEC.md §12) */}
        {tasksNotesModalOpen && (
          <TasksNotesModal
            open={tasksNotesModalOpen}
            activeAccountId={activeAccountId}
            tasks={tasksQuery.data ?? []}
            notes={notesQuery.data ?? []}
            isBusy={
              saveTaskMut.isPending ||
              setTaskStatusMut.isPending ||
              deleteTaskMut.isPending ||
              saveNoteMut.isPending ||
              deleteNoteMut.isPending
            }
            onSaveTask={async (req) => {
              await saveTaskMut.mutateAsync(req);
            }}
            onSetTaskStatus={async (id, status) => {
              await setTaskStatusMut.mutateAsync({ id, status });
            }}
            onDeleteTask={async (id) => {
              await deleteTaskMut.mutateAsync(id);
            }}
            onJumpToMessage={(messageId) => {
              handleSelectMessage(messageId);
            }}
            onSaveNote={async (req) => {
              await saveNoteMut.mutateAsync(req);
            }}
            onDeleteNote={async (id) => {
              await deleteNoteMut.mutateAsync(id);
            }}
            onClose={closeTasksNotesModal}
          />
        )}

        {/* Quick Actions Macros Modal (SPEC.md §12) */}
        {quickActionsModalOpen && (
          <QuickActionsModal
            open={quickActionsModalOpen}
            activeAccountId={activeAccountId}
            folders={folders}
            actions={quickActionsQuery.data ?? []}
            isBusy={saveQuickActionMut.isPending || deleteQuickActionMut.isPending}
            onSaveAction={async (req) => {
              await saveQuickActionMut.mutateAsync(req);
            }}
            onDeleteAction={async (id) => {
              await deleteQuickActionMut.mutateAsync(id);
            }}
            onClose={closeQuickActionsModal}
          />
        )}
      </Suspense>

      {/* Undo Send Countdown Toast (SPEC.md §11) */}
      {pendingUndoSend && undoSecondsLeft > 0 && (
        <div
          role="status"
          aria-live="assertive"
          className="fixed bottom-4 left-1/2 z-50 flex -translate-x-1/2 items-center gap-3 rounded-lg border border-blue-500/40 bg-slate-900/95 px-4 py-2.5 text-xs text-slate-100 shadow-2xl"
        >
          <span>Отправка письма через {undoSecondsLeft} с...</span>
          <button
            type="button"
            disabled={cancelSendMut.isPending}
            onClick={() => cancelSendMut.mutate(pendingUndoSend, { onSettled: () => cancelSendMut.reset() })}
            className="rounded-md bg-blue-600 px-2.5 py-1 font-medium text-white transition hover:bg-blue-500 disabled:opacity-50"
          >
            Отменить отправку
          </button>
        </div>
      )}

      {/* Live Toast Notification */}
      {toast && (
        <div
          role="status"
          aria-live="polite"
          className={`fixed right-4 bottom-4 z-50 flex items-center gap-2 rounded-lg border px-3.5 py-2.5 text-xs font-medium shadow-xl ${
            toast.kind === "error"
              ? "border-rose-500/40 bg-rose-950/95 text-rose-100"
              : toast.kind === "success"
                ? "border-emerald-500/40 bg-emerald-950/95 text-emerald-100"
                : "border-slate-700 bg-slate-900/95 text-slate-100"
          }`}
        >
          <span>{toast.text}</span>
          <button
            type="button"
            onClick={clearToast}
            aria-label="Скрыть уведомление"
            className="rounded p-0.5 text-current opacity-70 hover:opacity-100"
          >
            <X className="h-3.5 w-3.5" aria-hidden="true" />
          </button>
        </div>
      )}
    </div>
  );
}

function escapeHtml(text: string): string {
  return text
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
}

function playNotificationChime() {
  try {
    const AudioCtx =
      window.AudioContext ||
      (window as unknown as { webkitAudioContext?: typeof AudioContext })
        .webkitAudioContext;
    if (!AudioCtx) return;
    const ctx = new AudioCtx();
    const osc = ctx.createOscillator();
    const gain = ctx.createGain();
    osc.type = "sine";
    osc.frequency.setValueAtTime(880, ctx.currentTime);
    osc.frequency.exponentialRampToValueAtTime(660, ctx.currentTime + 0.14);
    gain.gain.setValueAtTime(0.08, ctx.currentTime);
    gain.gain.exponentialRampToValueAtTime(0.001, ctx.currentTime + 0.16);
    osc.connect(gain);
    gain.connect(ctx.destination);
    osc.start();
    osc.stop(ctx.currentTime + 0.17);
  } catch {
    // Ignore audio context autoplay restrictions in headless/background states.
  }
}

export default App;
