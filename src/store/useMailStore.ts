import { create } from "zustand";

import type {
  Account,
  ComposerDraft,
  QuickFilter,
  SyncProgressEvent,
} from "../types/mail";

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

  sidebarWidth: number;
  listWidth: number;

  composer: ComposerDraft | null;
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
  toggleThreadMode: () => void;

  setSidebarWidth: (width: number) => void;
  setListWidth: (width: number) => void;

  openComposer: (draft: ComposerDraft) => void;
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
  threadMode: true,

  sidebarWidth: 248,
  listWidth: 370,

  composer: null,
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
      activeFolderId: null,
      selectedMessageId: null,
      selectedMessageIds: [],
      selectionAnchorId: null,
    }),

  setActiveFolder: (folderId) =>
    set({
      activeFolderId: folderId,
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

  toggleThreadMode: () => set((state) => ({ threadMode: !state.threadMode })),

  setSidebarWidth: (width) =>
    set({ sidebarWidth: Math.min(400, Math.max(180, Math.round(width))) }),

  setListWidth: (width) =>
    set({ listWidth: Math.min(620, Math.max(260, Math.round(width))) }),

  openComposer: (composer) => set((state) => ({
    composer, composerSession: state.composerSession + 1,
  })),

  updateComposer: (patch) =>
    set((state) => ({
      composer: state.composer ? { ...state.composer, ...patch } : null,
    })),

  restoreCancelledDraft: (draft) => set((state) => state.composer
    ? { cancelledDrafts: [...state.cancelledDrafts, draft] }
    : { composer: draft, composerSession: state.composerSession + 1 }),

  closeComposer: () => set((state) => {
    const [next, ...rest] = state.cancelledDrafts;
    return next
      ? { composer: next, cancelledDrafts: rest, composerSession: state.composerSession + 1 }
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
