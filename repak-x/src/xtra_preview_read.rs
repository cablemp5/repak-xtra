//! Answers the preview generator's reading requests with the app's own readers (REPAKXTRA_NATIVE_PREVIEWS, xtra_switches.rs), and leaves what they do not know in full to the kit's.

use std::collections::{BTreeMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant, SystemTime};

use rayon::prelude::*;
use serde_json::{json, Value};

use crate::xtra_iostore_read::{Container, Index};
use crate::xtra_preview_json::{mods, no, Assets, Files, Layouts, Res};

const SWITCH: &str = "REPAKXTRA_NATIVE_PREVIEWS";

pub(crate) fn enabled() -> bool {
    crate::xtra_switches::on(SWITCH)
}

/// What the game holds: its files, and how its classes are laid out.
pub(crate) type Game = (Arc<Index>, Arc<Layouts>);
/// The files of a run's mods as they were when opened.
type Stamp = Vec<(PathBuf, u64, Option<SystemTime>)>;

pub(crate) struct Reader {
    paks: PathBuf,
    usmap: PathBuf,
    /// every file it writes is in here
    work: PathBuf,
    /// the kit's library that unpacks clips
    clips: PathBuf,
    key: [u8; 32],
    game: OnceLock<Res<Game>>,
    /// the mods opened last, and the game alone
    open: Mutex<Vec<(Stamp, Arc<Assets>)>>,
    /// its run is over: nothing more is read or written
    over: AtomicBool,
    /// read by each request for as long as it lasts
    busy: RwLock<()>,
}

/// "/Game/A/B" of a package or object path. None: a path that is not plainly the game's.
fn game_path(path: &str) -> Option<String> {
    let rest = path.strip_prefix("/Game/")?;
    let (dir, leaf) = rest.rsplit_once('/').map_or(("", rest), |(d, l)| (d, l));
    let leaf = leaf.split('.').next()?;
    let whole = if dir.is_empty() { leaf.to_string() } else { format!("{dir}/{leaf}") };
    let plain = |part: &str| !part.is_empty() && !part.contains(['.', ':', '\\', '*', '?', '"', '<', '>', '|']);
    whole.split('/').all(plain).then(|| format!("/Game/{whole}"))
}

/// A container's file as the kit names packages: "/Game/A/B", or its own path outside the game's content.
#[allow(clippy::string_slice)] // both at an end of a plain ASCII piece `get` found there
fn listed(raw: &str) -> Option<String> {
    let stem = [".uasset", ".umap"].iter().find_map(|x| {
        let at = raw.len().checked_sub(x.len())?;
        raw.get(at..)?.eq_ignore_ascii_case(x).then(|| &raw[..at])
    })?;
    const CONTENT: &str = "Marvel/Content/";
    Some(match stem.get(..CONTENT.len()) {
        Some(start) if start.eq_ignore_ascii_case(CONTENT) => format!("/Game/{}", &stem[CONTENT.len()..]),
        _ => format!("/{stem}"),
    })
}

/// The number in viewer_lobby.py's pattern for one loose sound.
fn sound_id(pattern: &str) -> Option<&str> {
    let id = pattern.strip_prefix("Media/[0-9]+/")?.strip_suffix("[.]wem$")?;
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())).then_some(id)
}

/// Whether these mods hold no loose sound, which would take the place of the game's.
fn without_sounds(dirs: &[PathBuf], key: &[u8; 32]) -> Res<bool> {
    let loose = |path: &str| path.to_ascii_lowercase().ends_with(".wem");
    for file in dirs.iter().map(std::fs::read_dir).collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?.into_iter().flatten() {
        let p = file.map_err(|e| e.to_string())?.path();
        let has = match p.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase().as_str() {
            "pak" => crate::xtra_pak_index::list(&p, key).ok_or("a .pak that does not read")?.files.iter().any(|f| loose(&f.path)),
            "utoc" => Container::open(&p, key)?.files().ok_or("a .utoc that does not read")?.iter().any(|f| loose(&f.raw)),
            "ucas" | "bak_repak" => false,
            _ => true,
        };
        if has {
            return Ok(false);
        }
    }
    Ok(true)
}

/// An error: something is asked that is not known here.
fn only(asked: &Value, known: &[&str]) -> Res<()> {
    match asked.as_object().ok_or("a step that is not one")?.keys().find(|k| !known.contains(&k.as_str())) {
        Some(odd) => no(format!("{odd} in a request")),
        None => Ok(()),
    }
}

fn texts(step: &Value, name: &str) -> Res<Vec<String>> {
    let all = step.get(name).and_then(Value::as_array).ok_or_else(|| format!("a step without {name}"))?;
    all.iter().map(|v| v.as_str().map(str::to_string).ok_or_else(|| format!("{name} that are not text"))).collect()
}

/// The names of the joints a glb's skins use, in lower case.
fn joints(glb: &[u8]) -> Option<HashSet<String>> {
    let len = u32::from_le_bytes(glb.get(12..16)?.try_into().ok()?) as usize;
    if glb.get(..4)? != b"glTF" || glb.get(16..20)? != b"JSON" {
        return None;
    }
    let all: Value = serde_json::from_slice(glb.get(20..20usize.checked_add(len)?)?).ok()?;
    let used = all.get("skins").and_then(Value::as_array).into_iter().flatten().filter_map(|s| s["joints"].as_array()).flatten();
    Some(used.filter_map(|j| all["nodes"][usize::try_from(j.as_u64()?).ok()?]["name"].as_str()).map(str::to_lowercase).collect())
}

fn stamp(dirs: &[PathBuf]) -> Res<Stamp> {
    let mut all = Vec::new();
    for dir in dirs {
        for e in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
            let e = e.map_err(|e| e.to_string())?;
            let about = e.metadata().map_err(|e| e.to_string())?;
            all.push((e.path(), about.len(), about.modified().ok()));
        }
    }
    all.sort();
    Ok(all)
}

/// One at a time, so the next finds what the first one kept. A rayon thread never waits: the one at work may need it.
fn in_turn<T>(turn: &Mutex<()>, read: impl FnOnce() -> T) -> T {
    let _turn = rayon::current_thread_index().is_none().then(|| turn.lock().unwrap_or_else(|e| e.into_inner()));
    read()
}

impl Reader {
    pub(crate) fn new(paks: PathBuf, usmap: PathBuf, work: PathBuf, clips: PathBuf) -> Reader {
        Reader { paks, usmap, work, clips, key: crate::xtra_iostore_read::aes_key(), game: OnceLock::new(), open: Mutex::default(), over: AtomicBool::new(false), busy: RwLock::default() }
    }

    /// Ends every request, and waits until they have.
    fn stop(&self) {
        self.over.store(true, Ordering::SeqCst);
        drop(self.busy.write());
    }

    fn going(&self) -> Res<()> {
        if self.over.load(Ordering::SeqCst) { no("its run is over") } else { Ok(()) }
    }

    pub(crate) fn game(&self) -> Res<&Game> {
        static OPENING: Mutex<()> = Mutex::new(());
        let read = || {
            let (files, layouts) = rayon::join(|| Index::game(&self.paks, &self.key), || layouts(&self.paks, &self.usmap, &self.key));
            Ok((files?, layouts?))
        };
        self.game.get_or_init(|| in_turn(&OPENING, read)).as_ref().map_err(Clone::clone)
    }

    /// The game with the mods of these folders over it.
    fn assets(&self, dirs: &[PathBuf]) -> Res<Arc<Assets>> {
        let now = stamp(dirs)?;
        let mut open = self.open.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, had)) = open.iter().find(|(was, _)| *was == now) {
            return Ok(had.clone());
        }
        let (game, layouts) = self.game()?;
        let all = Arc::new(Assets::new(Files::new(game.clone(), mods(dirs, &self.key)?, self.key), layouts.clone()));
        open.push((now, all.clone()));
        Ok(all)
    }

    /// Lets go of every mod's files, which are deleted next.
    fn close(&self) {
        self.open.lock().unwrap_or_else(|e| e.into_inner()).retain(|(was, _)| was.is_empty());
    }

    /// A path to write to, which is always in the run's work folder.
    fn out(&self, path: &Value) -> Res<PathBuf> {
        let path = PathBuf::from(path.as_str().ok_or("a step without a place to write to")?);
        if !path.starts_with(&self.work) || path.components().any(|c| matches!(c, Component::ParentDir)) {
            return no("a place outside the work folder");
        }
        Ok(path)
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> Res<()> {
        self.going()?;
        let dir = path.parent().ok_or("a file without a folder")?;
        std::fs::create_dir_all(dir).and_then(|()| std::fs::write(path, bytes)).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Does what a spec file asks and writes its result beside it. An error: the kit has to do it.
    pub(crate) fn answer(&self, spec: &Path, dirs: &[PathBuf]) -> Res<()> {
        let spec = self.out(&json!(spec))?;
        let asked: Value = std::fs::read(&spec).map_err(|e| e.to_string()).and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string()))?;
        let steps = asked["steps"].as_array().ok_or("a spec without steps")?;
        if asked["overwrite"] != true {
            return no("a spec that keeps older files");
        }
        only(&asked, &["out", "overwrite", "steps"])?;
        let (out, all) = (self.out(&asked["out"])?, self.assets(dirs)?);
        let done = steps.iter().map(|step| {
            let start = Instant::now();
            let mut done = match step["op"].as_str().unwrap_or_default() {
                "list" => self.list(&all, step),
                "owners" => owners(&all, step),
                "export" => self.export(&all, step, &out),
                "idle" => self.idle(&all, step),
                "files" => self.sound(step, dirs),
                other => no(format!("the step {other}")),
            }?;
            done["op"] = step["op"].clone();
            done["ok"] = json!(true);
            done["ms_load"] = json!(u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX));
            Ok(done)
        });
        let result = json!({ "steps": done.collect::<Res<Vec<_>>>()?, "ok": true });
        self.write(&spec.with_extension("result.json"), result.to_string().as_bytes())
    }

    fn list(&self, all: &Assets, step: &Value) -> Res<Value> {
        only(step, &["op", "prefix", "match", "out"])?;
        let prefix = step["prefix"].as_str().filter(|p| p.starts_with("/Game/")).ok_or("a list of everything")?;
        let prefix = format!("{}/", prefix.trim_end_matches('/'));
        let pattern = step.get("match").map_or(Ok(""), |p| p.as_str().ok_or("a pattern that is not text"))?;
        let game = if prefix.starts_with(CHARACTERS) {
            let names = characters(&all.files.game)?;
            fitting(character_range(&names, &prefix), &prefix, pattern)?
        } else {
            sorted(fitting(&below(&all.files.game, &prefix)?, &prefix, pattern)?)
        };
        let found = match &all.files.mods {
            None => game,
            Some(mods) => {
                let mut own = fitting(&below(mods, &prefix)?, &prefix, pattern)?;
                own.extend(game);
                sorted(own)
            }
        };
        let mut done = json!({ "count": found.len(), "sample": found.iter().take(300).collect::<Vec<_>>() });
        if step.get("out").is_some() {
            let to = self.out(&step["out"])?;
            self.write(&to, found.iter().flat_map(|p| [p, "\r\n"]).collect::<String>().as_bytes())?;
            done["out"] = json!(to);
        }
        Ok(done)
    }

    fn export(&self, all: &Assets, step: &Value, out: &Path) -> Res<Value> {
        only(step, &["op", "paths", "mode", "mesh_format", "mesh_materials"])?;
        let mode = step["mode"].as_str().unwrap_or("auto");
        if step.get("mesh_materials").is_some_and(|m| m != false) || (mode == "mesh") != (step["mesh_format"] == "gltf") {
            return no("an export of another kind");
        }
        let (mut wanted, mut missing) = (BTreeMap::new(), Vec::new());
        for path in texts(step, "paths")? {
            let name = game_path(&path).ok_or_else(|| format!("the path {path}"))?;
            if all.files.at(&name).is_none() {
                missing.push(path);
            } else {
                wanted.entry(name.to_lowercase()).or_insert(name);
            }
        }
        let wanted = wanted.into_values().collect::<Vec<_>>();
        let mut written = Vec::new();
        if mode == "mi_vectors" && !wanted.is_empty() {
            // the kit reads every list below the folder, and one file is written and read far faster than hundreds
            let lists = wanted.par_iter().map(|path| self.going().and_then(|()| all.vectors(path))).collect::<Res<Vec<_>>>()?;
            let each = lists.iter().map(|l| l.trim_start_matches('[').trim_end_matches(']')).filter(|l| !l.is_empty()).collect::<Vec<_>>();
            let to = out.join("vectors.json");
            self.write(&to, format!("[{}]", each.join(",")).as_bytes())?;
            written.push(to);
        }
        let each = wanted.par_iter().filter(|_| mode != "mi_vectors").map(|path| {
            self.going()?;
            let (ends, bytes) = match mode {
                "json" => (".json", all.json(path)?.into_bytes()),
                "texture" if all.one_of(path, &|c| c.contains("Texture"))? => (".png", crate::xtra_preview_texture::picture(all, path)?.png()?),
                "mesh" if all.one_of(path, &|c| c == "SkeletalMesh" || c == "StaticMesh")? => (".glb", crate::xtra_preview_mesh::glb(all, path)?),
                "texture" | "mesh" => return Ok(None),
                _ => return no(format!("an export of {mode}")),
            };
            let to = out.join("Marvel").join("Content").join(format!("{}{ends}", path.strip_prefix("/Game/").unwrap_or(path)).replace('/', "\\"));
            self.write(&to, &bytes)?;
            Ok(Some(to))
        });
        written.extend(each.map(|r| r.map_err(|e: String| e)).collect::<Res<Vec<_>>>()?.into_iter().flatten());
        let mut done = json!({ "packages": wanted.len(), "written_count": written.len(), "written": written });
        if !missing.is_empty() {
            done["not_found"] = json!(missing);
        }
        Ok(done)
    }

    /// The game's loose sound with a number, the only files a 3D view asks for once the sound banks are kept.
    fn sound(&self, step: &Value, dirs: &[PathBuf]) -> Res<Value> {
        only(step, &["op", "match", "raw_out"])?;
        let id = sound_id(step["match"].as_str().unwrap_or_default()).ok_or("files of another kind")?;
        if !without_sounds(dirs, &self.key)? {
            return no("a mod with loose sounds of its own");
        }
        let to = self.out(&step["raw_out"])?.join(format!("{id}.wem"));
        self.write(&to, &crate::xtra_soundmerge::game_media(&self.paks, id).ok_or("a sound that is not in one place")?)?;
        Ok(json!({ "count": 1, "written": [to] }))
    }

    fn idle(&self, all: &Assets, step: &Value) -> Res<Value> {
        only(step, &["op", "paths", "glb", "dir", "prop", "lobby"])?;
        let (dir, glb) = (self.out(&step["dir"])?, self.out(&step["glb"])?);
        let bones = std::fs::read(&glb).ok().and_then(|b| joints(&b)).ok_or("a glb without joints")?;
        let paths = texts(step, "paths")?;
        if let Some(odd) = paths.iter().find(|p| game_path(p).is_none()) {
            return no(format!("the path {odd}"));
        }
        let (about, keys) = crate::xtra_preview_anim::idle(all, &self.clips, &paths, &bones, step["prop"] == true, step["lobby"] != false)?;
        for f in ["idle.json", "idle.bin"] {
            let _ = std::fs::remove_file(dir.join(f));
        }
        self.write(&dir.join("idle.json"), about.to_string().as_bytes())?;
        if about.get("none").is_some() {
            return Ok(json!({ "none": about["none"] }));
        }
        self.write(&dir.join("idle.bin"), &keys)?;
        Ok(json!({ "anim": about["anim"], "frames": about["frames"], "tracks": about["tracks"].as_array().map_or(0, Vec::len) }))
    }
}

/// Every name below a folder.
fn below(index: &Index, prefix: &str) -> Res<Vec<String>> {
    let each = index.containers().par_iter().map(|c| {
        let mut rows = Vec::new();
        let directory = c.directory_index();
        if !directory.is_empty() {
            crate::xtra_iostore_read::walk(directory, &mut |raw, _| {
                if let Some(name) = listed(raw).filter(|p| p.get(..prefix.len()).is_some_and(|s| s.eq_ignore_ascii_case(prefix))) {
                    rows.push(name);
                }
            }).ok_or("a container with a damaged list of files")?;
        }
        Ok(rows)
    });
    Ok(each.collect::<Res<Vec<_>>>()?.into_iter().flatten().collect())
}

// Narrow the sorted list before matching. Fitting still checks the exact prefix for Unicode case collisions.
fn character_range<'a>(names: &'a [String], prefix: &str) -> &'a [String] {
    if !prefix.is_ascii() { return names; }
    let folder = prefix.to_ascii_uppercase();
    let from = names.partition_point(|name| name.to_uppercase() < folder);
    let group = &names[from..];
    let len = group.partition_point(|name| name.to_uppercase().starts_with(&folder));
    &group[..len]
}

/// Those below a folder that fit a pattern.
fn fitting(names: &[String], prefix: &str, pattern: &str) -> Res<Vec<String>> {
    if !pattern.is_ascii() {
        return no("a pattern in another alphabet");
    }
    let fits = regex_lite::Regex::new(&format!("(?i){pattern}")).map_err(|e| e.to_string())?;
    let below = names.par_iter().filter(|p| p.get(..prefix.len()).is_some_and(|s| s.eq_ignore_ascii_case(prefix)));
    // the kit's \w and \d know every alphabet, these only ours
    let each = below.map(|p| if pattern.contains('\\') && !p.is_ascii() { no("a pattern over names in another alphabet") } else { Ok(p) });
    each.filter(|p| p.as_ref().map_or(true, |p| fits.is_match(p))).map(|p| p.cloned()).collect()
}

/// The game's own names below the folder every run asks about, found once for as long as the game is the same.
const CHARACTERS: &str = "/Game/Marvel/Characters/";
static NAMES: Mutex<Option<(Arc<Index>, Arc<Vec<String>>)>> = Mutex::new(None);
fn characters(game: &Arc<Index>) -> Res<Arc<Vec<String>>> {
    let mut kept = NAMES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, had)) = kept.as_ref().filter(|k| Arc::ptr_eq(&k.0, game)) {
        return Ok(had.clone());
    }
    let found = Arc::new(sorted(below(game, CHARACTERS)?));
    *kept = Some((game.clone(), found.clone()));
    Ok(found)
}

/// Each once, in the kit's order: by letter, ignoring case.
fn sorted(all: Vec<String>) -> Vec<String> {
    let mut names: Vec<_> = all.into_par_iter().map(|name| (name.to_uppercase(), name)).collect();
    names.par_sort_unstable();
    names.dedup();
    names.into_iter().map(|(_, name)| name).collect()
}

/// Every container that has a package, by the containers' names.
fn owners(all: &Assets, step: &Value) -> Res<Value> {
    only(step, &["op", "paths"])?;
    let mut owned = serde_json::Map::new();
    for path in texts(step, "paths")? {
        let name = game_path(&path).ok_or_else(|| format!("the path {path}"))?;
        let mut found = Vec::new();
        for (index, of_mod) in [(Some(&*all.files.game), false), (all.files.mods.as_ref(), true)] {
            let Some(index) = index else { continue };
            let Some((c, e)) = index.place(&name) else { continue };
            let id = index.containers()[c].chunk_id(e).ok_or("a container without its list of parts")?;
            for c in index.containers() {
                let Some(size) = c.entry_of(&id).and_then(|e| c.entry_len(e)) else { continue };
                found.push((c.utoc().file_name().unwrap_or_default().to_string_lossy().into_owned(), size, of_mod));
            }
        }
        found.sort_by_cached_key(|(name, ..)| name.to_uppercase());
        owned.insert(path, found.into_iter().map(|(archive, size, of_mod)| json!({ "archive": archive, "size": size, "mod": of_mod })).collect());
    }
    Ok(json!({ "owners": owned }))
}

type KeptLayouts = Option<(PathBuf, u64, Option<SystemTime>, Arc<crate::xtra_asset_read::Scripts>, Arc<Layouts>)>;
static LAYOUTS: Mutex<KeptLayouts> = Mutex::new(None);

/// Lets the names and layouts go (xtra_idle.rs). A run holds its own, and the index the names are of says whether one does.
pub(crate) fn release() -> bool {
    let names = NAMES.lock().unwrap_or_else(|e| e.into_inner()).take();
    let mut kept = LAYOUTS.lock().unwrap_or_else(|e| e.into_inner());
    let held = kept.as_ref().is_some_and(|k| Arc::strong_count(&k.4) > 1);
    let gone = if held { None } else { kept.take() };
    drop(kept);
    drop((names, gone));
    held
}

/// Read once for each version of the mappings and the game.
fn layouts(paks: &Path, usmap: &Path, key: &[u8; 32]) -> Res<Arc<Layouts>> {
    let scripts = crate::xtra_native_route::natives(paks, key)?;
    let about = std::fs::metadata(usmap).map_err(|e| e.to_string())?;
    let (len, at) = (about.len(), about.modified().ok());
    if let Some((.., had)) = LAYOUTS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().filter(|k| k.0 == usmap && k.1 == len && k.2 == at && Arc::ptr_eq(&k.3, &scripts)) {
        return Ok(had.clone());
    }
    let (structs, enums) = crate::xtra_usmap_diff::layout_all(&crate::xtra_usmap_diff::Mapping::load(usmap)?)?;
    let read = Arc::new(Layouts::new(structs, enums, scripts.clone()));
    *LAYOUTS.lock().unwrap_or_else(|e| e.into_inner()) = Some((usmap.to_path_buf(), len, at, scripts, read.clone()));
    Ok(read)
}

/// Answers one generator run's requests, on this PC only, until it is dropped.
pub(crate) struct Serving {
    /// "<port>:<token>", which the generator needs to be let in
    pub(crate) address: String,
    port: u16,
    reader: Arc<Reader>,
}

impl Drop for Serving {
    fn drop(&mut self) {
        self.reader.stop();
        let _ = TcpStream::connect(("127.0.0.1", self.port)); // wakes it to see that
    }
}

pub(crate) fn serve(reader: Reader) -> Res<Serving> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let token = uuid::Uuid::new_v4().simple().to_string();
    let (address, reader) = (format!("{port}:{token}"), Arc::new(reader));
    let (early, answers) = (reader.clone(), reader.clone());
    std::thread::spawn(move || early.game().map(|_| ()));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            if answers.going().is_err() {
                break;
            }
            let (Ok(stream), answers, token) = (stream, answers.clone(), token.clone()) else { continue };
            std::thread::spawn(move || one(&answers, &token, stream));
        }
    });
    Ok(Serving { address, port, reader })
}

/// Lets a generator run ask this app first. None: the switch is off, or something it needs is missing.
pub(crate) fn for_run(cmd: &mut std::process::Command, paks: Option<PathBuf>) -> Option<Serving> {
    if !enabled() {
        return None;
    }
    let clips = cmd.get_current_dir()?.join("cue4export").join("CUE4Parse-Natives.dll");
    let reader = Reader::new(paks?, crate::xtra_previews::app_usmap()?, crate::xtra_previews::previews_dir().join("work"), clips);
    let serving = serve(reader).map_err(|e| crate::ui_log::error("Previews", format!("The app's preview reader did not start: {e}"))).ok()?;
    cmd.env("REPAKXTRA_READER", &serving.address);
    Some(serving)
}

/// Opens the game before a run needs it.
pub(crate) fn warm(paks: Option<PathBuf>) {
    let (Some(paks), Some(usmap)) = (paks, crate::xtra_previews::app_usmap()) else { return };
    if let Ok((game, _)) = Reader::new(paks, usmap, PathBuf::new(), PathBuf::new()).game() {
        let _ = characters(game);
    }
}

/// One request: a line of JSON, answered by "DONE" or by "NO" and why.
fn one(reader: &Reader, token: &str, mut stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut line = String::new();
    if BufReader::new((&stream).take(1 << 20)).read_line(&mut line).is_err() {
        return;
    }
    let asked: Value = serde_json::from_str(&line).unwrap_or_default();
    if asked["token"] != token {
        return;
    }
    let done = if asked["stop"] == true {
        reader.stop();
        Ok(())
    } else if asked["close"] == true {
        reader.close();
        Ok(())
    } else {
        let _busy = reader.busy.read();
        // a request that cannot be read is the kit's, also when reading it goes wrong in a way no check foresaw
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if asked["paks"].as_str().is_none_or(|p| Path::new(p) != reader.paks) || asked["usmap"].as_str().is_none_or(|p| Path::new(p) != reader.usmap) {
                return no("another game or other mappings");
            }
            let dirs = texts(&asked, "extra")?.into_iter().map(PathBuf::from).collect::<Vec<_>>();
            reader.answer(Path::new(asked["spec"].as_str().ok_or("no spec")?), &dirs)
        }))
        .unwrap_or_else(|_| no("the reader stopped"))
    };
    let text = done.map_or_else(|why| format!("NO {}\n", why.replace(['\r', '\n'], " ")), |()| "DONE\n".into());
    let _ = stream.write_all(text.as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_as_the_kit_names_them() {
        assert_eq!(game_path("/Game/A/B.B_C").as_deref(), Some("/Game/A/B"));
        for odd in ["/Game/../B", "/Game/A//B", "/Engine/A", "/Game/C:/B", "/Game/A\\B", "/Game/.B"] {
            assert_eq!(game_path(odd), None, "{odd}");
        }
        assert_eq!(listed("marvel/content/A/B.uasset").as_deref(), Some("/Game/A/B"));
        assert_eq!(listed("Engine/Content/M.umap").as_deref(), Some("/Engine/Content/M"));
        assert_eq!(listed("Marvel/Content/A.ubulk"), None);
        assert_eq!(sorted(vec!["/a_b".into(), "/AC".into(), "/a_b".into()]), ["/AC", "/a_b"]);
    }

    #[test]
    fn narrowing_the_character_list_keeps_order_spelling_and_pattern_errors() {
        let input: Vec<_> = ["10260/A", "1026/a", "1026/A", "1026/A", "1026/é", "101/N", "ss/S", "ß/M", "999/A"]
            .into_iter().map(|s| format!("{CHARACTERS}{s}")).collect();
        let mut full = input.clone();
        full.sort_by_cached_key(|p| (p.to_uppercase(), p.clone()));
        full.dedup();
        assert_eq!(sorted(input), full);
        for id in ["1026/", "ss/", "ß/", "404/", ""] {
            let prefix = format!("{CHARACTERS}{id}");
            let names = character_range(&full, &prefix);
            for pattern in ["", "a", r"\w+", "["] {
                assert_eq!(fitting(names, &prefix, pattern), fitting(&full, &prefix, pattern));
            }
        }
    }

    #[test]
    fn the_game_is_prepared_once_for_everyone_who_asks_at_the_start() {
        static TURN: Mutex<()> = Mutex::new(());
        let (kept, made) = (Mutex::new(false), std::sync::atomic::AtomicUsize::new(0));
        let prepare = || in_turn(&TURN, || {
            if !*kept.lock().unwrap() {
                made.fetch_add(1, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(30)); // the others ask meanwhile
                *kept.lock().unwrap() = true;
            }
        });
        std::thread::scope(|s| (0..4).for_each(|_| drop(s.spawn(prepare))));
        assert_eq!(made.load(Ordering::SeqCst), 1);
        // whoever has the turn may wait for a rayon thread, so that one never waits for the turn
        in_turn(&TURN, || rayon::scope(|s| s.spawn(|_| in_turn(&TURN, || ()))));
    }

    #[test]
    fn a_request_with_more_in_it_is_not_guessed() {
        assert_eq!(sound_id("Media/[0-9]+/123[.]wem$"), Some("123"));
        assert_eq!([sound_id("Media/[0-9]+/[.]wem$"), sound_id("Media/[0-9]+/12|3[.]wem$"), sound_id("WwiseEvents/.*[.]uasset$")], [None; 3]);
        assert!(include_str!("preview_fixes/viewer_lobby.py").contains(r#""match": f"Media/[0-9]+/{mid}[.]wem$", "raw_out""#), "the kit asks in these words");
        assert!(only(&json!({ "op": "list", "out": "a" }), &["op", "out"]).is_ok());
        assert!(only(&json!({ "op": "list", "limit": 3 }), &["op", "out"]).is_err());
    }

    #[test]
    fn a_mod_with_loose_sounds_keeps_the_games_from_being_given() {
        let tmp = tempfile::tempdir().unwrap();
        let mods = [tmp.path().to_path_buf()];
        let pak = |inner: &str| std::fs::write(tmp.path().join("a.pak"), crate::xtra_pak_index::tests::pak(&[("/Marvel/Content/", inner, 4)], false)).unwrap();
        assert_eq!(without_sounds(&[], &[0; 32]), Ok(true));
        pak("chunknames");
        assert_eq!(without_sounds(&mods, &[0; 32]), Ok(true));
        pak("12.WEM");
        assert_eq!(without_sounds(&mods, &[0; 32]), Ok(false));
        std::fs::write(tmp.path().join("a.pak"), b"half a pak").unwrap();
        assert!(without_sounds(&mods, &[0; 32]).is_err());
        std::fs::remove_file(tmp.path().join("a.pak")).unwrap();
        std::fs::write(tmp.path().join("a.odd"), b"").unwrap();
        assert_eq!(without_sounds(&mods, &[0; 32]), Ok(false));
    }

    #[test]
    fn only_a_run_with_its_token_is_answered_and_only_in_its_folder() {
        let dir = std::env::temp_dir().join(format!("xtra-read-{}", std::process::id()));
        let all = Reader::new(dir.join("paks"), dir.join("a.usmap"), dir.join("work"), dir.join("a.dll"));
        assert!(all.out(&json!(dir.join("work").join("out"))).is_ok());
        assert!(all.out(&json!(dir.join("other"))).is_err());
        assert!(all.out(&json!(dir.join("work").join("..").join("other"))).is_err());
        let serving = serve(all).unwrap();
        let (port, token) = serving.address.split_once(':').unwrap();
        let ask = |line: Value| {
            let mut s = TcpStream::connect(("127.0.0.1", port.parse::<u16>().unwrap())).unwrap();
            s.write_all(format!("{line}\n").as_bytes()).unwrap();
            let mut got = String::new();
            s.read_to_string(&mut got).unwrap();
            got
        };
        assert_eq!(ask(json!({ "token": "x", "close": true })), "");
        assert_eq!(ask(json!({ "token": token, "close": true })), "DONE\n");
        assert_eq!(ask(json!({ "token": token, "spec": "a", "extra": [], "paks": "b", "usmap": "c" })), "NO another game or other mappings\n");
        // one that gave up waiting: nothing is written after it is told so
        assert!(serving.reader.write(&dir.join("work").join("a"), b"a").is_ok());
        assert_eq!(ask(json!({ "token": token, "stop": true })), "DONE\n");
        assert!(serving.reader.write(&dir.join("work").join("b"), b"b").is_err() && !dir.join("work").join("b").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Asks again what was asked of the kit (RX_KIT_SPECS/<kind>) and compares the answers (RX_KIT_JSON/<kind>), both named by when they were made.
    #[test]
    #[ignore = "needs the game and the kit's own answers"]
    fn requests_as_the_kit_answers_them() {
        let var = |n: &str| PathBuf::from(std::env::var(n).unwrap());
        let dir = std::env::temp_dir().join(format!("xtra-asked-{}", std::process::id()));
        let named = |d: &Path, end: &str| {
            let mut all: Vec<_> = std::fs::read_dir(d).into_iter().flatten().map(|e| e.unwrap().path()).filter(|p| p.to_string_lossy().ends_with(end)).collect();
            all.sort();
            all
        };
        let all = Reader::new(var("RX_PAKS"), var("RX_USMAP"), dir.clone(), var("RX_KIT_NATIVE"));
        let (mut same, mut wrong) = (0, Vec::new());
        for kind in named(&var("RX_KIT_SPECS"), "") {
            let (kind, asked) = (kind.file_name().unwrap().to_owned(), named(&kind, ".json"));
            let answers = named(&var("RX_KIT_JSON").join(&kind), ".result.json");
            for (asked, answer) in asked.iter().zip(&answers) {
                let what = format!("{} {}", kind.to_string_lossy(), asked.file_name().unwrap().to_string_lossy());
                // both with their folders moved into ours
                let moved = |p: &Path, key: &str| -> Value {
                    let text = std::fs::read_to_string(p).unwrap();
                    let path = serde_json::from_str::<Value>(&text).unwrap()[key].as_str().unwrap().to_string();
                    let quoted = |s: &str| json!(s).to_string().trim_matches('"').to_string();
                    serde_json::from_str(&text.replace(&quoted(&path[..path.find("\\work\\work\\").unwrap()]), &quoted(&dir.to_string_lossy()))).unwrap()
                };
                let (spec, kit) = (moved(asked, "out"), moved(answer, "spec"));
                if spec["steps"].as_array().unwrap().iter().any(|s| s["op"] == "idle") {
                    continue; // needs the generator's own glb, the clips have their own check
                }
                let at = dir.join("asked.json");
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(&at, spec.to_string()).unwrap();
                let mods = if kit["mounted"]["mods"] == 0 { vec![] } else { vec![var("RX_KIT_MODS").join(&kind)] };
                let start = Instant::now();
                if let Err(e) = all.answer(&at, &mods) {
                    wrong.push(format!("{what}: declined, {e}"));
                    continue;
                }
                println!("{what} {} ms, the kit's {}", start.elapsed().as_millis(), kit["steps"][0]["ms_load"]);
                let ours: Value = serde_json::from_slice(&std::fs::read(at.with_extension("result.json")).unwrap()).unwrap();
                let before = wrong.len();
                for (i, (a, b)) in ours["steps"].as_array().unwrap().iter().zip(kit["steps"].as_array().unwrap()).enumerate() {
                    let one_file = spec["steps"][i]["mode"] == "mi_vectors";
                    let sorted = |v: &Value| {
                        let mut v = v.clone();
                        if let Some(v) = v.as_array_mut() {
                            v.sort_by_key(|v| v.to_string().to_lowercase());
                        }
                        v
                    };
                    for k in ["ok", "count", "sample", "packages", "written_count", "written", "not_found", "owners", "out"] {
                        let (a, b) = (sorted(&a[k]), sorted(&b[k]));
                        if a != b && !(one_file && k.starts_with("written")) {
                            wrong.push(format!("{what}: {k} {:.400} | {:.400}", a.to_string(), b.to_string()));
                        }
                    }
                    if let Some(out) = a["out"].as_str().map(Path::new) {
                        let kept = format!("{}_{}", out.parent().unwrap().file_name().unwrap().to_string_lossy(), out.file_name().unwrap().to_string_lossy());
                        if std::fs::read(out).unwrap() != std::fs::read(var("RX_KIT_JSON").join(&kind).join("files").join(kept)).unwrap() {
                            wrong.push(format!("{what}: the list's file"));
                        }
                    }
                }
                same += usize::from(before == wrong.len());
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        println!("{same} requests answered the same");
        assert!(wrong.is_empty() && same > 0, "{}", wrong.join("\n"));
    }

    /// Counts the mods in RX_LIBRARY with a skin mesh, material, blueprint, or one of 30 textures declined, by why.
    #[test]
    #[ignore = "a count over a library, not a check"]
    fn how_many_mods_are_left_to_the_kit() {
        let var = |n: &str| PathBuf::from(std::env::var(n).unwrap());
        let all = Reader::new(var("RX_PAKS"), var("RX_USMAP"), PathBuf::new(), var("RX_KIT_NATIVE"));
        let (mut read, mut declined, mut whole) = (0, BTreeMap::<String, Vec<String>>::new(), BTreeMap::<String, usize>::new());
        for utoc in std::fs::read_dir(var("RX_LIBRARY")).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "utoc")) {
            let name = utoc.file_stem().unwrap().to_string_lossy().into_owned();
            let dir = std::env::temp_dir().join(format!("xtra-left-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            for end in ["utoc", "ucas", "pak"] {
                let _ = std::fs::hard_link(utoc.with_extension(end), dir.join(utoc.with_extension(end).file_name().unwrap()));
            }
            all.close();
            let of = match all.assets(&[dir]) {
                Ok(of) => of,
                Err(why) => {
                    *whole.entry(why).or_default() += 1;
                    continue;
                }
            };
            let own = of.files.mods.as_ref().unwrap().containers().iter().flat_map(|c| c.files().unwrap().iter().filter_map(|f| listed(&f.raw)).collect::<Vec<_>>());
            let own = own.filter(|p| p.starts_with("/Game/")).collect::<HashSet<_>>().into_iter().collect::<Vec<_>>();
            let textures = std::sync::atomic::AtomicUsize::new(0);
            let of = &of;
            let each = own.par_iter().filter_map(|p| {
                let is = |of_class: &dyn Fn(&str) -> bool| of.one_of(p, of_class).unwrap_or(false);
                let why = if is(&|c| c == "SkeletalMesh") {
                    of.json(p).err().map(|e| format!("mesh json, {e}")).or_else(|| crate::xtra_preview_mesh::glb(of, p).err().map(|e| format!("mesh, {e}")))
                } else if is(&|c| c.contains("Texture")) {
                    if textures.fetch_add(1, Ordering::Relaxed) >= 30 {
                        return None;
                    }
                    crate::xtra_preview_texture::picture(of, p).err().map(|e| format!("texture, {e}"))
                } else if is(&|c| c.starts_with("MaterialInstance") || c == "Material") {
                    of.json(p).err().map(|e| format!("material, {e}")).or_else(|| of.vectors(p).err().map(|e| format!("vectors, {e}")))
                } else if p.ends_with("BP") {
                    of.json(p).err().map(|e| format!("blueprint, {e}"))
                } else {
                    return None;
                };
                why.map(|w| {
                    crate::xtra_preview_json::tests::kept(of, p);
                    // without the asset's own name, so one cause is one line
                    let (what, why) = w.split_once(", ").unwrap_or(("", &w));
                    (format!("{what}, {}", why.rsplit(": ").next().unwrap_or(why)), format!("{p} {why}"))
                })
            });
            let mut each = each.collect::<Vec<_>>();
            each.sort();
            each.dedup_by(|a, b| a.0 == b.0);
            read += usize::from(each.is_empty());
            for (why, path) in each {
                declined.entry(why).or_default().push(format!("{name}: {path}"));
            }
        }
        println!("{read} mods read in full, whole mods declined: {whole:?}");
        let mut declined = declined.into_iter().collect::<Vec<_>>();
        declined.sort_by_key(|(_, m)| std::cmp::Reverse(m.len()));
        for (why, mods) in declined.iter().take(60) {
            println!("{} mods, {why:.200}: {:?} {:?}", mods.len(), &mods[..mods.len().min(2)], mods.iter().filter(|m| !m.contains("BROKEN")).collect::<Vec<_>>());
        }
    }

    /// Answers the generator outside the app for the timing scripts, until the file RX_SERVE_END is there.
    #[test]
    #[ignore = "a tool for timing, not a check"]
    fn serves_a_timing_run() {
        let var = |n: &str| PathBuf::from(std::env::var(n).unwrap());
        let serving = serve(Reader::new(var("RX_PAKS"), var("RX_USMAP"), var("RX_SERVE_WORK"), var("RX_KIT_NATIVE"))).unwrap();
        std::fs::write(var("RX_SERVE_AT"), &serving.address).unwrap();
        while !var("RX_SERVE_END").exists() {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}
