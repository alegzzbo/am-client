use super::{dto::CommandError, AppState};
use crate::core::{
    error::{CoreError, CoreResult},
    service::transfer::{Exported, Restored},
    settings,
};
use zeroize::Zeroizing;

#[tauri::command]
pub async fn export_settings(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<serde_json::Value, CommandError> {
    let mut file = state.service.db().with_conn_async(settings::export).await?;
    add_sounds(&app, &mut file);
    Ok(file)
}

fn add_sounds(app: &tauri::AppHandle, file: &mut serde_json::Value) {
    let mut sounds = serde_json::Map::new();
    let actions = file["rules"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|r| r["actions"].as_array().into_iter().flatten())
        .filter_map(|a| a["file"].as_str());
    for name in file["preferences"]["sound_file"]
        .as_str()
        .into_iter()
        .chain(actions)
    {
        if !sounds.contains_key(name) {
            if let Some(clip) = super::sounds::export_clip(app, name) {
                sounds.insert(name.to_owned(), clip.into());
            }
        }
    }
    file["sounds"] = sounds.into();
}

fn restore_sounds(app: &tauri::AppHandle, file: &mut settings::Settings) -> CoreResult<()> {
    for (name, data) in file.sounds.drain() {
        super::sounds::restore_clip(app, &name, &data).map_err(CoreError::InvalidInput)?;
    }
    Ok(())
}

#[tauri::command]
pub async fn import_settings(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    mut file: settings::Settings,
) -> Result<(), CommandError> {
    restore_sounds(&app, &mut file)?;
    state
        .service
        .db()
        .with_tx_async(move |tx| settings::import(tx, file))
        .await?;
    state.service.schedule_changed.send_replace(());
    Ok(())
}

fn confirm_transfer(window: &tauri::WebviewWindow, action: &str) -> CoreResult<()> {
    if window.label() != "main" {
        return Err(CoreError::InvalidInput(
            "Перенос доступен только в главном окне.".into(),
        ));
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            MessageBoxW, IDYES, MB_DEFBUTTON2, MB_ICONWARNING, MB_YESNO,
        };
        let owner = window.hwnd().map_err(|e| CoreError::Sync(e.to_string()))?;
        let title: Vec<_> = "AM Client · Перенос ящиков\0".encode_utf16().collect();
        let message: Vec<_> = action.encode_utf16().chain([0]).collect();
        // The title and message are NUL-terminated and live until the native dialog closes.
        let answer = unsafe {
            MessageBoxW(
                owner.0,
                message.as_ptr(),
                title.as_ptr(),
                MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
            )
        };
        if answer != IDYES {
            return Err(CoreError::InvalidInput("Перенос отменён.".into()));
        }
    }
    #[cfg(not(windows))]
    let _ = action;
    Ok(())
}

#[tauri::command]
pub(crate) async fn export_backup(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    state: tauri::State<'_, AppState>,
    password: String,
    include_oauth: bool,
) -> Result<Exported, CommandError> {
    let service = state.service.clone();
    let password = Zeroizing::new(password);
    tokio::task::spawn_blocking(move || {
        let action = if include_oauth {
            "Включить в зашифрованный архив пароли всех ящиков AM Client и доступные токены обновления OAuth? Подтвердите, только если вы сами задали мастер-пароль."
        } else {
            "Включить в зашифрованный архив пароли всех ящиков AM Client? Подтвердите, только если вы сами задали мастер-пароль."
        };
        confirm_transfer(&window, action)?;
        service.export_backup(&password, include_oauth, |file| add_sounds(&app, file))
    }).await.map_err(CoreError::from)?.map_err(Into::into)
}

#[tauri::command]
pub(crate) async fn import_backup(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    state: tauri::State<'_, AppState>,
    password: String,
    archive: String,
) -> Result<Restored, CommandError> {
    let service = state.service.clone();
    let password = Zeroizing::new(password);
    tokio::task::spawn_blocking(move || {
        confirm_transfer(&window, "Добавить ящики и применить настройки и правила из вашего архива? Правила могут удалять письма. Открывайте только свои архивы.")?;
        service.import_backup(&password, &archive, |file| restore_sounds(&app, file))
    }).await.map_err(CoreError::from)?.map_err(Into::into)
}

#[tauri::command]
pub fn windows_startup(enabled: Option<bool>) -> Result<bool, String> {
    #[cfg(windows)]
    {
        use winreg::{enums::HKEY_CURRENT_USER, RegKey};
        let name = "AM Client";
        let key = r"Software\Microsoft\Windows\CurrentVersion\Run";
        let root = RegKey::predef(HKEY_CURRENT_USER);
        if let Some(enable) = enabled {
            let (run, _) = root.create_subkey(key).map_err(|e| e.to_string())?;
            if enable {
                let exe = std::env::current_exe().map_err(|e| e.to_string())?;
                run.set_value(name, &format!(r#""{}" --tray"#, exe.display()))
                    .map_err(|e| e.to_string())?;
            } else if let Err(e) = run.delete_value(name) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    return Err(e.to_string());
                }
            }
        }
        Ok(root
            .open_subkey(key)
            .and_then(|run| run.get_value::<String, _>(name))
            .is_ok())
    }
    #[cfg(not(windows))]
    {
        let _ = enabled;
        Ok(false)
    }
}
