//! Behind REPAKXTRA_SCAN_NATIVE (xtra_switches.rs): saves what the Library's checks would have, from one read of each mod. One left out has no record, so they read it.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Mutex};

use rayon::prelude::*;

use crate::xtra_broken::checked_key;
use crate::xtra_scan_pass::{open_shared, quietly, Answer, Halt as Stop, Opening, Progress, READER, STOPPED};
use crate::xtra_vfx::files_id;
use crate::AppState;

const SWITCH: &str = "REPAKXTRA_SCAN_NATIVE";

pub(crate) fn enabled() -> bool {
    crate::xtra_switches::on(SWITCH)
}

// ---- the mods answered here ----

/// The mods (checked_key) whose records are from here, so they can be dropped again: by the switch turned off, or another reader.
#[derive(serde::Serialize, serde::Deserialize, Default)]
struct Kept {
    reader: u32,
    mods: BTreeMap<String, Own>,
    /// the game build and mappings a run last found every mod answered with
    #[serde(default)]
    answered: Option<(String, String)>,
    /// some of it was read while UAssetTool might not take over
    #[serde(default)]
    alone: bool,
}

impl Kept {
    fn knows(&self, now: &Now) -> bool {
        self.answered.as_ref().is_some_and(|(build, mapping)| *build == now.build && *mapping == now.mapping) || self.mods.values().any(|o| o.build == now.build && o.mapping == now.mapping)
    }
}

/// Nothing was left to ask with this game, so the next run opens what the mods share only once a mod needs it.
fn all_answered(file: &Path, now: &Now) -> Result<(), String> {
    let kept = Kept { reader: READER, answered: Some((now.build.clone(), now.mapping.clone())), ..own_in(file)? };
    crate::xtra_datadir::write_atomic(file, &serde_json::to_string(&kept).map_err(|e| e.to_string())?).map_err(|e| format!("{}: {e}", file.display()))
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
struct Own {
    utoc: PathBuf,
    /// its files, and the game and mappings they were read with
    files: String,
    build: String,
    mapping: String,
    /// the checks left to today's route: these files are not read for them again
    left: BTreeSet<String>,
    /// every class said to be gone is one the game still has, under another of its script packages
    disputed: bool,
    /// the older mappings on disk when its Blueprints were told: "matches" is only as good as the mappings that could have told an older game's
    #[serde(default)]
    older: Option<Vec<u64>>,
}

/// The builds before `usmap`'s there are mappings of in `dir`.
fn older_in(dir: &Path, usmap: &str) -> Vec<u64> {
    let build = |name: &str| crate::xtra_niagara::usmap_build(name).filter(|_| Path::new(name).extension().is_some_and(|e| e == "usmap"));
    let now = build(usmap);
    let mut all: Vec<u64> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| build(&e.file_name().to_string_lossy())).filter(|b| now.is_some_and(|n| *b < n)).collect();
    all.sort_unstable();
    all.dedup();
    all
}

/// Whether a mod's Blueprints are to be asked. A match and "of an older game" are only as good as the older mappings at hand: other ones can undo either. What the game's own copy shows stands.
fn ask_blueprints(said: Option<Option<String>>, same_older: bool) -> bool {
    said.is_none_or(|said| !same_older && said.is_none_or(|why| why == crate::xtra_layout::OLDER_GAME))
}

impl Own {
    fn remember_fallback(&mut self, check: &str, why: &str) {
        if check == "blueprints" && why.starts_with(crate::xtra_scan_checks::OLDER_MAPPING_UNREAD) {
            self.left.remove(check);
        } else {
            self.left.insert(check.to_string());
        }
    }

    fn told_with(&self, older: &[u64]) -> bool {
        self.older.as_deref() == Some(older)
    }
    fn of(&self, files: &str, now: &Now) -> bool {
        self.files == files && self.build == now.build && self.mapping == now.mapping
    }
}

const STORE: &str = "repakxtra-scan-native.json";

fn store() -> PathBuf {
    crate::app_dir().join(STORE)
}

/// None when there is none. One that cannot be read is an error, never an empty one: records of its mods are still about.
fn kept_in(file: &Path) -> Result<Option<Kept>, String> {
    match std::fs::read(file) {
        Ok(b) => serde_json::from_slice(&b).map(Some).map_err(|e| format!("{}: {e}", file.display())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", file.display())),
    }
}

/// The list to add to. One of another reader is an error: its records have to go first, which the next start does.
fn own_in(file: &Path) -> Result<Kept, String> {
    match kept_in(file)? {
        Some(k) if k.reader != READER => Err(format!("{}: of another reader", file.display())),
        k => {
            let k = k.unwrap_or_default();
            Ok(Kept { reader: READER, alone: k.alone || !crate::xtra_switches::fallback(), ..k })
        }
    }
}

/// The user asked for these mods (checked_key) again: every check may look at them. Whose their records are stays.
pub(crate) fn ask_again(utocs: &HashSet<String>) {
    ask_again_in(&store(), utocs).unwrap_or_else(|e| log::warn!("[scan native] {e}"))
}

/// In `left` instead of "marks" once a scan is asked for by hand: a class listing the tool saved since is no answer then.
const MARKS_AGAIN: &str = "marks again";

fn ask_again_in(file: &Path, utocs: &HashSet<String>) -> Result<(), String> {
    let Some(mut k) = kept_in(file)? else { return Ok(()) };
    let mut any = false;
    for (_, o) in k.mods.iter_mut().filter(|(key, o)| utocs.contains(*key) && !o.left.is_empty()) {
        let marks = o.left.contains("marks") || o.left.contains(MARKS_AGAIN);
        o.left = marks.then(|| MARKS_AGAIN.to_string()).into_iter().collect();
        any = true;
    }
    if !any {
        return Ok(());
    }
    crate::xtra_datadir::write_atomic(file, &serde_json::to_string(&k).map_err(|e| e.to_string())?).map_err(|e| format!("{}: {e}", file.display()))
}

/// The mods (checked_key) whose "stale" mark is of a class the game still has. Empty while the switch is off.
pub(crate) fn disputed(build: &str) -> HashSet<String> {
    if !enabled() {
        return HashSet::new();
    }
    let Ok(Some(k)) = kept_in(&store()) else { return HashSet::new() };
    k.mods.into_iter().filter(|(_, o)| k.reader == READER && o.disputed && o.build == build && files_id(&o.utoc).as_ref() == Some(&o.files)).map(|(key, _)| key).collect()
}

// ---- going back ----

/// Before any command can read a record: drops every one saved from here when they are not to be used any more.
pub(crate) fn at_start() {
    start_in(&crate::app_dir(), enabled());
}

fn start_in(app: &Path, on: bool) {
    let file = app.join(STORE);
    let kept = match kept_in(&file) {
        Ok(None) => return,
        Ok(Some(k)) if on && k.reader == READER => return,
        Ok(Some(k)) => Some(k.mods),
        // whose they are is lost: all go
        Err(e) => {
            log::warn!("[scan native] {e}");
            None
        }
    };
    // the records of every mod are asked for again, not only those of changed ones
    *WHOLE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    // the list goes last: as long as a record is left, the next start tries again
    let ours = |key: &str| kept.as_ref().is_none_or(|of| of.contains_key(key));
    let (records, listings) = (drop_records(app, kept.as_ref()), crate::xtra_uat_cli::drop_listings(app, &ours));
    match records.and(listings).and_then(|()| std::fs::remove_file(&file)) {
        Ok(()) => log::info!("[scan native] its answers were dropped, of {} mods", kept.map_or("all".into(), |k| k.len().to_string())),
        Err(e) => log::warn!("[scan native] its answers could not all be dropped: {e}"),
    }
}

/// UAssetTool may take over again: what was read without it goes, with every file list, so the scan asks for all of it. The other way round nothing goes, since its answers still hold.
fn follow_setting(app: &Path, tool_may: bool) {
    if !tool_may || !matches!(kept_in(&app.join(STORE)), Ok(Some(k)) if k.alone) {
        return;
    }
    match crate::xtra_uat_cli::drop_listings(app, &|_| true) {
        Ok(()) => start_in(app, false),
        Err(e) => log::warn!("[scan native] the file lists could not all be dropped: {e}"),
    }
}

/// Drops every record of these mods (None: of all mods) from the stores in `app`, all but their listings. A mesh keeps its history, without an answer. One store that cannot be changed does not keep the others.
fn drop_records(app: &Path, of: Option<&BTreeMap<String, Own>>) -> io::Result<()> {
    let ours = |key: &str| of.is_none_or(|of| of.contains_key(key.split('|').next().unwrap_or_default()));
    let meshes = crate::xtra_mesh::store();
    let checked = crate::xtra_broken::checked_store();
    let clean = |store: PathBuf| -> io::Result<()> {
        let file = app.join(store.file_name().unwrap_or_default());
        let bytes = match crate::xtra_datadir::read_store(&file) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            bytes => bytes?,
        };
        // the check it is of reads a damaged one as empty
        let Ok(mut all) = serde_json::from_slice::<serde_json::Map<String, serde_json::Value>>(&bytes) else {
            return crate::xtra_datadir::drop_from_store(&file, None);
        };
        if !all.keys().any(|k| ours(k)) {
            return Ok(());
        }
        if store == meshes {
            for d in all.iter_mut().filter(|(k, _)| ours(k)).filter_map(|(_, d)| d.as_object_mut()) {
                d.extend([("build".into(), "".into()), ("reason".into(), serde_json::Value::Null), ("skeletons".into(), serde_json::Value::Null)]);
            }
        } else {
            all.retain(|k, _| !ours(k));
        }
        crate::xtra_datadir::drop_from_store(&file, Some(&serde_json::Value::Object(all).to_string()))
    };
    let stores = [crate::xtra_niagara::layout_store(), crate::xtra_vfx_check::scan_store(), crate::xtra_layout::store(), crate::xtra_anims::store(), crate::xtra_broken::native_store(&checked), checked, meshes.clone()];
    let cleaned = stores.map(clean);
    let textures = crate::xtra_viewer::drop_textures(app, of.map(|of| of.values().map(|o| o.utoc.clone()).collect::<Vec<_>>()).as_deref());
    cleaned.into_iter().collect::<io::Result<()>>().and(textures)
}

// ---- what is still to answer ----

/// Which of a mod's records are missing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Todo {
    marks: bool,
    effects: bool,
    materials: bool,
    blueprints: bool,
    meshes: bool,
    animations: bool,
    textures: bool,
}

impl Todo {
    /// Whether the pass's check of this name has to look. One without a record of its own is always asked.
    fn asks(&self, check: &str) -> bool {
        match check {
            "marks" => self.marks,
            "effects" => self.effects,
            // one record tells both
            "materials" | "shaders" => self.materials,
            "blueprints" => self.blueprints,
            "meshes" => self.meshes,
            "animations" => self.animations,
            "textures" => self.textures,
            _ => true,
        }
    }
}

/// A mod's files as they were before any was read, as each store names them. Records are of these, whatever is there when they are saved.
#[derive(Clone, Debug, PartialEq)]
struct Stamps {
    files: String,
    parts: crate::xtra_uat_cli::Files,
    listing: crate::xtra_uat_cli::Files,
    toc: (u64, u64),
    effects: String,
}

impl Stamps {
    /// None when a file is missing, or one changed meanwhile.
    fn of(utoc: &Path, now: &Now) -> Option<Stamps> {
        let files = files_id(utoc)?;
        let stamps = Stamps {
            parts: crate::xtra_vfx_names::checked_files(utoc).ok()?,
            listing: crate::xtra_uat_cli::files_of(utoc)?,
            toc: crate::xtra_broken::file_stamp(utoc)?,
            effects: crate::xtra_niagara::layout_key_in(utoc, &format!("{}|{}", now.mapping, now.build))?,
            files,
        };
        // the second look is one of its own, or it would only repeat the first
        crate::xtra_look::again();
        (files_id(utoc).as_ref() == Some(&stamps.files)).then_some(stamps)
    }
}

struct Job {
    utoc: PathBuf,
    stamps: Stamps,
    /// the class listing saved before, when it holds
    listed: Option<crate::xtra_uat_cli::Listing>,
    details: crate::ModDetails,
    todo: Todo,
}

/// The game and mappings a run reads with, as each store names them.
#[derive(Clone, Debug, PartialEq)]
struct Now {
    paks: PathBuf,
    usmap: String,
    build: String,
    mapping: String,
    game: u64,
    containers: String,
}

impl Now {
    /// None while the saved mappings are not of the installed game: nothing is read then. What the mods share, already being opened when no run has answered or found any of them answered with this game: a mod then most likely needs it.
    fn of(mods_dir: &Path) -> Option<(Now, Option<Opening>)> {
        let paks = crate::xtra_broken::paks_dir(mods_dir)?;
        let usmap = crate::vfx_updater::commands::saved_usmap_path().filter(|u| Path::new(u).is_file() && crate::xtra_niagara::usmap_matches(u, &paks))?;
        let now = Now::read(paks, usmap)?;
        let told = kept_in(&store()).is_ok_and(|k| k.is_some_and(|k| k.knows(&now)));
        // beside the game's file list, which takes as long
        let opening = (!told).then(|| open_shared(&now.paks, &now.usmap));
        crate::xtra_broken::asset_list_complete(&now.paks).then_some((now, opening))
    }
    fn read(paks: PathBuf, usmap: String) -> Option<Now> {
        let containers = crate::xtra_broken::game_containers(&paks);
        let game = containers.iter().map(|c| c.2).max()?;
        Some(Now { build: crate::xtra_vfx::build_hash(&paks)?, mapping: crate::xtra_vfx::usmap_hash(&usmap), game, containers: crate::xtra_broken::build_key(&containers), paks, usmap })
    }
    fn same(&self) -> bool {
        Now::read(self.paks.clone(), self.usmap.clone()).as_ref() == Some(self)
    }
}

/// `scanned`: the mods the effects, material, and Blueprint checks are asked about. The others are asked for what they are and do.
fn jobs(now: &Now, older: &[u64], mod_paths: &[String], scanned: &HashSet<String>, state: &Arc<Mutex<AppState>>) -> Result<Vec<Job>, String> {
    let (effects, materials) = (crate::xtra_niagara::load_layouts(), crate::xtra_vfx_check::load_scanned(&crate::xtra_vfx_check::scan_store()));
    let (blueprints, meshes, animations) = (crate::xtra_layout::load_done(), crate::xtra_mesh::load_done(), crate::xtra_anims::load_done());
    let anims_id = crate::xtra_anims::scan_id_in(&now.mapping, &now.build);
    let at = crate::xtra_scan_pass::lap();
    let (own, tried) = (kept_in(&store())?.unwrap_or_default(), crate::xtra_unjudged::load(&crate::xtra_mesh::unjudged_store()));
    let unchecked = crate::xtra_viewer::textures_unchecked(&now.containers);
    // a copy that is on and one that is off can share their files: one mod, asked for what either is
    let mut mods: BTreeMap<String, (PathBuf, bool)> = BTreeMap::new();
    for p in mod_paths {
        let path = PathBuf::from(p);
        // built-ins and loaders are never scanned
        if crate::xtra_builtins::in_folder(&path) || crate::xtra_setup::is_managed_loader(&path) {
            continue;
        }
        let Some(utoc) = crate::xtra_vfx_check::selected_toc(&path).ok().filter(|u| *u == crate::xtra_bundle::companion(&path, "utoc") && u.is_file()) else { continue };
        mods.entry(checked_key(&utoc)).or_insert((utoc, false)).1 |= scanned.contains(p);
    }
    at("saved answers and the mods' files");
    // each check asks about the same files of the mod
    let job = |(key, (utoc, asked)): (String, (PathBuf, bool))| crate::xtra_look::once(|| {
        let stamps = Stamps::of(&utoc, now)?;
        let main = crate::xtra_vfx_names::main_file(&utoc).ok()?;
        let details = crate::compute_mod_details_for(&main, utoc.clone(), state).ok().filter(|d| !d.unlisted && !d.unread())?;
        let packages: Vec<String> = details.files.iter().filter(|f| crate::xtra_broken::is_package(f)).map(|f| crate::xtra_broken::match_key(f)).collect();
        if packages.is_empty() {
            return None;
        }
        let ours = own.mods.get(&key).filter(|o| o.of(&stamps.files, now));
        let left = ours.map(|o| &o.left);
        let open = |check: &str| !left.is_some_and(|l| l.contains(check));
        let listed = crate::xtra_uat_cli::saved_for_game(&utoc, stamps.listing.clone(), &now.containers);
        let todo = Todo {
            marks: match &listed {
                // the tool's own listing does not tell a class the game still has elsewhere
                Some(l) => left.is_none_or(|l| l.contains(MARKS_AGAIN)) && l.iter().any(|(_, _, mark)| mark == "stale"),
                None => open("marks") && !crate::xtra_uat_cli::partial(&utoc, &stamps.listing, &now.build),
            },
            effects: open("effects") && asked && details.category == "VFX" && !effects.contains_key(&stamps.effects),
            materials: open("materials") && asked && crate::xtra_vfx_check::scan_miss(&materials, &utoc, now.game, &now.build).is_some(),
            blueprints: open("blueprints") && details.has_layout_package() && ask_blueprints(crate::xtra_layout::found_now(&blueprints, &utoc, now.game, &now.mapping, &now.build), ours.is_some_and(|o| o.told_with(older))),
            meshes: open("meshes") && crate::xtra_mesh::scan_pass::wanted((&meshes, &tried), &utoc, &details.files, (&now.build, &now.mapping)),
            animations: open("animations") && packages.iter().any(|k| crate::xtra_broken::is_animation(k)) && crate::xtra_anims::told(&animations, &utoc, &anims_id).is_none(),
            textures: open("textures") && unchecked(&utoc),
        };
        (todo != Todo::default()).then_some(Job { utoc, stamps, listed, details, todo })
    });
    let all = mods.into_iter().collect::<Vec<_>>().into_par_iter().filter_map(job).collect();
    at("what each mod lacks");
    Ok(all)
}

// ---- what each mod is told ----

/// How many mods each check left to today's route, and why, for the log.
type Left = BTreeMap<String, usize>;

/// Whether every package was told: one that is old settles the mod, but not what the others are.
fn whole(a: &Answer) -> bool {
    a.asks.is_empty()
}

/// What the material check says of a mod, from its layout and its shaders. None: today's route. `by_path`: the scan asks for each by its whole path.
fn materials_told(layout: &Answer, shaders: &Answer, materials: usize, niagara: bool, by_path: bool) -> Option<Materials> {
    // the scan's own count of its materials, or the pass looked at others
    if layout.looked != materials || !whole(layout) || !whole(shaders) {
        return None;
    }
    let old_layout = layout.old?;
    match shaders.kind? {
        _ if old_layout => Some(Materials::Outdated { old_layout }),
        "outdated" => Some(Materials::Outdated { old_layout }),
        "current" | "custom" if !niagara => Some(Materials::Cleared),
        // by a bare name its extract brings the game's own of that name too, which would clear a mod with nothing of its own to compare
        "none" if !niagara && !by_path => None,
        _ => Some(Materials::Nothing),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Materials {
    Outdated { old_layout: bool },
    Cleared,
    /// looked at, and nothing said
    Nothing,
}

/// What a mod gets in each store, None where it gets nothing.
#[derive(Default)]
struct Told {
    listing: Option<crate::xtra_uat_cli::Listing>,
    disputed: Option<bool>,
    effects: bool,
    materials: Option<Materials>,
    /// the reason, None when its copies match
    blueprints: Option<Option<String>>,
    /// where the game has the skeletons its meshes fit
    meshes: Option<Vec<(String, (u64, u64))>>,
    animations: bool,
    textures: bool,
    /// the checks today's route answers from now on, and why
    left: Vec<(&'static str, String)>,
}

impl Told {
    fn any(&self) -> bool {
        self.listing.is_some() || self.effects || self.materials.is_some() || self.blueprints.is_some() || self.meshes.is_some() || self.animations || self.textures
    }
}

/// Why the pass did not tell: what it could not read, or that it found the mod old, which it never says alone.
fn untold(a: &HashMap<&'static str, Answer>, check: &str) -> String {
    a.get(check).map_or("not looked at".into(), |m| {
        m.asks.keys().find(|why| why.starts_with(crate::xtra_scan_checks::OLDER_MAPPING_UNREAD))
            .or_else(|| m.asks.keys().next()).cloned()
            .unwrap_or_else(|| if m.old == Some(true) { format!("found old, {:?}", m.said) } else { "not told".into() })
    })
}

fn tell(now: &Now, builds: Option<&crate::xtra_broken::AssetBuilds>, state: &(impl Fn(&str) -> Option<(u64, u64)> + Sync), j: &Job, a: &HashMap<&'static str, Answer>) -> Told {
    let mut t = Told::default();
    if j.todo.marks {
        let lines = a.get("marks").filter(|m| m.old.is_some() && whole(m)).map(|m| (m, crate::xtra_uat_cli::as_listed(&m.classes)));
        match lines.filter(|(_, l)| crate::xtra_uat_cli::kept(l)) {
            Some((m, lines)) => {
                t.disputed = Some(!m.disputed.is_empty() && !m.marked.iter().any(|k| k.ends_with(" stale")));
                t.listing = Some(lines);
            }
            None => t.left.push(("marks", "its classes".into())),
        }
    }
    if j.todo.effects {
        // one in an older layout is never told here: no mod to prove it on
        t.effects = a.get("effects").is_some_and(|e| e.old == Some(false));
        if !t.effects {
            t.left.push(("effects", untold(a, "effects")));
        }
    }
    if j.todo.materials {
        match tell_materials(builds, j, t.listing.as_ref().or(j.listed.as_ref()), a) {
            Ok(m) => t.materials = Some(m),
            Err(why) => t.left.push(("materials", why)),
        }
    }
    if j.todo.blueprints {
        t.blueprints = a.get("blueprints").filter(|b| b.old.is_some()).map(|b| b.said.clone());
        if t.blueprints.is_none() {
            t.left.push(("blueprints", untold(a, "blueprints")));
        }
    }
    if j.todo.meshes {
        // broken ones are left to the tool: no mod to prove them on
        t.meshes = a.get("meshes").filter(|m| m.old == Some(false)).and_then(|m| crate::xtra_mesh::scan_pass::places(state, &m.skeletons));
        if t.meshes.is_none() {
            t.left.push(("meshes", untold(a, "meshes")));
        }
    }
    if j.todo.animations {
        t.animations = a.get("animations").is_some_and(|m| m.old == Some(false));
        if !t.animations {
            t.left.push(("animations", untold(a, "animations")));
        }
    }
    if j.todo.textures {
        t.textures = a.get("textures").is_some_and(|m| m.old == Some(false));
        if !t.textures {
            t.left.push(("textures", "not told fine".into()));
        }
    }
    t
}

/// An error is why today's route answers. `listed`: the mod's listing, for the materials its names do not tell.
fn tell_materials(builds: Option<&crate::xtra_broken::AssetBuilds>, j: &Job, listed: Option<&crate::xtra_uat_cli::Listing>, a: &HashMap<&'static str, Answer>) -> Result<Materials, String> {
    let (all, _) = crate::xtra_broken::material_instances_by(builds, &j.details.files, || Some(listed.cloned())).filter(|(_, known)| *known).ok_or("its classes")?;
    if all.is_empty() {
        return Ok(Materials::Nothing);
    }
    let by_path = crate::xtra_vfx_check::filters_of(&all, &j.details.files).iter().all(|n| n.contains('/'));
    let niagara = j.details.files.iter().any(|f| {
        let f = f.replace('\\', "/").to_ascii_lowercase();
        let n = f.rsplit('/').next().unwrap_or_default();
        (n.starts_with("ns_") || n.starts_with("ne_")) && f.ends_with(".uasset")
    });
    let (layout, shaders) = (a.get("materials").ok_or("not read")?, a.get("shaders").ok_or("not read")?);
    materials_told(layout, shaders, all.len(), niagara, by_path).ok_or_else(|| "not told".into())
}

// ---- saving ----

/// A file and what it is to hold, None: it goes.
type Write = (PathBuf, Option<String>);

fn json(all: &impl serde::Serialize) -> Result<Option<String>, String> {
    serde_json::to_string(all).map(Some).map_err(|e| e.to_string())
}

/// Every file with what these mods were told in it, each record by the stamps taken before the mod was read: the listings, then the stores.
fn records(now: &Now, mods: &[(PathBuf, Stamps, Told)], withdrawn: &[PathBuf], findings: &mut crate::xtra_broken::Findings, fine: &mut crate::xtra_viewer::Fine) -> Result<(Vec<Write>, Vec<Write>), String> {
    let listings = mods.iter().filter_map(|(u, s, t)| crate::xtra_uat_cli::listing_files(u, &s.listing, (&now.containers, &now.build), t.listing.as_ref()?)).flatten().collect();
    let (mut effects, mut scanned) = (crate::xtra_niagara::load_layouts(), crate::xtra_vfx_check::load_scanned(&crate::xtra_vfx_check::scan_store()));
    for (_, s, _) in mods.iter().filter(|(_, _, t)| t.effects) {
        crate::xtra_niagara::settle(&mut effects, s.effects.clone(), false);
    }
    for (u, s, m) in mods.iter().filter_map(|(u, s, t)| Some((u, s, t.materials?))) {
        let (of, game) = (crate::xtra_vfx_names::bundle_stamp(&s.parts), (now.game, now.build.as_str()));
        match m {
            Materials::Outdated { old_layout } => findings.found(u, of, game, true, old_layout),
            Materials::Cleared => findings.found(u, of, game, false, false),
            Materials::Nothing => findings.settled(u),
        }
        crate::xtra_vfx_check::scanned(&mut scanned, crate::xtra_native_route::MATERIALS, u, &s.parts, now.game, &now.build);
    }
    let blueprints = mods.iter().filter_map(|(u, s, t)| Some((u.clone(), s.toc, t.blueprints.clone()?))).collect();
    let meshes = mods.iter().filter_map(|(u, s, t)| Some((u.clone(), s.files.clone(), t.meshes.clone()?))).collect();
    let animations = mods.iter().filter(|(_, _, t)| t.animations).map(|(u, s, _)| (u.clone(), s.files.clone())).collect();
    mods.iter().filter(|(_, _, t)| t.textures).for_each(|(u, s, _)| fine.fine(u, &s.files, &now.containers));
    let (seen, textures) = fine.text()?;
    let mut stores: Vec<Write> = findings.texts()?.into_iter().map(|(file, text)| (file, Some(text))).collect();
    stores.extend([
        (crate::xtra_niagara::layout_store(), json(&effects)?),
        (seen, Some(textures)),
        (crate::xtra_layout::store(), json(&crate::xtra_layout::with_told(blueprints, withdrawn, now.game, &now.build, &now.mapping))?),
        (crate::xtra_mesh::store(), json(&crate::xtra_mesh::scan_pass::with_fitting(meshes, now.game, &now.build))?),
        (crate::xtra_anims::store(), json(&crate::xtra_anims::with_current(animations, &crate::xtra_anims::scan_id_in(&now.mapping, &now.build)))?),
        (crate::xtra_vfx_check::scan_store(), json(&scanned)?),
    ]);
    Ok((listings, stores))
}

/// What a file held before, None: it was not there.
type Before = (PathBuf, Option<Vec<u8>>);

/// Whether a file already says `text`. A store is a map in no order, so its bytes differ each time it is made.
fn same(before: Option<&[u8]>, text: Option<&str>, listing: bool) -> bool {
    let (Some(before), Some(text)) = (before, text) else { return before.is_none() && text.is_none() };
    let says = |b: &[u8]| serde_json::from_slice::<serde_json::Value>(b).ok();
    before == text.as_bytes() || !listing && says(before).is_some_and(|b| says(text.as_bytes()) == Some(b))
}

fn put(files: &[Write], undo: &Mutex<Vec<Before>>, stop: &Stop) -> Result<(), String> {
    let listings = crate::xtra_uat_cli::listings();
    files.par_iter().try_for_each(|(path, text)| {
        if stop() {
            return Err(STOPPED.to_string());
        }
        let why = |e: io::Error| format!("{}: {e}", path.display());
        let before = match std::fs::read(path) {
            Ok(b) => Some(b),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(why(e)),
        };
        if same(before.as_deref(), text.as_deref(), path.starts_with(&listings)) {
            crate::xtra_datadir::store_stands(path);
            return Ok(());
        }
        undo.lock().unwrap_or_else(|e| e.into_inner()).push((path.clone(), before));
        match text {
            Some(text) => {
                let write = if path.starts_with(&listings) { crate::xtra_datadir::write_unsynced } else { crate::xtra_datadir::write_atomic };
                std::fs::create_dir_all(path.parent().unwrap_or(Path::new("."))).and_then(|()| write(path, text)).map_err(why)
            }
            None => std::fs::remove_file(path).map_err(why),
        }
    })
}

/// Writes one group after another, or none: a stop or a file that cannot be written puts every one back as it was.
fn put_all(groups: &[Vec<Write>], stop: &Stop) -> Result<(), String> {
    let undo = Mutex::default();
    groups.iter().try_for_each(|files| put(files, &undo, stop)).inspect_err(|_| {
        let mut all_back = true;
        for (path, before) in undo.into_inner().unwrap_or_else(|e| e.into_inner()).into_iter().rev() {
            // it names the mods whose records are still to be dropped, so it outlasts them
            if !all_back && groups[0].iter().any(|(p, _)| *p == path) {
                continue;
            }
            let back = match before {
                Some(bytes) => crate::xtra_datadir::write_atomic_bytes(&path, &bytes),
                None => std::fs::remove_file(&path).or_else(|e| if e.kind() == io::ErrorKind::NotFound { Ok(()) } else { Err(e) }),
            };
            if let Err(e) = back {
                all_back = false;
                log::warn!("[scan native] {}: {e}", path.display());
            }
        }
    })
}

/// Saves what the pass tells of each mod, as the checks save it. How many mods got a record.
fn save(now: &Now, older: &[u64], jobs: Vec<Job>, found: &HashMap<PathBuf, HashMap<&'static str, Answer>>, stop: &Stop) -> Result<(usize, Left), String> {
    let at = crate::xtra_scan_pass::lap();
    // neither the listings nor the material answers may be written by another meanwhile
    let _listings = crate::xtra_broken::hold_listings(&**stop).ok_or(STOPPED)?;
    if stop() {
        return Err(STOPPED.into());
    }
    let mut findings = crate::xtra_broken::Findings::hold();
    let mut fine = crate::xtra_viewer::Fine::hold();
    let mut own = own_in(&store())?;
    let mut left = Left::new();
    at("save: stores held");
    let builds = crate::xtra_broken::asset_builds(&now.paks);
    // looked up once: every look goes through all of the game's files, and `now` is compared after the last of them
    let states = crate::xtra_broken::package_states(&now.paks);
    let state = |key: &str| states.as_ref()?(key);
    let told: Vec<_> = jobs
        .into_par_iter()
        .map(|j| {
            let t = found.get(&j.utoc).map(|a| tell(now, builds.as_deref(), &state, &j, a));
            // of the files that were read, never of what came in since
            let same = crate::xtra_look::once(|| Stamps::of(&j.utoc, now)).as_ref() == Some(&j.stamps);
            (j.utoc, j.stamps, t.filter(|_| same))
        })
        .collect();
    at("save: each mod told");
    let mut mods = Vec::new();
    for (utoc, stamps, t) in told {
        // replaced meanwhile, or not read whole: nothing is kept of it, and the next run looks again
        let Some(t) = t else {
            *left.entry("not read".into()).or_default() += 1;
            continue;
        };
        let key = checked_key(&utoc);
        let was = own.mods.remove(&key).filter(|o| o.of(&stamps.files, now));
        let mut o = was.unwrap_or_else(|| Own { utoc: utoc.clone(), files: stamps.files.clone(), build: now.build.clone(), mapping: now.mapping.clone(), left: BTreeSet::new(), disputed: false, older: None });
        o.left.remove(MARKS_AGAIN);
        o.disputed = t.disputed.unwrap_or(o.disputed);
        if t.blueprints.is_some() {
            o.older = Some(older.to_vec());
        }
        for (check, why) in &t.left {
            *left.entry(format!("{check}: {why}")).or_default() += 1;
            o.remember_fallback(check, why);
        }
        own.mods.insert(key, o);
        mods.push((utoc, stamps, t));
    }
    // nothing to keep, so no file is touched: the checks asked next have each of these mods to themselves
    let unsure: Vec<&PathBuf> = mods.iter().filter(|(_, _, t)| t.left.iter().any(|(check, _)| *check == "blueprints")).map(|(u, ..)| u).collect();
    let withdrawn = if unsure.is_empty() { Vec::new() } else { crate::xtra_layout::of_older_game(&crate::xtra_layout::load_done(), unsure.into_iter(), &now.mapping) };
    if withdrawn.is_empty() && !mods.iter().any(|(_, _, t)| t.any()) {
        return if stop() { Err(STOPPED.into()) } else { Ok((0, left)) };
    }
    let (listings, mut stores) = records(now, &mods, &withdrawn, &mut findings, &mut fine)?;
    at("save: records made");
    if stop() {
        return Err(STOPPED.into());
    }
    if !now.same() {
        return Err("the game or its mappings changed".into());
    }
    // whose they are before any of them: a record without it could not be dropped again
    let mut groups = vec![vec![(store(), json(&own)?)], listings];
    // that a mod was checked goes last: without its finding it would look fine
    let checked = stores.split_off(stores.len() - 1);
    groups.extend([stores, checked]);
    at("save: game compared");
    put_all(&groups, stop)?;
    at("save: written");
    Ok((mods.iter().filter(|(u, _, t)| t.any() || withdrawn.contains(u)).count(), left))
}

/// The game, the mappings, and the older mappings every mod was last asked with: only then can a run look at the changed mods alone.
static WHOLE: Mutex<Option<(Now, Vec<u64>)>> = Mutex::new(None);

/// Answers what is missing of `mod_paths` (of `only`, once all were asked) and saves it: how many mods, and what is left to today's route. Stopped, it saves nothing.
pub(crate) async fn fill(state: Arc<Mutex<AppState>>, mod_paths: Vec<String>, scan_paths: Vec<String>, only: Option<Vec<String>>, stop: Stop, reading: Progress) -> Result<(usize, Left), String> {
    fill_of(state, mod_paths, scan_paths, only, true, stop, reading).await
}

/// `library`: whether these are the Library's mods. Others say nothing of whether every one was asked.
async fn fill_of(state: Arc<Mutex<AppState>>, mod_paths: Vec<String>, scan_paths: Vec<String>, only: Option<Vec<String>>, library: bool, stop: Stop, reading: Progress) -> Result<(usize, Left), String> {
    let mods_dir = state.lock().map_err(|e| e.to_string())?.game_path.clone();
    let clock = std::time::Instant::now();
    let looked = tauri::async_runtime::spawn_blocking(move || quietly(|| {
        let Some((now, opening)) = Now::of(&mods_dir) else { return Ok(None) };
        // before the pass gets any more of them: one that comes in meanwhile may not have been used
        let older = older_in(&crate::vfx_updater::commands::managed_usmap_dir(), &now.usmap);
        let whole = (now.clone(), older.clone());
        let mut last = WHOLE.lock().unwrap_or_else(|e| e.into_inner());
        let only = only.filter(|_| last.as_ref() == Some(&whole));
        let every = (library && only.is_none()).then_some(whole);
        if every.is_some() {
            *last = None;
        }
        drop(last);
        let mod_paths = only.unwrap_or(mod_paths);
        let jobs = jobs(&now, &older, &mod_paths, &scan_paths.into_iter().collect(), &state)?;
        if jobs.is_empty() {
            if library && opening.is_some() {
                all_answered(&store(), &now).unwrap_or_else(|e| log::warn!("[scan native] {e}"));
            }
            if every.is_some() {
                *WHOLE.lock().unwrap_or_else(|e| e.into_inner()) = every;
            }
            return Ok(None);
        }
        Ok::<_, String>(Some((now, older, jobs, opening, every)))
    })?);
    let Some((now, older, jobs, opening, every)) = looked.await.map_err(|e| e.to_string())?? else { return Ok((0, Left::new())) };
    if stop() {
        return Err(STOPPED.into());
    }
    let listed = clock.elapsed();
    let utocs: Vec<PathBuf> = jobs.iter().map(|j| j.utoc.clone()).collect();
    let opening = opening.unwrap_or_else(|| open_shared(&now.paks, &now.usmap));
    let todo: HashMap<PathBuf, Todo> = jobs.iter().map(|j| (j.utoc.clone(), j.todo)).collect();
    let asked = Arc::new(move |utoc: &Path, check: &str| todo.get(utoc).is_none_or(|t| t.asks(check)));
    let materials: Vec<PathBuf> = jobs.iter().filter(|j| j.todo.materials && j.details.files.iter().any(|f| crate::xtra_scan_pass::material_name(&crate::xtra_broken::match_key(f)))).map(|j| j.utoc.clone()).collect();
    let halted = stop.clone();
    // a slow connection does not hold the badges longer: the mods still without theirs are left to today's route
    let fetched = tokio::time::timeout(std::time::Duration::from_secs(20), crate::xtra_scan_pass::fetch_older(&now.usmap, &materials));
    let _ = crate::xtra_vfx::until(move || halted(), fetched).await.ok_or(STOPPED)?;
    log::info!("[scan native] older mappings at hand after {:.1}s", clock.elapsed().as_secs_f32());
    let told = crate::xtra_scan_pass::answers_with(opening, &now.paks, &now.usmap, &utocs, asked, stop.clone(), reading).await?;
    if stop() {
        return Err(STOPPED.into());
    }
    // a Check for update the user started saves the same answers
    let _checking = crate::xtra_vfx::turn(&crate::xtra_vfx_check::CHECKING).await.ok_or(STOPPED)?;
    let n = jobs.len();
    tauri::async_runtime::spawn_blocking(move || {
        let read = clock.elapsed();
        let found: HashMap<_, _> = told.into_iter().filter_map(|(utoc, a)| Some((utoc, a.inspect_err(|e| log::info!("[scan native] {e}")).ok()?.into_iter().collect()))).collect();
        let done = quietly(|| save(&now, &older, jobs, &found, &stop)).and_then(|done| done);
        // one that could not be read is asked again by the next run, whatever changed
        if every.is_some() && done.is_ok() && found.len() == n {
            *WHOLE.lock().unwrap_or_else(|e| e.into_inner()) = every;
        }
        let steps = format!("{n} mods looked up in {:.1}s, read in {:.1}s, saved in {:.1}s", listed.as_secs_f32(), read.saturating_sub(listed).as_secs_f32(), clock.elapsed().saturating_sub(read).as_secs_f32());
        log::info!("[scan native] {steps}");
        #[cfg(test)]
        eprintln!("{steps}, left to the tool: {:?}", done.as_ref().map(|d| &d.1));
        done
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Before the Library's checks: how many mods it answered. `scan_paths`: those the checks an update of the Mod Updater's settles are asked about.
#[tauri::command]
pub async fn xtra_scan_native(app: tauri::AppHandle, mod_paths: Vec<String>, scan_paths: Vec<String>, only: Option<Vec<String>>, state: tauri::State<'_, Arc<Mutex<AppState>>>) -> Result<usize, String> {
    if !enabled() {
        return if store().exists() { crate::xtra_vfx::answered(app, turned_off()).await } else { Ok(0) };
    }
    let (state, to) = (state.inner().clone(), app.clone());
    crate::xtra_vfx::answered(app, async move {
        let Some(_held) = every_turn().await else {
            crate::xtra_vfx::note_stopped();
            return Ok(0);
        };
        if !crate::xtra_vfx::background_may_run() {
            return Ok(0);
        }
        let clock = std::time::Instant::now();
        let stop = while_on(crate::xtra_vfx::stopping_here());
        let ending = stop.clone();
        crate::blocking(move || {
            let _listings = crate::xtra_broken::hold_listings(&*ending).ok_or(STOPPED)?;
            let _held = (crate::xtra_broken::Findings::hold(), crate::xtra_viewer::Fine::hold());
            follow_setting(&crate::app_dir(), crate::xtra_switches::fallback());
            Ok(())
        })
        .await?;
        // its own step: the header counts these mods before the run's planned steps
        let reading: Progress = Arc::new(move |at, all, utoc| crate::xtra_broken::scan_progress(&to, "mods", at, all, utoc));
        let (n, left) = fill(state, mod_paths, scan_paths, only, stop.clone(), reading).await.inspect_err(|e| {
            if stop() || e == STOPPED {
                crate::xtra_vfx::note_stopped();
            }
        })?;
        log::info!("[scan native] {n} mods answered in {:.1}s, left to the tool: {left:?}", clock.elapsed().as_secs_f32());
        Ok(n)
    })
    .await
}

/// The scan's own stop, or the switch turned off meanwhile.
fn while_on(scan: impl Fn() -> bool + Send + Sync + 'static) -> Stop {
    Arc::new(move || scan() || !enabled())
}

/// Turned off in Settings: its answers go before the older scan asks what is left. What cannot go now is tried again by the next scan.
async fn turned_off() -> Result<usize, String> {
    let Some(_held) = every_turn().await else {
        crate::xtra_vfx::note_stopped();
        return Ok(0);
    };
    crate::blocking(|| {
        let _listings = crate::xtra_broken::hold_listings(&|| false).ok_or(STOPPED)?;
        let _held = (crate::xtra_broken::Findings::hold(), crate::xtra_viewer::Fine::hold());
        start_in(&crate::app_dir(), enabled());
        Ok(0)
    })
    .await
}

/// Every check's own turn, so none of them writes its records meanwhile.
async fn every_turn() -> Option<Vec<tokio::sync::MutexGuard<'static, ()>>> {
    let mut held = Vec::new();
    for t in [&crate::xtra_niagara::SCANNING, &crate::xtra_vfx_check::SCAN, &crate::xtra_layout::SCAN, &crate::xtra_mesh::SCAN] {
        held.push(crate::xtra_vfx::turn(t).await?);
    }
    Some(held)
}

// ---- before a mod is installed ----

/// A verdict on a mod in a dropped file: that file, and the row it is in the install window.
#[derive(serde::Serialize, Debug)]
pub struct Dropped {
    from: String,
    name: String,
    variant: Option<String>,
    verdict: crate::xtra_broken::Shown,
}

/// The mods in a dropped file: itself, or an archive's where the drop unpacked it.
fn paks_in(from: &str) -> Vec<(PathBuf, Option<String>)> {
    let path = Path::new(from);
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pak")) {
        return vec![(path.into(), None)];
    }
    let Some(dir) = crate::xtra_unpacked::kept_dir(path) else { return Vec::new() };
    let paks = walkdir::WalkDir::new(&dir).into_iter().flatten().map(|e| e.into_path()).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pak")) && !crate::xtra_setup::is_managed_loader(p));
    paks.map(|p| (p.clone(), crate::install_mod::variant_of(&dir, &p))).collect()
}

/// Whether a file is not one of the mods folder's, by where both really are: a path can be written in other capitals or lead through a link. One that cannot be told is taken for the folder's.
fn outside(pak: &Path, mods_dir: &Path) -> bool {
    let real = |p: &Path| std::fs::canonicalize(p);
    matches!((real(pak), real(mods_dir)), (Ok(pak), Ok(dir)) if !pak.starts_with(&dir))
}

/// The badges these mods would get, from where they are: by the Library's own checks, so the two never disagree. Their records go again.
async fn beside(state: Arc<Mutex<AppState>>, paks: Vec<String>, stop: Stop) -> Result<Vec<crate::xtra_broken::Shown>, String> {
    let quiet: Progress = Arc::new(|_, _, _| {});
    let at = crate::xtra_scan_pass::lap();
    let filled = fill_of(state.clone(), paks.clone(), paks.clone(), None, false, stop.clone(), quiet).await;
    let (all, of) = (paks.clone(), state.clone());
    let told = match filled {
        Ok((0, _)) => Ok(Vec::new()),
        Ok(_) => crate::blocking(move || told_here(&of, all)).await,
        Err(e) => Err(e),
    };
    let said = match told {
        Ok(_) if stop() => Err(STOPPED.into()),
        Ok(told) if !told.is_empty() => crate::xtra_broken::broken_mods(None, None, None, told, state).await.map(|a| match a {
            crate::xtra_broken::Answer::List(v) | crate::xtra_broken::Answer::Judged { verdicts: v, .. } => v,
        }),
        told => told.map(|_| Vec::new()),
    };
    at("beside: read and judged");
    crate::blocking(move || forget_beside(&paks)).await?;
    at("beside: its records dropped");
    said
}

/// Whether the one read told a mod's classes.
fn classes_told(own: &Kept, utoc: &Path) -> bool {
    own.mods.get(&checked_key(utoc)).is_some_and(|o| !o.left.contains("marks") && !o.left.contains(MARKS_AGAIN))
}

/// The mods the Library's checks can judge without UAssetTool, which would list the classes of any other while the window is open. The rest get no badge here, and the Library judges them once they are in.
fn told_here(state: &Arc<Mutex<AppState>>, paks: Vec<String>) -> Result<Vec<String>, String> {
    use crate::xtra_broken::{is_animation, is_package, match_key};
    let mods_dir = state.lock().map_err(|e| e.to_string())?.game_path.clone();
    let (Some(own), Some(game)) = (kept_in(&store())?, crate::xtra_broken::paks_dir(&mods_dir).map(|p| crate::xtra_broken::build_key(&crate::xtra_broken::game_containers(&p)))) else { return Ok(Vec::new()) };
    let judged = |p: &String| {
        let utoc = crate::xtra_bundle::companion(Path::new(p), "utoc");
        // one listed in part is listed again when it has animations
        let still = || crate::compute_mod_details_for(&PathBuf::from(p), utoc.clone(), state).is_ok_and(|d| !d.files.iter().any(|f| is_package(f) && is_animation(&match_key(f))));
        classes_told(&own, &utoc) && (crate::xtra_uat_cli::files_of(&utoc).and_then(|f| crate::xtra_uat_cli::saved_for_game(&utoc, f, &game)).is_some() || still())
    };
    Ok(paks.into_iter().filter(judged).collect())
}

fn forget_beside(paks: &[String]) -> Result<(), String> {
    let keys: HashSet<String> = paks.iter().map(|p| checked_key(&crate::xtra_bundle::companion(Path::new(p), "utoc"))).collect();
    crate::xtra_broken::scan_forget(paks.to_vec());
    let _listings = crate::xtra_broken::hold_listings(&|| false).ok_or(STOPPED)?;
    let _held = (crate::xtra_broken::Findings::hold(), crate::xtra_viewer::Fine::hold());
    let Some(mut kept) = kept_in(&store())? else { return Ok(()) };
    let (gone, stay): (BTreeMap<_, _>, BTreeMap<_, _>) = std::mem::take(&mut kept.mods).into_iter().partition(|(k, _)| keys.contains(k));
    if gone.is_empty() {
        return Ok(());
    }
    // saved just now, so under this parser and by the path asked with, or the one an earlier drop of the same mod had
    let utocs: Vec<PathBuf> = paks.iter().map(|p| crate::xtra_bundle::companion(Path::new(p), "utoc")).chain(gone.values().map(|o| o.utoc.clone())).collect();
    drop_records(&crate::app_dir(), Some(&gone)).and_then(|()| crate::xtra_uat_cli::drop_listings_of(&crate::app_dir(), &utocs)).map_err(|e| e.to_string())?;
    crate::xtra_mesh::leave_out(&keys);
    kept.mods = stay;
    crate::xtra_datadir::write_atomic(&store(), &serde_json::to_string(&kept).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

/// The newest drop check the install window waits for no more. The ones before it are over too.
static DROP_OVER: AtomicU64 = AtomicU64::new(0);

/// The install window closed or shows other mods: its check `id` ends, since the folder it reads can go now.
#[tauri::command]
pub fn xtra_drop_stop(id: u64) {
    DROP_OVER.fetch_max(id, SeqCst);
}

fn drop_ends(id: u64, scan: impl Fn() -> bool + Send + Sync + 'static) -> Stop {
    Arc::new(move || scan() || id <= DROP_OVER.load(SeqCst))
}

/// While the install window is open: the badges the dropped mods would get once they are in. Nothing while the switch is off, the game runs, or something else has the checks. `id` goes up with every check, for `xtra_drop_stop`.
#[tauri::command]
pub async fn xtra_drop_verdicts(app: tauri::AppHandle, paths: Vec<String>, id: u64, state: tauri::State<'_, Arc<Mutex<AppState>>>) -> Result<Vec<Dropped>, String> {
    if !enabled() {
        return Ok(Vec::new());
    }
    let state = state.inner().clone();
    let told: Arc<Mutex<Vec<Dropped>>> = Arc::default();
    let to = told.clone();
    // 0: no badge of the Library's changed
    crate::xtra_vfx::answered(app, async move {
        let Some(_held) = every_turn().await else { return Ok(0) };
        let ended = drop_ends(id, crate::xtra_vfx::stopping_here());
        let stop = while_on(move || ended());
        if stop() {
            return Ok(0);
        }
        // looked up now: Install may have taken an archive's folder while this waited its turn
        let mods_dir = state.lock().map_err(|e| e.to_string())?.game_path.clone();
        // one dropped from the mods folder has its badge, and its records stay
        let from: Vec<(String, PathBuf, Option<String>)> = crate::blocking(move || Ok(paths.iter().flat_map(|f| paks_in(f).into_iter().map(|(p, v)| (f.clone(), p, v))).filter(|(_, p, _)| outside(p, &mods_dir)).collect())).await?;
        if from.is_empty() {
            return Ok(0);
        }
        let paks = from.iter().map(|(_, p, _)| p.to_string_lossy().into_owned()).collect();
        let shown = beside(state, paks, stop).await?;
        *to.lock().unwrap_or_else(|e| e.into_inner()) = shown.into_iter().filter_map(|verdict| {
            let (from, p, variant) = from.iter().find(|(_, p, _)| p.to_string_lossy() == verdict.verdict.path.as_str())?;
            Some(Dropped { from: from.clone(), name: p.file_stem()?.to_string_lossy().into_owned(), variant: variant.clone(), verdict })
        }).collect();
        Ok(0)
    })
    .await?;
    let told = std::mem::take(&mut *told.lock().unwrap_or_else(|e| e.into_inner()));
    Ok(told)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn a_mods_materials_are_told_as_the_scan_puts_layout_and_shaders_together() {
        let layout = |old, looked| Answer { old, looked, ..Answer::default() };
        let shaders = |kind| Answer { kind, ..Answer::default() };
        let told = |old, kind, niagara| materials_told(&layout(old, 3), &shaders(kind), 3, niagara, true);
        assert_eq!(told(Some(true), Some("none"), true), Some(Materials::Outdated { old_layout: true }));
        assert_eq!(told(Some(false), Some("outdated"), true), Some(Materials::Outdated { old_layout: false }));
        assert_eq!((told(Some(false), Some("custom"), false), told(Some(false), Some("current"), false)), (Some(Materials::Cleared), Some(Materials::Cleared)));
        assert_eq!(told(Some(false), Some("custom"), true), Some(Materials::Nothing), "effects are judged by their own check");
        assert_eq!((told(Some(false), Some("none"), true), told(Some(false), Some("none"), false)), (Some(Materials::Nothing), Some(Materials::Nothing)));
        let by_name = |kind, niagara| materials_told(&layout(Some(false), 3), &shaders(kind), 3, niagara, false);
        assert_eq!((by_name(Some("none"), false), by_name(Some("none"), true)), (None, Some(Materials::Nothing)), "the game's own of those names may come too");
        assert_eq!((told(None, Some("outdated"), true), told(Some(true), None, true)), (None, None), "either one not told");
        assert_eq!(materials_told(&layout(Some(false), 2), &shaders(Some("current")), 3, false, true), None, "not the materials the scan counts");
        let unsure = |a: Answer| Answer { asks: [("why".to_string(), 1)].into(), ..a };
        assert_eq!(materials_told(&unsure(layout(Some(true), 3)), &shaders(Some("current")), 3, false, true), None, "one is old and another was not told");
        assert_eq!(materials_told(&layout(Some(false), 3), &unsure(shaders(Some("outdated"))), 3, false, true), None, "its shaders neither");
    }

    #[test]
    fn a_closed_install_window_ends_its_check_and_no_later_one() {
        let ends = |id| drop_ends(id, || false);
        let (old, new) = (ends(7), ends(8));
        assert!(!old() && !new());
        xtra_drop_stop(7);
        xtra_drop_stop(5);
        assert!(old() && !new());
        assert!(drop_ends(9, || true)(), "the scan's own stop still counts");
    }

    #[test]
    fn only_a_dropped_mod_whose_classes_were_told_is_judged() {
        let own = |left: &[&str]| serde_json::json!({ "utoc": "u", "files": "f", "build": "b", "mapping": "m", "left": left, "disputed": false });
        let kept: Kept = serde_json::from_value(serde_json::json!({ "reader": READER, "mods": { "c:/m/told_p.utoc": own(&["meshes"]), "c:/m/left_p.utoc": own(&["marks"]), "c:/m/again_p.utoc": own(&[MARKS_AGAIN]) } })).unwrap();
        assert_eq!(["Told", "Left", "Again", "Unread"].map(|n| classes_told(&kept, Path::new(&format!("C:/M/{n}_P.utoc")))), [true, false, false, false]);
    }

    #[test]
    fn a_mod_of_the_mods_folder_is_never_taken_for_a_dropped_one() {
        let dir = tempfile::tempdir().unwrap();
        let (mods, other) = (dir.path().join("Mods"), dir.path().join("Mods2"));
        for d in [&mods, &other] {
            std::fs::create_dir_all(d.join("Sub")).unwrap();
            std::fs::write(d.join("Sub/A_9999999_P.pak"), "a").unwrap();
        }
        assert!(outside(&other.join("Sub/A_9999999_P.pak"), &mods));
        assert!(!outside(&mods.join("Sub/A_9999999_P.pak"), &mods));
        assert!(!outside(&mods.join("Gone.pak"), &mods) && !outside(&other.join("Sub/A_9999999_P.pak"), &dir.path().join("Gone")), "not told");
        #[cfg(windows)]
        assert!(!outside(&dir.path().join("mODS/sub/a_9999999_p.PAK"), &mods));
    }

    #[test]
    fn a_missing_record_asks_its_own_checks_alone() {
        const ALL: [&str; 8] = ["effects", "materials", "shaders", "blueprints", "animations", "meshes", "marks", "textures"];
        let asked = |t: Todo| ALL.into_iter().filter(|c| t.asks(c)).collect::<Vec<_>>();
        assert_eq!(asked(Todo::default()), [""; 0]);
        assert_eq!(asked(Todo { materials: true, ..Todo::default() }), ["materials", "shaders"]);
        assert_eq!(asked(Todo { marks: true, effects: true, ..Todo::default() }), ["effects", "marks"]);
        assert_eq!(asked(Todo { blueprints: true, meshes: true, animations: true, textures: true, ..Todo::default() }), ["blueprints", "animations", "meshes", "textures"]);
        assert!(Todo::default().asks("one added since"));
    }

    #[test]
    fn a_scan_the_user_starts_asks_again_what_an_earlier_one_left() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(STORE);
        ask_again_in(&file, &["c:/m/a_p.utoc".to_string()].into()).unwrap();
        assert!(!file.exists(), "nothing is made where nothing was kept");
        let own = |name: &str| serde_json::json!({ "utoc": name, "files": "f", "build": "b", "mapping": "m", "left": ["marks", "meshes"], "disputed": true });
        std::fs::write(&file, serde_json::json!({ "reader": READER, "mods": { "c:/m/a_p.utoc": own("a"), "c:/m/b_p.utoc": own("b") } }).to_string()).unwrap();
        ask_again_in(&file, &["c:/m/a_p.utoc".to_string()].into()).unwrap();
        let kept = kept_in(&file).unwrap().unwrap();
        let left = |key: &str| { let o = &kept.mods[key]; (o.left.iter().map(String::as_str).collect::<Vec<_>>(), o.disputed) };
        assert_eq!(left("c:/m/a_p.utoc"), (vec![MARKS_AGAIN], true), "its classes are asked over a listing the tool saved");
        assert_eq!(left("c:/m/b_p.utoc"), (vec!["marks", "meshes"], true), "the other mod's stay");
    }

    #[test]
    fn an_unreadable_older_mapping_does_not_make_blueprint_fallback_permanent() {
        let mut own: Own = serde_json::from_str(r#"{"utoc":"u","files":"f","build":"b","mapping":"m","left":[],"disputed":false}"#).unwrap();
        own.remember_fallback("blueprints", "Older game mapping unreadable: ended early");
        assert!(!own.left.contains("blueprints"));
        own.remember_fallback("blueprints", "unsupported package");
        assert!(own.left.contains("blueprints"));
    }

    #[test]
    fn a_match_told_without_an_older_builds_mappings_is_asked_again_when_they_come() {
        let dir = tempfile::tempdir().unwrap();
        let add = |build: u64| std::fs::write(dir.path().join(format!("5.3.2-{build}+++depot_marvel+S5.0_release-Marvel.usmap")), "").unwrap();
        let today = "C:/x/5.3.2-4228930+++depot_marvel+S5.0_release-Marvel.usmap";
        add(4_228_930);
        let kept: Own = serde_json::from_str(r#"{"utoc":"u","files":"f","build":"b","mapping":"m","left":[],"disputed":false}"#).unwrap();
        assert!(!kept.told_with(&older_in(dir.path(), today)), "one saved before this was kept is asked");
        let told = Own { older: Some(older_in(dir.path(), today)), ..kept };
        assert!(told.told_with(&older_in(dir.path(), today)), "nothing came in");
        add(4_042_190);
        assert_eq!(older_in(dir.path(), today), [4_042_190]);
        assert!(!told.told_with(&older_in(dir.path(), today)), "an older build's came in");
        let asked = |said: Option<Option<&str>>| [true, false].map(|same| ask_blueprints(said.map(|s| s.map(String::from)), same));
        assert_eq!(asked(None), [true, true], "never told");
        assert_eq!((asked(Some(None)), asked(Some(Some(crate::xtra_layout::OLDER_GAME)))), ([false, true], [false, true]), "new mappings can undo a match and an older game's");
        assert_eq!(asked(Some(Some("It lacks a function"))), [false, false], "the game's copy says so, not the mappings");
    }

    fn write_mod(dir: &Path, bytes: usize) -> PathBuf {
        for x in ["utoc", "ucas", "pak"] {
            std::fs::write(dir.join(format!("M_9999999_P.{x}")), vec![1; bytes]).unwrap();
        }
        dir.join("M_9999999_P.utoc")
    }

    #[test]
    fn a_record_is_of_the_files_that_were_read_whatever_came_in_since() {
        let dir = tempfile::tempdir().unwrap();
        let utoc = write_mod(dir.path(), 100);
        let now = Now { paks: dir.path().into(), usmap: "u".into(), build: "b".into(), mapping: "m".into(), game: 5, containers: "c".into() };
        let was = Stamps::of(&utoc, &now).unwrap();
        // the first look at them is kept, the last is not
        assert_eq!(crate::xtra_look::once(|| { files_id(&utoc).unwrap(); write_mod(dir.path(), 222); Stamps::of(&utoc, &now) }), None, "replaced while they were looked up");
        let is = Stamps::of(&utoc, &now).unwrap();
        assert_ne!(was, is);
        let line = |mark: &str| vec![("../../../Marvel/Content/A.uasset".to_string(), "Texture2D".to_string(), mark.to_string())];
        let told = Told { listing: Some(line("")), effects: true, materials: Some(Materials::Cleared), blueprints: Some(None), meshes: Some(Vec::new()), animations: true, textures: true, ..Told::default() };
        let key = checked_key(&utoc);
        let (listings, stores) = records(&now, &[(utoc.clone(), was.clone(), told)], &[], &mut crate::xtra_broken::Findings::hold(), &mut crate::xtra_viewer::Fine::hold()).unwrap();
        let of = |s: &Stamps| {
            let text = crate::xtra_uat_cli::listing_files(&utoc, &s.listing, ("c", "b"), &line("")).unwrap_or_default();
            let (size, at) = crate::xtra_vfx_names::bundle_stamp(&s.parts);
            (text, (size, at), s.files.clone(), s.toc.0, s.effects.clone())
        };
        let (old, new) = (of(&was), of(&is));
        // without UAssetTool beside the test no listing is kept
        let kept = !crate::xtra_vfx::parser_id().starts_with(crate::xtra_vfx::NO_PARSER);
        assert!(listings == old.0 && (listings != new.0) == kept && listings.is_empty() != kept);
        let mine: Vec<(String, Value)> = stores.iter().flat_map(|(_, t)| serde_json::from_str::<BTreeMap<String, Value>>(t.as_ref().unwrap()).unwrap()).filter(|(k, _)| k.starts_with(&key)).collect();
        assert_eq!(mine.len(), 6, "{mine:?}");
        let native = |file: &str| stores.iter().find(|(p, _)| p.ends_with(file)).unwrap().1.as_ref().unwrap().contains(crate::xtra_native_route::MATERIALS);
        assert!(native("repakxtra-vfx-checked.native.json") && !native("repakxtra-vfx-checked.json"), "filed under the reader that gave it");
        let seen = stores.iter().find(|(p, _)| p.ends_with("texcheck-seen.json")).and_then(|(_, t)| t.clone()).unwrap();
        assert!(seen.contains(&was.files) && !seen.contains(&is.files), "{seen}");
        for (k, v) in &mine {
            let of_old = *k == old.4 || v["files"] == old.2.as_str() || v["size"] == old.3 || v["size"] == old.1 .0 || v[0] == old.1 .0;
            let of_new = *k == new.4 || v["files"] == new.2.as_str() || v["size"] == new.3 || v["size"] == new.1 .0 || v[0] == new.1 .0;
            assert!(of_old && !of_new, "{k}: {v}");
        }
    }

    #[test]
    fn files_are_all_written_or_all_as_they_were() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b, c) = (dir.path().join("a"), dir.path().join("b"), dir.path().join("new/c"));
        std::fs::write(&a, "a0").unwrap();
        std::fs::write(&b, "b0").unwrap();
        let groups = [vec![(a.clone(), Some("a1".to_string()))], vec![(c.clone(), Some("c1".into())), (b.clone(), None)], vec![(b.clone(), Some("b2".into()))]];
        let state = || [&a, &b, &c].map(|p| std::fs::read_to_string(p).ok());
        let was = state();
        for after in 0..4 {
            let asked = std::sync::atomic::AtomicUsize::new(0);
            let stop: Stop = Arc::new(move || asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst) >= after);
            assert_eq!(put_all(&groups, &stop), Err(STOPPED.to_string()));
            assert_eq!(state(), was, "stopped after {after} files");
        }
        // one that cannot be written undoes the others too
        std::fs::create_dir(dir.path().join("folder")).unwrap();
        let bad = [groups[0].clone(), vec![(dir.path().join("folder"), Some("x".into()))]];
        assert!(put_all(&bad, &(Arc::new(|| false) as Stop)).is_err() && state() == was);
        put_all(&groups, &(Arc::new(|| false) as Stop)).unwrap();
        assert_eq!(state(), [Some("a1".into()), Some("b2".into()), Some("c1".into())]);
    }

    #[test]
    fn a_store_that_says_the_same_stays_as_it_is_written_or_put_back() {
        let dir = tempfile::tempdir().unwrap();
        let [same, other, damaged] = ["same", "other", "damaged"].map(|n| dir.path().join(n));
        let state = || [&same, &other, &damaged].map(|p| std::fs::read_to_string(p).unwrap());
        let was = [r#"{ "b": 1, "a": {"x": 2.5} }"#, r#"{ "b": 1 }"#, r#"{ "b": "#];
        [&same, &other, &damaged].iter().zip(was).for_each(|(p, t)| std::fs::write(p, t).unwrap());
        let text = r#"{"a":{"x":2.5},"b":1}"#;
        let files: Vec<Write> = [&same, &other, &damaged].map(|p| (p.clone(), Some(text.to_string()))).into();
        let undo = Mutex::default();
        put(&files, &undo, &(Arc::new(|| false) as Stop)).unwrap();
        assert_eq!(state(), [was[0], text, text], "in another order it is not written again");
        assert_eq!(undo.into_inner().unwrap().len(), 2, "and there is nothing to put back");
        // a later file that cannot be written puts back what was changed, and that alone
        [&other, &damaged].iter().zip(&was[1..]).for_each(|(p, t)| std::fs::write(p, t).unwrap());
        std::fs::create_dir(dir.path().join("folder")).unwrap();
        assert!(put_all(&[files, vec![(dir.path().join("folder"), Some("x".into()))]], &(Arc::new(|| false) as Stop)).is_err());
        assert_eq!(state(), was);
    }

    #[test]
    fn a_store_without_a_record_of_these_mods_is_not_written_when_theirs_go() {
        let dir = tempfile::tempdir().unwrap();
        let own: Own = serde_json::from_str(r#"{"utoc":"C:/M/A_P.utoc","files":"f","build":"b","mapping":"m","left":[],"disputed":false}"#).unwrap();
        let of = BTreeMap::from([("c:/m/a_p.utoc".to_string(), own)]);
        let (theirs, both) = (r#"{ "c:/m/b_p.utoc|1": { "build": "b" } }"#, r#"{ "c:/m/b_p.utoc|1": { "build": "b" }, "c:/m/a_p.utoc|1": { "build": "b" } }"#);
        let [layouts, meshes, anims] = ["vfx-layout-v2", "mesh-checked-v2", "anim-checked"].map(|n| dir.path().join(format!("repakxtra-{n}.json")));
        [(&layouts, theirs), (&meshes, theirs), (&anims, both)].iter().for_each(|(p, t)| std::fs::write(p, t).unwrap());
        std::fs::create_dir(dir.path().join("previews")).unwrap();
        let seen = dir.path().join("previews/texcheck-seen.json");
        let textures = r#"{ "tc-1": { "id": "x", "bad": false } }"#;
        std::fs::write(&seen, textures).unwrap();
        drop_records(dir.path(), Some(&of)).unwrap();
        let is = |p: &Path| std::fs::read_to_string(p).unwrap();
        assert_eq!((is(&layouts).as_str(), is(&meshes).as_str(), is(&seen).as_str()), (theirs, theirs, textures));
        assert_eq!(is(&anims), r#"{"c:/m/b_p.utoc|1":{"build":"b"}}"#);
    }

    #[cfg(windows)]
    #[test]
    fn one_store_another_program_holds_does_not_keep_the_other_answers() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let [effects, blueprints] = [crate::xtra_niagara::layout_store(), crate::xtra_layout::store()].map(|p| dir.path().join(p.file_name().unwrap()));
        [&effects, &blueprints].iter().for_each(|p| std::fs::write(p, r#"{ "c:/m/a_p.utoc|1": { "build": "b" } }"#).unwrap());
        let held = std::fs::File::options().read(true).share_mode(0).open(&effects).unwrap();
        assert!(drop_records(dir.path(), None).is_err(), "asked again at the next start");
        drop(held);
        // one it only keeps from changing is read without them meanwhile
        std::fs::write(&blueprints, r#"{ "c:/m/a_p.utoc|1": { "build": "b" }, "c:/m/b_p.utoc|1": { "build": "b" } }"#).unwrap();
        let own: Own = serde_json::from_str(r#"{"utoc":"C:/M/A_P.utoc","files":"f","build":"b","mapping":"m","left":[],"disputed":false}"#).unwrap();
        let held = std::fs::File::options().read(true).share_mode(1).open(&blueprints).unwrap();
        assert!(drop_records(dir.path(), Some(&BTreeMap::from([("c:/m/a_p.utoc".to_string(), own)]))).is_err());
        let said: BTreeMap<String, Value> = serde_json::from_slice(&crate::xtra_datadir::read_store(&blueprints).unwrap()).unwrap();
        assert_eq!(said.keys().collect::<Vec<_>>(), ["c:/m/b_p.utoc|1"]);
        drop(held);
        drop_records(dir.path(), None).unwrap();
        assert_eq!(std::fs::read_to_string(&blueprints).unwrap(), "{}");
    }

    #[test]
    fn a_library_with_nothing_to_ask_is_known_by_the_next_run_until_the_game_changes() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(STORE);
        let now = |build: &str, mapping: &str| Now { paks: "p".into(), usmap: "u".into(), build: build.into(), mapping: mapping.into(), game: 5, containers: "c".into() };
        let known = |n: &Now| kept_in(&file).unwrap().is_some_and(|k| k.knows(n));
        let own = serde_json::json!({ "utoc": "C:/M/A_P.utoc", "files": "f", "build": "old", "mapping": "m", "left": [], "disputed": true });
        std::fs::write(&file, serde_json::json!({ "reader": READER, "mods": { "c:/m/a_p.utoc": own } }).to_string()).unwrap();
        assert!(known(&now("old", "m")) && !known(&now("b", "m")));
        all_answered(&file, &now("b", "m")).unwrap();
        assert!(known(&now("b", "m")) && !known(&now("c", "m")) && !known(&now("b", "n")));
        let kept = kept_in(&file).unwrap().unwrap();
        assert!(kept.reader == READER && kept.mods.len() == 1, "whose the records are stays");
        // turned off it goes like any other
        start_in(dir.path(), false);
        assert!(!file.exists());
    }

    #[test]
    fn what_was_read_without_uassettool_goes_once_it_may_take_over() {
        let dir = tempfile::tempdir().unwrap();
        let (file, lists) = (dir.path().join(STORE), dir.path().join("mod-class-listings"));
        let list = lists.join("a.json");
        std::fs::create_dir_all(&lists).unwrap();
        let key = serde_json::json!([{ "files": [["C:/M/A_P.utoc", 1, { "secs_since_epoch": 1, "nanos_since_epoch": 0 }]], "game": "g", "parser": "p" }, []]);
        for (alone, tool_may, stays) in [(false, true, true), (true, false, true), (true, true, false)] {
            std::fs::write(&list, key.to_string()).unwrap();
            std::fs::write(&file, serde_json::json!({ "reader": READER, "mods": {}, "alone": alone }).to_string()).unwrap();
            follow_setting(dir.path(), tool_may);
            assert_eq!((file.exists(), list.exists()), (stays, stays), "{alone} {tool_may}");
        }
    }

    #[test]
    fn a_list_of_another_reader_is_never_taken_over() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(STORE);
        let now = Now { paks: "p".into(), usmap: "u".into(), build: "b".into(), mapping: "m".into(), game: 5, containers: "c".into() };
        let theirs = serde_json::json!({ "reader": READER - 1, "mods": {} }).to_string();
        std::fs::write(&file, &theirs).unwrap();
        assert!(all_answered(&file, &now).is_err() && own_in(&file).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), theirs);
        start_in(dir.path(), true);
        assert!(!file.exists(), "the next start still drops it");
        all_answered(&file, &now).unwrap();
        assert_eq!(own_in(&file).unwrap().reader, READER);
    }

    #[cfg(windows)]
    #[test]
    fn the_list_of_whose_they_are_stays_while_a_record_could_not_be_put_back() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let [list, a, b] = ["list", "a", "b"].map(|n| dir.path().join(n));
        [&list, &a, &b].iter().for_each(|p| std::fs::write(p, "0").unwrap());
        let groups = [&list, &a, &b].map(|p| vec![(p.clone(), Some("1".to_string()))]);
        // asked before each file: at the third another program has the second open, and the user stops it
        let (asked, file, open) = (std::sync::atomic::AtomicUsize::new(0), a.clone(), Arc::new(Mutex::new(None)));
        let held = open.clone();
        let stop: Stop = Arc::new(move || {
            let third = asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 2;
            if third {
                *held.lock().unwrap() = Some(std::fs::OpenOptions::new().read(true).share_mode(1).open(&file).unwrap());
            }
            third
        });
        assert_eq!(put_all(&groups, &stop), Err(STOPPED.to_string()));
        *open.lock().unwrap() = None;
        assert_eq!([&list, &a, &b].map(|p| std::fs::read_to_string(p).unwrap()), ["1", "1", "0"]);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 3, "no temporary file stays");
    }

    #[test]
    fn a_save_waits_for_no_lock_once_stopped_and_writes_nothing_without_an_answer() {
        let now = Now { paks: "gone".into(), usmap: "u".into(), build: "b".into(), mapping: "m".into(), game: 5, containers: "c".into() };
        let never = Arc::new(|| false) as Stop;
        assert_eq!(save(&now, &[], Vec::new(), &HashMap::new(), &never), Ok((0, Left::new())));
        let _busy = crate::xtra_broken::hold_listings(&|| false).unwrap();
        let clock = std::time::Instant::now();
        let stop: Stop = Arc::new(move || clock.elapsed().as_millis() > 100);
        assert_eq!(save(&now, &[], Vec::new(), &HashMap::new(), &stop), Err(STOPPED.to_string()));
    }

    #[test]
    fn turned_off_its_answers_go_before_the_list_does() {
        let own = |reader: u32| serde_json::json!({ "reader": reader, "mods": { "c:/m/a_p.utoc": { "utoc": "C:/M/A_P.utoc", "files": "f", "build": "b", "mapping": "m", "left": [], "disputed": true } } }).to_string();
        let fresh = |list: &str| {
            let dir = tempfile::tempdir().unwrap();
            for s in ["repakxtra-vfx-layout-v2.json", "repakxtra-vfx-checked.json", "repakxtra-vfx-checked.native.json", "repakxtra-vfx-check-scan-v2.json", "repakxtra-layout-checked.json", "repakxtra-anim-checked.json", "repakxtra-mesh-checked-v2.json"] {
                std::fs::write(dir.path().join(s), r#"{"c:/m/a_p.utoc|1":{"outdated":true,"build":"b","taken":["x"]},"c:/m/b_p.utoc|1":{"outdated":true,"build":"b"}}"#).unwrap();
            }
            let listings = dir.path().join("mod-class-listings");
            std::fs::create_dir_all(listings.join("partial")).unwrap();
            for (f, of) in [("1.json", "C:/M/A_P.utoc"), ("2.json", "C:/M/B_P.utoc"), ("partial/3.json", "C:/M/A_P.utoc")] {
                let key = serde_json::json!({ "files": [[of, 1, { "secs_since_epoch": 1, "nanos_since_epoch": 0 }]], "parser": "p", "game": "g" });
                std::fs::write(listings.join(f), serde_json::json!([key, []]).to_string()).unwrap();
            }
            // the texture answers are by a hash of the path
            let seen: BTreeMap<String, Value> = ["A", "B"].iter().map(|m| (crate::xtra_viewer::texture_key(Path::new(&format!("C:/M/{m}_P.utoc"))), serde_json::json!({ "id": m, "bad": false }))).collect();
            std::fs::create_dir(dir.path().join("previews")).unwrap();
            std::fs::write(dir.path().join("previews/texcheck-seen.json"), serde_json::to_string(&seen).unwrap()).unwrap();
            std::fs::write(dir.path().join(STORE), list).unwrap();
            dir
        };
        // whose records are left in every store: a, b
        let left = |dir: &Path| {
            let has = |m: &str| {
                let stores = std::fs::read_dir(dir).unwrap().flatten().filter(|e| e.path().is_file() && e.file_name() != STORE).filter(|e| {
                    let all: BTreeMap<String, Value> = serde_json::from_slice(&std::fs::read(e.path()).unwrap()).unwrap();
                    all.get(&format!("c:/m/{m}_p.utoc|1")).is_some_and(|v| v["build"] != "")
                });
                stores.count()
            };
            let listed = |f: &str| dir.join("mod-class-listings").join(f).is_file();
            (has("a"), has("b"), listed("1.json"), listed("2.json"), listed("partial/3.json"), dir.join(STORE).is_file())
        };
        let textures = |dir: &Path| std::fs::read_to_string(dir.join("previews/texcheck-seen.json")).map_or((false, false), |t| (t.contains("\"id\":\"A\""), t.contains("\"id\":\"B\"")));
        let kept = fresh(&own(READER));
        start_in(kept.path(), true);
        assert_eq!(textures(kept.path()), (true, true));
        assert_eq!(left(kept.path()), (7, 7, true, true, true, true), "on, by this reader");
        start_in(kept.path(), false);
        assert_eq!(left(kept.path()), (0, 7, false, true, false, false), "off: findings and all, of its mods only");
        assert_eq!(textures(kept.path()), (false, true));
        let mesh: Value = serde_json::from_slice(&std::fs::read(kept.path().join("repakxtra-mesh-checked-v2.json")).unwrap()).unwrap();
        assert_eq!(mesh["c:/m/a_p.utoc|1"]["taken"][0], "x", "a mesh's history stays");
        let other = fresh(&own(READER - 1));
        start_in(other.path(), true);
        assert_eq!(left(other.path()), (0, 7, false, true, false, false), "another reader's");
        // a damaged list names nobody: everyone's go
        for list in ["{\"reader\":", ""] {
            let damaged = fresh(list);
            start_in(damaged.path(), true);
            assert_eq!((left(damaged.path()), textures(damaged.path())), ((0, 0, false, false, false, false), (false, false)));
        }
        // a store that cannot be dropped keeps the list for the next start
        let stuck = fresh(&own(READER));
        let store = stuck.path().join("repakxtra-anim-checked.json");
        std::fs::remove_file(&store).unwrap();
        std::fs::create_dir(&store).unwrap();
        start_in(stuck.path(), false);
        assert!(stuck.path().join(STORE).is_file());
        std::fs::remove_dir(&store).unwrap();
        start_in(stuck.path(), false);
        assert!(!stuck.path().join(STORE).is_file() && !stuck.path().join("mod-class-listings/1.json").is_file());
        // an entry that is no record of a mesh is nobody's
        let odd = fresh(&own(READER));
        std::fs::write(odd.path().join("repakxtra-mesh-checked-v2.json"), r#"{"c:/m/a_p.utoc|1":5}"#).unwrap();
        start_in(odd.path(), false);
        assert!(!odd.path().join(STORE).is_file());
        // without a list nothing is touched
        let none = fresh("");
        std::fs::remove_file(none.path().join(STORE)).unwrap();
        start_in(none.path(), false);
        assert_eq!(left(none.path()), (7, 7, true, true, true, false));
    }

    fn read(p: &Path) -> Value {
        serde_json::from_slice(&std::fs::read(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))).unwrap()
    }

    /// The last one is read together with vfx-checked.
    const STORES: [&str; 7] = ["vfx-layout-v2", "vfx-checked", "vfx-check-scan-v2", "layout-checked", "mesh-checked-v2", "anim-checked", "vfx-checked.native"];

    /// Everything the switch may have saved in the app folder.
    fn saved(app: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
        let stores = STORES.iter().map(|s| app.join(format!("repakxtra-{s}.json"))).chain([app.join(STORE)]);
        let listings = ["mod-class-listings", "mod-class-listings/partial"].into_iter().flat_map(|d| std::fs::read_dir(app.join(d)).into_iter().flatten().flatten().map(|e| e.path()));
        stores.chain(listings).chain([app.join("previews/texcheck-seen.json")]).filter(|p| p.is_file()).map(|p| (p.clone(), std::fs::read(p).unwrap())).collect()
    }

    fn var(n: &str) -> PathBuf {
        PathBuf::from(std::env::var(n).unwrap_or_else(|_| panic!("{n} is not set")))
    }

    /// The app folder, the mappings, the finished scan's verdicts, its mods, and the app with their folder.
    fn library() -> (PathBuf, PathBuf, Value, Vec<String>, Arc<Mutex<AppState>>) {
        let app = crate::app_dir();
        assert!(app.starts_with(var("SCAN_BOX")) && enabled(), "{}", app.display());
        let usmap = PathBuf::from(crate::vfx_updater::commands::saved_usmap_path().expect("mappings"));
        assert!(usmap.starts_with(var("SCAN_BOX")), "{}", usmap.display());
        let shown = read(&var("SCAN_TRUTH").join("verdicts.json"));
        let mods: Vec<String> = serde_json::from_value(shown["mods"].clone()).unwrap();
        let state = Arc::new(Mutex::new(AppState { game_path: Path::new(&mods[0]).parent().unwrap().to_path_buf(), ..Default::default() }));
        assert!(saved(&app).is_empty());
        (app, usmap, shown, mods, state)
    }

    /// SCAN_TRUTH and SCAN_BOX as below. A stop taken back within the wait that ends a scan for good, at places all over the run.
    #[tokio::test]
    #[ignore = "needs a mod library and the answers of a finished scan"]
    async fn a_run_paused_and_resumed_saves_what_an_unpaused_one_does_or_nothing() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let (app, _, _, mods, state) = library();
        let run = async |stop: Stop| fill(state.clone(), mods.clone(), mods.clone(), None, stop, Arc::new(|_: usize, _: usize, _: &Path| {})).await;
        // all it leaves behind, without when it was read, and gone for the next run
        let take = || -> BTreeMap<PathBuf, Value> {
            saved(&app)
                .into_keys()
                .map(|p| {
                    let mut v = read(&p);
                    v.as_object_mut().into_iter().flat_map(|all| all.values_mut()).filter_map(Value::as_object_mut).for_each(|o| drop(o.remove("read")));
                    std::fs::remove_file(&p).unwrap();
                    (p, v)
                })
                .collect()
        };
        take();
        let asked = Arc::new(AtomicUsize::new(0));
        let count = asked.clone();
        let (n, _) = run(Arc::new(move || { count.fetch_add(1, SeqCst); false })).await.unwrap();
        let (whole, all) = (take(), asked.load(SeqCst));
        assert!(n >= 353 && whole.len() > 9, "{n} mods, {} files", whole.len());
        let (mut stopped, mut wrong) = (0, Vec::new());
        // the shortest there is, which only one worker sees, and one all of them see
        let places = (0..8).map(|i| 1 + all * i / 8).chain([all - 300, all - 5]).flat_map(|at| [(at, false), (at, true)]);
        for (at, long) in places {
            let (asked, since) = (AtomicUsize::new(0), std::sync::OnceLock::new());
            let paused = move || match asked.fetch_add(1, SeqCst) {
                n if n < at => false,
                n if !long => n == at,
                _ => since.get_or_init(std::time::Instant::now).elapsed().as_millis() < 250,
            };
            let said = run(Arc::new(paused)).await;
            let left = take();
            match said {
                Err(e) if e == STOPPED && left.is_empty() => stopped += 1,
                Ok((m, _)) if m == n && left == whole => {}
                said => wrong.push(format!("paused at {at} of {all}, long {long}: {:?}, not the same: {:?}", said.map(|s| s.0), whole.keys().filter(|p| left.get(*p) != whole.get(*p)).filter_map(|p| p.file_name()).collect::<Vec<_>>())),
            }
        }
        eprintln!("paused twice at ten places of {all}: {stopped} ended as stopped, {} wrong", wrong.len());
        assert!(wrong.is_empty(), "{wrong:#?}");
        assert_eq!((run(Arc::new(|| false)).await.unwrap().0, take() == whole), (n, true), "and the next run is a whole one");
    }

    /// SCAN_TRUTH and SCAN_BOX as below. The records of one kind go at a time: the checks they are of alone save what a whole scan did, and every badge and reason stays.
    #[tokio::test]
    #[ignore = "needs a mod library and the answers of a finished scan"]
    async fn one_kind_of_answer_missing_is_told_as_by_a_whole_scan() {
        let (app, usmap, _, mods, state) = library();
        let run = async || fill(state.clone(), mods.clone(), mods.clone(), None, Arc::new(|| false), Arc::new(|_: usize, _: usize, _: &Path| {})).await.unwrap();
        // without when each was read, and a listing's rows in one order: a mod's packages read together come first
        let kept = || -> BTreeMap<PathBuf, Value> {
            let mut all: BTreeMap<_, _> = saved(&app).into_keys().map(|p| (p.clone(), read(&p))).collect();
            all.values_mut().flat_map(|v| v.as_object_mut().into_iter().flat_map(|o| o.values_mut())).filter_map(Value::as_object_mut).for_each(|o| drop(o.remove("read")));
            all.values_mut().filter_map(|v| v.get_mut(1)?.as_array_mut()).for_each(|rows| rows.sort_by_key(Value::to_string));
            all
        };
        let badges = async || {
            let mut all = serde_json::to_value(crate::xtra_broken::broken_mods(None, Some(true), None, mods.clone(), state.clone()).await.unwrap()).unwrap()["verdicts"].as_array().unwrap().clone();
            all.sort_by_key(|v| v["path"].to_string());
            all
        };
        run().await;
        let (whole, shown) = (kept(), badges().await);
        assert!(whole.len() > 300 && shown.len() > 100, "{} files, {} badges", whole.len(), shown.len());
        let paks = crate::xtra_broken::paks_dir(&state.lock().unwrap().game_path).unwrap();
        let mut wrong = Vec::new();
        for (kind, of) in [("marks", &["mod-class-listings"][..]), ("effects", &["vfx-layout-v2"]), ("materials", &["vfx-check-scan-v2", "vfx-checked.native"]), ("blueprints", &["layout-checked"]), ("meshes", &["mesh-checked-v2"]), ("animations", &["anim-checked"]), ("textures", &["texcheck-seen"])] {
            let gone: Vec<PathBuf> = whole.keys().filter(|p| of.iter().any(|o| p.to_string_lossy().contains(o))).cloned().collect();
            assert!(!gone.is_empty(), "{kind}");
            gone.iter().for_each(|p| std::fs::remove_file(p).unwrap());
            let now = Now::of(&state.lock().unwrap().game_path).unwrap().0;
            let asked: Vec<PathBuf> = jobs(&now, &older_in(&crate::vfx_updater::commands::managed_usmap_dir(), &now.usmap), &mods, &mods.iter().cloned().collect(), &state).unwrap().into_iter().map(|j| {
                let others: Vec<&str> = ["effects", "materials", "blueprints", "animations", "meshes", "marks", "textures"].into_iter().filter(|c| *c != kind && j.todo.asks(c)).collect();
                assert!(others.is_empty(), "{}: {others:?} beside {kind}", j.utoc.display());
                j.utoc
            }).collect();
            eprintln!("== {kind}: {} mods, every check:", asked.len());
            crate::xtra_scan_pass::answers(&paks, &usmap.to_string_lossy(), &asked, Arc::new(|| false), Arc::new(|_, _, _| {})).await.unwrap();
            eprintln!("== {kind}: {} mods, its own:", asked.len());
            let at = |p: &PathBuf| std::fs::metadata(p).and_then(|m| m.modified()).ok();
            let stood: BTreeMap<_, _> = saved(&app).into_keys().map(|p| (p.clone(), at(&p))).collect();
            let (n, left) = run().await;
            let written: Vec<_> = saved(&app).into_keys().filter(|p| stood.get(p).is_none_or(|t| *t != at(p))).filter(|p| p.parent() == Some(app.as_path())).filter_map(|p| Some(p.file_name()?.to_owned())).collect();
            eprintln!("== {kind}: {} stores in the app folder written: {written:?}", written.len());
            let (is, says) = (kept(), badges().await);
            let not: Vec<_> = whole.keys().chain(is.keys()).collect::<BTreeSet<_>>().into_iter().filter(|p| whole.get(*p) != is.get(*p)).collect();
            eprintln!("== {kind}: {n} answered, {left:?} left, {} files not the same, badges the same: {}", not.len(), says == shown);
            if !not.is_empty() || says != shown {
                wrong.push(format!("{kind}: {not:?}"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// SCAN_TRUTH and SCAN_BOX as below. Mods read before they are installed get the Library's own badges, and leave nothing behind.
    #[tokio::test]
    #[ignore = "needs a mod library and the answers of a finished scan"]
    async fn a_mod_not_installed_yet_gets_the_badge_it_would_have() {
        let (app, _, shown, mods, state) = library();
        let never = || Arc::new(|| false) as Stop;
        let stem = |p: &str| Path::new(p).file_stem().unwrap().to_string_lossy().into_owned();
        let said = |v: &Value| (stem(v["path"].as_str().unwrap()), v["kind"].as_str().unwrap().to_string());
        let truth: BTreeMap<String, String> = shown["broken"].as_array().unwrap().iter().map(said).collect();
        let outside = tempfile::tempdir_in(var("SCAN_BOX")).unwrap();
        // every kind of badge, and as many mods without one
        let (mut with, mut without) = (BTreeMap::<&str, usize>::new(), 0);
        let mut picked = Vec::new();
        for m in &mods {
            let (name, main) = (stem(m), Path::new(m));
            let take = match truth.get(&name) {
                Some(kind) => { let n = with.entry(kind.as_str()).or_default(); *n += 1; *n <= 5 }
                None => { without += 1; without <= 15 }
            };
            if !take || !crate::xtra_bundle::companion(main, "utoc").is_file() { continue; }
            // on or off there, a download is a .pak
            for (from, x) in [(main.to_path_buf(), "pak"), (crate::xtra_bundle::companion(main, "utoc"), "utoc"), (crate::xtra_bundle::companion(main, "ucas"), "ucas")] {
                std::fs::hard_link(&from, outside.path().join(format!("{name}.{x}"))).unwrap();
            }
            picked.push(outside.path().join(format!("{name}.pak")).to_string_lossy().into_owned());
        }
        assert!(picked.len() > 10, "{}", picked.len());
        let mut wrong = Vec::new();
        for p in &picked {
            let clock = std::time::Instant::now();
            let now = beside(state.clone(), vec![p.clone()], never()).await.unwrap();
            let name = stem(p);
            let kind = now.first().map(|v| v.verdict.kind.to_string());
            eprintln!("{:.2}s {name}: {kind:?}, installed {:?}", clock.elapsed().as_secs_f32(), truth.get(&name));
            if kind.is_some() && kind.as_ref() != truth.get(&name) { wrong.push(name); }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
        assert!(WHOLE.lock().unwrap().is_none(), "the Library is still to be asked");
        let here = outside.path().file_name().unwrap().to_string_lossy().to_lowercase();
        let left: Vec<_> = saved(&app).into_iter().filter(|(_, b)| String::from_utf8_lossy(b).to_lowercase().contains(&here)).map(|(p, _)| p).collect();
        assert!(left.is_empty(), "{left:?}");
    }

    /// SCAN_TRUTH and SCAN_BOX as below. Beside a whole Library's answers, a mod read before it is installed gets its badge and changes none of them, stopped or not.
    #[tokio::test]
    #[ignore = "needs a mod library and the answers of a finished scan"]
    async fn a_dropped_mod_leaves_the_librarys_answers_as_they_were() {
        let (app, _, _, mods, state) = library();
        let never = || Arc::new(|| false) as Stop;
        fill(state.clone(), mods.clone(), mods.clone(), None, never(), Arc::new(|_: usize, _: usize, _: &Path| {})).await.unwrap();
        let all = || saved(&app).into_keys().map(|p| { let v = read(&p); (p, v) }).collect::<BTreeMap<_, _>>();
        let was = all();
        let stem = |p: &str| Path::new(p).file_stem().unwrap().to_string_lossy().into_owned();
        let says = |v: &crate::xtra_broken::Shown| { let v = serde_json::to_value(v).unwrap(); (v["kind"].to_string(), v["reason"].to_string()) };
        let badges = async |of: Vec<String>| match crate::xtra_broken::broken_mods(None, None, None, of, state.clone()).await.unwrap() {
            crate::xtra_broken::Answer::List(v) | crate::xtra_broken::Answer::Judged { verdicts: v, .. } => v.iter().map(|v| (stem(&v.verdict.path), says(v))).collect::<BTreeMap<_, _>>(),
        };
        let installed = badges(mods.clone()).await;
        let outside = tempfile::tempdir_in(var("SCAN_BOX")).unwrap();
        let mut wrong = Vec::new();
        for (i, m) in mods.iter().filter(|m| crate::xtra_bundle::companion(Path::new(m), "utoc").is_file()).step_by(23).enumerate() {
            let name = stem(m);
            // on or off there, a download is a .pak
            for (from, x) in [(PathBuf::from(m), "pak"), (crate::xtra_bundle::companion(Path::new(m), "utoc"), "utoc"), (crate::xtra_bundle::companion(Path::new(m), "ucas"), "ucas")] {
                std::fs::hard_link(from, outside.path().join(format!("{name}.{x}"))).unwrap();
            }
            let pak = outside.path().join(format!("{name}.pak")).to_string_lossy().into_owned();
            let asked = std::sync::atomic::AtomicUsize::new(0);
            // every third is stopped somewhere on its way
            let stop: Stop = if i % 3 == 2 { Arc::new(move || asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst) >= 3 * i) } else { never() };
            let said = beside(state.clone(), vec![pak], stop).await.map(|v| v.first().map(&says));
            eprintln!("{name}: {:?}, installed {:?}", said.as_ref().map(|s| s.as_ref().map(|s| &s.0)), installed.get(&name).map(|s| &s.0));
            // an original kept beside its update shows no badge there
            let updated = crate::xtra_vfx::unbroken_stem(&name) != name;
            if said.as_ref().is_ok_and(|s| s.is_some() && !updated && s.as_ref() != installed.get(&name)) || said.is_err_and(|e| e != STOPPED) {
                wrong.push(format!("{name}: its badge"));
            }
            let is = all();
            if is != was {
                wrong.push(format!("{name}: {:?}", was.keys().chain(is.keys()).collect::<BTreeSet<_>>().into_iter().filter(|p| was.get(*p) != is.get(*p)).collect::<Vec<_>>()));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// SCAN_TRUTH: a finished scan's verdicts and stores, of mods still where they were. The app folder is inside SCAN_BOX, without any scan's answers.
    #[tokio::test]
    #[ignore = "needs a mod library and the answers of a finished scan"]
    async fn the_final_verdicts_are_the_finished_scans() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let truth = var("SCAN_TRUTH");
        let (app, usmap, shown, mods, state) = library();
        let never = || Arc::new(|| false) as Stop;
        let quiet = || Arc::new(|_: usize, _: usize, _: &Path| {}) as Progress;

        // how often a run asks whether to stop, then stopped at the first, early, midway, and in the middle of saving
        let asked = Arc::new(AtomicUsize::new(0));
        let count = asked.clone();
        fill(state.clone(), mods.clone(), mods.clone(), None, Arc::new(move || { count.fetch_add(1, SeqCst); false }), quiet()).await.unwrap();
        saved(&app).keys().for_each(|p| std::fs::remove_file(p).unwrap());
        let count = asked.clone();
        asked.store(0, SeqCst);
        fill(state.clone(), mods.clone(), mods.clone(), None, Arc::new(move || { count.fetch_add(1, SeqCst); false }), quiet()).await.unwrap();
        saved(&app).keys().for_each(|p| std::fs::remove_file(p).unwrap());
        let all = asked.load(SeqCst);
        for at in [0, 200, all / 2, all - 300, all - 3] {
            let n = AtomicUsize::new(0);
            let e = fill(state.clone(), mods.clone(), mods.clone(), None, Arc::new(move || n.fetch_add(1, SeqCst) >= at), quiet()).await.unwrap_err();
            assert_eq!((e.as_str(), saved(&app).len()), (STOPPED, 0), "stopped at {at} of {all}");
        }
        eprintln!("stopped at five places of {all}: nothing saved");

        let clock = std::time::Instant::now();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let of = seen.clone();
        let reading: Progress = Arc::new(move |at, all, _: &Path| of.lock().unwrap().push((at, all)));
        let (n, left) = fill(state.clone(), mods.clone(), mods.clone(), None, never(), reading).await.unwrap();
        let mut seen = std::mem::take(&mut *seen.lock().unwrap());
        seen.sort_unstable();
        assert!(seen.len() > n / 2 && seen.len() <= n && seen.windows(2).all(|w| w[0].0 < w[1].0) && seen.iter().all(|s| s.1 == n), "each mod told once at most: {} of {n}", seen.len());
        eprintln!("{n} of {} mods answered in {:.1}s (one run, profiling only), left to the tool: {left:#?}", mods.len(), clock.elapsed().as_secs_f32());
        assert_eq!(left, BTreeMap::from([("textures: not told fine".to_string(), 1)]), "what is left to today's route");
        let again = std::time::Instant::now();
        assert_eq!(fill(state.clone(), mods.clone(), mods.clone(), None, never(), quiet()).await.unwrap().0, 0, "nothing is read twice");
        eprintln!("asked again: {:.2}s", again.elapsed().as_secs_f32());

        // on a PC the tool scanned already: only the marks it cannot tell are read again
        let kept_here = std::fs::read(store()).unwrap();
        std::fs::remove_file(store()).unwrap();
        let (again, _) = fill(state.clone(), mods.clone(), mods.clone(), None, never(), quiet()).await.unwrap();
        let (now, before): (Kept, Kept) = (kept_in(&store()).unwrap().unwrap(), serde_json::from_slice(&kept_here).unwrap());
        let said = |k: &Kept| k.mods.iter().filter(|(_, o)| o.disputed).map(|(k, _)| k.clone()).collect::<Vec<_>>();
        eprintln!("{again} mods read again beside the tool's records, {} disputed", said(&now).len());
        assert_eq!((said(&now).len(), said(&now)), (28, said(&before)));
        std::fs::write(store(), kept_here).unwrap();

        // every record against the scan's own. The ids are of the tool's build and the mappings' folder
        let (parser, mapping) = (crate::xtra_vfx::parser_id(), crate::xtra_vfx::usmap_hash(&usmap.to_string_lossy()));
        let layouts = read(&truth.join("stores/repakxtra-layout-checked.json"));
        let first = layouts.as_object().unwrap().values().next().unwrap().clone();
        let here = |t: String| t.replace(first["parser"].as_str().unwrap(), parser).replace(first["usmap"].as_str().unwrap(), &mapping);
        let mut wrong = Vec::new();
        let unjudged = std::fs::read_to_string(truth.join("stores/repakxtra-mesh-unjudged.json")).unwrap();
        for (name, least) in STORES.into_iter().zip([78, 128, 353, 35, 88, 75]).chain([("mesh-unjudged", 0)]) {
            let file = format!("repakxtra-{name}.json");
            let theirs: BTreeMap<String, Value> = serde_json::from_str(&here(std::fs::read_to_string(truth.join("stores").join(&file)).unwrap())).unwrap();
            // the native reader's own, under its id and beside the shared file
            let mine = |file: &str| -> BTreeMap<String, Value> { std::fs::read_to_string(app.join(file)).ok().map(|t| serde_json::from_str(&t.replace(crate::xtra_native_route::MATERIALS, parser)).unwrap()).unwrap_or_default() };
            let mut ours = mine(&file);
            if name == "vfx-checked" {
                assert!(ours.is_empty(), "an app without the native reader takes these for its own");
                ours = mine("repakxtra-vfx-checked.native.json");
            }
            let bare = |v: &Value| {
                let mut v = v.clone();
                if let Some(o) = v.as_object_mut() {
                    o.remove("read");
                }
                v
            };
            let (mut same, mut older_records) = (0, Vec::new());
            for (k, v) in &ours {
                match theirs.get(k) {
                    // the shipped scan does not tell one of an older game build
                    Some(t) if t["reason"].is_null() && v["reason"] == crate::xtra_layout::OLDER_GAME && crate::xtra_scan_checks::tests::of_an_older_game(k.split('|').next().unwrap()) => older_records.push(k.clone()),
                    Some(t) if bare(t) == bare(v) => same += 1,
                    // the tool does not tell the bones of the game's skeleton it fits
                    None if name == "mesh-checked-v2" && v["reason"].is_null() && unjudged.contains(v["files"].as_str().unwrap()) => eprintln!("  judged here only: {k}"),
                    t => wrong.push(format!("{name} {k}: {v} here, {t:?} by the scan")),
                }
            }
            if same + older_records.len() < least {
                wrong.push(format!("{name}: {same} records the same, not {least}"));
            }
            // what was handed back is today's route's: its own answers stand in for running it
            let missing: Vec<String> = theirs.keys().filter(|k| !ours.contains_key(*k)).cloned().collect();
            eprintln!("{name}: {same} records the same, {} by the scan only, {} of an older game build", missing.len(), older_records.len());
            missing.iter().for_each(|k| eprintln!("  {}", k.rsplit('/').next().unwrap_or(k).split('|').next().unwrap_or_default()));
            ours.extend(missing.into_iter().map(|k| (k.clone(), theirs[&k].clone())));
            std::fs::write(app.join(&file), serde_json::to_string(&ours).unwrap()).unwrap();
        }
        // the kit's own answers, all of them fine
        let seen = |dir: &Path| -> BTreeMap<String, Value> { serde_json::from_str(&here(std::fs::read_to_string(dir.join("texcheck-seen.json")).unwrap())).unwrap() };
        let (theirs, ours) = (seen(&var("SCAN_TEXTURES")), seen(&app.join("previews")));
        let fine = ours.iter().filter(|(k, v)| theirs.get(*k) == Some(v) && v["bad"] == false).count();
        eprintln!("textures: {fine} of {} mods the same as the kit, {} by the kit only", ours.len(), theirs.keys().filter(|k| !ours.contains_key(*k)).count());
        if fine != ours.len() || fine < 352 || theirs.len() != fine + 1 {
            wrong.push("the textures' answers".into());
        }
        let (mut listed, mut unlisted) = (0, 0);
        for e in std::fs::read_dir(truth.join("stores/mod-class-listings")).unwrap().flatten().filter(|e| e.path().is_file()) {
            let saved = read(&e.path());
            let utoc = PathBuf::from(saved[0]["files"][0][0].as_str().unwrap());
            let mut theirs: crate::xtra_uat_cli::Listing = serde_json::from_value(saved[1].clone()).unwrap();
            match crate::xtra_uat_cli::listing_saved(&utoc, utoc.ancestors().find(|p| p.ends_with("Paks")).unwrap()) {
                Some(mut ours) => {
                    ours.sort();
                    theirs.sort();
                    listed += 1;
                    if ours != theirs {
                        wrong.push(format!("listing of {}", utoc.display()));
                    }
                }
                None => unlisted += 1,
            }
        }
        eprintln!("{listed} listings the same, {unlisted} by the scan only");

        let checked = std::time::Instant::now();
        let answer = serde_json::to_value(crate::xtra_broken::broken_mods(None, Some(true), None, mods.clone(), state.clone()).await.unwrap()).unwrap();
        let first = checked.elapsed();
        crate::xtra_broken::broken_mods(None, Some(true), None, mods.clone(), state.clone()).await.unwrap();
        eprintln!("the verdict pass: {:.1}s, again {:.1}s", first.as_secs_f32(), checked.elapsed().saturating_sub(first).as_secs_f32());
        let by_path = |v: &Value| -> BTreeMap<String, Value> { v.as_array().unwrap().iter().map(|v| (v["path"].as_str().unwrap().to_string(), v.clone())).collect() };
        let (ours, theirs) = (by_path(&answer["verdicts"]), by_path(&shown["broken"]));
        let stale = |v: &Value| v["reason"].as_str().unwrap().contains("use a game class the game no longer has") || v["reason"].as_str().unwrap().contains("uses a game class the game no longer has");
        // turned off, at the next start: nothing it saved is left, findings included
        start_in(&app, false);
        assert!(!store().exists());
        let mut after = saved(&app);
        assert_eq!(after.remove(&app.join("previews/texcheck-seen.json")).as_deref(), Some(&b"{}"[..]), "no texture answer");
        for (file, bytes) in &after {
            let all: BTreeMap<String, Value> = serde_json::from_slice(bytes).unwrap();
            let kept: Vec<_> = all.iter().filter(|(k, v)| before.mods.contains_key(k.split('|').next().unwrap()) && v["build"] != "").collect();
            assert!(kept.is_empty(), "{} still has {}", file.display(), kept.len());
        }
        assert_eq!(after.len(), STORES.len(), "no listing");

        let (mut same, mut gone, mut others, mut older) = (0, Vec::new(), Vec::new(), Vec::new());
        for path in ours.keys().chain(theirs.keys()).collect::<BTreeSet<_>>() {
            let name = path.rsplit('\\').next().unwrap();
            match (ours.get(path), theirs.get(path)) {
                (Some(a), Some(b)) if a == b => same += 1,
                (Some(a), None) if a["reason"] == crate::xtra_layout::OLDER_GAME && a["offOnly"] == true && crate::xtra_scan_checks::tests::of_an_older_game(name) => older.push(name),
                (None, Some(b)) if stale(b) => gone.push(name),
                (Some(a), Some(b)) if stale(b) && !stale(a) => others.push(format!("{name}: {} {}", a["kind"], a["reason"])),
                (a, b) => wrong.push(format!("{name}: {a:?} here, {b:?} by the scan")),
            }
        }
        eprintln!("{same} verdicts the same of {}, {} without a badge for a class the game still has:", theirs.len(), gone.len());
        gone.iter().for_each(|g| eprintln!("  {g}"));
        eprintln!("{} with a new warning, of an older game build: {older:#?}", older.len());
        eprintln!("{} with the finding that badge hid:", others.len());
        others.iter().for_each(|g| eprintln!("  {g}"));
        wrong.iter().take(60).for_each(|w| eprintln!("MISMATCH {w}"));
        assert!(wrong.is_empty(), "{} mismatches", wrong.len());
        assert_eq!((listed, same, gone.len(), others.len(), older.len()), (343, 86, 19, 9, 14));
    }
}
