import { useEffect, useMemo, useRef, useState } from "react";
import {
  Calendar,
  Check,
  Clock,
  Download,
  HelpCircle,
  MapPin,
  Plus,
  Trash2,
  Upload,
  X,
} from "lucide-react";

import {
  formatEventDateTimeRange,
  groupEventsByDay,
  rsvpLabel,
  unixToLocalDatetimeInput,
} from "../lib/calendarUtils";
import type {
  CalendarEvent,
  RsvpStatus,
  SaveCalendarEvent,
} from "../types/mail";

interface CalendarModalProps {
  open: boolean;
  activeAccountId: string | null;
  events: CalendarEvent[];
  isBusy: boolean;
  onSaveEvent: (req: SaveCalendarEvent) => Promise<void>;
  onSetRsvp: (id: string, rsvp: RsvpStatus) => Promise<void>;
  onDeleteEvent: (id: string) => Promise<void>;
  onImportIcsText: (icsText: string) => Promise<void>;
  onExportIcs: () => Promise<void>;
  onClose: () => void;
}

export function CalendarModal({
  open,
  activeAccountId,
  events,
  isBusy,
  onSaveEvent,
  onSetRsvp,
  onDeleteEvent,
  onImportIcsText,
  onExportIcs,
  onClose,
}: CalendarModalProps) {
  const dialogRef = useRef<HTMLDialogElement | null>(null);
  const [showAll, setShowAll] = useState(true);
  const [showIcsPaste, setShowIcsPaste] = useState(false);
  const [icsPasteText, setIcsPasteText] = useState("");
  const [editingId, setEditingId] = useState<string | null>(null);
  const [summary, setSummary] = useState("");
  const [location, setLocation] = useState("");
  const [description, setDescription] = useState("");
  const [startInput, setStartInput] = useState(() =>
    unixToLocalDatetimeInput(Math.floor(Date.now() / 1000) + 3600),
  );
  const [endInput, setEndInput] = useState(() =>
    unixToLocalDatetimeInput(Math.floor(Date.now() / 1000) + 7200),
  );
  const [allDay, setAllDay] = useState(false);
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

  const visibleEvents = useMemo(() => {
    if (showAll) return events;
    const nowSecs = Math.floor(Date.now() / 1000) - 3600;
    return events.filter((ev) => ev.end_ts >= nowSecs);
  }, [events, showAll]);

  const dayGroups = useMemo(
    () => groupEventsByDay(visibleEvents),
    [visibleEvents],
  );

  const resetForm = () => {
    setEditingId(null);
    setSummary("");
    setLocation("");
    setDescription("");
    const now = Math.floor(Date.now() / 1000);
    setStartInput(unixToLocalDatetimeInput(now + 3600));
    setEndInput(unixToLocalDatetimeInput(now + 7200));
    setAllDay(false);
    setError(null);
  };

  const loadEvent = (ev: CalendarEvent) => {
    setEditingId(ev.id);
    setSummary(ev.summary);
    setLocation(ev.location);
    setDescription(ev.description);
    setStartInput(unixToLocalDatetimeInput(ev.start_ts));
    setEndInput(unixToLocalDatetimeInput(ev.end_ts));
    setAllDay(ev.all_day);
    setError(null);
  };

  const handleSave = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    if (!summary.trim()) {
      setError("Укажите название события.");
      return;
    }
    const startMs = Date.parse(startInput);
    const endMs = Date.parse(endInput);
    if (Number.isNaN(startMs) || Number.isNaN(endMs) || endMs < startMs) {
      setError("Укажите корректный интервал даты и времени.");
      return;
    }

    try {
      await onSaveEvent({
        id: editingId,
        account_id: activeAccountId,
        summary: summary.trim(),
        location: location.trim(),
        description: description.trim(),
        organizer: "",
        attendees: [],
        start_ts: Math.floor(startMs / 1000),
        end_ts: Math.floor(endMs / 1000),
        all_day: allDay,
        rsvp_status: "accepted",
      });
      resetForm();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleImportIcs = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    if (!icsPasteText.trim()) return;
    try {
      await onImportIcsText(icsPasteText);
      setIcsPasteText("");
      setShowIcsPaste(false);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  return (
    <dialog
      ref={dialogRef}
      onClose={onClose}
      aria-labelledby="calendar-modal-title"
      className="m-auto w-full max-w-4xl rounded-xl border border-slate-700 bg-slate-900 p-0 text-slate-100 shadow-2xl backdrop:bg-slate-950/75"
    >
      <div className="flex max-h-[85vh] flex-col">
        {/* Header */}
        <header className="flex items-center justify-between border-b border-slate-800 px-5 py-3.5">
          <div className="flex items-center gap-2.5">
            <Calendar className="h-4 w-4 text-blue-400" aria-hidden="true" />
            <div>
              <h2
                id="calendar-modal-title"
                className="text-sm font-semibold text-slate-100"
              >
                Календарь и приглашения ({events.length})
              </h2>
              <p className="text-xs text-slate-400">
                Расписание событий, RSVP-ответы и импорт RFC 5545 (.ics)
              </p>
            </div>
          </div>
          <div className="flex items-center gap-2">
            <button
              type="button"
              disabled={isBusy || events.length === 0}
              onClick={() => void onExportIcs()}
              className="inline-flex items-center gap-1.5 rounded-md border border-slate-700 bg-slate-800 px-2.5 py-1.5 text-xs text-slate-200 hover:bg-slate-700 disabled:opacity-50"
            >
              <Download className="h-3.5 w-3.5 text-emerald-400" aria-hidden="true" />
              <span>Экспорт .ics</span>
            </button>
            <button
              type="button"
              onClick={() => setShowIcsPaste((v) => !v)}
              className="inline-flex items-center gap-1.5 rounded-md border border-slate-700 bg-slate-800 px-2.5 py-1.5 text-xs text-slate-200 hover:bg-slate-700"
            >
              <Upload className="h-3.5 w-3.5 text-blue-400" aria-hidden="true" />
              <span>Импорт .ics</span>
            </button>
            <button
              type="button"
              onClick={onClose}
              aria-label="Закрыть календарь"
              className="rounded-md p-1 text-slate-400 hover:bg-slate-800 hover:text-slate-100"
            >
              <X className="h-4 w-4" aria-hidden="true" />
            </button>
          </div>
        </header>

        {/* Optional .ics paste box */}
        {showIcsPaste && (
          <form
            onSubmit={(e) => void handleImportIcs(e)}
            className="space-y-2 border-b border-slate-800 bg-slate-950/70 px-5 py-3 text-xs"
          >
            <label htmlFor="ics-paste-area" className="block text-slate-300">
              Вставьте содержимое файла <code className="font-mono">.ics</code> (BEGIN:VCALENDAR...)
            </label>
            <textarea
              id="ics-paste-area"
              rows={4}
              value={icsPasteText}
              onChange={(e) => setIcsPasteText(e.target.value)}
              placeholder="BEGIN:VCALENDAR&#10;BEGIN:VEVENT&#10;SUMMARY:Встреча&#10;DTSTART:20261220T100000Z&#10;DTEND:20261220T110000Z&#10;END:VEVENT&#10;END:VCALENDAR"
              className="w-full rounded-md border border-slate-700 bg-slate-900 p-2 font-mono text-[11px] text-slate-100 focus:border-blue-500 focus:outline-none"
            />
            <div className="flex justify-end gap-2">
              <button
                type="button"
                onClick={() => setShowIcsPaste(false)}
                className="rounded border border-slate-700 px-2.5 py-1 text-slate-300 hover:bg-slate-800"
              >
                Отмена
              </button>
              <button
                type="submit"
                disabled={isBusy}
                className="rounded bg-blue-600 px-3 py-1 font-medium text-white hover:bg-blue-500 disabled:opacity-50"
              >
                Импортировать
              </button>
            </div>
          </form>
        )}

        {/* Body */}
        <div className="grid flex-1 grid-cols-1 gap-5 overflow-y-auto p-5 text-xs md:grid-cols-5">
          {/* Agenda list */}
          <div className="space-y-3 md:col-span-3">
            <div className="flex items-center justify-between">
              <div className="flex items-center gap-1.5">
                <button
                  type="button"
                  onClick={() => setShowAll(false)}
                  className={`rounded-md px-2.5 py-1 text-[11px] font-medium ${
                    !showAll
                      ? "bg-blue-600 text-white"
                      : "bg-slate-800 text-slate-300 hover:bg-slate-700"
                  }`}
                >
                  Предстоящие
                </button>
                <button
                  type="button"
                  onClick={() => setShowAll(true)}
                  className={`rounded-md px-2.5 py-1 text-[11px] font-medium ${
                    showAll
                      ? "bg-blue-600 text-white"
                      : "bg-slate-800 text-slate-300 hover:bg-slate-700"
                  }`}
                >
                  Все ({events.length})
                </button>
              </div>
              <button
                type="button"
                onClick={resetForm}
                className="inline-flex items-center gap-1 rounded px-2 py-1 text-[11px] text-blue-400 hover:bg-slate-800"
              >
                <Plus className="h-3 w-3" aria-hidden="true" />
                Новое событие
              </button>
            </div>

            {dayGroups.length === 0 ? (
              <div className="rounded-lg border border-dashed border-slate-800 p-6 text-center text-slate-500">
                Событий пока нет. Создайте событие справа или примите приглашение `.ics` в письме.
              </div>
            ) : (
              <div className="space-y-3">
                {dayGroups.map((group) => (
                  <section key={group.dayKey}>
                    <h3 className="mb-1.5 text-[11px] font-semibold tracking-wider text-slate-400 uppercase">
                      {group.label}
                    </h3>
                    <ul className="space-y-1.5">
                      {group.events.map((ev) => (
                        <li
                          key={ev.id}
                          className={`rounded-lg border p-3 transition ${
                            editingId === ev.id
                              ? "border-blue-500/60 bg-blue-950/30"
                              : "border-slate-800 bg-slate-950/60 hover:border-slate-700"
                          }`}
                        >
                          <div className="flex items-start justify-between gap-2">
                            <button
                              type="button"
                              onClick={() => loadEvent(ev)}
                              className="min-w-0 flex-1 text-left"
                            >
                              <div className="font-medium text-slate-100">
                                {ev.summary}
                              </div>
                              <div className="mt-1 flex flex-wrap items-center gap-x-2.5 gap-y-0.5 text-[11px] text-slate-400">
                                <span className="inline-flex items-center gap-1">
                                  <Clock className="h-3 w-3" aria-hidden="true" />
                                  {formatEventDateTimeRange(
                                    ev.start_ts,
                                    ev.end_ts,
                                    ev.all_day,
                                  )}
                                </span>
                                {ev.location && (
                                  <span className="inline-flex items-center gap-1">
                                    <MapPin className="h-3 w-3" aria-hidden="true" />
                                    {ev.location}
                                  </span>
                                )}
                              </div>
                              {ev.organizer && (
                                <div className="mt-0.5 text-[11px] text-slate-500">
                                  Организатор: {ev.organizer}
                                </div>
                              )}
                            </button>

                            <button
                              type="button"
                              disabled={isBusy}
                              onClick={() => void onDeleteEvent(ev.id)}
                              aria-label={`Удалить событие ${ev.summary}`}
                              className="rounded p-1 text-slate-500 hover:bg-slate-800 hover:text-rose-400"
                            >
                              <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
                            </button>
                          </div>

                          {/* RSVP status strip */}
                          <div className="mt-2 flex flex-wrap items-center gap-1 border-t border-slate-800/80 pt-2">
                            <span className="mr-1 text-[10px] text-slate-500">
                              Статус: {rsvpLabel(ev.rsvp_status)}
                            </span>
                            <button
                              type="button"
                              disabled={isBusy}
                              onClick={() => void onSetRsvp(ev.id, "accepted")}
                              className={`inline-flex items-center gap-1 rounded px-2 py-0.5 text-[10px] ${
                                ev.rsvp_status === "accepted"
                                  ? "bg-emerald-600/30 text-emerald-200"
                                  : "bg-slate-900 text-slate-400 hover:bg-slate-800"
                              }`}
                            >
                              <Check className="h-3 w-3" aria-hidden="true" />
                              Да
                            </button>
                            <button
                              type="button"
                              disabled={isBusy}
                              onClick={() => void onSetRsvp(ev.id, "tentative")}
                              className={`inline-flex items-center gap-1 rounded px-2 py-0.5 text-[10px] ${
                                ev.rsvp_status === "tentative"
                                  ? "bg-amber-600/30 text-amber-200"
                                  : "bg-slate-900 text-slate-400 hover:bg-slate-800"
                              }`}
                            >
                              <HelpCircle className="h-3 w-3" aria-hidden="true" />
                              Возможно
                            </button>
                            <button
                              type="button"
                              disabled={isBusy}
                              onClick={() => void onSetRsvp(ev.id, "declined")}
                              className={`inline-flex items-center gap-1 rounded px-2 py-0.5 text-[10px] ${
                                ev.rsvp_status === "declined"
                                  ? "bg-rose-600/30 text-rose-200"
                                  : "bg-slate-900 text-slate-400 hover:bg-slate-800"
                              }`}
                            >
                              <X className="h-3 w-3" aria-hidden="true" />
                              Нет
                            </button>
                          </div>
                        </li>
                      ))}
                    </ul>
                  </section>
                ))}
              </div>
            )}
          </div>

          {/* Create / Edit event form */}
          <form
            onSubmit={(e) => void handleSave(e)}
            className="space-y-3 rounded-lg border border-slate-800 bg-slate-950/60 p-4 md:col-span-2"
          >
            <h3 className="font-semibold text-slate-200">
              {editingId ? "Редактировать событие" : "Новое событие"}
            </h3>

            {error && (
              <div
                role="alert"
                className="rounded-md border border-rose-500/40 bg-rose-950/60 px-2.5 py-1.5 text-rose-200"
              >
                {error}
              </div>
            )}

            <div>
              <label htmlFor="ev-summary" className="mb-1 block text-slate-400">
                Название *
              </label>
              <input
                id="ev-summary"
                type="text"
                required
                value={summary}
                onChange={(e) => setSummary(e.target.value)}
                placeholder="Еженедельная планёрка"
                className="w-full rounded-md border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none"
              />
            </div>

            <div>
              <label htmlFor="ev-start" className="mb-1 block text-slate-400">
                Начало
              </label>
              <input
                id="ev-start"
                type="datetime-local"
                value={startInput}
                onChange={(e) => setStartInput(e.target.value)}
                className="w-full rounded-md border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none"
              />
            </div>

            <div>
              <label htmlFor="ev-end" className="mb-1 block text-slate-400">
                Окончание
              </label>
              <input
                id="ev-end"
                type="datetime-local"
                value={endInput}
                onChange={(e) => setEndInput(e.target.value)}
                className="w-full rounded-md border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none"
              />
            </div>

            <label className="flex items-center gap-2 text-slate-300">
              <input
                type="checkbox"
                checked={allDay}
                onChange={(e) => setAllDay(e.target.checked)}
                className="rounded border-slate-600 bg-slate-900 text-blue-600"
              />
              <span>Весь день</span>
            </label>

            <div>
              <label htmlFor="ev-location" className="mb-1 block text-slate-400">
                Место / ссылка
              </label>
              <input
                id="ev-location"
                type="text"
                value={location}
                onChange={(e) => setLocation(e.target.value)}
                placeholder="Переговорная 3 или ссылка на звонок"
                className="w-full rounded-md border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none"
              />
            </div>

            <div>
              <label htmlFor="ev-desc" className="mb-1 block text-slate-400">
                Описание
              </label>
              <textarea
                id="ev-desc"
                rows={3}
                value={description}
                onChange={(e) => setDescription(e.target.value)}
                placeholder="Повестка встречи..."
                className="w-full rounded-md border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none"
              />
            </div>

            <div className="flex items-center justify-end gap-2">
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
