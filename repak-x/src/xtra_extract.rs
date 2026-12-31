//! repakxtra: the native asset tool joins archive paths to the output folder unchecked, so every unpack lists the archive and refuses an escape
//! an escape is a .. part, a drive, a stream colon, a reserved Windows name, or a path through a folder link in the output

use std::path::Path;

/// an archive path stays inside the output folder; a leading / or \ is refused before trimming, since the tool would join it as rooted
/// the one exception is UE's root /, which gives a root-level file the name /name (a companion pak's chunknames)
pub fn safe_entry(path: &str) -> bool {
    const RESERVED: [&str; 22] = [
        "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9",
        "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
    ];
    let rel = match path.strip_prefix('/') {
        Some(leaf) if !leaf.contains(['/', '\\']) => leaf,
        Some(_) => return false,
        None if path.starts_with('\\') => return false,
        None => path,
    };
    let p = rel.replace('\\', "/");
    let rel = p.as_str();
    !rel.is_empty()
        && rel.split('/').all(|seg| {
            let stem = seg.split('.').next().unwrap_or("").to_ascii_lowercase();
            !seg.is_empty()
                && seg != "."
                && seg != ".."
                && !seg.ends_with('.')
                && !seg.ends_with(' ')
                && !seg.chars().any(|c| c.is_control() || ":*?\"<>|".contains(c))
                && !RESERVED.contains(&stem.as_str())
        })
}

/// The first path that is not safe, as an error a person can act on.
fn check(entries: impl IntoIterator<Item = String>, archive: &str, out: Option<&Path>) -> Result<(), String> {
    for e in entries {
        if !safe_entry(&e) {
            return Err(format!(
                "{} lists a file outside its own folders ({e}), so it was not unpacked. Only use this mod if you trust where it came from.",
                Path::new(archive).file_name().map_or(archive.into(), |n| n.to_string_lossy())
            ));
        }
        if let Some(out) = out {
            through_link(out, &e)?;
        }
    }
    Ok(())
}

/// A listed container path as it is unpacked: some mods carry the mount's way up a second time.
pub(crate) fn unmounted(raw: &str) -> &str {
    raw.strip_prefix("Marvel/../../../").unwrap_or(raw)
}

/// Refuses a container whose file list would leave any output folder. A list that cannot be read is left to whoever reads the mod.
pub(crate) fn check_iostore(utoc: &Path) -> Result<(), String> {
    let files = crate::xtra_iostore_read::Container::open(utoc, &crate::xtra_iostore_read::aes_key()).ok().and_then(|c| c.files()).unwrap_or_default();
    check(files.iter().map(|f| unmounted(&f.raw).to_string()), &utoc.to_string_lossy(), None)
}

/// a folder on the way to the entry must not be a junction or symlink, which could point anywhere
pub(crate) fn through_link(out: &Path, entry: &str) -> Result<(), String> {
    let mut at = out.to_path_buf();
    for seg in entry.replace('\\', "/").trim_start_matches('/').split('/') {
        at.push(seg);
        match std::fs::symlink_metadata(&at) {
            Ok(m) if is_link(&m) => return Err(format!("{} is a link, so nothing was unpacked through it", at.display())),
            Ok(_) => {}
            Err(_) => return Ok(()), // nothing deeper exists yet
        }
    }
    Ok(())
}

pub(crate) fn is_link(m: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        m.file_type().is_symlink() || m.file_attributes() & 0x400 != 0 // FILE_ATTRIBUTE_REPARSE_POINT
    }
    #[cfg(not(windows))]
    {
        m.file_type().is_symlink()
    }
}

/// Whether `aes_key` is the game's and the native readers go first.
fn here(aes_key: Option<&str>) -> bool {
    aes_key == Some(crate::install_mod::AES_KEY_HEX) && crate::xtra_native_route::enabled()
}

fn listed(file_path: &str, aes_key: Option<&str>) -> Result<Vec<String>, String> {
    if here(aes_key) {
        return crate::xtra_details_direct::pak_list(Path::new(file_path)).map(|l| l.files.into_iter().map(|e| e.path).collect());
    }
    uasset_toolkit::list_pak_files(file_path, aes_key).map_err(|e| e.to_string())
}

/// Refuses a PAK whose file list would leave any output folder (for conversions that unpack inside the tool).
pub fn check_pak(file_path: &str, aes_key: Option<&str>) -> Result<(), String> {
    let files = listed(file_path, aes_key).map_err(|e| format!("Could not read {file_path}: {e}"))?;
    check(files, file_path, None)
}

/// Lets `write` fill a folder of its own, and moves its files into `out` once all are there. An error leaves `out` as it was.
fn whole<T>(out: &Path, write: impl FnOnce(&Path) -> Result<T, String>) -> Result<T, String> {
    let failed = |e: &dyn std::fmt::Display| format!("{} could not be filled: {e}", out.display());
    std::fs::create_dir_all(out).map_err(|e| failed(&e))?;
    let own = tempfile::Builder::new().prefix(".unpack-").tempdir_in(out).map_err(|e| failed(&e))?;
    let done = write(own.path())?;
    let old = tempfile::Builder::new().prefix(".before-").tempdir_in(out).map_err(|e| failed(&e))?;
    // each file and folder that came in, and where the file it took the place of is
    let mut placed: Vec<(std::path::PathBuf, Option<std::path::PathBuf>)> = Vec::new();
    let moved = walkdir::WalkDir::new(own.path()).min_depth(1).into_iter().try_for_each(|e| {
        let e = e.map_err(|e| failed(&e))?;
        let to = out.join(e.path().strip_prefix(own.path()).map_err(|e| failed(&e))?);
        if e.file_type().is_dir() {
            if !to.is_dir() {
                std::fs::create_dir(&to).map_err(|e| failed(&e))?;
                placed.push((to, None));
            }
            return Ok(());
        }
        if to.is_dir() {
            return Err(failed(&format!("{} is a folder", to.display())));
        }
        let mut was = None;
        if to.exists() {
            let kept = old.path().join(placed.len().to_string());
            std::fs::rename(&to, &kept).map_err(|e| failed(&e))?;
            was = Some(kept);
        }
        placed.push((to.clone(), was));
        // a scanner can hold a file that was just written
        std::fs::rename(e.path(), &to).or_else(|_| std::fs::copy(e.path(), &to).map(drop)).map_err(|e| failed(&e))
    });
    let Err(why) = moved else { return Ok(done) };
    let mut lost = false;
    for (to, was) in placed.into_iter().rev() {
        let _ = if to.is_dir() { std::fs::remove_dir(&to) } else { std::fs::remove_file(&to) };
        lost |= was.is_some_and(|was| std::fs::rename(was, &to).is_err());
    }
    // the only copy of a file that could not go back
    Err(if lost { format!("{why}. Files that were there before are in {}", old.into_path().display()) } else { why })
}

fn unpack_here(pak: &Path, out: &Path) -> Result<usize, String> {
    whole(out, |to| crate::xtra_pak_index::unpack(pak, &crate::xtra_iostore_read::aes_key(), to).ok_or_else(|| "the .pak could not be unpacked".into()))
}

/// uasset_toolkit::extract_pak_all after checking every path the PAK lists.
pub fn extract_pak_all(file_path: &str, output_path: &str, aes_key: Option<&str>) -> Result<usize, String> {
    check(listed(file_path, aes_key)?, file_path, Some(Path::new(output_path)))?;
    if here(aes_key) {
        match unpack_here(Path::new(file_path), Path::new(output_path)) {
            Ok(n) => return Ok(n),
            Err(e) => log::info!("{file_path} is not unpacked here: {e}"),
        }
    }
    crate::xtra_switches::tool_may()?;
    uasset_toolkit::extract_pak_all(file_path, output_path, aes_key).map_err(|e| e.to_string())
}

/// uasset_toolkit::extract_iostore after checking every package path the .utoc lists. `paks` is the game's folder, for the objects a mod only points at.
pub fn extract_iostore(file_path: &str, output_path: &str, aes_key: Option<&str>, paks: Option<&Path>) -> Result<usize, String> {
    if crate::xtra_native_route::enabled() {
        let (file, out) = (Path::new(file_path), Path::new(output_path));
        let paks = crate::xtra_broken::paks_dir(file).or_else(|| paks.map(Path::to_path_buf));
        let plan = paks.ok_or("Set the mods folder in Settings > General first".to_string()).and_then(|p| crate::xtra_unpack::Plan::of(file, &p));
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        if let Some(plan) = crate::xtra_native_route::or_tool(&name, plan)? {
            check(plan.paths(), file_path, Some(out))?;
            if let Some(n) = crate::xtra_native_route::or_tool(&name, whole(out, |to| plan.write(to)))? {
                return Ok(n);
            }
        }
    }
    check_iostore(Path::new(file_path))?;
    // IoStore paths are virtual ("/Game/..."): one leading "/" is theirs, a second still fails the check
    let files = crate::utoc_utils::read_utoc(Path::new(file_path))
        .into_iter()
        .map(|e| e.file_path.strip_prefix('/').map(str::to_string).unwrap_or(e.file_path));
    check(files, file_path, Some(Path::new(output_path)))?;
    uasset_toolkit::extract_iostore(file_path, output_path, aes_key).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_paths_inside_the_folder_pass() {
        for ok in ["Marvel/Content/Marvel/X.uasset", "/chunknames","a\\b\\c.uexp", "Engine/Content/x.v2.uasset"] {
            assert!(safe_entry(ok), "refused {ok}");
        }
        for bad in ["../outside.txt", "Marvel/../../x", "..\\x", "C:/x", "a/C:x", "a/b.txt:stream", "a/CON.txt", "a/nul", "a/b./c", "a/b /c", "a//b", "", "/", "a/./b", "/x/y", "//h/s/x", "\\x\\y", "\\x", "/Game/Marvel/X.uasset", "/a\\b"] {
            assert!(!safe_entry(bad), "accepted {bad:?}");
        }
    }

    #[test]
    fn an_unpack_that_fails_leaves_the_folder_as_it_was() {
        let d = tempfile::tempdir().unwrap();
        let (pak, out) = (d.path().join("m.pak"), d.path().join("out"));
        let save = |files: &[(&str, &[u8])]| crate::xtra_pak_write::save(&pak, "../../../", 0, files.iter().map(|(p, b)| Ok((p.to_string(), std::borrow::Cow::Borrowed(*b))))).unwrap();
        let files = || {
            let mut all: Vec<String> = walkdir::WalkDir::new(&out).into_iter().flatten().filter(|e| e.file_type().is_file()).map(|e| e.path().strip_prefix(&out).unwrap().to_string_lossy().replace('\\', "/")).collect();
            all.sort();
            all
        };
        save(&[("M/a.bin", b"new"), ("M/b.bin", b"b")]);
        std::fs::create_dir_all(out.join("M")).unwrap();
        std::fs::write(out.join("M/a.bin"), b"old").unwrap();
        assert_eq!(unpack_here(&pak, &out), Ok(2));
        assert_eq!((files(), std::fs::read(out.join("M/a.bin")).unwrap()), (vec!["M/a.bin".to_string(), "M/b.bin".into()], b"new".to_vec()), "written over what was there");
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 1, "its own folder is gone");
        // one of the two cannot be written, whichever comes first
        save(&[("M/c", b"c"), ("M/c/d.bin", b"d")]);
        assert!(unpack_here(&pak, &out).is_err());
        assert_eq!(files(), ["M/a.bin", "M/b.bin"]);
        // all is read, and the second cannot be put in place
        save(&[("N/a.bin", b"a"), ("N/b.bin", b"b")]);
        std::fs::create_dir_all(out.join("N/b.bin")).unwrap();
        assert!(unpack_here(&pak, &out).is_err());
        assert_eq!(files(), ["M/a.bin", "M/b.bin"]);
        // the first takes the place of an older file, a new folder comes in, and the last cannot be put in place
        save(&[("M/a.bin", b"newer"), ("M/new/x.bin", b"x"), ("N/b.bin", b"b")]);
        assert!(unpack_here(&pak, &out).is_err());
        assert_eq!((files(), std::fs::read(out.join("M/a.bin")).unwrap()), (vec!["M/a.bin".to_string(), "M/b.bin".into()], b"new".to_vec()), "what was there is back");
        assert!(!out.join("M/new").exists());
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 2, "no folder of its own stays");
    }

    #[test]
    fn a_link_in_the_output_folder_is_refused() {
        let d = std::env::temp_dir().join(format!("repakxtra-extract-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("out").join("Marvel")).unwrap();
        std::fs::create_dir_all(d.join("elsewhere")).unwrap();
        assert!(check(["Marvel/Content/X.uasset".to_string()], "m.pak", Some(&d.join("out"))).is_ok());
        #[cfg(windows)]
        {
            let made = crate::hidden_command("cmd")
                .args(["/c", "mklink", "/J"])
                .arg(d.join("out").join("Link"))
                .arg(d.join("elsewhere"))
                .output()
                .unwrap();
            assert!(made.status.success());
            assert!(check(["Link/x.uasset".to_string()], "m.pak", Some(&d.join("out"))).is_err());
        }
        assert!(check(["../x".to_string()], "m.pak", Some(&d.join("out"))).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_container_listing_a_file_outside_is_refused_before_the_tool_is_asked() {
        let d = tempfile::tempdir().unwrap();
        let mut made = crate::xtra_iostore_read::tests::made(b"x", 16);
        let at = made.utoc.windows(15).position(|w| w == b"Marvel/Content/").unwrap();
        made.utoc[at..at + 15].copy_from_slice(b"Marvel/../../x/");
        let utoc = d.path().join("Out_P.utoc");
        std::fs::write(&utoc, &made.utoc).unwrap();
        std::fs::write(utoc.with_extension("ucas"), &made.ucas).unwrap();
        let said = extract_iostore(&utoc.to_string_lossy(), &d.path().join("out").to_string_lossy(), None, None).unwrap_err();
        assert!(said.starts_with("Out_P.utoc lists a file outside its own folders"), "{said}");
    }

    /// lists every mod in REPAKXTRA_MODS and never unpacks; needs UAssetTool.dll beside the test exe
    #[test]
    #[ignore]
    fn a_real_library_has_no_refused_mods() {
        let root = std::env::var("REPAKXTRA_MODS").expect("set REPAKXTRA_MODS");
        let (mut paks, mut utocs, mut refused) = (0, 0, Vec::new());
        for e in walkdir::WalkDir::new(&root).into_iter().flatten().filter(|e| e.file_type().is_file()) {
            let p = e.path().to_string_lossy().to_string();
            let lower = p.to_lowercase();
            let r = if lower.ends_with(".utoc") {
                utocs += 1;
                let files = crate::utoc_utils::read_utoc(e.path()).into_iter().map(|x| x.file_path);
                check(files, &p, None).and_then(|()| check_iostore(e.path()))
            } else if lower.ends_with(".pak") || lower.ends_with(".bak_repak") {
                paks += 1;
                check_pak(&p, Some(crate::install_mod::AES_KEY_HEX))
            } else {
                continue;
            };
            if let Err(err) = r {
                refused.push(format!("{p}: {err}"));
            }
        }
        println!("{paks} paks, {utocs} utocs checked, {} refused", refused.len());
        for r in &refused {
            println!("  {r}");
        }
        assert!(refused.is_empty());
    }

    /// A made-up V11 PAK (uncompressed, unencrypted, mount ../../../) holding b"fixture" under each name.
    fn fixture_pak(path: &Path, name: &str) {
        let sha = |_: &[u8]| vec![0u8; 20]; // the tool does not check these hashes
        let u32b = |n: u32| n.to_le_bytes().to_vec();
        let u64b = |n: u64| n.to_le_bytes().to_vec();
        let string = |s: &str| [u32b(s.len() as u32 + 1), s.as_bytes().to_vec(), vec![0]].concat();
        let payload = b"fixture";
        let header = [u64b(0), u64b(7), u64b(7), u32b(0), sha(payload), vec![0], u32b(0)].concat();
        let data = [header, payload.to_vec()].concat();
        let (dir, leaf) = name.rsplit_once('/').map_or(("".to_string(), name), |(d, l)| (format!("{d}/"), l));
        let fdi = [u32b(1), string(&dir), u32b(1), string(leaf), u32b(0)].concat();
        let encoded = [u32b(0xc000_0000), u32b(0), u32b(7)].concat();
        let index = [string("../../../"), u32b(1), u64b(0), u32b(0), u32b(1), u64b(data.len() as u64), u64b(fdi.len() as u64),
            sha(&fdi), u32b(encoded.len() as u32), encoded, u32b(0)].concat();
        let footer = [vec![0u8; 17], u32b(0x5a6f_12e1), u32b(11), u64b((data.len() + fdi.len()) as u64), u64b(index.len() as u64),
            sha(&index), vec![0u8; 160]].concat();
        std::fs::write(path, [data, fdi, index, footer].concat()).unwrap();
    }

    /// cargo test -p repak-x --bin REPAK-X traversal_pak -- --ignored (needs UAssetTool.dll beside the test exe)
    #[test]
    #[ignore]
    fn a_traversal_pak_writes_nothing_outside() {
        let d = std::env::temp_dir().join(format!("repakxtra-traversal-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("out")).unwrap();
        std::fs::write(d.join("outside.txt"), b"sentinel").unwrap();
        let pak = d.join("evil.pak");
        let (pak_s, out_s) = (pak.to_string_lossy().to_string(), d.join("out").to_string_lossy().to_string());
        fixture_pak(&pak, "../outside.txt");
        assert!(extract_pak_all(&pak_s, &out_s, None).is_err(), "refused");
        assert_eq!(std::fs::read(d.join("outside.txt")).unwrap(), b"sentinel", "the file outside is untouched");
        assert!(check_pak(&pak_s, None).is_err(), "install conversions refuse it too");
        fixture_pak(&pak, "Marvel/Content/A.uasset");
        assert_eq!(extract_pak_all(&pak_s, &out_s, None), Ok(1), "a normal PAK still unpacks");
        assert_eq!(std::fs::read(d.join("out/Marvel/Content/A.uasset")).unwrap(), b"fixture");
        let _ = std::fs::remove_dir_all(&d);
    }
}
