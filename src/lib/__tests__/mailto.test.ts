import assert from "node:assert/strict";
import test from "node:test";
import { bindMailtoLinks, mailtoDraft } from "../mailto.ts";

test("status links preserve the subject and individual Russian response lines", () => {
  for (const lines of [
    ["Номер поручения: 42", "Статус: Исполнено"],
    ["Номер поручения: 42", "Статус: Исполнение невозможно", "Комментарий владельца ресурса связи:"],
  ]) {
    const href = "mailto:status@example.org?subject=4%20example-id&body=" + encodeURIComponent(lines.join("\n"));
    assert.deepEqual(mailtoDraft(href, "work", []), {
      mode: "new", accountId: "work", draftId: null,
      to: "status@example.org", cc: "", bcc: "", subject: "4 example-id",
      html: "<p>" + lines.join("<br/>") + "</p>", inReplyTo: null, references: null,
    });
  }
});

test("mailto treats body as plain text and uses the receiving account's signature", () => {
  const draft = mailtoDraft(
    "MAILTO:box+tag%40example.org?cc=team@example.org&SUBJECT=A+B%26C&body=%3Cb%3E%0D%0A%26test" +
    "&bcc=hidden@example.org&attach=file.txt&from=another@example.org",
    "work",
    ["home", "work"].map(id => ({
      id, account_id: id, name: id, body_html: "", body_plain: id, is_default_new: true,
      is_default_reply: false, created_at: 1, updated_at: 1,
    })),
  );
  assert.ok(draft);
  assert.equal(draft.to, "box+tag@example.org");
  assert.equal(draft.cc, "team@example.org");
  assert.equal(draft.subject, "A+B&C");
  assert.equal(draft.bcc, "");
  assert.equal(draft.attachments, undefined);
  assert.equal(draft.html, '<p>&lt;b&gt;<br/>&amp;test</p><div data-am-signature="true"><p>-- </p><p>work</p></div>');
});

test("invalid addresses, injected headers and other schemes cannot create a draft", () => {
  for (const href of [
    "https://example.org", "javascript:void(0)", "mailto://user@example.org", "mailto:not-an-address",
    "mailto:u@example.org?subject=hello%0D%0ABcc:spy@example.org",
    "mailto:?to=user@example.org%0Aextra@example.org", "mailto:u@example.org?body=%ZZ",
  ]) assert.equal(mailtoDraft(href, "work", []), null);
});

test("the frame intercepts trusted mailto clicks on links and their descendants, and cleans up", () => {
  const listeners = new Set<(event: MouseEvent) => void>();
  const doc = {
    addEventListener(name: string, handler: (event: MouseEvent) => void) {
      assert.equal(name, "click");
      listeners.add(handler);
    },
    removeEventListener(_name: string, handler: (event: MouseEvent) => void) {
      listeners.delete(handler);
    },
  } as unknown as Document;
  const opened: string[] = [];
  const cleanup = bindMailtoLinks(doc, href => opened.push(href));
  const click = (href: string, nested: boolean, isTrusted = true) => {
    let prevented = false;
    const link = { getAttribute: (name: string) => name === "href" ? href : null };
    const closest = (selector: string) => selector.includes("a[href]") ? link : null;
    const target = nested ? { closest } : { ...link, closest };
    const event = { target, button: 0, isTrusted, preventDefault: () => { prevented = true; } };
    listeners.forEach(handler => handler(event as unknown as MouseEvent));
    return prevented;
  };
  const href = "mailto:status@example.org";
  assert.ok(click(href, false));
  assert.ok(click(href, true));
  assert.ok(click(href, true, false));
  assert.equal(click("https://example.org", true), false);
  cleanup();
  assert.equal(click(href, false), false);
  assert.deepEqual(opened, [href, href]);
});
