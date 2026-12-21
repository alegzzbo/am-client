import { useEffect, useRef, useState } from "react";
import {
  Database,
  FileText,
  PenTool,
  Plus,
  Trash2,
  Upload,
  X,
} from "lucide-react";

import { formatBytes } from "../lib/searchUtils";
import {
  plainTextToHtmlParagraphs,
  TEMPLATE_PLACEHOLDERS,
} from "../lib/templateUtils";
import type {
  Account,
  BackupReport,
  ReplyTemplate,
  SaveReplyTemplate,
  SaveSignature,
  Signature,
} from "../types/mail";

type ModalTab = "templates" | "signatures" | "backup";

interface TemplatesSignaturesModalProps {
  initialTab?: ModalTab;
  insertOnSave?: boolean;
  open: boolean;
  accounts: Account[];
  activeAccountId: string | null;
  activeFolderId: string | null;
  templates: ReplyTemplate[];
  signatures: Signature[];
  isBusy: boolean;
  onSaveTemplate: (req: SaveReplyTemplate) => Promise<void>;
  onDeleteTemplate: (id: string) => Promise<void>;
  onSaveSignature: (req: SaveSignature) => Promise<void>;
  onDeleteSignature: (id: string) => Promise<void>;
  onBackupDatabase: (destinationPath?: string | null) => Promise<BackupReport>;
  onImportEml: (rawBytes: number[]) => Promise<void>;
  onClose: () => void;
}

export function TemplatesSignaturesModal({
  initialTab = "templates",
  insertOnSave,
  open,
  accounts,
  activeAccountId,
  activeFolderId,
  templates,
  signatures,
  isBusy,
  onSaveTemplate,
  onDeleteTemplate,
  onSaveSignature,
  onDeleteSignature,
  onBackupDatabase,
  onImportEml,
  onClose,
}: TemplatesSignaturesModalProps) {
  const dialogRef = useRef<HTMLDialogElement | null>(null);
  const emlInputRef = useRef<HTMLInputElement | null>(null);
  const [tab, setTab] = useState<ModalTab>(initialTab);
  const [error, setError] = useState<string | null>(null);

  // Reply template editor state
  const [editingTemplateId, setEditingTemplateId] = useState<string | null>(
    null,
  );
  const [tplName, setTplName] = useState("");
  const [tplTo, setTplTo] = useState("");
  const [tplCc, setTplCc] = useState("");
  const [tplAccountId, setTplAccountId] = useState<string>("");
  const [tplSubjectPrefix, setTplSubjectPrefix] = useState("");
  const [tplBodyPlain, setTplBodyPlain] = useState("");

  // Signature editor state
  const [editingSigId, setEditingSigId] = useState<string | null>(null);
  const [sigAccountId, setSigAccountId] = useState<string>(
    activeAccountId ?? accounts[0]?.id ?? "",
  );
  const [sigName, setSigName] = useState("");
  const [sigBodyPlain, setSigBodyPlain] = useState("");
  const [sigDefaultNew, setSigDefaultNew] = useState(true);
  const [sigDefaultReply, setSigDefaultReply] = useState(true);

  // Backup state
  const [backupPathInput, setBackupPathInput] = useState("");
  const [lastBackup, setLastBackup] = useState<BackupReport | null>(null);

  useEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;
    if (open && !dialog.open) {
      setError(null);
      if (!sigAccountId && (activeAccountId || accounts[0]?.id)) {
        setSigAccountId(activeAccountId ?? accounts[0]?.id ?? "");
      }
      dialog.showModal();
    } else if (!open && dialog.open) {
      dialog.close();
    }
  }, [open, activeAccountId, accounts, sigAccountId]);

  const resetTemplateForm = () => {
    setEditingTemplateId(null);
    setTplName("");
    setTplTo("");
    setTplCc("");
    setTplAccountId("");
    setTplSubjectPrefix("");
    setTplBodyPlain("");
    setError(null);
  };

  const loadTemplateToForm = (tpl: ReplyTemplate) => {
    setEditingTemplateId(tpl.id);
    setTplName(tpl.name);
    setTplTo(tpl.to_recipients);
    setTplCc(tpl.cc_recipients);
    setTplAccountId(tpl.account_id ?? "");
    setTplSubjectPrefix(tpl.subject_prefix ?? "");
    setTplBodyPlain(tpl.body_plain);
    setError(null);
  };

  const resetSignatureForm = () => {
    setEditingSigId(null);
    setSigAccountId(activeAccountId ?? accounts[0]?.id ?? "");
    setSigName("");
    setSigBodyPlain("");
    setSigDefaultNew(false);
    setSigDefaultReply(false);
    setError(null);
  };

  const loadSignatureToForm = (sig: Signature) => {
    setEditingSigId(sig.id);
    setSigAccountId(sig.account_id);
    setSigName(sig.name);
    setSigBodyPlain(sig.body_plain);
    setSigDefaultNew(sig.is_default_new);
    setSigDefaultReply(sig.is_default_reply);
    setError(null);
  };

  const handleSaveTemplateSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    if (!tplName.trim() || !tplBodyPlain.trim()) {
      setError("Укажите название и текст шаблона.");
      return;
    }
    try {
      await onSaveTemplate({
        id: editingTemplateId,
        name: tplName.trim(),
        to_recipients: tplTo.trim(),
        cc_recipients: tplCc.trim(),
        account_id: tplAccountId || null,
        subject_prefix: tplSubjectPrefix.trim() || null,
        body_plain: tplBodyPlain,
        body_html: plainTextToHtmlParagraphs(tplBodyPlain),
      });
      resetTemplateForm();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleSaveSignatureSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    if (!sigAccountId) {
      setError("Выберите аккаунт для подписи.");
      return;
    }
    if (!sigName.trim() || !sigBodyPlain.trim()) {
      setError("Укажите название и текст подписи.");
      return;
    }
    try {
      await onSaveSignature({
        id: editingSigId,
        account_id: sigAccountId,
        name: sigName.trim(),
        body_plain: sigBodyPlain,
        body_html: plainTextToHtmlParagraphs(sigBodyPlain),
        is_default_new: sigDefaultNew,
        is_default_reply: sigDefaultReply,
      });
      resetSignatureForm();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleRunBackup = async () => {
    setError(null);
    try {
      const report = await onBackupDatabase(backupPathInput.trim() || null);
      setLastBackup(report);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  return (
    <dialog
      ref={dialogRef}
      onClose={onClose}
      aria-labelledby="templates-modal-title"
      className="m-auto w-full max-w-3xl rounded-xl border border-slate-700 bg-slate-900 p-0 text-slate-100 shadow-2xl backdrop:bg-slate-950/75"
    >
      <div className="flex max-h-[85vh] flex-col">
        {/* Header */}
        <header className="flex items-center justify-between border-b border-slate-800 px-5 py-3.5">
          <div>
            <h2
              id="templates-modal-title"
              className="text-sm font-semibold text-slate-100"
            >
              Шаблоны, подписи и резервное копирование
            </h2>
            <p className="text-xs text-slate-400">
              Быстрые ответы с переменными, подписи аккаунтов и горячий бэкап SQLite
            </p>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label="Закрыть окно"
            className="rounded-md p-1 text-slate-400 hover:bg-slate-800 hover:text-slate-100"
          >
            <X className="h-4 w-4" aria-hidden="true" />
          </button>
        </header>

        {/* Tabs */}
        <div
          role="tablist"
          className="flex items-center gap-1 border-b border-slate-800 bg-slate-950/50 px-5 py-2 text-xs"
        >
          <button
            type="button"
            role="tab"
            aria-selected={tab === "templates"}
            onClick={() => {
              setTab("templates");
              setError(null);
            }}
            className={`inline-flex items-center gap-1.5 rounded-md px-3 py-1.5 font-medium transition ${
              tab === "templates"
                ? "bg-blue-600/20 text-blue-300"
                : "text-slate-400 hover:bg-slate-800 hover:text-slate-200"
            }`}
          >
            <FileText className="h-3.5 w-3.5" aria-hidden="true" />
            <span>Шаблоны ответов ({templates.length})</span>
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={tab === "signatures"}
            onClick={() => {
              setTab("signatures");
              setError(null);
            }}
            className={`inline-flex items-center gap-1.5 rounded-md px-3 py-1.5 font-medium transition ${
              tab === "signatures"
                ? "bg-blue-600/20 text-blue-300"
                : "text-slate-400 hover:bg-slate-800 hover:text-slate-200"
            }`}
          >
            <PenTool className="h-3.5 w-3.5" aria-hidden="true" />
            <span>Подписи ({signatures.length})</span>
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={tab === "backup"}
            onClick={() => {
              setTab("backup");
              setError(null);
            }}
            className={`inline-flex items-center gap-1.5 rounded-md px-3 py-1.5 font-medium transition ${
              tab === "backup"
                ? "bg-blue-600/20 text-blue-300"
                : "text-slate-400 hover:bg-slate-800 hover:text-slate-200"
            }`}
          >
            <Database className="h-3.5 w-3.5" aria-hidden="true" />
            <span>Бэкап БД</span>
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

          {tab === "templates" && (
            <div className="grid grid-cols-1 gap-5 md:grid-cols-5">
              {/* Saved templates list */}
              <div className="space-y-2 md:col-span-2">
                <div className="flex items-center justify-between">
                  <span className="font-semibold text-slate-300">
                    Сохранённые шаблоны
                  </span>
                  <button
                    type="button"
                    onClick={resetTemplateForm}
                    className="inline-flex items-center gap-1 rounded px-2 py-1 text-[11px] text-blue-400 hover:bg-slate-800"
                  >
                    <Plus className="h-3 w-3" aria-hidden="true" />
                    Новый
                  </button>
                </div>

                {templates.length === 0 ? (
                  <p className="rounded-lg border border-dashed border-slate-800 p-3 text-slate-500">
                    Шаблонов пока нет. Создайте типовой ответ справа.
                  </p>
                ) : (
                  <ul className="space-y-1.5">
                    {templates.map((tpl) => (
                      <li
                        key={tpl.id}
                        className={`flex items-start justify-between gap-2 rounded-lg border p-2.5 transition ${
                          editingTemplateId === tpl.id
                            ? "border-blue-500/60 bg-blue-950/30"
                            : "border-slate-800 bg-slate-950/60 hover:border-slate-700"
                        }`}
                      >
                        <button
                          type="button"
                          onClick={() => loadTemplateToForm(tpl)}
                          className="min-w-0 flex-1 text-left"
                        >
                          <div className="truncate font-medium text-slate-200">
                            {tpl.name}
                          </div>
                          <div className="mt-0.5 line-clamp-2 text-[11px] text-slate-400">
                            {tpl.body_plain}
                          </div>
                        </button>
                        <button
                          type="button"
                          disabled={isBusy}
                          onClick={() => void onDeleteTemplate(tpl.id)}
                          aria-label={`Удалить шаблон ${tpl.name}`}
                          className="rounded p-1 text-slate-500 hover:bg-slate-800 hover:text-rose-400"
                        >
                          <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
                        </button>
                      </li>
                    ))}
                  </ul>
                )}
              </div>

              {/* Template form */}
              <form
                onSubmit={(e) => void handleSaveTemplateSubmit(e)}
                className="space-y-3 rounded-lg border border-slate-800 bg-slate-950/60 p-4 md:col-span-3"
              >
                <h3 className="font-semibold text-slate-200">
                  {editingTemplateId ? "Редактировать шаблон" : "Новый шаблон"}
                </h3>

                <div>
                  <label
                    htmlFor="tpl-name"
                    className="mb-1 block text-slate-400"
                  >
                    Название
                  </label>
                  <input
                    id="tpl-name"
                    type="text"
                    value={tplName}
                    onChange={(e) => setTplName(e.target.value)}
                    placeholder="Например: Подтверждение получения"
                    className="w-full rounded-md border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none"
                  />
                </div>

                <div className="grid grid-cols-2 gap-2">
                  <div>
                    <label
                      htmlFor="tpl-account"
                      className="mb-1 block text-slate-400"
                    >
                      Аккаунт
                    </label>
                    <select
                      id="tpl-account"
                      value={tplAccountId}
                      onChange={(e) => setTplAccountId(e.target.value)}
                      className="w-full rounded-md border border-slate-700 bg-slate-900 px-2 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none"
                    >
                      <option value="">Для всех аккаунтов</option>
                      {accounts.map((acc) => (
                        <option key={acc.id} value={acc.id}>
                          {acc.email}
                        </option>
                      ))}
                    </select>
                  </div>
                  <div>
                    <label
                      htmlFor="tpl-subj"
                      className="mb-1 block text-slate-400"
                    >
                      Тема (опционально)
                    </label>
                    <input
                      id="tpl-subj"
                      type="text"
                      value={tplSubjectPrefix}
                      onChange={(e) => setTplSubjectPrefix(e.target.value)}
                      placeholder="Re: {{subject}}"
                      className="w-full rounded-md border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none"
                    />
                  </div>
                </div>

                <div>
                  <label className="mb-2 flex items-center text-slate-300">
                    <span className="w-16 shrink-0">Кому</span>
                    <input id="tpl-to" value={tplTo} onChange={(e) => setTplTo(e.target.value)}
                      placeholder="ivan@example.org; anna@example.org"
                      className="min-w-0 flex-1 rounded-md border border-slate-700 bg-slate-900 px-2.5 py-1.5 focus:border-blue-500 focus:outline-none"/>
                  </label>
                  <label className="flex items-center text-slate-300">
                    <span className="w-16 shrink-0">Копия</span>
                    <input id="tpl-cc" value={tplCc} onChange={(e) => setTplCc(e.target.value)}
                      placeholder="team@example.org"
                      className="min-w-0 flex-1 rounded-md border border-slate-700 bg-slate-900 px-2.5 py-1.5 focus:border-blue-500 focus:outline-none"/>
                  </label>
                  <p className="mt-1 text-[11px] text-slate-400">Адреса через запятую или точку с запятой добавятся к получателям письма.</p>
                </div>
                <div>
                  <div className="mb-1 flex items-center justify-between">
                    <label htmlFor="tpl-body" className="text-slate-400">
                      Текст шаблона
                    </label>
                    <span className="text-[11px] text-slate-500">
                      Кликните переменную для вставки
                    </span>
                  </div>
                  <div className="mb-1.5 flex flex-wrap gap-1">
                    {TEMPLATE_PLACEHOLDERS.map((p) => (
                      <button
                        key={p.token}
                        type="button"
                        title={p.label}
                        onClick={() =>
                          setTplBodyPlain((prev) =>
                            prev ? `${prev}${p.token}` : p.token,
                          )
                        }
                        className="rounded border border-slate-700 bg-slate-900 px-1.5 py-0.5 font-mono text-[10px] text-blue-300 hover:border-blue-500/60 hover:bg-slate-800"
                      >
                        {p.token}
                      </button>
                    ))}
                  </div>
                  <textarea
                    id="tpl-body"
                    rows={6}
                    value={tplBodyPlain}
                    onChange={(e) => setTplBodyPlain(e.target.value)}
                    placeholder="Здравствуйте, {{name}}!&#10;&#10;Подтверждаю получение письма «{{subject}}».&#10;С уважением, {{account_name}}"
                    className="w-full rounded-md border border-slate-700 bg-slate-900 px-2.5 py-2 text-slate-100 focus:border-blue-500 focus:outline-none"
                  />
                </div>

                <div className="flex items-center justify-end gap-2">
                  {editingTemplateId && (
                    <button
                      type="button"
                      onClick={resetTemplateForm}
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
                    {editingTemplateId ? "Обновить шаблон" : "Сохранить шаблон"}
                  </button>
                </div>
              </form>
            </div>
          )}

          {tab === "signatures" && (
            <div className="grid grid-cols-1 gap-5 md:grid-cols-5">
              {/* Saved signatures list */}
              <div className="space-y-2 md:col-span-2">
                <div className="flex items-center justify-between">
                  <span className="font-semibold text-slate-300">Подписи</span>
                  <button
                    type="button"
                    onClick={resetSignatureForm}
                    className="inline-flex items-center gap-1 rounded px-2 py-1 text-[11px] text-blue-400 hover:bg-slate-800"
                  >
                    <Plus className="h-3 w-3" aria-hidden="true" />
                    Новая
                  </button>
                </div>

                {signatures.length === 0 ? (
                  <p className="rounded-lg border border-dashed border-slate-800 p-3 text-slate-500">
                    Подписей пока нет. Добавьте подпись для нужного аккаунта.
                  </p>
                ) : (
                  <ul className="space-y-1.5">
                    {signatures.map((sig) => {
                      const accEmail =
                        accounts.find((a) => a.id === sig.account_id)?.email ??
                        sig.account_id;
                      return (
                        <li
                          key={sig.id}
                          className={`flex items-start justify-between gap-2 rounded-lg border p-2.5 transition ${
                            editingSigId === sig.id
                              ? "border-blue-500/60 bg-blue-950/30"
                              : "border-slate-800 bg-slate-950/60 hover:border-slate-700"
                          }`}
                        >
                          <button
                            type="button"
                            onClick={() => loadSignatureToForm(sig)}
                            className="min-w-0 flex-1 text-left"
                          >
                            <div className="truncate font-medium text-slate-200">
                              {sig.name}
                            </div>
                            <div className="truncate text-[11px] text-slate-400">
                              {accEmail}
                            </div>
                            <div className="mt-1 flex flex-wrap gap-1">
                              {sig.is_default_new && (
                                <span className="rounded bg-blue-500/15 px-1.5 py-0.5 text-[10px] text-blue-300">
                                  Новые
                                </span>
                              )}
                              {sig.is_default_reply && (
                                <span className="rounded bg-emerald-500/15 px-1.5 py-0.5 text-[10px] text-emerald-300">
                                  Ответы
                                </span>
                              )}
                            </div>
                          </button>
                          <button
                            type="button"
                            disabled={isBusy}
                            onClick={() => void onDeleteSignature(sig.id)}
                            aria-label={`Удалить подпись ${sig.name}`}
                            className="rounded p-1 text-slate-500 hover:bg-slate-800 hover:text-rose-400"
                          >
                            <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
                          </button>
                        </li>
                      );
                    })}
                  </ul>
                )}
              </div>

              {/* Signature form */}
              <form
                onSubmit={(e) => void handleSaveSignatureSubmit(e)}
                className="space-y-3 rounded-lg border border-slate-800 bg-slate-950/60 p-4 md:col-span-3"
              >
                <h3 className="font-semibold text-slate-200">
                  {editingSigId ? "Редактировать подпись" : "Новая подпись"}
                </h3>

                <div className="grid grid-cols-2 gap-2">
                  <div>
                    <label
                      htmlFor="sig-account"
                      className="mb-1 block text-slate-400"
                    >
                      Аккаунт
                    </label>
                    <select
                      id="sig-account"
                      value={sigAccountId}
                      onChange={(e) => setSigAccountId(e.target.value)}
                      className="w-full rounded-md border border-slate-700 bg-slate-900 px-2 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none"
                    >
                      {accounts.length === 0 && (
                        <option value="">Нет аккаунтов</option>
                      )}
                      {accounts.map((acc) => (
                        <option key={acc.id} value={acc.id}>
                          {acc.email}
                        </option>
                      ))}
                    </select>
                  </div>
                  <div>
                    <label
                      htmlFor="sig-name"
                      className="mb-1 block text-slate-400"
                    >
                      Название подписи
                    </label>
                    <input
                      id="sig-name"
                      type="text"
                      value={sigName}
                      onChange={(e) => setSigName(e.target.value)}
                      placeholder="Основная рабочая"
                      className="w-full rounded-md border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none"
                    />
                  </div>
                </div>

                <div>
                  <label
                    htmlFor="sig-body"
                    className="mb-1 block text-slate-400"
                  >
                    Текст подписи
                  </label>
                  <textarea
                    id="sig-body"
                    rows={5}
                    value={sigBodyPlain}
                    onChange={(e) => setSigBodyPlain(e.target.value)}
                    placeholder="С уважением,&#10;Иван Петров&#10;Руководитель проектов"
                    className="w-full rounded-md border border-slate-700 bg-slate-900 px-2.5 py-2 text-slate-100 focus:border-blue-500 focus:outline-none"
                  />
                </div>

                <div className="space-y-1.5">
                  <label className="flex items-center gap-2 text-slate-300">
                    <input
                      type="checkbox"
                      checked={sigDefaultNew}
                      onChange={(e) => setSigDefaultNew(e.target.checked)}
                      className="rounded border-slate-600 bg-slate-900 text-blue-600"
                    />
                    <span>Подставлять автоматически в новые письма</span>
                  </label>
                  <label className="flex items-center gap-2 text-slate-300">
                    <input
                      type="checkbox"
                      checked={sigDefaultReply}
                      onChange={(e) => setSigDefaultReply(e.target.checked)}
                      className="rounded border-slate-600 bg-slate-900 text-blue-600"
                    />
                    <span>Подставлять автоматически в ответы и пересылки</span>
                  </label>
                </div>

                <div className="flex items-center justify-end gap-2">
                  {editingSigId && (
                    <button
                      type="button"
                      onClick={resetSignatureForm}
                      className="rounded-md border border-slate-700 px-3 py-1.5 text-slate-300 hover:bg-slate-800"
                    >
                      Отмена
                    </button>
                  )}
                  <button
                    type="submit"
                    disabled={isBusy || accounts.length === 0}
                    className="rounded-md bg-blue-600 px-3.5 py-1.5 font-medium text-white hover:bg-blue-500 disabled:opacity-50"
                  >
                    {insertOnSave && sigAccountId === activeAccountId
                      ? "Сохранить и вставить"
                      : editingSigId ? "Обновить подпись" : "Сохранить подпись"}
                  </button>
                </div>
              </form>
            </div>
          )}

          {tab === "backup" && (
            <div className="space-y-4 rounded-lg border border-slate-800 bg-slate-950/60 p-4">
              <div>
                <h3 className="font-semibold text-slate-200">
                  Горячее резервное копирование локальной базы SQLite
                </h3>
                <p className="mt-1 text-slate-400">
                  Использует SQLite <code className="font-mono text-slate-300">VACUUM INTO</code>{" "}
                  для создания согласованного снимка базы данных (письма, теги, правила, шаблоны, подписи)
                  без остановки синхронизации. Пароли остаются защищёнными в системном хранилище ключей.
                </p>
              </div>

              <div>
                <label
                  htmlFor="backup-dest-path"
                  className="mb-1 block text-slate-400"
                >
                  Путь к файлу резервной копии (оставьте пустым для папки backups по умолчанию)
                </label>
                <input
                  id="backup-dest-path"
                  type="text"
                  value={backupPathInput}
                  onChange={(e) => setBackupPathInput(e.target.value)}
                  placeholder="Например: C:\Backups\am-client-2026.db"
                  className="w-full rounded-md border border-slate-700 bg-slate-900 px-2.5 py-1.5 font-mono text-xs text-slate-100 focus:border-blue-500 focus:outline-none"
                />
              </div>

              <div className="flex items-center gap-3">
                <button
                  type="button"
                  disabled={isBusy}
                  onClick={() => void handleRunBackup()}
                  className="inline-flex items-center gap-2 rounded-md bg-blue-600 px-4 py-2 font-medium text-white transition hover:bg-blue-500 disabled:opacity-50"
                >
                  <Database className="h-3.5 w-3.5" aria-hidden="true" />
                  <span>Создать бэкап сейчас</span>
                </button>
              </div>

              {lastBackup && (
                <div
                  role="status"
                  className="rounded-lg border border-emerald-500/30 bg-emerald-950/30 p-3 text-emerald-200"
                >
                  <div className="font-medium">Резервная копия создана</div>
                  <div className="mt-1 break-all font-mono text-[11px] text-emerald-300/90">
                    {lastBackup.path}
                  </div>
                  <div className="mt-1 text-[11px] text-emerald-300/80">
                    Размер: {formatBytes(lastBackup.size_bytes)}
                  </div>
                </div>
              )}

              <div className="border-t border-slate-800 pt-4">
                <h3 className="font-semibold text-slate-200">
                  Импорт письма из файла (.eml)
                </h3>
                <p className="mt-1 text-slate-400">
                  Загружает RFC 5322 <code className="font-mono text-slate-300">.eml</code> файл
                  в текущую выбранную папку с извлечением вложений и индексацией FTS5.
                </p>
                <input
                  ref={emlInputRef}
                  type="file"
                  accept=".eml,message/rfc822"
                  onChange={(e) => {
                    const file = e.target.files?.[0];
                    if (!file) return;
                    void file
                      .arrayBuffer()
                      .then((buf) => onImportEml(Array.from(new Uint8Array(buf))))
                      .catch((err) => {
                        setError(err instanceof Error ? err.message : String(err));
                      });
                    e.target.value = "";
                  }}
                  className="sr-only"
                  aria-label="Выбрать .eml файл для импорта"
                />
                <button
                  type="button"
                  disabled={isBusy || !activeAccountId || !activeFolderId}
                  onClick={() => emlInputRef.current?.click()}
                  className="mt-2.5 inline-flex items-center gap-2 rounded-md border border-slate-700 bg-slate-900 px-3.5 py-2 font-medium text-slate-200 transition hover:border-blue-500/70 hover:bg-slate-800 disabled:opacity-50"
                >
                  <Upload className="h-3.5 w-3.5 text-blue-400" aria-hidden="true" />
                  <span>Импортировать .eml в текущую папку</span>
                </button>
              </div>
            </div>
          )}
        </div>
      </div>
    </dialog>
  );
}
