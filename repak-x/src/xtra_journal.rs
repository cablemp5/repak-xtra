//! repakxtra: a swap of a mod's files (an update put in its place, an install over an older copy) takes several renames
//! and moves to Recently deleted. Each one already undoes itself on an error, but a crash or a closed app in between left
//! the mod half moved. Before the first change the whole plan is written here, and removed once the swap is done or
//! undone. One still here at the next start was cut short: `recover` puts every file back where it was, so the mod is
//! as it was before (the update is made again). Until then nothing purges the Recently deleted entry it names (`needed`).
//! A plan with an original that is nowhere any more is said once and kept in `unrecovered`, never dropped.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Default)]
pub struct Plan {
    /// the Recently deleted entry the replaced files go to
    pub trash: Option<PathBuf>,
    /// the files that go there, by where they were
    pub trashed: Vec<PathBuf>,
    /// each rename, in order (from, to)
    pub renames: Vec<(PathBuf, PathBuf)>,
    /// each rename's file (its volume and file number, which a rename keeps), set by begin: a rename is undone only
    /// for that same file, so a swap that undid itself before the note went never moves a restored original again
    /// made by what never follows the Settings bypass (xtra_lock::strictly): its undo does not either
    #[serde(default)]
    pub strict: bool,
    #[serde(default)]
    pub ids: Vec<Option<(u64, u64)>>,
}

/// A file's volume and file number: kept by a rename in one volume and never shared by two files, so it names the
/// file wherever it moved (size and time do not: an install copies the source's time, and every empty companion .pak
/// is 416 bytes). Asked without opening the contents, so a file in use has one too.
#[cfg(windows)]
fn id(p: &Path) -> Option<(u64, u64)> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    #[repr(C)]
    #[derive(Default)]
    struct Info {
        attributes: u32,
        times: [u32; 6],
        volume: u32,
        size_high: u32,
        size_low: u32,
        links: u32,
        index_high: u32,
        index_low: u32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetFileInformationByHandle(file: *mut std::ffi::c_void, info: *mut Info) -> i32;
    }
    let f = std::fs::OpenOptions::new().access_mode(0).open(p).ok()?;
    let mut info = Info::default();
    // SAFETY: a handle this File owns for the call, and a struct laid out as BY_HANDLE_FILE_INFORMATION
    (unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) } != 0).then(|| (info.volume as u64, (info.index_high as u64) << 32 | info.index_low as u64))
}

#[cfg(not(windows))]
fn id(p: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(p).ok().map(|m| (m.dev(), m.ino()))
}

fn dir() -> PathBuf {
    if cfg!(test) { return std::env::temp_dir().join("repakxtra-test-journal") }
    crate::app_dir().join("swap-journal")
}

/// The plan on disk while a swap runs: dropped (the file removed) when the swap finished or undid itself.
pub struct Open(PathBuf, std::cell::Cell<bool>);

impl Open {
    /// An undo that could not put every file back: the plan stays, so the next start tries again.
    pub fn keep(&self) {
        self.1.set(true);
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        if !self.1.get() {
            let _ = std::fs::remove_file(&self.0);
        }
    }
}

/// Writes `plan` before a swap starts. Err: it could not be written, and the swap must not start.
pub fn begin(plan: &Plan) -> Result<Open, String> {
    begin_in(&dir(), plan)
}

fn begin_in(dir: &Path, plan: &Plan) -> Result<Open, String> {
    use std::io::Write;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{}.json", uuid::Uuid::new_v4()));
    let part = path.with_extension("json.part");
    let ids = plan.renames.iter().map(|(from, _)| id(from)).collect();
    let noted = Plan { trash: plan.trash.clone(), trashed: plan.trashed.clone(), renames: plan.renames.clone(), strict: crate::xtra_lock::strict(), ids };
    let text = serde_json::to_vec(&noted).map_err(|e| e.to_string())?;
    // whole before it gets its name, so a plan that does not parse is never one of a swap that started. Synced again
    // after the rename: the name has to be on the disk before the first file moves
    let written = std::fs::File::create(&part).and_then(|mut f| {
        f.write_all(&text)?;
        f.sync_all()?;
        std::fs::rename(&part, &path)?;
        f.sync_all()
    });
    if let Err(e) = written {
        let _ = std::fs::remove_file(&part);
        let _ = std::fs::remove_file(&path);
        return Err(format!("Could not note the swap before it starts: {e}"));
    }
    Ok(Open(path, Default::default()))
}

/// The Recently deleted entries (their folders' names, lowercase) that a plan still names: of a swap that runs now, or of
/// one cut short that `recover` has not put back. None: a plan could not be read, so every entry could be needed.
pub(crate) fn needed() -> Option<HashSet<String>> {
    if cfg!(test) { return Some(HashSet::new()) } // each test asks about its own folder (needed_in)
    // a plan the data move could not take yet names an entry that did move
    let mut all = needed_in(&dir())?;
    all.extend(needed_in(&crate::xtra_datadir::old_dir().join("swap-journal"))?);
    Some(all)
}

pub(crate) fn needed_in(dir: &Path) -> Option<HashSet<String>> {
    let mut names = HashSet::new();
    let list = match std::fs::read_dir(dir) {
        Ok(list) => list,
        Err(e) => return (e.kind() == std::io::ErrorKind::NotFound).then_some(names),
    };
    for e in list {
        let path = e.ok()?.path();
        if path.extension().is_none_or(|x| x != "json") {
            continue; // a .part (its swap never started), or the unrecovered folder
        }
        match std::fs::read(&path) {
            Ok(b) => names.extend(serde_json::from_slice::<Plan>(&b).ok()?.trash.and_then(|t| Some(t.file_name()?.to_string_lossy().to_lowercase()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {} // that swap just finished
            Err(_) => return None,
        }
    }
    Some(names)
}

fn gone(p: &Path) -> bool {
    matches!(p.try_exists(), Ok(false))
}

/// Whether what is in `p`'s folder can be told now: the closest folder above it that is listed is really there (not a link
/// to a drive that is not plugged in, and not on one).
fn reachable(p: &Path) -> bool {
    p.ancestors().skip(1).find(|a| !a.symlink_metadata().is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)).is_some_and(Path::is_dir)
}

/// Puts back every swap a closed or crashed run cut short: each rename undone, newest first, where its new name holds
/// the file it moved and its old one is free, then each file it sent to Recently deleted back where it was. Run at start, before the
/// staging folders are swept (an update's files may still sit in one). Returns what could not be put back.
/// True with them when a plan stays for the next start (the game has a mod of it locked, or a file could not go back):
/// its staging folder is needed then.
pub fn recover() -> (Vec<String>, bool) {
    recover_in(&dir())
}

fn recover_in(dir: &Path) -> (Vec<String>, bool) {
    let (mut all, mut waits) = (Vec::new(), false);
    let list = match std::fs::read_dir(dir) {
        Ok(list) => list,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (all, false),
        Err(e) => return (vec![format!("Changes to mods that were cut short could not be looked for ({e}). The next start tries again.")], true),
    };
    for e in list {
        let path = match e {
            Ok(e) if e.file_type().is_ok_and(|t| t.is_dir()) => continue, // unrecovered
            Ok(e) => e.path(),
            Err(e) => {
                waits = true;
                all.push(format!("A change to mods that was cut short could not be looked for ({e}). The next start tries again."));
                continue;
            }
        };
        if path.extension().is_some_and(|x| x == "part") {
            let _ = std::fs::remove_file(&path); // cut short while it was written: the swap never started
            continue;
        }
        let plan = match std::fs::read(&path) {
            Ok(b) => serde_json::from_slice::<Plan>(&b),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                waits = true;
                all.push(format!("A change to mods that was cut short could not be read ({e}), so it is put back at the next start."));
                continue;
            }
        };
        let Ok(plan) = plan else {
            let _ = std::fs::remove_file(&path); // cut short while an older build wrote it: the swap never started
            continue;
        };
        let mods: Vec<PathBuf> = plan.trashed.iter().chain(plan.renames.iter().flat_map(|(f, t)| [f, t])).filter(|p| crate::xtra_lock::is_mod_file(p)).cloned().collect();
        // a mods folder that is out of reach (a drive that is not plugged in): nothing can be told, or put back
        if let Some(p) = mods.iter().find(|p| !reachable(p)) {
            waits = true;
            all.push(format!("A change to mods that was cut short is put back once this folder can be reached: {}", p.parent().unwrap_or(p).display()));
            continue;
        }
        // the game runs and has one of these locked: the plan waits for the next start
        if let Err(e) = if plan.strict { crate::xtra_lock::change_always(&mods) } else { crate::xtra_lock::change(&mods) } {
            waits = true;
            all.push(format!("A change to mods that was cut short is put back at the next start: {}", crate::xtra_lock::plain(e)));
            continue;
        }
        let mut stuck = Vec::new();
        let free = |p: &Path| p.try_exists().map(|there| !there); // one that cannot be told is never renamed over
        // the entry by its name in the trash of now, when the data move took it and could not rewrite this plan
        let trash = plan.trash.as_ref().map(|t| if gone(t) { crate::xtra_trash::trash_dir().join(t.file_name().unwrap_or_default()) } else { t.clone() });
        let trashed: Vec<(&PathBuf, PathBuf)> = plan.trashed.iter().filter_map(|p| Some((p, trash.as_ref()?.join(p.file_name().unwrap_or_default())))).collect();
        // only the file a rename moved (its file number): never one put back there since
        let moved = |i: usize| plan.ids.get(i).copied().flatten().is_some_and(|was| id(&plan.renames[i].1) == Some(was));
        // an original that is not where it went, with nothing in its own place, or only a file this change put there
        let nowhere = |home: &Path, went: &Path| gone(went) && (gone(home) || plan.renames.iter().enumerate().any(|(i, (_, to))| crate::xtra_bundle::same_name(to, home) && moved(i)));
        let lost: Vec<String> = trashed.iter().filter(|(p, t)| nowhere(p, t)).map(|(p, _)| *p)
            .chain(plan.renames.iter().filter(|(from, to)| crate::xtra_lock::is_mod_file(from) && nowhere(from, to)).map(|(from, _)| from))
            .map(|p| p.display().to_string()).collect();
        // with an original lost, what the change put in place can be all there is of the mod: it stays
        for (i, (from, to)) in plan.renames.iter().enumerate().rev().filter(|_| lost.is_empty()) {
            if moved(i) {
                if let Err(e) = free(from).and_then(|free| if free { std::fs::rename(to, from) } else { Ok(()) }) {
                    stuck.push(format!("{} could not go back to {} ({e})", to.display(), from.display()));
                }
            }
        }
        for (p, t) in trashed.iter().filter(|(_, t)| !gone(t)) {
            if let Err(e) = free(p).and_then(|free| if free { crate::xtra_trash::put_back(t.parent().unwrap_or(t), p) } else { Ok(()) }) {
                stuck.push(format!("{} is in Settings > Recently deleted ({e})", p.display()));
            }
        }
        if let Some(t) = &trash {
            crate::xtra_trash::release_if_empty(t);
        }
        // a file that could not go back (locked, say) keeps the plan for the next start
        if stuck.is_empty() && lost.is_empty() {
            log::warn!("[swap journal] put back a swap that was cut short: {}", path.display());
            let _ = std::fs::remove_file(&path);
        } else if stuck.is_empty() {
            // set aside, so it is said once and not at every start
            let kept = dir.join("unrecovered");
            if let Err(e) = std::fs::create_dir_all(&kept).and_then(|()| std::fs::rename(&path, kept.join(path.file_name().unwrap_or_default()))) {
                log::warn!("[swap journal] {} could not be set aside: {e}", path.display());
            }
            all.push(format!("A change to mods was cut short, and these files are neither in the mods folder nor in Recently deleted: {}. The mod may have to be installed again.", lost.join(", ")));
        }
        // a file that could not go back: its staging folder is kept while it is there (one its own run already removed is
        // no reason to keep every other leftover)
        waits |= !stuck.is_empty() && plan.renames.iter().any(|(f, _)| !crate::xtra_lock::is_mod_file(f) && f.parent().is_some_and(Path::exists));
        all.extend(stuck);
    }
    (all, waits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_loaded_mod_waits_for_the_next_start() {
        use crate::xtra_lock::test::*;
        let f = Fake::new(&["B_P.pak"]);
        let notes = f.dir.path().join("journal");
        // cut short after A_P.pak became B_P.pak
        std::fs::rename(f.p("B_P.pak"), f.p("A_P.pak")).unwrap();
        let open = begin_in(&notes, &Plan { renames: vec![(f.p("A_P.pak"), f.p("B_P.pak"))], ..Default::default() }).unwrap();
        open.keep();
        std::fs::rename(f.p("A_P.pak"), f.p("B_P.pak")).unwrap();
        for (state, ok) in [("", false), ("mounted|../../../Marvel/Content/Paks/~mods/B_P.pak|end", false), ("unmounted|end", true)] {
            f.state(state);
            let (said, waits) = f.run(|| recover_in(&notes));
            assert_eq!(waits, !ok);
            assert_eq!((said.is_empty(), f.p("A_P.pak").exists(), f.p("B_P.pak").exists()), (ok, ok, !ok), "{state}");
        }
        assert_eq!(std::fs::read_dir(&notes).unwrap().count(), 0, "put back, so the note goes");
    }

    #[cfg(windows)]
    #[test]
    fn a_plan_that_cannot_be_read_now_is_kept() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = tempfile::tempdir().unwrap();
        let (j, a, b) = (d.path().join("journal"), d.path().join("A_P.pak"), d.path().join("B_P.pak"));
        std::fs::write(&a, "original").unwrap();
        let open = begin_in(&j, &Plan { renames: vec![(a.clone(), b.clone())], ..Default::default() }).unwrap();
        open.keep();
        std::fs::rename(&a, &b).unwrap();
        // as a virus scanner can hold it: it cannot be read, but it could be deleted
        let held = std::fs::OpenOptions::new().read(true).share_mode(4).open(&open.0).unwrap();
        let (said, waits) = recover_in(&j);
        assert!(open.0.exists(), "a plan that did not read is not one that was cut short");
        assert!(said.len() == 1 && waits && b.exists(), "{said:?}");
        drop(held);
        assert_eq!(recover_in(&j), (vec![], false));
        assert_eq!((std::fs::read_to_string(&a).unwrap().as_str(), std::fs::read_dir(&j).unwrap().count()), ("original", 0));
    }

    #[test]
    fn a_plan_names_the_trash_entry_it_needs_until_it_is_put_back() {
        let d = tempfile::tempdir().unwrap();
        let (j, p) = (d.path().join("journal"), d.path().join("A_P.pak"));
        let names = |v: &[&str]| Some(v.iter().map(|s| s.to_string()).collect::<HashSet<_>>());
        assert_eq!(needed_in(&j), names(&[]), "no journal yet");
        let dir = crate::xtra_trash::reserve_in(&d.path().join("trash"), Some("Entry-1".into())).unwrap();
        std::fs::write(&p, "only copy").unwrap();
        let open = begin_in(&j, &Plan { trash: Some(dir.clone()), trashed: vec![p.clone()], ..Default::default() }).unwrap();
        open.keep();
        crate::xtra_trash::discard(&dir, &p).unwrap();
        assert!(std::fs::read_dir(&j).unwrap().flatten().all(|e| e.path().extension().is_some_and(|x| x == "json")), "nothing half written stays");
        assert_eq!(needed_in(&j), names(&["entry-1"]));
        // what a kill left while a plan was written, and a plan set aside, name nothing
        std::fs::write(j.join("cut.json.part"), "{\"tra").unwrap();
        std::fs::create_dir_all(j.join("unrecovered")).unwrap();
        std::fs::write(j.join("unrecovered").join("x.json"), "{").unwrap();
        assert_eq!(needed_in(&j), names(&["entry-1"]));
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let _held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&open.0).unwrap();
            assert_eq!(needed_in(&j), None, "one that cannot be read could name any entry");
        }
        assert_eq!(recover_in(&j), (vec![], false));
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "only copy");
        assert!(!dir.exists() && !j.join("cut.json.part").exists() && j.join("unrecovered").join("x.json").exists());
        assert_eq!(needed_in(&j), names(&[]));
    }

    #[test]
    fn an_original_that_is_nowhere_is_said_once_and_its_plan_kept() {
        let d = tempfile::tempdir().unwrap();
        let (j, mods, trash) = (d.path().join("journal"), d.path().join("mods"), d.path().join("trash"));
        std::fs::create_dir_all(&mods).unwrap();
        let p = |n: &str| mods.join(n);
        let kept = || std::fs::read_dir(j.join("unrecovered")).map_or(0, |l| l.count());
        let once = || {
            let (said, waits) = recover_in(&j);
            assert!(said.len() == 1 && said[0].contains("A_P.ucas") && !said[0].contains("A_P.pak") && !waits, "{said:?}");
            assert_eq!(recover_in(&j), (vec![], false), "not at every start");
        };
        // the .ucas is neither in ~mods nor in the trash: the rest goes back, and the plan is set aside
        let plan = |trash: PathBuf| Plan { trash: Some(trash), trashed: vec![p("A_P.pak"), p("A_P.ucas")], renames: vec![(p("A_P.ucas.repakxtra-tmp"), p("A_P.ucas"))], ..Default::default() };
        let cut = |id: &str| {
            let dir = crate::xtra_trash::reserve_in(&trash, Some(id.into())).unwrap();
            for n in ["A_P.pak", "A_P.ucas", "A_P.ucas.repakxtra-tmp"] {
                std::fs::write(p(n), n).unwrap();
            }
            begin_in(&j, &plan(dir.clone())).unwrap().keep();
            crate::xtra_trash::discard_all(&dir, &[&p("A_P.pak"), &p("A_P.ucas")]).unwrap();
            std::fs::remove_file(dir.join("A_P.ucas")).unwrap();
            dir
        };
        cut("one");
        once();
        assert!(p("A_P.pak").exists() && kept() == 1);
        // the same with the update in place: it is all there is of the .ucas, so it is not moved away again
        cut("two");
        std::fs::rename(p("A_P.ucas.repakxtra-tmp"), p("A_P.ucas")).unwrap();
        once();
        assert_eq!((std::fs::read_to_string(p("A_P.ucas")).unwrap().as_str(), kept()), ("A_P.ucas.repakxtra-tmp", 2));
        assert!(p("A_P.pak").exists());
        // a renamed original that is nowhere
        for n in ["A_P.pak", "A_P.ucas"] {
            std::fs::write(p(n), n).unwrap();
        }
        begin_in(&j, &Plan { renames: vec![(p("A_P.ucas"), p("B_P.ucas")), (p("A_P.pak"), p("B_P.pak"))], ..Default::default() }).unwrap().keep();
        std::fs::remove_file(p("A_P.ucas")).unwrap();
        std::fs::rename(p("A_P.pak"), p("B_P.pak")).unwrap();
        once();
        assert!(p("B_P.pak").exists() && kept() == 3);
    }

    #[cfg(windows)]
    #[test]
    fn a_plan_waits_for_a_folder_that_is_out_of_reach() {
        let d = tempfile::tempdir().unwrap();
        let (j, drive, mods) = (d.path().join("journal"), d.path().join("drive"), d.path().join("mods"));
        std::fs::create_dir_all(drive.join("sub")).unwrap();
        let made = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(&mods).arg(&drive).output().unwrap();
        assert!(made.status.success(), "mklink /J failed");
        let (a, b) = (mods.join("sub").join("A_P.pak"), mods.join("sub").join("B_P.pak"));
        std::fs::write(&a, "a").unwrap();
        begin_in(&j, &Plan { renames: vec![(a.clone(), b.clone())], ..Default::default() }).unwrap().keep();
        std::fs::rename(&a, &b).unwrap();
        std::fs::rename(&drive, d.path().join("unplugged")).unwrap();
        let (said, waits) = recover_in(&j);
        assert!(said.len() == 1 && waits, "{said:?}");
        std::fs::rename(d.path().join("unplugged"), &drive).unwrap();
        assert_eq!(recover_in(&j), (vec![], false));
        assert_eq!((std::fs::read_to_string(&a).unwrap().as_str(), std::fs::read_dir(&j).unwrap().count()), ("a", 0));
        assert!(!reachable(Path::new(r"Q:\no such drive\A_P.pak")) || Path::new(r"Q:\").exists());
    }

    #[test]
    fn a_swap_cut_short_is_put_back_and_a_finished_one_leaves_nothing() {
        let d = tempfile::tempdir().unwrap();
        let (j, mods, trash) = (d.path().join("journal"), d.path().join("mods"), d.path().join("trash"));
        std::fs::create_dir_all(&mods).unwrap();
        std::fs::create_dir_all(&trash).unwrap();
        let (orig, broken, tmp) = (mods.join("A.utoc"), mods.join("A_BROKEN.utoc"), mods.join("A.utoc.repakxtra-tmp"));
        let old_other = mods.join("A_BROKEN.ucas");
        std::fs::write(&orig, b"original").unwrap();
        std::fs::write(&tmp, b"update").unwrap();
        std::fs::write(&old_other, b"older broken copy").unwrap();
        let plan = Plan { trash: Some(trash.clone()), trashed: vec![old_other.clone()], renames: vec![(orig.clone(), broken.clone()), (tmp.clone(), orig.clone())], ..Default::default() };
        // finished: the journal goes with the handle
        drop(begin_in(&j, &plan).unwrap());
        assert_eq!(std::fs::read_dir(&j).unwrap().count(), 0);
        // cut short after every step: the older copy in the trash, the original renamed, the update in its place
        std::mem::forget(begin_in(&j, &plan).unwrap());
        crate::xtra_trash::discard(&trash, &old_other).unwrap();
        std::fs::rename(&orig, &broken).unwrap();
        std::fs::rename(&tmp, &orig).unwrap();
        assert!(recover_in(&j).0.is_empty());
        assert_eq!(std::fs::read(&orig).unwrap(), b"original", "the original is back under its name");
        assert_eq!(std::fs::read(&tmp).unwrap(), b"update", "the update back to its temporary name (swept later)");
        assert_eq!(std::fs::read(&old_other).unwrap(), b"older broken copy", "the replaced file is back");
        assert!(!broken.exists() && std::fs::read_dir(&j).unwrap().count() == 0);
        // cut short after the swap undid itself (its temporary files deleted, the original back): nothing moves, even
        // when the original matches the update's size and time
        std::fs::write(&orig, b"original").unwrap();
        let t = std::fs::metadata(&orig).unwrap().modified().unwrap();
        std::fs::write(&tmp, b"updated!").unwrap();
        std::fs::File::options().write(true).open(&tmp).unwrap().set_modified(t).unwrap();
        std::mem::forget(begin_in(&j, &plan).unwrap());
        std::fs::remove_file(&tmp).unwrap();
        assert!(recover_in(&j).0.is_empty());
        assert_eq!(std::fs::read(&orig).unwrap(), b"original", "a restored original is not taken for the update");
        assert!(!tmp.exists());
        std::fs::write(&tmp, b"update").unwrap();
        // cut short before anything moved: nothing changes
        std::mem::forget(begin_in(&j, &plan).unwrap());
        assert!(recover_in(&j).0.is_empty());
        assert_eq!(std::fs::read(&orig).unwrap(), b"original");
        assert_eq!(std::fs::read(&tmp).unwrap(), b"update");
        // a file that cannot go back yet (its folder gone): the plan stays, and the next start puts it back
        let (gone, aside) = (d.path().join("gone"), mods.join("B_BROKEN.utoc"));
        std::fs::create_dir_all(&gone).unwrap();
        std::fs::write(gone.join("B.utoc"), b"b").unwrap();
        let plan = Plan { renames: vec![(gone.join("B.utoc"), aside.clone())], ..Default::default() };
        std::mem::forget(begin_in(&j, &plan).unwrap());
        std::fs::rename(gone.join("B.utoc"), &aside).unwrap();
        std::fs::remove_dir(&gone).unwrap();
        assert_eq!(recover_in(&j).0.len(), 1);
        assert_eq!(std::fs::read_dir(&j).unwrap().count(), 1, "kept for the next start");
        std::fs::create_dir_all(&gone).unwrap();
        assert!(recover_in(&j).0.is_empty());
        assert_eq!(std::fs::read(gone.join("B.utoc")).unwrap(), b"b");
        assert_eq!(std::fs::read_dir(&j).unwrap().count(), 0);
    }
}
