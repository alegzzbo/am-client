use tauri::{AppHandle, Emitter};
use tracing::warn;

use crate::core::events::{
    DesktopNotificationEvent, EVENT_DESKTOP_NOTIFICATION, EVENT_NEW_MESSAGES, EVENT_QUEUE_UPDATED,
    EVENT_SYNC_ERROR, EVENT_SYNC_PROGRESS, EVENT_UNREAD_COUNT_UPDATED, NewMessagesEvent,
    QueueUpdatedEvent, SyncErrorEvent, SyncEventSink, SyncProgressEvent,
};
use crate::tray::update_tray_unread;

/// Bridges core sync/queue/notification events to the Tauri frontend via [`tauri::Emitter`]
/// and keeps the system tray unread counter synchronized.
#[derive(Clone)]
pub struct TauriEventSink {
    app: AppHandle,
}

impl TauriEventSink {
    pub fn new(app: AppHandle) -> Self {
        Self { app }
    }
}

impl SyncEventSink for TauriEventSink {
    fn emit_sync_progress(&self, event: SyncProgressEvent) {
        if let Err(err) = self.app.emit(EVENT_SYNC_PROGRESS, &event) {
            warn!(error = %err, "failed to emit {EVENT_SYNC_PROGRESS}");
        }
    }

    fn emit_new_messages(&self, event: NewMessagesEvent) {
        if let Err(err) = self.app.emit(EVENT_NEW_MESSAGES, &event) {
            warn!(error = %err, "failed to emit {EVENT_NEW_MESSAGES}");
        }
    }

    fn emit_queue_updated(&self, event: QueueUpdatedEvent) {
        if let Err(err) = self.app.emit(EVENT_QUEUE_UPDATED, &event) {
            warn!(error = %err, "failed to emit {EVENT_QUEUE_UPDATED}");
        }
    }

    fn emit_sync_error(&self, event: SyncErrorEvent) {
        if let Err(err) = self.app.emit(EVENT_SYNC_ERROR, &event) {
            warn!(error = %err, "failed to emit {EVENT_SYNC_ERROR}");
        }
    }

    fn emit_desktop_notification(&self, event: DesktopNotificationEvent) {
        let mut fallback = event.clone();
        if event.play_sound {
            match super::sounds::play(&self.app, event.sound_file.as_deref()) {
                Ok(()) => fallback.play_sound = false,
                Err(err) => warn!(%err, "Notification sound unavailable"),
            }
        }
        #[cfg(windows)]
        if !event.sound_only {
            match show_windows_toast(&self.app, &event) {
                Ok(()) if !fallback.play_sound => return,
                Ok(()) => fallback.sound_only = true,
                Err(err) => warn!(error = %err, "Windows toast failed, using webview"),
            }
        }
        if fallback.sound_only && !fallback.play_sound {
            return;
        }
        if let Err(err) = self.app.emit(EVENT_DESKTOP_NOTIFICATION, &fallback) {
            warn!(error = %err, "failed to emit {EVENT_DESKTOP_NOTIFICATION}");
        }
    }

    fn emit_total_unread_changed(&self, total_unread: i64) {
        update_tray_unread(&self.app, total_unread);
        if let Err(err) = self.app.emit(EVENT_UNREAD_COUNT_UPDATED, total_unread) {
            warn!(error = %err, "failed to emit {EVENT_UNREAD_COUNT_UPDATED}");
        }
    }
}

#[cfg(windows)]
pub(super) fn show_windows_toast(app: &AppHandle, event: &DesktopNotificationEvent) -> windows::core::Result<()> {
    use windows::core::{HSTRING, IInspectable};
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::Foundation::TypedEventHandler;
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};

    let xml = XmlDocument::new()?;
    let audio = r#"<audio silent="true"/>"#;
    xml.LoadXml(&HSTRING::from(format!(
        r#"<toast><visual><binding template="ToastGeneric"><text/><text/></binding></visual>{audio}</toast>"#
    )))?;
    let fields = xml.GetElementsByTagName(&HSTRING::from("text"))?;
    for (index, value) in [&event.title, &event.body].into_iter().enumerate() {
        let text: String = value.chars().filter(|c| !c.is_control()).take(350).collect();
        fields.Item(index as u32)?.SetInnerText(&HSTRING::from(text))?;
    }
    let toast = ToastNotification::CreateToastNotification(&xml)?;
    let notifier = ToastNotificationManager::CreateToastNotifierWithId(
        &HSTRING::from(app.config().identifier.as_str()),
    )?;
    // On unpackaged Windows apps Setting() may return ERROR_NOT_FOUND before the
    // first banner, even when Show() works. Respect explicit denials only.
    if notifier.Setting().is_ok_and(|setting| setting != windows::UI::Notifications::NotificationSetting::Enabled) {
        return Err(windows::core::Error::new(windows::core::HRESULT(0x80070005u32 as i32),
            "Windows блокирует уведомления AM Client. Проверьте раздел «Система → Уведомления»."));
    }
    if event.account_id.is_empty() {
        return notifier.Show(&toast);
    }
    let handle = app.clone();
    let target = event.clone();
    toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(move |_, _| {
        crate::tray::show_and_focus_main_window(&handle);
        let _ = handle.emit("mail:notification-click", &target);
        Ok(())
    }))?;
    notifier.Show(&toast)
}
