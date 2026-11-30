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
        Some((mount, rest)) if !["marvel", "engine"].contains(&mount.to_ascii_lowercase().as_str()) => format!("Marvel/Plugins/{mount}/Content/{rest}"),
        _ => rel.to_string(),
    }
}

/// Whether the check that just failed in `work` fails the same way next time: each of its packages (up to three, as
/// old_layout_of takes them) came out of the mod whole, and the game's own copy of each came out and was read, so the
/// tool, the USMAP, and the disk work and it is the mod's copy that cannot be. An extract that failed or missed a file, a
/// file in use, or a tool that is not there proves nothing: those are asked again.
pub(crate) fn repeats(work: &Path, vanilla: &Path, probes: &[String]) -> bool {
    let whole = |dir: PathBuf, r: &str| ["uasset", "uexp"].iter().all(|x| dir.join(format!("{r}.{x}")).is_file());
    !probes.is_empty() && probes.iter().take(3).all(|r| {
        whole(work.join("layout_extract"), r) && whole(vanilla.join("niagara_extract"), r) && vanilla.join("niagara_json").join(format!("{r}.json")).is_file()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_error_of_the_decode_or_the_verdict_is_kept() {
        let d = tempfile::tempdir().unwrap();
        let (work, vanilla) = (d.path().join("work"), d.path().join("vanilla"));
        let probes: Vec<String> = ["A", "B"].iter().map(|n| format!("Marvel/Content/VFX/NS_{n}")).collect();
        let put = |p: PathBuf| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"x").unwrap();
        };
        assert!(!repeats(&work, &vanilla, &probes), "nothing was extracted");
        for r in &probes {
            for x in ["uasset", "uexp"] {
                put(vanilla.join("niagara_extract").join(format!("{r}.{x}")));
            }
            put(vanilla.join("niagara_json").join(format!("{r}.json")));
        }
        assert!(!repeats(&work, &vanilla, &probes), "the mod's extract failed, or its file was in use");
        for x in ["uasset", "uexp"] {
            put(work.join("layout_extract").join(format!("{}.{x}", probes[0])));
        }
        put(work.join("layout_extract").join(format!("{}.uasset", probes[1])));
        assert!(!repeats(&work, &vanilla, &probes), "a package came out half");
        put(work.join("layout_extract").join(format!("{}.uexp", probes[1])));
        assert!(repeats(&work, &vanilla, &probes), "both are there, so it is the decode or the verdict");
        std::fs::remove_file(vanilla.join("niagara_json").join(format!("{}.json", probes[0]))).unwrap();
        assert!(!repeats(&work, &vanilla, &probes), "the game's own copy was not read either: the tool or the USMAP");
        assert!(!repeats(&work, &vanilla, &[]));
    }

    #[test]
    fn a_package_is_looked_for_where_the_extract_writes_it() {
        for (listed, written) in [
            ("Marvel/Content/Marvel/VFX/NS_A", "Marvel/Content/Marvel/VFX/NS_A"),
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
