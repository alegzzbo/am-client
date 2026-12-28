import type { Node as PmNode } from "@tiptap/pm/model";
import { Selection } from "@tiptap/pm/state";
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

export interface TemplateInsertTarget {
  from: number;
  to: number;
  atBlockBoundary: boolean;
}

const BLOCK_HTML_START_RE =
  /^\s*<(?:p|div|ul|ol|blockquote|pre|h[1-6]|hr|table)\b/i;

function findSignatureBoundary(doc: PmNode): number | null {
  let plainFallback: number | null = null;
  for (let i = 0, offset = 0; i < doc.childCount; i += 1) {
    const child = doc.child(i);
    if (child.type.name === "mailSignature") {
      return offset;
    }
    if (
      plainFallback === null &&
      child.type.name === "paragraph" &&
      (child.textContent === "-- " || child.textContent === "--") &&
      i + 1 < doc.childCount
    ) {
      plainFallback = offset;
    }
    offset += child.nodeSize;
  }
  return plainFallback;
}

/**
 * Ensures template HTML starts with a block element when inserted at document root (depth 0).
 */
export function ensureBlockTemplateHtml(html: string): string {
  const trimmed = html.trim();
  if (!trimmed) return "<p></p>";
  return BLOCK_HTML_START_RE.test(trimmed) ? trimmed : `<p>${trimmed}</p>`;
}

/**
 * Resolves where a template should be inserted so it never lands inside or after the signature.
 */
export function resolveTemplateInsertTarget(
  doc: PmNode,
  selection: { from: number; to: number },
): TemplateInsertTarget {
  const sigBoundary = findSignatureBoundary(doc);
  if (sigBoundary === null) {
    return {
      from: selection.from,
      to: selection.to,
      atBlockBoundary: doc.resolve(selection.from).depth === 0,
    };
  }

  if (
    selection.to < sigBoundary ||
    (selection.from < sigBoundary && selection.to === sigBoundary)
  ) {
    return {
      from: selection.from,
      to: selection.to,
      atBlockBoundary: doc.resolve(selection.from).depth === 0,
    };
  }

  if (selection.from < sigBoundary && selection.to > sigBoundary) {
    if (selection.from === 0) {
      return { from: 0, to: sigBoundary, atBlockBoundary: true };
    }
    const nearBefore = Selection.near(doc.resolve(sigBoundary), -1);
    const clampedTo = Math.max(
      selection.from,
      Math.min(nearBefore.from, sigBoundary),
    );
    return {
      from: selection.from,
      to: clampedTo,
      atBlockBoundary: doc.resolve(selection.from).depth === 0,
    };
  }

  let prevNode: PmNode | null = null;
  let prevOffset = 0;
  for (let i = 0, offset = 0; i < doc.childCount; i += 1) {
    const child = doc.child(i);
    if (offset + child.nodeSize === sigBoundary) {
      prevNode = child;
      prevOffset = offset;
      break;
    }
    offset += child.nodeSize;
  }
  if (
    prevNode &&
    prevNode.isTextblock &&
    !prevNode.type.spec.code &&
    prevNode.childCount === 0
  ) {
    return { from: prevOffset + 1, to: prevOffset + 1, atBlockBoundary: false };
  }
  return { from: sigBoundary, to: sigBoundary, atBlockBoundary: true };
}
