//! repakxtra: built-ins are made from the game's data tables in ~mods/.repakxtra-builtin, which the library skips
//! a build is stale when the game containers change (build_key); off moves the .pak to .bak_repak, on restores it if it fits this build

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::State;

use crate::vfx_updater::file_ops::get_uasset_tool_path;
use crate::vfx_updater::progress::NoOpProgressSink;
use crate::vfx_updater::uasset_tool::{convert_json_to_uassets, convert_uassets_to_json, ensure_vfx_uat_session, extract_vanilla_assets, pack_to_iostore};
use crate::AppState;

pub(crate) const FOLDER: &str = ".repakxtra-builtin";
const SKIN: &str = "Marvel/Content/Marvel/Data/DataTable/MarvelHeroSkinTable";
const LOGO: &str = "Marvel/Content/Marvel/Data/DataTable/UI/Login/MarvelLogoVideoTable";
const LOGO_FLAGS: [&str; 4] = ["bUsedInCn", "bUsedInHkMoTw", "bUsedInJpKr", "bUsedInEnRegion"];
/// the warning moves on once its 4.75 s progress bar fills; the skip hides its root and shortens the bar to a tick
const WARN: &str = "Marvel/Content/Marvel/UI/Blueprints/Login/WBP_Login_Panel_Warn";
pub const SKIP_INTRO: &str = "skip-intro-movies";
#[path = "xtra_builtins_native.rs"]
pub(crate) mod native;

const IDS: [&str; 5] = [SKIP_INTRO, crate::xtra_attack_defend::ID, crate::xtra_mvp::ID, crate::xtra_stretch_hud::ID, crate::xtra_stretch_view::ID];

/// One build at a time: they share the work folder root and UAssetTool.
static BUILDING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
/// repakxtra: which one is building, so switching another one off or on never waits for it
static IN_FLIGHT: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
/// Every move of a built-in's files in the game folder, held only for the moves themselves.
static INSTALL: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Waits for a build of `id` in flight, if any (another built-in's build does not hold it up).
async fn wait_for_build(id: &str) {
    if IN_FLIGHT.lock().unwrap_or_else(|e| e.into_inner()).as_deref() == Some(id) {
        drop(BUILDING.lock().await);
    }
}

/// builds that failed this run (`failed_key` and why) are left alone by automatic checks until the game build or app run changes; the switch still retries
static FAILED: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());

/// Why `id` is not made again by itself in this run.
fn failed(id: &str, dir: &Path, build: &str) -> Option<String> {
    let mut all = FAILED.lock().unwrap_or_else(|e| e.into_inner()).clone();
    all.retain(|(k, _)| k.starts_with(&format!("{id}|")));
    if all.is_empty() { return None; }
    let key = failed_key(id, build, no_warning(id, dir));
    all.into_iter().find(|(k, _)| *k == key).map(|(_, why)| why)
}

/// The switch tries again.
fn try_again(id: &str) {
    FAILED.lock().unwrap_or_else(|e| e.into_inner()).retain(|(k, _)| !k.starts_with(&format!("{id}|")));
}

/// What a build came to. One that failed, or that could not be put on record, would otherwise start over each time its own files move; one the game kept out (`waits`) goes in once the game closes.
fn ended(key: String, waits: bool, result: Result<(), String>, saved: Result<(), String>) -> Result<(), String> {
    let end = saved.map_err(|e| format!("The built-in mods' settings could not be saved ({e})")).and(result);
    let mut all = FAILED.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|(k, _)| *k != key);
    if let (Err(why), false) = (&end, waits) { all.push((key, why.clone())); }
    end
}

/// Whether `id` in this mods folder is made without the warning screen: Project Galacta brings its own and turns every mod off when another mod holds one.
fn no_warning(id: &str, dir: &Path) -> bool {
    id == SKIP_INTRO && dir.parent().is_some_and(crate::xtra_setup::galacta_checks_mods)
}

/// Whether a container has the warning screen. One that cannot be listed may.
fn holds_warning(utoc: &Path) -> bool {
    let name = WARN.rsplit('/').next().unwrap_or(WARN).to_ascii_lowercase();
    crate::utoc_utils::list_raw(utoc).map_or(true, |files| files.iter().any(|f| f.to_ascii_lowercase().contains(&name)))
}

/// Whether its files, on or set aside, would make Project Galacta turn every mod off.
fn refused(id: &str, dir: &Path) -> bool {
    id == SKIP_INTRO && sets(dir, id).iter().any(|[_, utoc, ..]| utoc.is_file() && holds_warning(utoc)) && no_warning(id, dir)
}

/// A finished build (`bare`: made without the warning screen) still goes with the Project Galacta that is on now.
fn goes_in(id: &str, dir: &Path, bare: bool, utoc: &Path) -> Result<(), String> {
    if !no_warning(id, dir) { return Ok(()); }
    if !bare { return Err("Project Galacta was turned on during the build. Check again to rebuild it to go with it".into()); }
    if holds_warning(utoc) { return Err("The new build still holds the warning screen Project Galacta refuses, so it was not put in".into()); }
    Ok(())
}

/// What the finished build that waits for the game to close says of itself, when it is made for these options and still goes in.
fn kept(id: &str, dir: &Path, pending: &Path, bare: bool, made_for: &str) -> Option<String> {
    (std::fs::read_to_string(pending.join("made-for")).ok()? == made_for).then_some(())?;
    goes_in(id, dir, bare, &pending.join(format!("{}.utoc", stem(id)))).ok()?;
    std::fs::read_to_string(pending.join("summary")).ok()
}

/// Empties a work folder. A file left in it could end up in the next build.
fn empty(dir: &Path) -> Result<(), String> {
    match std::fs::remove_dir_all(dir) {
        Err(e) if dir.exists() => return Err(format!("An earlier build's temporary files are still in use ({e}). Close any program using them, or restart {}, then try again", crate::xtra_edition::APP_NAME)),
        _ => {}
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())
}

/// What a build of `id` is made from: the game build and whether it goes without the warning screen (a kept build and a failed try are keyed on it).
fn made_for(id: &str, build: &str, no_warning: bool) -> String {
    // repakxtra: keyed on the recipe and saved USMAP too, so an older one is rebuilt, and a failure retries with a new USMAP
    let usmap = crate::vfx_updater::commands::saved_usmap_path().map(|u| Path::new(&u).file_name().unwrap_or_default().to_string_lossy().to_string()).unwrap_or_default();
    format!("{build}|r{}|{usmap}{}", recipe(id), if no_warning { "|no warning" } else { "" })
}

/// repakxtra: the files a build left out for want of a newer USMAP (its file name and count), saved with the build only once it is in the game
static WAITED: std::sync::Mutex<Vec<(String, Option<String>, usize)>> = std::sync::Mutex::new(Vec::new());

fn take_waited(id: &str) -> (Option<String>, usize) {
    let mut w = WAITED.lock().unwrap_or_else(|e| e.into_inner());
    let found = w.iter().position(|(i, ..)| i == id).map(|n| w.remove(n));
    found.map(|(_, u, n)| (u, n)).unwrap_or((None, 0))
}

/// The setting is in it: a build refused without UAssetTool is tried again once UAssetTool may help.
fn failed_key(id: &str, build: &str, no_warning: bool) -> String {
    format!("{id}|{}|{}", crate::xtra_switches::fallback(), made_for(id, build, no_warning))
}

/// Clears IN_FLIGHT when a build ends, whichever way.
struct Flight;
impl Drop for Flight {
    fn drop(&mut self) {
        *IN_FLIGHT.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

#[derive(Serialize, Deserialize, Default, Clone, Debug)]
struct Saved {
    #[serde(default)]
    on: bool,
    /// The game build the files on disk were made from
    #[serde(default)]
    built_for: Option<String>,
    /// Last installed build when the old files had to be removed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_built_for: Option<String>,
    #[serde(default)]
    built_at: Option<u64>,
    // Timings from the previous build pipeline cannot describe the current one.
    #[serde(default, rename = "build_seconds_v2")]
    build_seconds: Option<u64>,
    /// What the last build changed, for the card
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    error: Option<String>,
    /// repakxtra: the last build left out files a patch newer than this USMAP rewrote: a newer saved USMAP makes it stale
    #[serde(default)]
    waited_usmap: Option<String>,
    /// How many of its game files that build left out (waited_usmap)
    #[serde(default)]
    waiting_files: usize,
    /// repakxtra: the recipe its files were made with (`recipe`): an app update that changes how one is built rebuilds it
    #[serde(default)]
    built_recipe: u32,
    /// What its last build put in each mods folder (`folder_key`). The fields above are the newest build's, wherever it went.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    folders: std::collections::BTreeMap<String, Installed>,
    /// Its files go without the warning screen for a Project Galacta that is gone: they still run, and are made again (`here`)
    #[serde(skip)]
    warns_again: bool,
    /// Anything else saved here (another edition shares this file): kept as it is when the state is saved again
    #[serde(flatten)]
    other: serde_json::Map<String, Value>,
}

/// All default: its files were seen in the folder, but not which build they are.
#[derive(Serialize, Deserialize, Default, Clone, Debug)]
#[serde(default)]
struct Installed {
    built_for: Option<String>,
    built_recipe: u32,
    waited_usmap: Option<String>,
    waiting_files: usize,
    /// .pak, .utoc, and .ucas
    sizes: [u64; 3],
    /// Made without the warning screen
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    bare: bool,
    /// Anything else another edition saved about its build
    #[serde(flatten)]
    other: serde_json::Map<String, Value>,
}

/// The mods folder that holds `dir`, spelled one way: uninstall.ps1 reads these, and Windows PowerShell refuses keys that differ only in case.
fn folder_key(dir: &Path) -> String {
    dir.parent().unwrap_or(dir).to_string_lossy().replace('/', "\\").to_ascii_lowercase()
}

/// The sizes of its set, the .pak also while it is parked. 0 is a missing file.
fn sizes(dir: &Path, id: &str) -> [u64; 3] {
    let size = |p: &Path| std::fs::metadata(p).map_or(0, |m| m.len());
    let [pak, utoc, ucas] = files_of(dir, id);
    [if pak.is_file() { size(&pak) } else { size(&parked(dir, id)) }, size(&utoc), size(&ucas)]
}

/// The state with the build of the files in `dir`: none when this folder has no record, a file is not the size that build made, or they are `refused`.
fn here(id: &str, s: &Saved, dir: &Path) -> Saved {
    let files = s.folders.get(&folder_key(dir)).filter(|f| f.sizes == sizes(dir, id) && !refused(id, dir)).cloned().unwrap_or_default();
    Saved {
        last_built_for: s.built_for.clone().or_else(|| s.last_built_for.clone()),
        built_for: files.built_for,
        built_recipe: files.built_recipe,
        waited_usmap: files.waited_usmap,
        waiting_files: files.waiting_files,
        warns_again: files.bare && !no_warning(id, dir),
        ..s.clone()
    }
}

/// Puts a folder on record for the uninstaller when files of an unknown build are in it.
fn seen(s: &mut Saved, dir: &Path) {
    s.folders.entry(folder_key(dir)).or_default();
}

/// bumped when an app update changes what a built-in makes, so it rebuilds once after the update and the others do not
fn recipe(id: &str) -> u32 {
    match id {
        // 3: the warning widget hidden as well as shortened. 4: its texts, images, and bar blacked out and collapsed too
        SKIP_INTRO => 4,
        // 1: the hidden overlays carry the whole data of the game's own hidden material. 2: no white flash where the still was
        crate::xtra_mvp::ID => 2,
        // 1: every step of a goal and its announcement, not only the main goal
        crate::xtra_attack_defend::ID => 1,
        _ => 0,
    }
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// The build left files out for want of a newer USMAP, and one has been saved since.
fn usmap_moved(s: &Saved) -> bool {
    let saved = crate::vfx_updater::commands::saved_usmap_path().map(|u| Path::new(&u).file_name().unwrap_or_default().to_string_lossy().to_string());
    s.waited_usmap.as_ref().is_some_and(|w| saved.as_deref() != Some(w.as_str()))
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct BuiltinView {
    id: String,
    on: bool,
    /// On, built, and made from the installed game build
    current: bool,
    ready: bool,
    game_changed: bool,
    build_seconds: Option<u64>,
    /// Files made for the installed game build are in the game
    active: bool,
    built_at: Option<u64>,
    summary: Option<String>,
    error: Option<String>,
    /// Its main file (.pak), where the Library lists it, and the size of its files
    path: String,
    size: u64,
    /// Its last build for these options failed in this run: the automatic checks do not try it again (FAILED)
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    gave_up: bool,
    /// repakxtra: in the game but partly built, these many game files left out until the game's new USMAP is out
    #[serde(skip_serializing_if = "is_zero")]
    partial: usize,
    /// Off, but its .pak is still in this mods folder (`left_on`)
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    left_on: bool,
}

fn store_path() -> PathBuf {
    crate::app_dir().join("repakxtra-builtins.json")
}

fn load() -> HashMap<String, Saved> {
    let last = || LAST.lock().unwrap_or_else(|e| e.into_inner());
    match read_state(&store_path()) {
        Ok(all) => { *last() = Some(all.clone()); all }
        Err(e) => { log::warn!("[builtins] {e}"); last().clone().unwrap_or_default() }
    }
}

/// The state as last read, for load() while another program holds the file.
static LAST: Mutex<Option<HashMap<String, Saved>>> = Mutex::new(None);
/// The saved state was damaged and set aside: the built-ins found in the game are turned back on at the next list.
static DAMAGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static NOTICE: Mutex<Option<&str>> = Mutex::new(None);

/// What the app says once after the saved state was damaged.
#[tauri::command]
pub fn xtra_builtins_notice() -> Option<&'static str> {
    NOTICE.lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// Only a missing file is no state: one that stays locked is an error, and a damaged one is set aside first.
fn read_state(p: &Path) -> Result<HashMap<String, Saved>, String> {
    static ASIDE: Mutex<()> = Mutex::new(());
    let read = || match std::fs::read(p) {
        Ok(b) => Ok(Some(b)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("The built-in mods' saved settings could not be read. Another program may have the file open. Try again ({e})")),
    };
    let name = p.file_name().unwrap_or_default().to_string_lossy();
    let aside = |n: u32| p.with_file_name(if n == 1 { format!("{name}.damaged") } else { format!("{name}.damaged-{n}") });
    let parse = |b: Option<Vec<u8>>| b.map_or(Ok(HashMap::new()), |b| serde_json::from_slice(&b));
    let now = read()?;
    // set aside in an earlier start that could not look in the game
    if now.is_none() && aside(1).exists() { DAMAGED.store(true, std::sync::atomic::Ordering::SeqCst); }
    if let Ok(all) = parse(now) { return Ok(all); }
    let _held = ASIDE.lock().unwrap_or_else(|e| e.into_inner());
    if let Ok(all) = parse(read()?) { return Ok(all); } // another reader set it aside
    let free = (1..).map(aside).find(|to| !to.exists()).unwrap();
    crate::xtra_bundle::move_new(p, &free).map_err(|e| format!("The built-in mods' saved settings are damaged and could not be set aside: {e}"))?;
    log::warn!("[builtins] the saved settings were damaged and are kept as {}", free.display());
    DAMAGED.store(true, std::sync::atomic::Ordering::SeqCst);
    *NOTICE.lock().unwrap_or_else(|e| e.into_inner()) = Some("Their saved settings were damaged. The ones found in the game stay on. Check their switches. The damaged file was kept.");
    Ok(HashMap::new())
}

/// After a damaged state: a built-in whose .pak is in the game is on, and the next check rebuilds it. Waits while the game's folder is away or cannot be looked in.
fn turn_back_on(store: &Path, dir: &Path, paks: &Path) {
    if !paks.is_dir() { return; }
    let there: Result<Vec<_>, _> = IDS.iter().map(|id| files_of(dir, id)[0].try_exists().map(|on| (id, on))).collect();
    let done = there.map_err(|e| e.to_string()).and_then(|there| update_in(store, |all| for (id, _) in there.iter().filter(|(_, on)| *on) {
        all.entry(id.to_string()).or_insert_with(|| Saved { on: true, ..Default::default() });
    }));
    match done {
        Ok(()) => DAMAGED.store(false, std::sync::atomic::Ordering::SeqCst),
        Err(e) => log::warn!("[builtins] could not turn the built-ins in the game back on: {e}"),
    }
}

/// another app's built-ins here show as ordinary mods in the Library, under the name and place that app looks for
pub(crate) fn in_folder(path: &Path) -> bool {
    path.parent().and_then(Path::file_name).is_some_and(|n| n == FOLDER)
}

/// A file of this app's own built-ins (its built-in rows), not another app's in the same folder.
pub(crate) fn is_own(path: &Path) -> bool {
    in_folder(path) && path.file_name().and_then(|n| n.to_str()).is_some_and(|n| IDS.iter().any(|id| stems(id).iter().any(|s| n.starts_with(&format!("{s}.")))))
}

/// Refuses a rename, move or replacement of a file in the built-ins folder: the app that made it would build it again.
pub(crate) fn fixed_place(path: &Path) -> Result<(), String> {
    if in_folder(path) {
        return Err("This mod keeps the name and folder the app that made it looks for. Turn it on or off, or delete it.".into());
    }
    Ok(())
}

/// another app's built-in for an older game build is left alone (an old table edit can crash the game); returns the Library's warning text, or None
pub(crate) fn outdated_elsewhere(path: &Path, paks: &Path) -> Option<String> {
    if !in_folder(path) || is_own(path) {
        return None;
    }
    let id = path.file_stem()?.to_str()?.strip_prefix("repakxtra-")?.split('_').next()?.to_string();
    let mut all = load();
    // without a record of this folder its last build is all there is to go by
    if let Some(s) = all.get_mut(&id) {
        if let Some(f) = s.folders.get(&folder_key(path.parent()?)) { s.built_for = f.built_for.clone(); }
    }
    stale_reason(all.get(&id), &game_build(paks))
}

fn stale_reason(saved: Option<&Saved>, build: &str) -> Option<String> {
    (saved.and_then(|s| s.built_for.as_deref()) != Some(build)).then(|| {
        format!("Made for an older game version, and {} does not rebuild it. It can crash the game. Turn it off until the app that made it builds it again.", crate::xtra_edition::APP_NAME)
    })
}

/// Another app's built-in as the Library names it: "repakxtra-some-thing_9999999_P.pak" is "Some Thing".
pub(crate) fn shown_name(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_str()?;
    let id = stem.strip_prefix("repakxtra-")?.split('_').next()?;
    let word = |w: &str| { let mut c = w.chars(); c.next().map(|f| f.to_uppercase().chain(c).collect::<String>()) };
    Some(id.split('-').filter_map(word).collect::<Vec<_>>().join(" "))
}

/// Held for every read-change-save of the state, never across a build: two commands never write over each other.
static STATE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Nothing is saved while a damaged state waits for the game's drive: a new file would end the wait, and what is on in the game would be lost.
fn settled(p: &Path) -> Result<(), String> {
    read_state(p)?;
    if DAMAGED.load(std::sync::atomic::Ordering::SeqCst) {
        return Err("The built-in mods' saved settings were damaged, and the game's folder cannot be read now. If it is on another drive, connect it, then try again.".into());
    }
    Ok(())
}

/// Reads the state, changes it and saves it, as one step.
fn update<R>(f: impl FnOnce(&mut HashMap<String, Saved>) -> R) -> Result<R, String> {
    settled(&store_path())?;
    let mut now = None;
    let r = update_in(&store_path(), |all| { let r = f(all); now = Some(all.clone()); r })?;
    *LAST.lock().unwrap_or_else(|e| e.into_inner()) = now;
    Ok(r)
}

fn update_in<R>(p: &Path, f: impl FnOnce(&mut HashMap<String, Saved>) -> R) -> Result<R, String> {
    let _held = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let mut all = read_state(p)?;
    let r = f(&mut all);
    compat(&mut all);
    save(p, &all)?;
    Ok(r)
}

/// the other edition's older builds need these two lists on every entry, so they are written empty
fn compat(all: &mut HashMap<String, Saved>) {
    for s in all.values_mut() {
        for k in ["excluded", "heroes"] {
            s.other.entry(k).or_insert_with(|| Value::Array(Vec::new()));
        }
    }
}

fn save(p: &Path, all: &HashMap<String, Saved>) -> Result<(), String> {
    let text = serde_json::to_string_pretty(all).map_err(|e| e.to_string())?;
    crate::xtra_datadir::write_atomic(p, &text).map_err(|e| e.to_string())
}

fn stem(id: &str) -> String {
    // these load after the game's patches and before mods, so an installed mod of the same MVP or hero wins
    let rank = if id == crate::xtra_mvp::ID || id == crate::xtra_stretch_view::ID { "9999998" } else { "9999999" };
    format!("repakxtra-{id}_{rank}_P")
}

fn paks_dir(mods: &Path) -> Option<PathBuf> {
    mods.ancestors().find(|p| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("Paks"))).map(Path::to_path_buf)
}

/// The top mods folder (~mods): built-ins sit in its .repakxtra-builtin folder whatever subfolder the library shows.
fn mods_root(game_path: &Path) -> PathBuf {
    game_path.ancestors().find(|p| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("~mods"))).unwrap_or(game_path).to_path_buf()
}

fn game_build(paks: &Path) -> String {
    crate::xtra_broken::build_key(&crate::xtra_broken::game_containers(paks))
}

/// Its own name, then the ranks another app sharing this folder may have installed it under.
fn stems(id: &str) -> [String; 3] {
    let own = stem(id);
    let near = if own.ends_with("_9999998_P") { "9999999" } else { "9999998" };
    [own, format!("repakxtra-{id}_{near}_P"), format!("repakxtra-{id}_0000001_P")]
}

/// .pak, .utoc, .ucas, and the set-aside .pak of each name.
fn sets(dir: &Path, id: &str) -> [[PathBuf; 4]; 3] {
    stems(id).map(|s| ["pak", "utoc", "ucas", "bak_repak"].map(|e| dir.join(format!("{s}.{e}"))))
}

/// The .paks the game loads.
fn active(dir: &Path, id: &str) -> Vec<PathBuf> {
    sets(dir, id).into_iter().map(|[pak, ..]| pak).filter(|p| p.is_file()).collect()
}

/// The set the game loads, else the one set aside, else where its own goes.
fn files_of(dir: &Path, id: &str) -> [PathBuf; 3] {
    let all = sets(dir, id);
    let [pak, utoc, ucas, _] = all.iter().find(|s| s[0].is_file()).or_else(|| all.iter().find(|s| s.iter().any(|f| f.is_file()))).unwrap_or(&all[0]);
    [pak, utoc, ucas].map(PathBuf::clone)
}

/// Its .pak while it is off: set aside the way any mod is turned off, its .utoc and .ucas stay.
fn parked(dir: &Path, id: &str) -> PathBuf {
    files_of(dir, id)[0].with_extension("bak_repak")
}

/// fits when made for this game build at this recipe or newer, so two editions sharing the folder do not rebuild on each switch
fn fits(id: &str, s: &Saved, build: &str) -> bool {
    s.built_for.as_deref() == Some(build) && !usmap_moved(s) && s.built_recipe >= recipe(id) && !s.warns_again
}

/// Off: the .pak goes aside, the rest stays, so turning it on again needs no rebuild.
fn park(dir: &Path, id: &str) -> Result<(), String> {
    let paks = active(dir, id);
    if paks.is_empty() { return Ok(()); }
    crate::xtra_lock::change(&paks).map_err(crate::xtra_lock::plain)?;
    paks.iter().try_for_each(|pak| {
        let off = pak.with_extension("bak_repak");
        let _ = std::fs::remove_file(&off);
        std::fs::rename(pak, off).map_err(|e| format!("{}: {e}. Close the game and try again", pak.display()))
    })
}

/// On again: the set-aside .pak goes back when the rest of its set is still there. Whether it still fits is the caller's.
fn unpark(dir: &Path, id: &str) -> Result<(), String> {
    let [pak, utoc, ucas] = files_of(dir, id);
    let off = parked(dir, id);
    if off.exists() && !pak.exists() && utoc.exists() && ucas.exists() {
        crate::xtra_lock::change(&[&pak]).map_err(crate::xtra_lock::plain)?;
        std::fs::rename(&off, &pak).map_err(|e| format!("{}: {e}. Close the game and try again", off.display()))?;
    }
    Ok(())
}

fn view(id: &str, s: &Saved, dir: &Path, build: &str) -> BuiltinView {
    let s = &here(id, s, dir);
    let [pak, utoc, ucas] = files_of(dir, id);
    let companions = utoc.is_file() && ucas.is_file();
    let present = companions && pak.is_file();
    let compatible = fits(id, s, build) && active(dir, id).len() < 2;
    let for_build = s.built_for.as_deref() == Some(build);
    let last_build = s.built_for.as_deref().or(s.last_built_for.as_deref());
    let failed = failed(id, dir, build);
    BuiltinView {
        id: id.to_string(),
        on: s.on,
        current: s.on && compatible && present,
        ready: compatible && companions && (present || parked(dir, id).is_file()),
        game_changed: !build.is_empty() && last_build.is_some_and(|previous| previous != build),
        build_seconds: s.build_seconds,
        active: s.on && for_build && present,
        built_at: s.built_at,
        summary: s.summary.clone(),
        error: failed.clone().or_else(|| s.error.clone()),
        path: files_of(dir, id)[0].to_string_lossy().to_string(),
        size: files_of(dir, id).iter().filter_map(|f| std::fs::metadata(f).ok()).map(|m| m.len()).sum(),
        gave_up: failed.is_some(),
        partial: if s.on && s.waited_usmap.is_some() { s.waiting_files.max(1) } else { 0 },
        left_on: false,
    }
}

/// Turned off while another install was in use, so its .pak is still in this one. One never switched here is not this app's to park.
fn left_on(saved: Option<&Saved>, dir: &Path, id: &str) -> bool {
    saved.is_some_and(|s| !s.on) && files_of(dir, id)[0].is_file()
}

/// Parks one that is off, unless it was switched on again while this waited.
fn park_off(dir: &Path, id: &str) -> Result<(), String> {
    let _gate = crate::xtra_mutation::edit()?;
    let _moving = INSTALL.lock().unwrap_or_else(|e| e.into_inner());
    if read_state(&store_path())?.get(id).is_some_and(|s| s.on) { return Ok(()); }
    park(dir, id)
}

fn dirs_of(state: &Arc<Mutex<AppState>>) -> Result<(PathBuf, PathBuf), String> {
    let game_path = state.lock().unwrap().game_path.clone();
    let paks = paks_dir(&game_path).ok_or("Set the game's mods folder in Settings first")?;
    Ok((mods_root(&game_path).join(FOLDER), paks))
}

/// load(), with the ones found in the game turned back on first after a damaged state.
fn load_for(dir: &Path, paks: &Path) -> HashMap<String, Saved> {
    let all = load();
    if !DAMAGED.load(std::sync::atomic::Ordering::SeqCst) { return all; }
    turn_back_on(&store_path(), dir, paks);
    load()
}

fn views(state: &Arc<Mutex<AppState>>) -> Vec<BuiltinView> {
    let (all, dir, build) = match dirs_of(state) {
        Ok((dir, paks)) => (load_for(&dir, &paks), dir, game_build(&paks)),
        Err(_) => (load(), PathBuf::new(), String::new()),
    };
    IDS.iter().map(|id| BuiltinView { left_on: left_on(all.get(*id), &dir, id), ..view(id, &all.get(*id).cloned().unwrap_or_default(), &dir, &build) }).collect()
}

// ---- table edits (serde_json ports of the Python scripts) ----

fn rows_mut(d: &mut Value) -> Result<&mut Vec<Value>, String> {
    d["Exports"][0]["Table"]["Data"].as_array_mut().ok_or_else(|| "the table has no rows: its layout changed".to_string())
}

fn edit_logo_table(d: &mut Value) -> Result<usize, String> {
    let mut flipped = 0;
    for row in rows_mut(d)? {
        for p in row["Value"].as_array_mut().into_iter().flatten() {
            if p["Name"].as_str().is_some_and(|n| LOGO_FLAGS.contains(&n)) && p["Value"] == true {
                p["Value"] = Value::Bool(false);
                flipped += 1;
            }
        }
    }
    Ok(flipped)
}

/// the progress bar's frame numbers become 1 or 2 in place, same size; the end comes from the decoded animation
/// a changed CompiledData layout stops the build; header is the .uasset length (export offsets count from it); returns the count changed
fn shorten_warning(doc: &Value, raw: &mut [u8], header: usize) -> Result<usize, String> {
    let range = doc["Exports"].as_array().into_iter().flatten()
        .filter(|e| e["ObjectName"] == "Anim_ProgressBar")
        .flat_map(|e| e["Data"].as_array().into_iter().flatten())
        .find(|p| p["Name"] == "PlaybackRange")
        .ok_or("the warning has no Anim_ProgressBar playback range")?;
    let range = &range["Value"][0]["Value"];
    let end = range["UpperBound"]["Value"]["Value"].as_i64().ok_or("the warning's animation has no end")? as i32;
    if range["LowerBound"]["Value"]["Value"].as_i64() != Some(0) || end < 1000 {
        return Err(format!("the warning's animation is not 0 to {end} as expected"));
    }
    let last = end - 1;
    // the frame numbers the decoded file holds: what the raw one must match
    let text = doc.to_string();
    let count = |v: i32| text.matches(&format!("FFrameNumber, UAssetAPI\",\"Value\":{v}}}")).count();
    // where the compiled copy sits in the .uexp
    let compiled: Vec<(usize, usize)> = doc["Exports"].as_array().into_iter().flatten()
        .filter(|e| e["ObjectName"] == "CompiledData" && e["$type"].as_str().is_some_and(|t| t.contains("RawExport")))
        .filter_map(|e| Some(((e["SerialOffset"].as_u64()? as usize).checked_sub(header)?, e["SerialSize"].as_u64()? as usize)))
        .collect();
    let outside = |i: usize| !compiled.iter().any(|&(at, len)| i >= at && i < at + len);
    let in_raw = |v: i32| raw.windows(4).enumerate().filter(|(i, w)| *w == v.to_le_bytes() && outside(*i)).count();
    let (want_last, want_end) = (count(last), count(end));
    if want_last == 0 || in_raw(last) != want_last || in_raw(end) != want_end {
        return Err(format!("the warning's animation is laid out differently ({} and {} in the file, {want_last} and {want_end} decoded)", in_raw(last), in_raw(end)));
    }
    let mut changed = 0;
    for (from, to) in [(last, 1i32), (end, 2i32)] {
        let mut i = 0;
        while i + 4 <= raw.len() {
            if raw[i..i + 4] == from.to_le_bytes() {
                raw[i..i + 4].copy_from_slice(&to.to_le_bytes());
                changed += 1;
                i += 4;
            } else {
                i += 1;
            }
        }
    }
    Ok(changed)
}

/// The widget classes the warning draws with: each one's text, images, and bar.
const WARN_LEAVES: [&str; 4] = ["MarvelImage", "MarvelTextBlock", "MarvelRichTextBlock", "ProgressBar"];
/// UWidget's Visibility sits this many fields after its Slot in every class (read off MarvelTextBlock, which stores both).
const VISIBILITY_AFTER_SLOT: usize = 21;

/// The property indices an unversioned export stores, in Data's order. None when a zero mask (not handled) is used.
fn stored_indices(e: &Value) -> Option<Vec<usize>> {
    let (mut out, mut pos) = (Vec::new(), 0usize);
    for f in e["OriginalUnversionedHeader"]["Fragments"].as_array()? {
        if f["bHasAnyZeroes"] != false { return None; }
        pos += f["SkipNum"].as_u64()? as usize;
        let n = f["ValueNum"].as_u64()? as usize;
        out.extend(pos..pos + n);
        pos += n;
    }
    Some(out)
}

/// Fragments for a sorted list of stored indices (runs of values, the gap before each at most 127).
fn fragments_for(indices: &[usize]) -> Result<Value, String> {
    let (mut frags, mut prev_end, mut i) = (Vec::new(), 0usize, 0usize);
    while i < indices.len() {
        let start = indices[i];
        let mut end = start;
        while i + 1 < indices.len() && indices[i + 1] == end + 1 { i += 1; end += 1; }
        let skip = start - prev_end;
        if skip > 127 || end - start + 1 > 127 { return Err("the warning layout has a gap too wide to rebuild".into()); }
        frags.push(serde_json::json!({ "$type": "UAssetAPI.Unversioned.FFragment, UAssetAPI", "SkipNum": skip, "ValueNum": end - start + 1,
            "bIsLast": false, "FirstNum": start, "bHasAnyZeroes": false, "LastNum": end }));
        prev_end = end + 1;
        i += 1;
    }
    frags.last_mut().ok_or("the warning widget has no fields")?["bIsLast"] = Value::Bool(true);
    Ok(Value::Array(frags))
}

/// Puts `prop` at field `at` of an unversioned export: replaces the one stored there, or inserts it in order.
fn put_field(e: &mut Value, at: usize, prop: Value) -> Result<(), String> {
    let mut idx = stored_indices(e).ok_or("the warning widget layout is not one this build can edit")?;
    let data = e["Data"].as_array_mut().ok_or("the warning widget is not editable")?;
    if idx.len() != data.len() { return Err("the warning widget fields do not match its layout".into()); }
    match idx.binary_search(&at) {
        Ok(k) => data[k] = prop,
        Err(k) => { idx.insert(k, at); data.insert(k, prop); }
    }
    e["OriginalUnversionedHeader"]["Fragments"] = fragments_for(&idx)?;
    Ok(())
}

/// Every color in a value black, its alpha kept.
fn black(v: &mut Value) {
    match v {
        Value::Object(m) => {
            if m.get("$type").and_then(Value::as_str).is_some_and(|t| t.contains("FLinearColor")) {
                for c in ["R", "G", "B"] { m.insert(c.into(), serde_json::json!(0.0)); }
            }
            m.values_mut().for_each(black);
        }
        Value::Array(a) => a.iter_mut().for_each(black),
        _ => {}
    }
}

/// fallback if the game shows the warning anyway: everything is black and collapsed, so the screen stays black
fn blacken_warning(doc: &mut Value) -> Result<Vec<usize>, String> {
    let imports = doc["Imports"].as_array().cloned().unwrap_or_default();
    let class = |e: &Value| e["ClassIndex"].as_i64().filter(|&c| c < 0).and_then(|c| imports.get((-c - 1) as usize)).and_then(|i| i["ObjectName"].as_str()).unwrap_or("").to_string();
    let exports = doc["Exports"].as_array_mut().ok_or("the warning has no exports")?;
    let field = |e: &Value, name: &str| -> Option<(usize, Value)> {
        let idx = stored_indices(e)?;
        e["Data"].as_array()?.iter().position(|p| p["Name"] == name).map(|k| (idx[k], e["Data"][k].clone()))
    };
    // a stored Collapsed Visibility to copy, and each class's ColorAndOpacity field (from a widget that stores one)
    let collapsed = exports.iter().filter_map(|e| field(e, "Visibility")).map(|(_, p)| p).find(|p| p["Value"] == "Collapsed")
        .ok_or("the warning has no collapsed widget to copy")?;
    let color_of = |cls: &str, exports: &[Value]| exports.iter().filter(|e| class(e) == cls).find_map(|e| field(e, "ColorAndOpacity"));
    // UAssetAPI writes a zero as 0.0 or "+0"
    let zero = |v: &Value| v.as_f64().or_else(|| v.as_str()?.parse::<f64>().ok()) == Some(0.0);
    let backdrop = |e: &Value| class(e) == "MarvelImage" && field(e, "ColorAndOpacity").is_some_and(|(_, p)| {
        let c = &p["Value"][0]["Value"];
        c["$type"].as_str().is_some_and(|t| t.contains("FLinearColor")) && ["R", "G", "B"].iter().all(|k| zero(&c[*k]))
    });
    let mut edited = Vec::new();
    for i in 0..exports.len() {
        let cls = class(&exports[i]);
        if !WARN_LEAVES.contains(&cls.as_str()) || backdrop(&exports[i]) { continue; }
        let (slot, _) = field(&exports[i], "Slot").ok_or("a warning widget has no slot")?;
        if let Some((at, mut p)) = color_of(&cls, exports) {
            if field(&exports[i], "ColorAndOpacity").is_none() {
                black(&mut p);
                put_field(&mut exports[i], at, p)?;
            }
        }
        black(&mut exports[i]["Data"]);
        put_field(&mut exports[i], slot + VISIBILITY_AFTER_SLOT, collapsed.clone())?;
        edited.push(i);
    }
    if edited.is_empty() { return Err("the warning has no widgets to black out".into()); }
    Ok(edited)
}

/// hides the widget tree but keeps its callbacks alive and blackens its widgets; other exports are kept as bytes
fn hide_warning(doc: &mut Value, raw: &[u8], header: usize) -> Result<Vec<usize>, String> {
    use base64::Engine;
    let blackened = blacken_warning(doc)?;
    let exports = doc["Exports"].as_array_mut().ok_or("the warning has no exports")?;
    let root = exports.iter().find(|e| e["ObjectName"] == "WidgetTree")
        .and_then(|e| e["Data"].as_array())
        .and_then(|p| p.iter().find(|p| p["Name"] == "RootWidget"))
        .and_then(|p| p["Value"].as_u64()).and_then(|n| n.checked_sub(1))
        .ok_or("the warning has no local root widget")? as usize;
    if root >= exports.len() { return Err("the warning root widget is out of range".into()); }
    for (i, export) in exports.iter_mut().enumerate() {
        if i == root {
            // shortcut: the widget's shipped schema uses Slots=2 and RenderOpacity=28, so a new layout is refused until the recipe is updated
            if export["OriginalUnversionedHeader"]["Fragments"] != serde_json::json!([{
                "$type": "UAssetAPI.Unversioned.FFragment, UAssetAPI", "SkipNum": 2,
                "ValueNum": 1, "bIsLast": true, "FirstNum": 2, "bHasAnyZeroes": false, "LastNum": 2
            }]) || export["Data"].as_array().is_none_or(|d| d.len() != 1 || d[0]["Name"] != "Slots") {
                return Err("the warning root layout changed".into());
            }
            let data = export["Data"].as_array_mut().ok_or("the warning root is not editable")?;
            data.retain(|p| p["Name"] != "RenderOpacity");
            data.push(serde_json::json!({
                "$type": "UAssetAPI.PropertyTypes.Objects.FloatPropertyData, UAssetAPI",
                "Name": "RenderOpacity", "ArrayIndex": 0, "IsZero": false,
                "PropertyTagFlags": "None", "PropertyTagExtensions": "NoExtension", "Value": 0.0
            }));
            export["OriginalUnversionedHeader"]["Fragments"][0]["bIsLast"] = Value::Bool(false);
            export["OriginalUnversionedHeader"]["Fragments"].as_array_mut().unwrap().push(serde_json::json!({
                "$type": "UAssetAPI.Unversioned.FFragment, UAssetAPI", "SkipNum": 25,
                "ValueNum": 1, "bIsLast": true, "FirstNum": 28, "bHasAnyZeroes": false, "LastNum": 28
            }));
        } else if !blackened.contains(&i) {
            let at = export["SerialOffset"].as_u64().and_then(|n| (n as usize).checked_sub(header)).ok_or("invalid warning export offset")?;
            let len = export["SerialSize"].as_u64().ok_or("invalid warning export size")? as usize;
            let bytes = raw.get(at..at.checked_add(len).ok_or("warning export overflow")?).ok_or("warning export outside file")?;
            export["$type"] = Value::String("UAssetAPI.ExportTypes.RawExport, UAssetAPI".into());
            export["Data"] = Value::String(base64::engine::general_purpose::STANDARD.encode(bytes));
            export["Extras"] = Value::String(String::new());
        }
    }
    Ok(blackened)
}

/// Exactly `flipped` bytes changed, each 01 -> 00, size kept.
fn check_flags(a: &[u8], b: &[u8], flipped: usize) -> Result<(), String> {
    if a.len() != b.len() {
        return Err(format!("size changed {} -> {}", a.len(), b.len()));
    }
    let diff: Vec<_> = a.iter().zip(b).filter(|(x, y)| x != y).collect();
    if diff.len() != flipped || diff.iter().any(|(x, y)| (**x, **y) != (1, 0)) {
        return Err(format!("{} bytes changed for {flipped} flag flips", diff.len()));
    }
    Ok(())
}

/// repakxtra: once the saved USMAP is this game build's, built-ins that waited for it are retried in this run, not only at next start
pub(crate) fn usmap_arrived(paks: &Path) -> bool {
    let here = crate::vfx_updater::commands::saved_usmap_path().is_some_and(|u| Path::new(&u).is_file() && crate::xtra_niagara::usmap_mismatch(&u, paks).is_none());
    if here {
        FAILED.lock().unwrap_or_else(|e| e.into_inner()).retain(|(_, why)| !why.starts_with(WAITING));
    }
    here
}

/// BuiltinMods.tsx retryable reads the "Not active yet." start: no Try again while it waits.
pub(crate) fn mappings_behind() -> String {
    format!("Not active yet. The game updated and {} waits for the support files for it. It checks for them at every start", crate::xtra_edition::APP_NAME)
}

pub(crate) fn read_json(p: &Path) -> Result<Value, String> {
    let t = std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
    let v: Value = serde_json::from_str(t.trim_start_matches('\u{feff}')).map_err(|e| format!("{}: {e}", p.display()))?;
    // UAssetTool keeps an export it cannot decode as raw bytes: the USMAP is older than the installed game
    if v["Exports"][0]["$type"].as_str().is_some_and(|t| t.contains("RawExport")) {
        return Err(mappings_behind());
    }
    Ok(v)
}

pub(crate) fn write_json(p: &Path, v: &Value) -> Result<(), String> {
    std::fs::create_dir_all(p.parent().unwrap()).map_err(|e| e.to_string())?;
    let text = serde_json::to_string(v).map_err(|e| e.to_string())?;
    std::fs::write(p, format!("\u{feff}{text}")).map_err(|e| e.to_string())
}

/// The USMAP the VFX Updater keeps current (rivals-depot), fetched when there is none yet.
async fn usmap() -> Result<String, String> {
    if cfg!(test) {
        if let Ok(p) = std::env::var("REPAKXTRA_USMAP") {
            return Ok(p); // builtins_real with a gapped mappings file while the feed is behind the patch
        }
    }
    let _ = crate::vfx_updater::commands::vfx_check_usmap_update(false).await;
    let path = |s: crate::vfx_updater::models::VfxSettings| s.usmap_path.filter(|p| Path::new(p).exists());
    let settings = || std::fs::read_to_string(store_path().with_file_name("vfx_settings.json")).ok()
        .and_then(|t| serde_json::from_str::<crate::vfx_updater::models::VfxSettings>(&t).ok()).unwrap_or_default();
    if let Some(p) = path(settings()) {
        return Ok(p);
    }
    crate::vfx_updater::commands::vfx_check_usmap_update(true).await?;
    path(settings()).ok_or_else(|| "No game mappings yet: open the Mod Updater once to fetch them".to_string())
}

/// repakxtra: Err when a newer patch rewrote one of the inputs: only the installed build's USMAP reads it right, an older one misreads silently
/// an input the patch left alone builds with the saved USMAP
pub(crate) fn usmap_ready(paks: &Path, usmap: &str, inputs: &[String]) -> Result<(), String> {
    let files: Vec<String> = inputs.iter().map(|p| if p.ends_with(".uasset") { p.clone() } else { format!("{p}.uasset") }).collect();
    let changed = crate::xtra_broken::changed_since_usmap(paks, usmap, &files);
    if changed.as_ref().is_some_and(Vec::is_empty) {
        return Ok(());
    }
    let game = crate::xtra_vfx::game_cl(paks).unwrap_or(0);
    Err(match changed {
        Some(c) => format!("{WAITING} The game update changed {} of the {} game files it is built from, and the mappings for game build {game} are not out yet. It builds as soon as they are", c.len(), files.len()),
        None => format!("{WAITING} The mappings for game build {game} are not out yet. It builds as soon as they are"),
    })
}

/// How every wait for support files starts: the row offers no Try again, the app retries by itself.
const WAITING: &str = "Not active yet.";

/// Extracts, edits, checks and packs one built-in into `out_dir`. Returns the summary.
async fn make(tool: Result<PathBuf, String>, id: &str, no_warning: bool, paks: &Path, work: &Path, out_base: &Path) -> Result<String, String> {
    if !IDS.contains(&id) { return Err(format!("No built-in mod called {id}")); }
    let mut early = None;
    if crate::xtra_native_route::enabled() {
        let usmap = usmap().await?;
        let job = (id.to_string(), paks.to_path_buf(), usmap.clone(), out_base.to_path_buf());
        if let Some(made) = crate::xtra_ko::natively(&format!("The built-in {id}"), move || native::make(&job.0, no_warning, &job.1, &job.2, &job.3)).await? {
            return made;
        }
        early = Some(usmap);
    }
    let tool = tool?;
    let (session, mappings) = tokio::join!(ensure_vfx_uat_session(&tool), async { match early { Some(u) => Ok(u), None => usmap().await } });
    session?;
    let usmap = mappings?;
    let summary = make_with_tool(&tool, &usmap, id, no_warning, paks, work, out_base).await?;
    let (from, toc) = (paks.to_path_buf(), out_base.with_extension("utoc"));
    tauri::async_runtime::spawn_blocking(move || {
        let key = crate::xtra_iostore_read::aes_key();
        let game = crate::xtra_iostore_read::Index::stock(&from, &key)?;
        crate::xtra_container_write::all_load(&crate::xtra_container_write::read(&toc)?, &game, &key)
    }).await.map_err(|e| e.to_string())??;
    Ok(summary)
}

async fn make_with_tool(tool: &Path, usmap: &str, id: &str, no_warning: bool, paks: &Path, work: &Path, out_base: &Path) -> Result<String, String> {
    let s = |p: &Path| p.to_string_lossy().to_string();
    if id == crate::xtra_stretch_hud::ID {
        return crate::xtra_stretch_hud::make(tool, usmap, paks, work, out_base).await;
    }
    if id == crate::xtra_stretch_view::ID {
        return crate::xtra_stretch_view::make(&tool, &usmap, paks, work, out_base).await;
    }
    if id == crate::xtra_attack_defend::ID {
        return crate::xtra_attack_defend::make(tool, usmap, paks, work, out_base).await;
    }
    if id == crate::xtra_mvp::ID {
        return crate::xtra_mvp::make(tool, usmap, paks, work, out_base).await;
    }
    // repakxtra: the game files it reads must be ones no patch newer than the USMAP rewrote
    let inputs = intro_files(no_warning);
    usmap_ready(paks, usmap, &inputs)?;
    let tables: &[&str] = &[LOGO];
    let (legacy, json, edited, rt, staged) = (work.join("legacy"), work.join("json"), work.join("edited"), work.join("rt"), work.join("mod"));
    empty(&staged)?; // all of it is packed
    let sink = NoOpProgressSink;
    extract_vanilla_assets(tool, &s(paks), &s(&legacy), &inputs, &sink).await?;
    convert_uassets_to_json(tool, usmap, &s(&legacy), &s(&json), &sink).await?;

    let (summary, flipped);
    let mut blackened = Vec::new(); // the warning's widgets blacken_warning edited, checked again once rebuilt
    let has_warn = !no_warning && json.join(format!("{WARN}.json")).is_file(); // a game without this screen: the logos still go
    {
        let mut logo = read_json(&json.join(format!("{LOGO}.json")))?;
        flipped = edit_logo_table(&mut logo)?;
        if flipped == 0 {
            return Err(native::NO_LOGO.to_string());
        }
        // Shorten the animation in place, then rebuild only the root widget to hide its contents.
        let warned = has_warn && match read_json(&json.join(format!("{WARN}.json"))) {
            Ok(mut doc) => {
                let mut raw = std::fs::read(legacy.join(format!("{WARN}.uexp"))).map_err(|e| format!("{WARN}.uexp: {e}"))?;
                let header = std::fs::metadata(legacy.join(format!("{WARN}.uasset"))).map_err(|e| e.to_string())?.len() as usize;
                let changed = shorten_warning(&doc, &mut raw, header).map_err(|e| format!("The warning screen could not be skipped: {e}"))?;
                blackened = hide_warning(&mut doc, &raw, header)?;
                write_json(&edited.join(format!("{WARN}.json")), &doc)?;
                changed > 0
            }
            Err(e) => return Err(format!("The warning screen could not be read: {e}")),
        };
        summary = intro_summary(flipped, warned);
        write_json(&edited.join(format!("{LOGO}.json")), &logo)?;
    }

    convert_json_to_uassets(tool, usmap, &s(&edited), &s(&rt), &sink).await?;
    let checked = work.join("checked");
    convert_uassets_to_json(tool, usmap, &s(&rt), &s(&checked), &sink).await?;
    if has_warn {
        let rebuilt = read_json(&checked.join(format!("{WARN}.json")))?;
        let original = read_json(&json.join(format!("{WARN}.json")))?;
        let root = original["Exports"].as_array().into_iter().flatten().find(|e| e["ObjectName"] == "WidgetTree")
            .and_then(|e| e["Data"].as_array()).and_then(|d| d.iter().find(|p| p["Name"] == "RootWidget"))
            .and_then(|p| p["Value"].as_u64()).and_then(|n| n.checked_sub(1)).ok_or("missing warning root")? as usize;
        let data = rebuilt["Exports"][root]["Data"].as_array().ok_or("the hidden warning root did not decode")?;
        if !data.iter().any(|p| p["Name"] == "RenderOpacity" && p["Value"].as_f64().or_else(|| p["Value"].as_str()?.parse::<f64>().ok()) == Some(0.0))
            || data.iter().find(|p| p["Name"] == "Slots") != original["Exports"][root]["Data"].as_array().and_then(|d| d.iter().find(|p| p["Name"] == "Slots")) {
            return Err("the hidden warning did not rebuild correctly".into());
        }
        let collapsed = |i: usize| rebuilt["Exports"][i]["Data"].as_array().is_some_and(|d| d.iter().any(|p| p["Name"] == "Visibility" && p["Value"] == "Collapsed"));
        if let Some(&i) = blackened.iter().find(|&&i| !collapsed(i)) {
            return Err(format!("the warning's {} did not rebuild blacked out", original["Exports"][i]["ObjectName"].as_str().unwrap_or("widget")));
        }
        for ext in ["uasset", "uexp"] {
            let dst = staged.join(format!("{WARN}.{ext}"));
            std::fs::create_dir_all(dst.parent().unwrap()).map_err(|e| e.to_string())?;
            std::fs::copy(rt.join(format!("{WARN}.{ext}")), dst).map_err(|e| format!("warning {ext}: {e}"))?;
        }
    }
    // the game's own header (names, imports, sizes unchanged) with the rebuilt export data, checked byte by byte
    for rel in tables {
        let dst = staged.join(rel);
        std::fs::create_dir_all(dst.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::copy(legacy.join(format!("{rel}.uasset")), dst.with_extension("uasset")).map_err(|e| format!("{rel}.uasset: {e}"))?;
        std::fs::copy(rt.join(format!("{rel}.uexp")), dst.with_extension("uexp")).map_err(|e| format!("{rel}.uexp: {e}"))?;
        let (a, b) = (std::fs::read(legacy.join(format!("{rel}.uexp"))).map_err(|e| e.to_string())?, std::fs::read(dst.with_extension("uexp")).map_err(|e| e.to_string())?);
        let name = rel.rsplit('/').next().unwrap_or(rel);
        check_flags(&a, &b, flipped).map_err(|e| format!("{name} did not rebuild cleanly ({e}), so nothing was installed"))?;
    }
    pack_to_iostore(tool, usmap, &s(&staged), &s(out_base), None, &sink).await?;
    Ok(summary)
}

/// The game files SKIP_INTRO is made from.
fn intro_files(no_warning: bool) -> Vec<String> {
    [LOGO, WARN].iter().take(if no_warning { 1 } else { 2 }).map(ToString::to_string).collect()
}

fn intro_summary(flipped: usize, warned: bool) -> String {
    format!("{flipped} startup logo videos turned off{}", if warned { ", and the photosensitivity warning skipped" } else { "" })
}

/// Builds `id` into the built-in folder, replacing the old files only once the new ones exist.
async fn build(app: &tauri::AppHandle, id: &str, dir: &Path, paks: &Path) -> Result<(), String> {
    let _one = BUILDING.lock().await;
    *IN_FLIGHT.lock().unwrap_or_else(|e| e.into_inner()) = Some(id.to_string());
    let _flight = Flight;
    let build_at_start = game_build(paks);
    // made, failed, or turned off while it waited its turn
    let now = view(id, &load().get(id).cloned().unwrap_or_default(), dir, &build_at_start);
    if !now.on || now.current || now.gave_up {
        return Ok(());
    }
    let work = std::env::temp_dir().join("repak-x").join("xbuiltin").join(id);
    let out_base = work.join("out").join(stem(id));
    // a finished build the game kept out last time (it opened while it built): made for this game and these options
    let pending = std::env::temp_dir().join("repak-x").join("xbuiltin-pending").join(id);
    let bare = no_warning(id, dir);
    let made_for = made_for(id, &build_at_start, bare);
    let failed_key = failed_key(id, &build_at_start, bare);
    let (made, from, elapsed) = match kept(id, dir, &pending, bare, &made_for) {
        Some(summary) => (Ok(summary), pending.join(stem(id)), None),
        None => {
            let start = std::time::Instant::now();
            let result = match empty(&work).and_then(|()| empty(&work.join("out"))) {
                Ok(()) => make(get_uasset_tool_path(app), id, bare, paks, &work, &out_base).await,
                Err(e) => Err(e),
            };
            let elapsed = result.as_ref().ok().map(|_| start.elapsed().as_secs());
            (result, out_base.clone(), elapsed)
        }
    };
    // repakxtra: what this build left out for a newer USMAP, saved below only if it goes in (a kept one keeps its own)
    let waited = if from.starts_with(&pending) { read_waited(&pending) } else { take_waited(id) };
    // repakxtra: a snapshot, restore, cleanup, or encryption running keeps the new build waiting, like an open game
    let gate = crate::xtra_mutation::edit();
    let _moving = INSTALL.lock().unwrap_or_else(|e| e.into_inner());
    // turned off while it built (the switch saves first, then waits for this build): nothing goes into the game
    if !load().get(id).is_some_and(|s| s.on) {
        clean(&work);
        if let Some(seconds) = elapsed {
            if let Err(err) = update(|all| all.entry(id.to_string()).or_default().build_seconds = Some(seconds)) {
                log::warn!("[builtins] {id}: could not save build time: {err}");
            }
        }
        return gate.and_then(|_gate| park(dir, id));
    }
    // the game or Repak X may have opened while it built: checked again before any file moves
    use tauri::Manager;
    let blocked = gate.as_ref().err().cloned().or_else(|| app.try_state::<Arc<Mutex<AppState>>>().map_or(Ok(()), |st| game_guard(st.inner(), &[id])).and_then(|_| crate::xtra_identity::upstream_guard()).err());
    let made = if game_build(paks) != build_at_start {
        Err("The game updated during the build. Check again to rebuild from the new game files".into())
    } else { made.and_then(|made| goes_in(id, dir, bare, &from.with_extension("utoc")).map(|()| made)) };
    let result = match (made, &blocked) {
        (Ok(summary), Some(_)) if gate.is_err() => Err(match keep(&from, &pending, id, &made_for, &summary, &waited) {
            Ok(()) => "A backup, restore, storage cleanup, or encryption was running, so the new build waits. Try again when it is done".to_string(),
            Err(e) => format!("A backup, restore, storage cleanup, or encryption was running, so the new build was not installed ({e}). Try again when it is done"),
        }),
        (Ok(summary), Some(_)) => Err(match keep(&from, &pending, id, &made_for, &summary, &waited) {
            Ok(()) => "Marvel Rivals or Repak X opened, or the game loaded it, while it built, so the new build waits. Close it, then try again to put it in".to_string(),
            Err(e) => format!("Marvel Rivals or Repak X opened, or the game loaded it, while it built, so the new build was not installed ({e}). Close it, then try again"),
        }),
        (Ok(made), None) => place(&from, dir, id).map(|_| made),
        (Err(e), _) => Err(e),
    };
    if result.is_ok() {
        clean(&pending);
    }
    clean(&work);
    // the state as it is now: the other built-in may have changed while this one built
    let saved = update(|all| {
        let s = all.entry(id.to_string()).or_default();
        if let Some(seconds) = elapsed {
            s.build_seconds = Some(seconds);
        }
        match &result {
            Ok(summary) => {
                s.built_for = Some(build_at_start.clone());
                s.last_built_for = None;
                s.built_recipe = recipe(id);
                (s.waited_usmap, s.waiting_files) = waited.clone();
                s.folders.insert(folder_key(dir), Installed { built_for: s.built_for.clone(), built_recipe: s.built_recipe, waited_usmap: waited.0.clone(), waiting_files: waited.1, sizes: sizes(dir, id), bare, ..Default::default() });
                s.built_at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs());
                s.summary = Some(summary.clone());
                s.error = None;
            }
            Err(e) => {
                log::warn!("[builtins] {id}: {e}");
                s.error = Some(e.clone());
                // files made for an older game build come out: an old table on a new patch can crash the game
                if blocked.is_none() && here(id, s, dir).built_for.as_deref() != Some(game_build(paks).as_str()) && remove(dir, id).is_ok() {
                    s.folders.remove(&folder_key(dir));
                    if let Some(previous) = s.built_for.take() {
                        s.last_built_for = Some(previous);
                    }
                }
            }
        }
    });
    ended(failed_key, blocked.is_some(), result.map(|_| ()), saved)
}

/// Keeps a finished build (its .pak, .utoc and .ucas) for the next try, with what it was made for.
fn keep(from: &Path, pending: &Path, id: &str, made_for: &str, summary: &str, waited: &(Option<String>, usize)) -> Result<(), String> {
    if from.starts_with(pending) {
        return Ok(());
    }
    clean(pending);
    std::fs::create_dir_all(pending).map_err(|e| e.to_string())?;
    for ext in ["pak", "utoc", "ucas"] {
        std::fs::copy(from.with_extension(ext), pending.join(format!("{}.{ext}", stem(id)))).map_err(|e| e.to_string())?;
    }
    std::fs::write(pending.join("summary"), summary).map_err(|e| e.to_string())?;
    // repakxtra: the files it left out for a newer USMAP go with it (read_waited)
    std::fs::write(pending.join("waited"), waited.0.as_ref().map(|u| format!("{u}
{}", waited.1)).unwrap_or_default()).map_err(|e| e.to_string())?;
    std::fs::write(pending.join("made-for"), made_for).map_err(|e| e.to_string())
}

/// What a kept build left out for a newer USMAP (keep): that USMAP's file name and how many files.
fn read_waited(pending: &Path) -> (Option<String>, usize) {
    let text = std::fs::read_to_string(pending.join("waited")).unwrap_or_default();
    let mut lines = text.lines();
    match (lines.next().filter(|u| !u.is_empty()), lines.next().and_then(|n| n.parse().ok())) {
        (Some(u), n) => (Some(u.to_string()), n.unwrap_or(1)),
        _ => (None, 0),
    }
}

/// Removes a build's work folder (temp files, minutes of extracted game data), saying so when it cannot.
fn clean(work: &Path) {
    if let Err(e) = std::fs::remove_dir_all(work) {
        if work.exists() {
            log::warn!("[builtins] could not remove {}: {e}", work.display());
        }
    }
}

fn with_ext(p: &Path, x: &str) -> PathBuf {
    PathBuf::from(format!("{}.{x}", p.to_string_lossy()))
}

/// Moves the current files aside (`.old`), all or none: a failure puts back the ones moved. Returns the moved pairs.
fn set_aside(targets: &[PathBuf]) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    let mut moved = Vec::new();
    crate::xtra_lock::change(targets).map_err(crate::xtra_lock::plain)?; // the last thing before the first rename
    for t in targets.iter().filter(|t| t.exists()) {
        let old = with_ext(t, "old");
        let _ = std::fs::remove_file(&old);
        if let Err(e) = std::fs::rename(t, &old) {
            for (a, b) in moved.iter().rev() {
                let _ = std::fs::rename(b, a);
            }
            return Err(format!("{}: {e}. Close the game and try again", t.display()));
        }
        moved.push((t.clone(), old));
    }
    Ok(moved)
}

/// swaps the new files in as one set: copy beside the old, set the old aside, then rename; any failure leaves the old set as it was
fn place(out_base: &Path, dir: &Path, id: &str) -> Result<(), String> {
    let made = ["pak", "utoc", "ucas"].map(|e| out_base.with_extension(e));
    if !made.iter().all(|f| f.exists()) {
        return Err("UAssetTool made no IoStore files".to_string());
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let targets = ["pak", "utoc", "ucas"].map(|e| dir.join(format!("{}.{e}", stem(id))));
    let tmps: Vec<PathBuf> = targets.iter().map(|t| with_ext(t, "tmp")).collect();
    let drop_tmps = || tmps.iter().for_each(|t| { let _ = std::fs::remove_file(t); });
    for (from, tmp) in made.iter().zip(&tmps) {
        if let Err(e) = std::fs::copy(from, tmp) {
            drop_tmps();
            return Err(format!("{}: {e}. Nothing was changed", tmp.display()));
        }
    }
    let moved = set_aside(&sets(dir, id).concat()).inspect_err(|_| drop_tmps())?;
    // the .pak (first in targets) goes in last: the game mounts the set by it
    for (n, i) in [1, 2, 0].into_iter().enumerate() {
        let (tmp, to) = (&tmps[i], &targets[i]);
        if let Err(e) = std::fs::rename(tmp, to) {
            [1, 2, 0][..n].iter().for_each(|&i| { let _ = std::fs::remove_file(&targets[i]); });
            for (a, b) in &moved {
                let _ = std::fs::rename(b, a);
            }
            drop_tmps();
            return Err(format!("{}: {e}. Close the game and try again", to.display()));
        }
    }
    moved.iter().for_each(|(_, old)| { let _ = std::fs::remove_file(old); });
    Ok(())
}

/// Removes the files as one set (set aside first), so a locked file never leaves half of them.
fn remove(dir: &Path, id: &str) -> Result<(), String> {
    for (_, old) in set_aside(&sets(dir, id).concat())? {
        let _ = std::fs::remove_file(old);
    }
    Ok(())
}

#[tauri::command(async)]
pub fn xtra_builtins_list(state: State<'_, Arc<Mutex<AppState>>>) -> Vec<BuiltinView> {
    views(&state)
}

/// built-ins change files the game loads, so they wait while any is locked, as every mod change does
fn game_guard(state: &Arc<Mutex<AppState>>, ids: &[&str]) -> Result<(), String> {
    let Ok((dir, _)) = dirs_of(state) else { return Ok(()) }; // no mods folder: the caller says so
    crate::xtra_lock::change(&ids.iter().flat_map(|id| sets(&dir, id).map(|[pak, ..]| pak)).collect::<Vec<_>>()).map_err(crate::xtra_lock::plain)
}

/// Turns a built-in on or off, building or removing its files to match.
#[tauri::command]
pub async fn xtra_builtins_set(app: tauri::AppHandle, id: String, on: Option<bool>, state: State<'_, Arc<Mutex<AppState>>>) -> Result<Vec<BuiltinView>, String> {
    if !IDS.contains(&id.as_str()) {
        return Err(format!("No built-in mod called {id}"));
    }
    crate::xtra_identity::upstream_guard()?;
    game_guard(state.inner(), &[&id])?;
    let (dir, paks) = dirs_of(&state)?;
    let now_on = update(|all| {
        let s = all.entry(id.clone()).or_default();
        if let Some(on) = on {
            s.on = on;
        }
        s.error = None;
        s.on
    })?;
    try_again(&id);
    if !now_on {
        // after its own build in flight: it sees the saved Off and places nothing, then its files (if any) go
        wait_for_build(&id).await;
        if let Err(e) = park_off(&dir, &id) {
            // still in the game: say it is still on rather than off with its files in place
            update(|all| {
                let s = all.entry(id.clone()).or_default();
                s.on = true;
                s.error = Some(e.clone());
            })?;
            return Err(e);
        }
    } else {
        let build_now = game_build(&paks);
        // back on with the same game build: the set-aside files go back in, no rebuild
        if fits(&id, &here(&id, &load()[&id], &dir), &build_now) {
            wait_for_build(&id).await;
            let _gate = crate::xtra_mutation::edit()?; // repakxtra: never mid snapshot, restore, or cleanup
            let _moving = INSTALL.lock().unwrap_or_else(|e| e.into_inner());
            unpark(&dir, &id)?;
        }
        if !view(&id, &load()[&id], &dir, &build_now).current {
            build(&app, &id, &dir, &paks).await?;
        }
    }
    Ok(views(&state))
}

/// At start and on an install switch: rebuilds built-ins that are on but missing or from an older game build, parks ones another install turned off.
#[tauri::command]
pub async fn xtra_builtins_refresh(app: tauri::AppHandle, state: State<'_, Arc<Mutex<AppState>>>) -> Result<Vec<BuiltinView>, String> {
    let (dir, paks) = dirs_of(&state)?;
    let unrecorded = |id: &str, s: &Saved| !s.folders.contains_key(&folder_key(&dir)) && sizes(&dir, id) != [0; 3];
    if load().iter().any(|(id, s)| IDS.contains(&id.as_str()) && unrecorded(id, s)) {
        let noted = update(|all| all.iter_mut().filter(|(id, s)| IDS.contains(&id.as_str()) && unrecorded(id, s)).for_each(|(_, s)| seen(s, &dir)));
        if let Err(e) = noted { log::warn!("[builtins] could not put this install on record: {e}"); }
    }
    if crate::xtra_identity::upstream_guard().is_err() || game_guard(state.inner(), &IDS).is_err() {
        return Ok(views(&state)); // Repak X or the game is open: wait for the next check
    }
    usmap_arrived(&paks);
    for v in views(&state) {
        if v.left_on {
            if let Err(e) = park_off(&dir, &v.id) {
                log::warn!("[builtins] {}: could not turn it off in this install: {e}", v.id);
            }
        } else if v.on && !v.current && !v.gave_up {
            let _ = build(&app, &v.id, &dir, &paks).await; // the error is kept with the built-in and shown on its card
        }
    }
    Ok(views(&state))
}

/// Right before Rivals starts, since an old table on a new patch can crash the game: one not known to fit this build, switched off, or `unwanted` by the page's settings, which a refused switch-off leaves saved as on, goes out.
pub(crate) fn ready_for_launch(state: &Arc<Mutex<AppState>>, unwanted: &[String]) -> Result<(), String> {
    let Ok((dir, paks)) = dirs_of(state) else { return Ok(()) };
    let _moving = INSTALL.lock().unwrap_or_else(|e| e.into_inner());
    leave_out(&dir, &load_for(&dir, &paks), &game_build(&paks), unwanted, crate::xtra_identity::upstream_guard)
}

fn outdated(dir: &Path, all: &HashMap<String, Saved>, build: &str, unwanted: &[String]) -> Vec<&'static str> {
    IDS.into_iter().filter(|id| !active(dir, id).is_empty() && (unwanted.iter().any(|u| u == id) || all.get(*id).is_none_or(|s| !s.on || active(dir, id).len() > 1 || here(id, s, dir).built_for.as_deref() != Some(build)))).collect()
}

/// Asks whether files may move only when one has to, so nothing else running holds up a launch with every built-in current.
fn leave_out(dir: &Path, all: &HashMap<String, Saved>, build: &str, unwanted: &[String], other_app: impl Fn() -> Result<(), String>) -> Result<(), String> {
    let out = outdated(dir, all, build, unwanted);
    if out.is_empty() { return Ok(()); }
    let refused = |step: &str, e: String| {
        log::warn!("[builtins] not started, {out:?} could not be set aside: {e}");
        format!("{step}, then launch again, because a built-in mod that is switched off or may not fit this game version would still load")
    };
    other_app().map_err(|e| refused("Close Repak X", e))?;
    let _gate = crate::xtra_mutation::edit().map_err(|e| refused("Wait for the backup or cleanup to finish", e))?;
    out.iter().try_for_each(|id| park(dir, id)).map_err(|e| refused("Close Marvel Rivals and any program using its mods folder", e))
}

/// The heroes whose rows differ between a mod's skin table and the game's (rows only one side has count too).
fn changed_heroes(game: &Value, modded: &Value) -> Vec<String> {
    let rows = |d: &Value| -> HashMap<String, Value> {
        d["Exports"][0]["Table"]["Data"].as_array().into_iter().flatten()
            .filter_map(|r| Some((r["Name"].as_str()?.to_string(), r["Value"].clone())))
            .collect()
    };
    let (g, m) = (rows(game), rows(modded));
    let mut out: Vec<String> = m.iter().filter(|(k, v)| g.get(*k) != Some(*v)).map(|(k, _)| k.clone())
        .chain(g.keys().filter(|k| !m.contains_key(*k)).cloned())
        .collect();
    out.sort();
    out.dedup();
    out
}

/// the one hero a skin table mod changes, found against the game's table; None for no skin table, several heroes, a legacy .pak, or old mappings
/// shortcut: IoStore mods only, a legacy .pak would need unpacking first
#[tauri::command]
pub async fn xtra_skin_table_hero(mod_path: String, state: State<'_, Arc<Mutex<AppState>>>) -> Result<Option<String>, String> {
    let (_, paks) = dirs_of(state.inner())?;
    if let Some(id) = table_hero(&mod_path, &paks).await? {
        return Ok(Some(id));
    }
    // a mod of a hero's base model (its xxxx001 skin, which the hero data never lists) names no skin: its one hero folder does
    let utoc = PathBuf::from(&mod_path).with_extension("utoc");
    if !utoc.is_file() {
        return Ok(None);
    }
    let files = tauri::async_runtime::spawn_blocking(move || crate::utoc_utils::try_read_utoc(&utoc)).await.map_err(|e| e.to_string())??;
    Ok(only_hero_folder(files.iter().map(|f| f.file_path.as_str())))
}

/// The hero id when every `Characters/<id>/` folder in the paths is the same hero, else None.
fn only_hero_folder<'a>(paths: impl Iterator<Item = &'a str>) -> Option<String> {
    let ids: HashSet<String> = paths.filter_map(|p| crate::xtra_heroes::hero_skin(p).map(|h| h.hero)).collect();
    (ids.len() == 1).then(|| ids.into_iter().next().unwrap())
}

#[cfg(test)]
mod only_hero_folder_tests {
    use super::only_hero_folder;
    #[test]
    fn one_hero_folder_names_the_hero() {
        let one = ["/Game/Marvel/Characters/1055/1055001/Meshes/SK_1055_1055001.uasset", "/Game/Marvel/Characters/1055/1055001/Blueprints/1055001_ChildBP.uasset"];
        assert_eq!(only_hero_folder(one.into_iter()), Some("1055".into()));
        let two = ["/Game/Marvel/Characters/1055/x.uasset", "/Game/Marvel/Characters/1033/y.uasset"];
        assert_eq!(only_hero_folder(two.into_iter()), None);
        assert_eq!(only_hero_folder(["/Game/Marvel/Characters/Common/z.uasset"].into_iter()), None);
    }
}

/// The heroes whose rows a mod's skin table changes, none when it has another table. An error leaves it to UAssetTool.
fn heroes_of(utoc: &Path, paks: &Path, usmap: &Path) -> Result<Vec<String>, String> {
    let key = crate::xtra_iostore_read::aes_key();
    let package = crate::xtra_ko::game_path(SKIN);
    let own = crate::xtra_iostore_read::Container::open(utoc, &key)?;
    if own.is_encrypted() {
        return Err("a protected mod".into());
    }
    let files = own.files().ok_or("its file list could not be read")?;
    let Some(file) = files.iter().find(|f| f.raw.to_ascii_lowercase().ends_with(&format!("/{}.uasset", SKIN.rsplit('/').next().unwrap_or(SKIN)).to_ascii_lowercase())) else { return Ok(Vec::new()) };
    let ours = own.read_entry(file.entry, &key).ok_or("its table could not be read")?;
    if !crate::xtra_asset_read::Pkg::head(&ours).ok_or("a package header of no known shape")?.name.eq_ignore_ascii_case(&package) {
        return Err("a table under another name".into());
    }
    let game = crate::xtra_iostore_read::Index::stock(paks, &key)?.package(&package, &key).ok_or("the game's table could not be read")?;
    let now = crate::xtra_update_types::Layouts::load(usmap, &crate::xtra_native_route::natives(paks, &key)?)?;
    crate::xtra_update_tables::changed_rows(&ours, &game, &now)
}

pub(crate) async fn table_hero(mod_path: &str, paks: &Path) -> Result<Option<String>, String> {
    let mod_path = mod_path.to_string();
    let utoc = PathBuf::from(&mod_path).with_extension("utoc");
    if !utoc.is_file() {
        return Ok(None);
    }
    let list = utoc.clone();
    let has_table = tauri::async_runtime::spawn_blocking(move || crate::utoc_utils::try_read_utoc(&list).map(|e| e.iter().any(|f| f.file_path.contains("MarvelHeroSkinTable"))))
        .await.map_err(|e| e.to_string())??;
    if !has_table {
        return Ok(None);
    }
    let Some(usmap) = crate::vfx_updater::commands::saved_usmap_path().filter(|u| Path::new(u).is_file() && crate::xtra_niagara::usmap_matches(u, paks)) else { return Ok(None) };
    let job = (utoc.clone(), paks.to_path_buf(), PathBuf::from(&usmap));
    if let Some(heroes) = crate::xtra_ko::natively(&format!("The hero of {mod_path}"), move || heroes_of(&job.0, &job.1, &job.2)).await? {
        return Ok((heroes.len() == 1).then(|| heroes[0].clone()));
    }
    let s = |p: &Path| p.to_string_lossy().to_string();
    let tool = PathBuf::new();
    let sink = NoOpProgressSink;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    std::hash::Hash::hash(&game_build(paks), &mut h);
    let base = std::env::temp_dir().join("repak-x").join("xskinhero");
    let game_dir = base.join(format!("game-{:016x}", std::hash::Hasher::finish(&h)));
    let game_json = game_dir.join("json").join(format!("{SKIN}.json"));
    if !game_json.exists() {
        // the cache of another game build goes
        if let Ok(entries) = std::fs::read_dir(&base) {
            entries.flatten().filter(|e| e.path() != game_dir).for_each(|e| { let _ = std::fs::remove_dir_all(e.path()); });
        }
        extract_vanilla_assets(&tool, &s(paks), &s(&game_dir.join("legacy")), &[SKIN.to_string()], &sink).await?;
        convert_uassets_to_json(&tool, &usmap, &s(&game_dir.join("legacy")), &s(&game_dir.join("json")), &sink).await?;
    }
    let mut mh = std::collections::hash_map::DefaultHasher::new();
    std::hash::Hash::hash(&mod_path, &mut mh);
    let work = base.join(format!("mod-{:016x}", std::hash::Hasher::finish(&mh)));
    let _ = std::fs::remove_dir_all(&work);
    let req = crate::vfx_updater::uasset_tool::VfxUatRequest {
        action: "extract_iostore_legacy",
        game_paks: Some(s(paks)),
        mod_path: Some(s(&utoc)),
        output_path: Some(s(&work.join("legacy"))),
        filter_patterns: Some(vec!["MarvelHeroSkinTable".to_string()]),
        with_deps: Some(false),
        ..Default::default()
    };
    let found = crate::vfx_updater::uasset_tool::run_vfx_uat_request(&tool, &req).await.map(|r| r.success).unwrap_or(false);
    let result = if found && work.join("legacy").join(format!("{SKIN}.uasset")).exists() {
        std::fs::write(work.join("legacy").join("uasset_list.txt"), SKIN).map_err(|e| e.to_string())?;
        convert_uassets_to_json(&tool, &usmap, &s(&work.join("legacy")), &s(&work.join("json")), &sink).await?;
        match (read_json(&game_json), read_json(&work.join("json").join(format!("{SKIN}.json")))) {
            (Ok(g), Ok(m)) => {
                let heroes = changed_heroes(&g, &m);
                (heroes.len() == 1).then(|| heroes[0].clone())
            }
            _ => None,
        }
    } else {
        None
    };
    let _ = std::fs::remove_dir_all(&work);
    Ok(result)
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_current_build_times_are_shown() {
        let mut old = serde_json::to_value(super::Saved::default()).unwrap();
        old["build_seconds"] = 600.into();
        let mut saved: super::Saved = serde_json::from_value(old).unwrap();
        assert_eq!(saved.build_seconds, None);
        saved.build_seconds = Some(4);
        let current = serde_json::to_value(saved).unwrap();
        assert_eq!(serde_json::from_value::<super::Saved>(current).unwrap().build_seconds, Some(4));
    }

    use super::*;
    use serde_json::json;

    #[test]
    fn a_damaged_state_file_is_kept_and_what_is_in_the_game_stays_on() {
        let t = tempfile::tempdir().unwrap();
        let (store, dir) = (t.path().join("repakxtra-builtins.json"), t.path().join("mods"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&files_of(&dir, SKIP_INTRO)[0], b"x").unwrap();
        for (n, cut) in [&br#"{"skip-intro-movies":{"on":true,"built"#[..], b"", b"\0\0\0\0"].into_iter().enumerate() {
            std::fs::write(&store, cut).unwrap();
            assert!(read_state(&store).unwrap().is_empty());
            let kept = t.path().join(if n == 0 { "repakxtra-builtins.json.damaged".into() } else { format!("repakxtra-builtins.json.damaged-{}", n + 1) });
            assert_eq!(std::fs::read(kept).unwrap(), cut, "the damaged file is kept, never over an earlier one");
            DAMAGED.store(false, std::sync::atomic::Ordering::SeqCst); // the app was closed meanwhile
            turn_back_on(&store, &t.path().join("unplugged/mods"), &t.path().join("unplugged"));
            turn_back_on(&store, &t.path().join("not|readable"), t.path());
            assert!(read_state(&store).unwrap().is_empty() && !store.exists(), "the game's drive is away, or its folder cannot be read: nothing is decided");
            assert!(DAMAGED.load(std::sync::atomic::Ordering::SeqCst), "still to do after a restart");
            assert!(settled(&store).is_err(), "no switch is saved meanwhile");
            turn_back_on(&store, &dir, t.path());
            settled(&store).unwrap();
            let all = read_state(&store).unwrap();
            assert!(all[SKIP_INTRO].on && !all.contains_key(crate::xtra_mvp::ID));
        }
        assert!(xtra_builtins_notice().is_some(), "the user is told");
        assert!(xtra_builtins_notice().is_none(), "once");
    }

    #[cfg(windows)]
    #[test]
    fn a_locked_state_file_is_never_saved_over() {
        use std::os::windows::fs::OpenOptionsExt;
        let t = tempfile::tempdir().unwrap();
        let store = t.path().join("repakxtra-builtins.json");
        update_in(&store, |all| all.entry(SKIP_INTRO.into()).or_default().on = true).unwrap();
        // others may still delete or replace it, only reading is refused
        let held = std::fs::File::options().read(true).share_mode(4).open(&store).unwrap();
        assert!(update_in(&store, |all| all.entry(crate::xtra_mvp::ID.into()).or_default().on = true).is_err());
        drop(held);
        let all = read_state(&store).unwrap();
        assert!(all[SKIP_INTRO].on && !all.contains_key(crate::xtra_mvp::ID));
        assert_eq!(std::fs::read_dir(t.path()).unwrap().count(), 1, "no copy: it was not damaged");
    }

    fn soft(pkg: &str, asset: &str) -> Value {
        json!({ "Value": { "AssetPath": { "PackageName": pkg, "AssetName": asset } } })
    }

    fn named(name: &str, mut v: Value) -> Value {
        v["Name"] = json!(name);
        v
    }

    fn skin_row(hero: &str) -> Value {
        let sculpt = |bp: &str| json!({ "Value": [
            { "Name": "TypeTag", "Value": [{ "Value": "Form.A" }] },
            named("ChildActor", soft(&format!("/Game/{bp}"), bp)),
            named("KawaiiCollisionAssetInBattle", soft(&format!("/Game/K{bp}"), &format!("K{bp}"))),
        ] });
        let spec = |id: u64, bp: &str| json!({ "Value": [
            { "Name": "SkinItemID", "Value": id },
            { "Name": "SculptSpecs", "Value": [sculpt(bp)] },
        ] });
        json!({ "Name": hero, "Value": [
            { "Name": "DefaultSkinItemID", "Value": 1 },
            { "Name": "SkinSpecs", "Value": [spec(1, "Default"), spec(2, "Fancy")] },
        ] })
    }

    #[test]
    fn another_apps_built_ins_list_as_ordinary_mods() {
        let dir = Path::new("C:/G/Paks/~mods").join(FOLDER);
        let own = dir.join(format!("{}.pak", stem(SKIP_INTRO)));
        let theirs = dir.join("repakxtra-some-thing_9999999_P.bak_repak");
        assert!(is_own(&own) && is_own(&dir.join(format!("{}.bak_repak", stem(SKIP_INTRO)))));
        assert!(!is_own(&theirs) && in_folder(&theirs) && fixed_place(&theirs).is_err());
        assert!(fixed_place(Path::new("C:/G/Paks/~mods/my-skin.pak")).is_ok());
        assert_eq!(shown_name(&theirs).as_deref(), Some("Some Thing"));
        // flagged until its own app builds it for this game build
        let built = |b: &str| Saved { built_for: Some(b.into()), ..Default::default() };
        assert!(stale_reason(None, "b2").is_some() && stale_reason(Some(&built("b1")), "b2").is_some());
        assert!(stale_reason(Some(&built("b2")), "b2").is_none());
        assert!(outdated_elsewhere(&own, Path::new("nowhere")).is_none(), "this app's own are its built-in rows");
    }

    #[test]
    fn another_editions_entries_and_fields_survive_a_save() {
        // the other edition's older builds need these on every entry (no serde defaults there)
        #[derive(Deserialize)]
        #[allow(dead_code)]
        struct Theirs { on: bool, excluded: Vec<String>, heroes: Vec<String>, look: Option<Value> }
        let mut all: HashMap<String, Saved> = serde_json::from_str(r#"{"some-thing":{"on":true,"excluded":[],"heroes":["1011"],"look":{"base":"5d7a80"}}}"#).unwrap();
        all.entry(SKIP_INTRO.to_string()).or_default().on = true;
        compat(&mut all);
        let text = serde_json::to_string(&all).unwrap();
        let theirs: HashMap<String, Theirs> = serde_json::from_str(&text).unwrap();
        assert!(theirs["some-thing"].on && theirs["some-thing"].heroes == ["1011"] && theirs["some-thing"].look.is_some());
        assert!(theirs[SKIP_INTRO].on && theirs[SKIP_INTRO].excluded.is_empty());
    }

    #[test]
    fn a_fresh_install_has_every_built_in_off_and_nothing_to_build() {
        let dir = std::env::temp_dir().join(format!("xbuiltin-fresh-{}", std::process::id()));
        for id in IDS {
            let v = view(id, &Saved::default(), &dir, "build");
            assert!(!v.on && !v.active && !v.current, "{id} starts off and unbuilt");
        }
    }

    #[test]
    fn a_skin_table_mod_names_the_one_hero_it_changes() {
        let table = |rows: Vec<Value>| json!({ "Exports": [{ "Table": { "Data": rows } }] });
        let game = table(vec![skin_row("1011"), skin_row("1026")]);
        let mut one = game.clone();
        one["Exports"][0]["Table"]["Data"][1]["Value"][0]["Value"] = json!(2);
        assert_eq!(changed_heroes(&game, &one), ["1026"]);
        assert!(changed_heroes(&game, &game).is_empty());
        let mut two = one.clone();
        two["Exports"][0]["Table"]["Data"][0]["Value"][0]["Value"] = json!(2);
        assert_eq!(changed_heroes(&game, &two).len(), 2, "two heroes: no single silhouette");
    }

    #[test]
    fn the_files_change_as_one_set_or_not_at_all() {
        let root = std::env::temp_dir().join(format!("xbuiltin-place-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (dir, out) = (root.join("mods"), root.join("out").join("x"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(root.join("out")).unwrap();
        let write = |base: &Path, text: &str| ["pak", "utoc", "ucas"].iter().for_each(|e| std::fs::write(base.with_extension(e), text).unwrap());
        let read = || files_of(&dir, SKIP_INTRO).map(|f| std::fs::read_to_string(f).unwrap_or_default());
        write(&out, "v1");
        place(&out, &dir, SKIP_INTRO).unwrap();
        assert_eq!(read(), ["v1", "v1", "v1"]);
        // the .ucas copy cannot be made: the old set stays whole and no temporary file is left
        write(&out, "v2");
        std::fs::create_dir_all(with_ext(&files_of(&dir, SKIP_INTRO)[2], "tmp")).unwrap();
        assert!(place(&out, &dir, SKIP_INTRO).is_err());
        assert_eq!(read(), ["v1", "v1", "v1"]);
        assert!(!with_ext(&files_of(&dir, SKIP_INTRO)[0], "tmp").exists());
        std::fs::remove_dir_all(with_ext(&files_of(&dir, SKIP_INTRO)[2], "tmp")).unwrap();
        place(&out, &dir, SKIP_INTRO).unwrap();
        assert_eq!(read(), ["v2", "v2", "v2"]);
        remove(&dir, SKIP_INTRO).unwrap();
        assert!(files_of(&dir, SKIP_INTRO).iter().all(|f| !f.exists()) && std::fs::read_dir(&dir).unwrap().count() == 0, "nothing left, no .old files");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn off_then_on_puts_the_same_files_back_without_a_rebuild() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("Paks/~mods").join(FOLDER);
        std::fs::create_dir_all(&dir).unwrap();
        files_of(&dir, SKIP_INTRO).iter().for_each(|f| std::fs::write(f, b"x").unwrap());
        let mut s = known(&dir, SKIP_INTRO, false, "b1");
        assert!(left_on(Some(&s), &dir, SKIP_INTRO), "off with its .pak in this install: turned off in another one");
        assert!(!left_on(None, &dir, SKIP_INTRO) && !left_on(Some(&Saved { on: true, ..s.clone() }), &dir, SKIP_INTRO));
        park(&dir, SKIP_INTRO).unwrap();
        assert!(!left_on(Some(&s), &dir, SKIP_INTRO));
        assert!(!files_of(&dir, SKIP_INTRO)[0].exists() && parked(&dir, SKIP_INTRO).exists(), "off: the game no longer loads it");
        assert!(!view(SKIP_INTRO, &s, &dir, "b1").active);
        assert!(view(SKIP_INTRO, &s, &dir, "b1").ready);
        assert!(!view(SKIP_INTRO, &s, &dir, "b2").ready);
        assert!(view(SKIP_INTRO, &s, &dir, "b2").game_changed);
        let removed = Saved { built_for: None, last_built_for: Some("b1".into()), ..s.clone() };
        assert!(view(SKIP_INTRO, &removed, &dir, "b2").game_changed);
        assert!(!view(SKIP_INTRO, &removed, &dir, "b2").ready);
        s.on = true;
        assert!(fits(SKIP_INTRO, &s, "b1"));
        unpark(&dir, SKIP_INTRO).unwrap();
        assert!(view(SKIP_INTRO, &s, &dir, "b1").current, "on again: current with no build");
        // a game update means a rebuild, an older recipe too, a newer one (the other edition's) does not
        assert!(!fits(SKIP_INTRO, &s, "b2"));
        assert!(!fits(SKIP_INTRO, &Saved { built_recipe: 0, ..s.clone() }, "b1") && fits(SKIP_INTRO, &Saved { built_recipe: 9, ..s.clone() }, "b1"));
        // a new build replaces the set-aside one, and removing takes every file
        park(&dir, SKIP_INTRO).unwrap();
        remove(&dir, SKIP_INTRO).unwrap();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    }



    #[test]
    fn a_loaded_builtin_is_never_switched_rebuilt_or_removed() {
        use crate::xtra_lock::test::*;
        let f = Fake::new(&[]);
        let dir = f.mods.join(FOLDER);
        std::fs::create_dir_all(&dir).unwrap();
        files_of(&dir, SKIP_INTRO).iter().for_each(|p| std::fs::write(p, b"x").unwrap());
        let new = f.dir.path().join("new");
        ["pak", "utoc", "ucas"].iter().for_each(|x| std::fs::write(new.with_extension(x), b"new").unwrap());
        let before = f.tree();
        let name = format!("{FOLDER}/{}", stem(SKIP_INTRO));
        for state in [vec![name.as_str()], vec!["Nowhere_P"]] {
            f.loaded(&state);
            f.run(|| {
                assert!(park(&dir, SKIP_INTRO).is_err());
                assert!(remove(&dir, SKIP_INTRO).is_err());
                assert!(place(&new, &dir, SKIP_INTRO).is_err());
            });
            assert_eq!(f.tree(), before);
        }
        f.state("unmounted|end");
        f.run(|| park(&dir, SKIP_INTRO).unwrap());
        f.state("");
        f.run(|| assert!(unpark(&dir, SKIP_INTRO).is_err()));
        assert!(parked(&dir, SKIP_INTRO).exists());
    }

    #[test]
    fn the_warning_bar_shrinks_to_a_tick() {
        let f = |v: i32| json!({ "$type": "UAssetAPI.UnrealTypes.FFrameNumber, UAssetAPI", "Value": v });
        let doc = json!({ "Exports": [
            { "ObjectName": "Anim_ProgressBar", "Data": [{ "Name": "PlaybackRange", "Value": [{ "Value": { "LowerBound": { "Value": f(0) }, "UpperBound": { "Value": f(285001) } } }] }] },
            { "ObjectName": "Section", "Data": [{ "Value": f(285000) }, { "Value": f(285000) }] },
            // bytes 16 to 20 of the .uexp (a 100-byte header before it): the compiled copy, raw in the JSON
            { "ObjectName": "CompiledData", "$type": "UAssetAPI.ExportTypes.RawExport, UAssetAPI", "SerialOffset": 116, "SerialSize": 4 }] });
        let mut raw = [&7i32.to_le_bytes()[..], &285000i32.to_le_bytes(), &285001i32.to_le_bytes(), &285000i32.to_le_bytes(), &285000i32.to_le_bytes()].concat();
        assert_eq!(shorten_warning(&doc, &mut raw, 100).unwrap(), 4, "the compiled copy shortens with the rest");
        assert_eq!(raw, [&7i32.to_le_bytes()[..], &1i32.to_le_bytes(), &2i32.to_le_bytes(), &1i32.to_le_bytes(), &1i32.to_le_bytes()].concat());
        let mut extra = [&285000i32.to_le_bytes()[..], &285000i32.to_le_bytes(), &285000i32.to_le_bytes(), &285001i32.to_le_bytes(), &0i32.to_le_bytes()].concat();
        assert!(shorten_warning(&doc, &mut extra, 100).is_err(), "a value outside the compiled copy the decoded file does not show stops the build");
    }

    #[test]
    fn warning_is_invisible_without_removing_its_tree_or_callbacks() {
        let frag = |skip: u64, n: u64, first: u64, last: bool| json!({ "$type": "UAssetAPI.Unversioned.FFragment, UAssetAPI", "SkipNum": skip, "ValueNum": n, "bIsLast": last, "FirstNum": first, "bHasAnyZeroes": false, "LastNum": first + n - 1 });
        let color = |r: f64, a: f64| json!({ "Name": "ColorAndOpacity", "Value": [{ "Value": { "$type": "UAssetAPI.UnrealTypes.FLinearColor, UAssetAPI", "R": r, "G": r, "B": r, "A": a } }] });
        let mut doc = json!({ "Imports": [{ "ObjectName": "MarvelTextBlock" }, { "ObjectName": "MarvelImage" }], "Exports": [
            { "ObjectName": "Root", "Data": [{ "Name": "Slots", "Value": [1, 2] }],
              "OriginalUnversionedHeader": { "Fragments": [frag(2, 1, 2, true)] } },
            { "ObjectName": "WidgetTree", "SerialOffset": 100, "SerialSize": 3,
              "Data": [{ "Name": "RootWidget", "Value": 1 }] },
            { "ObjectName": "Callback", "SerialOffset": 103, "SerialSize": 2 },
            // a text with a color and Collapsed, a white one with neither, and the black backdrop
            { "ObjectName": "Shown", "ClassIndex": -1, "Data": [color(1.0, 1.0), { "Name": "Slot", "Value": 9 }, { "Name": "Visibility", "Value": "Collapsed" }],
              "OriginalUnversionedHeader": { "Fragments": [frag(1, 1, 1, false), frag(1, 1, 3, false), frag(20, 1, 24, true)] } },
            { "ObjectName": "White", "ClassIndex": -1, "Data": [{ "Name": "Slot", "Value": 9 }],
              "OriginalUnversionedHeader": { "Fragments": [frag(3, 1, 3, true)] } },
            { "ObjectName": "Backdrop", "ClassIndex": -2, "SerialOffset": 100, "SerialSize": 1, "Data": [color(0.0, 1.0), { "Name": "Slot", "Value": 9 }],
              "OriginalUnversionedHeader": { "Fragments": [frag(5, 1, 5, false), frag(5, 1, 11, true)] } }
        ] });
        hide_warning(&mut doc, &[1, 2, 3, 4, 5], 100).unwrap();
        assert_eq!(doc["Exports"][0]["Data"][0]["Value"], json!([1, 2]));
        assert_eq!(doc["Exports"][0]["Data"][1]["Value"], 0.0);
        assert_eq!(doc["Exports"][1]["Data"], "AQID");
        assert_eq!(doc["Exports"][2]["Data"], "BAU=");
        // the white text: black, collapsed, its fields in order (1, 3, 24)
        let white = &doc["Exports"][4];
        let names: Vec<_> = white["Data"].as_array().unwrap().iter().map(|p| p["Name"].as_str().unwrap()).collect();
        assert_eq!(names, ["ColorAndOpacity", "Slot", "Visibility"]);
        assert_eq!(white["Data"][0]["Value"][0]["Value"]["R"], 0.0);
        assert_eq!(white["Data"][2]["Value"], "Collapsed");
        assert_eq!(stored_indices(white).unwrap(), [1, 3, 24]);
        assert_eq!(doc["Exports"][3]["Data"][0]["Value"][0]["Value"]["G"], 0.0, "a stored color goes black");
        assert_eq!(doc["Exports"][5]["Data"], "AQ==", "the backdrop stays as it was");
        let mut invalid = json!({ "Exports": [{ "ObjectName": "WidgetTree", "Data": [{ "Name": "RootWidget", "Value": 99 }] }] });
        assert!(hide_warning(&mut invalid, &[], 100).is_err());
    }

    #[test]
    fn intro_flags_turn_off() {
        let mut d = json!({ "Exports": [{ "Table": { "Data": [{ "Name": "Logo", "Value": [
            { "Name": "bUsedInCn", "Value": true }, { "Name": "bUsedInEnRegion", "Value": true }, { "Name": "Other", "Value": true }] }] } }] });
        assert_eq!(edit_logo_table(&mut d).unwrap(), 2);
        assert_eq!(d["Exports"][0]["Table"]["Data"][0]["Value"][2]["Value"], true);
    }

    #[test]
    fn byte_checks_accept_only_the_intended_edits() {
        assert!(check_flags(&[1, 1, 5], &[0, 1, 5], 1).is_ok());
        assert!(check_flags(&[1, 1, 5], &[0, 1, 6], 1).is_err());
    }

    /// One built for `build` whose files in `dir` are the ones it made.
    fn known(dir: &Path, id: &str, on: bool, build: &str) -> Saved {
        let sizes = files_of(dir, id).map(|f| std::fs::metadata(f).map_or(0, |m| m.len()));
        let mut folders = serde_json::Map::new();
        folders.insert(folder_key(dir), json!({ "built_for": build, "built_recipe": recipe(id), "sizes": sizes }));
        serde_json::from_value(json!({ "on": on, "built_for": build, "built_recipe": recipe(id), "folders": folders })).unwrap()
    }

    #[test]
    fn each_game_folder_knows_its_own_build_and_file_sizes() {
        let t = tempfile::tempdir().unwrap();
        let (one, two) = (t.path().join("One/~mods").join(FOLDER), t.path().join("Two/~mods").join(FOLDER));
        for dir in [&one, &two] {
            std::fs::create_dir_all(dir).unwrap();
            files_of(dir, SKIP_INTRO).iter().for_each(|f| std::fs::write(f, "whole").unwrap());
        }
        let s = known(&two, SKIP_INTRO, true, "b1");
        assert!(view(SKIP_INTRO, &s, &two, "b1").current);
        let v = view(SKIP_INTRO, &s, &one, "b1");
        assert!(v.on && !v.current && !v.ready, "built in the other install: this one's files are rebuilt once");
        for torn in [1, 2] {
            park(&two, SKIP_INTRO).unwrap();
            assert!(view(SKIP_INTRO, &s, &two, "b1").ready, "parked and whole");
            let f = &files_of(&two, SKIP_INTRO)[torn];
            std::fs::write(f, "cut").unwrap();
            assert!(!view(SKIP_INTRO, &s, &two, "b1").ready, "a cut off file is never put back");
            unpark(&two, SKIP_INTRO).unwrap();
            assert!(!view(SKIP_INTRO, &s, &two, "b1").current);
            std::fs::write(f, "whole").unwrap();
            assert!(view(SKIP_INTRO, &s, &two, "b1").current);
        }
        leave_out(&one, &[(SKIP_INTRO.to_string(), s)].into(), "b1", &[], || Ok(())).unwrap();
        assert!(!files_of(&one, SKIP_INTRO)[0].exists() && files_of(&two, SKIP_INTRO)[0].exists());
    }

    #[test]
    fn every_choice_stays_from_and_to_an_older_version() {
        let old = r#"{"skip-intro-movies":{"on":true,"built_for":"b1","built_at":5,"summary":"done"},"attack-or-defend":{"on":false,"built_for":"b1"}}"#;
        let mut all: HashMap<String, Saved> = serde_json::from_str(old).unwrap();
        seen(all.get_mut(SKIP_INTRO).unwrap(), Path::new("C:/G/~mods/.repakxtra-builtin"));
        let back: Value = serde_json::from_str(&serde_json::to_string(&all).unwrap()).unwrap();
        assert_eq!((&back[SKIP_INTRO]["on"], &back[SKIP_INTRO]["built_for"], &back[SKIP_INTRO]["built_at"]), (&json!(true), &json!("b1"), &json!(5)));
        assert_eq!(back["attack-or-defend"]["on"], json!(false));
        assert!(back[SKIP_INTRO]["folders"][r"c:\g\~mods"].is_object(), "the uninstaller goes here");
    }

    #[test]
    fn launching_without_the_wait_leaves_out_only_the_stale_ones() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("Paks/~mods").join(FOLDER);
        std::fs::create_dir_all(&dir).unwrap();
        for id in IDS {
            files_of(&dir, id).iter().for_each(|f| std::fs::write(f, id).unwrap());
        }
        let all: HashMap<String, Saved> = [(IDS[0], true, "old"), (IDS[1], true, "now"), (IDS[2], false, "now")].map(|(id, on, built)| (id.to_string(), known(&dir, id, on, built))).into();
        let open = || Err("Repak X is open too".to_string());
        assert_eq!(leave_out(&dir, &all, "now", &[], open).unwrap_err(), "Close Repak X, then launch again, because a built-in mod that is switched off or may not fit this game version would still load");
        assert!(IDS.iter().all(|id| files_of(&dir, id)[0].exists()), "nothing moves while another app may change the same files");
        leave_out(&dir, &all, "now", &[], || Ok(())).unwrap();
        leave_out(&dir, &all, "now", &[], open).unwrap(); // all current: nothing holds up the launch
        let there = IDS.map(|id| files_of(&dir, id)[0].exists());
        assert_eq!(there, [false, true, false, false, false], "only the one known to fit this game stays, one with no record may be from any game version");
        let v = view(IDS[0], &all[IDS[0]], &dir, "now");
        assert!(v.on && !v.current && !v.active, "still on, so the next check makes it again");
        assert_eq!(std::fs::read_to_string(parked(&dir, IDS[0])).unwrap(), IDS[0]);
    }

    #[cfg(windows)]
    #[test]
    fn a_launch_leaves_out_one_whose_record_cannot_be_read_or_is_gone() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = tempfile::tempdir().unwrap();
        let (store, dir) = (d.path().join("repakxtra-builtins.json"), d.path().join("Paks/~mods").join(FOLDER));
        std::fs::create_dir_all(&dir).unwrap();
        let [pak, utoc, ucas] = files_of(&dir, SKIP_INTRO);
        [&pak, &utoc, &ucas].iter().for_each(|f| std::fs::write(f, "made").unwrap());
        update_in(&store, |all| { all.insert(SKIP_INTRO.into(), known(&dir, SKIP_INTRO, true, "now")); }).unwrap();
        let launch = |all: HashMap<String, Saved>| leave_out(&dir, &all, "now", &[], || Ok(()));
        launch(read_state(&store).unwrap()).unwrap();
        assert!(pak.exists(), "one known to fit stays");

        let saved = std::fs::read(&store).unwrap();
        let held = std::fs::File::options().read(true).share_mode(4).open(&store).unwrap();
        let playing = std::fs::File::options().read(true).share_mode(1).open(&pak).unwrap();
        assert!(launch(read_state(&store).unwrap_or_default()).unwrap_err().starts_with("Close Marvel Rivals and any program using its mods folder, then launch again"));
        drop(playing);
        launch(read_state(&store).unwrap_or_default()).unwrap();
        drop(held);
        assert_eq!(std::fs::read(&store).unwrap(), saved, "settings that cannot be read are left as they are");
        assert!(!pak.exists() && std::fs::read(parked(&dir, SKIP_INTRO)).unwrap() == b"made");
        unpark(&dir, SKIP_INTRO).unwrap();
        launch(read_state(&store).unwrap()).unwrap();
        assert!(pak.exists(), "it comes back once they can be read");

        update_in(&store, |all| all.clear()).unwrap();
        launch(read_state(&store).unwrap()).unwrap();
        assert!(!pak.exists(), "no entry");
        unpark(&dir, SKIP_INTRO).unwrap();
        std::fs::remove_file(&store).unwrap();
        launch(read_state(&store).unwrap()).unwrap();
        assert!(!pak.exists() && !store.exists(), "no settings file");
    }

    #[test]
    fn one_another_app_installed_under_its_own_rank_is_known_and_never_loads_twice() {
        let d = tempfile::tempdir().unwrap();
        let (dir, new) = (d.path().join("Paks/~mods").join(FOLDER), d.path().join("new"));
        std::fs::create_dir_all(&dir).unwrap();
        let named = |s: String| ["pak", "utoc", "ucas"].map(|x| dir.join(format!("{s}.{x}")));
        let put = |set: &[PathBuf; 3], text: &str| set.iter().for_each(|f| std::fs::write(f, text).unwrap());
        for (id, rank) in IDS.into_iter().flat_map(|id| ["0000001", "9999998", "9999999"].map(|rank| (id, rank))) {
            let (own, other) = (named(stem(id)), named(format!("repakxtra-{id}_{rank}_P")));
            if own == other { continue; }
            let launch = |s: &Saved| leave_out(&dir, &[(id.to_string(), s.clone())].into(), "now", &[], || Ok(())).unwrap();
            put(&other, "other");
            assert!(is_own(&other[0]) && is_own(&other[0].with_extension("bak_repak")));
            let s = known(&dir, id, true, "now");
            launch(&s);
            assert!(view(id, &s, &dir, "now").current && other[0].exists(), "{id}: one that fits is not made again");
            launch(&known(&dir, id, true, "old"));
            assert!(!other[0].exists() && other[0].with_extension("bak_repak").exists(), "{id}: a game update");
            unpark(&dir, id).unwrap();
            assert!(other[0].exists(), "{id}: back in");

            put(&own, "own");
            let s = known(&dir, id, true, "now");
            assert!(!view(id, &s, &dir, "now").current, "{id}: one of the two has to go");
            launch(&s);
            assert!(!own[0].exists() && !other[0].exists(), "{id}: neither loads");
            put(&own, "own");
            put(&other, "other");
            park(&dir, id).unwrap();
            assert!(!own[0].exists() && !other[0].exists(), "{id}: off is both");

            put(&other, "other");
            ["pak", "utoc", "ucas"].iter().for_each(|x| std::fs::write(new.with_extension(x), "new").unwrap());
            place(&new, &dir, id).unwrap();
            assert!(own.iter().all(|f| std::fs::read(f).unwrap() == b"new") && std::fs::read_dir(&dir).unwrap().count() == 3, "{id}: a new build replaces every copy");
            put(&other, "other");
            remove(&dir, id).unwrap();
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "{id}: taken out");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_launch_leaves_out_one_its_setting_no_longer_wants_on_every_click() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = tempfile::tempdir().unwrap();
        let ids = [crate::xtra_stretch_hud::ID, crate::xtra_stretch_view::ID];
        for id in ids { files_of(d.path(), id).iter().for_each(|f| std::fs::write(f, id).unwrap()); }
        // the switch went back on by itself, because its file could not be moved
        let all: HashMap<String, Saved> = ids.map(|id| (id.to_string(), known(d.path(), id, true, "now"))).into();
        let paks = ids.map(|id| files_of(d.path(), id)[0].clone());
        let unwanted = [ids[1].to_string()];
        let held = std::fs::File::options().read(true).share_mode(1).open(&paks[1]).unwrap();
        for _ in 0..2 {
            assert!(leave_out(d.path(), &all, "now", &unwanted, || Ok(())).is_err() && paks[1].exists(), "Rivals never starts with it in");
        }
        drop(held);
        leave_out(d.path(), &all, "now", &unwanted, || Ok(())).unwrap();
        assert!(paks[0].exists() && !paks[1].exists(), "the wanted one stays");
    }

    #[test]
    fn every_built_in_comes_out_again_and_the_game_is_as_it_was() {
        let d = tempfile::tempdir().unwrap();
        let (paks, new) = (d.path().join("Paks"), d.path().join("new"));
        let dir = paks.join("~mods").join(FOLDER);
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["pakchunk0-Windows.pak", "pakchunk0-Windows.utoc", "~mods/mine_9999999_P.pak"] { std::fs::write(paks.join(f), f).unwrap(); }
        let tree = || walkdir::WalkDir::new(&paks).into_iter().flatten().filter(|e| e.file_type().is_file()).map(|e| (e.path().to_path_buf(), std::fs::read(e.path()).unwrap())).collect::<std::collections::BTreeMap<_, _>>();
        let before = tree();
        let loads = |id: &str| files_of(&dir, id)[0].exists();
        for id in IDS {
            let make = || ["pak", "utoc", "ucas"].iter().for_each(|x| std::fs::write(new.with_extension(x), id).unwrap());
            // a failed build has nothing to put in
            assert!(place(&d.path().join("never-made"), &dir, id).is_err());
            assert_eq!(tree(), before, "{id}: a failed build");

            make();
            place(&new, &dir, id).unwrap();
            let on = tree();
            assert!(loads(id) && on.len() == before.len() + 3 && before.iter().all(|(p, b)| on.get(p) == Some(b)), "{id}: on adds its three files and changes none");
            park(&dir, id).unwrap();
            assert!(!loads(id), "{id}: off");
            unpark(&dir, id).unwrap();
            let saved = [(id.to_string(), Saved { on: true, built_for: Some("old".into()), ..Default::default() })].into();
            leave_out(&dir, &saved, "new", &[], || Ok(())).unwrap();
            assert!(!loads(id), "{id}: a game update");
            remove(&dir, id).unwrap();
            assert_eq!(tree(), before, "{id}: taken out");
        }
    }

    #[test]
    fn a_kept_build_waits_for_the_next_try() {
        let d = tempfile::tempdir().unwrap();
        let out = d.path().join("out").join(stem(SKIP_INTRO));
        std::fs::create_dir_all(out.parent().unwrap()).unwrap();
        for ext in ["pak", "utoc", "ucas"] {
            std::fs::write(out.with_extension(ext), ext).unwrap();
        }
        let pending = d.path().join("pending").join(SKIP_INTRO);
        keep(&out, &pending, SKIP_INTRO, "build|[]|opts", "12 startup logo videos turned off", &(None, 0)).unwrap();
        assert_eq!(std::fs::read_to_string(pending.join("made-for")).unwrap(), "build|[]|opts");
        assert_eq!(std::fs::read_to_string(pending.join(format!("{}.utoc", stem(SKIP_INTRO)))).unwrap(), "utoc");
        keep(&pending.join(stem(SKIP_INTRO)), &pending, SKIP_INTRO, "build|[]|opts", "x", &(None, 0)).unwrap();
        assert_eq!(std::fs::read_to_string(pending.join("summary")).unwrap(), "12 startup logo videos turned off", "the kept one is left as it is");
        assert!(keep(&d.path().join("missing").join("x"), &d.path().join("p2"), SKIP_INTRO, "k", "s", &(None, 0)).is_err(), "nothing to keep");
    }

    #[test]
    fn project_galacta_is_never_given_the_warning_screen() {
        use crate::xtra_container_write::{chunk_id, package_id, store_of, write, Chunk};
        let t = tempfile::tempdir().unwrap();
        let install = |name: &str| t.path().join(name).join("Paks/~mods");
        let build = |dir: &Path, stem: &str, files: &[&str]| {
            let p = crate::xtra_zen::tests::sample();
            let chunks: Vec<_> = files.iter().map(|f| Chunk { id: chunk_id(package_id(f), 1), path: Some(format!("{f}.uasset")), data: p.write().unwrap(), store: Some(store_of(&p).unwrap()) }).collect();
            std::fs::create_dir_all(dir).unwrap();
            write(&dir.join(format!("{stem}.utoc")), &chunks, &|_| None).unwrap();
            std::fs::write(dir.join(format!("{stem}.pak")), "pak").unwrap();
        };
        let galacta = |mods: &Path, on: bool| {
            let at = mods.join("Loader");
            std::fs::create_dir_all(&at).unwrap();
            std::fs::write(at.join("ProjectGalacta_9999999_P.utoc"), "UI/WBP_Galacta.uasset").unwrap();
            if on { std::fs::write(at.join("ProjectGalacta_9999999_P.pak"), "g").unwrap() } else { let _ = std::fs::remove_file(at.join("ProjectGalacta_9999999_P.pak")); }
        };
        let listed = |utoc: &Path| { let mut l: Vec<_> = crate::utoc_utils::list_raw(utoc).unwrap().iter().map(|f| f.rsplit('/').next().unwrap().to_string()).collect(); l.sort(); l };
        for (n, name) in stems(SKIP_INTRO).iter().enumerate() {
            let (with, without) = (install(&format!("With{n}")), install(&format!("Without{n}")));
            let (dir, other) = (with.join(FOLDER), without.join(FOLDER));
            for d in [&dir, &other] {
                build(d, name, &[LOGO, WARN]);
                assert_eq!(listed(&d.join(format!("{name}.utoc"))), ["MarvelLogoVideoTable.uasset", "WBP_Login_Panel_Warn.uasset"]);
            }
            let mut s = known(&dir, SKIP_INTRO, true, "b1");
            s.folders.extend(known(&other, SKIP_INTRO, true, "b1").folders);
            let all: HashMap<String, Saved> = [(SKIP_INTRO.to_string(), s.clone())].into();
            assert!(view(SKIP_INTRO, &s, &dir, "b1").current && outdated(&dir, &all, "b1", &[]).is_empty(), "no Project Galacta");
            galacta(&with, false);
            assert!(view(SKIP_INTRO, &s, &dir, "b1").current, "Project Galacta is off");

            galacta(&with, true);
            let v = view(SKIP_INTRO, &s, &dir, "b1");
            assert!(v.on && !v.current && !v.ready && !v.active && !v.gave_up && !v.game_changed, "on, and made again");
            assert!(view(SKIP_INTRO, &s, &other, "b1").current, "the other install has no Project Galacta");
            leave_out(&dir, &all, "b1", &[], || Ok(())).unwrap();
            assert!(active(&dir, SKIP_INTRO).is_empty(), "not in the game before it is made again");
            let off = here(SKIP_INTRO, &s, &dir);
            assert!(!fits(SKIP_INTRO, &off, "b1") && !view(SKIP_INTRO, &s, &dir, "b1").ready, "the set-aside files never go back in");

            let made = t.path().join("made");
            build(&made, "new", &[LOGO]);
            assert_eq!(listed(&made.join("new.utoc")), ["MarvelLogoVideoTable.uasset"]);
            place(&made.join("new"), &dir, SKIP_INTRO).unwrap();
            let s = known(&dir, SKIP_INTRO, true, "b1");
            assert!(view(SKIP_INTRO, &s, &dir, "b1").current && outdated(&dir, &[(SKIP_INTRO.to_string(), s.clone())].into(), "b1", &[]).is_empty());
            std::fs::write(&files_of(&dir, SKIP_INTRO)[1], "damaged").unwrap();
            assert!(!view(SKIP_INTRO, &known(&dir, SKIP_INTRO, true, "b1"), &dir, "b1").current, "one that cannot be listed may hold it");
            galacta(&with, false);
        }
        let dir = install("With0").join(FOLDER);
        assert!(!no_warning(SKIP_INTRO, &dir));
        galacta(&install("With0"), true);
        assert!(no_warning(SKIP_INTRO, &dir) && !IDS.iter().any(|id| *id != SKIP_INTRO && no_warning(id, &dir)));
        assert_ne!(made_for(SKIP_INTRO, "b1", true), made_for(SKIP_INTRO, "b1", false), "a waiting build of the other kind is not put in");
        assert_eq!((intro_files(true), intro_files(false)), (vec![LOGO.to_string()], vec![LOGO.to_string(), WARN.to_string()]));

        build(&t.path().join("made"), "both", &[LOGO, WARN]);
        let (new, both) = (t.path().join("made/new.utoc"), t.path().join("made/both.utoc"));
        assert!(goes_in(SKIP_INTRO, &dir, true, &new).is_ok() && goes_in(SKIP_INTRO, &dir, false, &both).is_err());
        assert!(goes_in(SKIP_INTRO, &dir, true, &both).is_err(), "a finished build is looked into, not trusted");
        for (from, waits) in [(&new, true), (&both, false)] {
            let pending = t.path().join("pending");
            std::fs::create_dir_all(&pending).unwrap();
            for ext in ["pak", "utoc", "ucas"] { std::fs::copy(from.with_extension(ext), pending.join(format!("{}.{ext}", stem(SKIP_INTRO)))).unwrap(); }
            std::fs::write(pending.join("summary"), "12 off").unwrap();
            std::fs::write(pending.join("made-for"), "key").unwrap();
            assert_eq!(kept(SKIP_INTRO, &dir, &pending, true, "key").is_some(), waits, "one that never goes in is made again");
            assert!(kept(SKIP_INTRO, &dir, &pending, true, "other key").is_none());
        }

        place(&t.path().join("made/new"), &dir, SKIP_INTRO).unwrap();
        let mut s = known(&dir, SKIP_INTRO, true, "b1");
        s.folders.values_mut().for_each(|f| f.bare = true);
        assert!(view(SKIP_INTRO, &s, &dir, "b1").current);
        galacta(&install("With0"), false);
        assert!(goes_in(SKIP_INTRO, &dir, false, &both).is_ok(), "no Project Galacta");
        let v = view(SKIP_INTRO, &s, &dir, "b1");
        assert!(!v.current && !v.ready && v.active, "Project Galacta is gone: made again with the warning skipped, and in use until then");
        assert!(outdated(&dir, &[(SKIP_INTRO.to_string(), s.clone())].into(), "b1", &[]).is_empty(), "a launch keeps it");
    }

    #[cfg(windows)]
    #[test]
    fn a_work_folder_that_cannot_be_emptied_is_an_error() {
        use std::os::windows::fs::OpenOptionsExt;
        let t = tempfile::tempdir().unwrap();
        let (work, left) = (t.path().join("work"), t.path().join("work/mod/left.uasset"));
        std::fs::create_dir_all(left.parent().unwrap()).unwrap();
        std::fs::write(&left, "left").unwrap();
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(&left).unwrap();
        assert!(empty(&work).is_err(), "a file of the last build is still in it");
        drop(held);
        empty(&work).unwrap();
        assert_eq!(std::fs::read_dir(&work).unwrap().count(), 0);
        empty(&t.path().join("new")).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_build_that_cannot_be_put_on_record_waits_for_the_switch() {
        use std::os::windows::fs::OpenOptionsExt;
        let (t, id) = (tempfile::tempdir().unwrap(), crate::xtra_mvp::ID);
        let (store, dir) = (t.path().join("repakxtra-builtins.json"), t.path().join(FOLDER));
        update_in(&store, |all| { all.insert(id.into(), Saved { on: true, ..Default::default() }); }).unwrap();
        let (key, now) = (failed_key(id, "save-b1", false), || view(id, &read_state(&store).unwrap()[id], &dir, "save-b1"));
        let record = || update_in(&store, |all| all.get_mut(id).unwrap().built_for = Some("save-b1".into()));
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(&store).unwrap();
        assert!(ended(key.clone(), false, Ok(()), record()).is_err());
        let v = now();
        assert!(v.on && !v.current && v.gave_up && v.error.is_some(), "its own files moving would start it over, without an end");
        try_again(id);
        assert!(!now().gave_up, "the switch tries again");
        ended(key.clone(), true, Err("The game is open".into()), record()).unwrap_err();
        assert!(!now().gave_up, "one the game kept out goes in once the game closes");
        drop(held);
        ended(key.clone(), false, Err("Could not pack".into()), record()).unwrap_err();
        assert!(now().gave_up);
        let old = Saved { on: true, error: Some("Not active yet.".into()), ..Default::default() };
        assert_eq!(view(id, &old, &dir, "save-b1").error.as_deref(), Some("Could not pack"), "an older saved error does not hide why it stopped");
        ended(key, false, Ok(()), record()).unwrap();
        assert!(!now().gave_up);
    }

    /// How long one look at Skip startup logos takes in a folder with many mods.
    #[test]
    #[ignore = "reads RX_MODS, a ~mods folder with the built-in in it"]
    fn view_time_real() {
        let dir = PathBuf::from(std::env::var("RX_MODS").expect("RX_MODS")).join(FOLDER);
        let s = known(&dir, SKIP_INTRO, true, "b1");
        for _ in 0..4 {
            let (at, v) = (std::time::Instant::now(), view(SKIP_INTRO, &s, &dir, "b1"));
            println!("R view {:.2} ms, ready {}, holds the warning {}, Project Galacta on {}", at.elapsed().as_secs_f64() * 1e3, v.ready, holds_warning(&files_of(&dir, SKIP_INTRO)[1]), no_warning(SKIP_INTRO, &dir));
        }
    }

    /// UAssetTool made the warning screen here before, and it stays out of a build that goes without it.
    #[test]
    #[ignore = "reads REPAKXTRA_PAKS and runs UAssetTool"]
    fn the_tool_packs_only_this_build() {
        let paks = PathBuf::from(std::env::var("REPAKXTRA_PAKS").expect("REPAKXTRA_PAKS"));
        let (rt, t) = (tokio::runtime::Runtime::new().unwrap(), tempfile::tempdir().unwrap());
        for bare in [false, true] {
            let out = t.path().join("out").join(stem(SKIP_INTRO));
            std::fs::create_dir_all(out.parent().unwrap()).unwrap();
            rt.block_on(async {
                let usmap = usmap().await.unwrap();
                ensure_vfx_uat_session(Path::new(".")).await.unwrap();
                make_with_tool(Path::new("."), &usmap, SKIP_INTRO, bare, &paks, t.path(), &out).await.unwrap();
            });
            let files = crate::utoc_utils::list_raw(&out.with_extension("utoc")).unwrap();
            println!("R without the warning {bare}: {files:?}");
            assert!(files.iter().any(|f| f.contains("MarvelLogoVideoTable")));
            assert_eq!(holds_warning(&out.with_extension("utoc")), !bare);
        }
    }

    #[test]
    fn a_failed_build_waits_for_a_new_game() {
        let (id, s) = (crate::xtra_attack_defend::ID, Saved { on: true, error: Some("Could not pack".into()), ..Default::default() });
        let dir = Path::new("nowhere");
        assert!(!view(id, &s, dir, "b1").gave_up, "not failed in this run yet");
        FAILED.lock().unwrap().push((failed_key(id, "b1", false), "Could not pack".into()));
        assert!(view(id, &s, dir, "b1").gave_up);
        assert!(!view(id, &s, dir, "b2").gave_up, "a game update tries again");
        try_again(id);
        assert!(!view(id, &s, dir, "b1").gave_up, "switched on again: it builds");
    }

    /// Every mod in RX_MODS with the hero skin table names the same hero by both routes, and the game's table has the tool's rows, alike where the tool's are.
    #[test]
    #[ignore = "reads RX_MODS and RX_PAKS with RX_MI_USMAP, and needs UAssetTool and the settings of a profile"]
    fn the_hero_of_a_skin_table_mod_is_the_tools() {
        let var = |k: &str| PathBuf::from(std::env::var(k).expect(k));
        let (paks, usmap) = (var("RX_PAKS"), var("RX_MI_USMAP"));
        let rt = tokio::runtime::Runtime::new().unwrap();
        let mut count = 0;
        for utoc in std::fs::read_dir(var("RX_MODS")).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "utoc")) {
            if !crate::utoc_utils::try_read_utoc(&utoc).is_ok_and(|l| l.iter().any(|f| f.file_path.contains("MarvelHeroSkinTable"))) { continue }
            std::env::set_var(crate::xtra_native_route::SWITCH, "0");
            let tool = rt.block_on(table_hero(&utoc.to_string_lossy(), &paks)).unwrap();
            let t = std::time::Instant::now();
            let here = heroes_of(&utoc, &paks, &usmap).unwrap();
            eprintln!("{}: the tool {tool:?}, here {here:?} in {:.2} s", utoc.display(), t.elapsed().as_secs_f32());
            assert_eq!(tool.as_deref(), (here.len() == 1).then(|| here[0].as_str()));
            count += 1;
        }
        assert!(count > 0);
        let json = std::fs::read_dir(std::env::temp_dir().join("repak-x").join("xskinhero")).unwrap().flatten().map(|e| e.path().join("json").join(format!("{SKIN}.json"))).find(|p| p.is_file()).unwrap();
        let json = read_json(&json).unwrap();
        let tool: HashMap<String, Value> = json["Exports"][0]["Table"]["Data"].as_array().unwrap().iter().map(|r| (r["Name"].as_str().unwrap().into(), r["Value"].clone())).collect();
        let key = crate::xtra_iostore_read::aes_key();
        let bytes = crate::xtra_iostore_read::Index::stock(&paks, &key).unwrap().package(&crate::xtra_ko::game_path(SKIN), &key).unwrap();
        let now = crate::xtra_update_types::Layouts::load(&usmap, &crate::xtra_native_route::natives(&paks, &key).unwrap()).unwrap();
        let here = crate::xtra_update_tables::rows_of(&bytes, &now).unwrap();
        let sorted = |mut k: Vec<String>| { k.sort(); k };
        assert_eq!(sorted(here.keys().cloned().collect()), sorted(tool.keys().cloned().collect()));
        for a in here.keys() {
            for b in here.keys() { assert_eq!(here[a] == here[b], tool[a] == tool[b], "{a} and {b}") }
        }
        eprintln!("{count} mods, {} rows of the game's", here.len());
    }

    /// builds the built-ins from the installed game into temp: needs UAssetTool.dll beside the test binary and REPAKXTRA_PAKS set
    #[test]
    #[ignore]
    fn builtins_real() {
        let paks = PathBuf::from(std::env::var("REPAKXTRA_PAKS").expect("REPAKXTRA_PAKS"));
        let rt = tokio::runtime::Runtime::new().unwrap();
        let only = std::env::var("REPAKXTRA_BUILTIN").ok();
        let bare = std::env::var_os("REPAKXTRA_NO_WARNING").is_some();
        for id in IDS.iter().filter(|id| only.as_deref().is_none_or(|o| o == **id)) {
            let work = std::env::temp_dir().join("repak-x").join("xbuiltin-test").join(id);
            let _ = std::fs::remove_dir_all(&work);
            std::fs::create_dir_all(work.join("out")).unwrap();
            let out = work.join("out").join(stem(id));
            let started = std::time::Instant::now();
            let made = rt.block_on(make(Ok(PathBuf::from(".")), id, bare && *id == SKIP_INTRO, &paks, &work, &out));
            println!("{id}: {made:?} in {:.3}s -> {}", started.elapsed().as_secs_f32(), out.display());
            assert!(made.is_ok() && out.with_extension("utoc").exists());
            let files = crate::utoc_utils::list_raw(&out.with_extension("utoc")).unwrap();
            println!("{} files, starting with {:#?}", files.len(), &files[..files.len().min(4)]);
            if *id == SKIP_INTRO { assert!(files.iter().any(|f| f.contains("MarvelLogoVideoTable"))); assert_eq!(files.iter().any(|f| f.contains("WBP_Login_Panel_Warn")), !bare); }
        }
    }
}
