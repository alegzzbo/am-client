import { create } from "zustand";

import type {
  Account,
  ComposerDraft,
  QuickFilter,
  SyncProgressEvent,
} from "../types/mail";

export const THREAD_MODE_STORAGE_KEY = "am-client:thread-mode";
export const THREAD_EXPANDED_STORAGE_KEY = "am-client:thread-expanded";

function readStoredBool(key: string, fallback: boolean): boolean {
  try {
    const raw = localStorage.getItem(key);
    if (raw === "true") return true;
    if (raw === "false") return false;
  } catch {
    // Ignore when localStorage is unavailable (e.g. Node test runner).
  }
  return fallback;
}

function writeStoredBool(key: string, value: boolean): void {
  try {
    localStorage.setItem(key, value ? "true" : "false");
  } catch {
    // Ignore storage write errors.
  }
}

export interface ToastNotice {
  id: string;
  kind: "info" | "success" | "error";
  text: string;
}

export interface PendingUndoSend {
  queueItemId: string;
  draft: ComposerDraft;
  expiresAtMs: number;
}

interface MailUiState {
  activeAccountId: string | null;
  activeFolderId: string | null;
  selectedMessageId: string | null;
  selectedMessageIds: string[];
  selectionAnchorId: string | null;

  searchQuery: string;
  quickFilter: QuickFilter;
  threadMode: boolean;
  threadExpanded: boolean;

  composer: ComposerDraft | null;
  readAfterSave: string | null;
  cancelledDrafts: ComposerDraft[];
  composerSession: number;
  accountModalOpen: boolean;
  editingAccount: Account | null;
  rulesModalOpen: boolean;
  notificationsModalOpen: boolean;
  templatesModalOpen: boolean;
  commandPaletteOpen: boolean;
  attachmentsModalOpen: boolean;
  contactsModalOpen: boolean;
  calendarModalOpen: boolean;
  tasksNotesModalOpen: boolean;
  quickActionsModalOpen: boolean;

  allowedImageMessageIds: Record<string, true>;
  allowedImageSenders: Record<string, true>;

  syncProgressByAccount: Record<string, SyncProgressEvent>;
  toast: ToastNotice | null;
  pendingUndoSend: PendingUndoSend | null;

  setActiveAccount: (accountId: string | null) => void;
  setActiveFolder: (folderId: string | null) => void;
  setSelectedMessage: (messageId: string | null) => void;
  setSelectedMessageIds: (ids: string[], anchorId?: string | null) => void;
  clearSelectedMessages: () => void;
  setSearchQuery: (query: string) => void;
  setQuickFilter: (filter: QuickFilter) => void;
  setThreadMode: (enabled: boolean) => void;
  toggleThreadMode: () => void;
  setThreadExpanded: (expanded: boolean) => void;
  toggleThreadExpanded: () => void;

  openComposer: (draft: ComposerDraft) => void;
  openForReading: (messageId: string) => void;
  cancelReadAfterSave: () => void;
  restoreCancelledDraft: (draft: ComposerDraft) => void;
  updateComposer: (patch: Partial<ComposerDraft>) => void;
  closeComposer: () => void;

  openAccountModal: (account?: Account | null) => void;
  closeAccountModal: () => void;
  openRulesModal: () => void;
  closeRulesModal: () => void;
  openNotificationsModal: () => void;
  closeNotificationsModal: () => void;
  openTemplatesModal: () => void;
  closeTemplatesModal: () => void;
  openCommandPalette: () => void;
  closeCommandPalette: () => void;
  openAttachmentsModal: () => void;
  closeAttachmentsModal: () => void;
  openContactsModal: () => void;
  closeContactsModal: () => void;
  openCalendarModal: () => void;
  closeCalendarModal: () => void;
  openTasksNotesModal: () => void;
  closeTasksNotesModal: () => void;
  openQuickActionsModal: () => void;
  closeQuickActionsModal: () => void;

  allowImagesForMessage: (messageId: string) => void;
  allowImagesForSender: (senderEmail: string) => void;

  setSyncProgress: (event: SyncProgressEvent) => void;
  showToast: (kind: ToastNotice["kind"], text: string) => void;
  clearToast: () => void;
  setPendingUndoSend: (pending: PendingUndoSend | null) => void;
}

export const useMailStore = create<MailUiState>((set) => ({
  activeAccountId: null,
  activeFolderId: null,
  selectedMessageId: null,
  selectedMessageIds: [],
  selectionAnchorId: null,

  searchQuery: "",
  quickFilter: "all",
  threadMode: readStoredBool(THREAD_MODE_STORAGE_KEY, true),
  threadExpanded: readStoredBool(THREAD_EXPANDED_STORAGE_KEY, false),

  composer: null,
  readAfterSave: null,
  cancelledDrafts: [],
  composerSession: 0,
  accountModalOpen: false,
  editingAccount: null,
  rulesModalOpen: false,
  notificationsModalOpen: false,
  templatesModalOpen: false,
  commandPaletteOpen: false,
  attachmentsModalOpen: false,
  contactsModalOpen: false,
  calendarModalOpen: false,
  tasksNotesModalOpen: false,
  quickActionsModalOpen: false,

  allowedImageMessageIds: {},
  allowedImageSenders: {},

  syncProgressByAccount: {},
  toast: null,
  pendingUndoSend: null,

  setActiveAccount: (accountId) =>
    set({
      activeAccountId: accountId,
      readAfterSave: null,
      activeFolderId: null,
      selectedMessageId: null,
      selectedMessageIds: [],
      selectionAnchorId: null,
    }),

  setActiveFolder: (folderId) =>
    set({
      activeFolderId: folderId,
      readAfterSave: null,
      selectedMessageId: null,
      selectedMessageIds: [],
      selectionAnchorId: null,
    }),

  setSelectedMessage: (messageId) =>
    set({ selectedMessageId: messageId, selectionAnchorId: messageId }),

  setSelectedMessageIds: (ids, anchorId) =>
    set((state) => ({
      selectedMessageIds: ids,
      selectionAnchorId:
        anchorId !== undefined ? anchorId : state.selectionAnchorId,
    })),

  clearSelectedMessages: () =>
    set({ selectedMessageIds: [], selectionAnchorId: null }),

  setSearchQuery: (searchQuery) => set({ searchQuery }),

  setQuickFilter: (quickFilter) => set({ quickFilter }),

  setThreadMode: (enabled) => {
    writeStoredBool(THREAD_MODE_STORAGE_KEY, enabled);
    set({ threadMode: enabled });
  },

  toggleThreadMode: () =>
    set((state) => {
      const next = !state.threadMode;
      writeStoredBool(THREAD_MODE_STORAGE_KEY, next);
      return { threadMode: next };
    }),

  setThreadExpanded: (expanded) => {
    writeStoredBool(THREAD_EXPANDED_STORAGE_KEY, expanded);
    set({ threadExpanded: expanded });
  },

  toggleThreadExpanded: () =>
    set((state) => {
      const next = !state.threadExpanded;
      writeStoredBool(THREAD_EXPANDED_STORAGE_KEY, next);
      return { threadExpanded: next };
    }),

  openComposer: (composer) => set((state) => ({
    composer, readAfterSave: null, composerSession: state.composerSession + 1,
  })),

  // Don't select (and mark read) a hidden message until the editor saves successfully.
  openForReading: (messageId) => set((state) => state.composer
    ? { readAfterSave: messageId }
    : { selectedMessageId: messageId, selectionAnchorId: messageId }),

  cancelReadAfterSave: () => set({ readAfterSave: null }),

  updateComposer: (patch) =>
    set((state) => ({
      composer: state.composer ? { ...state.composer, ...patch } : null,
    })),

  restoreCancelledDraft: (draft) => set((state) => state.composer
    ? { cancelledDrafts: [...state.cancelledDrafts, draft] }
    : { composer: draft, composerSession: state.composerSession + 1 }),

  closeComposer: () => set((state) => {
    const [next, ...rest] = state.cancelledDrafts;
    if (next) {
      return { composer: next, cancelledDrafts: rest, composerSession: state.composerSession + 1, readAfterSave: null };
    }
    const id = state.readAfterSave;
    return id
      ? { composer: null, readAfterSave: null, selectedMessageId: id, selectionAnchorId: id }
      : { composer: null };
  }),

  openAccountModal: (account = null) =>
    set({ accountModalOpen: true, editingAccount: account ?? null }),

  closeAccountModal: () =>
    set({ accountModalOpen: false, editingAccount: null }),

  openRulesModal: () => set({ rulesModalOpen: true }),

  closeRulesModal: () => set({ rulesModalOpen: false }),

  openNotificationsModal: () => set({ notificationsModalOpen: true }),

  closeNotificationsModal: () => set({ notificationsModalOpen: false }),

  openTemplatesModal: () => set({ templatesModalOpen: true }),

  closeTemplatesModal: () => set({ templatesModalOpen: false }),

  openCommandPalette: () => set({ commandPaletteOpen: true }),

  closeCommandPalette: () => set({ commandPaletteOpen: false }),

  openAttachmentsModal: () => set({ attachmentsModalOpen: true }),

  closeAttachmentsModal: () => set({ attachmentsModalOpen: false }),

  openContactsModal: () => set({ contactsModalOpen: true }),

  closeContactsModal: () => set({ contactsModalOpen: false }),

  openCalendarModal: () => set({ calendarModalOpen: true }),

  closeCalendarModal: () => set({ calendarModalOpen: false }),

  openTasksNotesModal: () => set({ tasksNotesModalOpen: true }),

  closeTasksNotesModal: () => set({ tasksNotesModalOpen: false }),

  openQuickActionsModal: () => set({ quickActionsModalOpen: true }),

  closeQuickActionsModal: () => set({ quickActionsModalOpen: false }),

  allowImagesForMessage: (messageId) =>
    set((state) => ({
      allowedImageMessageIds: {
        ...state.allowedImageMessageIds,
        [messageId]: true,
      },
    })),

  allowImagesForSender: (senderEmail) =>
    set((state) => ({
      allowedImageSenders: {
        ...state.allowedImageSenders,
        [senderEmail.toLowerCase()]: true,
      },
    })),

  setSyncProgress: (event) =>
    set((state) => ({
      syncProgressByAccount: {
        ...state.syncProgressByAccount,
        [event.account_id]: event,
      },
    })),

  showToast: (kind, text) =>
    set({
      toast: { id: `${Date.now()}-${Math.random()}`, kind, text },
    }),

  clearToast: () => set({ toast: null }),

  setPendingUndoSend: (pendingUndoSend) => set({ pendingUndoSend }),
}));
