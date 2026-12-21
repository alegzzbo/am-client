import { useState } from "react";
import { CopyAttachment } from "./CopyAttachment";
import {
  Calendar,
  Check,
  CheckSquare,
  Clock,
  Download,
  ExternalLink,
  Eye,
  Filter,
  ShieldAlert,
  FolderInput,
  Forward,
  HelpCircle,
  History,
  Lock,
  Mail,
  MailOpen,
  Maximize2,
  MapPin,
  Paperclip,
  Pin,
  Plus,
  Reply,
  ShieldCheck,
  Star,
  Tag as TagIcon,
  Trash2,
  X,
  Zap,
} from "lucide-react";

import { formatEventDateTimeRange } from "../lib/calendarUtils";

import {
  extractEmailAddress,
  extractSenderDisplay,
  formatBytes,
  formatMessageDate,
  parseAddressJson,
} from "../lib/searchUtils";
import type {
  AllAttachmentItem,
  Attachment,
  Folder,
  MessageCryptoStatus,
  MessageDetail,
  MessageHeader,
  ParsedIcsEvent,
  QuickAction,
  RsvpStatus,
  SenderHistoryReport,
  Tag,
  TagSummary,
} from "../types/mail";
import { HighlightText } from "./HighlightText";
import { SafeHtmlFrame } from "./SafeHtmlFrame";

interface ReadingPaneProps {
  onCreateFilter: (spam: boolean) => void;
  decoding: boolean;
  onDecode: (id: string, charset: string) => void;
  onPopOut?: (messageId: string) => void;
  detail: MessageDetail | null;
  isLoading: boolean;
  folders: Folder[];
  allTags: TagSummary[];
  messageTags: Tag[];
  quickActions: QuickAction[];
  highlightTerms: string[];
  threadMessages: MessageHeader[];
  threadMode: boolean;
  icsInvites: ParsedIcsEvent[];
  cryptoStatus: MessageCryptoStatus | null;
  senderHistory: SenderHistoryReport | null;
  senderHistoryLoading: boolean;
  showSenderHistory: boolean;
  isThreadWatched: boolean;
  allowExternalImages: boolean;
  onToggleWatchThread: (
    accountId: string,
    threadId: string,
    subject: string,
    nextWatched: boolean,
  ) => void;
  onToggleSenderHistory: () => void;
  onSelectMessage: (messageId: string) => void;
  onDownloadHistoryAttachment: (item: AllAttachmentItem) => void;
  onRespondIcsInvite: (messageId: string, rsvp: RsvpStatus) => void;
  onCreateTaskFromEmail: (detail: MessageDetail) => void;
  onRunQuickAction: (actionId: string, messageId: string) => void;
  onOpenQuickActionsManager: () => void;
  onReply: (detail: MessageDetail) => void;
  onForward: (detail: MessageDetail, asAttachment?: boolean) => void;
  onToggleRead: (messageId: string, nextRead: boolean) => void;
  onToggleFlag: (messageId: string, nextFlagged: boolean) => void;
  onTogglePin: (messageId: string, nextPinned: boolean) => void;
  onSnooze: (messageId: string, snoozedUntilTs: number | null) => void;
  onMoveMessage: (messageId: string, targetFolderId: string) => void;
  onDeleteMessage: (messageId: string, permanent: boolean) => void;
  onAddTag: (messageId: string, tagName: string, color?: string) => void;
  onRemoveTag: (messageId: string, tagId: string) => void;
  onOpenAttachment: (attachment: Attachment | AllAttachmentItem, windows?: boolean) => void;
  onSaveAttachment: (attachment: Attachment) => void;
  onExportEml: (messageId: string) => void;
  onAllowImagesForMessage: (messageId: string) => void;
  onAllowImagesForSender: (senderEmail: string) => void;
}

export function ReadingPane({
  onCreateFilter,
  decoding,
  onDecode,
  onPopOut,
  detail,
  isLoading,
  folders,
  allTags,
  messageTags,
  quickActions,
  highlightTerms,
  threadMessages,
  threadMode,
  icsInvites,
  cryptoStatus,
  senderHistory,
  senderHistoryLoading,
  showSenderHistory,
  isThreadWatched,
  allowExternalImages,
  onToggleWatchThread,
  onToggleSenderHistory,
  onSelectMessage,
  onDownloadHistoryAttachment,
  onRespondIcsInvite,
  onCreateTaskFromEmail,
  onRunQuickAction,
  onOpenQuickActionsManager,
  onReply,
  onForward,
  onToggleRead,
  onToggleFlag,
  onTogglePin,
  onSnooze,
  onMoveMessage,
  onDeleteMessage,
  onAddTag,
  onRemoveTag,
  onOpenAttachment,
  onSaveAttachment,
  onExportEml,
  onAllowImagesForMessage,
  onAllowImagesForSender,
}: ReadingPaneProps) {
  const [preferPlain, setPreferPlain] = useState(false);
  const [originalColorsId, setOriginalColorsId] = useState<string | null>(null);
  const [showSnoozeMenu, setShowSnoozeMenu] = useState(false);
  const [showTagMenu, setShowTagMenu] = useState(false);
  const [showMacroMenu, setShowMacroMenu] = useState(false);
  const [customTagInput, setCustomTagInput] = useState("");

  if (isLoading) {
    return (
      <main className="flex flex-1 items-center justify-center bg-slate-950 text-xs text-slate-400">
        Загрузка письма...
      </main>
    );
  }

  if (!detail) {
    return (
      <main className="flex flex-1 flex-col items-center justify-center gap-2 bg-slate-950 p-6 text-center text-slate-500">
        <Mail className="h-10 w-10 text-slate-700" aria-hidden="true" />
        <p className="text-sm font-medium text-slate-400">
          Выберите письмо для просмотра
        </p>
        <p className="text-xs text-slate-500">
          Горячие клавиши: J/K — навигация · R — ответить · F — переслать · Delete — удалить · Ctrl+N — новое
        </p>
      </main>
    );
  }

  const { header, body, attachments } = detail;
  const senderEmail = extractEmailAddress(header.from_addr);
  const toList = parseAddressJson(header.to_addrs_json);
  const ccList = parseAddressJson(header.cc_addrs_json);
  const hasHtml = Boolean(body?.text_html_sanitized?.trim());
  const hasPlain = Boolean(body?.text_plain?.trim());
  const showHtml = hasHtml && (!preferPlain || !hasPlain);
  const originalColors = originalColorsId === header.id;

  const scheduleSnoozeHours = (hours: number) => {
    const targetTs = Math.floor(Date.now() / 1000) + hours * 3600;
    onSnooze(header.id, targetTs);
    setShowSnoozeMenu(false);
  };

  return (
    <main className="flex min-w-0 flex-1 flex-col bg-slate-950">
      {/* Action Toolbar */}
      <header className="flex flex-wrap items-center gap-1.5 border-b border-slate-800 bg-slate-900/70 px-4 py-2">
        {onPopOut && (
          <button type="button" onClick={() => onPopOut(header.id)}
            title="Открыть в отдельном окне (Enter)" aria-label="Открыть в отдельном окне"
            className="inline-flex items-center gap-1.5 rounded-md border border-slate-700 px-2 py-1.5 text-xs text-blue-200 hover:bg-slate-800">
            <Maximize2 size={14}/> В окно
          </button>
        )}
        <button
          type="button"
          onClick={() => onReply(detail)}
          title="Ответить (R)"
          className="inline-flex items-center gap-1.5 rounded-md bg-blue-600/90 px-2.5 py-1.5 text-xs font-medium text-white transition hover:bg-blue-500 focus-visible:outline-2 focus-visible:outline-blue-400"
        >
          <Reply className="h-3.5 w-3.5" aria-hidden="true" />
          <span>Ответить</span>
        </button>

        <button
          type="button"
          onClick={() => onForward(detail)}
          title="Переслать (F)"
          className="inline-flex items-center gap-1.5 rounded-md border border-slate-700 bg-slate-800/80 px-2.5 py-1.5 text-xs font-medium text-slate-200 transition hover:bg-slate-800 focus-visible:outline-2 focus-visible:outline-blue-400"
        >
          <Forward className="h-3.5 w-3.5" aria-hidden="true" />
          <span>Переслать</span>
        </button>
        <button
          type="button"
          onClick={() => onForward(detail, true)}
          title="Переслать письмо как вложение (.eml)"
          className="inline-flex items-center gap-1.5 rounded-md border border-slate-700 bg-slate-800/80 px-2.5 py-1.5 text-xs font-medium text-slate-200 transition hover:bg-slate-800"
        >
          <Paperclip className="h-3.5 w-3.5" aria-hidden="true" />
          Переслать как вложение
        </button>
        <button type="button" title="Создать фильтр на основе письма" onClick={() => onCreateFilter(false)}
          className="inline-flex items-center gap-1 rounded px-2 py-1.5 text-xs hover:bg-slate-800">
          <Filter size={14}/> Фильтр
        </button>
        <button type="button" title="Создать правило для спама" onClick={() => onCreateFilter(true)}
          className="inline-flex items-center gap-1 rounded px-2 py-1.5 text-xs text-amber-300 hover:bg-slate-800">
          <ShieldAlert size={14}/> В спам…
        </button>

        <div className="mx-1 h-4 w-px bg-slate-800" aria-hidden="true" />

        <button
          type="button"
          onClick={() => onToggleRead(header.id, !header.is_read)}
          title={
            header.is_read
              ? "Отметить непрочитанным"
              : "Отметить прочитанным"
          }
          className="inline-flex items-center gap-1 rounded-md px-2 py-1.5 text-xs text-slate-300 transition hover:bg-slate-800 hover:text-slate-100"
        >
          {header.is_read ? (
            <Mail className="h-3.5 w-3.5" aria-hidden="true" />
          ) : (
            <MailOpen className="h-3.5 w-3.5" aria-hidden="true" />
          )}
          <span>{header.is_read ? "Непрочитано" : "Прочитано"}</span>
        </button>

        <button
          type="button"
          onClick={() => onToggleFlag(header.id, !header.is_flagged)}
          aria-pressed={header.is_flagged}
          title="Флаг"
          className={`inline-flex items-center gap-1 rounded-md px-2 py-1.5 text-xs transition hover:bg-slate-800 ${
            header.is_flagged ? "text-amber-400" : "text-slate-300"
          }`}
        >
          <Star
            className={`h-3.5 w-3.5 ${header.is_flagged ? "fill-amber-400" : ""}`}
            aria-hidden="true"
          />
          <span>Флаг</span>
        </button>

        <button
          type="button"
          onClick={() => onTogglePin(header.id, !header.is_pinned)}
          aria-pressed={header.is_pinned}
          title="Закрепить сверху списка"
          className={`inline-flex items-center gap-1 rounded-md px-2 py-1.5 text-xs transition hover:bg-slate-800 ${
            header.is_pinned ? "text-indigo-400" : "text-slate-300"
          }`}
        >
          <Pin className="h-3.5 w-3.5" aria-hidden="true" />
          <span>{header.is_pinned ? "Открепить" : "Закрепить"}</span>
        </button>

        {/* Snooze dropdown */}
        <div className="relative">
          <button
            type="button"
            onClick={() => setShowSnoozeMenu((v) => !v)}
            aria-expanded={showSnoozeMenu}
            className={`inline-flex items-center gap-1 rounded-md px-2 py-1.5 text-xs transition hover:bg-slate-800 ${
              header.snoozed_until_ts ? "text-emerald-400" : "text-slate-300"
            }`}
          >
            <Clock className="h-3.5 w-3.5" aria-hidden="true" />
            <span>Отложить</span>
          </button>

          {showSnoozeMenu && (
            <div className="absolute top-full left-0 z-30 mt-1 w-44 rounded-lg border border-slate-700 bg-slate-900 p-1 shadow-xl">
              <button
                type="button"
                onClick={() => scheduleSnoozeHours(1)}
                className="flex w-full rounded px-2.5 py-1.5 text-left text-xs text-slate-200 hover:bg-slate-800"
              >
                На 1 час
              </button>
              <button
                type="button"
                onClick={() => scheduleSnoozeHours(4)}
                className="flex w-full rounded px-2.5 py-1.5 text-left text-xs text-slate-200 hover:bg-slate-800"
              >
                На 4 часа
              </button>
              <button
                type="button"
                onClick={() => scheduleSnoozeHours(24)}
                className="flex w-full rounded px-2.5 py-1.5 text-left text-xs text-slate-200 hover:bg-slate-800"
              >
                До завтра (+24ч)
              </button>
              {header.snoozed_until_ts !== null && (
                <button
                  type="button"
                  onClick={() => {
                    onSnooze(header.id, null);
                    setShowSnoozeMenu(false);
                  }}
                  className="flex w-full rounded px-2.5 py-1.5 text-left text-xs text-amber-300 hover:bg-slate-800"
                >
                  Снять отложение
                </button>
              )}
            </div>
          )}
        </div>

        {/* Move to folder selector */}
        {folders.length > 1 && (
          <div className="inline-flex items-center gap-1 rounded-md border border-slate-700/80 bg-slate-950 px-2 py-1 text-xs text-slate-300">
            <FolderInput className="h-3.5 w-3.5 text-slate-400" aria-hidden="true" />
            <label htmlFor="move-folder-select" className="sr-only">
              Переместить в папку
            </label>
            <select
              id="move-folder-select"
              value={header.folder_id}
              onChange={(e) => {
                if (e.target.value && e.target.value !== header.folder_id) {
                  onMoveMessage(header.id, e.target.value);
                }
              }}
              className="bg-transparent text-xs text-slate-200 focus:outline-none"
            >
              {folders.map((f) => (
                <option key={f.id} value={f.id} className="bg-slate-900">
                  {f.name}
                </option>
              ))}
            </select>
          </div>
        )}

        {/* Quick Actions / Macros Dropdown (SPEC.md §12) */}
        <div className="relative">
          <button
            type="button"
            onClick={() => setShowMacroMenu((v) => !v)}
            aria-expanded={showMacroMenu}
            title="Быстрые действия (Ctrl+Shift+[1-9])"
            className="inline-flex items-center gap-1 rounded-md px-2 py-1.5 text-xs text-amber-300 transition hover:bg-slate-800"
          >
            <Zap className="h-3.5 w-3.5" aria-hidden="true" />
            <span>Макросы</span>
          </button>
          {showMacroMenu && (
            <div className="absolute top-full left-0 z-30 mt-1 w-56 rounded-lg border border-slate-700 bg-slate-900 p-1 shadow-xl">
              {quickActions.length === 0 ? (
                <p className="px-2 py-1.5 text-[11px] text-slate-500">
                  Макросов пока нет
                </p>
              ) : (
                quickActions.map((qa) => (
                  <button
                    key={qa.id}
                    type="button"
                    onClick={() => {
                      onRunQuickAction(qa.id, header.id);
                      setShowMacroMenu(false);
                    }}
                    className="flex w-full items-center justify-between gap-2 rounded px-2 py-1.5 text-left text-xs text-slate-200 hover:bg-slate-800"
                  >
                    <span className="truncate">{qa.name}</span>
                    {qa.shortcut_slot && (
                      <kbd className="rounded border border-slate-700 bg-slate-950 px-1 py-0.5 text-[10px] text-amber-300">
                        ⇧^{qa.shortcut_slot}
                      </kbd>
                    )}
                  </button>
                ))
              )}
              <div className="mt-1 border-t border-slate-800 pt-1">
                <button
                  type="button"
                  onClick={() => {
                    setShowMacroMenu(false);
                    onOpenQuickActionsManager();
                  }}
                  className="flex w-full rounded px-2 py-1 text-left text-[11px] text-blue-400 hover:bg-slate-800"
                >
                  Настроить макросы...
                </button>
              </div>
            </div>
          )}
        </div>

        <button
          type="button"
          onClick={() => onCreateTaskFromEmail(detail)}
          title="Создать задачу на основе этого письма"
          className="inline-flex items-center gap-1 rounded-md px-2 py-1.5 text-xs text-slate-300 transition hover:bg-slate-800 hover:text-slate-100"
        >
          <CheckSquare className="h-3.5 w-3.5" aria-hidden="true" />
          <span>В задачу</span>
        </button>

        {header.thread_id && (
          <button
            type="button"
            onClick={() =>
              onToggleWatchThread(
                header.account_id,
                header.thread_id!,
                header.subject,
                !isThreadWatched,
              )
            }
            aria-pressed={isThreadWatched}
            title="Приоритетно уведомлять при получении ответа в этой цепочке (Watch for Replies)"
            className={`inline-flex items-center gap-1 rounded-md px-2 py-1.5 text-xs transition hover:bg-slate-800 ${
              isThreadWatched
                ? "bg-emerald-600/20 text-emerald-300"
                : "text-slate-300 hover:text-slate-100"
            }`}
          >
            <Eye className="h-3.5 w-3.5" aria-hidden="true" />
            <span>{isThreadWatched ? "Отслеживается" : "Следить"}</span>
          </button>
        )}

        <button
          type="button"
          onClick={onToggleSenderHistory}
          aria-pressed={showSenderHistory}
          title="История переписки с отправителем"
          className={`inline-flex items-center gap-1 rounded-md px-2 py-1.5 text-xs transition hover:bg-slate-800 ${
            showSenderHistory
              ? "bg-blue-600/20 text-blue-300"
              : "text-slate-300 hover:text-slate-100"
          }`}
        >
          <History className="h-3.5 w-3.5" aria-hidden="true" />
          <span>История</span>
        </button>

        <button
          type="button"
          onClick={() => onExportEml(header.id)}
          title="Сохранить письмо в формате .eml"
          className="inline-flex items-center gap-1 rounded-md px-2 py-1.5 text-xs text-slate-300 transition hover:bg-slate-800 hover:text-slate-100"
        >
          <Download className="h-3.5 w-3.5" aria-hidden="true" />
          <span>.eml</span>
        </button>

        <button
          type="button"
          onClick={() => onDeleteMessage(header.id, false)}
          title="Удалить (Delete)"
          className="ml-auto inline-flex items-center gap-1 rounded-md px-2 py-1.5 text-xs text-rose-400 transition hover:bg-rose-950/60 hover:text-rose-300"
        >
          <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
          <span>Удалить</span>
        </button>
      </header>

      {/* Scrollable Email Content + Optional Sender History Side Card (SPEC.md §12) */}
      <div className="flex min-h-0 flex-1 overflow-hidden">
        <article className="flex-1 overflow-y-auto px-6 py-4">
        {/* Thread Navigation Strip */}
        {threadMode && threadMessages.length > 1 && (
          <section
            aria-label="Сообщения в треде"
            className="mb-4 rounded-lg border border-slate-800 bg-slate-900/60 p-2"
          >
            <div className="mb-1.5 px-1 text-[11px] font-semibold tracking-wider text-slate-400 uppercase">
              Цепочка ({threadMessages.length})
            </div>
            <ul className="space-y-1">
              {threadMessages.map((tm) => {
                const isCurrent = tm.id === header.id;
                return (
                  <li key={tm.id}>
                    <button
                      type="button"
                      onClick={() => onSelectMessage(tm.id)}
                      className={`flex w-full items-center justify-between gap-2 rounded-md px-2.5 py-1.5 text-left text-xs transition ${
                        isCurrent
                          ? "bg-blue-600/20 font-medium text-blue-200"
                          : "text-slate-300 hover:bg-slate-800/80"
                      }`}
                    >
                      <span className="truncate">
                        {extractSenderDisplay(tm.from_addr)} — {tm.snippet || tm.subject}
                      </span>
                      <time className="shrink-0 text-[11px] text-slate-400">
                        {formatMessageDate(tm.date_ts)}
                      </time>
                    </button>
                  </li>
                );
              })}
            </ul>
          </section>
        )}

        {/* Subject & Envelope Metadata */}
        <div className="mb-4 border-b border-slate-800 pb-4">
          <div className="flex flex-wrap items-start justify-between gap-3">
            <h2 className="text-lg font-semibold tracking-tight text-slate-50">
              <HighlightText
                text={header.subject || "(Без темы)"}
                terms={highlightTerms}
              />
            </h2>
            {header.remote_uid != null && (
              <select aria-label="Кодировка письма" title="Получить оригинал с сервера и заново декодировать текст"
                value="" disabled={decoding} onChange={event => onDecode(header.id, event.target.value)}
                className="rounded border border-slate-700 bg-slate-950 p-1 text-[11px] text-slate-300">
                <option disabled value="">{decoding ? "Загрузка оригинала…" : "Кодировка"}</option>
                <option value="auto">Определить автоматически</option>
                <option value="windows-1251">Кириллица · Windows-1251</option>
                <option value="koi8-r">Кириллица · KOI8-R</option>
                <option value="iso-8859-5">Кириллица · ISO-8859-5</option>
                <option value="utf-8">UTF-8</option>
              </select>
            )}
            {showHtml && (
              <button
                type="button"
                onClick={() => setOriginalColorsId(originalColors ? null : header.id)}
                className="ml-auto shrink-0 rounded border border-slate-700 px-2 py-0.5 text-[11px] text-slate-400 hover:bg-slate-800 hover:text-slate-200"
              >
                {originalColors ? "Тёмный фон" : "Исходные цвета"}
              </button>
            )}
            {hasHtml && hasPlain && (
              <button
                type="button"
                onClick={() => setPreferPlain((v) => !v)}
                className="shrink-0 rounded border border-slate-700 px-2 py-0.5 text-[11px] text-slate-400 hover:bg-slate-800 hover:text-slate-200"
              >
                {preferPlain ? "Показать HTML" : "Показать текст"}
              </button>
            )}
          </div>

          <dl className="mt-3 grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 text-xs">
            <dt className="text-slate-500">От:</dt>
            <dd className="font-medium text-slate-200">
              {header.from_addr || "Неизвестно"}
            </dd>

            {toList.length > 0 && (
              <>
                <dt className="text-slate-500">Кому:</dt>
                <dd className="text-slate-300">
                  {toList
                    .map((a) => (a.name ? `${a.name} <${a.email}>` : a.email))
                    .join(", ")}
                </dd>
              </>
            )}

            {ccList.length > 0 && (
              <>
                <dt className="text-slate-500">Копия:</dt>
                <dd className="text-slate-300">
                  {ccList
                    .map((a) => (a.name ? `${a.name} <${a.email}>` : a.email))
                    .join(", ")}
                </dd>
              </>
            )}

            <dt className="text-slate-500">Дата:</dt>
            <dd className="text-slate-400">
              {new Date(header.date_ts * 1000).toLocaleString("ru-RU")}
            </dd>
          </dl>

          {/* Message Tags Bar (SPEC.md §11) */}
          <div className="mt-3 flex flex-wrap items-center gap-1.5">
            {messageTags.map((tag) => (
              <span
                key={tag.id}
                className="inline-flex items-center gap-1 rounded-full border border-slate-700 bg-slate-900 px-2 py-0.5 text-[11px] font-medium text-slate-200"
              >
                <span
                  className="h-2 w-2 rounded-full"
                  style={{ backgroundColor: tag.color }}
                  aria-hidden="true"
                />
                <span>{tag.name}</span>
                <button
                  type="button"
                  onClick={() => onRemoveTag(header.id, tag.id)}
                  aria-label={`Снять метку ${tag.name}`}
                  className="ml-0.5 text-slate-400 hover:text-rose-400"
                >
                  <X className="h-3 w-3" aria-hidden="true" />
                </button>
              </span>
            ))}

            <div className="relative">
              <button
                type="button"
                onClick={() => setShowTagMenu((v) => !v)}
                aria-expanded={showTagMenu}
                className="inline-flex items-center gap-1 rounded-full border border-dashed border-slate-700 px-2 py-0.5 text-[11px] text-slate-400 transition hover:border-blue-500 hover:text-blue-300"
              >
                <Plus className="h-3 w-3" aria-hidden="true" />
                <span>Метка</span>
              </button>

              {showTagMenu && (
                <div className="absolute top-full left-0 z-30 mt-1 w-52 rounded-lg border border-slate-700 bg-slate-900 p-2 shadow-xl">
                  {allTags.length > 0 && (
                    <div className="mb-2 max-h-32 space-y-0.5 overflow-y-auto">
                      {allTags.map((t) => (
                        <button
                          key={t.id}
                          type="button"
                          onClick={() => {
                            onAddTag(header.id, t.name, t.color);
                            setShowTagMenu(false);
                          }}
                          className="flex w-full items-center gap-2 rounded px-2 py-1 text-left text-xs text-slate-200 hover:bg-slate-800"
                        >
                          <TagIcon
                            className="h-3 w-3 shrink-0"
                            style={{ color: t.color }}
                            aria-hidden="true"
                          />
                          <span className="truncate">{t.name}</span>
                        </button>
                      ))}
                    </div>
                  )}

                  <form
                    onSubmit={(e) => {
                      e.preventDefault();
                      const clean = customTagInput.trim();
                      if (!clean) return;
                      onAddTag(header.id, clean, "#3b82f6");
                      setCustomTagInput("");
                      setShowTagMenu(false);
                    }}
                    className="flex items-center gap-1"
                  >
                    <input
                      type="text"
                      value={customTagInput}
                      onChange={(e) => setCustomTagInput(e.target.value)}
                      placeholder="Новая метка..."
                      className="min-w-0 flex-1 rounded border border-slate-700 bg-slate-950 px-2 py-1 text-xs text-slate-100 focus:border-blue-500 focus:outline-none"
                    />
                    <button
                      type="submit"
                      className="rounded bg-blue-600 px-2 py-1 text-[11px] font-medium text-white hover:bg-blue-500"
                    >
                      +
                    </button>
                  </form>
                </div>
              )}
            </div>
          </div>
        </div>

        {/* Cryptographic Security Badge (PGP / S/MIME, SPEC.md §12) */}
        {cryptoStatus && cryptoStatus.scheme !== "none" && (
          <section
            role="status"
            aria-label="Статус криптозащиты письма"
            className="mb-4 flex flex-wrap items-center gap-2 rounded-lg border border-emerald-500/35 bg-emerald-950/25 px-3.5 py-2 text-xs text-emerald-100"
          >
            {cryptoStatus.is_encrypted ? (
              <Lock className="h-4 w-4 shrink-0 text-emerald-400" aria-hidden="true" />
            ) : (
              <ShieldCheck className="h-4 w-4 shrink-0 text-emerald-400" aria-hidden="true" />
            )}
            <span className="rounded bg-emerald-500/20 px-1.5 py-0.5 font-mono text-[10px] font-semibold uppercase text-emerald-300">
              {cryptoStatus.scheme === "pgp" ? "OpenPGP" : "S/MIME"}
            </span>
            <span className="text-emerald-200">{cryptoStatus.summary}</span>
          </section>
        )}

        {/* Inline RFC 5545 .ics Calendar Invitation Banner (SPEC.md §5 Stage 4) */}
        {icsInvites.length > 0 && (
          <section
            aria-label="Приглашение на встречу"
            className="mb-4 space-y-2 rounded-lg border border-blue-500/35 bg-blue-950/25 p-3.5 text-xs"
          >
            {icsInvites.map((ev) => (
              <div
                key={ev.uid}
                className="flex flex-wrap items-start justify-between gap-3"
              >
                <div className="min-w-0 flex-1 space-y-1">
                  <div className="flex items-center gap-1.5 font-semibold text-blue-200">
                    <Calendar className="h-4 w-4 shrink-0 text-blue-400" aria-hidden="true" />
                    <span className="truncate">{ev.summary}</span>
                  </div>
                  <div className="flex flex-wrap items-center gap-x-3 gap-y-0.5 text-[11px] text-slate-300">
                    <span className="inline-flex items-center gap-1">
                      <Clock className="h-3 w-3 text-slate-400" aria-hidden="true" />
                      {formatEventDateTimeRange(ev.start_ts, ev.end_ts, ev.all_day)}
                    </span>
                    {ev.location && (
                      <span className="inline-flex items-center gap-1">
                        <MapPin className="h-3 w-3 text-slate-400" aria-hidden="true" />
                        {ev.location}
                      </span>
                    )}
                  </div>
                  {ev.organizer && (
                    <div className="text-[11px] text-slate-400">
                      Организатор: {ev.organizer}
                    </div>
                  )}
                </div>

                <div className="flex flex-wrap items-center gap-1.5">
                  <button
                    type="button"
                    onClick={() => onRespondIcsInvite(header.id, "accepted")}
                    className="inline-flex items-center gap-1 rounded-md bg-emerald-600/85 px-2.5 py-1 text-[11px] font-medium text-white transition hover:bg-emerald-500"
                  >
                    <Check className="h-3 w-3" aria-hidden="true" />
                    Принять
                  </button>
                  <button
                    type="button"
                    onClick={() => onRespondIcsInvite(header.id, "tentative")}
                    className="inline-flex items-center gap-1 rounded-md border border-amber-500/40 bg-amber-950/50 px-2.5 py-1 text-[11px] text-amber-200 transition hover:bg-amber-900/60"
                  >
                    <HelpCircle className="h-3 w-3" aria-hidden="true" />
                    Под вопросом
                  </button>
                  <button
                    type="button"
                    onClick={() => onRespondIcsInvite(header.id, "declined")}
                    className="inline-flex items-center gap-1 rounded-md border border-rose-500/40 bg-rose-950/50 px-2.5 py-1 text-[11px] text-rose-200 transition hover:bg-rose-900/60"
                  >
                    <X className="h-3 w-3" aria-hidden="true" />
                    Отклонить
                  </button>
                </div>
              </div>
            ))}
          </section>
        )}

        {/* Attachments */}
        {attachments.length > 0 && (
          <section
            aria-label="Вложения"
            className="mb-4 rounded-lg border border-slate-800 bg-slate-900/50 p-3"
          >
            <div className="mb-2 flex items-center gap-1.5 text-xs font-medium text-slate-300">
              <Paperclip className="h-3.5 w-3.5 text-slate-400" aria-hidden="true" />
              <span>Вложения ({attachments.length})</span>
            </div>
            <ul className="flex flex-wrap gap-2">
              {attachments.map((att) => (
                <li key={att.id} className="inline-flex items-stretch overflow-hidden rounded-md border border-slate-700 bg-slate-950">
                  <button
                    type="button"
                    onClick={() => onOpenAttachment(att)}
                    title={"Открыть " + att.filename}
                    className="inline-flex items-center gap-2 px-2.5 py-1.5 text-xs text-blue-200 transition hover:bg-slate-800"
                  >
                    <Paperclip className="h-3.5 w-3.5 text-blue-400" aria-hidden="true" />
                    <span className="max-w-[200px] truncate font-medium">
                      {att.filename}
                    </span>
                    <span className="text-[11px] text-slate-400">
                      {formatBytes(att.size_bytes)}
                    </span>
                  </button>
                  <CopyAttachment file={att} id={att.id}/>
                  <button type="button" title="Открыть в Windows" aria-label={"Открыть в Windows " + att.filename}
                    onClick={() => onOpenAttachment(att, true)}
                    className="border-l border-slate-700 px-2 text-blue-300 hover:bg-slate-800">
                    <ExternalLink size={15}/>
                  </button>
                  <button type="button" title={"Сохранить " + att.filename}
                    aria-label={"Сохранить " + att.filename} onClick={() => onSaveAttachment(att)}
                    className="border-l border-slate-700 px-2 text-slate-300 hover:bg-slate-800">
                    <Download size={15}/>
                  </button>
                </li>
              ))}
            </ul>
          </section>
        )}

        {/* Message Body */}
        {showHtml && body?.text_html_sanitized ? (
          <SafeHtmlFrame
            attachments={attachments}
            messageId={header.id}
            senderEmail={senderEmail}
            html={body.text_html_sanitized}
            originalColors={originalColors}
            allowExternalImages={allowExternalImages}
            highlightTerms={highlightTerms}
            onAllowForMessage={() => onAllowImagesForMessage(header.id)}
            onAllowForSender={() => onAllowImagesForSender(senderEmail)}
          />
        ) : hasPlain && body?.text_plain ? (
          <div className="rounded-lg border border-slate-800 bg-slate-900/40 p-4">
            <pre className="whitespace-pre-wrap font-sans text-sm leading-relaxed text-slate-200">
              <HighlightText text={body.text_plain} terms={highlightTerms} />
            </pre>
          </div>
        ) : (
          <p className="text-xs text-slate-500">Содержимое письма отсутствует.</p>
        )}
        </article>

        {showSenderHistory && (
          <aside
            aria-label="История переписки с отправителем"
            className="flex w-72 shrink-0 flex-col border-l border-slate-800 bg-slate-900/40 text-xs"
          >
            <div className="flex items-center justify-between border-b border-slate-800 px-3.5 py-2.5">
              <div className="min-w-0">
                <div className="truncate font-semibold text-slate-200">
                  {extractSenderDisplay(header.from_addr)}
                </div>
                <div className="truncate text-[11px] text-slate-400">
                  {senderEmail}
                </div>
              </div>
              <button
                type="button"
                onClick={onToggleSenderHistory}
                aria-label="Закрыть панель истории"
                className="rounded p-1 text-slate-400 hover:bg-slate-800 hover:text-slate-100"
              >
                <X className="h-3.5 w-3.5" aria-hidden="true" />
              </button>
            </div>

            <div className="flex-1 space-y-4 overflow-y-auto p-3">
              {senderHistoryLoading ? (
                <p className="text-slate-400">Загрузка истории...</p>
              ) : !senderHistory ? (
                <p className="text-slate-500">Нет данных по отправителю.</p>
              ) : (
                <>
                  <section>
                    <h3 className="mb-1.5 text-[11px] font-semibold tracking-wider text-slate-400 uppercase">
                      Письма ({senderHistory.total_messages})
                    </h3>
                    <ul className="space-y-1">
                      {senderHistory.messages.map((m) => (
                        <li key={m.id}>
                          <button
                            type="button"
                            onClick={() => onSelectMessage(m.id)}
                            className={`flex w-full flex-col rounded-md px-2 py-1.5 text-left transition ${
                              m.id === header.id
                                ? "bg-blue-600/20 text-blue-200"
                                : "text-slate-300 hover:bg-slate-800/80"
                            }`}
                          >
                            <span className="truncate font-medium">
                              {m.subject || "(Без темы)"}
                            </span>
                            <span className="text-[10px] text-slate-500">
                              {formatMessageDate(m.date_ts)}
                            </span>
                          </button>
                        </li>
                      ))}
                    </ul>
                  </section>

                  <section>
                    <h3 className="mb-1.5 text-[11px] font-semibold tracking-wider text-slate-400 uppercase">
                      Файлы ({senderHistory.attachments.length})
                    </h3>
                    {senderHistory.attachments.length === 0 ? (
                      <p className="text-[11px] text-slate-500">
                        Общих вложений пока нет.
                      </p>
                    ) : (
                      <ul className="space-y-1">
                        {senderHistory.attachments.map((att) => (
                          <li key={att.id} className="flex items-center gap-1">
                            <CopyAttachment file={att} id={att.id}/>
                            <button type="button" title="Открыть в Windows" aria-label={"Открыть в Windows " + att.filename}
                              className="p-1 text-blue-300" onClick={() => onOpenAttachment(att, true)}>
                              <ExternalLink size={15}/>
                            </button>
                            <button
                              type="button"
                              onClick={() => onDownloadHistoryAttachment(att)}
                              className="flex w-full items-center gap-2 rounded-md border border-slate-800 bg-slate-950/60 px-2 py-1.5 text-left text-slate-200 transition hover:border-blue-500/60 hover:bg-slate-900"
                            >
                              <Download
                                className="h-3 w-3 shrink-0 text-blue-400"
                                aria-hidden="true"
                              />
                              <span className="min-w-0 flex-1 truncate">
                                {att.filename}
                              </span>
                              <span className="shrink-0 text-[10px] text-slate-500">
                                {formatBytes(att.size_bytes)}
                              </span>
                            </button>
                          </li>
                        ))}
                      </ul>
                    )}
                  </section>
                </>
              )}
            </div>
          </aside>
        )}
      </div>
    </main>
  );
}
