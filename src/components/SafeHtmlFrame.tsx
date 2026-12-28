import { useEffect, useMemo, useRef, useState } from "react";
import { ImageOff } from "lucide-react";

import { bindMailtoLinks } from "../lib/mailto";
import { buildSafeEmailSrcDoc } from "../lib/htmlSanitizer";
import { normalizeCid, previewType } from "../lib/attachmentUtils";
import { mailApi } from "../lib/tauriApi";
import type { Attachment } from "../types/mail";

interface SafeHtmlFrameProps {
  messageId: string;
  attachments: Pick<Attachment, "id" | "filename" | "content_type" | "content_id">[];
  loadPart?: (id: string) => Promise<ArrayBuffer>;
  senderEmail: string;
  html: string;
  allowExternalImages: boolean;
  originalColors: boolean;
  highlightTerms?: string[];
  onAllowForMessage: () => void;
  onAllowForSender: () => void;
  onMailto: (href: string) => void;
  onEscape?: () => void;
}

export function SafeHtmlFrame({
  messageId,
  attachments,
  loadPart = mailApi.attachmentBytes,
  senderEmail,
  html,
  allowExternalImages,
  originalColors,
  highlightTerms = [],
  onAllowForMessage,
  onAllowForSender,
  onMailto,
  onEscape,
}: SafeHtmlFrameProps) {
  const iframeRef = useRef<HTMLIFrameElement | null>(null);
  const [frameHeight, setFrameHeight] = useState(420);
  const imageUrls = useRef(new Set<string>());
  const onMailtoRef = useRef(onMailto);
  onMailtoRef.current = onMailto;
  const onEscapeRef = useRef(onEscape);
  onEscapeRef.current = onEscape;
  const frameCleanupRef = useRef<(() => void) | null>(null);

  const { srcDoc, blockedExternalImages } = useMemo(
    () => buildSafeEmailSrcDoc(html, allowExternalImages, highlightTerms, originalColors),
    [html, allowExternalImages, highlightTerms, originalColors],
  );

  const syncHeight = () => {
    const iframe = iframeRef.current;
    if (!iframe) return;
    try {
      const doc = iframe.contentDocument;
      if (!doc) return;
      const bodyHeight = doc.body?.scrollHeight ?? 0;
      setFrameHeight(Math.max(240, bodyHeight + 2));
    } catch {
      // Fallback height if sandbox prevents DOM measurement.
      setFrameHeight(520);
    }
  };

  const bindFrameEvents = (doc: Document) => {
    frameCleanupRef.current?.();
    const handleKeyDown = (event: KeyboardEvent) => {
      if (
        event.key !== "Escape" ||
        event.isComposing ||
        event.defaultPrevented ||
        event.ctrlKey ||
        event.metaKey ||
        event.altKey ||
        event.shiftKey ||
        !onEscapeRef.current
      ) {
        return;
      }
      event.preventDefault();
      onEscapeRef.current();
    };
    const unbindMailto = bindMailtoLinks(doc, href => onMailtoRef.current(href));
    doc.addEventListener("keydown", handleKeyDown);
    frameCleanupRef.current = () => {
      unbindMailto();
      doc.removeEventListener("keydown", handleKeyDown);
    };
  };

  const loadInlineImages = () => {
    syncHeight();
    let doc: Document | null = null;
    try {
      doc = iframeRef.current?.contentDocument ?? null;
    } catch {
      return;
    }
    if (!doc) return;
    bindFrameEvents(doc);
    const pending = new Map<string, Promise<string>>();
    for (const img of Array.from(doc.images)) {
      const src = img.getAttribute("src")?.trim() ?? "";
      if (!/^cid:/i.test(src)) continue;
      const cid = normalizeCid(src);
      const att = attachments.find((a) => a.content_id && normalizeCid(a.content_id) === cid);
      if (!att || !previewType(att).startsWith("image/")) continue;
      let request = pending.get(att.id);
      if (!request) {
        request = loadPart(att.id).then((bytes) => {
          if (iframeRef.current?.contentDocument !== doc) return "";
          const url = URL.createObjectURL(new Blob([bytes], { type: previewType(att) }));
          imageUrls.current.add(url);
          return url;
        });
        pending.set(att.id, request);
      }
      void request.then((url) => {
        if (!url) return;
        img.removeAttribute("srcset");
        img.onload = syncHeight;
        img.src = url;
      }).catch(() => { img.alt = "Не удалось загрузить " + att.filename; });
    }
  };

  useEffect(() => {
    const urls = imageUrls.current;
    return () => {
      urls.forEach((url) => URL.revokeObjectURL(url));
      urls.clear();
    };
  }, [srcDoc, messageId]);

  useEffect(() => {
    setFrameHeight(420);
  }, [messageId, allowExternalImages]);

  useEffect(() => {
    return () => {
      frameCleanupRef.current?.();
      frameCleanupRef.current = null;
    };
  }, []);

  return (
    <div className="flex flex-col gap-2">
      {!allowExternalImages && blockedExternalImages > 0 && (
        <div
          role="status"
          className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-amber-500/30 bg-amber-500/10 px-3 py-2 text-xs text-amber-200"
        >
          <div className="flex items-center gap-2">
            <ImageOff className="h-4 w-4 shrink-0 text-amber-400" aria-hidden="true" />
            <span>
              Внешние изображения ({blockedExternalImages}) заблокированы для защиты приватности.
            </span>
          </div>
          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={onAllowForMessage}
              className="rounded-md bg-amber-500/20 px-2.5 py-1 font-medium text-amber-100 transition hover:bg-amber-500/35"
            >
              Показать изображения
            </button>
            {senderEmail && (
              <button
                type="button"
                onClick={onAllowForSender}
                className="rounded-md border border-amber-500/35 px-2.5 py-1 font-medium text-amber-200 transition hover:bg-amber-500/20"
              >
                Всегда для {senderEmail}
              </button>
            )}
          </div>
        </div>
      )}

      <iframe
        ref={iframeRef}
        title="Содержимое письма"
        sandbox="allow-same-origin"
        srcDoc={srcDoc}
        key={messageId}
        onLoad={loadInlineImages}
        style={{ height: `${frameHeight}px` }}
        className="w-full rounded-lg border border-slate-800 bg-[#0b1120]"
      />
    </div>
  );
}
