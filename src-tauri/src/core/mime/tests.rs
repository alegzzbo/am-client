use super::{parse_eml, parse_eml_async};
use crate::core::error::CoreError;

#[test]
fn repairs_broken_charset_after_transfer_decoding() {
    for label in ["utf-8", "us-ascii", "iso-8859-1", "unknown"] {
        let raw = format!("From: test@example.org\r\nContent-Type: text/plain; charset={label}\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n=CF=F0=E8=E2=E5=F2");
        let mail = parse_eml(raw.as_bytes()).expect("legacy");
        assert_eq!(mail.snippet, "Привет");
        assert_eq!(mail.text_plain.as_deref(), Some("Привет"));
    }
    let raw = b"From: a@example.org\r\nContent-Type: text/html\r\n\r\n<meta charset=koi8-r><p>\xf0\xd2\xc9\xd7\xc5\xd4</p>";
    assert!(parse_eml(raw).expect("koi8-r").text_html.expect("html").contains("Привет"));
    assert!(super::parse_eml_with_charset(raw, Some("bad-label")).is_err());
}

#[test]
fn parses_utf8_cyrillic_plain_email_and_threading_headers() {
    let raw = concat!(
        "From: =?UTF-8?B?0JjQstCw0L0g0J/QtdGC0YDQvtCy?= <ivan@example.ru>\r\n",
        "To: =?UTF-8?B?0JzQsNGA0LjRjw==?= <maria@example.org>, team@example.org\r\n",
        "Cc: boss@example.org\r\n",
        "Subject: =?UTF-8?B?UmU6INCe0YLRh9C10YIg0LfQsCBBMQ==?=\r\n",
        "Date: Thu, 17 Dec 2026 12:30:00 +0300\r\n",
        "Message-ID: <reply-2@example.ru>\r\n",
        "In-Reply-To: <root-1@example.ru>\r\n",
        "References: <root-1@example.ru> <mid-1@example.ru>\r\n",
        "Content-Type: text/plain; charset=utf-8\r\n",
        "\r\n",
        "Привет, Мария!\r\n\r\nВысылаю итоговый отчёт по проекту.\r\n"
    );

    let parsed = parse_eml(raw.as_bytes()).expect("parse utf8 email");
    assert_eq!(parsed.subject, "Re: Отчет за A1");
    assert_eq!(
        parsed.from.as_ref().and_then(|a| a.name.as_deref()),
        Some("Иван Петров")
    );
    assert_eq!(
        parsed.from.as_ref().map(|a| a.email.as_str()),
        Some("ivan@example.ru")
    );
    assert_eq!(parsed.from_display, "Иван Петров <ivan@example.ru>");
    assert_eq!(parsed.to.len(), 2);
    assert_eq!(parsed.to[0].name.as_deref(), Some("Мария"));
    assert_eq!(parsed.to[0].email, "maria@example.org");
    assert_eq!(parsed.cc.len(), 1);
    assert_eq!(parsed.cc[0].email, "boss@example.org");
    assert!(parsed.date_ts.expect("date_ts") > 1_700_000_000);
    assert_eq!(parsed.message_id_header.as_deref(), Some("<reply-2@example.ru>"));
    assert_eq!(parsed.in_reply_to.as_deref(), Some("<root-1@example.ru>"));
    assert_eq!(
        parsed.references_header.as_deref(),
        Some("<root-1@example.ru> <mid-1@example.ru>")
    );
    assert_eq!(parsed.thread_id.as_deref(), Some("<root-1@example.ru>"));
    assert!(parsed.text_plain.as_deref().expect("plain").contains("Привет, Мария!"));
    assert!(parsed.text_html.is_none());
    assert!(parsed.snippet.contains("Привет, Мария! Высылаю итоговый отчёт"));
    assert!(parsed.attachments.is_empty());
}

#[test]
fn parses_legacy_cyrillic_koi8r_and_windows1251() {
    // "Привет мир" in KOI8-R bytes:
    // П=0xF0, р=0xD2, и=0xC9, в=0xD7, е=0xC5, т=0xD4, ' '=0x20, м=0xCD, и=0xC9, р=0xD2
    // Base64 of "Привет" (F0 D2 C9 D7 C5 D4) = "8NLJ18XU"
    let mut koi8_raw = Vec::new();
    koi8_raw.extend_from_slice(
        b"From: sender@legacy.ru\r\nSubject: =?KOI8-R?B?8NLJ18XU?=\r\nContent-Type: text/plain; charset=koi8-r\r\nContent-Transfer-Encoding: 8bit\r\n\r\n",
    );
    koi8_raw.extend_from_slice(&[0xF0, 0xD2, 0xC9, 0xD7, 0xC5, 0xD4, b' ', 0xCD, 0xC9, 0xD2]);

    let parsed_koi8 = parse_eml(&koi8_raw).expect("parse koi8-r");
    assert_eq!(parsed_koi8.subject, "Привет");
    assert_eq!(parsed_koi8.text_plain.as_deref(), Some("Привет мир"));

    // "Отчет" in Windows-1251 bytes: О=0xCE, т=0xF2, ч=0xF7, е=0xE5, т=0xF2
    let mut cp1251_raw = Vec::new();
    cp1251_raw.extend_from_slice(
        b"From: buh@legacy.ru\r\nSubject: =?Windows-1251?Q?=CE=F2=F7=E5=F2?=\r\nContent-Type: text/plain; charset=windows-1251\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n=CE=F2=F7=E5=F2 =E3=EE=F2=EE=E2",
    );
    let parsed_1251 = parse_eml(&cp1251_raw).expect("parse windows-1251");
    assert_eq!(parsed_1251.subject, "Отчет");
    assert_eq!(parsed_1251.text_plain.as_deref(), Some("Отчет готов"));
}

#[test]
fn parses_multipart_mixed_related_alternative_inline_and_attachment() {
    // Minimal 1x1 PNG header bytes (base64: iVBORw0KGgo=) and PDF header (%PDF-1.4\n -> JVBERi0xLjQK)
    let raw = concat!(
        "From: Anna <anna@company.com>\r\n",
        "To: Bob <bob@company.com>\r\n",
        "Subject: Quarterly Package\r\n",
        "MIME-Version: 1.0\r\n",
        "Content-Type: multipart/mixed; boundary=\"MIXED\"\r\n",
        "\r\n",
        "--MIXED\r\n",
        "Content-Type: multipart/related; boundary=\"RELATED\"\r\n",
        "\r\n",
        "--RELATED\r\n",
        "Content-Type: multipart/alternative; boundary=\"ALT\"\r\n",
        "\r\n",
        "--ALT\r\n",
        "Content-Type: text/plain; charset=utf-8\r\n",
        "\r\n",
        "Plain version of the report.\r\n",
        "--ALT\r\n",
        "Content-Type: text/html; charset=utf-8\r\n",
        "\r\n",
        "<html><body><h1>Report</h1><img src=\"cid:logo@company.com\"/></body></html>\r\n",
        "--ALT--\r\n",
        "--RELATED\r\n",
        "Content-Type: image/png; name=\"logo.png\"\r\n",
        "Content-Disposition: inline; filename=\"logo.png\"\r\n",
        "Content-ID: <logo@company.com>\r\n",
        "Content-Transfer-Encoding: base64\r\n",
        "\r\n",
        "iVBORw0KGgo=\r\n",
        "--RELATED--\r\n",
        "--MIXED\r\n",
        "Content-Type: application/pdf; name=\"invoice.pdf\"\r\n",
        "Content-Disposition: attachment; filename=\"invoice.pdf\"\r\n",
        "Content-Transfer-Encoding: base64\r\n",
        "\r\n",
        "JVBERi0xLjQK\r\n",
        "--MIXED--\r\n"
    );

    let parsed = parse_eml(raw.as_bytes()).expect("parse complex multipart");
    assert_eq!(parsed.subject, "Quarterly Package");
    assert_eq!(parsed.text_plain.as_deref(), Some("Plain version of the report."));
    assert!(
        parsed
            .text_html
            .as_deref()
            .expect("html")
            .contains("cid:logo@company.com")
    );

    assert_eq!(parsed.attachments.len(), 2);
    let pdf = parsed
        .attachments
        .iter()
        .find(|a| a.filename == "invoice.pdf")
        .expect("pdf attachment");
    assert_eq!(pdf.content_type, "application/pdf");
    assert!(!pdf.is_inline);
    assert_eq!(pdf.data, b"%PDF-1.4\n");
    assert_eq!(pdf.size_bytes, 9);

    let inline_img = parsed
        .attachments
        .iter()
        .find(|a| a.filename == "logo.png")
        .expect("inline image");
    assert_eq!(inline_img.content_type, "image/png");
    assert!(inline_img.is_inline);
    assert_eq!(inline_img.content_id.as_deref(), Some("logo@company.com"));
    assert_eq!(inline_img.data, b"\x89PNG\r\n\x1a\n");

    let upsert = parsed
        .to_upsert_message("acc-1", "fld-1", Some(42), false, true, false, 1_700_000_000)
        .expect("to_upsert_message");
    assert!(upsert.has_attachments);
    assert_eq!(upsert.remote_uid, Some(42));
}

#[test]
fn parses_nested_rfc822_email_attachment() {
    let raw = concat!(
        "From: forwarder@example.com\r\n",
        "To: recipient@example.com\r\n",
        "Subject: Fwd: Original notice\r\n",
        "Content-Type: multipart/mixed; boundary=\"OUTER\"\r\n",
        "\r\n",
        "--OUTER\r\n",
        "Content-Type: text/plain; charset=utf-8\r\n",
        "\r\n",
        "See forwarded message below.\r\n",
        "--OUTER\r\n",
        "Content-Type: message/rfc822\r\n",
        "Content-Disposition: attachment; filename=\"original.eml\"\r\n",
        "\r\n",
        "From: Alice <alice@origin.org>\r\n",
        "Subject: Original notice\r\n",
        "Date: Wed, 16 Dec 2026 10:00:00 +0000\r\n",
        "\r\n",
        "Nested message body text.\r\n",
        "--OUTER--\r\n"
    );

    let parsed = parse_eml(raw.as_bytes()).expect("parse nested rfc822");
    assert_eq!(parsed.nested_messages.len(), 1);
    assert_eq!(parsed.nested_messages[0].subject, "Original notice");
    assert_eq!(
        parsed.nested_messages[0]
            .from
            .as_ref()
            .map(|f| f.email.as_str()),
        Some("alice@origin.org")
    );
    assert!(
        parsed.nested_messages[0]
            .text_plain
            .as_deref()
            .expect("nested plain")
            .contains("Nested message body text.")
    );
    assert!(
        parsed
            .attachments
            .iter()
            .any(|a| a.filename == "original.eml" && a.content_type == "message/rfc822")
    );
}

#[test]
fn handles_non_standard_html_only_truncated_and_empty_inputs() {
    assert!(matches!(parse_eml(b""), Err(CoreError::MimeParse(_))));

    // HTML-only email without Subject, Date, or From must still produce plain text & snippet for FTS5.
    let html_only = concat!(
        "Content-Type: text/html; charset=utf-8\r\n",
        "\r\n",
        "<div><p>Важное   уведомление</p><p>без заголовков</p></div>"
    );
    let parsed_html = parse_eml(html_only.as_bytes()).expect("parse html-only");
    assert_eq!(parsed_html.subject, "");
    assert_eq!(parsed_html.from, None);
    assert_eq!(parsed_html.date_ts, None);
    assert!(parsed_html.text_html.is_some());
    assert!(
        parsed_html
            .text_plain
            .as_deref()
            .expect("derived plain")
            .contains("Важное")
    );
    assert!(parsed_html.snippet.contains("Важное уведомление"));

    // Unterminated multipart with malformed base64 should degrade gracefully without panicking.
    let broken = concat!(
        "From: weird@example.com\r\n",
        "Subject: Truncated\r\n",
        "Content-Type: multipart/mixed; boundary=\"BROKEN\"\r\n",
        "\r\n",
        "--BROKEN\r\n",
        "Content-Type: text/plain\r\n",
        "\r\n",
        "Still readable text\r\n",
        "--BROKEN\r\n",
        "Content-Type: application/octet-stream\r\n",
        "Content-Disposition: attachment; filename=\"bad.bin\"\r\n",
        "Content-Transfer-Encoding: base64\r\n",
        "\r\n",
        "%%%NOT_VALID_BASE64%%%"
    );
    let parsed_broken = parse_eml(broken.as_bytes()).expect("graceful parse");
    assert_eq!(parsed_broken.subject, "Truncated");
    assert!(
        parsed_broken
            .text_plain
            .as_deref()
            .expect("plain")
            .contains("Still readable text")
    );
    assert_eq!(parsed_broken.attachments.len(), 1);
}

#[tokio::test]
async fn async_parse_eml_runs_via_spawn_blocking() {
    let raw = b"From: async@example.com\r\nSubject: Async MIME\r\n\r\nHello from blocking pool".to_vec();
    let parsed = parse_eml_async(raw).await.expect("async parse");
    assert_eq!(parsed.subject, "Async MIME");
    assert_eq!(parsed.text_plain.as_deref(), Some("Hello from blocking pool"));
}
