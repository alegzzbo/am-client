use tauri::{AppHandle, State};

use crate::commands::AppState;
use crate::commands::dto::CommandError;
use crate::commands::events::TauriEventSink;
use crate::core::notifications::NotificationSettings;
use crate::core::rules::{MailRule, RetroactiveRunReport, Tag, UpsertMailRuleRequest};
use crate::core::service::RunRulesRequest;
use crate::tray::show_and_focus_main_window;

#[tauri::command]
pub async fn list_mail_rules(
    state: State<'_, AppState>,
    account_id: Option<String>,
) -> Result<Vec<MailRule>, CommandError> {
    state
        .service
        .list_mail_rules(account_id)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn create_mail_rule(
    state: State<'_, AppState>,
    request: UpsertMailRuleRequest,
) -> Result<MailRule, CommandError> {
    state
        .service
        .create_mail_rule(request)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn update_mail_rule(
    state: State<'_, AppState>,
    rule_id: String,
    request: UpsertMailRuleRequest,
) -> Result<MailRule, CommandError> {
    state
        .service
        .update_mail_rule(&rule_id, request)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn delete_mail_rule(
    state: State<'_, AppState>,
    rule_id: String,
) -> Result<(), CommandError> {
    state
        .service
        .delete_mail_rule(&rule_id)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn run_mail_rules(
    app: AppHandle,
    state: State<'_, AppState>,
    request: RunRulesRequest,
) -> Result<RetroactiveRunReport, CommandError> {
    let sink = TauriEventSink::new(app);
    state
        .service
        .run_mail_rules(request, &sink)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn list_message_tags(
    state: State<'_, AppState>,
    message_id: String,
) -> Result<Vec<Tag>, CommandError> {
    state
        .service
        .list_message_tags(&message_id)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn get_notification_settings(
    state: State<'_, AppState>,
    scope_id: Option<String>,
) -> Result<NotificationSettings, CommandError> {
    state
        .service
        .get_notification_settings(scope_id)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn save_notification_settings(
    state: State<'_, AppState>,
    settings: NotificationSettings,
) -> Result<NotificationSettings, CommandError> {
    state
        .service
        .save_notification_settings(settings)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn get_total_unread_count(state: State<'_, AppState>) -> Result<i64, CommandError> {
    state.service.total_unread_count().await.map_err(Into::into)
}

#[tauri::command]
pub fn focus_main_window(app: AppHandle) {
    show_and_focus_main_window(&app);
}
