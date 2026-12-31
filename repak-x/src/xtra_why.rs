//! repakxtra: finds, from files alone, what keeps one mod from showing in game. The mod and game folder are checked first (instant), then every enabled
//! mod's file list (slow) The frontend adds the Broken, May crash and Ban risk badges, so the dialog shows the first answers while the second pass runs

use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::State;
use walkdir::WalkDir;

#[derive(Serialize, Debug, PartialEq)]
pub struct Finding {
    /// "problem" (keeps it from loading or showing), "info" (worth knowing), "ok"
    level: &'static str,
    title: String,
    detail: String,
    /// the one-click fix the dialog offers: "turn_on" (the Library's switch), "setup" (opens Setup) or "load_on_top"
    #[serde(skip_serializing_if = "Option::is_none")]
    action: Option<&'static str>,
    /// load_on_top: the priority that puts it above every mod that wins over it or ties with it
    #[serde(skip_serializing_if = "Option::is_none")]
    priority: Option<usize>,
}

fn f(level: &'static str, title: impl Into<String>, detail: impl Into<String>) -> Finding {
    Finding { level, title: title.into(), detail: detail.into(), action: None, priority: None }
}

impl Finding {
    fn act(mut self, action: &'static str) -> Self {
        self.action = Some(action);
        self
    }
}

/// load order rank: a leading ! marks Special, then the priority, since a higher one loads later and wins
/// Only two mods with the same ! state, both numbered, have an order the app sets (xtra_conflicts::ordered)
fn rank(path: &Path) -> crate::xtra_conflicts::Rank {
    crate::xtra_conflicts::rank_of(path)
}

fn name(path: &Path) -> String {
    crate::xtra_bundle::stem_of(path)
}

/// The checks that need only this mod's own files. `on`: not switched off (.bak_repak).
fn own_checks(path: &Path, mods_dir: &Path) -> Vec<Finding> {
    let mut out = Vec::new();
    let pak = crate::xtra_bundle::companion(path, "pak");
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("bak_repak")) {
        out.push(f("problem", "It is switched off", "The game loads it from the next launch once it is on.").act("turn_on"));
    }
    let (utoc, ucas) = (pak.with_extension("utoc").is_file(), pak.with_extension("ucas").is_file());
    if utoc != ucas {
        let (has, lacks) = if utoc { (".utoc", ".ucas") } else { (".ucas", ".utoc") };
        out.push(f("problem", format!("Its {lacks} file is missing"), format!("It has a {has} but no {lacks} beside it, so the game skips it. Install it again from the original download.")));
    }
    let stem = name(&pak);
    if !stem.to_ascii_lowercase().ends_with("_p") {
        out.push(f("problem", "Its name does not end in _P", "The game only lets mods replace its files when the name ends in _P. Rename it (or change its priority, which adds one), then restart the game."));
    }
    let in_game = crate::xtra_broken::paks_dir(mods_dir).is_some_and(|paks| path.starts_with(&paks));
    if !in_game {
        out.push(f("problem", "Your mods folder is outside the game", format!("The game loads mods from Marvel Rivals\\MarvelGame\\Marvel\\Content\\Paks\\~mods. Yours is {}. Change it in Settings.", mods_dir.display())));
    }
    out
}

/// enabled mods that win, tie, or sit in an order the app does not set on a shared file, each with a Load on top fix
/// Load on top goes above the highest mod that wins or ties, and it never adds or removes a ! (Special)
/// Only a number that beats every winner is offered, older mods whose numbers wrap included. With none left, the other mod has to come down
fn overrides(path: &Path, mine: &HashSet<String>, others: &[(PathBuf, HashSet<String>)]) -> Vec<Finding> {
    use std::cmp::Ordering::*;
    let a = rank(path);
    let mut out = Vec::new();
    let mut top = None;
    for (other, keys) in others {
        let shared = mine.intersection(keys).count();
        if shared == 0 {
            continue;
        }
        let what = format!("{shared} of its {} files", mine.len());
        let b = rank(other);
        let highest = above(crate::xtra_conflicts::mount(b.1)).is_none();
        let (la, lb) = (crate::xtra_conflicts::rank_label(a), crate::xtra_conflicts::rank_label(b));
        match crate::xtra_conflicts::ordered(b, a) {
            Some(Greater) => out.push(f("problem", format!("{} wins over it", name(other)),
                format!("{} replaces {what} at a higher priority ({lb} against {la}), so the game shows that mod's versions. Turn one off or {}.", name(other),
                    if highest { "give that one a lower priority" } else { "give this one a higher priority" }))),
            Some(Equal) => out.push(f("problem", format!("It clashes with {}", name(other)),
                format!("Both replace {what} at the same priority, so only one of them shows. Turn one off or give {}.",
                    if highest { "the other one a lower priority" } else { "the one you want a higher priority" }))),
            Some(Less) => {} // this one wins
            None => out.push(f("info", format!("It shares files with {}", name(other)),
                format!("Both replace {what}. A Special (!) or unranked mod loads in an order the app does not set, so the one you want may lose. Turn one off to be sure."))),
        }
        if matches!(crate::xtra_conflicts::ordered(b, a), Some(Greater | Equal)) {
            top = top.max(Some(crate::xtra_conflicts::mount(b.1)));
        }
    }
    if let Some(priority) = top.and_then(above) {
        for x in out.iter_mut().filter(|x| x.level == "problem") {
            x.action = Some("load_on_top");
            x.priority = Some(priority);
        }
    }
    out
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Hidden {
    hidden: String,
    winner: String,
    /// the shared files, in the hidden mod's own spelling
    files: Vec<String>,
}

/// every pair where a higher priority mod hides another, counting only pairs whose order the app sets
fn hidden_pairs(mods: &[(PathBuf, Arc<Vec<String>>)]) -> Vec<Hidden> {
    let ranks: Vec<_> = mods.iter().map(|(p, _)| rank(p)).collect();
    let mut owners: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, (_, files)) in mods.iter().enumerate() {
        for k in keys(files) {
            owners.entry(k).or_default().push(i);
        }
    }
    let mut pairs: BTreeMap<(usize, usize), HashSet<&str>> = BTreeMap::new(); // (hidden, winner) -> shared keys
    for (k, list) in owners.iter().filter(|(_, l)| l.len() > 1) {
        for &a in list {
            for &b in list {
                if crate::xtra_conflicts::ordered(ranks[b], ranks[a]).is_some_and(|o| o.is_gt()) {
                    pairs.entry((a, b)).or_default().insert(k.as_str());
                }
            }
        }
    }
    pairs.into_iter().map(|((a, b), shared)| {
        let mut files: Vec<String> = mods[a].1.iter().filter(|f| shared.contains(crate::xtra_conflicts::asset_key(f).as_str())).cloned().collect();
        files.sort();
        files.dedup();
        Hidden { hidden: mods[a].0.to_string_lossy().into(), winner: mods[b].0.to_string_lossy().into(), files }
    }).collect()
}

/// Every enabled mod's file list (cached by size and date, as the conflict check does).
fn enabled(mods_dir: &Path) -> Vec<(PathBuf, Arc<Vec<String>>)> {
    WalkDir::new(mods_dir).into_iter().filter_entry(crate::xtra_bundle::library_walk).filter_map(Result::ok)
        .map(|e| e.into_path())
        .filter(|p| p.extension().is_some_and(|e| e == "pak") && !crate::xtra_builtins::is_own(p) && !crate::xtra_setup::is_managed_loader(p))
        // a .utoc without its .ucas (or the reverse) is skipped by the game, so it wins over nothing
        .filter(|p| p.with_extension("utoc").is_file() == p.with_extension("ucas").is_file())
        .filter_map(|p| Some((p.clone(), files_of(&p)?)))
        .collect()
}

fn files_of(pak: &Path) -> Option<Arc<Vec<String>>> {
    let utoc = pak.with_extension("utoc");
    let iostore = utoc.exists();
    let files = crate::xtra_conflicts::files_cached(pak, iostore.then_some(utoc.as_path()), || Ok(crate::xtra_crash::mod_files(pak))).ok()?;
    Some(if iostore { Arc::new(crate::xtra_conflicts::with_loose(files.to_vec(), &pak_list(pak)?)) } else { files })
}

/// The .pak's own list, a container beside it or not.
fn pak_list(pak: &Path) -> Option<Arc<Vec<String>>> {
    crate::xtra_conflicts::files_cached(pak, None, || crate::xtra_details_direct::pak_names(pak)).ok()
}

fn keys(files: &[String]) -> HashSet<String> {
    files.iter().map(|f| crate::xtra_conflicts::asset_key(f)).filter(|k| !k.ends_with("patched_files") && !k.is_empty()).collect()
}

#[tauri::command]
pub async fn xtra_why_mod(mod_path: String, state: State<'_, Arc<Mutex<crate::AppState>>>) -> Result<Vec<Finding>, String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let path = PathBuf::from(&mod_path);
        let mods_dir = state.lock().unwrap().game_path.clone();
        let mut out = own_checks(&path, &mods_dir);
        if let Some(win64) = crate::xtra_setup::win64_dir(&mods_dir) {
            match crate::xtra_setup::bypass_state(&win64).as_str() {
                "installed" | "other" => {}
                "outdated" => {
                    if !win64.join("dsound.dll").exists() { // the older one, switched off
                        out.push(f("problem", "The signature bypass is off", "No mod loads without it. Turn it on in Setup.").act("setup"));
                    }
                    out.push(f("info", "The signature bypass is an older version", "Mods do not load in the performance DLC launcher with it. Update it in Setup.").act("setup"));
                }
                "disabled" => out.push(f("problem", "The signature bypass is off", "No mod loads without it. Turn it on in Setup.").act("setup")),
                _ => out.push(f("problem", "The signature bypass is not installed", "No mod loads without it. Install it in Setup.").act("setup")),
            }
        }
        let details = crate::compute_mod_details(&path, &state).ok();
        if let Some(d) = &details {
            if d.mod_type.contains("Project Galacta") && !crate::xtra_setup::is_managed_loader(&path) && !crate::xtra_setup::galacta_on(&mods_dir) {
                out.push(f("problem", "It needs Project Galacta", "This is a Galacta version of a mod. Install Project Galacta or turn it on in Setup.").act("setup"));
            }
            if d.category == "Unknown" {
                let top: Vec<String> = d.files.iter().filter_map(|x| {
                    let k = crate::xtra_conflicts::asset_key(x);
                    let parts: Vec<&str> = k.split('/').filter(|s| !s.is_empty()).collect();
                    (parts.len() > 2).then(|| parts[..parts.len().min(3)].join("/"))
                }).collect::<std::collections::BTreeSet<_>>().into_iter().take(3).collect();
                out.push(f("info", "Its type is Unknown",
                    format!("Unknown only means {} could not tell what kind of mod it is from its files{}. It does not stop the mod from loading.", crate::xtra_edition::APP_NAME,
                        if top.is_empty() { String::new() } else { format!(" (they are in {})", top.join(", ")) })));
            }
        }
        if crate::is_game_process_running() {
            out.push(f("info", "The game is running", "Changes to mods load from the next game launch."));
        }
        Ok(out)
    }).await.map_err(|e| e.to_string())?
}

/// The second pass: other enabled mods that replace this one's files at a higher or the same priority.
#[tauri::command]
pub async fn xtra_why_overrides(mod_path: String, state: State<'_, Arc<Mutex<crate::AppState>>>) -> Result<Vec<Finding>, String> {
    let mods_dir = state.lock().unwrap().game_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let path = PathBuf::from(&mod_path);
        // only an enabled mod is overridden: one that is off loses to nothing, it simply does not load
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("bak_repak")) {
            return Vec::new();
        }
        let me = crate::xtra_bundle::companion(&path, "pak");
        let Some(mine) = files_of(&me) else { return Vec::new() };
        let others: Vec<_> = enabled(&mods_dir).into_iter().filter(|(p, _)| *p != me).map(|(p, f)| (p, keys(&f))).collect();
        let mut out = overrides(&path, &keys(&mine), &others);
        // a built-in keeps its name, so it gets no Load on top
        if crate::xtra_builtins::in_folder(&path) {
            out.iter_mut().for_each(|x| { x.action = None; x.priority = None });
        }
        out
    }).await.map_err(|e| e.to_string())
}

/// What Check Conflicts may claim about load order, and what it must not.
#[derive(Serialize)]
pub struct LoadOrder {
    hidden: Vec<Hidden>,
    #[serde(rename = "winAt")]
    win_at: HashMap<String, usize>,
    /// two enabled mods that share files at the same priority: a higher number orders them
    tied: Vec<(String, String)>,
    /// two enabled mods sharing a file in an order the app cannot know: a ! mod against a plain one, an unranked one, or one of the app's own files
    /// Also a cooked asset only a hybrid mod's .pak holds
    unsure: Vec<(String, String)>,
    /// what could not be read whole (a mod, or a folder): it may share anything
    unread: Vec<String>,
}

fn above(limit: u32) -> Option<usize> {
    (1..=7).find(|&n| crate::xtra_conflicts::mount(n) > limit)
}

fn winning_priorities(hidden: &[Hidden], tied: &[(String, String)]) -> HashMap<String, usize> {
    let mut limits = HashMap::new();
    let mut check = |path: &String, other: &String| {
        let limit = crate::xtra_conflicts::mount(rank(Path::new(other)).1);
        let top = limits.entry(path.clone()).or_insert(0);
        *top = limit.max(*top);
    };
    for h in hidden { check(&h.hidden, &h.winner); }
    for (a, b) in tied { check(a, b); check(b, a); }
    limits.into_iter().filter_map(|(p, limit)| Some((p, above(limit)?))).collect()
}

/// A mod's files, and apart from them the cooked assets only its .pak holds beside the container (a hybrid): loose files are in `files`.
struct Held {
    path: PathBuf,
    files: HashSet<String>,
    raw: HashSet<String>,
}

/// None when either list could not be read. An unreadable container lists as empty (mod_files), so empty counts as unread.
fn held(pak: &Path, container: impl Fn(&Path) -> Option<Arc<Vec<String>>>, pak_list: impl Fn(&Path) -> Option<Arc<Vec<String>>>) -> Option<Held> {
    let files = keys(&container(pak)?);
    if files.is_empty() {
        return None;
    }
    // every IoStore .pak holds a "chunknames" of its own, which is no game file
    let raw = if pak.with_extension("utoc").is_file() {
        keys(&pak_list(pak)?).into_iter().filter(|k| !k.ends_with("chunknames") && !files.contains(k)).collect()
    } else {
        HashSet::new()
    };
    Some(Held { path: pak.to_path_buf(), files, raw })
}

/// every two mods sharing a file, as (tied, unsure). A pair with a known order and nothing between them is in hidden_pairs and in neither
/// own marks a file the app manages, whose order is the app's own business
fn overlaps(mods: &[Held], own: impl Fn(&Path) -> bool) -> (Vec<(String, String)>, Vec<(String, String)>) {
    let mut owners: HashMap<&str, Vec<(usize, bool)>> = HashMap::new(); // key -> (mod, only in its .pak)
    for (i, m) in mods.iter().enumerate() {
        m.files.iter().for_each(|k| owners.entry(k).or_default().push((i, false)));
        m.raw.iter().for_each(|k| owners.entry(k).or_default().push((i, true)));
    }
    let mut pairs: BTreeMap<(usize, usize), bool> = BTreeMap::new(); // whether any shared file is one only a .pak holds
    for list in owners.values() {
        for (n, &(a, ra)) in list.iter().enumerate() {
            for &(b, rb) in &list[n + 1..] {
                *pairs.entry((a, b)).or_default() |= ra || rb;
            }
        }
    }
    let (mut tied, mut unsure) = (Vec::new(), Vec::new());
    for ((a, b), raw) in pairs {
        let (a, b) = (&mods[a].path, &mods[b].path);
        let pair = (a.to_string_lossy().into_owned(), b.to_string_lossy().into_owned());
        match crate::xtra_conflicts::ordered(rank(a), rank(b)) {
            Some(o) if !raw && !own(a) && !own(b) => if o.is_eq() { tied.push(pair) },
            _ => unsure.push(pair),
        }
    }
    (tied, unsure)
}

#[tauri::command]
pub async fn xtra_load_order(state: State<'_, Arc<Mutex<crate::AppState>>>) -> Result<LoadOrder, String> {
    let mods_dir = state.lock().unwrap().game_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let hidden = hidden_pairs(&enabled(&mods_dir));
        let (mut mods, mut unread) = (Vec::new(), Vec::new());
        // the app's own files and the loader too, which `enabled` leaves out: they can share a file as any mod can
        for e in WalkDir::new(&mods_dir).into_iter().filter_entry(crate::xtra_bundle::library_walk) {
            let p = match e {
                Ok(e) => e.into_path(),
                Err(e) => { unread.push(e.path().unwrap_or(&mods_dir).to_string_lossy().into_owned()); continue }
            };
            // a .utoc without its .ucas (or the reverse) is skipped by the game
            if p.extension().is_some_and(|e| e == "pak") && p.with_extension("utoc").is_file() == p.with_extension("ucas").is_file() {
                match held(&p, files_of, pak_list) {
                    Some(h) => mods.push(h),
                    None => unread.push(p.to_string_lossy().into_owned()),
                }
            }
        }
        let (tied, unsure) = overlaps(&mods, |p| crate::xtra_builtins::is_own(p) || crate::xtra_setup::is_managed_loader(p));
        let win_at = winning_priorities(&hidden, &tied);
        LoadOrder { hidden, win_at, tied, unsure, unread }
    }).await.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(keys: &[&str]) -> HashSet<String> {
        keys.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn own_problems() {
        let t = tempfile::tempdir().unwrap();
        let mods = t.path().join("Content").join("Paks").join("~mods");
        std::fs::create_dir_all(&mods).unwrap();
        let ok = mods.join("Good_9999999_P.pak");
        for ext in ["pak", "utoc", "ucas"] {
            std::fs::write(ok.with_extension(ext), "x").unwrap();
        }
        assert!(own_checks(&ok, &mods).is_empty(), "a complete mod in the game folder is fine");
        let bad = mods.join("Bad.bak_repak");
        std::fs::write(&bad, "x").unwrap();
        std::fs::write(bad.with_extension("utoc"), "x").unwrap();
        let titles: Vec<_> = own_checks(&bad, &mods).into_iter().map(|x| x.title).collect();
        assert_eq!(titles, ["It is switched off", "Its .ucas file is missing", "Its name does not end in _P"]);
        let outside = t.path().join("Elsewhere").join("A_P.pak");
        assert_eq!(own_checks(&outside, &t.path().join("Elsewhere")).len(), 1, "a custom folder outside the game");
    }

    #[test]
    fn conflict_actions_beat_all_winners_or_offer_no_number() {
        let a = "A_9999999_P.pak".to_string();
        let tied = [(a.clone(), "B_9999999_P.pak".to_string())];
        let higher = |winner: &str| Hidden { hidden: a.clone(), winner: winner.into(), files: vec![] };
        assert_eq!(winning_priorities(&[], &tied)[&a], 2);
        assert_eq!(winning_priorities(&[higher("Old_99999999_P.pak")], &tied)[&a], 3);
        assert!(!winning_priorities(&[higher("Top_18999999_P.pak")], &tied).contains_key(&a));
    }

    #[test]
    fn higher_priority_wins() {
        let clash = |other: &str| overrides(Path::new("Me_9999999_P.pak"), &set(&["a"]), &[(PathBuf::from(other), set(&["a"]))])[0].priority;
        assert_eq!(clash("Old_99999999_P.pak"), Some(3));
        assert_eq!(clash("Max_18999999_P.pak"), None);
        let mine = set(&["a", "b"]);
        let others = vec![
            (PathBuf::from("High_10299999_P.pak"), set(&["a"])),
            (PathBuf::from("Low_P.pak"), set(&["b"])),
            (PathBuf::from("Same_9999999_P.pak"), set(&["b"])),
            (PathBuf::from("Apart_10299999_P.pak"), set(&["z"])),
            (PathBuf::from("!Bang_999999999_P.pak"), set(&["a"])),
        ];
        let got: Vec<_> = overrides(Path::new("Me_9999999_P.pak"), &mine, &others).into_iter().map(|x| (x.level, x.title, x.priority)).collect();
        assert_eq!(got, [
            ("problem", "High_10299999_P wins over it".to_string(), Some(3)),
            ("info", "It shares files with Low_P".to_string(), None),
            ("problem", "It clashes with Same_9999999_P".to_string(), Some(3)),
            ("info", "It shares files with !Bang_999999999_P".to_string(), None),
        ], "Load on top goes one above the highest mod that wins, a ! or unranked one has no set order");
        let bangs = [(PathBuf::from("!Top_10299999_P.pak"), set(&["a"]))];
        let got: Vec<_> = overrides(Path::new("!Me_9999999_P.pak"), &mine, &bangs).into_iter().map(|x| (x.title, x.priority)).collect();
        assert_eq!(got, [("!Top_10299999_P wins over it".to_string(), Some(3))], "two ! mods order by number");
        let highest = [(PathBuf::from("Last_18999999_P.pak"), set(&["a"]))];
        for me in ["Me_9999999_P.pak", "Me_18999999_P.pak"] {
            let got = overrides(Path::new(me), &mine, &highest);
            assert!(got.len() == 1 && got[0].action.is_none() && got[0].priority.is_none() && got[0].detail.contains("a lower priority"), "{me}: nothing loads above 7 ({got:?})");
        }
    }

    #[test]
    fn hidden_by_higher_priority() {
        let m = |name: &str, files: &[&str]| (PathBuf::from(name), Arc::new(files.iter().map(|s| s.to_string()).collect::<Vec<_>>()));
        let mods = [
            m("Addon_9999999_P.pak", &["/Game/Marvel/Characters/1026/MI_A.uasset", "/Game/Marvel/Characters/1026/MI_B.uasset"]),
            m("Base_999999999_P.pak", &["Marvel/Content/Marvel/Characters/1026/MI_A.uasset"]),
            m("Peer_9999999_P.pak", &["/Game/Marvel/Characters/1026/MI_B.uasset"]),
            m("!Bang_999999999_P.pak", &["/Game/Marvel/Characters/1026/MI_A.uasset"]),
            m("Plain.pak", &["/Game/Marvel/Characters/1026/MI_A.uasset"]),
        ];
        let got = hidden_pairs(&mods);
        assert_eq!(got, [Hidden { hidden: "Addon_9999999_P.pak".into(), winner: "Base_999999999_P.pak".into(), files: vec!["/Game/Marvel/Characters/1026/MI_A.uasset".into()] }],
            "a higher priority hides, the same priority is a conflict, a ! or unranked mod is left out");
        let h = |name: &str, files: &[&str], raw: &[&str]| Held { path: name.into(), files: set(files), raw: set(raw) };
        let all = [h("A_9999999_P.pak", &["a", "b"], &[]), h("Base_99999999_P.pak", &["a"], &[]), h("Peer_9999999_P.pak", &["b"], &[]),
            h("!Bang_9999999_P.pak", &["a"], &[]), h("Plain.pak", &["b"], &[]), h("Hybrid_99999999_P.pak", &["z"], &["a"]), h("Own_99999999_P.pak", &["b"], &[])];
        let (tied, unsure) = overlaps(&all, |p| p.ends_with("Own_99999999_P.pak"));
        let has = |l: &[(String, String)], a: &str, b: &str| l.contains(&(a.to_string(), b.to_string()));
        assert_eq!(tied, [("A_9999999_P.pak".to_string(), "Peer_9999999_P.pak".to_string())], "the same priority is a tie, a higher one is in neither list");
        for other in ["!Bang_9999999_P.pak", "Plain.pak", "Hybrid_99999999_P.pak", "Own_99999999_P.pak"] {
            assert!(has(&unsure, "A_9999999_P.pak", other), "{other}: no order the app knows ({unsure:?})");
        }
        assert!(!has(&unsure, "A_9999999_P.pak", "Base_99999999_P.pak"), "a known order is not unsure");
    }

    #[test]
    fn a_list_that_could_not_be_read_is_unread() {
        let t = tempfile::tempdir().unwrap();
        let list = |f: &[&str]| Some(Arc::new(f.iter().map(|s| s.to_string()).collect::<Vec<_>>()));
        let legacy = t.path().join("L_P.pak");
        let io = t.path().join("I_P.pak");
        std::fs::write(io.with_extension("utoc"), "x").unwrap();
        let count = |h: Option<Held>| h.map(|h| (h.files.len(), h.raw.len()));
        assert_eq!(count(held(&legacy, |_| list(&["/Game/A.uasset"]), |_| None)), Some((1, 0)), "a plain .pak has one list");
        assert_eq!(count(held(&legacy, |_| list(&[]), |_| None)), None, "an unreadable one lists as empty");
        assert_eq!(count(held(&io, |_| list(&["/Game/A.uasset"]), |_| None)), None, "an IoStore mod whose .pak cannot be read");
        assert_eq!(count(held(&io, |_| list(&["/Game/A.uasset"]), |_| list(&["chunknames", "/Game/A.uasset"]))), Some((1, 0)), "chunknames is no game file");
        assert_eq!(count(held(&io, |_| list(&["/Game/A.uasset"]), |_| list(&["chunknames", "Marvel/Content/Marvel/B.bnk"]))), Some((1, 1)), "a hybrid's raw files are apart");
    }
}
