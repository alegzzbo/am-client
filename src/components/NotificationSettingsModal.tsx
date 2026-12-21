import { useEffect, useId, useRef, useState } from "react";
import { Bell, X } from "lucide-react";
import { SoundPicker } from "./SoundPicker";
import { useQueryClient } from "@tanstack/react-query";
import { mailApi, formatCommandError } from "../lib/tauriApi";
import { readSettings, saveSettings, type SettingsFile } from "../lib/settingsFile";

import type {
  NotificationScopeFilter,
  NotificationSettings,
} from "../types/mail";

interface NotificationSettingsModalProps {
  open: boolean;
  settings: NotificationSettings | null;
  isSaving: boolean;
  onSave: (settings: NotificationSettings) => Promise<void>;
  onClose: () => void;
}

function minutesToTimeStr(mins: number): string {
  const clamped = Math.max(0, Math.min(1439, mins));
  const h = Math.floor(clamped / 60);
  const m = clamped % 60;
  return `${String(h).padStart(2, "0")}:${String(m).padStart(2, "0")}`;
}

function timeStrToMinutes(value: string, fallback: number): number {
  const parts = value.split(":");
  if (parts.length !== 2) return fallback;
  const h = Number.parseInt(parts[0], 10);
  const m = Number.parseInt(parts[1], 10);
  if (Number.isNaN(h) || Number.isNaN(m) || h < 0 || h > 23 || m < 0 || m > 59) {
    return fallback;
  }
  return h * 60 + m;
}

export function NotificationSettingsModal({
  open,
  settings,
  isSaving,
  onSave,
  onClose,
}: NotificationSettingsModalProps) {
  const dialogRef = useRef<HTMLDialogElement | null>(null);
  const headingId = useId();
  const cache = useQueryClient();
  const [startup, setStartup] = useState<boolean | null>(null);
  const [originalStartup, setOriginalStartup] = useState<boolean | null>(null);
  const [busy, setBusy] = useState(false);
  const [pending, setPending] = useState<SettingsFile | null>(null);
  const [notice, setNotice] = useState("");
  const picker = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (!open) return;
    void mailApi.windowsStartup().then(value => {
      setStartup(value);
      setOriginalStartup(value);
    }).catch(err => setNotice(formatCommandError(err)));
  }, [open]);

  const transfer = async (operation: () => Promise<void>) => {
    setBusy(true);
    setNotice("");
    try { await operation(); }
    catch (err) { setNotice(formatCommandError(err)); }
    finally { setBusy(false); }
  };

  const [enabled, setEnabled] = useState(true);
  const [auto, setAuto] = useState(true);
  const [interval, setIntervalMinutes] = useState("5");
  const [limit, setLimit] = useState("500");
  const [downloadAll, setDownloadAll] = useState(false);
  const [undoSeconds, setUndoSeconds] = useState("7");
  const [soundEnabled, setSoundEnabled] = useState(true);
  const [soundFile, setSoundFile] = useState<string | null>(null);
  const [soundBusy, setSoundBusy] = useState(false);
  const [quietEnabled, setQuietEnabled] = useState(false);
  const [quietStart, setQuietStart] = useState("23:00");
  const [quietEnd, setQuietEnd] = useState("07:00");
  const [scopeFilter, setScopeFilter] =
    useState<NotificationScopeFilter>("inbox_only");
  const [stormThreshold, setStormThreshold] = useState("5");
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;
    if (open) {
      const current: NotificationSettings = settings ?? {
        sync_interval_minutes: 5,
        messages_per_folder: 500,
        scope_id: "global",
        enabled: true,
        sound_enabled: true,
        quiet_hours_enabled: false,
        quiet_start_minute: 23 * 60,
        quiet_end_minute: 7 * 60,
        scope_filter: "inbox_only" as const,
        storm_threshold: 5,
      };
      setEnabled(current.enabled);
      setAuto(current.sync_interval_minutes > 0);
      setIntervalMinutes(String(current.sync_interval_minutes || 5));
      setLimit(String(current.messages_per_folder));
      setDownloadAll(current.download_all ?? false);
      setUndoSeconds(String(current.undo_send_seconds ?? 7));
      setSoundEnabled(current.sound_enabled);
      setSoundFile(current.sound_file ?? null);
      setQuietEnabled(current.quiet_hours_enabled);
      setQuietStart(minutesToTimeStr(current.quiet_start_minute));
      setQuietEnd(minutesToTimeStr(current.quiet_end_minute));
      setScopeFilter(current.scope_filter);
      setStormThreshold(String(current.storm_threshold));
      setError(null);
      if (!dialog.open) dialog.showModal();
    } else if (dialog.open) {
      dialog.close();
    }
  }, [open, settings]);

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    const threshold = Number.parseInt(stormThreshold, 10);
    if (Number.isNaN(threshold) || threshold < 1 || threshold > 100) {
      setError("Порог сводного уведомления должен быть от 1 до 100.");
      return;
    }

    try {
      if (startup !== null && startup !== originalStartup) {
        setOriginalStartup(await mailApi.windowsStartup(startup));
      }
      await onSave({
        sync_interval_minutes: auto ? Number(interval) : 0,
        messages_per_folder: downloadAll ? settings?.messages_per_folder ?? 500 : Number(limit),
        download_all: downloadAll,
        undo_send_seconds: Number(undoSeconds),
        scope_id: settings?.scope_id ?? "global",
        enabled,
        sound_enabled: soundEnabled,
        sound_file: soundFile,
        quiet_hours_enabled: quietEnabled,
        quiet_start_minute: timeStrToMinutes(quietStart, 23 * 60),
        quiet_end_minute: timeStrToMinutes(quietEnd, 7 * 60),
        scope_filter: scopeFilter,
        storm_threshold: threshold,
      });
      onClose();
    } catch (err) {
      setError(formatCommandError(err));
    }
  };

  return (
    <dialog
      ref={dialogRef}
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
      onClick={(e) => {
        if (e.target === dialogRef.current) onClose();
      }}
      aria-labelledby={headingId}
      className="m-auto max-h-[92vh] w-full max-w-lg overflow-y-auto rounded-xl border border-slate-700 bg-slate-900 p-0 text-slate-100 shadow-2xl"
    >
      <div className="flex items-center justify-between border-b border-slate-800 px-5 py-3.5">
        <div className="flex items-center gap-2">
          <Bell className="h-4 w-4 text-blue-400" aria-hidden="true" />
          <h2 id={headingId} className="text-sm font-semibold text-slate-50">
            Синхронизация и уведомления
          </h2>
        </div>
        <button
          type="button"
          onClick={onClose}
          aria-label="Закрыть настройки уведомлений"
          className="rounded-md p-1 text-slate-400 hover:bg-slate-800 hover:text-slate-100"
        >
          <X className="h-4 w-4" aria-hidden="true" />
        </button>
      </div>

      <form onSubmit={handleSubmit} className="space-y-4 px-5 py-4 text-xs">
        <label className="flex items-center gap-2">
          <input type="checkbox" checked={startup ?? false} disabled={startup === null}
            className="accent-blue-500" onChange={e => setStartup(e.target.checked)}/>
          Запускать AM Client в трее при входе в Windows
        </label>
        <fieldset className="space-y-3 rounded-lg border border-slate-700 p-3">
          <legend className="px-1 font-medium text-slate-200">Все почтовые ящики</legend>
          <label className="flex items-center gap-2">
            <input type="checkbox" checked={auto} onChange={(e) => setAuto(e.target.checked)} className="accent-blue-500" />
            Проверять почту автоматически
          </label>
          <div className="grid grid-cols-2 gap-3">
            <label className="flex flex-col gap-1 text-slate-300">
              Интервал, мин
              <input type="number" min="1" max="1440" required disabled={!auto}
                value={interval} onChange={(e) => setIntervalMinutes(e.target.value)}
                className="rounded-md border border-slate-700 bg-slate-950 px-2.5 py-2 disabled:opacity-45" />
            </label>
            <label className="flex flex-col gap-1 text-slate-300">
              Писем на папку
              <input type="number" min="1" max="10000" required value={limit} disabled={downloadAll}
                onChange={(e) => setLimit(e.target.value)}
                className="rounded-md border border-slate-700 bg-slate-950 px-2.5 py-2 disabled:opacity-45" />
            </label>
          </div>
          <label className="flex items-center gap-2">
            <input id="download-all" type="checkbox" checked={downloadAll}
              onChange={(e) => setDownloadAll(e.target.checked)} className="accent-blue-500" />
            Загрузить все письма без ограничения
          </label>
          <p className="leading-relaxed text-slate-400">
            {auto ? "Проверка работает и в трее. Если сервер поддерживает мгновенную доставку, письма могут прийти раньше." : "Нажмите «Синхронизировать», чтобы получить почту."}
            {" "}Поиск работает по загруженным письмам. {downloadAll
              ? "Первая загрузка всей истории может занять много времени и места на диске. Крупные вложения загрузятся при открытии."
              : "Увеличьте лимит для загрузки истории. Уменьшение лимита не удаляет письма."}
          </p>
          <label className="flex items-center justify-between gap-2 text-slate-200">
            Время на отмену отправки, с
            <input id="undo-seconds" type="number" min="0" max="60" required value={undoSeconds}
              onChange={(e) => setUndoSeconds(e.target.value)}
              className="w-20 rounded-md border border-slate-700 bg-slate-950 px-2.5 py-1.5" />
          </label>
          <p className="text-slate-400">От 0 до 60 секунд. При 0 письмо сразу передаётся на отправку.</p>
        </fieldset>
        <div className="space-y-2">
          <label className="flex items-center gap-2 text-slate-200">
            <input
              type="checkbox"
              checked={enabled}
              onChange={(e) => setEnabled(e.target.checked)}
              className="accent-blue-500"
            />
            <span>Включить системные уведомления о новых письмах</span>
          </label>

          <label className="flex items-center gap-2 text-slate-200">
            <input
              type="checkbox"
              checked={soundEnabled}
              disabled={!enabled}
              onChange={(e) => setSoundEnabled(e.target.checked)}
              className="accent-blue-500"
            />
            <span>Звуковой сигнал при получении письма</span>
          </label>
          <SoundPicker file={soundFile} onChange={setSoundFile} sound={soundEnabled}
            onBusy={setSoundBusy} />
        </div>

        <fieldset className="space-y-2 rounded-lg border border-slate-800 p-3">
          <legend className="px-1 font-medium text-slate-300">
            Тихие часы («Не беспокоить»)
          </legend>
          <label className="flex items-center gap-2 text-slate-200">
            <input
              type="checkbox"
              checked={quietEnabled}
              disabled={!enabled}
              onChange={(e) => setQuietEnabled(e.target.checked)}
              className="accent-blue-500"
            />
            <span>Не показывать уведомления в указанный интервал</span>
          </label>
          <div className="grid grid-cols-2 gap-3 pt-1">
            <div className="flex flex-col gap-1">
              <label htmlFor="quiet-start" className="text-slate-400">
                Начало
              </label>
              <input
                id="quiet-start"
                type="time"
                disabled={!enabled || !quietEnabled}
                value={quietStart}
                onChange={(e) => setQuietStart(e.target.value)}
                className="rounded-md border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-slate-100 disabled:opacity-45"
              />
            </div>
            <div className="flex flex-col gap-1">
              <label htmlFor="quiet-end" className="text-slate-400">
                Окончание
              </label>
              <input
                id="quiet-end"
                type="time"
                disabled={!enabled || !quietEnabled}
                value={quietEnd}
                onChange={(e) => setQuietEnd(e.target.value)}
                className="rounded-md border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-slate-100 disabled:opacity-45"
              />
            </div>
          </div>
        </fieldset>

        <div className="flex flex-col gap-1">
          <label htmlFor="notif-scope" className="text-slate-300">
            По каким письмам уведомлять
          </label>
          <select
            id="notif-scope"
            disabled={!enabled}
            value={scopeFilter}
            onChange={(e) =>
              setScopeFilter(e.target.value as NotificationScopeFilter)
            }
            className="rounded-md border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-slate-100 disabled:opacity-45"
          >
            <option value="inbox_only">Только папка «Входящие»</option>
            <option value="all_folders">Все папки (кроме Спама/Корзины)</option>
            <option value="important_only">Только важные (с флагом)</option>
          </select>
        </div>

        <div className="flex flex-col gap-1">
          <label htmlFor="notif-storm" className="text-slate-300">
            Объединять в сводку, если новых писем больше
          </label>
          <input
            id="notif-storm"
            type="text"
            inputMode="numeric"
            disabled={!enabled}
            value={stormThreshold}
            onChange={(e) => setStormThreshold(e.target.value)}
            className="w-24 rounded-md border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-slate-100 disabled:opacity-45"
          />
        </div>

        <fieldset className="space-y-2 rounded-lg border border-slate-700 p-3" disabled={busy || isSaving || soundBusy}>
          <legend className="px-1 font-medium">Перенос настроек</legend>
          <p className="text-slate-400">Сохранённые настройки, серверы, правила, звуки, шаблоны, подписи, макросы и папки. Пароли, токены и письма в файл не входят. Автозапуск настраивается на каждом компьютере отдельно.</p>
          <div className="flex gap-2">
            <button type="button" className="rounded border border-slate-600 px-2 py-1 hover:bg-slate-800"
              onClick={() => void transfer(async () => saveSettings(await mailApi.exportSettings()))}>Экспорт в JSON</button>
            <button type="button" className="rounded border border-slate-600 px-2 py-1 hover:bg-slate-800"
              onClick={() => picker.current?.click()}>Импорт из JSON</button>
            <input ref={picker} hidden type="file" accept=".json,application/json" onChange={e => {
              const file = e.target.files?.[0];
              e.target.value = "";
              setPending(null);
              if (file) void transfer(async () => setPending(await readSettings(file)));
            }}/>
          </div>
          {pending && <div className="space-y-2 rounded bg-slate-950 p-3">
            <p>Ящиков — {pending.accounts.length}, правил — {pending.rules.length}, шаблонов — {pending.templates.length}, подписей — {pending.signatures.length}.</p>
            <p className="text-amber-200">Импортируйте только свой файл. Настройки и одноимённые записи будут обновлены. Правила могут удалять письма, шаблоны могут добавлять получателей.</p>
            <button type="button" className="mr-3 rounded bg-blue-600 px-2 py-1" onClick={() => void transfer(async () => {
              await mailApi.importSettings(pending);
              setPending(null);
              await cache.invalidateQueries();
              setNotice("Настройки импортированы.");
            })}>Применить импорт</button>
            <button type="button" onClick={() => setPending(null)}>Отмена</button>
          </div>}
          {busy && <p role="status">Обработка настроек…</p>}
          {notice && <p role="status" className="break-words text-blue-200">{notice}</p>}
        </fieldset>
        {error && (
          <div
            role="alert"
            className="rounded-md border border-rose-500/40 bg-rose-950/60 px-3 py-2 text-rose-200"
          >
            {error}
          </div>
        )}

        <div className="flex items-center justify-end gap-2 border-t border-slate-800 pt-3">
          <button
            type="button"
            onClick={onClose}
            className="rounded-md border border-slate-700 px-3 py-1.5 font-medium text-slate-300 hover:bg-slate-800"
          >
            Отмена
          </button>
          <button
            type="submit"
            disabled={isSaving || soundBusy || busy || Boolean(pending)}
            className="rounded-md bg-blue-600 px-4 py-1.5 font-medium text-white transition hover:bg-blue-500 disabled:opacity-50"
          >
            {isSaving ? "Сохранение..." : "Сохранить"}
          </button>
        </div>
      </form>
    </dialog>
  );
}
