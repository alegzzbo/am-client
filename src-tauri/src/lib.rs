pub mod commands;
pub mod core;
pub mod tray;
pub mod window_state;

use std::sync::Arc;

use tauri::{Manager, WindowEvent};
use tracing::info;
use tracing_subscriber::EnvFilter;

use crate::commands::AppState;
use crate::commands::events::TauriEventSink;
use crate::core::db::Database;
use crate::core::secrets::KeyringSecretStore;
use crate::core::service::MailService;
use crate::core::sync::background::{BackgroundWorkerConfig, spawn_background_workers_on};

fn init_tracing() {
    let env_filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,am_client=debug"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(env_filter)
        .try_init();
}

#[cfg(windows)]
fn refresh_executable_icon() {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::{SHChangeNotify, SHCNE_UPDATEITEM, SHCNF_PATHW};
    if let Ok(exe) = std::env::current_exe() {
        let path: Vec<u16> = exe.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: SHCNF_PATHW takes a NUL-terminated UTF-16 path for this item only.
        unsafe {
            SHChangeNotify(SHCNE_UPDATEITEM as i32, SHCNF_PATHW, path.as_ptr().cast(), std::ptr::null());
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    init_tracing();

    let builder = tauri::Builder::default();
    #[cfg(windows)]
    let builder = builder.plugin(tauri_plugin_updater::Builder::new().build());
    builder
        .setup(|app| {
            #[cfg(windows)]
            refresh_executable_icon();
            let data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            #[cfg(windows)]
            if let Err(err) = commands::sounds::register_windows(app.handle()) {
                tracing::warn!(%err, "Could not register Windows notifications");
            }

            let db_path = data_dir.join("am-client.db");
            let attachments_dir = data_dir.join("attachments");
            std::fs::create_dir_all(&attachments_dir)?;

            let db = Database::open(&db_path)?;
            let secrets = Arc::new(KeyringSecretStore::default());
            let mut service = MailService::new(db, secrets, attachments_dir);
            service.set_crypto_engine(Arc::new(crate::core::crypto::system::SystemCrypto));
            match service.recover_interrupted_queue() {
                Ok(recovered) if recovered.requeued_actions > 0 || recovered.failed_sends > 0 => {
                    tracing::warn!(
                        requeued_actions = recovered.requeued_actions,
                        failed_sends = recovered.failed_sends,
                        "recovered interrupted sync_queue entries on startup"
                    );
                }
                Ok(_) => {}
                Err(err) => {
                    tracing::warn!(error = %err, "failed to recover interrupted sync_queue entries");
                }
            }
            let state = AppState::new(service, data_dir.join("window-state.json"));
            app.manage(state.clone());

            tray::setup_tray(app)?;
            window_state::restore_main_window(
                app.handle(),
                std::env::args_os().any(|arg| arg == "--tray"),
            );

            let worker_service = Arc::clone(&state.service);
            let worker_sink = Arc::new(TauriEventSink::new(app.handle().clone()));
            let rt_handle = tauri::async_runtime::handle();
            let worker_handle = spawn_background_workers_on(
                rt_handle.inner(),
                worker_service,
                worker_sink,
                BackgroundWorkerConfig::default(),
            );
            state.set_worker(worker_handle);

            info!(db = %db_path.display(), "AM Client backend initialized");
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() != "main" {
                return;
            }
            window_state::handle_main_window_event(window, event);
            if let WindowEvent::CloseRequested { api, .. } = event {
                let state = window.state::<AppState>();
                if !state.is_quitting() {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::health_check,
            commands::updates::app_update,
            commands::accounts::list_accounts,
            commands::accounts::create_account,
            commands::accounts::update_account,
            commands::accounts::delete_account,
            commands::accounts::list_mail_providers,
            commands::accounts::detect_mail_provider,
            commands::accounts::save_oauth_provider_app,
            commands::accounts::clear_oauth_provider_app,
            commands::accounts::start_oauth_login,
            commands::accounts::complete_oauth_login,
            commands::accounts::cancel_oauth_login,
            commands::accounts::open_external_url,
            commands::accounts::import_smime_certificate,
            commands::accounts::list_smime_certificates,
            commands::accounts::import_pgp_key,
            commands::accounts::list_pgp_keys,
            commands::accounts::export_pgp_key,
            commands::mail::list_folders,
            commands::mail::list_messages,
            commands::mail::search_messages,
            commands::mail::message_index,
            commands::mail::message_previews,
            commands::mail::get_message_detail,
            commands::mail::redecode_message,
            commands::mail::decrypt_message,
            commands::mail::open_message_window,
            commands::mail::list_thread_messages,
            commands::mail::save_draft,
            commands::mail::discard_draft,
            commands::mail::get_attachment,
            commands::mail::preview_attached_email,
            commands::mail::attachment_bytes,
            commands::documents::open_attachment,
            commands::mail::send_email,
            commands::mail::set_message_read,
            commands::mail::set_message_flagged,
            commands::mail::set_message_pinned,
            commands::mail::set_message_snoozed,
            commands::mail::move_message,
            commands::mail::delete_message,
            commands::sync::sync_account_now,
            commands::sync::process_queue_now,
            commands::sync::get_sync_status,
            commands::rules::list_mail_rules,
            commands::rules::create_mail_rule,
            commands::rules::update_mail_rule,
            commands::rules::delete_mail_rule,
            commands::rules::run_mail_rules,
            commands::rules::list_message_tags,
            commands::rules::get_notification_settings,
            commands::settings::export_settings,
            commands::settings::import_settings,
            commands::settings::export_backup,
            commands::settings::import_backup,
            commands::settings::windows_startup,
            commands::sounds::import_sound,
            commands::sounds::test_notification,
            commands::rules::save_notification_settings,
            commands::rules::get_total_unread_count,
            commands::rules::focus_main_window,
            commands::extras::list_tags,
            commands::extras::create_tag,
            commands::extras::delete_tag,
            commands::extras::add_message_tag,
            commands::extras::remove_message_tag,
            commands::extras::list_saved_searches,
            commands::extras::create_saved_search,
            commands::extras::delete_saved_search,
            commands::extras::bulk_message_action,
            commands::extras::cancel_pending_send,
            commands::extras::list_reply_templates,
            commands::extras::save_reply_template,
            commands::extras::delete_reply_template,
            commands::extras::list_signatures,
            commands::extras::save_signature,
            commands::extras::delete_signature,
            commands::extras::export_message_eml,
            commands::extras::backup_database,
            commands::extras::list_all_attachments,
            commands::extras::get_sender_history,
            commands::extras::list_contacts,
            commands::extras::save_contact,
            commands::extras::delete_contact,
            commands::extras::suggest_contacts,
            commands::extras::import_contacts_from_history,
            commands::extras::list_calendar_events,
            commands::extras::save_calendar_event,
            commands::extras::set_event_rsvp,
            commands::extras::delete_calendar_event,
            commands::extras::parse_message_ics,
            commands::extras::import_ics_events,
            commands::extras::list_tasks,
            commands::extras::save_task,
            commands::extras::set_task_status,
            commands::extras::delete_task,
            commands::extras::list_notes,
            commands::extras::save_note,
            commands::extras::delete_note,
            commands::extras::set_folder_favorite,
            commands::extras::reorder_folders,
            commands::extras::list_quick_actions,
            commands::extras::save_quick_action,
            commands::extras::delete_quick_action,
            commands::extras::run_quick_action,
            commands::extras::set_thread_watched,
            commands::extras::list_watched_threads,
            commands::extras::index_downloaded_attachments,
            commands::extras::search_attachments_text,
            commands::extras::inspect_message_crypto,
            commands::extras::import_eml_into_folder,
            commands::extras::import_vcards,
            commands::extras::export_vcards,
            commands::extras::export_calendar_ics,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
