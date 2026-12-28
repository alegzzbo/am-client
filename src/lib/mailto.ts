import { applySignatureToDraftHtml, plainTextToHtmlParagraphs, resolveDefaultSignature } from "./templateUtils.ts";
import type { ComposerDraft, Signature } from "../types/mail";

export function mailtoDraft(href: string, accountId: string, signatures: Signature[]): ComposerDraft | null {
  if (!/^mailto:/i.test(href) || href.length > 65536 || /[\r\n\0]/.test(href)) return null;
  try {
    const url = new URL(href);
    if (url.host || href.startsWith("//", 7)) return null;
    // In mailto URLs '+' is literal, including in addresses. Split before decoding.
    const to = [decodeURIComponent(url.pathname)];
    const cc: string[] = [];
    let subject = "";
    let body = "";
    for (const pair of url.search.slice(1).split("&")) {
      const separator = pair.indexOf("=");
      if (separator < 0) continue;
      const name = decodeURIComponent(pair.slice(0, separator)).toLowerCase();
      const value = decodeURIComponent(pair.slice(separator + 1));
      // Never import hidden recipients, attachments or arbitrary headers from a message.
      if (name === "to") to.push(value);
      if (name === "cc") cc.push(value);
      if (name === "subject") subject = value;
      if (name === "body") body = value.replace(/\r\n?/g, "\n");
    }
    const addresses = [...to, ...cc];
    if ([...addresses, subject].some(field => /[\r\n\0]/.test(field)) || body.includes("\0")) return null;
    const recipients = addresses.flatMap(field => field.split(/[,;]/)).map(s => s.trim()).filter(Boolean);
    if (recipients.some(address => !/^[^\s@<>"]+@[^\s@<>"]+$/.test(address))) return null;
    const join = (fields: string[]) => fields.map(s => s.trim()).filter(Boolean).join(", ");
    const signature = resolveDefaultSignature(signatures.filter(s => s.account_id === accountId), "new");
    return {
      mode: "new", accountId, draftId: null,
      to: join(to), cc: join(cc), bcc: "", subject,
      html: applySignatureToDraftHtml(plainTextToHtmlParagraphs(body), signature),
      inReplyTo: null, references: null,
    };
  } catch {
    return null;
  }
}

// The frame has its own Element constructor. Avoid instanceof checks across windows.
export function bindMailtoLinks(doc: Document, open: (href: string) => void) {
  const onClick = (event: MouseEvent) => {
    const target = event.target as Element | null;
    const anchor = target?.closest?.("a[href], area[href]");
    const href = anchor?.getAttribute("href")?.trim();
    if (!href || !/^mailto:/i.test(href) || event.defaultPrevented) return;
    event.preventDefault();
    if (event.isTrusted && event.button === 0) open(href);
  };
  doc.addEventListener("click", onClick);
  return () => doc.removeEventListener("click", onClick);
}
