//! The game's own containers, watched beside the mods folder: once an update has finished writing them, the window is told, so the built-ins are made again.

use std::path::Path;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

use notify::Event;
use tauri::Emitter;

/// How long the containers must rest before they are looked at, and the longest wait between looks while they are not whole.
const QUIET: Duration = Duration::from_secs(5);
const LONGEST: Duration = Duration::from_secs(60);

/// Whether an event is about the mods folder, and whether it is about the game's containers. `paks` is None when the mods folder is Paks itself.
pub(crate) fn route(event: &Event, paks: Option<&Path>) -> (bool, bool) {
    if event.need_rescan() || event.paths.is_empty() {
        return (true, true);
    }
    let beside = |p: &Path| paks.is_some() && p.parent() == paks;
    let container = |p: &Path| p.file_name().is_some_and(|n| crate::xtra_broken::is_game_container(&n.to_string_lossy()));
    (!event.paths.iter().all(|p| beside(p)), event.paths.iter().any(|p| beside(p) && container(p)))
}

/// Waits for a change, then for `quiet` without another and for `whole`. False once the watcher is gone.
fn finished(changes: &Receiver<()>, quiet: Duration, longest: Duration, whole: impl Fn() -> bool) -> bool {
    if changes.recv().is_err() {
        return false;
    }
    let mut wait = quiet;
    loop {
        match changes.recv_timeout(wait) {
            Ok(()) => wait = quiet,
            Err(RecvTimeoutError::Disconnected) => return false,
            Err(RecvTimeoutError::Timeout) if whole() => return true,
            Err(RecvTimeoutError::Timeout) => wait = (wait * 2).min(longest),
        }
    }
}

/// Tells the window when the containers in `paks` changed and are whole again. Ends when the sender is dropped.
pub(crate) fn follow(window: tauri::Window, paks: std::path::PathBuf) -> Sender<()> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        while finished(&rx, QUIET, LONGEST, || crate::xtra_broken::hold_game(&paks).is_some()) {
            log::info!("[game] the game's files changed");
            if let Err(e) = window.emit("game_files_changed", ()) {
                log::warn!("[game] could not tell the window: {e}");
            }
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::{RecursiveMode, Watcher};
    use std::cell::Cell;
    use std::path::PathBuf;

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn it_waits_for_quiet_and_for_whole_files() {
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(()).unwrap();
        tx.send(()).unwrap();
        let looks = Cell::new(0);
        assert!(finished(&rx, 20 * MS, 40 * MS, || { looks.set(looks.get() + 1); looks.get() == 3 }));
        assert_eq!(looks.get(), 3, "one look a wait, none for a change that came meanwhile");
        tx.send(()).unwrap();
        drop(tx);
        assert!(!finished(&rx, 20 * MS, 40 * MS, || panic!("no look once the watcher is gone")));
    }

    #[test]
    fn a_game_update_is_told_apart_from_a_mod_change() {
        let root = tempfile::tempdir().unwrap();
        let paks = root.path().join("Paks");
        let mods = paks.join("~mods");
        std::fs::create_dir_all(mods.join("sub")).unwrap();
        let (tx, rx) = std::sync::mpsc::channel::<Event>();
        let mut watcher = notify::recommended_watcher(move |e: Result<Event, notify::Error>| { let _ = tx.send(e.unwrap()); }).unwrap();
        watcher.watch(&mods, RecursiveMode::Recursive).unwrap();
        watcher.watch(&paks, RecursiveMode::NonRecursive).unwrap();
        let seen = || {
            let (mut to_mods, mut to_game, mut paths) = (false, false, Vec::<PathBuf>::new());
            while let Ok(e) = rx.recv_timeout(500 * MS) {
                let (m, g) = route(&e, Some(&paks));
                (to_mods, to_game) = (to_mods | m, to_game | g);
                if m { paths.extend(e.paths); }
            }
            (to_mods, to_game, paths)
        };
        std::fs::write(paks.join("Patch_-Windows_1.1.1_P.utoc"), "x").unwrap();
        std::fs::write(paks.join("Patch_-Windows_1.1.1_P.ucas"), "x").unwrap();
        assert_eq!(seen(), (false, true, vec![]), "a new patch");
        std::fs::write(mods.join("sub").join("pakchunk9-Mod_9999999_P.utoc"), "x").unwrap();
        let (to_mods, to_game, paths) = seen();
        assert!(to_mods && !to_game, "a mod named like a game file");
        assert!(paths.iter().all(|p| p.starts_with(&mods)), "nothing beside the mods folder reaches the Library: {paths:?}");
        std::fs::write(paks.join("notes.txt"), "x").unwrap();
        assert_eq!(seen(), (false, false, vec![]), "another file in Paks");
    }
}
