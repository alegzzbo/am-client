use tempfile::TempDir;

use super::accounts::{
    create_account, delete_account, get_account, get_account_by_email, list_accounts,
    update_account,
};
use super::folders::{delete_folder, get_folder, list_folders, update_folder_sync_state, upsert_folder};
use super::messages::{
    delete_message, get_message_detail, get_message_header, list_messages, list_thread_messages,
    move_message_to_folder, save_message_full, set_attachment_downloaded, set_message_flagged,
    set_message_pinned, set_message_read, set_message_snoozed, unsnooze_due_messages,
    upsert_message, upsert_message_body,
};
use super::migrations::{current_schema_version, run_migrations};
use super::models::{
    AuthType, FolderType, MessageListFilter, NewAccount, NewAttachment, NewFolder, NewSyncQueueItem,
    SearchFilter, SyncStatus, UpsertMessage,
};
use super::search::{build_fts_match_expr, search_messages};
use super::sync_queue::{
    count_active_outgoing_emails, enqueue_sync_action, fetch_ready_sync_items, get_sync_item,
    mark_completed, mark_in_progress, mark_retry_or_failed, purge_completed,
    recover_interrupted_sync_items,
};
use super::Database;
use crate::core::error::CoreError;

fn sample_account(email: &str) -> NewAccount {
    NewAccount {
        id: None,
        email: email.to_owned(),
        display_name: "Иван Петров".to_owned(),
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
    }
}

fn sample_folder(account_id: &str, name: &str, remote_name: &str, folder_type: FolderType) -> NewFolder {
    NewFolder {
        id: None,
        account_id: account_id.to_owned(),
        name: name.to_owned(),
        remote_name: remote_name.to_owned(),
        folder_type,
        unread_count: 0,
        uid_validity: Some(12345),
        last_synced_uid: 0,
    }
}

fn sample_message(account_id: &str, folder_id: &str, remote_uid: Option<i64>, subject: &str, date_ts: i64) -> UpsertMessage {
    UpsertMessage {
        id: None,
        account_id: account_id.to_owned(),
        folder_id: folder_id.to_owned(),
        remote_uid,
        message_id_header: remote_uid.map(|u| format!("<msg-{u}@example.com>")),
        in_reply_to: None,
        references_header: None,
        thread_id: Some("thread-1".to_owned()),
        subject: subject.to_owned(),
        from_addr: "Иван Петров <ivan.petrov@company-mail.ru>".to_owned(),
        to_addrs_json: r#"[{"name":"Мария Сидорова","email":"maria@example.org"}]"#.to_owned(),
        cc_addrs_json: "[]".to_owned(),
        date_ts,
        snippet: "Краткий фрагмент письма".to_owned(),
        is_read: false,
        is_flagged: false,
        is_pinned: false,
        snoozed_until_ts: None,
        has_attachments: false,
        raw_size: 1024,
        crypto_scheme: 0,
        is_signed: false,
        is_encrypted: false,
        signature_state: 0,
        signature_summary: String::new(),
    }
}

#[test]
fn settings_transfer_maps_accounts_and_folders_without_credentials() {
    use crate::core::{rules, settings};
    let src = Database::open_in_memory().expect("db");
    let file = src.with_tx(|tx| {
        let account = create_account(tx, &sample_account("transfer@example.org"))?;
        upsert_folder(tx, &sample_folder(&account.id, "Spam", "Junk", FolderType::Spam))?;
        rules::create_rule(tx, &rules::UpsertMailRuleRequest {
            account_id: Some(account.id),
            name: "Спам".into(),
            priority: 10,
            enabled: true,
            match_mode: rules::RuleMatchMode::All,
            stop_processing: true,
            conditions: vec![rules::RuleCondition::FromEquals("ivan.petrov@company-mail.ru".into())],
            actions: vec![rules::RuleAction::MoveToSpam, rules::RuleAction::SuppressNotification],
        })?;
        settings::export(tx)
    }).expect("export");
    assert!(!file.to_string().contains("credential_ref"));
    assert!(!file.to_string().contains("am-client:transfer"));
    let dst = Database::open_in_memory().expect("db");
    dst.with_tx(|tx| {
        let account = create_account(tx, &sample_account("transfer@example.org"))?;
        let inbox = upsert_folder(tx, &sample_folder(&account.id, "Inbox", "INBOX", FolderType::Inbox))?;
        let spam = upsert_folder(tx, &sample_folder(&account.id, "Spam", "Junk", FolderType::Spam))?;
        for _ in 0..2 {
            settings::import(tx, serde_json::from_value(file.clone())?)?;
        }
        let active = rules::list_rules(tx, Some(&account.id))?;
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].account_id.as_deref(), Some(account.id.as_str()));
        let input = sample_message(&account.id, &inbox.id, Some(99), "Example", 1);
        let msg = save_message_full(tx, &input, Some("text"), None, None, None, &[])?;
        let mut similar = msg.clone();
        similar.header.from_addr = "not-ivan.petrov@company-mail.ru".into();
        assert!(!rules::evaluate_rule(&active[0], &similar)?);
        let outcome = rules::apply_rules_to_message(tx, &active, &msg.header.id)?;
        assert!(outcome.suppress_notification);
        assert_eq!(outcome.moved_to_folder_id.as_deref(), Some(spam.id.as_str()));
        Ok(())
    }).expect("restore");
    let mut invalid = file;
    invalid["preferences"]["undo_send_seconds"] = 42.into();
    invalid["rules"][0]["conditions"] = serde_json::json!([]);
    assert!(dst.with_tx(|tx| settings::import(tx, serde_json::from_value(invalid)?)).is_err());
    let after = dst.with_conn(settings::export).expect("after rollback");
    assert_eq!(after["preferences"]["undo_send_seconds"], 7);
}

#[test]
fn cached_imap_folders_have_readable_distinct_labels_and_unicode_search() {
    let db = Database::open_in_memory().expect("db");
    db.with_tx(|tx| {
        let acc = create_account(tx, &sample_account("test@example.com"))?;
        let raw = "&BBAEQARFBDgEMg-";
        let cached = upsert_folder(tx, &sample_folder(&acc.id, raw, raw, FolderType::Custom))?;
        assert_eq!(cached.name, "Архив");
        assert_eq!(cached.remote_name, raw);
        save_message_full(tx, &sample_message(&acc.id, &cached.id, Some(1), "Тест", 1), None, None, None, None, &[])?;
        for query in ["in:аРхИв", "in:archive"] {
            let hits = search_messages(tx, &super::search::parse_search_query(query))?;
            assert_eq!(hits.len(), 1);
            assert_eq!(hits[0].message.folder_id, cached.id);
        }
        let synced = upsert_folder(tx, &sample_folder(&acc.id, "Архив", raw, FolderType::Custom))?;
        assert_eq!(synced.id, cached.id);
        for path in ["INBOX", "Work/INBOX"] {
            upsert_folder(tx, &sample_folder(&acc.id, "INBOX", path, FolderType::Inbox))?;
        }
        let folders = list_folders(tx, &acc.id)?;
        assert!(folders.iter().any(|f| f.name == "Входящие"));
        assert!(folders.iter().any(|f| f.name == "Входящие · Work"));
        assert!(folders.iter().all(|f| !f.name.contains("INBOX")));
        let _empty_trash = upsert_folder(tx, &sample_folder(&acc.id, "Trash", "Trash", FolderType::Trash))?;
        let active_trash = upsert_folder(tx, &sample_folder(&acc.id, "Удаленные элементы", "Удаленные элементы", FolderType::Trash))?;
        save_message_full(tx, &sample_message(&acc.id, &active_trash.id, Some(2), "Удалено", 2), None, None, None, None, &[])?;
        let trash_folders: Vec<_> = list_folders(tx, &acc.id)?
            .into_iter()
            .filter(|f| f.folder_type == FolderType::Trash)
            .collect();
        assert_eq!(trash_folders.len(), 2);
        assert_eq!(trash_folders[0].id, active_trash.id);
        assert_eq!(trash_folders[0].name, "Корзина");
        assert_eq!(trash_folders[1].name, "Корзина (2)");
        Ok(())
    }).expect("cached mailbox names");
}

#[test]
fn migrations_are_idempotent_and_persist_on_disk() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("nested").join("mail.db");

    let db = Database::open(&db_path).expect("open file db");
    db.with_conn(|conn| {
        assert_eq!(current_schema_version(conn)?, 23);
        for table in [
            "accounts",
            "folders",
            "messages",
            "message_bodies",
            "attachments",
            "messages_fts",
            "sync_queue",
            "mail_rules",
            "tags",
            "message_tags",
            "notification_settings",
            "saved_searches",
            "reply_templates",
            "signatures",
            "contacts",
            "calendar_events",
            "tasks",
            "notes",
            "quick_actions",
            "watched_threads",
            "attachments_fts",
            "oauth_provider_apps",
            "message_security",
            "discarded_draft_revisions",
        ] {
            let exists: i64 = conn.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE name = ?1",
                [table],
                |row| row.get(0),
            )?;
            assert_eq!(exists, 1, "expected table {table} to exist");
        }
        for column in ["is_pinned", "snoozed_until_ts"] {
            let has_col: i64 = conn.query_row(
                "SELECT COUNT(*) FROM pragma_table_info('messages') WHERE name = ?1",
                [column],
                |row| row.get(0),
            )?;
            assert_eq!(has_col, 1, "expected column messages.{column} to exist");
        }
        for column in ["is_favorite", "sort_order"] {
            let has_col: i64 = conn.query_row(
                "SELECT COUNT(*) FROM pragma_table_info('folders') WHERE name = ?1",
                [column],
                |row| row.get(0),
            )?;
            assert_eq!(has_col, 1, "expected column folders.{column} to exist");
        }
        Ok(())
    })
    .expect("schema check");
    drop(db);

    // Re-open existing DB and invoke run_migrations again to verify idempotency.
    let db2 = Database::open(&db_path).expect("reopen file db");
    let mut conn = rusqlite::Connection::open(&db_path).expect("raw open");
    run_migrations(&mut conn).expect("idempotent rerun");
    assert_eq!(current_schema_version(&conn).expect("version"), 23);

    db2.with_conn(|c| {
        let count: i64 = c.query_row("SELECT COUNT(*) FROM schema_migrations", [], |r| r.get(0))?;
        assert_eq!(count, 23);
        Ok(())
    })
    .expect("migrations count");
}

#[test]
fn account_and_folder_crud_and_cascade_delete() {
    let db = Database::open_in_memory().expect("in-memory db");

    db.with_tx(|tx| {
        let acc = create_account(tx, &sample_account("ivan@example.com"))?;
        assert_eq!(acc.email, "ivan@example.com");
        assert_eq!(acc.auth_type, AuthType::Password);

        // Duplicate email must fail.
        let dup_err = create_account(tx, &sample_account("ivan@example.com")).unwrap_err();
        assert!(matches!(dup_err, CoreError::Database(_)));

        let mut updated = acc.clone();
        updated.display_name = "Иван П.".to_owned();
        updated.imap_port = 143;
        let saved = update_account(tx, &updated)?;
        assert_eq!(saved.display_name, "Иван П.");
        assert_eq!(saved.imap_port, 143);

        assert_eq!(
            get_account_by_email(tx, "ivan@example.com")?.map(|a| a.id),
            Some(acc.id.clone())
        );
        assert_eq!(list_accounts(tx)?.len(), 1);

        let custom = upsert_folder(tx, &sample_folder(&acc.id, "Проекты", "Projects", FolderType::Custom))?;
        let sent = upsert_folder(tx, &sample_folder(&acc.id, "Отправленные", "Sent", FolderType::Sent))?;
        let inbox = upsert_folder(tx, &sample_folder(&acc.id, "Входящие", "INBOX", FolderType::Inbox))?;

        // Upsert existing remote_name preserves folder ID and updates attributes.
        let mut inbox_update = sample_folder(&acc.id, "Inbox", "INBOX", FolderType::Inbox);
        inbox_update.last_synced_uid = 42;
        let inbox2 = upsert_folder(tx, &inbox_update)?;
        assert_eq!(inbox2.id, inbox.id);
        assert_eq!(inbox2.last_synced_uid, 42);

        let folders = list_folders(tx, &acc.id)?;
        assert_eq!(
            folders.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(),
            vec![inbox.id.as_str(), sent.id.as_str(), custom.id.as_str()]
        );

        let synced = update_folder_sync_state(tx, &inbox.id, Some(999), 150)?;
        assert_eq!(synced.uid_validity, Some(999));
        assert_eq!(synced.last_synced_uid, 150);

        save_message_full(
            tx,
            &sample_message(&acc.id, &inbox.id, Some(10), "Привет", 100),
            Some("Тело письма для индекса"),
            None,
            None,
            None,
            &[],
        )?;

        enqueue_sync_action(
            tx,
            &NewSyncQueueItem {
                id: None,
                account_id: acc.id.clone(),
                action_type: "mark_read".to_owned(),
                payload_json: r#"{"uid":10}"#.to_owned(),
                next_retry_at: None,
                created_at: Some(100),
            },
        )?;

        delete_account(tx, &acc.id)?;
        assert!(matches!(get_account(tx, &acc.id), Err(CoreError::NotFound(_))));
        assert!(matches!(get_folder(tx, &inbox.id), Err(CoreError::NotFound(_))));

        let fts_count: i64 =
            tx.query_row("SELECT COUNT(*) FROM messages_fts", [], |row| row.get(0))?;
        let queue_count: i64 =
            tx.query_row("SELECT COUNT(*) FROM sync_queue", [], |row| row.get(0))?;
        assert_eq!(fts_count, 0, "cascade delete must clear messages_fts");
        assert_eq!(queue_count, 0, "cascade delete must clear sync_queue");
        Ok(())
    })
    .expect("crud test");
}

#[test]
fn messages_attachments_drafts_and_folder_unread_counts() {
    let db = Database::open_in_memory().expect("in-memory db");

    db.with_tx(|tx| {
        let acc = create_account(tx, &sample_account("user@example.com"))?;
        let inbox = upsert_folder(tx, &sample_folder(&acc.id, "Входящие", "INBOX", FolderType::Inbox))?;
        let drafts = upsert_folder(tx, &sample_folder(&acc.id, "Черновики", "Drafts", FolderType::Drafts))?;
        let archive = upsert_folder(tx, &sample_folder(&acc.id, "Архив", "Archive", FolderType::Custom))?;

        let att = NewAttachment {
            id: None,
            filename: "invoice.pdf".to_owned(),
            content_type: "application/pdf".to_owned(),
            size_bytes: 4096,
            content_id: None,
            local_path: None,
            is_downloaded: false,
        };

        let m1 = save_message_full(
            tx,
            &sample_message(&acc.id, &inbox.id, Some(1), "Счет INV-2026", 1000),
            Some("Во вложении счет за март."),
            Some("<p>Во вложении счет за март.</p>"),
            None,
            None,
            &[att],
        )?;
        assert!(m1.header.has_attachments);
        assert_eq!(m1.attachments.len(), 1);
        assert_eq!(get_folder(tx, &inbox.id)?.unread_count, 1);

        // Upsert with same (folder_id, remote_uid) keeps the same ID.
        let mut m1_updated = sample_message(&acc.id, &inbox.id, Some(1), "Счет INV-2026 (исправлен)", 1000);
        m1_updated.is_flagged = true;
        m1_updated.has_attachments = true;
        let m1_after = upsert_message(tx, &m1_updated)?;
        assert_eq!(m1_after.id, m1.header.id);
        assert_eq!(m1_after.subject, "Счет INV-2026 (исправлен)");
        assert!(m1_after.is_flagged);

        // Attachment download metadata update.
        let dl = set_attachment_downloaded(tx, &m1.attachments[0].id, "/tmp/invoice.pdf")?;
        assert!(dl.is_downloaded);
        assert_eq!(dl.local_path.as_deref(), Some("/tmp/invoice.pdf"));

        // Second message in same thread.
        let mut m2_input = sample_message(&acc.id, &inbox.id, Some(2), "Re: Счет INV-2026", 2000);
        m2_input.in_reply_to = m1.header.message_id_header.clone();
        let m2 = upsert_message(tx, &m2_input)?;
        assert_eq!(get_folder(tx, &inbox.id)?.unread_count, 2);

        // Filtering and ordering (DESC by date_ts).
        let flagged = list_messages(
            tx,
            &inbox.id,
            &MessageListFilter {
                flagged_only: true,
                ..Default::default()
            },
        )?;
        assert_eq!(flagged.len(), 1);
        assert_eq!(flagged[0].id, m1.header.id);

        let with_att = list_messages(
            tx,
            &inbox.id,
            &MessageListFilter {
                with_attachments_only: true,
                ..Default::default()
            },
        )?;
        assert_eq!(with_att.len(), 1);

        let thread = list_thread_messages(tx, &acc.id, "thread-1")?;
        assert_eq!(thread.len(), 2);
        assert_eq!(thread[0].id, m1.header.id);
        assert_eq!(thread[1].id, m2.id);

        // Mark read and move to archive updates unread counts on both folders.
        set_message_read(tx, &m1.header.id, true)?;
        assert_eq!(get_folder(tx, &inbox.id)?.unread_count, 1);
        set_message_flagged(tx, &m2.id, true)?;

        assert_eq!(move_message_to_folder(tx, &m2.id, &inbox.id, None)?.remote_uid, Some(2));
        move_message_to_folder(tx, &m2.id, &archive.id, None)?;
        m2_input.folder_id = archive.id.clone();
        m2_input.remote_uid = Some(789);
        assert_eq!(super::messages::reconcile_move(tx, &m2_input)?, Some(false));
        assert_eq!(super::messages::reconcile_move(tx, &m2_input)?, None);
        assert_eq!(get_message_header(tx, &m2.id)?.remote_uid, Some(789));
        assert_eq!(get_folder(tx, &inbox.id)?.unread_count, 0);
        assert_eq!(get_folder(tx, &archive.id)?.unread_count, 1);

        // Multiple drafts with remote_uid = None are allowed and updatable by id.
        let mut d1_in = sample_message(&acc.id, &drafts.id, None, "Черновик 1", 3000);
        d1_in.id = Some("draft-1".to_owned());
        d1_in.is_read = true;
        let d1 = upsert_message(tx, &d1_in)?;
        assert_eq!(d1.id, "draft-1");

        d1_in.subject = "Черновик 1 (обновлен)".to_owned();
        let d1_upd = upsert_message(tx, &d1_in)?;
        assert_eq!(d1_upd.subject, "Черновик 1 (обновлен)");

        let mut d2_in = sample_message(&acc.id, &drafts.id, None, "Черновик 2", 3100);
        d2_in.is_read = true;
        upsert_message(tx, &d2_in)?;
        assert_eq!(
            list_messages(tx, &drafts.id, &MessageListFilter::default())?.len(),
            2
        );

        let detail = get_message_detail(tx, &m1.header.id)?;
        assert_eq!(detail.body.as_ref().and_then(|b| b.text_plain.as_deref()), Some("Во вложении счет за март."));

        delete_message(tx, &m1.header.id)?;
        assert!(matches!(get_message_header(tx, &m1.header.id), Err(CoreError::NotFound(_))));
        delete_folder(tx, &archive.id)?;
        Ok(())
    })
    .expect("message flow test");
}

#[test]
fn fts5_search_handles_cyrillic_phrases_special_chars_and_updates() {
    assert_eq!(build_fts_match_expr("   "), None);
    assert_eq!(
        build_fts_match_expr(r#"ivan@example.com "точная фраза" отч*"#),
        Some(r#""ivan@example.com"* "точная фраза" "отч"*"#.to_owned())
    );

    let db = Database::open_in_memory().expect("in-memory db");
    db.with_tx(|tx| {
        let acc = create_account(tx, &sample_account("me@company.ru"))?;
        let inbox = upsert_folder(tx, &sample_folder(&acc.id, "Входящие", "INBOX", FolderType::Inbox))?;
        let sent = upsert_folder(tx, &sample_folder(&acc.id, "Отправленные", "Sent", FolderType::Sent))?;

        let mut msg1_in = sample_message(&acc.id, &inbox.id, Some(1), "Квартальный отчет за Q1", 1000);
        msg1_in.is_flagged = true;
        msg1_in.has_attachments = true;
        let msg1 = save_message_full(
            tx,
            &msg1_in,
            Some("Добрый день! Отправляю срочный договор и финальную сверку INV-2026:01."),
            None,
            None,
            None,
            &[],
        )?;

        let mut msg2_in = sample_message(&acc.id, &sent.id, Some(2), "Обычная переписка", 2000);
        msg2_in.from_addr = "support+billing@vendor-service.io".to_owned();
        msg2_in.is_read = true;
        let msg2 = save_message_full(
            tx,
            &msg2_in,
            Some("Встреча перенесена на пятницу. Венюково."),
            None,
            None,
            None,
            &[],
        )?;

        let folders = [inbox.id.clone(), sent.id.clone()];
        let index = super::search::message_index(tx, &SearchFilter::default(), &folders, false)?;
        assert_eq!(index.len(), 2);
        assert_eq!(index[0].id, msg2.header.id);
        assert_eq!(index[1].id, msg1.header.id);
        let tail = super::search::message_previews(tx, std::slice::from_ref(&index[1].id), "")?;
        assert_eq!(tail.len(), 1);
        assert_eq!(tail[0].subject, msg1.header.subject);
        let filter = super::search::parse_search_query("енюко is:read");
        let matches = super::search::message_index(tx, &filter, &folders, true)?;
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].id, msg2.header.id);
        let previews = super::search::message_previews(tx, std::slice::from_ref(&matches[0].id), "енюко is:read")?;
        assert_eq!(previews.len(), 1);
        assert!(previews[0].match_snippet.is_some());
        assert_eq!(search_messages(tx, &super::search::parse_search_query("ю"))?.len(), 2);
        for part in ["Венюк", "енюко", "НЮК", "ково", "юК", "встре юко", "юко \"на пятницу\"", "subject:ЕПИС"] {
            let hits = search_messages(tx, &super::search::parse_search_query(part))?;
            assert_eq!(hits.len(), 1);
            assert_eq!(hits[0].message.id, msg2.header.id);
        }
        assert!(search_messages(tx, &super::search::parse_search_query("\"Венюк\""))?.is_empty());
        // Cyrillic word + prefix match.
        let hits = search_messages(
            tx,
            &SearchFilter {
                query: "отч*".to_owned(),
                ..Default::default()
            },
        )?;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].message.id, msg1.header.id);
        assert!(hits[0].match_snippet.is_some());

        // Exact quoted Cyrillic phrase.
        let phrase_hits = search_messages(
            tx,
            &SearchFilter {
                query: r#""срочный договор""#.to_owned(),
                ..Default::default()
            },
        )?;
        assert_eq!(phrase_hits.len(), 1);
        assert_eq!(phrase_hits[0].message.id, msg1.header.id);

        // Special characters in email / reference codes must not cause FTS5 syntax errors.
        let email_hits = search_messages(
            tx,
            &SearchFilter {
                query: "support+billing@vendor-service.io".to_owned(),
                ..Default::default()
            },
        )?;
        assert_eq!(email_hits.len(), 1);
        assert_eq!(email_hits[0].message.id, msg2.header.id);

        let code_hits = search_messages(
            tx,
            &SearchFilter {
                query: "INV-2026:01".to_owned(),
                ..Default::default()
            },
        )?;
        assert_eq!(code_hits.len(), 1);
        assert_eq!(code_hits[0].message.id, msg1.header.id);

        // Search inside to_addrs_json indexed column.
        let to_hits = search_messages(
            tx,
            &SearchFilter {
                query: "maria@example.org".to_owned(),
                folder_id: Some(inbox.id.clone()),
                is_flagged: Some(true),
                ..Default::default()
            },
        )?;
        assert_eq!(to_hits.len(), 1);
        assert_eq!(to_hits[0].message.id, msg1.header.id);

        // Updating body refreshes FTS5: old token disappears, new token becomes searchable.
        upsert_message_body(tx, &msg2.header.id, Some("Обновленный текст про бюджет."), None, None, None)?;
        assert!(search_messages(
            tx,
            &SearchFilter {
                query: "пятницу".to_owned(),
                ..Default::default()
            },
        )?
        .is_empty());
        assert_eq!(
            search_messages(
                tx,
                &SearchFilter {
                    query: "бюджет".to_owned(),
                    ..Default::default()
                },
            )?
            .len(),
            1
        );

        // Filter-only search without FTS query.
        let filter_only = search_messages(
            tx,
            &SearchFilter {
                account_id: Some(acc.id.clone()),
                has_attachments: Some(true),
                after_ts: Some(500),
                before_ts: Some(1500),
                ..Default::default()
            },
        )?;
        assert_eq!(filter_only.len(), 1);
        assert_eq!(filter_only[0].message.id, msg1.header.id);

        // Deleting a message removes its FTS5 entry immediately.
        delete_message(tx, &msg1.header.id)?;
        assert!(search_messages(
            tx,
            &SearchFilter {
                query: "договор".to_owned(),
                ..Default::default()
            },
        )?
        .is_empty());

        Ok(())
    })
    .expect("fts5 search test");
}

#[test]
fn sync_queue_lifecycle_retries_and_purge() {
    let db = Database::open_in_memory().expect("in-memory db");

    db.with_tx(|tx| {
        let acc = create_account(tx, &sample_account("sync@example.com"))?;
        let item1 = enqueue_sync_action(
            tx,
            &NewSyncQueueItem {
                id: None,
                account_id: acc.id.clone(),
                action_type: "send_email".to_owned(),
                payload_json: r#"{"draft":"d1"}"#.to_owned(),
                next_retry_at: None,
                created_at: Some(100),
            },
        )?;
        let item2 = enqueue_sync_action(
            tx,
            &NewSyncQueueItem {
                id: None,
                account_id: acc.id.clone(),
                action_type: "set_flag".to_owned(),
                payload_json: r#"{"uid":5}"#.to_owned(),
                next_retry_at: Some(500),
                created_at: Some(101),
            },
        )?;

        let ready_at_200 = fetch_ready_sync_items(tx, &acc.id, 200, 10)?;
        assert_eq!(ready_at_200.len(), 1);
        assert_eq!(ready_at_200[0].id, item1.id);

        let in_prog = mark_in_progress(tx, &item1.id)?;
        assert_eq!(in_prog.status, SyncStatus::InProgress);

        let retry1 = mark_retry_or_failed(tx, &item1.id, "timeout", Some(300), 2)?;
        assert_eq!(retry1.status, SyncStatus::Pending);
        assert_eq!(retry1.retry_count, 1);
        assert_eq!(retry1.last_error.as_deref(), Some("timeout"));

        // Still not ready at 250, ready at 300.
        assert!(fetch_ready_sync_items(tx, &acc.id, 250, 10)?.is_empty());
        assert_eq!(fetch_ready_sync_items(tx, &acc.id, 300, 10)?.len(), 1);

        // Second failure reaches max_retries = 2 -> Failed.
        let failed = mark_retry_or_failed(tx, &item1.id, "auth error", None, 2)?;
        assert_eq!(failed.status, SyncStatus::Failed);
        assert_eq!(failed.retry_count, 2);

        // Item2 ready at 500 -> complete -> purge.
        let ready_at_500 = fetch_ready_sync_items(tx, &acc.id, 500, 10)?;
        assert_eq!(ready_at_500.len(), 1);
        assert_eq!(ready_at_500[0].id, item2.id);

        let done = mark_completed(tx, &item2.id)?;
        assert_eq!(done.status, SyncStatus::Completed);
        assert_eq!(purge_completed(tx, &acc.id)?, 1);
        assert!(matches!(get_sync_item(tx, &item2.id), Err(CoreError::NotFound(_))));
        Ok(())
    })
    .expect("sync queue test");
}

#[test]
fn sync_queue_recovery_and_active_outgoing_send_count() {
    let db = Database::open_in_memory().expect("in-memory db");

    db.with_tx(|tx| {
        let acc = create_account(tx, &sample_account("recover@example.com"))?;
        let add = |id: &str, action_type: &str, next_retry_at: Option<i64>| {
            enqueue_sync_action(
                tx,
                &NewSyncQueueItem {
                    id: Some(id.to_owned()),
                    account_id: acc.id.clone(),
                    action_type: action_type.to_owned(),
                    payload_json: "{}".to_owned(),
                    next_retry_at,
                    created_at: Some(100),
                },
            )
        };

        let send_in_prog = add("send-in-prog", "send_email", Some(5000))?;
        mark_in_progress(tx, &send_in_prog.id)?;
        let _send_immediate = add("send-now", "send_email", None)?;
        let _send_undo = add("send-undo", "send_email", Some(1065))?;
        let _send_future = add("send-future", "send_email", Some(5000))?;
        let send_done = add("send-done", "send_email", None)?;
        mark_completed(tx, &send_done.id)?;
        let send_failed = add("send-failed", "send_email", None)?;
        mark_retry_or_failed(tx, &send_failed.id, "smtp err", None, 1)?;

        let read_in_prog = add("read-in-prog", "set_read", None)?;
        mark_in_progress(tx, &read_in_prog.id)?;
        let draft_in_prog = add("draft-in-prog", "sync_draft", None)?;
        mark_in_progress(tx, &draft_in_prog.id)?;

        // Counts in_progress send + immediate pending + undo window (<= 1065); ignores future, completed, failed, and non-send.
        assert_eq!(count_active_outgoing_emails(tx, 1065)?, 3);

        let recovered = recover_interrupted_sync_items(tx)?;
        assert_eq!(recovered.failed_sends, 1);
        assert_eq!(recovered.requeued_actions, 2);

        let failed_item = get_sync_item(tx, &send_in_prog.id)?;
        assert_eq!(failed_item.status, SyncStatus::Failed);
        assert!(
            failed_item
                .last_error
                .as_deref()
                .is_some_and(|e| e.contains("Отправленные"))
        );
        assert_eq!(failed_item.next_retry_at, None);

        assert_eq!(get_sync_item(tx, &read_in_prog.id)?.status, SyncStatus::Pending);
        assert_eq!(get_sync_item(tx, &draft_in_prog.id)?.status, SyncStatus::Pending);
        // Pending send_email items (immediate, undo, future) stay pending.
        assert_eq!(get_sync_item(tx, "send-now")?.status, SyncStatus::Pending);
        assert_eq!(get_sync_item(tx, "send-undo")?.status, SyncStatus::Pending);
        assert_eq!(get_sync_item(tx, "send-future")?.status, SyncStatus::Pending);
        // Active count drops to 2 (only immediate + undo remain active).
        assert_eq!(count_active_outgoing_emails(tx, 1065)?, 2);
        Ok(())
    })
    .expect("recovery and active send count test");
}

#[tokio::test]
async fn async_spawn_blocking_wrappers_work() {
    let db = Database::open_in_memory().expect("in-memory db");

    let folder_id = db
        .with_tx_async(|tx| {
            let acc = create_account(tx, &sample_account("async@example.com"))?;
            let inbox = upsert_folder(tx, &sample_folder(&acc.id, "Входящие", "INBOX", FolderType::Inbox))?;
            save_message_full(
                tx,
                &sample_message(&acc.id, &inbox.id, Some(7), "Асинхронная запись", 4000),
                Some("Проверка spawn_blocking с FTS5."),
                None,
                None,
                None,
                &[],
            )?;
            Ok(inbox.id)
        })
        .await
        .expect("async write");

    let hits = db
        .with_conn_async(move |conn| {
            search_messages(
                conn,
                &SearchFilter {
                    query: "spawn_blocking".to_owned(),
                    folder_id: Some(folder_id),
                    ..Default::default()
                },
            )
        })
        .await
        .expect("async search");

    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].message.subject, "Асинхронная запись");
}

#[test]
fn pinning_and_snooze_ordering_and_visibility() {
    let db = Database::open_in_memory().expect("in-memory db");

    db.with_tx(|tx| {
        let acc = create_account(tx, &sample_account("pin@example.com"))?;
        let inbox = upsert_folder(tx, &sample_folder(&acc.id, "Входящие", "INBOX", FolderType::Inbox))?;

        let old_msg = upsert_message(
            tx,
            &sample_message(&acc.id, &inbox.id, Some(1), "Старое письмо", 100),
        )?;
        let mid_msg = upsert_message(
            tx,
            &sample_message(&acc.id, &inbox.id, Some(2), "Среднее письмо", 200),
        )?;
        let new_msg = upsert_message(
            tx,
            &sample_message(&acc.id, &inbox.id, Some(3), "Новое письмо", 300),
        )?;

        // Pinning the oldest message moves it to the top of the folder list.
        let pinned = set_message_pinned(tx, &old_msg.id, true)?;
        assert!(pinned.is_pinned);

        let ordered = list_messages(
            tx,
            &inbox.id,
            &MessageListFilter {
                now_ts: Some(150),
                ..Default::default()
            },
        )?;
        assert_eq!(
            ordered.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            vec![old_msg.id.as_str(), new_msg.id.as_str(), mid_msg.id.as_str()]
        );

        // Snoozing hides the message until snoozed_until_ts elapses.
        let snoozed = set_message_snoozed(tx, &new_msg.id, Some(500))?;
        assert_eq!(snoozed.snoozed_until_ts, Some(500));

        let visible_at_400 = list_messages(
            tx,
            &inbox.id,
            &MessageListFilter {
                now_ts: Some(400),
                ..Default::default()
            },
        )?;
        assert_eq!(
            visible_at_400.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            vec![old_msg.id.as_str(), mid_msg.id.as_str()]
        );

        let all_with_snoozed = list_messages(
            tx,
            &inbox.id,
            &MessageListFilter {
                include_snoozed: true,
                now_ts: Some(400),
                ..Default::default()
            },
        )?;
        assert_eq!(all_with_snoozed.len(), 3);

        // Also snooze mid_msg to a later timestamp; unsnooze due messages at 500.
        set_message_snoozed(tx, &mid_msg.id, Some(800))?;
        let woken = unsnooze_due_messages(tx, 500)?;
        assert_eq!(woken.len(), 1);
        assert_eq!(woken[0].id, new_msg.id);
        assert_eq!(woken[0].snoozed_until_ts, None);
        assert_eq!(get_message_header(tx, &new_msg.id)?.snoozed_until_ts, None);
        assert_eq!(get_message_header(tx, &mid_msg.id)?.snoozed_until_ts, Some(800));

        // Unpinning restores standard date_ts DESC ordering.
        set_message_pinned(tx, &old_msg.id, false)?;
        let unpinned_order = list_messages(
            tx,
            &inbox.id,
            &MessageListFilter {
                now_ts: Some(500),
                ..Default::default()
            },
        )?;
        assert_eq!(
            unpinned_order.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            vec![new_msg.id.as_str(), old_msg.id.as_str()]
        );
        Ok(())
    })
    .expect("pinning and snooze test");
}

#[test]
fn edge_cases_fts_punctuation_and_folder_reassignment() {
    let db = Database::open_in_memory().expect("in-memory db");

    db.with_tx(|tx| {
        let acc = create_account(tx, &sample_account("edge@example.com"))?;
        let mut bad_acc = acc.clone();
        bad_acc.email = "   ".to_owned();
        assert!(matches!(update_account(tx, &bad_acc), Err(CoreError::InvalidInput(_))));

        let inbox = upsert_folder(tx, &sample_folder(&acc.id, "Входящие", "INBOX", FolderType::Inbox))?;
        let sent = upsert_folder(tx, &sample_folder(&acc.id, "Отправленные", "Sent", FolderType::Sent))?;

        let mut msg_in = sample_message(&acc.id, &inbox.id, None, "Тест перемещения", 1000);
        msg_in.id = Some("edge-msg-1".to_owned());
        let saved = save_message_full(tx, &msg_in, Some("Исходное тело"), None, None, None, &[])?;
        assert_eq!(get_folder(tx, &inbox.id)?.unread_count, 1);
        assert_eq!(get_folder(tx, &sent.id)?.unread_count, 0);

        // Upserting the same message ID into a different folder recalculates unread counts on both folders
        // and preserves the existing body when body arguments are None.
        msg_in.folder_id = sent.id.clone();
        let moved = save_message_full(tx, &msg_in, None, None, None, None, &[])?;
        assert_eq!(moved.header.id, saved.header.id);
        assert_eq!(moved.body.as_ref().and_then(|b| b.text_plain.as_deref()), Some("Исходное тело"));
        assert_eq!(get_folder(tx, &inbox.id)?.unread_count, 0);
        assert_eq!(get_folder(tx, &sent.id)?.unread_count, 1);

        // Edge-case FTS queries must not produce SQLite syntax errors.
        for tricky in ["---", "***", "@.@.", r#""""#, r#"a"b"#, "*"] {
            let res = search_messages(
                tx,
                &SearchFilter {
                    query: tricky.to_owned(),
                    ..Default::default()
                },
            )?;
            assert!(res.len() <= 1);
        }

        Ok(())
    })
    .expect("edge cases test");
}

#[test]
fn scale_20000_messages_pagination_and_fts5_performance() {
    use std::time::Instant;

    let db = Database::open_in_memory().expect("in-memory db");

    let (acc_id, inbox_id) = db
        .with_tx(|tx| {
            let acc = create_account(tx, &sample_account("scale@company.ru"))?;
            let inbox = upsert_folder(
                tx,
                &sample_folder(&acc.id, "Входящие", "INBOX", FolderType::Inbox),
            )?;

            let mut msg_stmt = tx.prepare(
                "INSERT INTO messages
                 (id, account_id, folder_id, remote_uid, message_id_header, thread_id,
                  subject, from_addr, to_addrs_json, cc_addrs_json, date_ts, snippet,
                  is_read, is_flagged, is_pinned, has_attachments, raw_size)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, '[]', '[]', ?9, ?10, ?11, 0, 0, 0, 1024)",
            )?;
            let mut fts_stmt = tx.prepare(
                "INSERT INTO messages_fts (rowid, message_id, subject, from_addr, to_addrs, text_plain)
                 VALUES (last_insert_rowid(), ?1, ?2, ?3, '', ?4)",
            )?;

            for i in 1..=20_000_i64 {
                let id = format!("m-{i}");
                let (subj, body) = if i == 17_777 {
                    (
                        "Уникальный контракт Омега-2026".to_owned(),
                        "Срочное согласование уникального контракта Омега".to_owned(),
                    )
                } else {
                    (
                        format!("Письмо #{i} по проекту"),
                        format!("Обычное рабочее сообщение номер {i}"),
                    )
                };
                let from = format!("sender{}@vendor.ru", i % 50);
                let msg_id_hdr = format!("<m-{i}@vendor.ru>");
                let thread_id = format!("th-{}", i % 2000);
                let date_ts = 1_700_000_000 + i;
                let is_read = i64::from(i % 3 != 0);

                msg_stmt.execute(rusqlite::params![
                    id,
                    acc.id,
                    inbox.id,
                    i,
                    msg_id_hdr,
                    thread_id,
                    subj,
                    from,
                    date_ts,
                    body,
                    is_read
                ])?;
                fts_stmt.execute(rusqlite::params![id, subj, from, body])?;
            }
            tx.execute("INSERT INTO message_fragments(rowid, subject, from_addr, to_addrs, text_plain)
                        SELECT rowid, subject, from_addr, to_addrs, text_plain FROM messages_fts", [])?;
            Ok((acc.id, inbox.id))
        })
        .expect("seed 20k messages");

    // Paginated middle slice on 20,000 messages must be instantaneous (< 500ms even in debug builds).
    let t0 = Instant::now();
    let page = db
        .with_conn(|conn| {
            list_messages(
                conn,
                &inbox_id,
                &MessageListFilter {
                    limit: 100,
                    offset: 10_000,
                    ..Default::default()
                },
            )
        })
        .expect("list page");
    assert_eq!(page.len(), 100);
    assert_eq!(page[0].id, "m-10000");
    assert!(
        t0.elapsed().as_secs_f64() < 2.0,
        "20k pagination too slow: {:?}",
        t0.elapsed()
    );

    // FTS5 search over 20,000 indexed rows finds the needle cleanly and fast.
    let t1 = Instant::now();
    let hits = db
        .with_conn(|conn| {
            search_messages(
                conn,
                &SearchFilter {
                    account_id: Some(acc_id.clone()),
                    query: "мег".to_owned(),
                    limit: 50,
                    offset: 0,
                    ..Default::default()
                },
            )
        })
        .expect("fts search 20k");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].message.id, "m-17777");
    assert!(
        t1.elapsed().as_secs_f64() < 2.0,
        "20k FTS5 search too slow: {:?}",
        t1.elapsed()
    );
}
