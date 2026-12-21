import { useEffect, useMemo, useRef, useState } from "react";
import {
  CheckCircle2,
  CheckSquare,
  Circle,
  ExternalLink,
  Pin,
  Plus,
  Search,
  StickyNote,
  Trash2,
  X,
} from "lucide-react";

import { unixToLocalDatetimeInput } from "../lib/calendarUtils";
import {
  filterTasksByTab,
  isTaskOverdue,
  NOTE_COLOR_PRESETS,
  priorityLabel,
} from "../lib/workspaceUtils";
import type {
  NoteItem,
  SaveNoteRequest,
  SaveTaskRequest,
  TaskItem,
  TaskPriority,
  TaskStatus,
} from "../types/mail";

interface TasksNotesModalProps {
  open: boolean;
  activeAccountId: string | null;
  tasks: TaskItem[];
  notes: NoteItem[];
  isBusy: boolean;
  onSaveTask: (req: SaveTaskRequest) => Promise<void>;
  onSetTaskStatus: (id: string, status: TaskStatus) => Promise<void>;
  onDeleteTask: (id: string) => Promise<void>;
  onJumpToMessage: (messageId: string) => void;
  onSaveNote: (req: SaveNoteRequest) => Promise<void>;
  onDeleteNote: (id: string) => Promise<void>;
  onClose: () => void;
}

export function TasksNotesModal({
  open,
  activeAccountId,
  tasks,
  notes,
  isBusy,
  onSaveTask,
  onSetTaskStatus,
  onDeleteTask,
  onJumpToMessage,
  onSaveNote,
  onDeleteNote,
  onClose,
}: TasksNotesModalProps) {
  const dialogRef = useRef<HTMLDialogElement | null>(null);
  const [section, setSection] = useState<"tasks" | "notes">("tasks");
  const [taskFilter, setTaskFilter] = useState<"active" | "done" | "all">("active");
  const [error, setError] = useState<string | null>(null);

  // Task form state
  const [editingTaskId, setEditingTaskId] = useState<string | null>(null);
  const [taskTitle, setTaskTitle] = useState("");
  const [taskDesc, setTaskDesc] = useState("");
  const [taskPriority, setTaskPriority] = useState<TaskPriority>("normal");
  const [taskDueInput, setTaskDueInput] = useState("");

  // Note form state
  const [noteQuery, setNoteQuery] = useState("");
  const [editingNoteId, setEditingNoteId] = useState<string | null>(null);
  const [noteTitle, setNoteTitle] = useState("");
  const [noteContent, setNoteContent] = useState("");
  const [noteColor, setNoteColor] = useState("#334155");
  const [notePinned, setNotePinned] = useState(false);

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

  const visibleTasks = useMemo(
    () => filterTasksByTab(tasks, taskFilter),
    [tasks, taskFilter],
  );

  const visibleNotes = useMemo(() => {
    const q = noteQuery.trim().toLowerCase();
    if (!q) return notes;
    return notes.filter(
      (n) =>
        n.title.toLowerCase().includes(q) ||
        n.content.toLowerCase().includes(q),
    );
  }, [notes, noteQuery]);

  const resetTaskForm = () => {
    setEditingTaskId(null);
    setTaskTitle("");
    setTaskDesc("");
    setTaskPriority("normal");
    setTaskDueInput("");
    setError(null);
  };

  const loadTask = (t: TaskItem) => {
    setEditingTaskId(t.id);
    setTaskTitle(t.title);
    setTaskDesc(t.description);
    setTaskPriority(t.priority);
    setTaskDueInput(t.due_ts ? unixToLocalDatetimeInput(t.due_ts) : "");
    setError(null);
  };

  const resetNoteForm = () => {
    setEditingNoteId(null);
    setNoteTitle("");
    setNoteContent("");
    setNoteColor("#334155");
    setNotePinned(false);
    setError(null);
  };

  const loadNote = (n: NoteItem) => {
    setEditingNoteId(n.id);
    setNoteTitle(n.title);
    setNoteContent(n.content);
    setNoteColor(n.color || "#334155");
    setNotePinned(n.is_pinned);
    setError(null);
  };

  const handleSaveTask = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    if (!taskTitle.trim()) {
      setError("Укажите заголовок задачи.");
      return;
    }
    let dueTs: number | null = null;
    if (taskDueInput.trim()) {
      const parsed = Date.parse(taskDueInput);
      if (Number.isNaN(parsed)) {
        setError("Некорректная дата срока выполнения.");
        return;
      }
      dueTs = Math.floor(parsed / 1000);
    }

    try {
      await onSaveTask({
        id: editingTaskId,
        account_id: activeAccountId,
        title: taskTitle.trim(),
        description: taskDesc.trim(),
        priority: taskPriority,
        due_ts: dueTs,
      });
      resetTaskForm();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleSaveNote = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    if (!noteTitle.trim()) {
      setError("Укажите заголовок заметки.");
      return;
    }
    try {
      await onSaveNote({
        id: editingNoteId,
        account_id: activeAccountId,
        title: noteTitle.trim(),
        content: noteContent,
        color: noteColor,
        is_pinned: notePinned,
      });
      resetNoteForm();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  return (
    <dialog
      ref={dialogRef}
      onClose={onClose}
      aria-labelledby="tasks-notes-title"
      className="m-auto w-full max-w-4xl rounded-xl border border-slate-700 bg-slate-900 p-0 text-slate-100 shadow-2xl backdrop:bg-slate-950/75"
    >
      <div className="flex max-h-[85vh] flex-col">
        {/* Header */}
        <header className="flex items-center justify-between border-b border-slate-800 px-5 py-3.5">
          <div>
            <h2
              id="tasks-notes-title"
              className="text-sm font-semibold text-slate-100"
            >
              Задачи и локальные заметки
            </h2>
            <p className="text-xs text-slate-400">
              Контроль поручений по письмам и быстрые рабочие заметки
            </p>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label="Закрыть задачи и заметки"
            className="rounded-md p-1 text-slate-400 hover:bg-slate-800 hover:text-slate-100"
          >
            <X className="h-4 w-4" aria-hidden="true" />
          </button>
        </header>

        {/* Section Tabs */}
        <div
          role="tablist"
          className="flex items-center gap-1 border-b border-slate-800 bg-slate-950/50 px-5 py-2 text-xs"
        >
          <button
            type="button"
            role="tab"
            aria-selected={section === "tasks"}
            onClick={() => {
              setSection("tasks");
              setError(null);
            }}
            className={`inline-flex items-center gap-1.5 rounded-md px-3 py-1.5 font-medium transition ${
              section === "tasks"
                ? "bg-blue-600/20 text-blue-300"
                : "text-slate-400 hover:bg-slate-800 hover:text-slate-200"
            }`}
          >
            <CheckSquare className="h-3.5 w-3.5" aria-hidden="true" />
            <span>
              Задачи ({tasks.filter((t) => t.status !== "done").length}/{tasks.length})
            </span>
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={section === "notes"}
            onClick={() => {
              setSection("notes");
              setError(null);
            }}
            className={`inline-flex items-center gap-1.5 rounded-md px-3 py-1.5 font-medium transition ${
              section === "notes"
                ? "bg-blue-600/20 text-blue-300"
                : "text-slate-400 hover:bg-slate-800 hover:text-slate-200"
            }`}
          >
            <StickyNote className="h-3.5 w-3.5" aria-hidden="true" />
            <span>Заметки ({notes.length})</span>
          </button>
        </div>

        {/* Body */}
        <div className="flex-1 overflow-y-auto p-5 text-xs">
          {error && (
            <div
              role="alert"
              className="mb-4 rounded-lg border border-rose-500/40 bg-rose-950/60 px-3 py-2 text-rose-200"
            >
              {error}
            </div>
          )}

          {section === "tasks" && (
            <div className="grid grid-cols-1 gap-5 md:grid-cols-5">
              {/* Task List */}
              <div className="space-y-3 md:col-span-3">
                <div className="flex items-center justify-between">
                  <div className="flex items-center gap-1">
                    {(["active", "done", "all"] as const).map((tab) => (
                      <button
                        key={tab}
                        type="button"
                        onClick={() => setTaskFilter(tab)}
                        className={`rounded-md px-2.5 py-1 text-[11px] font-medium ${
                          taskFilter === tab
                            ? "bg-blue-600 text-white"
                            : "bg-slate-800 text-slate-300 hover:bg-slate-700"
                        }`}
                      >
                        {tab === "active"
                          ? "Активные"
                          : tab === "done"
                            ? "Выполненные"
                            : "Все"}
                      </button>
                    ))}
                  </div>
                  <button
                    type="button"
                    onClick={resetTaskForm}
                    className="inline-flex items-center gap-1 rounded px-2 py-1 text-[11px] text-blue-400 hover:bg-slate-800"
                  >
                    <Plus className="h-3 w-3" aria-hidden="true" />
                    Новая задача
                  </button>
                </div>

                {visibleTasks.length === 0 ? (
                  <p className="rounded-lg border border-dashed border-slate-800 p-6 text-center text-slate-500">
                    Задач нет. Создайте задачу справа или нажмите «В задачу» в открытом письме.
                  </p>
                ) : (
                  <ul className="space-y-1.5">
                    {visibleTasks.map((t) => {
                      const overdue = isTaskOverdue(t);
                      const isDone = t.status === "done";
                      return (
                        <li
                          key={t.id}
                          className={`flex items-start gap-2.5 rounded-lg border p-3 transition ${
                            editingTaskId === t.id
                              ? "border-blue-500/60 bg-blue-950/30"
                              : "border-slate-800 bg-slate-950/60 hover:border-slate-700"
                          }`}
                        >
                          <button
                            type="button"
                            disabled={isBusy}
                            onClick={() =>
                              void onSetTaskStatus(t.id, isDone ? "todo" : "done")
                            }
                            aria-label={
                              isDone ? "Вернуть в работу" : "Отметить выполненной"
                            }
                            className="mt-0.5 shrink-0 text-slate-400 hover:text-emerald-400"
                          >
                            {isDone ? (
                              <CheckCircle2
                                className="h-4 w-4 text-emerald-400"
                                aria-hidden="true"
                              />
                            ) : (
                              <Circle className="h-4 w-4" aria-hidden="true" />
                            )}
                          </button>

                          <button
                            type="button"
                            onClick={() => loadTask(t)}
                            className="min-w-0 flex-1 text-left"
                          >
                            <div
                              className={`font-medium ${
                                isDone
                                  ? "text-slate-500 line-through"
                                  : "text-slate-100"
                              }`}
                            >
                              {t.title}
                            </div>
                            {t.description && (
                              <div className="mt-0.5 line-clamp-2 text-[11px] text-slate-400">
                                {t.description}
                              </div>
                            )}
                            <div className="mt-1.5 flex flex-wrap items-center gap-1.5 text-[10px]">
                              <span
                                className={`rounded px-1.5 py-0.5 ${
                                  t.priority === "high"
                                    ? "bg-rose-500/20 text-rose-300"
                                    : t.priority === "low"
                                      ? "bg-slate-800 text-slate-400"
                                      : "bg-blue-500/15 text-blue-300"
                                }`}
                              >
                                {priorityLabel(t.priority)}
                              </span>
                              {t.due_ts && (
                                <span
                                  className={`rounded px-1.5 py-0.5 ${
                                    overdue
                                      ? "bg-rose-950 text-rose-300"
                                      : "bg-slate-800 text-slate-300"
                                  }`}
                                >
                                  До{" "}
                                  {new Date(t.due_ts * 1000).toLocaleDateString(
                                    "ru-RU",
                                    { day: "numeric", month: "short" },
                                  )}
                                  {overdue ? " (просрочено)" : ""}
                                </span>
                              )}
                            </div>
                          </button>

                          <div className="flex items-center gap-1">
                            {t.source_message_id && (
                              <button
                                type="button"
                                onClick={() => {
                                  onClose();
                                  onJumpToMessage(t.source_message_id!);
                                }}
                                title="Открыть связанное письмо"
                                className="rounded p-1 text-slate-400 hover:bg-slate-800 hover:text-blue-400"
                              >
                                <ExternalLink className="h-3.5 w-3.5" aria-hidden="true" />
                              </button>
                            )}
                            <button
                              type="button"
                              disabled={isBusy}
                              onClick={() => void onDeleteTask(t.id)}
                              aria-label={`Удалить задачу ${t.title}`}
                              className="rounded p-1 text-slate-500 hover:bg-slate-800 hover:text-rose-400"
                            >
                              <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
                            </button>
                          </div>
                        </li>
                      );
                    })}
                  </ul>
                )}
              </div>

              {/* Task Editor */}
              <form
                onSubmit={(e) => void handleSaveTask(e)}
                className="space-y-3 rounded-lg border border-slate-800 bg-slate-950/60 p-4 md:col-span-2"
              >
                <h3 className="font-semibold text-slate-200">
                  {editingTaskId ? "Редактировать задачу" : "Новая задача"}
                </h3>

                <div>
                  <label htmlFor="task-title" className="mb-1 block text-slate-400">
                    Заголовок *
                  </label>
                  <input
                    id="task-title"
                    type="text"
                    required
                    value={taskTitle}
                    onChange={(e) => setTaskTitle(e.target.value)}
                    placeholder="Согласовать договор до пятницы"
                    className="w-full rounded-md border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none"
                  />
                </div>

                <div className="grid grid-cols-2 gap-2">
                  <div>
                    <label
                      htmlFor="task-priority"
                      className="mb-1 block text-slate-400"
                    >
                      Приоритет
                    </label>
                    <select
                      id="task-priority"
                      value={taskPriority}
                      onChange={(e) =>
                        setTaskPriority(e.target.value as TaskPriority)
                      }
                      className="w-full rounded-md border border-slate-700 bg-slate-900 px-2 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none"
                    >
                      <option value="high">Высокий</option>
                      <option value="normal">Обычный</option>
                      <option value="low">Низкий</option>
                    </select>
                  </div>
                  <div>
                    <label htmlFor="task-due" className="mb-1 block text-slate-400">
                      Срок
                    </label>
                    <input
                      id="task-due"
                      type="datetime-local"
                      value={taskDueInput}
                      onChange={(e) => setTaskDueInput(e.target.value)}
                      className="w-full rounded-md border border-slate-700 bg-slate-900 px-2 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none"
                    />
                  </div>
                </div>

                <div>
                  <label htmlFor="task-desc" className="mb-1 block text-slate-400">
                    Описание
                  </label>
                  <textarea
                    id="task-desc"
                    rows={4}
                    value={taskDesc}
                    onChange={(e) => setTaskDesc(e.target.value)}
                    placeholder="Подробности задачи..."
                    className="w-full rounded-md border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none"
                  />
                </div>

                <div className="flex justify-end gap-2">
                  {editingTaskId && (
                    <button
                      type="button"
                      onClick={resetTaskForm}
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
                    {editingTaskId ? "Обновить" : "Сохранить"}
                  </button>
                </div>
              </form>
            </div>
          )}

          {section === "notes" && (
            <div className="grid grid-cols-1 gap-5 md:grid-cols-5">
              {/* Notes Grid */}
              <div className="space-y-3 md:col-span-3">
                <div className="flex items-center gap-2">
                  <div className="relative flex-1">
                    <Search
                      className="pointer-events-none absolute top-1/2 left-2.5 h-3.5 w-3.5 -translate-y-1/2 text-slate-500"
                      aria-hidden="true"
                    />
                    <input
                      type="text"
                      value={noteQuery}
                      onChange={(e) => setNoteQuery(e.target.value)}
                      placeholder="Поиск по заметкам..."
                      className="w-full rounded-md border border-slate-700 bg-slate-950 py-1.5 pr-3 pl-8 text-xs text-slate-100 placeholder:text-slate-500 focus:border-blue-500 focus:outline-none"
                    />
                  </div>
                  <button
                    type="button"
                    onClick={resetNoteForm}
                    className="inline-flex items-center gap-1 rounded-md border border-slate-700 bg-slate-800 px-2.5 py-1.5 text-blue-300 hover:bg-slate-700"
                  >
                    <Plus className="h-3.5 w-3.5" aria-hidden="true" />
                    Новая
                  </button>
                </div>

                {visibleNotes.length === 0 ? (
                  <p className="rounded-lg border border-dashed border-slate-800 p-6 text-center text-slate-500">
                    Заметок пока нет. Создайте первую заметку справа.
                  </p>
                ) : (
                  <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                    {visibleNotes.map((n) => (
                      <article
                        key={n.id}
                        style={{ backgroundColor: `${n.color}55` }}
                        className={`flex flex-col rounded-lg border p-3 transition ${
                          editingNoteId === n.id
                            ? "border-blue-400"
                            : "border-slate-700/80 hover:border-slate-500"
                        }`}
                      >
                        <div className="flex items-start justify-between gap-2">
                          <button
                            type="button"
                            onClick={() => loadNote(n)}
                            className="min-w-0 flex-1 text-left"
                          >
                            <div className="flex items-center gap-1 font-semibold text-slate-100">
                              {n.is_pinned && (
                                <Pin
                                  className="h-3 w-3 shrink-0 text-amber-300"
                                  aria-hidden="true"
                                />
                              )}
                              <span className="truncate">{n.title}</span>
                            </div>
                          </button>
                          <button
                            type="button"
                            disabled={isBusy}
                            onClick={() => void onDeleteNote(n.id)}
                            aria-label={`Удалить заметку ${n.title}`}
                            className="rounded p-1 text-slate-400 hover:bg-slate-900/50 hover:text-rose-300"
                          >
                            <Trash2 className="h-3 w-3" aria-hidden="true" />
                          </button>
                        </div>
                        <p className="mt-1.5 line-clamp-4 whitespace-pre-wrap text-[11px] text-slate-200/90">
                          {n.content}
                        </p>
                      </article>
                    ))}
                  </div>
                )}
              </div>

              {/* Note Editor */}
              <form
                onSubmit={(e) => void handleSaveNote(e)}
                className="space-y-3 rounded-lg border border-slate-800 bg-slate-950/60 p-4 md:col-span-2"
              >
                <h3 className="font-semibold text-slate-200">
                  {editingNoteId ? "Редактировать заметку" : "Новая заметка"}
                </h3>

                <div>
                  <label htmlFor="note-title" className="mb-1 block text-slate-400">
                    Заголовок *
                  </label>
                  <input
                    id="note-title"
                    type="text"
                    required
                    value={noteTitle}
                    onChange={(e) => setNoteTitle(e.target.value)}
                    placeholder="Реквизиты, тезисы созвона..."
                    className="w-full rounded-md border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none"
                  />
                </div>

                <div>
                  <label htmlFor="note-body" className="mb-1 block text-slate-400">
                    Текст
                  </label>
                  <textarea
                    id="note-body"
                    rows={6}
                    value={noteContent}
                    onChange={(e) => setNoteContent(e.target.value)}
                    placeholder="Запишите важные детали..."
                    className="w-full rounded-md border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none"
                  />
                </div>

                <div className="flex items-center justify-between">
                  <div className="flex items-center gap-1.5">
                    {NOTE_COLOR_PRESETS.map((c) => (
                      <button
                        key={c.hex}
                        type="button"
                        title={c.label}
                        onClick={() => setNoteColor(c.hex)}
                        style={{ backgroundColor: c.hex }}
                        className={`h-5 w-5 rounded-full border-2 ${
                          noteColor === c.hex
                            ? "border-white"
                            : "border-transparent"
                        }`}
                      />
                    ))}
                  </div>
                  <label className="flex items-center gap-1.5 text-slate-300">
                    <input
                      type="checkbox"
                      checked={notePinned}
                      onChange={(e) => setNotePinned(e.target.checked)}
                      className="rounded border-slate-600 bg-slate-900 text-blue-600"
                    />
                    <span>Закрепить</span>
                  </label>
                </div>

                <div className="flex justify-end gap-2">
                  {editingNoteId && (
                    <button
                      type="button"
                      onClick={resetNoteForm}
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
                    {editingNoteId ? "Обновить" : "Сохранить"}
                  </button>
                </div>
              </form>
            </div>
          )}
        </div>
      </div>
    </dialog>
  );
}
