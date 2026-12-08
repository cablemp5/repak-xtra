//! repakxtra: a desktop shortcut to the running repakxtra (the first-launch setup and Settings > General). Made with
//! Windows' own WScript.Shell through PowerShell, so no new crates. The paths reach the fixed script as environment
//! variables, never as script text (an apostrophe in a folder name cannot break or change it). The shortcut is written
//! to a temp file first and then put on the desktop only under a name nobody holds: an existing repakxtra.lnk (one that
//! points somewhere on purpose, like a build folder's junction) is never replaced, even by a racing writer.

use serde::Serialize;
use std::io::Write;
use std::path::{Path, PathBuf};

fn is_test_build() -> bool {
    option_env!("REPAKXTRA_BUILD") == Some("test")
}

fn shortcut_name() -> &'static str {
    shortcut_name_for(is_test_build())
}

fn shortcut_name_for(test: bool) -> &'static str {
    if test { "repakxtratest.lnk" } else { "repakxtra.lnk" }
}
const SCRIPT: &str = "$s = (New-Object -ComObject WScript.Shell).CreateShortcut($env:RX_LNK); $s.TargetPath = $env:RX_EXE; \
    $s.WorkingDirectory = $env:RX_DIR; $s.IconLocation = $env:RX_EXE + ',0'; $s.Description = $env:RX_NAME; $s.Save()";

/// The desktop (Windows' known folder, so a desktop moved to OneDrive is found too) and the shortcut on it.
fn shortcut() -> Option<PathBuf> {
    dirs::desktop_dir().map(|d| d.join(shortcut_name()))
}

/// The product name build.ps1 gives this copy's setup (its `$product`: the app's name, "<app> test" for a test setup),
/// so the `<product>.lnk` the setup's finish page makes. Never the app's package info: that is tauri.conf.json's
/// productName, compiled in before build.ps1 writes the installer's own product name.
fn setup_shortcut_name(test: bool) -> String {
    let app = crate::xtra_edition::APP_NAME;
    if test { format!("{app} test.lnk") } else { format!("{app}.lnk") }
}

/// What the desktop holds for this copy. `Taken`: a link with this copy's own name exists but opens something else
/// (another copy, or a target that is gone), so shortcut_create cannot make one and the UI says so instead.
#[derive(Serialize, Debug, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Desktop {
    Here,
    None,
    Taken,
}

/// Whether the desktop holds a shortcut to this copy: its own name when it opens this exe, or for an installed copy
/// (setup's uninstall.exe beside the exe) the setup's `<product>.lnk` when it opens this exe. A link whose target cannot
/// be read counts, so a shortcut the check cannot see into never brings back a Create button. An own-name link that
/// opens something else, with no other link to this copy, is `Taken`.
fn on_desktop(desktop: &Path, test: bool, exe: Option<&Path>, target_of: impl Fn(&Path) -> Option<PathBuf>) -> Desktop {
    let own = desktop.join(shortcut_name_for(test));
    let opens = |target: PathBuf, exe: &Path| std::fs::canonicalize(target).is_ok_and(|t| std::fs::canonicalize(exe).is_ok_and(|e| e == t));
    let mut found = Desktop::None;
    if own.exists() {
        let elsewhere = exe.is_some_and(|exe| target_of(&own).is_some_and(|t| !opens(t, exe)));
        if !elsewhere {
            return Desktop::Here;
        }
        found = Desktop::Taken;
    }
    let Some(exe) = exe else { return found };
    let installed = exe.parent().is_some_and(|d| d.join("uninstall.exe").is_file());
    let setup = desktop.join(setup_shortcut_name(test));
    if !installed || setup == own || !setup.exists() {
        return found;
    }
    match target_of(&setup) {
        Some(target) => if opens(target, exe) { Desktop::Here } else { found },
        None => Desktop::Here,
    }
}

/// The target of a .lnk, read with WScript.Shell as xtra_migrate.rs does (the path only through the environment).
/// Windows PowerShell writes redirected output in the OEM code page, so the script asks for UTF-8 first (5.1 writes no
/// BOM then, one is trimmed anyway): a folder named Café must come back as Café.
fn lnk_target(lnk: &Path) -> Option<PathBuf> {
    let out = crate::hidden_command("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            "[Console]::OutputEncoding = [Text.Encoding]::UTF8; (New-Object -ComObject WScript.Shell).CreateShortcut($env:RX_LNK).TargetPath",
        ])
        .env_remove("PSModulePath")
        .env("RX_LNK", lnk)
        .output()
        .ok()?;
    let said = String::from_utf8_lossy(&out.stdout).trim_start_matches('\u{feff}').trim().to_string();
    (out.status.success() && !said.is_empty()).then(|| PathBuf::from(said))
}

#[derive(Serialize)]
pub struct ShortcutStatus {
    state: Desktop,
    /// The own link's name without .lnk, for the UI's note on a `Taken` name
    name: &'static str,
}

#[tauri::command(async)]
pub fn shortcut_status() -> ShortcutStatus {
    let exe = std::env::current_exe().ok();
    let state = dirs::desktop_dir().map_or(Desktop::None, |d| on_desktop(&d, is_test_build(), exe.as_deref(), lnk_target));
    ShortcutStatus { state, name: shortcut_name().trim_end_matches(".lnk") }
}

/// Puts repakxtra.lnk on the desktop, pointing at this repakxtra.exe (its icon, its folder as the start folder).
#[tauri::command]
pub async fn shortcut_create() -> Result<(), String> {
    let lnk = shortcut().ok_or("Windows did not say where the desktop is.")?;
    if lnk.exists() {
        // shortcut_status reports this name as taken, so the UI offers no Create: only a race gets here
        return Err(taken_message());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = exe.parent().ok_or("repakxtra's folder is unknown.")?.to_path_buf();
    let temp = std::env::temp_dir().join(format!("repakxtra-{}.lnk", std::process::id()));
    let made = temp.clone();
    let out = tauri::async_runtime::spawn_blocking(move || {
        let mut cmd = std::process::Command::new("powershell");
        cmd.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", SCRIPT])
            .env("RX_LNK", &made)
            .env("RX_EXE", &exe)
            .env("RX_DIR", &dir)
            .env("RX_NAME", crate::xtra_edition::APP_NAME);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
        }
        cmd.output()
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| format!("PowerShell did not start: {e}"))?;
    let bytes = std::fs::read(&temp).map_err(|_| {
        let said = String::from_utf8_lossy(&out.stderr);
        format!("The shortcut was not made. {}", said.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim())
    });
    let _ = std::fs::remove_file(&temp);
    publish(&lnk, &bytes?)?;
    crate::ui_log::success("Shortcut", format!("Made {}", lnk.display()));
    Ok(())
}

/// The one wording for a name a link already holds (shortcut.tsx shows the same sentence for a taken status).
fn taken_message() -> String {
    let name = shortcut_name().trim_end_matches(".lnk");
    format!("A desktop shortcut named {name} already exists and was left as it is. Remove it to make a new one.")
}

/// Writes the shortcut under its name only if nothing holds that name yet (create_new fails on an existing file).
fn publish(lnk: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(lnk).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists { taken_message() } else { e.to_string() }
    })?;
    f.write_all(bytes).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn never_replaces_an_existing_shortcut() {
        let dir = tempfile::tempdir().unwrap();
        let lnk = dir.path().join("repakxtra.lnk");
        super::publish(&lnk, b"first").unwrap();
        assert!(super::publish(&lnk, b"second").is_err());
        assert_eq!(std::fs::read(&lnk).unwrap(), b"first");
    }

    /// A desktop and an installed copy (setup's uninstall.exe beside its exe), as the setup leaves them.
    fn installed_copy() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let (desktop, dir) = (root.path().join("Desktop"), root.path().join("Programs"));
        std::fs::create_dir_all(&desktop).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("repakxtra.exe");
        std::fs::write(&exe, b"exe").unwrap();
        std::fs::write(dir.join("uninstall.exe"), b"exe").unwrap();
        (root, desktop, exe)
    }

    #[test]
    fn an_installed_copy_counts_the_shortcut_its_setup_made() {
        let app = crate::xtra_edition::APP_NAME;
        for (test, setup_lnk) in [(false, format!("{app}.lnk")), (true, format!("{app} test.lnk"))] {
            let (_root, desktop, exe) = installed_copy();
            let to_me = |_: &std::path::Path| Some(exe.clone());
            assert_ne!(super::Desktop::Here, super::on_desktop(&desktop, test, Some(&exe), to_me), "an empty desktop (test {test})");
            // a shortcut named after another app (the bundler template's product) is never this copy's
            std::fs::write(desktop.join("RepakX.lnk"), b"lnk").unwrap();
            assert_ne!(super::Desktop::Here, super::on_desktop(&desktop, test, Some(&exe), to_me), "RepakX.lnk (test {test})");
            // the one build.ps1's setup makes: "repakxtra.lnk" for a stable copy, "repakxtra test.lnk" for a test copy
            std::fs::write(desktop.join(&setup_lnk), b"lnk").unwrap();
            assert_eq!(super::Desktop::Here, super::on_desktop(&desktop, test, Some(&exe), to_me), "{setup_lnk} (test {test})");
        }
        // a zip copy (no setup beside it) never takes the test setup's shortcut for its own
        let (_root, desktop, exe) = installed_copy();
        std::fs::remove_file(exe.parent().unwrap().join("uninstall.exe")).unwrap();
        std::fs::write(desktop.join(format!("{app} test.lnk")), b"lnk").unwrap();
        assert_ne!(super::Desktop::Here, super::on_desktop(&desktop, true, Some(&exe), |_| Some(exe.clone())));
    }

    #[test]
    fn the_setups_shortcut_counts_only_when_it_opens_this_copy() {
        use super::Desktop::{Here, None as Nothing, Taken};
        let (root, desktop, exe) = installed_copy();
        let other = root.path().join("other.exe");
        std::fs::write(&other, b"exe").unwrap();
        let gone = root.path().join("gone.exe");
        let state = |target: &dyn Fn(&std::path::Path) -> Option<std::path::PathBuf>| super::on_desktop(&desktop, true, Some(&exe), target);
        assert_eq!(Nothing, state(&|_| Some(exe.clone())), "no link");
        // the test setup's "<app> test.lnk": counted only when it opens this copy (or cannot be read)
        let setup = desktop.join(format!("{} test.lnk", crate::xtra_edition::APP_NAME));
        std::fs::write(&setup, b"lnk").unwrap();
        assert_eq!(Nothing, state(&|_| Some(other.clone())), "setup link, another copy");
        assert_eq!(Here, state(&|_| None), "setup link, unreadable");
        assert_eq!(Nothing, state(&|_| Some(gone.clone())), "setup link, gone target");
        // the app's own name: this copy's, unless it opens something else (shortcut_create cannot use the name then)
        let own = desktop.join("repakxtratest.lnk");
        std::fs::write(&own, b"lnk").unwrap();
        assert_eq!(Taken, state(&|_| Some(other.clone())), "own name, another copy");
        assert_eq!(Taken, state(&|_| Some(gone.clone())), "own name, gone target");
        assert_eq!(Here, state(&|l| Some(if l == own { exe.clone() } else { other.clone() })), "own name, this copy");
        assert_eq!(Here, state(&|l| if l == own { None } else { Some(other.clone()) }), "own name, unreadable");
        // the own name opening something else, but the setup's link opens this copy
        assert_eq!(Here, state(&|l| Some(if l == own { other.clone() } else { exe.clone() })), "setup link opens this copy");
        // a stable install: the setup's link and the own name are one file, a gone target is taken, not here
        std::fs::remove_file(&own).unwrap();
        std::fs::remove_file(&setup).unwrap();
        std::fs::write(desktop.join("repakxtra.lnk"), b"lnk").unwrap();
        assert_eq!(Taken, super::on_desktop(&desktop, false, Some(&exe), |_| Some(gone.clone())), "stable, gone target");
    }

    #[cfg(windows)]
    #[test]
    fn reads_a_shortcuts_target() {
        let (root, desktop, exe) = installed_copy();
        assert_target_read(&desktop.join("made.lnk"), &exe);
        // a folder name outside ASCII: Windows PowerShell's redirected output must still give back the same path
        // (only characters the ANSI code page holds: WScript.Shell refuses a target outside it)
        let dir = root.path().join("Caf\u{e9}");
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("repakxtra.exe");
        std::fs::write(&exe, b"exe").unwrap();
        assert_target_read(&desktop.join("accented.lnk"), &exe);
    }

    #[cfg(windows)]
    fn assert_target_read(lnk: &std::path::Path, exe: &std::path::Path) {
        let ok = crate::hidden_command("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", super::SCRIPT])
            .env_remove("PSModulePath")
            .env("RX_LNK", lnk)
            .env("RX_EXE", exe)
            .env("RX_DIR", exe.parent().unwrap())
            .env("RX_NAME", "x")
            .status()
            .unwrap()
            .success();
        assert!(ok);
        let target = super::lnk_target(lnk).unwrap();
        assert_eq!(std::fs::canonicalize(&target).ok(), std::fs::canonicalize(exe).ok(), "read {:?}", target);
    }

    #[test]
    fn the_script_reads_paths_only_from_the_environment() {
        assert!(!super::SCRIPT.contains('\''.to_string().repeat(2).as_str()) && super::SCRIPT.contains("$env:RX_LNK"));
    }
}
