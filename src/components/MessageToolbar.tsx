import { useId, useRef, type ReactNode } from "react";
import {
  CheckSquare, Clock, Download, Ellipsis, Eye, FileEdit, Filter, FolderInput, Forward,
  History, Mail, MailOpen, Maximize2, Paperclip, Pin, Reply, ReplyAll, ShieldAlert,
  Star, Trash2, Unlock, Zap, type LucideIcon,
} from "lucide-react";
import { buildReplyRecipients, resolveToolbarReadToggle } from "../lib/reader";
import type { ReadingPaneProps } from "./ReadingPane";
import type { MessageDetail } from "../types/mail";

function ActionMenu({ title, icon: Icon, children, active, label }: {
  title: string; icon: LucideIcon; children: ReactNode; active?: boolean; label?: string;
}) {
  const id = useId();
  const panel = useRef<HTMLDivElement>(null);
  return <>
    <button type="button" title={title} aria-label={title} popoverTarget={id}
      className={active ? "text-blue-300 bg-blue-500/15" : ""}
      onClick={event => {
        const rect = event.currentTarget.getBoundingClientRect();
        if (panel.current) {
          panel.current.style.top = rect.bottom + 5 + "px";
          panel.current.style.left = Math.max(6, Math.min(rect.left, window.innerWidth - 246)) + "px";
        }
      }}>
      <Icon size={16}/>{label && <span className="more-label">{label}</span>}
    </button>
    <div popover="auto" id={id} ref={panel} aria-label={title}
      className="mail-actions fixed inset-auto m-0 max-h-[calc(100vh-70px)] w-60 overflow-y-auto rounded-lg border border-slate-700 bg-slate-900 p-1.5 text-xs text-slate-200 shadow-xl shadow-black/40"
      onClick={event => {
        if ((event.target as Element).closest("button")) event.currentTarget.hidePopover();
      }}
      onKeyDown={event => {
        if (!["ArrowDown", "ArrowUp"].includes(event.key) || event.target instanceof HTMLSelectElement) return;
        event.preventDefault();
        const actions = Array.from(event.currentTarget.querySelectorAll<HTMLElement>("button,select"));
        const index = actions.indexOf(event.target as HTMLElement);
        const next = index < 0 ? 0 : (index + (event.key === "ArrowDown" ? 1 : -1) + actions.length) % actions.length;
        actions[next]?.focus();
      }}>
      {children}
    </div>
  </>;
}

type Props = ReadingPaneProps & {
  onDecrypt: () => Promise<void>;
  detail: MessageDetail;
  showHtml: boolean;
  originalColors: boolean;
  toggleColors: () => void;
  toggleFormat: () => void;
};

export function MessageToolbar({
  detail, account, folders, quickActions, threadMessages, threadMode, scopedFolderIds, isDraftMessage, onEditDraft, onReply, onForward, onToggleRead, onTogglePin, onToggleFlag,
  onSnooze, onMoveMessage, onRunQuickAction, onOpenQuickActionsManager, onPopOut,
  onDeleteMessage, onCreateFilter, onCreateTaskFromEmail, onToggleWatchThread, isThreadWatched,
  onToggleSenderHistory, showSenderHistory, onExportEml, decoding, onDecode, onDecrypt,
  showHtml, originalColors, toggleColors, toggleFormat,
}: Props) {
  const { header: h, body } = detail;
  const readToggle = resolveToolbarReadToggle(h, threadMessages, threadMode, scopedFolderIds);
  const pinLabel = h.is_pinned ? "Открепить" : "Закрепить";
  const thread = h.thread_id;
  const replyInfo = buildReplyRecipients(h, account?.email ?? "", "all");
  const repliesToMany = replyInfo.to.length + replyInfo.cc.length > 1 || replyInfo.cc.length > 0;
  return <header aria-label="Действия с письмом" className="message-toolbar flex shrink-0 items-center border-b border-slate-800 bg-slate-900/80 text-xs text-slate-300">
    {isDraftMessage && onEditDraft && (
      <button type="button" title="Продолжить редактирование черновика" aria-label="Изменить черновик" onClick={() => onEditDraft(detail)}
        className="reply-action bg-blue-600 font-medium text-white">
        <FileEdit size={16}/><span>Изменить</span>
      </button>
    )}
    <button type="button" title={repliesToMany ? "Ответить всем (R)" : "Ответить (R)"} aria-label={repliesToMany ? "Ответить всем" : "Ответить"} onClick={() => onReply(detail, "all")}
      className={isDraftMessage && onEditDraft ? "forward-action bg-slate-800 text-slate-100" : "reply-action bg-blue-600 font-medium text-white"}>
      {repliesToMany ? <ReplyAll size={16}/> : <Reply size={16}/>}<span>Ответить</span>
    </button>
    <button type="button" title="Переслать (F)" aria-label="Переслать" onClick={() => onForward(detail)}
      className="forward-action bg-slate-800 text-slate-100">
      <Forward size={16}/><span>Переслать</span>
    </button>
    <button type="button" title="Переслать как вложение (.eml)" aria-label="Переслать как вложение" onClick={() => onForward(detail,true)}>
      <Paperclip size={16}/><span className="wide-label">Как вложение</span>
    </button>
    {detail.header.is_encrypted && (
      <button type="button" title="Расшифровать" aria-label="Расшифровать" onClick={() => onDecrypt()}>
        <Unlock size={16}/><span className="wide-label">Расшифровать</span>
      </button>
    )}
    <i aria-hidden="true"/>
    <button type="button" title={readToggle.title} aria-label={readToggle.title} onClick={() => onToggleRead(readToggle.targetIds, readToggle.nextRead)}>
      {readToggle.nextRead ? <MailOpen size={16}/> : <Mail size={16}/>}
      <span className="wide-label">{readToggle.shortLabel}</span>
    </button>
    <button type="button" title="Флаг" aria-label="Флаг" aria-pressed={h.is_flagged} onClick={() => onToggleFlag(h.id,!h.is_flagged)}>
      <Star size={16} className={h.is_flagged ? "fill-amber-400 text-amber-400" : ""}/>
    </button>
    <button type="button" title={pinLabel} aria-label={pinLabel} aria-pressed={h.is_pinned} onClick={() => onTogglePin(h.id,!h.is_pinned)}>
      <Pin size={16} className={h.is_pinned ? "text-blue-300 fill-blue-400/40" : ""}/>
    </button>
    <ActionMenu title="Отложить" icon={Clock} active={!!h.snoozed_until_ts}>
      {[1,4,24].map(hours => <button key={hours} type="button" onClick={() => onSnooze(h.id, Math.floor(Date.now()/1000) + hours*3600)}>
        {hours === 1 ? "На 1 час" : hours === 4 ? "На 4 часа" : "До завтра (+24 ч)"}
      </button>)}
      {h.snoozed_until_ts != null && <button type="button" onClick={() => onSnooze(h.id,null)}>Снять отложение</button>}
    </ActionMenu>
    {folders.length > 1 && <label title="Переместить в папку" className="relative focus-within:ring-2 focus-within:ring-blue-500">
      <FolderInput size={16}/><span className="move-label">Переместить</span>
      <select aria-label="Переместить в папку" className="absolute inset-0 w-full cursor-pointer opacity-0" value={h.folder_id}
        onChange={event => {
          if (event.target.value && event.target.value !== h.folder_id) onMoveMessage(h.id,event.target.value);
        }}>
        {folders.map(f => <option key={f.id} value={f.id} disabled={f.id === h.folder_id}>{f.name}</option>)}
      </select>
    </label>}
    <ActionMenu title="Макросы" icon={Zap} label="Макросы">
      {quickActions.map(action => <button type="button" key={action.id} onClick={() => onRunQuickAction(action.id,h.id)}>
        <span className="truncate">{action.name}</span>
        {action.shortcut_slot && <kbd className="ml-auto text-[10px]">Ctrl+Shift+{action.shortcut_slot}</kbd>}
      </button>)}
      <button type="button" className="text-blue-300" onClick={onOpenQuickActionsManager}>Настроить макросы…</button>
    </ActionMenu>
    <div className="flex-1"/>
    {onPopOut && <button type="button" title="Открыть в отдельном окне (Enter)" aria-label="Открыть в отдельном окне" onClick={() => onPopOut(h.id)}>
      <Maximize2 size={15}/><span className="window-label">В окно</span>
    </button>}
    <button type="button" title="Удалить (Delete)" aria-label="Удалить" onClick={() => onDeleteMessage(h.id,false)} className="text-rose-300">
      <Trash2 size={16}/><span className="wide-label">Удалить</span>
    </button>
    <ActionMenu title="Ещё" icon={Ellipsis} label="Ещё" active={showSenderHistory || isThreadWatched}>
      {replyInfo.canReplySenderOnly && (
        <button type="button" onClick={() => onReply(detail, "sender")}>
          <Reply/>Ответить только отправителю
        </button>
      )}
      <button type="button" onClick={() => onCreateFilter(false)}><Filter/>Создать фильтр…</button>
      <button type="button" onClick={() => onCreateFilter(true)}><ShieldAlert className="text-amber-300"/>Правило для спама…</button>
      <button type="button" onClick={() => onCreateTaskFromEmail(detail)}><CheckSquare/>Создать задачу</button>
      {thread && <button type="button" aria-pressed={isThreadWatched}
        onClick={() => onToggleWatchThread(h.account_id,thread,h.subject,!isThreadWatched)}>
        <Eye/>{isThreadWatched ? "Не следить за цепочкой" : "Следить за цепочкой"}
      </button>}
      <button type="button" aria-pressed={showSenderHistory} onClick={onToggleSenderHistory}>
        <History/>{showSenderHistory ? "Скрыть историю" : "История переписки"}
      </button>
      <button type="button" onClick={() => onExportEml(h.id)}><Download/>Сохранить письмо (.eml)</button>
      {(showHtml || h.remote_uid != null || body?.text_html_sanitized?.trim()) && <hr className="my-1 border-slate-700"/>}
      {showHtml && <button type="button" onClick={toggleColors}>{originalColors ? "Тёмный фон" : "Исходные цвета"}</button>}
      {body?.text_html_sanitized?.trim() && body.text_plain?.trim() &&
        <button type="button" onClick={toggleFormat}>{showHtml ? "Показать текст" : "Показать HTML"}</button>}
      {h.remote_uid != null && <select aria-label="Кодировка письма" title="Заново загрузить оригинал с сервера"
        value="" disabled={decoding} onChange={event => {
          event.currentTarget.closest<HTMLElement>("[popover]")?.hidePopover();
          onDecode(h.id,event.target.value);
        }} className="w-full rounded bg-slate-800 p-2">
        <option disabled value="">{decoding ? "Загрузка оригинала…" : "Кодировка письма"}</option>
        <option value="auto">Определить автоматически</option>
        <option value="windows-1251">Кириллица · Windows-1251</option>
        <option value="koi8-r">Кириллица · KOI8-R</option>
        <option value="iso-8859-5">Кириллица · ISO-8859-5</option>
        <option value="utf-8">UTF-8</option>
      </select>}
    </ActionMenu>
  </header>;
}
