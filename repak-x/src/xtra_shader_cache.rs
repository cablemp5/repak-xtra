use std::fs;
use std::path::{Path, PathBuf};

const FILES: [&str; 3] = ["Marvel_PCD3D_SM6.upipelinecache", "pso_compile_cache_info.json", "Config/Windows/MachinePSOConfig.ini"];
const TEMP: &str = "CollectedPSOs/Temp";

fn checked(path: &Path) -> Result<Option<fs::Metadata>, String> {
    let info = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Could not check {}. {e}", path.display())),
    };
    #[cfg(windows)]
    let linked = std::os::windows::fs::MetadataExt::file_attributes(&info) & 0x400 != 0;
    #[cfg(not(windows))]
    let linked = info.is_symlink();
    if linked { return Err(format!("The shader cache contains a link at {}.", path.display())); }
    Ok(Some(info))
}

fn targets(saved: &Path) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    checked(&saved.join("Config/Windows"))?;
    for name in FILES {
        let path = saved.join(name);
        if let Some(info) = checked(&path)? {
            if !info.is_file() { return Err(format!("Expected a file at {}.", path.display())); }
            files.push(path);
        }
    }
    checked(&saved.join("CollectedPSOs"))?;
    let temp = saved.join(TEMP);
    if let Some(info) = checked(&temp)? {
        if !info.is_dir() { return Err("The shader cache is not a folder.".into()); }
        let mut dirs = vec![temp];
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
                let path = entry.map_err(|e| e.to_string())?.path();
                if let Some(info) = checked(&path)? {
                    if info.is_dir() { dirs.push(path); }
                    else if info.is_file() { files.push(path); }
                }
            }
        }
    }
    Ok(files)
}

fn clear(saved: &Path, closed: impl Fn() -> bool) -> Result<String, String> {
    let stopped = "Close Marvel Rivals before clearing the shader cache.";
    if !closed() { return Err(stopped.into()); }
    let files = targets(saved)?;
    let mut removed = Vec::new();
    let mut temporary = 0;
    let mut held = Vec::new();
    let report = |mut names: Vec<String>, count| {
        if count > 0 { names.push(format!("{count} temporary shader file{}", if count == 1 { "" } else { "s" })); }
        if names.is_empty() { "No shader files were removed.".to_string() } else { format!("Removed {}.", names.join(", ")) }
    };
    for path in files {
        if !closed() { return Err(format!("{stopped} {}", report(removed, temporary))); }
        let remove = || -> Result<bool, String> {
            let mut parent = path.parent();
            while let Some(dir) = parent.filter(|&p| p != saved && p != saved.join("Config")) {
                checked(dir)?;
                parent = dir.parent();
            }
            if checked(&path)?.is_none() { return Ok(false); }
            fs::remove_file(&path).map_err(|e| format!("Could not remove {}. {e}", path.display()))?;
            Ok(true)
        };
        match remove() {
            Ok(true) if path.starts_with(saved.join(TEMP)) => temporary += 1,
            Ok(true) => removed.push(path.file_name().unwrap().to_string_lossy().into_owned()),
            Ok(false) => {}
            Err(e) => held.push(e),
        }
    }
    let said = report(removed, temporary);
    // a whole folder can be held at once: the first few name it
    let more = held.len().saturating_sub(3);
    held.truncate(3);
    if more > 0 { held.push(format!("And {more} more.")); }
    if held.is_empty() { Ok(said) } else { Err(format!("{} {said}", held.join(" "))) }
}

#[tauri::command(async)]
pub fn xtra_clear_shader_cache() -> Result<String, String> {
    #[cfg(windows)]
    {
        let _gate = crate::xtra_mutation::edit()?;
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).filter(|p| p.is_absolute()).ok_or("Could not find the game cache folder.")?;
        clear(&local.join("Marvel/Saved"), || crate::xtra_process::running(crate::GAME_EXE) == Some(false))
    }
    #[cfg(not(windows))]
    Err("Clearing the shader cache is available on Windows.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_shader_files_are_removed_and_only_while_closed() {
        let dir = tempfile::tempdir().unwrap();
        let saved = dir.path();
        let temp = saved.join(TEMP).join("sub/one");
        fs::create_dir_all(temp.parent().unwrap()).unwrap();
        fs::create_dir_all(saved.join("Config/Windows")).unwrap();
        let keep = [saved.join("Config/Windows/Game.ini"), saved.join("CollectedPSOs/other"), saved.join("other.upipelinecache")];
        for p in FILES.map(|n| saved.join(n)).iter().chain(&keep).chain([&temp]) { fs::write(p, b"test").unwrap(); }
        assert!(clear(saved, || false).is_err());
        assert_eq!(targets(saved).unwrap().len(), 4);
        let tries = std::cell::Cell::new(0);
        assert!(clear(saved, || { tries.set(tries.get() + 1); tries.get() < 3 }).unwrap_err().contains(FILES[0]));
        assert_eq!(targets(saved).unwrap().len(), 3);
        let said = clear(saved, || true).unwrap();
        assert!(said.contains("1 temporary shader file") && said.contains("MachinePSOConfig.ini"));
        assert!(keep.iter().all(|p| p.is_file()) && !temp.exists());
        assert!(clear(saved, || true).unwrap().starts_with("No shader"));
    }

    #[test]
    fn a_link_in_the_cache_blocks_the_whole_clear() {
        let dir = tempfile::tempdir().unwrap();
        let saved = dir.path();
        fs::create_dir_all(saved.join(TEMP)).unwrap();
        let other = saved.join("other");
        fs::create_dir(&other).unwrap();
        fs::write(other.join("keep"), b"keep").unwrap();
        fs::write(saved.join(FILES[0]), b"cache").unwrap();
        let link = saved.join(TEMP).join("redirect");
        #[cfg(windows)]
        if std::os::windows::fs::symlink_dir(&other, &link).is_err() { return; }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&other, &link).unwrap();
        assert!(clear(saved, || true).is_err());
        assert!(other.join("keep").exists() && saved.join(FILES[0]).exists());
    }

    #[test]
    #[cfg(windows)]
    fn a_folder_linked_elsewhere_is_left_alone() {
        let (saved, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        fs::create_dir(other.path().join("Temp")).unwrap();
        fs::write(other.path().join("Temp/mine.txt"), "x").unwrap();
        let link = saved.path().join("CollectedPSOs");
        assert!(crate::hidden_command("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(other.path()).output().unwrap().status.success());
        assert!(clear(saved.path(), || true).unwrap_err().contains("CollectedPSOs"));
        assert!(other.path().join("Temp/mine.txt").exists());
    }

    #[test]
    #[cfg(windows)]
    fn a_held_file_is_named_and_the_rest_still_go() {
        use std::os::windows::fs::OpenOptionsExt;
        let t = tempfile::tempdir().unwrap();
        for f in &FILES[..2] { fs::write(t.path().join(f), "x").unwrap(); }
        let held = fs::OpenOptions::new().read(true).share_mode(0).open(t.path().join(FILES[0])).unwrap();
        let said = clear(t.path(), || true).unwrap_err();
        assert!(said.contains(&format!("Could not remove {}", t.path().join(FILES[0]).display())) && said.contains(&format!("Removed {}", FILES[1])), "{said}");
        assert!(!t.path().join(FILES[1]).exists());
        drop(held);
        assert!(clear(t.path(), || true).unwrap().contains(FILES[0]));
    }
}
