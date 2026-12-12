use crate::xtra_bundle::{bundle_files, companion, is_main, owner};
use crate::xtra_iostore_read::{aes_key, numbered_package, Index};
use crate::xtra_uat_cli::{files_of, Files};
use std::path::{Path, PathBuf};

pub(crate) const REASON: &str = "A numbered package name is stored differently from the game's copy. The Mod Updater can correct it.";

// Independent of the shader check and update stamp. Both can be current on an affected mod.
pub(crate) fn mismatch(paks: &Path, toc: &Path, files: &[String]) -> Result<bool, String> {
    use std::{collections::HashMap, sync::Mutex};
    type Seen = HashMap<PathBuf, (Files, u64, bool)>;
    static CACHE: Mutex<Option<Seen>> = Mutex::new(None);
    if !files.iter().any(|p| numbered_package(p)) || !toc.is_file() { return Ok(false); }
    let before = files_of(toc).ok_or("Could not read the mod's container")?;
    let key = aes_key();
    let game = Index::game(paks, &key)?;
    let cache = || CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((parts, generation, wrong)) = cache().as_ref().and_then(|m| m.get(toc)) {
        if parts == &before && *generation == game.generation() { return Ok(*wrong); }
    }
    let wrong = game.wrong_package_name(toc, &key)?;
    if files_of(toc).as_ref() != Some(&before) { return Err("The mod changed during its check".into()); }
    cache().get_or_insert_default().insert(toc.to_owned(), (before, game.generation(), wrong));
    Ok(wrong)
}

pub(crate) fn verify(paks: &Path, toc: &Path) -> Result<(), String> {
    let key = aes_key();
    if Index::game(paks, &key)?.wrong_package_name(toc, &key)? {
        return Err("The update still has a different package name from the game's copy.".into());
    }
    Ok(())
}

fn repair(paks: &Path, toc: &Path, out: &Path) -> Result<(), String> {
    let request = serde_json::json!({"action":"repair_package_names", "file_path":toc, "output_path":out, "game_paks":paks});
    let reply = uasset_toolkit::invoke_json(&request.to_string()).map_err(|e| e.to_string())?;
    let result: serde_json::Value = serde_json::from_str(&reply).map_err(|e| e.to_string())?;
    if result["success"] != true {
        return Err(result["message"].as_str().unwrap_or("Package name repair failed").to_owned());
    }
    verify(paks, out)
}

// Only publish a complete checked trio. A name-only repair keeps the original .pak and every other chunk byte.
fn stage(paks: &Path, source: &Path, out: &Path, names_only: bool) -> Result<bool, String> {
    let toc = companion(source, "utoc");
    let key = aes_key();
    let wrong = Index::game(paks, &key)?.wrong_package_name(&toc, &key)?;
    if names_only && (!wrong || crate::xtra_broken::needs_material_update(paks, &toc)) { return Ok(false); }
    let mut mains = bundle_files(&owner(source).ok_or("Ambiguous mod name")?).into_iter().filter(|p| is_main(p));
    let pak = mains.next().ok_or("Missing companion .pak")?;
    if mains.next().is_some() { return Err("Multiple companion .pak files".into()); }
    let io = |e: std::io::Error| e.to_string();
    let dir = tempfile::tempdir_in(out.parent().ok_or("Missing output folder")?).map_err(io)?;
    let staged = dir.path().join("checked.utoc");
    if wrong {
        repair(paks, &toc, &staged)?;
    } else {
        for ext in ["utoc", "ucas"] {
            std::fs::copy(companion(&toc, ext), companion(&staged, ext)).map_err(io)?;
        }
    }
    std::fs::copy(pak, companion(&staged, "pak")).map_err(io)?;
    let mut moves = Vec::new();
    for ext in ["ucas", "utoc", "pak"] {
        let dest = companion(out, ext);
        crate::xtra_lock::output(&dest).map_err(crate::xtra_ops::refusal)?;
        moves.push((companion(&staged, ext), dest));
    }
    crate::xtra_bundle::move_all(&moves)?;
    Ok(true)
}

#[tauri::command]
pub async fn xtra_vfx_names(game_paks: String, source: String, output_base: String, names_only: bool) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let out = PathBuf::from(format!("{output_base}.utoc"));
        crate::xtra_lock::output(&out).map_err(crate::xtra_ops::refusal)?;
        stage(Path::new(&game_paks), Path::new(&source), &out, names_only)
    }).await.map_err(|e| e.to_string())?
}

#[test]
#[ignore = "needs a local affected VFX trio, game containers and the packing library"]
fn repairs_only_the_package_names() {
    let path = |name| PathBuf::from(std::env::var_os(name).unwrap());
    let paks = path("REPAKXTRA_PAKS");
    let toc = path("REPAKXTRA_VFX_UTOC");
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("repair.utoc");
    assert!(stage(&paks, &toc, &out, true).unwrap());
    verify(&paks, &out).unwrap();
    assert!(!stage(&paks, &out, &tmp.path().join("again.utoc"), true).unwrap());
    assert_eq!(std::fs::read(companion(&toc, "pak")).unwrap(), std::fs::read(companion(&out, "pak")).unwrap());
}
