//! repakxtra: snapshots copy ~mods, the Setup files, and the loadouts and settings (xtra_snapshot_app.rs); restore puts back only the files that are gone, never overwriting one
//! A mod counts as there under another priority or switched off (.bak_repak), so restore never doubles one

use crate::xtra_snapshot_app;
use serde::Serialize;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::State;
use walkdir::WalkDir;

/// The newest snapshots kept: making a fourth deletes the oldest.
const KEEP: usize = 3;
/// In a snapshot: the mods folder it is of (none in an imported or older one).
const OF: &str = "of.txt";

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Snapshot {
    id: String,
    created: u64,
    files: usize,
    bytes: u64,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Restored {
    mods: usize,
    setup: usize,
}

fn root() -> PathBuf {
    crate::app_dir().join("snapshots")
}

/// Marks snapshot `id` as not whole. Not a rename at the end: Windows refuses one while a file inside is open.
fn unfinished(root: &Path, id: &str) -> PathBuf {
    root.join(format!(".staging-{id}"))
}

/// The first free id from `id` on, marked unfinished, so two made in the same second never share a folder.
fn begin(root: &Path, id: &str) -> Result<String, String> {
    let mut n: u64 = id.parse().map_err(|_| "Unknown backup".to_string())?;
    while root.join(n.to_string()).exists() || unfinished(root, &n.to_string()).exists() {
        n += 1;
    }
    let id = n.to_string();
    fs::create_dir_all(root).and_then(|_| fs::write(unfinished(root, &id), "")).map_err(|e| e.to_string())?;
    Ok(id)
}

/// Deletes a snapshot. One that cannot go whole stays marked, so its rest is never listed and the start sweep takes it.
fn discard(root: &Path, id: &str) -> std::io::Result<()> {
    let mark = unfinished(root, id);
    fs::write(&mark, "")?;
    match fs::remove_dir_all(root.join(id)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => fs::remove_file(mark),
    }
}

/// Deletes what a closed run left as `.staging-<id>`: a marker with its snapshot, a folder (an older version's) alone. False: neither.
fn take_unfinished(root: &Path, e: &fs::DirEntry, id: &str) -> bool {
    let folder = e.file_type().is_ok_and(|t| t.is_dir());
    if !folder && id.parse::<u64>().is_err() { return false; }
    let _ = if folder { fs::remove_dir_all(e.path()) } else { discard(root, id) };
    true
}

/// Storage cleanup: every snapshot, one at a time, and what a closed run left.
pub(crate) fn clear(root: &Path) {
    let all: Vec<_> = fs::read_dir(root).into_iter().flatten().flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), e)).collect();
    // first what a closed run left: a folder there takes the name of the marker its snapshot needs
    let (left, rest): (Vec<_>, Vec<_>) = all.into_iter().partition(|(name, _)| name.starts_with(".staging-"));
    for (name, e) in left.into_iter().chain(rest) {
        if name.strip_prefix(".staging-").is_some_and(|id| take_unfinished(root, &e, id)) { continue; }
        let _ = if name.parse::<u64>().is_ok() { discard(root, &name) } else if e.path().is_dir() { fs::remove_dir_all(e.path()) } else { fs::remove_file(e.path()) };
    }
    let _ = fs::remove_dir(root);
}

/// repakxtra: what a closed run left unfinished (each can hold a whole copy of ~mods), last changed before `before`.
pub fn sweep_staging(before: std::time::SystemTime) {
    sweep_staging_in(&root(), before)
}
fn sweep_staging_in(root: &Path, before: std::time::SystemTime) {
    for e in fs::read_dir(root).into_iter().flatten().flatten() {
        let old = e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t < before);
        let name = e.file_name().to_string_lossy().into_owned();
        if let Some(id) = name.strip_prefix(".staging-").filter(|_| old) { take_unfinished(root, &e, id); }
    }
}

/// Every file under `dir` as (path relative to `dir`, size).
pub(crate) fn files(dir: &Path) -> Vec<(PathBuf, u64)> {
    #[cfg(test)]
    tests::WALKS.with(|w| w.set(w.get() + 1));
    WalkDir::new(dir).into_iter().filter_map(Result::ok).filter(|e| e.file_type().is_file())
        .filter_map(|e| Some((e.path().strip_prefix(dir).ok()?.to_path_buf(), e.metadata().ok()?.len())))
        .collect()
}

/// Like `files`, but any folder or file that cannot be read is an error. A `dir` that is not there has no files.
pub(crate) fn try_files(dir: &Path) -> Result<Vec<(PathBuf, u64)>, String> {
    match fs::metadata(dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("{}: {e}", dir.display())),
        Ok(_) => {}
    }
    let mut out = Vec::new();
    for e in WalkDir::new(dir) {
        let e = e.map_err(|e| e.to_string())?;
        if e.file_type().is_file() {
            let len = e.metadata().map_err(|e| e.to_string())?.len();
            out.push((e.path().strip_prefix(dir).map_err(|e| e.to_string())?.to_path_buf(), len));
        }
    }
    Ok(out)
}

/// `setup_files` for a snapshot: a loader or plugins folder that is not there is fine, one that cannot be read is not.
fn try_setup_files(win64: &Path) -> Result<Vec<(PathBuf, u64)>, String> {
    let mut out = Vec::new();
    for name in ["dsound.dll", "dsound.dll.disabled"] {
        match fs::metadata(win64.join(name)) {
            Ok(m) => out.push((PathBuf::from(name), m.len())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{name}: {e}")),
        }
    }
    out.extend(try_files(&win64.join("plugins"))?.into_iter().map(|(p, n)| (Path::new("plugins").join(p), n)));
    Ok(out)
}

/// The Setup files beside the game exe: the loader (on or off) and every plugin, as paths relative to Win64.
fn setup_files(win64: &Path) -> Vec<(PathBuf, u64)> {
    let mut out: Vec<_> = ["dsound.dll", "dsound.dll.disabled"].iter().map(PathBuf::from)
        .filter_map(|p| Some((p.clone(), fs::metadata(win64.join(&p)).ok()?.len()))).collect();
    out.extend(files(&win64.join("plugins")).into_iter().map(|(p, n)| (Path::new("plugins").join(p), n)));
    out
}

/// One mod file's identity whatever its folder, priority, or on/off state: "X_9999999_P.bak_repak" -> "x.pak".
fn mod_key(rel: &Path) -> String {
    let name = rel.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    let (stem, ext) = name.rsplit_once('.').unwrap_or((&name, ""));
    let (stem, ext) = match ext {
        "bak_repak" => (stem.strip_suffix(".pak").unwrap_or(stem), "pak"),
        "pak_disabled" => (stem, "pak"),
        _ => (stem, ext),
    };
    format!("{}.{ext}", crate::xtra_conflicts::unranked_name(stem))
}

#[test]
fn snapshot_keys_require_the_patch_marker_on_numeric_ranks() {
    assert_ne!(mod_key(Path::new("Voice_10299999.pak")), mod_key(Path::new("Voice.pak")));
    assert_eq!(mod_key(Path::new("Voice_10299999_P.pak")), mod_key(Path::new("Voice.pak")));
    assert_ne!(mod_key(Path::new("Voice_9.pak")), mod_key(Path::new("Voice.pak")));
}

/// A Setup file's identity: the loader on or off is the same file.
fn setup_key(rel: &Path) -> String {
    rel.to_string_lossy().to_lowercase().trim_end_matches(".disabled").to_string()
}

fn same_bytes(a: &Path, b: &Path) -> bool {
    use std::io::Read;
    let (Ok(mut x), Ok(mut y)) = (fs::File::open(a), fs::File::open(b)) else { return false };
    let (mut p, mut q) = (vec![0u8; 1 << 20], vec![0u8; 1 << 20]);
    loop {
        let n = match x.read(&mut p) { Ok(n) => n, Err(_) => return false };
        if n == 0 { return y.read(&mut q).is_ok_and(|m| m == 0); }
        if y.read_exact(&mut q[..n]).is_err() || p[..n] != q[..n] { return false; }
    }
}

/// an unchanged file (same bytes, compared after size and time) becomes a hard link to the newest snapshot's copy, which is never written through; a link
/// that cannot be made is a plain copy shortcut: list sizes count a linked file in every snapshot; upgrade if Storage must show real disk use
fn copy_all(list: &[(PathBuf, u64)], from: &Path, to: &Path, prev: Option<&Path>) -> std::io::Result<()> {
    // size and time only rule a file out, since installs keep a download's time; a link still needs the same bytes
    let same = |a: &Path, b: &Path| match (fs::metadata(a), fs::metadata(b)) {
        (Ok(x), Ok(y)) => x.len() == y.len() && x.modified().ok().is_some_and(|t| y.modified().ok() == Some(t)) && same_bytes(a, b),
        _ => false,
    };
    for (rel, _) in list {
        let dest = to.join(rel);
        fs::create_dir_all(dest.parent().unwrap_or(to))?;
        let old = prev.map(|p| p.join(rel));
        if !old.as_deref().is_some_and(|old| same(&from.join(rel), old) && fs::hard_link(old, &dest).is_ok()) {
            fs::copy(from.join(rel), dest)?;
        }
    }
    Ok(())
}

fn create_at(root: &Path, id: &str, mods: &Path, win64: &Path, app: &[(&str, Vec<u8>)]) -> Result<Snapshot, String> {
    // a folder that cannot be read would leave a partial copy that looks whole: refuse before copying or pruning
    let unread = |e: String| format!("Could not read every file, so no backup was made: {e}");
    let (m, s) = (try_files(mods).map_err(unread)?, try_setup_files(win64).map_err(unread)?);
    if m.is_empty() && s.is_empty() {
        return Err("The mods folder is empty: there is nothing to back up.".into());
    }
    let prev = ids_at(root).first().map(|x| root.join(&x.1));
    let failed = |e: String| format!("Could not make the backup: {e}");
    let id = begin(root, id).map_err(failed)?;
    let snap = root.join(&id);
    let made = copy_all(&m, mods, &snap.join("mods"), prev.as_ref().map(|p| p.join("mods")).as_deref())
        .and_then(|_| copy_all(&s, win64, &snap.join("win64"), prev.as_ref().map(|p| p.join("win64")).as_deref()))
        .and_then(|_| fs::create_dir_all(snap.join(xtra_snapshot_app::DIR)))
        .and_then(|_| app.iter().try_for_each(|(name, bytes)| fs::write(snap.join(xtra_snapshot_app::DIR).join(name), bytes)))
        .and_then(|_| fs::write(snap.join(OF), mods.to_string_lossy().as_bytes()))
        .and_then(|_| fs::remove_file(unfinished(root, &id)));
    if let Err(e) = made {
        let _ = discard(root, &id);
        return Err(failed(e.to_string()));
    }
    let mut all = ids_at(root);
    for old in all.split_off(KEEP.min(all.len())) {
        let _ = discard(root, &old.1);
    }
    saved(root, all, &id)
}

/// an imported zip brings only what goes in ~mods, never a .dll or .asi that would run inside the game
fn importable(rel: &Path) -> bool {
    rel.extension().and_then(|e| e.to_str()).is_some_and(|e| ["pak", "utoc", "ucas", "bak_repak", "pak_disabled"].contains(&e.to_ascii_lowercase().as_str()))
}

/// unzips under a name the list skips, then moves only importable files in as the newest snapshot; nothing is pruned here
fn import_at(root: &Path, id: &str, zip: &Path) -> Result<Snapshot, String> {
    // a new folder each time: the rest of an earlier import can still be linked to the backup it became
    let staging = tempfile::Builder::new().prefix(".staging-import-").tempdir_in(root).map_err(|e| e.to_string())?;
    let raw = staging.path().join("raw");
    let unread = |e: String| format!("Could not read every file in the zip, so nothing was imported: {e}");
    fs::create_dir_all(&raw).map_err(|e| e.to_string())?;
    crate::install_mod::install_mod_logic::archives::extract_zip(&zip.to_string_lossy(), &raw.to_string_lossy())
        .map_err(|e| format!("Could not read the zip: {e}"))?;
    // its mods: raw\mods, raw\<one folder>\mods, or everything in it
    let one = fs::read_dir(&raw).and_then(|d| d.map(|e| e.map(|e| e.path())).collect::<Result<Vec<_>, _>>()).map_err(|e| unread(e.to_string()))?;
    let from = if raw.join("mods").is_dir() { raw.join("mods") }
        else if one.len() == 1 && one[0].join("mods").is_dir() { one[0].join("mods") }
        else { raw.clone() };
    let keep: Vec<_> = try_files(&from).map_err(unread)?.into_iter().filter(|(rel, _)| importable(rel)).collect();
    if keep.is_empty() {
        return Err("The zip has no mod files (.pak, .utoc, or .ucas), so nothing was imported.".into());
    }
    let failed = |e: String| format!("Could not import the backup: {e}");
    let id = begin(root, id).map_err(failed)?;
    let snap = root.join(&id);
    let moved = keep.iter().try_for_each(|(rel, _)| {
        let dest = snap.join("mods").join(rel);
        fs::create_dir_all(dest.parent().unwrap_or(&snap))?;
        // a link, since a file a virus scanner is reading cannot be renamed
        fs::hard_link(from.join(rel), &dest).or_else(|_| fs::copy(from.join(rel), &dest).map(|_| ()))
    }).and_then(|_| fs::remove_file(unfinished(root, &id)));
    if let Err(e) = moved {
        let _ = discard(root, &id);
        return Err(failed(e.to_string()));
    }
    saved(root, ids_at(root), &id)
}

/// stored, not compressed, since paks barely shrink; written under a temp name then renamed, so a cut-short zip never looks done
fn export_at(snap: &Path, to: &Path) -> Result<u64, String> {
    use std::io::Write;
    let list = try_files(&snap.join("mods")).map_err(|e| format!("Could not read every file in this backup, so nothing was exported: {e}"))?;
    if list.is_empty() { return Err("This backup has no mod files to export.".into()) }
    let tmp = to.with_extension("zip.repakxtra-part");
    let write = || -> Result<(), String> {
        let mut z = zip::ZipWriter::new(std::io::BufWriter::new(fs::File::create(&tmp).map_err(|e| e.to_string())?));
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored).large_file(true);
        for (rel, _) in &list {
            let name = format!("mods/{}", rel.to_string_lossy().replace('\\', "/"));
            z.start_file(name, opts).map_err(|e| e.to_string())?;
            let mut f = fs::File::open(snap.join("mods").join(rel)).map_err(|e| e.to_string())?;
            std::io::copy(&mut f, &mut z).map_err(|e| e.to_string())?;
        }
        z.finish().map_err(|e| e.to_string())?.flush().map_err(|e| e.to_string())
    };
    if let Err(e) = write() { let _ = fs::remove_file(&tmp); return Err(format!("Could not export the backup: {e}")) }
    // rename replaces an existing file in one step (MoveFileEx on Windows): the old one stays if it fails
    fs::rename(&tmp, to).map_err(|e| { let _ = fs::remove_file(&tmp); format!("Could not export the backup: {e}") })?;
    Ok(list.len() as u64)
}

/// The snapshots as (created, id), newest first. Counting one reads its whole folder, so only `counted` does.
fn ids_at(root: &Path) -> Vec<(u64, String)> {
    let mut out: Vec<(u64, String)> = fs::read_dir(root).into_iter().flatten().flatten().filter_map(|e| {
        let id = e.file_name().to_string_lossy().to_string();
        Some((id.parse().ok()?, id))
    }).filter(|x: &(u64, String)| !unfinished(root, &x.1).exists()).collect();
    out.sort_by(|a, b| b.0.cmp(&a.0));
    out
}

/// A snapshot with the count and size of `held`, every file in its folder.
fn counted((created, id): (u64, String), held: &[(PathBuf, u64)]) -> Snapshot {
    let own = held.iter().filter(|(p, _)| p.as_path() != Path::new(OF) && !p.starts_with(xtra_snapshot_app::DIR));
    let (files, bytes) = own.fold((0, 0), |(n, sum), f| (n + 1, sum + f.1));
    Snapshot { id, created, files, bytes }
}

/// The snapshot just made, counted from the disk, if it is still among `all`.
fn saved(root: &Path, all: Vec<(u64, String)>, id: &str) -> Result<Snapshot, String> {
    let x = all.into_iter().find(|x| x.1 == id).ok_or("The backup was not saved.")?;
    let held = files(&root.join(&x.1));
    Ok(counted(x, &held))
}

fn list_at(root: &Path) -> Vec<Snapshot> {
    ids_at(root).into_iter().map(|x| { let held = files(&root.join(&x.1)); counted(x, &held) }).collect()
}

/// returns what the snapshot has that is gone now, as (path in the snapshot, where it goes back)
/// A file whose bundle is still there goes back beside it under its own name, so a restored .utoc or .ucas matches the .pak
fn missing_at(snap: &Path, mods: &Path, win64: &Path) -> Result<(Vec<(PathBuf, PathBuf)>, Vec<(PathBuf, PathBuf)>), String> {
    Ok(missing_of(try_files(&snap.join("mods"))?, try_files(&snap.join("win64"))?, try_files(mods)?, try_setup_files(win64)?))
}

/// `missing_at` from the files listed in a snapshot and those there `now` and in `setup`.
fn missing_of(held_mods: Vec<(PathBuf, u64)>, held_setup: Vec<(PathBuf, u64)>, now: Vec<(PathBuf, u64)>, setup: Vec<(PathBuf, u64)>) -> (Vec<(PathBuf, PathBuf)>, Vec<(PathBuf, PathBuf)>) {
    let have_setup: HashSet<_> = setup.iter().map(|f| setup_key(&f.0)).collect();
    // each file still present matches one snapshot file of its name: same spot first, then same folder, then any folder; mods sharing a name stay two
    let folder = |p: &Path| p.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut left: std::collections::HashMap<String, Vec<(PathBuf, u64, PathBuf)>> = std::collections::HashMap::new();
    for (p, n) in &now {
        left.entry(mod_key(p)).or_default().push((folder(p), *n, p.clone()));
    }
    // a file's bundle, by its own name (priority and all): two priorities of one mod are two bundles
    let stem = |p: &Path| if crate::xtra_bundle::is_main(p) { crate::xtra_bundle::stem_of(p) } else { p.file_stem().unwrap_or_default().to_string_lossy().into_owned() };
    let bundle = |p: &Path| (folder(p), stem(p).to_lowercase());
    let kind = |p: &Path| {
        let x = if crate::xtra_bundle::is_main(p) { "pak".into() } else { p.extension().unwrap_or_default().to_string_lossy().to_lowercase() };
        ["pak", "utoc", "ucas"].contains(&x.as_str()).then_some(x)
    };
    // a bundle's mod files with their sizes (a readme has none): the .pak of every mod with a container is as small as the next one's
    let parts = |all: &[(PathBuf, u64)]| all.iter().fold(std::collections::HashMap::new(), |mut m: std::collections::HashMap<_, Vec<(String, u64)>>, (p, n)| {
        let its = m.entry(bundle(p)).or_default();
        if let Some(k) = kind(p) { its.push((k, *n)) }
        m
    });
    let mut gone = held_mods;
    let (parts_now, parts_then) = (parts(&now), parts(&gone));
    let fits = |at: &Path, p: &Path, whole: bool| {
        let (a, b) = (&parts_now[&bundle(at)], &parts_then[&bundle(p)]);
        !a.is_empty() && a.iter().all(|x| b.contains(x)) && (!whole || a.len() == b.len())
    };
    // each snapshot bundle (its folder and name) found again: where it is now, without the extension ("Sub/Cool_99_P")
    let mut found: std::collections::HashMap<(PathBuf, String), PathBuf> = std::collections::HashMap::new();
    let mut whose = std::collections::HashMap::new();
    let mut take = |p: &Path, n: u64, step: usize| {
        let Some(v) = left.get_mut(&mod_key(p)) else { return false };
        // a companion stands with its .pak, never in another bundle
        let of = found.get(&bundle(p)).filter(|_| !crate::xtra_bundle::is_main(p));
        let its = |at: &Path| of.is_none_or(|b| crate::xtra_bundle::same_name(b, &at.with_file_name(stem(at))))
            && (crate::xtra_bundle::is_main(p) || whose.get(&bundle(at)).is_none_or(|b| *b == bundle(p)));
        let own = |f: &Path, at: &Path| f == folder(p) && stem(at).eq_ignore_ascii_case(&stem(p));
        // a switch keeps the size, so another size at its own place can be another mod, and this one is looked for by its whole name
        let taken = step == 2 && crate::xtra_bundle::is_main(p) && v.iter().any(|(f, _, at)| own(f, at));
        let Some(i) = v.iter().position(|(f, m, at)| its(at) && match step {
            0 => crate::xtra_bundle::same_name(at, p),
            1 => own(f, at) && *m == n,
            2 => taken && at.file_name() == p.file_name() && *m == n && fits(at, p, false),
            3 => own(f, at),
            4 | 5 => *f == folder(p) && fits(at, p, step == 4),
            6 => *f == folder(p),
            7 | 8 => fits(at, p, step == 7),
            _ => *m == n,
        }) else { return false };
        let (_, _, at) = v.remove(i);
        if kind(p).is_some() { // a note says nothing about where the mod is
            whose.insert(bundle(&at), bundle(p));
            found.insert(bundle(p), at.with_file_name(stem(&at)));
        }
        true
    };
    for step in 0..10 {
        gone.retain(|(p, n)| !take(p, *n, step));
    }
    let gone = gone.into_iter().map(|g| g.0);
    let mut gone_mods: Vec<(PathBuf, PathBuf)> = gone.map(|p| {
        // a companion of a bundle that is still there (renamed or moved) goes back beside it, under its name now
        let to = match (found.get(&bundle(&p)), p.extension()) {
            // it is there under its own name: an on or off copy that is gone goes back as itself
            (Some(stay), _) if crate::xtra_bundle::same_name(stay, &p.with_file_name(stem(&p))) => p.clone(),
            // put after the name, whose own dots stay ("Skin.v2_P" is no extension). A main file takes the name a switch gives it
            (Some(stay), Some(_)) if crate::xtra_bundle::is_main(&p) => crate::xtra_bundle::companion(&stay.with_file_name(format!("{}.pak", stay.file_name().unwrap_or_default().to_string_lossy())),
                p.file_name().and_then(|n| n.to_str()).map_or("pak", |n| &n[(stem(&p).len() + 1).min(n.len())..])), // the whole ending: two off copies stay two
            (Some(stay), Some(ext)) => stay.with_file_name(format!("{}.{}", stay.file_name().unwrap_or_default().to_string_lossy(), ext.to_string_lossy())),
            _ => p.clone(),
        };
        (p, to)
    }).collect();
    // two files never go to one place: the one whose own place it is, or else the first, gets it, and the other goes back as itself
    let key = |p: &Path| p.to_string_lossy().to_lowercase();
    loop {
        let mut used: HashSet<String> = gone_mods.iter().filter(|(p, to)| p == to).map(|(p, _)| key(p)).collect();
        let Some(clash) = gone_mods.iter_mut().find(|(p, to)| p != to && !used.insert(key(to))) else { break };
        clash.1 = clash.0.clone();
    }
    let gone_setup = held_setup.into_iter().map(|f| f.0).filter(|p| !have_setup.contains(&setup_key(p))).map(|p| (p.clone(), p)).collect();
    (gone_mods, gone_setup)
}

fn restore_at(snap: &Path, mods: &Path, win64: &Path) -> Result<Restored, String> {
    let (gone_mods, gone_setup) = missing_at(snap, mods, win64).map_err(|e| format!("Could not read every file, so nothing was restored: {e}"))?;
    // (the snapshot's file, its temporary name, where it goes)
    let plan = |list: &[(PathBuf, PathBuf)], from: &Path, to: &Path| -> Vec<(PathBuf, PathBuf, PathBuf)> {
        list.iter().filter(|(_, back)| !to.join(back).exists()).map(|(rel, back)| {
            let dest = to.join(back);
            (from.join(rel), dest.with_file_name(format!("{}.repakxtra-restoring", dest.file_name().unwrap_or_default().to_string_lossy())), dest)
        }).collect()
    };
    let (mods_plan, setup_plan) = (plan(&gone_mods, &snap.join("mods"), mods), plan(&gone_setup, &snap.join("win64"), win64));
    let allowed = || {
        // the loader's own files never go back while the game runs, and one locked mod refuses the whole restore
        if !setup_plan.is_empty() && crate::xtra_lock::game_open() {
            return Err("Marvel Rivals is running. Close it first. Nothing was restored.".to_string());
        }
        crate::xtra_lock::change_always(&mods_plan.iter().map(|p| &p.2).collect::<Vec<_>>())
    };
    allowed()?;
    // copies go in under temp names first, so a cut-short copy never counts as restored and a refusal leaves nothing behind
    let all: Vec<_> = mods_plan.iter().chain(&setup_plan).collect();
    let drop_tmps = || mods_plan.iter().chain(&setup_plan).for_each(|p| { let _ = fs::remove_file(&p.1); });
    for (from, tmp, dest) in &all {
        if let Err(e) = fs::create_dir_all(dest.parent().unwrap_or(mods)).and_then(|_| fs::copy(from, tmp)) {
            drop_tmps();
            return Err(format!("Could not put back {}: {e}", dest.display()));
        }
    }
    // Setup's files first, right after the lock was asked, then each .pak after its .utoc and .ucas, so the game never sees a pak without its index
    let mut all = all;
    all.sort_by_key(|p| (p.2.starts_with(mods), [".pak", ".bak_repak", ".pak_disabled"].iter().any(|x| p.2.to_string_lossy().to_lowercase().ends_with(x))));
    // the lock is asked again before the first rename; from there only same-folder renames remain, and none of the names was there before
    if let Err(e) = allowed() {
        drop_tmps();
        return Err(e);
    }
    let mut placed: Vec<&Path> = Vec::new();
    for (_, tmp, dest) in &all {
        let r = if dest.exists() { Err(format!("{} is there again", dest.display())) } else { fs::rename(tmp, dest).map_err(|e| format!("Could not put back {}: {e}", dest.display())) };
        if let Err(e) = r {
            // never one the game could have by now: it stays and is named
            let stays = |p: &Path| if p.starts_with(mods) { crate::xtra_lock::change_always(&[p]).is_err() } else { crate::xtra_lock::game_open() };
            let stuck: Vec<String> = placed.iter().rev().filter(|p| stays(p) || fs::remove_file(p).is_err()).map(|p| p.display().to_string()).collect();
            drop_tmps();
            return Err(crate::xtra_lock::stayed(e, "These went back before it stopped", &stuck));
        }
        placed.push(dest);
    }
    Ok(Restored { mods: mods_plan.len(), setup: setup_plan.len() })
}

/// Snapshot ids are folder names: digits only, so an id never reaches outside the snapshots folder.
fn check_id(id: &str) -> Result<(), String> {
    if id.is_empty() || !id.bytes().all(|c| c.is_ascii_digit()) { Err("Unknown backup".into()) } else { Ok(()) }
}

/// The folder of a whole snapshot, for everything that reads one.
pub(crate) fn snap_dir(id: &str) -> Result<PathBuf, String> {
    whole_at(&root(), id)
}
fn whole_at(root: &Path, id: &str) -> Result<PathBuf, String> {
    check_id(id)?;
    let snap = root.join(id);
    if !snap.is_dir() { return Err("This backup is not there anymore.".into()) }
    if unfinished(root, id).try_exists().unwrap_or(true) { return Err("This backup is not whole, so it was not used.".into()) }
    Ok(snap)
}

fn dirs_of(state: &State<'_, Arc<Mutex<crate::AppState>>>) -> Result<(PathBuf, PathBuf), String> {
    let mods = state.lock().unwrap().game_path.clone();
    let win64 = crate::xtra_setup::win64_dir(&mods).ok_or("Set the game mods path in Settings first")?;
    Ok((mods, win64))
}

pub(crate) async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn snapshot_list() -> Result<Vec<Snapshot>, String> {
    blocking(|| Ok(list_at(&root()))).await
}

/// The size a snapshot would be now: (files, bytes).
#[tauri::command]
pub async fn snapshot_estimate(state: State<'_, Arc<Mutex<crate::AppState>>>) -> Result<(usize, u64), String> {
    let (mods, win64) = dirs_of(&state)?;
    blocking(move || {
        let all: Vec<_> = files(&mods).into_iter().chain(setup_files(&win64)).collect();
        Ok((all.len(), all.iter().map(|f| f.1).sum()))
    }).await
}

/// Setup > Snapshots > Export: snapshot `id`'s mod files as a .zip where the person chose (export_at). Returns the file count.
#[tauri::command]
pub async fn snapshot_export(id: String, path: String) -> Result<u64, String> {
    let _alone = crate::xtra_mutation::alone("a backup export")?; // no Delete, cleanup, or pruning takes its source meanwhile
    let snap = snap_dir(&id)?;
    let to = PathBuf::from(path);
    if !to.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) { return Err("Save it as a .zip file.".into()) }
    crate::xtra_lock::output(&to).map_err(crate::xtra_lock::plain)?;
    blocking(move || export_at(&snap, &to)).await
}

/// Setup > Snapshots > Import: a .zip the person picked becomes the newest snapshot (import_at).
#[tauri::command]
pub async fn snapshot_import(path: String) -> Result<Snapshot, String> {
    let _alone = crate::xtra_mutation::alone("a backup")?;
    let zip = PathBuf::from(path);
    if !zip.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) || !zip.is_file() {
        return Err("Pick a .zip file.".into());
    }
    let id = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e| e.to_string())?.as_secs().to_string();
    blocking(move || { fs::create_dir_all(root()).map_err(|e| e.to_string())?; import_at(&root(), &id, &zip) }).await
}

/// `page`: the page's loadouts and settings (custom/backupApp.ts).
#[tauri::command]
pub async fn snapshot_create(page: serde_json::Value, state: State<'_, Arc<Mutex<crate::AppState>>>) -> Result<Snapshot, String> {
    let _alone = crate::xtra_mutation::alone("a backup")?; // no mod change mixes file versions into the copy
    let (mods, win64) = dirs_of(&state)?;
    let id = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e| e.to_string())?.as_secs().to_string();
    let app = xtra_snapshot_app::collect(&page, &state.lock().unwrap())?;
    blocking(move || create_at(&root(), &id, &mods, &win64, &app)).await
}

/// The snapshot is of another mods folder that is still there (another install of the game).
fn of_another(snap: &Path, mods: &Path) -> bool {
    fs::read_to_string(snap.join(OF)).is_ok_and(|of| !crate::xtra_installs::same(Path::new(&of), mods) && Path::new(&of).is_dir())
}

/// The newest snapshot of this install and how much of it is gone, reading only that one, once.
fn newest_missing(root: &Path, mods: &Path, win64: &Path) -> Option<(Snapshot, usize, usize)> {
    // another install's backups say nothing about this one
    let newest = ids_at(root).into_iter().find(|x| !of_another(&root.join(&x.1), mods))?;
    let held = files(&root.join(&newest.1));
    // a folder of it by any case, as Windows opens it
    let part = |name: &str| held.iter().filter_map(|(p, n)| {
        let mut c = p.components();
        c.next()?.as_os_str().eq_ignore_ascii_case(name).then(|| (c.as_path().to_path_buf(), *n))
    }).collect::<Vec<_>>();
    let (m, s) = missing_of(part("mods"), part("win64"), files(mods), setup_files(win64));
    Some((counted(newest, &held), m.len(), s.len()))
}

/// How much of the newest snapshot is gone: (snapshot, mod files gone, Setup files gone). The startup check reads it.
#[tauri::command]
pub async fn snapshot_missing(state: State<'_, Arc<Mutex<crate::AppState>>>) -> Result<Option<(Snapshot, usize, usize)>, String> {
    let (mods, win64) = dirs_of(&state)?;
    blocking(move || Ok(newest_missing(&root(), &mods, &win64))).await
}

pub(crate) fn check_install(current: &Path, selected: &Path) -> Result<(), String> {
    if crate::xtra_installs::same(current, selected) { Ok(()) } else { Err("The game install changed. Switch back to the original install and restore again.".into()) }
}

#[tauri::command]
pub async fn snapshot_restore(id: String, game_path: PathBuf, state: State<'_, Arc<Mutex<crate::AppState>>>) -> Result<Restored, String> {
    let _alone = crate::xtra_mutation::alone("a restore")?;
    crate::xtra_identity::upstream_guard()?;
    let (mods, win64) = dirs_of(&state)?;
    check_install(&mods, &game_path)?;
    let snap = snap_dir(&id)?;
    blocking(move || restore_at(&snap, &mods, &win64).map_err(crate::xtra_lock::plain)).await // restore_at asks the lock
}

#[tauri::command]
pub async fn snapshot_delete(id: String) -> Result<(), String> {
    let _mutation = crate::xtra_mutation::edit()?; // never the snapshot a restore is reading
    check_id(&id)?;
    blocking(move || discard(&root(), &id).map_err(|e| format!("Could not delete the backup: {e}"))).await
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local!(pub(super) static WALKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });

    #[test]
    fn older_backups_are_not_read_to_make_one_or_to_check_for_loss() {
        let t = tempfile::tempdir().unwrap();
        let (root, mods, win64) = (t.path().join("snaps"), t.path().join("mods"), t.path().join("win64"));
        for f in ["A_P.pak", "B_P.pak", "Sub/C_P.pak"] { put(&mods.join(f), f) }
        put(&win64.join("dsound.dll"), "loader");
        for id in ["1", "2", "3"] { create_at(&root, id, &mods, &win64).unwrap(); }
        let walks = |f: &dyn Fn()| { WALKS.with(|w| w.set(0)); f(); WALKS.with(|w| w.get()) };
        assert_eq!(walks(&|| { create_at(&root, "4", &mods, &win64).unwrap(); }), 1, "only the new one is counted");
        assert_eq!(ids_at(&root).into_iter().map(|x| x.1).collect::<Vec<_>>(), ["4", "3", "2"]);

        // the newest is another install's, so the one before it answers
        let other = t.path().join("other");
        fs::create_dir_all(&other).unwrap();
        fs::write(root.join("4").join(OF), other.to_string_lossy().as_bytes()).unwrap();
        fs::remove_file(mods.join("B_P.pak")).unwrap();
        fs::remove_file(win64.join("dsound.dll")).unwrap();
        // its folder, and the two folders of now (~mods and plugins)
        assert_eq!(walks(&|| { newest_missing(&root, &mods, &win64); }), 3);
        let (snap, m, s) = newest_missing(&root, &mods, &win64).unwrap();
        assert_eq!(Some(&snap), list_at(&root).iter().find(|x| x.id == "3"), "counted like the list");
        let at = missing_at(&root.join("3"), &mods, &win64).unwrap();
        assert_eq!((m, s), (at.0.len(), at.1.len()), "the same loss a restore finds");
        assert_eq!((m, s), (1, 1));
        assert_eq!(newest_missing(&t.path().join("none"), &mods, &win64), None);
    }

    fn create_at(root: &Path, id: &str, mods: &Path, win64: &Path) -> Result<Snapshot, String> {
        super::create_at(root, id, mods, win64, &[])
    }

    fn put(p: &Path, body: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }

    #[test]
    fn keys_ignore_priority_folder_and_off_state() {
        assert_eq!(mod_key(Path::new("A/Cool_9999999_P.pak")), "cool.pak");
        assert_eq!(mod_key(Path::new("Cool_P.bak_repak")), "cool.pak");
        assert_eq!(mod_key(Path::new("Cool_P.pak.bak_repak")), "cool.pak");
        assert_eq!(mod_key(Path::new("Cool_99_P.pak_disabled")), "cool.pak");
        assert_eq!(mod_key(Path::new("!Cool_99_P.utoc")), "cool.utoc");
        assert_eq!(setup_key(Path::new("dsound.dll.disabled")), "dsound.dll");
    }

    #[test]
    fn restore_puts_back_only_what_is_gone() {
        let t = tempfile::tempdir().unwrap();
        let (root, mods, win64) = (t.path().join("snaps"), t.path().join("mods"), t.path().join("win64"));
        put(&mods.join("Sub/Skin_P.pak"), "skin");
        put(&mods.join("Gone_P.pak"), "gone");
        put(&mods.join("Off_P.pak"), "off");
        put(&mods.join("Edited_P.pak"), "old");
        put(&win64.join("dsound.dll"), "loader");
        put(&win64.join("plugins/Bypass.asi"), "asi");
        let s = create_at(&root, "100", &mods, &win64).unwrap();
        assert_eq!((s.files, s.bytes), (6, 4 + 4 + 3 + 3 + 6 + 3));

        // another install of the game does not count as missing files, until this mods folder itself is gone
        let snap = root.join("100");
        assert!(of_another(&snap, &t.path().join("other")) && !of_another(&snap, &mods));
        fs::rename(&mods, t.path().join("moved")).unwrap();
        assert!(!of_another(&snap, &t.path().join("other")));
        fs::rename(t.path().join("moved"), &mods).unwrap();

        // a game update: one mod and the bypass gone; others renamed, switched off, or changed by the user since
        fs::remove_file(mods.join("Gone_P.pak")).unwrap();
        fs::remove_file(win64.join("plugins/Bypass.asi")).unwrap();
        fs::rename(mods.join("Sub/Skin_P.pak"), mods.join("Sub/Skin_9999999_P.pak")).unwrap();
        fs::rename(mods.join("Off_P.pak"), mods.join("Off_P.bak_repak")).unwrap();
        fs::write(mods.join("Edited_P.pak"), "new").unwrap();
        fs::rename(win64.join("dsound.dll"), win64.join("dsound.dll.disabled")).unwrap();

        assert_eq!(restore_at(&root.join("100"), &mods, &win64).unwrap(), Restored { mods: 1, setup: 1 });
        assert_eq!(fs::read_to_string(mods.join("Gone_P.pak")).unwrap(), "gone");
        assert_eq!(fs::read_to_string(win64.join("plugins/Bypass.asi")).unwrap(), "asi");
        assert!(!mods.join("Sub/Skin_P.pak").exists() && !mods.join("Off_P.pak").exists(), "renamed and off mods are not doubled");
        assert!(!win64.join("dsound.dll").exists(), "the loader stays off");
        assert_eq!(fs::read_to_string(mods.join("Edited_P.pak")).unwrap(), "new", "a changed file is never overwritten");
        assert_eq!(restore_at(&root.join("100"), &mods, &win64).unwrap(), Restored { mods: 0, setup: 0 }, "a second restore changes nothing");
    }

    #[test]
    fn restore_never_switches_on_a_mod_another_manager_switched_off() {
        let t = tempfile::tempdir().unwrap();
        let (root, mods, win64) = (t.path().join("snaps"), t.path().join("mods"), t.path().join("win64"));
        for f in ["A_99_P.pak", "A_99_P.utoc", "A_99_P.ucas", "Two/A_99_P.pak", "Two/A_99_P.utoc", "Both_P.pak", "Both_P.pak_disabled"] {
            put(&mods.join(f), f);
        }
        create_at(&root, "1", &mods, &win64).unwrap();
        fs::rename(mods.join("A_99_P.pak"), mods.join("A_99_P.pak_disabled")).unwrap();
        assert_eq!(restore_at(&root.join("1"), &mods, &win64).unwrap(), Restored { mods: 0, setup: 0 });
        assert!(!mods.join("A_99_P.pak").exists(), "it stays off");

        // the copy of the same name in another folder is still its own mod, and an on and an off copy stay two
        fs::remove_file(mods.join("Two/A_99_P.pak")).unwrap();
        fs::remove_file(mods.join("Both_P.pak")).unwrap();
        fs::remove_file(mods.join("A_99_P.ucas")).unwrap();
        assert_eq!(restore_at(&root.join("1"), &mods, &win64).unwrap(), Restored { mods: 3, setup: 0 });
        assert!(mods.join("Two/A_99_P.pak").exists() && mods.join("Both_P.pak").exists() && mods.join("A_99_P.ucas").exists());
        assert!(!mods.join("A_99_P.pak").exists(), "still off");
    }

    #[test]
    fn a_companion_goes_back_beside_its_mod_whatever_its_name() {
        let t = tempfile::tempdir().unwrap();
        let (root, mods, win64) = (t.path().join("snaps"), t.path().join("mods"), t.path().join("win64"));
        for f in ["Skin.v2_P.pak", "Skin.v2_P.utoc", "Old_P.pak.bak_repak", "Old_P.utoc", "Side_P.pak", "Side_P.sig", "Side_P.utoc", "readme.txt", "readme.md"] {
            put(&mods.join(f), f);
        }
        create_at(&root, "1", &mods, &win64).unwrap();
        fs::rename(mods.join("Skin.v2_P.pak"), mods.join("Skin.v2_9999999_P.pak")).unwrap();
        for f in ["Skin.v2_P.utoc", "Old_P.utoc", "Side_P.utoc", "readme.md"] {
            fs::remove_file(mods.join(f)).unwrap();
        }
        // copies of one mod are files of their own: whichever is gone comes back, whole
        for (i, set) in [vec!["Two_P.bak_repak", "Two_P.pak.bak_repak"], vec!["Two_P.pak", "Two_P.pak.bak_repak"],
            vec!["A_9999999_P.pak", "A_9999999_P.utoc", "A_9999999_P.ucas", "A_99999999_P.pak", "A_99999999_P.utoc", "A_99999999_P.ucas"]].iter().enumerate() {
            set.iter().for_each(|f| put(&mods.join(f), f));
            let sets = t.path().join(format!("sets{i}"));
            create_at(&sets, "1", &mods, &win64).unwrap();
            for name in set.iter().map(|f| crate::xtra_bundle::stem(f)).collect::<std::collections::BTreeSet<_>>() {
                for lost in [vec![set[0]], vec![set[1]], set.iter().copied().filter(|f| crate::xtra_bundle::stem(f) == name).collect()] {
                    lost.iter().for_each(|f| fs::remove_file(mods.join(f)).unwrap());
                    restore_at(&sets.join("1"), &mods, &win64).unwrap();
                    set.iter().for_each(|f| assert_eq!(fs::read_to_string(mods.join(f)).unwrap(), *f, "{lost:?}"));
                }
            }
            set.iter().for_each(|f| fs::remove_file(mods.join(f)).unwrap());
            if i == 2 { // one switched off or given a new priority, the other lost: the one stays as it is, the lost one comes back
                // the .paks are of one size, as of every mod with a container
                let sets = t.path().join("small");
                let what = |f: &str| if f.ends_with(".pak") { "pak".to_string() } else { f.to_string() };
                set.iter().for_each(|f| put(&mods.join(f), &what(f)));
                create_at(&sets, "1", &mods, &win64).unwrap();
                for (kept, lost) in [(&set[..3], &set[3..]), (&set[3..], &set[..3])] {
                    for raised in [false, true] {
                        let names = if raised { ["A_14999999_P.pak".into(), "A_14999999_P.utoc".into(), "A_14999999_P.ucas".into()] }
                            else { [kept[0].replace(".pak", ".bak_repak"), kept[1].to_string(), kept[2].to_string()] };
                        kept.iter().zip(&names).for_each(|(f, n)| fs::rename(mods.join(f), mods.join(n)).unwrap());
                        lost.iter().for_each(|f| fs::remove_file(mods.join(f)).unwrap());
                        assert_eq!(restore_at(&sets.join("1"), &mods, &win64).unwrap().mods, 3, "{lost:?} {raised}");
                        kept.iter().zip(&names).for_each(|(f, n)| assert_eq!(fs::read_to_string(mods.join(n)).unwrap(), what(f)));
                        assert!(!mods.join(kept[0]).exists() && lost.iter().all(|f| fs::read_to_string(mods.join(f)).unwrap() == what(f)));
                        kept.iter().zip(&names).for_each(|(f, n)| fs::rename(mods.join(n), mods.join(f)).unwrap());
                    }
                }
                set.iter().for_each(|f| fs::remove_file(mods.join(f)).unwrap());
            }
            if i == 0 { // both copies gone, their container still there
                put(&mods.join("Two_P.utoc"), "toc");
                assert_eq!(restore_at(&sets.join("1"), &mods, &win64).unwrap().mods, 2);
                set.iter().chain(&["Two_P.utoc"]).for_each(|f| fs::remove_file(mods.join(f)).unwrap());
            }
        }
        restore_at(&root.join("1"), &mods, &win64).unwrap();
        let mut now: Vec<String> = fs::read_dir(&mods).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        now.sort();
        assert_eq!(now, ["Old_P.pak.bak_repak", "Old_P.utoc", "Side_P.pak", "Side_P.sig", "Side_P.utoc", "Skin.v2_9999999_P.pak", "Skin.v2_9999999_P.utoc", "readme.md", "readme.txt"]);
    }

    #[test]
    fn two_mods_of_one_name_in_two_folders_are_told_apart_when_moved() {
        let t = tempfile::tempdir().unwrap();
        let (root, mods, win64) = (t.path().join("snaps"), t.path().join("mods"), t.path().join("win64"));
        let all = |dir: &str| ["pak", "utoc", "ucas"].map(|x| mods.join(dir).join(format!("Skin_P.{x}")));
        for (dir, what) in [("Hero A", "a"), ("Hero B", "bbbb")] {
            all(dir).iter().for_each(|f| put(f, if f.extension().unwrap() == "pak" { "pak" } else { what })); // .paks of one size
        }
        put(&mods.join("Cool_P.pak"), "pak");
        put(&mods.join("cool_p.utoc"), "toc");
        create_at(&root, "1", &mods, &win64).unwrap();
        for (kept, lost) in [("Hero B", "Hero A"), ("Hero A", "Hero B")] {
            fs::rename(mods.join(kept), mods.join("Hero C")).unwrap();
            fs::remove_dir_all(mods.join(lost)).unwrap();
            assert_eq!(restore_at(&root.join("1"), &mods, &win64).unwrap().mods, 3, "{lost}");
            assert!(all(lost).iter().all(|f| f.exists()) && !mods.join(kept).exists());
            fs::rename(mods.join("Hero C"), mods.join(kept)).unwrap();
        }
        // two priorities of it in one folder, of one size in all but a note that stays behind
        fs::create_dir_all(mods.join("P")).unwrap();
        let of = |n: usize, x: &str| mods.join(format!("P/Q_{}_P.{x}", "9".repeat(n)));
        for n in [7, 8] {
            put(&of(n, "pak"), "pak");
            put(&of(n, "utoc"), &"t".repeat(n));
            put(&of(n, "ucas"), &"c".repeat(n));
        }
        put(&of(8, "txt"), "a note");
        create_at(&t.path().join("snaps2"), "1", &mods, &win64).unwrap();
        for x in ["pak", "utoc", "ucas"] {
            fs::remove_file(of(7, x)).unwrap();
            fs::rename(of(8, x), of(9, x)).unwrap();
        }
        assert_eq!(restore_at(&t.path().join("snaps2/1"), &mods, &win64).unwrap().mods, 3);
        assert!(of(7, "utoc").exists() && !of(8, "utoc").exists());
        fs::remove_dir_all(mods.join("P")).unwrap();
        // the one moved lost its .utoc, and is as big as the deleted one without it
        for (dir, toc, cas) in [("S A", 4, 8), ("S B", 7, 12)] {
            for (x, n) in [("pak", 3), ("utoc", toc), ("ucas", cas)] {
                put(&mods.join(dir).join(format!("S_P.{x}")), &"x".repeat(n));
            }
        }
        create_at(&t.path().join("snaps4"), "1", &mods, &win64).unwrap();
        fs::remove_dir_all(mods.join("S A")).unwrap();
        fs::rename(mods.join("S B"), mods.join("S C")).unwrap();
        fs::remove_file(mods.join("S C/S_P.utoc")).unwrap();
        assert_eq!(restore_at(&t.path().join("snaps4/1"), &mods, &win64).unwrap().mods, 4);
        assert!(fs::metadata(mods.join("S C/S_P.utoc")).unwrap().len() == 7 && mods.join("S A/S_P.ucas").exists() && !mods.join("S B").exists());
        // a note in the folder the mod went to, of its name
        for x in ["pak", "utoc", "ucas"] {
            put(&mods.join("T A").join(format!("T_P.{x}")), x);
        }
        put(&mods.join("T B/T_P.txt"), "a note");
        create_at(&t.path().join("snaps5"), "1", &mods, &win64).unwrap();
        for x in ["utoc", "ucas"] {
            fs::rename(mods.join("T A").join(format!("T_P.{x}")), mods.join("T B").join(format!("T_P.{x}"))).unwrap();
        }
        fs::remove_dir_all(mods.join("T A")).unwrap();
        assert_eq!(restore_at(&t.path().join("snaps5/1"), &mods, &win64).unwrap().mods, 1);
        assert!(mods.join("T B/T_P.pak").exists() && !mods.join("T A").exists());
        // two off copies of a mod whose name ends in .pak, its priority gone, both lost
        let main = ["U/X.pak_9999999_P.bak_repak", "U/X.pak_9999999_P.pak.bak_repak"];
        main.iter().for_each(|f| put(&mods.join(f), f));
        for x in ["utoc", "ucas"] {
            put(&mods.join(format!("U/X.pak_9999999_P.{x}")), x);
        }
        create_at(&t.path().join("snaps6"), "1", &mods, &win64).unwrap();
        for x in ["utoc", "ucas"] {
            fs::rename(mods.join(format!("U/X.pak_9999999_P.{x}")), mods.join(format!("U/X.pak.{x}"))).unwrap();
        }
        main.iter().for_each(|f| fs::remove_file(mods.join(f)).unwrap());
        assert_eq!(restore_at(&t.path().join("snaps6/1"), &mods, &win64).unwrap().mods, 2);
        // the place a lost .pak would take beside its container is another lost mod's own
        for f in ["V A/X_P.pak", "V A/X_P.utoc", "V A/X_P.ucas", "V Z/X.pak"] {
            put(&mods.join(f), f);
        }
        create_at(&t.path().join("snaps7"), "1", &mods, &win64).unwrap();
        for x in ["utoc", "ucas"] {
            fs::rename(mods.join(format!("V A/X_P.{x}")), mods.join(format!("V Z/X.{x}"))).unwrap();
        }
        fs::remove_dir_all(mods.join("V A")).unwrap();
        fs::remove_file(mods.join("V Z/X.pak")).unwrap();
        assert_eq!(restore_at(&t.path().join("snaps7/1"), &mods, &win64).unwrap().mods, 2);
        assert_eq!(fs::read_to_string(mods.join("V Z/X.pak")).unwrap(), "V Z/X.pak");
        assert_eq!(fs::read_to_string(mods.join("V A/X_P.pak")).unwrap(), "V A/X_P.pak");
        // two mods that swapped places and lost their containers: each pair beside its own mod
        for (dir, main, size) in [("W A", "X_P.pak_disabled", 5), ("W B", "X_P.pak", 9)] {
            put(&mods.join(dir).join(main), &"m".repeat(size));
            ["utoc", "ucas"].iter().for_each(|x| put(&mods.join(dir).join(format!("X_P.{x}")), dir));
        }
        create_at(&t.path().join("snaps8"), "1", &mods, &win64).unwrap();
        fs::rename(mods.join("W A/X_P.pak_disabled"), mods.join("W B/X_P.pak_disabled")).unwrap();
        fs::rename(mods.join("W B/X_P.pak"), mods.join("W A/X_P.pak")).unwrap();
        for f in ["W A/X_P.utoc", "W A/X_P.ucas", "W B/X_P.utoc", "W B/X_P.ucas"] {
            fs::remove_file(mods.join(f)).unwrap();
        }
        assert_eq!(restore_at(&t.path().join("snaps8/1"), &mods, &win64).unwrap().mods, 4);
        assert_eq!(fs::read_to_string(mods.join("W B/X_P.utoc")).unwrap(), "W A");
        assert_eq!(fs::read_to_string(mods.join("W A/X_P.utoc")).unwrap(), "W B");
        // notes beside two mods, of one name: the folder of one deleted, the other's renamed
        for (dir, note) in [("N A", "the note of A"), ("N B", "B's")] {
            put(&mods.join(dir).join(format!("{}_P.pak", &dir[2..])), dir);
            put(&mods.join(dir).join("readme.txt"), note);
        }
        create_at(&t.path().join("snaps3"), "1", &mods, &win64).unwrap();
        fs::remove_dir_all(mods.join("N A")).unwrap();
        fs::rename(mods.join("N B"), mods.join("N C")).unwrap();
        assert_eq!(restore_at(&t.path().join("snaps3/1"), &mods, &win64).unwrap().mods, 2);
        assert_eq!(fs::read_to_string(mods.join("N A/readme.txt")).unwrap(), "the note of A");
        assert!(!mods.join("N B").exists());
        // both folders renamed, their order swapped
        fs::rename(mods.join("Hero A"), mods.join("X")).unwrap();
        fs::rename(mods.join("Hero B"), mods.join("W")).unwrap();
        assert!(missing_at(&root.join("1"), &mods, &win64).unwrap().0.is_empty());
        fs::remove_file(mods.join("W/Skin_P.utoc")).unwrap();
        restore_at(&root.join("1"), &mods, &win64).unwrap();
        assert_eq!(fs::read_to_string(mods.join("X/Skin_P.utoc")).unwrap(), "a");
        assert_eq!(fs::read_to_string(mods.join("W/Skin_P.utoc")).unwrap(), "bbbb");
    }

    #[test]
    fn a_restore_is_refused_whole() {
        use crate::xtra_lock::test::*;
        let f = Fake::new(&["A_P.pak", "Sub/B_P.pak", "Sub/B_P.utoc", "C_P.pak"]);
        let (root, win64) = (f.dir.path().join("snaps"), f.dir.path().join("win64"));
        put(&win64.join("dsound.dll"), "loader");
        create_at(&root, "1", &f.mods, &win64).unwrap();
        for n in ["A_P.pak", "Sub/B_P.pak", "Sub/B_P.utoc"] {
            fs::remove_file(f.p(n)).unwrap();
        }
        let before = f.tree();
        let restore = || restore_at(&root.join("1"), &f.mods, &win64);
        let refused = |why: &str| {
            let e = restore().unwrap_err();
            assert!(e.contains(why), "{e}");
            assert_eq!(f.tree(), before, "{why}: no file and no half copy");
        };
        // the list names a mod that is gone from the library: nothing can be matched
        f.loaded(&["A_P"]);
        f.run(|| refused("[game_running]"));
        f.state("mounted|");
        f.run(|| refused("[game_running]"));
        // the bypass never opened a restore
        with(vec![Game { bypass: true, ..f.game.clone() }], || refused("[game_running]"));
        // the key pressed while the copies are made: asked again before the first file goes in
        for state in [vec!["A_P"], vec!["Nowhere_P"]] {
            pressed_after(&f, 1, &state, || refused("[game_running]"));
        }
        pressed_after(&f, 1, &["C_P"], || assert!(restore().is_ok(), "another mod loaded is no reason"));
        for n in ["A_P.pak", "Sub/B_P.pak", "Sub/B_P.utoc"] {
            fs::remove_file(f.p(n)).unwrap();
        }
        // a loader file to put back: never while the game runs
        fs::remove_file(win64.join("dsound.dll")).unwrap();
        f.state("unmounted|end");
        f.run(|| refused("Nothing was restored"));
        assert!(!win64.join("dsound.dll").exists());
        assert_eq!(restore().unwrap(), Restored { mods: 3, setup: 1 }, "the game closed");
    }

    #[test]
    fn an_unchanged_file_is_linked_to_the_last_snapshot_a_changed_one_copied() {
        let t = tempfile::tempdir().unwrap();
        let (root, mods, win64) = (t.path().join("snaps"), t.path().join("mods"), t.path().join("win64"));
        put(&mods.join("Same_P.pak"), "same");
        put(&mods.join("Changed_P.pak"), "old");
        create_at(&root, "1", &mods, &win64).unwrap();
        fs::write(mods.join("Changed_P.pak"), "new!").unwrap();
        create_at(&root, "2", &mods, &win64).unwrap();
        assert_eq!(fs::read_to_string(root.join("2/mods/Changed_P.pak")).unwrap(), "new!");
        assert_eq!(fs::read_to_string(root.join("1/mods/Changed_P.pak")).unwrap(), "old", "the old snapshot keeps its copy");
        // one file on disk (a write through one name shows in the other), and deleting the first leaves the second's whole
        fs::write(root.join("1/mods/Same_P.pak"), "link").unwrap();
        assert_eq!(fs::read_to_string(root.join("2/mods/Same_P.pak")).unwrap(), "link");
        fs::remove_dir_all(root.join("1")).unwrap();
        assert_eq!(fs::read_to_string(root.join("2/mods/Same_P.pak")).unwrap(), "link");
        fs::write(root.join("2/mods/Same_P.pak"), "x").unwrap();
        create_at(&root, "3", &mods, &win64).unwrap();
        assert_eq!(fs::read_to_string(root.join("3/mods/Same_P.pak")).unwrap(), "same", "a snapshot copy that no longer matches is not linked");
        // a replaced mod with the same size and the old one's time (an install keeps a download's time): copied
        let t0 = std::time::SystemTime::now() - std::time::Duration::from_secs(86_400);
        let stamp = |p: &Path| fs::File::options().write(true).open(p).unwrap().set_modified(t0).unwrap();
        fs::write(mods.join("Twin_P.pak"), "aaaa").unwrap();
        stamp(&mods.join("Twin_P.pak"));
        create_at(&root, "4", &mods, &win64).unwrap();
        fs::write(mods.join("Twin_P.pak"), "bbbb").unwrap();
        stamp(&mods.join("Twin_P.pak"));
        create_at(&root, "5", &mods, &win64).unwrap();
        assert_eq!(fs::read_to_string(root.join("5/mods/Twin_P.pak")).unwrap(), "bbbb");
        assert_eq!(fs::read_to_string(root.join("4/mods/Twin_P.pak")).unwrap(), "aaaa");
    }

    #[test]
    fn an_imported_zip_keeps_only_mod_files_and_restores_like_a_snapshot() {
        use std::io::Write;
        let t = tempfile::tempdir().unwrap();
        let (root, mods, win64) = (t.path().join("snaps"), t.path().join("mods"), t.path().join("win64"));
        fs::create_dir_all(&root).unwrap();
        let zip_at = |name: &str, entries: &[(&str, &str)]| {
            let path = t.path().join(name);
            let mut z = zip::ZipWriter::new(fs::File::create(&path).unwrap());
            for (n, body) in entries {
                z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
                z.write_all(body.as_bytes()).unwrap();
            }
            z.finish().unwrap();
            path
        };
        // a snapshot's own layout inside one folder, with a loader and a readme that must not come in
        let a = zip_at("a.zip", &[("1700/mods/Sub/Skin_P.pak", "skin"), ("1700/mods/Skin_P.utoc", "toc"), ("1700/win64/dsound.dll", "x"), ("1700/readme.txt", "hi")]);
        let s = import_at(&root, "10", &a).unwrap();
        assert_eq!(s.files, 2);
        assert!(!root.join("10/win64").exists(), "no loader or plugin from a zip");
        assert_eq!(restore_at(&root.join("10"), &mods, &win64).unwrap(), Restored { mods: 2, setup: 0 });
        assert_eq!(fs::read_to_string(mods.join("Sub/Skin_P.pak")).unwrap(), "skin");
        // a plain zip of mods, and one with nothing to import
        let b = zip_at("b.zip", &[("Cool_P.pak", "c")]);
        assert_eq!(import_at(&root, "10", &b).unwrap().id, "11", "the next free id");
        let c = zip_at("c.zip", &[("notes.txt", "n")]);
        assert!(import_at(&root, "12", &c).is_err());
        assert!(fs::read_dir(&root).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().starts_with(".staging")), "no staging left");
        // an export imports back as the same mod files
        let out = t.path().join("out.zip");
        assert_eq!(export_at(&root.join("10"), &out).unwrap(), 2);
        let back = import_at(&root, "20", &out).unwrap();
        assert_eq!(back.files, 2);
        assert_eq!(fs::read_to_string(root.join(&back.id).join("mods/Sub/Skin_P.pak")).unwrap(), "skin");
        assert!(!t.path().join("out.zip.repakxtra-part").exists());
        assert_eq!(export_at(&root.join("10"), &out).unwrap(), 2, "an export over an existing file replaces it");
        assert_eq!(import_at(&root, "30", &out).unwrap().files, 2);
        // a mod another manager switched off comes in whole
        let d = zip_at("d.zip", &[("Off_P.pak_disabled", "p"), ("Off_P.utoc", "t"), ("Off_P.ucas", "c")]);
        assert_eq!(import_at(&root, "40", &d).unwrap().files, 3);
    }

    #[test]
    fn a_name_kept_in_another_folder_does_not_hide_a_deleted_mod() {
        let t = tempfile::tempdir().unwrap();
        let (root, mods, win64) = (t.path().join("snaps"), t.path().join("mods"), t.path().join("win64"));
        fs::create_dir_all(&win64).unwrap();
        // the audit's case: the same three names in two folders, one folder deleted
        for name in ["Skin_P.pak", "Skin_P.utoc", "Skin_P.ucas"] {
            put(&mods.join("Hero A").join(name), "a");
            put(&mods.join("Hero B").join(name), "bb");
        }
        put(&mods.join("Moved_P.pak"), "moved");
        create_at(&root, "100", &mods, &win64).unwrap();
        fs::remove_dir_all(mods.join("Hero B")).unwrap();
        // a mod moved to another folder with the same size still counts as there
        fs::create_dir_all(mods.join("Hero A/Sub")).unwrap();
        fs::rename(mods.join("Moved_P.pak"), mods.join("Hero A/Sub/Moved_P.pak")).unwrap();

        // and the kept folder lost one companion: it goes back to its own folder, the deleted folder's to that one
        fs::remove_file(mods.join("Hero A/Skin_P.utoc")).unwrap();

        let (mut gone, _) = missing_at(&root.join("100"), &mods, &win64).unwrap();
        gone.sort();
        let mut want: Vec<_> = ["Skin_P.pak", "Skin_P.ucas", "Skin_P.utoc"].iter().map(|n| Path::new("Hero B").join(n)).map(|p| (p.clone(), p)).collect();
        want.insert(0, (Path::new("Hero A/Skin_P.utoc").into(), Path::new("Hero A/Skin_P.utoc").into()));
        assert_eq!(gone, want);
        assert_eq!(restore_at(&root.join("100"), &mods, &win64).unwrap(), Restored { mods: 4, setup: 0 });
        assert_eq!(fs::read_to_string(mods.join("Hero B/Skin_P.pak")).unwrap(), "bb");
        assert_eq!(fs::read_to_string(mods.join("Hero B/Skin_P.utoc")).unwrap(), "bb");
        assert_eq!(fs::read_to_string(mods.join("Hero A/Skin_P.pak")).unwrap(), "a");
        assert_eq!(fs::read_to_string(mods.join("Hero A/Skin_P.utoc")).unwrap(), "a");
    }

    #[test]
    fn the_start_sweep_takes_only_staging_folders() {
        let t = tempfile::tempdir().unwrap();
        for d in [".staging-5/mods", ".staging-import-6/raw", "100/mods", ".stagingnot/x"] {
            put(&t.path().join(d).join("a.pak"), "x");
        }
        put(&t.path().join(".staging-file"), "x");
        put(&t.path().join("7/mods/a.pak"), "x");
        put(&t.path().join(".staging-7"), "");
        sweep_staging_in(t.path(), std::time::SystemTime::UNIX_EPOCH);
        assert!(t.path().join(".staging-5").exists(), "newer than the run: kept");
        sweep_staging_in(t.path(), std::time::SystemTime::now() + std::time::Duration::from_secs(60));
        let mut left: Vec<_> = fs::read_dir(t.path()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(left, [".staging-file", ".stagingnot", "100"]);
    }

    #[test]
    fn cleanup_takes_an_older_versions_unfinished_folder_too() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("snaps");
        for f in [".staging-123/mods/a.pak", "123/mods/a.pak", ".staging-import-6/raw/a.pak", "7/mods/a.pak", ".staging-7", ".staging-file", "note.txt"] {
            put(&root.join(f), "x");
        }
        clear(&root);
        assert!(!root.exists(), "{:?}", files(&root));
    }

    #[test]
    fn setup_files_are_backed_up_without_a_mods_folder() {
        let t = tempfile::tempdir().unwrap();
        let (root, mods, win64) = (t.path().join("snaps"), t.path().join("mods"), t.path().join("win64"));
        put(&win64.join("dsound.dll"), "loader");
        assert_eq!(create_at(&root, "1", &mods, &win64).map(|s| s.files), Ok(1));
        assert!(create_at(&root, "2", Path::new("bad\0name"), &win64).unwrap_err().starts_with("Could not read every file"));
    }

    #[test]
    fn keeps_the_newest_three() {
        let t = tempfile::tempdir().unwrap();
        let (root, mods, win64) = (t.path().join("snaps"), t.path().join("mods"), t.path().join("win64"));
        assert!(create_at(&root, "1", &mods, &win64).is_err(), "nothing to copy");
        put(&mods.join("A_P.pak"), "a");
        for id in ["1", "2", "3", "4"] {
            create_at(&root, id, &mods, &win64).unwrap();
        }
        assert_eq!(list_at(&root).iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["4", "3", "2"]);
        assert!(snap_dir("..\\x").is_err() && snap_dir("").is_err());
    }

    #[test]
    fn same_second_and_cut_short_copies() {
        let t = tempfile::tempdir().unwrap();
        let (root, mods, win64) = (t.path().join("snaps"), t.path().join("mods"), t.path().join("win64"));
        put(&mods.join("A_P.pak"), "a");
        let (a, b) = (create_at(&root, "50", &mods, &win64).unwrap(), create_at(&root, "50", &mods, &win64).unwrap());
        assert_eq!((a.id.as_str(), b.id.as_str()), ("50", "51"), "the second in one second gets its own folder");
        put(&root.join("60/mods/A_P.pak"), "a");
        put(&root.join(".staging-60"), "");
        assert_eq!(list_at(&root).len(), 2, "a copy cut short is never listed");
        assert_eq!(create_at(&root, "60", &mods, &win64).unwrap().id, "61", "nor written into");
    }

    /// The first mod an import has unpacked, whatever its folder is called.
    fn unpacked(root: &Path) -> PathBuf {
        fs::read_dir(root).into_iter().flatten().flatten().map(|e| e.path().join("raw/mods/M000_P.pak")).find(|p| p.exists()).unwrap_or_default()
    }

    /// Opens `file` the moment it is there, as a virus scanner does, sharing it as `share` says.
    #[cfg(windows)]
    fn read_while_made(file: impl Fn() -> PathBuf + Send + 'static, share: u32) -> std::thread::JoinHandle<Option<fs::File>> {
        use std::os::windows::fs::OpenOptionsExt;
        std::thread::spawn(move || {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
            while std::time::Instant::now() < until {
                if let Ok(f) = fs::File::options().read(true).share_mode(share).open(file()) { return Some(f); }
            }
            None
        })
    }

    #[cfg(windows)]
    #[test]
    fn a_backup_is_made_while_another_program_reads_a_file_in_it() {
        let t = tempfile::tempdir().unwrap();
        let (root, mods, win64) = (t.path().join("snaps"), t.path().join("mods"), t.path().join("win64"));
        (0..300).for_each(|n| put(&mods.join(format!("M{n:03}_P.pak")), "mod"));
        // 7 shares reading, writing, and deleting, 1 only reading
        for (id, share) in [("5", 7), ("6", 1)] {
            let scanner = read_while_made({ let f = root.join(id).join("mods/M000_P.pak"); move || f.clone() }, share);
            let made = create_at(&root, id, &mods, &win64);
            assert!(scanner.join().unwrap().is_some(), "the file was open before the backup was done, and still is");
            assert_eq!(made.unwrap().files, 300);
        }
        assert_eq!(list_at(&root).len(), 2);
    }

    #[cfg(windows)]
    #[test]
    fn a_backup_is_imported_while_another_program_reads_a_file_in_it() {
        let t = tempfile::tempdir().unwrap();
        let (root, zip) = (t.path().join("snaps"), t.path().join("in.zip"));
        fs::create_dir_all(&root).unwrap();
        let fill = |body: &str| {
            let mut z = zip::ZipWriter::new(fs::File::create(&zip).unwrap());
            for n in 0..300 {
                z.start_file(format!("mods/M{n:03}_P.pak"), zip::write::SimpleFileOptions::default()).unwrap();
                std::io::Write::write_all(&mut z, body.as_bytes()).unwrap();
            }
            z.finish().unwrap();
        };
        fill("mod");
        let scanner = read_while_made({ let root = root.clone(); move || unpacked(&root) }, 1);
        let made = import_at(&root, "5", &zip);
        let held = scanner.join().unwrap();
        assert!(held.is_some(), "the file was open before the import was done");
        assert_eq!(made.unwrap().files, 300);
        // the unpacked rest, still linked to the first backup, is not written by a second import with its id
        fill("new");
        assert_eq!(import_at(&root, "5", &zip).unwrap().id, "6");
        let is = |id: &str| fs::read_to_string(root.join(id).join("mods/M000_P.pak")).unwrap();
        assert_eq!((is("5"), is("6")), ("mod".to_string(), "new".to_string()));
        drop(held);
        sweep_staging_in(&root, std::time::SystemTime::now() + std::time::Duration::from_secs(60));
        assert_eq!(fs::read_dir(&root).unwrap().count(), 2, "the next start takes the unpacked rest");
    }

    #[cfg(windows)]
    #[test]
    fn storage_cleanup_never_lists_or_reads_a_backup_it_could_not_delete_whole() {
        use std::os::windows::fs::OpenOptionsExt;
        let t = tempfile::tempdir().unwrap();
        let (root, mods, win64) = (t.path().join("snapshots"), t.path().join("mods"), t.path().join("win64"));
        put(&mods.join("A_P.pak"), "a");
        put(&mods.join("B_P.pak"), "b");
        ["1", "2"].iter().for_each(|id| { create_at(&root, id, &mods, &win64).unwrap(); });
        put(&root.join("3/mods/C_P.pak"), "c"); // cut short earlier
        put(&unfinished(&root, "3"), "");
        assert!(whole_at(&root, "1").is_ok() && whole_at(&root, "3").is_err() && whole_at(&root, "9").is_err());
        let open = |f: &str| fs::File::options().read(true).share_mode(1).open(root.join(f)).unwrap();
        let held = [open("1/mods/A_P.pak"), open("3/mods/C_P.pak")];
        crate::xtra_cleanup::clear_at(t.path(), &["snapshots".into()]).unwrap();
        assert!(root.join("1/mods/A_P.pak").exists() && !root.join("2").exists() && root.join("3/mods/C_P.pak").exists());
        assert!(list_at(&root).is_empty() && whole_at(&root, "1").is_err() && whole_at(&root, "3").is_err());
        drop(held);
        crate::xtra_cleanup::clear_at(t.path(), &["snapshots".into()]).unwrap();
        assert!(!root.exists());
    }

    #[cfg(windows)]
    #[test]
    fn a_folder_that_cannot_be_listed_stops_a_restore_and_an_export() {
        let t = tempfile::tempdir().unwrap();
        let (root, mods, win64) = (t.path().join("snaps"), t.path().join("mods"), t.path().join("win64"));
        put(&mods.join("A_P.pak"), "a");
        put(&mods.join("Sub/B_P.pak"), "b");
        create_at(&root, "1", &mods, &win64).unwrap();
        fs::remove_dir_all(&mods).unwrap();
        let (sub, who) = (root.join("1/mods/Sub"), format!("{}:(RD)", std::env::var("USERNAME").unwrap()));
        let icacls = |args: &[&str]| assert!(crate::hidden_command("icacls").arg(&sub).args(args).output().unwrap().status.success());
        icacls(&["/deny", &who]);
        let (back, out) = (restore_at(&root.join("1"), &mods, &win64), export_at(&root.join("1"), &t.path().join("out.zip")));
        icacls(&["/reset"]);
        assert!(back.is_err() && out.is_err(), "{back:?} {out:?}");
        assert!(!mods.join("A_P.pak").exists() && !t.path().join("out.zip").exists(), "nothing was done");
        assert_eq!(restore_at(&root.join("1"), &mods, &win64).unwrap().mods, 2);
    }

    #[cfg(windows)]
    #[test]
    fn an_old_backup_another_program_reads_never_stops_a_new_one() {
        use std::os::windows::fs::OpenOptionsExt;
        let t = tempfile::tempdir().unwrap();
        let (root, mods, win64) = (t.path().join("snaps"), t.path().join("mods"), t.path().join("win64"));
        put(&mods.join("A_P.pak"), "a");
        put(&win64.join("dsound.dll"), "loader");
        (1..=KEEP).for_each(|id| { create_at(&root, &id.to_string(), &mods, &win64).unwrap(); });
        let held = fs::File::options().read(true).share_mode(1).open(root.join("1/win64/dsound.dll")).unwrap();
        create_at(&root, "90", &mods, &win64).unwrap();
        let ids = list_at(&root).into_iter().map(|s| s.id).collect::<Vec<_>>();
        assert!(ids.len() == KEEP && ids[0] == "90" && !ids.contains(&"1".to_string()), "the half deleted one is never listed: {ids:?}");
        drop(held);
        sweep_staging_in(&root, std::time::SystemTime::now() + std::time::Duration::from_secs(60));
        assert!(!root.join("1").exists() && !unfinished(&root, "1").exists(), "the next start takes its rest");
    }

    #[cfg(windows)]
    #[test]
    fn a_failed_backup_leaves_no_half_one_and_keeps_the_older_ones() {
        use std::os::windows::fs::OpenOptionsExt;
        let t = tempfile::tempdir().unwrap();
        let (root, mods, win64) = (t.path().join("snaps"), t.path().join("mods"), t.path().join("win64"));
        put(&mods.join("A_P.pak"), "a");
        ["1", "2", "3"].iter().for_each(|id| { create_at(&root, id, &mods, &win64).unwrap(); });
        let ids = || list_at(&root).into_iter().map(|s| s.id).collect::<Vec<_>>();
        let names = || { let mut n: Vec<_> = fs::read_dir(&root).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect(); n.sort(); n };
        (0..300).for_each(|n| put(&mods.join(format!("M{n:03}_P.pak")), "mod"));
        let unreadable = fs::File::options().read(true).share_mode(0).open(mods.join("M299_P.pak")).unwrap();
        assert!(create_at(&root, "4", &mods, &win64).is_err());
        assert_eq!(names(), ["1", "2", "3"], "nothing of it is left");
        // a file in it that cannot be deleted yet
        let scanner = read_while_made({ let f = root.join("4/mods/M000_P.pak"); move || f.clone() }, 1);
        assert!(create_at(&root, "4", &mods, &win64).is_err());
        let held = scanner.join().unwrap().expect("open before the backup failed");
        assert_eq!(ids(), ["3", "2", "1"], "the rest of it is never listed");
        drop((held, unreadable));
        sweep_staging_in(&root, std::time::SystemTime::now() + std::time::Duration::from_secs(60));
        assert_eq!(names(), ["1", "2", "3"], "the next start takes the rest");
    }

    #[test]
    fn a_companion_goes_back_beside_its_pak() {
        let t = tempfile::tempdir().unwrap();
        let (root, mods, win64) = (t.path().join("snaps"), t.path().join("mods"), t.path().join("win64"));
        for ext in ["pak", "utoc", "ucas"] {
            put(&mods.join(format!("Cool_9_P.{ext}")), ext);
        }
        create_at(&root, "1", &mods, &win64).unwrap();
        // the priority went up (all three renamed into a folder), then the .utoc went missing
        fs::create_dir_all(mods.join("Sub")).unwrap();
        for ext in ["pak", "ucas"] {
            fs::rename(mods.join(format!("Cool_9_P.{ext}")), mods.join(format!("Sub/Cool_999_P.{ext}"))).unwrap();
        }
        fs::remove_file(mods.join("Cool_9_P.utoc")).unwrap();
        assert_eq!(restore_at(&root.join("1"), &mods, &win64).unwrap(), Restored { mods: 1, setup: 0 });
        assert_eq!(fs::read_to_string(mods.join("Sub/Cool_999_P.utoc")).unwrap(), "utoc", "under the surviving pak's name");
        assert!(!mods.join("Cool_9_P.utoc").exists());
    }

    #[test]
    fn the_app_folder_is_kept_apart_from_the_files() {
        let t = tempfile::tempdir().unwrap();
        let (root, mods, win64) = (t.path().join("snaps"), t.path().join("mods"), t.path().join("win64"));
        let app = [("page.json", br#"{"repakxtra.loadouts":"private"}"#.to_vec())];
        assert!(super::create_at(&root, "1", &mods, &win64, &app).is_err(), "no mods: it could push out a backup that has them");
        put(&mods.join("A_P.pak"), "a");
        let s = super::create_at(&root, "1", &mods, &win64, &app).unwrap();
        assert_eq!((s.files, s.bytes), (1, 1), "the start-up check compares missing mods with this count");
        assert_eq!(fs::read(root.join("1/app/page.json")).unwrap(), app[0].1);
        assert_eq!(restore_at(&root.join("1"), &mods, &win64).unwrap(), Restored { mods: 0, setup: 0 });

        // an export holds only mods, and an app folder in a zip never comes in
        let out = t.path().join("out.zip");
        assert_eq!(export_at(&root.join("1"), &out).unwrap(), 1);
        let mut z = zip::ZipArchive::new(fs::File::open(&out).unwrap()).unwrap();
        assert_eq!((0..z.len()).map(|i| z.by_index(i).unwrap().name().to_string()).collect::<Vec<_>>(), ["mods/A_P.pak"]);
        let mut z = zip::ZipWriter::new(fs::File::create(&out).unwrap());
        for n in ["A_P.pak", "app/page.json"] {
            z.start_file(n, zip::write::SimpleFileOptions::default()).unwrap();
        }
        z.finish().unwrap();
        import_at(&root, "2", &out).unwrap();
        assert!(!root.join("2/app").exists() && !root.join("2/mods/app").exists());
    }
}
