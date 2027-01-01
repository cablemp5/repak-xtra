//! repakxtra: a patch that inserts properties shifts older cooked files and crashes the game, so they are rewritten in today's layout and read back
//! Each file is read with the newest older USMAP that reads it whole; only a rewrite that reads back with the same values goes in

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
    /// Why each of `failed` was not rewritten, as "<file name>: <why>", in its order
    why: Vec<String>,
    /// The build whose USMAP read the newest of them
    old_build: Option<u64>,
    /// Every file's layout was told (none left unread, or unsettled for want of an older USMAP)
    pub(crate) complete: bool,
    /// Read whole today, but no older USMAP read them to tell whether they are in its layout
    untold: Vec<String>,
    /// an older USMAP the search came to could not be fetched, so unread and untold files may be told on a later try
    pub(crate) no_usmap: bool,
}

/// Whether a mod was made before the game update that moved the layouts, after it, or neither for certain.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Age {
    Older,
    Newer,
    Unknown,
}

impl Age {
    pub(crate) fn for_scan(self) -> Self {
        match self { Self::Older => Self::Unknown, a => a }
    }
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

/// None when the tool could not read an export whose class layout moved (an unmoved raw export is compared as its bytes)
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

/// The classes of a decode's exports, None when one is not a native class (its layout is not in the mappings alone). Pure.
fn classes_in(j: &Value) -> Option<Vec<String>> {
    j.get("Exports")?.as_array()?.iter().map(|e| class_of(j, e).map(String::from)).collect()
}

/// decodes compare by values alone, since a rewrite gives moved structs new headers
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

/// moved structs lose their kept header so the tool writes a new one, since its own new ones are wrong for some structs
fn bare_moved(v: &mut Value, moved: &HashSet<String>) -> bool {
    match v {
        Value::Object(m) => {
            let here = m.get("StructType").and_then(Value::as_str).is_some_and(|t| moved.contains(t));
            if here {
                m.remove("OriginalStructHeader");
            }
            m.values_mut().fold(here, |any, v| bare_moved(v, moved) | any)
        }
        Value::Array(a) => a.iter_mut().fold(false, |any, v| bare_moved(v, moved) | any),
        _ => false,
    }
}

/// Copies a rewritten .uasset/.uexp pair through temp files with backup rollback so a failed rename never leaves a mixed pair.
fn copy_pair_atomically(from_dir: &Path, to_dir: &Path, rel: &str) -> bool {
    let entries: [(std::path::PathBuf, std::path::PathBuf, std::path::PathBuf, std::path::PathBuf); 2] = ["uasset", "uexp"].map(|x| {
        (
            from_dir.join(format!("{rel}.{x}")),
            to_dir.join(format!("{rel}.{x}.relayout_tmp")),
            to_dir.join(format!("{rel}.{x}.relayout_bak")),
            to_dir.join(format!("{rel}.{x}")),
        )
    });
    if !entries.iter().all(|(src, tmp, _, _)| src.is_file() && std::fs::copy(src, tmp).is_ok()) {
        entries.iter().for_each(|(_, tmp, _, _)| { let _ = std::fs::remove_file(tmp); });
        return false;
    }
    let mut backed_up = [false; 2];
    let mut placed = [false; 2];
    let rollback = |backed_up: &[bool; 2], placed: &[bool; 2]| {
        for (i, (_, tmp, bak, dst)) in entries.iter().enumerate() {
            let _ = std::fs::remove_file(tmp);
            if backed_up[i] {
                let _ = std::fs::rename(bak, dst);
            } else if placed[i] {
                let _ = std::fs::remove_file(dst);
            }
        }
    };
    for (i, (_, _, bak, dst)) in entries.iter().enumerate() {
        if dst.is_file() {
            if std::fs::rename(dst, bak).is_err() {
                rollback(&backed_up, &placed);
                return false;
            }
            backed_up[i] = true;
        }
    }
    for (i, (_, tmp, _, dst)) in entries.iter().enumerate() {
        if std::fs::rename(tmp, dst).is_err() {
            rollback(&backed_up, &placed);
            return false;
        }
        placed[i] = true;
    }
    for (i, (_, _, bak, _)) in entries.iter().enumerate() {
        if backed_up[i] {
            let _ = std::fs::remove_file(bak);
        }
    }
    true
}

/// In old_first mode, drops failed rewrites whose original already decodes identically under today's USMAP.
fn settle_unchanged_failures(failed: &mut Vec<String>, orig_json: &Path, fixed_json: &Path, moved: &HashSet<String>) {
    failed.retain(|r| {
        let same = matches!(
            (decode(orig_json, r), decode(fixed_json, r)),
            (Some(a), Some(b)) if decoded(&a, moved).is_some_and(|x| decoded(&b, moved) == Some(x))
        );
        if same {
            log::info!("[vfx relayout] {r}: already matches today's layout, kept as is");
        }
        !same
    });
}

/// a rewrite written here in place of the tool's JSON write, into `to`
fn native_write(mod_extract: &Path, r: &str, json: &Value, to: &Path) -> Result<(), String> {
    if mod_extract.join(format!("{r}.ubulk")).exists() {
        return Err("bulk data".into());
    }
    let read = |x: &str| std::fs::read(mod_extract.join(format!("{r}.{x}"))).map_err(|e| e.to_string());
    let (ua, ue) = crate::xtra_layout_write::write(&read("uasset")?, &read("uexp")?, json)?;
    let at = to.join(format!("{r}.uasset"));
    std::fs::create_dir_all(at.parent().unwrap_or(to)).map_err(|e| e.to_string())?;
    std::fs::write(&at, ua).and_then(|_| std::fs::write(to.join(format!("{r}.uexp")), ue)).map_err(|e| e.to_string())
}

/// every name's base goes in the NameMap, since the tool cannot write a numbered name when only the whole string is listed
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

/// material overrides by property name tell two layouts' readings apart, since mods keep the game's overrides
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

/// Which reading matches the game's material overrides. Both the scanner and updater can use this evidence.
fn old_reading_right(today: &Value, then: &Value, game: Option<&Value>) -> Option<bool> {
    match game.and_then(overrides) {
        Some(g) if overrides(today).as_ref() == Some(&g) => Some(false),
        Some(g) if overrides(then).as_ref() == Some(&g) => Some(true),
        _ => None,
    }
}

/// The existing updater's preference when both layouts decode. The scanner never supplies Older.
fn repair_preference(age: Age) -> Option<bool> {
    match age { Age::Older => Some(true), Age::Newer => Some(false), Age::Unknown => None }
}

/// What one older USMAP's decode tells of a file.
#[derive(Debug, PartialEq)]
enum Told {
    Unread,
    /// read whole in this layout too, with other values, and nothing tells which is right
    Two,
    /// would have counted as today's, had a newer older USMAP not read it whole with other values
    StillTwo,
    Settled,
    /// in this older layout: to be rewritten (from `tell`, only asked for)
    Rewritten,
    Failed(String),
}

/// Of a file read whole by today's USMAP (`today`) or not (None), what the older decode `j` tells. `two`: a newer older USMAP read
/// it whole with other values than today's and nothing told which is right (its build), and whether one since read it as today's
/// do or not whole (held). That stays untold: such an older one says nothing of the newer layout, so it never makes the file
/// today's, and once one held it no even older reading makes it old either (the search stopped there before). Pure.
fn tell(today: Option<&Value>, j: &Value, game: Option<&Value>, moved: &HashSet<String>, age: Age, two: Option<(u64, bool)>) -> Told {
    // read whole today and not with this USMAP: today's layout is right, unless a newer older one read it whole as well
    let Some(then) = decoded(j, moved) else {
        return match (today, two) {
            (None, _) => Told::Unread,
            (Some(_), Some(_)) => Told::StillTwo,
            (Some(_), None) => Told::Settled,
        };
    };
    if today.and_then(|t| decoded(t, moved)).is_some_and(|t| t == then) {
        // the same in both layouts: nothing to rewrite
        return if two.is_some() { Told::StillTwo } else { Told::Settled };
    }
    match today.map(|t| old_reading_right(t, j, game).or(repair_preference(age))) {
        Some(Some(false)) => Told::Settled, // both read whole and today's reading is the right one
        Some(None) => Told::Two,            // nothing tells which is: it stays untold
        _ if two.is_some_and(|(_, held)| held) => Told::StillTwo,
        _ => Told::Rewritten,
    }
}

fn decode(dir: &Path, rel: &str) -> Option<Value> {
    let mut j = read_json(&dir.join(format!("{rel}.json"))).ok()?;
    bare(&mut j);
    Some(j)
}

/// rewrites older-layout packages into today's layout; a file is told by the game's copy when one reading matches its overrides, else by the newest older
/// USMAP that reads it whole, else by the mod's age A file that none of these tells stays untold
#[allow(clippy::too_many_arguments)]
pub(crate) async fn relayout(usmap: &str, mod_extract: &Path, rels: &[String], age: Age, made: u64, game: Game<'_>, today: Option<&Path>, work: &Path, progress: &dyn VfxProgressSink) -> Result<Relaid, String> {
    relayout_with_moves(usmap, mod_extract, rels, age, made, game, today, work, progress, crate::xtra_usmap_diff::moved_lately).await
}

async fn relayout_with_moves(usmap: &str, mod_extract: &Path, rels: &[String], age: Age, made: u64, game: Game<'_>, today: Option<&Path>, work: &Path, progress: &dyn VfxProgressSink, moves: fn() -> HashSet<String>) -> Result<Relaid, String> {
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
    // a raw export of a class no update moved reads the same in both layouts, so only moved classes are decoded twice
    let mut moved = moves();
    // a repair tries the older reading first for a mod older than the update (only files no older USMAP reads decode twice), and each rewrite must read back the same
    let old_first = today.is_none() && age == Age::Older && matches!(game, Game::None);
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
    // today's reading is parsed once and several files at a time, since a mod's 400 materials are 100 MB of JSON
    use rayon::prelude::*;
    let mut whole: std::collections::HashMap<&String, Value> = rels.par_iter().filter_map(|r| Some((r, decode(&now_json, r).filter(|j| decoded(j, &moved).is_some())?))).collect();
    let mut asked: Vec<String> = Vec::new();
    let of = match game { Game::Fetch(paks) => paks, _ => "" };
    let fetched = match game {
        Game::Fetch(paks) => {
            // only what the copies could settle: material instances today's USMAP reads whole
            let ask: Vec<String> = rels.iter().filter(|r| whole.get(r).is_some_and(|j| overrides(j).is_some())).cloned().collect();
            if ask.is_empty() {
                None
            } else {
                let dir = game_copies(paks, usmap, &ask, work, true).await.map_err(|_| UNREAD_COPIES)?;
                asked = ask;
                Some(dir)
            }
        }
        _ => None,
    };
    let game_dir = match game {
        Game::Json(d) => Some(d),
        _ => fetched.as_deref(),
    };
    let game: std::collections::HashMap<&String, Value> = game_dir.map_or_else(Default::default, |g| rels.par_iter().filter_map(|r| Some((r, decode(g, r)?))).collect());
    // a file that did not read is not 'the game has none'; a path spelled another way than the game's own gets no such check
    let missing: Vec<&String> = asked.iter().filter(|r| ["marvel/", "engine/"].iter().any(|root| r.to_ascii_lowercase().starts_with(root)) && !game.contains_key(r)).collect();
    if !missing.is_empty() {
        // one that was kept and does not parse (the power went as it was written) is fetched again by the next try
        missing.iter().filter(|r| !r.contains("..")).for_each(|r| { let _ = std::fs::remove_file(fetched.as_deref().unwrap_or(Path::new("")).join(format!("{r}.json"))); });
        let list = crate::xtra_broken::game_assets(Path::new(of)).filter(crate::xtra_broken::whole_list).ok_or(UNREAD_COPIES)?;
        if missing.iter().any(|r| list.contains_key(&crate::xtra_broken::match_key(&format!("{r}.uasset")))) {
            return Err(UNREAD_COPIES.into());
        }
    }
    // (package, today's decode when it read whole, the build of an older USMAP that read it whole with other values and nothing told which is right)
    let mut pending: Vec<(String, Option<Value>, Option<(u64, bool)>)> = rels
        .iter()
        .filter_map(|r| {
            // (a path listed twice finds the map empty the second time and is read again, as each one used to be)
            let today = whole.remove(r).or_else(|| decode(&now_json, r).filter(|j| decoded(j, &moved).is_some()));
            // a file that reads whole today with the game's overrides is in today's layout, so no older USMAP is asked; that skips a 5 s decode
            if today.as_ref().is_some_and(|t| game.get(r).and_then(overrides).is_some_and(|g| overrides(t).as_ref() == Some(&g))) {
                return None;
            }
            (today.is_none() || age != Age::Newer || game.contains_key(r)).then(|| (r.clone(), today, None))
        })
        .collect();
    lap(&format!("game copies and reading {} decodes", rels.len()));
    if pending.is_empty() {
        out.complete = true;
        return Ok(out);
    }
    use crate::xtra_usmap_diff::{layout, moved_between, reads_alike, Mapping};
    let current = Mapping::load(Path::new(usmap))?;
    let new_layout = layout(&current);
    let (fixed_json, tool_json, fixed) = (work.join("fixed_json"), work.join("tool_json"), work.join("fixed"));
    for d in [&fixed_json, &tool_json, &fixed] {
        let _ = std::fs::remove_dir_all(d);
    }
    let native = crate::xtra_native_route::enabled();
    let mut reasons: std::collections::HashMap<String, String> = Default::default();
    let mut read_any = false;
    // an older USMAP that cannot be had ends the search: what is left stays untold and is asked again, never told by an older one
    let mut missing = false;
    // the classes of every file asked about (None when one is not known): an older USMAP that stores them, and all they hold, as
    // one already asked does reads each file the same, so it is not asked again (a mod's materials: 8 decodes were 2 layouts)
    let classes: Option<Vec<String>> = pending
        .iter()
        .map(|(r, today, _)| match today {
            Some(t) => classes_in(t),
            None => decode(&now_json, r).and_then(|j| classes_in(&j)),
        })
        .collect::<Option<Vec<Vec<String>>>>()
        .map(|c| {
            let mut c = c.concat();
            c.sort();
            c.dedup();
            c
        });
    let mut asked: Vec<(String, Mapping)> = Vec::new();
    for candidate in older_usmaps(build, (made > 0).then_some(made)).await {
        // what is left read whole in two layouts, held by an older one or with no game copy to tell which: no older USMAP can tell it
        if pending.iter().all(|(r, _, two)| two.is_some_and(|(_, held)| held || game.get(r).and_then(overrides).is_none())) {
            break;
        }
        let Some(old) = candidate.fetch().await else {
            missing = true;
            break;
        };
        lap("older mappings fetched");
        read_any = true;
        let previous = Mapping::load(Path::new(&old))?;
        if let Some((a, _)) = classes.as_ref().and_then(|c| asked.iter().find(|(_, a)| reads_alike(a, &previous, c))) {
            log::info!("[vfx relayout] {}: reads these files as {} does, not asked again", usmap_build(&old).unwrap_or(0), usmap_build(a).unwrap_or(0));
            continue;
        }
        // what moved between this USMAP and today's: those structs get new headers, the exports' own are remapped
        let (pair, old_layout) = match (moved_between(&previous, &current), layout(&previous), &new_layout) {
            (Ok(m), Ok(l), Ok(_)) => (m, l),
            (a, b, c) => {
                log::warn!("[vfx relayout] {old}: {:?} {:?} {:?}", a.err(), b.err(), c.as_ref().err());
                continue;
            }
        };
        moved.extend(pair.iter().cloned());
        lap("older mappings compared with today's");
        let (input, json, here) = (work.join("old"), work.join("old_json"), work.join("old_native"));
        let names: Vec<String> = pending.iter().map(|(r, ..)| r.clone()).collect();
        // read here what is proven to read as the tool reads it; the tool reads the rest
        let _ = std::fs::remove_dir_all(&here);
        let (read_here, declined) = if native { crate::xtra_mi_read::decode_all(&previous, mod_extract, &names, &here) } else { Default::default() };
        let rest: Vec<String> = names.iter().filter(|r| !read_here.contains(*r)).cloned().collect();
        if !rest.is_empty() {
            stage_links(mod_extract, &input, &rest)?;
            if to_json(&old, &input, &json, progress).await.is_err() {
                continue;
            }
        }
        if native {
            let line = format!("[vfx relayout] {} read here, {} by the tool{}", read_here.len(), rest.len(), declined.first().map_or(String::new(), |(r, e)| format!(", as {r}: {e}")));
            log::info!("{line}");
            if std::env::var_os("REPAKXTRA_TIMING").is_some() {
                eprintln!("{line}");
            }
        }
        asked.push((old.clone(), previous));
        lap("decode with older mappings");
        // told several at a time, then taken in list order; None: read here, but its rewrite needs the tool's reading
        let one = |r: &String, today: &Option<Value>, two: Option<(u64, bool)>, dir: &Path, ours: bool| -> Option<Told> {
            let Some(j) = decode(dir, r) else { return Some(Told::Unread) };
            match tell(today.as_ref(), &j, game.get(r), &moved, age, two) {
                Told::Rewritten => {}
                told => return Some(told),
            }
            // the file as the tool read it, headers and all: the moved structs' headers go, the exports' are remapped
            let mut same_layout = false;
            let mut tool_needed = false;
            let rewritten = read_json(&dir.join(format!("{r}.json"))).and_then(|mut raw| {
                let stripped = bare_moved(&mut raw, &pair);
                let remapped = crate::xtra_usmap_diff::remap_headers(&mut raw, &old_layout, new_layout.as_ref().map_err(String::clone)?)?;
                // nothing of it moved between the two layouts: it reads the same in both, and stays as it is
                if old_first && !stripped && remapped == 0 {
                    same_layout = true;
                    return Ok(());
                }
                let to = fixed_json.join(format!("{r}.json"));
                let bytes = to_tool_json(&mut raw);
                // the tool writes what this cannot: a moved nested struct's new header, bulk data, or anything not proven equal to its write
                let own = (native && !stripped).then(|| native_write(mod_extract, r, &raw, &fixed));
                if ours && !matches!(own, Some(Ok(()))) {
                    tool_needed = true;
                    return Ok(());
                }
                std::fs::create_dir_all(to.parent().unwrap_or(&fixed_json)).and_then(|_| std::fs::write(&to, &bytes)).map_err(|e| e.to_string())?;
                if native && !matches!(own, Some(Ok(()))) {
                    if let Some(Err(e)) = &own {
                        log::info!("[vfx relayout] {r}: the tool writes it: {e}");
                    }
                    let tool = tool_json.join(format!("{r}.json"));
                    let _ = std::fs::remove_file(&tool);
                    std::fs::create_dir_all(tool.parent().unwrap_or(&tool_json))
                        .and_then(|_| std::fs::hard_link(&to, &tool).or_else(|_| std::fs::copy(&to, &tool).map(|_| ())))
                        .map_err(|e| e.to_string())?;
                }
                Ok(())
            });
            match rewritten {
                Ok(()) if tool_needed => None,
                Ok(()) if same_layout => Some(Told::Settled),
                Ok(()) => Some(Told::Rewritten),
                Err(e) => Some(Told::Failed(e)),
            }
        };
        let mut told: Vec<Option<Told>> = pending.par_iter().map(|(r, today, two)| {
            let here_too = read_here.contains(r);
            one(r, today, *two, if here_too { &here } else { &json }, here_too)
        }).collect();
        let redo: Vec<String> = pending.iter().zip(&told).filter(|(_, t)| t.is_none()).map(|((r, ..), _)| r.clone()).collect();
        if !redo.is_empty() {
            let whole = work.join("old_json_tool");
            stage_links(mod_extract, &input, &redo)?;
            let read = to_json(&old, &input, &whole, progress).await.is_ok();
            for ((r, today, two), t) in pending.iter().zip(told.iter_mut()).filter(|(_, t)| t.is_none()) {
                *t = Some(if read { one(r, today, *two, &whole, false).unwrap_or(Told::Unread) } else { Told::Unread });
            }
            lap(&format!("decode {} files with older mappings for the tool's write", redo.len()));
        }
        let told: Vec<Told> = told.into_iter().map(|t| t.unwrap_or(Told::Unread)).collect();
        let mut left = Vec::new();
        // what this USMAP told, in the app's log: (settled, rewritten, read whole in two layouts, kept untold against an older reading, unread)
        let mut tally = [0usize; 5];
        let this = usmap_build(&old);
        for ((r, today, two), told) in std::mem::take(&mut pending).into_iter().zip(told) {
            match told {
                Told::Unread => {
                    tally[4] += 1;
                    left.push((r, today, two));
                }
                Told::Two => {
                    tally[2] += 1;
                    left.push((r, today, two.or(this.map(|b| (b, false)))));
                }
                Told::StillTwo => {
                    tally[3] += 1;
                    if tally[3] <= 3 {
                        log::info!("[vfx relayout] {r}: {} reads it as today's do, not whole, or old after one that did, {} read it whole with other values: untold", this.unwrap_or(0), two.map_or(0, |t| t.0));
                    }
                    left.push((r, today, two.map(|(b, _)| (b, true))));
                }
                Told::Settled => tally[0] += 1,
                Told::Rewritten => {
                    tally[1] += 1;
                    out.files.push(r);
                    out.old_build = out.old_build.or(usmap_build(&old));
                }
                Told::Failed(e) => {
                    log::warn!("[vfx relayout] {r}: {e}");
                    if std::env::var_os("REPAKXTRA_TIMING").is_some() {
                        eprintln!("[relayout] {r}: {e}");
                    }
                    reasons.insert(r.clone(), e);
                    out.failed.push(r);
                }
            }
        }
        log::info!("[vfx relayout] {}: {} settled, {} rewritten, {} read whole in two layouts, {} kept untold, {} unread", this.unwrap_or(0), tally[0], tally[1], tally[2], tally[3], tally[4]);
        pending = left;
        lap("compare with the older reading");
    }
    // with an older USMAP that read nothing, a file that reads whole today counts as today's; with none to ask, that proves nothing
    if old_first && read_any && !missing && !pending.is_empty() {
        let names: Vec<String> = pending.iter().map(|(r, ..)| r.clone()).collect();
        stage_links(mod_extract, &work.join("now"), &names)?;
        to_json(usmap, &work.join("now"), &now_json, progress).await?;
        pending.retain(|(r, ..)| decode(&now_json, r).filter(|j| decoded(j, &moved).is_some()).is_none());
        lap(&format!("decode {} files no older mappings read with today's", names.len()));
    }
    out.complete = pending.is_empty();
    out.no_usmap = !out.complete && (!read_any || missing);
    out.untold = pending.iter().filter(|(_, today, _)| today.is_some()).map(|(r, ..)| r.clone()).collect();
    out.unread = pending.into_iter().filter(|(_, today, _)| today.is_none()).map(|(r, ..)| r).collect();
    if out.files.is_empty() {
        out.why = reasons_of(&out.failed, &reasons);
        return Ok(out);
    }
    // a rewrite is read back with today's USMAP, and only a file with the same values goes into the mod
    let check = work.join("check_json");
    // one that cannot be written fails the batch but not the others: the check below keeps only what reads back right
    let input = if native { &tool_json } else { &fixed_json };
    if input.is_dir() {
        if let Err(e) = crate::vfx_updater::pipeline::step_convert_json_to_uassets(Path::new(""), usmap, &input.to_string_lossy(), &fixed.to_string_lossy(), progress).await {
            log::warn!("[vfx relayout] {e}");
        }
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
            (None, _) if fixed.join(format!("{r}.uasset")).is_file() => Some("does not read back"),
            (None, _) => Some("was not written"),
            _ => Some("its rewrite could not be read"),
        };
        let copied = why.is_none() && copy_pair_atomically(&fixed, mod_extract, &r);
        (r, why, copied)
    }).collect();
    for (r, why, copied) in checked {
        if let Some(why) = why {
            log::warn!("[vfx relayout] {r}: {why}");
            if std::env::var_os("REPAKXTRA_TIMING").is_some() {
                eprintln!("[relayout] {r}: {why}");
            }
        }
        if copied {
            kept.push(r)
        } else {
            reasons.insert(r.clone(), why.unwrap_or("could not be copied into the mod").into());
            out.failed.push(r)
        }
    }
    out.files = kept;
    // In old_first mode, a file whose rewrite failed readback may already decode identically under today's USMAP.
    if old_first && !out.failed.is_empty() {
        let (orig_now, orig_json) = (work.join("orig_now"), work.join("orig_now_json"));
        if stage_links(mod_extract, &orig_now, &out.failed).is_ok()
            && to_json(usmap, &orig_now, &orig_json, progress).await.is_ok()
        {
            settle_unchanged_failures(&mut out.failed, &orig_json, &fixed_json, &moved);
        }
    }
    out.why = reasons_of(&out.failed, &reasons);
    lap("compare and copy into the mod");
    Ok(out)
}

fn reasons_of(failed: &[String], reasons: &std::collections::HashMap<String, String>) -> Vec<String> {
    failed.iter().map(|r| format!("{}: {}", r.rsplit('/').next().unwrap_or(r), reasons.get(r).map_or("not rewritten", String::as_str))).collect()
}

/// rewrites files in today's layout where they are in an older one; mod_path's date says whether it predates the last game update
#[tauri::command]
pub async fn xtra_vfx_relayout(window: Window, mod_path: String, game_paks: String, usmap_path: String, mod_extract: String, files: Vec<String>, stage_dir: String) -> Result<Relaid, String> {
    for p in [&mod_extract, &stage_dir] { crate::xtra_lock::output(Path::new(p)).map_err(crate::xtra_lock::plain)? }
    run(&mod_path, &game_paks, &usmap_path, &mod_extract, &files, &stage_dir, &TauriVfxProgressSink::new(&window)).await
}

/// pipeline.ts GAME_UNREAD looks for it: an update that ends with it is not kept as a failed one.
const UNREAD_COPIES: &str = "one of the game's files could not be read";

/// The tool could not read the game's copies.
const UNDECODED: &str = "the game's copies could not be read";

/// xtra_vfx_relayout without a window (xtra_vfx.rs vfx_rpc runs the pipeline headless).
pub(crate) async fn run(mod_path: &str, game_paks: &str, usmap_path: &str, mod_extract: &str, files: &[String], stage_dir: &str, progress: &dyn VfxProgressSink) -> Result<Relaid, String> {
    let written = std::fs::metadata(mod_path).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    let written = crate::xtra_stamp::made(Path::new(mod_path), written);
    let updated = crate::xtra_broken::game_containers(Path::new(game_paks)).iter().map(|c| c.2).max().unwrap_or(0);
    let work = Path::new(stage_dir).join("relayout");
    // a file newer than the update cannot be dated as old, so the game's copies decide, fetched alone with no dependencies
    let game = if written < updated { Game::None } else { Game::Fetch(game_paks) };
    let age = if written < updated { Age::Older } else { Age::Newer };
    let kept = Path::new(stage_dir).join(TODAY_JSON);
    let _ = std::fs::remove_dir_all(&kept);
    let before = usmap_id(usmap_path);
    let r = relayout(usmap_path, Path::new(mod_extract), files, age, written, game, None, &work, progress).await;
    // an older mod is decoded with today's USMAP only in part, from a folder without the files older ones settled
    if let Ok(out) = &r {
        // Reuse verification's decode only for an identical batch, including bulk data. Step 2 still checks outside schemas.
        if !files.is_empty() && out.files == files && out.complete && before.is_some() && before == usmap_id(usmap_path) {
            let fixed = work.join("fixed");
            let exact = files.iter().all(|f| bytes_id(&fixed, f).is_some_and(|b| Some(b) == bytes_id(Path::new(mod_extract), f)));
            if exact {
                keep_today(&work.join("check_json"), &kept, files, &Relaid::default(), usmap_path, Path::new(mod_extract));
            }
        } else if written >= updated {
            keep_today(&work.join("now_json"), &kept, files, out, usmap_path, Path::new(mod_extract));
        }
    }
    let _ = std::fs::remove_dir_all(&work);
    r
}

/// Where relayout leaves its decode with today's USMAP for step 2 (mod_json), beside the list of files it may hand over.
const TODAY_JSON: &str = "today_json";

/// Keeps today's decode of the files relayout left as they are in the mod and read whole: a rewritten or failed one's JSON
/// is of its old bytes and an unread one's is partial, so neither is listed. Each listed file carries the identity of its
/// bytes, and the list the identity of the USMAP, so step 2 hands over only what still matches. Without the list nothing is.
fn keep_today(now_json: &Path, kept: &Path, files: &[String], out: &Relaid, usmap: &str, mod_extract: &Path) {
    let _ = std::fs::remove_dir_all(kept);
    let changed: HashSet<&String> = out.files.iter().chain(&out.failed).chain(&out.unread).collect();
    let same: Vec<String> = files.iter().filter(|f| !changed.contains(f)).filter_map(|f| Some(format!("{f}\t{}", bytes_id(mod_extract, f)?))).collect();
    let Some(mapping) = usmap_id(usmap) else { return };
    if std::fs::rename(now_json, kept).is_ok() && std::fs::write(kept.join("same.txt"), format!("{mapping}\n{}", same.join("\n"))).is_err() {
        let _ = std::fs::remove_dir_all(kept);
    }
}

fn usmap_id(usmap: &str) -> Option<String> {
    let id = crate::xtra_usmap_diff::content_id(Path::new(usmap))?;
    Some(format!("{usmap}\t{id:02x?}"))
}

/// A hash of a package's bytes, the same files stage_links hands the tool.
fn bytes_id(dir: &Path, rel: &str) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    std::fs::read(dir.join(format!("{rel}.uasset"))).ok()?.hash(&mut h);
    for x in ["uexp", "ubulk"] {
        std::fs::read(dir.join(format!("{rel}.{x}"))).ok().hash(&mut h);
    }
    Some(h.finish())
}

/// Step 2: the mod's listed files (uasset_list.txt) to JSON. With `hand_over`, a file relayout decoded with the same USMAP
/// from the same bytes comes from its decode, and only the rest goes to the tool: the same call on the same folder as before.
/// The tool's decode also reads class definitions from other packages on disk, so the pipeline hands over only when
/// relayout's folder lacked none that define any. The two decodes differ only in OtherAssetsFailedToAccess, which nothing reads.
pub(crate) async fn mod_json(usmap_path: &str, mod_extract: &str, output_dir: &str, stage_dir: &str, hand_over: bool, progress: &dyn VfxProgressSink) -> Result<Vec<String>, String> {
    let list_path = Path::new(mod_extract).join("uasset_list.txt");
    let listed = std::fs::read_to_string(&list_path).map_err(|e| e.to_string())?;
    let names: Vec<&str> = listed.lines().map(str::trim).filter(|r| !r.is_empty()).collect();
    let kept = Path::new(stage_dir).join(TODAY_JSON);
    let same = if hand_over { handed(&kept, usmap_path, Path::new(mod_extract)) } else { HashSet::new() };
    let json = |r: &str| Path::new(output_dir).join(format!("{r}.json"));
    let rest: Vec<&str> = names
        .iter()
        .copied()
        .filter(|r| !(same.contains(*r) && std::fs::create_dir_all(json(r).parent().unwrap_or(Path::new(output_dir))).and_then(|_| std::fs::rename(kept.join(format!("{r}.json")), json(r))).is_ok()))
        .collect();
    let _ = std::fs::remove_dir_all(&kept);
    if !rest.is_empty() {
        std::fs::write(&list_path, rest.join("\n")).map_err(|e| e.to_string())?;
        let decoded = crate::vfx_updater::pipeline::step_convert_mod_to_json(Path::new(""), usmap_path, mod_extract, output_dir, progress).await;
        std::fs::write(&list_path, &listed).map_err(|e| e.to_string())?;
        decoded?;
    }
    // by the list, not the tool's answer: it has no file list, so its fallback lists the whole folder, handed-over files too
    Ok(names.iter().map(|r| json(r)).filter(|p| p.is_file()).map(|p| p.to_string_lossy().replace('\\', "/")).collect())
}

/// The files keep_today listed that were decoded with this USMAP from the bytes the mod still holds: anything else goes
/// to the tool as before.
fn handed(kept: &Path, usmap: &str, mod_extract: &Path) -> HashSet<String> {
    match (std::fs::read_to_string(kept.join("same.txt")), usmap_id(usmap)) {
        (Ok(s), Some(now)) if s.lines().next() == Some(now.as_str()) => s
            .lines()
            .skip(1)
            .filter_map(|l| l.split_once('\t'))
            .filter(|(r, id)| bytes_id(mod_extract, r).is_some_and(|b| b.to_string() == *id))
            .map(|(r, _)| r.to_string())
            .collect(),
        _ => HashSet::new(),
    }
}

#[tauri::command]
pub async fn xtra_vfx_mod_json(window: Window, usmap_path: String, mod_extract: String, output_dir: String, stage_dir: String, hand_over: bool) -> Result<Vec<String>, String> {
    for p in [&output_dir, &mod_extract, &stage_dir] { crate::xtra_lock::output(Path::new(p)).map_err(crate::xtra_lock::plain)? }
    mod_json(&usmap_path, &mod_extract, &output_dir, &stage_dir, hand_over, &TauriVfxProgressSink::new(&window)).await
}

/// How many of a decode's exports the tool kept as raw bytes (it could not read them).
fn raw_exports(j: &Value) -> usize {
    j.get("Exports").and_then(Value::as_array).map_or(0, |a| a.iter().filter(|e| e.get("$type").and_then(Value::as_str).unwrap_or_default().contains("RawExport")).count())
}

/// counts raw exports, keeping only their types while parsing; None when the file cannot be read, and an unexpected shape is read whole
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

/// returns the rebuilt packages that read back worse than their JSON source (no decode, or more unreadable exports): the game's own files keep a few, so a
/// rebuild is held to its source, not to zero A rebuild that reads worse would crash the game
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
        // the tool answers with counts alone (the JSON of 400 materials took 100 MB), and .uasset is appended since a name may hold a dot
        let path = |r: &str| input.join(format!("{r}.uasset")).to_string_lossy().to_string();
        let back = crate::xtra_old_layout::raw_counts(rels.iter().map(|r| path(r)).collect(), usmap_path).await.map_err(|e| format!("The rebuilt files could not be read back: {e}"))?;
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

/// the game's copies are cached per build, USMAP and parser, and only missing ones are fetched; an extract's gaps are asked again next run
/// keep false (the table merger) fetches fresh into its own folder each run, since its structs are read from the files beside them
pub(crate) async fn game_copies(game_paks: &str, usmap: &str, rels: &[String], work: &Path, keep: bool) -> Result<std::path::PathBuf, &'static str> {
    let cache = crate::xtra_vfx::vanilla_dir(game_paks, usmap).ok_or("The game's files are incomplete.")?.join("layout_json");
    let ask: Vec<String> = rels.iter().filter(|r| !keep || !cache.join(format!("{r}.json")).is_file()).cloned().collect();
    if ask.is_empty() {
        return Ok(cache);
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
    let held = crate::xtra_broken::hold_game(Path::new(game_paks)).ok_or(UNREAD_COPIES)?; // nor an older copy, from an extract that skipped a container
    crate::vfx_updater::uasset_tool::run_vfx_uat_request(Path::new(""), &req).await.map_err(|_| UNREAD_COPIES)?.success.then_some(()).ok_or(UNDECODED)?;
    drop(held);
    let have: Vec<String> = ask.iter().filter(|r| out.join(format!("{r}.uasset")).is_file()).cloned().collect();
    stage(&out, &work.join("game_in"), &have, true).map_err(|_| UNREAD_COPIES)?; // a full disk, not the files
    to_json(usmap, &work.join("game_in"), &json, &NoOpProgressSink).await.map_err(|_| UNDECODED)?;
    if !keep {
        return Ok(json);
    }
    // into the cache whole or not at all: written beside its place, then renamed (two runs may fill it at once)
    for (n, r) in have.iter().enumerate() {
        let (from, to) = (json.join(format!("{r}.json")), cache.join(format!("{r}.json")));
        if !from.is_file() {
            continue; // the tool wrote none for it: not known, asked again next run
        }
        let tmp = to.with_extension(format!("tmp{}-{n}", std::process::id()));
        std::fs::create_dir_all(to.parent().unwrap_or(&cache)).map_err(|_| UNDECODED)?;
        if std::fs::copy(&from, &tmp).and_then(|_| std::fs::rename(&tmp, &to)).is_err() {
            let _ = std::fs::remove_file(&tmp);
            return Err(UNDECODED); // no game copies this run, as when the decode fails
        }
    }
    Ok(cache)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn same_size_mapping_replacement_invalidates_a_handed_decode() {
        use crate::xtra_iostore_read::tests::rewrite;
        let dir = tempfile::tempdir().unwrap();
        let map = dir.path().join("current.usmap");
        let (now, kept) = (dir.path().join("now"), dir.path().join("kept"));
        let path = map.to_str().unwrap();
        std::fs::create_dir(&now).unwrap();
        std::fs::write(dir.path().join("MI.uasset"), b"mod").unwrap();
        rewrite(&map, b"abc", 100);
        keep_today(&now, &kept, &["MI".to_string()], &Relaid::default(), path, dir.path());
        assert!(handed(&kept, path, dir.path()).contains("MI"));
        rewrite(&map, b"xyz", 100);
        assert!(handed(&kept, path, dir.path()).is_empty());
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
        // MI_1026300_LobbyTrail_13_309: today's USMAP reads TwoSided true, 3962284's false
        let mi = |two_sided: bool| json!({ "Exports": [{ "Data": [{ "Name": "BasePropertyOverrides", "StructType": "MaterialInstanceBasePropertyOverrides",
            "Value": [{ "Name": "bOverride_TwoSided", "Value": true }, { "Name": "TwoSided", "Value": two_sided }] }] }] });
        let (new, old) = (mi(true), mi(false));
        use Age::{Newer, Older, Unknown};
        assert_eq!(old_reading_right(&new, &old, Some(&new)), Some(false));
        assert_eq!(old_reading_right(&old, &new, Some(&new)), Some(true));
        assert_eq!(old_reading_right(&old, &new, None), None);
        assert_eq!(old_reading_right(&old, &old, Some(&new)), None);
        assert_eq!([Older, Newer, Unknown].map(repair_preference), [Some(true), Some(false), None]);
    }

    #[test]
    fn a_file_two_layouts_read_whole_stays_untold_whatever_an_older_one_says() {
        // two older mappings disagree on these materials: one reads them whole with other values, the other not whole, which once passed them as today's
        let mi = |two_sided: bool| json!({ "Exports": [{ "Data": [{ "Name": "BasePropertyOverrides", "StructType": "MaterialInstanceBasePropertyOverrides",
            "Value": [{ "Name": "bOverride_TwoSided", "Value": true }, { "Name": "TwoSided", "Value": two_sided }] }] }] });
        let raw = json!({ "Imports": [{ "ObjectName": "MaterialInstanceConstant" }], "Exports": [{ "$type": "UAssetAPI.ExportTypes.RawExport, UAssetAPI", "ClassIndex": -1 }] });
        let moved: HashSet<String> = ["MaterialInstanceConstant".to_string()].into();
        let (today, other) = (mi(true), mi(false));
        use Age::Unknown;
        assert_eq!(tell(Some(&today), &other, None, &moved, Unknown, None), Told::Two, "both whole, other values, nothing tells");
        assert_eq!(tell(Some(&today), &other, None, &moved, Unknown, Some((4008108, false))), Told::Two);
        assert_eq!(tell(Some(&today), &raw, None, &moved, Unknown, None), Told::Settled, "the newest older one does not read it: today's");
        assert_eq!(tell(Some(&today), &raw, None, &moved, Unknown, Some((4008108, false))), Told::StillTwo, "an older one that does not read it says nothing of 4008108's");
        assert_eq!(tell(Some(&today), &today, None, &moved, Unknown, None), Told::Settled, "read the same in both");
        assert_eq!(tell(Some(&today), &today, None, &moved, Unknown, Some((4008108, false))), Told::StillTwo, "read as today's, not as 4008108's");
        assert_eq!(tell(None, &other, None, &moved, Unknown, None), Told::Rewritten, "only the older one reads it whole");
        assert_eq!(tell(None, &raw, None, &moved, Unknown, None), Told::Unread);
        assert_eq!(tell(Some(&today), &other, Some(&other), &moved, Unknown, Some((4008108, false))), Told::Rewritten, "the game's copy matches the older reading");
        assert_eq!(tell(Some(&today), &other, Some(&other), &moved, Unknown, Some((4008108, true))), Told::StillTwo, "not after one that read it as today's: the search stopped there before");
        assert_eq!(tell(None, &other, None, &moved, Unknown, Some((4008108, true))), Told::StillTwo);
        assert_eq!(tell(Some(&today), &other, None, &moved, Age::Newer, None), Told::Settled, "the updater's preference for a newer mod");
    }

    #[tokio::test]
    async fn current_own_material_needs_no_older_decode() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let today = root.join("today");
        std::fs::create_dir(&today).unwrap();
        std::fs::write(today.join("Own.json"), br#"{"Exports":[{"Data":[]}]}"#).unwrap();
        let usmap = root.join("5.3.2-9999999+++depot_marvel+test.usmap");
        assert_eq!(Age::Older.for_scan(), Age::Unknown);
        let r = relayout_with_moves(usmap.to_str().unwrap(), root, &["Own".into()], Age::Newer.for_scan(), 0,
            Game::Json(&root.join("no-game-copy")), Some(&today), &root.join("work"), &NoOpProgressSink, HashSet::new).await.unwrap();
        assert!(r.complete && r.files.is_empty() && r.untold.is_empty());
    }

    /// test over the catboy eyes material, cooked before the update; run with --ignored on a PC with the game and REPAKXTRA_OLD_LAYOUT_MOD set
    #[tokio::test]
    #[ignore]
    async fn the_catboy_eyes_material_moves_to_the_new_layout() {
        let paks = r"C:\Program Files (x86)\Steam\steamapps\common\MarvelRivals\MarvelGame\Marvel\Content\Paks";
        let utoc = std::env::var("REPAKXTRA_OLD_LAYOUT_MOD").expect("set REPAKXTRA_OLD_LAYOUT_MOD to an old mod's .utoc");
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
        let r = relayout(&usmap, &x, std::slice::from_ref(&rel), Age::Older, made, Game::None, None, &work.join("w"), &NoOpProgressSink).await.unwrap();
        assert_eq!(r.files, vec![rel.clone()], "rewritten: {r:?}");
        // again, as the update (written after the game update): in today's layout, nothing left to rewrite
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        let again = relayout(&usmap, &x, std::slice::from_ref(&rel), Age::Newer, now, Game::None, None, &work.join("w2"), &NoOpProgressSink).await.unwrap();
        assert!(again.files.is_empty() && again.unread.is_empty() && again.failed.is_empty(), "{again:?}");
        let _ = std::fs::remove_dir_all(&work);
    }

    #[test]
    fn bare_moved_counts_moved_struct_even_with_null_header() {
        let moved = HashSet::from(["BodyInstance".to_string()]);
        let mut null_hdr = serde_json::json!({ "StructType": "BodyInstance", "OriginalStructHeader": null });
        assert!(bare_moved(&mut null_hdr, &moved), "moved struct must not skip rewrite/readback when header is null");
        assert!(null_hdr.get("OriginalStructHeader").is_none());
        let mut no_hdr = serde_json::json!({ "StructType": "BodyInstance" });
        assert!(bare_moved(&mut no_hdr, &moved), "moved struct must not skip rewrite/readback when header key is absent");
        let mut unmoved = serde_json::json!({ "StructType": "OtherStruct", "OriginalStructHeader": null });
        assert!(!bare_moved(&mut unmoved, &moved));
    }

    #[test]
    fn old_first_settle_keeps_different_and_unread_failures() {
        let d = tempfile::tempdir().unwrap();
        let (orig, fixed) = (d.path().join("orig"), d.path().join("fixed"));
        std::fs::create_dir_all(&orig).unwrap();
        std::fs::create_dir_all(&fixed).unwrap();
        let doc = |val: i32| serde_json::json!({
            "Imports": [{ "ObjectName": "BodyInstance" }],
            "Exports": [{ "$type": "UAssetAPI.ExportTypes.NormalExport, UAssetAPI", "ClassIndex": -1, "Data": [{ "Value": val }], "Extras": "AA==" }]
        }).to_string();
        std::fs::write(orig.join("same.json"), doc(1)).unwrap();
        std::fs::write(fixed.join("same.json"), doc(1)).unwrap();
        std::fs::write(orig.join("diff.json"), doc(2)).unwrap();
        std::fs::write(fixed.join("diff.json"), doc(1)).unwrap();
        std::fs::write(fixed.join("unread.json"), doc(1)).unwrap();
        let moved = HashSet::from(["BodyInstance".to_string()]);
        let mut failed = vec!["same".to_string(), "diff".to_string(), "unread".to_string()];
        settle_unchanged_failures(&mut failed, &orig, &fixed, &moved);
        assert_eq!(failed, vec!["diff".to_string(), "unread".to_string()]);
    }

    #[test]
    fn copy_pair_atomically_does_not_overwrite_when_uexp_is_missing() {
        let d = tempfile::tempdir().unwrap();
        let (from, to) = (d.path().join("from"), d.path().join("to"));
        std::fs::create_dir_all(&from).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(to.join("MI_A.uasset"), b"old_uasset").unwrap();
        std::fs::write(to.join("MI_A.uexp"), b"old_uexp").unwrap();
        std::fs::write(from.join("MI_A.uasset"), b"new_uasset").unwrap();
        assert!(!copy_pair_atomically(&from, &to, "MI_A"));
        assert_eq!(std::fs::read(to.join("MI_A.uasset")).unwrap(), b"old_uasset");
        assert_eq!(std::fs::read(to.join("MI_A.uexp")).unwrap(), b"old_uexp");
        // Second rename failure (directory at .uexp target) must roll back the already-renamed .uasset.
        std::fs::write(from.join("MI_A.uexp"), b"new_uexp").unwrap();
        std::fs::remove_file(to.join("MI_A.uexp")).unwrap();
        std::fs::create_dir(to.join("MI_A.uexp")).unwrap();
        assert!(!copy_pair_atomically(&from, &to, "MI_A"));
        assert_eq!(std::fs::read(to.join("MI_A.uasset")).unwrap(), b"old_uasset", "rolled back .uasset after .uexp rename failed");
        assert!(!to.join("MI_A.uasset.relayout_bak").exists() && !to.join("MI_A.uasset.relayout_tmp").exists());
        std::fs::remove_dir(to.join("MI_A.uexp")).unwrap();
        std::fs::write(to.join("MI_A.uexp"), b"old_uexp").unwrap();
        assert!(copy_pair_atomically(&from, &to, "MI_A"));
        assert_eq!(std::fs::read(to.join("MI_A.uasset")).unwrap(), b"new_uasset");
        assert_eq!(std::fs::read(to.join("MI_A.uexp")).unwrap(), b"new_uexp");
        assert!(!to.join("MI_A.uasset.relayout_bak").exists() && !to.join("MI_A.uexp.relayout_bak").exists());
    }

    #[tokio::test]
    async fn step_2_takes_only_what_relayout_left_as_it_was() {
        let d = tempfile::tempdir().unwrap();
        let (now, stage, x, out) = (d.path().join("now_json"), d.path().join("stage"), d.path().join("x"), d.path().join("out"));
        for f in ["A/a", "A/b", "A/c"] {
            std::fs::create_dir_all(now.join(f).parent().unwrap()).unwrap();
            std::fs::write(now.join(format!("{f}.json")), f).unwrap();
        }
        std::fs::create_dir_all(&stage).unwrap();
        let files: Vec<String> = ["A/a", "A/b", "A/c", "A/d", "A/e"].map(String::from).to_vec();
        for f in &files {
            std::fs::create_dir_all(x.join(f).parent().unwrap()).unwrap();
            std::fs::write(x.join(format!("{f}.uasset")), f).unwrap();
        }
        let usmap = d.path().join("today.usmap");
        std::fs::write(&usmap, "usmap").unwrap();
        let usmap = usmap.to_string_lossy().to_string();
        // rewritten, failed, and unread (its decode is partial) are never handed over
        let relaid = Relaid { files: vec!["A/b".into()], failed: vec!["A/c".into()], unread: vec!["A/e".into()], ..Default::default() };
        let kept = stage.join(TODAY_JSON);
        keep_today(&now, &kept, &files, &relaid, &usmap, &x);
        let set = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<HashSet<String>>();
        assert_eq!(handed(&kept, &usmap, &x), set(&["A/a", "A/d"]));
        // another USMAP, even one of the same size: nothing
        let other = d.path().join("other.usmap");
        std::fs::write(&other, "usmap").unwrap();
        assert!(handed(&kept, &other.to_string_lossy(), &x).is_empty());
        // a file whose bytes changed after the decode goes to the tool, the rest is still handed over
        std::fs::write(x.join("A/d.uexp"), "edited").unwrap();
        assert_eq!(handed(&kept, &usmap, &x), set(&["A/a"]));
        // the tool is never reached: every listed file is handed over
        std::fs::write(x.join("uasset_list.txt"), "A/a\n").unwrap();
        let got = mod_json(&usmap, &x.to_string_lossy(), &out.to_string_lossy(), &stage.to_string_lossy(), true, &NoOpProgressSink).await.unwrap();
        assert_eq!(got, vec![out.join("A/a.json").to_string_lossy().replace('\\', "/")]);
        assert_eq!(std::fs::read_to_string(out.join("A/a.json")).unwrap(), "A/a");
        assert_eq!(std::fs::read_to_string(x.join("uasset_list.txt")).unwrap(), "A/a\n");
        assert!(!stage.join(TODAY_JSON).exists());
    }
}
