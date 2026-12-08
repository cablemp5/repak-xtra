//! repakxtra: IoStore extracts through UAssetTool's own command line, built from the same UAssetToolRivals source as the
//! in-process library (build.ps1: uassettool-cli.exe, NativeAOT, no .NET install needed). The library's JSON request
//! extracts packages one at a time; the command line extracts them in parallel. Measured 2026-10-24 on the 374 game
//! materials of a VFX mod with dependencies: 59.5 s through the library, 21.1 s through the command line, all 3,373
//! files byte for byte the same. Everything else stays on the library. When the command line is missing (an old
//! install, a dev build without it) or REPAKXTRA_UAT_CLI=off, the library extracts as before.
//! The command line stays running between extracts (`serve`, see `Server`): opening the game's 23 containers costs
//! about 4 s each time, and a mod's update extracts two to four times. REPAKXTRA_UAT_SERVE=off runs each one-shot.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::vfx_updater::uasset_tool::{VfxUatRequest, VfxUatResponse};

const EXE: &str = "uassettool-cli.exe";
static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Whoever waits for a tool's answer holds this: dropped (a scan stopped by Pause, the game, or an update drops the mod it
/// is on), the work it asked for ends.
pub(crate) struct Asked(std::sync::Arc<std::sync::atomic::AtomicBool>, Option<std::sync::mpsc::Receiver<()>>);
impl Drop for Asked {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
        // until the process it was for has ended: its files are free again, and the next one never starts beside it
        if let Some(ended) = &self.1 {
            let _ = ended.recv_timeout(std::time::Duration::from_secs(2));
        }
    }
}

/// An `Asked`, and what tells its work that nobody waits any more.
pub(crate) fn asked() -> (Asked, impl Fn() -> bool + Send + Sync + Clone + 'static) {
    let gone = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let told = gone.clone();
    (Asked(gone, None), move || told.load(std::sync::atomic::Ordering::Relaxed))
}

/// The command line: beside the app, else the workspace's build (dev copy, tests). None when switched off or missing.
pub(crate) fn cli() -> Option<PathBuf> {
    if std::env::var("REPAKXTRA_UAT_CLI").is_ok_and(|v| v.eq_ignore_ascii_case("off")) {
        return None;
    }
    let beside = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join(EXE)));
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("target").join("uassettool-cli").join("UAssetTool.exe");
    [beside, Some(workspace)].into_iter().flatten().find(|p| p.is_file())
}

/// A run of the command line. The search for a class the game moved costs about 20 CPU seconds and gives the same for the same
/// script objects: it is kept in this file (uassettool-patches 0028), for every process that asks.
fn tool(exe: &Path) -> std::process::Command {
    let mut cmd = std::process::Command::new(exe);
    cmd.env("UASSETTOOL_MOVED", crate::app_dir().join("repakxtra-moved-classes.txt"));
    cmd
}

/// Every file under `dir`, with when it was written.
fn files(dir: &Path) -> Vec<(PathBuf, Option<SystemTime>)> {
    walkdir::WalkDir::new(dir)
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file())
        .map(|e| (e.path().to_path_buf(), e.metadata().ok().and_then(|m| m.modified().ok())))
        .collect()
}

/// An `extract_iostore_legacy` request run through the command line, answered like the library would (`files`: what
/// the call wrote, relative to the output folder). None for any other request, or without the command line.
pub(crate) async fn extract(request: &VfxUatRequest<'_>) -> Option<Result<VfxUatResponse, String>> {
    if request.action != "extract_iostore_legacy" {
        return None;
    }
    let exe = cli()?;
    // one at a time, as the library's calls are: two starting together can trip over the tool's Oodle file
    let one = ONE.lock().await;
    let (Some(paks), Some(out)) = (request.game_paks.clone(), request.output_path.clone()) else { return None };
    let filters = request.filter_patterns.clone().unwrap_or_default();
    let (mod_path, with_deps, no_bulk, may_lack) = (request.mod_path.clone(), request.with_deps.unwrap_or(false), request.no_bulk, request.unnamed);
    let (mut asked, gone) = asked();
    let (ending, ended) = std::sync::mpsc::channel::<()>();
    asked.1 = Some(ended);
    let answer = Some(
        tokio::task::spawn_blocking(move || -> Result<VfxUatResponse, String> {
            // held until the process has ended, also when nobody waits for it any more
            let (_ending, _one) = (ending, one);
            if gone() {
                return Err(GONE.into()); // before it costs anyone the serving command line
            }
            let out_dir = PathBuf::from(&out);
            std::fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
            let before: std::collections::HashMap<PathBuf, Option<SystemTime>> = files(&out_dir).into_iter().collect();
            let mut cmd = tool(&exe);
            cmd.arg("extract_iostore_legacy").arg(&paks).arg(&out_dir).arg("--aes").arg(crate::install_mod::AES_KEY_HEX);
            if with_deps {
                cmd.arg("--with-deps");
            }
            if no_bulk {
                cmd.arg("--no-bulk"); // uassettool-patches 0008: an older command line ignores it and extracts everything
            }
            if let Some(m) = &mod_path {
                cmd.arg("--mod").arg(m);
            }
            // a pattern list too long for a command line goes in a file (the tool reads a .txt as one pattern per line)
            let list = (!filters.is_empty()).then(|| std::env::temp_dir().join(format!("repakxtra-uat-filter-{}-{}.txt", std::process::id(), uniq())));
            if let Some(l) = &list {
                std::fs::write(l, filters.join("\n")).map_err(|e| e.to_string())?;
                cmd.arg("--filter").arg(l);
            }
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000 | 0x0000_4000); // CREATE_NO_WINDOW (no console flashing up), BELOW_NORMAL_PRIORITY_CLASS (the PC stays responsive)
            }
            // the long-lived command line first (the game's containers stay loaded between calls), else a one-shot run
            let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().to_string()).collect();
            let mut one_shot = || run_until(&mut cmd, &gone);
            // only for the game's own Paks folder: the server keeps one folder's containers loaded, and the material
            // check's one-container folders (xtra_vfx_check.rs alone) made the next mod's extract load the whole game again
            // asked again right before it: a request nobody waits for would cost the serving command line
            if gone() {
                list.iter().for_each(|l| { let _ = std::fs::remove_file(l); });
                return Err(GONE.into());
            }
            let game = Path::new(&paks).file_name().is_some_and(|n| n.eq_ignore_ascii_case("Paks"));
            let served = if game { serve(&exe, &args, &gone) } else { None };
            let changed = || files(&out_dir).into_iter().filter(|(p, at)| before.get(p).is_none_or(|old| old != at)).map(|(p, _)| p).collect::<Vec<_>>();
            let ran = match served {
                // a running server that lost the game's class names (seen once, cause not found) writes them as
                // __ScriptImport_<hash>__, which a good extract never does: it stops, and this request runs one-shot
                Some((true, _)) if !may_lack && unnamed(&changed()) => {
                    log::warn!("[uat serve] an extract came back without the game's class names: the command line restarts, and this one runs one-shot");
                    reset();
                    one_shot()
                }
                Some(r) => Ok(r),
                None => one_shot(),
            };
            if let Some(l) = &list {
                let _ = std::fs::remove_file(l);
            }
            if gone() {
                return Err(GONE.into()); // nobody reads it
            }
            let (ok, log) = ran.map_err(|e| format!("[VFX] Could not start {}: {e}", exe.display()))?;
            // its own log, without the key, for a failure's message (never logged whole: it names every package)
            let log = log.replace(crate::install_mod::AES_KEY_HEX, "<key>");
            // a load that went wrong (uassettool-patches 0007): said in the app's log, so its cause shows the next time
            for l in log.lines().filter(|l| l.contains("[serve]") || l.contains("[FZenPackageContext]")) {
                log::warn!("[uat serve] {l}");
            }
            let wrote: Vec<String> = files(&out_dir)
                .into_iter()
                .filter(|(p, at)| before.get(p).is_none_or(|old| old != at))
                .filter_map(|(p, _)| p.strip_prefix(&out_dir).ok().map(|r| r.to_string_lossy().to_string()))
                .collect();
            if !ok {
                let tail: String = log.lines().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join(" ");
                return Ok(VfxUatResponse { success: false, message: format!("Failed to extract IoStore (legacy): {tail}"), data: None });
            }
            let packages = wrote.iter().filter(|f| f.ends_with(".uasset")).count();
            Ok(VfxUatResponse {
                success: true,
                message: format!("Extracted {packages} packages from IoStore"),
                data: Some(serde_json::json!({ "extracted_count": packages, "output_dir": out, "files": wrote })),
            })
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r),
    );
    drop(asked);
    answer
}

/// What a short run of the tool wrote, however it ended (Err: it could not be run). Dropped, it ends.
pub(crate) async fn output(cmd: std::process::Command) -> Result<Vec<u8>, String> {
    let (mut asked, gone) = asked();
    let (ending, ended) = std::sync::mpsc::channel::<()>();
    asked.1 = Some(ended);
    let out = tokio::task::spawn_blocking(move || {
        let _ending = ending;
        run_output(cmd, &gone)
    })
    .await;
    drop(asked);
    Ok(out.map_err(|e| e.to_string())?.map_err(|e| e.to_string())?.ok_or(GONE)?.1)
}

/// Waits until no tool works on anything: the command line, then the library's calls. Not on an async thread.
pub(crate) fn wait_idle() {
    drop(ONE.blocking_lock());
    let _ = uasset_toolkit::invoke_json(r#"{"action":"idle"}"#); // it waits for its turn, and knows no such action
}

/// What an extract nobody waits for any more ends with.
const GONE: &str = "not needed any more";

/// `cmd` run to its end: whether it succeeded, and its log. It is ended when `stop` says so.
fn run_until(cmd: &mut std::process::Command, stop: &dyn Fn() -> bool) -> std::io::Result<(bool, String)> {
    use std::process::Stdio;
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn()?;
    let mut pipe = child.stderr.take();
    // read meanwhile: a full pipe would hold the tool
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = pipe.as_mut().map(|p| std::io::Read::read_to_end(p, &mut out));
        out
    });
    let ok = loop {
        match child.try_wait()? {
            Some(status) => break status.success(),
            None if stop() => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
            None => std::thread::sleep(std::time::Duration::from_millis(20)),
        }
    };
    Ok((ok, String::from_utf8_lossy(&reader.join().unwrap_or_default()).to_string()))
}

/// `uassettool-cli.exe serve`: one request per stdin line, the arguments joined by \x1f (no Windows path holds it),
/// answered by "@@DONE <code>\x1f<log lines>". It keeps the game's containers loaded between requests (a one-shot run
/// spends about 4 s opening them) and exits on its own after 90 s without one, or when the app closes its stdin.
struct Server {
    child: std::process::Child,
    stdin: std::process::ChildStdin,
    /// what it writes, line by line (a reader of its own, so waiting for an answer can end)
    out: std::sync::mpsc::Receiver<Vec<u8>>,
}

static SERVER: std::sync::Mutex<Option<Server>> = std::sync::Mutex::new(None);

/// Each package in the container `utoc` with its class (`list_iostore --types`, about 0.3 s for a mod): (path, class).
/// None without the command line or when it fails.
pub(crate) fn classes(utoc: &Path, paks: &Path) -> Option<Vec<(String, String)>> {
    Some(listing(utoc, paks)?.into_iter().map(|(p, c, _)| (p, c)).collect())
}

/// The packages of `utoc` this game cannot load as they are (uassettool-patches 0021): (path, "damaged") an export
/// without a class, which an earlier update left where the extract could not name it and the game crashes on,
/// (path, "moved") a game class a game update moved to another script package, which an extract now reads at its
/// current place, (path, "stale") a game class the game no longer has where the game's own copy of the package names one
/// it has (0027). None without the command line or when it fails. An older command line marks nothing.
pub(crate) fn class_marks(utoc: &Path, paks: &Path) -> Option<Vec<(String, String)>> {
    Some(listing(utoc, paks)?.into_iter().filter(|(_, _, mark)| !mark.is_empty()).map(|(p, _, mark)| (p, mark)).collect())
}

type Listing = Vec<(String, String, String)>;

#[derive(serde::Serialize, serde::Deserialize, PartialEq, Eq)]
struct ListingKey {
    files: Vec<(PathBuf, u64, SystemTime)>,
    parser: String,
    game: String,
}

/// Never the tool's own file: each app update and each copy of the app has another one, and what the tool reads is the
/// parser's to say (xtra_vfx.rs parser_id, by the tool's source).
fn listing_key(utoc: &Path, paks: &Path, parser: &str) -> Option<ListingKey> {
    let files = files_of(utoc)?;
    let containers = crate::xtra_broken::game_containers(paks);
    if containers.is_empty() { return None; }
    Some(ListingKey { files, parser: parser.into(), game: crate::xtra_broken::build_key(&containers) })
}

/// The container's files, each with its size and time: the .utoc, the .ucas, and every further part.
pub(crate) type Files = Vec<(PathBuf, u64, SystemTime)>;
/// The .utoc's size and time of `files`, as the checks' stores keep them (xtra_broken.rs file_stamp).
pub(crate) fn stamp_of(files: &Files) -> (u64, u64) {
    files.first().map_or((0, 0), |f| (f.1, f.2.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())))
}

pub(crate) fn files_of(utoc: &Path) -> Option<Files> {
    let mut files = Vec::new();
    let mut stamp = |path: &Path| -> Option<()> {
        let m = path.metadata().ok()?;
        files.push((path.to_owned(), m.len(), m.modified().ok()?));
        Some(())
    };
    stamp(utoc)?;
    stamp(&utoc.with_extension("ucas"))?;
    let stem = utoc.file_stem()?.to_str()?;
    for i in 1.. {
        let part = utoc.with_file_name(format!("{stem}_s{i}.ucas"));
        if !part.try_exists().ok()? { break; }
        stamp(&part)?;
    }
    Some(files)
}

fn listings() -> PathBuf {
    crate::app_dir().join("mod-class-listings")
}

/// A mod's saved listing as `parser` reads it: one file per mod and parser, so two copies of the app with different tools
/// keep each other's.
fn listing_file(dir: &Path, utoc: &Path, parser: &str) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    utoc.hash(&mut hash);
    parser.hash(&mut hash);
    dir.join(format!("{:016x}.json", hash.finish()))
}

/// Whether a listing is kept: it names every class (classes_named) and no stale check of it was left unsure (0029).
pub(crate) fn named(lines: &Listing) -> bool {
    classes_named(lines) && !unsure(lines)
}

/// Whether a listing names every class (one it could not name is asked again). A marked package says its own: a class the
/// game moved, or an export left without one, reads as unknown. "unsure" (0029) is no mark here, as main's tool printed none.
pub(crate) fn classes_named(lines: &Listing) -> bool {
    !lines.is_empty() && lines.iter().all(|(_, class, mark)| !mark.is_empty() && mark != "unsure" || !class.is_empty() && !class.to_ascii_lowercase().contains("unknown"))
}

/// Whether a package's stale check could not be made (a game container that could not be opened, uassettool-patches 0029):
/// "unsure", or "moved-unsure" where the tool went on to find a moved class as before. Such a listing is never kept, so it
/// says nothing of a mod without animations (xtra_broken.rs marks_of), and the Mod Updater stops on it (pipeline.ts).
pub(crate) fn unsure(lines: &Listing) -> bool {
    lines.iter().any(|(_, _, mark)| mark.ends_with("unsure"))
}

fn saved_in(dir: &Path, utoc: &Path, key: &ListingKey) -> Option<Listing> {
    let data = std::fs::read(listing_file(dir, utoc, &key.parser)).ok()?;
    let (saved, lines) = serde_json::from_slice::<(ListingKey, Listing)>(&data).ok()?;
    (saved == *key).then_some(lines)
}

fn save_in(dir: &Path, utoc: &Path, key: &ListingKey, lines: &Listing) {
    if std::fs::create_dir_all(dir).is_ok() {
        if let Ok(mut tmp) = tempfile::NamedTempFile::new_in(dir) {
            if serde_json::to_writer(tmp.as_file_mut(), &(key, lines)).is_ok() {
                let _ = tmp.persist(listing_file(dir, utoc, &key.parser));
            }
        }
    }
}

/// The listing of `utoc` when it is already saved: no process runs.
pub(crate) fn saved(utoc: &Path, paks: &Path) -> Option<Listing> {
    saved_in(&listings(), utoc, &listing_key(utoc, paks, crate::xtra_vfx::parser_id())?)
}

/// Once at start: the file v1.0.2 kept them all in (25 MB, nothing reads it any more, and v1.0.2 makes it again), the saved listings of mods that are gone, and the ones named before a file was per parser (nothing
/// reads those again).
pub(crate) fn sweep_listings() {
    let _ = std::fs::remove_file(crate::app_dir().join("repakxtra-mod-classes.json"));
    // what a listing that was ended left of its write (tool)
    for f in std::fs::read_dir(crate::app_dir()).into_iter().flatten().flatten().filter(|f| { let n = f.file_name(); let n = n.to_string_lossy(); n.starts_with("repakxtra-moved-classes.txt.") && n.ends_with(".tmp") }) {
        let _ = std::fs::remove_file(f.path());
    }
    sweep_in(&listings());
}

fn sweep_in(dir: &Path) {
    for file in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")) {
        let key = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice::<(ListingKey, serde::de::IgnoredAny)>(&b).ok()).map(|r| r.0);
        let Some(key) = key else { continue }; // not one this version can read: left alone
        let Some((utoc, ..)) = key.files.first() else { continue };
        // the library it is in, whole: a drive that is out takes every mod with it, and they all come back
        let library = utoc.ancestors().find(|p| p.parent().and_then(Path::file_name).is_some_and(|n| n.eq_ignore_ascii_case("Paks"))).or_else(|| utoc.ancestors().last());
        let gone = matches!(utoc.try_exists(), Ok(false)) && library.is_some_and(Path::is_dir);
        if gone || listing_file(dir, utoc, &key.parser) != file {
            let _ = std::fs::remove_file(&file);
        }
    }
}

pub(crate) fn listing(utoc: &Path, paks: &Path) -> Option<Listing> {
    listing_until(utoc, paks, &|| false).unwrap_or_default()
}

/// How many listings run at once, whoever asks. Each is a process of its own that loads the game's class names.
pub(crate) const LISTERS: usize = 3;
static RUNNING: (std::sync::Mutex<usize>, std::sync::Condvar) = (std::sync::Mutex::new(0), std::sync::Condvar::new());

/// One of the LISTERS places, until dropped. None: `stop` said so while it waited for one.
struct Place;
impl Place {
    fn take(stop: &dyn Fn() -> bool) -> Option<Place> {
        let mut n = RUNNING.0.lock().unwrap_or_else(|e| e.into_inner());
        while *n >= LISTERS {
            if stop() {
                return None;
            }
            n = RUNNING.1.wait_timeout(n, std::time::Duration::from_millis(50)).unwrap_or_else(|e| e.into_inner()).0;
        }
        *n += 1;
        Some(Place)
    }
}
impl Drop for Place {
    fn drop(&mut self) {
        *RUNNING.0.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
        RUNNING.1.notify_one();
    }
}

/// What `cmd` wrote, when it ended well (None inside: it did not). None: `stop` said so while it ran, and it was ended.
fn output_until(cmd: std::process::Command, stop: &dyn Fn() -> bool) -> Option<Option<Vec<u8>>> {
    match run_output(cmd, stop) {
        Ok(ran) => ran.map(|(ok, out)| Some(out).filter(|_| ok)),
        Err(_) => Some(None),
    }
}

/// Whether `cmd` ended well, and what it wrote. None: `stop` said so while it ran, and it was ended.
fn run_output(mut cmd: std::process::Command, stop: &dyn Fn() -> bool) -> std::io::Result<Option<(bool, Vec<u8>)>> {
    use std::process::Stdio;
    if stop() {
        return Ok(None);
    }
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let mut pipe = child.stdout.take();
    // read meanwhile: a full pipe would hold the tool
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        pipe.as_mut().map_or(Ok(0), |p| std::io::Read::read_to_end(p, &mut out)).map(|_| out)
    });
    let ended = loop {
        match child.try_wait()? {
            Some(status) => break status.success(),
            None if stop() => {
                let _ = child.kill();
                let _ = child.wait();
                return Ok(None);
            }
            None => std::thread::sleep(std::time::Duration::from_millis(50)),
        }
    };
    let out = reader.join().unwrap_or_else(|_| Err(std::io::Error::other("its output could not be read")))?;
    Ok(Some((ended, out)))
}

/// `listing`, for a pass in the background: None when `stop` ended it (a few seconds a mod, so Pause never waits for one).
pub(crate) fn listing_until(utoc: &Path, paks: &Path, stop: &dyn Fn() -> bool) -> Option<Option<Listing>> {
    let Some(exe) = cli() else { return Some(None) };
    let parser = crate::xtra_vfx::parser_id();
    let key = listing_key(utoc, paks, parser);
    if let Some(lines) = key.as_ref().and_then(|k| saved_in(&listings(), utoc, k)) {
        return Some(Some(lines));
    }
    let mut cmd = tool(&exe);
    cmd.arg("list_iostore").arg(utoc).arg("--types").arg("--class-marks").arg("--game-paks").arg(paks);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000 | 0x0000_4000); // CREATE_NO_WINDOW, BELOW_NORMAL_PRIORITY_CLASS
    }
    let place = Place::take(stop)?;
    // through a listing server (0030): the process start and the game's class names once, not for every mod
    let args: Option<Vec<String>> = cmd.get_args().map(|a| a.to_str().map(String::from)).collect();
    let out = match args.and_then(|args| list_served(&exe, &args, stop)) {
        Some(out) => Some(out),
        None if stop() => None,
        None => output_until(cmd, stop),
    };
    drop(place);
    let Some(out) = out? else { return Some(None) };
    let lines: Vec<_> = String::from_utf8_lossy(&out).lines().filter_map(class_line).collect();
    if named(&lines) {
        // a parser that could not be read has another id at each start: nothing would ever read such a file
        if let Some(key) = key.filter(|k| !parser.starts_with(crate::xtra_vfx::NO_PARSER) && listing_key(utoc, paks, parser).as_ref() == Some(k)) {
            save_in(&listings(), utoc, &key, &lines);
        }
    }
    Some(Some(lines))
}

/// One listing line: `  ../../../Marvel/Content/X/MI_A.uasset [no bulk]  <MaterialInstanceConstant>  (export=1b)`, with
/// `  !moved`, `  !damaged`, or `  !stale` after the class when the listing marks it.
fn class_line(line: &str) -> Option<(String, String, String)> {
    let (path, rest) = line.trim_start().split_once(" [")?;
    let (class, after) = rest.split_once("]")?.1.split_once('<')?.1.split_once('>')?;
    let mark = after.split_whitespace().next().and_then(|w| w.strip_prefix('!')).unwrap_or_default();
    Some((path.to_string(), class.to_string(), mark.to_string()))
}

fn start(exe: &Path) -> std::io::Result<Server> {
    let mut cmd = tool(exe);
    cmd.arg("serve");
    server_of(cmd)
}

fn server_of(mut cmd: std::process::Command) -> std::io::Result<Server> {
    use std::process::Stdio;
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000 | 0x0000_4000); // CREATE_NO_WINDOW, BELOW_NORMAL_PRIORITY_CLASS
    }
    let mut child = cmd.spawn()?;
    let (stdin, out) = (child.stdin.take(), child.stdout.take());
    match (stdin, out) {
        (Some(stdin), Some(out)) => {
            let (tx, lines) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let mut out = std::io::BufReader::new(out);
                let mut line = Vec::new();
                // bytes, not a String: its log tail is in the console's code page (a user name like Jürgen is not UTF-8)
                while std::io::BufRead::read_until(&mut out, b'\n', &mut line).is_ok_and(|n| n > 0) && tx.send(std::mem::take(&mut line)).is_ok() {}
            });
            Ok(Server { child, stdin, out: lines })
        }
        _ => {
            let _ = child.kill();
            Err(std::io::Error::other("no pipes"))
        }
    }
}

fn ask(s: &mut Server, line: &str, stop: &dyn Fn() -> bool) -> std::io::Result<(bool, String)> {
    ask_lines(s, line, None, stop).map(|(ok, _, log)| (ok, log))
}

/// `ask`, with what the request wrote before its done line (a listing's lines, newlines kept: the bytes a one-shot run writes).
/// `token`: the request's own (0030), which its done line repeats ("@@DONE:<token> "), so no line it writes can end it.
fn ask_lines(s: &mut Server, line: &str, token: Option<&str>, stop: &dyn Fn() -> bool) -> std::io::Result<(bool, Vec<u8>, String)> {
    use std::io::Write;
    use std::sync::mpsc::RecvTimeoutError;
    s.stdin.write_all(line.as_bytes())?;
    s.stdin.write_all(b"\n")?;
    s.stdin.flush()?;
    let mut wrote = Vec::new();
    loop {
        let line = match s.out.recv_timeout(std::time::Duration::from_millis(50)) {
            Ok(line) => line,
            Err(RecvTimeoutError::Timeout) if stop() => return Err(std::io::Error::other(GONE)),
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return Err(std::io::Error::other("the command line closed")),
        };
        if stop() {
            return Err(std::io::Error::other(GONE));
        }
        // a line without its end only comes when the command line closed in the middle of it: no answer, even one that reads as done
        if !line.ends_with(b"\n") {
            return Err(std::io::Error::other("the command line closed"));
        }
        let text = String::from_utf8_lossy(&line);
        let answer = match token {
            // (or a command line without 0030, which answers a listing untagged that it serves extracts only: list_served then runs it one-shot)
            Some(t) => text.strip_prefix(&format!("@@DONE:{t} ")).and_then(|rest| done(&format!("@@DONE {rest}")))
                .or_else(|| done(&text).filter(|(ok, log)| !ok && log.contains("serve runs extract_iostore_legacy only"))),
            None => done(&text),
        };
        if let Some((ok, log)) = answer {
            return Ok((ok, wrote, log));
        }
        wrote.extend_from_slice(&line);
    }
}

/// The listing servers (serve asked for list_iostore, uassettool-patches 0030), never the extracts' SERVER, so a listing does not
/// wait behind an extract: at most one for each LISTERS place, each listing mod after mod with the game's class names read once.
static LIST_SERVERS: std::sync::Mutex<Vec<Server>> = std::sync::Mutex::new(Vec::new());

/// The listing `args` (list_iostore) through a listing server: what it wrote, when it succeeded (None inside: it did not, as a one-shot
/// run that fails). None: `stop` said so (it was ended), or no server could take it (an older command line, one that broke): the caller
/// runs it one-shot.
fn list_served(exe: &Path, args: &[String], stop: &dyn Fn() -> bool) -> Option<Option<Vec<u8>>> {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    static CANNOT: AtomicBool = AtomicBool::new(false);
    // servers that broke one after the other (not stopped): at two, this command line does not serve listings for the session
    static BROKE: AtomicUsize = AtomicUsize::new(0);
    if stop() || CANNOT.load(Ordering::Relaxed) || std::env::var("REPAKXTRA_UAT_SERVE").is_ok_and(|v| v.eq_ignore_ascii_case("off")) || args.iter().any(|a| a.contains('\x1f') || a.contains('\n')) {
        return None;
    }
    let idle = LIST_SERVERS.lock().unwrap_or_else(|e| e.into_inner()).pop();
    // (one that exited after idling 90 s is started again)
    let mut s = match idle.map(|mut s| (matches!(s.child.try_wait(), Ok(None)), s)) {
        Some((true, s)) => s,
        _ => start(exe).ok()?,
    };
    // a token of this request alone (no listing line can be its done line)
    let token = format!("{:016x}", std::hash::BuildHasher::hash_one(&std::collections::hash_map::RandomState::new(), std::time::SystemTime::now()));
    let line = args.iter().map(String::as_str).chain(["--serve-token", &token]).collect::<Vec<_>>().join("\x1f");
    match ask_lines(&mut s, &line, Some(&token), stop) {
        // an older command line serves extracts only: every listing runs one-shot from now on
        Ok((false, _, log)) if log.contains("serve runs extract_iostore_legacy only") => {
            CANNOT.store(true, Ordering::Relaxed);
            let _ = s.child.kill();
            let _ = s.child.wait();
            None
        }
        Ok((ok, wrote, log)) => {
            BROKE.store(0, Ordering::Relaxed);
            // one whose listing named no class (its decompressor or the game's class names failed to load, which it remembers) is not
            // kept: the next listing starts a fresh one, as a one-shot run would
            // (nor one that said it ends after this answer, 0031: its decompressor failed to load)
            if ok && !spent(&wrote) && !log.contains(ENDS) {
                LIST_SERVERS.lock().unwrap_or_else(|e| e.into_inner()).push(s);
            } else {
                let _ = s.child.kill();
                let _ = s.child.wait();
            }
            Some(Some(wrote).filter(|_| ok))
        }
        Err(_) => {
            let _ = s.child.kill();
            let _ = s.child.wait();
            if !stop() && BROKE.fetch_add(1, Ordering::Relaxed) + 1 >= 2 {
                CANNOT.store(true, Ordering::Relaxed);
            }
            None
        }
    }
}

/// What a listing server's done line carries when it ends after that answer (uassettool-patches 0031).
const ENDS: &str = "@@ENDS";

/// Whether a listing server is not kept after `wrote` (its listing): one that named a class unknown (a marked package names its own),
/// or could not read a game copy (unsure, 0029), as its decompressor may have failed to load, which it remembers (it also ends itself
/// then, 0031).
fn spent(wrote: &[u8]) -> bool {
    let lines: Listing = String::from_utf8_lossy(wrote).lines().filter_map(class_line).collect();
    !classes_named(&lines) || unsure(&lines)
}

/// A serve reply line, "@@DONE <code>\x1f<log lines>": whether it succeeded, and the log lines. None for any other line.
fn done(line: &str) -> Option<(bool, String)> {
    let rest = line.trim_end().strip_prefix("@@DONE ")?;
    let mut parts = rest.split('\x1f');
    let code = parts.next().unwrap_or("1");
    Some((code == "0", parts.collect::<Vec<_>>().join("\n")))
}

/// The request through the long-lived command line, started when there is none (or it exited after idling), tried
/// on a fresh one once more if it fails. None when it cannot serve (an older command line without `serve`): the
/// caller runs it one-shot as before.
/// `stop`: nobody waits for the answer any more. It is ended in the middle, and starts again for the next request.
fn serve(exe: &Path, args: &[String], stop: &dyn Fn() -> bool) -> Option<(bool, String)> {
    use std::sync::atomic::{AtomicBool, Ordering};
    static CANNOT: AtomicBool = AtomicBool::new(false);
    if CANNOT.load(Ordering::Relaxed) || std::env::var("REPAKXTRA_UAT_SERVE").is_ok_and(|v| v.eq_ignore_ascii_case("off")) || args.iter().any(|a| a.contains('\x1f') || a.contains('\n')) {
        return None;
    }
    let line = args.join("\x1f");
    let mut slot = SERVER.lock().unwrap_or_else(|e| e.into_inner());
    for _ in 0..2 {
        if slot.as_mut().is_none_or(|s| !matches!(s.child.try_wait(), Ok(None))) {
            *slot = start(exe).ok();
        }
        let s = slot.as_mut()?;
        match ask(s, &line, stop) {
            Ok(r) => return Some(r),
            Err(_) => {
                let _ = s.child.kill();
                let _ = s.child.wait();
                *slot = None;
                if stop() {
                    return Some((false, GONE.into())); // ended here: not a command line that cannot serve
                }
            }
        }
    }
    // the second try failed too: this command line cannot serve, the rest of this session runs one-shot
    CANNOT.store(true, Ordering::Relaxed);
    None
}

/// Whether any of `written` (an extract's files) names a class as __ScriptImport_<hash>__: the converter could not name the
/// game's classes. A good extract has none (0 of 1,421 files in a deep one, 2026-10-24). Only the .uasset headers hold
/// the import names.
fn unnamed(written: &[PathBuf]) -> bool {
    const MARK: &[u8] = b"__ScriptImport_";
    written
        .iter()
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("uasset")))
        .any(|p| std::fs::read(p).is_ok_and(|b| b.windows(MARK.len()).any(|w| w == MARK)))
}

/// Stops the long-lived command line: the next extract starts a fresh one, which loads the game's containers again.
/// shortcut: what leaves a running one unable to name classes is not known (seen once in the dev copy, not reproduced by
/// replaying the layout scan's requests); find it if the "[uat serve]" warning shows in a log.
pub(crate) fn reset() {
    if let Some(mut s) = SERVER.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let _ = s.child.kill();
        let _ = s.child.wait();
    }
    end_listers();
}

/// The idle listing servers ended (one at work ends itself once it idles 90 s, or when its stop asks).
fn end_listers() {
    for mut s in std::mem::take(&mut *LIST_SERVERS.lock().unwrap_or_else(|e| e.into_inner())) {
        let _ = s.child.kill();
        let _ = s.child.wait();
    }
}

/// `reset`, unless it is working on a request right now (a built-in's build, say): that one ends by itself once it idles.
/// Never waits for it.
pub(crate) fn reset_idle() {
    if let Some(mut s) = SERVER.try_lock().ok().and_then(|mut slot| slot.take()) {
        let _ = s.child.kill();
        let _ = s.child.wait();
    }
    end_listers();
}

fn uniq() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    N.fetch_add(1, Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listing_key_changes_with_companion_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let utoc = root.join("mod.utoc");
        let data = utoc.with_extension("ucas");
        for path in [&utoc, &data, &root.join("global.utoc")] {
            std::fs::write(path, b"original").unwrap();
        }
        let original = listing_key(&utoc, root, "p").unwrap();
        assert_eq!(files_of(&utoc).map(|f| stamp_of(&f)), crate::xtra_broken::file_stamp(&utoc), "the checks' own stamp");
        std::fs::write(&data, b"replacement").unwrap();
        let replaced = listing_key(&utoc, root, "p").unwrap();
        assert!(original != replaced);
        std::fs::write(root.join("mod_s1.ucas"), b"partition").unwrap();
        assert!(Some(replaced) != listing_key(&utoc, root, "p"));
    }

    /// A mod, the game's container, and a folder for the saved listings.
    fn library() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let mods = dir.path().join("Paks").join("~mods");
        std::fs::create_dir_all(&mods).unwrap();
        let utoc = mods.join("A_P.utoc");
        for path in [&utoc, &utoc.with_extension("ucas"), &dir.path().join("Paks").join("global.utoc")] {
            std::fs::write(path, b"x").unwrap();
        }
        let saved = dir.path().join("listings");
        (dir, utoc, saved)
    }

    #[test]
    fn a_saved_listing_is_kept_by_parser_and_never_by_the_tools_own_file() {
        let (dir, utoc, saved) = library();
        let paks = dir.path().join("Paks");
        let of = |parser: &str| listing_key(&utoc, &paks, parser).unwrap();
        let lines = |c: &str| vec![("A".to_string(), c.to_string(), String::new())];
        // the app updated, or another copy of it, with the same tool inside: nothing of either exe is in the key
        assert!(of("one").files.iter().all(|f| f.0.extension().is_none_or(|x| x != "exe")));
        save_in(&saved, &utoc, &of("one"), &lines("One"));
        save_in(&saved, &utoc, &of("two"), &lines("Two"));
        assert_eq!(saved_in(&saved, &utoc, &of("one")), Some(lines("One")), "a copy with another tool kept this one's");
        assert_eq!(saved_in(&saved, &utoc, &of("two")), Some(lines("Two")));
        assert_eq!(saved_in(&saved, &utoc, &of("three")), None);
        std::fs::write(utoc.with_extension("ucas"), b"another version").unwrap();
        assert_eq!(saved_in(&saved, &utoc, &of("one")), None, "the mod changed");
    }

    #[test]
    fn a_marked_package_without_a_class_does_not_keep_a_listing_from_being_saved() {
        let line = |c: &str, m: &str| ("A".to_string(), c.to_string(), m.to_string());
        assert!(named(&vec![line("AnimMontage", ""), line("unknown", "damaged"), line("unknown", "moved"), line("", "damaged"), line("unknown", "stale")]));
        for bad in [vec![], vec![line("unknown", "")], vec![line("", ""), line("AnimMontage", "")]] {
            assert!(!named(&bad), "{bad:?}");
        }
        for bad in [vec![line("AnimMontage", ""), line("AnimMontage", "unsure")], vec![line("unknown", "moved-unsure")]] {
            assert!(!named(&bad) && unsure(&bad) && classes_named(&bad), "the stale check could not be made, its classes are named: {bad:?}");
        }
        for bad in [vec![line("unknown", "unsure")], vec![line("AnimMontage", "moved"), line("", "unsure")]] {
            assert!(!classes_named(&bad), "unsure names no class, as main's tool printed no mark: {bad:?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_tool_is_ended_at_once_when_it_may_not_run() {
        let cmd = |args: &[&str]| { let mut c = crate::hidden_command("cmd"); c.arg("/c").args(args); c };
        let say = output_until(cmd(&["for /L %i in (1,1,20000) do @echo a long line of output"]), &|| false);
        assert!(say.flatten().is_some_and(|o| o.len() > 400_000), "more than a pipe holds");
        assert_eq!(output_until(cmd(&["exit 1"]), &|| false), Some(None), "it failed");
        let t = std::time::Instant::now();
        // the process itself, not a shell around it: `ping` waits a second between its lines
        let mut long = crate::hidden_command("ping");
        long.args(["-n", "30", "127.0.0.1"]);
        assert_eq!(output_until(long, &|| t.elapsed().as_millis() > 300), None);
        assert!(t.elapsed().as_secs() < 5, "{:?}", t.elapsed());
    }

    #[cfg(windows)]
    #[test]
    fn a_request_nobody_waits_for_any_more_ends() {
        let ping = || { let mut c = crate::hidden_command("ping"); c.args(["-n", "30", "127.0.0.1"]); c };
        let t = std::time::Instant::now();
        let late = |ms: u128| move || t.elapsed().as_millis() > ms;
        assert!(!run_until(&mut ping(), &late(200)).unwrap().0, "a one-shot run");
        assert!(run_output(crate::hidden_command("no such program"), &|| true).unwrap().is_none(), "never started for nobody");
        assert!(run_until(crate::hidden_command("cmd").args(["/c", "echo said 1>&2"]), &|| false).is_ok_and(|(ok, log)| ok && log.contains("said")));
        // a serving one, which writes lines and never answers
        let mut s = server_of(ping()).unwrap();
        assert_eq!(ask(&mut s, "x", &late(600)).unwrap_err().to_string(), GONE);
        let _ = s.child.kill();
        assert!(s.child.wait().is_ok() && ask(&mut s, "x", &|| false).is_err(), "and one that closed is told apart");
        // Process startup can take over ten seconds on a busy machine.
        assert!(t.elapsed().as_secs() < 30, "{:?}", t.elapsed());
        // whoever waits goes: the work hears it
        let (here, gone) = asked();
        assert!(!gone());
        drop(here);
        assert!(gone());
    }

    #[test]
    fn three_listings_run_at_once_whoever_asks() {
        let held: Vec<Place> = (0..LISTERS).map(|_| Place::take(&|| false).unwrap()).collect();
        let t = std::time::Instant::now();
        assert!(Place::take(&|| t.elapsed().as_millis() > 150).is_none(), "Pause while it waits for a place");
        let waits = std::thread::spawn(|| Place::take(&|| false).is_some());
        drop(held);
        assert!(waits.join().unwrap());
        assert_eq!(*RUNNING.0.lock().unwrap(), 0);
    }

    #[test]
    fn the_start_sweep_drops_the_old_naming_and_mods_that_are_gone() {
        let (dir, utoc, saved) = library();
        let paks = dir.path().join("Paks");
        let key = |u: &Path, parser: &str| listing_key(u, &paks, parser).unwrap();
        save_in(&saved, &utoc, &key(&utoc, "one"), &Vec::new());
        save_in(&saved, &utoc, &key(&utoc, "two"), &Vec::new());
        // the old naming: the exe first in the key, one file per mod
        let exe = (dir.path().join(EXE), 1, SystemTime::UNIX_EPOCH);
        let old = ListingKey { files: [exe].into_iter().chain(key(&utoc, "one").files).collect(), ..key(&utoc, "one") };
        std::fs::write(saved.join("0205bd70acd2ca1a.json"), serde_json::to_vec(&(&old, Listing::new())).unwrap()).unwrap();
        // a mod since deleted, and one in a library that is out of reach (its drive)
        let gone = utoc.with_file_name("Gone_P.utoc");
        let out = dir.path().join("Out").join("Paks").join("~mods").join("B_P.utoc");
        for u in [&gone, &out] {
            let k = ListingKey { files: vec![(u.clone(), 1, SystemTime::UNIX_EPOCH)], parser: "one".into(), game: String::new() };
            save_in(&saved, u, &k, &Vec::new());
        }
        std::fs::write(saved.join("not-one-of-these.json"), b"{}").unwrap();
        sweep_in(&saved);
        let mut left: Vec<_> = std::fs::read_dir(&saved).unwrap().flatten().map(|e| e.path()).collect();
        left.sort();
        let mut want = vec![listing_file(&saved, &utoc, "one"), listing_file(&saved, &utoc, "two"), listing_file(&saved, &out, "one"), saved.join("not-one-of-these.json")];
        want.sort();
        assert_eq!(left, want);
    }

    #[test]
    fn a_listing_line_gives_the_package_and_its_class() {
        let l = "  ../../../Marvel/Content/Marvel/UI/Materials/Battle/PP_Sceen_Effect_Dying_Ins.uasset [no bulk]  <MaterialInstanceConstant>  (export=2,793b)";
        assert_eq!(class_line(l), Some(("../../../Marvel/Content/Marvel/UI/Materials/Battle/PP_Sceen_Effect_Dying_Ins.uasset".into(), "MaterialInstanceConstant".into(), String::new())));
        let marked = "  ../../../Marvel/Content/Marvel/Characters/1026/1026001/Animations/Emotes/Emote_1_MT.uasset [no bulk]  <AnimMontage>  !damaged  (export=3,096b)";
        assert_eq!(class_line(marked).map(|(_, c, m)| (c, m)), Some(("AnimMontage".into(), "damaged".into())), "a mark follows the class");
        let stale = "  ../../../Marvel/Content/Marvel/Characters/1026/1026001/Animations/Emotes/Emote_10265012050_Lobby_MT.uasset [no bulk]  <AnimMontage>  !stale  (export=6,120b)";
        assert_eq!(class_line(stale).map(|(_, c, m)| (c, m)), Some(("AnimMontage".into(), "stale".into())), "a real stale line (0027)");
        assert_eq!(class_line("  Summary: 4 packages, 0 with .ubulk"), None);
        assert_eq!(class_line("=== Patch_-Windows_1.1.3984769_P.utoc ==="), None);
    }

    #[test]
    fn an_extract_without_class_names_is_told_apart() {
        let dir = tempfile::tempdir().unwrap();
        let (good, bad, data) = (dir.path().join("MI_A.uasset"), dir.path().join("MI_B.uasset"), dir.path().join("MI_B.uexp"));
        std::fs::write(&good, b"..MaterialInstanceConstant../Script/Engine..").unwrap();
        std::fs::write(&bad, b"..__ScriptImport_7F7253AB5570E48F__..").unwrap();
        std::fs::write(&data, b"..__ScriptImport_..").unwrap();
        assert!(!unnamed(&[good.clone(), data.clone()]), "named classes, and export data is not looked at");
        assert!(unnamed(&[good, bad]));
    }

    #[test]
    fn a_listing_server_is_kept_only_after_a_listing_that_named_and_read_everything() {
        let l = |c: &str, m: &str| format!("  ../../../Marvel/Content/A/{c}_X.uasset [no bulk]  <{c}>{m}  (export=1b)\n");
        assert!(!spent(format!("=== a.utoc ===\n{}{}", l("AnimMontage", ""), l("Texture2D", "")).as_bytes()));
        assert!(!spent(l("unknown", "  !moved").as_bytes()), "a marked package names its own");
        assert!(spent(l("unknown", "").as_bytes()), "a class it could not name");
        assert!(spent(l("AnimMontage", "  !unsure").as_bytes()) && spent(l("AnimMontage", "  !moved-unsure").as_bytes()), "a game copy it could not read");
        assert!(!spent(format!("  ../../../Marvel/Content/unsure /A.uasset [no bulk]  <Texture2D>  (export=1b)\n").as_bytes()), "a path is no mark");
    }

    #[test]
    fn a_serve_reply_is_its_done_line_and_nothing_else() {
        assert_eq!(done("Loading game containers from: C:/Paks"), None, "its own output before the answer is skipped");
        assert_eq!(done("@@DONE 0\x1f\r\n"), Some((true, String::new())));
        assert_eq!(done("@@DONE 1\x1fa\x1fb\r\n"), Some((false, "a\nb".to_string())));
        assert!(done("@@DONE 0\x1fa\x1f@@ENDS\r\n").is_some_and(|(ok, log)| ok && log.contains(ENDS)), "a server that ends after its answer (0031)");
        // a log line in another code page arrives lossy, and the answer still reads
        let bytes = b"@@DONE 1\x1f[Filter] C:\\Users\\J\xfcrgen\n";
        assert_eq!(done(&String::from_utf8_lossy(bytes)).map(|(ok, _)| ok), Some(false));
    }

    /// The long-lived command line gives the same files as one-shot runs, for a mod, another mod, then the first again
    /// (each request works on its own copy of the game's index: a mod loaded by one never shows in the next).
    ///   UAT_SAME_A=<mod.utoc> UAT_SAME_B=<mod.utoc> [UAT_SAME_PAKS=<Paks>] cargo test -p repak-x --bin REPAK-X serve_matches -- --ignored --nocapture
    #[test]
    #[ignore]
    fn serve_matches_one_shot_extracts() {
        let paks = std::env::var("UAT_SAME_PAKS").unwrap_or_else(|_| r"C:\Program Files (x86)\Steam\steamapps\common\MarvelRivals\MarvelGame\Marvel\Content\Paks".into());
        let mods = [std::env::var("UAT_SAME_A").expect("UAT_SAME_A"), std::env::var("UAT_SAME_B").expect("UAT_SAME_B")];
        let base = std::env::temp_dir().join(format!("xuat-same-{}", std::process::id()));
        let rt = tokio::runtime::Runtime::new().unwrap();
        let digest = |dir: &Path| -> std::collections::BTreeMap<String, Vec<u8>> {
            files(dir).into_iter().map(|(p, _)| (p.strip_prefix(dir).unwrap().to_string_lossy().to_string(), std::fs::read(&p).unwrap())).collect()
        };
        let mut runs = Vec::new();
        for serve in [false, true] {
            // read per request (serve() checks it each time)
            std::env::set_var("REPAKXTRA_UAT_SERVE", if serve { "on" } else { "off" });
            let mut got = Vec::new();
            for (i, m) in [&mods[0], &mods[1], &mods[0]].into_iter().enumerate() {
                let out = base.join(format!("{serve}-{i}"));
                let req = VfxUatRequest { action: "extract_iostore_legacy", game_paks: Some(paks.clone()), mod_path: Some(m.clone()), output_path: Some(out.to_string_lossy().to_string()), with_deps: Some(false), ..Default::default() };
                let r = rt.block_on(extract(&req)).expect("uassettool-cli.exe is not built").unwrap();
                assert!(r.success, "{}", r.message);
                got.push(digest(&out));
            }
            runs.push(got);
        }
        let _ = std::fs::remove_dir_all(&base);
        for i in 0..3 {
            assert!(!runs[0][i].is_empty(), "request {i} wrote nothing");
            assert!(runs[0][i] == runs[1][i], "request {i}: serve wrote other files than a one-shot run");
        }
    }
}
