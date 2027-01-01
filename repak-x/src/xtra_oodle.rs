//! The game's compression library on a PC that does not have it yet: fetched once into its per-user folder, by its pinned hash.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::xtra_iostore_read::{oodle_home, pinned_oodle, verified_oodle};

const URL: &str = "https://github.com/new-world-tools/go-oodle/releases/download/v0.2.3-files/oo2core_9_win64.dll";
pub(crate) const MISSING: &str = "Could not get a verified copy of the game's compression library. Check your internet connection and try again.";

/// When the last download failed. Held during one, so whoever needs the library meanwhile waits for it.
static FAILED: Mutex<Option<Instant>> = Mutex::new(None);

/// The library's file, downloaded first when no copy is on this PC.
pub(crate) fn ensure() -> Result<PathBuf, String> {
    match verified_oodle() {
        Some(path) => Ok(path),
        None => get(Duration::ZERO),
    }
}

/// Whether a read that found no library can look again. Offline, only one read a minute waits for a download.
pub(crate) fn late() -> bool {
    crate::xtra_native_route::enabled() && get(Duration::from_secs(60)).is_ok()
}

fn get(again: Duration) -> Result<PathBuf, String> {
    let mut failed = FAILED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(path) = verified_oodle() {
        return Ok(path);
    }
    if failed.is_some_and(|at| at.elapsed() < again) {
        return Err(MISSING.into());
    }
    let done = oodle_home().ok_or_else(|| "no per-user folder".to_string()).and_then(|home| fetch(URL, &home).map(|()| home));
    *failed = done.is_err().then(Instant::now);
    done.map_err(|e| {
        log::warn!("The game's compression library: {e}");
        MISSING.into()
    })
}

fn fetch(url: &str, home: &Path) -> Result<(), String> {
    let url = url.to_string();
    // its own thread: a reader can be on one that already runs a runtime
    let bytes = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
        rt.block_on(async { crate::xtra_update::download_client().get(url).send().await?.error_for_status()?.bytes().await }).map_err(|e| e.to_string())
    }).join().map_err(|_| "the download stopped")??;
    if !pinned_oodle(&bytes) {
        return Err(format!("{} bytes that are no known build", bytes.len()));
    }
    std::fs::create_dir_all(home.parent().ok_or("no folder")?).map_err(|e| e.to_string())?;
    let part = home.with_extension(format!("{}.part", std::process::id()));
    std::fs::write(&part, &bytes).and_then(|()| std::fs::rename(&part, home)).map_err(|e| {
        let _ = std::fs::remove_file(&part);
        e.to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_file_or_no_connection_saves_nothing() {
        use std::io::{Read, Write};
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("UAssetTool").join("lib.dll");
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/lib.dll", server.local_addr().unwrap());
        let served = std::thread::spawn(move || {
            let (mut s, _) = server.accept().unwrap();
            let _ = s.read(&mut [0; 1024]).unwrap();
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nother").unwrap();
        });
        assert!(fetch(&url, &home).unwrap_err().starts_with("5 bytes"));
        served.join().unwrap();
        assert!(fetch(&url, &home).is_err(), "nothing answers there any more");
        assert!(!home.parent().unwrap().exists());
    }

    /// A PC without the library, offline and then online: run with an empty profile, away from any copy of it.
    #[test]
    #[ignore = "downloads the library into LOCALAPPDATA"]
    fn an_empty_profile_gets_the_library_without_uassettool() {
        assert_eq!(verified_oodle(), None, "a copy is already here");
        std::env::set_var(crate::xtra_native_route::SWITCH, "1");
        std::env::set_var("HTTPS_PROXY", "http://127.0.0.1:9");
        assert_eq!(ensure().unwrap_err(), MISSING);
        assert_eq!(crate::xtra_iostore_read::oodle_compress(&[7; 4096]), None);
        std::env::remove_var("HTTPS_PROXY");
        *FAILED.lock().unwrap() = None;
        // the first read fetches it, from inside a runtime as the app's commands are
        let t = Instant::now();
        let packed = tokio::runtime::Runtime::new().unwrap().block_on(async { crate::xtra_iostore_read::oodle_compress(&[7; 4096]) }).unwrap();
        let mut back = [0; 4096];
        assert_eq!((crate::xtra_iostore_read::oodle(&packed, &mut back), back), (Some(4096), [7; 4096]));
        assert_eq!(ensure().unwrap(), oodle_home().unwrap());
        assert_eq!(std::fs::read_dir(oodle_home().unwrap().parent().unwrap()).unwrap().count(), 1, "the part file goes");
        eprintln!("fetched in {:.2} s", t.elapsed().as_secs_f32());
    }
}
