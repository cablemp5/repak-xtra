//! repakxtra: mesh mods against the game's current skeletons. A skeletal mesh is bound to its skeleton's bones, and a
//! mesh with bones its skeleton does not have can crash the game when it loads. When the game rebuilt a mod's mesh
//! skeleton after the mod was made (3962284 rebuilt Black Panther's default ones), the background scan reads the mod's
//! mesh (its bone count, UAssetTool's skeletal_mesh_info) and the game's current skeleton (its bone tree) once per mod
//! file and game update. Only more bones than the skeleton has flags it: a rebuilt skeleton alone flagged 24 default
//! skin swaps here that work (2026-10-31). Kept in repakxtra-mesh-checked.json; xtra_broken.rs turns a finding into May
//! crash.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::AppState;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub(crate) struct Done {
    size: u64,
    modified: u64,
    game: u64,
    #[serde(default)]
    parser: String,
    /// the May crash reason, None when every mesh fits its skeleton
    reason: Option<String>,
    /// the game's skeletons its meshes are bound to (package paths): while the game leaves them alone the answer holds
    #[serde(default)]
    bound: Option<Vec<String>>,
}

pub(crate) fn store() -> PathBuf {
    crate::app_dir().join("repakxtra-mesh-checked.json")
}

pub(crate) fn load_done() -> HashMap<String, Done> {
    std::fs::read_to_string(store()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// What the scan found for the mod at `utoc` as it is now, in this game: Some(reason) when a mesh has more bones than
/// its skeleton, None when it fits or was not checked.
pub(crate) fn found_now(all: &HashMap<String, Done>, utoc: &Path, game_updated: u64) -> Option<String> {
    record(all, utoc).filter(|d| game_updated <= d.game).and_then(|d| d.reason.clone())
}

/// This decoder's record for the mod at `utoc` as the file it is now, whatever game it was for.
fn record<'a>(all: &'a HashMap<String, Done>, utoc: &Path) -> Option<&'a Done> {
    let parser = crate::xtra_vfx::parser_id();
    crate::xtra_broken::record_of(all, utoc, parser).filter(|d| crate::xtra_broken::file_stamp(utoc) == Some((d.size, d.modified)) && d.parser == parser)
}

fn checked(all: &HashMap<String, Done>, utoc: &Path, game_updated: u64) -> bool {
    record(all, utoc).is_some_and(|d| game_updated <= d.game)
}

/// The bone count UAssetTool's skeletal_mesh_info prints for a mesh (`Bone Count: 302`).
fn bone_count(info: &str) -> Option<usize> {
    info.lines().find_map(|l| l.trim().strip_prefix("Bone Count:")).and_then(|n| n.trim().parse().ok())
}

/// A skeleton's bone count: its BoneTree's entries (one per bone).
fn skeleton_bones(j: &serde_json::Value) -> Option<usize> {
    j["Exports"].as_array()?.iter().flat_map(|e| e["Data"].as_array().into_iter().flatten()).find(|p| p["Name"] == "BoneTree").and_then(|p| p["Value"].as_array()).map(Vec::len)
}

/// The package of the skeleton a mesh is bound to, as skeletal_mesh_info prints it (`Skeleton Package: /Game/...`, UAssetTool patch
/// 0026), as the extract writes it. None from a command line without the patch.
fn skeleton_of(info: &str) -> Option<String> {
    let p = info.lines().find_map(|l| l.trim().strip_prefix("Skeleton Package:"))?.trim().trim_start_matches('/');
    (!p.is_empty()).then(|| crate::xtra_unjudged::written_rel(p))
}

/// What a mod's meshes say: `over` (the ones with more bones than their skeleton) wins, then one that could not be compared
/// makes the mod not known (an error, tried again by the next scan), and only all of them compared is "they fit". Pure.
fn said(over: &[String], unread: usize) -> Result<Option<String>, String> {
    if !over.is_empty() {
        return Ok(Some(format!("A game update rebuilt the skeleton this mod's mesh is bound to, and the mesh has bones it no longer has ({}). The game can crash loading it. Turn it off until its author updates it.", over.join(", "))));
    }
    if unread > 0 { Err(format!("{unread} of its meshes or their skeletons could not be read")) } else { Ok(None) }
}

/// The meshes of the mod at `utoc` (`meshes`: package paths without extension) checked against the skeletons they are bound to.
/// `own`: the mod's packages (match_key). A mesh bound to a skeleton the mod brings itself (a prop with a rig of its own) is the
/// mod's business, whatever the game's skeleton of that name looks like. More bones than the game's skeleton has is a finding only
/// when an older copy of that skeleton (an earlier container's) had enough: a game update took bones away. A swap with a few
/// bones of its author's own has more all the time, and works. Also the game's skeletons it compared.
async fn check_mod(paks: &Path, usmap: &str, utoc: &Path, meshes: &[String], own: &std::collections::HashSet<String>, work: &Path, vanilla: &Path) -> Result<(Option<String>, Vec<String>), String> {
    let cli = crate::xtra_uat_cli::cli().ok_or("UAssetTool's command line is not there")?;
    let mx = work.join("mod");
    let _ = std::fs::remove_dir_all(work);
    let req = crate::vfx_updater::uasset_tool::VfxUatRequest {
        action: "extract_iostore_legacy",
        game_paks: Some(paks.to_string_lossy().to_string()),
        mod_path: Some(utoc.to_string_lossy().to_string()),
        output_path: Some(mx.to_string_lossy().to_string()),
        filter_patterns: Some(meshes.iter().map(|r| crate::xtra_niagara::tail_filter(r)).collect()),
        with_deps: Some(false),
        ..Default::default()
    };
    let r = crate::vfx_updater::uasset_tool::run_vfx_uat_request(Path::new(""), &req).await?;
    if !r.success {
        return Err(r.message);
    }
    // each mesh's bones and the skeleton it names. One that cannot be read never ends the check: another may have too many
    let (mut bound, mut unread) = (Vec::new(), 0);
    for mesh in meshes {
        let mut cmd = std::process::Command::new(&cli);
        cmd.arg("skeletal_mesh_info").arg(mx.join(format!("{mesh}.uasset"))).arg(usmap);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000 | 0x0000_4000); // no window, below normal priority
        }
        let info = crate::xtra_uat_cli::output(cmd).await.map(|o| String::from_utf8_lossy(&o).to_string()).unwrap_or_default();
        match (bone_count(&info), skeleton_of(&info)) {
            (Some(_), Some(skel)) if own.contains(&crate::xtra_broken::match_key(&format!("{skel}.uasset"))) => log::info!("[mesh] {mesh}: bound to the mod's own {skel}"),
            (Some(needs), Some(skel)) => bound.push((mesh, needs, skel)),
            _ => unread += 1,
        }
    }
    // the game's skeletons: decoded once per game build and USMAP, kept for every mod that uses them (xtra_niagara.rs)
    let mut skeletons: Vec<String> = bound.iter().map(|(.., s)| s.clone()).collect();
    skeletons.sort();
    skeletons.dedup();
    let (_, gj) = crate::xtra_niagara::game_copies(&paks.to_string_lossy(), usmap, &skeletons, work, vanilla, &crate::vfx_updater::progress::NoOpProgressSink).await?;
    let mut over = Vec::new();
    for (mesh, needs, skel) in &bound {
        let Some(have) = crate::xtra_niagara::read_json(&gj.join(format!("{skel}.json"))).ok().as_ref().and_then(skeleton_bones) else {
            unread += 1;
            continue;
        };
        log::info!("[mesh] {mesh}: {needs} bones, the game's {skel} {have}");
        if *needs <= have {
            continue;
        }
        match had_once(paks, usmap, skel, *needs, work).await {
            Some(true) => over.push(format!("{} has {needs} bones and the game's skeleton {have}", mesh.rsplit('/').next().unwrap_or(mesh))),
            Some(false) => {}
            None => unread += 1,
        }
    }
    said(&over, unread).map(|r| (r, skeletons))
}

/// Whether an older copy of the game's skeleton `skel`, in a container of its own, had `needs` bones or more. None when a copy that
/// may have had them could not be read.
async fn had_once(paks: &Path, usmap: &str, skel: &str, needs: usize, work: &Path) -> Option<bool> {
    let key = crate::xtra_broken::match_key(&format!("{skel}.uasset"));
    let newest = crate::xtra_broken::package_build(paks, &key)?;
    let beside = paks.parent().map(|c| c.join(".repakxtra-check"));
    let bases: Vec<PathBuf> = [Some(work.to_path_buf()), beside.clone()].into_iter().flatten().collect();
    // the containers of before the newest copy: the base chunks (0), and the patches older than its own
    let older: Vec<PathBuf> = crate::xtra_broken::game_containers(paks).into_iter().map(|c| c.0)
        .filter(|c| crate::xtra_broken::container_cl(c).unwrap_or(0) < newest && !c.file_stem().is_some_and(|s| s.eq_ignore_ascii_case("global"))).collect();
    let mut all_read = true;
    let mut had = false;
    for (i, c) in older.iter().enumerate() {
        match bones_in(c, usmap, skel, &bases, &work.join(format!("older{i}"))).await {
            Ok(n) => had = n.is_some_and(|n| n >= needs),
            Err(e) => {
                log::warn!("[mesh] {skel} in {}: {e}", c.display());
                all_read = false;
            }
        }
        if had {
            break;
        }
    }
    if let Some(b) = beside {
        let _ = std::fs::remove_dir(b); // only when nothing else uses it
    }
    if had { Some(true) } else { all_read.then_some(false) }
}

/// The bones of the skeleton `skel` as the one container holds it, None when it does not hold it.
async fn bones_in(container: &Path, usmap: &str, skel: &str, bases: &[PathBuf], work: &Path) -> Result<Option<usize>, String> {
    let dir = crate::xtra_vfx_check::alone(container, bases, "older-skeleton").ok_or("it could not be linked")?;
    let (out, json) = (work.join("out"), work.join("json"));
    let req = crate::vfx_updater::uasset_tool::VfxUatRequest {
        action: "extract_iostore_legacy",
        game_paks: Some(dir.to_string_lossy().to_string()),
        output_path: Some(out.to_string_lossy().to_string()),
        filter_patterns: Some(vec![crate::xtra_niagara::filter_of(skel)]),
        with_deps: Some(false),
        ..Default::default()
    };
    let r = crate::vfx_updater::uasset_tool::run_vfx_uat_request(Path::new(""), &req).await;
    let _ = std::fs::remove_dir_all(&dir);
    let r = r?;
    if !r.success {
        return Err(r.message);
    }
    if !out.join(format!("{skel}.uasset")).is_file() {
        return Ok(None);
    }
    let only = work.join("only");
    crate::xtra_niagara::stage(&out, &only, &[skel.to_string()], true)?;
    crate::xtra_niagara::to_json(usmap, &only, &json, &crate::vfx_updater::progress::NoOpProgressSink).await?;
    let j = crate::xtra_niagara::read_json(&json.join(format!("{skel}.json")))?;
    skeleton_bones(&j).map(Some).ok_or_else(|| "its bones could not be read".into())
}

static SCAN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Checks the mesh mods among `mod_paths` whose skeleton the game rebuilt since they were made, once per file and game
/// update, and returns how many it checked. Steps aside like every background scan (xtra_vfx.rs background_may_run).
#[tauri::command]
pub async fn xtra_mesh_scan(app: tauri::AppHandle, mod_paths: Vec<String>, state: State<'_, Arc<Mutex<AppState>>>) -> Result<usize, String> {
    let (state, to) = (state.inner().clone(), app.clone());
    crate::xtra_vfx::answered(to, async move {
    let Some(_one) = crate::xtra_vfx::turn(&SCAN).await else {
        crate::xtra_vfx::note_stopped();
        return Ok(0);
    };
    let mods_dir = state.lock().unwrap().game_path.clone();
    let Some(paks) = crate::xtra_broken::paks_dir(&mods_dir) else { return Ok(0) };
    // only reading meshes needs the USMAP to match the game: earlier answers carry over without it
    let Some(usmap) = crate::vfx_updater::commands::saved_usmap_path() else { return Ok(0) };
    let reads = crate::xtra_niagara::usmap_matches(&usmap, &paks);
    let game = crate::xtra_broken::game_updated(&mods_dir);
    let vanilla = crate::xtra_vfx::vanilla_dir(&paks.to_string_lossy(), &usmap);
    let parser = crate::xtra_vfx::parser_id();
    let mut all = load_done();
    let mut n = 0;
    let listed = mod_paths.clone();
    // First the mods with work left (cheap: file dates, cached details, the game's asset list), so the progress counts
    // those and not the list
    let mut todo = Vec::new();
    for p in mod_paths {
        if crate::xtra_vfx::held() {
            crate::xtra_vfx::note_stopped();
            break;
        }
        let path = PathBuf::from(&p);
        if crate::xtra_builtins::in_folder(&path) {
            continue; // built-ins: xtra_builtins judges them by the game build they were made for, never these checks
        }
        let utoc = crate::xtra_bundle::companion(&path, "utoc");
        if checked(&all, &utoc, game) {
            continue;
        }
        let Some((size, modified)) = crate::xtra_broken::file_stamp(&utoc) else { continue };
        let earlier = record(&all, &utoc).cloned();
        let (st, pc, pk) = (state.clone(), path.clone(), paks.clone());
        let Some(looked) = crate::xtra_vfx::unless_held(tauri::async_runtime::spawn_blocking(move || {
            let d = crate::compute_mod_details(&pc, &st).ok()?;
            // an update the Mod Updater made carries the original's meshes as they were: its stamp says nothing about them,
            // so they are compared with every skeleton the game rebuilt
            let made = if crate::xtra_stamp::of(&pc).is_some() { 0 } else { modified };
            // a record from an earlier game still holds when no skeleton its meshes are bound to was rebuilt since
            let kept = earlier.filter(|e| e.bound.as_ref().is_some_and(|b| crate::xtra_broken::untouched_since(&pk, &b.iter().map(|s| format!("{s}.uasset")).collect::<Vec<_>>(), e.game)) && crate::xtra_broken::meshes_with_rebuilt_skeleton(&pk, &d.files, e.game).is_empty());
            let own: std::collections::HashSet<String> = d.files.iter().filter(|f| crate::xtra_broken::is_package(f)).map(|f| crate::xtra_broken::match_key(f)).collect();
            Some((crate::xtra_broken::meshes_with_rebuilt_skeleton(&pk, &d.files, made), kept, own))
        }))
        .await else { continue };
        let (meshes, kept, own) = looked.ok().flatten().unwrap_or_default();
        if let Some(e) = kept {
            all.insert(crate::xtra_broken::decoder_key(&utoc, parser), Done { game, ..e });
            n += 1; // the Library reads the verdicts again: a carried finding shows only then
            continue;
        }
        if !meshes.is_empty() {
            todo.push((p, path, utoc, size, modified, meshes, own));
        }
    }
    let _ = std::fs::write(store(), serde_json::to_string(&all).unwrap_or_default()); // the records carried to this game
    if !reads {
        return Ok(n); // the rest is read once the USMAP matches the game
    }
    let total = todo.len();
    let work = crate::xtra_vfx::run_work_dir("xmesh")?;
    for (i, (p, path, utoc, size, modified, meshes, own)) in todo.into_iter().enumerate() {
        // asked only before the tool runs: a mod with nothing to read never counts as work left
        if !crate::xtra_vfx::background_may_run() {
            break;
        }
        crate::xtra_broken::scan_progress(&app, "meshes", i, total, &path);
        let Some(outcome) = crate::xtra_vfx::unless_stopped(check_mod(&paks, &usmap, &utoc, &meshes, &own, &work, &vanilla)).await else { break };
        match outcome {
            Ok((reason, bound)) => {
                all.insert(crate::xtra_broken::decoder_key(&utoc, parser), Done { size, modified, game, parser: parser.to_string(), reason, bound: Some(bound) });
                let _ = std::fs::write(store(), serde_json::to_string(&all).unwrap_or_default());
                n += 1;
            }
            Err(e) => log::warn!("[mesh] {p}: {e}"), // tried again by the next scan
        }
    }
    crate::xtra_vfx::drop_work(work);
    // and the animations, by the same list: what the mods that are on need before a play session
    Ok(n + crate::xtra_anims::scan(&app, &listed, &paks, &usmap, &state).await?)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On a PC with the game and the mods (--ignored --nocapture): each named mod's meshes against the game's skeletons.
    #[tokio::test]
    #[ignore]
    async fn real_mesh_mods() {
        let paks = PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\MarvelRivals\MarvelGame\Marvel\Content\Paks");
        let usmap = crate::vfx_updater::commands::saved_usmap_path().expect("a saved USMAP");
        for name in ["GalacticClawDefaultSwap_9999999_P", "JackedVoidPantherV2Mesh_9999999_P"] {
            let utoc = paks.join("~mods").join(format!("{name}.utoc"));
            let files: Vec<String> = crate::utoc_utils::try_read_utoc(&utoc).unwrap().into_iter().map(|e| e.file_path).collect();
            let meshes = crate::xtra_broken::meshes_with_rebuilt_skeleton(&paks, &files, 0);
            let t = std::time::Instant::now();
            let vanilla = crate::xtra_vfx::vanilla_dir(&paks.to_string_lossy(), &usmap);
            let own = files.iter().map(|f| crate::xtra_broken::match_key(f)).collect();
            let r = check_mod(&paks, &usmap, &utoc, &meshes, &own, &std::env::temp_dir().join("repakxtra-mesh-test"), &vanilla).await;
            println!("{name}: {meshes:?} -> {r:?} in {:?}", t.elapsed()); // Err when nothing was compared
        }
    }

    #[test]
    fn bones_are_read_from_the_mesh_info_and_the_skeletons_bone_tree() {
        assert_eq!(bone_count("  === Reference Skeleton ===\n    Bone Count: 302\n    RefBonePose Count: 302"), Some(302));
        assert_eq!(bone_count("no mesh here"), None);
        let j = serde_json::json!({ "Exports": [{ "Data": [{ "Name": "BoneTree", "Value": [{}, {}, {}] }, { "Name": "Sockets", "Value": [] }] }] });
        assert_eq!(skeleton_bones(&j), Some(3));
    }

    #[test]
    fn a_mesh_is_compared_with_the_skeleton_it_names() {
        let info = |line: &str| format!("  === Reference Skeleton ===\n    Bone Count: 41\n{line}    RefBonePose Count: 41\n    Skeleton: ObjectPropertyData");
        assert_eq!(skeleton_of(&info("    Skeleton Package: /Game/Marvel/Characters/1026/Animations/WP_Ring_Rig_Skeleton\n")).as_deref(), Some("Marvel/Content/Marvel/Characters/1026/Animations/WP_Ring_Rig_Skeleton"));
        assert_eq!(skeleton_of(&info("    Skeleton Package: /MarvelGAS/Marvel/X_Skeleton\n")).as_deref(), Some("Marvel/Plugins/MarvelGAS/Content/Marvel/X_Skeleton"));
        assert_eq!(skeleton_of(&info("")), None, "an older command line does not say: not known");
    }

    #[test]
    fn meshes_that_fit_never_speak_for_one_that_could_not_be_read() {
        assert_eq!(said(&[], 0), Ok(None));
        assert!(said(&[], 1).is_err(), "not known: not saved, tried again");
        let over = ["SK_A has 302 bones and the game's skeleton 300".to_string()];
        assert!(said(&over, 0).unwrap().is_some() && said(&over, 1).unwrap().is_some(), "one with too many bones is found whatever the others say");
    }
}
