//! repakxtra: VFX mods the layout scan cannot judge are not decoded again at each start (repakxtra-vfx-layout.json holds true and false only)
//! Asked again when the files, game, USMAP or parser change, or on the Mod Updater's Scan. Two starts must find it, since one start's full disk looks the same
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Layout key (xtra_niagara.rs layout_key_in) with the .ucas -> how many starts could not judge it.
pub(crate) type Unjudged = HashMap<String, u32>;

const STARTS: u32 = 2;

/// A mod's key here: its layout key with each .ucas, which a repair can replace alone.
pub(crate) fn key(layout_key: &str, utoc: &Path) -> String {
    let parts = crate::xtra_uat_cli::files_of(utoc).unwrap_or_default();
    let at = |t: std::time::SystemTime| t.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    parts.iter().skip(1).fold(layout_key.to_string(), |k, (_, size, t)| format!("{k}|{size}|{}", at(*t)))
}

/// The ones this start has noted: each is counted once in a start, and not decoded again in it.
static NOTED: std::sync::Mutex<Option<std::collections::HashSet<String>>> = std::sync::Mutex::new(None);

/// Whether enough starts could not judge it, or this one could not.
pub(crate) fn given_up(all: &Unjudged, key: &str) -> bool {
    all.get(key).is_some_and(|n| *n >= STARTS) || NOTED.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|s| s.contains(key))
}

/// The Mod Updater's Scan asks for these mods (checked_key) again: not given up on in this start any more.
pub(crate) fn forget(utocs: &std::collections::HashSet<String>) {
    if let Some(noted) = NOTED.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        noted.retain(|k| !k.split_once('|').is_some_and(|(path, _)| utocs.contains(path)));
    }
}

pub(crate) fn note(all: &mut Unjudged, key: String) {
    NOTED.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().insert(key.clone());
    *all.entry(key).or_default() += 1;
}

pub(crate) fn store() -> PathBuf {
    crate::app_dir().join("repakxtra-vfx-unjudged.json")
}

pub(crate) fn load(store: &Path) -> Unjudged {
    std::fs::read(store).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub(crate) fn save(store: &Path, all: &Unjudged) {
    let tmp = store.with_extension("json.tmp");
    if let Err(e) = std::fs::write(&tmp, serde_json::to_vec(all).unwrap_or_default()).and_then(|_| std::fs::rename(&tmp, store)) {
        log::warn!("[vfx layout] could not save what cannot be judged: {e}");
    }
}

/// a plugin mount is extracted under Marvel/Plugins/, so the check must look for it there
pub(crate) fn written_rel(rel: &str) -> String {
    let rel = rel.trim_start_matches("../");
    match rel.split_once('/') {
        Some((mount, rest)) if mount.eq_ignore_ascii_case("Game") => format!("Marvel/Content/{rest}"),
        // a mod's own folder that holds a Content folder is no mount
        Some((_, rest)) if rest.get(..8).is_some_and(|r| r.eq_ignore_ascii_case("content/")) => rel.to_string(),
        Some((mount, rest)) if !["marvel", "engine", "content"].contains(&mount.to_ascii_lowercase().as_str()) => format!("Marvel/Plugins/{mount}/Content/{rest}"),
        _ => rel.to_string(),
    }
}

/// Where the game keeps a package a mod roots at Content/ alone, as vanillaRel in pipeline.ts maps it.
pub(crate) fn game_rel(rel: &str) -> std::borrow::Cow<'_, str> {
    if rel.get(..8).is_some_and(|r| r.eq_ignore_ascii_case("content/")) { format!("Marvel/{rel}").into() } else { rel.into() }
}

/// true only when the game's copies decode and the mod's copy does not, so the mod's copy is at fault
/// Any other failure (an extract that missed a file, a file in use, a full disk, no tool) gives false, so it is asked again
pub(crate) async fn repeats(usmap: &str, work: &Path, vanilla: &Path, probes: &[String]) -> bool {
    let probes = &probes[..probes.len().min(3)];
    let (both, json) = (work.join("again"), work.join("again_json"));
    if !stage_both(work, vanilla, probes, &both) {
        return false;
    }
    // what came out says it: the tool calls the whole call failed when one file of it is
    let _ = crate::xtra_niagara::to_json(usmap, &both, &json, &crate::vfx_updater::progress::NoOpProgressSink).await;
    only_the_mods_fail(&json, probes)
}

/// each copy is staged alone in its own folder as old_layout_of decodes it, false if one is not whole
fn stage_both(work: &Path, vanilla: &Path, probes: &[String], to: &Path) -> bool {
    let len = |dir: &Path, r: &str, x: &str| std::fs::metadata(dir.join(format!("{r}.{x}"))).ok().map(|m| m.len());
    let mut list = Vec::new();
    let _ = std::fs::remove_dir_all(to);
    for (side, from) in [("game", vanilla.join("niagara_extract")), ("mod", work.join("layout_extract"))] {
        for (i, r) in probes.iter().enumerate() {
            let dir = to.join(format!("{side}{i}"));
            let staged = crate::xtra_niagara::stage(&from, &dir, std::slice::from_ref(r), true).is_ok();
            if !staged || ["uasset", "uexp"].iter().any(|x| { let n = len(&from, r, x); n.is_none() || len(&dir, r, x) != n }) {
                return false;
            }
            list.push(format!("{side}{i}/{r}"));
        }
    }
    !probes.is_empty() && std::fs::write(to.join("uasset_list.txt"), list.join("\n")).is_ok()
}

/// Every one of the game's came out of that decode, and one of the mod's did not.
fn only_the_mods_fail(json: &Path, probes: &[String]) -> bool {
    let read = |side: &str| probes.iter().enumerate().filter(|(i, r)| crate::xtra_niagara::read_json(&json.join(format!("{side}{i}")).join(format!("{r}.json"))).is_ok()).count();
    read("game") == probes.len() && read("mod") < probes.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn written_rel_keeps_content_root_without_wrapping_as_plugin() {
        assert_eq!(written_rel("../../../Content/Marvel/VFX/Particles/NS_Foo"), "Content/Marvel/VFX/Particles/NS_Foo");
        assert_eq!(written_rel("Marvel/Content/Marvel/VFX/Particles/NS_Foo"), "Marvel/Content/Marvel/VFX/Particles/NS_Foo");
        assert_eq!(written_rel("Game/Marvel/VFX/Particles/NS_Foo"), "Marvel/Content/Marvel/VFX/Particles/NS_Foo");
        assert_eq!(written_rel("MarvelGAS/Marvel/VFX/Particles/NS_Foo"), "Marvel/Plugins/MarvelGAS/Content/Marvel/VFX/Particles/NS_Foo");
        assert_eq!(game_rel("Content/Marvel/VFX/Particles/NS_Foo"), "Marvel/Content/Marvel/VFX/Particles/NS_Foo");
        for same in ["Marvel/Content/Marvel/VFX/Particles/NS_Foo", "Marvel/Plugins/P/Content/A", "Contents/A", "Ünï"] { assert_eq!(game_rel(same), same); }
    }

    #[test]
    fn an_error_is_kept_only_when_the_games_copies_decode_beside_it() {
        let d = tempfile::tempdir().unwrap();
        let (work, vanilla, to, json) = (d.path().join("work"), d.path().join("vanilla"), d.path().join("to"), d.path().join("json"));
        let probes: Vec<String> = ["A", "B"].iter().map(|n| format!("Marvel/Content/VFX/NS_{n}")).collect();
        let put = |p: PathBuf, text: &str| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };
        let staged = || stage_both(&work, &vanilla, &probes, &to);
        assert!(!staged(), "nothing was extracted");
        for r in &probes {
            for x in ["uasset", "uexp"] {
                put(vanilla.join("niagara_extract").join(format!("{r}.{x}")), "game");
            }
        }
        assert!(!staged(), "the mod's extract failed, or its file was in use");
        for r in &probes {
            put(work.join("layout_extract").join(format!("{r}.uasset")), "mod");
        }
        assert!(!staged(), "its packages came out half");
        for r in &probes {
            put(work.join("layout_extract").join(format!("{r}.uexp")), "mod");
        }
        assert!(staged());
        assert_eq!(std::fs::read_to_string(to.join("uasset_list.txt")).unwrap().lines().count(), 4);
        assert_eq!(std::fs::read_to_string(to.join("mod1").join(format!("{}.uexp", probes[1]))).unwrap(), "mod");
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let _held = std::fs::OpenOptions::new().read(true).share_mode(0).open(work.join("layout_extract").join(format!("{}.uexp", probes[0]))).unwrap();
            assert!(!staged(), "a scanner holds one of them");
        }
        assert!(!stage_both(&work, &vanilla, &[], &to));
        assert!(!only_the_mods_fail(&json, &probes), "no decode ran");
        let out = |side: &str, i: usize, text: &str| put(json.join(format!("{side}{i}")).join(format!("{}.json", probes[i])), text);
        out("game", 0, "{}");
        out("mod", 0, "{}");
        assert!(!only_the_mods_fail(&json, &probes), "the tool did not decode the game's own either");
        out("game", 1, "{}");
        assert!(only_the_mods_fail(&json, &probes));
        out("mod", 1, "{}");
        assert!(!only_the_mods_fail(&json, &probes), "this time it decodes: what failed has passed");
        out("mod", 1, "{");
        assert!(only_the_mods_fail(&json, &probes), "cut short is not decoded");
    }

    #[test]
    fn a_package_is_looked_for_where_the_extract_writes_it() {
        for (listed, written) in [
            ("Marvel/Content/Marvel/VFX/NS_A", "Marvel/Content/Marvel/VFX/NS_A"),
            ("Game/Marvel/VFX/NS_A", "Marvel/Content/Marvel/VFX/NS_A"),
            ("MarvelGAS/Marvel/VFX/NS_A", "Marvel/Plugins/MarvelGAS/Content/Marvel/VFX/NS_A"),
            ("../../../Marvel/Plugins/MarvelGAS/Content/Marvel/VFX/NS_A", "Marvel/Plugins/MarvelGAS/Content/Marvel/VFX/NS_A"),
            ("Engine/Content/NS_A", "Engine/Content/NS_A"),
            ("../../../Skin_Bows/Content/Marvel/VFX/NS_A", "Skin_Bows/Content/Marvel/VFX/NS_A"),
            ("NS_A", "NS_A"),
        ] {
            assert_eq!(written_rel(listed), written);
        }
    }

    #[test]
    fn what_cannot_be_judged_is_saved_whole_and_a_file_that_is_not_one_is_none() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("u.json");
        assert!(load(&file).is_empty());
        let utoc = d.path().join("A_P.utoc");
        std::fs::write(&utoc, b"toc").unwrap();
        std::fs::write(utoc.with_extension("ucas"), b"one").unwrap();
        let k = key("c:/m/a_p.utoc|1|2|usmap|build", &utoc);
        let mut all = Unjudged::new();
        note(&mut all, k.clone());
        assert!(all[&k] == 1 && given_up(&all, &k), "not decoded again in this start");
        all.remove(&k);
        assert!(given_up(&all, &k), "also when the count could not be saved");
        forget(&std::collections::HashSet::from(["c:/m/a.utoc".into(), "c:/m/a_p.uto".into()]));
        assert!(given_up(&all, &k), "another mod's Scan");
        forget(&std::collections::HashSet::from(["c:/m/a_p.utoc".into()]));
        assert!(!given_up(&all, &k), "the Mod Updater's Scan asked for it");
        note(&mut all, k.clone());
        assert_eq!(all[&k], 1);
        let other_start = k.replace("a_p", "b_p");
        all.insert(other_start.clone(), 1);
        assert!(!given_up(&all, &other_start), "one start is not enough for the next one");
        all.insert(other_start.clone(), STARTS);
        assert!(given_up(&all, &other_start));
        for (file, text) in [(utoc.with_extension("ucas"), "another"), (d.path().join("A_P_s1.ucas"), "part")] {
            let was = key("k", &utoc);
            std::fs::write(file, text).unwrap();
            assert_ne!(key("k", &utoc), was, "a repair of that part alone asks again");
        }
        for f in ["A_P.utoc", "A_P.ucas", "A_P_s1.ucas"] {
            std::fs::remove_file(d.path().join(f)).unwrap();
        }
        save(&file, &all);
        assert_eq!(load(&file), all);
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 1);
        std::fs::write(&file, r#"{"a":true}"#).unwrap();
        assert!(load(&file).is_empty());
    }
}
