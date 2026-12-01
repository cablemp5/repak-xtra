//! repakxtra: whether a mod's packages are stored in an older game build's layout, read from the packages themselves. A game
//! update that inserts a property into a class moves everything after it: today's mappings cannot read an export stored
//! before it, the mappings of its own build can. So an export of the asked classes that is raw today and whole with an
//! older build's mappings is old, for certain, whatever its date says and whatever the modder edited in it. Measured on
//! emotes and effects from before 4042190 and 3962284 (2026-12-01): 18 of 18 animations and 82 of 82 effects are raw today and
//! whole with their own build's mappings, every current one reads whole today (also the edited ones), and an emote cooked in Unreal's editor, with
//! property names in the file, reads whole with every mappings. What cannot be told is an error, never "current".

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde_json::Value;

use crate::vfx_updater::progress::NoOpProgressSink;
use crate::vfx_updater::uasset_tool::{run_vfx_uat_request, VfxUatRequest};
use crate::xtra_niagara::{read_json, stage_links, to_json, usmap_build};

/// The classes asked about, by how their names start.
pub(crate) type Classes = &'static [&'static str];

/// How far back the search for mappings that read a raw export goes. Each one asked has to store the classes another way than
/// today's and than the ones before it, so few are.
const BACK: usize = 60;

/// How many exports of each file (a .uasset's path) the tool cannot read with `usmap`. One that does not load has no entry.
pub(crate) async fn raw_counts(files: Vec<String>, usmap: &str) -> Result<HashMap<String, usize>, String> {
    if files.is_empty() {
        return Ok(HashMap::new());
    }
    let req = VfxUatRequest { action: "batch_raw_export_counts", file_paths: Some(files), usmap_path: Some(usmap), ..Default::default() };
    let answer = run_vfx_uat_request(Path::new(""), &req).await?;
    if !answer.success {
        return Err(answer.message);
    }
    Ok(answer.message.lines().filter_map(|l| l.split_once('\t')).filter_map(|(n, p)| Some((p.to_string(), n.parse().ok()?))).collect())
}

/// `rels` (packages under `dir`), each alone in a folder of its own under `to` ("<number>/<rel>"): it is read seeing only itself.
fn alone(dir: &Path, rels: &[String], to: &Path) -> Result<Vec<String>, String> {
    let _ = std::fs::remove_dir_all(to);
    rels.iter().enumerate().map(|(i, r)| stage_links(dir, &to.join(i.to_string()), std::slice::from_ref(r)).map(|()| format!("{i}/{r}"))).collect()
}

/// Each of `rels` with how many exports `usmap` cannot read, None for one that does not load.
pub(crate) async fn raw_alone(dir: &Path, rels: &[String], usmap: &str, work: &Path) -> Result<Vec<Option<usize>>, String> {
    let to = work.join("alone");
    let files: Vec<String> = alone(dir, rels, &to)?.iter().map(|r| to.join(format!("{r}.uasset")).to_string_lossy().to_string()).collect();
    let counts = raw_counts(files.clone(), usmap).await;
    let _ = std::fs::remove_dir_all(&to);
    let counts = counts?;
    Ok(files.iter().map(|f| counts.get(f).copied()).collect())
}

/// Each of `rels` decoded with `usmap`, None for one it cannot decode: one file that fails never takes the others with it.
async fn decode_alone(dir: &Path, rels: &[String], usmap: &str, work: &Path) -> Result<Vec<Option<Value>>, String> {
    let (to, json) = (work.join("alone"), work.join("alone_json"));
    let staged = alone(dir, rels, &to)?;
    let list = |names: &[String]| std::fs::write(to.join("uasset_list.txt"), names.join("\n")).map_err(|e| e.to_string());
    let read = |r: &String| read_json(&json.join(format!("{r}.json"))).ok();
    list(&staged)?;
    let out = if to_json(usmap, &to, &json, &NoOpProgressSink).await.is_ok() {
        staged.iter().map(read).collect()
    } else {
        let mut out = Vec::new();
        for r in &staged {
            list(std::slice::from_ref(r))?;
            out.push(to_json(usmap, &to, &json, &NoOpProgressSink).await.ok().and_then(|()| read(r)));
        }
        out
    };
    let _ = std::fs::remove_dir_all(&to);
    let _ = std::fs::remove_dir_all(&json);
    Ok(out)
}

/// The exports of `classes` in a decode, by number: (all of them, the ones the tool kept as raw bytes). Pure.
fn exports_of(j: &Value, classes: Classes) -> (usize, HashSet<usize>) {
    let exports = j.get("Exports").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    let class = |e: &Value| {
        let i = e.get("ClassIndex")?.as_i64().filter(|i| *i < 0)?;
        Some(j.get("Imports")?.get((-i - 1) as usize)?.get("ObjectName")?.as_str()?.to_string())
    };
    let of: Vec<usize> = exports.iter().enumerate().filter(|(_, e)| class(e).is_some_and(|c| classes.iter().any(|s| c.starts_with(s)))).map(|(i, _)| i).collect();
    let raw = of.iter().copied().filter(|i| exports[*i].get("$type").and_then(Value::as_str).unwrap_or_default().contains("RawExport")).collect();
    (of.len(), raw)
}

/// What an older mappings' decode says of a file whose exports `raw` today's cannot read: one of them is whole in it. Pure.
fn reads_better(raw: &HashSet<usize>, then: &Value, classes: Classes) -> bool {
    let (_, raw_then) = exports_of(then, classes);
    let n = then.get("Exports").and_then(Value::as_array).map_or(0, Vec::len);
    raw.iter().any(|i| *i < n && !raw_then.contains(i))
}

/// Whether the mappings at `old` store any of `classes` (or a struct inside one) another way than those at `new`, kept while
/// the app runs: a comparison takes a moment, and every mod asks for the same few. Files that cannot be compared count as
/// different, so they are asked.
fn differ(old: &str, new: &str, classes: Classes) -> bool {
    type Asked = (String, u64, String, u64, Classes);
    static KNOWN: std::sync::Mutex<Vec<(Asked, bool)>> = std::sync::Mutex::new(Vec::new());
    let len = |p: &str| std::fs::metadata(p).map_or(0, |m| m.len());
    let asked: Asked = (old.to_string(), len(old), new.to_string(), len(new), classes);
    if let Some((_, known)) = KNOWN.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(a, _)| *a == asked) {
        return *known;
    }
    let Ok(any) = crate::xtra_usmap_diff::any_moved(Path::new(old), Path::new(new), classes) else { return true };
    KNOWN.lock().unwrap_or_else(|e| e.into_inner()).push((asked, any));
    any
}

/// Of `rels` (packages of a mod, extracted under `dir`), those stored in an older game build's layout. `one`: the caller only
/// asks whether there is any, so not all of them. An error when a file could not be read, or is raw today and nothing
/// says whether it is old (no older mappings read it, some could not be had, or today's do not read the game's own copy).
pub(crate) async fn in_older_layout(game_paks: &str, usmap: &str, dir: &Path, rels: &[String], work: &Path, classes: Classes, one: bool) -> Result<Vec<String>, String> {
    let counts = raw_alone(dir, rels, usmap, work).await?;
    if let Some((r, _)) = rels.iter().zip(&counts).find(|(_, n)| n.is_none()) {
        return Err(format!("{r} could not be read"));
    }
    let mut left: Vec<String> = rels.iter().zip(counts).filter(|(_, n)| *n != Some(0)).map(|(r, _)| r.clone()).collect();
    let (mut found, mut untold) = (Vec::new(), None);
    while !left.is_empty() && (!one || found.is_empty()) {
        let few: Vec<String> = left.drain(..if one { left.len().min(4) } else { left.len() }).collect();
        match older_among(game_paks, usmap, dir, &few, work, classes).await {
            Ok((old, open)) => {
                found.extend(old);
                untold = untold.or_else(|| open.into_iter().next().map(|r| format!("{r} reads with no mappings")));
            }
            Err(e) => untold = untold.or(Some(e)),
        }
    }
    // one that is old is, whatever the others turn out to be
    match untold {
        Some(e) if found.is_empty() => Err(e),
        _ => Ok(found),
    }
}

/// Of `rels` (raw exports among theirs with today's mappings): (the ones in an older layout, the ones nothing settled).
async fn older_among(game_paks: &str, usmap: &str, dir: &Path, rels: &[String], work: &Path, classes: Classes) -> Result<(Vec<String>, Vec<String>), String> {
    let mut open: Vec<(String, HashSet<usize>)> = Vec::new();
    for (r, j) in rels.iter().zip(decode_alone(dir, rels, usmap, work).await?) {
        let j = j.ok_or_else(|| format!("{r} could not be decoded"))?;
        let (all, raw) = exports_of(&j, classes);
        if all == 0 {
            // a command line that lost the game's class names writes none of them: the next extract starts a fresh one
            crate::xtra_uat_cli::reset();
            return Err(format!("{r} came without its class's name"));
        }
        // only other classes' exports are raw (a notify the tool has no schema for): the asked ones read as they are
        if !raw.is_empty() {
            open.push((r.clone(), raw));
        }
    }
    let build = usmap_build(usmap).ok_or("the mappings' build is not in their name")?;
    let (mut old, mut asked): (Vec<(String, HashSet<usize>)>, Vec<String>) = (Vec::new(), Vec::new());
    for older in crate::xtra_niagara::older_usmaps_back(build, None, BACK).await {
        if open.is_empty() {
            break;
        }
        // not to be had now: what it alone would read stays open
        let Some(u) = older.fetch().await else { continue };
        // the classes stored as in mappings already asked: it reads every file the same
        if !differ(&u, usmap, classes) || asked.iter().any(|a| !differ(&u, a, classes)) {
            continue;
        }
        let names: Vec<String> = open.iter().map(|(r, _)| r.clone()).collect();
        let then = decode_alone(dir, &names, &u, work).await?;
        if then.iter().all(Option::is_some) {
            asked.push(u);
        }
        let (better, rest): (Vec<_>, Vec<_>) = open.into_iter().zip(then).partition(|((_, raw), j)| j.as_ref().is_some_and(|j| reads_better(raw, j, classes)));
        old.extend(better.into_iter().map(|(o, _)| o));
        open = rest.into_iter().map(|(o, _)| o).collect();
    }
    let mut untold: Vec<String> = open.into_iter().map(|(r, _)| r).collect();
    if old.is_empty() {
        return Ok((Vec::new(), untold));
    }
    // the same once more, and today's mappings have to read the game's own copy: with ones they do not read, nothing is told
    let names: Vec<String> = old.iter().map(|(r, _)| r.clone()).collect();
    let again = decode_alone(dir, &names, usmap, work).await?;
    let own = game_own(game_paks, usmap, &names, work, classes).await?;
    let mut found = Vec::new();
    for (((r, raw), again), own) in old.into_iter().zip(again).zip(own) {
        let same = again.is_some_and(|j| exports_of(&j, classes).1 == raw);
        if same && own { found.push(r) } else { untold.push(r) }
    }
    Ok((found, untold))
}

/// Whether today's mappings are proven on each of `rels` by the game's own copy: they read it whole, or the game has none (by its
/// whole list) and the mappings are not newer than the game.
async fn game_own(game_paks: &str, usmap: &str, rels: &[String], work: &Path, classes: Classes) -> Result<Vec<bool>, String> {
    let paks = Path::new(game_paks);
    let list = crate::xtra_broken::game_assets_if(paks, || false).filter(|_| crate::xtra_broken::asset_list_complete(paks)).ok_or("the game's file list is not complete")?;
    let not_newer = crate::xtra_vfx::game_cl(paks).is_none_or(|g| usmap_build(usmap).is_some_and(|u| u <= g));
    let there: Vec<String> = rels.iter().filter(|r| list.contains_key(&crate::xtra_broken::match_key(&format!("{r}.uasset")))).cloned().collect();
    let gx = work.join("game_own");
    let _ = std::fs::remove_dir_all(&gx);
    let mut reads: HashMap<String, bool> = HashMap::new();
    if !there.is_empty() {
        let req = VfxUatRequest {
            action: "extract_iostore_legacy",
            game_paks: Some(game_paks.to_string()),
            output_path: Some(gx.to_string_lossy().to_string()),
            filter_patterns: Some(there.iter().map(|r| crate::xtra_niagara::filter_of(r)).collect()),
            with_deps: Some(false),
            ..Default::default()
        };
        let r = run_vfx_uat_request(Path::new(""), &req).await?;
        if !r.success {
            return Err(format!("the game's copies could not be read: {}", r.message));
        }
        // listed and not extracted: not read, which proves nothing
        let have: Vec<String> = there.iter().filter(|r| gx.join(format!("{r}.uasset")).is_file()).cloned().collect();
        for (r, j) in have.iter().zip(decode_alone(&gx, &have, usmap, work).await?) {
            reads.insert(r.clone(), j.is_some_and(|j| { let (all, raw) = exports_of(&j, classes); all > 0 && raw.is_empty() }));
        }
    }
    let _ = std::fs::remove_dir_all(&gx);
    Ok(rels.iter().map(|r| if there.contains(r) { reads.get(r).copied().unwrap_or(false) } else { not_newer }).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ANIM: Classes = &["AnimSequence", "AnimMontage"];

    /// A montage (export 1) and two notifies (2 and 3), raw where said.
    fn doc(raw: [bool; 3]) -> Value {
        let t = |r: bool| if r { "UAssetAPI.ExportTypes.RawExport, UAssetAPI" } else { "UAssetAPI.ExportTypes.NormalExport, UAssetAPI" };
        json!({ "Imports": [{ "ObjectName": "AnimMontage" }, { "ObjectName": "AnimNotifyState_X" }],
            "Exports": [{ "$type": t(raw[0]), "ClassIndex": -1 }, { "$type": t(raw[1]), "ClassIndex": -2 }, { "$type": t(raw[2]), "ClassIndex": -2 }] })
    }

    #[test]
    fn an_older_layout_is_an_asked_export_only_older_mappings_read() {
        let raw = |d: &Value| exports_of(d, ANIM).1;
        let old = doc([true, true, false]);
        assert!(reads_better(&raw(&old), &doc([false, true, false]), ANIM), "the montage itself reads with its own build's mappings");
        assert!(!reads_better(&raw(&old), &doc([true, false, false]), ANIM), "only a notify reads better: says nothing of the montage");
        assert!(raw(&doc([false, true, true])).is_empty(), "a current montage with notifies no mappings read: nothing to ask");
        assert!(!reads_better(&raw(&old), &json!({ "Exports": [] }), ANIM), "another file's decode");
    }

    #[test]
    fn a_file_without_the_asked_class_is_told_apart_from_a_whole_one() {
        assert_eq!(exports_of(&doc([false, false, false]), ANIM), (1, HashSet::new()));
        let lost = json!({ "Imports": [{ "ObjectName": "__ScriptImport_1234__" }], "Exports": [{ "$type": "UAssetAPI.ExportTypes.RawExport, UAssetAPI", "ClassIndex": -1 }] });
        assert_eq!(exports_of(&lost, ANIM).0, 0, "a command line that lost the class names: not known");
        assert_eq!(exports_of(&json!({}), ANIM).0, 0);
    }

    #[tokio::test]
    async fn nothing_to_read_asks_no_tool() {
        assert_eq!(raw_counts(Vec::new(), "x.usmap").await, Ok(HashMap::new()), "the tool refuses an empty list: a mod of only its own animations was never told");
    }
}
