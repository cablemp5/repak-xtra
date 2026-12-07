//! repakxtra: Repak X 2.4.0 renames every mod with a space in its name, each space (any whitespace) becoming "_", at its
//! start and after a Quick Organize install (v2.4.0 main_tauri.rs replace_spaces_in_mod_names), so whatever this app
//! keeps by name loses its mod. On each scan, data saved under a name no installed mod has follows the one installed mod
//! whose name is that name with its spaces as "_": tags, previews, and install records here, loadout members in
//! loadoutIdentity.ts (resolveKeys). Nexus sources need nothing: nexusSource.tsx norm reads a space and "_" as one.
//! Only a single exact match relinks, and the files keep their new names (Repak X would rename them again). Mods renamed
//! or moved outside the app any other way (xtra_fingerprints.rs) follow the same path, as `moved` pairs.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Every whitespace as "_", as Repak X does. In a "<folder>|<name>" key only the name: Repak X renames files, not folders.
fn respaced(key: &str) -> String {
    let at = key.rfind('|').map_or(0, |i| i + 1);
    format!("{}{}", &key[..at], key[at..].replace(char::is_whitespace, "_"))
}

/// (old, new) for each stored key that no installed mod has and whose respaced form, or its new key in `moved`, is
/// exactly one installed mod's key with nothing stored under it yet. `installed` holds one key per installed mod, so a
/// key there twice is two mods. Two stored keys with one new key relink neither, nor does one stored key with two. Pure.
pub fn pairs<'a>(stored: impl IntoIterator<Item = &'a String>, installed: &[String], moved: &[(String, String)]) -> Vec<(String, String)> {
    let stored: HashSet<&str> = stored.into_iter().map(String::as_str).collect();
    let mut mods: HashMap<&str, usize> = HashMap::new();
    for k in installed {
        *mods.entry(k).or_default() += 1;
    }
    let mut by_new: HashMap<String, HashSet<&str>> = HashMap::new();
    let from_moves = moved.iter().filter_map(|(o, n)| stored.get(o.as_str()).map(|&old| (old, n.clone())));
    for (old, new) in stored.iter().map(|&old| (old, respaced(old))).chain(from_moves) {
        if new != old && !mods.contains_key(old) && mods.get(new.as_str()) == Some(&1) && !stored.contains(new.as_str()) {
            by_new.entry(new).or_default().insert(old);
        }
    }
    let mut out: Vec<(String, String)> = by_new.into_iter().filter_map(|(new, olds)| (olds.len() == 1).then(|| (olds.into_iter().next().unwrap_or_default().to_string(), new))).collect();
    let mut olds: HashMap<String, usize> = HashMap::new();
    out.iter().for_each(|(o, _)| *olds.entry(o.clone()).or_default() += 1);
    out.retain(|(o, _)| olds[o] == 1);
    out.sort();
    out
}

/// The tags' part of `relink`: (whether the state changed, the moves made as (old key, new key)). `found`: the mods found
/// renamed or moved, the first `fresh` by this scan. `before`: the records before it. A key in `away` (xtra_fingerprints::elsewhere) keeps its tags.
fn follow_tags(s: &mut crate::AppState, root: &Path, paths: &[PathBuf], found: &[(PathBuf, PathBuf)], fresh: usize, before: &crate::xtra_fingerprints::Prints, away: &HashSet<String>) -> (bool, Vec<(String, String)>) {
    let tag_key = |p: &Path| crate::xtra_dupes::key(root, p);
    let tag_keys: Vec<String> = paths.iter().map(|p| tag_key(p)).collect();
    let legacy_keys: Vec<String> = paths.iter().map(|p| crate::get_mod_key(p)).collect();
    // a mod found renamed onto a gone mod's key by this scan (deleted, its tags kept) takes the key, those tags were
    // not this file's (a replay keeps the guard: by then the key's tags are the moved mod's own); and an empty list only
    // holds a key's place while its old tags wait: neither refuses a move there
    let tag_moves: Vec<(String, String)> = found.iter().map(|(o, n)| (tag_key(o), tag_key(n))).collect();
    let taken: HashSet<&String> = tag_moves[..fresh].iter().filter(|(o, _)| s.mod_tags_by_key.get(o).is_some_and(|t| !t.is_empty())).map(|(_, n)| n).filter(|n| !away.contains(*n)).collect();
    let held: Vec<String> = s.mod_tags_by_key.iter().filter(|(k, t)| !t.is_empty() && !taken.contains(k)).map(|(k, _)| k.clone()).collect();
    // and an untagged mod found renamed onto such a key (this scan) brings no tags: the gone mod's leave the key. Not when
    // the app moved it: its tags are there already, they are the mod's own
    let installed: HashSet<&String> = tag_keys.iter().collect();
    let untagged: Vec<String> = tag_moves[..fresh]
        .iter()
        .filter(|(o, n)| !before.get(o).is_some_and(|p| p.tags_to.contains(n)))
        .filter(|(o, n)| !installed.contains(o) && s.mod_tags_by_key.get(o).map_or(true, |t| t.is_empty()) && s.mod_tags_by_key.get(n).is_some_and(|t| !t.is_empty()))
        .map(|(_, n)| n.clone())
        .filter(|n| !away.contains(n))
        .collect();
    // and tags saved under a key 52d028a7 moved (an older build's off name), once
    let mut moved = pairs(&held, &tag_keys, &[tag_moves.clone(), crate::xtra_dupes::legacy_moves(root, paths)].concat());
    moved.retain(|(old, new)| !away.contains(old) || tag_moves[..fresh].iter().any(|(o, n)| o == old && n == new));
    for (old, new) in &moved {
        let t = if away.contains(old) { s.mod_tags_by_key.get(old).cloned() } else { s.mod_tags_by_key.remove(old) };
        if let Some(t) = t {
            s.mod_tags_by_key.insert(new.clone(), t);
        }
    }
    for n in untagged {
        s.mod_tags_by_key.remove(&n);
        moved.push((String::new(), n)); // mirrored below like a move
    }
    // the old map's names Repak X respaced, not migrated yet, follow too (their tags wait there for the migration). A
    // migrated name's tags already followed above, by key: moving its old entry too would give them to a namesake.
    // Never onto a mod found renamed or moved: that file is another mod, not the respaced one.
    let arrived: HashSet<String> = found.iter().map(|(_, n)| crate::get_mod_key(n)).collect();
    let mut legacy = pairs(s.mod_tags.keys(), &legacy_keys, &[]);
    legacy.retain(|(old, new)| !s.mod_tags_migrated.contains(old) && !arrived.contains(new) && !crate::xtra_fingerprints::name_away(away, old));
    for (old, new) in &legacy {
        if let Some(t) = s.mod_tags.remove(old) {
            s.mod_tags.insert(new.clone(), t);
        }
    }
    // a mod found renamed or moved is not a new mod named like old tags still waiting: they are never its own
    for (_, n) in found {
        if crate::xtra_tags::unmigrated(s, &crate::get_mod_key(n)) {
            s.mod_tags_by_key.entry(tag_key(n)).or_default();
        }
    }
    let migrated = crate::xtra_tags::migrate(s, root, paths); // older saves' name-only tags, once
    // and it mirrors both names of each mod whose tags moved
    for (o, n) in found {
        if moved.iter().any(|(_, new)| *new == tag_key(n)) {
            crate::xtra_tags::mirror(s, o);
        }
    }
    for (i, p) in paths.iter().enumerate() {
        if moved.iter().any(|(_, new)| *new == tag_keys[i]) {
            crate::xtra_tags::mirror(s, p);
        }
    }
    (migrated || !moved.is_empty() || !legacy.is_empty(), moved)
}

/// One scan's records and tags at a time.
static TURN: Mutex<()> = Mutex::new(());

/// The records and the tags after a scan, as one step no other scan is in the middle of: the mods found renamed or moved
/// (this scan's first, then the replays) and the tags' moves. None, and nothing follows, when the walk is out of date once it
/// is this scan's turn: another scan changed the records since before it (`seen`), or a mod change ran (`current` is
/// false). None too when another install was picked meanwhile: what this scan found is found again by the next one, since
/// tags copy only as a rename is found. `between` runs between the records and the tags (a test's switch).
fn follow(root: &Path, paths: &[PathBuf], stamps: &dyn Fn() -> Vec<String>, state: &Arc<Mutex<crate::AppState>>, away: &HashSet<String>, seen: crate::xtra_fingerprints::Prints, current: &dyn Fn() -> bool, between: &dyn Fn()) -> Option<(Vec<(PathBuf, PathBuf)>, Vec<(String, String)>)> {
    use crate::xtra_fingerprints as prints;
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let before = prints::records(root, state);
    if !current() || prints::unhashed(&seen) != prints::unhashed(&before) {
        return None;
    }
    let mut found = prints::scan(root, paths, stamps, state, &before)?;
    let fresh = found.len(); // found by this scan; the rest are replays
    for (p, from) in paths.iter().zip(prints::relinked_from(root, paths, state)) {
        if let Some(from) = from.filter(|_| !found.iter().any(|(_, n)| n == p)) {
            found.push((from, p.clone()));
        }
    }
    between();
    let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
    if s.game_path != root {
        drop(s);
        if fresh > 0 {
            prints::unscan(root, before, state);
        }
        return None;
    }
    let (changed, moved) = follow_tags(&mut s, root, paths, &found, fresh, &before, away);
    if changed {
        let _ = crate::save_state(&s);
    }
    Some((found, moved))
}

/// After a full scan of `root` found `paths` (`era`: xtra_mutation::era before the walk): tags, previews, and install records follow mods renamed this way. The
/// mods whose tags or previews followed go in the activity log (install records are not shown anywhere). False when it
/// could not look (then loadouts wait too). `seen`: the records before the walk. `stamps` reads the mods' stamps.
pub fn relink(root: &Path, paths: &[PathBuf], stamps: &dyn Fn() -> Vec<String>, state: &Arc<Mutex<crate::AppState>>, era: Option<u64>, seen: crate::xtra_fingerprints::Prints, stop: &dyn Fn() -> bool) -> bool {
    // a mod change (a restore, a VFX update moving a file aside, a toggle) that ran during the walk (`era` is from before
    // it) or runs now may have left the walk a half-done folder: the next scan relinks. Holding the gate
    // keeps restores and cleanups out until it is done, without counting as one (scans beside it stay quiet).
    let Some(_reading) = crate::xtra_mutation::reading() else { return false };
    // what another install of the game still has is not gone: its data stays, and a mod renamed here gets a copy (tags as
    // the rename is found, the rest also on a later scan)
    if stop() { return false; }
    let away = crate::xtra_fingerprints::elsewhere(root, state);
    if era.is_none() || crate::xtra_mutation::era() != era {
        return false;
    }
    // another mods folder picked during the walk, or while this reads: its own scan relinks
    let switched = || state.lock().unwrap_or_else(|e| e.into_inner()).game_path != root;
    if switched() {
        return false;
    }
    let keys = |key: &dyn Fn(&Path) -> String| paths.iter().map(|p| key(p)).collect::<Vec<String>>();
    // mods renamed or moved outside the app (xtra_fingerprints.rs), (old path, new path): those found now and, again,
    // those found in the last 7 days, so a store that had to wait (a preview run holding the folder) follows on a later
    // scan. Each store keys them its own way, and `pairs` never moves anything twice (the old key must still hold data).
    let Some((found, tags)) = follow(root, paths, stamps, state, &away, seen, &|| !stop() && crate::xtra_mutation::era() == era, &|| ()) else { return false };
    let moved = |key: &dyn Fn(&Path) -> String| found.iter().map(|(o, n)| (key(o), key(n))).collect::<Vec<_>>();

    let tag_key = |p: &Path| crate::xtra_dupes::key(root, p);
    let tag_keys = keys(&tag_key);

    let preview_keys = keys(&crate::xtra_previews::mod_key);
    let preview_moved = moved(&crate::xtra_previews::mod_key);
    let preview_away = |key: &str| crate::xtra_fingerprints::name_away(&away, key);
    // a key's other forms ("<key>@2") move with it: never while a mod named like one of the old or new forms is installed
    let form = |k: &str| k.rsplit_once('@').is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()));
    let wanted = || -> Vec<(String, String)> {
        let stored: Vec<String> = crate::xtra_previews::list_mod_previews().into_iter().filter(|k| !form(k)).collect();
        pairs(&stored, &preview_keys, &preview_moved)
            .into_iter()
            .filter(|(old, new)| !preview_away(old) || preview_moved.iter().any(|(o, n)| o == old && n == new))
            .filter(|(old, new)| !preview_keys.iter().any(|k| [old, new].iter().any(|o| k.strip_prefix(o.as_str()).is_some_and(|r| r.starts_with('@') && form(r)))))
            .collect()
    };
    let mut previews = Vec::new();
    // looked at again under the hold, so a scan beside this one never moves the same previews twice; a preview run
    // holds the folder, and these wait for the next scan
    let hold = if wanted().is_empty() || switched() { None } else { crate::xtra_previews::reserve_rename().ok() };
    if let Some(hold) = hold {
        for (old, new) in wanted() {
            match crate::xtra_previews::migrate_key_with_hold(&hold, &old, &new, preview_away(&old)) {
                Ok(Some(_)) => previews.push((old, new)),
                Ok(None) => {}
                Err(e) => log::warn!("[relink] previews of {old} stayed: {e}"),
            }
        }
    }
    if !previews.is_empty() {
        crate::ui_log::send("repakxtra-previews-relinked", &previews); // previews.tsx reloads those keys
    }

    if switched() {
        return false;
    }
    let sources = crate::xtra_dupes::relink(root, paths, &[moved(&tag_key), crate::xtra_dupes::legacy_moves(root, paths)].concat(), &away).len();
    crate::details_after_scan(state, &found);

    let (tags_to, previews_to): (HashSet<&str>, HashSet<&str>) =
        (tags.iter().map(|p| p.1.as_str()).collect(), previews.iter().map(|p| p.1.as_str()).collect());
    let mut names: Vec<String> = paths
        .iter()
        .enumerate()
        .filter(|(i, _)| tags_to.contains(tag_keys[*i].as_str()) || previews_to.contains(preview_keys[*i].as_str()))
        .map(|(_, p)| crate::xtra_dupes::bare_name(p))
        .collect();
    names.sort();
    names.dedup();
    if !names.is_empty() || sources > 0 {
        let shown = names.iter().take(20).cloned().collect::<Vec<_>>().join(", ");
        let more = if names.len() > 20 { format!(" and {} more", names.len() - 20) } else { String::new() };
        crate::ui_log::info("Mods", format!("Relinked {} mod(s) and {sources} install record(s) renamed or moved since the last scan: {shown}{more}", names.len()));
    }
    if !names.is_empty() {
        crate::xtra_activity::record("relink", &names, &[], "");
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs2<'a>(stored: impl IntoIterator<Item = &'a String>, installed: &[String]) -> Vec<(String, String)> {
        pairs(stored, installed, &[])
    }

    #[test]
    fn a_moved_key_relinks_like_a_respaced_one() {
        let mv = |o: &str, n: &str| vec![(o.to_string(), n.to_string())];
        assert_eq!(pairs(&s(&["a|skin"]), &s(&["b|hat"]), &mv("a|skin", "b|hat")), [("a|skin".into(), "b|hat".into())]);
        // nothing stored, the new key has its own, or the old one is still installed: no relink
        assert!(pairs(&s(&["x"]), &s(&["b|hat"]), &mv("a|skin", "b|hat")).is_empty());
        assert!(pairs(&s(&["a|skin", "b|hat"]), &s(&["b|hat"]), &mv("a|skin", "b|hat")).is_empty());
        assert!(pairs(&s(&["a|skin"]), &s(&["a|skin", "b|hat"]), &mv("a|skin", "b|hat")).is_empty());
        // one stored key told two ways (respaced and moved): neither
        assert!(pairs(&s(&["a|my mod"]), &s(&["a|my_mod", "b|x"]), &mv("a|my mod", "b|x")).is_empty());
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    /// One full scan of `root` as `relink` does it, without previews and install records: the mods found renamed, replays too.
    fn scan(root: &Path, state: &Arc<Mutex<crate::AppState>>) -> Vec<(PathBuf, PathBuf)> {
        state.lock().unwrap().game_path = root.to_path_buf();
        let mut paths: Vec<PathBuf> = walkdir::WalkDir::new(root).into_iter().flatten().filter(|e| e.file_type().is_file()).map(|e| e.into_path()).collect();
        paths.sort();
        let away = crate::xtra_fingerprints::elsewhere(root, state);
        let seen = crate::xtra_fingerprints::records(root, state);
        follow(root, &paths, &|| stamps(&paths), state, &away, seen, &|| true, &|| ()).unwrap().0
    }

    fn stamps(paths: &[PathBuf]) -> Vec<String> {
        paths.iter().map(|p| crate::xtra_fingerprints::stamp(p)).collect()
    }

    fn files(root: &Path) -> Vec<PathBuf> {
        let mut paths: Vec<PathBuf> = walkdir::WalkDir::new(root).into_iter().flatten().filter(|e| e.file_type().is_file()).map(|e| e.into_path()).collect();
        paths.sort();
        paths
    }

    #[test]
    fn tags_an_older_build_saved_for_an_off_mod_follow_its_key_now() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join(r"G\Paks\~mods");
        std::fs::create_dir_all(a.join("Sub")).unwrap();
        // turned off by an older Repak X (Skin.pak) and by this app (a mod named Hat.pak_disabled), and Both.pak off beside
        // a plain Both, which keeps the old key "both"
        for f in ["Skin.pak.pak_disabled", r"Sub\Hat_9999999_P.pak_disabled.bak_repak", "Both.pak.pak_disabled", "Both.pak"] {
            std::fs::write(a.join(f), f).unwrap();
        }
        // repakxtra-state.json as builds before 52d028a7 saved it: those keys cut every state ending
        let mut saved = serde_json::to_value(crate::AppState::default()).unwrap();
        saved["mod_tags_by_key"] = serde_json::json!({ "|skin": ["red"], "sub|hat": ["blue"], "|both": ["green"] });
        let state = Arc::new(Mutex::new(serde_json::from_value::<crate::AppState>(saved).unwrap()));
        scan(&a, &state);
        let tags = |rel: &str| crate::xtra_tags::of(&state.lock().unwrap(), &a.join(rel));
        assert_eq!(tags("Skin.pak.pak_disabled"), ["red"]);
        assert_eq!(tags("Skin.pak.pak"), ["red"], "and on again");
        assert_eq!(tags(r"Sub\Hat_9999999_P.pak_disabled.bak_repak"), ["blue"]);
        assert_eq!(tags("Both.pak"), ["green"], "a mod that still has the old key keeps them");
        assert!(tags("Both.pak.pak_disabled").is_empty());
        let keys = |s: &crate::AppState| { let mut k: Vec<String> = s.mod_tags_by_key.keys().cloned().collect(); k.sort(); k };
        let once = keys(&state.lock().unwrap());
        assert_eq!(once, ["sub|hat_9999999_p.pak", "|both", "|skin.pak"]);
        crate::xtra_tags::set(&mut state.lock().unwrap(), &a.join("Skin.pak.pak_disabled"), vec![]);
        scan(&a, &state);
        assert!(tags("Skin.pak.pak_disabled").is_empty(), "once: a tag removed later stays removed");
    }

    #[test]
    fn tags_stay_with_a_mod_the_app_itself_moved() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join(r"A\Paks\~mods");
        let p = |rel: &str| rel.split('/').fold(a.clone(), |d, c| d.join(c));
        let put = |rel: &str, text: &str| {
            std::fs::create_dir_all(p(rel).parent().unwrap()).unwrap();
            std::fs::write(p(rel), text).unwrap();
        };
        put("Skins/Cap_9999999_P.pak", "cap");
        put("Skins/Old_9999999_P.pak", "older");
        put("Plain_9999999_P.pak", "no tags");
        let state = Arc::new(Mutex::new(crate::AppState::default()));
        scan(&a, &state);
        let tags = |rel: &str| crate::xtra_tags::of(&state.lock().unwrap(), &p(rel));
        let set = |rel: &str, t: &str| crate::xtra_tags::set(&mut state.lock().unwrap(), &p(rel), vec![t.into()]);
        // what the app's commands do: the files, then the tags (rename_mod, assign_mod_to_folder), or a folder's
        let moved = |from: &str, to: &str| {
            std::fs::create_dir_all(p(to).parent().unwrap()).unwrap();
            std::fs::rename(p(from), p(to)).unwrap();
            crate::xtra_tags::renamed(&mut state.lock().unwrap(), &p(from), &p(to), false);
        };
        let folder = |from: &str, to: &str| {
            std::fs::create_dir_all(p(to).parent().unwrap()).unwrap();
            std::fs::rename(p(from), p(to)).unwrap();
            crate::xtra_tags::folder_moved(&mut state.lock().unwrap(), from, to);
        };
        set("Skins/Cap_9999999_P.pak", "cap");
        moved("Skins/Cap_9999999_P.pak", "Skins/Hat_9999999_P.pak");
        assert_eq!(scan(&a, &state).len(), 1, "the scan finds it, for the loadouts");
        assert_eq!(tags("Skins/Hat_9999999_P.pak"), ["cap"], "a rename");
        assert_eq!(state.lock().unwrap().mod_tags["Hat"], ["cap"], "and the old map has them");
        moved("Skins/Hat_9999999_P.pak", "Other/Hat_9999999_P.pak");
        scan(&a, &state);
        assert_eq!(tags("Other/Hat_9999999_P.pak"), ["cap"], "a move to a folder");
        folder("Other", "Heroes/Other");
        scan(&a, &state);
        assert_eq!(tags("Heroes/Other/Hat_9999999_P.pak"), ["cap"], "a folder's move");
        // more than one before a scan looks, also over a restart
        folder("Heroes", "Heroes2");
        moved("Heroes2/Other/Hat_9999999_P.pak", "Top_9999999_P.pak");
        let saved = serde_json::to_string(&*state.lock().unwrap()).unwrap();
        *state.lock().unwrap() = serde_json::from_str(&saved).unwrap();
        scan(&a, &state);
        scan(&a, &state);
        assert_eq!(tags("Top_9999999_P.pak"), ["cap"]);
        put("BeforeUndo.pak", "undo");
        set("BeforeUndo.pak", "keep");
        scan(&a, &state);
        moved("BeforeUndo.pak", "Skins/BeforeUndo.pak");
        let trash = dir.path().join("undo.pak");
        std::fs::rename(p("Skins/BeforeUndo.pak"), &trash).unwrap();
        scan(&a, &state);
        std::fs::rename(&trash, p("Skins/BeforeUndo.pak")).unwrap();
        scan(&a, &state);
        assert_eq!(tags("Skins/BeforeUndo.pak"), ["keep"]);
        // two that swap places
        set("Skins/Old_9999999_P.pak", "old");
        moved("Top_9999999_P.pak", "Skins/Tmp_9999999_P.pak");
        moved("Skins/Old_9999999_P.pak", "Top_9999999_P.pak");
        moved("Skins/Tmp_9999999_P.pak", "Skins/Old_9999999_P.pak");
        scan(&a, &state);
        scan(&a, &state);
        assert_eq!((tags("Skins/Old_9999999_P.pak"), tags("Top_9999999_P.pak")), (vec!["cap".to_string()], vec!["old".to_string()]));
        // tags of a name that waits for the migration go along too
        state.lock().unwrap().mod_tags.insert("Late".into(), vec!["late".into()]);
        put("Late_9999999_P.pak", "late one");
        let before = crate::xtra_fingerprints::records(&a, &state);
        crate::xtra_fingerprints::scan(&a, &files(&a), &|| stamps(&files(&a)), &state, &before);
        moved("Late_9999999_P.pak", "Skins/Later_9999999_P.pak");
        scan(&a, &state);
        assert_eq!(tags("Skins/Later_9999999_P.pak"), ["late"]);
        // still no one else's: a mod without tags that comes to a gone mod's name, in the app or outside it
        std::fs::remove_file(p("Top_9999999_P.pak")).unwrap();
        scan(&a, &state);
        moved("Plain_9999999_P.pak", "Top_9999999_P.pak");
        scan(&a, &state);
        assert!(tags("Top_9999999_P.pak").is_empty());
        std::fs::remove_file(p("Skins/Old_9999999_P.pak")).unwrap();
        scan(&a, &state);
        std::fs::rename(p("Top_9999999_P.pak"), p("Skins/Old_9999999_P.pak")).unwrap();
        scan(&a, &state);
        assert!(tags("Skins/Old_9999999_P.pak").is_empty());
        // a tag added right after the move of a mod that had none, before a scan followed it (an install holds them)
        put("Bare_9999999_P.pak", "bare.");
        scan(&a, &state);
        moved("Bare_9999999_P.pak", "New/Bare_9999999_P.pak");
        set("New/Bare_9999999_P.pak", "fresh");
        moved("New/Bare_9999999_P.pak", "New/Bared_9999999_P.pak");
        folder("New", "Newer");
        scan(&a, &state);
        scan(&a, &state);
        assert_eq!(tags("Newer/Bared_9999999_P.pak"), ["fresh"]);
        // moved into a folder that is renamed before a scan looks, and tagged there
        put("Late2_9999999_P.pak", "late two");
        scan(&a, &state);
        moved("Late2_9999999_P.pak", "In/Late2_9999999_P.pak");
        folder("In", "In2");
        set("In2/Late2_9999999_P.pak", "in two");
        scan(&a, &state);
        assert_eq!(tags("In2/Late2_9999999_P.pak"), ["in two"]);
        // with Replace onto one without tags they come along, and back again
        put("Plain2_9999999_P.pak", "plain two");
        scan(&a, &state);
        std::fs::remove_file(p("Plain2_9999999_P.pak")).unwrap();
        moved("Newer/Bared_9999999_P.pak", "Plain2_9999999_P.pak");
        scan(&a, &state);
        assert_eq!(tags("Plain2_9999999_P.pak"), ["fresh"]);
        moved("Plain2_9999999_P.pak", "Newer/Bared_9999999_P.pak");
        scan(&a, &state);
        assert_eq!(tags("Newer/Bared_9999999_P.pak"), ["fresh"]);
        // a way back is a restore for the records, as it was: nothing replays it for the name that was replaced
        assert!(scan(&a, &state).iter().all(|(old, _)| *old != p("Plain2_9999999_P.pak")));
        // a note ends with the scan after the move: what comes back under that name later is judged as ever
        put("RepA_9999999_P.pak", "rep a");
        put("RepB_9999999_P.pak", "rep b..");
        scan(&a, &state);
        let (kept_a, kept_b) = (dir.path().join("kept a"), dir.path().join("kept b"));
        std::fs::rename(p("RepB_9999999_P.pak"), &kept_b).unwrap(); // Replace
        moved("RepA_9999999_P.pak", "RepB_9999999_P.pak");
        scan(&a, &state);
        std::fs::rename(p("RepB_9999999_P.pak"), &kept_a).unwrap(); // B restored, with Replace
        std::fs::rename(&kept_b, p("RepB_9999999_P.pak")).unwrap();
        scan(&a, &state);
        set("RepB_9999999_P.pak", "b's");
        std::fs::remove_file(p("RepB_9999999_P.pak")).unwrap();
        scan(&a, &state);
        std::fs::rename(&kept_a, p("RepB_9999999_P.pak")).unwrap(); // and A
        scan(&a, &state);
        assert!(tags("RepB_9999999_P.pak").is_empty());
        std::fs::remove_file(p("RepB_9999999_P.pak")).unwrap();
        // a name the app took it to, and later met with another mod's tags, is no place of its own
        put("Wander_9999999_P.pak", "wander");
        put("Other2_9999999_P.pak", "other two");
        scan(&a, &state);
        set("Other2_9999999_P.pak", "theirs");
        moved("Wander_9999999_P.pak", "N_9999999_P.pak");
        moved("N_9999999_P.pak", "M_9999999_P.pak");
        moved("Other2_9999999_P.pak", "N_9999999_P.pak");
        std::fs::remove_file(p("N_9999999_P.pak")).unwrap();
        moved("M_9999999_P.pak", "N_9999999_P.pak");
        scan(&a, &state);
        assert!(tags("N_9999999_P.pak").is_empty());
        // onto one with tags: no tag is ever lost, both have theirs again once each is back
        put("Target_9999999_P.pak", "target..");
        scan(&a, &state);
        set("Target_9999999_P.pak", "blue");
        let replaced = dir.path().join("Target_9999999_P.pak");
        std::fs::rename(p("Target_9999999_P.pak"), &replaced).unwrap();
        moved("Newer/Bared_9999999_P.pak", "Target_9999999_P.pak");
        scan(&a, &state);
        moved("Target_9999999_P.pak", "Newer/Bared_9999999_P.pak");
        scan(&a, &state);
        std::fs::rename(&replaced, p("Target_9999999_P.pak")).unwrap();
        scan(&a, &state);
        assert_eq!((tags("Newer/Bared_9999999_P.pak"), tags("Target_9999999_P.pak")), (vec!["fresh".to_string()], vec!["blue".to_string()]));
        // the same with a name that only differs by its priority, with and without a scan in between
        put("Two_9999999_P.pak", "two");
        put("Three_9999999_P.pak", "three");
        scan(&a, &state);
        set("Two_9999999_P.pak", "two");
        set("Three_9999999_P.pak", "three");
        for looks in [false, true] {
            moved("Three_9999999_P.pak", "Two_99999999_P.pak");
            if looks {
                scan(&a, &state);
            }
            moved("Two_99999999_P.pak", "Three_9999999_P.pak");
            scan(&a, &state);
            assert_eq!((tags("Two_9999999_P.pak"), tags("Three_9999999_P.pak")), (vec!["two".to_string()], vec!["three".to_string()]), "{looks}");
        }
        // a mod that was gone already is not the one the app moves through its old name
        put("B_9999999_P.pak", "was b....");
        scan(&a, &state);
        let outside = dir.path().join("B_9999999_P.pak");
        std::fs::rename(p("B_9999999_P.pak"), &outside).unwrap();
        scan(&a, &state);
        moved("Newer/Bared_9999999_P.pak", "B_9999999_P.pak");
        moved("B_9999999_P.pak", "C_9999999_P.pak");
        scan(&a, &state);
        assert_eq!(tags("C_9999999_P.pak"), ["fresh"]);
        std::fs::remove_file(p("C_9999999_P.pak")).unwrap();
        scan(&a, &state);
        std::fs::rename(&outside, p("C_9999999_P.pak")).unwrap();
        scan(&a, &state);
        assert!(tags("C_9999999_P.pak").is_empty(), "deleted A's tags are not B's");
        // a folder's move to the name of one that was deleted
        put("Dir/One_9999999_P.pak", "one");
        put("Gone/One_9999999_P.pak", "gone one");
        scan(&a, &state);
        set("Gone/One_9999999_P.pak", "gone");
        std::fs::remove_dir_all(p("Gone")).unwrap();
        scan(&a, &state);
        folder("Dir", "Gone");
        scan(&a, &state);
        assert!(tags("Gone/One_9999999_P.pak").is_empty());
        folder("Gone", "gone");
        set("gone/One_9999999_P.pak", "kept");
        scan(&a, &state);
        assert_eq!(tags("gone/One_9999999_P.pak"), ["kept"], "only its case changed");
    }

    #[test]
    fn a_move_while_the_scan_looks_at_the_files_is_not_lost() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join(r"A\Paks\~mods");
        std::fs::create_dir_all(&a).unwrap();
        let (cap, hat) = (a.join("Cap_9999999_P.pak"), a.join("Hat_9999999_P.pak"));
        std::fs::write(&cap, b"mod").unwrap();
        let state = Arc::new(Mutex::new(crate::AppState::default()));
        scan(&a, &state);
        crate::xtra_tags::set(&mut state.lock().unwrap(), &cap, vec!["t".into()]);
        // the walk and its check are done, then the app renames the mod, then the scan stores what it read
        let (walked, before) = (files(&a), crate::xtra_fingerprints::records(&a, &state));
        crate::xtra_tags::renamed(&mut state.lock().unwrap(), &cap, &hat, false);
        assert_eq!(crate::xtra_fingerprints::scan(&a, &walked, &|| stamps(&walked), &state, &before), Some(Vec::new()));
        std::fs::rename(&cap, &hat).unwrap();
        scan(&a, &state);
        assert_eq!(crate::xtra_tags::of(&state.lock().unwrap(), &hat), ["t"]);
    }

    #[test]
    fn a_rename_between_the_walk_and_its_stamps_is_found_by_the_next_listing() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join(r"A\Paks\~mods");
        std::fs::create_dir_all(&a).unwrap();
        let (cap, hat, kept) = (a.join("Cap_9999999_P.pak"), a.join("Hat_9999999_P.pak"), a.join("Kept_9999999_P.pak"));
        std::fs::write(&cap, b"mod").unwrap();
        std::fs::write(&kept, b"another mod").unwrap();
        let state = Arc::new(Mutex::new(crate::AppState::default()));
        scan(&a, &state);
        crate::xtra_tags::set(&mut state.lock().unwrap(), &cap, vec!["t".into()]);
        let before = crate::xtra_fingerprints::records(&a, &state);
        // renamed in Explorer once the walk has listed it, before its stamp is read
        for (from, to) in [(&cap, &hat), (&hat, &cap)] {
            let walked = files(&a);
            std::fs::rename(from, to).unwrap();
            let seen = crate::xtra_fingerprints::records(&a, &state);
            assert!(follow(&a, &walked, &|| stamps(&walked), &state, &Default::default(), seen.clone(), &|| true, &|| ()).is_none(), "nor does anything follow this walk");
            assert_eq!(crate::xtra_fingerprints::records(&a, &state), seen, "nothing is recorded");
            assert_eq!(scan(&a, &state).len(), 1, "the next listing finds the rename");
            assert_eq!(crate::xtra_tags::of(&state.lock().unwrap(), to), ["t"]);
        }
        assert_eq!(crate::xtra_fingerprints::records(&a, &state).len(), before.len());
        // and one whose .pak was read and whose companions went before they were
        let (seen, walked) = (crate::xtra_fingerprints::records(&a, &state), files(&a));
        std::fs::rename(&cap, &hat).unwrap();
        let half = || walked.iter().map(|p| if *p == cap { "3:1|-|-".into() } else { crate::xtra_fingerprints::stamp(p) }).collect();
        follow(&a, &walked, &half, &state, &Default::default(), seen.clone(), &|| true, &|| ());
        assert_eq!(crate::xtra_fingerprints::records(&a, &state), seen);
        scan(&a, &state);
        assert_eq!(crate::xtra_tags::of(&state.lock().unwrap(), &hat), ["t"]);
        std::fs::rename(&hat, &cap).unwrap();
        scan(&a, &state);
        // a file that is there but says nothing (a link to nothing) is no reason to look away for good
        let broken = a.join("Broken_9999999_P.pak");
        std::fs::write(&broken, b"x").unwrap();
        let walked = files(&a);
        let silent = || walked.iter().map(|p| if *p == broken { String::new() } else { crate::xtra_fingerprints::stamp(p) }).collect();
        assert!(follow(&a, &walked, &silent, &state, &Default::default(), crate::xtra_fingerprints::records(&a, &state), &|| true, &|| ()).is_some());
        std::fs::remove_file(&broken).unwrap();
        scan(&a, &state);
        // one deleted meanwhile: the next listing records the rest
        let walked = files(&a);
        std::fs::remove_file(&cap).unwrap();
        follow(&a, &walked, &|| stamps(&walked), &state, &Default::default(), crate::xtra_fingerprints::records(&a, &state), &|| true, &|| ());
        scan(&a, &state);
        assert_eq!(crate::xtra_fingerprints::records(&a, &state).values().filter(|p| p.missing_since.is_none()).count(), 1);
    }

    #[test]
    fn a_copy_of_the_tags_stays_with_the_original_under_its_new_name() {
        // the Mod Updater: the original gets a name of its own with a copy of the tags, and the update takes the old one
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join(r"A\Paks\~mods");
        std::fs::create_dir_all(&a).unwrap();
        let p = |n: &str| a.join(format!("{n}_9999999_P.pak"));
        std::fs::write(p("X_UNSUPPORTED"), b"original").unwrap();
        let state = Arc::new(Mutex::new(crate::AppState::default()));
        scan(&a, &state);
        crate::xtra_tags::set(&mut state.lock().unwrap(), &p("X_UNSUPPORTED"), vec!["t".into()]);
        std::fs::rename(p("X_UNSUPPORTED"), p("X_UNSUPPORTED_BROKEN")).unwrap();
        std::fs::write(p("X_UNSUPPORTED"), b"the update").unwrap();
        crate::xtra_tags::renamed(&mut state.lock().unwrap(), &p("X_UNSUPPORTED"), &p("X_UNSUPPORTED_BROKEN"), true);
        std::fs::rename(p("X_UNSUPPORTED"), p("X")).unwrap();
        crate::xtra_tags::renamed(&mut state.lock().unwrap(), &p("X_UNSUPPORTED"), &p("X"), false);
        scan(&a, &state);
        scan(&a, &state);
        let of = |n: &str| crate::xtra_tags::of(&state.lock().unwrap(), &p(n));
        assert_eq!((of("X"), of("X_UNSUPPORTED_BROKEN")), (vec!["t".to_string()], vec!["t".to_string()]));
    }

    #[test]
    fn a_switch_right_after_the_records_loses_no_rename() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join(r"A\Paks\~mods"), dir.path().join(r"B\Paks\~mods"));
        for m in [&a, &b] {
            std::fs::create_dir_all(m).unwrap();
            std::fs::write(m.parent().unwrap().join("pakchunk0.pak"), b"game").unwrap();
            std::fs::write(m.join("Cap_9999999_P.pak"), b"mod").unwrap();
        }
        let state = Arc::new(Mutex::new(crate::AppState::default()));
        scan(&b, &state);
        scan(&a, &state);
        crate::xtra_tags::set(&mut state.lock().unwrap(), &a.join("Cap_9999999_P.pak"), vec!["t".into()]);
        std::fs::rename(a.join("Cap_9999999_P.pak"), a.join("Hat_9999999_P.pak")).unwrap();
        let (before, away) = (crate::xtra_fingerprints::records(&a, &state), crate::xtra_fingerprints::elsewhere(&a, &state));
        let switch = || {
            assert_ne!(crate::xtra_fingerprints::records(&a, &state), before, "the records have the rename");
            assert!(TURN.try_lock().is_err(), "and no other scan is in the middle");
            state.lock().unwrap().game_path = b.clone();
        };
        assert!(follow(&a, &files(&a), &|| stamps(&files(&a)), &state, &away, before.clone(), &|| true, &switch).is_none());
        assert_eq!(crate::xtra_fingerprints::records(&a, &state), before);
        scan(&a, &state);
        let s = state.lock().unwrap();
        assert_eq!(crate::xtra_tags::of(&s, &a.join("Hat_9999999_P.pak")), ["t"], "found again, with its tags");
        assert_eq!(s.mod_tags_by_key["|cap"], ["t"], "and B keeps them (its key, while A is in use)");
    }

    #[test]
    fn a_scan_that_waited_for_one_with_newer_records_changes_none() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join(r"A\Paks\~mods");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::write(a.join("Alpha_9999999_P.pak"), b"mod").unwrap();
        let state = Arc::new(Mutex::new(crate::AppState::default()));
        scan(&a, &state);
        let (walked, seen) = (files(&a), crate::xtra_fingerprints::records(&a, &state));
        std::fs::rename(a.join("Alpha_9999999_P.pak"), a.join("Beta_9999999_P.pak")).unwrap();
        assert_eq!(scan(&a, &state).len(), 1);
        let newer = crate::xtra_fingerprints::records(&a, &state);
        assert!(follow(&a, &walked, &|| stamps(&walked), &state, &HashSet::new(), seen, &|| true, &|| ()).is_none());
        assert_eq!(crate::xtra_fingerprints::records(&a, &state), newer);
        // nor one a mod change (an in-app rename) ran beside: its walk names a file that is gone
        crate::xtra_tags::set(&mut state.lock().unwrap(), &a.join("my mod_9999999_P.pak"), vec!["t".into()]);
        let walked = vec![a.join("my_mod_9999999_P.pak")];
        assert!(follow(&a, &walked, &|| stamps(&walked), &state, &HashSet::new(), newer.clone(), &|| false, &|| ()).is_none());
        assert_eq!(crate::xtra_fingerprints::records(&a, &state), newer);
        assert!(state.lock().unwrap().mod_tags_by_key.contains_key("|my mod"));
    }

    #[test]
    fn switching_to_another_install_and_back_keeps_records_and_tags() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join(r"A\Paks\~mods"), dir.path().join(r"B\Paks\~mods"));
        let put = |root: &Path, rel: &str, text: &str| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };
        put(a.parent().unwrap(), "pakchunk0.pak", "game");
        put(b.parent().unwrap(), "pakchunk0.pak", "game");
        // only in A, in both, and one B has as Repak X renames it
        for (rel, text) in [("Only_9999999_P.pak", "only"), ("Sub/Skin_9999999_P.pak", "skin."), ("My Mod_9999999_P.pak", "mine too"), ("Both_9999999_P.pak", "both")] {
            put(&a, rel, text);
        }
        for (rel, text) in [("Skin_9999999_P.pak", "skin."), ("My_Mod_9999999_P.pak", "mine too"), ("Both_9999999_P.pak", "both")] {
            put(&b, rel, text);
        }
        let state = Arc::new(Mutex::new(crate::AppState::default()));
        let held = || {
            let s = state.lock().unwrap();
            (s.mod_tags_by_key.clone(), s.mod_tags.clone(), s.mod_fingerprints.iter().find(|(k, _)| k.contains("/a/")).map(|(_, v)| v.clone().into_iter().map(|(k, p)| (k, p.path, p.stamp, p.missing_since)).collect::<Vec<_>>()))
        };
        scan(&a, &state);
        for rel in ["Only_9999999_P.pak", "Sub/Skin_9999999_P.pak", "My Mod_9999999_P.pak", "Both_9999999_P.pak"] {
            crate::xtra_tags::set(&mut state.lock().unwrap(), &a.join(rel), vec![rel.into()]);
        }
        let was = held();
        assert!(was.0.len() == 4 && was.2.as_ref().unwrap().len() == 4);
        assert!(scan(&b, &state).is_empty(), "nothing was renamed, another folder is in use");
        assert_eq!(held(), was, "in B");
        assert!(scan(&b, &state).is_empty());
        assert_eq!(held(), was, "in B again");
        assert!(scan(&a, &state).is_empty());
        assert_eq!(held(), was, "back in A");

        // a real rename in B of a mod both have: its tags follow there, and A's copy keeps its own
        scan(&b, &state);
        std::fs::rename(b.join("Both_9999999_P.pak"), b.join("Renamed_9999999_P.pak")).unwrap();
        assert_eq!(scan(&b, &state).len(), 1);
        {
            let s = state.lock().unwrap();
            assert_eq!(crate::xtra_tags::of(&s, &b.join("Renamed_9999999_P.pak")), ["Both_9999999_P.pak"]);
        }
        scan(&a, &state);
        {
            let s = state.lock().unwrap();
            assert_eq!(crate::xtra_tags::of(&s, &a.join("Both_9999999_P.pak")), ["Both_9999999_P.pak"]);
            assert_eq!(crate::xtra_tags::of(&s, &a.join("My Mod_9999999_P.pak")), ["My Mod_9999999_P.pak"]);
        }
        // a rename found just as the other install is picked is found again by the next scan
        std::fs::rename(b.join("Skin_9999999_P.pak"), b.join("Coat_9999999_P.pak")).unwrap();
        let paths: Vec<PathBuf> = std::fs::read_dir(&b).unwrap().flatten().map(|e| e.path()).collect();
        state.lock().unwrap().game_path = b.clone();
        let (before, was) = (crate::xtra_fingerprints::records(&b, &state), held());
        let found = crate::xtra_fingerprints::scan(&b, &paths, &|| stamps(&paths), &state, &before).unwrap();
        assert_eq!(found.len(), 1);
        crate::xtra_fingerprints::unscan(&b, before.clone(), &state);
        assert!(held() == was && crate::xtra_fingerprints::records(&b, &state) == before);
        assert_eq!(scan(&b, &state)[..1], found[..]);
        std::fs::rename(b.join("Coat_9999999_P.pak"), b.join("Skin_9999999_P.pak")).unwrap();
        scan(&b, &state);
        // later scans say the rename again: tags taken off it in B stay off
        scan(&b, &state);
        crate::xtra_tags::set(&mut state.lock().unwrap(), &b.join("Renamed_9999999_P.pak"), vec![]);
        scan(&b, &state);
        assert!(crate::xtra_tags::of(&state.lock().unwrap(), &b.join("Renamed_9999999_P.pak")).is_empty());
        scan(&a, &state);
        assert_eq!(crate::xtra_tags::of(&state.lock().unwrap(), &a.join("Both_9999999_P.pak")), ["Both_9999999_P.pak"]);
        // an in-app rename and a folder move in A do the same for what B still has
        {
            let mut s = state.lock().unwrap();
            crate::xtra_tags::set(&mut s, &a.join("Skin_9999999_P.pak"), vec!["root".into()]);
            assert!(crate::xtra_tags::renamed(&mut s, &a.join("Skin_9999999_P.pak"), &a.join("Hat_9999999_P.pak"), false));
            assert!(s.mod_tags_by_key.contains_key("|skin") && s.mod_tags_by_key.contains_key("|hat"), "B still has Skin");
            assert!(crate::xtra_tags::renamed(&mut s, &a.join("Only_9999999_P.pak"), &a.join("Solo_9999999_P.pak"), false));
            assert!(!s.mod_tags_by_key.contains_key("|only"), "no other install has it: it moves");
        }
        // B emptied: nothing is held there any more, and a space Repak X renamed relinks as with one install
        std::fs::remove_dir_all(&b).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::rename(a.join("My Mod_9999999_P.pak"), a.join("My_Mod_9999999_P.pak")).unwrap();
        scan(&a, &state);
        let s = state.lock().unwrap();
        assert!(s.mod_tags_by_key.contains_key("|my_mod") && !s.mod_tags_by_key.contains_key("|my mod"));
    }

    #[test]
    fn a_unique_match_relinks() {
        assert_eq!(pairs2(&s(&["My Mod", "Other"]), &s(&["My_Mod", "Other"])), [("My Mod".into(), "My_Mod".into())]);
        // folder keys: the name changes, the folder (spaces and all) stays
        assert_eq!(pairs2(&s(&["skins x|my mod"]), &s(&["skins x|my_mod"])), [("skins x|my mod".into(), "skins x|my_mod".into())]);
        // a tab is whitespace too, as in Repak X
        assert_eq!(pairs2(&s(&["a\tb"]), &s(&["a_b"])).len(), 1);
    }

    #[test]
    fn two_candidates_relink_nothing() {
        // two installed mods with the new name (name-only keys from two folders)
        assert!(pairs2(&s(&["My Mod"]), &s(&["My_Mod", "My_Mod"])).is_empty());
        // two stored names that both turn into it
        assert!(pairs2(&s(&["My Mod", "My\tMod"]), &s(&["My_Mod"])).is_empty());
    }

    #[test]
    fn a_different_folder_is_not_a_match() {
        assert!(pairs2(&s(&["a|my mod"]), &s(&["b|my_mod"])).is_empty());
    }

    #[test]
    fn nothing_is_overwritten_or_taken_from_an_installed_mod() {
        // the new name already has its own data
        assert!(pairs2(&s(&["My Mod", "My_Mod"]), &s(&["My_Mod"])).is_empty());
        // the old name is still installed (Repak X skipped it: the new name was taken)
        assert!(pairs2(&s(&["My Mod"]), &s(&["My Mod", "My_Mod"])).is_empty());
        // no space, nothing to follow
        assert!(pairs2(&s(&["Gone"]), &s(&["Gone_"])).is_empty());
    }
}
