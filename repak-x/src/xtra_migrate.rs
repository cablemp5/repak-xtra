//! repakxtra: the move from a zip copy to the installed one. The update (xtra_updater.rs RUN_INSTALLER) installs the app
//! and starts the installed copy with REPAKXTRA_MOVED_FROM set to the old exe. Once that copy's window has loaded as the
//! right edition (xtra_started_ok), it points the shortcuts that opened the old exe at itself, makes a Start menu entry
//! when it has none, and leaves the old folder a note (MOVED.txt) and repakxtra-moved-to.json. A later start of the old exe opens the
//! installed copy instead (moved_to). The old folder is kept: a later release deletes it.

use std::path::{Path, PathBuf};

pub const MOVED_FROM: &str = "REPAKXTRA_MOVED_FROM";
const MARK: &str = "repakxtra-moved-to.json"; // its own name: a flat zip's folder (Downloads) may hold a moved.json

fn same_path(a: &Path, b: &Path) -> bool {
    matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

fn long_path(p: &Path) -> PathBuf {
    match std::fs::canonicalize(p) {
        Ok(c) => {
            let s = c.to_string_lossy();
            PathBuf::from(s.strip_prefix(r"\\?\").unwrap_or(&s))
        }
        Err(_) => p.to_path_buf(),
    }
}

fn edition_of(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join("edition.json")).ok()?;
    let v: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    v["edition"].as_str().map(str::to_string)
}

/// At start, in a folder the app moved away from: the installed exe to open instead, while it is still there.
pub fn moved_to() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    moved_to_in(exe.parent()?, &exe)
}

fn moved_to_in(dir: &Path, me: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(dir.join(MARK)).ok()?;
    let v: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    if v["edition"].as_str()? != crate::xtra_edition::NAME { return None }
    let to = PathBuf::from(v["exe"].as_str()?);
    (to.is_file() && !same_path(&to, me) && edition_of(to.parent()?).as_deref() == Some(crate::xtra_edition::NAME)).then_some(to)
}

/// Points every shortcut whose target is RX_OLD at RX_NEW (the desktop, the Start menu with its folders, and taskbar
/// pins), then makes RX_MENU when it is missing. Paths only through the environment, as xtra_shortcut.rs does. Prints
/// how many it moved.
const MOVE_SHORTCUTS: &str = r#"
$ErrorActionPreference = 'Stop'
$shell = New-Object -ComObject WScript.Shell
$old = [IO.Path]::GetFullPath($env:RX_OLD); $new = $env:RX_NEW
function Point($s) { $s.TargetPath = $new; $s.WorkingDirectory = Split-Path $new; $s.IconLocation = "$new,0"; $s.Save() }
$moved = 0
foreach ($place in @(@($env:RX_DESKTOP, $false), @($env:RX_PROGRAMS, $true), @($env:RX_TASKBAR, $false))) {
    if (-not $place[0] -or -not (Test-Path -LiteralPath $place[0])) { continue }
    foreach ($f in @(Get-ChildItem -LiteralPath $place[0] -Filter '*.lnk' -File -Recurse:$place[1] -ErrorAction SilentlyContinue)) {
        try {
            $s = $shell.CreateShortcut($f.FullName)
            if ($s.TargetPath -and [IO.Path]::GetFullPath($s.TargetPath) -ieq $old) { Point $s; $moved++ }
        } catch { }
    }
}
if ($env:RX_MENU -and -not (Test-Path -LiteralPath $env:RX_MENU)) { Point ($shell.CreateShortcut($env:RX_MENU)) }
"$moved"
"#;

/// Called once the window has loaded: finishes a move the update started (see the module notes). Once per move.
/// `accepted`: waits until the update's script has kept this install (xtra_updater.rs started_ok_in).
pub fn after_start(accepted: impl FnOnce() -> bool + Send + 'static) {
    let Some(old) = std::env::var_os(MOVED_FROM).map(PathBuf::from) else { return };
    std::env::remove_var(MOVED_FROM); // never handed on to what this copy starts
    let Ok(exe) = std::env::current_exe() else { return };
    std::thread::spawn(move || match if accepted() { finish_move(&old, &exe, &Places::of_user()) } else { Err("the update did not keep this copy".into()) } {
        Ok(said) => crate::ui_log::success("Update", said),
        Err(e) => crate::ui_log::warn("Update", format!("The old copy's shortcuts were not moved: {e}")),
    });
}

/// Where this user's shortcuts live.
struct Places { desktop: Option<PathBuf>, programs: Option<PathBuf>, taskbar: Option<PathBuf> }

impl Places {
    fn of_user() -> Self {
        let roaming = dirs::data_dir();
        Places {
            desktop: dirs::desktop_dir(),
            programs: roaming.as_ref().map(|d| d.join(r"Microsoft\Windows\Start Menu\Programs")),
            taskbar: roaming.map(|d| d.join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar")),
        }
    }
}

fn finish_move(old_exe: &Path, exe: &Path, places: &Places) -> Result<String, String> {
    let (old_dir, dir) = (old_exe.parent().ok_or("no old folder")?, exe.parent().ok_or("no folder")?);
    // only another copy of this edition, never this folder
    if same_path(old_dir, dir) { return Err("the old copy is this one".into()) }
    if edition_of(old_dir).as_deref() != Some(crate::xtra_edition::NAME) { return Err("the old folder is not this edition's".into()) }
    let name = crate::xtra_edition::APP_NAME;
    let (old_long, new_long) = (long_path(old_exe), long_path(exe));
    let mut cmd = std::process::Command::new("powershell");
    cmd.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", MOVE_SHORTCUTS])
        .env_remove("PSModulePath")
        .env("RX_OLD", &old_long)
        .env("RX_NEW", &new_long)
        .env("RX_DESKTOP", places.desktop.clone().unwrap_or_default())
        .env("RX_PROGRAMS", places.programs.clone().unwrap_or_default())
        .env("RX_TASKBAR", places.taskbar.clone().unwrap_or_default())
        .env("RX_MENU", places.programs.as_ref().map(|p| p.join(format!("{name}.lnk"))).unwrap_or_default());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    let out = cmd.output().map_err(|e| format!("PowerShell did not start: {e}"))?;
    let moved = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).lines().find(|l| !l.trim().is_empty()).unwrap_or("PowerShell failed").trim().to_string());
    }
    // the old exe opens this copy from now on (moved_to), and the note says where the app went
    let mark = serde_json::json!({ "edition": crate::xtra_edition::NAME, "exe": exe });
    match std::fs::OpenOptions::new().write(true).create_new(true).open(old_dir.join(MARK)) {
        Ok(mut f) => std::io::Write::write_all(&mut f, mark.to_string().as_bytes()).map_err(|e| e.to_string())?,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists
            && moved_to_in(old_dir, old_exe).is_some_and(|p| same_path(&p, exe)) => (),
        Err(e) => return Err(format!("Kept the existing files in {} ({e})", old_dir.display())),
    }
    let note = format!("{name} has moved to:\r\n{}\r\n\r\nYour settings, loadouts, and mods stay where they were. Your shortcuts now open the new copy, \
        and so does the {name} exe in this folder.\r\n", dir.display());
    // never over a file of the user's with this name
    if let Ok(mut f) = std::fs::OpenOptions::new().write(true).create_new(true).open(old_dir.join("MOVED.txt")) {
        let _ = std::io::Write::write_all(&mut f, note.as_bytes());
    }
    Ok(format!("Moved to {}: {moved} shortcuts now open it", dir.display()))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::fs;

    fn lnk(path: &Path, target: &Path) {
        let ok = crate::hidden_command("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", "$s = (New-Object -ComObject WScript.Shell).CreateShortcut($env:L); $s.TargetPath = $env:T; $s.Save()"])
            .env_remove("PSModulePath").env("L", path).env("T", target).status().unwrap().success();
        assert!(ok);
    }

    fn target_of(path: &Path) -> String {
        let out = crate::hidden_command("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", "(New-Object -ComObject WScript.Shell).CreateShortcut($env:L).TargetPath"])
            .env_remove("PSModulePath").env("L", path).output().unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    #[test]
    fn a_move_points_only_the_old_copys_shortcuts_at_the_new_one_and_leaves_a_note() {
        let r = std::env::temp_dir().join(format!("repakxtra-migrate-{}", std::process::id()));
        let _ = fs::remove_dir_all(&r);
        let (old, new, other) = (r.join("old"), r.join("Programs").join("repakxtra"), r.join("other"));
        let (desk, menu, bar) = (r.join("Desktop"), r.join("Start").join("Programs"), r.join("TaskBar"));
        for d in [&old, &new, &other, &desk, &menu.join("Games"), &bar] { fs::create_dir_all(d).unwrap() }
        let edition = format!("{{\"edition\":\"{}\"}}", crate::xtra_edition::NAME);
        for d in [&old, &new] { fs::write(d.join("edition.json"), &edition).unwrap() }
        let (old_exe, new_exe, other_exe) = (old.join("repakxtra.exe"), new.join("repakxtra.exe"), other.join("repakxtra.exe"));
        for e in [&old_exe, &new_exe, &other_exe] { fs::write(e, b"exe").unwrap() }
        lnk(&desk.join("repakxtra.lnk"), &old_exe);
        lnk(&desk.join("mine.lnk"), &other_exe); // another copy's shortcut: never touched
        lnk(&menu.join("Games").join("rx.lnk"), &old_exe);
        lnk(&bar.join("repakxtra.lnk"), &old_exe);
        let places = Places { desktop: Some(desk.clone()), programs: Some(menu.clone()), taskbar: Some(bar.clone()) };
        let said = finish_move(&old_exe, &new_exe, &places).unwrap();
        assert!(said.contains("3 shortcuts"), "{said}");
        for l in [desk.join("repakxtra.lnk"), menu.join("Games").join("rx.lnk"), bar.join("repakxtra.lnk")] {
            assert!(same_path(Path::new(&target_of(&l)), &new_exe), "{}", l.display());
        }
        assert!(same_path(Path::new(&target_of(&desk.join("mine.lnk"))), &other_exe));
        let menu_entry = menu.join(format!("{}.lnk", crate::xtra_edition::APP_NAME));
        assert!(same_path(Path::new(&target_of(&menu_entry)), &new_exe), "a Start menu entry for the installed copy");
        assert!(old.join("MOVED.txt").is_file() && old_exe.is_file(), "the old folder is kept, with its note");
        // the old exe now opens the installed copy, and the installed copy never opens itself
        assert!(moved_to_in(&old, &old_exe).is_some_and(|p| same_path(&p, &new_exe)));
        assert_eq!(moved_to_in(&new, &new_exe), None);
        // another edition's folder, or this folder, is never treated as the old copy
        fs::write(other.join("edition.json"), "{\"edition\":\"another\"}").unwrap();
        assert!(finish_move(&other_exe, &new_exe, &places).is_err());
        assert!(finish_move(&new_exe, &new_exe, &places).is_err());
        let _ = fs::remove_dir_all(&r);
    }

    #[test]
    fn a_move_never_replaces_a_file_of_the_same_name_in_the_old_folder() {
        let r = std::env::temp_dir().join(format!("repakxtra-migrate-own-{}", std::process::id()));
        let _ = fs::remove_dir_all(&r);
        let (old, new) = (r.join("Downloads"), r.join("Programs").join("repakxtra"));
        for d in [&old, &new] { fs::create_dir_all(d).unwrap() }
        let edition = format!("{{\"edition\":\"{}\"}}", crate::xtra_edition::NAME);
        for d in [&old, &new] { fs::write(d.join("edition.json"), &edition).unwrap() }
        let (old_exe, new_exe) = (old.join("repakxtra.exe"), new.join("repakxtra.exe"));
        for e in [&old_exe, &new_exe] { fs::write(e, b"exe").unwrap() }
        // a flat zip unpacked into a folder that already holds the user's own files of these names
        for f in ["MOVED.txt", "moved.json"] { fs::write(old.join(f), "mine").unwrap() }
        finish_move(&old_exe, &new_exe, &Places { desktop: None, programs: None, taskbar: None }).unwrap();
        for f in ["MOVED.txt", "moved.json"] { assert_eq!(fs::read_to_string(old.join(f)).unwrap(), "mine", "{f}") }
        assert!(moved_to_in(&old, &old_exe).is_some_and(|p| same_path(&p, &new_exe)));
        fs::write(old.join(MARK), "mine").unwrap();
        assert!(finish_move(&old_exe, &new_exe, &Places { desktop: None, programs: None, taskbar: None }).is_err());
        assert_eq!(fs::read_to_string(old.join(MARK)).unwrap(), "mine");
        let _ = fs::remove_dir_all(&r);
    }
}
