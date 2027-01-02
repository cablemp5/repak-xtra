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
        pub fn CreateMutexW(security: *const u8, owned: i32, name: *const u16) -> isize;
        pub fn CloseHandle(handle: isize) -> i32;
        pub fn WaitForSingleObject(handle: isize, ms: u32) -> u32;
        pub fn ReleaseMutex(handle: isize) -> i32;
        pub fn GetSystemDirectoryW(to: *mut u16, room: u32) -> u32;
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

/// Windows' own folder for programs, from Windows and not from the environment.
pub(crate) fn system_dir() -> std::path::PathBuf {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        let mut room = [0u16; 260];
        // SAFETY: the length passed is the buffer's own.
        let n = unsafe { sys::GetSystemDirectoryW(room.as_mut_ptr(), 260) } as usize;
        std::ffi::OsString::from_wide(&room[..n.min(260)]).into()
    }
    #[cfg(not(windows))]
    std::path::PathBuf::new()
}

/// This start's turn. Two starts at once (the app opened again while a slow first one shows nothing) would move the same data.
#[cfg(windows)]
static TURN: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// main(), first: waits for a start that is still before its window, then is the only one. Ends with started(), or with the process.
pub(crate) fn take_turn(identifier: &str) {
    #[cfg(windows)]
    // SAFETY: the name is NUL-terminated, and a null handle is never waited on.
    unsafe {
        let h = sys::CreateMutexW(std::ptr::null(), 0, sys::wide(&format!("{identifier}-start")).as_ptr());
        if h == 0 { return }
        sys::WaitForSingleObject(h, u32::MAX); // without a limit: a large move on a slow drive takes its time, and an ended start frees it
        TURN.store(h, std::sync::atomic::Ordering::Relaxed);
    }
    #[cfg(not(windows))]
    let _ = identifier;
}

/// setup(), on main()'s thread: the single-instance lock is held now, so the next start goes to this copy.
pub(crate) fn started() {
    #[cfg(windows)]
    // SAFETY: take_turn's handle, closed once.
    unsafe {
        let h = TURN.swap(0, std::sync::atomic::Ordering::Relaxed);
        if h != 0 { sys::ReleaseMutex(h); sys::CloseHandle(h); }
    }
}

/// Closes the open copy as its X would, and waits. Never by force, and never handing over to it: the undo after that ends it by force.
#[cfg(windows)]
pub(crate) fn close_open_copy(identifier: &str) {
    if !copy_running(identifier) { return }
    crate::xtra_updater::while_asking(|| crate::xtra_updater::with_window(&format!("Updating {}", crate::xtra_edition::APP_NAME), "Another copy is still open. The update goes on once it has closed.", "Waiting for it to close...",
        || ask_to_close(identifier, std::time::Duration::MAX, std::time::Duration::from_millis(200))));
}

#[cfg(windows)]
fn ask_to_close(identifier: &str, most: std::time::Duration, pause: std::time::Duration) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, FindWindowW, GetWindowLongW, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, GWL_EXSTYLE, WM_CLOSE, WS_EX_TOOLWINDOW};
    unsafe extern "system" fn close(window: HWND, to: isize) -> i32 {
        let (mut pid, mut owner) = (0u32, 0u32);
        // SAFETY: EnumWindows hands a window handle, and every call here accepts one that has closed meanwhile. `to` is the pair below.
        unsafe {
            let (lock, asked) = &mut *(to as *mut (HWND, bool));
            GetWindowThreadProcessId(window, &mut pid);
            GetWindowThreadProcessId(*lock, &mut owner);
            // the lock's and the event loop's own windows count as visible too: closed, a busy copy could never end
            let helper = GetWindowLongW(window, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0;
            if pid == owner && !helper && IsWindowVisible(window) != 0 && PostMessageW(window, WM_CLOSE, 0, 0) != 0 { *asked = true; }
        }
        1
    }
    // the single-instance plugin's hidden window, which names the process that holds its mutex
    let (class, name) = (sys::wide(&format!("{identifier}-sic")), sys::wide(&format!("{identifier}-siw")));
    let from = std::time::Instant::now();
    let (mut looks, mut asks) = (0u32, 0);
    while copy_running(identifier) && from.elapsed() < most {
        // ten times, 2 s apart, from when it shows a window: one still starting has none yet, and one that asks back is then left alone
        if asks < 10 && looks % 10 == 0 {
            // SAFETY: both names are NUL-terminated and outlive the calls.
            unsafe {
                let mut to = (FindWindowW(class.as_ptr(), name.as_ptr()), false);
                if !to.0.is_null() { EnumWindows(Some(close), &mut to as *mut _ as isize); }
                if to.1 { asks += 1 }
            }
        }
        looks = looks.wrapping_add(1);
        std::thread::park_timeout(pause);
    }
    std::thread::park_timeout(pause); // its lock goes a moment before the process does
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

    #[cfg(windows)]
    #[test]
    fn a_second_start_waits_for_the_first() {
        let id = format!("repakxtra-turn-{}", std::process::id());
        take_turn(&id);
        let (said, heard) = std::sync::mpsc::channel();
        let second = { let id = id.clone(); std::thread::spawn(move || { crate::xtra_updater::hold_timed_start(&id); said.send(()).unwrap(); }) };
        assert!(heard.recv_timeout(std::time::Duration::from_millis(300)).is_err(), "the first is not done");
        started();
        assert!(heard.recv_timeout(std::time::Duration::from_secs(10)).is_ok());
        second.join().unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn closing_a_copy_leaves_its_helper_windows() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, DispatchMessageW, IsWindow, PeekMessageW, RegisterClassW, DefWindowProcW, MSG, PM_REMOVE, WNDCLASSW, WS_POPUP, WS_VISIBLE, WS_EX_TOOLWINDOW, WS_EX_LAYERED};
        let id = format!("repakxtra-close-{}", std::process::id());
        let (class, name, main) = (sys::wide(&format!("{id}-sic")), sys::wide(&format!("{id}-siw")), sys::wide("main"));
        // SAFETY: windows of this thread, made, pumped, and destroyed here. Layered, so neither is drawn.
        unsafe {
            let lock = sys::CreateMutexW(std::ptr::null(), 0, sys::wide(&format!("{id}-sim")).as_ptr());
            let mut c: WNDCLASSW = std::mem::zeroed();
            c.lpfnWndProc = Some(DefWindowProcW);
            c.lpszClassName = class.as_ptr();
            RegisterClassW(&c);
            let make = |n: &[u16], kind: u32| CreateWindowExW(kind | WS_EX_LAYERED, class.as_ptr(), n.as_ptr(), WS_POPUP | WS_VISIBLE, 0, 0, 1, 1, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null());
            let (held, events) = (make(&name, WS_EX_TOOLWINDOW), make(&main, WS_EX_TOOLWINDOW));
            let (began, mut shown) = (std::time::Instant::now(), std::ptr::null_mut::<std::ffi::c_void>());
            let asks = { let id = id.clone(); std::thread::spawn(move || ask_to_close(&id, std::time::Duration::from_secs(4), std::time::Duration::from_millis(5))) };
            let mut m: MSG = std::mem::zeroed();
            while !asks.is_finished() {
                // its window comes late, after more looks than ten requests take
                if shown.is_null() && began.elapsed().as_millis() > 2000 { shown = make(&main, 0) }
                while PeekMessageW(&mut m, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 { DispatchMessageW(&m); }
                std::thread::park_timeout(std::time::Duration::from_millis(10));
            }
            assert_eq!((IsWindow(held) != 0, IsWindow(events) != 0, shown.is_null(), IsWindow(shown) != 0), (true, true, false, false));
            DestroyWindow(held);
            DestroyWindow(events);
            sys::CloseHandle(lock);
        }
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
