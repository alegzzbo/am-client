import { useEffect, useId, useRef, useState } from "react";
import { Play, Plus, Trash2, X } from "lucide-react";
import { SoundPicker } from "./SoundPicker";

import type {
  Account,
  Folder,
  MailRule,
  RetroactiveRunReport,
  RuleAction,
  RuleCondition,
  RuleMatchMode,
  RunRulesRequest,
  UpsertMailRuleRequest,
} from "../types/mail";

interface RulesModalProps {
  seed: { sender: string; subject: string; spam: boolean } | null;
  open: boolean;
  accounts: Account[];
  activeAccountId: string | null;
  activeFolderId: string | null;
  folders: Folder[];
  rules: MailRule[];
  isBusy: boolean;
  onCreateRule: (req: UpsertMailRuleRequest) => Promise<void>;
  onUpdateRule: (id: string, req: UpsertMailRuleRequest) => Promise<void>;
  onDeleteRule: (id: string) => Promise<void>;
  onRunRules: (req: RunRulesRequest) => Promise<RetroactiveRunReport>;
  onClose: () => void;
}

const CONDITION_TYPES: { id: RuleCondition["type"]; label: string }[] = [
  { id: "from_equals", label: "Адрес отправителя равен" },
  { id: "from_contains", label: "Отправитель содержит" },
  { id: "from_regex", label: "Отправитель (RegExp)" },
  { id: "to_cc_contains", label: "Получатели содержат" },
  { id: "subject_contains", label: "Тема содержит" },
  { id: "body_contains", label: "Текст содержит" },
  { id: "has_attachments", label: "Есть вложения" },
];

const ACTION_TYPES: { id: RuleAction["type"]; label: string }[] = [
  { id: "move_to_spam", label: "Переместить в спам" },
  { id: "move_to_folder", label: "Переместить в папку" },
  { id: "copy_to_folder", label: "Копировать в папку" },
  { id: "mark_as_read", label: "Пометить прочитанным" },
  { id: "set_flag", label: "Поставить флаг" },
  { id: "add_tag", label: "Добавить тег" },
  { id: "suppress_notification", label: "Подавить уведомление" },
  { id: "play_sound", label: "Проиграть звук" },
  { id: "move_to_trash", label: "Удалить в корзину" },
  { id: "delete_permanent", label: "Удалить безвозвратно" },
];

function makeDefaultCondition(type: RuleCondition["type"]): RuleCondition {
  if (type === "has_attachments") {
    return { type: "has_attachments", value: true };
  }
  return { type, value: "" } as RuleCondition;
}

function makeDefaultAction(
  type: RuleAction["type"],
  defaultFolderId: string,
): RuleAction {
  switch (type) {
    case "play_sound":
      return { type, file: "" };
    case "move_to_folder":
      return { type: "move_to_folder", folder_id: defaultFolderId };
    case "copy_to_folder":
      return { type: "copy_to_folder", folder_id: defaultFolderId };
    case "add_tag":
      return { type: "add_tag", tag_name: "Важно", color: "#3b82f6" };
    default:
      return { type } as RuleAction;
  }
}

export function RulesModal({
  seed,
  open,
  accounts,
  activeAccountId,
  activeFolderId,
  folders,
  rules,
  isBusy,
  onCreateRule,
  onUpdateRule,
  onDeleteRule,
  onRunRules,
  onClose,
}: RulesModalProps) {
  const dialogRef = useRef<HTMLDialogElement | null>(null);
  const headingId = useId();

  const [editingId, setEditingId] = useState<string | null>(null);
  const [name, setName] = useState(seed ? (seed.spam ? "Спам от " : "Письма от ") + seed.sender : "");
  const [accountId, setAccountId] = useState<string>(activeAccountId ?? "");
  const [priority, setPriority] = useState(seed?.spam ? "10" : "100");
  const [enabled, setEnabled] = useState(true);
  const [matchMode, setMatchMode] = useState<RuleMatchMode>("all");
  const [stopProcessing, setStopProcessing] = useState(Boolean(seed?.spam));
  const [conditions, setConditions] = useState<RuleCondition[]>([
    seed ? { type: "from_equals", value: seed.sender } : { type: "from_contains", value: "" },
  ]);
  const [actions, setActions] = useState<RuleAction[]>(seed?.spam
    ? [{ type: "move_to_spam" }, { type: "suppress_notification" }]
    : [{ type: seed ? "set_flag" : "mark_as_read" }]);
  const [error, setError] = useState<string | null>(null);
  const [runReport, setRunReport] = useState<string | null>(null);

  const defaultFolderId = folders[0]?.id ?? "";

  const resetForm = () => {
    setEditingId(null);
    setName("");
    setAccountId(activeAccountId ?? "");
    setPriority("100");
    setEnabled(true);
    setMatchMode("all");
    setStopProcessing(false);
    setConditions([{ type: "from_contains", value: "" }]);
    setActions([{ type: "mark_as_read" }]);
    setError(null);
  };

  useEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;
    if (open) {
      setError(null);
      setRunReport(null);
      if (!dialog.open) dialog.showModal();
    } else if (dialog.open) {
      dialog.close();
    }
  }, [open]);

  const loadRuleIntoForm = (rule: MailRule) => {
    setEditingId(rule.id);
    setName(rule.name);
    setAccountId(rule.account_id ?? "");
    setPriority(String(rule.priority));
    setEnabled(rule.enabled);
    setMatchMode(rule.match_mode);
    setStopProcessing(rule.stop_processing);
    setConditions(rule.conditions.length > 0 ? rule.conditions : [{ type: "from_contains", value: "" }]);
    setActions(rule.actions.length > 0 ? rule.actions : [{ type: "mark_as_read" }]);
    setError(null);
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    if (e.currentTarget.querySelector('[aria-busy="true"]')) {
      setError("Дождитесь загрузки звукового файла.");
      return;
    }
    const parsedPriority = Number.parseInt(priority, 10);
    if (actions.some(a => a.type === "move_to_spam") && accountId === activeAccountId &&
        !folders.some(f => f.folder_type === "spam")) {
      setError("Сервер не сообщил папку спама. Выберите «Переместить в папку» и укажите её вручную.");
      return;
    }
    if (actions.some((a) => a.type === "play_sound" && !a.file)) {
      setError("Выберите звуковой файл для правила.");
      return;
    }
    if (Number.isNaN(parsedPriority)) {
      setError("Приоритет должен быть целым числом.");
      return;
    }

    const req: UpsertMailRuleRequest = {
      name: name.trim(),
      account_id: accountId || null,
      priority: parsedPriority,
      enabled,
      match_mode: matchMode,
      stop_processing: stopProcessing,
      conditions,
      actions,
    };

    try {
      if (editingId) {
        await onUpdateRule(editingId, req);
      } else {
        await onCreateRule(req);
        if (seed) onClose();
      }
      resetForm();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleRunRetroactive = async (ruleId?: string) => {
    if (!activeAccountId) {
      setError("Сначала выберите аккаунт.");
      return;
    }
    setError(null);
    setRunReport(null);
    try {
      const report = await onRunRules({
        account_id: activeAccountId,
        folder_id: activeFolderId,
        rule_id: ruleId ?? null,
      });
      setRunReport(
        `Проверено писем: ${report.scanned_messages}, совпадений: ${report.matched_messages}, действий: ${report.actions_applied}.`,
      );
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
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
      className="m-auto w-full max-w-3xl rounded-xl border border-slate-700 bg-slate-900 p-0 text-slate-100 shadow-2xl"
    >
      <div className="flex items-center justify-between border-b border-slate-800 px-5 py-3.5">
        <h2 id={headingId} className="text-sm font-semibold text-slate-50">
          Правила автоматической фильтрации писем
        </h2>
        <button
          type="button"
          onClick={onClose}
          aria-label="Закрыть окно правил"
          className="rounded-md p-1 text-slate-400 hover:bg-slate-800 hover:text-slate-100"
        >
          <X className="h-4 w-4" aria-hidden="true" />
        </button>
      </div>

      <div className="grid max-h-[78vh] grid-cols-[260px_1fr] divide-x divide-slate-800 overflow-hidden text-xs">
        {/* Left column: Saved rules list */}
        <div className="flex flex-col overflow-y-auto p-3">
          <div className="mb-2 flex items-center justify-between">
            <span className="font-semibold text-slate-300">
              Правила ({rules.length})
            </span>
            <button
              type="button"
              onClick={resetForm}
              className="inline-flex items-center gap-1 rounded bg-slate-800 px-2 py-1 text-[11px] text-slate-200 hover:bg-slate-700"
            >
              <Plus className="h-3 w-3" aria-hidden="true" />
              Новое
            </button>
          </div>

          {activeAccountId && rules.length > 0 && (
            <button
              type="button"
              disabled={isBusy}
              onClick={() => void handleRunRetroactive()}
              className="mb-2 flex items-center justify-center gap-1.5 rounded-md border border-blue-500/40 bg-blue-600/15 px-2.5 py-1.5 text-[11px] font-medium text-blue-200 hover:bg-blue-600/25 disabled:opacity-50"
            >
              <Play className="h-3 w-3" aria-hidden="true" />
              Прогнать все по текущей папке
            </button>
          )}

          {rules.length === 0 ? (
            <p className="py-6 text-center text-slate-500">
              Правил пока нет. Создайте правило справа.
            </p>
          ) : (
            <ul className="space-y-1.5">
              {rules.map((rule) => (
                <li
                  key={rule.id}
                  className={`rounded-lg border p-2 transition ${
                    editingId === rule.id
                      ? "border-blue-500 bg-blue-600/15"
                      : "border-slate-800 bg-slate-950/70 hover:border-slate-700"
                  }`}
                >
                  <div className="flex items-start justify-between gap-1">
                    <button
                      type="button"
                      onClick={() => loadRuleIntoForm(rule)}
                      className="flex-1 text-left"
                    >
                      <div className="font-medium text-slate-100">
                        {rule.name}
                      </div>
                      <div className="mt-0.5 text-[10px] text-slate-400">
                        Приоритет {rule.priority} ·{" "}
                        {rule.match_mode === "all" ? "И (ALL)" : "ИЛИ (ANY)"} ·{" "}
                        {rule.enabled ? "Вкл" : "Выкл"}
                      </div>
                    </button>
                    <div className="flex items-center gap-0.5">
                      {activeAccountId && (
                        <button
                          type="button"
                          title="Прогнать правило по текущей папке"
                          aria-label={`Прогнать правило ${rule.name}`}
                          onClick={() => void handleRunRetroactive(rule.id)}
                          className="rounded p-1 text-slate-400 hover:bg-slate-800 hover:text-blue-300"
                        >
                          <Play className="h-3 w-3" aria-hidden="true" />
                        </button>
                      )}
                      <button
                        type="button"
                        title="Удалить правило"
                        aria-label={`Удалить правило ${rule.name}`}
                        onClick={() => void onDeleteRule(rule.id)}
                        className="rounded p-1 text-slate-400 hover:bg-slate-800 hover:text-rose-400"
                      >
                        <Trash2 className="h-3 w-3" aria-hidden="true" />
                      </button>
                    </div>
                  </div>
                </li>
              ))}
            </ul>
          )}
        </div>

        {/* Right column: Rule editor form */}
        <form
          onSubmit={handleSubmit}
          className="flex flex-col gap-3 overflow-y-auto p-4"
        >
          <div className="grid grid-cols-[1fr_90px] gap-2.5">
            <div className="flex flex-col gap-1">
              <label htmlFor="rule-name" className="text-slate-300">
                Название правила *
              </label>
              <input
                id="rule-name"
                type="text"
                required
                value={name}
                onChange={(e) => setName(e.target.value)}
                placeholder="Например: Счета от бухгалтерии"
                className="rounded-md border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none"
              />
            </div>

            <div className="flex flex-col gap-1">
              <label htmlFor="rule-priority" className="text-slate-300">
                Приоритет
              </label>
              <input
                id="rule-priority"
                type="text"
                inputMode="numeric"
                value={priority}
                onChange={(e) => setPriority(e.target.value)}
                className="rounded-md border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none"
              />
            </div>
          </div>

          <div className="grid grid-cols-2 gap-2.5">
            <div className="flex flex-col gap-1">
              <label htmlFor="rule-account" className="text-slate-300">
                Аккаунт
              </label>
              <select
                id="rule-account"
                value={accountId}
                onChange={(e) => setAccountId(e.target.value)}
                className="rounded-md border border-slate-700 bg-slate-950 px-2 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none"
              >
                <option value="">Все аккаунты</option>
                {accounts.map((acc) => (
                  <option key={acc.id} value={acc.id}>
                    {acc.email}
                  </option>
                ))}
              </select>
            </div>

            <div className="flex flex-col gap-1">
              <label htmlFor="rule-match-mode" className="text-slate-300">
                Совпадение условий
              </label>
              <select
                id="rule-match-mode"
                value={matchMode}
                onChange={(e) => setMatchMode(e.target.value as RuleMatchMode)}
                className="rounded-md border border-slate-700 bg-slate-950 px-2 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none"
              >
                <option value="all">Все условия (И / ALL)</option>
                <option value="any">Любое условие (ИЛИ / ANY)</option>
              </select>
            </div>
          </div>

          <div className="flex flex-wrap items-center gap-4">
            <label className="inline-flex items-center gap-1.5 text-slate-300">
              <input
                type="checkbox"
                checked={enabled}
                onChange={(e) => setEnabled(e.target.checked)}
                className="accent-blue-500"
              />
              Активно
            </label>
            <label className="inline-flex items-center gap-1.5 text-slate-300">
              <input
                type="checkbox"
                checked={stopProcessing}
                onChange={(e) => setStopProcessing(e.target.checked)}
                className="accent-blue-500"
              />
              Остановить обработку следующих правил при совпадении
            </label>
          </div>

          {/* Conditions */}
          <fieldset className="space-y-2 rounded-lg border border-slate-800 p-2.5">
            <legend className="px-1 font-medium text-slate-300">Условия</legend>
            {seed && <div className="mb-2 flex flex-wrap gap-2 text-blue-300">
              <button type="button" onClick={() => setConditions([{ type: "from_equals", value: seed.sender }])}>По адресу</button>
              <button type="button" disabled={!seed.subject} onClick={() => setConditions([{ type: "subject_contains", value: seed.subject }])}>По теме</button>
              <button type="button" disabled={!seed.subject} onClick={() => {
                setMatchMode("all");
                setConditions([{ type: "from_equals", value: seed.sender }, { type: "subject_contains", value: seed.subject }]);
              }}>Адрес и тема</button>
              <p className="w-full text-slate-400">Правило будет действовать на новые письма. Для старых используйте запуск по папке.</p>
            </div>}
            {conditions.map((cond, idx) => (
              <div key={idx} className="flex items-center gap-2">
                <select
                  aria-label="Тип условия"
                  value={cond.type}
                  onChange={(e) => {
                    const nextType = e.target.value as RuleCondition["type"];
                    setConditions((prev) =>
                      prev.map((c, i) =>
                        i === idx ? makeDefaultCondition(nextType) : c,
                      ),
                    );
                  }}
                  className="rounded-md border border-slate-700 bg-slate-950 px-2 py-1.5 text-slate-200"
                >
                  {CONDITION_TYPES.map((ct) => (
                    <option key={ct.id} value={ct.id}>
                      {ct.label}
                    </option>
                  ))}
                </select>

                {cond.type === "has_attachments" ? (
                  <select
                    aria-label="Наличие вложений"
                    value={cond.value ? "true" : "false"}
                    onChange={(e) => {
                      const val = e.target.value === "true";
                      setConditions((prev) =>
                        prev.map((c, i) =>
                          i === idx ? { type: "has_attachments", value: val } : c,
                        ),
                      );
                    }}
                    className="flex-1 rounded-md border border-slate-700 bg-slate-950 px-2 py-1.5 text-slate-100"
                  >
                    <option value="true">Да (есть вложения)</option>
                    <option value="false">Нет вложений</option>
                  </select>
                ) : (
                  <input
                    type="text"
                    required
                    value={cond.value}
                    onChange={(e) => {
                      const val = e.target.value;
                      setConditions((prev) =>
                        prev.map((c, i) =>
                          i === idx
                            ? ({ type: c.type, value: val } as RuleCondition)
                            : c,
                        ),
                      );
                    }}
                    placeholder="Значение..."
                    className="flex-1 rounded-md border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-slate-100"
                  />
                )}

                {conditions.length > 1 && (
                  <button
                    type="button"
                    aria-label="Удалить условие"
                    onClick={() =>
                      setConditions((prev) => prev.filter((_, i) => i !== idx))
                    }
                    className="rounded p-1 text-slate-400 hover:bg-slate-800 hover:text-rose-400"
                  >
                    <X className="h-3.5 w-3.5" aria-hidden="true" />
                  </button>
                )}
              </div>
            ))}
            <button
              type="button"
              onClick={() =>
                setConditions((prev) => [
                  ...prev,
                  { type: "subject_contains", value: "" },
                ])
              }
              className="inline-flex items-center gap-1 text-[11px] font-medium text-blue-400 hover:text-blue-300"
            >
              <Plus className="h-3 w-3" aria-hidden="true" />
              Добавить условие
            </button>
          </fieldset>

          {/* Actions */}
          <fieldset className="space-y-2 rounded-lg border border-slate-800 p-2.5">
            <legend className="px-1 font-medium text-slate-300">Действия</legend>
            {actions.map((act, idx) => (
              <div key={idx} className="flex items-center gap-2">
                <select
                  aria-label="Тип действия"
                  value={act.type}
                  onChange={(e) => {
                    const nextType = e.target.value as RuleAction["type"];
                    setActions((prev) =>
                      prev.map((a, i) =>
                        i === idx
                          ? makeDefaultAction(nextType, defaultFolderId)
                          : a,
                      ),
                    );
                  }}
                  className="rounded-md border border-slate-700 bg-slate-950 px-2 py-1.5 text-slate-200"
                >
                  {ACTION_TYPES.map((at) => (
                    <option key={at.id} value={at.id}>
                      {at.label}
                    </option>
                  ))}
                </select>

                {act.type === "play_sound" && <SoundPicker rule file={act.file}
                  onChange={(file) => setActions((prev) => prev.map((a, i) =>
                    i === idx && a.type === "play_sound" ? { ...a, file: file ?? "" } : a))} />}
                {(act.type === "move_to_folder" ||
                  act.type === "copy_to_folder") && (
                  <select
                    aria-label="Целевая папка"
                    value={act.folder_id}
                    onChange={(e) => {
                      const folderId = e.target.value;
                      setActions((prev) =>
                        prev.map((a, i) =>
                          i === idx
                            ? ({ type: act.type, folder_id: folderId } as RuleAction)
                            : a,
                        ),
                      );
                    }}
                    className="flex-1 rounded-md border border-slate-700 bg-slate-950 px-2 py-1.5 text-slate-100"
                  >
                    {folders.map((f) => (
                      <option key={f.id} value={f.id}>
                        {f.name}
                      </option>
                    ))}
                  </select>
                )}

                {act.type === "add_tag" && (
                  <input
                    type="text"
                    required
                    value={act.tag_name}
                    onChange={(e) => {
                      const tagName = e.target.value;
                      setActions((prev) =>
                        prev.map((a, i) =>
                          i === idx
                            ? {
                                type: "add_tag",
                                tag_name: tagName,
                                color: "#3b82f6",
                              }
                            : a,
                        ),
                      );
                    }}
                    placeholder="Название тега"
                    className="flex-1 rounded-md border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-slate-100"
                  />
                )}

                {actions.length > 1 && (
                  <button
                    type="button"
                    aria-label="Удалить действие"
                    onClick={() =>
                      setActions((prev) => prev.filter((_, i) => i !== idx))
                    }
                    className="ml-auto rounded p-1 text-slate-400 hover:bg-slate-800 hover:text-rose-400"
                  >
                    <X className="h-3.5 w-3.5" aria-hidden="true" />
                  </button>
                )}
              </div>
            ))}
            <button
              type="button"
              onClick={() =>
                setActions((prev) => [...prev, { type: "suppress_notification" }])
              }
              className="inline-flex items-center gap-1 text-[11px] font-medium text-blue-400 hover:text-blue-300"
            >
              <Plus className="h-3 w-3" aria-hidden="true" />
              Добавить действие
            </button>
          </fieldset>

          {runReport && (
            <div
              role="status"
              className="rounded-md border border-emerald-500/40 bg-emerald-950/60 px-3 py-2 text-emerald-200"
            >
              {runReport}
            </div>
          )}

          {error && (
            <div
              role="alert"
              className="rounded-md border border-rose-500/40 bg-rose-950/60 px-3 py-2 text-rose-200"
            >
              {error}
            </div>
          )}

          <div className="mt-auto flex items-center justify-end gap-2 border-t border-slate-800 pt-3">
            <button
              type="button"
              onClick={onClose}
              className="rounded-md border border-slate-700 px-3 py-1.5 font-medium text-slate-300 hover:bg-slate-800"
            >
              Закрыть
            </button>
            <button
              type="submit"
              disabled={isBusy}
              className="rounded-md bg-blue-600 px-4 py-1.5 font-medium text-white transition hover:bg-blue-500 disabled:opacity-50"
            >
              {editingId ? "Обновить правило" : "Создать правило"}
            </button>
          </div>
        </form>
      </div>
    </dialog>
  );
}
