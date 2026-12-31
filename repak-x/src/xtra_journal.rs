//! repakxtra: a mod swap takes renames and moves; its plan is written first and removed when done, so a swap cut short is put back at the next start
//! until then its Recently deleted entry is kept; a plan whose original is gone is kept in unrecovered, never dropped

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
    /// each rename's file id, so an undo moves only that same file; a swap made under xtra_lock::strictly is undone strictly too
    #[serde(default)]
    pub strict: bool,
    #[serde(default)]
    pub ids: Vec<Option<(u64, u64)>>,
    /// and its size and modified time, which a rename keeps too: a file copied over it has its number, but not these
    #[serde(default)]
    pub prints: Vec<Option<(u64, u128)>>,
}

fn print(p: &Path) -> Option<(u64, u128)> {
    let m = std::fs::metadata(p).ok()?;
    Some((m.len(), m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos()))
}

/// a file's volume and file number name it wherever it moved; size and time do not, since installs copy the source's time
pub(crate) fn id(p: &Path) -> Option<(u64, u64)> {
    link_info(p).map(|(volume, file, _)| (volume, file))
}

#[cfg(windows)]
pub(crate) fn link_info(p: &Path) -> Option<(u64, u64, u64)> {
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
    (unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) } != 0).then(|| (info.volume as u64, (info.index_high as u64) << 32 | info.index_low as u64, info.links as u64))
}

#[cfg(not(windows))]
pub(crate) fn link_info(p: &Path) -> Option<(u64, u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(p).ok().map(|m| (m.dev(), m.ino(), m.nlink() as u64))
}

#[cfg(test)]
thread_local! {
    /// a test's own journal, so its recovery never takes another test's plan
    static OWN: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

fn dir() -> PathBuf {
    #[cfg(test)]
    return OWN.with_borrow(Clone::clone).unwrap_or_else(|| std::env::temp_dir().join("repakxtra-test-journal"));
    #[cfg(not(test))]
    crate::app_dir().join("swap-journal")
}

/// The plan on disk while a swap runs, whose Recently deleted entry is busy: dropped (the file removed) when it finished or undid itself.
#[derive(Debug)]
pub struct Open(PathBuf, std::cell::Cell<bool>, Option<crate::xtra_trash::Busy>);

impl Open {
    /// An undo that could not put every file back: the plan stays, so the next start tries again.
    pub fn keep(&self) {
        self.1.set(true);
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // a panic halfway is a swap cut short too
        if !self.1.get() && !std::thread::panicking() {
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
    let prints = plan.renames.iter().map(|(from, _)| print(from)).collect();
    let noted = Plan { trash: plan.trash.clone(), trashed: plan.trashed.clone(), renames: plan.renames.clone(), strict: crate::xtra_lock::strict(), ids, prints };
    let text = serde_json::to_vec(&noted).map_err(|e| e.to_string())?;
    // whole before it gets its name, so a plan that does not parse is never one of a swap that started
    let written = std::fs::File::create(&part).and_then(|mut f| f.write_all(&text).and_then(|()| f.sync_all())).and_then(|()| crate::xtra_bundle::move_new(&part, &path)); // a new name of its own
    if let Err(e) = written {
        let _ = std::fs::remove_file(&part);
        return Err(format!("Could not note the swap before it starts: {e}"));
    }
    // and its name on the disk before the first file moves, which can be on another drive
    let _ = std::fs::File::options().write(true).open(&path).and_then(|f| f.sync_all());
    Ok(Open(path, Default::default(), plan.trash.as_deref().map(crate::xtra_trash::busy)))
}

/// Recently deleted entries a plan still names: of a swap running now or one cut short and not yet recovered; None when a plan is unreadable
pub(crate) fn needed() -> Option<HashSet<String>> {
    if cfg!(test) { return Some(HashSet::new()) } // each test asks about its own folder (needed_in)
    let mut all = needed_in(&dir())?;
    // a plan the data move could not take yet names an entry that did move
    if crate::xtra_datadir::pending("swap-journal") {
        all.extend(needed_in(&crate::xtra_datadir::old_dir().join("swap-journal"))?);
    }
    Some(all)
}

/// the Recently deleted entry for what the update did not put in place at to: the same one on each try, and one per folder
fn aside(path: &Path, plan: &Plan, to: &Path) -> String {
    let mut folders: Vec<_> = plan.renames.iter().map(|(_, t)| t.parent()).collect();
    folders.sort();
    folders.dedup();
    format!("aside-{}-{}", path.file_stem().unwrap_or_default().to_string_lossy(), folders.iter().position(|f| *f == to.parent()).unwrap_or(0))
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
            // (one that does not parse was cut short while an older build wrote it: its swap never started)
            Ok(b) => if let Ok(plan) = serde_json::from_slice::<Plan>(&b) {
                names.extend(plan.trash.as_ref().and_then(|t| Some(t.file_name()?.to_string_lossy().to_lowercase())));
                names.extend(plan.renames.iter().map(|(_, to)| aside(&path, &plan, to).to_lowercase()));
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {} // that swap just finished
            Err(_) => return None,
        }
    }
    Some(names)
}

fn gone(p: &Path) -> bool {
    matches!(p.try_exists(), Ok(false))
}

/// whether to is free for a file going back: its folder is made again if gone, never the mods folder itself; unknown is never renamed over
fn free(to: &Path, mods: &Path) -> std::io::Result<bool> {
    if to.try_exists()? {
        return Ok(false);
    }
    if let Some(folder) = to.parent().filter(|f| f.starts_with(mods) && mods.is_dir()) {
        std::fs::create_dir_all(folder)?;
    }
    Ok(true)
}

/// whether a folder can be told now: the nearest listed folder must really be there, not a link to an unplugged drive
fn reachable(p: &Path) -> bool {
    p.ancestors().skip(1).find(|a| !a.symlink_metadata().is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)).is_some_and(Path::is_dir)
}

/// puts back every swap a closed or crashed run cut short, newest first; a plan stays for the next start if a mod is locked or a file cannot go back
/// returns the messages for what could not be put back
pub fn recover(mods: &Path) -> (Vec<String>, bool) {
    let _one = crate::xtra_trash::ONE_MOVE.blocking_lock(); // never beside a restore
    let (said, waits) = recover_in(&dir(), mods);
    (said, waits || crate::xtra_datadir::pending("swap-journal")) // a plan not here yet can name a staging folder too
}

fn recover_in(dir: &Path, mods_folder: &Path) -> (Vec<String>, bool) {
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
        if path.extension().is_none_or(|x| x != "json") {
            if path.extension().is_some_and(|x| x == "part" || x == "tmp") {
                let _ = std::fs::remove_file(&path); // cut short while it was written: its swap never started (a .part), or the plan itself is beside it
            }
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
        // a mods folder out of reach (an unplugged drive) cannot be checked or restored, so its staging folder waits too
        if let Some(p) = mods.iter().find(|p| !reachable(p)) {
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
        // the entry, wherever the data move has it (in parts, when one of its files was in use)
        let entries: Vec<PathBuf> = plan.trash.iter().flat_map(|t| crate::xtra_trash::places(t)).collect();
        let trashed: Vec<(&PathBuf, PathBuf)> = plan.trashed.iter().filter_map(|p| {
            let name = p.file_name()?;
            let there = entries.iter().map(|e| e.join(name)).find(|f| !gone(f) && crate::xtra_trash::was_at(f, p));
            Some((p, there.or_else(|| Some(entries.first()?.join(".none")))?)) // (a place that is never there)
        }).collect();
        let is_update = |i: usize| !crate::xtra_lock::is_mod_file(&plan.renames[i].0); // a new file, else an original that got another name
        // only the file a rename moved (its file number): never one put back there since
        let same = |i: usize, at: &Path| plan.ids.get(i).copied().flatten().is_some_and(|was| id(at) == Some(was)) && plan.prints.get(i).copied().flatten().is_none_or(|was| print(at) == Some(was));
        let moved = |i: usize| same(i, &plan.renames[i].1);
        let updates = || (0..plan.renames.len()).filter(|i| is_update(*i));
        let the_mod = |p: &Path| crate::xtra_bundle::mod_base(p).to_string_lossy().replace('/', "\\").to_lowercase();
        let put_here = |at: &Path| plan.renames.iter().enumerate().any(|(i, (_, to))| crate::xtra_bundle::same_name(to, at) && moved(i));
        // its place has a file that this change did not put there: the original itself, or another one
        let taken = |home: &Path| !gone(home) && !put_here(home);
        // a copy to another drive that was cut short before its original went (or another mod's: every container has the same .pak)
        let copy = |p: &Path, t: &Path| taken(p) && crate::xtra_datadir::same_content(p, t);
        // each original: its own place, whether it is where it went, and whether its own place could be another file's
        let originals: Vec<(&PathBuf, bool, bool)> = trashed.iter().map(|(p, t)| (*p, !gone(t), !gone(t) && taken(p) && !copy(p, t)))
            .chain(plan.renames.iter().enumerate().filter(|(i, _)| !is_update(*i)).map(|(i, (from, to))| {
                let there = if plan.ids.get(i).is_some_and(Option::is_some) { moved(i) } else { !gone(to) };
                (from, there, there && taken(from))
            })).collect();
        // not where it went, with nothing in its own place, or only a file this change put there
        let lost: Vec<&PathBuf> = originals.iter().filter(|(home, there, _)| !there && !taken(home)).map(|o| o.0).collect();
        // if an original is lost and an update file is in place, the change is finished rather than undone, since the update may be all that is left
        let finish = !lost.is_empty() && updates().any(moved) && !originals.iter().any(|o| taken(o.0)) && !updates().any(|i| taken(&plan.renames[i].1));
        // a mod goes back whole or not at all: one with another file under one of its names would be half of each
        let mut stays: HashSet<String> = originals.iter().filter(|o| o.2).map(|o| the_mod(o.0)).collect();
        // a Replace from Recently deleted notes no renames: a file it did not take from there is the restored mod's
        if plan.renames.is_empty() {
            stays.extend(plan.trashed.iter().filter(|p| crate::xtra_ops::taken(&crate::xtra_bundle::main_of(p), Path::new("")).iter().any(|f| !plan.trashed.contains(f))).map(|p| the_mod(p)));
        }
        // a mod's main file goes back last, and not at all when another file of the mod could not
        use crate::xtra_bundle::mounts;
        // the update's files first: an original never goes back beside one of them that could not
        for originals_turn in [false, true] {
            let mut back: Vec<_> = plan.renames.iter().enumerate().rev().filter(|(i, _)| !finish && is_update(*i) != originals_turn && moved(*i)).map(|(_, r)| r).collect();
            if originals_turn { back.sort_by_key(|(_, to)| mounts(to)) }
            for (from, to) in back {
                if originals_turn && stays.contains(&the_mod(from)) {
                    continue;
                }
                // a change of case is one file under both names, so its old name never looks free
                let back = if crate::xtra_bundle::same_name(from, to) { crate::xtra_bundle::move_new(to, from) }
                    else { free(from, mods_folder).and_then(|free| if free { crate::xtra_bundle::move_new(to, from) } else { Ok(()) }) };
                if let Err(e) = back {
                    if originals_turn { stays.insert(the_mod(from)); }
                    stuck.push(format!("{} could not go back to {} ({e})", to.display(), from.display()));
                }
            }
            stays.extend(updates().filter(|i| moved(*i)).map(|i| the_mod(&plan.renames[i].1)));
        }
        // some of a mod's files have the new name and the rest still the old one: the plan stays until it can be whole
        let half = |home: &Path| plan.renames.iter().enumerate().any(|(i, (from, _))| !is_update(i) && the_mod(from) == the_mod(home) && same(i, from));
        for (from, to) in plan.renames.iter().enumerate().filter(|(i, (from, to))| !finish && !is_update(*i) && !crate::xtra_bundle::same_name(from, to) && moved(*i) && taken(from) && half(from)).map(|(_, r)| r) {
            stuck.push(format!("{} could not go back to {} (another file has that name)", to.display(), from.display()));
        }
        // with an original lost, the update's files that are not in place
        let mut rest: Vec<&(PathBuf, PathBuf)> = updates().filter(|i| !lost.is_empty() && same(*i, &plan.renames[*i].0)).map(|i| &plan.renames[i]).collect();
        rest.sort_by_key(|(_, to)| mounts(to));
        for (from, to) in rest.iter().filter(|_| finish) {
            if let Err(e) = free(to, mods_folder).and_then(|free| if free { crate::xtra_bundle::move_new(from, to) } else { Ok(()) }) {
                stuck.push(format!("{} could not go to {} ({e})", from.display(), to.display()));
            }
        }
        // nor beside a file this change put there that stays
        stays.extend((0..plan.renames.len()).filter(|i| moved(*i)).map(|i| the_mod(&plan.renames[i].1)));
        let mut back: Vec<_> = trashed.iter().filter(|(_, t)| !finish && !gone(t)).collect();
        back.sort_by_key(|(p, _)| mounts(p));
        for (p, t) in back {
            if stays.contains(&the_mod(p)) {
                continue;
            }
            let put = free(p, mods_folder).and_then(|free| if free { crate::xtra_trash::put_back(t.parent().unwrap_or(t), p) } else { Ok(()) });
            if let Err(e) = put {
                stays.insert(the_mod(p));
                stuck.push(format!("{} is in Settings > Recently deleted ({e})", p.display()));
            }
        }
        // what Recently deleted has of one that never left (its record, or a copy): Restore would put it over the whole mod
        for (p, t) in trashed.iter().filter(|(p, _)| taken(p) && !stays.contains(&the_mod(p))) {
            if copy(p, t) {
                let _ = std::fs::remove_file(t);
            }
            for file in entries.iter().map(|e| e.join(p.file_name().unwrap_or_default())).filter(|f| gone(f) && crate::xtra_trash::was_at(f, p)) {
                let _ = std::fs::remove_file(PathBuf::from(format!("{}.from", file.display())));
            }
        }
        // what stays in Recently deleted is as new there from now on: it is purged right after this
        let left: Vec<&(&PathBuf, PathBuf)> = trashed.iter().filter(|(_, t)| !gone(t)).collect();
        let placed = updates().all(moved);
        let mut kept_aside = false;
        if stuck.is_empty() {
            for (p, t) in &left {
                if let Err(e) = crate::xtra_trash::renew(t.parent().unwrap_or(t)) {
                    stuck.push(format!("{} is in Settings > Recently deleted ({e})", p.display()));
                }
            }
            // what the update did not put in place goes there too, not to the start sweep
            rest.retain(|(from, _)| !gone(from));
            for (from, to) in &rest {
                if let Err(e) = crate::xtra_trash::set_aside(&crate::xtra_trash::trash_dir().join(aside(&path, &plan, to)), from, to) {
                    stuck.push(format!("{} could not go to Recently deleted ({e})", from.display()));
                }
            }
            let dirs: HashSet<PathBuf> = plan.renames.iter().map(|(_, to)| crate::xtra_trash::trash_dir().join(aside(&path, &plan, to))).filter(|d| d.is_dir()).collect();
            kept_aside = !dirs.is_empty();
            for dir in dirs {
                if let Err(e) = crate::xtra_trash::renew(&dir) {
                    stuck.push(format!("{} is in Settings > Recently deleted ({e})", dir.display()));
                }
            }
        }
        for e in &entries {
            crate::xtra_trash::abandon(e); // the tags saved with it too, once its files are back
        }
        // a file that could not go back (locked, say) keeps the plan for the next start
        let names = |l: Vec<&PathBuf>| l.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ");
        if stuck.is_empty() && !left.is_empty() {
            all.push(format!("A change to mods was cut short. What it replaced could not go back to its place, so it is in Settings > Recently deleted for 7 more days: {}", names(left.iter().map(|l| l.0).collect())));
        }
        let renamed: Vec<&PathBuf> = plan.renames.iter().enumerate().filter(|(i, _)| !finish && !is_update(*i) && !crate::xtra_bundle::same_name(&plan.renames[*i].0, &plan.renames[*i].1) && moved(*i)).map(|(_, (_, to))| to).collect();
        if stuck.is_empty() && !renamed.is_empty() {
            all.push(format!("A change to mods was cut short. Another file has the name these had before it, so they keep the new one: {}", names(renamed)));
        }
        if stuck.is_empty() && lost.is_empty() {
            log::warn!("[swap journal] put back a swap that was cut short: {}", path.display());
            let _ = std::fs::remove_file(&path);
        } else if stuck.is_empty() {
            // set aside, so it is said once and not at every start
            let kept = dir.join("unrecovered");
            if let Err(e) = std::fs::create_dir_all(&kept).and_then(|()| crate::xtra_bundle::move_new(&path, &kept.join(path.file_name().unwrap_or_default()))) {
                log::warn!("[swap journal] {} could not be set aside: {e}", path.display());
            }
            all.push(format!("A change to mods was cut short, and these files are no longer where it left them: {}. {}", names(lost),
                if finish && placed { "The new version is in place." }
                else if kept_aside { "The new version is in Settings > Recently deleted." }
                else { "If you did not move them, the mod has to be installed again." }));
        }
        // a file that could not go back keeps its staging folder while it is there; one its own run already removed is no reason to keep the rest
        waits |= !stuck.is_empty() && plan.renames.iter().any(|(f, _)| !crate::xtra_lock::is_mod_file(f) && f.parent().is_some_and(Path::exists));
        all.extend(stuck);
    }
    (all, waits)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every way a mod's files get another name, stopped before each file it moves, then the next start.
    #[test]
    fn a_rename_cut_short_anywhere_leaves_whole_mods() {
        use crate::xtra_bundle::{companion, RACE};
        type Op = fn(&Path, &Path) -> Result<(), String>;
        let rename: Op = |old, new| crate::rename_mod_files(old, new).map_err(|e| e.to_string());
        let overwrite: Op = |old, new| crate::replace_mod_files(old, new).map_err(|e| e.to_string());
        let picked: Op = |old, new| {
            let (to, aside) = crate::xtra_ops::place(new, old, Some("replace"))?;
            let done = crate::rename_mod_files(old, &to).map_err(|e| e.to_string());
            drop(aside);
            done
        };
        let priority: Op = |old, _| crate::rename_priority(old, 3, None).map(|_| ());
        let ways = [("rename", rename, "New_9999999_P", false), ("case", rename, "OLD_9999999_P", false), ("overwrite", overwrite, "New_9999999_P", true),
            ("replace", picked, "New_9999999_P", true), ("priority", priority, "Old_14999999_P", false)];
        let forms: [(&str, &[&str]); 5] = [("pak", &["utoc", "ucas"]), ("pak", &[]), ("bak_repak", &["utoc", "ucas"]), ("bak_repak", &["utoc.bak_repak", "ucas.bak_repak"]), ("pak.bak_repak", &["utoc.pak_disabled", "ucas.pak_disabled"])];
        let mut wrong = Vec::new();
        for (way, op, stem, taken) in ways {
            for (main, parts) in forms {
                for stop in 1.. {
                    let d = tempfile::tempdir().unwrap();
                    let mods = d.path().join("~mods");
                    std::fs::create_dir(&mods).unwrap();
                    let journal = d.path().join("journal");
                    OWN.set(Some(journal.clone()));
                    let old = mods.join(format!("Old_9999999_P.{main}"));
                    let new = mods.join(format!("{stem}.{main}"));
                    let write = |of: &Path, parts: &[&str], text: &str| std::iter::once(of.to_path_buf()).chain(parts.iter().map(|x| companion(of, x))).for_each(|p| std::fs::write(p, text).unwrap());
                    write(&old, parts, "ours");
                    if taken { write(&new, &["utoc", "ucas"], "theirs") }
                    let list = || { let mut v: Vec<(String, String)> = std::fs::read_dir(&mods).unwrap().flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), std::fs::read_to_string(e.path()).unwrap())).collect(); v.sort(); v };
                    let before = list();
                    let mut after: Vec<(String, String)> = std::iter::once(main).chain(parts.iter().copied()).map(|x| (format!("{stem}.{x}"), "ours".into())).collect();
                    after.sort();
                    let left = std::cell::Cell::new(stop);
                    RACE.set(Some(Box::new(move |_| { left.set(left.get() - 1); assert!(left.get() > 0, "stopped here") })));
                    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| op(&old, &new)));
                    RACE.set(None);
                    if let Ok(done) = &run { done.as_ref().unwrap(); }
                    let said = recover_in(&journal, &mods);
                    crate::xtra_bundle::sweep_staging(&mods, std::time::SystemTime::now() + std::time::Duration::from_secs(60));
                    let now = list();
                    if (run.is_ok() && now != after) || (now != after && now != before) || said != (vec![], false) || std::fs::read_dir(&journal).is_ok_and(|l| l.count() > 0) {
                        wrong.push(format!("{way} {main} {parts:?} stop {stop}: {now:?} {said:?}"));
                    }
                    if run.is_ok() { break }
                }
            }
        }
        OWN.set(None);
        assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
    }

    /// Replace from Recently deleted, stopped before each file it moves, then the next start.
    #[test]
    fn a_restore_that_replaces_never_mixes_two_mods() {
        use crate::xtra_bundle::RACE;
        let sets: [&[&str]; 4] = [&["pak"], &["pak", "utoc", "ucas"], &["bak_repak", "utoc", "ucas"], &["bak_repak", "utoc.bak_repak", "ucas.bak_repak"]];
        let mut wrong = Vec::new();
        for there in sets {
            // with no name of theirs the same, the restore asks nothing and nothing is replaced
            for deleted in sets.into_iter().filter(|d| d.iter().any(|x| there.contains(x))) {
                for stop in 1.. {
                    let d = tempfile::tempdir().unwrap();
                    let (j, mods, trash) = (d.path().join("journal"), d.path().join("mods"), d.path().join("trash"));
                    std::fs::create_dir_all(&mods).unwrap();
                    OWN.set(Some(j.clone()));
                    let put = |set: &[&str], text: &str| set.iter().map(|x| mods.join(format!("A_P.{x}"))).inspect(|p| std::fs::write(p, text).unwrap()).collect::<Vec<_>>();
                    let files = put(deleted, "restored");
                    let dir = crate::xtra_trash::reserve_in(&trash, Some("mine".into())).unwrap();
                    crate::xtra_trash::discard_all(&dir, &files.iter().map(|p| p.as_path()).collect::<Vec<_>>()).unwrap();
                    put(there, "there");
                    let left = std::cell::Cell::new(stop);
                    RACE.set(Some(Box::new(move |_| { left.set(left.get() - 1); assert!(left.get() > 0, "stopped here") })));
                    let run = std::panic::catch_unwind(|| crate::xtra_trash::restore_from(&trash, &["mine".into()], Some("replace")));
                    RACE.set(None);
                    recover_in(&j, &mods);
                    let texts: HashSet<String> = std::fs::read_dir(&mods).unwrap().map(|e| std::fs::read_to_string(e.unwrap().path()).unwrap()).collect();
                    // cut short between two of its files, the rest is still in Recently deleted, and one more Restore makes it whole
                    if texts == HashSet::from(["restored".to_string()]) && run.is_err() {
                        assert!(crate::xtra_trash::restore_from(&trash, &["mine".into()], None).is_ok());
                        assert!(files.iter().all(|p| std::fs::read_to_string(p).is_ok_and(|t| t == "restored")), "{there:?} {deleted:?} {stop}");
                    }
                    if texts.len() != 1 {
                        wrong.push(format!("{there:?} replaced by {deleted:?}, stop {stop}: {:?}", std::fs::read_dir(&mods).unwrap().map(|e| e.unwrap().path()).map(|p| (p.extension().unwrap().to_owned(), std::fs::read_to_string(&p).unwrap())).collect::<Vec<_>>()));
                    }
                    if run.is_ok() { break }
                }
            }
        }
        OWN.set(None);
        assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
    }

    #[test]
    fn the_recovery_at_startup_never_runs_beside_a_restore() {
        let d = tempfile::tempdir().unwrap();
        let (mods, old, new) = (d.path().join("mods"), d.path().join("mods/A_P.pak"), d.path().join("mods/B_P.pak"));
        std::fs::create_dir(&mods).unwrap();
        std::fs::write(&old, "a").unwrap();
        OWN.set(Some(d.path().join("journal")));
        std::mem::forget(begin(&Plan { renames: vec![(old.clone(), new.clone())], ..Default::default() }).unwrap());
        std::fs::rename(&old, &new).unwrap(); // and the app closed here
        crate::xtra_bundle::RACE.set(Some(Box::new(|_| assert!(crate::xtra_trash::ONE_MOVE.try_lock().is_err(), "a restore could run now"))));
        let (said, _) = recover(&mods);
        crate::xtra_bundle::RACE.set(None);
        OWN.set(None);
        assert!(said.is_empty() && old.exists() && !new.exists(), "{said:?}");
    }

    #[test]
    fn a_mod_between_two_names_keeps_its_plan_until_it_is_whole() {
        let d = tempfile::tempdir().unwrap();
        let j = d.path().join("journal");
        let p = |n: &str| d.path().join(n);
        let x = ["utoc", "ucas", "pak"];
        x.iter().for_each(|x| std::fs::write(p(&format!("A_P.{x}")), x).unwrap());
        let renames = x.map(|x| (p(&format!("A_P.{x}")), p(&format!("B_P.{x}"))));
        begin_in(&j, &Plan { renames: renames.to_vec(), ..Default::default() }).unwrap().keep();
        renames[..2].iter().for_each(|(from, to)| std::fs::rename(from, to).unwrap());
        std::fs::write(p("A_P.utoc"), "another").unwrap();
        for _ in 0..2 {
            let (said, _) = recover_in(&j, d.path());
            assert!(said.iter().any(|s| s.contains("B_P.utoc") && s.contains("A_P.utoc")), "{said:?}");
            assert_eq!((has(d.path(), "A_P.utoc"), has(d.path(), "A_P.pak"), has(d.path(), "B_P.ucas")), ("another".into(), "pak".into(), "ucas".into()));
        }
        std::fs::remove_file(p("A_P.utoc")).unwrap();
        assert_eq!(recover_in(&j, d.path()), (vec![], false));
        assert!(x.iter().all(|x| has(d.path(), &format!("A_P.{x}")) == *x && !p(&format!("B_P.{x}")).exists()));
    }

    #[cfg(windows)]
    #[test]
    fn a_main_file_never_goes_back_before_its_containers() {
        let hold = |p: PathBuf| std::os::windows::fs::OpenOptionsExt::share_mode(std::fs::OpenOptions::new().read(true), 1).open(p).unwrap();
        for held in ["utoc", "ucas"] {
            let d = tempfile::tempdir().unwrap();
            let j = d.path().join("journal");
            let (mods, _, dir) = cut(d.path(), &j, &[]);
            let whole = || ["utoc", "ucas", "pak"].iter().all(|x| has(&mods, &format!("A_P.{x}")) == format!("old {x}"));
            let open = hold(dir.join(format!("A_P.{held}")));
            assert_eq!(recover_in(&j, d.path()).0.len(), 1);
            assert!(!mods.join("A_P.pak").exists() && dir.join("A_P.pak").exists(), "{held} still in Recently deleted");
            drop(open);
            assert_eq!(recover_in(&j, d.path()), (vec![], false));
            assert!(whole());
            // the same for one that goes back to its old name
            let renames = ["utoc", "ucas", "pak"].map(|x| (mods.join(format!("A_P.{x}")), mods.join(format!("B_P.{x}"))));
            begin_in(&j, &Plan { renames: renames.to_vec(), ..Default::default() }).unwrap().keep();
            renames.iter().for_each(|(from, to)| std::fs::rename(from, to).unwrap());
            let open = hold(mods.join(format!("B_P.{held}")));
            assert_eq!(recover_in(&j, d.path()).0.len(), 1);
            assert!(!mods.join("A_P.pak").exists() && mods.join("B_P.pak").exists(), "{held} still under the new name");
            drop(open);
            assert_eq!(recover_in(&j, d.path()), (vec![], false));
            assert!(whole());
        }
    }

    /// A Replace that stops because a file is in use, with one of its own files that cannot go back either.
    #[cfg(windows)]
    #[test]
    fn a_replaced_mod_never_goes_back_beside_a_file_that_got_stuck() {
        use crate::xtra_bundle::RACE;
        type Op = fn(&Path, &Path) -> Result<(), String>;
        let overwrite: Op = |old, new| crate::replace_mod_files(old, new);
        let picked: Op = |old, new| {
            let (to, aside) = crate::xtra_ops::place(new, old, Some("replace"))?;
            crate::rename_mod_files(old, &to).map_err(|e| aside.put_back(e))
        };
        // taken: that program also writes a file under the name it had before, and the old mod has no file of its own there
        for (op, taken) in [(overwrite, false), (picked, false), (overwrite, true), (picked, true)] {
            let d = tempfile::tempdir().unwrap();
            let (j, mods) = (d.path().join("journal"), d.path().join("mods"));
            std::fs::create_dir(&mods).unwrap();
            OWN.set(Some(j.clone()));
            let x = ["pak", "utoc", "ucas"];
            let all: Vec<(&str, &str)> = x.iter().map(|x| ("A", *x)).chain(x[..if taken { 1 } else { 3 }].iter().map(|x| ("B", *x))).collect();
            all.iter().for_each(|(m, x)| std::fs::write(mods.join(format!("{m}_P.{x}")), format!("{m} {x}")).unwrap());
            // when the second file is about to move, another program opens it and the one that moved before it
            let held = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
            let (hold, at) = (held.clone(), mods.clone());
            RACE.set(Some(Box::new(move |to: &Path| if to == at.join("B_P.ucas") && hold.borrow().is_empty() && at.join("B_P.utoc").exists() {
                for f in ["B_P.utoc", "A_P.ucas"] { hold.borrow_mut().push(std::os::windows::fs::OpenOptionsExt::share_mode(std::fs::OpenOptions::new().read(true), 1).open(at.join(f)).unwrap()) }
                if taken { std::fs::write(at.join("A_P.utoc"), "another").unwrap() }
            })));
            let e = op(&mods.join("A_P.pak"), &mods.join("B_P.pak")).unwrap_err();
            RACE.set(None);
            assert!(e.contains(crate::xtra_bundle::NOT_PUT_BACK) && e.contains("Recently deleted") && !held.borrow().is_empty(), "{e}");
            assert_eq!((has(&mods, "B_P.utoc"), has(&mods, "B_P.pak"), has(&mods, "B_P.ucas")), ("A utoc".into(), String::new(), String::new()), "nothing of the old mod beside it");
            held.borrow_mut().clear();
            if taken { std::fs::remove_file(mods.join("A_P.utoc")).unwrap() }
            assert_eq!(recover_in(&j, &mods), (vec![], false));
            OWN.set(None);
            assert!(all.iter().all(|(m, x)| has(&mods, &format!("{m}_P.{x}")) == format!("{m} {x}")));
        }
    }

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
            let (said, waits) = f.run(|| recover_in(&notes, &f.mods));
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
        let (said, waits) = recover_in(&j, d.path());
        assert!(open.0.exists(), "a plan that did not read is not one that was cut short");
        assert!(said.len() == 1 && waits && b.exists(), "{said:?}");
        drop(held);
        assert_eq!(recover_in(&j, d.path()), (vec![], false));
        assert_eq!((std::fs::read_to_string(&a).unwrap().as_str(), std::fs::read_dir(&j).unwrap().count()), ("original", 0));
    }

    #[test]
    fn a_plan_names_the_trash_entry_it_needs_until_it_is_put_back() {
        let d = tempfile::tempdir().unwrap();
        let (j, p) = (d.path().join("journal"), d.path().join("A_P.pak"));
        let names = |v: &[&str]| Some(v.iter().map(|s| s.to_string()).collect::<HashSet<_>>());
        let entry = |_: &Path| names(&["entry-1"]);
        assert_eq!(needed_in(&j), names(&[]), "no journal yet");
        let dir = crate::xtra_trash::reserve_in(&d.path().join("trash"), Some("Entry-1".into())).unwrap();
        std::fs::write(&p, "only copy").unwrap();
        let open = begin_in(&j, &Plan { trash: Some(dir.clone()), trashed: vec![p.clone()], ..Default::default() }).unwrap();
        open.keep();
        crate::xtra_trash::discard(&dir, &p).unwrap();
        assert!(std::fs::read_dir(&j).unwrap().flatten().all(|e| e.path().extension().is_some_and(|x| x == "json")), "nothing half written stays");
        assert_eq!(needed_in(&j), entry(&open.0));
        // what a kill left while a plan was written, and a plan set aside, name nothing
        std::fs::write(j.join("cut.json.part"), "{\"tra").unwrap();
        std::fs::write(j.join("cut.json"), "{\"tra").unwrap();
        std::fs::copy(&open.0, open.0.with_extension("json.1.tmp")).unwrap();
        std::fs::create_dir_all(j.join("unrecovered")).unwrap();
        std::fs::write(j.join("unrecovered").join("x.json"), "{").unwrap();
        assert_eq!(needed_in(&j), entry(&open.0));
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let _held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&open.0).unwrap();
            assert_eq!(needed_in(&j), None, "one that cannot be read could name any entry");
        }
        assert_eq!(recover_in(&j, d.path()), (vec![], false));
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "only copy");
        assert!(!dir.exists() && !j.join("cut.json.part").exists() && !open.0.with_extension("json.1.tmp").exists() && j.join("unrecovered").join("x.json").exists());
        assert_eq!(needed_in(&j), names(&[]));
    }

    #[test]
    fn an_original_that_is_nowhere_is_said_once_and_its_plan_kept() {
        let d = tempfile::tempdir().unwrap();
        let (j, mods, trash) = (d.path().join("journal"), d.path().join("mods"), d.path().join("trash"));
        std::fs::create_dir_all(&mods).unwrap();
        let p = |n: &str| mods.join(n);
        let text = |n: &str| std::fs::read_to_string(p(n)).unwrap_or_default();
        let kept = || std::fs::read_dir(j.join("unrecovered")).map_or(0, |l| l.count());
        let files = || { let mut v: Vec<String> = std::fs::read_dir(&mods).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect(); v.sort(); v };
        let once = |says: &str| {
            let (said, waits) = recover_in(&j, d.path());
            assert!(said.iter().filter(|s| s.contains("no longer where")).count() == 1 && said.iter().any(|s| s.contains("no longer where") && s.contains(says)) && !waits, "{said:?}");
            assert_eq!(recover_in(&j, d.path()), (vec![], false), "not at every start");
        };
        // an install over A_P, its .ucas gone from the trash. `placed`: the update's files already in place
        let cut = |entry: &str, placed: &[&str]| {
            let dir = crate::xtra_trash::reserve_in(&trash, Some(entry.into())).unwrap();
            for x in ["pak", "utoc", "ucas"] {
                std::fs::write(p(&format!("A_P.{x}")), "old").unwrap();
                std::fs::write(p(&format!("A_P.{x}.repakxtra-tmp")), "new").unwrap();
            }
            let old = ["A_P.pak", "A_P.utoc", "A_P.ucas"].map(p);
            let renames: Vec<_> = ["pak", "utoc", "ucas"].iter().map(|x| (p(&format!("A_P.{x}.repakxtra-tmp")), p(&format!("A_P.{x}")))).collect();
            begin_in(&j, &Plan { trash: Some(dir.clone()), trashed: old.to_vec(), renames, ..Default::default() }).unwrap().keep();
            crate::xtra_trash::discard_all(&dir, &old.iter().map(|o| o.as_path()).collect::<Vec<_>>()).unwrap();
            std::fs::remove_file(dir.join("A_P.ucas")).unwrap();
            placed.iter().for_each(|x| std::fs::rename(p(&format!("A_P.{x}.repakxtra-tmp")), p(&format!("A_P.{x}"))).unwrap());
            dir
        };
        // none of the update is in place: the old mod goes back, and the update's files sit in Recently deleted under the names they were meant for
        cut("one", &[]);
        once("A_P.ucas");
        assert_eq!((files(), text("A_P.pak"), kept()), (vec!["A_P.pak".into(), "A_P.utoc".into()], "old".into(), 1));
        let aside: Vec<PathBuf> = std::fs::read_dir(crate::xtra_trash::trash_dir()).unwrap().flatten().map(|e| e.path())
            .filter(|e| std::fs::read_to_string(e.join("A_P.ucas.repakxtra-tmp.from")).is_ok_and(|f| Path::new(&f) == p("A_P.ucas"))).collect();
        assert_eq!(aside.len(), 1);
        assert_eq!(std::fs::read_dir(&aside[0]).unwrap().count(), 6);
        std::fs::remove_dir_all(&aside[0]).unwrap();
        files().iter().for_each(|f| std::fs::remove_file(p(f)).unwrap());
        // part of it is in place: it is finished, never half of each, and the old files stay in Recently deleted
        let dir = cut("two", &["utoc"]);
        once("A_P.ucas");
        assert_eq!(files(), ["A_P.pak", "A_P.ucas", "A_P.utoc"]);
        assert!(["pak", "utoc", "ucas"].iter().all(|x| text(&format!("A_P.{x}")) == "new") && dir.join("A_P.pak").exists() && kept() == 2);
        assert!(dir.join("A_P.ucas.from").exists(), "Restore still knows that one is missing");
        files().iter().for_each(|f| std::fs::remove_file(p(f)).unwrap());
        // an older B_P is the lost one: A_P, renamed to its name for the update, still goes back whole
        for x in ["pak", "utoc"] {
            std::fs::write(p(&format!("A_P.{x}")), x).unwrap();
        }
        std::fs::write(p("B_P.utoc"), "older").unwrap();
        let dir = crate::xtra_trash::reserve_in(&trash, Some("three".into())).unwrap();
        begin_in(&j, &Plan { trash: Some(dir.clone()), trashed: vec![p("B_P.utoc")], renames: vec![(p("A_P.utoc"), p("B_P.utoc")), (p("A_P.pak"), p("B_P.pak"))], ..Default::default() }).unwrap().keep();
        crate::xtra_trash::discard(&dir, &p("B_P.utoc")).unwrap();
        std::fs::remove_file(dir.join("B_P.utoc")).unwrap();
        std::fs::rename(p("A_P.utoc"), p("B_P.utoc")).unwrap();
        once("B_P.utoc");
        assert_eq!((files(), text("A_P.utoc"), kept()), (vec!["A_P.pak".into(), "A_P.utoc".into()], "utoc".into(), 3));
        // an update of A_P that kept the original as B_P: the kept .ucas is gone, so the update stays and the older B_P's files never mix with it
        files().iter().for_each(|f| std::fs::remove_file(p(f)).unwrap());
        let dir = crate::xtra_trash::reserve_in(&trash, Some("four".into())).unwrap();
        let both = ["utoc", "ucas"];
        for x in both {
            std::fs::write(p(&format!("A_P.{x}")), "original").unwrap();
            std::fs::write(p(&format!("B_P.{x}")), "older").unwrap();
            std::fs::write(p(&format!("A_P.{x}.repakxtra-tmp")), "update").unwrap();
        }
        let renames: Vec<_> = both.iter().map(|x| (p(&format!("A_P.{x}")), p(&format!("B_P.{x}")))).chain(both.iter().map(|x| (p(&format!("A_P.{x}.repakxtra-tmp")), p(&format!("A_P.{x}"))))).collect();
        begin_in(&j, &Plan { trash: Some(dir.clone()), trashed: both.map(|x| p(&format!("B_P.{x}"))).to_vec(), renames: renames.clone(), ..Default::default() }).unwrap().keep();
        both.iter().for_each(|x| crate::xtra_trash::discard(&dir, &p(&format!("B_P.{x}"))).unwrap());
        renames.iter().for_each(|(from, to)| std::fs::rename(from, to).unwrap());
        std::fs::remove_file(p("B_P.ucas")).unwrap();
        once("A_P.ucas");
        assert_eq!((files(), text("A_P.utoc"), text("B_P.utoc"), kept()), (vec!["A_P.ucas".into(), "A_P.utoc".into(), "B_P.utoc".into()], "update".into(), "original".into(), 4));
        assert!(both.iter().all(|x| dir.join(format!("B_P.{x}")).exists()));
        // a change of priority: the old name's .ucas is gone and the new name has part of the update, or none of it yet
        for placed in [1, 0] {
            files().iter().for_each(|f| std::fs::remove_file(p(f)).unwrap());
            let dir = crate::xtra_trash::reserve_in(&trash, Some(format!("five-{placed}"))).unwrap();
            let staged = mods.join(".repakxtra-installing-1");
            std::fs::create_dir_all(&staged).unwrap();
            for x in ["utoc", "ucas", "pak"] {
                std::fs::write(p(&format!("A_9999999_P.{x}")), "old").unwrap();
                std::fs::write(staged.join(format!("A_99999999_P.{x}")), "new").unwrap();
            }
            let old = ["utoc", "ucas", "pak"].map(|x| p(&format!("A_9999999_P.{x}")));
            let renames: Vec<_> = ["utoc", "ucas", "pak"].iter().map(|x| format!("A_99999999_P.{x}")).map(|n| (staged.join(&n), p(&n))).collect();
            begin_in(&j, &Plan { trash: Some(dir.clone()), trashed: old.to_vec(), renames: renames.clone(), ..Default::default() }).unwrap().keep();
            crate::xtra_trash::discard_all(&dir, &old.iter().map(|o| o.as_path()).collect::<Vec<_>>()).unwrap();
            renames.iter().take(placed).for_each(|(from, to)| std::fs::rename(from, to).unwrap());
            std::fs::remove_file(dir.join("A_9999999_P.ucas")).unwrap();
            once("A_9999999_P.ucas");
            assert_eq!(std::fs::read_dir(&staged).unwrap().count(), 0, "nothing is left for the start sweep");
            std::fs::remove_dir(&staged).unwrap();
            let aside: Vec<PathBuf> = std::fs::read_dir(crate::xtra_trash::trash_dir()).unwrap().flatten().map(|e| e.path())
                .filter(|e| std::fs::read_to_string(e.join("A_99999999_P.ucas.from")).is_ok_and(|f| Path::new(&f) == p("A_99999999_P.ucas"))).collect();
            if placed == 1 {
                assert_eq!(files(), ["A_99999999_P.pak", "A_99999999_P.ucas", "A_99999999_P.utoc"]);
                assert!(aside.is_empty() && dir.join("A_9999999_P.pak").exists());
            } else {
                assert_eq!(files(), ["A_9999999_P.pak", "A_9999999_P.utoc"]);
                assert_eq!((aside.len(), std::fs::read_dir(&aside[0]).unwrap().count()), (1, 6));
                std::fs::remove_dir_all(&aside[0]).unwrap();
            }
        }
        // a renamed original that is nowhere: the other one goes back
        files().iter().for_each(|f| std::fs::remove_file(p(f)).unwrap());
        ["utoc", "pak"].iter().for_each(|x| std::fs::write(p(&format!("A_P.{x}")), "x").unwrap());
        begin_in(&j, &Plan { renames: vec![(p("A_P.utoc"), p("B_P.utoc")), (p("A_P.pak"), p("B_P.pak"))], ..Default::default() }).unwrap().keep();
        std::fs::remove_file(p("A_P.utoc")).unwrap();
        std::fs::rename(p("A_P.pak"), p("B_P.pak")).unwrap();
        once("A_P.utoc");
        assert_eq!((files(), kept()), (vec!["A_P.pak".to_string()], 7));
    }

    #[test]
    fn what_cannot_go_back_to_its_name_gets_its_seven_days_and_is_said() {
        let d = tempfile::tempdir().unwrap();
        let (j, trash, p) = (d.path().join("journal"), d.path().join("trash"), d.path().join("mods").join("Skins").join("A_P.pak"));
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "old").unwrap();
        let dir = crate::xtra_trash::reserve_in(&trash, Some("entry".into())).unwrap();
        begin_in(&j, &Plan { trash: Some(dir.clone()), trashed: vec![p.clone()], ..Default::default() }).unwrap().keep();
        crate::xtra_trash::discard(&dir, &p).unwrap();
        let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(8 * 24 * 3600);
        std::fs::File::options().write(true).open(dir.join("A_P.pak.from")).unwrap().set_modified(long_ago).unwrap();
        std::fs::write(&p, "put there by hand").unwrap();
        let (said, waits) = recover_in(&j, d.path());
        assert!(said.len() == 1 && said[0].contains("Recently deleted") && said[0].contains("A_P.pak") && !waits, "{said:?}");
        assert_eq!(needed_in(&j), Some(HashSet::new()), "the plan is done");
        crate::xtra_trash::purge_in(&trash, needed_in(&j));
        assert_eq!(std::fs::read_to_string(dir.join("A_P.pak")).unwrap(), "old", "and it can still be restored");
        // its folder is gone: it is made again, as Restore does, but never the mods folder itself
        std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
        begin_in(&j, &Plan { trash: Some(dir.clone()), trashed: vec![p.clone()], ..Default::default() }).unwrap().keep();
        assert_eq!(recover_in(&j, &d.path().join("moved").join("mods")).0.len(), 1);
        assert!(!p.parent().unwrap().exists() && needed_in(&j) != Some(HashSet::new()), "the plan waits for its folder");
        assert_eq!(recover_in(&j, d.path()), (vec![], false));
        assert!(std::fs::read_to_string(&p).unwrap() == "old" && !dir.exists());
    }

    /// An install over A_P cut short: its old files in the trash, the update's in a staging folder, those of `placed` in place.
    fn cut(d: &Path, j: &Path, placed: &[&str]) -> (PathBuf, PathBuf, PathBuf) {
        let (mods, staged) = (d.join("mods"), d.join("mods").join(".repakxtra-installing-1"));
        std::fs::create_dir_all(&staged).unwrap();
        let dir = crate::xtra_trash::reserve_in(&d.join("trash"), None).unwrap();
        for x in ["utoc", "ucas", "pak"] {
            std::fs::write(mods.join(format!("A_P.{x}")), format!("old {x}")).unwrap();
            std::fs::write(staged.join(format!("A_P.{x}")), format!("new {x}")).unwrap();
        }
        let old = ["utoc", "ucas", "pak"].map(|x| mods.join(format!("A_P.{x}")));
        begin_in(j, &Plan { trash: Some(dir.clone()), trashed: old.to_vec(), renames: old.iter().map(|o| (staged.join(o.file_name().unwrap()), o.clone())).collect(), ..Default::default() }).unwrap().keep();
        crate::xtra_trash::discard_all(&dir, &old.iter().map(|o| o.as_path()).collect::<Vec<_>>()).unwrap();
        placed.iter().for_each(|x| std::fs::rename(staged.join(format!("A_P.{x}")), mods.join(format!("A_P.{x}"))).unwrap());
        (mods, staged, dir)
    }
    /// The entry the only plan of `j` would keep its update in.
    fn the_aside(j: &Path) -> PathBuf {
        let path = std::fs::read_dir(j).unwrap().flatten().find(|e| e.path().extension().is_some_and(|x| x == "json")).unwrap().path();
        let plan: Plan = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        crate::xtra_trash::trash_dir().join(aside(&path, &plan, &plan.renames[0].1))
    }
    fn has(dir: &Path, f: &str) -> String {
        std::fs::read_to_string(dir.join(f)).unwrap_or_default()
    }

    #[test]
    fn a_mod_goes_back_whole_or_not_at_all() {
        for placed in [vec![], vec!["utoc"]] {
            let d = tempfile::tempdir().unwrap();
            let j = d.path().join("journal");
            // another .ucas of that name put there by hand
            let (mods, _, dir) = cut(d.path(), &j, &placed);
            std::fs::write(mods.join("A_P.ucas"), "by hand").unwrap();
            let (said, waits) = recover_in(&j, d.path());
            assert!(said.len() == 1 && said[0].contains("A_P.utoc") && !waits, "{said:?}");
            assert_eq!((has(&mods, "A_P.ucas"), has(&mods, "A_P.utoc"), has(&mods, "A_P.pak")), ("by hand".into(), String::new(), String::new()));
            assert!(["utoc", "ucas", "pak"].iter().all(|x| has(&dir, &format!("A_P.{x}")) == format!("old {x}")));
        }
        // the same with an original lost and part of the update in place: it is not finished with that .ucas in it
        let d = tempfile::tempdir().unwrap();
        let j = d.path().join("journal");
        let (mods, staged, dir) = cut(d.path(), &j, &["utoc"]);
        let kept = the_aside(&j);
        std::fs::write(mods.join("A_P.ucas"), "by hand").unwrap();
        std::fs::remove_file(dir.join("A_P.pak")).unwrap();
        let (said, _) = recover_in(&j, d.path());
        assert!(said.len() == 2 && said[1].ends_with("The new version is in Settings > Recently deleted."), "{said:?}");
        assert_eq!((has(&mods, "A_P.ucas"), has(&mods, "A_P.utoc"), has(&mods, "A_P.pak")), ("by hand".into(), String::new(), String::new()));
        let entry = kept;
        assert!(["utoc", "ucas", "pak"].iter().all(|x| has(&entry, &format!("A_P.{x}")) == format!("new {x}")) && std::fs::read_dir(&staged).unwrap().count() == 0);
        std::fs::remove_dir_all(&entry).unwrap();
    }

    #[test]
    fn a_mod_copied_over_the_update_by_hand_is_never_taken_away() {
        let d = tempfile::tempdir().unwrap();
        let j = d.path().join("journal");
        let (mods, _, dir) = cut(d.path(), &j, &["utoc", "ucas"]);
        // an overwrite keeps the file's number
        ["utoc", "ucas", "pak"].iter().for_each(|x| std::fs::write(mods.join(format!("A_P.{x}")), "copied over it by hand").unwrap());
        let (said, _) = recover_in(&j, d.path());
        assert!(said.len() == 1, "{said:?}");
        assert!(["utoc", "ucas", "pak"].iter().all(|x| has(&mods, &format!("A_P.{x}")) == "copied over it by hand" && has(&dir, &format!("A_P.{x}")) == format!("old {x}")));
    }

    #[cfg(windows)]
    #[test]
    fn an_original_waits_for_a_file_of_the_update_that_cannot_be_moved() {
        let d = tempfile::tempdir().unwrap();
        let (j, mods) = (d.path().join("journal"), d.path().join("mods"));
        std::fs::create_dir_all(&mods).unwrap();
        let p = |n: &str| mods.join(n);
        // a Mod Updater run: A_P became B_P, then the update took its name
        let x = ["utoc", "ucas", "pak"];
        for x in x {
            std::fs::write(p(&format!("A_P.{x}")), format!("old {x}")).unwrap();
            std::fs::write(p(&format!("A_P.{x}.repakxtra-tmp")), format!("new {x}")).unwrap();
        }
        let renames: Vec<_> = x.iter().map(|x| (p(&format!("A_P.{x}")), p(&format!("B_P.{x}")))).chain(x.iter().map(|x| (p(&format!("A_P.{x}.repakxtra-tmp")), p(&format!("A_P.{x}"))))).collect();
        begin_in(&j, &Plan { renames: renames.clone(), ..Default::default() }).unwrap().keep();
        renames.iter().take(5).for_each(|(from, to)| std::fs::rename(from, to).unwrap()); // all but the new .pak
        let held = std::os::windows::fs::OpenOptionsExt::share_mode(std::fs::OpenOptions::new().read(true), 1).open(p("A_P.ucas")).unwrap();
        assert_eq!(recover_in(&j, d.path()).0.len(), 1);
        assert_eq!((has(&mods, "A_P.ucas"), has(&mods, "A_P.pak"), has(&mods, "B_P.pak")), ("new ucas".into(), String::new(), "old pak".into()));
        drop(held);
        assert!(recover_in(&j, d.path()).0.is_empty());
        assert!(x.iter().all(|x| has(&mods, &format!("A_P.{x}")) == format!("old {x}") && !p(&format!("B_P.{x}")).exists()));
        // another mod has the old name by the next start: the original keeps the new one, and that is said
        begin_in(&j, &Plan { renames: renames[..3].to_vec(), ..Default::default() }).unwrap().keep();
        renames[..3].iter().for_each(|(from, to)| std::fs::rename(from, to).unwrap());
        std::fs::write(p("A_P.pak"), "by hand").unwrap();
        let (said, _) = recover_in(&j, d.path());
        assert!(said.len() == 1 && said[0].contains("B_P.pak") && said[0].contains("B_P.ucas"), "{said:?}");
        assert!(x.iter().all(|x| has(&mods, &format!("B_P.{x}")) == format!("old {x}")) && has(&mods, "A_P.pak") == "by hand" && !p("A_P.ucas").exists());
    }

    #[test]
    fn two_mods_of_one_name_are_kept_aside_as_two_deletions() {
        let d = tempfile::tempdir().unwrap();
        let (j, mods) = (d.path().join("journal"), d.path().join("mods"));
        let (staged, dir) = (mods.join(".repakxtra-installing-1"), crate::xtra_trash::reserve_in(&d.path().join("trash"), None).unwrap());
        let renames: Vec<_> = ["A", "B"].iter().map(|f| (staged.join(f).join("Skin.pak"), mods.join(f).join("Skin.pak"))).collect();
        for (from, to) in &renames {
            std::fs::create_dir_all(from.parent().unwrap()).unwrap();
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::write(from, to.to_string_lossy().as_bytes()).unwrap();
        }
        begin_in(&j, &Plan { trash: Some(dir.clone()), trashed: renames.iter().map(|r| r.1.clone()).collect(), renames: renames.clone(), ..Default::default() }).unwrap().keep();
        // the first one's old file is in Recently deleted, the second one's is gone
        std::fs::write(&renames[0].1, "old").unwrap();
        crate::xtra_trash::discard(&dir, &renames[0].1).unwrap();
        let first = the_aside(&j);
        assert_eq!(needed_in(&j).unwrap().len(), 3);
        let (said, _) = recover_in(&j, d.path());
        assert!(said.len() == 1 && said[0].contains(&*renames[1].1.to_string_lossy()) && !said[0].contains(&*renames[0].1.to_string_lossy()), "{said:?}");
        assert_eq!(std::fs::read_to_string(&renames[0].1).unwrap(), "old");
        let second = PathBuf::from(first.to_string_lossy().strip_suffix('0').map(|f| format!("{f}1")).unwrap());
        for (entry, (_, to)) in [first, second].iter().zip(&renames) {
            assert_eq!((has(entry, "Skin.pak"), has(entry, "Skin.pak.from")), (to.display().to_string(), to.display().to_string()));
            std::fs::remove_dir_all(entry).unwrap();
        }
    }

    #[test]
    fn the_pak_every_container_has_is_never_taken_for_a_copy() {
        let same = |d: &Path, dir: &Path| [dir.join("A_P.pak"), d.join("mods").join(".repakxtra-installing-1").join("A_P.pak"), d.join("mods").join("A_P.pak")]
            .iter().filter(|p| p.exists()).for_each(|p| std::fs::write(p, "stub").unwrap());
        // another version of the mod, put there by hand: its .pak is the same
        let d = tempfile::tempdir().unwrap();
        let j = d.path().join("journal");
        let (mods, _, dir) = cut(d.path(), &j, &[]);
        same(d.path(), &dir);
        ["utoc", "ucas", "pak"].iter().for_each(|x| std::fs::write(mods.join(format!("A_P.{x}")), if *x == "pak" { "stub" } else { "another version" }).unwrap());
        let (said, _) = recover_in(&j, d.path());
        assert!(said.len() == 1 && has(&dir, "A_P.pak") == "stub" && dir.join("A_P.pak.from").exists() && has(&dir, "A_P.utoc") == "old utoc", "{said:?}");
        // the update's own, in place and in use: the old one stays until it can go back
        #[cfg(windows)]
        {
            let d = tempfile::tempdir().unwrap();
            let j = d.path().join("journal");
            let (mods, staged, dir) = cut(d.path(), &j, &[]);
            same(d.path(), &dir);
            let path = std::fs::read_dir(&j).unwrap().flatten().next().unwrap().path();
            let mut plan: Plan = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            plan.prints = plan.renames.iter().map(|(from, _)| print(from)).collect();
            std::fs::write(&path, serde_json::to_vec(&plan).unwrap()).unwrap();
            ["utoc", "ucas", "pak"].iter().for_each(|x| std::fs::rename(staged.join(format!("A_P.{x}")), mods.join(format!("A_P.{x}"))).unwrap());
            let held = std::os::windows::fs::OpenOptionsExt::share_mode(std::fs::OpenOptions::new().read(true), 1).open(mods.join("A_P.pak")).unwrap();
            assert_eq!(recover_in(&j, d.path()).0.len(), 1);
            assert_eq!(has(&dir, "A_P.pak"), "stub");
            drop(held);
            assert_eq!(recover_in(&j, d.path()), (vec![], false));
            assert_eq!((has(&mods, "A_P.pak"), has(&mods, "A_P.utoc"), has(&mods, "A_P.ucas")), ("stub".into(), "old utoc".into(), "old ucas".into()));
        }
    }

    #[test]
    fn an_original_overwritten_under_its_new_name_is_a_lost_one() {
        let d = tempfile::tempdir().unwrap();
        let (j, mods) = (d.path().join("journal"), d.path().join("mods"));
        std::fs::create_dir_all(&mods).unwrap();
        let p = |n: &str| mods.join(n);
        let x = ["utoc", "ucas", "pak"];
        for x in x {
            std::fs::write(p(&format!("A_P.{x}")), format!("old {x}")).unwrap();
            std::fs::write(p(&format!("A_P.{x}.repakxtra-tmp")), format!("new {x}")).unwrap();
        }
        let renames: Vec<_> = x.iter().map(|x| (p(&format!("A_P.{x}")), p(&format!("B_P.{x}")))).chain(x.iter().map(|x| (p(&format!("A_P.{x}.repakxtra-tmp")), p(&format!("A_P.{x}"))))).collect();
        begin_in(&j, &Plan { renames: renames.clone(), ..Default::default() }).unwrap().keep();
        renames.iter().take(4).for_each(|(from, to)| std::fs::rename(from, to).unwrap());
        std::fs::write(p("B_P.ucas"), "copied over it by hand").unwrap();
        let (said, _) = recover_in(&j, d.path());
        assert!(said.len() == 1 && said[0].contains("A_P.ucas") && said[0].ends_with("The new version is in place."), "{said:?}");
        assert!(x.iter().all(|x| has(&mods, &format!("A_P.{x}")) == format!("new {x}")));
    }

    #[test]
    fn a_copy_of_an_original_that_never_left_goes() {
        let d = tempfile::tempdir().unwrap();
        let j = d.path().join("journal");
        let (mods, _, dir) = cut(d.path(), &j, &[]);
        // a copy to another drive, cut short before the original went
        std::fs::copy(dir.join("A_P.utoc"), mods.join("A_P.utoc")).unwrap();
        // and a record, written before its file moved
        crate::xtra_trash::put_back(&dir, &mods.join("A_P.ucas")).unwrap();
        std::fs::write(dir.join("A_P.ucas.from"), mods.join("A_P.ucas").to_string_lossy().as_bytes()).unwrap();
        let (said, _) = recover_in(&j, d.path());
        assert!(said.is_empty() && !dir.exists(), "{said:?}");
        assert!(["utoc", "ucas", "pak"].iter().all(|x| has(&mods, &format!("A_P.{x}")) == format!("old {x}")));
    }

    #[test]
    fn an_undo_that_came_half_way_is_not_taken_for_an_update_that_did() {
        let d = tempfile::tempdir().unwrap();
        let j = d.path().join("journal");
        let (mods, staged, dir) = cut(d.path(), &j, &["ucas"]);
        let kept = the_aside(&j);
        // the run undid all but the new .ucas, dropped its staging folder, and the mod was turned off afterwards
        ["utoc", "pak"].iter().for_each(|x| crate::xtra_trash::put_back(&dir, &mods.join(format!("A_P.{x}"))).unwrap());
        std::fs::remove_dir_all(&staged).unwrap();
        std::fs::rename(mods.join("A_P.pak"), mods.join("A_P.bak_repak")).unwrap();
        recover_in(&j, d.path());
        assert_eq!((has(&mods, "A_P.bak_repak"), has(&mods, "A_P.utoc"), has(&mods, "A_P.ucas")), ("old pak".into(), "old utoc".into(), "old ucas".into()));
        let _ = std::fs::remove_dir_all(kept);
    }

    #[cfg(windows)]
    #[test]
    fn an_update_kept_aside_stays_one_deletion_over_two_tries() {
        let d = tempfile::tempdir().unwrap();
        let j = d.path().join("journal");
        let (mods, staged, dir) = cut(d.path(), &j, &[]);
        let kept = the_aside(&j);
        std::fs::remove_file(dir.join("A_P.ucas")).unwrap();
        let held = std::os::windows::fs::OpenOptionsExt::share_mode(std::fs::OpenOptions::new().read(true), 1).open(staged.join("A_P.ucas")).unwrap();
        let (said, waits) = recover_in(&j, d.path());
        assert!(said.len() == 1 && waits && needed_in(&j).unwrap().contains(&*kept.file_name().unwrap().to_string_lossy()), "{said:?}");
        drop(held);
        let entry = kept;
        std::fs::write(entry.join("A_P.ucas.from"), "cut short").unwrap(); // between the record and the file
        std::fs::copy(entry.join("A_P.utoc"), staged.join("A_P.utoc")).unwrap(); // or between the copy and the original's removal
        let (said, waits) = recover_in(&j, d.path());
        assert!(said.len() == 1 && said[0].ends_with("The new version is in Settings > Recently deleted.") && !waits, "{said:?}");
        for x in ["utoc", "ucas", "pak"] {
            assert_eq!((has(&entry, &format!("A_P.{x}")), PathBuf::from(has(&entry, &format!("A_P.{x}.from")))), (format!("new {x}"), mods.join(format!("A_P.{x}"))));
        }
        std::fs::remove_dir_all(&entry).unwrap();
    }

    #[test]
    fn an_entry_the_data_move_has_in_parts_goes_back_whole() {
        let d = tempfile::tempdir().unwrap();
        let (j, mods) = (d.path().join("journal"), d.path().join("mods"));
        std::fs::create_dir_all(&mods).unwrap();
        let name = format!("split-{}", uuid::Uuid::new_v4());
        let (old, new) = (d.path().join("trash").join(&name), crate::xtra_trash::trash_dir().join(&name));
        let files = [mods.join("A_P.pak"), mods.join("A_P.ucas")];
        for (f, dir) in files.iter().zip([&new, &old]) {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(f, "x").unwrap();
            crate::xtra_trash::discard(dir, f).unwrap();
        }
        begin_in(&j, &Plan { trash: Some(old.clone()), trashed: files.to_vec(), ..Default::default() }).unwrap().keep();
        assert_eq!(recover_in(&j, d.path()), (vec![], false));
        assert!(files.iter().all(|f| f.exists()) && !old.exists() && !new.exists());
    }

    #[cfg(windows)]
    #[test]
    fn a_plan_waits_for_a_folder_that_is_out_of_reach() {
        let d = tempfile::tempdir().unwrap();
        let (j, drive, mods) = (d.path().join("journal"), d.path().join("drive"), d.path().join("mods"));
        std::fs::create_dir_all(drive.join("sub")).unwrap();
        let made = crate::hidden_command("cmd").args(["/C", "mklink", "/J"]).arg(&mods).arg(&drive).output().unwrap();
        assert!(made.status.success(), "mklink /J failed");
        let (a, b) = (mods.join("sub").join("A_P.pak"), mods.join("sub").join("B_P.pak"));
        std::fs::write(&a, "a").unwrap();
        begin_in(&j, &Plan { renames: vec![(a.clone(), b.clone())], ..Default::default() }).unwrap().keep();
        std::fs::rename(&a, &b).unwrap();
        std::fs::rename(&drive, d.path().join("unplugged")).unwrap();
        let (said, waits) = recover_in(&j, d.path());
        assert!(said.len() == 1 && !waits, "the start sweep does not wait for it: {said:?}");
        std::fs::rename(d.path().join("unplugged"), &drive).unwrap();
        assert_eq!(recover_in(&j, d.path()), (vec![], false));
        assert_eq!((std::fs::read_to_string(&a).unwrap().as_str(), std::fs::read_dir(&j).unwrap().count()), ("a", 0));
        assert!(!reachable(Path::new(r"Q:\no such drive\A_P.pak")) || Path::new(r"Q:\").exists());
    }

    #[test]
    fn recovery_never_lands_on_a_name_another_program_filled_and_keeps_its_record() {
        // another program took the original's name after the check: that file stays, the original keeps its new name, and the plan stays to say so
        let d = tempfile::tempdir().unwrap();
        let (j, mods) = (d.path().join("journal"), d.path().join("mods"));
        std::fs::create_dir_all(&mods).unwrap();
        let (orig, broken, tmp) = (mods.join("A.utoc"), mods.join("A_BROKEN.utoc"), mods.join("A.utoc.repakxtra-tmp"));
        std::fs::write(&orig, b"original").unwrap();
        std::fs::write(&tmp, b"update").unwrap();
        let plan = Plan { trash: None, trashed: vec![], renames: vec![(orig.clone(), broken.clone()), (tmp.clone(), orig.clone())], ..Default::default() };
        std::mem::forget(begin_in(&j, &plan).unwrap());
        std::fs::rename(&orig, &broken).unwrap();
        std::fs::rename(&tmp, &orig).unwrap();
        let _race = crate::xtra_bundle::tests::Race::on(vec![(orig.clone(), "came later")]);
        let (said, _) = recover_in(&j, d.path());
        assert!(!said.is_empty(), "said");
        assert_eq!(std::fs::read(&orig).unwrap(), b"came later", "never replaced");
        assert_eq!(std::fs::read(&broken).unwrap(), b"original", "the original keeps the name it had");
        assert_eq!(std::fs::read_dir(&j).unwrap().filter(|e| e.as_ref().unwrap().path().is_file()).count(), 1, "the plan is kept for the next start");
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
        assert!(recover_in(&j, d.path()).0.is_empty());
        assert_eq!(std::fs::read(&orig).unwrap(), b"original", "the original is back under its name");
        assert_eq!(std::fs::read(&tmp).unwrap(), b"update", "the update back to its temporary name (swept later)");
        assert_eq!(std::fs::read(&old_other).unwrap(), b"older broken copy", "the replaced file is back");
        assert!(!broken.exists() && std::fs::read_dir(&j).unwrap().count() == 0);
        // a swap that undid itself before the cut (temp files deleted, original back) moves nothing, even when size and time match
        std::fs::write(&orig, b"original").unwrap();
        let t = std::fs::metadata(&orig).unwrap().modified().unwrap();
        std::fs::write(&tmp, b"updated!").unwrap();
        std::fs::File::options().write(true).open(&tmp).unwrap().set_modified(t).unwrap();
        std::mem::forget(begin_in(&j, &plan).unwrap());
        std::fs::remove_file(&tmp).unwrap();
        assert!(recover_in(&j, d.path()).0.is_empty());
        assert_eq!(std::fs::read(&orig).unwrap(), b"original", "a restored original is not taken for the update");
        assert!(!tmp.exists());
        std::fs::write(&tmp, b"update").unwrap();
        // cut short before anything moved: nothing changes
        std::mem::forget(begin_in(&j, &plan).unwrap());
        assert!(recover_in(&j, d.path()).0.is_empty());
        assert_eq!(std::fs::read(&orig).unwrap(), b"original");
        assert_eq!(std::fs::read(&tmp).unwrap(), b"update");
        // a file that cannot go back yet (in use): the plan stays, and the next start puts it back
        let (gone, aside) = (d.path().join("gone"), mods.join("B_BROKEN.utoc"));
        std::fs::create_dir_all(&gone).unwrap();
        std::fs::write(gone.join("B.utoc"), b"b").unwrap();
        let plan = Plan { renames: vec![(gone.join("B.utoc"), aside.clone())], ..Default::default() };
        std::mem::forget(begin_in(&j, &plan).unwrap());
        std::fs::rename(gone.join("B.utoc"), &aside).unwrap();
        std::fs::remove_dir(&gone).unwrap();
        #[cfg(windows)]
        {
            let held = std::os::windows::fs::OpenOptionsExt::share_mode(std::fs::OpenOptions::new().read(true), 0).open(&aside).unwrap();
            assert_eq!(recover_in(&j, d.path()).0.len(), 1);
            assert_eq!(std::fs::read_dir(&j).unwrap().count(), 1, "kept for the next start");
            drop(held);
        }
        assert!(recover_in(&j, d.path()).0.is_empty());
        assert_eq!(std::fs::read(gone.join("B.utoc")).unwrap(), b"b");
        assert_eq!(std::fs::read_dir(&j).unwrap().count(), 0);
    }
}
