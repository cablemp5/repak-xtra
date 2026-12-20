//! repakxtra: a mesh bound to bones a game update removed crashes on load, so meshes are checked against the game's current skeletons. A bone counts only
//! when an older copy of its skeleton, in an earlier container, has it; results are kept per file and game update in repakxtra-mesh-checked-v2.json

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
    #[serde(default)]
    game: u64,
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
    /// the game's skeletons this reading used, and where the game had each: an answer holds in another build while they match
    #[serde(default)]
    skeletons: Option<Vec<(String, (u64, u64))>>,
    /// bones a game update took, as skeleton|bone|older container, kept after that container is gone
    #[serde(default)]
    taken: Vec<String>,
    /// when it was read (Unix seconds)
    #[serde(default)]
    read: u64,
}

pub(crate) fn store() -> PathBuf {
    crate::app_dir().join("repakxtra-mesh-checked-v2.json") // v2: by bone names, the count rule's answers are none
}

pub(crate) fn unjudged_store() -> PathBuf {
    crate::app_dir().join("repakxtra-mesh-unjudged.json")
}

fn unread_key(utoc: &Path, parser: &str, build: &str, mapping: &str, files: &str) -> String {
    format!("{}|{build}|{mapping}|{files}|{}", crate::xtra_broken::decoder_key(utoc, parser), env!("REPAKXTRA_MESH_READ_LOGIC"))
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

/// the reason this game's reading found for the mod; None when it fits, or was not read yet or was read for another game, since an update can bring bones back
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

/// the newest reading's taken bones, whichever decoder's: an older copy may be gone, so this is the proof; a newer empty reading clears them
fn taken_before(all: &HashMap<String, Done>, utoc: &Path) -> HashSet<String> {
    let (key, files) = (crate::xtra_broken::checked_key(utoc), files_id(utoc));
    all.iter()
        .filter(|(k, d)| of_mod(&key, k) && files.as_deref() == Some(d.files.as_str()))
        .map(|(_, d)| d)
        .max_by_key(|d| d.read)
        .map(|d| d.taken.iter().cloned().collect())
        .unwrap_or_default()
}

/// the Scan reads these mods again, keeping each one's taken bones as history, since the copy that showed them may be gone
pub(crate) fn forget(utocs: &HashSet<String>) -> usize {
    let mut all = load_done();
    let n = forget_in(&mut all, utocs);
    if n > 0 {
        save(&all);
    }
    n
}

fn forget_in(all: &mut HashMap<String, Done>, utocs: &HashSet<String>) -> usize {
    let mut newest = HashMap::new();
    let mut n = 0;
    for (k, d) in all.iter() {
        let Some(u) = utocs.get(k.split('|').next().unwrap_or_default()) else { continue };
        n += 1;
        let entry = newest.entry(u.as_str()).or_insert_with(|| (d.read, k.clone()));
        if d.read >= entry.0 { *entry = (d.read, k.clone()); }
    }
    all.retain(|k, d| {
        let Some((_, keep)) = newest.get(k.split('|').next().unwrap_or_default()) else { return true };
        if k != keep { return false; }
        (d.build, d.reason, d.skeletons) = (String::new(), None, None);
        true
    });
    n
}

fn checked(all: &HashMap<String, Done>, utoc: &Path, build: &str) -> bool {
    record(all, utoc).is_some_and(|d| d.build == build)
}

/// an answer holds while the game has every compared skeleton where it had it; an empty list means its own rigs or none
fn holds(e: &Done, state: impl Fn(&str) -> Option<(u64, u64)>) -> bool {
    e.skeletons.as_ref().is_some_and(|l| l.iter().all(|(s, was)| state(s) == Some(*was)))
}

/// bones by name, and a mesh's skeleton package as the extract writes it; a file with neither has no bones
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

/// bones taken win; one mesh that could not be compared leaves the mod unknown until the next scan; only all compared means they fit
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

/// what a check found: the reason, the skeletons compared with where the game had them, and the bones taken
type Checked = (Option<String>, Vec<(String, (u64, u64))>, Vec<String>);

/// the game's file list must be whole: with a container missing, its copy may be older, and an older copy may be nowhere
#[allow(clippy::too_many_arguments)]
async fn check_mod(paks: &Path, usmap: &str, utoc: &Path, meshes: &[String], own: &HashSet<String>, taken: &HashSet<String>, work: &Path, vanilla: &Path) -> Result<Option<Checked>, String> {
    let mx = work.join("mod");
    let _ = std::fs::remove_dir_all(work);
    if !crate::xtra_vfx::pak_listed(utoc) {
        return Err("its .pak could not be listed".into());
    }
    // only what the container lists: for anything else (a hybrid mod's .pak half) the extract hands back the game's own copy
    let u = utoc.to_path_buf();
    let read = uasset_toolkit::trace::blocking(move || crate::utoc_utils::try_read_utoc(&u));
    let listed: HashSet<String> = tauri::async_runtime::spawn_blocking(read).await.map_err(|e| e.to_string())??.iter().map(|e| crate::xtra_broken::match_key(&e.file_path)).collect();
    let here: Vec<String> = meshes.iter().filter(|m| listed.contains(&crate::xtra_broken::match_key(&format!("{m}.uasset")))).cloned().collect();
    if !here.is_empty() {
        extract(paks, Some(utoc), &here, &mx).await?;
    }
    if here.len() < meshes.len() {
        std::fs::create_dir_all(&mx).map_err(|e| e.to_string())?;
        let (u, to) = (utoc.to_path_buf(), mx.clone());
        tauri::async_runtime::spawn_blocking(uasset_toolkit::trace::blocking(move || crate::xtra_vfx::pak_half(&u, &to))).await.map_err(|e| e.to_string())??;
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
    let mut unsupported = HashSet::new();
    for s in &skeletons {
        match bones_now(paks, usmap, s, work, vanilla).await {
            Ok(Some(b)) => { theirs.insert(s.clone(), b); }
            Ok(None) => {
                log::warn!("[mesh] the game's {s}: its bones could not be read");
                unsupported.insert(s.clone());
            }
            Err(e) => log::warn!("[mesh] the game's {s}: {e}"),
        }
    }
    let (mut over, mut gone): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    for (m, skel, bones) in bound {
        let Some(have) = theirs.get(&skel) else {
            if !unsupported.contains(&skel) { unread += 1; }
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
    let reason = said(&over, unread)?;
    if reason.is_none() && !unsupported.is_empty() { return Ok(None); }
    Ok(Some((reason, states, gone)))
}

/// A repeatable gap in a loaded skeleton stays unknown for this reader. Failed reads retry next start.
async fn skeleton_bones(file: String, usmap: &str) -> Result<Option<HashSet<String>>, String> {
    for _ in 0..2 {
        if let Some((_, bones)) = bones_of(vec![file.clone()], usmap).await?.remove(&file).filter(|(_, b)| !b.is_empty()) {
            return Ok(Some(bones));
        }
    }
    if Path::new(&file).with_extension("uexp").is_file() && crate::xtra_old_layout::raw_counts(vec![file.clone()], usmap).await?.get(&file) == Some(&0) {
        return Ok(None);
    }
    Err("its bones could not be read".into())
}

/// reads the newest copy from its own container only, since an extract that skipped one would return an older copy
async fn bones_now(paks: &Path, usmap: &str, skel: &str, work: &Path, vanilla: &Path) -> Result<Option<HashSet<String>>, String> {
    let build = crate::xtra_broken::package_build(paks, &crate::xtra_broken::match_key(&format!("{skel}.uasset"))).ok_or("the game has none, or its list has a gap")?;
    if build > 0 {
        let c = crate::xtra_broken::game_containers(paks).into_iter().map(|c| c.0).find(|c| crate::xtra_broken::container_cl(c) == Some(build)).ok_or("its patch is not there")?;
        let bones = bones_in(&c, usmap, skel, &bases(paks, work), &work.join("newest")).await?;
        return if bones.as_ref().is_some_and(HashSet::is_empty) { Err("its patch does not hold it".into()) } else { Ok(bones) };
    }
    let (gx, _) = crate::xtra_niagara::game_copies(&paks.to_string_lossy(), usmap, &[skel.to_string()], work, vanilla, &crate::vfx_updater::progress::NoOpProgressSink).await?;
    let file = gx.join(format!("{skel}.uasset")).to_string_lossy().to_string();
    skeleton_bones(file, usmap).await
}

/// Where the game has the package `rel` (xtra_broken.rs package_state).
fn package_state(paks: &Path, rel: &str) -> Option<(u64, u64)> {
    crate::xtra_broken::package_state(paks, &crate::xtra_broken::match_key(&format!("{rel}.uasset")))
}

/// bones an update took for certain: an older copy has them, or an earlier reading did in a copy since gone; a fresh answer wins
fn proven(took: Vec<(String, String)>, lacks: &HashSet<String>, skel: &str, taken: &HashSet<String>, stands: impl Fn(&str) -> bool) -> Vec<String> {
    let now = took.into_iter().map(|(b, from)| format!("{skel}|{b}|{from}"));
    let before = taken.iter().filter(|t| {
        let mut p = t.splitn(3, '|');
        p.next() == Some(skel) && p.next().is_some_and(|b| lacks.contains(b)) && p.next().is_some_and(|from| !stands(from))
    });
    let mut all: Vec<String> = now.chain(before.cloned()).collect();
    all.sort();
    all.dedup_by(|a, b| a.rsplitn(2, '|').nth(1) == b.rsplitn(2, '|').nth(1));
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

/// which bones an older copy in its own container has, with that container; None when such a copy could not be read
async fn had_once(paks: &Path, usmap: &str, skel: &str, lacks: &HashSet<String>, work: &Path) -> Option<Vec<(String, String)>> {
    let newest = crate::xtra_broken::package_build(paks, &crate::xtra_broken::match_key(&format!("{skel}.uasset")))?;
    let bases = bases(paks, work);
    // the containers of before the newest copy: the base chunks (0), and the patches older than its own
    let older: Vec<PathBuf> = crate::xtra_broken::game_containers(paks).into_iter().map(|c| c.0)
        .filter(|c| crate::xtra_broken::container_cl(c).unwrap_or(0) < newest && !c.file_stem().is_some_and(|s| s.eq_ignore_ascii_case("global"))).collect();
    let (mut all_read, mut took) = (true, Vec::new());
    for (i, c) in older.iter().enumerate() {
        match bones_in(c, usmap, skel, &bases, &work.join(format!("older{i}"))).await {
            Ok(Some(bones)) => {
                took = lacks.intersection(&bones).map(|b| (b.clone(), named(c))).collect();
            }
            Ok(None) => all_read = false,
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

/// the bones of the skeleton in this container, empty when it does not hold it; a container that lists a skeleton yet gives no bones is an error, not 'not there'
/// cached while the app runs
async fn bones_in(container: &Path, usmap: &str, skel: &str, bases: &[PathBuf], work: &Path) -> Result<Option<HashSet<String>>, String> {
    type Asked = (PathBuf, (u64, u64), String, String);
    static KNOWN: Mutex<Vec<(Asked, HashSet<String>)>> = Mutex::new(Vec::new());
    let asked: Asked = (container.to_path_buf(), crate::xtra_broken::file_stamp(container).ok_or("it is not there")?, skel.to_string(), usmap.to_string());
    if let Some((_, b)) = KNOWN.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(a, _)| *a == asked) {
        return Ok(Some(b.clone()));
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
        let Some(read) = skeleton_bones(file, usmap).await? else { return Ok(None) };
        bones = read;
    }
    KNOWN.lock().unwrap_or_else(|e| e.into_inner()).push((asked, bones.clone()));
    Ok(Some(bones))
}

static SCAN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// checks mesh mods whose skeleton the game rebuilt since they were made, once per file and game update; steps aside for other background work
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
    let Some(build) = crate::xtra_vfx::build_hash(&paks) else { return Ok(0) };
    let vanilla = crate::xtra_vfx::vanilla_for(&build, &usmap);
    let game = crate::xtra_broken::game_updated(&mods_dir);
    let mut prior = HashMap::new();
    let parser = crate::xtra_vfx::parser_id();
    let mut all = load_done();
    let mapping = crate::xtra_vfx::usmap_hash(&usmap);
    let mut unjudged = crate::xtra_unjudged::load(&unjudged_store());
    let mut n = 0;
    let listed = mod_paths.clone();
    // mods with work left come first, so the progress counts those and not the whole list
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
        if unjudged.contains_key(&unread_key(&utoc, parser, &build, &mapping, &parts)) { continue; }
        let previous = record(&all, &utoc);
        let miss = if previous.is_some() {
            "mesh-not-carried"
        } else if uasset_toolkit::trace::enabled() && all.contains_key(&crate::xtra_broken::decoder_key(&utoc, parser)) {
            "mesh-files-changed"
        } else {
            "mesh-key-absent"
        };
        let earlier = previous.filter(|d| crate::xtra_vfx_names::can_carry(&paks, &mut prior, d.game, &d.build, game, &build)).cloned();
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
            if crate::xtra_vfx::build_hash(&paks).as_ref() != Some(&build) { break; }
            all.insert(crate::xtra_broken::decoder_key(&utoc, parser), Done { game, build: build.clone(), ..e });
            n += 1; // the Library reads the verdicts again: a carried finding shows only then
            continue;
        }
        if !meshes.is_empty() {
            todo.push((p, path, utoc, parts, meshes, own, miss));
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
    for (i, (p, path, utoc, parts, meshes, own, miss)) in todo.into_iter().enumerate() {
        // asked only before the tool runs: a mod with nothing to read never counts as work left
        if !crate::xtra_vfx::background_may_run() {
            break;
        }
        crate::xtra_broken::scan_progress(&app, "meshes", i, total, &path);
        let taken = taken_before(&all, &utoc);
        let check = check_mod(&paks, &usmap, &utoc, &meshes, &own, &taken, &work, &vanilla);
        let Some(outcome) = crate::xtra_vfx::unless_stopped(uasset_toolkit::trace::scan(&utoc, miss, check)).await else { break };
        match outcome {
            Ok(_) if crate::xtra_vfx::build_hash(&paks).as_ref() != Some(&build) => break, // the next scan reads the rest
            Ok(_) if files_id(&utoc).as_ref() != Some(&parts) => {} // replaced meanwhile: the next scan reads what came in
            Ok(None) => {
                if crate::xtra_vfx::usmap_hash(&usmap) != mapping { break; }
                unjudged.insert(unread_key(&utoc, parser, &build, &mapping, &parts), 1);
                crate::xtra_unjudged::save(&unjudged_store(), &unjudged);
            }
            Ok(Some((reason, skeletons, taken))) => {
                all.insert(crate::xtra_broken::decoder_key(&utoc, parser), Done { game, files: parts, build: build.clone(), parser: parser.to_string(), reason, skeletons: Some(skeletons), taken, read: now() });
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

    #[test]
    fn an_unreadable_skeleton_is_never_a_verdict_and_only_skips_these_inputs() {
        let d = tempfile::tempdir().unwrap();
        let a = d.path().join("A.utoc");
        let b = d.path().join("other/A.utoc");
        std::fs::create_dir_all(b.parent().unwrap()).unwrap();
        for path in [&a, &b] {
            std::fs::write(path, b"x").unwrap();
            std::fs::write(path.with_extension("ucas"), b"x").unwrap();
        }
        let key = |p: &Path, reader: &str, build: &str, map: &str| unread_key(p, reader, build, map, &files_id(p).unwrap());
        let store = d.path().join("unjudged.json");
        let keys = [&a, &b].map(|p| (key(p, "r", "g", "m"), 1));
        crate::xtra_unjudged::save(&store, &keys.into());
        let saved = crate::xtra_unjudged::load(&store);
        assert!(serde_json::from_slice::<HashMap<String, Done>>(&std::fs::read(store).unwrap()).is_err());
        let ask = |r: &str, g: &str, m: &str| [&a, &b].map(|p| !saved.contains_key(&key(p, r, g, m)));
        assert_eq!(ask("r", "g", "m"), [false, false]);
        let now = key(&a, "r", "g", "m");
        let legacy = now.strip_suffix(concat!("|", env!("REPAKXTRA_MESH_READ_LOGIC"))).unwrap();
        assert!(!saved.contains_key(legacy));
        assert!(!saved.contains_key(&format!("{legacy}|another-reader")));
        assert_eq!(ask("new", "g", "m"), [true, true]);
        assert_eq!(ask("r", "patch", "m"), [true, true]);
        assert_eq!(ask("r", "g", "map"), [true, true]);
        std::fs::write(a.with_extension("ucas"), b"changed").unwrap();
        assert_eq!(ask("r", "g", "m"), [true, false]);
    }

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
            let vanilla = crate::xtra_vfx::vanilla_dir(&paks.to_string_lossy(), &usmap).unwrap();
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
        let done = |parser: &str, build: &str, read, reason: Option<&str>, taken: &[&str]| Done { game: 200, files: files.clone(), build: build.into(), parser: parser.into(), reason: reason.map(Into::into), skeletons: Some(vec![("s".into(), (100, 5))]), taken: taken.iter().map(|s| s.to_string()).collect(), read };
        let at = |parser: &str| crate::xtra_broken::decoder_key(&utoc, parser);
        let set = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<HashSet<_>>();
        let mut all = HashMap::from([(at(mine), done(mine, "g1", 1, Some("x"), &["s|b"]))]);
        assert_eq!(found_now(&all, &utoc, "g1").as_deref(), Some("x"));
        assert_eq!(found_now(&all, &utoc, "g2"), None, "another game, newer or older: nothing is said until it was read there");
        assert!(holds(&all[&at(mine)], |_| Some((100, 5))), "its skeleton is where it was");
        let d = &all[&at(mine)];
        let can_keep = |build| crate::xtra_vfx_names::can_carry(dir.path(), &mut HashMap::new(), d.game, &d.build, 200, build);
        assert!(can_keep("g1"));
        assert!(!can_keep("g2"), "the skeleton date alone cannot carry a changed payload");
        assert!(!holds(&all[&at(mine)], |_| Some((90, 6))) && !holds(&all[&at(mine)], |_| None), "another copy, or gone");
        assert_eq!(taken_before(&all, &utoc), set(&["s|b"]));
        all.insert(at("other"), done("other", "g2", 2, None, &[]));
        assert_eq!(taken_before(&all, &utoc), set(&[]), "a newer reading found none: the older one's word is gone");
        let keys = HashSet::from([crate::xtra_broken::checked_key(&utoc)]);
        assert_eq!(forget_in(&mut all, &keys), 2);
        assert_eq!((all.len(), taken_before(&all, &utoc)), (1, set(&[])), "Scan keeps the newest reading's word, also when it is none");
        let mut one = HashMap::from([(at(mine), done(mine, "g1", 1, Some("x"), &["s|b"]))]);
        forget_in(&mut one, &keys);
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
