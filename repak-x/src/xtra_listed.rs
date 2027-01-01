//! What the Library's newest listing read of the mods folder, so the folder watcher asks for another one only when the disk differs from it.
use std::collections::HashMap;
use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Every plain file a walk of the mods folder passed, by its name in any case.
pub(crate) type Walked = HashMap<String, (PathBuf, Metadata)>;

struct Seen {
    listing: String,
    root: PathBuf,
    files: Walked,
}
static SEEN: Mutex<Option<Seen>> = Mutex::new(None);

pub(crate) fn name(p: &Path) -> String {
    p.to_string_lossy().to_lowercase()
}

/// The window's listing is made of `files`. None: mods still wait for a later listing, so the watcher always asks for one.
pub(crate) fn keep(listing: String, root: PathBuf, files: Option<Walked>) {
    *SEEN.lock().unwrap_or_else(|e| e.into_inner()) = files.map(|files| Seen { listing, root, files });
}

/// The listing that already shows the folder as it is now, after changes to these paths.
pub(crate) fn still(root: &Path, changed: &[PathBuf]) -> Option<String> {
    let seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    seen.as_ref().filter(|s| s.root == root && same(root, &s.files, changed)).map(|s| s.listing.clone())
}

fn same(root: &Path, files: &Walked, changed: &[PathBuf]) -> bool {
    let known = |p: &Path, m: &Metadata| files.get(&name(p)).is_some_and(|(q, was)| q == p && facts(was) == facts(m));
    let mut left = files.len();
    for e in walkdir::WalkDir::new(root).into_iter().filter_entry(crate::xtra_bundle::library_walk) {
        let Ok(e) = e else { return false };
        if e.file_type().is_dir() || crate::xtra_builtins::is_own(e.path()) {
            continue;
        }
        if left == 0 || !e.metadata().is_ok_and(|m| m.is_file() && known(e.path(), &m)) {
            return false;
        }
        left -= 1;
    }
    // asked of the file itself: its folder tells a late write late, and a change can be told under an older spelling
    left == 0 && changed.iter().all(|p| files.get(&name(p)).is_none_or(|(_, was)| std::fs::metadata(p).is_ok_and(|m| facts(was) == facts(&m))))
}

fn facts(m: &Metadata) -> (u64, Option<std::time::SystemTime>, Option<std::time::SystemTime>) {
    (m.len(), m.modified().ok(), m.created().ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn walked(root: &Path) -> Walked {
        walkdir::WalkDir::new(root).into_iter().flatten().filter(|e| e.file_type().is_file()).map(|e| (name(e.path()), (e.path().to_path_buf(), e.metadata().unwrap()))).collect()
    }

    #[test]
    fn only_a_folder_exactly_as_listed_needs_no_other_listing() {
        let d = tempfile::tempdir().unwrap();
        let (a, sub) = (d.path().join("A_P.pak"), d.path().join("Sub"));
        fs::create_dir(&sub).unwrap();
        fs::write(&a, b"one").unwrap();
        fs::write(sub.join("B_P.pak"), b"two").unwrap();
        let files = walked(d.path());
        let same = |changed: &[PathBuf]| super::same(d.path(), &files, changed);
        // what an install leaves behind: its own work folder, gone or not, is no mod
        let work = d.path().join(".repakxtra-staging-1");
        fs::create_dir(&work).unwrap();
        fs::write(work.join("C_P.pak"), b"x").unwrap();
        assert!(same(&[a.clone(), sub.clone(), work.join("C_P.pak"), d.path().join("gone.pak")]));
        // a mod another program adds beside it
        let new = sub.join("D_P.pak");
        fs::write(&new, b"x").unwrap();
        assert!(!same(&[a.clone()]) && !same(&[new.clone()]));
        fs::remove_file(&new).unwrap();
        assert!(same(&[new]));
        // switched, moved with its whole folder, and spelled another way
        for (from, to) in [(a.clone(), d.path().join("A_P.bak_repak")), (sub.clone(), d.path().join("Other")), (a.clone(), d.path().join("a_p.pak"))] {
            fs::rename(&from, &to).unwrap();
            assert!(!same(&[from.clone(), to.clone()]), "{}", to.display());
            fs::rename(&to, &from).unwrap();
            assert!(same(&[from, to]));
        }
        // the same size written again, and one deleted
        fs::File::options().write(true).open(&a).unwrap().set_modified(std::time::UNIX_EPOCH).unwrap();
        assert!(!same(&[a.clone()]));
        let files = walked(d.path()).into_iter().filter(|(n, _)| !n.contains("repakxtra-staging")).collect();
        assert!(super::same(d.path(), &files, &[]));
        fs::remove_file(sub.join("B_P.pak")).unwrap();
        assert!(!super::same(d.path(), &files, &[]));
    }

    #[test]
    fn a_listing_answers_for_its_own_folder_only() {
        let (d, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        fs::write(d.path().join("A_P.pak"), b"one").unwrap();
        keep("1".into(), d.path().into(), Some(walked(d.path())));
        assert_eq!((still(d.path(), &[]), still(other.path(), &[])), (Some("1".into()), None));
        keep("2".into(), d.path().into(), None);
        assert_eq!(still(d.path(), &[]), None, "mods still wait for a later listing");
    }
}
