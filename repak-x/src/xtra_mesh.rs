//! repakxtra: mesh mods against the game's current skeletons. A skeletal mesh is bound to a skeleton's bones, and a mesh with
//! bones a game update took out of its skeleton can crash the game when it loads (3962284 rebuilt Black Panther's default
//! ones). The background scan reads each of a mod's meshes (its bones by name, and the skeleton it names: UAssetTool's
//! batch_bones) and the game's current copy of that skeleton, once per mod file and game update. A bone the skeleton lacks is a
//! finding only when an older copy of the skeleton, in an earlier container of the game, has it: a swap with bones of its
//! author's own lacks those in every copy, and works. A mesh bound to a skeleton the mod brings itself (a prop with a rig of its
//! own) is the mod's business. No dates: a copied mod and a reinstalled game have new ones. Kept in
//! repakxtra-mesh-checked-v2.json. xtra_broken.rs turns a finding into May crash.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::vfx_updater::uasset_tool::{run_vfx_uat_request, VfxUatRequest};
use crate::xtra_vfx::files_id;
use crate::AppState;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub(crate) struct Done {
    /// the mod's files as they were read (xtra_vfx.rs files_id)
    #[serde(default)]
    files: String,
    /// the game they were read in (xtra_vfx.rs build_hash)
    #[serde(default)]
    build: String,
    #[serde(default)]
    parser: String,
    /// the May crash reason, None when every mesh fits its skeleton
    reason: Option<String>,
    /// the game's skeletons its meshes are bound to, and where the game had each (xtra_broken.rs package_state): while that is the same
    /// the answer holds in another game build
    #[serde(default)]
    skeletons: Option<Vec<(String, (u64, u64))>>,
    /// the bones a game update took, "<skeleton>|<bone>|<the older container that had it>": history, for when that container is gone (a
    /// season update writes the base chunks anew)
    #[serde(default)]
    taken: Vec<String>,
    /// when it was read (Unix seconds)
    #[serde(default)]
    read: u64,
}

pub(crate) fn store() -> PathBuf {
    crate::app_dir().join("repakxtra-mesh-checked-v2.json") // v2: by bone names, the count rule's answers are none
}

pub(crate) fn load_done() -> HashMap<String, Done> {
    std::fs::read_to_string(store()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub(crate) fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn save(all: &HashMap<String, Done>) {
    let tmp = store().with_extension("json.tmp");
    if std::fs::write(&tmp, serde_json::to_string(all).unwrap_or_default()).is_ok() {
        let _ = std::fs::rename(&tmp, store());
    }
}

/// What the scan found for the mod at `utoc` as it is now, in this game (`build`): Some(reason) when a game update took bones its mesh
/// has. None when it fits or was not read yet: an update can bring bones back, so what an earlier game's reading said is
/// not shown.
pub(crate) fn found_now(all: &HashMap<String, Done>, utoc: &Path, build: &str) -> Option<String> {
    record(all, utoc).filter(|d| d.build == build).and_then(|d| d.reason.clone())
}

/// This decoder's record for the mod at `utoc` as the files it is now, whatever game it was for.
fn record<'a>(all: &'a HashMap<String, Done>, utoc: &Path) -> Option<&'a Done> {
    let parser = crate::xtra_vfx::parser_id();
    let d = all.get(&crate::xtra_broken::decoder_key(utoc, parser)).filter(|d| d.parser == parser)?;
    (files_id(utoc)? == d.files).then_some(d)
}

/// The records of the mod with this checked_key, any decoder's.
fn of_mod(key: &str, k: &str) -> bool {
    k.strip_prefix(key).is_some_and(|rest| rest.is_empty() || rest.starts_with('|'))
}

/// The bones the newest reading of these files found taken, whichever decoder's: for when the older copy that had them is gone
/// (proven). A newer reading that found none leaves none.
fn taken_before(all: &HashMap<String, Done>, utoc: &Path) -> HashSet<String> {
    let (key, files) = (crate::xtra_broken::checked_key(utoc), files_id(utoc));
    all.iter()
        .filter(|(k, d)| of_mod(&key, k) && files.as_deref() == Some(d.files.as_str()))
        .map(|(_, d)| d)
        .max_by_key(|d| d.read)
        .map(|d| d.taken.iter().cloned().collect())
        .unwrap_or_default()
}

/// The Mod Updater's Scan reads these mods (checked_key) again. Of each the newest reading's taken bones stay, also when there are
/// none, as what they are, history: the copy that showed them may be gone.
pub(crate) fn forget(utocs: &[String]) -> usize {
    let mut all = load_done();
    let n = forget_in(&mut all, utocs);
    if n > 0 {
        save(&all);
    }
    n
}

fn forget_in(all: &mut HashMap<String, Done>, utocs: &[String]) -> usize {
    let mut n = 0;
    for u in utocs {
        let newest = all.iter().filter(|(k, _)| of_mod(u, k)).max_by_key(|(_, d)| d.read).map(|(k, _)| k.clone());
        all.retain(|k, d| {
            if !of_mod(u, k) {
                return true;
            }
            n += 1;
            (d.build, d.reason, d.skeletons) = (String::new(), None, None);
            newest.as_ref() == Some(k)
        });
    }
    n
}

fn checked(all: &HashMap<String, Done>, utoc: &Path, build: &str) -> bool {
    record(all, utoc).is_some_and(|d| d.build == build)
}

/// Whether `e`'s answer holds in this game: the game has every skeleton it compared where it had it. An empty list is a mod whose
/// meshes are its own rigs' or none.
fn holds(e: &Done, state: impl Fn(&str) -> Option<(u64, u64)>) -> bool {
    e.skeletons.as_ref().is_some_and(|l| l.iter().all(|(s, was)| state(s) == Some(*was)))
}

/// A mesh's or a skeleton's bones by name, and (a mesh) the package of the skeleton it is bound to, as the extract writes it. A file
/// that loads and holds neither (a physics file, a texture named SK_) has no bones.
type Bones = (Option<String>, HashSet<String>);

/// What UAssetTool's batch_bones (patch 0026) answers: a line for each file it can read, by the file's path. Pure.
fn bones_told(answer: &str) -> HashMap<String, Bones> {
    answer
        .lines()
        .filter_map(|l| {
            let mut p = l.split('\t');
            let (kind, file, of, bones) = (p.next()?, p.next()?, p.next()?, p.next()?);
            let bones: HashSet<String> = bones.split('\u{1f}').filter(|b| !b.is_empty()).map(|b| b.to_lowercase()).collect();
            let of = match kind {
                "mesh" => Some(crate::xtra_unjudged::written_rel(of.strip_prefix('/')?)),
                "skeleton" => None,
                "none" => return Some((file.to_string(), (None, HashSet::new()))),
                _ => return None,
            };
            (!bones.is_empty()).then(|| (file.to_string(), (of, bones)))
        })
        .collect()
}

/// The bones of each of `files` (a .uasset's path). One that cannot be read has no entry, and a tool without the action is an error.
async fn bones_of(files: Vec<String>, usmap: &str) -> Result<HashMap<String, Bones>, String> {
    if files.is_empty() {
        return Ok(HashMap::new());
    }
    let req = VfxUatRequest { action: "batch_bones", file_paths: Some(files), usmap_path: Some(usmap), ..Default::default() };
    let r = run_vfx_uat_request(Path::new(""), &req).await?;
    if r.success { Ok(bones_told(&r.message)) } else { Err(r.message) }
}

/// What a mod's meshes say: `over` (the ones with bones an update took) wins, then one that could not be compared makes the
/// mod not known (an error, tried again by the next scan), and only all of them compared is "they fit". Pure.
fn said(over: &[String], unread: usize) -> Result<Option<String>, String> {
    if !over.is_empty() {
        return Ok(Some(format!("A game update rebuilt the skeleton this mod's mesh is bound to, and the mesh has bones it no longer has ({}). The game can crash loading it. Turn it off until its author updates it.", over.join(", "))));
    }
    if unread > 0 { Err(format!("{unread} of its meshes or their skeletons could not be read")) } else { Ok(None) }
}

/// A mod's skeletal meshes, by name: package paths as the extract writes them.
fn meshes_in(files: &[String]) -> Vec<String> {
    let mesh = |f: &&String| {
        let n = f.replace('\\', "/").rsplit('/').next().unwrap_or_default().to_ascii_lowercase();
        n.starts_with("sk_") && n.ends_with(".uasset") && !n.ends_with("_skeleton.uasset") && !n.contains("_physicsasset")
    };
    files.iter().filter(mesh).map(|f| crate::xtra_unjudged::written_rel(&crate::xtra_niagara::package_rel(f))).collect()
}

async fn extract(paks: &Path, utoc: Option<&Path>, rels: &[String], out: &Path) -> Result<(), String> {
    let req = VfxUatRequest {
        action: "extract_iostore_legacy",
        game_paks: Some(paks.to_string_lossy().to_string()),
        mod_path: utoc.map(|u| u.to_string_lossy().to_string()),
        output_path: Some(out.to_string_lossy().to_string()),
        filter_patterns: Some(rels.iter().map(|r| crate::xtra_niagara::filter_of(r)).collect()),
        with_deps: Some(false),
        ..Default::default()
    };
    let r = run_vfx_uat_request(Path::new(""), &req).await?;
    if r.success { Ok(()) } else { Err(r.message) }
}

/// What check_mod found: the reason, the game's skeletons it compared and where the game had them, and the bones an update took
/// (Done.taken).
type Checked = (Option<String>, Vec<(String, (u64, u64))>, Vec<String>);

/// The meshes of the mod at `utoc` (`meshes`) checked against the skeletons they are bound to. `own`: the mod's packages
/// (match_key). `taken`: the bones found taken before (proven). The game's file list is whole (the caller asks): with a container missing, the
/// game's copy can be an older one, and an older copy can be nowhere.
#[allow(clippy::too_many_arguments)]
async fn check_mod(paks: &Path, usmap: &str, utoc: &Path, meshes: &[String], own: &HashSet<String>, taken: &HashSet<String>, work: &Path, vanilla: &Path) -> Result<Checked, String> {
    let mx = work.join("mod");
    let _ = std::fs::remove_dir_all(work);
    if !crate::xtra_vfx::pak_listed(utoc) {
        return Err("its .pak could not be listed".into());
    }
    // only what the container lists: for anything else (a hybrid mod's .pak half) the extract hands back the game's own copy
    let u = utoc.to_path_buf();
    let listed: HashSet<String> = tauri::async_runtime::spawn_blocking(move || crate::utoc_utils::try_read_utoc(&u)).await.map_err(|e| e.to_string())??.iter().map(|e| crate::xtra_broken::match_key(&e.file_path)).collect();
    let here: Vec<String> = meshes.iter().filter(|m| listed.contains(&crate::xtra_broken::match_key(&format!("{m}.uasset")))).cloned().collect();
    if !here.is_empty() {
        extract(paks, Some(utoc), &here, &mx).await?;
    }
    if here.len() < meshes.len() {
        std::fs::create_dir_all(&mx).map_err(|e| e.to_string())?;
        let (u, to) = (utoc.to_path_buf(), mx.clone());
        tauri::async_runtime::spawn_blocking(move || crate::xtra_vfx::pak_half(&u, &to)).await.map_err(|e| e.to_string())??;
    }
    let file = |dir: &Path, r: &str| dir.join(format!("{r}.uasset")).to_string_lossy().to_string();
    let mine = bones_of(meshes.iter().map(|m| file(&mx, m)).collect(), usmap).await?;
    let (mut bound, mut unread) = (Vec::new(), 0);
    for m in meshes {
        match mine.get(&file(&mx, m)) {
            Some((Some(skel), _)) if own.contains(&crate::xtra_broken::match_key(&format!("{skel}.uasset"))) => log::info!("[mesh] {m}: bound to the mod's own {skel}"),
            Some((Some(skel), bones)) => bound.push((m, skel.clone(), bones)),
            Some((None, _)) => {} // it loads and is no mesh
            None => unread += 1,
        }
    }
    let mut skeletons: Vec<String> = bound.iter().map(|(_, s, _)| s.clone()).collect();
    skeletons.sort();
    skeletons.dedup();
    let mut theirs: HashMap<String, HashSet<String>> = HashMap::new();
    for s in &skeletons {
        match bones_now(paks, usmap, s, work, vanilla).await {
            Ok(b) => { theirs.insert(s.clone(), b); }
            Err(e) => log::warn!("[mesh] the game's {s}: {e}"),
        }
    }
    let (mut over, mut gone): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    for (m, skel, bones) in bound {
        let Some(have) = theirs.get(&skel) else {
            unread += 1;
            continue;
        };
        let lacks: HashSet<String> = bones.difference(have).cloned().collect();
        log::info!("[mesh] {m}: {} bones, the game's {skel} {}, {} of the mesh's not in it", bones.len(), have.len(), lacks.len());
        if lacks.is_empty() {
            continue;
        }
        match had_once(paks, usmap, &skel, &lacks, work).await.map(|took| proven(took, &lacks, &skel, taken, |c| stands(paks, c))) {
            Some(took) if took.is_empty() => {}
            Some(took) => {
                over.push(format!("{}: {} of its {} bones", m.rsplit('/').next().unwrap_or(m), took.len(), bones.len()));
                gone.extend(took);
            }
            None => unread += 1,
        }
    }
    gone.sort();
    gone.dedup();
    // one the game's list has no place for (a gap since): no answer, an empty list would hold in every game
    let at = |s: String| package_state(paks, &s).map(|st| (s, st));
    let states: Vec<_> = skeletons.into_iter().filter(|s| theirs.contains_key(s)).map(at).collect::<Option<_>>().ok_or("the game's file list has a gap")?;
    said(&over, unread).map(|r| (r, states, gone))
}

/// The bones of the game's current skeleton `skel`: of the patch that holds the newest copy, from that container alone (an extract that
/// skipped a container it could not open would hand back an older copy). One only the base chunks hold is kept for every mod.
async fn bones_now(paks: &Path, usmap: &str, skel: &str, work: &Path, vanilla: &Path) -> Result<HashSet<String>, String> {
    let build = crate::xtra_broken::package_build(paks, &crate::xtra_broken::match_key(&format!("{skel}.uasset"))).ok_or("the game has none, or its list has a gap")?;
    if build > 0 {
        let c = crate::xtra_broken::game_containers(paks).into_iter().map(|c| c.0).find(|c| crate::xtra_broken::container_cl(c) == Some(build)).ok_or("its patch is not there")?;
        let bones = bones_in(&c, usmap, skel, &bases(paks, work), &work.join("newest")).await?;
        return if bones.is_empty() { Err("its patch does not hold it".into()) } else { Ok(bones) };
    }
    let (gx, _) = crate::xtra_niagara::game_copies(&paks.to_string_lossy(), usmap, &[skel.to_string()], work, vanilla, &crate::vfx_updater::progress::NoOpProgressSink).await?;
    let file = gx.join(format!("{skel}.uasset")).to_string_lossy().to_string();
    bones_of(vec![file.clone()], usmap).await?.remove(&file).map(|(_, b)| b).filter(|b| !b.is_empty()).ok_or_else(|| "its bones could not be read".into())
}

/// Where the game has the package `rel` (xtra_broken.rs package_state).
fn package_state(paks: &Path, rel: &str) -> Option<(u64, u64)> {
    crate::xtra_broken::package_state(paks, &crate::xtra_broken::match_key(&format!("{rel}.uasset")))
}

/// The bones of `lacks` an update took for certain, as `taken` has them: what an older copy has (`took`), and what an earlier reading
/// found in one that is gone since (a season update). One that `stands` was just asked, and its word is the one that counts. Pure.
fn proven(took: Vec<(String, String)>, lacks: &HashSet<String>, skel: &str, taken: &HashSet<String>, stands: impl Fn(&str) -> bool) -> Vec<String> {
    let now = took.into_iter().map(|(b, from)| format!("{skel}|{b}|{from}"));
    let before = taken.iter().filter(|t| {
        let mut p = t.splitn(3, '|');
        p.next() == Some(skel) && p.next().is_some_and(|b| lacks.contains(b)) && p.next().is_some_and(|from| !stands(from))
    });
    let mut all: Vec<String> = now.chain(before.cloned()).collect();
    all.sort();
    all.dedup_by(|a, b| a.rsplitn(2, '|').nth(1) == b.rsplitn(2, '|').nth(1)); // a bone once
    all
}

/// A container as `taken` names it: its file, size, and time.
fn named(container: &Path) -> String {
    let (size, at) = crate::xtra_broken::file_stamp(container).unwrap_or_default();
    format!("{}:{size}:{at}", container.file_name().unwrap_or_default().to_string_lossy())
}

/// Whether the container named so is still there as it was.
fn stands(paks: &Path, name: &str) -> bool {
    crate::xtra_broken::game_containers(paks).iter().any(|c| named(&c.0) == name)
}

/// Where a container of the game's is linked alone (xtra_vfx_check.rs alone).
fn bases(paks: &Path, work: &Path) -> Vec<PathBuf> {
    [Some(work.to_path_buf()), paks.parent().map(|c| c.join(".repakxtra-check"))].into_iter().flatten().collect()
}

/// Which of the bones `lacks` an older copy of the game's skeleton `skel`, in a container of its own, has: what an update took, and from
/// which container. None when a copy that may have them could not be read.
async fn had_once(paks: &Path, usmap: &str, skel: &str, lacks: &HashSet<String>, work: &Path) -> Option<Vec<(String, String)>> {
    let newest = crate::xtra_broken::package_build(paks, &crate::xtra_broken::match_key(&format!("{skel}.uasset")))?;
    let bases = bases(paks, work);
    // the containers of before the newest copy: the base chunks (0), and the patches older than its own
    let older: Vec<PathBuf> = crate::xtra_broken::game_containers(paks).into_iter().map(|c| c.0)
        .filter(|c| crate::xtra_broken::container_cl(c).unwrap_or(0) < newest && !c.file_stem().is_some_and(|s| s.eq_ignore_ascii_case("global"))).collect();
    let (mut all_read, mut took) = (true, Vec::new());
    for (i, c) in older.iter().enumerate() {
        match bones_in(c, usmap, skel, &bases, &work.join(format!("older{i}"))).await {
            Ok(bones) => {
                took = lacks.intersection(&bones).map(|b| (b.clone(), named(c))).collect();
            }
            Err(e) => {
                log::warn!("[mesh] {skel} in {}: {e}", c.display());
                all_read = false;
            }
        }
        if !took.is_empty() {
            break;
        }
    }
    if let Some(b) = bases.get(1) {
        let _ = std::fs::remove_dir(b); // only when nothing else uses it
    }
    // asked again: a container that went away in between is in no list
    all_read &= crate::xtra_broken::asset_list_complete(paks);
    (!took.is_empty() || all_read).then_some(took)
}

/// The bones of the skeleton `skel` as the one container holds it, none when it does not hold it. By the container's own list: one
/// that lists it and does not give it is an error, never "not there". Kept while the app runs (a swap with bones of its
/// author's own asks every older container).
async fn bones_in(container: &Path, usmap: &str, skel: &str, bases: &[PathBuf], work: &Path) -> Result<HashSet<String>, String> {
    type Asked = (PathBuf, (u64, u64), String, String);
    static KNOWN: Mutex<Vec<(Asked, HashSet<String>)>> = Mutex::new(Vec::new());
    let asked: Asked = (container.to_path_buf(), crate::xtra_broken::file_stamp(container).ok_or("it is not there")?, skel.to_string(), usmap.to_string());
    if let Some((_, b)) = KNOWN.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(a, _)| *a == asked) {
        return Ok(b.clone());
    }
    let (c, key) = (container.to_path_buf(), crate::xtra_broken::match_key(&format!("{skel}.uasset")));
    let holds = tauri::async_runtime::spawn_blocking(move || crate::xtra_broken::container_holds(&c, &key)).await.map_err(|e| e.to_string())??;
    let mut bones = HashSet::new();
    if holds {
        let dir = crate::xtra_vfx_check::alone(container, bases, "older-skeleton").ok_or("it could not be linked")?;
        let out = work.join("out");
        let r = extract(&dir, None, &[skel.to_string()], &out).await;
        let _ = std::fs::remove_dir_all(&dir);
        r?;
        let file = out.join(format!("{skel}.uasset")).to_string_lossy().to_string();
        bones = bones_of(vec![file.clone()], usmap).await?.remove(&file).map(|(_, b)| b).filter(|b| !b.is_empty()).ok_or("its bones could not be read")?;
    }
    KNOWN.lock().unwrap_or_else(|e| e.into_inner()).push((asked, bones.clone()));
    Ok(bones)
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
    let build = crate::xtra_vfx::build_hash(&paks);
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
        if checked(&all, &utoc, &build) {
            continue;
        }
        let Some(parts) = files_id(&utoc) else { continue }; // half of it is there: not now
        let earlier = record(&all, &utoc).cloned();
        let (st, pc, pk) = (state.clone(), path.clone(), paks.clone());
        let Some(looked) = crate::xtra_vfx::unless_held(tauri::async_runtime::spawn_blocking(move || {
            let d = crate::compute_mod_details(&pc, &st).ok().filter(|d| !d.unlisted)?;
            // a record from another game build still holds while the skeletons its meshes are bound to are the ones it compared
            let kept = earlier.filter(|e| crate::xtra_broken::asset_list_complete(&pk) && holds(e, |s| package_state(&pk, s)));
            let own: HashSet<String> = d.files.iter().filter(|f| crate::xtra_broken::is_package(f)).map(|f| crate::xtra_broken::match_key(f)).collect();
            Some((meshes_in(&d.files), kept, own))
        }))
        .await else { continue };
        let (meshes, kept, own) = looked.ok().flatten().unwrap_or_default();
        if let Some(e) = kept {
            all.insert(crate::xtra_broken::decoder_key(&utoc, parser), Done { build: build.clone(), ..e });
            n += 1; // the Library reads the verdicts again: a carried finding shows only then
            continue;
        }
        if !meshes.is_empty() {
            todo.push((p, path, utoc, parts, meshes, own));
        }
    }
    save(&all); // the records carried to this game
    if !reads {
        return Ok(n); // the rest is read once the USMAP matches the game
    }
    if !crate::xtra_broken::asset_list_complete(&paks) {
        todo.clear(); // a container of the game's cannot be read: nothing is told of any mesh, the next start asks again
    }
    let total = todo.len();
    let work = crate::xtra_vfx::run_work_dir("xmesh")?;
    for (i, (p, path, utoc, parts, meshes, own)) in todo.into_iter().enumerate() {
        // asked only before the tool runs: a mod with nothing to read never counts as work left
        if !crate::xtra_vfx::background_may_run() {
            break;
        }
        crate::xtra_broken::scan_progress(&app, "meshes", i, total, &path);
        let taken = taken_before(&all, &utoc);
        let Some(outcome) = crate::xtra_vfx::unless_stopped(check_mod(&paks, &usmap, &utoc, &meshes, &own, &taken, &work, &vanilla)).await else { break };
        match outcome {
            Ok(_) if crate::xtra_vfx::build_hash(&paks) != build => break, // the game was updated meanwhile: the next scan reads the rest in it
            Ok(_) if files_id(&utoc).as_ref() != Some(&parts) => {} // replaced meanwhile: the next scan reads what came in
            Ok((reason, skeletons, taken)) => {
                all.insert(crate::xtra_broken::decoder_key(&utoc, parser), Done { files: parts, build: build.clone(), parser: parser.to_string(), reason, skeletons: Some(skeletons), taken, read: now() });
                save(&all);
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
            let meshes = meshes_in(&files);
            let t = std::time::Instant::now();
            let vanilla = crate::xtra_vfx::vanilla_dir(&paks.to_string_lossy(), &usmap);
            let own = files.iter().map(|f| crate::xtra_broken::match_key(f)).collect();
            let r = check_mod(&paks, &usmap, &utoc, &meshes, &own, &HashSet::new(), &std::env::temp_dir().join("repakxtra-mesh-test"), &vanilla).await;
            println!("{name}: {meshes:?} -> {r:?} in {:?}", t.elapsed()); // Err when nothing was compared
        }
    }

    #[test]
    fn bones_come_by_name_and_a_mesh_names_its_skeleton() {
        let told = bones_told("mesh\tC:\\x\\SK_A.uasset\t/Game/Marvel/X/WP_Ring_Rig_Skeleton\troot\u{1f}Hips\u{1f}NE_Yatta\u{1f}Upper Arm\nskeleton\tC:\\x\\SK_A_Skeleton.uasset\t\troot\u{1f}hips\nnone\tC:\\x\\SK_PA.uasset\t\t\nother\tC:\\x\\a.uasset\t\tb\nmesh\tC:\\x\\SK_B.uasset\t/MarvelGAS/Marvel/Y\t\nnoise");
        let set = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<HashSet<_>>();
        assert_eq!(told.get("C:\\x\\SK_A.uasset"), Some(&(Some("Marvel/Content/Marvel/X/WP_Ring_Rig_Skeleton".to_string()), set(&["root", "hips", "ne_yatta", "upper arm"]))));
        assert_eq!(told.get("C:\\x\\SK_A_Skeleton.uasset"), Some(&(None, set(&["root", "hips"]))), "names compare without case, as the engine's do");
        assert_eq!(told.get("C:\\x\\SK_PA.uasset"), Some(&(None, set(&[]))), "it loads and is no mesh");
        assert_eq!(told.len(), 3, "a mesh without bones, or no line of ours: not known");
    }

    #[test]
    fn a_finding_is_of_this_game_and_the_taken_bones_are_history() {
        let dir = tempfile::tempdir().unwrap();
        let utoc = dir.path().join("M_9999999_P.utoc");
        for x in ["utoc", "ucas", "pak"] {
            std::fs::write(utoc.with_extension(x), b"toc").unwrap();
        }
        let files = files_id(&utoc).unwrap();
        let mine = crate::xtra_vfx::parser_id();
        let done = |parser: &str, build: &str, read, reason: Option<&str>, taken: &[&str]| Done { files: files.clone(), build: build.into(), parser: parser.into(), reason: reason.map(Into::into), skeletons: Some(vec![("s".into(), (100, 5))]), taken: taken.iter().map(|s| s.to_string()).collect(), read };
        let at = |parser: &str| crate::xtra_broken::decoder_key(&utoc, parser);
        let set = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<HashSet<_>>();
        let mut all = HashMap::from([(at(mine), done(mine, "g1", 1, Some("x"), &["s|b"]))]);
        assert_eq!(found_now(&all, &utoc, "g1").as_deref(), Some("x"));
        assert_eq!(found_now(&all, &utoc, "g2"), None, "another game, newer or older: nothing is said until it was read there");
        assert!(holds(&all[&at(mine)], |_| Some((100, 5))), "its skeleton is where it was");
        assert!(!holds(&all[&at(mine)], |_| Some((90, 6))) && !holds(&all[&at(mine)], |_| None), "another copy, or gone");
        assert_eq!(taken_before(&all, &utoc), set(&["s|b"]));
        all.insert(at("other"), done("other", "g2", 2, None, &[]));
        assert_eq!(taken_before(&all, &utoc), set(&[]), "a newer reading found none: the older one's word is gone");
        assert_eq!(forget_in(&mut all, &[crate::xtra_broken::checked_key(&utoc)]), 2);
        assert_eq!((all.len(), taken_before(&all, &utoc)), (1, set(&[])), "Scan keeps the newest reading's word, also when it is none");
        let mut one = HashMap::from([(at(mine), done(mine, "g1", 1, Some("x"), &["s|b"]))]);
        forget_in(&mut one, &[crate::xtra_broken::checked_key(&utoc)]);
        assert_eq!((found_now(&one, &utoc, "g1"), taken_before(&one, &utoc)), (None, set(&["s|b"])), "and it reads the mod again");
        std::fs::write(utoc.with_extension("pak"), b"pak v2").unwrap();
        assert_eq!(taken_before(&one, &utoc), set(&[]), "its .pak was replaced (a hybrid mod's mesh can be in it)");
    }

    #[test]
    fn taken_bones_are_an_older_copys_word_or_one_that_is_gone() {
        let set = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<HashSet<String>>();
        let (lacks, history) = (set(&["tail", "hair"]), set(&["Sk_A|tail|c1", "Sk_B|hair|c1"]));
        let took = |l: &[&str]| l.iter().map(|b| (b.to_string(), "c2".to_string())).collect::<Vec<_>>();
        assert_eq!(proven(took(&["hair"]), &lacks, "Sk_A", &set(&[]), |_| true), ["Sk_A|hair|c2"]);
        assert_eq!(proven(took(&[]), &lacks, "Sk_A", &history, |_| true), [""; 0], "the copy that had them is asked and has none: the author's own");
        assert_eq!(proven(took(&[]), &lacks, "Sk_A", &history, |_| false), ["Sk_A|tail|c1"], "a season update took that copy away, whatever older ones there are since");
        assert_eq!(proven(took(&["tail"]), &lacks, "Sk_A", &history, |_| false), ["Sk_A|tail|c1"], "a bone once");
        assert_eq!(proven(took(&[]), &set(&["hair"]), "Sk_A", &history, |_| false), [""; 0], "the game has it again");
        assert_eq!(proven(took(&[]), &lacks, "Sk_C", &history, |_| false), [""; 0], "never found: not told");
    }

    #[test]
    fn a_mods_meshes_are_told_by_name() {
        let files: Vec<String> = ["../../../Marvel/Content/Marvel/X/SK_A.uasset", "Marvel/Content/Marvel/X/SK_A.uexp", "Marvel/Content/Marvel/X/SK_A_Skeleton.uasset", "Marvel/Content/Marvel/X/SK_A_PhysicsAsset.uasset", "MarvelGAS/Marvel/X/SK_B.uasset", "Marvel/Content/Marvel/X/T_SK.uasset"].map(String::from).to_vec();
        assert_eq!(meshes_in(&files), ["Marvel/Content/Marvel/X/SK_A", "Marvel/Plugins/MarvelGAS/Content/Marvel/X/SK_B"]);
    }

    #[test]
    fn meshes_that_fit_never_speak_for_one_that_could_not_be_read() {
        assert_eq!(said(&[], 0), Ok(None));
        assert!(said(&[], 1).is_err(), "not known: not saved, tried again");
        let over = ["SK_A: 2 of its 302 bones".to_string()];
        assert!(said(&over, 0).unwrap().is_some() && said(&over, 1).unwrap().is_some(), "one with bones an update took is found whatever the others say");
    }
}
