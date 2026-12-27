use tauri::State;
use tracing::warn;

use crate::commands::AppState;
use crate::commands::dto::CommandError;
use crate::core::db::models::Account;
use crate::core::providers::{ProviderId, ProviderProfile};
use crate::core::service::{
    CreateAccountRequest, OAuthLoginResult, OAuthLoginStartResponse, SaveOAuthProviderAppRequest,
    StartOAuthLoginRequest, UpdateAccountRequest,
};

use crate::core::crypto::system::{self, PgpKeyInfo, SmimeCertInfo};

#[tauri::command]
pub async fn list_accounts(_state: State<'_, AppState>) -> Result<Vec<Account>, CommandError> {
    _state.service.list_accounts().await.map_err(Into::into)
}

#[tauri::command]
pub async fn create_account(
    _state: State<'_, AppState>,
    request: CreateAccountRequest,
) -> Result<Account, CommandError> {
    _state
        .service
        .create_account(request)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn update_account(
    _state: State<'_, AppState>,
    request: UpdateAccountRequest,
) -> Result<Account, CommandError> {
    _state
        .service
        .update_account(request)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn delete_account(
    _state: State<'_, AppState>,
    account_id: String,
) -> Result<(), CommandError> {
    _state
        .service
        .delete_account(&account_id)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn list_mail_providers(
    _state: State<'_, AppState>,
) -> Result<Vec<ProviderProfile>, CommandError> {
    _state
        .service
        .list_mail_providers()
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn detect_mail_provider(
    _state: State<'_, AppState>,
    email: String,
) -> Result<Option<ProviderProfile>, CommandError> {
    _state
        .service
        .detect_mail_provider(&email)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn save_oauth_provider_app(
    _state: State<'_, AppState>,
    request: SaveOAuthProviderAppRequest,
) -> Result<ProviderProfile, CommandError> {
    _state
        .service
        .save_oauth_provider_app(request)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn clear_oauth_provider_app(
    _state: State<'_, AppState>,
    provider_id: ProviderId,
) -> Result<(), CommandError> {
    _state
        .service
        .clear_oauth_provider_app(provider_id)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn start_oauth_login(
    _state: State<'_, AppState>,
    request: StartOAuthLoginRequest,
) -> Result<OAuthLoginStartResponse, CommandError> {
    let should_open_browser = request.open_browser.unwrap_or(true);
    let response = _state.service.start_oauth_login(request).await?;
    if should_open_browser {
        if let Err(err) = launch_system_browser(&response.auth_url) {
            warn!(error = %err, "failed to open system browser for OAuth2 URL");
        }
    }
    Ok(response)
}

#[tauri::command]
pub async fn complete_oauth_login(
    _state: State<'_, AppState>,
    session_id: String,
    timeout_secs: Option<u64>,
) -> Result<OAuthLoginResult, CommandError> {
    _state
        .service
        .complete_oauth_login(&session_id, timeout_secs)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn cancel_oauth_login(
    _state: State<'_, AppState>,
    session_id: String,
) -> Result<(), CommandError> {
    _state
        .service
        .cancel_oauth_login(&session_id)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn open_external_url(url: String) -> Result<(), CommandError> {
    launch_system_browser(&url).map_err(|err| CommandError {
        code: "invalid_input".to_owned(),
        message: err,
    })
}

#[tauri::command]
pub async fn import_smime_certificate(data: Vec<u8>, password: String) -> Result<(), CommandError> {
    let password = zeroize::Zeroizing::new(password);
    let data = zeroize::Zeroizing::new(data);
    system::import_smime(&data, &password).await.map_err(Into::into)
}

#[tauri::command]
pub async fn list_smime_certificates() -> Result<Vec<SmimeCertInfo>, CommandError> {
    system::list_smime().await.map_err(Into::into)
}

#[tauri::command]
pub async fn import_pgp_key(data: Vec<u8>) -> Result<(), CommandError> {
    let data = zeroize::Zeroizing::new(data);
    system::import_pgp(&data).await.map_err(Into::into)
}

#[tauri::command]
pub async fn list_pgp_keys() -> Result<Vec<PgpKeyInfo>, CommandError> {
    system::list_pgp().await.map_err(Into::into)
}

#[tauri::command]
pub async fn export_pgp_key(fingerprint: String) -> Result<String, CommandError> {
    system::export_pgp(&fingerprint).await.map_err(Into::into)
}

fn launch_system_browser(url: &str) -> Result<(), String> {
    let trimmed = url.trim();
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://127.0.0.1:")) {
        return Err("unsupported browser URL scheme".to_owned());
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("browser URL contains invalid whitespace or control characters".to_owned());
    }

    #[cfg(target_os = "windows")]
    {
        use std::ptr::{null, null_mut};
        use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
        let url: Vec<u16> = trimmed.encode_utf16().chain([0]).collect();
        // SAFETY: the validated URL is a live NUL-terminated UTF-16 string.
        let result = unsafe {
            ShellExecuteW(null_mut(), windows_sys::w!("open"), url.as_ptr(), null(), null(), SW_SHOWNORMAL)
        } as isize;
        if result <= 32 {
            return Err(format!("Windows не открыла ссылку (код {result}). Проверьте браузер по умолчанию."));
        }
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(trimmed)
            .spawn()
            .map_err(|err| format!("failed to launch browser via open: {err}"))?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(trimmed)
            .spawn()
            .map_err(|err| format!("failed to launch browser via xdg-open: {err}"))?;
    }
    Ok(())
}
