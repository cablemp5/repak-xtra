//! repakxtra: launch_record is 0 while the game starts, then the old value is put back (up to 30 s); one restore per install
//! A second launch keeps the first launch's old value, and a Skip Launcher toggle cancels the restore so it is not undone

use std::sync::{Mutex, MutexGuard};
use std::{time::{Duration, SystemTime}, fs, io::{self, Write}, path::{Path, PathBuf}};

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
enum Record {
    Absent,
    File { bytes: Vec<u8>, readonly: bool },
}

/// Pin the install before launch so retargeting a junction cannot redirect the restore.
pub fn record_in(root: &Path) -> io::Result<PathBuf> {
    Ok(root.canonicalize()?.join("launch_record"))
}

pub fn started_here(record: &Path, exe: &Path) -> bool {
    record.parent().is_some_and(|root| exe.canonicalize().is_ok_and(|path| path.starts_with(root)))
}

#[cfg(any(target_os = "linux", test))]
fn wine_prefix(env: &[std::ffi::OsString]) -> Option<PathBuf> {
    let value = |key: &str| env.iter().find_map(|v| v.to_str()?.strip_prefix(key).filter(|v| !v.is_empty()).map(PathBuf::from));
    value("WINEPREFIX=").or_else(|| value("STEAM_COMPAT_DATA_PATH=").map(|p| p.join("pfx")))
        .or_else(|| value("HOME=").map(|p| p.join(".wine")))
}

#[cfg(any(target_os = "linux", test))]
pub fn game_argument(arg: &str, env: &[std::ffi::OsString]) -> Option<PathBuf> {
    let path = arg.trim_matches('"').replace('\\', "/");
    if !path.rsplit('/').next()?.eq_ignore_ascii_case("marvel-win64-shipping.exe") { return None; }
    let Some((drive, tail)) = path.split_once(":/") else { return Some(path.into()); };
    if drive.len() != 1 || !drive.as_bytes()[0].is_ascii_alphabetic() { return None; }
    let device = wine_prefix(env)?.join("dosdevices").join(format!("{}:", drive.to_ascii_lowercase()));
    device.is_dir().then(|| device.join(tail.trim_start_matches('/')))
}

// A distinct file per install lets a second start take over without losing the first setting.
fn receipt(path: &Path) -> PathBuf {
    use sha2::{Digest, Sha256};
    #[cfg(not(test))]
    let dir = crate::app_dir();
    #[cfg(test)]
    let dir = path.parent().unwrap().join("test-profile");
    dir.join(format!("launch-restore-{:x}.json", Sha256::digest(path.as_os_str().as_encoded_bytes())))
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Saved {
    path: PathBuf,
    original: Record,
    started: SystemTime,
    id: u64,
}

pub struct Launch {
    pub id: u64,
    previous: Option<Saved>,
}

fn saved(path: &Path) -> io::Result<Option<Saved>> {
    let bytes = match fs::read(receipt(path)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    let saved: Saved = match serde_json::from_slice(&bytes) {
        Ok(s) => s,
        Err(e) => {
            log::warn!("Ignoring damaged launcher backup: {e}");
            return Ok(None);
        }
    };
    if saved.path != path {
        log::warn!("Ignoring launcher backup for another install");
        return Ok(None);
    }
    Ok(Some(saved))
}

fn save(s: &Saved) -> io::Result<()> {
    let file = receipt(&s.path);
    fs::create_dir_all(file.parent().unwrap())?;
    crate::xtra_datadir::write_atomic_bytes(&file, &serde_json::to_vec(s)?)
}

fn read(path: &Path) -> io::Result<Record> {
    let meta = match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Record::Absent),
        other => other?,
    };
    if !meta.is_file() {
        return Err(io::Error::other("Expected a regular launch_record"));
    }
    Ok(Record::File { bytes: fs::read(path)?, readonly: meta.permissions().readonly() })
}

impl Record {
    fn temporary(&self) -> bool {
        matches!(self, Self::File { bytes, .. } if bytes.as_slice() == b"0")
    }

    fn enabled(&self) -> bool {
        matches!(self, Self::File { bytes, .. } if bytes.trim_ascii() == b"0")
    }
}

pub fn skip(path: &Path) -> io::Result<Launch> {
    let current = read(path)?;
    let previous = saved(path)?.filter(|_| current.temporary());
    let original = previous.as_ref().map_or_else(|| current.clone(), |s| s.original.clone());
    let id = rand::random();
    save(&Saved { path: path.into(), original, started: SystemTime::now(), id })?;
    let launch = Launch { id, previous };
    if let Err(e) = set(path, "0", &current) {
        undo_skip(path, launch)?;
        return Err(e);
    }
    Ok(launch)
}

// A failed second start leaves the first launch's restore in charge.
pub fn undo_skip(path: &Path, launch: Launch) -> io::Result<()> {
    match launch.previous {
        Some(previous) => save(&previous),
        None => finish(path, launch.id).map(|_| ()),
    }
}

fn set(path: &Path, value: &str, _original: &Record) -> io::Result<()> {
    // Windows refuses to replace a read-only destination. Never remove it before the swap.
    #[cfg(windows)]
    if matches!(_original, Record::File { readonly: true, .. }) {
        let meta = fs::symlink_metadata(path)?;
        if !meta.is_file() { return Err(io::Error::other("Expected a regular launch_record")); }
        let mut writable = meta.permissions();
        writable.set_readonly(false);
        fs::set_permissions(path, writable)?;
        if let Err(e) = crate::xtra_datadir::write_atomic(path, value) {
            fs::set_permissions(path, meta.permissions())?;
            return Err(e);
        }
        return Ok(());
    }
    crate::xtra_datadir::write_atomic(path, value)
}

/// A missing or changed file is a later choice. Only our exact temporary value can be undone.
pub fn finish(path: &Path, id: u64) -> io::Result<bool> {
    let Some(s) = saved(path)?.filter(|s| s.id == id) else { return Ok(false) };
    let current = read(path)?;
    if current.temporary() && current != s.original {
        match s.original {
            Record::Absent => fs::remove_file(path)?,
            Record::File { bytes, readonly } => crate::xtra_datadir::replace_with(path, |f| {
                f.write_all(&bytes)?;
                if readonly {
                    let mut perms = f.metadata()?.permissions();
                    perms.set_readonly(true);
                    f.set_permissions(perms)?;
                }
                f.sync_all()
            })?,
        }
    }
    fs::remove_file(receipt(path))?;
    Ok(current.temporary())
}

// Allow the same 30-second launch window and two-second settle time after a restart.
fn recovery(path: &Path, now: SystemTime) -> io::Result<Option<(u64, Duration)>> {
    let Some(s) = saved(path)? else { return Ok(None) };
    let age = now.duration_since(s.started).unwrap_or_default();
    Ok(Some((s.id, Duration::from_secs(32).saturating_sub(age))))
}

pub fn recover(mods: &Path) {
    let Some(root) = mods.ancestors().nth(5) else { return };
    let Ok(path) = record_in(root) else { return };
    let (id, wait) = match recovery(&path, SystemTime::now()) {
        Ok(Some(job)) => job,
        Ok(None) => return,
        Err(e) => { log::warn!("Could not read launcher backup: {e}"); return; }
    };
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(wait).await;
        let _guard = file_lock();
        if let Err(e) = finish(&path, id) {
            log::warn!("Could not restore launch_record: {e}");
        }
    });
}

/// The player's choice, even while the temporary launch record says to skip.
pub fn enabled(path: &Path) -> io::Result<bool> {
    let current = read(path)?;
    if current.temporary() {
        if let Some(s) = saved(path)? { return Ok(s.original.enabled()); }
    }
    Ok(current.enabled())
}

pub fn toggle(path: &Path) -> io::Result<bool> {
    let on = !enabled(path)?;
    set(path, if on { "0" } else { "6" }, &read(path)?)?;
    match fs::remove_file(receipt(path)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(on),
    }
}

/// Held from reading launch_record to writing it (launch, restore, toggle), so none of them interleave.
pub fn file_lock() -> MutexGuard<'static, ()> {
    static FILE: Mutex<()> = Mutex::new(());
    FILE.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn a_listed_process_tells_its_path_without_a_full_process_list() {
        use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
        let mut s = System::new();
        let me = Pid::from_u32(std::process::id());
        s.refresh_processes_specifics(ProcessesToUpdate::Some(&[me]), true, ProcessRefreshKind::new().with_exe(UpdateKind::Always));
        let exe = s.process(me).and_then(|p| p.exe()).expect("the process has a path");
        assert!(started_here(&exe.canonicalize().unwrap().with_file_name("launch_record"), exe));
        assert!(!started_here(&tempfile::tempdir().unwrap().path().canonicalize().unwrap().join("launch_record"), exe));
    }

    #[test]
    fn game_paths_from_wine_keep_the_install() {
        let game = Path::new("/games/A/Marvel-Win64-Shipping.exe");
        assert_eq!(game_argument(game.to_str().unwrap(), &[]).as_deref(), Some(game));
        assert_eq!(game_argument(r"C:\other\Marvel-Win64-Shipping.exe", &[]), None);
        assert_eq!(game_argument(r"Z:\games\A\Not-Marvel-Win64-Shipping.exe", &[]), None);
        assert_eq!(wine_prefix(&["WINEPREFIX=/other".into(), "STEAM_COMPAT_DATA_PATH=/one".into()]), Some("/other".into()));
        assert_eq!(wine_prefix(&["STEAM_COMPAT_DATA_PATH=/two".into()]), Some("/two/pfx".into()));
        assert_eq!(wine_prefix(&["HOME=/home/player".into()]), Some("/home/player/.wine".into()));
        assert_eq!(game_argument(r"C:\\games\A\Marvel-Win64-Shipping.exe", &[]), None);
        #[cfg(target_os = "linux")]
        {
            let t = tempfile::tempdir().unwrap();
            for prefix in ["one", "two"] {
                let root = t.path().join(prefix);
                let device = root.join("dosdevices/c:");
                fs::create_dir_all(&device).unwrap();
                let env = [format!("WINEPREFIX={}", root.display()).into()];
                assert_eq!(game_argument(r"C:\games\A\Marvel-Win64-Shipping.exe", &env), Some(device.join("games/A/Marvel-Win64-Shipping.exe")));
                assert_eq!(game_argument(r"C:\\games\A\Marvel-Win64-Shipping.exe", &env), Some(device.join("games/A/Marvel-Win64-Shipping.exe")));
            }
        }
    }

    #[test]
    fn a_first_launch_restores_the_missing_record_even_after_a_second_start() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("launch_record");
        let first = skip(&path).unwrap().id;
        let second = skip(&path).unwrap().id;
        assert!(!finish(&path, first).unwrap());
        assert_eq!(fs::read(&path).unwrap(), b"0");
        assert!(!enabled(&path).unwrap());
        assert!(finish(&path, second).unwrap());
        assert!(!path.exists());
        let id = skip(&path).unwrap().id;
        fs::write(&path, "6").unwrap();
        assert!(!finish(&path, id).unwrap());
        assert_eq!(fs::read(&path).unwrap(), b"6");
    }

    #[test]
    fn a_toggle_during_start_uses_the_saved_setting() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("launch_record");
        fs::write(&path, "6").unwrap();
        let id = skip(&path).unwrap().id;
        assert!(!enabled(&path).unwrap());
        assert!(toggle(&path).unwrap());
        assert!(!finish(&path, id).unwrap());
        assert_eq!(fs::read(&path).unwrap(), b"0");
        assert!(enabled(&path).unwrap());
    }

    #[test]
    fn failed_start_restores_the_exact_record_or_its_absence() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("launch_record");
        undo_skip(&path, skip(&path).unwrap()).unwrap();
        assert!(!path.exists());
        fs::write(&path, "6\r\n").unwrap();
        let original = skip(&path).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"0");
        undo_skip(&path, original).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"6\r\n");
        fs::write(&path, [0xff]).unwrap();
        let mut permissions = path.metadata().unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&path, permissions).unwrap();
        let original = skip(&path).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"0");
        undo_skip(&path, original).unwrap();
        assert!(path.metadata().unwrap().permissions().readonly());
        assert_eq!(fs::read(&path).unwrap(), [0xff]);
    }

    #[test]
    #[cfg(windows)]
    fn aliases_share_the_first_record_and_a_toggle_cancels_both() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("Install");
        fs::create_dir(&root).unwrap();
        let a = record_in(&root).unwrap();
        let b = record_in(&tmp.path().join("INSTALL")).unwrap();
        let exe = root.join("Marvel-Win64-Shipping.exe");
        let other = tmp.path().join("Marvel-Win64-Shipping.exe");
        fs::write(&exe, "").unwrap();
        fs::write(&other, "").unwrap();
        assert!(started_here(&b, &exe));
        assert!(!started_here(&a, &other));
        fs::write(&a, "6").unwrap();
        let one = skip(&a).unwrap().id;
        let two = skip(&b).unwrap().id;
        assert!(!finish(&a, one).unwrap());
        assert!(finish(&b, two).unwrap());
        assert_eq!(fs::read(&a).unwrap(), b"6");
        let three = skip(&a).unwrap().id;
        assert!(toggle(&b).unwrap());
        assert!(!finish(&a, three).unwrap());
    }

    #[test]
    fn a_toggle_switches_the_value_also_when_it_is_missing_or_read_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("launch_record");
        assert!(toggle(&path).unwrap());
        assert_eq!(fs::read(&path).unwrap(), b"0");
        let mut permissions = path.metadata().unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&path, permissions).unwrap();
        assert!(!toggle(&path).unwrap());
        assert_eq!(fs::read(&path).unwrap(), b"6");
        fs::write(&path, [0xff]).unwrap();
        assert!(toggle(&path).unwrap());
    }

    #[test]
    #[cfg(windows)]
    fn a_toggle_that_cannot_write_keeps_the_old_value_and_the_restore() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("launch_record");
        fs::write(&path, "2").unwrap();
        let id = skip(&path).unwrap().id;
        let denied = crate::hidden_command("icacls").arg(dir.path()).args(["/deny", "*S-1-1-0:(WD)"]).output().unwrap();
        assert!(denied.status.success());
        assert!(toggle(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"0");
        assert_eq!(saved(&path).unwrap().unwrap().id, id);
    }

    #[test]
    #[cfg(windows)]
    fn a_toggle_that_cannot_read_the_value_changes_nothing() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("launch_record");
        fs::write(&path, "0").unwrap();
        let held = fs::OpenOptions::new().read(true).share_mode(4).open(&path).unwrap(); // others may only delete it
        assert!(toggle(&path).is_err());
        drop(held);
        assert_eq!(fs::read(&path).unwrap(), b"0");
    }

    #[test]
    fn a_toggle_or_second_launch_takes_over_the_restore() {
        let one = tempfile::tempdir().unwrap();
        let two = tempfile::tempdir().unwrap();
        let a = record_in(one.path()).unwrap();
        let b = record_in(two.path()).unwrap();
        fs::write(&a, "6").unwrap();
        fs::write(&b, "2").unwrap();
        let first = skip(&a).unwrap().id;
        let other = skip(&b).unwrap().id;
        undo_skip(&a, skip(&a).unwrap()).unwrap();
        assert!(finish(&a, first).unwrap(), "failed launches leave the first restore active");
        assert_eq!(fs::read(&a).unwrap(), b"6");
        assert!(finish(&b, other).unwrap());
        assert_eq!(fs::read(&b).unwrap(), b"2");
    }

    #[test]
    fn an_unsaved_backup_never_leaves_a_temporary_zero() {
        let dir = tempfile::tempdir().unwrap();
        let path = record_in(dir.path()).unwrap();
        fs::write(&path, "6").unwrap();
        fs::write(receipt(&path).parent().unwrap(), "not a directory").unwrap();
        assert!(skip(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"6");
    }

    #[test]
    fn restart_waits_for_startup_then_restores_exact_bytes_permissions_or_absence() {
        let dir = tempfile::tempdir().unwrap();
        let path = record_in(dir.path()).unwrap();
        drop(skip(&path).unwrap());
        let start = saved(&path).unwrap().unwrap().started;
        let (id, wait) = recovery(&path, start + Duration::from_secs(2)).unwrap().unwrap();
        assert_eq!(wait, Duration::from_secs(30));
        assert_eq!(fs::read(&path).unwrap(), b"0");
        assert_eq!(recovery(&path, start + Duration::from_secs(32)).unwrap(), Some((id, Duration::ZERO)));
        assert!(finish(&path, id).unwrap());
        assert!(!path.exists() && !receipt(&path).exists());

        fs::write(&path, [0xff, 13, 10]).unwrap();
        let mut perms = path.metadata().unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&path, perms).unwrap();
        let original = read(&path).unwrap();
        drop(skip(&path).unwrap());
        let (id, _) = recovery(&path, SystemTime::now()).unwrap().unwrap();
        assert!(finish(&path, id).unwrap());
        assert_eq!(read(&path).unwrap(), original);
        assert!(!receipt(&path).exists());
    }

    #[cfg(windows)]
    #[test]
    fn failed_restore_keeps_the_backup_for_the_next_start() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = record_in(dir.path()).unwrap();
        fs::write(&path, "6").unwrap();
        let id = skip(&path).unwrap().id;
        let held = fs::OpenOptions::new().read(true).share_mode(1).open(&path).unwrap();
        assert!(finish(&path, id).is_err());
        drop(held);
        assert!(!enabled(&path).unwrap());
        let (retry, _) = recovery(&path, SystemTime::now()).unwrap().unwrap();
        assert!(finish(&path, retry).unwrap());
        assert_eq!(fs::read(&path).unwrap(), b"6");
        assert!(!receipt(&path).exists());
    }

    #[test]
    fn restart_respects_a_toggle_a_changed_file_and_a_new_launch() {
        let dir = tempfile::tempdir().unwrap();
        let path = record_in(dir.path()).unwrap();
        fs::write(&path, "6").unwrap();
        drop(skip(&path).unwrap());
        let (id, _) = recovery(&path, SystemTime::now()).unwrap().unwrap();
        assert!(toggle(&path).unwrap());
        assert!(!finish(&path, id).unwrap());
        assert_eq!(fs::read(&path).unwrap(), b"0");
        assert!(!toggle(&path).unwrap());
        drop(skip(&path).unwrap());
        let (id, _) = recovery(&path, SystemTime::now()).unwrap().unwrap();
        let newer = skip(&path).unwrap().id;
        assert!(!finish(&path, id).unwrap());
        fs::write(&path, b"0\n").unwrap();
        assert!(!finish(&path, newer).unwrap());
        assert_eq!(fs::read(&path).unwrap(), b"0\n");
        assert!(!receipt(&path).exists());
    }

    #[test]
    fn recovery_ignores_damaged_backups_and_other_installs() {
        let one = tempfile::tempdir().unwrap();
        let two = tempfile::tempdir().unwrap();
        let a = record_in(one.path()).unwrap();
        let b = record_in(two.path()).unwrap();
        fs::write(&a, "6").unwrap();
        let id = skip(&a).unwrap().id;
        fs::write(&b, "0").unwrap();
        fs::create_dir_all(receipt(&b).parent().unwrap()).unwrap();
        fs::copy(receipt(&a), receipt(&b)).unwrap();
        assert!(recovery(&b, SystemTime::now()).unwrap().is_none());
        assert!(!finish(&b, id).unwrap());
        let mut damaged: serde_json::Value = serde_json::from_slice(&fs::read(receipt(&a)).unwrap()).unwrap();
        damaged["path"] = serde_json::to_value(&b).unwrap();
        damaged.as_object_mut().unwrap().remove("original");
        for bytes in [serde_json::to_vec(&damaged).unwrap(), b"{".to_vec()] {
            fs::write(receipt(&b), bytes).unwrap();
            assert!(recovery(&b, SystemTime::now()).unwrap().is_none());
            assert!(!finish(&b, id).unwrap());
        }
        assert_eq!(fs::read(&a).unwrap(), b"0");
        assert_eq!(fs::read(&b).unwrap(), b"0");
    }
}
