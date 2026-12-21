import test from "node:test";
import assert from "node:assert/strict";
import { draggedIds, droppedIds } from "../messageDrag.ts";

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
  const views = mailboxViews([folder, {...folder,id:"s2",name:"Отправленные (2)",remote_name:"Отправленные"},
    {...folder,id:"s3",name:"Отправленные · Архив",remote_name:"Archive/Sent"}]);
  assert.equal(views.length, 2);
  assert.deepEqual(views[0].memberIds, ["s","s2"]);
  assert.equal(views[0].unread_count, 2);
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
  renderTemplateHtml,
  renderTemplateText,
  resolveDefaultSignature,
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
