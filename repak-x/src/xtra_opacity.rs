//! repakxtra: Settings > Interface > Window opacity. The whole main window, text and all, goes through Windows' layered
//! window alpha (Tauri 2 has no opacity call). The percent is saved with the other settings (AppState.window_opacity)
//! and applied in setup before the first message is pumped, so the window never shows at full opacity first.

use tauri::AppHandle;
#[cfg(windows)]
use tauri::Manager;

pub const FULL: i32 = 100;

pub fn full() -> i32 {
    FULL
}

/// 50 to 100 in steps of 5, whatever the saved file or the page sent.
pub fn clamp(percent: i32) -> i32 {
    (percent.clamp(50, FULL) + 2) / 5 * 5
}

/// Sets the main window's opacity. A window never made translucent is left alone at 100.
#[cfg(windows)]
pub fn apply(app: &AppHandle, percent: i32) {
    const GWL_EXSTYLE: i32 = -20;
    const WS_EX_LAYERED: isize = 0x0008_0000;
    const LWA_ALPHA: u32 = 2;
    extern "system" {
        fn GetWindowLongPtrW(hwnd: isize, index: i32) -> isize;
        fn SetWindowLongPtrW(hwnd: isize, index: i32, value: isize) -> isize;
        fn SetLayeredWindowAttributes(hwnd: isize, key: u32, alpha: u8, flags: u32) -> i32;
    }
    let percent = clamp(percent);
    let Some(hwnd) = app.get_webview_window("main").and_then(|w| w.hwnd().ok()).map(|h| h.0 as isize) else { return };
    // SAFETY: plain user32 calls on this process's own live window handle.
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        if percent == FULL && style & WS_EX_LAYERED == 0 {
            return;
        }
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | WS_EX_LAYERED);
        SetLayeredWindowAttributes(hwnd, 0, u8::try_from(percent * 255 / 100).unwrap_or(u8::MAX), LWA_ALPHA);
    }
}

#[cfg(not(windows))]
pub fn apply(_app: &AppHandle, _percent: i32) {}

/// While the slider is dragged: the window follows at once, and the setting is saved when it is let go.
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
}
