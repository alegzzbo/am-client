import { useEffect, useRef, useState } from "react";
import { EditorContent, Node as TiptapNode, useEditor } from "@tiptap/react";
import StarterKit from "@tiptap/starter-kit";
import { plainTextToSlice } from "../lib/pastePlainText";
import { resolveEscapeAction } from "../lib/reader";
import { formatCommandError } from "../lib/tauriApi";
import { senderAddress } from "../lib/mailboxView";
import {
  Bold,
  Clock,
  Code,
  FileText,
  Italic,
  List,
  ListOrdered,
  Paperclip,
  PenTool,
  Quote,
  Redo2,
  Send,
  Shield,
  Strikethrough,
  Undo2,
  X,
} from "lucide-react";

import {
  extractCurrentRecipientToken,
  extractEmailAddress,
  extractSenderDisplay,
  formatBytes,
  parseRecipientInput,
  uniqueRecipients,
  replaceLastRecipientToken,
} from "../lib/searchUtils";
import {
  applySignatureToDraftHtml,
  renderTemplateHtml,
  renderTemplateText,
} from "../lib/templateUtils";
import type {
  Account,
  ComposerDraft,
  ContactSuggestion,
  OutgoingAttachment,
  ProtectionOptions,
  ReplyTemplate,
  SaveDraftRequest,
  SendEmailRequest,
  Signature,
} from "../types/mail";

interface ComposerPaneProps {
  account: Account;
  smimeCertificates: Array<{
    thumbprint: string;
    email: string;
    display_name: string;
    expiry: string;
    has_private_key: boolean;
  }>;
  draft: ComposerDraft;
  templates: ReplyTemplate[];
  signatures: Signature[];
  contactSuggestions: ContactSuggestion[];
  isSending: boolean;
  pastePlainText?: boolean;
  hasBlockingOverlay?: boolean;
  onUpdateDraft: (patch: Partial<ComposerDraft>) => void;
  onSaveDraft: (req: SaveDraftRequest) => Promise<string | null>;
  onSend: (req: SendEmailRequest) => Promise<void>;
  onOpenTemplatesManager: () => void;
  onOpenSignaturesManager: (insert: (signature: Signature) => void) => void;
  onClose: () => void;
}

// Preserve the boundary when Tiptap serializes edits, so a signature can be replaced.
const MailSignature = TiptapNode.create({
  name: "mailSignature",
  group: "block",
  content: "block+",
  isolating: true,
  parseHTML: () => [{ tag: 'div[data-am-signature="true"]' }],
  renderHTML: () => ["div", { "data-am-signature": "true" }, 0],
});

export function ComposerPane({
  account,
  smimeCertificates,
  draft,
  templates,
  signatures,
  contactSuggestions,
  isSending: queued,
  pastePlainText = false,
  hasBlockingOverlay = false,
  onUpdateDraft,
  onSaveDraft,
  onSend,
  onOpenTemplatesManager,
  onOpenSignaturesManager,
  onClose,
}: ComposerPaneProps) {
  const [showCcBcc, setShowCcBcc] = useState(
    draft.cc.trim().length > 0 || draft.bcc.trim().length > 0,
  );
  const [attachments, setAttachments] = useState<OutgoingAttachment[]>(draft.attachments ?? []);
  const [loadingFiles, setLoadingFiles] = useState(false);
  const sending = useRef(false);
  const [submitting, setSubmitting] = useState(false);
  const isSending = submitting || queued;
  const saving = useRef<Promise<string | null> | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [draftSavedAt, setDraftSavedAt] = useState<string | null>(null);
  const [showTemplateMenu, setShowTemplateMenu] = useState(false);
  const [showSignatureMenu, setShowSignatureMenu] = useState(false);
  const [requestReadReceipt, setRequestReadReceipt] = useState(draft.requestReadReceipt ?? false);
  const [showSendLater, setShowSendLater] = useState(false);
  const [sendLaterInput, setSendLaterInput] = useState("");
  // Recipient certificate picker for S/MIME encryption
  const [showRecipientCertPicker, setShowRecipientCertPicker] = useState(false);
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const saveTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const dirtyRef = useRef(false);
  const closingRef = useRef(false);
  const pastePlainTextRef = useRef(pastePlainText);
  pastePlainTextRef.current = pastePlainText;

  const editor = useEditor({
    // Create only after React commits the lazy pane. A suspended render can be discarded.
    immediatelyRender: false,
    autofocus: draft.mode === "reply" ? "start" : false,
    extensions: [StarterKit, MailSignature],
    content: draft.html || "<p></p>",
    onUpdate: ({ editor: instance }) => {
      dirtyRef.current = true;
      onUpdateDraft({ html: instance.getHTML() });
    },
    editorProps: {
      handlePaste: (view, event) => {
        if (!pastePlainTextRef.current) {
          return false;
        }
        const clipboardData = event.clipboardData;
        if (!clipboardData) {
          return false;
        }
        const text = clipboardData.getData("text/plain");
        if (!text) {
          return false;
        }
        event.preventDefault();
        const slice = plainTextToSlice(text, view.state.schema);
        view.dispatch(view.state.tr.replaceSelection(slice).scrollIntoView());
        return true;
      },
    },
  });

  const insertSignature = (signature: Signature | null) => {
    if (!editor || editor.isDestroyed) return;
    dirtyRef.current = true;
    editor.commands.setContent(applySignatureToDraftHtml(editor.getHTML(), signature));
    setShowSignatureMenu(false);
  };

  // Initialize crypto protection from account defaults for new drafts
  useEffect(() => {
    if (!draft.protection && (account.auto_sign || account.auto_encrypt)) {
      const scheme = account.crypto_scheme === 2 ? "smime" : account.crypto_scheme === 1 ? "pgp" : "smime";
      onUpdateDraft({
        protection: {
          scheme,
          options: {
            sign: account.auto_sign,
            encrypt: account.auto_encrypt,
            sign_cert_thumbprint: account.sign_cert_thumbprint,
          },
        } as ProtectionOptions,
      });
    }
  }, [account, draft.protection, onUpdateDraft]);

  // Debounced auto-save draft into local SQLite & IMAP queue.
  const queueDraftSave = (immediate = false): Promise<string | null> => {
    if (!editor || editor.isDestroyed || isSending) return Promise.resolve(draft.draftId);
    const hasContent =
      draft.to.trim().length > 0 ||
      draft.cc.trim().length > 0 ||
      draft.subject.trim().length > 0 ||
      editor.getText().trim().length > 0;
    if (!hasContent) {
      return immediate ? (saving.current ?? Promise.resolve(draft.draftId)) : Promise.resolve(draft.draftId);
    }
    const request: SaveDraftRequest = {
      account_id: account.id,
      draft_id: draft.draftId,
      to: parseRecipientInput(draft.to),
      cc: parseRecipientInput(draft.cc),
      in_reply_to: draft.inReplyTo,
      references: draft.references,
      subject: draft.subject,
      text_plain: editor.getText(),
      text_html: editor.getHTML(),
    };
    dirtyRef.current = false;
    const previous = saving.current;
    const save = previous
      ? previous.then((id) => onSaveDraft({ ...request, draft_id: id ?? request.draft_id }))
      : onSaveDraft(request);
    saving.current = save;
    return save.then((savedId) => {
      if (editor.isDestroyed) return savedId;
      if (savedId && savedId !== draft.draftId) {
        onUpdateDraft({ draftId: savedId });
      }
      if (savedId) {
        setDraftSavedAt(
          new Date().toLocaleTimeString("ru-RU", {
            hour: "2-digit",
            minute: "2-digit",
          }),
        );
      }
      return savedId;
    });
  };

  const flushDraftSave = async (): Promise<void> => {
    if (isSending || sending.current) return;
    if (saveTimerRef.current) {
      clearTimeout(saveTimerRef.current);
      saveTimerRef.current = null;
    }
    await queueDraftSave(true);
  };

  const escapeHandlerRef = useRef<(e: KeyboardEvent) => void>(() => {});
  escapeHandlerRef.current = (e: KeyboardEvent) => {
    const hasDomOverlay = Boolean(
      document.querySelector("dialog[open]") ||
        (CSS.supports("selector(:popover-open)") && document.querySelector(":popover-open")),
    );
    if (
      resolveEscapeAction({
        key: e.key,
        isComposing: e.isComposing,
        defaultPrevented: e.defaultPrevented,
        ctrlKey: e.ctrlKey,
        metaKey: e.metaKey,
        altKey: e.altKey,
        shiftKey: e.shiftKey,
        hasBlockingOverlay: hasBlockingOverlay || hasDomOverlay,
        isComposerOpen: true,
        readerId: null,
      }) !== "close_composer"
    ) {
      return;
    }
    if (showRecipientCertPicker) {
      e.preventDefault();
      setShowRecipientCertPicker(false);
      return;
    }
    if (showTemplateMenu) {
      e.preventDefault();
      setShowTemplateMenu(false);
      return;
    }
    if (showSignatureMenu) {
      e.preventDefault();
      setShowSignatureMenu(false);
      return;
    }
    if (showSendLater) {
      e.preventDefault();
      setShowSendLater(false);
      return;
    }
    if (isSending || closingRef.current) return;
    e.preventDefault();
    closingRef.current = true;
    if (saveTimerRef.current) {
      clearTimeout(saveTimerRef.current);
      saveTimerRef.current = null;
    }
    if (dirtyRef.current) {
      void flushDraftSave().finally(onClose);
    } else {
      onClose();
    }
  };

  useEffect(() => {
    const listener = (e: KeyboardEvent) => escapeHandlerRef.current(e);
    window.addEventListener("keydown", listener);
    return () => window.removeEventListener("keydown", listener);
  }, []);

  useEffect(() => {
    if (!editor || editor.isDestroyed || isSending) return;
    if (saveTimerRef.current) clearTimeout(saveTimerRef.current);
    const hasContent =
      draft.to.trim().length > 0 ||
      draft.cc.trim().length > 0 ||
      draft.subject.trim().length > 0 ||
      (editor?.getText().trim().length ?? 0) > 0;
    if (!hasContent) return;

    saveTimerRef.current = setTimeout(() => {
      saveTimerRef.current = null;
      void queueDraftSave(false);
    }, 1500);

    return () => {
      if (saveTimerRef.current) clearTimeout(saveTimerRef.current);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [editor, isSending, draft.to, draft.cc, draft.subject, draft.html]);

  const handleAttachFiles = async (files: FileList | null) => {
    if (!files || files.length === 0) return;
    setLoadingFiles(true);
    setError(null);
    try {
      const loaded: OutgoingAttachment[] = [];
      for (const file of Array.from(files)) {
        const buf = await file.arrayBuffer();
        loaded.push({
          filename: file.name,
          content_type: file.type || "application/octet-stream",
          data: Array.from(new Uint8Array(buf)),
        });
      }
      setAttachments((prev) => [...prev, ...loaded]);
    } catch (err) {
      setError("Не удалось прикрепить файлы. " + formatCommandError(err));
    } finally {
      setLoadingFiles(false);
      if (fileInputRef.current) fileInputRef.current.value = "";
    }
  };

  const handleSubmit = async (
    e?: React.FormEvent,
    scheduledSendAtTs?: number | null,
  ) => {
    e?.preventDefault();
    if (!editor || editor.isDestroyed || isSending || loadingFiles || sending.current) return;
    setError(null);

    const { to, cc, bcc } = uniqueRecipients(draft.to, draft.cc, draft.bcc);

    if (to.length === 0 && cc.length === 0 && bcc.length === 0) {
      setError("Укажите хотя бы одного получателя в поле «Кому».");
      return;
    }

    const fromFormatted = senderAddress(account.email, account.display_name);
    sending.current = true;
    setSubmitting(true);
    if (saveTimerRef.current) clearTimeout(saveTimerRef.current);
    try {
      const draftId = (await saving.current) ?? draft.draftId;
      if (editor.isDestroyed) return;
      await onSend({
        account_id: account.id,
        draft_message_id: draftId,
        attached_message_id: draft.attachedMessage?.id ?? null,
        send_at_ts: scheduledSendAtTs ?? null,
        protection: draft.protection,
        email: {
          from: fromFormatted,
          to,
          cc,
          bcc,
          reply_to: null,
          in_reply_to: draft.inReplyTo,
          references: draft.references,
          subject: draft.subject.trim() || "(Без темы)",
          text_plain: editor?.getText() ?? "",
          text_html: editor?.getHTML() ?? draft.html,
          attachments,
          read_receipt_to: requestReadReceipt ? account.email : null,
        },
      });
    } catch (err) {
      setError(formatCommandError(err));
    } finally {
      sending.current = false;
      setSubmitting(false);
    }
  };

  const modeTitle =
    draft.mode === "reply"
      ? "Ответ на письмо"
      : draft.mode === "forward"
        ? "Пересылка письма"
        : "Новое письмо";

  return (
    <main className="flex min-w-0 flex-1 flex-col bg-slate-950">
      <header className="flex items-center justify-between border-b border-slate-800 bg-slate-900/70 px-4 py-2.5">
        <div className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1">
          <h2 className="text-sm font-semibold text-slate-100">{modeTitle}</h2>
          <span title={account.email} className="truncate text-xs text-slate-400">от {account.email}</span>
          {draftSavedAt && (
            <span className="text-[11px] text-slate-500">
              Черновик сохранён в {draftSavedAt}
            </span>
          )}
        </div>
        <button
          type="button"
          onClick={() => {
            if (closingRef.current) return;
            closingRef.current = true;
            void flushDraftSave().finally(onClose);
          }}
          disabled={isSending}
          aria-label="Закрыть редактор"
          className="rounded-md p-1 text-slate-400 transition hover:bg-slate-800 hover:text-slate-100"
        >
          <X className="h-4 w-4" aria-hidden="true" />
        </button>
      </header>

      <form
        inert={isSending}
        onSubmit={handleSubmit}
        onKeyDown={(e) => {
          if (e.nativeEvent.isComposing) return;
          if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
            e.preventDefault();
            void handleSubmit();
          }
        }}
        className="flex min-h-0 flex-1 flex-col"
      >
        {/* Envelope fields */}
        <div className="space-y-2 border-b border-slate-800 px-4 py-3 text-xs">
          <div className="flex items-center gap-2">
            <label htmlFor="compose-to" className="w-16 shrink-0 text-slate-400">
              Кому:
            </label>
            <RecipientAutocompleteInput
              id="compose-to"
              value={draft.to}
              placeholder="user@example.com, team@company.ru"
              suggestions={contactSuggestions}
              onChange={(val) => {
                dirtyRef.current = true;
                setError(null);
                onUpdateDraft({ to: val });
              }}
            />
            <button
              type="button"
              onClick={() => setShowCcBcc((v) => !v)}
              className="rounded px-2 py-1 text-[11px] text-slate-400 hover:bg-slate-800 hover:text-slate-200"
            >
              {showCcBcc ? "Скрыть Копию" : "Копия / Скрытая"}
            </button>
          </div>

          {showCcBcc && (
            <>
              <div className="flex items-center gap-2">
                <label htmlFor="compose-cc" className="w-16 shrink-0 text-slate-400">
                  Копия:
                </label>
                <RecipientAutocompleteInput
                  id="compose-cc"
                  value={draft.cc}
                  placeholder="cc@example.com"
                  suggestions={contactSuggestions}
                  onChange={(val) => {
                    dirtyRef.current = true;
                    onUpdateDraft({ cc: val });
                  }}
                />
              </div>
              <div className="flex items-center gap-2">
                <label htmlFor="compose-bcc" className="w-16 shrink-0 text-slate-400">
                  Скрытая:
                </label>
                <RecipientAutocompleteInput
                  id="compose-bcc"
                  value={draft.bcc}
                  placeholder="bcc@example.com"
                  suggestions={contactSuggestions}
                  onChange={(val) => {
                    dirtyRef.current = true;
                    onUpdateDraft({ bcc: val });
                  }}
                />
              </div>
            </>
          )}

          <div className="flex items-center gap-2">
            <label htmlFor="compose-subject" className="w-16 shrink-0 text-slate-400">
              Тема:
            </label>
            <input
              id="compose-subject"
              type="text"
              value={draft.subject}
              onChange={(e) => {
                dirtyRef.current = true;
                onUpdateDraft({ subject: e.target.value });
              }}
              placeholder="Тема письма"
              className="flex-1 rounded-md border border-slate-700/80 bg-slate-900 px-2.5 py-1.5 text-slate-100 placeholder:text-slate-500 focus:border-blue-500 focus:outline-none"
            />
          </div>
        </div>

        {/* Cryptographic Protection Options (S/MIME / PGP) */}
        <div className="space-y-2 border-b border-slate-800 px-4 py-3 text-xs">
          <div className="flex items-center gap-2 text-slate-300 font-medium">
            <Shield className="h-4 w-4 shrink-0" aria-hidden="true" />
            <span>Криптографическая защита</span>
          </div>
          <div className="flex flex-wrap items-center gap-4">
            {(() => {
              const isSmime = draft.protection?.scheme !== "pgp";
              const opts = draft.protection?.scheme === "smime" ? draft.protection.options :
                            draft.protection?.scheme === "pgp" ? draft.protection.options :
                            { sign: false, encrypt: false, sign_cert_thumbprint: undefined, recipient_certs: {} };
              const smimeOpts = opts as { recipient_certs?: Record<string, string>; sign?: boolean; encrypt?: boolean; sign_cert_thumbprint?: string | null };
              return (
                <div className="flex flex-wrap items-center gap-4">
                  <label className="inline-flex items-center gap-1.5 cursor-pointer">
                    <input
                      type="checkbox"
                      checked={opts.sign ?? false}
                      onChange={(e) => onUpdateDraft({
                        protection: {
                          scheme: isSmime ? "smime" : "pgp",
                          options: { ...opts, sign: e.target.checked },
                        },
                      })}
                      className="h-3.5 w-3.5 rounded border-slate-600 accent-blue-500"
                    />
                    <span className="text-slate-100">Подписать ({isSmime ? "S/MIME" : "PGP"})</span>
                  </label>
                  <label className="inline-flex items-center gap-1.5 cursor-pointer">
                    <input
                      type="checkbox"
                      checked={opts.encrypt ?? false}
                      onChange={(e) => onUpdateDraft({
                        protection: {
                          scheme: isSmime ? "smime" : "pgp",
                          options: { ...opts, encrypt: e.target.checked },
                        },
                      })}
                      className="h-3.5 w-3.5 rounded border-slate-600 accent-blue-500"
                    />
                    <span className="text-slate-100">Зашифровать ({isSmime ? "S/MIME" : "PGP"})</span>
                  </label>
                  {smimeOpts.encrypt && isSmime && (
                    <div className="flex flex-wrap items-center gap-2 ml-2">
                      <span className="text-amber-200 text-[10px]">
                        Требуются сертификаты получателей
                      </span>
                      <button
                        type="button"
                        onClick={() => setShowRecipientCertPicker(true)}
                        className="inline-flex items-center gap-1 rounded-md border border-slate-600 bg-slate-800 px-2 py-1 text-[10px] text-slate-200 hover:bg-slate-700 transition"
                        aria-label="Выбрать сертификаты получателей"
                      >
                        <span>Сертификаты: </span>
                        {Object.keys(smimeOpts.recipient_certs ?? {}).length > 0 ? (
                          Object.entries(smimeOpts.recipient_certs ?? {}).map(([email, thumbprint]) => (
                            <span key={email} className="px-1.5 py-0.5 rounded bg-blue-500/20 text-blue-200 text-[9px] font-mono">
                              {email} ({thumbprint.slice(0, 8)}...)
                            </span>
                          ))
                        ) : (
                          <span className="text-slate-500">не выбраны</span>
                        )}
                      </button>
                    </div>
                  )}
                </div>
              );
            })()}
          </div>
        </div>

        <RecipientCertPicker
          isOpen={showRecipientCertPicker}
          onClose={() => setShowRecipientCertPicker(false)}
          smimeCertificates={smimeCertificates}
          draft={draft}
          onUpdateDraft={onUpdateDraft as (patch: Partial<{
            protection?: {
              scheme?: string;
              options?: {
                sign?: boolean;
                encrypt?: boolean;
                sign_cert_thumbprint?: string | null;
                recipient_certs?: Record<string, string>;
              };
            };
          }>) => void}
        />
        {/* TipTap Formatting Toolbar */}
        <div
          className="flex flex-wrap items-center gap-1 border-b border-slate-800 bg-slate-900/40 px-4 py-1.5"
          role="toolbar"
          aria-label="Форматирование текста"
        >
          <ToolbarBtn
            label="Жирный"
            active={editor?.isActive("bold")}
            onClick={() => editor?.chain().focus().toggleBold().run()}
          >
            <Bold className="h-3.5 w-3.5" aria-hidden="true" />
          </ToolbarBtn>
          <ToolbarBtn
            label="Курсив"
            active={editor?.isActive("italic")}
            onClick={() => editor?.chain().focus().toggleItalic().run()}
          >
            <Italic className="h-3.5 w-3.5" aria-hidden="true" />
          </ToolbarBtn>
          <ToolbarBtn
            label="Зачеркнутый"
            active={editor?.isActive("strike")}
            onClick={() => editor?.chain().focus().toggleStrike().run()}
          >
            <Strikethrough className="h-3.5 w-3.5" aria-hidden="true" />
          </ToolbarBtn>
          <ToolbarBtn
            label="Код"
            active={editor?.isActive("code")}
            onClick={() => editor?.chain().focus().toggleCode().run()}
          >
            <Code className="h-3.5 w-3.5" aria-hidden="true" />
          </ToolbarBtn>

          <div className="mx-1 h-4 w-px bg-slate-800" aria-hidden="true" />

          <ToolbarBtn
            label="Маркированный список"
            active={editor?.isActive("bulletList")}
            onClick={() => editor?.chain().focus().toggleBulletList().run()}
          >
            <List className="h-3.5 w-3.5" aria-hidden="true" />
          </ToolbarBtn>
          <ToolbarBtn
            label="Нумерованный список"
            active={editor?.isActive("orderedList")}
            onClick={() => editor?.chain().focus().toggleOrderedList().run()}
          >
            <ListOrdered className="h-3.5 w-3.5" aria-hidden="true" />
          </ToolbarBtn>
          <ToolbarBtn
            label="Цитата"
            active={editor?.isActive("blockquote")}
            onClick={() => editor?.chain().focus().toggleBlockquote().run()}
          >
            <Quote className="h-3.5 w-3.5" aria-hidden="true" />
          </ToolbarBtn>

          <div className="mx-1 h-4 w-px bg-slate-800" aria-hidden="true" />

          <ToolbarBtn
            label="Отменить"
            onClick={() => editor?.chain().focus().undo().run()}
          >
            <Undo2 className="h-3.5 w-3.5" aria-hidden="true" />
          </ToolbarBtn>
          <ToolbarBtn
            label="Повторить"
            onClick={() => editor?.chain().focus().redo().run()}
          >
            <Redo2 className="h-3.5 w-3.5" aria-hidden="true" />
          </ToolbarBtn>

          <div className="mx-1 h-4 w-px bg-slate-800" aria-hidden="true" />

          {/* Reply Templates Dropdown (SPEC.md §11) */}
          <div className="relative">
            <button
              type="button"
              onClick={() => {
                setShowTemplateMenu((v) => !v);
                setShowSignatureMenu(false);
              }}
              aria-expanded={showTemplateMenu}
              className="inline-flex items-center gap-1 rounded-md border border-slate-700/80 bg-slate-900 px-2 py-1 text-xs text-slate-300 transition hover:bg-slate-800 hover:text-slate-100"
            >
              <FileText className="h-3.5 w-3.5" aria-hidden="true" />
              <span>Шаблон</span>
            </button>
            {showTemplateMenu && (
              <div className="absolute top-full left-0 z-30 mt-1 w-60 rounded-lg border border-slate-700 bg-slate-900 p-1 shadow-xl">
                {templates.length === 0 ? (
                  <p className="px-2 py-1.5 text-[11px] text-slate-500">
                    Нет сохранённых шаблонов
                  </p>
                ) : (
                  templates.map((tpl) => (
                    <button
                      key={tpl.id}
                      type="button"
                      onClick={() => {
                        dirtyRef.current = true;
                        const { to, cc } = uniqueRecipients(
                          [draft.to, tpl.to_recipients].join(";"),
                          [draft.cc, tpl.cc_recipients].join(";"),
                        );
                        onUpdateDraft({ to: to.join("; "), cc: cc.join("; ") });
                        if (cc.length) setShowCcBcc(true);
                        const firstTo = to[0] ?? cc[0] ?? "";
                        const ctx = {
                          name: extractSenderDisplay(firstTo) || "коллега",
                          email: extractEmailAddress(firstTo) || firstTo,
                          subject: draft.subject,
                          accountName: account.display_name || account.email,
                          accountEmail: account.email,
                          date: new Date().toLocaleDateString("ru-RU"),
                        };
                        const renderedHtml = renderTemplateHtml(
                          tpl.body_html,
                          tpl.body_plain,
                          ctx,
                        );
                        if (editor) {
                          editor.chain().focus().insertContent(renderedHtml).run();
                          onUpdateDraft({ html: editor.getHTML() });
                        } else {
                          onUpdateDraft({ html: `${renderedHtml}${draft.html}` });
                        }
                        if (tpl.subject_prefix && !draft.subject.trim()) {
                          onUpdateDraft({
                            subject: renderTemplateText(tpl.subject_prefix, ctx),
                          });
                        }
                        setShowTemplateMenu(false);
                      }}
                      className="flex w-full flex-col rounded px-2 py-1.5 text-left text-xs text-slate-200 hover:bg-slate-800"
                    >
                      <span className="truncate font-medium">{tpl.name}</span>
                      {tpl.to_recipients && <span className="w-full truncate text-blue-300">Кому: {tpl.to_recipients}</span>}
                      {tpl.cc_recipients && <span className="w-full truncate text-blue-300">Копия: {tpl.cc_recipients}</span>}
                      <span className="truncate text-[10px] text-slate-400">
                        {tpl.body_plain}
                      </span>
                    </button>
                  ))
                )}
                <div className="mt-1 border-t border-slate-800 pt-1">
                  <button
                    type="button"
                    onClick={() => {
                      setShowTemplateMenu(false);
                      onOpenTemplatesManager();
                    }}
                    className="flex w-full rounded px-2 py-1 text-left text-[11px] text-blue-400 hover:bg-slate-800"
                  >
                    Управление шаблонами...
                  </button>
                </div>
              </div>
            )}
          </div>

          {/* Signatures Dropdown (SPEC.md §12) */}
          <div className="relative">
            <button
              type="button"
              onClick={() => {
                if (!signatures.length) onOpenSignaturesManager(insertSignature);
                else setShowSignatureMenu((v) => !v);
                setShowTemplateMenu(false);
              }}
              aria-expanded={showSignatureMenu}
              className="inline-flex items-center gap-1 rounded-md border border-slate-700/80 bg-slate-900 px-2 py-1 text-xs text-slate-300 transition hover:bg-slate-800 hover:text-slate-100"
            >
              <PenTool className="h-3.5 w-3.5" aria-hidden="true" />
              <span>Подпись</span>
            </button>
            {showSignatureMenu && (
              <div className="absolute top-full left-0 z-30 mt-1 w-56 rounded-lg border border-slate-700 bg-slate-900 p-1 shadow-xl">
                {signatures.map((sig) => (
                  <button
                    key={sig.id}
                    type="button"
                    onClick={() => insertSignature(sig)}
                    className="flex w-full items-center justify-between rounded px-2 py-1.5 text-left text-xs text-slate-200 hover:bg-slate-800"
                  >
                    <span className="truncate">{sig.name}</span>
                  </button>
                ))}
                {signatures.length > 0 && (
                  <button
                    type="button"
                    onClick={() => insertSignature(null)}
                    className="flex w-full rounded px-2 py-1.5 text-left text-xs text-slate-400 hover:bg-slate-800"
                  >
                    Без подписи
                  </button>
                )}
                <div className="mt-1 border-t border-slate-800 pt-1">
                  <button
                    type="button"
                    onClick={() => {
                      setShowSignatureMenu(false);
                      onOpenSignaturesManager(insertSignature);
                    }}
                    className="flex w-full rounded px-2 py-1 text-left text-[11px] text-blue-400 hover:bg-slate-800"
                  >
                    Настроить подписи...
                  </button>
                </div>
              </div>
            )}
          </div>

          <div className="ml-auto">
            <input
              ref={fileInputRef}
              type="file"
              multiple
              onChange={(e) => void handleAttachFiles(e.target.files)}
              className="sr-only"
              id="compose-attachments-input"
            />
            <button
              type="button"
              onClick={() => fileInputRef.current?.click()}
              disabled={isSending || loadingFiles}
              className="inline-flex items-center gap-1 rounded-md border border-slate-700 bg-slate-900 px-2 py-1 text-xs text-slate-300 transition hover:bg-slate-800 hover:text-slate-100"
            >
              <Paperclip className="h-3.5 w-3.5" aria-hidden="true" />
              <span>{loadingFiles ? "Чтение файлов…" : "Прикрепить"}</span>
            </button>
          </div>
        </div>

        {/* Attached Files List */}
        {(draft.attachedMessage || attachments.length > 0) && (
          <div className="flex flex-wrap gap-1.5 border-b border-slate-800 bg-slate-900/30 px-4 py-2">
            {draft.attachedMessage && (
              <span className="inline-flex max-w-full items-center gap-1.5 rounded-md border border-blue-800 bg-blue-950/50 px-2 py-1 text-xs text-blue-200">
                <Paperclip className="h-3 w-3" />
                <span className="max-w-80 truncate" title={draft.attachedMessage.subject}>
                  {draft.attachedMessage.subject || "Письмо"}
                </span>
                <span>.eml</span>
                <button type="button" aria-label="Убрать вложенное письмо"
                  onClick={() => onUpdateDraft({ attachedMessage: undefined })}
                  className="hover:text-rose-400">
                  <X className="h-3 w-3" />
                </button>
              </span>
            )}
            {attachments.map((att, idx) => (
              <span
                key={`${att.filename}-${idx}`}
                className="inline-flex items-center gap-1.5 rounded-md border border-slate-700 bg-slate-900 px-2 py-1 text-xs text-slate-200"
              >
                <span className="max-w-[180px] truncate">{att.filename}</span>
                <span className="text-[11px] text-slate-400">
                  {formatBytes(att.data.length)}
                </span>
                <button
                  type="button"
                  onClick={() =>
                    setAttachments((prev) => prev.filter((_, i) => i !== idx))
                  }
                  aria-label={`Удалить вложение ${att.filename}`}
                  className="text-slate-400 hover:text-rose-400"
                >
                  <X className="h-3 w-3" aria-hidden="true" />
                </button>
              </span>
            ))}
          </div>
        )}

        {/* TipTap Rich Text Body */}
        <div className="tiptap-editor flex-1 overflow-y-auto bg-slate-950">
          <EditorContent editor={editor} />
        </div>

        {error && (
          <div
            role="alert"
            className="border-t border-rose-500/30 bg-rose-950/60 px-4 py-2 text-xs text-rose-200"
          >
            {error}
          </div>
        )}

        {/* Footer Submit Bar */}
        <footer className="flex flex-wrap items-center justify-between gap-2 border-t border-slate-800 bg-slate-900/70 px-4 py-2.5">
          <div className="flex flex-wrap items-center gap-3 text-[11px] text-slate-400">
            <label className="inline-flex items-center gap-1.5 cursor-pointer hover:text-slate-200">
              <input
                type="checkbox"
                checked={requestReadReceipt}
                onChange={(e) => setRequestReadReceipt(e.target.checked)}
                className="rounded border-slate-600 bg-slate-950 text-blue-600"
              />
              <span>Уведомление о прочтении</span>
            </label>
            <span className="text-slate-500">Ctrl+Enter — отправить · Esc — закрыть</span>
          </div>

          <div className="relative flex items-center gap-2">
            <button
              type="button"
              onClick={onClose}
              disabled={isSending}
              className="rounded-md border border-slate-700 px-3 py-1.5 text-xs font-medium text-slate-300 transition hover:bg-slate-800"
            >
              Отмена
            </button>

            <button
              type="button"
              onClick={() => {
                if (closingRef.current) return;
                closingRef.current = true;
                void flushDraftSave().finally(onClose);
              }}
              disabled={isSending || loadingFiles}
              title="Сохранить черновик и закрыть редактор"
              className="rounded-md border border-slate-700 bg-slate-800 px-3 py-1.5 text-xs font-medium text-slate-200 transition hover:bg-slate-700 disabled:opacity-50"
            >
              В черновики
            </button>

            <button
              type="button"
              disabled={isSending || loadingFiles}
              onClick={() => setShowSendLater((v) => !v)}
              aria-expanded={showSendLater}
              title="Отложенная отправка (Send Later)"
              className="inline-flex items-center gap-1 rounded-md border border-slate-700 bg-slate-800 px-2.5 py-1.5 text-xs text-slate-200 transition hover:bg-slate-700 disabled:opacity-50"
            >
              <Clock className="h-3.5 w-3.5 text-blue-400" aria-hidden="true" />
              <span>Отложить</span>
            </button>

            {showSendLater && (
              <div className="absolute right-0 bottom-full z-30 mb-2 w-64 space-y-2 rounded-lg border border-slate-700 bg-slate-900 p-3 text-xs shadow-2xl">
                <div className="font-semibold text-slate-200">
                  Запланировать отправку
                </div>
                <div className="flex flex-col gap-1">
                  <button
                    type="button"
                    onClick={() => {
                      setShowSendLater(false);
                      void handleSubmit(
                        undefined,
                        Math.floor(Date.now() / 1000) + 3600,
                      );
                    }}
                    className="rounded px-2 py-1 text-left text-slate-200 hover:bg-slate-800"
                  >
                    Через 1 час
                  </button>
                  <button
                    type="button"
                    onClick={() => {
                      const tomorrow = new Date();
                      tomorrow.setDate(tomorrow.getDate() + 1);
                      tomorrow.setHours(9, 0, 0, 0);
                      setShowSendLater(false);
                      void handleSubmit(
                        undefined,
                        Math.floor(tomorrow.getTime() / 1000),
                      );
                    }}
                    className="rounded px-2 py-1 text-left text-slate-200 hover:bg-slate-800"
                  >
                    Завтра в 09:00
                  </button>
                </div>
                <div className="border-t border-slate-800 pt-2">
                  <label
                    htmlFor="send-later-dt"
                    className="mb-1 block text-[11px] text-slate-400"
                  >
                    Своя дата и время:
                  </label>
                  <input
                    id="send-later-dt"
                    type="datetime-local"
                    value={sendLaterInput}
                    onChange={(e) => setSendLaterInput(e.target.value)}
                    className="w-full rounded border border-slate-700 bg-slate-950 px-2 py-1 text-xs text-slate-100 focus:border-blue-500 focus:outline-none"
                  />
                  <button
                    type="button"
                    onClick={() => {
                      const tsMs = Date.parse(sendLaterInput);
                      if (Number.isNaN(tsMs) || tsMs <= Date.now()) {
                        setError("Выберите будущее время для отложенной отправки.");
                        return;
                      }
                      setShowSendLater(false);
                      void handleSubmit(undefined, Math.floor(tsMs / 1000));
                    }}
                    className="mt-1.5 w-full rounded bg-blue-600 px-2.5 py-1 font-medium text-white hover:bg-blue-500"
                  >
                    Запланировать
                  </button>
                </div>
              </div>
            )}

            <button
              type="submit"
              disabled={isSending || loadingFiles || !editor}
              className="inline-flex items-center gap-1.5 rounded-md bg-blue-600 px-4 py-1.5 text-xs font-medium text-white shadow-sm transition hover:bg-blue-500 disabled:opacity-50"
            >
              <Send className="h-3.5 w-3.5" aria-hidden="true" />
              <span>{isSending ? "Отправка..." : "Отправить"}</span>
            </button>
          </div>
        </footer>
      </form>
    </main>
  );
}

function ToolbarBtn({
  label,
  active,
  onClick,
  children,
}: {
  label: string;
  active?: boolean;
  onClick: () => void;
  children: React.ReactNode;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      aria-label={label}
      aria-pressed={active}
      title={label}
      className={`rounded p-1.5 transition focus-visible:outline-2 focus-visible:outline-blue-500 ${
        active
          ? "bg-blue-600/30 text-blue-300"
          : "text-slate-400 hover:bg-slate-800 hover:text-slate-100"
      }`}
    >
      {children}
    </button>
  );
}

function RecipientAutocompleteInput({
  id,
  value,
  placeholder,
  suggestions,
  onChange,
}: {
  id: string;
  value: string;
  placeholder: string;
  suggestions: ContactSuggestion[];
  onChange: (value: string) => void;
}) {
  const [focused, setFocused] = useState(false);
  const [activeIdx, setActiveIdx] = useState(0);

  const token = extractCurrentRecipientToken(value).toLowerCase();
  const matches =
    focused && token.length > 0
      ? suggestions
          .filter(
            (s) =>
              s.email.toLowerCase().includes(token) ||
              s.display_name.toLowerCase().includes(token),
          )
          .slice(0, 7)
      : [];

  const applySuggestion = (s: ContactSuggestion) => {
    const formatted = s.display_name
      ? `${s.display_name} <${s.email}>`
      : s.email;
    onChange(replaceLastRecipientToken(value, formatted));
    setActiveIdx(0);
  };

  return (
    <div className="relative min-w-0 flex-1">
      <input
        id={id}
        type="text"
        value={value}
        onChange={(e) => {
          onChange(e.target.value);
          setActiveIdx(0);
        }}
        onFocus={() => setFocused(true)}
        onBlur={() => setTimeout(() => setFocused(false), 150)}
        onKeyDown={(e) => {
          if (e.nativeEvent.isComposing || matches.length === 0) return;
          if (e.key === "ArrowDown") {
            e.preventDefault();
            setActiveIdx((i) => (i + 1) % matches.length);
          } else if (e.key === "ArrowUp") {
            e.preventDefault();
            setActiveIdx((i) => (i - 1 + matches.length) % matches.length);
          } else if (e.key === "Enter" || e.key === "Tab") {
            e.preventDefault();
            applySuggestion(matches[activeIdx] ?? matches[0]);
          } else if (e.key === "Escape") {
            e.preventDefault();
            e.stopPropagation();
            setFocused(false);
          }
        }}
        autoCorrect="off"
        autoCapitalize="none"
        spellCheck={false}
        placeholder={placeholder}
        className="w-full rounded-md border border-slate-700/80 bg-slate-900 px-2.5 py-1.5 text-slate-100 placeholder:text-slate-500 focus:border-blue-500 focus:outline-none"
      />
      {matches.length > 0 && (
        <ul
          role="listbox"
          className="absolute top-full right-0 left-0 z-30 mt-1 max-h-52 overflow-y-auto rounded-lg border border-slate-700 bg-slate-900 p-1 shadow-xl"
        >
          {matches.map((s, idx) => (
            <li key={s.email} role="option" aria-selected={idx === activeIdx}>
              <button
                type="button"
                onMouseDown={(e) => e.preventDefault()}
                onMouseEnter={() => setActiveIdx(idx)}
                onClick={() => applySuggestion(s)}
                className={`flex w-full items-center justify-between gap-2 rounded px-2 py-1.5 text-left text-xs ${
                  idx === activeIdx
                    ? "bg-blue-600/25 text-slate-50"
                    : "text-slate-200 hover:bg-slate-800"
                }`}
              >
                <div className="min-w-0 flex-1">
                  <div className="truncate font-medium">
                    {s.display_name || s.email}
                  </div>
                  {s.display_name && (
                    <div className="truncate text-[11px] text-slate-400">
                      {s.email}
                    </div>
                  )}
                </div>
                <span className="shrink-0 rounded bg-slate-800 px-1.5 py-0.5 text-[10px] text-slate-400">
                  {s.source === "address_book" ? "Контакт" : "История"}
                </span>
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

function RecipientCertPicker({
  isOpen,
  onClose,
  smimeCertificates,
  draft,
  onUpdateDraft,
}: {
  isOpen: boolean;
  onClose: () => void;
  smimeCertificates: Array<{
    thumbprint: string;
    email: string;
    display_name: string;
    expiry: string;
    has_private_key: boolean;
  }>;
  draft: {
    to: string;
    cc: string;
    bcc: string;
    protection?: {
      scheme?: string;
      options?: {
        sign?: boolean;
        encrypt?: boolean;
        sign_cert_thumbprint?: string | null;
        recipient_certs?: Record<string, string>;
      };
    };
  };
  onUpdateDraft: (patch: Partial<{
    protection?: {
      scheme?: string;
      options?: {
        sign?: boolean;
        encrypt?: boolean;
        sign_cert_thumbprint?: string | null;
        recipient_certs?: Record<string, string>;
      };
    };
  }>) => void;
}) {
  if (!isOpen) return null;

  const opts = draft.protection?.options ?? { sign: false, encrypt: false, sign_cert_thumbprint: undefined };
  const recipientEmails = [
    ...parseRecipientInput(draft.to),
    ...parseRecipientInput(draft.cc),
    ...parseRecipientInput(draft.bcc),
  ].filter((email) => email.trim().length > 0);

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/50 px-4" role="dialog" aria-modal="true" aria-label="Выбор сертификатов получателей">
      <div className="w-full max-w-2xl max-h-[80vh] rounded-xl border border-slate-700 bg-slate-900 shadow-2xl overflow-hidden flex flex-col">
        <div className="flex items-center justify-between border-b border-slate-800 px-4 py-3">
          <h3 className="text-sm font-semibold text-slate-100">Сертификаты получателей для шифрования S/MIME</h3>
          <button
            type="button"
            onClick={onClose}
            className="rounded-md p-1 text-slate-400 hover:bg-slate-800 hover:text-slate-100"
            aria-label="Закрыть"
          >
            <X className="h-4 w-4" aria-hidden="true" />
          </button>
        </div>
        <div className="flex-1 overflow-y-auto p-4 space-y-4">
          <p className="text-[11px] text-slate-400">
            Для каждого получателя выберите сертификат из хранилища Windows. Сертификат должен содержать email получателя.
          </p>
          {recipientEmails.length === 0 ? (
            <p className="text-amber-300 text-sm">Сначала укажите получателей в полях «Кому», «Копия» или «Скрытая копия».</p>
          ) : (
            <div className="space-y-3">
              {recipientEmails.map((email) => {
                const selectedThumbprint = opts.recipient_certs?.[email] ?? null;
                const matchingCerts = smimeCertificates.filter(
                  (cert) => cert.email.toLowerCase() === email.toLowerCase() && cert.has_private_key === false
                );
                return (
                  <div key={email} className="rounded-lg border border-slate-700 bg-slate-800/50 p-3 space-y-2">
                    <div className="flex items-center justify-between">
                      <span className="font-medium text-slate-100">{email}</span>
                      {matchingCerts.length === 0 && (
                        <span className="text-rose-400 text-[10px]">Сертификат не найден в хранилище</span>
                      )}
                    </div>
                    {matchingCerts.length > 0 && (
                      <div className="space-y-1.5">
                        <label className="block text-[11px] text-slate-300">Выберите сертификат:</label>
                        <div className="space-y-1">
                          <label className="inline-flex items-center gap-2 cursor-pointer">
                            <input
                              type="radio"
                              name={`recipient-cert-${email}`}
                              value=""
                              checked={!selectedThumbprint}
                              onChange={() => onUpdateDraft({
                                protection: {
                                  scheme: "smime",
                                  options: {
                                    ...opts,
                                    recipient_certs: Object.fromEntries(
                                      Object.entries(opts.recipient_certs ?? {}).filter(([k]) => k !== email)
                                    ),
                                  },
                                },
                              })}
                              className="h-3.5 w-3.5 accent-blue-500"
                            />
                            <span className="text-slate-300 text-sm">Не шифровать для этого получателя</span>
                          </label>
                          {matchingCerts.map((cert) => (
                            <label key={cert.thumbprint} className="inline-flex items-center gap-2 cursor-pointer">
                              <input
                                type="radio"
                                name={`recipient-cert-${email}`}
                                value={cert.thumbprint}
                                checked={selectedThumbprint === cert.thumbprint}
                                onChange={() => onUpdateDraft({
                                  protection: {
                                    scheme: "smime",
                                    options: {
                                      ...opts,
                                      recipient_certs: {
                                        ...(opts.recipient_certs ?? {}),
                                        [email]: cert.thumbprint,
                                      },
                                    },
                                  },
                                })}
                                className="h-3.5 w-3.5 accent-blue-500"
                              />
                              <div className="flex-1 min-w-0 text-left text-sm">
                                <p className="text-slate-100 truncate">
                                  {cert.display_name} ({cert.thumbprint.slice(0, 16).toUpperCase()}...)
                                </p>
                                <p className="text-[10px] text-slate-400">
                                  истекает {cert.expiry}
                                </p>
                              </div>
                            </label>
                          ))}
                        </div>
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          )}
        </div>
        <div className="flex justify-end gap-2 border-t border-slate-800 px-4 py-3">
          <button
            type="button"
            onClick={onClose}
            className="rounded-md border border-slate-700 px-3 py-1.5 text-sm font-medium text-slate-300 hover:bg-slate-800"
          >
            Готово
          </button>
        </div>
      </div>
    </div>
  );
}

