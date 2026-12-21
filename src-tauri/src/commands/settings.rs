use super::{dto::CommandError, AppState};
use crate::core::{error::CoreError, settings};

#[tauri::command]
pub async fn export_settings(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<serde_json::Value, CommandError> {
    let mut file = state.service.db().with_conn_async(settings::export).await?;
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
            if let Some(clip) = super::sounds::export_clip(&app, name) {
                sounds.insert(name.to_owned(), clip.into());
            }
        }
    }
    file["sounds"] = sounds.into();
    Ok(file)
}

#[tauri::command]
pub async fn import_settings(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    mut file: settings::Settings,
) -> Result<(), CommandError> {
    for (name, data) in file.sounds.drain() {
        super::sounds::restore_clip(&app, &name, &data).map_err(CoreError::InvalidInput)?;
    }
    state
        .service
        .db()
        .with_tx_async(move |tx| settings::import(tx, file))
        .await?;
    state.service.schedule_changed.send_replace(());
    Ok(())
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
