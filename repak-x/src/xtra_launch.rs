//! repakxtra: launch_record is 0 while the game starts, then the old value is put back (up to 30 s); one restore per install
//! A second launch keeps the first launch's old value, and a Skip Launcher toggle cancels the restore so it is not undone

use std::sync::{Mutex, MutexGuard};
use std::{collections::BTreeMap, fs, io::{self, Write}, path::{Path, PathBuf}};

#[derive(Debug, PartialEq)]
pub struct Record { bytes: Vec<u8>, readonly: bool }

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

pub fn skip(path: &Path) -> io::Result<Option<Record>> {
    let original = match fs::read(path) {
        Ok(bytes) => Some(Record { bytes, readonly: fs::symlink_metadata(path)?.permissions().readonly() }),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    // Windows refuses to replace a read-only destination. Never remove it before the swap.
    #[cfg(windows)]
    if original.as_ref().is_some_and(|r| r.readonly) {
        let meta = fs::symlink_metadata(path)?;
        if !meta.is_file() { return Err(io::Error::other("Expected a regular launch_record")); }
        let mut writable = meta.permissions();
        writable.set_readonly(false);
        fs::set_permissions(path, writable)?;
        if let Err(e) = crate::xtra_datadir::write_atomic(path, "0") {
            fs::set_permissions(path, meta.permissions())?;
            return Err(e);
        }
        return Ok(original);
    }
    crate::xtra_datadir::write_atomic(path, "0")?;
    Ok(original)
}

pub fn undo_skip(path: &Path, original: Option<Record>) -> io::Result<()> {
    match original {
        Some(record) => crate::xtra_datadir::replace_with(path, |f| {
            f.write_all(&record.bytes)?;
            if record.readonly {
                let mut perms = f.metadata()?.permissions();
                perms.set_readonly(true);
                f.set_permissions(perms)?;
            }
            Ok(())
        }),
        None => fs::remove_file(path),
    }
}

/// Held from reading launch_record to writing it (launch, restore, toggle), so none of them interleave.
pub fn file_lock() -> MutexGuard<'static, ()> {
    static FILE: Mutex<()> = Mutex::new(());
    FILE.lock().unwrap_or_else(|e| e.into_inner())
}

static PENDING: Mutex<BTreeMap<PathBuf, (u64, Option<Record>)>> = Mutex::new(BTreeMap::new());
static NEXT: Mutex<u64> = Mutex::new(0);

/// Starts a launch with the value read from launch_record now: returns this launch's id.
pub fn begin(path: &Path, read_now: Option<Record>) -> u64 {
    let id = {
        let mut n = NEXT.lock().unwrap();
        *n += 1;
        *n
    };
    let mut p = PENDING.lock().unwrap();
    p.entry(path.to_owned()).or_insert((id, read_now)).0 = id;
    id
}

/// The value to restore for launch `id`, or None when a later launch or a toggle took over.
pub fn finish(path: &Path, id: u64) -> Option<Record> {
    let mut p = PENDING.lock().unwrap();
    match p.get(path) {
        Some((pending, _)) if *pending == id => p.remove(path).and_then(|(_, v)| v),
        _ => None,
    }
}

/// A manual Skip Launcher toggle: no pending restore may overwrite it.
pub fn cancel(path: &Path) {
    PENDING.lock().unwrap().remove(path);
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let one = begin(&a, skip(&a).unwrap());
        let two = begin(&b, skip(&b).unwrap());
        assert_eq!(finish(&a, one), None);
        undo_skip(&b, finish(&b, two)).unwrap();
        assert_eq!(fs::read(&a).unwrap(), b"6");
        let three = begin(&a, skip(&a).unwrap());
        cancel(&b);
        assert_eq!(finish(&a, three), None);
    }

    #[test]
    fn a_toggle_or_second_launch_takes_over_the_restore() {
        let (a, b) = (Path::new("A/launch_record"), Path::new("B/launch_record"));
        let record = |byte| Some(Record { bytes: vec![byte], readonly: true });
        let one = begin(a, record(b'6'));
        let two = begin(b, record(b'2'));
        let three = begin(a, record(b'0'));
        assert_eq!(finish(b, two), record(b'2'), "another install keeps its own setting");
        assert_eq!(finish(a, one), None, "launch three took over");
        assert_eq!(finish(a, three), record(b'6'));
        let four = begin(b, record(b'6'));
        let five = begin(a, record(b'2'));
        cancel(b);
        assert_eq!(finish(b, four), None, "a toggle cancels the restore");
        assert_eq!(finish(a, five), record(b'2'));
    }
}
