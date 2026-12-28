use rusqlite::Connection;

use crate::core::error::{CoreError, CoreResult};

struct Migration {
    version: i64,
    name: &'static str,
    sql: &'static str,
}

const MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    name: "initial_schema",
    sql: r#"
CREATE TABLE accounts (
    id TEXT PRIMARY KEY NOT NULL,
    email TEXT NOT NULL UNIQUE,
    display_name TEXT NOT NULL,
    imap_host TEXT NOT NULL,
    imap_port INTEGER NOT NULL,
    smtp_host TEXT NOT NULL,
    smtp_port INTEGER NOT NULL,
    auth_type TEXT NOT NULL CHECK (auth_type IN ('password', 'oauth2')),
    credential_ref TEXT NOT NULL,
    created_at INTEGER NOT NULL
);

CREATE TABLE folders (
    id TEXT PRIMARY KEY NOT NULL,
    account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    remote_name TEXT NOT NULL,
    folder_type TEXT NOT NULL CHECK (folder_type IN ('inbox', 'sent', 'drafts', 'trash', 'spam', 'custom')),
    unread_count INTEGER NOT NULL DEFAULT 0,
    uid_validity INTEGER,
    last_synced_uid INTEGER NOT NULL DEFAULT 0,
    UNIQUE(account_id, remote_name)
);

CREATE INDEX idx_folders_account_id ON folders(account_id);

CREATE TABLE messages (
    id TEXT PRIMARY KEY NOT NULL,
    account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    folder_id TEXT NOT NULL REFERENCES folders(id) ON DELETE CASCADE,
    remote_uid INTEGER,
    message_id_header TEXT,
    in_reply_to TEXT,
    references_header TEXT,
    thread_id TEXT,
    subject TEXT NOT NULL DEFAULT '',
    from_addr TEXT NOT NULL DEFAULT '',
    to_addrs_json TEXT NOT NULL DEFAULT '[]',
    cc_addrs_json TEXT NOT NULL DEFAULT '[]',
    date_ts INTEGER NOT NULL,
    snippet TEXT NOT NULL DEFAULT '',
    is_read INTEGER NOT NULL DEFAULT 0 CHECK (is_read IN (0, 1)),
    is_flagged INTEGER NOT NULL DEFAULT 0 CHECK (is_flagged IN (0, 1)),
    is_pinned INTEGER NOT NULL DEFAULT 0 CHECK (is_pinned IN (0, 1)),
    snoozed_until_ts INTEGER,
    has_attachments INTEGER NOT NULL DEFAULT 0 CHECK (has_attachments IN (0, 1)),
    raw_size INTEGER NOT NULL DEFAULT 0
);

CREATE UNIQUE INDEX idx_messages_folder_remote_uid ON messages(folder_id, remote_uid);
CREATE INDEX idx_messages_folder_date ON messages(folder_id, is_pinned DESC, date_ts DESC);
CREATE INDEX idx_messages_thread_id ON messages(thread_id);
CREATE INDEX idx_messages_account_id ON messages(account_id);
CREATE INDEX idx_messages_snoozed_until ON messages(snoozed_until_ts) WHERE snoozed_until_ts IS NOT NULL;

CREATE TABLE message_bodies (
    message_id TEXT PRIMARY KEY NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    text_plain TEXT,
    text_html_sanitized TEXT
);

CREATE TABLE attachments (
    id TEXT PRIMARY KEY NOT NULL,
    message_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    filename TEXT NOT NULL,
    content_type TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    content_id TEXT,
    local_path TEXT,
    is_downloaded INTEGER NOT NULL DEFAULT 0 CHECK (is_downloaded IN (0, 1))
);

CREATE INDEX idx_attachments_message_id ON attachments(message_id);

CREATE VIRTUAL TABLE messages_fts USING fts5(
    message_id UNINDEXED,
    subject,
    from_addr,
    to_addrs,
    text_plain,
    tokenize='unicode61'
);

CREATE TRIGGER trg_messages_ad AFTER DELETE ON messages
BEGIN
    DELETE FROM messages_fts WHERE rowid = old.rowid;
END;

CREATE TABLE sync_queue (
    id TEXT PRIMARY KEY NOT NULL,
    account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    action_type TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('pending', 'in_progress', 'completed', 'failed')),
    retry_count INTEGER NOT NULL DEFAULT 0,
    last_error TEXT,
    next_retry_at INTEGER,
    created_at INTEGER NOT NULL
);

CREATE INDEX idx_sync_queue_pending
    ON sync_queue(account_id, status, next_retry_at, created_at);
"#,
    },
    Migration {
        version: 2,
        name: "rules_tags_and_notifications",
        sql: r#"
CREATE TABLE mail_rules (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    account_id TEXT REFERENCES accounts(id) ON DELETE CASCADE,
    priority INTEGER NOT NULL DEFAULT 100,
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    match_mode TEXT NOT NULL CHECK (match_mode IN ('all', 'any')),
    stop_processing INTEGER NOT NULL DEFAULT 0 CHECK (stop_processing IN (0, 1)),
    conditions_json TEXT NOT NULL,
    actions_json TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE INDEX idx_mail_rules_execution
    ON mail_rules(enabled, priority ASC, created_at ASC);

CREATE TABLE tags (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL UNIQUE,
    color TEXT NOT NULL DEFAULT '#3b82f6'
);

CREATE TABLE message_tags (
    message_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    tag_id TEXT NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    PRIMARY KEY (message_id, tag_id)
);

CREATE INDEX idx_message_tags_tag_id ON message_tags(tag_id);

CREATE TABLE notification_settings (
    scope_id TEXT PRIMARY KEY NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    sound_enabled INTEGER NOT NULL DEFAULT 1 CHECK (sound_enabled IN (0, 1)),
    quiet_hours_enabled INTEGER NOT NULL DEFAULT 0 CHECK (quiet_hours_enabled IN (0, 1)),
    quiet_start_minute INTEGER NOT NULL DEFAULT 1380 CHECK (quiet_start_minute BETWEEN 0 AND 1439),
    quiet_end_minute INTEGER NOT NULL DEFAULT 420 CHECK (quiet_end_minute BETWEEN 0 AND 1439),
    scope_filter TEXT NOT NULL DEFAULT 'inbox_only' CHECK (scope_filter IN ('inbox_only', 'all_folders', 'important_only')),
    storm_threshold INTEGER NOT NULL DEFAULT 5 CHECK (storm_threshold >= 1),
    updated_at INTEGER NOT NULL
);
"#,
    },
    Migration {
        version: 3,
        name: "saved_searches",
        sql: r#"
CREATE TABLE saved_searches (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    account_id TEXT REFERENCES accounts(id) ON DELETE CASCADE,
    query TEXT NOT NULL,
    created_at INTEGER NOT NULL
);

CREATE INDEX idx_saved_searches_account
    ON saved_searches(account_id, name COLLATE NOCASE ASC);
"#,
    },
    Migration {
        version: 4,
        name: "templates_and_signatures",
        sql: r#"
CREATE TABLE reply_templates (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    account_id TEXT REFERENCES accounts(id) ON DELETE CASCADE,
    subject_prefix TEXT,
    body_html TEXT NOT NULL DEFAULT '',
    body_plain TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE INDEX idx_reply_templates_account
    ON reply_templates(account_id, name COLLATE NOCASE ASC);

CREATE TABLE signatures (
    id TEXT PRIMARY KEY NOT NULL,
    account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    body_html TEXT NOT NULL DEFAULT '',
    body_plain TEXT NOT NULL DEFAULT '',
    is_default_new INTEGER NOT NULL DEFAULT 0 CHECK (is_default_new IN (0, 1)),
    is_default_reply INTEGER NOT NULL DEFAULT 0 CHECK (is_default_reply IN (0, 1)),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE INDEX idx_signatures_account
    ON signatures(account_id, name COLLATE NOCASE ASC);
"#,
    },
    Migration {
        version: 5,
        name: "contacts_address_book",
        sql: r#"
CREATE TABLE contacts (
    id TEXT PRIMARY KEY NOT NULL,
    email TEXT NOT NULL UNIQUE COLLATE NOCASE,
    display_name TEXT NOT NULL DEFAULT '',
    company TEXT NOT NULL DEFAULT '',
    phone TEXT NOT NULL DEFAULT '',
    notes TEXT NOT NULL DEFAULT '',
    is_vip INTEGER NOT NULL DEFAULT 0 CHECK (is_vip IN (0, 1)),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE INDEX idx_contacts_name
    ON contacts(is_vip DESC, display_name COLLATE NOCASE ASC, email COLLATE NOCASE ASC);
"#,
    },
    Migration {
        version: 6,
        name: "calendar_events",
        sql: r#"
CREATE TABLE calendar_events (
    id TEXT PRIMARY KEY NOT NULL,
    account_id TEXT REFERENCES accounts(id) ON DELETE CASCADE,
    uid TEXT NOT NULL UNIQUE,
    summary TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    location TEXT NOT NULL DEFAULT '',
    organizer TEXT NOT NULL DEFAULT '',
    attendees_json TEXT NOT NULL DEFAULT '[]',
    start_ts INTEGER NOT NULL,
    end_ts INTEGER NOT NULL,
    all_day INTEGER NOT NULL DEFAULT 0 CHECK (all_day IN (0, 1)),
    status TEXT NOT NULL DEFAULT 'confirmed' CHECK (status IN ('confirmed', 'tentative', 'cancelled')),
    rsvp_status TEXT NOT NULL DEFAULT 'needs_action' CHECK (rsvp_status IN ('needs_action', 'accepted', 'tentative', 'declined')),
    source_message_id TEXT REFERENCES messages(id) ON DELETE SET NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE INDEX idx_calendar_events_range
    ON calendar_events(start_ts ASC, end_ts ASC);
"#,
    },
    Migration {
        version: 7,
        name: "tasks_and_notes",
        sql: r#"
CREATE TABLE tasks (
    id TEXT PRIMARY KEY NOT NULL,
    account_id TEXT REFERENCES accounts(id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL DEFAULT 'todo' CHECK (status IN ('todo', 'in_progress', 'done')),
    priority TEXT NOT NULL DEFAULT 'normal' CHECK (priority IN ('low', 'normal', 'high')),
    due_ts INTEGER,
    source_message_id TEXT REFERENCES messages(id) ON DELETE SET NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE INDEX idx_tasks_status_due
    ON tasks(status, due_ts ASC, created_at DESC);

CREATE TABLE notes (
    id TEXT PRIMARY KEY NOT NULL,
    account_id TEXT REFERENCES accounts(id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    content TEXT NOT NULL DEFAULT '',
    color TEXT NOT NULL DEFAULT '#334155',
    is_pinned INTEGER NOT NULL DEFAULT 0 CHECK (is_pinned IN (0, 1)),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE INDEX idx_notes_pinned_updated
    ON notes(is_pinned DESC, updated_at DESC);
"#,
    },
    Migration {
        version: 8,
        name: "favorites_and_quick_actions",
        sql: r#"
ALTER TABLE folders ADD COLUMN is_favorite INTEGER NOT NULL DEFAULT 0 CHECK (is_favorite IN (0, 1));

CREATE TABLE quick_actions (
    id TEXT PRIMARY KEY NOT NULL,
    account_id TEXT REFERENCES accounts(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    shortcut_slot INTEGER CHECK (shortcut_slot IS NULL OR (shortcut_slot BETWEEN 1 AND 9)),
    mark_read INTEGER CHECK (mark_read IS NULL OR mark_read IN (0, 1)),
    set_flagged INTEGER CHECK (set_flagged IS NULL OR set_flagged IN (0, 1)),
    move_to_folder_id TEXT REFERENCES folders(id) ON DELETE SET NULL,
    add_tag_name TEXT,
    delete_message INTEGER NOT NULL DEFAULT 0 CHECK (delete_message IN (0, 1)),
    created_at INTEGER NOT NULL
);

CREATE INDEX idx_quick_actions_order
    ON quick_actions(COALESCE(shortcut_slot, 99) ASC, name COLLATE NOCASE ASC);
"#,
    },
    Migration {
        version: 9,
        name: "watched_threads",
        sql: r#"
CREATE TABLE watched_threads (
    thread_id TEXT PRIMARY KEY NOT NULL,
    account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    subject TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL
);

CREATE INDEX idx_watched_threads_account
    ON watched_threads(account_id, created_at DESC);
"#,
    },
    Migration {
        version: 10,
        name: "folder_sort_order",
        sql: r#"
ALTER TABLE folders ADD COLUMN sort_order INTEGER NOT NULL DEFAULT 0;
"#,
    },
    Migration {
        version: 11,
        name: "attachments_fts",
        sql: r#"
CREATE VIRTUAL TABLE attachments_fts USING fts5(
    attachment_id UNINDEXED,
    message_id UNINDEXED,
    filename,
    content_text,
    tokenize='unicode61'
);

CREATE TRIGGER trg_attachments_ad AFTER DELETE ON attachments
BEGIN
    DELETE FROM attachments_fts WHERE attachment_id = old.id;
END;
"#,
    },
    Migration {
        version: 12,
        name: "oauth_provider_apps",
        sql: r#"
CREATE TABLE oauth_provider_apps (
    provider_id TEXT PRIMARY KEY NOT NULL,
    client_id TEXT NOT NULL,
    has_client_secret INTEGER NOT NULL DEFAULT 0 CHECK (has_client_secret IN (0, 1)),
    redirect_port INTEGER CHECK (redirect_port IS NULL OR (redirect_port BETWEEN 1 AND 65535)),
    updated_at INTEGER NOT NULL
);
"#,
    },
    Migration {
        version: 13,
        name: "mail_check_preferences",
        sql: r#"
ALTER TABLE notification_settings ADD COLUMN sync_interval_minutes INTEGER NOT NULL DEFAULT 5 CHECK(sync_interval_minutes BETWEEN 0 AND 1440);
ALTER TABLE notification_settings ADD COLUMN messages_per_folder INTEGER NOT NULL DEFAULT 500 CHECK(messages_per_folder BETWEEN 1 AND 10000);
"#,
    },
    Migration {
        version: 14,
        name: "notification_sound",
        sql: "ALTER TABLE notification_settings ADD COLUMN sound_file TEXT;",
    },
    Migration {
        version: 15,
        name: "message_substrings",
        sql: r#"
CREATE VIRTUAL TABLE message_fragments USING fts5(
    subject, from_addr, to_addrs, text_plain,
    tokenize='trigram'
);
INSERT INTO message_fragments(rowid, subject, from_addr, to_addrs, text_plain)
    SELECT rowid, subject, from_addr, to_addrs, text_plain FROM messages_fts;
DROP TRIGGER trg_messages_ad;
CREATE TRIGGER trg_messages_ad AFTER DELETE ON messages
BEGIN
    DELETE FROM message_fragments WHERE rowid = old.rowid;
    DELETE FROM messages_fts WHERE rowid = old.rowid;
END;
"#,
    },
    Migration {
        version: 16,
        name: "history_and_undo",
        sql: r#"
ALTER TABLE notification_settings ADD COLUMN download_all INTEGER NOT NULL DEFAULT 0 CHECK(download_all IN (0, 1));
ALTER TABLE notification_settings ADD COLUMN undo_send_seconds INTEGER NOT NULL DEFAULT 7 CHECK(undo_send_seconds BETWEEN 0 AND 60);
CREATE INDEX idx_pending_mail_deadline ON sync_queue(next_retry_at) WHERE action_type = 'send_email' AND status = 'pending';
"#,
    },
    Migration {
        version: 17,
        name: "template_recipients",
        sql: r#"
ALTER TABLE reply_templates ADD COLUMN to_recipients TEXT NOT NULL DEFAULT '';
ALTER TABLE reply_templates ADD COLUMN cc_recipients TEXT NOT NULL DEFAULT '';
"#,
    },
    Migration {
        version: 18,
        name: "reconcile_folder_moves",
        sql: r#"
ALTER TABLE messages ADD COLUMN awaiting_move INTEGER NOT NULL DEFAULT 0;
CREATE INDEX idx_messages_moved ON messages(folder_id, message_id_header) WHERE awaiting_move = 1;
"#,
    },
    Migration {
        version: 19,
        name: "crypto_support",
        sql: r#"
-- Crypto scheme: 0=none, 1=pgp, 2=smime
ALTER TABLE messages ADD COLUMN crypto_scheme INTEGER NOT NULL DEFAULT 0 CHECK (crypto_scheme IN (0, 1, 2));
ALTER TABLE messages ADD COLUMN is_signed INTEGER NOT NULL DEFAULT 0 CHECK (is_signed IN (0, 1));
ALTER TABLE messages ADD COLUMN is_encrypted INTEGER NOT NULL DEFAULT 0 CHECK (is_encrypted IN (0, 1));
-- Signature state: 0=not_signed, 1=unverified, 2=valid, 3=invalid
ALTER TABLE messages ADD COLUMN signature_state INTEGER NOT NULL DEFAULT 0 CHECK (signature_state IN (0, 1, 2, 3));
ALTER TABLE messages ADD COLUMN signature_summary TEXT NOT NULL DEFAULT '';

-- Decrypted content for message bodies (S/MIME/PGP decryption)
ALTER TABLE message_bodies ADD COLUMN text_plain_decrypted TEXT;
ALTER TABLE message_bodies ADD COLUMN text_html_decrypted TEXT;

-- Index for crypto queries
CREATE INDEX idx_messages_crypto ON messages(crypto_scheme, is_encrypted, is_signed);
"#,
    },
    Migration {
        version: 20,
        name: "account_crypto_settings",
        sql: r#"
-- Per-account crypto settings
ALTER TABLE accounts ADD COLUMN crypto_scheme INTEGER NOT NULL DEFAULT 0 CHECK (crypto_scheme IN (0, 1, 2));
ALTER TABLE accounts ADD COLUMN auto_sign INTEGER NOT NULL DEFAULT 0 CHECK (auto_sign IN (0, 1));
ALTER TABLE accounts ADD COLUMN auto_encrypt INTEGER NOT NULL DEFAULT 0 CHECK (auto_encrypt IN (0, 1));
ALTER TABLE accounts ADD COLUMN sign_cert_thumbprint TEXT;
ALTER TABLE accounts ADD COLUMN auto_decrypt INTEGER NOT NULL DEFAULT 1 CHECK (auto_decrypt IN (0, 1));
ALTER TABLE accounts ADD COLUMN auto_verify INTEGER NOT NULL DEFAULT 1 CHECK (auto_verify IN (0, 1));
"#,
    },
    Migration {
        version: 21,
        name: "paste_mode_and_sent_special_use",
        sql: r#"
ALTER TABLE notification_settings ADD COLUMN paste_plain_text INTEGER NOT NULL DEFAULT 0 CHECK(paste_plain_text IN (0, 1));
ALTER TABLE folders ADD COLUMN is_special_use INTEGER NOT NULL DEFAULT 0 CHECK(is_special_use IN (0, 1));
UPDATE folders
SET folder_type = 'sent'
WHERE folder_type = 'custom'
  AND name IN (
    'Отправленные', 'отправленные',
    'Отправленные элементы', 'отправленные элементы',
    'Отправленная почта', 'отправленная почта',
    'Отправленные сообщения', 'отправленные сообщения',
    'Sent', 'sent',
    'Sent Items', 'sent items',
    'Sent Mail', 'sent mail',
    'Sent Messages', 'sent messages'
  );
"#,
    },
    Migration {
        version: 22,
        name: "protected_mime_and_draft_options",
        sql: r#"
CREATE TABLE message_security (
    message_id TEXT PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    original_mime BLOB,
    draft_options TEXT,
    local_only INTEGER NOT NULL DEFAULT 0 CHECK(local_only IN (0,1))
);
"#,
    },
    Migration {
        version: 23,
        name: "discarded_draft_revisions",
        sql: r#"
CREATE TABLE discarded_draft_revisions (
    account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    message_id_header TEXT NOT NULL,
    discarded_at INTEGER NOT NULL DEFAULT (unixepoch()),
    PRIMARY KEY (account_id, message_id_header)
);
CREATE INDEX discarded_draft_age ON discarded_draft_revisions(discarded_at);
"#,
    },
];

/// Applies any pending schema migrations inside exclusive transactions.
pub fn run_migrations(conn: &mut Connection) -> CoreResult<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS schema_migrations (
            version INTEGER PRIMARY KEY NOT NULL,
            name TEXT NOT NULL,
            applied_at INTEGER NOT NULL DEFAULT (unixepoch())
        );
        "#,
    )?;

    let current_version: i64 = conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
        [],
        |row| row.get(0),
    )?;

    for migration in MIGRATIONS {
        if migration.version <= current_version {
            continue;
        }

        let tx = conn.transaction()?;
        tx.execute_batch(migration.sql).map_err(|err| {
            CoreError::Migration(format!(
                "migration v{} ({}) failed: {err}",
                migration.version, migration.name
            ))
        })?;
        tx.execute(
            "INSERT INTO schema_migrations (version, name) VALUES (?1, ?2)",
            rusqlite::params![migration.version, migration.name],
        )?;
        tx.commit()?;
    }

    Ok(())
}

/// Returns the highest applied schema migration version.
pub fn current_schema_version(conn: &Connection) -> CoreResult<i64> {
    let version = conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
        [],
        |row| row.get(0),
    )?;
    Ok(version)
}
