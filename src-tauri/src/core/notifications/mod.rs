use std::str::FromStr;

use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

use crate::core::db::models::FolderType;
use crate::core::db::now_unix_secs;
use crate::core::error::{CoreError, CoreResult};
use crate::core::events::DesktopNotificationEvent;

/// Scope key for app-wide default notification settings.
pub const GLOBAL_NOTIFICATION_SCOPE: &str = "global";

/// Folder/importance scope filter for desktop notifications (SPEC.md §10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationScopeFilter {
    InboxOnly,
    AllFolders,
    ImportantOnly,
}

impl NotificationScopeFilter {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::InboxOnly => "inbox_only",
            Self::AllFolders => "all_folders",
            Self::ImportantOnly => "important_only",
        }
    }
}

impl FromStr for NotificationScopeFilter {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "inbox_only" => Ok(Self::InboxOnly),
            "all_folders" => Ok(Self::AllFolders),
            "important_only" => Ok(Self::ImportantOnly),
            other => Err(CoreError::InvalidInput(format!(
                "unsupported notification scope_filter: {other}"
            ))),
        }
    }
}

/// Persisted notification preferences (global or per-account override).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotificationSettings {
    pub sync_interval_minutes: u16,
    pub messages_per_folder: usize,
    pub download_all: bool,
    pub undo_send_seconds: u16,
    pub paste_plain_text: bool,
    pub scope_id: String,
    pub enabled: bool,
    pub sound_enabled: bool,
    pub sound_file: Option<String>,
    pub quiet_hours_enabled: bool,
    /// Minutes since midnight (0..=1439), e.g., 23:00 = 1380.
    pub quiet_start_minute: u16,
    /// Minutes since midnight (0..=1439), e.g., 07:00 = 420.
    pub quiet_end_minute: u16,
    pub scope_filter: NotificationScopeFilter,
    /// Batch sizes strictly greater than this collapse into a single summary notification.
    pub storm_threshold: usize,
}

impl Default for NotificationSettings {
    fn default() -> Self {
        Self {
            scope_id: GLOBAL_NOTIFICATION_SCOPE.to_owned(),
            sync_interval_minutes: 5,
            messages_per_folder: crate::core::sync::DEFAULT_MAX_MESSAGES_PER_SYNC,
            download_all: false,
            undo_send_seconds: 7,
            paste_plain_text: false,
            enabled: true,
            sound_enabled: true,
            sound_file: None,
            quiet_hours_enabled: false,
            quiet_start_minute: 23 * 60,
            quiet_end_minute: 7 * 60,
            scope_filter: NotificationScopeFilter::InboxOnly,
            storm_threshold: 5,
        }
    }
}

/// Candidate incoming message considered for a desktop notification after sync/IDLE + rules.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationCandidate {
    pub account_id: String,
    pub folder_id: String,
    pub folder_name: String,
    pub folder_type: FolderType,
    pub message_id: String,
    pub from_addr: String,
    pub subject: String,
    pub snippet: String,
    pub date_ts: i64,
    pub is_read: bool,
    pub is_flagged: bool,
    pub suppressed_by_rule: bool,
    #[serde(default)]
    pub sound_file: Option<String>,
}

fn map_settings(row: &Row<'_>) -> rusqlite::Result<NotificationSettings> {
    let filter_raw: String = row.get(6)?;
    let scope_filter = NotificationScopeFilter::from_str(&filter_raw).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(6, rusqlite::types::Type::Text, Box::new(err))
    })?;
    let start_i64: i64 = row.get(4)?;
    let end_i64: i64 = row.get(5)?;
    let storm_i64: i64 = row.get(7)?;

    Ok(NotificationSettings {
        sync_interval_minutes: row.get(8)?,
        messages_per_folder: usize::from(row.get::<_, u16>(9)?),
        scope_id: row.get(0)?,
        enabled: row.get::<_, i64>(1)? != 0,
        sound_enabled: row.get::<_, i64>(2)? != 0,
        sound_file: row.get(10)?,
        download_all: row.get(11)?,
        undo_send_seconds: row.get(12)?,
        paste_plain_text: row.get::<_, i64>(13)? != 0,
        quiet_hours_enabled: row.get::<_, i64>(3)? != 0,
        quiet_start_minute: u16::try_from(start_i64.clamp(0, 1439)).unwrap_or(1380),
        quiet_end_minute: u16::try_from(end_i64.clamp(0, 1439)).unwrap_or(420),
        scope_filter,
        storm_threshold: usize::try_from(storm_i64.max(1)).unwrap_or(5),
    })
}

/// Loads notification settings for `scope_id`, falling back to `"global"` and then defaults.
pub fn get_notification_settings(
    conn: &Connection,
    scope_id: Option<&str>,
) -> CoreResult<NotificationSettings> {
    if let Some(scope) = scope_id.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(found) = fetch_scope(conn, scope)? {
            return Ok(found);
        }
    }
    if let Some(global) = fetch_scope(conn, GLOBAL_NOTIFICATION_SCOPE)? {
        return Ok(global);
    }
    Ok(NotificationSettings::default())
}

fn fetch_scope(conn: &Connection, scope_id: &str) -> CoreResult<Option<NotificationSettings>> {
    Ok(conn
        .query_row(
            "SELECT scope_id, enabled, sound_enabled, quiet_hours_enabled,
                    quiet_start_minute, quiet_end_minute, scope_filter, storm_threshold,
                    sync_interval_minutes, messages_per_folder, sound_file, download_all, undo_send_seconds, paste_plain_text
             FROM notification_settings
             WHERE scope_id = ?1",
            params![scope_id],
            map_settings,
        )
        .optional()?)
}

pub fn save_notification_settings(
    conn: &Connection,
    settings: &NotificationSettings,
) -> CoreResult<NotificationSettings> {
    let scope_id = settings.scope_id.trim();
    if settings.undo_send_seconds > 60 {
        return Err(CoreError::InvalidInput("Отмена отправки доступна от 0 до 60 секунд".into()));
    }
    if settings.sync_interval_minutes > 1440 || !(1..=10000).contains(&settings.messages_per_folder) {
        return Err(CoreError::InvalidInput("Недопустимый интервал или лимит писем".into()));
    }
    if scope_id.is_empty() {
        return Err(CoreError::InvalidInput(
            "notification scope_id cannot be empty".into(),
        ));
    }
    if settings.quiet_start_minute > 1439 || settings.quiet_end_minute > 1439 {
        return Err(CoreError::InvalidInput(
            "quiet hours minutes must be between 0 and 1439".into(),
        ));
    }
    if settings.storm_threshold == 0 {
        return Err(CoreError::InvalidInput(
            "storm_threshold must be at least 1".into(),
        ));
    }

    let now = now_unix_secs();
    conn.execute(
        "INSERT INTO notification_settings (
            scope_id, enabled, sound_enabled, quiet_hours_enabled,
            quiet_start_minute, quiet_end_minute, scope_filter, storm_threshold, updated_at,
            sync_interval_minutes, messages_per_folder, sound_file, download_all, undo_send_seconds, paste_plain_text
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
         ON CONFLICT(scope_id) DO UPDATE SET
            sync_interval_minutes = excluded.sync_interval_minutes,
            messages_per_folder = excluded.messages_per_folder,
            enabled = excluded.enabled,
            sound_enabled = excluded.sound_enabled,
            sound_file = excluded.sound_file,
            download_all = excluded.download_all,
            undo_send_seconds = excluded.undo_send_seconds,
            paste_plain_text = excluded.paste_plain_text,
            quiet_hours_enabled = excluded.quiet_hours_enabled,
            quiet_start_minute = excluded.quiet_start_minute,
            quiet_end_minute = excluded.quiet_end_minute,
            scope_filter = excluded.scope_filter,
            storm_threshold = excluded.storm_threshold,
            updated_at = excluded.updated_at",
        params![
            scope_id,
            i64::from(settings.enabled),
            i64::from(settings.sound_enabled),
            i64::from(settings.quiet_hours_enabled),
            i64::from(settings.quiet_start_minute),
            i64::from(settings.quiet_end_minute),
            settings.scope_filter.as_str(),
            i64::try_from(settings.storm_threshold).unwrap_or(5),
            now,
            settings.sync_interval_minutes,
            settings.messages_per_folder as i64,
            settings.sound_file,
            settings.download_all,
            settings.undo_send_seconds,
            i64::from(settings.paste_plain_text),
        ],
    )?;

    get_notification_settings(conn, Some(scope_id))
}

/// Use the system timezone, including daylight saving, for quiet hours.
pub fn current_local_minute_of_day(conn: &Connection) -> CoreResult<u16> {
    Ok(conn.query_row(
        "SELECT strftime('%H','now','localtime') * 60 + strftime('%M','now','localtime')",
        [],
        |r| r.get(0),
    )?)
}

/// Checks whether `minute_of_day` falls inside `[start, end)`, supporting overnight ranges
/// such as `23:00 (1380) -> 07:00 (420)`.
pub fn is_in_quiet_hours(minute_of_day: u16, start: u16, end: u16) -> bool {
    if start == end {
        return false;
    }
    if start < end {
        minute_of_day >= start && minute_of_day < end
    } else {
        minute_of_day >= start || minute_of_day < end
    }
}

/// Evaluates incoming messages against notification preferences, quiet hours, rule suppressions,
/// freshness, and storm protection (SPEC.md §10).
pub fn evaluate_notifications(
    settings: &NotificationSettings,
    candidates: &[NotificationCandidate],
    min_date_ts: Option<i64>,
    is_initial_sync: bool,
    local_minute_of_day: u16,
) -> Vec<DesktopNotificationEvent> {
    if !settings.enabled || candidates.is_empty() {
        return Vec::new();
    }

    if settings.quiet_hours_enabled
        && is_in_quiet_hours(
            local_minute_of_day,
            settings.quiet_start_minute,
            settings.quiet_end_minute,
        )
    {
        return Vec::new();
    }

    let eligible: Vec<&NotificationCandidate> = candidates
        .iter()
        .filter(|c| {
            if c.is_read || c.suppressed_by_rule {
                return false;
            }
            if let Some(floor_ts) = min_date_ts {
                if c.date_ts < floor_ts {
                    return false;
                }
            }
            match settings.scope_filter {
                NotificationScopeFilter::InboxOnly => c.folder_type == FolderType::Inbox,
                NotificationScopeFilter::ImportantOnly => c.is_flagged,
                NotificationScopeFilter::AllFolders => !matches!(
                    c.folder_type,
                    FolderType::Trash | FolderType::Spam | FolderType::Drafts | FolderType::Sent
                ),
            }
        })
        .collect();

    // Choose a single sound per sync, with explicit rule sounds taking priority.
    // A move or mark-read rule may have made this message ineligible for a banner.
    let rule = candidates.iter().find(|c| {
        c.sound_file.is_some() && !c.suppressed_by_rule && min_date_ts.is_none_or(|t| c.date_ts >= t)
    });
    let sound_file = rule.and_then(|c| c.sound_file.clone()).or_else(|| settings.sound_file.clone());
    if eligible.is_empty() {
        let Some(c) = rule.filter(|_| settings.sound_enabled) else { return Vec::new() };
        return vec![DesktopNotificationEvent {
            account_id: c.account_id.clone(), folder_id: c.folder_id.clone(),
            message_id: Some(c.message_id.clone()), title: String::new(), body: String::new(),
            is_summary: false, count: 1, play_sound: true, sound_file, sound_only: true,
        }];
    }

    let threshold = settings.storm_threshold.max(1);
    if is_initial_sync || eligible.len() > threshold {
        let first = eligible[0];
        return vec![DesktopNotificationEvent {
            account_id: first.account_id.clone(),
            folder_id: first.folder_id.clone(),
            message_id: None,
            title: "AM Client".to_owned(),
            body: format!("Новых писем: {}", eligible.len()),
            is_summary: true,
            count: eligible.len(),
            play_sound: settings.sound_enabled,
            sound_file,
            sound_only: false,
        }];
    }

    eligible
        .into_iter()
        .enumerate()
        .map(|(index, c)| {
            let title = if c.from_addr.trim().is_empty() {
                "Новое письмо".to_owned()
            } else {
                c.from_addr.clone()
            };
            let body = if !c.subject.trim().is_empty() && !c.snippet.trim().is_empty() {
                format!("{} — {}", c.subject.trim(), c.snippet.trim())
            } else if !c.subject.trim().is_empty() {
                c.subject.trim().to_owned()
            } else {
                c.snippet.trim().to_owned()
            };

            DesktopNotificationEvent {
                account_id: c.account_id.clone(),
                folder_id: c.folder_id.clone(),
                message_id: Some(c.message_id.clone()),
                title,
                body,
                is_summary: false,
                count: 1,
                play_sound: settings.sound_enabled && index == 0,
                sound_file: sound_file.clone(),
                sound_only: false,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{
        GLOBAL_NOTIFICATION_SCOPE, NotificationCandidate, NotificationScopeFilter,
        NotificationSettings, evaluate_notifications, get_notification_settings, is_in_quiet_hours,
        save_notification_settings,
    };
    use crate::core::db::Database;
    use crate::core::db::models::FolderType;

    fn sample_candidate(id: &str, folder_type: FolderType, date_ts: i64) -> NotificationCandidate {
        NotificationCandidate {
            account_id: "acc-1".to_owned(),
            folder_id: "fld-inbox".to_owned(),
            folder_name: "INBOX".to_owned(),
            folder_type,
            message_id: id.to_owned(),
            from_addr: "Ivan <ivan@example.ru>".to_owned(),
            subject: format!("Письмо {id}"),
            snippet: "Короткий текст".to_owned(),
            date_ts,
            is_read: false,
            is_flagged: false,
            suppressed_by_rule: false,
            sound_file: None,
        }
    }

    #[test]
    fn rule_sound_survives_move_and_respects_quiet_hours() {
        let mut settings = NotificationSettings { sound_file: Some("common.wav".into()), ..Default::default() };
        let mut moved = sample_candidate("m", FolderType::Custom, 42);
        moved.sound_file = Some("special.wav".into());
        let batch = [moved];
        let events = evaluate_notifications(&settings, &batch, None, false, 1);
        assert!(events[0].sound_only);
        assert_eq!(events[0].sound_file.as_deref(), Some("special.wav"));
        settings.quiet_hours_enabled = true;
        assert!(evaluate_notifications(&settings, &batch, None, false, 1).is_empty());
    }

    #[test]
    fn quiet_hours_handles_overnight_and_daytime_ranges() {
        // 23:00 (1380) -> 07:00 (420)
        assert!(is_in_quiet_hours(23 * 60 + 30, 23 * 60, 7 * 60));
        assert!(is_in_quiet_hours(6 * 60 + 59, 23 * 60, 7 * 60));
        assert!(!is_in_quiet_hours(7 * 60, 23 * 60, 7 * 60));
        assert!(!is_in_quiet_hours(14 * 60, 23 * 60, 7 * 60));

        // 12:00 -> 14:00
        assert!(is_in_quiet_hours(13 * 60, 12 * 60, 14 * 60));
        assert!(!is_in_quiet_hours(14 * 60, 12 * 60, 14 * 60));
    }

    #[test]
    fn anti_storm_quiet_hours_suppression_and_scope_filters() {
        let mut settings = NotificationSettings {
            storm_threshold: 5,
            ..Default::default()
        };

        // 1. Individual notifications when batch <= threshold (and skips read/suppressed/old/non-inbox).
        let mut read_msg = sample_candidate("m-read", FolderType::Inbox, 2000);
        read_msg.is_read = true;
        let mut suppressed_msg = sample_candidate("m-sup", FolderType::Inbox, 2000);
        suppressed_msg.suppressed_by_rule = true;
        let old_msg = sample_candidate("m-old", FolderType::Inbox, 500);
        let spam_msg = sample_candidate("m-spam", FolderType::Spam, 2000);
        let valid1 = sample_candidate("m-1", FolderType::Inbox, 2000);
        let valid2 = sample_candidate("m-2", FolderType::Inbox, 2010);

        let events = evaluate_notifications(
            &settings,
            &[read_msg, suppressed_msg, old_msg, spam_msg, valid1, valid2],
            Some(1000),
            false,
            12 * 60,
        );
        assert_eq!(events.len(), 2);
        assert!(!events[0].is_summary);
        assert_eq!(events[0].message_id.as_deref(), Some("m-1"));
        assert!(events[0].play_sound);
        assert!(!events[1].play_sound);

        // 2. Storm protection: 7 new messages (> threshold 5) collapse into ONE summary notification.
        let storm_batch: Vec<_> = (0..7)
            .map(|i| sample_candidate(&format!("storm-{i}"), FolderType::Inbox, 2000 + i))
            .collect();
        let summary = evaluate_notifications(&settings, &storm_batch, Some(1000), false, 12 * 60);
        assert_eq!(summary.len(), 1);
        assert!(summary[0].is_summary);
        assert_eq!(summary[0].count, 7);
        assert_eq!(summary[0].body, "Новых писем: 7");
        assert_eq!(summary[0].message_id, None);

        // 3. Initial sync always collapses into summary even with 2 messages.
        let init_batch = vec![
            sample_candidate("init-1", FolderType::Inbox, 2000),
            sample_candidate("init-2", FolderType::Inbox, 2001),
        ];
        let init_events = evaluate_notifications(&settings, &init_batch, None, true, 12 * 60);
        assert_eq!(init_events.len(), 1);
        assert!(init_events[0].is_summary);
        assert_eq!(init_events[0].count, 2);

        // 4. Quiet hours suppresses popups.
        settings.quiet_hours_enabled = true;
        assert!(evaluate_notifications(&settings, &init_batch, None, false, 23 * 60 + 15).is_empty());

        // 5. ImportantOnly only notifies flagged messages.
        settings.quiet_hours_enabled = false;
        settings.scope_filter = NotificationScopeFilter::ImportantOnly;
        let mut flagged = sample_candidate("imp-1", FolderType::Custom, 2000);
        flagged.is_flagged = true;
        let normal = sample_candidate("imp-2", FolderType::Inbox, 2000);
        let imp_events =
            evaluate_notifications(&settings, &[flagged, normal], Some(1000), false, 12 * 60);
        assert_eq!(imp_events.len(), 1);
        assert_eq!(imp_events[0].message_id.as_deref(), Some("imp-1"));
    }

    #[test]
    fn notification_settings_persist_with_global_fallback() {
        let db = Database::open_in_memory().expect("db");
        db.with_tx(|tx| {
            let default_global = get_notification_settings(tx, None)?;
            assert_eq!(default_global.scope_id, GLOBAL_NOTIFICATION_SCOPE);
            assert_eq!(default_global.storm_threshold, 5);

            let custom_global = NotificationSettings {
                scope_id: GLOBAL_NOTIFICATION_SCOPE.to_owned(),
                enabled: true,
                sound_enabled: false,
                sound_file: Some("mail.wav".into()),
                quiet_hours_enabled: true,
                quiet_start_minute: 22 * 60,
                quiet_end_minute: 8 * 60,
                scope_filter: NotificationScopeFilter::AllFolders,
                storm_threshold: 8,
                sync_interval_minutes: 15,
                messages_per_folder: 1500,
                download_all: true,
                undo_send_seconds: 0,
                paste_plain_text: true,
            };
            save_notification_settings(tx, &custom_global)?;

            // Unknown account scope falls back to saved global settings.
            let loaded = get_notification_settings(tx, Some("acc-unknown"))?;
            assert_eq!(loaded.storm_threshold, 8);
            assert_eq!(loaded.sync_interval_minutes, 15);
            assert_eq!(loaded.messages_per_folder, 1500);
            assert!(loaded.download_all);
            assert_eq!(loaded.undo_send_seconds, 0);
            assert!(loaded.paste_plain_text);
            assert_eq!(loaded.sound_file.as_deref(), Some("mail.wav"));
            let mut invalid = loaded.clone();
            invalid.messages_per_folder = 0;
            assert!(save_notification_settings(tx, &invalid).is_err());
            assert!(!loaded.sound_enabled);
            assert_eq!(loaded.scope_filter, NotificationScopeFilter::AllFolders);
            Ok(())
        })
        .expect("notification settings db test");
    }
}
