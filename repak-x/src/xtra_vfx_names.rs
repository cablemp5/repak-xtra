use crate::xtra_bundle::{bundle_files, companion, is_main, owner};
use crate::xtra_container_write::{Chunk, PACKAGE_DATA};
use crate::xtra_iostore_read::{aes_key, numbered_package, package_name, package_names, Index, Names};
use crate::xtra_uat_cli::{files_of, Files};
use std::path::{Path, PathBuf};

pub(crate) const REASON: &str = "A numbered package name differs from the game's copy. Try the Mod Updater or get a corrected copy from the author.";

type Stamps = Vec<(u64, u64)>;
/// The names a scan read of a mod's numbered packages, and the sizes and times of the files they are of.
static READ: std::sync::Mutex<std::collections::BTreeMap<PathBuf, (Stamps, Names)>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

pub(crate) fn note(toc: &Path, of: &Stamps, names: Names) {
    if !names.is_empty() { READ.lock().unwrap_or_else(|e| e.into_inner()).insert(toc.to_owned(), (of.clone(), names)); }
}

/// Handed out once: the answer made with them is what is kept.
fn noted(toc: &Path) -> Names {
    let read = READ.lock().unwrap_or_else(|e| e.into_inner()).remove(toc);
    read.filter(|(of, _)| crate::xtra_iostore_read::generation(toc).as_ref() == Ok(of)).map(|r| r.1).unwrap_or_default()
}

// Independent of the shader check and update stamp. Both can be current on an affected mod. `stock`: the game's own index, asked for only when there is a name to compare.
pub(crate) fn mismatch(stock: &dyn Fn() -> Result<std::sync::Arc<Index>, String>, toc: &Path, files: &[String]) -> Result<bool, String> {
    use std::{collections::HashMap, sync::Mutex};
    type Seen = HashMap<PathBuf, (Files, u64, bool)>;
    static CACHE: Mutex<Option<Seen>> = Mutex::new(None);
    if !files.iter().any(|p| numbered_package(p)) || !toc.is_file() { return Ok(false); }
    let before = files_of(toc).ok_or("Could not read the mod's container")?;
    let key = aes_key();
    let game = stock()?;
    let cache = || CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((parts, generation, wrong)) = cache().as_ref().and_then(|m| m.get(toc)) {
        if parts == &before && *generation == game.generation() { return Ok(*wrong); }
    }
    let wrong = game.wrong_among(toc, &key, &noted(toc))?;
    crate::xtra_look::again();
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

fn u32_of(b: &[u8], at: usize) -> Result<usize, String> {
    b.get(at..at + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]) as usize).ok_or_else(|| "a package header cut short".into())
}

/// Where a package header says its sections begin: its own size, then each section after the name map.
const SECTIONS: [usize; 8] = [4, 24, 28, 32, 36, 40, 44, 48];
/// where the name map begins
const NAMES: usize = 52;

/// The package with the game's own name in its summary, None when it has it. The same path can be two different names: the game splits a number off the end.
#[allow(clippy::cast_possible_truncation)] // a header is far under 4 GB
pub(crate) fn named_as_game(raw: &[u8], game: &[u8], id: u64) -> Result<Option<Vec<u8>>, String> {
    let name = |b: &[u8]| {
        let (text, number) = package_name(b).ok_or("a package name that does not read")?;
        let spelled = if number == 0 { text.clone() } else { format!("{text}_{}", number - 1) };
        if crate::xtra_container_write::package_id(&spelled) != id { return Err("a package name that is not its id's".to_string()); }
        Ok((text, number))
    };
    let (wanted, had) = (name(game)?, name(raw)?);
    if wanted == had { return Ok(None); }
    let names = package_names(raw).ok_or("a name map that does not read")?;
    let (mut out, at) = match names.iter().position(|n| n.eq_ignore_ascii_case(&wanted.0)) {
        Some(at) => (raw.to_vec(), at),
        None => (with_name(raw, game, u32_of(game, 8)?)?, names.len()),
    };
    out[8..12].copy_from_slice(&(at as u32).to_le_bytes());
    out[12..16].copy_from_slice(&wanted.1.to_le_bytes());
    // every section after the name map, and the data after the header, is the mod's own, moved by what the name map grew
    let grown = out.len() - raw.len();
    let after = package_names(&out).ok_or("the renamed package does not read")?;
    let moved = SECTIONS.iter().all(|&f| matches!((u32_of(&out, f), u32_of(raw, f)), (Ok(a), Ok(b)) if a == b + grown));
    let from = u32_of(raw, 24)?;
    if !moved || raw.get(from..).is_none() || out.get(from + grown..) != raw.get(from..) || !after.starts_with(&names) || name(&out)? != wanted {
        return Err("the renamed package does not read back".into());
    }
    Ok(Some(out))
}

/// The game's name entry `at` put at the end of the mod's name map, so every index already in the mod stays valid.
#[allow(clippy::cast_possible_truncation)]
fn with_name(raw: &[u8], game: &[u8], at: usize) -> Result<Vec<u8>, String> {
    let bad = || "a name map laid out unlike the one known here".to_string();
    let part = |b: &'_ [u8], from: usize, len: usize| b.get(from..from + len).map(<[u8]>::to_vec).ok_or_else(bad);
    if part(raw, NAMES + 8, 8)? != part(game, NAMES + 8, 8)? { return Err("the mod and the game hash their names differently".into()); }
    let size = |b: &[u8], o: usize| b.get(o..o + 2).map(|h| (((h[0] as usize & 0x7f) << 8) | h[1] as usize) * if h[0] & 0x80 == 0 { 1 } else { 2 }).ok_or_else(bad);
    let of_game = u32_of(game, NAMES)?;
    let lengths = NAMES + 16 + of_game * 8;
    let mut from = lengths + of_game * 2;
    for i in 0..at { from += size(game, lengths + i * 2)?; }
    let (hash, length, text) = (part(game, NAMES + 16 + at * 8, 8)?, part(game, lengths + at * 2, 2)?, part(game, from, size(game, lengths + at * 2)?)?);

    let count = u32_of(raw, NAMES)?;
    let (hashes_end, lengths_end) = (NAMES + 16 + count * 8, NAMES + 16 + count * 10);
    let (strings_end, sections) = (lengths_end + u32_of(raw, NAMES + 4)?, u32_of(raw, 24)?);
    let grow = 10 + text.len();
    // the sections after the name map keep their alignment
    let grown = grow.next_multiple_of(8);
    if sections < strings_end || sections > raw.len() || u32_of(raw, 4)? > raw.len() || SECTIONS.iter().any(|&f| u32_of(raw, f).map_or(true, |v| v < sections)) { return Err(bad()); }
    let mut out = [&raw[..hashes_end], &hash, &raw[hashes_end..lengths_end], &length, &raw[lengths_end..strings_end], &text, &raw[strings_end..sections], &vec![0; grown - grow], &raw[sections..]].concat();
    let mut put = |at: usize, v: usize| out[at..at + 4].copy_from_slice(&(v as u32).to_le_bytes());
    put(NAMES, count + 1);
    put(NAMES + 4, strings_end - lengths_end + text.len());
    for f in SECTIONS { put(f, u32_of(raw, f)? + grown); }
    Ok(out)
}

/// Each numbered package the game also has, given the game's own name. How many were changed; an error changes none.
pub(crate) fn name_as_game(chunks: &mut [Chunk], stock: &Index, key: &[u8; 32]) -> Result<usize, String> {
    name_with(chunks, stock, key, |_| {})
}

pub(crate) fn name_with(chunks: &mut [Chunk], stock: &Index, key: &[u8; 32], mut replacing: impl FnMut([u8; 12])) -> Result<usize, String> {
    use rayon::prelude::*;
    let wrong = |by_path: bool| -> Result<Vec<(usize, Vec<u8>)>, String> {
        let one = |(i, c): (usize, &Chunk)| -> Result<Option<(usize, Vec<u8>)>, String> {
            if c.id[11] != PACKAGE_DATA { return Ok(None) }
            let Some(path) = c.path.as_deref().filter(|p| numbered_package(p) && stock.has(p) == by_path) else { return Ok(None) };
            let bad = |why: &str| format!("Could not check the package name of {path}: {why}");
            let Some(game) = (if by_path { Some(stock.header(path, key)) } else { stock.header_of(&c.id, key) }) else { return Ok(None) };
            let (id, game) = game.ok_or_else(|| bad("the game's copy does not read"))?;
            if id != c.id { return Err(bad("the game has it under another id")); }
            let id = u64::from_le_bytes(id[..8].try_into().unwrap_or_default());
            Ok(named_as_game(&c.data, &game, id).map_err(|e| bad(&e))?.map(|data| (i, data)))
        };
        // collected first, so the error told is always the first file's
        chunks.par_iter().enumerate().map(one).collect::<Vec<_>>().into_iter().filter_map(Result::transpose).collect()
    };
    // wrong_package_name looks by path and the tool then corrects by id: a wrong name under a shorter root is corrected only beside another
    let mut fixed = wrong(true)?;
    if !fixed.is_empty() { fixed.extend(wrong(false)?); }
    let changed = fixed.len();
    for (i, data) in fixed {
        replacing(chunks[i].id);
        chunks[i].data = data;
    }
    Ok(changed)
}

/// A pack keeps the id it was given. A repair of the mod's own container is an update beside it, so it gets another.
pub(crate) fn repaired_id(toc: &Path, alone: Option<&str>) -> Result<u64, String> {
    use crate::xtra_container_write::{id_of, source_id, update_id};
    alone.map_or_else(|| id_of(toc), |apart| Ok(update_id(source_id(toc), apart)))
}

/// `repair` without UAssetTool, as the container `id`. An error leaves nothing at `out`.
fn repair_here(stock: &Index, key: &[u8; 32], toc: &Path, id: u64, out: &Path, lap: &mut impl FnMut(&str)) -> Result<(), String> {
    // the pack's own limits: a container it would not write is not written back here either
    let mut chunks = crate::xtra_container_write::mix(Some(toc), Vec::new(), &[])?;
    if crate::xtra_iostore_read::oodle_compress(&[0u8; 4096]).is_none() { return Err("Oodle could not be loaded".into()); }
    lap("read the mod");
    if name_as_game(&mut chunks, stock, key)? == 0 { return Err("no package name to correct".into()); }
    lap("name as the game");
    let done = crate::xtra_container_write::write_as(out, id, &chunks, &|b| crate::xtra_iostore_read::oodle_compress(b))
        .and_then(|()| { lap("write"); crate::xtra_container_write::verify(out, &chunks) })
        .and_then(|()| if stock.wrong_package_name(out, key)? { Err("a name is still wrong".into()) } else { Ok(()) });
    if done.is_err() {
        for ext in ["utoc", "ucas"] { let _ = std::fs::remove_file(companion(out, ext)); }
    }
    done
}

pub(crate) fn main_file(source: &Path) -> Result<PathBuf, String> {
    let mut mains = bundle_files(&owner(source).ok_or("Ambiguous mod name")?).into_iter().filter(|p| is_main(p));
    let pak = mains.next().ok_or("Missing companion .pak")?;
    if mains.next().is_some() { return Err("Multiple companion .pak files".into()); }
    Ok(pak)
}

pub(crate) fn checked_files(toc: &Path) -> Result<Files, String> {
    crate::xtra_look::once(|| {
        let mut files = files_of(toc).ok_or("This mod has no .utoc and .ucas to check.")?;
        let pak = main_file(toc)?;
        let m = crate::xtra_look::metadata(&pak).map_err(|e| e.to_string())?;
        files.push((pak, m.len(), m.modified().map_err(|e| e.to_string())?));
        Ok(files)
    })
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

/// What each mod an install put in was made of, by its path without the extension.
static PUT_IN: std::sync::Mutex<std::collections::BTreeMap<String, String>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

fn put_in_key(path: &Path) -> String {
    path.with_extension("").to_string_lossy().replace('/', "\\").to_lowercase()
}

/// Noted while the install still holds the mods folder, so no other copy can have taken a mod's place yet.
pub(crate) fn note_installed(files: &[PathBuf]) {
    let mut put_in = PUT_IN.lock().unwrap_or_else(|e| e.into_inner());
    for file in files {
        match xtra_vfx_installed_as(file.to_string_lossy().into_owned()) {
            Ok(was) => put_in.insert(put_in_key(file), was),
            Err(_) => put_in.remove(&put_in_key(file)),
        };
    }
}

/// What the last install put in under this name, for autoUpdate.ts: an update of its own only touches that copy.
#[tauri::command]
pub fn xtra_vfx_put_in(mod_path: String) -> Option<String> {
    PUT_IN.lock().unwrap_or_else(|e| e.into_inner()).get(&put_in_key(Path::new(&mod_path))).cloned()
}

/// The files a mod is made of right now, on or off.
#[tauri::command(async)]
pub fn xtra_vfx_installed_as(mod_path: String) -> Result<String, String> {
    current_stamp(Path::new(&mod_path)).map(|(size, hash)| format!("{size}-{hash}")).ok_or_else(|| "The mod's files could not be read.".into())
}

/// Refuses a copy that took the place of the one an install put in. None: the user picked this mod, so any copy is right.
pub(crate) fn still_installed(path: &Path, installed_as: Option<&str>) -> Result<(), String> {
    match installed_as {
        Some(was) if xtra_vfx_installed_as(path.to_string_lossy().into_owned())? != was => Err(crate::xtra_ops::refused("Another copy took its place after it was installed. Update it from the Library if it needs one.")),
        _ => Ok(()),
    }
}

pub(crate) fn snapshot_at(path: &Path) -> Result<String, String> {
    let toc = crate::xtra_vfx_check::selected_toc(path)?;
    Ok(snapshot(&checked_files(&toc)?))
}

fn changed() -> String {
    crate::xtra_ops::refused("The mod changed during repair. Run the update again.")
}

pub(crate) struct NativePack {
    pub files: Vec<std::fs::File>,
    pub copy_only: bool,
    wanted: blake3::Hash,
}

impl NativePack {
    pub fn verify(&self) -> Result<(), String> {
        if pack_digest(&self.files) != Some(self.wanted) { return Err(changed()); }
        Ok(())
    }
}

// Acquire all three files before validating identity and keep them through placement.
pub(crate) fn placement_snapshot(path: &Path, expected: &str, publish: bool) -> Result<(Files, Option<NativePack>), String> {
    let toc = crate::xtra_vfx_check::selected_toc(path)?;
    let files = checked_files(&toc)?;
    if expected.starts_with("pack-") {
        let (identity, digest) = expected.rsplit_once('-').ok_or_else(changed)?;
        // a scanner may let us hold the bytes but deny a move: copy then, with writers still shut out
        let open = |rename| hold_pack(files.iter().map(|f| &f.0), rename);
        let (held, copy_only) = match open(publish) {
            Err(e) if publish && e.starts_with("[locked] ") => (open(false)?, true),
            other => (other?, false),
        };
        if pack_identity(&files).as_deref() != Some(identity) { return Err(changed()); }
        let wanted = blake3::Hash::from_hex(digest).map_err(|_| changed())?;
        return Ok((files, Some(NativePack { files: held, copy_only, wanted })));
    }
    if snapshot(&files) != expected { return Err(changed()); }
    Ok((files, None))
}

pub(crate) fn confirm_snapshot(path: &Path, expected: &str) -> Result<Files, String> {
    let (files, pack) = placement_snapshot(path, expected, false)?;
    if let Some(pack) = pack { pack.verify()?; }
    Ok(files)
}

// Only publish a complete checked trio. A name-only repair keeps the original .pak and every other chunk byte. `alone`: what tells an update of the names alone apart (update_id).
pub(crate) fn stage(paks: &Path, source: &Path, out: &Path, alone: Option<&str>) -> Result<bool, String> {
    let mut lap = timer();
    crate::xtra_lock::output(out).map_err(crate::xtra_ops::refusal)?;
    let toc = crate::xtra_vfx_check::selected_toc(source)?;
    let files = checked_files(&toc)?;
    let key = aes_key();
    lap("input");
    let stock = Index::stock(paks, &key)?;
    lap("stock index");
    let wrong = stock.wrong_package_name(&toc, &key)?;
    if alone.is_some() && !wrong {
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
        // one it cannot do here is the tool's, which says why when it cannot either
        let here = crate::xtra_native_route::enabled() && repaired_id(&toc, alone).and_then(|id| repair_here(&stock, &key, &toc, id, &staged, &mut lap)).is_ok();
        if here {
            lap("names corrected here")
        } else {
            crate::xtra_switches::tool_may()?;
            repair(paks, &toc, &staged, &mut lap)?
        }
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

pub(crate) fn publish(staged: &Path, out: &Path) -> Result<(), String> {
    let mut moves = Vec::new();
    for ext in ["ucas", "utoc", "pak"] {
        let dest = companion(out, ext);
        crate::xtra_lock::output(&dest).map_err(crate::xtra_ops::refusal)?;
        moves.push((companion(staged, ext), dest));
    }
    crate::xtra_bundle::move_all(&moves)
}

#[tauri::command]
pub async fn xtra_vfx_names(game_paks: String, source: String, output_base: String, names_only: bool, editable: bool, apart: Option<String>) -> Result<bool, String> {
    let mut lap = timer();
    tauri::async_runtime::spawn_blocking(move || {
        // Editable packages are staged by the shader check for this exact input.
        if names_only && editable {
            lap("early return");
            return Ok(false);
        }
        lap("dispatch");
        let out = PathBuf::from(format!("{output_base}.utoc"));
        stage(Path::new(&game_paks), Path::new(&source), &out, names_only.then(|| apart.as_deref().unwrap_or(&source)))
    }).await.map_err(|e| e.to_string())?
}

// Only the updater's own unlinked three-file packs can skip the ordinary staging copy.
fn pack_identity(files: &Files) -> Option<String> {
    use std::hash::{Hash, Hasher};
    let toc = &files.first()?.0;
    if files.len() != 3 || files[2].0 != toc.with_extension("pak") { return None; }
    for dir in toc.ancestors().skip(1).take(4) { // stage, run, xvfx, repak-x
        let meta = dir.symlink_metadata().ok()?;
        if !meta.is_dir() || crate::xtra_extract::is_link(&meta) { return None; }
    }
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    files.hash(&mut hash);
    for (path, size, _) in files {
        let meta = path.symlink_metadata().ok()?;
        if !meta.is_file() || meta.len() != *size || crate::xtra_extract::is_link(&meta) { return None; }
        let (volume, id, links) = crate::xtra_journal::link_info(path)?;
        if links != 1 { return None; }
        (volume, id).hash(&mut hash);
    }
    Some(format!("pack-{}", hash.finish()))
}

// Opens the whole trio before reading a byte, so on Windows nobody can write, rename or replace any of it meanwhile.
fn hold_pack<'a>(paths: impl Iterator<Item = &'a PathBuf>, _publish: bool) -> Result<Vec<std::fs::File>, String> {
    let mut options = std::fs::File::options();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{DELETE, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ, FILE_SHARE_READ};
        let access = if _publish { FILE_GENERIC_READ | DELETE } else { FILE_GENERIC_READ };
        options.access_mode(access).share_mode(FILE_SHARE_READ).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    paths.map(|path| {
        let io = |e| crate::xtra_ops::io(&e).unwrap_or_else(changed);
        let file = options.open(path).map_err(io)?;
        let meta = file.metadata().map_err(io)?;
        if !meta.is_file() || crate::xtra_extract::is_link(&meta) || crate::xtra_journal::link_info(path).ok_or_else(changed)?.2 != 1 { return Err(changed()); }
        Ok(file)
    }).collect()
}

fn pack_digest(files: &[std::fs::File]) -> Option<blake3::Hash> {
    if files.len() != 3 { return None; }
    let mut hash = blake3::Hasher::new();
    for file in files {
        let size = file.metadata().ok()?.len();
        hash.update(&size.to_le_bytes());
        let start = hash.count();
        hash.update_reader(std::io::Read::take(file, size.checked_add(1)?)).ok()?;
        if hash.count() - start != size { return None; }
    }
    Some(hash.finalize())
}

#[cfg(all(test, windows))]
fn verified_temps(paths: &[PathBuf], wanted: blake3::Hash) -> Result<Vec<std::fs::File>, String> {
    let pack = NativePack { files: hold_pack(paths.iter(), true)?, copy_only: false, wanted };
    pack.verify()?;
    Ok(pack.files)
}

// A repair, a linked file or a different bundle layout takes the regular staging route.
fn checked_pack(toc: &Path, run: &str, wrong: impl FnOnce() -> Result<bool, String>) -> Result<Option<String>, String> {
    if toc != crate::xtra_vfx::repair_stage(run)?.with_file_name("packed.utoc") { return Ok(None); }
    let files = checked_files(toc)?;
    let Some(before) = pack_identity(&files) else { return Ok(None) };
    for (path, _, _) in &files { crate::xtra_lock::output(path).map_err(crate::xtra_ops::refusal)?; }
    let Ok(held) = hold_pack(files.iter().map(|f| &f.0), false) else { return Ok(None) };
    if wrong()? { return Ok(None); }
    crate::xtra_look::again();
    if pack_identity(&checked_files(toc)?).as_deref() != Some(before.as_str()) { return Err(changed()); }
    let digest = pack_digest(&held).ok_or_else(changed)?;
    Ok(Some(format!("{before}-{digest}")))
}

#[cfg(test)]
pub(crate) fn queued_for_test(toc: &Path) -> String {
    let files = checked_files(toc).unwrap();
    let held = hold_pack(files.iter().map(|f| &f.0), false).unwrap();
    format!("{}-{}", pack_identity(&files).unwrap(), pack_digest(&held).unwrap())
}

#[tauri::command]
pub async fn xtra_vfx_verify_names(game_paks: String, source: String, packed_run: Option<String>) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let paks = Path::new(&game_paks);
        let path = Path::new(&source);
        if let Some(run) = packed_run {
            return checked_pack(path, &run, || {
                let key = aes_key();
                Index::stock(paks, &key)?.wrong_package_name(path, &key)
            });
        }
        verify(paks, &companion(path, "utoc"))?;
        Ok(None)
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
    named(&files)
}

/// A generation as stock_generation names it.
pub(crate) fn named(files: &[(PathBuf, Vec<(u64, u64)>)]) -> Option<String> {
    (!files.is_empty()).then(|| crate::xtra_iostore_read::generation_hash(files).to_string())
}

// A drive can round the copy's time: its local time counts only once the bytes match, which `digest_pending` leaves to the caller.
pub(crate) fn copied_time(from: &Path, to: &Path, len: u64, modified: std::time::SystemTime, digest_pending: bool) -> std::io::Result<std::time::SystemTime> {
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
    if !digest_pending && dest.2 != modified && (sha256_file(from).map_err(Error::other)? != sha256_file(to).map_err(Error::other)?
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
            *modified = copied_time(from, &to, *len, *modified, false).map_err(io)?;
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
    assert_eq!(copied_time(&from, &to, 8, precise, false).unwrap(), rounded);
    write(&to, b"replaced", rounded);
    assert!(copied_time(&from, &to, 8, precise, false).is_err());
    write(&from, b"replaced", rounded);
    assert!(copied_time(&from, &to, 8, precise, false).is_err());
}

#[test]
fn switching_or_replacing_the_main_changes_the_checked_files() {
    let tmp = tempfile::tempdir().unwrap();
    let toc = tmp.path().join("mod.utoc");
    for ext in ["utoc", "ucas", "pak"] { std::fs::write(toc.with_extension(ext), b"one").unwrap(); }
    let before = checked_files(&toc).unwrap();
    let pak = toc.with_extension("pak");
    note_installed(std::slice::from_ref(&pak));
    let off = toc.with_extension("bak_repak");
    std::fs::rename(&pak, &off).unwrap();
    let disabled = checked_files(&toc).unwrap();
    assert_ne!(before, disabled);
    let put_in = || xtra_vfx_put_in(toc.display().to_string().replace('\\', "/")).unwrap();
    let installed = put_in();
    still_installed(&toc, Some(&installed)).expect("turning it off does not make it another copy");
    let read = || xtra_vfx_snapshot(toc.display().to_string()).unwrap();
    let original = read();
    assert!(confirm_snapshot(&toc.with_extension("UTOC"), &original).is_ok());
    std::fs::write(&off, b"two").unwrap();
    std::fs::File::options().write(true).open(&off).unwrap().set_modified(std::time::UNIX_EPOCH).unwrap();
    assert_ne!(original, read());
    assert_eq!(installed, put_in(), "a copy that took its place is never taken for the installed one");
    assert!(still_installed(&toc, Some(&installed)).is_err() && still_installed(&toc, None).is_ok());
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
        paks.display().to_string(), fresh.display().to_string(), tmp.path().join("unchecked").display().to_string(), true, true, None
    )).unwrap());
    let out = tmp.path().join("repair.utoc");
    assert!(stage(&paks, &toc, &out, Some("")).unwrap());
    verify(&paks, &out).unwrap();
    assert!(!stage(&paks, &out, &tmp.path().join("again.utoc"), Some("")).unwrap());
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
        Some((&selected, &fresh, &selected, &encrypted)), &|_, _| Ok(crate::xtra_never_touch::pass_for_tests()), &|_, _| true).unwrap();
    assert!(crate::xtra_encrypt::encrypted(&fresh));
    verify(&paks, &fresh).unwrap();
    assert_eq!(std::fs::read(companion(&toc, "pak")).unwrap(), std::fs::read(companion(&fresh, "pak")).unwrap());
}

#[cfg(test)]
mod name_tests {
    use super::*;
    use crate::xtra_container_write::{chunk_id, package_id, Store};
    use crate::xtra_zen::Package;

    #[test]
    fn reusing_a_pack_requires_this_runs_unchanged_unlinked_trio_and_correct_names() {
        let run = format!("pack-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos());
        let toc = crate::xtra_vfx::repair_stage(&run).unwrap().with_file_name("packed.utoc");
        let stage = toc.parent().unwrap();
        let base = stage.parent().unwrap().parent().unwrap();
        std::fs::create_dir_all(base).unwrap();
        let _work = tempfile::Builder::new().prefix(&format!("run-{run}")).rand_bytes(0).tempdir_in(base).unwrap();
        std::fs::create_dir(stage).unwrap();
        for ext in ["utoc", "ucas", "pak"] { std::fs::write(toc.with_extension(ext), b"one").unwrap(); }
        let check = || checked_pack(&toc, &run, || Ok(false));
        let token = check().unwrap().unwrap();
        assert!(confirm_snapshot(&toc, &token).is_ok());

        // An in-place edit can preserve every field in the ordinary snapshot, even the file ID.
        let plain = snapshot_at(&toc).unwrap();
        for ext in ["utoc", "ucas", "pak"] {
            let path = toc.with_extension(ext);
            let time = path.metadata().unwrap().modified().unwrap();
            let edit = |bytes: &[u8]| {
                std::fs::write(&path, bytes).unwrap();
                std::fs::File::options().write(true).open(&path).unwrap().set_modified(time).unwrap();
                crate::xtra_look::again();
                assert_eq!(snapshot_at(&toc).unwrap(), plain);
            };
            edit(b"two");
            assert!(confirm_snapshot(&toc, &token).is_err(), "{ext} content changed");
            edit(b"one");
            assert!(confirm_snapshot(&toc, &token).is_ok());
        }
        assert!(checked_pack(&toc, "different", || unreachable!()).unwrap().is_none());
        assert!(checked_pack(&toc, "../outside", || unreachable!()).is_err());
        assert!(checked_pack(&toc, &run, || Ok(true)).unwrap().is_none());
        assert!(checked_pack(&toc, &run, || Err("unreadable".into())).is_err());

        let pak = toc.with_extension("pak");
        let other = stage.join("linked.pak");
        std::fs::hard_link(&pak, &other).unwrap();
        assert!(check().unwrap().is_none());
        assert!(confirm_snapshot(&toc, &token).is_err());
        std::fs::remove_file(&other).unwrap();
        let ordinary = snapshot_at(&toc).unwrap();
        std::fs::copy(&pak, &other).unwrap();
        std::fs::File::options().write(true).open(&other).unwrap().set_modified(pak.metadata().unwrap().modified().unwrap()).unwrap();
        std::fs::rename(&other, &pak).unwrap();
        assert_eq!(snapshot_at(&toc).unwrap(), ordinary);
        assert!(confirm_snapshot(&toc, &token).is_err());
        let part = stage.join("packed_s1.ucas");
        std::fs::write(&part, b"part").unwrap();
        assert!(check().unwrap().is_none());
        std::fs::remove_file(part).unwrap();
        let during = checked_pack(&toc, &run, || {
            let write = std::fs::write(&pak, b"different");
            if cfg!(windows) { assert!(write.is_err()); } else { write.unwrap(); }
            Ok(false)
        });
        if cfg!(windows) {
            assert!(during.unwrap().is_some());
        } else {
            assert!(during.unwrap_err().contains("changed"));
        }
        assert!(confirm_snapshot(&toc, &token).is_err());
        std::fs::rename(&pak, toc.with_extension("bak_repak")).unwrap();
        assert!(check().unwrap().is_none());
    }

    #[cfg(windows)]
    #[test]
    fn a_native_copy_is_verified_at_its_destination_and_cannot_replace_a_late_arrival() {
        let dir = tempfile::tempdir().unwrap();
        let paths = ["utoc", "ucas", "pak"].map(|ext| dir.path().join(format!("new.{ext}")));
        for (i, path) in paths.iter().enumerate() { std::fs::write(path, [i as u8]).unwrap(); }
        let wanted = pack_digest(&hold_pack(paths.iter(), false).unwrap()).unwrap();
        let temps = ["utoc", "ucas", "pak"].map(|ext| dir.path().join(format!("new.{ext}.tmp")));
        for (from, to) in paths.iter().zip(&temps) { std::fs::copy(from, to).unwrap(); }
        std::fs::write(&temps[0], [42]).unwrap();
        assert!(verified_temps(&temps, wanted).is_err());
        std::fs::copy(&paths[0], &temps[0]).unwrap();
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
            let _reader = std::fs::File::options().read(true).share_mode(FILE_SHARE_READ).open(&temps[0]).unwrap();
            let e = verified_temps(&temps, wanted).unwrap_err();
            assert!(!e.contains("changed during repair"), "{e}");
        }
        let held = verified_temps(&temps, wanted).unwrap();
        let pass = crate::xtra_never_touch::pass_for_tests();
        let late = dir.path().join("late.utoc");
        std::fs::write(&late, b"keep").unwrap();
        assert!(pass.publish(&temps[0], &late, held.first()).is_err());
        assert_eq!(std::fs::read(&late).unwrap(), b"keep");
        assert_eq!(std::fs::read(&temps[0]).unwrap(), [0]);
    }

    /// (the mod's package named MI_A_5 whole, the game's as MI_A and the number 5)
    fn pair() -> (Vec<u8>, Vec<u8>) {
        let mut game = crate::xtra_zen::tests::sample();
        game.name = 6 << 32;
        let mut own = crate::xtra_zen::tests::sample();
        own.names.names[0].text = "/Game/M/MI_A_5".into();
        (own.write().unwrap(), game.write().unwrap())
    }

    #[test]
    fn a_numbered_package_takes_the_games_name_and_keeps_the_rest() {
        let (own, game) = pair();
        let id = package_id("/Game/M/MI_A_5");
        let fixed = named_as_game(&own, &game, id).unwrap().unwrap();
        assert_eq!(package_name(&fixed), Some(("/game/m/mi_a".into(), 6)));
        let (a, b) = (package_names(&own).unwrap(), package_names(&fixed).unwrap());
        assert_eq!((&b[..a.len()], b.last().map(String::as_str)), (&a[..], Some("/Game/M/MI_A")));
        let at = |b: &[u8]| u32_of(b, 24).unwrap();
        assert_eq!(fixed[at(&fixed)..], own[at(&own)..]);
        assert_eq!((fixed.len() - own.len()) % 8, 0);
        // the name already in its map is only pointed at
        assert_eq!(named_as_game(&fixed, &game, id), Ok(None));
        let mut there = fixed.clone();
        there[8..16].copy_from_slice(&own[8..16]);
        assert_eq!(named_as_game(&there, &game, id).unwrap().unwrap(), fixed);
        assert!(named_as_game(&own, &game, id + 1).is_err());
    }

    #[test]
    fn a_corrected_package_still_reads_here() {
        use crate::{xtra_asset_read::Pkg, xtra_zen::Package};
        let (own, game) = pair();
        let fixed = named_as_game(&own, &game, package_id("/Game/M/MI_A_5")).unwrap().unwrap();
        let (was, now) = (Package::read(&own).unwrap(), Package::read(&fixed).unwrap());
        assert_eq!(now.pad, [0; 2]);
        assert_eq!((now.public_hashes, now.imports, now.exports, now.bulk), (was.public_hashes, was.imports, was.exports, was.bulk));
        assert!(Pkg::read(&fixed).is_some() && Pkg::head(&fixed).is_some());
        // anything but zeros there is not known
        let mut odd = fixed;
        let hashes = u32_of(&odd, 24).unwrap();
        odd[hashes - 1] = 1;
        assert!(Pkg::read(&odd).is_none() && Package::read(&odd).is_err());
    }

    #[test]
    fn a_damaged_package_is_never_renamed_into_another() {
        let (own, game) = pair();
        let id = package_id("/Game/M/MI_A_5");
        for (n, whole) in [(0, &own), (1, &game)] {
            for o in 0..whole.len() {
                for v in [0u8, 1, 0x7f, 0x80, 0xff] {
                    let mut b = whole.clone();
                    b[o] = v;
                    let r = if n == 0 { named_as_game(&b, &game, id) } else { named_as_game(&own, &b, id) };
                    if let Ok(Some(out)) = r {
                        assert_eq!(package_name(&out).map(|(t, i)| format!("{t}_{}", i - 1)).as_deref(), Some("/game/m/mi_a_5"), "byte {o} = {v}");
                    }
                }
                let _ = if n == 0 { named_as_game(&whole[..o], &game, id) } else { named_as_game(&own, &whole[..o], id) };
            }
        }
    }

    #[test]
    fn a_container_keeps_every_chunk_but_the_names_corrected() {
        let dir = tempfile::tempdir().unwrap();
        let (own, game) = pair();
        let id = package_id("/Game/M/MI_A_5");
        let chunk = |data: &[u8]| Chunk { id: chunk_id(id, PACKAGE_DATA), path: Some("Marvel/Content/M/MI_A_5.uasset".into()), data: data.to_vec(), store: Some(Store::default()) };
        let bulk = Chunk { id: chunk_id(id, 2), path: Some("Marvel/Content/M/MI_A_5.ubulk".into()), data: vec![7; 900], store: None };
        let alone = Chunk { id: chunk_id(3, PACKAGE_DATA), path: Some("Marvel/Content/M/Mine_7.uasset".into()), data: vec![1; 64], store: Some(Store::default()) };
        let toc = dir.path().join("game.utoc");
        crate::xtra_container_write::write(&toc, &[chunk(&game)], &|_| None).unwrap();
        let key = aes_key();
        let stock = Index::open([&toc], &key).unwrap();
        let before = [chunk(&own), bulk, alone];
        let mut after = before.clone();
        let mut replaced = Vec::new();
        assert_eq!(name_with(&mut after, &stock, &key, |id| replaced.push(id)), Ok(1));
        assert_eq!(replaced, [before[0].id]);
        assert_eq!((&after[1..], after[0].data == before[0].data), (&before[1..], false));
        assert_eq!(name_as_game(&mut after, &stock, &key), Ok(0));
        after[0].id = chunk_id(id + 1, PACKAGE_DATA);
        assert!(name_as_game(&mut after, &stock, &key).is_err());
        // listed under a shorter root, which the check that sends a mod here does not see
        let rooted = Chunk { path: Some("Content/M/MI_A_5.uasset".into()), ..chunk(&own) };
        let mut alone = [rooted.clone()];
        assert_eq!((name_as_game(&mut alone, &stock, &key), &alone[0]), (Ok(0), &rooted));
        let mut both = [rooted, chunk(&own)];
        assert_eq!(name_as_game(&mut both, &stock, &key), Ok(2));
        // names read before count only for the very files they were read from
        let toc = dir.path().join("mod.utoc");
        crate::xtra_container_write::write(&toc, &before, &|_| None).unwrap();
        let of = crate::xtra_iostore_read::generation(&toc).unwrap();
        let entry = crate::xtra_iostore_read::Container::open(&toc, &key).unwrap().entry_of(&before[0].id).unwrap();
        let names = Names::from([((0, entry), package_name(&game).unwrap())]);
        let told = |of| { note(&toc, of, names.clone()); stock.wrong_among(&toc, &key, &noted(&toc)) };
        assert_eq!((told(&of), stock.wrong_among(&toc, &key, &noted(&toc))), (Ok(false), Ok(true)));
        assert_eq!((told(&vec![(1, 1); of.len()]), stock.wrong_package_name(&toc, &key)), (Ok(true), Ok(true)));
        assert!(both.iter().all(|c| c.data != own));
        // one that cannot be corrected leaves the others too
        let mut damaged = [chunk(&own), Chunk { data: vec![1; 64], ..both[0].clone() }];
        assert!(name_as_game(&mut damaged, &stock, &key).is_err());
        assert_eq!(damaged[0].data, own);
    }

    #[test]
    fn a_names_repair_keeps_the_containers_id() {
        let dir = tempfile::tempdir().unwrap();
        let (own, game) = pair();
        let store = |data: &[u8]| crate::xtra_container_write::store_of(&Package::read(data).unwrap()).unwrap();
        let chunk = |data: &[u8]| Chunk { id: chunk_id(package_id("/Game/M/MI_A_5"), PACKAGE_DATA), path: Some("Marvel/Content/M/MI_A_5.uasset".into()), data: data.to_vec(), store: Some(store(data)) };
        let put = |name: &str, c: Chunk| { let toc = dir.path().join(name); crate::xtra_container_write::write(&toc, &[c], &|_| None).unwrap(); toc };
        let (key, id_of) = (aes_key(), crate::xtra_container_write::id_of);
        let stock = Index::open([&put("game.utoc", chunk(&game))], &key).unwrap();
        for name in ["one.utoc", "two.utoc"] {
            let (toc, out) = (put(name, chunk(&own)), dir.path().join("checked.utoc"));
            repair_here(&stock, &key, &toc, repaired_id(&toc, None).unwrap(), &out, &mut |_| ()).unwrap();
            assert_eq!(id_of(&out), id_of(&toc), "a pack");
            repair_here(&stock, &key, &toc, repaired_id(&toc, Some("a")).unwrap(), &out, &mut |_| ()).unwrap();
            assert_ne!(id_of(&out), id_of(&toc), "the mod itself, which can stay on beside it");
            assert_ne!(id_of(&out), Ok(crate::xtra_container_write::named_id("checked")));
        }
    }

    #[test]
    fn a_container_the_pack_would_not_write_is_not_repaired_here() {
        let dir = tempfile::tempdir().unwrap();
        let (own, game) = pair();
        let id = package_id("/Game/M/MI_A_5");
        let chunk = |data: &[u8], path: &str, shader_maps| Chunk { id: chunk_id(id, PACKAGE_DATA), path: Some(path.into()), data: data.to_vec(), store: Some(Store { shader_maps, ..Store::default() }) };
        let put = |name: &str, c: Chunk| { let toc = dir.path().join(name); crate::xtra_container_write::write(&toc, &[c], &|_| None).unwrap(); toc };
        let path = "Marvel/Content/M/MI_A_5.uasset";
        let (key, out) = (aes_key(), dir.path().join("out.utoc"));
        let stock = Index::open([&put("game.utoc", chunk(&game, path, vec![]))], &key).unwrap();
        for (why, toc) in [
            ("a package with shader maps", put("shaded.utoc", chunk(&own, path, vec![[1; 20]]))),
            ("a path that is not ASCII", put("accent.utoc", chunk(&own, "Marvel/Content/M\u{e9}/MI_A_5.uasset", vec![]))),
        ] {
            assert_eq!(repair_here(&stock, &key, &toc, 7, &out, &mut |_| ()).err().as_deref(), Some(why));
            assert!(!out.exists());
        }
    }

    /// Every mod of a library whose names are wrong and whose materials the check of its repair could not tell here, with the reason: each needs UAssetTool to update.
    #[test]
    #[ignore = "reads a mod library and the game's containers (RX_MODS, RX_PAKS, RX_MI_USMAP)"]
    fn a_names_repair_tells_its_materials_here() {
        let var = |k: &str| PathBuf::from(std::env::var(k).expect(k));
        let (paks, mods, usmap, key) = (var("RX_PAKS"), var("RX_MODS"), var("RX_MI_USMAP").to_string_lossy().to_string(), aes_key());
        let stock = Index::stock(&paks, &key).unwrap();
        let mut all: Vec<PathBuf> = std::fs::read_dir(&mods).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "utoc")).collect();
        all.sort();
        let (mut looked, mut left) = (0, Vec::new());
        for m in &all {
            let Some(toc) = [Some(m.clone()), crate::xtra_vfx::original_of(m)].into_iter().flatten().rev().find(|t| stock.wrong_package_name(t, &key) == Ok(true)) else { continue };
            looked += 1;
            if let Err(e) = crate::xtra_scan_pass::materials_told(&paks, &usmap, &toc) { left.push(format!("{}: {e}", m.file_stem().unwrap().to_string_lossy())); }
        }
        eprintln!("{looked} mods of {} with a wrong name, left to the tool: {left:#?}", all.len());
        assert!(left.is_empty(), "{left:#?}");
        assert!(looked >= 20, "too few to prove it");
    }

    /// Every mod listed whose names the tool would correct, corrected here and by the tool: the same chunks
    #[test]
    #[ignore = "reads the listed mods and the game's containers (RX_LISTS, RX_MODS, RX_PAKS)"]
    fn names_come_out_as_the_tool_writes_them() {
        let var = |k: &str| PathBuf::from(std::env::var(k).expect(k));
        let (paks, mods, key) = (var("RX_PAKS"), var("RX_MODS"), aes_key());
        let stock = Index::stock(&paks, &key).unwrap();
        let mut seen = std::collections::BTreeSet::new();
        for list in std::env::var("RX_LISTS").unwrap().split(';') {
            seen.extend(std::fs::read_to_string(list).unwrap().lines().map(|l| l.trim().trim_matches('"').rsplit(['\\', '/']).next().unwrap().to_string()).filter(|l| !l.is_empty()));
        }
        let dir = tempfile::tempdir().unwrap();
        let (mut same, mut left, mut packages) = (0, Vec::new(), 0);
        for name in seen {
            let toc = mods.join(&name);
            // the creator's own copy too: it is what an update starts from
            for (kind, toc) in [("", Some(toc.clone())), (" original", crate::xtra_vfx::original_of(&toc))] {
                let Some(toc) = toc.filter(|t| stock.wrong_package_name(t, &key) == Ok(true)) else { continue };
                let (tool, here) = (dir.path().join("tool.utoc"), dir.path().join("here").join("tool.utoc"));
                std::fs::create_dir_all(here.parent().unwrap()).unwrap();
                for p in [&tool, &here] { for ext in ["utoc", "ucas"] { let _ = std::fs::remove_file(companion(p, ext)); } }
                let t = std::time::Instant::now();
                let ours = repair_here(&stock, &key, &toc, 7, &here, &mut |_| ());
                let took = t.elapsed();
                let t = std::time::Instant::now();
                let theirs = repair(&paks, &toc, &tool, &mut |_| ());
                eprintln!("{name}{kind}: {ours:?} in {took:?}, the tool {theirs:?} in {:?}", t.elapsed());
                if ours.is_err() { left.push(name.clone()); continue; }
                theirs.unwrap();
                let (a, b) = (crate::xtra_container_write::read(&here).unwrap(), crate::xtra_container_write::read(&tool).unwrap());
                assert_eq!(a.len(), b.len(), "{name}");
                for (x, y) in a.iter().zip(&b) { assert!(x == y, "{name}: {:?}", x.path); }
                packages += a.iter().zip(crate::xtra_container_write::read(&toc).unwrap()).filter(|(x, y)| x.data != y.data).count();
                same += 1;
            }
        }
        eprintln!("same {same} containers, {packages} packages renamed, left to the tool {left:?}");
        assert!(same >= 5 && packages >= 20, "too few to prove the names");
    }
}
