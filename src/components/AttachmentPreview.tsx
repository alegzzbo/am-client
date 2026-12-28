import { useEffect, useRef, useState } from "react";
import { Download, ExternalLink, X } from "lucide-react";
import { formatCommandError, mailApi } from "../lib/tauriApi";
import { previewType } from "../lib/attachmentUtils";
import type { AttachedEmail, Attachment } from "../types/mail";
import { SafeHtmlFrame } from "./SafeHtmlFrame";
import { CopyAttachment } from "./CopyAttachment";

export function AttachmentPreview({ file, initialError, onClose, onMailto }: {
  onMailto: (href: string) => string | null;
  file: Pick<Attachment, "id" | "content_type" | "filename">; initialError: string; onClose: () => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [url, setUrl] = useState("");
  const [error, setError] = useState(initialError);
  const [text, setText] = useState("");
  const [mail, setMail] = useState<AttachedEmail | null>(null);
  const [showImages, setShowImages] = useState(false);
  const type = previewType(file);
  const isEmail = type === "message/rfc822";
  const saveOnly = type === "application/octet-stream" || Boolean(initialError);
  const [opening, setOpening] = useState(false);
  const [openError, setOpenError] = useState("");
  const openWindows = async (index?: number) => {
    setOpenError("");
    setOpening(true);
    try { await mailApi.openAttachment(file.id, index); }
    catch (err) { setOpenError(formatCommandError(err)); }
    finally { setOpening(false); }
  };
  const saveFile = async (filename: string, index?: number) => {
    try {
      const data = await mailApi.attachmentBytes(file.id, index);
      const link = document.createElement("a");
      const href = URL.createObjectURL(new Blob([data], { type: "application/octet-stream" }));
      link.href = href;
      link.download = filename;
      link.click();
      setTimeout(() => URL.revokeObjectURL(href), 5000);
    } catch (e) {
      setError(formatCommandError(e));
    }
  };
  useEffect(() => {
    dialog.current?.showModal();
    if (saveOnly) return;
    let active = true;
    if (isEmail) {
      void mailApi.previewAttachedEmail(file.id).then((email) => {
        if (active) setMail(email);
      }).catch((e) => { if (active) setError(formatCommandError(e)); });
      return () => { active = false; };
    }
    let objectUrl = "";
    void mailApi.attachmentBytes(file.id).then((data) => {
      if (!active) return;
      objectUrl = URL.createObjectURL(new Blob([data], { type }));
      setUrl(objectUrl);
      if (type === "text/plain") setText(new TextDecoder().decode(data.slice(0, 256000)));
    }).catch((e) => { if (active) setError(formatCommandError(e)); });
    return () => {
      active = false;
      if (objectUrl) URL.revokeObjectURL(objectUrl);
    };
  }, [file.id, type, isEmail, saveOnly]);

  return (
    <dialog ref={dialog} onCancel={onClose} aria-label="Просмотр вложения"
      onClick={(event) => { if (event.target === event.currentTarget) onClose(); }}
      className="m-auto w-[86vw] max-w-5xl rounded-xl border border-slate-700 bg-slate-900 text-sm text-slate-100 backdrop:bg-black/60">
      <header className="flex items-center gap-4 border-b border-slate-700 p-3">
        <span className="mr-auto truncate">{file.filename}</span>
        <CopyAttachment file={file} id={file.id}/>
        <button type="button" disabled={opening} className="flex shrink-0 items-center gap-1 text-blue-300"
          onClick={() => void openWindows()}>
          <ExternalLink size={16}/> {opening ? "Открываем…" : "Открыть в Windows"}
        </button>
        {(isEmail || saveOnly || (error && !url)) && <button className="flex items-center gap-1 text-blue-300"
          onClick={() => void saveFile(file.filename)}>
          <Download size={16}/>Сохранить{isEmail && " .eml"}
        </button>}
        {url && <a className="flex items-center gap-1 text-blue-300" href={url} download={file.filename}>
          <Download size={16}/>Сохранить
        </a>}
        <button type="button" aria-label="Закрыть вложение" onClick={onClose}><X size={18}/></button>
      </header>
      {error && <p role="alert" className="p-6 text-rose-200">{error}</p>}
      {openError && <p role="alert" className="p-3 text-rose-200">{openError}</p>}
      {mail ? (
        <article className="max-h-[75vh] space-y-3 overflow-auto bg-slate-950 p-5 break-words">
          <h2 className="text-lg font-semibold">{mail.subject || "(Без темы)"}</h2>
          <div className="space-y-1 text-xs text-slate-300">
            <p>От кого: {mail.from_display}</p>
            <p>Кому: {mail.to.map((a) => a.email).join(", ")}</p>
            {mail.cc.length > 0 && <p>Копия: {mail.cc.map((a) => a.email).join(", ")}</p>}
            {mail.date_ts != null && <p>{new Date(mail.date_ts * 1000).toLocaleString("ru-RU")}</p>}
          </div>
          {mail.attachments.length > 0 && <div className="flex flex-wrap gap-2">
            {mail.attachments.map((part, i) => (
              <div key={i} className="flex max-w-full gap-1">
              <CopyAttachment file={part} id={file.id} index={i}/>
              <button type="button" className="text-blue-300" title="Открыть в Windows"
                disabled={opening} onClick={() => void openWindows(i)}><ExternalLink size={15}/></button>
              <button type="button" className="flex min-w-0 items-center gap-2 rounded-md border border-slate-700 px-2 py-1 text-xs text-blue-300 hover:bg-slate-800"
                title={"Сохранить " + part.filename} onClick={() => void saveFile(part.filename, i)}>
                <Download size={14}/><span className="truncate">{part.filename}</span>
              </button>
              </div>
            ))}
          </div>}
          {mail.text_html ? <SafeHtmlFrame messageId={file.id} html={mail.text_html}
            attachments={mail.attachments.map((part, i) => ({ ...part, id: String(i) }))}
            loadPart={(id) => mailApi.attachmentBytes(file.id, Number(id))}
            allowExternalImages={showImages} onAllowForMessage={() => setShowImages(true)}
            onMailto={href => {
              const problem = onMailto(href);
              if (problem) setOpenError(problem);
              else onClose();
            }}
            senderEmail="" onAllowForSender={() => {}} originalColors={false} onEscape={onClose} />
            : <pre className="font-sans whitespace-pre-wrap">{mail.text_plain}</pre>}
        </article>
      ) : error ? null
        : saveOnly ? <p className="p-6">Для этого формата нет предпросмотра. Сохраните файл, чтобы открыть его.</p>
        : !url ? <p className="p-6">Загрузка вложения…</p>
        : type.startsWith("image/") ? <img src={url} alt={file.filename} className="mx-auto max-h-[75vh] object-contain" />
        : type === "application/pdf" ? <iframe title={file.filename} src={url} className="h-[75vh] w-full" />
        : type === "text/plain" ? <pre className="max-h-[75vh] overflow-auto p-4 whitespace-pre-wrap">{text}</pre>
        : <p className="p-6">Сохраните файл, чтобы открыть его в подходящей программе.</p>}
    </dialog>
  );
}
