/// Only install the release that the user approved. The URL and signing key
/// are fixed in the bundled configuration, never supplied by the webview.
#[tauri::command]
pub async fn app_update(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::commands::AppState>,
    install: Option<String>,
) -> Result<Option<String>, String> {
    #[cfg(windows)]
    {
        use tauri_plugin_updater::UpdaterExt;
        if install.is_some()
            && state
                .service
                .active_outgoing_email_count()
                .await
                .map_err(|e| e.to_string())?
                > 0
        {
            return Err(
                "Дождитесь завершения отправки письма перед установкой обновления.".into(),
            );
        }
        let updater = app
            .updater_builder()
            .timeout(std::time::Duration::from_secs(if install.is_some() {
                300
            } else {
                20
            }))
            .build()
            .map_err(|e| e.to_string())?;
        let update = updater.check().await.map_err(|e| e.to_string())?;
        let Some(update) = update else {
            return Ok(None);
        };
        if let Some(version) = install {
            if version != update.version {
                return Err("Версия изменилась. Проверьте обновления ещё раз.".into());
            }
            if state
                .service
                .active_outgoing_email_count()
                .await
                .map_err(|e| e.to_string())?
                > 0
            {
                return Err(
                    "Дождитесь завершения отправки письма перед установкой обновления.".into(),
                );
            }
            crate::window_state::save_main_window_state(&app);
            update
                .download_and_install(|_, _| {}, || {})
                .await
                .map_err(|e| e.to_string())?;
            state.request_quit();
            app.restart();
        }
        Ok(Some(update.version))
    }
    #[cfg(not(windows))]
    {
        let _ = (app, state, install);
        Ok(None)
    }
}
