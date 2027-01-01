use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

use crate::commands::dto::{
    CommandError, DeleteMessageRequest, MoveMessageRequest, ProcessQueueRequest, SetFlaggedRequest,
    SetPinnedRequest, SetReadRequest, SetSnoozedRequest, SyncAccountRequest,
};
use crate::core::db::Database;
use crate::core::db::folders::upsert_folder;
use crate::core::db::messages::{save_message_full, set_attachment_downloaded};
use crate::core::db::models::{
    AuthType, FolderType, NewAttachment, NewFolder, SyncStatus, UpsertMessage,
};
use crate::core::db::search::parse_search_query;
use crate::core::error::{CoreError, CoreResult};
use crate::core::events::{
    NewMessagesEvent, NoopEventSink, QueueUpdatedEvent, SyncErrorEvent, SyncEventSink,
    SyncProgressEvent, SyncStage,
};
use crate::core::imap::{ImapClient, ImapSecurity, MailboxState, RemoteFolder, RemoteMessage};
use crate::core::secrets::{InMemorySecretStore, SecretStore};
use crate::core::service::{
    CreateAccountRequest, ListMessagesRequest, MailService, SearchMessagesRequest,
    SendEmailRequest, UpdateAccountRequest, default_imap_security, default_smtp_security,
};
use crate::core::smtp::{OutgoingEmail, SmtpClient, SmtpSecurity};

#[derive(Default)]
struct RecordingEventSink {
    progress: Mutex<Vec<SyncProgressEvent>>,
    new_messages: Mutex<Vec<NewMessagesEvent>>,
    queue_updates: Mutex<Vec<QueueUpdatedEvent>>,
    errors: Mutex<Vec<SyncErrorEvent>>,
}

impl SyncEventSink for RecordingEventSink {
    fn emit_sync_progress(&self, event: SyncProgressEvent) {
        self.progress.lock().expect("lock").push(event);
    }

    fn emit_new_messages(&self, event: NewMessagesEvent) {
        self.new_messages.lock().expect("lock").push(event);
    }

    fn emit_queue_updated(&self, event: QueueUpdatedEvent) {
        self.queue_updates.lock().expect("lock").push(event);
    }

    fn emit_sync_error(&self, event: SyncErrorEvent) {
        self.errors.lock().expect("lock").push(event);
    }
}

struct StubImap {
    raw_msg: Vec<u8>,
}

#[async_trait]
impl ImapClient for StubImap {
    async fn test_connection(&mut self) -> CoreResult<()> {
        Ok(())
    }

    async fn list_folders(&mut self) -> CoreResult<Vec<RemoteFolder>> {
        Ok(vec![RemoteFolder {
            name: "INBOX".to_owned(),
            remote_name: "INBOX".to_owned(),
            folder_type: FolderType::Inbox,
            delimiter: Some("/".to_owned()),
            selectable: true,
            has_special_use: false,
        }])
    }

    async fn select_folder(&mut self, _remote_name: &str) -> CoreResult<MailboxState> {
        Ok(MailboxState {
            uid_validity: Some(10),
            exists: 2,
            uid_next: Some(106),
        })
    }

    async fn list_uids_after(
        &mut self,
        _remote_name: &str,
        after_uid: u32,
        _limit: usize,
    ) -> CoreResult<Vec<u32>> {
        // The snoozed message still exists alongside the incoming message.
        Ok([102, 105].into_iter().filter(|uid| *uid > after_uid).collect())
    }

    async fn fetch_messages(
        &mut self,
        _remote_name: &str,
        uids: &[u32],
    ) -> CoreResult<Vec<RemoteMessage>> {
        if uids.contains(&105) {
            Ok(vec![RemoteMessage {
                uid: 105,
                is_read: false,
                is_flagged: false,
                is_pinned: false,
                internal_date_ts: Some(1_797_500_000),
                raw_size: self.raw_msg.len() as i64,
                raw_rfc822: self.raw_msg.clone(),
            }])
        } else {
            Ok(Vec::new())
        }
    }

    async fn set_flags(
        &mut self,
        _remote_name: &str,
        _uid: u32,
        _seen: Option<bool>,
        _flagged: Option<bool>,
        _pinned: Option<bool>,
    ) -> CoreResult<()> {
        Ok(())
    }

    async fn move_message(
        &mut self,
        _from_folder: &str,
        _uid: u32,
        _to_folder: &str,
    ) -> CoreResult<()> {
        Ok(())
    }

    async fn delete_message(&mut self, _remote_name: &str, _uid: u32) -> CoreResult<()> {
        Ok(())
    }

    async fn append_message(
        &mut self,
        _remote_name: &str,
        _flags: Option<&str>,
        _raw_rfc822: &[u8],
    ) -> CoreResult<()> {
        Ok(())
    }

    async fn logout(&mut self) -> CoreResult<()> {
        Ok(())
    }
}

struct StubSmtp;

#[async_trait]
impl SmtpClient for StubSmtp {
    async fn test_connection(&self) -> CoreResult<()> {
        Ok(())
    }

    async fn send_email(&self, _email: &OutgoingEmail) -> CoreResult<Vec<u8>> {
        Ok(b"From: a@b.com\r\nSubject: ok\r\n\r\nhi".to_vec())
    }

    async fn send_email_raw(&self, _email: &OutgoingEmail, _rfc822_bytes: &[u8]) -> CoreResult<Vec<u8>> {
        Ok(b"From: a@b.com\r\nSubject: ok\r\n\r\nhi".to_vec())
    }
}

#[test]
fn parses_all_spec_section_9_search_operators_and_preserves_phrases() {
    let parsed = parse_search_query(
        r#"from:ivan@example.com to:team@company.ru subj:"квартальный отчет" has:attachment ext:.PDF filename:invoice is:unread is:flagged is:pinned in:inbox after:2026-01-01 before:2026-12-31 "точная фраза" договор"#,
    );

    assert_eq!(parsed.from_contains.as_deref(), Some("ivan@example.com"));
    assert_eq!(parsed.to_contains.as_deref(), Some("team@company.ru"));
    assert_eq!(parsed.subject_contains.as_deref(), Some("квартальный отчет"));
    assert_eq!(parsed.has_attachments, Some(true));
    assert_eq!(parsed.attachment_ext.as_deref(), Some("pdf"));
    assert_eq!(
        parsed.attachment_filename_contains.as_deref(),
        Some("invoice")
    );
    assert_eq!(parsed.is_read, Some(false));
    assert_eq!(parsed.is_flagged, Some(true));
    assert_eq!(parsed.is_pinned, Some(true));
    assert_eq!(parsed.folder_query.as_deref(), Some("inbox"));
    assert!(parsed.after_ts.is_some());
    assert!(parsed.before_ts.is_some());
    assert!(parsed.before_ts.expect("before") > parsed.after_ts.expect("after"));
    assert_eq!(parsed.query, r#""точная фраза" договор"#);

    let read_filter = parse_search_query("is:read subject:акт in:archive");
    assert_eq!(read_filter.is_read, Some(true));
    assert_eq!(read_filter.subject_contains.as_deref(), Some("акт"));
    assert_eq!(read_filter.folder_query.as_deref(), Some("archive"));
    assert!(read_filter.query.is_empty());
}

#[test]
fn command_error_and_dto_serialization_round_trip() {
    let err = CommandError::from(CoreError::Credentials("vault locked".into()));
    assert_eq!(err.code, "credentials");
    assert!(err.message.contains("vault locked"));

    let not_found = CommandError::from(CoreError::NotFound("msg-1".into()));
    assert_eq!(not_found.code, "not_found");

    assert_eq!(default_imap_security(993), ImapSecurity::Tls);
    assert_eq!(default_imap_security(143), ImapSecurity::StartTls);
    assert_eq!(default_smtp_security(465), SmtpSecurity::Tls);
    assert_eq!(default_smtp_security(587), SmtpSecurity::StartTls);

    let json = serde_json::to_string(&SyncAccountRequest {
        account_id: "acc-1".to_owned(),
        max_messages_per_folder: Some(250),
        imap_security: Some(ImapSecurity::Tls),
        smtp_security: Some(SmtpSecurity::StartTls),
    })
    .expect("serialize SyncAccountRequest");
    let back: SyncAccountRequest = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back.max_messages_per_folder, Some(250));

    // Verify all small action DTOs deserialize cleanly from minimal JSON payloads.
    let _: SetReadRequest =
        serde_json::from_str(r#"{"message_id":"m1","is_read":true}"#).expect("SetRead");
    let _: SetFlaggedRequest =
        serde_json::from_str(r#"{"message_id":"m1","is_flagged":true}"#).expect("SetFlagged");
    let _: SetPinnedRequest =
        serde_json::from_str(r#"{"message_id":"m1","is_pinned":false}"#).expect("SetPinned");
    let _: SetSnoozedRequest =
        serde_json::from_str(r#"{"message_id":"m1","snoozed_until_ts":1800000000}"#)
            .expect("SetSnoozed");
    let _: MoveMessageRequest =
        serde_json::from_str(r#"{"message_id":"m1","target_folder_id":"f2"}"#)
            .expect("MoveMessage");
    let del: DeleteMessageRequest =
        serde_json::from_str(r#"{"message_id":"m1"}"#).expect("DeleteMessage default permanent");
    assert!(!del.permanent);
    let _: ProcessQueueRequest =
        serde_json::from_str(r#"{"account_id":"a1"}"#).expect("ProcessQueue");
}

#[tokio::test]
async fn service_account_secrets_search_attachments_optimistic_actions_and_events() {
    let tmp = TempDir::new().expect("tempdir");
    let db = Database::open_in_memory().expect("db");
    let secrets = Arc::new(InMemorySecretStore::new());
    let service = MailService::new(
        db.clone(),
        Arc::clone(&secrets) as Arc<dyn SecretStore>,
        tmp.path().to_path_buf(),
    );
    let sink = RecordingEventSink::default();

    // 1. Account creation stores secret only in SecretStore, rotates on update, cleans up on delete.
    let acc = service
        .create_account(CreateAccountRequest {
            email: "alex@company.ru".to_owned(),
            display_name: "Алексей".to_owned(),
            imap_host: "imap.company.ru".to_owned(),
            imap_port: 993,
            smtp_host: "smtp.company.ru".to_owned(),
            smtp_port: 465,
            auth_type: AuthType::Password,
            secret: "initial-pass".to_owned(),
            imap_security: None,
            smtp_security: None,
            verify_connection: Some(false),
            crypto_scheme: Some(0),
            auto_sign: Some(false),
            auto_encrypt: Some(false),
            sign_cert_thumbprint: None,
            auto_decrypt: Some(false),
            auto_verify: Some(false),
        })
        .await
        .expect("create account");

    assert_eq!(
        secrets
            .get_secret(&acc.credential_ref)
            .expect("get secret")
            .as_deref(),
        Some("initial-pass")
    );
    assert_eq!(service.list_accounts().await.expect("list").len(), 1);

    let updated = service
        .update_account(UpdateAccountRequest {
            id: acc.id.clone(),
            email: acc.email.clone(),
            display_name: "Алексей С.".to_owned(),
            imap_host: acc.imap_host.clone(),
            imap_port: 993,
            smtp_host: acc.smtp_host.clone(),
            smtp_port: 465,
            auth_type: AuthType::Password,
            secret: Some("rotated-pass".to_owned()),
            imap_security: None,
            smtp_security: None,
            verify_connection: Some(false),
            crypto_scheme: Some(0),
            auto_sign: Some(false),
            auto_encrypt: Some(false),
            sign_cert_thumbprint: None,
            auto_decrypt: Some(false),
            auto_verify: Some(false),
        })
        .await
        .expect("update account");
    assert_eq!(updated.display_name, "Алексей С.");
    assert_eq!(
        secrets
            .get_secret(&acc.credential_ref)
            .expect("get rotated")
            .as_deref(),
        Some("rotated-pass")
    );

    // 2. Seed folders, messages, and a downloaded attachment to test listing, smart search, and detail APIs.
    let (inbox, sent, trash, msg1_id, msg2_id, att_id) = db
        .with_tx(|tx| {
            let inbox = upsert_folder(
                tx,
                &NewFolder {
                    id: None,
                    account_id: acc.id.clone(),
                    name: "Inbox".to_owned(),
                    remote_name: "INBOX".to_owned(),
                    folder_type: FolderType::Inbox,
                    unread_count: 0,
                    uid_validity: Some(10),
                    last_synced_uid: 102,
                },
            )?;
            let sent = upsert_folder(
                tx,
                &NewFolder {
                    id: None,
                    account_id: acc.id.clone(),
                    name: "Sent".to_owned(),
                    remote_name: "Sent".to_owned(),
                    folder_type: FolderType::Sent,
                    unread_count: 0,
                    uid_validity: Some(11),
                    last_synced_uid: 0,
                },
            )?;
            let trash = upsert_folder(
                tx,
                &NewFolder {
                    id: None,
                    account_id: acc.id.clone(),
                    name: "Trash".to_owned(),
                    remote_name: "Trash".to_owned(),
                    folder_type: FolderType::Trash,
                    unread_count: 0,
                    uid_validity: Some(12),
                    last_synced_uid: 0,
                },
            )?;

            let m1 = save_message_full(
                tx,
                &UpsertMessage {
                    id: None,
                    account_id: acc.id.clone(),
                    folder_id: inbox.id.clone(),
                    remote_uid: Some(101),
                    message_id_header: Some("<m1@company.ru>".to_owned()),
                    in_reply_to: None,
                    references_header: None,
                    thread_id: Some("t1".to_owned()),
                    subject: "Счет за март".to_owned(),
                    from_addr: "Ivan <ivan@vendor.ru>".to_owned(),
                    to_addrs_json: r#"[{"email":"alex@company.ru"}]"#.to_owned(),
                    cc_addrs_json: "[]".to_owned(),
                    date_ts: 1_772_323_200, // 2026-03-01T00:00:00Z
                    snippet: "Во вложении счет".to_owned(),
                    is_read: false,
                    is_flagged: false,
                    is_pinned: false,
                    snoozed_until_ts: None,
                    has_attachments: true,
                    raw_size: 2048,
                    crypto_scheme: 0,
                    is_signed: false,
                    is_encrypted: false,
                    signature_state: 0,
                    signature_summary: String::new(),
                },
                Some("Просим оплатить счет-фактуру до конца недели."),
                Some("<p>Просим оплатить счет-фактуру.</p>"),
                None,
                None,
                &[NewAttachment {
                    id: None,
                    filename: "invoice_march.pdf".to_owned(),
                    content_type: "application/pdf".to_owned(),
                    size_bytes: 9,
                    content_id: None,
                    local_path: None,
                    is_downloaded: false,
                }],
            )?;

            let att_path = tmp.path().join("invoice_march.pdf");
            std::fs::write(&att_path, b"%PDF-1.4\n").expect("write att");
            set_attachment_downloaded(
                tx,
                &m1.attachments[0].id,
                att_path.to_string_lossy().as_ref(),
            )?;

            let m2 = save_message_full(
                tx,
                &UpsertMessage {
                    id: None,
                    account_id: acc.id.clone(),
                    folder_id: inbox.id.clone(),
                    remote_uid: Some(102),
                    message_id_header: Some("<m2@company.ru>".to_owned()),
                    in_reply_to: None,
                    references_header: None,
                    thread_id: Some("t2".to_owned()),
                    subject: "Старое напоминание".to_owned(),
                    from_addr: "HR <hr@company.ru>".to_owned(),
                    to_addrs_json: r#"[{"email":"alex@company.ru"}]"#.to_owned(),
                    cc_addrs_json: "[]".to_owned(),
                    date_ts: 1_770_000_000,
                    snippet: "Обычное письмо".to_owned(),
                    is_read: true,
                    is_flagged: false,
                    is_pinned: false,
                    snoozed_until_ts: Some(1_000), // already due for unsnooze!
                    has_attachments: false,
                    raw_size: 512,
                    crypto_scheme: 0,
                    is_signed: false,
                    is_encrypted: false,
                    signature_state: 0,
                    signature_summary: String::new(),
                },
                Some("Текст напоминания"),
                None,
                None,
                None,
                &[],
            )?;

            Ok((
                inbox,
                sent,
                trash,
                m1.header.id,
                m2.header.id,
                m1.attachments[0].id.clone(),
            ))
        })
        .expect("seed");

    assert_eq!(service.list_folders(&acc.id).await.expect("folders").len(), 3);

    // Paginated listing.
    let page1 = service
        .list_messages(ListMessagesRequest {
            folder_id: inbox.id.clone(),
            limit: 1,
            offset: 0,
            ..Default::default()
        })
        .await
        .expect("page1");
    assert_eq!(page1.total, 2);
    assert_eq!(page1.items.len(), 1);
    assert!(page1.has_more);
    assert_eq!(page1.items[0].id, msg1_id);

    // Smart query search combining operators + FTS5!
    let smart_hits = service
        .search_messages(SearchMessagesRequest {
            query: "from:ivan@vendor.ru in:inbox has:attachment ext:pdf filename:march is:unread after:2026-01-01 before:2026-12-31 оплатить".to_owned(),
            account_id: Some(acc.id.clone()),
            ..Default::default()
        })
        .await
        .expect("smart search");
    assert_eq!(smart_hits.len(), 1);
    assert_eq!(smart_hits[0].message.id, msg1_id);

    // Message detail & downloaded attachment bytes.
    let detail = service.get_message_detail(&msg1_id).await.expect("detail");
    assert_eq!(detail.attachments.len(), 1);
    let att_payload = service.get_attachment(&att_id).await.expect("attachment");
    assert_eq!(att_payload.bytes.as_deref(), Some(&b"%PDF-1.4\n"[..]));

    // 3. Optimistic actions -> SQLite updated immediately + sync_queue populated + events emitted.
    let read_hdr = service
        .set_message_read(&msg1_id, true, &sink)
        .await
        .expect("set read");
    assert!(read_hdr.is_read);
    let flag_hdr = service
        .set_message_flagged(&msg1_id, true, &sink)
        .await
        .expect("set flagged");
    assert!(flag_hdr.is_flagged);
    let pin_hdr = service
        .set_message_pinned(&msg1_id, true, &sink)
        .await
        .expect("set pinned");
    assert!(pin_hdr.is_pinned);
    let snooze_hdr = service
        .set_message_snoozed(&msg1_id, Some(2_000_000_000))
        .await
        .expect("set snoozed");
    assert_eq!(snooze_hdr.snoozed_until_ts, Some(2_000_000_000));

    // Soft delete moves to Trash; permanent delete removes permanently.
    let soft_del = service
        .delete_message(&msg1_id, false, &sink)
        .await
        .expect("soft delete");
    assert!(soft_del.moved_to_trash);
    assert_eq!(soft_del.trash_folder_id.as_deref(), Some(trash.id.as_str()));

    let perm_del = service
        .delete_message(&msg1_id, true, &sink)
        .await
        .expect("perm delete");
    assert!(!perm_del.moved_to_trash);

    // Enqueue outgoing email -> picks up Sent folder automatically.
    let queued_send = service
        .send_email(
            SendEmailRequest {
                account_id: acc.id.clone(),
                email: OutgoingEmail {
                    from: "alex@company.ru".to_owned(),
                    to: vec!["bob@example.com".to_owned()],
                    cc: vec![],
                    bcc: vec![],
                    reply_to: None,
                    in_reply_to: None,
                    references: None,
                    subject: "Привет".to_owned(),
                    text_plain: Some("Текст".to_owned()),
                    text_html: None,
                    attachments: vec![],
                    read_receipt_to: None,
                },
                draft_message_id: None,
                attached_message_id: None,
                send_at_ts: Some(0), // Exercise the ready queue without the undo window.
                protection: None,
            },
            &sink,
        )
        .await
        .expect("send email");
    assert_eq!(queued_send.action_type, "send_email");
    assert!(queued_send.payload_json.contains(&sent.remote_name));

    let status_before = service.get_sync_status(&acc.id).await.expect("status");
    assert!(status_before.items.iter().all(|i| i.payload_json == "{}"));
    // set_read, set_flagged, set_pinned, move_to_trash, send_email (perm_del had remote_uid=None after move)
    assert_eq!(status_before.pending_count, 5);
    assert!(!sink.queue_updates.lock().expect("lock").is_empty());

    // 4. Sync with injected clients emits progress, new messages, queue updates, and unsnoozes due msg2.
    let mut stub_imap = StubImap {
        raw_msg: b"From: news@example.com\r\nSubject: New Synced\r\n\r\nFresh body\r\n".to_vec(),
    };
    let manual = service
        .sync_account_with_clients(&acc.id, &mut stub_imap, &StubSmtp, 50, &sink)
        .await
        .expect("manual sync");
    assert_eq!(manual.queue.completed, 5);
    assert_eq!(manual.sync.total_fetched_messages, 1);
    assert_eq!(manual.unsnoozed_count, 1);
    assert_eq!(sink.new_messages.lock().expect("lock").len(), 1);
    assert_eq!(sink.new_messages.lock().expect("lock")[0].count, 1);

    let msg2_after = service.get_message_detail(&msg2_id).await.expect("msg2");
    assert_eq!(msg2_after.header.snoozed_until_ts, None);

    let stages: Vec<SyncStage> = sink
        .progress
        .lock()
        .expect("lock")
        .iter()
        .map(|e| e.stage)
        .collect();
    assert!(stages.contains(&SyncStage::Started));
    assert!(stages.contains(&SyncStage::QueueProcessed));
    assert!(stages.contains(&SyncStage::FoldersSynced));
    assert!(stages.contains(&SyncStage::Completed));

    let status_after = service.get_sync_status(&acc.id).await.expect("status after");
    assert_eq!(status_after.pending_count, 0);
    assert_eq!(status_after.completed_count, 5);
    assert!(status_after.items.iter().all(|i| i.status == SyncStatus::Completed));

    // 5. Deleting account clears keyring entry and SQLite records.
    service.delete_account(&acc.id).await.expect("delete account");
    assert_eq!(
        secrets
            .get_secret(&acc.credential_ref)
            .expect("secret after delete"),
        None
    );
    assert!(service.list_accounts().await.expect("list empty").is_empty());
}

#[tokio::test]
async fn create_account_verifies_real_loopback_imap_and_smtp_connections() {
    let imap_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind imap");
    let imap_port = imap_listener.local_addr().expect("addr").port();
    let smtp_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind smtp");
    let smtp_port = smtp_listener.local_addr().expect("addr").port();

    let imap_task = tokio::spawn(async move {
        let (stream, _) = imap_listener.accept().await.expect("accept imap");
        let (r, mut w) = stream.into_split();
        let mut reader = BufReader::new(r);
        w.write_all(b"* OK Ready\r\n").await.expect("greet");
        let mut line = String::new();
        loop {
            line.clear();
            if reader.read_line(&mut line).await.expect("read") == 0 {
                break;
            }
            let trimmed = line.trim_end_matches(['\r', '\n']);
            let mut parts = trimmed.splitn(2, ' ');
            let tag = parts.next().unwrap_or("A0");
            let cmd = parts.next().unwrap_or("").to_ascii_uppercase();
            if cmd == "CAPABILITY" {
                w.write_all(
                    format!("* CAPABILITY IMAP4rev1\r\n{tag} OK CAPABILITY\r\n").as_bytes(),
                )
                .await
                .expect("cap");
            } else if cmd == "LOGOUT" {
                w.write_all(format!("* BYE\r\n{tag} OK LOGOUT\r\n").as_bytes())
                    .await
                    .expect("logout");
                break;
            } else {
                w.write_all(format!("{tag} OK\r\n").as_bytes())
                    .await
                    .expect("ok");
            }
        }
    });

    let smtp_task = tokio::spawn(async move {
        let (stream, _) = smtp_listener.accept().await.expect("accept smtp");
        let (r, mut w) = stream.into_split();
        let mut reader = BufReader::new(r);
        w.write_all(b"220 localhost ESMTP\r\n")
            .await
            .expect("banner");
        let mut line = String::new();
        loop {
            line.clear();
            if reader.read_line(&mut line).await.expect("read") == 0 {
                break;
            }
            let upper = line.trim().to_ascii_uppercase();
            if upper.starts_with("EHLO") {
                w.write_all(b"250-localhost\r\n250 8BITMIME\r\n")
                    .await
                    .expect("ehlo");
            } else if upper == "QUIT" {
                w.write_all(b"221 Bye\r\n").await.expect("bye");
                break;
            } else {
                w.write_all(b"250 OK\r\n").await.expect("ok");
            }
        }
    });

    let tmp = TempDir::new().expect("tempdir");
    let db = Database::open_in_memory().expect("db");
    let secrets = Arc::new(InMemorySecretStore::new());
    let service = MailService::new(db, secrets, tmp.path().to_path_buf());

    let account = service
        .create_account(CreateAccountRequest {
            email: "verify@local.test".to_owned(),
            display_name: "Verify".to_owned(),
            imap_host: "127.0.0.1".to_owned(),
            imap_port,
            smtp_host: "127.0.0.1".to_owned(),
            smtp_port,
            auth_type: AuthType::Password,
            secret: "pass123".to_owned(),
            imap_security: Some(ImapSecurity::Plain),
            smtp_security: Some(SmtpSecurity::Plain),
            verify_connection: Some(true),
            crypto_scheme: Some(0),
            auto_sign: Some(false),
            auto_encrypt: Some(false),
            sign_cert_thumbprint: None,
            auto_decrypt: Some(false),
            auto_verify: Some(false),
        })
        .await
        .expect("verified create_account");

    assert_eq!(account.email, "verify@local.test");
    imap_task.await.expect("imap task");
    smtp_task.await.expect("smtp task");

    // Ensure NoopEventSink also compiles cleanly.
    let _ = NoopEventSink;
}

#[tokio::test]
async fn service_save_draft_pinned_filter_and_thread_listing() {
    let tmp = TempDir::new().expect("tempdir");
    let db = Database::open_in_memory().expect("db");
    let secrets = Arc::new(InMemorySecretStore::new());
    let service = MailService::new(db, secrets, tmp.path().to_path_buf());

    let acc = service
        .create_account(CreateAccountRequest {
            email: "drafts@company.ru".to_owned(),
            display_name: "Draft User".to_owned(),
            imap_host: "imap.company.ru".to_owned(),
            imap_port: 993,
            smtp_host: "smtp.company.ru".to_owned(),
            smtp_port: 465,
            auth_type: AuthType::Password,
            secret: "pass".to_owned(),
            imap_security: None,
            smtp_security: None,
            verify_connection: Some(false),
            crypto_scheme: Some(0),
            auto_sign: Some(false),
            auto_encrypt: Some(false),
            sign_cert_thumbprint: None,
            auto_decrypt: Some(false),
            auto_verify: Some(false),
        })
        .await
        .expect("account");

    // Save draft auto-creates Drafts folder and updates in place on second save.
    let d1 = service
        .save_draft(crate::core::service::SaveDraftRequest {
            protection: None,
            account_id: acc.id.clone(),
            draft_id: None,
            to: vec!["bob@example.com".to_owned()],
            cc: vec![],
            in_reply_to: None,
            references: None,
            subject: "Черновик v1".to_owned(),
            text_plain: Some("Текст 1".to_owned()),
            text_html: Some("<p>Текст 1</p>".to_owned()),
        })
        .await
        .expect("save draft 1");

    let d2 = service
        .save_draft(crate::core::service::SaveDraftRequest {
            protection: None,
            account_id: acc.id.clone(),
            draft_id: Some(d1.header.id.clone()),
            to: vec!["bob@example.com".to_owned()],
            cc: vec![],
            in_reply_to: None,
            references: None,
            subject: "Черновик v2".to_owned(),
            text_plain: Some("Текст 2".to_owned()),
            text_html: Some("<p>Текст 2</p>".to_owned()),
        })
        .await
        .expect("save draft 2");
    assert_eq!(d2.header.id, d1.header.id);
    assert_eq!(d2.header.subject, "Черновик v2");

    // Pin the draft and verify pinned_only filter returns it.
    service
        .set_message_pinned(&d2.header.id, true, &NoopEventSink)
        .await
        .expect("pin draft");

    let pinned_page = service
        .list_messages(ListMessagesRequest {
            folder_id: d2.header.folder_id.clone(),
            pinned_only: true,
            ..Default::default()
        })
        .await
        .expect("pinned page");
    assert_eq!(pinned_page.total, 1);
    assert_eq!(pinned_page.items[0].id, d2.header.id);

    let thread_empty = service
        .list_thread_messages(&acc.id, "non-existent")
        .await
        .expect("thread list");
    assert!(thread_empty.is_empty());
}

#[tokio::test]
async fn tags_cyrillic_search_saved_searches_bulk_actions_and_undo_send() {
    use crate::core::db::sync_queue::mark_in_progress;
    use crate::core::db::tags::NewSavedSearch;
    use crate::core::service::{BulkActionKind, BulkActionRequest};

    let tmp = TempDir::new().expect("tempdir");
    let db = Database::open_in_memory().expect("db");
    let secrets = Arc::new(InMemorySecretStore::new());
    let service = MailService::new(db.clone(), secrets, tmp.path().to_path_buf());

    let acc = service
        .create_account(CreateAccountRequest {
            email: "bulk@company.ru".to_owned(),
            display_name: "Bulk User".to_owned(),
            imap_host: "imap.company.ru".to_owned(),
            imap_port: 993,
            smtp_host: "smtp.company.ru".to_owned(),
            smtp_port: 465,
            auth_type: AuthType::Password,
            secret: "pass".to_owned(),
            imap_security: None,
            smtp_security: None,
            verify_connection: Some(false),
            crypto_scheme: Some(0),
            auto_sign: Some(false),
            auto_encrypt: Some(false),
            sign_cert_thumbprint: None,
            auto_decrypt: Some(false),
            auto_verify: Some(false),
        })
        .await
        .expect("account");

    let (inbox, archive, m1_id, m2_id) = db
        .with_tx(|tx| {
            let inbox = upsert_folder(
                tx,
                &NewFolder {
                    id: None,
                    account_id: acc.id.clone(),
                    name: "Inbox".to_owned(),
                    remote_name: "INBOX".to_owned(),
                    folder_type: FolderType::Inbox,
                    unread_count: 0,
                    uid_validity: Some(1),
                    last_synced_uid: 0,
                },
            )?;
            let archive = upsert_folder(
                tx,
                &NewFolder {
                    id: None,
                    account_id: acc.id.clone(),
                    name: "Archive".to_owned(),
                    remote_name: "Archive".to_owned(),
                    folder_type: FolderType::Custom,
                    unread_count: 0,
                    uid_validity: Some(2),
                    last_synced_uid: 0,
                },
            )?;

            let m1 = save_message_full(
                tx,
                &UpsertMessage {
                    id: None,
                    account_id: acc.id.clone(),
                    folder_id: inbox.id.clone(),
                    remote_uid: Some(1),
                    message_id_header: None,
                    in_reply_to: None,
                    references_header: None,
                    thread_id: None,
                    subject: "Важный договор".to_owned(),
                    from_addr: "ceo@company.ru".to_owned(),
                    to_addrs_json: "[]".to_owned(),
                    cc_addrs_json: "[]".to_owned(),
                    date_ts: 1000,
                    snippet: "договор".to_owned(),
                    is_read: false,
                    is_flagged: false,
                    is_pinned: false,
                    snoozed_until_ts: None,
                    has_attachments: false,
                    raw_size: 100,
                    crypto_scheme: 0,
                    is_signed: false,
                    is_encrypted: false,
                    signature_state: 0,
                    signature_summary: String::new(),
                },
                Some("Подписать срочно"),
                None,
                None,
                None,
                &[],
            )?;
            let m2 = save_message_full(
                tx,
                &UpsertMessage {
                    id: None,
                    account_id: acc.id.clone(),
                    folder_id: inbox.id.clone(),
                    remote_uid: Some(2),
                    message_id_header: None,
                    in_reply_to: None,
                    references_header: None,
                    thread_id: None,
                    subject: "Рассылка".to_owned(),
                    from_addr: "news@company.ru".to_owned(),
                    to_addrs_json: "[]".to_owned(),
                    cc_addrs_json: "[]".to_owned(),
                    date_ts: 1100,
                    snippet: "новости".to_owned(),
                    is_read: false,
                    is_flagged: false,
                    is_pinned: false,
                    snoozed_until_ts: None,
                    has_attachments: false,
                    raw_size: 100,
                    crypto_scheme: 0,
                    is_signed: false,
                    is_encrypted: false,
                    signature_state: 0,
                    signature_summary: String::new(),
                },
                Some("Еженедельный дайджест"),
                None,
                None,
                None,
                &[],
            )?;
            Ok((inbox, archive, m1.header.id, m2.header.id))
        })
        .expect("seed");

    // 1. Saved Searches CRUD
    let saved_search = service
        .create_saved_search(NewSavedSearch {
            name: "Важные письма".to_owned(),
            account_id: Some(acc.id.clone()),
            query: "tag:важно is:unread".to_owned(),
        })
        .await
        .expect("create saved search");
    assert_eq!(
        service
            .list_saved_searches(Some(acc.id.clone()))
            .await
            .expect("list")
            .len(),
        1
    );

    // 2. Tags + Cyrillic case-insensitive `tag:` search (`tag:важно` matches `Важно`)
    let tag = service
        .add_message_tag(&m1_id, "Важно".to_owned(), Some("#ef4444".to_owned()))
        .await
        .expect("add tag");
    assert_eq!(service.list_message_tags(&m1_id).await.expect("msg tags").len(), 1);
    let tag_summaries = service
        .list_tags(Some(acc.id.clone()))
        .await
        .expect("list tags");
    assert_eq!(tag_summaries.len(), 1);
    assert_eq!(tag_summaries[0].message_count, 1);

    let tag_hits = service
        .search_messages(SearchMessagesRequest {
            query: "tag:важно срочно".to_owned(),
            account_id: Some(acc.id.clone()),
            ..Default::default()
        })
        .await
        .expect("tag search");
    assert_eq!(tag_hits.len(), 1);
    assert_eq!(tag_hits[0].message.id, m1_id);

    // 3. Bulk Actions: MarkRead + AddTag + MoveToFolder
    let bulk_read = service
        .bulk_message_action(
            BulkActionRequest {
                message_ids: vec![m1_id.clone(), m2_id.clone()],
                action: BulkActionKind::MarkRead,
            },
            &NoopEventSink,
        )
        .await
        .expect("bulk read");
    assert_eq!(bulk_read.processed, 2);
    assert_eq!(bulk_read.failed, 0);

    let bulk_move = service
        .bulk_message_action(
            BulkActionRequest {
                message_ids: vec![m1_id.clone(), m2_id.clone()],
                action: BulkActionKind::MoveToFolder {
                    target_folder_id: archive.id.clone(),
                },
            },
            &NoopEventSink,
        )
        .await
        .expect("bulk move");
    assert_eq!(bulk_move.processed, 2);
    let inbox_after = service
        .list_messages(ListMessagesRequest {
            folder_id: inbox.id.clone(),
            ..Default::default()
        })
        .await
        .expect("inbox after");
    assert_eq!(inbox_after.total, 0);

    // Remove tag & delete saved search/tag
    service
        .remove_message_tag(&m1_id, &tag.id)
        .await
        .expect("remove tag");
    assert!(service.list_message_tags(&m1_id).await.expect("empty").is_empty());
    service.delete_tag(&tag.id).await.expect("delete tag");
    service
        .delete_saved_search(&saved_search.id)
        .await
        .expect("delete saved search");

    // 4. Undo Send (`cancel_pending_send`) cancels pending item, refuses in_progress item.
    let queued1 = service
        .send_email(
            SendEmailRequest {
                account_id: acc.id.clone(),
                email: OutgoingEmail {
                    from: "bulk@company.ru".to_owned(),
                    to: vec!["target@example.com".to_owned()],
                    cc: vec![],
                    bcc: vec![],
                    reply_to: None,
                    in_reply_to: None,
                    references: None,
                    subject: "Undo Test 1".to_owned(),
                    text_plain: Some("Wait!".to_owned()),
                    text_html: None,
                    attachments: vec![],
                    read_receipt_to: None,
                },
                draft_message_id: None,
                attached_message_id: None,
                send_at_ts: Some(2_000_000_000),
                protection: None,
            },
            &NoopEventSink,
        )
        .await
        .expect("enqueue send 1");
    let scheduled: crate::core::sync::SendEmailPayload =
        serde_json::from_str(&queued1.payload_json).expect("scheduled payload");
    assert!(!scheduled.undo_send);

    let cancel_ok = service
        .cancel_pending_send(&queued1.id, &NoopEventSink)
        .await
        .expect("cancel 1");
    assert!(cancel_ok.cancelled);

    // Second cancel on already-removed item returns false.
    let cancel_again = service
        .cancel_pending_send(&queued1.id, &NoopEventSink)
        .await
        .expect("cancel again");
    assert!(!cancel_again.cancelled);

    // In-progress item cannot be cancelled.
    let queued2 = service
        .send_email(
            SendEmailRequest {
                account_id: acc.id.clone(),
                email: OutgoingEmail {
                    from: "bulk@company.ru".to_owned(),
                    to: vec!["target@example.com".to_owned()],
                    cc: vec![],
                    bcc: vec![],
                    reply_to: None,
                    in_reply_to: None,
                    references: None,
                    subject: "Undo Test 2".to_owned(),
                    text_plain: Some("Already sending".to_owned()),
                    text_html: None,
                    attachments: vec![],
                    read_receipt_to: None,
                },
                draft_message_id: None,
                attached_message_id: None,
                send_at_ts: None,
                protection: None,
            },
            &NoopEventSink,
        )
        .await
        .expect("enqueue send 2");
    let automatic: crate::core::sync::SendEmailPayload =
        serde_json::from_str(&queued2.payload_json).expect("undo payload");
    assert!(automatic.undo_send);
    db.with_tx(|tx| {
        assert!(queued2.next_retry_at.is_some());
        mark_in_progress(tx, &queued2.id)?;
        Ok(())
    })
    .expect("mark in progress");

    let cancel_busy = service
        .cancel_pending_send(&queued2.id, &NoopEventSink)
        .await
        .expect("cancel busy");
    assert!(!cancel_busy.cancelled);
}

#[tokio::test]
async fn templates_signatures_eml_export_and_hot_backup() {
    use crate::core::db::templates::{
        SaveReplyTemplate, SaveSignature, TemplateContext, render_template_placeholders,
    };
    use crate::core::mime::parse_eml;

    let temp_dir = tempfile::tempdir().expect("tempdir");
    let db_path = temp_dir.path().join("live.db");
    let db = Database::open(&db_path).expect("open db");
    let secrets = Arc::new(InMemorySecretStore::new());
    let att_dir = temp_dir.path().join("attachments");
    std::fs::create_dir_all(&att_dir).expect("att dir");
    let service = MailService::new(db.clone(), secrets, att_dir.clone());

    let acc = service
        .create_account(CreateAccountRequest {
            email: "manager@company.ru".to_owned(),
            display_name: "Елена".to_owned(),
            imap_host: "imap.company.ru".to_owned(),
            imap_port: 993,
            smtp_host: "smtp.company.ru".to_owned(),
            smtp_port: 465,
            auth_type: AuthType::Password,
            secret: "pass".to_owned(),
            imap_security: None,
            smtp_security: None,
            verify_connection: Some(false),
            crypto_scheme: Some(0),
            auto_sign: Some(false),
            auto_encrypt: Some(false),
            sign_cert_thumbprint: None,
            auto_decrypt: Some(false),
            auto_verify: Some(false),
        })
        .await
        .expect("create account");

    // 1. Reply Templates CRUD & placeholder rendering (with HTML escaping).
    let tpl = service
        .save_reply_template(SaveReplyTemplate {
            id: None,
            name: "Подтверждение".to_owned(),
            to_recipients: "a@test.ru; b@test.ru".into(),
            cc_recipients: "c@test.ru".into(),
            account_id: Some(acc.id.clone()),
            subject_prefix: Some("Re: {{subject}}".to_owned()),
            body_html: "<p>Добрый день, {{name}}! По теме {{subject}}.</p>".to_owned(),
            body_plain: "Добрый день, {{name}}! По теме {{subject}}.".to_owned(),
        })
        .await
        .expect("save template");
    let restored = service.list_reply_templates(Some(acc.id.clone())).await.unwrap();
    assert_eq!(restored[0].to_recipients, "a@test.ru; b@test.ru");
    assert_eq!(restored[0].cc_recipients, "c@test.ru");
    assert_eq!(
        service
            .list_reply_templates(Some(acc.id.clone()))
            .await
            .expect("list templates")
            .len(),
        1
    );

    let ctx = TemplateContext {
        name: "Иван <CEO>".to_owned(),
        email: "ivan@client.ru".to_owned(),
        subject: "Счёт & Акт".to_owned(),
        account_name: "Елена".to_owned(),
        account_email: "manager@company.ru".to_owned(),
        date: "2026-12-17".to_owned(),
    };
    let rendered_html = render_template_placeholders(&tpl.body_html, &ctx, true);
    assert!(rendered_html.contains("Иван &lt;CEO&gt;"));
    assert!(rendered_html.contains("Счёт &amp; Акт"));

    // 2. Signatures CRUD & default-flag exclusivity per account.
    let sig1 = service
        .save_signature(SaveSignature {
            id: None,
            account_id: acc.id.clone(),
            name: "Рабочая".to_owned(),
            body_html: "<p>С уважением, Елена</p>".to_owned(),
            body_plain: "С уважением, Елена".to_owned(),
            is_default_new: true,
            is_default_reply: true,
        })
        .await
        .expect("save sig1");

    let sig2 = service
        .save_signature(SaveSignature {
            id: None,
            account_id: acc.id.clone(),
            name: "Краткая".to_owned(),
            body_html: "<p>Елена</p>".to_owned(),
            body_plain: "Елена".to_owned(),
            is_default_new: true,
            is_default_reply: false,
        })
        .await
        .expect("save sig2");

    let sigs = service
        .list_signatures(Some(acc.id.clone()))
        .await
        .expect("list sigs");
    assert_eq!(sigs.len(), 2);
    let sig1_reloaded = sigs.iter().find(|s| s.id == sig1.id).expect("sig1");
    let sig2_reloaded = sigs.iter().find(|s| s.id == sig2.id).expect("sig2");
    // sig2 took over is_default_new, while sig1 retained is_default_reply.
    assert!(!sig1_reloaded.is_default_new);
    assert!(sig1_reloaded.is_default_reply);
    assert!(sig2_reloaded.is_default_new);
    assert!(!sig2_reloaded.is_default_reply);

    // 3. Export message with attachment to RFC 5322 .eml and round-trip parse it!
    let att_file = att_dir.join("act.txt");
    std::fs::write(&att_file, b"Act #42 content").expect("write att");

    let msg_id = db
        .with_tx(|tx| {
            let inbox = upsert_folder(
                tx,
                &NewFolder {
                    id: None,
                    account_id: acc.id.clone(),
                    name: "Входящие".to_owned(),
                    remote_name: "INBOX".to_owned(),
                    folder_type: FolderType::Inbox,
                    unread_count: 1,
                    uid_validity: Some(1),
                    last_synced_uid: 1,
                },
            )?;
            let saved = save_message_full(
                tx,
                &UpsertMessage {
                    id: None,
                    account_id: acc.id.clone(),
                    folder_id: inbox.id,
                    remote_uid: Some(77),
                    message_id_header: Some("<export-77@client.ru>".to_owned()),
                    in_reply_to: None,
                    references_header: None,
                    thread_id: Some("t-exp".to_owned()),
                    subject: "Акт сверки / Декабрь: 2026".to_owned(),
                    from_addr: "Иван <ivan@client.ru>".to_owned(),
                    to_addrs_json: serde_json::to_string(&vec!["manager@company.ru"])
                        .expect("json"),
                    cc_addrs_json: "[]".to_owned(),
                    date_ts: 1_775_000_000,
                    snippet: "Акт во вложении".to_owned(),
                    is_read: false,
                    is_flagged: false,
                    is_pinned: false,
                    snoozed_until_ts: None,
                    has_attachments: true,
                    raw_size: 2048,
                    crypto_scheme: 0,
                    is_signed: false,
                    is_encrypted: false,
                    signature_state: 0,
                    signature_summary: String::new(),
                },
                Some("Привет! Акт во вложении."),
                Some("<p>Привет! <b>Акт</b> во вложении.</p>"),
                None,
                None,
                &[NewAttachment {
                    id: None,
                    filename: "act.txt".to_owned(),
                    content_type: "text/plain".to_owned(),
                    size_bytes: 15,
                    content_id: None,
                    local_path: Some(att_file.to_string_lossy().into_owned()),
                    is_downloaded: true,
                }],
            )?;
            Ok(saved.header.id)
        })
        .expect("seed message");

    let exported = service
        .export_message_eml(&msg_id)
        .await
        .expect("export eml");
    assert_eq!(exported.content_type, "message/rfc822");
    assert!(exported.filename.ends_with(".eml"));
    assert!(!exported.filename.contains('/'));
    assert!(!exported.filename.contains(':'));
    assert!(exported.size_bytes > 0);

    let reparsed = parse_eml(&exported.data).expect("reparse exported eml");
    assert_eq!(reparsed.subject, "Акт сверки / Декабрь: 2026");
    assert_eq!(
        reparsed.from.as_ref().map(|a| a.email.as_str()),
        Some("ivan@client.ru")
    );
    assert!(
        reparsed
            .text_plain
            .as_deref()
            .unwrap_or("")
            .contains("Акт во вложении")
    );
    assert!(
        reparsed
            .text_html
            .as_deref()
            .unwrap_or("")
            .contains("<b>Акт</b>")
    );
    assert_eq!(reparsed.attachments.len(), 1);
    assert_eq!(reparsed.attachments[0].filename, "act.txt");
    assert_eq!(reparsed.attachments[0].data, b"Act #42 content");

    // 4. Hot SQLite backup via VACUUM INTO.
    let backup_target = temp_dir.path().join("backups").join("snapshot.db");
    let report = service
        .backup_database(Some(backup_target.to_string_lossy().into_owned()))
        .await
        .expect("backup db");
    assert!(backup_target.exists());
    assert!(report.size_bytes > 0);

    let backup_conn = rusqlite::Connection::open(&backup_target).expect("open backup");
    let acc_count: i64 = backup_conn
        .query_row("SELECT COUNT(*) FROM accounts", [], |r| r.get(0))
        .expect("accounts in backup");
    let tpl_count: i64 = backup_conn
        .query_row("SELECT COUNT(*) FROM reply_templates", [], |r| r.get(0))
        .expect("templates in backup");
    let sig_count: i64 = backup_conn
        .query_row("SELECT COUNT(*) FROM signatures", [], |r| r.get(0))
        .expect("signatures in backup");
    assert_eq!(acc_count, 1);
    assert_eq!(tpl_count, 1);
    assert_eq!(sig_count, 2);

    // Cleanup deletion checks.
    service
        .delete_reply_template(&tpl.id)
        .await
        .expect("delete template");
    service
        .delete_signature(&sig1.id)
        .await
        .expect("delete sig1");
}

#[tokio::test]
async fn all_attachments_view_and_sender_history() {
    use crate::core::db::insights::AllAttachmentsFilter;

    let temp_dir = tempfile::tempdir().expect("tempdir");
    let db = Database::open_in_memory().expect("db");
    let secrets = Arc::new(InMemorySecretStore::new());
    let service = MailService::new(db.clone(), secrets, temp_dir.path().to_path_buf());

    let acc = service
        .create_account(CreateAccountRequest {
            email: "me@company.ru".to_owned(),
            display_name: "Алексей".to_owned(),
            imap_host: "imap.company.ru".to_owned(),
            imap_port: 993,
            smtp_host: "smtp.company.ru".to_owned(),
            smtp_port: 465,
            auth_type: AuthType::Password,
            secret: "pass".to_owned(),
            imap_security: None,
            smtp_security: None,
            verify_connection: Some(false),
            crypto_scheme: Some(0),
            auto_sign: Some(false),
            auto_encrypt: Some(false),
            sign_cert_thumbprint: None,
            auto_decrypt: Some(false),
            auto_verify: Some(false),
        })
        .await
        .expect("account");

    db.with_tx(|tx| {
        let inbox = upsert_folder(
            tx,
            &NewFolder {
                id: None,
                account_id: acc.id.clone(),
                name: "Входящие".to_owned(),
                remote_name: "INBOX".to_owned(),
                folder_type: FolderType::Inbox,
                unread_count: 2,
                uid_validity: Some(1),
                last_synced_uid: 3,
            },
        )?;
        let sent = upsert_folder(
            tx,
            &NewFolder {
                id: None,
                account_id: acc.id.clone(),
                name: "Отправленные".to_owned(),
                remote_name: "Sent".to_owned(),
                folder_type: FolderType::Sent,
                unread_count: 0,
                uid_validity: Some(2),
                last_synced_uid: 1,
            },
        )?;

        // Message 1 from partner@vendor.ru with a big Cyrillic PDF.
        save_message_full(
            tx,
            &UpsertMessage {
                id: None,
                account_id: acc.id.clone(),
                folder_id: inbox.id.clone(),
                remote_uid: Some(1),
                message_id_header: Some("<h1@vendor.ru>".to_owned()),
                in_reply_to: None,
                references_header: None,
                thread_id: Some("th-1".to_owned()),
                subject: "Договор на поставку".to_owned(),
                from_addr: "Ольга <partner@vendor.ru>".to_owned(),
                to_addrs_json: serde_json::to_string(&vec!["me@company.ru"]).expect("json"),
                cc_addrs_json: "[]".to_owned(),
                date_ts: 1_776_000_200,
                snippet: "Во вложении PDF".to_owned(),
                is_read: false,
                is_flagged: false,
                is_pinned: false,
                snoozed_until_ts: None,
                has_attachments: true,
                raw_size: 2_000_000,
                    crypto_scheme: 0,
                    is_signed: false,
                    is_encrypted: false,
                    signature_state: 0,
                    signature_summary: String::new(),
            },
            Some("См. вложение"),
            None,
            None,
            None,
            &[NewAttachment {
                id: None,
                filename: "Счёт_Декабрь.PDF".to_owned(),
                content_type: "application/pdf".to_owned(),
                size_bytes: 1_500_000,
                content_id: None,
                local_path: None,
                is_downloaded: false,
            }],
        )?;

        // Message 2 sent TO partner@vendor.ru with a small PNG image.
        save_message_full(
            tx,
            &UpsertMessage {
                id: None,
                account_id: acc.id.clone(),
                folder_id: sent.id,
                remote_uid: Some(2),
                message_id_header: Some("<h2@company.ru>".to_owned()),
                in_reply_to: Some("<h1@vendor.ru>".to_owned()),
                references_header: None,
                thread_id: Some("th-1".to_owned()),
                subject: "Re: Договор на поставку".to_owned(),
                from_addr: "me@company.ru".to_owned(),
                to_addrs_json: serde_json::to_string(&vec!["partner@vendor.ru"]).expect("json"),
                cc_addrs_json: "[]".to_owned(),
                date_ts: 1_776_000_300,
                snippet: "Скан подписи".to_owned(),
                is_read: true,
                is_flagged: false,
                is_pinned: false,
                snoozed_until_ts: None,
                has_attachments: true,
                raw_size: 50_000,
                    crypto_scheme: 0,
                    is_signed: false,
                    is_encrypted: false,
                    signature_state: 0,
                    signature_summary: String::new(),
            },
            Some("Отправляю скан"),
            None,
            None,
            None,
            &[NewAttachment {
                id: None,
                filename: "scan.png".to_owned(),
                content_type: "image/png".to_owned(),
                size_bytes: 42_000,
                content_id: None,
                local_path: None,
                is_downloaded: false,
            }],
        )?;

        // Message 3 from a look-alike email (must NOT match partner@vendor.ru!).
        save_message_full(
            tx,
            &UpsertMessage {
                id: None,
                account_id: acc.id.clone(),
                folder_id: inbox.id,
                remote_uid: Some(3),
                message_id_header: Some("<h3@vendor.ru>".to_owned()),
                in_reply_to: None,
                references_header: None,
                thread_id: Some("th-2".to_owned()),
                subject: "Архив бэкапа".to_owned(),
                from_addr: "superpartner@vendor.ru".to_owned(),
                to_addrs_json: serde_json::to_string(&vec!["me@company.ru"]).expect("json"),
                cc_addrs_json: "[]".to_owned(),
                date_ts: 1_776_000_400,
                snippet: "Архив".to_owned(),
                is_read: false,
                is_flagged: false,
                is_pinned: false,
                snoozed_until_ts: None,
                has_attachments: true,
                raw_size: 800_000,
                    crypto_scheme: 0,
                    is_signed: false,
                    is_encrypted: false,
                    signature_state: 0,
                    signature_summary: String::new(),
            },
            Some("zip"),
            None,
            None,
            None,
            &[NewAttachment {
                id: None,
                filename: "backup.zip".to_owned(),
                content_type: "application/zip".to_owned(),
                size_bytes: 700_000,
                content_id: None,
                local_path: None,
                is_downloaded: false,
            }],
        )?;
        Ok(())
    })
    .expect("seed");

    // 1. All Attachments View filters.
    let all = service
        .list_all_attachments(AllAttachmentsFilter::default())
        .await
        .expect("list all");
    assert_eq!(all.len(), 3);

    // Cyrillic case-insensitive filename + extension filter.
    let cyr_pdf = service
        .list_all_attachments(AllAttachmentsFilter {
            extension: Some("pdf".to_owned()),
            query: Some("счёт".to_owned()),
            ..Default::default()
        })
        .await
        .expect("cyrillic pdf");
    assert_eq!(cyr_pdf.len(), 1);
    assert_eq!(cyr_pdf[0].filename, "Счёт_Декабрь.PDF");

    // Category filter: images & archives.
    let images = service
        .list_all_attachments(AllAttachmentsFilter {
            extension: Some("images".to_owned()),
            ..Default::default()
        })
        .await
        .expect("images");
    assert_eq!(images.len(), 1);
    assert_eq!(images[0].filename, "scan.png");

    // Min size filter (> 1 MB).
    let large = service
        .list_all_attachments(AllAttachmentsFilter {
            min_size_bytes: Some(1_000_000),
            ..Default::default()
        })
        .await
        .expect("large");
    assert_eq!(large.len(), 1);
    assert_eq!(large[0].filename, "Счёт_Декабрь.PDF");

    // 2. Sender Correspondence History (exact email boundary matching!).
    let history = service
        .get_sender_history(
            Some(acc.id.clone()),
            "Ольга <Partner@Vendor.RU>".to_owned(),
            Some(20),
        )
        .await
        .expect("sender history");
    assert_eq!(history.sender_email, "partner@vendor.ru");
    // Must include incoming from partner@vendor.ru + outgoing to partner@vendor.ru,
    // and EXCLUDE superpartner@vendor.ru!
    assert_eq!(history.total_messages, 2);
    assert_eq!(history.messages.len(), 2);
    assert_eq!(history.attachments.len(), 2);
    assert!(
        history
            .attachments
            .iter()
            .any(|a| a.filename == "Счёт_Декабрь.PDF")
    );
    assert!(history.attachments.iter().any(|a| a.filename == "scan.png"));
}

#[tokio::test]
async fn contacts_crud_history_suggestions_and_import() {
    use crate::core::db::contacts::{ContactSuggestionSource, SaveContact};

    let temp_dir = tempfile::tempdir().expect("tempdir");
    let db = Database::open_in_memory().expect("db");
    let secrets = Arc::new(InMemorySecretStore::new());
    let service = MailService::new(db.clone(), secrets, temp_dir.path().to_path_buf());

    let acc = service
        .create_account(CreateAccountRequest {
            email: "alex@company.ru".to_owned(),
            display_name: "Алексей".to_owned(),
            imap_host: "imap.company.ru".to_owned(),
            imap_port: 993,
            smtp_host: "smtp.company.ru".to_owned(),
            smtp_port: 465,
            auth_type: AuthType::Password,
            secret: "pass".to_owned(),
            imap_security: None,
            smtp_security: None,
            verify_connection: Some(false),
            crypto_scheme: Some(0),
            auto_sign: Some(false),
            auto_encrypt: Some(false),
            sign_cert_thumbprint: None,
            auto_decrypt: Some(false),
            auto_verify: Some(false),
        })
        .await
        .expect("account");

    // 1. Save a VIP address-book contact.
    let vip = service
        .save_contact(SaveContact {
            id: None,
            email: "CEO@Partner.RU".to_owned(),
            display_name: "Дмитрий Соколов".to_owned(),
            company: "Вектор".to_owned(),
            phone: "+7 999 111-22-33".to_owned(),
            notes: "Директор".to_owned(),
            is_vip: true,
        })
        .await
        .expect("save vip");
    assert_eq!(vip.email, "ceo@partner.ru");

    // 2. Seed message history with additional correspondents (including Cyrillic display names).
    db.with_tx(|tx| {
        let inbox = upsert_folder(
            tx,
            &NewFolder {
                id: None,
                account_id: acc.id.clone(),
                name: "Входящие".to_owned(),
                remote_name: "INBOX".to_owned(),
                folder_type: FolderType::Inbox,
                unread_count: 1,
                uid_validity: Some(1),
                last_synced_uid: 1,
            },
        )?;
        save_message_full(
            tx,
            &UpsertMessage {
                id: None,
                account_id: acc.id.clone(),
                folder_id: inbox.id,
                remote_uid: Some(1),
                message_id_header: Some("<c1@partner.ru>".to_owned()),
                in_reply_to: None,
                references_header: None,
                thread_id: Some("th-c1".to_owned()),
                subject: "Совещание".to_owned(),
                from_addr: "Дарья Иванова <daria@partner.ru>".to_owned(),
                to_addrs_json: serde_json::to_string(&vec!["alex@company.ru"]).expect("json"),
                cc_addrs_json: serde_json::to_string(&vec![
                    "ceo@partner.ru",
                    "Сергей <sergey@vendor.ru>",
                ])
                .expect("json"),
                date_ts: 1_776_100_000,
                snippet: "Повестка".to_owned(),
                is_read: false,
                is_flagged: false,
                is_pinned: false,
                snoozed_until_ts: None,
                has_attachments: false,
                raw_size: 400,
                    crypto_scheme: 0,
                    is_signed: false,
                    is_encrypted: false,
                    signature_state: 0,
                    signature_summary: String::new(),
            },
            Some("Повестка"),
            None,
            None,
            None,
            &[],
        )?;
        Ok(())
    })
    .expect("seed history");

    // 3. Suggest contacts matching Cyrillic prefix "д" -> VIP Дмитрий ranks first, Дарья second.
    let suggestions = service
        .suggest_contacts(Some(acc.id.clone()), Some("д".to_owned()), Some(10))
        .await
        .expect("suggest");
    assert_eq!(suggestions.len(), 2);
    assert_eq!(suggestions[0].email, "ceo@partner.ru");
    assert_eq!(suggestions[0].source, ContactSuggestionSource::AddressBook);
    assert!(suggestions[0].is_vip);
    assert_eq!(suggestions[1].email, "daria@partner.ru");
    assert_eq!(suggestions[1].source, ContactSuggestionSource::History);

    // 4. Import remaining correspondents from history -> skips existing ceo@partner.ru!
    let report = service
        .import_contacts_from_history(Some(acc.id.clone()))
        .await
        .expect("import");
    assert_eq!(report.skipped_existing, 1);
    assert_eq!(report.imported, 3); // daria, sergey, alex

    let all_contacts = service
        .list_contacts(Some("сергей".to_owned()))
        .await
        .expect("search contacts");
    assert_eq!(all_contacts.len(), 1);
    assert_eq!(all_contacts[0].email, "sergey@vendor.ru");

    service
        .delete_contact(&vip.id)
        .await
        .expect("delete vip");
}

#[tokio::test]
async fn calendar_ics_parser_message_invitation_and_rsvp() {
    use crate::core::calendar::{RsvpStatus, parse_ics_events};

    let temp_dir = tempfile::tempdir().expect("tempdir");
    let db = Database::open_in_memory().expect("db");
    let secrets = Arc::new(InMemorySecretStore::new());
    let att_dir = temp_dir.path().join("attachments");
    std::fs::create_dir_all(&att_dir).expect("att dir");
    let service = MailService::new(db.clone(), secrets, att_dir.clone());

    let acc = service
        .create_account(CreateAccountRequest {
            email: "alex@company.ru".to_owned(),
            display_name: "Алексей".to_owned(),
            imap_host: "imap.company.ru".to_owned(),
            imap_port: 993,
            smtp_host: "smtp.company.ru".to_owned(),
            smtp_port: 465,
            auth_type: AuthType::Password,
            secret: "pass".to_owned(),
            imap_security: None,
            smtp_security: None,
            verify_connection: Some(false),
            crypto_scheme: Some(0),
            auto_sign: Some(false),
            auto_encrypt: Some(false),
            sign_cert_thumbprint: None,
            auto_decrypt: Some(false),
            auto_verify: Some(false),
        })
        .await
        .expect("account");

    // 1. Direct RFC 5545 parser check (folded lines, escaped chars, Cyrillic, all-day VALUE=DATE).
    let sample_ics = concat!(
        "BEGIN:VCALENDAR\r\n",
        "VERSION:2.0\r\n",
        "METHOD:REQUEST\r\n",
        "BEGIN:VEVENT\r\n",
        "UID:meeting-2026-42@company.ru\r\n",
        "SUMMARY:Планёрка по релизу\\, часть \r\n",
        " 1\r\n",
        "DESCRIPTION:Обсудить:\\n1. Почта\\n2. Календарь\r\n",
        "LOCATION:Переговорная №3\r\n",
        "ORGANIZER;CN=\"Иван Петров\":mailto:ivan@company.ru\r\n",
        "ATTENDEE;CN=Алексей:mailto:alex@company.ru\r\n",
        "DTSTART:20261220T100000Z\r\n",
        "DTEND:20261220T113000Z\r\n",
        "STATUS:CONFIRMED\r\n",
        "END:VEVENT\r\n",
        "BEGIN:VEVENT\r\n",
        "UID:holiday-2026@company.ru\r\n",
        "SUMMARY:Корпоративный день\r\n",
        "DTSTART;VALUE=DATE:20261225\r\n",
        "END:VEVENT\r\n",
        "END:VCALENDAR\r\n"
    );

    let parsed = parse_ics_events(sample_ics).expect("parse ics");
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[0].uid, "meeting-2026-42@company.ru");
    assert_eq!(parsed[0].summary, "Планёрка по релизу, часть 1");
    assert_eq!(parsed[0].location, "Переговорная №3");
    assert_eq!(parsed[0].organizer, "Иван Петров <ivan@company.ru>");
    assert_eq!(parsed[0].method.as_deref(), Some("REQUEST"));
    assert!(!parsed[0].all_day);
    assert_eq!(parsed[0].end_ts - parsed[0].start_ts, 5400);

    assert_eq!(parsed[1].uid, "holiday-2026@company.ru");
    assert!(parsed[1].all_day);
    assert_eq!(parsed[1].end_ts - parsed[1].start_ts, 86_400);

    // 2. Attach .ics to a cached email and parse via parse_message_ics + import_ics_events.
    let ics_path = att_dir.join("invite.ics");
    std::fs::write(&ics_path, sample_ics.as_bytes()).expect("write ics");

    let msg_id = db
        .with_tx(|tx| {
            let inbox = upsert_folder(
                tx,
                &NewFolder {
                    id: None,
                    account_id: acc.id.clone(),
                    name: "Входящие".to_owned(),
                    remote_name: "INBOX".to_owned(),
                    folder_type: FolderType::Inbox,
                    unread_count: 1,
                    uid_validity: Some(1),
                    last_synced_uid: 1,
                },
            )?;
            let saved = save_message_full(
                tx,
                &UpsertMessage {
                    id: None,
                    account_id: acc.id.clone(),
                    folder_id: inbox.id,
                    remote_uid: Some(10),
                    message_id_header: Some("<inv10@company.ru>".to_owned()),
                    in_reply_to: None,
                    references_header: None,
                    thread_id: Some("th-inv".to_owned()),
                    subject: "Приглашение: Планёрка".to_owned(),
                    from_addr: "Иван Петров <ivan@company.ru>".to_owned(),
                    to_addrs_json: serde_json::to_string(&vec!["alex@company.ru"]).expect("json"),
                    cc_addrs_json: "[]".to_owned(),
                    date_ts: 1_797_600_000,
                    snippet: "Приглашение".to_owned(),
                    is_read: false,
                    is_flagged: false,
                    is_pinned: false,
                    snoozed_until_ts: None,
                    has_attachments: true,
                    raw_size: 1024,
                    crypto_scheme: 0,
                    is_signed: false,
                    is_encrypted: false,
                    signature_state: 0,
                    signature_summary: String::new(),
                },
                Some("Приглашаю на встречу"),
                None,
                None,
                None,
                &[NewAttachment {
                    id: None,
                    filename: "invite.ics".to_owned(),
                    content_type: "text/calendar".to_owned(),
                    size_bytes: sample_ics.len() as i64,
                    content_id: None,
                    local_path: Some(ics_path.to_string_lossy().into_owned()),
                    is_downloaded: true,
                }],
            )?;
            Ok(saved.header.id)
        })
        .expect("seed invite email");

    let invites = service.parse_message_ics(&msg_id).await.expect("parse msg ics");
    assert_eq!(invites.len(), 2);

    // Import with Accepted RSVP -> then re-import with Tentative RSVP (must upsert by UID, not duplicate!).
    let imported = service
        .import_ics_events(
            Some(acc.id.clone()),
            Some(msg_id.clone()),
            None,
            Some(RsvpStatus::Accepted),
        )
        .await
        .expect("import ics");
    assert_eq!(imported.len(), 2);
    assert_eq!(imported[0].rsvp_status, RsvpStatus::Accepted);

    let reimported = service
        .import_ics_events(
            Some(acc.id.clone()),
            Some(msg_id.clone()),
            None,
            Some(RsvpStatus::Tentative),
        )
        .await
        .expect("reimport ics");
    assert_eq!(reimported.len(), 2);

    let all_events = service
        .list_calendar_events(Some(acc.id.clone()), None, None)
        .await
        .expect("list calendar");
    assert_eq!(all_events.len(), 2);
    assert_eq!(all_events[0].rsvp_status, RsvpStatus::Tentative);

    let updated = service
        .set_event_rsvp(&all_events[0].id, RsvpStatus::Declined)
        .await
        .expect("set rsvp");
    assert_eq!(updated.rsvp_status, RsvpStatus::Declined);

    service
        .delete_calendar_event(&all_events[0].id)
        .await
        .expect("delete event");
    assert_eq!(
        service
            .list_calendar_events(Some(acc.id.clone()), None, None)
            .await
            .expect("list after delete")
            .len(),
        1
    );
}

#[tokio::test]
async fn tasks_and_notes_crud_and_message_link() {
    use crate::core::db::workspace::{SaveNoteRequest, SaveTaskRequest, TaskPriority, TaskStatus};

    let temp_dir = tempfile::tempdir().expect("tempdir");
    let db = Database::open_in_memory().expect("db");
    let secrets = Arc::new(InMemorySecretStore::new());
    let service = MailService::new(db.clone(), secrets, temp_dir.path().to_path_buf());

    let acc = service
        .create_account(CreateAccountRequest {
            email: "work@company.ru".to_owned(),
            display_name: "Алексей".to_owned(),
            imap_host: "imap.company.ru".to_owned(),
            imap_port: 993,
            smtp_host: "smtp.company.ru".to_owned(),
            smtp_port: 465,
            auth_type: AuthType::Password,
            secret: "pass".to_owned(),
            imap_security: None,
            smtp_security: None,
            verify_connection: Some(false),
            crypto_scheme: Some(0),
            auto_sign: Some(false),
            auto_encrypt: Some(false),
            sign_cert_thumbprint: None,
            auto_decrypt: Some(false),
            auto_verify: Some(false),
        })
        .await
        .expect("account");

    // 1. Tasks CRUD & ordering (active high-priority first, done last).
    let t_low = service
        .save_task(SaveTaskRequest {
            id: None,
            account_id: Some(acc.id.clone()),
            title: "Архивировать старые счета".to_owned(),
            description: "".to_owned(),
            status: Some(TaskStatus::Todo),
            priority: Some(TaskPriority::Low),
            due_ts: None,
            source_message_id: None,
        })
        .await
        .expect("save low task");

    let t_high = service
        .save_task(SaveTaskRequest {
            id: None,
            account_id: Some(acc.id.clone()),
            title: "Подписать договор".to_owned(),
            description: "Срочно до 18:00".to_owned(),
            status: Some(TaskStatus::Todo),
            priority: Some(TaskPriority::High),
            due_ts: Some(1_800_000_000),
            source_message_id: None,
        })
        .await
        .expect("save high task");

    let ordered = service
        .list_tasks(Some(acc.id.clone()))
        .await
        .expect("list tasks");
    assert_eq!(ordered.len(), 2);
    assert_eq!(ordered[0].id, t_high.id);
    assert_eq!(ordered[1].id, t_low.id);

    // Mark high task done -> moves after active low task.
    let done = service
        .set_task_status(&t_high.id, TaskStatus::Done)
        .await
        .expect("set done");
    assert_eq!(done.status, TaskStatus::Done);
    let after_done = service
        .list_tasks(Some(acc.id.clone()))
        .await
        .expect("list after done");
    assert_eq!(after_done[0].id, t_low.id);
    assert_eq!(after_done[1].id, t_high.id);

    // 2. Notes CRUD, pinned-first order, and Cyrillic search.
    let n1 = service
        .save_note(SaveNoteRequest {
            id: None,
            account_id: Some(acc.id.clone()),
            title: "Реквизиты поставщика".to_owned(),
            content: "ИНН 7700123456".to_owned(),
            color: Some("#1e3a5f".to_owned()),
            is_pinned: false,
        })
        .await
        .expect("save n1");

    let n2 = service
        .save_note(SaveNoteRequest {
            id: None,
            account_id: Some(acc.id.clone()),
            title: "Ключевые тезисы".to_owned(),
            content: "Запуск в понедельник".to_owned(),
            color: Some("#14532d".to_owned()),
            is_pinned: true,
        })
        .await
        .expect("save n2");

    let all_notes = service
        .list_notes(Some(acc.id.clone()), None)
        .await
        .expect("list notes");
    assert_eq!(all_notes.len(), 2);
    assert_eq!(all_notes[0].id, n2.id); // Pinned first

    let found_notes = service
        .list_notes(Some(acc.id.clone()), Some("реквизиты".to_owned()))
        .await
        .expect("search notes");
    assert_eq!(found_notes.len(), 1);
    assert_eq!(found_notes[0].id, n1.id);

    service.delete_task(&t_low.id).await.expect("del task");
    service.delete_note(&n1.id).await.expect("del note");
}

#[tokio::test]
async fn favorite_folders_and_quick_actions_macro_chain() {
    use crate::core::db::quick_actions::SaveQuickAction;

    let temp_dir = tempfile::tempdir().expect("tempdir");
    let db = Database::open_in_memory().expect("db");
    let secrets = Arc::new(InMemorySecretStore::new());
    let service = MailService::new(db.clone(), secrets, temp_dir.path().to_path_buf());

    let acc = service
        .create_account(CreateAccountRequest {
            email: "macro@company.ru".to_owned(),
            display_name: "Алексей".to_owned(),
            imap_host: "imap.company.ru".to_owned(),
            imap_port: 993,
            smtp_host: "smtp.company.ru".to_owned(),
            smtp_port: 465,
            auth_type: AuthType::Password,
            secret: "pass".to_owned(),
            imap_security: None,
            smtp_security: None,
            verify_connection: Some(false),
            crypto_scheme: Some(0),
            auto_sign: Some(false),
            auto_encrypt: Some(false),
            sign_cert_thumbprint: None,
            auto_decrypt: Some(false),
            auto_verify: Some(false),
        })
        .await
        .expect("account");

    let (inbox, archive, msg_id) = db
        .with_tx(|tx| {
            let inbox = upsert_folder(
                tx,
                &NewFolder {
                    id: None,
                    account_id: acc.id.clone(),
                    name: "Входящие".to_owned(),
                    remote_name: "INBOX".to_owned(),
                    folder_type: FolderType::Inbox,
                    unread_count: 1,
                    uid_validity: Some(1),
                    last_synced_uid: 1,
                },
            )?;
            let archive = upsert_folder(
                tx,
                &NewFolder {
                    id: None,
                    account_id: acc.id.clone(),
                    name: "Архив".to_owned(),
                    remote_name: "Archive".to_owned(),
                    folder_type: FolderType::Custom,
                    unread_count: 0,
                    uid_validity: Some(2),
                    last_synced_uid: 0,
                },
            )?;
            let saved = save_message_full(
                tx,
                &UpsertMessage {
                    id: None,
                    account_id: acc.id.clone(),
                    folder_id: inbox.id.clone(),
                    remote_uid: Some(50),
                    message_id_header: Some("<m50@company.ru>".to_owned()),
                    in_reply_to: None,
                    references_header: None,
                    thread_id: Some("th-50".to_owned()),
                    subject: "Отчёт готов".to_owned(),
                    from_addr: "colleague@company.ru".to_owned(),
                    to_addrs_json: serde_json::to_string(&vec!["macro@company.ru"]).expect("json"),
                    cc_addrs_json: "[]".to_owned(),
                    date_ts: 1_776_500_000,
                    snippet: "Готово".to_owned(),
                    is_read: false,
                    is_flagged: false,
                    is_pinned: false,
                    snoozed_until_ts: None,
                    has_attachments: false,
                    raw_size: 300,
                    crypto_scheme: 0,
                    is_signed: false,
                    is_encrypted: false,
                    signature_state: 0,
                    signature_summary: String::new(),
                },
                Some("Готово"),
                None,
                None,
                None,
                &[],
            )?;
            Ok((inbox, archive, saved.header.id))
        })
        .expect("seed");

    // 1. Toggle favorite folder.
    let fav_inbox = service
        .set_folder_favorite(&inbox.id, true)
        .await
        .expect("set fav");
    assert!(fav_inbox.is_favorite);
    let unfav_inbox = service
        .set_folder_favorite(&inbox.id, false)
        .await
        .expect("unset fav");
    assert!(!unfav_inbox.is_favorite);

    // 2. Create two Quick Actions where the second takes over slot 1.
    let qa1 = service
        .save_quick_action(SaveQuickAction {
            id: None,
            account_id: Some(acc.id.clone()),
            name: "Только прочитать".to_owned(),
            shortcut_slot: Some(1),
            mark_read: Some(true),
            set_flagged: None,
            move_to_folder_id: None,
            add_tag_name: None,
            delete_message: false,
        })
        .await
        .expect("save qa1");

    let qa2 = service
        .save_quick_action(SaveQuickAction {
            id: None,
            account_id: Some(acc.id.clone()),
            name: "Обработано в архив".to_owned(),
            shortcut_slot: Some(1),
            mark_read: Some(true),
            set_flagged: Some(true),
            move_to_folder_id: Some(archive.id.clone()),
            add_tag_name: Some("Обработано".to_owned()),
            delete_message: false,
        })
        .await
        .expect("save qa2");

    let list = service
        .list_quick_actions(Some(acc.id.clone()))
        .await
        .expect("list qa");
    assert_eq!(list.len(), 2);
    assert_eq!(
        list.iter().find(|q| q.id == qa1.id).and_then(|q| q.shortcut_slot),
        None
    );
    assert_eq!(
        list.iter().find(|q| q.id == qa2.id).and_then(|q| q.shortcut_slot),
        Some(1)
    );

    // 3. Execute macro chain -> marks read, flags, tags "Обработано", moves to Archive, queues sync!
    let report = service
        .run_quick_action(&qa2.id, vec![msg_id.clone()], &NoopEventSink)
        .await
        .expect("run macro");
    assert_eq!(report.processed, 1);
    assert_eq!(report.failed, 0);

    let updated = service.get_message_detail(&msg_id).await.expect("detail");
    assert!(updated.header.is_read);
    assert!(updated.header.is_flagged);
    assert_eq!(updated.header.folder_id, archive.id);

    let tags = service.list_message_tags(&msg_id).await.expect("tags");
    assert_eq!(tags.len(), 1);
    assert_eq!(tags[0].name, "Обработано");

    let status = service.get_sync_status(&acc.id).await.expect("sync status");
    assert!(status.pending_count >= 3); // set_read + set_flagged + move_message

    service
        .delete_quick_action(&qa1.id)
        .await
        .expect("delete qa1");
}

#[tokio::test]
async fn read_receipt_header_and_watch_for_replies_priority() {
    use crate::core::db::workspace::find_watched_message_ids;
    use crate::core::smtp::build_lettre_message;

    // 1. Outgoing email with Disposition-Notification-To header.
    let outgoing = OutgoingEmail {
        from: "Алексей <alex@company.ru>".to_owned(),
        to: vec!["client@partner.ru".to_owned()],
        cc: vec![],
        bcc: vec![],
        reply_to: None,
        in_reply_to: None,
        references: None,
        subject: "Подтверждение".to_owned(),
        text_plain: Some("Просьба подтвердить получение".to_owned()),
        text_html: None,
        attachments: vec![],
        read_receipt_to: Some("alex@company.ru".to_owned()),
    };
    let raw = String::from_utf8_lossy(
        &build_lettre_message(&outgoing)
            .expect("build receipt email")
            .formatted(),
    )
    .into_owned();
    assert!(raw.contains("Disposition-Notification-To: alex@company.ru"));

    // 2. Watch for Replies tracking + candidate lookup.
    let temp_dir = tempfile::tempdir().expect("tempdir");
    let db = Database::open_in_memory().expect("db");
    let secrets = Arc::new(InMemorySecretStore::new());
    let service = MailService::new(db.clone(), secrets, temp_dir.path().to_path_buf());

    let acc = service
        .create_account(CreateAccountRequest {
            email: "alex@company.ru".to_owned(),
            display_name: "Алексей".to_owned(),
            imap_host: "imap.company.ru".to_owned(),
            imap_port: 993,
            smtp_host: "smtp.company.ru".to_owned(),
            smtp_port: 465,
            auth_type: AuthType::Password,
            secret: "pass".to_owned(),
            imap_security: None,
            smtp_security: None,
            verify_connection: Some(false),
            crypto_scheme: Some(0),
            auto_sign: Some(false),
            auto_encrypt: Some(false),
            sign_cert_thumbprint: None,
            auto_decrypt: Some(false),
            auto_verify: Some(false),
        })
        .await
        .expect("account");

    let msg_id = db
        .with_tx(|tx| {
            let inbox = upsert_folder(
                tx,
                &NewFolder {
                    id: None,
                    account_id: acc.id.clone(),
                    name: "Входящие".to_owned(),
                    remote_name: "INBOX".to_owned(),
                    folder_type: FolderType::Inbox,
                    unread_count: 1,
                    uid_validity: Some(1),
                    last_synced_uid: 1,
                },
            )?;
            let saved = save_message_full(
                tx,
                &UpsertMessage {
                    id: None,
                    account_id: acc.id.clone(),
                    folder_id: inbox.id,
                    remote_uid: Some(90),
                    message_id_header: Some("<reply90@partner.ru>".to_owned()),
                    in_reply_to: Some("<orig@company.ru>".to_owned()),
                    references_header: None,
                    thread_id: Some("watch-thread-42".to_owned()),
                    subject: "Re: Контракт".to_owned(),
                    from_addr: "client@partner.ru".to_owned(),
                    to_addrs_json: serde_json::to_string(&vec!["alex@company.ru"]).expect("json"),
                    cc_addrs_json: "[]".to_owned(),
                    date_ts: 1_776_900_000,
                    snippet: "Согласовано".to_owned(),
                    is_read: false,
                    is_flagged: false,
                    is_pinned: false,
                    snoozed_until_ts: None,
                    has_attachments: false,
                    raw_size: 256,
                    crypto_scheme: 0,
                    is_signed: false,
                    is_encrypted: false,
                    signature_state: 0,
                    signature_summary: String::new(),
                },
                Some("Согласовано"),
                None,
                None,
                None,
                &[],
            )?;
            Ok(saved.header.id)
        })
        .expect("seed");

    let watched = service
        .set_thread_watched(&acc.id, "watch-thread-42", "Re: Контракт", true)
        .await
        .expect("watch");
    assert!(watched);
    assert_eq!(
        service
            .list_watched_threads(Some(acc.id.clone()))
            .await
            .expect("list watched")
            .len(),
        1
    );

    let matched = db
        .with_conn(|conn| find_watched_message_ids(conn, &acc.id, std::slice::from_ref(&msg_id)))
        .expect("find watched");
    assert!(matched.contains(&msg_id));

    let unwatched = service
        .set_thread_watched(&acc.id, "watch-thread-42", "Re: Контракт", false)
        .await
        .expect("unwatch");
    assert!(!unwatched);
}

#[tokio::test]
async fn folder_reordering_smtp_xoauth2_and_rotating_auto_backup() {
    use crate::core::export::prune_old_backups;
    use crate::core::smtp::{LettreSmtpClient, SmtpConfig, SmtpSecurity};
    use crate::core::sync::background::run_scheduled_backup_if_due;

    // 1. SMTP XOAUTH2 client builder constructs cleanly.
    let smtp = LettreSmtpClient::new(&SmtpConfig {
        host: "smtp.gmail.com".to_owned(),
        port: 465,
        security: SmtpSecurity::Tls,
        username: Some("user@gmail.com".to_owned()),
        password: Some("ya29.fake-access-token".to_owned()),
        use_xoauth2: true,
        timeout_secs: 15,
    });
    assert!(smtp.is_ok());

    // 2. Folder drag-and-drop reordering persists custom sort_order.
    let temp_dir = tempfile::tempdir().expect("tempdir");
    let db_path = temp_dir.path().join("live.db");
    let att_dir = temp_dir.path().join("attachments");
    std::fs::create_dir_all(&att_dir).expect("att dir");
    let db = Database::open(&db_path).expect("open db");
    let secrets = Arc::new(InMemorySecretStore::new());
    let service = MailService::new(db.clone(), secrets, att_dir);

    let acc = service
        .create_account(CreateAccountRequest {
            email: "oauth@gmail.com".to_owned(),
            display_name: "OAuth User".to_owned(),
            imap_host: "imap.gmail.com".to_owned(),
            imap_port: 993,
            smtp_host: "smtp.gmail.com".to_owned(),
            smtp_port: 465,
            auth_type: AuthType::Oauth2,
            secret: "ya29.token".to_owned(),
            imap_security: None,
            smtp_security: None,
            verify_connection: Some(false),
            crypto_scheme: Some(0),
            auto_sign: Some(false),
            auto_encrypt: Some(false),
            sign_cert_thumbprint: None,
            auto_decrypt: Some(false),
            auto_verify: Some(false),
        })
        .await
        .expect("account");

    let (inbox, sent, custom) = db
        .with_tx(|tx| {
            let inbox = upsert_folder(
                tx,
                &NewFolder {
                    id: None,
                    account_id: acc.id.clone(),
                    name: "Входящие".to_owned(),
                    remote_name: "INBOX".to_owned(),
                    folder_type: FolderType::Inbox,
                    unread_count: 0,
                    uid_validity: Some(1),
                    last_synced_uid: 0,
                },
            )?;
            let sent = upsert_folder(
                tx,
                &NewFolder {
                    id: None,
                    account_id: acc.id.clone(),
                    name: "Отправленные".to_owned(),
                    remote_name: "Sent".to_owned(),
                    folder_type: FolderType::Sent,
                    unread_count: 0,
                    uid_validity: Some(2),
                    last_synced_uid: 0,
                },
            )?;
            let custom = upsert_folder(
                tx,
                &NewFolder {
                    id: None,
                    account_id: acc.id.clone(),
                    name: "Проекты".to_owned(),
                    remote_name: "Projects".to_owned(),
                    folder_type: FolderType::Custom,
                    unread_count: 0,
                    uid_validity: Some(3),
                    last_synced_uid: 0,
                },
            )?;
            Ok((inbox, sent, custom))
        })
        .expect("seed folders");

    let reordered = service
        .reorder_folders(
            &acc.id,
            vec![custom.id.clone(), sent.id.clone(), inbox.id.clone()],
        )
        .await
        .expect("reorder");
    assert_eq!(
        reordered.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(),
        vec![custom.id.as_str(), sent.id.as_str(), inbox.id.as_str()]
    );
    assert_eq!(reordered[0].sort_order, 1);
    assert_eq!(reordered[2].sort_order, 3);

    // 3. Scheduled rotating hot SQLite backup & pruning.
    let skipped = run_scheduled_backup_if_due(&service, 10_000, Some(9_500), 3600, 2)
        .await
        .expect("skip check");
    assert!(skipped.is_none());

    let ran = run_scheduled_backup_if_due(&service, 15_000, Some(9_500), 3600, 2)
        .await
        .expect("run scheduled backup");
    assert!(ran.is_some());

    let backups_dir = temp_dir.path().join("backups");
    for ts in [100, 200, 300, 400] {
        std::fs::write(
            backups_dir.join(format!("am-client-backup-{ts}.db")),
            b"dummy",
        )
        .expect("write dummy backup");
    }
    let pruned = prune_old_backups(&backups_dir, 2).expect("prune");
    assert!(pruned >= 2);
    let remaining = std::fs::read_dir(&backups_dir)
        .expect("read backups dir")
        .count();
    assert_eq!(remaining, 2);
}

#[tokio::test]
async fn attachments_fts_indexing_and_crypto_inspection() {
    use crate::core::crypto::{CryptoScheme, SignatureState};

    let temp_dir = tempfile::tempdir().expect("tempdir");
    let db = Database::open_in_memory().expect("db");
    let secrets = Arc::new(InMemorySecretStore::new());
    let att_dir = temp_dir.path().join("attachments");
    std::fs::create_dir_all(&att_dir).expect("att dir");
    let service = MailService::new(db.clone(), secrets, att_dir.clone());

    let acc = service
        .create_account(CreateAccountRequest {
            email: "sec@company.ru".to_owned(),
            display_name: "Безопасность".to_owned(),
            imap_host: "imap.company.ru".to_owned(),
            imap_port: 993,
            smtp_host: "smtp.company.ru".to_owned(),
            smtp_port: 465,
            auth_type: AuthType::Password,
            secret: "pass".to_owned(),
            imap_security: None,
            smtp_security: None,
            verify_connection: Some(false),
            crypto_scheme: Some(0),
            auto_sign: Some(false),
            auto_encrypt: Some(false),
            sign_cert_thumbprint: None,
            auto_decrypt: Some(false),
            auto_verify: Some(false),
        })
        .await
        .expect("account");

    let txt_path = att_dir.join("notes.txt");
    std::fs::write(&txt_path, "Спецификация: протокол Атлант и ключевой аудит".as_bytes())
        .expect("write txt");
    let bin_path = att_dir.join("firmware.bin");
    std::fs::write(&bin_path, b"\x00\x01\x02\x03BINARY").expect("write bin");

    let (plain_id, pgp_id, smime_id) = db
        .with_tx(|tx| {
            let inbox = upsert_folder(
                tx,
                &NewFolder {
                    id: None,
                    account_id: acc.id.clone(),
                    name: "Входящие".to_owned(),
                    remote_name: "INBOX".to_owned(),
                    folder_type: FolderType::Inbox,
                    unread_count: 3,
                    uid_validity: Some(1),
                    last_synced_uid: 3,
                },
            )?;

            // 1. Regular message with 1 indexable .txt attachment + 1 binary attachment.
            let m_plain = save_message_full(
                tx,
                &UpsertMessage {
                    id: None,
                    account_id: acc.id.clone(),
                    folder_id: inbox.id.clone(),
                    remote_uid: Some(1),
                    message_id_header: Some("<p1@company.ru>".to_owned()),
                    in_reply_to: None,
                    references_header: None,
                    thread_id: Some("t1".to_owned()),
                    subject: "Документация".to_owned(),
                    from_addr: "dev@company.ru".to_owned(),
                    to_addrs_json: "[]".to_owned(),
                    cc_addrs_json: "[]".to_owned(),
                    date_ts: 1_777_000_000,
                    snippet: "Во вложении текст и бинарник".to_owned(),
                    is_read: false,
                    is_flagged: false,
                    is_pinned: false,
                    snoozed_until_ts: None,
                    has_attachments: true,
                    raw_size: 1024,
                    crypto_scheme: 0,
                    is_signed: false,
                    is_encrypted: false,
                    signature_state: 0,
                    signature_summary: String::new(),
                },
                Some("Во вложении текст"),
                None,
                None,
                None,
                &[
                    NewAttachment {
                        id: None,
                        filename: "notes.txt".to_owned(),
                        content_type: "text/plain".to_owned(),
                        size_bytes: 80,
                        content_id: None,
                        local_path: Some(txt_path.to_string_lossy().into_owned()),
                        is_downloaded: true,
                    },
                    NewAttachment {
                        id: None,
                        filename: "firmware.bin".to_owned(),
                        content_type: "application/octet-stream".to_owned(),
                        size_bytes: 10,
                        content_id: None,
                        local_path: Some(bin_path.to_string_lossy().into_owned()),
                        is_downloaded: true,
                    },
                ],
            )?;

            // 2. PGP-signed message.
            let m_pgp = save_message_full(
                tx,
                &UpsertMessage {
                    id: None,
                    account_id: acc.id.clone(),
                    folder_id: inbox.id.clone(),
                    remote_uid: Some(2),
                    message_id_header: Some("<p2@company.ru>".to_owned()),
                    in_reply_to: None,
                    references_header: None,
                    thread_id: Some("t2".to_owned()),
                    subject: "Подписанный патч".to_owned(),
                    from_addr: "maintainer@oss.org".to_owned(),
                    to_addrs_json: "[]".to_owned(),
                    cc_addrs_json: "[]".to_owned(),
                    date_ts: 1_777_000_100,
                    snippet: "PGP/MIME".to_owned(),
                    is_read: false,
                    is_flagged: false,
                    is_pinned: false,
                    snoozed_until_ts: None,
                    has_attachments: true,
                    raw_size: 512,
                    crypto_scheme: 0,
                    is_signed: false,
                    is_encrypted: false,
                    signature_state: 0,
                    signature_summary: String::new(),
                },
                Some("Патч во вложении"),
                None,
                None,
                None,
                &[NewAttachment {
                    id: None,
                    filename: "signature.asc".to_owned(),
                    content_type: "application/pgp-signature".to_owned(),
                    size_bytes: 256,
                    content_id: None,
                    local_path: None,
                    is_downloaded: false,
                }],
            )?;

            // 3. S/MIME encrypted message.
            let m_smime = save_message_full(
                tx,
                &UpsertMessage {
                    id: None,
                    account_id: acc.id.clone(),
                    folder_id: inbox.id,
                    remote_uid: Some(3),
                    message_id_header: Some("<p3@company.ru>".to_owned()),
                    in_reply_to: None,
                    references_header: None,
                    thread_id: Some("t3".to_owned()),
                    subject: "Шифрованное письмо".to_owned(),
                    from_addr: "ciso@corp.ru".to_owned(),
                    to_addrs_json: "[]".to_owned(),
                    cc_addrs_json: "[]".to_owned(),
                    date_ts: 1_777_000_200,
                    snippet: "S/MIME".to_owned(),
                    is_read: false,
                    is_flagged: false,
                    is_pinned: false,
                    snoozed_until_ts: None,
                    has_attachments: true,
                    raw_size: 512,
                    crypto_scheme: 0,
                    is_signed: false,
                    is_encrypted: false,
                    signature_state: 0,
                    signature_summary: String::new(),
                },
                Some(""),
                None,
                None,
                None,
                &[NewAttachment {
                    id: None,
                    filename: "smime.p7m".to_owned(),
                    content_type: "application/pkcs7-mime".to_owned(),
                    size_bytes: 400,
                    content_id: None,
                    local_path: None,
                    is_downloaded: false,
                }],
            )?;

            Ok((m_plain.header.id, m_pgp.header.id, m_smime.header.id))
        })
        .expect("seed");

    // 1. Index downloaded attachments -> 1 text indexed, 1 binary skipped.
    let idx_report = service
        .index_downloaded_attachments(Some(acc.id.clone()), Some(50))
        .await
        .expect("index attachments");
    assert_eq!(idx_report.scanned, 2);
    assert_eq!(idx_report.indexed, 1);
    assert_eq!(idx_report.skipped, 1);

    // Search inside attachment text via FTS5 with Cyrillic term.
    let fts_hits = service
        .search_attachments_text(Some(acc.id.clone()), "Атлант".to_owned(), Some(20))
        .await
        .expect("search attachment fts");
    assert_eq!(fts_hits.len(), 1);
    assert_eq!(fts_hits[0].item.filename, "notes.txt");
    assert!(
        fts_hits[0]
            .match_snippet
            .as_deref()
            .unwrap_or("")
            .contains("Атлант")
    );

    // 2. Cryptographic inspection across None / OpenPGP / S/MIME.
    let st_plain = service.inspect_message_crypto(&plain_id).await.expect("plain");
    assert_eq!(st_plain.scheme, CryptoScheme::None);
    assert!(!st_plain.is_signed);
    assert!(!st_plain.is_encrypted);
    assert_eq!(st_plain.signature_state, SignatureState::NotSigned);

    let st_pgp = service.inspect_message_crypto(&pgp_id).await.expect("pgp");
    assert_eq!(st_pgp.scheme, CryptoScheme::Pgp);
    assert!(st_pgp.is_signed);
    assert!(!st_pgp.is_encrypted);
    assert_eq!(st_pgp.signature_state, SignatureState::Unverified);

    let st_smime = service.inspect_message_crypto(&smime_id).await.expect("smime");
    assert_eq!(st_smime.scheme, CryptoScheme::Smime);
    assert!(!st_smime.is_signed);
    assert!(st_smime.is_encrypted);
}

#[tokio::test]
async fn import_eml_vcards_and_calendar_ics_roundtrip() {
    use crate::core::calendar::{SaveCalendarEvent, parse_ics_events};
    use crate::core::db::contacts::SaveContact;
    use crate::core::smtp::{OutgoingAttachment, OutgoingEmail, build_lettre_message};

    let temp1 = tempfile::tempdir().expect("temp1");
    let db1 = Database::open_in_memory().expect("db1");
    let svc1 = MailService::new(
        db1.clone(),
        Arc::new(InMemorySecretStore::new()),
        temp1.path().join("att1"),
    );

    let acc1 = svc1
        .create_account(CreateAccountRequest {
            email: "owner@company.ru".to_owned(),
            display_name: "Анна".to_owned(),
            imap_host: "imap.company.ru".to_owned(),
            imap_port: 993,
            smtp_host: "smtp.company.ru".to_owned(),
            smtp_port: 465,
            auth_type: AuthType::Password,
            secret: "pass".to_owned(),
            imap_security: None,
            smtp_security: None,
            verify_connection: Some(false),
            crypto_scheme: Some(0),
            auto_sign: Some(false),
            auto_encrypt: Some(false),
            sign_cert_thumbprint: None,
            auto_decrypt: Some(false),
            auto_verify: Some(false),
        })
        .await
        .expect("acc1");

    // 1. vCard export -> import round-trip into a fresh DB.
    svc1.save_contact(SaveContact {
        id: None,
        email: "sergey@partner.ru".to_owned(),
        display_name: "Сергей Морозов".to_owned(),
        company: "ООО Вектор; Юг".to_owned(),
        phone: "+7 900 123-45-67".to_owned(),
        notes: "Строка 1\nСтрока 2".to_owned(),
        is_vip: true,
    })
    .await
    .expect("save contact");

    let vcf_dump = svc1.export_vcards().await.expect("export vcf");
    assert!(vcf_dump.contains("BEGIN:VCARD"));
    assert!(vcf_dump.contains("CATEGORIES:VIP"));

    let temp2 = tempfile::tempdir().expect("temp2");
    let db2 = Database::open_in_memory().expect("db2");
    let svc2 = MailService::new(
        db2.clone(),
        Arc::new(InMemorySecretStore::new()),
        temp2.path().join("att2"),
    );
    let acc2 = svc2
        .create_account(CreateAccountRequest {
            email: "owner@company.ru".to_owned(),
            display_name: "Анна".to_owned(),
            imap_host: "imap.company.ru".to_owned(),
            imap_port: 993,
            smtp_host: "smtp.company.ru".to_owned(),
            smtp_port: 465,
            auth_type: AuthType::Password,
            secret: "pass".to_owned(),
            imap_security: None,
            smtp_security: None,
            verify_connection: Some(false),
            crypto_scheme: Some(0),
            auto_sign: Some(false),
            auto_encrypt: Some(false),
            sign_cert_thumbprint: None,
            auto_decrypt: Some(false),
            auto_verify: Some(false),
        })
        .await
        .expect("acc2");

    let vcf_report = svc2.import_vcards(vcf_dump).await.expect("import vcards");
    assert_eq!(vcf_report.imported, 1);
    assert_eq!(vcf_report.skipped_existing, 0);

    let imported_contacts = svc2.list_contacts(None).await.expect("list contacts");
    assert_eq!(imported_contacts.len(), 1);
    assert_eq!(imported_contacts[0].display_name, "Сергей Морозов");
    assert_eq!(imported_contacts[0].company, "ООО Вектор; Юг");
    assert_eq!(imported_contacts[0].notes, "Строка 1\nСтрока 2");
    assert!(imported_contacts[0].is_vip);

    // 2. Calendar .ics export -> parse_ics_events round-trip (timed + all-day).
    svc1.save_calendar_event(SaveCalendarEvent {
        id: None,
        account_id: Some(acc1.id.clone()),
        uid: Some("ev-timed-1@company.ru".to_owned()),
        summary: "Демо релиза".to_owned(),
        description: "Пункт 1\nПункт 2".to_owned(),
        location: "Кабинет 5, корпус А".to_owned(),
        organizer: String::new(),
        attendees: vec![],
        start_ts: 1_797_760_800, // 2026-12-20 10:00:00 UTC
        end_ts: 1_797_764_400,   // 2026-12-20 11:00:00 UTC
        all_day: false,
        status: None,
        rsvp_status: None,
        source_message_id: None,
    })
    .await
    .expect("save timed event");

    svc1.save_calendar_event(SaveCalendarEvent {
        id: None,
        account_id: Some(acc1.id.clone()),
        uid: Some("ev-allday-2@company.ru".to_owned()),
        summary: "Конференция".to_owned(),
        description: String::new(),
        location: "Москва".to_owned(),
        organizer: String::new(),
        attendees: vec![],
        start_ts: 1_798_156_800, // 2026-12-25 00:00:00 UTC
        end_ts: 1_798_243_200,   // 2026-12-26 00:00:00 UTC
        all_day: true,
        status: None,
        rsvp_status: None,
        source_message_id: None,
    })
    .await
    .expect("save all-day event");

    let ics_dump = svc1
        .export_calendar_ics(Some(acc1.id.clone()))
        .await
        .expect("export ics");
    let reparsed = parse_ics_events(&ics_dump).expect("parse exported ics");
    assert_eq!(reparsed.len(), 2);
    assert_eq!(reparsed[0].summary, "Демо релиза");
    assert_eq!(reparsed[0].description, "Пункт 1\nПункт 2");
    assert_eq!(reparsed[0].location, "Кабинет 5, корпус А");
    assert_eq!(reparsed[0].start_ts, 1_797_760_800);
    assert_eq!(reparsed[0].end_ts, 1_797_764_400);
    assert!(!reparsed[0].all_day);

    assert_eq!(reparsed[1].summary, "Конференция");
    assert!(reparsed[1].all_day);
    assert_eq!(reparsed[1].start_ts, 1_798_156_800);
    assert_eq!(reparsed[1].end_ts, 1_798_243_200);

    // 3. Raw .eml import into folder -> attachment saved on disk + FTS5 searchable.
    let inbox2 = db2
        .with_tx(|tx| {
            upsert_folder(
                tx,
                &NewFolder {
                    id: None,
                    account_id: acc2.id.clone(),
                    name: "Входящие".to_owned(),
                    remote_name: "INBOX".to_owned(),
                    folder_type: FolderType::Inbox,
                    unread_count: 0,
                    uid_validity: Some(1),
                    last_synced_uid: 0,
                },
            )
        })
        .expect("inbox2");

    let eml_bytes = build_lettre_message(&OutgoingEmail {
        from: "Иван <ivan@vendor.ru>".to_owned(),
        to: vec!["owner@company.ru".to_owned()],
        cc: vec!["Копия <copy@company.ru>".to_owned()],
        bcc: vec![],
        reply_to: None,
        in_reply_to: None,
        references: None,
        subject: "Импортированный акт Марс-99".to_owned(),
        text_plain: Some("Письмо из архивного .eml файла".to_owned()),
        text_html: Some("<p>Письмо из архивного <b>.eml</b> файла</p>".to_owned()),
        attachments: vec![OutgoingAttachment {
            filename: "report.txt".to_owned(),
            content_type: "text/plain".to_owned(),
            data: b"Annex details".to_vec(),
        }],
        read_receipt_to: None,
    })
    .expect("build eml")
    .formatted();

    let imported_msg = svc2
        .import_eml_into_folder(&acc2.id, &inbox2.id, eml_bytes)
        .await
        .expect("import eml");
    assert_eq!(imported_msg.header.subject, "Импортированный акт Марс-99");
    assert_eq!(imported_msg.attachments.len(), 1);
    assert!(imported_msg.attachments[0].is_downloaded);
    let att_payload = svc2
        .get_attachment(&imported_msg.attachments[0].id)
        .await
        .expect("get imported att");
    assert_eq!(att_payload.bytes.as_deref(), Some(&b"Annex details"[..]));

    // Queue, serialize and receive the entire forward before opening the attached email.
    let request = SendEmailRequest {
        account_id: acc2.id.clone(),
        email: OutgoingEmail {
            from: "owner@company.ru".into(),
            to: vec!["recipient@example.org".into()],
            cc: vec![],
            bcc: vec![],
            reply_to: None,
            in_reply_to: None,
            references: None,
            subject: "Пересылка во вложении".into(),
            text_plain: Some("См. вложение".into()),
            text_html: None,
            attachments: vec![],
            read_receipt_to: None,
        },
        attached_message_id: Some(imported_msg.header.id.clone()),
        draft_message_id: None,
        send_at_ts: None,
        protection: None,
    };
    let queued = svc2.send_email(request.clone(), &NoopEventSink).await.expect("queue");
    let payload: crate::core::sync::SendEmailPayload =
        serde_json::from_str(&queued.payload_json).expect("outbox");
    let wire = build_lettre_message(&payload.email).expect("forward").formatted();
    let received = svc2.import_eml_into_folder(&acc2.id, &inbox2.id, wire).await.expect("receive");
    assert_eq!(received.attachments.len(), 1);
    let eml = &received.attachments[0];
    assert_eq!(eml.content_type, "message/rfc822");
    assert_eq!(eml.filename, "Импортированный акт Марс-99.eml");
    let data = svc2.get_attachment(&eml.id).await.expect("download").bytes.expect("bytes");
    let opened = crate::core::mime::parse_eml_async(data).await.expect("open");
    assert_eq!(opened.subject, imported_msg.header.subject);
    assert_eq!(opened.from.expect("sender").email, "ivan@vendor.ru");
    assert_eq!(opened.to[0].email, "owner@company.ru");
    assert_eq!(opened.cc[0].email, "copy@company.ru");
    assert!(opened.text_html.expect("html").contains("<b>.eml</b>"));
    assert!(opened.text_plain.expect("text").contains("Письмо из архивного"));
    assert_eq!(opened.attachments.len(), 1);
    assert_eq!(opened.attachments[0].filename, "report.txt");
    assert_eq!(opened.attachments[0].data, b"Annex details");
    // Missing files must never silently disappear from the forwarded message.
    std::fs::remove_file(imported_msg.attachments[0].local_path.as_ref().expect("path")).expect("remove fixture");
    assert!(svc2.send_email(request, &NoopEventSink).await.is_err());

    let fts_hits = svc2
        .search_messages(SearchMessagesRequest {
            query: "Марс".to_owned(),
            account_id: Some(acc2.id.clone()),
            ..Default::default()
        })
        .await
        .expect("fts search imported eml");
    assert_eq!(fts_hits.len(), 1);
    assert_eq!(fts_hits[0].message.id, imported_msg.header.id);
}

#[tokio::test]
async fn mail_service_provider_autoconfig_oauth2_loopback_and_auto_refresh() {
    use std::collections::HashMap;
    use tokio::io::AsyncReadExt;

    use crate::core::db::now_unix_secs;
    use crate::core::oauth::http_client::percent_decode;
    use crate::core::oauth::{
        base64url_encode, load_oauth_tokens, resolve_valid_access_token, store_oauth_tokens,
    };
    use crate::core::providers::ProviderId;
    use crate::core::service::{SaveOAuthProviderAppRequest, StartOAuthLoginRequest};

    let tmp = TempDir::new().expect("tempdir");
    let db = Database::open(tmp.path().join("oauth-test.db")).expect("open db");
    let secrets = Arc::new(InMemorySecretStore::new());
    let svc = MailService::new(db, secrets.clone(), tmp.path().join("attachments"));

    // 1. Provider registry & autoconfig by email domain
    let all = svc.list_mail_providers().await.expect("list providers");
    assert_eq!(all.len(), 4);
    let detected = svc
        .detect_mail_provider("User@Ya.ru")
        .await
        .expect("detect yandex query")
        .expect("detect yandex");
    assert_eq!(detected.id, ProviderId::Yandex);
    assert_eq!(detected.imap_host, "imap.yandex.ru");

    // 1b. Persistent OAuth app registration (SQLite + keyring)
    let saved_app = svc
        .save_oauth_provider_app(SaveOAuthProviderAppRequest {
            provider_id: ProviderId::Gmail,
            client_id: "persisted-gmail-client-id".to_owned(),
            client_secret: Some("persisted-gmail-secret".to_owned()),
            redirect_port: None,
        })
        .await
        .expect("save oauth app");
    assert_eq!(
        saved_app.oauth.as_ref().and_then(|o| o.client_id.as_deref()),
        Some("persisted-gmail-client-id")
    );
    assert!(saved_app.oauth.as_ref().is_some_and(|o| o.has_client_secret));

    let providers_after_save = svc.list_mail_providers().await.expect("list after save");
    let gmail_after_save = providers_after_save
        .iter()
        .find(|p| p.id == ProviderId::Gmail)
        .expect("gmail");
    assert_eq!(
        gmail_after_save
            .oauth
            .as_ref()
            .and_then(|o| o.client_id.as_deref()),
        Some("persisted-gmail-client-id")
    );

    // 2. Spin up mock OAuth2 token endpoint on 127.0.0.1:0 (authorization_code + refresh_token)
    let token_listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind token listener");
    let token_port = token_listener.local_addr().expect("addr").port();
    let seen_grants = Arc::new(Mutex::new(Vec::<HashMap<String, String>>::new()));
    let seen_grants_clone = Arc::clone(&seen_grants);

    tokio::spawn(async move {
        for idx in 0..2 {
            let (mut stream, _) = token_listener.accept().await.expect("accept token req");
            let mut buf = vec![0u8; 8192];
            let n = stream.read(&mut buf).await.expect("read token req");
            let raw = String::from_utf8_lossy(&buf[..n]);
            let body = raw.split("\r\n\r\n").nth(1).unwrap_or("");
            let mut form = HashMap::new();
            for pair in body.split('&').filter(|s| !s.is_empty()) {
                let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
                form.insert(percent_decode(k), percent_decode(v));
            }
            seen_grants_clone.lock().expect("lock").push(form);

            let mock_id_token = format!(
                "{}.{}.sig",
                base64url_encode(br#"{"alg":"RS256"}"#),
                base64url_encode(br#"{"email":"alice@gmail.com"}"#)
            );
            let json = if idx == 0 {
                format!(
                    r#"{{"access_token":"svc-access-1","refresh_token":"svc-refresh-1","expires_in":3600,"token_type":"Bearer","scope":"https://mail.google.com/","id_token":"{mock_id_token}"}}"#
                )
            } else {
                r#"{"access_token":"svc-access-2","expires_in":7200,"token_type":"Bearer"}"#
                    .to_owned()
            };
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                json.len(),
                json
            );
            stream.write_all(resp.as_bytes()).await.expect("write json");
        }
    });

    // 3. Start OAuth login WITHOUT passing client_id (uses persisted SQLite/keyring app config)
    let started = svc
        .start_oauth_login(StartOAuthLoginRequest {
            email: None,
            provider_id: Some(ProviderId::Gmail),
            client_id: None,
            token_url: Some(format!("http://127.0.0.1:{token_port}/token")),
            open_browser: Some(false),
            timeout_secs: Some(10),
            ..Default::default()
        })
        .await
        .expect("start oauth");
    assert!(started.auth_url.contains("client_id=persisted-gmail-client-id"));
    assert!(started.auth_url.contains("code_challenge_method=S256"));
    assert!(started.redirect_uri.starts_with("http://127.0.0.1:"));

    // Parse host:port and state from started.redirect_uri & auth_url
    let cb_authority = started
        .redirect_uri
        .trim_start_matches("http://")
        .split('/')
        .next()
        .expect("authority");
    let cb_port: u16 = cb_authority
        .split(':')
        .nth(1)
        .expect("port")
        .parse()
        .expect("parse port");
    let state_param = started
        .auth_url
        .split('?')
        .nth(1)
        .unwrap_or("")
        .split('&')
        .find_map(|kv| kv.strip_prefix("state="))
        .expect("state query param")
        .to_owned();

    let mut cb_conn = tokio::net::TcpStream::connect(("127.0.0.1", cb_port))
        .await
        .expect("connect cb");
    let cb_req = format!(
        "GET /oauth/callback?code=svc-code-777&state={state_param} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"
    );
    cb_conn
        .write_all(cb_req.as_bytes())
        .await
        .expect("write cb");
    let mut cb_resp = vec![0u8; 1024];
    let n = cb_conn.read(&mut cb_resp).await.expect("read cb resp");
    assert!(String::from_utf8_lossy(&cb_resp[..n]).contains("200 OK"));

    let completed = svc
        .complete_oauth_login(&started.session_id, Some(10))
        .await
        .expect("complete oauth");
    assert_eq!(completed.provider_id, ProviderId::Gmail);
    assert!(completed.has_refresh_token);
    assert_eq!(completed.email.as_deref(), Some("alice@gmail.com"));

    // 4. Create OAuth2 account persisting token JSON in SecretStore
    let acc = svc
        .create_account(CreateAccountRequest {
            email: "alice@gmail.com".to_owned(),
            display_name: "Alice".to_owned(),
            imap_host: "imap.gmail.com".to_owned(),
            imap_port: 993,
            smtp_host: "smtp.gmail.com".to_owned(),
            smtp_port: 465,
            auth_type: AuthType::Oauth2,
            secret: completed.token_json.clone(),
            imap_security: Some(ImapSecurity::Tls),
            smtp_security: Some(SmtpSecurity::Tls),
            verify_connection: Some(false),
            crypto_scheme: Some(0),
            auto_sign: Some(false),
            auto_encrypt: Some(false),
            sign_cert_thumbprint: None,
            auto_decrypt: Some(false),
            auto_verify: Some(false),
        })
        .await
        .expect("create oauth2 account");

    // 5. Force expiry and verify resolve_valid_access_token refreshes via loopback mock & updates SecretStore
    let mut stored = load_oauth_tokens(secrets.clone(), &acc.credential_ref)
        .await
        .expect("load tokens")
        .expect("token bundle present");
    stored.expires_at_ts = Some(now_unix_secs() - 10);
    store_oauth_tokens(secrets.clone(), &acc.credential_ref, &stored)
        .await
        .expect("save expired");

    let refreshed = resolve_valid_access_token(
        secrets.clone(),
        &acc.credential_ref,
        &acc.email,
        &acc.imap_host,
        now_unix_secs(),
    )
    .await
    .expect("refresh access token");
    assert_eq!(refreshed, "svc-access-2");

    let updated = load_oauth_tokens(secrets, &acc.credential_ref)
        .await
        .expect("reload")
        .expect("some");
    assert_eq!(updated.access_token, "svc-access-2");
    assert_eq!(updated.refresh_token.as_deref(), Some("svc-refresh-1"));

    {
        let grants = seen_grants.lock().expect("lock");
        assert_eq!(grants.len(), 2);
        assert_eq!(
            grants[0].get("grant_type").map(String::as_str),
            Some("authorization_code")
        );
        assert_eq!(
            grants[0].get("client_secret").map(String::as_str),
            Some("persisted-gmail-secret")
        );
        assert_eq!(
            grants[1].get("grant_type").map(String::as_str),
            Some("refresh_token")
        );
        assert_eq!(
            grants[1].get("client_secret").map(String::as_str),
            Some("persisted-gmail-secret")
        );
    }

    // 6. Clearing OAuth app removes saved client_id and keyring client_secret cleanly
    svc.clear_oauth_provider_app(ProviderId::Gmail)
        .await
        .expect("clear oauth app");
    let after_clear = svc.list_mail_providers().await.expect("list after clear");
    let gmail_cleared = after_clear
        .iter()
        .find(|p| p.id == ProviderId::Gmail)
        .expect("gmail cleared");
    assert!(gmail_cleared.oauth.as_ref().is_some_and(|o| o.client_id.is_none() && !o.has_client_secret));
}
