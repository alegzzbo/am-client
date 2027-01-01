import test from "node:test";
import { Virtualizer } from "@tanstack/react-virtual";
import { parseSettings, readBackup } from "../settingsFile.ts";
import { defaultWidths, fitWidths, resizeWidths } from "../paneLayout.ts";

test("pane layout keeps the reader visible and restores preferred widths", () => {
  for (const preferred of [defaultWidths, { sidebar: 400, list: 620 }, { sidebar: 180, list: 260 }]) {
    for (const width of [900, 1024, 1280, 1366, 1920]) {
      const visible = fitWidths(width, preferred);
      for (const panes of [visible, resizeWidths(width, visible, "sidebar", 600), resizeWidths(width, visible, "list", 800)]) {
        assert.ok(panes.sidebar >= 180 && panes.list >= 260);
        assert.ok(width - panes.sidebar - panes.list - 8 >= 400);
        assert.deepEqual(fitWidths(width, panes), panes);
      }
    }
    assert.deepEqual(fitWidths(1920, preferred), preferred);
  }
  assert.deepEqual(fitWidths(1366, { sidebar: NaN, list: Infinity }), defaultWidths);
});

test("backup import rejects empty and oversized files before reading them", async () => {
  for (const size of [0, 96 * 1024 * 1024 + 1]) {
    const file = { size, text: () => assert.fail("should not read file") } as unknown as File;
    await assert.rejects(readBackup(file), /пуст|96 МБ/);
  }
  const file = new File(["encrypted-payload"], "test.ambackup");
  assert.equal(await readBackup(file), "encrypted-payload");
  assert.throws(() => parseSettings("encrypted-payload"));
});

test("settings import validates file type, profile ports and required sections", () => {
  const file = {
    format: "am-client-settings-v1", preferences: { scope_id: "global" },
    accounts: [{ email: "u@example.org", display_name: "Тест", imap_host: "mail", imap_port: 993,
      smtp_host: "mail", smtp_port: 465, auth_type: "password" }],
    folders: [], rules: [], templates: [], signatures: [], actions: [], searches: [],
  };
  assert.deepEqual(parseSettings("\uFEFF" + JSON.stringify(file)), file);
  assert.throws(() => parseSettings("{}"));
  assert.throws(() => parseSettings(JSON.stringify({ ...file, rules: null })));
  assert.throws(() => parseSettings(JSON.stringify({ ...file, format: "other" })));
  file.accounts[0].imap_port = 70000;
  assert.throws(() => parseSettings(JSON.stringify(file)));
});
import assert from "node:assert/strict";
import { draggedIds, droppedIds } from "../messageDrag.ts";
import { buildReplyRecipients, finishDraft, hasActiveOutgoingSend, hasCalendarData, messageFromWindow, readDelay, resolveAutoMarkRead, resolveEscapeAction, resolveToolbarReadToggle, shouldOpenSeparate, undoDraft } from "../reader.ts";
import { useMailStore } from "../../store/useMailStore.ts";

test("cancel waits for the first autosave and discards its draft without another save", async () => {
  const deleted: string[] = [];
  const draft = {
    pending: null, lastId: () => null, dirty: true, hasContent: true,
    save: async () => assert.fail("cancel must not save"),
    discard: async (id: string) => { deleted.push(id); },
  };
  await finishDraft("discard", draft);
  assert.deepEqual(deleted, []);
  let saved!: (id: string) => void;
  const pending = new Promise<string>(resolve => { saved = resolve; });
  const result = finishDraft("discard", { ...draft, pending });
  assert.deepEqual(deleted, []);
  saved("autosaved");
  await result;
  assert.deepEqual(deleted, ["autosaved"]);
  await assert.rejects(finishDraft("discard", {
    ...draft, lastId: () => "existing", discard: async () => { throw new Error("busy"); },
  }), /busy/);
});

test("save keeps a clean autosave, flushes later edits once, and reports write failures", async () => {
  let saves = 0;
  const draft = {
    pending: Promise.resolve("existing"), lastId: () => null, dirty: false, hasContent: true,
    save: async () => { saves++; return "existing"; },
    discard: async () => assert.fail("save must not discard"),
  };
  await finishDraft("save", draft);
  assert.equal(saves, 0);
  await finishDraft("save", { ...draft, dirty: true });
  assert.equal(saves, 1);
  await assert.rejects(finishDraft("save", {
    ...draft, pending: Promise.resolve(null), save: async () => null,
  }), /не сохранён/);
});

test("opening mail waits for draft saving, keeps the last click and preserves edits on failure", async () => {
  const store = useMailStore.getState();
  const draft = {
    mode: "new" as const, accountId: "a", draftId: null, to: "", cc: "", bcc: "",
    subject: "unsaved", html: "<p>text</p>", inReplyTo: null, references: null,
  };
  store.openForReading("original");
  store.openComposer(draft);
  store.openForReading("first");
  const changes = {
    pending: null, lastId: () => null, dirty: true, hasContent: true,
    discard: async () => assert.fail("navigation must not discard the draft"),
  };
  await assert.rejects(finishDraft("save", { ...changes, save: async () => null }), /не сохранён/);
  store.cancelReadAfterSave();
  assert.equal(useMailStore.getState().composer, draft);
  assert.equal(useMailStore.getState().readAfterSave, null);
  assert.equal(useMailStore.getState().selectedMessageId, "original");

  store.openForReading("first");
  let saved!: (id: string) => void;
  const pending = new Promise<string>(resolve => { saved = resolve; });
  const closing = finishDraft("save", { ...changes, save: () => pending }).then(store.closeComposer);
  store.openForReading("second");
  assert.equal(useMailStore.getState().selectedMessageId, "original");
  saved("draft");
  await closing;
  assert.equal(useMailStore.getState().composer, null);
  assert.equal(useMailStore.getState().selectedMessageId, "second");
  assert.equal(useMailStore.getState().selectionAnchorId, "second");
  assert.equal(useMailStore.getState().readAfterSave, null);
  store.setSelectedMessage(null);
});

test("detached readers and notification navigation preserve the current message", () => {
  assert.equal(messageFromWindow("main"), null);
  assert.equal(messageFromWindow("message-a_1-2"), "a_1-2");
  assert.equal(messageFromWindow("message-../xyz"), null);
  assert.equal(shouldOpenSeparate(null, false, "next"), false);
  assert.equal(shouldOpenSeparate(null, true, "next"), true);
  assert.equal(shouldOpenSeparate("held", false, "next"), true);
  assert.equal(shouldOpenSeparate("held", false, "held"), false);
  assert.equal(hasCalendarData(null), false);
});

test("only unread lists need a pause before marking a preview as read", () => {
  assert.ok(readDelay(null, true, "") >= 500);
  assert.ok(readDelay(null, false, "Венюк IS:UNREAD") >= 500);
  assert.equal(readDelay(null, false, "subject:hello"), 0);
  assert.equal(readDelay("abc", true, "is:unread"), 0);
});

test("undo restores the queued sender, draft id, files and receipt request", () => {
  const files = [{filename: "test.txt", content_type: "text/plain", data: [1,2]}];
  const draft = undoDraft({
    mode: "reply", accountId: "a", draftId: null, to: "a@example.org", cc: "", bcc: "",
    subject: "hello", html: "", inReplyTo: null, references: null,
  }, {
    protection: { scheme: "pgp", options: { sign: true, encrypt: true } },
    account_id: "a", draft_message_id: "m", email: {
      from: "b@example.org", to: ["a@example.org"], cc: [], bcc: [], subject: "hello",
      text_html: "<p>text</p>", attachments: files, read_receipt_to: "b@example.org",
    },
  });
  assert.equal(draft.draftId, "m");
  assert.deepEqual(draft.protection, { scheme: "pgp", options: { sign: true, encrypt: true } });
  assert.equal(draft.html, "<p>text</p>");
  assert.equal(draft.accountId, "a");
  assert.equal(draft.attachments, files);
  assert.equal(draft.requestReadReceipt, true);
});

test("a late undo never overwrites a newer reply", () => {
  const { openComposer, restoreCancelledDraft, closeComposer } = useMailStore.getState();
  const draft = {
    mode: "reply" as const, accountId: "a", draftId: null, to: "", cc: "", bcc: "",
    subject: "current", html: "<p>text</p>", inReplyTo: null, references: null,
  };
  openComposer(draft);
  const session = useMailStore.getState().composerSession;
  restoreCancelledDraft({ ...draft, subject: "cancelled" });
  assert.equal(useMailStore.getState().composer, draft);
  closeComposer();
  assert.equal(useMailStore.getState().composer?.subject, "cancelled");
  assert.ok(useMailStore.getState().composerSession > session);
  closeComposer();
  assert.equal(useMailStore.getState().composer, null);
});

test("folder drops move only visible selected messages outside the destination", () => {
  const rows = [{id: "a", folder_id: "f"}, {id: "b", folder_id: "g"}];
  assert.deepEqual(draggedIds("b", ["a"]), ["b"]);
  assert.deepEqual(draggedIds("a", ["a", "b"]), ["a","b"]);
  assert.deepEqual(droppedIds('["a","b","z","a"]', rows, ["g"]), ["a"]);
  assert.deepEqual(droppedIds('["a","b"]', rows, ["g","f"]), []);
  assert.deepEqual(droppedIds("not JSON", rows, []), []);
});
import { normalizeCid, opensInWindows, previewType } from "../attachmentUtils.ts";
import { mailboxViews, senderAddress } from "../mailboxView.ts";

test("sender mailbox and grouped server folders", () => {
  assert.equal(senderAddress("support@example.org", "support@example.org"), "support@example.org");
  assert.equal(senderAddress("a@example.org", "Иван"), "Иван <a@example.org>");
  const folder = { id:"s", account_id:"a", name:"Отправленные", remote_name:"Sent", folder_type:"sent" as const,
    unread_count:1, uid_validity:1, last_synced_uid:3 };
  const views = mailboxViews([
    folder,
    {...folder, id:"s2", name:"Отправленные (2)", remote_name:"Отправленные"},
    {...folder, id:"s3", name:"Отправленные · Архив", remote_name:"Archive/Sent"},
    {...folder, id:"sp1", name:"Спам", remote_name:"Junk", folder_type:"spam" as const, unread_count:2},
    {...folder, id:"sp2", name:"Спам (2)", remote_name:"Нежелательная почта", folder_type:"spam" as const, unread_count:3},
    {...folder, id:"tr2", name:"Корзина (2)", remote_name:"Trash", folder_type:"trash" as const, unread_count:0, is_favorite:true},
    {...folder, id:"tr1", name:"Корзина", remote_name:"Удаленные элементы", folder_type:"trash" as const, unread_count:1},
    {...folder, id:"tr3", name:"Корзина · Архив", remote_name:"Archive/Trash", folder_type:"trash" as const, unread_count:0},
    {...folder, id:"c1", name:"Проекты", remote_name:"Projects", folder_type:"custom" as const, unread_count:0},
    {...folder, id:"c2", name:"Проекты (2)", remote_name:"Projects2", folder_type:"custom" as const, unread_count:0},
  ]);
  assert.equal(views.length, 7);
  assert.deepEqual(views[0].memberIds, ["s","s2"]);
  assert.equal(views[0].unread_count, 2);
  assert.equal(views[1].name, "Отправленные · Архив");
  assert.equal(views[2].name, "Спам");
  assert.deepEqual(views[2].memberIds, ["sp1","sp2"]);
  assert.equal(views[2].unread_count, 5);
  assert.equal(views[3].name, "Корзина");
  assert.deepEqual(views[3].memberIds, ["tr2","tr1"]);
  assert.equal(views[3].unread_count, 1);
  assert.equal(views[3].is_favorite, true);
  assert.equal(views[4].name, "Корзина · Архив");
  assert.equal(views[5].name, "Проекты");
  assert.equal(views[6].name, "Проекты (2)");
});

test("inline parts match percent-encoded CID references and only safe types get previews", () => {
  assert.ok(opensInWindows("Схема.VSD") && opensInWindows("Визио.vsdx"));
  assert.ok(!opensInWindows("file.vsd.exe") && !opensInWindows("file.xlsm") && !opensInWindows("picture.jpg"));
  assert.equal(normalizeCid("CID:Logo%40example.org"), normalizeCid("<logo@example.org>"));
  assert.equal(previewType({filename: "Photo.JPG", content_type: "application/octet-stream"}), "image/jpeg");
  assert.equal(previewType({filename: "file.html", content_type: "text/html"}), "application/octet-stream");
  assert.equal(previewType({filename: "Запрос.EML", content_type: "application/octet-stream"}), "message/rfc822");
  assert.equal(previewType({filename: "file", content_type: "message/rfc822; name=x"}), "message/rfc822");
});

import {
  formatEventDateTimeRange,
  groupEventsByDay,
  rsvpLabel,
} from "../calendarUtils.ts";
import {
  FALLBACK_PROVIDERS,
  buildRedirectUriPreview,
  extractEmailDomain,
  formatOAuthResultSummary,
  formatProviderSecuritySummary,
  hasOAuthClientId,
  isProviderOAuthReady,
  matchProviderFromList,
} from "../providerHelpers.ts";
import {
  classifyAttachmentCategory,
  filterCommandPaletteItems,
  type CommandPaletteItem,
} from "../commandPalette.ts";
import { buildSafeEmailSrcDoc } from "../htmlSanitizer.ts";
import {
  buildThreadList,
  MESSAGE_ROW_HEIGHT,
  previewBlocks,
  computeRangeSelection,
  extractCurrentRecipientToken,
  extractEmailAddress,
  extractSearchHighlightTerms,
  extractSenderDisplay,
  formatBytes,
  formatTagSearchToken,
  parseAddressJson,
  parseRecipientInput,
  uniqueRecipients,
  pushRecentSearch,
  quickFilterToFlags,
  replaceLastRecipientToken,
  splitTextForHighlight,
  toggleSearchOperator,
  toggleSelectionId,
} from "../searchUtils.ts";

test("template recipients keep existing addresses and avoid duplicate delivery", () => {
  assert.deepEqual(uniqueRecipients('"Иванов, Иван" <a@test.ru>; b@test.ru, A@test.ru',
    "c@test.ru\nB@test.ru; d@test.ru", "e@test.ru; c@test.ru"), {
    to: ['"Иванов, Иван" <a@test.ru>', "b@test.ru"], cc: ["c@test.ru", "d@test.ru"], bcc: ["e@test.ru"],
  });
});
import {
  applySignatureToDraftHtml,
  ensureBlockTemplateHtml,
  renderTemplateHtml,
  renderTemplateText,
  resolveDefaultSignature,
  resolveTemplateInsertTarget,
} from "../templateUtils.ts";
import {
  filterTasksByTab,
  isTaskOverdue,
  priorityLabel,
} from "../workspaceUtils.ts";
import type {
  CalendarEvent,
  MessageHeader,
  Signature,
  TaskItem,
} from "../../types/mail.ts";

function makeMessage(overrides: Partial<MessageHeader> = {}): MessageHeader {
  return {
    id: "m1",
    account_id: "acc1",
    folder_id: "fld1",
    remote_uid: 1,
    message_id_header: "<m1@example.com>",
    in_reply_to: null,
    references_header: null,
    thread_id: "t1",
    subject: "Test",
    from_addr: "Иван Петров <ivan@example.ru>",
    to_addrs_json: "[]",
    cc_addrs_json: "[]",
    date_ts: 1_770_000_000,
    snippet: "Snippet",
    is_read: false,
    is_flagged: false,
    is_pinned: false,
    snoozed_until_ts: null,
    has_attachments: false,
    raw_size: 100,
    crypto_scheme: 0,
    is_signed: false,
    is_encrypted: false,
    signature_state: 0,
    signature_summary: "",
    ...overrides,
  };
}

test("toggleSearchOperator toggles boolean operators and appends prefix operators", () => {
  assert.equal(toggleSearchOperator("", "has:attachment"), "has:attachment");
  assert.equal(
    toggleSearchOperator("договор has:attachment", "has:attachment"),
    "договор",
  );
  assert.equal(
    toggleSearchOperator("договор", "from:"),
    "договор from:",
  );
});

test("address parsing and recipient splitting handle Cyrillic and mixed formats", () => {
  assert.equal(
    extractEmailAddress("Иван Петров <Ivan@Example.RU>"),
    "ivan@example.ru",
  );
  assert.equal(
    extractSenderDisplay('"Мария Сидорова" <maria@example.org>'),
    "Мария Сидорова",
  );
  assert.deepEqual(
    parseRecipientInput("a@b.com, c@d.com; e@f.com , "),
    ["a@b.com", "c@d.com", "e@f.com"],
  );
  assert.deepEqual(
    parseAddressJson('[{"name":"Анна","email":"anna@test.ru"},"bob@test.ru"]'),
    [
      { name: "Анна", email: "anna@test.ru" },
      { email: "bob@test.ru" },
    ],
  );
  assert.equal(formatBytes(512), "512 Б");
  assert.equal(formatBytes(2048), "2.0 КБ");
});

test("one jump to the bottom reaches the last row without fetching intervening blocks", () => {
  const messages = Array.from({ length: 20_003 }, (_, i) =>
    makeMessage({ id: String(i), thread_id: String(Math.floor(i / 2)), date_ts: 20_003 - i }));
  for (const threaded of [false, true]) {
    const ids = buildThreadList(messages, threaded).map(item => item.representative.id);
    assert.equal(ids.length, threaded ? 10_002 : 20_003);
    const height = 768;
    const atOffset = (initialOffset: number) => new Virtualizer({
      count: ids.length, estimateSize: () => MESSAGE_ROW_HEIGHT, overscan: 10,
      getScrollElement: () => null, initialRect: { width: 370, height }, initialOffset,
      observeElementRect: () => {}, observeElementOffset: () => {}, scrollToFn: () => {},
    });
    const total = atOffset(0).getTotalSize();
    const end = atOffset(total - height);
    const rows = end.getVirtualItems();
    const last = rows[rows.length - 1];
    assert.equal(last.index, ids.length - 1);
    assert.equal(last.end, total);
    const requested = previewBlocks(ids, rows[0].index, last.index).flat();
    assert.equal(requested[requested.length - 1], "20002");
    assert.ok(requested.length <= 160);
    assert.equal(end.getTotalSize(), total);
  }
  assert.deepEqual(previewBlocks([], -1, -1), []);
});

test("buildThreadList groups messages by thread_id and orders pinned threads first", () => {
  const messages: MessageHeader[] = [
    makeMessage({ id: "m1", thread_id: "t1", date_ts: 100, is_read: true }),
    makeMessage({
      id: "m2",
      thread_id: "t1",
      date_ts: 300,
      is_read: false,
      has_attachments: true,
    }),
    makeMessage({
      id: "m3",
      thread_id: "t2",
      date_ts: 200,
      is_pinned: true,
      is_read: true,
    }),
  ];

  const grouped = buildThreadList(messages, true);
  assert.equal(grouped.length, 2);
  // Pinned thread t2 must come first despite lower date_ts.
  assert.equal(grouped[0].representative.id, "m3");
  assert.equal(grouped[0].threadCount, 1);

  assert.equal(grouped[1].representative.id, "m2");
  assert.equal(grouped[1].threadCount, 2);
  assert.equal(grouped[1].hasUnreadInThread, true);
  assert.equal(grouped[1].hasAttachmentsInThread, true);

  const flat = buildThreadList(messages, false);
  assert.equal(flat.length, 3);
});

test("quickFilterToFlags maps every QuickFilter variant accurately", () => {
  assert.deepEqual(quickFilterToFlags("all"), {
    unread_only: false,
    flagged_only: false,
    with_attachments_only: false,
    pinned_only: false,
  });
  assert.deepEqual(quickFilterToFlags("pinned"), {
    unread_only: false,
    flagged_only: false,
    with_attachments_only: false,
    pinned_only: true,
  });
  assert.deepEqual(quickFilterToFlags("attachments"), {
    unread_only: false,
    flagged_only: false,
    with_attachments_only: true,
    pinned_only: false,
  });
});

test("buildSafeEmailSrcDoc strips scripts/handlers and blocks external tracking pixels by default", () => {
  const malicious = `
    <div>
      <p onclick="alert(1)">Привет</p>
      <script>window.pwn = true;</script>
      <a href="javascript:alert(2)">bad link</a>
      <img src="https://tracker.example.com/pixel.gif" />
      <img src="data:image/png;base64,AAAA" />
      <div style="background: url(https://cdn.example.com/bg.jpg)">bg</div>
    </div>
  `;

  const blocked = buildSafeEmailSrcDoc(malicious, false);
  assert.equal(blocked.blockedExternalImages, 2);
  assert.ok(!blocked.srcDoc.includes("<script>"));
  assert.ok(!blocked.srcDoc.includes("onclick="));
  assert.ok(!blocked.srcDoc.includes("javascript:alert"));
  assert.ok(blocked.srcDoc.includes("img-src data: cid: blob:;"));
  assert.ok(blocked.srcDoc.includes("data-blocked-src="));
  assert.ok(blocked.srcDoc.includes("data:image/png;base64,AAAA"));

  const allowed = buildSafeEmailSrcDoc(malicious, true);
  assert.equal(allowed.blockedExternalImages, 0);
  assert.ok(!allowed.srcDoc.includes("<script>"));
  assert.ok(allowed.srcDoc.includes("img-src https: http: data: cid: blob:;"));
  assert.ok(allowed.srcDoc.includes("https://tracker.example.com/pixel.gif"));
});

test("HTML mail defaults to dark colors and keeps image blocking in both palettes", () => {
  const html = '<table bgcolor="white"><tr><td>Письмо<img src="https://example.com/p"></td></tr></table>';
  const dark = buildSafeEmailSrcDoc(html, false, ["Письмо"]);
  const original = buildSafeEmailSrcDoc(html, false, [], true);
  assert.match(dark.srcDoc, /color-scheme: dark !important/);
  assert.match(dark.srcDoc, /background-color: transparent !important/);
  assert.match(dark.srcDoc, /<mark class="am-search-hl">Письмо<\/mark>/);
  assert.doesNotMatch(original.srcDoc, /@layer reader/);
  assert.match(original.srcDoc, /bgcolor="white"/);
  for (const result of [dark, original]) {
    assert.equal(result.blockedExternalImages, 1);
    assert.ok(result.srcDoc.includes("img-src data: cid: blob:;"));
  }
});

test("formatBytes handles megabyte sizes cleanly", () => {
  assert.equal(formatBytes(1024 * 1024 * 2.5), "2.5 МБ");
});

test("formatTagSearchToken quotes tag names with spaces", () => {
  assert.equal(formatTagSearchToken("Важно"), "tag:Важно");
  assert.equal(formatTagSearchToken("Счета 2026"), 'tag:"Счета 2026"');
  assert.equal(formatTagSearchToken("   "), "");
});

test("toggleSelectionId and computeRangeSelection handle Ctrl/Shift multi-select", () => {
  assert.deepEqual(toggleSelectionId([], "m2"), ["m2"]);
  assert.deepEqual(toggleSelectionId(["m1", "m2"], "m2"), ["m1"]);

  const ordered = ["m1", "m2", "m3", "m4", "m5"];
  // Forward Shift+Click from m2 to m4
  assert.deepEqual(
    computeRangeSelection(ordered, "m2", "m4", ["m2"]),
    ["m2", "m3", "m4"],
  );
  // Reverse Shift+Click from m4 to m1, preserving existing selection
  assert.deepEqual(
    computeRangeSelection(ordered, "m4", "m1", ["m5"]).sort(),
    ["m1", "m2", "m3", "m4", "m5"],
  );
});

test("renderTemplateText and renderTemplateHtml interpolate placeholders safely", () => {
  const ctx = {
    name: 'Анна <Director>',
    email: "anna@example.ru",
    subject: "Договор & Счёт",
    accountName: "Алексей",
    accountEmail: "alex@company.ru",
    date: "17.12.2026",
  };

  assert.equal(
    renderTemplateText("Привет, {{name}}! Тема: {{subject}} ({{date}}).", ctx),
    "Привет, Анна <Director>! Тема: Договор & Счёт (17.12.2026).",
  );

  const html = renderTemplateHtml(
    "<p>Привет, {{name}}! Тема: {{subject}}</p>",
    "",
    ctx,
  );
  assert.equal(
    html,
    "<p>Привет, Анна &lt;Director&gt;! Тема: Договор &amp; Счёт</p>",
  );
});

test("resolveDefaultSignature and applySignatureToDraftHtml replace without stacking", () => {
  const sigNew: Signature = {
    id: "s1",
    account_id: "a1",
    name: "Полная",
    body_html: "<p>С уважением, Алексей</p>",
    body_plain: "С уважением, Алексей",
    is_default_new: true,
    is_default_reply: false,
    created_at: 1,
    updated_at: 1,
  };
  const sigReply: Signature = {
    id: "s2",
    account_id: "a1",
    name: "Краткая",
    body_html: "<p>Алексей</p>",
    body_plain: "Алексей",
    is_default_new: false,
    is_default_reply: true,
    created_at: 1,
    updated_at: 1,
  };

  assert.equal(resolveDefaultSignature([sigNew, sigReply], "new")?.id, "s1");
  assert.equal(resolveDefaultSignature([sigNew, sigReply], "reply")?.id, "s2");

  const withReplySig = applySignatureToDraftHtml(
    "<p>Ответ</p><blockquote><p>Цитата</p></blockquote>",
    sigReply,
  );
  assert.ok(withReplySig.includes('data-am-signature="true"'));
  assert.ok(
    withReplySig.indexOf("Алексей") < withReplySig.indexOf("<blockquote>"),
  );

  // Switching to sigNew replaces the old signature cleanly instead of duplicating.
  const switched = applySignatureToDraftHtml(withReplySig, sigNew);
  assert.equal((switched.match(/data-am-signature="true"/g) ?? []).length, 1);
  assert.ok(switched.includes("С уважением, Алексей"));
  assert.ok(switched.includes("<blockquote><p>Цитата</p></blockquote>"));

  // Removing signature leaves body and quote intact.
  const removed = applySignatureToDraftHtml(switched, null);
  assert.ok(!removed.includes("data-am-signature"));
  assert.ok(removed.includes("<blockquote><p>Цитата</p></blockquote>"));
});

test("filterCommandPaletteItems ranks prefix matches first and supports Cyrillic multi-word queries", () => {
  const items: CommandPaletteItem[] = [
    {
      id: "1",
      category: "folder",
      title: "Отправленные",
      keywords: "sent папка",
    },
    {
      id: "2",
      category: "action",
      title: "Правила фильтрации",
      subtitle: "Автоматическая сортировка",
      keywords: "rules filters",
    },
    {
      id: "3",
      category: "action",
      title: "Все вложения",
      subtitle: "Файлы по всем ящикам",
      keywords: "attachments pdf",
    },
  ];

  const byRu = filterCommandPaletteItems(items, "вложения pdf");
  assert.equal(byRu.length, 1);
  assert.equal(byRu[0].id, "3");

  const byPrefix = filterCommandPaletteItems(items, "прав");
  assert.equal(byPrefix[0].id, "2");
});

test("classifyAttachmentCategory maps extensions and MIME types accurately", () => {
  assert.equal(classifyAttachmentCategory("invoice.PDF", "application/octet-stream"), "pdf");
  assert.equal(classifyAttachmentCategory("photo.webp", "image/webp"), "images");
  assert.equal(classifyAttachmentCategory("report.xlsx", "application/vnd.ms-excel"), "documents");
  assert.equal(classifyAttachmentCategory("backup.7z", "application/octet-stream"), "archives");
  assert.equal(classifyAttachmentCategory("data.bin", "application/octet-stream"), "other");
});

test("recipient autocomplete token helpers and recent searches history work cleanly", () => {
  assert.equal(
    extractCurrentRecipientToken("alice@a.ru, Дмит"),
    "Дмит",
  );
  assert.equal(
    replaceLastRecipientToken("alice@a.ru, Дмит", "Дмитрий <d@b.ru>"),
    "alice@a.ru, Дмитрий <d@b.ru>, ",
  );
  assert.equal(
    replaceLastRecipientToken("иван", "Иван <ivan@test.ru>"),
    "Иван <ivan@test.ru>, ",
  );

  const r1 = pushRecentSearch(["has:attachment", "from:boss@ru"], "FROM:BOSS@RU", 3);
  assert.deepEqual(r1, ["FROM:BOSS@RU", "has:attachment"]);
  const r2 = pushRecentSearch(["a", "b", "c"], "d", 3);
  assert.deepEqual(r2, ["d", "a", "b"]);
});

test("calendarUtils formats all-day/timed ranges and groups events chronologically by day", () => {
  const allDayStr = formatEventDateTimeRange(1_798_156_800, 1_798_243_200, true);
  assert.ok(allDayStr.includes("Весь день"));
  assert.equal(rsvpLabel("accepted"), "Принято");
  assert.equal(rsvpLabel("tentative"), "Под вопросом");
  assert.equal(rsvpLabel("declined"), "Отклонено");

  const mkEvent = (id: string, start_ts: number): CalendarEvent => ({
    id,
    account_id: "a1",
    uid: `uid-${id}`,
    summary: `Event ${id}`,
    description: "",
    location: "",
    organizer: "",
    attendees: [],
    start_ts,
    end_ts: start_ts + 3600,
    all_day: false,
    status: "confirmed",
    rsvp_status: "accepted",
    source_message_id: null,
    created_at: 1,
    updated_at: 1,
  });

  const groups = groupEventsByDay([
    mkEvent("e2", 1_797_850_000),
    mkEvent("e1", 1_797_760_000),
    mkEvent("e3", 1_797_763_600),
  ]);
  assert.equal(groups.length, 2);
  assert.equal(groups[0].events.map((e) => e.id).join(","), "e1,e3");
  assert.equal(groups[1].events.map((e) => e.id).join(","), "e2");
});

test("workspaceUtils detects overdue tasks and filters tabs accurately", () => {
  const mkTask = (
    id: string,
    status: TaskItem["status"],
    due_ts: number | null,
  ): TaskItem => ({
    id,
    account_id: "a1",
    title: id,
    description: "",
    status,
    priority: "normal",
    due_ts,
    source_message_id: null,
    created_at: 1,
    updated_at: 1,
  });

  const now = 1_800_000_000;
  const overdueTask = mkTask("t1", "todo", now - 60);
  const donePastTask = mkTask("t2", "done", now - 60);
  const futureTask = mkTask("t3", "in_progress", now + 3600);

  assert.equal(isTaskOverdue(overdueTask, now), true);
  assert.equal(isTaskOverdue(donePastTask, now), false);
  assert.equal(isTaskOverdue(futureTask, now), false);
  assert.equal(priorityLabel("high"), "Высокий");

  const tasks = [overdueTask, donePastTask, futureTask];
  assert.equal(filterTasksByTab(tasks, "active").length, 2);
  assert.equal(filterTasksByTab(tasks, "done").length, 1);
  assert.equal(filterTasksByTab(tasks, "all").length, 3);
});

test("search match highlighting extracts terms and highlights text and sanitized HTML safely", () => {
  const terms = extractSearchHighlightTerms(
    'has:attachment is:unread from:ivan@ru "акт сверки" договор tag:Важно',
  );
  assert.deepEqual(terms, ["акт сверки", "ivan@ru", "договор"]);

  const segments = splitTextForHighlight(
    "Направляем Договор и Акт сверки за месяц",
    terms,
  );
  const highlighted = segments
    .filter((s) => s.highlighted)
    .map((s) => s.text.toLowerCase());
  assert.deepEqual(highlighted, ["договор", "акт сверки"]);

  // HTML highlighting must highlight text nodes without corrupting HTML attributes.
  const htmlRes = buildSafeEmailSrcDoc(
    '<p data-info="договор"><a href="https://example.ru">Смотрите Договор здесь</a></p>',
    false,
    ["договор"],
  );
  assert.ok(htmlRes.srcDoc.includes('<mark class="am-search-hl">Договор</mark>'));
  assert.ok(htmlRes.srcDoc.includes('data-info="договор"'));
});

test("providerHelpers detects mail providers by domain and formats OAuth/security summaries", () => {
  assert.equal(extractEmailDomain("User@YA.RU"), "ya.ru");
  assert.equal(matchProviderFromList("alice@gmail.com", FALLBACK_PROVIDERS)?.id, "gmail");
  assert.equal(matchProviderFromList("ivan@ya.ru", FALLBACK_PROVIDERS)?.id, "yandex");
  assert.equal(matchProviderFromList("elena@bk.ru", FALLBACK_PROVIDERS)?.id, "mail_ru");
  assert.equal(
    matchProviderFromList("cto@acme.onmicrosoft.com", FALLBACK_PROVIDERS)?.id,
    "outlook",
  );
  assert.equal(matchProviderFromList("someone@example.org", FALLBACK_PROVIDERS), null);

  const outlook = matchProviderFromList("bob@outlook.com", FALLBACK_PROVIDERS)!;
  const summary = formatProviderSecuritySummary(outlook);
  assert.ok(summary.includes("outlook.office365.com:993 (TLS)"));
  assert.ok(summary.includes("smtp.office365.com:587 (STARTTLS)"));

  assert.equal(hasOAuthClientId(outlook, ""), false);
  assert.equal(hasOAuthClientId(outlook, "my-client-id"), true);
  assert.equal(isProviderOAuthReady(outlook), false);
  assert.equal(
    isProviderOAuthReady({
      ...outlook,
      oauth: { ...outlook.oauth!, client_id: "cid-123" },
    }),
    true,
  );
  assert.equal(
    buildRedirectUriPreview(outlook, ""),
    "http://127.0.0.1/oauth/callback",
  );
  assert.equal(
    buildRedirectUriPreview(outlook, "48123"),
    "http://127.0.0.1:48123/oauth/callback",
  );

  const oauthMsg = formatOAuthResultSummary({
    provider_id: "gmail",
    token_json: "{}",
    expires_at_ts: null,
    has_refresh_token: true,
    scope: null,
    email: null,
  });
  assert.ok(oauthMsg.includes("refresh_token"));
});

import { readdirSync, readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import ts from "typescript";

test("React components call all hooks unconditionally before any early return", () => {
  const srcDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
  const files: string[] = [];
  const walk = (dir: string) => {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      const fullPath = path.join(dir, entry.name);
      if (entry.isDirectory()) walk(fullPath);
      else if (entry.name.endsWith(".ts") || entry.name.endsWith(".tsx")) files.push(fullPath);
    }
  };
  walk(srcDir);

  const isHookCall = (node: ts.CallExpression): string | null => {
    const expr = node.expression;
    if (ts.isIdentifier(expr) && /^use[A-Z]/.test(expr.text)) return expr.text;
    if (
      ts.isPropertyAccessExpression(expr) &&
      ts.isIdentifier(expr.expression) &&
      expr.expression.text === "React" &&
      /^use[A-Z]/.test(expr.name.text)
    ) {
      return `React.${expr.name.text}`;
    }
    return null;
  };

  const containsReturn = (node: ts.Node): boolean => {
    if (ts.isFunctionLike(node)) return false;
    if (ts.isReturnStatement(node)) return true;
    return ts.forEachChild(node, containsReturn) ?? false;
  };

  const isBranching = (node: ts.Node): boolean =>
    ts.isIfStatement(node) ||
    ts.isConditionalExpression(node) ||
    ts.isForStatement(node) ||
    ts.isForInStatement(node) ||
    ts.isForOfStatement(node) ||
    ts.isWhileStatement(node) ||
    ts.isDoStatement(node) ||
    ts.isSwitchStatement(node) ||
    (ts.isBinaryExpression(node) &&
      (node.operatorToken.kind === ts.SyntaxKind.AmpersandAmpersandToken ||
        node.operatorToken.kind === ts.SyntaxKind.BarBarToken ||
        node.operatorToken.kind === ts.SyntaxKind.QuestionQuestionToken));

  const violations: string[] = [];
  for (const file of files) {
    const source = readFileSync(file, "utf8");
    const kind = file.endsWith(".tsx") ? ts.ScriptKind.TSX : ts.ScriptKind.TS;
    const sf = ts.createSourceFile(file, source, ts.ScriptTarget.Latest, true, kind);

    const checkFunction = (fn: ts.FunctionLikeDeclaration) => {
      if (!fn.body || !ts.isBlock(fn.body)) return;
      let seenReturn = false;
      for (const stmt of fn.body.statements) {
        const visit = (node: ts.Node, inBranch: boolean) => {
          if (node !== fn && ts.isFunctionLike(node)) return;
          if (ts.isCallExpression(node)) {
            const hook = isHookCall(node);
            if (hook && (seenReturn || inBranch)) {
              const line = sf.getLineAndCharacterOfPosition(node.getStart()).line + 1;
              violations.push(`${path.relative(srcDir, file)}:${line} ${hook}`);
            }
          }
          const nextBranch = inBranch || isBranching(node);
          ts.forEachChild(node, (child) => visit(child, nextBranch));
        };
        visit(stmt, false);
        if (containsReturn(stmt)) seenReturn = true;
      }
    };

    const walkAst = (node: ts.Node) => {
      if (ts.isFunctionDeclaration(node) || ts.isArrowFunction(node) || ts.isFunctionExpression(node)) {
        checkFunction(node);
      }
      ts.forEachChild(node, walkAst);
    };
    walkAst(sf);
  }

  assert.deepEqual(violations, []);
});

import { Schema } from "@tiptap/pm/model";
import { AllSelection, EditorState, TextSelection } from "@tiptap/pm/state";
import { plainTextToSlice } from "../pastePlainText.ts";

test("plainTextToSlice normalizes line breaks, escapes HTML, and inserts once without splitting single-line text", () => {
  const schema = new Schema({
    nodes: {
      doc: { content: "block+" },
      paragraph: { content: "inline*", group: "block", toDOM: () => ["p", 0] },
      hardBreak: { inline: true, group: "inline", selectable: false, toDOM: () => ["br"] },
      text: { group: "inline" },
    },
  });

  const singleDoc = schema.node("doc", null, [
    schema.node("paragraph", null, [schema.text("Привет, ")]),
  ]);
  const singleState = EditorState.create({ schema, doc: singleDoc });
  const endPos = singleDoc.content.size - 1;
  const singleSlice = plainTextToSlice("<b>мир</b> & друзья", schema);
  const afterSingle = singleState.apply(singleState.tr.replaceRange(endPos, endPos, singleSlice));
  assert.equal(afterSingle.doc.childCount, 1);
  assert.equal(afterSingle.doc.firstChild?.textContent, "Привет, <b>мир</b> & друзья");

  const multiState = EditorState.create({
    schema,
    doc: schema.node("doc", null, [schema.node("paragraph")]),
  });
  const multiSlice = plainTextToSlice("Строка 1\r\nСтрока 2\r\n\r\nАбзац 2\nСтрока 3", schema);
  const afterMulti = multiState.apply(multiState.tr.replaceRange(1, 1, multiSlice));
  assert.equal(afterMulti.doc.childCount, 2);
  assert.equal(afterMulti.doc.child(0).childCount, 3);
  assert.equal(afterMulti.doc.child(0).child(0).text, "Строка 1");
  assert.equal(afterMulti.doc.child(0).child(1).type.name, "hardBreak");
  assert.equal(afterMulti.doc.child(0).child(2).text, "Строка 2");
  assert.equal(afterMulti.doc.child(1).childCount, 3);
  assert.equal(afterMulti.doc.child(1).child(0).text, "Абзац 2");
  assert.equal(afterMulti.doc.child(1).child(1).type.name, "hardBreak");
  assert.equal(afterMulti.doc.child(1).child(2).text, "Строка 3");
});

test("ComposerPane intercepts paste via editorProps.handlePaste instead of top-level onPaste", () => {
  const composerPath = path.resolve(
    path.dirname(fileURLToPath(import.meta.url)),
    "../../components/ComposerPane.tsx",
  );
  const source = readFileSync(composerPath, "utf8");
  const sf = ts.createSourceFile(composerPath, source, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
  let hasHandlePaste = false;
  let hasTopLevelOnPaste = false;

  const visit = (node: ts.Node) => {
    if (
      ts.isCallExpression(node) &&
      ts.isIdentifier(node.expression) &&
      node.expression.text === "useEditor" &&
      node.arguments.length > 0 &&
      ts.isObjectLiteralExpression(node.arguments[0])
    ) {
      for (const prop of node.arguments[0].properties) {
        if (ts.isPropertyAssignment(prop) && ts.isIdentifier(prop.name)) {
          if (prop.name.text === "onPaste") hasTopLevelOnPaste = true;
          if (prop.name.text === "editorProps" && ts.isObjectLiteralExpression(prop.initializer)) {
            hasHandlePaste = prop.initializer.properties.some(
              (ep) =>
                (ts.isPropertyAssignment(ep) || ts.isMethodDeclaration(ep)) &&
                ts.isIdentifier(ep.name) &&
                ep.name.text === "handlePaste",
            );
          }
        }
      }
    }
    ts.forEachChild(node, visit);
  };
  visit(sf);

  assert.equal(hasTopLevelOnPaste, false);
  assert.equal(hasHandlePaste, true);
});

import {
  THREAD_EXPANDED_STORAGE_KEY,
  THREAD_MODE_STORAGE_KEY,
} from "../../store/useMailStore.ts";

test("threadExpanded and threadMode persist in localStorage and survive message navigation", () => {
  const prevDescriptor = Object.getOwnPropertyDescriptor(globalThis, "localStorage");
  const memory = new Map<string, string>();
  Object.defineProperty(globalThis, "localStorage", {
    configurable: true,
    value: {
      getItem: (key: string) => memory.get(key) ?? null,
      setItem: (key: string, value: string) => {
        memory.set(key, String(value));
      },
      removeItem: (key: string) => {
        memory.delete(key);
      },
    },
  });

  try {
    const store = useMailStore.getState();
    store.setThreadExpanded(true);
    store.setThreadMode(false);
    assert.equal(useMailStore.getState().threadExpanded, true);
    assert.equal(useMailStore.getState().threadMode, false);
    assert.equal(memory.get(THREAD_EXPANDED_STORAGE_KEY), "true");
    assert.equal(memory.get(THREAD_MODE_STORAGE_KEY), "false");

    store.setSelectedMessage("msg-1");
    store.setSelectedMessage("msg-2");
    store.setSelectedMessageIds(["msg-1", "msg-2"], "msg-2");
    store.clearSelectedMessages();
    store.setActiveFolder("fld-2");
    store.setActiveAccount("acc-2");
    assert.equal(useMailStore.getState().threadExpanded, true);
    assert.equal(useMailStore.getState().threadMode, false);

    store.toggleThreadExpanded();
    store.toggleThreadMode();
    assert.equal(useMailStore.getState().threadExpanded, false);
    assert.equal(useMailStore.getState().threadMode, true);
    assert.equal(memory.get(THREAD_EXPANDED_STORAGE_KEY), "false");
    assert.equal(memory.get(THREAD_MODE_STORAGE_KEY), "true");
  } finally {
    if (prevDescriptor) {
      Object.defineProperty(globalThis, "localStorage", prevDescriptor);
    } else {
      Reflect.deleteProperty(globalThis, "localStorage");
    }
  }
});

test("ReadingPane stays mounted across message navigation and uses controlled thread disclosure", () => {
  const baseDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
  const appPath = path.join(baseDir, "App.tsx");
  const readingPanePath = path.join(baseDir, "components/ReadingPane.tsx");

  const hasKeyAttr = (node: ts.JsxAttributes) =>
    node.properties.some(
      (prop) =>
        ts.isJsxAttribute(prop) &&
        ts.isIdentifier(prop.name) &&
        prop.name.text === "key",
    );

  const appSf = ts.createSourceFile(appPath, readFileSync(appPath, "utf8"), ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
  let foundReadingPane = false;
  let readingPaneHasKey = false;
  const walkApp = (node: ts.Node) => {
    if (
      ts.isJsxSelfClosingElement(node) &&
      ts.isIdentifier(node.tagName) &&
      node.tagName.text === "ReadingPane"
    ) {
      foundReadingPane = true;
      readingPaneHasKey = hasKeyAttr(node.attributes);
    }
    ts.forEachChild(node, walkApp);
  };
  walkApp(appSf);
  assert.equal(foundReadingPane, true);
  assert.equal(readingPaneHasKey, false);

  const paneSf = ts.createSourceFile(readingPanePath, readFileSync(readingPanePath, "utf8"), ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
  let foundArticle = false;
  let articleHasKey = false;
  let hasDetailsElement = false;
  let hasAriaExpandedThread = false;
  const walkPane = (node: ts.Node) => {
    if (ts.isJsxOpeningElement(node) && ts.isIdentifier(node.tagName)) {
      if (node.tagName.text === "article") {
        foundArticle = true;
        articleHasKey = hasKeyAttr(node.attributes);
      }
      if (node.tagName.text === "details") {
        hasDetailsElement = true;
      }
      if (node.tagName.text === "button") {
        const expandedAttr = node.attributes.properties.find(
          (prop) =>
            ts.isJsxAttribute(prop) &&
            ts.isIdentifier(prop.name) &&
            prop.name.text === "aria-expanded",
        );
        if (
          expandedAttr &&
          ts.isJsxAttribute(expandedAttr) &&
          expandedAttr.initializer &&
          ts.isJsxExpression(expandedAttr.initializer) &&
          expandedAttr.initializer.expression &&
          ts.isIdentifier(expandedAttr.initializer.expression) &&
          expandedAttr.initializer.expression.text === "threadExpanded"
        ) {
          hasAriaExpandedThread = true;
        }
      }
    }
    ts.forEachChild(node, walkPane);
  };
  walkPane(paneSf);
  assert.equal(foundArticle, true);
  assert.equal(articleHasKey, false);
  assert.equal(hasDetailsElement, false);
  assert.equal(hasAriaExpandedThread, true);
});

test("resolveEscapeAction closes detached reader or composer without closing main window or bypassing overlays", () => {
  const base = {
    key: "Escape",
    hasBlockingOverlay: false,
    isComposerOpen: false,
    readerId: null as string | null,
  };

  assert.equal(resolveEscapeAction(base), "none");
  assert.equal(resolveEscapeAction({ ...base, isComposerOpen: true }), "close_composer");
  assert.equal(resolveEscapeAction({ ...base, readerId: "msg-1" }), "close_reader_window");
  assert.equal(
    resolveEscapeAction({ ...base, readerId: "msg-1", isComposerOpen: true }),
    "close_composer",
  );

  for (const patch of [
    { hasBlockingOverlay: true },
    { defaultPrevented: true },
    { isComposing: true },
    { ctrlKey: true },
    { metaKey: true },
    { altKey: true },
    { shiftKey: true },
    { key: "Enter" },
  ]) {
    assert.equal(resolveEscapeAction({ ...base, readerId: "msg-1", ...patch }), "none");
    assert.equal(resolveEscapeAction({ ...base, isComposerOpen: true, ...patch }), "none");
  }
});

test("reader window capability permits close only on detached message windows", () => {
  const rootDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../../..");
  const readerCap = JSON.parse(
    readFileSync(path.join(rootDir, "src-tauri/capabilities/reader.json"), "utf8"),
  ) as { windows: string[]; permissions: string[] };
  const defaultCap = JSON.parse(
    readFileSync(path.join(rootDir, "src-tauri/capabilities/default.json"), "utf8"),
  ) as { windows: string[]; permissions: string[] };

  assert.deepEqual(readerCap.windows, ["message-*"]);
  assert.ok(readerCap.permissions.includes("core:window:allow-close"));
  assert.ok(readerCap.permissions.includes("core:window:allow-destroy"));

  assert.deepEqual(defaultCap.windows, ["main"]);
  assert.ok(!defaultCap.permissions.includes("core:window:allow-close"));
  assert.ok(!defaultCap.permissions.includes("core:window:allow-destroy"));
});

test("Escape handling covers iframe readers, tag menu, and recipient autocomplete without enabling iframe scripts", () => {
  const baseDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
  const frameSrc = readFileSync(path.join(baseDir, "components/SafeHtmlFrame.tsx"), "utf8");
  const readingPaneSrc = readFileSync(path.join(baseDir, "components/ReadingPane.tsx"), "utf8");
  const composerSrc = readFileSync(path.join(baseDir, "components/ComposerPane.tsx"), "utf8");

  assert.ok(frameSrc.includes('sandbox="allow-same-origin"'));
  assert.ok(!frameSrc.includes("allow-scripts"));
  assert.ok(frameSrc.includes('doc.addEventListener("keydown", handleKeyDown)'));

  const tagMenuIdx = readingPaneSrc.indexOf('event.key === "Escape" && showTagMenu');
  assert.ok(tagMenuIdx >= 0);
  const tagMenuBlock = readingPaneSrc.slice(tagMenuIdx, tagMenuIdx + 200);
  assert.ok(tagMenuBlock.includes("event.preventDefault()"));
  assert.ok(tagMenuBlock.includes("event.stopPropagation()"));

  assert.ok(composerSrc.includes("resolveEscapeAction"));
  const acIdx = composerSrc.indexOf('} else if (e.key === "Escape") {');
  assert.ok(acIdx >= 0);
  const acBlock = composerSrc.slice(acIdx, acIdx + 160);
  assert.ok(acBlock.includes("e.preventDefault()"));
  assert.ok(acBlock.includes("e.stopPropagation()"));
});

test("buildReplyRecipients preserves all recipients and CC addresses without duplicates or self", () => {
  const myEmail = "Me@Corp.RU";

  // 1. 1-on-1 received email
  assert.deepEqual(
    buildReplyRecipients(
      {
        from_addr: "Alice <alice@corp.ru>",
        to_addrs_json: JSON.stringify([{ email: "me@corp.ru" }]),
        cc_addrs_json: "[]",
      },
      myEmail,
    ),
    { to: ["alice@corp.ru"], cc: [], isFromSelf: false, canReplySenderOnly: false },
  );

  // 2. Received email with CC
  const withCc = {
    from_addr: "Alice <alice@corp.ru>",
    to_addrs_json: JSON.stringify([{ email: "me@corp.ru" }]),
    cc_addrs_json: JSON.stringify([{ name: "Office", email: "office@corp.ru" }]),
  };
  assert.deepEqual(buildReplyRecipients(withCc, myEmail), {
    to: ["alice@corp.ru"],
    cc: ["office@corp.ru"],
    isFromSelf: false,
    canReplySenderOnly: true,
  });
  assert.deepEqual(buildReplyRecipients(withCc, myEmail, "sender"), {
    to: ["alice@corp.ru"],
    cc: [],
    isFromSelf: false,
    canReplySenderOnly: true,
  });

  // 3. Group received email with multiple To and Cc recipients
  const groupMsg = {
    from_addr: "alice@corp.ru",
    to_addrs_json: JSON.stringify([{ email: "me@corp.ru" }, { email: "bob@corp.ru" }]),
    cc_addrs_json: JSON.stringify([{ email: "carol@corp.ru" }, { email: "dave@corp.ru" }]),
  };
  const groupAll = buildReplyRecipients(groupMsg, myEmail, "all");
  assert.deepEqual(groupAll, {
    to: ["alice@corp.ru", "bob@corp.ru"],
    cc: ["carol@corp.ru", "dave@corp.ru"],
    isFromSelf: false,
    canReplySenderOnly: true,
  });
  assert.deepEqual(buildReplyRecipients(groupMsg, myEmail, "sender"), {
    to: ["alice@corp.ru"],
    cc: [],
    isFromSelf: false,
    canReplySenderOnly: true,
  });

  // 4. Received email where own address is in Cc
  assert.deepEqual(
    buildReplyRecipients(
      {
        from_addr: "alice@corp.ru",
        to_addrs_json: JSON.stringify([{ email: "bob@corp.ru" }]),
        cc_addrs_json: JSON.stringify([{ email: "me@corp.ru" }, { email: "carol@corp.ru" }]),
      },
      myEmail,
    ),
    {
      to: ["alice@corp.ru", "bob@corp.ru"],
      cc: ["carol@corp.ru"],
      isFromSelf: false,
      canReplySenderOnly: true,
    },
  );

  // 5. Case-insensitive deduplication across From, To, Cc, and own email
  assert.deepEqual(
    buildReplyRecipients(
      {
        from_addr: "Alice <ALICE@corp.ru>",
        to_addrs_json: JSON.stringify([
          { email: "ME@corp.ru" },
          { email: "Bob@Corp.ru" },
          { email: "alice@corp.ru" },
        ]),
        cc_addrs_json: JSON.stringify([
          { email: "bob@corp.ru" },
          { email: "CAROL@corp.ru" },
          { email: "carol@corp.ru" },
          { email: "me@corp.ru" },
        ]),
      },
      myEmail,
    ),
    {
      to: ["alice@corp.ru", "bob@corp.ru"],
      cc: ["carol@corp.ru"],
      isFromSelf: false,
      canReplySenderOnly: true,
    },
  );

  // 6. Replying to own Sent email preserves all To and Cc recipients
  assert.deepEqual(
    buildReplyRecipients(
      {
        from_addr: "Me <me@corp.ru>",
        to_addrs_json: JSON.stringify([{ email: "alice@corp.ru" }, { email: "bob@corp.ru" }]),
        cc_addrs_json: JSON.stringify([{ email: "carol@corp.ru" }, { email: "dave@corp.ru" }]),
      },
      myEmail,
    ),
    {
      to: ["alice@corp.ru", "bob@corp.ru"],
      cc: ["carol@corp.ru", "dave@corp.ru"],
      isFromSelf: true,
      canReplySenderOnly: false,
    },
  );

  // 7. Note-to-self fallback
  assert.deepEqual(
    buildReplyRecipients(
      {
        from_addr: "me@corp.ru",
        to_addrs_json: JSON.stringify([{ email: "me@corp.ru" }]),
        cc_addrs_json: "[]",
      },
      myEmail,
    ),
    { to: ["me@corp.ru"], cc: [], isFromSelf: true, canReplySenderOnly: false },
  );

  // 8. Sent to self with Cc
  assert.deepEqual(
    buildReplyRecipients(
      {
        from_addr: "me@corp.ru",
        to_addrs_json: JSON.stringify([{ email: "me@corp.ru" }]),
        cc_addrs_json: JSON.stringify([{ email: "carol@corp.ru" }]),
      },
      myEmail,
    ),
    { to: [], cc: ["carol@corp.ru"], isFromSelf: true, canReplySenderOnly: false },
  );

  // 9. Draft string arrays, quoted addresses, comma display names, empty/group labels
  assert.deepEqual(
    buildReplyRecipients(
      {
        from_addr: "'ivan@corp.ru'",
        to_addrs_json: JSON.stringify([
          "me@corp.ru",
          '"Петров, Пётр" <petr@corp.ru>',
          { name: "Undisclosed recipients", email: "" },
          "undisclosed-recipients:;",
        ]),
        cc_addrs_json: JSON.stringify([
          '"Иванов, Иван" <copy@corp.ru>',
          "'office@corp.ru'",
        ]),
      },
      myEmail,
    ),
    {
      to: ["ivan@corp.ru", "petr@corp.ru"],
      cc: ["copy@corp.ru", "office@corp.ru"],
      isFromSelf: false,
      canReplySenderOnly: true,
    },
  );

  // 10. Roundtrip through ComposerPane's uniqueRecipients preserves all to and cc recipients
  assert.deepEqual(uniqueRecipients(groupAll.to.join(", "), groupAll.cc.join(", ")), {
    to: ["alice@corp.ru", "bob@corp.ru"],
    cc: ["carol@corp.ru", "dave@corp.ru"],
    bcc: [],
  });
});

test("resolveTemplateInsertTarget keeps templates before signature regardless of cursor position", () => {
  const schema = new Schema({
    nodes: {
      doc: { content: "block+" },
      paragraph: { content: "inline*", group: "block", toDOM: () => ["p", 0] },
      blockquote: { content: "block+", group: "block", toDOM: () => ["blockquote", 0] },
      mailSignature: {
        content: "block+",
        group: "block",
        isolating: true,
        parseDOM: [{ tag: 'div[data-am-signature="true"]' }],
        toDOM: () => ["div", { "data-am-signature": "true" }, 0],
      },
      hardBreak: { inline: true, group: "inline", selectable: false, toDOM: () => ["br"] },
      text: { group: "inline" },
    },
  });

  const p = (...text: string[]) =>
    schema.node("paragraph", null, text.map((t) => schema.text(t)));
  const sig = (text: string) =>
    schema.node("mailSignature", null, [p("-- "), p(text)]);
  const quote = (text: string) => schema.node("blockquote", null, [p(text)]);

  // 1. Empty paragraph before mailSignature: cursor before sig stays inline at pos 1.
  const emptyBeforeSig = schema.node("doc", null, [p(), sig("Иван")]);
  const sigOffsetEmpty = emptyBeforeSig.child(0).nodeSize;
  assert.deepEqual(
    resolveTemplateInsertTarget(emptyBeforeSig, { from: 1, to: 1 }),
    { from: 1, to: 1, atBlockBoundary: false },
  );

  // 2. Cursor moved down inside mailSignature when empty <p></p> precedes it.
  const insideSigPos = sigOffsetEmpty + 2;
  assert.deepEqual(
    resolveTemplateInsertTarget(emptyBeforeSig, { from: insideSigPos, to: insideSigPos }),
    { from: 1, to: 1, atBlockBoundary: false },
  );

  // 3. Cursor moved down after mailSignature (into trailing paragraph or quote) with non-empty body.
  const fullDoc = schema.node("doc", null, [
    p("Привет"),
    sig("Иван"),
    quote("Цитата"),
    p("Хвост"),
  ]);
  const sigStart = fullDoc.child(0).nodeSize;
  const quoteTextPos = sigStart + fullDoc.child(1).nodeSize + 2;
  const tailTextPos =
    sigStart + fullDoc.child(1).nodeSize + fullDoc.child(2).nodeSize + 1;

  for (const pos of [quoteTextPos, tailTextPos]) {
    const target = resolveTemplateInsertTarget(fullDoc, { from: pos, to: pos });
    assert.deepEqual(target, { from: sigStart, to: sigStart, atBlockBoundary: true });

    const state = EditorState.create({
      schema,
      doc: fullDoc,
      selection: TextSelection.create(fullDoc, pos),
    });
    const inserted = state.apply(
      state.tr.replaceWith(target.from, target.to, p("Шаблон")),
    );
    assert.equal(inserted.doc.child(0).textContent, "Привет");
    assert.equal(inserted.doc.child(1).textContent, "Шаблон");
    assert.equal(inserted.doc.child(2).type.name, "mailSignature");
    assert.equal(inserted.doc.child(3).type.name, "blockquote");
    assert.equal(inserted.doc.child(4).textContent, "Хвост");
  }

  // 4. mailSignature at offset 0 (nothing above it).
  const sigOnlyDoc = schema.node("doc", null, [sig("Иван")]);
  assert.deepEqual(
    resolveTemplateInsertTarget(sigOnlyDoc, { from: 2, to: 2 }),
    { from: 0, to: 0, atBlockBoundary: true },
  );

  // 5. Selection crossing into mailSignature: AllSelection and partial drag preserve signature.
  const allSel = new AllSelection(fullDoc);
  assert.deepEqual(resolveTemplateInsertTarget(fullDoc, allSel), {
    from: 0,
    to: sigStart,
    atBlockBoundary: true,
  });
  const partialTarget = resolveTemplateInsertTarget(fullDoc, {
    from: 3,
    to: sigStart + 3,
  });
  assert.deepEqual(partialTarget, {
    from: 3,
    to: sigStart - 1,
    atBlockBoundary: false,
  });

  // 6. Plain-text signature fallback ("-- " paragraph followed by name, no mailSignature node).
  const plainSigDoc = schema.node("doc", null, [p("Текст"), p("-- "), p("Иван")]);
  const plainSigStart = plainSigDoc.child(0).nodeSize;
  const afterPlainSigPos =
    plainSigStart + plainSigDoc.child(1).nodeSize + 1;
  assert.deepEqual(
    resolveTemplateInsertTarget(plainSigDoc, {
      from: afterPlainSigPos,
      to: afterPlainSigPos,
    }),
    { from: plainSigStart, to: plainSigStart, atBlockBoundary: true },
  );

  // 7. Document without signature keeps current selection unchanged.
  const noSigDoc = schema.node("doc", null, [p("Строка 1"), p("Строка 2")]);
  assert.deepEqual(
    resolveTemplateInsertTarget(noSigDoc, { from: 12, to: 14 }),
    { from: 12, to: 14, atBlockBoundary: false },
  );

  // 8. ensureBlockTemplateHtml wraps bare/inline HTML and leaves block HTML intact.
  assert.equal(ensureBlockTemplateHtml(""), "<p></p>");
  assert.equal(ensureBlockTemplateHtml("  Привет  "), "<p>Привет</p>");
  assert.equal(ensureBlockTemplateHtml("<b>Привет</b>"), "<p><b>Привет</b></p>");
  assert.equal(ensureBlockTemplateHtml("<p>Привет</p>"), "<p>Привет</p>");
  assert.equal(ensureBlockTemplateHtml("<ul><li>Пункт</li></ul>"), "<ul><li>Пункт</li></ul>");

  // 9. ComposerPane inserts templates via resolveTemplateInsertTarget + insertContentAt.
  const composerPath = path.resolve(
    path.dirname(fileURLToPath(import.meta.url)),
    "../../components/ComposerPane.tsx",
  );
  const composerSrc = readFileSync(composerPath, "utf8");
  assert.ok(composerSrc.includes("resolveTemplateInsertTarget"));
  assert.ok(composerSrc.includes("ensureBlockTemplateHtml"));
  assert.ok(composerSrc.includes(".insertContentAt("));
  assert.ok(!composerSrc.includes(".insertContent(renderedHtml)"));
});

test("read/unread helpers handle keepPreviousData, stale cache, and thread mode accurately", () => {
  // 1. buildThreadList tracks messageIds and unreadMessageIds in both modes.
  const olderUnread = makeMessage({
    id: "older-unread",
    folder_id: "inbox",
    thread_id: "conv-1",
    date_ts: 100,
    is_read: false,
  });
  const latestRead = makeMessage({
    id: "latest-read",
    folder_id: "inbox",
    thread_id: "conv-1",
    date_ts: 200,
    is_read: true,
  });
  const otherFolderUnread = makeMessage({
    id: "trash-unread",
    folder_id: "trash",
    thread_id: "conv-1",
    date_ts: 150,
    is_read: false,
  });
  const threaded = buildThreadList([latestRead, olderUnread], true);
  assert.equal(threaded.length, 1);
  assert.equal(threaded[0].representative.id, "latest-read");
  assert.equal(threaded[0].hasUnreadInThread, true);
  assert.deepEqual(threaded[0].messageIds, ["latest-read", "older-unread"]);
  assert.deepEqual(threaded[0].unreadMessageIds, ["older-unread"]);

  const flat = buildThreadList([latestRead, olderUnread], false);
  assert.deepEqual(flat[0].unreadMessageIds, []);
  assert.deepEqual(flat[1].unreadMessageIds, ["older-unread"]);

  // 2. resolveAutoMarkRead guards placeholder data, stale refetches, and manual toggles.
  assert.equal(
    resolveAutoMarkRead({
      selectedMessageId: null,
      openedMessageId: "A",
      detailMessageId: "A",
      detailIsRead: true,
      isPlaceholderData: false,
      isFetching: false,
    }),
    "reset",
  );
  // Switching from read A to unread B with keepPreviousData must wait, not poison openedMessage.
  assert.equal(
    resolveAutoMarkRead({
      selectedMessageId: "B",
      openedMessageId: "A",
      detailMessageId: "A",
      detailIsRead: true,
      isPlaceholderData: true,
      isFetching: true,
    }),
    "wait",
  );
  // Reopening B from stale read cache while refetching must wait.
  assert.equal(
    resolveAutoMarkRead({
      selectedMessageId: "B",
      openedMessageId: null,
      detailMessageId: "B",
      detailIsRead: true,
      isPlaceholderData: false,
      isFetching: true,
    }),
    "wait",
  );
  assert.equal(
    resolveAutoMarkRead({
      selectedMessageId: "B",
      openedMessageId: "A",
      detailMessageId: "B",
      detailIsRead: undefined,
      isPlaceholderData: false,
      isFetching: false,
    }),
    "wait",
  );
  // Once fresh unread detail arrives, schedule mark read.
  assert.equal(
    resolveAutoMarkRead({
      selectedMessageId: "B",
      openedMessageId: "A",
      detailMessageId: "B",
      detailIsRead: false,
      isPlaceholderData: false,
      isFetching: false,
    }),
    "schedule_mark_read",
  );
  // Fresh read detail records handled.
  assert.equal(
    resolveAutoMarkRead({
      selectedMessageId: "B",
      openedMessageId: "A",
      detailMessageId: "B",
      detailIsRead: true,
      isPlaceholderData: false,
      isFetching: false,
    }),
    "record_read",
  );
  // Manual click on open message stays already_handled.
  assert.equal(
    resolveAutoMarkRead({
      selectedMessageId: "B",
      openedMessageId: "B",
      detailMessageId: "B",
      detailIsRead: false,
      isPlaceholderData: false,
      isFetching: false,
    }),
    "already_handled",
  );

  // 3. resolveToolbarReadToggle handles flat mode, thread scoping, and stale thread entry.
  assert.deepEqual(
    resolveToolbarReadToggle(latestRead, [latestRead, olderUnread], false, ["inbox"]),
    {
      hasUnread: false,
      nextRead: false,
      targetIds: ["latest-read"],
      title: "Отметить непрочитанным",
      shortLabel: "Непрочитано",
    },
  );
  assert.deepEqual(
    resolveToolbarReadToggle(
      latestRead,
      [latestRead, olderUnread, otherFolderUnread],
      true,
      ["inbox"],
    ),
    {
      hasUnread: true,
      nextRead: true,
      targetIds: ["older-unread"],
      title: "Отметить прочитанным",
      shortLabel: "Прочитано",
    },
  );
  const latestUnread = { ...latestRead, is_read: false };
  assert.deepEqual(
    resolveToolbarReadToggle(
      latestUnread,
      [latestUnread, olderUnread, otherFolderUnread],
      true,
      ["inbox"],
    ),
    {
      hasUnread: true,
      nextRead: true,
      targetIds: ["latest-read", "older-unread"],
      title: "Отметить цепочку прочитанной",
      shortLabel: "Прочитано",
    },
  );
  // Always trust header.is_read over a stale entry for the same message ID.
  const staleLatestInThread = { ...latestRead, is_read: false };
  assert.equal(
    resolveToolbarReadToggle(latestRead, [staleLatestInThread], true, ["inbox"]).hasUnread,
    false,
  );

  // 4. Verify component wiring uses the new helpers.
  const testDir = path.dirname(fileURLToPath(import.meta.url));
  const appSrc = readFileSync(path.resolve(testDir, "../../App.tsx"), "utf8");
  const toolbarSrc = readFileSync(
    path.resolve(testDir, "../../components/MessageToolbar.tsx"),
    "utf8",
  );
  const listSrc = readFileSync(
    path.resolve(testDir, "../../components/MessageListPane.tsx"),
    "utf8",
  );
  assert.ok(appSrc.includes("resolveAutoMarkRead("));
  assert.ok(appSrc.includes("isPlaceholderData"));
  assert.ok(appSrc.includes("isFetching"));
  assert.ok(toolbarSrc.includes("resolveToolbarReadToggle("));
  assert.ok(listSrc.includes("entry.hasUnreadInThread"));
  assert.ok(listSrc.includes("entry.unreadMessageIds"));
  assert.ok(listSrc.includes("expandBulkReadIds("));
});

test("hasActiveOutgoingSend detects transmitting and due sends without blocking future scheduled mail", () => {
  const now = 1_700_000_000;
  const item = (
    action_type: string,
    status: "pending" | "in_progress" | "completed" | "failed",
    next_retry_at: number | null,
  ) => ({
    id: "q",
    account_id: "a",
    action_type,
    payload_json: "{}",
    status,
    retry_count: 0,
    last_error: null,
    next_retry_at,
    created_at: now,
  });

  assert.equal(hasActiveOutgoingSend(null, now), false);
  assert.equal(hasActiveOutgoingSend(undefined, now), false);
  assert.equal(hasActiveOutgoingSend({ items: [] }, now), false);
  assert.equal(hasActiveOutgoingSend({ items: [item("set_read", "in_progress", null)] }, now), false);
  assert.equal(hasActiveOutgoingSend({ items: [item("set_read", "pending", null)] }, now), false);
  assert.equal(hasActiveOutgoingSend({ items: [item("send_email", "completed", null)] }, now), false);
  assert.equal(hasActiveOutgoingSend({ items: [item("send_email", "failed", null)] }, now), false);
  assert.equal(hasActiveOutgoingSend({ items: [item("send_email", "pending", now + 3600)] }, now), false);
  assert.equal(hasActiveOutgoingSend({ items: [item("send_email", "pending", null)] }, now), true);
  assert.equal(hasActiveOutgoingSend({ items: [item("send_email", "pending", now + 7)] }, now), true);
  assert.equal(hasActiveOutgoingSend({ items: [item("send_email", "in_progress", now + 3600)] }, now), true);

  const testDir = path.dirname(fileURLToPath(import.meta.url));
  const updatesSrc = readFileSync(
    path.resolve(testDir, "../../components/AppUpdates.tsx"),
    "utf8",
  );
  const sidebarSrc = readFileSync(
    path.resolve(testDir, "../../components/SidebarPane.tsx"),
    "utf8",
  );
  assert.ok(updatesSrc.includes("pendingUndoSend"));
  assert.ok(updatesSrc.includes("hasActiveOutgoingSend"));
  assert.ok(sidebarSrc.includes("syncStatus.last_error"));
});
