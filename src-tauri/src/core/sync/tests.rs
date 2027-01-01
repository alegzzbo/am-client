use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use async_imap::imap_proto::NameAttribute;
use async_trait::async_trait;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

use crate::core::db::Database;
use crate::core::db::accounts::create_account;
use crate::core::db::folders::{
    SentFolderCandidate, get_folder, list_folders, rank_sent_candidates, resolve_sent_folder_remote,
};
use crate::core::db::messages::{get_message_detail, get_message_header, list_messages, upsert_message};
use crate::core::db::models::{
    AuthType, FolderType, MessageListFilter, NewAccount, NewSyncQueueItem, SearchFilter,
    SyncStatus, UpsertMessage,
};
use crate::core::db::search::search_messages;
use crate::core::db::sync_queue::{enqueue_sync_action, get_sync_item};
use crate::core::error::{CoreError, CoreResult};
use crate::core::imap::{
    AsyncImapClient, ImapClient, ImapConfig, ImapSecurity, MailboxState, RemoteFolder,
    RemoteMessage, classify_folder, ensure_crlf, format_uid_set,
};
use crate::core::mime::parse_eml;
use lettre::Message as LettreMessage;
use crate::core::smtp::{
    LettreSmtpClient, OutgoingAttachment, OutgoingEmail, SmtpClient, SmtpConfig, SmtpSecurity,
    build_lettre_message,
};
use crate::core::sync::{
    BackoffConfig, DeleteMessagePayload, MoveMessagePayload, QueueProcessOptions, SendEmailPayload,
    SetFlaggedPayload, SetPinnedPayload, SetReadPayload, SyncAction, enqueue_action,
    process_account_queue_once, sync_account, sync_folder_messages,
};

#[derive(Default)]
struct MockMailbox {
    uid_validity: u32,
    messages: BTreeMap<u32, RemoteMessage>,
}

type RecordedFlagUpdate = (String, u32, Option<bool>, Option<bool>, Option<bool>);
type ReadFlagsHook = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct MockImapClient {
    folders: Vec<RemoteFolder>,
    mailboxes: HashMap<String, MockMailbox>,
    flag_updates: Vec<RecordedFlagUpdate>,
    moves: Vec<(String, u32, String)>,
    deletes: Vec<(String, u32)>,
    appends: Vec<(String, Option<String>, Vec<u8>)>,
    stall_append: bool,
    fail_next_ops: usize,
    on_read_flags: Option<ReadFlagsHook>,
}

impl MockImapClient {
    fn maybe_fail(&mut self) -> CoreResult<()> {
        if self.fail_next_ops > 0 {
            self.fail_next_ops -= 1;
            return Err(CoreError::Imap("simulated transient IMAP error".into()));
        }
        Ok(())
    }
}

#[async_trait]
impl ImapClient for MockImapClient {
    async fn test_connection(&mut self) -> CoreResult<()> {
        self.maybe_fail()
    }

    async fn list_folders(&mut self) -> CoreResult<Vec<RemoteFolder>> {
        self.maybe_fail()?;
        Ok(self.folders.clone())
    }

    async fn select_folder(&mut self, remote_name: &str) -> CoreResult<MailboxState> {
        self.maybe_fail()?;
        let mb = self
            .mailboxes
            .get(remote_name)
            .ok_or_else(|| CoreError::Imap(format!("unknown mailbox {remote_name}")))?;
        let exists = u32::try_from(mb.messages.len()).unwrap_or(u32::MAX);
        let uid_next = mb.messages.keys().next_back().map(|u| u + 1).or(Some(1));
        Ok(MailboxState {
            uid_validity: Some(mb.uid_validity),
            exists,
            uid_next,
        })
    }

    async fn list_uids_after(
        &mut self,
        remote_name: &str,
        after_uid: u32,
        limit: usize,
    ) -> CoreResult<Vec<u32>> {
        self.maybe_fail()?;
        let mb = self
            .mailboxes
            .get(remote_name)
            .ok_or_else(|| CoreError::Imap(format!("unknown mailbox {remote_name}")))?;
        let mut uids: Vec<u32> = mb
            .messages
            .keys()
            .copied()
            .filter(|&u| u > after_uid)
            .collect();
        if limit > 0 && uids.len() > limit {
            if after_uid == 0 {
                uids = uids.split_off(uids.len() - limit);
            } else {
                uids.truncate(limit);
            }
        }
        Ok(uids)
    }

    async fn read_flags(&mut self, remote_name: &str, uids: &[u32]) -> CoreResult<Vec<(u32, bool)>> {
        let mb = &self.mailboxes[remote_name];
        let flags = uids.iter().filter_map(|uid| mb.messages.get(uid).map(|m| (*uid, m.is_read))).collect();
        if let Some(hook) = self.on_read_flags.take() {
            hook();
        }
        Ok(flags)
    }

    async fn fetch_messages(
        &mut self,
        remote_name: &str,
        uids: &[u32],
    ) -> CoreResult<Vec<RemoteMessage>> {
        self.maybe_fail()?;
        let mb = self
            .mailboxes
            .get(remote_name)
            .ok_or_else(|| CoreError::Imap(format!("unknown mailbox {remote_name}")))?;
        let mut out = Vec::new();
        for &uid in uids {
            if let Some(msg) = mb.messages.get(&uid) {
                out.push(msg.clone());
            }
        }
        Ok(out)
    }

    async fn set_flags(
        &mut self,
        remote_name: &str,
        uid: u32,
        seen: Option<bool>,
        flagged: Option<bool>,
        pinned: Option<bool>,
    ) -> CoreResult<()> {
        self.maybe_fail()?;
        self.flag_updates
            .push((remote_name.to_owned(), uid, seen, flagged, pinned));
        Ok(())
    }

    async fn move_message(
        &mut self,
        from_folder: &str,
        uid: u32,
        to_folder: &str,
    ) -> CoreResult<()> {
        self.maybe_fail()?;
        self.moves
            .push((from_folder.to_owned(), uid, to_folder.to_owned()));
        Ok(())
    }

    async fn delete_message(&mut self, remote_name: &str, uid: u32) -> CoreResult<()> {
        self.maybe_fail()?;
        self.deletes.push((remote_name.to_owned(), uid));
        Ok(())
    }

    async fn append_message(
        &mut self,
        remote_name: &str,
        flags: Option<&str>,
        raw_rfc822: &[u8],
    ) -> CoreResult<()> {
        self.maybe_fail()?;
        self.appends.push((
            remote_name.to_owned(),
            flags.map(str::to_owned),
            raw_rfc822.to_vec(),
        ));
        if self.stall_append {
            std::future::pending::<()>().await;
        }
        Ok(())
    }

    async fn logout(&mut self) -> CoreResult<()> {
        Ok(())
    }
}

#[derive(Default)]
struct MockSmtpClient {
    sent: Mutex<Vec<OutgoingEmail>>,
    raw_sent: Mutex<usize>,
    fail_remaining: Mutex<usize>,
}

impl MockSmtpClient {
    fn failing(times: usize) -> Self {
        Self {
            sent: Mutex::new(Vec::new()),
            raw_sent: Mutex::new(0),
            fail_remaining: Mutex::new(times),
        }
    }

    fn sent_count(&self) -> usize {
        self.sent.lock().expect("lock").len()
            + *self.raw_sent.lock().expect("lock")
    }
}

#[async_trait]
impl SmtpClient for MockSmtpClient {
    async fn test_connection(&self) -> CoreResult<()> {
        Ok(())
    }

    async fn send_email(&self, email: &OutgoingEmail) -> CoreResult<Vec<u8>> {
        {
            let mut rem = self.fail_remaining.lock().expect("lock");
            if *rem > 0 {
                *rem -= 1;
                return Err(CoreError::Smtp("simulated SMTP temporary 451 error".into()));
            }
        }
        let msg = build_lettre_message(email)?;
        let formatted = msg.formatted();
        self.sent.lock().expect("lock").push(email.clone());
        Ok(formatted)
    }

    async fn send_email_raw(&self, _email: &OutgoingEmail, _rfc822_bytes: &[u8]) -> CoreResult<Vec<u8>> {
        {
            let mut rem = self.fail_remaining.lock().expect("lock");
            if *rem > 0 {
                *rem -= 1;
                return Err(CoreError::Smtp("simulated SMTP temporary 451 error".into()));
            }
        }
        *self.raw_sent.lock().expect("lock") += 1;
        Ok(Vec::new())
    }
}

fn sample_send() -> SyncAction {
    SyncAction::SendEmail(Box::new(SendEmailPayload {
        undo_send: false,
        protected_rfc822: None,
        email: OutgoingEmail {
            from: "sender@example.org".into(),
            to: vec!["receiver@example.org".into()],
            cc: vec![],
            bcc: vec![],
            reply_to: None,
            in_reply_to: None,
            references: None,
            subject: "Test APPEND".into(),
            text_plain: Some("Body".into()),
            text_html: None,
            attachments: vec![],
            read_receipt_to: None,
        },
        draft_message_id: None,
        sent_folder_remote: Some("Sent".into()),
        protection: None,
    }))
}

#[tokio::test]
async fn manual_send_skips_only_the_current_accounts_undo_window() {
    use crate::core::db::sync_queue::{mark_retry_or_failed, release_undo_sends};

    let db = Database::open_in_memory().expect("db");
    let account = create_test_account(&db, "sender@example.org");
    let other = create_test_account(&db, "other@example.org");
    let mut automatic = sample_send();
    if let SyncAction::SendEmail(payload) = &mut automatic {
        payload.undo_send = true;
    }
    let pending = enqueue_action(&db, &account, &automatic, Some(107)).await.expect("undo");
    let scheduled = enqueue_action(&db, &account, &sample_send(), Some(107)).await.expect("scheduled");
    let unrelated = enqueue_action(&db, &other, &automatic, Some(107)).await.expect("other account");
    let retry = enqueue_action(&db, &account, &automatic, Some(107)).await.expect("retry");
    db.with_tx(|tx| mark_retry_or_failed(tx, &retry.id, "offline", Some(107), 3))
        .expect("defer");

    let smtp = MockSmtpClient::default();
    let mut imap = MockImapClient::default();
    let options = QueueProcessOptions { now_ts: 100, batch_size: 10 };
    let before = process_account_queue_once(
        &db, &account, &mut imap, &smtp, None, options, BackoffConfig::default(),
    ).await.expect("background");
    assert_eq!(before.picked_up, 0);

    db.with_tx(|tx| {
        assert_eq!(release_undo_sends(tx, &account, 100)?, vec![pending.id.clone()]);
        assert!(release_undo_sends(tx, &account, 100)?.is_empty());
        for item in [&scheduled, &unrelated, &retry] {
            assert_eq!(get_sync_item(tx, &item.id)?.next_retry_at, Some(107));
        }
        Ok(())
    }).expect("release once");
    for completed in [1, 0] {
        let report = process_account_queue_once(
            &db, &account, &mut imap, &smtp, None, options, BackoffConfig::default(),
        ).await.expect("manual");
        assert_eq!(report.completed, completed);
    }
    assert_eq!(smtp.sent_count(), 1);
}

#[tokio::test(start_paused = true)]
async fn stalled_append_does_not_block_sync_or_resend_accepted_mail() {
    let db = Database::open_in_memory().expect("db");
    let account = create_test_account(&db, "sender@example.org");
    let item = enqueue_action(&db, &account, &sample_send(), None).await.expect("enqueue");
    let smtp = MockSmtpClient::default();
    let mut imap = MockImapClient { stall_append: true, ..Default::default() };
    let mut other = MockImapClient { stall_append: true, ..Default::default() };
    let policy = BackoffConfig::default();
    let (a, b) = tokio::join!(
        process_account_queue_once(&db, &account, &mut imap, &smtp, None, QueueProcessOptions { now_ts: 123, batch_size: 10 }, policy),
        process_account_queue_once(&db, &account, &mut other, &smtp, None, QueueProcessOptions { now_ts: 123, batch_size: 10 }, policy),
    );
    assert!(matches!((&a, &b),
        (Err(CoreError::SentCopy(_)), Ok(_)) | (Ok(_), Err(CoreError::SentCopy(_)))
    ));
    assert_eq!(db.with_conn(|c| get_sync_item(c, &item.id)).expect("sent").status, SyncStatus::Completed);
    imap.stall_append = false;
    let retry = process_account_queue_once(&db, &account, &mut imap, &smtp, None, QueueProcessOptions { now_ts: 999, batch_size: 10 }, policy)
        .await.expect("next sync");
    assert_eq!(retry.picked_up, 0);
    assert_eq!(smtp.sent_count(), 1);
}

fn create_test_account(db: &Database, email: &str) -> String {
    db.with_tx(|tx| {
        let acc = create_account(
            tx,
            &NewAccount {
                id: None,
                email: email.to_owned(),
                display_name: "Test User".to_owned(),
                imap_host: "imap.example.com".to_owned(),
                imap_port: 993,
                smtp_host: "smtp.example.com".to_owned(),
                smtp_port: 465,
                auth_type: AuthType::Password,
                credential_ref: format!("am-client:{email}"),
                created_at: Some(1_700_000_000),
                crypto_scheme: Some(0),
                auto_sign: Some(false),
                auto_encrypt: Some(false),
                sign_cert_thumbprint: None,
                auto_decrypt: Some(false),
                auto_verify: Some(false),
            },
        )?;
        Ok(acc.id)
    })
    .expect("create account")
}

fn sample_eml_bytes(subject: &str, body: &str, with_pdf: bool) -> Vec<u8> {
    if !with_pdf {
        return format!(
            "From: Ivan <ivan@company.ru>\r\n\
             To: Maria <maria@company.ru>\r\n\
             Subject: {subject}\r\n\
             Date: Thu, 17 Dec 2026 10:00:00 +0000\r\n\
             Message-ID: <{subject}@company.ru>\r\n\
             Content-Type: text/plain; charset=utf-8\r\n\
             \r\n\
             {body}\r\n"
        )
        .into_bytes();
    }

    format!(
        "From: Billing <billing@company.ru>\r\n\
         To: Maria <maria@company.ru>\r\n\
         Subject: {subject}\r\n\
         Date: Thu, 17 Dec 2026 11:00:00 +0000\r\n\
         Message-ID: <invoice-1@company.ru>\r\n\
         MIME-Version: 1.0\r\n\
         Content-Type: multipart/mixed; boundary=\"B1\"\r\n\
         \r\n\
         --B1\r\n\
         Content-Type: text/plain; charset=utf-8\r\n\
         \r\n\
         {body}\r\n\
         --B1\r\n\
         Content-Type: application/pdf; name=\"act.pdf\"\r\n\
         Content-Disposition: attachment; filename=\"act.pdf\"\r\n\
         Content-Transfer-Encoding: base64\r\n\
         \r\n\
         JVBERi0xLjQK\r\n\
         --B1--\r\n"
    )
    .into_bytes()
}

#[test]
fn imap_helpers_smtp_builder_and_backoff_math() {
    assert_eq!(format_uid_set(&[]), "");
    assert_eq!(format_uid_set(&[5, 1, 2, 3, 7, 10, 11, 2]), "1:3,5,7,10:11");

    assert_eq!(classify_folder(&[NameAttribute::Sent], "CustomSent"), FolderType::Sent);
    assert_eq!(classify_folder(&[NameAttribute::Junk], "Bulk"), FolderType::Spam);
    assert_eq!(classify_folder(&[], "INBOX"), FolderType::Inbox);
    assert_eq!(classify_folder(&[], "Корзина"), FolderType::Trash);
    assert_eq!(classify_folder(&[], "INBOX/&BBoEPgRABDcEOAQ9BDA-"), FolderType::Trash);
    assert_eq!(classify_folder(&[], "&BB4EQgQ,BEAEMAQyBDsENQQ9BD0ESwQ1-"), FolderType::Sent);
    assert_eq!(classify_folder(&[], "Отправленные элементы"), FolderType::Sent);
    assert_eq!(classify_folder(&[], "Отправленная почта"), FolderType::Sent);
    assert_eq!(classify_folder(&[], "Sent Messages"), FolderType::Sent);
    assert_eq!(
        classify_folder(&[], "INBOX\\Отправленные элементы"),
        FolderType::Sent
    );
    assert_eq!(classify_folder(&[], "Work/2026"), FolderType::Custom);

    let already_crlf = b"From: a@b.ru\r\nSubject: Hi\r\n\r\nBody\r\n";
    assert!(matches!(
        ensure_crlf(already_crlf),
        std::borrow::Cow::Borrowed(_)
    ));
    let bare_lf = b"From: a@b.ru\nSubject: Hi\r\n\nBody\n";
    assert_eq!(
        ensure_crlf(bare_lf).as_ref(),
        b"From: a@b.ru\r\nSubject: Hi\r\n\r\nBody\r\n"
    );

    let backoff = BackoffConfig {
        base_delay_secs: 5,
        max_delay_secs: 30,
        max_retries: 4,
    };
    assert_eq!(backoff.delay_secs(0), 5);
    assert_eq!(backoff.delay_secs(1), 10);
    assert_eq!(backoff.delay_secs(2), 20);
    assert_eq!(backoff.delay_secs(3), 30);
    assert_eq!(backoff.delay_secs(100), 30);

    // Build outgoing email with both plain, HTML, and attachment and verify it round-trips through parse_eml!
    let outgoing = OutgoingEmail {
        from: "Alice <alice@example.com>".to_owned(),
        to: vec!["Bob <bob@example.com>".to_owned()],
        cc: vec!["carol@example.com".to_owned()],
        bcc: vec![],
        reply_to: None,
        in_reply_to: Some("<parent@example.com>".to_owned()),
        references: Some("<root@example.com> <parent@example.com>".to_owned()),
        subject: "Квартальный акт".to_owned(),
        text_plain: Some("Текст письма".to_owned()),
        text_html: Some("<p>Текст письма</p>".to_owned()),
        attachments: vec![OutgoingAttachment {
            filename: "report.pdf".to_owned(),
            content_type: "application/pdf".to_owned(),
            data: b"%PDF-1.4\n".to_vec(),
        }],
        read_receipt_to: None,
    };
    let built = build_lettre_message(&outgoing).expect("build lettre message");
    let parsed = parse_eml(&built.formatted()).expect("parse built email");
    assert_eq!(parsed.subject, "Квартальный акт");
    assert_eq!(parsed.attachments.len(), 1);
    assert_eq!(parsed.attachments[0].filename, "report.pdf");
    assert_eq!(parsed.attachments[0].data, b"%PDF-1.4\n");

    // Empty recipients rejected.
    let mut bad = outgoing;
    bad.to.clear();
    bad.cc.clear();
    assert!(matches!(build_lettre_message(&bad), Err(CoreError::InvalidInput(_))));
}

#[tokio::test]
async fn sync_engine_fetches_incrementally_indexes_fts5_and_handles_uid_validity_reset() {
    let db = Database::open_in_memory().expect("in-memory db");
    let account_id = create_test_account(&db, "maria@company.ru");

    let mut mock_imap = MockImapClient {
        folders: vec![
            RemoteFolder {
                name: "INBOX".to_owned(),
                remote_name: "INBOX".to_owned(),
                folder_type: FolderType::Inbox,
                delimiter: Some("/".to_owned()),
                selectable: true,
                has_special_use: false,
            },
            RemoteFolder {
                name: "[Gmail]".to_owned(),
                remote_name: "[Gmail]".to_owned(),
                folder_type: FolderType::Custom,
                delimiter: Some("/".to_owned()),
                selectable: false, // Must be skipped.
                has_special_use: false,
            },
            RemoteFolder {
                name: "Sent".to_owned(),
                remote_name: "Sent".to_owned(),
                folder_type: FolderType::Sent,
                delimiter: Some("/".to_owned()),
                selectable: true,
                has_special_use: false,
            },
        ],
        ..Default::default()
    };

    let mut inbox_mb = MockMailbox {
        uid_validity: 1001,
        messages: BTreeMap::new(),
    };
    let eml1 = sample_eml_bytes("Договор-2026", "Прошу согласовать срочный договор.", true);
    inbox_mb.messages.insert(
        10,
        RemoteMessage {
            uid: 10,
            is_read: false,
            is_flagged: true,
            is_pinned: true,
            internal_date_ts: Some(1_797_500_000),
            raw_size: eml1.len() as i64,
            raw_rfc822: eml1,
        },
    );
    mock_imap.mailboxes.insert("INBOX".to_owned(), inbox_mb);
    mock_imap.mailboxes.insert(
        "Sent".to_owned(),
        MockMailbox {
            uid_validity: 2002,
            messages: BTreeMap::new(),
        },
    );

    let report = sync_account(&db, &account_id, &mut mock_imap, None, 500)
        .await
        .expect("initial sync");
    assert_eq!(report.synced_folders, 2);
    assert_eq!(report.total_fetched_messages, 1);

    let folders = db
        .with_conn(|c| list_folders(c, &account_id))
        .expect("list folders");
    assert_eq!(folders.len(), 2);
    let inbox = folders
        .iter()
        .find(|f| f.remote_name == "INBOX")
        .expect("inbox");
    assert_eq!(inbox.last_synced_uid, 10);
    assert_eq!(inbox.uid_validity, Some(1001));
    assert_eq!(inbox.unread_count, 1);

    let unchanged = sync_account(&db, &account_id, &mut mock_imap, None, 500)
        .await
        .expect("repeat sync");
    assert_eq!(unchanged.total_fetched_messages, 0);
    assert_eq!(db.with_conn(|c| get_folder(c, &inbox.id)).expect("inbox").unread_count, 1);

    // Verify FTS5 search finds the synced Cyrillic body and attachment metadata was persisted.
    let hits = db
        .with_conn(|c| {
            search_messages(
                c,
                &SearchFilter {
                    query: "согласовать".to_owned(),
                    ..Default::default()
                },
            )
        })
        .expect("fts search");
    assert_eq!(hits.len(), 1);
    assert!(hits[0].message.is_flagged);
    assert!(hits[0].message.is_pinned);
    assert!(hits[0].message.has_attachments);

    let detail = db
        .with_conn(|c| get_message_detail(c, &hits[0].message.id))
        .expect("detail");
    assert_eq!(detail.attachments.len(), 1);
    assert_eq!(detail.attachments[0].filename, "act.pdf");
    let tmp = tempfile::tempdir().expect("cache dir");
    let service = crate::core::service::MailService::new(
        db.clone(), Arc::new(crate::core::secrets::InMemorySecretStore::new()), tmp.path().to_path_buf(),
    );
    service.restore_attachments(&detail.header, inbox, 10, &mut mock_imap).await.expect("lazy IMAP fetch");
    let part = service.get_attachment(&detail.attachments[0].id).await.expect("cached attachment");
    assert_eq!(part.bytes.as_deref(), Some(&b"%PDF-1.4\n"[..]));

    // Incremental sync: add UID 15 and verify only 1 new message is fetched.
    let eml2 = sample_eml_bytes("Встреча", "Созвон в пятницу в 15:00.", false);
    mock_imap
        .mailboxes
        .get_mut("INBOX")
        .expect("inbox mb")
        .messages
        .insert(
            15,
            RemoteMessage {
                uid: 15,
                is_read: true,
                is_flagged: false,
                is_pinned: false,
                internal_date_ts: Some(1_797_505_000),
                raw_size: eml2.len() as i64,
                raw_rfc822: eml2,
            },
        );
    let inc = sync_folder_messages(&db, &account_id, &inbox.id, &mut mock_imap, None, 500)
        .await
        .expect("incremental sync");
    assert!(!inc.uid_validity_reset);
    assert_eq!(inc.fetched_messages, 1);
    assert_eq!(inc.last_synced_uid, 15);

    // A second client reads UID 10 and marks UID 15 unread, without new mail.
    let mail = &mut mock_imap.mailboxes.get_mut("INBOX").expect("inbox").messages;
    mail.get_mut(&10).expect("ten").is_read = true;
    mail.get_mut(&15).expect("fifteen").is_read = false;
    let flags = sync_folder_messages(&db, &account_id, &inbox.id, &mut mock_imap, None, 2)
        .await.expect("flag sync");
    assert_eq!(flags.fetched_messages, 0);
    assert!(db.with_conn(|c| get_message_detail(c, &detail.header.id)).expect("flag").header.is_read);
    assert_eq!(db.with_conn(|c| get_folder(c, &inbox.id)).expect("counts").unread_count, 1);

    let mail = &mut mock_imap.mailboxes.get_mut("INBOX").expect("inbox").messages;
    let mut old = mail[&10].clone();
    old.uid = 4;
    old.raw_rfc822 = sample_eml_bytes("Архив", "Венюково", false);
    mail.insert(4, old);
    let expanded = sync_folder_messages(&db, &account_id, &inbox.id, &mut mock_imap, None, 3)
        .await.expect("increase history");
    assert_eq!(expanded.last_synced_uid, 15);
    assert_eq!(expanded.fetched_messages, 1);
    assert!(expanded.notification_candidates.is_empty());
    let mail = &mut mock_imap.mailboxes.get_mut("INBOX").expect("inbox").messages;
    for uid in [1, 2, 8] {
        let mut old = mail[&10].clone();
        old.uid = uid;
        old.raw_rfc822 = sample_eml_bytes(&format!("Older-{uid}"), "Архив", false);
        mail.insert(uid, old);
    }
    let all = sync_folder_messages(&db, &account_id, &inbox.id, &mut mock_imap, None, usize::MAX)
        .await.expect("all messages");
    assert_eq!(all.fetched_messages, 3);
    assert_eq!(all.last_synced_uid, 15);
    assert!(all.notification_candidates.is_empty());
    let repeat = sync_folder_messages(&db, &account_id, &inbox.id, &mut mock_imap, None, usize::MAX)
        .await.expect("repeat full history");
    assert_eq!(repeat.fetched_messages, 0);

    // Outlook moved an unread message. A smaller page must not evict other cached rows.
    mock_imap.mailboxes.get_mut("INBOX").unwrap().messages.remove(&15);
    sync_folder_messages(&db, &account_id, &inbox.id, &mut mock_imap, None, 2).await.unwrap();
    let kept = db.with_conn(|c| list_messages(c, &inbox.id, &MessageListFilter::default())).unwrap();
    assert_eq!(kept.len(), 5);
    assert!(kept.iter().all(|m| m.remote_uid != Some(15)));
    assert_eq!(db.with_conn(|c| get_folder(c, &inbox.id)).unwrap().unread_count, 0);

    // Add a local draft (remote_uid = None) and simulate UIDVALIDITY change on the server.
    db.with_tx(|tx| {
        upsert_message(
            tx,
            &UpsertMessage {
                id: Some("local-draft-1".to_owned()),
                account_id: account_id.clone(),
                folder_id: inbox.id.clone(),
                remote_uid: None,
                message_id_header: None,
                in_reply_to: None,
                references_header: None,
                thread_id: None,
                subject: "Локальный черновик".to_owned(),
                from_addr: "maria@company.ru".to_owned(),
                to_addrs_json: "[]".to_owned(),
                cc_addrs_json: "[]".to_owned(),
                date_ts: 1_797_510_000,
                snippet: "draft".to_owned(),
                is_read: true,
                is_flagged: false,
                is_pinned: false,
                snoozed_until_ts: None,
                has_attachments: false,
                raw_size: 10,
                    crypto_scheme: 0,
                    is_signed: false,
                    is_encrypted: false,
                    signature_state: 0,
                    signature_summary: String::new(),
            },
        )?;
        Ok(())
    })
    .expect("save draft");

    let eml_reset = sample_eml_bytes("После-сброса", "Новый UID после UIDVALIDITY.", false);
    let mut reset_mb = MockMailbox {
        uid_validity: 9999,
        messages: BTreeMap::new(),
    };
    reset_mb.messages.insert(
        1,
        RemoteMessage {
            uid: 1,
            is_read: false,
            is_flagged: false,
            is_pinned: false,
            internal_date_ts: Some(1_797_520_000),
            raw_size: eml_reset.len() as i64,
            raw_rfc822: eml_reset,
        },
    );
    mock_imap.mailboxes.insert("INBOX".to_owned(), reset_mb);

    let reset_report = sync_folder_messages(&db, &account_id, &inbox.id, &mut mock_imap, None, 500)
        .await
        .expect("uidvalidity reset sync");
    assert!(reset_report.uid_validity_reset);
    assert_eq!(reset_report.fetched_messages, 1);
    assert_eq!(reset_report.last_synced_uid, 1);

    let remaining = db
        .with_conn(|c| list_messages(c, &inbox.id, &MessageListFilter::default()))
        .expect("list messages");
    // Only the local draft + the single post-reset message remain.
    assert_eq!(remaining.len(), 2);
    assert!(remaining.iter().any(|m| m.id == "local-draft-1"));
    assert!(remaining.iter().any(|m| m.remote_uid == Some(1)));
    assert_eq!(
        db.with_conn(|c| get_folder(c, &inbox.id))
            .expect("folder")
            .uid_validity,
        Some(9999)
    );
    mock_imap.mailboxes.get_mut("INBOX").unwrap().messages.clear();
    sync_folder_messages(&db, &account_id, &inbox.id, &mut mock_imap, None, 500).await.unwrap();
    let kept = db.with_conn(|c| list_messages(c, &inbox.id, &MessageListFilter::default())).unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].id, "local-draft-1");
}

#[tokio::test]
async fn sync_queue_worker_executes_actions_retries_with_backoff_and_fails_on_limit() {
    let db = Database::open_in_memory().expect("in-memory db");
    let account_id = create_test_account(&db, "worker@company.ru");

    // Create a Drafts folder and a local draft message to confirm SendEmail cleans it up.
    let mut mock_imap = MockImapClient {
        folders: vec![RemoteFolder {
            name: "Drafts".to_owned(),
            remote_name: "Drafts".to_owned(),
            folder_type: FolderType::Drafts,
            delimiter: None,
            selectable: true,
            has_special_use: false,
        }],
        ..Default::default()
    };
    mock_imap.mailboxes.insert(
        "Drafts".to_owned(),
        MockMailbox {
            uid_validity: 1,
            messages: BTreeMap::new(),
        },
    );
    let folders = crate::core::sync::sync_folders(&db, &account_id, &mut mock_imap)
        .await
        .expect("sync drafts folder");
    let drafts_folder_id = folders[0].id.clone();

    db.with_tx(|tx| {
        upsert_message(
            tx,
            &UpsertMessage {
                id: Some("draft-to-send".to_owned()),
                account_id: account_id.clone(),
                folder_id: drafts_folder_id,
                remote_uid: None,
                message_id_header: None,
                in_reply_to: None,
                references_header: None,
                thread_id: None,
                subject: "Исходящее".to_owned(),
                from_addr: "worker@company.ru".to_owned(),
                to_addrs_json: "[]".to_owned(),
                cc_addrs_json: "[]".to_owned(),
                date_ts: 1000,
                snippet: String::new(),
                is_read: true,
                is_flagged: false,
                is_pinned: false,
                snoozed_until_ts: None,
                has_attachments: false,
                raw_size: 20,
                    crypto_scheme: 0,
                    is_signed: false,
                    is_encrypted: false,
                    signature_state: 0,
                    signature_summary: String::new(),
            },
        )?;
        Ok(())
    })
    .expect("create draft");

    let send_item = enqueue_action(
        &db,
        &account_id,
        &SyncAction::SendEmail(Box::new(SendEmailPayload {
            undo_send: false,
            protected_rfc822: None,
            email: OutgoingEmail {
                from: "worker@company.ru".to_owned(),
                to: vec!["client@example.org".to_owned()],
                cc: vec![],
                bcc: vec![],
                reply_to: None,
                in_reply_to: None,
                references: None,
                subject: "Коммерческое предложение".to_owned(),
                text_plain: Some("Добрый день!".to_owned()),
                text_html: None,
                attachments: vec![],
                read_receipt_to: None,
            },
            draft_message_id: Some("draft-to-send".to_owned()),
            sent_folder_remote: Some("Sent".to_owned()),
            protection: None,
        })),
        None,
    )
    .await
    .expect("enqueue send");

    let read_item = enqueue_action(
        &db,
        &account_id,
        &SyncAction::SetRead(SetReadPayload {
            folder_remote: "INBOX".to_owned(),
            remote_uid: 42,
            is_read: true,
        }),
        None,
    )
    .await
    .expect("enqueue set_read");

    let flag_item = enqueue_action(
        &db,
        &account_id,
        &SyncAction::SetFlagged(SetFlaggedPayload {
            folder_remote: "INBOX".to_owned(),
            remote_uid: 42,
            is_flagged: true,
        }),
        None,
    )
    .await
    .expect("enqueue set_flagged");

    let pin_item = enqueue_action(
        &db,
        &account_id,
        &SyncAction::SetPinned(SetPinnedPayload {
            folder_remote: "INBOX".to_owned(),
            remote_uid: 42,
            is_pinned: true,
        }),
        None,
    )
    .await
    .expect("enqueue set_pinned");

    let move_item = enqueue_action(
        &db,
        &account_id,
        &SyncAction::MoveMessage(MoveMessagePayload {
            from_folder_remote: "INBOX".to_owned(),
            to_folder_remote: "Archive".to_owned(),
            remote_uid: 42,
        }),
        None,
    )
    .await
    .expect("enqueue move");

    let del_item = enqueue_action(
        &db,
        &account_id,
        &SyncAction::DeleteMessage(DeleteMessagePayload {
            folder_remote: "Trash".to_owned(),
            remote_uid: 99,
        }),
        None,
    )
    .await
    .expect("enqueue delete");

    // Corrupt item to verify invalid payloads fail immediately without retrying.
    let bad_item = db
        .with_tx(|tx| {
            enqueue_sync_action(
                tx,
                &NewSyncQueueItem {
                    id: None,
                    account_id: account_id.clone(),
                    action_type: "set_read".to_owned(),
                    payload_json: "{not-valid-json".to_owned(),
                    next_retry_at: None,
                    created_at: Some(900),
                },
            )
        })
        .expect("enqueue bad");

    // First run at t=1000: SMTP fails once (transient), IMAP works.
    let mock_smtp = MockSmtpClient::failing(1);
    let backoff = BackoffConfig {
        base_delay_secs: 10,
        max_delay_secs: 60,
        max_retries: 2,
    };

    let run1 = process_account_queue_once(
        &db,
        &account_id,
        &mut mock_imap,
        &mock_smtp, None, QueueProcessOptions { now_ts: 1000, batch_size: 20 }, backoff,
    )
    .await
    .expect("run 1");

    assert_eq!(run1.picked_up, 7);
    assert_eq!(run1.completed, 5); // 5 IMAP actions succeeded
    assert_eq!(run1.rescheduled, 1); // send_email rescheduled with backoff
    assert_eq!(run1.failed, 1); // malformed payload failed immediately

    let send_after_1 = db
        .with_conn(|c| get_sync_item(c, &send_item.id))
        .expect("send item");
    assert_eq!(send_after_1.status, SyncStatus::Pending);
    assert_eq!(send_after_1.retry_count, 1);
    assert_eq!(send_after_1.next_retry_at, Some(1010));
    assert_eq!(
        db.with_conn(|c| get_sync_item(c, &bad_item.id))
            .expect("bad")
            .status,
        SyncStatus::Failed
    );

    // At t=1005 (before backoff expires): nothing should be picked up.
    let run_early = process_account_queue_once(
        &db,
        &account_id,
        &mut mock_imap,
        &mock_smtp, None, QueueProcessOptions { now_ts: 1005, batch_size: 20 }, backoff,
    )
    .await
    .expect("run early");
    assert_eq!(run_early.picked_up, 0);

    // At t=1010: send_email retries and succeeds!
    let run2 = process_account_queue_once(
        &db,
        &account_id,
        &mut mock_imap,
        &mock_smtp, None, QueueProcessOptions { now_ts: 1010, batch_size: 20 }, backoff,
    )
    .await
    .expect("run 2");
    assert_eq!(run2.picked_up, 1);
    assert_eq!(run2.completed, 1);
    assert_eq!(mock_smtp.sent_count(), 1);
    assert_eq!(mock_imap.appends.len(), 1);
    assert_eq!(mock_imap.appends[0].0, "Sent");
    assert_eq!(mock_imap.appends[0].1.as_deref(), Some(r"(\Seen)"));

    // Draft deleted after send, all items marked completed.
    assert!(matches!(
        db.with_conn(|c| get_message_header(c, "draft-to-send")),
        Err(CoreError::NotFound(_))
    ));
    for id in [&send_item.id, &read_item.id, &flag_item.id, &pin_item.id, &move_item.id, &del_item.id] {
        assert_eq!(
            db.with_conn(|c| get_sync_item(c, id)).expect("item").status,
            SyncStatus::Completed
        );
    }

    assert_eq!(mock_imap.flag_updates.len(), 3);
    assert_eq!(mock_imap.moves, vec![("INBOX".to_owned(), 42, "Archive".to_owned())]);
    assert_eq!(mock_imap.deletes, vec![("Trash".to_owned(), 99)]);

    // Persistent failure reaching max_retries = 2 -> Failed.
    let doomed = enqueue_action(
        &db,
        &account_id,
        &SyncAction::DeleteMessage(DeleteMessagePayload {
            folder_remote: "INBOX".to_owned(),
            remote_uid: 777,
        }),
        None,
    )
    .await
    .expect("enqueue doomed");
    mock_imap.fail_next_ops = 5;

    let fail1 = process_account_queue_once(
        &db,
        &account_id,
        &mut mock_imap,
        &mock_smtp, None, QueueProcessOptions { now_ts: 2000, batch_size: 10 }, backoff,
    )
    .await
    .expect("fail 1");
    assert_eq!(fail1.rescheduled, 1);

    let fail2 = process_account_queue_once(
        &db,
        &account_id,
        &mut mock_imap,
        &mock_smtp, None, QueueProcessOptions { now_ts: 2010, batch_size: 10 }, backoff,
    )
    .await
    .expect("fail 2");
    assert_eq!(fail2.failed, 1);
    let doomed_state = db
        .with_conn(|c| get_sync_item(c, &doomed.id))
        .expect("doomed");
    assert_eq!(doomed_state.status, SyncStatus::Failed);
    assert_eq!(doomed_state.retry_count, 2);
    assert!(doomed_state.last_error.is_some());
}

#[tokio::test]
async fn real_async_imap_client_talks_to_local_loopback_imap_server() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind imap");
    let port = listener.local_addr().expect("addr").port();

    let raw_email = concat!(
        "From: Local Server <server@local.test>\r\n",
        "To: User <user@local.test>\r\n",
        "Subject: =?UTF-8?B?0J/RgNC+0LLQtdGA0LrQsCBJTUFQ?=\r\n",
        "Date: Thu, 17 Dec 2026 14:00:00 +0000\r\n",
        "Message-ID: <imap-loopback-1@local.test>\r\n",
        "Content-Type: text/plain; charset=utf-8\r\n",
        "\r\n",
        "Сообщение получено по настоящему протоколу IMAP.\r\n"
    )
    .as_bytes()
    .to_vec();
    let server_email = raw_email.clone();

    let server_handle = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.expect("accept imap");
        let (read_half, mut write_half) = stream.into_split();
        let mut reader = BufReader::new(read_half);

        write_half
            .write_all(b"* OK Local Test IMAP4rev1 Ready\r\n")
            .await
            .expect("greeting");

        let mut line = String::new();
        let mut removed = false;
        loop {
            line.clear();
            let n = reader.read_line(&mut line).await.expect("read line");
            if n == 0 {
                break;
            }
            let trimmed = line.trim_end_matches(['\r', '\n']);
            let mut parts = trimmed.splitn(2, ' ');
            let tag = parts.next().unwrap_or("A0");
            let cmd = parts.next().unwrap_or("");
            let cmd_upper = cmd.to_ascii_uppercase();

            if cmd_upper.starts_with("LOGIN ") {
                write_half
                    .write_all(format!("{tag} OK LOGIN completed\r\n").as_bytes())
                    .await
                    .expect("login ok");
            } else if cmd_upper == "CAPABILITY" {
                write_half
                    .write_all(
                        format!(
                            "* CAPABILITY IMAP4rev1 MOVE UIDPLUS\r\n{tag} OK CAPABILITY completed\r\n"
                        )
                        .as_bytes(),
                    )
                    .await
                    .expect("cap ok");
            } else if cmd_upper == "NOOP" {
                write_half
                    .write_all(format!("{tag} OK NOOP completed\r\n").as_bytes())
                    .await
                    .expect("noop ok");
            } else if cmd_upper.starts_with("LIST ") {
                write_half
                    .write_all(
                        format!(
                            "* LIST (\\HasChildren) \"/\" \"INBOX\"\r\n\
                             * LIST (\\HasNoChildren) \"/\" \"INBOX/&BBAEQARFBDgEMg-\"\r\n\
                             {tag} OK LIST completed\r\n"
                        )
                        .as_bytes(),
                    )
                    .await
                    .expect("list ok");
            } else if cmd_upper.starts_with("SELECT ") {
                let exists = if cmd.contains("INBOX/&BBAEQARFBDgEMg-") { 0 } else { 3 };
                write_half
                    .write_all(
                        format!(
                            "* {exists} EXISTS\r\n\
                             * OK [UIDVALIDITY 777] UIDs valid\r\n\
                             * OK [UIDNEXT 43] Predicted next UID\r\n\
                             {tag} OK [READ-WRITE] SELECT completed\r\n"
                        )
                        .as_bytes(),
                    )
                    .await
                    .expect("select ok");
            } else if cmd_upper.starts_with("UID SEARCH") {
                assert!(cmd_upper.contains("UNDELETED"));
                let live = if removed { "" } else { " 39 40 42" };
                write_half
                    .write_all(format!("* SEARCH{live}\r\n{tag} OK SEARCH completed\r\n").as_bytes())
                    .await
                    .expect("search ok");
            } else if cmd_upper == "UID FETCH 42 (UID FLAGS)" {
                write_half.write_all(format!(
                    "* 3 FETCH (UID 42 FLAGS (\\Seen \\Flagged))\r\n{tag} OK FETCH completed\r\n"
                ).as_bytes()).await.expect("flag update from a second client");
                removed = true;
            } else if cmd_upper.starts_with("UID FETCH") {
                let header = format!(
                    "* 1 FETCH (UID 42 FLAGS (\\Flagged) RFC822.SIZE {} BODY[] {{{}}}\r\n",
                    server_email.len(),
                    server_email.len()
                );
                write_half.write_all(header.as_bytes()).await.expect("fetch hdr");
                write_half.write_all(&server_email).await.expect("fetch body");
                write_half
                    .write_all(format!(")\r\n{tag} OK FETCH completed\r\n").as_bytes())
                    .await
                    .expect("fetch end");
            } else if cmd_upper.starts_with("APPEND ") {
                assert!(cmd.starts_with("APPEND \"Sent\" (\\Seen) {"), "{cmd}");
                let len: usize = cmd.rsplit_once('{').expect("literal").1.trim_end_matches('}').parse().expect("size");
                write_half.write_all(b"+ Ready for literal\r\n").await.expect("continue");
                let mut literal = vec![0; len + 2];
                reader.read_exact(&mut literal).await.expect("literal");
                assert!(literal.ends_with(b"\r\n"));
                assert!(String::from_utf8_lossy(&literal).contains("Subject: Test APPEND"));
                write_half.write_all(format!("{tag} OK APPEND completed\r\n").as_bytes()).await.expect("filed");
            } else if cmd_upper.starts_with("UID STORE") {
                write_half
                    .write_all(format!("{tag} OK STORE completed\r\n").as_bytes())
                    .await
                    .expect("store ok");
            } else if cmd_upper == "LOGOUT" {
                write_half
                    .write_all(format!("* BYE Logging out\r\n{tag} OK LOGOUT completed\r\n").as_bytes())
                    .await
                    .expect("logout ok");
                break;
            } else {
                write_half
                    .write_all(format!("{tag} OK\r\n").as_bytes())
                    .await
                    .expect("generic ok");
            }
        }
    });

    let cfg = ImapConfig::with_password("127.0.0.1", port, ImapSecurity::Plain, "user", "secret");
    let mut client = AsyncImapClient::connect(&cfg).await.expect("connect imap");
    client.test_connection().await.expect("noop");

    let db = Database::open_in_memory().expect("db");
    let account_id = create_test_account(&db, "user@local.test");

    let report = sync_account(&db, &account_id, &mut client, None, 1)
        .await
        .expect("sync over real imap");
    assert_eq!(report.synced_folders, 2);
    assert_eq!(report.total_fetched_messages, 1);
    let folders = db.with_conn(|c| list_folders(c, &account_id)).expect("folders");
    assert!(folders.iter().any(|f| f.name == "Архив" && f.remote_name == "INBOX/&BBAEQARFBDgEMg-"));

    // Initial sync keeps the newest UID. Incremental sync must not advance past 40.
    for (after, expected) in [(0, 42), (39, 40), (40, 42)] {
        let uids = client.list_uids_after("INBOX", after, 1).await.expect("UID page");
        assert_eq!(uids, [expected]);
    }

    let inbox = folders.iter().find(|f| f.remote_name == "INBOX").unwrap();
    let cached = || db.with_conn(|c| list_messages(c, &inbox.id, &MessageListFilter::default())).unwrap();
    assert!(!cached()[0].is_read);
    sync_folder_messages(&db, &account_id, &inbox.id, &mut client, None, 1).await.unwrap();
    assert!(cached()[0].is_read);
    let hits = db.with_conn(|c| search_messages(c, &SearchFilter {
        query: "протоколу".to_owned(), ..Default::default()
    })).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].message.subject, "Проверка IMAP");
    assert!(hits[0].message.is_flagged);
    // Messages marked \Deleted can still be counted by SELECT until EXPUNGE.
    sync_folder_messages(&db, &account_id, &inbox.id, &mut client, None, 1).await.unwrap();
    assert!(cached().is_empty());

    let delivery = enqueue_action(&db, &account_id, &sample_send(), None).await.expect("enqueue");
    let smtp = MockSmtpClient::default();
    let sent = process_account_queue_once(&db, &account_id, &mut client, &smtp, None, QueueProcessOptions { now_ts: 123, batch_size: 10 }, BackoffConfig::default())
        .await.expect("append to sent");
    assert_eq!(sent.completed, 1);
    assert_eq!(db.with_conn(|c| get_sync_item(c, &delivery.id)).expect("sent").status, SyncStatus::Completed);
    client
        .set_flags("INBOX", 42, Some(true), None, None)
        .await
        .expect("set flags");
    client.logout().await.expect("logout");
    server_handle.await.expect("server task");

    let hits = db
        .with_conn(|c| {
            search_messages(
                c,
                &SearchFilter {
                    query: "протоколу".to_owned(),
                    ..Default::default()
                },
            )
        })
        .expect("fts search");
    assert!(hits.is_empty());
}

#[tokio::test]
async fn real_lettre_smtp_client_sends_to_local_loopback_smtp_server() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind smtp");
    let port = listener.local_addr().expect("addr").port();
    let captured_data = Arc::new(Mutex::new(String::new()));
    let server_capture = Arc::clone(&captured_data);

    let server_handle = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.expect("accept smtp");
        let (read_half, mut write_half) = stream.into_split();
        let mut reader = BufReader::new(read_half);

        write_half
            .write_all(b"220 localhost ESMTP Ready\r\n")
            .await
            .expect("banner");

        let mut line = String::new();
        let mut in_data = false;
        let mut body_buf = String::new();
        let mut recipients = Vec::new();

        loop {
            line.clear();
            let n = reader.read_line(&mut line).await.expect("read smtp line");
            if n == 0 {
                break;
            }
            if in_data {
                if line == ".\r\n" || line == ".\n" {
                    in_data = false;
                    *server_capture.lock().expect("lock") = body_buf.clone();
                    write_half
                        .write_all(b"250 2.0.0 Message accepted\r\n")
                        .await
                        .expect("data ok");
                } else {
                    body_buf.push_str(&line);
                }
                continue;
            }

            let upper = line.trim().to_ascii_uppercase();
            if upper.starts_with("EHLO") || upper.starts_with("HELO") {
                write_half
                    .write_all(b"250-localhost\r\n250 8BITMIME\r\n")
                    .await
                    .expect("ehlo ok");
            } else if upper.starts_with("MAIL FROM:") || upper.starts_with("RCPT TO:") || upper == "NOOP" {
                if upper.starts_with("RCPT TO:") {
                    recipients.push(upper);
                }
                write_half.write_all(b"250 OK\r\n").await.expect("ok");
            } else if upper == "DATA" {
                assert_eq!(recipients.len(), 4);
                for name in ["RECEIVER", "SECOND", "COPY", "TEAM"] {
                    assert!(recipients.iter().any(|r| r.contains(&format!("<{name}@LOCAL.TEST>"))));
                }
                in_data = true;
                write_half
                    .write_all(b"354 End data with <CR><LF>.<CR><LF>\r\n")
                    .await
                    .expect("354");
            } else if upper == "QUIT" {
                write_half.write_all(b"221 Bye\r\n").await.expect("bye");
                break;
            } else {
                write_half.write_all(b"250 OK\r\n").await.expect("ok");
            }
        }
    });

    let smtp = LettreSmtpClient::new(&SmtpConfig {
        host: "127.0.0.1".to_owned(),
        port,
        security: SmtpSecurity::Plain,
        username: None,
        password: None,
        use_xoauth2: false,
        timeout_secs: 10,
    })
    .expect("smtp client");

    let db = Database::open_in_memory().expect("db");
    let account_id = create_test_account(&db, "sender@local.test");
    let item = enqueue_action(
        &db,
        &account_id,
        &SyncAction::SendEmail(Box::new(SendEmailPayload {
            undo_send: false,
            protected_rfc822: None,
            email: OutgoingEmail {
                from: "Sender <sender@local.test>".to_owned(),
                to: vec!["Receiver <receiver@local.test>".to_owned(), "second@local.test".into()],
                cc: vec!["copy@local.test".into(), "team@local.test".into()],
                bcc: vec![],
                reply_to: None,
                in_reply_to: None,
                references: None,
                subject: "SMTP Loopback Test".to_owned(),
                text_plain: Some("Привет через настоящий lettre SMTP!".to_owned()),
                text_html: None,
                attachments: vec![],
                read_receipt_to: None,
            },
            draft_message_id: None,
            sent_folder_remote: None,
            protection: None,
        })),
        None,
    )
    .await
    .expect("enqueue smtp send");

    let mut mock_imap = MockImapClient::default();
    let report = process_account_queue_once(
        &db,
        &account_id,
        &mut mock_imap,
        &smtp,
        None,
        QueueProcessOptions { now_ts: 1_700_000_000, batch_size: 10 },
        BackoffConfig::default(),
    )
    .await
    .expect("queue run");

    assert_eq!(report.completed, 1);
    assert_eq!(
        db.with_conn(|c| get_sync_item(c, &item.id))
            .expect("item")
            .status,
        SyncStatus::Completed
    );

    // Gracefully shut down pooled SMTP connections before awaiting server exit.
    smtp.shutdown().await;
    drop(smtp);
    server_handle.await.expect("smtp server task");

    let received_raw = captured_data.lock().expect("lock").clone();
    assert!(received_raw.contains("Subject: SMTP Loopback Test"));
    let reparsed = parse_eml(received_raw.as_bytes()).expect("reparse smtp payload");
    assert_eq!(
        reparsed.text_plain.as_deref().map(str::trim),
        Some("Привет через настоящий lettre SMTP!")
    );
}

#[tokio::test]
async fn real_async_imap_client_handles_idle_push_and_graceful_shutdown() {
    use std::time::Duration;
    use tokio::sync::watch;

    use crate::core::imap::IdleOutcome;

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind idle");
    let port = listener.local_addr().expect("addr").port();

    let server_handle = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.expect("accept idle");
        let (r, mut w) = stream.into_split();
        let mut reader = BufReader::new(r);
        w.write_all(b"* OK IDLE Ready\r\n").await.expect("greet");

        let mut line = String::new();
        let mut idle_tag: Option<String> = None;

        loop {
            line.clear();
            if reader.read_line(&mut line).await.expect("read") == 0 {
                break;
            }
            let trimmed = line.trim_end_matches(['\r', '\n']);
            if trimmed.eq_ignore_ascii_case("DONE") {
                if let Some(tag) = idle_tag.take() {
                    w.write_all(format!("{tag} OK IDLE terminated\r\n").as_bytes())
                        .await
                        .expect("idle done");
                }
                continue;
            }

            let mut parts = trimmed.splitn(2, ' ');
            let tag = parts.next().unwrap_or("A0").to_owned();
            let cmd = parts.next().unwrap_or("").to_ascii_uppercase();

            if cmd == "CAPABILITY" {
                w.write_all(
                    format!("* CAPABILITY IMAP4rev1 IDLE MOVE\r\n{tag} OK CAPABILITY\r\n")
                        .as_bytes(),
                )
                .await
                .expect("cap");
            } else if cmd.starts_with("SELECT ") {
                w.write_all(
                    format!("* 1 EXISTS\r\n* OK [UIDVALIDITY 1]\r\n{tag} OK SELECT\r\n")
                        .as_bytes(),
                )
                .await
                .expect("select");
            } else if cmd == "IDLE" {
                idle_tag = Some(tag);
                w.write_all(b"+ idling\r\n").await.expect("continue");
                // Push unilateral EXISTS update to wake the idling client immediately!
                w.write_all(b"* 2 EXISTS\r\n").await.expect("exists push");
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

    let cfg = ImapConfig::with_password("127.0.0.1", port, ImapSecurity::Plain, "u", "p");
    let mut client = AsyncImapClient::connect(&cfg).await.expect("connect");
    assert!(client.supports_idle());

    let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
    let outcome = client
        .idle_once("INBOX", Duration::from_secs(5), &mut shutdown_rx)
        .await
        .expect("idle_once");
    assert_eq!(outcome, IdleOutcome::NewData);

    // Signaling shutdown before IDLE returns Interrupted immediately.
    let _ = shutdown_tx.send(true);
    let stopped = client
        .idle_once("INBOX", Duration::from_secs(5), &mut shutdown_rx)
        .await
        .expect("idle interrupted");
    assert_eq!(stopped, IdleOutcome::Interrupted);

    client.logout().await.expect("logout");
    server_handle.await.expect("server task");
}

#[tokio::test]
async fn background_maintenance_tick_wakes_snoozed_detects_queue_and_reports_unread() {
    use tempfile::TempDir;

    use crate::core::db::folders::upsert_folder;
    use crate::core::db::models::NewFolder;
    use crate::core::events::{
        DesktopNotificationEvent, NewMessagesEvent, QueueUpdatedEvent, SyncErrorEvent,
        SyncEventSink, SyncProgressEvent,
    };
    use crate::core::secrets::InMemorySecretStore;
    use crate::core::service::MailService;
    use crate::core::sync::background::run_maintenance_tick;

    #[derive(Default)]
    struct TickSink {
        unread_events: Mutex<Vec<i64>>,
        woken_events: Mutex<Vec<NewMessagesEvent>>,
    }

    impl SyncEventSink for TickSink {
        fn emit_sync_progress(&self, _: SyncProgressEvent) {}
        fn emit_new_messages(&self, ev: NewMessagesEvent) {
            self.woken_events.lock().expect("lock").push(ev);
        }
        fn emit_queue_updated(&self, _: QueueUpdatedEvent) {}
        fn emit_sync_error(&self, _: SyncErrorEvent) {}
        fn emit_desktop_notification(&self, _: DesktopNotificationEvent) {}
        fn emit_total_unread_changed(&self, total: i64) {
            self.unread_events.lock().expect("lock").push(total);
        }
    }

    let tmp = TempDir::new().expect("tmp");
    let db = Database::open_in_memory().expect("db");
    let acc_id = create_test_account(&db, "bg@company.ru");

    db.with_tx(|tx| {
        let inbox = upsert_folder(
            tx,
            &NewFolder {
                id: None,
                account_id: acc_id.clone(),
                name: "Inbox".to_owned(),
                remote_name: "INBOX".to_owned(),
                folder_type: FolderType::Inbox,
                unread_count: 0,
                uid_validity: Some(1),
                last_synced_uid: 0,
            },
        )?;
        upsert_message(
            tx,
            &UpsertMessage {
                id: Some("snoozed-1".to_owned()),
                account_id: acc_id.clone(),
                folder_id: inbox.id,
                remote_uid: Some(10),
                message_id_header: None,
                in_reply_to: None,
                references_header: None,
                thread_id: None,
                subject: "Напомнить позже".to_owned(),
                from_addr: "boss@company.ru".to_owned(),
                to_addrs_json: "[]".to_owned(),
                cc_addrs_json: "[]".to_owned(),
                date_ts: 1000,
                snippet: "Пора ответить".to_owned(),
                is_read: false,
                is_flagged: false,
                is_pinned: false,
                snoozed_until_ts: Some(1500),
                has_attachments: false,
                raw_size: 100,
                    crypto_scheme: 0,
                    is_signed: false,
                    is_encrypted: false,
                    signature_state: 0,
                    signature_summary: String::new(),
            },
        )?;
        Ok(())
    })
    .expect("seed snoozed");

    enqueue_action(
        &db,
        &acc_id,
        &SyncAction::SetRead(SetReadPayload {
            folder_remote: "INBOX".to_owned(),
            remote_uid: 10,
            is_read: true,
        }),
        None,
    )
    .await
    .expect("enqueue");

    let service = MailService::new(
        db,
        Arc::new(InMemorySecretStore::new()),
        tmp.path().to_path_buf(),
    );
    let sink = TickSink::default();

    let tick = run_maintenance_tick(&service, &sink, 2000)
        .await
        .expect("maintenance tick");
    assert_eq!(tick.unsnoozed_messages, 1);
    assert_eq!(tick.accounts_with_ready_queue, vec![acc_id]);
    assert_eq!(tick.total_unread, 1);
    assert_eq!(*sink.unread_events.lock().expect("lock"), vec![1]);
    assert_eq!(sink.woken_events.lock().expect("lock").len(), 1);
}

#[test]
fn spawn_background_workers_on_works_from_non_tokio_thread() {
    use tempfile::TempDir;

    use crate::core::events::NoopEventSink;
    use crate::core::secrets::InMemorySecretStore;
    use crate::core::service::MailService;
    use crate::core::sync::background::{BackgroundWorkerConfig, spawn_background_workers_on};

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("build runtime");

    let tmp = TempDir::new().expect("tmp");
    let db = Database::open_in_memory().expect("db");
    let service = Arc::new(MailService::new(
        db,
        Arc::new(InMemorySecretStore::new()),
        tmp.path().to_path_buf(),
    ));
    let sink = Arc::new(NoopEventSink);

    // Must not panic even when called outside `rt.enter()` (just like Tauri's synchronous setup thread).
    let handle = spawn_background_workers_on(
        rt.handle(),
        service,
        sink,
        BackgroundWorkerConfig::default(),
    );
    handle.shutdown();
}

#[tokio::test]
async fn sent_folder_ranking_and_live_queue_resolution_prefer_outlook_sent() {
    use crate::core::db::folders::{set_folder_special_use, upsert_folder};
    use crate::core::db::models::NewFolder;

    let ranked = rank_sent_candidates(vec![
        SentFolderCandidate {
            remote_name: "Archive/Sent".to_owned(),
            is_special_use: true,
            msg_count: 50,
            last_synced_uid: 100,
            is_primary_scope: false,
            name_tier: 1,
        },
        SentFolderCandidate {
            remote_name: "Sent".to_owned(),
            is_special_use: true,
            msg_count: 0,
            last_synced_uid: 0,
            is_primary_scope: true,
            name_tier: 1,
        },
        SentFolderCandidate {
            remote_name: "Отправленные элементы".to_owned(),
            is_special_use: false,
            msg_count: 5,
            last_synced_uid: 5,
            is_primary_scope: true,
            name_tier: 3,
        },
    ]);
    assert_eq!(ranked[0], "Отправленные элементы");
    assert_eq!(ranked[1], "Sent");
    assert_eq!(ranked[2], "Archive/Sent");

    let db = Database::open_in_memory().expect("in-memory db");
    let account_id = create_test_account(&db, "outlook@company.ru");

    db.with_tx(|tx| {
        let sent_ascii = upsert_folder(
            tx,
            &NewFolder {
                id: None,
                account_id: account_id.clone(),
                name: "Sent".to_owned(),
                remote_name: "Sent".to_owned(),
                folder_type: FolderType::Sent,
                unread_count: 0,
                uid_validity: None,
                last_synced_uid: 0,
            },
        )?;
        set_folder_special_use(tx, &sent_ascii.id, false)?;
        let _outlook_sent = upsert_folder(
            tx,
            &NewFolder {
                id: None,
                account_id: account_id.clone(),
                name: "Отправленные".to_owned(),
                remote_name: "&BB4EQgQ,BEAEMAQyBDsENQQ9BD0ESwQ1-".to_owned(),
                folder_type: FolderType::Sent,
                unread_count: 0,
                uid_validity: None,
                last_synced_uid: 0,
            },
        )?;
        let _archive_sent = upsert_folder(
            tx,
            &NewFolder {
                id: None,
                account_id: account_id.clone(),
                name: "Sent".to_owned(),
                remote_name: "Archive/Sent".to_owned(),
                folder_type: FolderType::Sent,
                unread_count: 0,
                uid_validity: None,
                last_synced_uid: 100,
            },
        )?;
        let resolved = resolve_sent_folder_remote(tx, &account_id)?;
        assert_eq!(
            resolved.as_deref(),
            Some("&BB4EQgQ,BEAEMAQyBDsENQQ9BD0ESwQ1-")
        );
        Ok(())
    })
    .expect("resolve sent folder from sqlite");

    let send_without_hint = SyncAction::SendEmail(Box::new(SendEmailPayload {
        undo_send: false,
        protected_rfc822: None,
        email: OutgoingEmail {
            from: "outlook@company.ru".to_owned(),
            to: vec!["peer@company.ru".to_owned()],
            cc: vec![],
            bcc: vec![],
            reply_to: None,
            in_reply_to: None,
            references: None,
            subject: "Проверка Отправленных".to_owned(),
            text_plain: Some("Тест".to_owned()),
            text_html: None,
            attachments: vec![],
            read_receipt_to: None,
        },
        draft_message_id: None,
        sent_folder_remote: None,
        protection: None,
    }));
    enqueue_action(&db, &account_id, &send_without_hint, None)
        .await
        .expect("enqueue send without hint");

    let mut mock_imap = MockImapClient {
        folders: vec![
            RemoteFolder {
                name: "Sent".to_owned(),
                remote_name: "Sent".to_owned(),
                folder_type: FolderType::Sent,
                delimiter: Some("/".to_owned()),
                selectable: true,
                has_special_use: false,
            },
            RemoteFolder {
                name: "Отправленные".to_owned(),
                remote_name: "&BB4EQgQ,BEAEMAQyBDsENQQ9BD0ESwQ1-".to_owned(),
                folder_type: FolderType::Sent,
                delimiter: Some("/".to_owned()),
                selectable: true,
                has_special_use: false,
            },
            RemoteFolder {
                name: "Sent".to_owned(),
                remote_name: "Archive/Sent".to_owned(),
                folder_type: FolderType::Sent,
                delimiter: Some("/".to_owned()),
                selectable: true,
                has_special_use: false,
            },
        ],
        ..Default::default()
    };
    let mock_smtp = MockSmtpClient::default();

    let report = process_account_queue_once(
        &db,
        &account_id,
        &mut mock_imap,
        &mock_smtp,
        None,
        QueueProcessOptions {
            now_ts: 1000,
            batch_size: 10,
        },
        BackoffConfig::default(),
    )
    .await
    .expect("process queue");
    assert_eq!(report.completed, 1);
    assert_eq!(mock_smtp.sent_count(), 1);
    assert_eq!(mock_imap.appends.len(), 1);
    assert_eq!(
        mock_imap.appends[0].0,
        "&BB4EQgQ,BEAEMAQyBDsENQQ9BD0ESwQ1-"
    );
}

#[tokio::test]
async fn draft_sync_appends_to_outlook_drafts_reconciles_updates_and_deletes_on_send() {
    use tempfile::TempDir;

    use crate::core::db::folders::upsert_folder;
    use crate::core::db::messages::reconcile_synced_draft;
    use crate::core::db::models::NewFolder;
    use crate::core::export::build_draft_eml_bytes;
    use crate::core::secrets::InMemorySecretStore;
    use crate::core::service::{MailService, SaveDraftRequest};

    let tmp = TempDir::new().expect("tempdir");
    let db = Database::open_in_memory().expect("in-memory db");
    let account_id = create_test_account(&db, "draftuser@company.ru");

    let (outlook_drafts_id, _) = db
        .with_tx(|tx| {
            let ascii_drafts = upsert_folder(
                tx,
                &NewFolder {
                    id: None,
                    account_id: account_id.clone(),
                    name: "Drafts".to_owned(),
                    remote_name: "Drafts".to_owned(),
                    folder_type: FolderType::Drafts,
                    unread_count: 0,
                    uid_validity: None,
                    last_synced_uid: 0,
                },
            )?;
            let ru_drafts = upsert_folder(
                tx,
                &NewFolder {
                    id: None,
                    account_id: account_id.clone(),
                    name: "Черновики".to_owned(),
                    remote_name: "&BCcENQRABD0EPgQyBDgEOgQ4-".to_owned(),
                    folder_type: FolderType::Drafts,
                    unread_count: 0,
                    uid_validity: None,
                    last_synced_uid: 0,
                },
            )?;
            Ok((ru_drafts.id, ascii_drafts.id))
        })
        .expect("seed drafts folders");

    let service = MailService::new(
        db.clone(),
        Arc::new(InMemorySecretStore::new()),
        tmp.path().to_path_buf(),
    );

    // 1. Save draft with no recipients -> stripped placeholder To header, queued as sync_draft.
    let v1 = service
        .save_draft(SaveDraftRequest {
            protection: None,
            account_id: account_id.clone(),
            draft_id: None,
            to: vec![],
            cc: vec![],
            in_reply_to: None,
            references: None,
            subject: "Черновик v1".to_owned(),
            text_plain: Some("Текст 1".to_owned()),
            text_html: Some("<p>Текст 1</p>".to_owned()),
        })
        .await
        .expect("save draft v1");
    assert_eq!(v1.header.folder_id, outlook_drafts_id);
    assert!(v1.header.message_id_header.as_deref().is_some_and(|s| s.starts_with("<draft-")));

    let raw_v1 = build_draft_eml_bytes(&v1).expect("build draft eml");
    let raw_v1_str = String::from_utf8_lossy(&raw_v1);
    assert!(
        !raw_v1_str.to_ascii_lowercase().contains("undisclosed@local.invalid"),
        "placeholder To header must be stripped for recipientless draft: {raw_v1_str}"
    );

    // 2. Saving v2 while v1 is still pending supersedes v1 so only one APPEND happens.
    let v2 = service
        .save_draft(SaveDraftRequest {
            protection: None,
            account_id: account_id.clone(),
            draft_id: Some(v1.header.id.clone()),
            to: vec!["peer@company.ru".to_owned()],
            cc: vec![],
            in_reply_to: None,
            references: None,
            subject: "Черновик v2".to_owned(),
            text_plain: Some("Текст 2".to_owned()),
            text_html: Some("<p>Текст 2</p>".to_owned()),
        })
        .await
        .expect("save draft v2");
    assert_eq!(v2.header.id, v1.header.id);

    let mut mock_imap = MockImapClient {
        folders: vec![
            RemoteFolder {
                name: "Drafts".to_owned(),
                remote_name: "Drafts".to_owned(),
                folder_type: FolderType::Drafts,
                delimiter: Some("/".to_owned()),
                selectable: true,
                has_special_use: false,
            },
            RemoteFolder {
                name: "Черновики".to_owned(),
                remote_name: "&BCcENQRABD0EPgQyBDgEOgQ4-".to_owned(),
                folder_type: FolderType::Drafts,
                delimiter: Some("/".to_owned()),
                selectable: true,
                has_special_use: false,
            },
        ],
        ..Default::default()
    };
    let mock_smtp = MockSmtpClient::default();

    let run1 = process_account_queue_once(
        &db,
        &account_id,
        &mut mock_imap,
        &mock_smtp,
        None,
        QueueProcessOptions {
            now_ts: 1000,
            batch_size: 10,
        },
        BackoffConfig::default(),
    )
    .await
    .expect("upload draft v2");
    assert_eq!(run1.completed, 1);
    assert_eq!(mock_imap.appends.len(), 1);
    assert_eq!(mock_imap.appends[0].0, "&BCcENQRABD0EPgQyBDgEOgQ4-");
    assert_eq!(mock_imap.appends[0].1.as_deref(), Some(r"(\Draft \Seen)"));
    assert!(
        String::from_utf8_lossy(&mock_imap.appends[0].2).contains("peer@company.ru"),
        "uploaded draft must include recipient"
    );

    // 3. Reconcile synced server UID 77 onto local row without creating a duplicate.
    let v2_msg_id = v2.header.message_id_header.clone();
    let reconciled = db
        .with_tx(|tx| {
            let mut synced_hdr = UpsertMessage {
                id: None,
                account_id: account_id.clone(),
                folder_id: outlook_drafts_id.clone(),
                remote_uid: Some(77),
                message_id_header: v2_msg_id,
                in_reply_to: None,
                references_header: None,
                thread_id: None,
                subject: "Черновик v2".to_owned(),
                from_addr: "draftuser@company.ru".to_owned(),
                to_addrs_json: "[]".to_owned(),
                cc_addrs_json: "[]".to_owned(),
                date_ts: 1000,
                snippet: "Текст 2".to_owned(),
                is_read: true,
                is_flagged: false,
                is_pinned: false,
                snoozed_until_ts: None,
                has_attachments: false,
                raw_size: 10,
                crypto_scheme: 0,
                is_signed: false,
                is_encrypted: false,
                signature_state: 0,
                signature_summary: String::new(),
            };
            let ok = reconcile_synced_draft(tx, &synced_hdr)?;
            synced_hdr.remote_uid = Some(78);
            let dup = reconcile_synced_draft(tx, &synced_hdr)?;
            Ok((ok, dup))
        })
        .expect("reconcile draft");
    assert!(reconciled.0);
    assert!(!reconciled.1);

    // 4. Updating a synced draft deletes old UID 77 on IMAP and uploads v3.
    let v3 = service
        .save_draft(SaveDraftRequest {
            protection: None,
            account_id: account_id.clone(),
            draft_id: Some(v2.header.id.clone()),
            to: vec!["peer@company.ru".to_owned()],
            cc: vec![],
            in_reply_to: None,
            references: None,
            subject: "Черновик v3".to_owned(),
            text_plain: Some("Текст 3".to_owned()),
            text_html: Some("<p>Текст 3</p>".to_owned()),
        })
        .await
        .expect("save draft v3");
    assert_eq!(v3.header.remote_uid, None);

    let run2 = process_account_queue_once(
        &db,
        &account_id,
        &mut mock_imap,
        &mock_smtp,
        None,
        QueueProcessOptions {
            now_ts: 1001,
            batch_size: 10,
        },
        BackoffConfig::default(),
    )
    .await
    .expect("replace draft v2 with v3");
    assert_eq!(run2.completed, 2);
    assert_eq!(
        mock_imap.deletes,
        vec![("&BCcENQRABD0EPgQyBDgEOgQ4-".to_owned(), 77)]
    );
    assert_eq!(mock_imap.appends.len(), 2);

    // 5. Sending a synced draft deletes its server UID 88 as well.
    db.with_tx(|tx| {
        tx.execute(
            "UPDATE messages SET remote_uid = 88 WHERE id = ?1",
            rusqlite::params![&v3.header.id],
        )?;
        Ok(())
    })
    .expect("set uid 88");

    enqueue_action(
        &db,
        &account_id,
        &SyncAction::SendEmail(Box::new(SendEmailPayload {
            undo_send: false,
            protected_rfc822: None,
            email: OutgoingEmail {
                from: "draftuser@company.ru".to_owned(),
                to: vec!["peer@company.ru".to_owned()],
                cc: vec![],
                bcc: vec![],
                reply_to: None,
                in_reply_to: None,
                references: None,
                subject: "Черновик v3".to_owned(),
                text_plain: Some("Текст 3".to_owned()),
                text_html: None,
                attachments: vec![],
                read_receipt_to: None,
            },
            draft_message_id: Some(v3.header.id.clone()),
            sent_folder_remote: None,
            protection: None,
        })),
        None,
    )
    .await
    .expect("enqueue send draft");

    let run3 = process_account_queue_once(
        &db,
        &account_id,
        &mut mock_imap,
        &mock_smtp,
        None,
        QueueProcessOptions {
            now_ts: 1002,
            batch_size: 10,
        },
        BackoffConfig::default(),
    )
    .await
    .expect("send draft");
    assert_eq!(run3.completed, 1);
    assert_eq!(
        mock_imap.deletes,
        vec![
            ("&BCcENQRABD0EPgQyBDgEOgQ4-".to_owned(), 77),
            ("&BCcENQRABD0EPgQyBDgEOgQ4-".to_owned(), 88),
        ]
    );
}

#[tokio::test]
async fn missing_crypto_provider_blocks_smtp() {
    use crate::core::crypto::{ProtectionOptions, PgpOptions};
    let db = Database::open_in_memory().unwrap();
    let account = create_test_account(&db, "sender@example.org");
    let smtp = MockSmtpClient::default();
    let mut imap = MockImapClient::default();
    let mut action = sample_send();
    if let SyncAction::SendEmail(payload) = &mut action {
        payload.protection = Some(ProtectionOptions::Pgp(PgpOptions {
            sign: true, encrypt: true, ..Default::default()
        }));
    }
    enqueue_action(&db, &account, &action, None).await.unwrap();
    let report = process_account_queue_once(
        &db, &account, &mut imap, &smtp, None,
        QueueProcessOptions { now_ts: 123, batch_size: 10 }, BackoffConfig::default(),
    ).await.unwrap();
    assert_eq!(report.picked_up, 1);
    assert_eq!(report.completed, 0);
    assert_eq!(smtp.sent_count(), 0);
}

#[tokio::test]
async fn encrypted_draft_keeps_options_and_never_queues_plaintext_append() {
    use crate::core::crypto::{ProtectionOptions, SmimeOptions};
    use crate::core::secrets::InMemorySecretStore;
    use crate::core::service::{MailService, SaveDraftRequest};
    let db = Database::open_in_memory().unwrap();
    let account_id = create_test_account(&db, "sender@example.org");
    let tmp = tempfile::tempdir().unwrap();
    let service = MailService::new(db.clone(), Arc::new(InMemorySecretStore::new()), tmp.path().to_path_buf());
    let protection = Some(ProtectionOptions::Smime(SmimeOptions {
        sign: true, encrypt: true, ..Default::default()
    }));
    let draft = service.save_draft(SaveDraftRequest {
        account_id, protection: protection.clone(), draft_id: None, to: vec![], cc: vec![],
        in_reply_to: None, references: None, subject: "Local".into(),
        text_plain: Some("Secret".into()), text_html: None,
    }).await.unwrap();
    let saved = service.get_message_detail(&draft.header.id).await.unwrap();
    assert_eq!(saved.draft_protection, protection);
    let queued: i64 = db.with_conn(|conn| Ok(conn.query_row(
        "SELECT COUNT(*) FROM sync_queue WHERE action_type = ?1", ["sync_draft"], |r| r.get(0),
    )?)).unwrap();
    assert_eq!(queued, 0);
    service.discard_draft(draft.header.account_id.clone(), draft.header.id.clone()).await.unwrap();
    assert!(matches!(service.get_message_detail(&draft.header.id).await, Err(CoreError::NotFound(_))));
}

#[tokio::test]
async fn discard_draft_cancels_pending_upload_and_removes_early_or_late_imap_copy() {
    use crate::core::secrets::InMemorySecretStore;
    use crate::core::service::{MailService, SaveDraftRequest};

    for (uploaded, synced, edited) in [
        (false, false, false),
        (true, false, false),
        (true, false, true),
        (true, true, false),
    ] {
        let db = Database::open_in_memory().unwrap();
        let account_id = create_test_account(&db, "sender@example.org");
        let tmp = tempfile::tempdir().unwrap();
        let service = MailService::new(
            db.clone(), Arc::new(InMemorySecretStore::new()), tmp.path().to_path_buf(),
        );
        let draft = service.save_draft(SaveDraftRequest {
            account_id: account_id.clone(), protection: None, draft_id: None,
            to: vec!["peer@example.org".into()], cc: vec![], in_reply_to: None,
            references: None, subject: "Draft".into(), text_plain: Some("Body".into()), text_html: None,
        }).await.unwrap().header;
        let mut imap = MockImapClient::default();
        let smtp = MockSmtpClient::default();
        let options = || QueueProcessOptions { now_ts: 1000, batch_size: 10 };
        assert!(matches!(
            service.discard_draft("other".into(), draft.id.clone()).await,
            Err(CoreError::InvalidInput(_))
        ));
        if uploaded {
            process_account_queue_once(
                &db, &account_id, &mut imap, &smtp, None, options(), BackoffConfig::default(),
            ).await.unwrap();
            let raw = imap.appends[0].2.clone();
            imap.mailboxes.insert("Drafts".into(), MockMailbox {
                uid_validity: 1,
                messages: BTreeMap::from([(42, RemoteMessage {
                    uid: 42, is_read: true, is_flagged: false, is_pinned: false,
                    internal_date_ts: None, raw_size: raw.len() as i64, raw_rfc822: raw,
                })]),
            });
        }
        if synced {
            sync_folder_messages(&db, &account_id, &draft.folder_id, &mut imap, None, 100).await.unwrap();
            assert_eq!(service.get_message_detail(&draft.id).await.unwrap().header.remote_uid, Some(42));
        }
        if edited {
            service.save_draft(SaveDraftRequest {
                account_id: account_id.clone(), protection: None, draft_id: Some(draft.id.clone()),
                to: vec!["peer@example.org".into()], cc: vec![], in_reply_to: None,
                references: None, subject: "Edited".into(), text_plain: Some("New".into()), text_html: None,
            }).await.unwrap();
        }
        service.discard_draft(account_id.clone(), draft.id.clone()).await.unwrap();
        if uploaded {
            // Cover both late APPEND discovery and history backfill before DELETE runs.
            sync_folder_messages(&db, &account_id, &draft.folder_id, &mut imap, None, 100).await.unwrap();
        }
        process_account_queue_once(
            &db, &account_id, &mut imap, &smtp, None, options(), BackoffConfig::default(),
        ).await.unwrap();
        assert_eq!(imap.appends.len(), usize::from(uploaded));
        if uploaded {
            assert_eq!(imap.deletes, vec![("Drafts".to_owned(), 42)]);
        } else {
            assert!(imap.deletes.is_empty());
        }
        let messages = db.with_conn(|conn| {
            list_messages(conn, &draft.folder_id, &MessageListFilter::default())
        }).unwrap();
        assert!(messages.is_empty());
    }
}

#[tokio::test]
async fn set_message_read_supersedes_pending_and_preserves_fifo_order() {
    use crate::core::db::sync_queue::{fetch_ready_sync_items, mark_completed};
    use crate::core::events::NoopEventSink;
    use crate::core::secrets::InMemorySecretStore;
    use crate::core::service::MailService;

    let db = Database::open_in_memory().expect("in-memory db");
    let account_id = create_test_account(&db, "flags@company.ru");
    let tmp = tempfile::tempdir().expect("temp dir");
    let service = MailService::new(
        db.clone(),
        Arc::new(InMemorySecretStore::new()),
        tmp.path().to_path_buf(),
    );

    let eml = sample_eml_bytes("ReadToggle-2026", "Body text", false);
    let mut mock_imap = MockImapClient {
        folders: vec![RemoteFolder {
            name: "INBOX".to_owned(),
            remote_name: "INBOX".to_owned(),
            folder_type: FolderType::Inbox,
            delimiter: Some("/".to_owned()),
            selectable: true,
            has_special_use: false,
        }],
        mailboxes: HashMap::from([(
            "INBOX".to_owned(),
            MockMailbox {
                uid_validity: 1,
                messages: BTreeMap::from([(
                    10,
                    RemoteMessage {
                        uid: 10,
                        is_read: false,
                        is_flagged: false,
                        is_pinned: false,
                        internal_date_ts: Some(1_797_500_000),
                        raw_size: eml.len() as i64,
                        raw_rfc822: eml,
                    },
                )]),
            },
        )]),
        ..Default::default()
    };

    let folders = crate::core::sync::sync_folders(&db, &account_id, &mut mock_imap)
        .await
        .expect("sync folders");
    sync_folder_messages(&db, &account_id, &folders[0].id, &mut mock_imap, None, 100)
        .await
        .expect("sync inbox");
    let msg_id = db
        .with_conn(|conn| list_messages(conn, &folders[0].id, &MessageListFilter::default()))
        .expect("list messages")[0]
        .id
        .clone();

    service
        .set_message_read(&msg_id, true, &NoopEventSink)
        .await
        .expect("mark read");
    service
        .set_message_read(&msg_id, false, &NoopEventSink)
        .await
        .expect("mark unread");
    service
        .set_message_read(&msg_id, true, &NoopEventSink)
        .await
        .expect("mark read again");

    let pending = db
        .with_conn(|conn| fetch_ready_sync_items(conn, &account_id, i64::MAX, 10))
        .expect("fetch pending");
    assert_eq!(pending.len(), 1);
    assert_eq!(
        SyncAction::from_queue_item(&pending[0]).expect("parse action"),
        SyncAction::SetRead(SetReadPayload {
            folder_remote: "INBOX".to_owned(),
            remote_uid: 10,
            is_read: true,
        })
    );

    db.with_tx(|tx| {
        mark_completed(tx, &pending[0].id)?;
        enqueue_sync_action(
            tx,
            &NewSyncQueueItem {
                id: Some("zzzz-first".to_owned()),
                account_id: account_id.clone(),
                action_type: "set_read".to_owned(),
                payload_json: r#"{"folder_remote":"INBOX","remote_uid":10,"is_read":false}"#
                    .to_owned(),
                next_retry_at: None,
                created_at: Some(500),
            },
        )?;
        enqueue_sync_action(
            tx,
            &NewSyncQueueItem {
                id: Some("0000-second".to_owned()),
                account_id: account_id.clone(),
                action_type: "set_read".to_owned(),
                payload_json: r#"{"folder_remote":"INBOX","remote_uid":10,"is_read":true}"#
                    .to_owned(),
                next_retry_at: None,
                created_at: Some(500),
            },
        )?;
        Ok(())
    })
    .expect("enqueue same-second items");

    let ordered = db
        .with_conn(|conn| fetch_ready_sync_items(conn, &account_id, 600, 10))
        .expect("fetch ordered");
    let ordered_ids: Vec<&str> = ordered.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ordered_ids, vec!["zzzz-first", "0000-second"]);
}

#[tokio::test]
async fn read_flags_does_not_revert_local_read_completed_during_fetch() {
    use crate::core::db::messages::set_message_read;
    use crate::core::db::sync_queue::{fetch_ready_sync_items, mark_completed};
    use crate::core::events::NoopEventSink;
    use crate::core::secrets::InMemorySecretStore;
    use crate::core::service::MailService;

    let db = Database::open_in_memory().expect("in-memory db");
    let account_id = create_test_account(&db, "race@company.ru");
    let tmp = tempfile::tempdir().expect("temp dir");
    let service = MailService::new(
        db.clone(),
        Arc::new(InMemorySecretStore::new()),
        tmp.path().to_path_buf(),
    );

    let eml10 = sample_eml_bytes("Race-10", "First", false);
    let eml11 = sample_eml_bytes("Race-11", "Second", false);
    let mut mock_imap = MockImapClient {
        folders: vec![RemoteFolder {
            name: "INBOX".to_owned(),
            remote_name: "INBOX".to_owned(),
            folder_type: FolderType::Inbox,
            delimiter: Some("/".to_owned()),
            selectable: true,
            has_special_use: false,
        }],
        mailboxes: HashMap::from([(
            "INBOX".to_owned(),
            MockMailbox {
                uid_validity: 1,
                messages: BTreeMap::from([
                    (
                        10,
                        RemoteMessage {
                            uid: 10,
                            is_read: true,
                            is_flagged: false,
                            is_pinned: false,
                            internal_date_ts: Some(1_797_500_000),
                            raw_size: eml10.len() as i64,
                            raw_rfc822: eml10,
                        },
                    ),
                    (
                        11,
                        RemoteMessage {
                            uid: 11,
                            is_read: true,
                            is_flagged: false,
                            is_pinned: false,
                            internal_date_ts: Some(1_797_500_100),
                            raw_size: eml11.len() as i64,
                            raw_rfc822: eml11,
                        },
                    ),
                ]),
            },
        )]),
        ..Default::default()
    };

    let folders = crate::core::sync::sync_folders(&db, &account_id, &mut mock_imap)
        .await
        .expect("sync folders");
    let inbox_id = folders[0].id.clone();
    sync_folder_messages(&db, &account_id, &inbox_id, &mut mock_imap, None, 100)
        .await
        .expect("initial sync");

    let msgs = db
        .with_conn(|conn| list_messages(conn, &inbox_id, &MessageListFilter::default()))
        .expect("list messages");
    let msg10_id = msgs
        .iter()
        .find(|m| m.remote_uid == Some(10))
        .expect("uid 10")
        .id
        .clone();
    let msg11_id = msgs
        .iter()
        .find(|m| m.remote_uid == Some(11))
        .expect("uid 11")
        .id
        .clone();

    // Case B: pending set_read for UID 11 exists before read_flags starts.
    service
        .set_message_read(&msg11_id, true, &NoopEventSink)
        .await
        .expect("queue uid 11 read");
    let pending_11_id = db
        .with_conn(|conn| fetch_ready_sync_items(conn, &account_id, i64::MAX, 10))
        .expect("fetch pending 11")[0]
        .id
        .clone();

    // Server returns stale is_read = false for both UIDs while local queue completes mid-FETCH.
    let mb = mock_imap.mailboxes.get_mut("INBOX").expect("inbox");
    mb.messages.get_mut(&10).expect("msg 10").is_read = false;
    mb.messages.get_mut(&11).expect("msg 11").is_read = false;

    let db_hook = db.clone();
    let acc_hook = account_id.clone();
    mock_imap.on_read_flags = Some(Box::new(move || {
        db_hook
            .with_tx(|tx| {
                // Case B completes while FETCH is in flight.
                mark_completed(tx, &pending_11_id)?;
                // Case A is enqueued after watermark and completes while FETCH is in flight.
                set_message_read(tx, &msg10_id, true)?;
                let action = SyncAction::SetRead(SetReadPayload {
                    folder_remote: "INBOX".to_owned(),
                    remote_uid: 10,
                    is_read: true,
                });
                let item = enqueue_sync_action(
                    tx,
                    &NewSyncQueueItem {
                        id: None,
                        account_id: acc_hook,
                        action_type: action.action_type().to_owned(),
                        payload_json: action.to_payload_json()?,
                        next_retry_at: None,
                        created_at: None,
                    },
                )?;
                mark_completed(tx, &item.id)?;
                Ok(())
            })
            .expect("mid-fetch completion");
    }));

    sync_folder_messages(&db, &account_id, &inbox_id, &mut mock_imap, None, 100)
        .await
        .expect("flag sync");

    let after = db
        .with_conn(|conn| list_messages(conn, &inbox_id, &MessageListFilter::default()))
        .expect("messages after sync");
    assert!(after.iter().all(|m| m.is_read));
    assert_eq!(
        db.with_conn(|conn| get_folder(conn, &inbox_id))
            .expect("folder")
            .unread_count,
        0
    );
}

#[tokio::test]
async fn reconcile_move_preserves_local_read_edit_and_enqueues_set_read() {
    use crate::core::db::messages::move_message_to_folder;
    use crate::core::events::NoopEventSink;
    use crate::core::secrets::InMemorySecretStore;
    use crate::core::service::MailService;

    let db = Database::open_in_memory().expect("in-memory db");
    let account_id = create_test_account(&db, "move@company.ru");
    let tmp = tempfile::tempdir().expect("temp dir");
    let service = MailService::new(
        db.clone(),
        Arc::new(InMemorySecretStore::new()),
        tmp.path().to_path_buf(),
    );

    let eml = sample_eml_bytes("MoveFlag-2026", "Preserved read state", false);
    let mut mock_imap = MockImapClient {
        folders: vec![
            RemoteFolder {
                name: "INBOX".to_owned(),
                remote_name: "INBOX".to_owned(),
                folder_type: FolderType::Inbox,
                delimiter: Some("/".to_owned()),
                selectable: true,
                has_special_use: false,
            },
            RemoteFolder {
                name: "Archive".to_owned(),
                remote_name: "Archive".to_owned(),
                folder_type: FolderType::Custom,
                delimiter: Some("/".to_owned()),
                selectable: true,
                has_special_use: false,
            },
        ],
        mailboxes: HashMap::from([
            (
                "INBOX".to_owned(),
                MockMailbox {
                    uid_validity: 1,
                    messages: BTreeMap::from([(
                        10,
                        RemoteMessage {
                            uid: 10,
                            is_read: false,
                            is_flagged: false,
                            is_pinned: false,
                            internal_date_ts: Some(1_797_500_000),
                            raw_size: eml.len() as i64,
                            raw_rfc822: eml.clone(),
                        },
                    )]),
                },
            ),
            (
                "Archive".to_owned(),
                MockMailbox {
                    uid_validity: 2,
                    messages: BTreeMap::new(),
                },
            ),
        ]),
        ..Default::default()
    };

    let folders = crate::core::sync::sync_folders(&db, &account_id, &mut mock_imap)
        .await
        .expect("sync folders");
    let inbox_id = folders
        .iter()
        .find(|f| f.remote_name == "INBOX")
        .expect("inbox")
        .id
        .clone();
    let archive_id = folders
        .iter()
        .find(|f| f.remote_name == "Archive")
        .expect("archive")
        .id
        .clone();

    sync_folder_messages(&db, &account_id, &inbox_id, &mut mock_imap, None, 100)
        .await
        .expect("sync inbox");
    let msg_id = db
        .with_conn(|conn| list_messages(conn, &inbox_id, &MessageListFilter::default()))
        .expect("list inbox")[0]
        .id
        .clone();

    // Move optimistically (awaiting_move = 1, remote_uid = None), then mark read locally.
    db.with_tx(|tx| {
        move_message_to_folder(tx, &msg_id, &archive_id, None)?;
        Ok(())
    })
    .expect("optimistic move");
    service
        .set_message_read(&msg_id, true, &NoopEventSink)
        .await
        .expect("mark read while awaiting move");

    // Server exposes the moved message under UID 50 with stale is_read = false.
    mock_imap
        .mailboxes
        .get_mut("Archive")
        .expect("archive mb")
        .messages
        .insert(
            50,
            RemoteMessage {
                uid: 50,
                is_read: false,
                is_flagged: false,
                is_pinned: false,
                internal_date_ts: Some(1_797_500_000),
                raw_size: eml.len() as i64,
                raw_rfc822: eml,
            },
        );
    sync_folder_messages(&db, &account_id, &archive_id, &mut mock_imap, None, 100)
        .await
        .expect("sync archive");

    let reconciled = db
        .with_conn(|conn| get_message_header(conn, &msg_id))
        .expect("header");
    assert_eq!(reconciled.remote_uid, Some(50));
    assert!(reconciled.is_read);

    let mock_smtp = MockSmtpClient::default();
    let report = process_account_queue_once(
        &db,
        &account_id,
        &mut mock_imap,
        &mock_smtp,
        None,
        QueueProcessOptions {
            now_ts: i64::MAX,
            batch_size: 10,
        },
        BackoffConfig::default(),
    )
    .await
    .expect("drain queue");
    assert_eq!(report.completed, 1);
    assert_eq!(
        mock_imap.flag_updates,
        vec![("Archive".to_owned(), 50, Some(true), None, None)]
    );
}
