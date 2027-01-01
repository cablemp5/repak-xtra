//! repakxtra: inside `once`, the many checks of one mod ask Windows about each file once, and forget it after, so changes made outside the app are seen

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::Metadata;
use std::io;
use std::path::{Path, PathBuf};

thread_local! {
    static SEEN: RefCell<Option<HashMap<PathBuf, Result<Metadata, i32>>>> = const { RefCell::new(None) };
}

/// Runs `work` with a look of its own. One inside another (a pool thread that waits can pick up the next mod) starts empty.
pub(crate) fn once<T>(work: impl FnOnce() -> T) -> T {
    struct Back(Option<HashMap<PathBuf, Result<Metadata, i32>>>);
    impl Drop for Back {
        fn drop(&mut self) {
            SEEN.set(self.0.take());
        }
    }
    let _back = Back(SEEN.replace(Some(HashMap::new())));
    work()
}

/// The files are asked about anew from here: called after a mod was read, when what is there now has to be compared.
pub(crate) fn again() {
    SEEN.with_borrow_mut(|seen| if let Some(seen) = seen { seen.clear(); });
}

/// std::fs::metadata, kept within `once`. Never from a folder's listing: Windows can update that later than the file.
pub(crate) fn metadata(path: &Path) -> io::Result<Metadata> {
    if let Some(kept) = SEEN.with_borrow(|seen| seen.as_ref()?.get(path).cloned()) {
        return kept.map_err(io::Error::from_raw_os_error);
    }
    let now = std::fs::metadata(path);
    let keep = match &now {
        Ok(m) => Some(Ok(m.clone())),
        Err(e) => e.raw_os_error().map(Err),
    };
    if let Some(keep) = keep {
        SEEN.with_borrow_mut(|seen| if let Some(seen) = seen { seen.insert(path.to_path_buf(), keep); });
    }
    now
}

pub(crate) fn exists(path: &Path) -> bool {
    metadata(path).is_ok()
}

pub(crate) fn is_file(path: &Path) -> bool {
    metadata(path).is_ok_and(|m| m.is_file())
}

/// Path::try_exists by `metadata`.
pub(crate) fn try_exists(path: &Path) -> io::Result<bool> {
    match metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kept_answer_goes_with_its_look() {
        let d = tempfile::tempdir().unwrap();
        let (a, b) = (d.path().join("a.utoc"), d.path().join("b.ucas"));
        std::fs::write(&a, "one").unwrap();
        let len = || metadata(&a).unwrap().len();
        once(|| {
            assert_eq!((len(), exists(&b), try_exists(&b).unwrap(), is_file(d.path())), (3, false, false, false));
            std::fs::write(&a, "longer").unwrap();
            std::fs::write(&b, "").unwrap();
            assert_eq!((len(), exists(&b)), (3, false), "asked once");
            once(|| assert_eq!((len(), is_file(&b)), (6, true), "another mod's look"));
            assert_eq!(len(), 3);
            again();
            assert_eq!((len(), exists(&b)), (6, true), "after a read");
            std::fs::write(&a, "x").unwrap();
        });
        assert_eq!(len(), 1, "outside of one");
        assert_eq!(once(len), 1, "the next check");
        let _ = std::panic::catch_unwind(|| once(|| { let _ = metadata(&a); panic!("a check that fails") }));
        std::fs::write(&a, "four").unwrap();
        assert_eq!(len(), 4, "nothing stays after a panic");
    }
}
