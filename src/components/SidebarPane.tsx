import { useState } from "react";
import { messageDragType } from "../lib/messageDrag";
import { AppUpdates } from "./AppUpdates";
import {
  AlertCircle,
  Bell,
  Bookmark,
  Calendar,
  CheckSquare,
  Command,
  FileEdit,
  FileText,
  Filter,
  Folder as FolderIcon,
  Inbox,
  Paperclip,
  PenSquare,
  PenTool,
  Plus,
  RefreshCw,
  Send,
  Settings,
  ShieldAlert,
  Star,
  Tag as TagIcon,
  Trash2,
  Users,
  X,
} from "lucide-react";

import type {
  Account,
  Folder,
  FolderType,
  SavedSearch,
  SyncProgressEvent,
  SyncStatusSummary,
  TagSummary,
} from "../types/mail";

interface SidebarPaneProps {
  width: number;
  accounts: Account[];
  activeAccountId: string | null;
  folders: Folder[];
  activeFolderId: string | null;
  savedSearches: SavedSearch[];
  tags: TagSummary[];
  activeSearchQuery: string;
  syncProgress?: SyncProgressEvent;
  syncStatus?: SyncStatusSummary;
  isSyncing: boolean;
  isProcessingQueue: boolean;
  isSending?: boolean;
  onSelectAccount: (accountId: string) => void;
  onSelectFolder: (folderId: string) => void;
  onDropMessages: (raw: string, folderId: string) => void;
  onToggleFolderFavorite: (folderId: string, isFavorite: boolean) => void;
  onReorderFolders: (orderedFolderIds: string[]) => void;
  onSelectSavedSearch: (query: string) => void;
  onDeleteSavedSearch: (id: string) => void;
  onSelectTag: (tagName: string) => void;
  onCreateTag: (name: string, color: string) => void;
  onDeleteTag: (tagId: string) => void;
  onOpenCompose: () => void;
  onOpenAddAccount: () => void;
  onEditAccount: (account: Account) => void;
  onOpenRules: () => void;
  onOpenNotifications: () => void;
  onOpenTemplates: () => void;
  onOpenSignatures: () => void;
  onOpenAttachments: () => void;
  onOpenCommandPalette: () => void;
  onOpenContacts: () => void;
  onOpenCalendar: () => void;
  onOpenTasksNotes: () => void;
  onSyncNow: () => void;
  onProcessQueue: () => void;
}

function FolderTypeIcon({ type }: { type: FolderType }) {
  const cls = "h-4 w-4 shrink-0";
  switch (type) {
    case "inbox":
      return <Inbox className={cls} aria-hidden="true" />;
    case "sent":
      return <Send className={cls} aria-hidden="true" />;
    case "drafts":
      return <FileEdit className={cls} aria-hidden="true" />;
    case "trash":
      return <Trash2 className={cls} aria-hidden="true" />;
    case "spam":
      return <ShieldAlert className={cls} aria-hidden="true" />;
    default:
      return <FolderIcon className={cls} aria-hidden="true" />;
  }
}

function formatSyncStage(event?: SyncProgressEvent): string {
  if (!event) return "Подключение…";
  switch (event.stage) {
    case "started":
      return "Обработка очереди…";
    case "queue_processed":
      return "Получение папок…";
    case "folders_synced":
      return `Папок: ${event.total_folders}...`;
    case "downloading":
      return event.folder_name ?? "Загрузка писем…";
    case "folder_synced":
      return `${event.folder_name ?? "Папка"} (${event.processed_folders}/${event.total_folders})`;
    case "completed":
      return event.fetched_messages > 0
        ? `Загружено: ${event.fetched_messages}`
        : "Актуально";
    case "failed":
      return "Ошибка синхронизации";
  }
}

export function SidebarPane({
  width,
  accounts,
  activeAccountId,
  folders,
  activeFolderId,
  savedSearches,
  tags,
  activeSearchQuery,
  syncProgress,
  syncStatus,
  isSyncing,
  isProcessingQueue,
  isSending = false,
  onSelectAccount,
  onSelectFolder,
  onDropMessages,
  onToggleFolderFavorite,
  onReorderFolders,
  onSelectSavedSearch,
  onDeleteSavedSearch,
  onSelectTag,
  onCreateTag,
  onDeleteTag,
  onOpenCompose,
  onOpenAddAccount,
  onEditAccount,
  onOpenRules,
  onOpenNotifications,
  onOpenTemplates,
  onOpenSignatures,
  onOpenAttachments,
  onOpenCommandPalette,
  onOpenContacts,
  onOpenCalendar,
  onOpenTasksNotes,
  onSyncNow,
  onProcessQueue,
}: SidebarPaneProps) {
  const activeAccount =
    accounts.find((a) => a.id === activeAccountId) ?? null;
  const [addingTag, setAddingTag] = useState(false);
  const [newTagName, setNewTagName] = useState("");
  const [newTagColor, setNewTagColor] = useState("#3b82f6");
  const [draggingFolderId, setDraggingFolderId] = useState<string | null>(null);
  const [dragOverFolderId, setDragOverFolderId] = useState<string | null>(null);
  const messageTarget = (id: string) => ({
    onDragOver: (e: React.DragEvent) => {
      if (!e.dataTransfer.types.includes(messageDragType)) return;
      e.preventDefault();
      e.stopPropagation();
      e.dataTransfer.dropEffect = "move";
      setDragOverFolderId(id);
    },
    onDragLeave: (e: React.DragEvent) => {
      if (e.relatedTarget instanceof Node && e.currentTarget.contains(e.relatedTarget)) return;
      setDragOverFolderId(null);
    },
    onDrop: (e: React.DragEvent) => {
      if (!e.dataTransfer.types.includes(messageDragType)) return;
      e.preventDefault();
      e.stopPropagation();
      setDragOverFolderId(null);
      onDropMessages(e.dataTransfer.getData(messageDragType), id);
    },
  });

  const handleCreateTagSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = newTagName.trim();
    if (!trimmed) return;
    onCreateTag(trimmed, newTagColor);
    setNewTagName("");
    setAddingTag(false);
  };

  return (
    <aside
      style={{ width }}
      className="mail-sidebar flex h-full shrink-0 flex-col border-r border-slate-800 bg-slate-950 select-none"
      aria-label="Аккаунты и папки"
    >
      <div className="border-b border-slate-800 px-2 py-2">
        <div className="flex flex-wrap items-center justify-between">
          <button
            type="button"
            onClick={onOpenCommandPalette}
            className="rounded-md p-1.5 text-slate-400 transition hover:bg-slate-800 hover:text-slate-100 focus-visible:outline-2 focus-visible:outline-blue-500"
            title="Палитра команд (Ctrl+K)"
            aria-label="Палитра команд"
          >
            <Command className="h-3.5 w-3.5" aria-hidden="true" />
          </button>
          <button
            type="button"
            onClick={onOpenAttachments}
            className="rounded-md p-1.5 text-slate-400 transition hover:bg-slate-800 hover:text-slate-100 focus-visible:outline-2 focus-visible:outline-blue-500"
            title="Все вложения"
            aria-label="Все вложения"
          >
            <Paperclip className="h-3.5 w-3.5" aria-hidden="true" />
          </button>
          <button
            type="button"
            onClick={onOpenContacts}
            className="rounded-md p-1.5 text-slate-400 transition hover:bg-slate-800 hover:text-slate-100 focus-visible:outline-2 focus-visible:outline-blue-500"
            title="Адресная книга"
            aria-label="Адресная книга"
          >
            <Users className="h-3.5 w-3.5" aria-hidden="true" />
          </button>
          <button
            type="button"
            onClick={onOpenCalendar}
            className="rounded-md p-1.5 text-slate-400 transition hover:bg-slate-800 hover:text-slate-100 focus-visible:outline-2 focus-visible:outline-blue-500"
            title="Календарь"
            aria-label="Календарь"
          >
            <Calendar className="h-3.5 w-3.5" aria-hidden="true" />
          </button>
          <button
            type="button"
            onClick={onOpenTasksNotes}
            className="rounded-md p-1.5 text-slate-400 transition hover:bg-slate-800 hover:text-slate-100 focus-visible:outline-2 focus-visible:outline-blue-500"
            title="Задачи и заметки"
            aria-label="Задачи и заметки"
          >
            <CheckSquare className="h-3.5 w-3.5" aria-hidden="true" />
          </button>
          <button
            type="button"
            onClick={onOpenTemplates}
            className="rounded-md p-1.5 text-slate-400 transition hover:bg-slate-800 hover:text-slate-100 focus-visible:outline-2 focus-visible:outline-blue-500"
            title="Шаблоны, подписи и бэкап"
            aria-label="Шаблоны, подписи и бэкап"
          >
            <FileText className="h-3.5 w-3.5" aria-hidden="true" />
          </button>
          <button
            type="button"
            onClick={onOpenRules}
            className="rounded-md p-1.5 text-slate-400 transition hover:bg-slate-800 hover:text-slate-100 focus-visible:outline-2 focus-visible:outline-blue-500"
            title="Правила фильтрации"
            aria-label="Правила фильтрации"
          >
            <Filter className="h-3.5 w-3.5" aria-hidden="true" />
          </button>

        </div>
      </div>

      <div className="p-2.5">
        <button
          type="button"
          onClick={onOpenCompose}
          disabled={!activeAccount}
          className="flex w-full items-center justify-center gap-2 rounded-lg bg-blue-600 px-3 py-2 text-sm font-medium text-white shadow-sm transition hover:bg-blue-500 disabled:cursor-not-allowed disabled:opacity-45 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-blue-400"
        >
          <PenSquare className="h-4 w-4" aria-hidden="true" />
          <span>Новое письмо</span>
          <kbd className="ml-auto rounded bg-blue-700/80 px-1.5 py-0.5 text-[10px] font-normal text-blue-100">
            Ctrl+N
          </kbd>
        </button>
      </div>

      {/* Account Switcher */}
      <div className="border-y border-slate-800/80 px-2.5 py-2">
        <div className="mb-1.5 flex items-center justify-between px-1">
          <span className="text-[11px] font-semibold tracking-wider text-slate-400 uppercase">
            Ящики
          </span>
          {accounts.length > 0 && <button type="button" onClick={onOpenAddAccount} className="ml-auto mr-2 inline-flex items-center gap-1 text-xs text-blue-300 hover:text-blue-100">
            <Plus className="h-3.5 w-3.5" /> Добавить
          </button>}
          {activeAccount && (
            <button
              type="button"
              onClick={() => onEditAccount(activeAccount)}
              className="rounded p-1 text-slate-400 transition hover:bg-slate-800 hover:text-slate-200 focus-visible:outline-2 focus-visible:outline-blue-500"
              aria-label="Настройки аккаунта"
              title="Настройки аккаунта"
            >
              <Settings className="h-3.5 w-3.5" aria-hidden="true" />
            </button>
          )}
        </div>

        {accounts.length === 0 ? (
          <button
            type="button"
            onClick={onOpenAddAccount}
            className="flex w-full items-center justify-center gap-1.5 rounded-md border border-dashed border-slate-700 px-2.5 py-2 text-xs text-slate-400 transition hover:border-blue-500/70 hover:text-slate-200"
          >
            <Plus className="h-3.5 w-3.5" aria-hidden="true" />
            Подключить ящик IMAP/SMTP
          </button>
        ) : (
          <ul className="max-h-[22vh] space-y-0.5 overflow-y-auto">
            {accounts.map((acc) => {
              const isActive = acc.id === activeAccountId;
              return (
                <li key={acc.id}>
                  <button
                    type="button"
                    onClick={() => onSelectAccount(acc.id)}
                    aria-current={isActive ? "true" : undefined}
                    className={`flex w-full flex-col rounded-md px-2 py-1.5 text-left transition focus-visible:outline-2 focus-visible:outline-blue-500 ${
                      isActive
                        ? "bg-slate-800/90 text-slate-50"
                        : "text-slate-400 hover:bg-slate-900 hover:text-slate-200"
                    }`}
                  >
                    <span className="max-w-full truncate text-xs font-medium" title={acc.email}>
                      {acc.display_name || acc.email}
                    </span>
                    {acc.display_name && acc.display_name.trim().toLowerCase() !== acc.email.toLowerCase() && <span className="max-w-full truncate text-[11px] text-slate-400" title={acc.email}>
                      {acc.email}
                    </span>}
                  </button>
                </li>
              );
            })}
          </ul>
        )}
      </div>

      {/* Folder Tree */}
      <nav
        className="flex-1 overflow-y-auto px-2 py-2"
        aria-label="Папки почтового ящика"
      >
        {/* Favorite Folders (SPEC.md §12) */}
        {folders.some((f) => f.is_favorite) && (
          <div className="mb-3">
            <div className="mb-1.5 px-1.5 text-[11px] font-semibold tracking-wider text-amber-300/90 uppercase">
              Избранные
            </div>
            <ul className="space-y-0.5">
              {folders
                .filter((f) => f.is_favorite)
                .map((folder) => {
                  const isSelected = folder.id === activeFolderId;
                  return (
                    <li key={`fav-${folder.id}`} {...messageTarget(folder.id)}
                      className={`group flex items-center gap-0.5 rounded-md ${dragOverFolderId === folder.id && !draggingFolderId ? "bg-blue-600/30 ring-1 ring-blue-400" : ""}`}>
                      <button
                        type="button"
                        onClick={() => onSelectFolder(folder.id)}
                        className={`flex flex-1 items-center gap-2 truncate rounded-md px-2.5 py-1.5 text-sm transition ${
                          isSelected
                            ? "bg-blue-600/20 font-medium text-blue-300"
                            : "text-slate-200 hover:bg-slate-900 hover:text-slate-50"
                        }`}
                      >
                        <Star
                          className="h-3.5 w-3.5 shrink-0 fill-amber-400 text-amber-400"
                          aria-hidden="true"
                        />
                        <span className="flex-1 truncate text-left">
                          {folder.name}
                        </span>
                        {folder.unread_count > 0 && (
                          <span className="rounded-full bg-blue-600/30 px-1.5 py-0.5 text-[11px] font-semibold text-blue-300">
                            {folder.unread_count}
                          </span>
                        )}
                      </button>
                    </li>
                  );
                })}
            </ul>
          </div>
        )}

        <div className="mb-1.5 px-1.5 text-[11px] font-semibold tracking-wider text-slate-400 uppercase">
          Папки
        </div>
        {folders.length === 0 ? (
          <p className="px-2 py-3 text-xs text-slate-500">
            {activeAccount
              ? "Папки не загружены. Нажмите «Синхронизировать»."
              : "Выберите или добавьте аккаунт."}
          </p>
        ) : (
          <ul className="space-y-0.5">
            {folders.map((folder) => {
              const isSelected = folder.id === activeFolderId;
              const isFav = Boolean(folder.is_favorite);
              const isDragTarget =
                dragOverFolderId === folder.id && draggingFolderId !== folder.id;
              return (
                <li
                  key={folder.id}
                  draggable
                  onDragStart={(e) => {
                    setDraggingFolderId(folder.id);
                    e.dataTransfer.effectAllowed = "move";
                    e.dataTransfer.setData("text/plain", folder.id);
                  }}
                  onDragOver={(e) => {
                    if (!draggingFolderId) return messageTarget(folder.id).onDragOver(e);
                    if (!draggingFolderId || draggingFolderId === folder.id) return;
                    e.preventDefault();
                    e.dataTransfer.dropEffect = "move";
                    setDragOverFolderId(folder.id);
                  }}
                  onDragLeave={messageTarget(folder.id).onDragLeave}
                  onDrop={(e) => {
                    if (!draggingFolderId) return messageTarget(folder.id).onDrop(e);
                    e.preventDefault();
                    const srcId =
                      draggingFolderId || e.dataTransfer.getData("text/plain");
                    setDraggingFolderId(null);
                    setDragOverFolderId(null);
                    if (!srcId || srcId === folder.id) return;
                    const ids = folders.map((f) => f.id);
                    const fromIdx = ids.indexOf(srcId);
                    const toIdx = ids.indexOf(folder.id);
                    if (fromIdx < 0 || toIdx < 0) return;
                    ids.splice(fromIdx, 1);
                    ids.splice(toIdx, 0, srcId);
                    onReorderFolders(ids);
                  }}
                  onDragEnd={() => {
                    setDraggingFolderId(null);
                    setDragOverFolderId(null);
                  }}
                  className={`group flex items-center gap-0.5 rounded-md ${
                    isDragTarget ? (draggingFolderId ? "border-t-2 border-blue-400" : "bg-blue-600/30 ring-1 ring-blue-400") : ""
                  }`}
                >
                  <button
                    type="button"
                    onClick={() => onSelectFolder(folder.id)}
                    aria-current={isSelected ? "page" : undefined}
                    className={`flex flex-1 items-center gap-2 truncate rounded-md px-2.5 py-1.5 text-sm transition focus-visible:outline-2 focus-visible:outline-blue-500 ${
                      isSelected
                        ? "bg-blue-600/20 font-medium text-blue-300"
                        : "text-slate-300 hover:bg-slate-900 hover:text-slate-100"
                    }`}
                  >
                    <FolderTypeIcon type={folder.folder_type} />
                    <span title={folder.name} className="flex-1 truncate text-left">
                      {folder.name}
                    </span>
                    {folder.unread_count > 0 && (
                      <span className="rounded-full bg-blue-600/30 px-1.5 py-0.5 text-[11px] font-semibold text-blue-300">
                        {folder.unread_count}
                      </span>
                    )}
                  </button>
                  <button
                    type="button"
                    onClick={() => onToggleFolderFavorite(folder.id, !isFav)}
                    title={
                      isFav
                        ? "Убрать из избранных папок"
                        : "Добавить в избранные папки"
                    }
                    aria-label={
                      isFav
                        ? `Убрать ${folder.name} из избранного`
                        : `Добавить ${folder.name} в избранное`
                    }
                    className={`rounded p-1 transition hover:bg-slate-800 ${
                      isFav
                        ? "text-amber-400 opacity-100"
                        : "text-slate-500 opacity-0 group-hover:opacity-100 hover:text-amber-300"
                    }`}
                  >
                    <Star
                      className={`h-3 w-3 ${isFav ? "fill-amber-400" : ""}`}
                      aria-hidden="true"
                    />
                  </button>
                </li>
              );
            })}
          </ul>
        )}

        {/* Saved Searches / Smart Folders (SPEC.md §9) */}
        <div className="mt-4 mb-1.5 flex items-center justify-between px-1.5">
          <span className="text-[11px] font-semibold tracking-wider text-slate-400 uppercase">
            Умные папки
          </span>
        </div>
        {savedSearches.length === 0 ? (
          <p className="px-2 py-1 text-[11px] text-slate-500">
            Сохраняйте частые поиски из строки поиска.
          </p>
        ) : (
          <ul className="space-y-0.5">
            {savedSearches.map((ss) => {
              const isActive =
                activeSearchQuery.trim().toLowerCase() ===
                ss.query.trim().toLowerCase();
              return (
                <li key={ss.id} className="group flex items-center gap-1">
                  <button
                    type="button"
                    onClick={() => onSelectSavedSearch(ss.query)}
                    title={ss.query}
                    className={`flex flex-1 items-center gap-2 truncate rounded-md px-2 py-1 text-left text-xs transition ${
                      isActive
                        ? "bg-blue-600/20 font-medium text-blue-300"
                        : "text-slate-300 hover:bg-slate-900 hover:text-slate-100"
                    }`}
                  >
                    <Bookmark
                      className="h-3.5 w-3.5 shrink-0 text-amber-400/80"
                      aria-hidden="true"
                    />
                    <span className="truncate">{ss.name}</span>
                  </button>
                  <button
                    type="button"
                    onClick={() => onDeleteSavedSearch(ss.id)}
                    aria-label={`Удалить умную папку ${ss.name}`}
                    className="hidden rounded p-1 text-slate-500 hover:bg-slate-800 hover:text-rose-400 group-hover:inline-flex"
                  >
                    <X className="h-3 w-3" aria-hidden="true" />
                  </button>
                </li>
              );
            })}
          </ul>
        )}

        {/* Tags / Labels (SPEC.md §11) */}
        <div className="mt-4 mb-1.5 flex items-center justify-between px-1.5">
          <span className="text-[11px] font-semibold tracking-wider text-slate-400 uppercase">
            Метки
          </span>
          <button
            type="button"
            onClick={() => setAddingTag((v) => !v)}
            aria-label="Создать метку"
            title="Создать метку"
            className="rounded p-0.5 text-slate-400 hover:bg-slate-800 hover:text-slate-200"
          >
            <Plus className="h-3.5 w-3.5" aria-hidden="true" />
          </button>
        </div>

        {addingTag && (
          <form
            onSubmit={handleCreateTagSubmit}
            className="mb-2 flex items-center gap-1 px-1"
          >
            <input
              type="color"
              aria-label="Цвет метки"
              value={newTagColor}
              onChange={(e) => setNewTagColor(e.target.value)}
              className="h-6 w-6 shrink-0 cursor-pointer rounded border border-slate-700 bg-slate-950 p-0.5"
            />
            <input
              type="text"
              value={newTagName}
              onChange={(e) => setNewTagName(e.target.value)}
              placeholder="Новая метка..."
              className="min-w-0 flex-1 rounded border border-slate-700 bg-slate-950 px-1.5 py-1 text-xs text-slate-100 focus:border-blue-500 focus:outline-none"
            />
            <button
              type="submit"
              className="rounded bg-blue-600 px-2 py-1 text-[11px] font-medium text-white hover:bg-blue-500"
            >
              OK
            </button>
          </form>
        )}

        {tags.length === 0 ? (
          <p className="px-2 py-1 text-[11px] text-slate-500">
            Нет меток. Нажмите + чтобы добавить.
          </p>
        ) : (
          <ul className="space-y-0.5">
            {tags.map((tag) => (
              <li key={tag.id} className="group flex items-center gap-1">
                <button
                  type="button"
                  onClick={() => onSelectTag(tag.name)}
                  className="flex flex-1 items-center gap-2 truncate rounded-md px-2 py-1 text-left text-xs text-slate-300 transition hover:bg-slate-900 hover:text-slate-100"
                >
                  <TagIcon
                    className="h-3.5 w-3.5 shrink-0"
                    style={{ color: tag.color }}
                    aria-hidden="true"
                  />
                  <span className="flex-1 truncate">{tag.name}</span>
                  {tag.message_count > 0 && (
                    <span className="text-[10px] text-slate-500">
                      {tag.message_count}
                    </span>
                  )}
                </button>
                <button
                  type="button"
                  onClick={() => onDeleteTag(tag.id)}
                  aria-label={`Удалить метку ${tag.name}`}
                  className="hidden rounded p-1 text-slate-500 hover:bg-slate-800 hover:text-rose-400 group-hover:inline-flex"
                >
                  <X className="h-3 w-3" aria-hidden="true" />
                </button>
              </li>
            ))}
          </ul>
        )}
      </nav>

      {/* Sync & Queue Status Footer */}
      <div className="border-t border-slate-800 bg-slate-900/60 p-2.5 text-xs">
        <button type="button" onClick={onOpenSignatures}
          className="mb-2 flex w-full items-center justify-center gap-1.5 text-slate-300 hover:text-blue-300">
          <PenTool className="h-3.5 w-3.5" /> Подписи
        </button>
        <button type="button" onClick={onOpenNotifications}
          className="mb-2 flex w-full items-center justify-center gap-1.5 text-slate-300 hover:text-blue-300">
          <Bell className="h-3.5 w-3.5" /> Проверка и уведомления
        </button>
        <button
          type="button"
          onClick={onSyncNow}
          disabled={!activeAccount || isSyncing}
          className="flex w-full items-center justify-center gap-2 rounded-md border border-slate-700 bg-slate-800/80 px-2.5 py-1.5 font-medium text-slate-200 transition hover:bg-slate-800 disabled:cursor-not-allowed disabled:opacity-45 focus-visible:outline-2 focus-visible:outline-blue-500"
        >
          <RefreshCw
            className={`h-3.5 w-3.5 ${isSyncing ? "animate-spin text-blue-400" : ""}`}
            aria-hidden="true"
          />
          <span className="truncate">
            {isSyncing ? formatSyncStage(syncProgress) : "Синхронизировать"}
          </span>
        </button>
        <AppUpdates syncStatus={syncStatus} isSending={isSending} />

        {!isSyncing && syncProgress?.stage === "downloading" && (
          <p role="status" className="mt-2 truncate text-center text-blue-300">{formatSyncStage(syncProgress)}</p>
        )}
        {syncStatus &&
          (syncStatus.pending_count > 0 ||
            syncStatus.in_progress_count > 0 ||
            syncStatus.failed_count > 0) && (
            <div className="mt-2 space-y-1 rounded-md bg-slate-950/80 px-2 py-1.5 text-[11px]">
              <div className="flex items-center justify-between gap-2">
                <div className="flex items-center gap-1.5 text-slate-300">
                  {syncStatus.failed_count > 0 && (
                    <AlertCircle
                      className="h-3.5 w-3.5 shrink-0 text-amber-400"
                      aria-hidden="true"
                    />
                  )}
                  <span>
                    Очередь: {syncStatus.pending_count + syncStatus.in_progress_count}
                    {syncStatus.failed_count > 0
                      ? ` · Ошибок: ${syncStatus.failed_count}`
                      : ""}
                  </span>
                </div>
                <button
                  type="button"
                  onClick={onProcessQueue}
                  disabled={isProcessingQueue}
                  className="font-medium text-blue-400 hover:text-blue-300 disabled:opacity-50"
                >
                  {isProcessingQueue ? "Отправка…" : "Отправить"}
                </button>
              </div>
              {syncStatus.failed_count > 0 && syncStatus.last_error && (
                <p
                  role="alert"
                  title={syncStatus.last_error}
                  className="line-clamp-2 break-words text-[10px] leading-snug text-amber-300"
                >
                  {syncStatus.last_error}
                </p>
              )}
            </div>
          )}
      </div>
    </aside>
  );
}
