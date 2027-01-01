//! The one place that says whether the app's own update, scan, and preview code runs, and whether UAssetTool may do what that code declines.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// Settings, Library: Fast scans and updates. Whether each of them runs while its variable is not set.
static FAST: AtomicBool = AtomicBool::new(true);

pub(crate) fn set_fast(on: bool) {
    FAST.store(on, Relaxed);
}

pub(crate) fn on(switch: &str) -> bool {
    told(std::env::var_os(switch).as_deref(), FAST.load(Relaxed))
}

fn told(set: Option<&std::ffi::OsStr>, unset: bool) -> bool {
    match set.and_then(std::ffi::OsStr::to_str) {
        Some("1") => true,
        Some("0") => false,
        _ => unset,
    }
}

/// Settings, Library: Use UAssetTool for what the app cannot do.
static FALLBACK: AtomicBool = AtomicBool::new(true);
/// Set to 1, UAssetTool stays out whatever the setting says.
pub(crate) const TOOL_OFF: &str = "REPAKXTRA_TOOL_OFF";

pub(crate) fn set_fallback(on: bool) {
    FALLBACK.store(on, Relaxed);
}

pub(crate) fn fallback() -> bool {
    FALLBACK.load(Relaxed) && std::env::var_os(TOOL_OFF).is_none_or(|v| v != "1")
}

pub(crate) const OFF: &str = "The app could not do this one by itself, and using UAssetTool for that is off in Settings, Library.";

/// Whether UAssetTool may be asked now. It always may while the app's own code is off.
pub(crate) fn tool_may() -> Result<(), String> {
    if fallback() || !crate::xtra_native_route::enabled() { Ok(()) } else { Err(crate::xtra_ops::refused(OFF)) }
}

#[tauri::command]
pub fn xtra_own_code() -> serde_json::Value {
    serde_json::json!({ "updates": crate::xtra_native_route::enabled(), "scans": crate::xtra_scan_native::enabled(), "fallback": fallback() })
}

#[cfg(test)]
mod tests {
    use super::told;

    #[test]
    fn a_set_variable_wins_over_the_default() {
        for unset in [false, true] {
            assert!(told(Some("1".as_ref()), unset) && !told(Some("0".as_ref()), unset));
            assert_eq!((told(None, unset), told(Some("".as_ref()), unset)), (unset, unset));
        }
    }

    #[test]
    fn settings_saved_before_the_switch_came_leave_it_on() {
        let mut saved = serde_json::to_value(crate::AppState::default()).unwrap();
        assert_eq!(saved.as_object_mut().unwrap().remove("fast_scans"), Some(true.into()));
        assert!(serde_json::from_value::<crate::AppState>(saved.clone()).unwrap().fast_scans);
        saved["fast_scans"] = false.into();
        assert!(!serde_json::from_value::<crate::AppState>(saved).unwrap().fast_scans);
    }
}
