//! repakxtra: at start a release copy installs itself from an unzipped folder or updates, anything unsure stays put

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{Emitter, Manager};

const RECORD: &str = "zip-move.json";
/// The old updater's variables (xtra_updater.rs APPLY_ZIP), never handed on to what this copy starts.
const LAUNCH_VARS: [&str; 7] = ["RX_PID", "RX_ZIP", "RX_TEMP", "RX_APP", "RX_EXE", "RX_CHECK", "RX_ONLY"];

#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase { Waiting, Downloading, Ready, Restarting, Failed, Complete }

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status { phase: Phase, restart_at: Option<u64>, kind: Kind, version: String }

/// Move: after the old updater's zip update. Install: an unzipped copy at start. Update: an installed copy at start.
#[derive(Clone, Copy, PartialEq, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind { #[default] Move, Install, Update }

static STATUS: Mutex<Option<Status>> = Mutex::new(None);
static KIND: Mutex<(Kind, String)> = Mutex::new((Kind::Move, String::new()));
static SCRIPT: Mutex<Option<(u32, u64)>> = Mutex::new(None);
static INSTALLER: Mutex<Option<PathBuf>> = Mutex::new(None);
static LAUNCHED: AtomicBool = AtomicBool::new(false);
/// a past attempt came back failed at this start: it waits for the next one, so a failing update never loops
static SKIP: AtomicBool = AtomicBool::new(false);
static APP: OnceLock<tauri::AppHandle> = OnceLock::new();

#[derive(serde::Serialize, serde::Deserialize, Default, Clone, Debug, PartialEq)]
struct Record { version: String, exe: PathBuf, result: String, #[serde(default)] shown: bool, #[serde(default)] kind: Kind }

fn record_path() -> PathBuf { crate::xtra_datadir::dir().join(RECORD) }

fn read_record(path: &Path) -> Option<Record> {
    serde_json::from_str(std::fs::read_to_string(path).ok()?.trim_start_matches('\u{feff}')).ok()
}

/// whole or not at all: a cut-off write must never read as no attempt
fn write_record(path: &Path, r: &Record) -> Result<(), String> {
    if let Some(dir) = path.parent() { std::fs::create_dir_all(dir).map_err(|e| e.to_string())? }
    crate::xtra_datadir::write_atomic(path, &serde_json::to_string(r).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

fn set_result(result: &str, shown: bool) {
    let path = record_path();
    if let Some(mut r) = read_record(&path) {
        (r.result, r.shown) = (result.into(), shown);
        let _ = write_record(&path, &r);
    }
}

fn set(phase: Phase, restart_at: Option<u64>) {
    let (kind, version) = KIND.lock().unwrap().clone();
    publish(Some(Status { phase, restart_at, kind, version }))
}

/// the screen (ZipMove.tsx) follows every change, also one that starts after it loaded
fn publish(status: Option<Status>) {
    *STATUS.lock().unwrap() = status.clone();
    if let Some(app) = APP.get() { let _ = app.emit("zip-move-status", status); }
}

/// Only the standard edition's release copies install and update themselves.
fn owns_updates() -> bool { crate::xtra_updater::installs_itself() && crate::xtra_edition::NAME == "standard" }

/// An unzipped copy installs the newest release or its own version, an installed one updates when a newer one is out.
fn plan(installed: bool, own: &semver::Version, newest: Option<&semver::Version>) -> Option<(Kind, semver::Version)> {
    let newer = newest.filter(|v| *v > own).cloned();
    if !installed { return Some((Kind::Install, newer.unwrap_or_else(|| own.clone()))) }
    newer.map(|v| (Kind::Update, v))
}

fn phase() -> Option<Phase> { STATUS.lock().unwrap().as_ref().map(|s| s.phase) }

fn same(a: &Path, b: &Path) -> bool {
    a == b || matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

/// What the old updater handed this start, read before anything can change it.
#[derive(Default)]
struct Launch { check: Option<String>, only: Option<String>, zip: Option<PathBuf>, temp: Option<PathBuf>, app: Option<PathBuf>, exe: Option<PathBuf> }

struct Facts<'a> {
    me: &'a Path,
    version: &'a semver::Version,
    update_dir: &'a Path,
    /// the old updater's state.json
    state: Option<serde_json::Value>,
    /// this process's parent (id, start time)
    parent: Option<(u32, u64)>,
    installed: bool,
    record: Option<Record>,
}

/// The updater script to wait for (id, start time), only for a full zip update to this version that the old updater is checking.
fn eligible(l: &Launch, f: &Facts) -> Option<(u32, u64)> {
    let dir = f.me.parent()?;
    let zip = l.zip.as_deref()?;
    let full = l.check.as_deref() == Some("1") && l.only.as_deref().unwrap_or_default().is_empty();
    let ours = zip.file_name()?.to_str()? == crate::xtra_edition::asset_name(f.version)
        && same(zip.parent()?, f.update_dir) && same(l.temp.as_deref()?, f.update_dir)
        && same(l.exe.as_deref()?, f.me) && same(l.app.as_deref()?, dir);
    let state = f.state.as_ref()?;
    let script = (u32::try_from(state["pid"].as_u64()?).ok()?, state["started"].as_u64()?);
    let (parent, parent_started) = f.parent?;
    let checking = state["phase"].as_str() == Some("copied") && same(Path::new(state["app"].as_str()?), dir)
        && script.0 == parent && script.1.abs_diff(parent_started) <= 2;
    let tried = f.record.as_ref().is_some_and(|r| r.version == f.version.to_string() && same(&r.exe, f.me));
    (full && ours && checking && !f.installed && !tried).then_some(script)
}

fn processes() -> sysinfo::System {
    use sysinfo::{ProcessRefreshKind, RefreshKind, System};
    System::new_with_specifics(RefreshKind::new().with_processes(ProcessRefreshKind::new()))
}

fn installed_here(dir: &Path) -> bool {
    dir.join("uninstall.exe").exists() || crate::xtra_updater::install_dir().is_some_and(|d| same(&d, dir))
}

/// main(), before the update recovery and before anything starts a process: decides once whether this start moves.
pub fn capture() {
    let var = |k: &str| std::env::var_os(k);
    let launch = Launch {
        check: var("RX_CHECK").and_then(|v| v.into_string().ok()),
        only: var("RX_ONLY").and_then(|v| v.into_string().ok()),
        zip: var("RX_ZIP").map(PathBuf::from),
        temp: var("RX_TEMP").map(PathBuf::from),
        app: var("RX_APP").map(PathBuf::from),
        exe: var("RX_EXE").map(PathBuf::from),
    };
    for k in LAUNCH_VARS { std::env::remove_var(k) }
    let (Ok(me), Ok(version)) = (std::env::current_exe(), semver::Version::parse(crate::xtra_update::version())) else { return };
    let Some(dir) = me.parent() else { return };
    let path = record_path();
    let record = read_record(&path);
    let installed = installed_here(dir);
    // the standard edition only: another edition's copies never move
    if launch.check.is_some() && crate::xtra_updater::installs_itself() && crate::xtra_edition::NAME == "standard" {
        let update_dir = crate::xtra_updater::update_dir();
        let s = processes();
        let parent = s.process(sysinfo::Pid::from_u32(std::process::id())).and_then(|p| p.parent())
            .and_then(|p| s.process(p)).map(|p| (p.pid().as_u32(), p.start_time()));
        let state = std::fs::read_to_string(update_dir.join("state.json")).ok()
            .and_then(|t| serde_json::from_str(t.trim_start_matches('\u{feff}')).ok());
        let facts = Facts { me: &me, version: &version, update_dir: &update_dir, state, parent, installed, record: record.clone() };
        // one from before state.json (v0.37.1) empties its folder as it ends, with a setup downloading into it
        if facts.state.is_none() { *ENDING.lock().unwrap() = facts.parent }
        if let Some(script) = eligible(&launch, &facts) {
            // written before anything else, so this copy never tries twice, even after a crash
            let started = Record { version: version.to_string(), exe: me.clone(), result: "started".into(), shown: false, kind: Kind::Move };
            if write_record(&path, &started).is_ok() {
                *SCRIPT.lock().unwrap() = Some(script);
                set(Phase::Waiting, None);
            }
            return;
        }
    }
    let moved = var(crate::xtra_migrate::MOVED_FROM).map(PathBuf::from);
    let forwarded = crate::xtra_migrate::moved_to().is_some();
    let Some(r) = record else { return };
    if let Some((result, shown, show)) = after(&r, &me, &version, installed, moved.as_deref(), forwarded) {
        set_result(result, shown);
        if result == "failed" { SKIP.store(true, Ordering::SeqCst) }
        *KIND.lock().unwrap() = (r.kind, r.version.clone());
        if let Some(p) = show { set(p, None) }
    }
}

/// At an ordinary start: what a past attempt still has to say (new result, shown, what to show now).
fn after(r: &Record, me: &Path, version: &semver::Version, installed: bool, moved: Option<&Path>, forwarded: bool) -> Option<(&'static str, bool, Option<Phase>)> {
    // this copy's own install or update to a newer release came back to it: that installer failed or was stopped
    if semver::Version::parse(&r.version).is_ok_and(|v| v > *version) {
        // forwarded: this old exe opens the installed copy next, so the install stuck
        if !same(&r.exe, me) || forwarded { return None }
        return match (r.kind, r.result.as_str()) {
            (Kind::Update, "started" | "launched") => Some(("failed", true, None)), // the update script said so already
            // done: the installed copy got as far as its first start, then failed its check and was rolled back
            (_, "started" | "launched" | "done") => Some(("failed", false, Some(Phase::Failed))),
            (_, "failed") if !r.shown => Some(("failed", false, Some(Phase::Failed))),
            _ => None,
        };
    }
    if r.version != version.to_string() { return None }
    // done yet still unzipped and not forwarded: the installed copy was rolled back, said once instead of a loop
    if r.result == "done" {
        return (!installed && !forwarded && same(&r.exe, me) && r.kind != Kind::Update).then_some(("failed", false, Some(Phase::Failed)));
    }
    if installed {
        // the installer moved this copy here: Update complete, once
        return (r.result == "launched" && moved.is_some_and(|m| same(m, &r.exe))).then_some(("done", true, Some(Phase::Complete)));
    }
    if !same(&r.exe, me) { return None }
    match r.result.as_str() {
        "started" => Some(("failed", false, Some(Phase::Failed))), // cut off before the installer: said once
        "failed" if !r.shown => Some(("failed", false, Some(Phase::Failed))),
        "launched" if forwarded => Some(("failed", true, None)), // installed, only its first start went missing
        // the installer's script was stopped before it could say why (an antivirus): the card says it once
        "launched" => Some(("failed", false, Some(Phase::Failed))),
        _ => None,
    }
}

/// Refuses other updates and repairs while the move runs: they share its download folder.
pub fn idle() -> Result<(), String> {
    match phase() {
        Some(Phase::Waiting | Phase::Downloading | Phase::Ready | Phase::Restarting) => Err("repakxtra is finishing its update. Try again after it restarts.".into()),
        _ => Ok(()),
    }
}

/// The window hides instead of closing while the move runs, and the move goes on.
pub fn keeps_running() -> bool { idle().is_err() }

/// setup(): the captured move, else this start's install or update, which the Settings update switch never stops.
pub fn start(app: tauri::AppHandle) {
    let _ = APP.set(app.clone());
    let script = *SCRIPT.lock().unwrap();
    if script.is_none() && (!owns_updates() || SKIP.load(Ordering::SeqCst) || phase().is_some()) { return }
    // taken here, before the page can ask: check_for_updates waits on it, so the page never downloads beside this
    let deciding = DECIDING.try_lock().ok();
    tauri::async_runtime::spawn(async move {
        let done = match script { Some(s) => run(&app, s).await, None => begin(&app).await };
        drop(deciding); // before fail(): the page that reloads after it checks as usual
        if let Err(e) = done { fail(&app, &e) }
    });
}

static DECIDING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// check_for_updates: None while this start's own update owns the download folder, or replaced the page that asked.
pub async fn owns_the_check() -> bool {
    if GAVE_UP.load(Ordering::SeqCst) { return true }
    if DECIDING.try_lock().is_err() {
        let _ = DECIDING.lock().await;
        return REPLACED.load(Ordering::SeqCst) || keeps_running();
    }
    keeps_running()
}

/// the update at start gave up (a stuck mod change, or a target it must not install over): no other update runs until the next start
static GAVE_UP: AtomicBool = AtomicBool::new(false);

/// the screen replaced the page for a download: a check that page started has no one left to answer
static REPLACED: AtomicBool = AtomicBool::new(false);

async fn begin(app: &tauri::AppHandle) -> Result<(), String> {
    let script = ENDING.lock().unwrap().take();
    // still running, it may yet empty the folder a download goes to: the next start tries again
    if let Some(s) = script { ended(s).await.inspect_err(|_| GAVE_UP.store(true, Ordering::SeqCst))? }
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let own = semver::Version::parse(crate::xtra_update::version()).map_err(|e| e.to_string())?;
    let installed = installed_here(me.parent().ok_or("No folder")?);
    let list = match crate::xtra_update::releases().await {
        Ok(l) => l,
        Err(e) => { crate::ui_log::info("Update", format!("No update check at start: {e}")); return Ok(()) }
    };
    let Some((kind, target)) = plan(installed, &own, crate::xtra_update::newest_version(&list).as_ref()) else { return Ok(()) };
    *KIND.lock().unwrap() = (kind, target.to_string());
    check_target(&target).inspect_err(|_| GAVE_UP.store(true, Ordering::SeqCst))?;
    let (url, name) = crate::xtra_update::exact_setup(&list, &target).ok_or("This release has no signed installer")?;
    crate::ui_log::info("Update", format!("{} v{target}", if kind == Kind::Install { "Installing repakxtra" } else { "Updating to" }));
    download(app, url, name).await
}

async fn run(app: &tauri::AppHandle, (pid, started): (u32, u64)) -> Result<(), String> {
    // the old updater keeps its backups until this window loads, then deletes its folder, where the installer goes
    ended((pid, started)).await?;
    let version = semver::Version::parse(crate::xtra_update::version()).map_err(|e| e.to_string())?;
    check_target(&version)?;
    let list = crate::xtra_update::releases().await?;
    let (url, name) = crate::xtra_update::exact_setup(&list, &version).ok_or("This release has no signed installer")?;
    download(app, url, name).await
}

static ENDING: Mutex<Option<(u32, u64)>> = Mutex::new(None);

/// Waits for the update script (id, start time) that started this copy.
async fn ended((pid, started): (u32, u64)) -> Result<(), String> {
    let script = tauri::async_runtime::spawn_blocking(move || {
        let s = processes();
        if let Some(p) = s.process(sysinfo::Pid::from_u32(pid)).filter(|p| p.start_time().abs_diff(started) <= 2) { p.wait() }
    });
    tokio::time::timeout(Duration::from_secs(180), script).await.map_err(|_| "The previous update did not finish in time")?.map_err(|e| e.to_string())
}

async fn download(app: &tauri::AppHandle, url: String, name: String) -> Result<(), String> {
    REPLACED.store(true, Ordering::SeqCst);
    set(Phase::Downloading, None);
    let window = app.get_webview_window("main").ok_or("No window")?;
    let path = crate::xtra_update::DOWNLOADS.run(crate::fetch_update(url, name, Some(false), None, window.as_ref().window())).await?;
    *INSTALLER.lock().unwrap() = Some(PathBuf::from(path));
    // a VFX fix or mod change that began before the screen showed finishes first, and none starts before the restart. A stuck one gives up until the next start
    let waited = tokio::time::timeout(Duration::from_secs(120), async {
        loop {
            if crate::xtra_vfx::xtra_vfx_lock().is_none() {
                if let Ok(g) = crate::xtra_mutation::alone("it") { *QUIET.lock().unwrap() = Some(g); break }
            }
            tokio::time::sleep(Duration::from_secs(1)).await
        }
    });
    waited.await.map_err(|_| { GAVE_UP.store(true, Ordering::SeqCst); "A mod change was still running after 2 minutes" })?;
    let at = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(0)) + 5000;
    set(Phase::Ready, Some(at));
    tokio::time::sleep(Duration::from_secs(5)).await;
    restart(app)
}

/// Never over a newer install or another edition's folder. The same version again is a reinstall.
fn check_target(version: &semver::Version) -> Result<(), String> {
    let dir = crate::xtra_updater::install_dir().ok_or("No folder for installed apps")?;
    let edition = std::fs::read_to_string(dir.join("edition.json")).ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(t.trim_start_matches('\u{feff}')).ok())
        .and_then(|v| v["edition"].as_str().map(str::to_string));
    if edition.is_some_and(|e| e != crate::xtra_edition::NAME) { return Err("Another edition is installed in the install folder".into()) }
    if crate::xtra_updater::installed_version().is_some_and(|v| v > *version) { return Err("A newer version is already installed".into()) }
    Ok(())
}

/// Starts the installer and closes this copy, once, from the timer or Restart now.
fn restart(app: &tauri::AppHandle) -> Result<(), String> {
    if phase() != Some(Phase::Ready) || LAUNCHED.swap(true, Ordering::SeqCst) { return Ok(()) }
    set(Phase::Restarting, None);
    let installer = INSTALLER.lock().unwrap().clone().ok_or("No installer")?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = exe.parent().ok_or("No folder")?;
    let (kind, version) = KIND.lock().unwrap().clone();
    if kind == Kind::Move { set_result("launched", false) } else {
        // before the installer: when it fails and reopens this copy, that start says so once instead of trying again
        write_record(&record_path(), &Record { version, exe: exe.clone(), result: "launched".into(), shown: false, kind })?;
    }
    if kind == Kind::Update { crate::xtra_updater::launch_installer(&installer, dir, &exe)? } else { crate::xtra_updater::launch_move_installer(&installer, dir, &exe)? }
    app.exit(0);
    Ok(())
}

static QUIET: Mutex<Option<crate::xtra_mutation::Held<tokio::sync::OwnedRwLockWriteGuard<()>>>> = Mutex::new(None);

fn fail(app: &tauri::AppHandle, e: &str) {
    QUIET.lock().unwrap().take(); // the app stays open: mod changes work again
    if KIND.lock().unwrap().0 != Kind::Move {
        // offline, or a download that broke off: the app opens as usual and the next start tries again
        crate::ui_log::warn("Update", format!("The update at start did not finish: {e}"));
        if LAUNCHED.load(Ordering::SeqCst) { set_result("failed", true) }
        publish(None);
        end_if_closed(app);
        return;
    }
    crate::ui_log::warn("Update", format!("repakxtra stayed in its current folder: {e}"));
    set_result("failed", false);
    set(Phase::Failed, None);
    // read after Failed: a close from here on closes for real (main_tauri.rs), one before has hidden the window
    end_if_closed(app); // closed during the move: the next start says it once
}

/// the window starts hidden, so only a close during the work says the player left
static CLOSED: AtomicBool = AtomicBool::new(false);

/// main_tauri.rs: a close hid the window while the work went on (true), or a second start showed it again (false).
pub fn closed(hidden: bool) { CLOSED.store(hidden, Ordering::SeqCst) }

/// the close the player asked for, now through the usual close, which lets a mod change finish first
fn end_if_closed(app: &tauri::AppHandle) {
    if !CLOSED.load(Ordering::SeqCst) { return }
    match app.get_webview_window("main") { Some(w) => { let _ = w.close(); } None => app.exit(0) }
}

#[tauri::command]
pub fn xtra_zip_move_status() -> Option<Status> { STATUS.lock().unwrap().clone() }

#[tauri::command]
pub fn xtra_zip_move_restart(app: tauri::AppHandle) -> Result<(), String> {
    restart(&app).inspect_err(|e| fail(&app, e))
}

/// Continue on Update complete or the failure card: said once.
#[tauri::command]
pub fn xtra_zip_move_dismiss() {
    let status = STATUS.lock().unwrap();
    match status.as_ref().map(|s| s.phase) {
        Some(Phase::Failed) => set_result("failed", true),
        Some(Phase::Complete) => (),
        _ => return,
    }
    drop(status);
    publish(None);
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Case { dir: tempfile::TempDir, me: PathBuf, update: PathBuf, version: semver::Version }

    fn case() -> Case {
        let dir = tempfile::tempdir().unwrap();
        let (app, update) = (dir.path().join("Downloads").join("repakxtra"), dir.path().join("repakxtra_update"));
        for d in [&app, &update] { std::fs::create_dir_all(d).unwrap() }
        let me = app.join("repakxtra.exe");
        std::fs::write(&me, b"exe").unwrap();
        Case { dir, me, update, version: semver::Version::new(1, 0, 3) }
    }

    fn launch(c: &Case) -> Launch {
        Launch {
            check: Some("1".into()), only: Some(String::new()),
            zip: Some(c.update.join(crate::xtra_edition::asset_name(&c.version))), temp: Some(c.update.clone()),
            app: c.me.parent().map(Path::to_path_buf), exe: Some(c.me.clone()),
        }
    }

    fn facts<'a>(c: &'a Case) -> Facts<'a> {
        let state = serde_json::json!({"pid": 4242, "started": 1000, "phase": "copied", "app": c.me.parent().unwrap()});
        Facts { me: &c.me, version: &c.version, update_dir: &c.update, state: Some(state), parent: Some((4242, 1001)), installed: false, record: None }
    }

    #[test]
    fn only_a_full_zip_update_the_old_updater_is_checking_moves() {
        let c = case();
        assert_eq!(eligible(&launch(&c), &facts(&c)), Some((4242, 1000)));
        let refused = |change: &dyn Fn(&mut Launch, &mut Facts), why: &str| {
            let (mut l, mut f) = (launch(&c), facts(&c));
            change(&mut l, &mut f);
            assert_eq!(eligible(&l, &f), None, "{why}");
        };
        refused(&|l, _| *l = Launch::default(), "an ordinary start or a hand-extracted zip");
        refused(&|l, _| l.only = Some("data\\x.json".into()), "a repair");
        refused(&|l, _| l.check = None, "not checked by the old updater");
        refused(&|l, _| l.zip = Some(c.update.join("repak-xtra-standard-v1.0.2-windows.zip")), "a zip of another version");
        refused(&|l, _| l.zip = Some(c.dir.path().join(crate::xtra_edition::asset_name(&c.version))), "a zip outside the update folder");
        refused(&|l, _| l.exe = Some(c.dir.path().join("other.exe")), "the update was for another exe");
        refused(&|l, _| l.app = Some(c.dir.path().to_path_buf()), "the update was for another folder");
        refused(&|_, f| f.state = None, "the old updater already cleaned up");
        refused(&|_, f| f.state.as_mut().unwrap()["phase"] = "restoring".into(), "a rollback");
        refused(&|_, f| f.state.as_mut().unwrap()["app"] = "C:\\elsewhere".into(), "another copy's update");
        refused(&|_, f| f.parent = Some((999, 1000)), "not started by that updater");
        refused(&|_, f| f.parent = Some((4242, 5000)), "a reused process id");
        refused(&|_, f| f.installed = true, "an installed copy");
        refused(&|_, f| f.record = Some(Record { version: "1.0.3".into(), exe: c.me.clone(), result: "failed".into(), shown: true, kind: Kind::Move }), "tried before");
        let (l, mut f) = (launch(&c), facts(&c));
        f.record = Some(Record { version: "1.0.2".into(), exe: c.me.clone(), result: "done".into(), shown: true, kind: Kind::Move });
        assert!(eligible(&l, &f).is_some(), "an attempt for an older version does not count");
    }

    #[test]
    fn a_past_attempt_is_said_once_and_never_retried() {
        let c = case();
        let installed = c.dir.path().join("Programs").join("repakxtra").join("repakxtra.exe");
        let r = |result: &str, shown: bool| Record { version: "1.0.3".into(), exe: c.me.clone(), result: result.into(), shown, kind: Kind::Move };
        let v = &c.version;
        assert_eq!(after(&r("started", false), &c.me, v, false, None, false), Some(("failed", false, Some(Phase::Failed))), "cut off: said at the next start");
        assert_eq!(after(&r("failed", false), &c.me, v, false, None, false), Some(("failed", false, Some(Phase::Failed))), "closed before it failed");
        assert_eq!(after(&r("failed", true), &c.me, v, false, None, false), None, "said already");
        assert_eq!(after(&r("launched", false), &c.me, v, false, None, false), Some(("failed", false, Some(Phase::Failed))), "the installer script was stopped or reopened this copy: said once");
        assert_eq!(after(&r("launched", false), &c.me, v, false, None, true), Some(("failed", true, None)), "installed: this old copy forwards to it");
        assert_eq!(after(&r("launched", false), &installed, v, true, Some(&c.me), false), Some(("done", true, Some(Phase::Complete))));
        assert_eq!(after(&r("launched", false), &installed, v, true, None, false), None, "an installed copy started by hand");
        assert_eq!(after(&r("failed", true), &installed, v, true, Some(&c.me), false), None, "only the installer this move started says complete");
        assert_eq!(after(&r("done", true), &installed, v, true, Some(&c.me), false), None, "Update complete only once");
        let old = Record { version: "1.0.2".into(), ..r("started", false) };
        assert_eq!(after(&old, &c.me, v, false, None, false), None, "another version's attempt");
    }

    #[test]
    fn every_copy_ends_up_installed_and_current() {
        let (own, newer) = (semver::Version::new(1, 2, 1), semver::Version::new(1, 2, 2));
        assert_eq!(plan(false, &own, Some(&newer)), Some((Kind::Install, newer.clone())), "an unzipped copy installs the newest release");
        assert_eq!(plan(false, &own, Some(&own)), Some((Kind::Install, own.clone())), "or its own version when it is the newest");
        assert_eq!(plan(false, &own, None), Some((Kind::Install, own.clone())), "a listing without this edition still installs itself");
        assert_eq!(plan(true, &own, Some(&newer)), Some((Kind::Update, newer.clone())), "an installed copy updates");
        assert_eq!(plan(true, &own, Some(&own)), None, "an installed copy that is current stays");
        assert_eq!(plan(true, &newer, Some(&own)), None, "never back to an older release");
    }

    #[test]
    fn a_failed_update_at_start_waits_for_the_next_start() {
        let c = case();
        let r = |kind: Kind, result: &str, shown: bool| Record { version: "1.0.4".into(), exe: c.me.clone(), result: result.into(), shown, kind };
        let v = &c.version; // 1.0.3, still running after an update to 1.0.4 came back
        assert_eq!(after(&r(Kind::Update, "launched", false), &c.me, v, true, None, false), Some(("failed", true, None)), "the update script already said so");
        assert_eq!(after(&r(Kind::Install, "launched", false), &c.me, v, false, None, false), Some(("failed", false, Some(Phase::Failed))), "an install says it on its card");
        assert_eq!(after(&r(Kind::Install, "failed", true), &c.me, v, false, None, false), None, "said already: this start tries again");
        assert_eq!(after(&r(Kind::Install, "done", true), &c.me, v, false, None, false), Some(("failed", false, Some(Phase::Failed))), "the newer install started, then was rolled back");
        let own = Record { version: "1.0.3".into(), ..r(Kind::Install, "done", true) };
        assert_eq!(after(&own, &c.me, v, false, None, false), Some(("failed", false, Some(Phase::Failed))), "the same for an install of its own version: said once, never at once again");
        assert_eq!(after(&own, &c.me, v, false, None, true), None, "forwarded to the installed copy: the install stuck");
        assert_eq!(after(&r(Kind::Install, "done", true), &c.me, v, false, None, true), None, "the same for a newer version");
        let other = Record { exe: c.dir.path().join("other.exe"), ..r(Kind::Update, "launched", false) };
        assert_eq!(after(&other, &c.me, v, true, None, false), None, "another copy's update");
    }

    #[test]
    fn the_record_is_written_whole() {
        let c = case();
        let path = c.dir.path().join("data").join(RECORD);
        let r = Record { version: "1.0.3".into(), exe: c.me.clone(), result: "started".into(), shown: false, kind: Kind::Move };
        write_record(&path, &r).unwrap();
        assert_eq!(read_record(&path), Some(r));
        std::fs::write(&path, "{\"version\":").unwrap();
        assert_eq!(read_record(&path), None);
    }
}
