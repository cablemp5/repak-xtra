//! repakxtra: one place that knows a mod's files (the .pak, or its off copy, plus .utoc/.ucas) and moves them as a set.
//! Earlier code built companion names with `with_extension("")` then `with_extension("ucas")`, which drops two
//! extensions: "Skin.v2_9999999_P.pak" looked for "Skin.ucas". `companion` replaces only the final suffix.
//! `move_all` renames a whole set, refuses to replace anything, and puts every file back if one rename fails.

use std::fs;
use std::path::{Path, PathBuf};

/// Final suffixes a mod file can carry, ".pak.bak_repak" before ".bak_repak" so the longer one wins. From the end, the
/// order a mod's main file is looked for in (`mains`).
const SUFFIXES: [&str; 6] = [".pak_disabled", ".pak.bak_repak", ".bak_repak", ".pak", ".utoc", ".ucas"];

/// "Skin.v2_9999999_P.pak" -> "Skin.v2_9999999_P" (also the off and container names, any case). Earlier dots stay.
pub fn stem(file_name: &str) -> &str {
    let lower = file_name.to_ascii_lowercase();
    SUFFIXES
        .iter()
        .find(|s| lower.ends_with(*s))
        .map_or(file_name, |s| &file_name[..file_name.len() - s.len()])
}

/// The `ext` ("utoc" or "ucas", or a main file's) file that belongs with `pak` (an on, off or container path), whether or
/// not it exists. A mod whose own name ends in .pak (X.pak.pak) is off as X.pak.pak.bak_repak: X.pak.bak_repak is the mod X.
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

/// The mod a file belongs to, the base its files share (folder + mod name), or None when that cannot be told. One rule
/// for telling a mod apart and for moving it (the Mod Updater's door and its placement): X.pak.bak_repak is the off copy
/// of the mod X, unless the container of the mod X.pak (X.pak.utoc) is beside it, as an older tool turned X.pak.pak off,
/// and then it is that mod's (base X.pak). With both containers there, nobody can tell.
pub(crate) fn owner(file: &Path) -> Option<PathBuf> {
    let name = file.file_name()?.to_string_lossy().to_string();
    if name.to_ascii_lowercase().ends_with(".pak.bak_repak") {
        let s = stem(&name);
        let legacy = file.with_file_name(format!("{s}.pak.utoc"));
        let own = file.with_file_name(format!("{s}.utoc"));
        return match (legacy.is_file(), own.is_file()) {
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
    bundle_names(base).into_iter().filter(|p| p.exists() && owner(p).is_some_and(|o| same_name(&o, base))).collect()
}

/// Files under the names of the mod with this base that are another mod's, or whose mod cannot be told.
pub(crate) fn foreign_files(base: &Path) -> Vec<PathBuf> {
    bundle_names(base).into_iter().filter(|p| p.exists() && !owner(p).is_some_and(|o| same_name(&o, base))).collect()
}

/// The names the mod's main file can have, the on one first, then this app's off one, whether or not they exist.
pub fn mains(file: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = SUFFIXES.iter().rev().map(|s| companion(file, &s[1..])).filter(|p| is_main(p)).collect();
    all.dedup(); // both off names of X.pak.pak are one
    all
}

/// The other name of a mod's main file, what a switch renames it to: .pak from any off name, .bak_repak from a .pak
/// (loadoutIdentity.ts flippedPath).
pub fn flipped(main: &Path) -> PathBuf {
    let on = companion(main, "pak");
    if main.extension().is_some_and(|x| x == "pak") {
        return companion(main, "bak_repak");
    }
    // X.pak.pak as v1.0.2 turned it off, X.pak.bak_repak: its own container is still beside it, nothing has its name, and
    // the mod X has no container, is on, or is off itself (then half a container is a leftover)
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

/// Renames `from` to `to`, never over a file there: it fails when `to` exists, also one another program made after a
/// check (Windows MoveFileEx without replace, one step). Every rename in the mods folder that another program could
/// race goes through this or `rename_case`: a test fails on a bare rename here, in xtra_journal, xtra_trash,
/// xtra_never_touch, and the Mod Updater's placement.
pub(crate) fn move_new(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(test)]
    RACE.with(|r| if let Some(f) = &*r.borrow() { f(to) });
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
    #[cfg(not(windows))]
    {
        if to.exists() {
            return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, format!("{} already exists", to.display())));
        }
        rename_case(from, to)
    }
}

/// A path for a Windows call, NUL-terminated. A long one in its verbatim form (a \\?\ prefix), as std's own calls do:
/// the plain form stops at 260 characters.
#[cfg(windows)]
fn wide(p: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    let long = p.as_os_str().len() >= 248 && p.is_absolute();
    let p = if long { p.parent().and_then(|d| fs::canonicalize(d).ok()).zip(p.file_name()).map_or_else(|| p.to_path_buf(), |(d, n)| d.join(n)) } else { p.to_path_buf() };
    p.as_os_str().encode_wide().chain(Some(0)).collect()
}

/// Copies `from` into a new file at `to`, never over one there: it fails when `to` exists, also one another program
/// made after a check. On Windows it is CopyFileEx with COPY_FILE_FAIL_IF_EXISTS, the copy Windows itself makes (alternate
/// streams, attributes, and times kept, and fast on a large file). One cut short is removed by CopyFileEx itself.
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
        // nothing to clean up: CopyFileEx removes a destination it made and could not finish, and a failure before that
        // (a source missing or held, a hidden or read-only file already there) never made one. Whatever is at `to` is not
        // this call's to remove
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

/// The one replacing rename allowed among these files: a name that only changes case is the same file, which a move that
/// never replaces may refuse.
pub(crate) fn rename_case(from: &Path, to: &Path) -> std::io::Result<()> {
    if !same_name(from, to) && cfg!(windows) {
        return Err(std::io::Error::other("not a change of case"));
    }
    fs::rename(from, to)
}

/// `move_new`, or `rename_case` when the two names are one file.
pub(crate) fn move_or_case(from: &Path, to: &Path) -> std::io::Result<()> {
    if same_name(from, to) { rename_case(from, to) } else { move_new(from, to) }
}

// Test only: runs right before each `move_new` with its destination, so a test can fill that name the way another
// program would after a check.
#[cfg(test)]
thread_local! {
    pub(crate) static RACE: std::cell::RefCell<Option<Box<dyn Fn(&Path)>>> = std::cell::RefCell::new(None);
}

/// Renames every `(from, to)` pair, or none: a `to` that already exists (and is not its own `from` in another case)
/// stops the whole move before anything changes, and a failed rename undoes the ones before it. Returns an error
/// naming the file when it stops; if undoing also fails, the error says which files are where.
pub fn move_all(moves: &[(PathBuf, PathBuf)]) -> Result<(), String> {
    for (from, to) in moves {
        if !from.exists() {
            return Err(format!("{} is missing", from.display()));
        }
        if to.exists() && !same_name(from, to) {
            return Err(format!("{} already exists", to.display()));
        }
    }
    crate::xtra_lock::moves(moves, &[])?; // the last thing before the first rename
    let mut done: Vec<&(PathBuf, PathBuf)> = Vec::new();
    // a .pak after its .utoc and .ucas: the game mounts a container by it
    let mut order: Vec<&(PathBuf, PathBuf)> = moves.iter().collect();
    order.sort_by_key(|m| is_main(&m.1));
    for pair in order {
        if let Err(e) = move_or_case(&pair.0, &pair.1) {
            let mut stuck = Vec::new();
            for (from, to) in done.iter().rev() {
                if move_or_case(to, from).is_err() {
                    stuck.push(format!("{} (should be {})", to.display(), from.display()));
                }
            }
            // all back, and the file was in use: a refusal, tagged by who holds it, as the lock's own
            let held = crate::xtra_ops::io(&e).filter(|_| stuck.is_empty());
            let mut msg = held.unwrap_or_else(|| format!("Could not rename {}: {}", pair.0.display(), e));
            if !stuck.is_empty() {
                msg.push_str(&format!(". These files could not be put back: {}", stuck.join(", ")));
            }
            return Err(msg);
        }
        done.push(pair);
    }
    Ok(())
}

/// Puts each new file (`staged` -> `dest`) in place as one step. Files already at a `dest` go to Recently deleted first
/// (returned: that deletion's trash id), so a replaced mod can be restored. If anything fails, the old files are put
/// back and the staged files stay where they were.
pub fn replace_all(moves: &[(PathBuf, PathBuf)]) -> Result<Option<String>, String> {
    replace_all_retiring(moves, &[])
}

/// `replace_all`, also moving `retire` (other files of the replaced mod, such as its off copy or another priority's
/// name) to the same Recently deleted entry.
pub fn replace_all_retiring(moves: &[(PathBuf, PathBuf)], retire: &[PathBuf]) -> Result<Option<String>, String> {
    // the retired files first, in their own spelling. A destination nothing retired is noted as the incoming mod spells
    // it, though Windows may hold another mod's file under it: the Galacta match reads the name on disk
    // (xtra_galacta::prepare_batch_replacement)
    let mut old: Vec<&PathBuf> = Vec::new();
    for p in retire.iter().chain(moves.iter().map(|(_, d)| d)) {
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
    // the files that could not go back
    let put_back = |done: &[&PathBuf]| {
        let stuck: Vec<String> = done.iter().rev().filter(|d| crate::xtra_trash::put_back(dir, d).is_err()).map(|d| d.display().to_string()).collect();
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
    if let Err((d, e)) = crate::xtra_trash::discard_all(dir, &old.iter().map(|p| p.as_path()).collect::<Vec<_>>()) {
        if e.to_string().contains("Still in Recently deleted") {
            plan.keep();
        }
        let said = if crate::xtra_ops::tagged(&e.to_string()) { Some(e.to_string()) } else { crate::xtra_ops::io(&e) };
        return Err(said.unwrap_or_else(|| format!("Could not move the old {} aside: {}", d.display(), e)));
    }
    // the replaced names are free now, so move_all sees new mods: asked for them as the mods they were
    let was: Vec<&Path> = moves.iter().map(|m| m.1.as_path()).chain(old.iter().map(|p| p.as_path())).collect();
    if let Err(e) = crate::xtra_lock::change(&was).and_then(|()| move_all(moves)) {
        // move_all names the files it could not put back: the plan stays for the next start then
        let stuck = put_back(old); // never over a file that took the name meanwhile: that one stays, the old copy is named
        if !stuck.is_empty() || e.contains("could not be put back") {
            plan.keep();
        }
        return Err(crate::xtra_lock::stayed(e, "Still in Settings > Recently deleted", &stuck));
    }
    if let Err(e) = galacta.commit() {
        let mut stuck: Vec<String> = Vec::new();
        let mut order: Vec<&(PathBuf, PathBuf)> = moves.iter().collect();
        order.sort_by_key(|m| !is_main(&m.1)); // main file first when undoing
        for (from, to) in order {
            if let Err(re) = move_or_case(to, from) {
                stuck.push(format!("{} (should be {}) ({re})", to.display(), from.display()));
            }
        }
        stuck.extend(put_back(old));
        if !stuck.is_empty() {
            plan.keep();
        }
        return Err(crate::xtra_lock::stayed(e, "Still in Settings > Recently deleted", &stuck));
    }
    Ok(dir.file_name().map(|n| n.to_string_lossy().to_string()))
}

/// A new private folder inside `parent` for files that are not ready yet (same drive, so moving them in is a rename).
/// Its name starts with a dot and `sweep_staging` removes leftovers from a run that was closed midway.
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

/// The Library's walk: not_staging, but into the built-ins folder too. Built-ins another app put there list as ordinary
/// mods. This app's own are its built-in rows instead (xtra_builtins::is_own). Folders inside the built-ins folder hold
/// that app's own files (backups of game files, not mods): left out, or every scan opened them and never cached them.
pub fn library_walk(e: &walkdir::DirEntry) -> bool {
    let builtin_subfolder = e.file_type().is_dir() && crate::xtra_builtins::in_folder(e.path());
    !builtin_subfolder && (not_staging(e) || (e.file_type().is_dir() && e.file_name() == crate::xtra_builtins::FOLDER))
}

/// A work file one of the app's own writes leaves beside the mods when it is cut short (VFX update, snapshot restore,
/// Merge sounds, the Galacta install, a rename's set-aside copy). Never a mod's or a player's own name.
fn is_leftover(name: &str) -> bool {
    [".repakxtra-tmp", ".repakxtra-restoring", ".pak.part", REPLACED].iter().any(|s| name.ends_with(s))
        || (name.starts_with(crate::xtra_setup::GALACTA_STEM) && name.ends_with(".part"))
}
const REPLACED: &str = ".repakx_replaced";

/// Removes staging folders a closed or crashed run left under `mods` (one level of subfolders deep), so the game
/// never loads a half-built copy. Only names `staging_dir` makes are touched; the replaced files are in the trash.
/// repakxtra: also the leftover work files (is_leftover) last changed before `before` (this run's start), so nothing
/// this run is writing. A rename's set-aside copy goes back under its name when that name is free (the only copy then).
pub fn sweep_staging(mods: &Path, before: std::time::SystemTime) {
    let is_staging = |n: &str| ["installing", "incoming", "encrypt"].iter().any(|t| n.starts_with(&format!(".repakxtra-{}-", t)));
    let mut dirs = vec![mods.to_path_buf()];
    while let Some(d) = dirs.pop() {
        for e in fs::read_dir(&d).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let Ok(meta) = fs::symlink_metadata(e.path()) else { continue };
            if meta.is_file() && is_leftover(&name) && meta.modified().is_ok_and(|t| t < before) {
                let back = name.strip_suffix(REPLACED).map(|n| e.path().with_file_name(n)).filter(|b| !b.exists());
                let _ = match back {
                    Some(b) => move_new(&e.path(), &b),
                    None => fs::remove_file(e.path()),
                };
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
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use proptest::prelude::*;

    /// Fills `name` (any of the given ones) the moment a non-replacing move is about to land there, as another program
    /// would after a check. Off again when the guard goes.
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
    fn a_copy_keeps_what_a_windows_copy_keeps() {
        // a named stream (Zone.Identifier, or one a tool wrote) and the file's time come along, and a name that is there
        // is never written over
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
        // a file already at the destination (a leftover, a hidden one too) and a source that is missing or held: the copy
        // fails, and the file there stays exactly as it was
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
    fn a_rollback_never_lands_on_a_name_filled_meanwhile() {
        // the .utoc moved, the .pak could not (its name was taken), and the .utoc's old name was taken too by then: the
        // moved one stays where it is and is named, nothing is replaced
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

    /// The tripwire: a bare rename (it replaces a file that took the name) in the files that move mods for the Mod Updater,
    /// their recovery, and Recently deleted fails here. Allowed only in `rename_case` (a change of case is the same file).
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
                // and any import of fs items by name or under another name (`use std::fs::{rename as mv}`), which a scan for
                // fs::rename( would miss
                let import = c.trim_start().starts_with("use ") && (c.contains("rename") || c.contains("copy") || c.contains("std::fs::*") || c.contains("fs as "));
                let banned = c.contains("fs::rename(") || c.contains("fs::copy(") || import;
                if watched && banned && f != "rename_case" {
                    found.push(format!("{file}: {f}: {}", l.trim()));
                }
            }
        }
        assert!(found.is_empty(), "a rename that replaces a file another program could have put there:\n{}", found.join("\n"));
    }

    /// The file-name class councils keep finding, for every name test to share: Unicode, a newline, trailing dots and
    /// spaces, reserved device names, very long names, and names that end in a mod ending themselves (X.pak.pak.bak).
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
