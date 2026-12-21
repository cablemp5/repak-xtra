use crate::xtra_bundle::{bundle_files, companion, is_main, owner};
use crate::xtra_iostore_read::{aes_key, numbered_package, Index};
use crate::xtra_uat_cli::{files_of, Files};
use std::path::{Path, PathBuf};

pub(crate) const REASON: &str = "A numbered package name differs from the game's copy. Try the Mod Updater or get a corrected copy from the author.";

// Independent of the shader check and update stamp. Both can be current on an affected mod.
pub(crate) fn mismatch(paks: &Path, toc: &Path, files: &[String]) -> Result<bool, String> {
    use std::{collections::HashMap, sync::Mutex};
    type Seen = HashMap<PathBuf, (Files, u64, bool)>;
    static CACHE: Mutex<Option<Seen>> = Mutex::new(None);
    if !files.iter().any(|p| numbered_package(p)) || !toc.is_file() { return Ok(false); }
    let before = files_of(toc).ok_or("Could not read the mod's container")?;
    let key = aes_key();
    let game = Index::stock(paks, &key)?;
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
    if Index::stock(paks, &key)?.wrong_package_name(toc, &key)? {
        return Err("The update still has a different package name from the game's copy.".into());
    }
    Ok(())
}

fn timer() -> impl FnMut(&str) {
    let mut start = std::env::var_os("REPAKXTRA_TIMING").map(|_| std::time::Instant::now());
    move |step| {
        if let Some(at) = &mut start {
            eprintln!("[names timing] {step}: {} us", at.elapsed().as_micros());
            *at = std::time::Instant::now();
        }
    }
}

fn repair(paks: &Path, toc: &Path, out: &Path, lap: &mut impl FnMut(&str)) -> Result<(), String> {
    let request = serde_json::json!({"action":"repair_package_names", "file_path":toc, "output_path":out, "game_paks":paks});
    let reply = uasset_toolkit::invoke_json(&request.to_string()).map_err(|e| e.to_string())?;
    let result: serde_json::Value = serde_json::from_str(&reply).map_err(|e| e.to_string())?;
    if result["success"] != true {
        return Err(result["message"].as_str().unwrap_or("Package name repair failed").to_owned());
    }
    lap("repair and chunk checks");
    let result = verify(paks, out);
    lap("verify names");
    result
}

pub(crate) fn main_file(source: &Path) -> Result<PathBuf, String> {
    let mut mains = bundle_files(&owner(source).ok_or("Ambiguous mod name")?).into_iter().filter(|p| is_main(p));
    let pak = mains.next().ok_or("Missing companion .pak")?;
    if mains.next().is_some() { return Err("Multiple companion .pak files".into()); }
    Ok(pak)
}

pub(crate) fn checked_files(toc: &Path) -> Result<Files, String> {
    let mut files = files_of(toc).ok_or("This mod has no .utoc and .ucas to check.")?;
    let pak = main_file(toc)?;
    let m = pak.metadata().map_err(|e| e.to_string())?;
    files.push((pak, m.len(), m.modified().map_err(|e| e.to_string())?));
    Ok(files)
}

// A saved check follows a rename or toggle, but expires when any part changes.
pub(crate) fn bundle_stamp(files: &Files) -> (u64, u64) {
    use sha2::{Digest, Sha256};
    use std::time::UNIX_EPOCH;
    // Persist a fixed encoding across toolchain updates, including subsecond and pre-epoch times.
    let mut hash = Sha256::new();
    for (_, size, modified) in files {
        hash.update(size.to_le_bytes());
        let offset = modified.duration_since(UNIX_EPOCH);
        hash.update([u8::from(offset.is_err())]);
        hash.update(offset.unwrap_or_else(|e| e.duration()).as_nanos().to_le_bytes());
    }
    (files[0].1, u64::from_le_bytes(hash.finalize()[..8].try_into().unwrap()))
}

pub(crate) fn current_stamp(path: &Path) -> Option<(u64, u64)> {
    let toc = crate::xtra_vfx_check::selected_toc(path).ok()?;
    checked_files(&toc).ok().map(|files| bundle_stamp(&files))
}

// A running update also needs the exact paths that it read.
pub(crate) fn snapshot(files: &Files) -> String {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    files.hash(&mut hash);
    hash.finish().to_string()
}

#[tauri::command(async)]
pub fn xtra_vfx_snapshot(mod_path: String) -> Result<String, String> {
    snapshot_at(Path::new(&mod_path))
}

pub(crate) fn snapshot_at(path: &Path) -> Result<String, String> {
    let toc = crate::xtra_vfx_check::selected_toc(path)?;
    Ok(snapshot(&checked_files(&toc)?))
}

pub(crate) fn confirm_snapshot(path: &Path, expected: &str) -> Result<Files, String> {
    let toc = crate::xtra_vfx_check::selected_toc(path)?;
    let files = checked_files(&toc)?;
    if snapshot(&files) != expected {
        return Err(crate::xtra_ops::refused("The mod changed during repair. Run the update again."));
    }
    Ok(files)
}

// Only publish a complete checked trio. A name-only repair keeps the original .pak and every other chunk byte.
pub(crate) fn stage(paks: &Path, source: &Path, out: &Path, names_only: bool) -> Result<bool, String> {
    let mut lap = timer();
    crate::xtra_lock::output(out).map_err(crate::xtra_ops::refusal)?;
    let toc = crate::xtra_vfx_check::selected_toc(source)?;
    let files = checked_files(&toc)?;
    let key = aes_key();
    lap("input");
    let stock = Index::stock(paks, &key)?;
    lap("stock index");
    let wrong = stock.wrong_package_name(&toc, &key)?;
    if names_only && !wrong {
        lap("already correct");
        return Ok(false);
    }
    lap("compare names");
    let pak = &files.last().ok_or("Missing companion .pak")?.0;
    let io = |e: std::io::Error| e.to_string();
    let dir = tempfile::tempdir_in(out.parent().ok_or("Missing output folder")?).map_err(io)?;
    let staged = dir.path().join("checked.utoc");
    lap("prepare stage");
    if wrong {
        repair(paks, &toc, &staged, &mut lap)?;
    } else {
        for ext in ["utoc", "ucas"] {
            std::fs::copy(companion(&toc, ext), companion(&staged, ext)).map_err(io)?;
        }
    }
    std::fs::copy(pak, companion(&staged, "pak")).map_err(io)?;
    lap("copy");
    if checked_files(&toc)? != files { return Err("The mod changed during repair. Run the update again.".into()); }
    publish(&staged, out)?;
    lap("recheck and publish");
    Ok(true)
}

fn publish(staged: &Path, out: &Path) -> Result<(), String> {
    let mut moves = Vec::new();
    for ext in ["ucas", "utoc", "pak"] {
        let dest = companion(out, ext);
        crate::xtra_lock::output(&dest).map_err(crate::xtra_ops::refusal)?;
        moves.push((companion(staged, ext), dest));
    }
    crate::xtra_bundle::move_all(&moves)
}

#[tauri::command]
pub async fn xtra_vfx_names(game_paks: String, source: String, output_base: String, names_only: bool, editable: bool) -> Result<bool, String> {
    let mut lap = timer();
    tauri::async_runtime::spawn_blocking(move || {
        // Editable packages are staged by the shader check for this exact input.
        if names_only && editable {
            lap("early return");
            return Ok(false);
        }
        lap("dispatch");
        let out = PathBuf::from(format!("{output_base}.utoc"));
        stage(Path::new(&game_paks), Path::new(&source), &out, names_only)
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn xtra_vfx_verify_names(game_paks: String, source: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        verify(Path::new(&game_paks), &companion(Path::new(&source), "utoc"))
    }).await.map_err(|e| e.to_string())?
}

// A payload can change without moving the newest settled container timestamp.
pub(crate) fn stock_generation(paks: &Path) -> Option<String> {
    stock_generation_through(paks, None)
}

// A later patch can append containers. Reuse an earlier scan only if all of its files still match.
pub(crate) fn can_carry(paks: &Path, prior: &mut std::collections::HashMap<u64, Option<String>>, from: u64, saved: &str, game: u64, build: &str) -> bool {
    if saved.is_empty() || from > game { return false; }
    if from == game { return saved == build; }
    matches_earlier(paks, prior, from, saved)
}

pub(crate) fn matches_earlier(paks: &Path, prior: &mut std::collections::HashMap<u64, Option<String>>, from: u64, saved: &str) -> bool {
    prior.entry(from).or_insert_with(|| stock_generation_through(paks, Some(from))).as_deref() == Some(saved)
}

fn stock_generation_through(paks: &Path, through: Option<u64>) -> Option<String> {
    let mut files = crate::xtra_iostore_read::game_generation(paks, true).ok()?;
    if let Some(at) = through {
        let previous: std::collections::HashSet<_> = crate::xtra_broken::game_containers(paks).into_iter()
            .filter_map(|(path, _, time)| (time <= at).then_some(path)).collect();
        files.retain(|(path, _)| previous.contains(path));
    }
    (!files.is_empty()).then(|| crate::xtra_iostore_read::generation_hash(&files).to_string())
}

// A drive can round the copied file's timestamp. Accept its local time only after comparing the bytes.
pub(crate) fn copied_time(from: &Path, to: &Path, len: u64, modified: std::time::SystemTime) -> std::io::Result<std::time::SystemTime> {
    use crate::xtra_update::sha256_file;
    use std::io::Error;
    let stamp = |p: &Path| -> std::io::Result<_> {
        let m = p.metadata()?;
        Ok((m.is_file(), m.len(), m.modified()?))
    };
    let dest = stamp(to)?;
    if !dest.0 || dest.1 != len || stamp(from)? != (true, len, modified) {
        return Err(Error::other("The update changed while it was copied."));
    }
    if dest.2 != modified && (sha256_file(from).map_err(Error::other)? != sha256_file(to).map_err(Error::other)?
        || stamp(from)? != (true, len, modified) || stamp(to)? != dest) {
        return Err(Error::other("The copied update differs from its source."));
    }
    Ok(dest.2)
}

#[tauri::command]
pub async fn xtra_vfx_export(source: String, staged_snapshot: String, output_base: String, game_paks: String, game_updated: u64, game_generation: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let out = PathBuf::from(format!("{output_base}.utoc"));
        let io = |e: std::io::Error| e.to_string();
        crate::xtra_lock::output(&out).map_err(crate::xtra_ops::refusal)?;
        let mut checked = confirm_snapshot(Path::new(&source), &staged_snapshot)?;
        if checked.len() != 3 { return Err("Expected one complete staged update.".into()); }
        let dir = tempfile::tempdir_in(out.parent().ok_or("Missing output folder")?).map_err(io)?;
        let staged = dir.path().join("checked.utoc");
        for ((from, len, modified), ext) in checked.iter_mut().zip(["utoc", "ucas", "pak"]) {
            let to = companion(&staged, ext);
            crate::xtra_bundle::copy_new(from, &to).map_err(io)?;
            *modified = copied_time(from, &to, *len, *modified).map_err(io)?;
        }
        let paks = Path::new(&game_paks);
        if game_updated == 0 || crate::xtra_broken::game_updated(paks) != game_updated || stock_generation(paks) != Some(game_generation) {
            return Err("The game build changed or could not be checked during export. Run the update again.".into());
        }
        confirm_snapshot(Path::new(&source), &staged_snapshot)?;
        if bundle_stamp(&checked_files(&staged)?) != bundle_stamp(&checked) {
            return Err("The exported files changed during the copy. Run the update again.".into());
        }
        publish(&staged, &out)?;
        Ok(out.to_string_lossy().into_owned())
    }).await.map_err(|e| e.to_string())?
}

#[test]
fn a_rounded_copy_time_requires_identical_bytes() {
    use std::time::{Duration, UNIX_EPOCH};
    let tmp = tempfile::tempdir().unwrap();
    let from = tmp.path().join("source");
    let to = tmp.path().join("copy");
    let write = |path: &Path, bytes: &[u8], time| {
        std::fs::write(path, bytes).unwrap();
        std::fs::File::options().write(true).open(path).unwrap().set_modified(time).unwrap();
    };
    let rounded = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let precise = rounded + Duration::from_millis(137);
    write(&from, b"original", precise);
    write(&to, b"original", rounded);
    assert_eq!(copied_time(&from, &to, 8, precise).unwrap(), rounded);
    write(&to, b"replaced", rounded);
    assert!(copied_time(&from, &to, 8, precise).is_err());
    write(&from, b"replaced", rounded);
    assert!(copied_time(&from, &to, 8, precise).is_err());
}

#[test]
fn switching_or_replacing_the_main_changes_the_checked_files() {
    let tmp = tempfile::tempdir().unwrap();
    let toc = tmp.path().join("mod.utoc");
    for ext in ["utoc", "ucas", "pak"] { std::fs::write(toc.with_extension(ext), b"one").unwrap(); }
    let before = checked_files(&toc).unwrap();
    let pak = toc.with_extension("pak");
    let off = toc.with_extension("bak_repak");
    std::fs::rename(&pak, &off).unwrap();
    let disabled = checked_files(&toc).unwrap();
    assert_ne!(before, disabled);
    let read = || xtra_vfx_snapshot(toc.display().to_string()).unwrap();
    let original = read();
    assert!(confirm_snapshot(&toc.with_extension("UTOC"), &original).is_ok());
    std::fs::write(&off, b"two").unwrap();
    std::fs::File::options().write(true).open(&off).unwrap().set_modified(std::time::UNIX_EPOCH).unwrap();
    assert_ne!(original, read());
    assert_ne!(disabled, checked_files(&toc).unwrap());
    std::fs::write(pak, b"one").unwrap();
    assert!(checked_files(&toc).is_err());
}

#[test]
fn a_changed_build_leaves_no_export() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("source.utoc");
    let destination = tmp.path().join("export");
    for ext in ["ucas", "utoc", "pak"] {
        std::fs::write(companion(&source, ext), b"copy").unwrap();
    }
    let paks = tmp.path().join("Paks");
    std::fs::create_dir(&paks).unwrap();
    let payload = paks.join("pakchunk0-Windows.ucas");
    std::fs::write(payload.with_extension("utoc"), b"toc").unwrap();
    std::fs::write(&payload, b"before").unwrap();
    let updated = crate::xtra_broken::game_updated(&paks);
    let generation = stock_generation(&paks).unwrap();
    std::fs::write(&payload, b"changed").unwrap();
    assert!(updated > 0 && updated == crate::xtra_broken::game_updated(&paks));
    let error = tauri::async_runtime::block_on(xtra_vfx_export(
        source.display().to_string(), snapshot_at(&source).unwrap(), destination.display().to_string(), paks.display().to_string(), updated, generation
    )).unwrap_err();
    assert!(error.contains("game build changed"), "{error}");
    assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 4);
    let prior = snapshot_at(&source).unwrap();
    std::fs::write(companion(&source, "pak"), b"replaced").unwrap();
    let result = tauri::async_runtime::block_on(xtra_vfx_export(
        source.display().to_string(), prior, destination.display().to_string(), paks.display().to_string(), updated, stock_generation(&paks).unwrap()
    ));
    assert!(result.is_err() && !destination.with_extension("utoc").exists());
    std::fs::write(companion(&source, "pak"), b"copy").unwrap();
    tauri::async_runtime::block_on(xtra_vfx_export(
        source.display().to_string(), snapshot_at(&source).unwrap(), destination.display().to_string(), paks.display().to_string(), updated, stock_generation(&paks).unwrap()
    )).unwrap();
    for ext in ["ucas", "utoc", "pak"] {
        assert_eq!(std::fs::read(destination.with_extension(ext)).unwrap(), b"copy");
    }
}

#[test]
#[ignore = "needs a local affected VFX trio, game containers and the packing library"]
fn repairs_only_the_package_names() {
    let path = |name| PathBuf::from(std::env::var_os(name).unwrap());
    let paks = path("REPAKXTRA_PAKS");
    let toc = path("REPAKXTRA_VFX_UTOC");
    let tmp = tempfile::tempdir().unwrap();
    let fresh = tmp.path().join("unrecorded.utoc");
    for ext in ["ucas", "utoc", "pak"] {
        std::fs::copy(companion(&toc, ext), companion(&fresh, ext)).unwrap();
    }
    assert!(!tauri::async_runtime::block_on(xtra_vfx_names(
        paks.display().to_string(), fresh.display().to_string(), tmp.path().join("unchecked").display().to_string(), true, true
    )).unwrap());
    let out = tmp.path().join("repair.utoc");
    assert!(stage(&paks, &toc, &out, true).unwrap());
    verify(&paks, &out).unwrap();
    assert!(!stage(&paks, &out, &tmp.path().join("again.utoc"), true).unwrap());
    assert_eq!(std::fs::read(companion(&toc, "pak")).unwrap(), std::fs::read(companion(&out, "pak")).unwrap());
    let selected = snapshot_at(&fresh).unwrap();
    let plain = snapshot_at(&out).unwrap();
    let encrypt = |token| tauri::async_runtime::block_on(crate::xtra_encrypt::xtra_encrypt_staged(out.display().to_string(), token));
    assert!(encrypt(selected.clone()).is_err());
    let encrypted = encrypt(plain.clone()).unwrap();
    assert_ne!(plain, encrypted);
    assert_eq!(snapshot_at(&out).unwrap(), encrypted);
    assert!(crate::xtra_encrypt::encrypted(&out));
    crate::xtra_vfx::place_with(&fresh, &tmp.path().join("repair"), true, true, false, false, &tmp.path().join("trash"),
        Some((&selected, &fresh, &selected, &encrypted)), &|_, _| Ok(crate::xtra_never_touch::pass_for_tests())).unwrap();
    assert!(crate::xtra_encrypt::encrypted(&fresh));
    verify(&paks, &fresh).unwrap();
    assert_eq!(std::fs::read(companion(&toc, "pak")).unwrap(), std::fs::read(companion(&fresh, "pak")).unwrap());
}
