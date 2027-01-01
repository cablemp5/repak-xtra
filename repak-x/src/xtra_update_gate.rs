//! The updater's property files (xtra_update_types.rs): which files of a library they are, and each rewrite against UAssetTool's.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use crate::xtra_asset_answers::class;
use crate::xtra_asset_read::{Pkg, Scripts};
use crate::xtra_iostore_read::{aes_key, Container, Index};
use crate::xtra_unjudged::{game_rel, written_rel};
use crate::xtra_update_types::{after, tell, File, Layouts, Past, Told};
use crate::xtra_vfx_engine::Shared;

type Res<T> = Result<T, String>;

fn var(k: &str) -> PathBuf {
    PathBuf::from(std::env::var(k).expect(k))
}

/// Every older mapping, newest first, with when it was out.
struct Library {
    key: [u8; 32],
    scripts: Arc<Scripts>,
    stock: Arc<Index>,
    now: Arc<Layouts>,
    older: Vec<(String, PathBuf)>,
    past: Mutex<HashMap<PathBuf, Arc<Past>>>,
}

fn build(p: &Path) -> Option<u64> {
    crate::xtra_niagara::usmap_build(&p.to_string_lossy())
}

fn older(usmap: &Path) -> Vec<(String, PathBuf)> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(usmap.parent().unwrap()).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "usmap") && build(p) < build(usmap)).collect();
    all.sort_by_key(|p| std::cmp::Reverse(build(p)));
    // a build newer than the app's own list has its date in the store the updater keeps, and one with no date would be skipped unseen
    let kept: HashMap<String, String> = std::fs::read(usmap.with_file_name("repakxtra-usmap-times.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    all.into_iter().map(|p| {
        let name = p.file_name().unwrap().to_string_lossy().to_string();
        (crate::xtra_niagara::known_time(&name).map(String::from).or_else(|| kept.get(&name).cloned()).unwrap_or_else(|| panic!("{name} has no date")), p)
    }).collect()
}

/// The nth mappings a mod of this date could have been made with, as the updater looks for them.
fn nth(all: &[(String, PathBuf)], made: u64, n: usize) -> Res<Option<PathBuf>> {
    let made = i64::try_from(made).ok().and_then(|t| chrono::DateTime::from_timestamp(t, 0)).map(|t| t.format("%Y-%m-%dT%H:%M:%SZ").to_string());
    let from = made.map_or(Some(0), |made| all.iter().position(|(t, _)| *t < made)).ok_or("no older mappings")?;
    Ok(all.iter().skip(from).take(crate::xtra_niagara::OLDER_DEPTH).nth(n).map(|(_, p)| p.clone()))
}

impl Library {
    fn open() -> Library {
        let (paks, usmap, key) = (var("RX_PAKS"), var("RX_USMAP"), aes_key());
        let global = Container::open(&paks.join("global.utoc"), &key).unwrap();
        let chunk = (0..global.unique_entries().unwrap() as u32).find(|&i| global.chunk_id(i).is_some_and(|id| id[11] == 5)).unwrap();
        let scripts = Arc::new(Scripts::read(&global.read_entry(chunk, &key).unwrap()).unwrap());
        Library { stock: Index::stock(&paks, &key).unwrap(), now: Arc::new(Layouts::load(&usmap, &scripts).unwrap()), older: older(&usmap), past: Mutex::default(), key, scripts }
    }

    fn past(&self, made: u64, n: usize) -> Res<Option<Arc<Past>>> {
        let Some(path) = nth(&self.older, made, n)? else { return Ok(None) };
        let mut kept = self.past.lock().unwrap();
        if let Some(p) = kept.get(&path) {
            return Ok(Some(p.clone()));
        }
        let p = Arc::new(Past::new(Layouts::load(&path, &self.scripts)?, self.now.clone()));
        kept.insert(path, p.clone());
        Ok(Some(p))
    }

    fn told(&self, files: &[File], made: u64, updated: u64) -> Vec<Res<Told>> {
        tell(files, &self.now, made >= updated, &|n| self.past(made, n))
    }
}

/// The library's containers, each from the copy its update starts from. RX_ONLY: those whose name has one of these.
fn sources() -> Vec<PathBuf> {
    let only: Option<Vec<String>> = std::env::var("RX_ONLY").ok().map(|s| s.split(';').map(str::to_lowercase).collect());
    let mut dirs = vec![var("RX_MODS")];
    let mut all = BTreeSet::new();
    while let Some(d) = dirs.pop() {
        for p in std::fs::read_dir(d).unwrap().flatten().map(|e| e.path()) {
            if p.is_dir() {
                dirs.push(p);
            } else if p.extension().is_some_and(|x| x == "utoc") && only.as_ref().is_none_or(|o| o.iter().any(|o| p.to_string_lossy().to_lowercase().contains(o))) {
                all.insert(crate::xtra_vfx::original_of(&p).unwrap_or(p));
            }
        }
    }
    all.into_iter().collect()
}

fn made(source: &Path) -> u64 {
    let written = std::fs::metadata(source).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    crate::xtra_stamp::made(source, written)
}

fn stem(p: &Path) -> String {
    p.file_stem().unwrap().to_string_lossy().to_string()
}

#[test]
#[ignore = "reads a mods folder and the game's containers (RX_MODS, RX_PAKS, RX_USMAP)"]
fn census() {
    let lib = Library::open();
    let list = lib.older.clone();
    let filter = serde_json::from_value(serde_json::json!({ "includes": ["color", "emissive", "glow", "tint", "Enemy", "Emiss", "Diff"], "excludes": ["Offset", "uv", "ColorMaskChannel", "MaskColor_Enemy"] })).unwrap();
    let shared = Shared::new(&var("RX_PAKS"), &var("RX_USMAP"), filter, Box::new(move |made, n| nth(&list, made, n))).unwrap();
    let updated = crate::xtra_broken::game_containers(&var("RX_PAKS")).iter().map(|c| c.2).max().unwrap_or(0);
    // class -> files, then outcome -> (files, mods)
    let mut rows: BTreeMap<String, BTreeMap<String, (usize, BTreeSet<String>)>> = BTreeMap::new();
    let mut only: BTreeMap<BTreeSet<String>, usize> = BTreeMap::new();
    let mut held_by: BTreeMap<BTreeSet<String>, Vec<String>> = BTreeMap::new();
    let (mut mods, mut whole) = (0, 0);
    for source in sources() {
        let name = stem(&source);
        let out = match shared.read_mod(&source, &AtomicBool::new(false)) {
            Ok(o) => o,
            Err(e) => {
                println!("{name}: whole mod to the tool: {e}");
                continue;
            }
        };
        mods += 1;
        if out.rest.is_empty() {
            whole += 1;
            continue;
        }
        let rest: HashMap<String, String> = out.rest.into_iter().collect();
        let c = Container::open(&source, &lib.key).unwrap();
        let made = made(&source);
        let held: Vec<(String, Vec<u8>)> = c.files().unwrap_or_default().into_iter().map(|f| (written_rel(&f.raw), f.entry)).filter(|(r, _)| rest.contains_key(r)).filter_map(|(r, e)| Some((r, c.read_entry(e, &lib.key)?))).collect();
        let (mut asked, mut at, mut lines) = (Vec::new(), Vec::new(), Vec::new());
        for (r, b) in &held {
            let class = Pkg::head(b).and_then(|p| class(&p, &lib.scripts).map(String::from)).unwrap_or_else(|| "?".into());
            match File::new(b, &lib.scripts) {
                Ok(f) => {
                    asked.push(f);
                    at.push((r, class));
                }
                Err(e) => lines.push((r, class, format!("declined: {e}"))),
            }
        }
        let told = lib.told(&asked, made, updated);
        for ((r, class), t) in at.into_iter().zip(told) {
            lines.push((r, class, match t {
                Ok(Told::Same) => "same layout".into(),
                Ok(Told::Moved(..)) => "rewritten".into(),
                Ok(Told::Failed(w)) => format!("fails: {w}"),
                Ok(Told::Unread) => "unread".into(),
                Err(e) => format!("declined: {}", e.split(" (").next().unwrap_or_default()),
            }));
        }
        let mut kinds = BTreeSet::new();
        let mut stops = BTreeSet::new();
        for r in rest.keys().filter(|r| !held.iter().any(|h| h.0 == **r)) {
            stops.insert(format!("not a package here [{}]", rest[r].split('(').next().unwrap_or_default().trim()));
        }
        for (r, class, what) in lines {
            // a file is free of the tool once its layout is told, or never asked for, and it is not of a kind another route reads
            let effect = ["ns_", "ne_", "curveatlas_"].iter().any(|p| r.rsplit('/').next().unwrap_or(r).to_ascii_lowercase().starts_with(p));
            if !effect && !crate::xtra_update_types::asked(r, &class) {
            } else if what.starts_with("declined") || what == "unread" {
                stops.insert(format!("{class}: {}", what.trim_start_matches("declined: ")));
            } else if !asked_of_layout(r) || matches!(crate::xtra_vfx::kind_of(&class), "material_instance" | "niagara") {
                stops.insert(format!("{class}: another route's [{}]", rest[r].split('(').next().unwrap_or_default().trim()));
            }
            let s = after(r, &class, lib.stock.has(&game_rel(r)));
            let age = if made < updated { "old" } else { "new" };
            let e = rows.entry(class.clone()).or_default().entry(format!("{age}, {what}, then {s:?} [{}]", rest[r].split('(').next().unwrap_or_default())).or_default();
            e.0 += 1;
            e.1.insert(name.clone());
            kinds.insert(class);
            if what.starts_with("declined") || what.starts_with("fails") || what == "unread" {
                println!("  {name}: {r}: {what}");
            }
        }
        *only.entry(kinds).or_default() += 1;
        held_by.entry(stops).or_default().push(name);
    }
    println!("mods by what is still not told here:");
    let mut held_by: Vec<_> = held_by.into_iter().collect();
    held_by.sort_by_key(|(_, m)| std::cmp::Reverse(m.len()));
    held_by.iter().for_each(|(k, m)| println!("  HELD {:4}: {}, as {}", m.len(), k.iter().cloned().collect::<Vec<_>>().join(" + "), m[0]));
    println!("{mods} mods read, {whole} of them whole without the tool");
    for (class, t) in &rows {
        println!("{class}: {} files, {} mods", t.values().map(|x| x.0).sum::<usize>(), t.values().flat_map(|x| &x.1).collect::<BTreeSet<_>>().len());
        for (what, (n, m)) in t {
            println!("    {n:5} in {:3} mods: {what}, as {}", m.len(), m.iter().take(3).cloned().collect::<Vec<_>>().join(", "));
        }
    }
    println!("mods by what holds them back:");
    let mut only: Vec<_> = only.into_iter().collect();
    only.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    only.iter().for_each(|(k, n)| println!("  {n:4}: {}", k.iter().cloned().collect::<Vec<_>>().join(" + ")));
}

/// A mod's files left to the tool, as the updater hands them to the layout step.
struct Rest {
    name: String,
    source: PathBuf,
    made: u64,
    rels: Vec<String>,
}

/// By the updater's rules: not a texture or mesh by name, nor a Niagara file.
fn asked_of_layout(rel: &str) -> bool {
    let name = rel.rsplit('/').next().unwrap_or(rel).to_ascii_lowercase();
    !["t_", "sk_", "sm_", "ns_", "ne_", "curveatlas_"].iter().any(|p| name.starts_with(p))
}

fn rests() -> Vec<Rest> {
    let list = older(&var("RX_USMAP"));
    let filter = serde_json::from_value(serde_json::json!({ "includes": ["color"], "excludes": [] })).unwrap();
    let shared = Shared::new(&var("RX_PAKS"), &var("RX_USMAP"), filter, Box::new(move |made, n| nth(&list, made, n))).unwrap();
    sources().into_iter().filter_map(|source| {
        let out = shared.read_mod(&source, &AtomicBool::new(false)).ok()?;
        let files = std::env::var("RX_FILES").ok();
        let mut rels: Vec<String> = out.rest.into_iter().map(|(r, _)| r).filter(|r| asked_of_layout(r) && files.as_ref().is_none_or(|f| f.split(';').any(|f| r.contains(f)))).collect();
        rels.sort();
        (!rels.is_empty()).then(|| Rest { name: stem(&source), made: made(&source), source, rels })
    }).collect()
}

/// The files of a mod that the layout step rewrote, decoded by the tool from the folder they are in.
fn decode(rt: &tokio::runtime::Runtime, usmap: &str, folder: &Path, stems: &[String], to: &Path) {
    if stems.is_empty() {
        return;
    }
    std::fs::write(folder.join("uasset_list.txt"), stems.join("\n")).unwrap();
    rt.block_on(crate::xtra_niagara::to_json(usmap, folder, to, &crate::vfx_updater::progress::NoOpProgressSink)).unwrap();
}

/// Once per library: what UAssetTool's layout step makes of each mod's files, kept in RX_TOLD.
#[test]
#[ignore = "runs UAssetTool over a mods folder (RX_MODS, RX_PAKS, RX_USMAP, RX_TOLD)"]
fn a_record_of_layouts() {
    let (told, paks, usmap) = (var("RX_TOLD"), var("RX_PAKS").to_string_lossy().to_string(), var("RX_USMAP").to_string_lossy().to_string());
    let rt = tokio::runtime::Runtime::new().unwrap();
    let quiet = crate::vfx_updater::progress::NoOpProgressSink;
    let (mut left, started) = (0, std::time::Instant::now());
    for r in rests() {
        let (at, dir) = (told.join(format!("{}.json", r.name)), told.join("work"));
        if at.exists() {
            continue;
        }
        // other builds wait on this one: the rest is for the next run
        if started.elapsed().as_secs() > 12 * 60 {
            left += 1;
            continue;
        }
        let t = std::time::Instant::now();
        let _ = std::fs::remove_dir_all(&dir);
        let folder = dir.join("mod_extract");
        let source = r.source.to_string_lossy().to_string();
        if let Err(e) = rt.block_on(crate::vfx_updater::pipeline::step_extract_mod_assets(Path::new(""), &paks, &source, &folder.to_string_lossy(), Some(r.rels.clone()), &quiet)) {
            println!("{}: not extracted: {e}", r.name);
            continue;
        }
        let stems: Vec<String> = r.rels.iter().map(|r| r.trim_end_matches(".uasset").to_string()).filter(|s| folder.join(format!("{s}.uasset")).is_file()).collect();
        let out = match rt.block_on(crate::xtra_mi_layout::run(&source, &paks, &usmap, &folder.to_string_lossy(), &stems, &dir.to_string_lossy(), &quiet)) {
            Ok(o) => serde_json::to_value(&o).unwrap(),
            Err(e) => serde_json::json!({ "error": e }),
        };
        let files: Vec<String> = serde_json::from_value(out["files"].clone()).unwrap_or_default();
        decode(&rt, &usmap, &folder, &files, &told.join(&r.name));
        std::fs::write(&at, serde_json::to_vec(&serde_json::json!({ "rels": r.rels, "asked": stems, "layout": out })).unwrap()).unwrap();
        println!("{}: {} files, {} rewritten, {} failed, {:?}", r.name, stems.len(), files.len(), out["failed"].as_array().map_or(0, Vec::len), t.elapsed());
    }
    let _ = std::fs::remove_dir_all(told.join("work"));
    println!("LEFT {left}");
}

/// The mod with these files in it, packed, and `ask` of them decoded by the tool into `dir`/json.
fn reread(rt: &tokio::runtime::Runtime, lib: &Library, source: &Path, mut native: HashMap<String, Vec<u8>>, rels: Vec<String>, ask: &[String], dir: &Path) {
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).unwrap();
    let mut chunks = crate::xtra_container_write::read(source).unwrap();
    for ch in chunks.iter_mut().filter(|c| c.store.is_some()) {
        let Some(b) = ch.path.as_ref().and_then(|p| native.remove(written_rel(p).trim_end_matches(".uasset"))) else { continue };
        ch.store.as_mut().unwrap().imported = crate::xtra_container_write::store_of(&crate::xtra_zen::Package::read(&b).unwrap()).unwrap().imported;
        ch.data = b;
    }
    let utoc = dir.join("packed.utoc");
    crate::xtra_container_write::write(&utoc, &chunks, &|b| crate::xtra_iostore_read::oodle_compress(b)).unwrap();
    std::fs::write(utoc.with_extension("pak"), crate::xtra_container_write::empty_pak(&lib.key)).unwrap();
    let folder = dir.join("mod_extract");
    rt.block_on(crate::vfx_updater::pipeline::step_extract_mod_assets(Path::new(""), &var("RX_PAKS").to_string_lossy(), &utoc.to_string_lossy(), &folder.to_string_lossy(), Some(rels), &crate::vfx_updater::progress::NoOpProgressSink)).unwrap();
    decode(rt, &var("RX_USMAP").to_string_lossy(), &folder, ask, &dir.join("json"));
}

/// These files of the mod as it is, decoded by the tool with the mappings of the build they were made for, into `dir`/was and that build.
fn before(rt: &tokio::runtime::Runtime, lib: &Library, source: &Path, rels: &[String], ask: &[(String, u64)], dir: &Path) {
    if ask.is_empty() {
        return;
    }
    let folder = dir.join("was_extract");
    rt.block_on(crate::vfx_updater::pipeline::step_extract_mod_assets(Path::new(""), &var("RX_PAKS").to_string_lossy(), &source.to_string_lossy(), &folder.to_string_lossy(), Some(rels.to_vec()), &crate::vfx_updater::progress::NoOpProgressSink)).unwrap();
    for b in ask.iter().map(|a| a.1).collect::<BTreeSet<_>>() {
        let usmap = &lib.older.iter().find(|(_, p)| build(p) == Some(b)).unwrap().1;
        decode(rt, &usmap.to_string_lossy(), &folder, &ask.iter().filter(|a| a.1 == b).map(|a| a.0.clone()).collect::<Vec<_>>(), &dir.join(format!("was{b}")));
    }
}

/// What to make of a file the tool fails, or keeps, and that is told otherwise here. `lost`: a value the rewrite does not have as the mod's own file has it.
fn doubt(mine: &str, tool: &str, lost: Option<&str>) -> String {
    match lost {
        _ if mine != "rewritten" => format!("DIFFERENT: {mine} where the tool has {tool}"),
        Some(d) => format!("DIFFERENT: rewritten with other values than the mod's, where the tool has {tool}: {}", d.chars().take(300).collect::<String>()),
        None => format!("better here, rewritten with every value kept where the tool has {tool}"),
    }
}

#[test]
fn a_file_the_tool_fails_is_better_here_only_with_every_value_kept() {
    let dir = tempfile::tempdir().unwrap();
    let file = |name: &str, life: i32| {
        let p = dir.path().join(name);
        std::fs::write(&p, serde_json::json!({ "NameMap": [], "Exports": [{ "Data": [{ "Name": "Life", "Value": life }] }] }).to_string()).unwrap();
        p
    };
    let (was, same, off) = (file("was", 7), file("same", 7), file("off", 8));
    let ask = |mine: &str, now: &Path| doubt(mine, "fails: reads back with other values", differs(now, &was).as_deref());
    assert!(ask("rewritten", &off).starts_with("DIFFERENT") && ask("rewritten", &same).starts_with("better here"));
    assert!(ask("same", &same).starts_with("DIFFERENT"), "one kept here is none the tool found moved");
    assert!(ask("rewritten", &dir.path().join("none")).starts_with("DIFFERENT"), "nothing to compare is no proof");
}

/// The two readings of one file, with what only says where things lie in it left out.
fn differs(mine: &Path, theirs: &Path) -> Option<String> {
    use serde_json::Value;
    let read = |p: &Path| -> Option<(Value, BTreeSet<String>)> {
        let mut j = crate::xtra_niagara::read_json(p).ok()?;
        let o = j.as_object_mut()?;
        for k in ["NamesReferencedFromExportDataCount", "SoftObjectPathsOffset", "Generations", "OtherAssetsFailedToAccess", "DataResourceOffset"] {
            o.remove(k);
        }
        for e in o.get_mut("Exports")?.as_array_mut()? {
            for k in ["SerialOffset", "SerialSize", "ScriptSerializationStartOffset", "ScriptSerializationEndOffset"] {
                e.as_object_mut()?.remove(k);
            }
        }
        let names = o.remove("NameMap").and_then(|n| serde_json::from_value(n).ok())?;
        bare(&mut j);
        Some((j, names))
    };
    fn bare(v: &mut Value) {
        match v {
            Value::Object(m) => {
                m.remove("OriginalStructHeader");
                m.remove("OriginalUnversionedHeader");
                m.values_mut().for_each(bare);
            }
            Value::Array(a) => a.iter_mut().for_each(bare),
            _ => {}
        }
    }
    let (Some((a, na)), Some((b, nb))) = (read(mine), read(theirs)) else { return Some(format!("unread: mine {} the tool's {}", mine.exists(), theirs.exists())) };
    // a numbered name is held whole or as its base and number, and a base nothing uses may stay listed
    let split = |whole: &str, base: &str| whole.strip_prefix(base).and_then(|n| n.strip_prefix('_')).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    let known = |n: &str, all: &BTreeSet<String>| n == "Export" || all.iter().any(|b| split(n, b) || split(b, n));
    if let Some(n) = na.symmetric_difference(&nb).find(|n| !known(n, if na.contains(*n) { &nb } else { &na })) {
        return Some(format!("a name only one has, {n}"));
    }
    crate::xtra_zen_write::tests::first_difference(&a, &b, "")
}

/// What each mod has that differs from the tool's on purpose.
type Proven = BTreeMap<String, BTreeSet<String>>;

/// A new one is a change to look at, never one more that passes by the rule it was found by.
fn is_the_list(var: &str, found: &Proven) {
    println!("{var}: {}", serde_json::to_string_pretty(found).unwrap());
    let list: Proven = serde_json::from_slice(&std::fs::read(std::env::var(var).expect(var)).unwrap()).unwrap();
    assert_eq!(*found, list, "not the files listed in {var}");
}

/// The row properties of a merged table that the tool's merge left out, taken out of it, and how many of them the mod's own table has otherwise.
fn filled(mine: &mut serde_json::Value, tool: &serde_json::Value, own: &serde_json::Value) -> (BTreeSet<String>, usize) {
    use serde_json::Value;
    fn data(v: &Value) -> Option<&Vec<Value>> {
        v["Exports"].as_array()?.iter().find_map(|e| e["Table"]["Data"].as_array())
    }
    fn has<'a>(all: &'a [Value], name: &Value) -> Option<&'a Value> {
        all.iter().find(|x| x["Name"] == *name)
    }
    let (mut out, mut off) = (BTreeSet::new(), 0);
    let (Some(tool), Some(own)) = (data(tool), data(own)) else { return (out, off) };
    for row in mine["Exports"].as_array_mut().into_iter().flatten().filter_map(|e| e["Table"]["Data"].as_array_mut()).flatten() {
        let name = row["Name"].clone();
        let Some(theirs) = has(tool, &name).and_then(|r| r["Value"].as_array()) else { continue };
        let mods = has(own, &name).and_then(|r| r["Value"].as_array());
        row["Value"].as_array_mut().unwrap().retain(|p| {
            if has(theirs, &p["Name"]).is_some() {
                return true;
            }
            off += usize::from(mods.and_then(|m| has(m, &p["Name"])) != Some(p));
            out.insert(format!("{} {}", name.as_str().unwrap_or("?"), p["Name"].as_str().unwrap_or("?")));
            false
        });
    }
    (out, off)
}

#[test]
fn only_what_the_tool_left_out_of_a_row_is_taken_out_and_held_against_the_mods() {
    let table = |props: serde_json::Value| serde_json::json!({ "Exports": [{ "Table": { "Data": [{ "Name": "A", "Value": props }] } }] });
    let of = |n: &str, v: i32| serde_json::json!({ "Name": n, "Value": v });
    let (tool, own) = (table(serde_json::json!([of("Life", 1)])), table(serde_json::json!([of("Gain", 2), of("Life", 1)])));
    let mut mine = own.clone();
    assert_eq!(filled(&mut mine, &tool, &own), (["A Gain".to_string()].into(), 0));
    assert_eq!(mine, tool);
    assert_eq!(filled(&mut table(serde_json::json!([of("Gain", 3), of("Life", 1)])), &tool, &own).1, 1, "a value the mod does not have");
}

/// Every file told here as UAssetTool's layout step told it, and every rewrite read by the tool as it reads its own.
#[test]
#[ignore = "needs a_record_of_layouts's answers and UAssetTool (RX_MODS, RX_PAKS, RX_USMAP, RX_TOLD, RX_FLOOR as same,rewritten,failed)"]
fn the_layout_step_tells_what_the_tool_route_tells() {
    let lib = Library::open();
    let told = var("RX_TOLD");
    let updated = crate::xtra_broken::game_containers(&var("RX_PAKS")).iter().map(|c| c.2).max().unwrap_or(0);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let mut tally: BTreeMap<String, (usize, BTreeSet<String>, String)> = BTreeMap::new();
    // of the files the tool rewrote or failed: what was told of each class here
    let mut moves: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
    let mut better: Proven = BTreeMap::new();
    for source in sources() {
        let name = stem(&source);
        let Some(said) = std::fs::read(told.join(format!("{name}.json"))).ok().map(|b| serde_json::from_slice::<serde_json::Value>(&b).unwrap()) else { continue };
        let list = |k: &str| serde_json::from_value::<Vec<String>>(said["layout"][k].clone()).unwrap_or_default();
        let asked: Vec<String> = serde_json::from_value(said["asked"].clone()).unwrap();
        let why: HashMap<String, String> = list("failed").into_iter().zip(list("why")).map(|(f, w)| (f, w.split_once(": ").map_or(w.clone(), |x| x.1.to_string()))).collect();
        let (moved, unread, untold): (BTreeSet<String>, BTreeSet<String>, BTreeSet<String>) = (list("files").into_iter().collect(), list("unread").into_iter().collect(), list("untold").into_iter().collect());
        let made = made(&source);
        let mut note = |k: String, at: &str| {
            let e = tally.entry(k).or_insert_with(|| (0, BTreeSet::new(), format!("{name}: {at}")));
            e.0 += 1;
            e.1.insert(name.clone());
        };
        if let Some(e) = said["layout"]["error"].as_str() {
            note(format!("not compared, the tool route stopped: {e}"), "");
            continue;
        }
        let c = Container::open(&source, &lib.key).unwrap();
        let entries: HashMap<String, u32> = c.files().unwrap_or_default().into_iter().map(|f| (written_rel(&f.raw).trim_end_matches(".uasset").to_string(), f.entry)).collect();
        let held: Vec<(&String, Vec<u8>)> = asked.iter().filter_map(|r| Some((r, c.read_entry(*entries.get(r)?, &lib.key)?))).collect();
        let mut moving = |r: &String, mine: &str| {
            let b = held.iter().find(|h| h.0 == r).map(|h| &h.1).filter(|_| why.contains_key(r) || moved.contains(r));
            if let Some(p) = b.and_then(|b| Pkg::head(b)) {
                let class = format!("{}{}", class(&p, &lib.scripts).unwrap_or("?"), if p.tagged() { ", values that name themselves" } else { "" });
                *moves.entry(class).or_default().entry(mine.into()).or_default() += 1;
            }
        };
        let (mut files, mut at) = (Vec::new(), Vec::new());
        for (r, b) in &held {
            match File::new(b, &lib.scripts) {
                Ok(f) => { files.push(f); at.push(*r) }
                Err(e) => { note(format!("declined: {e}"), r); moving(r, "declined") }
            }
        }
        let (mut native, mut built, mut doubted) = (HashMap::new(), HashMap::new(), Vec::new());
        for (r, t) in at.into_iter().zip(lib.told(&files, made, updated)) {
            let tool = if let Some(w) = why.get(r) { format!("fails: {w}") } else if moved.contains(r) { "rewritten".into() } else if unread.contains(r) || untold.contains(r) { "unread".into() } else { "same".into() };
            let mine = match t {
                Err(e) => { note(format!("declined: {}", e.split(" (").next().unwrap_or_default()), r); moving(r, "declined"); continue }
                Ok(Told::Same) => "same".into(),
                Ok(Told::Unread) => { note(format!("declined: in no layout, where the tool has {}", tool.split(':').next().unwrap()), r); moving(r, "declined"); continue }
                Ok(Told::Failed(w)) => format!("fails: {w}"),
                Ok(Told::Moved(b, of)) => { native.insert(r.clone(), b); built.insert(r.clone(), of.unwrap()); "rewritten".to_string() }
            };
            moving(r, mine.split(':').next().unwrap_or_default());
            if (tool == "fails: reads back with other values" && !mine.starts_with("fails")) || (mine == "rewritten" && tool != mine) {
                doubted.push((r.clone(), mine, tool));
                continue;
            }
            note(if mine == tool { format!("told alike, {mine}") } else { format!("DIFFERENT: {mine} where the tool has {tool}") }, r);
        }
        let both: Vec<String> = native.keys().filter(|r| moved.contains(*r)).cloned().collect();
        if both.is_empty() && doubted.is_empty() {
            continue;
        }
        let dir = told.join("work");
        let ask: Vec<String> = both.iter().chain(doubted.iter().map(|d| &d.0)).cloned().collect();
        let rels: Vec<String> = serde_json::from_value(said["rels"].clone()).unwrap();
        reread(&rt, &lib, &source, native, rels.clone(), &ask, &dir);
        // a rewrite only made here is right when the tool reads the same values in it today as it read in the mod's own by that one's mappings
        before(&rt, &lib, &source, &rels, &doubted.iter().filter_map(|d| Some((d.0.clone(), *built.get(&d.0)?))).collect::<Vec<_>>(), &dir);
        for (r, mine, tool) in &doubted {
            let at = |d: &str| dir.join(d).join(format!("{r}.json"));
            let lost = built.get(r).and_then(|b| differs(&at("json"), &at(&format!("was{b}"))));
            let k = doubt(mine, tool, lost.as_deref());
            println!("  {k}: {name}: {r}");
            note(k, r);
        }
        let json = |d: &Path, r: &str| d.join(format!("{r}.json"));
        let off: Vec<(&String, Option<String>)> = both.iter().map(|r| (r, differs(&json(&dir.join("json"), r), &json(&told.join(&name), r)))).collect();
        let others: Vec<(String, u64)> = off.iter().filter(|(_, d)| d.is_some()).map(|(r, _)| ((*r).clone(), built[*r])).collect();
        before(&rt, &lib, &source, &rels, &others, &dir);
        for (r, d) in off {
            note(match d {
                None => "values alike".into(),
                Some(d) => match differs(&json(&dir.join("json"), r), &json(&dir.join(format!("was{}", built[r])), r)) {
                    None => { better.entry(name.clone()).or_default().insert(r.clone()); "better here, every value kept where the tool's rewrite has others".into() }
                    Some(w) => format!("DIFFERENT values: {}, and from the mod's own: {}", d.chars().take(300).collect::<String>(), w.chars().take(300).collect::<String>()),
                },
            }, r);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
    for (k, (n, m, at)) in &tally {
        println!("{n:6} in {:3} mods: {k}, as {at}", m.len());
    }
    println!("files the tool rewrote or failed, by class and what is told here:");
    moves.iter().for_each(|(c, t)| println!("  {c}: {t:?}"));
    let count = |p: &str| tally.iter().filter(|(k, _)| k.starts_with(p)).map(|(_, v)| v.0).sum::<usize>();
    assert_eq!(count("DIFFERENT"), 0);
    is_the_list("RX_BETTER", &better);
    let floor: Vec<usize> = std::env::var("RX_FLOOR").expect("RX_FLOOR").split(',').map(|n| n.parse().unwrap()).collect();
    // what the tool fails counts whether it is left here too or rewritten with proof
    let fails: usize = tally.iter().filter(|(k, _)| !k.starts_with("declined") && k.contains("fails")).map(|(_, v)| v.0).sum();
    assert!(count("told alike, same") >= floor[0] && count("values alike") >= floor[1] && fails >= floor[2], "too few to prove anything");
    if let Ok(want) = std::env::var("RX_MOVED") {
        let proven: Vec<usize> = moves.values().map(|t| t.iter().filter(|(k, _)| *k != "declined").map(|(_, n)| n).sum()).filter(|n| *n > 0).collect();
        let (files, classes) = want.split_once(',').map(|(f, c)| (f.parse::<usize>().unwrap(), c.parse::<usize>().unwrap())).expect("RX_MOVED as files,classes");
        assert!(proven.iter().sum::<usize>() >= files && proven.len() >= classes, "too few moved files: {proven:?}");
    }
}

/// Every table of a mod the game has too, by its path without .uasset.
fn tables(lib: &Library, c: &Container) -> BTreeMap<String, Vec<u8>> {
    c.files().unwrap_or_default().into_iter().filter_map(|f| {
        let (rel, b) = (written_rel(&f.raw), c.read_entry(f.entry, &lib.key)?);
        let class = class(&Pkg::head(&b)?, &lib.scripts)?.to_string();
        (after(&rel, &class, lib.stock.has(&game_rel(&rel))) == crate::xtra_update_types::After::Table).then(|| (rel.trim_end_matches(".uasset").to_string(), b))
    }).collect()
}

/// Once per library: each mod's tables merged onto the game's by the tool route, whether or not the update would find them old.
#[test]
#[ignore = "runs UAssetTool over a mods folder (RX_MODS, RX_PAKS, RX_USMAP, RX_TOLD)"]
fn a_record_of_tables() {
    let lib = Library::open();
    let (told, paks, usmap) = (var("RX_TOLD").join("tables"), var("RX_PAKS").to_string_lossy().to_string(), var("RX_USMAP").to_string_lossy().to_string());
    std::fs::create_dir_all(&told).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let quiet = crate::vfx_updater::progress::NoOpProgressSink;
    for source in sources() {
        let (name, dir) = (stem(&source), told.join("work"));
        let files: Vec<String> = Container::open(&source, &lib.key).map(|c| tables(&lib, &c).into_keys().collect()).unwrap_or_default();
        if files.is_empty() || told.join(format!("{name}.json")).exists() {
            continue;
        }
        let _ = std::fs::remove_dir_all(&dir);
        let (folder, out) = (dir.join("mod_extract").to_string_lossy().to_string(), dir.join("out"));
        let rels = files.iter().map(|f| format!("{f}.uasset")).collect();
        rt.block_on(crate::vfx_updater::pipeline::step_extract_mod_assets(Path::new(""), &paks, &source.to_string_lossy(), &folder, Some(rels), &quiet)).unwrap();
        let merged = serde_json::to_value(rt.block_on(crate::xtra_tables::merge_tables(&paks, &usmap, &folder, &files, &out.to_string_lossy(), &dir.to_string_lossy(), &quiet)).unwrap()).unwrap();
        let done: Vec<String> = files.iter().filter(|f| out.join(format!("{f}.uasset")).is_file()).cloned().collect();
        decode(&rt, &usmap, &out, &done, &told.join(&name));
        println!("{name}: {merged}");
        std::fs::write(told.join(format!("{name}.json")), serde_json::to_vec(&merged).unwrap()).unwrap();
    }
    let _ = std::fs::remove_dir_all(told.join("work"));
}

/// Every table merged here against the tool route's: the same counts and the same values when the tool decodes both, but for what the game's rows leave at its default, which is the mod's here and on the list.
#[test]
#[ignore = "needs a_record_of_tables's answers and UAssetTool (RX_MODS, RX_PAKS, RX_USMAP, RX_TOLD, RX_TABLES as texts,rows, RX_FILLED)"]
fn tables_merge_as_the_tool_route_merges_them() {
    let lib = Library::open();
    let told = var("RX_TOLD").join("tables");
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (mut tally, mut alike) = (BTreeMap::<String, (usize, String)>::new(), [0, 0]);
    let mut listed: Proven = BTreeMap::new();
    for source in sources() {
        let name = stem(&source);
        let Ok(said) = std::fs::read(told.join(format!("{name}.json"))) else { continue };
        let said: Vec<serde_json::Value> = serde_json::from_slice(&said).unwrap();
        let mine = tables(&lib, &Container::open(&source, &lib.key).unwrap());
        let mut native = HashMap::new();
        // how many more each carried and kept than the tool said
        let mut more: HashMap<String, (usize, usize)> = HashMap::new();
        let mut note = |k: String, at: &str| tally.entry(k).or_insert_with(|| (0, format!("{name}: {at}"))).0 += 1;
        let mut texts = BTreeSet::new();
        for (f, b) in &mine {
            let tool = said.iter().find(|m| m["file"] == f.as_str()).unwrap();
            let game = lib.stock.package(&game_rel(&format!("{f}.uasset")), &lib.key).unwrap();
            if class(&Pkg::head(b).unwrap(), &lib.scripts).is_some_and(|c| c.eq_ignore_ascii_case("StringTable")) {
                texts.insert(f.clone());
            }
            match crate::xtra_update_tables::merge(b, &game, &lib.now) {
                Err(e) => note(format!("declined: {e}, where the tool says {}", tool["error"]), f),
                Ok(m) if !tool["error"].is_null() => note(format!("DIFFERENT: merged ({} carried) where the tool fails: {}", m.carried, tool["error"]), f),
                Ok(m) if m.added as u64 != tool["added"] || [(m.carried, "carried"), (m.kept, "kept")].iter().any(|(n, k)| (*n as u64) < tool[*k].as_u64().unwrap()) => note(format!("DIFFERENT: {} carried, {} added, {} kept where the tool has {tool}", m.carried, m.added, m.kept), f),
                Ok(m) => {
                    let over = |n: usize, k: &str| n - tool[k].as_u64().unwrap() as usize;
                    more.insert(f.clone(), (over(m.carried, "carried"), over(m.kept, "kept")));
                    native.insert(f.clone(), m.bytes);
                }
            }
        }
        if native.is_empty() {
            continue;
        }
        let (dir, ask) = (told.join("work"), native.keys().cloned().collect::<Vec<_>>());
        reread(&rt, &lib, &source, native, ask.iter().map(|f| format!("{f}.uasset")).collect(), &ask, &dir);
        let filling: Vec<String> = ask.iter().filter(|f| more[*f].0 > 0).cloned().collect();
        if !filling.is_empty() {
            let own = dir.join("own");
            rt.block_on(crate::vfx_updater::pipeline::step_extract_mod_assets(Path::new(""), &var("RX_PAKS").to_string_lossy(), &source.to_string_lossy(), &own.to_string_lossy(), Some(filling.iter().map(|f| format!("{f}.uasset")).collect()), &crate::vfx_updater::progress::NoOpProgressSink)).unwrap();
            decode(&rt, &var("RX_USMAP").to_string_lossy(), &own, &filling, &dir.join("own-json"));
        }
        for f in &ask {
            let (carried, kept) = more[f];
            if kept > 0 {
                note(format!("{kept} more objects told as left the game's"), f);
            }
            if carried > 0 {
                let at = |d: &Path| d.join(format!("{f}.json"));
                let read = |d: &Path| crate::xtra_niagara::read_json(&at(d)).unwrap();
                let mut mine = read(&dir.join("json"));
                let (rows, off) = filled(&mut mine, &read(&told.join(&name)), &read(&dir.join("own-json")));
                if off > 0 || rows.len() != carried {
                    note(format!("DIFFERENT: {carried} more carried, {} found, {off} not as the mod has them", rows.len()), f);
                }
                std::fs::write(at(&dir.join("json")), serde_json::to_vec(&mine).unwrap()).unwrap();
                listed.entry(name.clone()).or_default().extend(rows.iter().map(|r| format!("{f}: {r}")));
            }
            match differs(&dir.join("json").join(format!("{f}.json")), &told.join(&name).join(format!("{f}.json"))) {
                Some(d) => note(format!("DIFFERENT values: {}", d.chars().take(300).collect::<String>()), f),
                None => { alike[usize::from(!texts.contains(f))] += 1; note("merged alike".into(), f) }
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
    tally.iter().for_each(|(k, (n, at))| println!("{n:6}: {k}, as {at}"));
    println!("merged alike: {} of texts, {} of rows", alike[0], alike[1]);
    is_the_list("RX_FILLED", &listed);
    assert!(!tally.keys().any(|k| k.starts_with("DIFFERENT")));
    let floor: Vec<usize> = std::env::var("RX_TABLES").expect("RX_TABLES").split(',').map(|n| n.parse().unwrap()).collect();
    assert!(alike[0] >= floor[0] && alike[1] >= floor[1], "too few to prove anything");
}

/// Every file of a mod whose edits go onto the game's copy and that is no material, by its path without .uasset.
fn carried(lib: &Library, c: &Container) -> BTreeMap<String, Vec<u8>> {
    c.files().unwrap_or_default().into_iter().filter_map(|f| {
        let (rel, b) = (written_rel(&f.raw), c.read_entry(f.entry, &lib.key)?);
        // UAssetTool names a file by its first object of another package's class, a widget often by a slot of its panel
        let p = Pkg::head(&b)?;
        let first = p.exports.iter().find(|e| !matches!(e.class, crate::xtra_asset_read::Target::Export(_)))?;
        let class = p.name_of(first.class, &lib.now.schema)?.into_owned();
        (crate::xtra_vfx::kind_of(&class) == "blueprint" && lib.stock.has(&game_rel(&rel))).then(|| (rel.trim_end_matches(".uasset").to_string(), b))
    }).collect()
}

/// Every color there is a place for, so more is compared than the updater asks for.
fn every() -> crate::xtra_carry::Filter {
    serde_json::from_value(serde_json::json!({ "includes": [""], "excludes": [] })).unwrap()
}

/// Once per library: each mod's Blueprints carried onto the game's by the tool route.
#[test]
#[ignore = "runs UAssetTool over a mods folder (RX_MODS, RX_PAKS, RX_USMAP, RX_TOLD)"]
fn a_record_of_carries() {
    let lib = Library::open();
    let (told, paks, usmap) = (var("RX_TOLD").join("carry"), var("RX_PAKS").to_string_lossy().to_string(), var("RX_USMAP").to_string_lossy().to_string());
    std::fs::create_dir_all(&told).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let quiet = crate::vfx_updater::progress::NoOpProgressSink;
    for source in sources() {
        let (name, dir) = (stem(&source), told.join("work"));
        let files: Vec<String> = Container::open(&source, &lib.key).map(|c| carried(&lib, &c).into_keys().collect()).unwrap_or_default();
        if files.is_empty() || told.join(format!("{name}.json")).exists() {
            continue;
        }
        let _ = std::fs::remove_dir_all(&dir);
        let (folder, mine) = (dir.join("mod_extract"), dir.join("mine"));
        let rels = files.iter().map(|f| format!("{f}.uasset")).collect();
        rt.block_on(crate::vfx_updater::pipeline::step_extract_mod_assets(Path::new(""), &paks, &source.to_string_lossy(), &folder.to_string_lossy(), Some(rels), &quiet)).unwrap();
        decode(&rt, &usmap, &folder, &files, &mine);
        let game = rt.block_on(crate::xtra_mi_layout::game_copies(&paks, &usmap, &files, &dir, false)).unwrap();
        let mut said = serde_json::Map::new();
        for f in &files {
            let read = |d: &Path| crate::xtra_niagara::read_json(&d.join(format!("{f}.json")));
            let (Ok(m), Ok(mut g)) = (read(&mine), read(&game)) else { continue };
            said.insert(f.clone(), match crate::xtra_carry::carry_onto(f, &m, &mut g, &every()) {
                Ok(c) => {
                    if matches!(&c, crate::xtra_carry::Carried::Done { changed, .. } if !changed.is_empty()) {
                        let to = told.join("want").join(&name).join(format!("{f}.json"));
                        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
                        std::fs::write(&to, serde_json::to_vec(&g).unwrap()).unwrap();
                        one_way(&to);
                    }
                    serde_json::to_value(&c).unwrap()
                }
                Err(e) => serde_json::json!({ "error": e }),
            });
        }
        println!("{name}: {} files", files.len());
        std::fs::write(told.join(format!("{name}.json")), serde_json::to_vec(&said).unwrap()).unwrap();
    }
    let _ = std::fs::remove_dir_all(told.join("work"));
}

/// Every number in this file written as a fraction: the carry writes 1 and +0 where the tool writes 1.0 and 0.0.
fn one_way(at: &Path) {
    // by its text: reading a fraction and writing it again can change its last digit
    let part = regex_lite::Regex::new(r#""(?:[^"\\]|\\.)*"|-?\d[\d.eE+-]*"#).unwrap();
    let text = std::fs::read_to_string(at).unwrap();
    let text = part.replace_all(&text, |c: &regex_lite::Captures| match &c[0] {
        "\"+0\"" => "0.0".to_string(),
        n if n.starts_with('"') || n.contains(['.', 'e', 'E']) => n.to_string(),
        n => format!("{n}.0"),
    });
    std::fs::write(at, text.as_bytes()).unwrap();
}

/// Every Blueprint decided here as the tool route's carry decides it.
#[test]
#[ignore = "needs a_record_of_carries's answers (RX_MODS, RX_PAKS, RX_USMAP, RX_TOLD, RX_CARRIES as unchanged,kept)"]
fn blueprints_are_carried_as_the_tool_route_carries_them() {
    let lib = Library::open();
    let told = var("RX_TOLD").join("carry");
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (mut tally, mut alike) = (BTreeMap::<String, (usize, String)>::new(), [0; 2]);
    for source in sources() {
        let name = stem(&source);
        let files = carried(&lib, &Container::open(&source, &lib.key).unwrap());
        if files.is_empty() {
            continue;
        }
        let said: serde_json::Value = serde_json::from_slice(&std::fs::read(told.join(format!("{name}.json"))).unwrap_or_else(|_| panic!("no record of {name}"))).unwrap();
        let mut note = |k: String, at: &str| tally.entry(k).or_insert_with(|| (0, format!("{name}: {at}"))).0 += 1;
        let (mut native, mut rels) = (HashMap::new(), Vec::new());
        for (f, b) in &files {
            let game = lib.stock.package(&game_rel(&format!("{f}.uasset")), &lib.key).unwrap();
            // the packages come in another order, which only a report's sentence shows
            let sorted = |mut v: serde_json::Value| {
                if let Some(e) = v["extra"].as_array_mut() {
                    e.sort_by_key(|e| e.to_string());
                }
                v
            };
            match crate::xtra_update_carry::carry(f, b, &game, &lib.now, &every()) {
                Err(e) => note(format!("declined: {}", e.split(" (").next().unwrap_or_default()), f),
                Ok((c, bytes)) => {
                    if let Some(b) = bytes {
                        native.insert(f.clone(), b);
                        rels.push(format!("{f}.uasset"));
                    }
                    let (mine, tool) = (sorted(serde_json::to_value(&c).unwrap()), sorted(said[f].clone()));
                    let kept = mine["kind"] == "swapped";
                    if mine == tool {
                        alike[usize::from(kept)] += 1;
                    }
                    note(if mine != tool { format!("DIFFERENT: {mine} where the tool has {tool}") } else if kept { "the mod's own stays".into() } else if native.contains_key(f) { "colors written".into() } else { "nothing to carry".into() }, f);
                }
            }
        }
        if native.is_empty() {
            continue;
        }
        // the files as written here, read back by the tool, against the JSON it would write
        let (dir, ask) = (told.join("work"), native.keys().cloned().collect::<Vec<_>>());
        reread(&rt, &lib, &source, native, rels, &ask, &dir);
        for f in &ask {
            one_way(&dir.join("json").join(format!("{f}.json")));
            note(match differs(&dir.join("json").join(format!("{f}.json")), &told.join("want").join(&name).join(format!("{f}.json"))) {
                None => "written alike".into(),
                Some(d) => format!("DIFFERENT values: {}", d.chars().take(300).collect::<String>()),
            }, f);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
    tally.iter().for_each(|(k, (n, at))| println!("{n:6}: {k}, as {at}"));
    assert!(!tally.keys().any(|k| k.starts_with("DIFFERENT")));
    let floor: Vec<usize> = std::env::var("RX_CARRIES").expect("RX_CARRIES").split(',').map(|n| n.parse().unwrap()).collect();
    assert!(alike.iter().zip(&floor).all(|(n, f)| n >= f), "too few to prove anything: {alike:?}");
}

/// The game's Blueprints stand in for mods', which have no color. A few at a time, since the tool never comes back from some.
#[test]
#[ignore = "runs UAssetTool over some of the game's files (RX_PAKS, RX_USMAP, RX_TOLD)"]
fn a_record_of_colors() {
    let lib = Library::open();
    let mut named = Vec::new();
    for c in lib.stock.containers() {
        for f in c.files().unwrap_or_default().into_iter().filter(|f| f.raw.ends_with(".uasset") && crate::xtra_zen::name_hash(&f.raw) % 8 == 0) {
            let Some(b) = c.read_entry(f.entry, &lib.key) else { continue };
            let Some(p) = Pkg::head(&b).filter(|p| class(p, &lib.scripts).is_some_and(|c| crate::xtra_vfx::kind_of(c) == "blueprint")) else { continue };
            if p.names.iter().any(|n| crate::xtra_carry::COLOR_NAMES.contains(&&**n)) {
                named.push(written_rel(&f.raw).trim_end_matches(".uasset").to_string());
            }
        }
    }
    named.sort_by_key(|r| crate::xtra_zen::name_hash(r));
    named.dedup();
    println!("{} Blueprints list a color property", named.len());
    let rt = tokio::runtime::Runtime::new().unwrap();
    for (n, ask) in named.chunks(8).take(12).enumerate() {
        let dir = var("RX_TOLD").join("colors").join(n.to_string());
        if dir.exists() {
            continue;
        }
        std::fs::create_dir_all(&dir).unwrap();
        let done = rt.block_on(crate::xtra_mi_layout::game_copies(&var("RX_PAKS").to_string_lossy(), &var("RX_USMAP").to_string_lossy(), ask, &dir, false));
        println!("{n}: {done:?}");
    }
}

/// A Blueprint called plain here has no color in the tool's reading.
#[test]
#[ignore = "needs a_record_of_colors's answers (RX_PAKS, RX_USMAP, RX_TOLD, RX_COLORS as colored,plain)"]
fn blueprints_with_a_color_are_never_called_plain() {
    let lib = Library::open();
    // with a color and found, with none and found plain, called colored for nothing, declined
    let (mut n, mut wrong) = ([0; 4], Vec::new());
    for dir in std::fs::read_dir(var("RX_TOLD").join("colors")).unwrap().flatten().map(|e| e.path().join("game_json")) {
        let mut dirs = vec![dir.clone()];
        while let Some(d) = dirs.pop() {
            for p in std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()) {
                if p.is_dir() {
                    dirs.push(p);
                    continue;
                }
                let rel = p.strip_prefix(&dir).unwrap().to_string_lossy().replace('\\', "/");
                let (Ok(j), Some(b)) = (crate::xtra_niagara::read_json(&p), lib.stock.package(&game_rel(&rel.replace(".json", ".uasset")), &lib.key)) else { continue };
                let has = crate::xtra_carry::color_count(&j, &every()) > 0;
                match Pkg::read(&b).ok_or("no header".to_string()).and_then(|p| crate::xtra_update_carry::color(&p, &lib.now, &every())) {
                    Ok(None) if has => wrong.push(rel),
                    Ok(None) => n[1] += 1,
                    Ok(Some(_)) => n[if has { 0 } else { 2 }] += 1,
                    Err(_) => n[3] += 1,
                }
            }
        }
    }
    println!("{} with a color, {} plain, {} called colored for nothing, {} declined", n[0], n[1], n[2], n[3]);
    assert!(wrong.is_empty(), "{wrong:?}");
    let floor: Vec<usize> = std::env::var("RX_COLORS").expect("RX_COLORS").split(',').map(|n| n.parse().unwrap()).collect();
    assert!(n[0] >= floor[0] && n[1] >= floor[1], "too few to prove anything");
}

/// What each file of a library comes to (xtra_update_file.rs), and every animation Blueprint against the updater's own rule for them.
#[test]
#[ignore = "reads a mods folder and the game's containers (RX_MODS, RX_PAKS, RX_USMAP, RX_REBUILT: how many animation Blueprints are left out at least)"]
fn every_file_comes_to_what_the_updater_makes_of_it() {
    use crate::xtra_update_file::{finish, Finish};
    let lib = Library::open();
    let paks = var("RX_PAKS").to_string_lossy().to_string();
    let updated = crate::xtra_broken::game_containers(&var("RX_PAKS")).iter().map(|c| c.2).max().unwrap_or(0);
    let (mut tally, mut rebuilt) = (BTreeMap::<(String, String), (usize, String)>::new(), 0);
    for r in rests() {
        let c = Container::open(&r.source, &lib.key).unwrap();
        let held: Vec<(String, Vec<u8>)> = c.files().unwrap_or_default().into_iter().filter(|f| r.rels.contains(&written_rel(&f.raw).to_string())).filter_map(|f| Some((written_rel(&f.raw).to_string(), c.read_entry(f.entry, &lib.key)?))).collect();
        let old: BTreeSet<String> = crate::xtra_vfx::stale(&r.source.to_string_lossy(), &paks, &r.rels).unwrap().into_iter().collect();
        let mut note = |class: &str, k: String, at: &str| tally.entry((class.into(), k)).or_insert_with(|| (0, format!("{}: {at}", r.name))).0 += 1;
        let (mut files, mut at) = (Vec::new(), Vec::new());
        for (rel, b) in &held {
            let class = Pkg::head(b).and_then(|p| class(&p, &lib.scripts).map(String::from)).unwrap_or_else(|| "?".into());
            match File::new(b, &lib.scripts) {
                Ok(f) => { files.push(f); at.push((rel, class, b)) }
                Err(e) => note(&class, format!("declined: {e}"), rel),
            }
        }
        for ((rel, class, b), t) in at.into_iter().zip(lib.told(&files, r.made, updated)) {
            let game = lib.stock.package(&game_rel(rel), &lib.key);
            let out = t.and_then(|t| finish(rel, &class, b, t, game.as_deref(), old.contains(rel), &lib.now, &every()));
            let anim = rel.rsplit('/').next().unwrap().to_ascii_lowercase().starts_with("abp_") || class.to_ascii_lowercase().starts_with("animblueprint");
            if let Ok(o) = &out {
                assert_eq!(*o == Finish::Rebuilt, anim && old.contains(rel) && !matches!(o, Finish::Stops(_)), "{}: {rel}: {o:?}", r.name);
                rebuilt += usize::from(*o == Finish::Rebuilt);
            }
            note(&class, match out {
                Err(e) => format!("declined: {}", e.split(" (").next().unwrap_or_default()),
                Ok(Finish::Own { bytes, extra }) => format!("the mod's own{}{}", if bytes.is_some() { ", rewritten" } else { "" }, if extra.is_empty() { "" } else { ", for packages the game's does not use" }),
                Ok(Finish::Game) => "the game's own, with nothing to carry".into(),
                Ok(Finish::Carried { written, .. }) => if written { "the game's own, with the mod's colors" } else { "the mod's own, whose colors have no place in the game's" }.into(),
                Ok(Finish::Rebuilt) => "left out, rebuilt by the game since".into(),
                Ok(Finish::Table(_)) => "merged onto the game's table".into(),
                Ok(Finish::Stops(w)) => format!("stops the update: {w}"),
            }, rel);
        }
    }
    tally.iter().for_each(|((c, k), (n, at))| println!("{n:6} {c}: {k}, as {at}"));
    let floor: usize = std::env::var("RX_REBUILT").expect("RX_REBUILT").parse().unwrap();
    assert!(rebuilt >= floor, "too few to prove anything: {rebuilt}");
}

/// What UAssetTool's extract and pack make of the files that name an object the game no longer has: the same data, and nothing where the object was.
#[test]
#[ignore = "runs UAssetTool over a mods folder (RX_MODS, RX_PAKS, RX_USMAP, RX_TOLD, RX_GONE: how many files at least)"]
fn a_gone_object_comes_out_of_the_tool_as_nothing() {
    use crate::xtra_asset_read::Target;
    let lib = Library::open();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let quiet = crate::vfx_updater::progress::NoOpProgressSink;
    let (mut tally, mut alike) = (BTreeMap::<String, (usize, String)>::new(), 0);
    for source in sources() {
        let c = Container::open(&source, &lib.key).unwrap();
        let held: Vec<(String, Vec<u8>)> = c.files().unwrap_or_default().into_iter().filter(|f| f.raw.ends_with(".uasset")).filter_map(|f| Some((written_rel(&f.raw).to_string(), c.read_entry(f.entry, &lib.key)?))).filter(|(_, b)| Pkg::read(b).is_some_and(|p| !p.lost(&lib.scripts).is_empty())).collect();
        if held.is_empty() {
            continue;
        }
        let (name, dir) = (stem(&source), var("RX_TOLD").join("work"));
        let _ = std::fs::remove_dir_all(&dir);
        let folder = dir.join("mod_extract").to_string_lossy().to_string();
        let rels: Vec<String> = held.iter().map(|h| h.0.clone()).collect();
        rt.block_on(crate::vfx_updater::pipeline::step_extract_mod_assets(Path::new(""), &var("RX_PAKS").to_string_lossy(), &source.to_string_lossy(), &folder, Some(rels), &quiet)).unwrap();
        rt.block_on(crate::vfx_updater::pipeline::step_pack_to_iostore(Path::new(""), &var("RX_USMAP").to_string_lossy(), &folder, &dir.join("packed").to_string_lossy(), None, &quiet)).unwrap();
        let packed = Container::open(&dir.join("packed.utoc"), &lib.key).unwrap();
        let theirs: HashMap<String, Vec<u8>> = packed.files().unwrap().into_iter().filter_map(|f| Some((written_rel(&f.raw).to_string(), packed.read_entry(f.entry, &lib.key)?))).collect();
        for (rel, b) in &held {
            let mut note = |k: String| tally.entry(k).or_insert_with(|| (0, format!("{name}: {rel}"))).0 += 1;
            let Some(t) = theirs.get(rel).and_then(|t| Pkg::read(t)) else { note("DIFFERENT: not in the tool's pack".into()); continue };
            let to = crate::xtra_update_types::pointed(b, &lib.scripts).unwrap();
            if to.is_some() { note("pointed at another module".into()); }
            let mut p = Pkg::read(to.as_deref().unwrap_or(b)).unwrap();
            let gone = lib.scripts.moved(&p.lost(&lib.scripts));
            assert!(gone.values().all(Option::is_none));
            p.point(&gone);
            // where one is gone the tool has an object of a package that does not exist
            let same = |a: Target, b: Target| match (a, b) {
                (Target::Gone(_), Target::Package(i, _)) => t.imported[i] == "/Engine/UnknownPackage",
                // its extract puts the other module's own name in an empty place, and an empty one at the end
                (Target::None, Target::Script(id)) if to.is_some() => lib.scripts.path(id).is_some_and(|p| p.len() == 1),
                _ => p.identity(a) == t.identity(b),
            };
            let bad = if p.exports.len() != t.exports.len() { Some("the exports".to_string()) } else {
                p.exports.iter().zip(&t.exports).find_map(|(a, b)| {
                    if a.name != b.name { return Some(format!("a name, {} and {}", a.name, b.name)) }
                    if !same(a.class, b.class) || !same(a.super_struct, b.super_struct) || !same(a.template, b.template) { return Some(format!("what {} is: {:?} {:?}, {:?} {:?}", a.name, a.class, a.template, b.class, b.template)) }
                    (a.data != b.data).then(|| format!("the data of {}, {} and {} bytes", a.name, a.data.len(), b.data.len()))
                })
            }.or_else(|| (p.imports.len() != t.imports.len() && !(to.is_some() && t.imports.get(p.imports.len()..) == Some(&[Target::None][..]))).then(|| format!("{} imports and {}", p.imports.len(), t.imports.len()))).or_else(|| p.imports.iter().zip(&t.imports).find(|(a, b)| !same(**a, **b)).map(|(a, b)| format!("an import, {} and {}", p.identity(*a), t.identity(*b))));
            alike += usize::from(bad.is_none());
            note(bad.map_or("all alike but for the gone objects".into(), |w| format!("DIFFERENT: {w}")));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
    tally.iter().for_each(|(k, (n, at))| println!("{n:6}: {k}, as {at}"));
    assert!(!tally.keys().any(|k| k.starts_with("DIFFERENT")));
    assert!(alike >= std::env::var("RX_GONE").expect("RX_GONE").parse().unwrap(), "too few to prove anything: {alike}");
}

/// Which builds' mappings, put in today's place, move something in a library's files, and what is told of them: how a pair for the gate is picked.
#[test]
#[ignore = "reads a mods folder and the game's containers (RX_MODS, RX_PAKS, RX_USMAP)"]
fn what_each_build_would_move() {
    let lib = Library::open();
    let rests = rests();
    let held: Vec<Vec<Vec<u8>>> = rests.iter().map(|r| {
        let c = Container::open(&r.source, &lib.key).unwrap();
        c.files().unwrap_or_default().into_iter().filter(|f| r.rels.contains(&written_rel(&f.raw).to_string())).filter_map(|f| c.read_entry(f.entry, &lib.key)).collect()
    }).collect();
    let files: Vec<Vec<File>> = held.iter().map(|h| h.iter().filter_map(|b| File::new(b, &lib.scripts).ok()).collect()).collect();
    for (_, path) in &lib.older {
        let past = Arc::new(Past::new(Layouts::load(&var("RX_USMAP"), &lib.scripts).unwrap(), Arc::new(Layouts::load(path, &lib.scripts).unwrap())));
        let mut rows: BTreeMap<String, BTreeMap<&str, usize>> = BTreeMap::new();
        for all in &files {
            for (f, t) in all.iter().zip(tell(all, past.today(), false, &|n| Ok((n == 0).then(|| past.clone())))) {
                let what = match &t {
                    Ok(Told::Same) => continue,
                    Ok(Told::Moved(..)) => "rewritten",
                    Ok(Told::Failed(_)) => "fails",
                    Ok(Told::Unread) => "unread",
                    Err(_) => "declined",
                };
                *rows.entry(format!("{}{}", class(&f.pkg, &lib.scripts).unwrap_or("?"), if f.pkg.tagged() { " (named)" } else { "" })).or_default().entry(what).or_default() += 1;
            }
        }
        println!("BUILD {:?}: {rows:?}", build(path));
    }
}
/// Every old Niagara system whose values name themselves, left out here for the reason the tool route gives.
#[test]
#[ignore = "runs UAssetTool over a mods folder (RX_MODS, RX_PAKS, RX_USMAP, RX_TOLD)"]
fn a_system_that_names_its_values_is_left_out_as_the_tool_route_leaves_it() {
    let lib = Library::open();
    let (rt, quiet) = (tokio::runtime::Runtime::new().unwrap(), crate::vfx_updater::progress::NoOpProgressSink);
    let (paks, usmap) = (var("RX_PAKS").to_string_lossy().to_string(), var("RX_USMAP").to_string_lossy().to_string());
    let mut told = 0;
    for source in sources() {
        let c = Container::open(&source, &lib.key).unwrap();
        let all: Vec<(String, Vec<u8>)> = c.files().unwrap_or_default().into_iter().filter(|f| f.raw.rsplit('/').next().is_some_and(|n| n.to_ascii_lowercase().starts_with("ns_"))).filter_map(|f| Some((written_rel(&f.raw), c.read_entry(f.entry, &lib.key)?))).collect();
        let files: Vec<_> = all.iter().filter(|(r, b)| Pkg::head(b).is_some_and(|p| p.tagged()) && lib.stock.has(&game_rel(r))).collect();
        if files.is_empty() {
            continue;
        }
        let dir = tempfile::tempdir_in(var("RX_TOLD")).unwrap();
        let (mx, mj) = (dir.path().join("mod_extract"), dir.path().join("mine"));
        let stems: Vec<String> = files.iter().map(|f| f.0.trim_end_matches(".uasset").to_string()).collect();
        rt.block_on(crate::vfx_updater::pipeline::step_extract_mod_assets(Path::new(""), &paks, &source.to_string_lossy(), &mx.to_string_lossy(), Some(files.iter().map(|f| f.0.clone()).collect()), &quiet)).unwrap();
        decode(&rt, &usmap, &mx, &stems, &mj);
        let gj = rt.block_on(crate::xtra_mi_layout::game_copies(&paks, &usmap, &stems, dir.path(), false)).unwrap();
        let gx = dir.path().join("game_in");
        for ((rel, b), at) in files.iter().zip(&stems) {
            let tool = crate::xtra_niagara::refusal([&mx, &mj, &gx, &gj], at);
            let mine = crate::xtra_update_effect::refused(b, &lib.stock.package(&game_rel(rel), &lib.key).unwrap(), &lib.now);
            println!("{}: {rel}: {mine:?} | {tool:?}", stem(&source));
            if let Ok(why) = mine {
                assert_eq!(Some(why), tool);
                told += 1;
            }
        }
    }
    assert!(told > 0, "nothing to compare");
}
