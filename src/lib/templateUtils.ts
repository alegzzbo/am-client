import type { ComposerMode, Signature } from "../types/mail";

export interface TemplateContext {
  name: string;
  email: string;
  subject: string;
  accountName: string;
  accountEmail: string;
  date: string;
}

export const TEMPLATE_PLACEHOLDERS: ReadonlyArray<{
  token: string;
  label: string;
}> = [
  { token: "{{name}}", label: "Имя получателя" },
  { token: "{{email}}", label: "Email получателя" },
  { token: "{{subject}}", label: "Тема письма" },
  { token: "{{account_name}}", label: "Ваше имя" },
  { token: "{{account_email}}", label: "Ваш email" },
  { token: "{{date}}", label: "Текущая дата" },
];

export function escapeHtml(input: string): string {
  return input
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

export function plainTextToHtmlParagraphs(text: string): string {
  const normalized = text.replace(/\r\n/g, "\n").trim();
  if (!normalized) return "<p></p>";
  return normalized
    .split(/\n{2,}/)
    .map((block) => `<p>${escapeHtml(block).replace(/\n/g, "<br/>")}</p>`)
    .join("");
}

export function renderTemplateText(
  template: string,
  ctx: TemplateContext,
): string {
  return template
    .replaceAll("{{name}}", ctx.name)
    .replaceAll("{{email}}", ctx.email)
    .replaceAll("{{subject}}", ctx.subject)
    .replaceAll("{{account_name}}", ctx.accountName)
    .replaceAll("{{account_email}}", ctx.accountEmail)
    .replaceAll("{{date}}", ctx.date);
}

export function renderTemplateHtml(
  templateHtml: string,
  fallbackPlain: string,
  ctx: TemplateContext,
): string {
  const safeCtx: TemplateContext = {
    name: escapeHtml(ctx.name),
    email: escapeHtml(ctx.email),
    subject: escapeHtml(ctx.subject),
    accountName: escapeHtml(ctx.accountName),
    accountEmail: escapeHtml(ctx.accountEmail),
    date: escapeHtml(ctx.date),
  };

  if (templateHtml.trim()) {
    return renderTemplateText(templateHtml, safeCtx);
  }
  const renderedPlain = renderTemplateText(fallbackPlain, ctx);
  return plainTextToHtmlParagraphs(renderedPlain);
}

export function resolveDefaultSignature(
  signatures: Signature[],
  mode: ComposerMode,
): Signature | null {
  if (mode === "new") {
    return signatures.find((s) => s.is_default_new) ?? null;
  }
  return signatures.find((s) => s.is_default_reply) ?? null;
}

const SIGNATURE_MARKER_RE =
  /<div[^>]*data-am-signature="true"[^>]*>[\s\S]*?<\/div>/gi;

/**
 * Inserts or replaces the signature block inside draft HTML cleanly without stacking duplicates.
 */
export function applySignatureToDraftHtml(
  bodyHtml: string,
  signature: Signature | null,
): string {
  const stripped = bodyHtml.replace(SIGNATURE_MARKER_RE, "").trimEnd();
  if (!signature) {
    return stripped || "<p></p>";
  }
  const sigContent = signature.body_html.trim()
    ? signature.body_html.trim()
    : plainTextToHtmlParagraphs(signature.body_plain);

  const block = `<div data-am-signature="true"><p>-- </p>${sigContent}</div>`;
  const quoteIdx = stripped.search(/<blockquote\b/i);
  if (quoteIdx >= 0) {
    const beforeQuote = stripped.slice(0, quoteIdx).trimEnd();
    const quotePart = stripped.slice(quoteIdx);
    return `${beforeQuote || "<p></p>"}${block}${quotePart}`;
  }
  return `${stripped || "<p></p>"}${block}`;
}
