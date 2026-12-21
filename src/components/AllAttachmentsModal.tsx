import { useEffect, useRef, useState } from "react";
import { CopyAttachment } from "./CopyAttachment";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Database,
  Download,
  ExternalLink,
  FileSearch,
  Paperclip,
  Search,
  X,
} from "lucide-react";

import { classifyAttachmentCategory } from "../lib/commandPalette";
import {
  extractSenderDisplay,
  formatBytes,
  formatMessageDate,
} from "../lib/searchUtils";
import { isTauriRuntime, mailApi } from "../lib/tauriApi";
import type { Account, AllAttachmentItem } from "../types/mail";
import { HighlightText } from "./HighlightText";

interface AllAttachmentsModalProps {
  open: boolean;
  accounts: Account[];
  activeAccountId: string | null;
  onDownloadAttachment: (item: AllAttachmentItem) => void;
  onOpenAttachment: (item: AllAttachmentItem, windows?: boolean) => void;
  onJumpToMessage: (item: AllAttachmentItem) => void;
  onClose: () => void;
}

const EXT_FILTERS: ReadonlyArray<{ id: string; label: string }> = [
  { id: "", label: "Все" },
  { id: "pdf", label: "PDF" },
  { id: "images", label: "Изображения" },
  { id: "documents", label: "Документы" },
  { id: "archives", label: "Архивы" },
];

const SIZE_FILTERS: ReadonlyArray<{ bytes: number; label: string }> = [
  { bytes: 0, label: "Любой размер" },
  { bytes: 100 * 1024, label: "> 100 КБ" },
  { bytes: 1024 * 1024, label: "> 1 МБ" },
  { bytes: 5 * 1024 * 1024, label: "> 5 МБ" },
];

export function AllAttachmentsModal({
  open,
  accounts,
  activeAccountId,
  onDownloadAttachment,
  onOpenAttachment,
  onJumpToMessage,
  onClose,
}: AllAttachmentsModalProps) {
  const dialogRef = useRef<HTMLDialogElement | null>(null);
  const queryClient = useQueryClient();
  const [accountFilter, setAccountFilter] = useState<string>("");
  const [extensionFilter, setExtensionFilter] = useState<string>("");
  const [minSizeBytes, setMinSizeBytes] = useState<number>(0);
  const [queryInput, setQueryInput] = useState("");
  const [debouncedQuery, setDebouncedQuery] = useState("");
  const [fullTextMode, setFullTextMode] = useState(false);
  const [indexBanner, setIndexBanner] = useState<string | null>(null);

  useEffect(() => {
    const t = setTimeout(() => setDebouncedQuery(queryInput.trim()), 180);
    return () => clearTimeout(t);
  }, [queryInput]);

  useEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;
    if (open && !dialog.open) {
      if (accountFilter === "" && activeAccountId) {
        setAccountFilter("");
      }
      dialog.showModal();
    } else if (!open && dialog.open) {
      dialog.close();
    }
  }, [open, activeAccountId, accountFilter]);

  const useFtsSearch = fullTextMode && debouncedQuery.length > 0;

  const attachmentsQuery = useQuery({
    queryKey: [
      "allAttachments",
      accountFilter,
      extensionFilter,
      minSizeBytes,
      debouncedQuery,
    ],
    queryFn: () =>
      mailApi.listAllAttachments({
        account_id: accountFilter || null,
        extension: extensionFilter || null,
        query: debouncedQuery || null,
        min_size_bytes: minSizeBytes > 0 ? minSizeBytes : null,
        limit: 250,
        offset: 0,
      }),
    enabled: open && isTauriRuntime() && !useFtsSearch,
  });

  const ftsAttachmentsQuery = useQuery({
    queryKey: ["attachmentsFts", accountFilter, debouncedQuery],
    queryFn: () =>
      mailApi.searchAttachmentsText(
        debouncedQuery,
        accountFilter || null,
        100,
      ),
    enabled: open && isTauriRuntime() && useFtsSearch,
  });

  const indexMut = useMutation({
    mutationFn: () =>
      mailApi.indexDownloadedAttachments(accountFilter || null, 200),
    onSuccess: (report) => {
      setIndexBanner(
        `Просканировано: ${report.scanned}, проиндексировано: ${report.indexed}, пропущено (бинарные/недоступные): ${report.skipped}`,
      );
      void queryClient.invalidateQueries({ queryKey: ["attachmentsFts"] });
    },
  });

  const items: Array<{ item: AllAttachmentItem; snippet?: string | null }> =
    useFtsSearch
      ? (ftsAttachmentsQuery.data ?? []).map((hit) => ({
          item: hit.item,
          snippet: hit.match_snippet,
        }))
      : (attachmentsQuery.data ?? []).map((item) => ({ item, snippet: null }));

  const isLoading = useFtsSearch
    ? ftsAttachmentsQuery.isLoading
    : attachmentsQuery.isLoading;

  return (
    <dialog
      ref={dialogRef}
      onClick={(event) => { if (event.target === event.currentTarget) onClose(); }}
      onClose={onClose}
      aria-labelledby="all-attachments-title"
      className="m-auto w-full max-w-4xl rounded-xl border border-slate-700 bg-slate-900 p-0 text-slate-100 shadow-2xl backdrop:bg-slate-950/75"
    >
      <div className="flex max-h-[85vh] flex-col">
        {/* Header */}
        <header className="flex items-center justify-between border-b border-slate-800 px-5 py-3.5">
          <div className="flex items-center gap-2.5">
            <Paperclip className="h-4 w-4 text-blue-400" aria-hidden="true" />
            <div>
              <h2
                id="all-attachments-title"
                className="text-sm font-semibold text-slate-100"
              >
                Все вложения
              </h2>
              <p className="text-xs text-slate-400">
                Поиск и фильтрация файлов по всем ящикам и папкам
              </p>
            </div>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label="Закрыть окно вложений"
            className="rounded-md p-1 text-slate-400 hover:bg-slate-800 hover:text-slate-100"
          >
            <X className="h-4 w-4" aria-hidden="true" />
          </button>
        </header>

        {/* Filter bar */}
        <div className="space-y-2.5 border-b border-slate-800 bg-slate-950/60 px-5 py-3 text-xs">
          <div className="flex flex-wrap items-center gap-2">
            <div className="relative min-w-[220px] flex-1">
              <Search
                className="pointer-events-none absolute top-1/2 left-2.5 h-3.5 w-3.5 -translate-y-1/2 text-slate-500"
                aria-hidden="true"
              />
              <input
                type="text"
                value={queryInput}
                onChange={(e) => setQueryInput(e.target.value)}
                placeholder="Имя файла, отправитель или тема письма..."
                className="w-full rounded-md border border-slate-700 bg-slate-900 py-1.5 pr-3 pl-8 text-xs text-slate-100 placeholder:text-slate-500 focus:border-blue-500 focus:outline-none"
              />
            </div>

            <select
              aria-label="Фильтр по аккаунту"
              value={accountFilter}
              onChange={(e) => setAccountFilter(e.target.value)}
              className="rounded-md border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-xs text-slate-200 focus:border-blue-500 focus:outline-none"
            >
              <option value="">Все аккаунты</option>
              {accounts.map((acc) => (
                <option key={acc.id} value={acc.id}>
                  {acc.email}
                </option>
              ))}
            </select>

            <select
              aria-label="Минимальный размер"
              value={minSizeBytes}
              onChange={(e) => setMinSizeBytes(Number(e.target.value))}
              className="rounded-md border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-xs text-slate-200 focus:border-blue-500 focus:outline-none"
            >
              {SIZE_FILTERS.map((s) => (
                <option key={s.bytes} value={s.bytes}>
                  {s.label}
                </option>
              ))}
            </select>
          </div>

          <div className="flex flex-wrap items-center gap-1.5">
            {EXT_FILTERS.map((f) => (
              <button
                key={f.id || "all"}
                type="button"
                disabled={useFtsSearch}
                onClick={() => setExtensionFilter(f.id)}
                className={`rounded-full px-2.5 py-1 text-[11px] font-medium transition disabled:opacity-45 ${
                  extensionFilter === f.id
                    ? "bg-blue-600 text-white"
                    : "border border-slate-700 bg-slate-900 text-slate-300 hover:bg-slate-800"
                }`}
              >
                {f.label}
              </button>
            ))}

            <button
              type="button"
              onClick={() => setFullTextMode((v) => !v)}
              aria-pressed={fullTextMode}
              className={`inline-flex items-center gap-1 rounded-full px-2.5 py-1 text-[11px] font-medium transition ${
                fullTextMode
                  ? "bg-emerald-600 text-white"
                  : "border border-slate-700 bg-slate-900 text-slate-300 hover:bg-slate-800"
              }`}
            >
              <FileSearch className="h-3 w-3" aria-hidden="true" />
              <span>Поиск внутри файлов (FTS5)</span>
            </button>

            <button
              type="button"
              disabled={indexMut.isPending}
              onClick={() => indexMut.mutate()}
              className="inline-flex items-center gap-1 rounded-full border border-slate-700 bg-slate-900 px-2.5 py-1 text-[11px] text-blue-300 transition hover:border-blue-500/60 hover:bg-slate-800 disabled:opacity-50"
            >
              <Database className="h-3 w-3" aria-hidden="true" />
              <span>
                {indexMut.isPending ? "Индексация..." : "Индексировать файлы"}
              </span>
            </button>

            <span className="ml-auto text-[11px] text-slate-500">
              Найдено: {items.length}
            </span>
          </div>

          {indexBanner && (
            <div
              role="status"
              className="rounded-md border border-emerald-500/30 bg-emerald-950/40 px-2.5 py-1.5 text-[11px] text-emerald-200"
            >
              {indexBanner}
            </div>
          )}
        </div>

        {/* Attachments list */}
        <div className="flex-1 overflow-y-auto p-4 text-xs">
          {isLoading ? (
            <p className="py-10 text-center text-slate-400">
              Загрузка вложений...
            </p>
          ) : items.length === 0 ? (
            <p className="py-10 text-center text-slate-500">
              Вложения по заданным критериям не найдены.
            </p>
          ) : (
            <ul className="divide-y divide-slate-800/80 rounded-lg border border-slate-800 bg-slate-950/50">
              {items.map(({ item, snippet }) => {
                const cat = classifyAttachmentCategory(
                  item.filename,
                  item.content_type,
                );
                const cleanSnippet = snippet
                  ? snippet.replace(/<\/?mark>/g, "")
                  : null;
                return (
                  <li
                    key={item.id}
                    className="flex flex-wrap items-center gap-3 px-3.5 py-2.5 transition hover:bg-slate-900/70"
                  >
                    <span className="rounded bg-slate-800 px-1.5 py-0.5 font-mono text-[10px] uppercase text-blue-300">
                      {cat}
                    </span>
                    <div className="min-w-0 flex-1">
                      <button type="button" className="block max-w-full truncate text-left font-medium text-blue-200 hover:underline"
                        title="Открыть вложение" onClick={() => onOpenAttachment(item)}>
                        {item.filename}
                      </button>
                      <div className="mt-0.5 flex flex-wrap items-center gap-x-2 text-[11px] text-slate-400">
                        <span className="truncate">
                          {extractSenderDisplay(item.from_addr)}
                        </span>
                        <span>·</span>
                        <span className="truncate">
                          {item.message_subject || "(Без темы)"}
                        </span>
                        <span>·</span>
                        <span>{item.folder_name}</span>
                      </div>
                      {cleanSnippet && (
                        <div className="mt-1 line-clamp-2 text-[11px] text-slate-300">
                          <HighlightText
                            text={cleanSnippet}
                            terms={debouncedQuery.split(/\s+/)}
                          />
                        </div>
                      )}
                    </div>
                    <div className="text-right text-[11px] text-slate-400">
                      <div>{formatBytes(item.size_bytes)}</div>
                      <div>{formatMessageDate(item.date_ts)}</div>
                    </div>
                    <div className="flex items-center gap-1">
                      <CopyAttachment file={item} id={item.id}/>
                      <button type="button" onClick={() => onOpenAttachment(item, true)}
                        className="rounded-md border border-slate-700 px-2 py-1 text-[11px] text-blue-300 hover:bg-slate-800">
                        Открыть в Windows
                      </button>
                      <button
                        type="button"
                        onClick={() => onDownloadAttachment(item)}
                        title="Скачать вложение"
                        className="inline-flex items-center gap-1 rounded-md border border-slate-700 bg-slate-900 px-2 py-1 text-[11px] text-slate-200 hover:border-blue-500/70 hover:bg-slate-800"
                      >
                        <Download className="h-3 w-3 text-blue-400" aria-hidden="true" />
                        <span>Скачать</span>
                      </button>
                      <button
                        type="button"
                        onClick={() => {
                          onJumpToMessage(item);
                          onClose();
                        }}
                        title="Перейти к письму"
                        className="inline-flex items-center gap-1 rounded-md border border-slate-700 bg-slate-900 px-2 py-1 text-[11px] text-slate-300 hover:bg-slate-800 hover:text-slate-100"
                      >
                        <ExternalLink className="h-3 w-3" aria-hidden="true" />
                        <span>Письмо</span>
                      </button>
                    </div>
                  </li>
                );
              })}
            </ul>
          )}
        </div>
      </div>
    </dialog>
  );
}
