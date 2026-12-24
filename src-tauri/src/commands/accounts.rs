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

#[cfg(feature = "crypto-windows")]
use crate::core::crypto::{WindowsCryptoEngine, Identity};

#[derive(serde::Serialize)]
pub struct SmimeCertInfo {
    thumbprint: String,
    email: String,
    display_name: String,
    expiry: String,
    has_private_key: bool,
}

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

#[cfg(feature = "crypto-windows")]
#[tauri::command]
pub async fn import_smime_certificate(
    _state: State<'_, AppState>,
    _data: Vec<u8>,
    _password: String,
) -> Result<(), CommandError> {
    Err(CommandError {
        code: "unsupported".to_owned(),
        message: "S/MIME certificate import not yet implemented on Windows. Use Windows Certificate Manager to import .p12/.pfx files.".to_owned(),
    })
}

#[cfg(not(feature = "crypto-windows"))]
#[tauri::command]
pub async fn import_smime_certificate(
    _state: State<'_, AppState>,
    _data: Vec<u8>,
    _password: String,
) -> Result<(), CommandError> {
    Err(CommandError {
        code: "unsupported".to_owned(),
        message: "S/MIME not supported on this platform".to_owned(),
    })
}

#[cfg(feature = "crypto-windows")]
#[tauri::command]
pub async fn list_smime_certificates(
    _state: State<'_, AppState>,
) -> Result<Vec<SmimeCertInfo>, CommandError> {
    let engine = WindowsCryptoEngine::new().map_err(|e| CommandError {
        code: "internal".to_owned(),
        message: e.to_string(),
    })?;
    let identities = engine.list_identities().await
        .map_err(|e| CommandError {
            code: "internal".to_owned(),
            message: e.to_string(),
        })?;
    let certs = identities.into_iter()
        .filter_map(|id| match id {
            Identity::Smime(s) => Some(SmimeCertInfo {
                thumbprint: s.thumbprint,
                email: s.email,
                display_name: s.display_info,
                expiry: s.not_after
                    .duration_since(std::time::UNIX_EPOCH)
                    .ok()
                    .map(|d| d.as_secs())
                    .unwrap_or(0)
                    .to_string(),
                has_private_key: s.has_private_key,
            }),
            Identity::Pgp(_) => None,
        })
        .collect();
    Ok(certs)
}

#[cfg(not(feature = "crypto-windows"))]
#[tauri::command]
pub async fn list_smime_certificates(
    _state: State<'_, AppState>,
) -> Result<Vec<SmimeCertInfo>, CommandError> {
    Ok(Vec::new())
}

// ==================== PGP Key Commands ====================

#[derive(serde::Serialize)]
pub struct PgpKeyInfo {
    pub fingerprint: String,
    pub email: String,
    pub display_name: String,
    pub expiry: String,
    pub can_sign: bool,
    pub can_encrypt: bool,
    pub has_secret_key: bool,
}

#[cfg(feature = "crypto-windows")]
#[tauri::command]
pub async fn import_pgp_key(
    _state: State<'_, AppState>,
    data: Vec<u8>,
) -> Result<(), CommandError> {
    // Write the key data to the GPG keyring directory
    let keyring_dir = std::env::home_dir()
        .ok_or_else(|| CommandError {
            code: "internal".to_owned(),
            message: "Cannot determine home directory".to_owned(),
        })?
        .join(".gnupg");

    std::fs::create_dir_all(&keyring_dir).map_err(|e| CommandError {
        code: "internal".to_owned(),
        message: format!("Cannot create keyring directory: {e}"),
    })?;

    // Write raw key data as .gpg file
    let key_file = keyring_dir.join(format!("imported-{}.gpg", std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)));
    std::fs::write(&key_file, &data).map_err(|e| CommandError {
        code: "internal".to_owned(),
        message: format!("Failed to write key file: {e}"),
    })?;

    Ok(())
}

#[cfg(not(feature = "crypto-windows"))]
#[tauri::command]
pub async fn import_pgp_key(
    _state: State<'_, AppState>,
    _data: Vec<u8>,
) -> Result<(), CommandError> {
    Err(CommandError {
        code: "unsupported".to_owned(),
        message: "PGP not supported on this platform".to_owned(),
    })
}

#[cfg(feature = "crypto-windows")]
#[tauri::command]
pub async fn list_pgp_keys(
    _state: State<'_, AppState>,
) -> Result<Vec<PgpKeyInfo>, CommandError> {
    let engine = WindowsCryptoEngine::new().map_err(|e| CommandError {
        code: "internal".to_owned(),
        message: e.to_string(),
    })?;
    let keys = engine.list_pgp_keys().await.map_err(|e| CommandError {
        code: "internal".to_owned(),
        message: e.to_string(),
    })?;
    let certs = keys.into_iter()
        .map(|k| PgpKeyInfo {
            fingerprint: k.fingerprint,
            email: k.email.clone(),
            display_name: k.email.clone(),
            expiry: k.expires
                .map(|t| t.duration_since(std::time::UNIX_EPOCH)
                    .ok()
                    .map(|d| d.as_secs())
                    .unwrap_or(0)
                    .to_string())
                .unwrap_or_else(|| "N/A".to_string()),
            can_sign: k.can_sign,
            can_encrypt: k.can_encrypt,
            has_secret_key: k.has_secret_key,
        })
        .collect();
    Ok(certs)
}

#[cfg(not(feature = "crypto-windows"))]
#[tauri::command]
pub async fn list_pgp_keys(
    _state: State<'_, AppState>,
) -> Result<Vec<PgpKeyInfo>, CommandError> {
    Ok(Vec::new())
}

#[cfg(feature = "crypto-windows")]
#[tauri::command]
pub async fn export_pgp_key(
    _state: State<'_, AppState>,
    fingerprint: String,
) -> Result<String, CommandError> {
    let engine = WindowsCryptoEngine::new().map_err(|e| CommandError {
        code: "internal".to_owned(),
        message: e.to_string(),
    })?;
    let keys = engine.list_pgp_keys().await.map_err(|e| CommandError {
        code: "internal".to_owned(),
        message: e.to_string(),
    })?;

    let _key = keys.iter()
        .find(|k| k.fingerprint == fingerprint || k.fingerprint.starts_with(&fingerprint))
        .ok_or_else(|| CommandError {
            code: "not_found".to_owned(),
            message: format!("PGP key with fingerprint '{fingerprint}' not found"),
        })?;

    // Read the key file from the keyring directory
    let keyring_dir = std::env::home_dir()
        .ok_or_else(|| CommandError {
            code: "internal".to_owned(),
            message: "Cannot determine home directory".to_owned(),
        })?
        .join(".gnupg");

    let key_file = keyring_dir.join(format!("imported-{fingerprint}.gpg"));
    let data = std::fs::read(&key_file).map_err(|e| CommandError {
        code: "not_found".to_owned(),
        message: format!("Key file not found: {e}"),
    })?;

    Ok(String::from_utf8_lossy(&data).to_string())
}

#[cfg(not(feature = "crypto-windows"))]
#[tauri::command]
pub async fn export_pgp_key(
    _state: State<'_, AppState>,
    _fingerprint: String,
) -> Result<String, CommandError> {
    Err(CommandError {
        code: "unsupported".to_owned(),
        message: "PGP not supported on this platform".to_owned(),
    })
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
