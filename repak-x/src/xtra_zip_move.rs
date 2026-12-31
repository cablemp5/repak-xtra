//! repakxtra: a release zip copy the old updater just updated moves itself to the installed app once, anything unsure stays put

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::Manager;

const RECORD: &str = "zip-move.json";
/// The old updater's variables (xtra_updater.rs APPLY_ZIP), never handed on to what this copy starts.
const LAUNCH_VARS: [&str; 7] = ["RX_PID", "RX_ZIP", "RX_TEMP", "RX_APP", "RX_EXE", "RX_CHECK", "RX_ONLY"];

#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase { Waiting, Downloading, Ready, Restarting, Failed, Complete }

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status { phase: Phase, restart_at: Option<u64> }

static STATUS: Mutex<Option<Status>> = Mutex::new(None);
static SCRIPT: Mutex<Option<(u32, u64)>> = Mutex::new(None);
static INSTALLER: Mutex<Option<PathBuf>> = Mutex::new(None);
static LAUNCHED: AtomicBool = AtomicBool::new(false);

#[derive(serde::Serialize, serde::Deserialize, Default, Clone, Debug, PartialEq)]
struct Record { version: String, exe: PathBuf, result: String, #[serde(default)] shown: bool }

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

fn set(phase: Phase, restart_at: Option<u64>) { *STATUS.lock().unwrap() = Some(Status { phase, restart_at }) }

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
    crate::xtra_updater::note_timed_start(launch.check.as_deref());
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
        if let Some(script) = eligible(&launch, &facts) {
            // written before anything else, so this copy never tries twice, even after a crash
            let started = Record { version: version.to_string(), exe: me.clone(), result: "started".into(), shown: false };
            if write_record(&path, &started).is_ok() {
                *SCRIPT.lock().unwrap() = Some(script);
                set(Phase::Waiting, None);
            }
            return;
        }
    }
    let moved = var(crate::xtra_migrate::MOVED_FROM).map(PathBuf::from);
    let forwarded = crate::xtra_migrate::moved_to().is_some();
    if let Some((result, shown, show)) = record.and_then(|r| after(&r, &me, &version, installed, moved.as_deref(), forwarded)) {
        set_result(result, shown);
        if let Some(p) = show { set(p, None) }
    }
}

/// At an ordinary start: what a past attempt still has to say (new result, shown, what to show now).
fn after(r: &Record, me: &Path, version: &semver::Version, installed: bool, moved: Option<&Path>, forwarded: bool) -> Option<(&'static str, bool, Option<Phase>)> {
    if r.version != version.to_string() || r.result == "done" { return None }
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

/// setup(): starts the move this start captured, if any.
pub fn start(app: tauri::AppHandle) {
    let Some(script) = *SCRIPT.lock().unwrap() else { return };
    tauri::async_runtime::spawn(async move {
        if let Err(e) = run(&app, script).await { fail(&app, &e) }
    });
}

async fn run(app: &tauri::AppHandle, (pid, started): (u32, u64)) -> Result<(), String> {
    // the old updater keeps its backups until this window loads, then deletes its folder, where the installer goes
    let script = tauri::async_runtime::spawn_blocking(move || {
        let s = processes();
        if let Some(p) = s.process(sysinfo::Pid::from_u32(pid)).filter(|p| p.start_time().abs_diff(started) <= 2) { p.wait() }
    });
    tokio::time::timeout(Duration::from_secs(180), script).await.map_err(|_| "The previous update did not finish in time")?.map_err(|e| e.to_string())?;
    let version = semver::Version::parse(crate::xtra_update::version()).map_err(|e| e.to_string())?;
    check_target(&version)?;
    let list = crate::xtra_update::releases().await?;
    let (url, name) = crate::xtra_update::exact_setup(&list, &version).ok_or("This release has no signed installer")?;
    set(Phase::Downloading, None);
    let window = app.get_webview_window("main").ok_or("No window")?;
    let path = crate::fetch_update(url, name, Some(false), None, window.as_ref().window()).await?;
    *INSTALLER.lock().unwrap() = Some(PathBuf::from(path));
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
    set_result("launched", false);
    crate::xtra_updater::launch_move_installer(&installer, exe.parent().ok_or("No folder")?, &exe)?;
    app.exit(0);
    Ok(())
}

fn fail(app: &tauri::AppHandle, e: &str) {
    crate::ui_log::warn("Update", format!("repakxtra stayed in its current folder: {e}"));
    set_result("failed", false);
    set(Phase::Failed, None);
    // read after Failed: a close from here on closes for real (main_tauri.rs), one before has hidden the window
    let visible = app.get_webview_window("main").is_some_and(|w| w.is_visible().unwrap_or(false));
    if !visible { app.exit(0) } // closed during the move: the next start says it once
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
    let mut status = STATUS.lock().unwrap();
    match status.as_ref().map(|s| s.phase) {
        Some(Phase::Failed) => set_result("failed", true),
        Some(Phase::Complete) => (),
        _ => return,
    }
    *status = None;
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
        refused(&|_, f| f.record = Some(Record { version: "1.0.3".into(), exe: c.me.clone(), result: "failed".into(), shown: true }), "tried before");
        let (l, mut f) = (launch(&c), facts(&c));
        f.record = Some(Record { version: "1.0.2".into(), exe: c.me.clone(), result: "done".into(), shown: true });
        assert!(eligible(&l, &f).is_some(), "an attempt for an older version does not count");
    }

    #[test]
    fn a_past_attempt_is_said_once_and_never_retried() {
        let c = case();
        let installed = c.dir.path().join("Programs").join("repakxtra").join("repakxtra.exe");
        let r = |result: &str, shown: bool| Record { version: "1.0.3".into(), exe: c.me.clone(), result: result.into(), shown };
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
    fn the_record_is_written_whole() {
        let c = case();
        let path = c.dir.path().join("data").join(RECORD);
        let r = Record { version: "1.0.3".into(), exe: c.me.clone(), result: "started".into(), shown: false };
        write_record(&path, &r).unwrap();
        assert_eq!(read_record(&path), Some(r));
        std::fs::write(&path, "{\"version\":").unwrap();
        assert_eq!(read_record(&path), None);
    }
}
