//! repakxtra: each placed update is stamped with the game build, last game update and USMAP it was made with, in the app's store, not beside the mod
//! Cooked files carry no game build, so the stamp follows the file by its .utoc size and time, which a rename, a copy or a switch on or off keeps

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub(crate) struct Stamp {
    #[serde(default)]
    bundle: Option<(u64, u64)>,
    #[serde(default)]
    generation: String,
    #[serde(default)]
    partial: bool,
    #[serde(default)]
    retry_effects: bool,
    #[serde(default)]
    effects_omitted: Option<bool>,
    #[serde(default)]
    mappings: String,
    #[serde(default)]
    reader: String,
    /// the game's newest patch build then (0 when its containers name none)
    pub game_build: u64,
    /// when the game was last updated then (seconds): what the date checks compare with
    pub game_updated: u64,
    /// the USMAP's game build
    pub usmap_build: u64,
}

impl Stamp {
    fn made(&self, written: u64) -> u64 {
        if self.bundle.is_some() { written.max(self.game_updated) } else { written }
    }

    pub(crate) fn current(&self, now: u64, generation: &str) -> bool {
        self.bundle.is_some() && now > 0 && self.game_updated >= now && !generation.is_empty() && self.generation == generation
    }

    pub(crate) fn can_retry_effects(&self, now: u64, generation: &str, mappings: &str) -> bool {
        self.effects_omitted != Some(false) && (self.retry_effects || !self.current(now, generation)
            || self.mappings != mappings || self.reader != crate::xtra_vfx::parser_id())
    }
}

fn store() -> PathBuf {
    crate::app_dir().join("repakxtra-made-for.json")
}

fn key(mod_path: &Path) -> Option<String> {
    let (size, at) = crate::xtra_broken::file_stamp(&crate::xtra_bundle::companion(mod_path, "utoc"))?;
    Some(format!("{size}:{at}"))
}

fn load(store: &Path) -> HashMap<String, Stamp> {
    std::fs::read_to_string(store).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn put(store: &Path, mod_path: &Path, s: Stamp) -> Result<(), String> {
    let k = key(mod_path).ok_or_else(|| format!("{} is not there", mod_path.display()))?;
    let mut all = load(store);
    all.insert(k, s);
    let tmp = store.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string(&all).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, store).map_err(|e| e.to_string())
}

fn get(store: &Path, mod_path: &Path) -> Option<Stamp> {
    of_in(&load(store), mod_path).cloned()
}

/// The stamp of the mod at `mod_path`, if repakxtra made it.
pub(crate) fn of(mod_path: &Path) -> Option<Stamp> {
    get(&store(), mod_path)
}

/// Every stamp, for a caller that looks up many mods (xtra_broken_mods): the store read once, not twice a mod.
pub(crate) fn load_all() -> HashMap<String, Stamp> {
    load(&store())
}

/// `of`, from stamps load_all read.
pub(crate) fn of_in<'a>(all: &'a HashMap<String, Stamp>, mod_path: &Path) -> Option<&'a Stamp> {
    let stamp = all.get(&key(mod_path)?)?;
    stamp.bundle.is_none_or(|saved| crate::xtra_vfx_names::current_stamp(mod_path) == Some(saved)).then_some(stamp)
}

/// its file's time, or the game update it was stamped for when that is later, so a copied update never looks older than its game
pub(crate) fn made(mod_path: &Path, written: u64) -> u64 {
    of(mod_path).map_or(written, |s| s.made(written))
}

/// `made`, from stamps load_all read.
pub(crate) fn made_in(all: &HashMap<String, Stamp>, mod_path: &Path, written: u64) -> u64 {
    of_in(all, mod_path).map_or(written, |s| s.made(written))
}

/// pipeline.ts, once an update is placed: stamps it with the game and the USMAP it was made with.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RepairStamp {
    partial: bool,
    retry_effects: bool,
    effects_omitted: bool,
}

#[tauri::command(async)]
/// `game_updated`: the game build the update was made from (pipeline.ts reads it first), else the one installed now.
pub fn xtra_vfx_stamp(mod_path: String, snapshot: String, game_paks: String, usmap_path: String, game_updated: Option<u64>, generation: String, repair: Option<RepairStamp>) -> Result<(), String> {
    let paks = Path::new(&game_paks);
    let files = crate::xtra_vfx_names::confirm_snapshot(Path::new(&mod_path), &snapshot)?;
    let repair = repair.unwrap_or_default();
    let s = Stamp {
        bundle: Some(crate::xtra_vfx_names::bundle_stamp(&files)),
        generation,
        partial: repair.partial,
        retry_effects: repair.retry_effects,
        effects_omitted: Some(repair.effects_omitted),
        mappings: if repair.effects_omitted { crate::xtra_niagara::retry_mappings(&usmap_path) } else { String::new() },
        reader: if repair.effects_omitted { crate::xtra_vfx::parser_id().to_owned() } else { String::new() },
        game_build: crate::xtra_vfx::game_cl(paks).unwrap_or(0),
        game_updated: game_updated.unwrap_or_else(|| crate::xtra_broken::game_containers(paks).iter().map(|c| c.2).max().unwrap_or(0)),
        usmap_build: crate::xtra_niagara::usmap_build(&usmap_path).unwrap_or(0),
    };
    put(&store(), Path::new(&mod_path), s)
}

/// a mod the Mod Updater made: whether files were left out (_PARTIAL), and whether it was for the installed game or an older one
#[derive(Serialize, Debug, PartialEq)]
pub struct Made {
    path: String,
    partial: bool,
    current: bool,
}

/// brokenMods.ts: which of `mod_paths` the Mod Updater made.
#[tauri::command(async)]
pub fn xtra_made_mods(mod_paths: Vec<String>, state: tauri::State<'_, std::sync::Arc<std::sync::Mutex<crate::AppState>>>) -> Vec<Made> {
    let mods_dir = state.lock().unwrap().game_path.clone();
    made_mods(&mod_paths, &mods_dir)
}

pub(crate) fn made_mods(mod_paths: &[String], mods_dir: &Path) -> Vec<Made> {
    let now = crate::xtra_broken::game_updated(mods_dir);
    let generation = crate::xtra_broken::paks_dir(mods_dir).and_then(|p| crate::xtra_vfx::build_hash(&p));
    made_in_list(&load_all(), mod_paths, now, generation.as_deref())
}

/// `made_mods`, from stamps load_all read and the game as its caller read it.
pub(crate) fn made_in_list(all: &HashMap<String, Stamp>, mod_paths: &[String], now: u64, generation: Option<&str>) -> Vec<Made> {
    made_with(all, mod_paths, now, generation, &|p, game| crate::xtra_never_touch::never_touch_at(p, game) == Some(true))
}

/// `never`: a mod no update rebuilds any more is not current, so the scans still compare its files with the game.
fn made_with(all: &HashMap<String, Stamp>, mod_paths: &[String], now: u64, generation: Option<&str>, never: &(dyn Fn(&Path, &str) -> bool + Sync)) -> Vec<Made> {
    use rayon::prelude::*;
    mod_paths
        .par_iter()
        .filter_map(|p| {
            let s = of_in(all, Path::new(p))?;
            let stem = crate::xtra_bundle::stem_of(Path::new(p));
            Some(Made { partial: s.partial || crate::xtra_vfx::partial_stem(&stem).eq_ignore_ascii_case(&stem), current: generation.is_some_and(|g| s.current(now, g) && !never(Path::new(p), g)), path: p.clone() })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_stamps_cannot_advance_the_material_age() {
        let mut s: Stamp = serde_json::from_str(r#"{"game_build":1,"game_updated":500,"usmap_build":1,"generation":"stock"}"#).unwrap();
        assert_eq!(s.made(100), 100);
        s.bundle = Some((4, 5));
        assert_eq!(s.made(100), 500);
        assert_eq!(s.made(600), 600);
    }

    #[test]
    fn the_same_update_time_cannot_clear_a_changed_stock_payload() {
        let mut stamp: Stamp = serde_json::from_str(r#"{"game_build":1,"game_updated":500,"usmap_build":1,"generation":"123"}"#).unwrap();
        assert!(!stamp.current(500, "123"), "a game generation alone cannot identify the repaired bundle");
        stamp.bundle = Some((3, 4));
        let current = |generation: &str| stamp.current(500, generation);
        assert!(current("123"));
        assert!(!current("124"));
        let legacy: Stamp = serde_json::from_str(r#"{"game_build":1,"game_updated":500,"usmap_build":1}"#).unwrap();
        assert!(!legacy.current(500, "123"));
        assert!(!legacy.current(500, ""));
    }

    #[test]
    fn a_refusal_from_an_older_reader_does_not_hide_the_update() {
        let old: Stamp = serde_json::from_str(r#"{"bundle":[1,2],"game_build":1,"game_updated":500,"usmap_build":1,"generation":"stock","mappings":"map-a","partial":true,"effects_omitted":true,"reader":"older-reader"}"#).unwrap();
        assert!(old.can_retry_effects(500, "stock", "map-a"));
    }

    #[test]
    fn a_blueprint_only_omission_is_never_an_effects_retry() {
        let blueprint: Stamp = serde_json::from_str(r#"{"bundle":[1,2],"game_build":1,"game_updated":500,"usmap_build":1,"generation":"stock","mappings":"map-a","partial":true,"effects_omitted":false}"#).unwrap();
        assert!(!blueprint.can_retry_effects(501, "new stock", "map-b"));
    }

    #[test]
    fn rescanning_reads_partial_from_the_stamp_without_a_retry_name() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("A_UPDATED_9999999_P.pak");
        for ext in ["pak", "utoc", "ucas"] {
            std::fs::write(path.with_extension(ext), ext).unwrap();
        }
        let stamp: Stamp = serde_json::from_value(serde_json::json!({
            "bundle": crate::xtra_vfx_names::current_stamp(&path).unwrap(),
            "generation": "stock", "game_build": 1, "game_updated": 500, "usmap_build": 1, "partial": true, "mappings": "map-a",
            "reader": crate::xtra_vfx::parser_id(), "effects_omitted": true
        })).unwrap();
        assert!(!stamp.can_retry_effects(500, "stock", "map-a"));
        assert!(stamp.can_retry_effects(500, "stock", "map-b"));
        assert!(stamp.can_retry_effects(500, "new stock", "map-a"));
        assert!(Stamp { retry_effects: true, ..stamp.clone() }.can_retry_effects(500, "stock", "map-a"));
        let store = dir.path().join("made.json");
        put(&store, &path, stamp).unwrap();
        let path = path.to_string_lossy().into_owned();
        assert_eq!(made_with(&load(&store), std::slice::from_ref(&path), 500, Some("stock"), &|_, _| false),
            [Made { path: path.clone(), partial: true, current: true }]);
    }

    #[test]
    fn a_stamp_follows_the_file_through_a_rename_not_a_new_version() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("made.json");
        let a = dir.path().join("A_9999999_P.pak");
        std::fs::write(a.with_extension("utoc"), b"toc").unwrap();
        std::fs::write(&a, b"pak").unwrap();
        std::fs::write(a.with_extension("ucas"), b"payload").unwrap();
        let s = Stamp { bundle: Some(crate::xtra_vfx_names::current_stamp(&a).unwrap()), game_build: 3984769, game_updated: 500, usmap_build: 3984769, generation: "stock".into(), partial: false, retry_effects: false, effects_omitted: Some(false), mappings: String::new(), reader: String::new() };
        put(&store, &a, s.clone()).unwrap();
        let path = a.to_string_lossy().to_string();
        let made = |now, generation| made_with(&load(&store), &[path.clone(), "gone.pak".into()], now, generation, &|_, _| false);
        assert_eq!(made(500, Some("stock")), [Made { path: path.clone(), partial: false, current: true }]);
        assert!(!made(501, Some("stock"))[0].current && !made(500, None)[0].current, "made for an older game, or the game is unread");
        assert!(!made_with(&load(&store), std::slice::from_ref(&path), 500, Some("stock"), &|_, _| true)[0].current, "a Blueprint mod is scanned like any other");
        let b = dir.path().join("A_BROKEN_9999999_P.bak_repak");
        std::fs::rename(a.with_extension("utoc"), b.with_extension("utoc")).unwrap();
        std::fs::rename(a.with_extension("ucas"), b.with_extension("ucas")).unwrap();
        std::fs::rename(a, &b).unwrap();
        assert_eq!(get(&store, &b), Some(s), "renamed and switched off");
        std::fs::write(&b, b"replacement").unwrap();
        assert_eq!(get(&store, &b), None, "a changed PAK is not the one stamped");
        std::fs::write(b.with_extension("utoc"), b"toc, another version").unwrap();
        assert_eq!(get(&store, &b), None, "a changed file is not the one stamped");
    }
}
