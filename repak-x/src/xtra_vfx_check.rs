//! repakxtra: checks whether a mod's material instances were built for this game version, by their shader data against the game's current and older copies
//! Their property layout is read too, since an older layout crashes the game and a file's date does not show it. Matching no copy is not flagged
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::State;

use crate::vfx_updater::progress::NoOpProgressSink;
use crate::vfx_updater::uasset_tool::{run_vfx_uat_request, VfxUatRequest};
use crate::AppState;
use crate::xtra_scan_pass::{Answer, Halt, Progress};
use crate::xtra_vfx_names::checked_files;

#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VfxCheck {
    /// outdated (built for an older version), current (all built for this one), custom (built by the modder: no badge)
    /// unknown (the check did not finish), none (no material instance of the game's, or none with shader data of its own)
    verdict: &'static str,
    outdated: Vec<String>,
    current: Vec<String>,
    unknown: Vec<String>,
    /// Stored in an older game build's property layout (xtra_mi_layout.rs), so outdated whatever their shader data says
    old_layout: Vec<String>,
    /// why it is unknown: empty (no shader data of its own), unreadable (the game's older copies), layout (not told), classes (file list not read)
    /// elsewhere means it matches no game version, so the modder built it. Layout and classes are looked at again by the next scan
    why: Option<&'static str>,
    /// not known for want of a date, mappings, or a container that may be had later: the next scan looks again
    #[serde(skip)]
    again: bool,
    /// Only the updater requests a staged repair. A manual check never writes a mod.
    staged: bool,
}

#[derive(Debug, PartialEq, Clone, Copy)]
enum Built {
    Current,
    Older,
    Unknown,
    /// no shader data of its own (the eyes: 20 characters), the same in every game version, so it tells nothing
    Empty,
}

/// Shader data shorter than this is no evidence either way (a material instance without its own: 20 characters).
const MIN_SHADER_DATA: usize = 64;

/// each material's verdict from the game's current shader data and the fingerprints of older copies
fn verdicts(of_mod: &HashMap<String, String>, current: &HashMap<String, String>, older: &[HashMap<String, u64>]) -> HashMap<String, Built> {
    of_mod
        .iter()
        .filter(|(k, _)| current.contains_key(*k))
        .map(|(k, mine)| {
            let b = if mine.len() < MIN_SHADER_DATA {
                Built::Empty
            } else if current.get(k) == Some(mine) {
                Built::Current
            } else if older.iter().any(|v| v.get(k) == Some(&crate::xtra_broken::fingerprint(mine))) {
                Built::Older
            } else {
                Built::Unknown
            };
            (k.clone(), b)
        })
        .collect()
}

/// Whether a file under a work folder is one of the material instances `names` (bare names, lowercase).
fn wanted(e: &walkdir::DirEntry, names: &HashSet<String>, ext: &str) -> bool {
    e.path().extension().is_some_and(|x| x == ext) && e.path().file_stem().is_some_and(|s| names.contains(&s.to_string_lossy().to_lowercase()))
}

/// The packages among `names` under `dir`: their paths there, without the extension.
fn packages(dir: &Path, names: &HashSet<String>) -> Vec<String> {
    walkdir::WalkDir::new(dir)
        .into_iter()
        .flatten()
        .filter(|e| wanted(e, names, "uasset"))
        .filter_map(|e| Some(e.path().strip_prefix(dir).ok()?.with_extension("").to_string_lossy().replace('\\', "/")))
        .collect()
}

/// reads the shader data of each file in parallel, parsing each whole so a rejected document is still rejected
fn shader_of(dir: &Path, rels: &[String]) -> HashMap<String, String> {
    use rayon::prelude::*;
    // four at a time: each holds a whole document and its parse, so memory stays bounded whatever the mod
    static POOL: std::sync::OnceLock<Option<rayon::ThreadPool>> = std::sync::OnceLock::new();
    let one = |r: &String| {
        let text = std::fs::read_to_string(dir.join(format!("{r}.json"))).ok()?;
        let json: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
        let extras: String = json["Exports"].as_array()?.iter().filter_map(|x| x["Extras"].as_str()).collect();
        Some((r.replace('\\', "/").to_lowercase(), extras))
    };
    match POOL.get_or_init(|| rayon::ThreadPoolBuilder::new().num_threads(4).build().ok()) {
        Some(pool) => pool.install(|| rels.par_iter().filter_map(one).collect()),
        // without a pool, one at a time
        None => rels.iter().filter_map(one).collect(),
    }
}

/// extracts the named packages, on the command line when it ships, so the next mod extracts while this one decodes
async fn extract(paks: &Path, mod_utoc: Option<&Path>, names: &[String], out: &Path) -> Result<Vec<String>, String> {
    let _ = std::fs::remove_dir_all(out);
    let req = VfxUatRequest {
        action: "extract_iostore_legacy",
        game_paks: Some(paks.to_string_lossy().to_string()),
        mod_path: mod_utoc.map(|m| m.to_string_lossy().to_string()),
        output_path: Some(out.to_string_lossy().to_string()),
        filter_patterns: Some(names.to_vec()),
        with_deps: Some(false),
        ..Default::default()
    };
    let r = run_vfx_uat_request(&PathBuf::new(), &req).await?;
    if !r.success {
        return Err(r.message);
    }
    Ok(packages(out, &names.iter().map(|n| bare(n)).collect()))
}

/// Bare-name mod extracts also pull same-named vanilla files; drop same-named vanilla copies per name and return None if any name only extracted a vanilla copy or nothing matched.
fn mod_extracted_only(extracted: Vec<String>, mod_files: &[String]) -> Option<Vec<String>> {
    if extracted.is_empty() {
        return Some(extracted);
    }
    let owned: HashSet<String> = mod_files
        .iter()
        .filter(|f| crate::xtra_broken::is_package(f))
        .map(|f| crate::xtra_unjudged::written_rel(&crate::xtra_niagara::package_rel(f)).to_lowercase())
        .collect();
    let mut owned_by_name: HashMap<String, HashSet<String>> = HashMap::new();
    for p in &owned {
        owned_by_name.entry(bare(p)).or_default().insert(p.clone());
    }
    let owned_names: HashSet<String> = extracted
        .iter()
        .filter(|r| owned.contains(&r.to_lowercase()))
        .map(|r| bare(r))
        .collect();
    if owned_names.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(extracted.len());
    for r in extracted {
        let rl = r.to_lowercase();
        let bn = bare(&r);
        if owned.contains(&rl) {
            out.push(r);
        } else if owned_names.contains(&bn) {
            continue;
        } else if rl.starts_with("marvel/content/") && owned_by_name.get(&bn).is_some_and(|paths| !paths.contains(&rl)) {
            return None;
        } else {
            out.push(r);
        }
    }
    Some(out)
}

/// "Marvel/Content/X/MI_A.uasset" or "MI_A" is "mi_a": what packages() matches extracted files by.
fn bare(name: &str) -> String {
    let n = name.rsplit(['/', '\\']).next().unwrap_or(name).to_lowercase();
    n.strip_suffix(".uasset").map(str::to_string).unwrap_or(n)
}

/// filters by full package paths, since a bare name makes the tool test every game package against every pattern
pub(crate) fn filters_of(mics: &[String], files: &[String]) -> Vec<String> {
    let mut by_key: HashMap<String, &String> = files.iter().filter(|f| crate::xtra_broken::is_package(f)).map(|f| (crate::xtra_broken::match_key(f), f)).collect();
    // only paths indexed as written under Marvel/ are used whole, other spellings go as bare names for the slower search
    let indexed = |f: &&String| f.replace('\\', "/").trim_start_matches("../").starts_with("Marvel/");
    let mut out: Vec<String> = mics.iter().map(|k| by_key.remove(k).filter(indexed).cloned().unwrap_or_else(|| k.rsplit('/').next().unwrap_or(k).to_string())).collect();
    out.sort();
    out.dedup();
    out
}

/// The packages `rels` extracted under `out`, decoded into `json`: their shader data.
async fn decode(out: &Path, rels: &[String], usmap: &str, json: &Path) -> Result<HashMap<String, String>, String> {
    if rels.is_empty() {
        return Ok(HashMap::new());
    }
    std::fs::write(out.join("uasset_list.txt"), rels.join("\n")).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(json);
    crate::vfx_updater::pipeline::step_convert_mod_to_json(&PathBuf::new(), usmap, &out.to_string_lossy(), &json.to_string_lossy(), &NoOpProgressSink).await?;
    whole(shader_of(json, rels), rels)
}

/// a decode missing one of its files is an error and is tried again, never judged by the rest
/// Nor is a file that today's mappings are taken not to read
fn whole(read: HashMap<String, String>, rels: &[String]) -> Result<HashMap<String, String>, String> {
    match rels.iter().find(|r| !read.contains_key(&r.replace('\\', "/").to_lowercase())) {
        Some(r) => Err(format!("{r} was not decoded")),
        None => Ok(read),
    }
}

/// extract, then decode into `json`.
async fn read(paks: &Path, mod_utoc: Option<&Path>, names: &[String], usmap: &str, out: &Path, json: &Path) -> Result<HashMap<String, String>, String> {
    let rels = extract(paks, mod_utoc, names, out).await?;
    decode(out, &rels, usmap, json).await
}

/// links the game's global container and this one into a folder, since the tool cannot be pointed at one container
pub(crate) fn alone(container: &Path, bases: &[PathBuf], name: &str) -> Option<PathBuf> {
    let paks = container.parent()?;
    bases.iter().map(|b| b.join(name)).find(|dir| {
        let _ = std::fs::remove_dir_all(dir);
        let linked = std::fs::create_dir_all(dir).is_ok()
            && [paks.join("global.utoc"), paks.join("global.ucas"), container.to_path_buf(), container.with_extension("ucas")]
                .iter()
                .all(|f| std::fs::hard_link(f, dir.join(f.file_name().unwrap_or_default())).is_ok());
        if !linked {
            let _ = std::fs::remove_dir_all(dir);
        }
        linked
    })
}

/// One check at a time: they share the command line's cached game and their work folders.
pub(crate) static CHECKING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// A user check also searches older containers for materials matching no current copy.
async fn check(mod_path: &Path, usmap: &str, state: &Arc<Mutex<AppState>>, repair_output: Option<(PathBuf, String)>) -> Result<VfxCheck, String> {
    let mods_dir = state.lock().unwrap().game_path.clone();
    let paks = crate::xtra_broken::paks_dir(&mods_dir).ok_or("Set the mods folder in Settings > General first")?;
    let build = crate::xtra_vfx::build_hash(&paks).ok_or(CHANGED)?;
    let _one = CHECKING.lock().await;
    let work = std::env::temp_dir().join("repak-x").join("xcheck").join(std::process::id().to_string());
    // beside the game's Paks (never in it: the game reads only Paks), for a game on another drive than the temp folder
    let beside = paks.parent().map(|c| c.join(".repakxtra-check"));
    let bases: Vec<PathBuf> = [Some(work.clone()), beside.clone()].into_iter().flatten().collect();
    let r = check_in(mod_path, usmap, &mods_dir, &paks, Some(&work), &bases, state, repair_output, &build).await;
    // every exit, the early ones too
    let _ = std::fs::remove_dir_all(&work);
    if let Some(b) = beside {
        let _ = std::fs::remove_dir_all(b);
    }
    r
}

fn none() -> VfxCheck {
    VfxCheck { verdict: "none", outdated: vec![], current: vec![], unknown: vec![], old_layout: vec![], why: None, again: false, staged: false }
}

/// A mod with no material instance found: none, or not known when its file list with classes could not be read.
fn no_materials(game: (u64, &str), utoc: &Path, of: (u64, u64), all_known: bool) -> VfxCheck {
    if all_known {
        crate::xtra_broken::forget_uncertain(utoc); // what an earlier look could not read, this one did
        return none();
    }
    crate::xtra_broken::record_uncertain(game, utoc, of, "The asset list could not be fully read. Compatibility could not be verified. This is a precaution, not a confirmed fault.".into());
    VfxCheck { verdict: "unknown", why: Some("classes"), ..none() }
}

// The updater selects a .utoc. The hybrid listing must read its enabled or disabled PAK.
fn check_details(mod_path: &Path, state: &Arc<Mutex<AppState>>) -> Result<crate::ModDetails, String> {
    let main = crate::xtra_vfx_names::main_file(mod_path)?;
    crate::compute_mod_details_for(&main, mod_path.to_owned(), state)
}

pub(crate) fn selected_toc(path: &Path) -> Result<PathBuf, String> {
    let mut base = crate::xtra_bundle::owner(path).ok_or("Ambiguous mod name")?.into_os_string();
    base.push(".utoc");
    Ok(base.into())
}

/// A check without a work folder can only clear a queued update if no repair or Library record is needed.
pub(crate) async fn can_pack_ahead(path: &Path, usmap: &str, state: &Arc<Mutex<AppState>>) -> bool {
    if !crate::xtra_native_route::enabled() { return false; }
    let mods_dir = state.lock().unwrap().game_path.clone();
    let Some(paks) = crate::xtra_broken::paks_dir(&mods_dir) else { return false };
    let Some(build) = crate::xtra_vfx::build_hash(&paks) else { return false };
    check_in(path, usmap, &mods_dir, &paks, None, &[], state, None, &build).await
        .is_ok_and(|out| out.why == Some("names") && !out.staged)
}

#[tauri::command]
pub async fn xtra_vfx_can_pack_ahead(mod_path: String, usmap_path: String, state: State<'_, Arc<Mutex<AppState>>>) -> Result<bool, String> {
    Ok(can_pack_ahead(Path::new(&mod_path), &usmap_path, state.inner()).await)
}

/// `build`: the game as it was when the check was asked for, its mappings picked for it.
#[allow(clippy::too_many_arguments)]
async fn check_in(mod_path: &Path, usmap: &str, mods_dir: &Path, paks: &Path, work: Option<&Path>, bases: &[PathBuf], state: &Arc<Mutex<AppState>>, repair_output: Option<(PathBuf, String)>, build: &str) -> Result<VfxCheck, String> {
    const WAIT: &str = "This check needs its turn";
    let ahead = work.is_none();
    if build.is_empty() { return Err(CHANGED.into()); }
    let utoc = selected_toc(mod_path)?;
    let was = checked_files(&utoc)?;
    let details = check_details(&utoc, state)?;
    if details.unread() {
        return Err("The mod's file list could not be read. Close what uses the mod and check it again.".into());
    }
    // classes come from the listing where the name does not tell, run off the async workers
    let (p, u, f) = (paks.to_path_buf(), utoc.clone(), details.files.clone());
    let (names, (mics, all_known)) = tauri::async_runtime::spawn_blocking(move || {
        let names = crate::xtra_vfx_names::mismatch(&|| crate::xtra_iostore_read::Index::stock(&p, &crate::xtra_iostore_read::aes_key()), &u, &f);
        let materials = if ahead {
            crate::xtra_broken::material_instances_by(crate::xtra_broken::asset_builds(&p).as_deref(), &f,
                || Some(crate::xtra_uat_cli::listing_saved(&u, &p))).unwrap_or_default()
        } else { crate::xtra_broken::material_instances(&p, &u, &f) };
        (names, materials)
    }).await.map_err(|e| e.to_string())?;
    let all_known = all_known && !details.unlisted;
    if ahead && (!all_known || mics.is_empty() || !matches!(names, Ok(true))) { return Err(WAIT.into()); }
    let repair_output = repair_output.filter(|_| matches!(names, Ok(true)));
    let checked = |materials: VfxCheck| {
        if materials.verdict == "outdated" { return Ok(materials); }
        match names {
            Ok(true) => Ok(VfxCheck { verdict: "outdated", why: Some("names"), ..materials }),
            Ok(false) => Ok(materials),
            Err(e) => {
                log::warn!("Package names not checked: {e}");
                Ok(VfxCheck { verdict: "unknown", why: Some("names_unread"), ..materials })
            }
        }
    };
    if !all_known {
        crate::xtra_switches::tool_may()?;
    }
    if mics.is_empty() {
        let game = crate::xtra_broken::game_updated(mods_dir);
        if checked_files(&utoc)? != was || crate::xtra_vfx::build_hash(paks).as_deref() != Some(build) {
            return Err(CHANGED.into());
        }
        if details.unlisted {
            return Ok(VfxCheck { verdict: "unknown", why: Some("classes"), ..none() }); // nothing is kept of it
        }
        return checked(no_materials((game, build), &utoc, crate::xtra_vfx_names::bundle_stamp(&was), all_known));
    }
    let mappings = crate::xtra_vfx::usmap_hash(usmap);
    let told = if crate::xtra_native_route::enabled() && all_known {
        let (p, u, m) = (paks.to_owned(), utoc.clone(), usmap.to_string());
        let told = tauri::async_runtime::spawn_blocking(move || crate::xtra_scan_pass::materials_told(&p, &m, &u)).await.map_err(|e| e.to_string())?;
        let told = told.and_then(|a| from_pass(&a.0, &a.1, mics.len(), true));
        told.map_err(|e| log::info!("[vfx check] {}: checked with UAssetTool, {e}", utoc.display())).ok()
    } else {
        None
    };
    let mut materials = if let Some(out) = told {
        let game = (!ahead).then(|| crate::xtra_broken::game_updated(mods_dir));
        if !unchanged(&utoc, &was, paks, build, usmap, &mappings)? {
            return Err(CHANGED.into());
        }
        // Only a complete native read with no comparable shaders leaves the Library alone.
        let Some(game) = game else {
            return if out.verdict == "none" { checked(out) } else { Err(WAIT.into()) };
        };
        out.keep(crate::xtra_native_route::MATERIALS, (game, build), &utoc, crate::xtra_vfx_names::bundle_stamp(&was), has_niagara(&details.files))?;
        out
    } else {
        let work = work.ok_or(WAIT)?;
        let extracted = extract(paks, Some(&utoc), &filters_of(&mics, &details.files), &work.join("mod")).await?;
        let Some(rels) = mod_extracted_only(extracted, &details.files) else {
            return checked(VfxCheck { verdict: "unknown", why: Some("classes"), ..none() });
        };
        // never deferred: none is a mod that was replaced meanwhile
        finish(mod_path, usmap, mods_dir, paks, work, bases, &details.files, all_known, &rels, true, false, &was, !details.unlisted, build, None).await?.ok_or_else(|| CHANGED.to_string())?
    };
    // Niagara needs its own Library verdict. Use the shader result here, without saving a general clearance.
    if let Some((output, apart)) = repair_output.filter(|_| all_known && materials.materials_verified()) {
        let (game, source) = (paks.to_owned(), utoc.clone());
        materials.staged = tauri::async_runtime::spawn_blocking(move || {
            crate::xtra_vfx_names::stage(&game, &source, &output, Some(&apart))
        }).await.map_err(|e| e.to_string())??;
        if checked_files(&utoc)? != was || crate::xtra_vfx::build_hash(paks).as_deref() != Some(build) {
            return Err(CHANGED.into());
        }
    }
    checked(materials)
}

fn has_niagara(files: &[String]) -> bool {
    files.iter().any(|f| {
        let n = f.replace('\\', "/").rsplit('/').next().unwrap_or_default().to_ascii_lowercase();
        (n.starts_with("ns_") || n.starts_with("ne_")) && n.ends_with(".uasset")
    })
}

const CHANGED: &str = "The mod or the game changed while it was checked. Check it again.";

// deep-search results per container file (size, time, decoder, USMAP): each material's shader data as a fingerprint, or None if the container lacks it
// Read once per material rather than once per mod. Entries for containers that changed (a game update) are dropped when it loads

type Found = HashMap<String, HashMap<String, Option<u64>>>;
/// `added`: it holds answers the saved file does not.
#[derive(Default)]
struct Kept {
    all: Found,
    added: bool,
}
static FOUND: Mutex<Option<Kept>> = Mutex::new(None);

fn found_store() -> PathBuf {
    crate::app_dir().join("repakxtra-deep-found.json")
}

/// Include each payload part as well as the index, decoder and mappings.
fn found_key(container: &Path, usmap: &str) -> Option<String> {
    let generation = crate::xtra_broken::gen_of(container);
    (generation != 0).then(|| format!("{}|g{generation}|{}|{}", crate::xtra_broken::checked_key(container), crate::xtra_vfx::parser_id(), crate::xtra_vfx::usmap_hash(usmap)))
}

/// Runs `f` on the kept answers, loaded once (only the ones whose container is still that file).
fn with_found<T>(f: impl FnOnce(&mut Kept) -> T) -> T {
    let mut slot = FOUND.lock().unwrap_or_else(|e| e.into_inner());
    let all = slot.get_or_insert_with(|| {
        let mut all: Found = std::fs::read_to_string(found_store()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        all.retain(|k, _| {
            let mut p = k.split('|');
            let (Some(path), Some(id)) = (p.next(), p.next()) else { return false };
            id == format!("g{}", crate::xtra_broken::gen_of(Path::new(path)))
        });
        Kept { all, added: false }
    });
    f(all)
}

impl Kept {
    fn add(&mut self, container: &str, got: HashMap<String, Option<u64>>) {
        let here = self.all.entry(container.to_string()).or_default();
        for (k, fp) in got {
            self.added |= here.get(&k) != Some(&fp);
            here.insert(k, fp);
        }
    }

    /// The file's text, when it holds answers the saved one does not (10 MB, and most mods add none).
    fn to_save(&mut self) -> Option<String> {
        std::mem::take(&mut self.added).then(|| serde_json::to_string(&self.all).unwrap_or_default())
    }
}

fn save_found() {
    // one at a time, from the text to the rename: the older of two must not land last
    static SAVING: Mutex<()> = Mutex::new(());
    let _one = SAVING.lock().unwrap_or_else(|e| e.into_inner());
    let Some(text) = with_found(Kept::to_save) else { return };
    let store = found_store();
    let tmp = store.with_extension("json.tmp");
    if std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, store)).is_err() {
        with_found(|kept| kept.added = true); // the next save tries again
    }
}

/// Whether the mod, the game, and the mappings are still those an answer was read from.
fn unchanged(utoc: &Path, was: &crate::xtra_uat_cli::Files, paks: &Path, build: &str, usmap: &str, mappings: &str) -> Result<bool, String> {
    Ok(checked_files(utoc)? == *was && crate::xtra_vfx::build_hash(paks).as_deref() == Some(build) && crate::xtra_vfx::usmap_hash(usmap) == mappings)
}

/// the rest of a check after the material extract: may defer the deep search, and keeps nothing for a mod replaced since
#[allow(clippy::too_many_arguments)]
async fn finish(mod_path: &Path, usmap: &str, mods_dir: &Path, paks: &Path, work: &Path, bases: &[PathBuf], files: &[String], all_known: bool, rels: &[String], deep: bool, defer: bool, was: &crate::xtra_uat_cli::Files, whole: bool, build: &str, decoded: Option<&str>) -> Result<Option<VfxCheck>, String> {
    let utoc = selected_toc(mod_path)?;
    // the mappings the mod's decode is of: any others at the end, and nothing is kept
    let mappings = decoded.map_or_else(|| crate::xtra_vfx::usmap_hash(usmap), str::to_string);
    // each step's seconds, logged once per mod: what a slow check spent its time on
    let t = std::time::Instant::now();
    let mine = if decoded.is_some() { crate::xtra_vfx_check::whole(shader_of(&work.join("mod_json"), rels), rels)? } else { decode(&work.join("mod"), rels, usmap, &work.join("mod_json")).await? };
    let t_decode = t.elapsed().as_secs_f64();
    // the game's current copies, extracted and decoded once per game build and USMAP, shared by every mod
    let vanilla = crate::xtra_vfx::vanilla_for(build, usmap);
    let (_, game_json) = crate::xtra_niagara::game_copies(&paks.to_string_lossy(), usmap, rels, work, &vanilla, &NoOpProgressSink).await?;
    let current = shader_of(&game_json, rels);
    let t_game = t.elapsed().as_secs_f64();
    if defer && verdicts(&mine, &current, &[]).values().any(|b| *b == Built::Unknown) {
        return Ok(None);
    }
    let mut older: Vec<HashMap<String, u64>> = Vec::new();
    let mut unreadable = false;
    // the older copies: each game container alone, newest first, until every one of the mod's is placed (or none is left)
    let mut containers: Vec<_> = crate::xtra_broken::game_containers(paks).into_iter().filter(|c| !c.0.file_stem().is_some_and(|s| s.eq_ignore_ascii_case("global"))).collect();
    containers.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.cmp(&b.0)));
    // a container that lists no package of a material's name is skipped, since the tool's filter matches path parts
    let lists = if deep { crate::xtra_broken::names_of(paks) } else { None };
    for (i, c) in containers.iter().enumerate().filter(|_| deep) {
        let container = &c.0;
        let held = |k: &str| lists.as_ref().and_then(|l| l.names().hold(c, k.rsplit('/').next().unwrap_or(k)));
        let open: Vec<String> = verdicts(&mine, &current, &older).into_iter().filter(|(_, b)| *b == Built::Unknown).map(|(k, _)| k).collect();
        if open.is_empty() {
            break;
        }
        // what an earlier mod's search already read from this container
        let key = found_key(container, usmap);
        let mut here: HashMap<String, u64> = HashMap::new();
        let mut ask = Vec::new();
        with_found(|kept| {
            let known = key.as_ref().and_then(|k| kept.all.get(k));
            for k in &open {
                match known.and_then(|m| m.get(k)) {
                    Some(Some(fp)) => {
                        here.insert(k.clone(), *fp);
                    }
                    Some(None) => {} // not in this container
                    None if held(k) == Some(false) => {} // it lists none of that name
                    None => ask.push(k.clone()),
                }
            }
        });
        if !ask.is_empty() {
            let Some(dir) = alone(container, bases, &format!("alone{i}")) else {
                unreadable = true; // no folder could link it: the rest stays not known, and the toast says why
                break;
            };
            let wanted: Vec<String> = ask.iter().map(|k| k.rsplit('/').next().unwrap_or(k).to_string()).collect::<HashSet<_>>().into_iter().collect();
            let found = read(&dir, None, &wanted, usmap, &work.join(format!("alone{i}_out")), &work.join(format!("alone{i}_json"))).await;
            let _ = std::fs::remove_dir_all(&dir);
            match found {
                Ok(v) => {
                    // a bare-name extract brings every package of that name, so an asked-for one that is missing is not in this container
                    let lists_it = |k: &str| lists.as_ref().and_then(|l| l.names().hold_path(c, k)).unwrap_or_else(|| crate::xtra_broken::container_may_hold(container, &crate::xtra_broken::match_key(&format!("{k}.uasset"))).unwrap_or(true));
                    let (read, lost): (Vec<&String>, Vec<&String>) = ask.iter().partition(|k| v.contains_key(*k) || !lists_it(k));
                    unreadable |= !lost.is_empty();
                    let got: HashMap<String, Option<u64>> = read.into_iter().map(|k| (k.clone(), v.get(k).map(|s| crate::xtra_broken::fingerprint(s)))).collect();
                    for (k, fp) in &got {
                        if let Some(fp) = fp {
                            here.insert(k.clone(), *fp);
                        }
                    }
                    if let Some(key) = &key {
                        with_found(|kept| kept.add(key, got));
                    }
                }
                Err(_) => unreadable = true, // not kept: the next check tries again
            }
        }
        older.push(here);
    }
    if deep {
        save_found();
    }
    let t_deep = t.elapsed().as_secs_f64();
    let mut out = none();
    let mut all: Vec<_> = verdicts(&mine, &current, &older).into_iter().collect();
    all.sort_by(|a, b| a.0.cmp(&b.0));
    for (k, b) in all {
        let name = k.rsplit('/').next().unwrap_or(&k).to_string();
        match b {
            Built::Current => out.current.push(name),
            Built::Older => out.outdated.push(name),
            Built::Unknown => out.unknown.push(name),
            // no shader data of its own: the same in every version, so no evidence either way (its layout is still read)
            Built::Empty => {}
        }
    }
    // The mod's date narrows the mapping search. Only its decoded contents can establish an outdated layout.
    let written = std::fs::metadata(&utoc).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    let written = crate::xtra_stamp::made(&utoc, written);
    let (age, settled) = crate::xtra_usmap_diff::age(&["MaterialInstanceBasePropertyOverrides", "MaterialInstance", "MaterialInstanceConstant"], written).await;
    // today's decode is the one just made (mod_json): the relayout reads it rather than decoding the same files again
    let layout = crate::xtra_mi_layout::relayout(usmap, &work.join("mod"), rels, age.for_scan(), written, crate::xtra_mi_layout::Game::Json(&game_json), Some(&work.join("mod_json")), &work.join("relayout"), &NoOpProgressSink).await;
    let layout_ok = layout.as_ref().is_ok_and(|r| r.complete);
    let t_all = t.elapsed().as_secs_f64();
    log::info!("[vfx check] {}: {} materials, decode {t_decode:.1}s, game copies {:.1}s, deep {:.1}s, relayout {:.1}s", mod_path.display(), rels.len(), t_game - t_decode, t_deep - t_game, t_all - t_deep);
    if let Ok(r) = &layout {
        // lowercase, as the shader data's names are
        out.of_old_layout(r.files.iter().chain(&r.failed).map(|k| k.rsplit('/').next().unwrap_or(k).to_lowercase()).collect());
    }
    let complete = layout_ok && all_known;
    out.judge(unreadable, complete && !unreadable && deep);
    // current only when every material was found and its layout told, else unknown and checked again
    if matches!(out.verdict, "current" | "none") && !complete {
        out.verdict = "unknown";
        out.unknown.append(&mut out.current);
        out.why = Some(if all_known { "layout" } else { "classes" });
    }
    out.again = out.verdict == "unknown" && (unreadable || !layout_ok && (!settled || layout.as_ref().map_or(true, |r| r.no_usmap)));
    // the Needs VFX update flag follows the verdict whatever the date, but only for mods without Niagara files
    let niagara = has_niagara(files);
    let game = crate::xtra_broken::game_updated(mods_dir);
    // replaced meanwhile, or the game was updated: the answer is of neither
    if !unchanged(&utoc, was, paks, build, usmap, &mappings)? {
        // an error, not None: None says "left for the deep pass", and the relayout may have rewritten this extract (never kept)
        return Err(CHANGED.to_string());
    }
    out.again |= !whole || !all_known;
    if !whole && out.verdict != "outdated" {
        // nothing is said of it, and nothing kept: the half that could not be listed may be there the next time
        return Ok(Some(out));
    }
    let of = crate::xtra_vfx_names::bundle_stamp(was); // and what is kept is kept of that file, whatever comes in now
    out.keep(crate::xtra_vfx::parser_id(), (game, build), &utoc, of, niagara)?;
    if out.verdict == "unknown" {
        let reason = if !complete {
            "The material check could not fully establish the layout or asset list. Compatibility could not be verified. This is a precaution, not a confirmed fault or a required repair."
        } else {
            "The game's older files could not be read to compare its materials with. Compatibility could not be verified. This is a precaution, not a confirmed fault or a required repair."
        };
        crate::xtra_broken::record_uncertain((game, build), &utoc, of, reason.into());
    }
    Ok(Some(out))
}

/// What `finish` says of a mod, from the pass's answers for its layout and its shaders. An error leaves the mod to the tool. `none_holds`: with nothing to compare here, the tool would record nothing either.
fn from_pass(layout: &Answer, shaders: &Answer, materials: usize, none_holds: bool) -> Result<VfxCheck, String> {
    crate::xtra_scan_pass::all_told(layout, shaders, materials)?;
    let from = &shaders.shaders;
    let mut out = VfxCheck { outdated: from.outdated.clone(), current: from.current.clone(), unknown: from.elsewhere.clone(), ..none() };
    out.of_old_layout(layout.old_materials.clone());
    out.judge(false, true);
    // by a bare name the tool's extract brings the game's own of that name too, which it then calls current
    if out.verdict == "none" && !none_holds { return Err("nothing to compare, by bare names".into()); }
    Ok(out)
}

impl VfxCheck {
    /// These are stored in an older layout, so outdated whatever their shaders say.
    fn of_old_layout(&mut self, mut old: Vec<String>) {
        old.sort();
        old.dedup();
        for n in &old {
            self.current.retain(|c| c != n);
            self.unknown.retain(|c| c != n);
            if !self.outdated.contains(n) {
                self.outdated.push(n.clone());
            }
        }
        self.old_layout = old;
    }
    /// The verdict of the names told so far. `searched`: every older build was searched and the layout read whole.
    fn judge(&mut self, unreadable: bool, searched: bool) {
        self.why = (!self.unknown.is_empty()).then_some(if unreadable { "unreadable" } else { "elsewhere" });
        self.verdict = if !self.outdated.is_empty() {
            "outdated"
        } else if !self.unknown.is_empty() {
            // custom proves only where it was not built, so no badge
            if searched { "custom" } else { "unknown" }
        } else if !self.current.is_empty() {
            "current"
        } else {
            "none"
        };
    }
    /// Saves for the Library what is known of the mod's materials. A clearance covers those only, never meshes or animations, so the date rule keeps judging the rest.
    fn keep(&self, reader: &str, game: (u64, &str), utoc: &Path, of: (u64, u64), niagara: bool) -> Result<(), String> {
        if self.verdict == "outdated" || self.clears_library(niagara) {
            crate::xtra_broken::record_check(reader, game, utoc, of, self.verdict == "outdated", !self.old_layout.is_empty())?;
        } else if self.settles(reader) {
            // an earlier unknown goes, so the date and Niagara checks judge the mod again
            crate::xtra_broken::forget_uncertain(utoc);
        }
        Ok(())
    }
    /// Whether it answers what an earlier look could not tell. The native reader with nothing to compare does not: what UAssetTool could not read, it did not read either.
    fn settles(&self, reader: &str) -> bool {
        self.verdict != "unknown" && !(self.verdict == "none" && reader.starts_with(crate::xtra_native_route::NATIVE))
    }
    fn materials_verified(&self) -> bool { matches!(self.verdict, "current" | "custom") }
    fn clears_library(&self, niagara: bool) -> bool { self.materials_verified() && !niagara }
}

static USER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Whether a Check for update the user started is running (background scans step aside).
pub(crate) fn user_checking() -> bool {
    USER.load(std::sync::atomic::Ordering::Relaxed) > 0
}

/// Check for VFX update: whether the mod at `mod_path` (its .pak or .bak_repak) was built for this game version.
#[tauri::command]
pub async fn xtra_vfx_check(mod_path: String, usmap_path: String, repair_run: Option<String>, apart: Option<String>, state: State<'_, Arc<Mutex<AppState>>>) -> Result<VfxCheck, String> {
    run(&mod_path, &usmap_path, repair_run, apart, state.inner()).await
}

pub(crate) async fn run(mod_path: &str, usmap_path: &str, repair_run: Option<String>, apart: Option<String>, state: &Arc<Mutex<AppState>>) -> Result<VfxCheck, String> {
    let repair_output = repair_run.as_deref().map(crate::xtra_vfx::repair_stage).transpose()?.map(|out| (out, apart.unwrap_or_else(|| mod_path.to_string())));
    USER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let r = check(Path::new(mod_path), usmap_path, state, repair_output).await;
    USER.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    r
}

// a background check of mods made before a game update but installed after it, which the date check misses
// The Library runs it once after each game update. One found built for an older version gets its Needs VFX update flag

pub(crate) fn scan_store() -> PathBuf {
    crate::app_dir().join("repakxtra-vfx-check-scan-v2.json") // v2: reads the layout too, so every mod is looked at again once
}

/// Per mod and decoder, keep the bundle stamp, game update time and stock generation.
pub(crate) type Scanned = HashMap<String, (u64, u64, u64, String)>;

pub(crate) fn load_scanned(store: &Path) -> Scanned {
    crate::xtra_datadir::read_store(store).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// needs a look when never checked as this file, or not since the game's last update. Kept per decoder
pub(crate) fn scan_miss(done: &Scanned, utoc: &Path, game: u64, build: &str) -> Option<&'static str> {
    miss_by(&crate::xtra_native_route::readers(), done, utoc, game, build)
}

fn miss_by(readers: &[&str], done: &Scanned, utoc: &Path, game: u64, build: &str) -> Option<&'static str> {
    const ABSENT: &str = "material-key-absent";
    let stamp = crate::xtra_vfx_names::current_stamp(utoc)?;
    let miss = |reader: &&str| match done.get(&crate::xtra_broken::decoder_key(utoc, reader)) {
        None => Some(ABSENT),
        Some((size, at, ..)) if (*size, *at) != stamp => Some("material-files-changed"),
        Some((_, _, time, generation)) if *time != game || generation != build => Some("material-game-changed"),
        _ => None,
    };
    // one that looked is enough
    let misses = readers.iter().map(miss).collect::<Option<Vec<_>>>()?;
    misses.iter().find(|m| **m != ABSENT).or(misses.first()).copied()
}

/// Notes that `reader` looked at the mod, as the scan does. What the other of the two noted goes, so it looks for itself once this one's answers are not read.
pub(crate) fn scanned(done: &mut Scanned, reader: &str, utoc: &Path, of: &crate::xtra_uat_cli::Files, game: u64, build: &str) {
    let (mine, (size, at)) = (crate::xtra_broken::checked_key(utoc), crate::xtra_vfx_names::bundle_stamp(of));
    done.retain(|k, _| k.rsplit_once('|').is_none_or(|(key, by)| !(by.starts_with(crate::xtra_native_route::NATIVE) || by == crate::xtra_vfx::parser_id()) || key != mine));
    done.insert(crate::xtra_broken::decoder_key(utoc, reader), (size, at, game, build.to_string()));
}

fn save_scanned(done: &Scanned) {
    let _ = std::fs::write(scan_store(), serde_json::to_string(done).unwrap_or_default());
}

/// The game update the mod at `utoc` was last looked at in, as the file it is now (an earlier one than now), and by which decoder.
fn earlier(done: &Scanned, utoc: &Path, game: u64, paks: &Path, prior: &mut HashMap<u64, Option<String>>) -> Option<(u64, String, &'static str)> {
    let stamp = crate::xtra_vfx_names::current_stamp(utoc)?;
    crate::xtra_native_route::readers().into_iter().find_map(|reader| {
        let &(size, at, from, ref generation) = done.get(&crate::xtra_broken::decoder_key(utoc, reader))?;
        if from >= game || stamp != (size, at) { return None; }
        crate::xtra_vfx_names::matches_earlier(paks, prior, from, generation).then(|| (from, generation.clone(), reader))
    })
}

pub(crate) static SCAN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// mods the first pass left for the deep one, so a stopped run does not read them again
static LEFT: Mutex<Vec<(PathBuf, crate::xtra_uat_cli::Files, String, Option<String>)>> = Mutex::new(Vec::new());

/// a kept decode is of this mod's files, game, mappings and the material instances asked for
type DecodedKey = (PathBuf, crate::xtra_uat_cli::Files, String, String, Vec<String>);

/// the first pass's extract and decode, kept for the deep pass rather than copied, and only for the same key
/// Only up to a capped size is kept, and the rest is read again by the deep pass
static DECODED: Mutex<Vec<(DecodedKey, PathBuf, Vec<String>, u64)>> = Mutex::new(Vec::new());

/// At most this much is kept (the rest is read again by the deep pass, as before): temp space stays bounded whatever the library.
const DECODED_MAX: u64 = 2 << 30;

/// Where kept decodes live: a folder of this run (swept at the next start, as every work folder).
fn decoded_root() -> Option<PathBuf> {
    static ROOT: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    ROOT.get_or_init(|| crate::xtra_vfx::run_work_dir("xdecoded").ok()).clone()
}

/// keeps a decode for the deep pass, with the free space of the root's volume checked as it is taken in
fn keep_decoded(root: &Path, free: impl Fn() -> Option<u64>, lane: &Path, key: DecodedKey, rels: Vec<String>) {
    // keeps only an extract that brought every asked-for path, since a bare name may stand for packages that did not come
    let came = |n: &String| {
        let k = crate::xtra_broken::match_key(n);
        n.contains('/') && rels.iter().any(|r| crate::xtra_broken::match_key(&format!("{r}.uasset")) == k)
    };
    if !key.4.iter().all(came) {
        return;
    }
    let size: u64 = ["mod", "mod_json"].iter().flat_map(|d| walkdir::WalkDir::new(lane.join(d)).into_iter().flatten()).filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len()).sum();
    let mut all = DECODED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(i) = all.iter().position(|d| d.0 .0 == key.0) {
        let _ = std::fs::remove_dir_all(&all.remove(i).1);
    }
    // and room left for the scan's own lanes: a decode is kept only with 4 GiB free beside it
    if all.iter().map(|d| d.3).sum::<u64>() + size > DECODED_MAX || free().is_none_or(|free| free < size + (4 << 30)) {
        return;
    }
    let dir = root.join(format!("{:016x}", crate::xtra_broken::fingerprint(&key.0.to_string_lossy())));
    let _ = std::fs::remove_dir_all(&dir);
    if std::fs::create_dir_all(&dir).is_ok() && ["mod", "mod_json"].iter().all(|d| std::fs::rename(lane.join(d), dir.join(d)).is_ok()) {
        all.push((key, dir, rels, size));
    } else {
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The free space of the volume `path` is on (the disk whose mount point is its longest prefix). None when it cannot be told.
fn free_space(path: &Path) -> Option<u64> {
    let disks = sysinfo::Disks::new_with_refreshed_list();
    disks.iter().filter(|d| path.starts_with(d.mount_point())).max_by_key(|d| d.mount_point().as_os_str().len()).map(|d| d.available_space())
}

/// Whether a decode is kept for exactly `key`.
fn has_decoded(key: &DecodedKey) -> bool {
    DECODED.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|d| d.0 == *key)
}

/// the kept decode of this key, moved into the lane, or None when none is kept for exactly these files, game and mappings, or the move fails
/// A kept decode for other ones is thrown away. On None the mod is extracted and decoded again
fn take_decoded(lane: &Path, key: &DecodedKey) -> Option<Vec<String>> {
    let (k, dir, rels, _) = {
        let mut all = DECODED.lock().unwrap_or_else(|e| e.into_inner());
        let i = all.iter().position(|d| d.0 .0 == key.0)?;
        all.remove(i)
    };
    let moved = k == *key
        && std::fs::create_dir_all(lane).is_ok()
        && ["mod", "mod_json"].iter().all(|d| {
            let _ = std::fs::remove_dir_all(lane.join(d));
            std::fs::rename(dir.join(d), lane.join(d)).is_ok()
        });
    let _ = std::fs::remove_dir_all(&dir);
    moved.then_some(rels)
}

/// Every kept decode thrown away: a first pass begins (those of an earlier one are of an earlier scan).
fn drop_decoded() {
    for (_, dir, ..) in std::mem::take(&mut *DECODED.lock().unwrap_or_else(|e| e.into_inner())) {
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// A mod the scan reads with the tools: its material instances by bare name, and its file list.
struct Job {
    p: String,
    miss: &'static str,
    path: PathBuf,
    utoc: PathBuf,
    /// the container's files when the scan took it. A mod replaced since is left to the next scan, never given an answer read from the old one
    parts: crate::xtra_uat_cli::Files,
    files: Vec<String>,
    names: Vec<String>,
    /// how many those stand for
    materials: usize,
    all_known: bool,
    /// its file list lacks no half
    whole: bool,
}

/// checks mods with material instances once per file and game update (outdated ones get their flag) and returns how many it looked at
/// Stops while an update runs, and is skipped while another check runs or the USMAP is not the game's. defer leaves deep-search mods for a second pass
#[tauri::command]
pub async fn xtra_vfx_check_scan(app: tauri::AppHandle, mod_paths: Vec<String>, defer: Option<bool>, state: State<'_, Arc<Mutex<AppState>>>) -> Result<usize, String> {
    let defer = defer.unwrap_or(false);
    let (state, to) = (state.inner().clone(), app.clone());
    crate::xtra_vfx::answered(to, async move {
    let Some(_one) = crate::xtra_vfx::turn(&SCAN).await else {
        crate::xtra_vfx::note_stopped();
        return Ok(0);
    };
    let mods_dir = state.lock().unwrap().game_path.clone();
    let Some(paks) = mods_dir.ancestors().find(|p| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("Paks"))).map(Path::to_path_buf) else { return Ok(0) };
    let Some(build) = crate::xtra_vfx::build_hash(&paks) else { return Ok(0) };
    let beside_scan = (!defer && crate::xtra_scan_pass::enabled()).then(|| mod_paths.clone());
    let mut prior = HashMap::new();
    // the USMAP is needed only to read mods, so a game update without its USMAP yet does not expire every finding
    let usmap = crate::vfx_updater::commands::saved_usmap_path().filter(|u| Path::new(u).is_file() && crate::xtra_niagara::usmap_matches(u, &paks));
    let game = crate::xtra_broken::game_updated(&mods_dir);
    let store = scan_store();
    let mut done = load_scanned(&store);
    let legacy = crate::xtra_broken::legacy_uncertain();
    let mut found = 0;
    // a 'layout' answer is kept like any other, since asking again each launch costs a minute of CPU per mod
    // A change to the file, game or parser asks again. The answer is kept for the file it was read from, not the one there now
    let remember = |done: &mut Scanned, reader: &str, utoc: &Path, of: &crate::xtra_uat_cli::Files| {
        scanned(done, reader, utoc, of, game, &build);
        save_scanned(done); // each mod: a closed app keeps its progress
    };
    // the mods with work left come first, so progress counts those and not the whole list
    let mut todo = Vec::new();
    let mod_paths = crate::xtra_vfx::with_work(mod_paths, |path| {
        selected_toc(path).is_ok_and(|utoc| legacy.contains(&crate::xtra_broken::checked_key(&utoc)) || scan_miss(&done, &utoc, game, &build).is_some())
    });
    for p in mod_paths {
        if crate::xtra_vfx::held() {
            crate::xtra_vfx::note_stopped();
            break;
        }
        let path = PathBuf::from(&p);
        if crate::xtra_builtins::in_folder(&path) {
            continue; // built-ins: xtra_builtins judges them by the game build they were made for, never these checks
        }
        let Ok(utoc) = selected_toc(&path) else { continue };
        // an answer the 0.59 check reads differently (shader-less materials, the modder's own): looked at once more
        let again = legacy.contains(&crate::xtra_broken::checked_key(&utoc));
        let Some(miss) = (if again { Some("material-legacy") } else { scan_miss(&done, &utoc, game, &build) }) else { continue };
        // the file the answer is for: one replaced while it is listed or read is left to the next scan
        let Ok(parts) = checked_files(&utoc) else { continue };
        if defer && LEFT.lock().unwrap_or_else(|e| e.into_inner()).contains(&(utoc.clone(), parts.clone(), build.clone(), usmap.clone())) {
            continue; // the deep pass reads it
        }
        let (st, pk, u, before) = (state.clone(), paks.clone(), utoc.clone(), earlier(&done, &utoc, game, &paks, &mut prior).filter(|_| !again));
        let (asked, gone) = crate::xtra_uat_cli::asked();
        let read = crate::xtra_vfx::unless_held(tauri::async_runtime::spawn_blocking(move || {
            let d = check_details(&u, &st).ok().filter(|d| !d.unread())?;
            // looked at in an earlier game update that rewrote none of its packages: the same files give the same answer
            let kept = before.filter(|(time, ..)| !d.unlisted && crate::xtra_broken::untouched_since(&pk, &d.files, *time));
            // finding its materials can list its classes (a process of its own): not while the scan may not run
            let materials = match kept {
                Some(_) => Some((Vec::new(), true)),
                // (nobody waits any more: a listing would take the place of one the next run needs)
                None if gone() || !crate::xtra_vfx::background_may_run() => None,
                None => crate::xtra_broken::material_instances_until(&pk, &u, &d.files, &|| gone() || !crate::xtra_vfx::background_may_run()),
            };
            Some((d.files, materials.map(|(m, all)| (m, all && !d.unlisted)), kept, !d.unlisted))
        }))
        .await
        .and_then(|r| r.ok().flatten());
        drop(asked);
        let Some((files, materials, kept, whole)) = read else {
            continue; // its details could not be read this time: looked at again by the next scan
        };
        let Some((mics, all_known)) = materials else { continue }; // waits: the ones that need no tool still carry over
        if checked_files(&utoc).as_ref() != Ok(&parts) {
            continue;
        }
        if let Some(from) = kept {
            if crate::xtra_vfx::build_hash(&paks).as_ref() != Some(&build) { break; }
            crate::xtra_broken::carry_checked(&utoc, (from.0, &from.1), (game, &build));
            remember(&mut done, from.2, &utoc, &parts);
            found += 1; // the Library reads the verdicts again
            continue;
        }
        let names = filters_of(&mics, &files);
        if names.is_empty() && !whole {
            continue; // the half that could not be listed may hold some: tried again by the next scan
        }
        if names.is_empty() {
            if crate::xtra_vfx::build_hash(&paks).as_ref() != Some(&build) {
                break; // the game was updated meanwhile: the next scan reads the rest in it
            }
            no_materials((game, &build), &utoc, crate::xtra_vfx_names::bundle_stamp(&parts), all_known); // no tool to run
            if all_known {
                remember(&mut done, crate::xtra_vfx::parser_id(), &utoc, &parts);
            }
            found += 1;
            continue;
        }
        todo.push(Job { p, miss, path, utoc, parts, files, names, materials: mics.len(), all_known, whole });
    }
    let Some(usmap) = usmap else { return Ok(found) }; // the rest is read once the USMAP matches the game
    if crate::xtra_native_route::enabled() && !todo.is_empty() && crate::xtra_vfx::background_may_run() {
        let to = app.clone();
        let reading: Progress = Arc::new(move |at, all, utoc| crate::xtra_broken::scan_progress(&to, "materials", at, all, utoc));
        let told = pass_answers(&paks, &usmap, &todo, Arc::new(crate::xtra_vfx::stopping_here()), reading).await;
        let _one = CHECKING.lock().await; // a Check for update the user started saves the same answers
        if crate::xtra_vfx::stopping() {
            crate::xtra_vfx::note_stopped();
            return Ok(found);
        }
        match told {
            Ok((mappings, told)) => {
                let mut left = Vec::new();
                for (j, c) in todo.into_iter().zip(told) {
                    let kept = c.and_then(|c| {
                        if !unchanged(&j.utoc, &j.parts, &paks, &build, &usmap, &mappings)? { return Err(CHANGED.into()); }
                        c.keep(crate::xtra_native_route::MATERIALS, (game, &build), &j.utoc, crate::xtra_vfx_names::bundle_stamp(&j.parts), has_niagara(&j.files))
                    });
                    match kept {
                        Ok(()) => {
                            scanned(&mut done, crate::xtra_native_route::MATERIALS, &j.utoc, &j.parts, game, &build);
                            found += 1;
                        }
                        Err(e) => {
                            log::info!("[vfx check] {}: checked with UAssetTool, {e}", j.p);
                            left.push(j);
                        }
                    }
                }
                save_scanned(&done);
                todo = left;
            }
            Err(e) => log::warn!("[vfx check] checked with UAssetTool, {e}"),
        }
    }
    // two lanes, so the next mod's extract runs while this one decodes, each with its own folder
    let work = crate::xtra_vfx::run_work_dir("xscan")?;
    let lane = |i: usize| work.join(format!("lane{}", i % 2));
    // where the game's older containers are linked for a mod whose materials match no current copy (as check() does)
    let beside = paks.parent().map(|c| c.join(".repakxtra-check"));
    let bases: Vec<PathBuf> = [Some(work.join("older")), beside.clone()].into_iter().flatten().collect();
    let start = |j: &Job, dir: PathBuf| {
        let (pk, u, names, miss) = (paks.clone(), j.utoc.clone(), j.names.clone(), j.miss);
        Lane(tauri::async_runtime::spawn(async move {
            uasset_toolkit::trace::scan(&u, miss, extract(&pk, Some(&u), &names, &dir.join("mod"))).await
        }))
    };
    let total = todo.len();
    // a first pass keeps the decode of each mod it leaves for the deep pass, which reads it instead of extracting and decoding again
    if defer {
        drop_decoded();
    }
    // (the mappings' identity now: one replaced in place since the decode was made is another key)
    let key = |j: &Job| (j.utoc.clone(), j.parts.clone(), build.clone(), crate::xtra_vfx::usmap_hash(&usmap), j.names.clone());
    let kept = |j: &Job| !defer && has_decoded(&key(j));
    // (none is started for a scan that may not run any more: the loop's own question ends it, nor for a mod whose decode is kept)
    let mut next = todo.first().filter(|j| !crate::xtra_vfx::stopping() && !kept(j)).map(|j| start(j, lane(0)));
    for (i, j) in todo.iter().enumerate() {
        let this = next.take();
        // an update runs, or the game: the next scan goes on from here
        if !crate::xtra_vfx::background_may_run() || crate::xtra_vfx::build_hash(&paks).as_ref() != Some(&build) {
            break; // its extract, and the next mod's, end with their lanes (the game was updated: the next scan reads the rest in it)
        }
        crate::xtra_broken::scan_progress(&app, "materials", i, total, &j.path);
        next = todo.get(i + 1).filter(|n| !kept(n)).map(|n| start(n, lane(i + 1)));
        let te = std::time::Instant::now();
        let look = async {
            let made_with = key(j);
            // (never into a lane an extract is writing)
            let decoded = if defer || this.is_some() { None } else { take_decoded(&lane(i), &made_with) };
            let rels = match (&decoded, this) {
                (Some(rels), _) => Ok(rels.clone()),
                (None, Some(mut h)) => (&mut h.0).await.unwrap_or_else(|e| Err(e.to_string())),
                (None, None) => extract(&paks, Some(&j.utoc), &j.names, &lane(i).join("mod")).await,
            };
            log::info!("[vfx check] {}: extract waited {:.1}s", j.p, te.elapsed().as_secs_f64());
            let rels = match rels {
                Ok(rels) => rels,
                Err(e) => return Err(e),
            };
            let _one = CHECKING.lock().await; // a Check for update the user started waits for this mod
            if checked_files(&j.utoc).as_ref() != Ok(&j.parts) {
                return Ok(None); // replaced since its extract (also while waiting for the lock): its own scan follows
            }
            if decoded.is_some() && key(j) != made_with {
                return Ok(None); // the mappings were replaced while it waited: its kept decode is of the old ones, the next scan reads it
            }
            // deep: older builds are read only for materials that match no current copy, so most mods cost nothing more
            let r = finish(&j.path, &usmap, &mods_dir, &paks, &lane(i), &bases, &j.files, j.all_known, &rels, true, defer, &j.parts, j.whole, &build, decoded.as_ref().map(|_| made_with.3.as_str())).await;
            // left for the deep pass only while the same file and game hold, since a change may have rewritten the extract
            if defer && matches!(r, Ok(None)) && checked_files(&j.utoc).as_ref() == Ok(&j.parts) && crate::xtra_vfx::build_hash(&paks).as_ref() == Some(&build) {
                // and with the same mappings as when it began
                if let Some(root) = decoded_root().filter(|_| key(j) == made_with) {
                    keep_decoded(&root, || free_space(&root), &lane(i), made_with, rels);
                }
            }
            r
        };
        let miss = if defer { j.miss } else { "material-deep-pass" };
        let Some(r) = crate::xtra_vfx::unless_stopped(uasset_toolkit::trace::scan(&j.utoc, miss, look)).await else { break };
        match r {
            // left for the deep pass, or replaced meanwhile (then it is no longer these files): not remembered, so it is still to do
            Ok(None) if defer => {
                let mut left = LEFT.lock().unwrap_or_else(|e| e.into_inner());
                left.retain(|l| l.0 != j.utoc);
                left.push((j.utoc.clone(), j.parts.clone(), build.clone(), Some(usmap.clone())));
            }
            Ok(None) => {}
            Ok(Some(c)) => {
                if !c.again {
                    remember(&mut done, crate::xtra_vfx::parser_id(), &j.utoc, &j.parts);
                }
                found += 1;
            }
            Err(e) => log::warn!("[vfx check] {}: {e}", j.p), // tried again by the next scan
        }
    }
    drop(next);
    if !defer {
        drop_decoded(); // what it did not take (a mod that stopped needing it): the next deep pass reads it again
    }
    save_found(); // what a save that failed left, and what a stopped search read
    if let Some(b) = beside.filter(|b| b.exists()) {
        // once no check reads through its links: one that was stopped here may be ending still
        std::thread::spawn(move || {
            crate::xtra_uat_cli::wait_idle();
            let _one = CHECKING.blocking_lock();
            let _ = std::fs::remove_dir_all(b);
        });
    }
    crate::xtra_vfx::drop_work(work);
    if let Some(mods) = beside_scan {
        crate::xtra_scan_pass::shadow(paks, usmap, mods).await;
    }
    Ok(found)
    })
    .await
}

/// The mappings read with, and what the pass says of each mod in the order given. An error leaves that mod to the tool.
async fn pass_answers(paks: &Path, usmap: &str, mods: &[Job], stop: Halt, reading: Progress) -> Result<(String, Vec<Result<VfxCheck, String>>), String> {
    let mappings = crate::xtra_vfx::usmap_hash(usmap);
    let (paks, usmap, utocs) = (paks.to_owned(), usmap.to_string(), mods.iter().map(|j| j.utoc.clone()).collect::<Vec<_>>());
    let read = move || crate::xtra_scan_pass::quietly(|| crate::xtra_scan_pass::material_answers(&paks, &usmap, &utocs, &stop, &reading));
    let told = tauri::async_runtime::spawn_blocking(read).await.map_err(|e| e.to_string())???;
    let of = |(j, a): (&Job, Result<(Answer, Answer), String>)| {
        if !j.all_known { return Err("its file list".into()); }
        let (layout, shaders) = a?;
        // a job holds a filter for each material, one for two of the same name when asked for by it
        // effects keep a mod from being cleared by its materials, whatever the tool compares them with
        from_pass(&layout, &shaders, j.materials, has_niagara(&j.files) || j.names.iter().all(|n| n.contains('/')))
    };
    Ok((mappings, mods.iter().zip(told).map(of).collect()))
}

/// The next mod's extract, running beside this one's decode. Dropped (the scan stopped), it ends.
struct Lane(tauri::async_runtime::JoinHandle<Result<Vec<String>, String>>);
impl Drop for Lane {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn needs_scan(done: &Scanned, utoc: &Path, game: u64, build: &str) -> bool {
        scan_miss(done, utoc, game, build).is_some()
    }

    #[test]
    fn a_payload_only_update_invalidates_shader_data() {
        let tmp = tempfile::tempdir().unwrap();
        let paks = tmp.path().join("Paks");
        std::fs::create_dir(&paks).unwrap();
        let toc = paks.join("pakchunk0-Windows.utoc");
        let payload = toc.with_extension("ucas");
        std::fs::write(&toc, b"toc").unwrap();
        std::fs::write(&payload, b"old").unwrap();
        let when = std::time::SystemTime::now() - std::time::Duration::from_secs(120);
        std::fs::File::options().write(true).open(&payload).unwrap().set_modified(when).unwrap();
        let cache = || crate::xtra_vfx::vanilla_dir(&paks.to_string_lossy(), "");
        let before = (cache(), found_key(&toc, ""), crate::xtra_broken::game_updated(&paks));
        let mut done = Scanned::new();
        std::fs::write(toc.with_extension("pak"), b"pak").unwrap();
        let (size, at) = crate::xtra_vfx_names::current_stamp(&toc).unwrap();
        done.insert(crate::xtra_broken::decoder_key(&toc, crate::xtra_vfx::parser_id()), (size, at, before.2, crate::xtra_vfx::build_hash(&paks).unwrap()));
        assert!(!needs_scan(&done, &toc, before.2, &crate::xtra_vfx::build_hash(&paks).unwrap()));
        assert!(earlier(&done, &toc, before.2, &paks, &mut HashMap::new()).is_none(), "never carry a same-timestamp record");
        assert!(earlier(&done, &toc, before.2 + 1, &paks, &mut HashMap::new()).is_some(), "unchanged earlier containers can carry");
        std::fs::write(&payload, b"new").unwrap();
        assert!(needs_scan(&done, &toc, crate::xtra_broken::game_updated(&paks), &crate::xtra_vfx::build_hash(&paks).unwrap()), "a payload-only change must retire scan completion");
        assert_eq!(before.2, crate::xtra_broken::game_updated(&paks));
        assert_ne!(before.0, cache());
        assert_ne!(before.1, found_key(&toc, ""));
        assert!(earlier(&done, &toc, before.2 + 1, &paks, &mut HashMap::new()).is_none(), "the previous stock payload changed");
    }

    #[test]
    fn an_answer_is_kept_only_while_the_mod_the_game_and_the_mappings_are_the_ones_it_read() {
        let tmp = tempfile::tempdir().unwrap();
        let paks = tmp.path().join("Paks");
        std::fs::create_dir(&paks).unwrap();
        let toc = paks.join("pakchunk0-Windows.utoc");
        for (x, b) in [("utoc", b"toc"), ("ucas", b"old"), ("pak", b"pak")] {
            std::fs::write(toc.with_extension(x), b).unwrap();
        }
        // no names, enums, or structs, then one name
        let usmap = |names: &[u8]| {
            let n = u8::try_from(names.len()).unwrap();
            [&[0xC4, 0x30, 0, 0, n, 0, 0, 0, n, 0, 0, 0][..], names].concat()
        };
        let map = tmp.path().join("m.usmap");
        std::fs::write(&map, usmap(&[0; 12])).unwrap();
        let (map, was, build) = (map.to_string_lossy().to_string(), checked_files(&toc).unwrap(), crate::xtra_vfx::build_hash(&paks).unwrap());
        let mappings = crate::xtra_vfx::usmap_hash(&map);
        let same = || unchanged(&toc, &was, &paks, &build, &map, &mappings).unwrap();
        assert!(same());
        std::fs::write(&map, usmap(&[1, 0, 0, 0, 1, b'A', 0, 0, 0, 0, 0, 0, 0, 0])).unwrap();
        assert!(!same(), "other mappings under the same name");
        std::fs::write(&map, usmap(&[0; 12])).unwrap();
        assert!(same());
        std::fs::write(toc.with_extension("ucas"), b"newer").unwrap();
        assert!(!same(), "another build");
    }

    #[test]
    #[ignore = "needs a local VFX trio and the packing library"]
    fn updater_lists_the_companion_of_the_selected_utoc() {
        let original = PathBuf::from(std::env::var_os("REPAKXTRA_VFX_UTOC").unwrap());
        let tmp = tempfile::tempdir().unwrap();
        let toc = tmp.path().join("mod.v2.utoc");
        for ext in ["utoc", "ucas", "pak"] {
            std::fs::copy(original.with_extension(ext), toc.with_extension(ext)).unwrap();
        }
        let state = Arc::new(Mutex::new(AppState::default()));
        let listed = check_details(&toc, &state).unwrap();
        assert!(!listed.unlisted && !listed.files.is_empty());
        let pak = toc.with_extension("pak");
        let off = toc.with_extension("bak_repak");
        std::fs::rename(&pak, &off).unwrap();
        assert!(!check_details(&toc, &state).unwrap().unlisted);
        std::fs::copy(off, pak).unwrap();
        assert!(check_details(&toc, &state).is_err());
        let legacy = tmp.path().join("legacy.pak.utoc");
        for ext in ["utoc", "ucas"] {
            std::fs::copy(original.with_extension(ext), legacy.with_extension(ext)).unwrap();
        }
        std::fs::copy(original.with_extension("pak"), legacy.with_extension("bak_repak")).unwrap();
        let disabled = check_details(&legacy, &state).unwrap();
        assert_eq!(selected_toc(&legacy.with_extension("bak_repak")).unwrap(), legacy);
        assert_eq!(disabled.utoc_files, listed.utoc_files);
        assert_eq!(disabled.files, listed.files);
    }

    #[test]
    fn verified_materials_do_not_clear_niagara() {
        for verdict in ["current", "custom", "unknown", "outdated", "none"] {
            let answer = VfxCheck { verdict, ..none() };
            let verified = matches!(verdict, "current" | "custom");
            assert_eq!(answer.materials_verified(), verified);
            assert_eq!(answer.clears_library(false), verified);
            assert!(!answer.clears_library(true));
        }
        assert!(crate::xtra_vfx::repair_stage("../other").is_err());
    }

    #[test]
    fn the_pass_is_told_as_the_tools_check_is() {
        let v = |n: &[&str]| n.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let of = |old: &[&str], [outdated, current, elsewhere]: [&[&str]; 3], none_holds| {
            let layout = Answer { old: Some(!old.is_empty()), looked: 3, old_materials: v(old), ..Answer::default() };
            let shaders = Answer { kind: Some("told"), shaders: crate::xtra_asset_shaders::Shaders { outdated: v(outdated), current: v(current), elsewhere: v(elsewhere) }, ..Answer::default() };
            from_pass(&layout, &shaders, 3, none_holds)
        };
        let said = |verdict, why, [outdated, current, unknown, old]: [&[&str]; 4]| Ok(VfxCheck { verdict, why, outdated: v(outdated), current: v(current), unknown: v(unknown), old_layout: v(old), ..none() });
        assert_eq!(of(&[], [&[], &["a", "b"], &[]], true), said("current", None, [&[], &["a", "b"], &[], &[]]));
        assert_eq!(of(&[], [&[], &["a"], &["b"]], true), said("custom", Some("elsewhere"), [&[], &["a"], &["b"], &[]]));
        assert_eq!(of(&[], [&["c"], &["a"], &["b"]], true), said("outdated", Some("elsewhere"), [&["c"], &["a"], &["b"], &[]]));
        // an older layout outweighs what the shaders say, and names a material without shaders too
        assert_eq!(of(&["d", "b", "a"], [&[], &["a"], &["b"]], true), said("outdated", None, [&["a", "b", "d"], &[], &[], &["a", "b", "d"]]));
        assert_eq!(of(&[], [&[], &[], &[]], true), said("none", None, [&[], &[], &[], &[]]));
        assert!(of(&[], [&[], &[], &[]], false).is_err(), "the tool compares the game's own of that name");
        assert_eq!(of(&[], [&[], &["a"], &[]], false).unwrap().verdict, "current");
        assert!(from_pass(&Answer::default(), &Answer::default(), 0, true).is_err(), "nothing told");
    }

    /// RX_MODS: a library, SCAN_STORES: what a finished scan saved of it. The scan's own answers from the pass, and every mod left to the tool with why.
    #[tokio::test]
    #[ignore = "needs a mod library and the answers of a finished scan"]
    async fn the_scan_tells_a_library_its_materials_without_the_tool() {
        let var = |k: &str| std::env::var(k).expect(k);
        let mods = PathBuf::from(var("RX_MODS"));
        let paks = mods.parent().unwrap().to_path_buf();
        let usmap = crate::vfx_updater::commands::saved_usmap_path().unwrap();
        assert!(crate::xtra_native_route::enabled());
        let state = Arc::new(Mutex::new(AppState { game_path: mods.clone(), ..AppState::default() }));
        let saved: std::collections::BTreeMap<String, serde_json::Value> = serde_json::from_slice(&std::fs::read(Path::new(&var("SCAN_STORES")).join("repakxtra-vfx-checked.json")).unwrap()).unwrap();
        let of_scan: HashMap<&str, (bool, bool)> = saved.iter().filter(|(_, r)| r["unknown"].is_null()).map(|(k, r)| (k.split('|').next().unwrap().split_once("/~mods/").unwrap().1, (r["outdated"] == true, r["old_layout"] == true))).collect();
        let (mut jobs, mut left) = (Vec::new(), Vec::new());
        for e in walkdir::WalkDir::new(&mods).sort_by_file_name().into_iter().flatten() {
            let toc = e.into_path();
            if toc.extension().is_none_or(|x| x != "utoc") || toc.components().any(|c| c.as_os_str().to_string_lossy().starts_with('.')) { continue }
            let Ok(d) = check_details(&toc, &state) else { left.push(format!("{}: its details", toc.display())); continue };
            let (mics, all_known) = crate::xtra_broken::material_instances(&paks, &toc, &d.files);
            if mics.is_empty() && all_known { continue }
            let names = filters_of(&mics, &d.files);
            jobs.push(Job { p: toc.to_string_lossy().into(), miss: "", path: toc.clone(), parts: checked_files(&toc).unwrap(), utoc: toc, files: d.files, names, materials: mics.len(), all_known: all_known && !d.unlisted, whole: !d.unlisted });
        }
        let clock = std::time::Instant::now();
        let (_, told) = pass_answers(&paks, &usmap, &jobs, Arc::new(|| false), Arc::new(|_, _, _| {})).await.unwrap();
        eprintln!("{} mods with materials in {:.1}s (one run, profiling only)", jobs.len(), clock.elapsed().as_secs_f32());
        let (mut wrong, mut kinds, mut compared) = (Vec::new(), std::collections::BTreeMap::<&str, usize>::new(), 0);
        for (j, c) in jobs.iter().zip(told) {
            let rel = j.utoc.strip_prefix(&mods).unwrap().to_string_lossy().replace('\\', "/").to_lowercase();
            let c = match c { Ok(c) => c, Err(e) => { left.push(format!("{rel}: {e}")); continue } };
            *kinds.entry(c.verdict).or_default() += 1;
            let ours = (c.verdict == "outdated" || c.clears_library(has_niagara(&j.files))).then_some((c.verdict == "outdated", !c.old_layout.is_empty()));
            let theirs = of_scan.get(rel.as_str()).copied();
            compared += usize::from(theirs.is_some());
            if ours != theirs { wrong.push(format!("{rel}: {ours:?} here ({}), {theirs:?} by the scan", c.verdict)); }
        }
        eprintln!("{kinds:?}, {compared} compared of {}, left to the tool: {left:#?}\n{wrong:#?}", of_scan.len());
        assert!(wrong.is_empty() && compared >= 120, "{} differ", wrong.len());
    }

    /// Check for update without the tool and with it, over the mods listed: the same answer, in every field and in the Library's record.
    #[tokio::test]
    #[ignore = "runs the tool on the listed mods (RX_LIST) beside the game's containers, with an app folder of its own"]
    async fn a_check_says_the_same_without_the_tool() {
        let var = |k: &str| std::env::var(k).expect(k);
        let usmap = var("RX_MI_USMAP");
        let state = Arc::new(Mutex::new(AppState { game_path: PathBuf::from(var("RX_MODS")), ..AppState::default() }));
        let (mut wrong, mut kinds) = (Vec::new(), std::collections::BTreeMap::<&str, usize>::new());
        for toc in std::fs::read_to_string(var("RX_LIST")).unwrap().lines().map(str::trim).filter(|l| !l.is_empty()) {
            let toc = PathBuf::from(&var("RX_MODS")).join(toc);
            let mut said = Vec::new();
            for native in ["1", "0"] {
                std::env::set_var(crate::xtra_native_route::SWITCH, native);
                let store = crate::xtra_broken::checked_store();
                let files = [store.clone(), crate::xtra_broken::native_store(&store)];
                files.iter().for_each(|f| { let _ = std::fs::remove_file(f); });
                let clock = std::time::Instant::now();
                let answer = run(&toc.to_string_lossy(), &usmap, None, None, &state).await;
                let mut kept: Vec<serde_json::Map<String, serde_json::Value>> = files.iter().filter_map(|f| serde_json::from_slice::<HashMap<String, _>>(&std::fs::read(f).ok()?).ok()).flat_map(HashMap::into_values).collect();
                kept.iter_mut().for_each(|r| { r.remove("parser"); });
                eprintln!("{native} {:.1}s {} {:?}", clock.elapsed().as_secs_f32(), toc.file_name().unwrap().to_string_lossy(), answer.as_ref().map(|a| (a.verdict, a.why, [a.outdated.len(), a.current.len(), a.unknown.len(), a.old_layout.len()])));
                said.push((answer, kept));
            }
            if let Ok(a) = &said[0].0 { *kinds.entry(a.verdict).or_default() += 1; }
            if said[0] != said[1] { wrong.push(toc); }
        }
        eprintln!("{kinds:?}");
        assert!(wrong.is_empty() && !kinds.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn a_native_look_with_nothing_to_compare_leaves_what_the_tool_could_not_tell() {
        let d = tempfile::tempdir().unwrap();
        let utoc = d.path().join("Unsure_P.utoc");
        for ext in ["utoc", "ucas", "pak"] { std::fs::write(utoc.with_extension(ext), b"x").unwrap(); }
        let (of, game) = (crate::xtra_vfx_names::current_stamp(&utoc).unwrap(), (1, "g"));
        let store = crate::xtra_broken::checked_store();
        std::fs::create_dir_all(store.parent().unwrap()).unwrap();
        crate::xtra_broken::record_uncertain(game, &utoc, of, "not read".into());
        let unsure = || std::fs::read_to_string(&store).unwrap().contains(&crate::xtra_broken::checked_key(&utoc));
        none().keep(crate::xtra_native_route::MATERIALS, game, &utoc, of, false).unwrap();
        assert!(unsure());
        none().keep(crate::xtra_vfx::parser_id(), game, &utoc, of, false).unwrap();
        assert!(!unsure());
    }

    #[test]
    fn shader_data_side_by_side_is_what_one_after_the_other_gave() {
        let d = tempfile::tempdir().unwrap();
        let docs = [
            ("A/MI_A", r#"{"Imports":[{"x":1}],"Exports":[{"Extras":"AAA","Data":[1,2]},{"Data":{"k":"v"}},{"Extras":"BB"}]}"#),
            ("A/MI_B", r#"{"Exports":[{"Extras":null},{"Extras":5},{"Extras":"C"}]}"#),
            ("A/MI_C", r#"{"Name":"no exports"}"#),
            ("A/MI_D", r#"{"Exports":null}"#),
            ("A/MI_E", "\u{feff}{\"Exports\":[]}"),
            ("A/MI_F", "not json"),
        ];
        std::fs::create_dir_all(d.path().join("A")).unwrap();
        for (r, text) in docs {
            std::fs::write(d.path().join(format!("{r}.json")), text).unwrap();
        }
        let rels: Vec<String> = docs.iter().map(|(r, _)| r.to_string()).chain(["A/MI_GONE".to_string()]).collect();
        // the whole-document read it replaces
        let whole: HashMap<String, String> = rels
            .iter()
            .filter_map(|r| {
                let text = std::fs::read_to_string(d.path().join(format!("{r}.json"))).ok()?;
                let json: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
                Some((r.to_lowercase(), json["Exports"].as_array()?.iter().filter_map(|x| x["Extras"].as_str()).collect()))
            })
            .collect();
        assert_eq!(shader_of(d.path(), &rels), whole);
        assert_eq!(whole.get("a/mi_a").map(String::as_str), Some("AAABB"));
    }

    #[test]
    fn a_kept_decode_is_read_only_for_the_files_game_and_mappings_it_was_made_from() {
        let d = tempfile::tempdir().unwrap();
        let (root, lane) = (d.path().join("kept"), d.path().join("lane"));
        let put = || {
            for x in ["mod", "mod_json"] {
                std::fs::create_dir_all(lane.join(x)).unwrap();
                std::fs::write(lane.join(x).join("a.json"), x).unwrap();
            }
        };
        let files: crate::xtra_uat_cli::Files = Vec::new();
        let key = |m: &str, usmap: &str| (d.path().join(m), files.clone(), "g1".to_string(), usmap.to_string(), vec![format!("../../../Marvel/Content/{}/MI_A.uasset", m.trim_end_matches(".utoc").to_uppercase())]);
        put();
        keep_decoded(&root, || Some(u64::MAX), &lane, key("a.utoc", "u1"), vec!["Marvel/Content/A/MI_A".into()]);
        assert!(!lane.join("mod").exists() && has_decoded(&key("a.utoc", "u1")), "moved, not copied");
        assert_eq!(take_decoded(&lane, &key("a.utoc", "u2")), None, "other mappings: read again");
        assert!(!has_decoded(&key("a.utoc", "u1")), "and the stale one is gone");
        put();
        keep_decoded(&root, || Some(u64::MAX), &lane, key("a.utoc", "u1"), vec!["Marvel/Content/A/MI_A".into()]);
        let more = (d.path().join("a.utoc"), files.clone(), "g1".to_string(), "u1".to_string(), vec!["../../../Marvel/Content/A/MI_A.uasset".to_string(), "../../../Marvel/Content/A/M_B_Inst.uasset".to_string()]);
        assert_eq!(take_decoded(&lane, &more), None, "asked for more materials (the first pass's class listing failed): read again");
        put();
        keep_decoded(&root, || Some(u64::MAX), &lane, more.clone(), vec!["Marvel/Content/A/MI_A".into()]);
        assert!(!has_decoded(&more) && lane.join("mod").exists(), "M_B_Inst did not come out: not kept, the deep pass extracts it again");
        let two = (d.path().join("a.utoc"), files.clone(), "g1".to_string(), "u1".to_string(), vec!["../../../Marvel/Content/A/MI_X.uasset".to_string(), "../../../Marvel/Content/B/MI_X.uasset".to_string()]);
        keep_decoded(&root, || Some(u64::MAX), &lane, two.clone(), vec!["Marvel/Content/A/MI_X".into()]);
        assert!(!has_decoded(&two), "B's MI_X did not come: A's of the same name does not stand for it");
        keep_decoded(&root, || Some(u64::MAX), &lane, two.clone(), vec!["Marvel/Content/A/MI_X".into(), "Marvel/Content/B/MI_X".into()]);
        assert!(has_decoded(&two), "both came");
        let named = (d.path().join("c.utoc"), files.clone(), "g1".to_string(), "u1".to_string(), vec!["../../../Marvel/Content/A/MI_X.uasset".to_string(), "MI_X".to_string()]);
        put();
        keep_decoded(&root, || Some(u64::MAX), &lane, named.clone(), vec!["Marvel/Content/A/MI_X".into()]);
        assert!(!has_decoded(&named), "a plugin's MI_X asked by name did not come: A's, asked by path, does not stand for it");
        keep_decoded(&root, || Some(u64::MAX), &lane, named.clone(), vec!["Marvel/Content/A/MI_X".into(), "Marvel/Plugins/P/Content/MI_X".into()]);
        assert!(!has_decoded(&named), "nor when one came: a bare name may stand for several, so it is never kept");
        put();
        keep_decoded(&root, || Some(u64::MAX), &lane, key("a.utoc", "u1"), vec!["Marvel/Content/A/MI_A".into()]);
        std::fs::remove_dir_all(&lane).unwrap();
        assert_eq!(take_decoded(&lane, &key("a.utoc", "u1")), Some(vec!["Marvel/Content/A/MI_A".to_string()]));
        assert_eq!(std::fs::read_to_string(lane.join("mod_json").join("a.json")).unwrap(), "mod_json", "back in the lane");
        assert_eq!(take_decoded(&lane, &key("a.utoc", "u1")), None, "once");
        put();
        keep_decoded(&root, || Some(u64::MAX), &lane, key("b.utoc", "u1"), vec!["Marvel/Content/B/MI_A".into()]);
        assert!(has_decoded(&key("b.utoc", "u1")), "kept, so the next line has something to throw away");
        drop_decoded();
        assert!(!has_decoded(&key("b.utoc", "u1")) && std::fs::read_dir(&root).unwrap().next().is_none(), "a first pass throws them away");
    }

    fn map(xs: &[(&str, &str)]) -> HashMap<String, String> {
        xs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn the_deep_searchs_answers_are_saved_only_when_some_were_added() {
        let mut kept = Kept::default();
        assert_eq!(kept.to_save(), None, "a mod whose materials all match the game adds nothing");
        let got = || HashMap::from([("a/mi_x".to_string(), Some(7)), ("a/mi_y".to_string(), None)]);
        kept.add("pakchunk0", got());
        let text = kept.to_save().expect("new answers");
        assert_eq!(serde_json::from_str::<Found>(&text).unwrap()["pakchunk0"], got());
        assert_eq!(kept.to_save(), None, "saved already");
        kept.add("pakchunk0", got());
        assert_eq!(kept.to_save(), None, "the same answers again");
        kept.add("pakchunk1", got());
        assert!(kept.to_save().is_some(), "the next container's");
    }

    #[test]
    fn the_background_check_looks_once_per_file_and_game_update() {
        let dir = tempfile::tempdir().unwrap();
        let utoc = dir.path().join("Aqua_9999999_P.utoc");
        std::fs::write(&utoc, b"toc").unwrap();
        for ext in ["pak", "ucas"] { std::fs::write(utoc.with_extension(ext), b"part").unwrap(); }
        let (size, at) = crate::xtra_vfx_names::current_stamp(&utoc).unwrap();
        let mut done = Scanned::new();
        assert_eq!(scan_miss(&done, &utoc, 200, "stock"), Some("material-key-absent"));
        done.insert(crate::xtra_broken::decoder_key(&utoc, crate::xtra_vfx::parser_id()), (size, at, 200, "stock".into()));
        assert!(!needs_scan(&done, &utoc, 200, "stock"), "looked at, same file, same game");
        assert_eq!(scan_miss(&done, &utoc, 300, "stock"), Some("material-game-changed"));
        let record = done.remove(&crate::xtra_broken::decoder_key(&utoc, crate::xtra_vfx::parser_id())).unwrap();
        done.insert(crate::xtra_broken::decoder_key(&utoc, "old-parser"), record.clone());
        assert!(needs_scan(&done, &utoc, 200, "stock"), "the parser changed without a game update");
        done.insert(crate::xtra_broken::decoder_key(&utoc, crate::xtra_vfx::parser_id()), record);
        std::fs::write(utoc.with_extension("pak"), b"other archive").unwrap();
        assert_eq!(scan_miss(&done, &utoc, 200, "stock"), Some("material-files-changed"));
        std::fs::write(&utoc, b"toc v2").unwrap();
        assert!(needs_scan(&done, &utoc, 200, "stock"), "the mod changed");
        assert!(!needs_scan(&done, &dir.path().join("gone.utoc"), 200, "stock"), "no file, nothing to look at");
    }

    #[test]
    fn a_mod_the_native_reader_looked_at_is_looked_at_again_without_it() {
        use crate::xtra_native_route::MATERIALS;
        let dir = tempfile::tempdir().unwrap();
        let tool = crate::xtra_vfx::parser_id();
        let [ours, theirs] = ["Ours_P.utoc", "Theirs_P.utoc"].map(|n| dir.path().join(n));
        for u in [&ours, &theirs] { for ext in ["utoc", "ucas", "pak"] { std::fs::write(u.with_extension(ext), b"x").unwrap(); } }
        let mut done = Scanned::new();
        let look = |done: &mut Scanned, reader: &str, u: &Path| scanned(done, reader, u, &checked_files(u).unwrap(), 200, "stock");
        look(&mut done, tool, &ours);
        look(&mut done, MATERIALS, &ours);
        look(&mut done, tool, &theirs);
        let missed = |done: &Scanned, readers: &[&str]| [&ours, &theirs].map(|u| miss_by(readers, done, u, 200, "stock").is_some());
        assert_eq!(missed(&done, &[MATERIALS, tool]), [false, false]);
        assert_eq!(missed(&done, &[tool]), [true, false], "switched off");
        assert_eq!(missed(&done, &["native-new", tool]), [true, false], "a changed reader");
        look(&mut done, tool, &ours);
        assert_eq!((missed(&done, &[tool]), done.len()), ([false, false], 2));
        assert_eq!(miss_by(&[MATERIALS, tool], &done, &ours, 300, "stock"), Some("material-game-changed"));
    }

    #[test]
    fn the_extract_gets_each_material_by_its_own_path() {
        let files = vec!["Marvel/Content/Marvel/VFX/MI_Glow.uasset".to_string(), "Marvel/Content/Marvel/VFX/MI_Glow.uexp".to_string(), "Marvel/Content/Marvel/VFX/T_Glow.uasset".to_string()];
        let mics = vec![crate::xtra_broken::match_key(&files[0]), "content/marvel/other/mi_listed".to_string()];
        assert_eq!(filters_of(&mics, &files), vec!["Marvel/Content/Marvel/VFX/MI_Glow.uasset".to_string(), "mi_listed".to_string()], "a path when the list has it, else the bare name");
        let alias = vec!["MarvelGAS/Marvel/VFX/MI_Hit.uasset".to_string()];
        assert_eq!(filters_of(&[crate::xtra_broken::match_key(&alias[0])], &alias), vec!["mi_hit".to_string()], "a mount alias goes as its bare name");
        assert_eq!((bare("Marvel/Content/Marvel/VFX/MI_Glow.uasset"), bare("MI_Glow")), ("mi_glow".to_string(), "mi_glow".to_string()));
    }

    #[test]
    fn bare_name_extract_drops_same_named_vanilla_copies_per_name_and_refuses_unmatched() {
        let mod_files = vec![
            "../../../Content/Marvel/VFX/MI_Glow.uasset".to_string(),
            "CustomRoot/Sub/MI_Other.uasset".to_string(),
        ];
        let extracted = vec![
            "Content/Marvel/VFX/MI_Glow".to_string(),
            "Marvel/Content/Marvel/VFX/MI_Glow".to_string(),
            "WeirdMount/MI_Other".to_string(),
        ];
        assert_eq!(
            mod_extracted_only(extracted, &mod_files),
            Some(vec!["Content/Marvel/VFX/MI_Glow".to_string(), "WeirdMount/MI_Other".to_string()]),
            "drops only the same-named vanilla copy, keeps a mixed-mount second material"
        );
        let unmatched = vec!["Marvel/Content/Marvel/VFX/MI_Glow".to_string()];
        assert_eq!(
            mod_extracted_only(unmatched, &mod_files),
            None,
            "when nothing matches the mod's paths, return None so check yields unknown instead of judging vanilla"
        );
        let mod_two = vec![
            "../../../Content/Marvel/VFX/MI_Glow.uasset".to_string(),
            "../../../Content/Marvel/VFX/MI_Second.uasset".to_string(),
        ];
        let vanilla_second = vec![
            "Content/Marvel/VFX/MI_Glow".to_string(),
            "Marvel/Content/Marvel/VFX/MI_Second".to_string(),
        ];
        assert_eq!(
            mod_extracted_only(vanilla_second, &mod_two),
            None,
            "when a second material only extracted its vanilla Marvel/Content copy, return None instead of judging vanilla as the mod's"
        );
    }

    #[test]
    fn a_material_is_judged_by_which_game_copy_its_shader_data_matches() {
        let long = |s: &str| s.repeat(MIN_SHADER_DATA);
        let (s1, s1b, s2, s3, s3b, x) = (long("1"), long("2"), long("3"), long("4"), long("5"), long("6"));
        let mine = map(&[("a/mi_old", &s1), ("a/mi_new", &s2), ("a/mi_cooked", &x), ("a/mi_own", &x), ("a/mi_eyes", "AAAA")]);
        let current = map(&[("a/mi_old", &s1b), ("a/mi_new", &s2), ("a/mi_cooked", &s3b), ("a/mi_eyes", "AAAA")]);
        let previous = map(&[("a/mi_old", &s1), ("a/mi_cooked", &s3)]);
        let previous: HashMap<String, u64> = previous.iter().map(|(k, s)| (k.clone(), crate::xtra_broken::fingerprint(s))).collect();
        let v = verdicts(&mine, &current, &[previous]);
        assert_eq!(v.get("a/mi_old"), Some(&Built::Older), "an older game copy's shader data");
        assert_eq!(v.get("a/mi_new"), Some(&Built::Current));
        assert_eq!(v.get("a/mi_cooked"), Some(&Built::Unknown), "cooked by the modder: like none of them");
        assert_eq!(v.get("a/mi_own"), None, "the mod's own, not in the game");
        assert_eq!(v.get("a/mi_eyes"), Some(&Built::Empty), "no shader data of its own: the same everywhere, so no evidence");
        assert_eq!(verdicts(&mine, &current, &[]).get("a/mi_old"), Some(&Built::Unknown), "no older copy found yet");
    }
}
