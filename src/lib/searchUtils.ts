import type { MessageIndexEntry, QuickFilter } from "../types/mail.ts";

export interface ParsedAddress {
  name?: string | null;
  email: string;
}

export interface ThreadListItem {
  representative: MessageIndexEntry;
  threadCount: number;
  messageIds: string[];
  unreadMessageIds: string[];
  hasUnreadInThread: boolean;
  hasFlaggedInThread: boolean;
  hasPinnedInThread: boolean;
  hasAttachmentsInThread: boolean;
}

export interface SearchOperatorSuggestion {
  label: string;
  token: string;
  hint: string;
}

export const SEARCH_OPERATOR_SUGGESTIONS: SearchOperatorSuggestion[] = [
  { label: "От кого", token: "from:", hint: "from:ivan@example.com" },
  { label: "Кому", token: "to:", hint: "to:team@company.ru" },
  { label: "Тема", token: "subject:", hint: "subject:отчет" },
  { label: "С вложением", token: "has:attachment", hint: "Только с файлами" },
  { label: "PDF", token: "ext:pdf", hint: "По расширению файла" },
  { label: "Имя файла", token: "filename:", hint: "filename:invoice" },
  { label: "Непрочитанные", token: "is:unread", hint: "Только непрочитанные" },
  { label: "С флагом", token: "is:flagged", hint: "Отмеченные флагом" },
  { label: "Тег / метка", token: "tag:", hint: "tag:важно" },
  { label: "Во входящих", token: "in:inbox", hint: "Поиск по папке" },
  { label: "После даты", token: "after:2026-01-01", hint: "ГГГГ-ММ-ДД" },
  { label: "До даты", token: "before:2026-12-31", hint: "ГГГГ-ММ-ДД" },
];

/**
 * Appends or removes an operator token in the search bar cleanly without duplicating whitespace.
 */
export function toggleSearchOperator(query: string, token: string): string {
  const trimmed = query.trim();
  if (!token.endsWith(":")) {
    const parts = trimmed.length > 0 ? trimmed.split(/\s+/) : [];
    const exists = parts.some(
      (p) => p.toLowerCase() === token.toLowerCase(),
    );
    if (exists) {
      return parts
        .filter((p) => p.toLowerCase() !== token.toLowerCase())
        .join(" ");
    }
    return trimmed.length > 0 ? `${trimmed} ${token}` : token;
  }

  return trimmed.length > 0 ? `${trimmed} ${token}` : token;
}

/**
 * Parses `to_addrs_json` / `cc_addrs_json` stored in SQLite into displayable address entries.
 */
export function parseAddressJson(rawJson: string): ParsedAddress[] {
  if (!rawJson || !rawJson.trim()) return [];
  try {
    const parsed: unknown = JSON.parse(rawJson);
    if (!Array.isArray(parsed)) return [];
    const result: ParsedAddress[] = [];
    for (const item of parsed) {
      if (typeof item === "string") {
        const clean = item.trim();
        if (clean) result.push({ email: clean });
      } else if (item && typeof item === "object") {
        const rec = item as Record<string, unknown>;
        const email =
          typeof rec.email === "string"
            ? rec.email.trim()
            : typeof rec.address === "string"
              ? rec.address.trim()
              : "";
        const name = typeof rec.name === "string" ? rec.name.trim() : null;
        if (email || name) {
          result.push({ name: name || null, email });
        }
      }
    }
    return result;
  } catch {
    return [{ email: rawJson.trim() }];
  }
}

/**
 * Extracts a normalized lowercase email address from `"Display Name <user@host>"` or `"user@host"`.
 */
export function extractEmailAddress(fromAddr: string): string {
  const angleMatch = /<([^<>]+)>\s*$/.exec(fromAddr);
  if (angleMatch && angleMatch[1]) {
    return angleMatch[1].trim().toLowerCase();
  }
  return fromAddr.trim().toLowerCase();
}

/**
 * Extracts a compact display name (falling back to email) from a `From` header string.
 */
export function extractSenderDisplay(fromAddr: string): string {
  const trimmed = fromAddr.trim();
  if (!trimmed) return "Без отправителя";
  const angleIdx = trimmed.indexOf("<");
  if (angleIdx > 0) {
    const name = trimmed.slice(0, angleIdx).trim().replace(/^["']|["']$/g, "");
    if (name) return name;
  }
  return extractEmailAddress(trimmed) || trimmed;
}

/**
 * Splits a comma- or semicolon-separated list of recipient addresses entered in the composer.
 */
export function parseRecipientInput(raw: string): string[] {
  const parts: string[] = [];
  let start = 0;
  let quoted = false;
  for (let i = 0; i < raw.length; i++) {
    if (quoted && raw[i] === "\\") { i++; continue; }
    if (raw[i] === '"') quoted = !quoted;
    if (!quoted && /[;,\r\n]/.test(raw[i])) {
      parts.push(raw.slice(start, i).trim());
      start = i + 1;
    }
  }
  parts.push(raw.slice(start).trim());
  return parts.filter(Boolean);
}

export function uniqueRecipients(to: string, cc: string, bcc = "") {
  const seen = new Set<string>();
  const unique = (raw: string) => parseRecipientInput(raw).filter((entry) => {
    const key = extractEmailAddress(entry);
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  });
  return { to: unique(to), cc: unique(cc), bcc: unique(bcc) };
}

/**
 * Groups messages into thread summaries when `threadMode` is enabled, keeping pinned threads
 * at the top and sorting by latest activity timestamp descending.
 */
export function buildThreadList(
  messages: MessageIndexEntry[],
  threadMode: boolean,
): ThreadListItem[] {
  const single = (msg: MessageIndexEntry): ThreadListItem => ({
    representative: msg,
    threadCount: 1,
    messageIds: [msg.id],
    unreadMessageIds: msg.is_read ? [] : [msg.id],
    hasUnreadInThread: !msg.is_read,
    hasFlaggedInThread: msg.is_flagged,
    hasPinnedInThread: msg.is_pinned,
    hasAttachmentsInThread: msg.has_attachments,
  });
  if (!threadMode) return messages.map(single);

  const groups = new Map<string, ThreadListItem>();
  for (const msg of messages) {
    const key = msg.thread_id?.trim() ? msg.thread_id : msg.id;
    const group = groups.get(key);
    if (!group) {
      groups.set(key, single(msg));
      continue;
    }
    group.threadCount++;
    group.messageIds.push(msg.id);
    if (!msg.is_read) {
      group.unreadMessageIds.push(msg.id);
    }
    group.hasUnreadInThread ||= !msg.is_read;
    group.hasFlaggedInThread ||= msg.is_flagged;
    group.hasPinnedInThread ||= msg.is_pinned;
    group.hasAttachmentsInThread ||= msg.has_attachments;
    const current = group.representative;
    if (msg.is_pinned !== current.is_pinned ? msg.is_pinned : msg.date_ts > current.date_ts) {
      group.representative = msg;
    }
  }

  const items = Array.from(groups.values());
  items.sort((a, b) => {
    if (a.hasPinnedInThread !== b.hasPinnedInThread) {
      return a.hasPinnedInThread ? -1 : 1;
    }
    return b.representative.date_ts - a.representative.date_ts;
  });

  return items;
}

export const MESSAGE_ROW_HEIGHT = 86;

// Each block is independently addressable, including the final partial block.
export function previewBlocks(ids: string[], first: number, last: number): string[][] {
  const size = 80;
  const blocks: string[][] = [];
  if (first < 0 || last < first) return blocks;
  for (let start = first - first % size; start <= last && start < ids.length; start += size) {
    blocks.push(ids.slice(start, start + size));
  }
  return blocks;
}

/**
 * Maps a UI quick-filter tab into backend request flags.
 */
export function quickFilterToFlags(filter: QuickFilter): {
  unread_only: boolean;
  flagged_only: boolean;
  with_attachments_only: boolean;
  pinned_only: boolean;
} {
  return {
    unread_only: filter === "unread",
    flagged_only: filter === "flagged",
    with_attachments_only: filter === "attachments",
    pinned_only: filter === "pinned",
  };
}

export function formatMessageDate(unixSecs: number, nowMs = Date.now()): string {
  if (!unixSecs) return "";
  const date = new Date(unixSecs * 1000);
  const now = new Date(nowMs);
  const sameDay =
    date.getFullYear() === now.getFullYear() &&
    date.getMonth() === now.getMonth() &&
    date.getDate() === now.getDate();

  if (sameDay) {
    return date.toLocaleTimeString("ru-RU", {
      hour: "2-digit",
      minute: "2-digit",
    });
  }

  const sameYear = date.getFullYear() === now.getFullYear();
  if (sameYear) {
    return date.toLocaleDateString("ru-RU", {
      day: "numeric",
      month: "short",
    });
  }

  return date.toLocaleDateString("ru-RU", {
    day: "2-digit",
    month: "2-digit",
    year: "2-digit",
  });
}

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} Б`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} КБ`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} МБ`;
}

/**
 * Formats a tag filter query token cleanly, quoting names that contain whitespace.
 */
export function formatTagSearchToken(tagName: string): string {
  const clean = tagName.trim();
  if (!clean) return "";
  return /\s/.test(clean) ? `tag:"${clean.replaceAll('"', "")}"` : `tag:${clean}`;
}

/**
 * Toggles a single ID inside a multi-selection array without duplicates.
 */
export function toggleSelectionId(selected: string[], targetId: string): string[] {
  return selected.includes(targetId)
    ? selected.filter((id) => id !== targetId)
    : [...selected, targetId];
}

/**
 * Computes Shift+Click contiguous range selection across an ordered list of message IDs,
 * merging with any existing selection.
 */
export function computeRangeSelection(
  orderedIds: string[],
  anchorId: string | null,
  targetId: string,
  currentSelected: string[],
): string[] {
  const targetIdx = orderedIds.indexOf(targetId);
  if (targetIdx < 0) return currentSelected;
  const anchorIdx = anchorId ? orderedIds.indexOf(anchorId) : -1;
  if (anchorIdx < 0) {
    return currentSelected.includes(targetId)
      ? currentSelected
      : [...currentSelected, targetId];
  }
  const start = Math.min(anchorIdx, targetIdx);
  const end = Math.max(anchorIdx, targetIdx);
  const merged = new Set(currentSelected);
  for (let i = start; i <= end; i += 1) {
    merged.add(orderedIds[i]);
  }
  return Array.from(merged);
}

/**
 * Extracts the active recipient fragment currently being typed after the last `,` or `;`.
 */
export function extractCurrentRecipientToken(input: string): string {
  const idx = Math.max(input.lastIndexOf(","), input.lastIndexOf(";"));
  return (idx >= 0 ? input.slice(idx + 1) : input).trim();
}

/**
 * Replaces the last comma/semicolon-separated recipient token with the chosen mailbox.
 */
export function replaceLastRecipientToken(
  input: string,
  formattedMailbox: string,
): string {
  const clean = formattedMailbox.trim();
  if (!clean) return input;
  const idx = Math.max(input.lastIndexOf(","), input.lastIndexOf(";"));
  if (idx < 0) {
    return `${clean}, `;
  }
  const prefix = input.slice(0, idx + 1).trimEnd();
  return `${prefix} ${clean}, `;
}

/**
 * Prepends a search query to recent-searches history (deduplicated, bounded).
 */
export function pushRecentSearch(
  recent: string[],
  query: string,
  maxItems = 8,
): string[] {
  const clean = query.trim();
  if (!clean) return recent;
  const lower = clean.toLowerCase();
  const deduped = recent.filter((item) => item.toLowerCase() !== lower);
  return [clean, ...deduped].slice(0, maxItems);
}

const NON_TEXT_OPERATORS = new Set([
  "has",
  "is",
  "in",
  "after",
  "before",
  "ext",
  "tag",
  "label",
]);

/**
 * Extracts user-visible search terms from a smart query for highlighting matches
 * in the message list and reading pane (SPEC.md §9).
 */
export function extractSearchHighlightTerms(rawQuery: string): string[] {
  const trimmed = rawQuery.trim();
  if (!trimmed) return [];

  const terms: string[] = [];
  const tokenRegex = /([a-zA-Z]+:)?(?:"([^"]+)"|(\S+))/g;
  let match: RegExpExecArray | null;
  while ((match = tokenRegex.exec(trimmed)) !== null) {
    const prefix = match[1]?.slice(0, -1).toLowerCase() ?? "";
    const value = (match[2] ?? match[3] ?? "").trim();
    if (!value || value.length < 2) continue;
    if (prefix && NON_TEXT_OPERATORS.has(prefix)) continue;
    const lower = value.toLowerCase();
    if (!terms.some((t) => t.toLowerCase() === lower)) {
      terms.push(value);
    }
  }
  return terms.sort((a, b) => b.length - a.length);
}

export interface HighlightSegment {
  text: string;
  highlighted: boolean;
}

/**
 * Splits plain text into alternating plain and highlighted segments (Unicode case-insensitive).
 */
export function splitTextForHighlight(
  text: string,
  terms: string[],
): HighlightSegment[] {
  if (!text || terms.length === 0) {
    return text ? [{ text, highlighted: false }] : [];
  }
  const escaped = terms
    .filter((t) => t.length >= 2)
    .map((t) => t.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
  if (escaped.length === 0) {
    return [{ text, highlighted: false }];
  }

  const re = new RegExp(`(${escaped.join("|")})`, "giu");
  const parts = text.split(re);
  const segments: HighlightSegment[] = [];
  for (let i = 0; i < parts.length; i += 1) {
    const chunk = parts[i];
    if (!chunk) continue;
    segments.push({ text: chunk, highlighted: i % 2 === 1 });
  }
  return segments;
}
