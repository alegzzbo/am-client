pub mod accounts;
pub mod dto;
pub mod documents;
pub mod events;
pub mod extras;
pub mod mail;
pub mod rules;
pub mod settings;
pub mod sounds;
pub mod sync;
pub mod updates;

#[cfg(test)]
mod tests;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::core::service::MailService;
use crate::core::sync::background::BackgroundWorkerHandle;

/// Shared Tauri managed application state holding the core [`MailService`], tray quit flag,
/// and background IMAP IDLE / queue worker handle.
#[derive(Clone)]
pub struct AppState {
    pub service: Arc<MailService>,
    pub window_state: Arc<crate::window_state::WindowStateStore>,
    #[cfg(windows)]
    open_documents: Arc<Mutex<Vec<tempfile::TempDir>>>,
    is_quitting: Arc<AtomicBool>,
    worker: Arc<Mutex<Option<BackgroundWorkerHandle>>>,
}

impl AppState {
    pub fn new(service: MailService, window_state_path: std::path::PathBuf) -> Self {
        Self {
            service: Arc::new(service),
            window_state: Arc::new(crate::window_state::WindowStateStore::new(window_state_path)),
            #[cfg(windows)]
            open_documents: Arc::default(),
            is_quitting: Arc::new(AtomicBool::new(false)),
            worker: Arc::new(Mutex::new(None)),
        }
    }

    pub fn set_worker(&self, handle: BackgroundWorkerHandle) {
        if let Ok(mut guard) = self.worker.lock() {
            *guard = Some(handle);
        }
    }

    pub fn is_quitting(&self) -> bool {
        self.is_quitting.load(Ordering::SeqCst)
    }

    pub fn request_quit(&self) {
        #[cfg(windows)]
        if let Ok(mut documents) = self.open_documents.lock() {
            documents.clear();
        }
        self.is_quitting.store(true, Ordering::SeqCst);
        if let Ok(mut guard) = self.worker.lock() {
            if let Some(handle) = guard.take() {
                handle.shutdown();
            }
        }
    }
}

/// Lightweight health check command confirming the Tauri command bridge is wired.
#[tauri::command]
pub fn health_check() -> &'static str {
    "ok"
}
