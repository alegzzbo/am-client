use std::str::FromStr;

use regex::RegexBuilder;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::core::db::folders::{get_folder, list_folders};
use crate::core::db::messages::{
    delete_message, get_message_detail, move_message_to_folder, save_message_full,
    set_message_flagged, set_message_read,
};
use crate::core::db::models::{
    FolderType, MessageDetail, NewAttachment, NewSyncQueueItem, UpsertMessage,
};
use crate::core::db::now_unix_secs;
use crate::core::db::sync_queue::enqueue_sync_action;
use crate::core::error::{CoreError, CoreResult};
use crate::core::sync::{
    CopyMessagePayload, DeleteMessagePayload, MoveMessagePayload, SetFlaggedPayload,
    SetReadPayload, SyncAction,
};

const RULE_COLUMNS: &str = "id, name, account_id, priority, enabled, match_mode, stop_processing, conditions_json, actions_json, created_at, updated_at";

/// Logical combinator for evaluating conditions inside a [`MailRule`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleMatchMode {
    All,
    Any,
}

impl RuleMatchMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Any => "any",
        }
    }
}

impl FromStr for RuleMatchMode {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "all" => Ok(Self::All),
            "any" => Ok(Self::Any),
            other => Err(CoreError::InvalidInput(format!(
                "unsupported rule match_mode: {other}"
            ))),
        }
    }
}

/// Filter predicate supported by `mail_rules` (SPEC.md §8).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum RuleCondition {
    FromEquals(String),
    FromContains(String),
    FromRegex(String),
    ToCcContains(String),
    SubjectContains(String),
    BodyContains(String),
    HasAttachments(bool),
    AccountId(String),
}

/// Action executed when a [`MailRule`] matches a message (SPEC.md §8).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RuleAction {
    MoveToFolder {
        folder_id: String,
    },
    CopyToFolder {
        folder_id: String,
    },
    MarkAsRead,
    SetFlag,
    AddTag {
        tag_name: String,
        #[serde(default)]
        color: Option<String>,
    },
    MoveToTrash,
    MoveToSpam,
    DeletePermanent,
    SuppressNotification,
    PlaySound { file: String },
}

/// Persisted mail filtering rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailRule {
    pub id: String,
    pub name: String,
    pub account_id: Option<String>,
    pub priority: i64,
    pub enabled: bool,
    pub match_mode: RuleMatchMode,
    pub stop_processing: bool,
    pub conditions: Vec<RuleCondition>,
    pub actions: Vec<RuleAction>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Input DTO for creating or updating a [`MailRule`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpsertMailRuleRequest {
    pub name: String,
    #[serde(default)]
    pub account_id: Option<String>,
    #[serde(default = "default_priority")]
    pub priority: i64,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub match_mode: RuleMatchMode,
    #[serde(default)]
    pub stop_processing: bool,
    pub conditions: Vec<RuleCondition>,
    pub actions: Vec<RuleAction>,
}

fn default_priority() -> i64 {
    100
}

fn default_true() -> bool {
    true
}

/// Persisted local tag/label applied to messages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tag {
    pub id: String,
    pub name: String,
    pub color: String,
}

/// Summary of applying rules to a single message.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleExecutionOutcome {
    pub matched_rule_ids: Vec<String>,
    pub suppress_notification: bool,
    pub sound_file: Option<String>,
    pub deleted: bool,
    pub moved_to_folder_id: Option<String>,
    pub tags_added: Vec<String>,
    pub actions_applied: usize,
}

/// Summary of running rules retroactively against an existing folder or account.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetroactiveRunReport {
    pub scanned_messages: usize,
    pub matched_messages: usize,
    pub actions_applied: usize,
}

// -----------------------------------------------------------------------------
// SQLite CRUD for mail_rules & tags
// -----------------------------------------------------------------------------

fn map_rule(row: &Row<'_>) -> rusqlite::Result<MailRule> {
    let mode_raw: String = row.get(5)?;
    let match_mode = RuleMatchMode::from_str(&mode_raw).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(5, rusqlite::types::Type::Text, Box::new(err))
    })?;
    let cond_json: String = row.get(7)?;
    let conditions: Vec<RuleCondition> = serde_json::from_str(&cond_json).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(7, rusqlite::types::Type::Text, Box::new(err))
    })?;
    let act_json: String = row.get(8)?;
    let actions: Vec<RuleAction> = serde_json::from_str(&act_json).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(8, rusqlite::types::Type::Text, Box::new(err))
    })?;

    Ok(MailRule {
        id: row.get(0)?,
        name: row.get(1)?,
        account_id: row.get(2)?,
        priority: row.get(3)?,
        enabled: row.get::<_, i64>(4)? != 0,
        match_mode,
        stop_processing: row.get::<_, i64>(6)? != 0,
        conditions,
        actions,
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
    })
}

fn validate_rule_request(req: &UpsertMailRuleRequest) -> CoreResult<()> {
    if req.name.trim().is_empty() {
        return Err(CoreError::InvalidInput("rule name cannot be empty".into()));
    }
    if req.conditions.is_empty() {
        return Err(CoreError::InvalidInput(
            "rule must contain at least one condition".into(),
        ));
    }
    if req.actions.is_empty() {
        return Err(CoreError::InvalidInput(
            "rule must contain at least one action".into(),
        ));
    }
    // Validate regex patterns eagerly so invalid rules cannot be saved.
    for cond in &req.conditions {
        if matches!(cond, RuleCondition::FromEquals(value) if !value.contains('@') || value.chars().any(char::is_whitespace)) {
            return Err(CoreError::InvalidInput("Введите полный адрес отправителя".into()));
        }
        if let RuleCondition::FromRegex(pattern) = cond {
            RegexBuilder::new(pattern)
                .case_insensitive(true)
                .size_limit(1 << 20)
                .build()
                .map_err(|err| {
                    CoreError::InvalidInput(format!("invalid from_regex pattern '{pattern}': {err}"))
                })?;
        }
    }
    Ok(())
}

pub fn create_rule(conn: &Connection, req: &UpsertMailRuleRequest) -> CoreResult<MailRule> {
    validate_rule_request(req)?;
    let id = Uuid::new_v4().to_string();
    let now = now_unix_secs();
    let cond_json = serde_json::to_string(&req.conditions)?;
    let act_json = serde_json::to_string(&req.actions)?;

    conn.execute(
        "INSERT INTO mail_rules (
            id, name, account_id, priority, enabled, match_mode, stop_processing,
            conditions_json, actions_json, created_at, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            id,
            req.name.trim(),
            req.account_id,
            req.priority,
            i64::from(req.enabled),
            req.match_mode.as_str(),
            i64::from(req.stop_processing),
            cond_json,
            act_json,
            now,
            now,
        ],
    )?;

    get_rule(conn, &id)
}

pub fn update_rule(
    conn: &Connection,
    rule_id: &str,
    req: &UpsertMailRuleRequest,
) -> CoreResult<MailRule> {
    validate_rule_request(req)?;
    let now = now_unix_secs();
    let cond_json = serde_json::to_string(&req.conditions)?;
    let act_json = serde_json::to_string(&req.actions)?;

    let affected = conn.execute(
        "UPDATE mail_rules SET
            name = ?2,
            account_id = ?3,
            priority = ?4,
            enabled = ?5,
            match_mode = ?6,
            stop_processing = ?7,
            conditions_json = ?8,
            actions_json = ?9,
            updated_at = ?10
         WHERE id = ?1",
        params![
            rule_id,
            req.name.trim(),
            req.account_id,
            req.priority,
            i64::from(req.enabled),
            req.match_mode.as_str(),
            i64::from(req.stop_processing),
            cond_json,
            act_json,
            now,
        ],
    )?;
    if affected == 0 {
        return Err(CoreError::NotFound(format!("mail_rule {rule_id}")));
    }
    get_rule(conn, rule_id)
}

pub fn get_rule(conn: &Connection, rule_id: &str) -> CoreResult<MailRule> {
    let sql = format!("SELECT {RULE_COLUMNS} FROM mail_rules WHERE id = ?1");
    conn.query_row(&sql, params![rule_id], map_rule)
        .optional()?
        .ok_or_else(|| CoreError::NotFound(format!("mail_rule {rule_id}")))
}

pub fn list_rules(conn: &Connection, account_id: Option<&str>) -> CoreResult<Vec<MailRule>> {
    let mut rules = Vec::new();
    match account_id {
        Some(acc_id) => {
            let sql = format!(
                "SELECT {RULE_COLUMNS} FROM mail_rules
                 WHERE account_id IS NULL OR account_id = ?1
                 ORDER BY priority ASC, created_at ASC, id ASC"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params![acc_id], map_rule)?;
            for row in rows {
                rules.push(row?);
            }
        }
        None => {
            let sql = format!(
                "SELECT {RULE_COLUMNS} FROM mail_rules
                 ORDER BY priority ASC, created_at ASC, id ASC"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map([], map_rule)?;
            for row in rows {
                rules.push(row?);
            }
        }
    }
    Ok(rules)
}

pub fn delete_rule(conn: &Connection, rule_id: &str) -> CoreResult<()> {
    let affected = conn.execute("DELETE FROM mail_rules WHERE id = ?1", params![rule_id])?;
    if affected == 0 {
        return Err(CoreError::NotFound(format!("mail_rule {rule_id}")));
    }
    Ok(())
}

pub fn add_tag_to_message(
    conn: &Connection,
    message_id: &str,
    tag_name: &str,
    color: Option<&str>,
) -> CoreResult<Tag> {
    let clean_name = tag_name.trim();
    if clean_name.is_empty() {
        return Err(CoreError::InvalidInput("tag name cannot be empty".into()));
    }
    let candidate_id = Uuid::new_v4().to_string();
    let tag_color = color
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("#3b82f6");

    conn.execute(
        "INSERT OR IGNORE INTO tags (id, name, color) VALUES (?1, ?2, ?3)",
        params![candidate_id, clean_name, tag_color],
    )?;

    let tag: Tag = conn.query_row(
        "SELECT id, name, color FROM tags WHERE name = ?1",
        params![clean_name],
        |row| {
            Ok(Tag {
                id: row.get(0)?,
                name: row.get(1)?,
                color: row.get(2)?,
            })
        },
    )?;

    conn.execute(
        "INSERT OR IGNORE INTO message_tags (message_id, tag_id) VALUES (?1, ?2)",
        params![message_id, tag.id],
    )?;

    Ok(tag)
}

pub fn list_message_tags(conn: &Connection, message_id: &str) -> CoreResult<Vec<Tag>> {
    let mut stmt = conn.prepare(
        "SELECT t.id, t.name, t.color
         FROM tags t
         JOIN message_tags mt ON mt.tag_id = t.id
         WHERE mt.message_id = ?1
         ORDER BY t.name COLLATE NOCASE ASC",
    )?;
    let rows = stmt.query_map(params![message_id], |row| {
        Ok(Tag {
            id: row.get(0)?,
            name: row.get(1)?,
            color: row.get(2)?,
        })
    })?;
    let mut tags = Vec::new();
    for row in rows {
        tags.push(row?);
    }
    Ok(tags)
}

// -----------------------------------------------------------------------------
// Condition Evaluation & Action Execution
// -----------------------------------------------------------------------------

/// Evaluates whether `rule` matches the given [`MessageDetail`].
pub fn evaluate_rule(rule: &MailRule, detail: &MessageDetail) -> CoreResult<bool> {
    if !rule.enabled || rule.conditions.is_empty() {
        return Ok(false);
    }
    if let Some(ref scoped_acc) = rule.account_id {
        if scoped_acc != &detail.header.account_id {
            return Ok(false);
        }
    }

    match rule.match_mode {
        RuleMatchMode::All => {
            for cond in &rule.conditions {
                if !evaluate_condition(cond, detail)? {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        RuleMatchMode::Any => {
            for cond in &rule.conditions {
                if evaluate_condition(cond, detail)? {
                    return Ok(true);
                }
            }
            Ok(false)
        }
    }
}

fn evaluate_condition(cond: &RuleCondition, detail: &MessageDetail) -> CoreResult<bool> {
    let hdr = &detail.header;
    match cond {
        RuleCondition::FromEquals(address) => {
            let sender = extract_angle_email(&hdr.from_addr).unwrap_or(&hdr.from_addr);
            Ok(sender.trim().eq_ignore_ascii_case(address.trim()))
        }
        RuleCondition::FromContains(needle) => Ok(contains_ci(&hdr.from_addr, needle)),
        RuleCondition::FromRegex(pattern) => {
            let re = RegexBuilder::new(pattern)
                .case_insensitive(true)
                .size_limit(1 << 20)
                .build()
                .map_err(|err| {
                    CoreError::InvalidInput(format!("invalid from_regex '{pattern}': {err}"))
                })?;
            if re.is_match(&hdr.from_addr) {
                return Ok(true);
            }
            if let Some(bare) = extract_angle_email(&hdr.from_addr) {
                return Ok(re.is_match(bare));
            }
            Ok(false)
        }
        RuleCondition::ToCcContains(needle) => {
            Ok(contains_ci(&hdr.to_addrs_json, needle) || contains_ci(&hdr.cc_addrs_json, needle))
        }
        RuleCondition::SubjectContains(needle) => Ok(contains_ci(&hdr.subject, needle)),
        RuleCondition::BodyContains(needle) => {
            let plain = detail
                .body
                .as_ref()
                .and_then(|b| b.text_plain.as_deref())
                .unwrap_or("");
            let html = detail
                .body
                .as_ref()
                .and_then(|b| b.text_html_sanitized.as_deref())
                .unwrap_or("");
            Ok(contains_ci(plain, needle) || contains_ci(html, needle))
        }
        RuleCondition::HasAttachments(expected) => Ok(hdr.has_attachments == *expected),
        RuleCondition::AccountId(account_id) => Ok(hdr.account_id == *account_id),
    }
}

fn extract_angle_email(from_addr: &str) -> Option<&str> {
    let start = from_addr.rfind('<')? + 1;
    let end = from_addr[start..].find('>')? + start;
    let candidate = from_addr[start..end].trim();
    (!candidate.is_empty()).then_some(candidate)
}

fn contains_ci(haystack: &str, needle: &str) -> bool {
    let trimmed = needle.trim();
    if trimmed.is_empty() {
        return false;
    }
    haystack.to_lowercase().contains(&trimmed.to_lowercase())
}

/// Applies an ordered list of rules to a persisted message inside an open SQLite connection/transaction.
pub fn apply_rules_to_message(
    conn: &Connection,
    rules: &[MailRule],
    message_id: &str,
) -> CoreResult<RuleExecutionOutcome> {
    let mut outcome = RuleExecutionOutcome::default();

    for rule in rules {
        if outcome.deleted {
            break;
        }
        let detail = get_message_detail(conn, message_id)?;
        if !evaluate_rule(rule, &detail)? {
            continue;
        }

        outcome.matched_rule_ids.push(rule.id.clone());

        for action in &rule.actions {
            if outcome.deleted {
                break;
            }
            apply_single_action(conn, message_id, action, &mut outcome)?;
        }

        if rule.stop_processing {
            break;
        }
    }

    Ok(outcome)
}

fn enqueue_rule_sync(conn: &Connection, account_id: &str, action: &SyncAction) -> CoreResult<()> {
    enqueue_sync_action(
        conn,
        &NewSyncQueueItem {
            id: None,
            account_id: account_id.to_owned(),
            action_type: action.action_type().to_owned(),
            payload_json: action.to_payload_json()?,
            next_retry_at: None,
            created_at: None,
        },
    )?;
    Ok(())
}

fn apply_single_action(
    conn: &Connection,
    message_id: &str,
    action: &RuleAction,
    outcome: &mut RuleExecutionOutcome,
) -> CoreResult<()> {
    let detail = get_message_detail(conn, message_id)?;
    let header = &detail.header;
    let current_folder = get_folder(conn, &header.folder_id)?;

    match action {
        RuleAction::MoveToFolder { folder_id } => {
            if folder_id != &header.folder_id {
                let target_folder = get_folder(conn, folder_id)?;
                if target_folder.account_id != header.account_id {
                    return Ok(());
                }
                move_message_to_folder(conn, message_id, folder_id, None)?;
                if let Some(uid) = header.remote_uid.and_then(|u| u32::try_from(u).ok()) {
                    enqueue_rule_sync(
                        conn,
                        &header.account_id,
                        &SyncAction::MoveMessage(MoveMessagePayload {
                            from_folder_remote: current_folder.remote_name,
                            to_folder_remote: target_folder.remote_name,
                            remote_uid: uid,
                        }),
                    )?;
                }
                outcome.moved_to_folder_id = Some(folder_id.clone());
                outcome.actions_applied += 1;
            }
        }
        RuleAction::CopyToFolder { folder_id } => {
            if folder_id != &header.folder_id {
                let target_folder = get_folder(conn, folder_id)?;
                if target_folder.account_id != header.account_id {
                    return Ok(());
                }
                let copy_upsert = UpsertMessage {
                    id: None,
                    account_id: header.account_id.clone(),
                    folder_id: target_folder.id.clone(),
                    remote_uid: None,
                    message_id_header: header.message_id_header.clone(),
                    in_reply_to: header.in_reply_to.clone(),
                    references_header: header.references_header.clone(),
                    thread_id: header.thread_id.clone(),
                    subject: header.subject.clone(),
                    from_addr: header.from_addr.clone(),
                    to_addrs_json: header.to_addrs_json.clone(),
                    cc_addrs_json: header.cc_addrs_json.clone(),
                    date_ts: header.date_ts,
                    snippet: header.snippet.clone(),
                    is_read: header.is_read,
                    is_flagged: header.is_flagged,
                    is_pinned: header.is_pinned,
                    snoozed_until_ts: header.snoozed_until_ts,
                    has_attachments: header.has_attachments,
                    raw_size: header.raw_size,
                    // Copy crypto fields
                    crypto_scheme: header.crypto_scheme,
                    is_signed: header.is_signed,
                    is_encrypted: header.is_encrypted,
                    signature_state: header.signature_state,
                    signature_summary: header.signature_summary.clone(),
                };
                let new_atts: Vec<NewAttachment> = detail
                    .attachments
                    .iter()
                    .map(|a| NewAttachment {
                        id: None,
                        filename: a.filename.clone(),
                        content_type: a.content_type.clone(),
                        size_bytes: a.size_bytes,
                        content_id: a.content_id.clone(),
                        local_path: a.local_path.clone(),
                        is_downloaded: a.is_downloaded,
                    })
                    .collect();
                save_message_full(
                    conn,
                    &copy_upsert,
                    detail.body.as_ref().and_then(|b| b.text_plain.as_deref()),
                    detail
                        .body
                        .as_ref()
                        .and_then(|b| b.text_html_sanitized.as_deref()),
                    detail.body.as_ref().and_then(|b| b.text_plain_decrypted.as_deref()),
                    detail.body.as_ref().and_then(|b| b.text_html_decrypted.as_deref()),
                    &new_atts,
                )?;
                if let Some(uid) = header.remote_uid.and_then(|u| u32::try_from(u).ok()) {
                    enqueue_rule_sync(
                        conn,
                        &header.account_id,
                        &SyncAction::CopyMessage(CopyMessagePayload {
                            from_folder_remote: current_folder.remote_name,
                            to_folder_remote: target_folder.remote_name,
                            remote_uid: uid,
                        }),
                    )?;
                }
                outcome.actions_applied += 1;
            }
        }
        RuleAction::MarkAsRead => {
            if !header.is_read {
                set_message_read(conn, message_id, true)?;
                if let Some(uid) = header.remote_uid.and_then(|u| u32::try_from(u).ok()) {
                    enqueue_rule_sync(
                        conn,
                        &header.account_id,
                        &SyncAction::SetRead(SetReadPayload {
                            folder_remote: current_folder.remote_name,
                            remote_uid: uid,
                            is_read: true,
                        }),
                    )?;
                }
                outcome.actions_applied += 1;
            }
        }
        RuleAction::SetFlag => {
            if !header.is_flagged {
                set_message_flagged(conn, message_id, true)?;
                if let Some(uid) = header.remote_uid.and_then(|u| u32::try_from(u).ok()) {
                    enqueue_rule_sync(
                        conn,
                        &header.account_id,
                        &SyncAction::SetFlagged(SetFlaggedPayload {
                            folder_remote: current_folder.remote_name,
                            remote_uid: uid,
                            is_flagged: true,
                        }),
                    )?;
                }
                outcome.actions_applied += 1;
            }
        }
        RuleAction::AddTag { tag_name, color } => {
            let tag = add_tag_to_message(conn, message_id, tag_name, color.as_deref())?;
            outcome.tags_added.push(tag.name);
            outcome.actions_applied += 1;
        }
        RuleAction::MoveToSpam => {
            if matches!(current_folder.folder_type, FolderType::Inbox | FolderType::Custom) {
                if let Some(spam) = list_folders(conn, &header.account_id)?.into_iter()
                    .find(|f| f.folder_type == FolderType::Spam)
                {
                    apply_single_action(conn, message_id,
                        &RuleAction::MoveToFolder { folder_id: spam.id }, outcome)?;
                }
            }
        }
        RuleAction::MoveToTrash => {
            let folders = list_folders(conn, &header.account_id)?;
            if let Some(trash) = folders
                .into_iter()
                .find(|f| f.folder_type == FolderType::Trash)
            {
                if current_folder.folder_type != FolderType::Trash && trash.id != header.folder_id {
                    move_message_to_folder(conn, message_id, &trash.id, None)?;
                    if let Some(uid) = header.remote_uid.and_then(|u| u32::try_from(u).ok()) {
                        enqueue_rule_sync(
                            conn,
                            &header.account_id,
                            &SyncAction::MoveMessage(MoveMessagePayload {
                                from_folder_remote: current_folder.remote_name,
                                to_folder_remote: trash.remote_name,
                                remote_uid: uid,
                            }),
                        )?;
                    }
                    outcome.moved_to_folder_id = Some(trash.id);
                    outcome.actions_applied += 1;
                }
            }
        }
        RuleAction::DeletePermanent => {
            let remote_uid = header.remote_uid;
            let account_id = header.account_id.clone();
            delete_message(conn, message_id)?;
            if let Some(uid) = remote_uid.and_then(|u| u32::try_from(u).ok()) {
                enqueue_rule_sync(
                    conn,
                    &account_id,
                    &SyncAction::DeleteMessage(DeleteMessagePayload {
                        folder_remote: current_folder.remote_name,
                        remote_uid: uid,
                    }),
                )?;
            }
            outcome.deleted = true;
            outcome.actions_applied += 1;
        }
        RuleAction::PlaySound { file } => {
            if outcome.sound_file.is_none() && !file.is_empty() {
                outcome.sound_file = Some(file.clone());
                outcome.actions_applied += 1;
            }
        }
        RuleAction::SuppressNotification => {
            outcome.suppress_notification = true;
            outcome.actions_applied += 1;
        }
    }

    Ok(())
}

/// Runs rules retroactively against all existing messages in a folder (or entire account).
pub fn run_rules_retroactively(
    conn: &Connection,
    account_id: &str,
    folder_id: Option<&str>,
    rule_id: Option<&str>,
) -> CoreResult<RetroactiveRunReport> {
    let rules = match rule_id {
        Some(id) => vec![get_rule(conn, id)?],
        None => list_rules(conn, Some(account_id))?
            .into_iter()
            .filter(|r| r.enabled)
            .collect(),
    };

    if rules.is_empty() {
        return Ok(RetroactiveRunReport::default());
    }

    let message_ids: Vec<String> = match folder_id {
        Some(fid) => {
            let mut stmt = conn.prepare(
                "SELECT id FROM messages WHERE account_id = ?1 AND folder_id = ?2 ORDER BY date_ts DESC",
            )?;
            let rows = stmt.query_map(params![account_id, fid], |r| r.get(0))?;
            let mut ids = Vec::new();
            for r in rows {
                ids.push(r?);
            }
            ids
        }
        None => {
            let mut stmt = conn
                .prepare("SELECT id FROM messages WHERE account_id = ?1 ORDER BY date_ts DESC")?;
            let rows = stmt.query_map(params![account_id], |r| r.get(0))?;
            let mut ids = Vec::new();
            for r in rows {
                ids.push(r?);
            }
            ids
        }
    };

    let mut report = RetroactiveRunReport {
        scanned_messages: message_ids.len(),
        ..Default::default()
    };

    for msg_id in message_ids {
        let outcome = apply_rules_to_message(conn, &rules, &msg_id)?;
        if !outcome.matched_rule_ids.is_empty() {
            report.matched_messages += 1;
            report.actions_applied += outcome.actions_applied;
        }
    }

    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::{
        RuleAction, RuleCondition, RuleMatchMode, UpsertMailRuleRequest, apply_rules_to_message,
        create_rule, delete_rule, list_message_tags, list_rules, run_rules_retroactively,
        update_rule,
    };
    use crate::core::db::Database;
    use crate::core::db::accounts::create_account;
    use crate::core::db::folders::upsert_folder;
    use crate::core::db::messages::{get_message_header, list_messages, save_message_full};
    use crate::core::db::models::{
        AuthType, FolderType, MessageListFilter, NewAccount, NewFolder, UpsertMessage,
    };
    use crate::core::db::sync_queue::list_sync_items;
    use crate::core::error::CoreError;

    #[test]
    fn rules_priority_stop_processing_all_actions_and_retroactive_run() {
        let db = Database::open_in_memory().expect("db");

        db.with_tx(|tx| {
            let acc = create_account(
                tx,
                &NewAccount {
                    id: None,
                    email: "rules@company.ru".to_owned(),
                    display_name: "Rules".to_owned(),
                    imap_host: "imap.company.ru".to_owned(),
                    imap_port: 993,
                    smtp_host: "smtp.company.ru".to_owned(),
                    smtp_port: 465,
                    auth_type: AuthType::Password,
                    credential_ref: "account:rules".to_owned(),
                    created_at: Some(100),
                    crypto_scheme: Some(0),
                    auto_sign: Some(false),
                    auto_encrypt: Some(false),
                    sign_cert_thumbprint: None,
                    auto_decrypt: Some(false),
                    auto_verify: Some(false),
                },
            )?;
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
            let billing = upsert_folder(
                tx,
                &NewFolder {
                    id: None,
                    account_id: acc.id.clone(),
                    name: "Billing".to_owned(),
                    remote_name: "Billing".to_owned(),
                    folder_type: FolderType::Custom,
                    unread_count: 0,
                    uid_validity: Some(2),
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
                    uid_validity: Some(3),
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
                    uid_validity: Some(4),
                    last_synced_uid: 0,
                },
            )?;

            // Invalid regex rejected on create.
            assert!(matches!(
                create_rule(
                    tx,
                    &UpsertMailRuleRequest {
                        name: "Bad regex".to_owned(),
                        account_id: None,
                        priority: 1,
                        enabled: true,
                        match_mode: RuleMatchMode::All,
                        stop_processing: false,
                        conditions: vec![RuleCondition::FromRegex("[unclosed".to_owned())],
                        actions: vec![RuleAction::MarkAsRead],
                    }
                ),
                Err(CoreError::InvalidInput(_))
            ));

            // Rule 1 (priority 10): ALL conditions + copy + tag + flag + suppress + stop_processing.
            let r1 = create_rule(
                tx,
                &UpsertMailRuleRequest {
                    name: "Счета".to_owned(),
                    account_id: Some(acc.id.clone()),
                    priority: 10,
                    enabled: true,
                    match_mode: RuleMatchMode::All,
                    stop_processing: true,
                    conditions: vec![
                        RuleCondition::FromRegex(r"@billing\.vendor\.ru$".to_owned()),
                        RuleCondition::SubjectContains("счет".to_owned()),
                        RuleCondition::BodyContains("оплата".to_owned()),
                        RuleCondition::HasAttachments(true),
                        RuleCondition::AccountId(acc.id.clone()),
                    ],
                    actions: vec![
                        RuleAction::CopyToFolder {
                            folder_id: archive.id.clone(),
                        },
                        RuleAction::MoveToFolder {
                            folder_id: billing.id.clone(),
                        },
                        RuleAction::SetFlag,
                        RuleAction::AddTag {
                            tag_name: "Бухгалтерия".to_owned(),
                            color: Some("#10b981".to_owned()),
                        },
                        RuleAction::SuppressNotification,
                        RuleAction::PlaySound { file: "alert.wav".into() },
                    ],
                },
            )?;

            // Rule 2 (priority 20): would delete if Rule 1 did not have stop_processing = true!
            let r2 = create_rule(
                tx,
                &UpsertMailRuleRequest {
                    name: "Fallback trash".to_owned(),
                    account_id: None,
                    priority: 20,
                    enabled: true,
                    match_mode: RuleMatchMode::Any,
                    stop_processing: false,
                    conditions: vec![
                        RuleCondition::FromContains("spammer@".to_owned()),
                        RuleCondition::SubjectContains("счет".to_owned()),
                    ],
                    actions: vec![RuleAction::MoveToTrash, RuleAction::MarkAsRead],
                },
            )?;

            let msg = save_message_full(
                tx,
                &UpsertMessage {
                    id: None,
                    account_id: acc.id.clone(),
                    folder_id: inbox.id.clone(),
                    remote_uid: Some(55),
                    message_id_header: Some("<inv@billing.vendor.ru>".to_owned()),
                    in_reply_to: None,
                    references_header: None,
                    thread_id: Some("t-inv".to_owned()),
                    subject: "Счет №42".to_owned(),
                    from_addr: "Bot <bot@billing.vendor.ru>".to_owned(),
                    to_addrs_json: r#"[{"email":"rules@company.ru"}]"#.to_owned(),
                    cc_addrs_json: "[]".to_owned(),
                    date_ts: 1_797_500_000,
                    snippet: "Оплата до пятницы".to_owned(),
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
                Some("Требуется оплата счета №42."),
                None,
                None,
                None,
                &[],
            )?;

            let rules = list_rules(tx, Some(&acc.id))?;
            assert_eq!(rules.len(), 2);
            assert_eq!(rules[0].id, r1.id);

            let outcome = apply_rules_to_message(tx, &rules, &msg.header.id)?;
            assert_eq!(outcome.matched_rule_ids, vec![r1.id.clone()]);
            assert!(outcome.suppress_notification);
            assert_eq!(outcome.sound_file.as_deref(), Some("alert.wav"));
            assert!(!outcome.deleted);
            assert_eq!(outcome.moved_to_folder_id.as_deref(), Some(billing.id.as_str()));
            assert_eq!(outcome.tags_added, vec!["Бухгалтерия".to_owned()]);

            let after = get_message_header(tx, &msg.header.id)?;
            assert_eq!(after.folder_id, billing.id);
            assert!(after.is_flagged);
            assert_eq!(list_message_tags(tx, &msg.header.id)?.len(), 1);
            // Copy created a message in Archive too!
            assert_eq!(
                list_messages(tx, &archive.id, &MessageListFilter::default())?.len(),
                1
            );

            // Sync queue received copy_message + move_message + set_flag (for remote_uid 55).
            let queued = list_sync_items(tx, &acc.id, 20)?;
            assert!(queued.iter().any(|q| q.action_type == "copy_message"));
            assert!(queued.iter().any(|q| q.action_type == "move_message"));

            // Retroactive run with r2 on another message in inbox matching `spammer@`.
            let spam_msg = save_message_full(
                tx,
                &UpsertMessage {
                    id: None,
                    account_id: acc.id.clone(),
                    folder_id: inbox.id.clone(),
                    remote_uid: Some(56),
                    message_id_header: None,
                    in_reply_to: None,
                    references_header: None,
                    thread_id: None,
                    subject: "Promo".to_owned(),
                    from_addr: "spammer@ads.test".to_owned(),
                    to_addrs_json: "[]".to_owned(),
                    cc_addrs_json: "[]".to_owned(),
                    date_ts: 1_797_500_010,
                    snippet: "buy now".to_owned(),
                    is_read: false,
                    is_flagged: false,
                    is_pinned: false,
                    snoozed_until_ts: None,
                    has_attachments: false,
                    raw_size: 120,
                    crypto_scheme: 0,
                    is_signed: false,
                    is_encrypted: false,
                    signature_state: 0,
                    signature_summary: String::new(),
                },
                Some("buy now"),
                None,
                None,
                None,
                &[],
            )?;

            let retro = run_rules_retroactively(tx, &acc.id, Some(&inbox.id), Some(&r2.id))?;
            assert_eq!(retro.scanned_messages, 1);
            assert_eq!(retro.matched_messages, 1);
            let moved_spam = get_message_header(tx, &spam_msg.header.id)?;
            assert_eq!(moved_spam.folder_id, trash.id);
            assert!(moved_spam.is_read);

            // Update & delete rule CRUD.
            let upd = update_rule(
                tx,
                &r2.id,
                &UpsertMailRuleRequest {
                    name: "Updated Rule".to_owned(),
                    account_id: None,
                    priority: 50,
                    enabled: false,
                    match_mode: RuleMatchMode::Any,
                    stop_processing: false,
                    conditions: vec![RuleCondition::ToCcContains("team@".to_owned())],
                    actions: vec![RuleAction::DeletePermanent],
                },
            )?;
            assert_eq!(upd.name, "Updated Rule");
            assert!(!upd.enabled);
            delete_rule(tx, &r2.id)?;
            assert_eq!(list_rules(tx, Some(&acc.id))?.len(), 1);
            Ok(())
        })
        .expect("rules engine test");
    }
}
