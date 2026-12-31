//! repakxtra: which files in the mods folder are one mod's own (its updates and the original they were made from), so an update never moves a like-named mod away

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

/// the hash of a .utoc -> the names of the mod it was saved for, lowercase, and a `LINK` to each original it was made with
type Families = BTreeMap<String, BTreeSet<String>>;
/// Before an original's hash. No file name can hold it.
const LINK: &str = "of:";
static WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn store() -> PathBuf {
    crate::app_dir().join("repakxtra-mod-families.json")
}

fn load(store: &Path) -> Families {
    std::fs::read_to_string(store).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn id(mod_path: &Path) -> Option<String> {
    let id = crate::xtra_container_write::source_id(&crate::xtra_bundle::companion(mod_path, "utoc"));
    (id != 0).then(|| format!("{id:016x}"))
}

fn stem(mod_path: &Path) -> String {
    crate::xtra_bundle::stem_of(mod_path).to_lowercase()
}

fn names(all: &Families, mod_path: &Path) -> BTreeSet<String> {
    let saved = id(mod_path).and_then(|i| all.get(&i).cloned()).unwrap_or_default();
    saved.into_iter().chain([stem(mod_path)]).collect()
}

/// A mod as it is before its update goes in, for `note` after.
pub(crate) struct Family {
    id: Option<String>,
    names: BTreeSet<String>,
}

pub(crate) fn of(source: &Path) -> Family {
    Family { id: id(source), names: names(&load(&store()), source) }
}

/// Saves that the update at `fixed` and the original it was made from are one mod.
pub(crate) fn note(family: Family, fixed: &Path) -> Result<(), String> {
    note_in(&store(), family, fixed)
}

fn note_in(store: &Path, family: Family, fixed: &Path) -> Result<(), String> {
    let _one = WRITE.lock().unwrap_or_else(|e| e.into_inner());
    let mut all = load(store);
    let link = family.id.as_ref().map(|i| format!("{LINK}{i}"));
    for i in family.id.into_iter().chain(id(fixed)) {
        all.entry(i).or_default().extend(family.names.iter().cloned().chain([stem(fixed)]).chain(link.clone()));
    }
    crate::xtra_datadir::write_atomic(store, &serde_json::to_string(&all).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

/// Whether `other`, found by its name alone, is known to be an update or the original of the mod at `source`.
pub(crate) fn related(source: &Path, other: &Path) -> bool {
    related_in(&store(), source, other, &|p| crate::xtra_stamp::of(p).is_some())
}

pub(crate) fn related_in(store: &Path, source: &Path, other: &Path, stamped: &dyn Fn(&Path) -> bool) -> bool {
    let all = load(store);
    match id(other).and_then(|i| all.get(&i)) {
        Some(saved) => !saved.is_disjoint(&names(&all, source)),
        None => named_so(&stem(source), &stem(other), || stamped(other)) && shares_files(source, other),
    }
}

/// Whether an update saved that these very files were made from one another. A name or shared files are no proof.
pub(crate) fn proven(source: &Path, other: &Path) -> bool {
    proven_in(&store(), source, other)
}

pub(crate) fn proven_in(store: &Path, source: &Path, other: &Path) -> bool {
    let all = load(store);
    let links = |p: &Path| -> BTreeSet<&String> { id(p).and_then(|i| all.get(&i)).into_iter().flatten().filter(|n| n.starts_with(LINK)).collect() };
    !links(source).is_disjoint(&links(other))
}

/// Without a saved family (made by an older version): only names the Mod Updater gives, or a file it stamped.
fn named_so(source: &str, other: &str, stamped: impl FnOnce() -> bool) -> bool {
    use crate::xtra_vfx::{broken_stem, original_stem, partial_stem};
    let is = |s: &str, mark: fn(&str) -> String| mark(s).eq_ignore_ascii_case(s);
    if is(source, original_stem) {
        return is(other, partial_stem); // the app keeps an _ORIGINAL beside its _PARTIAL update only
    }
    is(source, broken_stem) || is(other, broken_stem) || is(other, partial_stem) || stamped()
}

/// An update changes the files its original does. More than half, since one can leave files out or correct a file's name.
fn shares_files(a: &Path, b: &Path) -> bool {
    let files = |p: &Path| -> HashSet<String> {
        let toc = crate::xtra_bundle::companion(p, "utoc");
        let listed = crate::xtra_iostore_read::Container::open(&toc, &crate::xtra_iostore_read::aes_key()).ok().and_then(|c| c.files());
        listed.into_iter().flatten().map(|f| f.raw.to_lowercase()).collect()
    };
    let (a, b) = (files(a), files(b));
    a.intersection(&b).count() * 2 > a.len().min(b.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xtra_container_write::{chunk_id, write, Chunk};

    fn container(dir: &Path, stem: &str, files: &[&str], byte: u8) -> PathBuf {
        let toc = dir.join(format!("{stem}.utoc"));
        let chunks: Vec<Chunk> = files.iter().zip(1..).map(|(f, n)| Chunk { id: chunk_id(n, 1), path: Some(format!("Marvel/Content/{f}.uasset")), data: vec![byte; 9], store: None }).collect();
        write(&toc, &chunks, &|_| None).unwrap();
        toc
    }

    #[test]
    fn a_saved_update_and_its_original_are_one_mod_and_a_like_named_mod_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let (d, saved) = (dir.path(), dir.path().join("families.json"));
        let original = container(d, "Glow_BROKEN_9999999_P", &["A", "B"], 1);
        let update = container(d, "Glow_9999999_P", &["A", "B"], 2);
        note_in(&saved, Family { id: id(&original), names: ["glow_9999999_p".to_string()].into() }, &update).unwrap();
        let related = |a: &Path, b: &Path| related_in(&saved, a, b, &|_| true);
        assert!(related(&original, &update) && related(&update, &original));
        let other = container(d, "Glow_ORIGINAL_9999999_P", &["A", "B"], 3);
        assert!(!related(&other, &update), "the same files and a like name are no proof");
        // the author's next version goes in under the same name: the original kept beside it is that mod's older one
        let next = container(d, "Glow_9999999_P", &["A", "B", "C"], 4);
        assert!(related(&next, &original));
    }

    #[test]
    fn only_files_made_from_one_another_are_proven_one_mod() {
        let dir = tempfile::tempdir().unwrap();
        let (d, saved) = (dir.path(), dir.path().join("families.json"));
        let made = |original: &Path, update: &Path| note_in(&saved, Family { id: id(original), names: names(&load(&saved), original) }, update).unwrap();
        let original = container(d, "Glow_BROKEN_9999999_P", &["A"], 1);
        let update = container(d, "Glow_9999999_P", &["A"], 2);
        assert!(!proven_in(&saved, &original, &update));
        made(&original, &update);
        assert!(proven_in(&saved, &original, &update) && proven_in(&saved, &update, &original));
        let again = container(d, "Glow_UPDATED_9999999_P", &["A"], 3);
        made(&update, &again);
        assert!(proven_in(&saved, &again, &original), "an update of the update");
        // another author's mods under the same names, updated by the app too
        let (theirs, their_update) = (container(d, "Glow_BROKEN_9999999_P", &["A"], 4), container(d, "Glow_9999999_P", &["A"], 5));
        assert!(!proven_in(&saved, &theirs, &again), "a like name");
        made(&theirs, &their_update);
        assert!(!proven_in(&saved, &their_update, &again) && related_in(&saved, &their_update, &again, &|_| false), "the same saved names");
    }

    #[test]
    fn an_update_from_an_older_version_is_known_by_its_mark_and_its_files() {
        let dir = tempfile::tempdir().unwrap();
        let (d, none) = (dir.path(), dir.path().join("none.json"));
        let plain = container(d, "Glow_9999999_P", &["A", "B", "C"], 1);
        let broken = container(d, "Glow_BROKEN_9999999_P", &["A", "B", "C"], 2);
        let kept = container(d, "Glow_ORIGINAL_9999999_P", &["A", "B", "C"], 3);
        let partial = container(d, "Glow_PARTIAL_9999999_P", &["A", "B"], 4);
        let updated = container(d, "Glow_UPDATED_9999999_P", &["A", "B", "C"], 5);
        let related = |a: &Path, b: &Path, stamped: bool| related_in(&none, a, b, &|_| stamped);
        assert!(related(&broken, &plain, false) && related(&plain, &broken, false) && related(&kept, &partial, false));
        assert!(!related(&kept, &plain, true), "Glow_ORIGINAL beside Glow was never made by an update");
        assert!(related(&plain, &updated, true) && !related(&plain, &updated, false), "_UPDATED only when the app made it");
        let foreign = container(d, "Glow_BROKEN_9999999_P", &["X", "Y", "Z"], 6);
        assert!(!related(&plain, &foreign, true) && !related(&foreign, &plain, true), "other files are another mod");
    }
}
