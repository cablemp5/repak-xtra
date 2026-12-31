//! repakxtra: makes a Galacta copy of a mod per skin; the copy must hold nothing at a game path, or it replaces the skin for everyone
//! only package headers change: each .uexp is checked byte for byte against its source before packing

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use serde_json::Value;
use tauri::State;

use crate::vfx_updater::uasset_tool::VfxUatRequest;
use crate::xtra_ko::{extract, game_path, rel, uassets, uat};
use crate::AppState;

#[path = "xtra_galacta_native.rs"]
mod native;

/// A GAL_ModSkinConfig data asset from a working Galacta mod, its names made neutral (SkinName and Author empty)
const TEMPLATE: &str = include_str!("../resources/galacta/config-template.json");
const TEMPLATE_DA: &str = "/Game/Marvel/ProjectGalacta/Meshes/1026/1026001/Template/DA_Template";
const TEMPLATE_SK: &str = "/Game/Marvel/ProjectGalacta/Meshes/1026/1026001/Template/SK_Template";
const AUTHOR: &str = "repakxtra";
/// The fields every UAssetAPI export has. A plain `Export` writes nothing itself, then its Extras: the original bytes.
const EXPORT_FIELDS: [&str; 23] = [
    "ObjectName", "OuterIndex", "ClassIndex", "SuperIndex", "TemplateIndex", "ObjectFlags", "SerialSize", "SerialOffset",
    "ScriptSerializationStartOffset", "ScriptSerializationEndOffset", "bForcedExport", "bNotForClient", "bNotForServer",
    "PackageGuid", "IsInheritedInstance", "PackageFlags", "bNotAlwaysLoadedForEditorGame", "bIsAsset", "GeneratePublicHash",
    "SerializationBeforeSerializationDependencies", "CreateBeforeSerializationDependencies",
    "SerializationBeforeCreateDependencies", "CreateBeforeCreateDependencies",
];
/// One run at a time: they share UAssetTool and the work folder.
static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn short(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// "/Game/X" as an extract-relative path, "Marvel/Content/X" (game_path's other way).
fn rel_path(game: &str) -> String {
    format!("Marvel/Content/{}", game.trim_start_matches("/Game/"))
}

/// (hero, skin) of a path in a skin folder, /Game/Marvel/Characters/1026/1026001/...
fn skin_of(path: &str) -> Option<(String, String)> {
    let mut parts = path.strip_prefix("/Game/Marvel/Characters/")?.split('/');
    let (hero, skin) = (parts.next()?, parts.next()?);
    let digits = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
    (digits(hero, 4) && digits(skin, 7) && skin.starts_with(hero) && parts.next().is_some()).then(|| (hero.to_string(), skin.to_string()))
}

fn mesh_of(hero: &str, skin: &str) -> String {
    format!("/Game/Marvel/Characters/{hero}/{skin}/Meshes/SK_{hero}_{skin}")
}

/// What a Galacta copy can be made from: "mesh" (a gameplay mesh), "texture" (textures or materials of a skin), or None.
fn kind_of(files: &[String]) -> Option<&'static str> {
    let mut kind = None;
    for f in files {
        let f = f.replace('\\', "/");
        if f.contains("/ProjectGalacta/") {
            return None; // already a Galacta mod (or a copy this made)
        }
        let Some(at) = f.find("Marvel/Content/") else { continue };
        let path = game_path(f[at..].trim_end_matches(".uasset"));
        let Some((hero, skin)) = skin_of(&path) else { continue };
        if f.ends_with(".uasset") && (path == mesh_of(&hero, &skin) || (short(&path).to_ascii_lowercase().starts_with("sk_") && path.to_ascii_lowercase().ends_with("_lobby"))) {
            kind = Some("mesh");
        } else if kind.is_none() && ["Textures/", "Materials/"].iter().any(|d| path.contains(&format!("/{skin}/{d}"))) {
            kind = Some("texture");
        }
    }
    kind
}

/// what the Galacta window can say about a skin card from the .utoc's file list: (ships a card, changes one skin); a card counts only at a path build() links
fn card_facts(files: &[String]) -> (bool, bool) {
    let paths: Vec<String> = files.iter().filter_map(|f| {
        let f = f.replace('\\', "/");
        let rest = f.get(f.find("Marvel/Content/")?..)?;
        f.ends_with(".uasset").then(|| game_path(rest.trim_end_matches(".uasset")))
    }).collect();
    let skins: HashSet<(String, String)> = paths.iter().filter_map(|path| {
        let (hero, skin) = skin_of(path)?;
        let lobby = path.to_ascii_lowercase().ends_with("_lobby") && short(path).to_ascii_lowercase().starts_with("sk_");
        let parts = ["Textures/", "Materials/"].iter().any(|d| path.contains(&format!("/{skin}/{d}")));
        (path.eq_ignore_ascii_case(&mesh_of(&hero, &skin)) || lobby || parts).then_some((hero, skin))
    }).collect();
    let own = paths.iter().any(|p| skins.iter().any(|(hero, skin)| portrait_path(p, hero, skin)));
    (own, skins.len() == 1)
}

/// A name with only what a Windows file name can hold, for "<name> (Galacta)".
fn file_safe(name: &str) -> String {
    let s: String = name.chars().filter(|c| !c.is_control() && !r#"<>:"/\|?*"#.contains(*c)).collect();
    s.trim().trim_end_matches(['.', ' ']).chars().take(80).collect()
}

/// The UTOC's raw volume and file number, which survives a same-volume rename or priority change.
fn raw_owner_id(utoc: &Path) -> Result<String, String> {
    let (volume, file) = crate::xtra_journal::id(utoc).ok_or("Could not identify this mod's IoStore bundle.")?;
    Ok(format!("G{volume:016x}{file:016x}"))
}

fn is_detached_id(id: &str) -> bool {
    id.starts_with("Gx")
}

fn is_galacta_copy(path: &Path) -> bool {
    let stem = crate::xtra_bundle::stem_of(path);
    let clean = bare(&stem).to_ascii_lowercase();
    clean.ends_with(" (galacta)")
        || clean.rsplit_once(" (galacta g").and_then(|(_, id)| id.strip_suffix(')')).is_some_and(is_owner_id)
}

/// An owner id after its "G": 32 hex digits (raw_owner_id), or "x" and 16 (detached), never a word ("Gold").
fn is_owner_id(id: &str) -> bool {
    let hex = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_hexdigit());
    hex(id, 32) || id.strip_prefix('x').is_some_and(|d| hex(d, 16))
}

fn legacy_portrait_key(path: &Path) -> String {
    crate::xtra_bundle::base(path).to_string_lossy().replace('/', "\\").to_ascii_lowercase()
}

/// `p` as its folder spells it. Windows opens Skin_P.utoc by skin_P.utoc, but Quick Organize counts them as two mods.
fn on_disk(p: &Path) -> PathBuf {
    let names: Vec<PathBuf> = p.parent().and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten().map(|e| e.path()).collect();
    let exact = names.iter().find(|n| n.file_name() == p.file_name());
    exact.or_else(|| names.iter().find(|n| crate::xtra_bundle::same_name(n, p))).cloned().unwrap_or_else(|| p.to_path_buf())
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (a.parent(), b.parent()) {
        (Some(pa), Some(pb)) => crate::xtra_bundle::same_name(pa, pb),
        _ => false,
    }
}

#[derive(Clone, Debug, Default, Serialize, serde::Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PortraitPrefs {
    #[serde(default)]
    pub mode: PortraitMode,
    /// A mod's own choice in place of `mode`: true is Always, false is Off
    #[serde(default)]
    pub overrides: BTreeMap<String, bool>,
    /// mods set to Mod's own by hand, kept beside overrides and not in it, so an older build still reads the store
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub own: BTreeSet<String>,
    #[serde(default)]
    pub pending: BTreeMap<String, bool>,
}

#[derive(Clone, Debug, Default, Serialize, serde::Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct GalactaState {
    #[serde(default)]
    owners: BTreeMap<String, String>,
    #[serde(default)]
    next_id: u64,
    #[serde(default)]
    portraits_saved: bool,
    #[serde(default)]
    portraits: PortraitPrefs,
}

impl GalactaState {
    fn resolve_owner(&self, raw_id: &str) -> String {
        self.owners.get(raw_id).cloned().unwrap_or_else(|| raw_id.to_owned())
    }

    fn effective_portrait_mode(&self, owner: &str, source: Option<&Path>) -> PortraitMode {
        if self.portraits.own.contains(owner) {
            return PortraitMode::Own;
        }
        let override_val = self.portraits.overrides.get(owner).copied().or_else(|| {
            source.and_then(|p| self.portraits.overrides.get(&legacy_portrait_key(p)).copied())
        });
        match override_val {
            Some(true) => PortraitMode::On,
            Some(false) => PortraitMode::Off,
            None => self.portraits.mode,
        }
    }

    fn has_portrait_state(&self, owner: &str, legacy_key: &str) -> bool {
        self.portraits.overrides.contains_key(owner)
            || self.portraits.own.contains(owner)
            || self.portraits.pending.contains_key(owner)
            || self.portraits.overrides.contains_key(legacy_key)
            || self.portraits.pending.contains_key(legacy_key)
    }

    fn transfer_owner(&mut self, old_raw_id: &str, old_legacy_key: &str, new_raw_id: &str) -> String {
        let logical = self.resolve_owner(old_raw_id);
        if let Some(val) = self.portraits.overrides.remove(old_legacy_key) {
            self.portraits.overrides.entry(logical.clone()).or_insert(val);
            self.portraits_saved = true;
        }
        if let Some(val) = self.portraits.pending.remove(old_legacy_key) {
            self.portraits.pending.entry(logical.clone()).or_insert(val);
            self.portraits_saved = true;
        }
        if old_raw_id == new_raw_id {
            return logical;
        }
        // detaches the replaced file ID and its copies in Recently deleted, so kept backups or restores never share the live owner
        self.next_id += 1;
        let detached = format!("Gx{:016x}", self.next_id);
        for (raw, owner) in self.owners.iter_mut() {
            if *owner == logical && raw != new_raw_id { *owner = detached.clone(); }
        }
        self.owners.insert(old_raw_id.to_owned(), detached);
        if new_raw_id == logical {
            self.owners.remove(new_raw_id);
        } else {
            self.owners.insert(new_raw_id.to_owned(), logical.clone());
        }
        logical
    }
}

static STATE_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
thread_local! {
    static TEST_STORE: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
    static FAIL_COMMIT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn store_path() -> PathBuf {
    #[cfg(test)]
    if let Some(path) = TEST_STORE.with(|s| s.borrow().clone()) {
        return path;
    }
    #[cfg(test)]
    {
        return std::env::temp_dir().join(format!("repakxtra-test-galacta-{:?}.json", std::thread::current().id()));
    }
    #[cfg(not(test))]
    {
        crate::app_dir().join("repakxtra-galacta.json")
    }
}

fn load_state(path: &Path) -> Result<GalactaState, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|e| format!("Could not read Galacta settings ({}): {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(GalactaState::default()),
        Err(e) => Err(format!("Could not read Galacta settings ({}): {e}", path.display())),
    }
}

fn save_state(path: &Path, state: &GalactaState) -> Result<(), String> {
    let parent = path.parent().ok_or("Galacta settings path has no folder.")?;
    std::fs::create_dir_all(parent).map_err(|e| format!("Could not save Galacta settings: {e}"))?;
    let tmp = path.with_extension(format!("json.{}.tmp", uuid::Uuid::new_v4()));
    let bytes = serde_json::to_vec_pretty(state).map_err(|e| format!("Could not serialize Galacta settings: {e}"))?;
    use std::io::Write;
    let write_res = std::fs::File::create(&tmp).and_then(|mut f| {
        f.write_all(&bytes)?;
        f.sync_all()
    });
    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("Could not save Galacta settings: {e}"));
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("Could not save Galacta settings: {e}"));
    }
    Ok(())
}

fn owner_id_in(utoc: &Path, state: &GalactaState) -> Result<String, String> {
    Ok(state.resolve_owner(&raw_owner_id(utoc)?))
}

/// The logical Galacta owner for this source UTOC, preserved across same-volume renames and tracked mod replacements.
fn owner_id(utoc: &Path) -> Result<String, String> {
    let raw = raw_owner_id(utoc)?;
    let _guard = STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let state = load_state(&store_path())?;
    Ok(state.resolve_owner(&raw))
}

/// A UTOC's id before a move that may be a copy (another drive), for `carry_owner`.
pub(crate) fn id_before_copy(utoc: &Path) -> Option<String> {
    utoc.extension().is_some_and(|e| e.eq_ignore_ascii_case("utoc")).then(|| raw_owner_id(utoc).ok()).flatten()
}

/// a copied .utoc gets a new file id, so its Galacta owner follows it; never fails the move
pub(crate) fn carry_owner(old_raw: Option<String>, from: &Path, to: &Path) {
    let Some(old_raw) = old_raw else { return };
    let Ok(new_raw) = raw_owner_id(to) else { return };
    if new_raw == old_raw { return }
    let _guard = STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = store_path();
    let Ok(mut state) = load_state(&path) else { return };
    let logical = state.resolve_owner(&old_raw);
    // anyone who converted a mod has the settings file, so their sources are followed even when the copy is already in Recently deleted
    let has_copy = [from, to].iter().filter_map(|p| p.parent()).any(|d| has_existing_copy(d, &logical).unwrap_or(false));
    if !path.is_file() && !has_copy { return }
    state.owners.insert(new_raw, logical);
    if let Err(e) = save_state(&path, &state) {
        crate::ui_log::warn("Galacta", format!("Could not keep the Galacta link of {}: {e}", to.display()));
    }
}

fn ensure_store() {
    let _guard = STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = store_path();
    if !path.exists() {
        let _ = save_state(&path, &GalactaState::default());
    }
}

fn effective_portrait_mode(owner: &str, source: Option<&Path>) -> Result<PortraitMode, String> {
    let _guard = STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let state = load_state(&store_path())?;
    Ok(state.effective_portrait_mode(owner, source))
}

fn has_existing_copy(dir: &Path, owner: &str) -> Result<bool, String> {
    let suffix = format!(" (Galacta {owner})").to_ascii_lowercase();
    for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
        let path = entry.map_err(|e| e.to_string())?.path();
        if !crate::xtra_bundle::is_main(&path) { continue }
        let stem = crate::xtra_bundle::stem_of(&path);
        if bare(&stem).to_ascii_lowercase().ends_with(&suffix) && path.is_file() {
            return Ok(true);
        }
    }
    Ok(false)
}

#[derive(Debug)]
struct OwnerTransfer {
    logical: String,
    old_raw_id: String,
    old_legacy_key: String,
    new_raw_id: String,
}

#[must_use]
pub(crate) struct Replacement {
    transfers: Vec<OwnerTransfer>,
}

impl Replacement {
    pub(crate) fn commit(self) -> Result<(), String> {
        if self.transfers.is_empty() {
            return Ok(());
        }
        #[cfg(test)]
        if FAIL_COMMIT.with(|f| f.replace(false)) {
            return Err("Could not save Galacta settings: injected failure".into());
        }
        let _guard = STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let path = store_path();
        let mut state = load_state(&path)?;
        for transfer in &self.transfers {
            state.transfer_owner(&transfer.old_raw_id, &transfer.old_legacy_key, &transfer.new_raw_id);
        }
        save_state(&path, &state)
    }
}

fn select_transfer(old_utocs: &[&Path], new_staged_utoc: &Path, state: &GalactaState) -> Result<Option<OwnerTransfer>, String> {
    let mut seen_raw = HashSet::new();
    let mut linked: BTreeMap<String, (String, String)> = BTreeMap::new();
    for old in old_utocs {
        if !old.is_file() || is_galacta_copy(old) { continue }
        let Some(dir) = old.parent() else { continue };
        let raw = raw_owner_id(old)?;
        if !seen_raw.insert(raw.clone()) { continue }
        let logical = state.resolve_owner(&raw);
        let legacy = legacy_portrait_key(old);
        let has_active_alias = logical != raw && !is_detached_id(&logical);
        if has_existing_copy(dir, &logical)? || state.has_portrait_state(&logical, &legacy) || has_active_alias {
            linked.entry(logical).or_insert((raw, legacy));
        }
    }
    if linked.len() > 1 {
        return Err("Multiple Galacta-converted mods would be replaced at once. Keep one copy before updating.".into());
    }
    let Some((logical, (old_raw_id, old_legacy_key))) = linked.into_iter().next() else {
        return Ok(None);
    };
    let new_raw_id = raw_owner_id(new_staged_utoc)?;
    Ok(Some(OwnerTransfer { logical, old_raw_id, old_legacy_key, new_raw_id }))
}

/// the state for a replacement, or None when unreadable: an install never fails over Galacta's settings file; the caller holds STATE_LOCK
fn readable_state() -> Option<GalactaState> {
    load_state(&store_path()).map_err(|e| crate::ui_log::warn("Galacta", format!("{e} The Galacta link is not carried over."))).ok()
}

/// Prepare a Galacta ownership transfer for a single staged mod replacement (e.g. Mod Updater `place`).
pub(crate) fn prepare_replacement(old_utocs: &[PathBuf], new_staged_utoc: &Path, new_dest_utoc: &Path) -> Result<Replacement, String> {
    if is_galacta_copy(new_dest_utoc) || !new_staged_utoc.is_file() {
        return Ok(Replacement { transfers: Vec::new() });
    }
    let existing: Vec<&Path> = old_utocs.iter().map(PathBuf::as_path).filter(|p| p.is_file() && !is_galacta_copy(p)).collect();
    if existing.is_empty() {
        return Ok(Replacement { transfers: Vec::new() });
    }
    let _guard = STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(state) = readable_state() else { return Ok(Replacement { transfers: Vec::new() }) };
    let transfers = select_transfer(&existing, new_staged_utoc, &state)?.into_iter().collect();
    Ok(Replacement { transfers })
}

/// Prepare Galacta ownership transfers for a staged bundle replacement (`xtra_bundle::replace_with`).
pub(crate) fn prepare_batch_replacement(moves: &[(PathBuf, PathBuf)], old: &[&PathBuf]) -> Result<Replacement, String> {
    let incoming: Vec<(&Path, &Path)> = moves.iter()
        .filter(|(from, to)| from.is_file()
            && to.extension().is_some_and(|e| e.eq_ignore_ascii_case("utoc"))
            && !is_galacta_copy(to))
        .map(|(from, to)| (from.as_path(), to.as_path()))
        .collect();
    // by the names on disk: a file the batch did not retire is noted in the incoming mod's spelling (xtra_bundle.rs)
    let old_utocs: Vec<PathBuf> = old.iter()
        .map(|p| on_disk(p))
        .filter(|p| p.is_file()
            && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("utoc"))
            && !is_galacta_copy(p))
        .collect();
    if incoming.is_empty() || old_utocs.is_empty() {
        return Ok(Replacement { transfers: Vec::new() });
    }
    let _guard = STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(state) = readable_state() else { return Ok(Replacement { transfers: Vec::new() }) };
    let mut transfers = Vec::new();
    let mut claimed = HashSet::new();
    // one incoming mod may take a linked one's place, but an unrelated mod in a batch never does; names compare case-blind, as Quick Organize does
    let mut stems = moves.iter().filter(|(_, to)| !is_galacta_copy(to)).map(|(_, to)| crate::xtra_bundle::stem_of(to).to_lowercase());
    let one_mod = stems.next().is_some_and(|first| stems.all(|s| s == first));
    for &(staged, dest) in &incoming {
        let candidates: Vec<&Path> = if incoming.len() == 1 && one_mod {
            old_utocs.iter().map(PathBuf::as_path).filter(|o| same_dir(o, dest)).collect()
        } else {
            // Quick Organize's rule, case included: Skin_1_P and Skin_2_P are two mods, and the whole name counts, not a cut-off one
            let clean = |p: &Path| p.file_name().map(|n| crate::get_clean_base_name(&n.to_string_lossy()));
            let dest_clean = clean(dest).filter(|c| !c.is_empty()); // Quick Organize never matches an empty name either
            old_utocs.iter().map(PathBuf::as_path)
                .filter(|o| same_dir(o, dest) && dest_clean.is_some() && clean(o) == dest_clean)
                .collect()
        };
        if let Some(transfer) = select_transfer(&candidates, staged, &state)? {
            if !claimed.insert(transfer.logical.clone()) {
                return Err("Multiple replacement mods matched the same Galacta copy.".into());
            }
            transfers.push(transfer);
        }
    }
    Ok(Replacement { transfers })
}

#[tauri::command]
pub fn xtra_galacta_portraits_get() -> Result<Option<PortraitPrefs>, String> {
    let _guard = STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let state = load_state(&store_path())?;
    Ok(state.portraits_saved.then_some(state.portraits))
}

#[tauri::command]
pub fn xtra_galacta_portraits_set(prefs: PortraitPrefs) -> Result<(), String> {
    let _guard = STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = store_path();
    let mut state = load_state(&path)?;
    state.portraits = prefs;
    state.portraits_saved = true;
    save_state(&path, &state)
}

/// Resolve the existing copy by its owner marker and keep its actual Library priority.
fn copy_stem(original: &Path, owner: &str) -> Result<String, String> {
    copy_stem_in(&main_stems(original.parent().ok_or("The mod has no folder.")?)?, original, owner)
}

/// The stems of a folder's main files, read once for a whole list (xtra_galacta_list).
fn main_stems(dir: &Path) -> Result<Vec<String>, String> {
    let mut stems = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
        let path = entry.map_err(|e| e.to_string())?.path();
        if crate::xtra_bundle::is_main(&path) && path.is_file() { stems.push(crate::xtra_bundle::stem_of(&path)) }
    }
    Ok(stems)
}

fn copy_stem_in(in_dir: &[String], original: &Path, owner: &str) -> Result<String, String> {
    let suffix = format!(" (Galacta {owner})").to_ascii_lowercase();
    let mut stems = BTreeMap::new();
    for stem in in_dir {
        if bare(stem).to_ascii_lowercase().ends_with(&suffix) {
            stems.entry(stem.to_ascii_lowercase()).or_insert_with(|| stem.clone());
        }
    }
    if stems.len() > 1 {
        return Err("More than one Galacta copy belongs to this mod. Keep one copy in the Library before rebuilding.".into());
    }
    let fallback = || {
        let base = crate::xtra_bundle::stem_of(original);
        format!("{} (Galacta {owner})_9999999_P", file_safe(bare(&base)))
    };
    Ok(stems.into_values().next().unwrap_or_else(fallback))
}

/// an updated source can have a new file ID; never create a second copy while a same-name copy remains with no ID proving another mod
fn check_orphan_copy(original: &Path, owner: &str) -> Result<(), String> {
    let dir = original.parent().ok_or("The mod has no folder.")?;
    let source = crate::xtra_bundle::stem_of(original);
    let source = file_safe(bare(&source).trim_start_matches('!')).to_ascii_lowercase();
    let sources: Vec<PathBuf> = std::fs::read_dir(dir).map_err(|e| e.to_string())?
        .map(|entry| entry.map(|e| e.path())).collect::<Result<_, _>>().map_err(|e| e.to_string())?;
    let owner_lower = owner.to_ascii_lowercase();
    let mut copy_ids = HashSet::new();
    for file in sources.iter().filter(|p| crate::xtra_bundle::is_main(p) && p.is_file()) {
        let stem = crate::xtra_bundle::stem_of(file).to_ascii_lowercase();
        // a copy made before owner ids has no proof of whose it is, so it is never adopted or doubled; its source name may still keep a priority
        let legacy_of = bare(&stem).strip_suffix(" (galacta)").map(|name| file_safe(bare(name).trim_start_matches('!')).to_ascii_lowercase());
        if legacy_of.as_deref() == Some(source.as_str()) {
            return Err("An earlier Galacta copy of this mod is in the Mods folder. Move that copy out of the Mods folder before converting this source again.".into());
        }
        let Some((name, id)) = bare(&stem).rsplit_once(" (galacta g") else { continue };
        let Some(id) = id.strip_suffix(')').filter(|id| is_owner_id(id)) else { continue }; // a user's "Skin (Galacta Gold)" is no copy
        let id_lower = format!("g{id}");
        if name.trim_start_matches('!') == source && id_lower != owner_lower {
            copy_ids.insert(id_lower);
        }
    }
    if copy_ids.is_empty() { return Ok(()) }
    let state = {
        let _guard = STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        load_state(&store_path())?
    };
    for file in sources.iter().filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("utoc"))) {
        if is_galacta_copy(file) { continue } // a source the user named "Skin (Galacta Gold)" still proves its copy
        if let Ok(id) = owner_id_in(file, &state) { copy_ids.remove(&id.to_ascii_lowercase()); }
    }
    if copy_ids.is_empty() { return Ok(()) }
    Err("An earlier Galacta copy has this name. Move that copy out of the Mods folder before converting this source again.".into())
}

fn copy_exists(dir: &Path, stem: &str) -> bool {
    crate::xtra_bundle::mains(&dir.join(format!("{stem}.pak"))).iter().any(|p| p.is_file())
}

/// A Library name without its load order suffix: "Skin_9999999_P" -> "Skin".
fn bare(stem: &str) -> &str {
    let s = stem.strip_suffix("_P").or_else(|| stem.strip_suffix("_p")).unwrap_or(stem);
    match s.rfind('_') {
        Some(i) if i + 1 < s.len() && s[i + 1..].bytes().all(|b| b.is_ascii_digit()) => &s[..i],
        _ => s,
    }
}

/// The packages an asset imports (UAssetAPI JSON).
fn imports(asset: &Value) -> Vec<String> {
    asset["Imports"].as_array().into_iter().flatten()
        .filter(|i| i["ClassName"] == "Package")
        .filter_map(|i| i["ObjectName"].as_str().map(str::to_string))
        .collect()
}

/// Names are only added, so every index in the export bytes still reads the same. A path is found whatever its case: some of the game's files spell a folder another way than they are listed.
fn rename(asset: &mut Value, map: &HashMap<String, String>) {
    let map: HashMap<String, &str> = map.iter().map(|(old, new)| (old.to_lowercase(), new.as_str())).collect();
    let mut renamed = HashMap::new();
    if let Some(list) = asset["Imports"].as_array_mut() {
        for (i, imp) in list.iter_mut().enumerate() {
            let old = imp["ObjectName"].as_str().unwrap_or_default().to_string();
            if let Some(new) = map.get(&old.to_lowercase()).filter(|_| imp["ClassName"] == "Package") {
                imp["ObjectName"] = (*new).into();
                renamed.insert(i, (old, *new));
            }
        }
        // the objects inside a renamed package carry its short name
        for imp in list.iter_mut() {
            let outer = imp["OuterIndex"].as_i64().unwrap_or(0);
            let Some((old, new)) = (outer < 0).then(|| renamed.get(&((-outer - 1) as usize))).flatten() else { continue };
            if imp["ObjectName"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(short(old))) {
                imp["ObjectName"] = short(new).into();
            }
        }
    }
    let own = asset["FolderName"].as_str().unwrap_or_default().to_string();
    if let Some(new) = map.get(&own.to_lowercase()) {
        asset["FolderName"] = (*new).into();
        for e in asset["Exports"].as_array_mut().into_iter().flatten() {
            if e["OuterIndex"] == 0 && e["ObjectName"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(short(&own))) {
                e["ObjectName"] = short(new).into();
            }
        }
    }
    if let Some(names) = asset["NameMap"].as_array_mut() {
        for n in map.values().flat_map(|p| [*p, short(p)]) {
            if !names.iter().any(|x| x == n) {
                names.push(n.into());
            }
        }
    }
}

/// every export becomes a plain export holding its .uexp bytes, so writing the asset back changes only its header
fn keep_bytes(asset: &mut Value, uasset: &Path) -> Result<(), String> {
    use base64::Engine;
    let head = std::fs::metadata(uasset).map_err(|e| e.to_string())?.len();
    let body = std::fs::read(uasset.with_extension("uexp")).map_err(|e| e.to_string())?;
    for e in asset["Exports"].as_array_mut().into_iter().flatten() {
        let start = e["SerialOffset"].as_u64().unwrap_or(0).checked_sub(head).ok_or("An export starts inside the header")? as usize;
        let bytes = body.get(start..start + e["SerialSize"].as_u64().unwrap_or(0) as usize).ok_or("An export runs past its .uexp")?;
        let mut plain = serde_json::Map::new();
        plain.insert("$type".into(), "UAssetAPI.ExportTypes.Export, UAssetAPI".into());
        plain.insert("Extras".into(), base64::engine::general_purpose::STANDARD.encode(bytes).into());
        for k in EXPORT_FIELDS {
            plain.insert(k.into(), e[k].clone());
        }
        *e = Value::Object(plain);
    }
    Ok(())
}

/// Sets an int or string property of the config's export.
fn set_prop(asset: &mut Value, name: &str, value: Value) {
    for p in asset["Exports"][0]["Data"].as_array_mut().into_iter().flatten() {
        if p["Name"] == name {
            p["Value"] = value.clone();
        }
    }
}

/// A top-level export's class lives in the import named by its negative ClassIndex.
fn exports_class(asset: &Value, class: &str) -> bool {
    asset["Exports"].as_array().into_iter().flatten().any(|export| {
        export["OuterIndex"] == 0 && export["ClassIndex"].as_i64().filter(|i| *i < 0)
            .is_some_and(|i| asset["Imports"][(-1 - i) as usize]["ObjectName"] == class)
    })
}

fn portrait_path(path: &str, hero: &str, skin: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let parts: Vec<_> = lower.split(|c: char| !c.is_ascii_alphanumeric()).collect();
    (parts.contains(&skin) || (parts.contains(&hero) && !parts.iter().any(|s| s.len() == 7 && s.bytes().all(|b| b.is_ascii_digit()))))
        && ["portrait", "skinhead", "skinicon", "heroportrait", "skincard"].iter().any(|tag| lower.contains(tag))
}

/// The 1.7 Blueprint declares both optional slots as soft references.
fn link_slot(config: &mut Value, slot: &str, path: &str) {
    let names = config["NameMap"].as_array_mut().expect("config names");
    for name in [path, short(path)] {
        if !names.iter().any(|n| n == name) { names.push(name.into()); }
    }
    set_prop(config, slot, serde_json::json!({
        "AssetPath": {"PackageName": path, "AssetName": short(path)}, "SubPathString": ""
    }));
}

#[derive(Clone, Copy, Debug, Default, Serialize, serde::Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum PortraitMode { #[default] On, Own, Off }

/// Assets read for one run, by lowercase package path: (package path, .uasset file, JSON).
type Assets = HashMap<String, (String, PathBuf, Value)>;

/// What choosing a copy's files needs to know of one, however it was read.
trait Asset {
    fn path(&self) -> &str;
    /// The packages it uses
    fn imports(&self) -> Vec<String>;
    /// Whether a top object of it is of this class
    fn is(&self, class: &str) -> bool;
}
impl Asset for (String, PathBuf, Value) {
    fn path(&self) -> &str { &self.0 }
    fn imports(&self) -> Vec<String> { imports(&self.2) }
    fn is(&self, class: &str) -> bool { exports_class(&self.2, class) }
}

/// a file UAssetTool cannot read goes into unread: fine while the copy does not use it, a stop when it does
async fn read(dir: &Path, files: Vec<PathBuf>, json: &Path, usmap: &str, out: &mut Assets, unread: &mut HashSet<String>) -> Result<(), String> {
    if files.is_empty() {
        return Ok(());
    }
    let paths = files.iter().map(|p| p.to_string_lossy().to_string()).collect();
    uat(VfxUatRequest { action: "batch_to_json", file_paths: Some(paths), usmap_path: Some(usmap), output_path: Some(json.to_string_lossy().to_string()), base_path: Some(dir.to_string_lossy().to_string()), ..Default::default() }, "Reading the files").await?;
    for f in files {
        let r = rel(dir, &f);
        let path = game_path(&r);
        let Some(value) = std::fs::read_to_string(json.join(format!("{r}.json"))).ok()
            .and_then(|text| serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')).ok()) else {
            unread.insert(path.to_lowercase());
            continue;
        };
        out.insert(path.to_lowercase(), (path, f, value));
    }
    Ok(())
}

/// UAssetTool's command line (xtra_uat_cli.rs) run once, without a console window: its standard output, or None.
fn cli(args: &[&std::ffi::OsStr]) -> Option<String> {
    let mut cmd = std::process::Command::new(crate::xtra_uat_cli::runnable()?);
    cmd.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000 | 0x0000_4000); // CREATE_NO_WINDOW, BELOW_NORMAL_PRIORITY_CLASS
    }
    let out = cmd.output().ok()?;
    if !out.status.success() {
        if args.first().is_some_and(|arg| *arg == "extract_iostore") { return None }
        crate::ui_log::warn("Skin copy", format!("UAssetTool {} failed ({}): {}",
            args.first()?.to_string_lossy(), out.status, String::from_utf8_lossy(&out.stderr).trim()));
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// copies a package's streamed bulk data (its LODs): a patch can ship a mesh header without them, and the game reads them from an older container
/// found by chunk id (CityHash64, type 2), newest container first, the order the game uses
fn game_bulk(paks: &Path, package: &str, to: &Path) -> Result<(), String> {
    let missing = || format!("The game's mesh data for {} could not be read, so nothing was made.", short(package));
    let hash = cli(&["cityhash".as_ref(), package.as_ref()]).and_then(|o| u64::from_str_radix(o.trim().lines().last()?.trim(), 16).ok()).ok_or_else(missing)?;
    let id: String = hash.to_le_bytes().iter().chain(&[0, 0, 0, 2]).map(|b| format!("{b:02x}")).collect();
    let mut containers: Vec<PathBuf> = crate::xtra_broken::game_containers(paks).into_iter().map(|c| c.0).collect();
    // patches, newest first, then the character containers, then the rest
    let rank = |p: &PathBuf| { let n = p.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase(); (!n.starts_with("patch_"), !n.contains("character"), std::cmp::Reverse(n)) };
    containers.sort_by_key(rank);
    let out = tempfile::tempdir().map_err(|e| e.to_string())?;
    for c in containers {
        cli(&["extract_iostore".as_ref(), c.as_os_str(), out.path().as_os_str(), "--chunk-id".as_ref(), id.as_ref()]);
        if let Some(found) = std::fs::read_dir(out.path()).into_iter().flatten().flatten().map(|e| e.path()).find(|p| p.is_file()) {
            return std::fs::rename(&found, to).or_else(|_| std::fs::copy(&found, to).map(|_| ())).map_err(|e| e.to_string());
        }
    }
    Ok(()) // in no container: a mesh without streamed data, nothing to carry
}

/// Adds `from` to `set` with every mod file it reaches through its imports (the mod's version of a file wins).
fn reach<A: Asset>(from: String, set: &mut Vec<String>, theirs: &HashMap<String, A>, mine: &HashMap<String, A>) {
    let mut queue = vec![from];
    while let Some(k) = queue.pop() {
        if set.contains(&k) { continue }
        if let Some(a) = mine.get(&k).or_else(|| theirs.get(&k)) {
            queue.extend(a.imports().into_iter().map(|p| p.to_lowercase()).filter(|p| mine.contains_key(p)));
        }
        set.push(k);
    }
}

/// (hero, skin) of each skin a mod changes, and whether it brings the gameplay mesh.
type Skins = BTreeMap<(String, String), bool>;

fn changed_skins<'a>(paths: impl Iterator<Item = &'a str>) -> Result<Skins, String> {
    let mut skins = Skins::new();
    for path in paths {
        let Some((hero, skin)) = skin_of(path) else { continue };
        let own = path.eq_ignore_ascii_case(&mesh_of(&hero, &skin));
        if own || (path.to_ascii_lowercase().ends_with("_lobby") && short(path).to_ascii_lowercase().starts_with("sk_")) || ["Textures/", "Materials/"].iter().any(|d| path.contains(&format!("/{skin}/{d}"))) {
            *skins.entry((hero, skin)).or_default() |= own;
        }
    }
    if skins.is_empty() {
        return Err("This mod changes no hero's mesh, textures, or materials, so it has no skin to swap.".into());
    }
    Ok(skins)
}

/// How many of the skins have their mesh in the game or the mod.
fn meshes<A>(skins: &Skins, mine: &HashMap<String, A>, theirs: &HashMap<String, A>) -> usize {
    skins.keys().filter(|(hero, skin)| {
        let mesh = mesh_of(hero, skin).to_lowercase();
        mine.contains_key(&mesh) || theirs.contains_key(&mesh)
    }).count()
}

/// One skin's files for the copy, by lowercase package path.
struct Pick {
    mesh: String,
    lobby: Option<String>,
    portrait: Option<String>,
    /// All of them, the three above too
    set: Vec<String>,
}

/// None when the skin's mesh is not in the game (a removed skin): nothing to swap.
fn pick<A: Asset>(hero: &str, skin: &str, portraits: PortraitMode, mine: &HashMap<String, A>, theirs: &HashMap<String, A>) -> Option<Pick> {
    let mesh = mesh_of(hero, skin).to_lowercase();
    if !mine.contains_key(&mesh) && !theirs.contains_key(&mesh) {
        return None;
    }
    let mut set = Vec::new();
    reach(mesh.clone(), &mut set, theirs, mine);
    let skin_folder = format!("/game/marvel/characters/{hero}/{skin}/");
    let lobby = mine.iter().filter(|(key, asset)| key.starts_with(&skin_folder) && key.ends_with("_lobby") && asset.is("SkeletalMesh"))
        .map(|(key, _)| key.clone()).min_by_key(|k| (!k.ends_with(&format!("sk_{hero}_{skin}_lobby")), k.clone()));
    let portrait = mine.iter().filter(|(key, asset)| portraits != PortraitMode::Off && portrait_path(key, hero, skin) && asset.is("Texture2D"))
        .map(|(key, _)| key.clone()).min_by_key(|k| (!k.contains(skin), k.clone()));
    for key in lobby.iter().chain(&portrait) {
        reach(key.clone(), &mut set, theirs, mine);
    }
    Some(Pick { mesh, lobby, portrait, set })
}

/// a texture mod changes files the game's own material instances use: those come along, with new names
fn own_materials<A: Asset>(p: &Pick, hero: &str, skin: &str, mine: &HashMap<String, A>, theirs: &HashMap<String, A>) -> BTreeSet<String> {
    let folder = format!("/game/marvel/characters/{hero}/{skin}/");
    let left = mine.keys().any(|k| k.starts_with(&folder) && !p.set.contains(k) && !k.contains("/lobby/") && !k.ends_with("_lobby"));
    if p.lobby.is_none() && !left {
        return BTreeSet::new();
    }
    std::iter::once(&p.mesh).chain(p.lobby.iter())
        .filter_map(|key| mine.get(key).or_else(|| theirs.get(key)))
        .flat_map(|asset| asset.imports())
        .filter(|p| p.starts_with("/Game/Marvel/Characters/") && !mine.contains_key(&p.to_lowercase()) && short(p).to_ascii_lowercase().starts_with("mi_"))
        .collect()
}

/// Adds those of the game's materials, now in `theirs`, that use a file of the mod's. shortcut: one level, a mod file used only by a parent of the mesh's own instances stays out
fn with_materials<A: Asset>(p: &mut Pick, wanted: BTreeSet<String>, mine: &HashMap<String, A>, theirs: &HashMap<String, A>) {
    for k in wanted.into_iter().map(|p| p.to_lowercase()) {
        if theirs.get(&k).is_some_and(|a| a.imports().iter().any(|i| mine.contains_key(&i.to_lowercase()))) {
            reach(k, &mut p.set, theirs, mine);
        }
    }
}

/// The copy's folder for a skin, and each file's new path by its old one.
fn new_names<A: Asset>(set: &[String], hero: &str, skin: &str, owner: &str, used: &mut HashSet<String>, mine: &HashMap<String, A>, theirs: &HashMap<String, A>) -> Result<(String, HashMap<String, String>), String> {
    let dir = format!("/Game/Marvel/ProjectGalacta/Meshes/{hero}/{skin}/{owner}");
    let mut map = HashMap::new();
    for k in set {
        let path = mine.get(k).or_else(|| theirs.get(k)).ok_or("A file went missing")?.path();
        map.insert(path.to_string(), unused_name(used, format!("{dir}/{}_{owner}", short(path))));
    }
    Ok((dir, map))
}

const NOT_ON_A_MESH: &str = "None of this mod's files are on a hero's gameplay mesh, so it has no skin to swap.";

/// The packed copy without its extension, its manifest lines, how many of the mod's files it leaves out, how many cards could not be made, and whether several skins had none.
type Built = (PathBuf, Vec<String>, usize, usize, bool);

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Made {
    /// The copy's .pak or .bak_repak, the file the Library lists it by
    path: String,
    /// The skins it has a Galacta entry for
    skins: Vec<String>,
    /// Number of source mod files outside the converted assets and their dependencies
    left_out: usize,
    /// Conversion warnings, including a missing generated portrait or an original that stayed on.
    note: Option<String>,
    missing_portraits: usize,
}

fn game_card_path(path: &str, hero: &str, skin: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.contains("/ui/") && short(&lower).starts_with("t_") && portrait_path(&lower, hero, skin)
}

/// Find the installed game's card for this skin, falling back to the hero's card.
fn game_portrait_candidates(paks: &Path, hero: &str, skin: &str) -> Vec<String> {
    let mut candidates = Vec::new();
    for (toc, _, _) in crate::xtra_broken::game_containers(paks) {
        let entries = match crate::xtra_conflicts::files_cached(&toc.with_extension("pak"), Some(&toc), || {
            crate::utoc_utils::try_read_utoc(&toc).map(|entries| entries.into_iter().map(|entry| entry.file_path).collect())
        }) {
            Ok(entries) => entries,
            Err(error) => {
                crate::ui_log::warn("Galacta", format!("Could not list {}: {error}", toc.display()));
                continue;
            }
        };
        for entry in entries.iter() {
            let file = entry.replace('\\', "/");
            if !file.ends_with(".uasset") || !game_card_path(&file, hero, skin) { continue }
            if let Some(at) = file.find("Marvel/Content/") {
                candidates.push(file[at..file.len()-7].to_owned());
            }
        }
    }
    candidates.sort_by_key(|p| {
        let lower = p.to_ascii_lowercase();
        (!p.contains(skin), !lower.contains("skincard"), p.clone())
    });
    candidates.dedup();
    candidates
}

/// Render into the conversion's own directory. The preview kit also supplies Pillow for the cover crop.
fn crop_preview(original: &Path, paks: &Path, usmap: &str, work: &Path, card: &Path) -> Result<PathBuf, String> {
    let key = crate::xtra_previews::mod_key(original);
    if !crate::xtra_previews::valid_key(&key) { return Err("The mod name cannot be used for a preview.".into()) }
    let _hold = crate::xtra_viewer::reserve_waiting("previews").map_err(crate::xtra_previews::busy_text)?;
    let render_dir = work.join("render");
    std::fs::create_dir_all(&render_dir).map_err(|e| e.to_string())?;
    let preview = render_dir.join(format!("{key}.png"));
    if !preview.exists() {
        let input = work.join("preview-input");
        std::fs::create_dir_all(&input).map_err(|e| e.to_string())?;
        for ext in ["pak", "utoc", "ucas"] {
            let src = if ext == "pak" { original.to_path_buf() } else { crate::xtra_bundle::companion(original, ext) };
            let dest = input.join(format!("{}.{ext}", crate::xtra_bundle::stem_of(original)));
            std::fs::hard_link(&src, &dest).or_else(|_| std::fs::copy(&src, &dest).map(|_| ())).map_err(|e| e.to_string())?;
        }
        let mut cmd = crate::xtra_previews::generator_command(Some(paks.into()), true)?;
        let result = cmd.arg("--out").arg(&render_dir).arg("--mods").arg(&input)
            .arg("--key").arg(&key).env("REPAKXTRA_USMAP", usmap).output().map_err(|e| e.to_string())?;
        if !result.status.success() || !preview.is_file() {
            crate::ui_log::warn("Galacta", format!("Preview render exited with {}: {}", result.status,
                String::from_utf8_lossy(&result.stderr).trim()));
            return Err("The preview kit could not render this mod.".into());
        }
    }
    let python = crate::xtra_kit::installed_kit().ok_or("Install the preview kit in Setup.")?.join(r"python\python.exe");
    let mut cmd = std::process::Command::new(python);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let cropped = card.with_file_name("cropped.png");
    let crop = "import sys; from PIL import Image, ImageOps; src,ref,dest=sys.argv[1:]; im=Image.open(src).convert('RGBA'); target=Image.open(ref).size; ImageOps.fit(im,target,method=Image.Resampling.LANCZOS,centering=(0.5,0.25)).save(dest)";
    let result = cmd.arg("-c").arg(crop).arg(preview).arg(card).arg(&cropped).output().map_err(|e| e.to_string())?;
    if !result.status.success() {
        crate::ui_log::warn("Galacta", format!("Portrait crop failed: {}", String::from_utf8_lossy(&result.stderr).trim()));
        return Err("Could not crop the preview to the skin card size.".into())
    }
    Ok(cropped)
}

fn rename_generated_card(asset: &mut Value, target: &str) -> Result<(), String> {
    let source = asset["FolderName"].as_str().ok_or("The generated texture has no package name.")?.to_owned();
    rename(asset, &HashMap::from([(source, target.to_owned())]));
    if asset["FolderName"] != target || !asset["Exports"].as_array().into_iter().flatten().any(|export| {
        export["OuterIndex"] == 0 && export["ObjectName"] == short(target)
    }) {
        return Err("The generated texture could not be renamed.".into());
    }
    Ok(())
}

fn unused_name(used: &mut HashSet<String>, name: String) -> String {
    if used.insert(name.to_lowercase()) { return name }
    for n in 2.. {
        let next = format!("{name}{n}");
        if used.insert(next.to_lowercase()) { return next }
    }
    unreachable!("every package suffix was used")
}

fn card_cli(args: &[&std::ffi::OsStr], message: &str) -> Result<(), String> {
    cli(args).map(|_| ()).ok_or_else(|| message.to_owned())
}

/// builds the copy into work: a packed stem.pak, .utoc and .ucas under work/out, with its manifest lines and warning state
async fn build(utoc: &Path, original: &Path, name: &str, paks: &Path, usmap: &str, work: &Path, stem: &str, owner: &str, portraits: PortraitMode) -> Result<Built, String> {
    let base = work.join("out").join(stem);
    let job = native::Job { utoc: utoc.into(), paks: paks.into(), base: base.clone(), name: name.into(), owner: owner.into(), portraits };
    if let Some(done) = crate::xtra_ko::natively(&format!("The skin copy of {name}"), move || native::build(&job)).await? {
        return done;
    }
    let (ex, game, json, pack) = (work.join("mod"), work.join("game"), work.join("json"), work.join("pack"));
    std::fs::create_dir_all(&ex).map_err(|e| e.to_string())?;
    // what each part took, in the app's log and (REPAKXTRA_TIMING set) on the console
    let mut clock = std::time::Instant::now();
    let mut lap = |what: &str| {
        let line = format!("[skin copy timing] {what}: {:.2} s", clock.elapsed().as_secs_f32());
        log::info!("{line}");
        if std::env::var_os("REPAKXTRA_TIMING").is_some() {
            eprintln!("{line}");
        }
        clock = std::time::Instant::now();
    };
    uat(VfxUatRequest { action: "extract_iostore_legacy", game_paks: Some(paks.to_string_lossy().to_string()), mod_path: Some(utoc.to_string_lossy().to_string()), output_path: Some(ex.to_string_lossy().to_string()), with_deps: Some(false), ..Default::default() }, "Reading the mod").await?;
    lap("extract the mod");
    let mut files = Vec::new();
    uassets(&ex, &mut files);
    let (mut mine, mut unread) = (Assets::new(), HashSet::new());
    read(&ex, files, &json.join("mod"), usmap, &mut mine, &mut unread).await?;
    lap(&format!("decode {} mod files", mine.len()));

    // the skins it changes, and whether it brings their gameplay mesh
    let skins = changed_skins(mine.values().map(|a| a.0.as_str()))?;
    let mut theirs = Assets::new();
    let need: Vec<String> = skins.iter().filter(|(_, own)| !**own).map(|((h, s), _)| rel_path(&mesh_of(h, s))).collect();
    if !need.is_empty() {
        let dir = game.join("1");
        extract(paks, &dir, need, false).await?;
        let mut found = Vec::new();
        uassets(&dir, &mut found);
        read(&dir, found, &json.join("game1"), usmap, &mut theirs, &mut unread).await?;
        // a game mesh whose streamed data stayed in an older container: the copy needs it under its own name
        for (path, file, _) in theirs.values().filter(|(p, _, _)| skin_of(p).is_some_and(|(h, s)| p.eq_ignore_ascii_case(&mesh_of(&h, &s)))) {
            let (paks, path, bulk) = (paks.to_path_buf(), path.clone(), file.with_extension("ubulk"));
            if !bulk.exists() {
                crate::blocking(move || game_bulk(&paks, &path, &bulk)).await?;
            }
        }
    }

    lap("the game's meshes (extract, decode, bulk data)");
    let cannot_read = |k: &str| format!("{} could not be read, so nothing was made.", short(k));
    let (mut used, mut made, mut out_json, mut checks, mut kept) = (HashSet::new(), Vec::new(), Vec::new(), Vec::new(), HashSet::new());
    let mut missing_portraits = 0;
    let mut skipped_portraits = false;
    let single_skin = meshes(&skins, &mine, &theirs) == 1;
    for (round, ((hero, skin), _)) in skins.iter().enumerate() {
        let mesh = mesh_of(hero, skin).to_lowercase();
        if unread.contains(&mesh) {
            return Err(cannot_read(&mesh));
        }
        let Some(mut p) = pick(hero, skin, portraits, &mine, &theirs) else { continue };
        let wanted = own_materials(&p, hero, skin, &mine, &theirs);
        if !wanted.is_empty() {
            let dir = game.join(format!("mi{round}"));
            extract(paks, &dir, wanted.iter().map(|p| rel_path(p)).collect(), false).await?;
            let mut found = Vec::new();
            uassets(&dir, &mut found);
            read(&dir, found, &json.join(format!("mi{round}")), usmap, &mut theirs, &mut unread).await?;
        }
        with_materials(&mut p, wanted, &mine, &theirs);
        let Pick { set, lobby, portrait, .. } = p;
        if !set.iter().any(|k| mine.contains_key(k)) {
            continue; // the mod's files of this skin are not on its gameplay mesh (lobby only, for one)
        }
        // a file the copy uses that UAssetTool could not read would keep pointing at the game's own: stop instead
        for k in &set {
            if let Some((_, _, a)) = mine.get(k).or_else(|| theirs.get(k)) {
                if let Some(bad) = imports(a).into_iter().map(|i| i.to_lowercase()).find(|i| unread.contains(i)) {
                    return Err(cannot_read(&bad));
                }
            }
        }
        kept.extend(set.iter().filter(|k| mine.contains_key(*k)).cloned());
        let (dir, map) = new_names(&set, hero, skin, owner, &mut used, &mine, &theirs)?;
        for k in &set {
            let (path, file, asset) = mine.get(k).or_else(|| theirs.get(k)).ok_or("A file went missing")?;
            let mut asset = asset.clone();
            keep_bytes(&mut asset, file)?;
            rename(&mut asset, &map);
            let new = &map[path];
            out_json.push((rel_path(new), asset));
            checks.push((file.with_extension("uexp"), pack.join(format!("{}.uexp", rel_path(new)))));
            for x in ["ubulk", "uptnl", "m.ubulk"] {
                let side = file.with_extension(x);
                if side.is_file() {
                    let to = pack.join(format!("{}.{x}", rel_path(new)));
                    std::fs::create_dir_all(to.parent().unwrap()).map_err(|e| e.to_string())?;
                    std::fs::copy(&side, &to).map_err(|e| e.to_string())?;
                }
            }
        }
        let mut config: Value = serde_json::from_str(TEMPLATE).map_err(|e| e.to_string())?;
        let mesh_path = mine.get(&mesh).or_else(|| theirs.get(&mesh)).map(|a| a.0.clone()).ok_or("The mesh could not be read")?;
        let da = format!("{dir}/DA_{owner}");
        rename(&mut config, &HashMap::from([(TEMPLATE_DA.to_string(), da.clone()), (TEMPLATE_SK.to_string(), map[&mesh_path].clone())]));
        // the manifest line names the same objects as these slots: the 1.7 game reads only the line
        let lobby_pkg = lobby.as_ref().map(|key| map[&mine[key].0].clone());
        let mut portrait_pkg = portrait.as_ref().map(|key| map[&mine[key].0].clone());
        for (pkg, slot) in [(&lobby_pkg, "MeshToSwapLobby"), (&portrait_pkg, "CustomPortrait")] {
            if let Some(pkg) = pkg {
                link_slot(&mut config, slot, pkg);
            }
        }
        if portrait.is_none() && portraits == PortraitMode::On && !single_skin {
            skipped_portraits = true;
        }
        if portrait.is_none() && portraits == PortraitMode::On && single_skin {
            let prepared: Result<_, String> = async {
                let (game_paks, hero_id, skin_id) = (paks.to_owned(), hero.clone(), skin.clone());
                let candidates = crate::blocking(move || Ok(game_portrait_candidates(&game_paks, &hero_id, &skin_id))).await?;
                let card_dir = work.join(format!("card{round}"));
                let mut selected = None;
                for (index, source) in candidates.into_iter().enumerate() {
                    let candidate = card_dir.join(format!("candidate{index}"));
                    if let Err(error) = extract(paks, &candidate, vec![source.clone()], false).await {
                        crate::ui_log::warn("Galacta", format!("Could not read {source}: {error}"));
                        continue;
                    }
                    let base = candidate.join(&source).with_extension("uasset");
                    let sample = candidate.join("size.png");
                    let (asset, picture, mapping) = (base.clone(), sample.clone(), usmap.to_owned());
                    let extracted = crate::blocking(move || card_cli(&["extract_texture".as_ref(),
                        asset.as_os_str(), picture.as_os_str(), "--usmap".as_ref(), mapping.as_ref()],
                        "Could not read the game's skin card size.")).await;
                    if extracted.is_ok() && sample.is_file() {
                        selected = Some((source, base, sample));
                        break;
                    }
                }
                let (source, base, sample) = selected.ok_or_else(|| format!("No suitable game skin card texture was found for {skin}."))?;
                let (render_mod, render_paks, render_usmap, render_work) =
                    (original.to_owned(), paks.to_owned(), usmap.to_owned(), work.to_owned());
                let cropped = crate::blocking(move || crop_preview(&render_mod, &render_paks, &render_usmap, &render_work, &sample)).await?;
                let injected = card_dir.join("injected");
                let texture = injected.join(&source).with_extension("uasset");
                std::fs::create_dir_all(texture.parent().unwrap()).map_err(|e| e.to_string())?;
                let (out, image, mapping) = (texture.clone(), cropped.clone(), usmap.to_owned());
                crate::blocking(move || card_cli(&["inject_texture".as_ref(), base.as_os_str(), image.as_os_str(), out.as_os_str(),
                    "--no-mips".as_ref(), "--usmap".as_ref(), mapping.as_ref()], "Could not create the skin card.")).await?;
                let mut decoded = Assets::new();
                read(&injected, vec![texture], &card_dir.join("json"), usmap, &mut decoded, &mut HashSet::new()).await?;
                let (_, _, mut asset) = decoded.into_values().next().ok_or("Could not read the generated portrait.")?;
                let target = unused_name(&mut used, format!("{dir}/T_Card_{owner}"));
                rename_generated_card(&mut asset, &target)?;
                let final_texture = card_dir.join(format!("{}.uasset", short(&target)));
                let (out, mapping) = (final_texture.clone(), usmap.to_owned());
                crate::blocking(move || {
                    let json = card_dir.join("renamed.json");
                    let renamed = card_dir.join("renamed.uasset");
                    std::fs::write(&json, serde_json::to_vec(&asset).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
                    card_cli(&["from_json".as_ref(), json.as_os_str(), renamed.as_os_str(), mapping.as_ref()],
                        "Could not rename the generated skin card.")?;
                    card_cli(&["inject_texture".as_ref(), renamed.as_os_str(), cropped.as_os_str(), out.as_os_str(),
                        "--usmap".as_ref(), mapping.as_ref()], "Could not finish the generated skin card.")?;
                    for ext in ["uasset", "uexp"] {
                        if std::fs::metadata(out.with_extension(ext)).map_or(true, |meta| meta.len() == 0) {
                            return Err(format!("The generated skin card has no {ext} data."));
                        }
                    }
                    Ok(())
                }).await?;
                Ok((target, final_texture))
            }.await;
            match prepared {
                Ok((target, texture)) => {
                    let dest = pack.join(rel_path(&target));
                    std::fs::create_dir_all(dest.parent().unwrap()).map_err(|e| e.to_string())?;
                    for ext in ["uasset", "uexp", "ubulk", "uptnl", "m.ubulk"] {
                        let source = texture.with_extension(ext);
                        if source.is_file() {
                            let destination = dest.with_extension(ext);
                            std::fs::copy(&source, &destination).map_err(|e| e.to_string())?;
                            checks.push((source, destination));
                        }
                    }
                    link_slot(&mut config, "CustomPortrait", &target);
                    portrait_pkg = Some(target);
                }
                Err(error) => {
                    crate::ui_log::warn("Galacta", format!("Could not generate the skin card for {skin}: {error}"));
                    missing_portraits += 1;
                }
            }
        }
        set_prop(&mut config, "TargetHeroID", hero.parse::<i64>().unwrap_or_default().into());
        set_prop(&mut config, "TargetSkinID", skin.parse::<i64>().unwrap_or_default().into());
        set_prop(&mut config, "SkinName", name.into());
        set_prop(&mut config, "Author", AUTHOR.into());
        out_json.push((rel_path(&da), config));
        made.push(manifest_line(&hero, &skin, &map[&mesh_path], &name, lobby_pkg.as_deref(), portrait_pkg.as_deref()));
    }
    if made.is_empty() {
        return Err(NOT_ON_A_MESH.into());
    }

    lap("game materials and renaming");
    // write the renamed JSON back to assets, check every body is still the source's, then pack
    let jdir = json.join("out");
    let mut paths = Vec::new();
    for (r, asset) in &out_json {
        let p = jdir.join(format!("{r}.json"));
        std::fs::create_dir_all(p.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::write(&p, serde_json::to_vec(asset).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        paths.push(p.to_string_lossy().to_string());
    }
    lap(&format!("write {} JSON files", out_json.len()));
    uat(VfxUatRequest { action: "batch_from_json", file_paths: Some(paths), usmap_path: Some(usmap), output_path: Some(pack.to_string_lossy().to_string()), base_path: Some(jdir.to_string_lossy().to_string()), ..Default::default() }, "Writing the skin copy").await?;
    lap("JSON back to assets");
    for (from, to) in &checks {
        if !std::fs::read(from).ok().zip(std::fs::read(to).ok()).is_some_and(|(from, to)| from == to) {
            return Err(format!("{} changed while it was renamed, so nothing was made.", to.file_stem().unwrap_or_default().to_string_lossy()));
        }
    }
    lap("compare every body with its source");
    std::fs::create_dir_all(work.join("out")).map_err(|e| e.to_string())?;
    let packed = uat(VfxUatRequest { action: "create_mod_iostore", output_path: Some(base.to_string_lossy().to_string()), input_dir: Some(pack.to_string_lossy().to_string()), compress: Some(true), ..Default::default() }, "Packing the copy").await?;
    let expected = walkdir::WalkDir::new(&pack).into_iter().collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
    let expected = expected.iter().filter(|entry| entry.file_type().is_file()).map(|entry| {
        entry.path().strip_prefix(&pack).expect("pack entry").to_string_lossy().replace('\\', "/")
    });
    verify_pack(&packed, expected)?;
    lap("pack");
    Ok((base, made, mine.len() - kept.len(), missing_portraits, skipped_portraits))
}

fn verify_pack(packed: &Value, expected: impl IntoIterator<Item = String>) -> Result<(), String> {
    if !packed["errors"].is_null() && !packed["errors"].as_array().is_some_and(Vec::is_empty) {
        return Err(format!("Packing returned asset errors: {}", packed["errors"]));
    }
    let paths: HashSet<_> = packed["file_paths"].as_array().ok_or("Packing returned no asset list.")?
        .iter().filter_map(Value::as_str).map(|path| path.replace('\\', "/").to_ascii_lowercase()).collect();
    for path in expected {
        if !paths.contains(&path.to_ascii_lowercase()) {
            return Err(format!("The packed copy is missing {path}."));
        }
    }
    Ok(())
}

/// one skin's line in Galacta's manifest; each object is Package.Name, and a missing lobby mesh or portrait is an empty field
/// the form is 0, the hero's only form
fn manifest_line(hero: &str, skin: &str, mesh: &str, name: &str, lobby: Option<&str>, portrait: Option<&str>) -> String {
    let object = |pkg: &str| format!("{pkg}.{}", short(pkg));
    format!("{hero}|{skin}|{}|{}|{AUTHOR}|0|{}|{}", object(mesh), name.replace('|', " "),
        lobby.map(object).unwrap_or_default(), portrait.map(object).unwrap_or_default())
}

/// Undoes `install`: its files go, and the copy it replaced comes back from Recently deleted.
struct Undo { new: Vec<PathBuf>, old: Vec<PathBuf>, trash: Option<PathBuf> }
impl Undo {
    /// In one step, so the folder holds the new copy whole or the earlier one whole. Err: the new one stays, and why.
    fn run(self) -> Result<(), String> {
        if crate::xtra_lock::change(&self.new).is_err() {
            return Err("The copy stays in the mods folder, because the game may have loaded it.".into());
        }
        self.swap_back().map_err(|e| {
            let earlier = if self.trash.is_some() { " The earlier copy is in Settings > Recently deleted." } else { "" };
            format!("The new copy stays in the mods folder, because it could not be taken out again: {}{earlier}", crate::xtra_lock::plain(e))
        })
    }

    fn swap_back(&self) -> Result<(), String> {
        let dir = self.new.first().and_then(|n| n.parent()).ok_or("no folder")?;
        let mut moves = Vec::new();
        let stage = self.trash.as_ref().map(|t| Ok::<_, String>((t, crate::xtra_bundle::staging_dir(dir, "restoring")?))).transpose()?;
        let gone = (|| {
            // copies, on the mods folder's own drive: the ones in Recently deleted stay until the swap is through
            for o in stage.iter().flat_map(|_| &self.old) {
                let (Some((trash, stage)), Some(name)) = (&stage, o.file_name()) else { continue };
                std::fs::copy(trash.join(name), stage.join(name)).map_err(|e| format!("The earlier copy could not be read ({e})."))?;
                moves.push((stage.join(name), o.clone()));
            }
            crate::xtra_bundle::replace_all_retiring(&moves, &self.new)
        })();
        if let Some((_, stage)) = &stage {
            let _ = std::fs::remove_dir_all(stage);
        }
        // the copy that was never finished is no deletion of the user's, and the earlier one is back in its place
        let drop_from = |trash: &Path, files: &[PathBuf]| {
            for name in files.iter().filter_map(|f| f.file_name()).map(|n| n.to_string_lossy()) {
                let _ = std::fs::remove_file(trash.join(&*name));
                let _ = std::fs::remove_file(trash.join(format!("{name}.from")));
            }
            crate::xtra_trash::release_if_empty(trash);
        };
        if let Some(id) = gone? {
            drop_from(&crate::xtra_trash::trash_dir().join(id), &self.new);
        }
        if let Some(t) = &self.trash {
            drop_from(t, &self.old);
        }
        Ok(())
    }
}

/// puts the packed copy beside the mod in one step: an earlier copy goes to Recently deleted and comes back if any file cannot move
/// on when asked or an earlier copy is on, else .bak_repak; returns the copy's path and the undo for a later step
fn install(base: &Path, dir: &Path, stem: &str, on: bool) -> Result<(PathBuf, Undo), String> {
    let on = on || dir.join(format!("{stem}.pak")).is_file();
    let pak = dir.join(format!("{stem}.{}", if on { "pak" } else { "bak_repak" }));
    let dests = [dir.join(format!("{stem}.utoc")), dir.join(format!("{stem}.ucas")), pak.clone()];
    let retire = crate::xtra_bundle::other_mains(&pak);
    let old: Vec<PathBuf> = dests.iter().chain(&retire).filter(|p| p.exists()).cloned().collect();
    let stage = crate::xtra_bundle::staging_dir(dir, "installing")?; // swept at the next start if the app closes midway
    let mut moves = Vec::new();
    for (x, to) in ["utoc", "ucas", "pak"].iter().zip(&dests) {
        let staged = stage.join(to.file_name().unwrap_or_default());
        if let Err(e) = std::fs::copy(format!("{}.{x}", base.display()), &staged) {
            let _ = std::fs::remove_dir_all(&stage);
            return Err(format!("Could not copy the Galacta version into the mods folder: {e}"));
        }
        moves.push((staged, to.clone()));
    }
    let placed = crate::xtra_lock::change(&[&pak]).and_then(|()| crate::xtra_bundle::replace_all_retiring(&moves, &retire)); // right before the swap
    let _ = std::fs::remove_dir_all(&stage);
    let trash = placed?.map(|id| crate::xtra_trash::trash_dir().join(id));
    Ok((pak, Undo { new: dests.to_vec(), old, trash }))
}

/// skins.galacta (else skins.txt), CRLF, one skin a line: hero|skin|mesh object|name|author|form|lobby mesh object|portrait object, no form gets "|0"
/// fails closed: a list changes only while it holds what this run last wrote, unknown side files stop the next run. shortcut: no lock shared with the Companion App
struct Manifest { text: String, files: Vec<(PathBuf, PathBuf, PathBuf, Option<String>)> } // what is published, (list, staged, copy of its old text, its old text)
const CHANGED: &str = "Galacta's skin list changed while the copy was made, so it was left as it is. Try again.";
impl Manifest {
    fn commit(self) -> Result<(), String> {
        // the Companion App may have rewritten a list since it was read: publishing now would drop its change
        let changed = |file: &Path, old: &Option<String>| read_list(file).ok().as_ref() != Some(old);
        if self.files.iter().any(|(file, _, _, old)| changed(file, old)) {
            self.discard(&[]);
            return Err(CHANGED.into());
        }
        let mut failed = None;
        for (i, (file, staged, _, old)) in self.files.iter().enumerate() {
            let err = if changed(file, old) { Some(CHANGED.to_string()) } else {
                std::fs::rename(staged, file).err().map(|e| format!("Could not write Galacta's skin list: {e}"))
            };
            if let Some(e) = err { failed = Some((i, e)); break }
        }
        let Some((done, msg)) = failed else { self.discard(&[]); return Ok(()) };
        Err(self.roll_back(done, msg))
    }
    /// Puts back the first `done` lists so both agree again, each only while it still holds what this run wrote.
    fn roll_back(self, done: usize, mut msg: String) -> String {
        let mut keep = Vec::new();
        for (file, _, copy, old) in &self.files[..done] {
            let ours = read_list(file).ok().flatten().as_deref() == Some(self.text.as_str());
            let put = if !ours { Err(std::io::Error::other("it changed after this run wrote it")) }
                else if old.is_some() { std::fs::rename(copy, file) } else { std::fs::remove_file(file) };
            if let Err(e) = put {
                msg += &format!(" {} could not be put back ({e}).", file.display());
                if let Some(text) = old {
                    let kept = owe_restore(file, &self.text, text).unwrap_or_else(|_| { keep.push(copy.clone()); copy.clone() });
                    msg += &format!(" Its old text is in {}.", kept.display());
                }
            }
        }
        self.discard(&keep);
        msg
    }
    /// a file it cannot remove is never reused: the next run stops and names it; after a successful publish only the old copies can remain
    fn discard(self, keep: &[PathBuf]) {
        for (_, staged, copy, _) in &self.files {
            let _ = std::fs::remove_file(staged);
            if !keep.contains(copy) { let _ = std::fs::remove_file(copy); }
        }
    }
}

const LISTS: [&str; 2] = ["skins.galacta", "skins.txt"]; // the game's first choice first
/// Kinds recognized for both lists. The scan also passes skins.galacta.repakxtra-cleanup to the saved-copy check.
const SIDE_FILES: [&str; 6] = ["new", "old", "published", "restore", "restore-tmp", "replaced"];

fn side(file: &Path, ext: &str) -> PathBuf {
    let mut s = file.as_os_str().to_owned();
    s.push(format!(".{ext}"));
    s.into()
}

/// the record a later run needs to put a file back: the failed run's published text and the old text, renamed into place last
fn owe_restore(file: &Path, published: &str, old: &str) -> std::io::Result<PathBuf> {
    std::fs::write(side(file, "repakxtra-published"), published)?;
    let (tmp, restore) = (side(file, "repakxtra-restore-tmp"), side(file, "repakxtra-restore"));
    std::fs::write(&tmp, old)?;
    std::fs::rename(&tmp, &restore)?;
    Ok(restore)
}

/// "a", "a and b", "a, b, and c".
fn listed(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [a, b] => format!("{a} and {b}"),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    }
}

fn read_list(file: &Path) -> std::io::Result<Option<String>> {
    match std::fs::read_to_string(file) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Written from the bytes already read: a copy would keep a read-only list's attribute and block every later run.
fn write_bak(bak: &Path, text: &str) -> std::io::Result<()> {
    std::fs::write(bak, text).or_else(|e| match std::fs::metadata(bak) {
        Ok(m) if m.permissions().readonly() => {
            let mut p = m.permissions();
            p.set_readonly(false);
            std::fs::set_permissions(bak, p)?;
            std::fs::write(bak, text)
        }
        _ => Err(e),
    })
}

/// removes every line of this copy's owner, so a dropped skin leaves too; with if_listed, only when the list still names the copy
fn stage_manifest(content: &Path, lines: &[String], owner: &str, if_listed: bool) -> Result<Option<Manifest>, String> {
    let fail = |e: std::io::Error| format!("Could not write Galacta's skin list: {e}");
    let dir = content.join("Marvel").join("ProjectGalacta");
    let at = |name: &str, ext: &str| dir.join(format!("{name}.{ext}"));
    let (galacta, txt) = (dir.join(LISTS[0]), dir.join(LISTS[1]));
    let now = || format!("Both lists were left untouched, and Galacta uses {} and {} as they are now.", galacta.display(), txt.display());
    let advice = "Those files can be deleted once you are satisfied with the two lists.";
    let unreadable = |file: &Path, e: std::io::Error| format!("Galacta's skin list {} could not be read, so it was left as it is. It must be a UTF-8 text file ({e}).", file.display());
    // every file the converter leaves beside the lists, and any unknown side file, stops the run before it reads or writes anything
    let owed = |name: &str| at(name, "repakxtra-restore").exists();
    let mut left: Vec<PathBuf> = LISTS.iter().flat_map(|name| ["repakxtra-new", "repakxtra-old", "repakxtra-published", "repakxtra-restore-tmp"].map(|ext| (name, ext)))
        .filter(|&(name, ext)| !(owed(name) && (ext == "repakxtra-old" || ext == "repakxtra-published")))
        .map(|(name, ext)| at(name, ext)).filter(|p| p.exists()).collect();
    let scan_error = |e| format!("Could not scan {} for files left beside Galacta's skin lists ({e}). {}", dir.display(), now());
    match std::fs::read_dir(&dir) {
        Ok(entries) => for entry in entries {
            let entry = entry.map_err(scan_error)?;
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            let kind = LISTS.iter().find_map(|list| name.strip_prefix(&format!("{list}.repakxtra-")));
            if kind.is_some_and(|k| !SIDE_FILES.contains(&k)) { left.push(entry.path()) }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound
            && std::fs::symlink_metadata(&dir).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) => {}
        Err(e) => return Err(scan_error(e)),
    }
    if !left.is_empty() {
        // quiet cleanup: a run that closed before its first rename leaves only copies; they are deleted only when each list still equals its copy
        // no list is ever written here
        let copies: Vec<PathBuf> = ["repakxtra-new", "repakxtra-old"].iter().flat_map(|ext| LISTS.map(|name| at(name, ext))).filter(|p| left.contains(p)).collect();
        let pending = at(LISTS[0], "repakxtra-cleanup");
        let pending_exists = left.contains(&pending);
        let first_old = at(LISTS[0], "repakxtra-old");
        let missing = |r: &std::io::Result<Vec<u8>>| r.as_ref().is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
        let untouched = LISTS.iter().all(|&name| {
            let list = std::fs::read(dir.join(name));
            let copy = std::fs::read(at(name, "repakxtra-old"));
            if name == LISTS[0] && pending_exists {
                return list.as_ref().is_ok_and(|live| std::fs::read(&pending).is_ok_and(|saved| &saved == live)
                    && (missing(&copy) || copy.as_ref().is_ok_and(|saved| saved == live)));
            }
            match (list, copy) {
                (Ok(list), Ok(copy)) => list == copy,
                (list, copy) => missing(&list) && missing(&copy),
            }
        });
        if copies.len() + usize::from(pending_exists) != left.len() || LISTS.iter().any(|name| owed(name)) || !untouched {
            let left: Vec<String> = left.iter().map(|p| p.display().to_string()).collect();
            return Err(format!("An earlier run left {} beside Galacta's skin lists. {} {advice}", listed(&left), now()));
        }
        // Keep the first snapshot on disk until the last one is gone. A failed delete never needs a write to undo it.
        let keep_first = copies.contains(&first_old) && copies.contains(&at(LISTS[1], "repakxtra-old"));
        for copy in &copies { // staged lists first, saved copies last
            if copy == &first_old && keep_first && !pending_exists {
                let save = std::fs::File::open(copy).and_then(|mut src| {
                    std::io::copy(&mut src, &mut std::fs::File::create_new(&pending)?)
                });
                save.map_err(|e| format!("Could not save {} in {} before cleanup ({e}). {}", copy.display(), pending.display(), now()))?;
            }
            if let Err(e) = std::fs::remove_file(copy) {
                return Err(format!("Could not delete {}, a copy an earlier run left beside Galacta's skin lists ({e}). {} Close whatever has it open and run the conversion again.",
                    copy.display(), now()));
            }
        }
        if keep_first || pending_exists {
            std::fs::remove_file(&pending).map_err(|e| format!("Could not delete {} after cleaning up the other copies ({e}). {} {advice}", pending.display(), now()))?;
        }
    }
    if LISTS.iter().any(|name| owed(name)) { // both lists must be readable before an owed restore replaces one
        for name in LISTS { read_list(&dir.join(name)).map_err(|e| unreadable(&dir.join(name), e))?; }
    }
    for name in LISTS { // a list an earlier run could not put back: only while it still holds what that run wrote
        let (file, restore, published) = (dir.join(name), at(name, "repakxtra-restore"), at(name, "repakxtra-published"));
        if !restore.exists() { continue }
        let ours = matches!((read_list(&file), std::fs::read_to_string(&published)), (Ok(Some(live)), Ok(p)) if live == p);
        if !ours {
            return Err(format!("Galacta's skin list {} changed after a failed run, so its old text was not put back. {} {} holds the list as it was before that run and {} holds what that run wrote. {advice}",
                file.display(), now(), restore.display(), published.display()));
        }
        std::fs::rename(&restore, &file).map_err(|e| format!("Galacta's skin list {} could not be put back from {} ({e}). Close whatever has it open and run the conversion again.",
            file.display(), restore.display()))?;
        let _ = std::fs::remove_file(&published);
        let _ = std::fs::remove_file(at(name, "repakxtra-old"));
    }
    let mut olds = Vec::new();
    for name in LISTS {
        olds.push(read_list(&dir.join(name)).map_err(|e| unreadable(&dir.join(name), e))?);
    }
    let field = |l: &str, n: usize| l.split('|').nth(n).map(str::to_ascii_lowercase);
    let key = |l: &str| field(l, 2).unwrap_or_else(|| l.to_ascii_lowercase());
    let bom = olds.iter().flatten().next().is_some_and(|t| t.starts_with('\u{feff}')); // the list the game reads
    // skins.galacta wins, plus skins.txt's own lines (an older build wrote only there): neither list loses a line
    let [galacta, txt] = [&olds[0], &olds[1]].map(|o| { let t = o.as_deref().unwrap_or_default(); t.strip_prefix('\u{feff}').unwrap_or(t).lines().map(str::trim_end).collect::<Vec<_>>() });
    let seen: HashSet<_> = galacta.iter().map(|l| key(l)).collect();
    let old: Vec<&str> = galacta.iter().copied().chain(txt.iter().copied().filter(|l| !seen.contains(&key(l)))).collect();
    let ours: HashSet<_> = lines.iter().filter_map(|l| field(l, 2)).collect();
    let folder = format!("/{}/", owner.to_ascii_lowercase());
    if if_listed && !old.iter().any(|l| field(l, 2).is_some_and(|m| m.contains(&folder))) { return Ok(None) }
    let mut all: Vec<String> = old.into_iter()
        .filter(|l| !l.is_empty() && !field(l, 2).is_some_and(|m| ours.contains(&m) || m.contains(&folder)))
        .map(|l| if l.split('|').count() == 5 { format!("{l}|0") } else { l.to_string() })
        .collect();
    all.extend(lines.iter().cloned());
    std::fs::create_dir_all(&dir).map_err(fail)?;
    // a skins.txt row that loses to skins.galacta's row for the same mesh is kept in a side file that only grows; shortcut: the user deletes it
    let winners: HashSet<&str> = galacta.iter().copied().collect();
    let lost: Vec<&str> = txt.iter().copied()
        .filter(|l| !l.is_empty() && seen.contains(&key(l)) && !winners.contains(l) && !field(l, 2).is_some_and(|m| ours.contains(&m) || m.contains(&folder)))
        .collect();
    if !lost.is_empty() {
        let replaced = at(LISTS[1], "repakxtra-replaced");
        let kept = match std::fs::read(&replaced) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(format!("Could not read Galacta's replaced rows from {}: {e}", replaced.display())),
        };
        let mut have: HashSet<&str> = kept.split(|&b| b == b'\n')
            .filter_map(|line| std::str::from_utf8(line).ok())
            .map(|line| line.trim_end_matches('\r'))
            .collect();
        let mut add: String = lost.into_iter().filter(|line| have.insert(*line)).map(|line| format!("{line}\r\n")).collect();
        if !add.is_empty() {
            use std::io::Write;
            match kept.last() {
                Some(b'\r') => add.insert(0, '\n'),
                Some(b'\n') | None => {}
                Some(_) => add.insert_str(0, "\r\n"),
            }
            std::fs::OpenOptions::new().create(true).append(true).open(&replaced).and_then(|mut f| f.write_all(add.as_bytes()))
                .map_err(|e| format!("Could not append Galacta's replaced rows to {}: {e}", replaced.display()))?;
        }
    }
    let text: String = (if bom { "\u{feff}" } else { "" }).to_string() + &all.iter().map(|l| format!("{l}\r\n")).collect::<String>();
    let mut manifest = Manifest { text: text.clone(), files: Vec::new() };
    for (name, old) in LISTS.into_iter().zip(olds) {
        let (file, staged, copy) = (dir.join(name), dir.join(format!("{name}.repakxtra-new")), dir.join(format!("{name}.repakxtra-old")));
        let step = old.as_ref().map_or(Ok(()), |o| write_bak(&dir.join(format!("{name}.bak")), o).and_then(|()| std::fs::write(&copy, o)))
            .and_then(|()| std::fs::write(&staged, &text));
        manifest.files.push((file, staged, copy, old));
        if let Err(e) = step {
            manifest.discard(&[]);
            return Err(fail(e));
        }
    }
    Ok(Some(manifest))
}

/// makes the Galacta copy of one mod beside it; with on, it is listed and the original turned off in one go, so closing the window midway still finishes
/// without on, the copy keeps its on or off state and its manifest lines are refreshed
#[tauri::command]
pub async fn xtra_galacta_make(window: tauri::Window, path: String, name: String, usmap_path: String, on: bool, portraits: Option<PortraitMode>, state: State<'_, Arc<Mutex<AppState>>>) -> Result<Made, String> {
    let _one = ONE.try_lock().map_err(|_| "Another mod is already being converted. Try again when it is done.")?;
    let name = file_safe(&name);
    if name.is_empty() {
        return Err("The mod needs a name.".into());
    }
    let original = PathBuf::from(&path);
    let utoc = crate::xtra_bundle::companion(&original, "utoc");
    if !utoc.is_file() {
        return Err(format!("Only IoStore mods (.utoc and .ucas) can be made Galacta compatible. Install it through {} first.", crate::xtra_edition::APP_NAME));
    }
    let raw_owner = raw_owner_id(&utoc)?;
    let owner = owner_id(&utoc)?;
    let stem = copy_stem(&original, &owner)?;
    check_orphan_copy(&original, &owner)?;
    let portraits = match portraits {
        Some(mode) => mode,
        None => effective_portrait_mode(&owner, Some(&original))?,
    };
    let paks = crate::xtra_ko::paks(&state)?;
    let token = uuid::Uuid::new_v4().to_string();
    if !crate::xtra_vfx::xtra_vfx_claim(window.clone(), token.clone(), Some(name.clone())) {
        return Err("Wait for the Mod Updater to finish first.".into());
    }
    let work = std::env::temp_dir().join("repak-x").join("galacta").join(format!("{}-{token}", std::process::id())); // <pid>-: sweep_work_dirs clears it after a closed run
    let built = build(&utoc, &original, &name, &paks, &usmap_path, &work, &stem, &owner, portraits).await;
    crate::xtra_vfx::xtra_vfx_release(window.clone(), token);
    let placed = match built {
        Ok((base, lines, left_out, missing_portraits, skipped_portraits)) => {
            let skins = lines.iter().filter_map(|l| l.split('|').nth(1)).map(str::to_string).collect();
            let content = paks.parent().ok_or("The game folder has no Content folder")?.to_path_buf();
            let dir = utoc.parent().ok_or("The mod has no folder")?.to_path_buf();
            let source = original.clone();
            crate::blocking(move || {
                let _mutation = crate::xtra_mutation::edit()?;
                crate::xtra_identity::upstream_guard()?;
                if raw_owner_id(&utoc)? != raw_owner || owner_id(&utoc)? != owner {
                    return Err("The source bundle changed during conversion. Try again.".into());
                }
                check_orphan_copy(&source, &owner)?;
                let copy = copy_stem(&source, &owner)?;
                if copy != stem {
                    return Err("The Galacta copy was renamed during conversion. Try again.".into());
                }
                let exists = copy_exists(&dir, &stem);
                if exists && missing_portraits > 0 {
                    return Err("Could not generate the requested skin card. The existing copy was kept. See Logs for details.".into());
                }
                // the copy's own name, on or off, and Galacta's skin list, which it reads while the game runs
                crate::xtra_lock::change(&[dir.join(format!("{stem}.pak"))]).map_err(crate::xtra_lock::plain)?;
                // the skin list is written beside the old one first, so a failure on either side changes neither
                let active = dir.join(format!("{stem}.pak")).is_file();
                // a copy that is off keeps its lines (turning it off only renames it): rebuilt, they are replaced, never added back
                let manifest = if on || active || exists { stage_manifest(&content, &lines, &owner, !(on || active))? } else { None };
                let (pak, undo) = match install(&base, &dir, &stem, on) {
                    Ok(done) => done,
                    Err(e) => {
                        if let Some(m) = manifest { m.discard(&[]) }
                        return Err(crate::xtra_lock::plain(e)); // the window shows it as it is
                    }
                };
                if let Some(m) = manifest {
                    if let Err(e) = m.commit() {
                        return Err(match undo.run() { Ok(()) => e, Err(left) => format!("{e} {left}") });
                    }
                }
                ensure_store(); // from now on this user's sources are followed across drives (carry_owner)
                let note = if missing_portraits > 0 {
                    Some("Some skin card portraits could not be generated. See Logs for details.".into())
                } else if skipped_portraits {
                    Some("This mod changes several skins. Add a mod portrait for each skin to show its artwork.".into())
                } else { None };
                Ok(Made { path: pak.to_string_lossy().into_owned(), skins, left_out, missing_portraits, note })
            }).await
        }
        Err(e) => Err(e),
    };
    let _ = std::fs::remove_dir_all(&work);
    let mut made = placed?;
    // if the original cannot be turned off, the copy stays (it only adds Galacta files) and the row says so
    let original_on = original.extension().is_some_and(|x| x.eq_ignore_ascii_case("pak"));
    if on && original_on {
        if let Err(e) = crate::toggle_mod(path, window, state, None).await {
            let warning = format!("The original is still on: {}", crate::xtra_lock::plain(e));
            made.note = Some(made.note.take().map_or_else(|| warning.clone(), |note| format!("{note} {warning}")));
        }
    }
    Ok(made)
}

/// One mod for the Galacta window's list.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listed {
    path: String,
    owner: String,
    name: String,
    enabled: bool,
    hero: Option<String>,
    modified: u64,
    /// "mesh" or "texture"
    kind: &'static str,
    /// Its Galacta version is already beside it
    made: bool,
    /// It ships its own skin card (card_facts)
    own_card: bool,
    /// It changes one skin, so a card can be made from the game's (card_facts)
    one_skin: bool,
}

/// the Library's mods a Galacta version can be made from, read from their .utoc; Galacta mods and copies made here are left out
#[tauri::command]
pub async fn xtra_galacta_list(state: State<'_, Arc<Mutex<AppState>>>) -> Result<Vec<Listed>, String> {
    let mods = crate::get_pak_files(None, None, None, state.clone()).await?;
    let state = state.inner().clone();
    crate::blocking(move || {
        let galacta_state = {
            let _guard = STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            load_state(&store_path())?
        };
        let mut folders: HashMap<PathBuf, Option<Vec<String>>> = HashMap::new();
        Ok(mods.into_iter().filter_map(|m| {
            let utoc = m.utoc_path.clone().filter(|u| u.is_file())?;
            let files: Vec<String> = crate::utoc_utils::try_read_utoc(&utoc).ok()?.into_iter().map(|e| e.file_path).collect();
            let kind = kind_of(&files)?;
            let file = m.path.file_name()?.to_string_lossy().to_string();
            let name = m.custom_name.clone().filter(|c| !c.is_empty()).unwrap_or_else(|| bare(crate::xtra_bundle::stem(&file)).to_string());
            let owner = owner_id_in(&utoc, &galacta_state).ok()?;
            let dir = m.path.parent()?;
            let in_dir = folders.entry(dir.to_path_buf()).or_insert_with_key(|d| main_stems(d).ok()).as_deref()?;
            // two copies of it: listed as made, so Convert says which to keep instead of the row going missing
            let made = copy_stem_in(in_dir, &m.path, &owner).map_or(true, |stem| copy_exists(dir, &stem));
            // the mod list leaves the hero empty for most mods: it comes from their details, as in the Encrypt window
            let hero = m.character_name.clone().filter(|c| !c.is_empty())
                .or_else(|| crate::compute_mod_details(&m.path, &state).ok().map(|d| d.character_name).filter(|c| !c.is_empty()));
            let (own_card, one_skin) = card_facts(&files);
            Some(Listed { path: m.path.to_string_lossy().into_owned(), owner, name, enabled: m.enabled, hero, modified: m.modified_date, kind, made, own_card, one_skin })
        }).collect())
    }).await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// times a Galacta conversion into temp and prints a hash of each packed file; needs REPAKXTRA_BENCH_MOD and REPAKXTRA_BENCH_USMAP
    #[test]
    #[ignore]
    fn galacta_bench() {
        let (Some(utoc), Some(usmap)) = (std::env::var_os("REPAKXTRA_BENCH_MOD").map(PathBuf::from), std::env::var("REPAKXTRA_BENCH_USMAP").ok()) else { return };
        crate::xtra_vfx::tune_dotnet_gc();
        let paks = utoc.parent().unwrap().parent().unwrap().to_path_buf();
        let work = tempfile::tempdir().unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        if std::env::var_os("REPAKXTRA_BENCH_WARM").is_some() { // as when its window has been open a moment
            rt.block_on(crate::xtra_vfx::xtra_vfx_warm(paks.to_string_lossy().into_owned()));
        }
        let t = std::time::Instant::now();
        let made = rt.block_on(build(&utoc, &utoc.with_extension("pak"), "Bench", &paks, &usmap, work.path(), "Bench", "GTest", PortraitMode::On));
        println!("[galacta total] {:.2} s, {:?}", t.elapsed().as_secs_f32(), made.as_ref().map(|m| (&m.1, m.2)));
        use sha2::{Digest, Sha256};
        let mut files: Vec<PathBuf> = walkdir::WalkDir::new(work.path().join("pack")).into_iter().flatten().filter(|e| e.file_type().is_file()).map(|e| e.into_path()).collect();
        files.sort();
        let mut all = Sha256::new();
        for f in &files {
            all.update(f.strip_prefix(work.path()).unwrap().to_string_lossy().as_bytes());
            all.update(std::fs::read(f).unwrap());
        }
        println!("[galacta out] {} files, sha256 {:x}", files.len(), all.finalize());
    }
    use serde_json::json;

    /// Makes the copy of every mod the maker takes, by the route REPAKXTRA_NATIVE_FIRST picks, and keeps each with what the app is told.
    #[test]
    #[ignore = "reads RX_MODS and RX_PAKS with RX_MI_USMAP, writes RX_COPIES, optional RX_SHARE (part/of)"]
    fn every_librarys_skin_copy() {
        let var = |k: &str| PathBuf::from(std::env::var(k).expect(k));
        let (paks, usmap, out) = (var("RX_PAKS"), var("RX_MI_USMAP").to_string_lossy().to_string(), var("RX_COPIES"));
        let share = std::env::var("RX_SHARE").unwrap_or("0/1".into());
        let (part, of) = share.split_once('/').map(|(a, b)| (a.parse::<usize>().unwrap(), b.parse::<usize>().unwrap())).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let mut utocs: Vec<PathBuf> = walkdir::WalkDir::new(var("RX_MODS")).into_iter().flatten().map(|e| e.into_path()).filter(|p| p.extension().is_some_and(|x| x == "utoc")).collect();
        utocs.sort();
        let taken: Vec<PathBuf> = utocs.into_iter().filter(|u| crate::utoc_utils::try_read_utoc(u).is_ok_and(|l| kind_of(&l.into_iter().map(|e| e.file_path).collect::<Vec<_>>()).is_some())).collect();
        eprintln!("{} mods the maker takes", taken.len());
        for utoc in taken.iter().skip(part).step_by(of) {
            let name = utoc.file_stem().unwrap().to_string_lossy().to_string();
            let (dir, work) = (out.join(&name), out.join("work"));
            if dir.join("told.json").is_file() { continue }
            let _ = std::fs::remove_dir_all(&dir);
            let _ = std::fs::remove_dir_all(&work);
            std::fs::create_dir_all(&dir).unwrap();
            let t = std::time::Instant::now();
            let made = rt.block_on(build(utoc, &utoc.with_extension("pak"), "A cöpy", &paks, &usmap, &work, "x", "GTest", PortraitMode::On));
            let secs = t.elapsed().as_secs_f32();
            let told = match made {
                Ok((base, lines, left_out, missing, skipped)) => {
                    for ext in ["utoc", "ucas", "pak"] { std::fs::rename(base.with_extension(ext), dir.join("x").with_extension(ext)).unwrap() }
                    let head = std::fs::read(dir.join("x.utoc")).unwrap();
                    // version, block size, encryption and compression flags
                    json!({"lines": lines, "leftOut": left_out, "missing": missing, "skipped": skipped, "head": [head[16], head[48..52], head[80]]})
                }
                Err(e) => json!({"error": e}),
            };
            eprintln!("{name}: {secs:.2} s {}", told["error"]);
            std::fs::write(dir.join("told.json"), told.to_string()).unwrap();
        }
        let _ = std::fs::remove_dir_all(out.join("work"));
    }

    /// Which of the game's files the card rule takes, for every skin the game has.
    #[test]
    #[ignore = "reads RX_PAKS"]
    fn the_games_own_skin_cards() {
        let paks = PathBuf::from(std::env::var("RX_PAKS").unwrap());
        let files: Vec<String> = crate::xtra_broken::game_containers(&paks).into_iter().flat_map(|(toc, _, _)| crate::utoc_utils::try_read_utoc(&toc).unwrap()).map(|e| e.file_path.replace('\\', "/")).collect();
        let skins: BTreeSet<_> = files.iter().filter_map(|f| skin_of(&game_path(f.get(f.find("Marvel/Content/")?..)?))).collect();
        let textures: Vec<_> = files.iter().filter(|f| f.contains("/UI/") && short(f).to_ascii_lowercase().starts_with("t_")).collect();
        let cards: Vec<_> = skins.iter().flat_map(|(hero, skin)| textures.iter().filter(move |f| game_card_path(f, hero, skin))).collect();
        let first = skins.iter().step_by(100).map(|(hero, skin)| game_portrait_candidates(&paks, hero, skin).len()).sum::<usize>();
        let game = crate::xtra_iostore_read::Index::stock(&paks, &crate::xtra_iostore_read::aes_key()).unwrap();
        let mut here: Vec<String> = game.containers().iter().flat_map(|c| c.files().unwrap()).map(|f| f.raw).collect();
        let mut all = files.clone();
        for list in [&mut here, &mut all] {
            list.iter_mut().for_each(|f| *f = f.trim_start_matches("../").to_string());
            list.sort();
        }
        assert!(here == all, "the two file lists: {} and {}", here.len(), all.len());
        assert!(skins.iter().step_by(100).all(|(hero, skin)| native::has_card(&game, hero, skin) == Ok(false)));
        eprintln!("{} files, {} skins, {} t_ files under UI, {} are cards {:?}, {first} for a sample asked as the app asks", files.len(), skins.len(), textures.len(), cards.len(), cards.first());
        assert!(files.len() > 500_000 && skins.len() > 500);
    }

    #[test]
    fn names_and_skins() {
        assert_eq!(skin_of("/Game/Marvel/Characters/1026/1026001/Meshes/SK_1026_1026001"), Some(("1026".into(), "1026001".into())));
        assert_eq!(skin_of("/Game/Marvel/Characters/1026/1011001/Meshes/X"), None, "another hero's skin id");
        assert_eq!(skin_of("/Game/Marvel/Characters/1026/1026001"), None, "the folder itself");
        assert_eq!(bare("Black Skin_9999999_P"), "Black Skin");
        assert_eq!(bare("black skin_9999999_p"), "black skin");
        assert_eq!(bare("Skin_v2"), "Skin_v2");
        assert_eq!(rel_path(&game_path("Marvel/Content/Marvel/X/Y")), "Marvel/Content/Marvel/X/Y");
    }

    #[test]
    fn mesh_and_texture_mods_are_told_apart() {
        let v = |f: &[&str]| f.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let c = "../../../Marvel/Content/Marvel/Characters/1026/1026001";
        assert_eq!(kind_of(&v(&[&format!("{c}/Textures/T_Body_D.uasset"), &format!("{c}/Meshes/SK_1026_1026001.uasset")])), Some("mesh"));
        assert_eq!(kind_of(&v(&[&format!("{c}/Textures/T_Body_D.uasset")])), Some("texture"));
        assert_eq!(kind_of(&v(&[&format!("{c}/Meshes/SK_1026_1026001_Lobby.uasset")])), Some("mesh"), "a lobby mesh alone");
        assert_eq!(kind_of(&v(&["../../../Marvel/Content/Marvel/VFX/T_Glow.uasset"])), None);
        assert_eq!(kind_of(&v(&[&format!("{c}/Meshes/SK_1026_1026001.uasset"), "../../../Marvel/Content/Marvel/ProjectGalacta/Meshes/1026/1026001/X/SK.uasset"])), None);
    }

    #[test]
    fn rename_moves_the_package_and_its_imports_only() {
        let mut a = json!({
            "FolderName": "/Game/C/SK_1",
            "NameMap": ["/Game/C/SK_1", "/Game/C/MI_A"],
            "Imports": [
                {"ObjectName": "/Game/C/MI_A", "ClassName": "Package", "OuterIndex": 0},
                {"ObjectName": "MI_A", "ClassName": "MaterialInstanceConstant", "OuterIndex": -1},
                {"ObjectName": "/Game/C/SK_1_Skeleton", "ClassName": "Package", "OuterIndex": 0},
                {"ObjectName": "SK_1_Skeleton", "ClassName": "Skeleton", "OuterIndex": -3}
            ],
            "Exports": [{"ObjectName": "SK_1", "OuterIndex": 0}, {"ObjectName": "MorphA", "OuterIndex": 1}]
        });
        // listed in another case than the file spells its own path and its import
        let map = HashMap::from([("/Game/c/SK_1".to_string(), "/Game/G/SK_1_F".to_string()), ("/Game/c/MI_A".to_string(), "/Game/G/MI_A_F".to_string())]);
        rename(&mut a, &map);
        assert_eq!(a["FolderName"], "/Game/G/SK_1_F");
        assert_eq!(a["Exports"][0]["ObjectName"], "SK_1_F");
        assert_eq!(a["Exports"][1]["ObjectName"], "MorphA");
        assert_eq!(a["Imports"][0]["ObjectName"], "/Game/G/MI_A_F");
        assert_eq!(a["Imports"][1]["ObjectName"], "MI_A_F");
        assert_eq!(a["Imports"][3]["ObjectName"], "SK_1_Skeleton", "the game's skeleton stays");
        let names: Vec<&str> = a["NameMap"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        assert_eq!(&names[..2], ["/Game/C/SK_1", "/Game/C/MI_A"], "old names keep their indexes");
        assert!(names.contains(&"SK_1_F") && names.contains(&"/Game/G/MI_A_F"));
    }

    #[test]
    fn the_manifest_keeps_other_lines_and_replaces_ours() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("Marvel/ProjectGalacta");
        std::fs::create_dir_all(&dir).unwrap();
        // an old app's line (no form number), one of ours to replace, and another tool's 6-field line with form 2
        std::fs::write(dir.join("skins.txt"), "1026|1026001|/Game/A/SK_A.SK_A|A|x\r\n1026|1026001|/Game/B/SK_B.SK_B|Old B|repakxtra|0\r\n1026|1026001|/Game/C/SK_C.SK_C|C|y|2\r\n").unwrap();
        stage_manifest(d.path(), &["1026|1026001|/Game/B/SK_B.SK_B|New B|repakxtra|0|/Game/B/SK_L.SK_L|".into()], "G1", false).unwrap().unwrap().commit().unwrap();
        let want: &[u8] = b"1026|1026001|/Game/A/SK_A.SK_A|A|x|0\r\n1026|1026001|/Game/C/SK_C.SK_C|C|y|2\r\n1026|1026001|/Game/B/SK_B.SK_B|New B|repakxtra|0|/Game/B/SK_L.SK_L|\r\n";
        assert_eq!(std::fs::read(dir.join("skins.txt")).unwrap(), want,
            "CRLF, a 5-field line gets its form number, another tool's 6-field line stays as it is");
        assert_eq!(std::fs::read(dir.join("skins.galacta")).unwrap(), want, "the game's preferred list gets the same text");
        assert!(std::fs::read_to_string(dir.join("skins.txt.bak")).unwrap().contains("Old B"));
        assert!(!dir.join("skins.galacta.bak").exists(), "no backup of a list that was not there");
        let fresh = tempfile::tempdir().unwrap();
        stage_manifest(fresh.path(), &["1|2|/Game/C.C|C|repakxtra|0".into()], "G1", false).unwrap().unwrap().commit().unwrap();
        assert!(fresh.path().join("Marvel/ProjectGalacta/skins.txt").is_file(), "made when Galacta has none yet");
        // Another copy with the same display name has a separate mesh package.
        stage_manifest(fresh.path(), &["1|2|/Game/D.D|C|repakxtra|0".into()], "G1", false).unwrap().unwrap().commit().unwrap();
        assert_eq!(std::fs::read_to_string(fresh.path().join("Marvel/ProjectGalacta/skins.txt")).unwrap(), "1|2|/Game/C.C|C|repakxtra|0\r\n1|2|/Game/D.D|C|repakxtra|0\r\n");
        // staged but not committed: the list is as it was
        stage_manifest(fresh.path(), &["1|2|/Game/E.E|E|repakxtra|0".into()], "G1", false).unwrap().unwrap().discard(&[]);
        assert!(!std::fs::read_to_string(fresh.path().join("Marvel/ProjectGalacta/skins.txt")).unwrap().contains("/Game/E.E"));
        assert!(!fresh.path().join("Marvel/ProjectGalacta/skins.txt.repakxtra-new").exists());
        assert!(!fresh.path().join("Marvel/ProjectGalacta/skins.galacta.repakxtra-new").exists());
        // a rebuilt copy that no longer covers skin 2 drops that skin's line, and another copy's line stays
        let mine = "/Game/Marvel/ProjectGalacta/Meshes/1/2/Gab12/SK_X_Gab12.SK_X_Gab12";
        let theirs = "/Game/Marvel/ProjectGalacta/Meshes/1/2/Gcd34/SK_Y_Gcd34.SK_Y_Gcd34";
        for list in LISTS { // as the Companion App writes them
            std::fs::write(fresh.path().join("Marvel/ProjectGalacta").join(list), format!("1|2|{mine}|X|repakxtra|0
1|2|{theirs}|Y|repakxtra|0
")).unwrap();
        }
        stage_manifest(fresh.path(), &["1|3|/Game/Marvel/ProjectGalacta/Meshes/1/3/Gab12/SK_Z_Gab12.SK_Z_Gab12|X|repakxtra|0".into()], "GAB12", false).unwrap().unwrap().commit().unwrap();
        let list = std::fs::read_to_string(fresh.path().join("Marvel/ProjectGalacta/skins.txt")).unwrap();
        assert!(!list.contains(mine) && list.contains(theirs) && list.contains("/1/3/Gab12/"), "{list}");
    }

    #[test]
    fn a_manifest_line_names_the_lobby_mesh_and_portrait() {
        let g = "/Game/Marvel/ProjectGalacta/Meshes/1026/1026001/G1";
        let (mesh, lobby, card) = (format!("{g}/SK_1026_1026001_G1"), format!("{g}/SK_1026_1026001_Lobby_G1"), format!("{g}/T_Card_G1"));
        let line = |lobby: Option<&str>, card: Option<&str>| manifest_line("1026", "1026001", &mesh, "A|b", lobby, card);
        let start = format!("1026|1026001|{mesh}.SK_1026_1026001_G1|A b|{AUTHOR}|0|");
        assert_eq!(line(Some(&lobby), Some(&card)), format!("{start}{lobby}.SK_1026_1026001_Lobby_G1|{card}.T_Card_G1"));
        assert_eq!(line(Some(&lobby), None), format!("{start}{lobby}.SK_1026_1026001_Lobby_G1|"), "a lobby mesh only");
        assert_eq!(line(None, Some(&card)), format!("{start}|{card}.T_Card_G1"), "a portrait only");
        assert_eq!(line(None, None), format!("{start}|"), "neither");
        for (l, c) in [(Some(lobby.as_str()), Some(card.as_str())), (Some(&lobby), None), (None, None)] {
            assert_eq!(line(l, c).split('|').count(), 8, "Galacta 1.7's eight fields");
        }
    }

    #[test]
    fn both_skin_lists_get_the_same_text_from_the_one_the_game_reads() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("Marvel/ProjectGalacta");
        std::fs::create_dir_all(&dir).unwrap();
        // the game reads skins.galacta when it exists: its lines win over skins.txt for the same mesh, and a line only skins.txt has is kept
        std::fs::write(dir.join("skins.galacta"), "1|2|/Game/G.G|G|y|0|/Game/GL.GL|\r\n").unwrap();
        std::fs::write(dir.join("skins.txt"), "1|2|/Game/G.G|Old G|y|0\r\n1|2|/Game/T.T|T|y|0\r\n").unwrap();
        stage_manifest(d.path(), &["1|2|/Game/M.M|M|repakxtra|0||".into()], "G1", false).unwrap().unwrap().commit().unwrap();
        let want = "1|2|/Game/G.G|G|y|0|/Game/GL.GL|\r\n1|2|/Game/T.T|T|y|0\r\n1|2|/Game/M.M|M|repakxtra|0||\r\n";
        assert_eq!(std::fs::read_to_string(dir.join("skins.galacta")).unwrap(), want);
        assert_eq!(std::fs::read_to_string(dir.join("skins.txt")).unwrap(), want);
        assert!(std::fs::read_to_string(dir.join("skins.galacta.bak")).unwrap().contains("/Game/G.G"));
        assert!(std::fs::read_to_string(dir.join("skins.txt.bak")).unwrap().contains("/Game/T.T"), "each list keeps its own backup");
        // only skins.txt: it is the source, and skins.galacta is made with the same text
        let only = tempfile::tempdir().unwrap();
        let dir = only.path().join("Marvel/ProjectGalacta");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("skins.txt"), "1|2|/Game/T.T|T|y|0\r\n").unwrap();
        stage_manifest(only.path(), &["1|2|/Game/M.M|M|repakxtra|0||".into()], "G1", false).unwrap().unwrap().commit().unwrap();
        let want = "1|2|/Game/T.T|T|y|0\r\n1|2|/Game/M.M|M|repakxtra|0||\r\n";
        assert_eq!(std::fs::read_to_string(dir.join("skins.txt")).unwrap(), want);
        assert_eq!(std::fs::read_to_string(dir.join("skins.galacta")).unwrap(), want);
    }

    #[test]
    fn an_upgrade_keeps_the_lines_an_older_build_wrote_only_to_skins_txt() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("Marvel/ProjectGalacta");
        std::fs::create_dir_all(&dir).unwrap();
        // the older build wrote its line to skins.txt only, then the Companion App wrote its own line to both
        std::fs::write(dir.join("skins.txt"), "1|2|/Game/Old.Old|Old|repakxtra|0\r\n1|2|/Game/C.C|C|companion|0\r\n").unwrap();
        std::fs::write(dir.join("skins.galacta"), "1|2|/Game/C.C|C|companion|0\r\n").unwrap();
        stage_manifest(d.path(), &["1|2|/Game/M.M|M|repakxtra|0||".into()], "G1", false).unwrap().unwrap().commit().unwrap();
        let want = "1|2|/Game/C.C|C|companion|0\r\n1|2|/Game/Old.Old|Old|repakxtra|0\r\n1|2|/Game/M.M|M|repakxtra|0||\r\n";
        for list in LISTS { assert_eq!(std::fs::read_to_string(dir.join(list)).unwrap(), want, "{list}") }
        // a second run keeps it too, so its .bak never holds the last copy of that line
        stage_manifest(d.path(), &["1|2|/Game/N.N|N|repakxtra|0||".into()], "G2", false).unwrap().unwrap().commit().unwrap();
        for list in LISTS { assert!(std::fs::read_to_string(dir.join(list)).unwrap().contains("/Game/Old.Old"), "{list}") }
        // an off copy listed only in skins.txt still counts as listed
        let off = tempfile::tempdir().unwrap();
        let dir = off.path().join("Marvel/ProjectGalacta");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("skins.txt"), "1|2|/Game/G/GAbc/Old.Old|x|repakxtra|0\r\n").unwrap();
        std::fs::write(dir.join("skins.galacta"), "1|2|/Game/C.C|C|companion|0\r\n").unwrap();
        assert!(stage_manifest(off.path(), &["1|2|/Game/G/GAbc/New.New|x|repakxtra|0||".into()], "GAbc", true).unwrap().is_some());
    }

    /// Every list and leftover beside them, to show a stopped run changed nothing.
    fn snapshot(dir: &Path) -> Vec<(String, Vec<u8>)> {
        let mut all: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().filter(|e| e.path().is_file())
            .map(|e| (e.file_name().to_string_lossy().into_owned(), std::fs::read(e.path()).unwrap())).collect();
        all.sort();
        all
    }

    /// the stop names exactly these leftovers, says both lists stay as Galacta uses them, and picks no winner
    fn assert_stop(e: &str, dir: &Path, leftovers: &[&str]) {
        for name in leftovers { assert!(e.contains(&dir.join(name).display().to_string()), "names {name}: {e}") }
        let named = e.matches(&dir.display().to_string()).count();
        assert_eq!(named, leftovers.len() + 2, "only the leftovers and the two lists are named: {e}");
        assert!(e.contains(&dir.join("skins.galacta").display().to_string()) && e.contains(&dir.join("skins.txt").display().to_string()), "{e}");
        assert!(e.contains("untouched") && e.contains("as they are now") && e.contains("can be deleted once you are satisfied with the two lists"), "{e}");
        assert!(!e.contains(';') && !e.contains("Compare") && !e.contains("copy back") && !e.contains("rows you want") && !e.contains("skin rows"), "asks for no row moving: {e}");
    }

    /// A conversion staged by the real code, then closed after its first rename, as commit does it.
    fn interrupt(d: &Path, dir: &Path) {
        for list in LISTS { std::fs::write(dir.join(list), "1|2|/Game/C.C|C|y|0\r\n").unwrap() }
        let staged = stage_manifest(d, &["1|2|/Game/M.M|M|repakxtra|0||".into()], "G1", false).unwrap().unwrap();
        std::fs::rename(dir.join("skins.galacta.repakxtra-new"), dir.join("skins.galacta")).unwrap();
        drop(staged); // the app closed: no roll back, no clean up
    }

    /// A conversion staged by the real code, then the app closed during the copy, before commit.
    fn close_during_copy(d: &Path, dir: &Path) { close_during_copy_with(d, dir, &LISTS) }

    /// The same, with only `lists` there before the run: each gets its .bak, -old, and -new, a missing one only its -new.
    fn close_during_copy_with(d: &Path, dir: &Path, lists: &[&str]) {
        for list in lists { std::fs::write(dir.join(list), "1|2|/Game/C.C|C|y|0\r\n").unwrap() }
        drop(stage_manifest(d, &["1|2|/Game/M.M|M|repakxtra|0||".into()], "G1", false).unwrap().unwrap());
        assert_eq!(snapshot(dir).len(), 2 + 3 * lists.len(), "each list, its .bak, and -old, plus both -new");
    }

    /// A conversion after a close during the copy ends exactly as one from a folder that held only `lists`.
    fn converts_as_from_a_clean_folder(lists: &[&str]) {
        let (d, dir) = galacta_dir();
        close_during_copy_with(d.path(), &dir, lists);
        stage_manifest(d.path(), &["1|2|/Game/N.N|N|repakxtra|0||".into()], "G2", false).unwrap().unwrap().commit().unwrap();
        let (clean, clean_dir) = galacta_dir();
        for list in lists { std::fs::write(clean_dir.join(list), "1|2|/Game/C.C|C|y|0\r\n").unwrap() }
        stage_manifest(clean.path(), &["1|2|/Game/N.N|N|repakxtra|0||".into()], "G2", false).unwrap().unwrap().commit().unwrap();
        assert_eq!(snapshot(&dir), snapshot(&clean_dir));
    }

    #[test]
    fn copies_left_by_a_close_during_the_copy_go_quietly_and_the_run_converts_as_from_a_clean_folder() {
        converts_as_from_a_clean_folder(&LISTS);
    }

    #[test]
    fn copies_left_by_a_close_with_only_skins_txt_go_quietly() {
        converts_as_from_a_clean_folder(&["skins.txt"]);
    }

    #[test]
    fn copies_left_by_a_close_with_no_list_yet_go_quietly() {
        converts_as_from_a_clean_folder(&[]);
    }

    #[test]
    fn a_list_made_after_a_close_without_a_saved_copy_stops_the_run() {
        let (d, dir) = galacta_dir();
        close_during_copy_with(d.path(), &dir, &["skins.txt"]);
        std::fs::write(dir.join("skins.galacta"), "1|2|/Game/C.C|C|y|0\r\n").unwrap(); // present now, no copy from before
        let before = snapshot(&dir);
        assert!(stage_manifest(d.path(), &["1|2|/Game/N.N|N|repakxtra|0||".into()], "G2", false).is_err());
        assert_eq!(snapshot(&dir), before, "nothing changed");
    }

    #[cfg(windows)]
    #[test]
    fn a_cleanup_stopped_on_the_last_saved_copy_converts_on_the_next_run() {
        use std::os::windows::fs::OpenOptionsExt;
        let (d, dir) = galacta_dir();
        close_during_copy(d.path(), &dir);
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(dir.join("skins.txt.repakxtra-old")).unwrap();
        let e = stage_manifest(d.path(), &["1|2|/Game/N.N|N|repakxtra|0||".into()], "G2", false).err().expect("the run stops");
        drop(held);
        assert!(e.contains("run the conversion again"), "{e}");
        for list in LISTS { assert_eq!(std::fs::read_to_string(dir.join(list)).unwrap(), "1|2|/Game/C.C|C|y|0\r\n", "{list}") }
        stage_manifest(d.path(), &["1|2|/Game/N.N|N|repakxtra|0||".into()], "G2", false).expect("the retry converts").unwrap().commit().unwrap();
    }

    #[test]
    fn cleanup_interrupted_between_saved_copies_keeps_both_originals() {
        let (d, dir) = galacta_dir();
        let first = "1|2|/Game/A.A|First|x|0\r\n";
        let second = "1|2|/Game/B.B|Second|y|0\r\n";
        for (list, rows) in LISTS.into_iter().zip([first, second]) {
            std::fs::write(dir.join(list), rows).unwrap();
        }
        let line = ["1|2|/Game/M.M|M|repakxtra|0||".to_string()];
        drop(stage_manifest(d.path(), &line, "G1", false).unwrap().unwrap());
        for list in LISTS { std::fs::remove_file(dir.join(format!("{list}.repakxtra-new"))).unwrap(); }
        let old = dir.join("skins.galacta.repakxtra-old");
        let marked = dir.join("skins.galacta.repakxtra-cleanup");
        std::fs::rename(&old, &marked).unwrap();

        std::fs::write(&old, "another saved copy").unwrap();
        let before = snapshot(&dir);
        let e = stage_manifest(d.path(), &line, "G1", false).err().expect("two saved copies");
        assert_stop(&e, &dir, &["skins.galacta.repakxtra-old", "skins.galacta.repakxtra-cleanup", "skins.txt.repakxtra-old"]);
        assert_eq!(snapshot(&dir), before);
        std::fs::remove_file(old).unwrap();

        stage_manifest(d.path(), &line, "G1", false).expect("the retry converts").unwrap().commit().unwrap();
        for list in LISTS { assert_eq!(std::fs::read_to_string(dir.join(list)).unwrap(), format!("{first}{second}{}\r\n", line[0])); }
        assert_eq!(std::fs::read_to_string(dir.join("skins.galacta.bak")).unwrap(), first);
        assert_eq!(std::fs::read_to_string(dir.join("skins.txt.bak")).unwrap(), second);
        assert!(!marked.exists());
    }

    #[test]
    fn a_failed_folder_scan_names_the_folder_and_changes_nothing() {
        let d = tempfile::tempdir().unwrap();
        let parent = d.path().join("Marvel");
        std::fs::create_dir(&parent).unwrap();
        let dir = parent.join("ProjectGalacta");
        std::fs::write(&dir, b"keep").unwrap();
        let before = snapshot(&parent);
        let e = stage_manifest(d.path(), &[], "G1", true).err().expect("the scan stops the run");
        assert!(e.contains(&format!("Could not scan {}", dir.display())), "{e}");
        assert_eq!(snapshot(&parent), before);
    }

    #[cfg(windows)]
    #[test]
    fn a_failed_archive_append_names_the_file_and_keeps_both_rows() {
        use std::os::windows::fs::OpenOptionsExt;
        let (d, dir) = galacta_dir();
        let archive = dir.join("skins.txt.repakxtra-replaced");
        let archived = "1|2|/Game/C.C|Earlier|z|0\r\n";
        let losing = "1|2|/Game/C.C|Custom|y|0\r\n";
        std::fs::write(&archive, archived).unwrap();
        std::fs::write(dir.join("skins.galacta"), "1|2|/Game/C.C|Game|x|0\r\n").unwrap();
        std::fs::write(dir.join("skins.txt"), losing).unwrap();
        let before = snapshot(&dir);
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(&archive).unwrap();
        let e = stage_manifest(d.path(), &[], "G1", false).err().expect("the append is blocked");
        assert!(e.contains("append") && e.contains(&archive.display().to_string()), "{e}");
        assert_eq!(snapshot(&dir), before);
        drop(held);
        stage_manifest(d.path(), &[], "G1", false).unwrap().unwrap().commit().unwrap();
        assert_eq!(std::fs::read_to_string(archive).unwrap(), format!("{archived}{losing}"));
    }

    #[test]
    fn an_unreadable_list_stops_an_owed_restore_before_it_is_applied() {
        let (d, dir) = galacta_dir();
        std::fs::write(dir.join("skins.galacta"), "failed\r\n").unwrap();
        std::fs::write(dir.join("skins.txt"), b"\xff\xfe bad").unwrap();
        std::fs::write(dir.join("skins.galacta.repakxtra-restore"), "old\r\n").unwrap();
        std::fs::write(dir.join("skins.galacta.repakxtra-published"), "failed\r\n").unwrap();
        let before = snapshot(&dir);
        let e = stage_manifest(d.path(), &["1|2|/Game/N.N|N|repakxtra|0||".into()], "G2", false).err().expect("the run stops");
        assert!(e.contains("UTF-8"), "{e}");
        assert_eq!(snapshot(&dir), before, "skins.galacta was not replaced");
    }

    #[test]
    fn an_unknown_converter_file_stops_the_run_and_is_named() {
        let (d, dir) = galacta_dir();
        for list in LISTS { std::fs::write(dir.join(list), "1|2|/Game/C.C|C|y|0\r\n").unwrap() }
        std::fs::write(dir.join("skins.galacta.repakxtra-publishing"), "record\r\n").unwrap(); // an older build's file
        let before = snapshot(&dir);
        let e = stage_manifest(d.path(), &["1|2|/Game/N.N|N|repakxtra|0||".into()], "G2", false).err().expect("the run stops");
        assert_stop(&e, &dir, &["skins.galacta.repakxtra-publishing"]);
        assert_eq!(snapshot(&dir), before, "nothing changed");
    }

    #[test]
    fn a_row_only_skins_txt_has_for_a_mesh_outlives_later_conversions() {
        let (d, dir) = galacta_dir();
        let edit = "1|2|/Game/C.C|C|y|0||/Game/P.P"; // a portrait set only in skins.txt
        std::fs::write(dir.join("skins.galacta"), "1|2|/Game/C.C|C|y|0||\r\n").unwrap();
        std::fs::write(dir.join("skins.txt"), format!("{edit}\r\n")).unwrap();
        for (owner, mesh) in [("G1", "M"), ("G2", "N"), ("G3", "O")] {
            stage_manifest(d.path(), &[format!("1|2|/Game/{mesh}.{mesh}|{mesh}|repakxtra|0||")], owner, false).unwrap().unwrap().commit().unwrap();
        }
        for list in LISTS { assert!(std::fs::read_to_string(dir.join(list)).unwrap().contains("1|2|/Game/C.C|C|y|0||\r\n"), "{list}: the game's list still wins") }
        let kept = snapshot(&dir).into_iter().any(|(_, bytes)| String::from_utf8_lossy(&bytes).lines().any(|l| l.trim_end() == edit));
        assert!(kept, "the skins.txt row is still on disk as a whole line: {:?}", snapshot(&dir).iter().map(|(n, _)| n.clone()).collect::<Vec<_>>());
    }

    #[test]
    fn a_row_is_kept_as_a_whole_line_after_an_archive_cut_short() {
        let (d, dir) = galacta_dir();
        let edit = "1|2|/Game/C.C|C|y|0||/Game/P.P";
        std::fs::write(dir.join("skins.galacta"), "1|2|/Game/C.C|C|y|0||\r\n").unwrap();
        std::fs::write(dir.join("skins.txt"), format!("{edit}\r\n")).unwrap();
        std::fs::write(dir.join("skins.txt.repakxtra-replaced"), &edit[..20]).unwrap(); // a write cut short, no line end
        stage_manifest(d.path(), &["1|2|/Game/M.M|M|repakxtra|0||".into()], "G1", false).unwrap().unwrap().commit().unwrap();
        let archive = std::fs::read_to_string(dir.join("skins.txt.repakxtra-replaced")).unwrap();
        assert!(archive.lines().any(|l| l == edit), "the row is a whole line: {archive:?}");
        assert!(archive.lines().any(|l| l == &edit[..20]), "the cut line stays as it was: {archive:?}");
    }

    #[test]
    fn a_row_is_archived_after_a_cut_inside_a_utf8_character() {
        let (d, dir) = galacta_dir();
        let edit = "1|2|/Game/C.C|C|y|0||/Game/Caf\u{fffd}";
        let cut = b"1|2|/Game/C.C|C|y|0||/Game/Caf\xc3";
        let archive = dir.join("skins.txt.repakxtra-replaced");
        std::fs::write(&archive, cut).unwrap();
        std::fs::write(dir.join("skins.galacta"), "1|2|/Game/C.C|C|y|0||\r\n").unwrap();
        std::fs::write(dir.join("skins.txt"), format!("{edit}\r\n")).unwrap();
        let next = "1|2|/Game/M.M|M|repakxtra|0||";
        stage_manifest(d.path(), &[next.into()], "G1", false).unwrap().unwrap().commit().unwrap();
        assert_eq!(std::fs::read(archive).unwrap(), [cut.as_slice(), b"\r\n", edit.as_bytes(), b"\r\n"].concat());
        for list in LISTS { assert!(std::fs::read_to_string(dir.join(list)).unwrap().lines().any(|l| l == next)) }
    }

    #[test]
    fn a_row_is_archived_once_across_retries_after_a_split_crlf() {
        let a = "1|2|/Game/C.C|C|y|0||/Game/A.A";
        let b = "1|2|/Game/C.C|C|y|0||/Game/B.B";
        for (ending, completed) in [("\r", "\r\n"), ("\r\r\n", "\r\r\n")] {
            let (d, dir) = galacta_dir();
            let archive = dir.join("skins.txt.repakxtra-replaced");
            std::fs::write(&archive, format!("{a}{ending}")).unwrap();
            std::fs::write(dir.join("skins.galacta"), "1|2|/Game/C.C|C|y|0||\r\n").unwrap();
            for rows in [format!("{a}\r\n{b}\r\n"), format!("{a}\r\n")] {
                std::fs::write(dir.join("skins.txt"), rows).unwrap();
                stage_manifest(d.path(), &["1|2|/Game/M.M|M|repakxtra|0||".into()], "G1", false).unwrap().unwrap().commit().unwrap();
            }
            assert_eq!(std::fs::read_to_string(archive).unwrap(), format!("{a}{completed}{b}\r\n"));
        }
    }

    #[test]
    fn identical_losing_rows_are_archived_once() {
        let (d, dir) = galacta_dir();
        let edit = "1|2|/Game/C.C|C|y|0||/Game/P.P";
        std::fs::write(dir.join("skins.galacta"), "1|2|/Game/C.C|C|y|0||\r\n").unwrap();
        std::fs::write(dir.join("skins.txt"), format!("{edit}\r\n{edit}\r\n")).unwrap();
        stage_manifest(d.path(), &["1|2|/Game/M.M|M|repakxtra|0||".into()], "G1", false).unwrap().unwrap().commit().unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("skins.txt.repakxtra-replaced")).unwrap(), format!("{edit}\r\n"));
    }

    #[test]
    fn a_list_edited_after_a_close_during_the_copy_stops_the_run_and_keeps_the_edit() {
        let (d, dir) = galacta_dir();
        close_during_copy(d.path(), &dir);
        std::fs::write(dir.join("skins.txt"), "1|2|/Game/C.C|C|y|0|/Game/L.L|\r\n").unwrap();
        let before = snapshot(&dir);
        let e = stage_manifest(d.path(), &["1|2|/Game/N.N|N|repakxtra|0||".into()], "G2", false).err().expect("the run stops");
        assert_stop(&e, &dir, &["skins.galacta.repakxtra-new", "skins.galacta.repakxtra-old", "skins.txt.repakxtra-new", "skins.txt.repakxtra-old"]);
        assert_eq!(snapshot(&dir), before, "nothing changed");
    }

    #[test]
    fn a_leftover_of_another_kind_beside_the_copies_stops_the_run() {
        let (d, dir) = galacta_dir();
        close_during_copy(d.path(), &dir);
        std::fs::write(dir.join("skins.txt.repakxtra-restore-tmp"), "1|2|/Game/C.C|C|y|0\r\n").unwrap(); // not a copy from before the first rename
        let before = snapshot(&dir);
        let e = stage_manifest(d.path(), &["1|2|/Game/N.N|N|repakxtra|0||".into()], "G2", false).err().expect("the run stops");
        assert!(e.contains("skins.txt.repakxtra-restore-tmp"), "{e}");
        assert_eq!(snapshot(&dir), before, "nothing changed");
    }

    #[cfg(windows)]
    #[test]
    fn a_copy_that_cannot_be_deleted_stops_the_run_and_leaves_the_lists_alone() {
        use std::os::windows::fs::OpenOptionsExt;
        let (d, dir) = galacta_dir();
        close_during_copy(d.path(), &dir);
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(dir.join("skins.galacta.repakxtra-new")).unwrap();
        let e = stage_manifest(d.path(), &["1|2|/Game/N.N|N|repakxtra|0||".into()], "G2", false).err().expect("the run stops");
        drop(held);
        assert!(e.contains(&dir.join("skins.galacta.repakxtra-new").display().to_string()) && e.contains("run the conversion again") && !e.contains(';'), "{e}");
        for list in LISTS { assert_eq!(std::fs::read_to_string(dir.join(list)).unwrap(), "1|2|/Game/C.C|C|y|0\r\n", "{list}") }
        // once nothing holds it, the next run cleans up and converts
        stage_manifest(d.path(), &["1|2|/Game/N.N|N|repakxtra|0||".into()], "G2", false).unwrap().unwrap().commit().unwrap();
    }

    const LEFT_BY_INTERRUPT: [&str; 3] =["skins.galacta.repakxtra-old", "skins.txt.repakxtra-new", "skins.txt.repakxtra-old"];

    #[test]
    fn a_run_interrupted_between_the_renames_stops_the_next_and_changes_nothing() {
        let (d, dir) = galacta_dir();
        interrupt(d.path(), &dir);
        let before = snapshot(&dir);
        let e = stage_manifest(d.path(), &["1|2|/Game/N.N|N|repakxtra|0||".into()], "G2", false).err().expect("the run stops");
        assert_stop(&e, &dir, &LEFT_BY_INTERRUPT);
        assert_eq!(snapshot(&dir), before, "nothing changed");
    }

    #[test]
    fn skins_txt_edited_after_an_interrupted_run_stops_the_next_and_keeps_the_edit() {
        let (d, dir) = galacta_dir();
        interrupt(d.path(), &dir);
        std::fs::write(dir.join("skins.txt"), "1|2|/Game/C.C|C|y|0|/Game/L.L|\r\n").unwrap();
        let before = snapshot(&dir);
        let e = stage_manifest(d.path(), &["1|2|/Game/N.N|N|repakxtra|0||".into()], "G2", false).err().expect("the run stops");
        assert_stop(&e, &dir, &LEFT_BY_INTERRUPT);
        assert_eq!(snapshot(&dir), before, "nothing changed");
        assert_eq!(std::fs::read_to_string(dir.join("skins.txt")).unwrap(), "1|2|/Game/C.C|C|y|0|/Game/L.L|\r\n");
    }

    #[test]
    fn skins_galacta_edited_after_an_interrupted_run_stops_the_next_and_keeps_the_edit() {
        let (d, dir) = galacta_dir();
        interrupt(d.path(), &dir);
        std::fs::write(dir.join("skins.galacta"), "1|2|/Game/C.C|C|y|0||/Game/P.P\r\n1|2|/Game/M.M|M|repakxtra|0||\r\n").unwrap();
        let before = snapshot(&dir);
        let e = stage_manifest(d.path(), &["1|2|/Game/N.N|N|repakxtra|0||".into()], "G2", false).err().expect("the run stops");
        assert_stop(&e, &dir, &LEFT_BY_INTERRUPT);
        assert_eq!(snapshot(&dir), before, "nothing changed");
    }

    #[test]
    fn a_normal_run_publishes_both_lists_and_leaves_no_side_files() {
        let (d, dir) = galacta_dir();
        for list in LISTS { std::fs::write(dir.join(list), "1|2|/Game/C.C|C|y|0\r\n").unwrap() }
        stage_manifest(d.path(), &["1|2|/Game/M.M|M|repakxtra|0||".into()], "G1", false).unwrap().unwrap().commit().unwrap();
        let want = b"1|2|/Game/C.C|C|y|0\r\n1|2|/Game/M.M|M|repakxtra|0||\r\n".to_vec();
        let old = b"1|2|/Game/C.C|C|y|0\r\n".to_vec();
        assert_eq!(snapshot(&dir), vec![("skins.galacta".into(), want.clone()), ("skins.galacta.bak".into(), old.clone()),
            ("skins.txt".into(), want), ("skins.txt.bak".into(), old)]);
    }

    #[cfg(windows)]
    #[test]
    fn a_failed_roll_back_with_one_held_file_stops_the_rerun_and_changes_nothing() {
        use std::os::windows::fs::OpenOptionsExt;
        let (d, dir) = galacta_dir();
        for list in LISTS { std::fs::write(dir.join(list), "old\r\n").unwrap() }
        let staged = stage_manifest(d.path(), &["1|2|/Game/M.M|M|repakxtra|0||".into()], "G1", false).unwrap().unwrap();
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(dir.join("skins.txt.repakxtra-new")).unwrap();
        assert!(staged.commit().is_err()); // the second rename fails, skins.galacta goes back, the staged list stays
        drop(held);
        for list in LISTS { assert_eq!(std::fs::read_to_string(dir.join(list)).unwrap(), "old\r\n", "{list} put back") }
        let before = snapshot(&dir);
        let e = stage_manifest(d.path(), &["1|2|/Game/N.N|N|repakxtra|0||".into()], "G2", false).err().expect("the run stops");
        assert_stop(&e, &dir, &["skins.txt.repakxtra-new"]);
        assert_eq!(snapshot(&dir), before, "no publish finished");
    }

    #[cfg(windows)]
    #[test]
    fn an_owed_restore_that_cannot_be_renamed_asks_to_close_the_holder_and_run_again() {
        use std::os::windows::fs::OpenOptionsExt;
        let (d, dir) = galacta_dir();
        std::fs::write(dir.join("skins.galacta"), "failed\r\n").unwrap();
        std::fs::write(dir.join("skins.txt"), "old\r\n").unwrap();
        std::fs::write(dir.join("skins.galacta.repakxtra-restore"), "old\r\n").unwrap();
        std::fs::write(dir.join("skins.galacta.repakxtra-published"), "failed\r\n").unwrap();
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(dir.join("skins.galacta.repakxtra-restore")).unwrap();
        let e = stage_manifest(d.path(), &["1|2|/Game/N.N|N|repakxtra|0||".into()], "G2", false).err().expect("the run stops");
        drop(held);
        assert!(e.contains("run the conversion again") && !e.contains("delete"), "a restore is still owed: {e}");
        // once nothing holds it, the next run puts the list back
        stage_manifest(d.path(), &["1|2|/Game/N.N|N|repakxtra|0||".into()], "G2", false).unwrap().unwrap().commit().unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("skins.galacta")).unwrap(), "old\r\n1|2|/Game/N.N|N|repakxtra|0||\r\n");
    }

    #[test]
    fn a_leftover_staged_list_stops_the_run_and_changes_nothing() {
        let (d, dir) = galacta_dir();
        for list in LISTS { std::fs::write(dir.join(list), "1|2|/Game/C.C|C|y|0\r\n").unwrap() }
        std::fs::write(dir.join("skins.txt.repakxtra-new"), "1|2|/Game/Z.Z|Z|y|0\r\n").unwrap();
        let before = snapshot(&dir);
        let e = stage_manifest(d.path(), &["1|2|/Game/M.M|M|repakxtra|0||".into()], "G1", false).err().expect("the run stops");
        assert_stop(&e, &dir, &["skins.txt.repakxtra-new"]);
        assert_eq!(snapshot(&dir), before, "nothing changed");
    }

    #[cfg(windows)]
    #[test]
    fn a_staged_list_left_by_a_failed_check_has_no_say_in_the_next_run() {
        use std::os::windows::fs::OpenOptionsExt;
        let (d, dir) = galacta_dir();
        std::fs::write(dir.join("skins.galacta"), "1|2|/Game/C.C|C new|y|0\r\n").unwrap();
        std::fs::write(dir.join("skins.txt"), "1|2|/Game/C.C|C old|y|0\r\n").unwrap();
        let staged = stage_manifest(d.path(), &["1|2|/Game/M.M|M|repakxtra|0||".into()], "G1", false).unwrap().unwrap();
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(dir.join("skins.txt.repakxtra-new")).unwrap();
        std::fs::write(dir.join("skins.galacta"), "1|2|/Game/C.C|C newer|y|0\r\n").unwrap(); // edited before the commit
        assert!(staged.commit().is_err());
        drop(held);
        let e = stage_manifest(d.path(), &["1|2|/Game/N.N|N|repakxtra|0||".into()], "G2", false).err().expect("the run stops");
        assert!(e.contains("skins.txt.repakxtra-new"), "{e}");
        assert_eq!(std::fs::read_to_string(dir.join("skins.galacta")).unwrap(), "1|2|/Game/C.C|C newer|y|0\r\n");
        assert_eq!(std::fs::read_to_string(dir.join("skins.txt")).unwrap(), "1|2|/Game/C.C|C old|y|0\r\n");
    }

    #[cfg(windows)]
    #[test]
    fn a_failed_roll_back_never_passes_for_an_interrupted_publish() {
        use std::os::windows::fs::OpenOptionsExt;
        let (d, dir) = galacta_dir();
        for list in LISTS { std::fs::write(dir.join(list), "old\r\n").unwrap() }
        let staged = stage_manifest(d.path(), &["1|2|/Game/M.M|M|repakxtra|0||".into()], "G1", false).unwrap().unwrap();
        // the second rename fails and the first list cannot be put back, so the staged list and both old copies outlive the run
        let published = dir.join("skins.galacta.repakxtra-published");
        std::fs::write(&published, "").unwrap();
        let open = |p: PathBuf, share: u32| std::fs::OpenOptions::new().read(true).share_mode(share).open(p).unwrap();
        let held = [open(dir.join("skins.txt.repakxtra-new"), 1), open(dir.join("skins.galacta.repakxtra-old"), 1),
            open(dir.join("skins.txt.repakxtra-old"), 1), open(published.clone(), 0)];
        assert!(staged.commit().is_err());
        drop(held);
        std::fs::remove_file(&published).unwrap(); // as if its creation had been refused
        let before = snapshot(&dir);
        let e = stage_manifest(d.path(), &["1|2|/Game/N.N|N|repakxtra|0||".into()], "G2", false).err().expect("the run stops");
        assert_stop(&e, &dir, &LEFT_BY_INTERRUPT);
        assert_eq!(snapshot(&dir), before, "no publish finished");
        assert_eq!(std::fs::read_to_string(dir.join("skins.galacta.repakxtra-old")).unwrap(), "old\r\n", "the only good copy stays");
        assert_eq!(std::fs::read_to_string(dir.join("skins.galacta.bak")).unwrap(), "old\r\n");
    }

    #[test]
    fn an_orphan_published_file_is_named() {
        let (d, dir) = galacta_dir();
        for list in LISTS { std::fs::write(dir.join(list), "old\r\n").unwrap() }
        std::fs::write(dir.join("skins.galacta.repakxtra-published"), "failed\r\n").unwrap(); // its restore file was never written
        let e = stage_manifest(d.path(), &["1|2|/Game/M.M|M|repakxtra|0||".into()], "G1", false).err().expect("the run stops");
        assert_stop(&e, &dir, &["skins.galacta.repakxtra-published"]);
    }

    #[test]
    fn a_skin_list_with_a_bom_is_read_past_it() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("Marvel/ProjectGalacta");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("skins.txt"), "\u{feff}1|2|/Game/T.T|T|y|0\r\n").unwrap();
        std::fs::write(dir.join("skins.galacta"), "1|2|/Game/G.G|G|y|0\r\n").unwrap();
        stage_manifest(d.path(), &["1|2|/Game/M.M|M|repakxtra|0||".into()], "G1", false).unwrap().unwrap().commit().unwrap();
        let want = "1|2|/Game/G.G|G|y|0\r\n1|2|/Game/T.T|T|y|0\r\n1|2|/Game/M.M|M|repakxtra|0||\r\n";
        for list in LISTS { assert_eq!(std::fs::read_to_string(dir.join(list)).unwrap(), want, "{list}: no BOM, the game's list had none") }
        // the list the game reads had one: it keeps exactly one, and a BOM-led line still matches its mesh
        std::fs::write(dir.join("skins.galacta"), "\u{feff}1|2|/Game/G.G|G|y|0\r\n").unwrap();
        std::fs::write(dir.join("skins.txt"), "\u{feff}1|2|/Game/G.G|Old G|y|0\r\n").unwrap();
        stage_manifest(d.path(), &["1|2|/Game/M.M|M|repakxtra|0||".into()], "G1", false).unwrap().unwrap().commit().unwrap();
        let want = "\u{feff}1|2|/Game/G.G|G|y|0\r\n1|2|/Game/M.M|M|repakxtra|0||\r\n";
        for list in LISTS { assert_eq!(std::fs::read_to_string(dir.join(list)).unwrap(), want, "{list}") }
    }

    #[test]
    fn a_skin_list_changed_after_staging_is_left_as_it_is() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("Marvel/ProjectGalacta");
        std::fs::create_dir_all(&dir).unwrap();
        for list in LISTS { std::fs::write(dir.join(list), "1|2|/Game/C.C|C|y|0\r\n").unwrap() }
        let staged = stage_manifest(d.path(), &["1|2|/Game/M.M|M|repakxtra|0||".into()], "G1", false).unwrap().unwrap();
        let rescan = "1|2|/Game/C.C|C|y|0\r\n1|2|/Game/R.R|R|y|0\r\n"; // the Companion App rescans during the install
        std::fs::write(dir.join("skins.txt"), rescan).unwrap();
        assert!(staged.commit().unwrap_err().contains("changed"));
        assert_eq!(std::fs::read_to_string(dir.join("skins.galacta")).unwrap(), "1|2|/Game/C.C|C|y|0\r\n");
        assert_eq!(std::fs::read_to_string(dir.join("skins.txt")).unwrap(), rescan);
        for list in LISTS { assert!(!dir.join(format!("{list}.repakxtra-new")).exists() && !dir.join(format!("{list}.repakxtra-old")).exists()) }
        // a list made by someone else after staging counts as a change too
        let fresh = tempfile::tempdir().unwrap();
        let staged = stage_manifest(fresh.path(), &["1|2|/Game/M.M|M|repakxtra|0||".into()], "G1", false).unwrap().unwrap();
        std::fs::write(fresh.path().join("Marvel/ProjectGalacta/skins.galacta"), "1|2|/Game/R.R|R|y|0\r\n").unwrap();
        assert!(staged.commit().is_err());
        assert!(!fresh.path().join("Marvel/ProjectGalacta/skins.txt").exists());
    }

    fn galacta_dir() -> (tempfile::TempDir, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("Marvel").join("ProjectGalacta"); // joined as stage_manifest joins it, for the paths in messages
        std::fs::create_dir_all(&dir).unwrap();
        (d, dir)
    }

    #[test]
    fn a_kept_old_copy_without_its_staged_list_stops_the_next_run() {
        // a failed run published skins.galacta, could not put it back, and could not write its restore record either
        let (d, dir) = galacta_dir();
        std::fs::write(dir.join("skins.galacta"), "old\r\n1|2|/Game/F.F|F|repakxtra|0||\r\n").unwrap();
        std::fs::write(dir.join("skins.txt"), "old\r\n").unwrap();
        std::fs::write(dir.join("skins.galacta.bak"), "old\r\n").unwrap();
        std::fs::write(dir.join("skins.galacta.repakxtra-old"), "old\r\n").unwrap();
        let e = stage_manifest(d.path(), &["1|2|/Game/N.N|N|repakxtra|0||".into()], "G2", false).err().expect("the run stops");
        assert_stop(&e, &dir, &["skins.galacta.repakxtra-old"]);
        assert_eq!(std::fs::read_to_string(dir.join("skins.galacta.repakxtra-old")).unwrap(), "old\r\n", "the only good copy stays");
        assert_eq!(std::fs::read_to_string(dir.join("skins.galacta.bak")).unwrap(), "old\r\n");
    }

    #[test]
    fn an_owed_restore_waits_when_the_list_changed_since() {
        let (d, dir) = galacta_dir();
        std::fs::write(dir.join("skins.galacta"), "companion\r\n").unwrap(); // rewritten after the failed run
        std::fs::write(dir.join("skins.txt"), "old\r\n").unwrap();
        std::fs::write(dir.join("skins.galacta.repakxtra-restore"), "old\r\n").unwrap();
        std::fs::write(dir.join("skins.galacta.repakxtra-published"), "failed\r\n").unwrap();
        let e = stage_manifest(d.path(), &["1|2|/Game/N.N|N|repakxtra|0||".into()], "G2", false).err().expect("the run stops");
        assert!(e.contains("skins.galacta.repakxtra-restore") && e.contains("skins.galacta.repakxtra-published"), "{e}");
        assert!(e.contains("untouched") && e.contains("as they are now") && !e.contains(';'), "{e}");
        assert_eq!(std::fs::read_to_string(dir.join("skins.galacta")).unwrap(), "companion\r\n", "the newer list stays");
        assert!(dir.join("skins.galacta.repakxtra-restore").exists() && dir.join("skins.galacta.repakxtra-published").exists());
    }

    #[test]
    fn a_roll_back_leaves_a_list_someone_else_changed_after_the_first_rename() {
        let (d, dir) = galacta_dir();
        for list in LISTS { std::fs::write(dir.join(list), "old\r\n").unwrap() }
        let staged = stage_manifest(d.path(), &["1|2|/Game/M.M|M|repakxtra|0||".into()], "G1", false).unwrap().unwrap();
        std::fs::rename(dir.join("skins.galacta.repakxtra-new"), dir.join("skins.galacta")).unwrap(); // the first rename
        std::fs::write(dir.join("skins.galacta"), "old\r\noutside\r\n").unwrap(); // then an outside writer adds a row
        let e = staged.roll_back(1, CHANGED.into());
        assert!(e.contains("skins.galacta.repakxtra-restore"), "{e}");
        assert_eq!(std::fs::read_to_string(dir.join("skins.galacta")).unwrap(), "old\r\noutside\r\n", "the outside row stays");
        assert_eq!(std::fs::read_to_string(dir.join("skins.galacta.repakxtra-restore")).unwrap(), "old\r\n");
    }

    #[cfg(windows)]
    #[test]
    fn a_list_changed_during_the_install_never_causes_a_rename() {
        use std::os::windows::fs::OpenOptionsExt;
        let (d, dir) = galacta_dir();
        for list in LISTS { std::fs::write(dir.join(list), "old\r\n").unwrap() }
        let staged = stage_manifest(d.path(), &["1|2|/Game/M.M|M|repakxtra|0||".into()], "G1", false).unwrap().unwrap();
        std::fs::write(dir.join("skins.txt"), "old\r\nrescan\r\n").unwrap();
        // were skins.galacta renamed first, this lock would stop it from being put back
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(dir.join("skins.galacta.repakxtra-old")).unwrap();
        let e = staged.commit().unwrap_err();
        drop(held);
        assert!(e.contains("changed"), "{e}");
        assert_eq!(std::fs::read_to_string(dir.join("skins.galacta")).unwrap(), "old\r\n", "skins.galacta was never replaced");
        assert!(!dir.join("skins.galacta.repakxtra-restore").exists());
    }

    #[cfg(windows)]
    #[test]
    fn a_staged_list_that_outlives_a_failed_roll_back_never_overwrites_the_only_old_copy() {
        use std::os::windows::fs::OpenOptionsExt;
        let (d, dir) = galacta_dir();
        for list in LISTS { std::fs::write(dir.join(list), "old\r\n").unwrap() }
        let staged = stage_manifest(d.path(), &["1|2|/Game/M.M|M|repakxtra|0||".into()], "G1", false).unwrap().unwrap();
        // read sharing only: the second rename fails and the staged file cannot be removed, the old copy cannot be renamed back
        let open = |p: PathBuf| std::fs::OpenOptions::new().read(true).share_mode(1).open(p).unwrap();
        let held = [open(dir.join("skins.txt.repakxtra-new")), open(dir.join("skins.galacta.repakxtra-old"))];
        std::fs::create_dir(dir.join("skins.galacta.repakxtra-restore-tmp")).unwrap(); // and the restore record cannot be written
        let e = staged.commit().unwrap_err();
        drop(held);
        assert!(e.contains("skins.galacta.repakxtra-old"), "{e}");
        assert!(dir.join("skins.txt.repakxtra-new").exists(), "the staged list outlived the run");
        let e = stage_manifest(d.path(), &["1|2|/Game/N.N|N|repakxtra|0||".into()], "G2", false).err().expect("the next run stops");
        assert!(e.contains("skins.galacta.repakxtra-old"), "{e}");
        assert_eq!(std::fs::read_to_string(dir.join("skins.galacta.repakxtra-old")).unwrap(), "old\r\n", "the only good copy stays");
        assert_eq!(std::fs::read_to_string(dir.join("skins.galacta.bak")).unwrap(), "old\r\n");
    }

    #[test]
    fn a_stale_restore_tmp_file_is_overwritten_by_the_next_restore_record() {
        let (_d, dir) = galacta_dir();
        let file = dir.join("skins.galacta");
        std::fs::write(side(&file, "repakxtra-restore-tmp"), "half written\r\n").unwrap(); // a run that closed mid-record
        let restore = owe_restore(&file, "failed\r\n", "old\r\n").unwrap();
        assert_eq!(std::fs::read_to_string(&restore).unwrap(), "old\r\n");
        assert!(!side(&file, "repakxtra-restore-tmp").exists());
        // a folder in its place makes the record fail, so roll_back keeps the old copy instead (covered by the test above)
        std::fs::create_dir(side(&file, "repakxtra-restore-tmp")).unwrap();
        assert!(owe_restore(&file, "failed\r\n", "old\r\n").is_err());
    }

    #[test]
    fn a_read_only_skin_list_leaves_a_backup_the_next_run_can_replace() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("Marvel/ProjectGalacta");
        std::fs::create_dir_all(&dir).unwrap();
        let read_only = |p: &Path, on: bool| { let mut m = std::fs::metadata(p).unwrap().permissions(); m.set_readonly(on); std::fs::set_permissions(p, m).unwrap() };
        std::fs::write(dir.join("skins.txt"), "1|2|/Game/C.C|C|y|0\r\n").unwrap();
        read_only(&dir.join("skins.txt"), true);
        stage_manifest(d.path(), &["1|2|/Game/M.M|M|repakxtra|0||".into()], "G1", false).unwrap().unwrap().discard(&[]);
        assert!(!std::fs::metadata(dir.join("skins.txt.bak")).unwrap().permissions().readonly(), "the backup does not copy the attribute");
        // a read-only backup left by an older build is cleared and replaced
        read_only(&dir.join("skins.txt.bak"), true);
        stage_manifest(d.path(), &["1|2|/Game/M.M|M|repakxtra|0||".into()], "G1", false).unwrap().unwrap().discard(&[]);
        assert_eq!(std::fs::read_to_string(dir.join("skins.txt.bak")).unwrap(), "1|2|/Game/C.C|C|y|0\r\n");
        read_only(&dir.join("skins.txt"), false);
    }

    #[test]
    fn either_skin_list_unreadable_stops_the_run_and_a_failed_rename_puts_both_back() {
        let line = || vec!["1|2|/Game/M.M|M|repakxtra|0||".to_string()];
        for bad in ["skins.galacta", "skins.txt"] {
            let d = tempfile::tempdir().unwrap();
            let dir = d.path().join("Marvel/ProjectGalacta");
            std::fs::create_dir_all(dir.join(bad)).unwrap(); // a folder where the list should be cannot be read
            let other = if bad == "skins.txt" { "skins.galacta" } else { "skins.txt" };
            std::fs::write(dir.join(other), "old\r\n").unwrap();
            assert!(stage_manifest(d.path(), &line(), "G1", false).is_err(), "{bad} unreadable");
            assert_eq!(std::fs::read_to_string(dir.join(other)).unwrap(), "old\r\n");
        }
        // staged from two agreeing lists, then the second rename fails: the first list goes back to its old text
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("Marvel/ProjectGalacta");
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["skins.galacta", "skins.txt"] { std::fs::write(dir.join(f), "old\r\n").unwrap(); }
        let staged = stage_manifest(d.path(), &line(), "G1", false).unwrap().unwrap();
        std::fs::remove_file(dir.join("skins.txt.repakxtra-new")).unwrap(); // the second rename now fails
        assert!(staged.commit().is_err());
        assert_eq!(std::fs::read_to_string(dir.join("skins.galacta")).unwrap(), "old\r\n", "the first list was put back");
        assert_eq!(std::fs::read_to_string(dir.join("skins.txt")).unwrap(), "old\r\n");
        for list in LISTS { assert!(!dir.join(format!("{list}.repakxtra-new")).exists() && !dir.join(format!("{list}.repakxtra-old")).exists(), "nothing staged is left") }
        // putting the first list back fails too: its old text is kept and the message says where
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let staged = stage_manifest(d.path(), &line(), "G1", false).unwrap().unwrap();
            std::fs::remove_file(dir.join("skins.txt.repakxtra-new")).unwrap();
            let copy = dir.join("skins.galacta.repakxtra-old");
            let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(&copy).unwrap(); // read sharing only: it cannot be renamed
            let e = staged.commit().unwrap_err();
            drop(held);
            let restore = dir.join("skins.galacta.repakxtra-restore");
            assert!(e.contains("could not be put back") && e.contains("skins.galacta.repakxtra-restore"), "{e}");
            assert_eq!(std::fs::read_to_string(&restore).unwrap(), "old\r\n", "the old text has a name later runs never overwrite");
            // the next conversion, for another copy, puts that list back first: the failed rebuild's line is gone
            stage_manifest(d.path(), &["1|2|/Game/N.N|N|repakxtra|0||".into()], "G2", false).unwrap().unwrap().commit().unwrap();
            for list in LISTS { assert_eq!(std::fs::read_to_string(dir.join(list)).unwrap(), "old\r\n1|2|/Game/N.N|N|repakxtra|0||\r\n", "{list}") }
            assert!(!restore.exists());
        }
        // a list made new by the failed run goes again
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("Marvel/ProjectGalacta");
        std::fs::create_dir_all(&dir).unwrap();
        let staged = stage_manifest(d.path(), &line(), "G1", false).unwrap().unwrap();
        std::fs::remove_file(dir.join("skins.txt.repakxtra-new")).unwrap();
        assert!(staged.commit().is_err());
        assert!(!dir.join("skins.galacta").exists(), "a list that was not there before is removed");
    }

    #[test]
    fn install_is_on_or_off_never_both() {
        let d = tempfile::tempdir().unwrap();
        let base = d.path().join("built");
        for x in ["pak", "utoc", "ucas"] { std::fs::write(format!("{}.{x}", base.display()), x).unwrap(); }
        let mods = d.path().join("mods");
        std::fs::create_dir(&mods).unwrap();
        // fresh installs only: replacing one sends the old copy to the real Recently deleted (replace_all_retiring)
        let (pak, undo) = install(&base, &mods, "S", false).unwrap();
        assert_eq!(pak, mods.join("S.bak_repak"));
        assert_eq!(std::fs::read(mods.join("S.ucas")).unwrap(), b"ucas");
        undo.run().unwrap();
        assert_eq!(std::fs::read_dir(&mods).unwrap().count(), 0, "undone: nothing left, no staging folder either");
        let (pak, _) = install(&base, &mods, "T", true).unwrap();
        assert_eq!(pak, mods.join("T.pak"));
        assert!(!mods.join("T.bak_repak").exists());
    }

    #[cfg(windows)]
    #[test]
    fn a_failed_undo_never_leaves_one_copys_table_beside_anothers_data() {
        use std::os::windows::fs::OpenOptionsExt;
        const KINDS: [&str; 3] = ["pak", "utoc", "ucas"];
        for held in [None, Some("ucas"), Some("utoc"), Some("pak")] {
            let d = tempfile::tempdir().unwrap();
            let (base, mods) = (d.path().join("built"), d.path().join("mods"));
            std::fs::create_dir(&mods).unwrap();
            let build = |text: &str| for x in KINDS { std::fs::write(format!("{}.{x}", base.display()), text).unwrap() };
            let there = || KINDS.map(|x| std::fs::read_to_string(mods.join(format!("S.{x}"))).unwrap_or_default());
            build("old");
            install(&base, &mods, "S", true).unwrap();
            build("new");
            let (_, undo) = install(&base, &mods, "S", true).unwrap();
            assert_eq!(there(), ["new"; 3]);
            let old = undo.trash.clone().unwrap();
            // read sharing only: another program that has it open keeps it from being deleted or renamed
            let open = held.map(|x| std::fs::OpenOptions::new().read(true).share_mode(1).open(mods.join(format!("S.{x}"))).unwrap());
            let said = undo.run();
            drop(open);
            assert_eq!(said.is_err_and(|e| e.contains("stays in the mods folder") && e.contains("Recently deleted")), held.is_some());
            assert_eq!(there(), [if held.is_some() { "new" } else { "old" }; 3], "{held:?}");
            assert_eq!(old.exists(), held.is_some(), "the copy of before stays in Recently deleted until it is back: {held:?}");
            assert!(std::fs::read_dir(&mods).unwrap().count() == 3, "no work folder is left: {held:?}");
        }
    }

    #[test]
    fn a_loaded_copy_is_never_replaced() {
        use crate::xtra_lock::test::*;
        let f = Fake::new(&["S.pak", "S.utoc", "S.ucas"]);
        let base = f.dir.path().join("built");
        for x in ["pak", "utoc", "ucas"] { std::fs::write(format!("{}.{x}", base.display()), "new").unwrap(); }
        let before = f.tree();
        f.loaded(&["S"]);
        f.run(|| assert!(install(&base, &f.mods, "S", true).is_err()));
        assert_eq!(f.tree(), before, "and no staging folder is left");
        f.run(|| assert!(install(&base, &f.mods, "T", true).is_ok(), "a new copy under a free name"));
    }

    #[test]
    fn copy_owner_survives_priority_rename_without_aliasing_other_sources() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("Skin_1_P.utoc");
        let b = dir.path().join("Skin_2_P.utoc");
        std::fs::write(&a, b"same contents").unwrap();
        std::fs::write(&b, b"same contents").unwrap();
        let owner = owner_id(&a).unwrap();
        let other = owner_id(&b).unwrap();
        assert_ne!(owner, other);
        assert_ne!(copy_stem(&a, &owner).unwrap(), copy_stem(&b, &other).unwrap());
        let moved = dir.path().join("!Skin_3_P.utoc");
        std::fs::rename(&a, &moved).unwrap();
        assert_eq!(owner_id(&moved).unwrap(), owner);
    }

    #[test]
    fn reprioritized_and_legacy_copies_are_never_confused() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("Skin_1_P.pak");
        let legacy = dir.path().join("Skin (Galacta)_9999999_P.pak");
        std::fs::write(&legacy, b"historical copy").unwrap();
        let expected = "Skin (Galacta GOwner)_2_P";
        assert_eq!(copy_stem(&source, "GOwner").unwrap(), "Skin (Galacta GOwner)_9999999_P");
        assert!(legacy.exists());
        std::fs::write(dir.path().join(format!("{expected}.bak_repak")), b"current copy").unwrap();
        assert_eq!(copy_stem(&source, "GOwner").unwrap(), expected);
        std::fs::write(dir.path().join("Skin (Galacta GOwner)_3_P.pak"), b"duplicate").unwrap();
        assert!(copy_stem(&source, "GOwner").is_err());
    }

    #[test]
    fn a_users_own_galacta_named_mod_is_not_a_copy() {
        assert!(!is_galacta_copy(Path::new("Skin (Galacta Gold)_9999999_P.utoc")));
        assert!(is_galacta_copy(Path::new(&format!("Skin (Galacta G{})_9999999_P.utoc", "0a".repeat(16)))));
        assert!(is_galacta_copy(Path::new("Skin (Galacta Gx00000000000000ff)_9999999_P.utoc")));
        assert!(is_galacta_copy(Path::new("Skin (Galacta)_9999999_P.utoc")));
        // and it never stops its namesake from being converted
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("Skin_9999999_P.utoc");
        std::fs::write(&src, b"src").unwrap();
        std::fs::write(dir.path().join("Skin (Galacta Gold)_9999999_P.pak"), b"a user's mod").unwrap();
        check_orphan_copy(&src, &owner_id(&src).unwrap()).unwrap();
        // two sources with that name: the first one's copy is proved by the first one, so the second converts too
        let gold = dir.path().join("Skin (Galacta Gold)_9_P.utoc");
        let gold2 = dir.path().join("Skin (Galacta Gold)_99_P.utoc");
        std::fs::write(&gold, b"one").unwrap();
        std::fs::write(&gold2, b"two").unwrap();
        let first = owner_id(&gold).unwrap();
        std::fs::write(dir.path().join(format!("{}.pak", copy_stem(&gold, &first).unwrap())), b"copy").unwrap();
        check_orphan_copy(&gold2, &owner_id(&gold2).unwrap()).unwrap();
    }

    #[test]
    fn an_off_copy_is_put_back_in_the_skin_list_only_while_listed() {
        let content = tempfile::tempdir().unwrap();
        let list = content.path().join("Marvel").join("ProjectGalacta");
        let line = || vec!["1026|1026001|/Game/ProjectGalacta/GAbc/Mesh|x|repakxtra|0".to_string()];
        assert!(stage_manifest(content.path(), &line(), "GAbc", true).unwrap().is_none(), "no list yet");
        std::fs::create_dir_all(&list).unwrap();
        std::fs::write(list.join("skins.txt"), "1026|1026001|/Game/ProjectGalacta/GABC/Old|x|y|0\r\n").unwrap();
        assert!(stage_manifest(content.path(), &line(), "GOther", true).unwrap().is_none(), "dropped by a rescan");
        stage_manifest(content.path(), &line(), "GAbc", true).unwrap().unwrap().commit().unwrap();
        let text = std::fs::read_to_string(list.join("skins.txt")).unwrap();
        assert!(text.contains("/GAbc/Mesh") && !text.contains("/GABC/Old"), "still listed: its lines are replaced");
    }

    #[test]
    fn an_unclaimed_copy_prevents_automatic_duplicate_after_source_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let v1 = dir.path().join("Skin_1_P.utoc");
        let v2 = dir.path().join("Skin_2_P.utoc");
        std::fs::write(&v1, b"old").unwrap();
        std::fs::write(&v2, b"new").unwrap();
        let old_owner = owner_id(&v1).unwrap();
        let new_owner = owner_id(&v2).unwrap();
        let copy = dir.path().join(format!("{}.pak", copy_stem(&v1, &old_owner).unwrap()));
        std::fs::write(copy, b"installed").unwrap();
        check_orphan_copy(&v2, &new_owner).unwrap();
        std::fs::remove_file(v1).unwrap();
        assert!(check_orphan_copy(&v2, &new_owner).is_err());
    }

    #[test]
    fn a_copy_from_before_owner_ids_is_never_doubled() {
        // 0.45.0 named copies "<mod> (Galacta)": nothing proves whose it is, so converting again stops instead of adding a second
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("!Skin_9999999_P.utoc");
        std::fs::write(&src, b"src").unwrap();
        let owner = owner_id(&src).unwrap();
        check_orphan_copy(&src, &owner).unwrap();
        std::fs::write(dir.path().join("Skin (Galacta)_9999999_P.pak"), b"legacy").unwrap();
        assert!(check_orphan_copy(&src, &owner).unwrap_err().contains("earlier Galacta copy"));
        // that build left a lowercase priority in the name
        std::fs::remove_file(dir.path().join("Skin (Galacta)_9999999_P.pak")).unwrap();
        std::fs::write(dir.path().join("Skin_9999999_p (Galacta)_9999999_P.bak_repak"), b"legacy").unwrap();
        assert!(check_orphan_copy(&src, &owner).unwrap_err().contains("earlier Galacta copy"));
    }

    #[test]
    fn partial_iostore_output_is_rejected_even_on_success() {
        let files = ["Marvel/Content/Mesh.uasset".to_string(), "Marvel/Content/Card.ubulk".to_string()];
        let partial = json!({"file_paths":[files[0]], "errors":["failed Card.uasset"]});
        assert!(verify_pack(&partial, files.clone()).is_err());
        let missing = json!({"file_paths":[files[0]], "errors":null});
        assert!(verify_pack(&missing, files.clone()).is_err());
        let complete = json!({"file_paths":files, "errors":null});
        verify_pack(&complete, files).unwrap();
    }

    #[test]
    fn generated_card_uses_ui_texture_candidates_and_renames_the_actual_package() {
        assert!(!game_card_path("/Game/UI/Materials/MI_1026001_SkinCard.uasset", "1026", "1026001"));
        assert!(game_card_path("/Game/UI/Textures/T_1026001_SkinCard.uasset", "1026", "1026001"));
        let mut asset = json!({"FolderName":"/Game/UI/T_Card","NameMap":[],
            "Exports":[{"ObjectName":"T_Card","OuterIndex":0,"ClassIndex":-1}],
            "Imports":[{"ObjectName":"Texture2D"}]});
        assert!(exports_class(&asset, "Texture2D"));
        assert!(!exports_class(&asset, "SkeletalMesh"));
        rename_generated_card(&mut asset, "/Game/New/T_New").unwrap();
        assert_eq!(asset["FolderName"], "/Game/New/T_New");
        assert_eq!(asset["Exports"][0]["ObjectName"], "T_New");
        asset["Exports"][0]["ObjectName"] = "Unrelated".into();
        assert!(rename_generated_card(&mut asset, "/Game/New/T_Other").is_err());
    }

    #[test]
    fn optional_slots_point_to_their_own_packages() {
        let mut config: Value = serde_json::from_str(TEMPLATE).unwrap();
        for (slot, path) in [("MeshToSwapLobby", "/Game/X/SK_Lobby"), ("CustomPortrait", "/Game/X/T_Card")] {
            link_slot(&mut config, slot, path);
            let prop = config["Exports"][0]["Data"].as_array().unwrap().iter().find(|p| p["Name"] == slot).unwrap();
            assert_eq!(prop["$type"], "UAssetAPI.PropertyTypes.Objects.SoftObjectPropertyData, UAssetAPI");
            assert_eq!(prop["Value"]["AssetPath"]["PackageName"], path);
            assert_eq!(prop["Value"]["AssetPath"]["AssetName"], short(path));
        }
        assert!(portrait_path("/Game/UI/SkinIcon/T_1026001", "1026", "1026001"));
        assert!(!portrait_path("/Game/UI/SkinIcon/1026/T_1026002", "1026", "1026001"));
    }

    #[test]
    fn the_config_template_points_at_the_new_mesh() {
        let mut c: Value = serde_json::from_str(TEMPLATE).unwrap();
        rename(&mut c, &HashMap::from([(TEMPLATE_DA.to_string(), "/Game/Marvel/ProjectGalacta/Meshes/1011/1011001/F/DA_F".to_string()), (TEMPLATE_SK.to_string(), "/Game/Marvel/ProjectGalacta/Meshes/1011/1011001/F/SK_1011_1011001_F".to_string())]));
        set_prop(&mut c, "TargetSkinID", 1011001.into());
        set_prop(&mut c, "Author", AUTHOR.into());
        assert_eq!(c["FolderName"], "/Game/Marvel/ProjectGalacta/Meshes/1011/1011001/F/DA_F");
        assert_eq!(c["Exports"][0]["ObjectName"], "DA_F");
        assert_eq!(imports(&c), ["/Game/Marvel/ProjectGalacta/Blueprints/GAL_ModSkinConfig", "/Game/Marvel/ProjectGalacta/Meshes/1011/1011001/F/SK_1011_1011001_F"]);
        let data = c["Exports"][0]["Data"].as_array().unwrap();
        assert!(data.iter().any(|p| p["Name"] == "TargetSkinID" && p["Value"] == 1011001));
        assert!(data.iter().any(|p| p["Name"] == "Author" && p["Value"] == AUTHOR));
    }

    fn with_test_store<R>(store: PathBuf, f: impl FnOnce() -> R) -> R {
        struct Guard(Option<PathBuf>);
        impl Drop for Guard {
            fn drop(&mut self) {
                TEST_STORE.with(|s| *s.borrow_mut() = self.0.take());
            }
        }
        let prev = TEST_STORE.with(|s| s.borrow_mut().replace(store));
        let _guard = Guard(prev);
        f()
    }

    fn with_commit_failure<R>(f: impl FnOnce() -> R) -> R {
        struct Guard(bool);
        impl Drop for Guard {
            fn drop(&mut self) {
                FAIL_COMMIT.with(|flag| flag.set(self.0));
            }
        }
        let prev = FAIL_COMMIT.with(|flag| flag.replace(true));
        let _guard = Guard(prev);
        f()
    }

    fn write_bundle(dir: &Path, stem: &str, main_ext: &str, tag: &str) -> Vec<PathBuf> {
        let files = [
            dir.join(format!("{stem}.{main_ext}")),
            dir.join(format!("{stem}.utoc")),
            dir.join(format!("{stem}.ucas")),
        ];
        for (i, path) in files.iter().enumerate() {
            std::fs::write(path, format!("{tag}-{i}")).unwrap();
        }
        files.to_vec()
    }

    #[test]
    fn a_copy_to_another_drive_and_back_keeps_the_galacta_link() {
        // Recently deleted is on another drive than most Mods folders: a rollback or a Restore copies the UTOC (new file id)
        let root = tempfile::tempdir().unwrap();
        let mods = root.path().join("mods");
        let trash = root.path().join("trash");
        std::fs::create_dir_all(&mods).unwrap();
        std::fs::create_dir_all(&trash).unwrap();
        with_test_store(root.path().join("galacta-state.json"), || {
            let files = write_bundle(&mods, "Skin_9999999_P", "bak_repak", "v1");
            let owner = owner_id(&files[1]).unwrap();
            write_bundle(&mods, &format!("Skin (Galacta {owner})_9999999_P"), "pak", "copy");
            let mut prefs = PortraitPrefs::default();
            prefs.overrides.insert(owner.clone(), false);
            xtra_galacta_portraits_set(prefs).unwrap();
            let away = trash.join("Skin_9999999_P.utoc");
            crate::xtra_trash::move_file_if(&files[1], &away, false, &|| Ok(())).unwrap();
            crate::xtra_trash::move_file_if(&away, &files[1], false, &|| Ok(())).unwrap();
            assert_eq!(owner_id(&files[1]).unwrap(), owner, "the restored source keeps its copy");
            assert_eq!(effective_portrait_mode(&owner, Some(&files[0])).unwrap(), PortraitMode::Off);
            // a later replacement detaches the copy left in Recently deleted, so restoring that one never aliases the live owner
            let live_raw = raw_owner_id(&files[1]).unwrap();
            crate::xtra_trash::move_file_if(&files[1], &away, false, &|| Ok(())).unwrap();
            let trashed_raw = raw_owner_id(&away).unwrap();
            assert_eq!(owner_id(&away).unwrap(), owner, "the copy in Recently deleted is linked until the replacement commits");
            let new_utoc = mods.join("Skin_9999999_P.utoc");
            std::fs::write(&new_utoc, b"v2").unwrap();
            let mut state = load_state(&store_path()).unwrap();
            state.transfer_owner(&live_raw, "", &raw_owner_id(&new_utoc).unwrap());
            assert!(is_detached_id(&state.resolve_owner(&trashed_raw)));
            assert_eq!(state.resolve_owner(&raw_owner_id(&new_utoc).unwrap()), owner);
        });
    }

    #[test]
    fn a_source_is_followed_across_drives_after_its_copy_was_deleted_first() {
        let root = tempfile::tempdir().unwrap();
        let mods = root.path().join("mods");
        let trash = root.path().join("trash");
        std::fs::create_dir_all(&mods).unwrap();
        std::fs::create_dir_all(&trash).unwrap();
        with_test_store(root.path().join("galacta-state.json"), || {
            let files = write_bundle(&mods, "Skin_9999999_P", "bak_repak", "v1");
            let owner = owner_id(&files[1]).unwrap();
            ensure_store(); // as after a conversion, default portrait settings
            // the copy went to Recently deleted earlier: neither folder of the source's move has it
            let away = trash.join("Skin_9999999_P.utoc");
            crate::xtra_trash::move_file_if(&files[1], &away, false, &|| Ok(())).unwrap();
            crate::xtra_trash::move_file_if(&away, &files[1], false, &|| Ok(())).unwrap();
            assert_eq!(owner_id(&files[1]).unwrap(), owner);
        });
    }

    #[test]
    fn long_names_that_differ_late_are_two_mods_in_a_batch() {
        let root = tempfile::tempdir().unwrap();
        let mods = root.path().join("mods");
        let staged = root.path().join("staged");
        std::fs::create_dir_all(&mods).unwrap();
        std::fs::create_dir_all(&staged).unwrap();
        with_test_store(root.path().join("galacta-state.json"), || {
            let long = "A".repeat(90);
            let a = write_bundle(&mods, &format!("{long}x_9999999_P"), "bak_repak", "a1");
            let owner = owner_id(&a[1]).unwrap();
            write_bundle(&mods, &copy_stem(&a[0], &owner).unwrap(), "pak", "copy");
            std::fs::write(staged.join(format!("{long}x_9999999_P.pak")), b"a2").unwrap();
            let b = write_bundle(&staged, &format!("{long}y_9999999_P"), "pak", "b");
            let to = |ext: &str| mods.join(format!("{long}y_9999999_P.{ext}"));
            let moves = vec![
                (staged.join(format!("{long}x_9999999_P.pak")), mods.join(format!("{long}x_9999999_P.pak"))),
                (b[0].clone(), to("pak")), (b[1].clone(), to("utoc")), (b[2].clone(), to("ucas")),
            ];
            let old: Vec<&PathBuf> = a.iter().collect();
            assert!(prepare_batch_replacement(&moves, &old).unwrap().transfers.is_empty());
        });
    }

    #[test]
    fn an_unrelated_mod_in_a_batch_never_takes_a_converted_ones_copy() {
        // a converted A comes back as PAK-only in one batch with an unrelated IoStore B: the batch then holds one PAK but two mods
        for (a_name, b_name, b_pak) in [("A_9999999_P", "B_9999999_P", true), ("Skin_1_P", "Skin_2_P", true),
            ("Skin_9999999_P", "skin_999_P", true), ("A_9999999_P", "B_9999999_P", false)] {
            let root = tempfile::tempdir().unwrap();
            let mods = root.path().join("mods");
            let staged = root.path().join("staged");
            std::fs::create_dir_all(&mods).unwrap();
            std::fs::create_dir_all(&staged).unwrap();
            with_test_store(root.path().join("galacta-state.json"), || {
                let a = write_bundle(&mods, a_name, "bak_repak", "a1");
                let owner = owner_id(&a[1]).unwrap();
                write_bundle(&mods, &copy_stem(&a[0], &owner).unwrap(), "pak", "copy");
                std::fs::write(staged.join(format!("{a_name}.pak")), b"a2").unwrap();
                let b = write_bundle(&staged, b_name, "pak", "b");
                let mut moves = vec![
                    (staged.join(format!("{a_name}.pak")), mods.join(format!("{a_name}.pak"))),
                    (b[1].clone(), mods.join(format!("{b_name}.utoc"))),
                    (b[2].clone(), mods.join(format!("{b_name}.ucas"))),
                ];
                if b_pak { moves.push((b[0].clone(), mods.join(format!("{b_name}.pak")))) }
                let old: Vec<&PathBuf> = a.iter().collect();
                let replacement = prepare_batch_replacement(&moves, &old).unwrap();
                assert!(replacement.transfers.is_empty(), "{:?}", replacement.transfers);
            });
        }
    }

    #[test]
    fn a_mod_named_like_a_converted_one_but_for_case_never_takes_its_copy() {
        // Windows sees one name for both UTOCs; only the retired file's own spelling says whose copy it was
        let root = tempfile::tempdir().unwrap();
        let mods = root.path().join("mods");
        let (sa, sb) = (root.path().join("a"), root.path().join("b"));
        for d in [&mods, &sa, &sb] { std::fs::create_dir_all(d).unwrap() }
        with_test_store(root.path().join("galacta-state.json"), || {
            let a = write_bundle(&mods, "Skin_9999999_P", "bak_repak", "a1");
            let owner = owner_id(&a[1]).unwrap();
            write_bundle(&mods, &copy_stem(&a[0], &owner).unwrap(), "pak", "copy");
            std::fs::write(sa.join("Skin_99999999_P.pak"), b"a2").unwrap();
            let b = write_bundle(&sb, "skin_9999999_P", "pak", "b");
            let mut moves = vec![(sa.join("Skin_99999999_P.pak"), mods.join("Skin_99999999_P.pak"))];
            moves.extend(b.iter().map(|f| (f.clone(), mods.join(f.file_name().unwrap()))));
            crate::xtra_bundle::replace_all_retiring(&moves, &a).unwrap();
            assert_ne!(owner_id(&mods.join("skin_9999999_P.utoc")).unwrap(), owner);
        });
    }

    #[test]
    fn a_mod_named_like_a_converted_one_but_for_case_never_takes_its_copy_when_nothing_retires_it() {
        // nothing retires the unrelated skin_9999999_P, so the converted copy is noted under the incoming spelling; only the name on disk says whose it is
        let root = tempfile::tempdir().unwrap();
        let (mods, staged) = (root.path().join("mods"), root.path().join("staged"));
        for d in [&mods, &staged] { std::fs::create_dir_all(d).unwrap() }
        with_test_store(root.path().join("galacta-state.json"), || {
            let a = write_bundle(&mods, "Skin_9999999_P", "bak_repak", "a1");
            let owner = owner_id(&a[1]).unwrap();
            write_bundle(&mods, &copy_stem(&a[0], &owner).unwrap(), "pak", "copy");
            let incoming = [write_bundle(&staged, "skin_9999999_P", "pak", "b"), write_bundle(&staged, "B_9999999_P", "pak", "c")].concat();
            let moves: Vec<(PathBuf, PathBuf)> = incoming.iter().map(|f| (f.clone(), mods.join(f.file_name().unwrap()))).collect();
            crate::xtra_bundle::replace_all_retiring(&moves, &[]).unwrap();
            assert_ne!(owner_id(&mods.join("skin_9999999_P.utoc")).unwrap(), owner);
        });
    }

    #[test]
    fn one_mod_whose_files_differ_only_in_non_ascii_case_keeps_its_copy() {
        // one mod coming in, its .pak spelled Éclair and its .utoc and .ucas éclair: one name to Windows and Quick Organize
        let root = tempfile::tempdir().unwrap();
        let (mods, staged) = (root.path().join("mods"), root.path().join("staged"));
        for d in [&mods, &staged] { std::fs::create_dir_all(d).unwrap() }
        with_test_store(root.path().join("galacta-state.json"), || {
            let a = write_bundle(&mods, "Éclair_9999999_P", "bak_repak", "a1");
            let owner = owner_id(&a[1]).unwrap();
            write_bundle(&mods, &copy_stem(&a[0], &owner).unwrap(), "pak", "copy");
            let moves: Vec<(PathBuf, PathBuf)> = ["Éclair_9999999_P.pak", "éclair_9999999_P.utoc", "éclair_9999999_P.ucas"].iter().map(|n| {
                std::fs::write(staged.join(n), b"a2").unwrap();
                (staged.join(n), mods.join(n))
            }).collect();
            let old: Vec<&PathBuf> = a.iter().collect();
            assert_eq!(prepare_batch_replacement(&moves, &old).unwrap().transfers.len(), 1);
        });
    }

    #[test]
    fn a_converted_mod_in_a_batch_keeps_its_copy() {
        // the intended case beside the unrelated ones: converted Skin comes back as Skin_P, next to an unrelated mod
        let root = tempfile::tempdir().unwrap();
        let (mods, staged) = (root.path().join("mods"), root.path().join("staged"));
        std::fs::create_dir_all(&mods).unwrap();
        std::fs::create_dir_all(&staged).unwrap();
        with_test_store(root.path().join("galacta-state.json"), || {
            let a = write_bundle(&mods, "Skin_9999999_P", "bak_repak", "a1");
            let owner = owner_id(&a[1]).unwrap();
            write_bundle(&mods, &copy_stem(&a[0], &owner).unwrap(), "pak", "copy");
            let incoming = [write_bundle(&staged, "Skin_P", "pak", "a2"), write_bundle(&staged, "B_9999999_P", "pak", "b")].concat();
            let moves: Vec<(PathBuf, PathBuf)> = incoming.iter().map(|f| (f.clone(), mods.join(f.file_name().unwrap()))).collect();
            let old: Vec<&PathBuf> = a.iter().collect();
            assert_eq!(prepare_batch_replacement(&moves, &old).unwrap().transfers.len(), 1);
        });
    }

    #[test]
    fn copies_require_a_file_with_the_right_owner() {
        let dir = tempfile::tempdir().unwrap();
        let owner = "G1234567890abcdef1234567890abcdef";
        let stem = format!("Skin (Galacta {owner})");
        std::fs::create_dir(dir.path().join(format!("{stem}.pak"))).unwrap();
        std::fs::write(dir.path().join(format!("{stem}.utoc")), []).unwrap();
        assert!(!has_existing_copy(dir.path(), owner).unwrap());
        std::fs::write(dir.path().join(format!("{}.bak_repak", stem.to_uppercase())), []).unwrap();
        assert!(has_existing_copy(dir.path(), owner).unwrap());
        assert!(!has_existing_copy(dir.path(), "G1234567890abcdef1234567890abcdee").unwrap());
    }

    #[test]
    fn staged_mod_replacement_preserves_galacta_copy_and_portrait_override() {
        let root = tempfile::tempdir().unwrap();
        let mods = root.path().join("mods");
        let sub = mods.join("Sub");
        std::fs::create_dir_all(&sub).unwrap();
        let store = root.path().join("galacta-state.json");

        with_test_store(store, || {
            // Source mod v1 (disabled, as after Galacta conversion) + reprioritized Galacta copy.
            let v1_files = write_bundle(&mods, "Skin_9999999_P", "bak_repak", "v1");
            let v1_main = v1_files[0].clone();
            let v1_utoc = v1_files[1].clone();
            let v1_raw = raw_owner_id(&v1_utoc).unwrap();
            let original_owner = owner_id(&v1_utoc).unwrap();
            assert_eq!(original_owner, v1_raw);

            let copy_name = format!("Skin (Galacta {original_owner})_99999999_P");
            let copy_files = write_bundle(&mods, &copy_name, "pak", "galacta-copy");
            assert_eq!(copy_stem(&v1_main, &original_owner).unwrap(), copy_name);
            assert!(copy_exists(&mods, &copy_name));

            // Unrelated mods with the same clean base name in another folder and a different mod in the same folder.
            let unrelated_same_name = write_bundle(&sub, "Skin_9999999_P", "pak", "unrelated-sub");
            let unrelated_sibling = write_bundle(&mods, "Other_9999999_P", "pak", "other");

            // Save per-mod portrait override (Off) and pending flag against global mode On.
            let mut prefs = PortraitPrefs { mode: PortraitMode::On, ..Default::default() };
            prefs.overrides.insert(original_owner.clone(), false);
            prefs.pending.insert(original_owner.clone(), true);
            xtra_galacta_portraits_set(prefs).unwrap();

            // 1. Same-name staged replacement (e.g. update_mod with preserve_name = true).
            crate::install_mod::install_mod_logic::install_staged_as(
                &mods,
                "Skin_9999999_P",
                root.path(),
                &v1_files,
                true,
                |staging| {
                    write_bundle(staging, "Skin_9999999_P", "pak", "v2");
                    Ok(())
                },
            )
            .unwrap();

            let v2_main = mods.join("Skin_9999999_P.bak_repak");
            let v2_utoc = mods.join("Skin_9999999_P.utoc");
            let v2_raw = raw_owner_id(&v2_utoc).unwrap();
            assert_ne!(v2_raw, v1_raw, "replacement wrote a new UTOC file");
            assert_eq!(std::fs::read_to_string(&v2_utoc).unwrap(), "v2-1");
            assert_eq!(owner_id(&v2_utoc).unwrap(), original_owner, "owner identity survives replacement");
            assert_eq!(copy_stem(&v2_main, &original_owner).unwrap(), copy_name);
            assert!(copy_exists(&mods, &copy_name));
            assert_eq!(std::fs::read_to_string(&copy_files[0]).unwrap(), "galacta-copy-0");
            check_orphan_copy(&v2_main, &original_owner).unwrap();
            assert_eq!(effective_portrait_mode(&original_owner, Some(&v2_main)).unwrap(), PortraitMode::Off);
            let stored = xtra_galacta_portraits_get().unwrap().unwrap();
            assert_eq!(stored.overrides.get(&original_owner), Some(&false));
            assert_eq!(stored.pending.get(&original_owner), Some(&true));

            // Unrelated mods never inherit the Galacta copy or portrait override.
            for unrelated in [&unrelated_same_name, &unrelated_sibling] {
                let u_owner = owner_id(&unrelated[1]).unwrap();
                assert_ne!(u_owner, original_owner);
                let u_stem = copy_stem(&unrelated[0], &u_owner).unwrap();
                assert!(!copy_exists(unrelated[0].parent().unwrap(), &u_stem));
                assert_eq!(effective_portrait_mode(&u_owner, Some(&unrelated[0])).unwrap(), PortraitMode::On);
            }

            // a renamed staged replacement (update_mod with preserve_name off), chained on v2
            let v2_files = vec![v2_main.clone(), v2_utoc.clone(), mods.join("Skin_9999999_P.ucas")];
            crate::install_mod::install_mod_logic::install_staged_as(
                &mods,
                "Skin_v3_9999999_P",
                root.path(),
                &v2_files,
                true,
                |staging| {
                    write_bundle(staging, "Skin_v3_9999999_P", "pak", "v3");
                    Ok(())
                },
            )
            .unwrap();

            let v3_main = mods.join("Skin_v3_9999999_P.bak_repak");
            let v3_utoc = mods.join("Skin_v3_9999999_P.utoc");
            assert!(!v2_main.exists() && !v2_utoc.exists());
            assert_ne!(raw_owner_id(&v3_utoc).unwrap(), v2_raw);
            assert_eq!(owner_id(&v3_utoc).unwrap(), original_owner);
            assert_eq!(copy_stem(&v3_main, &original_owner).unwrap(), copy_name);
            assert!(copy_exists(&mods, &copy_name));
            check_orphan_copy(&v3_main, &original_owner).unwrap();
            assert_eq!(effective_portrait_mode(&original_owner, Some(&v3_main)).unwrap(), PortraitMode::Off);

            // a legacy path-keyed portrait override moves to the stable owner on a renamed replacement
            let legacy_files = write_bundle(&mods, "Legacy_9999999_P", "pak", "leg-v1");
            let legacy_owner = owner_id(&legacy_files[1]).unwrap();
            let mut prefs = xtra_galacta_portraits_get().unwrap().unwrap();
            prefs.overrides.insert(legacy_portrait_key(&legacy_files[1]), false);
            xtra_galacta_portraits_set(prefs).unwrap();

            crate::install_mod::install_mod_logic::install_staged_as(
                &mods,
                "Legacy_v2_9999999_P",
                root.path(),
                &legacy_files,
                false,
                |staging| {
                    write_bundle(staging, "Legacy_v2_9999999_P", "pak", "leg-v2");
                    Ok(())
                },
            )
            .unwrap();

            let legacy_v2_main = mods.join("Legacy_v2_9999999_P.pak");
            let legacy_v2_utoc = mods.join("Legacy_v2_9999999_P.utoc");
            assert_eq!(owner_id(&legacy_v2_utoc).unwrap(), legacy_owner);
            assert_eq!(effective_portrait_mode(&legacy_owner, Some(&legacy_v2_main)).unwrap(), PortraitMode::Off);
        });
    }

    #[test]
    fn failed_mod_replacement_rolls_back_source_copy_and_portrait_override() {
        let root = tempfile::tempdir().unwrap();
        let mods = root.path().join("mods");
        std::fs::create_dir_all(&mods).unwrap();
        let store = root.path().join("galacta-state.json");

        with_test_store(store.clone(), || {
            let v1_files = write_bundle(&mods, "Skin_9999999_P", "bak_repak", "v1");
            let v1_main = v1_files[0].clone();
            let v1_utoc = v1_files[1].clone();
            let v1_raw = raw_owner_id(&v1_utoc).unwrap();
            let original_owner = owner_id(&v1_utoc).unwrap();

            let copy_name = format!("Skin (Galacta {original_owner})_9999999_P");
            let copy_files = write_bundle(&mods, &copy_name, "pak", "galacta-copy");

            let mut prefs = PortraitPrefs { mode: PortraitMode::On, ..Default::default() };
            prefs.overrides.insert(original_owner.clone(), false);
            xtra_galacta_portraits_set(prefs).unwrap();
            let saved_before = std::fs::read(&store).unwrap();

            // 1. Pre-swap build failure leaves everything untouched.
            let build_err = crate::install_mod::install_mod_logic::install_staged_as(
                &mods,
                "Skin_9999999_P",
                root.path(),
                &v1_files,
                true,
                |_| Err("corrupt archive".into()),
            );
            assert!(build_err.is_err());
            assert_eq!(std::fs::read_to_string(&v1_utoc).unwrap(), "v1-1");
            assert_eq!(std::fs::read_to_string(&copy_files[0]).unwrap(), "galacta-copy-0");
            assert_eq!(std::fs::read(&store).unwrap(), saved_before);

            // 2. Swap-stage lock refusal leaves source, copy, and portrait override untouched.
            {
                use crate::xtra_lock::test::*;
                let fake = Fake::new(&[
                    "Skin_9999999_P.bak_repak",
                    "Skin_9999999_P.utoc",
                    "Skin_9999999_P.ucas",
                ]);
                let f_main = fake.p("Skin_9999999_P.bak_repak");
                let f_utoc = fake.p("Skin_9999999_P.utoc");
                let f_files = vec![f_main.clone(), f_utoc.clone(), fake.p("Skin_9999999_P.ucas")];
                let f_owner = owner_id(&f_utoc).unwrap();
                let f_copy = format!("Skin (Galacta {f_owner})_9999999_P");
                write_bundle(&fake.mods, &f_copy, "pak", "locked-copy");
                let mut f_prefs = xtra_galacta_portraits_get().unwrap().unwrap();
                f_prefs.overrides.insert(f_owner.clone(), false);
                xtra_galacta_portraits_set(f_prefs).unwrap();
                let before_tree = fake.tree();
                fake.loaded(&["Skin_9999999_P"]);
                let lock_err = fake.run(|| {
                    crate::install_mod::install_mod_logic::install_staged_as(
                        &fake.mods,
                        "Skin_v2_9999999_P",
                        fake.dir.path(),
                        &f_files,
                        true,
                        |staging| {
                            write_bundle(staging, "Skin_v2_9999999_P", "pak", "v2");
                            Ok(())
                        },
                    )
                });
                assert!(lock_err.is_err());
                assert_eq!(fake.tree(), before_tree);
                assert_eq!(owner_id(&f_utoc).unwrap(), f_owner);
                assert_eq!(copy_stem(&f_main, &f_owner).unwrap(), f_copy);
                assert_eq!(effective_portrait_mode(&f_owner, Some(&f_main)).unwrap(), PortraitMode::Off);
            }
            let saved_before = std::fs::read(&store).unwrap();

            // 3. Post-swap Galacta state commit failure rolls back the entire file replacement cleanly.
            let commit_err = with_commit_failure(|| {
                crate::install_mod::install_mod_logic::install_staged_as(
                    &mods,
                    "Skin_v2_9999999_P",
                    root.path(),
                    &v1_files,
                    true,
                    |staging| {
                        write_bundle(staging, "Skin_v2_9999999_P", "pak", "v2");
                        Ok(())
                    },
                )
            });
            assert!(commit_err.is_err());
            assert!(v1_main.is_file() && v1_utoc.is_file() && mods.join("Skin_9999999_P.ucas").is_file());
            assert!(!mods.join("Skin_v2_9999999_P.bak_repak").exists());
            assert!(!mods.join("Skin_v2_9999999_P.utoc").exists());
            assert!(!mods.join("Skin_v2_9999999_P.ucas").exists());
            assert_eq!(std::fs::read_to_string(&v1_main).unwrap(), "v1-0");
            assert_eq!(std::fs::read_to_string(&v1_utoc).unwrap(), "v1-1");
            assert_eq!(raw_owner_id(&v1_utoc).unwrap(), v1_raw);
            assert_eq!(owner_id(&v1_utoc).unwrap(), original_owner);
            assert_eq!(copy_stem(&v1_main, &original_owner).unwrap(), copy_name);
            assert!(copy_exists(&mods, &copy_name));
            assert_eq!(std::fs::read_to_string(&copy_files[0]).unwrap(), "galacta-copy-0");
            assert_eq!(effective_portrait_mode(&original_owner, Some(&v1_main)).unwrap(), PortraitMode::Off);
            assert_eq!(std::fs::read(&store).unwrap(), saved_before);
        });
    }

    #[test]
    fn mod_updater_place_preserves_galacta_ownership_and_rolls_back_on_failure() {
        let root = tempfile::tempdir().unwrap();
        let mods = root.path().join("mods");
        let staged_dir = root.path().join("staged");
        let trash = root.path().join("trash");
        std::fs::create_dir_all(&mods).unwrap();
        std::fs::create_dir_all(&staged_dir).unwrap();
        std::fs::create_dir_all(&trash).unwrap();
        let store = root.path().join("galacta-state.json");

        with_test_store(store.clone(), || {
            let v1_files = write_bundle(&mods, "Skin_9999999_P", "bak_repak", "v1");
            let v1_main = v1_files[0].clone();
            let v1_utoc = v1_files[1].clone();
            let v1_raw = raw_owner_id(&v1_utoc).unwrap();
            let original_owner = owner_id(&v1_utoc).unwrap();

            let copy_name = format!("Skin (Galacta {original_owner})_9999999_P");
            let copy_files = write_bundle(&mods, &copy_name, "pak", "galacta-copy");

            let mut prefs = PortraitPrefs { mode: PortraitMode::On, ..Default::default() };
            prefs.overrides.insert(original_owner.clone(), false);
            xtra_galacta_portraits_set(prefs).unwrap();
            let saved_before = std::fs::read(&store).unwrap();

            // 1. Failed Mod Updater commit rolls back cleanly: original source, copy, and portrait override stay intact.
            write_bundle(&staged_dir, "fixed-fail", "pak", "v2-fail");
            let failed = with_commit_failure(|| {
                crate::xtra_vfx::place(
                    &v1_utoc,
                    &staged_dir.join("fixed-fail"),
                    true,
                    true,
                    false,
                    false,
                    &trash,
                )
            });
            assert!(failed.is_err());
            assert_eq!(std::fs::read_to_string(&v1_utoc).unwrap(), "v1-1");
            assert!(!mods.join("Skin_BROKEN_9999999_P.utoc").exists());
            assert_eq!(raw_owner_id(&v1_utoc).unwrap(), v1_raw);
            assert_eq!(owner_id(&v1_utoc).unwrap(), original_owner);
            assert_eq!(std::fs::read_to_string(&copy_files[0]).unwrap(), "galacta-copy-0");
            assert_eq!(effective_portrait_mode(&original_owner, Some(&v1_main)).unwrap(), PortraitMode::Off);
            assert_eq!(std::fs::read(&store).unwrap(), saved_before);

            // 2. Successful Mod Updater full update (keep_name = true, keeping _BROKEN backup).
            write_bundle(&staged_dir, "fixed-v2", "pak", "v2");
            crate::xtra_vfx::place(
                &v1_utoc,
                &staged_dir.join("fixed-v2"),
                true,
                true,
                false,
                false,
                &trash,
            )
            .unwrap();

            let broken_utoc = mods.join("Skin_BROKEN_9999999_P.utoc");
            let broken_main = mods.join("Skin_BROKEN_9999999_P.bak_repak");
            assert!(broken_utoc.is_file());
            assert_eq!(std::fs::read_to_string(&v1_utoc).unwrap(), "v2-1");
            assert_ne!(raw_owner_id(&v1_utoc).unwrap(), v1_raw);
            assert_eq!(owner_id(&v1_utoc).unwrap(), original_owner);
            assert_eq!(copy_stem(&v1_main, &original_owner).unwrap(), copy_name);
            assert!(copy_exists(&mods, &copy_name));
            check_orphan_copy(&v1_main, &original_owner).unwrap();
            assert_eq!(effective_portrait_mode(&original_owner, Some(&v1_main)).unwrap(), PortraitMode::Off);

            // Kept _BROKEN backup is detached and never aliases the live Galacta copy or override.
            let broken_owner = owner_id(&broken_utoc).unwrap();
            assert_ne!(broken_owner, original_owner);
            assert!(is_detached_id(&broken_owner));
            let broken_copy_stem = copy_stem(&broken_main, &broken_owner).unwrap();
            assert!(!copy_exists(&mods, &broken_copy_stem));
            assert_eq!(effective_portrait_mode(&broken_owner, Some(&broken_main)).unwrap(), PortraitMode::On);

            // 3. Partial update -> full update from _ORIGINAL superseding _PARTIAL keeps ownership through both hops.
            write_bundle(&staged_dir, "fixed-partial", "pak", "v3-partial");
            crate::xtra_vfx::place(
                &v1_utoc,
                &staged_dir.join("fixed-partial"),
                true,
                true,
                false,
                true,
                &trash,
            )
            .unwrap();

            let partial_utoc = mods.join("Skin_PARTIAL_9999999_P.utoc");
            let partial_main = mods.join("Skin_PARTIAL_9999999_P.bak_repak");
            let orig_utoc = mods.join("Skin_ORIGINAL_9999999_P.utoc");
            assert_eq!(owner_id(&partial_utoc).unwrap(), original_owner);
            assert_ne!(owner_id(&orig_utoc).unwrap(), original_owner);
            assert_eq!(effective_portrait_mode(&original_owner, Some(&partial_main)).unwrap(), PortraitMode::Off);

            write_bundle(&staged_dir, "fixed-full", "pak", "v4-full");
            crate::xtra_vfx::place(
                &orig_utoc,
                &staged_dir.join("fixed-full"),
                true,
                true,
                false,
                false,
                &trash,
            )
            .unwrap();

            assert!(!partial_utoc.exists());
            assert_eq!(std::fs::read_to_string(&v1_utoc).unwrap(), "v4-full-1");
            assert_eq!(owner_id(&v1_utoc).unwrap(), original_owner);
            assert_eq!(copy_stem(&v1_main, &original_owner).unwrap(), copy_name);
            assert!(copy_exists(&mods, &copy_name));
            check_orphan_copy(&v1_main, &original_owner).unwrap();
            assert_eq!(effective_portrait_mode(&original_owner, Some(&v1_main)).unwrap(), PortraitMode::Off);
        });
    }

    #[test]
    fn the_list_says_whether_a_mod_ships_its_own_card() {
        let v = |f: &[&str]| f.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let c = "../../../Marvel/Content/Marvel/Characters/1026";
        let ui = "../../../Marvel/Content/Marvel/UI/Textures/SkinIcon";
        let mesh = format!("{c}/1026001/Meshes/SK_1026_1026001.uasset");
        let card = format!("{ui}/T_1026001.uasset");
        assert_eq!(card_facts(&v(&[&mesh, &card])), (true, true));
        assert_eq!(card_facts(&v(&[&mesh])), (false, true), "a mesh alone");
        assert_eq!(card_facts(&v(&[&mesh, &format!("{ui}/T_1026002.uasset")])), (false, true), "another skin's card");
        assert_eq!(card_facts(&v(&[&mesh, &format!("{ui}/T_1026001.ubulk")])), (false, true), "only a package counts");
        // a skin the conversion never makes: only its physics asset is in the mod
        let physics = format!("{c}/1026002/Meshes/PA_1026_1026002.uasset");
        assert_eq!(card_facts(&v(&[&mesh, &physics, &format!("{ui}/T_1026002.uasset")])), (false, true), "a card for a skin it does not make");
        // two skins: no card is made from the game's (build's single_skin), but a shipped card still counts
        let second = format!("{c}/1026002/Textures/T_Body_D.uasset");
        assert_eq!(card_facts(&v(&[&mesh, &second])), (false, false));
        assert_eq!(card_facts(&v(&[&mesh, &second, &card])), (true, false));
    }

    #[test]
    fn mods_own_by_hand_is_saved_where_an_older_build_still_reads_the_store() {
        let mut prefs = PortraitPrefs { mode: PortraitMode::On, ..Default::default() };
        prefs.overrides.insert("GOff".into(), false);
        prefs.own.insert("GOwn".into());
        let state = GalactaState { owners: [("GRaw".to_string(), "GOwn".to_string())].into(), next_id: 7, portraits_saved: true, portraits: prefs };
        assert_eq!(state.effective_portrait_mode("GOwn", None), PortraitMode::Own);
        assert_eq!(state.effective_portrait_mode("GOff", None), PortraitMode::Off);
        assert_eq!(state.effective_portrait_mode("GNone", None), PortraitMode::On, "no choice of its own: the setting");
        assert!(state.has_portrait_state("GOwn", "x"), "a replacement keeps a mod set to Mod's own");
        let saved = serde_json::to_string(&state).unwrap();
        assert_eq!(serde_json::from_str::<GalactaState>(&saved).unwrap(), state);
        // the store as an older build reads it: overrides of bools only, unknown fields ignored
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct OldPrefs { #[allow(dead_code)] mode: PortraitMode, overrides: BTreeMap<String, bool> }
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct OldState { owners: BTreeMap<String, String>, next_id: u64, portraits: OldPrefs }
        let old: OldState = serde_json::from_str(&saved).expect("an older build still reads the whole store");
        assert_eq!((old.owners.len(), old.next_id), (1, 7));
        assert_eq!(old.portraits.overrides.get("GOff"), Some(&false));
        assert!(!old.portraits.overrides.contains_key("GOwn"), "the older build sees no choice for it and follows the setting");
    }
}


