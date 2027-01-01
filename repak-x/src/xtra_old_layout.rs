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
use crate::xtra_usmap_diff::{any_moved, Mapping};

/// What is asked about: the classes, by how their names start, and packages of the game's that hold one, for a mod's own
/// package the game has no copy of. One of those that is there has to read whole with today's mappings.
pub(crate) struct Kind {
    classes: Classes,
    niagara_batch: bool,
    controls: &'static [&'static str],
}
type Classes = &'static [&'static str];

/// The classes stored with AnimSequenceBase's properties.
pub(crate) const ANIMATIONS: Kind = Kind {
    niagara_batch: false,
    classes: &["AnimSequence", "AnimMontage", "AnimComposite", "AnimStreamable"],
    controls: &[
        "Marvel/Content/Marvel/Characters/1021/1021001/Animations/Emotes/Emote_99990012970",
        "Marvel/Content/Marvel/Characters/1026/1026001/Animations/Emotes/Emote_99990012970_MT",
        "Marvel/Content/Marvel/Characters/1024/1024001/Animations/Emotes/Emote_99990012970_MT",
        "Marvel/Content/Marvel/Characters/1016/1016001/Animations/Emotes/Emote_10160022130_MT",
    ],
};

/// What a Niagara system is made of.
pub(crate) const EFFECTS: Kind = Kind {
    niagara_batch: true,
    classes: &["Niagara"],
    controls: &[
        "Marvel/Content/Marvel/VFX/Particles/Characters/1011/1011001/101121/NS_101121_Explosions_01",
        "Marvel/Content/Marvel/VFX/Particles/Characters/1021/1021001/102111/NS_102111_Energy_03",
        "Marvel/Content/Marvel/VFX/Particles/Characters/1031/1031001/103197/NS_103197_Release_03",
    ],
};

impl Kind {
    pub(crate) fn parts(&self) -> (Classes, &'static [&'static str]) { (self.classes, self.controls) } // stamp:skip
    pub(crate) fn is(&self, class: &str) -> bool {
        self.classes.contains(&class)
    }
}

/// How far back the search for mappings that read a raw export goes. Each one asked has to store the classes another way than
/// today's and than the ones before it, so few are.
const BACK: usize = 60;

/// How many exports of each file (a .uasset's path) the tool cannot read with `usmap`. One that does not load has no entry.
pub(crate) async fn raw_counts(files: Vec<String>, usmap: &str) -> Result<HashMap<String, usize>, String> {
    count_exports("batch_raw_export_counts", files, usmap).await
}

async fn count_exports(action: &str, files: Vec<String>, usmap: &str) -> Result<HashMap<String, usize>, String> {
    if files.is_empty() {
        return Ok(HashMap::new());
    }
    let req = VfxUatRequest { action, file_paths: Some(files), usmap_path: Some(usmap), ..Default::default() };
    let answer = run_vfx_uat_request(Path::new(""), &req).await?;
    if !answer.success {
        return Err(answer.message);
    }
    Ok(parse_counts(&answer.message))
}

fn parse_counts(message: &str) -> HashMap<String, usize> {
    message.lines().filter_map(|l| l.split_once('\t')).filter_map(|(n, p)| Some((p.to_string(), n.parse().ok()?))).collect()
}

// The Niagara reader never opens dependencies, so each package is isolated without staging links.
async fn niagara_counts(dir: &Path, rels: &[String], usmap: &str) -> Result<Vec<Option<usize>>, String> {
    let files: Vec<_> = rels.iter().map(|r| dir.join(format!("{r}.uasset")).to_string_lossy().into_owned()).collect();
    let counts = count_exports("batch_niagara_export_counts", files.clone(), usmap).await?;
    Ok(files.iter().map(|f| counts.get(f).copied()).collect())
}

/// `rels` (packages under `dir`), each alone in a folder of its own under `to` ("<number>/<rel>"): it is read seeing only itself.
fn alone(dir: &Path, rels: &[String], to: &Path) -> Result<Vec<String>, String> {
    let _ = std::fs::remove_dir_all(to);
    rels.iter().enumerate().map(|(i, r)| stage_links(dir, &to.join(i.to_string()), std::slice::from_ref(r)).map(|()| format!("{i}/{r}"))).collect()
}

// Only an isolated decode depends on exactly these bytes and mappings.
fn isolated_key(dir: &Path, rels: &[String], usmap: &str, niagara: bool) -> Option<[u8; 32]> {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update([niagara as u8]);
    hash.update(crate::xtra_usmap_diff::content_id(Path::new(usmap))?);
    for r in rels {
        hash.update(r.len().to_le_bytes());
        hash.update(r.as_bytes());
        for ext in ["uasset", "uexp", "ubulk"] {
            match std::fs::File::open(dir.join(format!("{r}.{ext}"))) {
                Ok(mut f) => {
                    let size = f.metadata().ok()?.len();
                    hash.update(size.to_le_bytes());
                    if std::io::copy(&mut f, &mut hash).ok()? != size {
                        return None;
                    }
                }
                Err(e) if ext != "uasset" && e.kind() == std::io::ErrorKind::NotFound => hash.update(u64::MAX.to_le_bytes()),
                Err(_) => return None,
            }
        }
    }
    Some(hash.finalize().into())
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
fn exports_of(j: &Value, classes: Classes) -> (HashSet<usize>, HashSet<usize>) {
    let exports = j.get("Exports").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    let class = |e: &Value| {
        let i = e.get("ClassIndex")?.as_i64().filter(|i| *i < 0)?;
        Some(j.get("Imports")?.get((-i - 1) as usize)?.get("ObjectName")?.as_str()?.to_string())
    };
    let of: HashSet<usize> = exports.iter().enumerate().filter(|(_, e)| class(e).is_some_and(|c| classes.iter().any(|s| c.starts_with(s)))).map(|(i, _)| i).collect();
    let raw = of.iter().copied().filter(|i| exports[*i].get("$type").and_then(Value::as_str).unwrap_or_default().contains("RawExport")).collect();
    (of, raw)
}

/// The class names of the exports `of`. Pure.
fn classes_of(j: &Value, of: &HashSet<usize>) -> HashSet<String> {
    let class = |i: &usize| {
        let at = j.get("Exports")?.get(*i)?.get("ClassIndex")?.as_i64().filter(|c| *c < 0)?;
        Some(j.get("Imports")?.get((-at - 1) as usize)?.get("ObjectName")?.as_str()?.to_string())
    };
    of.iter().filter_map(class).collect()
}

/// What an older mappings' decode says of a file whose exports `raw` today's cannot read: every one of them is whole in it, and of
/// the asked class by name (one whose class the decode does not name is not read). Pure.
fn reads_better(raw: &HashSet<usize>, then: &Value, classes: Classes) -> bool {
    let (of, raw_then) = exports_of(then, classes);
    !raw.is_empty() && raw.iter().all(|i| of.contains(i) && !raw_then.contains(i))
}

/// Whether the mappings at `old` store any of `classes` (or a struct inside one) another way than those at `new`, kept while
/// the app runs: a comparison takes a moment, and every mod asks for the same few. Files that cannot be compared count as
/// different, so they are asked.
fn differ(old: &Mapping, new: &Mapping, classes: Classes) -> bool {
    any_moved(old, new, classes).unwrap_or(true)
}

/// Of `rels` (packages of a mod, extracted under `dir`), those stored in an older game build's layout. `one`: the caller only
/// asks whether there is any, so not all of them. Also what was not settled, if anything (then the list is not all). An error
/// when a file could not be read, or none is found old and one is raw today with nothing to say whether it is (no older
/// mappings read it, some could not be had, or today's do not read the game's own).
pub(crate) async fn in_older_layout(game_paks: &str, usmap: &str, dir: &Path, rels: &[String], work: &Path, kind: &'static Kind, one: bool) -> Result<(Vec<String>, Option<String>), String> {
    // Only complete reads qualify. Final verification and failure retries always call the tool.
    static WHOLE: std::sync::Mutex<Vec<[u8; 32]>> = std::sync::Mutex::new(Vec::new());
    let niagara = kind.niagara_batch;
    let key = isolated_key(dir, rels, usmap, niagara);
    if key.is_some_and(|k| WHOLE.lock().unwrap().contains(&k)) {
        return Ok((Vec::new(), None));
    }
    let counts = if niagara { niagara_counts(dir, rels, usmap).await? } else { raw_alone(dir, rels, usmap, work).await? };
    if counts.iter().all(|n| *n == Some(0)) {
        if let Some(k) = key.filter(|_| isolated_key(dir, rels, usmap, niagara) == key) {
            let mut whole = WHOLE.lock().unwrap();
            if whole.len() >= 128 {
                whole.remove(0);
            }
            whole.push(k);
        }
        return Ok((Vec::new(), None));
    }
    if let Some((r, _)) = rels.iter().zip(&counts).find(|(_, n)| n.is_none()) {
        return Err(format!("{r} could not be read"));
    }
    let mut left: Vec<String> = rels.iter().zip(counts).filter(|(_, n)| *n != Some(0)).map(|(r, _)| r.clone()).collect();
    let (mut found, mut untold) = (Vec::new(), None);
    while !left.is_empty() && (!one || found.is_empty()) {
        let few: Vec<String> = left.drain(..if one { left.len().min(4) } else { left.len() }).collect();
        match older_among(game_paks, usmap, dir, &few, work, kind).await {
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
        untold => Ok((found, untold)),
    }
}

/// Of `rels` (raw exports among theirs with today's mappings): (the ones in an older layout, the ones nothing settled).
async fn older_among(game_paks: &str, usmap: &str, dir: &Path, rels: &[String], work: &Path, kind: &'static Kind) -> Result<(Vec<String>, Vec<String>), String> {
    let classes = kind.classes;
    let mut open: Vec<(String, HashSet<usize>)> = Vec::new();
    let mut of_class: HashMap<String, HashSet<String>> = HashMap::new(); // what is raw in each, by class
    for (r, j) in rels.iter().zip(decode_alone(dir, rels, usmap, work).await?) {
        let j = j.ok_or_else(|| format!("{r} could not be decoded"))?;
        let (all, raw) = exports_of(&j, classes);
        if all.is_empty() {
            // a command line that lost the game's class names writes none of them: the next extract starts a fresh one
            crate::xtra_uat_cli::reset();
            return Err(format!("{r} came without its class's name"));
        }
        // only other classes' exports are raw (a notify the tool has no schema for): the asked ones read as they are
        if !raw.is_empty() {
            of_class.insert(r.clone(), classes_of(&j, &raw));
            open.push((r.clone(), raw));
        }
    }
    let build = usmap_build(usmap).ok_or("the mappings' build is not in their name")?;
    let current = Mapping::load(Path::new(usmap)).ok();
    let (mut old, mut asked): (Vec<(String, HashSet<usize>)>, Vec<Mapping>) = (Vec::new(), Vec::new());
    for older in crate::xtra_niagara::older_usmaps_back(build, None, BACK).await {
        if open.is_empty() {
            break;
        }
        // not to be had now: what is open stays open, never read by an older one in its place (the next try asks it again)
        let Some(u) = older.fetch().await else { break };
        // the classes stored as in mappings already asked: it reads every file the same
        let previous = Mapping::load(Path::new(&u)).ok();
        if previous.as_ref().is_some_and(|m| current.iter().chain(&asked).any(|a| !differ(m, a, classes))) {
            continue;
        }
        let names: Vec<String> = open.iter().map(|(r, _)| r.clone()).collect();
        let then = decode_alone(dir, &names, &u, work).await?;
        if then.iter().all(Option::is_some) {
            asked.extend(previous);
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
    let own = game_own(game_paks, usmap, &names, &of_class, work, kind).await?;
    let mut found = Vec::new();
    for (((r, raw), again), own) in old.into_iter().zip(again).zip(own) {
        let same = again.is_some_and(|j| exports_of(&j, classes).1 == raw);
        if same && own { found.push(r) } else { untold.push(r) }
    }
    Ok((found, untold))
}

/// Whether today's mappings are proven on each of `rels` (`raw`: the classes of what is raw in them) by the game's own copy, which
/// they read whole. For a package the game does not have (by its whole list) by the game's own of the same kind
/// (Kind::controls) that hold those classes, and by not being newer than the game: mappings that are not this game's, or
/// lack a struct, read those raw too.
async fn game_own(game_paks: &str, usmap: &str, rels: &[String], raw: &HashMap<String, HashSet<String>>, work: &Path, kind: &'static Kind) -> Result<Vec<bool>, String> {
    let paks = Path::new(game_paks);
    // with a gap in the list (a container that cannot be read) every copy is asked for, and one that does not come proves nothing
    let list = crate::xtra_broken::game_assets_if(paks, || false).filter(crate::xtra_broken::whole_list);
    let there = |r: &String| list.as_ref().is_none_or(|l| l.contains_key(&crate::xtra_broken::match_key(&format!("{r}.uasset"))));
    let controls: Vec<String> = if rels.iter().all(there) { Vec::new() } else { kind.controls.iter().map(|c| c.to_string()).filter(|c| there(c)).collect() };
    let ask: Vec<String> = rels.iter().filter(|r| there(r)).cloned().chain(controls.iter().cloned()).collect();
    let gx = work.join("game_own");
    let _ = std::fs::remove_dir_all(&gx);
    let not_newer = crate::xtra_vfx::game_cl(paks).zip(usmap_build(usmap)).is_some_and(|(g, u)| u <= g);
    let mut reads: HashMap<String, bool> = HashMap::new();
    let mut seen: HashSet<String> = HashSet::new(); // the classes the controls hold
    if !ask.is_empty() {
        let req = VfxUatRequest {
            action: "extract_iostore_legacy",
            game_paks: Some(game_paks.to_string()),
            output_path: Some(gx.to_string_lossy().to_string()),
            filter_patterns: Some(ask.iter().map(|r| crate::xtra_niagara::filter_of(r)).collect()),
            with_deps: Some(false),
            ..Default::default()
        };
        // held meanwhile: a container the tool skipped would leave an older copy to compare with
        let held = crate::xtra_broken::hold_game(paks).ok_or("one of the game's files could not be read")?;
        let r = run_vfx_uat_request(Path::new(""), &req).await?;
        drop(held);
        if !r.success {
            return Err(format!("the game's copies could not be read: {}", r.message));
        }
        // listed and not extracted: not read, which proves nothing
        let have: Vec<String> = ask.iter().filter(|r| gx.join(format!("{r}.uasset")).is_file()).cloned().collect();
        for (r, j) in have.iter().zip(decode_alone(&gx, &have, usmap, work).await?) {
            let (all, raw) = j.as_ref().map(|j| exports_of(j, kind.classes)).unwrap_or_default();
            if let Some(j) = j.filter(|_| controls.contains(r)) {
                seen.extend(classes_of(&j, &all));
            }
            reads.insert(r.clone(), !all.is_empty() && raw.is_empty());
        }
    }
    let _ = std::fs::remove_dir_all(&gx);
    let known = |r: &String| reads.get(r).copied();
    let proven = controls.iter().filter_map(known).fold(None, |all: Option<bool>, whole| Some(all.unwrap_or(true) && whole)) == Some(true);
    let held = |r: &String| raw.get(r).is_some_and(|c| !c.is_empty() && c.is_subset(&seen));
    Ok(rels.iter().map(|r| if there(r) { known(r) == Some(true) } else { proven && not_newer && held(r) }).collect())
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
    fn same_size_mapping_replacement_changes_the_older_decode_choice() {
        use crate::xtra_iostore_read::tests::rewrite;
        use crate::xtra_usmap_diff::tests::mapping;
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a.usmap"), dir.path().join("b.usmap"));
        let changed = || differ(&Mapping::load(&a).unwrap(), &Mapping::load(&b).unwrap(), ANIM);
        rewrite(&a, &mapping(0), 100);
        rewrite(&b, &mapping(0), 100);
        assert!(!changed());
        rewrite(&b, &mapping(1), 100);
        assert!(changed());
    }

    #[test]
    fn an_older_layout_is_an_asked_export_only_older_mappings_read() {
        let raw = |d: &Value| exports_of(d, ANIM).1;
        let old = doc([true, true, false]);
        assert!(reads_better(&raw(&old), &doc([false, true, false]), ANIM), "the montage itself reads with its own build's mappings");
        assert!(!reads_better(&raw(&old), &doc([true, false, false]), ANIM), "only a notify reads better: says nothing of the montage");
        assert!(raw(&doc([false, true, true])).is_empty(), "a current montage with notifies no mappings read: nothing to ask");
        assert!(!reads_better(&raw(&old), &json!({ "Exports": [] }), ANIM), "another file's decode");
        let mut unnamed = doc([true, true, false]);
        unnamed["Imports"][0]["ObjectName"] = json!("__ScriptImport_1__");
        assert!(!reads_better(&raw(&old), &unnamed, ANIM), "an older decode that does not name the export's class read nothing");
        let two = |a: bool, b: bool| { let mut d = doc([a, b, false]); d["Imports"][1]["ObjectName"] = json!("AnimSequence"); d };
        assert!(!reads_better(&raw(&two(true, true)), &two(false, true), ANIM), "one of two is not the file's layout");
        assert!(reads_better(&raw(&two(true, true)), &two(false, false), ANIM));
    }

    #[test]
    fn the_classes_of_what_is_raw_are_told_by_name() {
        let d = doc([true, true, false]);
        assert_eq!(classes_of(&d, &HashSet::from([0, 1])), HashSet::from(["AnimMontage".to_string(), "AnimNotifyState_X".to_string()]));
        assert!(classes_of(&json!({}), &HashSet::from([0])).is_empty());
    }

    #[test]
    fn a_file_without_the_asked_class_is_told_apart_from_a_whole_one() {
        assert_eq!(exports_of(&doc([false, false, false]), ANIM), (HashSet::from([0]), HashSet::new()));
        let lost = json!({ "Imports": [{ "ObjectName": "__ScriptImport_1234__" }], "Exports": [{ "$type": "UAssetAPI.ExportTypes.RawExport, UAssetAPI", "ClassIndex": -1 }] });
        assert_eq!(exports_of(&lost, ANIM).0.len(), 0, "a command line that lost the class names: not known");
        assert_eq!(exports_of(&json!({}), ANIM).0.len(), 0);
    }

    #[test]
    fn isolated_read_tracks_the_mapping_and_companion_bytes() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let map = dir.join("test.usmap");
        let key = || isolated_key(dir, &["A".into()], map.to_str().unwrap(), false);
        std::fs::write(&map, "one").unwrap();
        assert!(key().is_none());
        std::fs::write(dir.join("A.uasset"), "asset").unwrap();
        let first = key().unwrap();
        assert_ne!(first, isolated_key(dir, &["A".into()], map.to_str().unwrap(), true).unwrap());
        std::fs::write(&map, "two").unwrap();
        assert_ne!(key().unwrap(), first);
        std::fs::write(&map, "one").unwrap();
        for ext in ["uasset", "uexp", "ubulk"] {
            let path = dir.join(format!("A.{ext}"));
            std::fs::write(&path, "abc").unwrap();
            let before = key().unwrap();
            std::fs::write(&path, "def").unwrap();
            assert_ne!(before, key().unwrap());
        }
    }

    #[test]
    fn incomplete_count_answers_never_clear_a_package() {
        let answers = parse_counts("1\traw\r\n0\twhole\n?\tfailed\ntruncated");
        assert_eq!(answers.get("whole"), Some(&0));
        assert_eq!(answers.get("raw"), Some(&1));
        assert_eq!(answers.get("failed"), None);
        assert_eq!(answers.get("absent"), None);
    }

    #[test]
    fn only_effects_use_the_niagara_batch() {
        assert!(EFFECTS.niagara_batch);
        assert!(!ANIMATIONS.niagara_batch);
    }

    // NIAGARA_ASSET names a cooked system with companions and a NiagaraScript import, NIAGARA_USMAP its mappings.
    #[tokio::test]
    #[ignore]
    async fn niagara_count_matches_isolated_decode() {
        let asset = std::path::PathBuf::from(std::env::var("NIAGARA_ASSET").unwrap());
        let map = std::env::var("NIAGARA_USMAP").unwrap();
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let rels = [asset.file_stem().unwrap().to_str().unwrap().to_string()];
        stage_links(asset.parent().unwrap(), dir, &rels).unwrap();
        let json = decode_alone(dir, &rels, &map, dir).await.unwrap();
        let (all, _) = exports_of(json[0].as_ref().unwrap(), EFFECTS.classes);
        assert!(!all.is_empty());
        // An unknown script class leaves raw exports beside the whole system. Those still require a full decode.
        let mut header = std::fs::read(&asset).unwrap();
        let script = b"NiagaraScript\0";
        let at = header.windows(script.len()).position(|s| s == script).unwrap();
        header[at] = b'Q';
        std::fs::write(dir.join("mixed.uasset"), header).unwrap();
        for ext in ["uexp", "ubulk"] {
            if asset.with_extension(ext).is_file() {
                std::fs::copy(asset.with_extension(ext), dir.join(format!("mixed.{ext}"))).unwrap();
            }
        }
        let mixed = decode_alone(dir, &["mixed".into()], &map, dir).await.unwrap();
        let (all, raw) = exports_of(mixed[0].as_ref().unwrap(), EFFECTS.classes);
        assert!(!all.is_empty() && raw.is_empty());
        let cut = format!("{}-cut", rels[0]);
        std::fs::write(dir.join(format!("{cut}.uasset")), b"cut").unwrap();
        let batch = [rels[0].clone(), "mixed".into(), cut];
        let expected = raw_alone(dir, &batch, &map, dir).await.unwrap();
        assert!(expected[1].is_some_and(|n| n > 0) && expected[2].is_none());
        assert_eq!(niagara_counts(dir, &batch, &map).await.unwrap(), expected);
    }

    #[tokio::test]
    async fn nothing_to_read_asks_no_tool() {
        assert_eq!(niagara_counts(Path::new(""), &[], "x.usmap").await, Ok(vec![]));
        assert_eq!(raw_counts(Vec::new(), "x.usmap").await, Ok(HashMap::new()), "the tool refuses an empty list: a mod of only its own animations was never told");
    }
}
