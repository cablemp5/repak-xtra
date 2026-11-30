//! repakxtra: the VFX mods the layout scan (xtra_niagara.rs) cannot judge, so a start does not decode the same one again
//! to the same error (one took 9 s and up to 6.3 GB at every start). In a file of its own: repakxtra-vfx-layout.json holds
//! only true and false, and an older build drops the whole file at anything else. A mod here is not known to be old or
//! current (known_old_layout never reads this), it is only not asked again until its file, the game, the USMAP, or the
//! parser changes (all in the layout key), or the Mod Updater's Scan asks for it.
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Layout key (xtra_niagara.rs layout_key_in) -> the error.
pub(crate) type Unjudged = HashMap<String, String>;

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

/// Where the extract writes a package the mod's list names by a plugin's mount: MarvelGAS/Marvel/VFX/NS_A is written as
/// Marvel/Plugins/MarvelGAS/Content/Marvel/VFX/NS_A (UAssetTool MountPathToVfsPath). Asked for by its mount it was
/// extracted and then looked for where it is not, so the check failed at every start.
pub(crate) fn written_rel(rel: &str) -> String {
    let rel = rel.trim_start_matches("../");
    match rel.split_once('/') {
        Some((mount, rest)) if mount.eq_ignore_ascii_case("Game") => format!("Marvel/Content/{rest}"),
        Some((mount, rest)) if !["marvel", "engine"].contains(&mount.to_ascii_lowercase().as_str()) => format!("Marvel/Plugins/{mount}/Content/{rest}"),
        _ => rel.to_string(),
    }
}

/// Whether the check that just failed in `work` fails the same way next time: each of its packages (up to three, as
/// old_layout_of takes them) went into the decode whole, one came out undecoded, and the game's own copies of them are decoded
/// right now, in the same folder, so the tool, the USMAP, the memory, and the disk are fine and it is the mod's copy that
/// cannot be read. An extract that failed or missed a file, a file in use, a full disk, or a tool that is not there proves
/// nothing: asked again.
pub(crate) async fn repeats(usmap: &str, work: &Path, vanilla: &Path, probes: &[String]) -> bool {
    let probes = &probes[..probes.len().min(3)];
    let (only, json) = (work.join("control"), work.join("control_json"));
    came_out(work, vanilla, probes) && undecoded(work, vanilla, probes)
        && crate::xtra_niagara::stage(&vanilla.join("niagara_extract"), &only, probes, true).is_ok()
        && crate::xtra_niagara::to_json(usmap, &only, &json, &crate::vfx_updater::progress::NoOpProgressSink).await.is_ok()
        && probes.iter().all(|r| crate::xtra_niagara::read_json(&json.join(format!("{r}.json"))).is_ok())
}

/// Every package came out of both the mod and the game, and the mod's went into the decode whole (each in its own folder).
fn came_out(work: &Path, vanilla: &Path, probes: &[String]) -> bool {
    let len = |dir: PathBuf, r: &str, x: &str| std::fs::metadata(dir.join(format!("{r}.{x}"))).ok().map(|m| m.len());
    !probes.is_empty() && probes.iter().enumerate().all(|(i, r)| ["uasset", "uexp"].iter().all(|x| {
        let out = len(work.join("layout_extract"), r, x);
        out.is_some() && len(work.join("layout_only").join(i.to_string()), r, x) == out && len(vanilla.join("niagara_extract"), r, x).is_some()
    }))
}

/// One of the mod's is not there as JSON, and all of the game's are: it is the decode that failed, not the reading after it.
fn undecoded(work: &Path, vanilla: &Path, probes: &[String]) -> bool {
    let read = |p: PathBuf| crate::xtra_niagara::read_json(&p).is_ok();
    probes.iter().enumerate().any(|(i, r)| !read(work.join("layout_json").join(i.to_string()).join(format!("{r}.json"))))
        && probes.iter().all(|r| read(vanilla.join("niagara_json").join(format!("{r}.json"))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_error_is_kept_only_when_both_sides_came_out_whole() {
        let d = tempfile::tempdir().unwrap();
        let (work, vanilla) = (d.path().join("work"), d.path().join("vanilla"));
        let probes: Vec<String> = ["A", "B"].iter().map(|n| format!("Marvel/Content/VFX/NS_{n}")).collect();
        let put = |p: PathBuf| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"x").unwrap();
        };
        assert!(!came_out(&work, &vanilla, &probes), "nothing was extracted");
        for r in &probes {
            for x in ["uasset", "uexp"] {
                put(vanilla.join("niagara_extract").join(format!("{r}.{x}")));
            }
        }
        assert!(!came_out(&work, &vanilla, &probes), "the mod's extract failed, or its file was in use");
        let both = |i: usize, x: &str| {
            put(work.join("layout_extract").join(format!("{}.{x}", probes[i])));
            put(work.join("layout_only").join(i.to_string()).join(format!("{}.{x}", probes[i])));
        };
        both(0, "uasset");
        both(0, "uexp");
        both(1, "uasset");
        assert!(!came_out(&work, &vanilla, &probes), "a package came out half");
        both(1, "uexp");
        let staged = work.join("layout_only").join("1").join(format!("{}.uexp", probes[1]));
        std::fs::write(&staged, b"").unwrap();
        assert!(!came_out(&work, &vanilla, &probes), "it went into the decode cut short (a full disk, a file held)");
        both(1, "uexp");
        let json = |dir: PathBuf, r: &str, text: &str| {
            put(dir.join(format!("{r}.json")));
            std::fs::write(dir.join(format!("{r}.json")), text).unwrap();
        };
        for (i, r) in probes.iter().enumerate() {
            json(vanilla.join("niagara_json"), r, "{}");
            json(work.join("layout_json").join(i.to_string()), r, "{}");
        }
        assert!(!undecoded(&work, &vanilla, &probes), "all decoded: what failed was reading them");
        json(work.join("layout_json").join("1"), &probes[1], "{");
        assert!(undecoded(&work, &vanilla, &probes));
        json(vanilla.join("niagara_json"), &probes[0], "{");
        assert!(!undecoded(&work, &vanilla, &probes), "the game's own JSON is the one cut short");
        assert!(came_out(&work, &vanilla, &probes), "both are there, so it is the decode or the verdict");
        std::fs::remove_file(vanilla.join("niagara_extract").join(format!("{}.uexp", probes[0]))).unwrap();
        assert!(!came_out(&work, &vanilla, &probes), "the game's own copy did not come out");
        assert!(!came_out(&work, &vanilla, &[]));
    }

    #[test]
    fn a_package_is_looked_for_where_the_extract_writes_it() {
        for (listed, written) in [
            ("Marvel/Content/Marvel/VFX/NS_A", "Marvel/Content/Marvel/VFX/NS_A"),
            ("Game/Marvel/VFX/NS_A", "Marvel/Content/Marvel/VFX/NS_A"),
            ("MarvelGAS/Marvel/VFX/NS_A", "Marvel/Plugins/MarvelGAS/Content/Marvel/VFX/NS_A"),
            ("../../../Marvel/Plugins/MarvelGAS/Content/Marvel/VFX/NS_A", "Marvel/Plugins/MarvelGAS/Content/Marvel/VFX/NS_A"),
            ("Engine/Content/NS_A", "Engine/Content/NS_A"),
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
        let all = Unjudged::from([("c:/m/a_p.utoc|1|2|usmap|build".to_string(), "the mod's copy could not be read".to_string())]);
        save(&file, &all);
        assert_eq!(load(&file), all);
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 1);
        std::fs::write(&file, r#"{"a":true}"#).unwrap();
        assert!(load(&file).is_empty());
    }
}
