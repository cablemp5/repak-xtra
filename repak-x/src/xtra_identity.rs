//! repakxtra: its own app identifier, so both apps can run (Tauri's one-copy lock is per identifier); browser storage is copied over once
//! mods stay untouched while Repak X is open, and repakxtra has its own repakxtra:// link scheme and state file

use std::path::Path;

pub const IDENTIFIER: &str = "com.cablemp5.repakxtra";
const OLD: &str = "com.xzantgaming.repakx";
const PARTS: [&str; 2] = ["Local Storage", "IndexedDB"];
const DONE: &str = "repakxtra-carried-over";

#[cfg(windows)]
mod sys {
    #[link(name = "kernel32")]
    extern "system" {
        pub fn OpenMutexW(access: u32, inherit: i32, name: *const u16) -> isize;
        pub fn CloseHandle(handle: isize) -> i32;
        pub fn WaitForSingleObject(handle: isize, ms: u32) -> u32;
        pub fn ReleaseMutex(handle: isize) -> i32;
    }
    #[link(name = "user32")]
    extern "system" {
        pub fn MessageBoxW(hwnd: isize, text: *const u16, caption: *const u16, kind: u32) -> i32;
    }
    pub fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }
}

/// Whether a copy of the app with this identifier is open: its single-instance plugin holds the mutex "<identifier>-sim".
pub fn copy_running(identifier: &str) -> bool {
    #[cfg(windows)]
    unsafe {
        const SYNCHRONIZE: u32 = 0x0010_0000;
        let h = sys::OpenMutexW(SYNCHRONIZE, 0, sys::wide(&format!("{identifier}-sim")).as_ptr());
        if h != 0 {
            sys::CloseHandle(h);
            return true;
        }
    }
    false
}

/// Closes the open copy as its X would. Never by force, it may be busy with a mod: after 10 minutes the start goes to it instead.
#[cfg(windows)]
pub(crate) fn close_open_copy(identifier: &str) {
    if !copy_running(identifier) { return }
    let app = crate::xtra_edition::APP_NAME;
    crate::xtra_updater::with_window(&format!("Updating {app}"), &format!("{app} is still open. Close it to finish the update."), "Waiting for it to close...",
        || ask_to_close(identifier, std::time::Duration::from_secs(600)));
}

#[cfg(windows)]
fn ask_to_close(identifier: &str, most: std::time::Duration) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, FindWindowW, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE};
    unsafe extern "system" fn close(window: windows_sys::Win32::Foundation::HWND, owner: isize) -> i32 {
        let mut pid = 0u32;
        // SAFETY: EnumWindows hands a window handle, and every call here accepts one that has closed meanwhile.
        unsafe {
            GetWindowThreadProcessId(window, &mut pid);
            if pid as isize == owner && IsWindowVisible(window) != 0 { PostMessageW(window, WM_CLOSE, 0, 0); }
        }
        1
    }
    // the single-instance plugin's hidden window, which names the process that holds its mutex
    let (class, name) = (sys::wide(&format!("{identifier}-sic")), sys::wide(&format!("{identifier}-siw")));
    let from = std::time::Instant::now();
    let mut asked = 0;
    while copy_running(identifier) && from.elapsed() < most {
        // asked again for 20 s: a copy still starting has no window yet, and one that asks back is then left alone
        if asked < 10 {
            asked += 1;
            // SAFETY: both names are NUL-terminated and outlive the calls.
            unsafe {
                let mut pid = 0u32;
                GetWindowThreadProcessId(FindWindowW(class.as_ptr(), name.as_ptr()), &mut pid);
                if pid != 0 { EnumWindows(Some(close), pid as isize); }
            }
        }
        wait_for_lock(identifier, 2000);
    }
}

/// Waits until the open copy lets go of its lock as it ends.
#[cfg(windows)]
fn wait_for_lock(identifier: &str, ms: u32) {
    const TIMED_OUT: u32 = 258;
    // SAFETY: the name is NUL-terminated, and the handle is checked and closed here.
    unsafe {
        let h = sys::OpenMutexW(0x0010_0001, 0, sys::wide(&format!("{identifier}-sim")).as_ptr()); // SYNCHRONIZE, and to give it back
        if h == 0 { return }
        if sys::WaitForSingleObject(h, ms) != TIMED_OUT {
            sys::ReleaseMutex(h);
            std::thread::park_timeout(std::time::Duration::from_millis(100)); // let go, but its handle is open until it has ended
        }
        sys::CloseHandle(h);
    }
}

/// Whether Repak X is open.
pub fn upstream_running() -> bool {
    copy_running(OLD)
}

/// Refuses a change to the mods folder while Repak X is open.
pub fn upstream_guard() -> Result<(), String> {
    if upstream_running() {
        return Err(format!("Repak X is open too. Close it to change mods in {}: both apps change the same files.", crate::xtra_edition::APP_NAME));
    }
    Ok(())
}

#[tauri::command(async)]
pub fn xtra_upstream_running() -> bool {
    upstream_running()
}

/// what carrying the old storage over says when it cannot finish: Yes starts without it, No quits; the next start tries again
#[cfg(windows)]
pub(crate) fn ask_continue(text: &str) -> bool {
    const MB_YESNO: u32 = 0x4;
    const MB_ICONWARNING: u32 = 0x30;
    const IDYES: i32 = 6;
    crate::xtra_updater::while_asking(|| unsafe {
        sys::MessageBoxW(0, sys::wide(text).as_ptr(), sys::wide(crate::xtra_edition::APP_NAME).as_ptr(), MB_YESNO | MB_ICONWARNING) == IDYES
    })
}

/// Once, before the window opens: the old identifier's Local Storage and IndexedDB into the new profile.
pub fn carry_over_webview_storage() {
    let Some(local) = dirs::data_local_dir() else { return };
    let (old_root, new_root) = (local.join(OLD), local.join(IDENTIFIER));
    let marker = new_root.join(DONE);
    if marker.exists() {
        return;
    }
    let old = old_root.join(r"EBWebView\Default");
    let mut finish = || {
        let _ = std::fs::create_dir_all(&new_root);
        let _ = std::fs::write(&marker, b"");
    };
    if !old.exists() {
        return finish(); // nothing to bring: a new user
    }
    #[cfg(windows)]
    if in_use(&old) {
        let app = crate::xtra_edition::APP_NAME;
        if !ask_continue(&format!("Repak X (or an older {app}) is open. Close it, then open {app} again: this first start \
                          brings your loadouts, settings and loadout pictures over from it.\n\nStart now without them? \
                          They come over at a later start, once it is closed.")) {
            std::process::exit(0);
        }
        return; // no marker: the next start tries again
    }
    let carried = crate::xtra_updater::with_window("Moving your data", "Your loadouts and settings are coming over. This happens once.", "Moving...",
        || carry_over(&old, &new_root.join(r"EBWebView\Default")));
    match carried {
        Ok(n) => {
            log::info!("repakxtra: carried {n} browser storage files over from {}", old.display());
            finish()
        }
        Err(e) => {
            // No marker either: a copy that failed (a file held for a moment) is tried again at the next start
            log::warn!("repakxtra: browser storage not carried over: {e}");
            #[cfg(windows)]
            if !ask_continue(&format!("{} could not bring your loadouts and settings over from Repak X's folder:\n{e}\n\nStart now without them? It tries again at the next start.", crate::xtra_edition::APP_NAME)) {
                std::process::exit(0);
            }
        }
    }
}

/// The old browser still has its storage open: Chromium holds Local Storage's LOCK file exclusively while it runs.
#[cfg(windows)]
fn in_use(old: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    let lock = old.join(r"Local Storage\leveldb\LOCK");
    lock.exists() && std::fs::OpenOptions::new().read(true).write(true).share_mode(0).open(&lock).is_err()
}

/// copies every part into a staging folder first, then moves each into the new profile, replacing what a failed session left there
fn carry_over(old: &Path, new: &Path) -> std::io::Result<usize> {
    let stage = new.with_extension("carry");
    let _ = std::fs::remove_dir_all(&stage);
    let copied = PARTS.iter().try_fold(0, |n, part| {
        let from = old.join(part);
        Ok::<_, std::io::Error>(n + if from.exists() { copy_dir(&from, &stage.join(part))? } else { 0 })
    });
    let copied = match copied {
        Ok(n) => n,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&stage);
            return Err(e);
        }
    };
    std::fs::create_dir_all(new)?;
    for part in PARTS {
        if stage.join(part).exists() {
            let _ = std::fs::remove_dir_all(new.join(part));
            std::fs::rename(stage.join(part), new.join(part))?;
        }
    }
    let _ = std::fs::remove_dir_all(&stage);
    Ok(copied)
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<usize> {
    std::fs::create_dir_all(to)?;
    let mut n = 0;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let (src, dst) = (e.path(), to.join(e.file_name()));
        n += if src.is_dir() { copy_dir(&src, &dst)? } else { std::fs::copy(&src, &dst).map(|_| 1)? };
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_config_uses_this_identifier() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(conf["identifier"], IDENTIFIER);
    }

    #[test]
    fn storage_is_staged_then_moved_in_whole() {
        let dir = tempfile::tempdir().unwrap();
        let (old, new) = (dir.path().join("old"), dir.path().join("new"));
        std::fs::create_dir_all(old.join(r"Local Storage\leveldb")).unwrap();
        std::fs::create_dir_all(old.join("IndexedDB")).unwrap();
        std::fs::create_dir_all(old.join("Cache")).unwrap();
        std::fs::write(old.join(r"Local Storage\leveldb\000003.log"), "loadouts").unwrap();
        std::fs::write(old.join(r"IndexedDB\media.blob"), "picture").unwrap();
        std::fs::write(old.join(r"Cache\big"), "not needed").unwrap();
        // a session that could not carry over left a fresh, empty profile behind: replaced
        std::fs::create_dir_all(new.join("IndexedDB")).unwrap();
        std::fs::write(new.join(r"IndexedDB\fresh.blob"), "empty session").unwrap();
        assert_eq!(carry_over(&old, &new).unwrap(), 2);
        assert_eq!(std::fs::read_to_string(new.join(r"Local Storage\leveldb\000003.log")).unwrap(), "loadouts");
        assert!(new.join(r"IndexedDB\media.blob").exists() && !new.join(r"IndexedDB\fresh.blob").exists());
        assert!(!new.join("Cache").exists() && !new.with_extension("carry").exists());
    }

    #[test]
    fn a_failed_copy_leaves_the_new_profile_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let (old, new) = (dir.path().join("old"), dir.path().join("new"));
        std::fs::create_dir_all(old.join("IndexedDB")).unwrap();
        std::fs::write(old.join(r"IndexedDB\media.blob"), "picture").unwrap();
        // "Local Storage" is a file, not a folder: reading it as a folder fails
        std::fs::write(old.join("Local Storage"), "not a folder").unwrap();
        std::fs::create_dir_all(new.join("IndexedDB")).unwrap();
        std::fs::write(new.join(r"IndexedDB\kept.blob"), "kept").unwrap();
        assert!(carry_over(&old, &new).is_err());
        assert!(new.join(r"IndexedDB\kept.blob").exists() && !new.join(r"IndexedDB\media.blob").exists());
        assert!(!new.with_extension("carry").exists());
    }
}
