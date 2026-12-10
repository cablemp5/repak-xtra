//! The Project Galacta check opens a bundle's file list (a multi-megabyte .utoc or a pak) each time the Library asks.
//! A bundle that has the same size and modified time as when it was last read answers from here instead.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

type Seen = (u64, SystemTime, bool);

fn seen() -> &'static Mutex<HashMap<PathBuf, Seen>> {
    static SEEN: OnceLock<Mutex<HashMap<PathBuf, Seen>>> = OnceLock::new();
    SEEN.get_or_init(Default::default)
}

/// Whether `file` lists the Galacta asset, from the last read when its size and modified time are unchanged.
/// `probe` reads the listing: `None` (unreadable or empty) is never kept, so the next ask reads again.
pub fn has_asset(file: &Path, probe: impl FnOnce() -> Option<bool>) -> Option<bool> {
    let stamp = std::fs::metadata(file).ok().and_then(|m| Some((m.len(), m.modified().ok()?)));
    if let Some((len, mtime)) = stamp {
        if let Some(&(l, t, found)) = seen().lock().unwrap().get(file) {
            if (l, t) == (len, mtime) {
                return Some(found);
            }
        }
    }
    let found = probe()?;
    if let Some((len, mtime)) = stamp {
        seen().lock().unwrap().insert(file.to_path_buf(), (len, mtime, found));
    }
    Some(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::time::Duration;

    #[test]
    fn an_unchanged_file_is_read_once_and_a_changed_one_again() {
        let dir = std::env::temp_dir().join(format!("xtra-galacta-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("ProjectGalacta_9999999_P.utoc");
        std::fs::write(&f, b"one").unwrap();
        let reads = Cell::new(0);
        let ask = |answer: Option<bool>| {
            has_asset(&f, || {
                reads.set(reads.get() + 1);
                answer
            })
        };

        assert_eq!(ask(Some(true)), Some(true));
        assert_eq!(ask(Some(false)), Some(true), "same size and time: the kept answer, no read");
        assert_eq!(reads.get(), 1);

        std::fs::write(&f, b"three").unwrap(); // another size
        assert_eq!(ask(Some(false)), Some(false), "a new size reads again");
        assert_eq!(reads.get(), 2);

        // the same size with a later modified time reads again too
        let t = std::fs::metadata(&f).unwrap().modified().unwrap();
        std::fs::File::options().write(true).open(&f).unwrap().set_modified(t + Duration::from_secs(5)).unwrap();
        assert_eq!(ask(Some(true)), Some(true), "a new time reads again");
        assert_eq!(reads.get(), 3);

        // a listing that could not be read is not kept
        std::fs::write(&f, b"seven77").unwrap();
        assert_eq!(ask(None), None);
        assert_eq!(ask(Some(true)), Some(true));
        assert_eq!(reads.get(), 5);

        // a file that is gone is never answered from the kept result
        std::fs::remove_file(&f).unwrap();
        assert_eq!(ask(Some(false)), Some(false));
        assert_eq!(reads.get(), 6);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
