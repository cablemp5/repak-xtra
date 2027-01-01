//! repakxtra: one place knows a mod's files and moves them as a set; companion names replace only the last suffix
//! so Skin.v2_9999999_P.pak finds its own .ucas; a set move never replaces a file and puts all back if one rename fails

use std::fs;
use std::path::{Path, PathBuf};

/// suffixes a mod file can carry, longest first so .pak.bak_repak wins over .bak_repak; the order a mod's main file is looked for in, from the end
const SUFFIXES: [&str; 6] = [".pak_disabled", ".pak.bak_repak", ".bak_repak", ".pak", ".utoc", ".ucas"];

/// "Skin.v2_9999999_P.pak" -> "Skin.v2_9999999_P" (also the off and container names, any case). Earlier dots stay.
pub fn stem(file_name: &str) -> &str {
    let lower = file_name.to_ascii_lowercase();
    SUFFIXES
        .iter()
        .find(|s| lower.ends_with(*s))
        .map_or(file_name, |s| &file_name[..file_name.len() - s.len()])
}

/// a mod named X.pak is off as X.pak.pak.bak_repak, because X.pak.bak_repak is the off copy of mod X
pub fn companion(pak: &Path, ext: &str) -> PathBuf {
    let stem = stem(pak.file_name().and_then(|n| n.to_str()).unwrap_or_default());
    let ext = if ext == "bak_repak" && stem.to_ascii_lowercase().ends_with(".pak") { "pak.bak_repak" } else { ext };
    pak.with_file_name(format!("{stem}.{ext}"))
}

/// A mod file's name without its whole ending, as its .utoc and .ucas carry it.
pub fn stem_of(file: &Path) -> String {
    stem(&file.file_name().unwrap_or_default().to_string_lossy()).to_string()
}

/// The mod a file belongs to: its path without its whole ending, the same on and off.
pub fn base(file: &Path) -> PathBuf {
    file.with_file_name(stem_of(file))
}

/// X.pak.bak_repak is mod X's off copy, unless X.pak.utoc sits beside it (an older tool's off name); None when two containers make it unclear
pub(crate) fn owner(file: &Path) -> Option<PathBuf> {
    let name = file.file_name()?.to_string_lossy().to_string();
    if name.to_ascii_lowercase().ends_with(".pak.bak_repak") {
        let s = stem(&name);
        let legacy = file.with_file_name(format!("{s}.pak.utoc"));
        let own = file.with_file_name(format!("{s}.utoc"));
        return match (crate::xtra_look::is_file(&legacy), crate::xtra_look::is_file(&own)) {
            (true, true) => None,
            (true, false) => Some(file.with_file_name(format!("{s}.pak"))),
            _ => Some(file.with_file_name(s)),
        };
    }
    Some(base(file))
}

/// The names a mod with this base can have files under (any of the six endings), whether or not they exist.
fn bundle_names(base: &Path) -> Vec<PathBuf> {
    let b = base.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let mut all: Vec<PathBuf> = ["pak", "bak_repak", "pak.bak_repak", "pak_disabled", "utoc", "ucas"].iter().map(|x| base.with_file_name(format!("{b}.{x}"))).collect();
    all.dedup();
    all
}

/// The files of the mod with this base that exist, by `owner`: never a file of another mod under one of its names.
pub(crate) fn bundle_files(base: &Path) -> Vec<PathBuf> {
    bundle_names(base).into_iter().filter(|p| crate::xtra_look::exists(p) && owner(p).is_some_and(|o| same_name(&o, base))).collect()
}

/// Files under the names of the mod with this base that are another mod's, or whose mod cannot be told.
pub(crate) fn foreign_files(base: &Path) -> Vec<PathBuf> {
    bundle_names(base).into_iter().filter(|p| crate::xtra_look::exists(p) && !owner(p).is_some_and(|o| same_name(&o, base))).collect()
}

/// The names the mod's main file can have, the on one first, then this app's off one, whether or not they exist.
pub fn mains(file: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = SUFFIXES.iter().rev().map(|s| companion(file, &s[1..])).filter(|p| is_main(p)).collect();
    all.dedup(); // both off names of X.pak.pak are one
    all
}

/// the other name of a mod's main file for a switch: .pak from any off name, .bak_repak from a .pak
pub fn flipped(main: &Path) -> PathBuf {
    let on = companion(main, "pak");
    if main.extension().is_some_and(|x| x == "pak") {
        return companion(main, "bak_repak");
    }
    // X.pak.pak from an older tool's off: its container sits beside it and no other file has its name
    let own = main.with_extension("pak");
    let its = own != on && !mains(&own).iter().any(|p| p.exists()) && companion(&own, "utoc").exists()
        && (!companion(main, "utoc").exists() || on.exists() || (!other_mains(main).is_empty() && existing_companions(&own).len() == 2));
    if its { own } else { on }
}

/// The mod's main files beside `main` under its other on and off names: copies that share its .utoc and .ucas.
pub fn other_mains(main: &Path) -> Vec<PathBuf> {
    mains(main).into_iter().filter(|p| !same_name(p, main) && p.is_file()).collect()
}

/// The .utoc and .ucas next to `pak` that exist.
pub fn existing_companions(pak: &Path) -> Vec<PathBuf> {
    ["utoc", "ucas"].iter().map(|e| companion(pak, e)).filter(|p| p.is_file()).collect()
}

/// the endings of a mod's container files, with the off forms an older tool left
pub(crate) const PARTS: [&str; 6] = ["utoc", "ucas", "utoc.bak_repak", "ucas.bak_repak", "utoc.pak_disabled", "ucas.pak_disabled"];

/// A container file, on or in an off form, which can end like a main file.
pub(crate) fn is_part(p: &Path) -> bool {
    let n = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    PARTS.iter().any(|x| n.strip_suffix(x).is_some_and(|s| s.ends_with('.')))
}

/// Whether the game mounts the mod by this file: its main one, and no container in an off form, which can end like one.
pub(crate) fn mounts(p: &Path) -> bool {
    is_main(p) && !is_part(p)
}

/// `base`, also of a container in an off form: one path for every file of a mod.
pub(crate) fn mod_base(p: &Path) -> PathBuf {
    let b = base(p);
    if is_part(p) && is_main(p) { base(&b) } else { b }
}

/// The name the main file of a file's mod has while it is on.
pub(crate) fn main_of(p: &Path) -> PathBuf {
    let mut name = mod_base(p).into_os_string();
    name.push(".pak");
    name.into()
}

/// Every file of the mod at `main` that gets another name when the mod goes to `to`, the main file last.
pub(crate) fn set_moves(main: &Path, to: &Path) -> Vec<(PathBuf, PathBuf)> {
    let parts = PARTS.iter().map(|x| (companion(main, x), companion(to, x))).filter(|(from, to)| from.exists() && from != to);
    parts.chain([(main.to_path_buf(), to.to_path_buf())]).collect()
}

/// Refuses a move of `main` to `to` whose names are too long, or that would take a container another copy of the mod in its folder needs too.
pub(crate) fn can_move(main: &Path, to: &Path) -> Result<(), String> {
    const LONGEST: usize = 255;
    let len = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().encode_utf16().count();
    let moves = set_moves(main, to);
    // its off name too, or it could never be switched off. A name that does not grow was already lived with
    let off = is_main(to).then(|| (companion(main, "bak_repak"), companion(to, "bak_repak")));
    let longest = moves.iter().chain(&off).filter(|(from, to)| len(to) > len(from)).map(|m| len(&m.1)).max().unwrap_or(0);
    if longest > LONGEST {
        let over = longest - LONGEST;
        return Err(format!("That name is too long for Windows. Make it at least {over} character{} shorter. Nothing was changed.", if over == 1 { "" } else { "s" }));
    }
    if mounts(main) && !owner(main).is_some_and(|o| same_name(&o, &base(main))) {
        return Err("An older tool switched this mod off, so its files do not share one name. Switch it on first, then try again. Nothing was changed.".into());
    }
    let leaves = moves.iter().any(|(from, to)| is_part(from) && !same_name(from, to));
    if leaves && is_main(main) && !other_mains(main).is_empty() {
        return Err("Another copy of this mod uses the same .utoc and .ucas files, so this one cannot be renamed or moved on its own. Delete the copy you do not need first. Nothing was changed.".into());
    }
    Ok(())
}

/// custom/typedName.tsx shows the same sentence at the field.
const BAD_NAME: &str = "Use a name without < > : \" / \\ | ? *, with no dot or space at the end, and not one Windows keeps for itself, such as CON.";

/// Whether a typed mod name is one Windows can hold and stays a plain name: never a path, and none of its own names.
pub(crate) fn typed_name(name: &str) -> Result<(), String> {
    if name.contains(['/', '\\']) || !crate::xtra_extract::safe_entry(name) {
        return Err(BAD_NAME.into());
    }
    Ok(())
}

/// `typed_name` for a folder under the mods folder, each part of "Hero/Skins" on its own.
pub(crate) fn typed_folder(folder: &str) -> Result<(), String> {
    folder.strip_suffix(['/', '\\']).unwrap_or(folder).split(['/', '\\']).try_for_each(typed_name)
}

/// Whether this is a mod's main file, which the game mounts it by (on, or the name it gets while off).
pub(crate) fn is_main(p: &Path) -> bool {
    let n = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    [".pak", ".bak_repak", ".pak_disabled"].iter().any(|x| n.ends_with(x))
}

/// Two paths name the same file on Windows (case and trailing dots or spaces do not count).
pub(crate) fn same_name(a: &Path, b: &Path) -> bool {
    // both slashes: a subfolder id ("Sub/Deep") joined to a path names the same file
    let norm = |p: &Path| p.to_string_lossy().replace('/', "\\").trim_end_matches(['.', ' ']).to_lowercase();
    norm(a) == norm(b)
}

/// renames without replacing, even when another program took the name after a check; every racing rename goes through this
pub(crate) fn move_new(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(test)]
    RACE.with(|r| if let Some(f) = &*r.borrow() { f(to) });
    #[cfg(not(windows))]
    {
        if to.exists() {
            return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, format!("{} already exists", to.display())));
        }
        fs::rename(from, to)
    }
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
        }
        let (a, b) = (wide(from), wide(to));
        // SAFETY: two NUL-terminated wide strings that live across the call; flags 0 never replaces
        if unsafe { MoveFileExW(a.as_ptr(), b.as_ptr(), 0) } != 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
    }
}

/// a Windows call path, NUL-terminated and in verbatim form: the plain form stops at 260 characters
#[cfg(windows)]
fn wide(p: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    let long = p.as_os_str().len() >= 248 && p.is_absolute();
    let p = if long { p.parent().and_then(|d| fs::canonicalize(d).ok()).zip(p.file_name()).map_or_else(|| p.to_path_buf(), |(d, n)| d.join(n)) } else { p.to_path_buf() };
    p.as_os_str().encode_wide().chain(Some(0)).collect()
}

/// copy that never replaces, via CopyFileEx: keeps streams, attributes and times, and is fast on large files
pub(crate) fn copy_new(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(test)]
    RACE.with(|r| if let Some(f) = &*r.borrow() { f(to) });
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn CopyFileExW(existing: *const u16, new: *const u16, progress: *const std::ffi::c_void, data: *const std::ffi::c_void, cancel: *const i32, flags: u32) -> i32;
        }
        const COPY_FILE_FAIL_IF_EXISTS: u32 = 0x1;
        let (a, b) = (wide(from), wide(to));
        // SAFETY: two NUL-terminated wide strings that live across the call, and no progress routine, data, or cancel flag
        if unsafe { CopyFileExW(a.as_ptr(), b.as_ptr(), std::ptr::null(), std::ptr::null(), std::ptr::null(), COPY_FILE_FAIL_IF_EXISTS) } != 0 {
            return Ok(());
        }
        // CopyFileEx removes only a destination it made; a file already at the target is never ours to remove
        Err(std::io::Error::last_os_error())
    }
    #[cfg(not(windows))]
    {
        copy_new_portable(from, to)
    }
}

/// `copy_new` without CopyFileEx: a new file, 1 MiB at a time, times and read-only mark kept.
#[cfg(not(windows))]
fn copy_new_portable(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut src = std::io::BufReader::with_capacity(1 << 20, fs::File::open(from)?);
    let mut out = fs::OpenOptions::new().write(true).create_new(true).open(to)?;
    let done = std::io::copy(&mut src, &mut out).and_then(|_| {
        let m = src.get_ref().metadata()?;
        out.set_times(fs::FileTimes::new().set_modified(m.modified()?).set_accessed(m.accessed()?))?;
        drop(out);
        fs::set_permissions(to, m.permissions())
    });
    if done.is_err() {
        let _ = fs::remove_file(to); // this one made it
    }
    done
}

// test only: runs before each move_new so a test can fill that name the way another program would
#[cfg(test)]
thread_local! {
    pub(crate) static RACE: std::cell::RefCell<Option<Box<dyn Fn(&Path)>>> = std::cell::RefCell::new(None);
}

/// renames every pair or none, also when the app closes in between: a set is noted first (xtra_journal.rs)
pub fn move_all(moves: &[(PathBuf, PathBuf)]) -> Result<(), String> {
    let plan = if moves.len() > 1 { Some(crate::xtra_journal::begin(&crate::xtra_journal::Plan { renames: moves.to_vec(), ..Default::default() })?) } else { None };
    move_all_stamped(moves).map(|_| ()).map_err(|(e, stuck)| {
        if let Some(plan) = plan.as_ref().filter(|_| !stuck.is_empty()) {
            plan.keep();
        }
        e
    })
}

pub(crate) const NOT_PUT_BACK: &str = "These files could not be put back";
type Moved<'a> = (&'a (PathBuf, PathBuf), Option<crate::xtra_copy::FileStamp>);
type Stuck<'a> = Vec<&'a (PathBuf, PathBuf)>;

/// Gives the moves it could not undo. A different file may have taken either place since.
fn undo<'a>(done: &[Moved<'a>]) -> Stuck<'a> {
    done.iter().rev().filter(|(m, landed)| landed.is_none() || crate::xtra_copy::stamp(&m.1) != *landed || move_new(&m.1, &m.0).is_err()).map(|(m, _)| *m).collect()
}

fn not_put_back(stuck: &Stuck<'_>) -> String {
    let all: Vec<String> = stuck.iter().map(|(from, to)| format!("{} (should be {})", to.display(), from.display())).collect();
    format!("{NOT_PUT_BACK}: {}", all.join(", "))
}

fn move_all_stamped(moves: &[(PathBuf, PathBuf)]) -> Result<Vec<Moved<'_>>, (String, Stuck<'_>)> {
    for (from, to) in moves {
        if !from.exists() {
            return Err((format!("{} is missing", from.display()), vec![]));
        }
        if to.exists() && !same_name(from, to) {
            return Err((format!("{} already exists", to.display()), vec![]));
        }
    }
    crate::xtra_lock::moves(moves, &[]).map_err(|e| (e, vec![]))?; // the last thing before the first rename
    let mut done = Vec::new();
    // a .pak after its .utoc and .ucas: the game mounts a container by it
    let mut order: Vec<&(PathBuf, PathBuf)> = moves.iter().collect();
    order.sort_by_key(|m| mounts(&m.1));
    for pair in order {
        if let Err(e) = move_new(&pair.0, &pair.1) {
            let stuck = undo(&done);
            // all back, and the file was in use: a refusal, tagged by who holds it, as the lock's own
            let held = crate::xtra_ops::io(&e).filter(|_| stuck.is_empty());
            let mut msg = held.unwrap_or_else(|| format!("Could not rename {}: {}", pair.0.display(), e));
            if !stuck.is_empty() {
                msg.push_str(&format!(". {}", not_put_back(&stuck)));
            }
            return Err((msg, stuck));
        }
        done.push((pair, crate::xtra_copy::stamp(&pair.1)));
    }
    Ok(done)
}

/// puts each new file in place as one step; files already at a target go to Recently deleted first (its trash id is returned), and all come back if one fails
pub fn replace_all(moves: &[(PathBuf, PathBuf)]) -> Result<Option<String>, String> {
    replace_all_retiring(moves, &[])
}

/// replace_all also moves retire (other files of the replaced mod) to the same Recently deleted entry
pub fn replace_all_retiring(moves: &[(PathBuf, PathBuf)], retire: &[PathBuf]) -> Result<Option<String>, String> {
    // checked on disk: Windows may hold another mod's file under that spelling. One that only changes case is the moved file itself
    let mut old: Vec<&PathBuf> = Vec::new();
    for p in retire.iter().chain(moves.iter().filter(|(f, d)| !same_name(f, d)).map(|(_, d)| d)) {
        if p.exists() && !old.iter().any(|o| same_name(o, p)) {
            old.push(p);
        }
    }
    if old.is_empty() {
        return move_all(moves).map(|_| None);
    }
    // the whole set, before a deletion is reserved. Asked again before the old files go and before the new ones come in
    crate::xtra_lock::moves(moves, retire)?;
    replace_with(moves, &old, &crate::xtra_trash::reserve(None)?)
}

fn replace_with(moves: &[(PathBuf, PathBuf)], old: &[&PathBuf], dir: &Path) -> Result<Option<String>, String> {
    replace_checked(moves, old, dir, &|| Ok(()))
}

/// replace_all over the `owned` files, with `verify` asked last, right before they go
pub fn replace_verified(moves: &[(PathBuf, PathBuf)], owned: &[PathBuf], verify: &dyn Fn() -> Result<(), String>) -> Result<Option<String>, String> {
    crate::xtra_lock::moves(moves, owned)?;
    let old: Vec<&PathBuf> = owned.iter().collect();
    replace_checked(moves, &old, &crate::xtra_trash::reserve(None)?, verify)
}

fn replace_checked(moves: &[(PathBuf, PathBuf)], old: &[&PathBuf], dir: &Path, verify: &dyn Fn() -> Result<(), String>) -> Result<Option<String>, String> {
    // the files that stay in Recently deleted, all of a mod that has a file of the new one stuck in its place among them
    let put_back = |new: &Stuck<'_>| {
        let stuck = crate::xtra_trash::put_set_back(dir, old, &new.iter().map(|m| &m.1).collect::<Vec<_>>());
        crate::xtra_trash::release_if_empty(dir);
        stuck
    };
    let galacta = match crate::xtra_galacta::prepare_batch_replacement(moves, old) {
        Ok(g) => g,
        Err(e) => {
            crate::xtra_trash::release_if_empty(dir);
            return Err(e);
        }
    };
    // noted first, so a crash in between puts every file back at the next start (xtra_journal.rs)
    let plan = crate::xtra_journal::begin(&crate::xtra_journal::Plan { trash: Some(dir.to_path_buf()), trashed: old.iter().map(|p| p.to_path_buf()).collect(), renames: moves.to_vec(), ..Default::default() })?;
    if let Err(e) = verify() {
        crate::xtra_trash::release_if_empty(dir);
        return Err(e);
    }
    if let Err((d, e)) = crate::xtra_trash::discard_all(dir, &old.iter().map(|p| p.as_path()).collect::<Vec<_>>()) {
        if e.to_string().contains("Still in Recently deleted") {
            plan.keep();
        }
        let said = if crate::xtra_ops::tagged(&e.to_string()) { Some(e.to_string()) } else { crate::xtra_ops::io(&e) };
        return Err(said.unwrap_or_else(|| format!("Could not move the old {} aside: {}", d.display(), e)));
    }
    // the replaced names are free now, so move_all sees new mods: asked for them as the mods they were
    let was: Vec<&Path> = moves.iter().map(|m| m.1.as_path()).chain(old.iter().map(|p| p.as_path())).collect();
    let landed = match crate::xtra_lock::change(&was).map_err(|e| (e, vec![])).and_then(|()| move_all_stamped(moves)) {
        Ok(landed) => landed,
        Err((e, new_stuck)) => {
            let stuck = put_back(&new_stuck);
            if !stuck.is_empty() || !new_stuck.is_empty() {
                plan.keep();
            }
            return Err(crate::xtra_lock::stayed(e, "Still in Settings > Recently deleted", &stuck));
        }
    };
    if let Err(e) = galacta.commit() {
        let new_stuck = undo(&landed);
        let stuck = put_back(&new_stuck);
        if !new_stuck.is_empty() || !stuck.is_empty() {
            plan.keep();
        }
        let mut message = crate::xtra_lock::stayed(e, "Still in Settings > Recently deleted", &stuck);
        if !new_stuck.is_empty() {
            message.push_str(&format!(" {}.", not_put_back(&new_stuck)));
        }
        return Err(message);
    }
    Ok(dir.file_name().map(|n| n.to_string_lossy().to_string()))
}

/// a private folder on the same drive, so moving files in is a rename; the dot name lets a closed run's leftovers be swept
pub fn staging_dir(parent: &Path, tag: &str) -> Result<PathBuf, String> {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let dir = parent.join(format!(".repakxtra-{}-{}-{}", tag, std::process::id(), t));
    fs::create_dir(&dir).map_err(|e| format!("Could not create {}: {}", dir.display(), e))?;
    Ok(dir)
}

/// For WalkDir::filter_entry over the mods folder: skips staging folders, so a half-built install never lists as a mod.
pub fn not_staging(e: &walkdir::DirEntry) -> bool {
    !(e.file_type().is_dir() && e.file_name().to_string_lossy().starts_with(".repakxtra-"))
}

/// the Library walk: another app's built-ins list as mods; folders inside the built-ins folder hold backups, so they are skipped
pub fn library_walk(e: &walkdir::DirEntry) -> bool {
    let builtin_subfolder = e.file_type().is_dir() && crate::xtra_builtins::in_folder(e.path());
    !builtin_subfolder && (not_staging(e) || (e.file_type().is_dir() && e.file_name() == crate::xtra_builtins::FOLDER))
}

/// a work file one of the app's writes leaves when cut short; never a mod's or a player's own name
fn is_leftover(name: &str) -> bool {
    [".repakxtra-tmp", ".repakxtra-restoring", ".pak.part"].iter().any(|s| name.ends_with(s))
        || (name.starts_with(crate::xtra_setup::GALACTA_STEM) && name.ends_with(".part"))
}
// what an older version's rename left when it was cut short: a replaced mod's files, and a file between two names
const REPLACED: &str = ".repakx_replaced";
const RENAMING: &str = ".repakx_rename_tmp_";

/// a set an older replace put aside goes back when its place is free, else all of it goes to Recently deleted: it can be the only copy
fn settle_replaced(files: Vec<(PathBuf, PathBuf)>) {
    let mut sets: std::collections::BTreeMap<String, Vec<(PathBuf, PathBuf)>> = Default::default();
    for f in files {
        sets.entry(mod_base(&f.1).to_string_lossy().to_lowercase()).or_default().push(f);
    }
    for mut set in sets.into_values() {
        // a file whose place is taken goes last, so what a sweep cut short leaves still shows that the place is another mod's
        set.sort_by_key(|(_, home)| (home.exists(), mounts(home)));
        let replaced = !set.iter().any(|(_, home)| mounts(home)) && mains(&main_of(&set[0].1)).iter().any(|m| m.exists());
        let trash = if replaced || set.iter().any(|(_, home)| home.exists()) {
            match crate::xtra_trash::reserve(None) {
                Ok(dir) => Some(dir),
                Err(e) => { log::warn!("A replaced mod stays aside: {e}"); continue }
            }
        } else { None };
        let _busy = trash.as_deref().map(crate::xtra_trash::busy);
        for (i, (at, home)) in set.iter().enumerate() {
            let done = match &trash {
                Some(dir) => crate::xtra_trash::discard_as(dir, at, home),
                None => move_new(at, home),
            };
            if let Err(e) = done {
                log::warn!("{} stays aside: {e}", at.display());
                // home, the rest follows at the next start, its main file last. Recently deleted gets a set whole or not at all
                if let Some(dir) = &trash {
                    for (at, _) in &set[..i] {
                        if let Err(e) = crate::xtra_trash::put_back(dir, at) { log::warn!("{} stays in Recently deleted: {e}", at.display()) }
                    }
                }
                break;
            }
        }
        if let Some(dir) = trash { crate::xtra_trash::release_if_empty(&dir) }
    }
}

/// a file an older rename left between two names gets the name of the one mod in its folder that misses it
fn settle_renaming(file: &Path) {
    use std::io::{Read, Seek, SeekFrom};
    let read = |from: SeekFrom| -> std::io::Result<Vec<u8>> {
        let (mut f, mut b) = (fs::File::open(file)?, Vec::new());
        f.seek(from)?;
        f.take(512).read_to_end(&mut b)?;
        Ok(b)
    };
    let size = fs::metadata(file).map_or(0, |m| m.len());
    let (Ok(head), Ok(tail)) = (read(SeekFrom::Start(0)), read(SeekFrom::Start(size.saturating_sub(512)))) else { return };
    // a container's index by its first bytes, a .pak by the mark in its last ones
    let ext = if head.starts_with(b"-==--==--==--==-") { "utoc" } else if tail.windows(4).any(|w| w == 0x5A6F12E1u32.to_le_bytes()) { "pak" } else { "ucas" };
    let mut mods: std::collections::BTreeMap<String, (PathBuf, [bool; 3])> = Default::default();
    for p in fs::read_dir(file.parent().unwrap_or(Path::new(""))).into_iter().flatten().flatten().map(|e| e.path()) {
        let kind = match p.extension().and_then(|x| x.to_str()).map(str::to_lowercase).as_deref() {
            Some("utoc") => 0,
            Some("ucas") => 1,
            _ if mounts(&p) => 2,
            _ => continue,
        };
        mods.entry(base(&p).to_string_lossy().to_lowercase()).or_insert_with(|| (p, [false; 3])).1[kind] = true;
    }
    let misses = |has: &[bool; 3]| match ext { "utoc" => !has[0] && has[1], "ucas" => !has[1] && has[0], _ => !has[2] };
    let mut one = mods.values().filter(|(_, has)| misses(has));
    // off, since nothing says whether it was on
    let end = if ext == "pak" { "bak_repak" } else { ext };
    let to = match (one.next(), one.next()) {
        (Some((p, _)), None) => companion(p, end),
        _ if ext == "pak" => {
            let dir = file.parent().unwrap_or(Path::new(""));
            dir.join(format!("{}.bak_repak", crate::install_mod::install_mod_logic::free_name(dir, "Recovered mod_9999999_P")))
        }
        _ => {
            crate::ui_log::warn("Mods", format!("A rename was cut short in an older version. This file belongs to a mod in its folder, and which one is not known: {}", file.display()));
            return;
        }
    };
    match move_new(file, &to) {
        Ok(()) => crate::ui_log::warn("Mods", format!("A rename was cut short in an older version. The file it left is {} again{}.", to.display(), if ext == "pak" { ", switched off" } else { "" })),
        Err(e) => log::warn!("{} keeps its passing name: {e}", file.display()),
    }
}

/// repakxtra: removes staging folders (one level deep) and work files a closed run left, only those last changed before this run started
/// what an older version's rename left is a mod's file, never removed (settle_replaced, settle_renaming)
pub fn sweep_staging(mods: &Path, before: std::time::SystemTime) {
    let is_staging = |n: &str| ["installing", "incoming", "encrypt"].iter().any(|t| n.starts_with(&format!(".repakxtra-{}-", t)));
    let mut dirs = vec![mods.to_path_buf()];
    while let Some(d) = dirs.pop() {
        let (mut replaced, mut renaming) = (Vec::new(), Vec::new());
        for e in fs::read_dir(&d).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let Ok(meta) = fs::symlink_metadata(e.path()) else { continue };
            if meta.is_file() && meta.modified().is_ok_and(|t| t < before) {
                if let Some(home) = name.strip_suffix(REPLACED) {
                    replaced.push((e.path(), e.path().with_file_name(home)));
                } else if name.starts_with(RENAMING) {
                    renaming.push(e.path());
                } else if is_leftover(&name) {
                    let _ = fs::remove_file(e.path());
                }
                continue;
            }
            if !meta.is_dir() || meta.file_type().is_symlink() { continue; }
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if meta.file_attributes() & 0x400 != 0 { continue; } // no junction traversal
            }
            if is_staging(&name) && meta.modified().is_ok_and(|t| t < before) {
                let _ = fs::remove_dir_all(e.path());
            } else if !name.starts_with(".repakxtra-") {
                dirs.push(e.path());
            }
        }
        if replaced.is_empty() && renaming.is_empty() { continue }
        // never beside a restore: it could take a mod that is only half in Recently deleted, or lose one of its names to a leftover
        let _one = crate::xtra_trash::ONE_MOVE.blocking_lock();
        settle_replaced(replaced);
        renaming.iter().for_each(|f| settle_renaming(f));
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use proptest::prelude::*;

    /// fills the name just before a non-replacing move lands, as another program would after a check
    pub(crate) struct Race;
    impl Race {
        pub(crate) fn on(names: Vec<(PathBuf, &'static str)>) -> Race {
            RACE.with(|r| {
                *r.borrow_mut() = Some(Box::new(move |to: &Path| {
                    for (n, text) in &names {
                        if same_name(n, to) && !n.exists() {
                            fs::write(n, text).unwrap();
                        }
                    }
                }))
            });
            Race
        }
    }
    impl Drop for Race {
        fn drop(&mut self) {
            RACE.with(|r| *r.borrow_mut() = None);
        }
    }

    #[test]
    fn a_typed_name_never_leaves_its_folder() {
        for bad in ["..\\A", "../A", "C:A", "C:\\A", "/A", "a/b", "..", ".", "", "a<b", "a>b", "a\"b", "a|b", "a?b", "a*b", "a\nb", "Skin.", "Skin ", "CON", "nul", "com1.v2", "LPT9"] {
            assert!(typed_name(bad).is_err(), "{bad:?}");
        }
        for good in ["Skin", "!Skin.v2_9999999_P", "Skin (1)", "Ünï 名 🙂", "Console", "..Skin", "Skin's & co, [v2]"] {
            assert_eq!(typed_name(good), Ok(()), "{good:?}");
        }
        // the fields say the same sentence before anything is sent
        assert!(include_str!("custom/typedName.tsx").contains(&BAD_NAME.replace('\\', "\\\\")));
    }

    #[test]
    fn a_guarded_swap_never_trashes_a_file_that_filled_a_free_place() {
        let d = tempfile::tempdir().unwrap();
        let stage = d.path().join("stage");
        fs::create_dir_all(&stage).unwrap();
        let (a, utoc) = (d.path().join("A_P.pak"), d.path().join("A_P.utoc"));
        fs::write(&a, b"old").unwrap();
        fs::write(stage.join("A_P.pak"), b"new").unwrap();
        fs::write(stage.join("A_P.utoc"), b"new toc").unwrap();
        let moves = [(stage.join("A_P.pak"), a.clone()), (stage.join("A_P.utoc"), utoc.clone())];
        // the .utoc place was free when the plan was checked: another program fills it right at the last check
        let fill = || { if !utoc.exists() { fs::write(&utoc, b"another program's").unwrap(); } Ok(()) };
        assert!(replace_verified(&moves, &[a.clone()], &fill).is_err());
        assert_eq!(fs::read(&utoc).unwrap(), b"another program's", "never moved aside");
        assert_eq!(fs::read(&a).unwrap(), b"old", "the old version is back");
    }

    #[test]
    fn a_typed_folder_stays_in_the_mods_folder() {
        for bad in ["..", "../Outside", "Hero/../../Outside", "Hero\\..\\..\\Outside", "/Outside", "\\Outside", "C:/Outside", "C:Outside", "Hero//Skins", "", "New./Skins", "Hero/a?b", "Hero/CON"] {
            assert!(typed_folder(bad).is_err(), "{bad:?}");
        }
        for good in ["Hero", "Hero/Skins", "Hero\\New", "New/Deep", "Hero/"] {
            assert_eq!(typed_folder(good), Ok(()), "{good:?}");
        }
    }

    #[test]
    fn a_copy_keeps_what_a_windows_copy_keeps() {
        // a named stream and the file time come along, and a name already there is never written over
        let d = tempfile::tempdir().unwrap();
        let (from, to) = (d.path().join("A_P.pak"), d.path().join("B_P.pak"));
        fs::write(&from, vec![7u8; 3 << 20]).unwrap();
        #[cfg(windows)]
        fs::write(format!("{}:extra", from.display()), "kept").unwrap();
        let t = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
        fs::File::options().write(true).open(&from).unwrap().set_modified(t).unwrap();
        copy_new(&from, &to).unwrap();
        assert_eq!(fs::read(&to).unwrap().len(), 3 << 20);
        #[cfg(windows)]
        assert_eq!(fs::read_to_string(format!("{}:extra", to.display())).unwrap(), "kept", "the named stream came along");
        assert_eq!(fs::metadata(&to).unwrap().modified().unwrap(), t);
        fs::write(&from, "newer").unwrap();
        assert!(copy_new(&from, &to).is_err());
        assert_eq!(fs::read(&to).unwrap().len(), 3 << 20, "never over a file there");
    }

    #[test]
    fn a_failed_copy_never_removes_what_was_there() {
        // a missing or held source fails the copy and leaves the file at the destination exactly as it was
        let d = tempfile::tempdir().unwrap();
        let (src, to) = (d.path().join("A_P.pak"), d.path().join("B_P.pak"));
        fs::write(&to, "already there").unwrap();
        assert!(copy_new(&d.path().join("Missing_P.pak"), &to).is_err(), "a missing source");
        assert_eq!(fs::read_to_string(&to).unwrap(), "already there");
        fs::write(&src, "mine").unwrap();
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let held = fs::OpenOptions::new().read(true).share_mode(0).open(&src).unwrap();
            assert!(copy_new(&src, &to).is_err(), "a held source");
            assert_eq!(fs::read_to_string(&to).unwrap(), "already there");
            drop(held);
            let hidden = d.path().join("H_P.pak");
            fs::OpenOptions::new().write(true).create_new(true).attributes(0x2).open(&hidden).unwrap();
            fs::write(&hidden, "hidden").unwrap_or_else(|_| ());
            assert!(copy_new(&src, &hidden).is_err(), "a hidden file there");
            assert!(hidden.exists(), "a hidden file there stays");
        }
        assert!(copy_new(&src, &to).is_err(), "a file there");
        assert_eq!(fs::read_to_string(&to).unwrap(), "already there");
    }

    #[test]
    fn a_move_never_lands_on_a_name_filled_after_its_check() {
        // the decrypt swap's move: the destination was free when asked, then another program took it
        let d = tempfile::tempdir().unwrap();
        let (from, to) = (d.path().join("A_P.utoc"), d.path().join("B_P.utoc"));
        fs::write(&from, "new").unwrap();
        let _race = Race::on(vec![(to.clone(), "came later")]);
        assert!(move_all(&[(from.clone(), to.clone())]).is_err());
        assert_eq!((fs::read_to_string(&from).unwrap(), fs::read_to_string(&to).unwrap()), ("new".into(), "came later".into()));
    }

    #[test]
    fn an_undo_moves_back_only_the_file_that_moved() {
        let dir = tempfile::tempdir().unwrap();
        let pair = |ext: &str| (dir.path().join(format!("A.{ext}")), dir.path().join(format!("B.{ext}")));
        let moves = [pair("pak"), pair("utoc")];
        for (from, _) in &moves { fs::write(from, "ours").unwrap(); }
        let done = move_all_stamped(&moves).unwrap();
        fs::write(&moves[0].1, "another mod").unwrap();
        let stuck = undo(&done);
        assert_eq!(stuck.len(), 1);
        assert_eq!(stuck[0].1, moves[0].1);
        assert!(!moves[0].0.exists());
        assert_eq!(fs::read(&moves[0].1).unwrap(), b"another mod");
        assert_eq!(fs::read(&moves[1].0).unwrap(), b"ours");
    }

    #[test]
    fn a_rollback_never_lands_on_a_name_filled_meanwhile() {
        // a rollback whose old name was taken meanwhile keeps the moved file where it is, never replacing anything
        let d = tempfile::tempdir().unwrap();
        let (u1, u2, p1, p2) = (d.path().join("A_P.utoc"), d.path().join("B_P.utoc"), d.path().join("A_P.pak"), d.path().join("B_P.pak"));
        fs::write(&u1, "utoc").unwrap();
        fs::write(&p1, "pak").unwrap();
        let _race = Race::on(vec![(p2.clone(), "other pak"), (u1.clone(), "other utoc")]);
        let e = move_all(&[(u1.clone(), u2.clone()), (p1.clone(), p2.clone())]).unwrap_err();
        assert!(e.contains("could not be put back"), "{e}");
        assert_eq!(fs::read_to_string(&u1).unwrap(), "other utoc", "the file that took the name stays");
        assert_eq!(fs::read_to_string(&u2).unwrap(), "utoc", "the moved one is where it went, named in the error");
        assert_eq!((fs::read_to_string(&p1).unwrap(), fs::read_to_string(&p2).unwrap()), ("pak".into(), "other pak".into()));
    }

    #[test]
    fn an_older_tools_off_copy_belongs_to_the_mod_whose_container_is_beside_it() {
        let d = tempfile::tempdir().unwrap();
        let off = d.path().join("A_UPDATED_9999999_P.pak.bak_repak");
        fs::write(&off, "").unwrap();
        assert_eq!(owner(&off), Some(d.path().join("A_UPDATED_9999999_P")), "no container of A_UPDATED_9999999_P.pak: the mod A_UPDATED_9999999_P");
        fs::write(d.path().join("A_UPDATED_9999999_P.pak.utoc"), "").unwrap();
        assert_eq!(owner(&off), Some(d.path().join("A_UPDATED_9999999_P.pak")), "its container is beside it: the mod A_UPDATED_9999999_P.pak");
        assert!(bundle_files(&d.path().join("A_UPDATED_9999999_P")).is_empty());
        assert_eq!(foreign_files(&d.path().join("A_UPDATED_9999999_P")), vec![off.clone()]);
        assert_eq!(bundle_files(&d.path().join("A_UPDATED_9999999_P.pak")).len(), 2);
        fs::write(d.path().join("A_UPDATED_9999999_P.utoc"), "").unwrap();
        assert_eq!(owner(&off), None, "both containers there: nobody can tell");
    }

    /// tripwire: a bare fs rename in the mod-moving files fails the test; only move_new may rename
    #[test]
    fn no_bare_rename_where_another_program_could_take_the_name() {
        fn code(src: &str) -> &str {
            let cut = ["#[cfg(test)]\nmod tests", "#[cfg(test)]\r\nmod tests", "#[cfg(test)]\npub(crate) mod tests", "#[cfg(test)]\r\npub(crate) mod tests"].iter().filter_map(|m| src.find(m)).min();
            &src[..cut.unwrap_or(src.len())]
        }
        fn fn_name(l: &str) -> Option<String> {
            let t = l.trim_start();
            let t = t.strip_prefix("pub(crate) ").or_else(|| t.strip_prefix("pub ")).unwrap_or(t);
            let t = t.strip_prefix("async ").unwrap_or(t);
            t.strip_prefix("fn ").map(|r| r.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect())
        }
        let files = [
            ("xtra_bundle.rs", include_str!("xtra_bundle.rs"), None),
            ("xtra_journal.rs", include_str!("xtra_journal.rs"), None),
            ("xtra_trash.rs", include_str!("xtra_trash.rs"), None),
            ("xtra_never_touch.rs", include_str!("xtra_never_touch.rs"), None),
            ("xtra_vfx.rs", include_str!("xtra_vfx.rs"), Some(["place_with", "own_in", "own_out", "own_back", "switch", "switch_door"])),
        ];
        let mut found = Vec::new();
        for (file, src, only) in files {
            let mut f = String::new();
            for l in code(src).lines() {
                if l.trim_start().starts_with("//") {
                    continue;
                }
                let c = l.split(" //").next().unwrap_or(l);
                if let Some(n) = fn_name(c) {
                    f = n;
                }
                let watched = only.is_none_or(|o| o.contains(&f.as_str()));
                // also catches imports of fs items under another name, which a scan for fs::rename( would miss
                let import = c.trim_start().starts_with("use ") && (c.contains("rename") || c.contains("copy") || c.contains("std::fs::*") || c.contains("fs as "));
                let banned = c.contains("fs::rename(") || c.contains("fs::copy(") || import;
                if watched && banned && f != "move_new" {
                    found.push(format!("{file}: {f}: {}", l.trim()));
                }
            }
        }
        assert!(found.is_empty(), "a rename that replaces a file another program could have put there:\n{}", found.join("\n"));
    }

    /// file-name cases that keep breaking things: Unicode, newlines, trailing dots and spaces, reserved names, long names, double .pak
    pub(crate) fn mod_names() -> impl Strategy<Value = String> {
        let piece = prop_oneof![
            "[^/\\\\:\\x00]{1,12}",
            "[a-z]{200,240}",
            prop::sample::select(vec!["CON", "nul", "COM1", ".pak", ".PAK", ".bak_repak", ".pak.bak", ".utoc", "_9999999_P",
                "_disabled", ".pak_disabled", "!", " ", ".", "\n", "é", "ß", "名", "🙂"]).prop_map(String::from),
        ];
        prop::collection::vec(piece, 1..5).prop_map(|v| v.concat())
    }

    /// A mods folder, plain, with dots and spaces, or long enough that the whole path passes 260 characters.
    fn mod_dirs() -> impl Strategy<Value = PathBuf> {
        prop_oneof![Just("C:\\Game\\~mods".to_string()), Just("C:\\Game\\~mods\\Sub dir. \\Deep".to_string()), "C:\\\\[a-z]{240}"]
            .prop_map(PathBuf::from)
    }

    proptest! {
        #[test]
        fn every_name_keeps_one_mod_through_on_off_and_its_containers(dir in mod_dirs(), name in mod_names()) {
            let on = dir.join(format!("{name}.pak"));
            let off = flipped(&on);
            prop_assert_eq!(&off, &companion(&on, "bak_repak"));
            prop_assert_eq!(&companion(&off, "pak"), &on, "back on under its own name");
            let (utoc, ucas) = (companion(&on, "utoc"), companion(&off, "ucas"));
            for p in [&on, &off, &utoc, &ucas] {
                prop_assert_eq!(stem_of(p), name.clone(), "{:?}", p);
                prop_assert_eq!(base(p), dir.join(&name));
                prop_assert_eq!(crate::xtra_previews::mod_key(p), crate::xtra_previews::mod_key(&on));
            }
            prop_assert_eq!(crate::xtra_dupes::bare_name(&off), crate::xtra_dupes::bare_name(&on));
            let legacy = companion(&on, "pak_disabled"); // the off name older Repak X gave it
            prop_assert_eq!(crate::xtra_dupes::bare_name(&legacy), crate::xtra_dupes::bare_name(&on));
            prop_assert!(is_main(&on) && is_main(&off) && !is_main(&utoc) && !is_main(&ucas));
            let all = mains(&on);
            prop_assert_eq!(&all[..2], &[on.clone(), off.clone()][..], "on first, then this app's off name");
            prop_assert_eq!(&mains(&off), &all);
            let loud = PathBuf::from(format!("{}. ", on.display().to_string().to_ascii_uppercase()));
            prop_assert!(same_name(&on, &loud), "case and trailing dots or spaces do not count");
        }
    }

    #[test]
    fn library_walk_enters_the_builtins_folder_but_not_the_folders_in_it() {
        let d = tempfile::tempdir().unwrap();
        let builtins = d.path().join(crate::xtra_builtins::FOLDER);
        std::fs::create_dir_all(builtins.join("backups")).unwrap();
        std::fs::create_dir_all(d.path().join(".repakxtra-staging-x")).unwrap();
        for f in [d.path().join("Mod_P.pak"), builtins.join("other-app-thing_9999999_P.pak"), builtins.join("backups").join("a.bak_repak"), d.path().join(".repakxtra-staging-x").join("b.pak")] {
            std::fs::write(f, b"x").unwrap();
        }
        let mut found: Vec<String> = walkdir::WalkDir::new(d.path()).into_iter().filter_entry(library_walk).flatten()
            .filter(|e| e.file_type().is_file()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        found.sort();
        assert_eq!(found, ["Mod_P.pak", "other-app-thing_9999999_P.pak"]);
    }

    #[test]
    fn abandoned_encryption_stays_off_and_is_swept_without_touching_originals() {
        let d = tempfile::tempdir().unwrap();
        let original = d.path().join("Skin.bak_repak");
        fs::write(&original, b"original").unwrap();
        let nested = d.path().join("collection").join("hero");
        fs::create_dir_all(&nested).unwrap();
        let stage = staging_dir(&nested, "encrypt").unwrap();
        fs::write(stage.join("Skin.bak_repak"), b"encrypted").unwrap();
        fs::write(stage.join("Skin.utoc"), b"toc").unwrap();
        fs::write(stage.join("Skin.ucas"), b"cas").unwrap();
        assert!(!stage.join("Skin.pak").exists());
        sweep_staging(d.path(), std::time::SystemTime::UNIX_EPOCH);
        assert!(stage.exists(), "a staging folder newer than the run is live work: kept");
        sweep_staging(d.path(), std::time::SystemTime::now() + std::time::Duration::from_secs(60));
        assert!(!stage.exists());
        assert_eq!(fs::read(original).unwrap(), b"original");
    }

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("repakxtra-bundle-{}-{}", tag, std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_start_sweep_takes_only_old_leftovers_and_leaves_every_other_file() {
        let d = tempfile::tempdir().unwrap();
        let keep = [
            "Cool_9999999_P.pak", "Cool_9999999_P.utoc", "Cool_9999999_P.ucas", "Off_P.pak.bak_repak", "notes.txt", "song.part",
            "Hero/Skin_P.pak", "Hero/readme.part", "Hero/Skin_P.pak.repakxtra-tmp-not", "Hero/Other.repakx_replaced.txt",
        ];
        let gone = ["A_P.utoc.repakxtra-tmp", "Hero/B_P.pak.repakxtra-restoring", "Merged_P.pak.part",
            "Hero/Deep/!ProjectGalacta_9999999_P.pak.part", "Taken_P.pak.repakx_replaced"];
        for f in keep.iter().chain(gone.iter()).chain(["Lost_P.pak.repakx_replaced"].iter()) {
            let p = d.path().join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, f.as_bytes()).unwrap();
        }
        std::fs::write(d.path().join("Taken_P.pak"), b"the mod that replaced it").unwrap();
        // newer than the run: nothing goes, a .part from this run included
        sweep_staging(d.path(), std::time::SystemTime::UNIX_EPOCH);
        assert!(gone.iter().all(|f| d.path().join(f).exists()));

        sweep_staging(d.path(), std::time::SystemTime::now() + std::time::Duration::from_secs(60));
        for f in keep {
            assert_eq!(std::fs::read(d.path().join(f)).unwrap(), f.as_bytes(), "{f} kept as it was");
        }
        assert!(gone.iter().all(|f| !d.path().join(f).exists()), "leftovers removed");
        assert_eq!(std::fs::read(d.path().join("Taken_P.pak")).unwrap(), b"the mod that replaced it");
        assert_eq!(std::fs::read(d.path().join("Lost_P.pak")).unwrap(), b"Lost_P.pak.repakx_replaced", "a set-aside only copy goes back");
        let mut all: Vec<_> = walkdir::WalkDir::new(d.path()).into_iter().flatten().filter(|e| e.file_type().is_file()).collect();
        all.retain(|e| e.file_name() != "Lost_P.pak" && e.file_name() != "Taken_P.pak");
        assert_eq!(all.len(), keep.len(), "no other file touched or added");
    }

    /// the deletions that hold the B_P.utoc an older replace put aside in this folder
    fn deletions_of(mods: &Path) -> Vec<PathBuf> {
        fs::read_dir(crate::xtra_trash::trash_dir()).into_iter().flatten().flatten().map(|e| e.path())
            .filter(|e| fs::read_to_string(e.join("B_P.utoc.repakx_replaced.from")).is_ok_and(|f| Path::new(&f) == mods.join("B_P.utoc"))).collect()
    }

    #[test]
    fn a_set_an_older_replace_left_aside_is_never_mixed_or_deleted() {
        let d = tempfile::tempdir().unwrap();
        let p = |n: &str| d.path().join(n);
        for f in ["B_P.pak", "B_P.utoc", "B_P.ucas"] { fs::write(p(&format!("{f}.repakx_replaced")), "old B").unwrap() }
        for f in ["B_P.utoc", "A_P.ucas", "A_P.pak"] { fs::write(p(f), "A").unwrap() } // stopped after its first file moved
        let (moves, beside) = <(std::rc::Rc<std::cell::Cell<i32>>, std::rc::Rc<std::cell::Cell<i32>>)>::default();
        let (m, b) = (moves.clone(), beside.clone());
        RACE.set(Some(Box::new(move |_| { m.set(m.get() + 1); if crate::xtra_trash::ONE_MOVE.try_lock().is_ok() { b.set(b.get() + 1) } })));
        sweep_staging(d.path(), std::time::SystemTime::now() + std::time::Duration::from_secs(60));
        RACE.set(None);
        assert_eq!((moves.get(), beside.get()), (3, 0), "a restore waits until all of the mod is in Recently deleted");
        assert!(!p("B_P.pak").exists() && !p("B_P.ucas").exists() && fs::read_to_string(p("B_P.utoc")).unwrap() == "A");
        let kept = deletions_of(d.path());
        assert_eq!(kept.len(), 1, "one deletion with the whole mod");
        assert!(["pak", "utoc", "ucas"].iter().all(|x| fs::read_to_string(kept[0].join(format!("B_P.{x}.repakx_replaced"))).unwrap() == "old B"));
        fs::remove_dir_all(&kept[0]).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_set_with_a_file_in_use_goes_home_whole_at_a_later_start() {
        use std::os::windows::fs::OpenOptionsExt;
        for taken in [&[][..], &["B_P.utoc", "B_P.ucas"]] {
            let (d, all) = (tempfile::tempdir().unwrap(), ["B_P.pak", "B_P.utoc", "B_P.ucas"]);
            let aside = || all.iter().filter(|f| d.path().join(format!("{f}{REPLACED}")).exists()).count();
            all.iter().for_each(|f| fs::write(d.path().join(format!("{f}{REPLACED}")), "old").unwrap());
            taken.iter().for_each(|f| fs::write(d.path().join(f), "new").unwrap());
            let sweep = || sweep_staging(d.path(), std::time::SystemTime::now() + std::time::Duration::from_secs(60));
            let held = fs::OpenOptions::new().read(true).share_mode(1).open(d.path().join(format!("B_P.utoc{REPLACED}"))).unwrap();
            sweep();
            assert!(!d.path().join("B_P.pak").exists(), "never home before its containers");
            assert!(taken.is_empty() || aside() == 3, "a main file alone in Recently deleted could be restored beside another mod's containers");
            drop(held);
            sweep();
            assert_eq!(aside(), 0);
            assert!(all.iter().all(|f| d.path().join(f).exists() == (taken.is_empty() || taken.contains(f))));
            let kept = deletions_of(d.path());
            assert_eq!(kept.len(), usize::from(!taken.is_empty()));
            for dir in kept {
                assert!(all.iter().all(|f| dir.join(format!("{f}{REPLACED}")).exists()), "one deletion with the whole mod");
                fs::remove_dir_all(dir).unwrap();
            }
        }
    }

    #[test]
    fn what_an_older_replace_left_never_joins_the_mod_that_took_its_name() {
        let old = ["B_P.pak", "B_P.utoc", "B_P.ucas"];
        // the mod that took the name, and the files of the old one still aside: the old main file may be deleted already
        for (new, aside) in [(&["B_P.pak"][..], &old[1..]), (&["B_P.bak_repak"], &old[2..]), (&["B_P.utoc"], &old[..]), (&["B_P.utoc", "B_P.ucas"], &old[..])] {
            for stop in 1.. {
                let d = tempfile::tempdir().unwrap();
                new.iter().for_each(|f| fs::write(d.path().join(f), "new").unwrap());
                aside.iter().for_each(|f| fs::write(d.path().join(format!("{f}{REPLACED}")), "old").unwrap());
                let sweep = || sweep_staging(d.path(), std::time::SystemTime::now() + std::time::Duration::from_secs(60));
                let left = std::cell::Cell::new(stop);
                RACE.set(Some(Box::new(move |_| { left.set(left.get() - 1); assert!(left.get() > 0, "stopped here") })));
                let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(sweep));
                RACE.set(None);
                sweep();
                let here: Vec<_> = fs::read_dir(d.path()).unwrap().map(|e| e.unwrap().path()).map(|p| (stem_of(&p), p.extension().unwrap().to_owned(), fs::read_to_string(&p).unwrap())).collect();
                assert!(here.len() == new.len() && here.iter().all(|f| f.2 == "new"), "{new:?} {aside:?} stop {stop}: {here:?}");
                if run.is_ok() { break }
            }
        }
        // cut short while it was set aside, main file first: its own containers are still home, and it goes back to them
        let d = tempfile::tempdir().unwrap();
        for f in ["B_P.pak.repakx_replaced", "B_P.utoc", "B_P.ucas"] { fs::write(d.path().join(f), "old").unwrap() }
        sweep_staging(d.path(), std::time::SystemTime::now() + std::time::Duration::from_secs(60));
        assert!(old.iter().all(|f| d.path().join(f).exists()));
    }

    #[cfg(windows)]
    #[test]
    fn a_change_of_case_never_replaces_another_file() {
        let d = tempfile::tempdir().unwrap();
        // the plain form of a path drops a space at its end, this one does not: two files whose names count as one
        let p = |n: &str| PathBuf::from(format!(r"\\?\{}\{n}", d.path().display()));
        fs::write(p("A_P.pak"), "mine").unwrap();
        fs::write(p("a_P.pak "), "another").unwrap();
        assert!(same_name(&p("A_P.pak"), &p("a_P.pak ")));
        assert!(move_new(&p("A_P.pak"), &p("a_P.pak ")).is_err());
        assert_eq!((fs::read_to_string(p("A_P.pak")).unwrap(), fs::read_to_string(p("a_P.pak ")).unwrap()), ("mine".into(), "another".into()));
        move_new(&p("A_P.pak"), &p("a_p.PAK")).unwrap();
        assert!(fs::read_dir(d.path()).unwrap().any(|e| e.unwrap().file_name() == "a_p.PAK"));
        // nor one that takes the new spelling in the last moment
        fs::remove_file(p("a_P.pak ")).unwrap();
        RACE.set(Some(Box::new(|to: &Path| fs::write(to, "another").unwrap())));
        let moved = move_new(&p("a_p.PAK"), &p("a_P.pak "));
        RACE.set(None);
        assert!(moved.is_err());
        assert_eq!((fs::read_to_string(p("a_p.PAK")).unwrap(), fs::read_to_string(p("a_P.pak ")).unwrap()), ("mine".into(), "another".into()));
        fs::remove_file(p("a_P.pak ")).unwrap();
    }

    #[test]
    fn every_file_of_a_mod_has_one_base() {
        for (stem, mains) in [("A_P", &["A_P.pak", "A_P.bak_repak"][..]), ("A_P.pak", &["A_P.pak.pak", "A_P.pak.pak.bak_repak"]), ("A_P.utoc", &["A_P.utoc.pak"])] {
            let files = mains.iter().map(|m| m.to_string()).chain(PARTS.iter().map(|x| format!("{stem}.{x}")));
            for f in files { assert_eq!(mod_base(Path::new(&f)), Path::new(stem), "{f}") }
        }
    }

    #[test]
    fn a_file_an_older_rename_left_under_a_passing_name_gets_a_name_again() {
        let (toc, pak) = (b"-==--==--==--==-rest".to_vec(), [b"data".as_slice(), &0x5A6F12E1u32.to_le_bytes(), b"footer"].concat());
        let sweep = |files: &[(&str, &[u8])]| {
            let d = tempfile::tempdir().unwrap();
            for (n, b) in files { fs::write(d.path().join(n), b).unwrap() }
            RACE.set(Some(Box::new(|_| assert!(crate::xtra_trash::ONE_MOVE.try_lock().is_err(), "a restore halfway in would look like the mod that misses this file"))));
            sweep_staging(d.path(), std::time::SystemTime::now() + std::time::Duration::from_secs(60));
            RACE.set(None);
            let mut v: Vec<(String, Vec<u8>)> = fs::read_dir(d.path()).unwrap().flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), fs::read(e.path()).unwrap())).collect();
            v.sort();
            v
        };
        let left = ".repakx_rename_tmp_1700000000000000000";
        let named = |n: &str, b: &[u8], files: &[(&str, &[u8])]| assert!(sweep(files).contains(&(n.to_string(), b.to_vec())), "{n}: {:?}", sweep(files).iter().map(|f| &f.0).collect::<Vec<_>>());
        named("a_P.utoc", &toc, &[(left, &toc), ("a_P.ucas", b"c"), ("a_P.pak", &pak), ("whole_P.pak", &pak), ("whole_P.utoc", &toc), ("whole_P.ucas", b"c")]);
        named("a_P.ucas", b"c", &[(left, b"c"), ("a_P.utoc", &toc), ("a_P.bak_repak", &pak)]);
        // a main file comes back switched off: whether it was on is not known
        named("a_P.bak_repak", &pak, &[(left, &pak), ("a_P.utoc", &toc), ("a_P.ucas", b"c")]);
        named("Recovered mod_9999999_P.bak_repak", &pak, &[(left, &pak), ("other_P.pak", &pak)]);
        // two mods miss one: never guessed
        named(left, &toc, &[(left, &toc), ("a_P.ucas", b"c"), ("a_P.pak", &pak), ("b_P.ucas", b"c"), ("b_P.pak", &pak)]);
    }

    #[test]
    fn companion_keeps_earlier_dots() {
        let p = Path::new("C:/m/Skin.v2_9999999_P.pak");
        assert_eq!(companion(p, "ucas"), Path::new("C:/m/Skin.v2_9999999_P.ucas"));
        assert_eq!(companion(Path::new("C:/m/Name.v2.bak_repak"), "utoc"), Path::new("C:/m/Name.v2.utoc"));
        assert_eq!(companion(Path::new("C:/m/Name.pak.bak_repak"), "utoc"), Path::new("C:/m/Name.utoc"));
        for (from, to) in [("Name.v2.pak", "Name.v2.bak_repak"), ("Name.v2.bak_repak", "Name.v2.pak"), ("Name.pak.bak_repak", "Name.pak"), ("Name.pak_disabled", "Name.pak"),
            ("Name.pak.pak", "Name.pak.pak.bak_repak"), ("Name.pak.pak.bak_repak", "Name.pak.pak")] {
            assert_eq!(flipped(Path::new(from)), Path::new(to), "{from}");
        }
        // a name that ends in .pak keeps its own container, on and off
        assert_eq!([companion(Path::new("Name.pak.pak"), "utoc"), companion(Path::new("Name.pak.pak.bak_repak"), "utoc")], [PathBuf::from("Name.pak.utoc"), PathBuf::from("Name.pak.utoc")]);
        assert_eq!(companion(Path::new("Name.pak.pak"), "bak_repak"), Path::new("Name.pak.pak.bak_repak"));
        assert_eq!(mains(Path::new("Name.pak.utoc")), ["Name.pak.pak", "Name.pak.pak.bak_repak", "Name.pak.pak_disabled"].map(PathBuf::from));
        // X.pak.pak that v1.0.2 turned off (X.pak.bak_repak, with X.pak.utoc) comes on as itself, X with its own container as X
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("X.pak.utoc"), "toc").unwrap();
        assert_eq!(flipped(&d.path().join("X.pak.bak_repak")), d.path().join("X.pak.pak"));
        fs::write(d.path().join("X.utoc"), "toc").unwrap();
        assert_eq!(flipped(&d.path().join("X.pak.bak_repak")), d.path().join("X.pak"));
        fs::write(d.path().join("X.pak"), "another mod, on").unwrap();
        assert_eq!(flipped(&d.path().join("X.pak.bak_repak")), d.path().join("X.pak.pak"), "never over the mod X");
        fs::rename(d.path().join("X.pak"), d.path().join("X.bak_repak")).unwrap();
        assert_eq!(flipped(&d.path().join("X.pak.bak_repak")), d.path().join("X.pak"), "half a container beside two off copies of X is a leftover");
        fs::write(d.path().join("X.pak.ucas"), "cas").unwrap();
        assert_eq!(flipped(&d.path().join("X.pak.bak_repak")), d.path().join("X.pak.pak"), "nor when X was turned off first");
        fs::rename(d.path().join("X.bak_repak"), d.path().join("X.pak")).unwrap();
        fs::write(d.path().join("X.pak.pak"), "another mod, on").unwrap();
        assert_eq!(flipped(&d.path().join("X.pak.bak_repak")), d.path().join("X.pak"), "nor over X.pak.pak: this one is refused as a copy of X");
        fs::remove_file(d.path().join("X.pak")).unwrap();
        fs::remove_file(d.path().join("X.utoc")).unwrap();
        fs::rename(d.path().join("X.pak.pak"), d.path().join("X.pak.pak.bak_repak")).unwrap();
        assert_eq!(flipped(&d.path().join("X.pak.bak_repak")), d.path().join("X.pak"), "nor the container of one that is off");
        assert_eq!(flipped(&d.path().join("X.pak.bak_repak")), d.path().join("X.pak"), "a .pak alone, beside a mod X.pak.pak that is on");
        assert_eq!(mains(Path::new("Name.utoc")), ["Name.pak", "Name.bak_repak", "Name.pak.bak_repak", "Name.pak_disabled"].map(PathBuf::from));
        assert_eq!(companion(Path::new("C:/m/Name.PAK"), "utoc"), Path::new("C:/m/Name.utoc"));
        assert_eq!(companion(Path::new("C:/m/Plain.pak"), "ucas"), Path::new("C:/m/Plain.ucas"));
    }

    #[test]
    fn unrelated_short_name_is_never_picked() {
        let d = tmp("sentinel");
        fs::write(d.join("Name.v2.pak"), b"p").unwrap();
        fs::write(d.join("Name.ucas"), b"unrelated").unwrap();
        assert!(existing_companions(&d.join("Name.v2.pak")).is_empty());
        fs::write(d.join("Name.v2.ucas"), b"c").unwrap();
        assert_eq!(existing_companions(&d.join("Name.v2.pak")), vec![d.join("Name.v2.ucas")]);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn move_all_refuses_a_taken_name_and_changes_nothing() {
        let d = tmp("taken");
        for n in ["A_9999999_P.pak", "A_9999999_P.ucas", "A_99999999_P.ucas"] {
            fs::write(d.join(n), n).unwrap();
        }
        let moves = vec![
            (d.join("A_9999999_P.pak"), d.join("A_99999999_P.pak")),
            (d.join("A_9999999_P.ucas"), d.join("A_99999999_P.ucas")),
        ];
        assert!(move_all(&moves).is_err());
        assert!(d.join("A_9999999_P.pak").exists() && !d.join("A_99999999_P.pak").exists());
        assert_eq!(fs::read(d.join("A_99999999_P.ucas")).unwrap(), b"A_99999999_P.ucas");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn replace_keeps_the_old_files_in_the_trash_and_puts_them_back_on_failure() {
        let d = tmp("replace");
        let trash = d.join("trash");
        fs::create_dir_all(&trash).unwrap();
        fs::create_dir_all(d.join("stage")).unwrap();
        fs::write(d.join("M.pak"), b"old").unwrap();
        fs::write(d.join("stage").join("M.pak.part"), b"new").unwrap();
        fs::write(d.join("stage").join("M.utoc.part"), b"new").unwrap();
        let moves = vec![
            (d.join("stage").join("M.pak.part"), d.join("M.pak")),
            (d.join("stage").join("M.utoc.part"), d.join("M.utoc")),
        ];
        let old = [&d.join("M.pak")];
        assert!(replace_with(&moves, &old, &trash).is_ok());
        assert_eq!(fs::read(d.join("M.pak")).unwrap(), b"new");
        assert_eq!(fs::read(trash.join("M.pak")).unwrap(), b"old");

        // a failing move (the folder for the second file is missing) leaves the old file installed
        let trash2 = d.join("trash2");
        fs::create_dir_all(&trash2).unwrap();
        fs::write(d.join("stage").join("M.pak.part"), b"newer").unwrap();
        let bad = vec![
            (d.join("stage").join("M.pak.part"), d.join("M.pak")),
            (d.join("stage").join("gone.part"), d.join("M.ucas")),
        ];
        assert!(replace_with(&bad, &[&d.join("M.pak")], &trash2).is_err());
        assert_eq!(fs::read(d.join("M.pak")).unwrap(), b"new");
        assert!(d.join("stage").join("M.pak.part").exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_loaded_mod_is_never_moved_or_replaced() {
        use crate::xtra_lock::test::*;
        let f = Fake::new(&["A_P.pak", "A_P.utoc", "B_P.pak", ".repakxtra-installing-1/A_P.pak", ".repakxtra-installing-1/New_P.pak"]);
        let before = f.tree();
        let stage = |n: &str| f.p(&format!(".repakxtra-installing-1/{n}"));
        let trash = f.dir.path().join("trash");
        std::fs::create_dir(&trash).unwrap();
        let swap = [(stage("A_P.pak"), f.p("A_P.pak"))];
        for state in [Some(["A_P"]), None] {
            match state { Some(s) => f.loaded(&s), None => f.state("") }
            f.run(|| {
                assert!(move_all(&[(f.p("A_P.utoc"), f.p("C_P.utoc"))]).is_err(), "a companion is the mod too");
                assert!(replace_all(&swap).is_err(), "nothing reaches Recently deleted either");
                assert!(replace_all_retiring(&[(stage("New_P.pak"), f.p("New_P.pak"))], &[f.p("A_P.utoc")]).is_err());
            });
            assert_eq!(f.tree(), before);
        }
        // the key pressed at each point of one swap: before the old files go (the journal is written, so only its undo
        // paths run here), and between that and the new ones coming in
        pressed_after(&f, 1, &["A_P"], || assert!(replace_with(&swap, &[&f.p("A_P.pak")], &trash).is_err_and(|e| crate::xtra_ops::tagged(&e))));
        assert_eq!(f.tree(), before, "what was set aside is back");
        // the whole mod replaced: every name is free by then, and the game starting in between still stops it
        let _ = std::fs::create_dir(&trash);
        let started = Game { galacta_mode: false, ..f.game.clone() };
        let all = [f.p("A_P.pak"), f.p("A_P.utoc")];
        with(vec![Game::default(), started], || assert!(replace_with(&swap, &[&all[0], &all[1]], &trash).is_err_and(|e| crate::xtra_ops::tagged(&e))));
        assert_eq!(f.tree(), before);
        assert!(std::fs::read_dir(f.dir.path().join("trash")).map_or(true, |d| d.count() == 0));
    }

    #[cfg(windows)]
    #[test]
    fn a_file_in_use_is_tagged_when_nothing_stays_moved() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = tmp("held");
        for n in ["A.pak", "A.utoc", "new.pak", "new.utoc"] {
            fs::write(d.join(n), n).unwrap();
        }
        let hold = |n: &str| fs::OpenOptions::new().read(true).share_mode(1).open(d.join(n)).unwrap();
        // a rename: the .pak goes last, so the .utoc is back where it was
        let held = hold("A.pak");
        let e = move_all(&[(d.join("A.pak"), d.join("B.pak")), (d.join("A.utoc"), d.join("B.utoc"))]).unwrap_err();
        assert!(crate::xtra_ops::tagged(&e) && d.join("A.utoc").exists(), "{e}");
        // a swap: the files it replaces, then the ones that come in
        let trash = d.join("trash");
        fs::create_dir_all(&trash).unwrap();
        let moves = [(d.join("new.pak"), d.join("A.pak")), (d.join("new.utoc"), d.join("A.utoc"))];
        let (pak, utoc) = (d.join("A.pak"), d.join("A.utoc"));
        let old: Vec<&PathBuf> = vec![&utoc, &pak];
        let e = replace_with(&moves, &old, &trash).unwrap_err();
        assert!(crate::xtra_ops::tagged(&e), "{e}");
        drop(held);
        fs::create_dir_all(&trash).unwrap();
        let held = hold("new.pak");
        let e = replace_with(&moves, &old, &trash).unwrap_err();
        assert!(crate::xtra_ops::tagged(&e), "{e}");
        drop(held);
        assert_eq!((fs::read_to_string(&pak).unwrap(), fs::read_to_string(&utoc).unwrap()), ("A.pak".into(), "A.utoc".into()));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn move_all_undoes_earlier_renames_when_one_fails() {
        let d = tmp("undo");
        fs::write(d.join("B.pak"), b"p").unwrap();
        fs::write(d.join("B.utoc"), b"t").unwrap();
        // the second target sits in a folder that does not exist, so that rename fails after the first succeeded
        let moves = vec![(d.join("B.pak"), d.join("C.pak")), (d.join("B.utoc"), d.join("nope").join("C.utoc"))];
        assert!(move_all(&moves).is_err());
        assert!(d.join("B.pak").exists() && d.join("B.utoc").exists() && !d.join("C.pak").exists());
        let _ = fs::remove_dir_all(&d);
    }
}
