//! repakxtra: every mod file change asks this lock first; while the game runs all is locked, unless Galacta's state file proves a mod unloaded
//! That file (in the Saved folder) lists mounted or unmounted entries; any doubt (missing, half written, older than the game, an unknown path) locks everything
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use tauri::{Emitter, State};

const STATE: &str = "Galacta_ModState.galacta";
const TOGGLE: &str = "Galacta_ModToggleKey.galacta";
/// The names a mod's main file can have.
const PAKS: [&str; 4] = [".pak", ".bak_repak", ".pak_disabled", ".pak.bak_repak"];

// the two settings, kept here too: several commands hold the app state's own lock while they move files
static BYPASS: AtomicBool = AtomicBool::new(false);
static GALACTA: AtomicBool = AtomicBool::new(false);

pub(crate) fn settings(bypass: bool, galacta_mode: bool) {
    BYPASS.store(bypass, SeqCst);
    GALACTA.store(galacta_mode, SeqCst);
}

/// Everything a check reads from the outside, read fresh each time.
struct World {
    bypass: bool,
    galacta_mode: bool,
    /// When the newest running game process started (Unix seconds, 0 when that cannot be read). None: it does not run.
    game: Option<u64>,
    saved: PathBuf,
}

thread_local!(static STRICT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

/// runs f with the Settings bypass ignored, for operations that never followed it, like Decrypt and a backup restore
pub(crate) fn strictly<T>(f: impl FnOnce() -> T) -> T {
    struct Back(bool);
    impl Drop for Back {
        fn drop(&mut self) {
            STRICT.set(self.0); // also when f panics: the thread is used again
        }
    }
    let _back = Back(STRICT.replace(true));
    f()
}

pub(crate) fn strict() -> bool {
    STRICT.get()
}

#[cfg(not(test))]
fn world() -> World {
    World { bypass: BYPASS.load(SeqCst) && !STRICT.get(), galacta_mode: GALACTA.load(SeqCst), game: started(), saved: saved_dir() }
}

// tests run with no game unless they say so; a scripted state answers one check each, so a test can change it between check and replace
#[cfg(test)]
fn world() -> World {
    let w = test::next();
    World { bypass: w.bypass && !STRICT.get(), ..w }
}

fn saved_dir() -> PathBuf {
    crate::crash_monitor::get_crash_log_path().parent().map(Path::to_path_buf).unwrap_or_default()
}

#[cfg(not(test))]
fn started() -> Option<u64> {
    if let Some(fake) = sandbox_game() {
        return fake;
    }
    // a process listing costs about 5 ms and a batch asks per file, so one answer serves 100 ms, well under the game's start-up time
    static LAST: Mutex<Option<(Instant, Option<u64>)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, game)) = *last {
        if at.elapsed() < Duration::from_millis(100) {
            return game;
        }
    }
    use sysinfo::{ProcessRefreshKind, RefreshKind, System};
    let s = System::new_with_specifics(RefreshKind::new().with_processes(ProcessRefreshKind::new()));
    let starts: Vec<u64> = s.processes().values().filter(|p| p.name().to_string_lossy().eq_ignore_ascii_case("marvel-win64-shipping.exe")).map(|p| p.start_time()).collect();
    let game = newest(&starts);
    *last = Some((Instant::now(), game));
    game
}

/// one that cannot be read makes the whole answer unreadable: the state file could be older than that one
fn newest(starts: &[u64]) -> Option<u64> {
    if starts.contains(&0) { Some(0) } else { starts.iter().max().copied() }
}

/// The game poll's reading, for the status shown right after it. No check before a file change reads this.
static POLL: Mutex<Option<(Instant, Option<u64>)>> = Mutex::new(None);
pub(crate) fn polled(games: &[(u64, u32)]) {
    let starts: Vec<u64> = games.iter().map(|g| g.0).collect();
    *POLL.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), newest(&starts)));
}

fn shown_world() -> World {
    let poll = *POLL.lock().unwrap_or_else(|e| e.into_inner());
    match poll.filter(|(at, _)| at.elapsed() < Duration::from_secs(1)) {
        Some((_, game)) => World { bypass: BYPASS.load(SeqCst), galacta_mode: GALACTA.load(SeqCst), game, saved: saved_dir() },
        None => world(),
    }
}

/// dev.ps1 -Sandbox only: the game counts as running while game-running.txt is there, started at the time it was written
/// None when this is not the sandbox
#[cfg(debug_assertions)]
pub(crate) fn sandbox_game() -> Option<Option<u64>> {
    std::env::var_os("REPAKXTRA_SANDBOX_GAME")?;
    let file = saved_dir().parent()?.parent()?.join("game-running.txt");
    Some(std::fs::metadata(file).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs()))
}
#[cfg(not(debug_assertions))]
pub(crate) fn sandbox_game() -> Option<Option<u64>> {
    None
}

/// reads Unreal's SaveStringToFile output: UTF-16 with a BOM, or ANSI bytes (a UTF-8 BOM is accepted); a name that does not decode cannot be matched
fn decode(bytes: &[u8]) -> Option<String> {
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        if rest.len() % 2 != 0 {
            return None;
        }
        return String::from_utf16(&rest.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()).ok();
    }
    String::from_utf8(bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes).to_vec()).ok()
}

/// The paks in a complete state file (none when unloaded). None: cut short, or not a state this knows.
fn parse(text: &str) -> Option<Vec<&str>> {
    let mut parts: Vec<&str> = text.trim_matches(['\r', '\n', ' ', '\0']).split('|').collect();
    if parts.pop()? != "end" || parts.is_empty() {
        return None;
    }
    let state = parts.remove(0);
    let paks: Vec<&str> = parts.into_iter().filter(|p| !p.is_empty()).collect(); // none loaded is "mounted||end"
    match state {
        "mounted" => Some(paks),
        "unmounted" if paks.is_empty() => Some(paks),
        _ => None,
    }
}

/// The state file's text, only when it was written after the game started and is not being written now.
fn read_state(saved: &Path, game: u64) -> Option<String> {
    let file = saved.join(STATE);
    let time = || std::fs::metadata(&file).and_then(|m| m.modified()).ok();
    let at = time()?;
    let secs = at.duration_since(UNIX_EPOCH).ok()?.as_secs();
    // the start time has whole seconds, so a file in that same second could be older than the process; a future time proves nothing
    if game == 0 || secs <= game || at > SystemTime::now() + Duration::from_secs(5) {
        return None;
    }
    let text = decode(&std::fs::read(&file).ok()?)?;
    (time()? == at).then_some(text)
}

fn low(s: &str) -> String {
    s.to_lowercase()
}

/// the Paks folder and the path under it; None when it is not a game's Paks folder or the path is not plain (a '..')
fn under_paks(path: &Path) -> Option<(PathBuf, Vec<String>)> {
    if path.components().any(|c| matches!(c, Component::ParentDir | Component::CurDir)) {
        return None;
    }
    let parts: Vec<&std::ffi::OsStr> = path.components().map(|c| c.as_os_str()).collect();
    let names: Vec<String> = parts.iter().map(|p| low(&p.to_string_lossy())).collect();
    let at = (0..names.len().saturating_sub(2)).rev().find(|&i| names[i..i + 3] == ["marvel", "content", "paks"])? + 3;
    let rest = parts[at..].iter().map(|p| p.to_str().map(str::to_string)).collect::<Option<Vec<_>>>()?;
    Some((parts[..at].iter().collect(), rest))
}

/// Folder listings, read once for one check.
#[derive(Default)]
struct Disk(HashMap<PathBuf, HashMap<String, bool>>);
impl Disk {
    /// The entries of `dir` by lowercase name, and whether each is a link (a symlink or a junction).
    fn list(&mut self, dir: &Path) -> &HashMap<String, bool> {
        self.0.entry(dir.to_path_buf()).or_insert_with(|| {
            std::fs::read_dir(dir).into_iter().flatten().flatten()
                .filter_map(|e| Some((low(e.file_name().to_str()?), e.file_type().map_or(true, |t| t.is_symlink()))))
                .collect()
        })
    }
    /// each folder must be there by its own listed name and not be a link; a short 8.3 name or trailing dot resolves but is not listed
    fn plain_folders(&mut self, paks: &Path, rest: &[String]) -> bool {
        let mut dir = paks.to_path_buf();
        for (i, name) in rest.iter().enumerate() {
            match self.list(&dir).get(&low(name)) {
                Some(link) if i == 0 || !*link => dir.push(name),
                _ => return false,
            }
        }
        true
    }
    /// The mod named `stem` in `dir` has a main file there (on or off), and none of its files is a link.
    fn has_mod(&mut self, dir: &Path, stem: &str) -> bool {
        let list = self.list(dir);
        let stem = low(stem);
        let found: Vec<bool> = PAKS.iter().chain(&[".utoc", ".ucas"]).filter_map(|x| list.get(&format!("{stem}{x}")).copied()).collect();
        !found.contains(&true) && PAKS.iter().any(|x| list.contains_key(&format!("{stem}{x}")))
    }
}

/// A mod's key: its path under Paks, lowercase, without the mod extension ("~mods/skins/a_9999999_p").
fn key_of(rest: &[String]) -> String {
    let (file, dirs) = rest.split_last().map_or(("", &[][..]), |(f, d)| (f.as_str(), d));
    let mut k = dirs.iter().map(|d| low(d) + "/").collect::<String>();
    k.push_str(&low(crate::xtra_bundle::stem(file)));
    k
}

/// What the game has loaded, for the library at `paks`\`mods`.
#[derive(Debug)]
struct Loaded {
    paks: PathBuf,
    mods: String,
    keys: HashSet<String>,
}

/// None whenever it is not certain: everything is locked then. `hint`: only for what the interface shows.
fn loaded(w: &World, paks: &Path, mods: &str, disk: &mut Disk, hint: bool) -> Option<Loaded> {
    if !w.galacta_mode {
        return None;
    }
    let text = read_state(&w.saved, w.game?)?;
    let mut keys = HashSet::new();
    for pak in parse(&text)? {
        let p = pak.replace('\\', "/");
        let root = format!("{}/", low(&paks.to_string_lossy().replace('\\', "/")));
        let p = low(&p); // and its names from here on: lowercasing can change a name's length, and the listings are lowercase
        let tail = ["../../../marvel/content/paks/", &root].iter().find_map(|r| p.strip_prefix(r))?;
        let rest: Vec<String> = tail.split('/').map(str::to_string).collect();
        let (file, dirs) = rest.split_last()?;
        if !low(file).ends_with(".pak") || rest.iter().any(|c| matches!(c.as_str(), "" | "." | "..") || c.contains(':')) {
            return None;
        }
        if dirs.is_empty() {
            // beside the game's own paks: not a mod of any mods folder, unless it is a link to one
            if std::fs::symlink_metadata(paks.join(file)).is_ok_and(|m| m.file_type().is_symlink()) {
                return None;
            }
            continue;
        }
        let dir = dirs.iter().fold(paks.to_path_buf(), |d, c| d.join(c));
        if low(&dirs[0]) != low(mods) || !disk.plain_folders(paks, dirs) || !disk.has_mod(&dir, crate::xtra_bundle::stem(file)) {
            return None;
        }
        keys.insert(key_of(&rest));
    }
    // another loader mounts mods this file knows nothing of
    if other_loader(&paks.join(mods), w.game, &text, hint) {
        return None;
    }
    Some(Loaded { paks: paks.to_path_buf(), mods: mods.to_string(), keys })
}

/// A walk for another loader: what it found, and what it looked at.
struct Walked {
    mods: PathBuf,
    at: Instant,
    /// The game session and Galacta's state file then
    game: Option<u64>,
    text: String,
    /// each folder's modified time, which changes when a file comes, goes, or is renamed in it
    /// None when a folder changed so shortly before the walk that the walk may have missed it, or could not be read whole
    folders: Vec<(PathBuf, Option<SystemTime>)>,
    on: bool,
}

/// answers for a second, since a full walk per file of a batch is too slow; a loader added while the game runs only mounts at next start
/// A change to a mod never uses that answer; only the interface's hint (asked every 5 s) may reuse the last walk
fn other_loader(mods: &Path, game: Option<u64>, text: &str, hint: bool) -> bool {
    static LAST: Mutex<Option<Walked>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if cfg!(test) {
        *last = None;
    }
    look_for_loader(&mut last, mods, game, text, hint, Duration::from_secs(1), &mut crate::xtra_setup::other_loader_on)
}

fn look_for_loader(last: &mut Option<Walked>, mods: &Path, game: Option<u64>, text: &str, hint: bool, soon: Duration, walk: &mut dyn FnMut(&Path) -> (bool, Vec<PathBuf>, bool)) -> bool {
    let changed = |f: &Path| std::fs::metadata(f).and_then(|m| m.modified()).ok();
    let same = |w: &Walked| w.game == game && w.text == text && w.folders.iter().all(|(f, t)| t.is_some() && changed(f) == *t);
    if let Some(w) = last.as_ref().filter(|w| w.mods == mods && (w.at.elapsed() < soon || hint && same(w))) {
        return w.on;
    }
    let began = SystemTime::now() - Duration::from_secs(2);
    let (on, folders, whole) = walk(mods);
    let at = Instant::now();
    let folders = folders.into_iter().map(|f| { let t = changed(&f).filter(|t| whole && *t < began); (f, t) }).collect();
    *last = Some(Walked { mods: mods.to_path_buf(), at, game, text: text.to_string(), folders, on });
    on
}

/// The files in a mod's .utoc or pak. None: they cannot be listed.
#[cfg(not(test))]
fn listing(p: &Path) -> Option<Vec<String>> {
    if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("utoc")) {
        crate::utoc_utils::list_raw(p).ok()
    } else {
        crate::xtra_details_direct::pak_names(p).ok()
    }
}

// the tests' mods are not real containers: one holds the files its text names, "unreadable" cannot be listed
#[cfg(test)]
fn listing(p: &Path) -> Option<Vec<String>> {
    let text = std::fs::read_to_string(p).ok()?;
    (text != "unreadable").then(|| text.lines().map(str::to_string).collect())
}

fn loader_name(stem: &str) -> bool {
    let s = low(stem);
    s.contains("projectgalacta") || s.contains("projectsigeon")
}

/// Whether a .utoc or pak holds a loader's menu, whatever its name is. One that cannot be listed may.
pub(crate) fn may_be_loader(p: &Path) -> bool {
    type Seen = HashMap<PathBuf, ((u64, Option<SystemTime>), bool)>;
    static SEEN: Mutex<Option<Seen>> = Mutex::new(None);
    let Ok(m) = std::fs::metadata(p) else { return true };
    let print = (m.len(), m.modified().ok());
    if let Some((old, is)) = SEEN.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().get(p) {
        if *old == print {
            return *is;
        }
    }
    // one that cannot be listed could be it, for now: not remembered, a program can hold it for a moment
    let Some(files) = listing(p) else { return true };
    let is = files.iter().any(|f| low(f).contains("wbp_galacta"));
    SEEN.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().insert(p.to_path_buf(), (print, is));
    is
}

/// the toggle key never unloads a loader; found by name or contents, and one whose files cannot be listed counts as one
fn is_loader(dir: &Path, stem: &str, names: &HashMap<String, bool>) -> bool {
    let s = low(stem);
    if loader_name(&s) {
        return true;
    }
    let file = |x: &str| names.contains_key(&format!("{s}{x}")).then(|| dir.join(format!("{stem}{x}")));
    // a container's contents are its .utoc's. Its .pak is a stub then, read too when it holds something (a hybrid)
    let pak = PAKS.iter().find_map(|x| file(x));
    match file(".utoc") {
        Some(u) => may_be_loader(&u) || pak.is_some_and(|p| std::fs::metadata(&p).map_or(true, |m| m.len() > 4096) && may_be_loader(&p)),
        None => pak.is_some_and(|p| may_be_loader(&p)), // a .ucas alone mounts nothing
    }
}

/// is_loader of one mod, by its main file.
fn loader_at(pak: &Path) -> bool {
    let (Some(dir), Some(name)) = (pak.parent(), pak.file_name().and_then(|n| n.to_str())) else { return true };
    let stem = crate::xtra_bundle::stem(name);
    let names = PAKS.iter().chain(&[".utoc", ".ucas"]).map(|x| format!("{stem}{x}")).filter(|n| dir.join(n).exists()).map(|n| (low(&n), false)).collect();
    is_loader(dir, stem, &names)
}

/// A mod loader for certain, whatever its name is: one that cannot be listed is not said to be there.
pub(crate) fn holds_loader(pak: &Path) -> bool {
    loader_at(pak) && (pak.file_name().is_some_and(|n| loader_name(&n.to_string_lossy())) || [pak.with_extension("utoc"), pak.to_path_buf()].iter().filter_map(|p| listing(p)).flatten().any(|f| low(&f).contains("wbp_galacta")))
}

/// Whether any program has the file open now.
#[cfg(windows)]
pub(crate) fn is_open(f: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    // asking for the rename right with full sharing meets any holder that denies renames, like the game, without blocking the app's own readers
    const DELETE: u32 = 0x0001_0000;
    let held = || std::fs::OpenOptions::new().access_mode(DELETE).share_mode(7).open(f).is_err_and(|e| matches!(e.raw_os_error(), Some(32 | 33)));
    (0..4).all(|i| {
        if i > 0 {
            std::thread::sleep(Duration::from_millis(25));
        }
        held()
    })
}
#[cfg(not(windows))]
pub(crate) fn is_open(_: &Path) -> bool {
    false
}

/// Why a change is refused, tagged for the shared dialogs (xtra_ops.rs).
fn closed(why: &str) -> String {
    crate::xtra_ops::game_running(why)
}

pub(crate) fn names_of(names: &[String]) -> String {
    match names {
        [a] => a.clone(),
        [a, b] => format!("{a} and {b}"),
        [a, b, c] => format!("{a}, {b}, and {c}"),
        [a, b, rest @ ..] => format!("{a}, {b}, and {} more", rest.len()),
        [] => String::new(),
    }
}

const LOADER: &str = "A mod loader stays loaded while Marvel Rivals runs. Close the game, then try again. Nothing was changed.";

/// The one decision: may every mod in `paths` (any file of each) change now?
fn decide(w: &World, paths: &[PathBuf]) -> Result<(), String> {
    if w.bypass || w.game.is_none() || paths.is_empty() {
        return Ok(());
    }
    let all = || closed("Marvel Rivals is running. Close it, then try again. Nothing was changed.");
    let mut disk = Disk::default();
    let mut state: Option<Loaded> = None;
    let (mut held, mut seen) = (Vec::new(), HashSet::new());
    for p in paths {
        let (paks, rest) = under_paks(p).filter(|(_, r)| r.len() > 1).ok_or_else(all)?;
        // one library at a time: a set that spans two is nothing this can match
        if state.as_ref().is_some_and(|s| s.paks != paks || low(&s.mods) != low(&rest[0])) {
            return Err(all());
        }
        if state.is_none() {
            state = Some(loaded(w, &paks, &rest[0], &mut disk, false).ok_or_else(all)?);
        }
        let s = state.as_ref().ok_or_else(all)?;
        let key = key_of(&rest);
        if !seen.insert(key.clone()) {
            continue;
        }
        let (file, dirs) = rest.split_last().ok_or_else(all)?;
        let stem = crate::xtra_bundle::stem(file);
        let dir = dirs.iter().fold(paks.clone(), |d, c| d.join(c));
        if s.keys.contains(&key) && !is_loader(&dir, stem, &disk.list(&dir).clone()) {
            held.push(crate::xtra_dupes::bare_name(&crate::xtra_bundle::companion(p, "pak"))); // any file of it, one name
            continue;
        }
        // a loader that comes back: the game would mount it
        if loader_name(stem) {
            return Err(closed(LOADER));
        }
        if !dir.exists() {
            continue; // a folder about to be made: nothing in it can be loaded, and no key of it is in the list
        }
        if !disk.plain_folders(&paks, dirs) {
            return Err(all());
        }
        let there = |n: &HashMap<String, bool>| PAKS.iter().chain(&[".utoc", ".ucas"]).any(|x| n.contains_key(&format!("{}{x}", low(stem))));
        let names = disk.list(&dir).clone();
        if there(&names) {
            // a link, or a container without its .pak, is not a mod the list could name
            if !disk.has_mod(&dir, stem) && !lone_container(&names, stem) {
                return Err(all());
            }
            if is_loader(&dir, stem, &names) {
                return Err(closed(LOADER));
            }
            // the list lags a key press, but the game keeps every mod it mounts open, so the files show what is loaded
            if let Some(open) = PAKS.iter().chain(&[".utoc", ".ucas"]).filter(|x| names.contains_key(&format!("{}{x}", low(stem)))).map(|x| dir.join(format!("{stem}{x}"))).find(|f| is_open(f)) {
                let name = crate::xtra_dupes::bare_name(&crate::xtra_bundle::companion(&open, "pak"));
                return Err(crate::xtra_ops::locked(format!("{name} is open in the game or in another program. Try again in a moment, or close the game. Nothing was changed.")));
            }
        } else if p.exists() || stem.ends_with(['.', ' ']) {
            return Err(all()); // it resolves to a file, but not by this name
        }
    }
    if held.is_empty() {
        return Ok(());
    }
    held.sort();
    Err(crate::xtra_ops::loaded(format!(
        "The game has {} loaded. Press {} in the game to unload its mods, or close the game. Nothing was changed.", names_of(&held), toggle_key(&w.saved)
    )))
}

/// A .utoc or .ucas left without any .pak: the game mounts a container by its .pak, so it cannot be loaded.
fn lone_container(names: &HashMap<String, bool>, stem: &str) -> bool {
    let s = low(stem);
    !PAKS.iter().any(|x| names.contains_key(&format!("{s}{x}"))) && [".utoc", ".ucas"].iter().all(|x| names.get(&format!("{s}{x}")) != Some(&true))
}

/// These mods are about to change (or come back): refused while any of them is locked.
pub(crate) fn change<P: AsRef<Path>>(paths: &[P]) -> Result<(), String> {
    decide(&world(), &paths.iter().map(|p| p.as_ref().to_path_buf()).collect::<Vec<_>>())
}

/// `change` for what never followed the Settings bypass (Decrypt, a backup's restore).
pub(crate) fn change_always<P: AsRef<Path>>(paths: &[P]) -> Result<(), String> {
    strictly(|| change(paths))
}

/// `change` for a caller that returns an io error.
pub(crate) fn change_io<P: AsRef<Path>>(paths: &[P]) -> std::io::Result<()> {
    change(paths).map_err(std::io::Error::other)
}

/// The lock's own refusal, not a file another program or the game holds (xtra_ops::io): nothing can be tried past it.
pub(crate) fn refused(e: &str) -> bool {
    crate::xtra_ops::tagged(e) && e.contains(UNCHANGED)
}
const UNCHANGED: &str = " Nothing was changed.";

/// a refusal whose set could not all go back names what stayed; that is no refusal to retry, so it drops its tag
pub(crate) fn stayed(e: String, word: &str, names: &[String]) -> String {
    if names.is_empty() { e } else { format!("{} {word}: {}.", plain(e.replace(UNCHANGED, "")).trim_end_matches('.').to_string() + ".", names.join(", ")) }
}

static MODS: Mutex<Option<PathBuf>> = Mutex::new(None);
pub(crate) fn mods(dir: PathBuf) {
    *MODS.lock().unwrap_or_else(|e| e.into_inner()) = Some(dir);
}

/// The mods folder in use, None before the settings are read.
pub(crate) fn mods_folder() -> Option<PathBuf> {
    MODS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// `p` as a path in the library, when it lands there by another name (the folder a linked ~mods really is, say).
fn in_library(p: &Path, mods: &Path) -> Option<PathBuf> {
    let there = p.ancestors().find(|a| a.exists())?;
    let rest = p.strip_prefix(there).ok()?;
    let real = std::fs::canonicalize(there).ok()?;
    Some(mods.join(real.strip_prefix(std::fs::canonicalize(mods).ok()?).ok()?).join(rest))
}

/// a command's output path that points at a library mod, or a folder of them, is checked like any other change
pub(crate) fn output(p: &Path) -> Result<(), String> {
    output_in(p, MODS.lock().unwrap_or_else(|e| e.into_inner()).as_deref())
}

fn output_in(p: &Path, mods: Option<&Path>) -> Result<(), String> {
    // a path this cannot read plainly, inside a game folder or not
    if p.components().any(|c| matches!(c, Component::ParentDir)) {
        return change(&[p]);
    }
    let real = mods.and_then(|m| in_library(p, m));
    let p = real.as_deref().unwrap_or(p);
    if p.components().any(|c| c.as_os_str().to_string_lossy().starts_with(".repakxtra-") && c.as_os_str() != crate::xtra_builtins::FOLDER) {
        return Ok(());
    }
    match under_paks(p) {
        Some((_, rest)) if !rest.is_empty() => if p.is_dir() { folder(p) } else { change(&[p]) },
        _ => Ok(()),
    }
}

/// Whether this file is work the app made (staged or half-written), which the game never loads.
fn staged(p: &Path) -> bool {
    let name = p.file_name().map(|n| low(&n.to_string_lossy())).unwrap_or_default();
    crate::xtra_bundle::stem(&name) == name
        || p.components().any(|c| { let c = c.as_os_str().to_string_lossy(); c.starts_with(".repakxtra-") && c != crate::xtra_builtins::FOLDER })
}

/// A mod's own file (not work the app staged): what a plan's paths are checked by.
pub(crate) fn is_mod_file(p: &Path) -> bool {
    !staged(p)
}

fn name_is_used(p: &Path) -> bool {
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    let stem = crate::xtra_bundle::stem(name);
    PAKS.iter().chain(&[".utoc", ".ucas"]).any(|x| p.with_file_name(format!("{stem}{x}")).exists())
}

/// a new mod under a free name touches no mod, so installing one while the game runs stays possible
fn touched(moves: &[(PathBuf, PathBuf)], retire: &[PathBuf]) -> Vec<PathBuf> {
    let from = moves.iter().map(|m| &m.0).filter(|p| !staged(p));
    let to = moves.iter().map(|m| &m.1).filter(|p| !staged(p) && name_is_used(p));
    from.chain(to).chain(retire.iter().filter(|p| name_is_used(p))).cloned().collect()
}

/// Right before `moves` happen, with `retire` going to Recently deleted.
pub(crate) fn moves(moves: &[(PathBuf, PathBuf)], retire: &[PathBuf]) -> Result<(), String> {
    change(&touched(moves, retire))
}

/// Right before the folder `dir` is renamed, moved, or deleted: every mod in it, at any depth.
pub(crate) fn folder(dir: &Path) -> Result<(), String> {
    let w = world();
    if w.bypass || w.game.is_none() {
        return Ok(());
    }
    let mut files = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).map_err(|e| format!("{}: {e}", d.display()))? {
            let e = e.map_err(|e| format!("{}: {e}", d.display()))?;
            let t = e.file_type().map_err(|e| e.to_string())?;
            if t.is_dir() {
                stack.push(e.path());
            } else if t.is_symlink() || !staged(&e.path()) {
                files.push(e.path()); // a link is never matched, so it locks the folder
            }
        }
    }
    decide(&w, &files)
}

/// Whether the game runs, for what Galacta Mode never opens (Setup's loader and bypass files, plugins, Merge sounds).
pub(crate) fn game_open() -> bool {
    world().game.is_some()
}

/// A refusal in plain words, for a caller whose window shows them itself.
pub(crate) fn plain(e: String) -> String {
    ["[game_running] ", "[loaded] ", "[locked] "].iter().fold(e, |e, t| e.replace(t, ""))
}

/// the key Galacta's file names for loading and unloading mods, in words; F7 when the file cannot be read
/// Only a plain key name is shown, since the file is the game's
fn toggle_key(saved: &Path) -> String {
    let Ok(bytes) = std::fs::read(saved.join(TOGGLE)) else { return "F7".into() };
    let name = decode(&bytes).and_then(|t| t.trim().split_once('|').map(|(_, k)| k.trim().to_string()));
    match name {
        Some(k) if !k.is_empty() && k.len() <= 20 && k.bytes().all(|b| b.is_ascii_alphanumeric()) => {
            let mut out = String::new();
            for c in k.chars() {
                if c.is_ascii_uppercase() && out.ends_with(|p: char| p.is_ascii_lowercase()) {
                    out.push(' '); // Unreal's PageUp
                }
                out.push(c);
            }
            out
        }
        _ => "Galacta's mod toggle key".into(),
    }
}

/// What the interface shows: "open" (nothing is locked), "all", or "loaded" with the keys of the loaded mods.
#[derive(serde::Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    mode: &'static str,
    keys: Vec<String>,
    /// those of `keys` that are a mod loader (a renamed one too): the toggle key never unloads them
    loaders: Vec<String>,
    toggle_key: String,
}

/// the interface asks every 5 s, so the answer is kept per list and game session, unless a file could not be read
fn loaders_of(paks: &Path, keys: &[String], game: Option<u64>) -> Vec<String> {
    type Last = (PathBuf, Vec<String>, Option<u64>, Vec<String>);
    static LAST: Mutex<Option<Last>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    match &*last {
        Some((p, k, g, found)) if !cfg!(test) && p == paks && k == keys && *g == game => found.clone(),
        _ => {
            let at = |k: &String| paks.join(format!("{k}.pak"));
            let maybe: Vec<&String> = keys.iter().filter(|k| loader_at(&at(k))).collect();
            let found: Vec<String> = maybe.iter().filter(|k| holds_loader(&at(k))).map(|k| k.to_string()).collect();
            *last = (found.len() == maybe.len()).then(|| (paks.to_path_buf(), keys.to_vec(), game, found.clone()));
            found
        }
    }
}

fn status(w: &World, mods: &Path) -> Status {
    let toggle_key = toggle_key(&w.saved);
    if w.bypass || w.game.is_none() {
        return Status { mode: "open", keys: Vec::new(), loaders: Vec::new(), toggle_key };
    }
    let state = under_paks(mods).filter(|(_, r)| r.len() == 1).and_then(|(paks, r)| loaded(w, &paks, &r[0], &mut Disk::default(), true));
    let mode = if state.is_some() { "loaded" } else { "all" };
    let mut keys: Vec<String> = state.iter().flat_map(|s| s.keys.iter().cloned()).collect();
    keys.sort();
    let loaders = state.map(|s| loaders_of(&s.paks, &keys, w.game)).unwrap_or_default();
    Status { mode, keys, loaders, toggle_key }
}

#[tauri::command]
pub async fn xtra_lock_status(app: tauri::AppHandle, state: State<'_, Arc<Mutex<crate::AppState>>>) -> Result<Status, String> {
    let mods = state.lock().unwrap().game_path.clone();
    crate::blocking(move || {
        watch(&app);
        Ok(status(&shown_world(), &mods))
    }).await
}

/// the Saved folder may not exist until the game's first run, so each status read retries the watch until it works
fn watch(app: &tauri::AppHandle) {
    static WATCHER: Mutex<Option<RecommendedWatcher>> = Mutex::new(None);
    let mut slot = WATCHER.lock().unwrap_or_else(|e| e.into_inner());
    let dir = saved_dir();
    if slot.is_some() || !dir.is_dir() {
        return;
    }
    let (app, names) = (app.clone(), [OsString::from(STATE), OsString::from(TOGGLE)]);
    let made = notify::recommended_watcher(move |r: notify::Result<notify::Event>| {
        let ours = |p: &PathBuf| p.file_name().is_some_and(|n| names.iter().any(|x| n.eq_ignore_ascii_case(x)));
        if r.is_ok_and(|e| !matches!(e.kind, EventKind::Access(_)) && e.paths.iter().any(ours)) {
            let _ = app.emit("galacta_mod_state_changed", ());
        }
    }).and_then(|mut w| w.watch(&dir, RecursiveMode::NonRecursive).map(|_| w));
    match made {
        Ok(w) => *slot = Some(w),
        Err(e) => log::warn!("Galacta's mod state is not watched, so its lock updates every few seconds: {e}"),
    }
}

#[cfg(test)]
mod poll_tests {
    use super::*;

    #[test]
    fn the_polls_reading_serves_only_the_status() {
        polled(&[(0, 7), (50, 8)]);
        assert_eq!(shown_world().game, Some(0), "one unreadable start makes it unreadable");
        polled(&[(40, 7), (50, 8)]);
        assert_eq!(shown_world().game, Some(50));
        assert_eq!(world().game, None, "the check before a change asks for itself");
        *POLL.lock().unwrap() = Instant::now().checked_sub(Duration::from_secs(2)).map(|at| (at, Some(50)));
        assert_eq!(shown_world().game, None, "an old reading is not used");
    }
}

#[cfg(test)]
pub(crate) mod test {
    use super::*;
    use std::cell::RefCell;

    /// A state a test sets: game start, the Saved folder, the two settings.
    #[derive(Clone, Default)]
    pub struct Game {
        pub started: Option<u64>,
        pub saved: PathBuf,
        pub galacta_mode: bool,
        pub bypass: bool,
    }
    type Step = (Game, Option<Box<dyn Fn()>>);
    thread_local!(static SCRIPT: RefCell<Vec<Step>> = const { RefCell::new(Vec::new()) });

    pub(super) fn next() -> World {
        let step = SCRIPT.with(|s| {
            let mut s = s.borrow_mut();
            if s.len() > 1 { let g = s.remove(0); Some((g.0, g.1)) } else { s.first().map(|g| (g.0.clone(), None)) }
        });
        let (g, after) = step.unwrap_or_default();
        if let Some(f) = after {
            f(); // what changes before this check reads the world
        }
        World { bypass: g.bypass, galacta_mode: g.galacta_mode, game: g.started, saved: g.saved }
    }

    /// Runs `f` with these answers, one a check, the last one staying.
    pub fn with<T>(games: Vec<Game>, f: impl FnOnce() -> T) -> T {
        SCRIPT.with(|s| *s.borrow_mut() = games.into_iter().map(|g| (g, None)).collect());
        let out = f();
        SCRIPT.with(|s| s.borrow_mut().clear());
        out
    }

    /// A fake game folder and Saved folder: `paks`, `mods` (...\Paks\~mods), and the game started a minute ago.
    pub struct Fake {
        pub dir: tempfile::TempDir,
        pub mods: PathBuf,
        pub game: Game,
    }
    impl Fake {
        pub fn new(files: &[&str]) -> Fake {
            let dir = tempfile::tempdir().unwrap();
            let mods = dir.path().join("Marvel").join("Content").join("Paks").join("~mods");
            let saved = dir.path().join("Saved");
            std::fs::create_dir_all(&mods).unwrap();
            std::fs::create_dir_all(&saved).unwrap();
            let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
            let f = Fake { dir, mods, game: Game { started: Some(now - 60), saved, galacta_mode: true, bypass: false } };
            for x in files {
                let p = f.mods.join(x);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(p, x).unwrap();
            }
            f
        }
        pub fn p(&self, n: &str) -> PathBuf {
            n.split('/').fold(self.mods.clone(), |d, c| d.join(c))
        }
        pub fn state(&self, text: &str) {
            std::fs::write(self.game.saved.join(STATE), text).unwrap();
        }
        /// Galacta has these loaded ("Sub/A_P" for ~mods\Sub\A_P.pak).
        pub fn loaded(&self, stems: &[&str]) {
            self.state(&format!("mounted|{}|end", stems.iter().map(|s| format!("../../../Marvel/Content/Paks/~mods/{s}.pak")).collect::<Vec<_>>().join("|")));
        }
        pub fn run<T>(&self, f: impl FnOnce() -> T) -> T {
            with(vec![self.game.clone()], f)
        }
        /// Every file under the mods folder with its bytes, to prove a refusal changed nothing.
        pub fn tree(&self) -> Vec<(PathBuf, Vec<u8>)> {
            let mut v: Vec<_> = walkdir::WalkDir::new(&self.mods).into_iter().flatten().filter(|e| e.file_type().is_file())
                .map(|e| (e.path().to_path_buf(), std::fs::read(e.path()).unwrap())).collect();
            v.sort();
            v
        }
    }

    /// No game runs, and `act` happens right before the `n`th check of `run`: what another program does in between.
    pub fn before_check<T>(n: usize, act: impl Fn() + 'static, run: impl FnOnce() -> T) -> T {
        let mut steps: Vec<Step> = (1..n).map(|_| (Game::default(), None)).collect();
        steps.push((Game::default(), Some(Box::new(act))));
        steps.push((Game::default(), None));
        SCRIPT.with(|s| *s.borrow_mut() = steps);
        let out = run();
        assert_eq!(SCRIPT.with(|s| std::mem::take(&mut *s.borrow_mut())).len(), 1, "it must happen within this run");
        out
    }

    /// Two answers: unloaded for the first `n` checks, then loaded (the toggle key pressed in between).
    pub fn pressed_after(f: &Fake, n: usize, stems: &[&str], run: impl FnOnce()) {
        f.state("unmounted|end");
        let text = format!("mounted|{}|end", stems.iter().map(|s| format!("../../../Marvel/Content/Paks/~mods/{s}.pak")).collect::<Vec<_>>().join("|"));
        let file = f.game.saved.join(STATE);
        let mut steps: Vec<Step> = (0..n).map(|_| (f.game.clone(), None)).collect();
        steps.push((f.game.clone(), Some(Box::new(move || std::fs::write(&file, &text).unwrap()))));
        steps.push((f.game.clone(), None));
        SCRIPT.with(|s| *s.borrow_mut() = steps);
        run();
        let left = SCRIPT.with(|s| std::mem::take(&mut *s.borrow_mut())).len();
        assert_eq!(left, 1, "the key press must fall between two checks of this run");
    }
}

#[cfg(test)]
mod tests {
    use super::test::*;
    use super::*;

    const A: [&str; 3] = ["A_9999999_P.pak", "A_9999999_P.utoc", "A_9999999_P.ucas"];

    fn is_all(e: &Result<(), String>) -> bool {
        e.as_ref().is_err_and(|e| e.contains("[game_running] Marvel Rivals is running"))
    }
    fn is_loaded(e: &Result<(), String>) -> bool {
        e.as_ref().is_err_and(|e| e.contains("[loaded]"))
    }

    #[test]
    fn the_state_file_parses_only_when_it_is_whole() {
        assert_eq!(parse("mounted|../a.pak|../b.pak|end\r\n"), Some(vec!["../a.pak", "../b.pak"]));
        assert_eq!(parse("mounted||end"), Some(vec![]));
        assert_eq!(parse("unmounted|end"), Some(vec![]));
        for bad in ["", "end", "|end", "mounted", "mounted|", "mounted|../a.pak", "mounted|../a.pak|en", "mounted|../a.pak|end|more", "unmounted|../a.pak|end", "Mounted|end", "loading|end"] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
        let wide: Vec<u8> = [0xFF, 0xFE].into_iter().chain("unmounted|end".encode_utf16().flat_map(|u| u.to_le_bytes())).collect();
        assert_eq!(decode(&wide).as_deref(), Some("unmounted|end"));
        assert_eq!(decode(&wide[..wide.len() - 1]), None, "cut inside a character");
        assert_eq!(decode(b"\xEF\xBB\xBFmounted||end").as_deref(), Some("mounted||end"));
        assert_eq!(decode(b"mounted|\xE9.pak|end"), None, "a name that does not decode");
    }

    #[test]
    fn the_toggle_key_is_a_plain_key_name() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(toggle_key(d.path()), "F7");
        for (text, shown) in [("5|L", "L"), ("3|PageUp\r\n", "Page Up"), ("1|F8", "F8"), ("F7", "Galacta's mod toggle key"), ("0|", "Galacta's mod toggle key"), ("0|<b>x</b>", "Galacta's mod toggle key")] {
            std::fs::write(d.path().join(TOGGLE), text).unwrap();
            assert_eq!(toggle_key(d.path()), shown);
        }
    }

    #[test]
    fn only_loaded_mods_are_locked_and_each_by_every_file() {
        let f = Fake::new(&["A_9999999_P.pak", "A_9999999_P.utoc", "A_9999999_P.ucas", "Sub.Dir/B_P.bak_repak", "C.v2_P.pak.bak_repak"]);
        f.state("mounted|../../../Marvel/Content/Paks/~mods/a_9999999_p.PAK|..\\..\\..\\marvel\\content\\paks\\~MODS\\Sub.Dir\\B_P.pak|../../../Marvel/Content/Paks/PG_Root_P.pak|end");
        f.run(|| {
            for x in A {
                assert!(is_loaded(&change(&[f.p(x)])), "{x}");
            }
            assert!(is_loaded(&change(&[f.p("A_9999999_P.bak_repak")])), "its off name is the same mod");
            assert!(is_loaded(&change(&[f.p("sub.dir/b_p.utoc")])), "case does not matter");
            assert_eq!(change(&[f.p("C.v2_P.pak.bak_repak")]), Ok(()));
            let e = change(&[f.p("C.v2_P.pak.bak_repak"), f.p("A_9999999_P.pak"), f.p("Sub.Dir/B_P.bak_repak")]).unwrap_err();
            assert!(e.contains("The game has A and B_P loaded. Press F7 in the game"), "{e}");
            let s = status(&world(), &f.mods);
            assert_eq!((s.mode, s.keys), ("loaded", vec!["~mods/a_9999999_p".to_string(), "~mods/sub.dir/b_p".to_string()]));
        });
        f.loaded(&["C.v2_P"]);
        f.run(|| assert!(is_loaded(&change(&[f.p("C.v2_P.pak.bak_repak")])), "the off copy with both extensions is the mod C.v2_P"));
        f.state("unmounted|end");
        f.run(|| assert_eq!(change(&[f.p(A[0]), f.p("Sub.Dir/B_P.bak_repak")]), Ok(())));
    }

    #[test]
    fn anything_uncertain_locks_everything() {
        let f = Fake::new(&["A_9999999_P.pak", "Free_P.pak", "Sub/B_P.pak"]);
        let free = || f.run(|| change(&[f.p("Free_P.pak")]));
        f.state("unmounted|end");
        assert_eq!(free(), Ok(()));
        let one = |p: &str| format!("mounted|{p}|end");
        for (why, text) in [
            ("empty", String::new()),
            ("cut short", "mounted|../../../Marvel/Content/Paks/~mods/A_9999999_P.pak".into()),
            ("a mod that is not in the library", one("../../../Marvel/Content/Paks/~mods/Gone_P.pak")),
            ("a mod in a folder that is not there", one("../../../Marvel/Content/Paks/~mods/Nope/A_9999999_P.pak")),
            ("another folder of Paks, which could be a link to this one", one("../../../Marvel/Content/Paks/LogicMods/A_9999999_P.pak")),
            ("another root", one("../../Marvel/Content/Paks/~mods/A_9999999_P.pak")),
            ("another drive", one("D:/Games/Marvel/Content/Paks/~mods/A_9999999_P.pak")),
            ("a path that climbs", one("../../../Marvel/Content/Paks/~mods/Sub/../A_9999999_P.pak")),
            ("not a pak", one("../../../Marvel/Content/Paks/~mods/A_9999999_P.utoc")),
            ("one good, one unknown", "mounted|../../../Marvel/Content/Paks/~mods/A_9999999_P.pak|what|end".into()),
        ] {
            f.state(&text);
            assert!(is_all(&free()), "{why}");
            assert_eq!(f.run(|| status(&world(), &f.mods).mode), "all", "{why}");
        }
        // the same mods by their full path are understood
        f.state(&one(&f.p("Sub/B_P.pak").to_string_lossy()));
        assert_eq!(free(), Ok(()));
        assert!(is_loaded(&f.run(|| change(&[f.p("Sub/B_P.pak")]))));
        std::fs::remove_file(f.game.saved.join(STATE)).unwrap();
        assert!(is_all(&free()));
        // the switch off, with a perfect file
        f.state("unmounted|end");
        with(vec![Game { galacta_mode: false, ..f.game.clone() }], || assert!(is_all(&change(&[f.p("Free_P.pak")]))));
        std::fs::write(f.p("!ProjectSigeon_9999999_P.utoc"), "x").unwrap();
        std::fs::write(f.p("!ProjectSigeon_9999999_P.pak"), "x").unwrap();
        assert!(is_all(&free()));
    }

    #[cfg(windows)]
    #[test]
    fn the_library_is_walked_for_another_loader_only_when_something_changed() {
        use std::os::windows::fs::OpenOptionsExt;
        let f = Fake::new(&["A_P.pak", "Sub/Deep/B_P.pak"]);
        let folders = [f.mods.parent().unwrap().to_path_buf(), f.mods.clone(), f.p("Sub"), f.p("Sub/Deep")];
        // as if nothing had changed for an hour
        let old = SystemTime::now() - Duration::from_secs(3600);
        let settle = |t: SystemTime| for d in &folders {
            std::fs::OpenOptions::new().write(true).custom_flags(0x0200_0000).open(d).unwrap().set_modified(t).unwrap();
        };
        let mut last = None;
        let (hint, whole) = (std::cell::Cell::new(true), std::cell::Cell::new(true));
        let mut walks = |game: u64, text: &str, soon: u64| {
            let mut walked = false;
            let mut walk = |m: &Path| { walked = true; let (on, folders, all) = crate::xtra_setup::other_loader_on(m); (on, folders, all && whole.get()) };
            let on = look_for_loader(&mut last, &f.mods, Some(game), text, hint.get(), Duration::from_secs(soon), &mut walk);
            (on, walked)
        };
        assert_eq!(walks(1, "a", 0), (false, true));
        assert!(walks(1, "a", 0).1, "it changed right before the walk, which can have missed it");
        settle(old);
        assert!(walks(1, "a", 0).1, "the times changed");
        assert_eq!(walks(1, "a", 0), (false, false), "nothing changed");
        hint.set(false);
        assert_eq!((walks(1, "a", 60).1, walks(1, "a", 0).1), (false, true), "a change to a mod goes by the last second's walk only");
        hint.set(true);
        whole.set(false);
        assert!(walks(2, "a", 0).1 && walks(2, "a", 0).1, "a folder could not be read: walked again each time");
        whole.set(true);
        walks(1, "a", 0);
        assert_eq!(walks(1, "a", 0), (false, false));
        assert!(walks(1, "b", 0).1, "the state file did");
        assert!(walks(2, "b", 0).1, "another game session");
        for loader in ["Sub/Deep/!ProjectSigeon_9999999_P.pak", "../!ProjectSigeon_9999999_P.pak"] {
            let l = f.p(loader);
            std::fs::write(&l, "x").unwrap();
            assert_eq!(walks(2, "b", 60), (false, false), "a second ago is soon enough");
            assert_eq!(walks(2, "b", 0), (true, true), "{loader}");
            std::fs::remove_file(&l).unwrap();
            assert_eq!(walks(2, "b", 0), (false, true), "{loader} gone");
            settle(old);
            walks(2, "b", 0);
        }
        std::fs::rename(f.p("Sub/Deep/B_P.pak"), f.p("Sub/Deep/ProjectSigeon.pak")).unwrap();
        assert_eq!(walks(2, "b", 0), (true, true), "renamed to one");
    }

    #[test]
    fn a_file_from_another_session_is_stale() {
        let f = Fake::new(&["Free_P.pak"]);
        f.state("unmounted|end");
        let file = f.game.saved.join(STATE);
        let at = std::fs::metadata(&file).unwrap().modified().unwrap().duration_since(UNIX_EPOCH).unwrap().as_secs();
        let started = |s: Option<u64>| with(vec![Game { started: s, ..f.game.clone() }], || change(&[f.p("Free_P.pak")]));
        assert_eq!(started(Some(at - 1)), Ok(()), "written after the game started");
        assert!(is_all(&started(Some(at))), "the same second could be before it");
        assert!(is_all(&started(Some(at + 1))), "older than the game");
        assert!(is_all(&started(Some(0))), "a start time that cannot be read");
        assert_eq!(started(None), Ok(()), "no game, no lock");
        std::fs::File::options().write(true).open(&file).unwrap().set_modified(SystemTime::now() + Duration::from_secs(3600)).unwrap();
        assert!(is_all(&started(Some(at - 1))), "from the future");
    }

    #[test]
    fn a_path_that_is_not_certainly_a_library_mod_is_locked() {
        let f = Fake::new(&["Free_P.pak", "Sub/B_P.pak"]);
        f.state("unmounted|end");
        let no = |p: PathBuf| assert!(is_all(&f.run(|| change(&[&p]))), "{}", p.display());
        no(f.dir.path().join("elsewhere").join("X_P.pak"));
        no(f.p("Sub").join("..").join("Free_P.pak"));
        no(f.mods.parent().unwrap().join("pakchunk0.pak"));
        no(f.p("Free_P.pak."));
        assert_eq!(f.run(|| change(&[f.p("Sub/New_P.pak"), f.p("NewFolder/X_P.pak")])), Ok(()), "a free name in this library");
        let other = Fake::new(&["O_P.pak"]);
        assert!(is_all(&f.run(|| change(&[f.p("Free_P.pak"), other.p("O_P.pak")]))), "two libraries in one change");
        #[cfg(windows)]
        {
            let link = f.p("Linked");
            let ok = crate::hidden_command("cmd").args(["/C", "mklink", "/J"]).arg(&link).arg(f.p("Sub")).output().is_ok_and(|o| o.status.success());
            assert!(ok, "a junction could not be made");
            no(f.p("Linked/B_P.pak"));
            f.loaded(&["Linked/B_P"]);
            no(f.p("Free_P.pak"));
        }
    }

    #[test]
    fn a_loader_stays_locked_and_the_bypass_opens_everything() {
        let f = Fake::new(&["!ProjectGalacta_9999999_P.pak", "Renamed_P.pak", "Odd_P.pak", "Free_P.pak"]);
        std::fs::write(f.p("Renamed_P.pak"), "Marvel/Content/Marvel/UI/WBP_Galacta.uasset").unwrap(); // the loader under another name
        std::fs::write(f.p("Odd_P.pak"), "unreadable").unwrap(); // it could be one
        f.state("unmounted|end");
        let no = |n: &str| assert!(f.run(|| change(&[f.p(n)])).is_err_and(|e| e.contains("[game_running] A mod loader stays loaded")), "{n}");
        no("!ProjectGalacta_9999999_P.pak");
        no("Renamed_P.pak");
        f.loaded(&["!ProjectGalacta_9999999_P", "Renamed_P", "Odd_P"]);
        no("!ProjectGalacta_9999999_P.pak"); // listed as loaded too: the key does not unload it
        no("Renamed_P.pak");
        let s = f.run(|| status(&world(), &f.mods));
        assert_eq!(s.loaders, ["~mods/!projectgalacta_9999999_p", "~mods/renamed_p"], "the interface says what unloads them, and calls no mod a loader that only could be one");
        f.state("unmounted|end");
        no("Odd_P.pak");
        no("!ProjectSigeon_9999999_P.pak"); // not there yet: a backup would bring it back
        f.loaded(&["Free_P"]);
        with(vec![Game { bypass: true, ..f.game.clone() }], || {
            assert_eq!(change(&[f.p("Free_P.pak"), f.p("!ProjectGalacta_9999999_P.pak")]), Ok(()));
            assert!(is_loaded(&change_always(&[f.p("Free_P.pak")])), "what never followed the bypass still does not");
        });
    }

    #[cfg(windows)]
    #[test]
    fn a_mod_something_has_open_is_locked_whatever_the_list_says() {
        use std::os::windows::fs::OpenOptionsExt;
        let f = Fake::new(&["A_P.pak", "A_P.ucas", "B_P.pak"]);
        f.state("unmounted|end"); // still the old list: the game is loading them again
        for share in [0u32, 1, 3] {
            let held = std::fs::OpenOptions::new().read(true).share_mode(share).open(f.p("A_P.ucas")).unwrap();
            f.run(|| {
                assert!(change(&[f.p("A_P.pak")]).is_err_and(|e| e.contains("[locked] A_P is open") && refused(&e)), "share {share}");
                assert_eq!(change(&[f.p("B_P.pak")]), Ok(()));
            });
            drop(held);
        }
        let reader = std::fs::File::open(f.p("A_P.ucas")).unwrap(); // the app's own reading, which lets it be renamed
        f.run(|| assert_eq!(change(&[f.p("A_P.pak")]), Ok(())));
        drop(reader);
    }

    #[test]
    fn a_new_mod_under_a_free_name_goes_in_while_everything_is_locked() {
        let f = Fake::new(&["A_9999999_P.pak", ".repakxtra-installing-1/New_P.pak"]);
        let stage = f.p(".repakxtra-installing-1/New_P.pak");
        f.run(|| {
            assert_eq!(moves(&[(stage.clone(), f.p("New_P.pak"))], &[]), Ok(()));
            assert!(is_all(&moves(&[(stage.clone(), f.p("A_9999999_P.utoc"))], &[])), "a name in use, by any of its files");
            assert!(is_all(&moves(&[(f.p("A_9999999_P.pak"), f.p("B_P.pak"))], &[])), "a mod that moves");
            assert!(is_all(&moves(&[(stage.clone(), f.p("New_P.pak"))], &[f.p("A_9999999_P.pak")])), "a mod that retires");
        });
    }

    #[test]
    fn a_callers_output_path_never_lands_on_a_loaded_mod() {
        let f = Fake::new(&["Sub/A_P.pak", "B_P.pak", ".repakxtra-encrypt-x/A_P.utoc"]);
        f.loaded(&["Sub/A_P"]);
        f.run(|| {
            for p in ["Sub/A_P.utoc", "Sub/A_P.pak", "Sub"] {
                assert!(is_loaded(&output(&f.p(p))), "{p}");
            }
            assert!(is_all(&output(&f.p("Other").join("..").join("Sub").join("A_P.pak"))));
            for p in ["B_P.pak", "New_P.utoc", ".repakxtra-encrypt-x/A_P.utoc"] {
                assert_eq!(output(&f.p(p)), Ok(()), "{p}");
            }
            assert_eq!(output(&f.dir.path().join("work").join("A_P.utoc")), Ok(()), "a run's own folder");
        });
        #[cfg(windows)]
        {
            // ~mods linked in from another folder, and a path that names that folder
            let g = Fake::new(&["A_P.pak", "A_P.ucas"]);
            let real = g.dir.path().join("real");
            std::fs::rename(&g.mods, &real).unwrap();
            assert!(crate::hidden_command("cmd").args(["/C", "mklink", "/J"]).arg(&g.mods).arg(&real).output().is_ok_and(|o| o.status.success()));
            g.loaded(&["A_P"]);
            g.run(|| {
                assert!(is_loaded(&change(&[g.p("A_P.pak")])), "the linked mods folder itself is read");
                assert!(is_loaded(&output_in(&real.join("A_P.ucas"), Some(&g.mods))), "its real folder is the same mod");
                assert_eq!(output_in(&g.dir.path().join("work").join("A_P.ucas"), Some(&g.mods)), Ok(()));
            });
        }
        assert!(refused("[loaded] x. Nothing was changed.") && !refused("[game_running] The game is open and is using this mod. Close the game, then try again."));
    }

    #[test]
    fn a_folder_is_locked_by_any_mod_in_it() {
        let f = Fake::new(&["Sub/Deep/A_P.pak", "Sub/Deep/A_P.ucas", "Sub/readme.txt", "Other/B_P.pak", "Empty/readme.txt"]);
        f.loaded(&["Sub/Deep/A_P"]);
        f.run(|| {
            assert!(is_loaded(&folder(&f.p("Sub"))));
            assert_eq!(folder(&f.p("Other")), Ok(()));
        });
        f.state("");
        f.run(|| {
            assert!(is_all(&folder(&f.p("Other"))));
            assert_eq!(folder(&f.p("Empty")), Ok(()), "no mod in it");
        });
    }
}
