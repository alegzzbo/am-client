use super::{dto::CommandError, AppState};
use crate::core::error::CoreError;

#[cfg(windows)]
fn prepare_document(
    name: &str,
    bytes: &[u8],
) -> std::io::Result<(tempfile::TempDir, std::path::PathBuf)> {
    let mut ext = name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    if ext.is_empty() || ext.len() > 32 || !ext.bytes().all(|c| c.is_ascii_alphanumeric()) {
        ext = "bin".to_owned();
    }
    // Never use a sender-controlled basename or an existing file for shell activation.
    let dir = tempfile::Builder::new().prefix("AM-Client-").tempdir()?;
    let path = dir.path().join(format!("Attachment.{ext}"));
    std::fs::write(&path, bytes)?;
    let mut zone = path.as_os_str().to_os_string();
    zone.push(":Zone.Identifier");
    std::fs::write(zone, b"[ZoneTransfer]\r\nZoneId=3\r\n")?;
    Ok((dir, path))
}

#[cfg(windows)]
fn use_default_app(ext: &str) -> bool {
    matches!(
        ext,
        "vsd"
            | "vsdx"
            | "doc"
            | "docx"
            | "xls"
            | "xlsx"
            | "ppt"
            | "pptx"
            | "odt"
            | "ods"
            | "odp"
            | "rtf"
            | "txt"
            | "csv"
            | "pdf"
            | "eml"
            | "msg"
            | "jpg"
            | "jpeg"
            | "png"
            | "bmp"
            | "gif"
            | "webp"
            | "tif"
            | "tiff"
            | "heic"
            | "mp3"
            | "flac"
            | "wav"
            | "ogg"
            | "mp4"
            | "avi"
            | "mov"
            | "mkv"
            | "webm"
            | "zip"
            | "rar"
            | "7z"
            | "gz"
            | "tar"
            | "dwg"
            | "dxf"
            | "log"
            | "json"
            | "xml"
    )
}

#[cfg(windows)]
fn launch(name: &str, bytes: &[u8]) -> std::io::Result<tempfile::TempDir> {
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::null;
    use windows_sys::Win32::System::Com::{
        CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED,
    };
    use windows_sys::Win32::UI::{
        Shell::{SHOpenWithDialog, ShellExecuteW, OAIF_EXEC, OAIF_HIDE_REGISTRATION, OPENASINFO},
        WindowsAndMessaging::SW_SHOWNORMAL,
    };

    let (dir, path) = prepare_document(name, bytes)?;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let default_app = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(use_default_app);
    // Unknown types, scripts and programs are only offered to an explicit viewer.
    // SAFETY: the UTF-16 path and OPENASINFO live until both shell calls return.
    let opened = unsafe {
        let initialized = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0;
        let ok = default_app
            && ShellExecuteW(
                std::ptr::null_mut(),
                windows_sys::w!("open"),
                wide.as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            ) as isize
                > 32;
        let info = OPENASINFO {
            pcszFile: wide.as_ptr(),
            pcszClass: null(),
            oaifInFlags: OAIF_EXEC | OAIF_HIDE_REGISTRATION,
        };
        let result = ok || SHOpenWithDialog(std::ptr::null_mut(), &info) >= 0;
        if initialized {
            CoUninitialize();
        }
        result
    };
    if !opened {
        return Err(std::io::Error::other(
            "Windows не открыла файл. Проверьте программу по умолчанию или сохраните вложение.",
        ));
    }
    Ok(dir)
}

#[cfg(windows)]
fn copy_file(owner: isize, name: &str, bytes: &[u8]) -> std::io::Result<tempfile::TempDir> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::{
        Foundation::GlobalFree,
        System::{
            DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
            Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE},
        },
    };
    let (dir, mut path) = prepare_document(name, bytes)?;
    // Keep the zone marker on the renamed file. Never accept a path or a stream name.
    let leaf = name.rsplit(['/', '\\']).next().unwrap_or("").trim_matches([' ', '.']);
    if !leaf.is_empty() && leaf.len() <= 180 && !leaf.contains([':', '*', '?', '"', '<', '>', '|'])
        && !leaf.chars().any(char::is_control) {
        let target = dir.path().join(leaf);
        if std::fs::rename(&path, &target).is_ok() {
            path = target;
        }
    }
    // DROPFILES header (20 bytes, fWide = TRUE), then a double-NUL UTF-16 file list.
    let mut data = vec![0_u8; 20];
    data[0] = 20;
    data[16] = 1;
    data.extend(path.as_os_str().encode_wide().chain([0, 0]).flat_map(u16::to_le_bytes));
    // SAFETY: allocation size equals data length, clipboard takes ownership only on success.
    unsafe {
        let mem = GlobalAlloc(GMEM_MOVEABLE, data.len());
        if mem.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let dst = GlobalLock(mem);
        if dst.is_null() {
            let err = std::io::Error::last_os_error();
            GlobalFree(mem);
            return Err(err);
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), dst.cast(), data.len());
        GlobalUnlock(mem);
        if OpenClipboard(owner as _) == 0 {
            GlobalFree(mem);
            return Err(std::io::Error::other("Буфер обмена занят. Повторите копирование."));
        }
        let copied = EmptyClipboard() != 0 && !SetClipboardData(15, mem).is_null();
        CloseClipboard();
        if !copied {
            GlobalFree(mem);
            return Err(std::io::Error::other("Windows не удалось скопировать файл"));
        }
    }
    Ok(dir)
}

#[tauri::command]
pub async fn open_attachment(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, AppState>,
    attachment_id: String,
    nested_index: Option<usize>,
    copy: Option<bool>,
) -> Result<(), CommandError> {
    #[cfg(windows)]
    {
        let payload = state.service.get_attachment(&attachment_id).await?;
        let bytes = payload
            .bytes
            .ok_or_else(|| CoreError::NotFound("Вложение недоступно".into()))?;
        let (filename, bytes) = if let Some(index) = nested_index {
            let mail = crate::core::mime::parse_eml_async(bytes).await?;
            let file = mail
                .attachments
                .into_iter()
                .nth(index)
                .ok_or_else(|| CoreError::NotFound("Нет такого вложения".into()))?;
            (file.filename, file.data)
        } else {
            (payload.metadata.filename, bytes)
        };
        let owner = window.hwnd().map_err(|e| CoreError::Sync(e.to_string()))?.0 as isize;
        let dir = tokio::task::spawn_blocking(move || {
            if copy == Some(true) {
                copy_file(owner, &filename, &bytes)
            } else {
                launch(&filename, &bytes)
            }
        })
            .await
            .map_err(CoreError::from)?
            .map_err(CoreError::from)?;
        state
            .open_documents
            .lock()
            .map_err(|_| CoreError::Sync("Ошибка временной папки".into()))?
            .push(dir);
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (window, state, attachment_id, nested_index, copy);
        Err(CoreError::InvalidInput("Сохраните вложение для открытия".into()).into())
    }
}

#[cfg(all(test, windows))]
#[test]
fn temporary_document_is_isolated_marked_and_removed() {
    for bad in [
        "file.vsd.exe",
        "file.lnk",
        "file.vsd:evil",
        "file.bat",
        "file.xlsm",
    ] {
        let (dir, path) = prepare_document(bad, b"x").unwrap();
        assert_eq!(path.parent(), Some(dir.path()));
        assert!(!use_default_app(
            path.extension().unwrap().to_str().unwrap()
        ));
    }
    let (dir, path) = prepare_document(r"..\..\Схема.VSD", b"visio").unwrap();
    assert!(use_default_app("vsd") && use_default_app("pdf"));
    assert!(!use_default_app("unregistered"));
    assert_eq!(path, dir.path().join("Attachment.vsd"));
    assert_eq!(std::fs::read(&path).unwrap(), b"visio");
    assert!(
        std::fs::read_to_string(path.with_extension("vsd:Zone.Identifier"))
            .unwrap()
            .contains("ZoneId=3")
    );
    drop(dir);
    assert!(!path.exists());
}
