//! repakxtra: the VFX Updater's steps on top of the upstream ones: a fresh temp folder per run, cached game assets, placing the fix

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::{Emitter, Manager, State, Window};

use crate::vfx_updater::models::VfxPipelineProgress;
use crate::vfx_updater::progress::{TauriVfxProgressSink, VfxProgressSink};
use crate::vfx_updater::uasset_tool::{run_vfx_uat_request, VfxUatRequest};
use crate::AppState;

/// read when the runtime starts, so it runs first in main, and a value the user set stays. Server GC only on PCs with 16 GB or more, since it holds more memory
/// Non-concurrent GC on every PC: the tool's threads wait on each other otherwise (400 materials took 3.9 s with it on, 2.3 s off), same bytes out
pub(crate) fn tune_dotnet_gc() {
    if std::env::var_os("DOTNET_gcConcurrent").is_none() {
        std::env::set_var("DOTNET_gcConcurrent", "0");
    }
    if std::env::var_os("DOTNET_gcServer").is_some() {
        return;
    }
    let mut sys = sysinfo::System::new();
    sys.refresh_memory();
    // 16 GB PCs report a little under 16 GB (15.9 here), so the line sits at 15
    if sys.total_memory() >= 15 * 1024 * 1024 * 1024 {
        std::env::set_var("DOTNET_gcServer", "1");
    }
}

/// an app closed mid-check leaves its work folder behind, so at start folders of runs no longer alive are removed
pub(crate) fn sweep_work_dirs() {
    sweep_in(&std::env::temp_dir().join("repak-x"));
    for e in std::fs::read_dir(base_dir()).into_iter().flatten().flatten() {
        if e.file_name().to_string_lossy().starts_with(RETIRED) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// Another repakxtra, Repak X, or dev copy is open: its updater run or game-file cache may be in use.
pub(crate) fn another_copy_runs() -> bool {
    use sysinfo::{ProcessRefreshKind, RefreshKind, System};
    let s = System::new_with_specifics(RefreshKind::new().with_processes(ProcessRefreshKind::new()));
    let me = sysinfo::Pid::from_u32(std::process::id());
    s.processes().iter().any(|(pid, p)| *pid != me && p.name().to_string_lossy().to_lowercase().starts_with("repak"))
}

/// Folders renamed to this prefix are no one's: sweep_work_dirs deletes them in the background.
const RETIRED: &str = "retired-";

/// the VFX folders a closed app left are renamed out of use first (a rename is instant, deleting gigabytes is not), so no check picks one up
/// The game's decoded files for older builds or mappings go, but the newest cache stays, so the next check does not decode the game again
pub(crate) fn retire_stale_vfx() {
    if !another_copy_runs() {
        retire_in(&base_dir());
    }
}

fn retire_in(base: &Path) {
    let mut vanilla: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    let mut doomed = Vec::new();
    for e in std::fs::read_dir(base).into_iter().flatten().flatten() {
        let (p, name) = (e.path(), e.file_name().to_string_lossy().to_string());
        if name.starts_with("run-") {
            doomed.push(p);
        } else if name.starts_with("vanilla-") {
            // last written: anything directly in it (index.json, extract, json, niagara_json)
            let t = std::fs::read_dir(&p).into_iter().flatten().flatten().filter_map(|c| c.metadata().ok())
                .filter_map(|m| m.modified().ok()).max().unwrap_or(std::time::UNIX_EPOCH);
            vanilla.push((t, p));
        }
    }
    vanilla.sort();
    vanilla.pop();
    doomed.extend(vanilla.into_iter().map(|(_, p)| p));
    for p in doomed {
        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let _ = std::fs::rename(&p, base.join(format!("{RETIRED}{name}"))); // a folder in use (open file) stays as it is
    }
}

/// a folder that outlives this call, for unpacked archives and hybrid merges, which span more than one command
pub(crate) fn run_work_dir(kind: &str) -> Result<PathBuf, String> {
    let root = std::env::temp_dir().join("repak-x").join(kind);
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let dir = tempfile::Builder::new().prefix(&format!("{}-", std::process::id())).tempdir_in(&root).map_err(|e| e.to_string())?;
    Ok(dir.into_path())
}

fn sweep_in(root: &Path) {
    use sysinfo::{Pid, ProcessRefreshKind, RefreshKind, System};
    let mut left: Vec<(PathBuf, u32)> = Vec::new();
    // every kind named <pid> or <pid>-<n>: a kind missing here leaks when the app closes mid-run
    for kind in ["xcheck", "xclass", "xlayout", "xmesh", "xanims", "xscan", "xdecoded", "pakhalf", "archives", "hybrid", "ko-out", "galacta"] {
        for e in std::fs::read_dir(root.join(kind)).into_iter().flatten().flatten() {
            // "<pid>" or "<pid>-<n>"
            let n = e.file_name().to_string_lossy().to_string();
            if let Ok(pid) = n.split('-').next().unwrap_or_default().parse::<u32>() {
                left.push((e.path(), pid));
            }
        }
    }
    if left.is_empty() {
        return;
    }
    let s = System::new_with_specifics(RefreshKind::new().with_processes(ProcessRefreshKind::new()));
    let me = std::process::id();
    for (dir, pid) in left {
        if pid != me && s.process(Pid::from_u32(pid)).is_none() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

fn base_dir() -> PathBuf {
    std::env::temp_dir().join("repak-x").join("xvfx")
}

/// The decoded files and the export guard must refer to the same stock payloads.
pub(crate) use crate::xtra_vfx_names::stock_generation as build_hash;

/// the one VFX run app-wide, held in the backend: runs share and clear one folder, so two must never overlap
/// Held with no time limit until its owner lets go, and let go when the window that took it closes
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct RunLock {
    token: String,
    window: String,
    name: Option<String>,
}
static RUN: Mutex<Option<RunLock>> = Mutex::new(None);
/// Told when a run lets go.
static FREED: std::sync::Condvar = std::sync::Condvar::new();
/// The Mod Updater page has an update on its way: from the press to its last bookkeeping, longer than the run lock.
static ON_ITS_WAY: AtomicBool = AtomicBool::new(false);
static LIBRARY_SCAN: AtomicBool = AtomicBool::new(false);

fn announce(app: &tauri::AppHandle) {
    let held = RUN.lock().unwrap().clone();
    let _ = app.emit("vfx_lock_changed", held);
}

/// Takes the run lock for `token` (one per run), or renews its name. False when another run holds it.
#[tauri::command(async)]
pub fn xtra_vfx_claim(window: Window, token: String, name: Option<String>) -> bool {
    let fresh = {
        let mut run = RUN.lock().unwrap();
        match run.as_mut() {
            Some(l) if l.token != token => return false,
            Some(l) => {
                l.name = name;
                false
            }
            None => {
                if LIBRARY_SCAN.load(Ordering::SeqCst) || ENDING.load(Ordering::SeqCst) != 0 || CLOSING.load(Ordering::SeqCst) { return false; }
                *run = Some(RunLock { token: token.clone(), window: window.label().to_string(), name });
                true
            }
        }
    };
    if fresh {
        // a window closed mid-run lets go of its lock
        let label = window.label().to_string();
        let app = window.app_handle().clone();
        window.on_window_event(move |e| {
            if matches!(e, tauri::WindowEvent::Destroyed) {
                let mut run = RUN.lock().unwrap();
                if run.as_ref().is_some_and(|l| l.window == label) {
                    *run = None;
                    drop(run);
                    announce(&app);
                }
            }
        });
        if !crate::xtra_previews::interrupt_texture_check() {
            xtra_vfx_release(window, token);
            return false;
        }
        // Closing the owner window can release the token while the texture check finishes.
        if !RUN.lock().unwrap().as_ref().is_some_and(|l| l.token == token) { return false; }
    }
    announce(window.app_handle());
    true
}

/// Lets go of the run lock, if `token` holds it.
#[tauri::command]
pub fn xtra_vfx_release(window: Window, token: String) {
    {
        let mut run = RUN.lock().unwrap();
        if run.as_ref().is_some_and(|l| l.token == token) {
            *run = None;
            FREED.notify_all();
        }
    }
    announce(window.app_handle());
}

/// A reloaded page lost the run it had started, so its window's lock goes with it.
#[tauri::command(async)]
pub fn xtra_vfx_page_loaded(window: Window) {
    if window.label() == "main" { ON_ITS_WAY.store(false, Ordering::SeqCst); }
    let lost = || RUN.lock().unwrap().clone().filter(|l| l.window == window.label());
    let Some(run) = lost() else { return };
    crate::xtra_vfx_engine::stop(); // what it read ahead goes before another run can start
    xtra_vfx_release(window, run.token);
}

/// prefs.ts setUpdateActive.
#[tauri::command]
pub fn xtra_vfx_active(on: bool) {
    let _run = RUN.lock().unwrap_or_else(|e| e.into_inner()); // a close checks both under it
    ON_ITS_WAY.store(on, Ordering::SeqCst);
    FREED.notify_all();
}

static CLOSING: AtomicBool = AtomicBool::new(false);

/// The main window was closed. True: a mod is being updated, so the window hides, the run stops, and the app closes once what already went in is saved.
pub(crate) fn close_waits(window: &Window) -> bool {
    if RUN.lock().unwrap().is_none() && !ON_ITS_WAY.load(Ordering::SeqCst) { return false; }
    let _ = window.hide();
    if CLOSING.swap(true, Ordering::SeqCst) { return true; }
    let _ = window.emit("repakxtra:vfx-stop", ()); // handoff.ts STOP_EVENT
    let window = window.clone();
    std::thread::spawn(move || {
        // the page saves the last mod's new name in the loadouts before it lets go of the lock
        let quiet = run_ended(&RUN, &FREED, &|| ON_ITS_WAY.load(Ordering::SeqCst), &moving, &|| crate::xtra_mutation::alone("closing the app").ok(), std::time::Duration::from_secs(10));
        std::mem::forget(quiet); // held to the end of the app, so no mod change starts while it closes
        let _ = window.destroy();
    });
    true
}

/// Whether a mod change runs now. `free` would say no: an update's own change shares its lock.
fn moving() -> bool {
    crate::xtra_mutation::era().is_none()
}

/// Waits until no run is held and no update is `on_its_way`, at most `patience` after the last moment files were being moved.
/// What `alone` gives keeps new mod changes out: None only when something other than a mod change holds on past `patience`.
fn run_ended<T, G>(run: &Mutex<Option<T>>, freed: &std::sync::Condvar, on_its_way: &dyn Fn() -> bool, moving: &dyn Fn() -> bool, alone: &dyn Fn() -> Option<G>, patience: std::time::Duration) -> Option<G> {
    let mut since = std::time::Instant::now();
    let mut held = run.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if moving() { since = std::time::Instant::now(); }
        let spent = since.elapsed() >= patience;
        if spent || held.is_none() && !on_its_way() {
            let quiet = alone();
            if quiet.is_some() || spent && !moving() { return quiet; }
        }
        held = freed.wait_timeout(held, std::time::Duration::from_millis(50)).unwrap_or_else(|e| e.into_inner()).0;
    }
}

/// a background scan takes no mod while an update, a user check or the game runs (the game's frame rate matters most), and keeps its progress per mod
/// It is asked only for a mod it has work for, so a no means work is left, noted for xtra_scan_stopped
pub(crate) fn background_may_run() -> bool {
    let _ = SCAN.try_with(|s| s.reads.store(true, std::sync::atomic::Ordering::SeqCst));
    let ok = !stopping();
    if ok {
        READ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    } else {
        note_stopped();
    }
    ok
}

/// Preview runs a user waits for. A background scan pauses between mods while one is open, at most `cap` from the first one
/// opening, so a scan still ends under previews that keep coming.
#[derive(Default)]
pub(crate) struct Busy(Mutex<(usize, Option<std::time::Instant>)>, std::sync::Condvar);

impl Busy {
    fn enter(&self) {
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        s.0 += 1;
        s.1.get_or_insert_with(std::time::Instant::now);
    }

    fn leave(&self) {
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        s.0 = s.0.saturating_sub(1);
        if s.0 == 0 {
            s.1 = None;
            self.1.notify_all();
        }
    }

    /// Returns once no preview is open, `cap` is spent, or `gone` says the scan ends.
    fn wait(&self, cap: std::time::Duration, gone: &dyn Fn() -> bool) {
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        // woken when the last preview closes, and every 25 ms to ask `gone`
        while !s.1.is_none_or(|t| t.elapsed() >= cap) && !gone() {
            s = self.1.wait_timeout(s, std::time::Duration::from_millis(25)).unwrap_or_else(|e| e.into_inner()).0;
        }
    }
}

static PREVIEWS: Busy = Busy(Mutex::new((0, None)), std::sync::Condvar::new());

/// Held while a preview the user asked for runs.
pub(crate) struct PreviewOpen;

pub(crate) fn preview_open() -> PreviewOpen {
    PREVIEWS.enter();
    PreviewOpen
}

impl Drop for PreviewOpen {
    fn drop(&mut self) {
        PREVIEWS.leave();
    }
}

/// A background scan's pause before its next mod (never mid-mod) while a preview runs.
pub(crate) fn yield_to_preview(gone: &dyn Fn() -> bool) {
    PREVIEWS.wait(std::time::Duration::from_secs(15), gone);
}

#[derive(Default)]
pub(crate) struct Scan {
    /// set once the Library was answered without it, so the scan ends even if a Resume comes first
    over: AtomicBool,
    /// until it reads mods with the tools, only Pause and Cancel stop it, so carried findings still get told
    reads: AtomicBool,
}
tokio::task_local! {
    static SCAN: Arc<Scan>;
}
/// The scans that were answered for and still end.
static ENDING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The scan this is part of, for the part of it that runs on another thread (`as_scan`).
pub(crate) fn this_scan() -> Arc<Scan> {
    SCAN.try_with(Arc::clone).unwrap_or_default()
}

pub(crate) async fn as_scan<T>(scan: Arc<Scan>, work: impl std::future::Future<Output = T>) -> T {
    SCAN.scope(scan, work).await
}

fn is_over() -> bool {
    SCAN.try_with(|s| s.over.load(std::sync::atomic::Ordering::SeqCst)).unwrap_or(false)
}

/// The header's Pause or Cancel is on, or this scan was stopped before.
pub(crate) fn held() -> bool {
    HELD.load(std::sync::atomic::Ordering::Relaxed) || is_over()
}

/// waits for stopped scans to finish before saving, since they would write back what was dropped
pub(crate) fn wait_for_ending() -> bool {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while ENDING.load(std::sync::atomic::Ordering::SeqCst) > 0 && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    ENDING.load(std::sync::atomic::Ordering::SeqCst) == 0
}

/// `stopping`, for the parts of this scan on other threads: they do not know which scan they are of. Once on, it stays on for them.
pub(crate) fn stopping_here() -> impl Fn() -> bool + Send + Sync + 'static {
    let this = this_scan();
    crate::xtra_scan_pass::latched(move || this.over.load(std::sync::atomic::Ordering::SeqCst) || stopping())
}

/// The background scans may not go on.
pub(crate) fn stopping() -> bool {
    held() || !background_free()
}

/// runs work until stop says otherwise. The tool run it waits for is ended, while a decode in progress finishes alone
/// None when stopped, and the work is dropped where it stands
async fn until<T>(stop: impl Fn() -> bool, work: impl std::future::Future<Output = T>) -> Option<T> {
    let mut work = std::pin::pin!(work);
    loop {
        match tokio::time::timeout(std::time::Duration::from_millis(50), &mut work).await {
            Ok(done) => return Some(done),
            Err(_) if stop() => return None,
            Err(_) => {}
        }
    }
}

/// a background scan's look at one mod, which a stop can end mid-way, since a large mod takes a minute
pub(crate) async fn unless_stopped<T>(work: impl std::future::Future<Output = T>) -> Option<T> {
    let done = until(stopping, work).await;
    if done.is_none() {
        note_stopped();
    }
    done
}

/// Work a scan does before it reads any mod, unless Pause or Cancel ends it.
pub(crate) async fn unless_held<T>(work: impl std::future::Future<Output = T>) -> Option<T> {
    let done = until(held, work).await;
    if done.is_none() {
        note_stopped();
    }
    done
}

/// Those of `paths`, in their order, that `left` finds work in, many asked at once. After Pause or Cancel all that were
/// not asked yet are among them, as is one whose files could not be asked: the scan's own look at each decides.
pub(crate) fn with_work(paths: Vec<String>, left: impl Fn(&Path) -> bool + Sync) -> Vec<String> {
    use rayon::prelude::*;
    let this = this_scan();
    let over = || HELD.load(Ordering::Relaxed) || this.over.load(Ordering::SeqCst);
    let ask = |p: &String| over() || std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| left(Path::new(p)))).unwrap_or(true);
    tokio::task::block_in_place(|| paths.into_par_iter().filter(ask).collect())
}

/// the answer comes within a second of a stop: a part that cannot end mid-way (400 materials in one go) finishes alone
pub(crate) async fn answered(app: tauri::AppHandle, scan: impl std::future::Future<Output = Result<usize, String>> + Send + 'static) -> Result<usize, String> {
    let this: Arc<Scan> = Arc::default();
    let stop = || held() || (this.reads.load(std::sync::atomic::Ordering::SeqCst) && !background_free());
    let scan = match ended_soon(stop, tauri::async_runtime::spawn(as_scan(this.clone(), scan))).await {
        Ok(done) => return done.map_err(|e| e.to_string())?,
        Err(ending) => ending,
    };
    this.over.store(true, std::sync::atomic::Ordering::SeqCst);
    ENDING.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    note_stopped();
    tauri::async_runtime::spawn(async move {
        let found = scan.await;
        ENDING.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        if matches!(found, Ok(Ok(found)) if found > 0) {
            let _ = app.emit("xtra-verdicts-changed", ()); // brokenMods.ts VERDICTS_CHANGED
        }
        if stopping() {
            release_scan_tools(); // the run's end came before this scan's
        }
    });
    Ok(0)
}

/// `run` to its end, or itself when it still runs 0.7 s after `stop` said so.
async fn ended_soon<T>(stop: impl Fn() -> bool, mut run: tauri::async_runtime::JoinHandle<T>) -> Result<tauri::Result<T>, tauri::async_runtime::JoinHandle<T>> {
    let mut since = None;
    loop {
        match tokio::time::timeout(std::time::Duration::from_millis(50), &mut run).await {
            Ok(done) => return Ok(done),
            Err(_) if !stop() => since = None,
            Err(_) if since.get_or_insert_with(std::time::Instant::now).elapsed().as_millis() < 700 => {}
            Err(_) => return Err(run),
        }
    }
}

/// a scan's turn: waits for a stopped scan still ending, and gives up after 20 s or on Pause
/// None: another scan runs, or Pause ended the wait
pub(crate) async fn turn(one: &'static tokio::sync::Mutex<()>) -> Option<tokio::sync::MutexGuard<'static, ()>> {
    until(held, tokio::time::timeout(std::time::Duration::from_secs(20), one.lock())).await?.ok()
}

/// a stopped scan's folder goes only once the tool is done with the file it was writing there
pub(crate) fn drop_work(work: PathBuf) {
    if STOPPED.load(std::sync::atomic::Ordering::Relaxed) || is_over() {
        std::thread::spawn(move || {
            crate::xtra_uat_cli::wait_idle();
            let _ = std::fs::remove_dir_all(work);
        });
    } else {
        let _ = std::fs::remove_dir_all(work);
    }
}

/// background work outside the checks (xtra_fingerprints.rs), which the header's Pause does not stop
pub(crate) fn background_free() -> bool {
    xtra_vfx_lock().is_none() && !crate::xtra_vfx_check::user_checking() && !game_running()
}

static GAME_SEEN: Mutex<Option<(std::time::Instant, bool)>> = Mutex::new(None);

/// listing every process per mod was slow for a 200-mod scan, so the answer is reused for 2 s
pub(crate) fn game_running() -> bool {
    let mut last = GAME_SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, running)) = *last {
        if at.elapsed() < std::time::Duration::from_secs(2) {
            return running;
        }
    }
    let running = crate::is_game_process_running();
    *last = Some((std::time::Instant::now(), running));
    running
}

/// the app's game poll shares its fresh answer, so the scan it resumes on a close never reads a stale "running"
pub(crate) fn note_game(running: bool) {
    *GAME_SEEN.lock().unwrap_or_else(|e| e.into_inner()) = Some((std::time::Instant::now(), running));
}

/// A mod file Windows reports in use (os error 32), in plain words: the game holds every mod it loaded open.
pub(crate) fn in_use_message(e: &std::io::Error) -> Option<String> {
    (e.raw_os_error() == Some(32)).then(|| if game_running() {
        "The game is open and is using this mod. Close the game, then try again.".to_string()
    } else {
        "Another program is using this mod file. If the game just closed, wait a few seconds, then try again.".to_string()
    })
}

/// set when a background scan stopped with mods left, so brokenMods.ts treats the run as unfinished
static STOPPED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// repakxtra: the header's Pause or Cancel stops the background checks, even mid-mod, until Resume or a forced refresh
static HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) const LIST_PAUSED: &str = "List paused. Resume the scan in the Library.";
static PAUSES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub(crate) fn list_stop() -> impl Fn() -> bool + Copy {
    use std::sync::atomic::Ordering::SeqCst;
    let epoch = PAUSES.load(SeqCst);
    let started_held = HELD.load(SeqCst);
    move || started_held || HELD.load(SeqCst) || epoch != PAUSES.load(SeqCst)
}

#[tauri::command]
pub fn xtra_scan_hold(app: tauri::AppHandle, on: bool) {
    if HELD.swap(on, std::sync::atomic::Ordering::SeqCst) != on {
        if on { PAUSES.fetch_add(1, std::sync::atomic::Ordering::SeqCst); }
        let _ = app.emit("scan-hold-changed", on);
    }
    if on {
        crate::xtra_previews::pause_texture_check();
    }
}

pub(crate) fn note_stopped() {
    // a scan that was answered for has said so already, and says nothing about the run that may have started since
    if is_over() {
        return;
    }
    STOPPED.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// reports and clears an early stop; unread class listings count however old, since a listing starts before its run
#[tauri::command(async)]
pub fn xtra_scan_stopped(start: Option<bool>) -> bool {
    if start == Some(true) {
        // Reserve the full scan under the repair lock, including the gaps between scan stages.
        let run = RUN.lock().unwrap();
        if run.is_some() { return true; }
        LIBRARY_SCAN.store(true, Ordering::SeqCst);
        STOPPED.store(false, Ordering::Relaxed);
        return false;
    }
    STOPPED.swap(false, std::sync::atomic::Ordering::Relaxed) | crate::xtra_broken::marks_left()
}

/// called when a check run ends: releases the command line and the tool's heap now, not after the idle timeout
#[tauri::command(async)]
pub fn xtra_scan_release() {
    LIBRARY_SCAN.store(false, Ordering::SeqCst);
    release_scan_tools();
}

fn release_scan_tools() {
    if RUN.lock().unwrap_or_else(|e| e.into_inner()).is_none() {
        crate::xtra_uat_cli::reset_idle(); // never one at work for someone else: a built-in's build held the whole app here
    }
    if READ.load(std::sync::atomic::Ordering::Relaxed) != COLLECTED.load(std::sync::atomic::Ordering::Relaxed) {
        collect();
    }
}

/// How often the background scans were let read on, and at which count the tool's heap was last collected.
static READ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static COLLECTED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// with no work left there is no next collection, so this forces one to return the tool's heap to Windows
fn collect() {
    let read = READ.load(std::sync::atomic::Ordering::Relaxed);
    std::thread::spawn(move || {
        // an update run or a manual check reads with the same tool: once they end
        while xtra_vfx_lock().is_some() || crate::xtra_vfx_check::user_checking() {
            std::thread::sleep(std::time::Duration::from_secs(5));
        }
        // a scan that took a mod meanwhile asks again when it ends
        if READ.load(std::sync::atomic::Ordering::Relaxed) == read && COLLECTED.fetch_max(read, std::sync::atomic::Ordering::Relaxed) < read {
            if uasset_toolkit::started() { let _ = uasset_toolkit::invoke_json(r#"{"action":"collect"}"#); }
            give_back_heap();
        }
    });
}

/// freed room in the app's heap goes back to Windows, since the checks read gigabytes of JSON and the pages stay
fn give_back_heap() {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetProcessHeap() -> isize;
            fn HeapCompact(heap: isize, flags: u32) -> usize;
            fn HeapSetInformation(heap: isize, class: i32, info: *const [u32; 2], len: usize) -> i32;
        }
        // HeapOptimizeResources: every heap's caches of freed blocks go first. Both calls only give back free memory
        unsafe {
            HeapSetInformation(0, 3, &[1, 0], 8);
            HeapCompact(GetProcessHeap(), 0);
        }
    }
}

/// Who holds the run lock, if anyone.
#[tauri::command]
pub fn xtra_vfx_lock() -> Option<RunLock> {
    RUN.lock().unwrap().clone()
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct VfxDirs {
    mod_extract: String,
    mod_json: String,
    edited_json: String,
    final_uassets: String,
    stage: String,
    /// The game's own assets for this game build, shared by every run until the game updates
    vanilla_extract: String,
    vanilla_json: String,
    /// Which asset keys the vanilla folders already hold (or the game lacks): custom/vfx/pipeline.ts reads and writes it
    vanilla_index: String,
}

/// Run ids become folder names.
fn valid_run_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

pub(crate) fn repair_stage(id: &str) -> Result<PathBuf, String> {
    if !valid_run_id(id) { return Err("Invalid VFX run".into()); }
    Ok(base_dir().join(format!("run-{id}")).join("stage/fixed.utoc"))
}

/// The file build.ps1 and dev.ps1 write beside the UAssetTool builds: the source they were built from.
pub(crate) const TOOL_SOURCE: &str = "UAssetTool.source";

/// repakxtra: identified by the source they were built from (TOOL_SOURCE beside the first tool that has one), else by their bytes
/// .NET builds of one source differ byte for byte, so a rebuild would rescan every mod. A real change to the tools changes the source
fn tools_id(tools: &[PathBuf]) -> Result<String, String> {
    if let Some(stamp) = tools.iter().find_map(|t| std::fs::read_to_string(t.with_file_name(TOOL_SOURCE)).ok()).filter(|s| !s.trim().is_empty()) {
        // its last line: how the tools read files (apply.ps1 Get-UatReadId), the same for both editions of one version
        return Ok(format!("source {}", stamp.trim().lines().last().unwrap_or_default().trim()));
    }
    // no tool on this PC: every record is this app's own reading, which the next launch can use too
    if tools.iter().all(|t| matches!(t.try_exists(), Ok(false))) { return Ok("no tool".into()) }
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    for path in tools {
        h.update(std::fs::read(path).map_err(|e| e.to_string())?);
    }
    Ok(format!("bytes {:x}", h.finalize()))
}

/// How parser_id starts when the tools could not be read: another id at each start.
pub(crate) const NO_PARSER: &str = "unavailable-";

/// The decoder tools (tools_id) and the comparison schema, pinned for this process like the loaded native library.
pub(crate) fn parser_id() -> &'static str {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(|| {
        use sha2::{Digest, Sha256};
        let fingerprint = || -> Result<String, String> {
            let dll = uasset_toolkit::native_library_path().map_err(|e| e.to_string())?;
            let tools: Vec<PathBuf> = std::iter::once(PathBuf::from(dll)).chain(crate::xtra_uat_cli::cli()).collect();
            let mut h = Sha256::new();
            h.update(env!("REPAKXTRA_DECODE_LOGIC"));
            h.update(tools_id(&tools)?);
            Ok(format!("{:x}", h.finalize()))
        };
        fingerprint().unwrap_or_else(|_| {
            // An unreadable parser must never reuse another launch's decoded data or verdicts.
            format!("{NO_PARSER}{}-{:?}", std::process::id(), std::time::SystemTime::now())
        })
    })
}

/// Decoded data depends on both the mappings and parser, even when the game has not updated.
pub(crate) fn usmap_hash(usmap: &str) -> String {
    decode_key(usmap, parser_id())
}

fn decode_key(usmap: &str, parser: &str) -> String {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    parser.hash(&mut h);
    usmap.to_lowercase().hash(&mut h);
    crate::xtra_usmap_diff::content_id(Path::new(usmap)).hash(&mut h);
    format!("{:016x}", h.finish())
}

/// The game's own assets for this game build and USMAP, shared by every run (and the Niagara layout check).
pub(crate) fn vanilla_dir(game_paks: &str, usmap: &str) -> Option<PathBuf> {
    Some(vanilla_for(&build_hash(Path::new(game_paks))?, usmap))
}

pub(crate) fn vanilla_for(build: &str, usmap: &str) -> PathBuf {
    base_dir().join(format!("vanilla-{build}-{}", usmap_hash(usmap)))
}

fn sweep_caches(base: &Path, vanilla: &Path) {
    for e in std::fs::read_dir(base).into_iter().flatten().flatten() {
        let p = e.path();
        if p != vanilla && p.is_dir() && e.file_name().to_string_lossy().starts_with("vanilla-") {
            let _ = std::fs::remove_dir_all(&p);
        }
    }
}

fn make_dirs(game_paks: &str, run_id: &str, usmap: &str) -> Result<VfxDirs, String> {
    if !valid_run_id(run_id) {
        return Err(format!("Invalid run id: {run_id}"));
    }
    let base = base_dir();
    let run = base.join(format!("run-{run_id}"));
    let vanilla = vanilla_dir(game_paks, usmap).ok_or("The game's files are incomplete. Finish updating the game first.")?;
    // other game builds and USMAPs are swept, since their decodes would hand out wrong files. Other runs stay, as a batch's packed update waits in its folder
    // Each run removes its own folder when it ends (xtra_vfx_run_done), and retire_stale_vfx clears what a closed app left
    sweep_caches(&base, &vanilla);
    let _ = crate::vfx_updater::file_ops::cleanup_vfx_temp_directories(); // the upstream updater's rvfx_* leftovers
    let _ = std::fs::remove_dir_all(&run);
    let s = |p: PathBuf| -> Result<String, String> {
        std::fs::create_dir_all(&p).map_err(|e| format!("Could not create {}: {e}", p.display()))?;
        Ok(p.to_string_lossy().replace('\\', "/"))
    };
    Ok(VfxDirs {
        mod_extract: s(run.join("mod_extract"))?,
        mod_json: s(run.join("mod_json"))?,
        edited_json: s(run.join("edited_json"))?,
        final_uassets: s(run.join("final_uassets"))?,
        stage: s(run.join("stage"))?,
        vanilla_extract: s(vanilla.join("extract"))?,
        vanilla_json: s(vanilla.join("json"))?,
        vanilla_index: vanilla.join("index.json").to_string_lossy().replace('\\', "/"),
    })
}

/// preloads the game's containers when the VFX Updater opens, saving about 7 s on the first mod
#[tauri::command]
pub async fn xtra_vfx_warm(game_paks: String) {
    // the native route starts UAssetTool only once a mod leaves it files
    if !crate::xtra_native_route::enabled() {
        warm(game_paks).await;
    }
}

pub(crate) async fn warm(game_paks: String) {
    let Ok(dir) = run_work_dir("xscan") else { return };
    let req = crate::vfx_updater::uasset_tool::VfxUatRequest {
        action: "extract_iostore_legacy",
        game_paks: Some(game_paks),
        output_path: Some(dir.to_string_lossy().to_string()),
        filter_patterns: Some(vec!["repakxtra-warm-matches-nothing".to_string()]),
        with_deps: Some(false),
        ..Default::default()
    };
    let _ = crate::xtra_uat_cli::extract(&req).await;
    let _ = std::fs::remove_dir_all(dir);
}

/// xtra_vfx_warm for a window that does not know the game's folder (the Galacta converter): from the app's own.
#[tauri::command]
pub async fn xtra_tool_warm(state: tauri::State<'_, std::sync::Arc<std::sync::Mutex<crate::AppState>>>) -> Result<(), String> {
    if let Some(paks) = to_warm(crate::xtra_native_route::enabled(), || crate::xtra_ko::paks(&state))? {
        warm(paks.to_string_lossy().into_owned()).await;
    }
    Ok(())
}

/// The game folder UAssetTool is started on ahead of a conversion. None while our own code converts first: it starts only for a mod left to it.
fn to_warm(native: bool, paks: impl FnOnce() -> Result<PathBuf, String>) -> Result<Option<PathBuf>, String> {
    if native { Ok(None) } else { paks().map(Some) }
}

/// A finished run's folder (its update is placed or dropped by now).
fn run_done(run_id: &str) {
    if valid_run_id(run_id) {
        let run = base_dir().join(format!("run-{run_id}"));
        let retired = run.with_file_name(format!("{RETIRED}run-{run_id}"));
        if std::fs::rename(&run, &retired).is_ok() {
            std::thread::spawn(move || { let _ = std::fs::remove_dir_all(retired); });
        } else {
            let _ = std::fs::remove_dir_all(run);
        }
        crate::xtra_container_write::unhand_ended();
    }
}

#[tauri::command(async)]
pub fn xtra_vfx_run_done(run_id: String) {
    run_done(&run_id)
}

#[tauri::command(async)]
pub fn xtra_vfx_dirs(game_paks: String, run_id: String, usmap_path: Option<String>) -> Result<VfxDirs, String> {
    make_dirs(&game_paks, &run_id, usmap_path.as_deref().unwrap_or(""))
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Detected {
    /// "material_instance", "blueprint" or "other"
    kind: &'static str,
    class: Option<String>,
    /// Why the tool could not read it (then kind is "other": it passes through as it was)
    error: Option<String>,
}

/// some material instances list user data first, so a 'maybe' kind sends the pipeline to the JSON
pub(crate) fn kind_of(class: &str) -> &'static str {
    match class.trim().to_ascii_lowercase().as_str() {
        "material_instance" | "materialinstance" | "materialinstanceconstant" | "materialinstancedynamic" => "material_instance",
        "blueprint" | "blueprintgeneratedclass" | "canvaspanelslot" => "blueprint",
        c if c.ends_with("assetuserdata") => "maybe",
        _ => "other",
    }
}

async fn detect(usmap_path: &str, paths: &[String], progress: &dyn VfxProgressSink) -> Result<HashMap<String, Detected>, String> {
    let tool = PathBuf::new(); // the in-process library ignores it
    let mut out = HashMap::new();
    let mut failed = None;
    // repakxtra: each request reads the USMAP again (about 0.3 s), so a few large requests, not one per 100 files
    const CHUNK: usize = 400;
    for (i, batch) in paths.chunks(CHUNK).enumerate() {
        let request = VfxUatRequest { action: "detect_type", file_paths: Some(batch.to_vec()), usmap_path: Some(usmap_path), ..Default::default() };
        match run_vfx_uat_request(&tool, &request).await {
            Ok(r) if r.success => {
                for item in r.data.as_ref().and_then(|d| d.get("results")).and_then(|v| v.as_array()).into_iter().flatten() {
                    let Some(path) = item.get("path").and_then(|v| v.as_str()) else { continue };
                    let class = item.get("asset_type").and_then(|v| v.as_str()).map(String::from);
                    let error = item.get("error").and_then(|v| v.as_str()).map(String::from);
                    out.insert(path.to_string(), Detected { kind: class.as_deref().map_or("other", kind_of), class, error });
                }
            }
            Ok(r) => failed = Some(r.message),
            Err(e) => failed = Some(e),
        }
        let done = ((i + 1) * CHUNK).min(paths.len());
        progress.emit(VfxPipelineProgress { stage: "Reading asset types".into(), step: 1, current: done, total: paths.len(), message: format!("Read {done} of {} asset types", paths.len()) });
    }
    // say why when nothing came back, rather than pass every asset through unread
    match failed {
        Some(e) if out.is_empty() && !paths.is_empty() => Err(format!("Could not read the mod's asset types: {e}")),
        _ => Ok(out),
    }
}

/// Each asset's kind, with the tool's reason when it could not read one.
#[tauri::command]
pub async fn xtra_vfx_detect(window: Window, usmap_path: String, paths: Vec<String>) -> Result<HashMap<String, Detected>, String> {
    detect(&usmap_path, &paths, &TauriVfxProgressSink::new(&window)).await
}

/// the VFX Updater offers the Library's VFX mods and any mod with a material instance, wherever it lives, as the right-click Update VFX does
/// A recolored KO prompt (WBP_Battle_Kill_<hero>) counts too: its colors are carried onto the game's copy like a blueprint's
pub(crate) fn updatable(category: &str, files: &[String]) -> bool {
    category == "VFX"
        || files.iter().any(|f| {
            let name = f.replace('\\', "/").rsplit('/').next().unwrap_or_default().to_ascii_lowercase();
            (name.starts_with("mi_") || is_ko_prompt(&name)) && name.ends_with(".uasset")
        })
}

/// A KO prompt widget, by its file or asset name (lowercase): WBP_Battle_Kill_1026_V3.
pub(crate) fn is_ko_prompt(name: &str) -> bool {
    name.starts_with("wbp_battle_kill_")
}

/// A mod's file stem split before its priority suffix ("_<digits>_P" or "_P"): ("A", "_9999999_P").
fn split_priority(stem: &str) -> (&str, &str) {
    let b = stem.trim();
    let cut = b.rfind('_').filter(|&i| b[i + 1..].eq_ignore_ascii_case("P")).map(|i| {
        let head = &b[..i];
        head.rfind('_').filter(|&j| j + 1 < i && head[j + 1..].bytes().all(|c| c.is_ascii_digit())).unwrap_or(i)
    });
    let cut = cut.unwrap_or(b.len());
    (&b[..cut], &b[cut..])
}

/// The name without a trailing `marker` (case aside).
fn strip_marker<'a>(name: &'a str, marker: &str) -> &'a str {
    let n = marker.len();
    if name.len() > n && name.is_char_boundary(name.len() - n) && name[name.len() - n..].eq_ignore_ascii_case(marker) {
        &name[..name.len() - n]
    } else {
        name
    }
}

/// splits a name into the mod name and update version: 1 for _UPDATED, n for _UPDATED_V<n>, None for an original
fn update_version(name: &str) -> (&str, Option<u32>) {
    let l = name.to_ascii_lowercase();
    if let Some(i) = l.rfind("_updated_v") {
        if let Ok(n) = name[i + 10..].parse::<u32>() {
            return (&name[..i], Some(n));
        }
    }
    if l.ends_with("_updated") && name.len() > 8 {
        return (&name[..name.len() - 8], Some(1));
    }
    (name, None)
}

/// Whether a mod's file stem is an update named by fixed_stem (`_UPDATED`, `_UPDATED_V2`, ...).
fn is_update(stem: &str) -> bool {
    update_version(split_priority(stem).0).1.is_some()
}

/// the original stem an update was named from, or None for any other name
pub(crate) fn update_base_stem(stem: &str) -> Option<String> {
    let (b, p) = split_priority(stem);
    let (name, version) = update_version(b);
    version.map(|_| format!("{name}{p}"))
}

/// an update's stem is <name>_UPDATED, then _UPDATED_V2, V3 and so on, so each version is kept apart
pub(crate) fn fixed_stem(stem: &str) -> String {
    let (b, version) = update_version(split_priority(stem).0);
    let b = b.trim().split_whitespace().collect::<Vec<_>>().join("_");
    match version {
        None => format!("{b}_UPDATED_9999999_P"),
        Some(n) => format!("{b}_UPDATED_V{}_9999999_P", n + 1),
    }
}

/// The stems (lowercase) of the mod files in `dir`.
fn stems_in(dir: &Path) -> HashSet<String> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            let x = p.extension()?.to_string_lossy().to_lowercase();
            MOD_EXTS.contains(&x.as_str()).then(|| crate::xtra_bundle::stem_of(&p).to_lowercase())
        })
        .collect()
}

/// Only ambiguous update names need the full folder search for priority and spelling conflicts.
#[derive(Default)]
pub(crate) struct UpdateNames {
    stems: HashSet<String>,
    plain: HashMap<String, usize>,
}

impl UpdateNames {
    pub(crate) fn add(&mut self, path: &Path) {
        let stem = crate::xtra_bundle::stem_of(path).to_lowercase();
        if self.stems.insert(stem.clone()) {
            *self.plain.entry(fixed_stem(&stem).to_ascii_lowercase()).or_default() += 1;
        }
    }

    pub(crate) fn fixed(&self, stem: &str) -> String {
        let name = fixed_stem(stem);
        let key = name.to_ascii_lowercase();
        match self.plain.get(&key) {
            None => name,
            Some(1) if self.stems.contains(&stem.to_lowercase()) && fixed_stem(&stem.to_lowercase()).eq_ignore_ascii_case(&name) => name,
            _ => fixed_stem_among(stem, &self.stems),
        }
    }
}

/// fixed_stem, but keeps the priority in the name when another original would get the same update name
pub(crate) fn fixed_stem_among(stem: &str, siblings: &HashSet<String>) -> String {
    let plain = fixed_stem(stem);
    if is_update(stem) {
        return plain; // an update's next version: named after it, no other original's name to clash with
    }
    let me = stem.to_lowercase();
    let original = |s: &String| *s != me && !is_update(s); // another original, not an update
    if !siblings.iter().any(|s| original(s) && fixed_stem(s).eq_ignore_ascii_case(&plain)) {
        return plain;
    }
    // names differing only in spaces and underscores still meet, so the exact original name's hash goes in too
    let tagged = |s: &str| {
        let (b, p) = split_priority(s);
        let tag: String = p.chars().filter(|c| c.is_ascii_digit()).collect();
        let b = strip_marker(b, "_UPDATED").trim().split_whitespace().collect::<Vec<_>>().join("_");
        format!("{b}_{}", if tag.is_empty() { "0" } else { &tag })
    };
    let mine = tagged(stem);
    if !siblings.iter().any(|s| original(s) && tagged(s).eq_ignore_ascii_case(&mine)) {
        return format!("{mine}_UPDATED_9999999_P");
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    stem.trim().hash(&mut h);
    format!("{mine}_{:06x}_UPDATED_9999999_P", h.finish() & 0xff_ffff)
}

/// `<name>_BROKEN<priority>`: the name the original takes when its update keeps the mod's own name.
pub(crate) fn broken_stem(stem: &str) -> String {
    let (b, p) = split_priority(stem);
    format!("{}_BROKEN{p}", strip_marker(b, "_BROKEN"))
}

/// The mod's own name for a `_BROKEN` original (the name its update has), or the name itself.
pub(crate) fn unbroken_stem(stem: &str) -> String {
    let (b, p) = split_priority(stem);
    format!("{}{p}", strip_marker(b, "_BROKEN"))
}

/// The name without the markers an update gives (_BROKEN, _ORIGINAL, _PARTIAL), and its priority suffix.
fn unmarked(stem: &str) -> (&str, &str) {
    let (b, p) = split_priority(stem);
    (["_BROKEN", "_ORIGINAL", "_PARTIAL"].iter().fold(b, |b, m| strip_marker(b, m)), p)
}

/// `<name>_PARTIAL<priority>`: an incomplete update whose original is kept.
pub(crate) fn partial_stem(stem: &str) -> String {
    let (b, p) = unmarked(stem);
    format!("{b}_PARTIAL{p}")
}

/// `<name>_ORIGINAL<priority>`: the original beside a partial update, kept (off) for a full update once one is possible.
pub(crate) fn original_stem(stem: &str) -> String {
    let (b, p) = unmarked(stem);
    format!("{b}_ORIGINAL{p}")
}

const MOD_EXTS: [&str; 6] = ["pak", "bak_repak", "pak.bak_repak", "pak_disabled", "utoc", "ucas"];

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Placed {
    fixed_snapshot: Option<String>,
    original_snapshot: Option<String>,
    /// The fixed mod's .pak (on) or .bak_repak (off)
    fixed: String,
    /// The original's main file before the update, for loadouts to move from
    source: String,
    /// The original's main file now (its .bak_repak when it was turned off)
    original: String,
    turned_off: bool,
    /// An older fixed copy (or the fixed mod's previous version) went to Recently deleted
    replaced: bool,
    /// The original went to Recently deleted (trash_original), off, so restoring it never clashes with the update
    trashed: bool,
    /// The update is in, but something around it did not go as asked (the original could not go to Recently deleted)
    warning: Option<String>,
}

/// puts a packed fix beside its source, on or off like it. With keep_name the fix takes the mod's name and the original becomes <name>_BROKEN
/// Copied under temp names first, so a failed copy leaves the mod as it was. A later failure puts back what moved. Partial fixes are always _PARTIAL
#[cfg(test)]
pub(crate) fn place(source: &Path, staged_base: &Path, turn_off_original: bool, keep_name: bool, trash_original: bool, partial: bool, trash_root: &Path) -> Result<(Placed, String, Vec<String>), String> {
    place_with(source, staged_base, turn_off_original, keep_name, trash_original, partial, trash_root, None, &|_, _| Ok(crate::xtra_never_touch::pass_for_tests()), &|_, _| true)
}

/// The run's own temporary names in the mods folder (the game loads none of them).
const TMP: &str = ".repakxtra-tmp";

// Create the cross-volume copy with its final sharing mode already in effect.
#[cfg(windows)]
fn own_copy(input: &mut std::fs::File, to: &Path, len: u64, modified: std::time::SystemTime) -> std::io::Result<std::time::SystemTime> {
    use std::io::{Error, Seek};
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{DELETE, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_SHARE_READ};
    let mut copy = std::fs::File::options().read(true).write(true).create_new(true)
        .access_mode(FILE_GENERIC_READ | FILE_GENERIC_WRITE | DELETE).share_mode(FILE_SHARE_READ).open(to)?;
    let copied = (|| {
        let bytes = len.clamp(8192, 1 << 20) as usize;
        let mut reader = std::io::BufReader::with_capacity(bytes, &mut *input);
        if std::io::copy(&mut reader, &mut copy)? != len { return Err(Error::other("The copied update has the wrong size.")); }
        copy.set_modified(modified)?;
        copy.rewind()?;
        copy.metadata()?.modified()
    })();
    match copied {
        Ok(time) => { *input = copy; Ok(time) }
        Err(e) => { let _ = crate::xtra_datadir::remove_held(&copy); Err(e) }
    }
}

/// moves the update into a temporary name only, by rename or a copy across drives, so a name another program holds fails untouched
/// Ok means this run made the file there, so the run removes it
fn own_in(from: &Path, to: &Path, len: u64, modified: std::time::SystemTime, held: Option<(&mut std::fs::File, bool)>) -> std::io::Result<std::time::SystemTime> {
    if !to.to_string_lossy().ends_with(TMP) {
        return Err(std::io::Error::other("not a temporary name"));
    }
    let pending = held.is_some();
    #[cfg(windows)]
    if let Some((file, copy_only)) = held {
        if copy_only { return own_copy(file, to, len, modified); }
        return match crate::xtra_datadir::rename_held(file, to) {
            Ok(()) => Ok(modified),
            Err(e) if e.raw_os_error() == Some(crate::xtra_datadir::ERROR_NOT_SAME_DEVICE) => own_copy(file, to, len, modified),
            Err(e) => Err(e),
        };
    }
    let time = match crate::xtra_bundle::move_new(from, to) {
        Ok(()) => Ok(modified),
        Err(e) if to.exists() => Err(e),
        Err(_) => {
            crate::xtra_bundle::copy_new(from, to)?;
            crate::xtra_vfx_names::copied_time(from, to, len, modified, pending).inspect_err(|_| own_out(to, None))
        }
    }?;
    #[cfg(not(windows))]
    if let Some((file, _)) = held { *file = std::fs::File::open(to)?; }
    Ok(time)
}

/// A temporary file of the run gone. Only ever a temporary name.
fn own_out(p: &Path, _held: Option<&std::fs::File>) {
    if !p.to_string_lossy().ends_with(TMP) { return; }
    #[cfg(windows)]
    if let Some(file) = _held {
        let _ = crate::xtra_datadir::remove_held(file);
        return;
    }
    let _ = std::fs::remove_file(p);
}

/// The update's file put back to its temporary name, never over a file there.
fn own_back(pass: &crate::xtra_never_touch::Pass, placed: &Path, to: &Path, held: Option<&std::fs::File>) -> std::io::Result<()> {
    if !to.to_string_lossy().ends_with(TMP) {
        return Err(std::io::Error::other("not a temporary name"));
    }
    pass.publish(placed, to, held)
}

/// A name with an older Mod Updater's _UNSUPPORTED mark taken off (any case, followed by _ or the end), None without one.
#[allow(clippy::string_slice)] // offsets found in its ASCII-lowercased copy, which keeps every byte where it was
fn without_unsupported(stem: &str) -> Option<String> {
    let lower = stem.to_ascii_lowercase();
    let mut out = String::new();
    let mut i = 0;
    let mut found = false;
    while let Some(at) = lower[i..].find("_unsupported").map(|a| a + i) {
        let after = at + "_unsupported".len();
        if after == stem.len() || stem.as_bytes()[after] == b'_' {
            out.push_str(&stem[i..at]);
            found = true;
        } else {
            out.push_str(&stem[i..after]);
        }
        i = after;
    }
    out.push_str(&stem[i..]);
    found.then_some(out)
}

/// every change goes through the Mod Updater's guard right before it, and a refusal changes nothing
/// `own(source, other)`: whether a mod found under a name this update needs is known to be this mod's own
#[allow(clippy::too_many_arguments)]
pub(crate) fn place_with(source: &Path, staged_base: &Path, turn_off_original: bool, keep_name: bool, trash_original: bool, partial: bool, trash_root: &Path, expected: Option<(&str, &Path, &str, &str)>, guard: &dyn Fn(&[PathBuf], &[PathBuf]) -> Result<crate::xtra_never_touch::Pass, String>, own: &dyn Fn(&Path, &Path) -> bool) -> Result<(Placed, String, Vec<String>), String> {
    let dir = source.parent().ok_or("The mod has no folder")?;
    let stem = source.file_stem().ok_or("The mod has no name")?.to_string_lossy().to_string();
    let at = |s: &str, x: &str| crate::xtra_bundle::companion(&dir.join(format!("{s}.pak")), x); // the one place that names a mod's files
    // repakxtra: a mod's files come from xtra_bundle::owner, so another mod's file never sits under its name (an older tool's X.pak.bak_repak is X.pak's)
    let files = |s: &str| crate::xtra_bundle::bundle_files(&dir.join(s));
    let was_on = dir.join(format!("{stem}.pak")).exists();
    let eq = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    if partial && eq(&partial_stem(&stem), &stem) {
        return Err(crate::xtra_ops::refused("A partial update needs the original copy beside it. This copy was left as it is. Restore the original or install it again before updating."));
    }
    let picked = if let Some((_, selected, _, _)) = expected.filter(|_| partial) {
        let name = crate::xtra_bundle::stem_of(selected);
        if !selected.parent().is_some_and(|parent| crate::xtra_bundle::same_name(parent, dir)) || (!eq(&name, &stem) && !own(source, selected)) {
            return Err(crate::xtra_ops::refused("The selected copy could not be matched to its original, so both were left as they are."));
        }
        let main = crate::xtra_vfx_names::main_file(selected)?;
        Some((name, main.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("pak"))))
    } else { None };
    // a full update made from a kept original takes the partial update's place, on or off like it
    let kept_original = original_stem(&stem).eq_ignore_ascii_case(&stem);
    let from_kept = !partial && kept_original;
    let base = if from_kept { unmarked(&stem).0.to_string() + unmarked(&stem).1 } else { stem.clone() };
    // full or partial again, the new update replaces the partial one beside the kept original, on or off like it
    let superseded = picked.as_ref().filter(|(name, _)| !eq(name, &stem)).map(|(name, _)| name.clone())
        .or_else(|| kept_original.then(|| partial_stem(&stem)).filter(|s| !files(s).is_empty()));
    let update_on = superseded.as_ref().map_or(was_on, |s| dir.join(format!("{s}.pak")).exists());
    let (target, kept) = if partial {
        (partial_stem(&stem), original_stem(&stem))
    } else if keep_name {
        (unbroken_stem(&base), broken_stem(&base))
    } else {
        (fixed_stem_among(&base, &stems_in(dir)), base.clone())
    };
    if partial && !eq(&kept, &stem) && !files(&kept).is_empty() {
        return Err(crate::xtra_ops::refused(format!("An original copy named {kept} is already in the mods folder. Both copies were left as they are. Move one aside before updating.")));
    }
    // repakxtra: a plain-named update is never retired for a marked original, since nothing saved says which one it came from
    // Known limit: updated again after its first update took the plain name, the new one goes in under the marked name beside it
    let plain_original = without_unsupported(&stem).is_some_and(|o| !files(&o).is_empty());
    // repakxtra: an update of an _UNSUPPORTED mod drops the mark when the plain name is free, and keeps it when taken
    let dest = match without_unsupported(&target) {
        Some(t) if !partial && !plain_original && !target.eq_ignore_ascii_case(&kept) && !t.eq_ignore_ascii_case(&stem) && !t.eq_ignore_ascii_case(&kept) && files(&t).is_empty() && crate::xtra_bundle::foreign_files(&dir.join(&t)).is_empty() => t,
        _ => target.clone(),
    };
    let trash_original = trash_original && !partial;
    // made again from the original: the update it replaces is on or off, and the new one follows it
    let update_on = if let Some((_, on)) = &picked {
        if !on && (was_on || at(&target, "pak").is_file()) {
            return Err(crate::xtra_ops::refused("Another copy is on, so both were left as they are. Pick the copy that is on, or turn it off before updating."));
        }
        *on
    } else if superseded.is_none() && !eq(&target, &stem) && !files(&target).is_empty() {
        at(&target, "pak").is_file()
    } else { update_on };
    let replace = eq(&target, &kept);
    let turn_off = (turn_off_original || trash_original || partial) && was_on && !replace;
    let off = files(&stem).iter().filter(|p| p.extension().is_some_and(|x| x == "bak_repak")).count();
    if usize::from(was_on) + off > 1 { // two off copies too: both would take the original's one off name
        return Err(format!("Both an on and an off copy of {stem} are in the mods folder. Delete one of them, then update it again."));
    }
    let staged = |x: &str| PathBuf::from(format!("{}.{x}", staged_base.to_string_lossy()));
    for x in ["utoc", "ucas", "pak"] {
        if !staged(x).exists() {
            return Err(format!("The fixed mod's .{x} is missing"));
        }
    }

    // The slow copy leaves time for another mod to arrive: only the files listed here may be replaced, each as it is now.
    let present = || -> std::io::Result<Vec<(PathBuf, u64, std::time::SystemTime)>> {
        let mut all: Vec<(PathBuf, u64, std::time::SystemTime)> = Vec::new();
        for f in [&stem, &target, &kept, &dest].into_iter().chain(superseded.as_ref()).flat_map(|s| files(s)) {
            if all.iter().any(|(p, _, _)| *p == f) { continue; }
            let m = f.metadata()?;
            all.push((f, m.len(), m.modified()?));
        }
        Ok(all)
    };
    let listed = present().map_err(|e| format!("Could not read the mod's files: {e}. Nothing in the mods folder changed."))?;
    let as_listed = |p: &Path| p.metadata().and_then(|m| Ok((m.len(), m.modified()?))).is_ok_and(|now| listed.iter().any(|(f, len, at)| f == p && (*len, *at) == now));
    let moved_in = || crate::xtra_ops::refused("Another program changed the mods in this folder during the update, so they were left as they are. Run the update again.");

    // what already has a name this update needs goes to Recently deleted, so it must be this mod's own
    let taken = |s: &&String| !replace && !eq(s, &stem) && !files(s).is_empty() && !own(source, &dir.join(format!("{s}.utoc")));
    if let Some(other) = [&target, &kept].into_iter().chain(superseded.as_ref()).find(taken) {
        return Err(crate::xtra_ops::refused(format!("{other} is in the same folder, and it is not known to belong to this mod, so both were left as they are. Rename or move one of them, then try again.")));
    }

    // every mod this touches is checked now and again after the copy, right before the first rename
    let mut names = Vec::with_capacity(5);
    for name in [&stem, &target, &kept, &dest].into_iter().chain(superseded.as_ref()) {
        if !names.contains(&name) { names.push(name); }
    }
    let touched: Vec<PathBuf> = names.iter().map(|s| dir.join(format!("{s}.utoc"))).collect();
    for toc in &touched { crate::xtra_vfx_inventory::can_move_archive(toc)?; }
    crate::xtra_lock::change(&touched)?;
    crate::xtra_lock::output(&staged("utoc"))?; // the update itself comes from a run's own folder, never a library mod

    // the update is copied under temporary names the game does not load, so a failed copy leaves only those
    let tmp = |x: &str| dir.join(format!("{dest}.{x}{TMP}"));
    let (mut output, mut pack) = match expected {
        Some((_, _, _, token)) => crate::xtra_vfx_names::placement_snapshot(&staged("utoc"), token, true)?,
        None => (crate::xtra_vfx_names::checked_files(&staged("utoc"))?, None),
    };
    if output.len() != 3 || output[2].0 != staged("pak") { return Err("Expected one complete staged update.".into()); }
    let mut temps: Vec<PathBuf> = Vec::new();
    for ((from, len, modified), x) in output.iter_mut().zip(["utoc", "ucas", "pak"]) {
        let to = tmp(x);
        let file = pack.as_mut().map(|p| (&mut p.files[temps.len()], p.copy_only));
        *modified = own_in(from, &to, *len, *modified, file).map_err(|e| {
            for (i, t) in temps.iter().enumerate() { own_out(t, pack.as_ref().map(|p| &p.files[i])); }
            crate::xtra_ops::io(&e).unwrap_or_else(|| format!("Could not copy the update into the mods folder: {e}. Nothing in the mods folder changed."))
        })?;
        temps.push(to); // this run's now
    }
    // a temporary name whose file went in under its final name is no longer this run's, unless a rollback returns it
    let published: std::cell::RefCell<Vec<PathBuf>> = std::cell::RefCell::new(Vec::new());
    let verification = pack.as_ref().map(|p| p.verify()).transpose();
    let protected = std::cell::RefCell::new(pack.map(|p| p.files).unwrap_or_default());
    let drop_temps = || {
        let mut held = protected.borrow_mut();
        for (i, t) in temps.iter().enumerate() {
            if !published.borrow().contains(t) { own_out(t, held.get(i)); }
        }
        held.clear();
    };
    if let Err(e) = verification { drop_temps(); return Err(e); }
    // Reading the destinations after publication could give a replacement credit for this repair.
    let main = at(&dest, if update_on { "pak" } else { "bak_repak" });
    let finals = [(tmp("utoc"), dir.join(format!("{dest}.utoc"))), (tmp("ucas"), dir.join(format!("{dest}.ucas"))), (tmp("pak"), main.clone())];
    let pending = || -> Option<String> {
        let files = finals.iter().map(|(from, to)| {
            let m = from.metadata().ok()?;
            if !m.is_file() { return None; }
            Some((to.clone(), m.len(), m.modified().ok()?))
        }).collect::<Option<crate::xtra_uat_cli::Files>>()?;
        Some(crate::xtra_vfx_names::snapshot(&files))
    };
    for ((path, _, _), (_, destination)) in output.iter_mut().zip(&finals) {
        *path = destination.clone();
    }
    let fixed_snapshot = Some(crate::xtra_vfx_names::snapshot(&output));
    if pending() != fixed_snapshot {
        drop_temps();
        return Err("Could not verify the temporary update files.".into());
    }
    // 2. what stands in the way: the names the fix and the original move to, unless the original is already there
    let mut existing = Vec::new();
    for s in if replace { vec![&target] } else { vec![&target, &kept] }.into_iter().chain(superseded.as_ref()) {
        if replace || !eq(s, &stem) {
            for f in files(s) {
                if !existing.contains(&f) {
                    existing.push(f);
                }
            }
        }
    }
    let trash = if existing.is_empty() {
        None
    } else {
        match crate::xtra_trash::reserve_in(trash_root, None) {
            Ok(t) => Some(t),
            Err(e) => {
                drop_temps();
                return Err(e);
            }
        }
    };
    // every change is noted in the journal first, so a crash part way is put back at the next start
    // The note is cleared once the update is in or undone, and the original moves to Recently deleted only after the update is in
    let originals: Vec<(PathBuf, PathBuf)> = if replace { Vec::new() } else { files(&stem) }
        .into_iter()
        .map(|from| {
            let x = from.extension().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
            let x = if turn_off && x.eq_ignore_ascii_case("pak") { "bak_repak".to_string() } else { x };
            let to = at(&kept, &x);
            (from, to)
        })
        .filter(|(from, to)| from != to)
        .collect();
    let mut originals = originals;
    originals.sort_by_key(|(_, to)| crate::xtra_bundle::is_main(to)); // the main file last, the game mounts the mod by it
    let mut galacta_old: Vec<PathBuf> = Vec::new();
    for s in superseded.iter().chain([&stem, &target]) {
        let u = dir.join(format!("{s}.utoc"));
        if u.is_file() && !galacta_old.iter().any(|p| crate::xtra_bundle::same_name(p, &u)) {
            galacta_old.push(u);
        }
    }
    let galacta = match crate::xtra_galacta::prepare_replacement(&galacta_old, &tmp("utoc"), &dir.join(format!("{dest}.utoc"))) {
        Ok(g) => g,
        Err(e) => {
            drop_temps();
            if let Some(t) = &trash {
                crate::xtra_trash::release_if_empty(t);
            }
            return Err(format!("{e} Nothing in the mods folder changed."));
        }
    };
    let plan = crate::xtra_journal::begin(&crate::xtra_journal::Plan { trash: trash.clone(), trashed: existing.clone(), renames: originals.iter().cloned().chain(finals.iter().cloned()).collect(), ..Default::default() });
    let plan = match plan {
        Ok(p) => p,
        Err(e) => {
            drop_temps();
            if let Some(t) = &trash {
                crate::xtra_trash::release_if_empty(t);
            }
            return Err(format!("{e}. Nothing in the mods folder changed."));
        }
    };
    let mut trashed = Vec::new();
    let mut renamed: Vec<(PathBuf, PathBuf)> = Vec::new();
    // puts back what moved, and names what it could not, never over a file that took a name back meanwhile
    let undo = |pass: &crate::xtra_never_touch::Pass, trashed: &[PathBuf], renamed: &[(PathBuf, PathBuf)]| -> Vec<String> {
        let mut stuck = Vec::new();
        for (from, to) in renamed.iter().rev() {
            if let Err(e) = pass.rename(to, from) {
                stuck.push(format!("{} is still named {} ({e})", from.display(), to.display()));
            }
        }
        if let Some(t) = &trash {
            for p in trashed {
                if let Err(e) = pass.put_back(t, p) {
                    stuck.push(format!("{} is in Settings > Recently deleted ({e})", p.display()));
                }
            }
            crate::xtra_trash::release_if_empty(t);
        }
        stuck
    };
    // a file in use is a refusal, tagged by who holds it (xtra_ops.rs)
    let held = |e: &std::io::Error, msg: String| crate::xtra_ops::io(e).unwrap_or(msg);
    let fail = |msg: String, stuck: Vec<String>| {
        if stuck.is_empty() {
            format!("{msg} The mod is as it was.")
        } else {
            plan.keep(); // the next start tries again
            // something did change, so whatever stopped it, this is no refusal to wait out
            crate::xtra_lock::plain(format!("{msg} Some files could not be put back: {}.", stuck.join(". ")))
        }
    };
    // repakxtra: the Mod Updater's guard reads the mod and every file going to Recently deleted before the first change
    let first: Vec<PathBuf> = files(&stem).into_iter().chain(existing.iter().cloned()).collect();
    // refused before any move if a name holds another mod's file, since the move would take only part of a mod
    let foreign = || -> Result<(), String> {
        let foreign: Vec<PathBuf> = crate::xtra_look::once(|| names.iter().flat_map(|s| crate::xtra_bundle::foreign_files(&dir.join(s))).collect());
        if foreign.iter().any(|p| crate::xtra_bundle::owner(p).is_none()) {
            Err(crate::xtra_ops::refused(crate::xtra_never_touch::UNSURE)) // whose it is cannot be told: Try again
        } else if !foreign.is_empty() {
            Err(crate::xtra_ops::refused(crate::xtra_never_touch::OCCUPIED))
        } else {
            Ok(())
        }
    };
    // The slow copies and the guard can outlive the files the updater read.
    let confirm = |pass, before_discard: bool| {
        if pending() != fixed_snapshot {
            return Err(crate::xtra_ops::refused("The temporary update changed. Run the update again."));
        }
        if !before_discard && replace {
            return Ok((pass, None)); // source already in Recently deleted
        }
        let files = if let Some((input, selected, selection, _)) = expected {
            // A partial update may be retired here even though the kept original supplied the bytes.
            if before_discard && selected != source {
                crate::xtra_vfx_names::confirm_snapshot(selected, selection)?;
            }
            Some(crate::xtra_vfx_names::confirm_snapshot(source, input)?)
        } else {
            crate::xtra_vfx_names::checked_files(source).ok()
        };
        Ok((pass, files))
    };
    let froms: Vec<PathBuf> = originals.iter().map(|(f, _)| f.clone()).collect();
    let tos: Vec<PathBuf> = originals.iter().map(|(_, t)| t.clone()).chain(finals.iter().map(|(_, t)| t.clone())).filter(|t| !froms.iter().any(|f| crate::xtra_bundle::same_name(f, t))).collect();
    // Without a prior update to move aside, the source and destinations can be checked together.
    // Keep the second pass if the source listing no longer covers every file in the rename plan.
    let just_rename = existing.is_empty() && !replace && froms.iter().all(|p| first.contains(p));
    let first_check = || {
        crate::xtra_lock::change(&touched)?;
        foreign()?;
        let pass = guard(&first, if just_rename { &tos } else { &[] })?;
        if just_rename { crate::xtra_lock::change(&touched)?; }
        let checked = confirm(pass, true)?;
        if present().is_ok_and(|now| now == listed) { Ok(checked) } else { Err(moved_in()) }
    };
    let (pass, checked) = match first_check() {
        Ok(p) => p,
        Err(e) => {
            drop_temps();
            if let Some(t) = &trash {
                crate::xtra_trash::release_if_empty(t); // nothing moved yet: lets the reserved deletion go
            }
            return Err(e);
        }
    };
    for p in &existing {
        if !as_listed(p) {
            drop_temps();
            return Err(fail(moved_in(), undo(&pass, &trashed, &renamed)));
        }
        if let Err(e) = pass.discard(trash.as_ref().unwrap(), p) {
            drop_temps();
            return Err(fail(held(&e, format!("Could not move {} to Recently deleted: {e}.", p.display())), undo(&pass, &trashed, &renamed)));
        }
        trashed.push(p.clone());
    }

    // After any discard (possibly across drives), read the remaining files again before renaming.
    let (pass, verified) = if just_rename {
        (pass, checked)
    } else {
        match crate::xtra_lock::change(&touched).and_then(|()| guard(&froms, &tos)).and_then(|pass| confirm(pass, false)) {
            Ok(p) => p,
            Err(e) => {
                drop_temps();
                let stuck = undo(&pass, &trashed, &renamed);
                return Err(if stuck.is_empty() { e } else { plan.keep(); crate::xtra_lock::stayed(e, "Some files could not be put back", &stuck) });
            }
        }
    };

    // 3. the original to its new name, and off
    let original_snapshot = if replace { fixed_snapshot.clone() } else {
        verified.map(|mut parts| {
            for (path, _, _) in &mut parts {
                if let Some((_, to)) = originals.iter().find(|(from, _)| crate::xtra_bundle::same_name(path, from)) {
                    *path = to.clone();
                }
            }
            crate::xtra_vfx_names::snapshot(&parts)
        })
    };
    for (from, to) in originals {
        if let Err(e) = pass.rename(&from, &to) {
            drop_temps();
            return Err(fail(held(&e, format!("Could not rename the original {}: {e}.", from.display())), undo(&pass, &trashed, &renamed)));
        }
        renamed.push((from, to));
    }

    let rollback = |moved: usize| {
        let mut stuck = Vec::new();
        for (i, (temp, done)) in finals.iter().enumerate().take(moved).rev() {
            match own_back(&pass, done, temp, protected.borrow().get(i)) {
                Ok(()) => published.borrow_mut().retain(|p| p != temp),
                Err(e) => stuck.push(format!("{} is still in the mods folder ({e})", done.display())),
            }
        }
        drop_temps();
        stuck.extend(undo(&pass, &trashed, &renamed));
        stuck
    };

    // 4. the update to its own names: renames in one folder
    for (i, (from, to)) in finals.iter().enumerate() {
        let result = pass.publish(from, to, protected.borrow().get(i));
        if let Err(e) = result {
            return Err(fail(held(&e, format!("Could not put the update in place: {e}.")), rollback(i)));
        }
        published.borrow_mut().push(from.clone());
    }
    if let Err(e) = galacta.commit() {
        return Err(fail(e, rollback(finals.len())));
    }

    protected.borrow_mut().clear();
    drop(plan); // the update is in
    let original = if replace { main.clone() } else { at(&kept, if was_on && !turn_off { "pak" } else { "bak_repak" }) };
    // the original goes to Recently deleted as its own deletion; the update is in either way, and a failure is named
    let mut warning = None;
    let gone_word = |e: &str| format!("The original could not go to Recently deleted ({}), so it stays in the mods folder, off.", e.trim_end_matches('.'));
    let trashed = trash_original && !replace && {
        let gone = files(&kept);
        // the door right before it (the original read now): an original that was off already moved nowhere before this
        let door = || {
            let pass = guard(&gone, &[]).map_err(|e| e.trim_start_matches("[refused] ").trim_start_matches("[never] ").to_string())?;
            let saved = original_snapshot.as_deref().ok_or("Could not verify the original")?;
            let checked = crate::xtra_vfx_names::confirm_snapshot(&original, saved).map_err(|e| e.trim_start_matches("[refused] ").to_string())?;
            if gone.len() != checked.len() || !checked.iter().all(|(p, _, _)| gone.iter().any(|g| crate::xtra_bundle::same_name(g, p))) {
                return Err("The original files changed during the update".to_string());
            }
            Ok(pass)
        };
        match crate::xtra_lock::change(&gone).map_err(crate::xtra_lock::plain).and_then(|()| door()).and_then(|p| crate::xtra_trash::reserve_in(trash_root, None).map(|t| (p, t))) {
            Ok((pass, t)) => {
                let _busy = crate::xtra_trash::busy(&t);
                let mut moved = Vec::new();
                let mut err = None;
                for f in &gone {
                    match pass.discard(&t, f) {
                        Ok(_) => moved.push(f.clone()),
                        Err(e) => {
                            err = Some(format!("{}: {e}", f.display()));
                            break;
                        }
                    }
                }
                let ok = err.is_none();
                if let Some(e) = err {
                    let stuck: Vec<String> = moved.iter().filter_map(|f| pass.put_back(&t, f).err().map(|pe| format!("{} ({pe})", f.display()))).collect();
                    warning = Some(if stuck.is_empty() {
                        gone_word(&e)
                    } else {
                        format!("The original could not go to Recently deleted ({e}), and some of its files could not be put back: {}. Restore them from Settings > Recently deleted.", stuck.join(", "))
                    });
                }
                crate::xtra_trash::release_if_empty(&t);
                ok && !gone.is_empty()
            }
            Err(e) => {
                warning = Some(gone_word(&e));
                false
            }
        }
    };
    let p = |p: &Path| p.to_string_lossy().to_string();
    // Loadouts and tags follow the selected copy for a partial update.
    let (from, from_on) = picked.unwrap_or_else(|| superseded.map_or((stem, was_on), |s| (s, update_on)));
    let source = at(&from, if from_on { "pak" } else { "bak_repak" });
    let placed = Placed { fixed_snapshot, original_snapshot, fixed: p(&main), source: p(&source), original: p(&original), turned_off: turn_off, replaced: !existing.is_empty(), trashed, warning };
    Ok((placed, from, vec![dest, kept]))
}

/// whether the Mod Updater may change these mods now, asked before a run so the game-open dialog can show and wait
/// In the run, before each mod, a file held by another program is left out and the others go on
#[tauri::command]
pub async fn xtra_vfx_ready(rebuild: Vec<String>, decrypt: Vec<String>, run: bool) -> Result<(), String> {
    crate::blocking(move || ready(&rebuild, &decrypt, run.then_some(std::time::Duration::from_secs(10)))).await
}

/// run: how long a held file is waited for. This app's own scans end then, so they are never taken for another program
/// None: the files are not asked about
fn ready(rebuild: &[String], decrypt: &[String], run: Option<std::time::Duration>) -> Result<(), String> {
    crate::xtra_identity::upstream_guard()?;
    crate::xtra_mutation::free()?;
    // a file another program holds stops only its own mod, so the rest are asked as if it were not there
    let unread = |f: &Path| std::fs::File::open(f).is_err_and(|e| crate::xtra_ops::io(&e).is_some());
    let aside = |m: &String, exts: &[&str], change: &dyn Fn(&[&String]) -> Result<(), String>| {
        let held = |exts: &[&str]| exts.iter().any(|x| unread(&crate::xtra_bundle::companion(Path::new(m), x)));
        // the lock reads a hybrid's .pak too: one it cannot read is a loader to it, also where Decrypt leaves that file alone
        crate::xtra_lock::game_open()
            && (held(exts) || change(&[m]).is_err_and(|e| e.contains("[locked]") || (!e.contains("[loaded]") && held(&ALL))))
    };
    const ALL: [&str; 6] = ["pak", "bak_repak", "pak_disabled", "pak.bak_repak", "utoc", "ucas"];
    const CONTAINER: [&str; 2] = ["utoc", "ucas"]; // what Decrypt reads and moves: its .pak stays as it is
    let rest = |ms: &'_ [String], exts: &[&str], change: &dyn Fn(&[&String]) -> Result<(), String>| {
        let free: Vec<&String> = ms.iter().filter(|m| !aside(m, exts, change)).collect();
        // all of them held: whether everything is locked is said all the same, asked with a name in the same folder nothing has
        let nobody: Vec<String> = ms.iter().map(|m| Path::new(m).with_file_name("repakxtra-lock-question_9999999_P.pak").to_string_lossy().to_string()).collect();
        let asked = if free.is_empty() { nobody.iter().collect() } else { free };
        change(&asked).or_else(|e| if e.contains("[locked]") { Ok(()) } else { Err(e) })
    };
    rest(rebuild, &ALL, &|ms| crate::xtra_lock::change(ms))?;
    rest(decrypt, &CONTAINER, &|ms| crate::xtra_lock::change_always(ms))?;
    let Some(wait) = run else { return Ok(()) };
    let wait = if crate::xtra_lock::game_open() { std::time::Duration::ZERO } else { wait }; // no scan runs beside the game
    // one that cannot be read would end as a failed read, half way, and one that cannot be moved as a rebuild for nothing
    let free = |f: &Path| !unread(f) && !crate::xtra_lock::is_open(f);
    let files = |m: &Path, exts: &[&str]| -> Vec<PathBuf> {
        let stem = crate::xtra_bundle::stem(&m.file_name().unwrap_or_default().to_string_lossy()).to_string();
        let parts = (1..).map(|i| m.with_file_name(format!("{stem}_s{i}.ucas"))).take_while(|p| p.exists());
        exts.iter().map(|x| crate::xtra_bundle::companion(m, x)).chain(parts).collect()
    };
    let until = std::time::Instant::now() + wait;
    let held = |m: &Path| crate::xtra_ops::locked(format!("{} is open in the game or in another program. Close it, then try again. Nothing was changed.", crate::xtra_dupes::bare_name(&m.with_extension("pak"))));
    let ask = |m: &Path, exts: &[&str]| -> Result<(), String> {
        for f in files(m, exts) {
            while !free(&f) {
                if std::time::Instant::now() >= until {
                    return Err(held(m));
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
        Ok(())
    };
    for m in rebuild.iter().map(Path::new) {
        ask(m, &ALL)?;
        if let Some(original) = original_of(m) {
            ask(&original, &ALL)?; // by name alone: one that is held cannot be read to tell whose it is
        }
    }
    decrypt.iter().try_for_each(|m| {
        // also a .pak the lock cannot read: it would call the mod a loader when Decrypt asks it
        if aside(m, &CONTAINER, &|ms| crate::xtra_lock::change_always(ms)) { Err(held(Path::new(m))) } else { ask(Path::new(m), &CONTAINER) }
    })
}

/// A refusal comes marked as one (xtra_ops refused): pipeline.ts then counts no failure.
#[tauri::command]
pub async fn xtra_vfx_place(source: String, source_snapshot: String, selected: String, selected_snapshot: String, staged_base: String, staged_snapshot: String, turn_off_original: bool, keep_name: Option<bool>, trash_original: Option<bool>, partial: Option<bool>, automatic: Option<bool>, state: State<'_, Arc<Mutex<AppState>>>) -> Result<Placed, String> {
    repairable(Path::new(&source))?;
    // repakxtra: file moves on a blocking thread, never on the async workers every other command shares
    let state = state.inner().clone();
    crate::xtra_builtins::fixed_place(Path::new(&source))?; // its own app rebuilds it for the new game build
    crate::blocking(move || {
    let _mutation = crate::xtra_mutation::edit().map_err(crate::xtra_ops::refused)?;
    crate::xtra_identity::upstream_guard().map_err(crate::xtra_ops::refused)?;
    // renaming or replacing containers the game has loaded: never, as every other mod change (place asks the lock)
    let trash_original = trash_original.unwrap_or(false);
    let expected = (&*source_snapshot, Path::new(&selected), &*selected_snapshot, &*staged_snapshot);
    let family = crate::xtra_family::of(Path::new(&source));
    // nobody asked for an automatic update, so it moves another copy only with proof
    let own: &dyn Fn(&Path, &Path) -> bool = if automatic == Some(true) { &crate::xtra_family::proven } else { &crate::xtra_family::related };
    let (placed, from, to) = place_with(Path::new(&source), Path::new(&staged_base), turn_off_original, keep_name.unwrap_or(true), trash_original, partial.unwrap_or(false), &crate::xtra_trash::trash_dir(), Some(expected), &crate::xtra_never_touch::guarded, own).map_err(crate::xtra_ops::refusal)?;
    if let Err(e) = crate::xtra_family::note(family, Path::new(&placed.fixed)) {
        log::warn!("the update was not saved as this mod's own, so its next update may ask to move it: {e}");
    }
    let mut s = state.lock().unwrap();
    // the tags by folder + name, the old map mirrored (xtra_tags.rs)
    let dir = Path::new(&source).parent().unwrap_or(Path::new("")).to_path_buf();
    let mut copied = false;
    for t in &to {
        copied |= crate::xtra_tags::renamed(&mut s, &dir.join(format!("{from}.pak")), &dir.join(format!("{t}.pak")), true);
    }
    if copied {
        let _ = crate::save_state(&s);
    }
    Ok(placed)
    }).await
}

/// the door for switching a mod to its other name: reads the mod and frees the names it could clash with
fn switch_door(main: &Path, expected: Option<&str>, guard: &dyn Fn(&[PathBuf], &[PathBuf]) -> Result<crate::xtra_never_touch::Pass, String>) -> Result<crate::xtra_never_touch::Pass, String> {
    // the mod is found by xtra_bundle::owner, so only its own files are touched, never another mod's under a like name
    // A file whose mod cannot be told is unknown to the door
    let mut touched: Vec<PathBuf> = crate::xtra_bundle::owner(main).map(|b| crate::xtra_bundle::bundle_files(&b)).unwrap_or_default();
    if !touched.iter().any(|t| crate::xtra_bundle::same_name(t, main)) {
        touched.push(main.to_path_buf());
    }
    let mut taken = vec![crate::xtra_bundle::flipped(main)];
    let older = crate::xtra_bundle::companion(main, "pak.bak_repak");
    if main.extension().is_some_and(|x| x == "pak") && !taken.contains(&older) {
        taken.push(older);
    }
    let pass = guard(&touched, &taken)?;
    crate::xtra_lock::change(&[main, &taken[0]]).map_err(crate::xtra_ops::refusal)?;
    if let Some(token) = expected { crate::xtra_vfx_names::confirm_snapshot(main, token)?; }
    Ok(pass)
}

/// switches a mod on or off through the door right before the rename, never replacing a file. A crash-risk mod stays off
fn switch(main: &Path, state: &Arc<Mutex<AppState>>, expected: Option<&str>) -> Result<PathBuf, String> {
    let _mutation = crate::xtra_mutation::edit().map_err(crate::xtra_ops::refused)?;
    crate::xtra_identity::upstream_guard().map_err(crate::xtra_ops::refused)?;
    let on = main.extension().is_some_and(|x| x == "pak");
    let mods_dir = state.lock().unwrap().game_path.clone();
    if !on {
        if let Some(why) = crate::xtra_safe_off::blocked(&mods_dir, main) {
            return Err(format!("{}{why}", crate::xtra_safe_off::MARK));
        }
    }
    let to = crate::xtra_bundle::flipped(main);
    let pass = switch_door(main, expected, &crate::xtra_never_touch::guarded)?;
    pass.rename(main, &to).map_err(|e| crate::xtra_ops::refusal(crate::xtra_ops::io(&e).unwrap_or_else(|| format!("Could not switch it: {e}"))))?;
    crate::move_details(&mut state.lock().unwrap(), main, &to); // its cached details follow, as a switch in the Library
    crate::xtra_activity::record(if on { "disable" } else { "enable" }, &[main.to_string_lossy().to_string()], &[], "");
    Ok(to)
}

/// turns on the update the run just placed, which was kept off because its original could crash the game
#[tauri::command]
pub async fn xtra_vfx_turn_on(mod_path: String, snapshot: String, state: State<'_, Arc<Mutex<AppState>>>) -> Result<String, String> {
    let files = crate::xtra_vfx_names::confirm_snapshot(Path::new(&mod_path), &snapshot)?;
    let pak = crate::xtra_bundle::companion(Path::new(&mod_path), "pak");
    if pak.is_file() {
        return Ok(snapshot);
    }
    let off = crate::xtra_bundle::mains(&pak).into_iter().find(|p| p.is_file()).ok_or("The mod is not in the mods folder")?;
    crate::xtra_lock::change(&[&off]).map_err(crate::xtra_ops::refusal)?;
    let st = state.inner().clone();
    let enabled = crate::blocking(move || switch(&off, &st, Some(&snapshot))).await?;
    Ok(after_switch(files, enabled))
}

fn after_switch(mut files: crate::xtra_uat_cli::Files, enabled: PathBuf) -> String {
    files.last_mut().unwrap().0 = enabled;
    crate::xtra_vfx_names::snapshot(&files)
}

fn enabled_for_turn_off(requested: &Path, pak: &Path) -> bool {
    (!crate::xtra_bundle::is_main(requested) || crate::xtra_bundle::same_name(requested, pak)) && pak.is_file()
}

/// turns a mod off when it is on and returns its off copy, or None when it was off already. Not while the game runs
/// reason keeps it off until the mod or game changes, or the user turns it on anyway. A refusal changes nothing
#[tauri::command]
pub async fn xtra_vfx_turn_off(mod_path: String, reason: Option<String>, snapshot: Option<String>, state: State<'_, Arc<Mutex<AppState>>>) -> Result<Option<String>, String> {
    repairable(Path::new(&mod_path))?;
    if let Some(expected) = snapshot.as_deref() { crate::xtra_vfx_names::confirm_snapshot(Path::new(&mod_path), expected)?; }
    let pak = crate::xtra_bundle::companion(Path::new(&mod_path), "pak");
    // main: only the exact on copy asked about is turned off, never the one beside an off copy that was asked
    let on = enabled_for_turn_off(Path::new(&mod_path), &pak);
    let mods_dir = state.lock().unwrap().game_path.clone();
    if on {
        crate::xtra_lock::change(&[&pak]).map_err(crate::xtra_ops::refusal)?; // toggle_file asks again
        // repakxtra: through the Mod Updater's one door (xtra_never_touch guarded): one it cannot read stays on, with Try again
        let (p, st) = (pak.clone(), state.inner().clone());
        crate::blocking(move || switch(&p, &st, snapshot.as_deref())).await?;
    }
    if let Some(why) = reason.as_deref() {
        crate::xtra_safe_off::remember(&mods_dir, &pak, why); // off already too: it stays off (known by its .utoc, so by either name)
    }
    if !on {
        return Ok(None);
    }
    Ok(Some(crate::xtra_bundle::flipped(&pak).to_string_lossy().to_string()))
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct VfxMods {
    mods: Vec<VfxMod>,
    all: Vec<ScanRow>,
    /// what could not be read, so the list may be missing mods when it is not empty
    problems: Vec<String>,
}

#[derive(Serialize, Debug)]
struct ScanRow {
    path: PathBuf,
    utoc_path: Option<PathBuf>,
    enabled: bool,
    custom_name: Option<String>,
    character_name: Option<String>,
    modified_date: u64,
    /// Its type, as the Library's tag names it
    category: Option<String>,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct VfxMod {
    /// The mod's main file (.pak, or .bak_repak when it is off)
    path: String,
    utoc: String,
    enabled: bool,
    /// Its name in the Library (a custom name, or the file's)
    name: String,
    hero: Option<String>,
    /// When its file was written (seconds), for Newest first
    modified: u64,
    /// It carries Niagara systems or emitters (the window's Niagara badge, and its time estimate)
    niagara: bool,
    /// Not a VFX mod: listed for its material instances (a skin's glow), grouped apart in the window
    materials: bool,
    /// A UI mod (the Library's UI type) listed for its UI materials, in the window's UI mods group
    ui: bool,
    /// listed only for a class the game moved (or lost): nothing else of it is rebuilt here, so a May crash of it is turned off
    marked_only: bool,
}

#[tauri::command]
pub async fn xtra_vfx_missing(paths: Vec<String>) -> Vec<String> {
    // A Library reload can leave a delete in flight. Wait until its move or rollback finishes.
    let _one = crate::xtra_trash::ONE_MOVE.lock().await;
    paths.into_iter().filter(|p| matches!(Path::new(p).try_exists(), Ok(false))).collect()
}

/// IoStore VFX mods the updater can update, skipping originals that already have an update beside them. `only`: these mods alone, without `all` or the folders it could not open
#[tauri::command]
pub async fn xtra_vfx_mods(only: Option<Vec<String>>, window: Window, state: State<'_, Arc<Mutex<AppState>>>) -> Result<VfxMods, String> {
    let stop = list_stop();
    if stop() { return Err(LIST_PAUSED.into()); }
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || vfx_mods(&state, only.as_deref(), &stop, &|done, total| {
        let _ = window.emit("vfx_mods_progress", serde_json::json!({ "done": done, "total": total }));
    }))
    .await
    .map_err(|e| e.to_string())?
}

/// what the updater's list says of the folders under `root` that cannot be opened
fn unopened(root: &Path, stop: &dyn Fn() -> bool) -> Vec<String> {
    walkdir::WalkDir::new(root)
        .into_iter()
        .filter_entry(crate::xtra_bundle::not_staging)
        .take_while(|_| !stop())
        .filter_map(|e| e.err())
        .map(|e| e.path().map_or_else(|| e.to_string(), |p| format!("{}: {e}", p.display())))
        .collect()
}

fn vfx_mods(state: &Arc<Mutex<AppState>>, only: Option<&[String]>, stop: &(dyn Fn() -> bool + Sync), at: &dyn Fn(usize, usize)) -> Result<VfxMods, String> {
    use rayon::prelude::*;
    let root = state.lock().unwrap().game_path.clone();
    // the Library's scan skips what it cannot open: walk beside it and keep those, so a partial list says so
    let (mods, mut problems) = std::thread::scope(|s| {
        let unopened = only.is_none().then(|| s.spawn(|| unopened(&root, stop)));
        let mods = crate::list_mods(state, &|_| (), stop);
        (mods, unopened.map(|w| w.join().unwrap()).unwrap_or_default())
    });
    let mods = mods?;
    // the game's side once for the whole list: asking it stats every container
    let paks = crate::xtra_broken::paks_dir(&root);
    let game = paks.as_ref().map(|p| crate::xtra_broken::build_key(&crate::xtra_broken::game_containers(p))).unwrap_or_default();
    let builds = paks.as_ref().and_then(|p| crate::xtra_broken::asset_builds(p));
    let build = paks.as_ref().and_then(|p| build_hash(p));
    let only: Option<HashSet<String>> = only.map(|l| l.iter().map(|p| crate::xtra_broken::checked_key(Path::new(p))).collect());
    let unread = Mutex::new(Vec::<String>::new());
    // each folder's stems: an update counts only beside its own original
    let mut by_dir: HashMap<PathBuf, UpdateNames> = HashMap::new();
    for m in &mods {
        if let Some(d) = m.path.parent() {
            by_dir.entry(d.to_path_buf()).or_default().add(&m.path);
        }
    }
    let wanted = |m: &crate::ModEntry| only.as_ref().is_none_or(|o| o.contains(&crate::xtra_broken::checked_key(&m.path)));
    let saved_of = |utoc: &Path| crate::xtra_uat_cli::saved_for_game(utoc, crate::xtra_uat_cli::files_of(utoc)?, &game);
    // read together: one mod at a time, the saved listings were most of this command
    let listings: HashMap<&Path, crate::xtra_uat_cli::Listing> =
        mods.par_iter().filter(|m| wanted(m)).filter_map(|m| m.utoc_path.as_deref()).filter_map(|u| Some((u, saved_of(u)?))).collect();
    // and the details, which look at each mod's files
    let details_of: HashMap<&Path, Result<crate::ModDetails, String>> = mods
        .par_iter()
        .filter(|m| !stop() && wanted(m) && m.utoc_path.is_some() && !crate::xtra_setup::is_managed_loader(&m.path))
        .map(|m| (m.path.as_path(), crate::compute_mod_details(&m.path, state)))
        .collect();
    let stock = std::sync::OnceLock::new();
    let total = mods.len();
    let list = mods
        .iter()
        .enumerate()
        .take_while(|_| !stop())
        .filter_map(|(i, m)| {
            if i % 8 == 0 || i + 1 == total {
                at(i + 1, total);
            }
            if !wanted(m) { return None; }
            let utoc = m.utoc_path.clone()?;
            if crate::xtra_setup::is_managed_loader(&m.path) { return None; }
            let stem = crate::xtra_bundle::stem_of(&m.path);
            let siblings = by_dir.get(m.path.parent()?)?;
            // an original with its update beside it: <name>_BROKEN, or <name> next to <name>_UPDATED
            let fixed = siblings.fixed(&stem);
            if !unbroken_stem(&stem).eq_ignore_ascii_case(&stem) || (!fixed.eq_ignore_ascii_case(&stem) && siblings.stems.contains(&fixed.to_lowercase())) {
                return None;
            }
            let details = match details_of.get(m.path.as_path())? {
                Ok(d) => d,
                Err(e) => {
                    unread.lock().unwrap().push(format!("{}: {e}", m.path.display()));
                    return None;
                }
            };
            if crate::xtra_never_touch::never_touch(&details.files) { return None; }
            // one not saved yet is asked for again: the check of its materials below saves it
            let saved = || listings.get(utoc.as_path()).cloned().or_else(|| saved_of(&utoc));
            // by class too: a UI material named M_..._Inst is no MI_ (xtra_broken::material_instances)
            let listed = updatable(&details.category, &details.files)
                // Season 11: emote animations it rewrites in the new layout, and encrypted mods it decrypts
                || details.files.iter().any(|f| crate::xtra_broken::is_animation(&crate::xtra_broken::match_key(f)))
                || crate::xtra_encrypt::encrypted(&utoc)
                // a recolor alone, its texture moved by the game
                || paks.as_ref().is_some_and(|p| crate::xtra_moved_textures::needs(&|| stock.get_or_init(|| crate::xtra_iostore_read::Index::stock(p, &crate::xtra_iostore_read::aes_key())).clone(), &utoc, &details.files)
                    .unwrap_or_else(|e| { log::warn!("Listed without its texture check: {}: {e}", m.path.display()); true })
                    && build.as_deref().is_none_or(|b| crate::xtra_broken::never_update_at(&m.path, b) != Some(true)))
                || paks.as_ref().is_some_and(|p| {
                    let list = || saved().map(|l| Some(Some(l))).unwrap_or_else(|| crate::xtra_uat_cli::listing_until(&utoc, p, &stop));
                    !crate::xtra_broken::material_instances_by(builds.as_deref(), &details.files, list).unwrap_or_default().0.is_empty()
                });
            let marked_only = !listed && saved().is_some_and(|l| crate::xtra_broken::is_marked(&l));
            (listed || marked_only).then(|| VfxMod {
                marked_only,
                name: m.custom_name.clone().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| split_priority(&stem).0.to_string()),
                // the mod list leaves it empty for most mods: the details name it (the window's hero filter)
                hero: m.character_name.clone().filter(|c| !c.is_empty()).or_else(|| Some(details.character_name.clone()).filter(|c| !c.is_empty())),
                path: m.path.to_string_lossy().to_string(),
                utoc: utoc.to_string_lossy().to_string(),
                enabled: m.enabled,
                modified: m.modified_date,
                niagara: has_niagara(&details.files),
                materials: details.category != "VFX",
                ui: details.category == "UI",
            })
        })
        .collect::<Vec<_>>();
    problems.extend(unread.into_inner().unwrap());
    if stop() { return Err(LIST_PAUSED.into()); }
    let mut types: HashMap<PathBuf, String> = details_of.iter().filter_map(|(p, d)| Some((p.to_path_buf(), d.as_ref().ok()?.category.clone()))).collect();
    drop((listings, details_of));
    let all = mods.into_iter().filter(|_| only.is_none()).map(|m| ScanRow {
        category: types.remove(&m.path),
        path: m.path, utoc_path: m.utoc_path, enabled: m.enabled, custom_name: m.custom_name,
        character_name: m.character_name, modified_date: m.modified_date,
    }).collect();
    Ok(VfxMods { mods: list, all, problems })
}

/// the size and time of each file of a mod (the .utoc, each .ucas, the .pak on or off) as one text, so a replaced file reads as a different mod
/// None while any part of the mod is missing
pub(crate) fn files_id(utoc: &Path) -> Option<String> {
    let at = |t: std::time::SystemTime| t.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let mut id: Vec<String> = crate::xtra_uat_cli::files_of(utoc)?.iter().map(|(_, size, t)| format!("{size}:{}", at(*t))).collect();
    if let Some(m) = crate::xtra_bundle::mains(utoc).into_iter().find_map(|p| crate::xtra_look::metadata(&p).ok()) {
        id.push(format!("pak {}:{}", m.len(), m.modified().map_or(0, at)));
    }
    Some(id.join("|"))
}

/// Whether the mod's .pak can be listed: its packages are in no mod's file list otherwise, and "it has none" is not known.
pub(crate) fn pak_listed(utoc: &Path) -> bool {
    crate::xtra_bundle::mains(utoc).into_iter().find(|p| p.is_file()).is_none_or(|p| crate::xtra_details_direct::pak_list_first(&p).is_ok())
}

/// extracts a hybrid mod's .pak half into out beside what is there, never over it: packages by .uasset or .umap, raw files as they are
/// Returns nothing when the .pak holds only the IoStore chunk list. Reading only the .utoc half drops the rest of the mod
pub(crate) fn pak_half(main: &Path, out: &Path) -> Result<Vec<String>, String> {
    let pak = crate::xtra_vfx_names::main_file(main)?;
    let aes = Some(crate::install_mod::AES_KEY_HEX);
    let own = |f: &str| {
        let l = f.to_ascii_lowercase();
        !l.contains("chunknames") && !l.contains("patched_files")
    };
    let listed = crate::xtra_details_direct::pak_list_first(&pak).map_err(|e| format!("{}: {e}", pak.display()))?;
    if !listed.files.iter().any(|f| own(&f.path)) {
        return Ok(Vec::new());
    }
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let tmp = std::env::temp_dir().join("repak-x").join("pakhalf").join(format!("{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&tmp);
    let r = (|| {
        crate::xtra_extract::extract_pak_all(&pak.to_string_lossy(), &tmp.to_string_lossy(), aes)?;
        let mut found = Vec::new();
        for e in walkdir::WalkDir::new(&tmp).into_iter().flatten().filter(|e| e.file_type().is_file()) {
            let Ok(rel) = e.path().strip_prefix(&tmp) else { continue };
            let rel_s = rel.to_string_lossy().replace('\\', "/");
            if !own(&rel_s) {
                continue;
            }
            let to = out.join(rel);
            if to.exists() {
                continue; // the .utoc half's copy stands
            }
            std::fs::create_dir_all(to.parent().unwrap_or(out)).map_err(|e| e.to_string())?;
            std::fs::rename(e.path(), &to).or_else(|_| std::fs::copy(e.path(), &to).map(|_| ())).map_err(|e| e.to_string())?;
            let x = rel_s.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
            if !["uexp", "ubulk", "uptnl"].contains(&x.as_str()) {
                found.push(to.to_string_lossy().replace('\\', "/"));
            }
        }
        Ok::<_, String>(found)
    })();
    let _ = std::fs::remove_dir_all(&tmp);
    r
}

/// pipeline.ts: pak_half for the mod at `mod_path` into the run's mod extract.
#[tauri::command]
pub async fn xtra_vfx_pak_half(mod_path: String, mod_extract: String) -> Result<Vec<String>, String> {
    crate::xtra_lock::output(Path::new(&mod_extract)).map_err(crate::xtra_lock::plain)?;
    tauri::async_runtime::spawn_blocking(move || pak_half(Path::new(&mod_path), Path::new(&mod_extract))).await.map_err(|e| e.to_string())?
}

/// A mod's packages, keyed by their path in the mod (class_key).
#[derive(Serialize, Debug, PartialEq)]
pub struct Classes {
    /// each one's class, so a material named like a texture (T_, SK_, SM_) reads as what it is
    classes: HashMap<String, String>,
    /// the ones the game cannot load as they are: damaged (no class), moved (a class a game update moved), or stale
    marks: HashMap<String, String>,
}

fn classes_of(listed: crate::xtra_uat_cli::Listing) -> Classes {
    let marks = listed.iter().filter(|(_, _, mark)| !mark.is_empty()).map(|(p, _, mark)| (class_key(p), mark.clone())).collect();
    Classes { marks, classes: listed.into_iter().map(|(p, class, _)| (class_key(&p), class)).collect() }
}

/// None when the mod cannot be listed. Both come from one listing: each one looks at every game container.
#[tauri::command]
pub async fn xtra_vfx_classes(mod_path: String, game_paks: String) -> Option<Classes> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::xtra_uat_cli::listing(&crate::xtra_bundle::companion(Path::new(&mod_path), "utoc"), Path::new(&game_paks)).map(classes_of)
    })
    .await
    .ok()
    .flatten()
}

/// Whether a mod's files hold a Niagara system or emitter (NS_ or NE_).
fn has_niagara(files: &[String]) -> bool {
    files.iter().any(|f| {
        let n = f.replace('\\', "/").rsplit('/').next().unwrap_or_default().to_ascii_lowercase();
        (n.starts_with("ns_") || n.starts_with("ne_")) && n.ends_with(".uasset")
    })
}

/// Of `mod_paths`, the mods that carry Niagara (the setup report's flag). Details come from the Library's cache.
#[tauri::command]
pub async fn xtra_niagara_mods(mod_paths: Vec<String>, state: State<'_, Arc<Mutex<AppState>>>) -> Result<Vec<String>, String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        mod_paths.into_iter().filter(|p| crate::compute_mod_details(&PathBuf::from(p), &state).is_ok_and(|d| has_niagara(&d.files))).collect()
    })
    .await
    .map_err(|e| e.to_string())
}

#[derive(Serialize, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct GameBuild {
    /// When the newest game container was written (seconds): the last update
    updated: u64,
    generation: Option<String>,
    /// The newest of the patch container names' changelist (Patch_-Windows_1.1.<cl>_P.utoc) and version.json's
    cl: Option<u64>,
}

fn patch_number(p: &Path) -> Option<u64> {
    let name = p.file_stem()?.to_string_lossy();
    let core = name.strip_suffix("_P")?;
    core.rsplit(['.', '_']).next()?.parse::<u64>().ok().filter(|n| *n > 100_000)
}

fn newest_cl(paks: &Path, patch: Option<u64>) -> Option<u64> {
    let cl = patch.max(version_json_cl(paks));
    if let Some(c) = cl {
        LAST_GAME_CL.store(c, std::sync::atomic::Ordering::Relaxed);
    }
    cl
}

fn game_build(paks: &Path) -> GameBuild {
    // one look at the game's files answers both, and without a whole generation the dates are read by themselves
    let whole = crate::xtra_iostore_read::game_generation(paks, true).ok();
    let containers = whole.as_ref().map_or_else(|| crate::xtra_broken::game_containers(paks), |g| crate::xtra_broken::containers_of(g));
    let cl = newest_cl(paks, containers.iter().filter_map(|(p, ..)| patch_number(p)).max());
    GameBuild { updated: containers.iter().map(|c| c.2).max().unwrap_or(0), generation: whole.and_then(|g| crate::xtra_vfx_names::named(&g)), cl }
}

/// The changelist in <game>\MarvelGame\version.json, three folders above Paks: a season rebuild leaves no patch containers to name it.
pub(crate) fn version_json_cl(paks: &Path) -> Option<u64> {
    let text = std::fs::read(paks.ancestors().nth(3)?.join("version.json")).ok()?;
    serde_json::from_slice::<serde_json::Value>(&text).ok()?.get("changelist")?.as_u64().filter(|cl| *cl > 100_000)
}

/// the installed game's build as last read, which the USMAP check uses since it has no game folder of its own
static LAST_GAME_CL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// LAST_GAME_CL, read from the game itself when nothing has read it yet (a first start asks for mappings before that). 0: not known.
pub(crate) fn installed_cl() -> u64 {
    last_or_read(LAST_GAME_CL.load(std::sync::atomic::Ordering::Relaxed), crate::xtra_lock::mods_folder().as_deref())
}

fn last_or_read(last: u64, mods: Option<&Path>) -> u64 {
    match last {
        0 => mods.and_then(crate::xtra_broken::paks_dir).and_then(|p| game_cl(&p)).unwrap_or(0),
        cl => cl,
    }
}

/// The installed game's build (its newest patch changelist or version.json's), when either has one.
pub(crate) fn game_cl(paks: &Path) -> Option<u64> {
    // A changelist alone needs the readable patch names and version.json. Full checks still use game_build.
    let patch = std::fs::read_dir(paks).into_iter().flatten().flatten().filter_map(|e| {
        let path = e.path();
        let cl = patch_number(&path)?;
        if !crate::xtra_broken::is_game_container(&e.file_name().to_string_lossy()) { return None; }
        std::fs::metadata(path).ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
        Some(cl)
    }).max();
    newest_cl(paks, patch)
}

/// The installed game's last update and build, for the Update VFX mods notice and the USMAP check.
#[tauri::command(async)]
pub fn xtra_game_build(state: State<'_, Arc<Mutex<AppState>>>) -> GameBuild {
    let mods = state.lock().unwrap().game_path.clone();
    mods.ancestors().find(|p| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("Paks"))).map(game_build).unwrap_or_default()
}

/// files whose game copy an update rewrote after the mod was written are left out: the updater copies Niagara files as they are, and one cooked for the old game can crash it
/// shortcut: "written" is the file's modified time, so an old archive install looks current. Upgrade to the packages' cook build when they carry one
pub(crate) fn stale(mod_path: &str, game_paks: &str, files: &[String]) -> Result<Vec<String>, String> {
    let path = Path::new(mod_path);
    let written = std::fs::metadata(path).and_then(|m| m.modified()).map_err(|e| format!("{}: {e}", path.display()))?;
    let written = written.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let written = crate::xtra_stamp::made(path, written);
    // the game is the one set in Setup, never one guessed from the mod's folder, so a mod chosen from Downloads is checked too
    stale_in(whole_list(Path::new(game_paks)).as_deref(), files, written)
}

/// The game's asset list when no container is missing from it.
pub(crate) fn whole_list(paks: &Path) -> Option<std::sync::Arc<crate::xtra_broken::GameAssets>> {
    crate::xtra_broken::game_assets(paks).filter(crate::xtra_broken::whole_list)
}

/// stale by a list already at hand (whole_list), for a mod made at `made`.
pub(crate) fn stale_in(game: Option<&crate::xtra_broken::GameAssets>, files: &[String], made: u64) -> Result<Vec<String>, String> {
    match game {
        Some(g) => Ok(crate::xtra_broken::stale_in(g, files, made)),
        None if files.is_empty() => Ok(Vec::new()),
        // If a game container cannot be read, "not stale" is not known, and a rebuild on the game's current copy is not either
        None => Err("Not updated: one of the game's files could not be read, so which of its files are old is not known. Close what uses the game's files, or verify them in Steam.".into()),
    }
}

/// the original an update was made from, if still beside it: _ORIGINAL, _BROKEN, or the plain _P name for _UPDATED
pub(crate) fn original_of(mod_path: &Path) -> Option<PathBuf> {
    let stem = mod_path.file_stem()?.to_string_lossy().to_string();
    let dir = mod_path.parent()?;
    // lists the folder's files once and keeps them while the folder's time stands, since a listing per call is slow
    type Listing = (HashMap<String, PathBuf>, HashSet<String>);
    static LISTED: std::sync::Mutex<Option<HashMap<PathBuf, (Option<std::time::SystemTime>, Listing)>>> = std::sync::Mutex::new(None);
    // a scan of every file name per mod, on every verdict call, was most of xtra_broken_mods' time
    let listed = |f: &mut dyn FnMut(&Listing)| {
        let at = std::fs::metadata(dir).and_then(|m| m.modified()).ok();
        let mut all = LISTED.lock().unwrap_or_else(|e| e.into_inner());
        let cached = all.get_or_insert_with(HashMap::new);
        if at.is_none() || cached.get(dir).is_none_or(|(t, _)| *t != at) {
            let utocs = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("utoc")))
                .filter_map(|p| Some((p.file_stem()?.to_string_lossy().to_lowercase(), p)))
                .collect();
            cached.insert(dir.to_path_buf(), (at, (utocs, stems_in(dir))));
        }
        f(&cached[dir].1)
    };
    let utoc = |s: &str| {
        let mut hit = None;
        listed(&mut |(utocs, _)| hit = utocs.get(&s.to_lowercase()).cloned());
        hit
    };
    if partial_stem(&stem).eq_ignore_ascii_case(&stem) {
        return utoc(&original_stem(&stem));
    }
    let broken = broken_stem(&stem);
    if !broken.eq_ignore_ascii_case(&stem) {
        if let Some(o) = utoc(&broken) {
            return Some(o);
        }
    }
    if is_update(&stem) {
        let mut siblings = HashSet::new();
        listed(&mut |(_, stems)| siblings = stems.clone());
        let me = stem.to_lowercase();
        // only originals whose plain update name clashes need fixed_stem_among, which walks every sibling and is slow
        let mut plain: HashMap<String, usize> = HashMap::new();
        for t in siblings.iter().filter(|t| !is_update(t)) {
            *plain.entry(fixed_stem(t).to_lowercase()).or_default() += 1;
        }
        let named = |t: &String| {
            let p = fixed_stem(t);
            if plain.get(&p.to_lowercase()) == Some(&1) { p } else { fixed_stem_among(t, &siblings) }
        };
        return siblings.iter().find(|t| **t != me && !is_update(t) && named(t).eq_ignore_ascii_case(&stem)).and_then(|t| utoc(t));
    }
    None
}

/// the original an update starts from when it is still there, since an earlier update can lack or carry bad parts
pub(crate) fn source_of(mod_path: &Path) -> PathBuf {
    source_among(mod_path, &crate::xtra_family::related)
}

/// A like-named original is used only when it is known to be this mod's own.
fn source_among(mod_path: &Path, own: &dyn Fn(&Path, &Path) -> bool) -> PathBuf {
    original_of(mod_path).filter(|o| own(o, mod_path)).unwrap_or_else(|| mod_path.to_path_buf())
}

fn repairable(path: &Path) -> Result<(), String> {
    if crate::xtra_setup::is_managed_loader(path) {
        return Err("This project loader is managed in Setup. The Mod Updater cannot change or turn it off.".into());
    }
    Ok(())
}

#[test]
fn one_listing_gives_the_classes_and_the_marks() {
    let row = |p: &str, class: &str, mark: &str| (p.to_string(), class.to_string(), mark.to_string());
    let of = |rows: &[(&str, &str)]| rows.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<HashMap<_, _>>();
    let got = classes_of(vec![row("../../Marvel/X/MI_A.uasset", "MaterialInstanceConstant", ""), row("Marvel\\X\\BP_B.uasset", "", "damaged")]);
    assert_eq!(got, Classes { classes: of(&[("marvel/x/mi_a", "MaterialInstanceConstant"), ("marvel/x/bp_b", "")]), marks: of(&[("marvel/x/bp_b", "damaged")]) });
}

#[test]
fn project_loader_is_refused_before_repair() {
    for ext in ["pak", "bak_repak", "utoc"] {
        let path = format!("{}.{ext}", crate::xtra_setup::GALACTA_STEM);
        assert!(repairable(Path::new(&path)).is_err());
        assert!(source_of_mod(path).is_err());
    }
    assert!(repairable(Path::new("OrdinaryMod.utoc")).is_ok());
}

#[tauri::command(async)]
pub fn xtra_vfx_source(mod_path: String, own: Option<bool>) -> Result<String, String> {
    // repakxtra: the guard runs before any extract, refusing a never-touch mod and the original an update would start from
    // A mod that cannot be told apart now is refused too
    let source = if own == Some(true) { repairable(Path::new(&mod_path)).map(|()| mod_path.clone())? } else { source_of_mod(mod_path.clone())? };
    crate::xtra_never_touch::guarded(&[PathBuf::from(&mod_path), PathBuf::from(&source)], &[])?;
    Ok(source)
}

/// The file an update of `mod_path` starts from (its kept original when it has one), refused for a mod no update may touch.
pub(crate) fn source_of_mod(mod_path: String) -> Result<String, String> {
    repairable(Path::new(&mod_path))?;
    let source = source_of(Path::new(&mod_path));
    repairable(&source)?;
    Ok(source.to_string_lossy().to_string())
}

/// A listed package path as pipeline.ts keys it (assetKey): lowercase, forward slashes, no ../ or extension.
fn class_key(p: &str) -> String {
    let p = p.replace('\\', "/").to_lowercase();
    let p = p.trim_start_matches("../");
    p.strip_suffix(".uasset").unwrap_or(p).to_string()
}

/// the originals of an updated mod in Recently deleted, newest first, so a damaged update can start again from one
fn trashed_originals(mod_path: &Path, trash_root: &Path) -> Vec<PathBuf> {
    let (Some(stem), Some(dir)) = (mod_path.file_stem().map(|s| s.to_string_lossy().to_string()), mod_path.parent()) else { return Vec::new() };
    let names: Vec<String> = [Some(broken_stem(&stem)), update_base_stem(&stem)].into_iter().flatten().filter(|n| !n.eq_ignore_ascii_case(&stem)).collect();
    let same = |a: &Path, b: &Path| a.to_string_lossy().replace('\\', "/").eq_ignore_ascii_case(&b.to_string_lossy().replace('\\', "/"));
    let mut found: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(trash_root)
        .into_iter()
        .flatten()
        .flatten()
        .flat_map(|e| std::fs::read_dir(e.path()).into_iter().flatten().flatten())
        .map(|f| f.path())
        .filter(|f| f.extension().is_some_and(|x| x.eq_ignore_ascii_case("utoc")) && f.with_extension("ucas").is_file())
        .filter(|f| f.file_stem().is_some_and(|s| names.iter().any(|n| n.eq_ignore_ascii_case(&s.to_string_lossy()))))
        .filter_map(|f| {
            let record = f.with_file_name(format!("{}.from", f.file_name()?.to_string_lossy()));
            let from = PathBuf::from(std::fs::read_to_string(&record).ok()?.trim());
            if !same(from.parent()?, dir) {
                return None;
            }
            Some((std::fs::metadata(&record).ok()?.modified().ok()?, f))
        })
        .collect();
    found.sort();
    found.into_iter().rev().map(|(_, f)| f).collect()
}

#[tauri::command(async)]
pub fn xtra_vfx_trashed_originals(mod_path: String) -> Vec<String> {
    trashed_originals(Path::new(&mod_path), &crate::xtra_trash::trash_dir()).iter().map(|p| p.to_string_lossy().to_string()).collect()
}

#[tauri::command]
pub async fn xtra_vfx_stale(mod_path: String, game_paks: String, files: Vec<String>) -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(move || stale(&mod_path, &game_paks, &files)).await.map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_the_converter_starts_the_tool_only_while_it_converts_first() {
        assert_eq!(to_warm(true, || panic!("the game folder is not even looked for")), Ok(None));
        assert_eq!(to_warm(false, || Ok("Paks".into())), Ok(Some("Paks".into())));
    }

    #[test]
    fn asked_for_some_mods_the_updaters_list_leaves_out_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        for f in ["zzOne_9999999_P.pak", "zzTwo_9999999_P.pak"] { std::fs::write(dir.path().join(f), b"mod").unwrap(); }
        crate::xtra_asset_shaders::tests::container(dir.path(), "zzTwo_9999999_P", &[("Marvel/VFX/Materials/MI_Zz", b"asset".to_vec())]);
        let state = Arc::new(Mutex::new(AppState { game_path: dir.path().to_path_buf(), ..Default::default() }));
        let list = |only: Option<&[String]>| vfx_mods(&state, only, &|| false, &|_, _| ()).unwrap();
        let every = list(None);
        assert_eq!((every.all.len(), every.mods.len(), every.problems.len()), (2, 1, 0));
        let typed: Vec<_> = every.all.iter().filter_map(|m| m.category.as_deref()).collect();
        assert_eq!(typed, ["VFX"], "a mod the page lists has its type");
        assert!(list(Some(&[dir.path().join("zzOne_9999999_P.pak").to_string_lossy().into()])).all.is_empty());
        assert!(vfx_mods(&state, None, &|| true, &|_, _| ()).is_err(), "a paused list is no list");
        let gone = dir.path().join("gone");
        assert!(matches!(&unopened(&gone, &|| false)[..], [line] if line.contains("gone")));
        assert!(unopened(&gone, &|| true).is_empty());
    }

    #[test]
    fn a_mod_is_passed_over_only_when_asked_and_without_work() {
        let all = || ["b", "a", "d", "c"].map(String::from).to_vec();
        let ask = |p: &Path| match p.to_str().unwrap() {
            "a" => panic!("its files cannot be asked"),
            p => p == "b",
        };
        assert_eq!(with_work(all(), ask), ["b", "a"]);
        let over = Arc::new(Scan { over: true.into(), ..Scan::default() });
        assert_eq!(tauri::async_runtime::block_on(as_scan(over, async { with_work(all(), ask) })), all(), "after a stop the scan's own loop says so");
    }

    #[test]
    fn a_scan_yields_to_a_preview_for_at_most_the_cap_and_ends_on_cancel() {
        use std::time::{Duration, Instant};
        let busy = Busy::default();
        let t = Instant::now();
        busy.wait(Duration::from_secs(5), &|| false);
        assert!(t.elapsed() < Duration::from_millis(100), "no preview: no pause");
        busy.enter();
        let t = Instant::now();
        busy.wait(Duration::from_millis(200), &|| false);
        assert!(t.elapsed() >= Duration::from_millis(200), "pauses while a preview runs");
        let t = Instant::now();
        busy.wait(Duration::from_millis(200), &|| false);
        assert!(t.elapsed() < Duration::from_millis(100), "the cap is spent for the whole open period, so the scan goes on");
        busy.enter();
        busy.leave();
        let t = Instant::now();
        busy.wait(Duration::from_millis(200), &|| false);
        assert!(t.elapsed() < Duration::from_millis(100), "a second preview does not restart the cap");
        busy.leave();
        busy.enter();
        let (t, flag) = (Instant::now(), std::sync::atomic::AtomicBool::new(false));
        std::thread::scope(|s| {
            s.spawn(|| { std::thread::sleep(Duration::from_millis(100)); flag.store(true, std::sync::atomic::Ordering::SeqCst); });
            busy.wait(Duration::from_secs(30), &|| flag.load(std::sync::atomic::Ordering::SeqCst));
        });
        assert!(t.elapsed() < Duration::from_secs(2), "a cancel ends the pause");
        let t = Instant::now();
        let busy = std::sync::Arc::new(busy);
        let b = busy.clone();
        let ender = std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(100)); b.leave(); });
        busy.wait(Duration::from_secs(30), &|| false);
        ender.join().unwrap();
        assert!(t.elapsed() < Duration::from_secs(2), "the scan resumes when the preview ends");
    }

    #[test]
    fn turning_off_a_disabled_main_leaves_its_enabled_sibling_alone() {
        let dir = tempfile::tempdir().unwrap();
        let on = dir.path().join("Glow.pak");
        let off = on.with_extension("bak_repak");
        std::fs::write(&on, []).unwrap();
        std::fs::write(&off, []).unwrap();
        assert!(!enabled_for_turn_off(&off, &on));
        assert!(enabled_for_turn_off(&on, &on));
        assert!(enabled_for_turn_off(&on.with_extension("utoc"), &on));
    }

    #[test]
    fn any_file_of_a_mod_replaced_is_another_mod() {
        let dir = tempfile::tempdir().unwrap();
        let utoc = dir.path().join("M_9999999_P.utoc");
        let at = std::time::SystemTime::now() - std::time::Duration::from_secs(9_000);
        for (x, age) in [("utoc", 0), ("ucas", 0), ("pak", 2_000)] {
            let p = utoc.with_extension(x);
            std::fs::write(&p, b"toc").unwrap();
            std::fs::File::options().write(true).open(&p).unwrap().set_modified(at - std::time::Duration::from_secs(age)).unwrap();
        }
        let before = files_id(&utoc).unwrap();
        // the same size, and still older than the .utoc
        std::fs::File::options().write(true).open(utoc.with_extension("pak")).unwrap().set_modified(at - std::time::Duration::from_secs(500)).unwrap();
        assert_ne!(files_id(&utoc).unwrap(), before);
        std::fs::rename(utoc.with_extension("pak"), utoc.with_extension("bak_repak")).unwrap();
        let off = files_id(&utoc).unwrap();
        std::fs::rename(utoc.with_extension("bak_repak"), utoc.with_extension("pak")).unwrap();
        assert_eq!(files_id(&utoc).unwrap(), off, "on or off is the same mod");
        std::fs::remove_file(utoc.with_extension("ucas")).unwrap();
        assert_eq!(files_id(&utoc), None, "half of it is there");
    }

    #[tokio::test]
    async fn lost_delete_reply_waits_for_the_move_and_only_drops_missing_paths() {
        let d = tempfile::tempdir().unwrap();
        let path = |name: &str| d.path().join(name).to_string_lossy().into_owned();
        let (keep, moved) = (path("mod.pak"), path("mod.bak_repak"));
        std::fs::write(&keep, []).unwrap();
        std::fs::write(&moved, []).unwrap();
        let moving = crate::xtra_trash::ONE_MOVE.lock().await;
        let read = xtra_vfx_missing(vec![keep, moved.clone()]);
        tokio::pin!(read);
        tokio::select! { biased; _ = &mut read => panic!("checked during a move"), _ = std::future::ready(()) => {} }
        std::fs::rename(&moved, path("trash")).unwrap();
        drop(moving);
        assert_eq!(read.await, [moved]);
    }

    #[tokio::test]
    async fn a_scan_answered_for_stops_on_its_other_threads_too() {
        let this = Arc::new(Scan::default());
        let stop = as_scan(this.clone(), async { stopping_here() }).await;
        let was = stopping();
        assert_eq!(std::thread::scope(|s| s.spawn(&stop).join().unwrap()), was);
        // the Library was answered without it: a Resume does not bring it back
        this.over.store(true, std::sync::atomic::Ordering::SeqCst);
        assert!(std::thread::scope(|s| s.spawn(&stop).join().unwrap()));
        this.over.store(false, std::sync::atomic::Ordering::SeqCst);
        assert!(stop(), "seen once, it stays");
    }

    #[tokio::test]
    async fn stopping_drops_the_mod_in_the_middle_and_waits_for_nothing() {
        use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
        static DROPPED: AtomicBool = AtomicBool::new(false);
        struct Work;
        impl Drop for Work {
            fn drop(&mut self) {
                DROPPED.store(true, Relaxed);
            }
        }
        let t = std::time::Instant::now();
        let long = async {
            let _work = Work;
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
        };
        assert!(until(|| t.elapsed().as_millis() > 100, long).await.is_none());
        assert!(DROPPED.load(Relaxed) && t.elapsed().as_secs() < 5);
        // a tool call that cannot end: not waited for
        let stuck = tokio::task::spawn_blocking(|| std::thread::sleep(std::time::Duration::from_millis(1500)));
        let t = std::time::Instant::now();
        assert!(until(|| t.elapsed().as_millis() > 100, stuck).await.is_none() && t.elapsed().as_millis() < 1200, "{:?}", t.elapsed());
        assert_eq!(until(|| true, async { 1 }).await, Some(1), "done before anyone asked");
        // a part of a scan that gives no one a chance to ask: the answer does not wait for it, and it goes on to its end
        let busy = tauri::async_runtime::spawn(async { std::thread::sleep(std::time::Duration::from_millis(2500)); 7 });
        let t = std::time::Instant::now();
        let left = ended_soon(|| true, busy).await;
        assert!(t.elapsed().as_millis() < 2000, "{:?}", t.elapsed());
        assert_eq!(left.err().expect("it still runs").await.unwrap(), 7);
        // a Resume that comes before that part is over does not keep it going: the scan's own stop does not go away
        let mine: Arc<Scan> = Arc::default();
        let t = std::time::Instant::now();
        let scan = tauri::async_runtime::spawn(as_scan(mine.clone(), async {
            until(held, async { std::thread::sleep(std::time::Duration::from_millis(600)); tokio::time::sleep(std::time::Duration::from_secs(30)).await }).await
        }));
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        mine.over.store(true, Relaxed);
        assert!(scan.await.unwrap().is_none() && t.elapsed().as_secs() < 10 && !held(), "{:?}", t.elapsed());
        // and it marks nothing as stopped any more: a run that started since would end as paused
        STOPPED.store(false, Relaxed);
        let mine: Arc<Scan> = Arc::new(Scan { over: AtomicBool::new(true), ..Default::default() });
        as_scan(mine.clone(), async {
            assert!(!background_may_run() && unless_stopped(std::future::pending::<()>()).await.is_none() && unless_held(std::future::pending::<()>()).await.is_none());
        })
        .await;
        assert!(!STOPPED.load(Relaxed));
        assert!(mine.reads.load(Relaxed), "it asked whether it may read");
        let quick = tauri::async_runtime::spawn(async { tokio::time::sleep(std::time::Duration::from_millis(200)).await; 8 });
        assert_eq!(ended_soon(|| true, quick).await.ok().expect("ended in time").unwrap(), 8);
    }

    #[test]
    fn only_a_file_in_use_gets_the_plain_message() {
        assert!(in_use_message(&std::io::Error::from_raw_os_error(32)).unwrap().contains("try again"));
        assert!(in_use_message(&std::io::Error::from_raw_os_error(5)).is_none(), "access denied keeps the system text");
    }

    #[test]
    fn a_new_run_keeps_the_other_runs_a_review_waits_on() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["run-a/stage", "vanilla-old", "vanilla-now"] {
            std::fs::create_dir_all(dir.path().join(name)).unwrap();
        }
        sweep_caches(dir.path(), &dir.path().join("vanilla-now"));
        let mut left: Vec<_> = std::fs::read_dir(dir.path()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
        left.sort();
        assert_eq!(left, ["run-a", "vanilla-now"]);
    }

    #[test]
    fn a_closed_apps_runs_and_older_game_caches_are_retired_the_newest_stays() {
        let dir = tempfile::tempdir().unwrap();
        let day = std::time::Duration::from_secs(86_400);
        for (name, age) in [("run-a", 0), ("vanilla-old", 9), ("vanilla-new", 1), ("vanilla-older", 30)] {
            std::fs::create_dir_all(dir.path().join(name)).unwrap();
            let f = std::fs::File::create(dir.path().join(name).join("index.json")).unwrap();
            f.set_modified(std::time::SystemTime::now() - day * age).unwrap();
        }
        retire_in(dir.path());
        let mut left: Vec<_> = std::fs::read_dir(dir.path()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
        left.sort();
        assert_eq!(left, ["retired-run-a", "retired-vanilla-old", "retired-vanilla-older", "vanilla-new"]);
    }

    #[test]
    fn tools_built_from_the_same_source_share_an_id() {
        let dir = tempfile::tempdir().unwrap();
        let (one, two) = (dir.path().join("a"), dir.path().join("b"));
        for (d, bytes) in [(&one, b"build 1"), (&two, b"build 2")] {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join("UAssetTool.dll"), bytes).unwrap();
        }
        let id = |d: &PathBuf| tools_id(&[d.join("UAssetTool.dll")]).unwrap();
        assert_ne!(id(&one), id(&two), "no stamp: the bytes decide");
        for d in [&one, &two] { std::fs::write(d.join(TOOL_SOURCE), "abc123\n").unwrap(); }
        assert_eq!(id(&one), id(&two), "the same source: one id, whatever the bytes");
        std::fs::write(two.join(TOOL_SOURCE), "def456").unwrap();
        assert_ne!(id(&one), id(&two), "a new source: a new id");
        assert_eq!(tools_id(&[dir.path().join("missing.dll")]).unwrap(), "no tool", "the same at every launch");
        assert!(tools_id(&[dir.path().to_path_buf()]).is_err(), "there and unreadable");
        std::fs::remove_file(one.join("UAssetTool.dll")).unwrap();
        assert_eq!(id(&one), "source abc123", "the tool gone and its stamp left: saved records still count");
        // the workspace's own build (dev.ps1 or build.ps1 wrote its stamp): found where the app looks for it
        if let Some(cli) = crate::xtra_uat_cli::cli().filter(|c| c.with_file_name(TOOL_SOURCE).is_file()) {
            assert!(tools_id(&[cli]).unwrap().starts_with("source "), "the built tools are known by their source");
        }
    }
    use crate::vfx_updater::{commands as c, file_ops, logging, pipeline, progress::NoOpProgressSink};
    use serde_json::{json, Value};
    use std::io::{BufRead, Write};

    #[test]
    fn work_folders_of_runs_no_longer_alive_go_and_live_ones_stay() {
        let root = tempfile::tempdir().unwrap();
        let me = std::process::id();
        let dead = 4_000_000_001u32; // above any Windows process id
        for d in [format!("xcheck/{me}"), format!("xcheck/{dead}"), format!("pakhalf/{dead}-3"), format!("xmesh/{me}"), "xcheck/notapid".to_string(), format!("archives/{dead}-a1"), format!("hybrid/{me}-b2"), format!("xscan/{dead}"), format!("ko-out/{dead}"), format!("galacta/{dead}-1f2e")] {
            std::fs::create_dir_all(root.path().join(d).join("game")).unwrap();
        }
        sweep_in(root.path());
        assert!(root.path().join(format!("xcheck/{me}")).exists() && root.path().join(format!("xmesh/{me}")).exists(), "this run's stay");
        assert!(!root.path().join(format!("xcheck/{dead}")).exists() && !root.path().join(format!("pakhalf/{dead}-3")).exists(), "a closed run's go");
        assert!(root.path().join("xcheck/notapid").exists(), "what is not a run's is left alone");
        assert!(!root.path().join(format!("archives/{dead}-a1")).exists() && root.path().join(format!("hybrid/{me}-b2")).exists(), "unpacked archives and merges too");
        assert!(["xscan", "ko-out", "galacta"].iter().all(|k| std::fs::read_dir(root.path().join(k)).unwrap().next().is_none()), "the scan, KO, and Galacta folders too");
    }

    #[test]
    fn an_update_starts_again_from_the_original_beside_it() {
        let dir = tempfile::tempdir().unwrap();
        let touch = |s: &str| std::fs::write(dir.path().join(format!("{s}.utoc")), b"t").unwrap();
        let p = |s: &str| dir.path().join(format!("{s}.utoc"));
        for s in ["A_9999999_P", "A_BROKEN_9999999_P", "B_100_P", "B_UPDATED_9999999_P", "C_PARTIAL_9999999_P", "C_ORIGINAL_9999999_P", "D_9999999_P", "E_100_P", "E_200_P", "E_200_UPDATED_9999999_P"] {
            touch(s);
        }
        assert_eq!(original_of(&p("A_9999999_P")), Some(p("A_BROKEN_9999999_P")), "kept the name: its _BROKEN original");
        assert_eq!(original_of(&p("B_UPDATED_9999999_P")), Some(p("B_100_P")), "an _UPDATED one: the original it was named after");
        assert_eq!(original_of(&p("C_PARTIAL_9999999_P")), Some(p("C_ORIGINAL_9999999_P")));
        assert_eq!(original_of(&p("D_9999999_P")), None, "no original beside it: it starts from itself");
        assert_eq!(original_of(&p("A_BROKEN_9999999_P")), None, "the original itself");
        assert_eq!(original_of(&p("E_200_UPDATED_9999999_P")), Some(p("E_200_P")), "two originals share a name: the priority tells them apart");
    }

    #[test]
    fn niagara_is_an_ns_or_ne_uasset() {
        let files = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(has_niagara(&files(&["Marvel/Content/Marvel/VFX/NS_Burst.uasset"])));
        assert!(has_niagara(&files(&[r"Marvel\Content\VFX\ne_Spark.UASSET"])), "backslashes and case");
        assert!(!has_niagara(&files(&["Marvel/Content/Marvel/VFX/MI_Glow.uasset", "Marvel/Content/NS_Burst.uexp"])));
    }

    #[test]
    fn a_mod_with_material_instances_anywhere_can_be_updated() {
        let files = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(updatable("VFX", &[]), "the Library's VFX type");
        // a skin's own materials (MCU Black Aqua Shine): classed Texture, still material instances to rebuild
        assert!(updatable("Texture", &files(&["Marvel/Content/Marvel/Characters/1026/1026800/Materials/MI_1026800_Body_01.uasset", "Marvel/Content/Marvel/Characters/1026/1026800/Texture/T_1026800_Head_D.uasset"])));
        assert!(updatable("Mesh", &files(&["Marvel\\Content\\X\\mi_body.uasset"])), "any case, any slash");
        assert!(!updatable("Texture", &files(&["Marvel/Content/X/T_Body_D.uasset", "Marvel/Content/X/MI_Body.uexp"])), "textures only, or a material's .uexp alone");
        assert!(!updatable("Audio", &files(&["Marvel/Content/Audio/Mission_MI_01.bnk"])), "MI_ inside another name is not one");
        assert!(updatable("UI", &files(&["Marvel/Content/Marvel/UI/Blueprints/Battle/Custom/1026/WBP_Battle_Kill_1026_V3.uasset"])), "a KO prompt");
        assert!(!updatable("UI", &files(&["Marvel/Content/Marvel/UI/Blueprints/Battle/WBP_Battle_Hud.uasset"])), "another widget");
    }

    #[test]
    fn indexed_names_match_a_full_folder_search() {
        let mut dir = UpdateNames::default();
        for stem in ["One", "ONE", "A_99_P", "a_999_P", "B C_100_P", "B_C_100_P", "A_UPDATED_9999999_P", "Écho", "écho_12_P"] {
            dir.add(Path::new(&format!("{stem}.pak")));
        }
        for stem in dir.stems.iter().map(String::as_str).chain(["ONE", "Écho", "A_100_P", "One_UPDATED_9999999_P"]) {
            assert_eq!(dir.fixed(stem), fixed_stem_among(stem, &dir.stems), "{stem}");
        }
    }

    #[test]
    fn fixed_names_drop_the_priority_and_keep_one_updated() {
        assert_eq!(fixed_stem("BlueColoredVFX_9999999_P"), "BlueColoredVFX_UPDATED_9999999_P");
        assert_eq!(fixed_stem("BlueColoredVFX_UPDATED_9999999_P"), "BlueColoredVFX_UPDATED_V2_9999999_P", "an update of an update is its next version");
        assert_eq!(fixed_stem("BlueColoredVFX_UPDATED_V2_9999999_P"), "BlueColoredVFX_UPDATED_V3_9999999_P");
        assert_eq!(fixed_stem("BlueColoredVFX_updated_v9_9999999_P"), "BlueColoredVFX_UPDATED_V10_9999999_P", "any case, past 9");
        assert_eq!(fixed_stem("Mod_UPDATED_Vx_9999999_P"), "Mod_UPDATED_Vx_UPDATED_9999999_P", "not a version: an original's own name");
        assert_eq!(fixed_stem("bp-lime-vfx_vfx_noPG_v1_P"), "bp-lime-vfx_vfx_noPG_v1_UPDATED_9999999_P");
        assert_eq!(fixed_stem("My Mod 2"), "My_Mod_2_UPDATED_9999999_P");
        assert_eq!(fixed_stem("!JIRA_x_123_P"), "!JIRA_x_UPDATED_9999999_P");
        assert_eq!(fixed_stem("v_2_P_x"), "v_2_P_x_UPDATED_9999999_P");
    }

    #[test]
    fn broken_names_keep_the_priority_and_one_marker() {
        assert_eq!(broken_stem("BlueColoredVFX_9999999_P"), "BlueColoredVFX_BROKEN_9999999_P");
        assert_eq!(broken_stem("BlueColoredVFX_BROKEN_9999999_P"), "BlueColoredVFX_BROKEN_9999999_P");
        assert_eq!(broken_stem("bp-lime_P"), "bp-lime_BROKEN_P");
        assert_eq!(broken_stem("Plain"), "Plain_BROKEN");
        assert_eq!(unbroken_stem("BlueColoredVFX_BROKEN_9999999_P"), "BlueColoredVFX_9999999_P");
        assert_eq!(unbroken_stem("BlueColoredVFX_9999999_P"), "BlueColoredVFX_9999999_P");
        assert_eq!(update_base_stem("A_UPDATED_V2_9999999_P").as_deref(), Some("A_9999999_P"));
        assert_eq!(update_base_stem("A_UPDATED_9999999_P").as_deref(), Some("A_9999999_P"));
        assert_eq!(update_base_stem("A_9999999_P"), None);
    }

    #[test]
    fn updated_names_take_the_priority_when_two_originals_would_clash() {
        let set = |v: &[&str]| v.iter().map(|s| s.to_lowercase()).collect::<HashSet<_>>();
        assert_eq!(fixed_stem_among("A_9999999_P", &set(&["A_9999999_P", "B_P"])), "A_UPDATED_9999999_P", "no clash, the usual name");
        assert_eq!(fixed_stem_among("A_100_P", &set(&["A_100_P", "A_200_P"])), "A_100_UPDATED_9999999_P");
        assert_eq!(fixed_stem_among("A_200_P", &set(&["A_100_P", "A_200_P"])), "A_200_UPDATED_9999999_P");
        assert_eq!(fixed_stem_among("A_100_P", &set(&["A_100_P", "A_UPDATED_9999999_P"])), "A_UPDATED_9999999_P", "its earlier update is not a clash");
        assert_eq!(fixed_stem_among("A_100_UPDATED_9999999_P", &set(&["A_100_UPDATED_9999999_P", "A_200_P"])), "A_100_UPDATED_V2_9999999_P", "an update's next version");
        // names that differ only in a space and an underscore get the exact name's hash, so they still differ
        let both = set(&["A B_100_P", "A_B_100_P"]);
        let (x, y) = (fixed_stem_among("A B_100_P", &both), fixed_stem_among("A_B_100_P", &both));
        assert!(x != y && x.starts_with("A_B_100_") && x.ends_with("_UPDATED_9999999_P"), "{x} {y}");
    }

    #[test]
    fn multipart_source_refuses_placement_before_any_files_move() {
        let root = tempfile::tempdir().unwrap();
        let mods = root.path().join("mods");
        let stage = root.path().join("stage/out");
        for ext in ["pak", "ucas", "utoc"] {
            touch(&stage.with_extension(ext), "update");
            touch(&mods.join(format!("Example.{ext}")), "original");
        }
        let mut toc = vec![0; 144];
        toc[..16].copy_from_slice(b"-==--==--==--==-");
        toc[16] = 5;
        toc[52] = 2;
        std::fs::write(mods.join("Example.utoc"), &toc).unwrap();
        touch(&mods.join("Example_s1.ucas"), "second part");
        let trash = root.path().join("trash");
        let result = place(&mods.join("Example.utoc"), &stage, true, true, true, false, &trash);
        assert!(result.err().unwrap().contains("Export the update instead"));
        assert_eq!(std::fs::read_dir(&mods).unwrap().count(), 4);
        assert_eq!(std::fs::read(mods.join("Example.utoc")).unwrap(), toc);
        for (name, bytes) in [("Example.pak", "original"), ("Example.ucas", "original"), ("Example_s1.ucas", "second part")] {
            assert_eq!(std::fs::read(mods.join(name)).unwrap(), bytes.as_bytes());
        }
        assert!(!trash.exists());
    }

    #[test]
    fn place_leaves_the_mod_as_it_was_when_the_update_cannot_be_copied() {
        let root = std::env::temp_dir().join(format!("xvfx-fail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mods = root.join("mods");
        for x in ["pak", "utoc", "ucas"] {
            touch(&mods.join(format!("A_9999999_P.{x}")), "old");
        }
        for x in ["utoc", "ucas"] {
            touch(&root.join(format!("stage/out.{x}")), "new"); // no .pak staged after the first check passes: see below
        }
        touch(&root.join("stage/out.pak"), "new");
        // a directory where the .pak's temporary copy must go makes that copy fail after the .utoc and .ucas moved
        std::fs::create_dir_all(mods.join("A_9999999_P.pak.repakxtra-tmp")).unwrap();
        std::fs::write(mods.join("A_9999999_P.pak.repakxtra-tmp").join("x"), "block").unwrap();
        let err = place(&mods.join("A_9999999_P.utoc"), &root.join("stage/out"), true, true, false, false, &root.join("trash")).unwrap_err();
        assert!(err.contains("Nothing in the mods folder changed"), "{err}");
        for x in ["pak", "utoc", "ucas"] {
            assert_eq!(std::fs::read_to_string(mods.join(format!("A_9999999_P.{x}"))).unwrap(), "old", "the original is untouched");
        }
        assert!(!mods.join("A_BROKEN_9999999_P.bak_repak").exists());
        assert!(!mods.join("A_9999999_P.utoc.repakxtra-tmp").exists() && !mods.join("A_9999999_P.ucas.repakxtra-tmp").exists(), "no temporary copies left");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn kinds_match_the_upstream_mapping() {
        assert_eq!(kind_of("MaterialInstanceConstant"), "material_instance");
        assert_eq!(kind_of("BlueprintGeneratedClass"), "blueprint");
        assert_eq!(kind_of("NiagaraSystem"), "other");
        assert_eq!(kind_of("DatasmithAssetUserData"), "maybe", "a material instance whose user data comes first");
    }

    #[test]
    fn game_build_reads_the_newest_patch_changelist() {
        let dir = std::env::temp_dir().join(format!("xvfx-build-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for n in ["pakchunk0-Windows.utoc", "Patch_-Windows_1.1.3939753_P.utoc", "Patch_-Windows_1.1.3962284_P.utoc", "global.utoc"] {
            std::fs::write(dir.join(n), b"x").unwrap();
        }
        let b = game_build(&dir);
        assert!(b.generation.is_none(), "no payload is there yet");
        for n in ["pakchunk0-Windows.ucas", "Patch_-Windows_1.1.3939753_P.ucas", "Patch_-Windows_1.1.3962284_P.ucas", "global.ucas"] {
            std::fs::write(dir.join(n), b"xy").unwrap();
        }
        let whole = game_build(&dir);
        assert_eq!((whole.cl, whole.updated), (b.cl, b.updated), "the one look says what the two said");
        assert_eq!(whole.generation, crate::xtra_vfx_names::stock_generation(&dir));
        assert!(whole.generation.is_some());
        let read = crate::xtra_iostore_read::game_generation(&dir, true).unwrap();
        assert_eq!(crate::xtra_broken::containers_of(&read), crate::xtra_broken::game_containers(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(b.cl, Some(3962284));
        assert!(b.updated > 0);
    }

    #[test]
    fn a_changelist_alone_tracks_the_full_build_as_patches_arrive_and_leave() {
        let game = tempfile::tempdir().unwrap();
        let paks = game.path().join("MarvelGame/Marvel/Content/Paks");
        std::fs::create_dir_all(&paks).unwrap();
        let same = |cl| {
            assert_eq!(game_cl(&paks), cl);
            assert_eq!(game_build(&paks).cl, cl);
        };
        for name in ["Mod_99999999_P.utoc", "Patch_99999999_P.pak", "Patch_98765_P.utoc", "Patch_99999999_p.utoc"] {
            std::fs::write(paks.join(name), b"a").unwrap();
        }
        same(None);
        std::fs::write(game.path().join("MarvelGame/version.json"), br#"{"changelist":4190311}"#).unwrap();
        same(Some(4190311));
        let latest = paks.join("Patch_-Windows_1.1.4250000_P.utoc");
        std::fs::write(&latest, b"a").unwrap();
        same(Some(4250000));
        std::fs::remove_file(&latest).unwrap();
        same(Some(4190311));
    }

    #[test]
    fn game_build_reads_version_json_after_a_season_rebuild() {
        let game = std::env::temp_dir().join(format!("xvfx-season-{}", std::process::id()));
        let paks = game.join("MarvelGame").join("Marvel").join("Content").join("Paks");
        std::fs::create_dir_all(&paks).unwrap();
        std::fs::write(paks.join("pakchunk0-Windows.utoc"), b"x").unwrap();
        std::fs::write(game.join("MarvelGame").join("version.json"), br#"{"version": "1.1.4190311", "changelist": 4190311}"#).unwrap();
        assert_eq!(game_build(&paks).cl, Some(4190311));
        assert_eq!(last_or_read(0, Some(&paks.join("~mods"))), 4190311, "a first start knows the build before anything has read it");
        assert_eq!((last_or_read(7, Some(&paks.join("~mods"))), last_or_read(0, None)), (7, 0));
        std::fs::write(paks.join("Patch_-Windows_1.1.4200000_P.utoc"), b"x").unwrap();
        assert_eq!(game_build(&paks).cl, Some(4200000), "a later patch beats the season's version.json");
        std::fs::remove_dir_all(&game).unwrap();
    }

    /// SCAN_PAKS: a game whose mappings are out, newer than those the app folder inside SCAN_BOX has selected.
    #[tokio::test]
    #[ignore = "asks GitHub for the newest mappings"]
    async fn an_updated_game_gets_its_mappings_by_itself() {
        let var = |n: &str| PathBuf::from(std::env::var(n).unwrap_or_else(|_| panic!("{n} is not set")));
        assert!(crate::app_dir().starts_with(var("SCAN_BOX")));
        let game = game_cl(&var("SCAN_PAKS"));
        let selected = || crate::xtra_niagara::usmap_build(&crate::vfx_updater::commands::saved_usmap_path().unwrap());
        assert!(selected() < game, "the older mappings are the ones to start from");
        let said = crate::vfx_updater::commands::vfx_check_usmap_update(false).await.unwrap();
        assert_eq!((said.updated, selected()), (true, game), "{}", said.message);
        assert!(crate::xtra_niagara::saved_usmap_matches(&var("SCAN_PAKS")));
    }

    fn touch(p: &Path, text: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    #[test]
    fn a_damaged_update_finds_its_original_in_recently_deleted() {
        let root = std::env::temp_dir().join(format!("repakxtra-trashed-original-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (mods, trash) = (root.join("~mods"), root.join("trash"));
        let put = |id: &str, name: &str, from: &Path| {
            for x in ["utoc", "ucas"] {
                touch(&trash.join(id).join(format!("{name}.{x}")), "old");
                touch(&trash.join(id).join(format!("{name}.{x}.from")), &from.join(format!("{name}.{x}")).to_string_lossy());
            }
        };
        put("1-0", "Dance_BROKEN_9999999_P", &mods);
        put("2-0", "Dance_BROKEN_9999999_P", &root.join("elsewhere")); // another folder's mod of the same name
        put("3-0", "Other_BROKEN_9999999_P", &mods);
        assert_eq!(trashed_originals(&mods.join("Dance_9999999_P.utoc"), &trash), vec![trash.join("1-0").join("Dance_BROKEN_9999999_P.utoc")]);
        assert!(trashed_originals(&mods.join("Missing_9999999_P.utoc"), &trash).is_empty());
        put("4-0", "Solo_9999999_P", &mods);
        assert_eq!(trashed_originals(&mods.join("Solo_UPDATED_9999999_P.utoc"), &trash), vec![trash.join("4-0").join("Solo_9999999_P.utoc")], "the name an _UPDATED copy was made from");
        assert!(trashed_originals(&mods.join("Solo_9999999_P.utoc"), &trash).is_empty(), "never the mod itself");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_update_never_touches_a_loaded_mod() {
        use crate::xtra_lock::test::*;
        for keep_name in [true, false] {
            let f = Fake::new(&["A_9999999_P.pak", "A_9999999_P.utoc", "A_9999999_P.ucas", "A_BROKEN_9999999_P.utoc", "A_BROKEN_9999999_P.bak_repak", "Other_P.pak"]);
            let before = f.tree();
            let out = f.dir.path().join("stage");
            let stage = || { std::fs::create_dir_all(&out).unwrap(); for x in ["pak", "utoc", "ucas"] { std::fs::write(out.join(format!("out.{x}")), "new").unwrap(); } };
            let trash = f.dir.path().join("trash");
            let update = || { stage(); place(&f.p("A_9999999_P.utoc"), &out.join("out"), true, keep_name, false, false, &trash) };
            for state in ["", "mounted|../../../Marvel/Content/Paks/~mods/A_9999999_P.pak|end"] {
                f.state(state);
                f.run(|| assert!(crate::xtra_ops::tagged(&update().unwrap_err())));
                assert_eq!(f.tree(), before, "no temporary copy is left either");
            }
            // the key pressed at every point of it: the mod is as it was each time
            for checks in 1..3 {
                pressed_after(&f, checks, &["A_9999999_P"], || assert!(crate::xtra_ops::tagged(&update().unwrap_err()), "{checks}"));
                assert_eq!(f.tree(), before, "pressed after {checks} checks");
            }
            f.loaded(&["Other_P"]);
            f.run(|| assert!(update().is_ok(), "another mod loaded is no reason"));
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_file_in_use_is_a_refusal_wherever_the_update_meets_it() {
        use crate::xtra_lock::test::*;
        use std::os::windows::fs::OpenOptionsExt;
        for held in ["A_9999999_P.utoc", "A_9999999_P.ucas", "A_9999999_P.pak", "A_BROKEN_9999999_P.ucas"] {
            let f = Fake::new(&["A_9999999_P.pak", "A_9999999_P.utoc", "A_9999999_P.ucas", "A_BROKEN_9999999_P.bak_repak", "A_BROKEN_9999999_P.utoc", "A_BROKEN_9999999_P.ucas"]);
            let (before, out) = (f.tree(), f.dir.path().join("stage"));
            std::fs::create_dir_all(&out).unwrap();
            for x in ["pak", "utoc", "ucas"] {
                std::fs::write(out.join(format!("out.{x}")), "new").unwrap();
            }
            // read by everyone, moved by no one: what the game does with a mod it mounted, and many programs do
            let hold = std::fs::OpenOptions::new().read(true).share_mode(1).open(f.p(held)).unwrap();
            let e = place(&f.p("A_9999999_P.utoc"), &out.join("out"), true, true, false, false, &f.dir.path().join("trash")).unwrap_err();
            assert!(crate::xtra_ops::refusal(e.clone()).starts_with("[refused] ") && e.contains("The mod is as it was"), "{held}: {e}");
            let (m, now) = (vec![f.p("A_9999999_P.utoc").to_string_lossy().to_string()], Some(std::time::Duration::ZERO));
            // in the run, before the mod is rebuilt: no game, and the game open with Allow mod changes on
            assert!(ready(&m, &[], now).is_err_and(|e| crate::xtra_ops::tagged(&e)), "{held}, the kept original included");
            with(vec![Game { bypass: true, ..f.game.clone() }], || assert!(ready(&m, &[], now).is_err(), "{held}"));
            assert_eq!(ready(&m, &[], None), Ok(()), "before the run one held file never stops the others");
            f.state("mounted||end");
            f.run(|| assert!(ready(&m, &[], None).is_ok() && ready(&m, &[], now).is_err(), "{held}: in Galacta Mode, with nothing loaded, neither"));
            assert_eq!(ready(&[], &m, now).is_ok(), held.ends_with(".pak") || held.contains("BROKEN"), "{held}: Decrypt moves the container alone");
            // one of the app's own scans lets go in a moment
            let t = std::time::Instant::now();
            let lets_go = std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_millis(400)); drop(hold) });
            assert_eq!(ready(&m, &[], Some(std::time::Duration::from_secs(10))), Ok(()), "{held}");
            assert!(t.elapsed().as_millis() >= 300 && t.elapsed().as_secs() < 9, "{:?}", t.elapsed());
            lets_go.join().unwrap();
            assert_eq!(f.tree(), before, "{held}");
            let _all = std::fs::OpenOptions::new().read(true).share_mode(0).open(f.p(held)).unwrap();
            assert!(ready(&m, &[], now).is_err_and(|e| crate::xtra_ops::tagged(&e)), "{held} cannot be read at all, and no game runs");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_held_file_hides_nothing_of_the_other_mods_of_a_run() {
        use crate::xtra_lock::test::*;
        use std::os::windows::fs::OpenOptionsExt;
        let f = Fake::new(&["Held_P.pak", "Held_P.utoc", "Loaded_P.pak", "Loaded_P.utoc", "Free_P.pak", "Free_P.utoc"]);
        let m = |n: &str| f.p(n).to_string_lossy().to_string();
        f.loaded(&["Loaded_P"]);
        // unreadable first: once it was read, the lock remembers that it is no loader
        for share in [0, 1] {
            let _held = std::fs::OpenOptions::new().read(true).share_mode(share).open(f.p("Held_P.utoc")).unwrap();
            f.run(|| {
                for order in [["Held_P.utoc", "Loaded_P.utoc", "Free_P.utoc"], ["Loaded_P.utoc", "Free_P.utoc", "Held_P.utoc"]] {
                    let all: Vec<String> = order.iter().map(|n| m(n)).collect();
                    assert!(ready(&all, &[], None).unwrap_err().starts_with("[loaded]"), "{share}: the loaded one is still asked about");
                    assert!(ready(&[], &all, None).unwrap_err().starts_with("[loaded]"), "{share}");
                }
                assert_eq!(ready(&[m("Held_P.utoc"), m("Free_P.utoc")], &[], None), Ok(()), "{share}: the other one can go in");
                let (held, now) = (vec![m("Held_P.utoc")], Some(std::time::Duration::ZERO));
                assert_eq!((ready(&held, &[], None), ready(&[], &held, None)), (Ok(()), Ok(())), "{share}: alone, no reason to close the game");
                for e in [ready(&held, &[], now), ready(&[], &held, now)] {
                    let e = e.unwrap_err();
                    assert!(e.starts_with("[locked] Held") && e.contains("is open in the game or in another program"), "{e}: {share}: in the run it is said as what it is, never as a loader");
                }
            });
        }
        {
            let _stub = std::fs::OpenOptions::new().read(true).share_mode(0).open(f.p("Loaded_P.pak")).unwrap();
            f.run(|| assert!(ready(&[], &[m("Loaded_P.utoc")], None).unwrap_err().starts_with("[loaded]"), "Decrypt leaves the .pak alone: a held one hides nothing"));
        }
        f.state("mounted||end");
        {
            std::fs::write(f.p("Held_P.pak"), vec![0; 5000]).unwrap();
            let _pak = std::fs::OpenOptions::new().read(true).share_mode(0).open(f.p("Held_P.pak")).unwrap();
            f.run(|| assert_eq!(ready(&[], &[m("Held_P.utoc"), m("Free_P.utoc")], None), Ok(()), "a .pak the lock cannot read stops that mod alone"));
            let e = f.run(|| ready(&[], &[m("Held_P.utoc")], Some(std::time::Duration::ZERO))).unwrap_err();
            assert!(e.starts_with("[locked] Held") && e.contains("is open in the game or in another program"), "{e}: in the run it is said as what it is, before Decrypt asks");
            f.run(|| assert_eq!(ready(&[], &[m("Free_P.utoc")], Some(std::time::Duration::ZERO)), Ok(())));
        }
        std::fs::write(f.p("Held_P.pak.bak_repak"), "unreadable").unwrap();
        let off = std::fs::OpenOptions::new().read(true).share_mode(0).open(f.p("Held_P.pak.bak_repak")).unwrap();
        f.run(|| assert_eq!(ready(&[m("Held_P.utoc"), m("Free_P.utoc")], &[], None), Ok(()), "its off file is the held one"));
        drop(off);
        f.state(""); // nothing is known: everything is locked, and that is said, whatever is held
        for share in [1, 0] {
            let _held = std::fs::OpenOptions::new().read(true).share_mode(share).open(f.p("Held_P.utoc")).unwrap();
            for ms in [vec![m("Held_P.utoc"), m("Free_P.utoc")], vec![m("Held_P.utoc")]] {
                f.run(|| assert!(ready(&ms, &[], None).unwrap_err().starts_with("[game_running]") && ready(&[], &ms, None).unwrap_err().starts_with("[game_running]"), "{share} {ms:?}"));
            }
        }
    }

    #[test]
    fn a_run_asks_before_it_starts_and_decrypt_asks_past_the_setting() {
        use crate::xtra_lock::test::*;
        let f = Fake::new(&["A_P.pak", "B_P.pak"]);
        let (a, b) = (vec![f.p("A_P.utoc").to_string_lossy().to_string()], vec![f.p("B_P.utoc").to_string_lossy().to_string()]);
        assert_eq!(ready(&a, &b, None), Ok(()), "no game");
        f.state("");
        f.run(|| assert!(ready(&a, &[], None).unwrap_err().starts_with("[game_running]")));
        f.loaded(&["A_P"]);
        f.run(|| {
            assert!(ready(&a, &[], None).unwrap_err().starts_with("[loaded]"));
            assert_eq!(ready(&b, &[], None), Ok(()), "only the other one is loaded");
        });
        with(vec![Game { bypass: true, ..f.game.clone() }], || {
            assert_eq!(ready(&a, &[], None), Ok(()), "Allow mod changes");
            assert!(ready(&b, &a, None).unwrap_err().starts_with("[loaded]"), "Decrypt never followed it");
        });
        let _backup = crate::xtra_mutation::alone("a backup").unwrap();
        assert!(ready(&a, &[], None).is_err_and(|e| !crate::xtra_ops::tagged(&e)), "a backup: said, no dialog waits for it");
    }

    /// A reader for fixtures: a file's text is its listing ("!" cannot be read), through the Mod Updater's real door.
    fn door_of(t: &[PathBuf], d: &[PathBuf]) -> Result<crate::xtra_never_touch::Pass, String> {
        let read = |p: &Path| -> Result<crate::xtra_never_touch::Listing, String> {
            let t = std::fs::read_to_string(p).map_err(|e| e.to_string())?;
            if t == "!" { Err("unreadable".into()) } else { Ok(crate::xtra_never_touch::Listing { mount: String::new(), files: t.lines().map(String::from).collect() }) }
        };
        crate::xtra_never_touch::guarded_with(t, d, &read)
    }
    const FOV: &str = "../../../Marvel/Content/FOV/BP_FovSettingsHandler.uasset";

    /// A mods folder with `files` (name, listing) and a staged update, in a fresh temp root.
    fn folder(tag: &str, files: &[(&str, &str)]) -> (PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("xvfx-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mods = root.join("mods");
        for (f, listing) in files {
            touch(&mods.join(f), listing);
        }
        for x in ["utoc", "ucas", "pak"] {
            touch(&root.join(format!("stage/out.{x}")), "new");
        }
        (root, mods)
    }

    fn untouched(root: &Path, mods: &Path, files: &[(&str, &str)]) {
        for (f, listing) in files {
            assert_eq!(std::fs::read_to_string(mods.join(f)).ok().as_deref(), Some(*listing), "{f} left as it is");
        }
        assert!(!root.join("trash").exists() || std::fs::read_dir(root.join("trash")).unwrap().count() == 0, "nothing in Recently deleted");
        assert!(std::fs::read_dir(mods).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().ends_with("repakxtra-tmp")), "no temporary files left");
    }

    #[test]
    fn a_mod_that_arrives_while_the_update_is_copied_stays() {
        let source = [("A_9999999_P.pak", "ok"), ("A_9999999_P.utoc", "ok"), ("A_9999999_P.ucas", "ok")];
        let old = [("A_UPDATED_9999999_P.pak", "old"), ("A_UPDATED_9999999_P.utoc", "old"), ("A_UPDATED_9999999_P.ucas", "old")];
        // (what was there before, what another program writes during the copy)
        for (tag, before, arrived) in [
            ("added", &[][..], &[("A_UPDATED_9999999_P.pak", "another mod"), ("A_UPDATED_9999999_P.utoc", "another mod"), ("A_UPDATED_9999999_P.ucas", "another mod")][..]),
            ("changed", &old[..], &[("A_UPDATED_9999999_P.ucas", "another mod")][..]),
            ("joined", &old[..], &[("A_UPDATED_9999999_P.pak.bak_repak", "another mod")][..]),
        ] {
            let (root, mods) = folder(tag, &source.iter().chain(before).copied().collect::<Vec<_>>());
            let copied = std::cell::Cell::new(false);
            let guard = |_: &[PathBuf], _: &[PathBuf]| {
                if !copied.replace(true) { arrived.iter().for_each(|(f, s)| touch(&mods.join(f), s)); }
                Ok(crate::xtra_never_touch::pass_for_tests())
            };
            let r = place_with(&mods.join("A_9999999_P.utoc"), &root.join("stage/out"), true, false, false, false, &root.join("trash"), None, &guard, &|_, _| true);
            assert!(r.as_ref().is_err_and(|e| e.starts_with("[refused]")), "{tag}: {:?}", r.map(|_| ()));
            let left: Vec<_> = before.iter().filter(|(f, _)| !arrived.iter().any(|(a, _)| a == f)).chain(arrived).chain(&source).copied().collect();
            untouched(&root, &mods, &left);
        }
    }

    #[test]
    fn place_never_trashes_a_lone_off_copy_in_the_way_unread() {
        // the copy an update would replace may be a never-touch mod under a name of its own, read as such
        for lone in ["A_UPDATED_9999999_P.pak_disabled", "A_UPDATED_9999999_P.pak.bak_repak", "A_UPDATED_9999999_P.ucas"] {
            let files = [("A_9999999_P.pak", "ok"), ("A_9999999_P.utoc", "ok"), ("A_9999999_P.ucas", "ok"), (lone, FOV)];
            let (root, mods) = folder("lone", &files);
            let r = place_with(&mods.join("A_9999999_P.utoc"), &root.join("stage/out"), true, false, false, false, &root.join("trash"), None, &door_of, &|_, _| true);
            assert!(r.is_err(), "{lone}: refused before anything moved");
            untouched(&root, &mods, &files);
            let _ = std::fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn a_like_named_mod_is_never_replaced_or_used_as_the_original() {
        let own = |a: &Path, b: &Path| crate::xtra_family::related_in(Path::new("no-saved-families.json"), a, b, &|_| true);
        // (the mod updated, the unrelated one beside it, keep the name, partial)
        for (mine, other, keep, partial) in [
            ("Glow_ORIGINAL_9999999_P", "Glow_9999999_P", true, false),
            ("Glow_BROKEN_9999999_P", "Glow_9999999_P", true, false),
            ("Glow_9999999_P", "Glow_BROKEN_9999999_P", true, false),
            ("Glow_9999999_P", "Glow_UPDATED_9999999_P", false, false),
            ("Glow_9999999_P", "Glow_PARTIAL_9999999_P", true, true),
            ("Glow_ORIGINAL_9999999_P", "Glow_PARTIAL_9999999_P", true, false),
        ] {
            let names: Vec<(String, &str)> = [(mine, "mine"), (other, "other")].iter().flat_map(|(s, t)| ["pak", "utoc", "ucas"].map(|x| (format!("{s}.{x}"), *t))).collect();
            let files: Vec<(&str, &str)> = names.iter().map(|(f, t)| (f.as_str(), *t)).collect();
            let (root, mods) = folder("like-named", &files);
            let r = place_with(&mods.join(format!("{mine}.utoc")), &root.join("stage/out"), true, keep, true, partial, &root.join("trash"), None, &|_, _| Ok(crate::xtra_never_touch::pass_for_tests()), &own);
            assert!(r.as_ref().is_err_and(|e| e.starts_with("[refused]") && e.contains(other)), "{mine} beside {other}: {:?}", r.err());
            untouched(&root, &mods, &files);
            assert_eq!(source_among(&mods.join(format!("{other}.utoc")), &own), mods.join(format!("{other}.utoc")), "{other} is updated from itself");
            let _ = std::fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn a_close_waits_for_the_files_being_moved_and_never_for_a_stuck_run() {
        use std::time::{Duration, Instant};
        let ms = Duration::from_millis;
        let (run, freed) = (Mutex::new(Some(())), std::sync::Condvar::new());
        let start = Instant::now();
        std::thread::scope(|s| {
            s.spawn(|| { std::thread::sleep(ms(600)); *run.lock().unwrap() = None; freed.notify_all(); });
            run_ended(&run, &freed, &|| false, &|| start.elapsed() < ms(500), &|| Some(()), ms(200));
        });
        assert!(run.lock().unwrap().is_none() && start.elapsed() >= ms(600), "files were moving past the wait: it goes on until the run ends");
        let start = Instant::now();
        run_ended(&Mutex::new(Some(())), &freed, &|| false, &|| false, &|| Some(()), ms(200));
        assert!(start.elapsed() >= ms(200) && start.elapsed() < ms(2000), "a run that never ends does not keep the app open");
    }

    #[test]
    fn a_close_waits_for_a_placement_and_for_what_the_page_still_saves() {
        use std::time::{Duration, Instant};
        let ms = Duration::from_millis;
        let alone = || crate::xtra_mutation::alone("closing the app").ok();
        let placement = std::cell::RefCell::new(Some(crate::xtra_mutation::edit().unwrap()));
        assert!(moving(), "a placement shares its lock, and still counts");
        let (none, freed, start) = (Mutex::new(None::<()>), std::sync::Condvar::new(), Instant::now());
        // the placement ends at 400 ms, the page's bookkeeping at 600
        let on_its_way = || {
            if start.elapsed() >= ms(400) { placement.borrow_mut().take(); }
            start.elapsed() < ms(600)
        };
        let quiet = run_ended(&none, &freed, &on_its_way, &moving, &alone, ms(300));
        assert!(start.elapsed() >= ms(600), "closed after {:?}", start.elapsed());
        assert!(quiet.is_some() && crate::xtra_mutation::edit().is_err(), "nothing new starts while the app closes");
    }

    #[test]
    fn a_reload_or_a_close_during_a_run_leaves_nothing_behind() {
        let page = include_str!("xtra_vfx.rs").split("pub fn xtra_vfx_page_loaded").nth(1).unwrap().split("\n}").next().unwrap();
        let (stopped, released) = (page.find("xtra_vfx_engine::stop()"), page.find("xtra_vfx_release("));
        assert!(stopped.is_some() && stopped < released, "the list read ahead goes before the lock does");
        let close = include_str!("main_tauri.rs").split("WindowEvent::CloseRequested").nth(1).unwrap().split(".build(context)").next().unwrap();
        assert!(close.contains("xtra_vfx::close_waits(window)"), "a close waits for the mod going in");
    }

    #[test]
    fn place_never_trashes_an_original_that_was_off_already_unread() {
        // already off, Keep name off, Send the original to Recently deleted on: no rename, still the door
        let files = [("A_9999999_P.bak_repak", FOV), ("A_9999999_P.utoc", FOV), ("A_9999999_P.ucas", "")];
        let (root, mods) = folder("off", &files);
        let r = place_with(&mods.join("A_9999999_P.utoc"), &root.join("stage/out"), true, false, true, false, &root.join("trash"), None, &door_of, &|_, _| true);
        assert_eq!(r.err(), Some(crate::xtra_never_touch::refusal()));
        untouched(&root, &mods, &files);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn placement_checks_the_original_again_only_after_moving_other_files() {
        for prior in [false, true] {
            let files = [("A_9999999_P.pak", "old"), ("A_9999999_P.utoc", "old"), ("A_9999999_P.ucas", "old")];
            let (root, mods) = folder("placement-reads", &files);
            let source = mods.join("A_9999999_P.utoc");
            let earlier = mods.join("A_BROKEN_9999999_P.utoc");
            if prior {
                for ext in ["utoc", "ucas", "bak_repak"] { touch(&earlier.with_extension(ext), "earlier"); }
            }
            let checks = std::cell::RefCell::new(Vec::new());
            let guard = |read: &[PathBuf], taken: &[PathBuf]| {
                assert!(read.contains(&source));
                checks.borrow_mut().push((earlier.exists(), !taken.is_empty()));
                door_of(read, taken)
            };
            let (placed, ..) = place_with(&source, &root.join("stage/out"), true, true, false, false, &root.join("trash"), None, &guard, &|_, _| true).unwrap();
            assert_eq!(checks.into_inner(), if prior { vec![(true, false), (false, true)] } else { vec![(false, true)] });
            assert_eq!(placed.replaced, prior);
            assert_eq!(std::fs::read(&source).unwrap(), b"new");
            assert_eq!(std::fs::read(&earlier).unwrap(), b"old");
            let _ = std::fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn placement_rejects_a_replacement_during_the_first_copy() {
        let files = [("A_9999999_P.pak", "old"), ("A_9999999_P.utoc", "old"), ("A_9999999_P.ucas", "old")];
        let (root, mods) = folder("during-copy", &files);
        let source = mods.join("A_9999999_P.utoc");
        let input = crate::xtra_vfx_names::snapshot_at(&source).unwrap();
        let pak = mods.join(format!("A_9999999_P.pak{TMP}"));
        let payload = mods.join(format!("A_9999999_P.ucas{TMP}"));
        crate::xtra_bundle::RACE.with(|r| *r.borrow_mut() = Some(Box::new(move |to| {
            if to == pak {
                assert_eq!(std::fs::read(&payload).unwrap(), b"new");
                std::fs::write(&payload, b"replacement").unwrap();
            }
        })));
        let result = place_with(&source, &root.join("stage/out"), true, true, false, false, &root.join("trash"), Some((&input, &source, &input, &crate::xtra_vfx_names::snapshot_at(&root.join("stage/out.utoc")).unwrap())), &door_of, &|_, _| true);
        crate::xtra_bundle::RACE.with(|r| *r.borrow_mut() = None);
        assert!(result.is_err(), "the new PAK cannot give an unchecked payload credit");
        untouched(&root, &mods, &files);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn placement_leaves_a_replaced_original_out_of_trash() {
        let files = [("A_9999999_P.pak", "old"), ("A_9999999_P.utoc", "old"), ("A_9999999_P.ucas", "old")];
        let (root, mods) = folder("before-trash", &files);
        let source = mods.join("A_9999999_P.utoc");
        let input = crate::xtra_vfx_names::snapshot_at(&source).unwrap();
        let off = mods.join("A_BROKEN_9999999_P.bak_repak");
        let guard = |first: &[PathBuf], taken: &[PathBuf]| {
            let pass = door_of(first, taken)?;
            if taken.is_empty() && first.contains(&off) { std::fs::write(&off, b"replacement").unwrap(); }
            Ok(pass)
        };
        let (placed, ..) = place_with(&source, &root.join("stage/out"), true, true, true, false, &root.join("trash"), Some((&input, &source, &input, &crate::xtra_vfx_names::snapshot_at(&root.join("stage/out.utoc")).unwrap())), &guard, &|_, _| true).unwrap();
        assert!(!placed.trashed && placed.warning.is_some());
        assert!(!placed.warning.unwrap().contains("[refused]"));
        assert_eq!(std::fs::read(off).unwrap(), b"replacement");
        assert_eq!(std::fs::read(source).unwrap(), b"new");
        let _ = std::fs::remove_dir_all(&root);
    }

    // On a two-volume run, the built files must be copied, not renamed.
    #[cfg(windows)]
    fn queued_stage(root: &Path) -> (Option<tempfile::TempDir>, PathBuf) {
        let local = root.join("stage/out");
        let Some(other) = std::env::var_os("REPAKXTRA_TEST_STAGE") else { return (None, local) };
        let temp = tempfile::tempdir_in(other).unwrap();
        let stage = temp.path().join("out");
        assert_ne!(stage.components().next(), local.components().next());
        for ext in ["utoc", "ucas", "pak"] {
            std::fs::copy(local.with_extension(ext), stage.with_extension(ext)).unwrap();
        }
        (Some(temp), stage)
    }

    #[cfg(windows)]
    #[test]
    fn placement_publishes_only_the_held_native_files() {
        use std::os::windows::fs::OpenOptionsExt;
        let files = [("A_9999999_P.pak", "old"), ("A_9999999_P.utoc", "old"), ("A_9999999_P.ucas", "old")];
        for (changed, reader) in [(true, false), (false, false), (false, true)] {
            let (root, mods) = folder("checked-placement", &files);
            let source = mods.join("A_9999999_P.utoc");
            let input = crate::xtra_vfx_names::snapshot_at(&source).unwrap();
            let (other, stage) = queued_stage(&root);
            let staged = stage.with_extension("utoc");
            let packed = crate::xtra_vfx_names::queued_for_test(&staged);
            let held = reader.then(|| std::fs::File::options().read(true)
                .share_mode(windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ).open(&staged).unwrap());
            if changed {
                let time = staged.metadata().unwrap().modified().unwrap();
                std::fs::write(&staged, b"bad").unwrap();
                std::fs::File::options().write(true).open(&staged).unwrap().set_modified(time).unwrap();
            }
            let tried = std::cell::Cell::new(false);
            let guard = |first: &[PathBuf], taken: &[PathBuf]| {
                let pass = door_of(first, taken)?;
                if !taken.is_empty() {
                    let temp = mods.join(format!("A_9999999_P.utoc{TMP}"));
                    assert_eq!(std::fs::read(&temp).unwrap(), b"new");
                    assert!(std::fs::write(&temp, b"bad").is_err());
                    assert!(std::fs::rename(&temp, root.join("replaced")).is_err());
                    tried.set(true);
                }
                Ok(pass)
            };
            let result = place_with(&source, &stage, true, true, false, false, &root.join("trash"),
                Some((&input, &source, &input, &packed)), &guard, &|_, _| true);
            drop(held);
            if !changed && (reader || other.is_some()) {
                for ext in ["utoc", "ucas", "pak"] { assert!(stage.with_extension(ext).is_file()); }
            }
            assert_eq!(tried.get(), !changed);
            if changed {
                assert!(result.is_err());
                untouched(&root, &mods, &files);
            } else {
                result.unwrap();
                for (file, _) in files { assert_eq!(std::fs::read(mods.join(file)).unwrap(), b"new"); }
            }
            let _ = std::fs::remove_dir_all(&root);
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_copied_native_payload_is_held_from_creation_and_removed_by_handle() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("source.ucas");
        let temp = root.path().join(format!("update.ucas{TMP}"));
        let other = root.path().join("other.ucas");
        touch(&source, "new");
        let mut file = std::fs::File::open(&source).unwrap();
        let time = file.metadata().unwrap().modified().unwrap();
        own_copy(&mut file, &temp, 3, time).unwrap();
        assert!(std::fs::rename(&temp, &other).is_err());
        assert!(std::fs::write(&temp, b"bad").is_err());
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut file, &mut bytes).unwrap();
        assert_eq!(bytes, b"new");
        own_out(&temp, Some(&file));
        drop(file);
        assert!(!temp.exists());
        assert_eq!(std::fs::read(&source).unwrap(), b"new");
        touch(&temp, "already here");
        let mut original = std::fs::File::open(&source).unwrap();
        assert!(own_copy(&mut original, &temp, 3, time).is_err());
        assert_eq!(std::fs::read(&temp).unwrap(), b"already here");
    }

    #[cfg(windows)]
    #[test]
    fn a_late_second_name_rolls_back_a_held_native_update() {
        let files = [("A_9999999_P.pak", "old"), ("A_9999999_P.utoc", "old"), ("A_9999999_P.ucas", "old")];
        let (root, mods) = folder("held-rollback", &files);
        let source = mods.join("A_9999999_P.utoc");
        let input = crate::xtra_vfx_names::snapshot_at(&source).unwrap();
        let (_other, stage) = queued_stage(&root);
        let packed = crate::xtra_vfx_names::queued_for_test(&stage.with_extension("utoc"));
        let late = mods.join("A_UPDATED_9999999_P.ucas");
        let arrives = late.clone();
        let first = mods.join("A_UPDATED_9999999_P.utoc");
        let mutating = mods.join(format!("A_UPDATED_9999999_P.ucas{TMP}"));
        let pending = mods.join(format!("A_UPDATED_9999999_P.utoc{TMP}"));
        let attempts = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let observed = attempts.clone();
        crate::xtra_bundle::RACE.with(|r| *r.borrow_mut() = Some(Box::new(move |to| {
            if to == first { touch(&arrives, "arrived later"); }
            let protected = if to == mutating { &pending } else if to == pending && first.exists() { &first } else { return };
            assert!(std::fs::rename(protected, protected.with_extension("taken")).is_err());
            assert!(std::fs::write(protected, b"replacement").is_err());
            observed.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        })));
        let result = place_with(&source, &stage, true, false, false, false, &root.join("trash"),
            Some((&input, &source, &input, &packed)), &door_of, &|_, _| true);
        crate::xtra_bundle::RACE.with(|r| *r.borrow_mut() = None);
        assert_eq!(attempts.load(std::sync::atomic::Ordering::Relaxed), 2, "protected before verification and during rollback");
        assert!(result.err().unwrap().contains("The mod is as it was"));
        assert_eq!(std::fs::read(&late).unwrap(), b"arrived later");
        assert!(!mods.join("A_UPDATED_9999999_P.utoc").exists());
        untouched(&root, &mods, &files);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn placement_refuses_changed_temporary_files_before_renaming() {
        let files = [("A_9999999_P.pak", "old"), ("A_9999999_P.utoc", "old"), ("A_9999999_P.ucas", "old")];
        let (root, mods) = folder("changed-temporary", &files);
        let source = mods.join("A_9999999_P.utoc");
        let input = crate::xtra_vfx_names::snapshot_at(&source).unwrap();
        let guard = |first: &[PathBuf], taken: &[PathBuf]| {
            let pass = door_of(first, taken)?;
            if !taken.is_empty() {
                std::fs::write(mods.join(format!("A_9999999_P.pak{TMP}")), b"replacement").unwrap();
            }
            Ok(pass)
        };
        let result = place_with(&source, &root.join("stage/out"), true, true, false, false, &root.join("trash"), Some((&input, &source, &input, &crate::xtra_vfx_names::snapshot_at(&root.join("stage/out.utoc")).unwrap())), &guard, &|_, _| true);
        assert!(result.is_err());
        untouched(&root, &mods, &files);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn placement_rechecks_the_selected_partial_before_retiring_it() {
        let files = [
            ("A_ORIGINAL_9999999_P.bak_repak", "old"), ("A_ORIGINAL_9999999_P.utoc", "old"), ("A_ORIGINAL_9999999_P.ucas", "old"),
            ("A_PARTIAL_9999999_P.pak", "partial"), ("A_PARTIAL_9999999_P.utoc", "partial"), ("A_PARTIAL_9999999_P.ucas", "partial"),
        ];
        let (root, mods) = folder("changed-partial", &files);
        let source = mods.join("A_ORIGINAL_9999999_P.utoc");
        let selected = mods.join("A_PARTIAL_9999999_P.utoc");
        let before = crate::xtra_vfx_names::xtra_vfx_snapshot(source.display().to_string()).unwrap();
        let selected_before = crate::xtra_vfx_names::xtra_vfx_snapshot(selected.display().to_string()).unwrap();
        let pak = selected.with_extension("pak");
        let guard = |first: &[PathBuf], taken: &[PathBuf]| {
            let pass = door_of(first, taken)?;
            if taken.is_empty() { std::fs::write(&pak, b"replacement").unwrap(); }
            Ok(pass)
        };
        let result = place_with(&source, &root.join("stage/out"), true, true, false, false, &root.join("trash"), Some((&before, &selected, &selected_before, &crate::xtra_vfx_names::snapshot_at(&root.join("stage/out.utoc")).unwrap())), &guard, &|_, _| true);
        assert!(result.is_err(), "the selected partial changed since {selected_before}");
        assert_eq!(std::fs::read(&pak).unwrap(), b"replacement");
        assert_eq!(std::fs::read(source).unwrap(), b"old");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn placement_rechecks_the_source_after_the_guard() {
        let files = [("A_9999999_P.pak", "ok"), ("A_9999999_P.utoc", "ok"), ("A_9999999_P.ucas", "ok")];
        let (root, mods) = folder("changed-input", &files);
        let source = mods.join("A_9999999_P.utoc");
        let pak = source.with_extension("pak");
        let before = crate::xtra_vfx_names::xtra_vfx_snapshot(source.display().to_string()).unwrap();
        let guard = |first: &[PathBuf], taken: &[PathBuf]| {
            let pass = door_of(first, taken)?;
            if !taken.is_empty() { std::fs::write(&pak, b"replacement").unwrap(); }
            Ok(pass)
        };
        let result = place_with(&source, &root.join("stage/out"), true, true, false, false, &root.join("trash"), Some((&before, &source, &before, &crate::xtra_vfx_names::snapshot_at(&root.join("stage/out.utoc")).unwrap())), &guard, &|_, _| true);
        assert!(result.is_err(), "a replacement after the frontend check must block placement: {before}");
        assert_eq!(std::fs::read(pak).unwrap(), b"replacement");
        assert_eq!(std::fs::read(source).unwrap(), b"ok");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn place_still_works_through_the_door() {
        let files = [("A_9999999_P.pak", "ok"), ("A_9999999_P.utoc", "ok"), ("A_9999999_P.ucas", "ok")];
        let (root, mods) = folder("door-ok", &files);
        let (placed, ..) = place_with(&mods.join("A_9999999_P.utoc"), &root.join("stage/out"), true, false, true, false, &root.join("trash"), None, &door_of, &|_, _| true).unwrap();
        assert!(placed.trashed && mods.join("A_UPDATED_9999999_P.pak").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn place_never_trashes_part_of_another_mod_under_a_dotted_name() {
        // with Keep name off, an older tool's dotted off copy holding an FOV slider is never moved
        let files = [
            ("A_9999999_P.pak", "ok"), ("A_9999999_P.utoc", "ok"), ("A_9999999_P.ucas", "ok"),
            ("A_UPDATED_9999999_P.pak.bak_repak", "stub"), ("A_UPDATED_9999999_P.pak.utoc", FOV), ("A_UPDATED_9999999_P.pak.ucas", "x"),
        ];
        let (root, mods) = folder("dotted", &files);
        let r = place_with(&mods.join("A_9999999_P.utoc"), &root.join("stage/out"), true, false, true, false, &root.join("trash"), None, &door_of, &|_, _| true);
        assert!(r.is_err(), "refused: {r:?}");
        untouched(&root, &mods, &files);
        assert_eq!(switch_door(&mods.join("A_UPDATED_9999999_P.pak.bak_repak"), None, &door_of).err(), Some(crate::xtra_never_touch::refusal()));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_unsupported_update_replaces_the_marked_one_on_like_it() {
        // the marked update goes and the new one takes the plain name, on like the one it replaces
        let files = [
            ("A_UNSUPPORTED_9999999_P.bak_repak", "ok"), ("A_UNSUPPORTED_9999999_P.utoc", "ok"), ("A_UNSUPPORTED_9999999_P.ucas", "ok"),
            ("A_UNSUPPORTED_UPDATED_9999999_P.pak", "ok"), ("A_UNSUPPORTED_UPDATED_9999999_P.utoc", "ok"), ("A_UNSUPPORTED_UPDATED_9999999_P.ucas", "ok"),
        ];
        let (root, mods) = folder("unsup-on", &files);
        let (placed, ..) = place_with(&mods.join("A_UNSUPPORTED_9999999_P.utoc"), &root.join("stage/out"), true, false, false, false, &root.join("trash"), None, &door_of, &|_, _| true).unwrap();
        assert_eq!(Path::new(&placed.fixed).file_name().unwrap().to_string_lossy(), "A_UPDATED_9999999_P.pak", "on, without the mark");
        assert!(placed.replaced && !mods.join("A_UNSUPPORTED_UPDATED_9999999_P.pak").exists(), "the marked update went");
        // shortcut: a plain-named update is never retired since nothing saved says whose it is, and an update of it goes in beside it under the marked name
        // Upgrade when the origin is saved
        for x in ["utoc", "ucas", "pak"] {
            touch(&root.join(format!("stage/out.{x}")), "newer");
        }
        let (again, ..) = place_with(&mods.join("A_UNSUPPORTED_9999999_P.utoc"), &root.join("stage/out"), true, false, false, false, &root.join("trash"), None, &door_of, &|_, _| true).unwrap();
        assert_eq!(crate::xtra_bundle::stem_of(Path::new(&again.fixed)), "A_UNSUPPORTED_UPDATED_9999999_P", "beside it, marked (off, as its original is)");
        assert_eq!(std::fs::read_to_string(mods.join("A_UPDATED_9999999_P.ucas")).unwrap(), "new", "the first update is left as it is");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_whole_plain_update_with_no_original_beside_it_is_never_retired() {
        // the plain original deleted, its whole update A_UPDATED left: updating the marked A_UNSUPPORTED never takes it
        let files = [
            ("A_UNSUPPORTED_9999999_P.pak", "ok"), ("A_UNSUPPORTED_9999999_P.utoc", "ok"), ("A_UNSUPPORTED_9999999_P.ucas", "ok"),
            ("A_UPDATED_9999999_P.pak", "its update"), ("A_UPDATED_9999999_P.utoc", "its update"), ("A_UPDATED_9999999_P.ucas", "its update"),
        ];
        let (root, mods) = folder("unsup-orphan", &files);
        let (placed, ..) = place_with(&mods.join("A_UNSUPPORTED_9999999_P.utoc"), &root.join("stage/out"), true, false, false, false, &root.join("trash"), None, &door_of, &|_, _| true).unwrap();
        assert!(placed.fixed.to_lowercase().contains("unsupported"), "{}", placed.fixed);
        for (f, text) in &files[3..] {
            assert_eq!(std::fs::read_to_string(mods.join(f)).unwrap(), *text, "{f} left as it is");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_marked_update_keeps_its_mark_twice_while_a_plain_original_is_there() {
        // both runs name the update A_UNSUPPORTED_UPDATED (not a name A's own updates take), so the second replaces the first and the plain A is never touched
        let files = [
            ("A_UNSUPPORTED_9999999_P.pak", "ok"), ("A_UNSUPPORTED_9999999_P.utoc", "ok"), ("A_UNSUPPORTED_9999999_P.ucas", "ok"),
            ("A_9999999_P.pak", "plain"), ("A_9999999_P.utoc", "plain"), ("A_9999999_P.ucas", "plain"),
        ];
        let (root, mods) = folder("unsup-twice", &files);
        for run in ["new", "newer"] {
            for x in ["utoc", "ucas", "pak"] {
                touch(&root.join(format!("stage/out.{x}")), run);
            }
            let (placed, ..) = place_with(&mods.join("A_UNSUPPORTED_9999999_P.utoc"), &root.join("stage/out"), true, false, false, false, &root.join("trash"), None, &door_of, &|_, _| true).unwrap();
            assert_eq!(Path::new(&placed.fixed).file_name().unwrap().to_string_lossy(), "A_UNSUPPORTED_UPDATED_9999999_P.pak", "{run}");
            assert_eq!(std::fs::read_to_string(mods.join("A_UNSUPPORTED_UPDATED_9999999_P.ucas")).unwrap(), run);
        }
        assert!(!mods.join("A_UPDATED_9999999_P.pak").exists() && !mods.join("A_UPDATED_9999999_P.bak_repak").exists());
        for (f, text) in &files[3..] {
            assert_eq!(std::fs::read_to_string(mods.join(f)).unwrap(), *text, "{f} left as it is");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_unsupported_update_never_takes_the_plain_originals_update() {
        // the marked mod's update leaves the plain mod's own update as it is, and keeps the mark on the new one
        let files = [
            ("A_UNSUPPORTED_9999999_P.pak", "ok"), ("A_UNSUPPORTED_9999999_P.utoc", "ok"), ("A_UNSUPPORTED_9999999_P.ucas", "ok"),
            ("A_9999999_P.pak", "plain"), ("A_9999999_P.utoc", "plain"), ("A_9999999_P.ucas", "plain"),
            ("A_UPDATED_9999999_P.bak_repak", "its update"), ("A_UPDATED_9999999_P.utoc", "its update"), ("A_UPDATED_9999999_P.ucas", "its update"),
        ];
        let (root, mods) = folder("unsup-plain", &files);
        let (placed, ..) = place_with(&mods.join("A_UNSUPPORTED_9999999_P.utoc"), &root.join("stage/out"), true, false, false, false, &root.join("trash"), None, &door_of, &|_, _| true).unwrap();
        assert!(placed.fixed.to_lowercase().contains("unsupported"), "{}", placed.fixed);
        for (f, text) in &files[3..] {
            assert_eq!(std::fs::read_to_string(mods.join(f)).unwrap(), *text, "{f} left as it is");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_unsupported_update_leaves_another_mods_plain_update_as_it_is() {
        // a lone B_UPDATED_9999999_P.pak, no whole update this updater could have made: the mark stays, that file stays
        let files = [("B_UNSUPPORTED_9999999_P.pak", "ok"), ("B_UNSUPPORTED_9999999_P.utoc", "ok"), ("B_UNSUPPORTED_9999999_P.ucas", "ok"), ("B_UPDATED_9999999_P.pak", "ok")];
        let (root, mods) = folder("unsup-lone", &files);
        let (placed, ..) = place_with(&mods.join("B_UNSUPPORTED_9999999_P.utoc"), &root.join("stage/out"), true, false, false, false, &root.join("trash"), None, &door_of, &|_, _| true).unwrap();
        assert!(placed.fixed.to_lowercase().contains("unsupported"), "{}", placed.fixed);
        assert_eq!(std::fs::read_to_string(mods.join("B_UPDATED_9999999_P.pak")).unwrap(), "ok", "the other mod is left as it is");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn place_refuses_when_a_main_could_be_either_mods() {
        // two mains that could be either mod, beside an FOV slider's off copy: refused with Try again, nothing touched
        let files = [
            ("A_9999999_P.pak", "ok"), ("A_9999999_P.utoc", "ok"), ("A_9999999_P.ucas", "ok"),
            ("A_9999999_P.pak.utoc", "ok"), ("A_9999999_P.pak.ucas", "ok"), ("A_9999999_P.pak.bak_repak", FOV),
        ];
        for source in ["A_9999999_P.utoc", "A_9999999_P.pak.utoc"] {
            let (root, mods) = folder("either", &files);
            let r = place_with(&mods.join(source), &root.join("stage/out"), true, false, true, false, &root.join("trash"), None, &door_of, &|_, _| true);
            assert_eq!(r.err(), Some(crate::xtra_ops::refused(crate::xtra_never_touch::UNSURE)), "{source}");
            untouched(&root, &mods, &files);
            let _ = std::fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn place_never_removes_a_temporary_name_another_program_holds() {
        // a file another program put under the temporary name stays, since only what this run made is cleaned up
        let files = [("A_9999999_P.pak", "ok"), ("A_9999999_P.utoc", "ok"), ("A_9999999_P.ucas", "ok")];
        let (root, mods) = folder("tmp-race", &files);
        let theirs = mods.join("A_UPDATED_9999999_P.ucas.repakxtra-tmp");
        let _race = crate::xtra_bundle::tests::Race::on(vec![(theirs.clone(), "theirs")]);
        assert!(place_with(&mods.join("A_9999999_P.utoc"), &root.join("stage/out"), true, false, false, false, &root.join("trash"), None, &door_of, &|_, _| true).is_err());
        assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "theirs", "never removed");
        assert!(!mods.join("A_UPDATED_9999999_P.utoc.repakxtra-tmp").exists(), "this run's own one is gone");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_switch_rechecks_the_file_after_the_guard() {
        let dir = tempfile::tempdir().unwrap();
        let main = dir.path().join("A.bak_repak");
        for ext in ["utoc", "ucas", "bak_repak"] { touch(&main.with_extension(ext), "old"); }
        let expected = crate::xtra_vfx_names::snapshot_at(&main).unwrap();
        let changed = |t: &[PathBuf], d: &[PathBuf]| {
            let pass = door_of(t, d)?;
            touch(&main, "replacement");
            Ok(pass)
        };
        assert!(switch_door(&main, Some(&expected), &changed).is_err(), "replacement after {expected} must stay disabled");
        let token = crate::xtra_vfx_names::snapshot_at(&main).unwrap();
        let files = crate::xtra_vfx_names::confirm_snapshot(&main, &token).unwrap();
        let pass = switch_door(&main, Some(&token), &door_of).unwrap();
        let on = crate::xtra_bundle::flipped(&main);
        pass.rename(&main, &on).unwrap();
        assert_eq!(after_switch(files, on.clone()), crate::xtra_vfx_names::snapshot_at(&on).unwrap());
    }

    #[test]
    fn a_switch_never_lands_on_a_taken_name() {
        // Allow mod overwrite or not: turning an ordinary on copy off never replaces the off copy beside it
        let d = tempfile::tempdir().unwrap();
        let on = d.path().join("A_9999999_P.pak");
        touch(&on, "ok");
        touch(&d.path().join("A_9999999_P.bak_repak"), FOV);
        assert_eq!(switch_door(&on, None, &door_of).err(), Some(crate::xtra_ops::refused(crate::xtra_never_touch::OCCUPIED)));
        std::fs::remove_file(d.path().join("A_9999999_P.bak_repak")).unwrap();
        assert!(switch_door(&on, None, &door_of).is_ok());
        // a May crash mod whose files cannot be read stays on, with Try again
        std::fs::write(&on, "!").unwrap();
        assert_eq!(switch_door(&on, None, &door_of).err(), Some(crate::xtra_ops::refused(crate::xtra_never_touch::UNSURE)));
    }

    #[test]
    fn a_name_taken_after_the_door_asked_is_never_replaced() {
        // the door found the off name free, then another file took it: the rename fails, and both files stay as they are
        let d = tempfile::tempdir().unwrap();
        let on = d.path().join("A_9999999_P.pak");
        touch(&on, "ok");
        let pass = switch_door(&on, None, &door_of).unwrap();
        let off = crate::xtra_bundle::flipped(&on);
        touch(&off, "came later");
        assert!(pass.rename(&on, &off).is_err(), "never a replacing rename");
        assert_eq!((std::fs::read_to_string(&on).unwrap(), std::fs::read_to_string(&off).unwrap()), ("ok".to_string(), "came later".to_string()));
        // a free name moves as before, and a name that only changes case is the same file
        let free = d.path().join("B_9999999_P.bak_repak");
        assert!(pass.rename(&on, &free).is_ok() && free.is_file() && !on.exists());
    }

    #[test]
    fn an_update_of_an_unsupported_mod_loses_the_mark_behind_the_door() {
        // the name is chosen where the update is placed, as the window's rename_mod does it
        let files = [("A_UNSUPPORTED_9999999_P.pak", "ok"), ("A_UNSUPPORTED_9999999_P.utoc", "ok"), ("A_UNSUPPORTED_9999999_P.ucas", "ok")];
        let (root, mods) = folder("unsup", &files);
        let (placed, _, to) = place_with(&mods.join("A_UNSUPPORTED_9999999_P.utoc"), &root.join("stage/out"), true, false, false, false, &root.join("trash"), None, &door_of, &|_, _| true).unwrap();
        assert!(!placed.fixed.to_lowercase().contains("unsupported") && Path::new(&placed.fixed).is_file(), "{}", placed.fixed);
        assert!(!to[0].to_lowercase().contains("unsupported"), "tags carry over to the name it took");
        let _ = std::fs::remove_dir_all(&root);
        // a name holding another mod's file keeps the mark and leaves the other mod as it is
        let files = [("B_UNSUPPORTED_9999999_P.pak", "ok"), ("B_UNSUPPORTED_9999999_P.utoc", "ok"), ("B_UNSUPPORTED_9999999_P.ucas", "ok"), ("B_UPDATED_9999999_P.pak.bak_repak", "ok"), ("B_UPDATED_9999999_P.pak.utoc", "ok")];
        let (root, mods) = folder("unsup-taken", &files);
        let (placed, ..) = place_with(&mods.join("B_UNSUPPORTED_9999999_P.utoc"), &root.join("stage/out"), true, false, false, false, &root.join("trash"), None, &door_of, &|_, _| true).unwrap();
        assert!(placed.fixed.to_lowercase().contains("unsupported"), "{}", placed.fixed);
        assert_eq!(std::fs::read_to_string(mods.join("B_UPDATED_9999999_P.pak.bak_repak")).unwrap(), "ok", "the other mod is left as it is");
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(without_unsupported("X_Unsupported_9999999_P").as_deref(), Some("X_9999999_P"));
        assert_eq!(without_unsupported("X_UnsupportedSkin_9999999_P"), None);
    }

    /// a test: the updater's files change only through the guarded door, so every command that changes files must reach it
    #[test]
    fn every_change_the_mod_updater_makes_goes_through_its_door() {
        const RAW: [&str; 13] = ["fs::rename(", "fs::remove_file(", "fs::copy(", "fs::write(", "fs::hard_link(", "xtra_trash::discard(", "xtra_trash::put_back(", "xtra_bundle::replace_all", "xtra_bundle::move_all(", "toggle_one(", "toggle_mod(", "remove_dir_all(", "move_new("];
        // work folders, the run's staging, and its temporary names in the mods folder
        const OWN: [&str; 15] = ["sweep_work_dirs", "retire_in", "run_work_dir", "sweep_in", "drop_work", "sweep_caches", "make_dirs", "warm", "run_done", "pak_half", "own_in", "own_out", "own_back", "decrypt_to", "xtra_encrypt_staged"];
        let code = |src: &'static str| src.split("#[cfg(test)]\nmod tests").next().unwrap().split("#[cfg(test)]\r\nmod tests").next().unwrap();
        let fn_name = |l: &str| -> Option<String> {
            let t = l.trim_start();
            let t = t.strip_prefix("pub(crate) ").or_else(|| t.strip_prefix("pub ")).unwrap_or(t);
            let t = t.strip_prefix("async ").unwrap_or(t);
            t.strip_prefix("fn ").map(|r| r.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect())
        };
        let (vfx, enc) = (code(include_str!("xtra_vfx.rs")), code(include_str!("xtra_encrypt.rs")));
        for (file, src) in [("xtra_vfx.rs", vfx), ("xtra_encrypt.rs", enc)] {
            let mut f = String::new();
            for l in src.lines() {
                if l.trim_start().starts_with("//") {
                    continue;
                }
                let c = l.split(" //").next().unwrap_or(l); // what the line does, never what its comment says
                if let Some(n) = fn_name(c) {
                    f = n;
                }
                if RAW.iter().any(|r| c.contains(r)) {
                    assert!(OWN.contains(&f.as_str()), "{file}: {f} changes a file outside the Mod Updater's door: {}", l.trim());
                }
            }
        }
        let body = |src: &str, f: &str| -> String {
            let at = src.find(&format!("fn {f}(")).unwrap_or_else(|| panic!("{f} is gone"));
            let end = ["\n}\n", "\n}\r\n"].iter().filter_map(|e| src[at..].find(e)).min().unwrap();
            src[at..at + end].to_string()
        };
        // each command that changes mod files, and the door it reaches
        for (src, f, door) in [
            (vfx, "xtra_vfx_place", "&crate::xtra_never_touch::guarded"),
            (vfx, "xtra_vfx_place", "if automatic == Some(true) { &crate::xtra_family::proven } else { &crate::xtra_family::related }"),
            (vfx, "xtra_vfx_place", "&crate::xtra_never_touch::guarded, own)"),
            (vfx, "xtra_vfx_turn_off", "switch(&"),
            (vfx, "xtra_vfx_turn_on", "switch(&"),
            (vfx, "switch", "switch_door(main, expected, &crate::xtra_never_touch::guarded)"),
            (vfx, "xtra_vfx_source", "crate::xtra_never_touch::guarded("),
            (enc, "xtra_decrypt_mod", "crate::xtra_never_touch::guarded)"),
        ] {
            assert!(body(src, f).lines().any(|l| l.split(" //").next().unwrap_or(l).contains(door)), "{f} never reaches its door");
        }
    }

    #[test]
    fn place_puts_the_fix_beside_the_original_and_turns_it_off() {
        let root = std::env::temp_dir().join(format!("xvfx-place-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mods = root.join("mods").join("Sub");
        for x in ["pak", "utoc", "ucas"] {
            touch(&mods.join(format!("A_9999999_P.{x}")), "old");
            touch(&root.join(format!("stage/out.{x}")), "new");
        }
        let (placed, from, to) = place(&mods.join("A_9999999_P.utoc"), &root.join("stage/out"), true, false, false, false, &root.join("trash")).unwrap();
        assert_eq!((from.as_str(), to[0].as_str()), ("A_9999999_P", "A_UPDATED_9999999_P"));
        assert!(placed.turned_off && !placed.replaced);
        for (path, expected) in [(&placed.fixed, &placed.fixed_snapshot), (&placed.original, &placed.original_snapshot)] {
            crate::xtra_vfx_names::confirm_snapshot(Path::new(path), expected.as_ref().unwrap()).unwrap();
        }
        assert!(mods.join("A_UPDATED_9999999_P.pak").exists(), "on, like the original was");
        assert!(mods.join("A_9999999_P.bak_repak").exists() && !mods.join("A_9999999_P.pak").exists(), "the original is off");
        assert_eq!(std::fs::read_to_string(mods.join("A_UPDATED_9999999_P.ucas")).unwrap(), "new");

        // made again from the off original: the new fix is on or off like the fix it replaces, the original left alone
        for x in ["utoc", "ucas", "pak"] {
            touch(&root.join(format!("stage/out.{x}")), "newer");
        }
        let (placed, ..) = place(&mods.join("A_9999999_P.utoc"), &root.join("stage/out"), true, false, false, false, &root.join("trash")).unwrap();
        assert!(!placed.turned_off && placed.replaced, "the previous fix went to Recently deleted");
        assert!(mods.join("A_UPDATED_9999999_P.pak").exists() && !mods.join("A_UPDATED_9999999_P.bak_repak").exists(), "on, like the fix it replaces");
        assert!(mods.join("A_9999999_P.bak_repak").exists(), "the original stays off");
        assert_eq!(std::fs::read_to_string(mods.join("A_UPDATED_9999999_P.ucas")).unwrap(), "newer");
        assert_eq!(std::fs::read_dir(root.join("trash")).unwrap().count(), 1, "the old fix is in the trash given, never the app's");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn place_keeps_the_name_on_the_update_and_renames_the_original_broken() {
        let root = std::env::temp_dir().join(format!("xvfx-keep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mods = root.join("mods");
        let stage = |text: &str| {
            for x in ["utoc", "ucas", "pak"] {
                touch(&root.join(format!("stage/out.{x}")), text);
            }
        };
        for x in ["pak", "utoc", "ucas"] {
            touch(&mods.join(format!("A_9999999_P.{x}")), "old");
        }
        stage("new");
        let (placed, from, to) = place(&mods.join("A_9999999_P.utoc"), &root.join("stage/out"), true, true, false, false, &root.join("trash")).unwrap();
        assert_eq!((from.as_str(), to.join(",").as_str()), ("A_9999999_P", "A_9999999_P,A_BROKEN_9999999_P"));
        assert!(placed.turned_off && !placed.replaced);
        assert_eq!(std::fs::read_to_string(mods.join("A_9999999_P.pak")).unwrap(), "new", "the update has the name, on like the original");
        assert_eq!(std::fs::read_to_string(mods.join("A_9999999_P.ucas")).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(mods.join("A_BROKEN_9999999_P.bak_repak")).unwrap(), "old", "the original is renamed and off");
        assert_eq!(std::fs::read_to_string(mods.join("A_BROKEN_9999999_P.utoc")).unwrap(), "old");
        assert!(!mods.join("A_BROKEN_9999999_P.pak").exists());
        assert!(placed.original.ends_with("A_BROKEN_9999999_P.bak_repak"));

        // updating the update again: the older broken copy goes to Recently deleted, the newest original is kept
        stage("newer");
        let (placed, ..) = place(&mods.join("A_9999999_P.utoc"), &root.join("stage/out"), true, true, false, false, &root.join("trash")).unwrap();
        assert!(placed.replaced);
        assert_eq!(std::fs::read_to_string(mods.join("A_9999999_P.pak")).unwrap(), "newer");
        assert_eq!(std::fs::read_to_string(mods.join("A_BROKEN_9999999_P.bak_repak")).unwrap(), "new");

        // updating the broken copy: it stays where it is, the update in its name goes to Recently deleted
        stage("newest");
        let (placed, ..) = place(&mods.join("A_BROKEN_9999999_P.utoc"), &root.join("stage/out"), true, true, false, false, &root.join("trash")).unwrap();
        assert!(placed.replaced && !placed.turned_off, "the broken copy was off already");
        assert_eq!(std::fs::read_to_string(mods.join("A_9999999_P.pak")).unwrap(), "newest", "on, like the update it replaces");
        assert!(!mods.join("A_9999999_P.bak_repak").exists(), "the earlier update is in Recently deleted");
        assert_eq!(std::fs::read_to_string(mods.join("A_BROKEN_9999999_P.bak_repak")).unwrap(), "new");
        assert_eq!(std::fs::read_dir(root.join("trash")).unwrap().count(), 2);

        // the names set to end in _UPDATED since: the next update from that original stands beside the one before
        stage("beside");
        place(&mods.join("A_BROKEN_9999999_P.utoc"), &root.join("stage/out"), true, false, false, false, &root.join("trash")).unwrap();
        let there = |s: &str| std::fs::read_to_string(mods.join(format!("{s}.utoc"))).unwrap();
        assert_eq!((there("A_9999999_P").as_str(), there("A_BROKEN_UPDATED_9999999_P").as_str()), ("newest", "beside"));
        let id = |apart: &str| crate::xtra_container_write::update_id(5, apart);
        assert_ne!(id("true false ~mods/A_BROKEN_9999999_P.utoc"), id("false false ~mods/A_BROKEN_9999999_P.utoc"), "both from one original, so how each is named gives another id");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn place_can_send_the_original_to_recently_deleted_off() {
        let root = std::env::temp_dir().join(format!("xvfx-trash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mods = root.join("mods");
        for x in ["pak", "utoc", "ucas"] {
            touch(&mods.join(format!("A_9999999_P.{x}")), "old");
            touch(&root.join(format!("stage/out.{x}")), "new");
        }
        let (placed, ..) = place(&mods.join("A_9999999_P.utoc"), &root.join("stage/out"), false, true, true, false, &root.join("trash")).unwrap();
        assert!(placed.trashed && placed.turned_off, "trashed, and turned off first even without Turn off");
        assert_eq!(std::fs::read_to_string(mods.join("A_9999999_P.pak")).unwrap(), "new", "the update is in, on");
        assert!(!mods.join("A_BROKEN_9999999_P.bak_repak").exists() && !mods.join("A_BROKEN_9999999_P.utoc").exists(), "no original left in the mods folder");
        let entries: Vec<_> = std::fs::read_dir(root.join("trash")).unwrap().flatten().collect();
        assert_eq!(entries.len(), 1, "one deletion in Recently deleted");
        let names: Vec<String> = std::fs::read_dir(entries[0].path()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
        assert!(names.iter().any(|n| n == "A_BROKEN_9999999_P.bak_repak"), "it comes back off: {names:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn updating_an_update_makes_its_next_version_and_keeps_it() {
        let root = std::env::temp_dir().join(format!("xvfx-version-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mods = root.join("mods");
        for x in ["pak", "utoc", "ucas"] {
            touch(&mods.join(format!("A_UPDATED_9999999_P.{x}")), "v1");
            touch(&root.join(format!("stage/out.{x}")), "v2");
        }
        let (placed, ..) = place(&mods.join("A_UPDATED_9999999_P.utoc"), &root.join("stage/out"), true, false, false, false, &root.join("trash")).unwrap();
        assert!(placed.turned_off && !placed.replaced && placed.fixed.ends_with("A_UPDATED_V2_9999999_P.pak"));
        assert_eq!(std::fs::read_to_string(mods.join("A_UPDATED_V2_9999999_P.pak")).unwrap(), "v2", "the new version, on");
        assert_eq!(std::fs::read_to_string(mods.join("A_UPDATED_9999999_P.bak_repak")).unwrap(), "v1", "the earlier one, kept and off");

        // A main file by itself cannot stand in for the complete original.
        for x in ["pak", "utoc", "ucas"] {
            touch(&mods.join(format!("B_PARTIAL_9999999_P.{x}")), "p1");
            touch(&root.join(format!("stage/out.{x}")), "p2");
        }
        touch(&mods.join("B_ORIGINAL_9999999_P.bak_repak"), "original");
        let result = place(&mods.join("B_PARTIAL_9999999_P.utoc"), &root.join("stage/out"), true, true, true, true, &root.join("trash"));
        assert!(result.is_err_and(|e| e.contains("original copy")));
        assert_eq!(std::fs::read_to_string(mods.join("B_PARTIAL_9999999_P.pak")).unwrap(), "p1");
        assert_eq!(std::fs::read_to_string(mods.join("B_ORIGINAL_9999999_P.bak_repak")).unwrap(), "original");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_lone_partial_keeps_its_only_copy() {
        for on in [false, true] {
            for keep_name in [false, true] {
                for trash_original in [false, true] {
                    let (root, mods) = folder("lone-partial", &[]);
                    let source = mods.join("A_PARTIAL_9999999_P.utoc");
                    let files = [&source, &source.with_extension("ucas"), &source.with_extension(if on { "pak" } else { "bak_repak" })];
                    for file in files { touch(file, "only copy"); }
                    let result = place(&source, &root.join("stage/out"), true, keep_name, trash_original, true, &root.join("trash"));
                    assert!(result.is_err_and(|e| e.contains("original copy")));
                    for file in files { assert_eq!(std::fs::read_to_string(file).unwrap(), "only copy"); }
                    assert_eq!(std::fs::read_dir(&mods).unwrap().count(), 3);
                    assert!(!root.join("trash").exists());
                }
            }
        }
    }

    #[test]
    fn a_partial_update_follows_the_selected_copy() {
        for (source_name, selected_name) in [("A", "A"), ("A_BROKEN", "A"), ("A_ORIGINAL", "A_PARTIAL"), ("A_BROKEN", "A_BROKEN"), ("A_ORIGINAL", "A_ORIGINAL")] {
            for on in [false, true] {
                for keep_name in [false, true] {
                    for trash_original in [false, true] {
                        let (root, mods) = folder("partial-selection", &[]);
                        let toc = |name| mods.join(format!("{name}_9999999_P.utoc"));
                        let source = toc(source_name);
                        let selected = toc(selected_name);
                        let ext = if on { "pak" } else { "bak_repak" };
                        for (path, main, contents) in [(&source, if source == selected { ext } else { "bak_repak" }, "original"), (&selected, ext, if source == selected { "original" } else { "selected" })] {
                            for part in ["utoc", "ucas", main] { touch(&path.with_extension(part), contents); }
                        }
                        let stage = root.join("stage/out");
                        touch(&stage.with_extension("pak"), "new");
                        let snapshot = crate::xtra_vfx_names::snapshot_at;
                        let result = place_with(&source, &stage, true, keep_name, trash_original, true, &root.join("trash"),
                            Some((&snapshot(&source).unwrap(), &selected, &snapshot(&selected).unwrap(), &snapshot(&stage.with_extension("utoc")).unwrap())), &door_of, &|_, _| true);
                        let (placed, ..) = result.unwrap();
                        let label = format!("{source_name}/{selected_name}, on={on}, keep_name={keep_name}, trash={trash_original}");
                        let enabled: Vec<_> = std::fs::read_dir(&mods).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "pak")).collect();
                        assert_eq!(enabled.len(), usize::from(on), "{label}");
                        assert_eq!(std::fs::read_to_string(&placed.fixed).unwrap(), "new", "{label}");
                        assert_eq!(Path::new(&placed.fixed).extension().unwrap(), ext, "{label}");
                        if on { assert!(crate::xtra_bundle::same_name(&enabled[0], Path::new(&placed.fixed)), "{label}"); }
                        for part in ["utoc", "ucas", "bak_repak"] {
                            assert_eq!(std::fs::read_to_string(toc("A_ORIGINAL").with_extension(part)).unwrap(), "original", "{label}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_partial_update_keeps_its_original_off_beside_it() {
        assert_eq!(partial_stem("A_9999999_P"), "A_PARTIAL_9999999_P");
        assert_eq!(original_stem("A_BROKEN_9999999_P"), "A_ORIGINAL_9999999_P");
        assert_eq!(partial_stem("A_ORIGINAL_9999999_P"), "A_PARTIAL_9999999_P");
        let root = std::env::temp_dir().join(format!("xvfx-partial-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mods = root.join("mods");
        let stage = |text: &str| {
            for x in ["utoc", "ucas", "pak"] {
                touch(&root.join(format!("stage/out.{x}")), text);
            }
        };
        for x in ["pak", "utoc", "ucas"] {
            touch(&mods.join(format!("A_9999999_P.{x}")), "old");
        }
        stage("new");
        // Recently deleted was asked for, and the update would keep the name: a partial one does neither
        let (placed, from, to) = place(&mods.join("A_9999999_P.utoc"), &root.join("stage/out"), false, true, true, true, &root.join("trash")).unwrap();
        assert_eq!((from.as_str(), to.join(",").as_str()), ("A_9999999_P", "A_PARTIAL_9999999_P,A_ORIGINAL_9999999_P"));
        assert!(placed.turned_off && !placed.trashed && placed.source.ends_with("A_9999999_P.pak"));
        assert_eq!(std::fs::read_to_string(mods.join("A_PARTIAL_9999999_P.pak")).unwrap(), "new", "the update, on like the original");
        assert_eq!(std::fs::read_to_string(mods.join("A_ORIGINAL_9999999_P.bak_repak")).unwrap(), "old", "the original, kept and off");
        assert!(!mods.join("A_9999999_P.pak").exists() && !root.join("trash").exists());

        // again from the kept original (a later run): the earlier partial update goes, the original stays where it is
        stage("newer");
        let (placed, ..) = place(&mods.join("A_ORIGINAL_9999999_P.utoc"), &root.join("stage/out"), true, true, false, true, &root.join("trash")).unwrap();
        assert!(placed.replaced && !placed.turned_off && placed.source.ends_with("A_PARTIAL_9999999_P.pak"));
        assert_eq!(std::fs::read_to_string(mods.join("A_PARTIAL_9999999_P.pak")).unwrap(), "newer", "on, like the partial update it replaced");
        assert_eq!(std::fs::read_to_string(mods.join("A_ORIGINAL_9999999_P.bak_repak")).unwrap(), "old");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_full_update_from_the_kept_original_takes_the_partial_ones_place() {
        let root = std::env::temp_dir().join(format!("xvfx-full-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mods = root.join("mods");
        for x in ["utoc", "ucas"] {
            touch(&mods.join(format!("A_PARTIAL_9999999_P.{x}")), "partial");
            touch(&mods.join(format!("A_ORIGINAL_9999999_P.{x}")), "old");
            touch(&root.join(format!("stage/out.{x}")), "full");
        }
        touch(&mods.join("A_PARTIAL_9999999_P.pak"), "partial"); // on, in loadouts
        touch(&mods.join("A_ORIGINAL_9999999_P.bak_repak"), "old"); // kept, off
        touch(&root.join("stage/out.pak"), "full");
        assert_eq!(source_among(&mods.join("A_PARTIAL_9999999_P.utoc"), &|_, _| true), mods.join("A_ORIGINAL_9999999_P.utoc"), "a partial update starts from its original");
        assert_eq!(source_among(&mods.join("B_PARTIAL_9999999_P.utoc"), &|_, _| true), mods.join("B_PARTIAL_9999999_P.utoc"), "unless there is none");
        let (placed, from, to) = place(&mods.join("A_ORIGINAL_9999999_P.utoc"), &root.join("stage/out"), true, true, false, false, &root.join("trash")).unwrap();
        assert_eq!((from.as_str(), to.join(",").as_str()), ("A_PARTIAL_9999999_P", "A_9999999_P,A_BROKEN_9999999_P"), "tags come from the partial update");
        assert_eq!(std::fs::read_to_string(mods.join("A_9999999_P.pak")).unwrap(), "full", "the mod's own name, on like the partial update");
        assert_eq!(std::fs::read_to_string(mods.join("A_BROKEN_9999999_P.bak_repak")).unwrap(), "old", "the original follows the naming choice");
        assert!(!mods.join("A_PARTIAL_9999999_P.pak").exists() && !mods.join("A_ORIGINAL_9999999_P.utoc").exists());
        assert!(placed.replaced && placed.source.ends_with("A_PARTIAL_9999999_P.pak"), "loadouts move from the partial update");
        assert_eq!(std::fs::read_dir(root.join("trash")).unwrap().count(), 1, "the partial update is in Recently deleted");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn same_size_mapping_replacement_invalidates_saved_decodes() {
        use crate::xtra_iostore_read::tests::rewrite;
        let dir = tempfile::tempdir().unwrap();
        let map = dir.path().join("current.usmap");
        let key = || decode_key(map.to_str().unwrap(), "parser");
        rewrite(&map, b"abc", 100);
        let before = key();
        rewrite(&map, b"xyz", 100);
        assert_ne!(key(), before);
    }

    #[test]
    fn parser_changes_invalidate_decoded_vanilla_and_dependent_verdicts() {
        let usmap = "same-game-and-mappings.usmap";
        let stale = decode_key(usmap, "old-parser");
        let current = decode_key(usmap, "new-parser");
        assert_ne!(stale, current);
        assert_eq!(current, decode_key(usmap, "new-parser"));
        assert_ne!(base_dir().join(format!("vanilla-game-{stale}")), base_dir().join(format!("vanilla-game-{current}")));
    }

    fn s(v: &Value, k: &str) -> String {
        v.get(k).and_then(Value::as_str).unwrap_or_default().to_string()
    }
    fn list(v: &Value, k: &str) -> Vec<String> {
        v.get(k).and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default()
    }

    /// One frontend command, run the way its Tauri command would (no window: progress goes nowhere).
    async fn call(cmd: &str, a: &Value) -> Result<Value, String> {
        let tool = std::path::PathBuf::from(uasset_toolkit::native_library_path().map_err(|e| e.to_string())?);
        let p = &NoOpProgressSink;
        Ok(match cmd {
            "xtra_vfx_never_touch" => json!(crate::xtra_never_touch::xtra_vfx_never_touch(list(a, "modPaths")).await?),
            "vfx_cleanup_temp_directories" => json!(file_ops::cleanup_vfx_temp_directories()?),
            "vfx_start_session" => {
                let _ = logging::init_vfx_log(&std::env::temp_dir().join("repakxtra-vfx-bench"));
                json!(crate::vfx_updater::uasset_tool::ensure_vfx_uat_session(&tool).await?)
            }
            "vfx_stop_session" => json!(c::vfx_stop_session().await?),
            "vfx_create_pipeline_directories" => json!(c::vfx_create_pipeline_directories()?),
            "vfx_create_step_directory" => json!(c::vfx_create_step_directory(s(a, "stepName"))?),
            "vfx_get_uasset_tool_path" => json!(c::vfx_get_uasset_tool_path()?),
            "vfx_extract_mod_assets" => json!(pipeline::step_extract_mod_assets(&tool, &s(a, "gamePaks"), &s(a, "modPath"), &s(a, "outputDir"), a.get("only").filter(|v| v.is_array()).map(|_| list(a, "only")), p).await?),
            "vfx_get_asset_classes" => json!(crate::vfx_updater::uasset_tool::batch_detect_asset_types(&tool, &s(a, "usmapPath"), &list(a, "uassetPaths"), p).await?),
            "vfx_copy_uasset_files" => json!(c::vfx_copy_uasset_files(list(a, "sourcePaths"), s(a, "sourceBaseDir"), s(a, "destBaseDir")).await?),
            "vfx_convert_uassets_to_json" => json!(pipeline::step_convert_mod_to_json(&tool, &s(a, "usmapPath"), &s(a, "inputDir"), &s(a, "outputDir"), p).await?),
            "vfx_extract_vanilla_assets" => json!(pipeline::step_extract_vanilla_assets(&tool, &s(a, "gamePaks"), &s(a, "outputDir"), &list(a, "filterPatterns"), &list(a, "noDeps"), p).await?),
            // the app's commands take and answer raw bytes: a headless driver sends {path, content} text here and reads text back
            "vfx_read_json_file" => json!(String::from_utf8(file_ops::read_json_file(&s(a, "path"))?).map_err(|e| e.to_string())?),
            "vfx_write_json_file" => json!(crate::xtra_json_bytes::write_checked(&s(a, "path"), s(a, "content").as_bytes())?),
            "vfx_convert_json_to_uassets" => json!(pipeline::step_convert_json_to_uassets(&tool, &s(a, "usmapPath"), &s(a, "inputDir"), &s(a, "outputDir"), p).await?),
            "vfx_pack_to_iostore" => {
                let allowed = a.get("allowedAssets").filter(|v| v.is_array()).map(|_| list(a, "allowedAssets"));
                json!(pipeline::step_pack_to_iostore(&tool, &s(a, "usmapPath"), &s(a, "inputDir"), &s(a, "outputBase"), allowed.as_deref(), p).await?)
            }
            "vfx_check_usmap_update" => json!(c::vfx_check_usmap_update(a.get("force").and_then(Value::as_bool).unwrap_or(false)).await?),
            "xtra_vfx_dirs" => json!(make_dirs(&s(a, "gamePaks"), &s(a, "runId"), &s(a, "usmapPath"))?),
            "xtra_vfx_run_done" => json!(run_done(&s(a, "runId"))),
            "xtra_vfx_warm" => json!(xtra_vfx_warm(s(a, "gamePaks")).await),
            "xtra_vfx_stale" => json!(stale(&s(a, "modPath"), &s(a, "gamePaks"), &list(a, "files"))?),
            "xtra_vfx_detect" =>json!(detect(&s(a, "usmapPath"), &list(a, "paths"), p).await?),
            "xtra_vfx_source" => json!(if a["own"] == true { s(a, "modPath") } else { source_of_mod(s(a, "modPath"))? }),
            "xtra_skin_table_hero" => json!(crate::xtra_builtins::table_hero(&s(a, "modPath"), Path::new(&s(a, "gamePaks"))).await?),
            "xtra_vfx_old_layout" => json!(crate::xtra_niagara::xtra_vfx_old_layout(s(a, "modPath"), s(a, "gamePaks"), s(a, "usmapPath"), list(a, "files"), a.get("modExtract").and_then(Value::as_str).map(String::from)).await?),
            "xtra_vfx_relayout" => json!(crate::xtra_mi_layout::run(&s(a, "modPath"), &s(a, "gamePaks"), &s(a, "usmapPath"), &s(a, "modExtract"), &list(a, "files"), &s(a, "stageDir"), p).await?),
            "xtra_vfx_niagara" => {
                let vanilla = PathBuf::from(s(a, "vanillaExtract")).parent().map(Path::to_path_buf).unwrap_or_default();
                let work = PathBuf::from(s(a, "stageDir")).join("niagara");
                let toc = a.get("modPath").and_then(Value::as_str).map(PathBuf::from);
                json!(crate::xtra_niagara::run(&s(a, "gamePaks"), &s(a, "usmapPath"), Path::new(&s(a, "modExtract")), &list(a, "files"), Path::new(&s(a, "finalUassets")), &work, &vanilla, toc.as_deref(), p).await?)
            }
            // repakxtra 0.39: the commands the pipeline gained
            "xtra_vfx_classes" => json!(xtra_vfx_classes(s(a, "modPath"), s(a, "gamePaks")).await),
            "xtra_vfx_names" => json!(crate::xtra_vfx_names::xtra_vfx_names(s(a, "gamePaks"), s(a, "source"), s(a, "outputBase"), a["namesOnly"] == true, a["editable"] != false, a["apart"].as_str().map(String::from)).await?),
            "xtra_own_code" => crate::xtra_switches::xtra_own_code(),
            "xtra_vfx_installed_as" => json!(crate::xtra_vfx_names::xtra_vfx_installed_as(s(a, "modPath"))?),
            "xtra_vfx_snapshot" => json!(crate::xtra_vfx_names::xtra_vfx_snapshot(s(a, "modPath"))?),
            "xtra_vfx_verify_names" => json!(crate::xtra_vfx_names::xtra_vfx_verify_names(s(a, "gamePaks"), s(a, "source"), a["packedRun"].as_str().map(String::from)).await?),
            "xtra_vfx_export" => json!(crate::xtra_vfx_names::xtra_vfx_export(s(a, "source"), s(a, "stagedSnapshot"), s(a, "outputBase"), s(a, "gamePaks"), a["gameUpdated"].as_u64().unwrap_or_default(), s(a, "gameGeneration")).await?),
            "xtra_vfx_can_pack_ahead" => {
                let state = crate::AppState { game_path: PathBuf::from(std::env::var("SCAN_PAKS").map_err(|e| e.to_string())?).join("~mods"), ..Default::default() };
                json!(crate::xtra_vfx_check::can_pack_ahead(Path::new(&s(a, "modPath")), &s(a, "usmapPath"), &std::sync::Arc::new(std::sync::Mutex::new(state))).await)
            }
            "xtra_vfx_check" => {
                let state = crate::AppState { game_path: PathBuf::from(std::env::var("SCAN_PAKS").map_err(|e| e.to_string())?).join("~mods"), ..Default::default() };
                json!(crate::xtra_vfx_check::run(&s(a, "modPath"), &s(a, "usmapPath"), Some(s(a, "repairRun")), a["apart"].as_str().map(String::from), &std::sync::Arc::new(std::sync::Mutex::new(state))).await?)
            }
            "xtra_moved_count" => json!(crate::xtra_moved_textures::xtra_moved_count(s(a, "gamePaks"), s(a, "source")).await?),
            "xtra_moved_relink" => json!(crate::xtra_moved_textures::xtra_moved_relink(s(a, "gamePaks"), s(a, "source"), s(a, "output"), s(a, "apart")).await?),
            "xtra_vfx_check_bundle" => json!(crate::xtra_vfx_inventory::xtra_vfx_check_bundle(s(a, "source"), s(a, "staged"), list(a, "omitted"), Some(list(a, "added")), list(a, "gameBulk"), s(a, "gamePaks")).await?),
            // REPAKXTRA_TRASH: a bench's own Recently deleted folder
            "xtra_vfx_trashed_originals" => json!(trashed_originals(Path::new(&s(a, "modPath")), &std::env::var_os("REPAKXTRA_TRASH").map(PathBuf::from).unwrap_or_else(crate::xtra_trash::trash_dir))),
            "xtra_vfx_pak_half" => json!(pak_half(Path::new(&s(a, "modPath")), Path::new(&s(a, "modExtract")))?),
            "xtra_vfx_mod_json" => json!(crate::xtra_mi_layout::mod_json(&s(a, "usmapPath"), &s(a, "modExtract"), &s(a, "outputDir"), &s(a, "stageDir"), a.get("handOver").and_then(Value::as_bool).unwrap_or(false), p).await?),
            "xtra_vfx_read_edits" => json!(crate::xtra_carry::xtra_vfx_read_edits(list(a, "paths"), list(a, "maybe"), serde_json::from_value(a["filter"].clone()).map_err(|e| e.to_string())?).await?),
            "xtra_vfx_engine_start" => json!(crate::xtra_vfx_engine::xtra_vfx_engine_start(list(a, "modPaths"), s(a, "gamePaks"), s(a, "usmapPath"), serde_json::from_value(a["filter"].clone()).map_err(|e| e.to_string())?).await?),
            "xtra_vfx_engine_take" => json!(crate::xtra_vfx_engine::xtra_vfx_engine_take(s(a, "modPath"), s(a, "gamePaks"), s(a, "usmapPath"), serde_json::from_value(a["filter"].clone()).map_err(|e| e.to_string())?, s(a, "outDir")).await?),
            "xtra_vfx_engine_stop" => json!(crate::xtra_vfx_engine::xtra_vfx_engine_stop().await?),
            "xtra_vfx_carry" => json!(crate::xtra_carry::xtra_vfx_carry(serde_json::from_value(a["items"].clone()).map_err(|e| e.to_string())?, serde_json::from_value(a["filter"].clone()).map_err(|e| e.to_string())?).await?),
            "xtra_vfx_native_write" => json!(crate::xtra_container_write::xtra_vfx_native_write(s(a, "gamePaks"), s(a, "usmapPath"), serde_json::from_value(a["items"].clone()).map_err(|e| e.to_string())?, s(a, "outDir"), s(a, "jsonOut")).await?),
            "xtra_vfx_native_pack" => json!(crate::xtra_container_write::pack_native(&tool, &s(a, "usmapPath"), &s(a, "inputDir"), &s(a, "outputBase"), &list(a, "allowedAssets"), Path::new(&s(a, "nativeDir")), &list(a, "rels"), &s(a, "source"), &s(a, "apart"), &list(a, "kept"), Path::new(&s(a, "gamePaks")), p).await?),
            "xtra_vfx_verify" => json!(crate::xtra_mi_layout::verify(&s(a, "usmapPath"), &s(a, "dir"), &list(a, "rels"), &s(a, "jsonDir"), &s(a, "stageDir"), p).await?),
            "xtra_vfx_merge_tables" => json!(crate::xtra_tables::merge_tables(&s(a, "gamePaks"), &s(a, "usmapPath"), &s(a, "modExtract"), &list(a, "files"), &s(a, "out"), &s(a, "stageDir"), p).await?),
            "xtra_game_build" => json!(Path::new(&s(a, "gamePaks")).is_dir().then(|| game_build(Path::new(&s(a, "gamePaks")))).unwrap_or_else(|| game_build(Path::new(&format!("{}", std::env::var("REPAKXTRA_PAKS").unwrap_or_default()))))),
            "xtra_vfx_usmap_wait" => json!(crate::xtra_broken::xtra_vfx_usmap_wait(s(a, "modPath"), s(a, "gamePaks"), s(a, "usmapPath"))),
            _ => return call_app(cmd, a).await,
        })
    }

    /// the app without a window, on the copied library of REPAKXTRA_BOX only: what an update places, records, and lists again
    fn windowless() -> &'static tauri::AppHandle {
        static APP: std::sync::OnceLock<tauri::AppHandle> = std::sync::OnceLock::new();
        APP.get_or_init(|| {
            let boxed = PathBuf::from(std::env::var_os("REPAKXTRA_BOX").expect("REPAKXTRA_BOX"));
            assert!(boxed.is_absolute() && [crate::app_dir(), crate::xtra_datadir::old_dir(), std::env::temp_dir()]
                .iter().all(|p| p.starts_with(&boxed)), "outside the box");
            let mut state = crate::load_state();
            assert!(state.game_path.starts_with(&boxed), "outside the box");
            crate::xtra_lock::mods(state.game_path.clone());
            state.mod_details_cache.extend(crate::xtra_details_cache::load());
            let mut context = tauri::generate_context!("tauri.conf.json", test = true);
            context.config_mut().app.windows.clear();
            let app = tauri::Builder::default().any_thread().manage(Arc::new(Mutex::new(state))).build(context).unwrap();
            let handle = app.handle().clone();
            std::mem::forget(app); // its end would end the process
            handle
        })
    }

    async fn call_app(cmd: &str, a: &Value) -> Result<Value, String> {
        if std::env::var_os("REPAKXTRA_BOX").is_none() { return Err(format!("no command {cmd} outside a box (REPAKXTRA_BOX)")) }
        fn arg<T: serde::de::DeserializeOwned>(a: &Value, k: &str) -> Result<T, String> {
            serde_json::from_value(a.get(k).cloned().unwrap_or(Value::Null)).map_err(|e| format!("{k}: {e}"))
        }
        let app = windowless();
        let state = || app.state::<Arc<Mutex<AppState>>>();
        let paths = || list(a, "modPaths");
        Ok(match cmd {
            "xtra_vfx_claim" => {
                let mut run = RUN.lock().unwrap();
                if run.as_ref().is_some_and(|l| l.token != s(a, "token")) || (run.is_none() && (LIBRARY_SCAN.load(Ordering::SeqCst) || ENDING.load(Ordering::SeqCst) != 0)) { return Ok(json!(false)); }
                *run = Some(RunLock { token: s(a, "token"), window: "vfx-updater".into(), name: arg(a, "name")? });
                json!(true)
            }
            "xtra_vfx_release" => json!(*RUN.lock().unwrap() = None),
            "xtra_vfx_ready" => json!(xtra_vfx_ready(list(a, "rebuild"), list(a, "decrypt"), a["run"] == true).await?),
            "xtra_vfx_place" => json!(xtra_vfx_place(s(a, "source"), s(a, "sourceSnapshot"), s(a, "selected"), s(a, "selectedSnapshot"), s(a, "stagedBase"), s(a, "stagedSnapshot"), a["turnOffOriginal"] == true, arg(a, "keepName")?, arg(a, "trashOriginal")?, arg(a, "partial")?, arg(a, "automatic")?, state()).await?),
            "xtra_vfx_turn_on" => json!(xtra_vfx_turn_on(s(a, "modPath"), s(a, "snapshot"), state()).await?),
            "xtra_vfx_turn_off" => json!(xtra_vfx_turn_off(s(a, "modPath"), arg(a, "reason")?, arg(a, "snapshot")?, state()).await?),
            "xtra_vfx_stamp" => json!(crate::xtra_stamp::xtra_vfx_stamp(s(a, "modPath"), s(a, "snapshot"), s(a, "gamePaks"), s(a, "usmapPath"), arg(a, "gameUpdated")?, s(a, "generation"), arg(a, "repair")?)?),
            "xtra_vfx_no_update" => json!(crate::xtra_broken::xtra_vfx_no_update(s(a, "modPath"), s(a, "snapshot"), arg(a, "animsTold")?, arg(a, "game")?, s(a, "generation"), state())?),
            "xtra_vfx_outcome" => json!(crate::xtra_broken::xtra_vfx_outcome(s(a, "modPath"), arg(a, "status")?, arg(a, "error")?, arg(a, "next")?, arg(a, "usmap")?, arg(a, "game")?, arg(a, "generation")?, arg(a, "snapshot")?, arg(a, "sourceSnapshot")?, arg(a, "decryptOnly")?, state())?),
            "xtra_vfx_outcomes" => json!(crate::xtra_broken::xtra_vfx_outcomes(paths(), state())),
            "xtra_safe_off_kept" => json!(crate::xtra_safe_off::xtra_safe_off_kept(s(a, "modPath"), state())),
            "xtra_mod_encrypted" => json!(crate::xtra_encrypt::xtra_mod_encrypted(s(a, "modPath"))?),
            "xtra_activity_record" => json!(crate::xtra_activity::xtra_activity_record(s(a, "kind"), list(a, "ok"), list(a, "failed"), arg(a, "detail")?, arg(a, "started")?)?),
            "xtra_vfx_mods" => json!(vfx_mods(state().inner(), arg::<Option<Vec<String>>>(a, "only")?.as_deref(), &list_stop(), &|_, _| ())?),
            "get_pak_files" => json!(crate::list_mods(state().inner(), &|_| (), &|| false)?),
            "get_folders" => json!(crate::get_folders(state()).await?),
            "xtra_other_install_keys" => json!(crate::xtra_fingerprints::xtra_other_install_keys(state()).await?),
            "find_project_galacta_in_paks" => json!(crate::find_project_galacta_in_paks(state()).await?),
            "get_cached_mod_details" => json!(crate::get_cached_mod_details(paths(), state()).await?),
            "get_mod_details" => json!(crate::get_mod_details(s(a, "modPath"), None, None, state()).await?),
            "xtra_broken_mods" => json!(crate::xtra_broken::xtra_broken_mods(arg(a, "updaterList")?, arg(a, "judged")?, app.clone(), paths(), state()).await?),
            "xtra_made_mods" => json!(crate::xtra_stamp::xtra_made_mods(paths(), state())),
            "xtra_scan_native" => json!(crate::xtra_scan_native::xtra_scan_native(app.clone(), paths(), list(a, "scanPaths"), None, state()).await?),
            "xtra_vfx_layout_scan" => json!(crate::xtra_niagara::xtra_vfx_layout_scan(app.clone(), paths(), state()).await?),
            "xtra_vfx_check_scan" => json!(crate::xtra_vfx_check::xtra_vfx_check_scan(app.clone(), paths(), arg(a, "defer")?, state()).await?),
            "xtra_layout_scan" => json!(crate::xtra_layout::xtra_layout_scan(app.clone(), paths(), state()).await?),
            "xtra_mesh_scan" => json!(crate::xtra_mesh::xtra_mesh_scan(app.clone(), paths(), state()).await?),
            "xtra_scan_stopped" => json!(xtra_scan_stopped(arg(a, "start")?)),
            "xtra_scan_release" => json!(xtra_scan_release()),
            // what the app saves every 15 s
            "save_details" => json!(crate::xtra_details_cache::save(&state().lock().unwrap().mod_details_cache, true)),
            _ => return Err(format!("unknown command {cmd}")),
        })
    }

    /// what this process read, wrote, and asked for so far, by calls (a file mapped into memory is not counted)
    #[cfg(windows)]
    fn files_bytes() -> [u64; 4] {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessIoCounters};
        let mut c = unsafe { std::mem::zeroed() };
        unsafe { GetProcessIoCounters(GetCurrentProcess(), &mut c) };
        [c.ReadTransferCount, c.WriteTransferCount, c.ReadOperationCount, c.OtherOperationCount]
    }
    #[cfg(not(windows))]
    fn files_bytes() -> [u64; 4] {
        [0; 4]
    }

    /// a command's answer, and its panic as an error: the caller waits for one forever
    fn answered(run: impl FnOnce() -> Result<Value, String>) -> Result<Value, String> {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).unwrap_or_else(|p| {
            let said = p.downcast_ref::<String>().map(String::as_str).or_else(|| p.downcast_ref::<&str>().copied());
            Err(format!("panicked: {}", said.unwrap_or("no message")))
        })
    }

    #[test]
    fn a_bench_call_that_panics_is_answered() {
        assert_eq!(answered(|| Ok(json!(1))), Ok(json!(1)));
        assert_eq!(answered(|| panic!("no {}", "box")), Err("panicked: no box".into()));
        assert_eq!(answered(|| panic!("plain")), Err("panicked: plain".into()));
        if std::env::var_os("REPAKXTRA_BOX").is_none() {
            let said = tokio::runtime::Runtime::new().unwrap().block_on(call_app("xtra_vfx_no_update", &json!({})));
            assert!(said.is_err_and(|e| e.contains("xtra_vfx_no_update")));
        }
    }

    /// serves frontend commands over stdin and stdout for the local bench script, which needs UAssetTool.dll beside the test binary
    /// Each stdin line is {"id", "cmd", "args"}, and each answer is one stdout line: @@RPC then {"id", "ok", "value" or "error"}
    #[test]
    #[ignore]
    fn vfx_rpc() {
        tune_dotnet_gc(); // as main does, before UAssetTool loads
        let rt = tokio::runtime::Runtime::new().unwrap();
        let say = |line: String| {
            let mut out = std::io::stdout().lock();
            writeln!(out, "{line}").and_then(|()| out.flush()).unwrap();
        };
        say("@@READY".into());
        // side by side, as the app's commands run
        std::thread::scope(|threads| for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            let Ok(req) = serde_json::from_str::<Value>(&line) else { continue };
            let (rt, say) = (&rt, &say);
            threads.spawn(move || {
                let args = req.get("args").cloned().unwrap_or(Value::Null);
                let before = files_bytes();
                let answered = answered(|| rt.block_on(call(&s(&req, "cmd"), &args)));
                let files: Vec<u64> = files_bytes().iter().zip(before).map(|(now, was)| now - was).collect();
                let answer = match answered {
                    Ok(value) => json!({ "id": req["id"], "ok": true, "value": value, "files": files }),
                    Err(error) => json!({ "id": req["id"], "ok": false, "error": error, "files": files }),
                };
                say(format!("@@RPC {answer}"));
            });
        });
    }
}
