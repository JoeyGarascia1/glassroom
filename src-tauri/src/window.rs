//! The window's place on the screen, and bringing it to the front or sending it away.
use crate::commands::TauriAppState;
use glass_core::config::AppConfig;
use glass_core::window_frame::{Rect, WindowFrame};
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::{AppHandle, LogicalPosition, LogicalSize, Manager, WebviewWindow, Window};

fn frame_file() -> PathBuf {
    AppConfig::app_support_dir().join("window.json")
}

/// The latest frame, and whether it still has to be written.
#[derive(Default)]
pub struct FrameMemory(Mutex<(Option<WindowFrame>, bool)>);

/// Puts the window where it was last time, then shows it. It is created hidden, so it never jumps.
pub fn open(window: &WebviewWindow) {
    let screens: Vec<Rect> = window
        .available_monitors()
        .unwrap_or_default()
        .iter()
        .map(|m| {
            let scale = m.scale_factor();
            let (at, size) = (m.position().to_logical::<f64>(scale), m.size().to_logical::<f64>(scale));
            Rect { x: at.x, y: at.y, width: size.width, height: size.height }
        })
        .collect();
    if let Some(frame) = WindowFrame::load(&frame_file()).and_then(|f| f.on(&screens)) {
        let Rect { x, y, width, height } = frame.rect;
        let placed = window
            .set_size(LogicalSize::new(width, height))
            .and_then(|()| window.set_position(LogicalPosition::new(x, y)))
            .and_then(|()| if frame.maximized { window.maximize() } else { Ok(()) });
        if let Err(err) = placed {
            tracing::warn!("The window could not be put back where it was: {err}");
        }
    }
    if let Err(err) = window.show().and_then(|()| window.set_focus()) {
        tracing::error!("The window could not be shown: {err}");
    }
    tracing::info!(
        shown = window.is_visible().unwrap_or(false),
        frame = ?current_frame(&window.as_ref().window()),
        screens = screens.len(),
        "Window opened"
    );
}

/// `None` in full screen, which macOS arranges by itself.
fn current_frame(window: &Window) -> Option<WindowFrame> {
    if window.is_fullscreen().ok()? {
        return None;
    }
    let scale = window.scale_factor().ok()?;
    let at = window.outer_position().ok()?.to_logical::<f64>(scale);
    let size = window.inner_size().ok()?.to_logical::<f64>(scale);
    Some(WindowFrame {
        rect: Rect { x: at.x, y: at.y, width: size.width, height: size.height },
        maximized: window.is_maximized().ok()?,
    })
}

/// Called whenever the window moved or changed its size.
pub fn moved(window: &Window) {
    let Some(mut now) = current_frame(window) else { return };
    let state = window.state::<TauriAppState>();
    let mut memory = state.frame.0.lock().unwrap_or_else(|e| e.into_inner());
    if now.maximized {
        // Keep the size it goes back to
        now.rect = memory.0.map_or(now.rect, |before| before.rect);
    }
    if memory.0 != Some(now) {
        *memory = (Some(now), true);
    }
}

/// Writes the frame if it changed: when the user turns to another app, and on quit.
pub fn save_frame(app: &AppHandle) {
    let state = app.state::<TauriAppState>();
    let mut memory = state.frame.0.lock().unwrap_or_else(|e| e.into_inner());
    if let (Some(frame), true) = *memory {
        match frame.save(&frame_file()) {
            Ok(()) => memory.1 = false,
            Err(err) => tracing::warn!("The window's place was not saved: {err}"),
        }
    }
}

/// Configures macOS Spaces collection behavior:
/// - Floating (`always_on_top`): follows across all Spaces and full-screen apps (`CanJoinAllSpaces | FullScreenAuxiliary`)
/// - Normal: moves to the active Space when summoned (`MoveToActiveSpace`)
pub fn apply_spaces_behavior(window: &WebviewWindow, always_on_top: bool) {
    #[cfg(target_os = "macos")]
    {
        let win = window.clone();
        let _ = window.run_on_main_thread(move || unsafe {
            use cocoa::base::{id, nil};
            use objc::{msg_send, sel, sel_impl};
            let Ok(ns_ptr) = win.ns_window() else {
                return;
            };
            let ns_win = ns_ptr as id;
            if ns_win == nil {
                return;
            }
            // NSWindowCollectionBehaviorCanJoinAllSpaces = 1 << 0 (1)
            // NSWindowCollectionBehaviorMoveToActiveSpace = 1 << 1 (2)
            // NSWindowCollectionBehaviorFullScreenAuxiliary = 1 << 8 (256)
            let behavior: usize = if always_on_top { 1 | 256 } else { 2 };
            let _: () = msg_send![ns_win, setCollectionBehavior: behavior];
        });
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (window, always_on_top);
    }
}

/// Brings the window to the front, whether it was closed, minimized, hidden or behind others.
pub fn show(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    let _ = app.show();
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// The show/hide shortcut. In front: back to the app the user came from. Otherwise: here, with the
/// cursor in the message box.
pub fn summon(app: &AppHandle) {
    let Some(window) = app.get_webview_window("main") else { return };
    if window.is_visible().unwrap_or(false) && window.is_focused().unwrap_or(false) {
        #[cfg(target_os = "macos")]
        let _ = app.hide();
        #[cfg(not(target_os = "macos"))]
        let _ = window.minimize();
        return;
    }
    show(app);
    tell(&window, "summon", "");
}

/// Sends a request to the interface at once, past the paced event stream.
pub fn tell(window: &WebviewWindow, what: &str, detail: &str) {
    let detail = serde_json::Value::from(detail);
    let script = format!(
        "window.dispatchEvent(new CustomEvent('glassroom:{what}', {{ detail: {detail} }}))"
    );
    if let Err(err) = window.eval(script) {
        tracing::warn!("The interface did not get '{what}': {err}");
    }
}

/// Whether macOS is set to Reduce Transparency. WebKit doesn't tell web pages.
pub fn reduces_transparency() -> bool {
    #[cfg(target_os = "macos")]
    unsafe {
        use cocoa::base::{NO, id, nil};
        use objc::{class, msg_send, sel, sel_impl};
        let workspace: id = msg_send![class!(NSWorkspace), sharedWorkspace];
        if workspace == nil {
            return false;
        }
        let reduce: objc::runtime::BOOL =
            msg_send![workspace, accessibilityDisplayShouldReduceTransparency];
        reduce != NO
    }
    #[cfg(not(target_os = "macos"))]
    false
}
