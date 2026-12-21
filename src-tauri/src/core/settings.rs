//! Portable JSON preferences. Never include secrets, keyring references or message data.
use std::collections::HashMap;

use rusqlite::{params, Connection};
use serde::Deserialize;
use serde_json::{json, Value};

use super::db::models::{AuthType, FolderType};
use super::db::{accounts, folders, quick_actions, tags, templates};
use super::error::{CoreError, CoreResult};
use super::notifications::{self, NotificationSettings};
use super::rules::{self, RuleAction, RuleCondition};

#[derive(Deserialize)]
pub(super) struct Profile {
    pub id: String,
    pub email: String,
    pub display_name: String,
    pub imap_host: String,
    pub imap_port: u16,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub auth_type: AuthType,
}

#[derive(Deserialize)]
pub(super) struct Folder {
    id: String,
    pub account_id: String,
    pub remote_name: String,
    // Absent in settings JSON exported by 0.1.10.
    pub name: Option<String>,
    pub folder_type: Option<FolderType>,
    is_favorite: bool,
    sort_order: i64,
}

#[derive(Deserialize)]
pub struct Settings {
    format: String,
    #[serde(default)]
    pub sounds: HashMap<String, String>,
    pub(super) accounts: Vec<Profile>,
    pub(super) folders: Vec<Folder>,
    preferences: NotificationSettings,
    rules: Vec<rules::UpsertMailRuleRequest>,
    templates: Vec<templates::SaveReplyTemplate>,
    signatures: Vec<templates::SaveSignature>,
    actions: Vec<quick_actions::SaveQuickAction>,
    searches: Vec<tags::NewSavedSearch>,
}

pub fn export(conn: &Connection) -> CoreResult<Value> {
    let mut profiles = Vec::new();
    let mut mailboxes = Vec::new();
    for a in accounts::list_accounts(conn)? {
        profiles.push(json!({
            "id": a.id, "email": a.email, "display_name": a.display_name,
            "imap_host": a.imap_host, "imap_port": a.imap_port,
            "smtp_host": a.smtp_host, "smtp_port": a.smtp_port, "auth_type": a.auth_type
        }));
        for f in folders::list_folders(conn, &a.id)? {
            mailboxes.push(json!({
                "id": f.id, "account_id": f.account_id, "remote_name": f.remote_name,
                "name": f.name, "folder_type": f.folder_type,
                "is_favorite": f.is_favorite, "sort_order": f.sort_order
            }));
        }
    }
    Ok(json!({
        "format": "am-client-settings-v1",
        "accounts": profiles, "folders": mailboxes,
        "preferences": notifications::get_notification_settings(conn, Some("global"))?,
        "rules": rules::list_rules(conn, None)?,
        "templates": templates::list_reply_templates(conn, None)?,
        "signatures": templates::list_signatures(conn, None)?,
        "actions": quick_actions::list_quick_actions(conn, None)?,
        "searches": tags::list_saved_searches(conn, None)?
    }))
}

fn remap(id: &mut Option<String>, map: &HashMap<String, String>) -> CoreResult<()> {
    if let Some(value) = id {
        *value = map.get(value).cloned().ok_or_else(|| {
            CoreError::InvalidInput(
                "Не найден ящик или папка. Подключите ящики и выполните синхронизацию.".into(),
            )
        })?;
    }
    Ok(())
}

/// Run inside a single transaction. Match by mailbox and name, never trust imported row IDs.
pub fn import(conn: &Connection, file: Settings) -> CoreResult<()> {
    if file.format != "am-client-settings-v1" || file.preferences.scope_id != "global" {
        return Err(CoreError::InvalidInput(
            "Неизвестный формат настроек".into(),
        ));
    }
    let accounts = accounts::list_accounts(conn)?;
    let mut ids = HashMap::new();
    let mut folder_ids = HashMap::new();
    for profile in file.accounts {
        let Some(local) = accounts
            .iter()
            .find(|a| a.email.eq_ignore_ascii_case(&profile.email))
        else {
            return Err(CoreError::InvalidInput(format!(
                "Добавьте ящик {} из файла настроек, затем повторите импорт.",
                profile.email
            )));
        };
        let available = folders::list_folders(conn, &local.id)?;
        for folder in file.folders.iter().filter(|f| f.account_id == profile.id) {
            if let Some(target) = available
                .iter()
                .find(|f| f.remote_name == folder.remote_name)
            {
                folder_ids.insert(folder.id.clone(), target.id.clone());
                conn.execute(
                    "UPDATE folders SET is_favorite=?1, sort_order=?2 WHERE id=?3",
                    params![folder.is_favorite, folder.sort_order, target.id],
                )?;
            }
        }
        ids.insert(profile.id, local.id.clone());
    }
    notifications::save_notification_settings(conn, &file.preferences)?;
    let existing = templates::list_reply_templates(conn, None)?;
    for mut item in file.templates {
        remap(&mut item.account_id, &ids)?;
        item.id = existing
            .iter()
            .find(|v| v.account_id == item.account_id && v.name == item.name)
            .map(|v| v.id.clone());
        templates::upsert_reply_template(conn, &item)?;
    }
    let existing = templates::list_signatures(conn, None)?;
    for mut item in file.signatures {
        item.account_id = ids
            .get(&item.account_id)
            .cloned()
            .ok_or_else(|| CoreError::InvalidInput("Не найден ящик подписи".into()))?;
        item.id = existing
            .iter()
            .find(|v| v.account_id == item.account_id && v.name == item.name)
            .map(|v| v.id.clone());
        templates::upsert_signature(conn, &item)?;
    }
    let existing = quick_actions::list_quick_actions(conn, None)?;
    for mut item in file.actions {
        remap(&mut item.account_id, &ids)?;
        remap(&mut item.move_to_folder_id, &folder_ids)?;
        item.id = existing
            .iter()
            .find(|v| v.account_id == item.account_id && v.name == item.name)
            .map(|v| v.id.clone());
        quick_actions::upsert_quick_action(conn, &item)?;
    }
    let existing = rules::list_rules(conn, None)?;
    for mut item in file.rules {
        remap(&mut item.account_id, &ids)?;
        for condition in &mut item.conditions {
            if let RuleCondition::AccountId(id) = condition {
                *id = ids
                    .get(id)
                    .cloned()
                    .ok_or_else(|| CoreError::InvalidInput("Не найден ящик правила".into()))?;
            }
        }
        for action in &mut item.actions {
            if let RuleAction::MoveToFolder { folder_id } | RuleAction::CopyToFolder { folder_id } =
                action
            {
                *folder_id = folder_ids.get(folder_id).cloned().ok_or_else(|| {
                    CoreError::InvalidInput(format!("Не найдена папка правила «{}»", item.name))
                })?;
            }
        }
        if let Some(prev) = existing
            .iter()
            .find(|v| v.account_id == item.account_id && v.name == item.name)
        {
            rules::update_rule(conn, &prev.id, &item)?;
        } else {
            rules::create_rule(conn, &item)?;
        }
    }
    let existing = tags::list_saved_searches(conn, None)?;
    for mut item in file.searches {
        remap(&mut item.account_id, &ids)?;
        if let Some(prev) = existing
            .iter()
            .find(|v| v.account_id == item.account_id && v.name == item.name)
        {
            conn.execute(
                "UPDATE saved_searches SET query=?1 WHERE id=?2",
                params![item.query, prev.id],
            )?;
        } else {
            tags::create_saved_search(conn, &item)?;
        }
    }
    Ok(())
}
