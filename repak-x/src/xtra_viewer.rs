//! repakxtra: Rotate in 3D and the texture check, both run by the preview kit (kit 19 and newer) under the same reservation as previews
//! --viewer writes previews\\<key>.3d\\ (model.glb, Materials, tex, textures.json, idle.json, idle.bin, props.json). --texcheck writes previews\\texcheck.json

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, State};

use crate::xtra_previews::{app_usmap, busy_text, generator_command, log_generator, previews_dir, reserve, valid_key};

/// a file of a viewer export, a relative path of plain names, so it never leaves that folder
fn viewer_path(key: &str, file: &str) -> Option<PathBuf> {
    let plain = |p: &str| !p.is_empty() && p != "." && p != ".." && p.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c));
    if let Some(name) = key.strip_prefix("draw:") {
        let id = name.strip_prefix("draw-")?;
        return (id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit()) && file.split('/').all(plain))
            .then(|| previews_dir().join("work/work").join(format!("{name}.3d")).join(file));
    }
    let (dir, key) = match key.split_once(':') {
        Some((engine @ ("three" | "blender"), rest)) if rest.starts_with("dance:") || rest.starts_with("dance2:") =>
            (previews_dir().join(engine), rest),
        _ => (previews_dir(), key),
    };
    let (name, ext) = match key.split_once(':') {
        Some(("dance", name)) => (name, "dance"),
        Some(("dance2", name)) => (name, "dance2"),
        _ => (key, "3d"),
    };
    (valid_key(name) && file.split('/').all(plain)).then(|| dir.join(format!("{name}.{ext}")).join(file.replace('/', "\\")))
}

/// a file lives in its own export folder, or in the shared 3d-base folder that mods on one mesh share
fn viewer_file(key: &str, file: &str) -> Option<PathBuf> {
    let own = viewer_path(key, file)?;
    if own.is_file() || file == "model.json" {
        return Some(own);
    }
    let model_path = viewer_path(key, "model.json")?;
    let base = cached_model_base(&model_path)?;
    let base_dir = if key.starts_with("draw:") { previews_dir() }
        else { model_path.parent()?.parent()?.to_path_buf() };
    Some(base_dir.join("3d-base").join(base).join(file.replace('/', "\\")))
}

fn cached_model_base(model_path: &std::path::Path) -> Option<String> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, (u128, Option<String>)>>> = OnceLock::new();
    let mtime = std::fs::metadata(model_path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let map = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = map.lock() {
        if let Some((cached_mtime, cached_base)) = guard.get(model_path) {
            if *cached_mtime == mtime && mtime != 0 {
                return cached_base.clone();
            }
        }
    }
    let model: serde_json::Value = serde_json::from_slice(&std::fs::read(model_path).ok()?).ok()?;
    let base = base_of(&model).map(str::to_string);
    if let Ok(mut guard) = map.lock() {
        if guard.len() > 512 {
            guard.clear();
        }
        guard.insert(model_path.to_path_buf(), (mtime, base.clone()));
    }
    base
}

/// model.json's base must be a kit base key (16 hex digits), so it never names a path outside 3d-base
/// Whether a glb names a slot's material None (the export could not load it). It reads only the JSON chunk, a few hundred KB, not up to 30 MB
fn glb_has_unnamed_slot(glb: &std::path::Path) -> bool {
    use std::io::Read;
    let Ok(mut f) = std::fs::File::open(glb) else { return false };
    let mut head = [0u8; 20];
    if f.read_exact(&mut head).is_err() {
        return false;
    }
    let n = u32::from_le_bytes([head[12], head[13], head[14], head[15]]) as usize;
    let mut chunk = vec![0u8; n.min(64 << 20)];
    if f.read_exact(&mut chunk).is_err() {
        return false;
    }
    let Ok(json) = serde_json::from_slice::<serde_json::Value>(&chunk) else { return false };
    json["materials"].as_array().is_some_and(|m| m.iter().any(|m| m["name"].as_str().unwrap_or("None") == "None"))
}

fn base_of(model: &serde_json::Value) -> Option<&str> {
    model["base"].as_str().filter(|b| b.len() == 16 && b.bytes().all(|c| c.is_ascii_hexdigit()))
}

/// One file of a mod's (or loadout's) 3D export, as bytes (parsed in memory and decoded as ImageBitmaps, so no new CSP source).
#[tauri::command(async)]
pub fn get_viewer_file(key: String, file: String) -> Result<tauri::ipc::Response, String> {
    let path = viewer_file(&key, &file).ok_or_else(|| format!("Invalid viewer file: {key} {file}"))?;
    if file == "model.json" && !key.contains(':') {
        // the viewer reads this first: the export counts as opened now (prune_exports keeps the latest opened)
        let _ = std::fs::write(path.with_file_name("used"), b"");
    }
    std::fs::read(path).map(tauri::ipc::Response::new).map_err(|e| e.to_string())
}

/// the 24 most recently opened 3D exports stay on disk (one is 10 to 100 MB), since fewer made every loadout's export again
/// An export past the cap is made again in 10 to 60 s when opened. The shared 3d-base parts stay while a kept export uses them
const KEEP_EXPORTS: usize = 24;
/// How many Default skin exports (default-<mesh>.3d) stay on disk beside them, the ones opened last.
const KEEP_DEFAULTS: usize = 12;

/// Of these exports (folder name, last opened), the ones past the `keep` opened last.
fn past_keep(mut rows: Vec<(String, std::time::SystemTime)>, keep: usize) -> Vec<String> {
    rows.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    rows.into_iter().skip(keep).map(|r| r.0).collect()
}

/// after an export is made, deletes the exports opened longest ago beyond the cap (never the one just made), then the shared bases none uses
fn prune_exports(current: &str) {
    let dir = previews_dir();
    let exports = || -> Vec<PathBuf> {
        std::fs::read_dir(&dir).map(|r| r.flatten().map(|e| e.path()).filter(|p| p.is_dir() && p.extension().is_some_and(|x| x == "3d")).collect()).unwrap_or_default()
    };
    let rows: Vec<(String, std::time::SystemTime)> = exports().into_iter().filter(|p| p.file_stem().is_some_and(|n| n != current)).map(|p| {
        let used = std::fs::metadata(p.join("used")).or_else(|_| std::fs::metadata(p.join("model.json"))).and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
        (p.file_name().unwrap_or_default().to_string_lossy().to_string(), used)
    }).collect();
    // the game's default skins get their own cap, so a default never pushes a mod out of the mods' cap
    let (defaults, mods): (Vec<_>, Vec<_>) = rows.into_iter().partition(|r| r.0.starts_with("default-"));
    for name in past_keep(mods, KEEP_EXPORTS - 1).into_iter().chain(past_keep(defaults, KEEP_DEFAULTS - 1)) {
        let _ = std::fs::remove_dir_all(dir.join(name));
    }
    let live: std::collections::HashSet<String> = exports().iter().filter_map(|p| {
        let model: serde_json::Value = serde_json::from_slice(&std::fs::read(p.join("model.json")).ok()?).ok()?;
        base_of(&model).map(str::to_string)
    }).collect();
    for base in std::fs::read_dir(dir.join("3d-base")).into_iter().flatten().flatten() {
        if base.path().is_dir() && !live.contains(&base.file_name().to_string_lossy().to_string()) {
            let _ = std::fs::remove_dir_all(base.path());
        }
    }
}

/// made again when its physics.json is missing or older than v 2 (the KawaiiPhysics chains)
/// A Spider-Man export whose idle hangs him upside down is made again with kit 21 or newer, which picks a standing idle. An older kit would make the same one
fn hangs(model: &serde_json::Value) -> bool {
    crate::xtra_previews::reader_version().is_some_and(|v| v >= 21) && hangs_upside_down(model)
}
fn hangs_upside_down(model: &serde_json::Value) -> bool {
    model["target"].as_str().is_some_and(|t| t.contains("/Characters/1036/")) && model["idle"]["anim"].as_str().is_some_and(|a| a.ends_with("/Lobby_Stand_Idle"))
}

fn physics_current(export: &Path) -> bool {
    std::fs::read(export.join("physics.json")).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()).is_some_and(|p| p["v"].as_u64().unwrap_or(0) >= 3)
}

/// Whether its lobby lamps are in candelas. An export from before that reads some hundreds of times too bright.
fn lamps_current(export: &Path) -> bool {
    let rig = crate::xtra_previews::read_json(&export.join("rig.json"));
    rig.as_array().is_none_or(|lights| lights.iter().all(|l| l["kind"] != "spot" || l["unit"] == "cd"))
}

/// A file's length and its time in ns.
fn look(p: &Path) -> (Option<u64>, Option<u64>) {
    let m = std::fs::metadata(p).ok();
    let t = m.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos() as u64);
    (m.map(|m| m.len()), t)
}

/// the mod files an export was made from, each with its .utoc and .ucas, so a renamed, edited, or changed loadout reads as stale
fn stamp_of(paths: &[String]) -> serde_json::Value {
    let mut rows: Vec<serde_json::Value> = paths.iter().map(|p| {
        let k = crate::xtra_bundle::base(Path::new(p)).to_string_lossy().to_lowercase().replace('/', "\\");
        let [pak, utoc, ucas] = [PathBuf::from(p), crate::xtra_bundle::companion(Path::new(p), "utoc"), crate::xtra_bundle::companion(Path::new(p), "ucas")].map(|p| look(&p));
        serde_json::json!([k, pak.0, pak.1, utoc.0, utoc.1, ucas.0, ucas.1])
    }).collect();
    rows.sort_by_key(|r| r[0].as_str().unwrap_or_default().to_string());
    serde_json::Value::Array(rows)
}

/// Whether the answer stamped at `stamp` is of these files as they are now. An older stamp has no .utoc and .ucas in it: it counts when neither is newer than it, and is written again with them.
fn made_from(stamp: &Path, paths: &[String]) -> bool {
    let Some(was) = std::fs::read(stamp).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()) else { return false };
    let now = stamp_of(paths);
    if was == now {
        return true;
    }
    let (rows, at) = (now.as_array().map_or(&[][..], Vec::as_slice), look(stamp).1);
    let before = serde_json::Value::Array(rows.iter().map(|r| serde_json::json!([r[0], r[1], r[2]])).collect());
    let same = was == before && rows.iter().all(|r| [&r[4], &r[6]].iter().all(|t| t.is_null() || t.as_u64() <= at));
    if same {
        let _ = std::fs::write(stamp, now.to_string());
    }
    same
}

/// ready (made from exactly these paths as they are now. With no paths, any export), stale (they changed since), or missing
/// overridden (the game's own mesh wins: the kit's index.json or a loadout's <key>.json), none (no character: a VFX, UI, sound or animation mod)
#[tauri::command(async)]
pub fn viewer_state(key: String, paths: Vec<String>) -> &'static str {
    state_in(&previews_dir(), &Indexes::default(), &key, &paths)
}

/// One mod or loadout to ask about. fits: its types alone allow a model, so only "none" rules it out
#[derive(serde::Deserialize)]
pub struct Asked {
    key: String,
    paths: Vec<String>,
    fits: bool,
}

/// whether any of these has a model to turn, in one request: the renderers' indexes are read once, and it stops at the first yes
#[tauri::command(async)]
pub fn viewer_any(asked: Vec<Asked>) -> bool {
    any_in(&previews_dir(), &asked)
}

fn any_in(dir: &Path, asked: &[Asked]) -> bool {
    let indexes = Indexes::default();
    asked.iter().any(|a| match state_in(dir, &indexes, &a.key, &a.paths) {
        "ready" | "stale" | "character" => true,
        "none" => false,
        _ => a.fits,
    })
}

const RENDERERS: [&str; 3] = ["three", "", "blender"];
/// Each renderer's index.json, read when first needed and kept for one request.
type Indexes = [std::cell::OnceCell<serde_json::Value>; RENDERERS.len()];

fn state_in(dir: &Path, indexes: &Indexes, key: &str, paths: &[String]) -> &'static str {
    if !valid_key(key) {
        return "missing";
    }
    let read = |p: PathBuf| crate::xtra_previews::read_json(&p);
    let export = dir.join(format!("{key}.3d"));
    if export.join("model.json").is_file() {
        // kit 20: the skin's shared part it reads can be gone (the kit removes bases from an older game build): made again
        let model = read(export.join("model.json"));
        let base_gone = base_of(&model).is_some_and(|b| !dir.join("3d-base").join(b).join("model.glb").is_file());
        // v3 includes inherited texture files as well as the master's numeric defaults.
        let old = model["v"].as_u64().unwrap_or(1) < 3;
        // made again once when a glb slot is unnamed (the kit names such slots in slots.json), or when a lobby model predates the kit's physics
        // Physics v 2 adds KawaiiPhysics chains, v 3 adds additive pose assets and how far a chain lags a turn.
        let no_physics = model["lobby"] == true && !physics_current(&export);
        let unnamed = || !export.join("slots.json").is_file() && glb_has_unnamed_slot(&export.join("model.glb")); // last: it reads the file
        return if !base_gone && !old && !no_physics && lamps_current(&export) && !hangs(&model) && !unnamed() && (paths.is_empty() || made_from(&export.join("stamp.json"), paths)) { "ready" } else { "stale" };
    }
    let none = dir.join(format!("{key}.3d-none.json"));
    if none.is_file() && (paths.is_empty() || made_from(&none, paths)) {
        return "none";
    }
    // each renderer keeps its own catalog: the first one that knows this key answers
    let folders = RENDERERS.map(|f| dir.join(f));
    let kind = folders.iter().zip(indexes).find_map(|(d, index)| index.get_or_init(|| read(d.join("index.json")))[key]["kind"].as_str().map(str::to_string)).unwrap_or_default();
    let record = folders.iter().map(|d| read(d.join(format!("{key}.json")))).find(|r| !r.is_null()).unwrap_or_default();
    if kind == "overridden" || record["overridden"] == true {
        return "overridden";
    }
    // the kit already found this mod is no character (or has nothing to show): no 3D either
    if matches!(kind.as_str(), "none" | "vfx" | "ui" | "sound" | "anim") {
        return "none";
    }
    // the kit found a character it changes (a mod's preview kind, or a loadout preview's target mesh): none made yet
    if kind == "character" || record["target"].is_string() {
        return "character";
    }
    "missing"
}

/// runs the kit (--viewer or --texcheck) for these mods, sending its output lines as they come, while its notes and errors go to the Logs
/// Err when the reservation is taken, the kit is missing, or it did not start. wanted is asked until the texture check has the kit
fn run_kit(who: &'static str, extra: &str, jobs: &[(String, String)], set: Option<&str>, more: &[&str], paks: Option<PathBuf>, wanted: &dyn Fn() -> bool, mut line: impl FnMut(&str)) -> Result<bool, String> {
    if let Some(bad) = jobs.iter().map(|(_, k)| k.as_str()).chain(set).find(|k| !valid_key(k)) {
        return Err(format!("Invalid preview key: {bad}"));
    }
    let _hold = if who == "texcheck" { reserve_texcheck(wanted) } else { reserve_waiting(who) }.map_err(|busy| {
        if who == "texcheck" && wanted() && crate::xtra_vfx::xtra_vfx_lock().is_some() { crate::xtra_vfx::note_stopped(); }
        busy_text(busy)
    })?;
    if who == "texcheck" && !wanted() {
        // (one left over from a Pause that a Resume ended since says nothing about the resumed run)
        if crate::xtra_vfx::held() {
            crate::xtra_vfx::note_stopped();
        }
        return Err("The mod scan is paused".into());
    }
    if who == "texcheck" && crate::xtra_vfx::xtra_vfx_lock().is_some() {
        crate::xtra_vfx::note_stopped();
        return Err("Mod update in progress".into());
    }
    let mut cmd = generator_command(paks.clone(), false)?;
    cmd.arg("--out").arg(previews_dir()).arg(extra);
    let mut dirs: Vec<&String> = jobs.iter().map(|(d, _)| d).collect();
    dirs.sort();
    dirs.dedup();
    for d in dirs {
        cmd.arg("--mods").arg(d);
    }
    for (_, k) in jobs {
        cmd.arg("--key").arg(k);
    }
    if let Some(s) = set {
        cmd.arg("--set").arg(s);
    }
    if who == "texcheck" {
        cmd.arg("--force").env("REPAKXTRA_NO_TEXTURES", more.first().copied().unwrap_or("{}"));
        cmd.env("REPAKXTRA_TEXTURE_KEYS", more.get(1).copied().unwrap_or("{}"));
    } else {
        cmd.args(more);
    }
    if app_usmap().is_none() {
        let _ = tauri::async_runtime::block_on(crate::vfx_updater::commands::vfx_check_usmap_update(false));
    }
    crate::xtra_previews::prepare_reader(&mut cmd).map_err(|e| e.to_string())?;
    // answers a 3D view until it ends. The texture check asks for what only the kit's reader knows
    let _reader = if who == "texcheck" { None } else { crate::xtra_preview_read::for_run(&mut cmd, paks) };

    let mut child = cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("The preview reader did not start: {e}"))?;
    let logger = child.stderr.take().map(|err| std::thread::spawn(move || log_generator(err, None)));
    if let Some(out) = child.stdout.take() {
        for l in BufReader::new(out).lines().map_while(Result::ok) {
            if who == "texcheck" { crate::xtra_previews::signal_texture_stop(); }
            line(l.trim_end());
        }
    }
    let ok = child.wait().map(|s| s.success()).unwrap_or(false);
    if let Some(l) = logger {
        let _ = l.join();
    }
    Ok(ok)
}

/// waits out a background texture check or 3D export, so a click starts after it. Other holders are answered at once
pub(crate) fn reserve_waiting(who: &'static str) -> Result<crate::xtra_previews::Hold, &'static str> {
    use std::sync::atomic::Ordering;
    // a background prepare gets the kit now or not at all: never ahead of a waiting click, never stopping a texture check
    if who == "prepare" || who == "redraw" {
        return if WAITERS.load(Ordering::SeqCst) > 0 { Err(who) } else { crate::xtra_previews::reserve(who) };
    }
    // someone else (a click) is waiting: the texture check steps aside instead of taking its next batch first
    if who == "texcheck" && WAITERS.load(Ordering::SeqCst) > 0 {
        return Err("texcheck");
    }
    WAITERS.fetch_add(usize::from(who != "texcheck"), Ordering::SeqCst);
    struct Done(bool);
    impl Drop for Done {
        fn drop(&mut self) {
            if self.0 {
                WAITERS.fetch_sub(1, Ordering::SeqCst);
            }
        }
    }
    let _done = Done(who != "texcheck");
    let until = std::time::Instant::now() + std::time::Duration::from_secs(180);
    let stop = previews_dir().join("cancel");
    let mut stopped = false;
    loop {
        match reserve(who) {
            Err("texcheck") if who != "texcheck" && std::time::Instant::now() < until => {
                if !stopped {
                    stopped = std::fs::write(&stop, b"").is_ok();
                }
                crate::xtra_previews::wait_freed(std::time::Duration::from_millis(200))
            }
            // a click waits its turn behind the default skin's background export, and ends a background redraw (its old preview stays)
            Err(busy @ ("viewer" | "prepare" | "redraw")) if who != "texcheck" && std::time::Instant::now() < until => {
                if busy == "redraw" && !stopped {
                    stopped = crate::xtra_previews::cancel_mod_previews().is_ok();
                }
                crate::xtra_previews::wait_freed(std::time::Duration::from_millis(200))
            }
            other => {
                if stopped {
                    let _ = std::fs::remove_file(&stop); // only the Stop this click wrote, before its own run starts
                }
                return other;
            }
        }
    }
}

/// a paused texture check's kit ends its current mod, and a click that comes meanwhile goes first
/// It waits out the launch's reader warm-up ("prepare"): the scan's check stopped for good when it met one
fn reserve_texcheck(wanted: &dyn Fn() -> bool) -> Result<crate::xtra_previews::Hold, &'static str> {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(180);
    loop {
        if WAITERS.load(std::sync::atomic::Ordering::SeqCst) > 0 {
            return Err("texcheck");
        }
        match reserve("texcheck") {
            Err("texcheck" | "redraw" | "prepare") if wanted() && std::time::Instant::now() < until => crate::xtra_previews::wait_freed(std::time::Duration::from_millis(200)),
            other => return other,
        }
    }
}

/// Clicks (Rotate in 3D, Generate preview) waiting for the reservation right now (reserve_waiting).
static WAITERS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn paks_of(state: &State<'_, Arc<Mutex<crate::AppState>>>) -> Option<PathBuf> {
    state.lock().unwrap().game_path.parent().map(Path::to_path_buf)
}

/// makes the 3D export and returns ready, none (nothing to show in 3D), overridden (the game's own mesh wins) or failed (the error is in Logs)
/// Its steps come as mod-viewer-stage events. Err when busy or without a kit, said plainly
#[tauri::command]
pub async fn generate_mod_viewer(app: AppHandle, paths: Vec<String>, set: Option<String>, blender: Option<bool>, state: State<'_, Arc<Mutex<crate::AppState>>>) -> Result<String, String> {
    let jobs = jobs_of(&paths);
    let paks = paks_of(&state);
    tauri::async_runtime::spawn_blocking(move || {
        let mut result = "failed";
        let stamp = stamp_of(&paths).to_string(); // before the kit reads them: one replaced meanwhile makes the export stale
        let key = set.clone().or_else(|| jobs.first().map(|(_, k)| k.clone())).unwrap_or_default();
        run_kit("viewer", "--viewer", &jobs, set.as_deref(), &[], paks, &|| true, |l| {
            if let Some(step) = l.strip_prefix("PREVIEW_STAGE ") {
                let _ = app.emit("mod-viewer-stage", step.trim().to_string());
            } else if l.starts_with("VIEWER_OVERRIDDEN ") {
                result = "overridden";
            } else if l.starts_with("VIEWER_NONE ") {
                result = if result == "overridden" { result } else { "none" };
            } else if l.starts_with("VIEWER_FAIL ") {
                result = "failed";
            } else if l.starts_with("VIEWER ") {
                result = "ready";
            }
        })?;
        let none = previews_dir().join(format!("{key}.3d-none.json"));
        if result == "ready" {
            let _ = std::fs::write(previews_dir().join(format!("{key}.3d")).join("stamp.json"), stamp);
            let _ = std::fs::remove_file(none);
            prune_exports(&key);
        } else if result == "none" {
            let _ = std::fs::write(none, stamp);
            // a skin table swap draws no mesh of its own, but its preview found the game skin it puts on: that one
            let folders = if blender == Some(true) { ["blender", "", "three"] } else { ["three", "", "blender"] };
            for folder in folders {
                let index: serde_json::Value = std::fs::read(previews_dir().join(folder).join("index.json")).ok()
                    .and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
                if let Some(t) = jobs.iter().find_map(|(_, k)| index[k]["vanilla_target"].as_str()) {
                    return Ok(format!("skin:{t}"));
                }
            }
        }
        Ok(result.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// unpacks an encrypted mod and starts the exporter ahead of the click, so Rotate in 3D takes 8 s instead of 20 to 24
/// Quiet: when the kit is busy or missing, nothing is prepared and the click works as before
#[tauri::command]
pub async fn prepare_mod_viewer(paths: Vec<String>, set: Option<String>, state: State<'_, Arc<Mutex<crate::AppState>>>) -> Result<(), String> {
    if crate::is_game_process_running() {
        return Ok(()); // the game needs the memory more
    }
    let jobs = jobs_of(&paths);
    let paks = paks_of(&state);
    tauri::async_runtime::spawn_blocking(move || {
        let _ = run_kit("prepare", "--viewer", &jobs, set.as_deref(), &["--prepare"], paks, &|| true, |_| {});
    })
    .await
    .map_err(|e| e.to_string())
}

/// exports the game's own skin of a mesh once, as default-<mesh>.3d; a model.json older than v3 is made again
#[tauri::command]
pub async fn generate_default_viewer(app: AppHandle, target: String, state: State<'_, Arc<Mutex<crate::AppState>>>) -> Result<String, String> {
    let name = target.rsplit('/').next().unwrap_or_default().to_string();
    if !target.starts_with("/Game/Marvel/Characters/") || name.is_empty() || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
        return Err("This model has no default skin to show.".into());
    }
    let key = format!("default-{name}");
    let model: serde_json::Value = std::fs::read(previews_dir().join(format!("{key}.3d")).join("model.json")).ok()
        .and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let has_physics = model["lobby"] != true || physics_current(&previews_dir().join(format!("{key}.3d")));
    if model["v"].as_u64().unwrap_or(0) >= 3 && has_physics && lamps_current(&previews_dir().join(format!("{key}.3d"))) && !hangs(&model) {
        let _ = std::fs::write(previews_dir().join(format!("{key}.3d")).join("used"), b""); // opened now: prune keeps it
        return Ok(key);
    }
    let paks = paks_of(&state);
    tauri::async_runtime::spawn_blocking(move || {
        let mut made = false;
        run_kit("viewer", "--viewer", &[], Some(&key), &["--target", &target], paks, &|| true, |l| {
            if let Some(step) = l.strip_prefix("PREVIEW_STAGE ") {
                let _ = app.emit("mod-viewer-stage", step.trim().to_string());
            } else if l.starts_with("VIEWER ") {
                made = true;
            }
        })?;
        if made {
            prune_exports(&key);
        }
        if made { Ok(key) } else { Err("The default skin could not be exported. The full error is in Logs.".into()) }
    })
    .await
    .map_err(|e| e.to_string())?
}

// A key can contain spaces or braces. Only the trailing JSON separates it from the result.
fn texture_answer(line: &str) -> Option<(&str, bool)> {
    if let Some(key) = line.strip_prefix("TEXCHECK_FAIL ") {
        return Some((key, false));
    }
    let data = line.strip_prefix("TEXCHECK ")?;
    data.match_indices(" {").find_map(|(at, _)| {
        let result = serde_json::from_str::<serde_json::Value>(data.get(at + 1..)?).ok()?;
        Some((data.get(..at)?, result["unreadable"].as_array().is_some_and(|a| !a.is_empty())))
    })
}

// A display name can repeat across folders and priorities, so give the kit a filename-safe key per index.
pub(crate) fn texture_key(path: &Path) -> String {
    use sha2::{Digest, Sha256};
    format!("tc-{:x}", Sha256::digest(utoc_of(path).to_string_lossy().as_bytes()))
}

fn texture_id(path: &Path, game: &str, reader: &str) -> Option<String> {
    let utoc = utoc_of(path);
    Some(id_of(&utoc, &crate::xtra_vfx::files_id(&utoc)?, game, reader))
}

fn id_of(utoc: &Path, files: &str, game: &str, reader: &str) -> String {
    format!("{}|{files}|{game}|{reader}", utoc.display())
}

// Cue4Export checks only packages whose basename starts with T_. Demand both indexes and every name.
fn no_texture_names(files: &[String], toc: Option<usize>, partial: bool) -> bool {
    !partial && toc.is_some_and(|n| n > 0 && n <= files.len()) && files.iter().all(|f| {
        let name = f.rsplit(['/', '\\']).next().unwrap_or_default();
        !name.is_empty() && !f.contains("<unknown:") && !name.as_bytes().get(..2).is_some_and(|p| p.eq_ignore_ascii_case(b"T_"))
    })
}

fn without_textures<'a>(path: &'a Path, state: &Mutex<crate::AppState>) -> Option<(&'a str, Vec<(u64, u64)>)> {
    let stamps = crate::mod_fingerprint_for(path, &utoc_of(path));
    let mut parts = Vec::new();
    for part in stamps {
        let (at, len) = part?;
        parts.push((len, u64::try_from(at.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos()).ok()?));
    }
    let locked = state.lock().ok()?;
    let (before, d) = locked.mod_details_cache.get(path)?;
    if before != &stamps || !d.is_iostore || !no_texture_names(&d.files, d.utoc_files, d.files_partial || d.unlisted) { return None; }
    Some((path.to_str()?, parts))
}

// A failed kit read leaves the old entry intact, so a warning needs a matching positive answer.
#[derive(serde::Serialize, serde::Deserialize)]
struct TextureCheck {
    id: String,
    bad: bool,
}

type TextureChecks = std::collections::HashMap<String, TextureCheck>;

fn seen_store() -> PathBuf {
    previews_dir().join("texcheck-seen.json")
}

/// The texture answers, held so that no other writer comes between reading and saving them. For the scan pass, which finds only fine ones.
pub(crate) struct Fine {
    _one: std::sync::MutexGuard<'static, ()>,
    seen: TextureChecks,
}

impl Fine {
    pub(crate) fn hold() -> Fine {
        let _one = TEXTURE_WRITES.lock().unwrap_or_else(|e| e.into_inner());
        Fine { _one, seen: texture_checks(&seen_store()) }
    }
    /// `files` (files_id) and `game` (build_key): the mod and the game as they were before it was read.
    pub(crate) fn fine(&mut self, utoc: &Path, files: &str, game: &str) {
        let (key, id) = (texture_key(utoc), id_of(utoc, files, game, crate::xtra_vfx::parser_id()));
        // the kit may have found these very files bad since the mod was picked: its word stands
        if !self.seen.get(&key).is_some_and(|s| s.bad && s.id == id) {
            record_texture(&mut self.seen, key, id, false);
        }
    }
    pub(crate) fn text(&self) -> Result<(PathBuf, String), String> {
        Ok((seen_store(), serde_json::to_string(&self.seen).map_err(|e| e.to_string())?))
    }
}

/// The mods (their .utoc) whose textures nobody has checked as they are now, in this game.
pub(crate) fn textures_unchecked(game: &str) -> impl Fn(&Path) -> bool + Sync {
    let seen = texture_checks(&seen_store());
    let game = game.to_string();
    move |utoc| texture_id(utoc, &game, crate::xtra_vfx::parser_id()).is_some_and(|id| seen.get(&texture_key(utoc)).map(|v| &v.id) != Some(&id))
}

/// Drops the texture answers of these mods (None: of all) from the app folder `app`.
pub(crate) fn drop_textures(app: &Path, utocs: Option<&[PathBuf]>) -> std::io::Result<()> {
    let file = app.join("previews").join("texcheck-seen.json");
    let bytes = match crate::xtra_datadir::read_store(&file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        bytes => bytes?,
    };
    let (Some(utocs), Ok(mut seen)) = (utocs, serde_json::from_slice::<TextureChecks>(&bytes)) else { return crate::xtra_datadir::drop_from_store(&file, None) };
    if utocs.iter().filter(|u| seen.remove(&texture_key(u)).is_some()).count() == 0 {
        return Ok(());
    }
    crate::xtra_datadir::drop_from_store(&file, Some(&serde_json::to_string(&seen)?))
}
static TEXTURE_WRITES: Mutex<()> = Mutex::new(());

fn texture_checks(path: &Path) -> TextureChecks {
    crate::xtra_datadir::read_store(path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

fn record_texture(seen: &mut TextureChecks, key: String, id: String, bad: bool) -> bool {
    let old = seen.insert(key, TextureCheck { id, bad });
    bad || old.is_some_and(|previous| previous.bad)
}

fn current_warning(seen: &TextureChecks, path: &Path, game: &str, reader: &str) -> bool {
    seen.get(&texture_key(path)).is_some_and(|answer| {
        answer.bad && texture_id(path, game, reader).as_ref() == Some(&answer.id)
    })
}

/// Checks a batch and returns how many warnings appeared or need clearing.
#[tauri::command]
pub async fn run_texcheck(app: AppHandle, paths: Vec<String>, state: State<'_, Arc<Mutex<crate::AppState>>>) -> Result<usize, String> {
    let paks = paks_of(&state);
    let state = state.inner().clone();
    // Pause ends it here, the kit ends its current mod by itself (xtra_previews.rs pause_texture_check)
    let (asked, gone) = crate::xtra_uat_cli::asked();
    let answer = crate::xtra_vfx::unless_held(tauri::async_runtime::spawn_blocking(move || {
        // mods the kit already answered for these files and this game build get no kit start
        let game = paks.as_deref().map(|p| crate::xtra_broken::build_key(&crate::xtra_broken::game_containers(p))).unwrap_or_default();
        let seen_path = seen_store();
        // a paused check's kit can still be ending beside a resumed one: each adds its own answers to what is there by then
        let seen = { let _one = TEXTURE_WRITES.lock().unwrap_or_else(|e| e.into_inner()); texture_checks(&seen_path) };
        let sig = |p: &Path| texture_id(p, &game, crate::xtra_vfx::parser_id());
        let (todo, before): (Vec<String>, Vec<String>) = paths.into_iter().filter_map(|p| {
            let id = sig(Path::new(&p))?;
            (seen.get(&texture_key(Path::new(&p))).map(|v| &v.id) != Some(&id)).then_some((p, id))
        }).unzip();
        if todo.is_empty() {
            return Ok(0);
        }
        let mut jobs = jobs_of(&todo);
        let mut keys = std::collections::HashMap::new();
        for (path, (_, key)) in todo.iter().map(Path::new).zip(&mut jobs) {
            *key = texture_key(path);
            keys.insert(utoc_of(path), key.clone());
        }
        let keys = serde_json::to_string(&keys).map_err(|e| e.to_string())?;
        let mut found = 0;
        let mut answered = std::collections::HashMap::new();
        let wanted = || !gone() && !crate::xtra_vfx::held();
        // Only changed jobs reach the kit. Its own result key omits the reader and some companions.
        let began = uasset_toolkit::trace::enabled().then(std::time::Instant::now);
        let empty: std::collections::HashMap<_, _> = todo.iter().filter_map(|p| without_textures(Path::new(p), &state)).collect();
        let hints = serde_json::to_string(&empty).unwrap_or_else(|_| "{}".into());
        let ok = run_kit("texcheck", "--texcheck", &jobs, None, &[&hints, &keys], paks, &wanted, |l| {
            if began.is_some() && l.starts_with("[uat start] ") { eprintln!("{l}"); }
            // TEXCHECK <key> {json} or TEXCHECK_FAIL <key>: either way the kit has had its say on this mod
            if let Some((key, bad)) = texture_answer(l) {
                answered.insert(key.to_string(), bad);
            }
        })?;
        if let Some(t) = began { eprintln!("[texture check] {} jobs {} ms", jobs.len(), t.elapsed().as_millis()); }
        let one = TEXTURE_WRITES.lock().unwrap_or_else(|e| e.into_inner());
        let mut seen = texture_checks(&seen_path);
        for (p, id) in todo.iter().zip(before) {
            let key = texture_key(Path::new(p));
            let Some(&bad) = answered.get(&key) else { continue };
            if sig(Path::new(p)).as_ref() == Some(&id) {
                found += usize::from(record_texture(&mut seen, key, id, bad));
            }
        }
        let mut temp = tempfile::NamedTempFile::new_in(previews_dir()).map_err(|e| e.to_string())?;
        serde_json::to_writer(&mut temp, &seen).map_err(|e| e.to_string())?;
        temp.persist(&seen_path).map_err(|e| e.to_string())?;
        drop(one);
        if found > 0 && gone() {
            let _ = app.emit("xtra-verdicts-changed", ()); // brokenMods.ts VERDICTS_CHANGED: nobody waits for `found` any more
        }
        if !ok {
            return Err("The texture check did not finish (a preview kit older than 19 has none). The details are in Logs.".to_string());
        }
        Ok(found)
    }))
    .await;
    drop(asked);
    answer.ok_or("The mod scan is paused")?.map_err(|e| e.to_string())?
}

/// [folder, kit key] per mod file, what the kit's --mods and --key take.
fn jobs_of(paths: &[String]) -> Vec<(String, String)> {
    paths.iter().map(|p| {
        let path = Path::new(p);
        (path.parent().map(|d| d.to_string_lossy().to_string()).unwrap_or_default(), kit_key(path))
    }).collect()
}

/// the kit pairs X.pak, X.bak_repak, X.pak_disabled and an older X.pak.bak_repak with X.utoc
fn utoc_of(path: &Path) -> PathBuf {
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let lower = name.to_lowercase();
    let stem = [".pak.bak_repak", ".pak_disabled", ".bak_repak", ".pak", ".utoc", ".ucas"].iter()
        .find(|x| lower.ends_with(*x)).map(|x| &name[..name.len() - x.len()]).unwrap_or(&name);
    path.with_file_name(format!("{stem}.utoc"))
}

fn texcheck_store() -> serde_json::Value {
    std::fs::read_to_string(previews_dir().join("texcheck.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// the kit's texture check entry, used only while the .utoc size and time still match
fn texcheck_entry<'a>(store: &'a serde_json::Value, path: &Path) -> Option<&'a serde_json::Value> {
    let entry = store.get(texture_key(path))?;
    let meta = std::fs::metadata(utoc_of(path)).ok()?;
    let ns = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
    let sig: Vec<&str> = entry["sig"].as_str()?.split(':').collect();
    (sig.get(1) == Some(&meta.len().to_string().as_str()) && sig.get(2) == Some(&ns.to_string().as_str())).then_some(entry)
}

/// The kit's mod key for a mod file (mod_previews.py mod_key): the stem without _disabled and the _<n>_P priority.
fn kit_key(path: &Path) -> String {
    let mut s = crate::xtra_bundle::stem_of(path);
    if s.to_lowercase().ends_with("_disabled") {
        s.truncate(s.len() - "_disabled".len());
    }
    loop {   // (_<digits>_P)+ at the end
        let Some(rest) = s.strip_suffix("_P").or_else(|| s.strip_suffix("_p")) else { break };
        let Some(i) = rest.rfind('_') else { break };
        if i + 1 == rest.len() || !rest[i + 1..].bytes().all(|b| b.is_ascii_digit()) {
            break;
        }
        s.truncate(i);
    }
    s
}

/// Return warnings only while both the kit entry and the scan's inputs still match.
pub(crate) fn texcheck_reasons(mod_paths: &[String], game: &str) -> Vec<(String, String)> {
    let seen = texture_checks(&seen_store());
    if !seen.values().any(|v| v.bad) { return Vec::new(); }
    let store = texcheck_store();
    mod_paths.iter().filter_map(|p| {
        if !current_warning(&seen, Path::new(p), game, crate::xtra_vfx::parser_id()) { return None; }
        let entry = texcheck_entry(&store, Path::new(p))?;
        let bad = entry["result"]["unreadable"].as_array().filter(|a| !a.is_empty())?;
        let names: Vec<&str> = bad.iter().filter_map(|t| t["path"].as_str()?.rsplit('/').next()).collect();
        let shown = names.iter().take(5).copied().collect::<Vec<_>>().join(", ");
        let more = if names.len() > 5 { format!(" and {} more", names.len() - 5) } else { String::new() };
        let checked = entry["result"]["checked"].as_u64().unwrap_or(names.len() as u64);
        Some((p.clone(), format!(
            "{} of its {checked} textures cannot be read by this game version (no mip levels, an unknown pixel format, or they do not load): {shown}{more}. The game draws them blank or may crash. The mod needs a rebuild from its maker.",
            names.len())))
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_whole_loadout_is_asked_with_each_index_read_once() {
        use crate::xtra_previews::READS;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        for f in ["three", "blender"] { std::fs::create_dir(dir.join(f)).unwrap(); }
        std::fs::write(dir.join("three/index.json"), r#"{"Glow":{"kind":"vfx"},"Skin":{"kind":"character"},"Own":{"kind":"overridden"}}"#).unwrap();
        std::fs::write(dir.join("blender/index.json"), r#"{"Hud":{"kind":"ui"}}"#).unwrap();
        std::fs::create_dir(dir.join("Made.3d")).unwrap();
        std::fs::write(dir.join("Made.3d/model.json"), "{}").unwrap();
        std::fs::write(dir.join("Gone.3d-none.json"), "[]").unwrap();
        let ask = |key: &str, fits: bool| Asked { key: key.into(), paths: vec![], fits };
        let glow = |n: usize| std::iter::repeat_with(|| ask("Glow", true)).take(n);
        let indexes = |asked: Vec<Asked>| {
            READS.with_borrow_mut(Vec::clear);
            let found = any_in(dir, &asked);
            (found, READS.with_borrow(|r| r.iter().filter(|p| p.ends_with("index.json")).count()))
        };
        assert_eq!(indexes(std::iter::once(ask("loadout-a", false)).chain(glow(400)).collect()), (false, 3));
        assert_eq!(indexes(glow(1).chain([ask("Skin", false)]).chain(glow(50)).collect()), (true, 1), "it stops at the first model");
        for (key, fits, found) in [("Made", false, true), ("Gone", true, false), ("Hud", true, false), ("New", true, true), ("New", false, false),
            ("Own", true, true), ("Own", false, false), ("../bad", true, true), ("../bad", false, false)] {
            assert_eq!(any_in(dir, &[ask(key, fits)]), found, "{key} {fits}");
        }
        assert!(!any_in(dir, &[]));
    }

    #[test]
    fn a_model_is_made_again_when_any_file_of_its_mod_changed() {
        let d = tempfile::tempdir().unwrap();
        let file = |ext: &str| d.path().join("Skin_9999999_P").with_extension(ext);
        for ext in ["pak", "utoc", "ucas"] { std::fs::write(file(ext), ext).unwrap(); }
        let paths = [file("pak").to_string_lossy().into_owned()];
        let stamp = d.path().join("stamp.json");
        let touch = |ext: &str, secs: u64| std::fs::File::options().write(true).open(file(ext)).unwrap().set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs)).unwrap();
        assert!(!made_from(&stamp, &paths), "no stamp");
        for ext in ["utoc", "ucas"] {
            std::fs::write(&stamp, stamp_of(&paths).to_string()).unwrap();
            assert!(made_from(&stamp, &paths));
            touch(ext, 1_000);
            assert!(!made_from(&stamp, &paths), "another .{ext} beside the same .pak");
        }
        // a stamp from before those two were in it: kept, and written again with them
        let old = || { let r = stamp_of(&paths); serde_json::json!([[r[0][0], r[0][1], r[0][2]]]).to_string() };
        std::fs::write(&stamp, old()).unwrap();
        assert!(made_from(&stamp, &paths));
        assert_eq!(std::fs::read_to_string(&stamp).unwrap(), stamp_of(&paths).to_string());
        touch("ucas", 2_000);
        assert!(!made_from(&stamp, &paths), "from now on an older date is seen too");
        std::fs::write(&stamp, old()).unwrap();
        touch("ucas", 4_000_000_000);
        assert!(!made_from(&stamp, &paths), "newer than its old stamp");
    }

    #[test]
    fn a_texture_can_be_in_either_half_of_a_mod() {
        let mut names = vec!["Game/FX/A.uasset".to_string(), "chunknames.txt".to_string()];
        assert!(no_texture_names(&names, Some(1), false));
        assert!(!no_texture_names(&names, Some(1), true));
        assert!(!no_texture_names(&names, None, false));
        for candidate in ["Textures/t_Fire.uasset", r"X\T_Glow.uasset", "<unknown:01>", ""] {
            names[1] = candidate.into();
            assert!(!no_texture_names(&names, Some(1), false));
            names.swap(0, 1);
            assert!(!no_texture_names(&names, Some(1), false));
            names.swap(0, 1);
        }
    }

    #[test]
    fn fine_is_never_said_over_the_kits_bad_of_the_same_files() {
        let (utoc, parser) = (Path::new("C:/M/A_P.utoc"), crate::xtra_vfx::parser_id());
        let told = |bad_of: &str| {
            let seen = TextureChecks::from([(texture_key(utoc), TextureCheck { id: id_of(utoc, bad_of, "g", parser), bad: true })]);
            let mut fine = Fine { _one: TEXTURE_WRITES.lock().unwrap_or_else(|e| e.into_inner()), seen };
            fine.fine(utoc, "now", "g");
            fine.seen[&texture_key(utoc)].bad
        };
        assert_eq!((told("now"), told("before")), (true, false));
    }

    #[test]
    fn texture_keys_with_spaces() {
        assert_eq!(texture_answer(r#"TEXCHECK Panther X Clean (Galacta) {"checked":12,"unreadable":[]}"#), Some(("Panther X Clean (Galacta)", false)));
        assert_eq!(texture_answer(r#"TEXCHECK A {x} B {"unreadable":[{"path":"one two"}]}"#), Some(("A {x} B", true)));
        assert_eq!(texture_answer("TEXCHECK_FAIL Key With Spaces"), Some(("Key With Spaces", false)));
        assert_eq!(texture_answer(r#"TEXCHECK 雪 山 {}"#), Some(("雪 山", false)));
        assert_eq!(texture_answer("TEXCHECK Key {"), None);
    }

    #[test]
    fn repaired_pak_clears_a_warning_even_when_the_index_is_unchanged() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("A.pak");
        for ext in ["pak", "ucas", "utoc"] { std::fs::write(path.with_extension(ext), b"x").unwrap(); }
        let mut seen = TextureChecks::new();
        let id = || texture_id(&path, "g", "r").unwrap();
        assert!(record_texture(&mut seen, texture_key(&path), id(), true));
        assert_ne!(texture_key(&path), texture_key(&d.path().join("two/A.pak")));
        assert_ne!(texture_key(&path), texture_key(&d.path().join("A_88_P.pak")));
        assert_eq!(texture_key(&path), texture_key(&path.with_extension("bak_repak")));
        let saved = d.path().join("seen.json");
        std::fs::write(&saved, serde_json::to_vec(&seen).unwrap()).unwrap();
        let mut seen = texture_checks(&saved);
        assert!(current_warning(&seen, &path, "g", "r"));
        assert!(!current_warning(&seen, &path, "g", "changed"));
        std::fs::write(&path, b"repaired").unwrap();
        assert!(!current_warning(&seen, &path, "g", "r"));
        assert!(record_texture(&mut seen, texture_key(&path), id(), false), "refresh the old warning");
        assert!(!current_warning(&seen, &path, "g", "r"));
        assert!(!record_texture(&mut seen, texture_key(&path), id(), false), "no extra refresh");
    }

    #[test]
    fn texture_identity_tracks_the_bundle_game_and_reader() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("A.pak");
        for ext in ["pak", "ucas", "utoc"] { std::fs::write(path.with_extension(ext), b"x").unwrap(); }
        let id = texture_id(&path, "g", "r").unwrap();
        assert_ne!(texture_id(&path, "g2", "r").unwrap(), id);
        assert_ne!(texture_id(&path, "g", "r2").unwrap(), id);
        std::fs::write(path.with_extension("ucas"), b"changed").unwrap();
        assert_ne!(texture_id(&path, "g", "r").unwrap(), id);
    }

    #[test]
    fn a_texture_check_waits_out_the_reader_warm_up() {
        let _one = crate::xtra_previews::OWNER_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let warm = reserve_waiting("prepare").expect("free");
        let freed = std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_millis(300)); drop(warm) });
        assert!(reserve_texcheck(&|| true).is_ok(), "the check runs once the warm-up lets go");
        freed.join().unwrap();
        let warm = reserve_waiting("prepare").expect("free again");
        assert_eq!(reserve_texcheck(&|| false).err(), Some("prepare"), "a paused check still gives way at once");
        drop(warm);
    }

    #[test]
    fn a_click_starts_the_moment_the_warm_up_lets_go() {
        let _one = crate::xtra_previews::OWNER_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let warm = reserve_waiting("prepare").expect("free");
        let freed = std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_millis(20)); let at = std::time::Instant::now(); drop(warm); at });
        let click = reserve_waiting("previews").expect("the click gets the kit");
        let got = std::time::Instant::now();
        // from the release, not from the test's start: a busy PC starts the other thread late
        let gap = got.saturating_duration_since(freed.join().unwrap());
        assert!(gap < std::time::Duration::from_millis(150), "waited {gap:?} after the release, a 200 ms poll");
        drop(click);
    }

    #[test]
    fn a_drawn_poster_lands_where_the_viewer_reads_its_draw() {
        let key = format!("draw-{}", "a".repeat(32));
        let read = viewer_path(&format!("draw:{key}"), "poster.png").unwrap();
        assert_eq!(read, crate::xtra_previews::draw_work_dir().join(format!("{key}.3d")).join("poster.png"));
    }

    #[test]
    fn only_spider_mans_stand_idle_hangs() {
        let m = |target: &str, anim: &str| serde_json::json!({ "target": target, "idle": { "anim": anim } });
        assert!(hangs_upside_down(&m("/Game/Marvel/Characters/1036/1036001/Meshes/SK_1036_1036001", "/Game/Marvel/Characters/1036/1036001/Animations/HeroDetails/Lobby_Stand_Idle")));
        assert!(!hangs_upside_down(&m("/Game/Marvel/Characters/1036/1036001/Meshes/SK_1036_1036001", "/Game/Marvel/Characters/1036/1036001/Animations/HeroDetails/Lobby_Half_Idle")));
        assert!(!hangs_upside_down(&m("/Game/Marvel/Characters/1026/1026001/Meshes/SK_1026_1026001", "/Game/Marvel/Characters/1026/1026001/Animations/HeroDetails/Lobby_Stand_Idle")));
        assert!(!hangs_upside_down(&serde_json::json!({})));
    }

    #[test]
    fn viewer_files_stay_inside() {
        assert!(viewer_path("three:dance2:Mod", "1/idle.bin").unwrap().ends_with("three/Mod.dance2/1/idle.bin"));
        assert!(viewer_path("three:dance:../Mod", "model.json").is_none());
        assert!(viewer_path("blender:dance:Mod", "../index.json").is_none());
        assert!(viewer_path("other:dance:Mod", "model.glb").is_none());
        assert!(viewer_path("Mod", "model.glb").is_some() && viewer_path("Mod", "tex/T_a.png").is_some() && viewer_path("Mod", "props/SK_x/idle.bin").is_some());
        for bad in ["../x", "tex/../../a", "/abs", "a\\b", "C:/x", "", "tex//a", "a b"] {
            assert!(viewer_path("Mod", bad).is_none(), "{bad}");
        }
        assert!(viewer_path("../Mod", "model.glb").is_none());
        assert!(viewer_path("dance:../Mod", "idle.bin").is_none());
        assert!(viewer_path("dance:Mod@2", "0/idle.bin").unwrap().ends_with("Mod@2.dance/0/idle.bin"));
        assert!(viewer_path("dance2:Mod@2", "0/idle.bin").unwrap().ends_with("Mod@2.dance2/0/idle.bin"));
        let draw = "draw:draw-0123456789abcdef0123456789abcdef";
        assert!(viewer_path(draw, "model.json").unwrap().ends_with("work/work/draw-0123456789abcdef0123456789abcdef.3d/model.json"));
        assert!(viewer_path(draw, "../cache").is_none() && viewer_path("draw:other", "model.json").is_none());
        assert_eq!(base_of(&serde_json::json!({"base": "936e846268379a8f"})), Some("936e846268379a8f"));
        for bad in ["..", "936e846268379a8", "936e846268379a8f0", "936e846268379a8g", "../../../../../x"] {
            assert_eq!(base_of(&serde_json::json!({ "base": bad })), None, "{bad}");
        }
        assert_eq!(base_of(&serde_json::json!({})), None);
    }

    #[test]
    fn oldest_exports_go_first() {
        let at = |s: u64| std::time::UNIX_EPOCH + std::time::Duration::from_secs(s);
        let rows = vec![("a.3d".to_string(), at(5)), ("b.3d".to_string(), at(9)), ("c.3d".to_string(), at(1)), ("d.3d".to_string(), at(7))];
        assert_eq!(past_keep(rows.clone(), 2), vec!["a.3d", "c.3d"]);
        assert!(past_keep(rows.clone(), 4).is_empty() && past_keep(rows, 9).is_empty());
    }

    #[test]
    fn unnamed_slots_are_found() {
        let glb = |json: &str| {
            let p = std::env::temp_dir().join(format!("repakxtra-slots-{}.glb", json.len()));
            let mut b = b"glTF\x02\x00\x00\x00\x00\x00\x00\x00".to_vec();
            b.extend((json.len() as u32).to_le_bytes());
            b.extend(b"JSON");
            b.extend(json.as_bytes());
            std::fs::write(&p, b).unwrap();
            let found = glb_has_unnamed_slot(&p);
            let _ = std::fs::remove_file(p);
            found
        };
        assert!(glb(r#"{"materials":[{"name":"MI_A"},{"name":"None"}]}"#));
        assert!(!glb(r#"{"materials":[{"name":"MI_A"},{"name":"Bangs301"}]}"#));
        assert!(!glb("not json") && !glb_has_unnamed_slot(Path::new("missing.glb")));
    }

    #[test]
    fn an_export_with_lamps_in_no_unit_is_made_again() {
        let dir = tempfile::tempdir().unwrap();
        let rig = |json: &str| { std::fs::write(dir.path().join("rig.json"), json).unwrap(); lamps_current(dir.path()) };
        assert!(lamps_current(dir.path()), "no lights of its own");
        assert!(rig(r#"[{"kind":"directional"},{"kind":"spot","unit":"cd"}]"#) && rig(r#"[{"kind":"directional"}]"#));
        assert!(!rig(r#"[{"kind":"directional"},{"kind":"spot","intensity":636.6}]"#));
    }

    #[test]
    fn kit_keys_match_the_kit() {
        assert_eq!(kit_key(Path::new(r"C:\m\bp-lime-vfx_vfx_noPG_v2_9999999_P.pak")), "bp-lime-vfx_vfx_noPG_v2");
        assert_eq!(kit_key(Path::new(r"C:\m\Foo_disabled.pak")), "Foo");
        assert_eq!(kit_key(Path::new(r"C:\m\B_P.pak")), "B_P");
        assert_eq!(kit_key(Path::new(r"C:\m\A_1_P_2_P.bak_repak")), "A");
        assert_eq!(kit_key(Path::new(r"C:\m\A_1_P.pak.bak_repak")), "A");
        assert_eq!(utoc_of(Path::new(r"C:\m\X_P.pak.bak_repak")), Path::new(r"C:\m\X_P.utoc"));
        assert_eq!(utoc_of(Path::new(r"C:\m\X_9_P.bak_repak")), Path::new(r"C:\m\X_9_P.utoc"));
        assert_eq!(utoc_of(Path::new(r"C:\m\X.pak")), Path::new(r"C:\m\X.utoc"));
    }
}
