//! repakxtra: Settings > Interface > Window opacity. Every window, text and all, goes through Windows' layered window
//! alpha (Tauri 2 has no opacity call). The percent is saved with the other settings (AppState.window_opacity). Windows
//! open hidden (tauri.conf.json, the window openers) and `plugin` shows each one once it has the percent, so none
//! shows solid first.

use std::sync::atomic::{AtomicI32, Ordering};
use tauri::plugin::{Builder, TauriPlugin};
use tauri::{AppHandle, Manager, Runtime};

pub const FULL: i32 = 100;
#[cfg(any(windows, test))]
const WS_EX_LAYERED: isize = 0x0008_0000;

/// The percent windows open at, lock-free: windows open on the thread a settings save may wait on.
static CURRENT: AtomicI32 = AtomicI32::new(FULL);

pub fn full() -> i32 {
    FULL
}

/// 50 to 100 in steps of 5, whatever the saved file or the page sent.
pub fn clamp(percent: i32) -> i32 {
    (percent.clamp(50, FULL) + 2) / 5 * 5
}

/// The saved percent, before the first window opens.
pub fn start(percent: i32) {
    CURRENT.store(clamp(percent), Ordering::Relaxed);
}

/// Sets every open window's opacity, and the one later windows open at.
pub fn apply(app: &AppHandle, percent: i32) {
    start(percent);
    for w in app.webview_windows().values() {
        set(w.as_ref().window(), CURRENT.load(Ordering::Relaxed));
    }
}

/// A window takes the current percent as it is made, then shows: every window in the app opens hidden only for this.
pub fn plugin<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("xtra-opacity")
        .on_window_ready(|w| {
            let mut percent = CURRENT.load(Ordering::Relaxed);
            loop {
                set(w.clone(), percent);
                // a save on another thread may have styled this window with a newer percent before this set landed
                let now = CURRENT.load(Ordering::Relaxed);
                if now == percent { break }
                percent = now;
            }
            if !w.is_visible().unwrap_or(false) {
                let _ = w.show();
            }
        })
        .build()
}

/// The extended style for this percent: layered below 100, a plain window again at 100.
#[cfg(any(windows, test))]
fn ex_style(style: isize, percent: i32) -> isize {
    if percent < FULL { style | WS_EX_LAYERED } else { style & !WS_EX_LAYERED }
}

#[cfg(windows)]
fn set<R: Runtime>(window: tauri::Window<R>, percent: i32) {
    const GWL_EXSTYLE: i32 = -20;
    const LWA_ALPHA: u32 = 2;
    const RDW_INVALIDATE_ERASE_FRAME_ALLCHILDREN: u32 = 0x1 | 0x4 | 0x400 | 0x80;
    extern "system" {
        fn GetWindowLongPtrW(hwnd: isize, index: i32) -> isize;
        fn SetWindowLongPtrW(hwnd: isize, index: i32, value: isize) -> isize;
        fn SetLayeredWindowAttributes(hwnd: isize, key: u32, alpha: u8, flags: u32) -> i32;
        fn RedrawWindow(hwnd: isize, rect: *const u8, region: isize, flags: u32) -> i32;
    }
    let Ok(hwnd) = window.hwnd().map(|h| h.0 as isize) else { return };
    // SAFETY: plain user32 calls on this process's own live window handle.
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let next = ex_style(style, percent);
        if next != style {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
        }
        if percent < FULL {
            SetLayeredWindowAttributes(hwnd, 0, u8::try_from(percent * 255 / 100).unwrap_or(u8::MAX), LWA_ALPHA);
        } else if next != style {
            // Windows' own steps for going opaque again: drop the style, then repaint the window and its webview
            RedrawWindow(hwnd, std::ptr::null(), 0, RDW_INVALIDATE_ERASE_FRAME_ALLCHILDREN);
        }
    }
}

#[cfg(not(windows))]
fn set<R: Runtime>(_window: tauri::Window<R>, _percent: i32) {}

/// While the slider is dragged: the windows follow at once, and the setting is saved when it is let go.
#[tauri::command]
pub fn xtra_window_opacity(app: AppHandle, percent: i32) {
    apply(&app, percent);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_values_are_held_to_the_slider() {
        assert_eq!([i32::MIN, -5, 0, 49, 50].map(clamp), [50; 5], "too low or negative");
        assert_eq!([98, 100, 101, 5000, i32::MAX].map(clamp), [100; 5], "too high");
        assert_eq!([52, 53, 72, 73, 97].map(clamp), [50, 55, 70, 75, 95], "off-step values snap to the nearest 5");
        assert!((50..=100).step_by(5).all(|p| clamp(p) == p), "every slider step is kept");
    }

    #[test]
    fn only_a_see_through_window_is_layered() {
        let other = 0x0000_0100; // WS_EX_WINDOWEDGE, kept either way
        assert_eq!(ex_style(other, 95), other | WS_EX_LAYERED, "below 100 turns layering on");
        assert_eq!(ex_style(other | WS_EX_LAYERED, 50), other | WS_EX_LAYERED, "already layered stays layered");
        assert_eq!(ex_style(other | WS_EX_LAYERED, FULL), other, "100 makes it a plain window again");
        assert_eq!(ex_style(other, FULL), other, "a window never made see-through is left as it was");
    }
}
