import { useEffect, useMemo, useRef, useState } from "react";
import {
  Bookmark,
  Command,
  Folder as FolderIcon,
  Mail,
  Search,
  Tag as TagIcon,
  Zap,
} from "lucide-react";

import {
  filterCommandPaletteItems,
  type CommandPaletteCategory,
  type CommandPaletteItem,
} from "../lib/commandPalette";

export interface ExecutablePaletteItem extends CommandPaletteItem {
  onSelect: () => void;
}

interface CommandPaletteModalProps {
  open: boolean;
  items: ExecutablePaletteItem[];
  onClose: () => void;
}

function categoryLabel(category: CommandPaletteCategory): string {
  switch (category) {
    case "action":
      return "Команда";
    case "folder":
      return "Папка";
    case "account":
      return "Аккаунт";
    case "smart_folder":
      return "Умная папка";
    case "tag":
      return "Метка";
  }
}

function CategoryIcon({ category }: { category: CommandPaletteCategory }) {
  const cls = "h-3.5 w-3.5 shrink-0";
  switch (category) {
    case "action":
      return <Zap className={`${cls} text-blue-400`} aria-hidden="true" />;
    case "folder":
      return <FolderIcon className={`${cls} text-slate-400`} aria-hidden="true" />;
    case "account":
      return <Mail className={`${cls} text-emerald-400`} aria-hidden="true" />;
    case "smart_folder":
      return <Bookmark className={`${cls} text-amber-400`} aria-hidden="true" />;
    case "tag":
      return <TagIcon className={`${cls} text-violet-400`} aria-hidden="true" />;
  }
}

export function CommandPaletteModal({
  open,
  items,
  onClose,
}: CommandPaletteModalProps) {
  const dialogRef = useRef<HTMLDialogElement | null>(null);
  const inputRef = useRef<HTMLInputElement | null>(null);
  const [query, setQuery] = useState("");
  const [activeIndex, setActiveIndex] = useState(0);

  const filtered = useMemo(
    () => filterCommandPaletteItems(items, query),
    [items, query],
  );

  useEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;
    if (open && !dialog.open) {
      setQuery("");
      setActiveIndex(0);
      dialog.showModal();
      requestAnimationFrame(() => inputRef.current?.focus());
    } else if (!open && dialog.open) {
      dialog.close();
    }
  }, [open]);

  useEffect(() => {
    setActiveIndex(0);
  }, [query]);

  const executeItem = (item?: ExecutablePaletteItem) => {
    if (!item) return;
    onClose();
    item.onSelect();
  };

  return (
    <dialog
      ref={dialogRef}
      onClose={onClose}
      onClick={(e) => {
        if (e.target === dialogRef.current) onClose();
      }}
      aria-label="Палитра команд"
      className="m-auto mt-20 w-full max-w-xl rounded-xl border border-slate-700 bg-slate-900 p-0 text-slate-100 shadow-2xl backdrop:bg-slate-950/75"
    >
      <div className="flex flex-col">
        {/* Search bar */}
        <div className="flex items-center gap-2 border-b border-slate-800 px-4 py-3">
          <Search className="h-4 w-4 shrink-0 text-slate-400" aria-hidden="true" />
          <input
            ref={inputRef}
            type="text"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.nativeEvent.isComposing) return;
              if (e.key === "ArrowDown") {
                e.preventDefault();
                setActiveIndex((idx) =>
                  filtered.length === 0 ? 0 : (idx + 1) % filtered.length,
                );
              } else if (e.key === "ArrowUp") {
                e.preventDefault();
                setActiveIndex((idx) =>
                  filtered.length === 0
                    ? 0
                    : (idx - 1 + filtered.length) % filtered.length,
                );
              } else if (e.key === "Enter") {
                e.preventDefault();
                executeItem(filtered[activeIndex]);
              }
            }}
            placeholder="Введите команду, папку, аккаунт или метку..."
            className="flex-1 bg-transparent text-sm text-slate-100 placeholder:text-slate-500 focus:outline-none"
          />
          <kbd className="rounded border border-slate-700 bg-slate-950 px-1.5 py-0.5 text-[10px] text-slate-400">
            ESC
          </kbd>
        </div>

        {/* Results */}
        <ul
          role="listbox"
          aria-label="Доступные команды"
          className="max-h-80 overflow-y-auto p-1.5"
        >
          {filtered.length === 0 ? (
            <li className="px-3 py-6 text-center text-xs text-slate-500">
              Ничего не найдено по запросу «{query}»
            </li>
          ) : (
            filtered.slice(0, 40).map((item, idx) => {
              const isSelected = idx === activeIndex;
              return (
                <li key={item.id} role="option" aria-selected={isSelected}>
                  <button
                    type="button"
                    onMouseEnter={() => setActiveIndex(idx)}
                    onClick={() => executeItem(item)}
                    className={`flex w-full items-center gap-2.5 rounded-lg px-3 py-2 text-left text-xs transition ${
                      isSelected
                        ? "bg-blue-600/25 text-slate-50"
                        : "text-slate-300 hover:bg-slate-800/80"
                    }`}
                  >
                    <CategoryIcon category={item.category} />
                    <div className="min-w-0 flex-1">
                      <div className="truncate font-medium">{item.title}</div>
                      {item.subtitle && (
                        <div className="truncate text-[11px] text-slate-400">
                          {item.subtitle}
                        </div>
                      )}
                    </div>
                    <span className="shrink-0 rounded bg-slate-800 px-1.5 py-0.5 text-[10px] text-slate-400">
                      {categoryLabel(item.category)}
                    </span>
                    {item.shortcut && (
                      <kbd className="shrink-0 rounded border border-slate-700 bg-slate-950 px-1.5 py-0.5 text-[10px] text-slate-300">
                        {item.shortcut}
                      </kbd>
                    )}
                  </button>
                </li>
              );
            })
          )}
        </ul>

        <footer className="flex items-center justify-between border-t border-slate-800 bg-slate-950/60 px-4 py-2 text-[11px] text-slate-500">
          <span className="inline-flex items-center gap-1">
            <Command className="h-3 w-3" aria-hidden="true" />
            <span>↑/↓ выбор · Enter выполнить · Ctrl+K открыть</span>
          </span>
          <span>Найдено: {filtered.length}</span>
        </footer>
      </div>
    </dialog>
  );
}
