use base64::{engine::general_purpose::STANDARD, Engine};
use tauri::{AppHandle, Manager};

const RATE: u32 = 22050;

fn wav(pcm: &[u8]) -> Vec<u8> {
    let len = pcm.len() as u32;
    let mut bytes = Vec::with_capacity(pcm.len() + 44);
    bytes.extend(b"RIFF");
    bytes.extend((36 + len).to_le_bytes());
    bytes.extend(b"WAVEfmt ");
    bytes.extend(16u32.to_le_bytes());
    bytes.extend(1u16.to_le_bytes()); // Linear PCM
    bytes.extend(1u16.to_le_bytes()); // Mono
    bytes.extend(RATE.to_le_bytes());
    bytes.extend((RATE * 2).to_le_bytes());
    bytes.extend(2u16.to_le_bytes());
    bytes.extend(16u16.to_le_bytes());
    bytes.extend(b"data");
    bytes.extend(len.to_le_bytes());
    bytes.extend(pcm);
    bytes
}

#[cfg(any(windows, test))]
fn chime() -> Vec<u8> {
    let mut pcm = Vec::new();
    for i in 0..RATE {
        let t = f64::from(i) / f64::from(RATE);
        let note = |hz: f64, time: f64| {
            let time = time.max(0.0);
            (time * std::f64::consts::TAU * hz).sin()
                * (-6.0 * time).exp()
                * (time * 150.0).min(1.0)
        };
        let sample = 14000.0 * (note(660.0, t) + note(880.0, t - 0.16));
        pcm.extend((sample as i16).to_le_bytes());
    }
    wav(&pcm)
}

fn sounds_dir(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    app.path()
        .app_data_dir()
        .map(|dir| dir.join("sounds"))
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn import_sound(app: AppHandle, name: String, pcm: String) -> Result<String, String> {
    if pcm.len() > RATE as usize * 80 {
        return Err("Максимальная длительность звука — 30 секунд".into());
    }
    let bytes = STANDARD.decode(pcm).map_err(|e| e.to_string())?;
    if bytes.is_empty() || bytes.len() % 2 != 0 {
        return Err("Пустая или повреждённая запись".into());
    }
    let stem: String = name
        .chars()
        .filter(|c| c.is_alphanumeric() || " -_.".contains(*c))
        .take(80)
        .collect();
    let file = format!("{}-{stem}.wav", uuid::Uuid::new_v4());
    let dir = sounds_dir(&app)?;
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| e.to_string())?;
    tokio::fs::write(dir.join(&file), wav(&bytes))
        .await
        .map_err(|e| e.to_string())?;
    Ok(file)
}

#[cfg(windows)]
pub fn register_windows(app: &AppHandle) -> anyhow::Result<()> {
    use windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    let id = &app.config().identifier;
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER)
        .create_subkey(format!(r"Software\Classes\AppUserModelId\{id}"))?;
    key.set_value("DisplayName", &"AM Client")?;
    let icon = app.path().app_data_dir()?.join("notification-icon.png");
    std::fs::write(&icon, include_bytes!("../../icons/128x128.png"))?;
    key.set_value("IconUri", &icon.to_string_lossy().to_string())?;
    let wide: Vec<u16> = id.encode_utf16().chain([0]).collect();
    // SAFETY: the identifier is a live NUL-terminated UTF-16 string.
    let result = unsafe { SetCurrentProcessExplicitAppUserModelID(wide.as_ptr()) };
    windows::core::HRESULT(result).ok()?;
    Ok(())
}

#[cfg(windows)]
pub fn play(app: &AppHandle, file: Option<&str>) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FILENAME, SND_NODEFAULT};
    let dir = sounds_dir(app)?;
    let custom = file.filter(|s| is_sound_name(s)).map(|s| dir.join(s));
    let path = match custom.filter(|p| p.is_file()) {
        Some(path) => path,
        None => {
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let path = dir.join("chime.wav");
            if !path.exists() {
                std::fs::write(&path, chime()).map_err(|e| e.to_string())?;
            }
            path
        }
    };
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: SND_FILENAME takes a NUL-terminated path, not an in-memory sound buffer.
    let ok = unsafe {
        PlaySoundW(
            path.as_ptr(),
            std::ptr::null_mut(),
            SND_FILENAME | SND_ASYNC | SND_NODEFAULT,
        )
    };
    if ok == 0 {
        Err("Windows не удалось воспроизвести звук".into())
    } else {
        Ok(())
    }
}

fn is_sound_name(file: &str) -> bool {
    file.ends_with(".wav")
        && file
            .chars()
            .all(|c| c.is_alphanumeric() || " -_.".contains(c))
        && file
            .get(..36)
            .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
}

pub(super) fn export_clip(app: &AppHandle, file: &str) -> Option<String> {
    if !is_sound_name(file) {
        return None;
    }
    let data = std::fs::read(sounds_dir(app).ok()?.join(file)).ok()?;
    let pcm = data.get(44..)?;
    (pcm.len() <= RATE as usize * 60 && data == wav(pcm)).then(|| STANDARD.encode(pcm))
}

pub(super) fn restore_clip(app: &AppHandle, file: &str, encoded: &str) -> Result<(), String> {
    if !is_sound_name(file) || encoded.len() > RATE as usize * 80 {
        return Err("Повреждён звук в файле настроек".into());
    }
    let pcm = STANDARD.decode(encoded).map_err(|e| e.to_string())?;
    if pcm.is_empty() || pcm.len() % 2 != 0 {
        return Err("Повреждена звуковая дорожка".into());
    }
    let dir = sounds_dir(app)?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(file);
    if !path.exists() {
        use std::io::Write;
        std::fs::File::create_new(path).and_then(|mut f| f.write_all(&wav(&pcm))).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn play(_: &AppHandle, _: Option<&str>) -> Result<(), String> {
    Err("Используется звуковой сигнал WebView".into())
}

#[tauri::command]
pub fn test_notification(
    app: AppHandle,
    file: Option<String>,
    sound: bool,
    banner: bool,
) -> Result<(), String> {
    if sound {
        play(&app, file.as_deref())?;
    }
    #[cfg(windows)]
    if banner {
        super::events::show_windows_toast(
            &app,
            &crate::core::events::DesktopNotificationEvent {
                account_id: String::new(),
                folder_id: String::new(),
                message_id: None,
                title: "AM Client".into(),
                body: "Проверка уведомлений о новых письмах".into(),
                is_summary: false,
                count: 1,
                play_sound: false,
                sound_file: None,
                sound_only: false,
            },
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    // Explicit, local Windows smoke test. Never load the mail database or start sync workers.
    #[cfg(windows)]
    #[test]
    #[ignore = "registers the application and shows a real Windows notification"]
    fn windows_notification_smoke() {
        let client = tauri::Builder::default()
            .any_thread()
            .build(tauri::generate_context!())
            .expect("Tauri test app");
        let handle = client.handle();
        std::fs::create_dir_all(handle.path().app_data_dir().expect("application data"))
            .expect("create application directory");
        register_windows(handle).expect("register AM Client");
        test_notification(handle.clone(), None, true, true).expect("sound and banner");
        std::thread::sleep(std::time::Duration::from_secs(2));
    }

    #[test]
    fn notification_audio_format_and_paths() {
        let audio = chime();
        assert_eq!(&audio[..4], b"RIFF");
        assert_eq!(audio.len(), 44 + RATE as usize * 2);
        assert!(audio[44..].iter().any(|b| *b != 0));
        assert!(is_sound_name(&format!(
            "{}-Почта.wav",
            uuid::Uuid::new_v4()
        )));
        assert!(!is_sound_name("../other.wav"));
        assert!(!is_sound_name(r"C:\test.wav"));
    }
}
