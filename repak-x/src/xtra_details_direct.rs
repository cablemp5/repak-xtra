//! repakxtra: a new mod's details off UAssetTool's one lock, each read giving its exact answer or asking it when unsure.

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

fn direct_utoc(utoc: &Path) -> Option<Vec<UtocFileEntry>> {
    let entry = |raw: String| UtocFileEntry { file_path: crate::utoc_utils::normalize_iostore_path(&raw), bulkdata_chunks: 0, packagedata_chunks: 0 };
    Some(direct_raw(utoc)?.into_iter().map(entry).collect())
}

/// Only the plain case where both readers list the same paths in the same table order, else None for the tool.
pub(crate) fn direct_raw(utoc: &Path) -> Option<Vec<String>> {
    if !utoc.with_extension("ucas").is_file() {
        return None;
    }
    let mut head = [0u8; 81];
    std::fs::File::open(utoc).and_then(|mut f| f.read_exact(&mut head)).ok()?;
    let dir_size = u32::from_le_bytes(head[48..52].try_into().ok()?);
    if head[80] & 8 == 0 || dir_size == 0 {
        return None;
    }
    let c = crate::xtra_iostore_read::Container::open(utoc, &crate::xtra_iostore_read::aes_key()).ok()?;
    if c.directory_index_decrypted() && dir_size % 16 != 0 {
        return None;
    }
    plain_names(c.directory_index())?;
    let mut files = c.files()?;
    let entries = c.unique_entries()?;
    files.sort_by_key(|f| f.entry);
    if files.is_empty()
        || files.iter().any(|f| f.entry as usize >= entries || tool_rewrites(&f.raw))
        || files.windows(2).any(|w| w[0].entry == w[1].entry)
    {
        return None;
    }
    Some(files.into_iter().map(|f| f.raw).collect())
}

/// UAssetTool's ResolveGamePathToContent check is culture-aware, so any case of game/ or a non-ASCII first folder goes to it.
fn tool_rewrites(raw: &str) -> bool {
    let first = raw.split('/').next().unwrap_or_default();
    raw.starts_with('/') || raw.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("game/")) || !first.is_ascii()
}

/// Names UAssetTool would rewrite (inner or missing NUL, backslash, leading slash, "..", unnamed folder) give None.
fn plain_names(dir: &[u8]) -> Option<()> {
    const NONE: u32 = u32::MAX;
    const MAX: u32 = 1_000_000; // UAssetTool refuses more of any kind
    fn name(b: &[u8]) -> Option<&str> {
        let (last, text) = b.split_last()?;
        let text = std::str::from_utf8(text).ok()?;
        let plain = !text.contains(['\0', '\\']) && !text.starts_with('/') && !text.split('/').any(|p| p == "..");
        (*last == 0 && plain).then_some(text)
    }
    let mut r = Bytes { b: dir, o: 0 };
    let mount = r.string()?;
    if mount != b"../../../\0" {
        return None;
    }
    let dirs = r.u32()?;
    if dirs > MAX {
        return None;
    }
    let mut dir_names = Vec::with_capacity(dirs as usize);
    for _ in 0..dirs {
        dir_names.push(r.u32()?);
        r.take(12)?;
    }
    let files = r.u32()?;
    if files > MAX {
        return None;
    }
    r.take((files as usize).checked_mul(12)?)?;
    let strings = r.u32()?;
    if strings > MAX {
        return None;
    }
    for _ in 0..strings {
        name(r.string()?)?;
    }
    // the root's name is never read; any other directory's must be a string
    dir_names.iter().skip(1).all(|&n| n != NONE && n < strings).then_some(())
}

struct Bytes<'a> {
    b: &'a [u8],
    o: usize,
}

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.b.get(self.o..self.o.checked_add(n)?)?;
        self.o += n;
        Some(s)
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    /// A positive-length string as stored, its NUL included; a wide (negative) one is refused.
    fn string(&mut self) -> Option<&'a [u8]> {
        let n = i32::from_le_bytes(self.take(4)?.try_into().ok()?);
        if n <= 0 {
            return None;
        }
        self.take(n as usize)
    }
}

/// uasset_toolkit::list_pak's answer, with the game's key.
pub(crate) fn pak_list(pak: &Path) -> Result<uasset_toolkit::PakListResult, String> {
    match crate::xtra_pak_index::list(pak, &crate::xtra_iostore_read::aes_key()) {
        Some(listed) => Ok(listed),
        None => uasset_toolkit::list_pak(pak.to_str().unwrap_or_default(), Some(crate::install_mod::AES_KEY_HEX), None)
            .map_err(|e| e.to_string()),
    }
}

/// uasset_toolkit::list_pak's answer, read here only with native-first on.
pub(crate) fn pak_list_first(pak: &Path) -> Result<uasset_toolkit::PakListResult, String> {
    if crate::xtra_native_route::enabled() {
        return pak_list(pak);
    }
    uasset_toolkit::list_pak(&pak.to_string_lossy(), Some(crate::install_mod::AES_KEY_HEX), None).map_err(|e| e.to_string())
}

/// Only the paths of pak_list_first.
pub(crate) fn pak_names(pak: &Path) -> Result<Vec<String>, String> {
    pak_list_first(pak).map(|l| l.files.into_iter().map(|e| e.path).collect())
}

/// uasset_toolkit::is_iostore_compressed's answer, read here only with native-first on.
pub(crate) fn compressed(utoc: &Path) -> Result<bool, String> {
    let here = || crate::xtra_iostore_read::Container::open(utoc, &crate::xtra_iostore_read::aes_key()).ok()?.compressed();
    match crate::xtra_native_route::enabled().then(here).flatten() {
        Some(told) => Ok(told),
        None => uasset_toolkit::is_iostore_compressed(&utoc.to_string_lossy()).map_err(|e| e.to_string()),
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

    fn fstring(b: &[u8]) -> Vec<u8> {
        let mut out = (b.len() as i32).to_le_bytes().to_vec();
        out.extend_from_slice(b);
        out
    }

    /// A directory index: the root with one child directory named by string 1, holding one file named by string 0.
    fn index(mount: &[u8], names: &[&[u8]], child_name: u32) -> Vec<u8> {
        let mut b = fstring(mount);
        let none = u32::MAX;
        b.extend(2u32.to_le_bytes());
        for d in [[none, 1, none, none], [child_name, none, none, 0]] {
            d.iter().for_each(|v| b.extend(v.to_le_bytes()));
        }
        b.extend(1u32.to_le_bytes());
        [0u32, none, 0].iter().for_each(|v| b.extend(v.to_le_bytes()));
        b.extend((names.len() as u32).to_le_bytes());
        names.iter().for_each(|n| b.extend(fstring(n)));
        b
    }

    #[test]
    fn paths_the_tool_rewrites_are_left_to_it() {
        for raw in ["Game/A.uasset", "game/A.uasset", "GAME/A.uasset", "/A.uasset", "G\u{00AD}ame/A.uasset"] {
            assert!(super::tool_rewrites(raw), "{raw}");
        }
        for raw in ["Marvel/Content/A.uasset", "Gamer/A.uasset", "Marvel/Content/Game/A.uasset", "Marvel/\u{e9}/A.uasset"] {
            assert!(!super::tool_rewrites(raw), "{raw}");
        }
    }

    #[test]
    fn only_plain_directory_indexes_are_read_directly() {
        let plain: [&[u8]; 2] = [b"a.uasset\0", b"Marvel\0"];
        assert!(super::plain_names(&index(b"../../../\0", &plain, 1)).is_some());
        // a whole path as one directory's name is how mods are written
        assert!(super::plain_names(&index(b"../../../\0", &[b"a.uasset\0", b"Marvel/Content/Audio\0"], 1)).is_some());
        // another mount point, inner or missing NUL, leading slash, "..", backslash, unnamed folder, cut short
        assert!(super::plain_names(&index(b"../../../Marvel/\0", &plain, 1)).is_none());
        assert!(super::plain_names(&index(b"../../../\0", &[b"a\0b.uasset\0", b"Marvel\0"], 1)).is_none());
        assert!(super::plain_names(&index(b"../../../\0", &[b"a.uasset", b"Marvel\0"], 1)).is_none());
        assert!(super::plain_names(&index(b"../../../\0", &[b"/a.uasset\0", b"Marvel\0"], 1)).is_none());
        assert!(super::plain_names(&index(b"../../../\0", &[b"a.uasset\0", b"..\0"], 1)).is_none());
        assert!(super::plain_names(&index(b"../../../\0", &[b"a.uasset\0", b"A/../B\0"], 1)).is_none());
        assert!(super::plain_names(&index(b"../../../\0", &[b"a.uasset\0", b"A\\B\0"], 1)).is_none());
        assert!(super::plain_names(&index(b"../../../\0", &plain, u32::MAX)).is_none());
        let whole = index(b"../../../\0", &plain, 1);
        assert!(super::plain_names(&whole[..whole.len() - 1]).is_none());
    }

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
                    if let Some(raw) = super::direct_raw(f) {
                        assert_eq!(Ok(raw), crate::utoc_utils::list_raw(f), "{name} as written");
                    }
                    if let Some(direct) = super::direct_utoc(f) {
                        utoc_direct += 1;
                        assert_eq!(Ok(direct.into_iter().map(|e| e.file_path).collect::<Vec<_>>()), tool, "{name}");
                    } else {
                        println!("{name}: .utoc left to UAssetTool ({})", if tool.is_ok() { "it lists it" } else { "it fails too" });
                    }
                    let tool = uasset_toolkit::is_iostore_encrypted(&f.to_string_lossy()).unwrap_or(false);
                    assert_eq!(super::encrypted(f).unwrap(), tool, "{name} encrypted");
                    let here = crate::xtra_iostore_read::Container::open(f, &crate::xtra_iostore_read::aes_key()).ok().and_then(|c| c.compressed());
                    assert_eq!(here, uasset_toolkit::is_iostore_compressed(&f.to_string_lossy()).ok(), "{name} compressed");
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
