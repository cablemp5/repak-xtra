//! repakxtra: a dropped archive is unpacked once and its folder kept for Install or Quick Organize, saving a 2 s unpack

use std::path::{Path, PathBuf};
use std::sync::Mutex;

struct Kept {
    /// the drop it belongs to, so no other one takes or deletes it. Empty: the install window's
    drop: String,
    /// the archive's stamp when it was unpacked
    stamp: String,
    dir: PathBuf,
}
static KEPT: Mutex<Vec<Kept>> = Mutex::new(Vec::new());

/// the archive's path and SHA-256, so a change that keeps size and times still unpacks it again
pub(crate) fn stamp(archive: &Path) -> Option<String> {
    Some(format!("{}|{}", archive.display(), crate::xtra_update::sha256_file(archive).ok()?))
}

/// Unpacks into a fresh run folder. A failed unpack leaves no folder behind.
pub fn unpack(archive: &Path) -> Result<PathBuf, String> {
    use crate::install_mod::install_mod_logic::archives::{extract_7z, extract_rar, extract_zip};
    let dir = crate::xtra_vfx::run_work_dir("archives")?;
    let (src, out) = (archive.to_string_lossy(), dir.to_string_lossy());
    let done = match archive.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase().as_str() {
        "zip" => extract_zip(&src, &out).map_err(|e| e.to_string()),
        "rar" => extract_rar(&src, &out).map_err(|e| e.to_string()),
        _ => extract_7z(&src, &out).map_err(|e| e.to_string()),
    };
    match done {
        Ok(()) => Ok(dir),
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dir);
            Err(e)
        }
    }
}

/// kept for Install only once the drop has read it, so Cancel or another drop never deletes it mid-read
/// keep false (nothing in it to install) deletes the folder
pub struct Unpacked {
    pub dir: PathBuf,
    drop: String,
    pub stamp: Option<String>,
    pub keep: std::cell::Cell<bool>,
}

impl Drop for Unpacked {
    fn drop(&mut self) {
        let Some(s) = self.stamp.take().filter(|_| self.keep.get()) else {
            let _ = std::fs::remove_dir_all(&self.dir);
            return;
        };
        let older = {
            let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
            let older = kept.iter().position(|k| k.drop == self.drop && k.stamp == s).map(|i| kept.swap_remove(i).dir); // the same archive dropped again
            kept.push(Kept { drop: std::mem::take(&mut self.drop), stamp: s, dir: self.dir.clone() });
            older
        };
        if let Some(d) = older {
            let _ = std::fs::remove_dir_all(d);
        }
    }
}

pub fn unpack_for_drop(archive: &Path, drop: &str) -> Result<Unpacked, String> {
    // hash before the unpack: an archive replaced in between fails the match, never old content under a new stamp
    let stamp = stamp(archive);
    Ok(Unpacked { dir: unpack(archive)?, drop: drop.into(), stamp, keep: std::cell::Cell::new(true) })
}

/// The stamp of an archive this drop has a folder of, None when there is none: then nothing is hashed.
fn kept_stamp(archive: &Path, drop: &str) -> Option<String> {
    let path = format!("{}|", archive.display());
    let any = KEPT.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|k| k.drop == drop && k.stamp.starts_with(&path));
    any.then(|| stamp(archive)).flatten()
}

/// Where this archive, as it is now, was unpacked for the install window, while Install has not taken it.
pub(crate) fn kept_dir(archive: &Path) -> Option<PathBuf> {
    dir_of(archive, "")
}

/// Where this archive, as it is now, was unpacked by `drop`. It stays that drop's until `forget_drop`.
pub(crate) fn dir_of(archive: &Path, drop: &str) -> Option<PathBuf> {
    let now = kept_stamp(archive, drop)?;
    KEPT.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|k| k.drop == drop && k.stamp == now && k.dir.is_dir()).map(|k| k.dir.clone())
}

pub fn take_or_unpack(archive: &Path) -> Result<PathBuf, String> {
    let kept = kept_stamp(archive, "").and_then(|s| {
        let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
        let i = kept.iter().position(|k| k.drop.is_empty() && k.stamp == s && k.dir.is_dir())?;
        Some(kept.swap_remove(i).dir)
    });
    kept.map_or_else(|| unpack(archive), Ok)
}

/// The install window's. A Quick Organize running beside it keeps its own.
pub fn forget() {
    forget_drop("");
}

fn forget_drop(drop: &str) {
    let gone: Vec<_> = KEPT.lock().unwrap_or_else(|e| e.into_inner()).extract_if(.., |k| k.drop == drop).collect();
    for k in gone {
        let _ = std::fs::remove_dir_all(k.dir);
    }
}

/// Off the window's thread: an unpacked archive can be thousands of files.
#[tauri::command(async)]
pub fn forget_unpacked_archives(drop_id: Option<String>) {
    forget_drop(&drop_id.unwrap_or_default());
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    #[test]
    fn kept_until_taken_and_fresh_after_a_change() {
        let tmp = tempfile::tempdir().unwrap();
        let zip_path = tmp.path().join("m.zip");
        let mut z = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
        z.start_file("a/x.pak", zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(b"pak").unwrap();
        z.finish().unwrap();

        let u = super::unpack_for_drop(&zip_path, "").unwrap();
        let kept = u.dir.clone();
        assert!(kept.join("a/x.pak").is_file());
        assert_eq!(super::kept_dir(&zip_path), None, "nor told of before that");
        drop(u); // kept only once the drop has read it
        assert_eq!(super::kept_dir(&zip_path).as_ref(), Some(&kept));
        assert_eq!(super::take_or_unpack(&zip_path).unwrap(), kept, "Install reuses the drop's folder");
        let again = super::take_or_unpack(&zip_path).unwrap();
        assert_ne!(again, kept, "taken once: a second install unpacks fresh");
        assert_eq!(super::kept_dir(&zip_path), None);

        let u = super::unpack_for_drop(&zip_path, "").unwrap();
        let dropped = u.dir.clone();
        drop(u);
        let skipped = super::unpack_for_drop(&zip_path, "").unwrap();
        skipped.keep.set(false); // nothing in it to install: deleted, and the kept one stays
        let gone = skipped.dir.clone();
        drop(skipped);
        assert!(!gone.exists() && dropped.exists());
        let mut bytes = std::fs::read(&zip_path).unwrap();
        let at = std::fs::metadata(&zip_path).unwrap().modified().unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        std::fs::write(&zip_path, bytes).unwrap();
        assert_eq!(super::kept_dir(&zip_path), None, "another archive under its name is not what was unpacked");
        std::fs::File::options().write(true).open(&zip_path).unwrap().set_modified(at).unwrap();
        // the same size and change time with other bytes never reuses the old folder
        let after = super::take_or_unpack(&zip_path);
        assert!(after.map_or(true, |d| d != dropped));
        assert_eq!(super::dir_of(&zip_path, "other"), None, "never another drop's");
        let quick = super::unpack_for_drop(&zip_path, "quick");
        let quick_dir = quick.as_ref().ok().map(|u| u.dir.clone());
        drop(quick);
        super::forget();
        assert!(!dropped.exists(), "forget deletes what is still kept");
        assert!(quick_dir.is_none_or(|d| d.is_dir()), "but no other drop's");
        super::forget_drop("quick");
        for d in [kept, again] {
            let _ = std::fs::remove_dir_all(d);
        }
    }
}
