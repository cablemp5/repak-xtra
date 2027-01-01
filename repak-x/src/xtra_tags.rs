//! repakxtra: tags are keyed by folder and name (mod_tags_by_key) so same-named mods keep their own, and the old name-only map is mirrored and migrated once
//! Until a full scan migrates a name, its mods show its old tags. An older build drops the new fields when it saves, so the next scan migrates again

use std::path::Path;

#[tauri::command]
pub async fn change_mod_tags(state: tauri::State<'_, std::sync::Arc<std::sync::Mutex<crate::AppState>>>, changes: Vec<(std::path::PathBuf, Vec<String>)>, add: bool) -> Result<(), String> {
    let mut s = state.lock().unwrap();
    change(&mut s, changes, add, crate::save_state).map_err(|e| e.to_string())
}

pub(crate) fn change(s: &mut crate::AppState, changes: Vec<(std::path::PathBuf, Vec<String>)>, add: bool, save: impl FnOnce(&crate::AppState) -> std::io::Result<()>) -> std::io::Result<()> {
    if changes.is_empty() { return Ok(()); }
    let before = (s.custom_tag_catalog.clone(), s.mod_tags_by_key.clone(), s.mod_tags.clone(), s.mod_tags_migrated.clone());
    for (path, edits) in changes {
        let mut tags = of(s, &path);
        if add {
            s.custom_tag_catalog.extend(edits.iter().cloned());
            tags.extend(edits);
            tags.sort();
            tags.dedup();
        } else {
            tags.retain(|t| !edits.contains(t));
        }
        set(s, &path, tags);
    }
    if add {
        s.custom_tag_catalog.sort();
        s.custom_tag_catalog.dedup();
    }
    if let Err(e) = save(s) {
        (s.custom_tag_catalog, s.mod_tags_by_key, s.mod_tags, s.mod_tags_migrated) = before;
        return Err(e);
    }
    Ok(())
}

/// Where a deleted tag was, for Undo: its keys in both maps.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct DeletedTag { tag: String, keys: Vec<String>, names: Vec<String> }

/// A single save covers the catalog and both tag maps, including mods outside the current install.
pub(crate) fn delete_everywhere(s: &mut crate::AppState, tags: Vec<String>, save: impl FnOnce(&crate::AppState) -> std::io::Result<()>) -> std::io::Result<Vec<DeletedTag>> {
    let mut deleted: std::collections::BTreeMap<_, _> = tags.into_iter().map(|tag| {
        (tag.clone(), DeletedTag { tag, keys: Vec::new(), names: Vec::new() })
    }).collect();
    if deleted.is_empty() { return Ok(Vec::new()); }
    let before = (s.custom_tag_catalog.clone(), s.mod_tags_by_key.clone(), s.mod_tags.clone());
    s.custom_tag_catalog.retain(|t| !deleted.contains_key(t));
    for (map, legacy) in [(&mut s.mod_tags_by_key, false), (&mut s.mod_tags, true)] {
        map.retain(|key, list| {
            list.retain(|tag| {
                let Some(d) = deleted.get_mut(tag) else { return true };
                if legacy { d.names.push(key.clone()); } else { d.keys.push(key.clone()); }
                false
            });
            !legacy || !list.is_empty() // an empty keyed list can hold its place until migration
        });
    }
    if let Err(e) = save(s) {
        (s.custom_tag_catalog, s.mod_tags_by_key, s.mod_tags) = before;
        return Err(e);
    }
    Ok(deleted.into_values().collect())
}

/// Undo of `delete_everywhere`: the tags go back where they were, beside any added since.
#[tauri::command]
pub async fn restore_deleted_tags(state: tauri::State<'_, std::sync::Arc<std::sync::Mutex<crate::AppState>>>, deleted: Vec<DeletedTag>) -> Result<(), String> {
    let mut s = state.lock().unwrap();
    let before = (s.custom_tag_catalog.clone(), s.mod_tags_by_key.clone(), s.mod_tags.clone());
    put_back(&mut s, deleted);
    if let Err(e) = crate::save_state(&s) {
        (s.custom_tag_catalog, s.mod_tags_by_key, s.mod_tags) = before;
        return Err(e.to_string());
    }
    Ok(())
}

fn put_back(s: &mut crate::AppState, deleted: Vec<DeletedTag>) {
    let add = |list: &mut Vec<String>, tag: &String| if !list.contains(tag) { list.push(tag.clone()); list.sort(); };
    for d in deleted {
        add(&mut s.custom_tag_catalog, &d.tag);
        for k in d.keys { add(s.mod_tags_by_key.entry(k).or_default(), &d.tag); }
        for n in d.names { add(s.mod_tags.entry(n).or_default(), &d.tag); }
    }
}

/// The tags key of a mod path: xtra_dupes::key under the mods folder.
pub fn key(s: &crate::AppState, path: &Path) -> String {
    crate::xtra_dupes::key(&s.game_path, path)
}

/// An old-map name not copied into the new map yet.
pub fn unmigrated(s: &crate::AppState, legacy: &str) -> bool {
    s.mod_tags.contains_key(legacy) && !s.mod_tags_migrated.contains(legacy)
}

/// A mod's tags: by its key, else (its name not migrated yet) its name's old tags.
pub fn of(s: &crate::AppState, path: &Path) -> Vec<String> {
    if let Some(t) = s.mod_tags_by_key.get(&key(s, path)) {
        return t.clone();
    }
    let legacy = crate::get_mod_key(path);
    if unmigrated(s, &legacy) { s.mod_tags[&legacy].clone() } else { Vec::new() }
}

/// Drops the tags of a mod that was just deleted, unless another copy of it here or in another install still has them.
pub(crate) fn deleted(s: &mut crate::AppState, path: &Path, save: impl FnOnce(&crate::AppState) -> std::io::Result<()>) -> std::io::Result<()> {
    let own = key(s, path);
    // with no tags kept under either name there is nothing to drop, and the settings need no write
    if !s.mod_tags_by_key.contains_key(&own) && !s.mod_tags.contains_key(&crate::get_mod_key(path)) {
        return Ok(());
    }
    let vacant = path.parent().and_then(|d| d.read_dir().ok()).is_some_and(|mut entries| entries.all(|e|
        e.is_ok_and(|e| !crate::xtra_bundle::is_main(&e.path()) || key(s, &e.path()) != own)));
    if !path.starts_with(&s.game_path) || !vacant || crate::xtra_fingerprints::is_away(s, &own) {
        return Ok(());
    }
    set(s, path, vec![]);
    save(s)
}

/// Sets a mod's tags (none removes the entry) and mirrors its name into the old map.
pub fn set(s: &mut crate::AppState, path: &Path, tags: Vec<String>) {
    let k = key(s, path);
    if tags.is_empty() && !unmigrated(s, &crate::get_mod_key(path)) {
        s.mod_tags_by_key.remove(&k);
    } else {
        s.mod_tags_by_key.insert(k, tags); // an empty list too, while its name's old tags wait: they never come back here
    }
    mirror(s, path);
}

/// copies the old name's tags to every mod of that name, and marks the name migrated, so a new tag cannot reach a namesake through it
/// A name whose old tags are not migrated yet is left alone, since the migration must still give them to every mod of that name
pub fn mirror(s: &mut crate::AppState, path: &Path) {
    let legacy = crate::get_mod_key(path);
    if unmigrated(s, &legacy) {
        return;
    }
    let k = key(s, path);
    let name = &k[k.rfind('|').map_or(0, |i| i + 1)..];
    let mut all: Vec<String> = s.mod_tags_by_key.iter().filter(|(o, _)| o.rsplit('|').next() == Some(name)).flat_map(|(_, t)| t.clone()).collect();
    all.sort();
    all.dedup();
    if all.is_empty() {
        s.mod_tags.remove(&legacy);
    } else {
        s.mod_tags.insert(legacy.clone(), all);
    }
    s.mod_tags_migrated.insert(legacy);
}

/// a mod's tags follow it to new; copy keeps them at old too; false when nothing moved
pub fn moved(s: &mut crate::AppState, old: &Path, new: &Path, copy: bool) -> bool {
    let (from, to) = (key(s, old), key(s, new));
    // an empty list only holds a key's place while its old tags wait (`set`): not tags of its own
    if from == to || s.mod_tags_by_key.get(&to).is_some_and(|t| !t.is_empty()) {
        return false;
    }
    let t = if copy { s.mod_tags_by_key.get(&from).cloned() } else { s.mod_tags_by_key.remove(&from) };
    t.map(|t| s.mod_tags_by_key.insert(to, t)).is_some()
}

fn has_tags(s: &crate::AppState, key: &str) -> bool {
    s.mod_tags_by_key.get(key).is_some_and(|t| !t.is_empty())
}

/// A move or rename after its files landed. A displaced mod's tags are kept with its trash entry.
pub fn placed(s: &mut crate::AppState, old: &Path, new: &Path, replaced: bool) -> bool {
    if replaced && key(s, old) != key(s, new) {
        let incoming = of(s, old);
        set(s, old, incoming);
        set(s, new, Vec::new());
    }
    let changed = renamed(s, old, new, false);
    crate::xtra_fingerprints::renamed(s, old, new) || changed || replaced
}

/// Saves what followed a move that is done already: a failure is said, and the next save tries again.
pub(crate) fn save(s: &crate::AppState) {
    if let Err(e) = crate::save_state(s) {
        crate::ui_log::warn("Mods", format!("The mod has its new name, but its tags could not be saved yet: {e}"));
    }
}

/// an in-app rename, move, update or priority change: the tags follow the mod to its new key, and the old map mirrors both names
/// Old tags not migrated yet go to the new key and stay under the old name, never the new one, where namesakes would take them. True when anything changed
pub fn renamed(s: &mut crate::AppState, old: &Path, new: &Path, copy: bool) -> bool {
    let copy = copy || crate::xtra_fingerprints::is_away(s, &key(s, old)); // another install still has it under its old name
    let (at, gone_to) = (key(s, old), key(s, new));
    let free = !has_tags(s, &gone_to);
    let mut changed = moved(s, old, new, copy);
    let (from, to) = (crate::get_mod_key(old), crate::get_mod_key(new));
    if unmigrated(s, &from) {
        let k = key(s, new);
        if !s.mod_tags_by_key.contains_key(&k) {
            let t = s.mod_tags[&from].clone();
            s.mod_tags_by_key.insert(k, t);
            changed = true;
        }
    } else if changed || from != to {
        mirror(s, old);
    }
    // a tag added before the next scan is its own too, unless its name already had tags, since the scan must decide whose those are
    if at != gone_to {
        crate::xtra_fingerprints::tags_moved(s, &[(at, (gone_to, free))].into());
    }
    if changed || from != to {
        mirror(s, new);
        changed = true;
    }
    changed
}

/// applies tag moves for files a command moved, and saves; skipped when the mods folder changed, as keys are relative to it
pub fn after_move(state: &std::sync::Mutex<crate::AppState>, root: &Path, change: impl FnOnce(&mut crate::AppState) -> bool) {
    let mut s = state.lock().unwrap();
    if s.game_path == root && change(&mut s) {
        save(&s);
    }
}

/// tags of every mod in a moved folder follow it; true when there were any mods or tags
pub fn folder_moved(s: &mut crate::AppState, old: &str, new: &str) -> bool {
    let (old, new) = (old.trim_matches('/').to_lowercase(), new.trim_matches('/').to_lowercase());
    if old == new {
        return false; // only its case changed
    }
    let under = |k: &String| k.strip_prefix(old.as_str()).filter(|r| r.starts_with('|') || r.starts_with('/')).map(|r| (k.clone(), format!("{new}{r}")));
    let mods = crate::xtra_fingerprints::here(s);
    let keys: std::collections::BTreeSet<(String, String)> = s.mod_tags_by_key.keys().chain(&mods).filter_map(under).collect();
    let any = !keys.is_empty();
    let notes = keys.iter().map(|(from, to)| (from.clone(), (to.clone(), !has_tags(s, to)))).collect();
    for (from, to) in keys {
        if !s.mod_tags_by_key.contains_key(&to) {
            let kept = crate::xtra_fingerprints::is_away(s, &from); // for a mod another install has there
            let t = if kept { s.mod_tags_by_key.get(&from).cloned() } else { s.mod_tags_by_key.remove(&from) };
            if let Some(t) = t {
                s.mod_tags_by_key.insert(to.clone(), t);
            }
        }
    }
    crate::xtra_fingerprints::tags_moved(s, &notes); // as `renamed`
    any
}

/// copies the old map's names into the new map for the mods of a whole scan of root (a scan that missed a folder never migrates), each once
/// A key that already has tags keeps them. Nothing happens when the game path is no longer root. True when anything changed
pub fn migrate(s: &mut crate::AppState, root: &Path, paths: &[std::path::PathBuf]) -> bool {
    if s.game_path != root {
        return false;
    }
    let mut changed = false;
    for p in paths {
        let legacy = crate::get_mod_key(p);
        if s.mod_tags_migrated.contains(&legacy) {
            continue;
        }
        if let Some(t) = s.mod_tags.get(&legacy).cloned() {
            let k = key(s, p);
            s.mod_tags_by_key.entry(k).or_insert(t);
            changed = true;
        }
    }
    // every path is marked, so a name in two folders gives both its tags
    for p in paths {
        let legacy = crate::get_mod_key(p);
        if s.mod_tags.contains_key(&legacy) {
            changed |= s.mod_tags_migrated.insert(legacy);
            let k = key(s, p);
            if s.mod_tags_by_key.get(&k).is_some_and(Vec::is_empty) {
                s.mod_tags_by_key.remove(&k);
                changed = true;
            }
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn st() -> crate::AppState {
        crate::AppState { game_path: PathBuf::from("C:/G/~mods"), ..Default::default() }
    }
    fn root() -> PathBuf {
        PathBuf::from("C:/G/~mods")
    }
    fn p(rel: &str) -> PathBuf {
        PathBuf::from("C:/G/~mods").join(rel)
    }

    #[test]
    fn a_deleted_mod_takes_its_tags_and_only_then_are_the_settings_saved() {
        let d = tempfile::tempdir().unwrap();
        let mut s = crate::AppState { game_path: d.path().to_path_buf(), ..Default::default() };
        let (plain, tagged, old) = (d.path().join("Plain_P.pak"), d.path().join("Tagged_P.pak"), d.path().join("Old_P.pak"));
        set(&mut s, &tagged, vec!["t".into()]);
        s.mod_tags.insert("Old".into(), vec!["o".into()]); // from before tags were kept by folder
        let mut drop_tags = |path: &Path, s: &mut crate::AppState| {
            let saves = std::cell::Cell::new(0);
            deleted(s, path, |_| { saves.set(saves.get() + 1); Ok(()) }).unwrap();
            (saves.get(), of(s, path))
        };
        assert_eq!(drop_tags(&plain, &mut s), (0, vec![]), "nothing to drop, nothing to save");
        std::fs::write(tagged.with_extension("bak_repak"), "").unwrap();
        assert_eq!(drop_tags(&tagged, &mut s), (0, vec!["t".to_string()]), "its off copy is still there");
        std::fs::remove_file(tagged.with_extension("bak_repak")).unwrap();
        assert_eq!(drop_tags(&tagged, &mut s), (1, vec![]));
        assert_eq!(drop_tags(&old, &mut s), (1, vec![]), "the old name's too");
        assert_eq!(s.mod_tags["Old"], ["o"], "which another mod of that name can still take");
    }
    fn tags(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn batch_tags_keep_namesakes_separate_and_undo_a_failed_save() {
        let mut s = st();
        let (a, b) = (p("A/Skin.pak"), p("B/Skin.pak"));
        let edits = || vec![(a.clone(), tags(&["red", "red"])), (b.clone(), tags(&["blue"]))];
        let mut saves = 0;
        change(&mut s, edits(), true, |_| { saves += 1; Ok(()) }).unwrap();
        assert_eq!(saves, 1);
        assert_eq!(of(&s, &a), tags(&["red"]));
        assert_eq!(of(&s, &b), tags(&["blue"]));
        assert_eq!(s.custom_tag_catalog, tags(&["blue", "red"]));
        let before = serde_json::to_value(&s).unwrap();
        assert!(change(&mut s, edits(), false, |_| Err(std::io::Error::other("full"))).is_err());
        assert_eq!(serde_json::to_value(&s).unwrap(), before);
        change(&mut s, edits(), false, |_| Ok(())).unwrap();
        assert!(of(&s, &a).is_empty() && of(&s, &b).is_empty());
    }

    #[test]
    fn deleting_all_tags_saves_once_or_leaves_all_tags() {
        let mut s = st();
        let path = p("A/Skin.pak");
        let all = tags(&["blue", "red"]);
        change(&mut s, vec![(path.clone(), all.clone())], true, |_| Ok(())).unwrap();
        let before = serde_json::to_value(&s).unwrap();
        let fail = |s: &crate::AppState| if s.custom_tag_catalog.is_empty() { Err(std::io::Error::other("full")) } else { Ok(()) };
        assert!(delete_everywhere(&mut s, all.clone(), fail).is_err());
        assert_eq!(serde_json::to_value(&s).unwrap(), before);
        let mut saves = 0;
        let undo = delete_everywhere(&mut s, all, |_| { saves += 1; Ok(()) }).unwrap();
        assert_eq!(saves, 1);
        assert!(of(&s, &path).is_empty() && s.custom_tag_catalog.is_empty());
        put_back(&mut s, undo);
        assert_eq!(serde_json::to_value(&s).unwrap(), before);
    }

    #[test]
    fn a_deleted_tag_leaves_every_mod_and_comes_back_when_the_save_fails() {
        let mut s = st();
        let (a, b) = (p("A/Skin.pak"), p("B/Other.pak"));
        change(&mut s, vec![(a.clone(), tags(&["blue", "red"])), (b.clone(), tags(&["red"]))], true, |_| Ok(())).unwrap();
        s.mod_tags.insert("Waiting".into(), tags(&["red"]));
        let before = serde_json::to_value(&s).unwrap();
        assert!(delete_everywhere(&mut s, tags(&["red"]), |_| Err(std::io::Error::other("full"))).is_err());
        assert_eq!(serde_json::to_value(&s).unwrap(), before);
        let undo = delete_everywhere(&mut s, tags(&["red"]), |_| Ok(())).unwrap();
        assert_ne!(serde_json::to_value(&s).unwrap(), before);
        put_back(&mut s, undo);
        assert_eq!(serde_json::to_value(&s).unwrap(), before, "Undo puts it back on every mod, listed or not");
        delete_everywhere(&mut s, tags(&["red"]), |_| Ok(())).unwrap();
        assert_eq!(s.custom_tag_catalog, tags(&["blue"]));
        assert_eq!(of(&s, &a), tags(&["blue"]));
        assert!(of(&s, &b).is_empty());
        migrate(&mut s, &root(), &[a, b, p("Waiting.pak")]);
        assert!(of(&s, &p("Waiting.pak")).is_empty(), "a name not migrated yet does not bring it back");
    }

    #[test]
    fn replace_before_migration_keeps_the_incoming_tags() {
        let mut s = st();
        let (old, new) = (p("A.pak"), p("B.pak"));
        s.mod_tags.insert(crate::get_mod_key(&old), tags(&["incoming"]));
        s.mod_tags.insert(crate::get_mod_key(&new), tags(&["displaced"]));
        placed(&mut s, &old, &new, true);
        assert_eq!(of(&s, &new), tags(&["incoming"]));
    }

    #[test]
    fn a_mods_folder_picked_during_a_move_gets_none_of_its_tags() {
        let state = std::sync::Mutex::new(st());
        set(&mut state.lock().unwrap(), &p("A/Skin.pak"), tags(&["red"]));
        let moved = |s: &mut crate::AppState| folder_moved(s, "A", "B");
        state.lock().unwrap().game_path = PathBuf::from("D:/other/~mods");
        after_move(&state, &root(), moved);
        state.lock().unwrap().game_path = root();
        assert_eq!(of(&state.lock().unwrap(), &p("A/Skin.pak")), tags(&["red"]));
        after_move(&state, &root(), moved);
        assert_eq!(of(&state.lock().unwrap(), &p("B/Skin.pak")), tags(&["red"]));
        assert!(!moved(&mut state.lock().unwrap()), "nothing left to follow");
    }

    #[test]
    fn migration_gives_a_name_in_two_folders_to_both_and_keeps_unmatched_names() {
        let mut s = st();
        s.mod_tags.insert("Skin".into(), tags(&["red"]));
        s.mod_tags.insert("Gone".into(), tags(&["old"]));
        let paths = [p("A/Skin_9999999_P.pak"), p("B/Skin.bak_repak"), p("Other.pak")];
        assert!(migrate(&mut s, &root(), &paths));
        assert_eq!(of(&s, &paths[0]), tags(&["red"]));
        assert_eq!(of(&s, &paths[1]), tags(&["red"]));
        assert!(of(&s, &paths[2]).is_empty());
        assert_eq!(s.mod_tags["Gone"], tags(&["old"]), "the old map is never changed by a migration");
        assert!(!s.mod_tags_migrated.contains("Gone"), "a name no mod has waits for one");
        // once: removing one folder's tags never brings them back from the old map
        set(&mut s, &paths[0], vec![]);
        assert!(!migrate(&mut s, &root(), &paths) && of(&s, &paths[0]).is_empty());
        // the gone name's mod comes back
        assert!(migrate(&mut s, &root(), &[p("C/Gone.pak")]));
        assert_eq!(of(&s, &p("C/Gone.pak")), tags(&["old"]));
    }

    #[test]
    fn before_the_migration_a_mod_shows_and_keeps_its_old_tags() {
        let mut s = st();
        s.mod_tags.insert("Skin".into(), tags(&["red"]));
        assert_eq!(of(&s, &p("A/Skin.pak")), tags(&["red"]), "a scan that missed a folder never migrated it");
        set(&mut s, &p("A/Skin.pak"), tags(&["red", "new"]));
        assert_eq!(s.mod_tags["Skin"], tags(&["red"]), "the old map keeps the name's tags for the migration");
        assert!(migrate(&mut s, &root(), &[p("A/Skin.pak"), p("B/Skin.pak")]));
        assert_eq!(of(&s, &p("A/Skin.pak")), tags(&["red", "new"]));
        assert_eq!(of(&s, &p("B/Skin.pak")), tags(&["red"]));
        // a scan of another mods folder (the game path changed meanwhile) migrates nothing
        let mut other = st();
        other.mod_tags.insert("Skin".into(), tags(&["red"]));
        assert!(!migrate(&mut other, &PathBuf::from("D:/old"), &[PathBuf::from("D:/old/Skin.pak")]) && other.mod_tags_migrated.is_empty());
    }

    #[test]
    fn an_update_or_priority_change_never_hands_a_namesakes_tags_to_another_mod() {
        // A/Skin untagged, B/Skin tagged: the old map's "Skin" holds B's tags
        let mut s = st();
        set(&mut s, &p("B/Skin.pak"), tags(&["b"]));
        renamed(&mut s, &p("A/Skin.pak"), &p("A/Skin_vfx.pak"), true);
        migrate(&mut s, &root(), &[p("A/Skin.pak"), p("A/Skin_vfx.pak"), p("B/Skin.pak")]);
        assert!(of(&s, &p("A/Skin_vfx.pak")).is_empty() && of(&s, &p("A/Skin.pak")).is_empty());
        // clearing "!" on a tagged A/!Skin while an untagged B/Skin exists
        let mut s = st();
        set(&mut s, &p("A/!Skin.pak"), tags(&["a"]));
        renamed(&mut s, &p("A/!Skin.pak"), &p("A/Skin.pak"), false);
        migrate(&mut s, &root(), &[p("A/Skin.pak"), p("B/Skin.pak")]);
        assert_eq!(of(&s, &p("A/Skin.pak")), tags(&["a"]));
        assert!(of(&s, &p("B/Skin.pak")).is_empty());
        // before the migration: the renamed mod keeps its old tags, and its old name's other mods still get them
        let mut s = st();
        s.mod_tags.insert("Old".into(), tags(&["o"]));
        renamed(&mut s, &p("A/Old.pak"), &p("A/New.pak"), false);
        assert_eq!(of(&s, &p("A/New.pak")), tags(&["o"]));
        migrate(&mut s, &root(), &[p("A/New.pak"), p("B/New.pak"), p("B/Old.pak")]);
        assert!(of(&s, &p("B/New.pak")).is_empty());
        assert_eq!(of(&s, &p("B/Old.pak")), tags(&["o"]));
    }

    #[test]
    fn the_last_old_tag_removed_before_the_migration_stays_removed() {
        let mut s = st();
        s.mod_tags.insert("Skin".into(), tags(&["red"]));
        set(&mut s, &p("A/Skin.pak"), vec![]);
        assert!(of(&s, &p("A/Skin.pak")).is_empty());
        migrate(&mut s, &root(), &[p("A/Skin.pak"), p("B/Skin.pak")]);
        assert!(of(&s, &p("A/Skin.pak")).is_empty());
        assert_eq!(of(&s, &p("B/Skin.pak")), tags(&["red"]));
    }

    #[test]
    fn an_emptied_key_never_keeps_another_mods_tags_out() {
        let mut s = st();
        s.mod_tags.insert("Skin".into(), tags(&["red"]));
        set(&mut s, &p("A/Skin.pak"), vec![]);
        migrate(&mut s, &root(), &[p("A/Skin.pak")]);
        assert!(!s.mod_tags_by_key.contains_key("a|skin"), "the place holder goes with the migration");
        // and before it: a tagged mod moved onto an emptied key brings its tags
        let mut s = st();
        s.mod_tags.insert("Skin".into(), tags(&["red"]));
        set(&mut s, &p("A/Skin.pak"), vec![]);
        s.mod_tags_by_key.insert("b|skin".into(), tags(&["b"]));
        assert!(moved(&mut s, &p("B/Skin.pak"), &p("A/Skin.pak"), false));
        assert_eq!(of(&s, &p("A/Skin.pak")), tags(&["b"]));
    }

    #[test]
    fn a_rename_mirrors_both_names_into_the_old_map() {
        let mut s = st();
        set(&mut s, &p("A/Skin.pak"), tags(&["a"]));
        set(&mut s, &p("B/Skin.pak"), tags(&["b"]));
        assert!(moved(&mut s, &p("A/Skin.pak"), &p("A/Hat.pak"), false));
        mirror(&mut s, &p("A/Skin.pak"));
        mirror(&mut s, &p("A/Hat.pak"));
        assert_eq!(s.mod_tags["Skin"], tags(&["b"]));
        assert_eq!(s.mod_tags["Hat"], tags(&["a"]));
        // an untagged B/Hat gets nothing from the old map after an old-format save
        s.mod_tags_by_key.clear();
        s.mod_tags_migrated.clear();
        migrate(&mut s, &root(), &[p("A/Hat.pak"), p("B/Skin.pak")]);
        assert_eq!(of(&s, &p("B/Skin.pak")), tags(&["b"]));
    }

    #[test]
    fn same_names_in_two_folders_hold_their_own_tags_and_the_old_map_gets_both() {
        let mut s = st();
        set(&mut s, &p("A/Skin.pak"), tags(&["a"]));
        set(&mut s, &p("B/Skin.pak"), tags(&["b"]));
        assert_eq!(of(&s, &p("A/Skin.pak")), tags(&["a"]));
        assert_eq!(of(&s, &p("B/Skin.pak")), tags(&["b"]));
        assert_eq!(s.mod_tags["Skin"], tags(&["a", "b"]));
        // a new name tagged in one folder never reaches its namesake through the old map
        assert!(!migrate(&mut s, &root(), &[p("A/Skin.pak"), p("C/Skin.pak")]));
        assert!(of(&s, &p("C/Skin.pak")).is_empty());
        set(&mut s, &p("A/Skin.pak"), vec![]);
        set(&mut s, &p("B/Skin.pak"), vec![]);
        assert!(!s.mod_tags.contains_key("Skin"));
    }

    #[test]
    fn tags_follow_in_app_moves_and_folder_moves() {
        let mut s = st();
        set(&mut s, &p("A/Skin.pak"), tags(&["a"]));
        set(&mut s, &p("A/Sub/Hat.pak"), tags(&["h"]));
        set(&mut s, &p("AB/Skin.pak"), tags(&["ab"]));
        assert!(moved(&mut s, &p("A/Skin.pak"), &p("Skin.pak"), false));
        assert_eq!(of(&s, &p("Skin.pak")), tags(&["a"]));
        assert!(!moved(&mut s, &p("AB/Skin.pak"), &p("Skin.pak"), false), "never over another mod's tags");
        folder_moved(&mut s, "A", "Z/A");
        assert_eq!(of(&s, &p("Z/A/Sub/Hat.pak")), tags(&["h"]));
        assert_eq!(of(&s, &p("AB/Skin.pak")), tags(&["ab"]), "a folder that only starts with the name stays");
    }
}
