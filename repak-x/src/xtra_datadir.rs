//! repakxtra: moves its data out of %APPDATA%\Repak-X, which official Repak X empties when it cannot read a folder
//! repakxtra-moved.json resumes a cut-off move; names in use wait for a later start; files written after the move began are not brought over

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const MARKER: &str = "repakxtra-moved.json";
/// Repak X's own, never moved (lowercase; mods.db*, logs and character data backups are matched in `kept`).
const KEEP: [&str; 5] = ["state.json", "last_seen_version.txt", "pending_custom_tags.json", "temp", "character_data_starsong_pin.txt"];
/// Copied, and the old one stays: read by Repak X too, or the settings of an older copy an update that fails goes back to.
const COPY: [&str; 8] = ["repakxtra-state.json", "webview-storage.json", "hero", "hero_cache.json", "usmap", "character_data.json", "vfx_settings.json", "character_data_last_check.txt"];
/// Of those, the settings an older copy goes on changing when an update went back to it.
const SETTINGS: [&str; 2] = ["repakxtra-state.json", "webview-storage.json"];
/// Without these the app starts without its settings, loadouts, install sources, or Recently deleted: asked about.
const NEEDED: [&str; 4] = ["repakxtra-state.json", "webview-storage.json", "installed_sources.json", "trash"];
/// Programs, not data: moved whole or not at all, so a half-moved kit never counts as installed.
const WHOLE: [&str; 1] = ["preview-kit"];
/// The install history (xtra_dupes.rs), a map the two folders' lists merge into.
const SOURCES: &str = "installed_sources.json";
pub(crate) const ERROR_NOT_SAME_DEVICE: i32 = 17;
const FILE_CLOCK_MARGIN: std::time::Duration = std::time::Duration::from_secs(2);

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Marker {
    /// Unix milliseconds when the move started: files written to the old folder after it are an older build's.
    started: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    started_at: Option<SystemTime>,
    pending: Vec<String>,
    // Only files already dated ahead of the clock need an exception on this run or a retry.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    ahead: std::collections::BTreeMap<PathBuf, (SystemTime, u64)>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    links: std::collections::BTreeMap<PathBuf, (PathBuf, LinkTime)>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    unresolved: std::collections::BTreeMap<PathBuf, (PathBuf, LinkTime)>,
    // A shared tree can span filesystems whose clocks round writes to different ticks.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    shared: std::collections::BTreeMap<PathBuf, Option<[u8; 32]>>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    incomplete: std::collections::BTreeSet<PathBuf>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    locked: std::collections::BTreeMap<PathBuf, (LinkTime, u64)>,
    /// The settings files as they came over, by hash.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    settings: std::collections::BTreeMap<String, [u8; 32]>,
    /// The ones a retry is replacing: named before the file is, so a marker that could not be written after it still knows it.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    taking: std::collections::BTreeMap<String, [u8; 32]>,
}

fn digest(mut input: impl io::Read) -> io::Result<[u8; 32]> {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    io::copy(&mut input, &mut hash)?;
    Ok(hash.finalize().into())
}

fn shared_file_allowed(path: &Path, since: Option<&Marker>) -> bool {
    let Some(m) = since else { return true };
    if path.ancestors().any(|p| m.incomplete.contains(p)) { return false; }
    match m.shared.get(path) {
        Some(hash) => hash.is_some(),
        None => !path.ancestors().skip(1).any(|p| m.shared.contains_key(p)),
    }
}

fn shared_matches(path: &Path, since: Option<&Marker>, read: impl FnOnce() -> io::Result<[u8; 32]>) -> io::Result<bool> {
    let Some(Some(expected)) = since.and_then(|m| m.shared.get(path)) else { return Ok(true) };
    Ok(read()? == *expected)
}

// Existing markers use SystemTime, which serde cannot write for dates before 1970.
#[derive(PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
enum LinkTime {
    Normal(SystemTime),
    Earlier { before_epoch: std::time::Duration },
}

impl From<SystemTime> for LinkTime {
    fn from(time: SystemTime) -> Self {
        match time.duration_since(UNIX_EPOCH) {
            Ok(_) => Self::Normal(time),
            Err(e) => Self::Earlier { before_epoch: e.duration() },
        }
    }
}

fn link_stamp(path: &Path, meta: &fs::Metadata) -> io::Result<(PathBuf, LinkTime)> {
    Ok((fs::read_link(path)?, meta.modified()?.into()))
}

fn remember_ahead(path: &Path, now: SystemTime, m: &mut Marker, shared: bool, parents: &mut Vec<PathBuf>) {
    if path.to_str().is_none() { return; }
    let Ok(mut meta) = fs::symlink_metadata(path) else {
        if shared { m.incomplete.insert(path.to_owned()); }
        return;
    };
    if meta.file_type().is_symlink() {
        if !shared { return; }
        if let Some(expected) = m.unresolved.get(path) {
            match link_stamp(path, &meta) {
                Ok(current) if current != *expected => return,
                Err(_) => { m.incomplete.insert(path.to_owned()); return; }
                Ok(_) => {}
            }
        } else if m.started_at.is_some() && !m.links.contains_key(path) && (!parents.is_empty() || late(path, &meta, Some(m))) {
            return;
        }
        let real = match path.canonicalize() {
            Ok(real) if real.to_str().is_some() => real,
            Ok(_) => return,
            Err(e) if missing_target(e.kind()) && !parents.is_empty() && !m.links.contains_key(path) => return,
            Err(_) => {
                if m.started_at.is_none() {
                    if let Ok((raw, time)) = link_stamp(path, &meta) {
                        if raw.to_str().is_some() { m.unresolved.insert(path.to_owned(), (raw, time)); }
                    }
                }
                m.incomplete.insert(path.to_owned());
                return;
            }
        };
        let Ok(time) = meta.modified() else { m.incomplete.insert(path.to_owned()); return; };
        m.links.entry(path.to_owned()).or_insert((real.clone(), time.into()));
        m.unresolved.remove(path);
        let Ok(target) = fs::metadata(&real) else { m.incomplete.insert(path.to_owned()); return; };
        meta = target;
    }
    if shared && meta.is_file() && !m.shared.contains_key(path) {
        if let Some(at) = m.started_at {
            // Without a starting digest, a FAT timestamp within two seconds can belong to a later save.
            let eligible = stamp(&meta).is_some_and(|(time, size)| {
                at.duration_since(time).is_ok_and(|age| age > FILE_CLOCK_MARGIN)
                    && m.locked.get(path).is_none_or(|initial| *initial == (time.into(), size))
            });
            if !eligible {
                m.shared.insert(path.to_owned(), None);
                return;
            }
        }
        match fs::File::open(path).and_then(digest) {
            Ok(hash) => { m.shared.insert(path.to_owned(), Some(hash)); }
            Err(_) => {
                if let Some((time, size)) = stamp(&meta) {
                    m.locked.entry(path.to_owned()).or_insert((time.into(), size));
                } else {
                    m.shared.insert(path.to_owned(), None);
                }
                m.incomplete.insert(path.to_owned());
            }
        }
    }
    if let Some(stamp) = stamp(&meta).filter(|(time, _)| m.started_at.is_none() && *time > now) {
        m.ahead.insert(path.to_owned(), stamp);
    }
    if meta.is_dir() {
        if shared {
            match enter_folder(path, parents) {
                Ok(true) => {}
                Ok(false) => return,
                Err(_) => { m.incomplete.insert(path.to_owned()); return; }
            }
        }
        let entries = fs::read_dir(path).and_then(|list| list.collect::<io::Result<Vec<_>>>());
        if let Ok(entries) = entries {
            for entry in entries {
                remember_ahead(&entry.path(), now, m, shared, parents);
            }
            if shared { m.shared.insert(path.to_owned(), None); }
        } else if shared {
            m.incomplete.insert(path.to_owned());
        }
        if shared { parents.pop(); }
    }
}

// Each shared file closes at its last verified read. The later clock tick governs ordinary moves.
fn finish_scan(m: &mut Marker, began: SystemTime, clock: impl FnOnce() -> io::Result<SystemTime>) -> io::Result<SystemTime> {
    for (path, hash) in &mut m.shared {
        let Some(verified) = hash else { continue };
        let modified = fs::metadata(path).and_then(|meta| meta.modified());
        if modified.is_ok_and(|time| began.duration_since(time).is_ok_and(|age| age > FILE_CLOCK_MARGIN)) { continue; }
        match fs::File::open(path).and_then(digest) {
            Ok(current) => *verified = current,
            Err(_) => { m.incomplete.insert(path.clone()); }
        }
    }
    clock()
}

fn enter_folder(path: &Path, parents: &mut Vec<PathBuf>) -> io::Result<bool> {
    let real = path.canonicalize()?;
    if parents.contains(&real) { return Ok(false); }
    parents.push(real);
    Ok(true)
}

// Start on a new filesystem clock tick so even an immediate save is distinguishable from prior files.
#[cfg(windows)]
fn transfer_start(_old: &Path, _new: &Path) -> io::Result<SystemTime> {
    use windows_sys::Win32::{Foundation::FILETIME, System::SystemInformation::GetSystemTimeAsFileTime};
    let tick = || {
        let mut t = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        // SAFETY: Windows fills one FILETIME in the provided storage.
        unsafe { GetSystemTimeAsFileTime(&mut t) };
        (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
    };
    let initial = tick();
    let wait = std::time::Instant::now();
    loop {
        let now = tick();
        if now > initial {
            let units = now.saturating_sub(116_444_736_000_000_000);
            return Ok(UNIX_EPOCH + std::time::Duration::from_nanos(units.saturating_mul(100)));
        }
        if wait.elapsed().as_secs() >= 1 { return Err(io::Error::other("The file clock did not advance")); }
        std::thread::yield_now();
    }
}

#[cfg(not(windows))]
fn transfer_start(old: &Path, new: &Path) -> io::Result<SystemTime> {
    use std::os::unix::fs::MetadataExt;
    let device = fs::metadata(old)?.dev();
    let dirs = [Some(new), Some(old), old.parent()];
    let Some(mut probe) = dirs.into_iter().flatten().filter(|p| fs::metadata(p).is_ok_and(|m| m.dev() == device))
        .find_map(|p| tempfile::tempfile_in(p).ok()) else {
        // Shared files are still checked by content on a read-only volume.
        return Ok(SystemTime::now());
    };
    next_tick(|| {
        io::Write::write_all(&mut probe, &[0])?;
        probe.metadata()?.modified()
    })
}

#[cfg(any(not(windows), test))]
fn next_tick(mut read: impl FnMut() -> io::Result<SystemTime>) -> io::Result<SystemTime> {
    let initial = read()?;
    let wait = std::time::Instant::now();
    loop {
        std::thread::yield_now();
        let now = read()?;
        if now > initial { return Ok(now); }
        if wait.elapsed().as_secs() >= 3 { return Err(io::Error::other("The file clock did not advance")); }
    }
}

fn base() -> PathBuf {
    // Windows known folders can ignore an APPDATA override in a windowless test.
    #[cfg(test)]
    if let Some(root) = std::env::var_os("REPAKXTRA_BOX").filter(|p| !p.is_empty()) {
        return PathBuf::from(root).join("Roaming");
    }
    dirs::config_dir().unwrap_or_else(|| PathBuf::from("."))
}

/// %APPDATA%\repakxtra: every repakxtra data path goes through this (crate::app_dir).
pub fn dir() -> PathBuf {
    base().join("repakxtra")
}

/// %APPDATA%\Repak-X, the folder shared with Repak X before.
pub fn old_dir() -> PathBuf {
    base().join("Repak-X")
}

/// Whether `name` still has to move out of the old folder.
pub(crate) fn pending(name: &str) -> bool {
    fs::read_to_string(dir().join(MARKER)).ok().and_then(|t| serde_json::from_str::<Marker>(&t).ok()).is_some_and(|m| m.pending.iter().any(|n| n.eq_ignore_ascii_case(name)))
}

fn kept(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    KEEP.contains(&n.as_str()) || n.starts_with("mods.db") || n.ends_with(".log") || n.ends_with(".log.old") || n.starts_with("character_data_backup")
}

/// main(), before anything reads the data folder: moves what is left to move. Returns a line for the log.
pub fn move_out() -> Option<String> {
    let (old, new) = (old_dir(), dir());
    let app = crate::xtra_edition::APP_NAME;
    let moved = crate::xtra_updater::with_window("Moving your data", &format!("{app} is moving its data to its own folder. This happens once."), "Moving...",
        || move_between(&old, &new));
    let (left, problem) = match moved {
        Ok(None) => return None,
        Ok(Some(left)) => {
            let needed: Vec<&str> = left.iter().map(String::as_str).filter(|n| NEEDED.iter().any(|x| x.eq_ignore_ascii_case(n))).collect();
            let problem = (!needed.is_empty()).then(|| format!("Some of it is in use by another program and could not move yet: {}.\n\n\
                Close Repak X and any other program using {}, then open {app} again.", needed.join(", "), old.display()));
            (left, problem)
        }
        Err(e) => (Vec::new(), Some(format!("It could not move from {}:\n{e}", old.display()))),
    };
    #[cfg(windows)]
    if let Some(problem) = &problem {
        let text = format!("{app} keeps its data in its own folder now, {}. {problem}\n\nStart now without it? It stays in the old \
                            folder for now and comes over at a later start.", new.display());
        if !crate::xtra_identity::ask_continue(&text) {
            std::process::exit(0);
        }
    }
    Some(match (&problem, left.is_empty()) {
        (Some(p), true) => format!("Data folder: {}", p.replace('\n', " ")),
        (_, true) => format!("Data folder: moved to {}", new.display()),
        (_, false) => format!("Data folder: moved to {}, still in use and moving at a later start: {}", new.display(), left.join(", ")),
    })
}

/// Ok(None) when there was nothing to move, else the names still left after this run.
fn move_between(old: &Path, new: &Path) -> io::Result<Option<Vec<String>>> {
    let marker = new.join(MARKER);
    let m = match fs::read_to_string(&marker) {
        // an unreadable marker moves nothing more: whatever is left stays safe in the old folder
        Ok(text) => {
            let mut saved = serde_json::from_str::<Marker>(&text).unwrap_or_default();
            if !saved.incomplete.is_empty() {
                for path in std::mem::take(&mut saved.incomplete) {
                    let Some(root) = saved.pending.iter().map(|name| old.join(name)).find(|root| path.starts_with(root)) else { continue };
                    let offline = path.ancestors().skip(1).take_while(|p| p.starts_with(&root)).any(|p| {
                        (p == root || saved.links.contains_key(p)) && fs::symlink_metadata(p).is_ok_and(|meta| meta.is_symlink()) && fs::metadata(p).is_err()
                    });
                    if offline {
                        saved.incomplete.insert(path);
                    } else if !gone(&path) {
                        let mut parents = path.parent().filter(|p| *p != old).map(Path::to_owned).into_iter().collect();
                        remember_ahead(&path, SystemTime::now(), &mut saved, true, &mut parents);
                    }
                }
                write_atomic(&marker, &serde_json::to_string(&saved)?)?;
            }
            newer_settings(old, new, &mut saved)?;
            saved
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let pending: Vec<String> = match fs::read_dir(old) {
                Ok(list) => list.map(|e| e.map(|e| e.file_name().to_string_lossy().into_owned())).collect::<io::Result<Vec<_>>>()?
                    .into_iter().filter(|n| !kept(n)).collect(),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(), // a new user: nothing to bring
                Err(e) => return Err(e),
            };
            let mut m = Marker::default();
            let now = SystemTime::now();
            for name in &pending {
                let lower = name.to_ascii_lowercase();
                if WHOLE.contains(&lower.as_str()) { continue; }
                remember_ahead(&old.join(name), now, &mut m, lower == SOURCES || COPY.contains(&lower.as_str()), &mut Vec::new());
            }
            fs::create_dir_all(new)?;
            let at = if pending.is_empty() { now } else { finish_scan(&mut m, now, || transfer_start(old, new))? };
            m.started_at = Some(at);
            m.started = at.duration_since(UNIX_EPOCH).ok().and_then(|d| u64::try_from(d.as_millis()).ok()).unwrap_or(0);
            m.pending = pending;
            write_atomic(&marker, &serde_json::to_string(&m)?)?;
            m
        }
        Err(e) => return Err(e),
    };
    move_pending(old, new, m)
}

/// An update that went back left the older copy in use: what it saved since comes over, until this version has saved its own.
fn newer_settings(old: &Path, new: &Path, m: &mut Marker) -> io::Result<()> {
    let save = |m: &Marker| write_atomic(&new.join(MARKER), &serde_json::to_string(m)?);
    for (name, came) in m.settings.clone() {
        let (Ok(theirs), Ok(ours)) = (fs::read(old.join(&name)), fs::read(new.join(&name))) else { continue };
        let (Ok(theirs_now), Ok(ours_now)) = (digest(&theirs[..]), digest(&ours[..])) else { continue };
        if (ours_now != came && m.taking.get(&name) != Some(&ours_now)) || theirs_now == ours_now || serde_json::from_slice::<serde::de::IgnoredAny>(&theirs).is_err() { continue }
        m.settings.insert(name.clone(), ours_now);
        m.taking.insert(name.clone(), theirs_now);
        save(m)?;
        if write_atomic_bytes(&new.join(&name), &theirs).is_err() { continue }
        m.taking.remove(&name);
        m.settings.insert(name, theirs_now);
        save(m)?;
    }
    Ok(())
}

fn move_pending(old: &Path, new: &Path, mut m: Marker) -> io::Result<Option<Vec<String>>> {
    // a list an earlier build set aside, which nothing reads (with one that still has to move, in move_name)
    let sources = new.join(SOURCES);
    if !gone(&beside(&sources)) && !m.pending.iter().any(|n| n.eq_ignore_ascii_case(SOURCES)) {
        merge_sources(&[beside(&sources)], &sources, None);
    }
    if m.pending.is_empty() {
        return Ok(None);
    }
    // the trash first: a swap journal's path into it is rewritten only once its entry is in the new folder
    let mut pending = std::mem::take(&mut m.pending);
    pending.sort_by_key(|n| !n.eq_ignore_ascii_case("trash"));
    pending.retain(|n| m.incomplete.iter().any(|p| p.starts_with(old.join(n))) || !move_name(old, new, n, &m));
    for name in SETTINGS.iter().filter(|n| !pending.iter().any(|p| p.eq_ignore_ascii_case(n))) {
        if m.settings.contains_key(*name) { continue }
        let hash = |dir: &Path| fs::File::open(dir.join(name)).and_then(digest).ok();
        if let Some(h) = hash(new).filter(|h| hash(old) == Some(*h)) { m.settings.insert((*name).to_owned(), h); }
    }
    m.pending = pending;
    if m.pending.is_empty() { m.ahead.clear(); m.links.clear(); m.unresolved.clear(); m.shared.clear(); m.locked.clear(); }
    write_atomic(&new.join(MARKER), &serde_json::to_string(&m)?)?;
    Ok(Some(m.pending))
}

/// True when nothing of `name` is left to move and the paths it stores point at the new folder.
fn move_name(old: &Path, new: &Path, name: &str, marker: &Marker) -> bool {
    let since = Some(marker);
    let (from, to) = (old.join(name), new.join(name));
    let lower = name.to_ascii_lowercase();
    let moved = if gone(&from) {
        true // moved by a run cut off before it saved the marker, or deleted since
    } else if lower == "trash" {
        move_trash(&from, &to, since)
    } else if COPY.contains(&lower.as_str()) {
        copy_over(&from, &to, since).is_ok()
    } else if WHOLE.contains(&lower.as_str()) {
        fs::symlink_metadata(&to).is_ok() || rename_whole(&from, &to) // one set up meanwhile wins, the old one is left
    } else if lower == SOURCES {
        // An older app can replace its list during the import. Only the marker retires this input.
        if gone(&to) && gone(&beside(&to)) { return copy_history(&from, &to, since).is_ok(); }
        match merge_sources(&[beside(&to), from.clone()], &to, since) {
            Some(merged) => merged,
            None => copy_history(&from, &if gone(&to) { to.clone() } else { beside(&to) }, since).is_ok(),
        }
    } else {
        move_over(&from, &to, since, true)
    };
    // also after a part moved: the files that did are rewritten now (a journal that moved must name the new trash)
    let rewritten = rewrite_paths(old, new, &lower);
    moved && rewritten
}

struct History {
    real: PathBuf,
    changed: SystemTime,
    bytes: Vec<u8>,
}

fn read_history(path: &Path, since: Option<&Marker>) -> io::Result<Option<History>> {
    use std::io::Read;
    if !shared_file_allowed(path, since) { return Ok(None); }
    let real = path.canonicalize()?;
    if !still_bound(path, &real, since)? { return Ok(None); }
    let mut file = fs::File::open(&real)?;
    let meta = file.metadata()?;
    if late(path, &meta, since) { return Ok(None); }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    if !shared_matches(path, since, || digest(bytes.as_slice()))? { return Ok(None); }
    Ok(Some(History { real, changed: meta.modified()?, bytes }))
}

fn copy_history(from: &Path, to: &Path, since: Option<&Marker>) -> io::Result<()> {
    if !gone(to) { return Ok(()); }
    let Some(History { real, changed, bytes }) = read_history(from, since)? else { return Ok(()) };
    let mut tmp = tempfile::NamedTempFile::new_in(to.parent().unwrap_or(Path::new(".")))?;
    io::Write::write_all(&mut tmp, &bytes)?;
    tmp.as_file().set_modified(changed)?;
    tmp.as_file().sync_all()?;
    if !still_bound(from, &real, since)? { return Ok(()); }
    tmp.persist_noclobber(to).map_err(|e| e.error)?;
    Ok(())
}

/// Newer histories win. None leaves an unreadable list for the caller to set aside.
fn merge_sources(lists: &[PathBuf], to: &Path, since: Option<&Marker>) -> Option<bool> {
    // one start at a time: two at the same moment would each publish without the other's
    let lock = to.with_extension("json.lock");
    let mut one = fs::OpenOptions::new();
    one.write(true).create(true).truncate(false);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut one, 0);
    let Ok(held) = one.open(&lock) else { return Some(false) };
    let done = merge_sources_alone(lists, to, since, write_atomic);
    drop(held);
    let _ = fs::remove_file(&lock);
    done
}

fn merge_sources_alone(lists: &[PathBuf], to: &Path, since: Option<&Marker>, write: impl FnOnce(&Path, &str) -> io::Result<()>) -> Option<bool> {
    let original = lists.last().filter(|_| since.is_some()).map(PathBuf::as_path);
    let mut bound = None;
    let (mut found, mut bad) = (Vec::new(), Vec::new());
    for p in lists.iter().map(PathBuf::as_path).chain([to]).filter(|p| !gone(p)) {
        let Ok(snapshot) = read_history(p, if original == Some(p) { since } else { None }) else { return Some(false) };
        let Some(History { real, changed, bytes }) = snapshot else { continue };
        if original == Some(p) { bound = Some((p, real)); }
        match serde_json::from_slice::<std::collections::BTreeMap<String, crate::xtra_dupes::Source>>(&bytes) { // as the app reads it
            Ok(list) => found.push((changed, p, list)),
            Err(_) => bad.push(p),
        }
    }
    let left = lists.last().is_some_and(|l| bad.contains(&l.as_path()));
    if !found.iter().any(|f| f.1 != to) {
        return if left || bad.contains(&to) { None } else { Some(true) };
    }
    // the app reads one it cannot parse as empty and writes over it at the next install: kept beside it
    if bad.contains(&to) && fs::rename(to, to.with_extension("json.bad")).is_err() {
        return Some(false);
    }
    found.sort_by_key(|f| f.0);
    let newest = found.last()?.0;
    let merged: std::collections::BTreeMap<String, crate::xtra_dupes::Source> = found.iter().flat_map(|f| f.2.clone()).collect();
    // dated as the newest of them before it takes its place, for another one that merges in later
    let part = to.with_extension("json.merging");
    let published = serde_json::to_string(&merged).map_err(io::Error::other).and_then(|text| write(&part, &text))
        .and_then(|()| fs::File::options().write(true).open(&part)?.set_modified(newest)).and_then(|()| {
            if let Some((p, real)) = bound {
                if !still_bound(p, &real, since)? {
                    fs::remove_file(&part)?;
                    return Err(io::Error::other("Install history link changed during import"));
                }
            }
            fs::rename(&part, to)
        });
    let done = published.is_ok() && found.iter().filter(|f| f.1 != to && Some(f.1) != original).all(|f| fs::remove_file(f.1).is_ok());
    if done && left { None } else { Some(done) }
}

/// Where an old top-level file goes whose place is taken.
fn beside(to: &Path) -> PathBuf {
    to.with_file_name(format!("{}.from-Repak-X", to.file_name().unwrap_or_default().to_string_lossy()))
}

/// Not there at all: any other error (denied, in use) is not "moved".
fn gone(p: &Path) -> bool {
    fs::symlink_metadata(p).is_err_and(|e| missing_target(e.kind()))
}

/// moves only repakxtra's entries: folders with .from records and no meta.json, or older flat name pairs; a partly moved one is ours too
fn move_trash(from: &Path, to: &Path, since: Option<&Marker>) -> bool {
    let Ok(list) = fs::read_dir(from) else { return false };
    if fs::create_dir_all(to).is_err() {
        return false;
    }
    let mut done = true;
    for e in list {
        let Ok(e) = e else {
            done = false;
            continue;
        };
        let (path, name) = (e.path(), e.file_name().to_string_lossy().into_owned());
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(e) => {
                done &= e.kind() == io::ErrorKind::NotFound; // gone: a payload moved with its record
                continue;
            }
        };
        let dest = to.join(&name);
        if meta.is_dir() {
            let Ok(files) = fs::read_dir(&path) else {
                done = false; // unreadable now: never taken for "not ours"
                continue;
            };
            let has_record = files.flatten().any(|f| f.file_name().to_string_lossy().ends_with(".from"));
            let theirs = match fs::symlink_metadata(path.join("meta.json")) {
                Ok(_) => true,
                Err(e) if e.kind() == io::ErrorKind::NotFound => false,
                Err(_) => {
                    done = false; // cannot tell whose it is now
                    continue;
                }
            };
            // a file an older build made after the move started stays; otherwise the whole entry moves, so a deletion is never split
            if !theirs && (has_record || dest.exists()) && !late(&path, &meta, since) {
                done &= move_entry(&path, &dest);
            }
        } else if let Some(payload) = name.strip_suffix(".from") {
            if late(&path, &meta, since) {
                continue; // an older build's deletion: its record is new, its file keeps the mod's old date, both stay
            }
            let file = from.join(payload);
            let file_moved = gone(&file) || move_entry(&file, &to.join(payload));
            // the record follows once the file is in the new folder, also when its old copy could not be deleted yet
            let record_moved = (file_moved || to.join(payload).exists()) && move_entry(&path, &dest);
            done &= file_moved && record_moved;
        } else if to.join(format!("{name}.from")).exists() && gone(&from.join(format!("{name}.from"))) {
            // a file whose record moved before (its own record still here means it is that record's, handled above)
            done &= move_entry(&path, &dest);
        }
    }
    done
}

/// moves a trash entry that is not an older build's: renamed whole, or merged into the part a run before already moved
fn move_entry(from: &Path, to: &Path) -> bool {
    if fs::symlink_metadata(to).is_ok() { move_over(from, to, None, false) } else { rename_whole(from, to) }
}

fn stamp(meta: &fs::Metadata) -> Option<(SystemTime, u64)> {
    if meta.is_dir() { Some((meta.created().ok()?, 0)) } else { Some((meta.modified().ok()?, meta.len())) }
}

/// Written (a file) or made (a folder) after the move started: an older build's, so it stays in the old folder.
fn late(path: &Path, meta: &fs::Metadata, since: Option<&Marker>) -> bool {
    let (Some(m), Some((time, size))) = (since, stamp(meta)) else { return false };
    let newer = match m.started_at {
        Some(start) => time >= start,
        None => time.duration_since(UNIX_EPOCH).is_ok_and(|d| d.as_millis() > u128::from(m.started)),
    };
    newer && m.ahead.get(path) != Some(&(time, size))
}

/// renames whole; across drives it copies to a staging name first so a half-copied entry never shows; false when in use
fn rename_whole(from: &Path, to: &Path) -> bool {
    match fs::rename(from, to) {
        Ok(()) => true,
        Err(e) if e.raw_os_error() == Some(ERROR_NOT_SAME_DEVICE) => {
            let name = to.file_name().unwrap_or_default().to_string_lossy();
            let stage = to.with_file_name(format!("{name}.{}.repakxtra-copying", std::process::id()));
            let _ = remove_any(&stage);
            if copy_over(from, &stage, None).is_err() || fs::rename(&stage, to).is_err() {
                let _ = remove_any(&stage);
                return false;
            }
            remove_copied(from, to) // what was written since the copy stays, and a retry finds `to` and leaves it
        }
        Err(_) => false,
    }
}

/// deletes the parts of from whose copy is in to (same size and time), never a file written since; true when from is gone
fn remove_copied(from: &Path, to: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(from) else { return true };
    if meta.is_dir() && !meta.file_type().is_symlink() {
        for e in fs::read_dir(from).into_iter().flatten().flatten() {
            remove_copied(&e.path(), &to.join(e.file_name()));
        }
        return fs::remove_dir(from).is_ok();
    }
    fs::metadata(to).is_ok_and(|m| m.is_file() && m.len() == meta.len() && m.modified().ok() == meta.modified().ok())
        && fs::remove_file(from).is_ok()
}

/// Compared a block at a time, so a large mod never sits in memory twice.
pub(crate) fn same_content(a: &Path, b: &Path) -> bool {
    use std::io::Read;
    let len = |p: &Path| fs::metadata(p).map(|m| m.len()).ok();
    if len(a).is_none() || len(a) != len(b) {
        return false;
    }
    let (Ok(mut x), Ok(mut y)) = (fs::File::open(a), fs::File::open(b)) else { return false };
    let (mut bx, mut by) = (vec![0u8; 1 << 16], vec![0u8; 1 << 16]);
    loop {
        let n = match x.read(&mut bx) {
            Ok(n) => n,
            Err(_) => return false,
        };
        if n == 0 {
            return y.read(&mut by[..1]).is_ok_and(|m| m == 0); // and `b` ends there too
        }
        if y.read_exact(&mut by[..n]).is_err() || bx[..n] != by[..n] {
            return false;
        }
    }
}

fn remove_any(p: &Path) -> io::Result<()> {
    if fs::symlink_metadata(p)?.is_dir() { fs::remove_dir_all(p) } else { fs::remove_file(p) }
}

/// a folder that cannot move whole (in use, or the target exists) merges file by file, never replacing; links are moved, not walked
/// at the top level the old file is kept as name.from-Repak-X beside the new one; inside a folder the new one wins; true when nothing is left
fn move_over(from: &Path, to: &Path, since: Option<&Marker>, top: bool) -> bool {
    let meta = match fs::symlink_metadata(from) {
        Ok(meta) => meta,
        Err(e) => return e.kind() == io::ErrorKind::NotFound,
    };
    move_seen(from, to, since, top, meta)
}

fn move_seen(from: &Path, to: &Path, since: Option<&Marker>, top: bool, meta: fs::Metadata) -> bool {
    let folder = meta.is_dir() && !meta.file_type().is_symlink();
    if late(from, &meta, since) {
        return true;
    }
    #[cfg(windows)]
    if meta.is_file() && since.is_some() {
        return move_checked(from, to, since, top).is_ok();
    }
    if fs::symlink_metadata(to).is_err() {
        // Walk dated folders so what an older build wrote into one since stays.
        if !(folder && since.is_some()) && rename_whole(from, to) {
            return true;
        }
        if !folder || fs::create_dir_all(to).is_err() {
            return false;
        }
    } else if !folder {
        if !meta.file_type().is_symlink() && same_content(from, to) {
            return fs::remove_file(from).is_ok(); // a copy across drives that could not delete its original
        }
        let beside = beside(to);
        return !top || meta.file_type().is_symlink() || fs::symlink_metadata(&beside).is_ok() || rename_whole(from, &beside);
    } else if !to.is_dir() {
        return true; // a file took the name: it wins
    }
    let Ok(list) = fs::read_dir(from) else { return false };
    let mut done = true;
    for e in list {
        done &= e.is_ok_and(|e| move_over(&e.path(), &to.join(e.file_name()), since, false));
    }
    let _ = fs::remove_dir(from); // fails while anything stayed behind
    done
}

#[cfg(windows)]
pub(crate) fn remove_held(file: &fs::File) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{FILE_DISPOSITION_INFO, FileDispositionInfo, SetFileInformationByHandle};
    let info = FILE_DISPOSITION_INFO { DeleteFile: 1 };
    let bytes = u32::try_from(size_of_val(&info)).map_err(io::Error::other)?;
    // SAFETY: the handle and fixed-size disposition record live through the call.
    let ok = unsafe { SetFileInformationByHandle(file.as_raw_handle(), FileDispositionInfo, std::ptr::from_ref(&info).cast(), bytes) };
    if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// Keep the file we checked until its name changes. An older app may replace the path at any time.
#[cfg(windows)]
fn move_checked(from: &Path, to: &Path, since: Option<&Marker>, top: bool) -> io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{DELETE, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_READ};
    let file = fs::File::options().access_mode(DELETE | FILE_READ_ATTRIBUTES).share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(from)?;
    let meta = file.metadata()?;
    if !meta.is_file() || late(from, &meta, since) { return Ok(()); }
    let remove = || remove_held(&file);
    let mut dest = to.to_owned();
    if fs::symlink_metadata(to).is_ok() {
        if same_content(from, to) { return remove(); }
        dest = beside(to);
        if !top || fs::symlink_metadata(&dest).is_ok() { return Ok(()); }
    }
    let Err(error) = rename_held(&file, &dest) else { return Ok(()) };
    if error.raw_os_error() != Some(ERROR_NOT_SAME_DEVICE) { return Err(error); }
    copy_over(from, &dest, since)?;
    if same_content(from, &dest) { remove() } else { Err(error) }
}

/// Rename the exact open file without replacing anything that claimed the destination.
#[cfg(windows)]
pub(crate) fn rename_held(file: &fs::File, dest: &Path) -> io::Result<()> {
    #[cfg(test)]
    crate::xtra_bundle::RACE.with(|r| if let Some(f) = &*r.borrow() { f(dest) });
    use std::os::windows::{ffi::OsStrExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{FILE_RENAME_INFO, FileRenameInfo, SetFileInformationByHandle};
    let parent = dest.parent().ok_or_else(|| io::Error::other("Missing destination folder"))?;
    let folder = parent.canonicalize().or_else(|e| if parent.is_absolute() { Ok(parent.to_owned()) } else { Err(e) })?;
    let target = folder.join(dest.file_name().ok_or_else(|| io::Error::other("Missing destination name"))?);
    let name: Vec<u16> = target.as_os_str().encode_wide().collect();
    let bytes = size_of_val(name.as_slice());
    let total = u32::try_from(size_of::<FILE_RENAME_INFO>() + bytes).map_err(io::Error::other)?;
    let mut buf = vec![0usize; (total as usize).div_ceil(size_of::<usize>())];
    let info = buf.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // SAFETY: pointer-aligned storage covers the header and UTF-16 tail. Zeroed flags forbid replacement.
    let ok = unsafe {
        (*info).FileNameLength = u32::try_from(bytes).map_err(io::Error::other)?;
        std::ptr::copy_nonoverlapping(name.as_ptr(), std::ptr::addr_of_mut!((*info).FileName).cast::<u16>(), name.len());
        SetFileInformationByHandle(file.as_raw_handle(), FileRenameInfo, info.cast(), total)
    };
    if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// copies under a temporary name and checks the size, so a cut-off copy never leaves a short file that a retry would skip; files the target already has are skipped
fn copy_over(from: &Path, to: &Path, since: Option<&Marker>) -> io::Result<()> {
    copy_bound(from, from, to, since, &mut Vec::new())
}

fn same_link(path: &Path, since: Option<&Marker>) -> io::Result<bool> {
    let Some(m) = since else { return Ok(true) };
    if m.unresolved.contains_key(path) { return Ok(false); }
    let link = fs::symlink_metadata(path)?;
    if let Some((_, time)) = m.links.get(path) {
        return Ok(link.file_type().is_symlink() && LinkTime::from(link.modified()?) == *time);
    }
    if !link.is_symlink() { return Ok(true); }
    // A moved link can retain an old timestamp. A scanned parent must have recorded its child links.
    Ok(!path.parent().is_some_and(|parent| m.shared.contains_key(parent)) && !late(path, &link, since))
}

fn still_bound(path: &Path, real: &Path, since: Option<&Marker>) -> io::Result<bool> {
    let Some(m) = since else { return Ok(true) };
    if m.links.get(path).is_some_and(|(target, _)| target != real) { return Ok(false); }
    Ok(same_link(path, since)? && path.canonicalize()? == real)
}

// Both names of a child can resolve to the same wrong file when a parent becomes a junction.
fn parents_bound(from: &Path, parents: &[PathBuf], since: Option<&Marker>) -> io::Result<bool> {
    for (path, real) in from.ancestors().skip(1).zip(parents.iter().rev()) {
        if !still_bound(path, real, since)? { return Ok(false); }
    }
    Ok(true)
}

fn missing_target(kind: io::ErrorKind) -> bool {
    matches!(kind, io::ErrorKind::NotFound | io::ErrorKind::NotADirectory)
}

fn copy_bound(from: &Path, source: &Path, to: &Path, since: Option<&Marker>, parents: &mut Vec<PathBuf>) -> io::Result<()> {
    if since.is_some() && from.to_str().is_none() { return Ok(()); }
    if !parents_bound(from, parents, since)? || !same_link(from, since)? { return Ok(()); }
    let real = match source.canonicalize() {
        Err(e) if since.is_some() && !parents.is_empty() && missing_target(e.kind()) && fs::symlink_metadata(source)?.is_symlink() => return Ok(()),
        result => result?,
    };
    if !still_bound(from, &real, since)? { return Ok(()); }
    let meta = fs::metadata(&real)?;
    if late(from, &meta, since) { return Ok(()); }
    if meta.is_dir() {
        if parents.contains(&real) { return Ok(()); }
        parents.push(real.clone());
        fs::create_dir_all(to)?;
        for e in fs::read_dir(real)? {
            let e = e?;
            copy_bound(&from.join(e.file_name()), &e.path(), &to.join(e.file_name()), since, parents)?;
        }
        parents.pop();
        return Ok(());
    }
    if to.exists() || !shared_file_allowed(from, since) {
        return Ok(());
    }
    let part = to.with_file_name(format!("{}.repakxtra-copying", to.file_name().unwrap_or_default().to_string_lossy()));
    let copied = fs::copy(&real, &part).and_then(|n| {
        let after = fs::metadata(&real)?;
        if late(from, &after, since) || !still_bound(from, &real, since)? || !parents_bound(from, parents, since)?
            || !shared_matches(from, since, || digest(fs::File::open(&part)?))? {
            return fs::remove_file(&part);
        }
        if n == after.len() { fs::rename(&part, to) } else { Err(io::Error::other("copy came out short")) }
    });
    if copied.is_err() {
        let _ = fs::remove_file(&part);
    }
    copied
}

/// points the absolute paths a moved name stores at the new folder; false keeps the name listed for the next start
fn rewrite_paths(old: &Path, new: &Path, name: &str) -> bool {
    let files: Vec<PathBuf> = match name {
        "vfx_settings.json" => vec![new.join(name)],
        "previews" => ["", "three", "blender"].map(|d| new.join("previews").join(d).join("index.json")).to_vec(),
        "swap-journal" => match fs::read_dir(new.join(name)) {
            Ok(list) => match list.map(|e| e.map(|e| e.path())).collect::<io::Result<Vec<_>>>() {
                Ok(files) => files.into_iter().filter(|p| !p.is_dir()).collect(), // not the plans set aside
                Err(_) => return false,
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => return true,
            Err(_) => return false,
        },
        _ => return true,
    };
    let mut done = true;
    for f in &files {
        let text = match fs::read_to_string(f) {
            Ok(text) => text,
            Err(e) => {
                done &= e.kind() == io::ErrorKind::NotFound;
                continue;
            }
        };
        // a swap journal names its trash entry, which recover() restores from; it points at the new folder once the entry is there
        let entry = serde_json::from_str::<serde_json::Value>(&text).ok().and_then(|v| v.get("trash")?.as_str().map(str::to_string));
        if name == "swap-journal" && entry.is_some_and(|t| !gone(Path::new(&t)) && moved_to(&t, old, new).is_some_and(|n| !n.exists())) {
            done = false;
            continue;
        }
        let fixed = rewrite(&text, old, new);
        done &= fixed == text || write_atomic(f, &fixed).is_ok();
    }
    done
}

/// Where a path under the old folder is in the new one (None for a path outside it).
fn moved_to(path: &str, old: &Path, new: &Path) -> Option<PathBuf> {
    let o = old.to_string_lossy();
    let rest = path.get(o.len()..).filter(|_| path.len() > o.len() && path[..o.len()].eq_ignore_ascii_case(&o))?;
    rest.strip_prefix(&['\\', '/'][..]).map(|r| new.join(r))
}

/// the old folder as JSON stores it (backslashes doubled) or with forward slashes, any case, and only before a separator
fn rewrite(text: &str, old: &Path, new: &Path) -> String {
    let (o, n) = (old.to_string_lossy(), new.to_string_lossy());
    let escaped = |s: &str| s.replace('\\', r"\\");
    let slashed = |s: &str| s.replace('\\', "/");
    let text = replace_ci(text, &format!(r"{}\\", escaped(&o)), &format!(r"{}\\", escaped(&n)));
    replace_ci(&text, &format!("{}/", slashed(&o)), &format!("{}/", slashed(&n)))
}

/// `str::replace` ignoring ASCII case (paths on Windows). ASCII lowering keeps every byte offset.
fn replace_ci(text: &str, pat: &str, rep: &str) -> String {
    let (lower, pat_lower) = (text.to_ascii_lowercase(), pat.to_ascii_lowercase());
    let (mut out, mut last) = (String::with_capacity(text.len()), 0);
    for (i, _) in lower.match_indices(&pat_lower) {
        out.push_str(&text[last..i]);
        out.push_str(rep);
        last = i + pat.len();
    }
    out.push_str(&text[last..]);
    out
}

/// A file of the app's own folder that keeps answers between starts. None in a test, which never writes there, but for a timed run that has a folder of its own.
pub(crate) fn saved(name: &str) -> Option<std::path::PathBuf> {
    (!cfg!(test) || std::env::var_os("RX_OWN_FOLDER").is_some()).then(|| crate::app_dir().join(name))
}

/// Written to a temporary file beside `path`, then renamed over it: a reader sees the old text or the new, never half.
pub(crate) fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    write_atomic_bytes(path, text.as_bytes())
}

pub(crate) fn write_atomic_bytes(path: &Path, bytes: &[u8]) -> io::Result<()> {
    replace_with(path, |f| io::Write::write_all(f, bytes).and_then(|()| f.sync_all()))
}

/// Without the wait for the disk: for what is read again when a power cut leaves it damaged.
pub(crate) fn write_unsynced(path: &Path, text: &str) -> io::Result<()> {
    replace_with(path, |f| io::Write::write_all(f, text.as_bytes()))
}

pub(crate) fn replace_with(path: &Path, fill: impl FnOnce(&mut fs::File) -> io::Result<()>) -> io::Result<()> {
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    // a unique name per call: two writers at the same moment never share one temporary file, and a drop removes it
    let mut tmp = tempfile::Builder::new().prefix(&format!("{name}.")).suffix(".tmp").tempfile_in(dir)?;
    fill(tmp.as_file_mut())?;
    // std's rename replaces a file a reader holds with delete sharing, tempfile's persist does not
    fs::rename(tmp.into_temp_path(), path)
}

/// What another program kept a file from becoming: the bytes it still holds, and what it was to hold (None: it was to go).
type Meant = (Vec<u8>, Option<Vec<u8>>);
static MEANT: std::sync::Mutex<std::collections::BTreeMap<PathBuf, Meant>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

fn meant() -> std::sync::MutexGuard<'static, std::collections::BTreeMap<PathBuf, Meant>> {
    MEANT.lock().unwrap_or_else(|e| e.into_inner())
}

/// Takes records out of a store: it is to hold `text`, None removes it. While another program keeps it as it is, `read_store` answers as if it had changed.
pub(crate) fn drop_from_store(path: &Path, text: Option<&str>) -> io::Result<()> {
    let done = match text {
        Some(text) => write_atomic(path, text),
        None => fs::remove_file(path),
    };
    match (&done, fs::read(path)) {
        (Err(e), Ok(holds)) if e.kind() != io::ErrorKind::NotFound => meant().insert(path.into(), (holds, text.map(|t| t.as_bytes().to_vec()))),
        _ => meant().remove(path),
    };
    done
}

/// What a store holds, without the records `drop_from_store` could not take out of it.
pub(crate) fn read_store(path: &Path) -> io::Result<Vec<u8>> {
    let bytes = fs::read(path)?;
    match meant().get(path) {
        Some((held, to)) if *held == bytes => to.clone().ok_or_else(|| io::ErrorKind::NotFound.into()),
        _ => Ok(bytes),
    }
}

/// What the file holds counts again: just saved, or found to say what was to be saved.
pub(crate) fn store_stands(path: &Path) {
    meant().remove(path);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[cfg(windows)]
    #[test]
    fn a_store_another_program_holds_is_read_without_what_was_dropped_from_it() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("store.json");
        let says = || read_store(&store).ok().map(|b| String::from_utf8(b).unwrap());
        put(&store, "all");
        // it can be read, and neither replaced nor removed
        let held = fs::File::options().read(true).share_mode(1).open(&store).unwrap();
        assert!(drop_from_store(&store, Some("some")).is_err());
        assert_eq!((says().as_deref(), read(&store).as_str()), (Some("some"), "all"));
        assert!(drop_from_store(&store, None).is_err());
        assert_eq!(says(), None);
        drop(held);
        assert_eq!(says(), None, "let go of, it still says what was dropped");
        put(&store, "new");
        assert_eq!(says().as_deref(), Some("new"), "written since");
        put(&store, "all");
        store_stands(&store);
        assert_eq!(says().as_deref(), Some("all"));
        drop_from_store(&store, None).unwrap();
        assert!(!store.exists());
    }

    fn put(p: &Path, text: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    fn read(p: &Path) -> String {
        fs::read_to_string(p).unwrap()
    }

    fn dirs() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let (old, new) = (t.path().join("Repak-X"), t.path().join("repakxtra"));
        (t, old, new)
    }

    /// A marker as a run that stopped midway leaves it, started now: every old file made before this call predates it.
    fn marker(new: &Path, pending: &[&str]) {
        std::thread::sleep(Duration::from_millis(100)); // file times trail the clock by up to a timer tick (15.6 ms)
        let started = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64;
        put(&new.join(MARKER), &serde_json::to_string(&Marker { started, pending: pending.iter().map(|s| s.to_string()).collect(), ..Marker::default() }).unwrap());
        std::thread::sleep(Duration::from_millis(100));
    }

    fn pending(new: &Path) -> Vec<String> {
        serde_json::from_str::<Marker>(&read(&new.join(MARKER))).unwrap().pending
    }

    #[test]
    fn the_first_start_moves_keeps_copies_and_splits_the_trash() {
        let (_t, old, new) = dirs();
        for keep in ["state.json", "last_seen_version.txt", "mods.db", "mods.db-wal", "pending_custom_tags.json", "repak_vfx.log", "repak_vfx.log.old", "character_data_backup_1.json", "character_data_backup.json"] {
            put(&old.join(keep), "upstream");
        }
        put(&old.join("repakxtra-state.json"), "settings");
        put(&old.join("installed_sources.json"), "sources");
        put(&old.join(r"previews\a.png"), "png");
        put(&old.join(r"preview-kit\python\python.exe"), "exe");
        put(&old.join(r"Usmap\m.usmap"), "map");
        put(&old.join(r"hero\1011.png"), "face");
        let old_json = old.to_string_lossy().replace('\\', r"\\");
        put(&old.join("vfx_settings.json"), &format!(r#"{{"usmapPath": "{old_json}\\usmap\\m.usmap"}}"#));
        put(&old.join(r"previews\index.json"), &format!(r#"{{"err": "{old_json}\\previews\\work"}}"#));
        put(&old.join(r"trash\ours\a.pak"), "mod");
        put(&old.join(r"trash\ours\a.pak.from"), r"C:\mods\a.pak");
        put(&old.join(r"trash\theirs\meta.json"), "{}");
        put(&old.join(r"trash\theirs\b.pak"), "mod");
        put(&old.join(r"trash\odd\c.pak"), "mod");
        put(&old.join(r"trash\flat.pak"), "mod");
        put(&old.join(r"trash\flat.pak.from"), r"C:\mods\flat.pak");
        put(&old.join(r"trash\loose.pak"), "no record");

        assert_eq!(move_between(&old, &new).unwrap(), Some(vec![]));
        assert_eq!(read(&new.join("repakxtra-state.json")), "settings");
        assert_eq!(read(&old.join("repakxtra-state.json")), "settings", "an update that goes back opens the older copy with them");
        assert!(!old.join("previews").exists());
        assert_eq!(read(&new.join(r"previews\a.png")), "png");
        assert!(new.join(r"preview-kit\python\python.exe").exists());
        for keep in ["state.json", "mods.db-wal", "pending_custom_tags.json", "repak_vfx.log", "character_data_backup_1.json", "character_data_backup.json"] {
            assert!(old.join(keep).exists() && !new.join(keep).exists(), "{keep}");
        }
        assert!(old.join(r"Usmap\m.usmap").exists() && read(&new.join(r"Usmap\m.usmap")) == "map");
        assert!(old.join(r"hero\1011.png").exists() && new.join(r"hero\1011.png").exists());
        let new_json = new.to_string_lossy().replace('\\', r"\\");
        assert!(read(&new.join("vfx_settings.json")).contains(&format!(r"{new_json}\\usmap")));
        assert!(read(&old.join("vfx_settings.json")).contains(&format!(r"{old_json}\\usmap")));
        assert!(read(&new.join(r"previews\index.json")).contains(&format!(r"{new_json}\\previews")));
        assert!(new.join(r"trash\ours\a.pak.from").exists() && new.join(r"trash\flat.pak").exists() && new.join(r"trash\flat.pak.from").exists());
        assert!(old.join(r"trash\theirs\b.pak").exists() && old.join(r"trash\odd\c.pak").exists() && old.join(r"trash\loose.pak").exists());
        assert!(!new.join(r"trash\theirs").exists() && !old.join(r"trash\ours").exists() && !new.join(r"trash\loose.pak").exists());

        // the second start does nothing, and what an old build writes to the old folder afterwards stays there
        put(&new.join("repakxtra-state.json"), "changed since");
        put(&old.join("repakxtra-state.json"), "{}");
        assert_eq!(move_between(&old, &new).unwrap(), None);
        assert_eq!(read(&new.join("repakxtra-state.json")), "changed since");
    }

    #[test]
    fn a_retry_brings_what_the_older_copy_saved_after_a_failed_update() {
        let (_t, old, new) = dirs();
        let (theirs, ours) = (old.join("repakxtra-state.json"), new.join("repakxtra-state.json"));
        put(&theirs, r#"{"theme":"first"}"#);
        put(&old.join("webview-storage.json"), r#"{"a":1}"#);
        move_between(&old, &new).unwrap();
        // the update went back, and the older copy saved twice, with a retry after each
        for saved in [r#"{"theme":"second"}"#, r#"{"theme":"third"}"#] {
            put(&theirs, saved);
            move_between(&old, &new).unwrap();
            assert_eq!(read(&ours), saved);
        }
        put(&theirs, r#"{"theme":"#); // cut short while it saved
        move_between(&old, &new).unwrap();
        assert_eq!(read(&ours), r#"{"theme":"third"}"#);
        #[cfg(windows)]
        {
            // another program keeps the marker from being replaced: the settings wait for the next start
            use std::os::windows::fs::OpenOptionsExt;
            let held = fs::OpenOptions::new().read(true).share_mode(1).open(new.join(MARKER)).unwrap();
            put(&theirs, r#"{"theme":"fourth"}"#);
            move_between(&old, &new).unwrap_err();
            drop(held);
        }
        // the marker from before the file was replaced still knows it
        let hash = |text: &str| digest(text.as_bytes()).unwrap();
        let mut m: Marker = serde_json::from_str(&read(&new.join(MARKER))).unwrap();
        m.settings.insert("repakxtra-state.json".into(), hash(r#"{"theme":"third"}"#));
        m.taking.insert("repakxtra-state.json".into(), hash(r#"{"theme":"fourth"}"#));
        put(&new.join(MARKER), &serde_json::to_string(&m).unwrap());
        put(&ours, r#"{"theme":"fourth"}"#);
        put(&theirs, r#"{"theme":"fifth"}"#);
        move_between(&old, &new).unwrap();
        assert_eq!(read(&ours), r#"{"theme":"fifth"}"#);
        // this version's own settings win from its first save on
        put(&ours, r#"{"theme":"mine"}"#);
        put(&theirs, r#"{"theme":"opened months later"}"#);
        move_between(&old, &new).unwrap();
        assert_eq!(read(&ours), r#"{"theme":"mine"}"#);
        assert_eq!(read(&new.join("webview-storage.json")), r#"{"a":1}"#);
    }

    #[test]
    fn a_new_user_gets_an_empty_folder_and_nothing_to_move() {
        let (_t, old, new) = dirs();
        assert_eq!(move_between(&old, &new).unwrap(), None);
        assert!(pending(&new).is_empty());
    }

    #[test]
    fn a_cut_off_move_resumes_and_merges_without_replacing() {
        let (_t, old, new) = dirs();
        put(&old.join(r"previews\a.png"), "old a");
        put(&old.join(r"previews\b.png"), "old b");
        put(&old.join("labels.json"), "labels");
        put(&old.join("installed_sources.json"), "every source");
        put(&new.join("labels.json"), "labels");
        // a run listed the names, then stopped (one had moved), and a session after it made its own files
        marker(&new, &["moved-before.json", "previews", "labels.json", "installed_sources.json"]);
        put(&new.join("moved-before.json"), "x");
        put(&new.join(r"previews\a.png"), "new a");
        put(&new.join("installed_sources.json"), "one source");
        assert_eq!(move_between(&old, &new).unwrap(), Some(vec![]));
        assert_eq!(read(&new.join(r"previews\a.png")), "new a");
        assert_eq!(read(&new.join(r"previews\b.png")), "old b");
        assert_eq!(read(&new.join("labels.json")), "labels");
        // a top-level file never vanishes: the session's stays in use, the old one is kept beside it
        assert_eq!(read(&new.join("installed_sources.json")), "one source");
        assert_eq!(read(&new.join("installed_sources.json.from-Repak-X")), "every source");
        // the same file already in place (a copy that could not delete its original) is not kept twice
        assert!(!old.join("labels.json").exists() && !new.join("labels.json.from-Repak-X").exists());
    }

    #[test]
    fn what_an_old_build_writes_after_the_move_started_stays_behind() {
        let (_t, old, new) = dirs();
        put(&old.join(r"previews\before.png"), "before");
        put(&old.join(r"trash\held\a.pak"), "mod");
        put(&old.join(r"trash\held\a.pak.from"), r"C:\mods\a.pak");
        put(&old.join(r"sounds\mine.wav"), "mine");
        // an earlier pair of this name moved already, then an older build trashes the same mod again after the start
        put(&new.join(r"trash\flat_late.pak"), "the mod, with its old date");
        put(&new.join(r"trash\flat_late.pak.from"), r"C:\mods\flat_late.pak");
        put(&old.join(r"trash\flat_late.pak"), "the mod, with its old date");
        marker(&new, &["previews", "trash", "sounds"]);
        put(&old.join(r"sounds\theirs.wav"), "an old build's sound");
        put(&old.join(r"previews\after.png"), "an old build's render");
        put(&old.join(r"previews\after.3d\model.glb"), "an old build's folder");
        put(&old.join(r"trash\later\b.pak"), "an old build's deletion");
        put(&old.join(r"trash\later\b.pak.from"), r"C:\mods\b.pak");
        put(&old.join(r"trash\flat_late.pak.from"), r"C:\mods\flat_late.pak");
        put(&new.join(r"previews\x.png"), "made since");
        assert_eq!(move_between(&old, &new).unwrap(), Some(vec![]));
        assert!(new.join(r"previews\before.png").exists() && new.join(r"trash\held\a.pak").exists());
        assert!(!new.join(r"previews\after.png").exists() && old.join(r"previews\after.png").exists());
        assert!(!new.join(r"previews\after.3d").exists() && old.join(r"previews\after.3d\model.glb").exists());
        assert!(!new.join(r"trash\later").exists() && old.join(r"trash\later\b.pak").exists());
        assert!(old.join(r"trash\flat_late.pak.from").exists() && old.join(r"trash\flat_late.pak").exists(), "the late pair stays together");
        // a folder the cut-off run never reached is walked on the retry, not renamed whole
        assert!(new.join(r"sounds\mine.wav").exists() && !new.join(r"sounds\theirs.wav").exists() && old.join(r"sounds\theirs.wav").exists());
    }

    #[test]
    fn a_trash_entry_split_by_an_earlier_run_still_moves() {
        let (_t, old, new) = dirs();
        // the earlier run moved the records but not the files (in use): a folder entry and a flat pair
        put(&old.join(r"trash\split\a.pak"), "mod");
        put(&new.join(r"trash\split\a.pak.from"), r"C:\mods\a.pak");
        put(&old.join(r"trash\flat.pak"), "mod");
        put(&new.join(r"trash\flat.pak.from"), r"C:\mods\flat.pak");
        marker(&new, &["trash"]);
        assert_eq!(move_between(&old, &new).unwrap(), Some(vec![]));
        assert_eq!(read(&new.join(r"trash\split\a.pak")), "mod");
        assert_eq!(read(&new.join(r"trash\flat.pak")), "mod");
        assert!(!old.join(r"trash\split").exists() && !old.join(r"trash\flat.pak").exists());
    }

    #[test]
    fn the_install_history_of_both_folders_is_merged() {
        let (_t, old, new) = dirs();
        let map = |e: &[(&str, &str)]| serde_json::to_string(&e.iter().map(|(k, h)| (*k, serde_json::json!({ "size": 1, "hash": h }))).collect::<std::collections::BTreeMap<_, _>>()).unwrap();
        let hashes = || -> Vec<String> {
            let m: std::collections::BTreeMap<String, serde_json::Value> = serde_json::from_str(&read(&new.join("installed_sources.json"))).unwrap();
            m.iter().map(|(k, v)| format!("{k}={}", v["hash"].as_str().unwrap())).collect()
        };
        let aside = new.join("installed_sources.json.from-Repak-X");
        let hour_old = |p: &Path| fs::File::options().write(true).open(p).unwrap().set_modified(SystemTime::now() - Duration::from_secs(3600)).unwrap();
        // in use at the first start, so a session made its own list: the old one is older, so its entry of "b" loses
        put(&old.join("installed_sources.json"), &map(&[("a", "old"), ("b", "old")]));
        marker(&new, &["installed_sources.json"]);
        put(&new.join("installed_sources.json"), &map(&[("b", "new"), ("c", "new")]));
        assert_eq!(move_between(&old, &new).unwrap(), Some(vec![]));
        assert_eq!(hashes(), ["a=old", "b=new", "c=new"]);
        assert!(old.join(SOURCES).exists() && !aside.exists(), "the old app keeps its list");
        put(&old.join(SOURCES), &map(&[("late", "later")]));
        assert_eq!(move_between(&old, &new).unwrap(), None);
        assert_eq!(hashes(), ["a=old", "b=new", "c=new"], "the completed import does not repeat");
        // set aside by a build before this one, whose move is done: it comes back at the next start, once
        put(&aside, &map(&[("c", "aside"), ("d", "aside")]));
        hour_old(&aside);
        assert_eq!(move_between(&old, &new).unwrap(), None);
        assert_eq!(hashes(), ["a=old", "b=new", "c=new", "d=aside"]);
        assert!(!aside.exists());
        // the newer file wins, whichever it is
        put(&aside, &map(&[("a", "newer")]));
        hour_old(&new.join("installed_sources.json"));
        assert_eq!(move_between(&old, &new).unwrap(), None);
        assert_eq!(hashes(), ["a=newer", "b=new", "c=new", "d=aside"]);
        // two lists to merge at one start: each counts by its own date, whichever of them has the entry
        let dated = |p: &Path, secs: u64| fs::File::options().write(true).open(p).unwrap().set_modified(SystemTime::now() - Duration::from_secs(secs)).unwrap();
        put(&aside, &map(&[("f", "aside")]));
        put(&old.join("installed_sources.json"), &map(&[("a", "newest"), ("e", "old")]));
        dated(&new.join("installed_sources.json"), 9000);
        dated(&old.join("installed_sources.json"), 6000);
        dated(&aside, 3000);
        marker(&new, &["installed_sources.json"]);
        assert_eq!(move_between(&old, &new).unwrap(), Some(vec![]));
        assert_eq!(hashes(), ["a=newest", "b=new", "c=new", "d=aside", "e=old", "f=aside"]);
        assert!(!aside.exists() && old.join(SOURCES).exists() && fs::read_dir(&new).unwrap().count() == 2, "the list and the marker");
        // one that is not a list stays where it is, and so does the list in use
        put(&aside, r#"{"a": {}}"#);
        assert_eq!(move_between(&old, &new).unwrap(), None);
        assert_eq!((read(&aside).as_str(), hashes().len()), (r#"{"a": {}}"#, 6));
        // one in use that is not a list is kept beside the ones that are, and an old one that is not never takes their place
        put(&aside, &map(&[("y", "aside")]));
        put(&new.join("installed_sources.json"), "torn");
        put(&old.join("installed_sources.json"), &map(&[("x", "old")]));
        marker(&new, &["installed_sources.json"]);
        assert_eq!(move_between(&old, &new).unwrap(), Some(vec![]));
        assert_eq!((hashes(), read(&new.join("installed_sources.json.bad"))), (vec!["x=old".into(), "y=aside".into()], "torn".into()));
        assert!(!aside.exists() && old.join(SOURCES).exists());
        put(&aside, &map(&[("w", "aside")]));
        fs::remove_file(new.join("installed_sources.json")).unwrap();
        put(&old.join("installed_sources.json"), "torn");
        marker(&new, &["installed_sources.json"]);
        assert_eq!(move_between(&old, &new).unwrap(), Some(vec![]));
        assert_eq!((hashes(), read(&aside)), (vec!["w=aside".into()], "torn".into()));
        // and alone it is the list
        put(&aside, &map(&[("z", "aside")]));
        fs::remove_file(new.join("installed_sources.json")).unwrap();
        assert_eq!(move_between(&old, &new).unwrap(), None);
        assert_eq!(hashes(), ["z=aside"]);
    }

    #[test]
    fn a_trash_entry_moves_whole_whatever_its_files_dates_are() {
        let (_t, old, new) = dirs();
        // an earlier run moved part of each deletion; the files left are dated after the move started, since a mod keeps its own date
        put(&old.join(r"trash\split\a.pak"), "mod");
        put(&old.join(r"trash\split\a.pak.from"), r"C:\mods\a.pak");
        put(&new.join(r"trash\split\a.ucas"), "mod");
        put(&new.join(r"trash\split\a.ucas.from"), r"C:\mods\a.ucas");
        put(&old.join(r"trash\flat.pak"), "mod");
        put(&old.join(r"trash\flat.pak.from"), r"C:\mods\flat.pak");
        put(&old.join(r"trash\lone.pak"), "mod");
        put(&new.join(r"trash\lone.pak.from"), r"C:\mods\lone.pak");
        for f in [r"trash\split\a.pak", r"trash\flat.pak", r"trash\lone.pak"] {
            fs::File::options().write(true).open(old.join(f)).unwrap().set_modified(SystemTime::now() + Duration::from_secs(86_400)).unwrap();
        }
        marker(&new, &["trash"]);
        assert_eq!(move_between(&old, &new).unwrap(), Some(vec![]));
        let left = |f: &str| old.join("trash").join(f).exists();
        for f in [r"split\a.pak", r"split\a.pak.from", r"split\a.ucas", r"split\a.ucas.from", "flat.pak", "flat.pak.from", "lone.pak", "lone.pak.from"] {
            assert!(new.join("trash").join(f).exists() && !left(f), "{f}");
        }
        assert!(!left("split"));
    }

    #[test]
    fn linked_history_merges_without_changing_the_original() {
        let (tmp, old, new) = dirs();
        let history = tmp.path().join("history.json");
        put(&history, r#"{"linked":{"size":1,"hash":"a"}}"#);
        fs::create_dir_all(&old).unwrap();
        #[cfg(windows)]
        if let Err(e) = std::os::windows::fs::symlink_file(&history, old.join(SOURCES)) {
            if e.raw_os_error() == Some(1314) { return; }
            panic!("{e}");
        }
        #[cfg(not(windows))]
        std::os::unix::fs::symlink(&history, old.join(SOURCES)).unwrap();
        put(&new.join(SOURCES), "{}");
        move_between(&old, &new).unwrap();
        assert!(read(&new.join(SOURCES)).contains("linked"));
        assert_eq!(read(&history), read(&old.join(SOURCES)));
    }

    #[test]
    fn merging_histories_never_deletes_a_replacement() {
        let (_tmp, old, new) = dirs();
        let (source, target) = (old.join(SOURCES), new.join(SOURCES));
        put(&source, r#"{"old":{"size":1,"hash":"a"}}"#);
        put(&target, "{}");
        marker(&new, &[SOURCES]);
        let m = serde_json::from_str(&read(&new.join(MARKER))).unwrap();
        let result = merge_sources_alone(std::slice::from_ref(&source), &target, Some(&m), |part, text| {
            let tmp = source.with_extension("json.tmp");
            fs::write(&tmp, "newer").unwrap();
            fs::rename(tmp, &source).unwrap();
            write_atomic(part, text)
        });
        assert_eq!(result, Some(true));
        assert_eq!(read(&source), "newer");
        assert!(read(&target).contains("old"));
        write_atomic(&source, "next save").unwrap();
    }

    #[test]
    fn offline_top_level_link_retries_when_the_drive_returns() {
        let (tmp, old, new) = dirs();
        let target = tmp.path().join("offline");
        let link = old.join("hero");
        let saved = tmp.path().join("unplugged");
        put(&saved.join("keep"), "picture");
        fs::File::options().write(true).open(saved.join("keep")).unwrap().set_modified(UNIX_EPOCH).unwrap();
        fs::create_dir_all(&old).unwrap();
        #[cfg(windows)]
        assert!(crate::hidden_command("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&target).output().unwrap().status.success());
        #[cfg(not(windows))]
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert_eq!(move_between(&old, &new).unwrap(), Some(vec!["hero".to_owned()]));
        fs::rename(saved, &target).unwrap();
        assert_eq!(move_between(&old, &new).unwrap(), Some(vec![]));
        assert_eq!(read(&new.join("hero/keep")), "picture");
    }

    #[test]
    fn broken_link_targets_include_a_parent_replaced_by_a_file() {
        assert!(missing_target(io::ErrorKind::NotADirectory));
        assert!(!missing_target(io::ErrorKind::PermissionDenied));
    }

    #[test]
    fn a_shared_save_with_the_same_coarse_timestamp_stays_behind() {
        let (_tmp, old, new) = dirs();
        let file = old.join("hero").join("image");
        let tick = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let save = |text| {
            put(&file, text);
            fs::File::options().write(true).open(&file).unwrap().set_modified(tick).unwrap();
        };
        save("old");
        let mut m = Marker::default();
        remember_ahead(&old.join("hero"), tick, &mut m, true, &mut Vec::new());
        m.started_at = Some(tick + Duration::from_millis(10));
        save("new");
        copy_over(&old.join("hero"), &new.join("hero"), Some(&m)).unwrap();
        assert!(!new.join("hero/image").exists());
        assert_eq!(read(&file), "new");
    }

    #[test]
    #[cfg(unix)]
    fn a_read_only_source_can_share_the_destination_clock() {
        use std::os::unix::fs::PermissionsExt;
        let (_tmp, old, new) = dirs();
        put(&old.join("hero/keep"), "picture");
        fs::set_permissions(&old, fs::Permissions::from_mode(0o555)).unwrap();
        let result = move_between(&old, &new);
        fs::set_permissions(&old, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(result.unwrap(), Some(vec![]));
        assert_eq!(read(&new.join("hero/keep")), "picture");
    }

    #[cfg(windows)]
    #[test]
    fn a_locked_file_does_not_authorize_a_replacement() {
        use std::os::windows::fs::OpenOptionsExt;
        let (_tmp, old, new) = dirs();
        let file = old.join("hero").join("image");
        let tick = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        put(&file, "old");
        let mut saved = Marker::default();
        let held = fs::File::options().write(true).share_mode(0).open(&file).unwrap();
        held.set_modified(tick).unwrap();
        remember_ahead(&old.join("hero"), tick, &mut saved, true, &mut Vec::new());
        drop(held);
        saved.started_at = Some(tick + Duration::from_millis(10));
        put(&file, "new");
        fs::File::options().write(true).open(&file).unwrap().set_modified(tick).unwrap();
        let _ = copy_over(&old.join("hero"), &new.join("hero"), Some(&saved));
        assert!(!new.join("hero/image").exists());
        saved.pending.push("hero".into());
        put(&new.join(MARKER), &serde_json::to_string(&saved).unwrap());
        move_between(&old, &new).unwrap();
        assert!(!new.join("hero/image").exists(), "retry trusted a replacement");
    }

    #[test]
    fn a_verified_older_file_can_retry_after_a_lock() {
        let (_tmp, old, new) = dirs();
        let file = old.join("hero").join("image");
        put(&file, "older");
        let time = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        fs::File::options().write(true).open(&file).unwrap().set_modified(time).unwrap();
        let mut saved = Marker { pending: vec!["hero".into()], started_at: Some(SystemTime::now() + Duration::from_secs(1)), ..Marker::default() };
        saved.incomplete.insert(file.clone());
        saved.locked.insert(file, (time.into(), 5));
        put(&new.join(MARKER), &serde_json::to_string(&saved).unwrap());
        assert_eq!(move_between(&old, &new).unwrap(), Some(vec![]));
        assert_eq!(read(&new.join("hero/image")), "older");
    }

    #[test]
    fn a_failed_listing_is_retried_before_the_folder_is_retired() {
        let (_tmp, old, new) = dirs();
        let hero = old.join("hero");
        put(&hero.join("keep"), "picture");
        marker(&new, &["hero"]);
        let mut saved: Marker = serde_json::from_str(&read(&new.join(MARKER))).unwrap();
        saved.incomplete.insert(hero.clone());
        assert_eq!(move_pending(&old, &new, saved).unwrap(), Some(vec!["hero".to_owned()]));
        assert_eq!(move_between(&old, &new).unwrap(), Some(vec![]));
        assert_eq!(read(&new.join("hero/keep")), "picture");
    }

    #[test]
    fn a_history_save_during_the_scan_is_included() {
        let (_tmp, old, new) = dirs();
        let file = old.join(SOURCES);
        put(&file, "first");
        let began = SystemTime::now() - Duration::from_secs(1);
        let mut saved = Marker::default();
        remember_ahead(&file, began, &mut saved, true, &mut Vec::new());
        put(&file, "second");
        let at = SystemTime::now() + Duration::from_secs(1);
        finish_scan(&mut saved, began, || Ok(at)).unwrap();
        saved.started_at = Some(at);
        fs::create_dir_all(&new).unwrap();
        copy_history(&file, &new.join(SOURCES), Some(&saved)).unwrap();
        assert_eq!(read(&new.join(SOURCES)), "second");
    }

    #[cfg(unix)]
    #[test]
    fn a_non_utf8_child_stays_behind_without_blocking_the_marker() {
        use std::os::unix::ffi::OsStrExt;
        let (_tmp, old, new) = dirs();
        let invalid = old.join("hero").join(std::ffi::OsStr::from_bytes(b"\xff"));
        put(&invalid, "unknown");
        put(&old.join("hero/keep"), "picture");
        assert_eq!(move_between(&old, &new).unwrap(), Some(vec![]));
        assert!(invalid.exists());
        assert_eq!(read(&new.join("hero/keep")), "picture");
    }

    #[test]
    fn first_seen_on_retry_requires_an_unambiguous_date() {
        let (_tmp, old, new) = dirs();
        let hero = old.join("hero");
        let tick = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        for (name, time) in [("late", tick), ("keep", tick - Duration::from_secs(4))] {
            put(&hero.join(name), name);
            fs::File::options().write(true).open(hero.join(name)).unwrap().set_modified(time).unwrap();
        }
        let mut saved = Marker { pending: vec!["hero".into()], started_at: Some(tick + Duration::from_millis(250)), ..Marker::default() };
        if let Some(stamp) = stamp(&fs::metadata(&hero).unwrap()) { saved.ahead.insert(hero.clone(), stamp); }
        saved.incomplete.insert(hero.clone());
        put(&new.join(MARKER), &serde_json::to_string(&saved).unwrap());
        assert_eq!(move_between(&old, &new).unwrap(), Some(vec![]));
        assert_eq!(read(&new.join("hero/keep")), "keep");
        assert!(!new.join("hero/late").exists());
        assert_eq!(read(&hero.join("late")), "late");
    }

    #[test]
    fn refresh_does_not_admit_a_replacement_after_the_cutoff() {
        let (_tmp, old, new) = dirs();
        let file = old.join(SOURCES);
        let tick = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let began = tick - Duration::from_millis(100);
        put(&file, "old");
        fs::File::options().write(true).open(&file).unwrap().set_modified(tick).unwrap();
        let mut saved = Marker::default();
        remember_ahead(&file, began, &mut saved, true, &mut Vec::new());
        let at = finish_scan(&mut saved, began, || {
            let cutoff = tick + Duration::from_millis(250);
            put(&file, "new");
            fs::File::options().write(true).open(&file)?.set_modified(tick)?;
            Ok(cutoff)
        }).unwrap();
        saved.started_at = Some(at);
        fs::create_dir_all(&new).unwrap();
        copy_history(&file, &new.join(SOURCES), Some(&saved)).unwrap();
        assert!(!new.join(SOURCES).exists());
        assert_eq!(read(&file), "new");
    }

    #[test]
    fn vanished_child_does_not_keep_its_parent_pending() {
        let (_tmp, old, new) = dirs();
        let hero = old.join("hero");
        put(&hero.join("sub"), "now a file");
        put(&hero.join("keep"), "picture");
        marker(&new, &["hero"]);
        let mut saved: Marker = serde_json::from_str(&read(&new.join(MARKER))).unwrap();
        saved.incomplete.insert(hero.join("sub/file"));
        put(&new.join(MARKER), &serde_json::to_string(&saved).unwrap());
        assert_eq!(move_between(&old, &new).unwrap(), Some(vec![]));
        assert_eq!(read(&new.join("hero/keep")), "picture");
    }

    #[cfg(windows)]
    #[test]
    fn locked_final_read_preserves_the_last_verified_history() {
        check_locked_history("first");
        check_locked_history("other");
    }

    #[cfg(windows)]
    fn check_locked_history(contents: &str) {
        use std::os::windows::fs::OpenOptionsExt;
        let (_tmp, old, new) = dirs();
        let path = old.join(SOURCES);
        let began = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let at = began + Duration::from_secs(5);
        let mut saved = Marker { pending: vec![SOURCES.into()], ..Marker::default() };
        put(&path, "first");
        remember_ahead(&path, began, &mut saved, true, &mut Vec::new());
        put(&path, contents);
        let held = fs::File::options().write(true).share_mode(0).open(&path).unwrap();
        held.set_modified(began + Duration::from_secs(1)).unwrap();
        finish_scan(&mut saved, began, || Ok(at)).unwrap();
        saved.started_at = Some(at);
        drop(held);
        assert!(saved.incomplete.contains(&path));
        put(&new.join(MARKER), &serde_json::to_string(&saved).unwrap());
        assert_eq!(move_between(&old, &new).unwrap(), Some(vec![]));
        assert_eq!(read(&path), contents);
        if contents == "first" {
            assert_eq!(read(&new.join(SOURCES)), "first");
        } else {
            assert!(!new.join(SOURCES).exists(), "a failed refresh authorized a replacement");
        }
    }

    #[test]
    fn retry_skips_a_broken_child_and_a_new_link_to_old_files() {
        let (tmp, old, new) = dirs();
        let hero = old.join("hero");
        let target = tmp.path().join("target");
        let broken = hero.join("broken");
        let fresh = hero.join("fresh");
        let missing = tmp.path().join("missing");
        put(&hero.join("keep"), "picture");
        put(&target.join("old"), "unrelated");
        fs::File::options().write(true).open(target.join("old")).unwrap().set_modified(UNIX_EPOCH).unwrap();
        let link = |path: &Path, to: &Path| {
            #[cfg(windows)]
            assert!(crate::hidden_command("cmd").args(["/c", "mklink", "/J"]).arg(path).arg(to).output().unwrap().status.success());
            #[cfg(not(windows))]
            std::os::unix::fs::symlink(to, path).unwrap();
        };
        link(&broken, &missing);
        fs::create_dir_all(&new).unwrap();
        let at = transfer_start(&old, &new).unwrap();
        let mut saved = Marker { pending: vec!["hero".into()], started_at: Some(at), ..Marker::default() };
        saved.incomplete.insert(broken);
        saved.incomplete.insert(fresh.clone());
        link(&fresh, &target);
        put(&new.join(MARKER), &serde_json::to_string(&saved).unwrap());
        assert_eq!(move_between(&old, &new).unwrap(), Some(vec![]));
        assert_eq!(read(&new.join("hero/keep")), "picture");
        assert!(!new.join("hero/fresh/old").exists());
    }

    #[test]
    fn coarse_save_before_the_final_read_is_included() {
        let (_tmp, old, new) = dirs();
        let file = old.join(SOURCES);
        let tick = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let began = tick + Duration::from_millis(300);
        put(&file, "old");
        let mut saved = Marker::default();
        remember_ahead(&file, began, &mut saved, true, &mut Vec::new());
        put(&file, "new");
        fs::File::options().write(true).open(&file).unwrap().set_modified(tick).unwrap();
        let at = finish_scan(&mut saved, began, || Ok(began + Duration::from_secs(1))).unwrap();
        saved.started_at = Some(at);
        fs::create_dir_all(&new).unwrap();
        copy_history(&file, &new.join(SOURCES), Some(&saved)).unwrap();
        assert_eq!(read(&new.join(SOURCES)), "new");
        let mut next = Marker::default();
        remember_ahead(&file, began, &mut next, true, &mut Vec::new());
        let at = finish_scan(&mut next, began, || {
            put(&file, "later");
            fs::File::options().write(true).open(&file)?.set_modified(tick)?;
            Ok(began + Duration::from_secs(1))
        }).unwrap();
        next.started_at = Some(at);
        assert!(read_history(&file, Some(&next)).unwrap().is_none());
    }

    #[test]
    fn offline_parent_keeps_a_pending_child_until_reconnected() {
        for folder in [PathBuf::from("hero"), PathBuf::from("hero").join("sub")] {
            check_offline_parent(&folder);
        }
    }

    fn check_offline_parent(folder: &Path) {
        let (tmp, old, new) = dirs();
        let target = tmp.path().join("drive");
        let offline = tmp.path().join("offline");
        let parent = old.join(folder);
        let child = parent.join("image");
        put(&target.join("image"), "picture");
        fs::create_dir_all(parent.parent().unwrap()).unwrap();
        #[cfg(windows)]
        assert!(crate::hidden_command("cmd").args(["/c", "mklink", "/J"]).arg(&parent).arg(&target).output().unwrap().status.success());
        #[cfg(not(windows))]
        std::os::unix::fs::symlink(&target, &parent).unwrap();
        let mut saved = Marker { pending: vec!["hero".into()], ..Marker::default() };
        remember_ahead(&old.join("hero"), SystemTime::now(), &mut saved, true, &mut Vec::new());
        saved.started_at = Some(SystemTime::now() + Duration::from_secs(4));
        saved.shared.remove(&child);
        saved.incomplete.insert(child.clone());
        put(&new.join(MARKER), &serde_json::to_string(&saved).unwrap());
        fs::rename(&target, &offline).unwrap();
        assert_eq!(move_between(&old, &new).unwrap(), Some(vec!["hero".to_owned()]));
        fs::rename(&offline, &target).unwrap();
        assert_eq!(move_between(&old, &new).unwrap(), Some(vec![]));
        assert_eq!(read(&new.join(folder).join("image")), "picture");
    }

    #[test]
    fn retry_does_not_adopt_a_moved_child_link() {
        let (tmp, old, new) = dirs();
        let hero = old.join("hero");
        let target = tmp.path().join("target");
        let link = tmp.path().join("link");
        put(&target.join("unrelated"), "old");
        put(&hero.join("keep"), "picture");
        #[cfg(windows)]
        assert!(crate::hidden_command("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&target).output().unwrap().status.success());
        #[cfg(not(windows))]
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let mut saved = Marker { pending: vec!["hero".into()], started_at: Some(SystemTime::now() + Duration::from_secs(4)), ..Marker::default() };
        saved.incomplete.insert(hero.clone());
        put(&new.join(MARKER), &serde_json::to_string(&saved).unwrap());
        fs::rename(link, hero.join("moved")).unwrap();
        assert_eq!(move_between(&old, &new).unwrap(), Some(vec![]));
        assert!(!new.join("hero/moved/unrelated").exists());
        assert_eq!(read(&new.join("hero/keep")), "picture");
    }

    #[cfg(windows)]
    #[test]
    fn rejected_locked_files_do_not_hold_up_the_transfer() {
        use std::os::windows::fs::OpenOptionsExt;
        let (_tmp, old, new) = dirs();
        let hero = old.join("hero");
        let image = hero.join("a");
        let history = old.join(SOURCES);
        put(&image, "locked");
        put(&history, "locked");
        put(&hero.join("keep"), "picture");
        let mut saved = Marker { pending: vec!["hero".into(), SOURCES.into()], started_at: Some(SystemTime::now() + Duration::from_secs(1)), ..Marker::default() };
        saved.shared.insert(image.clone(), None);
        saved.shared.insert(history.clone(), None);
        put(&new.join(MARKER), &serde_json::to_string(&saved).unwrap());
        let _image = fs::File::options().write(true).share_mode(0).open(image).unwrap();
        let _history = fs::File::options().write(true).share_mode(0).open(history).unwrap();
        assert_eq!(move_between(&old, &new).unwrap(), Some(vec![]));
        assert_eq!(read(&new.join("hero/keep")), "picture");
        assert!(!new.join(SOURCES).exists());
    }

    #[test]
    fn an_unresolved_child_link_needs_its_original_target_and_date() {
        let (tmp, old, new) = dirs();
        let hero = old.join("hero");
        let target = tmp.path().join("drive");
        put(&target.join("image"), "picture");
        fs::create_dir_all(&hero).unwrap();
        let mut saved = Marker { pending: vec!["hero".into()], started_at: Some(SystemTime::now() + Duration::from_secs(4)), ..Marker::default() };
        saved.shared.insert(hero.clone(), None);
        let mut unresolved = serde_json::Map::new();
        for name in ["same", "changed", "redated"] {
            let link = hero.join(name);
            #[cfg(windows)]
            assert!(crate::hidden_command("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&target).output().unwrap().status.success());
            #[cfg(not(windows))]
            std::os::unix::fs::symlink(&target, &link).unwrap();
            let raw = if name == "changed" { tmp.path().join("other") } else { fs::read_link(&link).unwrap() };
            let time = if name == "redated" { UNIX_EPOCH } else { fs::symlink_metadata(&link).unwrap().modified().unwrap() };
            unresolved.insert(link.to_str().unwrap().to_owned(), serde_json::json!([raw, time]));
            saved.incomplete.insert(link);
        }
        let mut marker = serde_json::to_value(&saved).unwrap();
        marker["unresolved"] = unresolved.into();
        put(&new.join(MARKER), &marker.to_string());
        assert_eq!(move_between(&old, &new).unwrap(), Some(vec![]));
        assert_eq!(read(&new.join("hero/same/image")), "picture");
        assert!(!new.join("hero/changed").exists());
        assert!(!new.join("hero/redated").exists());
    }

    #[test]
    fn transfer_waits_for_the_source_clock_to_advance() {
        let prior = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let first = prior + Duration::from_millis(4);
        let mut ticks = [prior, prior, first].into_iter();
        assert_eq!(next_tick(|| Ok(ticks.next().unwrap())).unwrap(), first);
    }

    #[cfg(windows)]
    #[test]
    fn pre_epoch_link_survives_a_marker_round_trip() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_WRITE_ATTRIBUTES};
        let (tmp, old, new) = dirs();
        let shared = tmp.path().join("shared");
        let link = old.join("hero");
        put(&shared.join("keep"), "picture");
        fs::create_dir_all(&old).unwrap();
        assert!(crate::hidden_command("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&shared).output().unwrap().status.success());
        let file = fs::File::options().access_mode(FILE_WRITE_ATTRIBUTES).custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&link).unwrap();
        file.set_modified(UNIX_EPOCH - Duration::from_secs(3600)).unwrap();
        drop(file);
        let mut saved = Marker::default();
        remember_ahead(&link, SystemTime::now(), &mut saved, true, &mut Vec::new());
        let restored = serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
        assert!(same_link(&link, Some(&restored)).unwrap());
        assert_eq!(move_between(&old, &new).unwrap(), Some(vec![]));
        assert_eq!(read(&new.join("hero/keep")), "picture");
    }

    #[test]
    fn broken_shared_link_does_not_block_the_other_files() {
        let (tmp, old, new) = dirs();
        let link = old.join("hero").join("a-broken");
        let missing = tmp.path().join("missing");
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        #[cfg(windows)]
        assert!(crate::hidden_command("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&missing).output().unwrap().status.success());
        #[cfg(not(windows))]
        std::os::unix::fs::symlink(&missing, &link).unwrap();
        put(&old.join("hero/z-keep"), "picture");
        assert_eq!(move_between(&old, &new).unwrap(), Some(vec![]));
        assert_eq!(read(&new.join("hero/z-keep")), "picture");
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
    }

    #[test]
    fn shared_copy_rechecks_the_folder_before_accepting_a_child() {
        let (tmp, old, new) = dirs();
        let folder = tmp.path().join("first");
        let other = tmp.path().join("second");
        let link = old.join("hero");
        #[cfg(windows)]
        let point = |link: &Path, target: &Path| assert!(crate::hidden_command("cmd").args(["/c", "mklink", "/J"]).arg(link).arg(target).output().unwrap().status.success());
        #[cfg(not(windows))]
        let point = |link: &Path, target: &Path| std::os::unix::fs::symlink(target, link).unwrap();
        fs::create_dir_all(&old).unwrap();
        fs::create_dir_all(&new).unwrap();
        fs::create_dir_all(&folder).unwrap();
        put(&other.join("image"), "wrong folder");
        point(&link, &folder);
        put(&folder.join("keep"), "original");
        marker(&new, &["hero"]);
        let mut m: Marker = serde_json::from_str(&read(&new.join(MARKER))).unwrap();
        remember_ahead(&link, SystemTime::now(), &mut m, true, &mut Vec::new());
        point(&folder.join("dangling"), &tmp.path().join("missing"));
        copy_over(&link, &new.join("hero"), Some(&m)).unwrap();
        assert_eq!(read(&new.join("hero/keep")), "original");
        let checked = link.canonicalize().unwrap();
        assert!(still_bound(&link, &checked, Some(&m)).unwrap());
        fs::rename(&folder, tmp.path().join("saved")).unwrap();
        point(&folder, &other);
        let child = checked.join("image");
        let dest = new.join("image");
        copy_bound(&link.join("image"), &child, &dest, Some(&m), &mut vec![checked]).unwrap();
        assert!(!dest.exists());
    }

    #[test]
    fn shared_links_changed_after_the_marker_are_not_followed() {
        let (t, old, new) = dirs();
        let original = t.path().join("one");
        let replacement = t.path().join("two");
        for dir in [&original, &replacement] { put(&dir.join("image"), "old picture"); }
        put(&replacement.join("other"), "wrong folder");
        put(&original.join(SOURCES), r#"{"first":{"size":1,"hash":"a"}}"#);
        put(&replacement.join(SOURCES), "{}");
        fs::create_dir_all(&old).unwrap();
        let link = old.join("hero");
        #[cfg(windows)]
        let point = |target: &Path| assert!(crate::hidden_command("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(target).output().unwrap().status.success());
        #[cfg(not(windows))]
        let point = |target: &Path| std::os::unix::fs::symlink(target, &link).unwrap();
        point(&original);
        let checked = link.canonicalize().unwrap();
        let mut saved = Marker::default();
        remember_ahead(&link, SystemTime::now(), &mut saved, true, &mut Vec::new());
        saved.started_at = Some(SystemTime::now() + Duration::from_secs(1));
        marker(&new, &["hero"]);
        let target = new.join(SOURCES);
        put(&target, "{}");
        let result = merge_sources_alone(&[link.join(SOURCES)], &target, Some(&saved), |part, text| {
            #[cfg(windows)]
            fs::remove_dir(&link)?;
            #[cfg(not(windows))]
            fs::remove_file(&link)?;
            point(&replacement);
            write_atomic(part, text)
        });
        assert_eq!(result, Some(false));
        assert_eq!(read(&target), "{}");
        copy_bound(&link, &checked, &new.join("during"), Some(&saved), &mut Vec::new()).unwrap();
        assert!(!new.join("during/other").exists());
        move_between(&old, &new).unwrap();
        assert!(!new.join("hero/image").exists());
    }

    #[test]
    fn a_save_on_the_first_tick_of_a_new_marker_is_late() {
        let (_tmp, old, new) = dirs();
        let file = old.join("labels.json");
        let at = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        put(&file, "later");
        fs::File::options().write(true).open(&file).unwrap().set_modified(at).unwrap();
        put(&new.join(MARKER), &serde_json::json!({"started":1700000000000u64,"started_at":at,"pending":["labels.json"]}).to_string());
        move_between(&old, &new).unwrap();
        assert!(file.exists() && !new.join("labels.json").exists());
    }

    #[test]
    fn a_replacement_later_in_the_same_millisecond_stays_behind() {
        let (_tmp, old, new) = dirs();
        let file = old.join("labels.json");
        put(&file, "old");
        let started = 1700000000000u64;
        let at = UNIX_EPOCH + Duration::from_millis(started) + Duration::from_micros(200);
        put(&new.join(MARKER), &serde_json::json!({"started":started,"started_at":at,"pending":["labels.json"]}).to_string());
        write_atomic(&file, "replacement").unwrap();
        fs::File::options().write(true).open(&file).unwrap().set_modified(at + Duration::from_micros(200)).unwrap();
        move_between(&old, &new).unwrap();
        assert!(file.exists() && !new.join("labels.json").exists());
    }

    #[cfg(windows)]
    #[test]
    fn long_destinations_move_too() {
        let (_tmp, old, new) = dirs();
        let path = PathBuf::from("x".repeat(160)).join("y".repeat(140)).join("a.png");
        put(&old.join(&path), "content");
        assert_eq!(move_between(&old, &new).unwrap(), Some(vec![]));
        assert_eq!(read(&new.join(path)), "content");
    }

    #[cfg(windows)]
    #[test]
    fn an_atomic_save_between_inspection_and_move_stays_with_the_old_app() {
        let (_tmp, old, new) = dirs();
        let (file, dest) = (old.join("labels.json"), new.join("labels.json"));
        put(&file, "initial");
        marker(&new, &["labels.json"]);
        let saved = serde_json::from_str(&read(&new.join(MARKER))).unwrap();
        let seen = fs::symlink_metadata(&file).unwrap();
        write_atomic(&file, "another app").unwrap();
        assert!(move_seen(&file, &dest, Some(&saved), true, seen));
        assert!(file.exists() && !dest.exists());
        assert_eq!(read(&file), "another app");
    }

    #[cfg(windows)]
    #[test]
    fn future_created_folders_and_deletions_are_not_new_writes() {
        use std::os::windows::fs::{FileTimesExt, OpenOptionsExt};
        let (_tmp, old, new) = dirs();
        for name in ["hero", "previews", "trash/entry"] {
            let dir = old.join(name);
            put(&dir.join("a.pak.from"), "original");
            let f = fs::File::options().access_mode(0x100).custom_flags(0x0200_0000).open(&dir).unwrap();
            f.set_times(fs::FileTimes::new().set_created(SystemTime::now() + Duration::from_secs(3600))).unwrap();
        }
        move_between(&old, &new).unwrap();
        for name in ["hero", "previews", "trash/entry"] { assert_eq!(read(&new.join(name).join("a.pak.from")), "original"); }
    }

    #[cfg(windows)]
    #[test]
    fn a_shared_junction_copies_without_moving_its_target() {
        let (t, old, new) = dirs();
        let shared = t.path().join("shared");
        put(&shared.join("keep.png"), "picture");
        fs::File::options().write(true).open(shared.join("keep.png")).unwrap().set_modified(SystemTime::now() + Duration::from_secs(3600)).unwrap();
        fs::create_dir_all(&old).unwrap();
        assert!(crate::hidden_command("cmd").args(["/c", "mklink", "/J"]).arg(shared.join("loop")).arg(&shared).output().unwrap().status.success());
        assert!(crate::hidden_command("cmd").args(["/c", "mklink", "/J"]).arg(old.join("hero")).arg(&shared).output().unwrap().status.success());
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_WRITE_ATTRIBUTES};
        let link = fs::File::options().access_mode(FILE_WRITE_ATTRIBUTES).custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(old.join("hero")).unwrap();
        link.set_modified(SystemTime::now() + Duration::from_secs(7200)).unwrap();
        drop(link);
        assert_eq!(move_between(&old, &new).unwrap(), Some(vec![]));
        assert_eq!(read(&new.join("hero/keep.png")), "picture");
        assert!(!new.join("hero/loop").exists());
        assert!(shared.join("keep.png").is_file());
    }

    #[test]
    fn a_late_write_stays_behind_even_on_the_first_transfer() {
        let (_tmp, old, new) = dirs();
        let file = old.join("labels.json");
        put(&file, "first");
        marker(&new, &["labels.json"]);
        let saved = serde_json::from_str(&read(&new.join(MARKER))).unwrap();
        put(&file, "later");
        move_pending(&old, &new, saved).unwrap();
        assert_eq!(read(&file), "later");
        assert!(!new.join("labels.json").exists());
    }

    #[test]
    fn shared_copies_also_respect_the_transfer_cutoff() {
        let (_tmp, old, new) = dirs();
        for name in ["vfx_settings.json", "hero/picture.png"] { put(&old.join(name), "first"); }
        marker(&new, &["vfx_settings.json", "hero"]);
        let saved = serde_json::from_str(&read(&new.join(MARKER))).unwrap();
        for name in ["vfx_settings.json", "hero/picture.png"] { put(&old.join(name), "later"); }
        move_pending(&old, &new, saved).unwrap();
        assert!(!new.join("vfx_settings.json").exists() && !new.join("hero/picture.png").exists());
    }

    #[test]
    fn files_already_dated_ahead_come_over_on_the_first_transfer() {
        let (_tmp, old, new) = dirs();
        for name in ["labels.json", "previews/a.png", "hero/a.png"] {
            let file = old.join(name);
            put(&file, "original");
            fs::File::options().write(true).open(file).unwrap().set_modified(SystemTime::now() + Duration::from_secs(60)).unwrap();
        }
        move_between(&old, &new).unwrap();
        for name in ["labels.json", "previews/a.png", "hero/a.png"] { assert_eq!(read(&new.join(name)), "original"); }
    }

    #[test]
    fn a_write_at_the_next_millisecond_stays_behind() {
        let (_t, old, new) = dirs();
        let file = old.join("labels.json");
        put(&file, "later");
        let started = 1700000000000;
        fs::File::options().write(true).open(&file).unwrap().set_modified(UNIX_EPOCH + Duration::from_millis(started + 1)).unwrap();
        put(&new.join(MARKER), &serde_json::to_string(&Marker { started, pending: vec!["labels.json".into()], ..Marker::default() }).unwrap());
        assert_eq!(move_between(&old, &new).unwrap(), Some(vec![]));
        assert!(file.exists() && !new.join("labels.json").exists());
    }

    #[test]
    fn what_was_made_in_the_millisecond_the_move_started_still_moves() {
        let (_t, old, new) = dirs();
        put(&old.join(r"trash\held\a.pak"), "mod");
        put(&old.join(r"trash\held\a.pak.from"), r"C:\mods\a.pak");
        let made = fs::metadata(old.join(r"trash\held")).unwrap().created().unwrap();
        let started = made.duration_since(UNIX_EPOCH).unwrap().as_millis() as u64;
        put(&new.join(MARKER), &serde_json::to_string(&Marker { started, pending: vec!["trash".into()], ..Marker::default() }).unwrap());
        assert_eq!(move_between(&old, &new).unwrap(), Some(vec![]));
        assert_eq!(read(&new.join(r"trash\held\a.pak")), "mod");
    }

    #[cfg(windows)]
    #[test]
    fn a_file_in_use_stays_listed_and_moves_at_a_later_start() {
        use std::os::windows::fs::OpenOptionsExt;
        let (_t, old, new) = dirs();
        put(&old.join(r"previews\busy.webp"), "busy");
        put(&old.join(r"previews\free.png"), "free");
        put(&old.join("repakxtra-state.json"), "settings");
        put(&old.join(r"preview-kit\python\python.exe"), "exe");
        put(&old.join(r"preview-kit\kit.json"), "{}");
        put(&old.join(r"trash\held\a.pak"), "mod");
        put(&old.join(r"trash\held\a.pak.from"), r"C:\mods\a.pak");
        let open = |p: &str| fs::OpenOptions::new().read(true).share_mode(0).open(old.join(p)).unwrap();
        let held = (open(r"previews\busy.webp"), open(r"preview-kit\python\python.exe"), open(r"trash\held\a.pak"));
        assert_eq!(move_between(&old, &new).unwrap(), Some(vec!["trash".to_string(), "preview-kit".to_string(), "previews".to_string()]));
        // what was free moved now, so the app runs on it, and a program folder or trash entry never moves in part
        assert_eq!(read(&new.join(r"previews\free.png")), "free");
        assert!(new.join("repakxtra-state.json").exists());
        assert!(!new.join("preview-kit").exists() && old.join(r"preview-kit\kit.json").exists());
        assert!(!new.join(r"trash\held").exists() && old.join(r"trash\held\a.pak.from").exists());
        drop(held);
        assert_eq!(move_between(&old, &new).unwrap(), Some(vec![]));
        assert_eq!(read(&new.join(r"previews\busy.webp")), "busy");
        assert!(new.join(r"preview-kit\python\python.exe").exists() && new.join(r"trash\held\a.pak").exists());
        assert!(!old.join("previews").exists() && !old.join("preview-kit").exists());
    }

    #[cfg(windows)]
    #[test]
    fn a_junction_is_moved_never_walked() {
        let (t, old, new) = dirs();
        let shared = t.path().join("shared-cache");
        put(&shared.join("keep.png"), "not ours to move");
        fs::create_dir_all(&old).unwrap();
        let made = crate::hidden_command("cmd").args(["/c", "mklink", "/J"]).arg(old.join("previews")).arg(&shared).output().unwrap();
        assert!(made.status.success());
        marker(&new, &["previews"]);
        put(&new.join(r"previews\x.png"), "made since"); // the target exists, so this is a merge
        assert_eq!(move_between(&old, &new).unwrap(), Some(vec![]));
        assert!(shared.join("keep.png").exists() && !new.join(r"previews\keep.png").exists());
    }

    #[cfg(windows)]
    #[test]
    fn the_swap_journal_keeps_its_trash_paths_until_the_trash_moved() {
        use std::os::windows::fs::OpenOptionsExt;
        let (_t, old, new) = dirs();
        let old_json = old.to_string_lossy().replace('\\', r"\\");
        put(&old.join(r"trash\swap\a.pak"), "mod");
        put(&old.join(r"trash\swap\a.pak.from"), r"C:\mods\a.pak");
        put(&old.join(r"trash\free\b.pak"), "mod");
        put(&old.join(r"trash\free\b.pak.from"), r"C:\mods\b.pak");
        put(&old.join(r"swap-journal\j.json"), &format!(r#"{{"trash": "{old_json}\\trash\\swap"}}"#));
        put(&old.join(r"swap-journal\k.json"), &format!(r#"{{"trash": "{old_json}\\trash\\free"}}"#));
        let held = fs::OpenOptions::new().read(true).share_mode(0).open(old.join(r"trash\swap\a.pak")).unwrap();
        assert_eq!(move_between(&old, &new).unwrap(), Some(vec!["trash".to_string(), "swap-journal".to_string()]));
        // the held entry's journal still names the old trash, where its files are; the other one follows its entry
        let new_json = new.to_string_lossy().replace('\\', r"\\");
        assert!(read(&new.join(r"swap-journal\j.json")).contains(&format!(r"{old_json}\\trash")));
        assert!(read(&new.join(r"swap-journal\k.json")).contains(&format!(r"{new_json}\\trash\\free")));
        drop(held);
        assert_eq!(move_between(&old, &new).unwrap(), Some(vec![]));
        assert!(read(&new.join(r"swap-journal\j.json")).contains(&format!(r"{new_json}\\trash\\swap")));
        assert!(new.join(r"trash\swap\a.pak").exists());
    }

    #[test]
    fn only_whole_folder_names_are_rewritten_in_any_case() {
        let (old, new) = (Path::new(r"C:\U\Roaming\Repak-X"), Path::new(r"C:\U\Roaming\repakxtra"));
        assert_eq!(moved_to(r"c:\u\roaming\repak-x\trash\E", old, new), Some(PathBuf::from(r"C:\U\Roaming\repakxtra\trash\E")));
        assert_eq!(moved_to(r"C:\U\Roaming\Repak-Xtra\trash", old, new), None);
        assert_eq!(moved_to(r"C:\mods\a.pak", old, new), None);
        let text = r#"{"a": "C:\\U\\Roaming\\Repak-X\\usmap\\m", "b": "C:\\U\\Roaming\\Repak-Xtra\\c", "c": "c:/u/roaming/repak-x/d", "d": "C:\\U\\ROAMING\\REPAK-X\\e"}"#;
        assert_eq!(rewrite(text, old, new), r#"{"a": "C:\\U\\Roaming\\repakxtra\\usmap\\m", "b": "C:\\U\\Roaming\\Repak-Xtra\\c", "c": "C:/U/Roaming/repakxtra/d", "d": "C:\\U\\Roaming\\repakxtra\\e"}"#);
    }

    // a write in place truncates first, so a reader that allows replacing but not writing tells it from a whole swap
    #[cfg(windows)]
    #[test]
    fn a_marker_is_swapped_in_whole_never_written_in_place() {
        use std::os::windows::fs::OpenOptionsExt;
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join(MARKER);
        fs::write(&p, "old").unwrap();
        let held = fs::OpenOptions::new().read(true).share_mode(0x1 | 0x4).open(&p).unwrap();
        write_atomic(&p, "new").unwrap();
        drop(held);
        assert_eq!(read(&p), "new");
        assert_eq!(fs::read_dir(t.path()).unwrap().count(), 1, "no temporary file left");
    }

    #[test]
    fn a_write_that_fails_midway_keeps_the_old_file_whole() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("repakxtra_live.txt");
        fs::write(&p, "1|off").unwrap();
        let half = replace_with(&p, |f| {
            io::Write::write_all(f, b"2|o")?;
            Err(io::Error::other("disk full"))
        });
        assert!(half.is_err());
        assert_eq!(read(&p), "1|off");
        assert_eq!(fs::read_dir(t.path()).unwrap().count(), 1, "no temporary file left");
        write_atomic(&p, "2|on").unwrap();
        assert_eq!(read(&p), "2|on");
    }

    // a poller holding the file without delete sharing for the whole call: the old text stays and the error lets the caller retry
    #[cfg(windows)]
    #[test]
    fn a_file_held_without_delete_sharing_keeps_its_old_text() {
        use std::os::windows::fs::OpenOptionsExt;
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("repakxtra_status.txt");
        fs::write(&p, "old").unwrap();
        let reading = fs::OpenOptions::new().read(true).share_mode(0x1).open(&p).unwrap();
        assert!(write_atomic(&p, "new").is_err());
        assert_eq!(read(&p), "old");
        drop(reading);
        write_atomic(&p, "new").unwrap();
        assert_eq!(read(&p), "new");
        assert_eq!(fs::read_dir(t.path()).unwrap().count(), 1, "no temporary file left");
    }
}
