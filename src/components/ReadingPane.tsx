import { useState, useCallback, useEffect, useRef } from "react";
import { CopyAttachment } from "./CopyAttachment";
import { MessageToolbar } from "./MessageToolbar";
import {
  Calendar, Check, ChevronDown, ChevronLeft, ChevronRight, Clock, Download, ExternalLink,
  HelpCircle, Layers, Lock, Mail, MapPin, Paperclip, Plus, ShieldCheck, Tag as TagIcon, X,
  Unlock,
} from "lucide-react";
import { formatCommandError, mailApi } from "../lib/tauriApi";
import type { ReplyScope } from "../lib/reader";

import { formatEventDateTimeRange } from "../lib/calendarUtils";

import {
  extractEmailAddress,
  extractSenderDisplay,
  formatBytes,
  formatMessageDate,
  parseAddressJson,
} from "../lib/searchUtils";
import type {
  Account,
  AllAttachmentItem,
  Attachment,
  Folder,
  MessageCryptoStatus,
  OpenedMessage,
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

export interface ReadingPaneProps {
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
  scopedFolderIds?: string[];
  threadExpanded: boolean;
  onToggleThreadExpanded: () => void;
  icsInvites: ParsedIcsEvent[];
  cryptoStatus: MessageCryptoStatus | null;
  senderHistory: SenderHistoryReport | null;
  senderHistoryLoading: boolean;
  showSenderHistory: boolean;
  isThreadWatched: boolean;
  allowExternalImages: boolean;
  account: Account | null;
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
  isDraftMessage?: boolean;
  onEditDraft?: (detail: MessageDetail) => void;
  onMailto: (href: string, accountId: string) => void;
  onReply: (detail: MessageDetail, scope?: ReplyScope) => void;
  onForward: (detail: MessageDetail, asAttachment?: boolean) => void;
  onToggleRead: (messageIds: string | string[], nextRead: boolean) => void;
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
  onEscape?: () => void;
}

export function ReadingPane(props: ReadingPaneProps) {
  const {
    detail, isLoading, allTags, messageTags, highlightTerms, threadMessages, threadMode,
    threadExpanded, onToggleThreadExpanded, icsInvites,
    cryptoStatus: detected, senderHistory, senderHistoryLoading, showSenderHistory, allowExternalImages, account,
    onToggleSenderHistory, onSelectMessage, onDownloadHistoryAttachment, onRespondIcsInvite,
    onAddTag, onRemoveTag, onOpenAttachment, onSaveAttachment, onAllowImagesForMessage, onAllowImagesForSender,
    onEscape,
  } = props;
  const [preferPlainId, setPreferPlainId] = useState<string | null>(null);
  const [originalColorsId, setOriginalColorsId] = useState<string | null>(null);
  const [showTagMenu, setShowTagMenu] = useState(false);
  const [customTagInput, setCustomTagInput] = useState("");
  const [opened, setOpened] = useState<(OpenedMessage & { id: string }) | null>(null);
  const pendingRequest = useRef(0);
  const [isDecrypting, setIsDecrypting] = useState(false);
  const [decryptError, setDecryptError] = useState<string | null>(null);
  const autoDecryptAttemptedIdRef = useRef<string | null>(null);
  const articleRef = useRef<HTMLElement | null>(null);
  const threadListRef = useRef<HTMLUListElement | null>(null);

  const messageId = detail?.header.id ?? null;

  useEffect(() => {
    pendingRequest.current++;
    autoDecryptAttemptedIdRef.current = null;
    setOpened(null);
    setDecryptError(null);
    setIsDecrypting(false);
    setShowTagMenu(false);
    setCustomTagInput("");
    articleRef.current?.scrollTo({ top: 0 });
  }, [messageId]);

  useEffect(() => {
    if (!threadExpanded || !messageId) return;
    const active = threadListRef.current?.querySelector<HTMLElement>('[aria-current="true"]');
    active?.scrollIntoView({ block: "nearest" });
  }, [threadExpanded, messageId, threadMessages.length]);

  const openedMessage = opened?.id === messageId ? opened : null;
  const cryptoStatus = openedMessage?.status ?? detected;
  const openProtected = useCallback(async (verify: boolean) => {
    if (!messageId) return;
    const token = ++pendingRequest.current;
    setIsDecrypting(true);
    setDecryptError(null);
    setOpened(null);
    try {
      const result = await mailApi.decryptMessage(messageId, verify);
      if (token === pendingRequest.current) setOpened({ ...result, id: messageId });
    } catch (err) {
      if (token === pendingRequest.current) setDecryptError(formatCommandError(err));
    } finally {
      if (token === pendingRequest.current) setIsDecrypting(false);
    }
  }, [messageId]);
  const handleDecrypt = () => {
    autoDecryptAttemptedIdRef.current = messageId;
    return openProtected(true);
  };

  useEffect(() => {
    if (!messageId || !account || !detected || autoDecryptAttemptedIdRef.current === messageId) return;
    if (detected.is_encrypted ? account.auto_decrypt : detected.is_signed && account.auto_verify) {
      autoDecryptAttemptedIdRef.current = messageId;
      void openProtected(account.auto_verify);
    }
  }, [messageId, detected, account, openProtected]);

  const handleFrameEscape = useCallback(() => {
    if (showTagMenu) {
      setShowTagMenu(false);
      return;
    }
    onEscape?.();
  }, [showTagMenu, onEscape]);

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

  const { header, body } = detail;
  const attachments = openedMessage ? [] : detail.attachments;
  const actionLabel = isDecrypting ? "Открытие…" : cryptoStatus?.is_encrypted && !openedMessage ? "Расшифровать" : "Проверить подпись";
  const senderEmail = extractEmailAddress(header.from_addr);
  const toList = parseAddressJson(header.to_addrs_json);
  const ccList = parseAddressJson(header.cc_addrs_json);
  const decryptedHtml = openedMessage ? openedMessage.text_html : body?.text_html_sanitized;
  const decryptedPlain = openedMessage ? openedMessage.text_plain : body?.text_plain;
  const hasHtml = Boolean(decryptedHtml?.trim());
  const hasPlain = Boolean(decryptedPlain?.trim());
  const preferPlain = preferPlainId === header.id;
  const showHtml = hasHtml && (!preferPlain || !hasPlain);
  const originalColors = originalColorsId === header.id;

  const position = threadMessages.findIndex(message => message.id === header.id);

  return (
    <main className="mail-reader flex min-w-0 flex-1 flex-col bg-slate-950">
      <MessageToolbar key={header.id} {...props} detail={detail} showHtml={showHtml}
        originalColors={originalColors}
        toggleColors={() => setOriginalColorsId(originalColors ? null : header.id)}
        toggleFormat={() => setPreferPlainId(showHtml ? header.id : null)}
        onDecrypt={handleDecrypt} />

      <div className="relative flex min-h-0 flex-1 overflow-hidden">
        <article ref={articleRef} className="min-w-0 flex-1 overflow-y-auto px-6 py-4">
        {threadMode && threadMessages.length > 1 && (
          <section aria-label="Цепочка писем" className="relative mb-3 rounded-lg border border-slate-800 bg-slate-900/60">
            <button
              type="button"
              aria-expanded={threadExpanded}
              onClick={onToggleThreadExpanded}
              className="flex w-full cursor-pointer items-center gap-2 rounded-lg px-3 py-2 pr-20 text-left text-xs text-blue-200 hover:bg-slate-800/60"
            >
              <Layers size={15} />
              <span>Цепочка</span>
              <span className="text-slate-400">
                {position >= 0 ? `${position + 1} из ${threadMessages.length}` : threadMessages.length}
              </span>
              <ChevronDown
                size={14}
                className={`transition-transform ${threadExpanded ? "rotate-180" : ""}`}
              />
            </button>
            {threadExpanded && (
              <ul
                ref={threadListRef}
                className="max-h-48 space-y-0.5 overflow-y-auto border-t border-slate-800 p-1"
              >
              {threadMessages.map((tm) => {
                const isCurrent = tm.id === header.id;
                return (
                  <li key={tm.id}>
                    <button
                      type="button"
                      onClick={() => onSelectMessage(tm.id)}
                      aria-current={isCurrent}
                      className={`flex w-full items-center justify-between gap-2 rounded-md px-2.5 py-1.5 text-left text-xs transition ${
                        isCurrent
                          ? "bg-blue-600/20 font-medium text-blue-200"
                          : !tm.is_read
                            ? "font-semibold text-blue-100 hover:bg-slate-800/80"
                            : "text-slate-300 hover:bg-slate-800/80"
                      }`}
                    >
                      <span className="flex min-w-0 items-center gap-2">
                        <span
                          className={`h-1.5 w-1.5 shrink-0 rounded-full ${
                            tm.is_read ? "bg-transparent" : "bg-blue-400"
                          }`}
                          aria-hidden="true"
                        />
                        <span className="truncate">
                          {extractSenderDisplay(tm.from_addr)} — {tm.snippet || tm.subject}
                        </span>
                      </span>
                      <time className="shrink-0 text-[11px] text-slate-400">
                        {formatMessageDate(tm.date_ts)}
                      </time>
                    </button>
                  </li>
                );
              })}
              </ul>
            )}
            {position >= 0 && <div className="absolute top-0 right-1 flex h-8 items-center">
              {[-1, 1].map(step => {
                const neighbor = threadMessages[position + step];
                const label = step < 0 ? "Предыдущее письмо в цепочке" : "Следующее письмо в цепочке";
                return <button type="button" key={step} disabled={!neighbor} title={label} aria-label={label}
                  onClick={() => onSelectMessage(neighbor.id)}
                  className="rounded px-2 py-1 text-slate-300 hover:bg-slate-700 disabled:pointer-events-none disabled:opacity-30">
                  {step < 0 ? <ChevronLeft size={16}/> : <ChevronRight size={16}/>}
                </button>;
              })}
            </div>}
          </section>
        )}

        <div className="mb-3 border-b border-slate-800 pb-3">
          <h2 className="text-lg font-semibold leading-snug tracking-tight text-slate-50 [overflow-wrap:anywhere]">
            <HighlightText text={header.subject || "(Без темы)"} terms={highlightTerms}/>
          </h2>
          <dl className="mt-2 grid grid-cols-[auto_minmax(0,1fr)] gap-x-3 gap-y-1 text-xs [overflow-wrap:anywhere]">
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
          <div className="mt-2 flex flex-wrap items-center gap-1.5">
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

            <div className="relative"
              onBlur={event => {
                if (!event.currentTarget.contains(event.relatedTarget)) setShowTagMenu(false);
              }}
              onKeyDown={event => {
                if (event.key === "Escape" && showTagMenu) {
                  event.preventDefault();
                  event.stopPropagation();
                  setShowTagMenu(false);
                }
              }}>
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
            className="mb-4 flex flex-wrap items-center gap-2 rounded-lg border border-slate-600 bg-slate-900 px-3.5 py-2 text-xs text-slate-200"
          >
            {cryptoStatus.is_encrypted ? (
              <Lock className="h-4 w-4 shrink-0 text-slate-300" aria-hidden="true" />
            ) : (
              <ShieldCheck className="h-4 w-4 shrink-0 text-slate-300" aria-hidden="true" />
            )}
            <span className="rounded bg-slate-800 px-1.5 py-0.5 font-mono text-[10px] font-semibold uppercase">
              {cryptoStatus.scheme === "pgp" ? "OpenPGP" : "S/MIME"}
            </span>
            {cryptoStatus.is_signed && (
              <>
                <span className={`rounded bg-slate-800 px-1.5 py-0.5 font-mono text-[10px] font-semibold ${
                  cryptoStatus.signature_state === "valid" ? "text-emerald-200" :
                  cryptoStatus.signature_state === "invalid" ? "text-rose-200" :
                  "text-amber-200"
                }`}>
                  {cryptoStatus.signature_state === "valid" ? "✓ Подпись верна" :
                  cryptoStatus.signature_state === "invalid" ? "✗ Подпись недействительна" :
                  cryptoStatus.signature_state === "unverified" ? "? Подпись не проверена" :
                  "—"}
                </span>
              </>
            )}
            {cryptoStatus.is_encrypted && <span>{openedMessage ? "Расшифровано" : "Зашифровано"}</span>}
            {cryptoStatus.signature_state === "unverified" && openedMessage && <span>Проверьте адрес отправителя и доверие к ключу или сертификату.</span>}
            {(!openedMessage || cryptoStatus.is_signed) && (
              <button
                type="button"
                onClick={handleDecrypt}
                disabled={isDecrypting}
                className="ml-auto inline-flex items-center gap-1.5 rounded-md bg-emerald-600/20 px-2 py-1 text-emerald-200 hover:bg-emerald-600/30 disabled:opacity-50 disabled:cursor-not-allowed transition"
                aria-label={actionLabel}
              >
                <Unlock className="h-3 w-3" aria-hidden="true" />
                <span className="text-[11px] font-medium">{actionLabel}</span>
              </button>
            )}
            {decryptError && (
              <span className="text-rose-200 text-xs">{decryptError}</span>
            )}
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

        {openedMessage && openedMessage.attachments.length > 0 && (
          <section aria-label="Вложения защищённого письма" className="mb-3 flex flex-wrap gap-2">
            {openedMessage.attachments.map((file, index) => (
              <button type="button" key={index} className="inline-flex items-center gap-2 rounded border border-slate-700 px-3 py-2 text-xs text-blue-200"
                onClick={() => {
                  const link = document.createElement("a");
                  link.href = URL.createObjectURL(new Blob([new Uint8Array(file.data)], { type: "application/octet-stream" }));
                  link.download = file.filename;
                  link.click();
                  setTimeout(() => URL.revokeObjectURL(link.href), 30000);
                }}>
                <Download size={15} />{file.filename} · {formatBytes(file.data.length)}
              </button>
            ))}
          </section>
        )}

        {/* Attachments */}
        {attachments.length > 0 && (
          <section
            aria-label="Вложения"
            className="mb-3"
          >
            <div className="sr-only">
              <Paperclip className="h-3.5 w-3.5 text-slate-400" aria-hidden="true" />
              <span>Вложения ({attachments.length})</span>
            </div>
            <ul className="flex flex-wrap gap-2">
              {attachments.map((att) => (
                <li key={att.id} className="inline-flex max-w-full items-stretch overflow-hidden rounded-md border border-slate-700 bg-slate-900 [&>button:not(:first-child)]:shrink-0">
                  <button
                    type="button"
                    onClick={() => onOpenAttachment(att)}
                    title={"Открыть " + att.filename}
                    className="inline-flex min-w-0 items-center gap-2 px-2.5 py-1.5 text-xs text-blue-200 transition hover:bg-slate-800"
                  >
                    <Paperclip className="h-3.5 w-3.5 text-blue-400" aria-hidden="true" />
                    <span className="max-w-[200px] truncate font-medium">
                      {att.filename}
                    </span>
                    <span className="shrink-0 text-[11px] text-slate-400">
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
        {showHtml && decryptedHtml ? (
          <SafeHtmlFrame
            key={openedMessage ? "protected" : "original"}
            attachments={openedMessage
              ? openedMessage.attachments.map(({ filename, content_id, content_type }, index) => ({
                  id: String(index), filename, content_id, content_type,
                }))
              : attachments}
            loadPart={openedMessage
              ? async id => new Uint8Array(openedMessage.attachments[Number(id)].data).buffer
              : undefined}
            messageId={header.id}
            senderEmail={senderEmail}
            html={decryptedHtml}
            originalColors={originalColors}
            allowExternalImages={allowExternalImages}
            highlightTerms={highlightTerms}
            onAllowForMessage={() => onAllowImagesForMessage(header.id)}
            onAllowForSender={() => onAllowImagesForSender(senderEmail)}
            onMailto={href => props.onMailto(href, header.account_id)}
            onEscape={handleFrameEscape}
          />
        ) : hasPlain && decryptedPlain ? (
          <div className="rounded-lg border border-slate-800 bg-slate-900/40 p-4">
            <pre className="whitespace-pre-wrap font-sans text-sm leading-relaxed text-slate-200 [overflow-wrap:anywhere]">
              <HighlightText text={decryptedPlain} terms={highlightTerms} />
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
