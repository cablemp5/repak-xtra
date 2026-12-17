//! repakxtra: generated mod previews come from the preview kit's generator, one image per mod in the app data folder; this module serves and runs them

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Listener, State};

/// one owner at a time in the kit's folders, so an install never replaces files a render or check is using
/// The reservation lasts until it is dropped, on every path, panics included
static OWNER: Mutex<Option<&'static str>> = Mutex::new(None);

/// The reservation: whoever holds it owns the kit's folders until it is dropped (on every path, panics included).
pub struct Hold(());
static UPDATE_INTERRUPTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static UPDATE_CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

static KIT_IDLE: std::sync::Condvar = std::sync::Condvar::new();

pub(crate) fn interrupt_texture_check() -> bool {
    let owner = OWNER.lock().unwrap_or_else(|e| e.into_inner());
    if *owner == Some("texcheck") {
        crate::xtra_vfx::note_stopped();
        UPDATE_INTERRUPTED.store(true, std::sync::atomic::Ordering::Release);
        signal_texture_stop();
        // Startup may clear the signal. The updater begins only once the kit releases its reservation.
        let (owner, _) = KIT_IDLE.wait_timeout_while(owner, std::time::Duration::from_secs(180), |o| *o == Some("texcheck"))
            .unwrap_or_else(|e| e.into_inner());
        return *owner != Some("texcheck");
    }
    true
}

/// Pause or Cancel of the checks: a texture check ends after its current mod (its run does not wait for it). Never waits.
pub(crate) fn pause_texture_check() {
    // held over both: a preview run that takes the kit meanwhile is never the one told to stop
    let owner = OWNER.lock().unwrap_or_else(|e| e.into_inner());
    if *owner == Some("texcheck") {
        UPDATE_INTERRUPTED.store(true, std::sync::atomic::Ordering::Release);
        signal_texture_stop();
    }
}

// The generator removes a stale cancel file at startup. Reassert this run's request on its output.
pub(crate) fn signal_texture_stop() {
    if UPDATE_INTERRUPTED.load(std::sync::atomic::Ordering::Acquire)
        && std::fs::File::create_new(previews_dir().join("cancel")).is_ok() {
        UPDATE_CANCEL.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        let mut owner = OWNER.lock().unwrap_or_else(|e| e.into_inner());
        UPDATE_INTERRUPTED.store(false, std::sync::atomic::Ordering::Release);
        if UPDATE_CANCEL.swap(false, std::sync::atomic::Ordering::Relaxed) {
            let _ = std::fs::remove_file(previews_dir().join("cancel"));
        }
        *owner = None;
        KIT_IDLE.notify_all();
    }
}

/// Sleeps up to `max`, waking the moment the reservation is let go, so a waiting click starts without a poll's delay.
pub(crate) fn wait_freed(max: std::time::Duration) {
    let owner = OWNER.lock().unwrap_or_else(|e| e.into_inner());
    let _ = KIT_IDLE.wait_timeout_while(owner, max, |o| o.is_some());
}

/// Tests that take the one reservation run one at a time.
#[cfg(test)]
pub(crate) static OWNER_TEST: Mutex<()> = Mutex::new(());

/// Reserves the kit's folders for `who` ("previews", "kit" or "doctor"); Err names who has them.
pub fn reserve(who: &'static str) -> Result<Hold, &'static str> {
    let mut owner = OWNER.lock().unwrap_or_else(|e| e.into_inner());
    match *owner {
        Some(other) => Err(other),
        None => {
            *owner = Some(who);
            Ok(Hold(()))
        }
    }
}

/// Why the kit's folders are busy, for whoever asked.
pub fn busy_text(who: &str) -> String {
    match who {
        "previews" => "Previews are generating. Stop them or wait, then try again.",
        "kit" => "The preview kit is installing or being removed. Wait for it to finish.",
        "cleanup" => "Settings > Storage is deleting previews or the preview kit. Try again when it is done.", // repakxtra
        "texcheck" => "The preview kit is checking textures. Try again in a moment.", // repakxtra
        "viewer" | "prepare" => "The 3D model is being prepared. Try again in a moment.", // repakxtra
        "rename" => "Another mod is updating its previews. Try again in a moment.", // repakxtra
        "redraw" => "A saved preview is being redrawn in the current look. Try again in a moment.",
        _ => "This PC is being checked for previews. Try again in a moment.",
    }
    .into()
}

pub(crate) fn previews_dir() -> PathBuf {
    crate::app_dir().join("previews")
}

/// Blender and its doctor always use the optional kit. Development builds can use its reader too.
pub(crate) fn generator(blender: bool) -> Option<PathBuf> {
    if !blender {
        if let Some(dir) = std::env::current_exe().ok().and_then(|exe| exe.parent().map(|p| p.join("data/preview-reader"))) {
            if crate::xtra_kit::installed(&dir).is_some() {
                return Some(dir);
            }
        }
    }
    crate::xtra_kit::installed_kit()
}

pub(crate) fn reader_version() -> Option<u32> {
    crate::xtra_kit::installed(&generator(false)?)?.parse().ok()
}


/// Whether previews can be generated here; without it the app hides its Generate buttons and keeps showing previews it has.
#[tauri::command(async)]
pub fn previews_available() -> bool {
    generator(false).is_some()
}

/// A mod key is a bare file stem from the frontend: never let it leave the previews folder.
pub(crate) fn valid_key(key: &str) -> bool {
    !key.is_empty() && !key.contains(['/', '\\', ':']) && !key.contains("..")
}

/// must match the frontend's nameKey and the kit's mod_key: the name without on or off extension, _disabled, or priority suffixes; a leading ! stays
pub(crate) fn mod_key(path: &Path) -> String {
    let mut s = crate::xtra_bundle::stem(path.file_name().and_then(|n| n.to_str()).unwrap_or_default());
    if let Some(i) = s.len().checked_sub(9).filter(|&i| s.get(i..).is_some_and(|t| t.eq_ignore_ascii_case("_disabled"))) {
        s = &s[..i];
    }
    while let Some((base, n)) = s.strip_suffix("_P").or_else(|| s.strip_suffix("_p")).and_then(|b| b.rsplit_once('_')) {
        if n.is_empty() || !n.bytes().all(|c| c.is_ascii_digit()) {
            break;
        }
        s = base;
    }
    s.to_string()
}

/// repakxtra: reserve the previews folder before renaming a mod file so a running preview job fails early.
pub fn reserve_rename() -> Result<Hold, String> {
    reserve("rename").map_err(busy_text)
}

/// repakxtra: a renamed mod's previews follow its new key, copied rather than moved when the old key is still used, with a rollback if the rename fails
pub struct PreviewMigration {
    dir: PathBuf,
    moved: Vec<(PathBuf, PathBuf)>,
    keep_old: bool,
    old_index: Option<Vec<u8>>,
    siblings: Vec<PreviewMigration>,
}

impl PreviewMigration {
    pub fn rollback(self) {
        for other in self.siblings { other.rollback() }
        for (src, dst) in self.moved.into_iter().rev() {
            if self.keep_old {
                if dst.is_dir() { let _ = std::fs::remove_dir_all(&dst); } else { let _ = std::fs::remove_file(&dst); }
            } else {
                let _ = std::fs::rename(&dst, &src);
            }
        }
        if let Some(bytes) = self.old_index {
            let index = self.dir.join("index.json");
            let tmp = self.dir.join(format!("index.json.{}.rollback.tmp", std::process::id()));
            if std::fs::write(&tmp, bytes).is_ok() {
                if std::fs::rename(&tmp, &index).is_err() {
                    let _ = std::fs::remove_file(&tmp);
                }
            }
        }
    }
}

pub fn migrate_key_with_hold(_hold: &Hold, old: &str, new: &str, keep_old: bool) -> Result<Option<PreviewMigration>, String> {
    if old == new || !valid_key(old) || !valid_key(new) {
        return Ok(None);
    }
    migrate_all(&previews_dir(), old, new, keep_old)
}

fn migrate_all(root: &Path, old: &str, new: &str, keep_old: bool) -> Result<Option<PreviewMigration>, String> {
    let mut changes = Vec::new();
    for folder in ["", "three", "blender"] {
        let dir = root.join(folder);
        if !dir.is_dir() { continue }
        match migrate_key_in(&dir, old, new, keep_old) {
            Ok(Some(change)) => changes.push(change),
            other => {
                for change in changes { change.rollback() }
                return other;
            }
        }
    }
    Ok(changes.pop().map(|mut last| { last.siblings = changes; last }))
}

fn copy_entry(src: &Path, dst: &Path) -> Result<(), String> {
    if src.is_dir() {
        std::fs::create_dir_all(dst).map_err(|e| format!("Could not create preview folder {}: {e}", dst.display()))?;
        let copy_res = (|| -> Result<(), String> {
            for e in std::fs::read_dir(src).map_err(|e| format!("Could not read preview folder {}: {e}", src.display()))? {
                let e = e.map_err(|e| format!("Could not read preview entry: {e}"))?;
                copy_entry(&e.path(), &dst.join(e.file_name()))?;
            }
            Ok(())
        })();
        if copy_res.is_err() {
            let _ = std::fs::remove_dir_all(dst);
        }
        copy_res
    } else {
        if let Err(e) = std::fs::copy(src, dst) {
            let _ = std::fs::remove_file(dst);
            return Err(format!("Could not copy preview {}: {e}", src.display()));
        }
        Ok(())
    }
}

/// moves the key's pictures, other forms, record, 3D export, sounds and index.json entry by exact names only ('Skin.v2.png' is another mod's preview),
/// rolling back all asset changes on any error Checks that the new key has no index.json entry before any asset moves, and writes index.json atomically
fn migrate_key_in(dir: &Path, old: &str, new: &str, keep_old: bool) -> Result<Option<PreviewMigration>, String> {
    if !dir.is_dir() {
        return Ok(None);
    }
    let index = dir.join("index.json");
    let old_index_bytes = if index.exists() {
        Some(std::fs::read(&index).map_err(|e| format!("Could not read preview catalog: {e}"))?)
    } else {
        None
    };
    let mut index_val = old_index_bytes
        .as_ref()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(b).ok());
    // the new key has previews of its own (another copy, or a leftover): both stay and the rename moves none, as main does, since no caller lets the user pick the key
    if index_val.as_ref().and_then(|v| v.as_object()).is_some_and(|m| m.contains_key(new)) {
        return Ok(None);
    }
    const ENDS: [&str; 10] = [".png", ".webp", ".webm", ".effects.webm", ".json", ".3d", ".3d-none.json", ".audio", ".dance", ".dance2"];
    let ours = |rest: &str| {
        let rest = rest.strip_prefix('@').map_or(Some(rest), |r| r.find('.').filter(|&i| i > 0 && r[..i].bytes().all(|c| c.is_ascii_digit())).map(|i| &r[i..]));
        rest.is_some_and(|r| ENDS.contains(&r) || matches!(r, ".vanilla.png" | ".vanilla.webp"))
    };
    let mut ops: Vec<(PathBuf, PathBuf)> = Vec::new();
    for e in std::fs::read_dir(dir).map_err(|e| format!("Could not read previews folder: {e}"))? {
        let e = e.map_err(|e| format!("Could not read previews entry: {e}"))?;
        let Some(name) = e.file_name().to_str().map(str::to_string) else { continue };
        if name.eq_ignore_ascii_case("index.json") { continue }
        // A KO recording has its own owner. Leave both copies alone on a KO collision.
        if !old.eq_ignore_ascii_case(new) && name.get(..new.len()).is_some_and(|s| s.eq_ignore_ascii_case(new))
            && name.get(new.len()..).is_some_and(|r| ours(r))
            && !Path::new(&name).extension().is_some_and(|e| e.eq_ignore_ascii_case("webm")) {
            return Ok(None);
        }
        let Some(rest) = name.strip_prefix(old).filter(|r| ours(r)) else { continue };
        let to = dir.join(format!("{new}{rest}"));
        if !to.exists() {
            ops.push((e.path(), to));
        }
    }
    let undo_files = |done: &[(PathBuf, PathBuf)]| {
        for (s, d) in done.iter().rev() {
            if keep_old {
                if d.is_dir() { let _ = std::fs::remove_dir_all(d); } else { let _ = std::fs::remove_file(d); }
            } else {
                let _ = std::fs::rename(d, s);
            }
        }
    };
    let mut done: Vec<(PathBuf, PathBuf)> = Vec::new();
    for (src, dst) in ops {
        let res = if keep_old {
            copy_entry(&src, &dst)
        } else {
            std::fs::rename(&src, &dst).map_err(|e| format!("Could not move preview {}: {e}", src.display()))
        };
        if let Err(err) = res {
            undo_files(&done);
            return Err(err);
        }
        done.push((src, dst));
    }
    let mut wrote_index = false;
    if let Some(map) = index_val.as_mut().and_then(|v| v.as_object_mut()) {
        if let Some(mut entry) = if keep_old { map.get(old).cloned() } else { map.remove(old) } {
            if let Some(forms) = entry.get_mut("form_emotes").and_then(|f| f.as_object_mut()) {
                let moved: Vec<String> = forms.keys().filter(|k| k.strip_prefix(old).is_some_and(|r| r.starts_with('@'))).cloned().collect();
                for k in moved {
                    let val = forms.remove(&k).unwrap_or_default();
                    forms.insert(format!("{new}{}", k.get(old.len()..).unwrap_or_default()), val);
                }
            }
            map.insert(new.to_string(), entry);
            let write_res = (|| -> Result<(), String> {
                let text = serde_json::to_vec_pretty(index_val.as_ref().unwrap())
                    .map_err(|e| format!("Could not encode preview catalog: {e}"))?;
                let tmp = dir.join(format!("index.json.{}.tmp", std::process::id()));
                std::fs::write(&tmp, text).map_err(|e| format!("Could not write temporary preview catalog: {e}"))?;
                std::fs::rename(&tmp, &index).map_err(|e| {
                    let _ = std::fs::remove_file(&tmp);
                    format!("Could not update preview catalog: {e}")
                })
            })();
            if let Err(err) = write_res {
                undo_files(&done);
                return Err(err);
            }
            wrote_index = true;
        }
    }
    Ok(Some(PreviewMigration {
        dir: dir.to_path_buf(),
        moved: done,
        siblings: Vec::new(),
        keep_old,
        old_index: if wrote_index { old_index_bytes } else { None },
    }))
}

/// PNG, animated WebP for animation mods, or WebM for KO prompt mods, which the app records so they play on one clock
const PREVIEW_EXTS: [&str; 3] = [".png", ".webp", ".webm"];
/// Direct looping WebM clips for animated material effects, stored beside `<key>.png`.
const EFFECTS_EXT: &str = ".effects.webm";

/// Sibling looping material effect videos (`<key>.effects.webm`), keyed by preview stem.
fn effects_in(dir: &Path) -> std::collections::HashMap<String, (u64, String)> {
    let mut out = std::collections::HashMap::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Some(name) = e.file_name().to_str().map(str::to_string) else { continue };
        let Some(key) = name.strip_suffix(EFFECTS_EXT) else { continue };
        let Ok(t) = e.metadata().and_then(|m| m.modified()) else { continue };
        let stamp = t.duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
        out.insert(key.to_string(), (stamp, name));
    }
    out
}

#[tauri::command(async)]
pub fn list_mod_previews() -> Vec<String> {
    let mut keys: Vec<_> = ["", "three", "blender"].iter()
        .flat_map(|folder| newest_previews(&previews_dir().join(folder)).into_keys()).collect();
    keys.sort();
    keys.dedup();
    keys
}

/// one folder read gives each key's newest preview; a stopped run can leave two, and a tie goes to the later PREVIEW_EXTS
fn newest_previews(dir: &std::path::Path) -> std::collections::BTreeMap<String, (std::time::SystemTime, usize, String)> {
    let mut newest = std::collections::BTreeMap::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Some(name) = e.file_name().to_str().map(str::to_string) else { continue };
        if name.ends_with(EFFECTS_EXT) { continue }
        let Some((i, key)) = PREVIEW_EXTS.iter().enumerate().find_map(|(i, x)| Some((i, name.strip_suffix(x)?.to_string()))) else { continue };
        let Ok(t) = e.metadata().and_then(|m| m.modified()) else { continue };
        if newest.get(&key).map_or(true, |(ot, oi, _): &(std::time::SystemTime, usize, String)| (t, i) > (*ot, *oi)) {
            newest.insert(key, (t, i, name));
        }
    }
    newest
}

/// removes the combined renders of deleted loadouts only, never a mod's preview; returns how many files went
#[tauri::command(async)]
pub fn delete_loadout_previews(keys: Vec<String>) -> usize {
    ["", "three", "blender"].iter().map(|folder| delete_sets(&previews_dir().join(folder), &keys)).sum()
}

fn delete_sets(dir: &Path, keys: &[String]) -> usize {
    let keys: Vec<&String> = keys.iter().filter(|k| valid_key(k) && k.starts_with("loadout-") && !k.contains(['.', '@'])).collect();
    let Ok(entries) = std::fs::read_dir(&dir) else { return 0 };
    entries
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter(|e| e.file_name().to_str().is_some_and(|n| keys.iter().any(|k| n.starts_with(&format!("{k}.")) || n.starts_with(&format!("{k}@")))))
        .filter(|e| std::fs::remove_file(e.path()).is_ok())
        .count()
}

/// pictures load as files, not bytes through the bridge, and their change time goes in the address so a re-render is never served from cache
/// The asset protocol scope in tauri.conf.json must cover this folder
#[tauri::command(async)]
pub fn list_preview_files(blender: Option<bool>) -> serde_json::Value {
    let root = previews_dir();
    let mut listed = catalog(&root, blender == Some(true));
    let stale = three_look().zip(listed["files"].as_object()).map(|(look, files)| stale_previews(&root, files, look));
    if let Some(stale) = stale { listed["stale"] = stale.into(); }
    listed
}

/// The fingerprint runtime.py adds to the kit's VERSION for Three.js previews (its `revision`). Raise both together when
/// the Three.js look changes: saved previews with an older stamp then redraw when they come into view (previews.tsx)
const THREE_REVISION: u64 = 10011;

/// The look stamp a Three.js preview drawn now carries in its signature: the kit's VERSION plus THREE_REVISION.
fn three_look() -> Option<u64> {
    let kit = std::fs::File::open(generator(false)?.join("previews/mod_previews.py")).ok()?;
    BufReader::new(kit).lines().take(400).map_while(Result::ok)
        .find_map(|l| l.strip_prefix("VERSION = ")?.split(|c: char| !c.is_ascii_digit()).next()?.parse::<u64>().ok())
        .map(|v| v + THREE_REVISION)
}

/// A character render drawn in an older look: its stamp (the signature's first field) is older than `look`, or unreadable.
/// Other kinds (dances, icons, sounds) and failed renders keep their look, so they never redraw for it
fn drawn_in_older_look(kind: Option<&str>, sig: Option<&str>, sep: char, look: u64) -> bool {
    if kind.is_some_and(|k| k != "character") { return false }
    sig.and_then(|s| s.split(sep).next()?.parse::<u64>().ok()).map_or(true, |stamp| stamp < look)
}

/// The shown Three.js previews (a family's first key) drawn in an older look; Blender previews never are.
fn stale_previews(root: &Path, files: &serde_json::Map<String, serde_json::Value>, look: u64) -> Vec<String> {
    let read = |p: PathBuf| std::fs::read_to_string(p).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()).unwrap_or_default();
    let mut indexes = std::collections::HashMap::new();
    files.iter().filter(|(key, file)| file[3] == "three" && family(key) == key.as_str()).filter(|(key, file)| {
        let dir = root.join(file[0].as_str().unwrap_or_default()).parent().map(Path::to_path_buf).unwrap_or_default();
        if key.starts_with("loadout-") {
            return drawn_in_older_look(None, read(dir.join(format!("{key}.json")))["sig"].as_str(), '|', look);
        }
        let entry = &indexes.entry(dir.clone()).or_insert_with(|| read(dir.join("index.json")))[key.as_str()];
        drawn_in_older_look(entry["kind"].as_str(), entry["sig"].as_str(), ':', look)
    }).map(|(key, _)| key.clone()).collect()
}

fn family(key: &str) -> &str {
    let key = key.strip_suffix(".vanilla").unwrap_or(key);
    key.rsplit_once('@').filter(|(_, n)| matches!(*n, "2" | "3" | "4" | "5" | "6" | "7" | "8")).map_or(key, |(base, _)| base)
}

// Select the whole family together so a missing form never comes from a different render.
fn catalog(root: &Path, blender: bool) -> serde_json::Value {
    let mut files = serde_json::Map::new();
    let mut effects = serde_json::Map::new();
    let mut covers = serde_json::Map::new();
    let mut audio = serde_json::Map::new();
    let mut anim = serde_json::Map::new();
    let mut owners = std::collections::HashSet::new();
    // Original previews came from Blender. A linked dance identifies an early Three.js poster.
    let (preferred, other) = if blender { ("blender", "three") } else { ("three", "blender") };
    let fallback = newest_previews(&root.join(other));
    let mut legacy = newest_previews(root);
    let dances: std::collections::HashSet<_> = legacy.iter().filter_map(|(key, (_, ext, name))| {
        (PREVIEW_EXTS[*ext] == ".webp" && dance_poster(root, key, name).is_some()).then(|| family(key).to_owned())
    }).collect();
    let superseded: std::collections::HashSet<_> = fallback.keys().filter(|key| {
        family(key) == *key && dances.contains(*key) == blender
    }).cloned().collect();
    legacy.retain(|key, _| !superseded.contains(family(key)));
    for (folder, images) in [(preferred, newest_previews(&root.join(preferred))), ("", legacy), (other, fallback)] {
        let dir = root.join(folder);
        let sounds = emotes_in(&dir);
        let clips = effects_in(&dir);
        for (key, (time, ext, name)) in &images {
            let base = family(key);
            if owners.contains(base) || (key != base && !images.contains_key(base)) { continue }
            let live = (PREVIEW_EXTS[*ext] == ".webp").then(|| dance_poster(&dir, key, name)).flatten();
            let engine = match folder {
                "" if dances.contains(base) => "three",
                "" => "blender",
                _ => folder,
            };
            let live = live.map(|id| if folder.is_empty() { id } else { format!("{folder}:{id}") });
            let relative = Path::new(folder).join(name);
            let stamp = time.duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
            let renderer = (PREVIEW_EXTS[*ext] != ".webm").then_some(engine);
            files.insert(key.clone(), serde_json::json!([relative, stamp, live, renderer]));
            if PREVIEW_EXTS[*ext] == ".png" {
                if let Some((fx_stamp, fx_name)) = clips.get(key) {
                    effects.insert(key.clone(), serde_json::json!([Path::new(folder).join(fx_name), fx_stamp]));
                }
            }
            if key.starts_with("loadout-") && key == base {
                covers.insert(key.clone(), covers_in(&dir, key));
            }
            if let Some(ids) = sounds["anim"].get(key) { anim.insert(key.clone(), ids.clone()); }
        }
        if let Some(entries) = sounds["audio"].as_object() {
            for (key, ids) in entries {
                if folder.is_empty() && superseded.contains(family(key)) { continue }
                if !owners.contains(key) && !audio.contains_key(key) {
                    audio.insert(key.clone(), serde_json::json!([folder, ids]));
                }
            }
        }
        owners.extend(images.into_keys().filter(|k| family(k) == k));
    }
    serde_json::json!({ "dir": root, "files": files, "effects": effects, "covers": covers, "anim": anim, "audio": audio })
}

/// a loadout's combined render: covers are the mods it shows, members the installed mods it was made for (null for older renders)
#[tauri::command(async)]
pub fn get_preview_covers(key: String) -> serde_json::Value {
    covers_in(&previews_dir(), &key)
}

fn covers_in(dir: &Path, key: &str) -> serde_json::Value {
    let v = if valid_key(key) {
        std::fs::read_to_string(dir.join(format!("{key}.json")))
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .unwrap_or_default()
    } else {
        serde_json::Value::Null
    };
    let list = |name: &str| serde_json::from_value::<Vec<String>>(v[name].clone()).ok();
    serde_json::json!({ "covers": list("covers").unwrap_or_default(), "members": list("members") })
}

/// maps animation and sound previews to emotes as '<hero>-<item index>'; sound mods only when they saved the emote's sounds
#[tauri::command(async)]
pub fn get_preview_emotes() -> serde_json::Value {
    emotes_in(&previews_dir())
}

fn emotes_in(dir: &Path) -> serde_json::Value {
    let index: serde_json::Value = std::fs::read_to_string(dir.join("index.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let pick = |field: &str| -> serde_json::Map<String, serde_json::Value> {
        index.as_object().into_iter().flatten()
            .filter_map(|(k, v)| v.get(field).filter(|e| e.as_array().is_some_and(|a| !a.is_empty())).map(|e| (k.clone(), e.clone())))
            .collect()
    };
    // A mod with several emotes: each other emote's preview (<key>@2 and on) with its own emotes
    let mut anim = pick("emotes");
    for forms in index.as_object().into_iter().flatten().filter_map(|(_, v)| v.get("form_emotes")?.as_object()) {
        anim.extend(forms.iter().filter(|(_, e)| e.as_array().is_some_and(|a| !a.is_empty())).map(|(k, e)| (k.clone(), e.clone())));
    }
    serde_json::json!({ "anim": anim, "audio": pick("emote_sounds") })
}

/// "1026-205": four digits, a dash, three digits (an emote id never leaves the mod's audio folder).
fn valid_emote(emote: &str) -> bool {
    let b = emote.as_bytes();
    b.len() == 8 && b[4] == b'-' && b.iter().enumerate().all(|(i, c)| i == 4 || c.is_ascii_digit())
}

/// A sound mod's emote sound (WAV), saved by the generator as <key>.audio/<emote>.wav.
#[tauri::command(async)]
pub fn get_preview_audio(key: String, emote: String, folder: Option<String>) -> Result<tauri::ipc::Response, String> {
    if !valid_key(&key) || !valid_emote(&emote) {
        return Err(format!("Invalid emote sound: {key} {emote}"));
    }
    let folder = folder.as_deref().unwrap_or_default();
    if !matches!(folder, "" | "three" | "blender") { return Err("Invalid preview source".into()) }
    std::fs::read(previews_dir().join(folder).join(format!("{key}.audio")).join(format!("{emote}.wav")))
        .map(tauri::ipc::Response::new)
        .map_err(|e| e.to_string())
}

/// reads one generator line as (event, key); the step names live in custom/previewStages.ts, and PREVIEW_BUSY means another generator holds the lock
fn parse_line(line: &str) -> Option<(&'static str, Option<String>)> {
    if line.trim() == "PREVIEW_BUSY" {
        return Some(("mod-previews-busy", None));
    }
    [
        ("PREVIEW_NONE ", "mod-preview-none"),
        ("PREVIEW_IN ", "mod-preview-in"),
        ("PREVIEW_FAIL ", "mod-preview-failed"),
        ("PREVIEW_WARN ", "mod-preview-warn"),
        ("PREVIEW_STAGE ", "mod-preview-stage"),
        ("PREVIEW ", "mod-preview-ready"),
    ]
    .into_iter()
    .find_map(|(prefix, event)| line.strip_prefix(prefix).map(|k| (event, Some(k.trim().to_string()))))
}

// A Blender WebP can replace a poster without changing the mod's key.
fn dance_poster(dir: &Path, key: &str, name: &str) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    if !dir.join(format!("{key}.dance")).is_dir() && !dir.join(format!("{key}.dance2")).is_dir() {
        return None;
    }
    let mut marker = [0; 4];
    let mut poster = std::fs::File::open(dir.join(name)).ok()?;
    poster.seek(SeekFrom::End(-4)).ok()?;
    poster.read_exact(&mut marker).ok()?;
    let slot = match &marker {
        b"RXD1" => "dance",
        b"RXD2" => "dance2",
        _ => return None,
    };
    dir.join(format!("{key}.{slot}/model.json")).is_file().then(|| format!("{slot}:{key}"))
}

fn valid_draw_key(key: &str) -> bool {
    key.strip_prefix("draw-").is_some_and(|s| s.len() == 32 && s.bytes().all(|c| c.is_ascii_hexdigit()))
}

fn write_preview_draw_bytes(work: &Path, key: &str, name: &str, bytes: &[u8]) -> Result<(), String> {
    if !valid_draw_key(key) {
        return Err("Invalid preview draw key".into());
    }
    if !matches!(name, "poster.png" | "effects.webm") {
        return Err("Invalid preview draw file name".into());
    }
    if bytes.is_empty() || bytes.len() > 64 * 1024 * 1024 {
        return Err("Invalid preview draw payload size".into());
    }
    let dir = work.join(format!("{key}.3d"));
    if !dir.is_dir() {
        return Err("Preview draw folder does not exist".into());
    }
    std::fs::write(dir.join(name), bytes).map_err(|e| format!("Could not write preview draw bytes: {e}"))
}

/// Writes raw PNG/WebM bytes from the Three.js preview drawer into its active `work/work/draw-<hex>.3d/` folder.
/// Accepts raw binary IPC (`InvokeBody::Raw` with `key` + `name` headers) or JSON `{ key, name, bytes }`.
#[tauri::command]
pub async fn save_preview_draw_bytes(request: tauri::ipc::Request<'_>) -> Result<(), String> {
    let (key, name, bytes) = match request.body() {
        tauri::ipc::InvokeBody::Raw(raw) => {
            let header = |h: &str| request.headers().get(h).and_then(|v| v.to_str().ok()).unwrap_or_default().to_owned();
            (header("key"), header("name"), raw.clone())
        }
        tauri::ipc::InvokeBody::Json(v) => {
            let key = v.get("key").and_then(|s| s.as_str()).unwrap_or_default().to_owned();
            let name = v.get("name").and_then(|s| s.as_str()).unwrap_or_default().to_owned();
            let bytes: Vec<u8> = v.get("bytes")
                .and_then(|b| serde_json::from_value(b.clone()).ok())
                .ok_or_else(|| "Missing preview draw bytes".to_string())?;
            (key, name, bytes)
        }
    };
    let work = draw_work_dir();
    crate::blocking(move || write_preview_draw_bytes(&work, &key, &name, &bytes)).await
}

/// The kit's own WORK folder: REPAKXTRA_WORK (generator_command) plus "work", where three_preview.py stages each draw
pub(crate) fn draw_work_dir() -> PathBuf {
    previews_dir().join("work").join("work")
}

/// Effect frames and the "still saved" notice go on to the generator, anything else ends the draw.
fn relays(frame: &str) -> bool {
    frame.starts_with('[') || frame.starts_with("{\"still\":true")
}

// Only the generator chooses paths. Array messages carry effect frames, then one final poster or error.
// The generator's own lines (its early PREVIEW for a saved still) are handled here too, as the line loop waits on this.
fn draw_preview(app: &AppHandle, key: &str, child: &mut std::process::Child, lines: &std::sync::mpsc::Receiver<String>, on_line: &dyn Fn(&str)) -> std::io::Result<()> {
    use std::io::Write;
    use std::time::{Duration, Instant};
    let Some(id) = key.strip_prefix("draw-").filter(|_| valid_draw_key(key)) else {
        return Err(std::io::Error::other("Invalid render request"));
    };
    let (send, recv) = std::sync::mpsc::channel();
    let input = child.stdin.take().ok_or_else(|| std::io::Error::other("Missing preview pipe"))?;
    let listener = app.listen(format!("preview-drawn-{id}"), move |event| {
        let payload = event.payload();
        if payload.len() <= 32 * 1024 * 1024 && !payload.contains(['\r', '\n']) {
            let _ = send.send(payload.to_owned());
        }
    });
    let mut input = input;
    let mut until = Instant::now() + Duration::from_secs(120);
    let mut reply = None;
    if app.emit_to("main", "mod-preview-draw", key).is_ok() {
        while Instant::now() < until && !STOPPED.load(std::sync::atomic::Ordering::SeqCst) {
            while let Ok(line) = lines.try_recv() {
                on_line(&line);
            }
            match recv.recv_timeout(Duration::from_millis(250)) {
                Ok(frame) if relays(&frame) => {
                    if writeln!(input, "{frame}").is_err() { break }
                    until = Instant::now() + Duration::from_secs(120);
                }
                Ok(frame) => { reply = Some(frame); break }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) if matches!(child.try_wait(), Ok(None)) => continue,
                _ => break,
            }
        }
    }
    app.unlisten(listener);
    let result = writeln!(input, "{}", reply.as_deref().unwrap_or("null"));
    child.stdin = Some(input);
    result
}

/// renders the picked mods one after another, replacing existing ones; a loadout's mods render once together; unchanged ones are reused unless forced
/// Returns Ok(false) when this app already runs one; progress arrives as the mod-preview-* events
#[tauri::command(async)]
pub fn generate_mod_previews(app: AppHandle, jobs: Vec<(String, String)>, set: Option<String>, force: Option<bool>, blender: Option<bool>, background: Option<bool>, state: State<'_, Arc<Mutex<crate::AppState>>>) -> Result<bool, String> {
    if let Some(bad) = jobs.iter().map(|(_, k)| k).chain(set.iter()).find(|k| !valid_key(k)) {
        return Err(format!("Invalid preview key: {bad}"));
    }
    // background: a redraw of a preview in an older look, which gives way to anything else and never runs beside the game
    let background = background == Some(true);
    if background && crate::is_game_process_running() {
        return Ok(false);
    }
    let hold = match crate::xtra_viewer::reserve_waiting(if background { "redraw" } else { "previews" }) { // repakxtra: waits out a background texture check
        Ok(h) => h,
        Err(_) if background => return Ok(false),
        Err("previews") => return Ok(false),
        Err(other) => return Err(busy_text(other)),
    };
    let open = (!background).then(crate::xtra_vfx::preview_open);
    let paks = state.lock().unwrap().game_path.parent().map(|p| p.to_path_buf());
    let three = blender != Some(true);
    let mut cmd = generator_command(paks, !three)?;
    if three {
        cmd.env("REPAKXTRA_DRAW", "three").env_remove("REPAKXTRA_BLENDER").stdin(Stdio::piped());
    }
    STOPPED.store(false, std::sync::atomic::Ordering::SeqCst); // a Stop from before this run does not count
    // One generator run over every folder the mods sit in (a loadout's combined render needs all of them at once)
    let output = previews_dir().join(if three { "three" } else { "blender" });
    std::fs::create_dir_all(&output).map_err(|e| e.to_string())?;
    cmd.arg("--out").arg(output);
    if force == Some(true) {
        cmd.arg("--force");
    }
    let mut dirs: Vec<&String> = jobs.iter().map(|(d, _)| d).collect();
    dirs.sort();
    dirs.dedup();
    for d in dirs {
        cmd.arg("--mods").arg(d);
    }
    for (_, k) in &jobs {
        cmd.arg("--key").arg(k);
    }
    if let Some(s) = &set {
        cmd.arg("--set").arg(s);
    }
    // UTF-8 keeps a mod name like Pokémon from breaking the result lines; the generator's notes go to the Logs and generator.log
    let mut log = std::fs::create_dir_all(previews_dir()).and_then(|_| std::fs::File::create(previews_dir().join("generator.log"))).ok();
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    std::thread::spawn(move || {
        let (hold, _open) = (hold, open); // the run owns the kit until its generator exits
        let mut ok = false;
        // the kit's own mappings go stale at each game update and misread changed tables; throttle checks to once per hour
        {
            static LAST_USMAP_CHECK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            let prev = LAST_USMAP_CHECK.load(std::sync::atomic::Ordering::Relaxed);
            if prev == 0 || now.saturating_sub(prev) >= 3600 || app_usmap().is_none() {
                LAST_USMAP_CHECK.store(now, std::sync::atomic::Ordering::Relaxed);
                let _ = tauri::async_runtime::block_on(crate::vfx_updater::commands::vfx_check_usmap_update(false));
            }
        }

        clear_stale_work(&previews_dir().join("work"));
        // A Stop while the check above waited: there is no process to kill yet, so it must not start
        let ready = if !STOPPED.load(std::sync::atomic::Ordering::SeqCst) { prepare_reader(&mut cmd) } else { Ok(()) };
        let started = if STOPPED.load(std::sync::atomic::Ordering::SeqCst) { Err(None) } else {
            ready.and_then(|_| cmd.spawn()).map_err(Some)
        };
        match started {
            Err(None) => {}
            Err(Some(e)) => {
                // Python blocked or missing: the failure toast points at Logs, so the reason must be there
                let text = format!("The preview generator did not start: {e}");
                if let Some(f) = log.as_mut() {
                    use std::io::Write;
                    let _ = writeln!(f, "{text}");
                }
                crate::ui_log::error("Previews", text);
            }
            Ok(mut child) => {
                *RUNNING.lock().unwrap() = Some(Arc::new(child.id()));
                // stderr drains on its own thread so both pipes are read at once; joined before done, so the next run cannot truncate the log
                let logger = child.stderr.take().map(|err| std::thread::spawn(move || log_generator(err, log)));
                if let Some(out) = child.stdout.take() {
                    let (tx, lines) = std::sync::mpsc::channel();
                    std::thread::spawn(move || {
                        for line in BufReader::new(out).lines().map_while(Result::ok) {
                            if tx.send(line).is_err() { break }
                        }
                    });
                    let report = |line: &str| match parse_line(line) {
                        Some((event, Some(key))) => {
                            let _ = app.emit(event, key);
                        }
                        Some((event, None)) => {
                            let _ = app.emit(event, ());
                        }
                        None => {}
                    };
                    for line in lines.iter() {
                        if let Some(key) = line.strip_prefix("PREVIEW_DRAW ").filter(|_| three) {
                            if let Err(e) = draw_preview(&app, key, &mut child, &lines, &report) {
                                crate::ui_log::error("Previews", format!("Could not return the preview: {e}"));
                                child.stdin.take();
                            }
                            continue;
                        }
                        report(&line);
                    }
                }
                ok = child.wait().map(|s| s.success()).unwrap_or(false);
                if let Some(l) = logger {
                    let _ = l.join();
                }
                *RUNNING.lock().unwrap() = None;
            }
        }
        drop(hold); // free before "done": the app starts the next queued run on it
        let _ = app.emit("mod-previews-done", ok);
    });
    Ok(true)
}

/// starts the preview reader with the game mounted on the user's intent (a generate control, an install that will get a
/// preview), so the click's first export skips most of the 2 to 3 s mount; the kit hands it to its keeper and the next run
/// reuses it. Quiet: busy, missing, or with the game running, nothing starts
#[tauri::command]
pub async fn warm_preview_reader(blender: Option<bool>, state: State<'_, Arc<Mutex<crate::AppState>>>) -> Result<(), String> {
    let paks = state.lock().unwrap().game_path.parent().map(|p| p.to_path_buf());
    tauri::async_runtime::spawn_blocking(move || warm_reader(paks, blender, false)).await.map_err(|e| e.to_string())
}

/// The app's start, before its window loads: the reader warms with the engine Settings last saved, so a Generate
/// right after launch finds the game mounted instead of waiting out most of the mount. Not while a ZIP copy moves
/// itself: the kept reader would hold files in the folder it leaves.
pub(crate) fn warm_reader_at_start(paks: Option<PathBuf>) {
    if crate::xtra_zip_move::keeps_running() { return }
    warm_reader(paks, Some(blender_saved(crate::xtra_storage::xtra_storage_snapshot_read().as_deref())), true);
}

/// Whether the saved settings (xtra_storage's snapshot, `{"at", "data"}` or the first version's bare data) select Blender.
fn blender_saved(snapshot: Option<&str>) -> bool {
    let saved = snapshot.and_then(|t| serde_json::from_str::<serde_json::Value>(t).ok()).unwrap_or_default();
    saved.get("data").unwrap_or(&saved)["repakxtra.show.blender-previews"] == "1"
}

/// When a warm-up last started a reader: another within 20 s only adds a Python start that a click would wait behind.
static WARMED: Mutex<Option<std::time::Instant>> = Mutex::new(None);

fn warm_reader(paks: Option<PathBuf>, blender: Option<bool>, boost: bool) {
    if crate::is_game_process_running() || app_usmap().is_none() {
        return; // without the app's mappings the run downloads them first and mounts with those
    }
    if WARMED.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(20)) {
        return;
    }
    let Ok(_hold) = crate::xtra_viewer::reserve_waiting("prepare") else { return };
    let three = blender != Some(true);
    let Ok(mut cmd) = generator_command(paks, !three) else { return };
    if three {
        cmd.env("REPAKXTRA_DRAW", "three").env_remove("REPAKXTRA_BLENDER");
    }
    cmd.arg("--out").arg(previews_dir().join(if three { "three" } else { "blender" })).arg("--warm");
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // above normal only until the game is mounted (keeper.py drops it at READY): the launch mount races the window's start
    #[cfg(windows)]
    if boost {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000 | 0x0000_8000).env("REPAKXTRA_WARM_BOOST", "1");
    }
    if prepare_reader(&mut cmd).is_ok() {
        *WARMED.lock().unwrap_or_else(|e| e.into_inner()) = Some(std::time::Instant::now());
        let _ = cmd.spawn().and_then(|mut c| c.wait());
    }
}

/// removes the work folders a stopped run left, only while no generator holds its lock, so a manual run's folders stay
/// The cache (repacked mods, game renders) stays, since it makes the next run fast
pub(crate) fn sweep_stale_work() {
    clear_stale_work(&previews_dir().join("work"));
}

/// takes the generator's lock: Ok(None) when it was never made, Err when any generator holds it; dropping the file releases it
fn lock_generator_in(scratch: &Path) -> Result<Option<std::fs::File>, ()> {
    match std::fs::OpenOptions::new().read(true).write(true).open(scratch.join("generator.lock")) {
        Ok(f) => f.try_lock().map(|_| Some(f)).map_err(|_| ()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None), // never made: nothing ran here
        Err(_) => Err(()),
    }
}

/// Settings > Storage: held while it deletes previews or their work files, so no generator anywhere runs on them.
pub(crate) fn lock_generator() -> Result<Option<std::fs::File>, String> {
    lock_generator_in(&previews_dir().join("work")).map_err(|_| "Previews are being made (here, in another copy of the app, or by hand). Try again when that is done.".into())
}

/// helpers a run leaves open end when their state file goes; wait waits up to 8 s for them to free the kit's files
/// A run under way keeps its helpers until it ends, so starting the game does not cancel it
pub(crate) fn stop_kept(wait: bool) {
    let dir = previews_dir().join("work").join("keep");
    let with = |ext: &str| -> Vec<PathBuf> {
        std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == ext)).collect()
    };
    for f in with("json") {
        let _ = std::fs::remove_file(f);
    }
    if wait {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(8);
        while !with("alive").is_empty() && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        for f in with("alive") { // a keeper that was killed left its file: never waited on twice
            let _ = std::fs::remove_file(f);
        }
    }
}

fn clear_stale_work(scratch: &Path) {
    // held until the folders are gone, so no generator starts on them meanwhile (ours starts after this returns)
    let Ok(_held) = lock_generator_in(scratch) else { return };
    for e in std::fs::read_dir(scratch.join("work")).into_iter().flatten().flatten() {
        let _ = if e.path().is_dir() { std::fs::remove_dir_all(e.path()) } else { std::fs::remove_file(e.path()) };
    }
}

/// copies stderr to generator.log and the Logs, with failure lines as errors and the rest as notes
pub(crate) fn log_generator(err: std::process::ChildStderr, mut file: Option<std::fs::File>) {
    use std::io::Write;
    let mut traceback = false;
    for line in BufReader::new(err).lines().map_while(Result::ok) {
        let line = hide_key(&line);
        if let Some(f) = file.as_mut() {
            let _ = writeln!(f, "{line}");
        }
        // A tool's output tails come wrapped as "# stdout: ..." / "# stderr: ..." (mod_previews.py run)
        let text = line.trim_start_matches('#').trim();
        let text = text.strip_prefix("stderr:").or_else(|| text.strip_prefix("stdout:")).unwrap_or(text).trim();
        if text.is_empty() {
            continue;
        }
        // a Python traceback logs its frames as debug and only the final exception line as the error, so one failure is one red line
        let starts = text.starts_with("Traceback");
        let in_traceback = traceback || starts;
        traceback = in_traceback && (starts || line.starts_with(char::is_whitespace));
        if traceback {
            crate::ui_log::debug("Previews", text);
        } else if in_traceback || generator_error(text) {
            crate::ui_log::error("Previews", text);
        } else {
            crate::ui_log::info("Previews", text);
        }
    }
}

/// the game's key is replaced in text, since a logged command line can carry it into bug reports
fn hide_key(text: &str) -> String {
    let key = crate::install_mod::AES_KEY_HEX.trim_start_matches("0x").to_ascii_lowercase();
    let mut out = text.to_string();
    while let Some(i) = out.to_ascii_lowercase().find(&key) {
        out.replace_range(i..i + key.len(), "<key>");
    }
    out
}

/// a line that reports a failure is an error; a count like '0 failed' stays a note
fn generator_error(text: &str) -> bool {
    let t = text.to_lowercase();
    let exit = t.split_once(" exit ").map(|(_, rest)| rest).is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit() && c != '0'));
    t.contains(": error") || t.contains("export failed") || t.starts_with("error") || t.contains("exception") || exit
}

/// the rim light for new previews only: it is not in the fingerprint, so existing previews stay until regenerated
fn rim_setting() -> PathBuf {
    crate::app_dir().join("preview-rim.json")
}

fn rim_on() -> bool {
    std::fs::read_to_string(rim_setting()).ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v["on"].as_bool())
        .unwrap_or(false)
}

/// helpers a run leaves open wait 5 minutes for the next run when this is on and 1 minute when off, since each holds about 3 GB
fn faster_on() -> bool {
    std::fs::read_to_string(crate::app_dir().join("repakxtra-state.json")).ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v["parallel_processing"].as_bool())
        .unwrap_or(false)
}

#[tauri::command]
pub fn preview_rim_get() -> bool {
    rim_on()
}

#[tauri::command]
pub fn preview_rim_set(on: bool) -> Result<(), String> {
    std::fs::write(rim_setting(), serde_json::json!({ "on": on }).to_string()).map_err(|e| format!("Could not save the setting: {e}"))
}

/// Set by Stop; a run that has not started its generator yet checks it before starting.
static STOPPED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// the newest downloaded USMAP not newer than the installed game (the newest of all while the build is unknown); None leaves the kit's own, including when
/// the game is older than every download newer mappings would misread an older game's structs
pub(crate) fn app_usmap() -> Option<PathBuf> {
    use crate::vfx_updater::commands::managed_usmap_dir;
    let game = crate::xtra_vfx::LAST_GAME_CL.load(std::sync::atomic::Ordering::Relaxed);
    compatible_mapping(&managed_usmap_dir(), game)
}

fn compatible_mapping(dir: &Path, game: u64) -> Option<PathBuf> {
    use crate::vfx_updater::commands::extract_usmap_build_number;
    let mut all: Vec<(u64, PathBuf)> = std::fs::read_dir(dir).ok()?
        .filter_map(|e| {
            let p = e.ok()?.path();
            let name = p.file_name()?.to_str()?;
            if !name.ends_with(".usmap") {
                return None;
            }
            Some((extract_usmap_build_number(name)?, p.clone()))
        })
        .collect();
    all.sort_unstable_by_key(|(build, _)| std::cmp::Reverse(*build));
    all.into_iter().find(|(b, p)| (game == 0 || *b <= game) && crate::vfx_updater::commands::usable_mapping(p))
        .map(|(_, p)| p)
}

/// Called on the generator worker. UAssetTool owns the download and verifies its pinned build.
pub(crate) fn prepare_reader(cmd: &mut Command) -> std::io::Result<()> {
    let bundled = cmd.get_current_dir().is_some_and(|p| p.ends_with("preview-reader"));
    if let Some(usmap) = app_usmap() {
        cmd.env("REPAKXTRA_USMAP", usmap);
    } else if bundled {
        return Err(std::io::Error::other("Connect to the internet to get game mappings for this version of the game."));
    }
    if !bundled {
        return Ok(());
    }
    let mut oodle = crate::xtra_iostore_read::verified_oodle();
    if oodle.is_none() {
        let exe = crate::xtra_uat_cli::cli().ok_or_else(|| std::io::Error::other("Missing asset tool"))?;
        let mut tool = crate::hidden_command(exe);
        if tool.arg("ensure_oodle").output()?.status.success() {
            oodle = crate::xtra_iostore_read::verified_oodle();
        }
    }
    cmd.env("REPAKXTRA_OODLE", oodle.ok_or_else(|| std::io::Error::other(
        "Could not get a verified copy of the game's compression library. Check your internet connection and try again."
    ))?);
    Ok(())
}

/// the generator's command, or an error that says what to install
pub(crate) fn generator_command(paks: Option<PathBuf>, need_blender: bool) -> Result<Command, String> {
    let blender = if need_blender {
        Some(crate::xtra_kit::blender().ok_or("Blender is selected. Install it in Setup or select Three.js in Settings.")?)
    } else { None };
    reader_command(paks, need_blender, blender)
}

fn reader_command(paks: Option<PathBuf>, optional_kit: bool, blender: Option<PathBuf>) -> Result<Command, String> {
    let root = generator(optional_kit).ok_or(if optional_kit {
        "Blender needs the preview kit. Install it in Setup."
    } else {
        "The preview reader is missing. Reinstall the app."
    })?;
    let python = root.join(r"python\python.exe");
    let minimum = if optional_kit { crate::xtra_kit::MIN_KIT } else { 22 };
    if crate::xtra_kit::installed(&root).and_then(|v| v.parse::<u32>().ok()).unwrap_or_default() < minimum {
        return Err(format!("This version needs preview tools v{minimum} or newer."));
    }
    let runtime = previews_dir().join("runtime");
    std::fs::create_dir_all(&runtime).map_err(|e| format!("Could not prepare preview fixes: {e}"))?;
    const FIXES: [(&str, &str); 19] = [
        ("runtime.py", include_str!("preview_fixes/runtime.py")),
        ("three_preview.py", include_str!("preview_fixes/three_preview.py")),
        ("galactic_mane.py", include_str!("preview_fixes/galactic_mane.py")),
        ("material_rim.py", include_str!("preview_fixes/material_rim.py")),
        ("translucent_layers.py", include_str!("preview_fixes/translucent_layers.py")),
        ("screen_rim.py", include_str!("preview_fixes/screen_rim.py")),
        ("studio_lights.py", include_str!("preview_fixes/studio_lights.py")),
        ("cosmic_tuning.py", include_str!("preview_fixes/cosmic_tuning.py")),
        ("flow_anim.py", include_str!("preview_fixes/flow_anim.py")),
        ("flow_compose.py", include_str!("preview_fixes/flow_compose.py")),
        ("sound_pak.py", include_str!("preview_fixes/sound_pak.py")),
        ("emote_split.py", include_str!("preview_fixes/emote_split.py")),
        ("skin_blueprint.py", include_str!("preview_fixes/skin_blueprint.py")),
        ("borrowed_pose.py", include_str!("preview_fixes/borrowed_pose.py")),
        ("app_usmap.py", include_str!("preview_fixes/app_usmap.py")),
        ("speed.py", include_str!("preview_fixes/speed.py")),
        ("keeper.py", include_str!("preview_fixes/keeper.py")),
        ("viewer_lobby.py", include_str!("preview_fixes/viewer_lobby.py")),
        ("wwise_refresh.py", include_str!("preview_fixes/wwise_refresh.py")),
    ];
    static FIXES_STAMP: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let stamp = FIXES_STAMP.get_or_init(|| {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut total: usize = 0;
        for (name, contents) in FIXES {
            for b in name.bytes().chain([0]).chain(contents.bytes()).chain([0]) {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x0100_0000_01b3);
            }
            total += contents.len();
        }
        format!("{h:016x}-{total}")
    });
    let stamp_path = runtime.join(".stamp");
    if !runtime.join("runtime.py").is_file()
        || std::fs::read_to_string(&stamp_path).ok().as_deref() != Some(stamp.as_str())
    {
        for (name, contents) in FIXES {
            let path = runtime.join(name);
            if std::fs::read_to_string(&path).ok().as_deref() != Some(contents) {
                std::fs::write(path, contents).map_err(|e| format!("Could not write preview fixes: {e}"))?;
            }
        }
        let _ = std::fs::write(&stamp_path, stamp);
    }
    let mut cmd = Command::new(&python);
    let pycache = previews_dir().join("work").join("pycache");
    let _ = std::fs::create_dir_all(&pycache);
    cmd.args(["-I", "-X", "utf8", "-X"]).arg(format!("pycache_prefix={}", pycache.display())).arg(runtime.join("runtime.py")).current_dir(&root).env("PYTHONUTF8", "1").env("PYTHONPYCACHEPREFIX", &pycache).env_remove("REPAKXTRA_DRAW").env_remove("REPAKXTRA_OODLE").env_remove("REPAKXTRA_USMAP");
    // the kit's contract from build_kit.py: its folder, the game's Paks folder, a writable work folder, and Blender
    cmd.env("REPAKXTRA_KIT", &root).env("REPAKXTRA_WORK", previews_dir().join("work"));
    if let Some(tool) = crate::xtra_uat_cli::cli() {
        cmd.env("REPAKXTRA_UAT", tool);
    } else if !root.join("uassettool/UAssetTool.exe").is_file() {
        return Err("The app's asset tool is missing. Reinstall the app.".into());
    }
    if let Some(p) = &paks {
        cmd.env("REPAKXTRA_PAKS", p);
    }
    if let Some(b) = blender {
        cmd.env("REPAKXTRA_BLENDER", b);
    }
    // The game's key comes from the app (the same one it installs mods with), so the kit carries none
    cmd.env("REPAKXTRA_RIM", if rim_on() { "1" } else { "0" });
    cmd.env("REPAKXTRA_KEEP_IDLE", if faster_on() { "300" } else { "60" });
    cmd.env("REPAKXTRA_AES", format!("0x{}", crate::install_mod::AES_KEY_HEX.trim_start_matches("0x")));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // below-normal priority keeps renders from taking frames from the window; the helpers inherit it
        cmd.creation_flags(0x0800_0000 | 0x0000_4000);
    }
    Ok(cmd)
}

/// the generator's own PC check, run after an install so a missing piece is named before the first render fails
#[tauri::command]
pub async fn previews_doctor(state: State<'_, Arc<Mutex<crate::AppState>>>) -> Result<serde_json::Value, String> {
    let hold = reserve("doctor").map_err(busy_text)?;
    let paks = state.lock().unwrap().game_path.parent().map(|p| p.to_path_buf());
    let mut cmd = reader_command(paks, true, crate::xtra_kit::blender())?;
    cmd.arg("--doctor");
    // the hold lives in the worker, and a run with no DOCTOR line is retried once, since a fresh install can exit early
    tauri::async_runtime::spawn_blocking(move || {
        let _hold = hold;
        let mut last = String::new();
        for _ in 0..2 {
            let out = cmd.output().map_err(|e| format!("The preview generator did not start: {e}"))?;
            if let Some(v) = doctor_line(&String::from_utf8_lossy(&out.stdout)) {
                return Ok(v);
            }
            last = format!("The preview check gave no answer (exit {}).", out.status.code().unwrap_or(-1));
            let err = hide_key(&String::from_utf8_lossy(&out.stderr));
            let tail: Vec<&str> = err.lines().filter(|l| !l.trim().is_empty()).rev().take(3).collect(); // a traceback's last lines name the error
            crate::ui_log::error("Previews", format!("{last} {}", tail.into_iter().rev().collect::<Vec<_>>().join(" | ")));
        }
        Err(last)
    }).await.map_err(|e| e.to_string())?
}

/// The generator's `DOCTOR {json}` line.
fn doctor_line(stdout: &str) -> Option<serde_json::Value> {
    stdout.lines().find_map(|l| serde_json::from_str(l.trim().strip_prefix("DOCTOR ")?).ok())
}

// A delayed Stop must not target a later generator even if Windows reused the PID.
static RUNNING: Mutex<Option<Arc<u32>>> = Mutex::new(None);

fn lock_forms_for_stop(path: &Path) -> std::io::Result<std::fs::File> {
    if let Some(parent) = path.parent() { std::fs::create_dir_all(parent)?; }
    let file = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path)?;
    file.lock()?;
    Ok(file)
}

/// ends the generator's whole process tree; safe mid-render since renders go to a temp file first, with the cancel file as fallback
#[tauri::command]
pub fn cancel_mod_previews() -> Result<(), String> {
    STOPPED.store(true, std::sync::atomic::Ordering::SeqCst);
    std::fs::create_dir_all(previews_dir()).map_err(|e| e.to_string())?;
    std::fs::write(previews_dir().join("cancel"), b"").map_err(|e| e.to_string())?;
    let running = RUNNING.lock().unwrap().clone();
    if let Some(pid) = running {
        let mut kill = Command::new("taskkill");
        kill.args(["/PID", &pid.to_string(), "/T", "/F"]).stdout(Stdio::null()).stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            kill.creation_flags(0x08000000);
        }
        // it can take a second: never on the window's thread, which this runs on (so a Stop is never late to the next run)
        std::thread::spawn(move || {
            // Wait off the UI thread until publication or rollback has finished.
            let path = previews_dir().join("work/forms.lock");
            let Ok(_lock) = lock_forms_for_stop(&path) else { return };
            let running = RUNNING.lock().unwrap();
            if running.as_ref().is_some_and(|active| Arc::ptr_eq(active, &pid)) {
                let _ = kill.status();
            }
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_start_warm_up_reads_the_saved_engine() {
        use super::blender_saved;
        assert!(blender_saved(Some(r#"{"at":5,"data":{"repakxtra.show.blender-previews":"1"}}"#)));
        assert!(blender_saved(Some(r#"{"repakxtra.show.blender-previews":"1"}"#)));
        assert!(!blender_saved(Some(r#"{"at":5,"data":{"repakxtra.show.blender-previews":"auto"}}"#)));
        assert!(!blender_saved(Some(r#"{"at":5,"data":{}}"#)));
        assert!(!blender_saved(Some("not json")));
        assert!(!blender_saved(None));
    }

    #[test]
    fn generator_errors_are_told_from_notes() {
        assert!(super::generator_error("A_Magik_II_DiscoDazzlerHair: error: the character render failed (1.5 s)"));
        assert!(super::generator_error("loadout-3a8c: error: Blender not found"));
        assert!(!super::generator_error("spec: not in the game (optional): ['/Game/Marvel/x']"));
        assert!(!super::generator_error("loadout-3a8c: 3 mods on SK_1026_1026001 (12.4 s)"));
        assert!(super::generator_error("spec: export failed: package not found"));
        assert!(!super::generator_error("done: 4 made, 0 failed"));
        assert!(super::generator_error("blender.exe exit 1") && !super::generator_error("blender.exe exit 0"));
    }

    #[test]
    fn logged_command_lines_lose_the_key() {
        let key = crate::install_mod::AES_KEY_HEX;
        let line = format!("# uassettool.exe exit 1: ['x.exe', 'list_pak', 'a.pak', '--aes', '0x{}'] and {key}", key.to_ascii_lowercase());
        let hidden = super::hide_key(&line);
        assert!(!hidden.to_ascii_lowercase().contains(&key.to_ascii_lowercase()), "{hidden}");
        assert_eq!(hidden, "# uassettool.exe exit 1: ['x.exe', 'list_pak', 'a.pak', '--aes', '0x<key>'] and <key>");
    }

    use super::*;

    #[test]
    fn stop_waits_for_form_publication() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("forms.lock");
        let saving = lock_forms_for_stop(&path).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || tx.send(lock_forms_for_stop(&path)).unwrap());
        let early = rx.recv_timeout(std::time::Duration::from_millis(100));
        drop(saving);
        assert!(matches!(early, Err(std::sync::mpsc::RecvTimeoutError::Timeout)), "{early:?}");
        let _held = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap().unwrap();
        worker.join().unwrap();
    }

    #[test]
    fn a_newer_download_cannot_displace_the_last_usable_mapping() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let old = dir.join("5.3.2-100+++game.usmap");
        let newer = dir.join("5.3.2-200+++game.usmap");
        let bytes = [0xc4, 0x30, 0, 0, 12, 0, 0, 0, 12, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        std::fs::write(&old, bytes).unwrap();
        std::fs::write(&newer, bytes).unwrap();
        assert_eq!(compatible_mapping(dir, 150), Some(old.clone()));
        assert_eq!(compatible_mapping(dir, 200), Some(newer.clone()));
        std::fs::write(&newer, &bytes[..12]).unwrap();
        assert_eq!(compatible_mapping(dir, 200), Some(old.clone()));
        std::fs::write(&newer, bytes).unwrap();
        std::fs::write(newer.with_extension("usmap.sha1"), "wrong").unwrap();
        assert_eq!(compatible_mapping(dir, 200), Some(old));
        assert_eq!(compatible_mapping(dir, 99), None);
    }

    #[test]
    fn a_cached_webp_only_plays_live_with_its_matching_tracks() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let poster = path.join("Emote@2.webp");
        std::fs::write(&poster, b"WEBPRXD1").unwrap();
        let live = || dance_poster(path, "Emote@2", "Emote@2.webp").is_some();
        assert!(!live());
        std::fs::create_dir(path.join("Emote@2.dance")).unwrap();
        std::fs::write(path.join("Emote@2.dance/model.json"), "{}").unwrap();
        assert!(live());
        std::fs::write(&poster, b"WEBPRXD2").unwrap();
        assert!(!live());
        std::fs::create_dir(path.join("Emote@2.dance2")).unwrap();
        std::fs::write(path.join("Emote@2.dance2/model.json"), "{}").unwrap();
        assert_eq!(dance_poster(path, "Emote@2", "Emote@2.webp").as_deref(), Some("dance2:Emote@2"));
        std::fs::write(&poster, b"legacy webp").unwrap();
        assert!(!live());
    }

    #[test]
    fn sound_name_refresh_ships_with_its_hook() {
        // runtime.py reads wwise_refresh.py from the runtime folder: one without the other fails every generator start
        let hook = include_str!("preview_fixes/runtime.py");
        assert!(hook.contains("'        wwise_export(work, steps, cfg)\\n'") && hook.contains("(runtime / \"wwise_refresh.py\")"));
        assert!(include_str!("preview_fixes/wwise_refresh.py").contains("def wwise_export(work, steps, cfg):"));
        assert!(include_str!("xtra_previews.rs").contains(&format!("(\"wwise_refresh.py\", include_str!(\"preview_fixes/{}.py\"))", "wwise_refresh")));
    }

    #[test]
    fn older_look_three_previews_are_stale_and_blender_ones_never() {
        assert!(include_str!("preview_fixes/runtime.py").contains(&format!("revision = {THREE_REVISION} if draw_three")), "the stamp the kit writes");
        assert!(drawn_in_older_look(Some("character"), Some("6:1:2"), ':', 7), "old stamp");
        assert!(drawn_in_older_look(None, None, ':', 7) && drawn_in_older_look(Some("character"), Some(""), ':', 7), "missing stamp");
        assert!(!drawn_in_older_look(Some("character"), Some("7:1:2"), ':', 7), "current stamp");
        assert!(!drawn_in_older_look(Some("anim"), Some("6:1"), ':', 7) && !drawn_in_older_look(Some("error: x"), Some("7:1"), ':', 7));

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for folder in ["three", "blender"] {
            let dir = root.join(folder);
            std::fs::create_dir(&dir).unwrap();
            for name in ["Old.png", "Unlisted.png", "Now.png", "Dance.webp", "Failed.png", "Both.png", "Old@2.png", "loadout-a.png", "loadout-b.png"] {
                std::fs::write(dir.join(name), folder).unwrap();
            }
            std::fs::write(dir.join("index.json"), r#"{"Old":{"sig":"6:1","kind":"character"},"Now":{"sig":"7:1","kind":"character"},
                "Dance":{"sig":"6:1","kind":"anim"},"Failed":{"sig":"7:1","kind":"error: draw"},"Both":{"sig":"6:1","kind":"character"}}"#).unwrap();
            std::fs::write(dir.join("loadout-a.json"), r#"{"sig":"6|/Game/Mesh|Old=6:1"}"#).unwrap();
            std::fs::write(dir.join("loadout-b.json"), r#"{"sig":"7|/Game/Mesh|Now=7:1"}"#).unwrap();
        }
        std::fs::remove_file(root.join("three/Both.png")).unwrap();
        let stale = |blender| { let c = catalog(root, blender); stale_previews(root, c["files"].as_object().unwrap(), 7) };
        assert_eq!(stale(false), ["Old", "Unlisted", "loadout-a"], "Both shows its Blender preview");
        assert!(stale(true).is_empty(), "a Blender preview never redraws");
    }

    #[test]
    fn stale_work_goes_only_while_no_generator_holds_the_lock() {
        let d = tempfile::tempdir().unwrap();
        let (work, cache) = (d.path().join("work").join("mod-a"), d.path().join("cache").join("repacked"));
        std::fs::create_dir_all(&work).unwrap();
        std::fs::create_dir_all(&cache).unwrap();
        let held = std::fs::File::create(d.path().join("generator.lock")).unwrap();
        held.lock().unwrap();
        clear_stale_work(d.path());
        assert!(work.exists(), "a running generator's folder stays");
        drop(held);
        clear_stale_work(d.path());
        assert!(!work.exists() && cache.exists(), "a stale one goes, the cache stays");
    }

    #[test]
    fn renderer_families_survive_regeneration_switches_and_restarts() {
        for first in ["three", "blender"] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path();
            std::fs::write(root.join("legacy.png"), "unmarked").unwrap();
            let second = if first == "three" { "blender" } else { "three" };
            for folder in [first, second] {
                let dir = root.join(folder);
                std::fs::create_dir(&dir).unwrap();
                std::fs::write(dir.join("loadout-a.png"), folder).unwrap();
                std::fs::write(dir.join("loadout-a.json"), format!(r#"{{"covers":["{folder}"],"members":["A"]}}"#)).unwrap();
                std::fs::write(dir.join("index.json"), format!(r#"{{"Song":{{"emote_sounds":["{folder}"]}}}}"#)).unwrap();
                if folder == first {
                    std::fs::write(dir.join("loadout-a@2.png"), "form").unwrap();
                    std::fs::write(dir.join("loadout-a.vanilla.png"), "before").unwrap();
                    std::fs::write(dir.join("loadout-b.png"), "another").unwrap();
                    assert_eq!(catalog(root, second == "blender")["files"]["loadout-a"][3], first);
                }
            }
            std::fs::write(root.join("loadout-b.png"), "older").unwrap();
            let alternate = catalog(root, second == "blender");
            let chosen = &alternate["files"]["loadout-b"];
            assert_eq!(chosen[3], "blender");
            assert_eq!(root.join(chosen[0].as_str().unwrap()), if first == "blender" {
                root.join("blender/loadout-b.png")
            } else { root.join("loadout-b.png") });
            for preferred in [second, first, second] {
                let data = catalog(root, preferred == "blender");
                let files = &data["files"];
                assert_eq!(files["loadout-a"][3], preferred);
                if preferred == first { assert_eq!(files["loadout-b"][3], first); }
                assert_eq!(files["legacy"][3], "blender");
                assert_eq!(files.get("loadout-a@2").is_some(), preferred == first);
                assert_eq!(files.get("loadout-a.vanilla").is_some(), preferred == first);
                assert_eq!(data["covers"]["loadout-a"]["covers"][0], preferred);
                assert_eq!(data["audio"]["Song"][0], preferred);
                assert_eq!(std::fs::read_to_string(root.join(files["loadout-a"][0].as_str().unwrap())).unwrap(), preferred);
            }
            std::fs::write(root.join(second).join("loadout-a.png.tmp"), "interrupted").unwrap();
            std::fs::write(root.join(first).join("loadout-a.png"), "new").unwrap();
            assert_eq!(std::fs::read_to_string(root.join(second).join("loadout-a.png")).unwrap(), second);
            for dir in [root.join(first), root.join(second)] { delete_sets(&dir, &["loadout-a".to_owned()]); }
            let files = &catalog(root, false)["files"];
            assert!(files.get("loadout-a").is_none() && files.get("loadout-b").is_some());
            assert_eq!(std::fs::read_to_string(root.join("legacy.png")).unwrap(), "unmarked");
        }
    }

    #[test]
    fn renderer_rename_rolls_back_all_folders_and_restores_dance_links() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for folder in ["", "three", "blender"] {
            let dir = root.join(folder);
            std::fs::create_dir_all(dir.join("Skin.dance2")).unwrap();
            std::fs::write(dir.join("Skin.dance2/model.json"), "{}").unwrap();
            std::fs::write(dir.join("Skin.webp"), "testRXD2").unwrap();
            std::fs::write(dir.join("Skin.vanilla.png"), "before").unwrap();
        }
        std::fs::write(root.join("blender/index.json"), r#"{"New":{}}"#).unwrap();
        assert!(migrate_all(root, "Skin", "New", false).unwrap().is_none(), "a collision in one folder moves nothing anywhere");
        assert_eq!(catalog(root, false)["files"]["Skin"][2], "three:dance2:Skin");
        std::fs::write(root.join("blender/index.json"), "{}").unwrap();
        let stale = root.join("blender/New@2.png");
        std::fs::write(&stale, "keep").unwrap();
        assert!(migrate_all(root, "Skin", "New", false).unwrap().is_none());
        assert_eq!(std::fs::read_to_string(&stale).unwrap(), "keep");
        std::fs::remove_file(stale).unwrap();
        let change = migrate_all(root, "Skin", "New", false).unwrap().unwrap();
        assert_eq!(catalog(root, true)["files"]["New"][2], "blender:dance2:New");
        change.rollback();
        for folder in ["", "three", "blender"] {
            let dir = root.join(folder);
            assert!(dir.join("Skin.webp").exists() && dir.join("Skin.vanilla.png").exists());
            assert!(dir.join("Skin.dance2/model.json").exists() && !dir.join("New.webp").exists());
        }
    }

    #[test]
    fn previews_follow_a_special_rename() {
        assert_eq!(mod_key(Path::new("m/!Skin_9999999_P.pak")), "!Skin");
        assert_eq!(mod_key(Path::new("m/Skin.v2_99999999_P.pak.bak_repak")), "Skin.v2");
        assert_eq!(mod_key(Path::new("m/Skin_9_P_9999999_P.bak_repak")), "Skin");
        let d = tempfile::tempdir().unwrap();
        for f in ["Skin.png", "Skin@2.webp", "Skin.json", "Skin.3d-none.json", "Skin.v2.png", "Skins.png", "!Skin.webm", "Skin.webm"] {
            std::fs::write(d.path().join(f), "x").unwrap();
        }
        std::fs::create_dir(d.path().join("Skin.audio")).unwrap();
        std::fs::write(d.path().join("index.json"), r#"{"Skin":{"kind":"anim","form_emotes":{"Skin@2":["1026-205"]}},"Other":{}}"#).unwrap();
        migrate_key_in(d.path(), "Skin", "!Skin", false).unwrap();
        let mut names: Vec<String> = std::fs::read_dir(d.path()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into()).collect();
        names.sort();
        assert_eq!(names, ["!Skin.3d-none.json", "!Skin.audio", "!Skin.json", "!Skin.png", "!Skin.webm", "!Skin@2.webp", "Skin.v2.png", "Skin.webm", "Skins.png", "index.json"],
            "its own files move, another mod's stay, and one the new key has is never overwritten");
        let index: serde_json::Value = serde_json::from_slice(&std::fs::read(d.path().join("index.json")).unwrap()).unwrap();
        assert_eq!(index["!Skin"]["form_emotes"]["!Skin@2"][0], "1026-205");
        assert!(index.get("Skin").is_none() && index.get("Other").is_some());
    }

    #[test]
    fn shared_preview_key_copies_and_retains_old() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("Skin.png"), "img").unwrap();
        std::fs::create_dir(d.path().join("Skin.audio")).unwrap();
        std::fs::write(d.path().join("Skin.audio").join("1026-205.wav"), "wav").unwrap();
        std::fs::write(d.path().join("index.json"), r#"{"Skin":{"kind":"anim","form_emotes":{"Skin@2":["1026-205"]}}}"#).unwrap();
        let m = migrate_key_in(d.path(), "Skin", "!Skin", true).unwrap().unwrap();
        assert!(d.path().join("Skin.png").exists() && d.path().join("!Skin.png").exists(), "old and new preview both exist");
        assert!(d.path().join("Skin.audio").join("1026-205.wav").exists() && d.path().join("!Skin.audio").join("1026-205.wav").exists(), "audio dir copied");
        let cat: serde_json::Value = serde_json::from_slice(&std::fs::read(d.path().join("index.json")).unwrap()).unwrap();
        assert!(cat.get("Skin").is_some() && cat.get("!Skin").is_some(), "both catalog entries kept");
        assert_eq!(cat["!Skin"]["form_emotes"]["!Skin@2"][0], "1026-205");
        m.rollback();
        assert!(d.path().join("Skin.png").exists() && !d.path().join("!Skin.png").exists(), "rollback removes copied preview");
        assert!(!d.path().join("!Skin.audio").exists(), "rollback removes copied audio dir");
        let cat_after: serde_json::Value = serde_json::from_slice(&std::fs::read(d.path().join("index.json")).unwrap()).unwrap();
        assert!(cat_after.get("Skin").is_some() && cat_after.get("!Skin").is_none(), "rollback restores catalog");
    }

    #[test]
    fn index_mod_never_renames_shared_catalog_and_dest_index_blocks_moves() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("index.png"), "x").unwrap();
        std::fs::write(d.path().join("index.json"), r#"{"index":{"kind":"skin"},"Other":{}}"#).unwrap();
        migrate_key_in(d.path(), "index", "!index", false).unwrap();
        assert!(d.path().join("index.json").exists(), "shared index.json must stay in place");
        assert!(!d.path().join("!index.json").exists(), "index.pak must never rename index.json");
        assert!(d.path().join("!index.png").exists(), "the mod's own preview still moves");
        let cat: serde_json::Value = serde_json::from_slice(&std::fs::read(d.path().join("index.json")).unwrap()).unwrap();
        assert!(cat.get("!index").is_some() && cat.get("index").is_none() && cat.get("Other").is_some());

        let d2 = tempfile::tempdir().unwrap();
        std::fs::write(d2.path().join("Skin.png"), "x").unwrap();
        std::fs::write(d2.path().join("index.json"), r#"{"Skin":{},"!Skin":{}}"#).unwrap();
        assert!(migrate_key_in(d2.path(), "Skin", "!Skin", false).unwrap().is_none(), "a lone mod's priority change still goes ahead");
        assert!(d2.path().join("Skin.png").exists() && !d2.path().join("!Skin.png").exists(), "existing dest index entry prevents moving asset files");

        // a second copy made Special while the first copy's previews already sit at !Skin
        let d3 = tempfile::tempdir().unwrap();
        for f in ["Skin.png", "!Skin.png"] { std::fs::write(d3.path().join(f), f).unwrap(); }
        assert!(migrate_key_in(d3.path(), "Skin", "!Skin", true).unwrap().is_none());
        assert_eq!(std::fs::read_to_string(d3.path().join("!Skin.png")).unwrap(), "!Skin.png", "the other copy's preview stays");
    }

    #[test]
    fn keys_stay_inside_the_folder() {
        assert!(valid_key("bp-8bit_bp+matSwap_outline_noPG_v3"));
        assert!(!valid_key("..\\state"));
        assert!(!valid_key("C:evil"));
        assert!(!valid_key("a/b"));
        assert!(!valid_key(""));
    }

    #[test]
    fn the_newer_of_png_and_webp_is_the_preview() {
        let dir = std::env::temp_dir().join(format!("previews-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = |dir: &std::path::Path| newest_previews(dir).remove("A").map(|(_, _, n)| n);
        assert!(file(&dir).is_none());
        std::fs::write(dir.join("A.png"), b"png").unwrap();
        assert_eq!(file(&dir).unwrap(), "A.png");
        let webp = dir.join("A.webp");
        std::fs::write(&webp, b"webp").unwrap();
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        std::fs::File::options().write(true).open(&webp).unwrap().set_modified(later).unwrap();
        assert_eq!(file(&dir).unwrap(), "A.webp");
        std::fs::write(dir.join("B.webm"), b"webm").unwrap();
        assert_eq!(newest_previews(&dir).len(), 2, "one entry per key");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// compares the old listing with newest_previews on the real folder; same answer, run by hand with --ignored
    #[test]
    #[ignore]
    fn preview_index_bench() {
        let dir = previews_dir();
        let t = std::time::Instant::now();
        let old: std::collections::BTreeMap<String, String> = list_mod_previews().into_iter().filter_map(|key| {
            let p = PREVIEW_EXTS.iter().map(|x| dir.join(format!("{key}{x}")))
                .filter_map(|p| Some((std::fs::metadata(&p).ok()?.modified().ok()?, p))).max_by_key(|(t, _)| *t)?.1;
            Some((key, p.file_name()?.to_string_lossy().to_string()))
        }).collect();
        let old_s = t.elapsed().as_secs_f32();
        let t = std::time::Instant::now();
        let new: std::collections::BTreeMap<String, String> = newest_previews(&dir).into_iter().map(|(k, (_, _, n))| (k, n)).collect();
        println!("[preview index timing] {} keys: old {:.4} s, one pass {:.4} s", new.len(), old_s, t.elapsed().as_secs_f32());
        assert_eq!(old, new);
    }

    #[test]
    fn the_kit_has_one_owner_at_a_time() {
        let _one = OWNER_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let hold = reserve("kit").unwrap();
        assert_eq!(reserve("previews").err(), Some("kit"));
        assert_eq!(reserve("doctor").err(), Some("kit"));
        drop(hold);
        let hold = reserve("previews").unwrap();
        assert_eq!(reserve("previews").err(), Some("previews"));
        drop(hold);
        // A panic while holding it still frees it
        let r = std::panic::catch_unwind(|| { let _h = reserve("doctor").unwrap(); panic!("boom") });
        assert!(r.is_err());
        drop(reserve("kit").expect("free again after the panic"));
        // A worker that fails to start (the hold moves into it and drops with it)
        let hold = reserve("previews").unwrap();
        std::thread::spawn(move || { let _hold = hold; }).join().unwrap();
        drop(reserve("previews").expect("free once the worker ended"));
    }

    #[test]
    fn doctor_answers_are_read() {
        let v = doctor_line("# a note\nDOCTOR {\"ok\": false, \"problems\": [\"Blender was not found.\"]}\r\n").unwrap();
        assert_eq!((v["ok"].as_bool(), v["problems"][0].as_str()), (Some(false), Some("Blender was not found.")));
        assert!(doctor_line("PREVIEW_BUSY").is_none());
    }

    #[test]
    fn draw_messages_that_go_on_to_the_generator() {
        assert!(relays("[384,0,\"AAAA\"]"));
        assert!(relays("{\"still\":true}"));
        assert!(!relays("{\"camera\":null,\"savedPoster\":true,\"hasEffects\":true}"));
        assert!(!relays("{\"error\":\"Three.js could not draw the preview.\"}"));
        assert!(!relays("null"));
    }

    #[test]
    fn generator_lines_become_events() {
        let k = |s: &str| Some(s.to_string());
        assert_eq!(parse_line("PREVIEW_BUSY"), Some(("mod-previews-busy", None)));
        assert_eq!(parse_line("PREVIEW_BUSY\r"), Some(("mod-previews-busy", None)));
        assert_eq!(parse_line("PREVIEW_FAIL loadout-1"), Some(("mod-preview-failed", k("loadout-1"))));
        assert_eq!(parse_line("PREVIEW_NONE A"), Some(("mod-preview-none", k("A"))));
        assert_eq!(parse_line("PREVIEW_WARN loadout-1"), Some(("mod-preview-warn", k("loadout-1"))));
        assert_eq!(parse_line("PREVIEW_IN A"), Some(("mod-preview-in", k("A"))));
        assert_eq!(parse_line("PREVIEW_STAGE render"), Some(("mod-preview-stage", k("render"))));
        assert_eq!(parse_line("PREVIEW A_v2\r"), Some(("mod-preview-ready", k("A_v2"))));
        assert_eq!(parse_line("# A: character (12 s)"), None);
    }

    #[test]
    fn emote_ids_stay_in_their_folder() {
        assert!(valid_emote("1026-205") && valid_emote("9999-297"));
        assert!(!valid_emote("../x-205") && !valid_emote("1026205") && !valid_emote("1026-20a") && !valid_emote("1026-2050"));
    }

    #[test]
    fn preview_draw_bytes_are_validated_and_effects_cataloged() {
        let tmp = tempfile::tempdir().unwrap();
        let work = tmp.path().join("work");
        let key = "draw-0123456789abcdef0123456789abcdef";
        std::fs::create_dir_all(work.join(format!("{key}.3d"))).unwrap();
        assert!(write_preview_draw_bytes(&work, key, "poster.png", b"\x89PNG").is_ok());
        assert!(write_preview_draw_bytes(&work, key, "effects.webm", b"\x1a\x45\xdf\xa3").is_ok());
        assert!(write_preview_draw_bytes(&work, key, "evil.txt", b"x").is_err());
        assert!(write_preview_draw_bytes(&work, "../bad", "poster.png", b"x").is_err());
        assert!(write_preview_draw_bytes(&work, "draw-short", "poster.png", b"x").is_err());
        assert!(write_preview_draw_bytes(&work, key, "poster.png", b"").is_err());

        let root = tmp.path().join("previews");
        let three = root.join("three");
        std::fs::create_dir_all(&three).unwrap();
        std::fs::write(three.join("Glow.png"), b"png").unwrap();
        std::fs::write(three.join("Glow.effects.webm"), b"webm").unwrap();
        std::fs::write(three.join("Ko.webm"), b"ko").unwrap();
        let cat = catalog(&root, false);
        assert!(cat["files"].get("Glow").is_some());
        assert!(cat["files"].get("Glow.effects").is_none(), "effects.webm must not create a separate preview key");
        assert!(cat["files"].get("Ko").is_some());
        assert_eq!(cat["effects"]["Glow"][0], "three\\Glow.effects.webm");
        assert!(cat["effects"].get("Ko").is_none());
    }
}
