//! repakxtra: the game's installs on this PC and which one is likely played; the first run and Setup offer a pick when there are several

use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

const PAKS: &str = r"MarvelGame\Marvel\Content\Paks";

/// Adds a Paks folder that is there, once: Steam can list a library twice, and a junction can be a second way to it.
pub fn add(found: &mut Vec<(PathBuf, &'static str)>, paks: PathBuf, launcher: &'static str) {
    if paks.is_dir() && !found.iter().any(|(p, _)| same(p, &paks)) {
        found.push((paks, launcher));
    }
}

/// One folder, whatever its spelling (slashes, case, a junction).
pub fn same(a: &Path, b: &Path) -> bool {
    let text = |p: &Path| p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase();
    text(a) == text(b) || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// Where the Epic launcher keeps its manifests, or the sandbox's fake ones.
#[cfg(windows)]
pub fn epic_manifests() -> PathBuf {
    #[cfg(debug_assertions)]
    if std::env::var_os("REPAKXTRA_SANDBOX_GAME").is_some() {
        return std::env::var_os("REPAKXTRA_SANDBOX_INSTALLS").map(|root| PathBuf::from(root).join("EpicManifests")).unwrap_or_default();
    }
    let data = std::env::var_os("ProgramData").map_or_else(|| PathBuf::from(r"C:\ProgramData"), PathBuf::from);
    data.join(r"Epic\EpicGamesLauncher\Data\Manifests")
}

fn files_of(dir: &Path, kind: &'static str) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(dir).into_iter().flatten().flatten().map(|entry| entry.path()).filter(move |p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(kind)))
}

fn read_json(path: &Path) -> Option<serde_json::Value> {
    serde_json::from_str(fs::read_to_string(path).ok()?.trim_start_matches('\u{feff}')).ok()
}

/// The Paks folder of an install folder named in one of Epic's records.
fn paks_in(install: &serde_json::Value) -> Option<PathBuf> {
    install.as_str().map(PathBuf::from).filter(|p| p.is_absolute()).map(|at| at.join(PAKS))
}

/// Each Epic game or add-on has a JSON .item manifest: the Paks folder it would have, and the manifest. Unreadable ones are skipped.
fn epic_items(manifests: &Path) -> impl Iterator<Item = (PathBuf, serde_json::Value)> {
    files_of(manifests, "item").filter_map(|path| {
        let json = read_json(&path)?;
        Some((paks_in(&json["InstallLocation"])?, json))
    })
}

/// Epic installs in the .item manifests; gone folders are skipped
pub fn epic(manifests: &Path, found: &mut Vec<(PathBuf, &'static str)>) {
    for (paks, _) in epic_items(manifests) {
        add(found, paks, "epic");
    }
}

/// Epic installs in newer launchers' records: an .egi file each, or one log where an install's last line is its state.
#[cfg(windows)]
fn epic_newer(epic: &Path, local: &Path, found: &mut Vec<(PathBuf, &'static str)>) {
    for helper in ["EpicOnlineServicesShared", "EpicOnlineServices"] {
        for path in files_of(&epic.join(helper).join(r"InstallHelper\InstalledItems"), "egi") {
            if let Some(paks) = read_json(&path).and_then(|json| paks_in(&json["v4"]["dir"])).filter(|paks| has_game(paks)) {
                add(found, paks, "epic");
            }
        }
    }
    let log = fs::read(local.join(r"com.epicgames.eglv2\installations.jsonl")).unwrap_or_default();
    let mut last = std::collections::BTreeMap::new();
    for record in log.split(|&b| b == b'\n').filter_map(|line| serde_json::from_slice::<serde_json::Value>(line).ok()) {
        if let Some(id) = record["installationId"].as_str() {
            last.insert(id.to_owned(), record);
        }
    }
    for paks in last.values().filter(|record| record["deleted"] != true).filter_map(|record| paks_in(&record["dir"])).filter(|paks| has_game(paks)) {
        add(found, paks, "epic");
    }
}

/// Every Epic install, whichever launcher version recorded it.
#[cfg(windows)]
pub fn epic_installs(found: &mut Vec<(PathBuf, &'static str)>) {
    epic(&epic_manifests(), found);
    #[cfg(debug_assertions)]
    if std::env::var_os("REPAKXTRA_SANDBOX_GAME").is_some() {
        return;
    }
    found.retain(|(paks, launcher)| *launcher != "epic" || has_game(paks)); // .item manifests outlive the game
    let data = std::env::var_os("ProgramData").map_or_else(|| PathBuf::from(r"C:\ProgramData"), PathBuf::from);
    epic_newer(&data.join("Epic"), &dirs::data_local_dir().unwrap_or_default(), found);
}

#[cfg(windows)]
fn epic_app(space: &str, item: &str, app: &str) -> String {
    format!("com.epicgames.launcher://apps/{space}%3A{item}%3A{app}?action=launch&silent=true")
}

/// The link that has Epic start the game: started any other way, the game gets no Epic sign-in and its login fails with error code 10.
#[cfg(windows)]
fn epic_link(manifests: &Path, selected: &Path) -> Option<String> {
    epic_items(manifests).filter(|(paks, _)| paks.is_dir() && same(paks, selected)).find_map(|(_, json)| {
        let text = |key: &str| json[key].as_str().filter(|v| !v.is_empty());
        text("LaunchExecutable")?; // an add-on shares the game's folder and has nothing to start
        let id = |key: &str| text(key).filter(|v| v.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)));
        Some(epic_app(id("CatalogNamespace")?, id("CatalogItemId")?, id("AppName")?))
    })
}

/// Whether the game is in the install of this Paks folder: mods keep a folder there after the game moved or was uninstalled.
#[cfg(windows)]
fn has_game(paks: &Path) -> bool {
    let in_install = |paks: &Path| {
        paks.ancestors().nth(4).is_some_and(|install| {
            ["MarvelRivals_Launcher.exe", r"MarvelGame\Marvel\Binaries\Win64\Marvel-Win64-Shipping.exe"].iter().any(|exe| install.join(exe).is_file())
        })
    };
    // a junction can lead to the Paks folder from a path with no game above it, or away from the install
    in_install(paks) || paks.canonicalize().is_ok_and(|real| in_install(&real))
}

/// Why Epic would start another copy than the selected one. A folder in no record passes: Epic has moved its records before.
#[cfg(windows)]
fn epic_mismatch(epic: &[(PathBuf, &'static str)], all: &[(PathBuf, &'static str)], selected: &Path) -> Option<String> {
    if epic.iter().any(|(paks, _)| same(paks, selected)) {
        return None;
    }
    if let Some((_, launcher)) = all.iter().find(|(paks, _)| same(paks, selected)) {
        let name = if *launcher == "steam" { "Steam" } else { "Loading Bay" };
        let or = if epic.is_empty() { "" } else { ", or your Epic Games install under Mods folder" };
        return Some(format!("Epic Games is the chosen launcher, but the mods folder is in your {name} install. Choose {name} under Launcher in Settings{or}."));
    }
    let (paks, _) = epic.first()?;
    let install = paks.ancestors().nth(4).unwrap_or(paks);
    Some(format!("Epic Games starts the copy in {}, but the mods folder is in another one. Check Mods folder in Settings.", install.display()))
}

/// The link that starts the selected copy, by the game's own catalog IDs when no manifest holds them.
#[cfg(windows)]
pub fn epic_start(selected: &Path) -> Result<String, String> {
    use winreg::{enums::HKEY_CLASSES_ROOT, RegKey};
    if !has_game(selected) {
        return Err("Marvel Rivals is not in the install the mods folder belongs to. Check Mods folder in Settings.".into());
    }
    if RegKey::predef(HKEY_CLASSES_ROOT).open_subkey(r"com.epicgames.launcher\shell\open\command").is_err() {
        return Err("The Epic Games Launcher was not found on this PC. Install it, or check Launcher in Settings.".into());
    }
    if let Some(link) = epic_link(&epic_manifests(), selected) {
        return Ok(link);
    }
    let mut epic = Vec::new();
    epic_installs(&mut epic);
    match epic_mismatch(&epic, &crate::utils::find_marvel_rivals(), selected) {
        Some(why) => Err(why),
        None => Ok(epic_app("38e211ced4e448a5a653a8d1e13fef18", "27556e7cd968479daee8cc7bd77aebdd", "575efd0b5dd54429b035ffc8fe2d36d0")),
    }
}

/// Loading Bay installs sit under Loading Bay Games on each drive; shortcut: other library names are not found, so read its config if used
pub fn loading_bay(roots: impl Iterator<Item = PathBuf>, found: &mut Vec<(PathBuf, &'static str)>) {
    for root in roots {
        add(found, root.join(r"Loading Bay Games\Marvel Rivals").join(PAKS), "loadingbay");
    }
}

/// Whether a folder in Paks holds a mod: the loader and the built-in mods, which Setup puts in, are not the player's.
fn holds_mods(dir: &Path) -> bool {
    fs::read_dir(dir).is_ok_and(|rd| rd.flatten().any(|e| e.file_name() != crate::xtra_builtins::FOLDER && !crate::xtra_setup::is_managed_loader(&e.path())))
}

/// which install is likely played, with the reason; None when the evidence does not single one out
pub fn recommend_install(installs: &[PathBuf]) -> Option<(usize, &'static str)> {
    let signals: Vec<(bool, Option<SystemTime>)> = installs
        .iter()
        .map(|paks| {
            let entries: Vec<_> = fs::read_dir(paks).map(|rd| rd.flatten().collect()).unwrap_or_default();
            // shortcut: assumes the game ships no subfolders in Paks, so any non-empty subfolder is a mods folder
            let has_mods = entries.iter().any(|e| e.path().is_dir() && holds_mods(&e.path()));
            let newest_pak = entries
                .iter()
                .filter(|e| e.path().extension().is_some_and(|x| x == "pak"))
                .filter_map(|e| e.metadata().and_then(|m| m.modified()).ok())
                .max();
            (has_mods, newest_pak)
        })
        .collect();
    pick_recommended(&signals)
}

/// rules: the only install with mods; else among ties, the only one whose game paks are over a day newer, since it got the latest patch
fn pick_recommended(signals: &[(bool, Option<SystemTime>)]) -> Option<(usize, &'static str)> {
    let with_mods: Vec<usize> = (0..signals.len()).filter(|&i| signals[i].0).collect();
    if with_mods.len() == 1 {
        return Some((with_mods[0], "has your mods"));
    }
    let pool: Vec<usize> = if with_mods.is_empty() { (0..signals.len()).collect() } else { with_mods };
    let best = *pool.iter().max_by_key(|&&i| signals[i].1)?;
    let best_time = signals[best].1?;
    let day = Duration::from_secs(86_400);
    let clear_winner = pool.iter().filter(|&&i| i != best).all(|&i| match signals[i].1 {
        Some(t) => best_time.duration_since(t).is_ok_and(|d| d > day),
        None => true,
    });
    clear_winner.then_some((best, "most recently updated"))
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Install {
    /// Its Paks folder: what auto_detect_game_path takes as the pick
    paks: String,
    launcher: &'static str,
    /// Why it is the recommended one, on at most one of several
    reason: Option<&'static str>,
    /// The saved mods folder is in it
    current: bool,
}

/// The installs for the picker, the recommended one first. `saved`: the mods folder in use ("" for none).
fn listed(installs: Vec<(PathBuf, &'static str)>, saved: &Path) -> Vec<Install> {
    let paths: Vec<PathBuf> = installs.iter().map(|(p, _)| p.clone()).collect();
    let rec = if paths.len() > 1 { recommend_install(&paths) } else { None };
    let mut out: Vec<Install> = installs
        .into_iter()
        .enumerate()
        .map(|(i, (p, launcher))| Install {
            current: saved.ancestors().any(|a| !a.as_os_str().is_empty() && same(a, &p)),
            paks: p.to_string_lossy().into_owned(),
            launcher,
            reason: rec.filter(|(r, _)| *r == i).map(|(_, why)| why),
        })
        .collect();
    out.sort_by_key(|i| i.reason.is_none());
    out
}

/// Every install found, for First run and Setup.
#[tauri::command]
pub async fn xtra_game_installs(state: tauri::State<'_, Arc<Mutex<crate::AppState>>>) -> Result<Vec<Install>, String> {
    let saved = state.lock().unwrap().game_path.clone();
    tauri::async_runtime::spawn_blocking(move || listed(crate::utils::find_marvel_rivals(), &saved)).await.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_by_mods_then_clear_update_gap() {
        let now = SystemTime::now();
        let old = now - Duration::from_secs(3 * 86_400);
        let recent = now - Duration::from_secs(3_600);
        // only install with mods wins even if older
        assert_eq!(pick_recommended(&[(false, Some(now)), (true, Some(old))]), Some((1, "has your mods")));
        // no mods: clearly newer paks win; empty/fake install loses
        assert_eq!(pick_recommended(&[(false, Some(old)), (false, Some(now))]), Some((1, "most recently updated")));
        assert_eq!(pick_recommended(&[(false, None), (false, Some(old))]), Some((1, "most recently updated")));
        // both patched the same day: no confident pick
        assert_eq!(pick_recommended(&[(false, Some(recent)), (false, Some(now))]), None);
        // both have mods and same patch: no pick
        assert_eq!(pick_recommended(&[(true, Some(now)), (true, Some(recent))]), None);
        // nothing to go on
        assert_eq!(pick_recommended(&[(false, None), (false, None)]), None);
    }

    fn install(at: &Path) -> PathBuf {
        let paks = at.join(PAKS);
        fs::create_dir_all(&paks).unwrap();
        paks
    }

    #[cfg(windows)]
    fn playable(at: &Path) -> PathBuf {
        let paks = install(at);
        fs::write(at.join("MarvelRivals_Launcher.exe"), b"").unwrap();
        paks
    }

    #[test]
    fn epic_manifests_are_read_and_broken_ones_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let manifests = dir.path().join("Manifests");
        fs::create_dir_all(&manifests).unwrap();
        let paks = install(&dir.path().join("Epic Games").join("MarvelRivals"));
        install(&dir.path().join("other"));
        let item = |name: &str, bytes: &[u8]| fs::write(manifests.join(name), bytes).unwrap();
        let of = |p: &Path| serde_json::json!({ "DisplayName": "x", "InstallLocation": p.to_string_lossy() }).to_string();
        item("cut.item", b"{ \"InstallLocation\": \"C:\\\\Gam");
        item("empty.item", b"");
        item("binary.item", &[0xff, 0xfe, 0x00, 0x7b]);
        item("list.item", b"[1, 2]");
        item("number.item", b"{ \"InstallLocation\": 5 }");
        item("none.item", b"{ \"DisplayName\": \"x\" }");
        item("blank.item", b"{ \"InstallLocation\": \"\" }");
        item("relative.item", b"{ \"InstallLocation\": \"MarvelRivals\" }");
        item("gone.item", of(&dir.path().join("uninstalled")).as_bytes());
        item("game.json", of(&dir.path().join("other")).as_bytes());
        fs::create_dir_all(manifests.join("folder.item")).unwrap();
        let mut found = Vec::new();
        epic(&manifests, &mut found);
        assert!(found.is_empty(), "{found:?}");
        // a real one, as Epic writes it (a BOM too), and a second manifest naming the same folder another way
        item("rivals.item", format!("\u{feff}{}", of(&dir.path().join("Epic Games").join("MarvelRivals"))).as_bytes());
        item("twin.item", of(Path::new(&dir.path().join("Epic Games").join("marvelrivals").to_string_lossy().replace('\\', "/"))).as_bytes());
        epic(&manifests, &mut found);
        assert_eq!(found.len(), 1);
        assert!(same(&found[0].0, &paks) && found[0].1 == "epic");
        epic(&dir.path().join("no launcher here"), &mut found);
        assert_eq!(found.len(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn the_epic_link_names_the_game_and_not_its_add_ons_or_other_games() {
        let dir = tempfile::tempdir().unwrap();
        let manifests = dir.path().join("Manifests");
        fs::create_dir_all(&manifests).unwrap();
        let game = dir.path().join("MarvelRivals");
        install(&game);
        let item = |name: &str, at: &Path, exe: &str, app: &str| {
            let json = serde_json::json!({ "InstallLocation": at.to_string_lossy(), "LaunchExecutable": exe, "CatalogNamespace": "fn", "CatalogItemId": "4fe7", "AppName": app });
            fs::write(manifests.join(name), json.to_string()).unwrap();
        };
        item("a-other.item", &dir.path().join("Fortnite"), "Fortnite.exe", "Fortnite");
        item("b-addon.item", &game, "", "AddOn");
        item("c-odd.item", &game, "MarvelRivals_Launcher.exe", "x&calc");
        let paks = game.join(PAKS);
        assert_eq!(epic_link(&manifests, &paks), None);
        item("d-game.item", &game, "MarvelRivals_Launcher.exe", "Rivals_1.0");
        assert_eq!(epic_link(&manifests, &install(&dir.path().join("Steam"))), None);
        assert_eq!(epic_link(&manifests, &paks).as_deref(), Some("com.epicgames.launcher://apps/fn%3A4fe7%3ARivals_1.0?action=launch&silent=true"));
        assert_eq!(epic_link(&dir.path().join("no launcher here"), &paks), None);
    }

    #[cfg(windows)]
    #[test]
    fn installs_in_the_newer_epic_records_are_found() {
        let dir = tempfile::tempdir().unwrap();
        let (data, local) = (dir.path().join("Epic"), dir.path().join("Local"));
        let found = || {
            let mut found = Vec::new();
            epic_newer(&data, &local, &mut found);
            found
        };
        assert!(found().is_empty(), "no Epic launcher");

        let helper = playable(&dir.path().join("Epic Games").join("MarvelRivalsjKtnW"));
        let items = data.join(r"EpicOnlineServicesShared\InstallHelper\InstalledItems");
        fs::create_dir_all(&items).unwrap();
        let egi = |at: &Path| serde_json::json!({ "v4": { "state": "Installed", "dir": at.to_string_lossy(), "manifestData": {} } }).to_string();
        fs::write(items.join("cut.egi"), b"{ \"v4\": { \"dir\": \"C:\\Gam").unwrap();
        fs::write(items.join("other.egi"), b"{ \"v5\": {} }").unwrap();
        fs::write(items.join("gone.egi"), egi(&dir.path().join("uninstalled"))).unwrap();
        let left = install(&dir.path().join("Left behind"));
        fs::create_dir_all(left.join("~mods")).unwrap();
        fs::write(items.join("left.egi"), egi(&dir.path().join("Left behind"))).unwrap();
        assert!(found().is_empty(), "nothing readable names an install that still has the game");
        fs::write(items.join("rivals.egi"), egi(&dir.path().join("Epic Games").join("MarvelRivalsjKtnW"))).unwrap();
        assert_eq!(found(), [(helper.clone(), "epic")]);

        let moved = playable(&dir.path().join("User").join("MarvelRivals"));
        let old = playable(&dir.path().join("User").join("Old"));
        let line = |id: &str, at: &str, rest: serde_json::Value| {
            let mut record = serde_json::json!({ "installationId": id, "dir": dir.path().join("User").join(at).to_string_lossy() });
            record.as_object_mut().unwrap().extend(rest.as_object().unwrap().clone());
            record.to_string()
        };
        let log = [
            r#"{"version":1,"entries":0}"#.to_string(),
            line("A", "Old", serde_json::json!({ "complete": true })),
            line("B", "MarvelRivals", serde_json::json!({ "complete": false })),
            "{ \"installationId\": \"B\", \"dir".to_string(),
            line("B", "MarvelRivals", serde_json::json!({ "complete": true })),
            line("A", "Old", serde_json::json!({ "deleted": true })),
        ];
        fs::create_dir_all(local.join("com.epicgames.eglv2")).unwrap();
        fs::write(local.join(r"com.epicgames.eglv2\installations.jsonl"), log.join("\r\n")).unwrap();
        assert_eq!(found(), [(helper, "epic"), (moved, "epic")]);
        // Epic writes an installed game as incomplete while it changes it
        fs::write(local.join(r"com.epicgames.eglv2\installations.jsonl"), log[..5].join("\n") + "\n" + &log[2]).unwrap();
        assert_eq!(found().len(), 3, "the last line of each: A complete, B incomplete");
        assert!(old.is_dir(), "left out for its last line, not for a missing folder");
    }

    #[cfg(windows)]
    #[test]
    fn epic_starts_the_selected_copy_and_refuses_only_one_known_to_be_another() {
        let dir = tempfile::tempdir().unwrap();
        let epic = (install(&dir.path().join("Epic")), "epic");
        let steam = (install(&dir.path().join("Steam")), "steam");
        let by_hand = install(&dir.path().join("By hand"));
        let all = [steam.clone(), epic.clone()];
        assert_eq!(epic_mismatch(&all[1..], &all, &epic.0), None);
        assert!(epic_mismatch(&all[1..], &all, &steam.0).unwrap().contains("Choose Steam"));
        assert!(epic_mismatch(&all[1..], &all, &steam.0).unwrap().contains("or your Epic Games install"));
        assert!(!epic_mismatch(&[], &all[..1], &steam.0).unwrap().contains("or your Epic Games install"));
        assert!(epic_mismatch(&all[1..], &all, &by_hand).unwrap().contains(&*dir.path().join("Epic").to_string_lossy()));
        // no record of an Epic install anywhere: the launcher keeps it somewhere new, so the player's choice stands
        assert_eq!(epic_mismatch(&[], &all[..1], &by_hand), None);
        // one folder both launchers use is listed once, as Steam's
        assert_eq!(epic_mismatch(&[(steam.0.clone(), "epic")], &all[..1], &steam.0), None);
    }

    #[cfg(windows)]
    #[test]
    fn a_folder_without_the_game_is_never_started() {
        let dir = tempfile::tempdir().unwrap();
        let paks = install(&dir.path().join("Left behind"));
        fs::create_dir_all(paks.join("~mods")).unwrap();
        assert!(!has_game(&paks) && !has_game(Path::new(r"D:\My mods")));
        assert!(epic_start(&paks).unwrap_err().contains("is not in the install"));
        fs::write(dir.path().join("Left behind").join("MarvelRivals_Launcher.exe"), b"").unwrap();
        assert!(has_game(&paks));
        let other = install(&dir.path().join("No launcher file"));
        let bin = dir.path().join("No launcher file").join(r"MarvelGame\Marvel\Binaries\Win64");
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join("Marvel-Win64-Shipping.exe"), b"").unwrap();
        assert!(has_game(&other));
        let link = dir.path().join("Mods link");
        let made = crate::hidden_command("cmd").args(["/C", "mklink", "/J"]).arg(&link).arg(&paks).output().unwrap();
        assert!(made.status.success(), "mklink /J failed: {}", String::from_utf8_lossy(&made.stderr));
        assert!(has_game(&link), "a junction to the Paks folder");
    }

    #[test]
    fn installs_are_listed_recommended_first_and_the_saved_one_marked() {
        let dir = tempfile::tempdir().unwrap();
        let steam = install(&dir.path().join("steam"));
        let mut found = Vec::new();
        add(&mut found, steam.clone(), "steam");
        add(&mut found, PathBuf::from(steam.to_string_lossy().to_uppercase().replace('\\', "/")), "steam");
        add(&mut found, dir.path().join("gone").join(PAKS), "steam");
        loading_bay([dir.path().join("no drive"), dir.path().to_path_buf()].into_iter(), &mut found);
        assert_eq!(found.len(), 1, "once, and only what is there");
        assert_eq!(listed(found.clone(), Path::new(""))[0].reason, None, "one install: nothing to recommend");

        let bay = install(&dir.path().join("Loading Bay Games").join("Marvel Rivals"));
        loading_bay([dir.path().to_path_buf()].into_iter(), &mut found);
        assert_eq!(found[1], (bay.clone(), "loadingbay"));
        fs::create_dir_all(bay.join("~mods")).unwrap();
        fs::create_dir_all(steam.join("~mods")).unwrap();
        assert!(listed(found.clone(), Path::new("")).iter().all(|i| i.reason.is_none() && !i.current), "empty mods folders say nothing");
        fs::write(bay.join("~mods").join("Skin_9999999_P.pak"), b"x").unwrap();
        let l = listed(found.clone(), &steam.join("~mods"));
        assert_eq!((l[0].launcher, l[0].reason, l[0].current), ("loadingbay", Some("has your mods"), false));
        assert_eq!((l[1].launcher, l[1].reason, l[1].current), ("steam", None, true));
        // what Setup puts in an install is not a mod of the player's
        for ending in ["bak_repak", "utoc", "ucas"] {
            fs::write(steam.join("~mods").join(format!("{}.{ending}", crate::xtra_setup::GALACTA_STEM)), b"x").unwrap();
        }
        fs::create_dir_all(steam.join("~mods").join(crate::xtra_builtins::FOLDER)).unwrap();
        assert_eq!(listed(found.clone(), Path::new(""))[0].reason, Some("has your mods"), "still only the other one has mods");
        // a mods folder anywhere else is in none of them, one deeper in an install is
        assert!(listed(found.clone(), &dir.path().join("My mods")).iter().all(|i| !i.current));
        assert!(listed(found, &bay.join("~mods").join("sub"))[0].current);
    }

    #[cfg(windows)]
    #[test]
    fn a_junction_to_a_listed_paks_folder_adds_nothing() {
        let t = tempfile::tempdir().unwrap();
        let library = t.path().join("Steam");
        fs::create_dir_all(library.join("Paks")).unwrap();
        let link = t.path().join("Link");
        let made = crate::hidden_command("cmd").args(["/C", "mklink", "/J"]).arg(&link).arg(&library).output().unwrap();
        assert!(made.status.success(), "mklink /J failed: {}", String::from_utf8_lossy(&made.stderr));
        let mut found = Vec::new();
        add(&mut found, library.join("Paks"), "steam");
        add(&mut found, link.join("Paks"), "steam");
        assert_eq!(found.len(), 1, "one library listed twice, once through a junction, is one install");
    }
}
