//! repakxtra: a backup's app folder, never exported: page.json is the page's entries (custom/backupApp.ts), settings.json the Rust settings and mod tags

use crate::xtra_storage::{checked_data, MAX_BYTES};
use crate::xtra_tags;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::State;

/// In a snapshot, beside mods and win64.
pub const DIR: &str = "app";
const PAGE: &str = "page.json";
const SETTINGS: &str = "settings.json";

#[derive(Serialize, Deserialize)]
pub struct Saved {
    settings: Map<String, Value>,
    /// Each tagged mod's tags by its folder and name (xtra_tags.rs).
    tags: BTreeMap<String, Vec<String>>,
    catalog: Vec<String>,
}

/// What the page puts back: its saved entries, and the settings to save with the names of those that change.
#[derive(Serialize)]
pub struct Back {
    page: Value,
    settings: crate::AppSettings,
    changed: Vec<String>,
    tags: usize,
}

fn object(s: &crate::AppSettings) -> Result<Map<String, Value>, String> {
    match serde_json::to_value(s).map_err(|e| e.to_string())? {
        Value::Object(m) => Ok(m),
        _ => Err("The settings are not an object".into()),
    }
}

/// The app folder's files. settings.json names nothing of this PC: no mods folder, no other path.
pub fn collect(page: &Value, s: &crate::AppState) -> Result<Vec<(&'static str, Vec<u8>)>, String> {
    let text = serde_json::to_vec(page).map_err(|e| e.to_string())?;
    if !checked_data(page) || text.len() > MAX_BYTES {
        return Err("The loadouts and settings could not be read, so no backup was made.".into());
    }
    let saved = Saved {
        settings: object(&crate::app_settings(s))?,
        tags: s.mod_tags_by_key.iter().filter(|(_, t)| !t.is_empty()).map(|(k, t)| (k.clone(), t.clone())).collect(),
        catalog: s.custom_tag_catalog.clone(),
    };
    Ok(vec![(PAGE, text), (SETTINGS, serde_json::to_vec(&saved).map_err(|e| e.to_string())?)])
}

/// A snapshot's app folder: None in an older or imported one, an error when any of it is damaged.
pub fn read(snap: &Path) -> Result<Option<(Value, Saved)>, String> {
    let dir = snap.join(DIR);
    match fs::metadata(&dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("This backup's copy of them could not be read: {e}")),
        Ok(_) => {}
    }
    let damaged = |e: String| format!("This backup's copy of them is damaged: {e}");
    let bytes = |name: &str| fs::read(dir.join(name)).map_err(|e| damaged(format!("{name}: {e}")));
    let page: Value = serde_json::from_slice(&bytes(PAGE)?).map_err(|e| damaged(e.to_string()))?;
    if !checked_data(&page) {
        return Err(damaged(format!("{PAGE} holds something else")));
    }
    Ok(Some((page, serde_json::from_slice(&bytes(SETTINGS)?).map_err(|e| damaged(e.to_string()))?)))
}

/// Restore never changes these: the launcher belongs to the install in use, and a safety setting at its default may be off on purpose.
const STAY: [&str; 4] = ["launcherType", "bypassGameRunningLock", "allowModOverwrite", "galactaMode"];

/// The settings with every one that is at its default now taken from the backup, and the names of those that change.
fn refill(now: &crate::AppSettings, saved: &Map<String, Value>) -> Result<(crate::AppSettings, Vec<String>), String> {
    let (mut next, default) = (object(now)?, object(&crate::app_settings(&Default::default()))?);
    let mut changed = Vec::new();
    for (k, v) in &mut next {
        // a value of another kind is another version's setting
        if let Some(old) = saved.get(k).filter(|old| !STAY.contains(&k.as_str()) && default.get(k) == Some(v) && *old != v && std::mem::discriminant(*old) == std::mem::discriminant(v)) {
            *v = old.clone();
            changed.push(k.clone());
        }
    }
    Ok((serde_json::from_value(Value::Object(next)).map_err(|e| e.to_string())?, changed))
}

/// Gives the mods that are here and have no tags now the ones the backup has. Returns how many.
fn retag(s: &mut crate::AppState, saved: &Saved, here: &[PathBuf], save: impl FnOnce(&crate::AppState) -> std::io::Result<()>) -> Result<usize, String> {
    let changes: Vec<_> = here.iter().filter(|p| xtra_tags::of(s, p).is_empty())
        .filter_map(|p| Some((p.clone(), saved.tags.get(&xtra_tags::key(s, p)).filter(|t| !t.is_empty())?.clone()))).collect();
    let (count, whole) = (changes.len(), s.custom_tag_catalog.is_empty() && !saved.catalog.is_empty());
    if whole {
        s.custom_tag_catalog = saved.catalog.clone();
    }
    let done = if count > 0 { xtra_tags::change(s, changes, true, save) } else if whole { save(s) } else { Ok(()) };
    if done.is_err() && whole {
        s.custom_tag_catalog.clear();
    }
    done.map(|_| count).map_err(|e| e.to_string())
}

/// The mods in `root` now: none when the folder is not there, an error when it cannot be read.
fn mods_here(root: &Path) -> Result<Vec<PathBuf>, String> {
    Ok(crate::xtra_snapshot::try_files(root)?.into_iter().map(|f| root.join(f.0)).filter(|p| crate::xtra_bundle::is_main(p)).collect())
}

/// Setup > Backups > Restore, after its files: puts back the tags, and gives the page the rest to put back. None: the backup has only files.
#[tauri::command]
pub async fn snapshot_restore_app(id: String, game_path: PathBuf, state: State<'_, Arc<Mutex<crate::AppState>>>) -> Result<Option<Back>, String> {
    let _alone = crate::xtra_mutation::alone("a restore")?;
    let snap = crate::xtra_snapshot::snap_dir(&id)?;
    let mods = state.lock().unwrap().game_path.clone();
    crate::xtra_snapshot::check_install(&mods, &game_path)?;
    let root = mods.clone();
    let (saved, here) = crate::xtra_snapshot::blocking(move || {
        Ok((read(&snap)?, mods_here(&root)?))
    }).await?;
    let Some((page, saved)) = saved else { return Ok(None) };
    let mut s = state.lock().unwrap();
    crate::xtra_snapshot::check_install(&s.game_path, &mods)?;
    let (settings, changed) = refill(&crate::app_settings(&s), &saved.settings)?;
    let tags = retag(&mut s, &saved, &here, crate::save_state)?;
    Ok(Some(Back { page, settings, changed, tags }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn page() -> Value {
        json!({ "repakxtra.loadouts": "[{\"id\":\"a\"}]", "repakxtra.sound": "0" })
    }

    fn put(dir: &Path, files: &[(&'static str, Vec<u8>)]) {
        fs::create_dir_all(dir.join(DIR)).unwrap();
        files.iter().for_each(|(n, b)| fs::write(dir.join(DIR).join(n), b).unwrap());
    }

    fn state() -> crate::AppState {
        crate::AppState {
            game_path: "C:/Users/Somebody/~mods".into(), accent_color: "blue".into(), window_opacity: 80, hide_suffix: false,
            last_known_crash_folder: Some("crash".into()), custom_tag_catalog: vec!["fav".into(), "old".into()],
            mod_tags_by_key: [("sub|skin".to_string(), vec!["fav".to_string()]), ("|gone".into(), vec!["fav".into()]), ("|none".into(), vec![])].into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_round_trip_refills_defaults_and_keeps_newer_choices() {
        let t = tempfile::tempdir().unwrap();
        put(t.path(), &collect(&page(), &state()).unwrap());
        let (back, saved) = read(t.path()).unwrap().expect("an app folder");
        assert_eq!(back, page());
        let text = fs::read_to_string(t.path().join(DIR).join(SETTINGS)).unwrap();
        assert!(!text.contains("Somebody") && !text.contains("crash"), "nothing of this PC: {text}");

        // reset since, then two settings picked again
        let now = crate::app_settings(&crate::AppState { accent_color: "green".into(), show_hero_icons: false, ..Default::default() });
        let (next, mut changed) = refill(&now, &saved.settings).unwrap();
        changed.sort();
        assert_eq!(changed, ["hideSuffix", "windowOpacity"]);
        assert_eq!((next.accent_color.as_str(), next.window_opacity, next.hide_suffix, next.show_hero_icons), ("green", 80, false, false));
        assert!(refill(&next, &saved.settings).unwrap().1.is_empty(), "a second restore changes nothing");
    }

    #[test]
    fn a_missing_mods_folder_has_no_mods_and_an_unreadable_one_is_an_error() {
        let t = tempfile::tempdir().unwrap();
        assert_eq!(mods_here(&t.path().join("~mods")), Ok(vec![]));
        assert!(mods_here(Path::new("bad\0name")).is_err());
    }

    #[test]
    fn a_restore_leaves_the_launcher_and_the_safety_settings() {
        let then = crate::AppState { launcher_type: "epic".into(), bypass_game_running_lock: true, allow_mod_overwrite: true, galacta_mode: true, hide_suffix: false, ..Default::default() };
        let saved = object(&crate::app_settings(&then)).unwrap();
        assert_eq!(refill(&crate::app_settings(&Default::default()), &saved).unwrap().1, ["hideSuffix"]);
    }

    #[test]
    fn a_setting_of_another_version_is_left_alone() {
        let now = crate::app_settings(&Default::default());
        let default = now.accent_color.clone();
        let saved = json!({ "accentColor": "blue", "aLaterSetting": 5, "hideSuffix": "yes" });
        let (next, changed) = refill(&now, saved.as_object().unwrap()).unwrap();
        assert_ne!(default, "blue");
        assert_eq!((changed, next.hide_suffix), (vec!["accentColor".to_string()], true));
    }

    #[test]
    fn a_restore_cannot_follow_a_switch_to_another_install() {
        let a = Path::new("C:/Steam/~mods");
        assert!(crate::xtra_snapshot::check_install(Path::new("c:/steam/~mods/"), a).is_ok());
        assert!(crate::xtra_snapshot::check_install(Path::new("D:/Epic/~mods"), a).is_err());
    }

    #[test]
    fn tags_go_back_only_to_mods_here_without_any() {
        let t = tempfile::tempdir().unwrap();
        put(t.path(), &collect(&page(), &state()).unwrap());
        let (_, saved) = read(t.path()).unwrap().expect("an app folder");
        let root = PathBuf::from("C:/Mods");
        let here = [root.join("Sub/Skin_9999999_P.pak"), root.join("Other_P.pak")];
        let mut s = crate::AppState { game_path: root.clone(), ..Default::default() };
        assert!(retag(&mut s, &saved, &here, |_| Err(std::io::Error::other("full"))).is_err());
        assert!(s.mod_tags_by_key.is_empty() && s.custom_tag_catalog.is_empty(), "a failed save leaves them as they were");
        assert_eq!(retag(&mut s, &saved, &here, |_| Ok(())).unwrap(), 1);
        assert_eq!(s.mod_tags_by_key, [("sub|skin".to_string(), vec!["fav".to_string()])].into());
        assert_eq!(s.custom_tag_catalog, ["fav", "old"], "an empty tag list comes back whole");

        let mut s = crate::AppState { game_path: root, custom_tag_catalog: vec!["new".into()], mod_tags_by_key: [("sub|skin".to_string(), vec!["new".to_string()])].into(), ..Default::default() };
        assert_eq!(retag(&mut s, &saved, &here, |_| panic!("nothing to save")).unwrap(), 0);
        assert_eq!(s.mod_tags_by_key["sub|skin"], ["new"], "newer tags stay");
        assert_eq!(s.custom_tag_catalog, ["new"]);
    }

    #[test]
    fn a_damaged_app_folder_is_an_error_and_none_is_an_older_backup() {
        let t = tempfile::tempdir().unwrap();
        assert!(read(t.path()).unwrap().is_none());
        let good = collect(&page(), &state()).unwrap();
        assert_eq!(good.len(), 2);
        for (name, _) in &good {
            for bad in [&b"{\"repakxtra.lo"[..], b"[]", b"{\"other.key\":\"x\"}", b"\xff\xfe"] {
                put(t.path(), &good);
                fs::write(t.path().join(DIR).join(name), bad).unwrap();
                assert!(read(t.path()).is_err(), "{name}: {bad:?}");
            }
            put(t.path(), &good);
            fs::remove_file(t.path().join(DIR).join(name)).unwrap();
            assert!(read(t.path()).is_err(), "{name} missing");
        }
        assert!(collect(&json!({ "other.key": "x" }), &state()).is_err() && collect(&json!({ "repakxtra.a": 1 }), &state()).is_err());
    }
}
