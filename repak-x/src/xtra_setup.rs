//! repakxtra: Setup puts the UTOC signature bypass in Binaries/Win64 and installs Project Galacta from its GitHub releases, checked by digest
//! Other loaders that use a plugins .asi load through the same dsound.dll, so turning the bypass off turns them off too

use serde::Serialize;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, State};

const LOADER: &str = "dsound.dll";
const BYPASS: &str = "MarvelRivalsUTOCSignatureBypass.asi";
const LOADER_BYTES: &[u8] = include_bytes!("../resources/utoc-bypass/dsound.dll");
const BYPASS_BYTES: &[u8] = include_bytes!("../resources/utoc-bypass/MarvelRivalsUTOCSignatureBypass.asi");
const LICENSE_TEXT: &str = include_str!("../resources/utoc-bypass/Ultimate ASI Loader License.txt");
/// SHA-256 of older bypass releases, shown as outdated and replaced without a backup; they do not load mods in the performance DLC launcher
const OLD_BYPASS: &[&str] = &["2f8b183149f30c94319a5f6636491ff39aa22afbbf3f5cbc5fb8f7ecc287a62d"];
fn is_old_bypass(bytes: &[u8]) -> bool {
    OLD_BYPASS.contains(&sha256(bytes).as_str()) || (cfg!(test) && bytes == b"old bypass") // tests stand in for the release
}
const GALACTA_API: &str = "https://api.github.com/repos/0xSaturno/ProjectGalacta/releases/latest";
pub(crate) const GALACTA_STEM: &str = "!ProjectGalacta_9999999_P";
/// the zip must match the SHA-256 GitHub published for the asset; an asset without a digest is accepted as it is
fn digest_matches(digest: Option<&str>, zip: &[u8]) -> bool {
    digest.and_then(|d| d.strip_prefix("sha256:")).is_none_or(|d| d.eq_ignore_ascii_case(&sha256(zip)))
}

/// Mod loaders by pak name (with an optional !, _digits and _P). custom/edition.ts MOD_LOADERS lists the same names.
pub(crate) const LOADER_STEMS: &[&str] = &["projectgalacta"];

/// A mod loader: Setup or the app that made it keeps it, so no install, check, repair or switch treats it as a mod.
pub(crate) fn is_managed_loader(path: &Path) -> bool {
    let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else { return false };
    let stem = stem.trim_start_matches('!').to_ascii_lowercase();
    let stem = stem.strip_suffix(".pak").unwrap_or(&stem); // off as .pak.bak_repak
    let stem = stem.strip_suffix("_p").unwrap_or(stem);
    let stem = stem.rsplit_once('_').filter(|(_, n)| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())).map_or(stem, |(base, _)| base);
    LOADER_STEMS.contains(&stem)
}

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// ...\Content\Paks\~mods (or a folder below it) -> ...\Marvel\Binaries\Win64
pub(crate) fn win64_dir(mods_dir: &Path) -> Option<PathBuf> {
    let paks = crate::xtra_broken::paks_dir(mods_dir).unwrap_or_else(|| mods_dir.parent().map_or_else(PathBuf::new, Path::to_path_buf));
    Some(paks.parent()?.parent()?.join("Binaries").join("Win64"))
}

/// a picked game folder (or any level down to Paks) becomes its Paks/~mods, as auto-detect does; any other folder stays as picked
/// Err when that ~mods cannot be created, and the path stays as it was
pub fn mods_folder_for(picked: &Path) -> Result<PathBuf, String> {
    let named = |p: &Path, n: &str| p.file_name().is_some_and(|f| f.eq_ignore_ascii_case(n));
    let paks = [r"MarvelGame\Marvel\Content\Paks", r"Marvel\Content\Paks", r"Content\Paks", "Paks"]
        .iter()
        .map(|rel| picked.join(rel))
        .chain(named(picked, "Paks").then(|| picked.to_path_buf()))
        .find(|p| p.is_dir());
    match paks {
        Some(paks) => {
            let mods = paks.join("~mods");
            fs::create_dir_all(&mods).map_err(|e| format!("Could not create the mods folder {}: {e}", mods.display()))?;
            Ok(mods)
        }
        None => Ok(picked.to_path_buf()),
    }
}

fn setup_dir() -> PathBuf {
    crate::app_dir().join("setup")
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct FileCheck {
    name: String,
    place: String,
    size: usize,
    sha256: String,
    /// file state: missing, same as the bundled file, old bypass, other, or blocked (there but unreadable, as when an antivirus holds it)
    found: String,
}

#[derive(Serialize)]
pub struct BypassStatus {
    /// installed, disabled (dsound.dll renamed), outdated (an older bypass .asi, on or off), partial, other loader, or missing
    state: String,
    files: Vec<FileCheck>,
    license: String,
}

fn check(path: &Path, name: &str, place: &str, bundled: &[u8]) -> FileCheck {
    let found = match fs::read(path) {
        Ok(b) if b == bundled => "same",
        Ok(b) if b.len() < 1 << 20 && is_old_bypass(&b) => "old",
        Ok(_) => "other",
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => "missing",
        Err(_) => "blocked",
    };
    FileCheck { name: name.into(), place: place.into(), size: bundled.len(), sha256: sha256(bundled), found: found.into() }
}

fn bypass_status(win64: &Path) -> BypassStatus {
    let loader = check(&win64.join(LOADER), LOADER, "Binaries\\Win64", LOADER_BYTES);
    let asi = check(&win64.join("plugins").join(BYPASS), BYPASS, "Binaries\\Win64\\plugins", BYPASS_BYTES);
    let disabled = win64.join(format!("{LOADER}.disabled")).exists();
    let state = match (loader.found.as_str(), asi.found.as_str()) {
        ("same", "same") => "installed",
        ("missing", "same") if disabled => "disabled",
        ("missing", "missing") if !disabled => "missing",
        (l, "old") if l != "missing" || disabled => "outdated",
        (a, b) if a == "other" || b == "other" => "other",
        _ => "partial",
    };
    BypassStatus {
        state: state.into(),
        files: vec![loader, asi],
        license: LICENSE_TEXT.into(),
    }
}

/// The bypass state alone ("installed", "disabled", ...), for Why isn't this mod working? (xtra_why.rs).
pub(crate) fn bypass_state(win64: &Path) -> String {
    bypass_status(win64).state
}

/// Whether Project Galacta is in the mods folder and on (xtra_why.rs).
pub(crate) fn galacta_on(mods: &Path) -> bool {
    find_enabled_loader(mods, GALACTA_STEM).is_some()
}

/// Whether the game loads a Project Galacta, which checks the other mods: in ~mods or right in Paks. One that cannot be read now counts while its name says so, a renamed one is told by what is in it.
pub(crate) fn galacta_checks_mods(mods: &Path) -> bool {
    let beside = mods.parent().into_iter().flat_map(|p| walkdir::WalkDir::new(p).max_depth(1));
    walkdir::WalkDir::new(mods).into_iter().chain(beside).flatten().any(|e| {
        let n = e.file_name().to_string_lossy().to_lowercase();
        let named = n.contains("projectgalacta");
        // a loader's .utoc is far under 1 MB, and the game's own are not read
        let utoc = || Some(e.path().with_extension("utoc")).filter(|u| fs::metadata(u).is_ok_and(|m| m.is_file() && (named || m.len() < 1 << 20)));
        e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("pak")) && !n.contains("projectsigeon") && !e.file_type().is_dir()
            && utoc().is_some_and(|u| crate::xtra_lock::may_be_loader(&u) && (named || crate::xtra_lock::holds_loader(e.path())))
    })
}

/// The bundled loader or bypass, or an older bypass release.
fn is_ours(b: &[u8]) -> bool {
    b == LOADER_BYTES || b == BYPASS_BYTES || is_old_bypass(b)
}

/// byte for byte the bundled loader or an older bypass release; crash reports leave these out since the bypass line names them
pub(crate) fn is_bundled_bypass(path: &Path) -> bool {
    // the size first, so a big overlay DLL is never read whole
    fs::metadata(path).is_ok_and(|m| m.len() < 1 << 20) && fs::read(path).is_ok_and(|b| is_ours(&b))
}

/// What to do when an antivirus blocks or removes a bypass file, for install and update errors.
fn av_hint(name: &str) -> String {
    format!("An antivirus most likely blocked it. Open Windows Security > Virus & threat protection > Protection history, pick the {name} entry,         choose Actions > Allow on device (or Restore), then press Repair. With another antivirus, allow the file there.")
}

/// writes a bypass file and reads it back, since an antivirus that removes it at once would leave Repair silent
fn write_checked(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let name = path.file_name().unwrap().to_string_lossy();
    fs::write(path, bytes).map_err(|e| format!("Could not write {name}: {e}. {}", av_hint(&name)))?;
    if fs::read(path).is_ok_and(|b| b == bytes) {
        return Ok(());
    }
    Err(format!("{name} was removed or blocked right after it was written. {}", av_hint(&name)))
}

/// install writes both files, keeping any other dsound.dll as a backup; update replaces only an older .asi; remove deletes only bundled or older files
fn bypass_action(win64: &Path, action: &str) -> Result<(), String> {
    let loader = win64.join(LOADER);
    let off = win64.join(format!("{LOADER}.disabled"));
    let plugins = win64.join("plugins");
    let asi = plugins.join(BYPASS);
    let io = |what: &str, e: std::io::Error| format!("Could not {what}: {e}");
    match action {
        "install" => {
            if !win64.is_dir() {
                return Err(format!("{} not found. Check the game path in Settings.", win64.display()));
            }
            fs::create_dir_all(&plugins).map_err(|e| io("make the plugins folder", e))?;
            for (path, bytes) in [(&loader, LOADER_BYTES), (&asi, BYPASS_BYTES)] {
                if fs::read(path).is_ok_and(|b| b != bytes && !is_old_bypass(&b)) {
                    let keep = path.with_file_name(format!("{}.repakxtra-backup", path.file_name().unwrap().to_string_lossy()));
                    fs::rename(path, &keep).map_err(|e| io("back up the file that was there", e))?;
                }
                write_checked(path, bytes)?;
            }
            if off.exists() && fs::read(&off).is_ok_and(|b| b == LOADER_BYTES) {
                let _ = fs::remove_file(&off);
            }
        }
        "update" => {
            if !fs::read(&asi).is_ok_and(|b| is_old_bypass(&b)) {
                return Err("No older bypass to update. Use Install or Repair.".into());
            }
            write_checked(&asi, BYPASS_BYTES)?;
        }
        "disable" => fs::rename(&loader, &off).map_err(|e| io("turn the loader off", e))?,
        "enable" => fs::rename(&off, &loader).map_err(|e| io("turn the loader on", e))?,
        "remove" => {
            for path in [&loader, &off, &asi] {
                if fs::read(path).is_ok_and(|b| is_ours(&b)) {
                    fs::remove_file(path).map_err(|e| io("remove the bypass", e))?;
                }
            }
        }
        _ => return Err(format!("Unknown action {action}")),
    }
    Ok(())
}

fn win64(state: &State<'_, Arc<Mutex<crate::AppState>>>) -> Result<PathBuf, String> {
    let mods = state.lock().unwrap().game_path.clone();
    win64_dir(&mods).ok_or_else(|| "Set the game mods path in Settings first".into())
}

#[tauri::command]
pub async fn setup_bypass_status(state: State<'_, Arc<Mutex<crate::AppState>>>) -> Result<BypassStatus, String> {
    Ok(bypass_status(&win64(&state)?))
}

#[tauri::command]
pub async fn setup_bypass(action: String, state: State<'_, Arc<Mutex<crate::AppState>>>) -> Result<BypassStatus, String> {
    let _mutation = crate::xtra_mutation::edit()?;
    crate::xtra_identity::upstream_guard()?; // both apps change the game's files: not while Repak X is open
    if crate::is_game_process_running() {
        return Err("Marvel Rivals is running. Close it first.".into());
    }
    let dir = win64(&state)?;
    bypass_action(&dir, &action)?;
    Ok(bypass_status(&dir))
}


/// Another mod loader's pak (matched by file name only): both on at once load the same mods twice.
const OTHER_LOADER: &str = "!ProjectSigeon_9999999_P";

#[derive(Serialize, Clone)]
pub struct GalactaStatus {
    /// Folder the installed copy sits in, if any
    installed: Option<String>,
    /// Its main file there, by the name it has now: what a switch or a removal acts on
    file: Option<String>,
    /// Whether the installed copy is switched off in the app (its .pak renamed)
    disabled: bool,
    latest: Option<String>,
    published: Option<String>,
    notes: Option<String>,
    url: Option<String>,
    /// Some(true) when the installed files match the latest release byte for byte
    up_to_date: Option<bool>,
    /// The other mod loader's name when it is on too (Setup warns, the header's Setup dot turns yellow)
    other_loader: Option<String>,
}

/// SHA-256 of the .utoc of each Project Galacta release before 1.6.0, the first to report loaded mods; newer or unknown builds never match
const OLD_GALACTA: &[&str] = &[
    "ff4ac4b4e0f6cb4ae81b8ed9d6f328da33bfdac895f40a15a745b3242eb75786",
    "090f7985bad48e94abed4a60b9357d0e371606606439e1b314002a326b4b87ac",
    "267a4258f2b00a8a6fd021934e1f864a52b60ab6a47da759e87f98eba273b255",
    "cd1875dccdbab4199c2133a394c5a0605575957b05d43dcee0c7ab718358b307",
    "a2e4035a618d206751a5c511322f122ee0463fb0881e8f5c73ce34946beb6881",
    "9fc67486034eb6095cd91b87a06a934fef0a2f91a2b249293284e10cd52807f5",
    "bfdac5bff52fde8067be221c8a05fe63dedd50b24983226cb5fa1a985d7841e7",
    "8f3bc818fbf8846eab1cc210e5735e5400dbaa75b984689668168ad9e402b915",
    "9d43a5962740cee7fb8b91ceeeb3d73bc234d88e73ca6fa834392e78ad2e8bb5",
    "abd1cddfb31eb2e95d98fe1b3f9b0031ec00e884af9ab7246b2a85e5bc8dac68",
    "25877aaed88def10f5d20c44278c587bd223f1e2dfaf6a495fcee72e61582294",
    "0d1943d38bc265dee8b6b1603a2c49b4ae106f7967e14c20bd081f8d0cd2ba42",
    #[cfg(test)]
    "fe94357763025afcfd3c2bc18e13f64801dc0ae7841d81cd2d9d5d6d064ddc5f", // the tests' old release
];

/// Galacta Mode cannot work when no Project Galacta is installed or only an old release is; not said with another loader on or an unreadable folder
fn needs_galacta(mods: &Path) -> bool {
    let old = |p: &Path| fs::read(p.with_extension("utoc")).is_ok_and(|b| OLD_GALACTA.contains(&sha256(&b).as_str()));
    // one right in Paks loads too. A renamed one is told by what is in it: its .utoc is far under 1 MB, the game's own are not read
    let small = |p: &Path| fs::metadata(p.with_extension("utoc")).is_ok_and(|m| m.len() < 1 << 20);
    let beside = mods.parent().into_iter().flat_map(|p| walkdir::WalkDir::new(p).max_depth(1));
    walkdir::WalkDir::new(mods).into_iter().chain(beside).all(|e| e.is_ok_and(|e| {
        let (n, p) = (e.file_name().to_string_lossy().to_lowercase(), e.path());
        let loader = || n.contains("projectgalacta") || small(p) && crate::xtra_lock::holds_loader(p);
        e.file_type().is_dir() || !n.ends_with(".pak") || !n.contains("projectsigeon") && (!loader() || old(p))
    }))
}

#[tauri::command]
pub async fn setup_needs_galacta(state: State<'_, Arc<Mutex<crate::AppState>>>) -> Result<bool, String> {
    let mods = state.lock().unwrap().game_path.clone();
    crate::blocking(move || Ok(needs_galacta(&mods))).await
}

/// Where Galacta's three files are now: the folder holding !ProjectGalacta_9999999_P.utoc (any ~mods subfolder).
fn find_galacta(mods: &Path) -> Option<PathBuf> {
    find_loader(mods, GALACTA_STEM)
}

/// another loader is on when it mounts mods Galacta's state file does not list; returns the folders looked at and whether each was readable
pub(crate) fn other_loader_on(mods: &Path) -> (bool, Vec<PathBuf>, bool) {
    let mut folders = vec![mods.to_path_buf()]; // also when it is a link
    let whole = std::cell::Cell::new(true);
    let read = |e: walkdir::Result<walkdir::DirEntry>| e.map_err(|_| whole.set(false)).ok();
    let like = |e: &walkdir::DirEntry| {
        let n = e.file_name().to_string_lossy().to_lowercase();
        !e.file_type().is_dir() && n.ends_with(".pak") /* a link to one too */ && n.contains("projectsigeon")
    };
    // a renamed copy too, as long as its name still says what it is, and one right in Paks
    folders.extend(mods.parent().map(Path::to_path_buf));
    let on = walkdir::WalkDir::new(mods).into_iter().filter_map(&read).any(|e| {
        if e.depth() > 0 && e.file_type().is_dir() {
            folders.push(e.path().to_path_buf());
        }
        like(&e)
    }) || mods.parent().is_some_and(|p| walkdir::WalkDir::new(p).max_depth(1).into_iter().filter_map(&read).any(|e| like(&e)));
    (on, folders, whole.get())
}

fn find_loader(mods: &Path, stem: &str) -> Option<PathBuf> {
    find_loader_matching(mods, stem, false)
}

fn find_enabled_loader(mods: &Path, stem: &str) -> Option<PathBuf> {
    find_loader_matching(mods, stem, true).or_else(|| {
        // Older installs can keep a renamed/repacked loader directly in Content/Paks.
        let paks = mods.parent()?;
        let name = stem.trim_start_matches('!').split('_').next()?.to_ascii_lowercase();
        fs::read_dir(paks).ok()?.flatten().find(|entry| {
            let path = entry.path();
            path.extension().is_some_and(|ext| ext.to_string_lossy().eq_ignore_ascii_case("pak"))
                && path.file_stem().is_some_and(|s| s.to_string_lossy().to_ascii_lowercase().contains(&name))
                && path.is_file()
        }).map(|_| paks.to_path_buf())
    })
}

fn find_loader_matching(mods: &Path, stem: &str, enabled_only: bool) -> Option<PathBuf> {
    let mut stack = vec![mods.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for e in entries.flatten() {
            let p = e.path();
            if e.file_type().is_ok_and(|t| t.is_dir() && !t.is_symlink()) {
                stack.push(p);
            } else if p.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(&format!("{stem}.utoc")))
                && (!enabled_only || dir.join(format!("{stem}.pak")).is_file()) {
                return Some(dir);
            }
        }
    }
    None
}

/// The release zip's entries: (file name, bytes), only Galacta's own container files.

fn zip_files(zip: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(zip)).map_err(|e| format!("The download is not a zip: {e}"))?;
    let mut out = Vec::new();
    for i in 0..archive.len() {
        let mut f = archive.by_index(i).map_err(|e| e.to_string())?;
        let Some(name) = f.enclosed_name().and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string())) else { continue };
        if f.is_file() && name.starts_with(GALACTA_STEM) && [".pak", ".ucas", ".utoc"].iter().any(|x| name.ends_with(x)) {
            let mut bytes = Vec::new();
            f.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
            out.push((name, bytes));
        }
    }
    if out.len() != 3 {
        return Err("The loader zip must hold exactly one .pak, .ucas and .utoc set".into());
    }
    Ok(out)
}

/// the installed copy matches when its .ucas and .utoc are byte for byte the same; the .pak may be renamed when switched off
fn matches(dir: &Path, files: &[(String, Vec<u8>)]) -> bool {
    files.iter().filter(|(n, _)| !n.ends_with(".pak")).all(|(n, b)| fs::read(dir.join(n)).is_ok_and(|x| &x == b))
}

/// Writes the release into `target`, moving any older copy (from any folder) to <backups>\<time> first.
fn install_galacta(mods: &Path, target: &Path, files: &[(String, Vec<u8>)], backups: &Path) -> Result<(), String> {
    if !target.starts_with(mods) {
        return Err("The loader goes inside the mods folder".into());
    }
    if find_enabled_loader(mods, OTHER_LOADER).is_some() {
        return Err("Turn off the other mod loader in the Library before installing this one.".into());
    }
    fs::create_dir_all(target).map_err(|e| e.to_string())?;
    if let Some(old) = find_galacta(mods) {
        let backup = backups.join(chrono_stamp());
        fs::create_dir_all(&backup).map_err(|e| e.to_string())?;
        for e in fs::read_dir(&old).map_err(|e| e.to_string())?.flatten() {
            if e.file_name().to_string_lossy().starts_with(GALACTA_STEM) {
                let to = backup.join(e.file_name());
                fs::copy(e.path(), &to).and_then(|_| fs::remove_file(e.path())).map_err(|e| format!("Could not move the old copy: {e}"))?;
            }
        }
    }
    for (name, bytes) in files {
        let tmp = target.join(format!("{name}.part"));
        fs::write(&tmp, bytes).map_err(|e| format!("Could not write {name}: {e}"))?;
        fs::rename(&tmp, target.join(name)).map_err(|e| format!("Could not write {name}: {e}"))?;
    }
    Ok(())
}

fn chrono_stamp() -> String {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs().to_string()).unwrap_or_default()
}

/// download progress: check asks GitHub, download counts bytes of total (0 when unknown), install writes the files
#[derive(Clone, Serialize)]
struct GalactaProgress {
    stage: &'static str,
    done: u64,
    total: u64,
}

fn tell(app: Option<&AppHandle>, stage: &'static str, done: u64, total: u64) {
    if let Some(app) = app {
        let _ = app.emit("galacta-progress", GalactaProgress { stage, done, total });
    }
}

/// The newest release and its mod zip (downloaded once per tag). With `app`, says how the download goes.
async fn latest_release(app: Option<&AppHandle>) -> Result<Release, String> {
    tell(app, "check", 0, 0);
    let client = crate::xtra_update::download_client();
    let json: serde_json::Value = client
        .get(GALACTA_API)
        .header("User-Agent", "repakxtra")
        .send()
        .await
        .map_err(|e| format!("Could not reach GitHub: {e}"))?
        .error_for_status()
        .map_err(|e| format!("GitHub said: {e}"))?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    let tag = json["tag_name"].as_str().unwrap_or("").to_string();
    let asset = json["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|a| a["name"].as_str().is_some_and(|n| n.starts_with("ProjectGalacta") && !n.contains("Companion") && n.ends_with(".zip")))
        .ok_or("The latest release has no Galacta mod zip")?;
    let url = asset["browser_download_url"].as_str().unwrap_or("").to_string();
    let digest = asset["digest"].as_str();
    // Cached per tag: checking again or installing after a check downloads nothing new
    let cache = setup_dir().join(format!("galacta-{}.zip", tag.replace(|c: char| !c.is_ascii_alphanumeric() && c != '.', "_")));
    // a cached file that is not a whole zip (the app closed mid-write), or not the release's file, is downloaded again
    let files = match fs::read(&cache).ok().and_then(|b| cached_files(digest, &b)) {
        Some(files) => files,
        None => {
            let mut resp = client.get(&url).header("User-Agent", "repakxtra").send().await
                .and_then(|r| r.error_for_status()).map_err(|e| format!("Download failed: {e}"))?;
            let total = resp.content_length().unwrap_or(0);
            let mut b = Vec::with_capacity(total.min(1 << 28) as usize);
            let mut told = 0u64;
            tell(app, "download", 0, total);
            while let Some(chunk) = resp.chunk().await.map_err(|e| format!("Download failed: {e}"))? {
                b.extend_from_slice(&chunk);
                let done = b.len() as u64;
                if done - told >= 1 << 18 || done == total {
                    told = done;
                    tell(app, "download", done, total);
                }
            }
            let files = zip_files(&b)?;
            if !digest_matches(digest, &b) {
                return Err(format!("The Project Galacta {tag} download does not match the checksum GitHub lists for it, so nothing was installed. Try again."));
            }
            let _ = fs::create_dir_all(setup_dir());
            let _ = fs::write(&cache, &b);
            files
        }
    };
    Ok((tag, json["published_at"].as_str().unwrap_or("").to_string(), json["body"].as_str().unwrap_or("").to_string(),
        json["html_url"].as_str().unwrap_or("").to_string(), files))
}

/// A cached release zip's files, or None when it is not the release's file or not a whole zip. The digest goes first: it unpacks nothing.
fn cached_files(digest: Option<&str>, zip: &[u8]) -> Option<Vec<(String, Vec<u8>)>> {
    if digest_matches(digest, zip) { zip_files(zip).ok() } else { None }
}

/// Its folder and main file, on or under any off name. None when only the .utoc is left: the game mounts a mod by its main file.
fn galacta_local(mods: &Path) -> Option<(PathBuf, PathBuf)> {
    let dir = find_galacta(mods)?;
    let main = crate::xtra_bundle::mains(&dir.join(format!("{GALACTA_STEM}.pak"))).into_iter().find(|p| p.is_file())?;
    Some((dir, main))
}

/// (tag, published, notes, page, the files `zip_files` took from its zip)
type Release = (String, String, String, String, Vec<(String, Vec<u8>)>);

fn galacta_status(mods: &Path, release: Option<&Release>) -> Result<GalactaStatus, String> {
    let (dir, file) = galacta_local(mods).unzip();
    let mut s = GalactaStatus {
        installed: dir.as_ref().map(|d| d.display().to_string()),
        disabled: file.as_ref().is_some_and(|f| f.extension().is_none_or(|x| x != "pak")),
        file: file.map(|f| f.display().to_string()),
        latest: None, published: None, notes: None, url: None, up_to_date: None,
        other_loader: find_enabled_loader(mods, OTHER_LOADER).map(|_| "Another mod loader".to_string()),
    };
    if let Some((tag, published, notes, url, files)) = release {
        s.up_to_date = dir.as_ref().map(|d| matches(d, files));
        (s.latest, s.published, s.notes, s.url) = (Some(tag.clone()), Some(published.clone()), Some(notes.clone()), Some(url.clone()));
    }
    Ok(s)
}

/// What is installed; with `online`, also the latest release, its notes and whether the installed copy matches it.
#[tauri::command]
pub async fn setup_galacta_status(online: bool, state: State<'_, Arc<Mutex<crate::AppState>>>) -> Result<GalactaStatus, String> {
    let mods = state.lock().unwrap().game_path.clone();
    let release = if online { Some(latest_release(None).await?) } else { None };
    galacta_status(&mods, release.as_ref())
}

/// Installs the latest release into `folder` (a ~mods subfolder; empty = ~mods itself, or where it already is).
#[tauri::command]
pub async fn setup_galacta_install(app: AppHandle, folder: Option<String>, state: State<'_, Arc<Mutex<crate::AppState>>>) -> Result<GalactaStatus, String> {
    let _mutation = crate::xtra_mutation::edit()?;
    crate::xtra_identity::upstream_guard()?; // both apps change the game's files: not while Repak X is open
    if crate::is_game_process_running() {
        return Err("Marvel Rivals is running. Close it first.".into());
    }
    let mods = state.lock().unwrap().game_path.clone();
    if !mods.is_dir() {
        return Err("Set the game mods path in Settings first".into());
    }
    let release = latest_release(Some(&app)).await?;
    tell(Some(&app), "install", 0, 0);
    if crate::xtra_lock::game_open() { // the download took a while
        return Err("Marvel Rivals is running. Close it first.".into());
    }
    let target = match folder.filter(|f| !f.trim().is_empty()) {
        // a subfolder by its relative path ("A/B"), never "..", a drive or an absolute path
        Some(f) if Path::new(&f).components().all(|c| matches!(c, std::path::Component::Normal(_))) => mods.join(f),
        Some(f) => return Err(format!("\"{f}\" is not a folder inside the mods folder")),
        None => find_galacta(&mods).unwrap_or_else(|| mods.clone()),
    };
    install_galacta(&mods, &target, &release.4, &setup_dir().join("backup"))?;
    galacta_status(&mods, Some(&release)) // not asked for again: a dropped connection would call a finished install failed
}

#[cfg(test)]
mod tests {
    #[test]
    fn project_galacta_is_told_by_its_name_and_what_it_holds() {
        let menu = "Marvel/Content/Marvel/UI/WBP_Galacta.uasset";
        let (mods, paks) = ("~mods/Sub/Deeper", ".");
        for (at, name, utoc, on) in [
            (mods, "!ProjectGalacta_9999999_P.pak", Some(menu), true),
            (mods, "ProjectGalacta_9999999_P.pak", Some(menu), true),
            (paks, "PROJECTGALACTA (1).pak", Some(menu), true),
            (mods, "ProjectGalacta_9999999_P.pak", Some("unreadable"), true),
            (mods, "ProjectGalacta_9999999_P.bak_repak", Some(menu), false),
            (mods, "ProjectGalacta_9999999_P.pak", None, false),
            (paks, "ProjectGalactaCompatibilityPatch.pak", None, false),
            (paks, "ProjectGalactaCompatibilityPatch.pak", Some("Marvel/Content/Marvel/Other.uasset"), false),
            (mods, "Some other mod_P.pak", Some("Marvel/Content/Marvel/Other.uasset"), false),
            (mods, "zzMine_9999999_P.pak", Some(menu), true),
            (paks, "zzMine_9999999_P.pak", Some(menu), true),
            (mods, "zzMine_9999999_P.bak_repak", Some(menu), false),
            (mods, "zzMine_9999999_P.pak", Some("unreadable"), false),
            (mods, "!ProjectSigeon_9999999_P.pak", Some(menu), false),
        ] {
            let t = tempfile::tempdir().unwrap();
            let (game, dir) = (t.path().join("Paks"), t.path().join("Paks").join(at));
            std::fs::create_dir_all(game.join("~mods")).unwrap();
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(name), "pak").unwrap();
            if let Some(files) = utoc { std::fs::write(dir.join(name).with_extension("utoc"), files).unwrap(); }
            println!("R {name} {utoc:?} in {at}: {}", super::galacta_checks_mods(&game.join("~mods")));
            assert!(super::galacta_checks_mods(&game.join("~mods")) == on, "{name} {utoc:?} in {at}");
        }
    }

    #[test]
    fn a_galacta_download_must_match_githubs_checksum() {
        let zip = b"release bytes";
        let sum = super::sha256(zip);
        assert!(super::digest_matches(Some(&format!("sha256:{sum}")), zip));
        assert!(super::digest_matches(Some(&format!("sha256:{}", sum.to_uppercase())), zip), "hex case does not matter");
        assert!(!super::digest_matches(Some(&format!("sha256:{sum}")), b"swapped bytes"));
        assert!(super::digest_matches(None, zip), "no digest listed: taken as it is");
    }

    #[test]
    fn only_this_editions_project_loader_is_managed() {
        let stem = super::GALACTA_STEM;
        let short = stem.trim_start_matches('!').split('_').next().unwrap();
        for name in [format!("{stem}.pak"), format!("{stem}.bak_repak"), format!("{stem}.utoc"), format!("{short}.pak"), format!("!{short}_123_P.utoc").to_lowercase()] {
            assert!(super::is_managed_loader(std::path::Path::new(&name)), "{name}");
        }
        for name in [format!("{short}_skin.pak"), format!("{short}_9999999_P_UPDATED.utoc"), "OrdinaryMod.pak".into()] {
            assert!(!super::is_managed_loader(std::path::Path::new(&name)), "{name}");
        }
    }

    use super::*;

    #[test]
    fn a_picked_game_folder_becomes_its_mods_folder() {
        let root = std::env::temp_dir().join(format!("mods-folder-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let game = root.join("MarvelRivals");
        let paks = game.join(r"MarvelGame\Marvel\Content\Paks");
        fs::create_dir_all(&paks).unwrap();
        let mods = paks.join("~mods");
        for pick in [game.clone(), game.join("MarvelGame"), game.join(r"MarvelGame\Marvel"), game.join(r"MarvelGame\Marvel\Content"), paks.clone()] {
            assert_eq!(mods_folder_for(&pick).unwrap(), mods, "picked {}", pick.display());
        }
        assert!(mods.is_dir(), "~mods is created");
        assert_eq!(mods_folder_for(&mods).unwrap(), mods, "the mods folder itself stays");
        let custom = root.join("My mods");
        fs::create_dir_all(&custom).unwrap();
        assert_eq!(mods_folder_for(&custom).unwrap(), custom, "a custom folder stays as picked");
        // A file where ~mods should be: an error, not a folder that cannot hold mods
        let other = root.join(r"Other\Content\Paks");
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("~mods"), b"").unwrap();
        assert!(mods_folder_for(&root.join("Other")).is_err());
        let _ = fs::remove_dir_all(&root);
    }
    use std::io::Write;

    fn temp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("setup-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn bundled_files_are_the_checked_release() {
        assert_eq!(sha256(LOADER_BYTES), "bb8767f918c52a2ad055d2de9baffd2478598643b9894f09abd20d1f1ffd170c");
        assert_eq!(sha256(BYPASS_BYTES), "39a5ec6e27f419e019402a362ad02ea37b1f8f4b3550882ab924ca775d774282");
        assert!(!is_old_bypass(BYPASS_BYTES));
        assert!(LICENSE_TEXT.contains("MIT License"));
    }

    #[test]
    fn bypass_installs_disables_and_removes_only_its_files() {
        let win = temp("bypass");
        assert_eq!(bypass_status(&win).state, "missing");
        fs::create_dir_all(win.join("plugins")).unwrap();
        fs::write(win.join("plugins").join("SigeonLoader.asi"), b"other loader").unwrap();
        fs::write(win.join(LOADER), b"an older loader").unwrap();
        assert_eq!(bypass_status(&win).state, "other");
        bypass_action(&win, "install").unwrap();
        let s = bypass_status(&win);
        assert_eq!(s.state, "installed");
        assert_eq!(fs::read(win.join("dsound.dll.repakxtra-backup")).unwrap(), b"an older loader", "a different loader is kept");
        assert!(is_bundled_bypass(&win.join(LOADER)) && is_bundled_bypass(&win.join("plugins").join(BYPASS)));
        assert!(!is_bundled_bypass(&win.join("dsound.dll.repakxtra-backup")) && !is_bundled_bypass(&win.join("plugins").join("SigeonLoader.asi")));
        bypass_action(&win, "disable").unwrap();
        assert_eq!(bypass_status(&win).state, "disabled");
        bypass_action(&win, "enable").unwrap();
        assert_eq!(bypass_status(&win).state, "installed");
        bypass_action(&win, "remove").unwrap();
        assert_eq!(bypass_status(&win).state, "missing");
        assert!(win.join("plugins").join("SigeonLoader.asi").exists(), "another loader's own files stay");
        assert!(bypass_action(&win, "explode").is_err());
        let _ = fs::remove_dir_all(&win);
    }

    #[test]
    fn an_older_bypass_updates_in_place() {
        let win = temp("bypass-old");
        let (plugins, asi) = (win.join("plugins"), win.join("plugins").join(BYPASS));
        fs::create_dir_all(&plugins).unwrap();
        fs::write(&asi, b"old bypass").unwrap();
        assert_eq!(bypass_status(&win).state, "partial", "no loader: Repair, not Update");
        fs::write(win.join(LOADER), b"someone else's loader").unwrap();
        assert_eq!(bypass_status(&win).state, "outdated", "any loader with the old .asi");
        assert!(is_bundled_bypass(&asi));
        bypass_action(&win, "update").unwrap();
        assert_eq!(fs::read(&asi).unwrap(), BYPASS_BYTES);
        assert_eq!(fs::read(win.join(LOADER)).unwrap(), b"someone else's loader", "update leaves the loader alone");
        assert!(bypass_action(&win, "update").is_err(), "nothing older left to update");
        // switched off, then updated: stays off
        fs::write(win.join(LOADER), LOADER_BYTES).unwrap();
        fs::write(&asi, b"old bypass").unwrap();
        bypass_action(&win, "disable").unwrap();
        assert_eq!(bypass_status(&win).state, "outdated");
        bypass_action(&win, "update").unwrap();
        assert_eq!(bypass_status(&win).state, "disabled");
        // Install and Repair replace the old .asi without a backup, Remove takes it too
        bypass_action(&win, "enable").unwrap();
        fs::write(&asi, b"old bypass").unwrap();
        bypass_action(&win, "install").unwrap();
        assert_eq!(bypass_status(&win).state, "installed");
        assert!(!plugins.join(format!("{BYPASS}.repakxtra-backup")).exists());
        fs::write(&asi, b"old bypass").unwrap();
        bypass_action(&win, "remove").unwrap();
        assert!(!asi.exists() && bypass_status(&win).state == "missing");
        let _ = fs::remove_dir_all(&win);
    }

    #[test]
    fn unreadable_files_are_blocked_not_missing() {
        let win = temp("bypass-blocked");
        fs::create_dir_all(win.join("plugins").join(BYPASS)).unwrap(); // a folder under the name: there but unreadable
        fs::write(win.join(LOADER), LOADER_BYTES).unwrap();
        let s = bypass_status(&win);
        assert_eq!((s.state.as_str(), s.files[1].found.as_str()), ("partial", "blocked"));
        let err = bypass_action(&win, "install").unwrap_err();
        assert!(err.contains(BYPASS) && err.contains("Protection history"), "{err}");
        let _ = fs::remove_dir_all(&win);
    }

    fn release_zip(ucas: &[u8]) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default();
        for (n, b) in [(".pak", &b"pak"[..]), (".ucas", ucas), (".utoc", &b"utoc"[..])] {
            w.start_file(format!("{GALACTA_STEM}{n}"), opts).unwrap();
            w.write_all(b).unwrap();
        }
        w.start_file("readme.txt", opts).unwrap();
        w.finish().unwrap().into_inner()
    }

    #[test]
    fn a_cached_release_is_used_only_when_whole_and_the_releases_own() {
        let zip = release_zip(b"v2");
        let sum = |b: &[u8]| format!("sha256:{}", sha256(b));
        assert_eq!(cached_files(Some(&sum(&zip)), &zip), Some(zip_files(&zip).unwrap()));
        assert_eq!(cached_files(None, &zip), Some(zip_files(&zip).unwrap()), "no digest listed");
        assert_eq!(cached_files(Some(&sum(b"another")), &zip), None);
        let cut = &zip[..zip.len() / 2];
        assert_eq!(cached_files(Some(&sum(cut)), cut), None, "damaged, even with a digest that fits");
        assert_eq!(cached_files(None, cut), None);
    }

    #[test]
    fn loaders_cannot_be_installed_together() {
        let root = tempfile::tempdir().unwrap();
        let other = "!ProjectSigeon_9999999_P";
        for extension in ["pak", "utoc"] {
            fs::write(root.path().join(format!("{other}.{extension}")), b"other loader").unwrap();
        }
        let files = zip_files(&release_zip(b"new loader")).unwrap();
        let result = install_galacta(root.path(), root.path(), &files, &root.path().join("backups"));
        assert!(result.unwrap_err().contains("Turn off the other"));
        assert!(!root.path().join(format!("{GALACTA_STEM}.pak")).exists());
    }

    #[test]
    fn galacta_mode_needs_a_project_galacta_that_is_on_and_new_enough() {
        let root = tempfile::tempdir().unwrap();
        let mods = root.path().join("~mods");
        assert!(!needs_galacta(&mods), "a folder that cannot be read says nothing");
        fs::create_dir_all(mods.join("sub")).unwrap();
        assert!(needs_galacta(&mods), "none installed");
        let put = |ext: &str, bytes: &[u8]| fs::write(mods.join("sub").join(format!("!ProjectGalacta_9999999_P.{ext}")), bytes).unwrap();
        put("utoc", b"a newer release");
        put("bak_repak", b"pak");
        assert!(needs_galacta(&mods), "it is off");
        fs::rename(mods.join("sub/!ProjectGalacta_9999999_P.bak_repak"), mods.join("sub/!ProjectGalacta_9999999_P.pak")).unwrap();
        assert!(!needs_galacta(&mods), "a release this does not know may only not have written its file yet");
        put("utoc", b"old galacta\nWBP_Galacta");
        assert!(needs_galacta(&mods), "only an old release is on");
        fs::write(root.path().join("ProjectGalacta (1).pak"), b"pak").unwrap();
        fs::write(root.path().join("ProjectGalacta (1).utoc"), b"a newer release").unwrap();
        assert!(!needs_galacta(&mods), "a newer one right in Paks is on too");
        fs::remove_file(root.path().join("ProjectGalacta (1).pak")).unwrap();
        for (utoc, needs) in [(&b"Marvel/ProjectGalacta/UI/WBP_Galacta.uasset"[..], false), (b"Mesh.uasset", true), (b"unreadable", true), (b"old galacta\nWBP_Galacta", true)] {
            let at = mods.join(format!("zzMine{}_9999999_P.pak", utoc.len()));
            fs::write(&at, b"").unwrap();
            fs::write(at.with_extension("utoc"), utoc).unwrap();
            assert_eq!(needs_galacta(&mods), needs, "a renamed one, told by its files: {}", String::from_utf8_lossy(utoc));
            fs::remove_file(at).unwrap();
        }
        fs::write(mods.join("!ProjectSigeon_9999999_P.pak"), b"pak").unwrap();
        assert!(!needs_galacta(&mods), "another loader is on: that is what locks every mod");
    }

    #[test]
    fn a_disabled_copy_does_not_hide_an_enabled_loader() {
        let root = tempfile::tempdir().unwrap();
        let other = "!ProjectSigeon_9999999_P";
        // The root is visited first and contains a disabled copy.
        fs::write(root.path().join(format!("{other}.utoc")), b"disabled").unwrap();
        fs::write(root.path().join(format!("{other}.bak_repak")), b"disabled").unwrap();
        let enabled = root.path().join("another-copy");
        fs::create_dir(&enabled).unwrap();
        for extension in ["pak", "utoc"] {
            fs::write(enabled.join(format!("{other}.{extension}")), b"enabled").unwrap();
        }
        assert_eq!(find_enabled_loader(root.path(), other), Some(enabled.clone()));
        let files = zip_files(&release_zip(b"new loader")).unwrap();
        assert!(install_galacta(root.path(), root.path(), &files, &root.path().join("backups")).unwrap_err().contains("Turn off the other"));
        fs::rename(enabled.join(format!("{other}.pak")), enabled.join(format!("{other}.bak_repak"))).unwrap();
        assert!(find_enabled_loader(root.path(), other).is_none());
    }


    #[test]
    fn loaders_in_parent_paks_block_installation_without_writing_files() {
        let root = tempfile::tempdir().unwrap();
        let paks = root.path().join("Content").join("Paks");
        let mods = paks.join("~mods");
        fs::create_dir_all(&mods).unwrap();
        let other = "ProjectSigeon";
        let files = zip_files(&release_zip(b"new loader")).unwrap();
        let target = mods.join("new-loader");
        let backups = root.path().join("backups");
        for filename in [format!("!{other}_9999999_P.pak"), format!("{other}-repacked.PAK")] {
            let active = paks.join(filename);
            fs::write(&active, b"existing loader").unwrap();
            assert!(install_galacta(&mods, &target, &files, &backups).unwrap_err().contains("Turn off the other"));
            assert_eq!(fs::read(&active).unwrap(), b"existing loader");
            assert!(!target.exists() && !backups.exists(), "refusal must not write anything");
            fs::rename(&active, active.with_extension("bak_repak")).unwrap();
        }
        // Disabled parent copies and unrelated retail files must not block installation.
        fs::write(paks.join("pakchunk0-Windows.pak"), b"retail").unwrap();
        install_galacta(&mods, &target, &files, &backups).unwrap();
        assert!(target.join(format!("{GALACTA_STEM}.pak")).exists());
    }

    #[test]
    fn galacta_installs_over_an_old_copy_and_compares() {
        let mods = temp("galacta");
        let sub = mods.join("Galacta");
        fs::create_dir_all(&sub).unwrap();
        for (n, b) in [(".bak_repak", &b"old"[..]), (".ucas", &b"old"[..]), (".utoc", &b"old"[..])] {
            fs::write(sub.join(format!("{GALACTA_STEM}{n}")), b).unwrap();
        }
        let files = zip_files(&release_zip(b"v2")).unwrap();
        assert_eq!(files.len(), 3, "only Galacta's own files");
        assert_eq!(find_galacta(&mods), Some(sub.clone()));
        // off under every name an app gives it: found by that name, so it can be turned on or removed
        for off in ["bak_repak", "pak.bak_repak", "pak_disabled"] {
            let main = sub.join(format!("{GALACTA_STEM}.{off}"));
            fs::rename(galacta_local(&mods).unwrap().1, &main).unwrap();
            let s = galacta_status(&mods, None).unwrap();
            assert_eq!((s.installed, s.file, s.disabled), (Some(sub.display().to_string()), Some(main.display().to_string()), true), "{off}");
        }
        // its main file gone: not installed, so Setup offers Install
        fs::rename(sub.join(format!("{GALACTA_STEM}.pak_disabled")), mods.join("aside")).unwrap();
        assert!(galacta_status(&mods, None).unwrap().installed.is_none());
        fs::rename(mods.join("aside"), sub.join(format!("{GALACTA_STEM}.bak_repak"))).unwrap();
        assert!(!matches(&sub, &files));
        install_galacta(&mods, &mods, &files, &mods.join("backups")).unwrap();
        assert!(fs::read_dir(mods.join("backups")).unwrap().next().is_some(), "the old copy is kept");
        assert_eq!(find_galacta(&mods), Some(mods.clone()), "moved to the folder asked for");
        assert!(!sub.join(format!("{GALACTA_STEM}.bak_repak")).exists(), "the old copy left its folder");
        assert!(matches(&mods, &files));
        let s = galacta_status(&mods, Some(&("v2".into(), String::new(), String::new(), String::new(), files.clone()))).unwrap();
        assert_eq!((s.disabled, s.up_to_date, s.latest.as_deref()), (false, Some(true), Some("v2")));
        assert!(install_galacta(&mods, &std::env::temp_dir(), &files, &mods.join("backups")).is_err(), "never outside the mods folder");
        assert!(zip_files(b"not a zip").is_err());
        let _ = fs::remove_dir_all(&mods);
    }
}
