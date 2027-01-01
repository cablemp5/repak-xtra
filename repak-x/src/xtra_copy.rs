//! repakxtra: a copy is told apart by its file stamps, so an update never replaces a file that was renamed or swapped meanwhile
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// volume and file number tell apart a copy with the same size and time put at the same path
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct FileStamp {
    pub size: u64,
    pub modified: u64,
    pub volume: u64,
    /// as text: a file number can pass 2^53, which a JavaScript number would round (and never match again)
    pub file: String,
}

/// update_mod plans only a copy that is still exactly this stamp
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct CopyStamp {
    #[serde(flatten)]
    pub main: FileStamp,
    pub parts: Vec<Option<FileStamp>>,
}

const PARTS: [&str; 3] = ["utoc", "ucas", "sig"];

/// The copy whose main file is `main`, as it is now, or None when that file is gone.
pub fn copy_stamp(main: &Path) -> Option<CopyStamp> {
    let mut parts = Vec::new();
    for ext in PARTS {
        let path = crate::xtra_bundle::companion(main, ext);
        parts.push(if path.try_exists().ok()? { Some(stamp(&path)?) } else { None });
    }
    Some(CopyStamp { main: stamp(main)?, parts })
}

/// The file's stamp, or None when it is not there (or not a file, or its number cannot be read).
pub fn stamp(path: &Path) -> Option<FileStamp> {
    let meta = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
    let modified = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis();
    let (volume, file) = crate::xtra_journal::id(path)?;
    Some(FileStamp { size: meta.len(), modified: u64::try_from(modified).ok()?, volume, file: file.to_string() })
}

const CHANGED: &str = "The installed mod changed. Check the Library and try again.";
pub(crate) const SHARED: &str = "This mod has two copies with the same name. Delete one copy first, then replace the other.";

#[derive(Clone, Debug)]
pub struct Guard {
    main: PathBuf,
    expect: CopyStamp,
}

impl Guard {
    pub fn new(main: &Path, expect: CopyStamp) -> Result<Self, String> {
        let guard = Self { main: main.to_owned(), expect };
        guard.verify()?;
        Ok(guard)
    }

    fn verify(&self) -> Result<(), String> {
        if copy_stamp(&self.main).as_ref() != Some(&self.expect) {
            return Err(CHANGED.into());
        }
        if !crate::xtra_bundle::other_mains(&self.main).is_empty() {
            return Err(SHARED.into());
        }
        Ok(())
    }

    pub fn replace(&self, moves: &[(PathBuf, PathBuf)]) -> Result<(), String> {
        let mut owned = vec![self.main.clone()];
        for (ext, part) in ["utoc", "ucas"].iter().zip(&self.expect.parts) {
            if part.is_some() { owned.push(crate::xtra_bundle::companion(&self.main, ext)) }
        }
        let base = crate::xtra_bundle::base(&self.main);
        let verify = || {
            self.verify()?;
            for (_, to) in moves {
                if !crate::xtra_bundle::same_name(&crate::xtra_bundle::base(to), &base)
                    || (to.exists() && !owned.iter().any(|p| crate::xtra_bundle::same_name(p, to))) {
                    return Err(CHANGED.into());
                }
            }
            Ok(())
        };
        verify()?;
        crate::xtra_bundle::replace_verified(moves, &owned, &verify).map(|_| ())
    }
}

#[tauri::command]
pub fn xtra_file_stamp(path: String) -> Option<CopyStamp> {
    copy_stamp(Path::new(&path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_different_file_at_the_same_path_size_and_time_is_refused() {
        let d = tempfile::tempdir().unwrap();
        let main = d.path().join("A.pak");
        let other = d.path().join("B.pak");
        std::fs::write(&main, b"a").unwrap();
        std::fs::write(&other, b"b").unwrap();
        let stamp = copy_stamp(&main).unwrap();
        let when = std::fs::metadata(&main).unwrap().modified().unwrap();
        std::fs::File::options().write(true).open(&other).unwrap().set_modified(when).unwrap();
        std::fs::rename(&main, d.path().join("mine.pak")).unwrap();
        std::fs::rename(&other, &main).unwrap();
        assert_eq!(Guard::new(&main, stamp).unwrap_err(), CHANGED);
    }

    #[test]
    fn a_companion_or_second_copy_that_appears_after_confirmation_stops_the_swap() {
        let d = tempfile::tempdir().unwrap();
        let main = d.path().join("A.pak");
        std::fs::write(&main, b"a").unwrap();
        let guard = Guard::new(&main, copy_stamp(&main).unwrap()).unwrap();
        std::fs::write(main.with_extension("bak_repak"), b"b").unwrap();
        assert_eq!(guard.verify().unwrap_err(), SHARED);
        std::fs::write(main.with_extension("utoc"), b"c").unwrap();
        assert_eq!(guard.verify().unwrap_err(), CHANGED);
    }
}
