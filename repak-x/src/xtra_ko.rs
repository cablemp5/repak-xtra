//! repakxtra: KO prompt widgets are read from the installed game per build and USMAP, never stored copies, so a patch changes the editor too

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::{Emitter, State, Window};

use crate::vfx_updater::uasset_tool::{run_vfx_uat_request, VfxUatRequest, VfxUatResponse};
use crate::AppState;

#[path = "xtra_ko_heroes.rs"]
mod hero_list;
#[path = "xtra_ko_cache.rs"]
mod hero_cache;
#[path = "xtra_ko_read.rs"]
mod read;

const WIDGETS: &str = "Marvel/Content/Marvel/UI/Blueprints/Battle/Custom/";
/// Serialize each cache separately. build_dir only sweeps folders of the same kind.
static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static LOGOS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static WIDGET_LIST: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn root() -> PathBuf {
    std::env::temp_dir().join("repak-x").join("ko")
}

pub(crate) fn paks(state: &State<'_, Arc<Mutex<AppState>>>) -> Result<PathBuf, String> {
    let mods = state.lock().unwrap().game_path.clone();
    crate::xtra_broken::paks_dir(&mods).ok_or_else(|| "Set the mods folder in Settings > General first.".to_string())
}

// The editor fetches PNGs after the command returns. Keep prompt generations used
// in this session through the last read. A later session can sweep them normally.
fn active_prompts() -> std::sync::MutexGuard<'static, std::collections::HashSet<PathBuf>> {
    static ACTIVE: std::sync::LazyLock<Mutex<std::collections::HashSet<PathBuf>>> = std::sync::LazyLock::new(Default::default);
    ACTIVE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The caller holds that kind's lock through extraction.
fn build_dir(paks: &Path, usmap: &str, kind: &str) -> (PathBuf, u64) {
    let (dir, g) = dir_of(paks, usmap, kind);
    sweep(&root(), &dir, kind);
    (dir, g)
}

fn sweep(root: &Path, dir: &Path, kind: &str) {
    let prompts = active_prompts();
    if let Ok(entries) = std::fs::read_dir(root) {
        for e in entries.flatten() {
            let name = e.file_name();
            let name = name.to_string_lossy();
            let owner = ["logos-", "widgets-"].into_iter().find(|prefix| name.starts_with(prefix)).unwrap_or("");
            if owner != kind || e.path() == dir || prompts.contains(&e.path()) { continue; }
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// Register a prompt before even a cached lookup, serialized with the sweep.
fn dir_of(paks: &Path, usmap: &str, kind: &str) -> (PathBuf, u64) {
    let g = crate::xtra_iostore_read::generation_hash(&crate::xtra_iostore_read::game_stamps(paks));
    let dir = root().join(format!("{kind}{g:016x}-{}", crate::xtra_vfx::usmap_hash(usmap)));
    if kind.is_empty() { active_prompts().insert(dir.clone()); }
    (dir, g)
}

/// every KO read is one the person is waiting on: the editor or a preview they asked for
pub(crate) async fn uat(request: VfxUatRequest<'_>, what: &str) -> Result<serde_json::Value, String> {
    let r = crate::xtra_uat_cli::waited_on(run_vfx_uat_request(Path::new(""), &request)).await?;
    if !r.success {
        return Err(format!("{what} failed: {}", r.message));
    }
    Ok(r.data.unwrap_or_default())
}

pub(crate) async fn extract(paks: &Path, out: &Path, patterns: Vec<String>, with_deps: bool) -> Result<(), String> {
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let request = VfxUatRequest {
        action: "extract_iostore_legacy",
        game_paks: Some(paks.to_string_lossy().to_string()),
        output_path: Some(out.to_string_lossy().to_string()),
        filter_patterns: Some(patterns),
        with_deps: Some(with_deps),
        ..Default::default()
    };
    uat(request, "Reading the game's files").await.map(|_| ())
}

pub(crate) fn uassets(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            uassets(&p, out)
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("uasset")) {
            out.push(p)
        }
    }
}

/// `dir`-relative path with forward slashes and no extension: Marvel/Content/Marvel/UI/...
pub(crate) fn rel(dir: &Path, p: &Path) -> String {
    p.strip_prefix(dir).unwrap_or(p).with_extension("").to_string_lossy().replace('\\', "/")
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct KoHero {
    id: String,
    name: String,
    /// Its widget, extract-relative without extension
    widget: String,
}

/// One widget per hero folder: the newest version when a hero has more than one (V3, then V4 after a patch).
fn heroes_in(dir: &Path) -> Vec<KoHero> {
    let mut files = Vec::new();
    uassets(dir, &mut files);
    heroes_from(files.iter().map(|f| rel(dir, f)))
}

/// `rels` are extract-relative paths without extension, in the order the folder lists them.
fn heroes_from(rels: impl Iterator<Item = String>) -> Vec<KoHero> {
    let mut by_id = std::collections::BTreeMap::<String, String>::new();
    for r in rels {
        let stem = r.rsplit('/').next().unwrap_or("");
        let Some(id) = r.split('/').rev().nth(1) else { continue };
        if !stem.to_ascii_lowercase().starts_with("wbp_battle_kill_") || !id.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let e = by_id.entry(id.to_string()).or_default();
        if version(&r) >= version(e) {
            *e = r;
        }
    }
    by_id
        .into_iter()
        .map(|(id, widget)| KoHero { name: crate::character_data::get_character_name_from_id(&id).unwrap_or_else(|| format!("Hero {id}")), id, widget })
        .collect()
}

/// The KO widgets from the game's file lists, with no extraction. None when the containers cannot be read, so the caller extracts.
fn heroes_listed(paks: &Path, generation: u64) -> Option<Vec<KoHero>> {
    #[cfg(test)]
    println!("[ko list] walking container files");
    let index = game_index(paks, generation)?;
    let want = WIDGETS.to_ascii_uppercase();
    // a later container wins a path, and a folder lists names in the file system's (upper-cased) order
    let mut found = std::collections::BTreeMap::<String, String>::new();
    for c in index.containers() {
        for f in c.files()? {
            let upper = f.raw.to_ascii_uppercase();
            let listed = upper.contains(&want) && upper.ends_with(".UASSET");
            if let Some(stem) = f.raw.get(..f.raw.len().saturating_sub(".uasset".len())).filter(|_| listed) {
                found.insert(upper, stem.to_string());
            }
        }
    }
    let rels = found.into_values().map(|r| r.find("Marvel/Content/").and_then(|i| r.get(i..)).unwrap_or(&r).to_string());
    Some(sorted_heroes(heroes_from(rels)))
}

fn sorted_heroes(mut list: Vec<KoHero>) -> Vec<KoHero> {
    list.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    list
}

fn version(widget: &str) -> u32 {
    widget.rsplit("_V").next().and_then(|v| v.parse().ok()).unwrap_or(0)
}

/// Every hero with a KO prompt in the installed game, by name.
#[tauri::command]
pub async fn xtra_ko_heroes(usmap_path: Option<String>, state: State<'_, Arc<Mutex<AppState>>>) -> Result<Vec<KoHero>, String> {
    // Widget names do not require mappings. Use the saved path for the cache while the editor checks it.
    let path = usmap_path.or_else(crate::vfx_updater::commands::saved_usmap_path).unwrap_or_default();
    list_heroes(&paks(&state)?, &path).await
}

async fn list_heroes(paks: &Path, usmap_path: &str) -> Result<Vec<KoHero>, String> {
    // repakxtra: the container reader's file lists first, UAssetTool's extraction when it cannot read them
    let (p, u) = (paks.to_path_buf(), usmap_path.to_owned());
    let listed = tauri::async_runtime::spawn_blocking(move || hero_list::listed(&p, &u)).await.ok().flatten();
    if let Some(list) = listed.filter(|l| !l.is_empty()) {
        return Ok(list);
    }
    // Extracting names uses no mappings. A mod import can sweep mapped prompts at the same time.
    let _list = WIDGET_LIST.lock().await;
    let dir = build_dir(paks, "", "widgets-").0;
    let done = dir.join(".done");
    if !done.exists() {
        let _ = std::fs::remove_dir_all(&dir);
        extract(paks, &dir, vec![WIDGETS.to_string()], false).await?;
        let _ = std::fs::write(&done, "");
    }
    let list = sorted_heroes(heroes_in(&dir));
    if list.is_empty() {
        return Err("The installed game has no KO prompts where they used to be. A patch may have moved them.".into());
    }
    Ok(list)
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct KoLoaded {
    /// The extract: the widget and everything it uses, in the game's folder layout (the export rebuilds from it)
    extract: String,
    /// The widget's JSON (UAssetTool's full form, the one that converts back)
    widget_json: String,
    /// Each material instance's JSON, by its package path (/Game/...)
    materials: Vec<(String, String)>,
    /// Each texture's PNG, by its package path
    textures: Vec<(String, String)>,
}

/// Every `ext` file under `dir`, as (package path, file path).
fn listed(dir: &Path, ext: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut walk = vec![dir.to_path_buf()];
    while let Some(d) = walk.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() { walk.push(p) } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case(ext)) {
                out.push((game_path(&rel(dir, &p)), p.to_string_lossy().replace('\\', "/")))
            }
        }
    }
    out
}

pub(crate) fn game_path(r: &str) -> String {
    format!("/Game/{}", r.trim_start_matches("Marvel/Content/"))
}

/// `work` by our own reader when it goes first. None: UAssetTool does it.
pub(crate) async fn natively<T: Send + 'static>(what: &str, work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<Option<T>, String> {
    if !crate::xtra_native_route::enabled() {
        return Ok(None);
    }
    crate::xtra_native_route::or_tool(what, crate::blocking(work).await)
}

/// The game folder's spelling of a widget differs between file lists, so its case does not matter.
fn prompt_path(widget: &str) -> Result<(), String> {
    if widget.contains("..") || widget.contains(['\\', ':']) || !is_ko_widget(&format!("{widget}.uasset"))
        || !widget.to_ascii_lowercase().starts_with(&WIDGETS.to_ascii_lowercase()) {
        return Err("Not a KO prompt".into());
    }
    Ok(())
}

/// The hero's widget with its materials and textures: JSON and PNGs, made once per game build. `whole`: the JSON must be one a widget can be built from, UAssetTool's.
#[tauri::command]
pub async fn xtra_ko_load(window: Window, usmap_path: String, widget: String, whole: Option<bool>, state: State<'_, Arc<Mutex<AppState>>>) -> Result<KoLoaded, String> {
    let _open = crate::xtra_vfx::preview_open();
    // the editor's loading bar: which of the three slow steps runs now (custom/ko/KoEditor.tsx)
    let step = |n: u8| { let _ = window.emit("ko-progress", n); };
    prompt_path(&widget)?;
    let paks = paks(&state)?;
    let stem = widget.rsplit('/').next().unwrap_or("widget").to_string();
    // a finished cache is only read, so it never waits for a mod's read under way
    let dir = dir_of(&paks, &usmap_path, "").0;
    let whole = whole == Some(true) || !crate::xtra_native_route::enabled();
    let cached = hero_cache::saved(&dir, &stem, &widget, whole);
    let _one = if cached.is_some() { None } else { Some(ONE.lock().await) };
    let (dir, base) = match cached {
        Some(base) => (dir, base),
        None => {
            let dir = build_dir(&paks, &usmap_path, "").0;
            let base = dir.join("hero").join(&stem);
            (dir, base)
        }
    };
    let (ex, json, png) = (base.join("extract"), base.join("json"), base.join("png"));
    let done = base.join(".done");
    if hero_cache::saved(&dir, &stem, &widget, whole).is_none() {
        let _ = std::fs::remove_dir_all(&base);
        step(1);
        let previous: Vec<_> = hero_cache::entries(&dir).collect();
        let native = if whole { None } else {
            let (paks, usmap, base, widget, made) = (paks.clone(), usmap_path.clone(), base.clone(), widget.clone(), previous.clone());
            natively(&stem, move || read::Source::new(&paks, &usmap)?.prompt(&base, &widget, &read::Own::default(), false, &made)).await?
        };
        if native.is_none() {
            let _ = std::fs::remove_dir_all(&base);
            // Prepare the JSON converter while the command line extracts the widget and its dependencies.
            let (assets, session) = tokio::join!(
                extract_hero(&paks, &ex, &widget),
                crate::vfx_updater::uasset_tool::ensure_vfx_uat_session(Path::new("")),
            );
            assets?;
            session?;
            decode_hero(&base, &widget, &usmap_path, &previous, step).await?;
        }
        let _ = std::fs::write(&done, "");
    }
    let widget_json = json.join(format!("{widget}.json"));
    if !widget_json.exists() {
        let _ = std::fs::remove_file(&done);
        return Err("The KO prompt could not be read. Check the game mappings in the Mod Updater, then try again.".into());
    }
    let s = |p: &Path| p.to_string_lossy().replace('\\', "/");
    Ok(KoLoaded {
        extract: s(&ex),
        widget_json: s(&widget_json),
        materials: listed(&json, "json").into_iter().filter(|(k, _)| !k.to_ascii_lowercase().ends_with(&stem.to_ascii_lowercase())).collect(),
        textures: listed(&png, "png"),
    })
}

async fn decode_hero(base: &Path, widget: &str, usmap: &str, previous: &[PathBuf], step: impl Fn(u8)) -> Result<(usize, usize), String> {
    let (dir, name, sources) = (base.to_owned(), widget.to_owned(), previous.to_vec());
    let (to_json, pngs) = crate::blocking(move || Ok(hero_cache::conversions(&dir, &name, &sources))).await?;
    let counts = (to_json.len(), pngs.len());
    let base_path = Some(base.join("extract").to_string_lossy().to_string());
    step(2);
    uat(VfxUatRequest { action: "batch_to_json", file_paths: Some(to_json), usmap_path: Some(usmap), output_path: Some(base.join("json").to_string_lossy().to_string()), base_path: base_path.clone(), ..Default::default() }, "Reading the KO prompt").await?;
    if !pngs.is_empty() {
        step(3);
        uat(VfxUatRequest { action: "batch_extract_texture_png", file_paths: Some(pngs), usmap_path: Some(usmap), output_path: Some(base.join("png").to_string_lossy().to_string()), base_path, parallel: Some(true), ..Default::default() }, "Reading its textures").await?;
    }
    Ok(counts)
}

/// A file the editor made (a texture's PNG), as bytes. Only from its own folder.
#[tauri::command]
pub async fn xtra_ko_file(path: String) -> Result<tauri::ipc::Response, String> {
    let p = PathBuf::from(&path);
    let inside = p.canonicalize().is_ok_and(|p| root().canonicalize().is_ok_and(|r| p.starts_with(r)));
    if !inside {
        return Err("Not a KO Editor file".into());
    }
    crate::blocking(move || std::fs::read(&p).map_err(|e| e.to_string())).await.map(tauri::ipc::Response::new)
}

/// A folder for one export: the edited JSON, the rebuilt widget and the pack, apart from the cache.
#[tauri::command(async)]
pub fn xtra_ko_stage() -> Result<String, String> {
    let dir = std::env::temp_dir().join("repak-x").join("ko-out").join(format!("{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("pack")).map_err(|e| e.to_string())?; // the packer writes into it, never makes it
    Ok(dir.to_string_lossy().replace('\\', "/"))
}

/// A mod of the game's own prompt with `paints` over its colors, at `base`.pak. None: the editor goes through UAssetTool.
#[tauri::command]
pub async fn xtra_ko_export(usmap_path: String, widget: String, paints: Vec<read::Paint>, base: String, state: State<'_, Arc<Mutex<AppState>>>) -> Result<Option<String>, String> {
    prompt_path(&widget)?;
    let base = PathBuf::from(base);
    crate::xtra_lock::output(&base)?;
    let paks = paks(&state)?;
    let name = widget.rsplit('/').next().unwrap_or("widget").to_string();
    let pak = natively(&name, move || read::Source::new(&paks, &usmap_path)?.export(&widget, &paints, &base)).await?;
    Ok(pak.map(|p| p.to_string_lossy().replace('\\', "/")))
}

/// An IoStore entry's path, forward slashes, lowercase.
fn norm(entry: &str) -> String {
    entry.replace('\\', "/").to_ascii_lowercase()
}

/// Whether an IoStore entry is a hero's KO prompt widget (its hero folder and name, any version).
pub(crate) fn is_ko_widget(entry: &str) -> bool {
    let e = norm(entry);
    e.ends_with(".uasset") && e.contains("/ui/blueprints/battle/custom/") && e.rsplit('/').next().is_some_and(|n| n.starts_with("wbp_battle_kill_"))
}

/// What a KO prompt mod may hold besides its widget: the prompt's textures and UI material instances.
fn is_ko_part(entry: &str) -> bool {
    let e = norm(entry);
    e.contains("/ui/textures/battle/kill/") || (e.contains("/ui/materials/") && e.rsplit('/').next().is_some_and(|n| n.starts_with("mi_")))
}

/// The mod's assets, or None when its file list cannot be read (the preview kit gets it then).
pub(crate) async fn mod_assets(mod_path: &str) -> Option<(PathBuf, Vec<String>)> {
    let utoc = crate::xtra_bundle::companion(Path::new(mod_path), "utoc"); // an off .pak.bak_repak's too
    if !utoc.exists() {
        return None;
    }
    let list = utoc.clone();
    let entries = crate::blocking(move || crate::utoc_utils::try_read_utoc(&list)).await.ok()?;
    let assets = entries.into_iter().map(|e| e.file_path).filter(|p| norm(p).ends_with(".uasset")).collect();
    Some((utoc, assets))
}

/// A KO prompt mod: one KO widget, maybe with the prompt's textures and materials, nothing else.
pub(crate) fn is_ko_only(assets: &[String]) -> bool {
    assets.iter().filter(|a| is_ko_widget(a)).count() == 1 && assets.iter().all(|a| is_ko_widget(a) || is_ko_part(a))
}

/// `is_ko_only` from a mod's whole file list (.uexp and .ubulk too): xtra_broken.rs judges these as Needs update.
pub(crate) fn ko_only_files(files: &[String]) -> bool {
    is_ko_only(&files.iter().filter(|f| norm(f).ends_with(".uasset")).cloned().collect::<Vec<_>>())
}

/// Whether the mod is a KO prompt mod, from its file list alone (no USMAP needed to tell).
#[tauri::command]
pub async fn xtra_ko_is_mod(mod_path: String) -> bool {
    mod_assets(&mod_path).await.is_some_and(|(_, assets)| is_ko_only(&assets))
}

/// A KO-only mod's hero id from its file list alone, so its hero loads while the mod itself is read
#[tauri::command]
pub async fn xtra_ko_mod_hero(mod_path: String) -> Option<String> {
    portrait_hero(&mod_assets(&mod_path).await?.1)
}

fn portrait_hero(assets: &[String]) -> Option<String> {
    if !is_ko_only(assets) { return None; }
    let widget = norm(assets.iter().find(|a| is_ko_widget(a))?);
    let id = widget.split('/').rev().nth(1)?;
    let name = widget.rsplit('/').next()?;
    (id.len() == 4 && id.bytes().all(|c| c.is_ascii_digit()) && name.starts_with(&format!("wbp_battle_kill_{id}_"))).then(|| id.to_string())
}

#[derive(Serialize)]
pub struct KoPortrait {
    hero: String,
    logo: String,
}

/// The game's hero logo for a KO-only mod, cached beside the editor's textures.
#[tauri::command]
pub async fn xtra_ko_portrait(mod_path: String, state: State<'_, Arc<Mutex<AppState>>>) -> Result<Option<KoPortrait>, String> {
    let Some((_, assets)) = mod_assets(&mod_path).await else { return Ok(None) };
    let Some(hero) = portrait_hero(&assets) else { return Ok(None) };
    hero_portrait(hero, &state).await.map(Some)
}

/// Missing community portraits come from the installed game, using the same cache as KO mod logos.
#[tauri::command]
pub async fn xtra_ko_hero_portrait(hero: String, state: State<'_, Arc<Mutex<AppState>>>) -> Result<KoPortrait, String> {
    hero_portrait(hero, &state).await
}

fn hero_logo_asset(hero: &str) -> Result<String, String> {
    if hero.len() != 4 || !hero.bytes().all(|c| c.is_ascii_digit()) {
        return Err("Invalid hero id".into());
    }
    Ok(format!("Marvel/Content/Marvel/UI/Textures/HeroLogo/HeroLogo_Little/img_herologo_{hero}_logo"))
}

/// A game texture as a PNG straight from the containers, None when they cannot give it.
fn logo_png(paks: &Path, rel: &str, generation: u64) -> Option<Vec<u8>> {
    game_index(paks, generation)?.png(rel, &crate::xtra_iostore_read::aes_key())
}

/// None when Paks holds containers the game did not ship (a mod could win a path), or the files changed since `generation`
/// (build_dir), so the caller falls back to UAssetTool
fn game_index(paks: &Path, generation: u64) -> Option<Arc<crate::xtra_iostore_read::Index>> {
    let index = crate::xtra_iostore_read::Index::game(paks, &crate::xtra_iostore_read::aes_key()).ok().filter(|i| i.generation() == generation)?;
    let own = index.containers().iter().all(|c| c.utoc().file_name().is_some_and(|n| crate::xtra_broken::is_game_container(&n.to_string_lossy())));
    own.then_some(index)
}

/// What a KO mod's packages need from the game, read natively: every game package they import all the way down
/// (extract-relative, no extension), and the containers that hold those or a path the mod replaces
#[derive(Debug, Default, PartialEq)]
struct Needs {
    packages: std::collections::BTreeSet<String>,
    containers: std::collections::BTreeSet<PathBuf>,
}

/// None when anything cannot be read or named here, so the caller takes UAssetTool's whole read instead
fn needs(index: &crate::xtra_iostore_read::Index, mod_utoc: &Path) -> Option<Needs> {
    use crate::xtra_iostore_read::{lookup_key, package_imports, Container};
    let key = crate::xtra_iostore_read::aes_key();
    let packed = Container::open(mod_utoc, &key).ok()?;
    let own: std::collections::HashMap<String, u32> = packed.files()?.into_iter().filter(|f| norm(&f.raw).ends_with(".uasset")).map(|f| (lookup_key(&f.raw), f.entry)).collect();
    let mut out = Needs::default();
    let mut todo = Vec::new();
    for (k, &entry) in &own {
        // a path the game also holds: its container is read for the names the mod's package leaves out
        if let Some(c) = index.container_of(k) {
            out.containers.insert(c.utoc().to_path_buf());
        }
        todo.extend(package_imports(&packed.read_entry(entry, &key)?)?);
    }
    dependencies(index, todo, out, |k| own.get(k).map(|&entry| packed.read_entry(entry, &key)))
}

fn dependencies(
    index: &crate::xtra_iostore_read::Index, mut todo: Vec<String>, mut out: Needs,
    mod_entry: impl Fn(&str) -> Option<Option<Vec<u8>>>,
) -> Option<Needs> {
    use crate::xtra_iostore_read::{lookup_key, package_imports};
    let key = crate::xtra_iostore_read::aes_key();
    let mut seen = std::collections::HashSet::new();
    while let Some(name) = todo.pop() {
        if name.starts_with("/Script/") {
            continue;
        }
        let k = lookup_key(&name);
        let content = name.strip_prefix("/Game/").map(|r| format!("Marvel/Content/{r}")).or_else(|| name.strip_prefix("/Engine/").map(|r| format!("Engine/Content/{r}")))?;
        if !seen.insert(k.clone()) {
            continue;
        }
        let bytes = if let Some(bytes) = mod_entry(&k) {
            bytes? // an unreadable mod package must never be replaced by the game's
        } else {
            out.containers.insert(index.container_of(&name)?.utoc().to_path_buf());
            out.packages.insert(content);
            index.package(&name, &key)?
        };
        todo.extend(package_imports(&bytes)?);
    }
    Some(out)
}

fn hero_inputs(paks: &Path, widget: &str) -> Option<(tempfile::TempDir, Needs)> {
    let g = crate::xtra_iostore_read::generation_hash(&crate::xtra_iostore_read::game_stamps(paks));
    let index = game_index(paks, g)?;
    let needed = dependencies(&index, vec![game_path(widget)], Needs::default(), |_| None)?;
    let slim = slim_dir(&root())?;
    link_inputs(paks, &needed, slim.path())?;
    Some((slim, needed))
}

// After an interrupted extract the next KO sweep must release the old game files' hard links.
fn slim_dir(root: &Path) -> Option<tempfile::TempDir> {
    std::fs::create_dir_all(root).ok()?;
    tempfile::Builder::new().prefix("slim-").tempdir_in(root).ok()
}

/// Resolve imports once, so the tool opens just their containers and can convert the packages together.
async fn extract_hero(paks: &Path, out: &Path, widget: &str) -> Result<(), String> {
    let (p, w) = (paks.to_owned(), widget.to_owned());
    let input = tauri::async_runtime::spawn_blocking(move || hero_inputs(&p, &w)).await.ok().flatten();
    if let Some((slim, needed)) = input {
        #[cfg(test)]
        println!("[ko inputs] {} packages in {} containers", needed.packages.len(), needed.containers.len());
        let packages = needed.packages.iter().cloned().collect();
        extract(slim.path(), out, packages, true).await?;
        if needed.packages.iter().all(|p| out.join(format!("{p}.uasset")).is_file()) {
            return Ok(());
        }
        log::warn!("Incomplete KO extract from the selected containers, reading from the full game");
        std::fs::remove_dir_all(out).map_err(|e| e.to_string())?;
    }
    extract(paks, out, vec![widget.to_owned()], true).await
}

/// every file under a hero cache's extract folder, by lowercase extract-relative path without extension
fn cached_files(extract: &Path) -> std::collections::HashMap<String, Vec<PathBuf>> {
    let mut out = std::collections::HashMap::<String, Vec<PathBuf>>::new();
    for e in walkdir::WalkDir::new(extract).into_iter().flatten().filter(|e| e.file_type().is_file()) {
        if let Ok(r) = e.path().strip_prefix(extract) {
            out.entry(norm(&r.with_extension("").to_string_lossy())).or_default().push(r.to_path_buf());
        }
    }
    out
}

/// Whether the caches hold every package the mod needs from the game: one missing means the game's containers are read
fn all_cached<V>(needed: &std::collections::BTreeSet<String>, cached: &std::collections::HashMap<String, V>) -> bool {
    needed.iter().all(|p| cached.contains_key(&norm(p)))
}

/// A hard link, or with `copy` a copy when linking fails: the game's containers are too big to copy, a cached package is not.
/// The destination is always unlinked first and never written through, so a link into a cache cannot be changed by a later write.
fn place(from: &Path, to: &Path, link: &dyn Fn(&Path, &Path) -> std::io::Result<()>, copy: bool) -> Option<()> {
    std::fs::create_dir_all(to.parent()?).ok()?;
    if std::fs::symlink_metadata(to).is_ok() && std::fs::remove_file(to).is_err() {
        return None;
    }
    link(from, to).or_else(|e| if copy { std::fs::copy(from, to).map(|_| ()) } else { Err(e) }).ok()
}

fn link_or_copy(from: &Path, to: &Path) -> Option<()> {
    place(from, to, &|a, b| std::fs::hard_link(a, b), true)
}

/// a container's .utoc and its .ucas parts (name.ucas, name_s1.ucas...) hard-linked into `into`, never copied
fn link_container(paks: &Path, utoc: &Path, into: &Path, link: &dyn Fn(&Path, &Path) -> std::io::Result<()>) -> Option<()> {
    let stem = norm(&utoc.file_stem()?.to_string_lossy());
    for e in std::fs::read_dir(paks).ok()?.flatten() {
        let name = norm(&e.file_name().to_string_lossy());
        let Some(rest) = name.strip_prefix(&stem) else { continue };
        let part = rest.strip_suffix(".ucas").is_some_and(|p| p.is_empty() || p.strip_prefix("_s").is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())));
        if rest == ".utoc" || part {
            place(&e.path(), &into.join(e.file_name()), link, false)?;
        }
    }
    Some(())
}

fn link_inputs(paks: &Path, needed: &Needs, slim: &Path) -> Option<()> {
    std::fs::create_dir_all(slim).ok()?;
    for utoc in needed.containers.iter().chain([&paks.join("global.utoc")]) {
        link_container(paks, utoc, slim, &|a, b| std::fs::hard_link(a, b))?;
    }
    Some(())
}

/// A new folder for one request, so no earlier request's files (or links into a cache) are ever reused.
/// Older folders of the same kind are removed when they can be and left alone when they cannot.
fn fresh_base(dir: &Path, name: &str) -> Option<PathBuf> {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().to_string();
        if n == name || n.starts_with(&format!("{name}.")) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let base = dir.join(format!("{name}.{nanos}.{}", N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    std::fs::create_dir_all(base.join("extract")).ok()?;
    Some(base)
}

/// The mod's own packages extracted with only the game containers they need, the game's packages they import taken from the
/// hero caches (the same files the game gives). None when anything is not there, so the whole read runs instead.
async fn read_own(paks: &Path, generation: u64, utoc: &Path, dir: &Path, ex: &Path, slim: &Path, library: bool) -> Option<std::collections::HashMap<String, PathBuf>> {
    let (p, u) = (paks.to_path_buf(), utoc.to_path_buf());
    let needed = tauri::async_runtime::spawn_blocking(move || { let index = game_index(&p, generation)?; needs(&index, &u) }).await.ok()??;
    let mut cached = std::collections::HashMap::new();
    for c in hero_cache::entries(dir) {
        for (k, files) in cached_files(&c.join("extract")) {
            cached.entry(k).or_insert((c.clone(), files));
        }
    }
    if !all_cached(&needed.packages, &cached) {
        return None;
    }
    let mut from = std::collections::HashMap::new();
    for package in &needed.packages {
        let key = norm(package);
        let (cache, files) = cached.get(&key)?;
        for f in files {
            link_or_copy(&cache.join("extract").join(f), &ex.join(f))?;
        }
        from.insert(key, cache.clone());
    }
    link_inputs(paks, &needed, slim)?;
    let request = VfxUatRequest { action: "extract_iostore_legacy", game_paks: Some(slim.to_string_lossy().to_string()), mod_path: Some(utoc.to_string_lossy().to_string()), output_path: Some(ex.to_string_lossy().to_string()), with_deps: Some(false), ..Default::default() };
    if library {
        let request = serde_json::to_string(&request).ok()?;
        let done = tauri::async_runtime::spawn_blocking(move || uasset_toolkit::invoke_json(&request)).await.ok()?.ok()?;
        serde_json::from_str::<VfxUatResponse>(&done).ok().filter(|r| r.success)?;
    } else {
        // not named Paks: the long-lived command line keeps only the whole game
        uat(request, "Reading the mod").await.ok()?;
    }
    Some(from)
}

async fn hero_portrait(hero: String, state: &State<'_, Arc<Mutex<AppState>>>) -> Result<KoPortrait, String> {
    let rel = hero_logo_asset(&hero)?;
    let usmap = crate::vfx_updater::commands::saved_usmap_path().ok_or("No game mappings are available to read the hero logo.")?;
    let _logos = LOGOS.lock().await;
    hero_logo(&paks(state)?, &usmap, hero, rel).await
}

async fn hero_logo(paks: &Path, usmap: &str, hero: String, rel: String) -> Result<KoPortrait, String> {
    let (dir, g) = build_dir(paks, usmap, "logos-");
    let base = dir.join(&hero);
    let png = base.join("png").join(format!("{rel}.png"));
    if !png.exists() {
        // repakxtra: the container reader first, UAssetTool when it cannot prove the picture
        let bytes = { let (p, r) = (paks.to_path_buf(), rel.clone()); tauri::async_runtime::spawn_blocking(move || logo_png(&p, &r, g)).await.ok().flatten() };
        if let Some(bytes) = bytes {
            // written beside it and renamed, so a cut-off write never stands as the cached logo
            let part = png.with_extension("png.part");
            if std::fs::create_dir_all(png.parent().unwrap_or(&base)).and_then(|_| std::fs::write(&part, bytes)).and_then(|_| std::fs::rename(&part, &png)).is_err() {
                let _ = std::fs::remove_file(&part);
            }
        }
    }
    if !png.exists() {
        let ex = base.join("extract");
        extract(paks, &ex, vec![rel.clone()], false).await?;
        let texture = ex.join(format!("{rel}.uasset"));
        uat(VfxUatRequest {
            action: "batch_extract_texture_png", file_paths: Some(vec![texture.to_string_lossy().to_string()]),
            usmap_path: Some(usmap), output_path: Some(base.join("png").to_string_lossy().to_string()),
            base_path: Some(ex.to_string_lossy().to_string()), ..Default::default()
        }, "Reading the hero logo").await?;
    }
    if !png.exists() { return Err(format!("The game has no readable logo for hero {hero}.")); }
    Ok(KoPortrait { hero, logo: png.to_string_lossy().replace('\\', "/") })
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct KoMod {
    /// The hero's id, from the widget's folder
    hero: String,
    widget_json: String,
    /// the mod's materials and textures replace the game's at the same package path, since its widget draws them
    materials: Vec<(String, String)>,
    textures: Vec<(String, String)>,
    /// Which of those are the game's own packages, the hero caches' files: a caller holding the hero's read has them already
    game: Vec<String>,
    /// The mod ships its own textures or materials: the KO Editor, which colors the game's prompt, leaves them out
    own_parts: bool,
}

/// None for any other mod, which the preview kit renders; colors_only skips the texture PNGs, which the KO Editor does not need
#[tauri::command]
pub async fn xtra_ko_mod(usmap_path: String, mod_path: String, colors_only: Option<bool>, state: State<'_, Arc<Mutex<AppState>>>) -> Result<Option<KoMod>, String> {
    let _open = crate::xtra_vfx::preview_open();
    read_mod(paks(&state), &usmap_path, &mod_path, colors_only).await
}

/// The mappings the library's converter was readied on: a mod's extract then runs in the library, which reads its few
/// containers sooner than a command line starts. Unreadied, the command line extracts while the readying runs.
static READIED: Mutex<Option<String>> = Mutex::new(None);

fn readied(usmap: &str) -> bool {
    READIED.lock().unwrap_or_else(|e| e.into_inner()).as_deref() == Some(usmap)
}

/// Loads the mappings and readies the converter on a cached stock prompt (about 1.2 s the first time, then nothing). With no
/// hero cached, a file that is not there loads the mappings alone.
async fn ready(dir: &Path, usmap: &str) {
    if readied(usmap) {
        return;
    }
    let warm = dir.join("warm");
    let stock = hero_cache::entries(dir).find_map(|c| {
        let (mut files, ex) = (Vec::new(), c.join("extract"));
        uassets(&ex, &mut files);
        files.into_iter().find(|p| is_ko_widget(&p.to_string_lossy())).map(|p| (p.to_string_lossy().to_string(), Some(ex.to_string_lossy().to_string())))
    });
    let (file, file_base) = stock.unwrap_or_else(|| (warm.join("none.uasset").to_string_lossy().to_string(), None));
    if uat(VfxUatRequest { action: "batch_to_json", file_paths: Some(vec![file]), usmap_path: Some(usmap), output_path: Some(warm.to_string_lossy().to_string()), base_path: file_base, ..Default::default() }, "Readying the converter").await.is_ok() {
        *READIED.lock().unwrap_or_else(|e| e.into_inner()) = Some(usmap.to_string());
    }
}

/// At launch and before a KO mod's likely preview, so its read finds the converter readied
pub(crate) async fn ready_converter(paks: &Path) {
    let Some(usmap) = crate::vfx_updater::commands::saved_usmap_path() else { return };
    ready(&dir_of(paks, &usmap, "").0, &usmap).await
}

/// A KO mod's Generate is likely: only the converter, never the kit's reader, which would take the CPU the click needs
#[tauri::command]
pub async fn xtra_ko_ready(state: State<'_, Arc<Mutex<AppState>>>) -> Result<(), String> {
    if crate::xtra_native_route::enabled() {
        return Ok(()); // our reader needs no readying
    }
    ready_converter(&paks(&state)?).await;
    Ok(())
}

async fn read_mod(paks: Result<PathBuf, String>, usmap_path: &str, mod_path: &str, colors_only: Option<bool>) -> Result<Option<KoMod>, String> {
    let _one = ONE.lock().await;
    let Some((utoc, assets)) = mod_assets(mod_path).await else { return Ok(None) };
    if !is_ko_only(&assets) {
        return Ok(None);
    }
    let paks = paks?;
    if crate::xtra_native_route::enabled() {
        crate::xtra_extract::check_iostore(&utoc)?; // neither reader gets it
    }
    let usmap_path = usmap_path.to_string();
    // the editor's read has its own folder, so a preview reading its files at the same time keeps them
    let (dir, generation) = build_dir(&paks, &usmap_path, "");
    let name = if colors_only == Some(true) { "mod-open" } else { "mod" };
    let mut base = fresh_base(&dir, name).ok_or("The mod's folder could not be made")?;
    let native = {
        let (paks, usmap, base, utoc, made) = (paks.clone(), usmap_path.clone(), base.clone(), utoc.clone(), hero_cache::entries(&dir).collect::<Vec<_>>());
        natively(mod_path, move || {
            let own = read::own(&utoc)?;
            let Some(widget) = own.paths().find(|p| is_ko_widget(&format!("{p}.uasset"))).cloned() else { return Ok(None) };
            let game = read::Source::new(&paks, &usmap)?.prompt(&base, &widget, &own, colors_only == Some(true), &made)?;
            Ok(Some((widget, game)))
        }).await?
    };
    if let Some(read) = native {
        let Some((widget, game)) = read else { return Ok(None) };
        return Ok(ko_mod(&base, &widget, &assets, |k| game.iter().any(|g| g == k)));
    }
    if crate::xtra_native_route::enabled() {
        // what our reader wrote before it gave up is not the tool's
        base = fresh_base(&dir, name).ok_or("The mod's folder could not be made")?;
    }
    let (ex, slim) = (base.join("extract"), base.join("slim"));
    let library = readied(&usmap_path);
    let (cached, _) = tokio::join!(read_own(&paks, generation, &utoc, &dir, &ex, &slim, library), ready(&dir, &usmap_path));
    let _ = std::fs::remove_dir_all(&slim); // its hard links would keep a patched game's old containers on disk
    if cached.is_none() {
        // the failed try may hold links into the caches: a new folder, never the same one
        let _ = std::fs::remove_dir_all(&base);
        base = fresh_base(&dir, name).ok_or("The mod's folder could not be made")?;
    }
    let (ex, json, png) = (base.join("extract"), base.join("json"), base.join("png"));
    if cached.is_none() {
        uat(VfxUatRequest { action: "extract_iostore_legacy", game_paks: Some(paks.to_string_lossy().to_string()), mod_path: Some(utoc.to_string_lossy().to_string()), output_path: Some(ex.to_string_lossy().to_string()), with_deps: Some(true), ..Default::default() }, "Reading the mod").await?;
    }
    let from = cached.unwrap_or_default();
    let mut files = Vec::new();
    uassets(&ex, &mut files);
    let text = |p: &PathBuf| p.to_string_lossy().to_string();
    let Some(widget) = files.iter().find(|p| is_ko_widget(&text(p))).cloned() else { return Ok(None) };
    let r = rel(&ex, &widget);
    if prompt_hero(&r).is_none() { return Ok(None) }
    // its dependencies come along too: the materials and textures it points at, which need not be its own hero's
    let mi = |p: &PathBuf| norm(&text(p)).contains("/ui/materials/") && p.file_name().is_some_and(|n| n.to_string_lossy().to_ascii_lowercase().starts_with("mi_"));
    // a game package's JSON and PNG are the hero cache's own files, only the mod's get converted
    let taken = |p: &PathBuf, kind: &str, ext: &str| {
        let r = rel(&ex, p);
        from.get(&norm(&r)).is_some_and(|c| link_or_copy(&c.join(kind).join(format!("{r}.{ext}")), &base.join(kind).join(format!("{r}.{ext}"))).is_some())
    };
    let to_json: Vec<String> = files.iter().filter(|p| (**p == widget || mi(p)) && !taken(p, "json", "json")).map(text).collect();
    let pngs: Vec<String> = files.iter().filter(|p| norm(&text(p)).contains("/ui/textures/") && (colors_only == Some(true) || !taken(p, "png", "png"))).map(text).collect();
    let base_path = Some(ex.to_string_lossy().to_string());
    uat(VfxUatRequest { action: "batch_to_json", file_paths: Some(to_json), usmap_path: Some(&usmap_path), output_path: Some(json.to_string_lossy().to_string()), base_path: base_path.clone(), ..Default::default() }, "Reading the mod's KO prompt").await?;
    if !pngs.is_empty() && colors_only != Some(true) {
        uat(VfxUatRequest { action: "batch_extract_texture_png", file_paths: Some(pngs), usmap_path: Some(&usmap_path), output_path: Some(png.to_string_lossy().to_string()), base_path, parallel: Some(true), ..Default::default() }, "Reading the mod's textures").await?;
    }
    Ok(ko_mod(&base, &r, &assets, |k| from.contains_key(&norm(&format!("Marvel/Content/{}", k.trim_start_matches("/Game/"))))))
}

/// The hero a prompt's folder is named after.
fn prompt_hero(widget: &str) -> Option<String> {
    widget.split('/').rev().nth(1).filter(|id| id.chars().all(|c| c.is_ascii_digit())).map(str::to_string)
}

/// What a read left under `base`. `game`: whether a package path is the game's own.
fn ko_mod(base: &Path, widget: &str, assets: &[String], game: impl Fn(&String) -> bool) -> Option<KoMod> {
    let hero = prompt_hero(widget)?;
    let json = base.join("json");
    let out = json.join(format!("{widget}.json"));
    if !out.exists() {
        return None;
    }
    let stem = widget.rsplit('/').next().unwrap_or_default();
    let (materials, textures) = (listed(&json, "json").into_iter().filter(|(k, _)| !k.ends_with(stem)).collect::<Vec<_>>(), listed(&base.join("png"), "png"));
    let game = materials.iter().chain(&textures).map(|(k, _)| k).filter(|k| game(k)).cloned().collect();
    Some(KoMod {
        hero,
        widget_json: out.to_string_lossy().replace('\\', "/"),
        materials,
        textures,
        game,
        own_parts: assets.iter().any(|a| is_ko_part(a)),
    })
}

/// the WebM comes as the raw body, not a JSON array of numbers, with its mod key in the key header
#[tauri::command]
pub fn xtra_ko_save_preview(app: tauri::AppHandle, request: tauri::ipc::Request<'_>) -> Result<(), String> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else { return Err("Not a preview".into()) };
    let key = request.headers().get("key").and_then(|k| k.to_str().ok()).and_then(|k| urlencoding::decode(k).ok()).map(|k| k.into_owned()).unwrap_or_default();
    if key.is_empty() || key.contains(['/', '\\', ':']) || key.contains("..") || bytes.get(0..4) != Some(&[0x1A, 0x45, 0xDF, 0xA3][..]) {
        return Err("Not a preview".into());
    }
    let dir = crate::app_dir().join("previews");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    for x in ["png", "webp"] {
        let _ = std::fs::remove_file(dir.join(format!("{key}.{x}"))); // the newer file wins anyway, an old one only confuses
    }
    std::fs::write(dir.join(format!("{key}.webm")), bytes).map_err(|e| e.to_string())?;
    let _ = app.emit("mod-preview-ready", key);
    Ok(())
}

/// What koPreview.ts tells a mod's saved clip from another mod's of the same name by.
#[derive(Serialize)]
pub struct KoClip {
    /// the mod's files now: their sizes and times, not where they are. None: no file found
    source: Option<String>,
    /// a clip of that name is saved
    saved: bool,
    /// and none of the mod's files is newer
    newer: bool,
}

/// A mod's files as they are now, and whether the clip saved under its name is newer.
#[tauri::command]
pub fn xtra_ko_preview_fresh(mod_path: String, key: String) -> KoClip {
    let named = !(key.is_empty() || key.contains(['/', '\\', ':']) || key.contains(".."));
    let clip = named.then(|| crate::app_dir().join("previews").join(format!("{key}.webm")));
    clip_of(Path::new(&mod_path), clip.as_deref())
}

fn clip_of(path: &Path, clip: Option<&Path>) -> KoClip {
    let look = |p: &Path| std::fs::metadata(p).ok().and_then(|m| Some((m.len(), m.modified().ok()?)));
    let saved = clip.and_then(look).map(|(_, at)| at);
    let files: Vec<_> = [path.to_path_buf(), crate::xtra_bundle::companion(path, "utoc"), crate::xtra_bundle::companion(path, "ucas")].iter().filter_map(|p| look(p)).collect();
    let ns = |t: &std::time::SystemTime| t.duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    KoClip {
        source: (!files.is_empty()).then(|| files.iter().map(|(len, at)| format!("{len}:{}", ns(at))).collect::<Vec<_>>().join(" ")),
        saved: saved.is_some(),
        newer: !files.is_empty() && saved.is_some_and(|clip| files.iter().all(|(_, at)| *at <= clip)), // no file found: no evidence, render it
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clip_is_told_from_one_of_a_same_named_mod() {
        let d = tempfile::tempdir().unwrap();
        let pak = |folder: &str| d.path().join(folder).join("Gold.pak");
        for (folder, ucas) in [("A", "one"), ("B", "another")] {
            std::fs::create_dir(d.path().join(folder)).unwrap();
            for (ext, bytes) in [("pak", "p"), ("utoc", "t"), ("ucas", ucas)] { std::fs::write(pak(folder).with_extension(ext), bytes).unwrap(); }
        }
        let clip = d.path().join("Gold.webm");
        assert!(!clip_of(&pak("A"), Some(&clip)).saved);
        std::fs::write(&clip, "clip").unwrap();
        let (a, b) = (clip_of(&pak("A"), Some(&clip)), clip_of(&pak("B"), Some(&clip)));
        assert!(a.saved && a.newer && b.newer, "the times alone say the clip is both mods'");
        assert!(a.source.is_some() && a.source != b.source);
        std::fs::rename(pak("A"), pak("A").with_extension("bak_repak")).unwrap();
        assert_eq!(clip_of(&pak("A").with_extension("bak_repak"), Some(&clip)).source, a.source, "turned off it is the same mod");
        let gone = clip_of(&d.path().join("Gone.pak"), Some(&clip));
        assert!(gone.source.is_none() && !gone.newer);
    }

    #[test]
    fn the_game_is_read_only_when_a_needed_package_is_not_cached() {
        let cached: std::collections::HashMap<String, ()> = [("marvel/content/ui/a".to_string(), ())].into();
        let mut needed: std::collections::BTreeSet<String> = ["Marvel/Content/UI/A".to_string()].into();
        assert!(all_cached(&needed, &cached));
        needed.insert("Marvel/Content/UI/B".into());
        assert!(!all_cached(&needed, &cached));
        assert!(all_cached(&Default::default(), &std::collections::HashMap::<String, ()>::new()));
    }

    #[test]
    fn importing_with_new_mappings_keeps_the_editors_prompt() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("editor");
        std::fs::create_dir(&dir).unwrap();
        let png = dir.join("pending.png");
        std::fs::write(&png, b"active").unwrap();
        active_prompts().insert(dir.clone());
        sweep(t.path(), &t.path().join("import"), "");
        assert!(png.is_file());
        active_prompts().remove(&dir);
        sweep(t.path(), &t.path().join("next"), "");
        assert!(!dir.exists());
    }

    #[test]
    fn importing_with_new_mappings_preserves_active_widget_extraction() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path();
        let widgets = root.join("widgets-current");
        let prompt = root.join("new-mappings");
        for dir in [&widgets, &prompt] { std::fs::create_dir(dir).unwrap(); }
        let file = widgets.join("active.uasset");
        std::fs::write(&file, "active").unwrap();
        sweep(root, &prompt, "");
        sweep(root, &root.join("logos-current"), "logos-");
        assert!(file.is_file());
        sweep(root, &root.join("widgets-next"), "widgets-");
        assert!(!widgets.exists() && prompt.exists());
    }

    #[test]
    fn the_next_load_releases_interrupted_container_links() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("ko");
        let game = t.path().join("game.ucas");
        std::fs::write(&game, b"original").unwrap();
        let slim = slim_dir(&root).unwrap().into_path();
        std::fs::hard_link(&game, slim.join("game.ucas")).unwrap();
        let current = root.join("current");
        std::fs::create_dir(&current).unwrap();
        sweep(&root, &root.join("logos-current"), "logos-");
        assert!(slim.is_dir());
        sweep(&root, &current, "");
        assert!(!slim.exists() && current.is_dir());
        assert_eq!(std::fs::read(game).unwrap(), b"original");
    }

    #[test]
    fn a_half_copied_mod_in_paks_falls_back_to_uasset_tool_instead_of_failing() {
        let d = tempfile::tempdir().unwrap();
        let m = crate::xtra_iostore_read::tests::made(&[1, 2, 3], 64);
        std::fs::write(d.path().join("pakchunk0-Windows.utoc"), &m.utoc).unwrap();
        std::fs::write(d.path().join("pakchunk0-Windows.ucas"), &m.ucas).unwrap();
        let g = |p: &Path| crate::xtra_iostore_read::generation_hash(&crate::xtra_iostore_read::game_stamps(p));
        assert!(game_index(d.path(), g(d.path())).is_some(), "the whole game is read natively");
        std::fs::write(d.path().join("z_mod_P.utoc"), &m.utoc).unwrap();
        assert!(game_index(d.path(), g(d.path())).is_none(), "UAssetTool reads it, never an error");
        assert!(hero_inputs(d.path(), "Marvel/Content/X").is_none());
    }

    #[test]
    #[ignore = "compares stock prompts from the installed game"]
    fn ko_shared_decode_bench() {
        use sha2::{Digest, Sha256};
        let (Some(paks), Ok(usmap)) = (std::env::var_os("REPAKXTRA_BENCH_PAKS").map(PathBuf::from), std::env::var("REPAKXTRA_BENCH_USMAP")) else { return };
        crate::xtra_vfx::tune_dotnet_gc();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let d = tempfile::tempdir().unwrap();
        let widget = |id| format!("{WIDGETS}{id}/WBP_Battle_Kill_{id}_V3");
        let seed = d.path().join("seed");
        let base = d.path().join("second");
        for (dir, id) in [(&seed, 1056), (&base, 1026)] {
            rt.block_on(extract_hero(&paks, &dir.join("extract"), &widget(id))).unwrap();
        }
        rt.block_on(decode_hero(&seed, &widget(1056), &usmap, &[], |_| {})).unwrap();
        let mut expected = None;
        for _ in 0..5 {
            for previous in [&[][..], std::slice::from_ref(&seed)] {
                for kind in ["json", "png"] {
                    let dir = base.join(kind);
                    if dir.exists() { std::fs::remove_dir_all(dir).unwrap(); }
                }
                let t = std::time::Instant::now();
                let (json, png) = rt.block_on(decode_hero(&base, &widget(1026), &usmap, previous, |_| {})).unwrap();
                let ms = t.elapsed().as_millis();
                let mut digests = Vec::new();
                for (kind, count) in [("json", 33), ("png", 44)] {
                    let dir = base.join(kind);
                    let mut files: Vec<_> = walkdir::WalkDir::new(&dir).into_iter().map(Result::unwrap)
                        .filter(|e| e.file_type().is_file()).map(|e| e.into_path()).collect();
                    files.sort();
                    assert_eq!(files.len(), count);
                    let mut hash = Sha256::new();
                    for p in files {
                        hash.update(p.strip_prefix(&dir).unwrap().to_string_lossy().as_bytes());
                        hash.update(std::fs::read(p).unwrap());
                    }
                    digests.push(format!("{:x}", hash.finalize()));
                }
                assert_eq!(expected.get_or_insert_with(|| digests.clone()), &digests);
                println!("[ko shared] {json} JSON {png} PNG {ms} ms sha256 {digests:?}");
            }
        }
    }

    #[test]
    #[ignore = "reads the installed game"]
    fn ko_hero_matches_full_extract() {
        use sha2::{Digest, Sha256};
        let Some(paks) = std::env::var_os("REPAKXTRA_BENCH_PAKS").map(PathBuf::from) else { return };
        let widget = std::env::var("REPAKXTRA_BENCH_WIDGET").unwrap_or_else(|_| format!("{WIDGETS}1026/WBP_Battle_Kill_1026_V3"));
        crate::xtra_vfx::tune_dotnet_gc();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let d = tempfile::tempdir().unwrap();
        let (full, chosen) = (d.path().join("full"), d.path().join("chosen"));
        rt.block_on(extract(&paks, &full, vec![widget.clone()], true)).unwrap();
        let (slim, needed) = hero_inputs(&paks, &widget).unwrap();
        assert!(needed.containers.len() < crate::xtra_iostore_read::game_containers(&paks).len());
        rt.block_on(extract(slim.path(), &chosen, needed.packages.into_iter().collect(), true)).unwrap();
        let files = |root: &Path| walkdir::WalkDir::new(root).into_iter().map(Result::unwrap)
            .filter(|e| e.file_type().is_file()).map(|e| {
                (e.path().strip_prefix(root).unwrap().to_owned(), Sha256::digest(std::fs::read(e.path()).unwrap()))
            }).collect::<std::collections::BTreeMap<_, _>>();
        let expected = files(&full);
        assert!(!expected.is_empty());
        let result = files(&chosen);
        assert_eq!(expected.len(), result.len());
        for (name, digest) in &expected {
            assert_eq!(result.get(name), Some(digest), "{name:?}");
        }
        println!("[ko gate] {} identical files", expected.len());
    }

    /// `REPAKXTRA_KO_MODS` lists KO prompt mods split by `|`: each read by the tool and here. The JSON goes under `REPAKXTRA_OUT` for the editor's own compare.
    #[test]
    #[ignore = "needs the installed game, mods and the tool"]
    fn a_mod_is_read_as_the_tool_reads_it() {
        let (Some(paks), Ok(usmap), Ok(mods), Some(out)) = (std::env::var_os("REPAKXTRA_BENCH_PAKS").map(PathBuf::from), std::env::var("REPAKXTRA_BENCH_USMAP"), std::env::var("REPAKXTRA_KO_MODS"), std::env::var_os("REPAKXTRA_OUT").map(PathBuf::from)) else { return };
        let rounds: usize = std::env::var("REPAKXTRA_ROUNDS").ok().and_then(|n| n.parse().ok()).unwrap_or(1);
        crate::xtra_vfx::tune_dotnet_gc();
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(ready(&dir_of(&paks, &usmap, "").0, &usmap));
        let mut bad = Vec::new();
        for m in mods.split('|') {
            let stem = Path::new(m).file_stem().unwrap().to_string_lossy().into_owned();
            let (mut took, mut read) = ([vec![], vec![]], [None, None]);
            for turn in 0..rounds * 2 {
                std::env::set_var(crate::xtra_native_route::SWITCH, (turn % 2).to_string());
                let t = std::time::Instant::now();
                let r = rt.block_on(read_mod(Ok(paks.clone()), &usmap, m, None)).unwrap_or_else(|e| { println!("[ko mod] {stem}: {e}"); None });
                took[turn % 2].push(t.elapsed().as_secs_f64() * 1000.0);
                read[turn % 2] = r.map(|r| {
                    let json = out.join(["tool", "ours"][turn % 2]).join(&stem).join("json");
                    std::fs::create_dir_all(&json).unwrap();
                    for (k, p) in r.materials.iter().chain([&("widget".to_string(), r.widget_json.clone())]) {
                        std::fs::copy(p, json.join(format!("{}.json", if k == "widget" { "WBP_widget" } else { k.rsplit('/').next().unwrap() }))).unwrap();
                    }
                    let pictures: Vec<_> = r.textures.iter().map(|(k, p)| (k.clone(), rgba(&std::fs::read(p).unwrap()))).collect();
                    let materials: Vec<_> = r.materials.iter().map(|(k, _)| k.clone()).collect();
                    (r.hero, r.own_parts, materials, pictures)
                });
            }
            let range = |v: &mut Vec<f64>| { v.sort_by(f64::total_cmp); format!("{:.0} ({:.0} to {:.0})", v[v.len() / 2], v[0], v[v.len() - 1]) };
            let [a, b] = &mut took;
            println!("[ko mod] {stem}: {} then {} ms, {:?}", range(a), range(b), read[1].as_ref().map(|r| (&r.0, r.1, r.2.len(), r.3.len())));
            let [Some(tool), Some(ours)] = &read else { bad.push(format!("{stem}: read by one only")); continue };
            // the tool also reads a material's parent and its pictures, which nothing draws
            let more: Vec<_> = tool.2.iter().chain(tool.3.iter().map(|p| &p.0)).filter(|k| !ours.2.contains(k) && !ours.3.iter().any(|p| p.0 == **k)).collect();
            println!("[ko mod] {stem}: only the tool reads {more:?}");
            if (&tool.0, tool.1) != (&ours.0, ours.1) || !ours.2.iter().all(|k| tool.2.contains(k)) || !ours.3.iter().all(|p| tool.3.contains(p)) {
                bad.push(format!("{stem}: another hero, part, material, or picture"));
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }

    /// times a cold KO prompt load's three steps, run by hand with the REPAKXTRA_BENCH_PAKS and REPAKXTRA_BENCH_USMAP variables
    #[test]
    #[ignore]
    fn ko_bench() {
        let (Some(paks), Ok(usmap)) = (std::env::var_os("REPAKXTRA_BENCH_PAKS").map(PathBuf::from), std::env::var("REPAKXTRA_BENCH_USMAP")) else { return };
        let widget = std::env::var("REPAKXTRA_BENCH_WIDGET").unwrap_or_else(|_| format!("{WIDGETS}1026/WBP_Battle_Kill_1026_V3"));
        crate::xtra_vfx::tune_dotnet_gc();
        let rt = tokio::runtime::Runtime::new().unwrap();
        if std::env::var_os("REPAKXTRA_BENCH_WARM").is_some() {
            rt.block_on(crate::xtra_vfx::xtra_vfx_warm(paks.to_string_lossy().into_owned()));
        }
        let d = tempfile::tempdir().unwrap();
        let (ex, json, png) = (d.path().join("extract"), d.path().join("json"), d.path().join("png"));
        let mut clock = std::time::Instant::now();
        let mut lap = |what: &str| { println!("[ko timing] {what}: {:.2} s", clock.elapsed().as_secs_f32()); clock = std::time::Instant::now(); };
        rt.block_on(extract_hero(&paks, &ex, &widget)).unwrap();
        let mut files = Vec::new();
        uassets(&ex, &mut files);
        let bytes: u64 = walkdir::WalkDir::new(&ex).into_iter().flatten().filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len()).sum();
        lap(&format!("extract with dependencies ({} packages, {} MB)", files.len(), bytes / 1_048_576));
        let ui = |p: &PathBuf, dir: &str| rel(&ex, p).starts_with(&format!("Marvel/Content/Marvel/UI/{dir}/"));
        let name = |p: &PathBuf| p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        let to_json: Vec<String> = files.iter().filter(|p| rel(&ex, p) == widget || (ui(p, "Materials") && name(p).starts_with("mi_"))).map(|p| p.to_string_lossy().to_string()).collect();
        let pngs: Vec<String> = files.iter().filter(|p| ui(p, "Textures")).map(|p| p.to_string_lossy().to_string()).collect();
        let (nj, np) = (to_json.len(), pngs.len());
        let base_path = Some(ex.to_string_lossy().to_string());
        rt.block_on(uat(VfxUatRequest { action: "batch_to_json", file_paths: Some(to_json), usmap_path: Some(&usmap), output_path: Some(json.to_string_lossy().to_string()), base_path: base_path.clone(), ..Default::default() }, "json")).unwrap();
        lap(&format!("{nj} files to JSON"));
        let data = rt.block_on(uat(VfxUatRequest { action: "batch_extract_texture_png", file_paths: Some(pngs.clone()), usmap_path: Some(&usmap), output_path: Some(png.to_string_lossy().to_string()), base_path: base_path.clone(), parallel: Some(true), ..Default::default() }, "png")).unwrap();
        lap(&format!("{np} textures to PNG"));
        {
            use sha2::{Digest, Sha256};
            let mut made: Vec<PathBuf> = walkdir::WalkDir::new(&png).into_iter().flatten().filter(|e| e.file_type().is_file()).map(|e| e.into_path()).collect();
            made.sort();
            let mut all = Sha256::new();
            for f in &made {
                all.update(f.strip_prefix(&png).unwrap().to_string_lossy().as_bytes());
                all.update(std::fs::read(f).unwrap());
            }
            println!("[ko out] {} PNG files, sha256 {:x}", made.len(), all.finalize());
        }
        // the largest ones, each alone: which textures the time is in
        let mut sized: Vec<(u64, String, String)> = data.as_array().or_else(|| data.get("results").and_then(|r| r.as_array())).into_iter().flatten()
            .map(|r| (r["width"].as_u64().unwrap_or(0) * r["height"].as_u64().unwrap_or(0), format!("{}x{} {}", r["width"], r["height"], r["pixel_format"]), r["file"].as_str().unwrap_or_default().to_string())).collect();
        sized.sort();
        sized.reverse();
        println!("[ko textures] {} results, pixels in all: {} MP", sized.len(), sized.iter().map(|s| s.0).sum::<u64>() / 1_000_000);
        for (_, what, file) in sized.iter().take(4) {
            let one = d.path().join("one");
            rt.block_on(uat(VfxUatRequest { action: "batch_extract_texture_png", file_paths: Some(vec![file.clone()]), usmap_path: Some(&usmap), output_path: Some(one.to_string_lossy().to_string()), base_path: base_path.clone(), parallel: Some(false), ..Default::default() }, "png")).unwrap();
            lap(&format!("alone: {what} {}", file.rsplit(['/', '\\']).next().unwrap_or_default()));
        }
    }

    fn rgba(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
        let mut r = png::Decoder::new(std::io::Cursor::new(bytes)).read_info().unwrap();
        let mut buf = vec![0; r.output_buffer_size()];
        let f = r.next_frame(&mut buf).unwrap();
        let (w, h) = (f.width, f.height);
        let px = &buf[..f.buffer_size()];
        let out = match (f.color_type, f.bit_depth) {
            (png::ColorType::Rgba, png::BitDepth::Eight) => px.to_vec(),
            (png::ColorType::Rgb, png::BitDepth::Eight) => px.chunks(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
            other => panic!("unexpected PNG layout {other:?}"),
        };
        (w, h, out)
    }

    /// What a launch no longer does with the native routes first: one sample a process.
    #[test]
    #[ignore = "starts UAssetTool"]
    fn what_starting_the_tool_at_launch_costs() {
        let Ok(usmap) = std::env::var("REPAKXTRA_BENCH_USMAP") else { return };
        let megabytes = || {
            let me = sysinfo::get_current_pid().unwrap();
            let mut s = sysinfo::System::new();
            s.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[me]), true);
            s.process(me).unwrap().memory() as f64 / 1_048_576.0
        };
        let before = megabytes();
        let t = std::time::Instant::now();
        uasset_toolkit::init_global_toolkit().unwrap();
        let (started, held) = (t.elapsed().as_secs_f64() * 1e3, megabytes() - before);
        let d = tempfile::tempdir().unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(ready(d.path(), &usmap));
        println!("[tool start] {started:.0} ms and {held:.0} MB, with the mappings {:.0} ms and {:.0} MB", t.elapsed().as_secs_f64() * 1e3, megabytes() - before);
    }

    /// What readWidget walks: every linear color, by export and property names. `to` replaces its red, green, and blue.
    fn colors(asset: &mut serde_json::Value, to: [f32; 3]) -> Vec<serde_json::Value> {
        fn walk(list: &mut serde_json::Value, path: &[String], to: [f32; 3], out: &mut Vec<Vec<String>>) {
            for p in list.as_array_mut().into_iter().flatten() {
                let Some(name) = p["Name"].as_str() else { continue };
                let path = [path, &[name.to_string()]].concat();
                if p["$type"].as_str().is_some_and(|t| t.contains("LinearColorPropertyData")) && p["Value"].is_object() {
                    for (k, v) in ["R", "G", "B"].into_iter().zip(to) { p["Value"][k] = serde_json::json!(v); }
                    out.push(path);
                } else if p["Value"][0]["$type"].is_string() {
                    walk(&mut p["Value"], &path, to, out);
                }
            }
        }
        let mut all = Vec::new();
        for (i, e) in asset["Exports"].as_array_mut().unwrap().iter_mut().enumerate() {
            let mut paths = Vec::new();
            walk(&mut e["Data"], &[], to, &mut paths);
            let object = e["ObjectName"].clone();
            all.extend(paths.into_iter().map(|path| serde_json::json!({ "export": i, "object": object, "path": path, "rgb": to })));
        }
        all
    }

    fn json_file(p: &Path) -> serde_json::Value {
        let b = std::fs::read(p).unwrap();
        serde_json::from_slice(b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&b)).unwrap()
    }

    /// Both routes read and recolor every hero's prompt, or REPAKXTRA_KO's, and leave their JSON in REPAKXTRA_OUT.
    #[test]
    #[ignore = "reads the installed game, and UAssetTool"]
    fn a_prompt_is_read_and_recolored_as_the_tool_does() {
        let (Some(paks), Ok(usmap), Some(out)) = (std::env::var_os("REPAKXTRA_BENCH_PAKS").map(PathBuf::from), std::env::var("REPAKXTRA_BENCH_USMAP"), std::env::var_os("REPAKXTRA_OUT").map(PathBuf::from)) else { return };
        let only = std::env::var("REPAKXTRA_KO").unwrap_or_default();
        let rounds: usize = std::env::var("REPAKXTRA_ROUNDS").ok().and_then(|n| n.parse().ok()).unwrap_or(1);
        crate::xtra_vfx::tune_dotnet_gc();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let g = crate::xtra_iostore_read::generation_hash(&crate::xtra_iostore_read::game_stamps(&paks));
        let quiet = crate::vfx_updater::progress::NoOpProgressSink;
        let range = |mut v: Vec<f64>| { v.sort_by(f64::total_cmp); format!("{:.0} ({:.0} to {:.0})", v[v.len() / 2], v[0], v[v.len() - 1]) };
        let ms = |t: std::time::Instant| t.elapsed().as_secs_f64() * 1000.0;
        let mut bad = Vec::new();
        for h in heroes_listed(&paks, g).unwrap() {
            let stem = h.widget.rsplit('/').next().unwrap().to_string();
            if !only.is_empty() && !only.split(' ').any(|o| o == stem) { continue; }
            let (tool, ours) = (out.join("tool").join(&stem), out.join("ours").join(&stem));
            let (mut read, mut write) = ([vec![], vec![]], [vec![], vec![]]);
            let mut done: Result<(), String> = Ok(());
            for _ in 0..rounds {
                for d in [&tool, &ours] { let _ = std::fs::remove_dir_all(d); std::fs::create_dir_all(d.join("pack")).unwrap(); }
                let t = std::time::Instant::now();
                rt.block_on(async { extract_hero(&paks, &tool.join("extract"), &h.widget).await?; decode_hero(&tool, &h.widget, &usmap, &[], |_| ()).await }).unwrap();
                read[0].push(ms(t));
                let t = std::time::Instant::now();
                done = read::Source::new(&paks, &usmap).and_then(|s| s.prompt(&ours, &h.widget, &read::Own::default(), false, &[])).map(|_| ());
                read[1].push(ms(t));
                if done.is_err() { break; }

                let widget = tool.join("json").join(format!("{}.json", h.widget));
                let t = std::time::Instant::now();
                let mut json = json_file(&widget);
                let paints = colors(&mut json, [0.25, 0.5, 0.75]);
                let edited = tool.join("edited").join(format!("{}.json", h.widget));
                std::fs::create_dir_all(edited.parent().unwrap()).unwrap();
                std::fs::write(&edited, serde_json::to_vec(&json).unwrap()).unwrap();
                let s = |p: PathBuf| p.to_string_lossy().to_string();
                let utoc = rt.block_on(async {
                    crate::vfx_updater::pipeline::step_convert_json_to_uassets(Path::new(""), &usmap, &s(tool.join("edited")), &s(tool.join("out")), &quiet).await?;
                    let unread = crate::xtra_mi_layout::verify(&usmap, &s(tool.join("out")), &[h.widget.clone()], &s(tool.join("edited")), &s(tool.clone()), &quiet).await?;
                    assert!(unread.is_empty());
                    crate::vfx_updater::pipeline::step_pack_to_iostore(Path::new(""), &usmap, &s(tool.join("out")), &s(tool.join("pack/a")), Some(&[format!("{}.uasset", h.widget)]), &quiet).await
                }).unwrap();
                write[0].push(ms(t));
                let paints: Vec<read::Paint> = serde_json::from_value(serde_json::Value::Array(paints)).unwrap();
                let t = std::time::Instant::now();
                done = (|| {
                    let source = read::Source::new(&paks, &usmap)?;
                    source.export(&h.widget, &paints, &ours.join("pack/a"))?;
                    write[1].push(ms(t));
                    // both packs by one reader: the same exports and values
                    let mut made = Vec::new();
                    for (utoc, to) in [(PathBuf::from(&utoc), tool.join("back")), (ours.join("pack/a.utoc"), ours.join("back"))] {
                        source.prompt(&to, &h.widget, &read::own(&utoc)?, true, &[])?;
                        made.push(json_file(&to.join("json").join(format!("{}.json", h.widget))));
                    }
                    let same = made[0]["Exports"].as_array().unwrap().iter().zip(made[1]["Exports"].as_array().unwrap()).all(|(a, b)| a["ObjectName"] == b["ObjectName"] && a["Data"] == b["Data"]);
                    if !same || made[0]["Exports"].as_array().map(Vec::len) != made[1]["Exports"].as_array().map(Vec::len) { return Err("the packs differ".into()); }
                    Ok(())
                })();
                if done.is_err() { break; }
            }
            let mut pictures = 0;
            for (k, ours) in listed(&ours.join("png"), "png") {
                let theirs = tool.join("png").join(format!("Marvel/Content/{}.png", k.trim_start_matches("/Game/")));
                match std::fs::read(&theirs) {
                    Ok(t) if rgba(&t) == rgba(&std::fs::read(&ours).unwrap()) => pictures += 1,
                    Ok(_) => bad.push(format!("{stem}: {k} has other pixels")),
                    Err(_) => bad.push(format!("{stem}: {k} is not in the tool's")),
                }
            }
            // only the JSON is compared later
            for side in [&tool, &ours] { for d in ["extract", "png", "out", "edited", "pack", "back"] { let _ = std::fs::remove_dir_all(side.join(d)); } }
            if let Err(why) = done { bad.push(format!("{stem}: {why}")); println!("[ko] {stem} refused: {why}"); continue; }
            let [a, b] = read; let [c, d] = write;
            println!("[ko] {stem}: read {} then {} ms, recolor {} then {} ms, {pictures} pictures the same", range(a), range(b), range(c), range(d));
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }

    /// A KO prompt mod whose file list leads out of its folders is refused by both routes, and nothing is written there.
    #[test]
    #[ignore = "needs the game and its mappings"]
    fn a_prompt_listed_outside_its_folders_writes_nothing() {
        use crate::xtra_container_write::{chunk_id, empty_pak, package_id, store_of, write, Chunk, PACKAGE_DATA};
        let (Some(paks), Ok(usmap)) = (std::env::var_os("REPAKXTRA_BENCH_PAKS").map(PathBuf::from), std::env::var("REPAKXTRA_BENCH_USMAP")) else { return };
        let key = crate::xtra_iostore_read::aes_key();
        let g = crate::xtra_iostore_read::generation_hash(&crate::xtra_iostore_read::game_stamps(&paks));
        let widget = heroes_listed(&paks, g).unwrap().swap_remove(0).widget;
        let data = crate::xtra_iostore_read::Index::stock(&paks, &key).unwrap().package(&game_path(&widget), &key).unwrap();
        let package = crate::xtra_zen::Package::read(&data).unwrap();
        let d = tempfile::tempdir().unwrap();
        let (outside, rest) = (d.path().join("outside"), widget.strip_prefix("Marvel/Content/").unwrap());
        // up from in/json/Marvel/Content, and by a drive
        let drive = outside.to_string_lossy().replace('\\', "/");
        for (n, listed) in [format!("Marvel/Content/../../../../outside/Marvel/Content/{rest}"), format!("{drive}/Marvel/Content/{rest}")].iter().enumerate() {
            let utoc = d.path().join(format!("Crafted{n}_9999999_P.utoc"));
            let chunk = Chunk { id: chunk_id(package_id(&package.own_name().unwrap()), PACKAGE_DATA), path: Some(format!("{listed}.uasset")), data: data.clone(), store: Some(store_of(&package).unwrap()) };
            write(&utoc, &[chunk], &|_| None).unwrap();
            std::fs::write(utoc.with_extension("pak"), empty_pak(&key)).unwrap();
            let read = read::own(&utoc).and_then(|own| {
                let widget = own.paths().next().unwrap().clone();
                read::Source::new(&paks, &usmap)?.prompt(&d.path().join("in"), &widget, &own, true, &[])
            });
            assert!(!outside.exists(), "{listed}: written outside");
            assert!(read.is_err(), "{listed}: read");
            if crate::xtra_native_route::enabled() {
                let whole = tokio::runtime::Runtime::new().unwrap().block_on(read_mod(Ok(paks.clone()), &usmap, &utoc.with_extension("pak").to_string_lossy(), Some(true)));
                assert!(whole.is_err_and(|e| e.contains("outside its own folders")), "{listed}: given to the tool");
                assert!(!outside.exists(), "{listed}: written outside by the tool");
            }
        }
    }

    /// The reader matches UAssetTool's hero list and logos on the installed game (needs REPAKXTRA_BENCH_PAKS and REPAKXTRA_BENCH_USMAP)
    #[test]
    #[ignore = "reads the installed game, and UAssetTool"]
    fn ko_reader_matches_uasset_tool() {
        let (Some(paks), Ok(usmap)) = (std::env::var_os("REPAKXTRA_BENCH_PAKS").map(PathBuf::from), std::env::var("REPAKXTRA_BENCH_USMAP")) else { return };
        crate::xtra_vfx::tune_dotnet_gc();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("widgets");
        rt.block_on(extract(&paks, &dir, vec![WIDGETS.to_string()], false)).unwrap();
        let old = sorted_heroes(heroes_in(&dir));
        let g = crate::xtra_iostore_read::generation_hash(&crate::xtra_iostore_read::game_stamps(&paks));
        let new = heroes_listed(&paks, g).expect("the reader lists the widgets");
        println!("[ko gate] heroes: old {}, new {}", old.len(), new.len());
        assert!(!old.is_empty());
        assert_eq!(old, new, "same ids, names, widgets, order");

        let (ex, png) = (d.path().join("extract"), d.path().join("png"));
        let rels: Vec<String> = old.iter().filter_map(|h| hero_logo_asset(&h.id).ok()).collect();
        rt.block_on(extract(&paks, &ex, vec!["HeroLogo_Little/img_herologo_".to_string()], false)).unwrap();
        let textures: Vec<String> = rels.iter().map(|r| ex.join(format!("{r}.uasset"))).filter(|p| p.exists()).map(|p| p.to_string_lossy().to_string()).collect();
        rt.block_on(uat(VfxUatRequest { action: "batch_extract_texture_png", file_paths: Some(textures), usmap_path: Some(&usmap), output_path: Some(png.to_string_lossy().to_string()), base_path: Some(ex.to_string_lossy().to_string()), ..Default::default() }, "logos")).unwrap();
        let (mut same, mut fell_back, mut neither) = (0, Vec::new(), 0);
        for (hero, r) in old.iter().zip(&rels) {
            let theirs = std::fs::read(png.join(format!("{r}.png"))).ok();
            let ours = logo_png(&paks, r, g);
            match (theirs, ours) {
                (Some(t), Some(o)) => {
                    let (t, o) = (rgba(&t), rgba(&o));
                    assert_eq!((t.0, t.1), (o.0, o.1), "size of hero {}", hero.id);
                    assert!(t.2 == o.2, "pixels of hero {}", hero.id);
                    same += 1;
                }
                (Some(_), None) => fell_back.push(hero.id.clone()),
                (None, None) => neither += 1,
                (None, Some(_)) => panic!("the reader found a logo UAssetTool did not, hero {}", hero.id),
            }
        }
        println!("[ko gate] logos: {same} pixel-identical, {} fell back to UAssetTool {fell_back:?}, {neither} in neither", fell_back.len());
    }

    /// The KO screen's first open in a fresh process: the hero list, then every hero's logo, with no KO cache files.
    /// Prints one line. Run by hand with REPAKXTRA_BENCH_PAKS and REPAKXTRA_BENCH_USMAP set.
    #[test]
    #[ignore = "times the installed game"]
    fn ko_first_open_bench() {
        let (Some(paks), Ok(usmap)) = (std::env::var_os("REPAKXTRA_BENCH_PAKS").map(PathBuf::from), std::env::var("REPAKXTRA_BENCH_USMAP")) else { return };
        crate::xtra_vfx::tune_dotnet_gc();
        let _ = std::fs::remove_dir_all(root());
        let rt = tokio::runtime::Runtime::new().unwrap();
        let start = std::time::Instant::now();
        let heroes = rt.block_on(list_heroes(&paks, &usmap)).unwrap();
        let listed = start.elapsed();
        let mut logos = 0;
        // the app asks only for heroes newer than the community icon set: the newest few
        let few = std::env::var("REPAKXTRA_BENCH_LOGOS").ok().and_then(|n| n.parse().ok()).unwrap_or(3);
        let mut newest: Vec<&KoHero> = heroes.iter().collect();
        newest.sort_by(|a, b| b.id.cmp(&a.id));
        for h in newest.into_iter().take(few) {
            if let Ok(rel) = hero_logo_asset(&h.id) {
                logos += rt.block_on(hero_logo(&paks, &usmap, h.id.clone(), rel)).is_ok() as usize;
            }
        }
        println!("[ko first open] {} heroes in {} ms, {logos} logos, total {} ms", heroes.len(), listed.as_millis(), start.elapsed().as_millis());
        for source in ["memory", "disk"] {
            if source == "disk" { hero_list::forget(); }
            let t = std::time::Instant::now();
            assert_eq!(rt.block_on(list_heroes(&paks, &usmap)).unwrap(), heroes);
            println!("[ko repeat] {source} {} ms", t.elapsed().as_millis());
        }
    }

    #[test]
    fn hero_logos_only_accept_game_ids() {
        assert!(hero_logo_asset("1069").unwrap().ends_with("img_herologo_1069_logo"));
        for id in ["", "../x", "1069/", "abcd", "1069001"] {
            assert!(hero_logo_asset(id).is_err(), "{id}");
        }
    }

    #[test]
    fn portrait_matches_the_ko_hero_only() {
        let widget = "Marvel/Content/Marvel/UI/Blueprints/Battle/Custom/1026/WBP_Battle_Kill_1026_V3.uasset".to_string();
        assert_eq!(portrait_hero(&[widget.clone()]).as_deref(), Some("1026"));
        assert_eq!(portrait_hero(&[widget.to_uppercase().replace('/', "\\")]).as_deref(), Some("1026"));
        assert_eq!(portrait_hero(&[widget.replace("Custom/1026", "Custom/1022")]), None);
        assert_eq!(portrait_hero(&[widget.clone(), widget.replace("1026", "1022")]), None);
        assert_eq!(portrait_hero(&[widget, "Marvel/Content/Marvel/Characters/1026/Meshes/SK_1026.uasset".into()]), None);
        assert_eq!(portrait_hero(&[]), None);
    }

    #[test]
    fn widget_paths_and_versions() {
        assert_eq!(version("a/WBP_Battle_Kill_1026_V3"), 3);
        assert_eq!(game_path("Marvel/Content/Marvel/UI/X"), "/Game/Marvel/UI/X");
        assert!(is_ko_widget("Marvel/Content/Marvel/UI/Blueprints/Battle/Custom/1064/WBP_Battle_Kill_1064_V3.uasset"));
        assert!(is_ko_part("Marvel/Content/Marvel/UI/Textures/Battle/Kill/Custom_Kill/1064/fb_battlekill_1064_vx02loop.uasset"));
        assert!(!is_ko_part("Marvel/Content/Marvel/Characters/1026/Meshes/SK_1026.uasset"));
        let w = "Marvel/Content/Marvel/UI/Blueprints/Battle/Custom/1064/WBP_Battle_Kill_1064_V3.uasset".to_string();
        let t = "Marvel/Content/Marvel/UI/Textures/Battle/Kill/Custom_Kill/1064/fb.uasset".to_string();
        assert!(is_ko_only(&[w.clone(), t.clone()]));
        assert!(!is_ko_only(&[t.clone()]));
        assert!(!is_ko_only(&[w, t, "Marvel/Content/Marvel/Characters/1026/Meshes/SK_1026.uasset".into()]));
    }

    #[test]
    fn newest_widget_per_hero() {
        let dir = std::env::temp_dir().join(format!("ko-test-{}", std::process::id()));
        for f in ["1026/WBP_Battle_Kill_1026_V3", "1026/WBP_Battle_Kill_1026_V4", "1011/WBP_Battle_Kill_1011_V3", "Common/WBP_Other"] {
            let p = dir.join(WIDGETS).join(format!("{f}.uasset"));
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"").unwrap();
        }
        let list = heroes_in(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(list.len(), 2);
        assert!(list.iter().any(|h| h.id == "1026" && h.widget.ends_with("_V4")));
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ko-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn containers_are_linked_never_copied() {
        let (paks, slim) = (scratch("paks"), scratch("slim"));
        for f in ["pakchunk0-WindowsClient.utoc", "pakchunk0-WindowsClient.ucas", "pakchunk0-WindowsClient_s1.ucas", "other.ucas"] {
            std::fs::write(paks.join(f), b"container").unwrap();
        }
        let utoc = paks.join("pakchunk0-WindowsClient.utoc");
        let broken = |_: &Path, _: &Path| Err(std::io::Error::other("different volume"));
        assert!(link_container(&paks, &utoc, &slim, &broken).is_none());
        assert_eq!(std::fs::read_dir(&slim).unwrap().count(), 0, "a failed link must not fall back to a copy");
        assert!(link_container(&paks, &utoc, &slim, &|a, b| std::fs::hard_link(a, b)).is_some());
        assert_eq!(std::fs::read_dir(&slim).unwrap().count(), 3);
        let _ = (std::fs::remove_dir_all(&paks), std::fs::remove_dir_all(&slim));
    }

    #[test]
    fn a_cached_file_is_copied_when_linking_fails() {
        let d = scratch("copy");
        std::fs::write(d.join("a.json"), b"cached").unwrap();
        let broken = |_: &Path, _: &Path| Err(std::io::Error::other("different volume"));
        assert!(place(&d.join("a.json"), &d.join("out/a.json"), &broken, true).is_some());
        assert_eq!(std::fs::read(d.join("out/a.json")).unwrap(), b"cached");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn placing_over_a_link_never_writes_into_the_cache() {
        let d = scratch("through");
        let (cache, other, dest) = (d.join("cache.json"), d.join("other.json"), d.join("ex/a.json"));
        std::fs::write(&cache, b"cached").unwrap();
        std::fs::write(&other, b"new").unwrap();
        assert!(link_or_copy(&cache, &dest).is_some());
        assert!(place(&other, &dest, &|_, _| Err(std::io::Error::other("no links")), true).is_some());
        assert_eq!(std::fs::read(&dest).unwrap(), b"new");
        assert_eq!(std::fs::read(&cache).unwrap(), b"cached");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn each_request_gets_a_new_folder_and_old_ones_go() {
        let d = scratch("fresh");
        let a = fresh_base(&d, "mod").unwrap();
        std::fs::write(a.join("extract/x"), b"1").unwrap();
        std::fs::create_dir_all(d.join("mod-open.1")).unwrap();
        let b = fresh_base(&d, "mod").unwrap();
        assert_ne!(a, b);
        assert!(!a.exists() && b.join("extract").is_dir());
        assert!(d.join("mod-open.1").exists(), "the editor's folder is not this kind");
        let _ = std::fs::remove_dir_all(&d);
    }
}
