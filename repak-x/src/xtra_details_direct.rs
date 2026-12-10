//! repakxtra: the three reads of a new IoStore mod's details without UAssetTool, whose one lock a long Mod Updater
//! request holds for many seconds: its .utoc list (xtra_iostore_read), its .pak list (xtra_pak_index), and the
//! encrypted flag (the .utoc header). Each gives UAssetTool's answer exactly, and asks UAssetTool when not sure.

use std::io::Read;
use std::path::Path;

use crate::utoc_utils::UtocFileEntry;

/// utoc_utils::try_read_utoc's answer.
pub(crate) fn utoc_files(utoc: &Path) -> Result<Vec<UtocFileEntry>, String> {
    match direct_utoc(utoc) {
        Some(files) => Ok(files),
        None => crate::utoc_utils::try_read_utoc(utoc),
    }
}

/// UAssetTool lists one path per table entry, in table order, for the entries the directory index names. That order
/// is only certain when no two entries share a chunk id or a file, so anything else is left to it.
fn direct_utoc(utoc: &Path) -> Option<Vec<UtocFileEntry>> {
    let c = crate::xtra_iostore_read::Container::open(utoc, &crate::xtra_iostore_read::aes_key()).ok()?;
    let mut files = c.files()?;
    let entries = c.unique_entries()?;
    files.sort_by_key(|f| f.entry);
    if files.iter().any(|f| f.entry as usize >= entries) || files.windows(2).any(|w| w[0].entry == w[1].entry) {
        return None;
    }
    Some(
        files
            .into_iter()
            .map(|f| UtocFileEntry {
                file_path: crate::utoc_utils::normalize_iostore_path(&f.raw),
                bulkdata_chunks: 0,
                packagedata_chunks: 0,
            })
            .collect(),
    )
}

/// uasset_toolkit::list_pak's answer, with the game's key.
pub(crate) fn pak_list(pak: &Path) -> Result<uasset_toolkit::PakListResult, String> {
    match crate::xtra_pak_index::list(pak, &crate::xtra_iostore_read::aes_key()) {
        Some(listed) => Ok(listed),
        None => uasset_toolkit::list_pak(pak.to_str().unwrap_or_default(), Some(crate::install_mod::AES_KEY_HEX), None)
            .map_err(|e| e.to_string()),
    }
}

/// uasset_toolkit::is_iostore_encrypted's answer: the Encrypted bit of the container flags (byte 80), magic or not.
pub(crate) fn encrypted(utoc: &Path) -> Result<bool, String> {
    let mut head = [0u8; 81];
    match std::fs::File::open(utoc).and_then(|mut f| f.read_exact(&mut head)) {
        Ok(()) => Ok(head[80] & 2 != 0),
        Err(_) => uasset_toolkit::is_iostore_encrypted(&utoc.to_string_lossy()).map_err(|e| e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    /// Every mod in DETAILS_BENCH_DIR\gate (copies of a mods folder): each direct read gives what UAssetTool gives.
    #[test]
    #[ignore = "reads copies of installed mods, and UAssetTool"]
    fn direct_reads_match_uasset_tool() {
        let Ok(root) = std::env::var("DETAILS_BENCH_DIR") else { return };
        let folder = PathBuf::from(root).join("gate");
        let mut files: Vec<PathBuf> = std::fs::read_dir(&folder).unwrap().flatten().map(|e| e.path()).collect();
        files.sort();
        let (mut utocs, mut utoc_direct, mut paks, mut pak_direct) = (0, 0, 0, 0);
        for f in &files {
            let name = f.file_name().unwrap().to_string_lossy().to_string();
            match f.extension().and_then(|x| x.to_str()) {
                Some("utoc") => {
                    utocs += 1;
                    let tool = crate::utoc_utils::try_read_utoc(f).map(|v| v.into_iter().map(|e| e.file_path).collect::<Vec<_>>());
                    if let Some(direct) = super::direct_utoc(f) {
                        utoc_direct += 1;
                        assert_eq!(Ok(direct.into_iter().map(|e| e.file_path).collect::<Vec<_>>()), tool, "{name}");
                    } else {
                        println!("{name}: .utoc left to UAssetTool ({})", if tool.is_ok() { "it lists it" } else { "it fails too" });
                    }
                    let tool = uasset_toolkit::is_iostore_encrypted(&f.to_string_lossy()).unwrap_or(false);
                    assert_eq!(super::encrypted(f).unwrap(), tool, "{name} encrypted");
                }
                Some("pak" | "bak_repak" | "pak_disabled") => {
                    paks += 1;
                    let tool = uasset_toolkit::list_pak(f.to_str().unwrap(), Some(crate::install_mod::AES_KEY_HEX), None)
                        .map(|r| serde_json::to_value(r).unwrap())
                        .map_err(|e| e.to_string());
                    match crate::xtra_pak_index::list(f, &crate::xtra_iostore_read::aes_key()) {
                        Some(direct) => {
                            pak_direct += 1;
                            assert_eq!(Ok(serde_json::to_value(direct).unwrap()), tool, "{name}");
                        }
                        None => println!("{name}: .pak left to UAssetTool ({})", if tool.is_ok() { "it lists it" } else { "it fails too" }),
                    }
                }
                _ => {}
            }
        }
        println!("direct: {utoc_direct} of {utocs} .utoc lists, {pak_direct} of {paks} .pak lists, all {utocs} encrypted flags equal");
        assert!(utocs > 0 && paks > 0);
    }

    /// The game's own containers, read where they are: far larger lists, patch .pak files, and the order of every list.
    #[test]
    #[ignore = "reads the installed game, and UAssetTool"]
    fn game_containers_match_uasset_tool() {
        let paks = PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\MarvelRivals\MarvelGame\Marvel\Content\Paks");
        if !paks.is_dir() {
            return;
        }
        let mut files: Vec<PathBuf> = std::fs::read_dir(&paks).unwrap().flatten().map(|e| e.path()).collect();
        files.sort();
        for f in &files {
            let name = f.file_name().unwrap().to_string_lossy().to_string();
            match f.extension().and_then(|x| x.to_str()) {
                Some("utoc") => {
                    let direct = super::direct_utoc(f).map(|v| v.into_iter().map(|e| e.file_path).collect::<Vec<_>>());
                    let tool = crate::utoc_utils::try_read_utoc(f).map(|v| v.into_iter().map(|e| e.file_path).collect::<Vec<_>>());
                    match direct {
                        Some(d) => assert!(Ok(&d) == tool.as_ref(), "{name}: {} direct, {:?} from the tool", d.len(), tool.as_ref().map(|t| t.len())),
                        None => println!("{name}: .utoc left to UAssetTool"),
                    }
                    let tool = uasset_toolkit::is_iostore_encrypted(&f.to_string_lossy()).unwrap_or(false);
                    assert_eq!(super::encrypted(f).unwrap(), tool, "{name} encrypted");
                    println!("{name}: .utoc checked");
                }
                Some("pak") => match crate::xtra_pak_index::list(f, &crate::xtra_iostore_read::aes_key()) {
                    Some(direct) => {
                        let tool = uasset_toolkit::list_pak(f.to_str().unwrap(), Some(crate::install_mod::AES_KEY_HEX), None).unwrap();
                        assert!(serde_json::to_value(&direct).unwrap() == serde_json::to_value(&tool).unwrap(), "{name}");
                        println!("{name}: .pak equal ({} files)", direct.files.len());
                    }
                    None => println!("{name}: .pak left to UAssetTool"),
                },
                _ => {}
            }
        }
    }
}
