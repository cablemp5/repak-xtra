//! repakxtra: mods that will not work in the installed game version (custom/brokenMods.ts shows them).
//! Two checks, both from files alone:
//! - broken: every game asset the mod replaces is gone from the game (an update renamed or removed it), so the mod
//!   changes nothing. The game's own asset list is read once per game build, saved, and kept in memory.
//! - vfx: a mod whose materials a check found built for an older game (xtra_vfx_check.rs), or whose Niagara files are in
//!   an older layout (xtra_niagara.rs). Its effects can look wrong or crash the game until the Mod Updater rebuilds it.
//! - risky: a Blueprint mod whose game classes the last game update changed (on or off: the warning matters before it goes
//!   on), as xtra_layout.rs found by comparing them with the game's, a mesh with bones its rebuilt skeleton lacks
//!   (xtra_mesh.rs).
//! A badge only ever comes from what a check found, never from a guess a later check could take back (a mod older than
//! the game update, say): those made badges appear and vanish in the Library (cable's rule). Until a mod is checked it
//! has no badge.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::xtra_bundle::companion;
use crate::xtra_vfx_check::selected_toc;
use crate::xtra_crash::asset_key;
use crate::AppState;

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Verdict {
    pub(crate) path: String,
    /// "broken" or "risky"
    pub(crate) kind: &'static str,
    reason: String,
    /// For "vfx": its Niagara files (systems, emitters, curve atlases) the update rewrote. The VFX Updater cannot rebuild
    /// them, so it leaves them out and the update is partial
    #[serde(skip_serializing_if = "is_zero")]
    stale_niagara: usize,
    /// For "vfx": how many of the files the VFX Updater decodes a patch newer than the saved USMAP rewrote. While it is
    /// not 0 the update waits for the USMAP of the installed build (changed_since_usmap)
    #[serde(skip_serializing_if = "is_zero")]
    usmap_wait: usize,
    /// For "risky": nothing the Mod Updater does fixes it (a mesh with bones its skeleton lacks), so it turns the mod
    /// off rather than rebuild its materials and call it safe
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    off_only: bool,
    /// repakxtra: its own files prove the game can crash (an older layout, a class an update left out), set where the
    /// verdict is made: on a mod the Mod Updater never touches it reads as May crash with Turn off only (hand_out)
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    crash: bool,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// A Niagara system, emitter or curve atlas, by its name (pipeline.ts NIAGARA_BY_NAME).
fn is_niagara(key: &str) -> bool {
    let name = key.rsplit('/').next().unwrap_or(key);
    ["ns_", "ne_", "curveatlas_"].iter().any(|p| name.starts_with(p))
}

/// An Animation Blueprint, by its name. shortcut: ABP_ names only, list classes (xtra_uat_cli::classes) if a mod ever
/// names one otherwise.
fn is_anim_blueprint(key: &str) -> bool {
    key.rsplit('/').next().unwrap_or(key).starts_with("abp_")
}

/// An encrypted mod's reason (brokenMods.ts ENCRYPTED reads its start, to drop it while Keep mods encrypted is on).
pub(crate) const ENCRYPTED: &str = "Encrypted: the game's Season 11 check cannot read its file list, so it reports the mod, and Project Galacta skips it. The Mod Updater decrypts it, or turn on Keep mods encrypted in its Advanced to leave it as it is.";

/// An animation or montage (an emote's), by where it sits or its montage name. shortcut: by path and name, list
/// classes (xtra_uat_cli::classes) if a mod ever keeps one elsewhere under another name.
pub(crate) fn is_animation(key: &str) -> bool {
    !is_anim_blueprint(key) && (key.contains("/animations/") || key.ends_with("_mt"))
}

/// The game build that inserted properties into material instances' overrides (xtra_mi_layout.rs): one cooked before
/// it crashes the game when it overrides a later property (scripts/usmap-diff.py lists what each patch moved).
const MATERIAL_LAYOUT_BUILD: u64 = 3984769;

fn is_material_instance(key: &str) -> bool {
    key.rsplit('/').next().unwrap_or(key).starts_with("mi_")
}

/// A mod's material instances (match_key), by class where the name does not tell. Most are MI_<name>, but 407 of the
/// 144,420 material instances the layout patch rewrote are not (M_Herodetail_BlackBG_1030, PP_Sceen_Effect_Dying_Ins:
/// 117 of them UI materials), and a copy cooked before it crashes the game all the same. So a mod with another package
/// that patch or a later one rewrote has its container listed with classes (xtra_uat_cli::classes, about 0.3 s), once
/// per file. Also whether that is all of them: false when the listing was needed but could not be read (no command line,
/// a failed listing, classes it could not name), so only the MI_ names are in, and the caller must not call it clean.
pub(crate) fn material_instances(paks: &Path, utoc: &Path, files: &[String]) -> (Vec<String>, bool) {
    material_instances_until(paks, utoc, files, &|| false).unwrap_or_default()
}

/// material_instances for a scan in the background: None when `stop` ended the listing it needed.
pub(crate) fn material_instances_until(paks: &Path, utoc: &Path, files: &[String], stop: &dyn Fn() -> bool) -> Option<(Vec<String>, bool)> {
    material_instances_by(asset_builds(paks).as_deref(), files, || crate::xtra_uat_cli::listing_until(utoc, paks, stop))
}

/// The same by the game's `builds`, and a listing asked for only when the names do not tell.
pub(crate) fn material_instances_by(builds: Option<&AssetBuilds>, files: &[String], list: impl FnOnce() -> Option<Option<crate::xtra_uat_cli::Listing>>) -> Option<(Vec<String>, bool)> {
    let keys: Vec<String> = files.iter().filter(|f| is_package(f)).map(|f| match_key(f)).collect();
    let mut out: Vec<String> = keys.iter().filter(|k| is_material_instance(k)).cloned().collect();
    let rewritten = builds.is_some_and(|b| {
        // textures, meshes and Niagara files are never material instances
        let other = |k: &str| ["t_", "sk_", "sm_", "ns_", "ne_"].iter().any(|p| k.rsplit('/').next().unwrap_or(k).starts_with(p));
        keys.iter().any(|k| !is_material_instance(k) && !other(k) && b.by_package.get(k).is_some_and(|cl| *cl >= MATERIAL_LAYOUT_BUILD))
    });
    let listed = if rewritten { list()?.and_then(told).map(|l| l.into_iter().filter(|k| !k.starts_with('!')).collect()) } else { Some(Vec::new()) };
    let complete = listed.is_some();
    out.extend(listed.unwrap_or_default());
    out.sort();
    out.dedup();
    Some((out, complete))
}

/// The packages of `utoc` this game cannot load as they are, (damaged, moved, stale) counts (xtra_uat_cli::Listing):
/// an export an earlier update left without its class, a game class a game update moved to another script package, and
/// a game class the game no longer has where its own copy of the package names one it has (uassettool-patches 0027).
/// None when the container could not be listed.
fn marks_in(l: Vec<String>) -> Option<Marks> {
    let n = |mark: &str| l.iter().filter(|k| k.starts_with(&format!("!{mark}:"))).count();
    // "moved-unsure" (0029): moved, as main's tool said it, whose stale check could not be made. Never in a kept listing
    Some((n("damaged"), n("moved") + n("moved-unsure"), n("stale")))
}
/// (damaged, moved, stale) package counts, see marks_in
type Marks = (usize, usize, usize);

/// The material instances of a container's listing by their class, and its marked packages as "!<mark>:<key>".
fn told(listed: Vec<(String, String, String)>) -> Option<Vec<String>> {
    // a class it could not name (no script objects): not known, and asked again next time. An unsure stale check is read
    // (moved-unsure counts as moved, as main's tool said), only never kept (xtra_uat_cli::named)
    if !crate::xtra_uat_cli::classes_named(&listed) {
        return None;
    }
    let found: Vec<String> = listed.iter().filter(|(_, c, _)| c.starts_with("MaterialInstance")).map(|(p, _, _)| match_key(p))
        .chain(listed.iter().filter(|(_, _, mark)| !mark.is_empty()).map(|(p, _, mark)| format!("!{mark}:{}", match_key(p))))
        .collect();
    Some(found)
}

/// Whether the mod's listing for this game shows packages it cannot load that the Mod Updater repairs, with no stale one beside them (refused).
pub(crate) fn is_marked(l: &crate::xtra_uat_cli::Listing) -> bool {
    l.iter().any(|(_, _, mark)| mark == "damaged" || mark == "moved") && !l.iter().any(|(_, _, mark)| mark == "stale")
}

/// A mod's class marks as last found while the app ran: the file they are of, the game build, and the marks (None: it
/// could not be listed). A listing that has to wait (Pause, the game) leaves these in place, so a badge stays.
type Found = (Stamp, String, Option<Marks>);
type Stamp = Option<crate::xtra_uat_cli::Files>;
static MARKS: Mutex<Option<HashMap<PathBuf, Found>>> = Mutex::new(None);
/// The mods whose listing in this game names not every class, and when that was found: the same again while the app runs, until a Scan.
static UNNAMED: std::sync::LazyLock<Mutex<HashMap<(PathBuf, Stamp, String), Option<crate::xtra_uat_cli::Listing>>>> = std::sync::LazyLock::new(Default::default);

fn repeated_partial(key: (PathBuf, Stamp, String), rows: &crate::xtra_uat_cli::Listing) -> bool {
    let mut seen = UNNAMED.lock().unwrap_or_else(|e| e.into_inner());
    if !partial_classes(rows) {
        seen.remove(&key);
        return false;
    }
    match seen.get(&key) {
        Some(None) => false,
        Some(Some(previous)) if previous == rows => { seen.insert(key, None); true }
        _ => { seen.insert(key, Some(rows.clone())); false }
    }
}

pub(crate) fn partial_classes(rows: &[(String, String, String)]) -> bool {
    let mut known = false;
    let mut unknown = false;
    for (_, class, mark) in rows {
        if mark.ends_with("unsure") || class.is_empty() { return false; }
        if mark.is_empty() {
            if class.eq_ignore_ascii_case("unknown") { unknown = true; }
            else if !class.to_ascii_lowercase().contains("unknown") { known = true; }
        }
    }
    known && unknown
}
/// The mods whose class listing waits: the scan is not done until they are read (xtra_vfx.rs xtra_scan_stopped).
static MARKS_LEFT: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
/// One pass over the listings at a time: the Library's and the Mod Updater's checks at once would list everything twice.
static READING: (Mutex<bool>, std::sync::Condvar) = (Mutex::new(false), std::sync::Condvar::new());

/// The listings are the holder's until it is dropped.
pub(crate) struct Listings(());

impl Drop for Listings {
    fn drop(&mut self) {
        *READING.0.lock().unwrap_or_else(|e| e.into_inner()) = false;
        READING.1.notify_one();
    }
}

/// Keeps every other reader off the listings while held. None: `stop` said so, before it or while another held them.
pub(crate) fn hold_listings(stop: &dyn Fn() -> bool) -> Option<Listings> {
    let mut held = READING.0.lock().unwrap_or_else(|e| e.into_inner());
    while !stop() {
        if !*held {
            *held = true;
            return Some(Listings(()));
        }
        held = READING.1.wait_timeout(held, std::time::Duration::from_millis(25)).unwrap_or_else(|e| e.into_inner()).0;
    }
    None
}

/// `marked` without the stale counts of the `disputed` mods (checked_key): the game still has those classes. Their other marks stay.
fn without_disputed(mut marked: HashMap<PathBuf, Marks>, disputed: &HashSet<String>) -> HashMap<PathBuf, Marks> {
    marked.iter_mut().filter(|(u, _)| disputed.contains(&checked_key(u))).for_each(|(_, m)| m.2 = 0);
    marked
}

pub(crate) fn marks_left() -> bool {
    // whole, so it can be read: one whose .ucas is gone for good is no work left
    MARKS_LEFT.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|u| crate::xtra_uat_cli::files_of(u).is_some())
}

/// `read` on each of `todo`, LISTERS at a time, asking `may_run` before each: None for one it did not get to, or that was
/// stopped while it read (`read` answers None).
fn read_marks<M: Send>(todo: &[&PathBuf], may_run: impl Fn() -> bool + Sync, read: impl Fn(usize, &Path) -> Option<M> + Sync) -> Vec<Option<M>> {
    use rayon::prelude::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
    let (stopped, at) = (AtomicBool::new(false), AtomicUsize::new(0));
    let each = |u: &&PathBuf| {
        if stopped.load(Relaxed) || !may_run() {
            stopped.store(true, Relaxed);
            return None;
        }
        read(at.fetch_add(1, Relaxed), u)
    };
    match rayon::ThreadPoolBuilder::new().num_threads(crate::xtra_uat_cli::LISTERS).build() {
        Ok(pool) => pool.install(|| todo.par_iter().with_max_len(1).map(each).collect()),
        Err(_) => todo.iter().map(each).collect(),
    }
}

/// The class marks of the mods at `utocs` (their .utoc), read once per file (about half a second each) and saved
/// (xtra_uat_cli.rs). One that has to wait keeps the marks found before for the same file. `unread`: no marks are known
/// at all, so no verdict can be given for it yet. `asked`: every mod of this check, `mods_dir`: the library, whose waiting
/// mods keep the scan open.
fn class_marks_of(app: Option<&tauri::AppHandle>, paks: &Path, mods_dir: &Path, (game, build): (&str, &str), asked: &[PathBuf], utocs: &[PathBuf], stop: &(dyn Fn() -> bool + Sync)) -> (HashMap<PathBuf, Marks>, HashSet<PathBuf>) {
    use rayon::prelude::*;
    let _one = hold_listings(&|| false);
    let files = || -> Vec<Stamp> { utocs.par_iter().map(|u| crate::xtra_uat_cli::files_of(u)).collect() };
    let before = files();
    let saved: Vec<Option<Option<Marks>>> = utocs.par_iter().zip(&before).map(|(u, files)| {
        crate::xtra_uat_cli::saved_for_game(u, files.clone()?, game).map(|l| told(l).and_then(marks_in))
    }).collect();
    let todo: Vec<&PathBuf> = utocs.iter().zip(&saved).filter(|(_, s)| s.is_none()).map(|(u, _)| u).collect();
    let mut read = read_marks(&todo, || { crate::xtra_vfx::yield_to_preview(&|| stop() || crate::xtra_vfx::stopping()); !stop() && crate::xtra_vfx::background_may_run() }, |at, u| {
        if let Some(app) = app { scan_progress(app, "classes", at, todo.len(), u); }
        let at = crate::xtra_uat_cli::files_of(u);
        let read = crate::xtra_uat_cli::listing_until(u, paks, &|| stop() || !crate::xtra_vfx::background_may_run())?;
        // Feed every completed listing through the reset, even if no class could be named.
        if let Some(rows) = read.as_ref() {
            if repeated_partial((u.to_path_buf(), at.clone(), build.to_string()), rows) && at == crate::xtra_uat_cli::files_of(u) && crate::xtra_vfx::build_hash(paks).as_deref() == Some(build) {
                if let Some(files) = at { crate::xtra_uat_cli::remember_partial(u, build, files, rows); }
            }
        }
        Some(read.and_then(told).and_then(marks_in))
    })
    .into_iter();
    let now: Vec<Read> = utocs.iter().zip(saved).zip(before).zip(files()).map(|(((u, s), before), after)| Read { utoc: u, marks: s.or_else(|| read.next().flatten()), before, after }).collect();
    let mut known = MARKS.lock().unwrap_or_else(|e| e.into_inner());
    let mut left = MARKS_LEFT.lock().unwrap_or_else(|e| e.into_inner());
    let (out, unread, waits) = settle_marks(known.get_or_insert_default(), game, now);
    still_left(&mut left, mods_dir, asked, waits);
    (out, unread)
}

/// What keeps the scan open after a check of `asked`: what waits now, and what waited before that it did not ask about.
/// Only in this library (another install's come up when it is picked again), never a file chosen from elsewhere.
fn still_left(left: &mut Vec<PathBuf>, mods_dir: &Path, asked: &[PathBuf], waits: Vec<PathBuf>) {
    let asked: HashSet<&PathBuf> = asked.iter().collect();
    left.retain(|u| !asked.contains(u));
    left.extend(waits);
    left.retain(|u| u.starts_with(mods_dir));
}

/// One mod's listing: its marks (None: not read), and its files before and after.
struct Read<'a> {
    utoc: &'a PathBuf,
    marks: Option<Option<Marks>>,
    before: Stamp,
    after: Stamp,
}

/// What class_marks_of answers from what was read `now` and what is `known` from before, which it updates: (the marks, the
/// ones with no marks at all, the ones to read again). Nothing is said of one that was replaced meanwhile, neither what was
/// read nor what was found in the file before it: the next check reads it.
fn settle_marks(known: &mut HashMap<PathBuf, Found>, game: &str, now: Vec<Read>) -> (HashMap<PathBuf, Marks>, HashSet<PathBuf>, Vec<PathBuf>) {
    let (mut out, mut unread, mut waits) = (HashMap::new(), HashSet::new(), Vec::new());
    for Read { utoc: u, marks, before, after: at } in now {
        if before.is_none() && at.is_none() {
            // its .ucas is not there now (a swap has it aside, a copy is under way): what was found stays, and with nothing
            // found nothing is said until it is there again (marks_left)
            match known.get(u).and_then(|k| k.2) {
                Some(m) => { out.insert(u.clone(), m); }
                None => { unread.insert(u.clone()); waits.push(u.clone()); }
            }
            continue;
        }
        match marks.filter(|_| before == at) {
            Some(m) => {
                // one that failed this time leaves what was found in the same file
                let m = m.or_else(|| known.get(u).filter(|k| k.0 == at).and_then(|k| k.2));
                known.insert(u.clone(), (at, game.to_string(), m));
                out.extend(m.map(|m| (u.clone(), m)));
            }
            None => match known.get(u).filter(|k| k.0 == at) {
                // could not be listed in this same game: tried again by the next check, but no work left to wait for
                Some((_, g, None)) if g == game => {}
                before => {
                    waits.push(u.clone());
                    match before.and_then(|k| k.2) {
                        Some(m) => { out.insert(u.clone(), m); }
                        None => { unread.insert(u.clone()); }
                    }
                }
            },
        }
    }
    (out, unread, waits)
}

/// The game's Paks folder above a mods folder (~mods, or a subfolder of it).
pub(crate) fn paks_dir(mods_dir: &Path) -> Option<PathBuf> {
    mods_dir.ancestors().find(|p| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("Paks"))).map(Path::to_path_buf)
}

/// A container name the game ships (pakchunk0-Windows, pakchunkVFX-Windows, Patch_-Windows_1.1.3962284_P, global), not
/// a loader or mod an older install put directly in Paks.
pub(crate) fn is_game_container(file_name: &str) -> bool {
    let n = file_name.to_ascii_lowercase();
    n.ends_with(".utoc") && (n.starts_with("pakchunk") || n.starts_with("patch_") || n == "global.utoc")
}

/// The game's own containers (the game's .utoc files directly in Paks, never the mods below it or beside it): path,
/// .utoc size, and when it was written (settled: the time it was first seen with these sizes).
pub(crate) fn game_containers(paks: &Path) -> Vec<(PathBuf, u64, u64)> {
    let named: Vec<_> = std::fs::read_dir(paks)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| is_game_container(&n.to_string_lossy())))
        .collect();
    let found = crate::xtra_scan_pass::look(&named, |p| {
        let m = std::fs::metadata(p).ok()?;
        let at = m.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs();
        let ucas = std::fs::metadata(p.with_extension("ucas")).map_or(0, |m| m.len());
        Some((p.clone(), m.len(), ucas, at))
    });
    settled(found.into_iter().flatten().collect())
}

/// game_containers from a generation just read (xtra_iostore_read::game_generation), which has the same facts.
pub(crate) fn containers_of(generation: &[(PathBuf, Vec<(u64, u64)>)]) -> Vec<(PathBuf, u64, u64)> {
    settled(generation.iter().filter_map(|(p, parts)| Some((p.clone(), parts.first()?.0, parts.get(1)?.0, parts[0].1 / 1_000_000_000))).collect())
}

#[allow(unused_mut)]
fn settled(mut found: Vec<(PathBuf, u64, u64, u64)>) -> Vec<(PathBuf, u64, u64)> {
    // tests build containers in temp folders: never in the app's own store
    #[cfg(not(test))]
    settle_saved(&mut found);
    let mut out: Vec<_> = found.into_iter().map(|(p, len, _, at)| (p, len, at)).collect();
    out.sort();
    out
}

/// A Steam "verify files" or a copy can rewrite a container's time with nothing in it changed, and every check reads that
/// time as a game update: the asset list read again, every mod checked again, current VFX mods flagged. So a container
/// keeps the time it was first seen with while its .utoc and .ucas sizes stay the same. `known`: full path -> (utoc
/// size, ucas size, time). True when `known` changed. Pure.
/// shortcut: sizes stand in for content, so an update that rewrote a container to the exact same two sizes would be
/// missed. Hash the .utoc (a few MB) if one ever does.
fn settle(found: &mut [(PathBuf, u64, u64, u64)], known: &mut HashMap<String, (u64, u64, u64)>) -> bool {
    let mut changed = false;
    for (p, utoc, ucas, at) in found.iter_mut() {
        let key = checked_key(p);
        match known.get(&key) {
            Some(&(u, c, first)) if u == *utoc && c == *ucas => *at = first,
            _ => {
                known.insert(key, (*utoc, *ucas, *at));
                changed = true;
            }
        }
    }
    changed
}

#[cfg(not(test))]
fn settle_saved(found: &mut [(PathBuf, u64, u64, u64)]) {
    static KNOWN: Mutex<Option<HashMap<String, (u64, u64, u64)>>> = Mutex::new(None);
    let file = crate::app_dir().join("repakxtra-game-containers.json");
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    let known = known.get_or_insert_with(|| std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default());
    if settle(found, known) {
        let tmp = file.with_extension("json.tmp");
        if let Err(e) = std::fs::write(&tmp, serde_json::to_string(&*known).unwrap_or_default()).and_then(|_| std::fs::rename(&tmp, &file)) {
            log::warn!("[broken] could not save the container times: {e}");
        }
    }
}

/// build_key of `paks`'s containers for the game's asset list: one that is there and could not be looked at (locked, no rights)
/// is not among `containers`, and the list without it is never taken for the one with every container, nor saved. With each
/// container's generation (gen_of): build_key keeps a settled date while the sizes stay, so a same-size rewrite or a .ucas
/// alone changing would otherwise find the list in memory still current.
fn list_key(paks: &Path, containers: &[(PathBuf, u64, u64)]) -> (String, bool) {
    key_of(paks, containers, containers.iter().map(|c| gen_of(&c.0)))
}

fn key_of(paks: &Path, containers: &[(PathBuf, u64, u64)], parts: impl Iterator<Item = u64>) -> (String, bool) {
    let whole = container_count(paks) == Some(containers.len());
    let gens: String = parts.map(|g| format!("|{g:x}")).collect();
    (if whole { format!("{}#{gens}", build_key(containers)) } else { format!("{}#{gens}|gap", build_key(containers)) }, whole)
}

// One fresh pass supplies both the settled dates and all partition stamps, in the list's path order.
fn current_key(paks: &Path) -> String {
    let Ok(mut files) = crate::xtra_iostore_read::game_generation(paks, true) else {
        return list_key(paks, &game_containers(paks)).0;
    };
    files.sort_by(|a, b| a.0.cmp(&b.0));
    key_of(paks, &containers_of(&files), files.iter().map(|(_, parts)| parts_key(parts))).0
}

fn parts_key(parts: &[(u64, u64)]) -> u64 {
    fnv(&parts.iter().flat_map(|(len, at)| [*len, *at]).flat_map(u64::to_le_bytes).collect::<Vec<u8>>()).max(1)
}

/// The generation of a container and each payload partition, zero if incomplete.
pub(crate) fn gen_of(utoc: &Path) -> u64 {
    crate::xtra_iostore_read::generation(utoc).map_or(0, |g| parts_key(&g))
}

/// Names, sizes and dates of the containers: changes whenever an update rewrites one.
pub(crate) fn build_key(containers: &[(PathBuf, u64, u64)]) -> String {
    containers
        .iter()
        .map(|(p, len, at)| format!("{}:{len}:{at}", p.file_name().unwrap_or_default().to_string_lossy()))
        .collect::<Vec<_>>()
        .join("|")
}

/// Packages only (.uasset, .umap): their sidecars (.uexp, .ubulk) follow them, raw files are not game assets.
pub(crate) fn is_package(file: &str) -> bool {
    let f = file.to_ascii_lowercase();
    f.ends_with(".uasset") || f.ends_with(".umap")
}

/// An asset's key without its mount root: a mod lists plugin content as "MarvelGAS/Marvel/VFX/..." where the game's own
/// listing says "/Game/Marvel/VFX/...", so both compare as "marvel/vfx/...".
pub(crate) fn match_key(file: &str) -> String {
    let k = asset_key(file);
    k.split_once('/').map(|(_, rest)| rest.to_string()).unwrap_or(k)
}

/// Asset key -> when the newest game container holding it was written (seconds): an update's patch container holds
/// only what the update changed. Keyed by a 64-bit fingerprint of the key, not its text: the game's 570,000 keys took
/// about 150 MB as text and take about 18 MB as numbers. Two keys share a fingerprint about once in 100 million lists
/// this size, and that would at worst change one mod's badge.
#[derive(Default)]
pub(crate) struct GameAssets(HashMap<u64, u64>);

impl GameAssets {
    pub(crate) fn get(&self, key: &str) -> Option<&u64> {
        self.0.get(&fingerprint(key))
    }
    pub(crate) fn contains_key(&self, key: &str) -> bool {
        self.0.contains_key(&fingerprint(key))
    }
    pub(crate) fn insert(&mut self, key: impl AsRef<str>, value: u64) {
        self.0.insert(fingerprint(key.as_ref()), value);
    }
    /// Keeps the larger of the value stored for the key of fingerprint `fp` and `value`.
    fn raise_fp(&mut self, fp: u64, value: u64) {
        let v = self.0.entry(fp).or_insert(0);
        *v = (*v).max(value);
    }
    /// Whether the game has the folder of `key`: kept as "<folder>/", which no package's key looks like.
    fn has_folder(&self, key: &str) -> bool {
        key.rfind('/').is_some_and(|at| self.contains_key(&key[..=at]))
    }
    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }
}

impl<const N: usize> From<[(String, u64); N]> for GameAssets {
    fn from(pairs: [(String, u64); N]) -> Self {
        let mut g = GameAssets::default();
        for (k, v) in pairs {
            k.rfind('/').iter().for_each(|at| g.insert(&k[..=*at], v));
            g.insert(k, v);
        }
        g
    }
}

/// FNV-1a: the same number for the same key in every build and on every PC, so the saved list stays readable.
pub(crate) fn fingerprint(key: &str) -> u64 {
    fnv(key.as_bytes())
}

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3))
}

static GAME_ASSETS: Mutex<Option<(String, Arc<GameAssets>)>> = Mutex::new(None);

/// Lets the kept asset list go unless held (true) or it has a gap: a running game's containers are not read, so nothing could bring it back.
pub(crate) fn release() -> bool {
    let mut assets = GAME_ASSETS.lock().unwrap_or_else(|e| e.into_inner());
    let mut builds = GAME_BUILDS.lock().unwrap_or_else(|e| e.into_inner());
    if builds.as_ref().is_some_and(|(_, b, _)| !b.complete) {
        return false;
    }
    let held = match (&*assets, &*builds) {
        (Some((_, a)), Some((_, b, of))) => Arc::strong_count(b) > 1 || Arc::strong_count(a) > 1 + usize::from(Arc::ptr_eq(a, of)) || Arc::strong_count(of) > 1 + usize::from(Arc::ptr_eq(a, of)),
        _ => false,
    };
    let gone = if held { (None, None) } else { (assets.take(), builds.take()) };
    drop((assets, builds));
    drop(gone); // after the locks: a caller never waits on it
    held
}

/// Saved per container (saved_lists), so a game update re-reads only the containers it wrote. None when none could be read.
pub(crate) fn game_assets(paks: &Path) -> Option<Arc<GameAssets>> {
    game_assets_if(paks, || true)
}

/// game_assets, but reading the containers themselves (not the saved list) only when `may_read` says so: the background
/// checks pass "the game is not running", so its frame rate never pays for the read.
pub(crate) fn game_assets_if(paks: &Path, may_read: impl Fn() -> bool) -> Option<Arc<GameAssets>> {
    crate::xtra_idle::keep(|| assets_if(paks, may_read))
}

fn assets_if(paks: &Path, may_read: impl Fn() -> bool) -> Option<Arc<GameAssets>> {
    let cached = |key: &str| GAME_ASSETS.lock().unwrap().as_ref().filter(|(k, _)| k == key).map(|(_, set)| set.clone()).filter(|_| !(gap_closed(key) && may_read()));
    let key = current_key(paks);
    if let Some(set) = cached(&key) {
        return Some(set);
    }
    // one reader at a time: the checks that start together at launch wait for the first instead of each reading it all
    static READING: Mutex<()> = Mutex::new(());
    let _one = READING.lock().unwrap_or_else(|e| e.into_inner());
    // the files as they are once it is this call's turn, so one that waited never reads or publishes the game as it was before
    let containers = game_containers(paks);
    if containers.is_empty() {
        return None;
    }
    let (key, seen) = list_key(paks, &containers);
    if let Some(set) = cached(&key) {
        return Some(set);
    }
    let t = std::time::Instant::now();
    // two slots, so app copies with different reading code each keep theirs instead of evicting each other's
    let logic = env!("REPAKXTRA_ASSETS_LOGIC");
    let (file, prev) = (saved_lists(), saved_lists().with_extension("prev.bin"));
    // the file holds this code's lists (even a damaged one): it is replaced in place, never moved over another copy's
    let in_file = written_by(&file, logic);
    let saved = load_lists(&file, logic).or_else(|| load_lists(&prev, logic)).unwrap_or_default();
    let current = current_saved(&saved, &containers);
    // every container saved as the file it is now (and none missing): the whole list, without reading a container
    let all_saved = seen && current.len() == containers.len();
    let reading = may_read();
    if !all_saved && !reading {
        return None;
    }
    let (set, mut builds, complete, fresh) = if reading {
        read_containers(&containers, &current, &read_directly, &read_by_tool)
    } else {
        // never a read while it may not: one that changed since it was saved is a gap
        read_containers(&containers, &current, &|_| Some(Err("not read now".into())), &|_| Err("not read now".into()))
    };
    // a container that changed after the key was made: what was read is not that key's whole list
    let complete = complete && seen && current_key(paks) == key;
    builds.complete = complete;
    if set.0.is_empty() {
        return None; // the tool failed on every container: no verdicts rather than every mod "broken"
    }
    let read_now = fresh.len() + builds.lacks.len();
    // a container that could not be read has no record, so it is read again next launch, never saved as empty
    if !fresh.is_empty() {
        let mut all = saved;
        if seen {
            let now: HashSet<String> = containers.iter().map(|c| checked_key(&c.0)).collect();
            all.retain(|k, _| now.contains(k)); // gone with an update
        }
        all.extend(fresh);
        if let Err(e) = save_lists(&file, logic, &all, in_file) {
            log::warn!("[broken] could not save the game asset list: {e}");
        }
    }
    log::info!("[broken] game asset list: {} packages, {read_now} of {} containers read, in {:?}", set.0.len(), containers.len(), t.elapsed());
    let set = Arc::new(set);
    let mut slot = GAME_BUILDS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, b, _)) = slot.as_ref().filter(|(k, b, _)| *k == key && b.lacks == builds.lacks) {
        builds.tries = b.tries + 1; // the same gap as before
    }
    *slot = Some((key.clone(), Arc::new(builds), set.clone()));
    drop(slot);
    *GAME_ASSETS.lock().unwrap() = Some((key, set.clone()));
    Some(set)
}

/// Whether the list in memory lacks containers that can be opened now (a program held them, Steam was writing them): it is read again,
/// after a minute, then after twice as long each time (one that opens and still cannot be listed).
fn gap_closed(key: &str) -> bool {
    let builds = GAME_BUILDS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().filter(|(k, ..)| k == key).map(|(_, b, _)| b.clone());
    builds.is_some_and(|b| !b.lacks.is_empty() && b.read.is_none_or(|t| t.elapsed().as_secs() >= 60 << b.tries.min(8)) && b.lacks.iter().all(|p| whole_toc(p).is_ok() && gen_of(p) != 0))
}

/// Whether `set` (game_assets) is the game's whole list: asked of that very list, never of one read since.
pub(crate) fn whole_list(set: &Arc<GameAssets>) -> bool {
    GAME_BUILDS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|(_, b, s)| b.complete && Arc::ptr_eq(s, set))
}

/// How many game containers the folder has, None when it could not be read whole.
fn container_count(paks: &Path) -> Option<usize> {
    let names = std::fs::read_dir(paks).ok()?.map(|e| e.map(|e| e.file_name())).collect::<Result<Vec<_>, _>>().ok()?;
    Some(names.iter().filter(|n| is_game_container(&n.to_string_lossy())).count())
}

/// Whether the container at `utoc` lists the package `key` (match_key). An error when its list cannot be read whole.
pub(crate) fn container_holds(utoc: &Path, key: &str) -> Result<bool, String> {
    whole_toc(utoc)?;
    Ok(crate::utoc_utils::try_read_utoc(utoc)?.iter().any(|e| is_package(&e.file_path) && match_key(&e.file_path) == key))
}

/// Whether `utoc` may hold a package of `key` (match_key): a package, or a name without an extension in its index, which an extract
/// by name may still match. Asked where the names were not told (xtra_vfx_check.rs): more is "unreadable", never "not there".
pub(crate) fn container_may_hold(utoc: &Path, key: &str) -> Result<bool, String> {
    whole_toc(utoc)?;
    Ok(crate::utoc_utils::try_read_utoc(utoc)?.iter().any(|e| {
        let f = &e.file_path;
        is_package(f) && match_key(f) == key || !f.rsplit(['/', '\\']).next().unwrap_or(f).contains('.') && match_key(&format!("{f}.uasset")) == key
    }))
}

/// Whether a container's .utoc is as long as its own header says: the tool lists one that is cut short (a download that broke
/// off, a disk that was full) as a container with no files, and every mod of those files then looked broken.
fn whole_toc(utoc: &Path) -> Result<(), String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(utoc).map_err(|e| e.to_string())?;
    let len = f.metadata().map_err(|e| e.to_string())?.len();
    let mut h = [0u8; 144];
    f.read_exact(&mut h).map_err(|e| e.to_string())?;
    let at = |i: usize| u64::from(u32::from_le_bytes([h[i], h[i + 1], h[i + 2], h[i + 3]]));
    let (chunks, blocks) = (at(24), at(28));
    // ids and places, hash seeds, chunks without one, blocks, and method names
    let mut needs = at(20) + chunks * (12 + 10) + (at(84) + at(96)) * 4 + blocks * at(32) + at(36) * at(40);
    if h[80] & 4 != 0 {
        // signed: the signatures' size, two of them, and a hash for each block
        let mut size = [0u8; 4];
        f.seek(SeekFrom::Start(needs)).and_then(|_| f.read_exact(&mut size)).map_err(|e| format!("it is cut short ({e})"))?;
        needs += 4 + 2 * u64::from(u32::from_le_bytes(size)) + blocks * 20;
    }
    needs += at(48) + chunks * 33; // the file list, and each chunk's hash
    if &h[..16] != b"-==--==--==--==-" || len < needs { Err(format!("it is cut short ({len} of {needs} bytes)")) } else { Ok(()) }
}

/// Independent of the container's place among the others, so it is saved per container and used while it is the same file.
#[derive(Clone, Default, Debug, PartialEq)]
struct Listed {
    /// match_key of each package
    packages: Vec<u64>,
    /// each package's folder (has_folder)
    folders: Vec<u64>,
    /// (bare name, path_key) of each .uasset and of each name without an extension an extract may still match
    names: Vec<(u64, u64)>,
}

/// Listed of a container's file list (paths as normalize_iostore_path leaves them).
fn listed_of(files: &[String]) -> Listed {
    // the game's largest container has more files than one thread should list
    const PART: usize = 32_768;
    let mut l = std::thread::scope(|s| {
        let parts: Vec<_> = files.chunks(PART).skip(1).map(|f| s.spawn(|| keys_of(f))).collect();
        let mut l = keys_of(&files[..files.len().min(PART)]);
        for p in parts {
            let p = p.join().unwrap_or_else(|e| std::panic::resume_unwind(e));
            l.packages.extend(p.packages);
            l.folders.extend(p.folders);
            l.names.extend(p.names);
        }
        l
    });
    for v in [&mut l.packages, &mut l.folders] {
        v.sort_unstable();
        v.dedup();
    }
    l.names.sort_unstable();
    l.names.dedup();
    l
}

/// What listed_of has of these files, in their order.
fn keys_of(files: &[String]) -> Listed {
    let mut l = Listed::default();
    // a name without an extension the extract may still match: its container is asked for it
    for f in files.iter().filter(|f| !f.rsplit(['/', '\\']).next().unwrap_or(f).contains('.')) {
        l.names.push((fingerprint(&bare_name(f)), path_key(&format!("{f}.uasset"))));
    }
    for f in files.iter().filter(|f| is_package(f)) {
        let k = match_key(f);
        l.packages.push(fingerprint(&k));
        k.rfind('/').iter().for_each(|end| l.folders.push(fingerprint(&k[..=*end])));
        if f.to_ascii_lowercase().ends_with(".uasset") {
            l.names.push((fingerprint(&bare_name(f)), path_key(f)));
        }
    }
    l
}

/// The file it was listed from (.utoc size and settled time, .ucas size), its gen_of then (0: replaced meanwhile), Listed.
#[derive(Clone, Debug, PartialEq)]
struct Saved {
    stamp: (u64, u64, u64),
    nanos: u64,
    listed: Arc<Listed>,
}

fn stamp_of(c: &(PathBuf, u64, u64)) -> (u64, u64, u64) {
    (c.1, c.2, std::fs::metadata(c.0.with_extension("ucas")).map_or(0, |m| m.len()))
}

/// The saved records of `containers` still of the very files there now (gen_of): a same-size rewrite, a Steam verify that
/// moved a time, or a .ucas changing alone lists that container again.
fn current_saved(saved: &HashMap<String, Saved>, containers: &[(PathBuf, u64, u64)]) -> HashMap<String, Saved> {
    containers.iter().filter_map(|c| saved_for(saved, c).filter(|s| s.nanos != 0 && gen_of(&c.0) == s.nanos).map(|s| (checked_key(&c.0), s.clone()))).collect()
}

/// The saved record of `c`, when it was saved from the file `c` is now.
fn saved_for<'a>(saved: &'a HashMap<String, Saved>, c: &(PathBuf, u64, u64)) -> Option<&'a Saved> {
    saved.get(&checked_key(&c.0)).filter(|s| s.stamp == stamp_of(c))
}

/// A container's file list from its own directory index (xtra_iostore_read.rs). None: the reader could not, ask the tool.
fn read_directly(utoc: &Path) -> Option<Result<Vec<String>, String>> {
    if let Err(e) = whole_toc(utoc) {
        return Some(Err(e));
    }
    let c = crate::xtra_iostore_read::Container::open(utoc, &crate::xtra_iostore_read::aes_key()).ok()?;
    Some(Ok(c.files()?.into_iter().map(|f| crate::utoc_utils::normalize_iostore_path(&f.raw)).collect()))
}

/// The same through UAssetTool, for a container the reader could not read.
fn read_by_tool(utoc: &Path) -> Result<Vec<String>, String> {
    whole_toc(utoc)?;
    Ok(crate::utoc_utils::try_read_utoc(utoc)?.into_iter().map(|e| e.file_path).collect())
}

/// The read and the container's gen_of then, 0 when any part of it changed meanwhile or its .ucas is not there: its names
/// then fit no container the game loads, and read_containers takes it for one not read.
fn timed<T>(utoc: &Path, size: u64, read: impl FnOnce() -> T) -> (T, u64) {
    let before = gen_of(utoc);
    let got = read();
    (got, if before == gen_of(utoc) && file_nanos(utoc).is_some_and(|(len, _)| len == size) { before } else { 0 })
}

type Direct<'a> = dyn Fn(&Path) -> Option<Result<Vec<String>, String>> + Sync + 'a;

/// Each container from `saved` while it is the same file, else `direct` in parallel, then `tool` for those it could not read.
fn read_containers(containers: &[(PathBuf, u64, u64)], saved: &HashMap<String, Saved>, direct: &Direct<'_>, tool: &dyn Fn(&Path) -> Result<Vec<String>, String>) -> (GameAssets, AssetBuilds, bool, HashMap<String, Saved>) {
    let mut got: Vec<Option<(Result<Arc<Listed>, String>, u64)>> = containers.iter().map(|c| saved_for(saved, c).map(|s| (Ok(s.listed.clone()), s.nanos))).collect();
    let todo: Vec<usize> = (0..containers.len()).filter(|i| got[*i].is_none()).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8).min(todo.len());
    let read: Vec<(usize, Option<(Result<Listed, String>, u64)>)> = std::thread::scope(|s| {
        let work = || {
            let mut out = Vec::new();
            while let Some(&i) = todo.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                let (utoc, size, _) = &containers[i];
                let (r, nanos) = timed(utoc, *size, || direct(utoc));
                out.push((i, r.map(|r| (r.map(|f| listed_of(&f)), nanos))));
            }
            out
        };
        let handles: Vec<_> = (0..threads).map(|_| s.spawn(work)).collect();
        // a reader that panicked leaves its containers unread: a gap, read again later
        handles.into_iter().flat_map(|h| h.join().unwrap_or_else(|e| {
            let why = e.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| e.downcast_ref::<String>().cloned());
            log::warn!("[broken] a container reader stopped: {}", why.unwrap_or_default());
            Vec::new()
        })).collect()
    });
    let mut fresh = HashMap::new();
    for (i, r) in read {
        let (utoc, size, _) = &containers[i];
        // one at a time: the tool's own threads stay its own
        let (r, nanos) = r.unwrap_or_else(|| {
            let (r, nanos) = timed(utoc, *size, || tool(utoc));
            (r.map(|f| listed_of(&f)), nanos)
        });
        // a list of a container that changed while it was read is never merged nor saved: a gap, read again later
        let r = r.and_then(|l| if nanos == 0 { Err("it changed while it was read, or its .ucas is not there".into()) } else { Ok(Arc::new(l)) });
        if let Ok(l) = &r {
            fresh.insert(checked_key(utoc), Saved { stamp: stamp_of(&containers[i]), nanos, listed: l.clone() });
        }
        got[i] = Some((r, nanos));
    }
    let (mut set, mut builds, mut complete) = (GameAssets::default(), AssetBuilds::default(), true);
    let packages = got.iter().flatten().filter_map(|(r, _)| r.as_ref().ok()).map(|l| l.packages.len()).sum();
    set.0.reserve(packages);
    builds.by_package.0.reserve(packages);
    let pending = builds.pending_names.get_mut().unwrap();
    for ((utoc, size, at), g) in containers.iter().zip(got) {
        let cl = container_cl(utoc).unwrap_or(0); // a base chunk: older than every patch
        let (read, nanos) = g.unwrap_or_else(|| (Err("not read".into()), 0));
        if containers.len() <= 64 {
            let file = utoc.file_name().unwrap_or_default().to_string_lossy().to_string();
            pending.push(((file, *size, nanos), read.as_ref().ok().cloned()));
        }
        match read {
            Ok(l) => {
                for k in &l.packages {
                    set.raise_fp(*k, *at);
                    builds.by_package.raise_fp(*k, cl);
                }
                l.folders.iter().for_each(|f| set.raise_fp(*f, *at));
            }
            Err(e) => {
                log::warn!("[broken] could not read {}: {e}", utoc.display());
                builds.unread = builds.unread.max(cl);
                builds.lacks.push(utoc.clone());
                complete = false;
            }
        }
    }
    builds.complete = complete;
    builds.read = Some(std::time::Instant::now());
    (set, builds, complete, fresh)
}

/// One record per container, about 20 MB, under a new name since repakxtra-game-assets.bin held one record for all.
fn saved_lists() -> PathBuf {
    const NAME: &str = "repakxtra-game-lists.bin";
    // tests build containers in temp folders: never in the app's own store
    crate::xtra_datadir::saved(NAME).unwrap_or_else(|| std::env::temp_dir().join(format!("repakxtra-test-{}", std::process::id())).join(NAME))
}

const SAVED_MAGIC: &[u8; 8] = b"RXGLIST1";

/// The next little-endian u64 of `r`, which moves past it.
fn take_word(r: &mut &[u8]) -> Option<u64> {
    let (w, rest) = r.split_first_chunk::<8>()?;
    *r = rest;
    Some(u64::from_le_bytes(*w))
}

fn take_words(r: &mut &[u8]) -> Option<Vec<u64>> {
    let n = usize::try_from(take_word(r)?).ok()?;
    // that many words are left, checked before allocating: a damaged count is a reread, never a huge allocation
    if n.checked_mul(8).is_none_or(|b| b > r.len()) {
        return None;
    }
    (0..n).map(|_| take_word(r)).collect()
}

/// Only records saved by this reading code (`logic`). The layout is the one save_lists writes, fingerprinted at the end.
fn load_lists(file: &Path, logic: &str) -> Option<HashMap<String, Saved>> {
    let bytes = std::fs::read(file).ok()?;
    let (body, sum) = bytes.split_last_chunk::<8>()?;
    if fnv(body) != u64::from_le_bytes(*sum) {
        return None; // not a byte of it may have changed: a container wrongly taken for one without a name is never asked
    }
    let mut r = body.strip_prefix(SAVED_MAGIC.as_slice())?;
    let len = usize::try_from(take_word(&mut r)?).ok()?;
    if r.get(..len)? != logic.as_bytes() {
        return None; // saved by reading code that has changed since
    }
    r = &r[len..];
    let count = usize::try_from(take_word(&mut r)?).ok()?;
    if count.checked_mul(64).is_none_or(|n| n > r.len()) {
        return None;
    }
    let mut out = HashMap::with_capacity(count);
    for _ in 0..count {
        let len = usize::try_from(take_word(&mut r)?).ok()?;
        let key = std::str::from_utf8(r.get(..len)?).ok()?.to_string();
        r = &r[len..];
        let stamp = (take_word(&mut r)?, take_word(&mut r)?, take_word(&mut r)?);
        let nanos = take_word(&mut r)?;
        let (packages, folders, pairs) = (take_words(&mut r)?, take_words(&mut r)?, take_words(&mut r)?);
        if pairs.len() % 2 != 0 {
            return None;
        }
        let names = pairs.chunks_exact(2).map(|p| (p[0], p[1])).collect();
        out.insert(key, Saved { stamp, nanos, listed: Arc::new(Listed { packages, folders, names }) });
    }
    r.is_empty().then_some(out)
}

/// Whether `file` was written by the reading code `logic` (its header, whatever the rest holds).
fn written_by(file: &Path, logic: &str) -> bool {
    use std::io::Read;
    let mut head = vec![0u8; 16 + logic.len()];
    std::fs::File::open(file).and_then(|mut f| f.read_exact(&mut head)).is_ok()
        && head[..8] == SAVED_MAGIC[..] && head[8..16] == (logic.len() as u64).to_le_bytes() && head[16..] == *logic.as_bytes()
}

/// When the file holds another reading code's records (`ours` false), it moves to the second slot first.
fn save_lists(file: &Path, logic: &str, all: &HashMap<String, Saved>, ours: bool) -> std::io::Result<()> {
    let words: usize = all.values().map(|s| 8 + s.listed.packages.len() + s.listed.folders.len() + 2 * s.listed.names.len()).sum();
    let mut out = Vec::with_capacity(64 + logic.len() + words * 8 + all.keys().map(|k| k.len() + 8).sum::<usize>());
    let word = |out: &mut Vec<u8>, w: u64| out.extend_from_slice(&w.to_le_bytes());
    out.extend_from_slice(SAVED_MAGIC);
    word(&mut out, logic.len() as u64);
    out.extend_from_slice(logic.as_bytes());
    word(&mut out, all.len() as u64);
    let mut keys: Vec<&String> = all.keys().collect();
    keys.sort();
    for k in keys {
        let s = &all[k];
        word(&mut out, k.len() as u64);
        out.extend_from_slice(k.as_bytes());
        for w in [s.stamp.0, s.stamp.1, s.stamp.2, s.nanos] {
            word(&mut out, w);
        }
        for v in [&s.listed.packages, &s.listed.folders] {
            word(&mut out, v.len() as u64);
            v.iter().for_each(|w| word(&mut out, *w));
        }
        word(&mut out, 2 * s.listed.names.len() as u64);
        s.listed.names.iter().for_each(|(a, b)| [*a, *b].iter().for_each(|w| word(&mut out, *w)));
    }
    let sum = fnv(&out);
    out.extend_from_slice(&sum.to_le_bytes());
    // written beside it and swapped in, so a crash mid-write never leaves half a list that loads
    let tmp = file.with_extension("bin.tmp");
    std::fs::write(&tmp, &out)?;
    if !ours {
        // only once the new list is safely written: the list it replaces moves to the second slot (the older of two goes)
        let _ = std::fs::rename(file, file.with_extension("prev.bin"));
    }
    std::fs::rename(&tmp, file)
}

/// Per package, the newest game build whose patch container holds it (0: only the base chunks), read with GameAssets.
/// `unread`: the newest build among containers that could not be read (their packages are unknown).
#[derive(Default)]
pub(crate) struct AssetBuilds {
    by_package: GameAssets,
    unread: u64,
    /// every container was read (a saved list always was: one with an unread container is never saved)
    complete: bool,
    /// the containers that could not be read, and when that was
    lacks: Vec<PathBuf>,
    read: Option<std::time::Instant>,
    /// how often the same ones could not be read again
    tries: u32,
    // Only a deep material check needs the name index. Keep this generation's lists until the first such check.
    pending_names: Mutex<Vec<((String, u64, u64), Option<Arc<Listed>>)>>,
    names: std::sync::OnceLock<Names>,
}

/// Which of the game's containers hold a package of a name (its bare name, lowercase), by the containers' own file lists: the material
/// check asks a container only for names it lists (xtra_vfx_check.rs). Empty when the game has more than 64 containers: then every one is asked.
#[derive(Default)]
pub(crate) struct Names {
    /// the containers in the order of the bits: file name, size, and the file's own time, as they were listed
    of: Vec<(String, u64, u64)>,
    /// fingerprints of the names (and of the paths of a name that is at several), sorted, and beside each its containers (bit i: of[i])
    keys: Vec<u64>,
    masks: Vec<u64>,
}

impl Names {
    /// Which bit `container` (as game_containers gives it) has, when it is the very file that was listed.
    fn bit(&self, container: &(PathBuf, u64, u64)) -> Option<usize> {
        let file = container.0.file_name()?.to_string_lossy();
        let (len, g) = (file_nanos(&container.0)?.0, gen_of(&container.0));
        self.of.iter().position(|(n, size, t)| *n == *file && (*size, *t) == (container.1, g) && len == container.1 && g != 0)
    }

    fn mask(&self, key: u64) -> Option<u64> {
        self.keys.binary_search(&key).ok().map(|i| self.masks[i])
    }

    /// Whether `container` lists a package of this name. None: not told (not the file that was listed).
    pub(crate) fn hold(&self, container: &(PathBuf, u64, u64), name: &str) -> Option<bool> {
        let bit = self.bit(container)?;
        Some(self.mask(fingerprint(name)).is_some_and(|m| m >> bit & 1 == 1))
    }

    /// Whether `container` lists the package `rel` (a path without extension, lowercase): asked of one that did not come out of it.
    pub(crate) fn hold_path(&self, container: &(PathBuf, u64, u64), rel: &str) -> Option<bool> {
        let bit = self.bit(container)?;
        // a name at one path in the game is that path
        let key = self.mask(path_key(&format!("{rel}.uasset"))).or_else(|| self.mask(fingerprint(rel.rsplit('/').next().unwrap_or(rel))));
        Some(key.is_some_and(|m| m >> bit & 1 == 1))
    }
}

/// A package's whole path as Names keeps it: its root too (asset_key and match_key make Marvel/Content/X and Engine/Content/X one),
/// "../" resolved, lowercase, and after a "/", so it is never the key of a bare name.
fn path_key(file: &str) -> u64 {
    let file = file.replace('\\', "/").to_lowercase();
    let mut parts: Vec<&str> = Vec::new();
    for part in file.split('/') {
        match part {
            ".." => {
                parts.pop();
            }
            "" | "." => {}
            part => parts.push(part),
        }
    }
    fingerprint(&format!("/{}", parts.join("/")))
}

/// The names of the game's whole list, when that was read (it is, by the time a material is compared): never reads it.
pub(crate) fn names_of(paks: &Path) -> Option<Arc<AssetBuilds>> {
    let key = current_key(paks);
    GAME_BUILDS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().filter(|(k, b, _)| *k == key && b.complete).map(|(_, b, _)| b.clone())
}

/// Nanoseconds, never whole seconds: a same-size container replaced within one second would pass for the one listed.
fn file_nanos(p: &Path) -> Option<(u64, u64)> {
    let m = std::fs::metadata(p).ok()?;
    Some((m.len(), u64::try_from(m.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_nanos()).ok()?))
}

impl AssetBuilds {
    pub(crate) fn names(&self) -> &Names {
        self.names.get_or_init(|| {
            let pending = std::mem::take(&mut *self.pending_names.lock().unwrap());
            let mut holds: HashMap<u64, u64> = HashMap::new();
            let mut at_path: HashMap<u64, (u64, u64)> = HashMap::new();
            let mut of = Vec::new();
            for (i, (file, list)) in pending.into_iter().enumerate() {
                of.push(file);
                let Some(list) = list else { continue };
                let bit = 1u64 << i; // at most 64 containers, including the gaps
                for (name, path) in &list.names {
                    *holds.entry(*name).or_default() |= bit;
                    at_path.entry(*path).or_insert((*name, 0)).1 |= bit;
                }
            }
            // A name at several paths needs each path too, to distinguish a failed extract from an absent file.
            let mut paths: HashMap<u64, usize> = HashMap::new();
            at_path.values().for_each(|(name, _)| *paths.entry(*name).or_default() += 1);
            holds.extend(at_path.iter().filter(|(_, (name, _))| paths[name] > 1).map(|(p, (_, mask))| (*p, *mask)));
            let mut pairs: Vec<_> = holds.into_iter().collect();
            pairs.sort_unstable();
            let (keys, masks) = pairs.into_iter().unzip();
            Names { of, keys, masks }
        })
    }
}

/// A listed package's bare name: "../../../Marvel/Content/X/MI_A.uasset" is "mi_a".
fn bare_name(file: &str) -> String {
    let name = file.rsplit(['/', '\\']).next().unwrap_or(file);
    name.rsplit_once('.').map_or(name, |(n, _)| n).to_lowercase()
}

/// Whether the game's asset list has every container in it: only then does "no package of it is newer" hold, and a check
/// from an earlier game update may carry over (the background scans).
pub(crate) fn asset_list_complete(paks: &Path) -> bool {
    asset_builds(paks).is_some_and(|b| b.complete)
}

/// Whether no game copy of `files` (paths inside a mod) was rewritten after `since`, by a complete asset list. A check's
/// answer from a game update at `since` then still holds: a class layout change rewrites every package using the class
/// (changed_since_usmap), so an untouched package reads the same.
pub(crate) fn untouched_since(paks: &Path, files: &[String], since: u64) -> bool {
    game_assets(paks).filter(whole_list).is_some_and(|g| stale_in(&g, files, since).is_empty())
}
/// With the list they were read with (whole_list).
static GAME_BUILDS: Mutex<Option<(String, Arc<AssetBuilds>, Arc<GameAssets>)>> = Mutex::new(None);

/// Of `files` (paths inside a mod), those whose game copy an update rewrote after `since` (seconds): cooked for an
/// older game build. None when the game's files in `paks` (its Paks folder) cannot be read.
pub(crate) fn rewritten_since(paks: &Path, files: &[String], since: u64) -> Option<Vec<String>> {
    let game = game_assets(paks)?;
    Some(stale_in(&game, files, since))
}

/// The game build in a patch container's name (Patch_-Windows_1.1.3962284_P.utoc), None for a base chunk.
pub(crate) fn container_cl(utoc: &Path) -> Option<u64> {
    let name = utoc.file_stem()?.to_string_lossy().to_string();
    name.strip_suffix("_P")?.rsplit(['.', '_']).next()?.parse::<u64>().ok().filter(|cl| *cl > 100_000)
}

/// Of the game packages `files` names, those a patch newer than `usmap` rewrote, by the build in each patch container's
/// name (never file dates, which a repair or copy can change): decoding them needs the USMAP of the installed game build.
/// A class layout change makes the cooker rewrite every package using the class, so a package no newer patch holds
/// keeps the layout `usmap` reads right. Empty when `usmap` is not behind the game. None when it cannot be told (no game
/// asset list, a USMAP without a build, a newer patch that could not be read): the caller waits.
pub(crate) fn changed_since_usmap(paks: &Path, usmap: &str, files: &[String]) -> Option<Vec<String>> {
    let Some((u, game)) = crate::xtra_niagara::usmap_behind(usmap, paks) else {
        return Some(Vec::new());
    };
    let builds = asset_builds(paks)?;
    // With no numbered patches the installed build belongs to the base chunks.
    let base = if game_containers(paks).iter().any(|(p, ..)| container_cl(p).is_some()) { 0 } else { game };
    changes_for(&builds, files, u, base)
}

fn changes_for(builds: &AssetBuilds, files: &[String], u: u64, base: u64) -> Option<Vec<String>> {
    if builds.unread > u || (base > u && !builds.complete) {
        return None;
    }
    Some(changed_in(&builds.by_package, files, u, base))
}

/// The game's packages' builds (AssetBuilds), read with its asset list.
pub(crate) fn asset_builds(paks: &Path) -> Option<Arc<AssetBuilds>> {
    if let Some(current) = crate::xtra_idle::keep(|| names_of(paks)) { return Some(current); }
    let _held = game_assets(paks)?; // so the builds read with it are still there
    let key = current_key(paks);
    GAME_BUILDS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().filter(|(k, ..)| *k == key).map(|(_, b, _)| b.clone())
}

/// The newest game build whose patch holds the package `key`, 0 when only the base chunks do. None when it is not told: the game
/// has no such package, or a container could not be read.
pub(crate) fn package_build(paks: &Path, key: &str) -> Option<u64> {
    asset_builds(paks).filter(|b| b.complete)?.by_package.get(key).copied()
}

/// package_build for many packages, the list looked up once. None when it has a gap.
pub(crate) fn package_builds(paks: &Path) -> Option<impl Fn(&str) -> Option<u64> + Send + Sync + 'static> {
    let all = asset_builds(paks).filter(|b| b.complete)?;
    Some(move |key: &str| all.by_package.get(key).copied())
}

/// Where the game has the package `key`: when the newest container that holds it was written, and that patch's build. None when the
/// game has none, or the list has a gap.
pub(crate) fn package_state(paks: &Path, key: &str) -> Option<(u64, u64)> {
    package_states(paks)?(key)
}

/// package_state for many packages, the list looked up once. None when it has a gap.
pub(crate) fn package_states(paks: &Path) -> Option<impl Fn(&str) -> Option<(u64, u64)> + Send + Sync + 'static> {
    let (builds, all) = (package_builds(paks)?, game_assets(paks)?);
    Some(move |key: &str| Some((*all.get(key)?, builds(key)?)))
}

/// Every one of the game's containers opened as the tool opens them (reading, with nobody writing), None when one cannot be: an extract
/// skips such a one without an error, and hands back an older copy of what it holds. While these are held nobody can
/// write or close off a container, so what an extract reads meanwhile is all of them (one that loaded without a part is
/// never kept, uassettool-patches 0007).
pub(crate) fn hold_game(paks: &Path) -> Option<Vec<std::fs::File>> {
    let open = |p: &Path| {
        let mut o = std::fs::OpenOptions::new();
        o.read(true);
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::share_mode(&mut o, 1); // FILE_SHARE_READ
        o.open(p).ok()
    };
    let all = game_containers(paks);
    if container_count(paks) != Some(all.len()) {
        return None;
    }
    let held: Option<Vec<_>> = all.iter().flat_map(|(utoc, ..)| [open(utoc), open(&utoc.with_extension("ucas"))]).collect();
    // one that is cut short opens too, and the tool skips it as well: asked now that nobody can change them. And one more may have come
    held.filter(|_| container_count(paks) == Some(all.len()) && all.iter().all(|(utoc, ..)| whole_toc(utoc).is_ok()))
}

/// `base`: the build the base chunks were cooked for, 0 when not known.
fn changed_in(by_package: &GameAssets, files: &[String], usmap_build: u64, base: u64) -> Vec<String> {
    files.iter().filter(|f| is_package(f) && by_package.get(&match_key(f)).is_some_and(|cl| (*cl).max(base) > usmap_build)).cloned().collect()
}

/// How many of the files the VFX Updater would decode from the mod at `utoc` a patch newer than `usmap` rewrote (all of
/// them, at least 1, when that cannot be told). 0: it can be updated with `usmap`.
pub(crate) fn usmap_wait(paks: &Path, usmap: &str, utoc: &Path) -> usize {
    let files: Vec<String> = match crate::utoc_utils::try_read_utoc(utoc) {
        Ok(entries) => entries.iter().map(|e| e.file_path.clone()).filter(|f| decoded_by_vfx(f)).collect(),
        Err(_) => return 1,
    };
    changed_since_usmap(paks, usmap, &files).map_or(files.len().max(1), |c| c.len())
}

/// The VFX Updater's gate for one mod. A newer mapping always waits. An older one can read files no newer patch rewrote.
#[tauri::command(async)]
pub fn xtra_vfx_usmap_wait(mod_path: String, game_paks: String, usmap_path: String) -> Option<UsmapWait> {
    let paks = Path::new(&game_paks);
    let (usmap, game) = crate::xtra_niagara::usmap_mismatch(&usmap_path, paks)?;
    let changed = if usmap > game { 1 } else { usmap_wait(paks, &usmap_path, &companion(Path::new(&mod_path), "utoc")) };
    Some(UsmapWait { usmap, game, changed })
}

#[derive(Serialize)]
pub struct UsmapWait {
    usmap: u64,
    game: u64,
    changed: usize,
}

/// What the VFX Updater decodes of a mod: everything but textures and meshes, which pass through (pipeline.ts PASS_BY_NAME).
pub(crate) fn decoded_by_vfx(file: &str) -> bool {
    let name = file.rsplit(['/', '\\']).next().unwrap_or(file).to_ascii_lowercase();
    is_package(&name) && !["t_", "sk_", "sm_"].iter().any(|p| name.starts_with(p))
}

pub(crate) fn stale_in(game: &GameAssets, files: &[String], since: u64) -> Vec<String> {
    files.iter().filter(|f| is_package(f) && game.get(&match_key(f)).is_some_and(|at| *at > since)).cloned().collect()
}

const GAME_CHANGED: &str = "The game was updated while its mods were looked at.";

/// The facts about one mod that judge reads.
struct Facts<'a> {
    files: &'a [String],
    galacta: bool,
    vfx: bool,
    /// not a VFX mod, but it carries material instances the VFX Updater rebuilds (a skin's glow, xtra_vfx::updatable)
    materials: bool,
    /// its update sits beside it (<name>_UPDATED_9999999_P, or this is <name>_BROKEN beside <name>): the update is judged, not the original again
    fixed: bool,
    /// a materials check or an update's Nothing to update cleared it: its materials only, never its meshes or animations
    cleared: bool,
    has_blueprint: bool,
    /// how many of its animations are in an older game build's layout (xtra_anims.rs read them)
    old_anims: usize,
    /// every container of the game could be listed, and the mod's own files: only then is a file that is not on the list gone, and the
    /// mod without a file that works anyway
    listed: bool,
    /// its Niagara files are in an older layout although it was written after the update (xtra_niagara.rs layout scan)
    old_layout: bool,
    /// its classes against the game's (xtra_layout.rs): None not checked yet, Some(None) they match, Some(Some(reason))
    /// the game's have what its copies lack
    layout: Option<Option<String>>,
    /// a mesh with more bones than its rebuilt skeleton (xtra_mesh.rs), the reason
    mesh: Option<String>,
    /// packages the game cannot load as they are (class_marks): (left without a class by an earlier update, using a
    /// game class a game update moved, using a game class the game no longer has)
    class_marks: Marks,
}

/// Files a mod carries beside its packages that the game reads by themselves (sound banks, settings, texts), where it reads them: not
/// a package's own parts, the lists a packer leaves, nor a note or picture at the top. A kind only the game reads counts anywhere (a .pak
/// is listed without its mount point).
fn is_raw(file: &str) -> bool {
    let file = file.replace('\\', "/").to_ascii_lowercase();
    let name = file.rsplit('/').next().unwrap_or(&file);
    let Some((_, ext)) = name.rsplit_once('.') else { return false };
    // a picture is read loose only as interface or loading screen art
    let art = ["png", "jpg", "jpeg", "bmp", "tga", "dds", "svg"].contains(&ext);
    if art && !file.contains("/slate/") && !file.contains("/splash/") {
        return false;
    }
    let placed = ["marvel/", "engine/", "/game/"].iter().any(|r| file.trim_start_matches("../").starts_with(r));
    ["bnk", "wem", "locres", "usm", "uplugin", "ushaderbytecode"].contains(&ext) || placed && !["uasset", "umap", "uexp", "ubulk", "uptnl", "txt", "md", "url", "nfo", "gif", "webp", "avif", "heic", "tif", "tiff", "ico", "psd", "blend", "fbx", "pdf", "rtf", "log", "html", "zip", "rar", "7z", "bak", "db"].contains(&ext)
}

fn needs_repair_after_update(reason: &str) -> bool {
    reason == crate::xtra_moved_textures::REASON || reason.ends_with(crate::xtra_vfx_names::REASON)
}

#[test]
fn a_current_stamp_does_not_clear_a_moved_texture_or_name_repair() {
    assert!(needs_repair_after_update(crate::xtra_moved_textures::REASON));
    assert!(needs_repair_after_update(crate::xtra_vfx_names::REASON));
    assert!(!needs_repair_after_update("Updated for this build."));
}

/// A mod with `stale` packages (marks_in): May crash with Turn off only, since nothing repairs it yet.
fn stale_verdict(path: &str, stale: usize) -> Verdict {
    let files = if stale == 1 { "1 of its files uses".to_string() } else { format!("{stale} of its files use") };
    Verdict {
        path: path.to_string(),
        kind: "risky",
        reason: format!("Made for an older game version: {files} a game class the game no longer has. The game can crash when it loads {}. A newer version from its author fixes it.", if stale == 1 { "it" } else { "them" }),
        stale_niagara: 0,
        usmap_wait: 0,
        off_only: true, crash: false
    }
}

/// repakxtra: what a dismissed update notice is made against (updateDismiss.ts): every file of the mod (its .pak under
/// either name, its .utoc, its .ucas and each .ucas part, by size and modified time, never by name, so turning it on or
/// off keeps it) and the game build the verdict was judged on. A file replaced or rewritten, or a game update, ends it.
pub(crate) fn notice_stamp(path: &Path, game: &str) -> String {
    notice_stamp_in(path, game, &mut Parts::default())
}

/// The files of each folder a listing touches, read once per folder (one directory read gives every name, size and time):
/// what notice_stamp_in stamps a mod by, with no read per file.
#[derive(Default)]
pub(crate) struct Parts(HashMap<PathBuf, Folder>);

#[derive(Default)]
struct Folder {
    /// lowercase name -> "size.nanos"
    files: HashMap<String, String>,
    /// lowercase stem -> its _s<n>.ucas parts as (n, lowercase name), in order
    parts: HashMap<String, Vec<(u32, String)>>,
}

impl Parts {
    fn folder(&mut self, dir: &Path) -> &Folder {
        self.0.entry(dir.to_path_buf()).or_insert_with(|| {
            let mut f = Folder::default();
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let name = e.file_name().to_string_lossy().to_ascii_lowercase();
                let Some(m) = e.metadata().ok().filter(std::fs::Metadata::is_file) else { continue };
                f.files.insert(name.clone(), format!("{}.{}", m.len(), m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos())));
                if let Some((stem, n)) = name.strip_suffix(".ucas").and_then(|b| b.rsplit_once("_s")) {
                    if let Ok(n) = n.parse::<u32>() {
                        f.parts.entry(stem.to_string()).or_default().push((n, name.clone()));
                    }
                }
            }
            // a name like a part's that is a mod of its own (its .utoc is there) is no part of another mod
            let own: Vec<String> = f.files.keys().filter_map(|n| n.strip_suffix(".utoc").map(str::to_string)).collect();
            f.parts.values_mut().for_each(|v| { v.retain(|(_, name)| !own.iter().any(|o| name.strip_suffix(".ucas") == Some(o.as_str()))); v.sort() });
            f
        })
    }
}

/// notice_stamp, with each folder read once for many mods (the Library's listing).
pub(crate) fn notice_stamp_in(path: &Path, game: &str, parts: &mut Parts) -> String {
    let Some(dir) = path.parent() else { return format!("{game}||-,-") };
    let folder = parts.folder(dir);
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let at = |p: &Path| folder.files.get(&name(p)).cloned();
    // this copy's own main file (an on and an off copy are two, each with its own dismissal), by size and time, never by
    // name: the files of a copy turned on or off stamp the same
    let main = if crate::xtra_bundle::is_main(path) { at(path) } else { crate::xtra_bundle::mains(path).iter().find_map(|p| at(p)) }.unwrap_or_default();
    let utoc = companion(path, "utoc");
    // each companion on its own, "-" for one that is not there: a .utoc still changes the stamp when its .ucas is missing.
    // Then every _s<n>.ucas part, gaps and all (one missing never hides the ones after it)
    let mut stamps = vec![at(&utoc).unwrap_or("-".into()), at(&utoc.with_extension("ucas")).unwrap_or("-".into())];
    if at(&utoc).is_some() {
        let stem = utoc.file_stem().map(|s| s.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        stamps.extend(folder.parts.get(&stem).into_iter().flatten().map(|(n, part)| format!("{n}:{}", folder.files.get(part).cloned().unwrap_or_default())));
    }
    format!("{game}|{main}|{}", stamps.join(","))
}

/// game_identity, or None when a container's payload cannot be read now (then no verdict is stamped, and no dismissal
/// ends on a passing read failure).
pub(crate) fn game_identity_now(containers: &[(PathBuf, u64, u64)]) -> Option<String> {
    containers.iter().all(|(p, ..)| std::fs::metadata(p.with_extension("ucas")).is_ok()).then(|| game_identity(containers))
}

/// The game build a dismissal holds for (notice_stamp): every container's name, size and date, as build_key reads it,
/// in 16 hex digits (FNV-1a, stable across builds of the app). A container removed or replaced is another build, even
/// when the newest date stays the same.
pub(crate) fn game_identity(containers: &[(PathBuf, u64, u64)]) -> String {
    // Payload size and write time miss a same-size replacement whose original timestamp was restored.
    let payloads: String = containers.iter().map(|(p, ..)| std::fs::metadata(p.with_extension("ucas")).ok().map_or("-".into(), |m| format!("{}.{}", m.len(), m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos())))).collect::<Vec<_>>().join(",");
    let hash = format!("{}#{payloads}", build_key(containers)).bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    format!("{hash:016x}")
}

/// repakxtra: xtra_broken_mods' answer: the verdicts, and with `judged` asked, the mods it judged (never one it left out
/// unread: a locked file, classes not read yet, the game's list unread, a pause).
#[derive(Serialize)]
#[serde(untagged)]
pub enum Answer {
    List(Vec<Shown>),
    Judged { verdicts: Vec<Shown>, judged: Vec<String>, material_rechecks: Vec<String>, made: Vec<crate::xtra_stamp::Made> },
}

fn listed_details<'a>(path: &'a str, read: Result<crate::ModDetails, String>, incomplete: &mut HashSet<&'a str>) -> Option<crate::ModDetails> {
    let details = read.ok();
    if details.as_ref().is_none_or(|d| d.unlisted) { incomplete.insert(path); }
    details
}

// An incomplete listing can establish a verdict from the files it read, but cannot clear a notice.
fn judged_paths(paths: &[String], incomplete: &HashSet<&str>, verdicts: &[Verdict]) -> Vec<String> {
    let findings: HashSet<_> = verdicts.iter().map(|v| v.path.as_str()).collect();
    paths.iter().filter(|p| !incomplete.contains(p.as_str()) || findings.contains(p.as_str())).cloned().collect()
}

/// repakxtra: what xtra_broken_mods hands the frontend: the verdict, and what a dismissal of it is made against
/// (updateDismiss.ts).
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Shown {
    #[serde(flatten)]
    pub(crate) verdict: Verdict,
    /// None when the game's files could not be read now: the notice can be neither dismissed nor end a dismissal
    #[serde(skip_serializing_if = "Option::is_none")]
    stamp: Option<String>,
    /// a Blueprint, screen shake or FOV slider mod (xtra_never_touch.rs): the Mod Updater never touches it, so the
    /// Library's notice and the updater's lists leave it out (brokenMods.ts needsUpdater)
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    never_touch: bool,
}

/// repakxtra: the Mod Updater's saved failed updates over the verdicts: a Needs update of a mod whose update failed goes
/// (until the mod, the game or the mappings change). `never`: whether a mod is one the updater never touches or can no
/// longer update (its failure asks for a newer copy). A crash its files prove on such a mod becomes its May crash first, so
/// no saved outcome can take it away. A proven crash another try may fix keeps its Needs update, so the updater offers it.
fn apply_outcomes(verdicts: &mut Vec<Verdict>, never: &dyn Fn(&str) -> bool, failed: &dyn Fn(&str) -> bool) {
    for v in verdicts.iter_mut() {
        if v.kind == "vfx" && v.crash && never(&v.path) {
            *v = protected(std::mem::replace(v, Verdict { path: String::new(), kind: "", reason: String::new(), stale_niagara: 0, usmap_wait: 0, off_only: false, crash: false }));
        }
    }
    verdicts.retain(|v| v.kind != "vfx" || v.crash || !failed(&v.path));
}

/// Whether a failed outcome's `next` ends its Needs update. `page`: only one that asks for a newer copy.
fn still_fails(next: &str, page: bool) -> bool {
    if page { next == "page" } else { next != "again" }
}

/// Whether the Mod Updater never updates a mod: one it never touches, or one whose kept original is, which an update starts from.
pub(crate) fn never_update_at(path: &Path, game: &str) -> Option<bool> {
    never_update_with(path, &|p| crate::xtra_never_touch::never_touch_at(p, game), &crate::xtra_vfx::source_of)
}

/// `source` is asked by the .utoc, as the update asks it: "x.pak.bak_repak" beside "x.utoc" has no other name in common with its original.
fn never_update_with(path: &Path, never: &dyn Fn(&Path) -> Option<bool>, source: &dyn Fn(&Path) -> PathBuf) -> Option<bool> {
    let told = never(path);
    if told != Some(false) { return told; }
    let toc = selected_toc(path).unwrap_or_else(|_| path.to_path_buf());
    let from = source(&toc);
    if from == toc { Some(false) } else { never(&from) }
}

/// A crash Needs update on a mod the Mod Updater never touches, as May crash with Turn off only.
fn protected(v: Verdict) -> Verdict {
    // what it says without the Mod Updater, which never touches it
    let said: Vec<&str> = v.reason.split_inclusive(". ").map(str::trim).filter(|s| !s.is_empty() && !s.contains("Mod Updater") && !s.contains("waits for the mappings")).collect();
    let reason = format!("{} Turn it off if the game crashes, or get a newer version from its author.", said.join(" "));
    Verdict { kind: "risky", reason, off_only: true, stale_niagara: 0, usmap_wait: 0, ..v }
}

/// The verdicts as xtra_broken_mods hands them out, with the mods it judged. `answer` is each mod's never-touch answer
/// (xtra_never_touch.rs): never-touch, or not known now, is no Needs update it cannot prove safe. A never-touch mod gets no
/// Safety unknown either: that is a question only an update would settle, so Broken and May crash are all it can show. A
/// mod whose answer is not known says nothing about a dismissal either: it leaves `judged`, so a passing unknown never
/// ends one (updateDismiss.ts endStale).
fn hand_out_all(verdicts: Vec<Verdict>, judged: Vec<String>, answer: &dyn Fn(&str) -> Option<bool>, stamp: &mut dyn FnMut(&str) -> Option<String>) -> (Vec<Shown>, Vec<String>) {
    let mut unknown: Vec<PathBuf> = Vec::new();
    let shown = verdicts
        .into_iter()
        .filter_map(|v| {
            let a = answer(&v.path);
            if a.is_none() {
                unknown.push(crate::xtra_bundle::base(Path::new(&v.path)));
            }
            if a == Some(true) && v.kind == "unknown" { return None; }
            // no dismissal stamp while the answer is not known: a proven crash still shows, and a dismissal saved on the
            // mod's other notice is neither matched nor ended by it (updateDismiss.ts skips an unstamped verdict)
            let s = if a.is_some() { stamp(&v.path) } else { None };
            hand_out(v, crate::xtra_never_touch::no_needs_update(a), s)
        })
        .collect();
    let judged = judged.into_iter().filter(|p| !unknown.iter().any(|u| crate::xtra_bundle::same_name(u, &crate::xtra_bundle::base(Path::new(p))))).collect();
    (shown, judged)
}

/// One verdict as xtra_broken_mods hands it out, `never_touch` from the mod's listing: such a mod gets no Needs update
/// (nothing would update it). One whose files prove a crash (`crash`, set where it is made) shows as May crash with Turn
/// off only instead, never a mod with no badge. Its other verdicts stay as they are, marked.
fn hand_out(mut v: Verdict, never_touch: bool, stamp: Option<String>) -> Option<Shown> {
    if never_touch && v.kind == "risky" {
        v.usmap_wait = 0;
        if let Some(at) = v.reason.find(" An update found it needs") { v.reason.truncate(at); }
    }
    if !(never_touch && v.kind == "vfx") {
        return Some(Shown { verdict: v, stamp, never_touch });
    }
    if !v.crash {
        return None;
    }
    Some(Shown { verdict: protected(v), stamp, never_touch })
}

/// The verdict for one mod, or None when it looks fine. Pure: the facts come in, the words go out.
fn judge(path: &str, m: &Facts, game: &GameAssets) -> Option<Verdict> {
    let packages: Vec<String> = m.files.iter().filter(|f| is_package(f)).map(|f| match_key(f)).collect();
    // Project Galacta skins bring their own new files (meshes, textures, configs) by design: never "broken" for that. Nor is a mod
    // that also carries raw files (a sound bank works whatever its packages do), one whose packages all sit in folders the
    // game does not have (its own, for another mod to load), or any mod while a part of the game's list is missing.
    // shortcut: a mod made only of its own new files in one of the game's folders still looks broken. Keep every package ever
    // listed, and ask for one of those, if that comes up
    if !m.galacta && m.listed && !m.files.iter().any(|f| is_raw(f)) && packages.iter().any(|k| game.has_folder(k)) && !packages.iter().any(|k| game.contains_key(k)) {
        let n = packages.len();
        return Some(Verdict {
            path: path.to_string(),
            kind: "broken",
            reason: format!(
                "None of the {n} game file{} it replaces exist in this game version. An update renamed or removed {}, so the mod changes nothing.",
                if n == 1 { "" } else { "s" },
                if n == 1 { "it" } else { "them" }
            ),
            stale_niagara: 0,
            usmap_wait: 0,
        off_only: false, crash: false
        });
    }
    // made before a game update that renamed or removed a game class it uses, where the game's own copy names one it has
    // (emote effects, 2026-12). Read from the file as it is, so never cleared by an update stamp. Nothing repairs it yet
    // (the Mod Updater refuses to pack a file still marked), so May crash with Turn off, never Needs update. First: with a
    // moved class too, an update would fail on this one and its saved failure would hide the badge
    let (damaged, moved, stale) = m.class_marks;
    if stale > 0 {
        return Some(stale_verdict(path, stale));
    }
    // an emote an earlier update left without a class (the game crashes on it), or one that still names a class a
    // game update moved (Season 11: AnimNotifyState_SetComponentsInActorVisible). The Mod Updater repairs both
    // (a Blueprint mod whose classes differ, or are not compared yet, and a mesh its skeleton no longer fits: pointing it at the class's
    // new place would not make it work. Emotes are the Mod Updater's, whatever else is in them)
    // one the Mod Updater never touches waits for no comparison: it is May crash either way
    let waits = || m.layout.is_some() || !m.files.iter().any(|f| crate::xtra_never_touch::is_blueprint(f));
    let other = || !packages.iter().any(|k| is_animation(k)) && (m.mesh.is_some() || m.vfx && !m.cleared && m.old_layout || m.has_blueprint && !matches!(m.layout, Some(None)) && waits());
    if !m.fixed && damaged + moved > 0 && !other() {
        let files = |n: usize| if n == 1 { "1 of its files".to_string() } else { format!("{n} of its files") };
        return Some(Verdict {
            path: path.to_string(),
            kind: "vfx",
            reason: if damaged > 0 {
                format!("An earlier update left {} without a game class, so the game crashes on it. The Mod Updater rebuilds it from its original.", files(damaged))
            } else {
                format!("A game update moved a game class that {} use{}, so the game cannot load {}. The Mod Updater points {} at the class's new place.", files(moved), if moved == 1 { "s" } else { "" }, if moved == 1 { "it" } else { "them" }, if moved == 1 { "it" } else { "them" })
            },
            stale_niagara: 0,
            usmap_wait: 0,
            off_only: false, crash: true
        });
    }
    // a mesh with more bones than the skeleton the game rebuilt since the mod was made (xtra_mesh.rs read both): first,
    // since rebuilding the mod's materials (any Needs update below) would leave the mesh as it is
    if let Some(reason) = m.mesh.as_ref().filter(|_| !m.fixed) {
        return Some(Verdict { path: path.to_string(), kind: "risky", reason: reason.clone(), stale_niagara: 0, usmap_wait: 0, off_only: true, crash: false });
    }
    if m.vfx && !m.fixed && !m.cleared && m.old_layout {
        let niagara = packages.iter().filter(|k| is_niagara(k) && game.contains_key(*k)).count();
        return Some(Verdict {
            path: path.to_string(),
            kind: "vfx",
            reason: "Its Niagara effects are in the layout of an older game build, whatever the file's date says (an earlier update made with old game mappings, or an old mod installed again). The game can crash on them. The Mod Updater rebuilds them on the new game files.".into(),
            stale_niagara: niagara.max(1),
            usmap_wait: 0,
        off_only: false, crash: true
        });
    }
    // On or off: the warning matters most before a loadout switches it on
    let risky = |reason: String| Some(Verdict { path: path.to_string(), kind: "risky", reason, stale_niagara: 0, usmap_wait: 0, off_only: false, crash: false });
    // animations and montages in the layout of before a game update that moved how they are stored (4042190 inserted two
    // AnimSequenceBase properties): the emote does not play and the game crashes a moment later. The Mod Updater rewrites
    // them in the new layout
    let n = m.old_anims;
    if !m.fixed && n > 0 {
        return Some(Verdict {
            path: path.to_string(),
            kind: "vfx",
            reason: format!(
                "A game update changed how animations are stored, and {} still in the old form, so the emote does not play and the game can crash. The Mod Updater rewrites {} in the new layout.",
                if n == 1 { "its animation is".to_string() } else { format!("its {n} animations are") },
                if n == 1 { "it" } else { "them" }
            ),
            stale_niagara: 0,
            usmap_wait: 0,
            off_only: false, crash: true
        });
    }
    // a KO prompt mod: the Mod Updater rebuilds its widget on the game's new copy, so Needs update, not May crash
    let ko = m.materials && !m.fixed && !m.cleared && crate::xtra_ko::ko_only_files(m.files);
    let needs = |reason: String| Some(Verdict { path: path.to_string(), kind: "vfx", reason, stale_niagara: 0, usmap_wait: 0, off_only: false, crash: false });
    match &m.layout {
        _ if !m.has_blueprint => None,
        // nothing here rebuilds it, but a KO prompt, which keeps its Update button
        Some(Some(reason)) if reason == crate::xtra_layout::OLDER_GAME && crate::xtra_ko::ko_only_files(m.files) => None,
        Some(Some(reason)) if reason == crate::xtra_layout::OLDER_GAME => Some(Verdict { path: path.to_string(), kind: "risky", reason: reason.clone(), stale_niagara: 0, usmap_wait: 0, off_only: true, crash: false }),
        Some(Some(reason)) if ko => needs(format!("{reason} The Mod Updater rebuilds the KO prompt on the new game files.")),
        // what the update changed decides, whatever the date: one made after it from old files is caught too
        Some(Some(reason)) => risky(reason.clone()),
        Some(None) => None,
        // not compared yet: no badge until the background check has looked
        None => None,
    }
}

/// An inconclusive material comparison replaces date guesses, never evidence from another asset check.
fn judge_checked(path: &str, mut facts: Facts<'_>, game: &GameAssets, unknown: Option<&str>) -> Option<Verdict> {
    let Some(reason) = unknown else { return judge(path, &facts, game) };
    // a kept original (its update beside it) is not judged again: an old "not known" on it is no badge either
    if facts.old_layout || facts.fixed { return judge(path, &facts, game); }
    facts.vfx = false;
    facts.materials = false;
    judge(path, &facts, game).or_else(|| Some(Verdict {
        path: path.into(), kind: "unknown", reason: reason.into(), stale_niagara: 0, usmap_wait: 0, off_only: false, crash: false
    }))
}

/// The checks' "not known" for `utoc` goes (every decoder's): a later check settled it without a badge.
pub(crate) fn forget_uncertain(utoc: &Path) {
    forget_checks(&checked_store(), &HashSet::from([checked_key(utoc)]));
}

fn drop_uncertain(all: &mut HashMap<String, Checked>, keys: &HashSet<String>) {
    all.retain(|k, c| c.finding().is_some() || !keys.contains(k.split('|').next().unwrap_or_default()));
}

fn forget_checks(store: &Path, keys: &HashSet<String>) {
    if keys.is_empty() { return; }
    let _one = CHECKED_WRITING.lock().unwrap_or_else(|e| e.into_inner());
    let mut all = load_checked(store);
    let before = all.len();
    drop_uncertain(&mut all, keys);
    if all.len() != before {
        if let Err(e) = save_checked(store, &all) {
            log::warn!("[vfx check] {}: {e}", store.display());
        }
    }
}

/// Mods (checked_key) whose "not known" came from the check before 0.59, which counted shader-less materials and the
/// modder's own as not known: the background scan looks at them once more.
pub(crate) fn legacy_uncertain() -> HashSet<String> {
    legacy_checks(&checked_snapshot(&checked_store()), true)
}

fn legacy_checks(records: &HashMap<String, Checked>, include_old_unknowns: bool) -> HashSet<String> {
    records.iter()
        .filter(|(_, c)| c.needs_layout_check() || include_old_unknowns && c.unknown.as_deref().is_some_and(|u| u.starts_with("The material layout was read, but custom shader data matches no known game version")))
        .map(|(k, _)| k.split('|').next().unwrap_or(k).to_string())
        .collect()
}

/// Only a note for the flag: a store that cannot be written never fails the check that found it.
/// `game`: the game it was checked in (game_updated).
pub(crate) fn record_uncertain(game: (u64, &str), utoc: &Path, of: (u64, u64), reason: String) {
    if let Err(e) = remember_checked(&checked_store(), utoc, Some(of), game, false, false, Some(reason)) {
        log::warn!("[vfx check] {}: {e}", utoc.display());
    }
}

/// A mod an update found nothing to rebuild in (its report said Nothing to update), or one Check for VFX update looked at
/// (xtra_vfx_check.rs): its .utoc's size and time then, and the game's last update then. Until one of them changes it is
/// not flagged, or, when the check found it `outdated`, flagged whatever its date.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
struct Checked {
    #[serde(default)]
    generation: String,
    #[serde(default)]
    unknown: Option<String>,
    #[serde(default)]
    parser: String,
    size: u64,
    modified: u64,
    game: u64,
    #[serde(default)]
    outdated: bool,
    /// written by an update that rewrites older material layouts (xtra_mi_layout.rs): an earlier "nothing to update"
    /// could not read such materials, so it does not stop that flag
    #[serde(default)]
    material_layout: bool,
    /// outdated because its material instances are in an older property layout (whatever its date says)
    #[serde(default)]
    old_layout: bool,
    /// an update read every animation in it in today's layout (xtra_mi_layout.rs told each one) and found nothing to
    /// rewrite: the date rule for animations made before the game update stops flagging it
    #[serde(default)]
    anims_told: bool,
    #[serde(default)]
    layout_evidence: bool,
}

impl Checked {
    fn needs_layout_check(&self) -> bool {
        self.old_layout && !self.layout_evidence
    }

    fn finding(&self) -> Option<bool> {
        (self.unknown.is_none() && !self.needs_layout_check()).then_some(self.outdated)
    }

    // A current updater stamp suppresses a shader-only verdict below. Still scan its package names.
    fn report_before_names(&self, stamped: impl FnOnce() -> bool) -> bool {
        self.finding() == Some(true) && (self.old_layout || !stamped())
    }
}

pub(crate) fn checked_store() -> PathBuf {
    crate::app_dir().join("repakxtra-vfx-checked.json")
}

/// The native reader's answers, beside `store`: an app without that reader takes any answer in the shared file for its own.
pub(crate) fn native_store(store: &Path) -> PathBuf {
    store.with_extension("native.json")
}

type CheckedRecords = HashMap<String, Checked>;
static CHECKED: Mutex<Option<([Vec<u8>; 2], Arc<CheckedRecords>)>> = Mutex::new(None);

// Other copies can replace the store. Compare the small JSON itself, including same-size, same-time changes.
fn checked_snapshot(store: &Path) -> Arc<CheckedRecords> {
    let bytes = [store, &native_store(store)].map(|file| crate::xtra_datadir::read_store(file).unwrap_or_default());
    let mut saved = CHECKED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, records)) = saved.as_ref().filter(|(old, _)| *old == bytes) { return records.clone(); }
    let mut records = serde_json::from_slice::<CheckedRecords>(&bytes[0]).unwrap_or_default();
    records.extend(serde_json::from_slice::<CheckedRecords>(&bytes[1]).unwrap_or_default());
    let records = Arc::new(records);
    *saved = Some((bytes, records.clone()));
    records
}

fn load_checked(store: &Path) -> CheckedRecords {
    (*checked_snapshot(store)).clone()
}

pub(crate) fn checked_key(utoc: &Path) -> String {
    utoc.to_string_lossy().replace('\\', "/").to_lowercase()
}

/// A record's key in a store kept per decoder (xtra_vfx parser_id, or a USMAP id that includes it). The stable, test and
/// dev copies decode with their own tools: with one record per mod each switch replaced the other's answers and the next
/// launch read every mod again (268 records across 6 decoders, 2026-11-04).
pub(crate) fn decoder_key(utoc: &Path, decoder: &str) -> String {
    format!("{}|{decoder}", checked_key(utoc))
}

/// A store's record for `utoc` under `decoder`, else the one written before records were kept per decoder (the caller
/// still compares the decoder written inside it).
pub(crate) fn record_of<'a, T>(all: &'a HashMap<String, T>, utoc: &Path, decoder: &str) -> Option<&'a T> {
    all.get(&decoder_key(utoc, decoder)).or_else(|| all.get(&checked_key(utoc)))
}

pub(crate) fn file_stamp(utoc: &Path) -> Option<(u64, u64)> {
    let m = std::fs::metadata(utoc).ok()?;
    Some((m.len(), m.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs()))
}

/// What was found about `utoc` as the file it is now and in this game: Some(outdated), or None (nothing yet, or it changed).
#[cfg(test)]
fn checked_now(store: &HashMap<String, Checked>, utoc: &Path, game_updated: u64) -> Option<bool> {
    checked_record(store, utoc, (game_updated, "stock")).map(|c| c.outdated)
}

/// The record of `utoc` as it is now, for this game: kept per decoder (decoder_key), this decoder's own first, else a
/// clearance any decoder wrote, else a finding any decoder wrote.
fn checked_record<'a>(store: &'a HashMap<String, Checked>, utoc: &Path, game: (u64, &str)) -> Option<&'a Checked> {
    record_by(&crate::xtra_native_route::readers(), store, utoc, game)
}

/// Every record of each mod (checked_key), for a caller that looks up many: the store is gone through once, not once a mod.
fn by_mod(store: &CheckedRecords) -> HashMap<&str, Vec<&Checked>> {
    let mut mods: HashMap<&str, Vec<&Checked>> = HashMap::new();
    for (k, c) in store { mods.entry(k.split('|').next().unwrap_or(k)).or_default().push(c); }
    mods
}

fn is_native(c: &Checked) -> bool {
    c.parser.starts_with(crate::xtra_native_route::NATIVE)
}

/// A native reader's answer only counts for that very reader, while it is asked.
fn record_by<'a>(readers: &[&str], store: &'a HashMap<String, Checked>, utoc: &Path, (game_updated, generation): (u64, &str)) -> Option<&'a Checked> {
    let key = checked_key(utoc);
    let records: Vec<&Checked> = store.iter().filter(|(k, _)| k.strip_prefix(key.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with('|'))).map(|(_, c)| c).collect();
    record_in(readers, &records, utoc, (game_updated, generation))
}

/// `record_by`, among the records of this mod.
fn record_in<'a>(readers: &[&str], records: &[&'a Checked], utoc: &Path, (game_updated, generation): (u64, &str)) -> Option<&'a Checked> {
    let stamp = std::cell::OnceCell::new();
    let of_mod = || {
        records
            .iter()
            .copied()
            .filter(|c| (!is_native(c) || readers.contains(&c.parser.as_str())) && game_updated <= c.game && c.generation == generation
                && *stamp.get_or_init(|| crate::xtra_vfx_names::current_stamp(utoc)) == Some((c.size, c.modified)))
    };
    // this decoder's own record first, else another's (the other edition, or the app before its last update): a mod
    // found built for an older game keeps its badge through an app update, until this decoder's own scan looks again
    readers.iter().find_map(|r| of_mod().find(|c| c.parser == *r)).or_else(|| of_mod().find(|c| !c.outdated && c.unknown.is_none())).or_else(|| of_mod().find(|c| c.unknown.is_none()))
}

/// A "nothing to update" for `utoc` as it is now, from an update that rewrites older material layouts.
#[cfg(test)]
fn layout_cleared(store: &HashMap<String, Checked>, utoc: &Path, game_updated: u64) -> bool {
    checked_record(store, utoc, (game_updated, "stock")).is_some_and(|c| !c.outdated && c.unknown.is_none() && c.material_layout)
}

/// The user's Nothing to update and the background check can write the Checked store at once: one read-modify-write at a time.
static CHECKED_WRITING: Mutex<()> = Mutex::new(());

fn save_checked(store: &Path, all: &HashMap<String, Checked>) -> Result<(), String> {
    for (file, text) in checked_texts(store, all)? {
        let tmp = file.with_extension("json.tmp");
        std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &file).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The shared file and, once there is a native answer, the file beside it.
fn checked_texts(store: &Path, all: &HashMap<String, Checked>) -> Result<Vec<(PathBuf, String)>, String> {
    let (native, shared): (HashMap<_, _>, HashMap<_, _>) = all.iter().partition(|(_, c)| is_native(c));
    let text = |of: &HashMap<&String, &Checked>| serde_json::to_string(of).map_err(|e| e.to_string());
    let mut files = vec![(store.to_path_buf(), text(&shared)?)];
    let beside = native_store(store);
    if !native.is_empty() || beside.exists() { files.push((beside, text(&native)?)); }
    Ok(files)
}

/// What a check found about the mod at `utoc` in the game update at `from` (or later), carried to `to`: the scan found the
/// game rewrote none of its packages since, so the same files give the same answer.
pub(crate) fn carry_checked(utoc: &Path, from: (u64, &str), to: (u64, &str)) {
    let _one = CHECKED_WRITING.lock().unwrap_or_else(|e| e.into_inner());
    let (store, key, stamp) = (checked_store(), checked_key(utoc), crate::xtra_vfx_names::current_stamp(utoc));
    let mut all = load_checked(&store);
    let mut moved = false;
    for (k, c) in all.iter_mut() {
        if k.strip_prefix(key.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with('|')) && stamp == Some((c.size, c.modified)) && (c.game, c.generation.as_str()) == from {
            c.game = to.0;
            c.generation = to.1.to_owned();
            moved = true;
        }
    }
    if moved {
        if let Err(e) = save_checked(&store, &all) {
            log::warn!("[vfx check] {}: {e}", utoc.display());
        }
    }
}

/// Keep the result only for the bundle that the scan read.
fn remember_checked(store: &Path, utoc: &Path, of: Option<(u64, u64)>, game: (u64, &str), outdated: bool, old_layout: bool, unknown: Option<String>) -> Result<(), String> {
    save_finding(store, utoc, Evidence::Scan(of, crate::xtra_vfx::parser_id()), game, outdated, old_layout, unknown)
}

enum Evidence<'a> {
    /// the files it read, and which decoder read them
    Scan(Option<(u64, u64)>, &'a str),
    Update { snapshot: &'a str, anims_told: bool },
}

fn save_finding(store: &Path, utoc: &Path, evidence: Evidence<'_>, game: (u64, &str), outdated: bool, old_layout: bool, unknown: Option<String>) -> Result<(), String> {
    let _one = CHECKED_WRITING.lock().unwrap_or_else(|e| e.into_inner());
    let ((size, modified), anims_told, reader) = match evidence {
        Evidence::Scan(of, reader) => {
            let Some(now) = crate::xtra_vfx_names::current_stamp(utoc) else { return Ok(()) };
            if of.is_some_and(|read| read != now) { return Ok(()); }
            (now, false, reader)
        }
        Evidence::Update { snapshot, anims_told } => {
            let files = crate::xtra_vfx_names::confirm_snapshot(utoc, snapshot)?;
            (crate::xtra_vfx_names::bundle_stamp(&files), anims_told, crate::xtra_vfx::parser_id())
        }
    };
    let mut all = load_checked(store);
    if !put_finding(&mut all, reader, utoc, ((size, modified), anims_told), game, outdated, old_layout, unknown) { return Ok(()); }
    save_checked(store, &all)
}

/// The material answers, held so that no other writer comes between reading and saving them.
pub(crate) struct Findings {
    _one: std::sync::MutexGuard<'static, ()>,
    all: HashMap<String, Checked>,
}

impl Findings {
    pub(crate) fn hold() -> Findings {
        let _one = CHECKED_WRITING.lock().unwrap_or_else(|e| e.into_inner());
        Findings { _one, all: load_checked(&checked_store()) }
    }
    /// What the scan found of the files with this bundle_stamp, in this game.
    pub(crate) fn found(&mut self, utoc: &Path, of: (u64, u64), game: (u64, &str), outdated: bool, old_layout: bool) {
        put_finding(&mut self.all, crate::xtra_native_route::MATERIALS, utoc, (of, false), game, outdated, old_layout, None);
    }
    /// It told, and there is nothing to say: an earlier "not known" goes.
    pub(crate) fn settled(&mut self, utoc: &Path) {
        drop_uncertain(&mut self.all, &HashSet::from([checked_key(utoc)]));
    }
    pub(crate) fn texts(&self) -> Result<Vec<(PathBuf, String)>, String> {
        checked_texts(&checked_store(), &self.all)
    }
}

/// Whether the answer went in.
#[allow(clippy::too_many_arguments)]
fn put_finding(all: &mut HashMap<String, Checked>, reader: &str, utoc: &Path, ((size, modified), anims_told): ((u64, u64), bool), game: (u64, &str), outdated: bool, old_layout: bool, unknown: Option<String>) -> bool {
    // An inconclusive scan cannot replace a verified repair or a confirmed fault in the same file and game.
    if unknown.is_some() && checked_record(all, utoc, game).and_then(Checked::finding).is_some() { return false; }
    // both writers read the material layout first (pipeline.ts relayout, xtra_vfx_check.rs): a "nothing" from them holds for it
    // Older apps do not understand unknown: retain their warning rather than granting a false clearance.
    let outdated = outdated || unknown.is_some();
    // a clearance holds for every decoder (as before records were kept per decoder): it replaces their findings too
    // a native answer is read before the others' findings, and leaves them for when it is not read any more
    let (key, native) = (checked_key(utoc), reader.starts_with(crate::xtra_native_route::NATIVE));
    let stays = |c: &Checked| !is_native(c) && if native { c.finding().is_some() } else { outdated && !c.needs_layout_check() };
    all.retain(|k, c| stays(c) || !k.strip_prefix(key.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with('|')));
    all.insert(decoder_key(utoc, reader), Checked { unknown, parser: reader.to_string(), size, modified, game: game.0, generation: game.1.to_owned(), outdated, material_layout: true, old_layout, layout_evidence: true, anims_told });
    true
}

/// When the game was last updated (its newest container's time), for the mods folder `mods_dir`. 0 when not known.
/// The background checks' progress line (custom/brokenMods.ts): which check, the mod it is on and its place in the
/// list. Sent only for a mod about to be read, never for one already checked.
pub(crate) fn scan_progress(app: &tauri::AppHandle, step: &'static str, at: usize, total: usize, mod_path: &Path) {
    use tauri::Emitter;
    let _ = app.emit("mod-scan-progress", serde_json::json!({ "step": step, "at": at + 1, "total": total, "path": mod_path.to_string_lossy() }));
}

pub(crate) fn game_updated(mods_dir: &Path) -> u64 {
    paks_dir(mods_dir).map_or(0, |p| game_containers(&p).iter().map(|c| c.2).max().unwrap_or(0))
}

/// What a check found about the mod at `utoc` (xtra_vfx_check.rs), kept until the mod or the game changes. `old_layout`:
/// it is outdated for material instances in an older property layout.
/// `of`: the file it read (remember_checked). `game`: the game it was checked in (game_updated). `reader`: the decoder that read it.
pub(crate) fn record_check(reader: &str, game: (u64, &str), utoc: &Path, of: (u64, u64), outdated: bool, old_layout: bool) -> Result<(), String> {
    save_finding(&checked_store(), utoc, Evidence::Scan(Some(of), reader), game, outdated, old_layout, None)
}

/// An update of `mod_path` said Nothing to update: Needs VFX update stops flagging it until the mod or the game changes.
/// `anims_told`: the update's layout pass told every file's layout and none needed rewriting, its animations included.
#[tauri::command(async)]
/// `game`: the game build the update read (pipeline.ts), else the one installed now: a patch after its last check gets no clearance.
pub fn xtra_vfx_no_update(mod_path: String, snapshot: String, anims_told: Option<bool>, game: Option<u64>, generation: String, state: State<'_, Arc<Mutex<AppState>>>) -> Result<(), String> {
    let mods_dir = state.lock().unwrap().game_path.clone();
    if paks_dir(&mods_dir).and_then(|p| crate::xtra_vfx::build_hash(&p)).as_ref() != Some(&generation) {
        return Err(GAME_CHANGED.to_owned());
    }
    let utoc = selected_toc(Path::new(&mod_path))?;
    let evidence = Evidence::Update { snapshot: &snapshot, anims_told: anims_told == Some(true) };
    save_finding(&checked_store(), &utoc, evidence, (game.unwrap_or_else(|| game_updated(&mods_dir)), &generation), false, false, None)
}

/// The Mod Updater's last finished attempt that left a mod as it was: "failed", or "waiting" when it found the mod needs
/// the game's new mappings (USMAP) first. It holds while the mod's file, the game build and the saved USMAP stay as they
/// were, so through restarts the Library's Needs update stays cleared (failed) or reads Waiting for mappings (waiting),
/// and a new game build, a new copy of the mod or new mappings let the checks judge it again.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Outcome {
    #[serde(default)]
    decrypt_only: bool,
    #[serde(default)]
    generation: String,
    pub status: String,
    #[serde(default)]
    pub error: String,
    /// what its Failed row offers: "best" (Retry in Best effort), "again" (Try again) or "page" (a newer copy)
    #[serde(default)]
    pub next: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    modified: u64,
    #[serde(default)]
    game: u64,
    #[serde(default)]
    usmap: String,
}

fn outcome_store() -> PathBuf {
    crate::app_dir().join("repakxtra-vfx-outcomes.json")
}

fn load_outcomes(store: &Path) -> HashMap<String, Outcome> {
    std::fs::read_to_string(store).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// A USMAP file's name, size and time (never its folder): an outcome made with other mappings no longer holds, a file
/// replaced under the same name included.
pub(crate) fn usmap_id(path: &str) -> String {
    let p = Path::new(path);
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match file_stamp(p) { Some((size, modified)) => format!("{name}|{size}|{modified}"), None => name }
}

/// The saved USMAP's id (usmap_id).
fn usmap_name() -> String {
    crate::vfx_updater::commands::saved_usmap_path().map(|u| usmap_id(&u)).unwrap_or_default()
}

// A retry from a kept original depends on both bundles, even when the selected partial is unchanged.
fn outcome_stamp(utoc: &Path, expected: Option<(&str, &str)>, decrypt_only: bool) -> Result<(u64, u64), String> {
    use crate::xtra_vfx_names::{bundle_stamp, checked_files, confirm_snapshot};
    let mut files = match expected {
        Some((selection, _)) => confirm_snapshot(utoc, selection)?,
        None => checked_files(utoc)?,
    };
    if decrypt_only { return Ok(bundle_stamp(&files)); }
    if let Some(original) = crate::xtra_vfx::original_of(utoc) {
        files.extend(match expected {
            Some((selection, source)) if selection != source => confirm_snapshot(&original, source)?,
            _ => checked_files(&original)?, // the run read the mod itself (one just installed), or none did
        });
    } else if expected.is_some_and(|(selection, source)| selection != source) {
        return Err("The original changed during repair. Run the update again.".into());
    }
    Ok(bundle_stamp(&files))
}

fn mod_stamp(utoc: &Path, decrypt_only: bool) -> Option<(u64, u64)> {
    outcome_stamp(utoc, None, decrypt_only).ok()
}

/// Whether `o` still describes the mod: the same file, game build and mappings it was recorded with.
fn outcome_holds(o: &Outcome, stamp: Option<(u64, u64)>, (game, generation): (u64, &str), usmap: &str) -> bool {
    stamp == Some((o.size, o.modified)) && o.game == game && o.usmap == usmap && !generation.is_empty() && o.generation == generation
}

static OUTCOMES_WRITING: Mutex<()> = Mutex::new(());

/// Records (or with no `status`, forgets) the Mod Updater's outcome for `mod_path` (pipeline.ts, when a run ends).
#[tauri::command(async)]
/// `usmap` and `game`: the mappings and game build the run read (else the ones now): a run that ends after a new download
/// or a game patch keeps its own, so its outcome does not hold for the new ones.
pub fn xtra_vfx_outcome(mod_path: String, status: Option<String>, error: Option<String>, next: Option<String>, usmap: Option<String>, game: Option<u64>, generation: Option<String>, snapshot: Option<String>, source_snapshot: Option<String>, decrypt_only: Option<bool>, state: State<'_, Arc<Mutex<AppState>>>) -> Result<(), String> {
    let mods_dir = state.lock().unwrap().game_path.clone();
    let utoc = crate::xtra_vfx_check::selected_toc(Path::new(&mod_path))?;
    let _one = OUTCOMES_WRITING.lock().unwrap_or_else(|e| e.into_inner());
    let store = outcome_store();
    let current = || paks_dir(&mods_dir).and_then(|p| crate::xtra_vfx::build_hash(&p)).unwrap_or_default();
    let mut all = load_outcomes(&store);
    match status {
        None => { if all.remove(&checked_key(&utoc)).is_none() { return Ok(()); } }
        Some(status) => {
            let selection = snapshot.as_deref().ok_or("No checked mod files")?;
            let decrypt_only = decrypt_only.unwrap_or(false);
            let (size, modified) = outcome_stamp(&utoc, Some((selection, source_snapshot.as_deref().unwrap_or(selection))), decrypt_only)?;
            all.insert(checked_key(&utoc), Outcome { decrypt_only, generation: generation.unwrap_or_else(current), status, error: error.unwrap_or_default(), next: next.unwrap_or_default(), size, modified, game: game.unwrap_or_else(|| game_updated(&mods_dir)),
                usmap: usmap.map(|u| usmap_id(&u)).unwrap_or_else(usmap_name) });
        }
    }
    // bounded: outcomes that no longer hold go first (a mod updated, removed or made for an older game)
    if all.len() > 1000 {
        let (game, usmap) = (game_updated(&mods_dir), usmap_name());
        let build = current();
        all.retain(|k, o| outcome_holds(o, mod_stamp(Path::new(k), o.decrypt_only), (game, &build), &usmap));
    }
    let tmp = store.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string(&all).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &store).map_err(|e| e.to_string())
}

/// The outcomes of `mod_paths` that still hold, by the path asked for.
#[tauri::command(async)]
pub fn xtra_vfx_outcomes(mod_paths: Vec<String>, state: State<'_, Arc<Mutex<AppState>>>) -> HashMap<String, Outcome> {
    let mods_dir = state.lock().unwrap().game_path.clone();
    let (all, game, usmap) = (load_outcomes(&outcome_store()), game_updated(&mods_dir), usmap_name());
    let Some(build) = paks_dir(&mods_dir).and_then(|p| crate::xtra_vfx::build_hash(&p)) else { return HashMap::new() };
    mod_paths
        .into_iter()
        .filter_map(|p| {
            let utoc = crate::xtra_vfx_check::selected_toc(Path::new(&p)).ok()?;
            let o = all.get(&checked_key(&utoc)).filter(|o| outcome_holds(o, mod_stamp(&utoc, o.decrypt_only), (game, &build), &usmap))?.clone();
            Some((p, o))
        })
        .collect()
}

/// Drops every record of `utocs` (checked_key, any decoder) from the JSON store at `store`. How many went.
fn forget_in(store: &Path, utocs: &HashSet<String>) -> usize {
    let Some(mut all) = crate::xtra_datadir::read_store(store).ok().and_then(|b| serde_json::from_slice::<serde_json::Map<String, serde_json::Value>>(&b).ok()) else { return 0 };
    let before = all.len();
    all.retain(|k, _| !utocs.contains(k.split('|').next().unwrap_or_default()));
    let gone = before - all.len();
    if gone > 0 {
        let _ = std::fs::write(store, serde_json::Value::Object(all).to_string());
    }
    gone
}

/// The Mod Updater's Scan: the background checks forget these mods, so the run it starts reads each one fresh. A
/// clearance (Nothing to update) stays: the fresh check overwrites it only with what it finds.
#[tauri::command]
pub async fn xtra_scan_forget(mod_paths: Vec<String>) -> Result<usize, String> {
    tauri::async_runtime::spawn_blocking(move || match crate::xtra_vfx::wait_for_ending() {
        true => Ok(scan_forget(mod_paths)),
        false => Err("A scan that was stopped is still ending.".into()),
    })
    .await
    .map_err(|e| e.to_string())?
}

fn rescan_tocs(mod_paths: &[String]) -> HashSet<PathBuf> {
    mod_paths.iter().map(|p| {
        let path = Path::new(p);
        selected_toc(path).unwrap_or_else(|_| companion(path, "utoc"))
    }).collect()
}

pub(crate) fn scan_forget(mod_paths: Vec<String>) -> usize {
    for path in &mod_paths { crate::xtra_never_touch::forget_notice(Path::new(path)); }
    let forgotten = rescan_tocs(&mod_paths);
    UNNAMED.lock().unwrap_or_else(|e| e.into_inner()).retain(|(u, ..), _| !forgotten.contains(u));
    for u in &forgotten {
        crate::xtra_uat_cli::forget_partial(u);
        let _ = std::fs::remove_file(name_check_file(&crate::app_dir(), u));
    }
    let utocs: HashSet<String> = forgotten.iter().map(|p| checked_key(p)).collect();
    forget_checks(&checked_store(), &utocs);
    crate::xtra_scan_native::ask_again(&utocs);
    crate::xtra_unjudged::forget(&utocs);
    [crate::xtra_vfx_check::scan_store(), crate::xtra_layout::store(), crate::xtra_niagara::layout_store(), crate::xtra_unjudged::store(), crate::xtra_mesh::unjudged_store(), crate::xtra_anims::store()]
        .iter()
        .map(|s| forget_in(s, &utocs))
        .sum::<usize>()
        + crate::xtra_mesh::forget(&utocs)
}

fn name_check_file(dir: &Path, toc: &Path) -> PathBuf {
    dir.join("mod-package-names").join(format!("{:016x}.json", fingerprint(&checked_key(toc))))
}

// Save only the name comparison so fixes, other findings and dismissals still apply on every Library check.
#[derive(serde::Serialize, serde::Deserialize, PartialEq)]
struct NameCheck {
    files: crate::xtra_uat_cli::Files,
    game: String,
    mappings: String, // includes the decoder
    reader: String,
}

/// Whether a name is wrong, and what to keep of a new answer (NameCheck::keep) once the game is known to be the one it was read from.
fn name_check(file: &Path, key: impl Fn() -> Option<NameCheck>, read: impl FnOnce() -> Result<bool, String>) -> Result<(bool, Option<NameCheck>), String> {
    let Some(before) = key() else { return Ok((read()?, None)) };
    if let Some((saved, wrong)) = std::fs::read(file).ok().and_then(|b| serde_json::from_slice::<(NameCheck, bool)>(&b).ok()) {
        crate::xtra_look::again();
        if saved == before && key().as_ref() == Some(&before) { return Ok((wrong, None)); }
    }
    let wrong = read()?;
    crate::xtra_look::again();
    if key().as_ref() != Some(&before) { return Err("its files changed while they were read".into()); }
    Ok((wrong, Some(before)))
}

impl NameCheck {
    fn keep(&self, file: &Path, wrong: bool) {
        if let Some(dir) = file.parent().filter(|d| std::fs::create_dir_all(d).is_ok()) {
            if let Ok(mut tmp) = tempfile::NamedTempFile::new_in(dir) {
                if serde_json::to_writer(tmp.as_file_mut(), &(self, wrong)).is_ok() { let _ = tmp.persist(file); }
            }
        }
    }
}

type Stock = Result<Arc<crate::xtra_iostore_read::Index>, String>;

/// Runs `work` on threads of its own: one of the pool's that waits here can take up another task of its loop, which would wait for this very work.
fn beside_the_pool<T: Send>(work: impl FnOnce() -> Result<T, String> + Send) -> Result<T, String> {
    let run = || rayon::ThreadPoolBuilder::new().build().map_err(|e| e.to_string())?.install(work);
    std::thread::scope(|s| s.spawn(run).join()).unwrap_or_else(|_| Err("The game's files could not be read".into()))
}

fn numbered_mismatch(stock: &dyn Fn() -> Stock, toc: &Path, files: &[String], game: &str, mappings: &str) -> Result<(bool, Option<NameCheck>), String> {
    if !files.iter().any(|p| crate::xtra_iostore_read::numbered_package(p)) { return Ok((false, None)); }
    let key = || {
        if mappings.is_empty() || game.is_empty() || toc.to_str().is_none() { return None; }
        crate::xtra_iostore_read::generation(toc).ok()?;
        Some(NameCheck {
            files: crate::xtra_vfx_names::checked_files(toc).ok()?,
            game: game.to_owned(),
            mappings: mappings.to_owned(),
            reader: env!("REPAKXTRA_NAME_LOGIC").into(),
        })
    };
    // The caller rechecks this game generation before handing out any answer, including a cache hit.
    name_check(&name_check_file(&crate::app_dir(), toc), key, || crate::xtra_vfx_names::mismatch(stock, toc, files))
}

/// The mods (of `mod_paths`) that will not work, or may crash, in the installed game. Empty when the game's assets
/// cannot be read (no game folder, a custom mods folder outside the game).
#[tauri::command]
pub async fn xtra_broken_mods(updater_list: Option<bool>, judged: Option<bool>, app: tauri::AppHandle, mod_paths: Vec<String>, state: State<'_, Arc<Mutex<AppState>>>) -> Result<Answer, String> {
    broken_mods(updater_list, judged, Some(app), mod_paths, state.inner().clone()).await
}

/// xtra_broken_mods. `app`: who hears of its progress.
pub(crate) async fn broken_mods(updater_list: Option<bool>, judged: Option<bool>, app: Option<tauri::AppHandle>, mod_paths: Vec<String>, state: Arc<Mutex<AppState>>) -> Result<Answer, String> {
    // repakxtra: `judged` asks for the mods this check judged too (brokenMods.ts: only those end a dismissal on no verdict)
    let answer = move |verdicts: Vec<Shown>, judged_paths: Vec<String>, material_rechecks: Vec<String>, made: Vec<crate::xtra_stamp::Made>| if judged == Some(true) { Answer::Judged { verdicts, judged: judged_paths, material_rechecks, made } } else { Answer::List(verdicts) };
    let paused = crate::xtra_vfx::list_stop();
    let stop = move || updater_list == Some(true) && paused();
    tauri::async_runtime::spawn_blocking(move || {
        if stop() { return Err(crate::xtra_vfx::LIST_PAUSED.into()); }
        crate::xtra_never_touch::new_scan(); // repakxtra: a never-touch answer not known last time is read again
        let mods_dir = state.lock().unwrap().game_path.clone();
        let made_only = || if judged == Some(true) { crate::xtra_stamp::made_mods(&mod_paths, &mods_dir) } else { Vec::new() };
        let Some(paks) = paks_dir(&mods_dir) else { return Ok(answer(Vec::new(), Vec::new(), Vec::new(), made_only())) };
        let containers = game_containers(&paks);
        let Some(game) = game_assets_if(&paks, || !stop() && !crate::xtra_vfx::game_running()) else {
            if stop() { return Err(crate::xtra_vfx::LIST_PAUSED.into()); }
            // not read while the game runs: the badges so far stay (brokenMods.ts keeps them on an error), and the next
            // focus without the game reads it
            if crate::xtra_vfx::game_running() {
                crate::xtra_vfx::note_stopped();
                return Err("The game's file list is read once the game is closed.".to_string());
            }
            if !containers.is_empty() && build_key(&game_containers(&paks)) != build_key(&containers) {
                crate::xtra_vfx::note_stopped();
                return Err(GAME_CHANGED.to_string());
            }
            return Ok(answer(Vec::new(), Vec::new(), Vec::new(), made_only())); // the game's list unread: nothing judged
        };
        let game_updated = containers.iter().map(|c| c.2).max().unwrap_or(0);
        let build_id = game_identity_now(&containers); // repakxtra: what a dismissal holds for (notice_stamp), None unread
        let stamps = crate::xtra_stamp::load_all();
        let base = |p: &Path| crate::xtra_bundle::base(p).to_string_lossy().to_lowercase();
        let installed_mods: HashSet<String> = mod_paths.iter().map(|p| base(Path::new(p))).collect();
        let checked = checked_snapshot(&checked_store());
        let (records, readers) = (by_mod(&checked), crate::xtra_native_route::readers());
        let (layouts, usmap_id) = (crate::xtra_layout::load_done(), crate::xtra_layout::usmap_id());
        let build = crate::xtra_vfx::build_hash(&paks).ok_or(GAME_CHANGED)?;
        let meshes = crate::xtra_mesh::load_done();
        let (anims, anims_id) = (crate::xtra_anims::load_done(), crate::xtra_anims::scan_id_in(&usmap_id, &build));
        let listed = whole_list(&game);
        let niagara_layouts = crate::xtra_niagara::known_layouts(&paks);
        let saved_record = |utoc: &Path| records.get(checked_key(utoc).as_str()).and_then(|of| record_in(&readers, of, utoc, (game_updated, &build)));
        // an update beside it: <name>_UPDATED next to the original, or the original renamed <name>_BROKEN next to the update
        // each folder's stems, so an _UPDATED name that takes the priority (two originals that would clash) is found
        let mut by_dir: HashMap<PathBuf, crate::xtra_vfx::UpdateNames> = HashMap::new();
        for p in &mod_paths {
            let p = Path::new(p);
            if let Some(d) = p.parent() {
                by_dir.entry(d.to_path_buf()).or_default().add(p);
            }
        }
        let none = crate::xtra_vfx::UpdateNames::default();
        let has_fix = |path: &Path| {
            let stem = crate::xtra_bundle::stem_of(path);
            let siblings = path.parent().and_then(|d| by_dir.get(d)).unwrap_or(&none);
            // and <name>_ORIGINAL beside its partial update (<name>_PARTIAL): kept for a full update later, not flagged now
            let partial = crate::xtra_vfx::original_stem(&stem).eq_ignore_ascii_case(&stem).then(|| crate::xtra_vfx::partial_stem(&stem));
            [siblings.fixed(&stem), crate::xtra_vfx::unbroken_stem(&stem)]
                .iter()
                .chain(partial.iter())
                .any(|fixed| !fixed.eq_ignore_ascii_case(&stem) && installed_mods.contains(&base(&path.with_file_name(format!("{fixed}.pak")))))
                // an older update (<name>_UPDATED) whose own update took the mod's name (<name>, made here for this game):
                // each run made <name> again and left this one flagged, back under Needs an update with nothing said
                || crate::xtra_vfx::update_base_stem(&stem).is_some_and(|b| {
                    let newer = path.with_file_name(format!("{b}.pak"));
                    installed_mods.contains(&base(&newer)) && crate::xtra_stamp::of_in(&stamps, &newer).is_some_and(|s| s.current(game_updated, &build))
                })
        };
        // A stable refusal needs a change to the game, decoder or mappings before the kept original is useful again.
        let full_possible = crate::xtra_niagara::saved_usmap_matches(&paks);
        let current_mappings = std::sync::OnceLock::new();
        let can_finish = |path: &Path| {
            let stem = crate::xtra_bundle::stem_of(path);
            full_possible
                && crate::xtra_vfx::partial_stem(&stem).eq_ignore_ascii_case(&stem)
                && installed_mods.contains(&base(&path.with_file_name(format!("{}.pak", crate::xtra_vfx::original_stem(&stem)))))
                && crate::xtra_stamp::of_in(&stamps, path).is_none_or(|s| s.can_retry_effects(game_updated, &build,
                    current_mappings.get_or_init(|| crate::vfx_updater::commands::saved_usmap_path().map(|u| crate::xtra_niagara::retry_mappings(&u)).unwrap_or_default())))
        };
        // every mod that has a container has it listed for class marks (class_marks_of)
        use rayon::prelude::*;
        let game_key = build_key(&containers);
        let with_classes: Vec<PathBuf> = mod_paths
            .par_iter()
            .filter_map(|p| crate::xtra_look::once(|| {
                if stop() { return None; }
                let path = PathBuf::from(p);
                if crate::xtra_setup::is_managed_loader(&path) || crate::xtra_builtins::in_folder(&path) { return None; }
                let utoc = selected_toc(&path).ok().filter(|u| crate::xtra_look::is_file(u))?;
                let details = crate::compute_mod_details_for(&path, utoc.clone(), &state).ok()?;
                if !details.files.iter().any(|f| is_package(f)) { return None; }
                // one without animations whose listing has a class it cannot name (a Project Galacta skin's own) is not listed again at every check
                let emote = details.files.iter().any(|f| is_package(f) && is_animation(&match_key(f)));
                if !emote {
                    let files = crate::xtra_uat_cli::files_of(&utoc);
                    // Partial answers depend on the script objects in global.ucas, even after a same-size replacement.
                    if files.as_ref().is_some_and(|f| crate::xtra_uat_cli::partial(&utoc, f, &build))
                        || UNNAMED.lock().unwrap_or_else(|e| e.into_inner()).get(&(utoc.clone(), files, build.clone())).is_some_and(Option::is_none) { return None; }
                }
                Some(utoc)
            }))
            .collect();
        let asked: Vec<PathBuf> = mod_paths.par_iter().filter_map(|p| selected_toc(Path::new(p)).ok()).collect();
        let (marked, unread) = class_marks_of(app.as_ref(), &paks, &mods_dir, (&game_key, &build), &asked, &with_classes, &stop);
        let marked = without_disputed(marked, &crate::xtra_scan_native::disputed(&build));
        // of a mod without animations only what this very game's listing says: an emote keeps its badge while the listing waits
        // stale only of an animation mod, as main lists only those: proven on emote notifies only (uassettool-patches 0027). Of
        // any other mod a stale package says nothing, and neither do its other marks: the Mod Updater would fail on the stale one
        let marks_of = |utoc: &Path, emote: bool| marked.get(utoc).filter(|&&(_, _, s)| emote || s == 0).copied().filter(|(damaged, moved, stale)| {
            damaged + moved + stale > 0 && (emote || crate::xtra_uat_cli::files_of(utoc).and_then(|files| crate::xtra_uat_cli::saved_for_game(utoc, files, &game_key)).is_some())
        }).unwrap_or_default();
        let is_emote = |path: &Path, toc: &Path| crate::compute_mod_details_for(&path.to_path_buf(), toc.to_owned(), &state).is_ok_and(|d| d.files.iter().any(|f| is_package(f) && is_animation(&match_key(f))));
        // opened once, by the first mod that needs it: each ask of it looks at every file of the game, and the game is compared before anything is kept or handed out
        let opened = std::sync::OnceLock::<Stock>::new();
        let stock = || opened.get_or_init(|| beside_the_pool(|| crate::xtra_iostore_read::Index::stock(&paks, &crate::xtra_iostore_read::aes_key()))).clone();
        let incomplete = Mutex::new(HashSet::new());
        let names = Mutex::new(Vec::new());
        let not_judged = |p| { incomplete.lock().unwrap_or_else(|e| e.into_inner()).insert(p); };
        let mut verdicts = mod_paths
            .par_iter()
            .filter_map(|p| crate::xtra_look::once(|| {
                if stop() { not_judged(p.as_str()); return None; } // not judged: says nothing about a dismissal
                let path = PathBuf::from(p);
                if crate::xtra_setup::is_managed_loader(&path) { return None; }
                // repakxtra: another app's built-in is judged by the game build its app last built it for
                if crate::xtra_builtins::in_folder(&path) {
                    return crate::xtra_builtins::outdated_elsewhere(&path, &paks)
                        .map(|reason| Verdict { path: p.clone(), kind: "risky", reason, stale_niagara: 0, usmap_wait: 0, off_only: false, crash: false });
                }
                // a class the game no longer has (stale): before any verdict that offers the Mod Updater, which would fail
                // on it, and its saved failure would then hide every badge
                // (of a mod without animations only by this game's own listing, as the other marks: marks_of)
                let Ok(utoc) = selected_toc(&path) else { not_judged(p.as_str()); return None };
                let stale = marked.get(&utoc).map_or(0, |m| m.2);
                let stale = if stale > 0 && is_emote(&path, &utoc) { stale } else { 0 };
                if stale > 0 {
                    return Some(stale_verdict(&p, stale));
                }
                // a never-touch mod shows no Needs update, so one found here must not end the search for a May crash or Broken
                let never = || never_update_at(&path, &build) == Some(true);
                // and its original is judged itself, off too: no update of it will take its place, and a switch starts no new check
                let fixed = || has_fix(&path) && !never();
                if can_finish(&path) && never_update_at(&path, &build) == Some(false) {
                    return Some(Verdict {
                        path: p.clone(),
                        kind: "vfx",
                        reason: "Some Niagara effects were left out. The Mod Updater can try a full update from the kept original.".into(),
                        stale_niagara: 0,
                        usmap_wait: 0,
                    off_only: false, crash: false
                    });
                }
                // a check found it built for an older game version: flagged whatever its date says
                let record = saved_record(&utoc);
                let found = record.and_then(Checked::finding);
                let stamped = || crate::xtra_stamp::of_in(&stamps, &path).is_some_and(|s| s.current(game_updated, &build));
                if record.is_some_and(|c| c.report_before_names(stamped)) && !fixed() && (record.is_some_and(|c| c.old_layout) || !never()) {
                    return Some(Verdict {
                        path: p.clone(),
                        kind: "vfx",
                        reason: if record.is_some_and(|c| c.old_layout) {
                            "Its materials are stored in the layout of an older game build, whatever the file's date says, so the game can crash loading them. The Mod Updater rewrites them in the new layout.".into()
                        } else {
                            "Check for update found its materials still built for an earlier game version, so they may look wrong. The Mod Updater rebuilds them on the new game files.".into()
                        },
                        stale_niagara: 0,
                        usmap_wait: 0,
                    off_only: false, crash: record.is_some_and(|c| c.old_layout)
                    });
                }
                // its classes are still to be read: no badge yet, never one that lacks what they say
                let details = listed_details(p, crate::compute_mod_details_for(&path, utoc.clone(), &state), &mut incomplete.lock().unwrap_or_else(|e| e.into_inner()))?;
                let emote = details.files.iter().any(|f| is_package(f) && is_animation(&match_key(f)));
                if emote && unread.contains(&utoc) { not_judged(p.as_str()); return None; } // its classes unread: not judged
                let marks = marks_of(&utoc, emote);
                let vfx = details.category == "VFX";
                let facts = Facts {
                    files: &details.files,
                    galacta: details.mod_type.contains("Project Galacta"),
                    vfx,
                    materials: !vfx && crate::xtra_vfx::updatable(&details.category, &details.files),
                    // with a container that cannot be read the game's skeleton may be another one by now
                    mesh: crate::xtra_mesh::found_now(&meshes, &utoc, &build).filter(|_| listed),
                    class_marks: marks,
                    // an update found nothing to rebuild in it (this file, this game): judged like one with its fix beside it
                    fixed: fixed(),
                    cleared: found == Some(false),
                    has_blueprint: details.has_layout_package(),
                    old_anims: crate::xtra_anims::found(&anims, &utoc, &anims_id),
                    listed: listed && !details.unlisted,
                    old_layout: details.category == "VFX" && crate::xtra_niagara::known_old_layout(&path, &niagara_layouts),
                    layout: crate::xtra_layout::found_now(&layouts, &utoc, game_updated, &usmap_id, &build).filter(|_| listed),
                };
                let check_names = !facts.fixed && (vfx || facts.materials || details.files.iter().any(|f| is_niagara(&match_key(f))));
                let recolor = !facts.fixed && facts.listed && !facts.galacta;
                let mut verdict = judge_checked(p, facts, &game, record.and_then(|c| c.unknown.as_deref()));
                if recolor && verdict.as_ref().is_none_or(|v| v.kind == "broken" && !v.crash) {
                    match crate::xtra_moved_textures::needs(&stock, &utoc, &details.files) {
                        Ok(true) => match never_update_at(&path, &build) {
                            Some(false) => verdict = Some(Verdict { path: p.clone(), kind: "vfx", reason: crate::xtra_moved_textures::REASON.into(),
                                stale_niagara: 0, usmap_wait: 0, off_only: false, crash: false }),
                            // unsure keeps the verdict it has: a Needs update would be dropped later and take a Broken with it
                            None => not_judged(p.as_str()),
                            Some(true) => {}
                        },
                        Ok(false) => {}
                        Err(e) => {
                            not_judged(p.as_str());
                            log::warn!("Moved textures not checked for {}: {e}", utoc.display());
                        }
                    }
                }
                if check_names && verdict.as_ref().is_none_or(|v| !v.crash && matches!(v.kind, "vfx" | "unknown")) {
                    let told = numbered_mismatch(&stock, &utoc, &details.files, &build, &usmap_id).map(|(wrong, new)| {
                        if let Some(new) = new { names.lock().unwrap_or_else(|e| e.into_inner()).push((utoc.clone(), wrong, new)); }
                        wrong
                    });
                    match told {
                        Ok(true) => {
                            let mut v = verdict.unwrap_or_else(|| Verdict { path: p.clone(), kind: "vfx", reason: String::new(),
                                stale_niagara: 0, usmap_wait: 0, off_only: false, crash: false });
                            v.kind = "vfx";
                            if !v.reason.is_empty() { v.reason.push(' '); }
                            v.reason.push_str(crate::xtra_vfx_names::REASON);
                            return Some(v);
                        }
                        Err(e) => {
                            not_judged(p.as_str());
                            log::warn!("Package names not checked for {}: {e}", utoc.display());
                        }
                        Ok(false) => {}
                    }
                }
                verdict
                    // last: any other finding says more, and its update comes out unencrypted anyway
                    .or_else(|| (!has_fix(&path) && crate::xtra_encrypt::encrypted(&utoc)).then(|| Verdict {
                        path: p.to_string(),
                        kind: "vfx",
                        reason: ENCRYPTED.into(),
                        stale_niagara: 0,
                        usmap_wait: 0,
                        off_only: false, crash: false
                    }))
            }))
            .collect::<Vec<Verdict>>();
        let names = names.into_inner().unwrap_or_else(|e| e.into_inner());
        if !names.is_empty() && crate::xtra_vfx::build_hash(&paks).as_ref() == Some(&build) {
            names.par_iter().for_each(|(utoc, wrong, new)| new.keep(&name_check_file(&crate::app_dir(), utoc), *wrong));
        }
        // an update the Mod Updater made for this game is never flagged Needs update or Safety unknown again (the Mod
        // Updater's list says Updated), unless the new USMAP can finish a partial one, its files are in an older layout,
        // or its class references do not load, each of which can crash the game
        verdicts = verdicts.into_par_iter().filter(|v| crate::xtra_look::once(|| {
            let p = Path::new(&v.path);
            let Ok(utoc) = selected_toc(p) else { return true };
            let made = crate::xtra_stamp::of_in(&stamps, p);
            // Only a repair made for these game files can supersede an inconclusive check.
            if v.kind == "unknown" && made.is_some_and(|s| s.current(game_updated, &build)) { return false; }
            v.kind != "vfx"
                || v.reason == ENCRYPTED // an update kept encrypted (Keep mods encrypted) is still encrypted
                || needs_repair_after_update(&v.reason)
                || can_finish(p)
                || crate::xtra_niagara::known_old_layout(p, &niagara_layouts)
                || saved_record(&utoc).is_some_and(|c| c.finding() == Some(true) && c.old_layout)
                // its animations read in an older layout only: whoever made it, they do not play
                || crate::xtra_anims::found(&anims, &utoc, &anims_id) > 0
                // or an earlier update left its files without a class (or naming a moved one): the game crashes on it
                || marked.get(&utoc).is_some_and(|(d, m, _)| d + m > 0) && { let (damaged, moved, _) = marks_of(&utoc, is_emote(p, &utoc)); damaged + moved > 0 }
                || !made.is_some_and(|s| s.current(game_updated, &build))
        })).collect();
        // A mod that needs an update can be updated with the saved USMAP when no patch newer than it rewrote the files
        // the update decodes. Otherwise it waits for the USMAP of the installed build, and its reason says which
        let usmap = crate::vfx_updater::commands::saved_usmap_path().filter(|u| Path::new(u).is_file());
        if let Some((u, g)) = usmap.as_deref().and_then(|u| crate::xtra_niagara::usmap_mismatch(u, &paks)) {
            for v in verdicts.iter_mut().filter(|v| v.kind == "vfx" && v.reason != ENCRYPTED) {
                if stop() { return Err(crate::xtra_vfx::LIST_PAUSED.into()); }
                let Ok(utoc) = selected_toc(Path::new(&v.path)) else { continue };
                if crate::xtra_never_touch::never_touch_at(Path::new(&v.path), &build) != Some(false) { continue; }
                v.usmap_wait = if u > g { 1 } else { usmap_wait(&paks, usmap.as_deref().unwrap_or_default(), &utoc) };
                v.reason += &if u > g {
                    format!(" The saved mappings are for game build {u}. Select mappings for the installed game build {g} to update it.")
                } else if v.usmap_wait > 0 {
                    format!(" It waits for the mappings of game build {g}: the update changed {} of the files it rebuilds, which the saved ones (build {u}) would read wrong.", v.usmap_wait)
                } else {
                    format!(" No patch newer than the saved game mappings (build {u}) changed the files the Mod Updater rebuilds, so it can be updated now, before the mappings of game build {g} are out.")
                };
            }
        }
        // the Mod Updater's last attempt, while it holds (Outcome): a failed one no longer needs an update, a waiting one
        // waits for the mappings whatever the per-file check above found. Broken, May crash and Safety unknown stay
        let (outcomes, usmap_now) = (load_outcomes(&outcome_store()), usmap_name());
        // one another try may get in (no internet, a file in use) still needs its update
        let failed_with = |p: &str, page: bool| {
            let Ok(utoc) = crate::xtra_vfx_check::selected_toc(Path::new(p)) else { return false; };
            outcomes.get(&checked_key(&utoc)).is_some_and(|o| o.status == "failed" && still_fails(&o.next, page) && outcome_holds(o, mod_stamp(&utoc, o.decrypt_only), (game_updated, &build), &usmap_now))
        };
        let failed = |p: &str| failed_with(p, false);
        let protected = |of: Vec<&str>| -> HashMap<String, Option<bool>> { of.into_par_iter().map(|p| (p.to_string(), never_update_at(Path::new(p), &build))).collect() };
        let known = protected(verdicts.iter().filter(|v| v.kind == "vfx" && v.crash).map(|v| v.path.as_str()).collect());
        apply_outcomes(&mut verdicts, &|p| crate::xtra_never_touch::no_needs_update(known.get(p).copied().flatten()) || failed_with(p, true), &failed);
        // a waiting one: its verdict waits (a May crash or Safety unknown keeps its badge, the Mod Updater keeps it out of
        // Update), and one with no verdict of its own (updated from All mods, or Add .utoc) gets a Waiting one
        for p in &mod_paths {
            let Ok(utoc) = crate::xtra_vfx_check::selected_toc(Path::new(p)) else { continue; };
            if !outcomes.get(&checked_key(&utoc)).is_some_and(|o| o.status == "waiting" && outcome_holds(o, mod_stamp(&utoc, o.decrypt_only), (game_updated, &build), &usmap_now)) { continue; }
            if never_update_at(Path::new(p), &build) == Some(true) { continue; } // no update will come of its wait
            if let Some(v) = verdicts.iter_mut().find(|v| v.path == *p) {
                if v.kind != "broken" && v.usmap_wait == 0 {
                    v.usmap_wait = 1;
                    // its "can be updated now" note no longer holds
                    if let Some(at) = v.reason.find(" No patch newer than the saved game mappings") { v.reason.truncate(at); }
                    v.reason += " An update found it needs the game's new mappings before it can be rebuilt whole.";
                }
            } else {
                verdicts.push(Verdict { path: p.clone(), kind: "vfx", reason: "An update found it needs the game's new mappings before it can be rebuilt whole.".into(), stale_niagara: 0, usmap_wait: 1, off_only: false, crash: false });
            }
        }
        // textures the game cannot read, from the preview kit's texture check (xtra_viewer.rs): Broken, over a weaker verdict
        for (path, reason) in crate::xtra_viewer::texcheck_reasons(&mod_paths, &game_key) {
            match verdicts.iter_mut().find(|v| v.path == path) {
                Some(v) if v.kind == "broken" => {}
                Some(v) => *v = Verdict { path, kind: "broken", reason, stale_niagara: 0, usmap_wait: 0, off_only: false, crash: false },
                None => verdicts.push(Verdict { path, kind: "broken", reason, stale_niagara: 0, usmap_wait: 0, off_only: false, crash: false }),
            }
        }
        if stop() { return Err(crate::xtra_vfx::LIST_PAUSED.into()); }
        // by a list the game has been updated from meanwhile a new file looks gone: the badges so far stay, and the next check asks again
        if build_key(&game_containers(&paks)) != game_key || crate::xtra_vfx::build_hash(&paks).as_ref() != Some(&build) {
            crate::xtra_vfx::note_stopped();
            return Err(GAME_CHANGED.to_string());
        }
        // repakxtra: each with what a dismissal of it is made against (a few file times)
        let mut parts = Parts::default();
        // main's judged list (mods it could not finish judging left out), then a mod whose never-touch answer is not known
        // now leaves it too, with no Needs update (hand_out_all)
        let judged_paths = judged_paths(&mod_paths, &incomplete.into_inner().unwrap_or_else(|e| e.into_inner()), &verdicts);
        // told again: a mod replaced since then is not known now
        let known = protected(verdicts.iter().map(|v| v.path.as_str()).collect());
        let (shown, judged_paths) = hand_out_all(verdicts, judged_paths, &|p| known.get(p).copied().flatten(), &mut |p| {
            build_id.as_deref().map(|g| notice_stamp_in(Path::new(p), g, &mut parts))
        });
        let (mut rechecks, mut made) = (Vec::new(), Vec::new());
        if judged == Some(true) {
            let legacy = legacy_checks(&checked, false);
            rechecks.extend(mod_paths.iter().filter(|p| legacy.contains(&checked_key(&companion(Path::new(p), "utoc")))).cloned());
            made = crate::xtra_stamp::made_in_list(&stamps, &mod_paths, game_updated, Some(&build));
        }
        Ok(answer(shown, judged_paths, rechecks, made))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_disputed_stale_mark_takes_no_other_mark_with_it() {
        let (a, b) = (PathBuf::from("C:/Mods/A_P.utoc"), PathBuf::from("C:/Mods/B_P.utoc"));
        let marked = HashMap::from([(a.clone(), (1, 2, 3)), (b.clone(), (0, 0, 4))]);
        let left = without_disputed(marked, &HashSet::from(["c:/mods/a_p.utoc".to_string()]));
        assert_eq!((left[&a], left[&b]), ((1, 2, 0), (0, 0, 4)), "damaged and moved are still said");
    }

    #[test]
    fn checked_snapshot_tracks_external_replacements_and_retries_invalid_data() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("store");
        let write = |name: &str| std::fs::write(&store, format!(r#"{{"{name}":{{"size":1,"modified":2,"game":3,"outdated":true}}}}"#)).unwrap();
        write("first");
        let old = checked_snapshot(&store);
        assert!(old.contains_key("first"));
        std::fs::write(&store, b"{").unwrap();
        assert!(checked_snapshot(&store).is_empty());
        write("other");
        assert!(checked_snapshot(&store).contains_key("other"));
        assert!(!old.contains_key("other"));
        std::fs::remove_file(&store).unwrap();
        assert!(checked_snapshot(&store).is_empty());
        // the native answers beside a missing or damaged one still count
        std::fs::write(native_store(&store), r#"{"native":{"size":1,"modified":2,"game":3}}"#).unwrap();
        assert!(checked_snapshot(&store).contains_key("native"));
        std::fs::write(&store, b"{").unwrap();
        assert!(checked_snapshot(&store).contains_key("native"));
    }

    #[test]
    fn what_a_loop_shares_is_opened_once_by_the_first_that_needs_it() {
        use rayon::prelude::*;
        let opens = std::sync::atomic::AtomicUsize::new(0);
        let opened = std::sync::OnceLock::<Result<usize, String>>::new();
        let get = || opened.get_or_init(|| beside_the_pool(|| {
            opens.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok((0..5_000usize).into_par_iter().map(|n| std::hint::black_box(n % 2)).sum())
        })).clone();
        assert!((0..2_000).into_par_iter().all(|_| get() == Ok(2_500)));
        assert_eq!(opens.into_inner(), 1);
        assert!(beside_the_pool(|| -> Result<(), String> { panic!("damaged") }).is_err());
    }

    #[test]
    fn package_name_comparisons_follow_each_version_and_only_keep_stable_answers() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("A/X.utoc");
        let b = dir.path().join("B/X.utoc");
        for toc in [&a, &b] {
            std::fs::create_dir_all(toc.parent().unwrap()).unwrap();
            for ext in ["utoc", "ucas", "pak"] { std::fs::write(toc.with_extension(ext), b"x").unwrap(); }
        }
        let check = |toc: &Path, game: &str, mappings: &str, reader: &str, answer: Result<bool, &str>, current: bool| {
            let file = name_check_file(dir.path(), toc);
            name_check(&file, || Some(NameCheck {
                files: crate::xtra_vfx_names::checked_files(toc).ok()?,
                game: game.into(), mappings: mappings.into(), reader: reader.into(),
            }), || answer.map_err(str::to_owned)).map(|(wrong, new)| {
                if let Some(new) = new.filter(|_| current) { new.keep(&file, wrong); }
                wrong
            })
        };
        let ask = |toc: &Path| check(toc, "game", "map", "parser", Err("unknown"), true);
        assert!(ask(&a).is_err());
        assert!(!name_check_file(dir.path(), &a).exists());
        assert_eq!(check(&a, "game", "map", "parser", Ok(false), false), Ok(false));
        assert!(ask(&a).is_err(), "a game that changed during the read is retried");
        for (toc, wrong) in [(&a, true), (&b, false)] {
            assert_eq!(check(toc, "game", "map", "parser", Ok(wrong), true), Ok(wrong));
            assert_eq!(ask(toc), Ok(wrong));
        }
        for (game, map, parser) in [("new", "map", "parser"), ("game", "new", "parser"), ("game", "map", "new")] {
            assert!(check(&a, game, map, parser, Err("read again"), true).is_err());
        }
        std::fs::write(a.with_extension("ucas"), b"replacement").unwrap();
        assert!(ask(&a).is_err());
        assert_eq!(ask(&b), Ok(false));
        let first = std::cell::Cell::new(true);
        let replaced = || {
            let key = NameCheck { files: crate::xtra_vfx_names::checked_files(&b).ok()?, game: "game".into(), mappings: "map".into(), reader: "parser".into() };
            if first.replace(false) { std::fs::write(b.with_extension("ucas"), b"replacement").unwrap(); }
            Some(key)
        };
        assert!(crate::xtra_look::once(|| name_check(&name_check_file(dir.path(), &b), replaced, || Err("read again".into()))).is_err(), "a mod replaced while its answer is looked up");
        let key = || Some(NameCheck { files: crate::xtra_vfx_names::checked_files(&b).ok()?, game: "other".into(), mappings: "map".into(), reader: "parser".into() });
        let during = |wrong: bool| crate::xtra_look::once(|| name_check(&name_check_file(dir.path(), &b), key, || { std::fs::write(b.with_extension("ucas"), if wrong { "one more" } else { "and another one" }).unwrap(); Ok(wrong) }));
        assert!(during(true).is_err() && during(false).is_err(), "a mod replaced while its names are compared gets the answer of neither");
        std::fs::remove_file(b.with_extension("pak")).unwrap();
        assert!(ask(&b).is_err());
    }

    #[test]
    fn saved_material_layout_requires_evidence_for_a_badge() {
        let legacy = serde_json::json!({"size": 1, "modified": 2, "game": 3, "outdated": true, "old_layout": true});
        let read = |value| serde_json::from_value::<Checked>(value).unwrap();
        let old = read(legacy.clone());
        assert_eq!((old.finding(), old.needs_layout_check()), (None, true));
        let mut current = legacy.clone();
        current["layout_evidence"] = true.into();
        let confirmed = read(current);
        assert_eq!((confirmed.finding(), confirmed.needs_layout_check()), (Some(true), false));
        let mut other = legacy;
        other["old_layout"] = false.into();
        let shader = read(other);
        assert_eq!((shader.finding(), shader.needs_layout_check()), (Some(true), false));
        let records = HashMap::from([("old|parser".into(), old), ("confirmed|parser".into(), confirmed), ("shader|parser".into(), shader)]);
        assert_eq!(legacy_checks(&records, false), HashSet::from(["old".into()]));
    }

    #[test]
    fn partial_listings_need_a_verdict_to_end_a_dismissal() {
        let paths = ["clean.pak", "partial.pak", "partial-with-finding.pak"].map(String::from);
        let mut incomplete = HashSet::new();
        for path in &paths {
            let mut read: crate::ModDetails = serde_json::from_value(serde_json::json!({
                "mod_name": "mod", "mod_type": "", "character_name": "", "category": "", "character_id": "",
                "file_count": 0, "total_size": 0, "files": [], "is_iostore": true, "is_encrypted": false,
                "has_blueprint": false, "is_hybrid": false
            })).unwrap();
            read.unlisted = path.starts_with("partial");
            assert!(listed_details(path, Ok(read), &mut incomplete).is_some());
        }
        let verdicts = [stale_verdict("partial-with-finding.pak", 1)];
        assert_eq!(judged_paths(&paths, &incomplete, &verdicts), ["clean.pak", "partial-with-finding.pak"]);
    }

    #[test]
    fn a_never_touch_mod_keeps_a_crash_its_files_prove() {
        // an older layout, a class left out: the game can crash, so May crash with Turn off only, never a mod with no badge
        let crash = Verdict { path: "m.pak".into(), kind: "vfx", reason: "Its Niagara effects are in the layout of an older game build. The game can crash on them. The Mod Updater rebuilds them on the new game files.".into(), stale_niagara: 3, usmap_wait: 0, off_only: false, crash: true };
        let shown = hand_out(crash, true, Some("s".into())).expect("the crash stays");
        assert_eq!((shown.verdict.kind, shown.verdict.off_only, shown.never_touch), ("risky", true, true));
        assert!(!shown.verdict.reason.contains("Mod Updater"), "{}", shown.verdict.reason);
        // as the frontend reads it: the mark that keeps it out of the banner count and the yellow dot
        let json = serde_json::to_value(&shown).unwrap();
        assert_eq!((json["kind"].as_str(), json["offOnly"].as_bool(), json["neverTouch"].as_bool()), (Some("risky"), Some(true), Some(true)), "{json}");
    }

    #[test]
    fn a_mapping_wait_keeps_independent_crash_evidence_in_the_response() {
        for crash in [true, false] {
            let verdict = Verdict {
                path: "m.pak".into(), kind: "vfx", reason: "waiting".into(),
                stale_niagara: 0, usmap_wait: 1, off_only: false, crash,
            };
            let shown = hand_out(verdict, false, Some("s".into())).unwrap();
            let json = serde_json::to_value(shown).unwrap();
            assert_eq!(json["usmapWait"], 1);
            assert_eq!(json["crash"].as_bool(), crash.then_some(true));
        }
    }

    #[test]
    fn a_proven_crash_shows_unstamped_while_the_answer_is_not_known() {
        // its saved dismissal (on the Needs update it had) is neither matched nor ended by the May crash it shows now
        let crash = Verdict { path: "fov_9999999_P.pak".into(), kind: "vfx", reason: "Its Niagara effects are in the layout of an older game build. The game can crash on them.".into(), stale_niagara: 1, usmap_wait: 0, off_only: false, crash: true };
        let (shown, judged) = hand_out_all(vec![crash], vec!["fov_9999999_P.pak".into()], &|_| None, &mut |_| Some("stamp".into()));
        assert_eq!(shown.iter().map(|s| (s.verdict.kind, s.stamp.clone())).collect::<Vec<_>>(), vec![("risky", None)], "shown, with no stamp");
        assert!(judged.is_empty());
        let (known, _) = hand_out_all(vec![Verdict { path: "glow_9999999_P.pak".into(), kind: "broken", reason: "x".into(), stale_niagara: 0, usmap_wait: 0, off_only: false, crash: false }], vec![], &|_| Some(false), &mut |_| Some("stamp".into()));
        assert_eq!(known[0].stamp.as_deref(), Some("stamp"), "a known answer keeps its stamp");
    }

    #[test]
    fn an_unknown_never_touch_answer_never_ends_a_dismissal() {
        // a mod whose answer is not known now: no Needs update, and it leaves the judged list, so its dismissal stays
        let v = |p: &str| Verdict { path: p.into(), kind: "vfx", reason: "Needs update.".into(), stale_niagara: 0, usmap_wait: 0, off_only: false, crash: false };
        let answer = |p: &str| if p.starts_with("unknown") { None } else { Some(false) };
        let (shown, judged) = hand_out_all(vec![v("unknown_9999999_P.pak"), v("glow_9999999_P.pak")], vec!["unknown_9999999_P.pak".into(), "glow_9999999_P.pak".into(), "clean_9999999_P.pak".into()], &answer, &mut |_| None);
        assert_eq!(shown.iter().map(|s| s.verdict.path.as_str()).collect::<Vec<_>>(), vec!["glow_9999999_P.pak"]);
        assert_eq!(judged, vec!["glow_9999999_P.pak".to_string(), "clean_9999999_P.pak".to_string()]);
    }

    #[test]
    fn a_saved_failed_update_never_takes_a_protected_crash_away() {
        // a never-touch mod with a crash its files prove, and a saved failed update for it: May crash, Turn off only
        let crash = Verdict { path: "fov.pak".into(), kind: "vfx", reason: "Its Niagara effects are in the layout of an older game build. The game can crash on them.".into(), stale_niagara: 1, usmap_wait: 0, off_only: false, crash: true };
        let plain = Verdict { path: "glow.pak".into(), crash: false, ..crash.clone() };
        let mut vs = vec![crash, plain];
        apply_outcomes(&mut vs, &|p| p == "fov.pak", &|_| true);
        let shown: Vec<_> = vs.into_iter().filter_map(|v| { let never = v.path == "fov.pak"; hand_out(v, never, None) }).map(|s| (s.verdict.path.clone(), s.verdict.kind, s.verdict.off_only)).collect();
        assert_eq!(shown, vec![("fov.pak".to_string(), "risky", true)], "the crash stays, the failed one's Needs update goes");
    }

    #[test]
    fn an_update_that_needs_a_newer_copy_leaves_a_proven_crash_as_may_crash() {
        let crash = Verdict { path: "panther.pak".into(), kind: "vfx", reason: "Its materials are stored in the layout of an older game build, whatever the file's date says, so the game can crash loading them. The Mod Updater rewrites them in the new layout.".into(), stale_niagara: 0, usmap_wait: 0, off_only: false, crash: true };
        let unsure = Verdict { path: "glow.pak".into(), crash: false, ..crash.clone() };
        let retry = Verdict { path: "retry.pak".into(), ..crash.clone() };
        let untried = Verdict { path: "other.pak".into(), ..crash.clone() };
        let mut vs = vec![crash, unsure, retry, untried];
        // panther and glow failed asking for a newer copy, retry failed in a way another try may fix
        apply_outcomes(&mut vs, &|p| p != "retry.pak" && p != "other.pak", &|p| p != "other.pak");
        let shown: Vec<_> = vs.iter().map(|v| (v.path.as_str(), v.kind, v.off_only)).collect();
        assert_eq!(shown, vec![("panther.pak", "risky", true), ("retry.pak", "vfx", false), ("other.pak", "vfx", false)], "a proven crash keeps a badge, a retryable one keeps Needs update, an unsure one has none");
        assert!(!vs[0].reason.contains("Mod Updater"), "{}", vs[0].reason);
    }

    #[test]
    fn a_never_touch_mod_gets_no_needs_update() {
        let needs = Verdict { path: "m.pak".into(), kind: "vfx", reason: "x".into(), stale_niagara: 0, usmap_wait: 0, off_only: false, crash: false };
        assert!(hand_out(needs.clone(), true, Some("s".into())).is_none(), "no Needs update on a mod the updater never touches");
        // its other verdicts stay as they are, marked so the notice and the updater's lists leave it out
        let crash = Verdict { kind: "risky", ..needs.clone() };
        let shown = hand_out(crash.clone(), true, Some("s".into())).expect("May crash stays");
        assert_eq!((shown.verdict, shown.never_touch), (crash, true));
        assert!(hand_out(needs, false, Some("s".into())).is_some(), "any other mod as before");
    }

    #[test]
    fn an_update_of_a_never_touch_original_is_never_updated_either() {
        let dir = tempfile::tempdir().unwrap();
        for off in ["bak_repak", "pak.bak_repak"] {
            let folder = dir.path().join(off);
            std::fs::create_dir(&folder).unwrap();
            let file = |name: &str| { let p = folder.join(name); std::fs::write(&p, b"x").unwrap(); p };
            let (update, alone, hud) = (file(&format!("Glow_PARTIAL_9999999_P.{off}")), file(&format!("Alone_9999999_P.{off}")), file(&format!("Hud_9999999_P.{off}")));
            for toc in ["Glow_PARTIAL", "Glow_ORIGINAL", "Alone", "Hud"] { file(&format!("{toc}_9999999_P.utoc")); }
            let told = |original: Option<bool>, path: &Path| never_update_with(path, &|p| if p.to_string_lossy().contains("ORIGINAL") { original } else { Some(p == hud) },
                &|p| crate::xtra_vfx::original_of(p).unwrap_or_else(|| p.to_path_buf()));
            assert_eq!(told(Some(true), &update), Some(true), "{off}: an update of it would start from the original");
            assert_eq!(told(Some(false), &update), Some(false), "{off}");
            assert_eq!(told(None, &update), None, "{off}: the original cannot be told now");
            assert_eq!((told(Some(true), &alone), told(Some(false), &hud)), (Some(false), Some(true)), "{off}");
        }
    }

    #[test]
    fn a_never_touch_mod_says_nothing_about_mappings_it_will_not_wait_for() {
        let crash = Verdict { path: "m.pak".into(), kind: "vfx", reason: "Its Niagara effects are in the layout of an older game build (an earlier update made with old game mappings). The game can crash on them. It waits for the mappings of game build 5: the update changed 2 of the files it rebuilds, which the saved ones (build 4) would read wrong.".into(), stale_niagara: 1, usmap_wait: 2, off_only: false, crash: true };
        let said = protected(crash);
        assert_eq!((said.usmap_wait, said.reason.as_str()), (0, "Its Niagara effects are in the layout of an older game build (an earlier update made with old game mappings). The game can crash on them. Turn it off if the game crashes, or get a newer version from its author."));
    }

    #[test]
    fn a_never_touch_mod_shows_only_broken_or_may_crash() {
        let of = |kind: &'static str, crash| Verdict { path: "hud.pak".into(), kind, reason: "Said.".into(), stale_niagara: 0, usmap_wait: 0, off_only: false, crash };
        let shown = |answer: Option<bool>| hand_out_all(vec![of("vfx", false), of("unknown", false), of("vfx", true), of("risky", false), of("broken", false)], vec![], &move |_| answer, &mut |_| None)
            .0.iter().map(|s| s.verdict.kind).collect::<Vec<_>>();
        assert_eq!(shown(Some(true)), ["risky", "risky", "broken"]);
        assert_eq!(shown(Some(false)), ["vfx", "unknown", "vfx", "risky", "broken"], "any other mod keeps all of them");
        assert_eq!(shown(None), ["unknown", "risky", "risky", "broken"], "not told: only Needs update waits");
    }

    #[test]
    fn a_dismissal_stamp_is_each_copys_own() {
        let d = tempfile::tempdir().unwrap();
        let (pak, off) = (d.path().join("Glow_9999999_P.pak"), d.path().join("Glow_9999999_P.bak_repak"));
        for (f, t) in [("Glow_9999999_P.pak", "on"), ("Glow_9999999_P.bak_repak", "off"), ("Glow_9999999_P.utoc", "toc"), ("Glow_9999999_P.ucas", "cas")] {
            std::fs::write(d.path().join(f), t).unwrap();
        }
        let (on_first, off_first) = (notice_stamp(&pak, "7"), notice_stamp(&off, "7"));
        // only the off copy replaced: its own stamp changes, the on copy's (its own dismissal) stays
        std::fs::write(&off, "a new off copy").unwrap();
        std::fs::File::options().write(true).open(&off).unwrap().set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(5)).unwrap();
        assert_ne!(notice_stamp(&off, "7"), off_first, "the off copy's own");
        assert_eq!(notice_stamp(&pak, "7"), on_first, "the on copy's");
    }

    #[test]
    fn a_listings_stamps_are_the_same_as_one_mods() {
        let d = tempfile::tempdir().unwrap();
        for (f, t) in [("A_9999999_P.pak", "p"), ("A_9999999_P.utoc", "toc"), ("A_9999999_P.ucas", "cas"), ("A_9999999_P_s2.ucas", "two"), ("B_9999999_P.pak", "b"), ("C_9999999_P.bak_repak", "c"), ("C_9999999_P.utoc", "t")] {
            std::fs::write(d.path().join(f), t).unwrap();
        }
        let mut parts = Parts::default();
        for m in ["A_9999999_P.pak", "B_9999999_P.pak", "C_9999999_P.bak_repak"] {
            let p = d.path().join(m);
            assert_eq!(notice_stamp_in(&p, "7", &mut parts), notice_stamp(&p, "7"), "{m}");
        }
    }

    #[test]
    fn a_dismissal_stamp_follows_every_file_of_the_mod_and_the_game() {
        let d = tempfile::tempdir().unwrap();
        let pak = d.path().join("A_9999999_P.pak");
        for (f, text) in [("A_9999999_P.pak", "p"), ("A_9999999_P.utoc", "toc"), ("A_9999999_P.ucas", "cas")] {
            std::fs::write(d.path().join(f), text).unwrap();
        }
        let first = notice_stamp(&pak, "7");
        assert_eq!(notice_stamp(&pak, "7"), first, "the same files and game");
        assert_ne!(notice_stamp(&pak, "8"), first, "a game update");
        // turned off: the same files by another name
        std::fs::rename(&pak, d.path().join("A_9999999_P.bak_repak")).unwrap();
        assert_eq!(notice_stamp(&d.path().join("A_9999999_P.bak_repak"), "7"), first, "on or off is the same mod");
        std::fs::rename(d.path().join("A_9999999_P.bak_repak"), &pak).unwrap();
        // a .utoc replaced, a same-length .ucas rewritten, a .ucas part added: each ends it
        let bump = |f: &str, text: &str| {
            let p = d.path().join(f);
            std::fs::write(&p, text).unwrap();
            let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
            std::fs::File::options().write(true).open(&p).unwrap().set_modified(later).unwrap();
        };
        bump("A_9999999_P.ucas", "CAS");
        let rewritten = notice_stamp(&pak, "7");
        assert_ne!(rewritten, first, "a same-length .ucas rewritten");
        bump("A_9999999_P.utoc", "a new toc");
        let replaced = notice_stamp(&pak, "7");
        assert_ne!(replaced, rewritten, "a .utoc replaced");
        std::fs::write(d.path().join("A_9999999_P_s1.ucas"), "part").unwrap();
        assert_ne!(notice_stamp(&pak, "7"), replaced, "a .ucas part");
    }

    #[test]
    fn a_dismissal_holds_for_the_whole_game_build() {
        let c = |n: &str, at: u64| (PathBuf::from(n), 10, at);
        let all = [c("pakchunk0-Windows.utoc", 5), c("pakchunk1-Windows.utoc", 9)];
        let first = game_identity(&all);
        assert_eq!(game_identity(&all), first, "the same containers");
        // a container that is not the newest removed or replaced: another build, with the newest time the same
        assert_ne!(game_identity(&all[1..]), first, "one removed");
        assert_ne!(game_identity(&[c("pakchunk0-Windows.utoc", 7), all[1].clone()]), first, "one replaced");
    }

    #[test]
    fn a_dismissal_holds_for_the_game_containers_payloads_too() {
        let d = tempfile::tempdir().unwrap();
        let utoc = d.path().join("pakchunk0-Windows.utoc");
        std::fs::write(&utoc, "toc").unwrap();
        std::fs::write(d.path().join("pakchunk0-Windows.ucas"), "cas").unwrap();
        let containers = [(utoc.clone(), 3, 5)];
        let first = game_identity(&containers);
        // the .ucas replaced with another size, the .utoc untouched (its size and settled time the same)
        std::fs::write(d.path().join("pakchunk0-Windows.ucas"), "a longer payload").unwrap();
        assert_ne!(game_identity(&containers), first);
    }

    #[test]
    fn a_dismissal_ends_on_any_change_to_a_game_payload() {
        let d = tempfile::tempdir().unwrap();
        let utoc = d.path().join("pakchunk0-Windows.utoc");
        let ucas = d.path().join("pakchunk0-Windows.ucas");
        std::fs::write(&utoc, "toc").unwrap();
        std::fs::write(&ucas, vec![1u8; 400 * 1024]).unwrap();
        let containers = [(utoc.clone(), 3, 5)];
        let first = game_identity(&containers);
        // one byte changed away from any sample a hash could take, the size the same
        let mut bytes = std::fs::read(&ucas).unwrap();
        bytes[100 * 1024] = 2;
        std::fs::write(&ucas, bytes).unwrap();
        std::fs::File::options().write(true).open(&ucas).unwrap().set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(60)).unwrap();
        assert_ne!(game_identity(&containers), first);
    }

    #[test]
    fn a_game_payload_that_cannot_be_read_stamps_nothing() {
        let d = tempfile::tempdir().unwrap();
        let utoc = d.path().join("pakchunk0-Windows.utoc");
        std::fs::write(&utoc, "toc").unwrap();
        // its .ucas cannot be read: no identity, so no verdict stamped and no dismissal ended by it
        assert_eq!(game_identity_now(&[(utoc, 3, 5)]), None);
    }

    #[test]
    fn another_mod_named_like_a_part_is_no_part() {
        let d = tempfile::tempdir().unwrap();
        for (f, t) in [("Hero_9999999_P.pak", "p"), ("Hero_9999999_P.utoc", "toc"), ("Hero_9999999_P.ucas", "cas"), ("Hero_9999999_P_s2.pak", "q"), ("Hero_9999999_P_s2.utoc", "t2"), ("Hero_9999999_P_s2.ucas", "c2")] {
            std::fs::write(d.path().join(f), t).unwrap();
        }
        let pak = d.path().join("Hero_9999999_P.pak");
        let first = notice_stamp(&pak, "7");
        // Hero_9999999_P_s2 is a mod of its own (it has its .utoc): a change to it is no change to Hero
        std::fs::write(d.path().join("Hero_9999999_P_s2.ucas"), "c2, rewritten").unwrap();
        assert_eq!(notice_stamp(&pak, "7"), first);
    }

    #[test]
    fn a_steam_verify_ends_a_dismissal_on_the_safe_side() {
        let d = tempfile::tempdir().unwrap();
        let utoc = d.path().join("pakchunk0-Windows.utoc");
        let ucas = d.path().join("pakchunk0-Windows.ucas");
        std::fs::write(&utoc, "toc").unwrap();
        std::fs::write(&ucas, "cas").unwrap();
        let containers = [(utoc.clone(), 3, 5)];
        let first = game_identity(&containers);
        // the same payload with a new time only (a verify, a copy): another build too, which only shows a notice again
        std::fs::File::options().write(true).open(&ucas).unwrap().set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(60)).unwrap();
        assert_ne!(game_identity(&containers), first, "a time-only touch ends it");
    }

    #[test]
    fn a_dismissal_stamp_follows_a_utoc_whose_ucas_is_missing() {
        let d = tempfile::tempdir().unwrap();
        let pak = d.path().join("A_9999999_P.pak");
        std::fs::write(&pak, "p").unwrap();
        let utoc = d.path().join("A_9999999_P.utoc");
        std::fs::write(&utoc, "toc").unwrap();
        let first = notice_stamp(&pak, "7");
        std::fs::write(&utoc, "a new toc").unwrap();
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        std::fs::File::options().write(true).open(&utoc).unwrap().set_modified(later).unwrap();
        assert_ne!(notice_stamp(&pak, "7"), first);
    }

    #[test]
    fn a_dismissal_stamp_follows_a_ucas_part_past_a_gap() {
        let d = tempfile::tempdir().unwrap();
        let pak = d.path().join("A_9999999_P.pak");
        for (f, t) in [("A_9999999_P.pak", "p"), ("A_9999999_P.utoc", "toc"), ("A_9999999_P.ucas", "cas"), ("A_9999999_P_s2.ucas", "two")] {
            std::fs::write(d.path().join(f), t).unwrap();
        }
        let first = notice_stamp(&pak, "7");
        std::fs::write(d.path().join("A_9999999_P_s2.ucas"), "two, rewritten").unwrap();
        assert_ne!(notice_stamp(&pak, "7"), first, "_s2 with no _s1 beside it");
    }


    #[test]
    fn an_unsure_stale_check_says_what_the_tool_said_before() {
        let l = |m: &str| vec![("../../../Marvel/Content/A/Emote_MT.uasset".to_string(), "AnimMontage".to_string(), m.to_string()), ("../../../Marvel/Content/A/T.uasset".to_string(), "Texture2D".to_string(), String::new())];
        assert_eq!(told(l("moved-unsure")).and_then(marks_in), Some((0, 1, 0)), "moved, as main's tool said");
        assert_eq!(told(l("unsure")).and_then(marks_in), Some((0, 0, 0)), "nothing, as main's tool said");
        assert_eq!(told(l("stale")).and_then(marks_in), Some((0, 0, 1)));
        assert!(!crate::xtra_uat_cli::named(&l("moved-unsure")) && !crate::xtra_uat_cli::named(&l("unsure")), "never kept");
    }

    #[test]
    fn listings_run_three_at_a_time_and_stop_when_they_may_not_run() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let mods: Vec<PathBuf> = (0..40).map(|i| PathBuf::from(format!("{i}.utoc"))).collect();
        let todo: Vec<&PathBuf> = mods.iter().collect();
        let (running, most, asked) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0));
        let read = |_: usize, _: &Path| {
            most.fetch_max(running.fetch_add(1, SeqCst) + 1, SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(5));
            running.fetch_sub(1, SeqCst);
            Some(())
        };
        let all = read_marks(&todo, || true, read);
        assert!(all.len() == 40 && all.iter().all(Option::is_some));
        assert!(most.load(SeqCst) <= crate::xtra_uat_cli::LISTERS, "{most:?} at once");
        // Pause after the sixth ask
        let some = read_marks(&todo, || asked.fetch_add(1, SeqCst) < 6, read);
        assert_eq!(some.iter().flatten().count(), 6, "each one is asked for, and none starts after a no");
        assert!(read_marks(&todo, || false, read).iter().all(Option::is_none));
        assert!(read_marks(&todo, || true, |_, _| None::<()>).iter().all(Option::is_none), "stopped while it read");
    }

    #[test]
    fn what_waits_is_dropped_once_it_is_no_animation_mod_or_another_librarys() {
        let mods = Path::new("C:/Paks/~mods");
        let (a, b) = (mods.join("A_P.utoc"), mods.join("Sub").join("B_P.utoc"));
        let mut left = Vec::new();
        still_left(&mut left, mods, &[a.clone(), b.clone()], vec![a.clone(), b.clone(), PathBuf::from("C:/Downloads/C_P.utoc")]);
        assert_eq!(left, [a.clone(), b.clone()]);
        still_left(&mut left, mods, &[a.clone()], Vec::new());
        assert_eq!(left, [b.clone()], "A was replaced by a mod without animations, B was not asked about");
        still_left(&mut left, Path::new("D:/Paks/~mods"), &[PathBuf::from("D:/Paks/~mods/Z_P.utoc")], Vec::new());
        assert!(left.is_empty(), "another install was picked");
    }

    #[test]
    fn marks_found_before_stay_while_a_listing_waits() {
        let (a, b, c) = (PathBuf::from("a"), PathBuf::from("b"), PathBuf::from("c"));
        let at = |n: u64| Some(vec![(PathBuf::from("x"), n, UNIX_EPOCH)]);
        let read = |utoc, marks| Read { utoc, marks, before: at(1), after: at(1) };
        let mut known = HashMap::new();
        let (marks, unread, waits) = settle_marks(&mut known, "g1", vec![read(&a, Some(Some((1, 0, 0)))), read(&b, Some(Some((0, 0, 0)))), read(&c, Some(None))]);
        assert_eq!((marks.len(), unread.len(), waits.len()), (2, 0, 0), "c could not be listed: judged without, as ever");
        // the game updated while the app is open, and Pause is on: every mark stays
        let (marks, unread, waits) = settle_marks(&mut known, "g2", vec![read(&a, None), read(&b, None), read(&c, None)]);
        assert_eq!((marks.get(&a), marks.get(&b)), (Some(&(1, 0, 0)), Some(&(0, 0, 0))));
        assert_eq!((unread, waits), (HashSet::from([c.clone()]), vec![a.clone(), b.clone(), c.clone()]));
        let (marks, ..) = settle_marks(&mut known, "g2", vec![read(&a, Some(None))]);
        assert_eq!(marks.get(&a), Some(&(1, 0, 0)), "its listing failed: the badge stays");
        // in the same game, one that cannot be listed is no work left
        assert_eq!(settle_marks(&mut known, "g1", vec![read(&c, None)]).2, Vec::<PathBuf>::new());
        // replaced while it was read: neither what was read nor what the file before it had, whatever that was
        for (u, marks) in [(&a, Some(Some((0, 0, 0)))), (&a, None), (&b, Some(Some((3, 0, 0)))), (&c, Some(None)), (&c, None)] {
            let (marks, unread, waits) = settle_marks(&mut known, "g1", vec![Read { utoc: u, marks, before: at(1), after: at(2) }]);
            assert!(marks.is_empty() && unread.contains(u) && waits == [u.clone()], "{u:?}");
        }
        known.insert(b.clone(), (at(1), "g1".into(), Some((3, 0, 0))));
        let (marks, unread, waits) = settle_marks(&mut known, "g1", vec![Read { utoc: &b, marks: Some(None), before: None, after: None }]);
        assert!(marks.get(&b) == Some(&(3, 0, 0)) && unread.is_empty() && waits.is_empty() && known[&b].2 == Some((3, 0, 0)), "a swap has its .ucas aside: its badge stays");
        let new = PathBuf::from("new");
        let (marks, unread, waits) = settle_marks(&mut known, "g1", vec![Read { utoc: &new, marks: Some(None), before: None, after: None }]);
        assert!(marks.is_empty() && unread.contains(&new) && waits == [new.clone()], "nothing is known of it yet: no verdict without its marks");
        // an updated mod is another file: what was found in the old one is never said of it
        let (marks, unread, _) = settle_marks(&mut known, "g1", vec![Read { utoc: &a, marks: None, before: at(2), after: at(2) }]);
        assert!(marks.is_empty() && unread.contains(&a));
    }

    #[test]
    fn a_retained_original_is_part_of_the_outcome() {
        let tmp = tempfile::tempdir().unwrap();
        let selected = tmp.path().join("A_PARTIAL_9999999_P.utoc");
        let original = tmp.path().join("A_ORIGINAL_9999999_P.utoc");
        for path in [&selected, &original] {
            for ext in ["utoc", "ucas", "pak"] { std::fs::write(path.with_extension(ext), b"initial").unwrap(); }
        }
        assert_eq!(crate::xtra_vfx::original_of(&selected).as_ref(), Some(&original));
        let before = mod_stamp(&selected, false).unwrap();
        let selection = crate::xtra_vfx_names::snapshot_at(&selected).unwrap();
        let source = crate::xtra_vfx_names::snapshot_at(&original).unwrap();
        let decrypt = || outcome_stamp(&selected, Some((&selection, &selection)), true);
        assert_eq!(decrypt().unwrap(), crate::xtra_vfx_names::current_stamp(&selected).unwrap());
        let save = || outcome_stamp(&selected, Some((&selection, &source)), false);
        assert_eq!(save().unwrap(), before);
        assert_eq!(outcome_stamp(&selected, Some((&selection, &selection)), false).unwrap(), before, "one updated from itself keeps its outcome too");
        std::fs::write(original.with_extension("pak"), b"replacement").unwrap();
        assert!(save().is_err());
        assert_ne!(mod_stamp(&selected, false), Some(before));
        assert_eq!(mod_stamp(&selected, true), Some(decrypt().unwrap()));
        std::fs::write(selected.with_extension("pak"), b"changed").unwrap();
        assert!(decrypt().is_err());
    }

    #[test]
    fn a_newer_payload_cannot_mask_a_changed_pak_in_an_outcome() {
        let tmp = tempfile::tempdir().unwrap();
        let toc = tmp.path().join("mod.utoc");
        let pak = toc.with_extension("pak");
        let write = |path: &Path, data: &[u8], time| {
            std::fs::write(path, data).unwrap();
            std::fs::File::options().write(true).open(path).unwrap()
                .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(time)).unwrap();
        };
        write(&toc, b"index", 200);
        write(&toc.with_extension("ucas"), b"payload", 300);
        write(&pak, b"old", 100);
        let (size, modified) = mod_stamp(&toc, false).unwrap();
        let outcome = Outcome { size, modified, game: 100, generation: "stock".into(), ..Default::default() };
        let holds = || outcome_holds(&outcome, mod_stamp(&toc, false), (100, "stock"), "");
        assert!(holds());
        write(&pak, b"new", 101);
        assert!(!holds(), "the newer UCAS cannot hide a PAK replacement");
    }

    #[test]
    fn a_failure_another_try_may_pass_keeps_its_needs_update() {
        assert!(!still_fails("again", false), "no internet hides nothing");
        assert!(still_fails("page", false) && still_fails("best", false), "one that cannot be updated leaves Needs update");
        assert!(still_fails("page", true) && !still_fails("best", true) && !still_fails("again", true));
    }

    #[test]
    fn an_outcome_holds_until_the_mod_the_game_or_the_mappings_change() {
        let o = Outcome { generation: "stock".into(), status: "failed".into(), size: 10, modified: 20, game: 100, usmap: "a.usmap".into(), ..Default::default() };
        assert!(outcome_holds(&o, Some((10, 20)), (100, "stock"), "a.usmap"));
        assert!(!outcome_holds(&o, Some((10, 20)), (100, "other"), "a.usmap"), "a payload changed without a date change");
        assert!(!outcome_holds(&o, Some((11, 20)), (100, "stock"), "a.usmap"), "a new copy of the mod");
        assert!(!outcome_holds(&o, Some((10, 20)), (200, "stock"), "a.usmap"), "a new game build");
        assert!(!outcome_holds(&o, Some((10, 20)), (100, "stock"), "b.usmap"), "new mappings");
        assert!(!outcome_holds(&o, None, (100, "stock"), "a.usmap"), "the mod is gone");
    }

    #[test]
    fn a_partially_named_class_list_is_not_a_failed_listing() {
        let row = |class: &str, mark: &str| ("a".into(), class.into(), mark.into());
        assert!(partial_classes(&[row("SkeletalMesh", ""), row("unknown", "")]));
        assert!(!partial_classes(&[row("unknown", "")]));
        assert!(!partial_classes(&[row("SkeletalMesh", ""), row("unknown", "unsure")]));
        assert!(!partial_classes(&[row("SkeletalMesh", ""), row("", "")]));
        let key = (PathBuf::from("partial.utoc"), None, String::from("test"));
        let rows = vec![row("SkeletalMesh", ""), row("unknown", "")];
        assert!(!repeated_partial(key.clone(), &rows));
        for other in [vec![row("unknown", "")], vec![row("SkeletalMesh", ""), row("unknown", "unsure")]] {
            assert!(!repeated_partial(key.clone(), &other));
            assert!(!repeated_partial(key.clone(), &rows));
        }
        for class in ["Texture2D", "", "SkeletalMesh"] {
            let other = vec![row(class, ""), row("unknown", "")];
            assert!(!repeated_partial(key.clone(), &other));
            assert!(!UNNAMED.lock().unwrap().get(&key).is_some_and(Option::is_none));
        }
        assert!(repeated_partial(key.clone(), &rows));
        assert!(!repeated_partial(key, &rows));
    }

    #[test]
    fn rescan_uses_the_same_disabled_container_as_the_scan() {
        let dir = tempfile::tempdir().unwrap();
        let off = dir.path().join("X.pak.bak_repak");
        let paths = [off.to_string_lossy().into_owned()];
        std::fs::write(&off, []).unwrap();
        for name in ["X.pak.utoc", "X.utoc"] {
            let toc = dir.path().join(name);
            std::fs::write(&toc, []).unwrap();
            assert_eq!(rescan_tocs(&paths), HashSet::from([toc.clone()]));
            std::fs::remove_file(toc).unwrap();
        }
        let own = dir.path().join("X.utoc");
        std::fs::write(&own, []).unwrap();
        std::fs::write(dir.path().join("X.pak.utoc"), []).unwrap();
        assert!(selected_toc(&off).is_err());
        assert_eq!(rescan_tocs(&paths), HashSet::from([own]));
    }

    #[test]
    fn scan_forget_drops_only_that_mods_records() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("s.json");
        std::fs::write(&store, r#"{"c:/m/a_p.utoc|x":1,"c:/m/a_p.utoc":2,"c:/m/a_p.utoc|9|8|y":3,"c:/m/a_p2.utoc|x":4}"#).unwrap();
        assert_eq!(forget_in(&store, &HashSet::from([checked_key(Path::new(r"C:\m\A_P.utoc"))])), 3);
        assert_eq!(std::fs::read_to_string(&store).unwrap(), r#"{"c:/m/a_p2.utoc|x":4}"#, "a name that only starts the same stays");
    }

    #[test]
    fn stamped_shader_findings_still_reach_the_package_check() {
        let mut c: Checked = serde_json::from_str(r#"{"game":1,"size":2,"modified":3,"outdated":true}"#).unwrap();
        assert!(c.report_before_names(|| false));
        assert!(!c.report_before_names(|| true));
        c.old_layout = true;
        c.layout_evidence = true;
        assert!(c.report_before_names(|| true));
    }

    #[test]
    fn a_native_answer_is_read_only_by_the_reader_that_gave_it() {
        use crate::xtra_native_route::MATERIALS;
        let dir = tempfile::tempdir().unwrap();
        let (tool, old, game) = (crate::xtra_vfx::parser_id(), "native-old", (200, "stock"));
        let store = dir.path().join("checks.json");
        let [ours, theirs, both] = ["Ours", "Theirs", "Both"].map(|n| {
            let utoc = dir.path().join(format!("{n}_P.utoc"));
            for ext in ["utoc", "ucas", "pak"] { std::fs::write(utoc.with_extension(ext), b"x").unwrap(); }
            utoc
        });
        let save = |reader: &str, utoc: &Path, outdated| save_finding(&store, utoc, Evidence::Scan(None, reader), game, outdated, false, None).unwrap();
        let read = |readers: &[&str], utoc: &Path| record_by(readers, &load_checked(&store), utoc, game).map(|c| c.outdated);
        for (reader, utoc, outdated) in [(MATERIALS, &ours, true), (tool, &theirs, true), (tool, &both, true), (MATERIALS, &both, false)] { save(reader, utoc, outdated); }
        assert_eq!([&ours, &theirs, &both].map(|u| read(&[MATERIALS, tool], u)), [Some(true), Some(true), Some(false)], "the native reader's come first");
        assert_eq!([&ours, &theirs, &both].map(|u| read(&[tool], u)), [None, Some(true), Some(true)], "with it off only its own are gone");
        assert_eq!([&ours, &theirs, &both].map(|u| read(&["native-new", tool], u)), [None, Some(true), Some(true)], "and so with a changed one");
        let all = load_checked(&store);
        let grouped = by_mod(&all);
        for readers in [&[MATERIALS, tool][..], &[tool], &["native-new", tool]] {
            for u in [&ours, &theirs, &both] {
                assert_eq!(grouped.get(checked_key(u).as_str()).and_then(|of| record_in(readers, of, u, game)), record_by(readers, &all, u, game), "the whole list looked up at once says the same");
            }
        }
        let shared = || serde_json::from_slice::<HashMap<String, Checked>>(&std::fs::read(&store).unwrap()).unwrap();
        assert!(shared().len() == 2 && !shared().values().any(is_native), "an app without the reader finds none of its answers");
        save(old, &ours, true);
        assert_eq!((read(&[MATERIALS, tool], &ours), load_checked(&store).len()), (None, 4), "one native answer a mod");
        save(tool, &both, true);
        assert_eq!(read(&[MATERIALS, tool], &both), Some(true), "UAssetTool looked after the native reader did");
        save(tool, &ours, true);
        assert_eq!((load_checked(&store).len(), shared().len()), (3, 3), "and the native answers are gone from their file too");
    }

    #[test]
    fn fresh_scan_keeps_confirmed_results_and_other_mods() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("checks.json");
        let mut records = HashMap::new();
        let c: Checked = serde_json::from_str(r#"{"game":1,"size":2,"modified":3,"outdated":true}"#).unwrap();
        records.insert("a.utoc|confirmed".to_owned(), c.clone());
        records.insert("a.utoc|old|decoder".to_owned(), Checked { old_layout: true, ..c.clone() });
        for k in ["a.utoc", "b.utoc|x", "b2.utoc|x"] {
            records.insert(k.to_owned(), Checked { unknown: Some("waiting".into()), ..c.clone() });
        }
        save_checked(&store, &records).unwrap();
        forget_checks(&store, &HashSet::from(["a.utoc".into(), "b.utoc".into()]));
        records.retain(|k, _| k == "a.utoc|confirmed" || k == "b2.utoc|x");
        assert_eq!(load_checked(&store), records);
    }

    #[test]
    fn an_extracted_package_and_the_game_listing_share_a_key() {
        // game_copies skips what the asset list lacks: an extract's path and the container's entry must key alike
        for (extracted, listed) in [
            ("Marvel/Content/Marvel/VFX/Materials/MI_Glow.uasset", "../../../Marvel/Content/Marvel/VFX/Materials/MI_Glow.uasset"),
            ("Marvel/Plugins/MarvelGAS/Content/Marvel/VFX/NS_Hit.uasset", "../../../Marvel/Plugins/MarvelGAS/Content/Marvel/VFX/NS_Hit.uasset"),
        ] {
            assert_eq!(match_key(extracted), match_key(listed), "{extracted}");
        }
    }

    #[test]
    fn a_container_keeps_its_time_until_its_sizes_change() {
        let mut known = HashMap::new();
        let p = PathBuf::from("C:/Paks/pakchunk0-Windows.utoc");
        let mut found = vec![(p.clone(), 10, 500, 100)];
        assert!(settle(&mut found, &mut known), "first seen: stored");
        assert_eq!(found[0].3, 100);
        found[0].3 = 900; // a Steam verify wrote it again, the same bytes
        assert!(!settle(&mut found, &mut known), "same sizes: nothing stored");
        assert_eq!(found[0].3, 100, "keeps the first time, so no game update is seen");
        let mut patched = vec![(p, 10, 600, 950)]; // an update grew its .ucas
        assert!(settle(&mut patched, &mut known));
        assert_eq!(patched[0].3, 950, "a real change keeps its new time");
    }

    #[test]
    fn packages_cooked_for_the_usmap_build_read_right_with_it() {
        assert_eq!(container_cl(Path::new("Patch_-Windows_1.1.3984769_P.utoc")), Some(3984769));
        assert_eq!(container_cl(Path::new("pakchunk0-Windows.utoc")), None);
        // by build, never by date: A is in today's patch, B last in the USMAP's own, C only in the base chunks
        let builds: GameAssets = [
            (match_key("Marvel/Content/Marvel/A.uasset"), 3984769),
            (match_key("Marvel/Content/Marvel/B.uasset"), 3962284),
            (match_key("Marvel/Content/Marvel/C.uasset"), 0),
        ]
        .into();
        let files = v(&["../../../Marvel/Content/Marvel/A.uasset", "Marvel/Content/Marvel/B.uasset", "Marvel/Content/Marvel/C.uasset"]);
        assert_eq!(changed_in(&builds, &files, 3962284, 0), v(&["../../../Marvel/Content/Marvel/A.uasset"]), "only what a newer patch holds waits");
        assert!(changed_in(&builds, &files, 3984769, 0).is_empty(), "the USMAP of the installed build reads everything");
        assert_eq!(changed_in(&builds, &files, 3939753, 0).len(), 2, "an older USMAP: both newer patches count");
        let rebuilt: GameAssets = [(match_key("Marvel/Content/Marvel/C.uasset"), 0)].into();
        assert_eq!(changed_in(&rebuilt, &files, 4159728, 4190311), v(&["Marvel/Content/Marvel/C.uasset"]), "a season rebuild: base chunks are the new build");
        assert!(changed_in(&rebuilt, &files, 4190311, 4190311).is_empty(), "the rebuild's own USMAP reads them");
        assert!(decoded_by_vfx("Marvel/Content/X/MI_Glow.uasset") && decoded_by_vfx("x/NS_Hit.uasset"));
        assert!(!decoded_by_vfx("x/T_Glow_D.uasset") && !decoded_by_vfx("x/SK_Body.uasset") && !decoded_by_vfx("x/MI_Glow.uexp"));
    }

    /// Containers a, b and c in a temp folder (10 bytes each, as game_containers would give them) with these file lists.
    fn lists(d: &Path, names: &[&str]) -> Vec<(PathBuf, u64, u64)> {
        names.iter().map(|n| {
            let p = d.join(format!("{n}.utoc"));
            std::fs::write(&p, [0u8; 10]).unwrap();
            std::fs::write(p.with_extension("ucas"), b"").unwrap();
            (p, 10, 20)
        }).collect()
    }
    fn files_of(utoc: &Path) -> Vec<String> {
        match utoc.file_stem().unwrap().to_str().unwrap() {
            "a" => v(&["../../../Marvel/Content/X/MI_A.uasset", "Marvel/Content/X/MI_B.uasset", "Marvel/Content/X/MI_E.uasset", "Marvel/Content/X/MI_E.uexp", "Marvel/Content/X/NoExt"]),
            "b" => v(&["Marvel/Content/Y/MI_B.uasset", "Engine/Content/X/MI_E.uasset", "/Game/Marvel/Z/Level.umap"]),
            _ => v(&["Marvel/Content/X/MI_A.uasset", "Marvel/Content/W/T_New.uasset"]),
        }
    }
    type Built = (GameAssets, AssetBuilds, bool, HashMap<String, Saved>);
    fn build(containers: &[(PathBuf, u64, u64)], saved: &HashMap<String, Saved>, reads: &std::sync::atomic::AtomicUsize) -> Built {
        let direct = |p: &Path| -> Option<Result<Vec<String>, String>> {
            reads.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Some(Ok(files_of(p)))
        };
        read_containers(containers, saved, &direct, &|_| panic!("the tool is asked only when the reader cannot"))
    }
    /// The same list: packages and their times, builds, names and their containers, and whether it is whole.
    fn same(a: &Built, b: &Built) -> bool {
        a.0 .0 == b.0 .0 && a.1.by_package.0 == b.1.by_package.0 && a.1.names().keys == b.1.names().keys && a.1.names().masks == b.1.names().masks
            && a.1.names().of == b.1.names().of && a.1.unread == b.1.unread && a.1.complete == b.1.complete && a.2 == b.2
    }

    #[test]
    fn a_containers_own_list_tells_its_packages_and_names() {
        let d = tempfile::tempdir().unwrap();
        let mut cs = lists(d.path(), &["a", "b", "c"]);
        cs[1].2 = 30;
        let n = std::sync::atomic::AtomicUsize::new(0);
        let (set, builds, complete, fresh) = build(&cs, &HashMap::new(), &n);
        assert!(complete && fresh.len() == 3);
        assert_eq!(set.get(&match_key("Marvel/Content/X/MI_A.uasset")), Some(&20));
        assert_eq!(set.get(&match_key("Marvel/Content/Y/MI_B.uasset")), Some(&30), "b's time");
        assert!(set.has_folder(&match_key("Marvel/Content/Y/Other.uasset")) && !set.has_folder(&match_key("Marvel/Content/V/Other.uasset")));
        assert!(set.contains_key(&match_key("/Game/Marvel/Z/Level.umap")) && !set.contains_key(&match_key("Marvel/Content/X/NoExt")));
        assert!(builds.names.get().is_none(), "a verdict needs no name index");
        let held = |i: usize, name: &str| builds.names().hold(&cs[i], name);
        assert_eq!([held(0, "mi_a"), held(1, "mi_a"), held(1, "mi_b"), held(0, "mi_c"), held(0, "noext")], [Some(true), Some(false), Some(true), Some(false), Some(true)]);
        assert!(builds.pending_names.lock().unwrap().is_empty());
        assert!(std::ptr::eq(builds.names(), builds.names()));
        let at = |i: usize, rel: &str| builds.names().hold_path(&cs[i], rel);
        assert_eq!([at(0, "marvel/content/x/mi_b"), at(0, "marvel/content/y/mi_b"), at(1, "marvel/content/y/mi_b")], [Some(true), Some(false), Some(true)], "a name at two paths");
        assert_eq!([at(0, "engine/content/x/mi_e"), at(1, "Engine/Content/X/MI_E"), at(0, "Marvel/Content/X/MI_E")], [Some(false), Some(true), Some(true)], "the same path under two roots is two");
        std::fs::File::options().write(true).open(&cs[0].0).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(9_000)).unwrap();
        assert_eq!(held(0, "mi_c"), None, "replaced by another of the same size: asked");
    }

    #[test]
    fn an_update_reads_only_the_containers_it_wrote() {
        let d = tempfile::tempdir().unwrap();
        let cs = lists(d.path(), &["a", "b", "c"]);
        let n = std::sync::atomic::AtomicUsize::new(0);
        let full = build(&cs, &HashMap::new(), &n);
        assert_eq!(n.swap(0, std::sync::atomic::Ordering::Relaxed), 3);
        // saved and loaded back, as the next launch does
        let file = d.path().join("lists.bin");
        save_lists(&file, "logic", &full.3, false).unwrap();
        let saved = load_lists(&file, "logic").expect("saved by the same code");
        assert_eq!(saved, full.3);
        let again = build(&cs, &saved, &n);
        assert_eq!(n.swap(0, std::sync::atomic::Ordering::Relaxed), 0, "nothing changed: nothing read");
        assert!(same(&again, &full) && again.3.is_empty());
        // one container stamped stale (an update wrote it): it alone is read, and the list is the same as a full read
        let mut stale = saved.clone();
        stale.get_mut(&checked_key(&cs[1].0)).unwrap().stamp.1 += 1;
        let one = build(&cs, &stale, &n);
        assert_eq!(n.swap(0, std::sync::atomic::Ordering::Relaxed), 1);
        assert!(same(&one, &full) && one.3.len() == 1 && one.3.contains_key(&checked_key(&cs[1].0)));
        // a new container before the others: every mask is numbered by the places now, never the saved ones
        let mut more = lists(d.path(), &["0"]);
        more.extend(cs.iter().cloned());
        let shifted = build(&more, &saved, &n);
        assert_eq!(n.swap(0, std::sync::atomic::Ordering::Relaxed), 1);
        let shifted_full = build(&more, &HashMap::new(), &n);
        n.swap(0, std::sync::atomic::Ordering::Relaxed);
        assert!(same(&shifted, &shifted_full));
        assert_eq!(shifted.1.names().hold(&more[1], "mi_b"), Some(true));
        assert_eq!(shifted.1.names().hold(&more[0], "mi_b"), Some(false));
        // a grown .ucas is another file too
        std::fs::write(cs[2].0.with_extension("ucas"), [0u8; 4]).unwrap();
        build(&cs, &saved, &n);
        assert_eq!(n.swap(0, std::sync::atomic::Ordering::Relaxed), 1);
    }

    #[test]
    fn a_newer_base_needs_the_whole_list_before_a_rebuild() {
        let dir = tempfile::tempdir().unwrap();
        let cs = lists(dir.path(), &["a", "b"]);
        let files = v(&["Marvel/Content/X/MI_A.uasset"]);
        let check = |builds: &AssetBuilds| changes_for(builds, &files, 200001, 200002);
        let unread = |_: &Path| Some(Err("locked".to_string()));
        let partial = read_containers(&cs, &HashMap::new(), &|p| {
            if p == cs[0].0 { Some(Ok(v(&["Marvel/Content/X/MI_Other.uasset"]))) } else { unread(p) }
        }, &|_| unreachable!());
        assert!(!partial.1.complete);
        assert_eq!(judge("m.pak", &facts(&files), &partial.0).unwrap().kind, "broken");
        assert_eq!(judge("m.pak", &Facts { listed: partial.1.complete, ..facts(&files) }, &partial.0), None);
        assert_eq!(check(&partial.1), None);
        let none = read_containers(&cs, &HashMap::new(), &unread, &|_| unreachable!());
        assert_eq!(check(&none.1), None);
        let recovered = read_containers(&cs, &partial.3, &|_| Some(Ok(files.clone())), &|_| unreachable!());
        assert_eq!(check(&recovered.1), Some(files.clone()));
        assert_eq!(judge("m.pak", &facts(&files), &recovered.0), None);
        assert_eq!(changes_for(&recovered.1, &files, 200002, 200002), Some(vec![]));
        assert_eq!(changes_for(&partial.1, &files, 200001, 0), Some(vec![]));
    }

    #[test]
    fn a_container_that_cannot_be_read_is_not_saved_and_the_list_has_a_gap() {
        let d = tempfile::tempdir().unwrap();
        let cs = lists(d.path(), &["a", "Patch_-Windows_1.1.3962284_P", "c"]);
        let tool_asked = std::sync::atomic::AtomicUsize::new(0);
        let direct = |p: &Path| -> Option<Result<Vec<String>, String>> { match p.file_stem().unwrap().to_str().unwrap() {
            "a" => Some(Ok(files_of(p))),
            "c" => None, // the reader cannot: the tool reads it
            _ => Some(Err("it is cut short".to_string())),
        } };
        let tool = |p: &Path| -> Result<Vec<String>, String> {
            tool_asked.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Ok(files_of(p))
        };
        let (set, builds, complete, fresh) = read_containers(&cs, &HashMap::new(), &direct, &tool);
        assert!(!complete && !builds.complete);
        assert_eq!(builds.lacks, vec![cs[1].0.clone()]);
        assert_eq!(builds.unread, 3962284);
        assert_eq!(changes_for(&builds, &[], 3962283, 0), None);
        assert_eq!(changes_for(&builds, &[], 3962284, 0), Some(vec![]));
        assert_eq!(tool_asked.load(std::sync::atomic::Ordering::Relaxed), 1);
        assert!(set.contains_key(&match_key("Marvel/Content/W/T_New.uasset")), "c, by the tool");
        assert_eq!(fresh.len(), 2);
        assert!(!fresh.contains_key(&checked_key(&cs[1].0)), "never saved as a container without files");
        // the next build still reads it
        let n = std::sync::atomic::AtomicUsize::new(0);
        let next = build(&cs, &fresh, &n);
        assert_eq!(n.load(std::sync::atomic::Ordering::Relaxed), 1);
        assert!(next.2 && next.3.contains_key(&checked_key(&cs[1].0)));
        // nothing read at all: no list
        let none = read_containers(&cs, &HashMap::new(), &|_| Some(Err("no".into())), &|_| unreachable!());
        assert!(none.0 .0.is_empty() && !none.2 && none.3.is_empty());
    }

    use crate::xtra_iostore_read::tests::rewrite;

    #[test]
    fn a_single_pass_keeps_the_list_key_in_path_order_and_sees_missing_or_replaced_parts() {
        let d = tempfile::tempdir().unwrap();
        let files = lists(d.path(), &["pakchunk2", "pakchunk10", "Patch_1_P", "global", "not_stock"]);
        let now = || {
            let key = current_key(d.path());
            assert_eq!(key, list_key(d.path(), &game_containers(d.path())).0);
            key
        };
        let part = d.path().join("pakchunk2_s1.ucas");
        assert!(crate::xtra_iostore_read::game_generation(d.path(), true).is_ok());
        let a = now();
        rewrite(&files[0].0, &[1; 10], 1_000_000);
        let b = now();
        std::fs::write(&part, [2; 12]).unwrap();
        let c = now();
        rewrite(&part, &[3; 12], 2_000_000);
        let e = now();
        std::fs::remove_file(files[1].0.with_extension("ucas")).unwrap();
        assert_eq!([a, b, c, e, now()].into_iter().collect::<HashSet<_>>().len(), 5);
    }

    #[test]
    fn a_same_size_rewrite_or_a_changed_or_missing_ucas_is_another_list() {
        let d = tempfile::tempdir().unwrap();
        // as game_containers gives them once settled: the same size and settled time whatever happens below
        let cs = lists(d.path(), &["a"]);
        let ucas = cs[0].0.with_extension("ucas");
        let mut keys = vec![list_key(d.path(), &cs).0];
        rewrite(&cs[0].0, &[1u8; 10], 1_000_000);
        keys.push(list_key(d.path(), &cs).0);
        rewrite(&ucas, &[], 2_000_000);
        keys.push(list_key(d.path(), &cs).0);
        std::fs::remove_file(&ucas).unwrap();
        keys.push(list_key(d.path(), &cs).0);
        assert_eq!(keys.iter().collect::<HashSet<_>>().len(), 4, "a list in memory is never this one's: {keys:?}");
        assert_eq!(gen_of(&cs[0].0), 0, "no .ucas: no generation");
    }

    #[test]
    fn a_saved_list_is_used_only_while_every_part_of_its_container_is_the_same() {
        let d = tempfile::tempdir().unwrap();
        let cs = lists(d.path(), &["a", "b", "c"]);
        let saved = build(&cs, &HashMap::new(), &std::sync::atomic::AtomicUsize::new(0)).3;
        assert_eq!(current_saved(&saved, &cs).len(), 3);
        rewrite(&cs[1].0.with_extension("ucas"), &[], 1_000_000);
        rewrite(&cs[2].0, &[7u8; 10], 1_000_000);
        let current = current_saved(&saved, &cs);
        assert!(current.len() == 1 && current.contains_key(&checked_key(&cs[0].0)), "b's .ucas and c's .utoc were rewritten at the same sizes");
    }

    #[test]
    fn a_container_that_changes_while_it_is_read_or_lacks_its_ucas_is_a_gap() {
        let d = tempfile::tempdir().unwrap();
        let cs = lists(d.path(), &["a", "b", "c"]);
        std::fs::remove_file(cs[2].0.with_extension("ucas")).unwrap();
        // b is rewritten at the same size while its list is read
        let direct = |p: &Path| -> Option<Result<Vec<String>, String>> {
            if p.file_stem().is_some_and(|s| s == "b") {
                rewrite(p, &[2u8; 10], 3_000_000);
            }
            Some(Ok(files_of(p)))
        };
        let (set, builds, complete, fresh) = read_containers(&cs, &HashMap::new(), &direct, &|_| unreachable!());
        assert!(!complete && !builds.complete);
        assert_eq!(builds.lacks, vec![cs[1].0.clone(), cs[2].0.clone()]);
        assert!(fresh.len() == 1 && fresh.contains_key(&checked_key(&cs[0].0)), "never saved");
        assert!(!set.contains_key(&match_key("Marvel/Content/Y/MI_B.uasset")) && !set.contains_key(&match_key("Marvel/Content/W/T_New.uasset")), "never merged");
        // once b is still and c has its .ucas again, both are read
        std::fs::write(cs[2].0.with_extension("ucas"), b"").unwrap();
        assert!(build(&cs, &fresh, &std::sync::atomic::AtomicUsize::new(0)).2);
    }

    #[test]
    fn a_list_read_while_the_game_changed_is_never_the_whole_list() {
        let d = tempfile::tempdir().unwrap();
        let m = crate::xtra_iostore_read::tests::made(&[1, 2, 3], 64);
        let mut toc = m.utoc.clone();
        toc.resize(toc.len() + 33, 0); // the chunk hash whole_toc counts
        let utoc = d.path().join("pakchunk0-Windows.utoc");
        rewrite(&utoc, &toc, 1_000_000);
        rewrite(&utoc.with_extension("ucas"), &m.ucas, 1_000_000);
        let once = std::sync::atomic::AtomicBool::new(false);
        // an update lands after this call took its turn and before it reads: what it read is not the list it started for
        let first = game_assets_if(d.path(), || {
            if !once.swap(true, std::sync::atomic::Ordering::SeqCst) {
                rewrite(&utoc.with_extension("ucas"), &m.ucas, 2_000_000);
            }
            true
        }).expect("read");
        assert!(!whole_list(&first), "a list of two generations");
        let second = game_assets(d.path()).expect("read again");
        assert!(!Arc::ptr_eq(&first, &second) && whole_list(&second), "the next call reads the game as it is");
    }

    #[test]
    fn saved_lists_load_back_only_for_the_same_reading_code() {
        let d = tempfile::tempdir().unwrap();
        let cs = lists(d.path(), &["a", "b"]);
        let n = std::sync::atomic::AtomicUsize::new(0);
        let all = build(&cs, &HashMap::new(), &n).3;
        let file = d.path().join("lists.bin");
        save_lists(&file, "logic1", &all, false).unwrap();
        assert_eq!(load_lists(&file, "logic1").as_ref(), Some(&all));
        assert!(load_lists(&file, "logic2").is_none(), "other reading code's lists are not used");
        // another copy's lists move to the second slot, our own are replaced in place
        save_lists(&file, "logic2", &all, false).unwrap();
        assert!(load_lists(&file.with_extension("prev.bin"), "logic1").is_some() && load_lists(&file, "logic2").is_some());
        save_lists(&file, "logic2", &HashMap::new(), true).unwrap();
        assert!(load_lists(&file.with_extension("prev.bin"), "logic1").is_some(), "kept");
        save_lists(&file, "logic1", &all, false).unwrap();
        let bytes = std::fs::read(&file).unwrap();
        std::fs::write(&file, &bytes[..bytes.len() - 5]).unwrap();
        assert!(load_lists(&file, "logic1").is_none(), "a cut-off file is not used");
        for at in [9, bytes.len() / 2, bytes.len() - 20, bytes.len() - 1] {
            let mut one = bytes.clone();
            one[at] ^= 1;
            std::fs::write(&file, &one).unwrap();
            assert!(load_lists(&file, "logic1").is_none(), "one changed byte at {at}: read again");
            assert_eq!(written_by(&file, "logic1"), at > 30, "a damaged list of this code is still its own slot");
        }
        // the record count after magic, logic length and logic: a damaged one is refused before anything is allocated
        let mut damaged = bytes.clone();
        let at = 8 + 8 + "logic1".len();
        damaged[at..at + 8].copy_from_slice(&u64::MAX.to_le_bytes());
        let body = damaged.len() - 8;
        let sum = fnv(&damaged[..body]);
        damaged[body..].copy_from_slice(&sum.to_le_bytes());
        std::fs::write(&file, &damaged).unwrap();
        assert!(load_lists(&file, "logic1").is_none(), "a damaged count is not trusted");
        assert_ne!(fingerprint("marvel/a"), fingerprint("marvel/b"));
        assert_eq!(fingerprint("a"), 0xaf63_dc4c_8601_ec8c, "FNV-1a's published value: the saved list reads the same in every build");
    }

    const GAME_PAKS: &str = r"C:\Program Files (x86)\Steam\steamapps\common\MarvelRivals\MarvelGame\Marvel\Content\Paks";

    /// The asset list as it was read before the containers' own lists (origin/main's read_containers): UAssetTool on every container.
    fn read_by_tool_before(containers: &[(PathBuf, u64, u64)]) -> (GameAssets, AssetBuilds, bool) {
        let (mut set, mut builds, mut complete) = (GameAssets::default(), AssetBuilds::default(), true);
        let mut holds: HashMap<u64, u64> = HashMap::new();
        let mut at_path: HashMap<u64, (u64, u64)> = HashMap::new();
        let mut of = Vec::new();
        for (bit, (utoc, size, at)) in containers.iter().enumerate() {
            let cl = container_cl(utoc).unwrap_or(0);
            let (read, g) = timed(utoc, *size, || whole_toc(utoc).and_then(|()| crate::utoc_utils::try_read_utoc(utoc)));
            of.push((utoc.file_name().unwrap_or_default().to_string_lossy().to_string(), *size, g));
            match read {
                Ok(entries) => {
                    for f in entries.iter().map(|e| &e.file_path).filter(|f| !f.rsplit(['/', '\\']).next().unwrap_or(f).contains('.')) {
                        let (name, bit) = (fingerprint(&bare_name(f)), 1u64.checked_shl(bit as u32).unwrap_or(0));
                        *holds.entry(name).or_default() |= bit;
                        at_path.entry(path_key(&format!("{f}.uasset"))).or_insert((name, 0)).1 |= bit;
                    }
                    for f in entries.iter().map(|e| &e.file_path).filter(|f| is_package(f)) {
                        let k = match_key(f);
                        set.raise_fp(fingerprint(&k), *at);
                        k.rfind('/').iter().for_each(|end| set.raise_fp(fingerprint(&k[..=*end]), *at));
                        builds.by_package.raise_fp(fingerprint(&k), cl);
                        if f.to_ascii_lowercase().ends_with(".uasset") {
                            let (name, bit) = (fingerprint(&bare_name(f)), 1u64.checked_shl(bit as u32).unwrap_or(0));
                            *holds.entry(name).or_default() |= bit;
                            at_path.entry(path_key(f)).or_insert((name, 0)).1 |= bit;
                        }
                    }
                }
                Err(_) => {
                    builds.unread = builds.unread.max(cl);
                    builds.lacks.push(utoc.clone());
                    complete = false;
                }
            }
        }
        builds.complete = complete;
        if containers.len() <= 64 {
            let mut paths: HashMap<u64, usize> = HashMap::new();
            at_path.values().for_each(|(name, _)| *paths.entry(*name).or_default() += 1);
            holds.extend(at_path.iter().filter(|(_, (name, _))| paths[name] > 1).map(|(p, (_, mask))| (*p, *mask)));
            let mut pairs: Vec<(u64, u64)> = holds.into_iter().collect();
            pairs.sort_unstable();
            let (keys, masks) = pairs.into_iter().unzip();
            assert!(builds.names.set(Names { of, keys, masks }).is_ok());
        }
        (set, builds, complete)
    }

    #[test]
    fn a_long_list_is_keyed_in_parts_as_a_short_one_is() {
        let files: Vec<String> = (0..70_000).map(|i| format!("/Game/F{}/T_{i}.uasset", i % 40_000)).collect();
        let all = listed_of(&files);
        let mut packages: Vec<u64> = files.iter().map(|f| fingerprint(&match_key(f))).collect();
        packages.sort_unstable();
        assert_eq!((all.packages, all.names.len(), all.folders.len()), (packages, 70_000, 40_000));
        assert_eq!(listed_of(&[]), Listed::default());
    }

    /// The gate: each container's own list matches UAssetTool's, and the whole asset list matches the one read before.
    #[test]
    #[ignore = "reads the installed game, and UAssetTool"]
    fn real_game_asset_list_is_the_same_as_uasset_tools() {
        if !Path::new(GAME_PAKS).is_dir() {
            return;
        }
        let containers = game_containers(Path::new(GAME_PAKS));
        assert!(containers.len() >= 25, "{} containers", containers.len());
        let mut differ = 0;
        for (utoc, ..) in &containers {
            let name = utoc.file_name().unwrap().to_string_lossy().to_string();
            let mut ours = read_directly(utoc).expect("the reader reads every game container").expect("its list");
            let mut theirs = read_by_tool(utoc).expect("the tool reads it");
            let no_ext = theirs.iter().filter(|f| !f.rsplit(['/', '\\']).next().unwrap_or(f).contains('.')).count();
            ours.sort();
            theirs.sort();
            let only_ours: Vec<&String> = ours.iter().filter(|f| theirs.binary_search(f).is_err()).collect();
            let only_theirs: Vec<&String> = theirs.iter().filter(|f| ours.binary_search(f).is_err()).collect();
            eprintln!("{name}: {} files ({no_ext} without an extension), {} only from the reader, {} only from the tool", theirs.len(), only_ours.len(), only_theirs.len());
            if ours != theirs || listed_of(&ours) != listed_of(&theirs) {
                differ += 1;
                eprintln!("  reader only, first 50: {:?}", &only_ours[..only_ours.len().min(50)]);
                eprintln!("  tool only, first 50: {:?}", &only_theirs[..only_theirs.len().min(50)]);
                eprintln!("  same length {}, same multiset {}", ours.len() == theirs.len(), ours == theirs);
            }
        }
        let before = read_by_tool_before(&containers);
        let after = read_containers(&containers, &HashMap::new(), &read_directly, &|_| panic!("the reader read every container"));
        eprintln!("packages {} / {}, builds {} / {}, names {} / {}", before.0.len(), after.0.len(), before.1.by_package.len(), after.1.by_package.len(), before.1.names().keys.len(), after.1.names().keys.len());
        assert_eq!(differ, 0, "containers whose lists differ");
        assert!(before.0 .0 == after.0 .0, "the asset list");
        assert!(before.1.by_package.0 == after.1.by_package.0, "the builds");
        assert_eq!(before.1.names().keys, after.1.names().keys, "the names");
        assert_eq!(before.1.names().masks, after.1.names().masks, "the masks");
        assert_eq!(before.1.names().of, after.1.names().of);
        assert!(before.2 && after.2 && before.1.unread == after.1.unread);
    }

    /// One container stamped stale in a scratch copy of the store: it alone is read, and the list equals a full read.
    #[test]
    #[ignore = "reads the installed game"]
    fn real_game_rereads_only_a_changed_container() {
        if !Path::new(GAME_PAKS).is_dir() {
            return;
        }
        let containers = game_containers(Path::new(GAME_PAKS));
        let reads = std::sync::atomic::AtomicUsize::new(0);
        let direct = |p: &Path| {
            reads.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            read_directly(p)
        };
        let full = read_containers(&containers, &HashMap::new(), &direct, &read_by_tool);
        assert!(full.2 && full.3.len() == containers.len());
        assert_eq!(reads.swap(0, std::sync::atomic::Ordering::Relaxed), containers.len());
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("repakxtra-game-lists.bin");
        save_lists(&file, "logic", &full.3, false).unwrap();
        let mut saved = load_lists(&file, "logic").unwrap();
        let changed = &containers[containers.len() - 1];
        saved.get_mut(&checked_key(&changed.0)).unwrap().stamp.1 -= 1;
        save_lists(&file, "logic", &saved, true).unwrap();
        let one = read_containers(&containers, &load_lists(&file, "logic").unwrap(), &direct, &read_by_tool);
        assert_eq!(reads.load(std::sync::atomic::Ordering::Relaxed), 1);
        assert!(one.3.len() == 1 && one.3.contains_key(&checked_key(&changed.0)));
        let as_built = |b: &(GameAssets, AssetBuilds, bool, HashMap<String, Saved>)| (b.0 .0.clone(), b.1.by_package.0.clone(), b.1.names().keys.clone(), b.1.names().masks.clone(), b.1.names().of.clone(), b.2);
        assert!(as_built(&one) == as_built(&full));
    }

    #[test]
    fn only_the_games_own_containers_count() {
        for n in ["pakchunk0-Windows.utoc", "pakchunkVFX-Windows.utoc", "Patch_-Windows_1.1.3962284_P.utoc", "global.utoc"] {
            assert!(is_game_container(n), "{n}");
        }
        for n in ["!ProjectGalacta_9999999_P.utoc", "!ProjectSigeon_9999999_P.utoc", "MyMod_P.utoc", "pakchunk0-Windows.pak"] {
            assert!(!is_game_container(n), "{n}: a loader, a mod or no container");
        }
    }

    /// The game holds SK_1026_1026001, last written at 100 (seconds).
    fn game() -> GameAssets {
        [(match_key("/Game/Marvel/Characters/1026/1026001/Meshes/SK_1026_1026001.uasset"), 100)].into()
    }
    fn v(files: &[&str]) -> Vec<String> {
        files.iter().map(|s| s.to_string()).collect()
    }
    fn facts(files: &[String]) -> Facts<'_> {
        Facts { files, galacta: false, vfx: false, materials: false, fixed: false, cleared: false, has_blueprint: false, old_anims: 0, listed: true, old_layout: false, layout: None, mesh: None, class_marks: (0, 0, 0) }
    }
    const LIVE: &str = "Marvel/Content/Marvel/Characters/1026/1026001/Meshes/SK_1026_1026001.uasset";

    #[test]
    fn a_mod_whose_targets_are_gone_is_broken() {
        let files = v(&["../../../Marvel/Content/Marvel/Characters/1026/1026001/Meshes/SK_1026_OLD.uasset", "x/SK_1026_OLD.uexp"]);
        assert_eq!(judge("m", &facts(&files), &game()).map(|j| j.kind), Some("broken"));
    }

    #[test]
    fn a_mod_with_one_live_target_is_fine() {
        let files = v(&[LIVE, "Marvel/Content/New/T_Extra.uasset"]);
        assert_eq!(judge("m", &facts(&files), &game()), None);
    }

    #[test]
    fn galacta_skins_add_new_files_and_are_not_broken() {
        let files = v(&["Marvel/Content/Marvel/Characters/1026/1026001/Meshes/T_Cat_New_D.uasset"]);
        assert_eq!(judge("m.pak", &Facts { galacta: true, ..facts(&files) }, &game()), None);
        assert_eq!(judge("m.pak", &facts(&files), &game()).map(|j| j.kind), Some("broken"), "the same files without the Galacta tag");
    }

    #[test]
    fn broken_needs_the_games_whole_list_and_nothing_that_works_anyway() {
        let gone = "Marvel/Content/Marvel/Characters/1026/1026001/Meshes/SK_1026_OLD.uasset";
        assert_eq!(judge("m", &facts(&v(&[gone])), &game()).map(|j| j.kind), Some("broken"));
        assert_eq!(judge("m", &Facts { listed: false, ..facts(&v(&[gone])) }, &game()), None, "one of the game's containers could not be read");
        for raw in ["Marvel/Content/WwiseAudio/bnk_vo_1026001.bnk", "Marvel/Config/DefaultGame.ini", "Marvel/Content/Localization/Game/en/Game.locres", "Marvel/Content/Movies/Intro.bk2"] {
            assert_eq!(judge("m", &facts(&v(&[gone, raw])), &game()), None, "{raw} works whatever the package does");
        }
        for part in ["Marvel/Content/X.uexp", "Marvel/Content/X.m.ubulk", "Marvel/Content/X.uptnl", "/chunknames", "/patched_files", "readme.txt", "README.png", "Preview/shot.jpg", "Preview/Content/shot.jpg", "marvel", "Content/note", "Marvel/Content/Preview.png"] {
            assert_eq!(judge("m", &facts(&v(&[gone, part])), &game()).map(|j| j.kind), Some("broken"), "{part} is no file of the game's");
        }
        assert_eq!(judge("m", &facts(&v(&["Marvel/Content/CableHud/WBP_Core.uasset", "Marvel/Content/Marvel/UI/CableMarks/WBP_Item.uasset"])), &game()), None, "its own folders: an add-on replaces nothing");
    }

    #[test]
    fn a_container_that_could_not_be_looked_at_makes_the_list_incomplete() {
        let d = tempfile::tempdir().unwrap();
        for n in ["pakchunk0-Windows.utoc", "global.utoc", "MyMod_P.utoc"] {
            std::fs::write(d.path().join(n), b"x").unwrap();
        }
        assert_eq!(container_count(d.path()), Some(2));
        assert_eq!(game_containers(d.path()).len(), 2);
        std::fs::create_dir(d.path().join("~mods")).unwrap();
        assert_eq!(container_count(d.path()), Some(2), "the mods folder is no container");
        assert_eq!(container_count(&d.path().join("gone")), None);
        let all = game_containers(d.path());
        let (whole, gap) = (list_key(d.path(), &all), list_key(d.path(), &all[..1]));
        assert!(whole.1 && !gap.1 && gap.0 != build_key(&all[..1]), "a saved list of the game before the container came is not this one's");
    }

    #[test]
    fn a_container_cut_short_is_not_an_empty_one() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("pakchunkUI-Windows.utoc");
        let mut toc = b"-==--==--==--==-".to_vec();
        toc.resize(144, 0);
        // 2 chunks, 3 blocks of 12 bytes, 1 method name of 32, a file list of 100 bytes, 1 hash seed, signed
        for (at, v) in [(20, 144u32), (24, 2), (28, 3), (32, 12), (36, 1), (40, 32), (48, 100), (84, 1), (96, 0)] {
            toc[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        toc[80] = 13;
        let head = 144 + 2 * 22 + 4 + 36 + 32;
        let whole = head + 4 + 2 * 256 + 60 + 100 + 2 * 33;
        for (len, ok) in [(whole, true), (whole + 900, true), (whole - 1, false), (150, false), (20, false)] {
            let mut b = toc.clone();
            b.resize(len, 0);
            if len > head + 4 {
                b[head..head + 4].copy_from_slice(&256u32.to_le_bytes()); // the signatures' size
            }
            std::fs::write(&p, &b).unwrap();
            assert_eq!(whole_toc(&p).is_ok(), ok, "{len} of {whole} bytes");
        }
        std::fs::write(&p, vec![0u8; whole]).unwrap();
        assert!(whole_toc(&p).is_err(), "not a container");
        assert!(whole_toc(&d.path().join("gone.utoc")).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn a_container_another_program_writes_is_not_readable() {
        let d = tempfile::tempdir().unwrap();
        let mut toc = b"-==--==--==--==-".to_vec();
        toc.resize(144, 0);
        toc[20] = 144; // an empty container's .utoc: its header alone
        for n in ["pakchunk0-Windows.utoc", "pakchunk0-Windows.ucas", "global.utoc", "global.ucas"] {
            std::fs::write(d.path().join(n), &toc).unwrap();
        }
        assert!(hold_game(d.path()).is_some());
        let held = std::fs::File::options().write(true).open(d.path().join("pakchunk0-Windows.ucas")).unwrap();
        assert!(hold_game(d.path()).is_none(), "the tool cannot open it, and an extract would go on without it");
        drop(held);
        let kept = hold_game(d.path()).expect("free again");
        assert!(std::fs::File::options().write(true).open(d.path().join("pakchunk0-Windows.ucas")).is_err(), "nobody writes while it is held");
        assert!(hold_game(d.path()).is_some(), "the tool opens them beside it");
        drop(kept);
        std::fs::write(d.path().join("global.utoc"), &toc[..100]).unwrap();
        assert!(hold_game(d.path()).is_none(), "one is cut short");
        std::fs::write(d.path().join("global.utoc"), &toc).unwrap();
        std::fs::remove_file(d.path().join("global.ucas")).unwrap();
        assert!(hold_game(d.path()).is_none(), "half of one is gone");
    }

    #[test]
    fn plugin_content_matches_the_games_spelling() {
        let game: GameAssets = [(match_key("../../../Marvel/Plugins/MarvelGAS/Content/Marvel/VFX/Particles/NS_A.uasset"), 1)].into();
        assert_eq!(judge("m.pak", &facts(&v(&["MarvelGAS/Marvel/VFX/Particles/NS_A.uasset"])), &game), None);
    }

    #[test]
    fn raw_only_mods_get_no_verdict() {
        assert_eq!(judge("m", &facts(&v(&["Marvel/Content/WwiseAudio/Windows/123.wem"])), &game()), None);
    }

    #[test]
    fn a_blueprint_mod_gets_no_badge_from_its_date_alone() {
        let files = v(&[LIVE]);
        let bp = |layout| Facts { has_blueprint: true, layout, ..facts(&files) };
        assert_eq!(judge("m.pak", &bp(None), &game()), None, "older than the update, not compared yet: no guess a later check takes back");
        assert_eq!(judge("m.bak_repak", &bp(Some(Some("x".into()))), &game()).map(|j| j.kind), Some("risky"), "off too, once the check found it");
    }

    #[test]
    fn a_blueprint_mods_layout_check_decides_over_its_date() {
        let files = v(&[LIVE]);
        let bp = |layout| Facts { has_blueprint: true, layout, ..facts(&files) };
        assert_eq!(judge("m.pak", &bp(Some(None)), &game()), None, "older than the update, but its classes match the game's");
        let found = judge("m.pak", &bp(Some(Some("The game's WBP_X has 1 function this copy lacks (OnA).".into()))), &game()).unwrap();
        assert_eq!((found.kind, found.reason.as_str()), ("risky", "The game's WBP_X has 1 function this copy lacks (OnA)."), "newer than the update, made from old files");
        assert_eq!(judge("m.pak", &bp(None), &game()), None, "not compared yet: no badge");
        assert_eq!(judge("m.pak", &Facts { layout: Some(Some("x".into())), ..facts(&files) }, &game()), None, "not a Blueprint mod");
    }

    #[test]
    fn a_vfx_verdict_counts_its_stale_niagara_files() {
        let mut game = game();
        for f in ["/Game/Marvel/VFX/NS_Burst.uasset", "/Game/Marvel/VFX/CurveAtlas_1026.uasset", "/Game/Marvel/VFX/MI_Glow.uasset"] {
            game.insert(match_key(f), 100);
        }
        let files = v(&["Marvel/Content/Marvel/VFX/NS_Burst.uasset", "Marvel/Content/Marvel/VFX/CurveAtlas_1026.uasset", "Marvel/Content/Marvel/VFX/MI_Glow.uasset"]);
        let verdict = judge("m.pak", &Facts { vfx: true, old_layout: true, ..facts(&files) }, &game).unwrap();
        assert_eq!((verdict.kind, verdict.stale_niagara), ("vfx", 2), "the material is rebuilt, the two Niagara files are left out");
    }

    #[test]
    fn a_vfx_mod_gets_a_badge_only_from_a_check() {
        let files = v(&[LIVE, "Marvel/Content/Marvel/VFX/NS_Own.uasset"]);
        let vfx = || Facts { vfx: true, ..facts(&files) };
        assert_eq!(judge("m.pak", &vfx(), &game()), None, "game files newer than the mod: a guess the materials check could take back");
        assert_eq!(judge("m.pak", &Facts { old_layout: true, ..vfx() }, &game()).map(|j| j.kind), Some("vfx"), "the Niagara scan found the old layout");
        assert_eq!(judge("m.pak", &Facts { old_layout: true, cleared: true, ..vfx() }, &game()), None, "a materials check cleared it");
    }

    #[test]
    fn another_decoders_finding_stands_until_this_one_looks() {
        let dir = tempfile::tempdir().unwrap();
        let (utoc, store) = (dir.path().join("mod.utoc"), dir.path().join("checked.json"));
        for ext in ["utoc", "ucas", "pak"] { std::fs::write(utoc.with_extension(ext), b"toc").unwrap(); }
        remember_checked(&store, &utoc, Some((1, 1)), (200, "stock"), true, true, None).unwrap();
        assert!(!store.exists(), "nothing is kept for a mod replaced while it was read");
        remember_checked(&store, &utoc, None, (200, "stock"), true, true, None).unwrap();
        let theirs: HashMap<String, Checked> = load_checked(&store).into_iter().map(|(k, mut c)| { c.parser = "other".into(); (format!("{k}|other"), c) }).collect();
        assert_eq!(checked_now(&theirs, &utoc, 200), Some(true), "found outdated by another decoder: still flagged");
        assert_eq!(checked_now(&theirs, &utoc, 300), None, "not after the game updated again");
    }

    #[test]
    fn inconclusive_materials_replace_date_guesses_but_keep_confirmed_risks() {
        let files = v(&[LIVE]);
        let unknown = || Facts { vfx: true, ..facts(&files) };
        assert_eq!(judge_checked("m.pak", unknown(), &game(), Some("Custom shader data")).unwrap().kind, "unknown");
        assert_eq!(judge_checked("m.pak", unknown(), &game(), None), None, "no check, no badge");
        assert_eq!(judge_checked("m.pak", Facts { old_layout: true, ..unknown() }, &game(), Some("Custom shader data")).unwrap().kind, "vfx");
        assert_eq!(judge_checked("m.pak", Facts { mesh: Some("Bone mismatch".into()), ..unknown() }, &game(), Some("Custom shader data")).unwrap().kind, "risky");
        assert_eq!(judge_checked("m.pak", Facts { has_blueprint: true, layout: Some(Some("Class changed".into())), ..unknown() }, &game(), Some("Custom shader data")).unwrap().kind, "risky");
        let dir = tempfile::tempdir().unwrap();
        let utoc = dir.path().join("mod.utoc");
        let store = dir.path().join("checked.json");
        for ext in ["utoc", "ucas", "pak"] { std::fs::write(utoc.with_extension(ext), b"toc").unwrap(); }
        remember_checked(&store, &utoc, None, (200, "stock"), false, false, Some("Unknown".into())).unwrap();
        let saved = load_checked(&store);
        assert_eq!(checked_record(&saved, &utoc, (200, "stock")).unwrap().unknown.as_deref(), Some("Unknown"));
        assert!(!layout_cleared(&saved, &utoc, 200));
        assert!(checked_record(&saved, &utoc, (300, "stock")).is_none());
    }

    #[test]
    fn a_changed_pak_cannot_get_the_previous_copys_clearance() {
        let dir = tempfile::tempdir().unwrap();
        let (store, toc) = (dir.path().join("checked.json"), dir.path().join("mod.utoc"));
        for ext in ["pak", "utoc", "ucas"] { std::fs::write(toc.with_extension(ext), b"before").unwrap(); }
        let input = crate::xtra_vfx_names::xtra_vfx_snapshot(toc.display().to_string()).unwrap();
        let save = || save_finding(&store, &toc, Evidence::Update { snapshot: &input, anims_told: true }, (200, "stock"), false, false, None);
        std::fs::write(toc.with_extension("pak"), b"changed").unwrap();
        assert!(save().is_err());
        assert!(!store.exists());
        let now = crate::xtra_vfx_names::xtra_vfx_snapshot(toc.display().to_string()).unwrap();
        save_finding(&store, &toc, Evidence::Update { snapshot: &now, anims_told: false }, (200, "stock"), false, false, None).unwrap();
        let saved = load_checked(&store);
        assert_eq!(checked_now(&saved, &toc, 200), Some(false));
        std::fs::write(toc.with_extension("pak"), b"after the successful save").unwrap();
        assert_eq!(checked_now(&saved, &toc, 200), None);
    }

    #[test]
    fn nothing_to_update_holds_until_the_mod_or_the_game_changes() {
        let dir = tempfile::tempdir().unwrap();
        let (store, utoc) = (dir.path().join("checked.json"), dir.path().join("Swap_9999999_P.utoc"));
        for ext in ["utoc", "ucas", "pak"] { std::fs::write(utoc.with_extension(ext), b"toc").unwrap(); }
        remember_checked(&store, &utoc, None, (200, "stock"), false, false, None).unwrap();
        remember_checked(&store, &utoc, None, (200, "stock"), false, false, Some("Custom shader data".into())).unwrap();
        let all = load_checked(&store);
        assert!(layout_cleared(&all, &utoc, 200), "an inconclusive scan must retain a successful repair's clearance");
        assert_eq!(checked_now(&all, &utoc, 200), Some(false), "the same file, the same game");
        assert!(checked_record(&all, &utoc, (200, "changed payload")).is_none());
        let mut legacy = all.clone();
        legacy.values_mut().for_each(|c| c.generation.clear());
        assert!(checked_record(&legacy, &utoc, (200, "stock")).is_none(), "a pre-generation clearance needs a new check");
        assert_eq!(checked_now(&all, Path::new(&utoc.to_string_lossy().to_uppercase()), 200), Some(false), "any spelling of the path");
        assert_eq!(checked_now(&all, &utoc, 300), None, "the game updated since");
        let mut other = all.clone();
        other.values_mut().for_each(|c| c.parser = String::new());
        assert!(layout_cleared(&other, &utoc, 200), "a clearance outlives a parser change, a legacy one too");
        other.values_mut().for_each(|c| c.outdated = true);
        assert_eq!(checked_now(&other, &utoc, 200), Some(true), "a finding outlives a parser change too, until this decoder looks");
        remember_checked(&store, &utoc, None, (200, "stock"), true, true, None).unwrap();
        remember_checked(&store, &utoc, None, (200, "stock"), false, false, Some("Unknown".into())).unwrap();
        assert_eq!(checked_now(&load_checked(&store), &utoc, 200), Some(true), "a check found it outdated");
        assert!(checked_record(&load_checked(&store), &utoc, (200, "stock")).unwrap().unknown.is_none(), "uncertainty cannot replace a confirmed fault");
        remember_checked(&store, &utoc, None, (300, "stock"), false, false, Some("New game".into())).unwrap();
        assert_eq!(checked_record(&load_checked(&store), &utoc, (300, "stock")).unwrap().unknown.as_deref(), Some("New game"), "a new game invalidates the previous evidence");
        std::fs::write(&utoc, b"toc v2").unwrap();
        assert_eq!(checked_now(&all, &utoc, 200), None, "the mod changed");
    }

    #[test]
    fn a_material_or_ko_mod_gets_a_badge_only_from_a_check() {
        let mut game = game();
        let mi = "Marvel/Content/Marvel/Characters/1026/1026800/Materials/MI_Body.uasset";
        game.insert(match_key("/Game/Marvel/Characters/1026/1026800/Materials/MI_Body.uasset"), 100);
        assert_eq!(judge("m.pak", &Facts { materials: true, ..facts(&v(&[mi])) }, &game), None, "the game rewrote its material: the materials check decides, not the date");
        let ko = "Marvel/Content/Marvel/UI/Blueprints/Battle/Custom/1026/WBP_Battle_Kill_1026_V3.uasset";
        game.insert(match_key("/Game/Marvel/UI/Blueprints/Battle/Custom/1026/WBP_Battle_Kill_1026_V3.uasset"), 100);
        let ko_files = v(&[ko, &ko.replace(".uasset", ".uexp")]);
        let kp = |layout| Facts { materials: true, has_blueprint: true, layout, ..facts(&ko_files) };
        let older = || Some(Some(crate::xtra_layout::OLDER_GAME.to_string()));
        let suit = v(&["Marvel/Content/Marvel/Characters/1026/1026001/1026001_ChildBP.uasset"]);
        assert_eq!(judge("m.pak", &Facts { has_blueprint: true, layout: older(), ..facts(&suit) }, &game).map(|v| (v.kind, v.off_only)), Some(("risky", true)), "a Blueprint of an older game build: a warning without an update to offer");
        for f in [kp(older()), Facts { cleared: true, ..kp(older()) }, Facts { fixed: true, ..kp(older()) }] {
            assert_eq!(judge("m.pak", &f, &game), None, "a KO prompt keeps its Update button, which that warning would take away");
        }
        assert_eq!(judge("m.pak", &kp(Some(Some("x".into()))), &game).map(|v| (v.kind, v.off_only)), Some(("vfx", false)), "the class check found a change: Needs update, the updater rebuilds it");
        assert_eq!(judge("m.pak", &kp(Some(None)), &game), None, "a current one has no badge");
        assert_eq!(judge("m.pak", &kp(None), &game), None, "not compared yet");
        assert!(crate::xtra_vfx::updatable("UI", &ko_files), "and the updater takes it");
        let other = v(&[ko, "Marvel/Content/Marvel/UI/Blueprints/WBP_Other.uasset"]);
        assert_eq!(judge("m.pak", &Facts { materials: true, has_blueprint: true, layout: Some(Some("x".into())), ..facts(&other) }, &game).map(|v| v.kind), Some("risky"), "another Blueprint too");
    }

    #[test]
    fn a_mesh_is_flagged_only_when_it_has_bones_its_rebuilt_skeleton_lacks() {
        let mesh = "Marvel/Content/Marvel/Characters/1026/1026001/Meshes/SK_1026_1026001.uasset";
        let mut game = game();
        game.insert(match_key(mesh), 10);
        game.insert(match_key("/Game/Marvel/Characters/1026/1026001/Meshes/SK_1026_1026001_Skeleton.uasset"), 100);
        let files = v(&[mesh]);
        assert_eq!(judge("m.pak", &facts(&files), &game), None, "a rebuilt skeleton alone (24 working swaps had one)");
        let found = judge("m.pak", &Facts { mesh: Some("SK_X has 302 bones and the game's skeleton 242".into()), ..facts(&files) }, &game).unwrap();
        assert_eq!((found.kind, found.off_only), ("risky", true), "the Mod Updater turns it off, it cannot rebuild a mesh");
        let mi = "Marvel/Content/Marvel/Characters/1026/1026001/Materials/MI_1026001_Body.uasset";
        game.insert(match_key(mi), 100);
        let both = v(&[mesh, mi]);
        let found = judge("m.pak", &Facts { materials: true, mesh: Some("x".into()), ..facts(&both) }, &game).unwrap();
        assert_eq!((found.kind, found.off_only), ("risky", true), "stale materials too: still turned off, never rebuilt with the mesh kept");
        let found = judge("m.pak", &Facts { materials: true, cleared: true, mesh: Some("x".into()), ..facts(&both) }, &game).unwrap();
        assert_eq!((found.kind, found.off_only), ("risky", true), "a materials check that cleared it never hides its mesh");
    }

    #[test]
    fn a_class_a_game_update_moved_needs_an_update_whatever_kind_the_mod_is() {
        let f = v(&["Marvel/Content/Marvel/UI/WBP_A.uasset"]);
        let g: GameAssets = [(match_key(&f[0]), 1)].into();
        let kind = |m: Facts| judge("m", &m, &g).map(|v| v.kind);
        assert_eq!(kind(Facts { class_marks: (0, 1, 0), ..facts(&f) }), Some("vfx"), "a widget, no animation");
        let differs = Some(Some("The game's class has 1 variable this copy lacks.".to_string()));
        assert_eq!(kind(Facts { class_marks: (0, 1, 0), has_blueprint: true, layout: differs.clone(), ..facts(&f) }), Some("risky"), "pointing it at the class's new place would not make it fit");
        assert_eq!(kind(Facts { class_marks: (1, 0, 0), has_blueprint: true, layout: differs, ..facts(&f) }), Some("risky"), "left without a class too: the classes still differ (main's answer)");
        assert_eq!(kind(Facts { class_marks: (0, 1, 0), has_blueprint: true, layout: Some(None), ..facts(&f) }), Some("vfx"));
        assert_eq!(kind(Facts { class_marks: (0, 1, 0), has_blueprint: true, layout: None, ..facts(&f) }), Some("vfx"), "not compared yet, but no update of it will come: its marks are told now");
        let ko = v(&["Marvel/Content/Marvel/UI/Blueprints/Battle/Custom/1026/WBP_Battle_Kill_1026_V3.uasset"]);
        assert_eq!(kind(Facts { class_marks: (0, 1, 0), has_blueprint: true, layout: None, ..facts(&ko) }), None, "one an update can rebuild waits until its classes are compared");
        let mesh = || Some("bones".to_string());
        assert_eq!(kind(Facts { class_marks: (1, 1, 0), mesh: mesh(), ..facts(&f) }), Some("risky"), "the mesh stays as it is");
        assert!(judge("m", &Facts { class_marks: (0, 1, 0), vfx: true, old_layout: true, ..facts(&f) }, &g).is_some_and(|v| v.stale_niagara > 0), "old effects can crash the game");
        let emote = v(&["Marvel/Content/Marvel/Characters/1026/Animations/A_Montage.uasset"]);
        assert_eq!(judge("m", &Facts { class_marks: (0, 1, 0), mesh: mesh(), ..facts(&emote) }, &g).map(|v| v.kind), Some("vfx"), "an emote as before");
    }

    #[test]
    fn an_animation_blueprint_gets_no_badge_from_a_date() {
        let abp = "Marvel/Content/Marvel/Characters/1026/1026001/Animations/ABP_1026001.uasset";
        let mut game = game();
        game.insert(match_key(abp), u64::MAX); // the game was reinstalled: every container is newer than every mod
        let files = v(&[abp]);
        assert_eq!(judge("m.pak", &Facts { has_blueprint: true, layout: Some(None), ..facts(&files) }, &game), None, "its classes match the game's");
        assert_eq!(judge("m.pak", &Facts { has_blueprint: true, layout: Some(Some("x".into())), ..facts(&files) }, &game).map(|v| v.kind), Some("risky"), "what the class check found");
    }

    #[test]
    fn an_animation_in_an_older_layout_needs_an_update() {
        let files = v(&["Marvel/Content/Marvel/Characters/1026/1026001/Animations/Emotes/Emote_10260012010.uasset", "Marvel/Content/MysterySeat/WP_MysterySeat_MT.uasset"]);
        let mut game = game();
        files.iter().for_each(|f| game.insert(match_key(f), u64::MAX));
        let old = |n| Facts { old_anims: n, ..facts(&files) };
        let shown = hand_out(judge("m.pak", &old(1), &game).unwrap(), false, None).unwrap();
        assert_eq!(shown.verdict.kind, "vfx");
        assert!(shown.verdict.reason.contains("its animation is still"), "{}", shown.verdict.reason);
        let found = judge("m.pak", &old(2), &game).unwrap();
        assert_eq!((found.kind, found.reason.contains("its 2 animations are")), ("vfx", true), "{}", found.reason);
        assert_eq!(judge("m.pak", &old(0), &game), None, "they read whole: whatever the dates say");
        assert_eq!(judge("m.pak", &Facts { fixed: true, ..old(2) }, &game), None, "its update sits beside it");
        // made after the update, but an earlier update left a file without its class, or it names a class the game moved
        let found = judge("m.pak", &Facts { class_marks: (2, 0, 0), ..facts(&files) }, &game).unwrap();
        assert_eq!((found.kind, found.reason.contains("left 2 of its files without a game class")), ("vfx", true), "{}", found.reason);
        let found = judge("m.pak", &Facts { class_marks: (0, 1, 0), ..facts(&files) }, &game).unwrap();
        assert_eq!((found.kind, found.reason.contains("moved a game class that 1 of its files uses")), ("vfx", true), "{}", found.reason);
        assert_eq!(judge("m.pak", &Facts { class_marks: (0, 1, 0), fixed: true, ..facts(&files) }, &game), None, "the kept original beside its update");
        // a class the game no longer has where its own copy names one: May crash with Turn off only, even beside an update,
        // and before a moved class, which an update could not finish while the stale one stays
        let found = judge("m.pak", &Facts { class_marks: (0, 0, 2), fixed: true, ..facts(&files) }, &game).unwrap();
        assert_eq!((found.kind, found.off_only, found.reason.starts_with("Made for an older game version: 2 of its files use")), ("risky", true, true), "{}", found.reason);
        assert_eq!(judge("m.pak", &Facts { class_marks: (0, 1, 1), ..facts(&files) }, &game).unwrap().kind, "risky", "an update would fail on the stale one: May crash first");
    }

    #[test]
    fn stale_files_are_those_the_game_rewrote_after_the_mod() {
        let files = vec![
            "Marvel/Content/Marvel/Characters/1026/1026001/Meshes/SK_1026_1026001.uasset".to_string(),
            "Marvel/Content/Marvel/VFX/NS_ModOnly.uasset".to_string(),
            "Marvel/Content/Marvel/Characters/1026/1026001/Meshes/SK_1026_1026001.uexp".to_string(),
        ];
        assert_eq!(stale_in(&game(), &files, 50), vec![files[0].clone()], "older than the game's copy, packages only");
        assert!(stale_in(&game(), &files, 150).is_empty(), "made after the game's copy");
    }

    /// Manual check on a real game: REPAKXTRA_PAKS=<...\Content\Paks> cargo test real_game -- --ignored --nocapture
    /// (UAssetTool.dll must sit beside the test binary). Prints how long the game's list took and each mod's verdict.
    #[test]
    #[ignore]
    fn real_game() {
        let paks = PathBuf::from(std::env::var("REPAKXTRA_PAKS").expect("REPAKXTRA_PAKS"));
        let t = std::time::Instant::now();
        let game = game_assets(&paks).expect("game assets");
        println!("game packages: {} in {:?}", game.len(), t.elapsed());
        let t = std::time::Instant::now();
        let again = game_assets(&paks).expect("cached");
        println!("second read: {} in {:?}", again.len(), t.elapsed());
        for e in std::fs::read_dir(paks.join("~mods")).unwrap().flatten() {
            let p = e.path();
            if !p.extension().is_some_and(|x| x == "pak" || x == "bak_repak") {
                continue;
            }
            let files = crate::xtra_crash::mod_files(&p);
            let installed = std::fs::metadata(&p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
            let hits = files.iter().filter(|f| is_package(f) && game.contains_key(&match_key(f))).count();
            let newer = files.iter().filter(|f| is_package(f) && game.get(&match_key(f)).is_some_and(|at| *at > installed)).count();
            let pk = files.iter().filter(|f| is_package(f)).count();
            let vfx = p.to_string_lossy().to_lowercase().contains("vfx");
            let v = judge(&p.to_string_lossy(), &Facts { vfx, ..facts(&files) }, &game).map(|v| v.kind).unwrap_or("ok");
            println!("{v:7} {hits:4}/{pk:<4} newer {newer:4} {}", p.file_name().unwrap().to_string_lossy());
        }
    }

    #[test]
    fn paks_is_found_above_the_mods_folder() {
        let p = Path::new(r"C:\Steam\MarvelRivals\MarvelGame\Marvel\Content\Paks\~mods\Sub");
        assert_eq!(paks_dir(p), Some(PathBuf::from(r"C:\Steam\MarvelRivals\MarvelGame\Marvel\Content\Paks")));
        assert_eq!(paks_dir(Path::new(r"D:\MyMods")), None);
    }
}
