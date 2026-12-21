import { useEffect, useRef, useState } from "react";
import {
  Download,
  Mail,
  Plus,
  Search,
  Star,
  Trash2,
  Upload,
  Users,
  X,
} from "lucide-react";

import type {
  Contact,
  ImportContactsReport,
  SaveContact,
} from "../types/mail";

interface ContactsModalProps {
  open: boolean;
  contacts: Contact[];
  isBusy: boolean;
  onSaveContact: (req: SaveContact) => Promise<void>;
  onDeleteContact: (id: string) => Promise<void>;
  onImportFromHistory: () => Promise<ImportContactsReport>;
  onImportVcf: (vcfText: string) => Promise<ImportContactsReport>;
  onExportVcf: () => Promise<void>;
  onComposeTo: (formattedAddress: string) => void;
  onClose: () => void;
}

export function ContactsModal({
  open,
  contacts,
  isBusy,
  onSaveContact,
  onDeleteContact,
  onImportFromHistory,
  onImportVcf,
  onExportVcf,
  onComposeTo,
  onClose,
}: ContactsModalProps) {
  const dialogRef = useRef<HTMLDialogElement | null>(null);
  const vcfInputRef = useRef<HTMLInputElement | null>(null);
  const [searchText, setSearchText] = useState("");
  const [editingId, setEditingId] = useState<string | null>(null);
  const [email, setEmail] = useState("");
  const [displayName, setDisplayName] = useState("");
  const [company, setCompany] = useState("");
  const [phone, setPhone] = useState("");
  const [notes, setNotes] = useState("");
  const [isVip, setIsVip] = useState(false);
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
    setEmail("");
    setDisplayName("");
    setCompany("");
    setPhone("");
    setNotes("");
    setIsVip(false);
    setError(null);
  };

  const loadContact = (c: Contact) => {
    setEditingId(c.id);
    setEmail(c.email);
    setDisplayName(c.display_name);
    setCompany(c.company);
    setPhone(c.phone);
    setNotes(c.notes);
    setIsVip(c.is_vip);
    setError(null);
  };

  const filteredContacts = contacts.filter((c) => {
    const q = searchText.trim().toLowerCase();
    if (!q) return true;
    return (
      c.email.toLowerCase().includes(q) ||
      c.display_name.toLowerCase().includes(q) ||
      c.company.toLowerCase().includes(q) ||
      c.phone.toLowerCase().includes(q)
    );
  });

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    if (!email.trim() || !email.includes("@")) {
      setError("Укажите корректный email адрес контакта.");
      return;
    }
    try {
      await onSaveContact({
        id: editingId,
        email: email.trim(),
        display_name: displayName.trim(),
        company: company.trim(),
        phone: phone.trim(),
        notes: notes.trim(),
        is_vip: isVip,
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
      aria-labelledby="contacts-modal-title"
      className="m-auto w-full max-w-4xl rounded-xl border border-slate-700 bg-slate-900 p-0 text-slate-100 shadow-2xl backdrop:bg-slate-950/75"
    >
      <div className="flex max-h-[85vh] flex-col">
        {/* Header */}
        <header className="flex items-center justify-between border-b border-slate-800 px-5 py-3.5">
          <div className="flex items-center gap-2.5">
            <Users className="h-4 w-4 text-blue-400" aria-hidden="true" />
            <div>
              <h2
                id="contacts-modal-title"
                className="text-sm font-semibold text-slate-100"
              >
                Адресная книга ({contacts.length})
              </h2>
              <p className="text-xs text-slate-400">
                Локальные контакты, VIP-адресаты и автодополнение из истории переписки
              </p>
            </div>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <input
              ref={vcfInputRef}
              type="file"
              accept=".vcf,text/vcard"
              onChange={(e) => {
                const file = e.target.files?.[0];
                if (!file) return;
                void file.text().then((txt) => onImportVcf(txt)).catch((err) => {
                  setError(err instanceof Error ? err.message : String(err));
                });
                e.target.value = "";
              }}
              className="sr-only"
              aria-label="Импортировать контакты из файла vCard"
            />
            <button
              type="button"
              disabled={isBusy}
              onClick={() => vcfInputRef.current?.click()}
              className="inline-flex items-center gap-1.5 rounded-md border border-slate-700 bg-slate-800 px-2.5 py-1.5 text-xs text-slate-200 transition hover:bg-slate-700 disabled:opacity-50"
            >
              <Upload className="h-3.5 w-3.5 text-blue-400" aria-hidden="true" />
              <span>Импорт .vcf</span>
            </button>
            <button
              type="button"
              disabled={isBusy || contacts.length === 0}
              onClick={() => void onExportVcf()}
              className="inline-flex items-center gap-1.5 rounded-md border border-slate-700 bg-slate-800 px-2.5 py-1.5 text-xs text-slate-200 transition hover:bg-slate-700 disabled:opacity-50"
            >
              <Download className="h-3.5 w-3.5 text-emerald-400" aria-hidden="true" />
              <span>Экспорт .vcf</span>
            </button>
            <button
              type="button"
              disabled={isBusy}
              onClick={() => void onImportFromHistory()}
              className="inline-flex items-center gap-1.5 rounded-md border border-slate-700 bg-slate-800 px-2.5 py-1.5 text-xs text-slate-200 transition hover:bg-slate-700 disabled:opacity-50"
            >
              <Download className="h-3.5 w-3.5 text-blue-400" aria-hidden="true" />
              <span>Импорт из писем</span>
            </button>
            <button
              type="button"
              onClick={onClose}
              aria-label="Закрыть контакты"
              className="rounded-md p-1 text-slate-400 hover:bg-slate-800 hover:text-slate-100"
            >
              <X className="h-4 w-4" aria-hidden="true" />
            </button>
          </div>
        </header>

        {/* Content */}
        <div className="grid flex-1 grid-cols-1 gap-5 overflow-y-auto p-5 text-xs md:grid-cols-5">
          {/* Left: Contact list */}
          <div className="flex flex-col space-y-2.5 md:col-span-3">
            <div className="flex items-center gap-2">
              <div className="relative flex-1">
                <Search
                  className="pointer-events-none absolute top-1/2 left-2.5 h-3.5 w-3.5 -translate-y-1/2 text-slate-500"
                  aria-hidden="true"
                />
                <input
                  type="text"
                  value={searchText}
                  onChange={(e) => setSearchText(e.target.value)}
                  placeholder="Поиск по имени, email или компании..."
                  className="w-full rounded-md border border-slate-700 bg-slate-950 py-1.5 pr-3 pl-8 text-xs text-slate-100 placeholder:text-slate-500 focus:border-blue-500 focus:outline-none"
                />
              </div>
              <button
                type="button"
                onClick={resetForm}
                className="inline-flex items-center gap-1 rounded-md border border-slate-700 bg-slate-800 px-2.5 py-1.5 text-xs text-blue-300 hover:bg-slate-700"
              >
                <Plus className="h-3.5 w-3.5" aria-hidden="true" />
                <span>Новый</span>
              </button>
            </div>

            {filteredContacts.length === 0 ? (
              <div className="rounded-lg border border-dashed border-slate-800 p-6 text-center text-slate-500">
                Контакты не найдены. Добавьте контакт справа или нажмите «Импорт из писем».
              </div>
            ) : (
              <ul className="divide-y divide-slate-800/80 rounded-lg border border-slate-800 bg-slate-950/50">
                {filteredContacts.map((c) => {
                  const formatted = c.display_name
                    ? `${c.display_name} <${c.email}>`
                    : c.email;
                  return (
                    <li
                      key={c.id}
                      className={`flex items-center gap-2.5 px-3 py-2 transition ${
                        editingId === c.id
                          ? "bg-blue-950/35"
                          : "hover:bg-slate-900/70"
                      }`}
                    >
                      <button
                        type="button"
                        onClick={() => loadContact(c)}
                        className="min-w-0 flex-1 text-left"
                      >
                        <div className="flex items-center gap-1.5">
                          {c.is_vip && (
                            <Star
                              className="h-3 w-3 shrink-0 fill-amber-400 text-amber-400"
                              aria-label="VIP"
                            />
                          )}
                          <span className="truncate font-medium text-slate-100">
                            {c.display_name || c.email}
                          </span>
                          {c.company && (
                            <span className="truncate rounded bg-slate-800 px-1.5 py-0.5 text-[10px] text-slate-400">
                              {c.company}
                            </span>
                          )}
                        </div>
                        <div className="truncate text-[11px] text-slate-400">
                          {c.email}
                          {c.phone ? ` · ${c.phone}` : ""}
                        </div>
                      </button>

                      <button
                        type="button"
                        onClick={() => {
                          onClose();
                          onComposeTo(formatted);
                        }}
                        title={`Написать ${c.email}`}
                        className="rounded p-1.5 text-slate-400 hover:bg-slate-800 hover:text-blue-400"
                      >
                        <Mail className="h-3.5 w-3.5" aria-hidden="true" />
                      </button>

                      <button
                        type="button"
                        disabled={isBusy}
                        onClick={() => void onDeleteContact(c.id)}
                        aria-label={`Удалить контакт ${c.email}`}
                        className="rounded p-1.5 text-slate-500 hover:bg-slate-800 hover:text-rose-400"
                      >
                        <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
                      </button>
                    </li>
                  );
                })}
              </ul>
            )}
          </div>

          {/* Right: Create / Edit form */}
          <form
            onSubmit={(e) => void handleSubmit(e)}
            className="space-y-3 rounded-lg border border-slate-800 bg-slate-950/60 p-4 md:col-span-2"
          >
            <h3 className="font-semibold text-slate-200">
              {editingId ? "Редактировать контакт" : "Новый контакт"}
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
              <label htmlFor="contact-email" className="mb-1 block text-slate-400">
                Email *
              </label>
              <input
                id="contact-email"
                type="email"
                required
                value={email}
                onChange={(e) => setEmail(e.target.value)}
                placeholder="ivan@company.ru"
                className="w-full rounded-md border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none"
              />
            </div>

            <div>
              <label htmlFor="contact-name" className="mb-1 block text-slate-400">
                Имя
              </label>
              <input
                id="contact-name"
                type="text"
                value={displayName}
                onChange={(e) => setDisplayName(e.target.value)}
                placeholder="Иван Петров"
                className="w-full rounded-md border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none"
              />
            </div>

            <div className="grid grid-cols-2 gap-2">
              <div>
                <label
                  htmlFor="contact-company"
                  className="mb-1 block text-slate-400"
                >
                  Компания
                </label>
                <input
                  id="contact-company"
                  type="text"
                  value={company}
                  onChange={(e) => setCompany(e.target.value)}
                  placeholder="ООО Вектор"
                  className="w-full rounded-md border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none"
                />
              </div>
              <div>
                <label
                  htmlFor="contact-phone"
                  className="mb-1 block text-slate-400"
                >
                  Телефон
                </label>
                <input
                  id="contact-phone"
                  type="tel"
                  value={phone}
                  onChange={(e) => setPhone(e.target.value)}
                  placeholder="+7 999 000-00-00"
                  className="w-full rounded-md border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none"
                />
              </div>
            </div>

            <div>
              <label htmlFor="contact-notes" className="mb-1 block text-slate-400">
                Заметки
              </label>
              <textarea
                id="contact-notes"
                rows={3}
                value={notes}
                onChange={(e) => setNotes(e.target.value)}
                placeholder="Отдел закупок, контакт по договорам..."
                className="w-full rounded-md border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none"
              />
            </div>

            <label className="flex items-center gap-2 text-slate-300">
              <input
                type="checkbox"
                checked={isVip}
                onChange={(e) => setIsVip(e.target.checked)}
                className="rounded border-slate-600 bg-slate-900 text-blue-600"
              />
              <span>VIP-контакт (приоритет в подсказках)</span>
            </label>

            <div className="flex items-center justify-end gap-2 pt-1">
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
