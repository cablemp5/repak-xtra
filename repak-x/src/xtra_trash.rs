//! repakxtra: a deleted mod's files go to their own folder in app data, not under ~mods (the game loads subfolder paks), so Undo restores exactly them
//! Entries past a week go at start (after recovery), on a delete, and when Recently deleted opens, but never one a journaled change still names

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// held while a delete, restore or folder move moves files. None of them holds the settings meanwhile
pub(crate) static ONE_MOVE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const KEEP: Duration = Duration::from_secs(7 * 24 * 3600);

pub(crate) fn trash_dir() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join("repakxtra-test-trash"); // tests never touch the real one
    }
    crate::app_dir().join("trash")
}

/// Trash ids become folder names: letters, digits, hyphens and underscores only.
fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn move_file(from: &Path, to: &Path) -> io::Result<()> {
    move_file_if(from, to, true, &|| Ok(()))
}

/// across drives a move is copy then delete, with allowed asked again before the original goes; to only ever appears whole
pub(crate) fn move_file_if(from: &Path, to: &Path, same_drive: bool, allowed: &dyn Fn() -> io::Result<()>) -> io::Result<()> {
    if to.exists() {
        // a rename would replace it, also in an undo: a file that took the name meanwhile is never lost
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("{} is there again", to.display())));
    }
    if same_drive && crate::xtra_bundle::move_new(from, to).is_ok() { // repakxtra: never over a file that took the name since
        return Ok(());
    }
    let id = crate::xtra_galacta::id_before_copy(from);
    let was = crate::xtra_copy::stamp(from); // the file copied: only that one may go once the copy is whole
    let part = part_of(to);
    // the copy is whole on disk before it takes its name, and named before the original goes, so a power loss cannot leave half a file
    // A file already under the part's name is never touched, since it is not this run's
    crate::xtra_bundle::copy_new(from, &part)?;
    let copied = sync(&part).and_then(|()| allowed()).and_then(|()| name_copy(&part, to));
    if let Err(e) = copied {
        let _ = fs::remove_file(&part); // a partial copy is not data: the original is still there
        return Err(e);
    }
    // another file took the original's name while it copied: it is not the file copied, so it stays, and so does the copy
    if was.is_none() || crate::xtra_copy::stamp(from) != was {
        return Err(io::Error::other(format!("{} changed while it was copied, so it was kept. The copy made is at {}", from.display(), to.display())));
    }
    // the original is still in use: drop the copy, or it would sit in the trash forever with no record
    sync(to).and_then(|()| fs::remove_file(from)).map_err(|e| {
        let _ = fs::remove_file(to);
        e
    })?;
    crate::xtra_galacta::carry_owner(id, from, to); // a copy has a new file id: only once the move is made
    Ok(())
}

/// A read-only file cannot be opened for it: left to Windows.
fn sync(p: &Path) -> io::Result<()> {
    if fs::metadata(p)?.permissions().readonly() { Ok(()) } else { fs::File::options().write(true).open(p)?.sync_all() }
}

/// A deletion's record (`<name>.from`), never a deleted file whose own name ends so: that one has a record too.
fn is_record(p: &Path) -> bool {
    p.extension().is_some_and(|x| x == "from") && !Path::new(&format!("{}.from", p.display())).exists()
}

/// whether the trashed file is what was at home; an unreadable or unwritten record says nothing against it
pub(crate) fn was_at(file: &Path, home: &Path) -> bool {
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_lowercase());
    fs::read_to_string(format!("{}.from", file.display())).map_or(true, |from| name(Path::new(&from)) != name(home) || crate::xtra_bundle::same_name(Path::new(&from), home))
}

fn gone(p: &Path) -> bool {
    matches!(p.try_exists(), Ok(false))
}

/// deletions (and an old version's loose files) that a running change moves or deletes, each as often as it was noted
static BUSY: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// while it lives, no other change restores its deletion or deletes it for good: either would take half of a mod
#[derive(Debug)]
pub(crate) struct Busy(PathBuf);

/// those of `paths` no other change is busy with, asked and marked in one step, so they are the caller's until the marks drop
fn claim(paths: impl IntoIterator<Item = PathBuf>) -> Vec<Busy> {
    let mut all = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    let free: Vec<PathBuf> = paths.into_iter().filter(|p| !all.contains(p)).collect();
    all.extend_from_slice(&free);
    free.into_iter().map(Busy).collect()
}

/// marks a deletion this change reserved, which nobody else knows yet
pub(crate) fn busy(dir: &Path) -> Busy {
    BUSY.lock().unwrap_or_else(|e| e.into_inner()).push(dir.to_path_buf());
    Busy(dir.to_path_buf())
}

impl Drop for Busy {
    fn drop(&mut self) {
        let mut all = BUSY.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = all.iter().position(|d| *d == self.0) {
            all.swap_remove(i);
        }
    }
}

pub(crate) fn is_busy(dir: &Path) -> bool {
    BUSY.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|d| d == dir)
}

/// reserves one deletion's folder; a supplied id that already exists is an error before anything moves
pub fn reserve(id: Option<String>) -> Result<PathBuf, String> {
    reserve_in(&trash_dir(), id)
}

/// Looking for expired deletions reads every one's folder, and changing many mods reserves one after the other.
fn purge_due(last: &mut HashMap<PathBuf, Instant>, root: &Path, now: Instant) -> bool {
    let due = last.get(root).is_none_or(|at| now.saturating_duration_since(*at) >= Duration::from_secs(60));
    if due { last.insert(root.to_path_buf(), now); }
    due
}

/// `reserve` in the trash at `root`, whose expired deletions go first, looked for at most once a minute.
pub(crate) fn reserve_in(root: &Path, id: Option<String>) -> Result<PathBuf, String> {
    static LAST: LazyLock<Mutex<HashMap<PathBuf, Instant>>> = LazyLock::new(Default::default);
    if purge_due(&mut LAST.lock().unwrap_or_else(|e| e.into_inner()), root, Instant::now()) {
        purge_old(root);
    }
    take(root, id)
}

fn take(root: &Path, id: Option<String>) -> Result<PathBuf, String> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    if let Some(id) = &id {
        if !valid_id(id) {
            return Err(format!("Invalid trash id: {id}"));
        }
    }
    fs::create_dir_all(root).map_err(|e| e.to_string())?;
    loop {
        let name = id.clone().unwrap_or_else(|| {
            let t = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
            format!("{t}-{}", COUNTER.fetch_add(1, Ordering::Relaxed))
        });
        let dir = root.join(&name);
        match fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && id.is_none() => continue,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Err(format!("Trash id {name} is already used")),
            Err(e) => return Err(e.to_string()),
        }
    }
}

/// Drop-in replacement for fs::remove_file on mod files: moves `path` into the reserved folder.
pub fn discard(dir: &Path, path: &Path) -> io::Result<()> {
    discard_as(dir, path, path)
}

/// `discard` of a file that Restore puts at `home` instead: a work file that can be all there is of a mod.
pub(crate) fn discard_as(dir: &Path, path: &Path, home: &Path) -> io::Result<()> {
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?
        .to_string_lossy()
        .to_string();
    let to = dir.join(&name);
    let sidecar = dir.join(format!("{name}.from"));
    // before its record is written: that one would hide the record that has this name (is_record)
    if to.exists() {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("{} is already in the trash", to.display())));
    }
    // the .from record is written first and never overwritten, so trashed data always has a place to restore to
    let mut record = fs::OpenOptions::new().write(true).create_new(true).open(&sidecar)?;
    // a mod's is on the disk before its file moves: without it a power loss would leave a file that Restore cannot place
    let synced = |record: &fs::File| if crate::xtra_lock::is_mod_file(home) { record.sync_all() } else { Ok(()) };
    if let Err(e) = io::Write::write_all(&mut record, home.to_string_lossy().as_bytes()).and_then(|()| synced(&record)) {
        drop(record);
        let _ = fs::remove_file(&sidecar);
        return Err(e);
    }
    drop(record);
    // the mod's other files may be gone already, so the lock is asked by its library name; a readme goes with its folder
    let moved = move_file_if(path, &to, true, &|| if crate::xtra_lock::is_mod_file(path) { crate::xtra_lock::change_io(&[path]) } else { Ok(()) });
    if let Err(e) = moved {
        // An unused sidecar would block restoring the rest of this deletion (also of a file that is gone meanwhile)
        if !to.exists() {
            let _ = fs::remove_file(&sidecar);
        }
        return Err(e);
    }
    Ok(())
}

/// moves a discarded file back to its path and drops its record, when a replacement fails before the new files are in
pub fn put_back(dir: &Path, path: &Path) -> io::Result<()> {
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    move_file(&dir.join(&name), path)?;
    let _ = fs::remove_file(dir.join(format!("{name}.from")));
    Ok(())
}

/// Puts `files` back, main files last, and gives those that stay: all of a mod with one of `landed` in its place, so no two mods mix
pub(crate) fn put_set_back(dir: &Path, files: &[impl AsRef<Path>], landed: &[impl AsRef<Path>]) -> Vec<String> {
    use crate::xtra_bundle::{mod_base, mounts, same_name};
    let mut order: Vec<&Path> = files.iter().map(|p| p.as_ref()).collect();
    order.sort_by_key(|p| mounts(p));
    let mut stays: Vec<PathBuf> = landed.iter().map(|p| mod_base(p.as_ref())).collect();
    order.into_iter().filter(|p| {
        let of = mod_base(p);
        let stuck = stays.iter().any(|s| same_name(s, &of)) || put_back(dir, p).is_err();
        if stuck { stays.push(of) }
        stuck
    }).map(|p| p.display().to_string()).collect()
}

/// Where a plan's entry can be: where it says, in the trash of now, and in the one the data move left (a file of it in use).
pub(crate) fn places(entry: &Path) -> Vec<PathBuf> {
    let name = entry.file_name().unwrap_or_default();
    let mut all = vec![entry.to_path_buf(), trash_dir().join(name)];
    if !cfg!(test) {
        all.push(crate::xtra_datadir::old_dir().join("trash").join(name));
    }
    all
}

/// The deletion counts as made now: it has its KEEP from here on.
pub(crate) fn renew(dir: &Path) -> io::Result<()> {
    for e in fs::read_dir(dir)? {
        let p = e?.path();
        if is_record(&p) {
            fs::File::options().write(true).open(p)?.set_modified(SystemTime::now())?;
        }
    }
    Ok(())
}

/// `discard_as` into a deletion that an earlier try may have begun: a record it left without its file is written again.
pub(crate) fn set_aside(dir: &Path, path: &Path, home: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let name = file_name(path);
    match dir.join(&name).try_exists()? {
        false => { let _ = fs::remove_file(dir.join(format!("{name}.from"))); }
        true if crate::xtra_datadir::same_content(path, &dir.join(&name)) => return fs::remove_file(path), // copied there, then cut short
        true => {}
    }
    discard_as(dir, path, home)
}

/// discards all paths or none: the ones already moved go back, so a mod never ends half in Recently deleted
/// The error names the file that stopped it, and any that could not go back
pub fn discard_all(dir: &Path, paths: &[&Path]) -> Result<(), (PathBuf, io::Error)> {
    if let (Some(first), Err(e)) = (paths.first(), crate::xtra_lock::change_io(paths)) {
        abandon(dir);
        return Err((first.to_path_buf(), e));
    }
    let _busy = busy(dir);
    for (i, p) in paths.iter().enumerate() {
        if let Err(e) = discard(dir, p) {
            let stuck = put_set_back(dir, &paths[..i], &[] as &[&Path]);
            abandon(dir);
            let e = if stuck.is_empty() { e } else { io::Error::new(e.kind(), crate::xtra_lock::stayed(format!("{e}."), "Still in Recently deleted", &stuck)) };
            return Err((p.to_path_buf(), e));
        }
    }
    Ok(())
}

#[derive(serde::Serialize, Debug)]
pub struct DeletedFolder {
    /// its deletions, so the frontend's Undo can put the whole folder back (restore recreates the folders the files came from)
    pub ids: Vec<String>,
    /// why the folder itself is still there ("Skins stayed: 1 new file is in it")
    pub stayed: Option<String>,
}

/// a mod's subfolder files go to the trash one deletion per folder, so same-named files never collide, then the empty folders go, deepest first
/// Only files listed before the first move are touched, so a file that arrives meanwhile keeps its folder. A stop puts back what moved
pub fn discard_tree(folder: &Path) -> Result<DeletedFolder, String> {
    discard_tree_in(&trash_dir(), folder)
}

fn discard_tree_in(root: &Path, folder: &Path) -> Result<DeletedFolder, String> {
    if folder.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) {
        crate::xtra_lock::folder(folder)?;
        return remove_empty(folder).map(|()| DeletedFolder { ids: Vec::new(), stayed: None }) // the link, what it points at stays
            .map_err(|e| crate::xtra_ops::io(&e).unwrap_or_else(|| format!("{} could not be removed ({e}). Nothing was changed.", file_name(folder))));
    }
    let (mut dirs, mut links) = (Vec::new(), Vec::new());
    list_tree(folder, &mut dirs, &mut links)?;
    crate::xtra_lock::folder(folder)?; // every mod in it, before the first file moves
    crate::xtra_ops::all_free(&dirs.iter().flat_map(|d| d.1.clone()).collect::<Vec<_>>())?;
    let (mut ids, mut marks) = (Vec::new(), Vec::new()); // the marks go once every file is there, or back
    if let Err(e) = discard_listed(root, &dirs, &mut ids, &mut marks) {
        let stuck: Vec<String> = ids.iter().flat_map(|id| put_all_back(&root.join(id))).collect();
        return Err(if stuck.is_empty() { e } else { crate::xtra_lock::stayed(e, "Still in Recently deleted", &[crate::xtra_lock::names_of(&stuck)]) });
    }
    // a link goes itself, what it points at stays
    for l in &links {
        if l.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) {
            let _ = remove_empty(l).or_else(|_| fs::remove_file(l));
        }
    }
    let mut held = false;
    for (d, _) in dirs.iter().rev() {
        held |= remove_empty(d).is_err_and(|e| matches!(e.raw_os_error(), Some(32 | 33))); // never one with something in it
    }
    let stayed = folder.symlink_metadata().is_ok().then(|| {
        let left: Vec<_> = walkdir::WalkDir::new(folder).min_depth(1).into_iter().flatten().filter(|e| !links.iter().any(|l| l == e.path())).collect();
        let why = match left.iter().filter(|e| !e.file_type().is_dir()).count() {
            1 => "1 new file is in it".to_string(),
            n if n > 1 => format!("{n} new files are in it"),
            _ if left.iter().any(|e| !dirs.iter().any(|d| d.0 == e.path())) => "a new folder is in it".to_string(),
            _ if held => "another program is using it".to_string(),
            _ => "it could not be removed".to_string(),
        };
        format!("{} stayed: {why}", file_name(folder))
    });
    Ok(DeletedFolder { ids, stayed })
}

fn file_name(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// lists the folders with their files, each folder before the ones inside it, and its links
/// file_type does not follow links, so a junction or symlink is listed but never walked into: its target may lie outside ~mods
fn list_tree(folder: &Path, dirs: &mut Vec<(PathBuf, Vec<PathBuf>)>, links: &mut Vec<PathBuf>) -> Result<(), String> {
    let unread = |e: io::Error| format!("{} could not be read ({e}). Nothing was changed.", file_name(folder));
    let (mut files, mut subs) = (Vec::new(), Vec::new());
    for e in fs::read_dir(folder).map_err(unread)? {
        let e = e.map_err(unread)?;
        let t = e.file_type().map_err(unread)?;
        if t.is_file() { files.push(e.path()) } else if t.is_dir() { subs.push(e.path()) } else { links.push(e.path()) }
    }
    dirs.push((folder.to_path_buf(), files));
    subs.iter().try_for_each(|sub| list_tree(sub, dirs, links))
}

fn discard_listed(root: &Path, dirs: &[(PathBuf, Vec<PathBuf>)], ids: &mut Vec<String>, marks: &mut Vec<Busy>) -> Result<(), String> {
    for (folder, files) in dirs.iter().filter(|d| !d.1.is_empty()) {
        crate::xtra_lock::folder(folder)?; // and again before each folder's files
        let dir = reserve_in(root, None)?;
        ids.push(file_name(&dir));
        marks.push(busy(&dir));
        for f in files {
            discard(&dir, f).map_err(|e| {
                let refused = e.to_string(); // the lock's own words
                // a toast shows it: the file's name, never its whole path
                crate::xtra_ops::io(&e).unwrap_or_else(|| if crate::xtra_ops::tagged(&refused) { refused } else {
                    format!("{} could not move to Recently deleted{}. Nothing was changed.", file_name(f), e.raw_os_error().map_or(String::new(), |_| format!(" ({e})")))
                })
            })?;
        }
    }
    Ok(())
}

/// Undoes a whole deletion: every file back where its record says. Returns the ones that could not go.
fn put_all_back(dir: &Path) -> Vec<String> {
    let mut stuck = Vec::new();
    let records: Vec<PathBuf> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| is_record(p)).collect(); // told apart before one moves
    for sidecar in records {
        if let Err(e) = fs::read_to_string(&sidecar).and_then(|p| put_back(dir, Path::new(&p))) {
            log::warn!("{} stays in Recently deleted: {e}", sidecar.display());
            stuck.push(file_name(&sidecar.with_extension("")));
        }
    }
    release_if_empty(dir);
    stuck
}

/// removes a folder or link only when empty, including read-only ones, which Windows marks with a custom icon
fn remove_empty(d: &Path) -> io::Result<()> {
    fs::remove_dir(d).or_else(|e| {
        let mut p = fs::symlink_metadata(d)?.permissions();
        if !p.readonly() {
            return Err(e);
        }
        p.set_readonly(false);
        fs::set_permissions(d, p.clone())?;
        fs::remove_dir(d).inspect_err(|_| {
            p.set_readonly(true);
            let _ = fs::set_permissions(d, p); // it stays as it was
        })
    })
}

// A Replace reserves a folder for just the displaced mod and its companions.
const TAG_RECORD: &str = ".repakxtra-tags.json";

pub(crate) fn save_tags(dir: &Path, path: &Path, state: &crate::AppState) -> Result<(), String> {
    let record = serde_json::to_string(&(path, crate::xtra_tags::of(state, path))).map_err(|e| e.to_string())?;
    crate::xtra_datadir::write_atomic(&dir.join(TAG_RECORD), &record).map_err(|e| e.to_string())
}

pub(crate) fn drop_saved_tags(dir: &Path) {
    let _ = fs::remove_file(dir.join(TAG_RECORD));
}

/// Releases the folder of a delete that failed: with no file left in it, its tags record would hold the id and block a retry.
pub(crate) fn abandon(dir: &Path) {
    if fs::read_dir(dir).is_ok_and(|mut d| d.all(|e| e.is_ok_and(|e| e.file_name() == TAG_RECORD))) {
        drop_saved_tags(dir);
    }
    release_if_empty(dir);
}

/// Removes a reserved folder that ended up holding nothing (the delete failed or found no files).
pub fn release_if_empty(dir: &Path) {
    let _ = fs::remove_dir(dir); // only succeeds when empty
}

fn expired(path: &Path) -> bool {
    fs::metadata(path).and_then(|m| m.modified()).ok().map_or(false, too_old)
}

fn too_old(t: SystemTime) -> bool {
    SystemTime::now().duration_since(t).map_or(false, |age| age > KEEP)
}

/// when a deletion happened: its oldest .from record, else the folder's own time
fn deleted_at(dir: &Path) -> Option<SystemTime> {
    // (of a file that is there: anything else is no record of this deletion's time)
    let records = fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| is_record(p) && !gone(&p.with_extension("")));
    records.filter_map(|p| fs::metadata(p).and_then(|m| m.modified()).ok()).min()
        .or_else(|| fs::metadata(dir).and_then(|m| m.modified()).ok())
}

/// at start, after recovery, deletions past their keep time go even when nothing else is deleted
pub(crate) fn purge_expired() {
    purge_old(&trash_dir());
}

/// The trash entries a change that was cut short still needs (xtra_journal::needed): None when that cannot be told.
type Needed = Option<std::collections::HashSet<String>>;

/// Every entry no plan names, and nothing when a plan could not be read. Only what is claimed too can be deleted for good.
fn unneeded(root: &Path, needed: &Needed) -> Vec<PathBuf> {
    let Some(needed) = needed else { return Vec::new() };
    fs::read_dir(root).into_iter().flatten().flatten().filter(|e| !needed.contains(&e.file_name().to_string_lossy().to_lowercase())).map(|e| e.path()).collect()
}

/// What Settings > Storage, which empties the whole trash, can delete for good while it holds the marks.
pub(crate) fn clearable(root: &Path) -> (Vec<PathBuf>, Vec<Busy>) {
    let mine = claim(unneeded(root, &crate::xtra_journal::needed()));
    (mine.iter().map(|b| b.0.clone()).collect(), mine)
}

fn purge_old(root: &Path) {
    purge_in(root, crate::xtra_journal::needed());
}

pub(crate) fn purge_in(root: &Path, needed: Needed) {
    let old = |dir: &Path| deleted_at(dir).map_or(false, too_old);
    for path in unneeded(root, &needed) {
        if path.is_dir() {
            if old(&path) {
                claim([path]).iter().filter(|dir| old(&dir.0)).for_each(|dir| { let _ = fs::remove_dir_all(&dir.0); });
            }
        } else if path.extension().map_or(false, |x| x == "from") && expired(&path) {
            // older builds wrote the pair flat, without a folder per deletion
            let pair = claim([path.with_extension(""), path]);
            if pair.len() == 2 {
                pair.iter().for_each(|f| { let _ = fs::remove_file(&f.0); });
            }
        }
    }
}

/// one deletion for Recently deleted: its id, original location, total size, and deletion time in Unix seconds
#[derive(serde::Serialize, Debug)]
pub struct TrashedMod {
    id: String,
    paths: Vec<String>,
    size: u64,
    deleted: u64,
    expires: u64,
}

/// Every deletion still in the trash, newest first (expired ones go first, as on the next delete).
#[tauri::command]
pub async fn list_trashed_mods() -> Vec<TrashedMod> {
    // repakxtra: it deletes expired entries too: on a blocking thread, never on the async workers
    crate::blocking(|| {
        let root = trash_dir();
        purge_old(&root);
        adopt_flat(&root);
        Ok(list_in(&root))
    }).await.unwrap_or_default()
}

/// A mod's files share this: its name without the pak, container and on/off extensions.
fn mod_stem(name: &str) -> String {
    let mut s = name.to_string();
    while let Some(x) = [".bak_repak", ".pak_disabled", ".pak", ".utoc", ".ucas", ".sig"].iter().find(|x| s.to_lowercase().ends_with(*x)) {
        s.truncate(s.len() - x.len());
    }
    s
}

/// older flat name pairs move into one folder per mod, keeping their times so they still expire seven days after the delete
fn adopt_flat(root: &Path) {
    let mut by_mod: std::collections::BTreeMap<String, Vec<PathBuf>> = Default::default();
    for e in fs::read_dir(root).into_iter().flatten().flatten() {
        let sidecar = e.path();
        if sidecar.is_file() && sidecar.extension().map_or(false, |x| x == "from") && sidecar.with_extension("").is_file() {
            let name = sidecar.with_extension("").file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            by_mod.entry(mod_stem(&name)).or_default().push(sidecar);
        }
    }
    for (_, sidecars) in by_mod {
        // not while one of its files is being deleted for good
        let mine = claim(sidecars.iter().flat_map(|s| [s.with_extension(""), s.clone()]));
        if mine.len() < 2 * sidecars.len() {
            continue;
        }
        let Ok(dir) = reserve_in(root, None) else { continue };
        let _busy = busy(&dir);
        for sidecar in sidecars {
            let trashed = sidecar.with_extension("");
            let (Some(t), Some(s)) = (trashed.file_name(), sidecar.file_name()) else { continue };
            // the data first: a record never points at data that stayed behind
            if crate::xtra_bundle::move_new(&trashed, &dir.join(t)).is_ok() && crate::xtra_bundle::move_new(&sidecar, &dir.join(s)).is_err() {
                let _ = crate::xtra_bundle::move_new(&dir.join(t), &trashed);
            }
        }
        release_if_empty(&dir);
    }
}

fn list_in(root: &Path) -> Vec<TrashedMod> {
    let secs = |t: SystemTime| t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let mut out: Vec<TrashedMod> = fs::read_dir(root).into_iter().flatten().flatten().filter_map(|e| {
        let dir = e.path();
        let id = dir.file_name()?.to_string_lossy().to_string();
        if !dir.is_dir() || !valid_id(&id) {
            return None;
        }
        let mut paths = Vec::new();
        let mut size = 0;
        for f in fs::read_dir(&dir).ok()?.flatten() {
            let sidecar = f.path();
            if !is_record(&sidecar) {
                continue;
            }
            let Ok(original) = fs::read_to_string(&sidecar) else { continue };
            if original.trim_matches('\0').is_empty() && gone(&sidecar.with_extension("")) {
                continue;
            }
            size += fs::metadata(sidecar.with_extension("")).map_or(0, |m| m.len());
            paths.push(original);
        }
        if paths.is_empty() {
            return None;
        }
        // the .pak first (or a switched-off mod's .bak_repak / .pak_disabled): the mod is named after it
        let pak = |p: &str| [".pak", ".bak_repak", ".pak_disabled"].iter().any(|x| p.to_lowercase().ends_with(x));
        paths.sort_by_key(|p| (!pak(p), p.clone()));
        let deleted = deleted_at(&dir).map_or(0, secs);
        Some(TrashedMod { id, paths, size, deleted, expires: deleted + KEEP.as_secs() })
    }).collect();
    out.sort_by(|a, b| b.deleted.cmp(&a.deleted));
    out
}

/// Deletes the given deletions from the trash for good (they cannot be restored after this).
#[tauri::command]
pub async fn empty_trashed_mods(ids: Vec<String>) -> Result<usize, String> {
    crate::blocking(move || empty_in(&trash_dir(), &ids, crate::xtra_journal::needed)).await // repakxtra: off the async workers
}

/// `needed` is asked after the claim: a change that ended by then has no plan any more
fn empty_in(root: &Path, ids: &[String], needed: impl FnOnce() -> Needed) -> Result<usize, String> {
    if let Some(bad) = ids.iter().find(|id| !valid_id(id)) {
        return Err(format!("Invalid trash id: {bad}"));
    }
    let mine = claim(ids.iter().map(|id| root.join(id)));
    let busy = ids.len() - mine.len();
    let needed = needed();
    let (mut gone, mut kept, mut errors) = (0, busy, Vec::new());
    for dir in mine {
        let id = file_name(&dir.0);
        if needed.as_ref().is_none_or(|n| n.contains(&id.to_lowercase())) {
            kept += 1;
            continue;
        }
        match fs::remove_dir_all(&dir.0) {
            Ok(()) => gone += 1,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => errors.push(format!("{id}: {e}")),
        }
    }
    if !errors.is_empty() {
        return Err(format!("Could not delete {}", errors.join("; ")));
    }
    let (n, it) = if kept == 1 { ("1 deletion was".to_string(), "it") } else { (format!("{kept} deletions were"), "them") };
    match needed {
        _ if kept == 0 => Ok(gone),
        _ if busy > 0 => Err(format!("{n} kept. Another change is still working in Recently deleted. Try again in a moment.")),
        None => Err(format!("{n} kept. A change to mods that was cut short could need {it}, and it cannot be read now. Try again in a moment.")),
        Some(_) => Err(format!("{n} kept. A change to mods that was cut short needs {it}, and each start of the app tries to put {it} back.")),
    }
}

/// puts the given deletions back where they came from; not while Repak X is open or the game has one of them locked
#[tauri::command]
pub async fn restore_trashed_mods(ids: Vec<String>, mode: Option<String>, state: tauri::State<'_, std::sync::Arc<std::sync::Mutex<crate::AppState>>>) -> Result<usize, String> {
    // one delete or restore at a time, waited for, so a folder still copying to another drive cannot take restored files along
    // Every other mod change goes on beside it
    let _one = ONE_MOVE.lock().await;
    let _mutation = crate::xtra_mutation::edit()?;
    crate::xtra_identity::upstream_guard()?; // Undo moves files back into the mods folder: not while Repak X is open
    let state = state.inner().clone();
    crate::blocking(move || restore_with_tags(&trash_dir(), &ids, mode.as_deref(), Some(&state))).await // a copy from another drive takes a while
}

/// mode answers a name taken in the mods folder since the delete: replace sends the mod there to Recently deleted, keep_both restores it as Name (1)
/// Without a mode, a taken name is a collision error
#[cfg(test)]
pub(crate) fn restore_from(root: &Path, ids: &[String], mode: Option<&str>) -> Result<usize, String> {
    restore_with_tags(root, ids, mode, None)
}

fn restore_with_tags(root: &Path, ids: &[String], mode: Option<&str>, state: Option<&std::sync::Mutex<crate::AppState>>) -> Result<usize, String> {
    if let Some(bad) = ids.iter().find(|id| !valid_id(id)) {
        return Err(format!("Invalid trash id: {bad}"));
    }
    // every deletion's records are checked first, so a taken name stops the restore before any file moves. One restore at a time
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mine = claim(ids.iter().map(|id| root.join(id)));
    if mine.len() < ids.len() {
        return Err("Another change is still working in Recently deleted. Nothing was changed. Try again in a moment.".into());
    }
    let mut plans = Vec::new();
    // a deletion an earlier try restored before a later one was refused: the dialog's retry sends all of them again
    static RESTORED: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());
    for id in ids {
        let dir = root.join(id);
        if !dir.exists() && RESTORED.lock().unwrap_or_else(|e| e.into_inner()).contains(&dir) {
            continue;
        }
        let mut records: Vec<(PathBuf, PathBuf, PathBuf)> = Vec::new(); // (sidecar, trashed, original)
        let mut problem = None;
        // a record with no file means the delete was cut short or the file is lost; neither stops the rest from coming back
        let mut missing: Vec<(PathBuf, PathBuf)> = Vec::new();
        let mut unwritten: Vec<(PathBuf, PathBuf)> = Vec::new(); // (sidecar, trashed)
        match fs::read_dir(&dir) {
            Err(e) => problem = Some(format!("trash {id}: {e}")),
            Ok(entries) => {
                for entry in entries.flatten() {
                    let sidecar = entry.path();
                    if !is_record(&sidecar) {
                        continue;
                    }
                    let trashed = sidecar.with_extension("");
                    match fs::read_to_string(&sidecar) {
                        Ok(p) if trashed.is_file() && Path::new(&p).is_absolute() => records.push((sidecar, trashed, PathBuf::from(p))),
                        Ok(_) if trashed.is_file() => unwritten.push((sidecar, trashed)),
                        Ok(p) if matches!(trashed.try_exists(), Ok(false)) && Path::new(&p).is_absolute() => missing.push((sidecar, PathBuf::from(p))),
                        // a record with no path, of a file that never moved, says nothing and goes with its deletion. An empty file can look like one
                        Ok(p) if matches!(trashed.try_exists(), Ok(false)) && p.trim_matches('\0').is_empty() => {}
                        Ok(_) => problem = Some(format!("{} cannot be read in the trash", trashed.display())),
                        Err(e) => problem = Some(format!("{}: {e}", sidecar.display())),
                    }
                    if problem.is_some() {
                        break;
                    }
                }
            }
        }
        // a record a power loss left unwritten (a readme's is not synced): a deletion is one folder's files, the others say where
        let folders: std::collections::HashSet<PathBuf> = records.iter().map(|r| &r.2).chain(missing.iter().map(|m| &m.1)).filter_map(|o| Some(o.parent()?.to_path_buf())).collect();
        for (sidecar, trashed) in unwritten {
            match folders.iter().next().filter(|_| folders.len() == 1) {
                Some(folder) => { let home = folder.join(file_name(&trashed)); records.push((sidecar, trashed, home)) }
                None => problem = problem.or(Some(format!("Where {} was is not known. It stays in {}.", file_name(&trashed), dir.display()))),
            }
        }
        // a cut-short cross-drive delete leaves a copy in place, so a file counts as restored only when every container matches the .pak
        let same = |r: &(PathBuf, PathBuf, PathBuf)| crate::xtra_datadir::same_content(&r.1, &r.2);
        let of = |o: &Path| crate::xtra_bundle::mod_base(o).to_string_lossy().to_lowercase();
        // a main file under another name, with this deletion's containers, is another copy of it; without them it is a pair's other half, left alone
        let mains = |o: &Path| ["pak", "bak_repak", "pak_disabled", "pak.bak_repak"].map(|x| crate::xtra_bundle::companion(o, x));
        let others: std::collections::HashSet<String> = records.iter()
            .filter(|r| (r.2.exists() && !same(r)) || (crate::xtra_bundle::is_main(&r.2) && records.iter().any(|o| o.2.exists() && o.2 != r.2 && of(&o.2) == of(&r.2)) && mains(&r.2).iter().any(|m| m.exists() && !crate::xtra_bundle::same_name(m, &r.2))))
            .map(|r| of(&r.2)).collect();
        let never_left: Vec<_> = records.iter().filter(|r| r.2.exists() && !others.contains(&of(&r.2))).cloned().collect();
        records.retain(|r| !never_left.contains(r));
        missing.extend(never_left.into_iter().map(|(sidecar, _, original)| (sidecar, original)));
        // a file there counts as this deletion's own only when none of the mod's other names is taken (else it is another mod's)
        let another = |o: &Path| records.iter().any(|r| r.2.exists() && of(&r.2) == of(o));
        let lost: Vec<String> = missing.iter().filter(|(_, o)| !o.exists() || another(o)).map(|(_, o)| file_name(o)).collect();
        if !lost.is_empty() && (records.is_empty() || missing.iter().any(|(_, o)| another(o))) {
            problem = problem.or(Some(format!("Not in Recently deleted any more: {}. Nothing was changed.", crate::xtra_lock::names_of(&lost))));
        }
        let taken = records.iter().find(|(_, _, o)| problem.is_none() && o.exists()).map(|(_, _, o)| crate::xtra_dupes::bare_name(o));
        let saved = if state.is_some() && !dir.join(format!("{TAG_RECORD}.from")).exists() {
            match fs::read(dir.join(TAG_RECORD)) {
                Ok(bytes) => Some(serde_json::from_slice::<(PathBuf, Vec<String>)>(&bytes)
                    .map_err(|e| format!("Could not read the saved tags: {e}"))?),
                Err(e) if e.kind() == io::ErrorKind::NotFound => None,
                Err(e) => return Err(format!("Could not read the saved tags: {e}")),
            }
        } else { None };
        let saved = saved.and_then(|(path, tags)| records.iter().position(|r| crate::xtra_bundle::same_name(&r.2, &path))
            .map(|i| (i, tags)));
        plans.push((dir, records, problem, taken, missing, lost, saved));
    }
    // every mod that comes back, before any file moves (a retry then restores all of them)
    crate::xtra_lock::change(&plans.iter().flat_map(|p| mods_of(&p.1)).collect::<Vec<_>>())?;
    if mode.is_none() {
        if let Some(name) = plans.iter().find_map(|p| p.3.clone()) {
            return Err(crate::xtra_ops::collision(format!("A mod named {name} is in the mods folder again.")));
        }
    }
    let mut restored = 0;
    let mut errors = Vec::new();
    for (dir, mut records, problem, taken, missing, lost, saved) in plans {
        let mut aside = Vec::new();
        let problem = problem.or_else(|| match (&taken, mode) {
            (Some(_), Some(m)) => retarget(&mut records, m, &mut aside).err(),
            _ => None,
        // and again right before this deletion's files: refused, what it replaced goes back
        }).or_else(|| crate::xtra_lock::change(&mods_of(&records)).err());
        let back = |aside: Vec<crate::xtra_ops::Aside>, e: String| aside.into_iter().fold(e, |e, a| a.put_back(e));
        if let Some(p) = problem {
            errors.push(back(aside, p));
            continue;
        }
        if let Some(state) = state {
            let s = state.lock().unwrap();
            if let Err(e) = aside.iter().try_for_each(|a| a.save_tags(&s)) {
                return Err(back(aside, e));
            }
        }
        if let Err(e) = restore_whole(&records, true) {
            // what Replace moved aside goes back, unless part of the new one had to stay: never half of each
            errors.push(if !e.partly { back(aside, e.error) } else if aside.is_empty() { e.error }
                else { format!("{} The mod it replaces is in Settings > Recently deleted.", e.error) });
            continue;
        }
        if let Some(state) = state {
            let mut s = state.lock().unwrap();
            let mut changed = false;
            for p in aside.iter().filter_map(crate::xtra_ops::Aside::displaced_path) {
                if p.starts_with(&s.game_path) {
                    crate::xtra_tags::set(&mut s, p, vec![]);
                    changed = true;
                }
            }
            if let Some((i, tags)) = saved {
                if records[i].2.starts_with(&s.game_path) {
                    crate::xtra_tags::set(&mut s, &records[i].2, tags);
                    changed = true;
                }
            }
            if changed { crate::save_state(&s).map_err(|e| e.to_string())?; }
            if !dir.join(format!("{TAG_RECORD}.from")).exists() && !records.iter().any(|r| r.1 == dir.join(TAG_RECORD)) {
                drop_saved_tags(&dir);
            }
        }
        restored += records.len();
        for (sidecar, original) in missing {
            let copy = sidecar.with_extension("");
            if gone(&copy) || (crate::xtra_datadir::same_content(&copy, &original) && fs::remove_file(&copy).is_ok()) {
                let _ = fs::remove_file(sidecar);
            }
        }
        if !lost.is_empty() {
            errors.push(format!("Not in Recently deleted any more: {}.", crate::xtra_lock::names_of(&lost)));
        }
        release_if_empty(&dir);
        if !dir.exists() {
            RESTORED.lock().unwrap_or_else(|e| e.into_inner()).push(dir);
        }
    }
    match errors.as_slice() {
        [] => Ok(restored),
        // refused with nothing back yet: the shared dialog asks and tries all again. Else plainly what happened
        [e] if restored == 0 => Err(e.clone()),
        _ => {
            let e = errors.iter().map(|e| format!("{}.", e.trim_end_matches('.'))).collect::<Vec<_>>().join(" ");
            let files = if restored == 1 { "1 file".to_string() } else { format!("{restored} files") };
            Err(format!("Restored {files}. What went wrong: {}", crate::xtra_lock::plain(e).replace(" Nothing was changed.", "")))
        }
    }
}

/// A name beside `to` for a copy that is not whole yet, its own for each move. The start sweep knows its ending.
fn part_of(to: &Path) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    // short, whatever the file's own name is: a name that is nearly as long as Windows allows leaves no room for more
    to.with_file_name(format!(".repakxtra-{}-{n}.repakxtra-restoring", std::process::id()))
}

/// Gives a finished copy its name, never over a file that took it meanwhile (a rename would replace that one).
fn name_copy(part: &Path, to: &Path) -> io::Result<()> {
    match fs::hard_link(part, to) {
        Ok(()) => {
            let _ = fs::remove_file(part);
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists || to.exists() => Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("{} is there again", to.display()))),
        Err(_) => crate::xtra_bundle::move_new(part, to), // a drive without hard links: never over a file that took the name
    }
}

/// Where a deletion's mod files go. Anything else in it (a readme in a deleted folder) is no mod, the lock has no say in it.
fn mods_of(records: &[(PathBuf, PathBuf, PathBuf)]) -> Vec<PathBuf> {
    records.iter().map(|r| r.2.clone()).filter(|p| crate::xtra_lock::is_mod_file(p)).collect()
}

/// Why a deletion was not restored, and whether some of it stays in the library all the same (the game could have it).
#[derive(Debug)]
struct NotRestored {
    error: String,
    partly: bool,
}

/// puts a deletion back whole or not at all: cross-drive copies go first, the lock is asked again, then only same-folder renames remain, the .pak last
/// Each file's record goes as the file does, so after a crash part way the rest can still be restored
fn restore_whole(records: &[(PathBuf, PathBuf, PathBuf)], same_drive: bool) -> Result<(), NotRestored> {
    let mut order: Vec<&(PathBuf, PathBuf, PathBuf)> = records.iter().collect();
    order.sort_by_key(|r| crate::xtra_bundle::mounts(&r.2));
    // two files never land on one place (the copies below are kept by it)
    let mut places = std::collections::HashSet::new();
    if let Some(r) = records.iter().find(|r| !places.insert(r.2.to_string_lossy().to_lowercase())) {
        return Err(NotRestored { error: format!("Two files of this deletion would both land as {}.", r.2.display()), partly: false });
    }
    let mut made: Vec<PathBuf> = Vec::new(); // folders that were not there, deepest last
    let mut parts: std::collections::HashMap<&Path, PathBuf> = Default::default(); // by where it goes: its copy there
    let staged = order.iter().try_for_each(|(_, trashed, original)| {
        if let Some(parent) = original.parent() {
            let missing: Vec<PathBuf> = parent.ancestors().take_while(|a| !a.exists()).map(Path::to_path_buf).collect();
            made.extend(missing.into_iter().rev());
            let _ = fs::create_dir_all(parent); // its folder may have been deleted since
        }
        // a hard link works only on one drive: there a rename moves it at once, with no copy
        let p = part_of(original);
        if same_drive && fs::hard_link(trashed, &p).is_ok() {
            return fs::remove_file(&p).map_err(|e| format!("{}: {e}", p.display()));
        }
        // repakxtra: a new file only, never over one there (not this run's, so never removed either)
        crate::xtra_bundle::copy_new(trashed, &p).map_err(|e| format!("{}: {e}", original.display()))?;
        parts.insert(original, p.clone());
        sync(&p).map_err(|e| format!("{}: {e}", original.display()))
    });
    let clean = |keep_folders: bool| {
        parts.values().for_each(|p| { let _ = fs::remove_file(p); });
        if !keep_folders {
            made.iter().rev().for_each(|d| { let _ = fs::remove_dir(d); }); // only an empty one goes
        }
    };
    // a copied file's original leaves the trash after it, so one a program holds there stops the restore now
    // Otherwise it would stay behind as a deletion of a single file of the mod
    let free = || records.iter().filter(|r| parts.contains_key(r.2.as_path())).find(|r| crate::xtra_lock::is_open(&r.1))
        .map_or(Ok(()), |r| Err(crate::xtra_ops::locked(format!("{} is open in another program, so it cannot leave Recently deleted. Nothing was changed.", r.1.display()))));
    if let Err(error) = staged.and_then(|()| free()).and_then(|()| crate::xtra_lock::change(&mods_of(records))) {
        clean(false);
        return Err(NotRestored { error, partly: false });
    }
    // each record as it is, not where this restore puts the file (Keep both): what an undo writes back
    let text: std::collections::HashMap<&Path, Vec<u8>> = records.iter().filter_map(|r| Some((r.0.as_path(), fs::read(&r.0).ok()?))).collect();
    let mut done: Vec<&(PathBuf, PathBuf, PathBuf)> = Vec::new();
    for r in &order {
        let moved = match parts.get(r.2.as_path()) {
            // a copy has a new file id: its Galacta owner follows it once it is in place
            Some(part) => name_copy(part, &r.2).inspect(|()| crate::xtra_galacta::carry_owner(crate::xtra_galacta::id_before_copy(&r.1), &r.1, &r.2)),
            None if r.2.exists() => Err(io::Error::new(io::ErrorKind::AlreadyExists, "a file with this name is there again")),
            None => crate::xtra_bundle::move_new(&r.1, &r.2),
        };
        if let Err(e) = moved {
            // back to the trash, with its record, but never one the game could have by now: that one is out of the trash
            let mut stuck = Vec::new();
            for d in done.iter().rev() {
                let held = crate::xtra_lock::is_mod_file(&d.2) && crate::xtra_lock::change(&[&d.2]).is_err();
                let back = !held && if parts.contains_key(d.2.as_path()) { fs::remove_file(&d.2) } else { crate::xtra_bundle::move_new(&d.2, &d.1) }.is_ok();
                if back {
                    let _ = fs::write(&d.0, text.get(d.0.as_path()).cloned().unwrap_or_else(|| d.2.to_string_lossy().into_owned().into_bytes()));
                } else if fs::remove_file(&d.1).is_ok() || !d.1.exists() {
                    let _ = fs::remove_file(&d.0); // a copied one's original: the library has it
                }
                if !back {
                    stuck.push(d.2.display().to_string());
                }
            }
            clean(!stuck.is_empty());
            return Err(NotRestored { error: crate::xtra_lock::stayed(format!("{}: {e}.", r.2.display()), "These went back before it stopped", &stuck), partly: !stuck.is_empty() });
        }
        if !parts.contains_key(r.2.as_path()) {
            let _ = fs::remove_file(&r.0);
        }
        done.push(r);
    }
    // the copied ones: their originals leave the trash, each with its record. One that cannot stays listed, and is said
    let left: Vec<String> = order.iter().filter(|r| parts.contains_key(r.2.as_path())).filter(|r| {
        let _ = sync(&r.2); // its name too, when nothing reads it yet (its data is on the disk since the copy)
        let gone = fs::remove_file(&r.1).is_ok() || !r.1.exists();
        if gone {
            let _ = fs::remove_file(&r.0);
        }
        !gone
    }).map(|r| r.1.display().to_string()).collect();
    if left.is_empty() {
        return Ok(());
    }
    Err(NotRestored { error: format!("It was restored, but these copies could not be taken out of Recently deleted: {}.", left.join(", ")), partly: true })
}

/// a mod whose name is taken again gets one new place: replace moves the old mod aside, keep both finds a free name, and every file follows it
fn retarget(records: &mut [(PathBuf, PathBuf, PathBuf)], mode: &str, aside: &mut Vec<crate::xtra_ops::Aside>) -> Result<(), String> {
    let mut done: std::collections::HashMap<(PathBuf, String), String> = std::collections::HashMap::new();
    let own_name = |o: &Path| file_name(&crate::xtra_bundle::mod_base(o));
    let key = |o: &Path| (o.parent().map(Path::to_path_buf).unwrap_or_default(), own_name(o).to_lowercase());
    // where each mod of this deletion was: a name Keep both must not give another one of them
    let home: std::collections::HashMap<(PathBuf, String), String> = records.iter().filter(|r| crate::xtra_lock::is_mod_file(&r.2))
        .map(|r| (key(&r.2), own_name(&r.2))).collect();
    for i in 0..records.len() {
        let original = records[i].2.clone();
        // not a mod (a readme in a deleted folder): nothing of the library is in its way, it gets the next free name
        if !crate::xtra_lock::is_mod_file(&original) {
            // a name another file of this deletion goes to is taken too
            let low = |p: &Path| p.to_string_lossy().to_lowercase();
            let theirs: Vec<String> = records.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, r)| low(&r.2)).collect();
            let (stem, ext) = (original.file_stem().unwrap_or_default().to_string_lossy().into_owned(), original.extension().map(|x| format!(".{}", x.to_string_lossy())).unwrap_or_default());
            records[i].2 = std::iter::once(original.clone()).chain((1..).map(|n| original.with_file_name(format!("{stem} ({n}){ext}")))).find(|p| !p.exists() && !theirs.contains(&low(p))).unwrap_or(original);
            continue;
        }
        let k = key(&original);
        let name = file_name(&original);
        let stem_len = own_name(&original).len();
        let new_stem = match done.get(&k) {
            Some(s) => s.clone(),
            None => {
                let in_use = records.iter().any(|r| key(&r.2) == k && r.2.exists());
                // the other mods of this folder: where they were, and the names already given
                let planned: Vec<String> = home.iter().filter(|(h, _)| **h != k && h.0 == k.0).map(|(_, s)| s.clone())
                    .chain(done.iter().filter(|(h, _)| **h != k && h.0 == k.0).map(|(_, s)| s.clone())).collect();
                let placed = if in_use {
                    let (to, old) = crate::xtra_ops::place(&crate::xtra_bundle::main_of(&original), &records[i].1, Some(mode))?;
                    aside.push(old);
                    to
                } else { original.clone() };
                let s = own_name(&placed);
                let s = if in_use && mode == "keep_both" { crate::install_mod::install_mod_logic::free_name_beside(&k.0, &s, &planned) } else { s };
                done.insert(k, s.clone());
                s
            }
        };
        records[i].2 = original.with_file_name(format!("{new_stem}{}", &name[stem_len..]));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expired_entries_are_looked_for_once_for_many_deletes() {
        let (start, mut last) = (Instant::now(), HashMap::new());
        let due = [0, 1, 59, 60, 61, 120].map(|s| purge_due(&mut last, Path::new("a"), start + Duration::from_secs(s)));
        assert_eq!(due, [true, false, false, true, false, true]);
        assert!(purge_due(&mut last, Path::new("b"), start), "another trash is looked through for itself");
    }

    #[test]
    fn a_batch_of_updates_looks_for_expired_entries_once() {
        let (_, trash, base) = roots("batchpurge");
        let expired = || {
            let old = trash.join("old");
            put(&old.join("A.pak"), b"x");
            put(&old.join("A.pak.from"), b"C:/x/A.pak");
            fs::File::options().write(true).open(old.join("A.pak.from")).unwrap().set_modified(SystemTime::now() - KEEP - Duration::from_secs(60)).unwrap();
            old
        };
        let old = expired();
        reserve_in(&trash, None).unwrap();
        assert!(!old.exists(), "the first update of a batch clears what expired");
        let old = expired();
        (0..5).for_each(|_| drop(reserve_in(&trash, None).unwrap()));
        assert!(old.exists(), "the rest of the batch does not look again");
        let _ = fs::remove_dir_all(&base);
    }

    /// Unique temp root per test: (mods folder, trash root)
    fn roots(test: &str) -> (PathBuf, PathBuf, PathBuf) {
        let base = std::env::temp_dir().join(format!("repakx-trash-{test}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("mods")).unwrap();
        (base.join("mods"), base.join("trash"), base)
    }

    fn put(p: &Path, data: &[u8]) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, data).unwrap();
    }

    #[test]
    fn a_copy_across_drives_never_lands_on_or_removes_a_file_another_program_holds() {
        // its unfinished copy's name taken by another program right before the copy: the move fails, that file stays
        let d = tempfile::tempdir().unwrap();
        let (from, to) = (d.path().join("A_P.pak"), d.path().join("mods").join("A_P.pak"));
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::write(&from, "mine").unwrap();
        let taken = std::sync::Arc::new(std::sync::Mutex::new(None::<PathBuf>));
        let seen = taken.clone();
        crate::xtra_bundle::RACE.with(|r| *r.borrow_mut() = Some(Box::new(move |p: &Path| {
            if p.to_string_lossy().ends_with(".repakxtra-restoring") && !p.exists() {
                fs::write(p, "theirs").unwrap();
                *seen.lock().unwrap() = Some(p.to_path_buf());
            }
        })));
        let r = move_file_if(&from, &to, false, &|| Ok(()));
        crate::xtra_bundle::RACE.with(|r| *r.borrow_mut() = None);
        assert!(r.is_err());
        let part = taken.lock().unwrap().clone().expect("the copy went through copy_new");
        assert_eq!(fs::read_to_string(&part).unwrap(), "theirs", "never removed or written over");
        assert!(!to.exists() && fs::read_to_string(&from).unwrap() == "mine", "nothing moved");
    }

    #[test]
    fn a_file_put_back_never_lands_on_a_name_another_program_filled() {
        let d = tempfile::tempdir().unwrap();
        let (trash, mods) = (d.path().join("trash"), d.path().join("mods"));
        fs::create_dir_all(&trash).unwrap();
        fs::create_dir_all(&mods).unwrap();
        let f = mods.join("A_P.pak");
        fs::write(&f, "mine").unwrap();
        discard(&trash, &f).unwrap();
        let _race = crate::xtra_bundle::tests::Race::on(vec![(f.clone(), "came later")]);
        assert!(put_back(&trash, &f).is_err());
        assert_eq!(fs::read_to_string(&f).unwrap(), "came later", "never replaced");
        assert_eq!(fs::read_to_string(trash.join("A_P.pak")).unwrap(), "mine", "it stays in Recently deleted");
    }

    #[test]
    fn a_restore_from_another_drive_is_whole_or_nothing() {
        use crate::xtra_lock::test::*;
        let f = Fake::new(&["A_P.pak", "A_P.utoc", "A_P.ucas", "B_P.pak"]);
        let root = f.dir.path().join("trash");
        let before = f.tree();
        let dir = reserve_in(&root, None).unwrap();
        let names = ["A_P.pak", "A_P.utoc", "A_P.ucas"];
        f.state("unmounted|end");
        f.run(|| discard_all(&dir, &names.map(|n| f.p(n)).iter().map(|p| p.as_path()).collect::<Vec<_>>()).unwrap());
        let records = || names.map(|n| (dir.join(format!("{n}.from")), dir.join(n), f.p(n))).to_vec();
        let without = f.tree();
        for same_drive in [true, false] {
            // locked after the copies, before the first rename
            for state in [vec!["A_P"], vec!["Nowhere_P"]] {
                f.loaded(&state);
                f.run(|| assert!(restore_whole(&records(), same_drive).is_err()));
                assert_eq!(f.tree(), without, "no half copy stays");
            }
            f.state("unmounted|end");
            // a name that is taken by then stops all of it
            fs::write(f.p("A_P.pak"), "newer").unwrap();
            f.run(|| assert!(restore_whole(&records(), same_drive).is_err()));
            assert_eq!(fs::read(f.p("A_P.pak")).unwrap(), b"newer");
            fs::remove_file(f.p("A_P.pak")).unwrap();
            assert_eq!(f.tree(), without);
        }
        f.run(|| restore_whole(&records(), false).unwrap());
        assert_eq!(f.tree(), before);
        assert!(fs::read_dir(&dir).unwrap().count() == 0, "nothing left in the trash");
        // cut short after the first file: the rest of the deletion still restores
        let cut = reserve_in(&root, None).unwrap();
        f.run(|| discard_all(&cut, &names.map(|n| f.p(n)).iter().map(|p| p.as_path()).collect::<Vec<_>>()).unwrap());
        fs::rename(cut.join("A_P.utoc"), f.p("A_P.utoc")).unwrap();
        fs::remove_file(cut.join("A_P.utoc.from")).unwrap();
        let id = cut.file_name().unwrap().to_string_lossy().to_string();
        f.run(|| assert_eq!(restore_from(&root, &[id], None), Ok(2)));
        assert_eq!(f.tree(), before);
        // a readme in the deletion whose name is there again is the collision dialog's question, never the lock's
        let with_readme = reserve_in(&root, None).unwrap();
        put(&f.p("Sub/readme.txt"), b"old");
        put(&f.p("Sub/D_P.pak"), b"d");
        f.run(|| discard_all(&with_readme, &[&f.p("Sub/D_P.pak")]).unwrap());
        discard(&with_readme, &f.p("Sub/readme.txt")).unwrap();
        put(&f.p("Sub/readme.txt"), b"new");
        let id = with_readme.file_name().unwrap().to_string_lossy().to_string();
        f.run(|| assert!(restore_from(&root, &[id.clone()], None).unwrap_err().starts_with("[collision]")));
        for answer in ["keep_both", "replace"] {
            f.run(|| assert_eq!(restore_from(&root, &[id.clone()], Some(answer)), Ok(2)));
            assert_eq!((fs::read(f.p("Sub/readme.txt")).unwrap(), fs::read(f.p("Sub/readme (1).txt")).unwrap()), (b"new".to_vec(), b"old".to_vec()));
            // deleted again for the other answer
            fs::remove_file(f.p("Sub/readme (1).txt")).unwrap();
            fs::create_dir_all(&with_readme).unwrap();
            f.run(|| discard_all(&with_readme, &[&f.p("Sub/D_P.pak")]).unwrap());
            fs::write(with_readme.join("readme.txt"), "old").unwrap();
            fs::write(with_readme.join("readme.txt.from"), f.p("Sub/readme.txt").to_string_lossy().as_bytes()).unwrap();
        }
        let _ = fs::remove_dir_all(&with_readme);
        // two of its own files, the second with the name the first would get, in both orders of its records
        for order in [["readme.txt", "readme (1).txt"], ["readme (1).txt", "readme.txt"]] {
            let two = reserve_in(&root, None).unwrap();
            let mut records: Vec<_> = order.iter().map(|n| (two.join(format!("{n}.from")), two.join(n), f.p(&format!("Sub/{n}")))).collect();
            records.iter().for_each(|r| fs::write(&r.1, r.1.file_name().unwrap().to_string_lossy().as_bytes()).unwrap());
            retarget(&mut records, "keep_both", &mut Vec::new()).unwrap();
            f.run(|| restore_whole(&records, true).unwrap());
            for (n, text) in [("readme.txt", "new"), ("readme (1).txt", "readme (1).txt"), ("readme (2).txt", "readme.txt")] {
                assert_eq!(fs::read_to_string(f.p(&format!("Sub/{n}"))).unwrap(), text, "{order:?}");
            }
            fs::remove_file(f.p("Sub/readme (1).txt")).unwrap();
            fs::remove_file(f.p("Sub/readme (2).txt")).unwrap();
        }
        // two mods, the second with the name Keep both would give the first, in both orders, one or both names taken
        for (taken, names) in [(vec!["M_9999999_P"], ["M (2)", "M (1)"]), (vec!["M_9999999_P", "M (1)_9999999_P"], ["M (2)", "M (3)"])] {
            for flip in [false, true] {
                let two = reserve_in(&root, None).unwrap();
                for s in ["M_9999999_P", "M (1)_9999999_P"] {
                    ["pak", "utoc"].iter().for_each(|x| put(&f.p(&format!("Two/{s}.{x}")), s.as_bytes()));
                }
                let mut records: Vec<_> = ["M_9999999_P", "M (1)_9999999_P"].iter().flat_map(|s| ["pak", "utoc"].map(|x| format!("{s}.{x}")))
                    .map(|n| { discard(&two, &f.p(&format!("Two/{n}"))).unwrap(); (two.join(format!("{n}.from")), two.join(&n), f.p(&format!("Two/{n}"))) }).collect();
                if flip {
                    records.reverse();
                }
                taken.iter().for_each(|s| put(&f.p(&format!("Two/{s}.pak")), b"newer"));
                retarget(&mut records, "keep_both", &mut Vec::new()).unwrap();
                f.run(|| restore_whole(&records, true).unwrap());
                let mut got: Vec<String> = names.iter().map(|n| fs::read_to_string(f.p(&format!("Two/{n}_9999999_P.utoc"))).unwrap_or_else(|e| panic!("{taken:?} {flip} {n}: {e}"))).collect();
                got.sort();
                assert_eq!(got, ["M (1)_9999999_P", "M_9999999_P"], "{taken:?} {flip}");
                assert!(names.iter().all(|n| f.p(&format!("Two/{n}_9999999_P.pak")).exists()));
                fs::remove_dir_all(f.p("Two")).unwrap();
            }
        }
        fs::remove_dir_all(f.p("Sub")).unwrap();
        // its original in the trash is held: refused before anything lands, so no half deletion stays listed
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let d = reserve_in(&root, None).unwrap();
            f.run(|| discard_all(&d, &[&f.p("B_P.pak")]).unwrap());
            let held = fs::OpenOptions::new().read(true).share_mode(1).open(d.join("B_P.pak")).unwrap();
            let r = [(d.join("B_P.pak.from"), d.join("B_P.pak"), f.p("B_P.pak"))];
            let before_b = f.tree();
            f.run(|| assert!(restore_whole(&r, false).is_err_and(|e| !e.partly && e.error.starts_with("[locked]"))));
            assert!(f.tree() == before_b && d.join("B_P.pak.from").exists() && d.join("B_P.pak").exists());
            drop(held);
            f.run(|| restore_whole(&r, false).unwrap());
            assert!(f.p("B_P.pak").exists() && fs::read_dir(&d).unwrap().count() == 0);
            let _ = fs::remove_dir_all(&d);
        }
        // a name nearly as long as Windows allows, from the same drive and from another one
        for same_drive in [true, false] {
            let long = f.p(&format!("{}.pak", "x".repeat(235)));
            put(&long, b"long");
            let d = reserve_in(&root, None).unwrap();
            discard(&d, &long).unwrap();
            let n = long.file_name().unwrap().to_string_lossy().to_string();
            f.run(|| restore_whole(&[(d.join(format!("{n}.from")), d.join(&n), long.clone())], same_drive).unwrap());
            assert_eq!(fs::read(&long).unwrap(), b"long");
            fs::remove_file(&long).unwrap();
        }
        // a copy never takes the name of a file that came meanwhile
        let (part, taken) = (f.dir.path().join("part"), f.dir.path().join("taken"));
        fs::write(&part, "old").unwrap();
        fs::write(&taken, "newer").unwrap();
        assert!(name_copy(&part, &taken).is_err());
        assert_eq!(fs::read(&taken).unwrap(), b"newer");
        // a refused restore of a whole folder leaves no empty folder
        let sub = f.p("New").join("Deep");
        let r = vec![(root.join("x.from"), f.p("B_P.pak"), sub.join("B_P.pak"))];
        f.state("");
        f.run(|| assert!(restore_whole(&r, true).is_err_and(|e| !e.partly)));
        assert!(!f.p("New").exists());
        f.state("unmounted|end");
        // an undo never replaces what took the name
        let again = reserve_in(&root, None).unwrap();
        f.run(|| discard_all(&again, &[&f.p("B_P.pak")]).unwrap());
        fs::write(f.p("B_P.pak"), "newer").unwrap();
        assert!(put_back(&again, &f.p("B_P.pak")).is_err());
        assert_eq!(fs::read(f.p("B_P.pak")).unwrap(), b"newer");
    }

    #[cfg(windows)]
    #[test]
    fn a_mod_a_replace_still_moves_here_is_neither_restored_nor_emptied() {
        use std::{cell::Cell, rc::Rc};
        let d = tempfile::tempdir().unwrap();
        let p = |n: &str| d.path().join(n);
        let old = ["B_P.pak", "B_P.utoc", "B_P.ucas"];
        old.iter().chain(&["A_P.pak"]).for_each(|n| put(&p(n), n.as_bytes()));
        let refused = |entry: &Path| {
            let ids = [file_name(entry)];
            for said in [restore_from(&trash_dir(), &ids, None), empty_in(&trash_dir(), &ids, || Some(Default::default()))] {
                assert!(said.as_ref().is_err_and(|e| e.contains("Try again in a moment")), "{said:?}");
            }
            assert!(claim([entry.to_path_buf()]).is_empty(), "Storage and the expiry leave it too");
        };
        let asked = Rc::new(Cell::new(0));
        let a = asked.clone();
        crate::xtra_bundle::RACE.set(Some(Box::new(move |to: &Path| if to.extension().is_some_and(|x| x == "ucas") {
            let entry = to.parent().unwrap();
            assert!(entry.join("B_P.pak").exists() && entry.join("B_P.utoc").exists(), "the .ucas is the last one here");
            refused(entry);
            a.set(a.get() + 1);
        })));
        let (_, aside) = crate::xtra_ops::place(&p("B_P.pak"), &p("A_P.pak"), Some("replace")).unwrap();
        crate::xtra_bundle::RACE.set(None);
        assert_eq!(asked.get(), 1);
        let entry = fs::read_dir(trash_dir()).unwrap().map(|e| e.unwrap().path()).find(|e| fs::read_to_string(e.join("B_P.ucas.from")).is_ok_and(|f| Path::new(&f) == p("B_P.ucas"))).unwrap();
        refused(&entry); // the new mod has yet to take the name
        drop(aside);
        assert_eq!(restore_from(&trash_dir(), &[file_name(&entry)], None).unwrap(), 3);
        assert!(old.iter().all(|n| fs::read_to_string(p(n)).unwrap() == *n) && !entry.exists());
    }

    #[test]
    fn what_a_restore_is_moving_is_never_emptied() {
        let d = tempfile::tempdir().unwrap();
        let (root, home) = (d.path().join("trash"), d.path().join("mods/A_P.pak"));
        put(&home, b"a");
        let dir = reserve_in(&root, None).unwrap();
        discard(&dir, &home).unwrap();
        let ids = [file_name(&dir)];
        let (trash, id) = (root.clone(), ids.clone());
        crate::xtra_bundle::RACE.set(Some(Box::new(move |_| assert!(empty_in(&trash, &id, || Some(Default::default())).is_err()))));
        assert_eq!(restore_from(&root, &ids, None).unwrap(), 1);
        crate::xtra_bundle::RACE.set(None);
        assert!(home.exists() && !dir.exists());
    }

    #[test]
    fn what_empty_is_deleting_is_never_restored() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("trash");
        let ids = ["A_P.pak", "B_P.pak"].map(|n| {
            let home = d.path().join("mods").join(n);
            put(&home, n.as_bytes());
            let dir = reserve_in(&root, None).unwrap();
            discard(&dir, &home).unwrap();
            file_name(&dir)
        });
        // Undo pressed on the last one while Empty is at the first
        let gone = empty_in(&root, &ids, || {
            let said = restore_from(&root, &ids[1..], None);
            assert!(said.as_ref().is_err_and(|e| e.contains("Try again in a moment")), "{said:?}");
            Some(Default::default())
        });
        assert_eq!(gone.unwrap(), 2);
        assert!(!d.path().join("mods/B_P.pak").exists() && list_in(&root).is_empty());
        assert!(BUSY.lock().unwrap().iter().all(|p| !p.starts_with(&root)), "every mark is gone");
    }

    #[test]
    fn what_a_restore_had_to_leave_never_blocks_the_rest() {
        use crate::xtra_lock::test::*;
        use std::os::windows::fs::OpenOptionsExt;
        let f = Fake::new(&["A_P.pak", "A_P.ucas", "readme.txt"]);
        let root = f.dir.path().join("trash");
        let dir = reserve_in(&root, None).unwrap();
        let names = ["readme.txt", "A_P.ucas", "A_P.pak"];
        let before = f.tree();
        names.iter().for_each(|n| discard(&dir, &f.p(n)).unwrap());
        let records: Vec<_> = names.iter().map(|n| (dir.join(format!("{n}.from")), dir.join(n), f.p(n))).collect();
        let id = dir.file_name().unwrap().to_string_lossy().to_string();
        // held without share-delete: the link works, the rename does not. Everything else goes back to the trash
        let held = fs::OpenOptions::new().read(true).share_mode(1).open(dir.join("A_P.pak")).unwrap();
        f.state("unmounted|end");
        f.run(|| assert!(restore_whole(&records, true).is_err_and(|e| !e.partly)));
        assert!(f.tree().is_empty());
        // the game starts in between: what went in stays, is named, and the rest can still be restored
        with(vec![Game::default(), Game { galacta_mode: false, ..f.game.clone() }], || {
            let e = restore_whole(&records, true).err().unwrap();
            assert!(e.partly && e.error.contains("A_P.ucas") && !e.error.contains("Nothing was changed"), "{}", e.error);
        });
        // Keep both: the names this restore picked are not what the records say after an undo
        let more = reserve_in(&root, None).unwrap();
        put(&f.p("C_P.utoc"), b"c");
        put(&f.p("C_P.pak"), b"c");
        ["C_P.utoc", "C_P.pak"].iter().for_each(|n| discard(&more, &f.p(n)).unwrap());
        let held_c = fs::OpenOptions::new().read(true).share_mode(1).open(more.join("C_P.pak")).unwrap();
        let renamed: Vec<_> = ["utoc", "pak"].iter().map(|x| (more.join(format!("C_P.{x}.from")), more.join(format!("C_P.{x}")), f.p(&format!("C (1)_P.{x}")))).collect();
        f.state("unmounted|end");
        f.run(|| assert!(restore_whole(&renamed, true).is_err_and(|e| !e.partly)));
        assert_eq!(fs::read_to_string(more.join("C_P.utoc.from")).unwrap(), f.p("C_P.utoc").to_string_lossy());
        drop(held_c);
        let _ = fs::remove_dir_all(&more);
        drop(held);
        assert_eq!(restore_from(&root, &[id], None), Ok(2), "the .pak and the readme, which went back to the trash");
        assert_eq!(f.tree(), before);
    }

    #[test]
    fn a_move_to_another_drive_asks_again_before_the_file_goes() {
        let (mods, root, base) = roots("other-drive");
        fs::create_dir_all(&root).unwrap();
        let (from, to) = (mods.join("A.ucas"), root.join("A.ucas"));
        put(&from, b"big");
        let no = || Err(io::Error::other("[loaded] The game has A loaded. Nothing was changed."));
        assert!(move_file_if(&from, &to, false, &no).is_err());
        assert_eq!((fs::read(&from).unwrap(), fs::read_dir(&root).unwrap().count()), (b"big".to_vec(), 0), "the copy goes, the mod stays");
        move_file_if(&from, &to, false, &|| Ok(())).unwrap();
        assert!(!from.exists() && fs::read(&to).unwrap() == b"big" && fs::read_dir(&root).unwrap().count() == 1);
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn a_move_to_another_drive_never_deletes_a_file_that_took_the_name_while_it_copied() {
        let (mods, root, base) = roots("other-drive-swap");
        fs::create_dir_all(&root).unwrap();
        let (from, to) = (mods.join("A.pak"), root.join("A.pak"));
        put(&from, b"old");
        // the copy is whole, then a new file takes the original's name before the delete
        let swap = || {
            fs::remove_file(&from)?;
            fs::write(&from, b"new version")
        };
        let e = move_file_if(&from, &to, false, &swap).unwrap_err();
        assert_eq!(fs::read(&from).unwrap(), b"new version", "the file that took the name stays");
        assert_eq!(fs::read(&to).unwrap(), b"old", "and so does the copy");
        assert!(e.to_string().contains(&to.display().to_string()), "and the error says where the copy is: {e}");
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn a_loaded_mod_is_neither_deleted_nor_restored() {
        use crate::xtra_lock::test::*;
        let f = Fake::new(&["A_P.pak", "A_P.utoc", "Sub/B_P.pak", "Sub/Deep/C_P.pak", "Sub/Deep/C_P.ucas"]);
        let root = f.dir.path().join("trash");
        let before = f.tree();
        f.loaded(&["A_P"]);
        f.run(|| {
            let dir = reserve_in(&root, None).unwrap();
            assert!(discard_all(&dir, &[&f.p("A_P.utoc")]).unwrap_err().1.to_string().contains("[loaded]"));
            assert!(!dir.exists(), "the empty deletion is released");
        });
        // a folder: refused whole when a mod deep in it is loaded, and nothing is left half gone
        f.loaded(&["Sub/Deep/C_P"]);
        f.run(|| assert!(discard_tree(&f.p("Sub")).unwrap_err().contains("[loaded]")));
        assert_eq!(f.tree(), before);
        // pressed after the first folder's files went: they come back
        pressed_after(&f, 2, &["Sub/Deep/C_P"], || assert!(discard_tree_in(&root, &f.p("Sub")).unwrap_err().starts_with("[loaded]")));
        assert_eq!(f.tree(), before);

        // restoring: two deletions, the second one's mod is loaded
        f.state("unmounted|end");
        let gone = |files: &[&str]| f.run(|| {
            let dir = reserve_in(&root, None).unwrap();
            discard_all(&dir, &files.iter().map(|n| f.p(n)).collect::<Vec<_>>().iter().map(|p| p.as_path()).collect::<Vec<_>>()).unwrap();
            dir.file_name().unwrap().to_string_lossy().to_string()
        });
        let ids = vec![gone(&["Sub/B_P.pak"]), gone(&["A_P.pak", "A_P.utoc"])];
        let without = f.tree();
        f.state("");
        f.run(|| assert!(restore_from(&root, &ids, None).unwrap_err().contains("[game_running]")));
        assert_eq!(f.tree(), without, "nothing came back");
        // a name taken again by a mod that is loaded by now: Replace moves nothing
        std::fs::write(f.p("A_P.pak"), "newer").unwrap();
        let with_newer = f.tree();
        f.loaded(&["A_P"]);
        f.run(|| assert!(restore_from(&root, &ids, Some("replace")).unwrap_err().contains("[loaded]")));
        assert_eq!(f.tree(), with_newer);
        std::fs::remove_file(f.p("A_P.pak")).unwrap();
        f.state("unmounted|end");
        f.run(|| assert_eq!(restore_from(&root, &ids, None), Ok(3)));
        assert_eq!(f.tree(), before);
    }

    #[cfg(windows)]
    #[test]
    fn discard_all_puts_every_file_back_when_one_is_held() {
        use std::os::windows::fs::OpenOptionsExt;
        let (mods, root, base) = roots("all-or-none");
        let files: Vec<PathBuf> = ["M.pak", "M.utoc", "M.ucas"].iter().map(|f| mods.join(f)).collect();
        for f in &files {
            put(f, f.file_name().unwrap().to_string_lossy().as_bytes());
        }
        let dir = reserve_in(&root, Some("retry-1".into())).unwrap();
        save_tags(&dir, &files[0], &crate::AppState::default()).unwrap();
        let held = fs::OpenOptions::new().read(true).share_mode(0).open(&files[2]).unwrap();
        let r = discard_all(&dir, &files.iter().map(|p| p.as_path()).collect::<Vec<_>>());
        drop(held);
        assert_eq!(r.unwrap_err().0, files[2]);
        for f in &files {
            assert_eq!(fs::read(f).unwrap(), f.file_name().unwrap().to_string_lossy().as_bytes());
        }
        assert!(!dir.exists(), "the empty deletion is released");
        assert!(discard_all(&reserve_in(&root, Some("retry-1".into())).unwrap(), &files.iter().map(|p| p.as_path()).collect::<Vec<_>>()).is_ok());
        assert!(files.iter().all(|f| !f.exists()));
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn older_flat_deletions_list_as_one_mod_each() {
        let (mods, root, base) = roots("adopt");
        fs::create_dir_all(&root).unwrap();
        for f in ["Old_9999999_P.bak_repak", "Old_9999999_P.ucas", "Old_9999999_P.utoc", "Other.pak"] {
            put(&root.join(f), b"abc");
            put(&root.join(format!("{f}.from")), mods.join(f).to_string_lossy().as_bytes());
        }
        put(&root.join("Stray.pak"), b"x"); // data without a record is left alone
        let when = fs::metadata(root.join("Old_9999999_P.ucas.from")).unwrap().modified().unwrap();
        let free = |root: &Path| claim(unneeded(root, &Some(Default::default()))); // as Storage takes them
        let clearing = free(&root);
        adopt_flat(&root);
        assert!(list_in(&root).is_empty(), "Storage is deleting them");
        drop(clearing);
        let trash = root.clone();
        crate::xtra_bundle::RACE.set(Some(Box::new(move |to: &Path| {
            let (dir, of) = (to.parent().unwrap(), |p: &Path| mod_stem(&file_name(p)));
            let taken = free(&trash);
            assert!(!taken.iter().any(|p| p.0 == dir || of(&p.0) == of(to)), "half of it could go: {taken:?}");
        })));
        adopt_flat(&root);
        crate::xtra_bundle::RACE.set(None);
        let list = list_in(&root);
        assert_eq!(list.len(), 2, "{list:?}");
        let old = list.iter().find(|t| t.paths.len() == 3).expect("the three files of Old are one deletion");
        assert!(old.paths[0].ends_with("Old_9999999_P.bak_repak"), "{:?}", old.paths);
        assert_eq!(old.size, 9);
        let secs = when.duration_since(UNIX_EPOCH).unwrap().as_secs();
        assert!(old.deleted.abs_diff(secs) <= 2, "the deletion keeps its time");
        assert!(root.join("Stray.pak").exists() && !root.join("Old_9999999_P.ucas").exists());
        assert_eq!(mod_stem("A.b_9999999_P.pak.bak_repak"), "A.b_9999999_P");
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn folder_delete_trashes_every_file_and_restores() {
        let (mods, root, base) = roots("tree");
        put(&mods.join("Hulk/A_9999999_P.pak"), b"1");
        put(&mods.join("Hulk/Old/A_9999999_P.pak"), b"22"); // same name in a subfolder
        let DeletedFolder { ids, stayed } = discard_tree_in(&root, &mods.join("Hulk")).unwrap();
        assert!(stayed.is_none() && !mods.join("Hulk").exists());
        let list = list_in(&root);
        assert_eq!(list.len(), 2, "one deletion per folder: {list:?}");
        assert_eq!(ids.len(), 2, "every deletion's id comes back for Undo");
        restore_from(&root, &ids, None).unwrap();
        assert_eq!(fs::read(mods.join("Hulk/Old/A_9999999_P.pak")).unwrap(), b"22", "restored into the folder it was deleted from");
        assert!(mods.join("Hulk/A_9999999_P.pak").exists());
        let _ = fs::remove_dir_all(base);
    }

    #[cfg(windows)]
    #[test]
    fn folder_delete_never_follows_a_junction() {
        let (mods, root, base) = roots("junction");
        put(&base.join("outside/Keep.pak"), b"k");
        put(&mods.join("Hulk/A.pak"), b"a");
        let made = crate::hidden_command("cmd").args(["/C", "mklink", "/J"]).arg(mods.join("Hulk").join("link")).arg(base.join("outside")).output().unwrap();
        assert!(made.status.success(), "mklink /J failed");
        assert_eq!(discard_tree_in(&root, &mods.join("Hulk")).unwrap().stayed, None);
        assert!(!mods.join("Hulk").exists(), "the link itself goes");
        assert!(base.join("outside/Keep.pak").exists(), "the junction's target is outside the folder and stays");
        assert_eq!(list_in(&root).len(), 1);
        // the folder itself a link to another mods folder: only the link goes
        put(&mods.join("Thor/B.pak"), b"b");
        let made = crate::hidden_command("cmd").args(["/C", "mklink", "/J"]).arg(mods.join("Alias")).arg(mods.join("Thor")).output().unwrap();
        assert!(made.status.success(), "mklink /J failed");
        let d = discard_tree_in(&root, &mods.join("Alias")).unwrap();
        assert!(d.ids.is_empty() && d.stayed.is_none() && mods.join("Alias").symlink_metadata().is_err());
        assert!(mods.join("Thor/B.pak").exists() && list_in(&root).len() == 1);
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn a_folder_delete_never_takes_a_file_it_did_not_list() {
        use crate::xtra_lock::test::before_check;
        let (mods, root, base) = roots("arrived");
        let hulk = mods.join("Hulk");
        for (arrive, says) in [(vec!["Old/Deep/New_P.pak"], "Hulk stayed: 1 new file is in it"), (vec!["New_P.pak", "Other/New_P.ucas"], "Hulk stayed: 2 new files are in it")] {
            for f in ["A_P.pak", "Old/B_P.pak", "Old/Deep/C_P.pak", "Empty/x"] {
                put(&hulk.join(f), f.as_bytes());
            }
            fs::remove_file(hulk.join("Empty/x")).unwrap();
            // copied in by another program once everything is listed, right before the first folder's files move
            let (at, files) = (hulk.clone(), arrive.clone());
            let d = before_check(2, move || files.iter().for_each(|f| put(&at.join(f), b"arrived")), || discard_tree_in(&root, &hulk)).unwrap();
            assert_eq!((d.stayed.as_deref(), d.ids.len()), (Some(says), 3));
            arrive.iter().for_each(|f| assert_eq!(fs::read(hulk.join(f)).unwrap(), b"arrived"));
            assert!(!hulk.join("Empty").exists() && !hulk.join("A_P.pak").exists(), "the rest of it went");
            assert_eq!(restore_from(&root, &d.ids, None).unwrap(), 3, "and Undo has it");
            assert_eq!(fs::read(hulk.join("Old/Deep/C_P.pak")).unwrap(), b"Old/Deep/C_P.pak");
            fs::remove_dir_all(&hulk).unwrap();
        }
        put(&hulk.join("A_P.pak"), b"a");
        let at = hulk.join("New");
        let d = before_check(2, move || fs::create_dir(&at).unwrap(), || discard_tree_in(&root, &hulk)).unwrap();
        assert_eq!(d.stayed.as_deref(), Some("Hulk stayed: a new folder is in it"));
        let _ = fs::remove_dir_all(base);
    }

    #[cfg(windows)]
    #[test]
    fn a_folder_another_program_has_open_stays_and_undo_still_works() {
        use std::os::windows::fs::OpenOptionsExt;
        let (mods, root, base) = roots("openfolder");
        let hulk = mods.join("Hulk");
        put(&hulk.join("A_P.pak"), b"a");
        for open in [hulk.clone(), hulk.join("Sub")] {
            fs::create_dir_all(hulk.join("Sub")).unwrap();
            let held = fs::OpenOptions::new().read(true).share_mode(3).custom_flags(0x0200_0000).open(&open).unwrap();
            let d = discard_tree_in(&root, &hulk).unwrap();
            drop(held);
            assert_eq!((d.stayed.as_deref(), d.ids.len()), (Some("Hulk stayed: another program is using it"), 1));
            assert_eq!(restore_from(&root, &d.ids, None).unwrap(), 1);
        }
        let _ = fs::remove_dir_all(base);
    }

    #[cfg(windows)]
    #[test]
    fn a_folder_delete_that_fails_puts_everything_back() {
        use crate::xtra_lock::test::before_check;
        use std::os::windows::fs::OpenOptionsExt;
        let (mods, root, base) = roots("heldtree");
        let hulk = mods.join("Hulk");
        let files = ["A_P.pak", "B_P.pak", "Sub/Held_P.pak", "Sub/readme.txt"];
        let as_before = || files.iter().all(|f| fs::read(hulk.join(f)).is_ok_and(|b| b == f.as_bytes()));
        let nothing_in_trash = || fs::read_dir(&root).map_or(true, |mut l| l.next().is_none());
        files.iter().for_each(|f| put(&hulk.join(f), f.as_bytes()));
        // Empty pressed as each file goes back: it keeps all of them
        let back = std::rc::Rc::new(std::cell::Cell::new(0));
        let (b, trash, home) = (back.clone(), root.clone(), hulk.clone());
        crate::xtra_bundle::RACE.set(Some(Box::new(move |to: &Path| if to.starts_with(&home) {
            let ids: Vec<String> = fs::read_dir(&trash).unwrap().map(|e| file_name(&e.unwrap().path())).collect();
            let said = empty_in(&trash, &ids, || Some(Default::default()));
            assert!(said.as_ref().is_err_and(|e| e.contains("Try again in a moment")), "{said:?}");
            b.set(b.get() + 1);
        })));
        // shared for writing too, so it looks free and only its rename fails, and not shared at all (no file moves then)
        for share in [3, 0] {
            let held = fs::OpenOptions::new().read(true).share_mode(share).open(hulk.join("Sub/Held_P.pak")).unwrap();
            let e = discard_tree_in(&root, &hulk).unwrap_err();
            drop(held);
            assert!(crate::xtra_ops::tagged(&e) && !e.contains("heldtree"), "{e}"); // in use by a program, or by a game that runs
            assert!(as_before() && nothing_in_trash(), "no half deletion stays in the trash");
        }
        crate::xtra_bundle::RACE.set(None);
        assert_eq!(back.get(), 2);
        // any other failure too: a file that is gone by the time it is its turn
        let held = hulk.join("Sub/Held_P.pak");
        let e = before_check(3, move || fs::rename(&held, held.with_extension("away")).unwrap(), || discard_tree_in(&root, &hulk)).unwrap_err();
        assert!(e.contains("Held_P.pak could not move") && e.contains("Nothing was changed") && !e.contains("heldtree") && !crate::xtra_ops::tagged(&e), "{e}");
        fs::rename(hulk.join("Sub/Held_P.away"), hulk.join("Sub/Held_P.pak")).unwrap();
        assert!(as_before() && nothing_in_trash());
        // one that cannot go back, a new file has its name: said, and it stays in Recently deleted
        let at = hulk.clone();
        let e = before_check(3, move || { put(&at.join("A_P.pak"), b"newer"); fs::remove_file(at.join("Sub/Held_P.pak")).unwrap() }, || discard_tree_in(&root, &hulk)).unwrap_err();
        assert!(e.contains("Still in Recently deleted: A_P.pak.") && !e.contains("Nothing was changed") && !e.contains("heldtree"), "{e}");
        assert_eq!((fs::read(hulk.join("A_P.pak")).unwrap(), list_in(&root).len()), (b"newer".to_vec(), 1));
        let _ = fs::remove_dir_all(base);
    }

    #[cfg(windows)]
    #[test]
    fn a_folder_delete_with_a_folder_it_cannot_read_moves_nothing() {
        let (mods, root, base) = roots("unread");
        let hulk = mods.join("Hulk");
        put(&hulk.join("A_P.pak"), b"a");
        put(&hulk.join("Sub/B_P.pak"), b"b");
        let icacls = |args: &[&str]| assert!(crate::hidden_command("icacls").arg(hulk.join("Sub")).args(args).output().unwrap().status.success());
        icacls(&["/deny", "*S-1-1-0:(RD)"]);
        let e = discard_tree_in(&root, &hulk);
        icacls(&["/remove:d", "*S-1-1-0"]);
        let e = e.unwrap_err();
        assert!(e.starts_with("Sub could not be read") && !e.contains("unread-"), "{e}");
        assert!(hulk.join("A_P.pak").exists() && hulk.join("Sub/B_P.pak").exists() && !root.exists());
        let _ = fs::remove_dir_all(base);
    }

    #[cfg(windows)]
    #[test]
    fn a_folder_delete_takes_read_only_files_and_folders() {
        let (mods, root, base) = roots("readonly");
        let hulk = mods.join("Hulk");
        put(&hulk.join("Sub/A_P.pak"), b"a");
        for p in [hulk.join("Sub/A_P.pak"), hulk.join("Sub"), hulk.clone()] {
            let mut perm = fs::metadata(&p).unwrap().permissions();
            perm.set_readonly(true);
            fs::set_permissions(&p, perm).unwrap();
        }
        let d = discard_tree_in(&root, &hulk).unwrap();
        assert!(d.stayed.is_none() && !hulk.exists(), "{d:?}");
        assert_eq!(restore_from(&root, &d.ids, None).unwrap(), 1);
        let mut perm = fs::metadata(hulk.join("Sub/A_P.pak")).unwrap().permissions();
        assert!(perm.readonly());
        perm.set_readonly(false);
        fs::set_permissions(hulk.join("Sub/A_P.pak"), perm).unwrap();
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn lists_and_empties_deletions() {
        let (mods, root, base) = roots("list");
        let a = reserve_in(&root, Some("a".into())).unwrap();
        put(&mods.join("Skin_9999999_P.utoc"), b"12345");
        put(&mods.join("Skin_9999999_P.pak"), b"12");
        discard(&a, &mods.join("Skin_9999999_P.utoc")).unwrap();
        discard(&a, &mods.join("Skin_9999999_P.pak")).unwrap();
        let empty = reserve_in(&root, Some("empty".into())).unwrap(); // a reserved folder with nothing in it is not listed
        let list = list_in(&root);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, "a");
        assert!(list[0].paths[0].ends_with("Skin_9999999_P.pak"), "the .pak first: {:?}", list[0].paths);
        assert_eq!((list[0].paths.len(), list[0].size), (2, 7));
        assert_eq!(list[0].expires - list[0].deleted, KEEP.as_secs());
        assert!(empty_in(&root, &["../x".into()], || Some(Default::default())).is_err(), "ids never leave the trash");
        assert_eq!(empty_in(&root, &["a".into(), "gone".into()], || Some(Default::default())).unwrap(), 1);
        assert!(!a.exists() && list_in(&root).is_empty());
        let _ = fs::remove_dir(empty);
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn discard_then_restore_round_trip() {
        let (mods, trash, base) = roots("roundtrip");
        let pak = mods.join("M_9999999_P.bak_repak");
        let ucas = mods.join("M_9999999_P.ucas");
        let other = mods.join("Other_9999999_P.pak");
        for f in [&pak, &ucas, &other] {
            put(f, b"x");
        }
        let a = reserve_in(&trash, Some("a".into())).unwrap();
        discard(&a, &pak).unwrap();
        discard(&a, &ucas).unwrap();
        let b = reserve_in(&trash, Some("b".into())).unwrap();
        discard(&b, &other).unwrap();
        assert!(!pak.exists() && !ucas.exists() && !other.exists());

        assert_eq!(restore_from(&trash, &["a".into()], None).unwrap(), 2);
        assert!(pak.exists() && ucas.exists() && !other.exists());
        assert!(!a.exists(), "emptied id folder is removed");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_record_without_its_file_never_blocks_the_rest() {
        let (mods, trash, base) = roots("orphan");
        let (pak, ucas) = (mods.join("M_9999999_P.pak"), mods.join("M_9999999_P.ucas"));
        put(&pak, b"p");
        put(&ucas, b"u");
        // a delete that was cut short after it wrote the second file's record: the file is still in the library
        let dir = reserve_in(&trash, Some("a".into())).unwrap();
        discard(&dir, &pak).unwrap();
        fs::write(dir.join("M_9999999_P.ucas.from"), ucas.to_string_lossy().as_bytes()).unwrap();
        assert_eq!(restore_from(&trash, &["a".into()], None).unwrap(), 1);
        assert!(pak.exists() && ucas.exists() && !dir.exists());
        let dir = reserve_in(&trash, Some("a2".into())).unwrap();
        discard(&dir, &pak).unwrap();
        fs::write(dir.join("M_9999999_P.ucas.from"), "").unwrap();
        assert_eq!(restore_from(&trash, &["a2".into()], None).unwrap(), 1);
        assert!(pak.exists() && list_in(&trash).is_empty());
        fs::remove_dir_all(dir).unwrap();
        // a file that is gone from the trash: the rest comes back, and it is named
        let dir = reserve_in(&trash, Some("b".into())).unwrap();
        [&pak, &ucas].iter().for_each(|f| discard(&dir, f).unwrap());
        fs::remove_file(dir.join("M_9999999_P.ucas")).unwrap();
        let e = restore_from(&trash, &["b".into()], None).unwrap_err();
        assert!(e.contains("M_9999999_P.ucas") && pak.exists() && !dir.exists(), "{e}");
        // a delete to another drive, cut short after it copied the .ucas: the one in the library is it, nothing is asked
        let dir = reserve_in(&trash, Some("b1".into())).unwrap();
        put(&pak, b"p");
        put(&ucas, b"u");
        [&pak, &ucas].iter().for_each(|f| discard(&dir, f).unwrap());
        fs::copy(dir.join("M_9999999_P.ucas"), &ucas).unwrap();
        assert_eq!(restore_from(&trash, &["b1".into()], None).unwrap(), 1);
        assert!(fs::read(&pak).unwrap() == b"p" && fs::read(&ucas).unwrap() == b"u" && !dir.exists());
        // deleted while it was on and put there again off: the same containers, and still a collision
        let dir = reserve_in(&trash, Some("b4".into())).unwrap();
        let off = mods.join("M_9999999_P.bak_repak");
        [&pak, &ucas].iter().for_each(|f| discard(&dir, f).unwrap());
        put(&off, b"p");
        put(&ucas, b"u");
        assert!(restore_from(&trash, &["b4".into()], None).unwrap_err().starts_with("[collision]"));
        assert_eq!(restore_from(&trash, &["b4".into()], Some("replace")).unwrap(), 2);
        assert!(pak.exists() && ucas.exists() && !off.exists());
        // one of an on and an off copy that share their containers, its delete to another drive cut short: it never left
        let dir = reserve_in(&trash, Some("b5".into())).unwrap();
        put(&off, b"p");
        discard(&dir, &pak).unwrap();
        fs::copy(dir.join("M_9999999_P.pak"), &pak).unwrap();
        assert_eq!(restore_from(&trash, &["b5".into()], None).unwrap(), 0);
        assert!(pak.exists() && off.exists() && ucas.exists() && !dir.exists());
        fs::remove_file(&off).unwrap();
        // another version with the same .pak is no such thing
        let dir = reserve_in(&trash, Some("b3".into())).unwrap();
        [&pak, &ucas].iter().for_each(|f| discard(&dir, f).unwrap());
        put(&pak, b"p");
        put(&ucas, b"another version");
        assert!(restore_from(&trash, &["b3".into()], None).unwrap_err().starts_with("[collision]"));
        assert_eq!(restore_from(&trash, &["b3".into()], Some("keep_both")).unwrap(), 2);
        assert!(fs::read(mods.join("M (1)_9999999_P.ucas")).unwrap() == b"u" && mods.join("M (1)_9999999_P.pak").exists());
        // a mod an older tool switched off, containers and all: Keep both gives every file of it the same new name
        let old_off = ["bak_repak", "utoc.bak_repak", "ucas.bak_repak"].map(|x| mods.join(format!("O_9999999_P.{x}")));
        for order in [[0, 1, 2], [2, 1, 0]] {
            old_off.iter().for_each(|f| put(f, b"old"));
            let dir = reserve_in(&trash, Some("off".into())).unwrap();
            order.iter().for_each(|i| discard(&dir, &old_off[*i]).unwrap());
            old_off.iter().for_each(|f| put(f, b"new"));
            assert_eq!(restore_from(&trash, &["off".into()], Some("keep_both")).unwrap(), 3);
            assert!(old_off.iter().all(|f| fs::read(f).unwrap() == b"new"));
            for x in ["bak_repak", "utoc.bak_repak", "ucas.bak_repak"] {
                let f = mods.join(format!("O (1)_9999999_P.{x}"));
                assert_eq!(fs::read(&f).unwrap_or_default(), b"old", "{x}");
                fs::remove_file(f).unwrap();
            }
        }
        old_off.iter().for_each(|f| fs::remove_file(f).unwrap());
        // a power loss left a readme's record unwritten: it goes where the mod goes
        let dir = reserve_in(&trash, Some("r".into())).unwrap();
        let (a, readme) = (mods.join("Skins").join("A_P.pak"), mods.join("Skins").join("readme.txt"));
        for unwritten in ["", "\0\0\0"] {
            put(&a, b"a");
            put(&readme, b"read me");
            fs::create_dir_all(&dir).unwrap();
            [&a, &readme].iter().for_each(|f| discard(&dir, f).unwrap());
            fs::write(dir.join("readme.txt.from"), unwritten).unwrap();
            assert_eq!(restore_from(&trash, &["r".into()], None).unwrap(), 2);
            assert!(a.exists() && fs::read(&readme).unwrap() == b"read me" && !dir.exists());
        }
        // and one that nothing tells the place of stays, and says where
        fs::create_dir_all(&dir).unwrap();
        discard(&dir, &readme).unwrap();
        fs::write(dir.join("readme.txt.from"), "").unwrap();
        assert!(restore_from(&trash, &["r".into()], None).unwrap_err().contains("Where readme.txt was is not known") && dir.join("readme.txt").exists());
        // never half of it over a whole mod that has the name by now, and nothing is asked about it
        for x in ["pak", "ucas"] {
            put(&mods.join(format!("M_9999999_P.{x}")), b"old");
        }
        let dir = reserve_in(&trash, Some("b2".into())).unwrap();
        [&pak, &ucas].iter().for_each(|f| discard(&dir, f).unwrap());
        fs::remove_file(dir.join("M_9999999_P.ucas")).unwrap();
        for x in ["pak", "ucas"] {
            put(&mods.join(format!("M_9999999_P.{x}")), b"newer");
        }
        for mode in [None, Some("replace"), Some("keep_both")] {
            let e = restore_from(&trash, &["b2".into()], mode).unwrap_err();
            assert!(e.contains("M_9999999_P.ucas") && !crate::xtra_ops::tagged(&e), "{e}");
        }
        assert_eq!((fs::read(&pak).unwrap(), fs::read(&ucas).unwrap(), fs::read(dir.join("M_9999999_P.pak")).unwrap()), (b"newer".to_vec(), b"newer".to_vec(), b"old".to_vec()));
        fs::remove_file(&ucas).unwrap();
        // and one with nothing left says so
        let dir = reserve_in(&trash, Some("c".into())).unwrap();
        fs::write(dir.join("M_9999999_P.ucas.from"), ucas.to_string_lossy().as_bytes()).unwrap();
        assert!(restore_from(&trash, &["c".into()], None).unwrap_err().contains("M_9999999_P.ucas"));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_deleted_file_whose_name_ends_like_a_record_is_a_file() {
        let (mods, root, base) = roots("fromfile");
        let hulk = mods.join("Hulk");
        let files = [("A_P.pak", "a"), ("notes.from", "notes"), ("list.txt.from", r"C:\somewhere\else.txt"), ("empty.from", "")];
        let as_before = || files.iter().all(|(f, text)| fs::read_to_string(hulk.join(f)).is_ok_and(|t| t == *text));
        let past = SystemTime::now() - KEEP - Duration::from_secs(60);
        for (f, text) in files {
            put(&hulk.join(f), text.as_bytes());
            fs::File::options().write(true).open(hulk.join(f)).unwrap().set_modified(past).unwrap();
        }
        let d = discard_tree_in(&root, &hulk).unwrap();
        // it is as old as the delete, not as its files
        purge_in(&root, Some(Default::default()));
        let list = list_in(&root);
        assert_eq!((list.len(), list[0].paths.len()), (1, 4), "{list:?}");
        renew(&root.join(&d.ids[0])).unwrap();
        assert_eq!(restore_from(&root, &d.ids, None).unwrap(), 4);
        assert!(as_before() && !root.join(&d.ids[0]).exists());
        assert!(files.iter().all(|(f, _)| fs::metadata(hulk.join(f)).unwrap().modified().unwrap() < SystemTime::now() - KEEP), "a renewal dates the records only");
        let dir = reserve_in(&root, None).unwrap();
        files.iter().for_each(|(f, _)| discard(&dir, &hulk.join(f)).unwrap());
        assert!(put_all_back(&dir).is_empty() && as_before() && !dir.exists());
        // beside the file whose record would have its name: the delete is refused, and all of it is there
        put(&hulk.join("notes"), b"n");
        let e = discard_tree_in(&root, &hulk).unwrap_err();
        assert!(e.contains("Nothing was changed") && as_before() && hulk.join("notes").exists() && fs::read_dir(&root).unwrap().count() == 0, "{e}");
        fs::remove_file(hulk.join("notes")).unwrap();
        // an empty one without its record is never deleted, and is no deletion of its own in the list
        put(&hulk.join("empty.from"), b"");
        let dir = reserve_in(&root, Some("y".into())).unwrap();
        [&hulk.join("A_P.pak"), &hulk.join("empty.from")].iter().for_each(|f| discard(&dir, f).unwrap());
        fs::remove_file(dir.join("empty.from.from")).unwrap();
        fs::File::options().write(true).open(dir.join("empty.from")).unwrap().set_modified(past).unwrap();
        purge_in(&root, Some(Default::default()));
        assert_eq!(restore_from(&root, &["y".into()], None).unwrap(), 1);
        assert!(hulk.join("A_P.pak").exists() && dir.join("empty.from").exists() && list_in(&root).is_empty());
        fs::remove_dir_all(dir).unwrap();
        // one without its record is never deleted
        let dir = reserve_in(&root, Some("z".into())).unwrap();
        files[..2].iter().for_each(|(f, _)| discard(&dir, &hulk.join(f)).unwrap());
        fs::remove_file(dir.join("notes.from.from")).unwrap();
        let _ = restore_from(&root, &["z".into()], None);
        assert_eq!(fs::read_to_string(dir.join("notes.from")).unwrap(), "notes");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_restore_that_half_works_says_so_in_sentences() {
        let (mods, trash, base) = roots("sentences");
        for n in ["A", "B"] {
            let f = mods.join(format!("{n}_9999999_P.pak"));
            put(&f, b"x");
            discard(&reserve_in(&trash, Some(n.into())).unwrap(), &f).unwrap();
        }
        let e = restore_from(&trash, &["A".into(), "gone".into(), "gone2".into()], None).unwrap_err();
        assert!(e.starts_with("Restored 1 file. What went wrong: trash gone: ") && e.contains(". trash gone2: ") && e.ends_with('.') && !e.contains(';'), "{e}");
        assert_eq!(restore_from(&trash, &["B".into()], None), Ok(1), "one alone is not touched by it");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn same_name_in_two_folders_restores_to_its_own_folder() {
        let (mods, trash, base) = roots("twofolders");
        let in_a = mods.join("A").join("X_9999999_P.pak");
        let in_b = mods.join("B").join("X_9999999_P.pak");
        put(&in_a, b"a");
        put(&in_b, b"b");
        let one = reserve_in(&trash, Some("one".into())).unwrap();
        discard(&one, &in_a).unwrap();
        let two = reserve_in(&trash, Some("two".into())).unwrap();
        discard(&two, &in_b).unwrap();

        assert_eq!(restore_from(&trash, &["one".into()], None).unwrap(), 1);
        assert_eq!(fs::read(&in_a).unwrap(), b"a");
        assert!(!in_b.exists() && two.join("X_9999999_P.pak").exists(), "B's copy stays trashed");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn same_path_deleted_twice_keeps_the_second_copy() {
        let (mods, trash, base) = roots("twice");
        let pak = mods.join("M_9999999_P.pak");
        put(&pak, b"first");
        let one = reserve_in(&trash, Some("one".into())).unwrap();
        discard(&one, &pak).unwrap();
        put(&pak, b"second");
        let two = reserve_in(&trash, Some("two".into())).unwrap();
        discard(&two, &pak).unwrap();

        assert_eq!(restore_from(&trash, &["one".into()], None).unwrap(), 1);
        assert_eq!(fs::read(&pak).unwrap(), b"first");
        let err = restore_from(&trash, &["two".into()], None).unwrap_err();
        assert!(err.contains("[collision]"), "{err}");
        assert_eq!(fs::read(two.join("M_9999999_P.pak")).unwrap(), b"second");
        assert!(two.join("M_9999999_P.pak.from").exists());
        assert_eq!(restore_from(&trash, &["two".into()], Some("keep_both")).unwrap(), 1);
        assert_eq!(fs::read(&pak).unwrap(), b"first");
        assert_eq!(fs::read(pak.with_file_name("M (1)_9999999_P.pak")).unwrap(), b"second");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn reused_and_path_like_ids_are_rejected() {
        let (_, trash, base) = roots("ids");
        reserve_in(&trash, Some("x".into())).unwrap();
        assert!(reserve_in(&trash, Some("x".into())).is_err(), "reused id");
        for bad in ["", "..", "a/b", "a\\b", "C:", "a.b", "é"] {
            assert!(reserve_in(&trash, Some(bad.into())).is_err(), "reserve {bad:?}");
            assert!(restore_from(&trash, &[bad.into()], None).is_err(), "restore {bad:?}");
        }
        // the whole list is checked before any I/O
        assert!(restore_from(&trash, &["x".into(), "../x".into()], None).unwrap_err().contains("Invalid"));
        assert!(trash.join("x").exists());
        // without an id each call gets a fresh folder
        let a = reserve_in(&trash, None).unwrap();
        let b = reserve_in(&trash, None).unwrap();
        assert_ne!(a, b);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn sidecar_write_failure_leaves_the_source() {
        let (mods, trash, base) = roots("sidecar");
        let pak = mods.join("M_9999999_P.pak");
        put(&pak, b"x");
        let dir = reserve_in(&trash, Some("s".into())).unwrap();
        fs::create_dir(dir.join("M_9999999_P.pak.from")).unwrap(); // a directory where the sidecar goes
        assert!(discard(&dir, &pak).is_err());
        assert_eq!(fs::read(&pak).unwrap(), b"x");
        assert!(!dir.join("M_9999999_P.pak").exists());
        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(windows)]
    #[test]
    fn move_failure_leaves_no_orphan_sidecar() {
        use std::os::windows::fs::OpenOptionsExt;
        let (mods, trash, base) = roots("movefail");
        let pak = mods.join("M_9999999_P.pak");
        let ucas = mods.join("M_9999999_P.ucas");
        put(&pak, b"p");
        put(&ucas, b"u");
        let dir = reserve_in(&trash, Some("m".into())).unwrap();
        discard(&dir, &pak).unwrap();
        {
            // no sharing: rename and copy both fail while this handle is open
            let _lock = fs::OpenOptions::new().read(true).share_mode(0).open(&ucas).unwrap();
            assert!(discard(&dir, &ucas).is_err());
        }
        assert!(ucas.exists() && !dir.join("M_9999999_P.ucas.from").exists());
        fs::remove_file(&ucas).unwrap(); // the user deals with the stuck file; the trashed pak still restores
        assert_eq!(restore_from(&trash, &["m".into()], None).unwrap(), 1);
        assert_eq!(fs::read(&pak).unwrap(), b"p");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn purge_expires_old_id_folders_and_flat_pairs() {
        let (_, trash, base) = roots("purge");
        let old = trash.join("old");
        put(&old.join("M.pak"), b"x");
        put(&trash.join("Flat.pak"), b"x");
        put(&trash.join("Flat.pak.from"), b"C:/x/Flat.pak");
        put(&trash.join("Fresh.pak"), b"x");
        put(&trash.join("Fresh.pak.from"), b"C:/x/Fresh.pak");
        let past = SystemTime::now() - KEEP - Duration::from_secs(60);
        for p in [&old, &trash.join("Flat.pak.from")] {
            let mut o = fs::OpenOptions::new();
            o.write(true);
            #[cfg(windows)]
            std::os::windows::fs::OpenOptionsExt::custom_flags(&mut o, 0x0200_0000); // FILE_FLAG_BACKUP_SEMANTICS opens folders
            o.open(p).unwrap().set_modified(past).unwrap();
        }
        // a swap that was cut short needs one of them, or its plan cannot be read: that one stays, or all do
        let needs = |n: &[&str]| Some(n.iter().map(|s| s.to_string()).collect());
        purge_in(&trash, None);
        assert!(old.exists() && trash.join("Flat.pak").exists());
        assert!(empty_in(&trash, &["old".into()], || None).is_err() && empty_in(&trash, &["old".into()], || needs(&["old"])).is_err() && old.exists());
        purge_in(&trash, needs(&["old"]));
        assert!(old.exists() && !trash.join("Flat.pak").exists());
        purge_in(&trash, needs(&["other"]));
        assert!(!old.exists() && !trash.join("Flat.pak").exists() && !trash.join("Flat.pak.from").exists());
        assert!(trash.join("Fresh.pak").exists() && trash.join("Fresh.pak.from").exists());
        let _ = fs::remove_dir_all(&base);
    }
}
