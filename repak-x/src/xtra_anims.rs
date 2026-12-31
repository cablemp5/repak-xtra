//! repakxtra: an emote cooked before a game update that inserts properties stops playing and crashes the game
//! its layout is read from the file, not its date; each mod is read once per file, decoder, mappings and game build

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::xtra_old_layout::ANIMATIONS;
use crate::xtra_vfx::files_id;
use crate::AppState;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub(crate) struct Done {
    /// the mod's files as they were read (xtra_vfx.rs files_id)
    files: String,
    parser: String,
    usmap: String,
    /// how many of its animations are in an older layout
    old: usize,
    /// some of the others could not be told: `old` holds, and the next scan reads the mod again
    #[serde(default)]
    partial: bool,
    /// when it was read (Unix seconds)
    #[serde(default)]
    read: u64,
}

pub(crate) fn store() -> PathBuf {
    crate::app_dir().join("repakxtra-anim-checked.json")
}

pub(crate) fn load_done() -> HashMap<String, Done> {
    crate::xtra_datadir::read_store(&store()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save(all: &HashMap<String, Done>) {
    let (store, tmp) = (store(), store().with_extension("json.tmp"));
    if let Err(e) = std::fs::write(&tmp, serde_json::to_string(all).unwrap_or_default()).and_then(|_| std::fs::rename(&tmp, &store)) {
        log::warn!("[anims] could not save what was read: {e}");
    }
}

/// Every record, with these mods' animations all in today's layout, each by its files before they were read.
pub(crate) fn with_current(mods: Vec<(PathBuf, String)>, id: &str) -> HashMap<String, Done> {
    let (mut all, parser) = (load_done(), crate::xtra_vfx::parser_id());
    all.extend(mods.into_iter().map(|(utoc, files)| (crate::xtra_broken::decoder_key(&utoc, id), Done { files, parser: parser.into(), usmap: id.into(), old: 0, partial: false, read: crate::xtra_mesh::now() })));
    all
}

/// this decoder's count for this game and mappings, else its newest older one: layouts only move forward
pub(crate) fn found(all: &HashMap<String, Done>, utoc: &Path, id: &str) -> usize {
    let Some(files) = files_id(utoc) else { return 0 };
    let parser = crate::xtra_vfx::parser_id();
    match all.get(&crate::xtra_broken::decoder_key(utoc, id)).filter(|d| d.files == files && d.parser == parser) {
        Some(d) => d.old,
        None => found_in(all, &crate::xtra_broken::checked_key(utoc), &files, parser),
    }
}

/// Whether this decoder found any of the mod's animations old in this game with these mappings, None when it did not tell.
pub(crate) fn told(all: &HashMap<String, Done>, utoc: &Path, id: &str) -> Option<bool> {
    let d = all.get(&crate::xtra_broken::decoder_key(utoc, id))?;
    (files_id(utoc)? == d.files && d.parser == crate::xtra_vfx::parser_id() && (d.old > 0 || !d.partial)).then_some(d.old > 0)
}

/// The saved mappings and the game a scan reads with, as its records are kept.
pub(crate) fn scan_id(paks: &Path) -> Option<String> {
    Some(scan_id_in(&crate::xtra_layout::usmap_id(), &crate::xtra_vfx::build_hash(paks)?))
}

pub(crate) fn scan_id_in(mappings: &str, build: &str) -> String {
    format!("{mappings}|{build}")
}

fn found_in(all: &HashMap<String, Done>, key: &str, files: &str, parser: &str) -> usize {
    let of_mod = || all.iter().filter(|(k, d)| k.strip_prefix(key).is_some_and(|rest| rest.starts_with('|')) && d.files == files).map(|(_, d)| d);
    // the newest reading: one that found none takes an older finding back, whatever it was read with
    of_mod().max_by_key(|d| (d.parser == parser, d.read)).map_or(0, |d| d.old)
}

/// The animations among a mod's `files`, by its container's classes. None when those could not be read (not known).
fn animations(files: &[String], listing: Option<Vec<(String, String, String)>>) -> Option<Vec<String>> {
    // whatever its stale check said (0029): the classes are what this reads
    let listing = listing.filter(|l| crate::xtra_uat_cli::classes_named(l))?;
    let anims: HashSet<String> = listing.iter().filter(|(_, class, _)| ANIMATIONS.is(class)).map(|(p, ..)| crate::xtra_broken::match_key(p)).collect();
    Some(files.iter().filter(|f| crate::xtra_broken::is_package(f) && anims.contains(&crate::xtra_broken::match_key(f))).cloned().collect())
}

/// How many of `anims` (files of the mod at `utoc`) are in an older layout, and what could not be told. An error when any of them could not be read.
async fn check(paks: &Path, usmap: &str, utoc: &Path, anims: &[String], work: &Path) -> Result<(usize, Option<String>), String> {
    let game = paks.to_string_lossy().to_string();
    let rels: Vec<String> = anims.iter().map(|f| crate::xtra_unjudged::written_rel(&crate::xtra_niagara::package_rel(f))).collect();
    let x = work.join("mod");
    let _ = std::fs::remove_dir_all(work);
    let req = crate::vfx_updater::uasset_tool::VfxUatRequest {
        action: "extract_iostore_legacy",
        game_paks: Some(game.clone()),
        mod_path: Some(utoc.to_string_lossy().to_string()),
        output_path: Some(x.to_string_lossy().to_string()),
        filter_patterns: Some(rels.iter().map(|r| crate::xtra_niagara::filter_of(r)).collect()),
        with_deps: Some(false),
        unnamed: true, // an emote's notifies may be of classes the game dropped: xtra_old_layout.rs looks for the animation's own
        ..Default::default()
    };
    let r = crate::vfx_updater::uasset_tool::run_vfx_uat_request(Path::new(""), &req).await?;
    if !r.success {
        return Err(r.message);
    }
    crate::xtra_old_layout::in_older_layout(&game, usmap, &x, &rels, &work.join("older"), &ANIMATIONS, false).await.map(|(old, untold)| (old.len(), untold))
}

/// reads the animations of mods not yet read and returns the count; usmap must match the game
pub(crate) async fn scan(app: &tauri::AppHandle, mod_paths: &[String], paks: &Path, usmap: &str, state: &Arc<Mutex<AppState>>) -> Result<usize, String> {
    let Some(id) = scan_id(paks) else { return Ok(0) };
    let parser = crate::xtra_vfx::parser_id();
    let mut all = load_done();
    let mut todo = Vec::new();
    let mod_paths = &crate::xtra_vfx::with_work(mod_paths.to_vec(), |path| {
        let utoc = crate::xtra_bundle::companion(path, "utoc");
        let current = |files: &String| all.get(&crate::xtra_broken::decoder_key(&utoc, &id)).is_some_and(|d| d.files == *files && d.parser == parser && d.usmap == id && !d.partial);
        files_id(&utoc).is_some_and(|f| !current(&f))
            && crate::compute_mod_details(&path.to_path_buf(), state).is_ok_and(|d| !d.unread() && d.files.iter().any(|f| crate::xtra_broken::is_package(f) && crate::xtra_broken::is_animation(&crate::xtra_broken::match_key(f))))
    });
    for p in mod_paths {
        if crate::xtra_vfx::held() {
            crate::xtra_vfx::note_stopped();
            break;
        }
        let path = PathBuf::from(p);
        if crate::xtra_builtins::in_folder(&path) {
            continue; // built-ins: xtra_builtins judges them by the game build they were made for, never these checks
        }
        let utoc = crate::xtra_bundle::companion(&path, "utoc");
        let Some(files) = files_id(&utoc) else { continue };
        let key = crate::xtra_broken::decoder_key(&utoc, &id);
        let miss = match all.get(&key) {
            Some(d) if d.files == files && d.parser == parser && d.usmap == id && !d.partial => continue,
            Some(d) if d.partial => "animation-partial",
            Some(_) => "animation-stale",
            None => "animation-key-absent",
        };
        let (st, pc) = (state.clone(), path.clone());
        let details = crate::xtra_vfx::unless_held(tauri::async_runtime::spawn_blocking(move || crate::compute_mod_details(&pc, &st).ok())).await;
        let Some(d) = details.and_then(|r| r.ok().flatten()).filter(|d| !d.unread()) else { continue };
        if d.files.iter().any(|f| crate::xtra_broken::is_package(f) && crate::xtra_broken::is_animation(&crate::xtra_broken::match_key(f))) {
            todo.push((path, utoc, files, key, d.files, !d.unlisted, miss));
        }
    }
    let (total, mut n) = (todo.len(), 0);
    let work = crate::xtra_vfx::run_work_dir("xanims")?;
    for (i, (path, utoc, files, key, inside, whole, miss)) in todo.into_iter().enumerate() {
        // asked only before the tool runs: a mod with nothing to read never counts as work left
        if !crate::xtra_vfx::background_may_run() {
            break;
        }
        crate::xtra_broken::scan_progress(app, "meshes", i, total, &path);
        let (u, pk) = (utoc.clone(), paks.to_path_buf());
        let (asked, gone) = crate::xtra_uat_cli::asked();
        let listing = crate::xtra_vfx::unless_stopped(tauri::async_runtime::spawn_blocking(move || crate::xtra_uat_cli::listing_until(&u, &pk, &|| gone() || !crate::xtra_vfx::background_may_run()))).await;
        drop(asked);
        let Some(listing) = listing.and_then(|r| r.ok().flatten()) else { break };
        let listed: HashSet<String> = listing.iter().flatten().map(|(p, ..)| crate::xtra_broken::match_key(p)).collect();
        let Some(anims) = animations(&inside, listing) else { continue }; // its classes could not be read: tried again by the next scan
        // one by its name and place that the container does not list is in a hybrid mod's .pak half: not read here, so not told
        let apart = inside.iter().any(|f| {
            let key = crate::xtra_broken::match_key(f);
            crate::xtra_broken::is_package(f) && crate::xtra_broken::is_animation(&key) && !listed.contains(&key)
        });
        let apart = (apart || !whole || !crate::xtra_vfx::pak_listed(&utoc)).then(|| "some of its animations are in its .pak, or it could not be listed".to_string());
        let old = if anims.is_empty() {
            Ok((0, None))
        } else {
            let read = uasset_toolkit::trace::scan(&utoc, miss, check(paks, usmap, &utoc, &anims, &work));
            let Some(r) = crate::xtra_vfx::unless_stopped(read).await else { break };
            r
        };
        match old {
            Ok(_) if scan_id(paks).as_ref() != Some(&id) => break, // the next scan reads the rest
            // of the files it read, never of what came in meanwhile
            Ok((old, mut untold)) if files_id(&utoc).as_ref() == Some(&files) => {
                untold = untold.or(apart);
                log::info!("[anims] {}: {old} of {} in an older layout", path.display(), anims.len());
                all.insert(key, Done { files, parser: parser.to_string(), usmap: id.clone(), old, partial: untold.is_some(), read: crate::xtra_mesh::now() });
                if let Some(e) = untold { log::warn!("[anims] {}: {e}", path.display()); }
                save(&all);
                n += 1;
            }
            Ok(_) => {}
            Err(e) => log::warn!("[anims] {}: {e}", path.display()), // tried again by the next scan
        }
    }
    crate::xtra_vfx::drop_work(work);
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_packages_of_an_animation_class_are_animations() {
        let files: Vec<String> = ["Marvel/Content/Marvel/Characters/1026/Animations/Emote_A.uasset", "Marvel/Content/Marvel/Characters/1026/Animations/Emote_A.uexp",
            "Marvel/Content/Marvel/Characters/1026/Animations/T_Prop_D.uasset", "Marvel/Content/Marvel/Characters/1026/Animations/Prop_Skeleton.uasset", "Marvel/Content/Own/T_Generic_MT.uasset", "Marvel/Content/Own/Dance.uasset"].map(String::from).to_vec();
        let line = |p: &str, c: &str| (format!("../../../{p}"), c.to_string(), String::new());
        let listing = vec![line(&files[0], "AnimSequence"), line(&files[2], "Texture2D"), line(&files[3], "Skeleton"), line(&files[4], "Texture2D"), line(&files[5], "AnimMontage")];
        assert_eq!(animations(&files, Some(listing.clone())), Some(vec![files[0].clone(), files[5].clone()]), "by class, wherever it sits");
        assert_eq!(animations(&files, None), None, "could not be listed: not known");
        assert_eq!(animations(&files, Some(vec![line(&files[0], "unknown")])), None, "no class names: not known");
        let unsure = listing.iter().cloned().map(|(p, c, _)| (p, c, "unsure".to_string())).collect();
        assert_eq!(animations(&files, Some(unsure)), Some(vec![files[0].clone(), files[5].clone()]), "a stale check that could not be made: the classes are known");
    }

    #[test]
    fn a_finding_is_of_these_files_and_this_decoder() {
        let done = |files: &str, parser: &str, old| Done { files: files.into(), parser: parser.into(), usmap: "u".into(), old, partial: false, read: old as u64 };
        let all: HashMap<String, Done> = [("m/a_p.utoc|u1".to_string(), done("f1", "p", 2)), ("m/a_p.utoc|u2".to_string(), done("f1", "p", 0)), ("m/a_p2.utoc|u1".to_string(), done("f1", "p", 9))].into();
        assert_eq!(found_in(&all, "m/a_p.utoc", "f1", "p"), 2, "the newest reading's");
        assert_eq!(found_in(&all, "m/a_p.utoc", "f2", "p"), 0, "replaced since");
        assert_eq!(found_in(&all, "m/a_p.utoc", "f1", "q"), 2, "another decoder's finding holds until this one has read the mod (an app update)");
        let mut own = all.clone();
        own.insert("m/a_p.utoc|u3".into(), Done { read: 9, ..done("f1", "q", 0) });
        assert_eq!(found_in(&own, "m/a_p.utoc", "f1", "q"), 0, "then its own answer counts");
        own.insert("m/a_p.utoc|u4".into(), Done { read: 5, ..done("f1", "q", 3) });
        assert_eq!(found_in(&own, "m/a_p.utoc", "f1", "q"), 0, "a newer reading took an older finding back");
    }
}
