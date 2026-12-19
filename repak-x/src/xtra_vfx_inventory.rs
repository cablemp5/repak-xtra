use std::{collections::{BTreeMap, BTreeSet}, path::Path};

type Files = BTreeMap<String, String>;
const RETRY: &str = "The mod was not changed. Try again. If it stays, install the mod again from where you got it";

fn key(path: &str) -> String {
    let path = path.replace('\\', "/").to_ascii_lowercase();
    let path = path.trim_start_matches("../").trim_start_matches('/');
    if let Some(rel) = path.strip_prefix("game/") {
        format!("marvel/content/{rel}")
    } else {
        path.to_owned()
    }
}

fn io_key(path: &str) -> String {
    crate::xtra_unjudged::written_rel(&key(path)).to_ascii_lowercase()
}

/// The native listing skips chunks with no directory name. A name comparison needs every package and bulk chunk.
fn all_named(toc: &[u8], names: &[String]) -> Result<bool, String> {
    let invalid = "Could not read the archive's chunk table";
    if toc.len() < 144 || !toc.starts_with(b"-==--==--==--==-") { return Err(invalid.into()); }
    let word = |i| u32::from_le_bytes(toc[i..i + 4].try_into().unwrap());
    let start = u64::from(word(20));
    let end = start + u64::from(word(24)) * 12;
    let ids = toc.get(usize::try_from(start).map_err(|_| invalid)?..usize::try_from(end).map_err(|_| invalid)?).ok_or(invalid)?;
    let chunks = ids.chunks_exact(12).filter(|id| matches!(id[11], 1..=4)).count();
    let named: BTreeSet<_> = names.iter().map(|f| key(f)).filter(|p| matches!(Path::new(p).extension().and_then(|s| s.to_str()), Some("uasset" | "umap" | "ubulk" | "uptnl"))).collect();
    Ok(chunks == named.len())
}

/// A partial extract must never stand in for a later attempt.
pub(crate) fn complete_extract(toc: &Path, dir: &Path, paths: &[String]) -> Option<bool> {
    let names = crate::utoc_utils::list_raw(toc).ok()?;
    if !all_named(&std::fs::read(toc).ok()?, &names).ok()? { return None; }
    matches_extract(&names, dir, paths)
}

fn matches_extract(names: &[String], dir: &Path, paths: &[String]) -> Option<bool> {
    let mut files = names.iter().map(|name| io_key(name)).collect::<BTreeSet<_>>();
    if files.len() != names.len() { return None; }
    for path in paths {
        let rel = Path::new(path).strip_prefix(dir).ok()?.to_str()?;
        if !files.remove(&key(rel)) || !Path::new(path).with_extension("uexp").is_file() { return None; }
    }
    Some(files.is_empty())
}

fn list(main: &Path, staged: bool, source_warning: &mut Option<String>) -> Result<(Vec<String>, String, Vec<String>), String> {
    let aes = Some(crate::install_mod::AES_KEY_HEX);
    let base = crate::xtra_bundle::owner(main).ok_or("Could not tell which mod owns these files")?;
    let files = crate::xtra_bundle::bundle_files(&base);
    let mut mains = files.iter().filter(|p| crate::xtra_bundle::is_main(p));
    let pak = mains.next().ok_or("Missing companion .pak")?;
    if mains.next().is_some() { return Err("Multiple companion .pak files share this container".into()); }
    let utoc = files.iter().find(|p| p.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("utoc"))).ok_or("Missing .utoc")?;
    let io = crate::utoc_utils::list_raw(utoc)?;
    let toc = std::fs::read(utoc).map_err(|e| e.to_string())?;
    validate_listing(utoc, &toc, &io, staged, source_warning)?;
    let list = uasset_toolkit::list_pak(&pak.to_string_lossy(), aes, None).map_err(|e| e.to_string())?;
    Ok((io, list.mount_point, list.files.into_iter().map(|f| f.path).collect()))
}

fn validate_listing(utoc: &Path, toc: &[u8], io: &[String], staged: bool, source_warning: &mut Option<String>) -> Result<(), String> {
    if staged {
        if !all_named(toc, io)? { return Err("an entry in the rebuilt archive has no name".into()); }
        if multipart(toc) { return Err("the rebuilt archive is split into multiple parts".into()); }
        crate::xtra_container::check_payload(utoc, toc)?;
    } else if !all_named(toc, io)? {
        *source_warning = Some("Some files in the original mod have no names and could not be compared with the update.".into());
    }
    Ok(())
}

fn inventory(main: &Path, read: impl FnOnce(&Path) -> Result<(Vec<String>, String, Vec<String>), String>) -> Result<Files, String> {
    let (io, mount, pak) = read(main)?;
    let mounted = pak.into_iter().filter(|path| !matches!(key(path).as_str(), "chunknames" | "patched_files"))
        .map(|path| format!("{}/{}", mount.trim_end_matches('/'), path.trim_start_matches('/')))
        .map(|path| (key(&path), path));
    let mut files = Files::new();
    for (key, path) in io.into_iter().map(|path| (io_key(&path), path)).chain(mounted) {
        if Path::new(&key).extension().is_some_and(|ext| ext == "uexp") { continue; }
        if let Some(first) = files.insert(key, path) {
            return Err(format!("multiple archive entries share the path {first}"));
        }
    }
    Ok(files)
}

fn check(source: &Path, staged: &Path, omitted: &[String], game_bulk: &[String], mut read: impl FnMut(&Path) -> Result<Files, String>) -> Result<(), String> {
    let read_side = |result: Result<Files, String>, side: &str| result.map_err(|e| {
        log::warn!("Mod Updater could not check {side} archive: {e}");
        format!("could not read every file in the {side} archive. {RETRY}")
    });
    let mut before = read_side(read(source), "original")?;
    let mut after = read_side(read(staged), "rebuilt")?;
    for package in game_bulk {
        if let Some(stem) = key(package).strip_suffix(".uasset") {
            let bulk = format!("{stem}.ubulk");
            before.remove(&bulk);
            after.remove(&bulk);
        }
    }
    let omitted: BTreeSet<_> = omitted.iter().map(|p| key(p)).collect();
    let expected_omission = |path: &str| {
        if omitted.contains(path) { return true; }
        [".m.ubulk", ".ubulk", ".uptnl"].iter().find_map(|ext| path.strip_suffix(ext))
            .is_some_and(|base| ["uasset", "umap"].iter().map(|ext| format!("{base}.{ext}"))
                .any(|package| before.contains_key(&package) && omitted.contains(&package) && !after.contains_key(&package)))
    };
    if let Some((_, path)) = before.iter().find(|(k, _)| !after.contains_key(*k) && !expected_omission(k)) {
        return Err(format!("the update is missing {path}. {RETRY}"));
    }
    if let Some((_, path)) = after.iter().find(|(k, _)| !before.contains_key(*k)) {
        return Err(format!("the update contains an unexpected file, {path}. {RETRY}"));
    }
    if let Some((_, path)) = after.iter().find(|(k, _)| !omitted.contains(*k) && expected_omission(k)) {
        return Err(format!("the update kept {path} without its package. {RETRY}"));
    }
    Ok(())
}

/// Placement can move only the first .ucas. Check every existing mod that the transaction would move aside.
pub(crate) fn can_move_archive(toc: &Path) -> Result<(), String> {
    use std::io::Read;
    let unread = |e: std::io::Error| {
        log::warn!("Mod Updater could not read the partition header of {}: {e}", toc.display());
        format!("Not updated: the updater could not read how many parts this mod has. {RETRY}")
    };
    let file = match std::fs::File::open(toc) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(crate::xtra_ops::refused(unread(e))),
    };
    let mut header = Vec::with_capacity(56);
    file.take(56).read_to_end(&mut header).map_err(|e| crate::xtra_ops::refused(unread(e)))?;
    if multipart(&header) {
        return Err(crate::xtra_ops::refused("Not updated: this mod is split into more than one part, which the updater cannot replace in place. The mod was not changed. Export the update instead, or install the mod again from where you got it"));
    }
    Ok(())
}

fn multipart(toc: &[u8]) -> bool {
    toc.starts_with(b"-==--==--==--==-") && toc.len() >= 56 && toc[16] >= 3 && u32::from_le_bytes(toc[52..56].try_into().unwrap()) > 1
}

#[tauri::command]
pub async fn xtra_vfx_check_bundle(source: String, staged: String, omitted: Vec<String>, game_bulk: Vec<String>, game_paks: String) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let packed = Path::new(&staged);
        crate::xtra_vfx_names::verify(Path::new(&game_paks), packed)?;
        let mut warning = None;
        check(Path::new(&source), packed, &omitted, &game_bulk, |p| inventory(p, |main| list(main, main == packed, &mut warning)))?;
        Ok(warning)
    }).await.map_err(|e| {
        log::warn!("Mod Updater archive check stopped: {e}");
        format!("the archive check stopped before it finished. {RETRY}")
    })?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_mounts_match_their_extracted_package_only() {
        let before = inventory(Path::new("src"), |_| Ok((vec!["MarvelGAS/FX/A.uasset".into()], String::new(), vec![]))).unwrap();
        let after = inventory(Path::new("out"), |_| Ok((vec![], "../../../Marvel/Plugins/MarvelGAS/Content".into(), vec!["FX/A.uasset".into()]))).unwrap();
        assert!(before.keys().eq(after.keys()));
        assert!(!before.contains_key(&io_key("AnotherPlugin/FX/A.uasset")));
    }

    #[test]
    fn a_reusable_extract_has_every_package_and_export() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("a.uasset");
        let names = ["../../../a.uasset".into()];
        let assets = [file.display().to_string()];
        assert_ne!(matches_extract(&names, root.path(), &assets), Some(true));
        std::fs::write(file.with_extension("uexp"), b"bytes").unwrap();
        assert_eq!(matches_extract(&names, root.path(), &assets), Some(true));
        assert_ne!(matches_extract(&names, root.path(), &[]), Some(true));
        assert_ne!(matches_extract(&[names[0].clone(), "a.uasset".into()], root.path(), &assets), Some(true));
    }

    #[test]
    fn a_hybrid_archive_must_not_collapse_two_packages_at_the_same_path() {
        let listed = |name: &str| inventory(Path::new("mod"), |_| Ok((
            vec!["Game/FX/Spark.uasset".into()], "../../../Marvel/Content".into(), vec![name.into()],
        )));
        assert!(listed("FX/SPARK.uasset").is_err());
        assert_eq!(listed("Other/Spark.uasset").unwrap().len(), 2);
    }

    #[test]
    fn an_unlisted_export_cannot_disappear_from_the_comparison() {
        let mut toc = vec![0; 168];
        toc[..16].copy_from_slice(b"-==--==--==--==-");
        toc[20] = 144;
        toc[24] = 2;
        toc[155] = 1;
        toc[167] = 2;
        let names = ["FX.uasset".into(), "FX.ubulk".into()];
        assert!(all_named(&toc, &names).unwrap());
        assert!(!all_named(&toc, &names[1..]).unwrap());
        assert!(all_named(&toc[..160], &names).is_err());
    }

    #[test]
    fn an_unnamed_source_can_export_but_an_unnamed_or_split_stage_stops() {
        let mut toc = vec![0; 156];
        toc[..16].copy_from_slice(b"-==--==--==--==-");
        toc[16] = 5;
        toc[20] = 144;
        toc[24] = 1;
        toc[52] = 2;
        toc[155] = 1;
        let mut warning = None;
        let path = Path::new("test.utoc");
        validate_listing(path, &toc, &[], false, &mut warning).unwrap();
        assert!(warning.unwrap().contains("could not be compared"));
        assert!(validate_listing(path, &toc, &[], true, &mut None).unwrap_err().contains("no name"));
        assert!(validate_listing(path, &toc, &["Map.umap".into()], true, &mut None).unwrap_err().contains("multiple parts"));
    }

    #[test]
    fn round_two_bulk_inventory_survives_a_format_change_and_a_declared_omission() {
        let src = Path::new("src");
        let omitted = ["/Game/FX.uasset".to_string()];
        let run = |bulk: bool, omit: bool, reverse: bool| check(src, Path::new("out"), if omit { &omitted } else { &[][..] }, &[], |p| inventory(p, |_| {
            let paths = |files: &[&str]| files.iter().map(|s| s.to_string()).collect::<Vec<_>>();
            let mut files = paths(&["FX.uasset"]);
            if p == src || bulk { files.extend(paths(&["FX.ubulk", "FX.uptnl"])); }
            if p != src && omit { files.clear(); }
            if (p == src) ^ reverse {
                if !files.is_empty() { files.push("FX.uexp".into()); }
                Ok((vec![], "../../../Marvel/Content/".into(), files))
            } else {
                Ok((files.iter().map(|f| format!("/Game/{f}")).collect(), String::new(), vec![]))
            }
        }));
        for reverse in [false, true] {
            assert!(run(true, false, reverse).is_ok());
            assert!(run(false, false, reverse).unwrap_err().contains("FX.ubulk"));
            assert!(run(false, true, reverse).is_ok());
        }
        for remaining in ["FX.uasset", "FX.ubulk"] {
            assert!(check(src, Path::new("out"), &omitted, &[], |p| inventory(p, |_| {
                let files = if p == src { vec!["FX.uasset", "FX.ubulk"] } else { vec![remaining] };
                Ok((vec![], "/Game".into(), files.into_iter().map(str::to_owned).collect()))
            })).is_err());
        }
    }

    #[test]
    fn niagara_bulk_can_change_on_either_side_only_for_the_rebuilt_effect() {
        let src = Path::new("source");
        for reverse in [false, true] {
            let read = |path: &Path| {
                let mut files = vec!["FX.uasset"];
                if (path == src) ^ reverse { files.push("FX.ubulk"); }
                Ok(files.into_iter().map(|f| (key(f), f.to_string())).collect())
            };
            assert!(check(src, Path::new("out"), &[], &["FX.uasset".into()], read).is_ok());
            assert!(check(src, Path::new("out"), &[], &["Other.uasset".into()], read).unwrap_err().contains("FX.ubulk"));
        }
    }

    #[test]
    fn archive_errors_keep_internal_details_in_the_log() {
        let result = check(Path::new("source"), Path::new("out"), &[], &[], |_| Err("internal: broken: 38".into()));
        assert_eq!(result.unwrap_err(), format!("could not read every file in the original archive. {RETRY}"));
    }

    #[test]
    fn the_packed_archive_must_account_for_every_source_file() {
        let src = Path::new("original");
        let run = |staged: &[&str], omit: &[String]| check(src, Path::new("packed"), omit, &[], |p| {
            let files = if p == src { &["/Game/A.uasset", "/Game/FX/B.uasset", "Audio/B.bnk"][..] } else { staged };
            Ok(files.iter().map(|f| (key(f), f.to_string())).collect())
        });
        let left = vec!["Marvel/Content/FX/B.uasset".into()];
        let packed = ["../../../Marvel/Content/A.uasset", "Audio/B.bnk"];
        assert!(run(&packed, &[]).unwrap_err().contains("FX/B.uasset"));
        assert!(run(&packed, &left).is_ok());
        assert!(run(&packed[..1], &left).unwrap_err().contains("Audio/B.bnk"));
        assert!(run(&[packed[0], packed[1], "Other/A.uasset"], &left).unwrap_err().contains("unexpected"));
        assert!(check(src, src, &[], &[], |_| Err("unreadable".into())).is_err());
    }
}
