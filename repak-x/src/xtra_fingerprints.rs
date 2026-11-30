//! repakxtra: finds mods renamed or moved outside the app (Explorer, another mod manager), the idea of Repak X v2.4.0's
//! mod_db/reconcile.rs without its database. Every full scan records each mod's stamp (size and modified time of its
//! .pak, .utoc and .ucas, which a rename or move keeps) and, off the scan, a hash of its file list, by its key
//! (xtra_dupes::key, folder + name) and per mods folder, in repakxtra-state.json. A key that went and one that came
//! with the same stamp, one each, and the same file list, are one mod: xtra_respace.rs moves its tags, previews, and
//! install records, loadoutStore.ts its loadout memberships, and nexusSource.tsx its source. Two identical copies share
//! a stamp, so they never relink (nor swap). A record no scan finds is kept 7 days, then forgotten (its tags stay).

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// A record no scan finds is kept this long (seconds), so a mod moved while the app was closed is still found
pub const ORPHAN_SECS: u64 = 7 * 24 * 3600;

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
pub struct Print {
    /// Where it is, relative to the mods folder with "/", as on disk
    pub path: String,
    pub stamp: String,
    /// Its file list's hash, filled in off the scan (`fill`); None until then, or after its files changed
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
    /// Since when (Unix seconds) no scan found it
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missing_since: Option<u64>,
    /// The path it had before its last relink and when (Unix seconds): every scan for 7 days reports it, so a mod list
    /// the frontend skipped (a newer one came) cannot lose a loadout's move
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<(String, u64)>,
    /// The keys the app itself took this mod (or its tags) to, until a scan finds it (`tags_moved`)
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub tags_to: std::collections::BTreeSet<String>,
}

/// The records of one mods folder, by key.
pub type Prints = BTreeMap<String, Print>;

/// One mod a scan found: its key, path relative to the mods folder, and stamp.
pub struct Found {
    pub key: String,
    pub path: String,
    pub stamp: String,
}

/// The mod's .utoc or .ucas, also in its off forms (".utoc.bak_repak", install_mod_logic.rs).
fn part(pak: &Path, ext: &str) -> Option<(PathBuf, Metadata)> {
    let on = crate::xtra_bundle::companion(pak, ext);
    let named = |tail: &str| on.with_file_name(format!("{}{tail}", on.file_name().unwrap_or_default().to_string_lossy()));
    [on.clone(), named(".bak_repak"), named(".pak_disabled")].into_iter().find_map(|p| std::fs::metadata(&p).ok().filter(Metadata::is_file).map(|m| (p, m)))
}

/// What the disk says of a mod's files, each asked once: the mod list and the stamp need the same answers.
pub struct Facts {
    pub pak: Option<Metadata>,
    utoc: Option<(PathBuf, Metadata)>,
    ucas: Option<(PathBuf, Metadata)>,
}

impl Facts {
    pub fn of(pak: &Path) -> Facts {
        Facts { pak: std::fs::metadata(pak).ok(), utoc: part(pak, "utoc"), ucas: part(pak, "ucas") }
    }

    /// The .utoc and the .ucas's size, only under the names the game loads (not an off form).
    pub fn utoc(&self) -> Option<PathBuf> {
        self.utoc.as_ref().filter(|(p, _)| p.extension().is_some_and(|x| x == "utoc")).map(|(p, _)| p.clone())
    }
    pub fn ucas_len(&self) -> Option<u64> {
        self.ucas.as_ref().filter(|(p, _)| p.extension().is_some_and(|x| x == "ucas")).map(|(_, m)| m.len())
    }

    /// `len:nanos` of the .pak, .utoc and .ucas, path-free (a rename or move keeps it). Empty when the .pak cannot be read.
    pub fn stamp(&self) -> String {
        let of = |m: &Metadata| Some(format!("{}:{}", m.len(), m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos()));
        let other = |f: &Option<(PathBuf, Metadata)>| f.as_ref().and_then(|(_, m)| of(m)).unwrap_or("-".into());
        self.pak.as_ref().and_then(of).map_or(String::new(), |pak| [pak, other(&self.utoc), other(&self.ucas)].join("|"))
    }
}

pub fn stamp(path: &Path) -> String {
    Facts::of(path).stamp()
}

/// A hash of the mod's file list (IoStore: the .utoc's paths and the .ucas size, else the .pak's paths and sizes), as
/// Repak X's content_id. A relink check, not an integrity check. None when it cannot be read.
pub fn hash(path: &Path) -> Option<String> {
    let _reading = crate::xtra_parse_guard::reading(path, &format!("{:?}", crate::mod_fingerprint(path))).ok()?;
    let mut lines: Vec<String> = if let Some((utoc, _)) = part(path, "utoc") {
        let ucas = part(path, "ucas").map_or(0, |(_, m)| m.len());
        let mut l: Vec<String> = crate::utoc_utils::try_read_utoc(&utoc).ok()?.into_iter().map(|f| f.file_path.to_lowercase()).collect();
        l.push(format!("\0ucas\0{ucas}"));
        l
    } else {
        let listing = uasset_toolkit::list_pak(path.to_str()?, Some(crate::install_mod::AES_KEY_HEX), None).ok()?;
        listing.files.into_iter().map(|e| format!("{}\0{}", e.path.to_lowercase(), e.size)).collect()
    };
    lines.sort();
    Some(format!("{:x}", Sha256::digest(lines.join("\n").as_bytes())))
}

/// The records after a scan that found `found`, and the relinks: (old key, new key, old path). A record found by its
/// key is refreshed (a new stamp drops its hash). A key no record has and a record no scan found pair up when theirs is
/// the only such stamp on both sides and the file lists match (`hash` reads the new file; a record without a hash yet
/// relinks on the stamp alone). The rest are new records, or missing ones (kept `ORPHAN_SECS`). Pure, apart from `hash`.
pub fn reconcile(prints: &Prints, found: &[Found], now: u64, hash: &mut dyn FnMut(&str) -> Option<String>) -> (Prints, Vec<(String, String, String)>) {
    let mut next = Prints::new();
    let mut came = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for f in found {
        if !seen.insert(f.key.as_str()) {
            continue; // one key twice (an on and an off copy side by side): the first is the record
        }
        // a record the last scan found; a gone one's key (a file there again) is settled below
        match prints.get(&f.key).filter(|p| p.missing_since.is_none()) {
            Some(p) => {
                // new files under the key (an update, another mod copied over it): no hash yet, and no rename history
                let same = p.stamp == f.stamp;
                let (hash, from) = if same { (p.hash.clone(), p.from.clone()) } else { (None, None) };
                next.insert(f.key.clone(), Print { path: f.path.clone(), stamp: f.stamp.clone(), hash, from, ..Default::default() });
            }
            None => came.push(f),
        }
    }
    // gone this scan (the last one found them) and gone before (kept 7 days)
    let gone: Vec<(&String, &Print)> = prints.iter().filter(|(k, p)| !next.contains_key(*k) && p.missing_since.is_none()).collect();
    let orphans: Vec<(&String, &Print)> = prints.iter().filter(|(_, p)| p.missing_since.is_some()).collect();
    let count = |stamps: &mut dyn Iterator<Item = &str>| {
        let mut n: HashMap<String, usize> = HashMap::new();
        stamps.for_each(|s| *n.entry(s.to_string()).or_default() += 1);
        n
    };
    let came_n = count(&mut came.iter().map(|f| f.stamp.as_str()));
    let (gone_n, orphan_n) = (count(&mut gone.iter().map(|(_, p)| p.stamp.as_str())), count(&mut orphans.iter().map(|(_, p)| p.stamp.as_str())));
    let mut relinks = Vec::new();
    let mut taken = std::collections::HashSet::new();
    for f in &came {
        let one = |n: &HashMap<String, usize>| n.get(&f.stamp) == Some(&1);
        // (same files: the stamp, and the file list when both can be read)
        let own = prints.get(&f.key).filter(|p| p.missing_since.is_some() && p.stamp == f.stamp);
        let own = own.filter(|p| p.hash.is_none() || hash(&f.path).map_or(true, |h| p.hash.as_deref() == Some(h.as_str())));
        // a gone mod back at its own key with its own files is a restore (a relink leaves no record at its old key, so a
        // gone record sharing a stamp with another mod means there were copies: never guessed between); else the one mod
        // that left this scan with its stamp; else the one mod gone before with it (moved while the app was closed)
        let old = if f.stamp.is_empty() || !one(&came_n) || own.is_some() {
            None
        } else if one(&gone_n) {
            pick(&gone, &f.stamp)
        } else if gone_n.contains_key(&f.stamp) {
            None
        } else if one(&orphan_n) {
            pick(&orphans, &f.stamp)
        } else {
            None
        };
        // shortcut: a record renamed before `fill` hashed it, or a new file whose list cannot be read (an off IoStore
        // form the reader does not take), relinks on its unique stamp alone (nanosecond times); upgrade to refusing it if
        // a wrong relink is ever reported
        let same = old.filter(|(_, p)| p.hash.is_none() || hash(&f.path).map_or(true, |h| p.hash.as_deref() == Some(h.as_str())));
        match (same, own) {
            (Some((k, p)), _) => {
                taken.insert(k.as_str());
                relinks.push(((*k).clone(), f.key.clone(), p.path.clone()));
                next.insert(f.key.clone(), Print { path: f.path.clone(), stamp: f.stamp.clone(), hash: p.hash.clone(), from: Some((p.path.clone(), now)), ..Default::default() });
            }
            (None, Some(p)) => {
                next.insert(f.key.clone(), Print { path: f.path.clone(), missing_since: None, tags_to: Default::default(), ..p.clone() });
            }
            (None, None) => {
                next.insert(f.key.clone(), Print { path: f.path.clone(), stamp: f.stamp.clone(), ..Default::default() });
            }
        }
    }
    for (k, p) in gone.into_iter().chain(orphans) {
        if taken.contains(k.as_str()) || next.contains_key(k) {
            continue; // relinked, or its key holds a file again
        }
        let since = p.missing_since.unwrap_or(now);
        if now.saturating_sub(since) <= ORPHAN_SECS {
            next.insert(k.clone(), Print { missing_since: Some(since), tags_to: Default::default(), ..p.clone() });
        }
    }
    for p in next.values_mut() {
        if p.from.as_ref().is_some_and(|(_, at)| now.saturating_sub(*at) > ORPHAN_SECS) {
            p.from = None;
        }
    }
    (next, relinks)
}

/// The record in `list` with `stamp`.
fn pick<'a>(list: &[(&'a String, &'a Print)], stamp: &str) -> Option<(&'a String, &'a Print)> {
    list.iter().copied().find(|(_, p)| p.stamp == stamp)
}

/// The records' key for a mods folder: its path, lowercase with "/".
fn root_key(root: &Path) -> String {
    root.to_string_lossy().replace('\\', "/").trim_end_matches('/').to_lowercase()
}

/// A record's path (with "/") under `root`, in the OS's separators, so it names the file as the scan does (the crash
/// guard keys files by their path text, xtra_parse_guard.rs).
fn at(root: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(root.to_path_buf(), |p, part| p.join(part))
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// After a full scan of `root` found `paths`: records every mod (the first scan of a build records them all, before any
/// later rename) and returns the mods renamed or moved since, (old path, new path). Nothing when the scan found nothing,
/// the mods folder is gone, or the game path changed since the scan started (no record is orphaned then). The caller
/// holds the mutation gate (xtra_respace::relink). `before`: the records as the walk saw them, so a move the app makes while
/// the files are looked at here is not lost. `stamps`: theirs, in the same order.
pub fn scan(root: &Path, paths: &[PathBuf], stamps: &[String], state: &Arc<Mutex<crate::AppState>>, before: &Prints) -> Vec<(PathBuf, PathBuf)> {
    if paths.is_empty() || !root.is_dir() {
        return Vec::new();
    }
    let rk = root_key(root);
    let mut found: Vec<Found> = paths
        .iter()
        .zip(stamps)
        .map(|(p, stamp)| Found {
            key: crate::xtra_dupes::key(root, p),
            path: p.strip_prefix(root).unwrap_or(p).to_string_lossy().replace('\\', "/"),
            stamp: stamp.clone(),
        })
        .collect();
    // anything but the mods the records have, as they have them: what is decided about a rename goes by the files as they
    // are now, the walk was a moment ago
    if !quiet(before, &found) {
        found.iter_mut().for_each(|f| f.stamp = stamp(&at(root, &f.path)));
    }
    // file lists read without the state locked (only for a possible relink, which is rare)
    let (next, relinks) = reconcile(before, &found, now(), &mut |rel| hash(&at(root, rel)));
    let mut next = next;
    {
        let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
        // a scan beside this one got there first: its answer stands, this one relinks nothing. Hashes `fill` added
        // meanwhile are no such change: they are kept.
        let now_held = s.mod_fingerprints.get(&rk).cloned().unwrap_or_default();
        if s.game_path != root || unhashed(&now_held) != unhashed(before) {
            return Vec::new();
        }
        for (k, p) in next.iter_mut() {
            if p.hash.is_none() {
                p.hash = now_held.get(k).filter(|o| o.stamp == p.stamp && o.path == p.path).and_then(|o| o.hash.clone());
            }
        }
        if next != now_held {
            s.mod_fingerprints.insert(rk, next.clone());
            let _ = crate::save_state(&s);
        }
    }
    // (a test renames its files right after, which the reading thread could hold open)
    if !cfg!(test) && next.values().any(|p| p.hash.is_none() && p.missing_since.is_none()) {
        fill(state.clone());
    }
    relinks.into_iter().map(|(_, new, old)| (at(root, &old), at(root, &next[&new].path))).collect()
}

/// Nothing came, went, or changed since the records, and none of them tells a rename to follow.
fn quiet(prints: &Prints, found: &[Found]) -> bool {
    let mut here = HashMap::new();
    for f in found {
        here.entry(f.key.as_str()).or_insert(f.stamp.as_str()); // one key twice: the first is the record
    }
    let known = |k: &str| prints.get(k).filter(|p| p.missing_since.is_none());
    here.iter().all(|(k, s)| known(k).is_some_and(|p| p.stamp == *s && p.from.is_none())) && prints.iter().all(|(k, p)| p.missing_since.is_some() || here.contains_key(k.as_str()))
}

/// The keys of the mods in the mods folder, as the last scan found them and where the app moved them since.
pub fn here(s: &crate::AppState) -> Vec<String> {
    let found = s.mod_fingerprints.get(&root_key(&s.game_path)).into_iter().flatten().filter(|(_, p)| p.missing_since.is_none());
    found.flat_map(|(k, p)| std::iter::once(k).chain(&p.tags_to)).cloned().collect()
}

/// The app moved a mod (or copied its tags) from `old` to `new` (keys): the tags there are its own. The scan that finds the
/// mod there would take them for a gone mod's otherwise (xtra_respace.rs follow_tags).
/// Not to a key that had tags before (`moves`: old key -> (new key, whether it had none)): those may be another mod's.
pub fn tags_moved(s: &mut crate::AppState, moves: &HashMap<String, (String, bool)>) {
    for (k, p) in s.mod_fingerprints.get_mut(&root_key(&s.game_path)).into_iter().flatten() {
        // the mod a scan found at the old key (never one that was gone already), or one the app moved there since
        let was: Vec<&String> = p.tags_to.iter().chain(Some(k).filter(|_| p.missing_since.is_none())).collect();
        for (new, free) in was.into_iter().filter_map(|old| moves.get(old)).cloned().collect::<Vec<_>>() {
            if free { p.tags_to.insert(new); } else { p.tags_to.remove(&new); }
        }
    }
}

/// Records without their hashes, which `fill` adds at any time.
pub fn unhashed(m: &Prints) -> Prints {
    m.iter().map(|(k, p)| (k.clone(), Print { hash: None, ..p.clone() })).collect()
}

/// The records of `root`, for `unscan`.
pub fn records(root: &Path, state: &Mutex<crate::AppState>) -> Prints {
    state.lock().unwrap_or_else(|e| e.into_inner()).mod_fingerprints.get(&root_key(root)).cloned().unwrap_or_default()
}

/// What a scan found could not be followed (another install was picked right then): `root` has its records from before
/// it again, so the next scan of it finds the same.
pub fn unscan(root: &Path, before: Prints, state: &Mutex<crate::AppState>) {
    let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
    s.mod_fingerprints.insert(root_key(root), before);
    let _ = crate::save_state(&s);
}

/// The keys of the mods the other installs' mods folders this app has used hold now (an install's is in its Paks folder:
/// a folder picked anywhere else, such as Downloads by mistake, is never read). Tags, loadouts,
/// and the rest are kept by key for all of them, so a mod gone from `root` but still in another one was not renamed
/// here: its data never moves away. A folder that is gone or was left behind (the game moved or was uninstalled) holds
/// none, one on a drive that is not there (unplugged) what its last scan found, and one inside `root` or around it is the
/// same folder. Kept in the state for the changes in between (`is_away`). Reads other folders: never with the state locked.
pub fn elsewhere(root: &Path, state: &Mutex<crate::AppState>) -> HashSet<String> {
    let here = root_key(root);
    let others: Vec<(PathBuf, Vec<String>)> = {
        let s = state.lock().unwrap_or_else(|e| e.into_inner());
        let kept = |p: &Prints| p.iter().filter(|(_, p)| p.missing_since.is_none()).map(|(k, _)| k.clone()).collect();
        s.mod_fingerprints.iter().filter(|(r, _)| **r != here).map(|(r, p)| (PathBuf::from(r), kept(p))).collect()
    };
    let real = root.canonicalize().ok();
    let mut away = HashSet::new();
    for (other, kept) in others {
        match there(&other) {
            There::Unplugged => away.extend(kept),
            There::Gone => {}
            There::Yes => {
                let other_real = other.canonicalize().ok();
                if !matches!((&real, &other_real), (Some(a), Some(b)) if a.starts_with(b) || b.starts_with(a)) {
                    let mut unread = false;
                    away.extend(crate::xtra_dupes::mod_files(&other, &mut unread, true).iter().map(|p| crate::xtra_dupes::key(&other, p)));
                    if unread {
                        away.extend(kept); // a folder it could not read hides mods
                    }
                }
            }
        }
    }
    let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
    if s.game_path == root {
        s.away = Some((here, away.clone()));
    }
    away
}

/// Another install has the mod with this key (as the last scan of this folder found it).
pub fn is_away(s: &crate::AppState, key: &str) -> bool {
    s.away.as_ref().is_some_and(|(root, keys)| *root == root_key(&s.game_path) && keys.contains(key))
}

/// `name_away` as the last scan of this folder found it.
pub fn is_name_away(s: &crate::AppState, name: &str) -> bool {
    s.away.as_ref().is_some_and(|(root, keys)| *root == root_key(&s.game_path) && name_away(keys, name))
}

/// Another install has a mod with this name (a preview key or an old tag name, "!" and case aside), in any folder.
pub fn name_away(away: &HashSet<String>, name: &str) -> bool {
    let name = name.trim_start_matches('!').to_lowercase();
    away.iter().any(|k| k.rsplit('|').next() == Some(name.as_str()))
}

fn in_paks(root: &Path) -> Option<&Path> {
    root.parent().filter(|p| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("Paks")))
}

/// The mods folder is switched away from `old`: it counts as another install's from now on, also before its first scan.
pub fn leaving(s: &mut crate::AppState, old: &Path) {
    if in_paks(old).is_some() && old.is_dir() {
        s.mod_fingerprints.entry(root_key(old)).or_default();
    }
}

enum There {
    Yes,
    Gone,
    Unplugged,
}

/// Whether a mods folder is an install's: there, in a Paks folder with the game's paks in it (an uninstall leaves ~mods
/// behind). Only a drive that answers can say a folder is gone, and one that does not (a network drive) is
/// asked again after 5 minutes, since each ask can wait for a timeout.
fn there(root: &Path) -> There {
    let Some(paks) = in_paks(root) else { return There::Gone };
    static SILENT: Mutex<Option<HashMap<PathBuf, std::time::Instant>>> = Mutex::new(None);
    let drive = root.ancestors().last().unwrap_or(root).to_path_buf();
    let silent = |d: &PathBuf| SILENT.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Default::default).get(d).is_some_and(|t| t.elapsed().as_secs() < 300);
    if silent(&drive) {
        return There::Unplugged;
    }
    if !root.is_dir() {
        if drive.exists() {
            return There::Gone;
        }
        SILENT.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Default::default).insert(drive, std::time::Instant::now());
        return There::Unplugged;
    }
    let game = std::fs::read_dir(paks).map(|rd| rd.flatten().any(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("pak"))));
    if game.unwrap_or(true) { There::Yes } else { There::Gone }
}

/// `elsewhere` as the last scan found it, and the mods folder that scan was of (loadoutIdentity.ts modsRoot's spelling), for
/// the loadouts (loadoutStore.ts syncLoadoutKeys). None before the first one.
#[tauri::command]
pub async fn xtra_other_install_keys(state: tauri::State<'_, Arc<Mutex<crate::AppState>>>) -> Result<Option<(String, HashSet<String>)>, String> {
    Ok(state.lock().unwrap_or_else(|e| e.into_inner()).away.clone())
}

/// The path each mod at `paths` had before a relink in the last 7 days, by index (for the scan's mod list).
pub fn relinked_from(root: &Path, paths: &[PathBuf], state: &Mutex<crate::AppState>) -> Vec<Option<PathBuf>> {
    let s = state.lock().unwrap_or_else(|e| e.into_inner());
    let prints = s.mod_fingerprints.get(&root_key(root));
    paths
        .iter()
        .map(|p| prints?.get(&crate::xtra_dupes::key(root, p))?.from.as_ref().map(|(old, _)| at(root, old)))
        .collect()
}

static FILLING: AtomicBool = AtomicBool::new(false);
/// (path, stamp) of files `fill` could not hash this launch: never tried again until they change
static UNREADABLE: Mutex<Option<std::collections::HashSet<(String, String)>>> = Mutex::new(None);

/// Lets the next `fill` start when this one ends, also when it panics.
struct Filling;
impl Drop for Filling {
    fn drop(&mut self) {
        FILLING.store(false, Ordering::SeqCst);
    }
}

/// Hashes the file lists of the records that have none, one mod at a time, off the scan. One at once. Never while the game
/// runs or another reader of mods is at work (xtra_vfx::background_free): it waits for them, then looks again at what the
/// mods folder in use has left.
fn fill(state: Arc<Mutex<crate::AppState>>) {
    if FILLING.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(move || {
        let _filling = Filling;
        let free = crate::xtra_vfx::background_free;
        while !free() || !fill_while(&state, &free) {
            std::thread::sleep(std::time::Duration::from_secs(30));
        }
    });
}

/// `fill`'s work while `free` says so, asked before each mod. False when it stopped with mods left.
fn fill_while(state: &Mutex<crate::AppState>, free: &dyn Fn() -> bool) -> bool {
    let tried = |p: &Print| UNREADABLE.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Default::default).contains(&(p.path.clone(), p.stamp.clone()));
    let (root, rk, todo): (PathBuf, String, Vec<(String, Print)>) = {
        let s = state.lock().unwrap_or_else(|e| e.into_inner());
        let (root, rk) = (s.game_path.clone(), root_key(&s.game_path));
        let left = s.mod_fingerprints.get(&rk).map(|m| m.iter().filter(|(_, p)| p.hash.is_none() && p.missing_since.is_none() && !tried(p)).map(|(k, p)| (k.clone(), p.clone())).collect());
        (root, rk, left.unwrap_or_default())
    };
    let (mut done, mut all) = (0, true);
    for (k, p) in todo {
        if !free() {
            all = false;
            break;
        }
        let file = at(&root, &p.path);
        let Some(h) = hash(&file).filter(|_| stamp(&file) == p.stamp) else {
            UNREADABLE.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Default::default).insert((p.path.clone(), p.stamp.clone()));
            continue;
        };
        let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
        // only while the record still describes that file
        if let Some(r) = s.mod_fingerprints.get_mut(&rk).and_then(|m| m.get_mut(&k)).filter(|r| r.stamp == p.stamp && r.path == p.path) {
            r.hash = Some(h);
            done += 1;
            if done % 50 == 0 {
                let _ = crate::save_state(&s);
            }
        }
    }
    if done > 0 {
        let s = state.lock().unwrap_or_else(|e| e.into_inner());
        let _ = crate::save_state(&s);
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(key: &str, stamp: &str) -> Found {
        Found { key: key.into(), path: format!("{key}.pak"), stamp: stamp.into() }
    }
    fn p(key: &str, stamp: &str, hash: Option<&str>) -> (String, Print) {
        (key.into(), Print { path: format!("{key}.pak"), stamp: stamp.into(), hash: hash.map(Into::into), ..Default::default() })
    }
    fn prints(v: &[(String, Print)]) -> Prints {
        v.iter().cloned().collect()
    }
    fn no_read(_: &str) -> Option<String> {
        panic!("a file list read with nothing to relink")
    }

    #[test]
    fn the_first_scan_records_every_mod_and_an_unchanged_one_changes_nothing() {
        let (next, r) = reconcile(&Prints::new(), &[f("|a", "1"), f("x|b", "2")], 0, &mut no_read);
        assert!(r.is_empty() && next.len() == 2 && next.values().all(|p| p.hash.is_none() && p.missing_since.is_none()));
        let before = prints(&[p("|a", "1", Some("h"))]);
        assert_eq!(reconcile(&before, &[f("|a", "1")], 0, &mut no_read).0, before);
    }

    #[test]
    fn a_unique_match_with_the_same_file_list_relinks() {
        let before = prints(&[p("|old", "s", Some("h")), p("|kept", "k", None)]);
        let (next, r) = reconcile(&before, &[f("x|new", "s"), f("|kept", "k")], 5, &mut |rel| (rel == "x|new.pak").then(|| "h".into()));
        assert_eq!(r, [("|old".to_string(), "x|new".to_string(), "|old.pak".to_string())]);
        assert!(!next.contains_key("|old") && next["x|new"].hash.as_deref() == Some("h") && next["x|new"].from == Some(("|old.pak".into(), 5)));
    }

    #[test]
    fn a_file_renamed_onto_a_gone_mods_name_still_relinks() {
        let mut dead = p("|hat", "d", Some("x"));
        dead.1.missing_since = Some(0);
        let before = prints(&[p("|skin", "s", Some("h")), dead]);
        let (next, r) = reconcile(&before, &[f("|hat", "s")], 10, &mut |_| Some("h".into()));
        assert_eq!(r, [("|skin".to_string(), "|hat".to_string(), "|skin.pak".to_string())]);
        assert_eq!(next["|hat"].stamp, "s");
        assert_eq!(next["|hat"].missing_since, None);
        // the gone mod itself back (same files): found at its key
        let mut back = p("|hat", "d", Some("x"));
        back.1.missing_since = Some(0);
        assert!(reconcile(&prints(&[back]), &[f("|hat", "d")], 10, &mut |_| Some("x".into())).1.is_empty());
    }

    #[test]
    fn renamed_back_and_forth_within_the_7_days_each_rename_relinks() {
        let h = &mut |_: &str| Some("h".to_string());
        let one = prints(&[p("|a", "s", Some("h"))]);
        let (two, r) = reconcile(&one, &[f("|b", "s")], 10, h);
        assert_eq!(r[0].0, "|a");
        assert!(!two.contains_key("|a"), "a relink leaves no record behind");
        let (three, r) = reconcile(&two, &[f("|a", "s")], 20, h);
        assert_eq!(r[0].0, "|b");
        let (_, r) = reconcile(&three, &[f("|b", "s")], 30, h);
        assert_eq!(r[0].0, "|a");
    }

    #[test]
    fn an_identical_copy_back_at_its_key_while_the_other_goes_is_a_restore() {
        // copies A and B: A gone earlier, now A is back and B is gone in one scan: no guess between them
        let mut a = p("|a", "s", Some("h"));
        a.1.missing_since = Some(0);
        let (next, r) = reconcile(&prints(&[a, p("|b", "s", Some("h"))]), &[f("|a", "s")], 10, &mut |_| Some("h".into()));
        assert!(r.is_empty() && next["|a"].missing_since.is_none() && next["|b"].missing_since == Some(10));
    }

    #[test]
    fn another_file_list_at_a_gone_mods_key_is_not_its_restore() {
        // A renamed onto deleted B's name, same sizes and times, other files: A's rename, not B back
        let mut b = p("|b", "s", Some("hb"));
        b.1.missing_since = Some(0);
        let (_, r) = reconcile(&prints(&[p("|a", "s", Some("ha")), b]), &[f("|b", "s")], 10, &mut |_| Some("ha".into()));
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].0, "|a");
    }

    #[test]
    fn identical_copies_restored_at_their_own_keys_are_found_there() {
        let gone = |k: &str| {
            let mut x = p(k, "s", Some("h"));
            x.1.missing_since = Some(0);
            x
        };
        let (next, r) = reconcile(&prints(&[gone("a|skin"), gone("b|skin")]), &[f("a|skin", "s"), f("b|skin", "s")], 10, &mut |_| Some("h".into()));
        assert!(r.is_empty() && next.values().all(|p| p.missing_since.is_none() && p.hash.is_some()));
    }

    #[test]
    fn a_new_file_whose_list_cannot_be_read_relinks_on_its_stamp() {
        let before = prints(&[p("|old", "s", Some("h"))]);
        assert_eq!(reconcile(&before, &[f("|new", "s")], 0, &mut |_| None).1.len(), 1);
    }

    #[test]
    fn another_file_list_or_a_changed_stamp_is_another_mod() {
        let before = prints(&[p("|old", "s", Some("h"))]);
        let (next, r) = reconcile(&before, &[f("|new", "s")], 0, &mut |_| Some("other".into()));
        assert!(r.is_empty() && next["|old"].missing_since == Some(0) && next["|new"].hash.is_none());
        assert!(reconcile(&before, &[f("|new", "t")], 0, &mut no_read).1.is_empty());
    }

    #[test]
    fn identical_copies_never_relink_or_swap() {
        // two copies (one stamp) renamed at once
        let before = prints(&[p("a|skin", "s", Some("h")), p("b|skin", "s", Some("h"))]);
        let (next, r) = reconcile(&before, &[f("a|skin2", "s"), f("b|skin2", "s")], 0, &mut |_| Some("h".into()));
        assert!(r.is_empty() && next["a|skin"].missing_since.is_some() && next["b|skin"].missing_since.is_some());
        // one renamed, and a copy of it made: two new keys for one record
        let one = prints(&[p("|skin", "s", Some("h"))]);
        assert!(reconcile(&one, &[f("|skin2", "s"), f("|skin3", "s")], 0, &mut |_| Some("h".into())).1.is_empty());
        // one of two copies renamed: the other is still found by its key, so this one is unique
        let (_, r) = reconcile(&before, &[f("a|skin2", "s"), f("b|skin", "s")], 0, &mut |_| Some("h".into()));
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].0, "a|skin");
    }

    #[test]
    fn a_missing_record_is_kept_7_days_and_found_again() {
        let before = prints(&[p("|gone", "s", None)]);
        let (kept, _) = reconcile(&before, &[f("|other", "o")], 100, &mut no_read);
        assert_eq!(kept["|gone"].missing_since, Some(100));
        let (still, _) = reconcile(&kept, &[f("|other", "o")], 100 + ORPHAN_SECS, &mut no_read);
        assert_eq!(still["|gone"].missing_since, Some(100), "the first day it went missing counts");
        assert!(!reconcile(&still, &[f("|other", "o")], 101 + ORPHAN_SECS, &mut no_read).0.contains_key("|gone"));
        // back at its key: found, no longer missing
        assert_eq!(reconcile(&kept, &[f("|gone", "s")], 200, &mut no_read).0["|gone"].missing_since, None);
        // moved while the app was closed, days later: still relinks
        assert_eq!(reconcile(&kept, &[f("x|gone", "s")], 100 + 3 * 86400, &mut no_read).1.len(), 1);
    }

    #[test]
    fn a_new_stamp_drops_the_hash_and_the_rename_history_and_an_unreadable_stamp_never_matches() {
        let mut a = p("|a", "s", Some("h"));
        a.1.from = Some(("|old.pak".into(), 0));
        let before = prints(&[a, p("|gone", "", Some("h"))]);
        let (next, r) = reconcile(&before, &[f("|a", "t"), f("|new", "")], 0, &mut no_read);
        assert!(r.is_empty() && next["|a"].hash.is_none() && next["|a"].from.is_none());
    }

    #[test]
    fn an_off_iostore_mod_stamps_and_finds_its_off_companions() {
        let dir = tempfile::tempdir().unwrap();
        let pak = dir.path().join("Skin_9999999_P.bak_repak");
        for f in ["Skin_9999999_P.bak_repak", "Skin_9999999_P.utoc.bak_repak", "Skin_9999999_P.ucas.bak_repak"] {
            std::fs::write(dir.path().join(f), b"x").unwrap();
        }
        assert_eq!(part(&pak, "utoc").unwrap().0, dir.path().join("Skin_9999999_P.utoc.bak_repak"));
        let facts = Facts::of(&pak);
        assert!(facts.utoc().is_none() && facts.ucas_len().is_none(), "the mod list never shows an off form");
        assert!(!stamp(&pak).contains('-'), "every part stamped: {}", stamp(&pak));
        assert_eq!(stamp(&dir.path().join("Gone.pak")), "");
        std::fs::write(dir.path().join("Skin_9999999_P.utoc"), b"x").unwrap();
        std::fs::write(dir.path().join("Skin_9999999_P.ucas"), b"four").unwrap();
        let facts = Facts::of(&pak);
        assert_eq!((facts.utoc(), facts.ucas_len()), (Some(dir.path().join("Skin_9999999_P.utoc")), Some(4)));
    }

    #[test]
    fn the_file_lists_wait_for_the_game_and_go_on_after_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Paks").join("~mods");
        std::fs::create_dir_all(&root).unwrap();
        // not real mods: each is tried once and noted as unreadable, which says it was read
        let state = Mutex::new(crate::AppState { game_path: root.clone(), ..Default::default() });
        let mut all = Prints::new();
        for n in ["A", "B", "C"] {
            let f = root.join(format!("{n}-{}.pak", dir.path().file_name().unwrap().to_string_lossy()));
            std::fs::write(&f, n).unwrap();
            let (key, path) = (crate::xtra_dupes::key(&root, &f), f.file_name().unwrap().to_string_lossy().to_string());
            all.insert(key, Print { path, stamp: stamp(&f), ..Default::default() });
        }
        let read = || all.values().filter(|p| UNREADABLE.lock().unwrap().get_or_insert_with(Default::default).contains(&(p.path.clone(), p.stamp.clone()))).count();
        state.lock().unwrap().mod_fingerprints.insert(root_key(&root), all.clone());
        assert!(!fill_while(&state, &|| false) && read() == 0, "the game runs: nothing is read");
        let asked = std::cell::Cell::new(0);
        let starts = || { asked.set(asked.get() + 1); asked.get() < 2 };
        assert!(!fill_while(&state, &starts) && read() == 1, "it starts while the second mod is next");
        assert!(fill_while(&state, &|| true) && read() == 3, "and it closes");
        assert!(fill_while(&state, &|| panic!("nothing is left to ask for")));
        // another mods folder was picked while it waited: that one's are left
        state.lock().unwrap().mod_fingerprints.get_mut(&root_key(&root)).unwrap().values_mut().for_each(|p| p.stamp.push('x'));
        state.lock().unwrap().game_path = dir.path().to_path_buf();
        assert!(fill_while(&state, &|| panic!("this folder is not the one in use")));
    }

    #[test]
    fn another_install_counts_while_it_is_there() {
        let dir = tempfile::tempdir().unwrap();
        let (paks, here) = (dir.path().join("Game").join("Paks"), dir.path().join("Here").join("Paks").join("~mods"));
        let mods = paks.join("~mods");
        std::fs::create_dir_all(mods.join("Sub")).unwrap();
        std::fs::create_dir_all(&here).unwrap();
        std::fs::write(mods.join("A_9999999_P.bak_repak"), b"x").unwrap();
        std::fs::write(mods.join("Sub").join("!B.pak"), b"x").unwrap();
        std::fs::write(mods.join("Sub").join("B.ucas"), b"x").unwrap();
        let state = Mutex::new(crate::AppState { game_path: here.clone(), ..Default::default() });
        let held = || {
            let mut v: Vec<String> = elsewhere(&here, &state).into_iter().collect();
            v.sort();
            v
        };
        // switched from it: known before its first scan, but an uninstall only left its mods folder behind
        leaving(&mut state.lock().unwrap(), &mods);
        leaving(&mut state.lock().unwrap(), &PathBuf::new());
        assert_eq!(state.lock().unwrap().mod_fingerprints.len(), 1);
        assert!(held().is_empty());
        std::fs::write(paks.join("pakchunk0.pak"), b"x").unwrap();
        std::fs::write(mods.join("Fps_9999999_P.PAK.off"), b"x").unwrap();
        std::fs::write(mods.join("Fps_9999999_P.utoc.off"), b"x").unwrap();
        assert_eq!(held(), ["sub|b", "|a", "|fps"], "what it holds now, on or off, whatever its records say");
        assert!(mods.join("Fps_9999999_P.pak.off").is_file(), "nothing there is renamed");
        std::fs::remove_file(mods.join("Fps_9999999_P.pak.off")).unwrap();
        {
            let s = state.lock().unwrap();
            assert!(is_away(&s, "sub|b") && !is_away(&s, "|b"));
        }
        assert!(name_away(&elsewhere(&here, &state), "!B") && !name_away(&elsewhere(&here, &state), "C"));
        std::fs::remove_file(mods.join("A_9999999_P.bak_repak")).unwrap();
        std::fs::remove_dir_all(mods.join("Sub")).unwrap();
        state.lock().unwrap().mod_fingerprints.insert(root_key(&mods), prints(&[p("|a", "s", None)]));
        assert!(held().is_empty(), "emptied: its old records hold nothing");
        // the same folder another way, and one around or inside this one, are no other install
        std::fs::write(here.join("Mine_9999999_P.pak"), b"x").unwrap();
        std::fs::write(here.parent().unwrap().join("pakchunk0.pak"), b"x").unwrap();
        for same in [here.join("Paks").join("Sub"), PathBuf::from(format!(r"{}\.\~mods", here.parent().unwrap().display()))] {
            std::fs::create_dir_all(&same).unwrap();
            leaving(&mut state.lock().unwrap(), &same);
        }
        // nor is a folder that is in no Paks folder (Downloads, picked by mistake), recorded or not
        let downloads = dir.path().join("Downloads");
        std::fs::create_dir_all(&downloads).unwrap();
        std::fs::write(downloads.join("Loose.pak"), b"x").unwrap();
        leaving(&mut state.lock().unwrap(), &downloads);
        state.lock().unwrap().mod_fingerprints.insert(root_key(&downloads), prints(&[p("|loose", "s", None)]));
        let link = dir.path().join("Link");
        let made = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(&link).arg(dir.path().join("Here")).output().unwrap();
        assert!(made.status.success());
        leaving(&mut state.lock().unwrap(), &link.join("Paks").join("~mods"));
        assert!(held().is_empty());
        // its drive is not there to ask: what the last scan found, not what it had lost by then
        if let Some(drive) = ('A'..='Z').map(|d| PathBuf::from(format!(r"{d}:\"))).find(|d| !d.exists()) {
            let mut gone = p("|gone", "g", None);
            gone.1.missing_since = Some(1);
            state.lock().unwrap().mod_fingerprints.insert(root_key(&drive.join("Game").join("Paks").join("~mods")), prints(&[p("|far", "s", None), gone]));
            assert_eq!(held(), ["|far"]);
        }
        // and a folder no longer in use answers for nothing
        state.lock().unwrap().game_path = mods;
        assert!(!is_away(&state.lock().unwrap(), "|far"));
    }

    #[test]
    fn a_folder_that_cannot_be_read_keeps_what_its_records_hold() {
        let dir = tempfile::tempdir().unwrap();
        let mods = dir.path().join("Paks").join("~mods");
        let shut = mods.join("Shut");
        std::fs::create_dir_all(&shut).unwrap();
        std::fs::write(dir.path().join("Paks").join("pakchunk0.pak"), b"x").unwrap();
        let here = dir.path().join("here");
        let state = Mutex::new(crate::AppState { game_path: here.clone(), ..Default::default() });
        state.lock().unwrap().mod_fingerprints.insert(root_key(&mods), prints(&[p("shut|cap", "s", None)]));
        assert!(elsewhere(&here, &state).is_empty(), "readable and empty");
        let acl = |args: &[&str]| assert!(std::process::Command::new("icacls").arg(&shut).args(args).output().unwrap().status.success());
        let me = std::env::var("USERNAME").unwrap();
        acl(&["/deny", &format!("{me}:(RD)")]);
        let away = elsewhere(&here, &state);
        acl(&["/remove:d", &me]);
        assert!(away.contains("shut|cap"));
    }

    #[test]
    fn a_file_replaced_since_the_walk_takes_no_other_mods_place() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("A_9999999_P.pak"), dir.path().join("B_9999999_P.pak"));
        std::fs::write(&a, b"mod").unwrap();
        let state = Arc::new(Mutex::new(crate::AppState { game_path: dir.path().to_path_buf(), ..Default::default() }));
        let go = |p: &Path, walked: &str| scan(dir.path(), &[p.to_path_buf()], &[walked.to_string()], &state, &records(dir.path(), &state));
        assert!(go(&a, &stamp(&a)).is_empty());
        std::fs::rename(&a, &b).unwrap();
        let walked = stamp(&b);
        std::fs::write(&b, b"another mod").unwrap();
        assert!(go(&b, &walked).is_empty() && records(dir.path(), &state)["|a"].missing_since.is_some(), "it is another mod");
        // renamed once more, into a folder the walk had still to come to: one file, seen twice
        let (dir, state) = (tempfile::tempdir().unwrap(), Arc::new(Mutex::new(crate::AppState::default())));
        state.lock().unwrap().game_path = dir.path().to_path_buf();
        let p = |n: &str| dir.path().join(format!("{n}_9999999_P.pak"));
        let go = |names: &[&str], walked: &str| scan(dir.path(), &names.iter().map(|n| p(n)).collect::<Vec<_>>(), &vec![walked.to_string(); names.len()], &state, &records(dir.path(), &state));
        std::fs::write(p("A"), b"mod").unwrap();
        let walked = stamp(&p("A"));
        go(&["A"], &walked);
        std::fs::rename(p("A"), p("C")).unwrap();
        assert_eq!(go(&["B", "C"], &walked), [(p("A"), p("C"))]);
        // a rename already told (its replay moves what had to wait), and the file under it replaced
        std::fs::write(p("C"), b"another mod").unwrap();
        go(&["C"], &walked);
        assert!(relinked_from(dir.path(), &[p("C")], &state)[0].is_none());
    }

    #[test]
    fn a_quiet_scan_is_one_in_which_nothing_came_went_or_changed() {
        let before = prints(&[p("|a", "1", Some("h")), p("|b", "2", None)]);
        assert!(quiet(&before, &[f("|a", "1"), f("|b", "2"), f("|a", "other copy")]));
        for found in [vec![f("|a", "1")], vec![f("|a", "1"), f("|b", "3")], vec![f("|a", "1"), f("|b", "2"), f("|c", "4")]] {
            assert!(!quiet(&before, &found));
        }
        let mut gone = before.clone();
        gone.get_mut("|b").unwrap().missing_since = Some(1);
        assert!(quiet(&gone, &[f("|a", "1")]) && !quiet(&gone, &[f("|a", "1"), f("|b", "2")]), "a gone one that came back");
        let mut moved = before.clone();
        moved.get_mut("|a").unwrap().from = Some(("|old.pak".into(), 1));
        assert!(!quiet(&moved, &[f("|a", "1"), f("|b", "2")]), "a rename to follow");
    }

    #[test]
    fn an_empty_scan_a_missing_mods_folder_or_another_game_path_orphans_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let state = Arc::new(Mutex::new(crate::AppState { game_path: dir.path().to_path_buf(), ..Default::default() }));
        let rk = root_key(dir.path());
        state.lock().unwrap().mod_fingerprints.insert(rk.clone(), prints(&[p("|a", "s", Some("h"))]));
        let kept = |s: &Arc<Mutex<crate::AppState>>| s.lock().unwrap().mod_fingerprints[&rk]["|a"].missing_since.is_none();
        assert!(scan(dir.path(), &[], &[], &state, &records(dir.path(), &state)).is_empty() && kept(&state));
        let gone = dir.path().join("missing");
        assert!(scan(&gone, &[gone.join("b.pak")], &["s".to_string()], &state, &records(&gone, &state)).is_empty());
        state.lock().unwrap().game_path = dir.path().join("elsewhere");
        let other = dir.path().join("b.pak");
        std::fs::write(&other, b"x").unwrap();
        assert!(scan(dir.path(), &[other.clone()], &[stamp(&other)], &state, &records(dir.path(), &state)).is_empty() && kept(&state));
    }
}
