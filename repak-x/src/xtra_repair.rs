//! repakxtra: the check compares installed files with the release zip by hash without changing anything; repair copies only the differing ones
//! Files the zip lacks are left alone, user data is never in it, and repair copies through the update script so its rollback covers it

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

#[derive(serde::Serialize, Debug, Default, PartialEq)]
pub struct Diff {
    pub missing: Vec<String>,
    pub different: Vec<String>,
}

/// the zip's files that are missing or differ from the install; installed holds the hash of each path that exists
pub fn diff_files(zip: &BTreeMap<String, String>, installed: &HashMap<String, String>) -> Diff {
    let mut diff = Diff::default();
    for (rel, hash) in zip {
        match installed.get(rel) {
            None => diff.missing.push(rel.clone()),
            Some(h) if !h.eq_ignore_ascii_case(hash) => diff.different.push(rel.clone()),
            _ => {}
        }
    }
    diff
}

#[derive(serde::Serialize)]
pub struct Report {
    #[serde(flatten)]
    diff: Diff,
    total: usize,
}

fn release_build() -> Result<(), String> {
    if cfg!(debug_assertions) || option_env!("REPAKXTRA_BUILD") == Some("test") {
        return Err("This is a dev or test build, not a release, so there is nothing to compare it with.".into());
    }
    Ok(())
}

fn installed_zip() -> Result<(String, PathBuf), String> {
    let version = semver::Version::parse(crate::xtra_update::version()).map_err(|e| e.to_string())?;
    Ok(repair_names(&crate::xtra_updater::update_dir(), &version))
}

/// the release asset's published name, and the local copy under its own name so an update download of the same version never writes it
fn repair_names(dir: &Path, version: &semver::Version) -> (String, PathBuf) {
    let asset = crate::xtra_edition::asset_name(version);
    let local = dir.join(format!("repair-{asset}"));
    (asset, local)
}

fn asset_url(release: &serde_json::Value, name: &str) -> Option<String> {
    release["assets"].as_array()?.iter().find(|x| x["name"].as_str() == Some(name))?["browser_download_url"].as_str().map(str::to_string)
}

/// the SHA-256 the last Check app files verified against the signed checksum, and the hashes of that zip's files; Repair applies only a zip that still has it
static VERIFIED: std::sync::Mutex<Option<(String, BTreeMap<String, String>)>> = std::sync::Mutex::new(None);

/// Whether this app checked its files: Repair may still use the download, however old.
pub(crate) fn has_checked() -> bool {
    VERIFIED.lock().unwrap_or_else(|e| e.into_inner()).is_some()
}

/// The file hashes of the zip last verified, only while `zip` is still that one byte for byte.
fn still_verified(zip: &Path, verified: &Option<(String, BTreeMap<String, String>)>) -> Result<(String, BTreeMap<String, String>), String> {
    let now = crate::xtra_update::sha256_file(zip)?;
    verified.clone().filter(|(sum, _)| *sum == now).ok_or_else(|| "Run Check app files first.".into())
}

fn app_dir() -> Result<(PathBuf, PathBuf), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = exe.parent().ok_or("The app has no folder")?.to_path_buf();
    Ok((exe, dir))
}

/// Every file in the zip by its path inside the app folder (one top folder is dropped, as the update script does).
fn zip_hashes(path: &Path) -> Result<BTreeMap<String, String>, String> {
    use sha2::{Digest, Sha256};
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    // a name with ".." or a drive would point outside the app folder: such entries are skipped
    let names: Vec<String> = (0..zip.len()).filter_map(|i| zip.by_index(i).ok().filter(|f| f.is_file() && f.enclosed_name().is_some()).map(|f| f.name().to_string())).collect();
    let top = names.first().and_then(|n| n.split_once('/')).map(|(t, _)| format!("{t}/"))
        .filter(|t| names.iter().all(|n| n.starts_with(t.as_str())));
    let mut out = BTreeMap::new();
    for name in names {
        let mut f = zip.by_name(&name).map_err(|e| e.to_string())?;
        let mut hasher = Sha256::new();
        std::io::copy(&mut f, &mut hasher).map_err(|e| e.to_string())?;
        let rel = top.as_deref().and_then(|t| name.strip_prefix(t)).unwrap_or(&name).to_string();
        out.insert(rel, format!("{:x}", hasher.finalize()));
    }
    Ok(out)
}

fn compare(files: &BTreeMap<String, String>, app: &Path) -> Diff {
    let installed = files.keys()
        .filter_map(|rel| crate::xtra_update::sha256_file(&app.join(rel)).ok().map(|h| (rel.clone(), h)))
        .collect();
    diff_files(files, &installed)
}

/// Writes a download to `part` as it arrives, so a release never sits whole in memory. A failed one leaves no file.
async fn save_body(mut res: reqwest::Response, part: &Path) -> Result<(), String> {
    use tokio::io::AsyncWriteExt;
    let written = async {
        let mut file = tokio::io::BufWriter::with_capacity(256 * 1024, tokio::fs::File::create(part).await.map_err(|e| e.to_string())?);
        while let Some(chunk) = res.chunk().await.map_err(offline)? {
            file.write_all(&chunk).await.map_err(|e| e.to_string())?;
        }
        file.flush().await.map_err(|e| e.to_string())
    }.await;
    if written.is_err() {
        let _ = tokio::fs::remove_file(part).await;
    }
    written
}

fn offline(e: reqwest::Error) -> String {
    format!("Could not reach GitHub ({e}). Check your connection and try again.")
}

/// Downloads this version's release zip (`asset`) to `zip`, checked against its published checksum. Returns its SHA-256.
async fn download(asset: &str, zip: &Path) -> Result<String, String> {
    let client = crate::xtra_update::download_client();
    let tag = format!("{}{}", crate::xtra_edition::TAG_PREFIX, crate::xtra_update::version());
    let res = client.get(format!("https://api.github.com/repos/cablemp5/repak-xtra/releases/tags/{tag}"))
        .header("User-Agent", "repakxtra").send().await.map_err(offline)?;
    if !res.status().is_success() {
        return Err(format!("No release {tag} was found on GitHub ({}).", res.status()));
    }
    let release: serde_json::Value = res.json().await.map_err(|e| e.to_string())?;
    let url = asset_url(&release, asset).ok_or(format!("Release {tag} has no {asset}."))?;
    let res = client.get(&url).header("User-Agent", "repakxtra").send().await.map_err(offline)?;
    if !res.status().is_success() {
        return Err(format!("The download failed: GitHub returned {}", res.status()));
    }
    // beside any update download waiting there, never in its place
    tokio::fs::create_dir_all(crate::xtra_updater::update_dir()).await.map_err(|e| e.to_string())?;
    // Repair reads `zip`, so only checked bytes ever reach that name: each check writes its own side file and renames it
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let part = zip.with_extension(format!("{}-{}.part", std::process::id(), NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    save_body(res, &part).await?;
    let checked = match crate::xtra_update::verify_checksum(&client, &url, &part).await {
        Ok(hash) => tokio::fs::rename(&part, zip).await.map(|_| hash).map_err(|e| e.to_string()),
        Err(e) => Err(e),
    };
    if checked.is_err() {
        let _ = tokio::fs::remove_file(&part).await;
    }
    checked
}

#[tauri::command]
pub async fn xtra_check_app_files() -> Result<Report, String> {
    release_build()?;
    crate::xtra_zip_move::idle()?; // both download into the update folder
    let (asset, zip) = installed_zip()?;
    crate::ui_log::info("Repair", format!("Checking the app files against release v{}", crate::xtra_update::version()));
    let hash = download(&asset, &zip).await?;
    let (_, app) = app_dir()?;
    let kept = zip.clone();
    let (diff, files) = tokio::task::spawn_blocking(move || {
        let files = zip_hashes(&zip)?;
        Ok::<_, String>((compare(&files, &app), files))
    }).await.map_err(|e| e.to_string())??;
    let total = files.len();
    *VERIFIED.lock().unwrap_or_else(|e| e.into_inner()) = Some((hash, files));
    let off = diff.missing.len() + diff.different.len();
    if off == 0 {
        let _ = tokio::fs::remove_file(&kept).await; // Repair only needs it when something differs
    }
    crate::ui_log::info("Repair", if off == 0 { format!("All {total} app files match") } else { format!("{off} of {total} app files are missing or differ") });
    Ok(Report { diff, total })
}

/// Copies the missing or different files from the zip Check app files downloaded, then restarts the app.
#[tauri::command]
pub async fn xtra_repair_app_files(app: tauri::AppHandle) -> Result<(), String> {
    release_build()?;
    crate::xtra_zip_move::idle()?;
    let (_, zip) = installed_zip()?;
    if !zip.is_file() {
        return Err("Run Check app files first.".into());
    }
    let (exe, dir) = app_dir()?;
    let (zip2, dir2) = (zip.clone(), dir.clone());
    let verified = VERIFIED.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let (diff, now) = tokio::task::spawn_blocking(move || {
        let (now, files) = still_verified(&zip2, &verified)?;
        Ok::<_, String>((compare(&files, &dir2), now))
    }).await.map_err(|e| e.to_string())??;
    let files: Vec<String> = diff.missing.into_iter().chain(diff.different).collect();
    if files.is_empty() {
        return Err("All app files match. Nothing to repair.".into());
    }
    crate::ui_log::info("Repair", format!("Repairing {} app files and restarting", files.len()));
    crate::xtra_updater::launch_zip(&zip, &now, &dir, &exe, &files)?;
    app.exit(0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_release_is_searched_for_its_published_name_and_the_copy_kept_as_repair() {
        let v = semver::Version::new(1, 2, 3);
        let (asset, local) = repair_names(Path::new("U"), &v);
        assert_eq!(asset, crate::xtra_edition::asset_name(&v));
        assert_eq!(local, Path::new("U").join(format!("repair-{asset}")));
        let release = serde_json::json!({ "assets": [{ "name": asset, "browser_download_url": "https://x/a.zip" }] });
        assert_eq!(asset_url(&release, &asset).as_deref(), Some("https://x/a.zip"));
        assert_eq!(asset_url(&release, local.file_name().unwrap().to_str().unwrap()), None, "no release publishes the local name");
    }

    #[test]
    fn repair_takes_only_the_zip_the_check_verified() {
        let dir = tempfile::tempdir().unwrap();
        let zip = dir.path().join("repair.zip");
        std::fs::write(&zip, b"release").unwrap();
        let sum = crate::xtra_update::sha256_file(&zip).unwrap();
        let verified = Some((sum.clone(), map([("repakxtra.exe", "aa")])));
        assert_eq!(still_verified(&zip, &verified), Ok((sum, map([("repakxtra.exe", "aa")]))));
        assert!(still_verified(&zip, &None).is_err(), "nothing checked this run");
        std::fs::write(&zip, b"swapped").unwrap();
        assert!(still_verified(&zip, &verified).is_err());
        assert!(still_verified(&dir.path().join("gone.zip"), &verified).is_err());
    }

    #[test]
    fn a_download_is_saved_as_it_arrives_and_a_cut_off_one_leaves_no_file() {
        use std::io::{Read, Write};
        let body: Vec<u8> = (0..700_000u32).map(|i| (i % 251) as u8).collect();
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = server.local_addr().unwrap();
        let sent = body.clone();
        std::thread::spawn(move || for (s, part) in server.incoming().zip([sent.len(), sent.len() / 2]) {
            let mut s = s.unwrap();
            let _ = s.read(&mut [0; 2048]).unwrap();
            let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", sent.len());
            let _ = s.write_all(&sent[..part]);
        });
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("a.part");
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let get = || async { client.get(format!("http://{at}/a.zip")).send().await.unwrap() };
            save_body(get().await, &part).await.unwrap();
            assert!(std::fs::read(&part).unwrap() == body, "byte for byte");
            std::fs::remove_file(&part).unwrap();
            assert!(save_body(get().await, &part).await.is_err());
            assert!(!part.exists());
        });
    }

    fn map<const N: usize>(pairs: [(&str, &str); N]) -> BTreeMap<String, String> {
        pairs.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn missing_and_different_files_are_named_and_extra_files_ignored() {
        let zip = map([("repakxtra.exe", "aa"), ("UAssetTool.dll", "bb"), ("data/x.json", "cc"), ("uassettool-cli.exe", "dd")]);
        let installed: HashMap<_, _> = map([("repakxtra.exe", "AA"), ("UAssetTool.dll", "00"), ("data/x.json", "cc"), ("Logs/a.log", "ee")]).into_iter().collect();
        let diff = diff_files(&zip, &installed);
        assert_eq!(diff.missing, ["uassettool-cli.exe"]);
        assert_eq!(diff.different, ["UAssetTool.dll"], "hash case does not matter, extra installed files are not reported");
        assert_eq!(diff_files(&zip, &zip.clone().into_iter().collect()), Diff::default(), "all match");
        assert_eq!(diff_files(&BTreeMap::new(), &installed), Diff::default(), "an empty zip changes nothing");
        assert_eq!(diff_files(&zip, &HashMap::new()).missing.len(), 4);
    }

    #[test]
    fn zip_paths_drop_one_top_folder_and_compare_with_the_install() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("app");
        std::fs::create_dir_all(app.join("data")).unwrap();
        std::fs::write(app.join("repakxtra.exe"), b"exe").unwrap();
        std::fs::write(app.join("data").join("x.json"), b"changed").unwrap();
        for (name, top) in [("flat.zip", ""), ("nested.zip", "repakxtra/")] {
            let path = dir.path().join(name);
            let mut z = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
            for (f, data) in [("repakxtra.exe", &b"exe"[..]), ("data/x.json", b"{}"), ("UAssetTool.dll", b"dll")] {
                z.start_file(format!("{top}{f}"), zip::write::SimpleFileOptions::default()).unwrap();
                z.write_all(data).unwrap();
            }
            z.start_file("../outside.txt", zip::write::SimpleFileOptions::default()).unwrap(); // skipped: outside the app folder
            z.write_all(b"x").unwrap();
            z.finish().unwrap();
            let files = zip_hashes(&path).unwrap();
            let diff = compare(&files, &app);
            assert_eq!(files.len(), 3);
            assert_eq!(diff.missing, ["UAssetTool.dll"], "{name}");
            assert_eq!(diff.different, ["data/x.json"], "{name}");
        }
    }
}
