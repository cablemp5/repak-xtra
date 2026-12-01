//! repakxtra: packages cooked in an older game build's property layout, rewritten in today's. Cooked assets store
//! properties by their index in the class, so a patch that inserts properties moves every later one, and the game
//! crashes loading an older file (3984769 moved the material overrides, 4042190 moved MaterialInstance and
//! AnimSequenceBase, so every older material and emote animation). Today's USMAP cannot read such a file either.
//! Each file is read with an older USMAP, the newest first that reads it whole, and written again with today's: the
//! structs that moved between the two get new headers from the tool, each export's own header is carried over to the
//! new indices (xtra_usmap_diff remap_headers), and only a file that reads back with the same values goes in
//! (pipeline.ts runs it right after extracting the mod, so every later step sees the new layout).

use std::collections::HashSet;
use std::path::Path;

use serde::Serialize;
use serde_json::Value;
use tauri::Window;

use crate::vfx_updater::progress::{NoOpProgressSink, TauriVfxProgressSink, VfxProgressSink};
use crate::xtra_niagara::{older_usmaps, read_json, stage, stage_links, to_json, usmap_build};

#[derive(Serialize, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Relaid {
    /// Rewritten in today's layout (package paths without extension, as given), each read back with the same values
    pub(crate) files: Vec<String>,
    /// In no layout a USMAP here reads, so kept as they were
    unread: Vec<String>,
    /// In an older layout but not rewritten safely (staging, writing or the read-back failed): the update stops on them
    pub(crate) failed: Vec<String>,
    /// The build whose USMAP read the newest of them
    old_build: Option<u64>,
    /// Every file's layout was told (none left unread, or unsettled for want of an older USMAP)
    pub(crate) complete: bool,
    /// Read whole today, but no older USMAP read them to tell whether they are in its layout
    untold: Vec<String>,
    /// No older USMAP could be had to read them with (offline, or GitHub out of lookups): unread and untold ones may
    /// be told on a later try
    no_usmap: bool,
}

/// Where relayout finds the game's current copies, for files both layouts read whole.
pub(crate) enum Game<'a> {
    None,
    /// already decoded with today's USMAP, under this folder
    Json(&'a Path),
    /// extracted from this Paks folder when needed: only the material instances today's USMAP reads whole
    Fetch(&'a str),
}

/// The class an export is of, by name, when it is an import (a native class); None for a class the package defines.
fn class_of<'a>(json: &'a Value, e: &Value) -> Option<&'a str> {
    let i = e.get("ClassIndex")?.as_i64().filter(|i| *i < 0)?;
    json.get("Imports")?.get((-i - 1) as usize)?.get("ObjectName")?.as_str()
}

/// Each export's values (its properties and its trailing native data), or None when the tool could not read one of a
/// class whose layout moved (`moved`): it keeps such an export as raw bytes. A raw export of a class that did not move
/// reads the same in both layouts, its bytes compared as they are (a montage's notify the tool has no schema for).
fn decoded<'a>(json: &'a Value, moved: &HashSet<String>) -> Option<Vec<(&'a Value, &'a Value)>> {
    json.get("Exports")?
        .as_array()?
        .iter()
        .map(|e| {
            let raw = e.get("$type").and_then(Value::as_str).unwrap_or_default().contains("RawExport");
            (!raw || class_of(json, e).is_some_and(|c| !moved.contains(c))).then(|| (e.get("Data").unwrap_or(&Value::Null), e.get("Extras").unwrap_or(&Value::Null)))
        })
        .collect()
}

/// Without every header the tool keeps from the file it read: decodes are compared by their values alone, since a
/// rewrite gives the moved structs new headers.
fn bare(v: &mut Value) {
    match v {
        Value::Object(m) => {
            m.remove("OriginalStructHeader");
            m.values_mut().for_each(bare);
        }
        Value::Array(a) => a.iter_mut().for_each(bare),
        _ => {}
    }
}

/// For a rewrite: without the header the tool keeps for each struct in `moved` (it holds the old layout's indices, so
/// the tool writes a new one from the USMAP). The other headers stay: the tool's own new ones are wrong for some
/// structs, ScalarParameterValue among them. True when any header went.
fn bare_moved(v: &mut Value, moved: &HashSet<String>) -> bool {
    match v {
        Value::Object(m) => {
            let here = m.get("StructType").and_then(Value::as_str).is_some_and(|t| moved.contains(t)) && m.remove("OriginalStructHeader").is_some();
            m.values_mut().fold(here, |any, v| bare_moved(v, moved) | any)
        }
        Value::Array(a) => a.iter_mut().fold(false, |any, v| bare_moved(v, moved) | any),
        _ => false,
    }
}

/// The JSON with every name's base in its NameMap: the tool reads "/Game/.../M_StandardBasic_1026" as the name
/// "/Game/.../M_StandardBasic" numbered 1026, as Unreal does, and cannot write it when only the whole string is listed
/// (a mod's NameMap often is: "Attempt to serialize dummy FName").
pub(crate) fn to_tool_json(j: &mut Value) -> Vec<u8> {
    if let Some(names) = j.get_mut("NameMap").and_then(Value::as_array_mut) {
        let have: HashSet<String> = names.iter().filter_map(Value::as_str).map(String::from).collect();
        let mut bases: Vec<String> = have
            .iter()
            .filter_map(|n| n.rsplit_once('_').filter(|(_, d)| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()) && (d == &"0" || !d.starts_with('0'))).map(|(b, _)| b.to_string()))
            .filter(|b| !have.contains(b))
            .collect();
        bases.sort();
        bases.dedup();
        names.extend(bases.into_iter().map(Value::from));
    }
    serde_json::to_vec(j).unwrap_or_default()
}

/// The material overrides a decode read, by property name: what tells two layouts' readings apart, since a mod
/// recolors parameters and keeps the game's overrides.
fn overrides(j: &Value) -> Option<Vec<(&str, &Value)>> {
    fn find(v: &Value) -> Option<&Value> {
        match v {
            Value::Object(m) if m.get("StructType").and_then(Value::as_str) == Some("MaterialInstanceBasePropertyOverrides") => Some(v),
            Value::Object(m) => m.values().find_map(find),
            Value::Array(a) => a.iter().find_map(find),
            _ => None,
        }
    }
    let props = find(j.get("Exports")?)?.get("Value")?.as_array()?;
    Some(props.iter().map(|p| (p.get("Name").and_then(Value::as_str).unwrap_or_default(), p.get("Value").or_else(|| p.get("EnumValue")).unwrap_or(&Value::Null))).collect())
}

/// For a file both layouts read whole: whether the older layout's reading (`then`) is the right one. The one whose
/// overrides match the game's copy is, else the date (`older`).
fn old_reading_right(today: &Value, then: &Value, game: Option<&Value>, older: bool) -> bool {
    match game.and_then(overrides) {
        Some(g) if overrides(today).as_ref() == Some(&g) => false,
        Some(g) if overrides(then).as_ref() == Some(&g) => true,
        _ => older,
    }
}

fn decode(dir: &Path, rel: &str) -> Option<Value> {
    let mut j = read_json(&dir.join(format!("{rel}.json"))).ok()?;
    bare(&mut j);
    Some(j)
}

/// `rels` (packages inside `mod_extract`) in an older layout, rewritten there in the layout of `usmap`'s build. A file
/// cooked from the game's files (unversioned) mostly reads whole in both layouts, just with other values (2026-10-31:
/// MI_1026300_LobbyTrail_13_309 reads TwoSided true with today's USMAP, false with 3962284's). `game_json`: the game's
/// current copies, where the reading whose overrides match the game's tells the layout. Without one, or when neither
/// matches, `older` decides (the mod was written before the game's last update: the old one). `made`: when the mod was
/// written (Unix seconds, 0 when not known), so only USMAPs from before it are asked (xtra_niagara.rs older_usmaps).
/// `today`: `rels` already decoded with `usmap` under this folder (the material check's own decode), else decoded here.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn relayout(usmap: &str, mod_extract: &Path, rels: &[String], older: bool, made: u64, game: Game<'_>, today: Option<&Path>, work: &Path, progress: &dyn VfxProgressSink) -> Result<Relaid, String> {
    let mut out = Relaid::default();
    let Some(build) = usmap_build(usmap) else { return Ok(out) };
    // what each part took, in the app's log and (REPAKXTRA_TIMING set) on the console: .agent/vfx/bench.mjs reads it
    let mut clock = std::time::Instant::now();
    let mut lap = |what: &str| {
        let line = format!("[relayout timing] {what}: {:.2} s", clock.elapsed().as_secs_f32());
        log::info!("{line}");
        if std::env::var_os("REPAKXTRA_TIMING").is_some() {
            eprintln!("{line}");
        }
        clock = std::time::Instant::now();
    };
    // the layouts the last game updates moved (and below, the ones between each older USMAP and today's): a raw export
    // of any other class reads the same in both
    let mut moved = crate::xtra_usmap_diff::moved_lately();
    let new_layout = crate::xtra_usmap_diff::layout(Path::new(usmap));
    // A mod made before the game's last update, with no game copies to settle a file both layouts read: the older
    // reading is the right one whatever today's says (old_reading_right), so today's decode of every file (14 s for
    // 400 materials) is not made. Only the files no older USMAP reads are decoded with today's, at the end
    let old_first = today.is_none() && older && matches!(game, Game::None);
    let now_json = match today {
        Some(d) => d.to_path_buf(),
        None => {
            let (now, json) = (work.join("now"), work.join("now_json"));
            if !old_first {
                stage_links(mod_extract, &now, rels)?;
                to_json(usmap, &now, &json, progress).await?;
            }
            json
        }
    };
    lap("decode with today's mappings");
    // today's reading of each file, where it read whole: parsed once (a mod's 400 materials are 100 MB of JSON, and
    // each was read from disk for the question below, and again for the list after it)
    // (several files at a time: reading 400 of them one after the other took over a second)
    use rayon::prelude::*;
    let mut whole: std::collections::HashMap<&String, Value> = rels.par_iter().filter_map(|r| Some((r, decode(&now_json, r).filter(|j| decoded(j, &moved).is_some())?))).collect();
    let fetched = match game {
        Game::Fetch(paks) => {
            // only what the copies could settle: material instances today's USMAP reads whole
            let ask: Vec<String> = rels.iter().filter(|r| whole.get(r).is_some_and(|j| overrides(j).is_some())).cloned().collect();
            if ask.is_empty() { None } else { game_copies(paks, usmap, &ask, work, true).await }
        }
        _ => None,
    };
    let game_dir = match game {
        Game::Json(d) => Some(d),
        _ => fetched.as_deref(),
    };
    let game: std::collections::HashMap<&String, Value> = game_dir.map_or_else(Default::default, |g| rels.par_iter().filter_map(|r| Some((r, decode(g, r)?))).collect());
    // (package, today's decode when it read whole)
    let mut pending: Vec<(String, Option<Value>)> = rels
        .iter()
        .filter_map(|r| {
            // (a path listed twice finds the map empty the second time and is read again, as each one used to be)
            let today = whole.remove(r).or_else(|| decode(&now_json, r).filter(|j| decoded(j, &moved).is_some()));
            // Read whole today with the game's own overrides: today's layout is the right one whatever an older USMAP
            // reads (old_reading_right's first case), so no older USMAP is asked about it. For a mod already in
            // today's layout that is every file, and the older decode (5 s for 400 materials) does not run at all
            if today.as_ref().is_some_and(|t| game.get(r).and_then(overrides).is_some_and(|g| overrides(t).as_ref() == Some(&g))) {
                return None;
            }
            (today.is_none() || older || game.contains_key(r)).then(|| (r.clone(), today))
        })
        .collect();
    lap(&format!("game copies and reading {} decodes", rels.len()));
    if pending.is_empty() {
        out.complete = true;
        return Ok(out);
    }
    let fixed_json = work.join("fixed_json");
    let _ = std::fs::remove_dir_all(&fixed_json);
    let mut read_any = false;
    for candidate in older_usmaps(build, (made > 0).then_some(made)).await {
        if pending.is_empty() {
            break;
        }
        let Some(old) = candidate.fetch().await else { continue };
        lap("older mappings fetched");
        read_any = true;
        // what moved between this USMAP and today's: those structs get new headers, the exports' own are remapped
        let (pair, old_layout) = match (crate::xtra_usmap_diff::moved_between(Path::new(&old), Path::new(usmap)), crate::xtra_usmap_diff::layout(Path::new(&old)), &new_layout) {
            (Ok(m), Ok(l), Ok(_)) => (m, l),
            (a, b, c) => {
                log::warn!("[vfx relayout] {old}: {:?} {:?} {:?}", a.err(), b.err(), c.as_ref().err());
                continue;
            }
        };
        moved.extend(pair.iter().cloned());
        lap("older mappings compared with today's");
        let (input, json) = (work.join("old"), work.join("old_json"));
        let names: Vec<String> = pending.iter().map(|(r, _)| r.clone()).collect();
        stage_links(mod_extract, &input, &names)?;
        if to_json(&old, &input, &json, progress).await.is_err() {
            continue;
        }
        lap("decode with older mappings");
        // each file told on its own, several at a time (a mod's 400 materials are 100 MB of JSON read twice here, about
        // a second one after the other), then taken in the list's order so the result is the same
        enum Told {
            Unread,
            Settled,
            Rewritten,
            Failed(String),
        }
        let told: Vec<Told> = pending.par_iter().map(|(r, today)| {
            let Some(j) = decode(&json, r) else { return Told::Unread };
            // read whole today: today's layout is right
            let Some(then) = decoded(&j, &moved) else { return if today.is_none() { Told::Unread } else { Told::Settled } };
            if today.as_ref().and_then(|t| decoded(t, &moved)).is_some_and(|t| t == then) {
                return Told::Settled; // the same in both layouts: nothing to rewrite
            }
            if today.as_ref().is_some_and(|t| !old_reading_right(t, &j, game.get(r), older)) {
                return Told::Settled; // both read whole and today's reading is the right one
            }
            // the file as the tool read it, headers and all: the moved structs' headers go, the exports' are remapped
            let mut same_layout = false;
            let rewritten = read_json(&json.join(format!("{r}.json"))).and_then(|mut raw| {
                let stripped = bare_moved(&mut raw, &pair);
                let remapped = crate::xtra_usmap_diff::remap_headers(&mut raw, &old_layout, new_layout.as_ref().map_err(String::clone)?)?;
                // nothing of it moved between the two layouts: it reads the same in both, and stays as it is
                if old_first && !stripped && remapped == 0 {
                    same_layout = true;
                    return Ok(());
                }
                let to = fixed_json.join(format!("{r}.json"));
                std::fs::create_dir_all(to.parent().unwrap_or(&fixed_json)).and_then(|_| std::fs::write(&to, to_tool_json(&mut raw))).map_err(|e| e.to_string())
            });
            match rewritten {
                Ok(()) if same_layout => Told::Settled,
                Ok(()) => Told::Rewritten,
                Err(e) => Told::Failed(e),
            }
        }).collect();
        let mut left = Vec::new();
        for ((r, today), told) in std::mem::take(&mut pending).into_iter().zip(told) {
            match told {
                Told::Unread => left.push((r, today)),
                Told::Settled => {}
                Told::Rewritten => {
                    out.files.push(r);
                    out.old_build = out.old_build.or(usmap_build(&old));
                }
                Told::Failed(e) => {
                    log::warn!("[vfx relayout] {r}: {e}");
                    if std::env::var_os("REPAKXTRA_TIMING").is_some() {
                        eprintln!("[relayout] {r}: {e}");
                    }
                    out.failed.push(r);
                }
            }
        }
        pending = left;
        lap("compare with the older reading");
    }
    // old_first: what no older USMAP read is read with today's after all (a file already in today's layout)
    // (only when an older USMAP was had and did not read them: with none to ask, today's reading proves nothing)
    if old_first && read_any && !pending.is_empty() {
        let names: Vec<String> = pending.iter().map(|(r, _)| r.clone()).collect();
        stage_links(mod_extract, &work.join("now"), &names)?;
        to_json(usmap, &work.join("now"), &now_json, progress).await?;
        pending.retain(|(r, _)| decode(&now_json, r).filter(|j| decoded(j, &moved).is_some()).is_none());
        lap(&format!("decode {} files no older mappings read with today's", names.len()));
    }
    out.complete = pending.is_empty();
    out.no_usmap = !out.complete && !read_any;
    out.untold = pending.iter().filter(|(_, today)| today.is_some()).map(|(r, _)| r.clone()).collect();
    out.unread = pending.into_iter().filter(|(_, today)| today.is_none()).map(|(r, _)| r).collect();
    if out.files.is_empty() {
        return Ok(out);
    }
    // written with today's USMAP, then read back with it: only a file that reads whole with the same values (every
    // export's properties and trailing native data) goes into the mod
    let (fixed, check) = (work.join("fixed"), work.join("check_json"));
    let _ = std::fs::remove_dir_all(&fixed);
    // one that cannot be written fails the batch but not the others: the check below keeps only what reads back right
    if let Err(e) = crate::vfx_updater::pipeline::step_convert_json_to_uassets(Path::new(""), usmap, &fixed_json.to_string_lossy(), &fixed.to_string_lossy(), progress).await {
        log::warn!("[vfx relayout] {e}");
    }
    lap(&format!("write {} files in today's layout", out.files.len()));
    let written: Vec<&str> = out.files.iter().filter(|r| fixed.join(format!("{r}.uasset")).is_file()).map(String::as_str).collect();
    std::fs::create_dir_all(&fixed).map_err(|e| e.to_string())?;
    std::fs::write(fixed.join("uasset_list.txt"), written.join("\n")).map_err(|e| e.to_string())?;
    to_json(usmap, &fixed, &check, progress).await?;
    lap("read back");
    let mut kept = Vec::new();
    // (several at a time, as above: two decodes and two copies a file)
    let checked: Vec<(String, Option<&str>, bool)> = std::mem::take(&mut out.files).into_par_iter().map(|r| {
        let why = match (decode(&check, &r), decode(&fixed_json, &r)) {
            (Some(a), Some(b)) => match (decoded(&a, &moved), decoded(&b, &moved)) {
                (Some(x), Some(y)) if x == y => None,
                (None, _) => Some("does not read back whole"),
                _ => Some("reads back with other values"),
            },
            (None, _) => Some("was not written"),
            _ => Some("its rewrite could not be read"),
        };
        let copied = why.is_none()
            && ["uasset", "uexp"].iter().all(|x| {
                let (from, to) = (fixed.join(format!("{r}.{x}")), mod_extract.join(format!("{r}.{x}")));
                from.is_file() && std::fs::copy(&from, &to).is_ok()
            });
        (r, why, copied)
    }).collect();
    for (r, why, copied) in checked {
        if let Some(why) = why {
            log::warn!("[vfx relayout] {r}: {why}");
            if std::env::var_os("REPAKXTRA_TIMING").is_some() {
                eprintln!("[relayout] {r}: {why}");
            }
        }
        if copied { kept.push(r) } else { out.failed.push(r) }
    }
    out.files = kept;
    lap("compare and copy into the mod");
    Ok(out)
}

/// pipeline.ts: `files` (package paths inside the run's mod extract) rewritten in today's layout where they are in an
/// older one. `mod_path`: the mod's .utoc, whose date says whether it predates the game's last update.
#[tauri::command]
pub async fn xtra_vfx_relayout(window: Window, mod_path: String, game_paks: String, usmap_path: String, mod_extract: String, files: Vec<String>, stage_dir: String) -> Result<Relaid, String> {
    for p in [&mod_extract, &stage_dir] { crate::xtra_lock::output(Path::new(p)).map_err(crate::xtra_lock::plain)? }
    run(&mod_path, &game_paks, &usmap_path, &mod_extract, &files, &stage_dir, &TauriVfxProgressSink::new(&window)).await
}

/// xtra_vfx_relayout without a window (xtra_vfx.rs vfx_rpc runs the pipeline headless).
pub(crate) async fn run(mod_path: &str, game_paks: &str, usmap_path: &str, mod_extract: &str, files: &[String], stage_dir: &str, progress: &dyn VfxProgressSink) -> Result<Relaid, String> {
    let written = std::fs::metadata(mod_path).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    let written = crate::xtra_stamp::made(Path::new(mod_path), written);
    let updated = crate::xtra_broken::game_containers(Path::new(game_paks)).iter().map(|c| c.2).max().unwrap_or(0);
    let work = Path::new(stage_dir).join("relayout");
    // newer than the update, its date cannot say a file both layouts read whole is old: the game's copies tell (an
    // extract of only those, no dependencies, so only then)
    let game = if written < updated { Game::None } else { Game::Fetch(game_paks) };
    let r = relayout(usmap_path, Path::new(mod_extract), files, written < updated, written, game, None, &work, progress).await;
    let _ = std::fs::remove_dir_all(&work);
    r
}

/// How many of a decode's exports the tool kept as raw bytes (it could not read them).
fn raw_exports(j: &Value) -> usize {
    j.get("Exports").and_then(Value::as_array).map_or(0, |a| a.iter().filter(|e| e.get("$type").and_then(Value::as_str).unwrap_or_default().contains("RawExport")).count())
}

/// raw_exports of the JSON file at `p`, None when it cannot be read. Only the exports' types are kept while parsing (a
/// material's JSON is 250 KB of which this reads one string per export), and a document that is not shaped as the
/// tool writes them is read whole, as before.
fn raw_count(p: &Path) -> Option<usize> {
    #[derive(serde::Deserialize)]
    struct Export {
        #[serde(rename = "$type", default)]
        kind: Option<String>,
    }
    #[derive(serde::Deserialize)]
    struct Doc {
        #[serde(rename = "Exports", default)]
        exports: Option<Vec<Export>>,
    }
    let b = std::fs::read(p).ok()?;
    let b = b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&b);
    match serde_json::from_slice::<Doc>(b) {
        Ok(d) => Some(d.exports.map_or(0, |e| e.iter().filter(|e| e.kind.as_deref().is_some_and(|t| t.contains("RawExport"))).count())),
        Err(_) => serde_json::from_slice::<Value>(b).ok().map(|j| raw_exports(&j)),
    }
}

/// How many exports of each file (a .uasset's path) the tool cannot read with `usmap`. One that does not load has no entry.
async fn raw_counts(files: Vec<String>, usmap: &str) -> Result<std::collections::HashMap<String, usize>, String> {
    let req = crate::vfx_updater::uasset_tool::VfxUatRequest { action: "batch_raw_export_counts", file_paths: Some(files), usmap_path: Some(usmap), ..Default::default() };
    let answer = crate::vfx_updater::uasset_tool::run_vfx_uat_request(Path::new(""), &req).await?;
    if !answer.success {
        return Err(answer.message);
    }
    Ok(answer.message.lines().filter_map(|l| l.split_once('\t')).filter_map(|(n, p)| Some((p.to_string(), n.parse().ok()?))).collect())
}

/// Each of `rels` (packages under `dir`), alone in a folder of its own under `work`, with how many exports `usmap` cannot read.
/// Every one or an error.
async fn raw_alone(dir: &Path, rels: &[String], usmap: &str, work: &Path) -> Result<Vec<usize>, String> {
    let _ = std::fs::remove_dir_all(work);
    let mut files = Vec::new();
    for (i, r) in rels.iter().enumerate() {
        let alone = work.join(i.to_string());
        stage_links(dir, &alone, std::slice::from_ref(r))?;
        files.push(alone.join(format!("{r}.uasset")).to_string_lossy().to_string());
    }
    let counts = raw_counts(files.clone(), usmap).await;
    let _ = std::fs::remove_dir_all(work);
    let counts = counts?;
    files.iter().zip(rels).map(|(f, r)| counts.get(f).copied().ok_or_else(|| format!("{r} could not be read"))).collect()
}

/// Which files are in an older layout, by how many exports could not be read with today's mappings (`now`), with older ones
/// (`then`, None: not read with any), and in the game's own copy (`game`, None: the game has none). Only a file that today's
/// mappings read worse than older ones did, and than they read the game's own copy: what the tool cannot read in any
/// layout, or an edit of the modder's, is no sign of one. Pure.
fn older_by(now: usize, then: Option<usize>, game: Option<usize>) -> bool {
    then.is_some_and(|t| t < now) && game.is_none_or(|g| g < now)
}

/// The older mappings that read `classes` (class names, or how they start) another way than today's and than the newer ones of the
/// list do, newest first. Mappings that store them the same read such a file the same, so asking those again tells
/// nothing: of the eight newest older builds, one or two do not. An error when none could be had, or one could not be compared.
pub(crate) async fn older_readers(usmap: &str, classes: &'static [&'static str]) -> Result<Vec<String>, String> {
    let build = usmap_build(usmap).ok_or("the mappings' build is not in their name")?;
    let (mut out, mut had): (Vec<String>, bool) = (Vec::new(), false);
    for older in older_usmaps(build, None).await {
        let Some(u) = older.fetch().await else { continue };
        had = true;
        let mut other = moves_any(&u, usmap, classes)?;
        for kept in &out {
            other = other && moves_any(&u, kept, classes)?;
        }
        if other {
            out.push(u);
        }
    }
    if had { Ok(out) } else { Err("no older mappings could be read".into()) }
}

/// Whether any of `classes` is stored another way in the mappings at `old` than in those at `new`. Kept while the app runs: a
/// comparison of two files takes a moment, and every mod asks for the same few.
fn moves_any(old: &str, new: &str, classes: &'static [&'static str]) -> Result<bool, String> {
    type Asked = (String, u64, String, u64, &'static [&'static str]);
    static KNOWN: std::sync::Mutex<Vec<(Asked, bool)>> = std::sync::Mutex::new(Vec::new());
    let len = |p: &str| std::fs::metadata(p).map(|m| m.len()).map_err(|e| format!("{p}: {e}"));
    let asked: Asked = (old.to_string(), len(old)?, new.to_string(), len(new)?, classes);
    if let Some((_, known)) = KNOWN.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(a, _)| *a == asked) {
        return Ok(*known);
    }
    let moved = crate::xtra_usmap_diff::moved_between(Path::new(old), Path::new(new))?;
    let any = moved.iter().any(|m| classes.iter().any(|c| m.starts_with(c)));
    KNOWN.lock().unwrap_or_else(|e| e.into_inner()).push((asked, any));
    Ok(any)
}

/// Of `rels` (packages of a mod, extracted under `dir`), those stored in an older game build's layout, read from the files
/// themselves: today's mappings cannot read what an older build's can. No date is asked, and a file whose values the
/// modder changed reads as whole as before. Measured on emotes and effects from before 4042190 and 3962284 (2026-12-01): each
/// reads raw today and whole with its own build's, each current one the other way round, and one cooked in Unreal's editor (property
/// names in the file) reads whole in every layout. `one`: the caller only asks whether there is any, so the ones found are not
/// all. `classes`: what the files are of (older_readers). An error when it cannot be told.
pub(crate) async fn in_older_layout(game_paks: &str, usmap: &str, dir: &Path, rels: &[String], work: &Path, classes: &'static [&'static str], one: bool) -> Result<Vec<String>, String> {
    let now = raw_alone(dir, rels, usmap, &work.join("now")).await?;
    let mut raw: Vec<(String, usize)> = rels.iter().cloned().zip(now).filter(|(_, n)| *n > 0).collect();
    let mut found = Vec::new();
    while !raw.is_empty() && (!one || found.is_empty()) {
        let few: Vec<(String, usize)> = raw.drain(..if one { raw.len().min(4) } else { raw.len() }).collect();
        found.extend(older_among(game_paks, usmap, dir, few, work, classes).await?);
    }
    Ok(found)
}

/// Of `open` (packages under `dir`, with how many exports today's mappings cannot read), those in an older layout.
async fn older_among(game_paks: &str, usmap: &str, dir: &Path, mut open: Vec<(String, usize)>, work: &Path, classes: &'static [&'static str]) -> Result<Vec<String>, String> {
    let readers = older_readers(usmap, classes).await?;
    // every older build stores these classes as today's does: none of the files can be in another layout
    let (mut read_any, mut found) = (readers.is_empty(), Vec::new());
    for u in readers {
        if open.is_empty() {
            break;
        }
        let names: Vec<String> = open.iter().map(|(r, _)| r.clone()).collect();
        let Ok(then) = raw_alone(dir, &names, &u, &work.join("then")).await else { continue };
        read_any = true;
        let (better, rest): (Vec<_>, Vec<_>) = open.into_iter().zip(then).partition(|((_, now), then)| then < now);
        found.extend(better.into_iter().map(|((r, now), then)| (r, now, then)));
        open = rest.into_iter().map(|(o, _)| o).collect();
    }
    if !read_any {
        return Err("no older mappings could be read".into());
    }
    if found.is_empty() {
        return Ok(Vec::new());
    }
    // the same once more, and the game's own copies of them, where it has any
    let names: Vec<String> = found.iter().map(|(r, ..)| r.clone()).collect();
    let again = raw_alone(dir, &names, usmap, &work.join("now")).await?;
    let gx = work.join("game_own");
    let _ = std::fs::remove_dir_all(&gx);
    let req = crate::vfx_updater::uasset_tool::VfxUatRequest {
        action: "extract_iostore_legacy",
        game_paks: Some(game_paks.to_string()),
        output_path: Some(gx.to_string_lossy().to_string()),
        filter_patterns: Some(names.iter().map(|r| crate::xtra_niagara::filter_of(r)).collect()),
        with_deps: Some(false),
        ..Default::default()
    };
    let r = crate::vfx_updater::uasset_tool::run_vfx_uat_request(Path::new(""), &req).await?;
    if !r.success {
        return Err(format!("the game's copies could not be read: {}", r.message));
    }
    let have: Vec<String> = names.iter().filter(|r| gx.join(format!("{r}.uasset")).is_file()).cloned().collect();
    let own: std::collections::HashMap<String, usize> = have.iter().cloned().zip(raw_alone(&gx, &have, usmap, &work.join("now")).await?).collect();
    let _ = std::fs::remove_dir_all(&gx);
    if found.iter().zip(&again).any(|((_, now, _), again)| now != again) {
        return Err("two reads of the same files differ".into());
    }
    Ok(found.into_iter().filter(|(r, now, then)| older_by(*now, Some(*then), own.get(r).copied())).map(|(r, ..)| r).collect())
}

/// pipeline.ts, before packing: of `rels` (rebuilt packages under `dir`, no extension), those that do not read back
/// with `usmap` as well as the JSON they were written from (under `json_dir`): no decode at all, or more exports the
/// tool cannot read than that JSON had. The game's own files keep a few such exports (a KO prompt's widget: 6 of 562,
/// 2026-10-31), so a rebuild is held to its source, not to none. A rebuild that reads worse would crash the game.
#[tauri::command]
pub async fn xtra_vfx_verify(window: Window, usmap_path: String, dir: String, rels: Vec<String>, json_dir: String, stage_dir: String) -> Result<Vec<String>, String> {
    for p in [&json_dir, &stage_dir] { crate::xtra_lock::output(Path::new(p)).map_err(crate::xtra_lock::plain)? }
    verify(&usmap_path, &dir, &rels, &json_dir, &stage_dir, &TauriVfxProgressSink::new(&window)).await
}

/// xtra_vfx_verify without a window (xtra_vfx.rs vfx_rpc runs the pipeline headless).
pub(crate) async fn verify(usmap_path: &str, dir: &str, rels: &[String], json_dir: &str, stage_dir: &str, _progress: &dyn VfxProgressSink) -> Result<Vec<String>, String> {
    if rels.is_empty() {
        return Ok(Vec::new());
    }
    let work = Path::new(&stage_dir).join("verify");
    let input = work.join("in");
    let r = async {
        stage_links(Path::new(dir), &input, rels)?;
        // the tool loads each file as a decode to JSON does and answers with the counts alone (UAssetTool patch 0019):
        // the JSON of 400 materials was 100 MB written and read back for one number each
        // named as stage_links wrote them (the extension added, never swapped in: a name may hold a dot)
        let path = |r: &str| input.join(format!("{r}.uasset")).to_string_lossy().to_string();
        let back = raw_counts(rels.iter().map(|r| path(r)).collect(), usmap_path).await.map_err(|e| format!("The rebuilt files could not be read back: {e}"))?;
        use rayon::prelude::*;
        let source = |r: &str| raw_count(&Path::new(json_dir).join(format!("{r}.json")));
        Ok::<_, String>(
            rels.par_iter()
                .filter(|r| match (back.get(path(r).as_str()).copied(), source(r)) {
                    (Some(back), Some(src)) => back > src,
                    (Some(back), None) => back > 0, // no source JSON (a merged table): whole, or not
                    (None, _) => true,
                })
                .cloned()
                .collect(),
        )
    }
    .await;
    let _ = std::fs::remove_dir_all(&work);
    r
}

/// The game's current copies of `rels` decoded with `usmap`, under `work`/game_json. None when they could not be read.
/// `keep`: the copies are kept for this game build, USMAP and parser (inside vanilla_dir, which goes when any of them
/// changes) and only the ones not yet there are fetched: the game's copy of a material is the same for every mod and
/// every run, and fetching 400 of them took each run about 5 s. Only for the layout check, which reads nothing of a
/// copy but its material overrides (a native struct, read by the USMAP alone). The table merger takes the whole
/// document of a table, whose structs can be read from the files beside it, so it fetches its copies fresh (`keep`
/// false), each run in its own folder as before. A file the extract did not give is never remembered: it is asked for
/// again on the next run, since an extract can miss a file once.
pub(crate) async fn game_copies(game_paks: &str, usmap: &str, rels: &[String], work: &Path, keep: bool) -> Option<std::path::PathBuf> {
    let cache = crate::xtra_vfx::vanilla_dir(game_paks, usmap).join("layout_json");
    let ask: Vec<String> = rels.iter().filter(|r| !keep || !cache.join(format!("{r}.json")).is_file()).cloned().collect();
    if ask.is_empty() {
        return Some(cache);
    }
    let (out, json) = (work.join("game"), work.join("game_json"));
    let _ = std::fs::remove_dir_all(&out);
    let req = crate::vfx_updater::uasset_tool::VfxUatRequest {
        action: "extract_iostore_legacy",
        game_paks: Some(game_paks.to_string()),
        output_path: Some(out.to_string_lossy().to_string()),
        filter_patterns: Some(ask.clone()),
        with_deps: Some(false),
        ..Default::default()
    };
    crate::vfx_updater::uasset_tool::run_vfx_uat_request(Path::new(""), &req).await.ok().filter(|r| r.success)?;
    let have: Vec<String> = ask.iter().filter(|r| out.join(format!("{r}.uasset")).is_file()).cloned().collect();
    stage(&out, &work.join("game_in"), &have, true).ok()?;
    to_json(usmap, &work.join("game_in"), &json, &NoOpProgressSink).await.ok()?;
    if !keep {
        return Some(json);
    }
    // into the cache whole or not at all: written beside its place, then renamed (two runs may fill it at once)
    for (n, r) in have.iter().enumerate() {
        let (from, to) = (json.join(format!("{r}.json")), cache.join(format!("{r}.json")));
        if !from.is_file() {
            continue; // the tool wrote none for it: not known, asked again next run
        }
        let tmp = to.with_extension(format!("tmp{}-{n}", std::process::id()));
        std::fs::create_dir_all(to.parent()?).ok()?;
        if std::fs::copy(&from, &tmp).and_then(|_| std::fs::rename(&tmp, &to)).is_err() {
            let _ = std::fs::remove_file(&tmp);
            return None; // no game copies this run, as when the decode fails
        }
    }
    Some(cache)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_older_layout_is_what_only_older_mappings_read() {
        assert!(older_by(4, Some(0), Some(0)), "an old emote: raw today, whole with its own build's mappings");
        assert!(older_by(4, Some(0), None), "a package of the mod's own");
        assert!(!older_by(0, Some(48), Some(0)), "a current effect an author edited: whole today, raw with the older ones");
        assert!(!older_by(0, Some(0), Some(0)), "cooked with property names: whole in every layout");
        assert!(!older_by(2, Some(2), Some(0)), "what the tool cannot read in any layout");
        assert!(!older_by(2, Some(0), Some(2)), "the game's own copy reads no better");
        assert!(!older_by(2, None, None), "no older mappings read it: not known");
    }

    #[test]
    fn a_raw_export_reads_whole_only_when_its_class_did_not_move() {
        let doc = |second: &str| json!({ "Imports": [{ "ObjectName": "AnimMontage" }, { "ObjectName": "AnimNotifyState_X" }],
            "Exports": [{ "$type": "UAssetAPI.ExportTypes.NormalExport, UAssetAPI", "ClassIndex": -1, "Data": [1], "Extras": "AA==" },
                        { "$type": second, "ClassIndex": -2, "Data": "Ag==" }] });
        let raw = doc("UAssetAPI.ExportTypes.RawExport, UAssetAPI");
        let moved: HashSet<String> = ["AnimMontage".to_string()].into();
        assert_eq!(decoded(&raw, &moved), Some(vec![(&json!([1]), &json!("AA==")), (&json!("Ag=="), &Value::Null)]), "an unmoved class's raw bytes are compared as they are");
        let notify_moved: HashSet<String> = ["AnimNotifyState_X".to_string()].into();
        assert_eq!(decoded(&raw, &notify_moved), None, "a moved class's raw export is not read");
        let mut h = json!({ "Data": [{ "StructType": "MaterialInstanceBasePropertyOverrides", "OriginalStructHeader": {} }, { "StructType": "Guid", "OriginalStructHeader": {} }] });
        bare_moved(&mut h, &["MaterialInstanceBasePropertyOverrides".to_string()].into());
        assert_eq!(h, json!({ "Data": [{ "StructType": "MaterialInstanceBasePropertyOverrides" }, { "StructType": "Guid", "OriginalStructHeader": {} }] }), "for a rewrite only a moved struct's header goes");
        bare(&mut h);
        assert_eq!(h, json!({ "Data": [{ "StructType": "MaterialInstanceBasePropertyOverrides" }, { "StructType": "Guid" }] }), "for a comparison every header goes");
        let mut j = json!({ "NameMap": ["/Game/M_Basic_1026", "MI_A_0", "T_01", "Plain"] });
        let out: Value = serde_json::from_slice(&to_tool_json(&mut j)).unwrap();
        assert_eq!(out["NameMap"], json!(["/Game/M_Basic_1026", "MI_A_0", "T_01", "Plain", "/Game/M_Basic", "MI_A"]), "bases of numbered names, not of _01");
    }

    #[test]
    fn exports_the_tool_cannot_read_are_counted() {
        // a KO prompt's widget keeps some in the game's own copy: a rebuild is held to its source's count
        let j = json!({ "Exports": [{ "$type": "UAssetAPI.ExportTypes.RawExport, UAssetAPI" }, { "$type": "UAssetAPI.ExportTypes.NormalExport, UAssetAPI" }, { "$type": "UAssetAPI.ExportTypes.RawExport, UAssetAPI" }] });
        assert_eq!(raw_exports(&j), 2);
        assert_eq!(raw_exports(&json!({})), 0);
        // the file reader counts the same, whatever the document's shape
        let d = tempfile::tempdir().unwrap();
        for (n, doc) in [j, json!({}), json!({ "Exports": null }), json!({ "Exports": [{ "$type": 3 }, { "x": 1 }, 7] }), json!({ "Exports": "RawExport" })].iter().enumerate() {
            let p = d.path().join(format!("{n}.json"));
            std::fs::write(&p, [&[0xEF, 0xBB, 0xBF], doc.to_string().as_bytes()].concat()).unwrap();
            assert_eq!(raw_count(&p), Some(raw_exports(doc)), "{doc}");
        }
        std::fs::write(d.path().join("bad.json"), "{").unwrap();
        assert_eq!(raw_count(&d.path().join("bad.json")), None);
        assert_eq!(raw_count(&d.path().join("none.json")), None);
    }

    #[test]
    fn the_reading_that_matches_the_games_overrides_tells_the_layout() {
        // MI_1026300_LobbyTrail_13_309 (2026-10-31): today's USMAP reads TwoSided true, 3962284's false
        let mi = |two_sided: bool| json!({ "Exports": [{ "Data": [{ "Name": "BasePropertyOverrides", "StructType": "MaterialInstanceBasePropertyOverrides",
            "Value": [{ "Name": "bOverride_TwoSided", "Value": true }, { "Name": "TwoSided", "Value": two_sided }] }] }] });
        let (new, old) = (mi(true), mi(false));
        assert!(!old_reading_right(&new, &old, Some(&new), true), "matches the game's today: new layout, whatever the date");
        assert!(old_reading_right(&old, &new, Some(&new), false), "the old reading matches the game's: old layout, whatever the date");
        assert!(old_reading_right(&new, &old, None, true) && !old_reading_right(&new, &old, None, false), "no game copy: the date");
        let other = mi(true);
        assert!(!old_reading_right(&old, &old, Some(&other), false), "neither matches: the date");
    }

    /// The catboy eyes material (CatboyPantherBodyLights, cooked before 3984769): rewritten, it reads whole with today's
    /// USMAP. The installed copy was rewritten on 2026-10-30, so this reads a copy made before the update (the mods
    /// project's 2026-10-22 build, or REPAKXTRA_OLD_LAYOUT_MOD). Run with --ignored on a PC with the game and that copy.
    #[tokio::test]
    #[ignore]
    async fn the_catboy_eyes_material_moves_to_the_new_layout() {
        let paks = r"C:\Program Files (x86)\Steam\steamapps\common\MarvelRivals\MarvelGame\Marvel\Content\Paks";
        let utoc = std::env::var("REPAKXTRA_OLD_LAYOUT_MOD").unwrap_or_else(|_| {
            let home = std::env::var("USERPROFILE").unwrap_or_default();
            format!(r"{home}\Programming\Modding\Claude Assisted Mods\Misc\vfxupdate_20261022\iostore\CatboyPantherBodyLights_9999999_P.utoc")
        });
        let usmap = crate::vfx_updater::commands::saved_usmap_path().expect("a saved USMAP");
        let work = std::env::temp_dir().join("repakxtra-relayout-test");
        let _ = std::fs::remove_dir_all(&work);
        let x = work.join("extract");
        let req = crate::vfx_updater::uasset_tool::VfxUatRequest {
            action: "extract_iostore_legacy",
            game_paks: Some(paks.into()),
            mod_path: Some(utoc.clone()),
            output_path: Some(x.to_string_lossy().into()),
            filter_patterns: Some(vec!["Lobby/MI_1026001_Eyes".into()]),
            with_deps: Some(false),
            ..Default::default()
        };
        assert!(crate::vfx_updater::uasset_tool::run_vfx_uat_request(Path::new(""), &req).await.unwrap().success);
        let rel = "Marvel/Content/Marvel/Characters/1026/1026001/Materials/Lobby/MI_1026001_Eyes".to_string();
        // as a run asks it: only USMAPs from before the mod was written
        let made = std::fs::metadata(&utoc).unwrap().modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        let made = crate::xtra_stamp::made(Path::new(&utoc), made);
        let r = relayout(&usmap, &x, std::slice::from_ref(&rel), true, made, Game::None, None, &work.join("w"), &NoOpProgressSink).await.unwrap();
        assert_eq!(r.files, vec![rel.clone()], "rewritten: {r:?}");
        // again, as the update (written after the game update): in today's layout, nothing left to rewrite
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        let again = relayout(&usmap, &x, std::slice::from_ref(&rel), false, now, Game::None, None, &work.join("w2"), &NoOpProgressSink).await.unwrap();
        assert!(again.files.is_empty() && again.unread.is_empty() && again.failed.is_empty(), "{again:?}");
        let _ = std::fs::remove_dir_all(&work);
    }
}
