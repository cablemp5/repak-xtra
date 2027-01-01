//! repakxtra: saved webview data (its repakxtra.* keys) is shared by the stable, test, and dev copies, and the newest save wins
//! File %APPDATA%\repakxtra\webview-storage.json as {"at": ms, "data": {...}}, old bare data still reads. Entries are first kept in webview-storage.backup.json

use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

/// one write at a time, and a late save never replaces a newer snapshot
static WRITING: Mutex<u64> = Mutex::new(0);

pub(crate) const MAX_BYTES: usize = 32 * 1024 * 1024;

fn file(name: &str) -> PathBuf {
    crate::app_dir().join(name)
}

/// An object of string values under repakxtra.* names, so no copy ever loads anything else.
pub(crate) fn checked_data(v: &serde_json::Value) -> bool {
    v.as_object().is_some_and(|m| m.iter().all(|(k, v)| k.starts_with("repakxtra.") && v.is_string()))
}

/// `{"at": n, "data": {...}}`, or the first version's bare data object. Gives its `at`, 0 for bare data.
fn checked(text: &str) -> Result<u64, String> {
    if text.len() > MAX_BYTES {
        return Err("The saved data is too large to copy".into());
    }
    let v: serde_json::Value = serde_json::from_str(text).map_err(|e| format!("Not a storage copy: {e}"))?;
    match (v.get("at"), v.get("data")) {
        (Some(at), Some(data)) => at.as_u64().filter(|_| checked_data(data)),
        _ => checked_data(&v).then_some(0),
    }.ok_or_else(|| "Not a storage copy".into())
}

/// Written through a temporary file, so a crash mid-write never leaves half a copy. The caller has `checked` the text.
fn write(path: PathBuf, text: &str) -> Result<(), String> {
    fs::create_dir_all(path.parent().ok_or("No folder to save in")?).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text).map_err(|e| e.to_string())?;
    fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

#[tauri::command(async)]
pub fn xtra_storage_snapshot_write(text: String) -> Result<(), String> {
    save_newest(&WRITING, file("webview-storage.json"), &text)
}

fn save_newest(newest: &Mutex<u64>, path: PathBuf, text: &str) -> Result<(), String> {
    let at = checked(text); // outside the lock, once
    let mut newest = newest.lock().unwrap_or_else(|e| e.into_inner());
    let at = match at {
        Ok(at) => at,
        // one that is no storage copy is still passed over when it is older, else its error is told
        Err(e) => {
            let at = serde_json::from_str::<serde_json::Value>(text).ok().and_then(|v| v.get("at").and_then(|a| a.as_u64())).unwrap_or(0);
            return if newer(at, *newest) { Err(e) } else { Ok(()) };
        }
    };
    if !newer(at, *newest) {
        return Ok(());
    }
    write(path, text)?;
    *newest = at;
    Ok(())
}

/// Pure: whether a snapshot taken at `at` may replace the newest one written this session (`newest`, 0 before any).
fn newer(at: u64, newest: u64) -> bool {
    at >= newest
}

#[tauri::command(async)]
pub fn xtra_storage_snapshot_read() -> Option<String> {
    fs::read_to_string(file("webview-storage.json")).ok().filter(|t| checked(t).is_ok())
}

/// A copy's own entries, kept just before newer ones from another copy replace them.
#[tauri::command(async)]
pub fn xtra_storage_backup_write(text: String) -> Result<(), String> {
    let _one_at_a_time = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    checked(&text)?;
    write(file("webview-storage.backup.json"), &text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_repakxtra_string_entries_count() {
        assert!(checked(r#"{"at":1760000000000,"data":{"repakxtra.loadouts":"[]","repakxtra.view":"cards"}}"#).is_ok());
        assert!(checked(r#"{"repakxtra.loadouts":"[]"}"#).is_ok(), "the first version's file still reads");
        assert!(checked("{}").is_ok());
        assert!(checked(r#"{"at":1,"data":{"other.key":"x"}}"#).is_err());
        assert!(checked(r#"{"at":"soon","data":{}}"#).is_err());
        assert!(checked(r#"{"other.key":"x"}"#).is_err());
        assert!(checked(r#"{"repakxtra.loadouts":[]}"#).is_err());
        assert!(checked("[1]").is_err() && checked("not json").is_err());
    }

    #[test]
    fn a_save_keeps_every_byte_and_a_refused_one_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("webview-storage.json");
        let (newest, held) = (Mutex::new(0), || fs::read_to_string(dir.path().join("webview-storage.json")).ok());
        let save = |t: &str| save_newest(&newest, path.clone(), t);
        let first = "{\"at\":5,\"data\":{\"repakxtra.a\":\"\\u00e9 é \\\\ [1]\"}}";
        save(first).unwrap();
        assert_eq!((held().as_deref(), *newest.lock().unwrap()), (Some(first), 5), "as it was sent");
        assert!(save(r#"{"at":4,"data":{}}"#).is_ok() && save(r#"{"repakxtra.a":"old"}"#).is_ok(), "older: passed over");
        assert!(save(r#"{"at":6,"data":{"other":"x"}}"#).is_err() && save(r#"{"at":4,"data":{"other":"x"}}"#).is_ok());
        assert_eq!((held().as_deref(), *newest.lock().unwrap()), (Some(first), 5));
        assert!(save("not json").is_ok(), "no time counts as 0, older than the newest");
        assert!(save_newest(&Mutex::new(0), path.clone(), "not json").is_err());
        let same_time = r#"{"at":5,"data":{"repakxtra.a":"new"}}"#;
        save(same_time).unwrap();
        assert_eq!(held().as_deref(), Some(same_time));
    }

    #[test]
    fn a_late_older_snapshot_never_replaces_a_newer_one() {
        assert!(newer(5, 0) && newer(5, 5));
        assert!(!newer(4, 5));
    }
}
