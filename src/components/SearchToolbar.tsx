import { useState, type RefObject } from "react";
import { BookmarkPlus, Clock, Layers, Paperclip, Pin, Star, Search, Tag as TagIcon, User, X } from "lucide-react";

import {
  formatTagSearchToken,
  SEARCH_OPERATOR_SUGGESTIONS,
  toggleSearchOperator,
} from "../lib/searchUtils";
import type { ContactSuggestion, QuickFilter, TagSummary } from "../types/mail";

interface SearchToolbarProps {
  inputRef: RefObject<HTMLInputElement | null>;
  query: string;
  quickFilter: QuickFilter;
  threadMode: boolean;
  recentSearches: string[];
  frequentContacts: ContactSuggestion[];
  tags: TagSummary[];
  onQueryChange: (query: string) => void;
  onCommitSearch: (query: string) => void;
  onFilterChange: (filter: QuickFilter) => void;
  onToggleThreads: () => void;
  onSaveSearch: (name: string, query: string) => void;
}

const FILTER_TABS: { id: QuickFilter; label: string }[] = [
  { id: "all", label: "Все" },
  { id: "unread", label: "Непрочитанные" },
  { id: "flagged", label: "С флагом" },
  { id: "attachments", label: "Вложения" },
  { id: "pinned", label: "Закрепленные" },
];

export function SearchToolbar({
  inputRef,
  query,
  quickFilter,
  threadMode,
  recentSearches,
  frequentContacts,
  tags,
  onQueryChange,
  onCommitSearch,
  onFilterChange,
  onToggleThreads,
  onSaveSearch,
}: SearchToolbarProps) {
  const [showHints, setShowHints] = useState(false);
  const [savingSearch, setSavingSearch] = useState(false);
  const [savedSearchName, setSavedSearchName] = useState("");

  const handleInsertOperator = (token: string) => {
    const next = toggleSearchOperator(query, token);
    onQueryChange(next);
    inputRef.current?.focus();
  };

  return (
    <search className="mail-search border-b border-slate-800 bg-slate-900/70 px-3 py-2">
      <div className="relative flex items-center gap-2">
        <div className="relative min-w-0 flex-1">
          <Search
            className="pointer-events-none absolute top-1/2 left-2.5 h-4 w-4 -translate-y-1/2 text-slate-400"
            aria-hidden="true"
          />
          <label htmlFor="mail-search-input" className="sr-only">
            Поиск писем
          </label>
          <input
            ref={inputRef}
            id="mail-search-input"
            type="search"
            value={query}
            onChange={(e) => onQueryChange(e.target.value)}
            onFocus={() => setShowHints(true)}
            onKeyDown={(e) => {
              if (e.nativeEvent.isComposing) return;
              if (e.key === "Escape") {
                e.preventDefault();
                if (showHints) setShowHints(false);
                else onQueryChange("");
              }
              if (e.key === "Enter" && query.trim()) {
                onCommitSearch(query.trim());
                setShowHints(false);
              }
            }}
            onBlur={() => {
              if (query.trim()) {
                onCommitSearch(query.trim());
              }
              // Allow clicking suggestion chips before hiding dropdown.
              setTimeout(() => setShowHints(false), 160);
            }}
            autoCorrect="off"
            autoCapitalize="none"
            spellCheck={false}
            placeholder="Поиск писем  ·  Ctrl+F"
            className="w-full rounded-lg border border-slate-700/80 bg-slate-950 py-1.5 pr-8 pl-8 text-xs text-slate-100 placeholder:text-slate-500 focus:border-blue-500 focus:outline-none"
          />
          {query.length > 0 && (
            <button
              type="button"
              onClick={() => {
                onQueryChange("");
                inputRef.current?.focus();
              }}
              aria-label="Очистить поиск"
              className="absolute top-1/2 right-2 -translate-y-1/2 rounded p-0.5 text-slate-400 hover:bg-slate-800 hover:text-slate-200"
            >
              <X className="h-3.5 w-3.5" aria-hidden="true" />
            </button>
          )}

          {showHints && (
            <div className="absolute top-full right-0 left-0 z-30 mt-1 max-h-80 space-y-2.5 overflow-y-auto rounded-lg border border-slate-700 bg-slate-900 p-2.5 shadow-xl">
              {recentSearches.length > 0 && (
                <div>
                  <div className="mb-1 text-[11px] font-medium text-slate-400">
                    Недавние запросы
                  </div>
                  <div className="flex flex-wrap gap-1">
                    {recentSearches.slice(0, 6).map((recent) => (
                      <button
                        key={recent}
                        type="button"
                        onMouseDown={(e) => e.preventDefault()}
                        onClick={() => {
                          onQueryChange(recent);
                          onCommitSearch(recent);
                          setShowHints(false);
                        }}
                        className="inline-flex items-center gap-1 rounded-md border border-slate-700/80 bg-slate-950 px-2 py-0.5 text-[11px] text-slate-300 hover:border-blue-500 hover:text-blue-300"
                      >
                        <Clock className="h-3 w-3 text-slate-500" aria-hidden="true" />
                        <span className="max-w-[180px] truncate">{recent}</span>
                      </button>
                    ))}
                  </div>
                </div>
              )}

              {frequentContacts.length > 0 && (
                <div>
                  <div className="mb-1 text-[11px] font-medium text-slate-400">
                    Частые отправители
                  </div>
                  <div className="flex flex-wrap gap-1">
                    {frequentContacts.slice(0, 6).map((c) => (
                      <button
                        key={c.email}
                        type="button"
                        onMouseDown={(e) => e.preventDefault()}
                        onClick={() => {
                          const token = `from:${c.email}`;
                          const next = query.trim() ? `${query.trim()} ${token}` : token;
                          onQueryChange(next);
                          onCommitSearch(next);
                          inputRef.current?.focus();
                        }}
                        className="inline-flex items-center gap-1 rounded-md border border-slate-700/80 bg-slate-950 px-2 py-0.5 text-[11px] text-slate-300 hover:border-blue-500 hover:text-blue-300"
                      >
                        <User className="h-3 w-3 text-slate-500" aria-hidden="true" />
                        <span className="max-w-[160px] truncate">
                          {c.display_name || c.email}
                        </span>
                      </button>
                    ))}
                  </div>
                </div>
              )}

              {tags.length > 0 && (
                <div>
                  <div className="mb-1 text-[11px] font-medium text-slate-400">
                    Метки
                  </div>
                  <div className="flex flex-wrap gap-1">
                    {tags.slice(0, 8).map((tag) => (
                      <button
                        key={tag.id}
                        type="button"
                        onMouseDown={(e) => e.preventDefault()}
                        onClick={() => {
                          const token = formatTagSearchToken(tag.name);
                          const next = query.trim() ? `${query.trim()} ${token}` : token;
                          onQueryChange(next);
                          onCommitSearch(next);
                          inputRef.current?.focus();
                        }}
                        className="inline-flex items-center gap-1 rounded-md border border-slate-700/80 bg-slate-950 px-2 py-0.5 text-[11px] text-slate-300 hover:border-blue-500 hover:text-blue-300"
                      >
                        <TagIcon
                          className="h-3 w-3"
                          style={{ color: tag.color }}
                          aria-hidden="true"
                        />
                        <span>{tag.name}</span>
                      </button>
                    ))}
                  </div>
                </div>
              )}

              <div>
                <div className="mb-1 text-[11px] font-medium text-slate-400">
                  Операторы умного поиска
                </div>
                <div className="flex flex-wrap gap-1">
                  {SEARCH_OPERATOR_SUGGESTIONS.map((item) => (
                    <button
                      key={item.token}
                      type="button"
                      onMouseDown={(e) => e.preventDefault()}
                      onClick={() => handleInsertOperator(item.token)}
                      title={item.hint}
                      className="rounded-md border border-slate-700 bg-slate-950 px-2 py-1 text-[11px] text-slate-300 transition hover:border-blue-500 hover:text-blue-300"
                    >
                      <span className="font-mono text-blue-400">{item.token}</span>
                      <span className="ml-1 text-slate-500">{item.label}</span>
                    </button>
                  ))}
                </div>
              </div>
            </div>
          )}
        </div>

        {query.trim().length > 0 && (
          <button
            type="button"
            onClick={() => {
              setSavedSearchName(query.trim().slice(0, 32));
              setSavingSearch((v) => !v);
            }}
            title="Сохранить поиск как умную папку"
            aria-label="Сохранить поиск как умную папку"
            className="inline-flex shrink-0 items-center gap-1 rounded-lg border border-slate-700 bg-slate-950 px-2 py-1.5 text-xs text-amber-300 transition hover:border-amber-500/60 hover:bg-slate-900"
          >
            <BookmarkPlus className="h-3.5 w-3.5" aria-hidden="true" />
          </button>
        )}

        <button
          type="button"
          onClick={onToggleThreads}
          aria-pressed={threadMode}
          aria-label="Цепочки"
          title="Группировать письма в цепочки"
          className={`inline-flex shrink-0 items-center gap-1 rounded-lg border px-2 py-1.5 text-xs font-medium transition focus-visible:outline-2 focus-visible:outline-blue-500 ${
            threadMode
              ? "border-blue-500/60 bg-blue-600/20 text-blue-300"
              : "border-slate-700 bg-slate-950 text-slate-400 hover:text-slate-200"
          }`}
        >
          <Layers className="h-3.5 w-3.5" aria-hidden="true" />
          <span className="thread-label">Цепочки</span>
        </button>
      </div>

      {/* Save Smart Folder inline bar */}
      {savingSearch && query.trim().length > 0 && (
        <form
          onSubmit={(e) => {
            e.preventDefault();
            const cleanName = savedSearchName.trim();
            if (!cleanName) return;
            onSaveSearch(cleanName, query.trim());
            setSavingSearch(false);
            setSavedSearchName("");
          }}
          className="mt-2 flex items-center gap-1.5 rounded-md border border-amber-500/30 bg-slate-950 p-1.5 text-xs"
        >
          <label htmlFor="save-search-name" className="sr-only">
            Название умной папки
          </label>
          <input
            id="save-search-name"
            type="text"
            required
            value={savedSearchName}
            onChange={(e) => setSavedSearchName(e.target.value)}
            placeholder="Название умной папки..."
            className="min-w-0 flex-1 rounded border border-slate-700 bg-slate-900 px-2 py-1 text-xs text-slate-100 focus:border-blue-500 focus:outline-none"
          />
          <button
            type="submit"
            className="rounded bg-blue-600 px-2.5 py-1 text-[11px] font-medium text-white hover:bg-blue-500"
          >
            Сохранить
          </button>
          <button
            type="button"
            onClick={() => setSavingSearch(false)}
            className="rounded px-1.5 py-1 text-[11px] text-slate-400 hover:bg-slate-800"
          >
            Отмена
          </button>
        </form>
      )}

      {/* Quick Filter Chips */}
      <div
        className="mt-2 flex flex-wrap items-center gap-1"
        role="group"
        aria-label="Быстрые фильтры"
      >
        {FILTER_TABS.map((tab) => {
          const active = quickFilter === tab.id;
          return (
            <button
              key={tab.id}
              type="button"
              onClick={() => onFilterChange(tab.id)}
              aria-label={tab.label}
              title={tab.label}
              aria-pressed={active}
              className={`inline-flex h-7 flex-1 items-center justify-center whitespace-nowrap rounded-md px-2 text-[11px] font-medium transition focus-visible:outline-2 focus-visible:outline-blue-500 ${
                active
                  ? "bg-blue-600 text-white"
                  : "bg-slate-800/70 text-slate-300 hover:bg-slate-800 hover:text-slate-100"
              }`}
            >
              {tab.id === "pinned" ? <Pin size={14}/> : tab.id === "flagged" ? <Star size={14}/> :
                tab.id === "attachments" ? <><Paperclip size={14} className="clip-icon"/><span className="clip-label">{tab.label}</span></> : tab.label}
            </button>
          );
        })}
      </div>
    </search>
  );
}
