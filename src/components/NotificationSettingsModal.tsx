import { useEffect, useId, useRef, useState } from "react";
import { Bell, LockKeyhole, RefreshCw, Settings2, ArrowLeftRight, X } from "lucide-react";
import { SoundPicker } from "./SoundPicker";
import { useQueryClient } from "@tanstack/react-query";
import { mailApi, formatCommandError } from "../lib/tauriApi";
import { readBackup, readSettings, saveBackup, saveSettings, type SettingsFile } from "../lib/settingsFile";

import type {
  NotificationScopeFilter,
  NotificationSettings,
} from "../types/mail";

const sections = [
  { id: "sync", label: "Почта", Icon: RefreshCw },
  { id: "alerts", label: "Уведомления", Icon: Bell },
  { id: "transfer", label: "Перенос", Icon: ArrowLeftRight },
] as const;
type Section = typeof sections[number]["id"];

interface NotificationSettingsModalProps {
  open: boolean;
  initialArchive: File | null;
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
  initialArchive,
  settings,
  isSaving,
  onSave,
  onClose,
}: NotificationSettingsModalProps) {
  const dialogRef = useRef<HTMLDialogElement | null>(null);
  const headingId = useId();
  const [section, setSection] = useState<Section>(initialArchive ? "transfer" : "sync");
  const content = useRef<HTMLDivElement>(null);
  const cache = useQueryClient();
  const [startup, setStartup] = useState<boolean | null>(null);
  const [originalStartup, setOriginalStartup] = useState<boolean | null>(null);
  const [busy, setBusy] = useState(false);
  const [pending, setPending] = useState<SettingsFile | null>(null);
  const [notice, setNotice] = useState("");
  const picker = useRef<HTMLInputElement>(null);
  const archivePicker = useRef<HTMLInputElement>(null);
  const [backup, setBackup] = useState<File | "export" | null>(initialArchive);
  const passwordInput = useRef<HTMLInputElement>(null);
  const [password, setPassword] = useState("");
  const [repeat, setRepeat] = useState("");
  const [includeOauth, setIncludeOauth] = useState(false);
  const exporting = backup === "export";
  const passwordError = exporting && [...password.trim()].length < 12
    ? "Введите минимум 12 символов."
    : exporting && password !== repeat ? "Пароли не совпадают." : "";

  const changeBackup = (mode: typeof backup) => {
    setPassword("");
    setRepeat("");
    setIncludeOauth(false);
    setNotice("");
    setBackup(mode);
  };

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

  const runBackup = () => {
    if (!backup || !password || passwordError || busy) return;
    void transfer(async () => {
      let summary: string;
      let logins: string[];
      if (backup === "export") {
        const result = await mailApi.exportBackup(password, includeOauth);
        saveBackup(result.archive);
        summary = "Архив создан. Сохраните его отдельно от мастер-пароля.";
        logins = result.requires_login;
      } else {
        const result = await mailApi.importBackup(password, await readBackup(backup));
        summary = `Добавлено ящиков — ${result.added}. Уже подключено — ${result.existing}. Настройки применены.`;
        logins = result.requires_login;
        await cache.invalidateQueries();
      }
      changeBackup(null);
      setNotice(logins.length
        ? summary + " Потребуется вход через настройки ящика — " + logins.join(", ") + "."
        : summary);
    });
  };

  const [enabled, setEnabled] = useState(true);
  const [auto, setAuto] = useState(true);
  const [interval, setIntervalMinutes] = useState("5");
  const [limit, setLimit] = useState("500");
  const [downloadAll, setDownloadAll] = useState(false);
  const [undoSeconds, setUndoSeconds] = useState("7");
  const [pastePlainText, setPastePlainText] = useState(false);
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
      setPastePlainText(current.paste_plain_text ?? false);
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

  useEffect(() => {
    if (open && backup) {
      passwordInput.current?.focus();
      passwordInput.current?.scrollIntoView({ block: "center" });
    }
  }, [open, backup]);

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (busy || backup || pending || isSaving || soundBusy || section === "transfer") return;
    setError(null);
    const invalid = e.currentTarget.querySelector<HTMLInputElement>("input:invalid");
    if (invalid) {
      setSection(invalid.closest("[data-section=alerts]") ? "alerts" : "sync");
      requestAnimationFrame(() => invalid.reportValidity());
      return;
    }
    const threshold = Number(stormThreshold);

    try {
      if (startup !== null && startup !== originalStartup) {
        setOriginalStartup(await mailApi.windowsStartup(startup));
      }
      await onSave({
        sync_interval_minutes: auto ? Number(interval) : 0,
        messages_per_folder: downloadAll ? settings?.messages_per_folder ?? 500 : Number(limit),
        download_all: downloadAll,
        undo_send_seconds: Number(undoSeconds),
        paste_plain_text: pastePlainText,
        scope_id: settings?.scope_id ?? "global",
        enabled,
        sound_enabled: soundEnabled,
        sound_file: soundFile,
        quiet_hours_enabled: quietEnabled,
        quiet_start_minute: timeStrToMinutes(quietStart, 23 * 60),
        quiet_end_minute: timeStrToMinutes(quietEnd, 7 * 60),
        scope_filter: scopeFilter,
        storm_threshold: Number.isInteger(threshold) && threshold >= 1 && threshold <= 100
          ? threshold : settings?.storm_threshold ?? 5,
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
        if (!busy) onClose();
      }}
      onClick={(e) => {
        if (!busy && e.target === dialogRef.current) onClose();
      }}
      aria-labelledby={headingId}
      className="m-auto h-[min(580px,92vh)] w-full max-w-xl flex-col overflow-hidden rounded-xl border border-slate-700 bg-slate-900 p-0 text-slate-100 shadow-2xl open:flex"
    >
      <div className="flex shrink-0 items-center justify-between px-5 pt-4 pb-3">
        <div className="flex items-center gap-2">
          <Settings2 className="h-4 w-4 text-blue-400" aria-hidden="true" />
          <h2 id={headingId} className="text-sm font-semibold text-slate-50">
            Настройки почты
          </h2>
        </div>
        <button
          type="button"
          onClick={onClose}
          aria-label="Закрыть настройки уведомлений"
          disabled={busy}
          className="rounded-md p-1 text-slate-400 hover:bg-slate-800 hover:text-slate-100"
        >
          <X className="h-4 w-4" aria-hidden="true" />
        </button>
      </div>

      <div role="group" aria-label="Разделы настроек" className="mx-5 mb-2 flex shrink-0 gap-1 rounded-lg bg-slate-950/70 p-1">
        {sections.map(({ id, label, Icon }) => (
          <button type="button" key={id} aria-pressed={section === id}
            disabled={busy || isSaving || soundBusy}
            onClick={() => {
              if (section === id) return;
              if (section === "transfer") {
                changeBackup(null);
                setPending(null);
              }
              setSection(id);
              setError(null);
              content.current?.scrollTo(0,0);
            }}
            className={`inline-flex flex-1 items-center justify-center gap-2 rounded-md py-2 text-xs font-medium ${section === id
              ? "bg-blue-600/25 text-blue-200 ring-1 ring-blue-500/50" : "text-slate-400 hover:bg-slate-800 hover:text-slate-100"}`}>
            <Icon size={15}/>{label}
          </button>
        ))}
      </div>
      <form noValidate onSubmit={handleSubmit} className="flex min-h-0 flex-1 flex-col text-[13px]">
        <div ref={content} className="min-h-0 flex-1 overflow-y-auto px-5 py-3">
        <section hidden={section !== "sync"} data-section="sync" className="space-y-4">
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
          <label className="flex flex-col gap-1 text-slate-200">
            Вставка текста из буфера (Ctrl+V)
            <select
              id="paste-format"
              value={pastePlainText ? "plain" : "formatted"}
              onChange={(e) => setPastePlainText(e.target.value === "plain")}
              className="rounded-md border border-slate-700 bg-slate-950 px-2.5 py-2 text-slate-100"
            >
              <option value="formatted">С сохранением форматирования</option>
              <option value="plain">Только текст (без форматирования)</option>
            </select>
          </label>
        </fieldset>
        </section>
        <section hidden={section !== "alerts"} data-section="alerts" className="space-y-3">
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
          <div hidden={!quietEnabled} className="grid grid-cols-2 gap-3 pt-1">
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

        <div className="flex items-center justify-between gap-2">
          <label htmlFor="notif-storm" className="text-slate-300">
            Объединять в сводку, если новых писем больше
          </label>
          <input
            id="notif-storm"
            type="number" min="1" max="100" required
            disabled={!enabled}
            inputMode="numeric"
            value={stormThreshold}
            onChange={(e) => setStormThreshold(e.target.value)}
            className="w-24 rounded-md border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-slate-100 disabled:opacity-45"
          />
        </div>

        </section>
        <fieldset hidden={section !== "transfer"} className="space-y-3 rounded-lg border border-slate-700 p-3" disabled={busy || isSaving || soundBusy}>
          <legend className="px-1 font-medium">Перенос на другой компьютер</legend>
          {!pending && !backup && <>
          <p className="flex items-center gap-1.5 font-medium"><LockKeyhole size={14}/>Ящики и настройки с паролями</p>
          <p className="text-slate-400">Архив содержит сохранённые настройки, правила, звуки, шаблоны, подписи, макросы и пароли ящиков. Письма загрузятся при синхронизации. Автозапуск настраивается отдельно.</p>
          <div className="flex flex-wrap gap-2">
            <button type="button" className="rounded bg-blue-600 px-2.5 py-1.5 hover:bg-blue-500"
              onClick={() => changeBackup("export")}>Создать архив</button>
            <button type="button" className="rounded border border-slate-600 px-2.5 py-1.5 hover:bg-slate-800"
              onClick={() => archivePicker.current?.click()}>Восстановить из архива…</button>
            <input ref={archivePicker} hidden type="file" accept=".ambackup" onChange={e => {
              const file = e.target.files?.[0];
              e.target.value = "";
              if (file) changeBackup(file);
            }}/>
          </div>
          <p className="border-t border-slate-700 pt-2 text-slate-400">Только настройки и адреса серверов без паролей и токенов</p>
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
          </>}
          {backup && <div className="space-y-2" onKeyDown={event => {
            if (event.key === "Enter" && event.target instanceof HTMLInputElement && event.target.type === "password") {
              event.preventDefault();
              runBackup();
            }
          }}>
            {exporting ? <>
              <p>Задайте отдельный мастер-пароль для архива. Восстановить его нельзя.</p>
              <label className="flex items-start gap-2">
                <input type="checkbox" checked={includeOauth} onChange={e => setIncludeOauth(e.target.checked)}/>
                Включить токены обновления OAuth, если это разрешено провайдером и организацией
              </label>
              {includeOauth && <p className="text-amber-200">Перед переносом закройте клиент на старом ПК. Провайдер может потребовать повторный вход. Секреты приложений OAuth остаются на старом ПК.</p>}
            </> : <>
              <p className="break-all font-medium">{backup.name}</p>
              <p>Подключённые ящики сохранят свои серверы и пароли. Настройки и одноимённые записи обновятся.</p>
              <p className="text-amber-200">Открывайте только свои архивы. Правила могут удалять письма, шаблоны — добавлять получателей.</p>
            </>}
            <label className="block">Мастер-пароль архива
              <input ref={passwordInput} type="password" autoComplete={exporting ? "new-password" : "off"}
                className="mt-1 block w-full rounded border border-slate-600 bg-slate-900 p-2"
                value={password} onChange={e => setPassword(e.target.value)}/>
            </label>
            {exporting && <label className="block">Повторите мастер-пароль
              <input type="password" autoComplete="new-password" value={repeat} onChange={e => setRepeat(e.target.value)}
                className="mt-1 block w-full rounded border border-slate-600 bg-slate-900 p-2"/>
            </label>}
            {passwordError && <p className="text-amber-200">{passwordError}</p>}
            <button type="button" disabled={!password || !!passwordError} onClick={runBackup}
              className="mr-3 rounded bg-blue-600 px-3 py-1.5 disabled:opacity-50">
              {exporting ? "Зашифровать и сохранить" : "Восстановить ящики и настройки"}
            </button>
            <button type="button" onClick={() => changeBackup(null)}>Назад</button>
          </div>}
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
        </div>
        {error && (
          <div
            role="alert"
            className="mx-5 mb-2 rounded-md border border-rose-500/40 bg-rose-950/60 px-3 py-2 text-rose-200"
          >
            {error}
          </div>
        )}

        <div className="flex shrink-0 items-center justify-end gap-2 border-t border-slate-800 px-5 py-3">
          <button
            type="button"
            onClick={onClose}
            disabled={busy}
            className="rounded-md border border-slate-700 px-3 py-1.5 font-medium text-slate-300 hover:bg-slate-800"
          >
            {section === "transfer" ? "Закрыть" : "Отмена"}
          </button>
          {section !== "transfer" && <button
            type="submit"
            disabled={isSaving || soundBusy || busy || Boolean(pending) || Boolean(backup)}
            className="rounded-md bg-blue-600 px-4 py-1.5 font-medium text-white transition hover:bg-blue-500 disabled:opacity-50"
          >
            {isSaving ? "Сохранение..." : "Сохранить"}
          </button>}
        </div>
      </form>
    </dialog>
  );
}
