use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, WebviewWindow, Window, WindowEvent};
use tracing::warn;

use crate::commands::AppState;

const MIN_WINDOW_WIDTH: u32 = 400;
const MIN_WINDOW_HEIGHT: u32 = 300;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowState {
    pub maximized: bool,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub x: Option<i32>,
    pub y: Option<i32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonitorRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowSnapshot {
    pub visible: bool,
    pub minimized: bool,
    pub maximized: bool,
    pub width: u32,
    pub height: u32,
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapshotUpdate {
    Ignored,
    Unchanged,
    UpdatedDeferred,
    UpdatedFlushNow,
}

/// Applies a captured window snapshot to persisted state while ignoring minimized or hidden states
/// and preserving normal (unmaximized) bounds when maximized.
pub fn apply_window_snapshot(state: &mut WindowState, snap: WindowSnapshot) -> SnapshotUpdate {
    if !snap.visible || snap.minimized {
        return SnapshotUpdate::Ignored;
    }

    if snap.maximized {
        if !state.maximized {
            state.maximized = true;
            return SnapshotUpdate::UpdatedFlushNow;
        }
        return SnapshotUpdate::Unchanged;
    }

    let was_maximized = state.maximized;
    state.maximized = false;

    let mut bounds_changed = false;
    if snap.width >= MIN_WINDOW_WIDTH && snap.height >= MIN_WINDOW_HEIGHT {
        let next_w = Some(snap.width);
        let next_h = Some(snap.height);
        let next_x = Some(snap.x);
        let next_y = Some(snap.y);
        bounds_changed = state.width != next_w
            || state.height != next_h
            || state.x != next_x
            || state.y != next_y;
        if bounds_changed {
            state.width = next_w;
            state.height = next_h;
            state.x = next_x;
            state.y = next_y;
        }
    }

    if was_maximized {
        SnapshotUpdate::UpdatedFlushNow
    } else if bounds_changed {
        SnapshotUpdate::UpdatedDeferred
    } else {
        SnapshotUpdate::Unchanged
    }
}

/// Checks whether a normal window rectangle is sufficiently visible on at least one active monitor.
pub fn is_rect_visible_on_monitors(
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    monitors: &[MonitorRect],
) -> bool {
    if width < MIN_WINDOW_WIDTH || height < MIN_WINDOW_HEIGHT {
        return false;
    }
    let left = i64::from(x);
    let top = i64::from(y);
    let right = left + i64::from(width);
    let bottom = top + i64::from(height);

    monitors.iter().any(|m| {
        let m_left = i64::from(m.x);
        let m_top = i64::from(m.y);
        let m_right = m_left + i64::from(m.width);
        let m_bottom = m_top + i64::from(m.height);

        let overlap_w = right.min(m_right) - left.max(m_left);
        let overlap_h = bottom.min(m_bottom) - top.max(m_top);
        let top_ok = top >= m_top - 16 && top <= m_bottom - 48;

        overlap_w >= 100 && overlap_h >= 48 && top_ok
    })
}

pub fn load_window_state_from_path(path: &Path) -> WindowState {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return WindowState::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

pub fn save_window_state_to_path(path: &Path, state: &WindowState) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let bytes = serde_json::to_vec_pretty(state)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
    let tmp_path = path.with_extension("json.tmp");
    if std::fs::write(&tmp_path, &bytes).is_ok() {
        if std::fs::rename(&tmp_path, path).is_ok() {
            return Ok(());
        }
        let _ = std::fs::remove_file(&tmp_path);
    }
    std::fs::write(path, bytes)
}

struct TrackerInner {
    state: WindowState,
    dirty: bool,
}

pub struct WindowStateStore {
    path: PathBuf,
    inner: Mutex<TrackerInner>,
    ready: AtomicBool,
    pending_maximize: AtomicBool,
}

impl WindowStateStore {
    pub fn new(path: PathBuf) -> Self {
        let initial = load_window_state_from_path(&path);
        Self {
            path,
            inner: Mutex::new(TrackerInner {
                state: initial,
                dirty: false,
            }),
            ready: AtomicBool::new(false),
            pending_maximize: AtomicBool::new(false),
        }
    }

    pub fn snapshot(&self) -> WindowState {
        self.inner
            .lock()
            .map(|guard| guard.state.clone())
            .unwrap_or_default()
    }

    pub fn mark_ready(&self) {
        self.ready.store(true, Ordering::SeqCst);
    }

    pub fn is_ready(&self) -> bool {
        self.ready.load(Ordering::SeqCst)
    }

    pub fn set_pending_maximize(&self, value: bool) {
        self.pending_maximize.store(value, Ordering::SeqCst);
    }

    pub fn take_pending_maximize(&self) -> bool {
        self.pending_maximize.swap(false, Ordering::SeqCst)
    }

    pub fn record_snapshot(&self, snap: WindowSnapshot, force_flush: bool) {
        let to_save = {
            let Ok(mut guard) = self.inner.lock() else {
                return;
            };
            let update = apply_window_snapshot(&mut guard.state, snap);
            match update {
                SnapshotUpdate::UpdatedDeferred | SnapshotUpdate::UpdatedFlushNow => {
                    guard.dirty = true;
                }
                SnapshotUpdate::Ignored | SnapshotUpdate::Unchanged => {}
            }
            let should_flush = matches!(update, SnapshotUpdate::UpdatedFlushNow)
                || (force_flush && guard.dirty);
            if should_flush {
                guard.dirty = false;
                Some(guard.state.clone())
            } else {
                None
            }
        };

        if let Some(state) = to_save {
            self.write_state(&state);
        }
    }

    pub fn flush_if_dirty(&self) {
        let to_save = {
            let Ok(mut guard) = self.inner.lock() else {
                return;
            };
            if !guard.dirty {
                return;
            }
            guard.dirty = false;
            guard.state.clone()
        };
        self.write_state(&to_save);
    }

    fn write_state(&self, state: &WindowState) {
        if let Err(err) = save_window_state_to_path(&self.path, state) {
            warn!(error = %err, path = %self.path.display(), "failed to persist main window state");
            if let Ok(mut guard) = self.inner.lock() {
                guard.dirty = true;
            }
        }
    }
}

fn capture_from_window(window: &Window) -> Option<WindowSnapshot> {
    let visible = window.is_visible().ok()?;
    let minimized = window.is_minimized().ok()?;
    let maximized = window.is_maximized().ok()?;
    let size = window.inner_size().ok()?;
    let pos = window.outer_position().ok()?;
    Some(WindowSnapshot {
        visible,
        minimized,
        maximized,
        width: size.width,
        height: size.height,
        x: pos.x,
        y: pos.y,
    })
}

fn capture_from_webview_window(window: &WebviewWindow) -> Option<WindowSnapshot> {
    let visible = window.is_visible().ok()?;
    let minimized = window.is_minimized().ok()?;
    let maximized = window.is_maximized().ok()?;
    let size = window.inner_size().ok()?;
    let pos = window.outer_position().ok()?;
    Some(WindowSnapshot {
        visible,
        minimized,
        maximized,
        width: size.width,
        height: size.height,
        x: pos.x,
        y: pos.y,
    })
}

pub fn restore_main_window(app: &AppHandle, start_in_tray: bool) {
    let state = app.state::<AppState>();
    let saved = state.window_state.snapshot();
    let Some(window) = app.get_webview_window("main") else {
        state.window_state.mark_ready();
        return;
    };

    if let (Some(w), Some(h)) = (saved.width, saved.height) {
        if w >= MIN_WINDOW_WIDTH && h >= MIN_WINDOW_HEIGHT {
            let _ = window.set_size(PhysicalSize::new(w, h));
        }
    }

    if let (Some(x), Some(y), Some(w), Some(h)) = (saved.x, saved.y, saved.width, saved.height) {
        let monitors: Vec<MonitorRect> = window
            .available_monitors()
            .unwrap_or_default()
            .into_iter()
            .map(|m| {
                let pos = m.position();
                let size = m.size();
                MonitorRect {
                    x: pos.x,
                    y: pos.y,
                    width: size.width,
                    height: size.height,
                }
            })
            .collect();
        if is_rect_visible_on_monitors(x, y, w, h, &monitors) {
            let _ = window.set_position(PhysicalPosition::new(x, y));
        }
    }

    if start_in_tray {
        if saved.maximized {
            state.window_state.set_pending_maximize(true);
        }
        let _ = window.hide();
    } else if saved.maximized {
        let _ = window.maximize();
    }

    state.window_state.mark_ready();
}

pub fn handle_main_window_event(window: &Window, event: &WindowEvent) {
    let state = window.app_handle().state::<AppState>();
    if !state.window_state.is_ready() {
        return;
    }

    match event {
        WindowEvent::Resized(_) | WindowEvent::Moved(_) => {
            if let Some(snap) = capture_from_window(window) {
                state.window_state.record_snapshot(snap, false);
            }
        }
        WindowEvent::Focused(false)
        | WindowEvent::CloseRequested { .. }
        | WindowEvent::Destroyed => {
            if let Some(snap) = capture_from_window(window) {
                state.window_state.record_snapshot(snap, true);
            }
            state.window_state.flush_if_dirty();
        }
        _ => {}
    }
}

pub fn save_main_window_state(app: &AppHandle) {
    let state = app.state::<AppState>();
    if let Some(window) = app.get_webview_window("main") {
        if let Some(snap) = capture_from_webview_window(&window) {
            state.window_state.record_snapshot(snap, true);
        }
    }
    state.window_state.flush_if_dirty();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn normal_snap(x: i32, y: i32, width: u32, height: u32) -> WindowSnapshot {
        WindowSnapshot {
            visible: true,
            minimized: false,
            maximized: false,
            width,
            height,
            x,
            y,
        }
    }

    #[test]
    fn maximize_preserves_normal_bounds_and_flushes_on_transitions() {
        let mut state = WindowState::default();
        assert_eq!(
            apply_window_snapshot(&mut state, normal_snap(100, 80, 1280, 800)),
            SnapshotUpdate::UpdatedDeferred
        );
        assert_eq!(
            state,
            WindowState {
                maximized: false,
                width: Some(1280),
                height: Some(800),
                x: Some(100),
                y: Some(80),
            }
        );

        let max_snap = WindowSnapshot {
            visible: true,
            minimized: false,
            maximized: true,
            width: 1920,
            height: 1040,
            x: -8,
            y: -8,
        };
        assert_eq!(
            apply_window_snapshot(&mut state, max_snap),
            SnapshotUpdate::UpdatedFlushNow
        );
        assert!(state.maximized);
        assert_eq!(state.width, Some(1280));
        assert_eq!(state.height, Some(800));
        assert_eq!(state.x, Some(100));
        assert_eq!(state.y, Some(80));
        assert_eq!(
            apply_window_snapshot(&mut state, max_snap),
            SnapshotUpdate::Unchanged
        );

        assert_eq!(
            apply_window_snapshot(&mut state, normal_snap(120, 90, 1300, 820)),
            SnapshotUpdate::UpdatedFlushNow
        );
        assert!(!state.maximized);
        assert_eq!(state.width, Some(1300));
        assert_eq!(state.height, Some(820));
        assert_eq!(state.x, Some(120));
        assert_eq!(state.y, Some(90));
    }

    #[test]
    fn minimized_and_hidden_snapshots_are_ignored() {
        let mut state = WindowState {
            maximized: true,
            width: Some(1280),
            height: Some(800),
            x: Some(40),
            y: Some(50),
        };
        let expected = state.clone();

        assert_eq!(
            apply_window_snapshot(
                &mut state,
                WindowSnapshot {
                    visible: true,
                    minimized: true,
                    maximized: false,
                    width: 160,
                    height: 28,
                    x: -32000,
                    y: -32000,
                },
            ),
            SnapshotUpdate::Ignored
        );
        assert_eq!(
            apply_window_snapshot(
                &mut state,
                WindowSnapshot {
                    visible: false,
                    minimized: false,
                    maximized: false,
                    width: 1000,
                    height: 700,
                    x: 10,
                    y: 10,
                },
            ),
            SnapshotUpdate::Ignored
        );
        assert_eq!(state, expected);
    }

    #[test]
    fn monitor_visibility_rejects_disconnected_and_tiny_rects() {
        let monitors = [
            MonitorRect {
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
            },
            MonitorRect {
                x: 1920,
                y: 0,
                width: 1920,
                height: 1080,
            },
        ];
        assert!(is_rect_visible_on_monitors(100, 100, 1280, 800, &monitors));
        assert!(is_rect_visible_on_monitors(2000, 80, 1280, 800, &monitors));
        assert!(!is_rect_visible_on_monitors(
            2000,
            80,
            1280,
            800,
            &monitors[..1]
        ));
        assert!(!is_rect_visible_on_monitors(-5000, 80, 1280, 800, &monitors));
        assert!(!is_rect_visible_on_monitors(100, 100, 300, 200, &monitors));
        assert!(!is_rect_visible_on_monitors(100, 100, 1280, 800, &[]));
    }

    #[test]
    fn window_state_round_trips_and_handles_missing_or_corrupt_files() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("nested").join("window-state.json");
        assert_eq!(load_window_state_from_path(&path), WindowState::default());

        let saved = WindowState {
            maximized: true,
            width: Some(1440),
            height: Some(900),
            x: Some(50),
            y: Some(60),
        };
        save_window_state_to_path(&path, &saved).expect("save");
        assert_eq!(load_window_state_from_path(&path), saved);

        std::fs::write(&path, "{not-valid-json").expect("corrupt");
        assert_eq!(load_window_state_from_path(&path), WindowState::default());
    }
}
