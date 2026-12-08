use std::{collections::BTreeSet, path::Path};

type Files = BTreeSet<String>;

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
fn check_names(toc: &[u8], names: &[String]) -> Result<(), String> {
    let invalid = "Could not read the archive's chunk table";
    if toc.len() < 144 || !toc.starts_with(b"-==--==--==--==-") { return Err(invalid.into()); }
    let word = |i| u32::from_le_bytes(toc[i..i + 4].try_into().unwrap());
    let start = u64::from(word(20));
    let end = start + u64::from(word(24)) * 12;
    let ids = toc.get(usize::try_from(start).map_err(|_| invalid)?..usize::try_from(end).map_err(|_| invalid)?).ok_or(invalid)?;
    let chunks = ids.chunks_exact(12).filter(|id| matches!(id[11], 1..=4)).count();
    let named: Files = names.iter().map(|f| key(f)).filter(|p| matches!(Path::new(p).extension().and_then(|s| s.to_str()), Some("uasset" | "umap" | "ubulk" | "uptnl"))).collect();
    if chunks != named.len() { return Err("Could not identify every package and bulk file in the archive".into()); }
    Ok(())
}

fn list(main: &Path, staged: bool) -> Result<(Vec<String>, String, Vec<String>), String> {
    let aes = Some(crate::install_mod::AES_KEY_HEX);
    let base = crate::xtra_bundle::owner(main).ok_or("Could not tell which mod owns these files")?;
    let files = crate::xtra_bundle::bundle_files(&base);
    let mut mains = files.iter().filter(|p| crate::xtra_bundle::is_main(p));
    let pak = mains.next().ok_or("Missing companion .pak")?;
    if mains.next().is_some() { return Err("Multiple companion .pak files share this container".into()); }
    let utoc = files.iter().find(|p| p.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("utoc"))).ok_or("Missing .utoc")?;
    let io = crate::utoc_utils::list_raw(utoc)?;
    let toc = std::fs::read(utoc).map_err(|e| e.to_string())?;
    check_names(&toc, &io)?;
    // Placement moves one .ucas per mod. Moving only the first partition would leave an incomplete mod.
    if toc[16] >= 3 && u32::from_le_bytes(toc[52..56].try_into().unwrap()) > 1 {
        return Err("The mod uses multiple .ucas partitions and cannot be moved as one update".into());
    }
    if staged { crate::xtra_container::check_payload(utoc, &toc)?; }
    let list = uasset_toolkit::list_pak(&pak.to_string_lossy(), aes, None).map_err(|e| e.to_string())?;
    Ok((io, list.mount_point, list.files.into_iter().map(|f| f.path).collect()))
}

fn inventory(main: &Path, read: impl Fn(&Path) -> Result<(Vec<String>, String, Vec<String>), String>) -> Result<Files, String> {
    let (io, mount, pak) = read(main)?;
    let mounted = pak.iter().map(|f| key(f)).filter(|entry| !matches!(entry.as_str(), "chunknames" | "patched_files"))
        .map(|entry| key(&format!("{}/{}", mount.trim_end_matches('/'), entry)));
    // IoStore folds the legacy export body into its package. Bulk payloads keep their own entries in both formats.
    Ok(io.iter().map(|f| io_key(f)).chain(mounted).filter(|p| Path::new(p).extension().is_none_or(|ext| ext != "uexp")).collect())
}

fn check(source: &Path, staged: &Path, omitted: &[String], read: impl Fn(&Path) -> Result<Files, String>) -> Result<(), String> {
    let before = read(source).map_err(|e| format!("Could not check the original mod's files: {e}"))?;
    let after = read(staged).map_err(|e| format!("Could not check the rebuilt mod's files: {e}"))?;
    let omitted: Files = omitted.iter().map(|p| key(p)).collect();
    let expected_omission = |path: &str| {
        if omitted.contains(path) { return true; }
        [".m.ubulk", ".ubulk", ".uptnl"].iter().find_map(|ext| path.strip_suffix(ext))
            .is_some_and(|base| ["uasset", "umap"].iter().map(|ext| format!("{base}.{ext}"))
                .any(|package| before.contains(&package) && omitted.contains(&package) && !after.contains(&package)))
    };
    if let Some(missing) = before.difference(&after).find(|p| !expected_omission(p)) {
        return Err(format!("The update is missing {missing}. The original mod was kept."));
    }
    if let Some(extra) = after.difference(&before).next() {
        return Err(format!("The update contains an unexpected file, {extra}. The original mod was kept."));
    }
    if let Some(orphan) = after.iter().find(|p| !omitted.contains(*p) && expected_omission(p)) {
        return Err(format!("The update kept {orphan} without its package. The original mod was kept."));
    }
    Ok(())
}

#[tauri::command]
pub async fn xtra_vfx_check_bundle(source: String, staged: String, omitted: Vec<String>) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let packed = Path::new(&staged);
        check(Path::new(&source), packed, &omitted, |p| inventory(p, |main| list(main, main == packed)))
    }).await.map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_mounts_match_their_extracted_package_only() {
        let before = inventory(Path::new("src"), |_| Ok((vec!["MarvelGAS/FX/A.uasset".into()], String::new(), vec![]))).unwrap();
        let after = inventory(Path::new("out"), |_| Ok((vec![], "../../../Marvel/Plugins/MarvelGAS/Content".into(), vec!["FX/A.uasset".into()]))).unwrap();
        assert_eq!(before, after);
        assert!(!before.contains(&io_key("AnotherPlugin/FX/A.uasset")));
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
        assert!(check_names(&toc, &names).is_ok());
        assert!(check_names(&toc, &names[1..]).is_err());
        assert!(check_names(&toc[..160], &names).is_err());
    }

    #[test]
    fn round_two_bulk_inventory_survives_a_format_change_and_a_declared_omission() {
        let src = Path::new("src");
        let omitted = ["/Game/FX.uasset".to_string()];
        let run = |bulk: bool, omit: bool, reverse: bool| check(src, Path::new("out"), if omit { &omitted } else { &[][..] }, |p| inventory(p, |_| {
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
            assert!(run(false, false, reverse).unwrap_err().contains("fx.ubulk"));
            assert!(run(false, true, reverse).is_ok());
        }
        for remaining in ["FX.uasset", "FX.ubulk"] {
            assert!(check(src, Path::new("out"), &omitted, |p| inventory(p, |_| {
                let files = if p == src { vec!["FX.uasset", "FX.ubulk"] } else { vec![remaining] };
                Ok((vec![], "/Game".into(), files.into_iter().map(str::to_owned).collect()))
            })).is_err());
        }
    }

    #[test]
    fn the_packed_archive_must_account_for_every_source_file() {
        let src = Path::new("original");
        let run = |staged: &[&str], omit: &[String]| check(src, Path::new("packed"), omit, |p| {
            let files = if p == src { &["/Game/A.uasset", "/Game/FX/B.uasset", "Audio/B.bnk"][..] } else { staged };
            Ok(files.iter().map(|f| key(f)).collect())
        });
        let left = vec!["Marvel/Content/FX/B.uasset".into()];
        let packed = ["../../../Marvel/Content/A.uasset", "Audio/B.bnk"];
        assert!(run(&packed, &[]).unwrap_err().contains("fx/b.uasset"));
        assert!(run(&packed, &left).is_ok());
        assert!(run(&packed[..1], &left).unwrap_err().contains("audio/b.bnk"));
        assert!(run(&[packed[0], packed[1], "Other/A.uasset"], &left).unwrap_err().contains("unexpected"));
        assert!(check(src, src, &[], |_| Err("unreadable".into())).is_err());
    }
}
