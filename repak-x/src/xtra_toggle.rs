//! repakxtra: a multi-mod switch is refused whole while the game locks any of them, and asked again per file, putting back moved files on a late lock
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tauri::State;

use crate::xtra_bundle::flipped;

/// Only the Library asks for the actual destination. Other callers still get a boolean.
pub(crate) fn reply(enabled: bool, path: PathBuf, confirmed: Option<bool>) -> serde_json::Value {
    if confirmed == Some(true) {
        serde_json::json!({ "enabled": enabled, "path": path.to_string_lossy() })
    } else {
        enabled.into()
    }
}

/// Before deduplication, reject even a write to the same file alongside the rename.
pub(crate) fn single_rename(events: &[notify::Event]) -> Option<[PathBuf; 2]> {
    use notify::event::{EventKind::Modify, ModifyKind::Name, RenameMode::{From, To}};
    let [old, new] = events else { return None };
    if old.need_rescan() || new.need_rescan() || old.kind != Modify(Name(From)) || new.kind != Modify(Name(To)) {
        return None;
    }
    let ([from], [to]) = (&old.paths[..], &new.paths[..]) else { return None };
    (!from.try_exists().ok()? && to.is_file()).then(|| [from.clone(), to.clone()])
}

/// A mod that was not switched, and why (its own reason: missing, an on and an off copy, kept off for safety).
#[derive(serde::Serialize, Debug)]
pub struct Failed {
    path: String,
    error: String,
}

const TWICE: &str = "More than one copy of ";

/// `to`: where the switch put the mod, as it was then (the files there decide it, and have changed since).
fn put_back(path: &Path, to: &Path) -> bool {
    !path.exists() && std::fs::rename(to, path).is_ok()
}

/// the other copy a switch would replace is set aside under the name the start sweep knows, so a refusal can put it back
fn set_aside(path: &Path) -> Result<Option<(PathBuf, PathBuf)>, String> {
    let other = flipped(path);
    if !other.exists() {
        return Ok(None);
    }
    let aside = PathBuf::from(format!("{}.repakx_replaced", other.display()));
    std::fs::rename(&other, &aside).map_err(|e| crate::xtra_ops::io(&e).unwrap_or_else(|| format!("{}: {e}", other.display())))?;
    Ok(Some((other, aside)))
}

/// switches each path, asking the lock before each rename; a mod's own failure stays its own and the rest go on
fn toggle_all(paths: &[String], mut one: impl FnMut(&Path) -> Result<(), String>, overwrite: bool, mut back: impl FnMut(&Path, &Path) -> bool) -> Result<Vec<Failed>, String> {
    crate::xtra_lock::change(paths)?;
    let (mut done, mut failed): (Vec<(PathBuf, PathBuf)>, Vec<Failed>) = (Vec::new(), Vec::new());
    let mut aside: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut refusal = None;
    for p in paths {
        let path = Path::new(p);
        let to = flipped(path);
        // two copies of one mod (X.bak_repak and X.pak.bak_repak) would be one file: the second never takes the first one's place
        if done.iter().any(|(_, t)| crate::xtra_bundle::same_name(t, &to)) {
            failed.push(Failed { path: p.clone(), error: format!("{TWICE}{} is in the mods folder. Delete one of them, then switch it.", crate::xtra_bundle::stem_of(path)) });
            continue;
        }
        let kept = if overwrite && path.exists() { crate::xtra_lock::change(&[path]).and_then(|()| set_aside(path)) } else { Ok(None) };
        let r = match kept {
            Ok(kept) => one(path).map(|()| kept.clone()).inspect_err(|_| kept.iter().for_each(|(o, a)| { let _ = std::fs::rename(a, o); })),
            Err(e) => Err(e),
        };
        match r {
            Ok(kept) => {
                done.push((path.to_path_buf(), to));
                aside.extend(kept);
            }
            Err(e) if crate::xtra_lock::refused(&e) => {
                refusal = Some(e);
                break;
            }
            Err(error) => failed.push(Failed { path: p.clone(), error }),
        }
    }
    let Some(e) = refusal else {
        for (_, a) in aside {
            let _ = std::fs::remove_file(a); // replaced, as Settings allows
        }
        return Ok(failed);
    };
    // a moved file goes back under its old name unless the game could have loaded it by now, since the key that stopped the switch may have
    let mut stuck = Vec::new();
    for (d, to) in done.iter().rev() {
        if crate::xtra_lock::change(&[d]).is_err() || !back(d, to) {
            stuck.push(crate::xtra_dupes::bare_name(d));
        } else if let Some((o, a)) = aside.iter().find(|(o, _)| o == to) {
            let _ = std::fs::rename(a, o);
        }
    }
    Err(crate::xtra_lock::stayed(e, "These stayed switched", &stuck))
}

#[tauri::command]
pub async fn xtra_toggle_mods(mod_paths: Vec<String>, also: Option<Vec<String>>, window: tauri::Window, state: State<'_, Arc<Mutex<crate::AppState>>>) -> Result<Vec<Failed>, String> {
    let _mutation = crate::xtra_mutation::edit()?;
    crate::xtra_identity::upstream_guard()?;
    // the built-ins of the same selection (their own command switches them after): locked too, nothing switches
    crate::xtra_lock::change(&mod_paths.iter().chain(also.iter().flatten()).collect::<Vec<_>>())?;
    let state = state.inner().clone();
    let overwrite = state.lock().unwrap().allow_mod_overwrite;
    // many mods: off the async workers every other command shares
    crate::blocking(move || {
        let r = toggle_all(&mod_paths, |p| crate::toggle_one(p.to_string_lossy().into_owned(), &window, &state).map(|_| ()), overwrite, |p, to| {
        let back = put_back(p, to);
        if back {
            crate::move_details(&mut state.lock().unwrap(), to, p);
            crate::xtra_activity::record(if p.extension().is_some_and(|x| x == "pak") { "enable" } else { "disable" }, &[p.to_string_lossy().into_owned()], &[], "");
        }
        back
        });
        // toggle_one says its own failures, this one never reached it
        for f in r.iter().flatten().filter(|f| f.error.starts_with(TWICE)) {
            crate::toast_events::emit_toggle_failed(&window, &f.error);
        }
        r
    }).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_switch_can_return_its_real_path_and_only_its_own_rename() {
        use notify::{Event, event::{EventKind::Modify, ModifyKind::Name, RenameMode::{From, To}}};
        let d = tempfile::tempdir().unwrap();
        let from = d.path().join("X.pak.bak_repak");
        std::fs::write(&from, "").unwrap();
        std::fs::write(d.path().join("X.pak.utoc"), "").unwrap();
        let to = crate::toggle_file(&from, false).unwrap();
        assert_eq!(to, d.path().join("X.pak.pak"));
        assert_eq!(reply(false, to.clone(), None), false);
        assert_eq!(reply(true, to.clone(), Some(true)), serde_json::json!({"enabled":true,"path":to}));
        let a = Event::new(Modify(Name(From))).add_path(from.clone());
        let b = Event::new(Modify(Name(To))).add_path(to.clone());
        assert_eq!(single_rename(&[a.clone(), b.clone()]), Some([from.clone(), to.clone()]));
        assert_eq!(single_rename(&[a.clone()]), None);
        assert_eq!(single_rename(&[b.clone(), a.clone()]), None);
        assert_eq!(single_rename(&[a.clone(), b.clone(), Event::new(Modify(notify::event::ModifyKind::Any)).add_path(to)]), None);
        std::fs::write(from, "another copy").unwrap();
        assert_eq!(single_rename(&[a, b]), None);
    }
    use crate::xtra_lock::test::*;

    fn run(f: &Fake, names: &[&str]) -> Result<Vec<Failed>, String> {
        run_with(f, names, false)
    }
    fn run_with(f: &Fake, names: &[&str], overwrite: bool) -> Result<Vec<Failed>, String> {
        let paths: Vec<String> = names.iter().map(|n| f.p(n).to_string_lossy().into_owned()).collect();
        toggle_all(&paths, |p| crate::toggle_file(p, overwrite).map(|_| ()), overwrite, put_back)
    }

    #[test]
    fn one_loaded_member_refuses_the_whole_loadout() {
        let f = Fake::new(&["A_P.pak", "B_P.bak_repak", "Sub/C_P.pak", "Sub/C_P.utoc"]);
        let before = f.tree();
        f.loaded(&["Sub/C_P"]);
        let e = f.run(|| run(&f, &["A_P.pak", "B_P.bak_repak", "Sub/C_P.pak"])).unwrap_err();
        assert!(e.starts_with("[loaded] The game has C_P loaded: press F7 in the game"), "{e}");
        assert_eq!(f.tree(), before, "nothing was touched");
        f.state("mounted|");
        assert!(f.run(|| run(&f, &["A_P.pak"])).unwrap_err().starts_with("[game_running]"));
        assert_eq!(f.tree(), before);
        f.state("unmounted|end");
        assert!(f.run(|| run(&f, &["A_P.pak", "B_P.bak_repak", "Sub/C_P.pak"])).unwrap().is_empty());
        assert!(f.p("A_P.bak_repak").exists() && f.p("B_P.pak").exists() && f.p("Sub/C_P.bak_repak").exists());
    }

    #[test]
    fn the_toggle_key_pressed_part_way_puts_everything_back() {
        // asked for the set, then before each file: every point the press can fall at
        for checks in 1..4 {
            let f = Fake::new(&["A_P.pak", "B_P.bak_repak", "C_P.pak"]);
            let before = f.tree();
            pressed_after(&f, checks, &["C_P"], || {
                let e = run(&f, &["A_P.pak", "B_P.bak_repak", "C_P.pak"]).unwrap_err();
                assert!(e.contains("[loaded]") && e.contains("Nothing was changed"), "{checks}: {e}");
            });
            assert_eq!(f.tree(), before, "pressed after {checks} checks");
        }
    }

    #[test]
    fn the_undo_never_moves_a_mod_the_key_press_loaded() {
        let f = Fake::new(&["A_P.bak_repak", "B_P.bak_repak", "C_P.pak"]);
        pressed_after(&f, 3, &["A_P", "C_P"], || {
            let e = run(&f, &["A_P.bak_repak", "B_P.bak_repak", "C_P.pak"]).unwrap_err();
            assert!(e.ends_with("These stayed switched: A_P.") && !e.contains("Nothing was changed"), "{e}");
        });
        assert!(f.p("A_P.pak").exists(), "loaded by now, so it stays on and is named");
        assert!(f.p("B_P.bak_repak").exists() && f.p("C_P.pak").exists(), "the rest are back");
    }

    #[test]
    fn a_replaced_copy_comes_back_with_the_refusal() {
        let f = Fake::new(&["A_P.pak", "B_P.pak"]);
        std::fs::write(f.p("A_P.bak_repak"), "the other copy").unwrap();
        let before = f.tree();
        // set, A's own copy, A's rename, then B: pressed before B
        pressed_after(&f, 4, &["B_P"], || assert!(run_with(&f, &["A_P.pak", "B_P.pak"], true).unwrap_err().contains("Nothing was changed")));
        assert_eq!(f.tree(), before);
        f.state("unmounted|end");
        assert!(f.run(|| run_with(&f, &["A_P.pak", "B_P.pak"], true)).unwrap().is_empty());
        assert_eq!(f.tree().len(), 2, "the replaced copy is gone once the whole set is through");
    }

    #[test]
    fn an_off_pak_bak_repak_turns_on_as_a_mod_the_game_loads() {
        // an older Repak's off name, as a loadout switches it: on as X.pak beside its .utoc, then off as this app's own name
        let f = Fake::new(&["C.v2_P.pak.bak_repak", "C.v2_P.utoc", "C.v2_P.ucas", "D_P.pak"]);
        assert!(run(&f, &["C.v2_P.pak.bak_repak"]).unwrap().is_empty());
        assert!(f.p("C.v2_P.pak").exists() && f.p("C.v2_P.utoc").exists() && !f.p("C.v2_P.pak.bak_repak").exists());
        assert!(run(&f, &["C.v2_P.pak"]).unwrap().is_empty());
        assert!(f.p("C.v2_P.bak_repak").exists() && !f.p("C.v2_P.pak").exists());
        // the lock comes in between: it goes back to the very name it had
        let f = Fake::new(&["C_P.pak.bak_repak", "C_P.utoc", "D_P.pak"]);
        let before = f.tree();
        pressed_after(&f, 2, &["D_P"], || assert!(run(&f, &["C_P.pak.bak_repak", "D_P.pak"]).unwrap_err().contains("Nothing was changed")));
        assert_eq!(f.tree(), before);
        // an on and an off copy: refused, or the on one set aside when Settings lets a switch replace
        let f = Fake::new(&["C_P.pak.bak_repak", "C_P.pak"]);
        let failed = run(&f, &["C_P.pak.bak_repak"]).unwrap();
        assert!(failed.len() == 1 && failed[0].error.starts_with("Both an on and an off copy of C_P are"), "{failed:?}");
        assert_eq!(f.tree().len(), 2);
        std::fs::write(f.p("C_P.pak.bak_repak"), "the off copy").unwrap();
        assert!(run_with(&f, &["C_P.pak.bak_repak"], true).unwrap().is_empty());
        assert_eq!((f.tree().len(), std::fs::read_to_string(f.p("C_P.pak")).unwrap().as_str()), (1, "the off copy"));
    }

    #[test]
    fn the_undo_goes_by_where_the_switch_put_it() {
        // X.pak.pak as v1.0.2 turned it off, beside a mod X.pak that is on: back to its own name, X untouched
        let f = Fake::new(&["X.pak", "X.utoc", "X.pak.bak_repak", "X.pak.utoc", "X.pak.ucas", "D_P.pak"]);
        let before = f.tree();
        pressed_after(&f, 2, &["D_P"], || assert!(run(&f, &["X.pak.bak_repak", "D_P.pak"]).unwrap_err().contains("Nothing was changed")));
        assert_eq!(f.tree(), before);
        assert!(run(&f, &["X.pak.bak_repak"]).unwrap().is_empty());
        assert_eq!(std::fs::read_to_string(f.p("X.pak.pak")).unwrap(), "X.pak.bak_repak");
        assert_eq!(std::fs::read_to_string(f.p("X.pak")).unwrap(), "X.pak");
    }

    #[test]
    fn one_set_never_replaces_a_copy_it_just_switched() {
        let f = Fake::new(&["C_P.bak_repak", "c_p.pak.bak_repak"]); // the same file to Windows
        assert_eq!(run_with(&f, &["C_P.bak_repak", "c_p.pak.bak_repak"], true).unwrap().len(), 1);
        assert_eq!(f.tree().len(), 2);
        // both off copies of one mod in one loadout, with and without an on one, also when Settings lets a switch replace
        for on in [false, true] {
            let f = Fake::new(&["C_P.bak_repak", "C_P.pak.bak_repak", "D_P.pak"]);
            if on {
                std::fs::write(f.p("C_P.pak"), "the on copy").unwrap();
            }
            let before = f.tree();
            let failed = run_with(&f, &["C_P.bak_repak", "C_P.pak.bak_repak"], true).unwrap();
            assert!(failed.len() == 1 && failed[0].path.ends_with("C_P.pak.bak_repak") && failed[0].error.starts_with("More than one copy of C_P"), "{failed:?}");
            assert_eq!(std::fs::read_to_string(f.p("C_P.pak")).unwrap(), "C_P.bak_repak");
            assert!(f.p("C_P.pak.bak_repak").exists());
            // and a refusal after them puts back each one, the replaced copy too
            std::fs::rename(f.p("C_P.pak"), f.p("C_P.bak_repak")).unwrap();
            if on {
                std::fs::write(f.p("C_P.pak"), "the on copy").unwrap();
            }
            assert_eq!(f.tree(), before);
            // set, C's own copy, C's rename, then D: pressed before D
            pressed_after(&f, 3, &["D_P"], || assert!(run_with(&f, &["C_P.bak_repak", "C_P.pak.bak_repak", "D_P.pak"], true).unwrap_err().contains("Nothing was changed")));
            assert_eq!(f.tree(), before, "on {on}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_held_file_fails_alone_also_while_the_game_runs() {
        use std::os::windows::fs::OpenOptionsExt;
        let f = Fake::new(&["A_P.pak", "B_P.pak", "C_P.pak"]);
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(f.p("B_P.pak")).unwrap();
        let r = with(vec![Game { bypass: true, ..f.game.clone() }], || run(&f, &["A_P.pak", "B_P.pak", "C_P.pak"])).unwrap();
        drop(held);
        assert_eq!(r.len(), 1);
        assert!(f.p("A_P.bak_repak").exists() && f.p("B_P.pak").exists() && f.p("C_P.bak_repak").exists());
    }

    #[test]
    fn a_mod_that_is_gone_fails_alone() {
        let f = Fake::new(&["A_P.pak"]);
        let failed = run(&f, &["Gone_P.pak", "A_P.pak"]).unwrap();
        assert_eq!(failed.len(), 1);
        assert!(failed[0].path.ends_with("Gone_P.pak") && f.p("A_P.bak_repak").exists());
    }
}
