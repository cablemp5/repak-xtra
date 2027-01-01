//! repakxtra: the four ways a change to the mods folder is refused share one shape, so every operation shows the same dialog
//! The tag leads the error text, as in '[locked] ...', and toast_events leaves tagged errors to that dialog

use std::path::{Path, PathBuf};

const TAGS: [&str; 4] = ["[game_running]", "[locked]", "[collision]", "[loaded]"];

/// Whether an error carries one of the tags (anywhere: callers may prefix their own words).
pub fn tagged(msg: &str) -> bool {
    TAGS.iter().any(|t| msg.contains(t))
}

pub fn game_running(msg: impl std::fmt::Display) -> String {
    format!("[game_running] {msg}")
}

/// The game has the mod loaded, the rest can change (xtra_lock.rs, Galacta Mode).
pub fn loaded(msg: impl std::fmt::Display) -> String {
    format!("[loaded] {msg}")
}

pub fn locked(msg: impl std::fmt::Display) -> String {
    format!("[locked] {msg}")
}

pub fn collision(msg: impl std::fmt::Display) -> String {
    format!("[collision] {msg}")
}

/// the mark the Mod Updater reads for a change refused for the moment; the pipeline reads the mark, not the words, and such a run is no failure
pub fn refused(msg: impl std::fmt::Display) -> String {
    format!("[refused] {}", crate::xtra_lock::plain(msg.to_string()))
}

/// `refused` for an error that may be one: the lock's and a file in use carry a tag, anything else is a failure.
pub fn refusal(e: String) -> String {
    if tagged(&e) && !e.contains("[collision]") { refused(e) } else { e }
}

/// A file Windows reports in use (os error 32 or 33), tagged by who holds it: the game, or another program.
pub fn io(e: &std::io::Error) -> Option<String> {
    let lock = std::io::Error::from_raw_os_error(32);
    let m = crate::xtra_vfx::in_use_message(if e.raw_os_error() == Some(33) { &lock } else { e })?;
    Some(if crate::xtra_vfx::game_running() { game_running(m) } else { format!("[locked] {m}") })
}

/// checks every existing path is writable before the first move, so a multi-file change never stops halfway
pub fn all_free(paths: &[PathBuf]) -> Result<(), String> {
    for p in paths.iter().filter(|p| p.is_file()) {
        if let Err(e) = std::fs::OpenOptions::new().write(true).open(p) {
            if let Some(msg) = io(&e) {
                return Err(msg);
            }
        }
    }
    Ok(())
}

/// The mod files under `dest`'s name (on, off, and IoStore), other than `own`'s.
pub(crate) fn taken(dest: &Path, own: &Path) -> Vec<PathBuf> {
    let exts = || ["pak", "bak_repak", "pak.bak_repak", "pak_disabled"].into_iter().chain(crate::xtra_bundle::PARTS);
    let low = |p: &Path| p.to_string_lossy().to_lowercase();
    let mine: Vec<String> = exts().map(|x| low(&crate::xtra_bundle::companion(own, x))).collect();
    let mut all: Vec<PathBuf> = exts().map(|x| crate::xtra_bundle::companion(dest, x)).collect();
    all.dedup(); // both off names of X.pak.pak are one file, discarded once
    all.into_iter().filter(|p| p.is_file() && !mine.contains(&low(p))).collect()
}

/// a taken name is replaced (the old mod goes to Recently deleted, never deleted for good) or kept beside a 'Name (1)' copy
pub fn place(dest: &Path, own: &Path, mode: Option<&str>) -> Result<(PathBuf, Aside), String> {
    let there = taken(dest, own);
    if there.is_empty() {
        return Ok((dest.to_path_buf(), Aside(None)));
    }
    match mode {
        Some("replace") => {
            crate::xtra_lock::change(&there)?;
            // every file must be free before the first one moves, or the mod there would be left half in the trash
            for p in &there {
                if let Err(e) = std::fs::OpenOptions::new().write(true).open(p) {
                    return Err(io(&e).unwrap_or_else(|| format!("{}: {e}", p.display())));
                }
            }
            // repakxtra: one that cannot move puts the ones before it back, so the mod there is never left half in the trash
            let trash = crate::xtra_trash::reserve(None)?;
            // noted with the move that follows. A file from Recently deleted stays out: its record there goes as it leaves
            let deleted = PathBuf::from(format!("{}.from", own.display())).exists();
            let renames = if deleted { Vec::new() } else { crate::xtra_bundle::set_moves(own, dest) };
            let plan = crate::xtra_journal::begin(&crate::xtra_journal::Plan { trash: Some(trash.clone()), trashed: there.clone(), renames, ..Default::default() })
                .inspect_err(|_| crate::xtra_trash::release_if_empty(&trash))?;
            if let Err((p, e)) = crate::xtra_trash::discard_all(&trash, &there.iter().map(|p| p.as_path()).collect::<Vec<_>>()) {
                if e.to_string().contains("Still in Recently deleted") {
                    plan.keep();
                }
                return Err(io(&e).unwrap_or_else(|| format!("{}: {e}", p.display())));
            }
            Ok((dest.to_path_buf(), Aside(Some((trash, there, plan, own.to_path_buf())))))
        }
        Some("keep_both") => {
            let dir = dest.parent().unwrap_or(Path::new(""));
            let name = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let stem = crate::xtra_bundle::stem(&name);
            let free = crate::install_mod::install_mod_logic::free_name(dir, stem);
            Ok((dir.join(format!("{free}{}", &name[stem.len()..])), Aside(None)))
        }
        _ => Err(collision(format!("A mod named {} is already there.", crate::xtra_dupes::bare_name(dest)))),
    }
}

/// What a Replace moved aside, so a move that is refused after it puts it back. Dropped once the new files are in place.
#[derive(Debug)]
pub struct Aside(Option<(PathBuf, Vec<PathBuf>, crate::xtra_journal::Open, PathBuf)>);
impl Aside {
    pub fn replaced(&self) -> bool { self.0.is_some() }

    pub fn displaced_path(&self) -> Option<&PathBuf> {
        self.0.as_ref()?.1.iter().find(|p| !crate::xtra_bundle::is_part(p))
    }

    pub fn save_tags(&self, state: &crate::AppState) -> Result<(), String> {
        if let (Some((dir, ..)), Some(main)) = (&self.0, self.displaced_path()) {
            return crate::xtra_trash::save_tags(dir, main, state);
        }
        Ok(())
    }

    /// Gives `e` with the files that had to stay in Recently deleted, as beside a file of the new mod that could not leave.
    pub fn put_back(self, e: String) -> String {
        let Some((trash, files, plan, own)) = self.0 else { return e };
        let landed = taken(&crate::xtra_bundle::main_of(&files[0]), &own);
        let stuck = crate::xtra_trash::put_set_back(&trash, &files, &landed);
        if !stuck.is_empty() {
            plan.keep();
        }
        if files.iter().all(|p| !trash.join(p.file_name().unwrap_or_default()).exists()) { crate::xtra_trash::drop_saved_tags(&trash); }
        crate::xtra_trash::release_if_empty(&trash);
        crate::xtra_lock::stayed(e, "Still in Settings > Recently deleted", &stuck)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_taken_name_is_a_collision_until_a_mode_is_picked() {
        let dir = tempfile::tempdir().unwrap();
        let p = |n: &str| dir.path().join(n);
        for n in ["A_9999999_P.pak", "Sub/A_9999999_P.bak_repak", "Sub/A_9999999_P.utoc"] {
            std::fs::create_dir_all(p(n).parent().unwrap()).unwrap();
            std::fs::write(p(n), n).unwrap();
        }
        let dest = p("Sub/A_9999999_P.pak");
        let err = place(&dest, &p("A_9999999_P.pak"), None).unwrap_err();
        assert!(err.starts_with("[collision]") && tagged(&err), "{err}");
        assert_eq!(place(&dest, &p("A_9999999_P.pak"), Some("keep_both")).unwrap().0, p("Sub/A (1)_9999999_P.pak"));
        assert_eq!(place(&p("Sub/Free_9999999_P.pak"), &p("A_9999999_P.pak"), None).unwrap().0, p("Sub/Free_9999999_P.pak"));
    }

    #[test]
    fn a_refusal_gets_its_mark_once_and_a_failure_none() {
        for e in [game_running("Close it."), loaded("Close it."), locked("Close it."), format!("Could not move it: {}", loaded("Close it."))] {
            let m = refusal(e);
            assert!(m.starts_with("[refused] ") && m.ends_with("Close it.") && !tagged(&m), "{m}");
        }
        for e in ["Could not put the update in place: disk full.".to_string(), collision("A mod named A is already there.")] {
            assert_eq!(refusal(e.clone()), e);
        }
    }

    #[test]
    fn replace_never_moves_a_loaded_mod_aside() {
        use crate::xtra_lock::test::*;
        let f = Fake::new(&["A_P.pak", "Sub/A_P.pak", "Sub/A_P.ucas"]);
        let before = f.tree();
        f.loaded(&["Sub/A_P"]);
        f.run(|| assert!(place(&f.p("Sub/A_P.pak"), &f.p("A_P.pak"), Some("replace")).unwrap_err().contains("[loaded]")));
        assert_eq!(f.tree(), before);
    }

    #[cfg(windows)]
    #[test]
    fn a_held_file_stops_the_whole_change() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (pak, ucas) = (dir.path().join("A_9999999_P.pak"), dir.path().join("A_9999999_P.ucas"));
        std::fs::write(&pak, "p").unwrap();
        std::fs::write(&ucas, "c").unwrap();
        assert!(all_free(&[pak.clone(), ucas.clone(), dir.path().join("missing.utoc")]).is_ok());
        let _held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&ucas).unwrap(); // as the game holds it
        let err = all_free(&[pak, ucas]).unwrap_err();
        assert!(tagged(&err), "{err}");
    }

    #[test]
    fn its_own_off_copy_is_not_a_collision() {
        let dir = tempfile::tempdir().unwrap();
        let p = |n: &str| dir.path().join(n);
        for n in ["A_9999999_P.bak_repak", "A_9999999_P.utoc", "A_9999999_P.ucas"] {
            std::fs::write(p(n), n).unwrap();
        }
        assert!(place(&p("A_9999999_P.pak"), &p("A_9999999_P.bak_repak"), None).is_ok());
        std::fs::write(p("B_P.pak.pak.bak_repak"), "x").unwrap();
        assert_eq!(taken(&p("B_P.pak.pak"), &p("Sub/B_P.pak.pak")), [p("B_P.pak.pak.bak_repak")], "one file, once");
    }
}
