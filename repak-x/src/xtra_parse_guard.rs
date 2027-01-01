//! repakxtra: a file that makes the native reader end the app is marked before each read, cleared after, and skipped at the next start until it changes

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

/// One read at a time, so the marker always names the one mod being read (the tool's own calls are one at a time too).
static READING: Mutex<()> = Mutex::new(());
/// path without its extension (on and off copies are one mod) -> (its path, its fingerprint when it ended a run)
type Marks = HashMap<String, (String, String)>;
/// Skipped mods, and suspects: mods that ended one run mid-read.
static LISTS: Mutex<Option<(Marks, Marks)>> = Mutex::new(None);

const MARKER: &str = "repakxtra-reading-mod.txt";
const SKIPPED_FILE: &str = "repakxtra-unreadable-mods.json";
const SUSPECTS_FILE: &str = "repakxtra-suspect-mods.json";

#[cfg(not(test))]
fn dir() -> PathBuf {
    crate::app_dir()
}

/// Tests that read a mod's details never touch the real data folder's marker or skipped list.
#[cfg(test)]
fn dir() -> PathBuf {
    std::env::temp_dir().join("repakxtra-test-parse-guard")
}

fn key(path: &Path) -> String {
    crate::xtra_bundle::base(path).to_string_lossy().to_lowercase()
}

fn save(file: &str, marks: &Marks) {
    let _ = std::fs::write(dir().join(file), serde_json::to_vec(marks).unwrap_or_default());
}

/// a kill (Task Manager, an update, a dev restart) leaves the same marker as a crash, so only a second ended run skips the mod
fn take_in(skipped: &mut Marks, suspects: &mut Marks, path: &str, fp: &str) {
    let k = key(Path::new(path));
    if suspects.get(&k).is_some_and(|(_, f)| f == fp) {
        suspects.remove(&k);
        skipped.insert(k, (path.to_string(), fp.to_string()));
    } else {
        suspects.insert(k, (path.to_string(), fp.to_string()));
    }
}

/// Both lists, after taking in a marker the last run left behind.
fn lists() -> MutexGuard<'static, Option<(Marks, Marks)>> {
    let mut s = LISTS.lock().unwrap_or_else(|e| e.into_inner());
    if s.is_none() {
        let read = |file: &str| -> Marks { std::fs::read(dir().join(file)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() };
        let (mut skipped, mut suspects) = (read(SKIPPED_FILE), read(SUSPECTS_FILE));
        let marker = dir().join(MARKER);
        if let Ok(text) = std::fs::read_to_string(&marker) {
            if let Some((fp, path)) = text.split_once('\n') {
                take_in(&mut skipped, &mut suspects, path, fp);
                let skips = skipped.contains_key(&key(Path::new(path)));
                log::warn!("{path} ended the last run while its details were read{}", if skips { " for the second time, so it is skipped until it changes" } else { ": read again, skipped if it happens twice" });
                save(SKIPPED_FILE, &skipped);
                save(SUSPECTS_FILE, &suspects);
            }
            let _ = std::fs::remove_file(&marker);
        }
        *s = Some((skipped, suspects));
    }
    s
}

/// Clears the marker when the read ends, also when it returns early or panics, and clears a suspect that read through.
pub struct Reading {
    _guard: MutexGuard<'static, ()>,
    key: String,
    read: bool,
    marker: PathBuf,
    file: Option<File>,
}

fn mark(path: &Path, text: &str) -> io::Result<File> {
    let mut file = File::create(path).or_else(|e| {
        if e.kind() != io::ErrorKind::NotFound { return Err(e); }
        std::fs::create_dir_all(path.parent().ok_or(e)?)?;
        File::create(path)
    })?;
    file.write_all(text.as_bytes())?;
    Ok(file)
}

impl Reading {
    /// ends the turn without reading, so a suspect stays a suspect
    pub fn skip(mut self) {
        self.read = false;
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        // An empty marker cannot name a suspect. Keep the directory entry for the next read.
        if !self.file.take().is_some_and(|file| file.set_len(0).is_ok()) {
            let _ = std::fs::remove_file(&self.marker);
        }
        if !self.read {
            return;
        }
        let mut s = lists();
        let suspects = &mut s.as_mut().unwrap().1;
        if suspects.remove(&self.key).is_some() {
            save(SUSPECTS_FILE, suspects);
        }
    }
}

/// keeps the result alive for the whole read; Err when this mod ended two earlier runs and its files have not changed since
pub fn reading(path: &Path, fingerprint: &str) -> Result<Reading, String> {
    let key = key(path);
    {
        let mut s = lists();
        let skipped = &mut s.as_mut().unwrap().0;
        match skipped.get(&key) {
            Some((_, fp)) if fp == fingerprint => {
                return Err(format!("Could not be read: {} closed repakxtra twice while it was read, so it is skipped until it changes", path.display()));
            }
            Some(_) => {
                // changed since (a fixed copy): read it again
                skipped.remove(&key);
                save(SKIPPED_FILE, skipped);
            }
            None => {}
        }
    }
    let guard = READING.lock().unwrap_or_else(|e| e.into_inner());
    let marker = dir().join(MARKER);
    let file = mark(&marker, &format!("{fingerprint}\n{}", path.display())).ok();
    // dev builds only: REPAKXTRA_CRASH_READING=<part of a path> ends the app mid-read the way a bad file did, to try this
    #[cfg(debug_assertions)]
    if std::env::var("REPAKXTRA_CRASH_READING").is_ok_and(|p| !p.is_empty() && path.to_string_lossy().contains(&p)) {
        std::process::abort();
    }
    Ok(Reading { _guard: guard, key, read: true, marker, file })
}

/// The skipped mods that are still there, as their current paths (an on or off copy of the one that ended the run).
#[tauri::command]
pub fn unreadable_mods() -> Vec<String> {
    let s = lists();
    s.iter()
        .flat_map(|(skipped, _)| skipped.values())
        .filter_map(|(path, _)| {
            crate::xtra_bundle::mains(Path::new(path)).into_iter().find(|c| c.is_file())
        })
        .map(|p| p.to_string_lossy().into_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{take_in, Marks};

    #[test]
    fn only_a_read_in_progress_names_a_suspect() {
        let temp = tempfile::tempdir().unwrap();
        let marker = temp.path().join("nested").join(super::MARKER);
        for text in ["first fingerprint\nC:/mods/long name.pak", "two\nB.pak"] {
            let guard = super::READING.lock().unwrap_or_else(|e| e.into_inner());
            let file = super::mark(&marker, text).unwrap();
            let reading = super::Reading { _guard: guard, key: String::new(), read: true, marker: marker.clone(), file: Some(file) };
            assert_eq!(std::fs::read_to_string(&marker).unwrap(), text);
            reading.skip();
            assert!(std::fs::read(&marker).unwrap().is_empty());
        }
    }

    #[test]
    fn on_and_off_copies_are_one_mod() {
        use std::path::Path;
        assert_eq!(super::key(Path::new(r"C:\m\A_P.pak")), super::key(Path::new(r"C:\m\a_p.bak_repak")));
        assert_eq!(super::key(Path::new(r"C:\m\A_P.pak")), super::key(Path::new(r"C:\m\A_P.pak.bak_repak")));
        assert_ne!(super::key(Path::new(r"C:\m\A_P.pak")), super::key(Path::new(r"C:\m\B_P.pak")));
    }

    #[test]
    fn one_ended_run_is_a_suspect_and_a_second_skips_the_mod() {
        let (mut skipped, mut suspects) = (Marks::new(), Marks::new());
        take_in(&mut skipped, &mut suspects, r"C:\m\A_P.pak", "f1");
        assert!(skipped.is_empty(), "a kill during a read (a restart, Task Manager) must not skip a good mod");
        assert_eq!(suspects.len(), 1);
        take_in(&mut skipped, &mut suspects, r"C:\m\A_P.pak", "f1");
        assert_eq!(skipped.len(), 1, "the same unchanged file ending a second run is skipped");
        assert!(suspects.is_empty());
    }

    #[test]
    fn a_changed_file_or_another_mod_starts_over() {
        let (mut skipped, mut suspects) = (Marks::new(), Marks::new());
        take_in(&mut skipped, &mut suspects, r"C:\m\A_P.pak", "f1");
        take_in(&mut skipped, &mut suspects, r"C:\m\A_P.pak", "f2");
        take_in(&mut skipped, &mut suspects, r"C:\m\B_P.pak", "f1");
        assert!(skipped.is_empty());
        assert_eq!(suspects.len(), 2);
    }
}
