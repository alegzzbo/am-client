import { useEffect, useMemo, useRef, type RefObject } from "react";
import { useQueries } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  CheckSquare,
  Clock,
  FolderInput,
  Mail,
  MailOpen,
  Paperclip,
  Pin,
  Square,
  Star,
  Tag as TagIcon,
  Trash2,
  X,
} from "lucide-react";

import {
  computeRangeSelection,
  extractSenderDisplay,
  formatMessageDate,
  MESSAGE_ROW_HEIGHT as ROW_HEIGHT,
  previewBlocks,
  toggleSelectionId,
  type ThreadListItem,
} from "../lib/searchUtils";
import type { BulkActionKind, Folder, TagSummary } from "../types/mail";
import { HighlightText } from "./HighlightText";
import { draggedIds, messageDragType } from "../lib/messageDrag";
import { mailApi } from "../lib/tauriApi";

interface MessageListPaneProps {
  folderName: string;
  items: ThreadListItem[];
  selectedMessageId: string | null;
  selectedMessageIds: string[];
  selectionAnchorId: string | null;
  folders: Folder[];
  tags: TagSummary[];
  highlightTerms: string[];
  totalCount: number;
  query: string;
  error: string | null;
  onRetry: () => void;
  isLoading: boolean;
  onSelectMessage: (messageId: string) => void;
  onPopOut: (messageId: string) => void;
  onChangeSelection: (ids: string[], anchorId?: string | null) => void;
  onClearSelection: () => void;
  onBulkAction: (ids: string[], action: BulkActionKind) => void;
  onToggleRead: (messageIds: string | string[], nextRead: boolean) => void;
  onToggleFlag: (messageId: string, nextFlagged: boolean) => void;
  onTogglePin: (messageId: string, nextPinned: boolean) => void;
  listRef?: RefObject<HTMLDivElement | null>;
}

export function MessageListPane({
  folderName,
  items,
  selectedMessageId,
  selectedMessageIds,
  selectionAnchorId,
  folders,
  tags,
  highlightTerms,
  totalCount,
  query,
  error,
  onRetry,
  isLoading,
  onSelectMessage,
  onPopOut,
  onChangeSelection,
  onClearSelection,
  onBulkAction,
  onToggleRead,
  onToggleFlag,
  onTogglePin,
  listRef,
}: MessageListPaneProps) {
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const isSearchActive = Boolean(query);
  const orderedIds = useMemo(() => items.map(item => item.representative.id), [items]);
  const checked = useMemo(() => new Set(selectedMessageIds), [selectedMessageIds]);

  const virtualizer = useVirtualizer({
    count: items.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => ROW_HEIGHT,
    overscan: 10,
  });

  const rows = virtualizer.getVirtualItems();
  const blocks = previewBlocks(orderedIds, rows[0]?.index ?? -1, rows[rows.length - 1]?.index ?? -1);
  const pages = useQueries({
    queries: blocks.map(ids => ({
      queryKey: ["messagePreviews", query, ids],
      queryFn: () => mailApi.messagePreviews(ids, query),
      staleTime: 30_000,
      gcTime: 60_000,
      refetchOnWindowFocus: false,
      retry: 1,
    })),
  });
  const previews = new Map(pages.flatMap(page => (page.data ?? []).map(row => [row.id, row] as const)));
  const failed = pages.find(page => page.isError);

  // Background changes must not scroll back to the last selection.
  const scrolledTo = useRef<string | null>(null);
  useEffect(() => {
    if (!selectedMessageId) { scrolledTo.current = null; return; }
    if (scrolledTo.current === selectedMessageId) return;
    const index = orderedIds.indexOf(selectedMessageId);
    if (index >= 0) {
      scrolledTo.current = selectedMessageId;
      virtualizer.scrollToIndex(index, { align: "auto" });
    }
  }, [selectedMessageId, orderedIds, virtualizer]);

  if (isLoading && items.length === 0) {
    return (
      <div className="flex flex-1 items-center justify-center p-6 text-xs text-slate-400">
        Загрузка писем...
      </div>
    );
  }

  if (items.length === 0) {
    if (error) return (
      <div role="alert" className="p-4 text-xs text-slate-300">
        {error}
        <button className="mt-2 block text-blue-300" onClick={onRetry}>Повторить загрузку</button>
      </div>
    );
    return (
      <div className="flex flex-1 flex-col items-center justify-center gap-1 p-6 text-center text-xs text-slate-500">
        <span>
          {isSearchActive
            ? "В загруженных письмах ничего не найдено"
            : "В этой папке пока нет писем"}
        </span>
      </div>
    );
  }

  const allSelected =
    checked.size === orderedIds.length && orderedIds.every(id => checked.has(id));

  const expandBulkReadIds = (ids: string[]) => {
    const byRep = new Map(items.map((item) => [item.representative.id, item]));
    const expanded: string[] = [];
    for (const id of ids) {
      const item = byRep.get(id);
      if (item && item.unreadMessageIds.length > 0) {
        expanded.push(...item.unreadMessageIds);
      } else {
        expanded.push(id);
      }
    }
    return Array.from(new Set(expanded));
  };

  const handleRowClick = (e: React.MouseEvent, msgId: string) => {
    if (e.shiftKey) {
      e.preventDefault();
      const next = computeRangeSelection(
        orderedIds,
        selectionAnchorId ?? selectedMessageId,
        msgId,
        selectedMessageIds,
      );
      onChangeSelection(next, msgId);
      return;
    }
    if (e.ctrlKey || e.metaKey) {
      e.preventDefault();
      const next = toggleSelectionId(selectedMessageIds, msgId);
      onChangeSelection(next, msgId);
      return;
    }
    onSelectMessage(msgId);
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      {/* Bulk Actions Toolbar (SPEC.md §11) */}
      {selectedMessageIds.length > 0 ? (
        <div
          role="toolbar"
          aria-label="Массовые операции"
          className="flex flex-wrap items-center gap-1 border-b border-blue-500/30 bg-blue-950/50 px-2.5 py-1.5 text-[11px]"
        >
          <button
            type="button"
            onClick={() =>
              allSelected
                ? onClearSelection()
                : onChangeSelection(orderedIds, orderedIds[0] ?? null)
            }
            title={allSelected ? "Снять выделение" : "Выбрать все"}
            className="inline-flex items-center gap-1 rounded px-1.5 py-1 font-medium text-blue-200 hover:bg-blue-900/60"
          >
            {allSelected ? (
              <CheckSquare className="h-3.5 w-3.5" aria-hidden="true" />
            ) : (
              <Square className="h-3.5 w-3.5" aria-hidden="true" />
            )}
            <span>Выбрано: {selectedMessageIds.length}</span>
          </button>

          <button
            type="button"
            onClick={() =>
              onBulkAction(expandBulkReadIds(selectedMessageIds), {
                type: "mark_read",
              })
            }
            title="Отметить прочитанными"
            className="rounded p-1 text-slate-200 hover:bg-slate-800"
          >
            <MailOpen className="h-3.5 w-3.5" aria-hidden="true" />
          </button>
          <button
            type="button"
            onClick={() =>
              onBulkAction(selectedMessageIds, { type: "mark_unread" })
            }
            title="Отметить непрочитанными"
            className="rounded p-1 text-slate-200 hover:bg-slate-800"
          >
            <Mail className="h-3.5 w-3.5" aria-hidden="true" />
          </button>
          <button
            type="button"
            onClick={() =>
              onBulkAction(selectedMessageIds, {
                type: "set_flagged",
                is_flagged: true,
              })
            }
            title="Поставить флаг"
            className="rounded p-1 text-amber-300 hover:bg-slate-800"
          >
            <Star className="h-3.5 w-3.5" aria-hidden="true" />
          </button>

          {folders.length > 0 && (
            <div className="inline-flex items-center gap-1 rounded border border-slate-700 bg-slate-950 px-1.5 py-0.5">
              <FolderInput className="h-3 w-3 text-slate-400" aria-hidden="true" />
              <select
                aria-label="Переместить выбранные в папку"
                defaultValue=""
                onChange={(e) => {
                  if (e.target.value) {
                    onBulkAction(selectedMessageIds, {
                      type: "move_to_folder",
                      target_folder_id: e.target.value,
                    });
                    e.target.value = "";
                  }
                }}
                className="max-w-44 bg-transparent text-[11px] text-slate-200 focus:outline-none"
              >
                <option value="" className="bg-slate-900">
                  В папку...
                </option>
                {folders.map((f) => (
                  <option key={f.id} value={f.id} className="bg-slate-900">
                    {f.name}
                  </option>
                ))}
              </select>
            </div>
          )}

          {tags.length > 0 && (
            <div className="inline-flex items-center gap-1 rounded border border-slate-700 bg-slate-950 px-1.5 py-0.5">
              <TagIcon className="h-3 w-3 text-slate-400" aria-hidden="true" />
              <select
                aria-label="Присвоить метку выбранным"
                defaultValue=""
                onChange={(e) => {
                  const chosen = tags.find((t) => t.id === e.target.value);
                  if (chosen) {
                    onBulkAction(selectedMessageIds, {
                      type: "add_tag",
                      tag_name: chosen.name,
                      color: chosen.color,
                    });
                    e.target.value = "";
                  }
                }}
                className="max-w-44 bg-transparent text-[11px] text-slate-200 focus:outline-none"
              >
                <option value="" className="bg-slate-900">
                  Метка...
                </option>
                {tags.map((t) => (
                  <option key={t.id} value={t.id} className="bg-slate-900">
                    {t.name}
                  </option>
                ))}
              </select>
            </div>
          )}

          <button
            type="button"
            onClick={() =>
              onBulkAction(selectedMessageIds, {
                type: "delete",
                permanent: false,
              })
            }
            title="Удалить выбранные"
            className="rounded p-1 text-rose-400 hover:bg-rose-950/60"
          >
            <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
          </button>

          <button
            type="button"
            onClick={onClearSelection}
            aria-label="Снять выделение"
            className="ml-auto rounded p-1 text-slate-400 hover:bg-slate-800 hover:text-slate-100"
          >
            <X className="h-3.5 w-3.5" aria-hidden="true" />
          </button>
        </div>
      ) : (
        <div className="flex items-center gap-2 border-b border-slate-800 px-3 py-2 text-xs" title="Ctrl или Shift + щелчок для выбора нескольких писем">
          <span className="truncate font-semibold text-slate-200">
            {isSearchActive ? "Поиск в загруженных письмах" : folderName}
          </span>
          <span className="ml-auto shrink-0 rounded-full bg-slate-800 px-2 py-0.5 text-[11px] text-slate-300 tabular-nums">
            Писем · {totalCount.toLocaleString("ru-RU")}
          </span>
        </div>
      )}

      <div
        ref={(node) => {
          scrollRef.current = node;
          if (listRef) listRef.current = node;
        }}
        className="min-h-0 flex-1 overflow-y-auto [overflow-anchor:none]"
        tabIndex={0}
        onKeyDown={event => {
          if (event.key !== "Home" && event.key !== "End") return;
          event.preventDefault();
          const end = event.key === "End";
          virtualizer.scrollToIndex(end ? items.length - 1 : 0, { align: end ? "end" : "start" });
        }}
        role="listbox"
        aria-multiselectable="true"
        aria-label="Список писем"
      >
        <div
          style={{
            height: `${virtualizer.getTotalSize()}px`,
            width: "100%",
            position: "relative",
          }}
        >
          {rows.map((virtualRow) => {
            const entry = items[virtualRow.index];
            const header = entry.representative;
            const detail = previews.get(header.id);
            if (!detail) return (
              <div key={header.id} style={{ top: virtualRow.start, height: ROW_HEIGHT }}
                className="absolute flex w-full flex-col justify-center gap-2 border-b border-slate-800 px-3 text-xs">
                {failed ? (
                  <button className="text-blue-300" onClick={() => void failed.refetch()}>Повторить загрузку писем</button>
                ) : (
                  <>
                    <div className="h-2 w-2/5 rounded bg-slate-800" />
                    <div className="h-2 w-4/5 rounded bg-slate-900" />
                  </>
                )}
              </div>
            );
            const msg = { ...header, ...detail };
            const isSelected = msg.id === selectedMessageId;
            const isChecked = checked.has(msg.id);
            const sender = extractSenderDisplay(msg.from_addr);
            const preview = msg.match_snippet
              ? msg.match_snippet.replace(/<\/?mark>/g, "")
              : msg.snippet;
            const isRowUnread = entry.hasUnreadInThread;
            const toggleReadIds = isRowUnread
              ? entry.unreadMessageIds.length > 0
                ? entry.unreadMessageIds
                : [msg.id]
              : [msg.id];
            const toggleReadLabel = isRowUnread
              ? entry.unreadMessageIds.length > 1
                ? "Отметить цепочку прочитанной"
                : "Отметить прочитанным"
              : "Отметить непрочитанным";

            return (
              <div
                key={msg.id}
                data-index={virtualRow.index}
                style={{
                  height: ROW_HEIGHT,
                  position: "absolute",
                  top: 0,
                  left: 0,
                  width: "100%",
                  transform: `translateY(${virtualRow.start}px)`,
                }}
              >
                <div
                  role="option"
                  aria-posinset={virtualRow.index + 1}
                  aria-setsize={items.length}
                  draggable
                  onDragStart={(event) => {
                    event.dataTransfer.effectAllowed = "move";
                    event.dataTransfer.setData(messageDragType, JSON.stringify(draggedIds(msg.id, selectedMessageIds)));
                  }}
                  tabIndex={0}
                  aria-selected={isSelected || isChecked}
                  onClick={(e) => { if (e.detail <= 1) handleRowClick(e, msg.id); }}
                  onDoubleClick={(e) => {
                    if (e.ctrlKey || e.metaKey || e.shiftKey || (e.target as Element).closest("input,button")) return;
                    onPopOut(msg.id);
                  }}
                  onKeyDown={(e) => {
                    if (e.target !== e.currentTarget) return;
                    if (e.key === "Enter" || e.key === " ") {
                      e.preventDefault();
                      if (e.key === "Enter") onPopOut(msg.id);
                      else onSelectMessage(msg.id);
                    }
                  }}
                  className={`group flex h-full cursor-pointer flex-col justify-center gap-1 overflow-hidden border-b border-slate-800/70 px-3 transition focus-visible:outline-2 focus-visible:outline-inset focus-visible:outline-blue-500 ${
                    isChecked
                      ? "bg-blue-600/25"
                      : isSelected
                        ? "bg-blue-600/20 shadow-[inset_3px_0_0_#60a5fa]"
                        : "hover:bg-slate-900/90"
                  }`}
                >
                  {/* Top row: checkbox + unread dot + sender + thread count + date */}
                  <div className="flex items-center gap-1.5">
                    <input
                      type="checkbox"
                      aria-label={`Выбрать письмо ${msg.subject || sender}`}
                      checked={isChecked}
                      onClick={(e) => e.stopPropagation()}
                      onChange={() => {
                        const next = toggleSelectionId(
                          selectedMessageIds,
                          msg.id,
                        );
                        onChangeSelection(next, msg.id);
                      }}
                      className={`h-3.5 w-3.5 shrink-0 accent-blue-500 ${
                        isChecked || selectedMessageIds.length > 0
                          ? "opacity-100"
                          : "opacity-0 group-hover:opacity-100 focus:opacity-100"
                      }`}
                    />
                    <span
                      className={`h-2 w-2 shrink-0 rounded-full ${
                        entry.hasUnreadInThread
                          ? "bg-blue-400"
                          : "bg-transparent"
                      }`}
                      aria-hidden="true"
                    />
                    <span
                      className={`flex-1 truncate text-[13px] ${
                        entry.hasUnreadInThread
                          ? "font-semibold text-blue-200"
                          : "font-medium text-slate-300"
                      }`}
                    >
                      <HighlightText text={sender} terms={highlightTerms} />
                    </span>

                    {entry.threadCount > 1 && (
                      <span className="rounded bg-slate-800 px-1.5 py-0.5 text-[10px] font-semibold text-slate-300">
                        {entry.threadCount}
                      </span>
                    )}

                    <time className="shrink-0 text-[11px] text-slate-400">
                      {formatMessageDate(msg.date_ts)}
                    </time>
                  </div>

                  {/* Middle row: subject + status icons */}
                  <div className="flex items-center gap-1.5 pl-6">
                    <span
                      className={`flex-1 truncate text-xs ${
                        entry.hasUnreadInThread
                          ? "font-semibold text-slate-100"
                          : "text-slate-300"
                      }`}
                    >
                      <HighlightText
                        text={msg.subject || "(Без темы)"}
                        terms={highlightTerms}
                      />
                    </span>

                    <div className="flex shrink-0 items-center gap-1">
                      {entry.hasPinnedInThread && (
                        <Pin
                          className="h-3 w-3 text-indigo-400"
                          aria-label="Закреплено"
                        />
                      )}
                      {entry.hasFlaggedInThread && (
                        <Star
                          className="h-3 w-3 fill-amber-400 text-amber-400"
                          aria-label="С флагом"
                        />
                      )}
                      {entry.hasAttachmentsInThread && (
                        <Paperclip
                          className="h-3 w-3 text-slate-400"
                          aria-label="Есть вложения"
                        />
                      )}
                      {msg.snoozed_until_ts !== null && (
                        <Clock
                          className="h-3 w-3 text-emerald-400"
                          aria-label="Отложено"
                        />
                      )}
                    </div>
                  </div>

                  {/* Bottom row: snippet + hover quick actions */}
                  <div className="flex items-center gap-2 pl-6">
                    <p className="flex-1 truncate text-[11px] text-slate-400">
                      <HighlightText
                        text={preview || "Нет текста"}
                        terms={highlightTerms}
                      />
                    </p>
                    <div
                      className="hidden shrink-0 items-center gap-0.5 group-hover:flex"
                      onClick={(e) => e.stopPropagation()}
                    >
                      <button
                        type="button"
                        onClick={() => onToggleRead(toggleReadIds, isRowUnread)}
                        title={toggleReadLabel}
                        aria-label={toggleReadLabel}
                        className="rounded p-1 text-slate-400 hover:bg-slate-800 hover:text-slate-100"
                      >
                        {isRowUnread ? (
                          <MailOpen className="h-3 w-3" aria-hidden="true" />
                        ) : (
                          <Mail className="h-3 w-3" aria-hidden="true" />
                        )}
                      </button>
                      <button
                        type="button"
                        onClick={() => onToggleFlag(msg.id, !msg.is_flagged)}
                        title={msg.is_flagged ? "Снять флаг" : "Поставить флаг"}
                        aria-label={
                          msg.is_flagged ? "Снять флаг" : "Поставить флаг"
                        }
                        className="rounded p-1 text-slate-400 hover:bg-slate-800 hover:text-amber-400"
                      >
                        <Star
                          className={`h-3 w-3 ${msg.is_flagged ? "fill-amber-400 text-amber-400" : ""}`}
                          aria-hidden="true"
                        />
                      </button>
                      <button
                        type="button"
                        onClick={() => onTogglePin(msg.id, !msg.is_pinned)}
                        title={msg.is_pinned ? "Открепить" : "Закрепить"}
                        aria-label={msg.is_pinned ? "Открепить" : "Закрепить"}
                        className="rounded p-1 text-slate-400 hover:bg-slate-800 hover:text-indigo-400"
                      >
                        <Pin className="h-3 w-3" aria-hidden="true" />
                      </button>
                    </div>
                  </div>
                </div>
              </div>
            );
          })}
        </div>

      </div>
    </div>
  );
}
