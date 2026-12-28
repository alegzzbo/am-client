import type { ComposerDraft, MessageDetail, SendEmailRequest } from "../types/mail";

export function messageFromWindow(label: string): string | null {
  return /^message-([A-Za-z0-9_-]{1,128})$/.exec(label)?.[1] ?? null;
}

export function shouldOpenSeparate(readerId: string | null, composing: boolean, id: string) {
  return readerId !== id && (Boolean(readerId) || composing);
}

// Keep an unread result under the pointer long enough to receive a double click.
export function readDelay(readerId: string | null, unreadOnly: boolean, query: string) {
  return !readerId && (unreadOnly || /(?:^|\s)is:unread(?:\s|$)/i.test(query)) ? 650 : 0;
}

export function hasCalendarData(detail: MessageDetail | null) {
  return Boolean(detail?.body?.text_plain?.includes("BEGIN:VCALENDAR") ||
    detail?.attachments.some(file => file.is_downloaded && (
      /^(text\/calendar|application\/ics)/i.test(file.content_type) || /\.ics$/i.test(file.filename)
    )));
}

// Keep the already loaded File data in memory only for the undo interval.
export function undoDraft(draft: ComposerDraft, sent: SendEmailRequest): ComposerDraft {
  return {
    ...draft,
    accountId: sent.account_id,
    protection: sent.protection ?? draft.protection,
    draftId: sent.draft_message_id ?? draft.draftId,
    html: sent.email.text_html ?? draft.html,
    attachments: sent.email.attachments,
    requestReadReceipt: Boolean(sent.email.read_receipt_to),
  };
}

export type DraftCloseAction = "discard" | "save" | "close";

export async function finishDraft(action: DraftCloseAction, draft: {
  pending: Promise<string | null> | null;
  lastId: () => string | null;
  dirty: boolean;
  hasContent: boolean;
  save: () => Promise<string | null>;
  discard: (id: string) => Promise<void>;
}) {
  // A first autosave can assign the ID while the editor is closing.
  const saved = await draft.pending;
  const id = saved ?? draft.lastId();
  if (action === "discard") {
    if (id) await draft.discard(id);
    return;
  }
  const retry = draft.pending !== null && !saved;
  if (draft.dirty || retry || (action === "save" && !id)) {
    if ((draft.hasContent || id) && !(await draft.save())) {
      throw new Error("Черновик не сохранён. Повторите попытку.");
    }
  }
}

export type EscapeAction = "none" | "close_composer" | "close_reader_window";

export interface EscapeContext {
  key: string;
  isComposing?: boolean;
  defaultPrevented?: boolean;
  ctrlKey?: boolean;
  metaKey?: boolean;
  altKey?: boolean;
  shiftKey?: boolean;
  hasBlockingOverlay: boolean;
  isComposerOpen: boolean;
  readerId: string | null;
}

export function resolveEscapeAction(ctx: EscapeContext): EscapeAction {
  if (
    ctx.key !== "Escape" ||
    ctx.isComposing ||
    ctx.defaultPrevented ||
    ctx.ctrlKey ||
    ctx.metaKey ||
    ctx.altKey ||
    ctx.shiftKey ||
    ctx.hasBlockingOverlay
  ) {
    return "none";
  }
  if (ctx.isComposerOpen) return "close_composer";
  if (ctx.readerId) return "close_reader_window";
  return "none";
}
