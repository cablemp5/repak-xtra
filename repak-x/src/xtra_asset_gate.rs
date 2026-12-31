//! The native asset answers (xtra_asset_answers.rs) against what UAssetTool said about the same mods, recorded beforehand.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use rayon::prelude::*;
use serde_json::Value;

use crate::xtra_asset_answers::{bones, class, layout, mark, raw_exports, Layout};
use crate::xtra_asset_read::{export_as_tool, Declared, Kind, Pkg, Schema, Scripts, Stop};
use crate::xtra_asset_shaders::{built_now, fold, game_shader, older, shader, Built, Shader};
use crate::xtra_container_write::{chunk_id, package_id, PACKAGE_DATA};
use crate::xtra_iostore_read::{aes_key, lookup_key, Container, Index};
use crate::xtra_usmap_diff::{layout_all, Mapping};

fn var(k: &str) -> PathBuf {
    PathBuf::from(std::env::var(k).expect(k))
}

fn json(p: &std::path::Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(p).ok()?).ok()
}

fn schema(usmap: &std::path::Path, scripts: &Arc<Scripts>) -> Schema {
    let (structs, enums) = layout_all(&Mapping::load(usmap).unwrap()).unwrap();
    Schema::new(&structs, &enums, scripts.clone())
}

/// (question, outcome) -> how many, and the first few
type Tally = BTreeMap<(String, String), (usize, Vec<String>)>;

fn add(t: &mut Tally, question: &str, outcome: String, at: String) {
    let e = t.entry((question.into(), outcome)).or_default();
    e.0 += 1;
    if e.1.len() < 4 {
        e.1.push(at);
    }
}

fn merge(mut a: Tally, b: Tally) -> Tally {
    for (k, (n, at)) in b {
        let e = a.entry(k).or_default();
        e.0 += n;
        e.1.extend(at);
        e.1.truncate(4);
    }
    a
}

/// Same, declined with its reason, or DIFFERENT with both answers.
fn told<T: PartialEq + std::fmt::Debug>(mine: Result<T, String>, tool: &T) -> String {
    match mine {
        Ok(m) if m == *tool => "same".into(),
        Ok(m) => format!("DIFFERENT: {:.300} where the tool has {:.300}", format!("{m:?}"), format!("{tool:?}")),
        // names and ids out, so one reason is one line
        Err(w) => format!("declined: {}", w.split(" (").next().unwrap_or_default()),
    }
}

struct Mod {
    n: usize,
    name: String,
    container: Container,
    /// (path as listed, entry)
    files: Vec<(String, u32)>,
}

struct Library {
    rec: PathBuf,
    key: [u8; 32],
    stock: Arc<Index>,
    scripts: Arc<Scripts>,
    moved: HashMap<u64, Option<u64>>,
    mods: Vec<Mod>,
}

impl Library {
    fn open() -> Library {
        let (rec, lib, paks, key) = (var("RX_REC"), var("RX_MODS"), var("RX_PAKS"), aes_key());
        let global = Container::open(&paks.join("global.utoc"), &key).unwrap();
        let chunk = (0..global.unique_entries().unwrap() as u32).find(|&i| global.chunk_id(i).is_some_and(|id| id[11] == 5)).unwrap();
        let scripts = Arc::new(Scripts::read(&global.read_entry(chunk, &key).unwrap()).unwrap());
        let stock = Index::stock(&paks, &key).unwrap();
        let mods: Vec<Mod> = (0..)
            .map_while(|n| json(&rec.join(format!("list/{n}.json"))).map(|j| (n, j)))
            .map(|(n, j)| {
                let name = j["mod"].as_str().unwrap().to_string();
                let container = Container::open(&lib.join(&name), &key).unwrap();
                let files = container.files().unwrap_or_default().into_iter().filter(|f| f.raw.to_ascii_lowercase().ends_with(".uasset")).map(|f| (f.raw, f.entry)).collect();
                Mod { n, name, container, files }
            })
            .collect();
        assert!(!mods.is_empty(), "nothing recorded");
        let mut it = Library { rec, key, stock, scripts, moved: HashMap::new(), mods };
        let lost: HashSet<u64> = it
            .mods
            .par_iter()
            .flat_map_iter(|m| m.files.iter().filter_map(|(_, e)| Some(Pkg::head(&m.container.read_entry(*e, &it.key)?)?.lost(&it.scripts))).flatten().collect::<Vec<_>>())
            .collect();
        it.moved = it.scripts.moved(&lost.into_iter().collect::<Vec<_>>());
        println!("{} mods, {} lost ids, {} of them moved", it.mods.len(), it.moved.len(), it.moved.values().flatten().count());
        it
    }

    /// A mod's packages, by the key their paths share.
    fn packages(&self, m: &Mod) -> HashMap<String, Option<Vec<u8>>> {
        m.files.iter().map(|(f, e)| (lookup_key(f), m.container.read_entry(*e, &self.key))).collect()
    }

    fn pkg<'a>(&self, b: &'a [u8]) -> Option<Pkg<'a>> {
        let mut p = Pkg::read(b)?;
        p.point(&self.moved);
        Some(p)
    }

    /// The outcomes of `each` for every mod, printed.
    fn ask(&self, each: impl Fn(&Mod, &mut Tally) + Sync) -> Tally {
        let t = std::time::Instant::now();
        let all = self
            .mods
            .par_iter()
            .map(|m| {
                let mut t = Tally::new();
                each(m, &mut t);
                t
            })
            .reduce(Tally::new, merge);
        for ((q, o), (n, at)) in &all {
            println!("{n:7}  {q}: {o}");
            if o.starts_with("DIFFERENT") || o.starts_with("declined") || o.starts_with("no ") {
                at.iter().for_each(|a| println!("             {a}"));
            }
        }
        println!("{:.1} s", t.elapsed().as_secs_f64());
        all
    }
}

fn count(t: &Tally, question: &str, outcome: &str) -> usize {
    t.iter().filter(|((q, o), _)| q.starts_with(question) && o.starts_with(outcome)).map(|(_, (n, _))| n).sum()
}

/// Every outcome is "same", "declined", or "neither" of the two has one, and at least `floor` in a thousand are answered, from at least `least`.
fn holds(t: &Tally, question: &str, least: usize, floor: usize) {
    let (same, declined) = (count(t, question, "same"), count(t, question, "declined"));
    println!("{question}: {same} same, {declined} declined, {} different", count(t, question, "DIFFERENT"));
    let other: Vec<_> = t.keys().filter(|(q, o)| q.starts_with(question) && !o.starts_with("same") && !o.starts_with("declined") && !o.starts_with("neither")).collect();
    assert!(other.is_empty(), "{question}: {other:?}");
    assert!(same >= least && same * 1000 >= (same + declined) * floor, "{question}: {same} answered, {declined} declined");
}

#[test]
#[ignore = "reads the library's containers, the game's, and the recorded answers (RX_REC, RX_MODS, RX_PAKS)"]
fn classes_and_marks_are_the_tools() {
    let lib = Library::open();
    let in_full = lib.scripts.moved_in_full(&lib.moved.keys().copied().collect::<Vec<_>>());
    let t = lib.ask(|m, t| {
        let j = json(&lib.rec.join(format!("list/{}.json", m.n))).unwrap();
        let entries: HashMap<String, u32> = m.files.iter().map(|(f, e)| (f.to_lowercase(), *e)).collect();
        for l in j["files"].as_array().unwrap() {
            let (f, c, k) = (l[0].as_str().unwrap(), l[1].as_str().unwrap(), l[2].as_str().unwrap());
            if !f.to_ascii_lowercase().ends_with(".uasset") {
                continue;
            }
            let at = format!("{}: {f}", m.name);
            let Some(&e) = entries.get(&f.trim_start_matches("../").to_lowercase()) else {
                add(t, "class", "no such file here".into(), at);
                continue;
            };
            let b = m.container.read_entry(e, &lib.key);
            let p = b.as_deref().and_then(Pkg::head).ok_or_else(|| "no header of the known shape".to_string());
            add(t, "class", told(p.as_ref().map(|p| class(p, &lib.scripts).unwrap_or("unknown").to_string()).map_err(Clone::clone), &c.to_string()), at.clone());
            let game = || {
                let id = m.container.chunk_id(e).ok_or("no chunk id")?;
                Ok(lib.stock.chunk(&id, &lib.key))
            };
            let full = p.as_ref().map_err(Clone::clone).and_then(|p| mark(p, &lib.scripts, &in_full, game));
            let mine = p.and_then(|p| mark(&p, &lib.scripts, &lib.moved, game));
            if mine != full {
                add(t, "disputed mark", format!("{mine:?}, by whole names {full:?}"), at.clone());
                add(t, &format!("disputed in {}", m.name), String::new(), String::new());
            }
            let mine = mine.map(str::to_string);
            add(t, &format!("mark {k:?}"), told(mine, &k.to_string()), at);
        }
    });
    holds(&t, "class", 50_000, 999);
    holds(&t, "mark", 50_000, 999);
    holds(&t, "mark \"stale\"", 70, 999);
    assert_eq!(t.iter().filter(|((q, _), _)| q == "disputed mark").map(|(_, v)| v.0).sum::<usize>(), 72);
    assert_eq!(t.keys().filter(|(q, _)| q.starts_with("disputed in ")).count(), 28);
}

/// The whole listing the Mod Updater and the scan ask for, with its paths and order.
#[test]
#[ignore = "reads the library's containers, the game's, and the recorded answers (RX_REC, RX_MODS, RX_PAKS)"]
fn a_mods_listing_is_the_tools() {
    let (rec, lib, paks) = (PathBuf::from(var("RX_REC")), PathBuf::from(var("RX_MODS")), PathBuf::from(var("RX_PAKS")));
    let (mut same, mut order, mut left) = (0, 0, Vec::new());
    for j in (0..).map_while(|n| json(&rec.join(format!("list/{n}.json")))) {
        let name = j["mod"].as_str().unwrap();
        let mut theirs: Vec<(String, String, String)> = serde_json::from_value(j["files"].clone()).unwrap();
        match crate::xtra_uat_cli::read_here(&lib.join(name), &paks) {
            Ok(mut mine) => {
                order += usize::from(mine != theirs);
                mine.sort();
                theirs.sort();
                assert_eq!(mine.len(), theirs.len(), "{name}");
                mine.iter().zip(&theirs).for_each(|(m, t)| assert_eq!(m, t, "{name}"));
                same += 1;
            }
            Err(e) => left.push(format!("{name}: {e}")),
        }
    }
    println!("{same} listings the same, {order} of them in another order, {} left to the tool: {left:#?}", left.len());
    assert!(same >= 400 && left.len() <= 4);
}

/// UAssetTool's name for what read an export.
const fn tool_kind(k: Kind) -> &'static str {
    match k {
        Kind::Normal => "NormalExport",
        Kind::Class => "ClassExport",
        Kind::Struct => "StructExport",
        Kind::UserStruct => "UserDefinedStructExport",
        Kind::Function => "FunctionExport",
        Kind::Enum => "EnumExport",
        Kind::Table => "DataTableExport",
        Kind::Strings => "StringTableExport",
        Kind::Skipped => "RawExport",
        Kind::Other | Kind::Unknown => "?",
    }
}

fn tool_exports(j: &Value) -> Vec<(String, String, usize)> {
    let kind = |e: &Value| e["$type"].as_str().and_then(|t| t.split(',').next()?.rsplit('.').next().map(String::from)).unwrap_or_default();
    // the recorder keeps their length only
    let extras = |e: &Value| e["Extras"].as_u64().unwrap_or(0) as usize;
    j["Exports"].as_array().into_iter().flatten().map(|e| (e["ObjectName"].as_str().unwrap_or_default().to_string(), kind(e), extras(e))).collect()
}

#[test]
#[ignore = "reads the library's containers, the game's, and the recorded answers (RX_REC, RX_MODS, RX_PAKS, RX_USMAP)"]
fn layouts_and_exports_are_the_tools() {
    let lib = Library::open();
    let s = schema(&var("RX_USMAP"), &lib.scripts);
    let t = lib.ask(|m, t| {
        let Some(j) = json(&lib.rec.join(format!("j/{}.json", m.n))) else { return add(t, "layout", "no record".into(), m.name.clone()) };
        let own = lib.packages(m);
        for (n, batch) in j["batches"].as_array().unwrap().iter().enumerate() {
            let rels: Vec<&str> = batch["rels"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
            let game: Vec<Option<Vec<u8>>> = rels.iter().map(|r| lib.stock.package(r, &lib.key)).collect();
            let ours: Vec<Option<Pkg>> = rels.iter().map(|r| own.get(&lookup_key(r))?.as_deref().and_then(|b| lib.pkg(b))).collect();
            let theirs: Vec<Option<Pkg>> = game.iter().map(|b| b.as_deref().and_then(|b| lib.pkg(b))).collect();
            let declared = |all: &[Option<Pkg>]| {
                let mut d = Declared::default();
                all.iter().flatten().for_each(|p| d.add(p, &s));
                d
            };
            let (om, gm) = (declared(&ours), declared(&theirs));
            for (i, r) in rels.iter().enumerate() {
                let at = format!("{} [{}] {r}", m.name, m.n);
                let tool = |side: &str| crate::xtra_niagara::read_json(&lib.rec.join(format!("j/{}-{n}/{side}/{r}.json", m.n))).ok();
                let (Some(tg), Some(tm)) = (tool("g"), tool("m")) else {
                    add(t, "layout", "the tool gave no JSON".into(), at);
                    continue;
                };
                let (Some(g), Some(o)) = (&theirs[i], &ours[i]) else {
                    add(t, "layout", "declined: no header of the known shape".into(), at);
                    continue;
                };
                for (side, p, more, j) in [("game", g, &gm, &tg), ("mod", o, &om, &tm)] {
                    let exports = tool_exports(j);
                    if exports.len() != p.exports.len() {
                        add(t, "export", format!("DIFFERENT: {} exports, the tool has {}", p.exports.len(), exports.len()), at.clone());
                        continue;
                    }
                    for (e, (name, kind, extras)) in exports.iter().enumerate() {
                        // told by how a class's name ends: its properties are read the same way
                        let kind = if kind == "SkeletalMeshExport" { "NormalExport" } else { kind };
                        let at = format!("{at} ({side}) {}: {name}", e + 1);
                        let (k, read) = export_as_tool(p, e, &s, more);
                        let (mine, disputed, why) = match read {
                            Ok(r) => (Ok((tool_kind(k).to_string(), r.after)), r.disputed, String::new()),
                            Err(Stop::Raw(w)) => (Ok(("RawExport".to_string(), 0)), false, format!(" [{w}]")),
                            Err(Stop::Unsure(w)) => (Err(w), false, String::new()),
                        };
                        let extras = if kind == "RawExport" { 0 } else { *extras };
                        let mut said = told(mine, &(kind.to_string(), extras));
                        if said.starts_with("DIFFERENT") {
                            said.push_str(&why);
                            if disputed {
                                said.push_str(" [disputed]");
                            }
                        }
                        add(t, &format!("export {kind}{}", if p.flags & 0x2000 == 0 { " tagged" } else { "" }), said, at);
                    }
                }
                let held = |j: &Value| tool_exports(j).iter().any(|(_, k, _)| matches!(k.as_str(), "ClassExport" | "FunctionExport" | "DataTableExport" | "StringTableExport"));
                let want = match (held(&tg), held(&tm)) {
                    (true, _) => Layout::Found(crate::xtra_layout::compare(&tg, &tm).into_iter().filter(|f| f.kind != crate::xtra_layout::Kind::Import).collect()),
                    (false, true) => Layout::Unreadable,
                    (false, false) => Layout::Nothing,
                };
                let kind = match &want {
                    Layout::Found(f) if f.is_empty() => "match",
                    Layout::Found(_) => "findings",
                    Layout::Unreadable => "unreadable",
                    Layout::Nothing => "nothing",
                };
                add(t, &format!("layout {kind}"), told(layout((g, &gm), (o, &om), &s).map(|l| l.0), &want), at);
            }
        }
    });
    holds(&t, "export", 270_000, 999);
    holds(&t, "export RawExport", 3_900, 990);
    holds(&t, "layout", 1_350, 985);
    holds(&t, "layout findings", 70, 985);
}

#[test]
#[ignore = "reads the library's containers, the game's, and the recorded answers (RX_REC, RX_MODS, RX_PAKS, RX_USMAPS)"]
fn raw_counts_are_the_tools_on_every_mapping() {
    let lib = Library::open();
    let maps: Vec<(String, Schema, Value)> = std::fs::read_dir(var("RX_USMAPS"))
        .unwrap()
        .filter_map(|f| {
            let p = f.unwrap().path();
            p.extension().filter(|x| *x == "usmap")?;
            let build = p.file_name()?.to_str()?.split('-').nth(1)?.split('+').next()?.to_string();
            Some((build.clone(), schema(&p, &lib.scripts), json(&lib.rec.join(format!("raw/{build}.json")))?))
        })
        .collect();
    assert!(!maps.is_empty(), "nothing recorded");
    let compare = |t: &mut Tally, name: &str, side: &str, b: Option<&[u8]>| {
        for (build, s, j) in &maps {
            let tool = &j[name];
            let Some(want) = tool.as_u64() else {
                add(t, "raw", format!("the tool gave {tool}"), name.into());
                continue;
            };
            let mine = b.and_then(|b| lib.pkg(b)).ok_or_else(|| "no header of the known shape".into()).and_then(|p| raw_exports(&p, s));
            let what = if want == 0 { "whole" } else { "raw" };
            let side = if b.and_then(Pkg::head).is_some_and(|p| p.flags & 0x2000 == 0) { "tagged" } else { side };
            add(t, &format!("raw {build} {side} {what}"), told(mine.map(|n| n.len() as u64), &want), name.into());
        }
    };
    let names: Vec<&String> = maps[0].2.as_object().unwrap().keys().collect();
    let t = lib.ask(|m, t| {
        let own = lib.packages(m);
        for name in names.iter().filter(|n| n.split('/').next() == Some(&m.n.to_string())) {
            let r = &name[name.find('/').unwrap() + 1..];
            compare(t, name, "mod", own.get(&lookup_key(r)).and_then(|b| b.as_deref()));
        }
        if m.n == 0 {
            let game: Tally = names
                .par_iter()
                .filter_map(|n| n.strip_prefix("g/").map(|r| (n, r)))
                .map(|(n, r)| {
                    let mut t = Tally::new();
                    compare(&mut t, n, "game", lib.stock.package(r, &lib.key).as_deref());
                    t
                })
                .reduce(Tally::new, merge);
            *t = merge(std::mem::take(t), game);
        }
    });
    holds(&t, "raw", 31_000, 990);
    let old: usize = t.iter().filter(|((q, o), _)| q.ends_with(" raw") && o == "same").map(|(_, (n, _))| n).sum();
    println!("raw: {old} of them with raw exports");
    assert!(old >= 12_000, "{old} with raw exports");
}

#[test]
#[ignore = "reads the library's containers, the game's, and the recorded answers (RX_REC, RX_MODS, RX_PAKS, RX_USMAP)"]
fn bones_are_the_tools() {
    let lib = Library::open();
    let s = schema(&var("RX_USMAP"), &lib.scripts);
    let j = json(&lib.rec.join("bones.json")).unwrap();
    let said = j.as_object().unwrap();
    let compare = |t: &mut Tally, name: &str, v: &Value, b: Option<&[u8]>| {
        let mine = b.and_then(|b| lib.pkg(b)).ok_or_else(|| "no header of the known shape".to_string()).and_then(|p| bones(&p, &s));
        let mine = mine.map(|all| match all.into_iter().next() {
            None => ("none".to_string(), String::new(), String::new()),
            Some(b) => (if b.skeleton.is_some() { "mesh" } else { "skeleton" }.to_string(), b.skeleton.unwrap_or_default(), b.bones.join("\u{1f}")),
        });
        let Some([kind, of, bones]) = v.as_array().and_then(|a| Some([a.first()?.as_str()?, a.get(1)?.as_str().unwrap_or(""), a.get(2).and_then(Value::as_str).unwrap_or("")])) else {
            let said = match mine {
                Ok((kind, ..)) if kind != "none" => format!("DIFFERENT: a {kind}, the tool has none"),
                Ok(_) => "neither has any".into(),
                Err(why) => format!("neither can read them: {why}"),
            };
            return add(t, "bones", said, name.into());
        };
        let of = if kind == "mesh" { of.replacen("/Marvel/Content/", "/Game/", 1) } else { String::new() };
        add(t, &format!("bones {kind}"), told(mine, &(kind.into(), of, bones.into())), name.into());
    };
    let t = lib.ask(|m, t| {
        let own = lib.packages(m);
        for (name, v) in said {
            let (n, r) = name.split_once('/').unwrap();
            if n == m.n.to_string() {
                compare(t, name, v, own.get(&lookup_key(r)).and_then(|b| b.as_deref()));
            } else if n == "g" && m.n == 0 {
                compare(t, name, v, lib.stock.package(r, &lib.key).as_deref());
            }
        }
    });
    holds(&t, "bones", 380, 990);
}

const NOT_HERE: &str = "no such file here";

/// A package path and its [length, fingerprint] as the tool's text gave them, None where it wrote no JSON.
type Recorded = HashMap<String, Option<(usize, u64)>>;

fn recorded(p: &std::path::Path) -> Recorded {
    let one = |v: &Value| Some((usize::try_from(v[0].as_u64()?).ok()?, v[1].as_str()?.parse().ok()?));
    json(p).unwrap().as_object().unwrap().iter().map(|(k, v)| (lookup_key(k), one(v))).collect()
}

#[test]
#[ignore = "reads the library's containers, the game's, and the recorded answers (RX_REC, RX_MODS, RX_PAKS, RX_USMAP, RX_STORES)"]
fn shaders_are_the_tools() {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    let lib = Library::open();
    let s = schema(&var("RX_USMAP"), &lib.scripts);
    let dir = lib.rec.join("shaders");
    let start = |p: &str| std::fs::read_dir(&dir).unwrap().map(|f| f.unwrap().path()).filter(|f| f.extension().is_some_and(|x| x == "json") && f.file_name().unwrap().to_string_lossy().starts_with(p)).collect::<Vec<_>>();
    // thread time of each step
    let (reading, telling, bytes) = (AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0));
    let nanos = |t: std::time::Instant| u64::try_from(t.elapsed().as_nanos()).unwrap();
    let tell = |how: fn(&Pkg, &Schema) -> Result<Shader, String>, read: &dyn Fn() -> Option<Vec<u8>>| {
        let t = std::time::Instant::now();
        let b = read();
        reading.fetch_add(nanos(t), Relaxed);
        bytes.fetch_add(b.as_ref().map_or(0, |b| b.len() as u64), Relaxed);
        let t = std::time::Instant::now();
        let said = b.ok_or_else(|| "not there".to_string()).and_then(|b| how(&Pkg::read(&b).ok_or("no header of the known shape")?, &s));
        telling.fetch_add(nanos(t), Relaxed);
        said
    };
    let spent = |what: &str, n: usize, t: std::time::Instant| {
        let of = |a: &AtomicU64| a.swap(0, Relaxed) as f64;
        println!("{what}: {n} in {:.2} s, thread time {:.2} s reading and {:.2} s telling, {:.0} MB", t.elapsed().as_secs_f64(), of(&reading) / 1e9, of(&telling) / 1e9, of(&bytes) / 1e6);
    };
    let pair = |x: Shader| (x.len, x.print);
    let mut all = Tally::new();

    let mods: Vec<(&Mod, Recorded)> = lib.mods.iter().map(|m| (m, recorded(&dir.join(format!("{}.json", m.n))))).collect();
    let t = std::time::Instant::now();
    let ours: Vec<HashMap<String, Result<Shader, String>>> = mods
        .par_iter()
        .map(|(m, rec)| {
            let entries: HashMap<String, u32> = m.files.iter().map(|(f, e)| (lookup_key(f), *e)).collect();
            rec.keys().par_bridge().map(|k| (k.clone(), entries.get(k).map_or_else(|| Err(NOT_HERE.into()), |e| tell(shader, &|| m.container.read_entry(*e, &lib.key))))).collect()
        })
        .collect();
    spent("mods' materials", ours.iter().map(HashMap::len).sum(), t);
    for ((m, rec), mine) in mods.iter().zip(&ours) {
        for (k, want) in rec {
            // the recorder's filter goes by file name and brought some of the game's own
            let Some(own) = mine.get(k).filter(|m| !matches!(m, Err(w) if w == NOT_HERE)) else {
                add(&mut all, "recorded, but not in the mod", String::new(), format!("{}: {k}", m.name));
                continue;
            };
            let Some(want) = want else {
                add(&mut all, "shader mod", format!("the tool gave no JSON, here {}", if own.is_ok() { "read" } else { "declined" }), format!("{}: {k}", m.name));
                continue;
            };
            add(&mut all, &format!("shader mod{}", if want.0 < 64 { " empty" } else { "" }), told(own.clone().map(pair), want), format!("{}: {k}", m.name));
        }
    }

    let paths: HashSet<String> = mods.iter().flat_map(|(_, r)| r.keys().cloned()).collect();
    let mut theirs = Recorded::new();
    start("g-").iter().for_each(|f| theirs.extend(recorded(f)));
    let t = std::time::Instant::now();
    let game: HashMap<&String, Result<Shader, String>> = paths.par_iter().filter(|p| lib.stock.has(p)).map(|p| (p, tell(game_shader, &|| lib.stock.package(p, &lib.key)))).collect();
    spent("the game's current copies", game.len(), t);
    for p in &paths {
        let said = match (game.get(p), theirs.get(p)) {
            (None, None) => "neither has it".into(),
            (Some(m), Some(Some(want))) => told(m.clone().map(pair), want),
            (m, want) => format!("DIFFERENT: {m:?} where the tool has {want:?}"),
        };
        add(&mut all, "shader game", said, p.clone());
    }

    // every id the pass asks by is the one the container has at that path
    let t = std::time::Instant::now();
    for c in lib.stock.containers() {
        let name = c.utoc().file_name().unwrap().to_string_lossy().into_owned();
        assert!(c.unique_entries().is_some(), "{name}");
        let files = c.files().unwrap();
        let wrong: Vec<&String> = files
            .par_iter()
            .filter(|f| f.raw.to_ascii_lowercase().ends_with(".uasset") || f.raw.to_ascii_lowercase().ends_with(".umap"))
            .filter(|f| c.entry_of(&chunk_id(package_id(&lookup_key(&f.raw)), PACKAGE_DATA)) != Some(f.entry))
            .map(|f| &f.raw)
            .collect();
        println!("{name}: {} files, {} not found by their id {:?}", files.len(), wrong.len(), &wrong[..wrong.len().min(3)]);
    }
    println!("ids checked in {:.1} s", t.elapsed().as_secs_f64());

    // what the tool gave of each container alone, and what the app's own deep search kept: container, material, fingerprint
    let mut known: BTreeMap<(String, String), Option<u64>> = BTreeMap::new();
    let mut whole = HashSet::new();
    for f in start("c-") {
        let name = f.file_name().unwrap().to_string_lossy().to_lowercase()[2..].trim_end_matches(".json").to_string();
        let rec = recorded(&f);
        known.extend(rec.into_iter().map(|(k, v)| ((name.clone(), k), v.map(|v| v.1))));
        whole.insert(name);
    }
    for (at, found) in json(&var("RX_STORES").join("repakxtra-deep-found.json")).unwrap().as_object().unwrap() {
        let name = at.split('|').next().unwrap().rsplit('/').next().unwrap().to_string();
        for (p, v) in found.as_object().unwrap() {
            let kept = known.insert((name.clone(), lookup_key(p)), v.as_u64());
            assert!(kept.is_none_or(|k| k == v.as_u64()), "the two records differ: {name} {p}");
        }
    }
    let mut each: HashMap<&String, Vec<u64>> = HashMap::new();
    for c in lib.stock.containers() {
        let name = c.utoc().file_name().unwrap().to_string_lossy().to_lowercase();
        let mine: Vec<(&String, Option<Result<Shader, String>>)> = paths.par_iter().map(|p| (p, c.entry_of(&chunk_id(package_id(p), PACKAGE_DATA)).map(|e| tell(game_shader, &|| c.read_entry(e, &lib.key))))).collect();
        for (p, m) in mine {
            if let Some(Ok(s)) = &m {
                each.entry(p).or_default().push(s.print);
            }
            let want = known.get(&(name.clone(), p.clone())).copied().or_else(|| whole.contains(&name).then_some(None));
            let question = format!("copy in {name}{}", if m.is_some() { "" } else { ", none" });
            let mine = m.transpose().map(|m| m.map(|s| s.print));
            match want {
                Some(want) => add(&mut all, &question, told(mine, &want), p.clone()),
                None if mine == Ok(None) => {}
                None => add(&mut all, "copy without a record", if mine.is_ok() { "read" } else { "declined" }.into(), format!("{name}: {p}")),
            }
        }
    }
    spent("every container's copies, one by one", paths.len(), t);
    let t = std::time::Instant::now();
    let told_by = older(&lib.stock, &var("RX_PAKS"), &lib.key, &s, &paths, &|| false).unwrap();
    println!("the pass over all containers for all {} materials: {:.2} s", paths.len(), t.elapsed().as_secs_f64());
    for p in &paths {
        add(&mut all, "pass", told(told_by.prints(p).map(<[u64]>::to_vec), &each.remove(p).unwrap_or_default()), p.clone());
    }

    // the scan's question, with only what the current copies leave open
    let open: HashSet<String> = ours.iter().flatten().filter(|(k, m)| matches!((m, game.get(k)), (Ok(m), Some(Ok(g))) if built_now(m, g).is_none())).map(|(k, _)| k.clone()).collect();
    let t = std::time::Instant::now();
    let deep = older(&lib.stock, &var("RX_PAKS"), &lib.key, &s, &open, &|| false).unwrap();
    println!("the deep search for {} open materials: {:.2} s", open.len(), t.elapsed().as_secs_f64());
    let mut every = HashMap::<&String, Vec<u64>>::new();
    known.iter().for_each(|((_, k), v)| every.entry(k).or_default().extend(v));
    let checked = json(&var("RX_STORES").join("repakxtra-vfx-checked.json")).unwrap();
    let checked: HashMap<&str, &Value> = checked.as_object().unwrap().iter().map(|(k, v)| (k.split('|').next().unwrap().split_once("/~mods/").unwrap().1, v)).collect();
    for ((m, rec), mine) in mods.iter().zip(&ours) {
        let mut placed = Vec::new();
        for (k, want) in rec {
            let (Some(Some(g)), Some(w)) = (theirs.get(k), want) else { continue };
            if matches!(&mine[k], Err(w) if w == NOT_HERE) {
                continue;
            }
            let want = if w.0 < 64 {
                Built::Empty
            } else if g == w {
                Built::Current
            } else if every.get(k).is_some_and(|c| c.contains(&w.1)) {
                Built::Older
            } else {
                Built::Elsewhere
            };
            let said = mine[k].clone().and_then(|a| built_now(&a, game[k].as_ref().map_err(Clone::clone)?).map_or_else(|| deep.built(k, &a), Ok));
            if let Ok(b) = &said {
                placed.push((k.clone(), *b));
            }
            add(&mut all, &format!("built {want:?}"), told(said, &want), format!("{}: {k}", m.name));
        }
        let of = fold(placed);
        let kind = match (of.outdated.is_empty(), of.elsewhere.is_empty()) {
            (false, _) => "outdated",
            (_, false) => "custom",
            _ => "current or none",
        };
        // what the app's own cold scan of this library saved, where the older layout alone did not decide it
        if let Some(c) = checked.get(m.name.to_lowercase().as_str()).filter(|c| c["old_layout"] == false) {
            add(&mut all, &format!("saved verdict {kind}"), told(Ok(kind == "outdated"), &(c["outdated"] == true)), m.name.clone());
        }
        if kind == "outdated" && !checked.contains_key(m.name.to_lowercase().as_str()) {
            add(&mut all, "outdated, but the scan saved nothing", String::new(), m.name.clone());
        }
        add(&mut all, "mods", kind.into(), m.name.clone());
    }
    for ((q, o), (n, at)) in &all {
        println!("{n:7}  {q}: {o}");
        if q.contains("without") || q.contains("nothing") || o.starts_with("DIFFERENT") || o.starts_with("declined") || o.contains("no JSON") {
            at.iter().for_each(|a| println!("             {a}"));
        }
    }
    holds(&all, "shader mod", 37_000, 999);
    holds(&all, "shader game", 1_500, 999);
    holds(&all, "copy in patch_-windows_1.1.4228930_p.utoc", 700, 999);
    holds(&all, "copy in pakchunkcharacter-windows.utoc", 1_300, 999);
    holds(&all, "pass", 12_000, 999);
    holds(&all, "built", 25_000, 999);
    holds(&all, "built Older", 7_000, 999);
    holds(&all, "built Current", 6_000, 999);
    holds(&all, "built Elsewhere", 1_000, 999);
    holds(&all, "saved verdict", 80, 1000);
    holds(&all, "saved verdict outdated", 35, 1000);
}
