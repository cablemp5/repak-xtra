// repakxtra: the details cache survives restarts: a pak is opened again only when its files changed, which avoids a full library read
use serde::{de::DeserializeOwned, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

static DIRTY: AtomicBool = AtomicBool::new(false);
/// the hash of the character data loaded at launch, and whether a different list has loaded since
static LOADED: std::sync::OnceLock<String> = std::sync::OnceLock::new();
static CHANGED: AtomicBool = AtomicBool::new(false);

fn file() -> PathBuf {
    crate::app_dir().join("repakxtra-details-cache.json")
}

/// a change to the details logic or the character data starts the cache over; the exe's date does not, or every app update would
/// the data file's change time does not either: the daily check saved the same list again, and the new time made the next launch read every pak
fn stamp() -> String {
    stamp_of(env!("REPAKXTRA_DETAILS_LOGIC"), LOADED.get().map(String::as_str))
}

/// Pure.
fn stamp_of(logic: &str, character_data: Option<&str>) -> String {
    format!("{logic}:{}", character_data.unwrap_or("none"))
}

/// once other character data loads, saves get a stamp no launch has, so the next launch starts over even if the old list returns
fn save_stamp(launch: &str, changed: bool) -> String {
    if changed { format!("{launch}+changed") } else { launch.to_string() }
}

/// the hook character_data.rs calls at launch, after an update, and on refresh; a different list loaded later marks every save
pub fn character_data_loaded<T: Serialize>(skins: &[T]) {
    let now = list_hash(skins);
    if *LOADED.get_or_init(|| now.clone()) != now {
        CHANGED.store(true, Ordering::Relaxed);
    }
}

/// A list's items as JSON lines in sorted order, so two lists holding the same items in any order compare the same.
fn sorted_lines<T: Serialize>(items: &[T]) -> Option<Vec<String>> {
    let mut lines = items.iter().map(serde_json::to_string).collect::<Result<Vec<String>, _>>().ok()?;
    lines.sort();
    Some(lines)
}

/// a list is hashed by its items in order: of two rows with one skin id, the later one is the one a lookup finds
/// a list that cannot be written as JSON hashes as unreadable
fn list_hash<T: Serialize>(items: &[T]) -> String {
    use sha2::{Digest, Sha256};
    serde_json::to_vec(items).map_or_else(|_| "unreadable".to_string(), |json| format!("{:x}", Sha256::digest(json)))
}

/// true when the saved JSON holds these items in any order; saving again would change only the file time and add a backup
pub fn same_list<T: Serialize + DeserializeOwned>(path: &Path, items: &[T]) -> bool {
    let saved = std::fs::read(path).ok().and_then(|b| serde_json::from_slice::<Vec<T>>(&b).ok()).and_then(|saved| sorted_lines(&saved));
    saved.is_some() && saved == sorted_lines(items)
}

#[derive(Serialize, serde::Deserialize)]
struct Saved<M> {
    stamp: String,
    entries: M,
}

/// the saved entries, including those of mods moved while the app was closed; the first full scan moves them, the rest leave memory later
pub fn load<T: DeserializeOwned>() -> HashMap<PathBuf, T> {
    std::fs::read(file()).map(|b| parse(&b, &stamp())).unwrap_or_default()
}

/// Pure: the entries in a saved cache, none when it was written under another stamp or cannot be read.
fn parse<T: DeserializeOwned>(bytes: &[u8], stamp: &str) -> HashMap<PathBuf, T> {
    serde_json::from_slice::<Saved<HashMap<PathBuf, T>>>(bytes).ok()
        .filter(|s| s.stamp == stamp)
        .map(|s| s.entries)
        .unwrap_or_default()
}

/// The mods folder changed since its entries were last checked against the disk.
static MODS_CHANGED: AtomicBool = AtomicBool::new(false);

pub fn mods_changed() {
    MODS_CHANGED.store(true, Ordering::Relaxed);
}

/// True once after each change.
pub fn take_mods_changed() -> bool {
    MODS_CHANGED.swap(false, Ordering::Relaxed)
}

/// Asks the disk after the watcher saw a change, again for an entry that was gone, and every ten minutes since a watcher can miss one.
pub fn looks(changed: bool, gone_waiting: bool, turn: u32) -> bool {
    changed || gone_waiting || turn % 40 == 0
}

pub fn mark_dirty() {
    DIRTY.store(true, Ordering::Relaxed);
}

/// True once after each change, so the caller copies the cache only when there is something new to write.
pub fn take_dirty() -> bool {
    DIRTY.swap(false, Ordering::Relaxed)
}

/// written beside the file and swapped in, so a crash never leaves a half cache
/// with drop_gone, entries of files that are gone stay out (memory keeps them until the save loop finds them gone twice)
pub fn save<T: Serialize>(entries: &HashMap<PathBuf, T>, drop_gone: bool) {
    let kept: HashMap<&PathBuf, &T> = entries.iter().filter(|(p, _)| !drop_gone || p.exists()).collect();
    if kept.is_empty() && !entries.is_empty() {
        return; // every file gone at once: the drive dropped out after the check, so the saved copy stays as it was
    }
    let entries = kept;
    let entries = &entries;
    let path = file();
    let tmp = path.with_extension("json.tmp");
    // a path JSON cannot hold (not UTF-8) fails every time: not retried. A disk error is, at the next save.
    let Ok(bytes) = serde_json::to_vec(&Saved { stamp: save_stamp(&stamp(), CHANGED.load(Ordering::Relaxed)), entries }) else { return };
    if std::fs::write(&tmp, bytes).and_then(|_| std::fs::rename(&tmp, &path)).is_err() {
        mark_dirty();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_cache_comes_back_only_under_its_own_stamp() {
        let entries: HashMap<PathBuf, u32> = [(PathBuf::from("C:/mods/a.pak"), 7)].into();
        let bytes = serde_json::to_vec(&Saved { stamp: "1:2".to_string(), entries: &entries }).unwrap();
        assert_eq!(parse::<u32>(&bytes, "1:2"), entries);
        assert!(parse::<u32>(&bytes, "1:3").is_empty(), "a new build or character data starts over");
        assert!(parse::<u32>(b"not json", "1:2").is_empty());
    }

    #[test]
    fn the_disk_is_asked_after_a_change_and_every_ten_minutes() {
        assert!(looks(true, false, 7) && looks(false, true, 7), "a change, and the second look at a gone entry");
        assert_eq!((0..80).filter(|t| looks(false, false, *t)).collect::<Vec<_>>(), [0, 40], "a change the watcher missed waits ten minutes at most");
        mods_changed();
        assert!(take_mods_changed() && !take_mods_changed());
    }

    #[test]
    fn the_stamp_follows_the_character_data_and_the_details_logic() {
        let (one, other) = (list_hash(&["a", "b"]), list_hash(&["a", "c"]));
        assert_eq!(one, list_hash(&["a", "b"]), "the same list, whatever the file's change time or layout");
        assert_ne!(one, other);
        assert_ne!(one, list_hash(&["b", "a"]), "another order can change which of two rows a lookup finds");
        let a = stamp_of("1", Some(&one));
        assert_ne!(a, stamp_of("1", Some(&other)), "other character data starts over");
        assert_ne!(a, stamp_of("2", Some(&one)), "new details logic starts over");
        assert_ne!(a, stamp_of("1", None));
        assert_eq!(save_stamp(&a, false), a, "character data as at launch: the next launch keeps the cache");
        let mixed = save_stamp(&a, true);
        assert!(mixed != a && mixed != stamp_of("1", Some(&other)), "changed while running: no launch has this stamp, whichever list it loads");
    }

    #[test]
    fn a_list_already_on_disk_is_the_same_in_any_order() {
        let path = std::env::temp_dir().join(format!("repakxtra-same-list-{}.json", std::process::id()));
        std::fs::write(&path, "[\n  \"b\",\n  \"a\"\n]").unwrap();
        assert!(same_list(&path, &["a".to_string(), "b".to_string()]));
        assert!(!same_list(&path, &["a".to_string()]), "one fewer");
        assert!(!same_list(&path, &["a".to_string(), "c".to_string()]), "one changed");
        assert!(!same_list(&path, &["a".to_string(), "b".to_string(), "b".to_string()]), "one twice");
        std::fs::write(&path, "not json").unwrap();
        assert!(!same_list(&path, &["a".to_string()]));
        std::fs::remove_file(&path).unwrap();
        assert!(!same_list(&path, &["a".to_string()]), "no file yet");
    }
}
