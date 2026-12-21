import { useEffect, useRef, useState } from "react";
import { Plus, Trash2, X, Zap } from "lucide-react";

import type { Folder, QuickAction, SaveQuickAction } from "../types/mail";

interface QuickActionsModalProps {
  open: boolean;
  activeAccountId: string | null;
  folders: Folder[];
  actions: QuickAction[];
  isBusy: boolean;
  onSaveAction: (req: SaveQuickAction) => Promise<void>;
  onDeleteAction: (id: string) => Promise<void>;
  onClose: () => void;
}

export function QuickActionsModal({
  open,
  activeAccountId,
  folders,
  actions,
  isBusy,
  onSaveAction,
  onDeleteAction,
  onClose,
}: QuickActionsModalProps) {
  const dialogRef = useRef<HTMLDialogElement | null>(null);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [name, setName] = useState("");
  const [shortcutSlot, setShortcutSlot] = useState<string>("");
  const [markReadMode, setMarkReadMode] = useState<"none" | "read" | "unread">("none");
  const [flagMode, setFlagMode] = useState<"none" | "flag" | "unflag">("none");
  const [moveFolderId, setMoveFolderId] = useState("");
  const [addTagName, setAddTagName] = useState("");
  const [deleteMessage, setDeleteMessage] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;
    if (open && !dialog.open) {
      setError(null);
      dialog.showModal();
    } else if (!open && dialog.open) {
      dialog.close();
    }
  }, [open]);

  const resetForm = () => {
    setEditingId(null);
    setName("");
    setShortcutSlot("");
    setMarkReadMode("none");
    setFlagMode("none");
    setMoveFolderId("");
    setAddTagName("");
    setDeleteMessage(false);
    setError(null);
  };

  const loadAction = (a: QuickAction) => {
    setEditingId(a.id);
    setName(a.name);
    setShortcutSlot(a.shortcut_slot ? String(a.shortcut_slot) : "");
    setMarkReadMode(
      a.mark_read === true ? "read" : a.mark_read === false ? "unread" : "none",
    );
    setFlagMode(
      a.set_flagged === true
        ? "flag"
        : a.set_flagged === false
          ? "unflag"
          : "none",
    );
    setMoveFolderId(a.move_to_folder_id ?? "");
    setAddTagName(a.add_tag_name ?? "");
    setDeleteMessage(a.delete_message);
    setError(null);
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    if (!name.trim()) {
      setError("Укажите название макроса.");
      return;
    }
    const mark_read =
      markReadMode === "read"
        ? true
        : markReadMode === "unread"
          ? false
          : null;
    const set_flagged =
      flagMode === "flag" ? true : flagMode === "unflag" ? false : null;

    if (
      mark_read === null &&
      set_flagged === null &&
      !moveFolderId &&
      !addTagName.trim() &&
      !deleteMessage
    ) {
      setError("Выберите хотя бы одно действие для цепочки макроса.");
      return;
    }

    try {
      await onSaveAction({
        id: editingId,
        account_id: activeAccountId,
        name: name.trim(),
        shortcut_slot: shortcutSlot ? Number(shortcutSlot) : null,
        mark_read,
        set_flagged,
        move_to_folder_id: moveFolderId || null,
        add_tag_name: addTagName.trim() || null,
        delete_message: deleteMessage,
      });
      resetForm();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  return (
    <dialog
      ref={dialogRef}
      onClose={onClose}
      aria-labelledby="quick-actions-title"
      className="m-auto w-full max-w-3xl rounded-xl border border-slate-700 bg-slate-900 p-0 text-slate-100 shadow-2xl backdrop:bg-slate-950/75"
    >
      <div className="flex max-h-[85vh] flex-col">
        <header className="flex items-center justify-between border-b border-slate-800 px-5 py-3.5">
          <div className="flex items-center gap-2.5">
            <Zap className="h-4 w-4 text-amber-400" aria-hidden="true" />
            <div>
              <h2
                id="quick-actions-title"
                className="text-sm font-semibold text-slate-100"
              >
                Быстрые действия (Макросы)
              </h2>
              <p className="text-xs text-slate-400">
                Цепочки действий по одной кнопке или горячей клавише Ctrl+Shift+[1-9]
              </p>
            </div>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label="Закрыть макросы"
            className="rounded-md p-1 text-slate-400 hover:bg-slate-800 hover:text-slate-100"
          >
            <X className="h-4 w-4" aria-hidden="true" />
          </button>
        </header>

        <div className="grid flex-1 grid-cols-1 gap-5 overflow-y-auto p-5 text-xs md:grid-cols-5">
          {/* Existing macros */}
          <div className="space-y-2 md:col-span-2">
            <div className="flex items-center justify-between">
              <span className="font-semibold text-slate-300">
                Сохранённые ({actions.length})
              </span>
              <button
                type="button"
                onClick={resetForm}
                className="inline-flex items-center gap-1 rounded px-2 py-1 text-[11px] text-blue-400 hover:bg-slate-800"
              >
                <Plus className="h-3 w-3" aria-hidden="true" />
                Новый
              </button>
            </div>

            {actions.length === 0 ? (
              <p className="rounded-lg border border-dashed border-slate-800 p-4 text-slate-500">
                Макросов пока нет. Создайте цепочку справа (например: «Прочитать + тег Архив + переместить»).
              </p>
            ) : (
              <ul className="space-y-1.5">
                {actions.map((a) => (
                  <li
                    key={a.id}
                    className={`flex items-start justify-between gap-2 rounded-lg border p-2.5 transition ${
                      editingId === a.id
                        ? "border-blue-500/60 bg-blue-950/30"
                        : "border-slate-800 bg-slate-950/60 hover:border-slate-700"
                    }`}
                  >
                    <button
                      type="button"
                      onClick={() => loadAction(a)}
                      className="min-w-0 flex-1 text-left"
                    >
                      <div className="flex items-center gap-1.5 font-medium text-slate-100">
                        <span className="truncate">{a.name}</span>
                        {a.shortcut_slot && (
                          <kbd className="rounded border border-slate-700 bg-slate-900 px-1 py-0.5 text-[10px] text-amber-300">
                            Ctrl+Shift+{a.shortcut_slot}
                          </kbd>
                        )}
                      </div>
                      <div className="mt-1 flex flex-wrap gap-1 text-[10px] text-slate-400">
                        {a.mark_read !== null && (
                          <span>{a.mark_read ? "Прочитано" : "Непрочитано"}</span>
                        )}
                        {a.set_flagged !== null && (
                          <span>{a.set_flagged ? "+Флаг" : "-Флаг"}</span>
                        )}
                        {a.add_tag_name && <span>#{a.add_tag_name}</span>}
                        {a.move_to_folder_id && (
                          <span>
                            →{" "}
                            {folders.find((f) => f.id === a.move_to_folder_id)
                              ?.name ?? "Папка"}
                          </span>
                        )}
                        {a.delete_message && (
                          <span className="text-rose-400">Удалить</span>
                        )}
                      </div>
                    </button>
                    <button
                      type="button"
                      disabled={isBusy}
                      onClick={() => void onDeleteAction(a.id)}
                      aria-label={`Удалить макрос ${a.name}`}
                      className="rounded p-1 text-slate-500 hover:bg-slate-800 hover:text-rose-400"
                    >
                      <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
                    </button>
                  </li>
                ))}
              </ul>
            )}
          </div>

          {/* Macro editor */}
          <form
            onSubmit={(e) => void handleSubmit(e)}
            className="space-y-3 rounded-lg border border-slate-800 bg-slate-950/60 p-4 md:col-span-3"
          >
            <h3 className="font-semibold text-slate-200">
              {editingId ? "Редактировать макрос" : "Новый макрос"}
            </h3>

            {error && (
              <div
                role="alert"
                className="rounded-md border border-rose-500/40 bg-rose-950/60 px-2.5 py-1.5 text-rose-200"
              >
                {error}
              </div>
            )}

            <div className="grid grid-cols-3 gap-2">
              <div className="col-span-2">
                <label htmlFor="qa-name" className="mb-1 block text-slate-400">
                  Название *
                </label>
                <input
                  id="qa-name"
                  type="text"
                  required
                  value={name}
                  onChange={(e) => setName(e.target.value)}
                  placeholder="Обработано в архив"
                  className="w-full rounded-md border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none"
                />
              </div>
              <div>
                <label htmlFor="qa-slot" className="mb-1 block text-slate-400">
                  Горячая клавиша
                </label>
                <select
                  id="qa-slot"
                  value={shortcutSlot}
                  onChange={(e) => setShortcutSlot(e.target.value)}
                  className="w-full rounded-md border border-slate-700 bg-slate-900 px-2 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none"
                >
                  <option value="">Без клавиши</option>
                  {[1, 2, 3, 4, 5, 6, 7, 8, 9].map((n) => (
                    <option key={n} value={n}>
                      Ctrl+Shift+{n}
                    </option>
                  ))}
                </select>
              </div>
            </div>

            <div className="grid grid-cols-2 gap-2">
              <div>
                <label htmlFor="qa-read" className="mb-1 block text-slate-400">
                  Статус прочтения
                </label>
                <select
                  id="qa-read"
                  value={markReadMode}
                  onChange={(e) =>
                    setMarkReadMode(
                      e.target.value as "none" | "read" | "unread",
                    )
                  }
                  className="w-full rounded-md border border-slate-700 bg-slate-900 px-2 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none"
                >
                  <option value="none">Не менять</option>
                  <option value="read">Отметить прочитанным</option>
                  <option value="unread">Отметить непрочитанным</option>
                </select>
              </div>
              <div>
                <label htmlFor="qa-flag" className="mb-1 block text-slate-400">
                  Флаг
                </label>
                <select
                  id="qa-flag"
                  value={flagMode}
                  onChange={(e) =>
                    setFlagMode(e.target.value as "none" | "flag" | "unflag")
                  }
                  className="w-full rounded-md border border-slate-700 bg-slate-900 px-2 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none"
                >
                  <option value="none">Не менять</option>
                  <option value="flag">Поставить флаг</option>
                  <option value="unflag">Снять флаг</option>
                </select>
              </div>
            </div>

            <div className="grid grid-cols-2 gap-2">
              <div>
                <label htmlFor="qa-tag" className="mb-1 block text-slate-400">
                  Навесить метку
                </label>
                <input
                  id="qa-tag"
                  type="text"
                  value={addTagName}
                  onChange={(e) => setAddTagName(e.target.value)}
                  placeholder="Например: Обработано"
                  className="w-full rounded-md border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none"
                />
              </div>
              <div>
                <label htmlFor="qa-folder" className="mb-1 block text-slate-400">
                  Переместить в папку
                </label>
                <select
                  id="qa-folder"
                  value={moveFolderId}
                  onChange={(e) => setMoveFolderId(e.target.value)}
                  disabled={deleteMessage}
                  className="w-full rounded-md border border-slate-700 bg-slate-900 px-2 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none disabled:opacity-50"
                >
                  <option value="">Не перемещать</option>
                  {folders.map((f) => (
                    <option key={f.id} value={f.id}>
                      {f.name}
                    </option>
                  ))}
                </select>
              </div>
            </div>

            <label className="flex items-center gap-2 text-slate-300">
              <input
                type="checkbox"
                checked={deleteMessage}
                onChange={(e) => setDeleteMessage(e.target.checked)}
                className="rounded border-slate-600 bg-slate-900 text-rose-500"
              />
              <span>Удалить письмо в корзину</span>
            </label>

            <div className="flex justify-end gap-2">
              {editingId && (
                <button
                  type="button"
                  onClick={resetForm}
                  className="rounded-md border border-slate-700 px-3 py-1.5 text-slate-300 hover:bg-slate-800"
                >
                  Отмена
                </button>
              )}
              <button
                type="submit"
                disabled={isBusy}
                className="rounded-md bg-blue-600 px-3.5 py-1.5 font-medium text-white hover:bg-blue-500 disabled:opacity-50"
              >
                {editingId ? "Обновить" : "Сохранить"}
              </button>
            </div>
          </form>
        </div>
      </div>
    </dialog>
  );
}
