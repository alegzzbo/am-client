use std::sync::Arc;

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{App, AppHandle, Manager};
use tracing::{debug, warn};

use crate::commands::AppState;
use crate::commands::events::TauriEventSink;

pub const MAIN_TRAY_ID: &str = "main-tray";

/// Restores, unminimizes, and focuses the main application window (e.g., from tray or notification click).
pub fn show_and_focus_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        if window.is_minimized().unwrap_or(false) {
            let _ = window.unminimize();
        }
        if app.state::<AppState>().window_state.take_pending_maximize() {
            let _ = window.maximize();
        }
        let _ = window.set_focus();
    }
}

/// Updates the system tray tooltip with the live total unread email count.
pub fn update_tray_unread(app: &AppHandle, total_unread: i64) {
    #[cfg(windows)]
    if let Some(window) = app.get_webview_window("main") {
        let badge = (total_unread > 0).then(|| {
            let mut pixels = Vec::with_capacity(16 * 16 * 4);
            for y in 0..16 {
                for x in 0..16 {
                    let d = (2 * x - 15) * (2 * x - 15) + (2 * y - 15) * (2 * y - 15);
                    pixels.extend_from_slice(match d {
                        0..=144 => &[240, 54, 75, 255],
                        145..=240 => &[255, 255, 255, 255],
                        _ => &[0, 0, 0, 0],
                    });
                }
            }
            tauri::image::Image::new_owned(pixels, 16, 16)
        });
        if let Err(err) = window.set_overlay_icon(badge) {
            debug!(%err, "taskbar indicator unavailable");
        }
    }
    let Some(tray) = app.tray_by_id(MAIN_TRAY_ID) else {
        return;
    };
    let tooltip = if total_unread > 0 {
        format!("AM Client — Непрочитанных: {total_unread}")
    } else {
        "AM Client".to_owned()
    };
    if let Err(err) = tray.set_tooltip(Some(&tooltip)) {
        warn!(error = %err, "failed to update tray tooltip");
    }
}

/// Configures the desktop system tray icon and context menu (SPEC.md §5 Stage 3).
pub fn setup_tray(app: &App) -> tauri::Result<()> {
    let open_item = MenuItem::with_id(app, "tray_open", "Открыть AM Client", true, None::<&str>)?;
    let sync_item =
        MenuItem::with_id(app, "tray_sync", "Синхронизировать все", true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, "tray_quit", "Выход", true, None::<&str>)?;

    let menu = Menu::with_items(app, &[&open_item, &sync_item, &sep, &quit_item])?;

    let mut builder = TrayIconBuilder::with_id(MAIN_TRAY_ID)
        .menu(&menu)
        .tooltip("AM Client")
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "tray_open" => {
                show_and_focus_main_window(app);
            }
            "tray_sync" => {
                let handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    let state = handle.state::<AppState>();
                    let service = Arc::clone(&state.service);
                    let sink = TauriEventSink::new(handle.clone());
                    if let Ok(accounts) = service.list_accounts().await {
                        for acc in accounts {
                            if let Err(err) = service
                                .sync_account_now(&acc.id, None, None, None, &sink)
                                .await
                            {
                                debug!(account = %acc.email, error = %err, "tray sync failed");
                            }
                        }
                    }
                });
            }
            "tray_quit" => {
                crate::window_state::save_main_window_state(app);
                let state = app.state::<AppState>();
                state.request_quit();
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }
            | TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } = event
            {
                show_and_focus_main_window(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }

    builder.build(app)?;
    Ok(())
}
