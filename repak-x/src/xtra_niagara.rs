//! repakxtra: the VFX Updater's Niagara step (custom/vfx/pipeline.ts step 7). A game update that renumbers Niagara
//! properties (3962284) leaves a mod's Niagara files cooked in the old layout, and the game can crash on them.
//! UAssetTool reads both builds, each with its own USMAP, but cannot write a Niagara file back faithfully (a round trip
//! drops 3 to 5% of it), so nothing is rebuilt from JSON. The decoded files only show which value tables the mod changed
//! (color curves, float arrays, script parameter bytes), and those exact bytes go into the game's own new file. All else
//! stays byte for byte the game's. A file is carried only when every value the mod changed is found that way: any other
//! stays left out, as before this step existed. On LimeColoredVFX this rebuilt 88 of its 89 Niagara files and curve atlases
//! byte for byte as the hand port made with the modding tools (the other has a GPU script that differs).
//! The mod's files are read with the USMAP of an older build: the newest older one that decodes them in the same shape
//! as the game's file and whose edits can all be carried (rivals-depot keeps every build's).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;
use tauri::Window;

use crate::vfx_updater::models::VfxPipelineProgress;
use crate::vfx_updater::progress::{TauriVfxProgressSink, VfxProgressSink};

pub(crate) const GONE: &str = " is gone from the game's file";

// ---- carrying one file ----

/// A primitive array property's elements as the bytes the file holds, or None for anything else (NaN keeps no bit
/// pattern, enum bytes are names).
fn primitive_bytes(v: &Value) -> Option<Vec<u8>> {
    let o = v.as_object()?;
    let items = o.get("Value")?.as_array()?;
    let vals: Vec<&Value> = items.iter().map(|e| e.as_object().and_then(|e| e.get("Value"))).collect::<Option<_>>()?;
    match o.get("ArrayType")?.as_str()? {
        "FloatProperty" => vals
            .iter()
            .map(|x| {
                let f = match x {
                    Value::Number(n) => n.as_f64()? as f32,
                    // UAssetTool writes some as text: "+0", "-0", "Infinity"
                    Value::String(s) => s.parse::<f32>().ok().filter(|f| !f.is_nan())?,
                    _ => return None,
                };
                Some(f.to_le_bytes())
            })
            .collect::<Option<Vec<_>>>()
            .map(|v| v.concat()),
        "ByteProperty" => vals.iter().map(|x| x.as_u64().filter(|n| *n < 256).map(|n| n as u8)).collect(),
        "IntProperty" => vals.iter().map(|x| x.as_i64().and_then(|n| i32::try_from(n).ok()).map(i32::to_le_bytes)).collect::<Option<Vec<_>>>().map(|v| v.concat()),
        _ => None,
    }
}

fn find_all(hay: &[u8], needle: &[u8]) -> Vec<usize> {
    // the starts of `needle` in `hay`, overlapping ones too, at most two (enough to tell "once" from "more"). Scans for
    // the first byte, then compares: the same answers as a window-by-window scan, far fewer comparisons
    let Some((&first, rest)) = needle.split_first() else { return Vec::new() };
    if needle.len() > hay.len() {
        return Vec::new();
    }
    let last = hay.len() - needle.len();
    let mut found = Vec::new();
    let mut at = 0;
    while at <= last && found.len() < 2 {
        match hay[at..=last].iter().position(|&b| b == first) {
            Some(k) => {
                let i = at + k;
                if &hay[i + 1..i + needle.len()] == rest {
                    found.push(i);
                }
                at = i + 1;
            }
            None => break,
        }
    }
    found
}

#[derive(Debug, PartialEq)]
enum RejectKind { Layout, Values, MissingExport }

#[derive(Debug)]
struct Reject {
    kind: RejectKind,
    why: String,
}

impl Reject {
    fn missing_export(&self) -> bool { self.kind == RejectKind::MissingExport }
}

struct ProvenEffect {
    staged: PathBuf,
    build: Option<u64>,
    head: usize,
    edits: usize,
}

#[derive(Default)]
struct EffectResult {
    outcome: Option<EffectOutcome>,
    refusal: Option<Reject>,
    candidate: Option<ProvenEffect>,
    unavailable: bool,
    build: Option<u64>,
    /// Mappings that gave a reading or a confirmed decode refusal.
    read_with: u16,
}

const AMBIGUOUS: &str = "Older game mappings give this effect different values";

impl EffectResult {
    fn should_retry(&self) -> bool { self.unavailable }

    fn agrees_with(previous: &[u8], next: &[u8]) -> bool { previous == next }

    fn consider(&mut self, bytes: Vec<u8>, candidate: ProvenEffect) -> std::io::Result<()> {
        if let Some(first) = &self.candidate {
            if !Self::agrees_with(&std::fs::read(&first.staged)?, &bytes) {
                self.outcome = Some(Err((AMBIGUOUS.into(), false)));
            }
        } else {
            std::fs::write(&candidate.staged, bytes)?;
            self.candidate = Some(candidate);
        }
        Ok(())
    }

    fn checked<T>(&mut self, attempt: Result<T, Reject>) -> Option<T> {
        match attempt {
            Ok(value) => Some(value),
            Err(e) => {
                if self.refusal.as_ref().is_none_or(|earlier| earlier.kind == RejectKind::Layout && e.kind != RejectKind::Layout) {
                    self.refusal = Some(e);
                }
                None
            }
        }
    }
}

fn shape(why: String) -> Reject {
    Reject { kind: RejectKind::Layout, why }
}

struct Ctx<'a> {
    mod_raw: &'a [u8],
    game_raw: &'a [u8],
    game_at: usize,
    out: &'a mut [u8],
    edits: usize,
    /// byte ranges already written in the game's file: two tables never land on the same bytes
    written: &'a mut Vec<std::ops::Range<usize>>,
    /// inside a script whose compile record matches the mod's (same_program): its program's bytes are the mod's to carry
    same_program: bool,
}

/// Whether a script's compiled program (a CachedScriptVM's Value list) was compiled to the same layout in both builds:
/// every field but the program itself equal, and the literal table the same size (its values are carried as a table).
/// Then each operand of the mod's program points at the same register, literal, attribute, or function in the game's,
/// so the bytes a recolor changed (which literal a color reads) mean the same thing there.
fn same_program(m: &Value, g: &Value) -> bool {
    let (Some(ma), Some(ga)) = (m.as_array(), g.as_array()) else { return false };
    let name = |v: &Value| v.get("Name").and_then(Value::as_str).map(str::to_string);
    ma.len() == ga.len()
        && ma.iter().zip(ga).all(|(a, b)| {
            let n = name(b);
            n.is_some() && name(a) == n && match n.as_deref() {
                Some("ByteCode") => numbers(a).is_some() && numbers(a) == numbers(b),
                Some("ScriptLiterals") => numbers(a) == numbers(b),
                _ => same_fields(a, b),
            }
        })
}

/// Compare compile records in place, ignoring only the tool's property numbering.
fn same_fields(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            let header = |k: &str| matches!(k, "OriginalUnversionedHeader" | "OriginalStructHeader");
            x.iter().all(|(k, v)| header(k) || y.get(k).is_some_and(|w| same_fields(v, w)))
                && y.keys().all(|k| header(k) || x.contains_key(k))
        }
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(v, w)| same_fields(v, w)),
        _ => a == b,
    }
}

/// The same property in both builds: name, type and element type (a table moved between properties never matches).
fn same_property(m: &Value, g: &Value) -> bool {
    ["Name", "$type", "ArrayType"].iter().all(|k| m.get(*k) == g.get(*k))
}

/// Walks the mod's and the game's decoded data side by side. A value table that differs is copied, as bytes, from the
/// mod's export into the game's; a property only the game has (new in its build) is the game's. Anything else that
/// differs rejects the file.
fn walk(m: &Value, g: &Value, path: &str, c: &mut Ctx) -> Result<(), Reject> {
    if let Some(gb) = primitive_bytes(g) {
        let Some(mb) = primitive_bytes(m).filter(|_| same_property(m, g)) else { return Err(shape(format!("{path} is another property in the mod"))) };
        if mb == gb {
            return Ok(());
        }
        if mb.len() != gb.len() {
            return Err(Reject { kind: RejectKind::Values, why: format!("{path} has a different length in the game's file") });
        }
        let (at_mod, at_game) = (find_all(c.mod_raw, &mb), find_all(c.game_raw, &gb));
        if at_mod.len() != 1 || at_game.len() != 1 {
            return Err(Reject { kind: RejectKind::Values, why: format!("{path} could not be found once in both files") });
        }
        let at = c.game_at + at_game[0];
        if c.written.iter().any(|r| r.start < at + gb.len() && at < r.end) {
            return Err(Reject { kind: RejectKind::Values, why: format!("{path} overlaps another table") });
        }
        c.written.push(at..at + gb.len());
        c.out[at..at + gb.len()].copy_from_slice(&mb);
        c.edits += 1;
        return Ok(());
    }
    match (m, g) {
        (Value::Object(mo), Value::Object(go)) => {
            // which compile of the script the game's file holds (its compiler and script hashes): the game's own, never
            // an edit. 4042190 compiled every Niagara script again, so each differs from any older file's
            if go.get("Name").and_then(Value::as_str) == Some("CachedScriptVMId") && mo.get("Name") == go.get("Name") {
                return Ok(());
            }
            // a script's compiled program. Some recolors edit it: an operand repointed so a color reads another literal.
            // Carried only when the rest of the script's compile record matches (same_program), so the operands mean the
            // same in the game's build. Otherwise the game's stays. One of another length was compiled to another shape,
            // so the tables beside it (its literals) may sit elsewhere: the file is not carried
            if go.get("Name").and_then(Value::as_str) == Some("ByteCode") && mo.get("Name") == go.get("Name") {
                return match (numbers(m), numbers(g)) {
                    (Some(a), Some(b)) if a == b && c.same_program => walk_children(mo, go, path, c),
                    (Some(a), Some(b)) if a == b => Ok(()),
                    _ => Err(shape(format!("{path} is a script the game compiled to another length"))),
                };
            }
            if go.get("Name").and_then(Value::as_str) == Some("CachedScriptVM") && mo.get("Name") == go.get("Name") {
                let outer = c.same_program;
                c.same_program = same_program(mo.get("Value").unwrap_or(&Value::Null), go.get("Value").unwrap_or(&Value::Null));
                let r = walk_children(mo, go, path, c);
                c.same_program = outer;
                return r;
            }
            walk_children(mo, go, path, c)
        }
        (Value::Array(ma), Value::Array(ga)) => {
            // a struct's properties, where the game's build has ones the mod's lacks (4042190 gave every emitter's
            // ShowModeSetting a TeamFilter): matched by name, and the new ones stay the game's. Only named properties,
            // each name once: a list's elements are numbered, and one shorter in the mod is still another shape
            if ma.len() < ga.len() {
                let name = |v: &Value| v.get("Name").and_then(Value::as_str).filter(|n| n.parse::<u64>().is_err()).map(str::to_string);
                let (mn, gn): (Vec<_>, Vec<_>) = (ma.iter().map(name).collect(), ga.iter().map(name).collect());
                let unique = |ns: &[Option<String>]| ns.iter().all(Option::is_some) && ns.iter().collect::<std::collections::HashSet<_>>().len() == ns.len();
                if unique(&mn) && unique(&gn) && mn.iter().all(|n| gn.contains(n)) {
                    return ma.iter().zip(&mn).try_for_each(|(a, n)| walk(a, &ga[gn.iter().position(|g| g == n).unwrap()], &format!("{path}.{}", n.as_deref().unwrap_or_default()), c));
                }
            }
            if ma.len() != ga.len() {
                return Err(shape(format!("{path} has {} entries in the mod and {} in the game's file", ma.len(), ga.len())));
            }
            ma.iter().zip(ga).enumerate().try_for_each(|(i, (a, b))| walk(a, b, &format!("{path}[{i}]"), c))
        }
        _ if m == g => Ok(()),
        // a property that is not a list of numbers: its old value cannot be found in the file to carry it
        _ => Err(Reject { kind: RejectKind::Values, why: format!("{path} changed outside a value table") }),
    }
}

/// An object's fields, walked side by side (walk).
fn walk_children(mo: &serde_json::Map<String, Value>, go: &serde_json::Map<String, Value>, path: &str, c: &mut Ctx) -> Result<(), Reject> {
    if mo.get("$type") != go.get("$type") {
        return Err(shape(format!("{path} has another type")));
    }
    for (k, gv) in go {
        // the tool's record of how the file numbered its properties: layout, never a value (4042190 gave some
        // Niagara structs a property, which moved these in every older file)
        if k == "OriginalUnversionedHeader" || k == "OriginalStructHeader" {
            continue;
        }
        if let Some(mv) = mo.get(k) {
            walk(mv, gv, &format!("{path}.{k}"), c)?;
        }
    }
    match mo.keys().find(|k| *k != "OriginalUnversionedHeader" && *k != "OriginalStructHeader" && !go.contains_key(*k)) {
        Some(k) => Err(shape(format!("{path}.{k} is gone from the game's file"))),
        None => Ok(()),
    }
}

/// How many bytes the first value table inside `v` holds (a script's bytecode is one).
fn numbers(v: &Value) -> Option<usize> {
    if let Some(b) = primitive_bytes(v) {
        return Some(b.len());
    }
    match v {
        Value::Array(a) => a.iter().find_map(numbers),
        Value::Object(o) => o.values().find_map(numbers),
        _ => None,
    }
}

fn num(v: Option<&Value>) -> Option<i64> {
    match v? {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.parse().ok(),
        Value::Object(o) => num(o.get("Index")),
        _ => None,
    }
}

/// Each export's outer path ("NS_A/Emitter/SpawnScript/NiagaraDataInterfaceColorCurve_0"): names repeat across emitters.
fn export_paths(j: &Value) -> Vec<String> {
    let ex: &[Value] = j.get("Exports").and_then(Value::as_array).map_or(&[], |v| v.as_slice());
    let mut memo: Vec<Option<String>> = vec![None; ex.len()];
    fn path(i: usize, ex: &[Value], memo: &mut Vec<Option<String>>, depth: usize) -> String {
        if let Some(p) = &memo[i] {
            return p.clone();
        }
        let name = ex[i].get("ObjectName").map(|v| v.as_str().map(String::from).unwrap_or_else(|| v.to_string())).unwrap_or_default();
        let outer = num(ex[i].get("OuterIndex")).unwrap_or(0);
        let p = if outer > 0 && (outer as usize) <= ex.len() && depth < 64 { format!("{}/{name}", path(outer as usize - 1, ex, memo, depth + 1)) } else { name };
        memo[i] = Some(p.clone());
        p
    }
    (0..ex.len()).map(|i| path(i, ex, &mut memo, 0)).collect()
}

fn is_raw(e: &Value) -> bool {
    e.get("$type").and_then(Value::as_str).is_some_and(|t| t.contains("RawExport"))
}

/// Bytes a base64 text decodes to.
fn b64_len(s: &str) -> usize {
    let s = s.trim();
    (s.len() / 4) * 3 - s.bytes().rev().take_while(|b| *b == b'=').count()
}

/// The game's file (`game_bytes`, its .uasset then .uexp) with the mod's changed value tables in it, and how many.
/// `pixels`: a curve atlas, a color texture whose pixels (the data after its properties) are the mod's colors and hold
/// no property layout, so they are carried whole when the same size.
fn carry(mod_json: &Value, game_json: &Value, mod_bytes: &[u8], game_bytes: &[u8], pixels: bool) -> Result<(Vec<u8>, usize), Reject> {
    let (mp, gp) = (export_paths(mod_json), export_paths(game_json));
    let mex = mod_json.get("Exports").and_then(Value::as_array).ok_or_else(|| shape("the mod's file has no exports".into()))?;
    let gex = game_json.get("Exports").and_then(Value::as_array).ok_or_else(|| shape("the game's file has no exports".into()))?;
    let mine: HashMap<&str, usize> = mp.iter().enumerate().map(|(i, p)| (p.as_str(), i)).collect();
    if mine.is_empty() || mine.len() != mp.len() || gp.iter().collect::<std::collections::HashSet<_>>().len() != gp.len() {
        return Err(shape("The Niagara exports could not be matched to the game's file".into()));
    }
    if let Some(p) = mp.iter().find(|p| !gp.contains(p)) {
        return Err(Reject { kind: RejectKind::MissingExport, why: format!("{p}{GONE}") });
    }
    let range = |e: &Value, len: usize| -> Option<std::ops::Range<usize>> {
        let (at, size) = (usize::try_from(num(e.get("SerialOffset"))?).ok()?, usize::try_from(num(e.get("SerialSize"))?).ok()?);
        let end = at.checked_add(size)?;
        (end <= len).then_some(at..end)
    };
    let mut out = game_bytes.to_vec();
    let mut edits = 0;
    let mut written = Vec::new();
    for (i, ge) in gex.iter().enumerate() {
        let Some(&mi) = mine.get(gp[i].as_str()) else { continue }; // new in the game's build
        let me = &mex[mi];
        let (Some(mr), Some(gr)) = (range(me, mod_bytes.len()), range(ge, game_bytes.len())) else {
            return Err(shape(format!("{} has no place in the file", gp[i])));
        };
        let (mod_raw, game_raw) = (&mod_bytes[mr], &game_bytes[gr.clone()]);
        if is_raw(me) || is_raw(ge) {
            // UAssetTool decodes neither build's GPU scripts: whether the mod or the game changed one cannot be told, so
            // a file where one differs is not carried
            if mod_raw != game_raw {
                return Err(if is_raw(me) && is_raw(ge) {
                    Reject { kind: RejectKind::Values, why: format!("{} differs in a part UAssetTool could not decode", gp[i]) }
                } else {
                    shape(format!("{} could not be read", gp[i]))
                });
            }
            continue;
        }
        let (mx, gx) = (me.get("Extras").and_then(Value::as_str).unwrap_or(""), ge.get("Extras").and_then(Value::as_str).unwrap_or(""));
        if mx != gx {
            let n = b64_len(gx);
            // a GPU emitter's script: its trailing data is the shader the game compiled for it, the game's own like a
            // script's compile ID (4042190 compiled every one again). The game's stays, and the rest of the file
            // (its value tables, the other emitters) is still carried
            let gpu_shader = gp[i].rsplit('/').next().is_some_and(|n| n.starts_with("GPUComputeScript"));
            if gpu_shader {
            } else if !pixels || b64_len(mx) != n || n > mod_raw.len() || n > game_raw.len() {
                return Err(Reject { kind: RejectKind::Values, why: format!("{} has data UAssetTool does not read", gp[i]) });
            } else {
                out[gr.end - n..gr.end].copy_from_slice(&mod_raw[mod_raw.len() - n..]);
                edits += 1;
            }
        }
        let mut c = Ctx { mod_raw, game_raw, game_at: gr.start, out: &mut out, edits: 0, written: &mut written, same_program: false };
        walk(me.get("Data").unwrap_or(&Value::Null), ge.get("Data").unwrap_or(&Value::Null), &gp[i], &mut c)?;
        edits += c.edits;
    }
    Ok((out, edits))
}

/// Why the tool route leaves this file out, from the folders its steps leave: the mod's packages and JSON, then the game's.
#[cfg(test)]
pub(crate) fn refusal(folders: [&Path; 4], rel: &str) -> Option<String> {
    let [mx, mj, gx, gj] = folders;
    let json = |d: &Path| read_json(&d.join(format!("{rel}.json"))).unwrap();
    let bytes = |d: &Path| read_package(&d.join(format!("{rel}.uasset"))).unwrap().0;
    carry(&json(mj), &json(gj), &bytes(mx), &bytes(gx), is_atlas(rel)).err().map(|e| e.why)
}

// ---- the files around it ----

pub(crate) fn read_json(p: &Path) -> Result<Value, String> {
    // bytes, not a String: serde checks the UTF-8 as it parses, so the text is walked once
    let b = std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()))?;
    serde_json::from_slice(b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&b)).map_err(|e| format!("{}: {e}", p.display()))
}

/// A legacy package as one stream: .uasset then .uexp (export offsets count from the .uasset's start).
fn read_package(uasset: &Path) -> Result<(Vec<u8>, usize), String> {
    let head = std::fs::read(uasset).map_err(|e| format!("{}: {e}", uasset.display()))?;
    let body = std::fs::read(uasset.with_extension("uexp")).map_err(|e| format!("{}: {e}", uasset.display()))?;
    let n = head.len();
    Ok(([head, body].concat(), n))
}

pub(crate) fn is_atlas(rel: &str) -> bool {
    rel.rsplit('/').next().is_some_and(|n| n.to_ascii_lowercase().starts_with("curveatlas_"))
}

fn rel_no_ext(rel: &str) -> String {
    rel.replace('\\', "/").trim_start_matches('/').trim_end_matches(".uasset").to_string()
}

/// Copies these packages (with their .uexp and .ubulk) from `from` to `to`, and lists them for the JSON step. `fresh`
/// empties `to` first (a run's own folder). The game's cache is added to, never emptied.
pub(crate) fn stage(from: &Path, to: &Path, rels: &[String], fresh: bool) -> Result<(), String> {
    stage_as(from, to, rels, fresh, false)
}

/// stage into a fresh folder that is only read and then deleted (a decode's input): hard links instead of copies,
/// which for a mod's 400 materials is 800 files not written again. Never for a folder whose files get edited or
/// kept, since a link is the same file as its source. A file that cannot be linked (another drive) is copied.
pub(crate) fn stage_links(from: &Path, to: &Path, rels: &[String]) -> Result<(), String> {
    stage_as(from, to, rels, true, true)
}

fn stage_as(from: &Path, to: &Path, rels: &[String], fresh: bool, link: bool) -> Result<(), String> {
    if fresh {
        let _ = std::fs::remove_dir_all(to);
    }
    std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
    // by this call's own list, not by what is on disk: a file left from a folder that could not be cleared is replaced
    let mut linked = std::collections::HashSet::new();
    let mut present = Vec::new();
    for r in rels {
        let mut staged = false;
        for x in ["uasset", "uexp", "ubulk"] {
            let src = from.join(format!("{r}.{x}"));
            if src.exists() {
                let dst = to.join(format!("{r}.{x}"));
                std::fs::create_dir_all(dst.parent().unwrap_or(to)).map_err(|e| e.to_string())?;
                if x == "uasset" {
                    staged = true;
                }
                if link && !linked.insert(dst.clone()) {
                    continue; // named twice in `rels`: linked in this call already, and a copy onto its own link fails
                }
                if !link || std::fs::hard_link(&src, &dst).is_err() {
                    std::fs::copy(&src, &dst).map_err(|e| format!("{}: {e}", src.display()))?;
                }
            }
        }
        if staged {
            present.push(r.as_str());
        }
    }
    std::fs::write(to.join("uasset_list.txt"), present.join("\n")).map_err(|e| e.to_string())
}

pub(crate) async fn to_json(usmap: &str, input: &Path, output: &Path, progress: &dyn VfxProgressSink) -> Result<(), String> {
    let _ = std::fs::remove_dir_all(output);
    crate::vfx_updater::pipeline::step_convert_mod_to_json(&PathBuf::new(), usmap, &input.to_string_lossy(), &output.to_string_lossy(), progress).await.map(|_| ())
}

/// The build in a depot USMAP's file name (`5.3.2-3962284+++depot_marvel+...usmap`).
pub(crate) fn usmap_build(path: &str) -> Option<u64> {
    let path = Path::new(path);
    crate::vfx_updater::commands::extract_usmap_build_number(&path.file_name()?.to_string_lossy())
        .or_else(|| crate::xtra_usmap_diff::header_build(path))
}

/// None for an unidentified mapping. A known mapping can be checked against the installed game when its build is known.
fn usmap_compatibility(usmap: &str, paks: &Path) -> Option<Result<(), (u64, u64)>> {
    let map = usmap_build(usmap)?;
    Some(match crate::xtra_vfx::game_cl(paks) {
        Some(game) if map != game => Err((map, game)),
        _ => Ok(()),
    })
}

pub(crate) fn usmap_matches(usmap: &str, paks: &Path) -> bool {
    usmap_compatibility(usmap, paks).is_some_and(|compatibility| compatibility.is_ok())
}

pub(crate) fn usmap_mismatch(usmap: &str, paks: &Path) -> Option<(u64, u64)> {
    usmap_compatibility(usmap, paks)?.err()
}

/// The USMAP's build and the game's, when both are known and the USMAP is the older one. A patch can insert properties
/// into classes (NiagaraSystem in 3962284), and an older USMAP then reads every later property under the wrong name
/// without any error, so whatever decodes a file such a patch rewrote waits for the new one (xtra_broken.rs
/// changed_since_usmap).
pub(crate) fn usmap_behind(usmap: &str, paks: &Path) -> Option<(u64, u64)> {
    usmap_mismatch(usmap, paks).filter(|(u, g)| u < g)
}

/// usmapWatch.ts: whether the saved USMAP is still older than the installed game, and whether this call saved a newer one.
#[derive(Serialize)]
pub struct UsmapWaiting {
    waiting: bool,
    fetched: bool,
}

/// Fetches a newer USMAP when there is one (an ETag check, so cheap) and says whether the saved one is still older than
/// the installed game. Once it is not, built-ins that waited for it may build again (usmapWatch.ts).
#[tauri::command]
pub async fn xtra_usmap_waiting(state: tauri::State<'_, std::sync::Arc<std::sync::Mutex<crate::AppState>>>) -> Result<UsmapWaiting, String> {
    let mods = state.lock().unwrap_or_else(|e| e.into_inner()).game_path.clone();
    let Some(paks) = mods.ancestors().find(|p| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("Paks"))).map(Path::to_path_buf) else {
        return Ok(UsmapWaiting { waiting: false, fetched: false });
    };
    let fetched = crate::vfx_updater::commands::vfx_check_usmap_update(false).await.is_ok_and(|r| r.updated);
    Ok(UsmapWaiting { waiting: !crate::xtra_builtins::usmap_arrived(&paks), fetched })
}

/// The saved USMAP matches the game: mods made partial for want of one can now update fully (xtra_broken).
pub(crate) fn saved_usmap_matches(paks: &Path) -> bool {
    crate::vfx_updater::commands::saved_usmap_path().is_some_and(|u| Path::new(&u).is_file() && usmap_matches(&u, paks))
}

use crate::vfx_updater::commands::USMAP_REPO_API as DEPOT;

fn http(secs: u64) -> Result<reqwest::Client, String> {
    reqwest::Client::builder().timeout(std::time::Duration::from_secs(secs)).user_agent("RepakX-VFX-Updater").build().map_err(|e| e.to_string())
}

/// Every depot USMAP: (build, file name, download URL). Asked of GitHub at most once every 10 minutes: the material
/// check asks for each mod it relayouts, which was a request per mod (and a 20 s wait each while offline). A failed
/// listing stays a failure for those 10 minutes, never an empty list.
async fn depot_usmaps() -> Result<Vec<(u64, String, String)>, String> {
    type Listing = Vec<(u64, String, String)>;
    static LISTED: std::sync::Mutex<Option<(std::time::Instant, Result<Listing, String>)>> = std::sync::Mutex::new(None);
    if let Some((at, l)) = LISTED.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        if at.elapsed() < std::time::Duration::from_secs(600) {
            return l.clone();
        }
    }
    let fetched = async {
        let json: Value = http(20)?.get(DEPOT).header("Accept", "application/vnd.github+json").send().await.map_err(|e| e.to_string())?
            .error_for_status().map_err(|e| e.to_string())?.json().await.map_err(|e| e.to_string())?;
        Ok::<Listing, String>(json.as_array().into_iter().flatten().filter_map(|e| {
            let name = e.get("name")?.as_str()?;
            let url = e.get("download_url")?.as_str()?;
            Some((usmap_build(name).filter(|_| name.ends_with(".usmap"))?, name.to_string(), url.to_string()))
        }).collect())
    }
    .await;
    *LISTED.lock().unwrap_or_else(|e| e.into_inner()) = Some((std::time::Instant::now(), fetched.clone()));
    if let Ok(l) = &fetched {
        // kept for when GitHub cannot be asked: written beside its place, then renamed
        let store = saved_list_store();
        let tmp = store.with_extension("json.tmp");
        if std::fs::write(&tmp, serde_json::to_string(l).unwrap_or_default()).and_then(|_| std::fs::rename(&tmp, &store)).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }
    fetched
}

fn saved_list_store() -> PathBuf {
    crate::vfx_updater::commands::managed_usmap_dir().join("repakxtra-usmap-list.json")
}

/// The depot's list as GitHub last gave it, None when none was kept.
fn saved_depot_list() -> Option<Vec<(u64, String, String)>> {
    serde_json::from_str(&std::fs::read_to_string(saved_list_store()).ok()?).ok()
}

pub(crate) fn retry_mappings(usmap: &str) -> String {
    use std::hash::{Hash, Hasher};
    let Some(build) = usmap_build(usmap) else { return String::new() };
    let mut id = std::collections::hash_map::DefaultHasher::new();
    crate::xtra_vfx::usmap_hash(usmap).hash(&mut id);
    let mut local: Vec<_> = std::fs::read_dir(crate::vfx_updater::commands::managed_usmap_dir()).into_iter().flatten().flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            if Path::new(&name).extension().is_none_or(|e| e != "usmap") || usmap_build(&name)? >= build { return None }
            let meta = entry.metadata().ok()?;
            Some((name, meta.len(), meta.modified().ok()?))
        }).collect();
    local.sort_unstable();
    local.hash(&mut id);
    let mut catalog = saved_depot_list().unwrap_or_default();
    catalog.retain(|(b, ..)| *b < build);
    catalog.sort_unstable();
    catalog.hash(&mut id);
    format!("{:016x}", id.finish())
}

/// Where the depot's files download from: its listing's download URL is this and the file name.
const DEPOT_FILES: &str = "https://raw.githubusercontent.com/SpaceDepot/rivals-depot/main/usmap/";

/// The depot's mappings files and first-commit times, so searches up to the newest build here skip GitHub's 60 an hour limit.
const DEPOT_KNOWN: &[(&str, &str)] = &[
    ("5.3.2-1043850+++depot_marvel+Gamescom_202408-Marvel.usmap", "2026-02-17T23:49:01Z"),
    ("5.3.2-1400244+++depot_marvel+S0_release-Marvel.usmap", "2026-02-17T23:49:01Z"),
    ("5.3.2-1525091+++depot_marvel+S1_1_release-Marvel.usmap", "2026-02-17T23:49:01Z"),
    ("5.3.2-1573788+++depot_marvel+S1_1_release-Marvel.usmap", "2026-02-17T23:49:01Z"),
    ("5.3.2-1599834+++depot_marvel+S1_1_release-Marvel+PY.usmap", "2026-02-17T23:49:01Z"),
    ("5.3.2-1626869+++depot_marvel+S1_1_release-Marvel+PY.usmap", "2026-02-17T23:49:01Z"),
    ("5.3.2-1654253+++depot_marvel+S1_2_release-Marvel+PY.usmap", "2026-02-17T23:49:01Z"),
    ("5.3.2-1688954+++depot_marvel+S1_2_release-Marvel+PY.usmap", "2026-02-17T23:49:01Z"),
    ("5.3.2-1701884+++depot_marvel+S1_2_release-Marvel+PY.usmap", "2026-02-17T23:49:01Z"),
    ("5.3.2-1813929+++depot_marvel+S2_1_release-Marvel+PY.usmap", "2026-02-17T23:49:01Z"),
    ("5.3.2-1858881+++depot_marvel+S2_1_release-Marvel+PY_2.usmap", "2026-02-17T23:49:01Z"),
    ("5.3.2-1908360+++depot_marvel+S2_1_release-Marvel+PY.usmap", "2026-02-17T23:49:01Z"),
    ("5.3.2-1967306+++depot_marvel+S2_2_release-Marvel+PY.usmap", "2026-02-17T23:49:01Z"),
    ("5.3.2-2103117+++depot_marvel+S3.0_release-Marvel+PY.usmap", "2026-02-17T23:49:01Z"),
    ("5.3.2-2103117+++depot_marvel+S3.0_release-Marvel.usmap", "2026-02-17T23:49:01Z"),
    ("5.3.2-2128938+++depot_marvel+S3.0_release-Marvel.usmap", "2026-02-17T23:49:01Z"),
    ("5.3.2-2189159+++depot_marvel+S3.5_release-Marvel+PY.usmap", "2026-02-17T23:49:01Z"),
    ("5.3.2-2233626+++depot_marvel+S3.5_release-Marvel.usmap", "2026-02-17T23:49:01Z"),
    ("5.3.2-2290520+++depot_marvel+S3.5_release-Marvel.usmap", "2026-02-17T23:49:01Z"),
    ("5.3.2-2327098+++depot_marvel+S4.0_release-Marvel+PY.usmap", "2026-02-17T23:49:01Z"),
    ("5.3.2-2327098+++depot_marvel+S4.0_release-Marvel.usmap", "2026-02-17T23:49:01Z"),
    ("5.3.2-2355096+++depot_marvel+S4.0_release-Marvel.usmap", "2026-02-17T23:49:01Z"),
    ("5.3.2-2378299+++depot_marvel+S4.0_release-Marvel.usmap", "2026-02-17T23:49:01Z"),
    ("5.3.2-2436949+++depot_marvel+S4.5_release-Marvel.usmap", "2026-02-17T23:49:01Z"),
    ("5.3.2-2537134+++depot_marvel+S4.5_release-Marvel.usmap", "2026-02-17T23:49:01Z"),
    ("5.3.2-2650101+++depot_marvel+S5.0_release-Marvel.usmap", "2026-02-17T23:49:01Z"),
    ("5.3.2-2673388+++depot_marvel+S5.0_release-Marvel.usmap", "2026-02-17T23:49:01Z"),
    ("5.3.2-2700280+++depot_marvel+S5.5_release-Marvel.usmap", "2026-02-17T23:49:01Z"),
    ("5.3.2-2855162+++depot_marvel+S6.0_release-Marvel.usmap", "2026-02-17T23:49:01Z"),
    ("5.3.2-2884040+++depot_marvel+S6.0_release-Marvel.usmap", "2026-02-17T23:49:01Z"),
    ("5.3.2-2916560+++depot_marvel+S6.0_release-Marvel.usmap", "2026-02-17T23:49:01Z"),
    ("5.3.2-2994263+++depot_marvel+S6.5_release-Marvel.usmap", "2026-02-17T23:49:01Z"),
    ("5.3.2-3006564+++depot_marvel+S6.5_release-Marvel.usmap", "2026-02-22T17:24:49Z"),
    ("5.3.2-3023697+++depot_marvel+S6.5_release-Marvel.usmap", "2026-03-05T13:30:52Z"),
    ("5.3.2-3048385+++depot_marvel+S6.5_release-Marvel.usmap", "2026-03-13T10:42:41Z"),
    ("5.3.2-3107694+++depot_marvel+S7.0_release-Marvel.usmap", "2026-03-20T10:27:50Z"),
    ("5.3.2-3164315+++depot_marvel+S7.0_release-Marvel.usmap", "2026-03-26T14:22:24Z"),
    ("5.3.2-3198112+++depot_marvel+S7.0_release-Marvel.usmap", "2026-04-02T11:54:47Z"),
    ("5.3.2-3242109+++depot_marvel+S7.0_release-Marvel.usmap", "2026-04-09T13:18:46Z"),
    ("5.3.2-3312577+++depot_marvel+S7.5_release-Marvel.usmap", "2026-04-17T09:50:27Z"),
    ("5.3.2-3388919+++depot_marvel+S7.5_release-Marvel.usmap", "2026-04-23T10:31:42Z"),
    ("5.3.2-3484986+++depot_marvel+S7.5_release-Marvel.usmap", "2026-04-30T12:57:02Z"),
    ("5.3.2-3505424+++depot_marvel+S7.5_release-Marvel.usmap", "2026-05-07T19:12:37Z"),
    ("5.3.2-3526842+++depot_marvel+S8.0_release-Marvel.usmap", "2026-05-15T10:55:18Z"),
    ("5.3.2-3541602+++depot_marvel+S8.0_release-Marvel.usmap", "2026-05-21T18:44:25Z"),
    ("5.3.2-3557840+++depot_marvel+S8.0_release-Marvel.usmap", "2026-05-28T10:40:53Z"),
    ("5.3.2-3575214+++depot_marvel+S8.0_release-Marvel.usmap", "2026-06-04T10:50:34Z"),
    ("5.3.2-3597674+++depot_marvel+S8.5_release-Marvel.usmap", "2026-06-12T11:26:49Z"),
    ("5.3.2-3620243+++depot_marvel+S8.5_release-Marvel.usmap", "2026-06-18T10:54:51Z"),
    ("5.3.2-3633015+++depot_marvel+S8.5_release-Marvel.usmap", "2026-06-25T09:23:44Z"),
    ("5.3.2-3656487+++depot_marvel+S8.5_release-Marvel.usmap", "2026-07-02T10:22:07Z"),
    ("5.3.2-3684529+++depot_marvel+S9.0_release-Marvel.usmap", "2026-07-10T11:08:13Z"),
    ("5.3.2-3702450+++depot_marvel+S9.0_release-Marvel.usmap", "2026-07-16T10:17:34Z"),
    ("5.3.2-3719654+++depot_marvel+S9.0_release-Marvel.usmap", "2026-07-23T09:54:46Z"),
    ("5.3.2-3748117+++depot_marvel+S9.0_release-Marvel.usmap", "2026-07-30T19:31:13Z"),
    ("5.3.2-3761137+++depot_marvel+S9.5_release-Marvel.usmap", "2026-08-07T11:03:15Z"),
    ("5.3.2-3780998+++depot_marvel+S9.5_release-Marvel.usmap", "2026-08-13T09:52:00Z"),
    ("5.3.2-3791970+++depot_marvel+S9.5_release-Marvel.usmap", "2026-08-20T11:23:48Z"),
    ("5.3.2-3805839+++depot_marvel+S9.5_release-Marvel.usmap", "2026-08-27T21:11:26Z"),
    ("5.3.2-3825464+++depot_marvel+S9.5_release-Marvel.usmap", "2026-09-03T10:21:56Z"),
    ("5.3.2-3848703+++depot_marvel+S10.0_release-Marvel.usmap", "2026-09-11T11:22:14Z"),
    ("5.3.2-3870120+++depot_marvel+S10.0_release-Marvel.usmap", "2026-09-19T15:32:57Z"),
    ("5.3.2-3922109+++depot_marvel+S10.5_release-Marvel.usmap", "2026-10-09T11:05:16Z"),
    ("5.3.2-3939753+++depot_marvel+S10.5_release-Marvel.usmap", "2026-10-15T09:52:09Z"),
    ("5.3.2-3962284+++depot_marvel+S10.5_release-Marvel.usmap", "2026-10-23T14:08:00Z"),
    ("5.3.2-3984769+++depot_marvel+S10.5_release-Marvel.usmap", "2026-10-29T16:11:38Z"),
    ("5.3.2-4008108+++depot_marvel+S10.5_release-Marvel.usmap", "2026-11-05T16:22:58Z"),
    ("5.3.2-4042190+++depot_marvel+S11.0_release-Marvel.usmap", "2026-11-13T11:26:54Z"),
    ("5.3.2-4066382+++depot_marvel+S11.0_release-Marvel.usmap", "2026-11-19T11:11:34Z"),
    ("5.3.2-4117081+++depot_marvel+S11.0_release-Marvel.usmap", "2026-11-26T10:41:11Z"),
    ("5.3.2-4159728+++depot_marvel+S11.0_release-Marvel.usmap", "2026-12-03T11:32:44Z"),
    ("5.3.2-4190311+++depot_marvel+S11.5_release-Marvel.usmap", "2026-12-11T12:48:07Z"),
    ("5.3.2-4228930+++depot_marvel+S11.5_release-Marvel.usmap", "2026-12-17T10:28:36Z"),
    ("5.3.2-4265000+++depot_marvel+S11.5_release-Marvel.usmap", "2026-12-24T16:42:31Z"),
    ("5.3.2-4300021+++depot_marvel+S11.5_release-Marvel.usmap", "2026-12-31T13:11:13Z"),
    ("PY_5.3.2-1573788+++depot_marvel+S1_1_release-Marvel.usmap", "2026-02-17T23:49:01Z"),
];

/// DEPOT_KNOWN as (build, name, download URL).
fn depot_known() -> impl Iterator<Item = (u64, String, String)> {
    DEPOT_KNOWN.iter().filter_map(|(n, _)| Some((usmap_build(n)?, n.to_string(), format!("{DEPOT_FILES}{n}"))))
}

/// When the depot got the mappings of a build DEPOT_KNOWN has, by any file of that build (a +PY twin is the same build).
pub(crate) fn known_time(name: &str) -> Option<&'static str> {
    let b = usmap_build(name)?;
    DEPOT_KNOWN.iter().find(|(n, _)| usmap_build(n) == Some(b)).map(|(_, t)| *t)
}

/// One download at a time, so two scans wanting the same file fetch it once and neither reads it half written.
static DOWNLOADING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn download_usmap(url: &str, to: &Path) -> Result<(), String> {
    let _one = DOWNLOADING.lock().await;
    if to.is_file() {
        return Ok(()); // the other one fetched it meanwhile
    }
    let bytes = http(60)?.get(url).send().await.map_err(|e| e.to_string())?.error_for_status().map_err(|e| e.to_string())?.bytes().await.map_err(|e| e.to_string())?;
    std::fs::create_dir_all(to.parent().unwrap_or(to)).map_err(|e| e.to_string())?;
    let tmp = to.with_extension("usmap.part");
    std::fs::write(&tmp, &bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, to).map_err(|e| e.to_string())
}

/// How many older USMAPs a run tries.
pub(crate) const OLDER_DEPTH: usize = 8;

/// An older depot USMAP: its place in the managed folder, and where to download it from while it is not there.
pub(crate) struct OlderUsmap {
    path: PathBuf,
    url: Option<String>,
}

impl OlderUsmap {
    pub(crate) fn here(&self) -> Option<&Path> { self.path.is_file().then_some(self.path.as_path()) } // stamp:skip
    pub(crate) fn path(&self) -> &Path { &self.path } // stamp:skip
    /// Its path, downloaded first when missing (only the ones a run gets to). None when that fails.
    pub(crate) async fn fetch(&self) -> Option<String> {
        if !self.path.is_file() {
            download_usmap(self.url.as_ref()?, &self.path).await.ok()?;
        }
        Some(self.path.to_string_lossy().to_string())
    }
}

/// (build, file name, URL) newest first, one per build: of one build the copy already `here` (its +PY twin is the
/// same build), else the depot's, which has a URL.
fn newest_per_build(mut all: Vec<(u64, String, Option<String>)>, here: impl Fn(&str) -> bool) -> Vec<(u64, String, Option<String>)> {
    // each file looked for once, not at every comparison
    all.sort_by_cached_key(|(build, name, url)| std::cmp::Reverse((*build, here(name), url.is_some())));
    all.dedup_by(|a, b| a.0 == b.0);
    all
}

/// GitHub lookups of USMAP dates one call may make (60 an hour without a token). Each date is saved for good, so only a
/// first run on a much older mod needs many.
const DATE_LOOKUPS: usize = 20;

/// When the depot got a USMAP, as UTC "YYYY-MM-DDTHH:MM:SSZ" (its first commit), saved once per file.
async fn usmap_time(name: &str, times: &mut HashMap<String, String>, lookups: &mut usize) -> Option<String> {
    if let Some(t) = known_time(name) {
        return Some(t.to_string());
    }
    if let Some(t) = times.get(name) {
        return Some(t.clone());
    }
    if *lookups >= DATE_LOOKUPS {
        return None;
    }
    *lookups += 1;
    let url = reqwest::Url::parse_with_params("https://api.github.com/repos/SpaceDepot/rivals-depot/commits", &[("path", format!("usmap/{name}")), ("per_page", "100".into())]).ok()?;
    let json: Value = http(20).ok()?.get(url).header("Accept", "application/vnd.github+json").send().await.ok()?.error_for_status().ok()?.json().await.ok()?;
    // newest first: the last commit listed added the file
    let t = json.as_array()?.last()?.pointer("/commit/committer/date")?.as_str()?.to_string();
    times.insert(name.to_string(), t.clone());
    Some(t)
}

/// Older depot USMAPs than `build`, newest first, one per build. `made`: when the mod was written (Unix seconds). The
/// ones the depot got after it are left out: a mod is never cooked in a layout newer than itself, and a USMAP from after
/// a layout change reads an old file just as today's does, so it would tell nothing (three game updates after 3984769,
/// the three newest older USMAPs would all have been past it). A USMAP whose time is not known (offline, out of lookups)
/// is left out too, until one older than the mod is found: the run then says the layout could not be told, and is tried
/// again, rather than settle on a USMAP that may be too new. Without `made`, every one, as before.
pub(crate) async fn older_usmaps(build: u64, made: Option<u64>) -> Vec<OlderUsmap> {
    older_usmaps_back(build, made, OLDER_DEPTH).await
}

/// Every mappings file here or in the depot under `build`, newest first, one per build, None when no depot list reaches `build`.
pub(crate) async fn mappings_before(build: u64) -> Option<Vec<(u64, String, Option<String>)>> {
    let dir = crate::vfx_updater::commands::managed_usmap_dir();
    let mut all: Vec<(u64, String, Option<String>)> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            Some((usmap_build(&name).filter(|b| *b < build && name.ends_with(".usmap"))?, name, None))
        })
        .collect();
    // asked of the listing: sorting the depot's list would look at the disk thousands of times
    let here: std::collections::HashSet<String> = all.iter().map(|m| m.1.clone()).collect();
    // a list that has the build before `build`, or a newer one, has every build before `build`
    let reaches = |l: &[(u64, String, String)]| l.iter().any(|(b, ..)| *b + 1 >= build);
    let known: Vec<(u64, String, String)> = depot_known().collect();
    // GitHub's last list has every build before one it names, so only a newer game asks for another
    let kept = || crate::xtra_native_route::enabled().then(saved_depot_list)?.filter(|l| reaches(l));
    let listed = if reaches(&known) {
        known
    } else if let Some(l) = kept() {
        known.into_iter().chain(l).collect()
    } else {
        let more = match depot_usmaps().await {
            Ok(l) => l,
            Err(_) => saved_depot_list().filter(|l| reaches(l))?,
        };
        known.into_iter().chain(more).collect()
    };
    all.extend(listed.into_iter().filter(|(b, ..)| *b < build).map(|(b, name, url)| (b, name, Some(url))));
    Some(newest_per_build(all, |name| here.contains(name)))
}

/// When the depot got the mappings of `build` (Unix seconds), asked of GitHub once and kept. None when they are not known.
pub(crate) async fn usmap_out(build: u64) -> Option<u64> {
    let (_, name, _) = mappings_before(build + 1).await?.into_iter().next().filter(|m| m.0 == build)?;
    let store = crate::vfx_updater::commands::managed_usmap_dir().join("repakxtra-usmap-times.json");
    let mut times: HashMap<String, String> = std::fs::read_to_string(&store).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let (had, mut lookups) = (times.len(), 0);
    let at = usmap_time(&name, &mut times, &mut lookups).await?;
    if times.len() > had {
        let _ = std::fs::write(&store, serde_json::to_string(&times).unwrap_or_default());
    }
    u64::try_from(chrono::DateTime::parse_from_rfc3339(&at).ok()?.timestamp()).ok()
}

/// Downloads the `n` newest mappings before `build` once per build, so every mod of a scan compares against the same files.
pub(crate) async fn fetch_newest_before(build: u64, n: usize) {
    static ASKED: std::sync::Mutex<Vec<(u64, Option<std::time::Instant>)>> = std::sync::Mutex::new(Vec::new());
    // one at a time: a scan that comes second waits for the first one's answer instead of fetching the same files
    static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _one = ONE.lock().await;
    let done = ASKED.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|(b, failed)| *b == build && failed.is_none_or(|t| t.elapsed() < std::time::Duration::from_secs(600)));
    if done {
        return;
    }
    let older = older_usmaps_back(build, None, n).await;
    let mut ok = !older.is_empty();
    for u in &older {
        ok &= u.fetch().await.is_some();
    }
    let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
    asked.retain(|(b, _)| *b != build);
    asked.push((build, (!ok).then(std::time::Instant::now)));
}

/// older_usmaps, `back` of them at most.
pub(crate) async fn older_usmaps_back(build: u64, made: Option<u64>, back: usize) -> Vec<OlderUsmap> {
    let Some(all) = mappings_before(build).await else { return Vec::new() };
    older_among(&all, made, back).await
}

/// The same of a list from mappings_before.
pub(crate) async fn older_among(all: &[(u64, String, Option<String>)], made: Option<u64>, back: usize) -> Vec<OlderUsmap> {
    let dir = crate::vfx_updater::commands::managed_usmap_dir();
    // same format as GitHub's, so the strings compare as times
    let made = made.and_then(|s| chrono::DateTime::from_timestamp(s as i64, 0)).map(|d| d.format("%Y-%m-%dT%H:%M:%SZ").to_string());
    let store = dir.join("repakxtra-usmap-times.json");
    let mut times: HashMap<String, String> = std::fs::read_to_string(&store).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let (mut out, mut lookups, mut before_mod) = (Vec::new(), 0, made.is_none());
    for (_, name, url) in all {
        if out.len() == back {
            break;
        }
        // shortcut: builds are added in order, so the ones older than the first USMAP from before the mod are taken
        // undated. A depot file added out of order would need its own date checked
        if !before_mod {
            match usmap_time(name, &mut times, &mut lookups).await {
                Some(t) if made.as_ref().is_some_and(|m| t < *m) => before_mod = true,
                Some(_) => continue,
                // not known whether it is from before the mod: none at all, never an older one in its place
                None => break,
            }
        }
        out.push(OlderUsmap { path: dir.join(name), url: url.clone() });
    }
    if lookups > 0 {
        let _ = std::fs::write(&store, serde_json::to_string(&times).unwrap_or_default());
    }
    out
}

/// An extract filter for a package (a path without extension): its folder and name. The tool matches filters as part of
/// the path it writes, so a full path misses plugin content, which it writes under Marvel/Plugins/<name>/Content
/// (2026-10-26: "/Marvel/Plugins/MarvelGAS/Content/.../NS_102698_Light_01" extracted nothing, "102698/NS_102698_Light_01"
/// extracted it).
pub(crate) fn tail_filter(rel: &str) -> String {
    let mut parts = rel.rsplit('/').take(2).collect::<Vec<_>>();
    parts.reverse();
    parts.join("/")
}

/// The extract's filter for a package as the extract writes it: its whole path, which the tool finds by lookup (a name makes
/// it test every game package, 0.65 s against 0.27 s for three), or folder and name where the path is not the tool's own
/// (tail_filter).
pub(crate) fn filter_of(rel: &str) -> String {
    if rel.starts_with("Marvel/Content/") { format!("{rel}.uasset") } else { tail_filter(rel) }
}

/// After an extract by filter_of: the ones of `rels` it did not bring (`got` false) that went by whole path, asked again by folder and
/// name. An index that spells a path another way (no container of today's game does) brings nothing by path, and the name always found it.
pub(crate) fn by_name_again(rels: &[String], got: impl Fn(&str) -> bool) -> Vec<String> {
    rels.iter().filter(|r| r.starts_with("Marvel/Content/") && !got(r)).map(|r| tail_filter(r)).collect()
}

/// `req` asked by name again (by_name_again's patterns) into a folder of its own, from which only the packages of `rels` missing in `out`
/// move over: a retry that fails, or writes part of a package, never touches what the first extract wrote. Whether it ran to its end and every
/// package it brought moved whole (false: the caller is told one is missing).
pub(crate) async fn extract_again(mut req: crate::vfx_updater::uasset_tool::VfxUatRequest<'_>, rels: &[String], out: &Path) -> bool {
    let lost: Vec<&String> = rels.iter().filter(|r| r.starts_with("Marvel/Content/") && !out.join(format!("{r}.uasset")).is_file()).collect();
    let side = out.with_extension("again");
    let _ = std::fs::remove_dir_all(&side);
    req.output_path = Some(side.to_string_lossy().to_string());
    req.filter_patterns = Some(lost.iter().map(|r| tail_filter(r)).collect());
    let ok = crate::vfx_updater::uasset_tool::run_vfx_uat_request(&PathBuf::new(), &req).await.is_ok_and(|r| r.success);
    let mut all_moved = true;
    if ok {
        // each package whole or not at all: one whose part could not move (a reader holds it) is taken back out, and the caller is told
        for r in &lost {
            let parts: Vec<(PathBuf, PathBuf)> = ["uasset", "uexp", "ubulk", "uptnl"].iter().map(|x| (side.join(format!("{r}.{x}")), out.join(format!("{r}.{x}")))).filter(|(from, _)| from.is_file()).collect();
            // (a .uasset is a package only with its .uexp: one whose .uexp cannot be seen is no whole package)
            let paired = parts.iter().any(|(f, _)| f.extension().is_some_and(|x| x == "uexp")) || !parts.iter().any(|(f, _)| f.extension().is_some_and(|x| x == "uasset"));
            let moved = paired && parts.first().and_then(|(_, to)| to.parent()).is_some_and(|p| std::fs::create_dir_all(p).is_ok()) && parts.iter().all(|(from, to)| std::fs::rename(from, to).is_ok());
            if !moved && !parts.is_empty() {
                parts.iter().for_each(|(_, to)| drop(std::fs::remove_file(to)));
                all_moved = false;
            }
        }
    }
    let _ = std::fs::remove_dir_all(&side);
    ok && all_moved
}

/// The game's copies of `rels`, extracted and decoded with `usmap` into the cache under `vanilla` (kept for the next
/// mod): (packages, JSON) folders. xtra_layout.rs reads the game's Blueprints through it too.
pub(crate) async fn game_copies(game_paks: &str, usmap: &str, rels: &[String], work: &Path, vanilla: &Path, progress: &dyn VfxProgressSink) -> Result<(PathBuf, PathBuf), String> {
    // one writer at a time: the Mod Updater, the Niagara, Blueprint, material and mesh checks all fill this cache
    static FILLING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _one = FILLING.lock().await;
    let (gx, gj) = (vanilla.join("niagara_extract"), vanilla.join("niagara_json"));
    // cached only when both the JSON and the package are there. A package the game's asset list (when already read, and
    // complete) does not have is never asked for: a mod's own material instances were extracted for nothing by every
    // mod check
    let listed = crate::xtra_broken::game_assets_if(Path::new(game_paks), || false).filter(crate::xtra_broken::whole_list);
    let missing: Vec<String> = rels
        .iter()
        .filter(|r| listed.as_ref().is_none_or(|g| g.contains_key(&crate::xtra_broken::match_key(&format!("{r}.uasset")))))
        .filter(|r| !gj.join(format!("{r}.json")).exists() || !gx.join(format!("{r}.uasset")).exists())
        .cloned()
        .collect();
    if !missing.is_empty() {
        // the copies are kept for every mod: none from an extract that went on without a container it could not open
        let held = crate::xtra_broken::hold_game(Path::new(game_paks)).ok_or("one of the game's files could not be read")?;
        let fresh = work.join("game_extract");
        let _ = std::fs::remove_dir_all(&fresh);
        // without dependencies: the decode below runs on a folder holding only these, so the dependency packages a
        // usual extract adds were written and never read (the same JSON, a fraction of the extract)
        let mut req = crate::vfx_updater::uasset_tool::VfxUatRequest {
            action: "extract_iostore_legacy",
            game_paks: Some(game_paks.to_string()),
            output_path: Some(fresh.to_string_lossy().to_string()),
            // by whole path where the tool indexes it (gate_c.py: the same files, a fraction of the time)
            filter_patterns: Some(missing.iter().map(|r| filter_of(r)).collect()),
            with_deps: Some(false),
            ..Default::default()
        };
        let r = crate::vfx_updater::uasset_tool::run_vfx_uat_request(&PathBuf::new(), &req).await?;
        if !r.success {
            // the request by whole path failed as a whole: main's own request by folder and name, in a clean folder
            let _ = std::fs::remove_dir_all(&fresh);
            req.filter_patterns = Some(missing.iter().map(|r| tail_filter(r)).collect());
            let r = crate::vfx_updater::uasset_tool::run_vfx_uat_request(&PathBuf::new(), &req).await?;
            if !r.success {
                return Err(format!("one of the game's files could not be read: {}", r.message));
            }
        } else if !by_name_again(&missing, |r| fresh.join(format!("{r}.uasset")).is_file()).is_empty() && !extract_again(req, &missing, &fresh).await {
            // a retry that fails is not known: the material check drops a material with no game copy from its comparison (verdicts), so a
            // copy left out could end in a clearance. A finding it hides is not known too, which the bar allows
            return Err("one of the game's files could not be read: the extract by name failed".to_string());
        }
        drop(held);
        // only these, not the dependencies the extract adds: a run folder for the JSON step, then into the cache
        let only = work.join("game_only");
        stage(&fresh, &only, &missing, true)?;
        stage(&fresh, &gx, &missing, false)?;
        let tmp = work.join("game_json");
        to_json(usmap, &only, &tmp, progress).await?;
        for r in &missing {
            let (from, to) = (tmp.join(format!("{r}.json")), gj.join(format!("{r}.json")));
            if from.exists() {
                std::fs::create_dir_all(to.parent().unwrap_or(&gj)).map_err(|e| e.to_string())?;
                std::fs::rename(&from, &to).or_else(|_| std::fs::copy(&from, &to).map(|_| ())).map_err(|e| e.to_string())?;
            }
        }
    }
    Ok((gx, gj))
}

// ---- Niagara files in an older layout than their date says ----
// A mod written after a game update can still carry Niagara files in the old layout: an update made by repakxtra
// 0.17.0 with the old USMAP, or an old mod installed again. Its date says current, so the date check misses it and the
// game crashes on it (FlamingBPVFX, 2026-10-23). Every one of its Niagara systems is read with today's USMAP: one that only
// an older build's reads is in an older layout (xtra_old_layout.rs). Each answer is kept per mod
// file and USMAP, so a mod is decoded once.

pub(crate) fn layout_store() -> PathBuf {
    crate::app_dir().join("repakxtra-vfx-layout-v2.json") // v2: an older layout is read from the file, never told from an edit
}

/// The mod file, game build, mappings, and parser must all match before reusing a layout verdict.
fn layout_key(mod_path: &Path, usmap: &str, game_paks: &Path) -> Option<String> {
    layout_key_in(mod_path, &layout_build(usmap, game_paks)?)
}

#[test]
fn incomplete_stock_has_no_scan_key() {
    let tmp = tempfile::tempdir().unwrap();
    let toc = tmp.path().join("pakchunk0-Windows.utoc");
    std::fs::write(&toc, b"toc").unwrap();
    assert!(layout_key(&toc, "", tmp.path()).is_none());
    assert!(crate::xtra_anims::scan_id(tmp.path()).is_none());
    assert!(crate::xtra_vfx::vanilla_dir(&tmp.path().to_string_lossy(), "").is_none());
    std::fs::write(toc.with_extension("ucas"), b"payload").unwrap();
    assert!(layout_key(&toc, "", tmp.path()).is_some());
    assert!(crate::xtra_anims::scan_id(tmp.path()).is_some());
    assert!(crate::xtra_vfx::vanilla_dir(&tmp.path().to_string_lossy(), "").is_some());
}

/// The mappings', parser's and game build's part of a layout key: the same for every mod, so a scan works it out once.
fn layout_build(usmap: &str, game_paks: &Path) -> Option<String> {
    Some(format!("{}|{}", crate::xtra_vfx::usmap_hash(usmap), crate::xtra_vfx::build_hash(game_paks)?))
}

/// "path|version|files|build". v3: every file of the mod is in it, so a replaced .pak or .ucas is another mod.
pub(crate) fn layout_key_in(utoc: &Path, build: &str) -> Option<String> {
    let files = crate::xtra_vfx::files_id(utoc)?.replace('|', "+");
    Some(format!("{}|v3|{files}|{build}", utoc.to_string_lossy().to_lowercase().replace('\\', "/")))
}

pub(crate) fn load_layouts() -> HashMap<String, bool> {
    crate::xtra_datadir::read_store(&layout_store()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save_layouts(cache: &HashMap<String, bool>) {
    let _ = std::fs::write(layout_store(), serde_json::to_string(cache).unwrap_or_default());
}

/// What known_old_layout reads, once per command: the saved USMAP's and the game's part of the key, and the answers.
pub(crate) fn known_layouts(paks: &Path) -> Option<(String, HashMap<String, bool>)> {
    let usmap = crate::vfx_updater::commands::saved_usmap_path()?;
    Some((layout_build(&usmap, paks)?, load_layouts()))
}

/// Whether a mod (its .pak, .bak_repak or .utoc) was found to carry Niagara files in an older layout, under the saved
/// USMAP (xtra_broken). `known`: known_layouts.
pub(crate) fn known_old_layout(mod_path: &Path, known: &Option<(String, HashMap<String, bool>)>) -> bool {
    // game layouts only move forward: this file found in an older layout under any earlier build or USMAP still is one
    // (its key's build part changes with every game update, and no scan runs while the USMAP is behind the game)
    known.as_ref().is_some_and(|(build, all)| {
        layout_key_in(&crate::xtra_bundle::companion(mod_path, "utoc"), build).is_some_and(|k| {
            let file = &k[..k.len() - build.len()]; // "path|version|files|"
            // this decoder's own answer for this game first: an earlier one's finding holds only until it has looked
            all.get(&k).copied().unwrap_or_else(|| all.iter().any(|(key, old)| *old && key.starts_with(file)))
        })
    })
}

/// Whether the check of `probes` that just failed in `work` fails the same way next time: one of the mod's copies does not load,
/// beside the game's own copies of the same packages, which do (xtra_unjudged.rs repeats).
async fn cannot_load(game_paks: &str, usmap: &str, probes: &[String], work: &Path, vanilla: &Path) -> bool {
    let x = work.join("layout_extract");
    let Ok(counts) = crate::xtra_old_layout::raw_alone(&x, probes, usmap, &work.join("older")).await else { return false };
    let bad: Vec<String> = probes.iter().zip(counts).filter(|(_, n)| n.is_none()).map(|(p, _)| p.clone()).take(3).collect();
    !bad.is_empty()
        && game_copies(game_paks, usmap, &bad, work, vanilla, &crate::vfx_updater::progress::NoOpProgressSink).await.is_ok()
        && crate::xtra_unjudged::repeats(usmap, work, vanilla, &bad).await
}

/// Whether any of `rels` (the mod's Niagara systems, package paths without extension) is in an older layout than the game's. One
/// that cannot be read makes the answer unknown (an error), never "current". `extracted`: the run's own extract of the mod,
/// else they are extracted from the mod's container.
async fn old_layout_of(game_paks: &str, usmap: &str, mod_utoc: &Path, rels: &[String], extracted: Option<&Path>, work: &Path) -> Result<bool, String> {
    let t = std::time::Instant::now();
    let x = match extracted {
        Some(dir) if rels.iter().all(|r| dir.join(format!("{r}.uasset")).exists()) => dir.to_path_buf(),
        _ => {
            // with no container to read, the extract hands back the game's own copies, which always look current
            if !mod_utoc.is_file() {
                return Err(format!("{} is not there", mod_utoc.display()));
            }
            let x = work.join("layout_extract");
            let _ = std::fs::remove_dir_all(&x);
            // only what the container lists: for a hybrid mod's .pak half the extract hands back the game's own copy
            let u = mod_utoc.to_path_buf();
            let listed: std::collections::HashSet<String> = tokio::task::spawn_blocking(move || crate::utoc_utils::try_read_utoc(&u)).await.map_err(|e| e.to_string())??.iter().map(|e| crate::xtra_broken::match_key(&e.file_path)).collect();
            let here: Vec<&String> = rels.iter().filter(|r| listed.contains(&crate::xtra_broken::match_key(&format!("{r}.uasset")))).collect();
            let req = crate::vfx_updater::uasset_tool::VfxUatRequest {
                action: "extract_iostore_legacy",
                game_paks: Some(game_paks.to_string()),
                mod_path: Some(mod_utoc.to_string_lossy().to_string()),
                output_path: Some(x.to_string_lossy().to_string()),
                filter_patterns: Some(here.iter().map(|r| filter_of(r)).collect()),
                with_deps: Some(false),
                ..Default::default()
            };
            if !here.is_empty() {
                let r = crate::vfx_updater::uasset_tool::run_vfx_uat_request(&PathBuf::new(), &req).await?;
                if !r.success {
                    return Err(format!("the mod's copy could not be read: {}", r.message));
                }
            }
            if here.len() < rels.len() {
                std::fs::create_dir_all(&x).map_err(|e| e.to_string())?;
                let (u, to) = (mod_utoc.to_path_buf(), x.clone());
                tokio::task::spawn_blocking(move || crate::xtra_vfx::pak_half(&u, &to)).await.map_err(|e| e.to_string())??;
            }
            x
        }
    };
    let old = crate::xtra_old_layout::in_older_layout(game_paks, usmap, &x, rels, &work.join("older"), &crate::xtra_old_layout::EFFECTS, true).await;
    eprintln!("[niagara timing] old-layout check {:.1}s ({} systems{})", t.elapsed().as_secs_f64(), rels.len(), if old.as_ref().is_ok_and(|o| !o.0.is_empty()) { ", old" } else { "" });
    Ok(!old?.0.is_empty())
}

/// A mod file's path as a package path without extension, from "Marvel/Content/" on.
pub(crate) fn package_rel(file: &str) -> String {
    let f = file.replace('\\', "/");
    let f = f.find("Marvel/Content/").map_or(f.as_str(), |i| &f[i..]).to_string();
    rel_no_ext(&f)
}

/// The Niagara systems (NS_) among a mod's files that the game also has: the ones the Mod Updater can rebuild.
/// shortcut: one of the mod's own is not looked at, nothing here could rebuild it. Say so in the badge if one ever crashes
pub(crate) fn probe_files(paks: &Path, files: &[String]) -> Vec<String> {
    let ns: Vec<String> = files
        .iter()
        .filter(|f| {
            let n = f.replace('\\', "/").rsplit('/').next().unwrap_or_default().to_ascii_lowercase();
            n.starts_with("ns_") && n.ends_with(".uasset")
        })
        .cloned()
        .collect();
    crate::xtra_broken::rewritten_since(paks, &ns, 0).unwrap_or_default()
}

/// Keeps an answer. "Current" takes back what earlier readings of the same file said, or it would show again with the next game
/// build until that one is read.
pub(crate) fn settle(cache: &mut HashMap<String, bool>, key: String, old: bool) {
    if !old {
        let file: String = key.splitn(4, '|').take(3).map(|p| format!("{p}|")).collect(); // "path|version|files|"
        cache.retain(|k, v| !*v || !k.starts_with(&file));
    }
    cache.insert(key, old);
}

/// Whether an answer may be kept: "current" only by the game's whole list, with a part of it not every system was looked at.
fn keep(old: bool, paks: &Path) -> bool {
    old || crate::xtra_broken::asset_list_complete(paks)
}

pub(crate) static SCANNING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Checks the VFX mods among `mod_paths` not checked yet (under the saved USMAP, when it matches the game) and returns
/// how many were found in an older layout. Skipped while the VFX Updater runs or another scan does.
#[tauri::command]
pub async fn xtra_vfx_layout_scan(app: tauri::AppHandle, mod_paths: Vec<String>, state: tauri::State<'_, std::sync::Arc<std::sync::Mutex<crate::AppState>>>) -> Result<usize, String> {
    let (state, to) = (state.inner().clone(), app.clone());
    crate::xtra_vfx::answered(to, async move {
    let Some(_one) = crate::xtra_vfx::turn(&SCANNING).await else {
        crate::xtra_vfx::note_stopped();
        return Ok(0);
    };
    let mods_dir = state.lock().unwrap().game_path.clone();
    let Some(paks) = mods_dir.ancestors().find(|p| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("Paks"))).map(Path::to_path_buf) else { return Ok(0) };
    let Some(usmap) = crate::vfx_updater::commands::saved_usmap_path().filter(|u| Path::new(u).is_file() && usmap_matches(u, &paks)) else { return Ok(0) };
    let game_paks = paks.to_string_lossy().to_string();
    let Some(generation) = crate::xtra_vfx::build_hash(&paks) else { return Ok(0) };
    let vanilla = crate::xtra_vfx::vanilla_for(&generation, &usmap);
    let mut cache = load_layouts();
    let mut unjudged = crate::xtra_unjudged::load(&crate::xtra_unjudged::store());
    let build = format!("{}|{generation}", crate::xtra_vfx::usmap_hash(&usmap));
    let mut found = 0;
    // First the mods with work left (cheap: file dates and cached details), so the progress counts those and not the list
    let mut todo = Vec::new();
    let mod_paths = crate::xtra_vfx::with_work(mod_paths, |path| {
        let utoc = crate::xtra_bundle::companion(path, "utoc");
        layout_key_in(&utoc, &build).is_some_and(|key| !cache.contains_key(&key) && !crate::xtra_unjudged::given_up(&unjudged, &crate::xtra_unjudged::key(&key, &utoc)))
            && crate::compute_mod_details(&path.to_path_buf(), &state).is_ok_and(|d| d.category == "VFX" && !d.unread())
    });
    for p in mod_paths {
        if crate::xtra_vfx::held() {
            crate::xtra_vfx::note_stopped();
            break;
        }
        let path = PathBuf::from(&p);
        if crate::xtra_builtins::in_folder(&path) {
            continue; // built-ins: xtra_builtins judges them by the game build they were made for, never these checks
        }
        let utoc = crate::xtra_bundle::companion(&path, "utoc");
        let Some(key) = layout_key_in(&utoc, &build) else { continue };
        let asked = crate::xtra_unjudged::key(&key, &utoc);
        if cache.contains_key(&key) || crate::xtra_unjudged::given_up(&unjudged, &asked) {
            continue;
        }
        let (st, pc) = (state.clone(), path.clone());
        let details = crate::xtra_vfx::unless_held(tauri::async_runtime::spawn_blocking(move || crate::compute_mod_details(&pc, &st).ok())).await;
        let Some(d) = details.and_then(|r| r.ok().flatten()).filter(|d| d.category == "VFX" && !d.unread()) else { continue };
        let probes: Vec<String> = probe_files(&paks, &d.files).iter().map(|f| crate::xtra_unjudged::written_rel(&package_rel(f))).collect();
        if probes.is_empty() {
            if keep(false, &paks) && !d.unlisted && crate::xtra_vfx::pak_listed(&utoc) && layout_key_in(&utoc, &build).as_ref() == Some(&key) {
                cache.insert(key, false);
            }
            continue;
        }
        todo.push((path, utoc, key, asked, probes, !d.unlisted));
    }
    save_layouts(&cache);
    let total = todo.len();
    // each run its own: what is left in it after a check says whether that check failed for good
    let work = crate::xtra_vfx::run_work_dir("xlayout")?;
    for (i, (path, utoc, key, asked, probes, whole)) in todo.into_iter().enumerate() {
        // asked only before the tool runs: a mod with nothing to read never counts as work left
        if !crate::xtra_vfx::background_may_run() {
            break; // an update uses the same tool: the rest waits for the next scan
        }
        crate::xtra_broken::scan_progress(&app, "effects", i, total, &path);
        let _ = std::fs::remove_dir_all(&work); // nothing of the mod before it
        let check = old_layout_of(&game_paks, &usmap, &utoc, &probes, None, &work);
        let miss = if uasset_toolkit::trace::enabled() && key.strip_suffix(&build).is_some_and(|prefix| cache.keys().any(|k| k.starts_with(prefix))) {
            "effects-game-changed"
        } else {
            "effects-key-absent"
        };
        let Some(outcome) = crate::xtra_vfx::unless_stopped(uasset_toolkit::trace::scan(&utoc, miss, check)).await else { break };
        match outcome {
            Ok(_) if layout_build(&usmap, &paks).as_ref() != Some(&build) => break, // the next scan reads the rest
            Ok(_) if layout_key_in(&utoc, &build).as_ref() != Some(&key) => {} // replaced while it was read: the next scan reads the new one
            Ok(old) => {
                found += usize::from(old);
                if old || (whole && keep(old, &paks) && crate::xtra_vfx::pak_listed(&utoc)) {
                    settle(&mut cache, key, old);
                }
            }
            Err(e) => {
                log::warn!("[vfx layout] {}: {e}", utoc.display());
                // it decodes once more: asked again, the game may have started meanwhile. Counted only for the files it was
                // decoded from
                let again = match crate::xtra_vfx::background_may_run() {
                    true => crate::xtra_vfx::unless_stopped(uasset_toolkit::trace::scan(&utoc, "effects-decode-failed", cannot_load(&game_paks, &usmap, &probes, &work, &vanilla))).await,
                    false => None,
                };
                let Some(again) = again else { break };
                if again && crate::xtra_unjudged::key(&key, &utoc) == asked {
                    crate::xtra_unjudged::note(&mut unjudged, asked);
                    crate::xtra_unjudged::save(&crate::xtra_unjudged::store(), &unjudged);
                }
            }
        }
        save_layouts(&cache);
    }
    crate::xtra_vfx::drop_work(work);
    Ok(found)
    })
    .await
}

/// For a run: the mod's Niagara files (paths inside the mod, as `files` gives them) to rebuild although its date says
/// current, because they are in an older layout (pipeline.ts). Cached like the scan.
#[tauri::command]
pub async fn xtra_vfx_old_layout(mod_path: String, game_paks: String, usmap_path: String, files: Vec<String>, mod_extract: Option<String>) -> Result<Vec<String>, String> {
    // the background scan writes the same game cache (game_copies): its probe in flight finishes first, then it stops
    // (it sees the run's lock) and waits for the next scan
    let _scan = SCANNING.lock().await;
    let utoc = PathBuf::from(&mod_path);
    if !usmap_matches(&usmap_path, Path::new(&game_paks)) {
        return Ok(Vec::new());
    }
    // the game set in Setup, never one guessed from the mod's folder: a mod chosen from Downloads is checked too
    let paks = Path::new(&game_paks);
    let have = crate::xtra_broken::rewritten_since(paks, &files, 0).unwrap_or_default();
    let probes: Vec<String> = probe_files(paks, &have).iter().map(|f| crate::xtra_unjudged::written_rel(&package_rel(f))).collect();
    if !crate::xtra_broken::asset_list_complete(paks) && probes.len() < files.iter().filter(|f| f.rsplit(['/', '\\']).next().is_some_and(|n| n.to_ascii_lowercase().starts_with("ns_"))).count() {
        // one that is not on the list may be the game's all the same: not checked is not "none stale" (pipeline.ts stops the update)
        return Err("one of the game's files could not be read".into());
    }
    if probes.is_empty() {
        return Ok(Vec::new());
    }
    let key = layout_key(&utoc, &usmap_path, paks).ok_or("The mod or game files are incomplete.")?;
    let mut cache = load_layouts();
    let old = match cache.get(&key) {
        Some(v) => *v,
        None => {
            let work = std::env::temp_dir().join("repak-x").join("xlayout-run");
            let v = old_layout_of(&game_paks, &usmap_path, &utoc, &probes, mod_extract.as_deref().map(Path::new), &work).await;
            let _ = std::fs::remove_dir_all(&work);
            match v {
                Ok(v) => {
                    if keep(v, paks) && layout_key(&utoc, &usmap_path, paks).as_ref() == Some(&key) {
                        settle(&mut cache, key, v);
                        save_layouts(&cache);
                    }
                    v
                }
                // could not tell: rebuilt to be safe (the Niagara step leaves out what it cannot carry), not cached
                Err(e) => {
                    log::warn!("[vfx layout] {}: {e}", utoc.display());
                    true
                }
            }
        }
    };
    Ok(if old { have } else { Vec::new() })
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct NiagaraFile {
    /// Its path inside the mod, as given
    file: String,
    /// Value tables carried (0 when it was not carried)
    edits: usize,
    /// Why it stays left out
    error: Option<String>,
    /// That reason may pass (a download, a read or a write that failed), so the update stays partial and is tried again,
    /// rather than the mod's edits being given up for the game's own for good
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    retry: bool,
}

#[derive(Serialize, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct NiagaraRun {
    /// False when the USMAP is older than the game: the game's new Niagara files cannot be read yet
    ready: bool,
    why: Option<String>,
    /// The build whose USMAP read the mod's files
    old_build: Option<u64>,
    files: Vec<NiagaraFile>,
}

impl NiagaraRun {
    /// The answer of files told without the tool: each with its edits, or why it stays left out for good.
    pub(crate) fn told(old_build: Option<u64>, files: Vec<(String, Result<usize, String>)>) -> NiagaraRun {
        let files = files.into_iter().map(|(file, r)| NiagaraFile { file, edits: r.as_ref().copied().unwrap_or(0), error: r.err(), retry: false }).collect();
        NiagaraRun { ready: true, why: None, old_build, files }
    }
}

#[derive(Clone)]
struct EffectFolders {
    source: PathBuf,
    out: PathBuf,
    work: PathBuf,
    game: PathBuf,
    game_json: PathBuf,
}

type EffectOutcome = Result<usize, (String, bool)>;

fn effect_roots(rels: &[String], dirs: &EffectFolders) -> Option<Vec<Vec<String>>> {
    let mut seen = std::collections::HashSet::new();
    let mut dependencies = std::collections::HashSet::new();
    let mut classes = Vec::with_capacity(rels.len());
    for rel in rels {
        if !seen.insert(rel.to_ascii_lowercase()) {
            return None;
        }
        let header = std::fs::read(dirs.source.join(format!("{rel}.uasset"))).ok()?;
        classes.push(crate::xtra_legacy::effect_classes(&header, &mut dependencies)?);
    }
    // A package found above the staging folder can supply its own schemas to the shared batch mappings.
    for dependency in dependencies {
        if !dependency.is_ascii() {
            return None;
        }
        let relative = dependency.get(6..)?;
        if relative.starts_with(['/', '\\']) || !crate::xtra_extract::safe_entry(relative) {
            return None;
        }
        let file = format!("{relative}.uasset");
        let inside = Path::new(&file);
        let first = inside.iter().next()?;
        for dir in dirs.work.ancestors() {
            if dir.join(inside).try_exists().ok()? {
                return None;
            }
            if dir.file_name().is_some_and(|n| n.eq_ignore_ascii_case(first))
                && dir.join(inside.iter().skip(1).collect::<PathBuf>()).try_exists().ok()? {
                return None;
            }
            if dir.file_name().is_some_and(|n| n.to_string_lossy().starts_with("Content")) {
                let content = dir.with_file_name("Content");
                if content.join(inside).try_exists().ok()? {
                    return None;
                }
            }
        }
    }
    Some(classes)
}

async fn rebuild_effects(
    rels: &[String], dirs: EffectFolders, current: Option<&str>, candidates: Option<Vec<OlderUsmap>>,
    native: Option<(PathBuf, PathBuf, PathBuf)>, emit: &(impl Fn(usize, String) + Sync), progress: &dyn VfxProgressSink,
) -> Result<Vec<EffectResult>, String> {
    let mut results: Vec<_> = rels.iter().map(|r| {
        let have = dirs.game_json.join(format!("{r}.json")).is_file() && dirs.game.join(format!("{r}.uasset")).is_file();
        let why = if !have { Some("The game's copy could not be read") } else if candidates.is_none() { Some("The list of older game mappings could not be read") } else { None };
        EffectResult { outcome: why.map(|why| Err((why.into(), true))), ..Default::default() }
    }).collect();
    let mut read_any = false;
    std::fs::create_dir_all(&dirs.work).map_err(|e| e.to_string())?;
    let staged = tempfile::tempdir_in(&dirs.work).map_err(|e| e.to_string())?;
    let candidates = candidates.unwrap_or_default();
    let count = candidates.len() + usize::from(current.is_some());
    let mut roots = None;
    let mut tried = Vec::<(u16, crate::xtra_native_route::Schema)>::new();
    let maps = current.into_iter().map(|_| None).chain(candidates.into_iter().map(Some));
    for (n, candidate) in maps.enumerate() {
        let pending: Vec<_> = rels.iter().zip(&results).enumerate().filter(|(_, (_, r))| r.outcome.is_none()).map(|(i, (rel, _))| (i, rel.clone())).collect();
        if pending.is_empty() {
            break;
        }
        emit(rels.len() - pending.len(), format!("Finding the build the effects were made for ({} of {count})", n + 1));
        let map = match candidate {
            Some(c) => c.fetch().await,
            None => current.map(str::to_owned),
        };
        let Some(map) = map else {
            for (i, _) in pending { results[i].unavailable = true; }
            continue;
        };
        let build = usmap_build(&map);
        read_any = true;
        let timed = cfg!(test) && std::env::var_os("REPAKXTRA_TIMING").is_some();
        let start = || timed.then(std::time::Instant::now);
        let seconds = |from: Option<std::time::Instant>| from.map_or(0.0, |t| t.elapsed().as_secs_f64());
        let started = start();
        let asked = pending.len();
        let mut left: Vec<String> = pending.iter().map(|(_, rel)| rel.clone()).collect();
        if let Some((paks, now, toc)) = native.clone() {
            let (old, asked) = (PathBuf::from(&map), left.clone());
            let refused = tauri::async_runtime::spawn_blocking(move || crate::xtra_native_route::refusals(&paks, &old, &now, &toc, &asked)).await.map_err(|e| e.to_string())?;
            left = pending.iter().zip(refused.into_iter().chain(std::iter::repeat(None))).filter_map(|((i, rel), why)| {
                let Some(why) = why else { return Some(rel.clone()) };
                results[*i].checked::<()>(Err(Reject { why, kind: RejectKind::Values }));
                None
            }).collect();
        }
        let refusal_secs = seconds(started);
        if left.is_empty() {
            if timed { eprintln!("[niagara mapping] {build:?} asked={asked} convert=0 refusal={refusal_secs:.3}s"); }
            continue;
        }
        let stage_started = start();
        let roots = roots.get_or_insert_with(|| if count > 1 { effect_roots(rels, &dirs) } else { None });
        let bit = u32::try_from(n).ok().and_then(|n| 1u16.checked_shl(n)).unwrap_or_default();
        let checked = roots.as_ref().filter(|_| bit != 0).and_then(|_| crate::xtra_native_route::Schema::for_effects(Path::new(&map)));
        let mut reads = HashMap::<(u16, &[String]), bool>::new();
        let convert: Vec<_> = if let (Some(roots), Some((schema, _))) = (roots.as_ref(), checked.as_ref()) {
            let left_set: std::collections::HashSet<_> = left.iter().collect();
            pending.iter().filter(|(i, rel)| left_set.contains(rel) && !tried.iter().any(|(old, previous)| {
                results[*i].read_with & old != 0 && *reads.entry((*old, &roots[*i]))
                    .or_insert_with(|| schema.same_effect_read(previous, &roots[*i]))
            })).map(|(_, rel)| rel.clone()).collect()
        } else {
            left.clone()
        };
        let converting = convert.len();
        let reused = left.len() - converting;
        if convert.is_empty() {
            if timed { eprintln!("[niagara mapping] {build:?} asked={asked} convert=0 reused={reused} refusal={refusal_secs:.3}s"); }
            continue;
        }
        let temp = tempfile::tempdir_in(&dirs.work).map_err(|e| e.to_string())?;
        let (input, json) = (temp.path().join("mod"), temp.path().join("mod_json"));
        stage_links(&dirs.source, &input, &left)?;
        if reused != 0 {
            std::fs::write(input.join("uasset_list.txt"), convert.join("\n")).map_err(|e| e.to_string())?;
        }
        let stage_secs = seconds(stage_started);
        let convert_started = start();
        let error = crate::vfx_updater::uasset_tool::convert_json_batch(&PathBuf::new(), &map, &input.to_string_lossy(), &json.to_string_lossy(), progress).await.err();
        let convert_secs = seconds(convert_started);
        let carry_started = start();
        let mut names = HashMap::new();
        for rel in &left { *names.entry(rel.rsplit('/').next().unwrap_or(rel).to_lowercase()).or_insert(0) += 1; }
        let (batch, rels, stage) = (dirs.clone(), rels.to_vec(), staged.path().to_path_buf());
        let left: std::collections::HashSet<String> = convert.into_iter().collect();
        let read_bit = if checked.is_some() { bit } else { 0 };
        results = tauri::async_runtime::spawn_blocking(move || {
            use crate::vfx_updater::uasset_tool::{JsonRead, reread_json};
            use rayon::prelude::*;
            let mut results = results;
            rels.par_iter().zip(&mut results).enumerate().filter(|(_, (r, _))| left.contains(*r)).for_each(|(i, (r, result))| {
                let path = json.join(format!("{r}.json"));
                let m = match read_json(&path).ok().filter(|json| json["Exports"].is_array()) {
                    Some(json) => json,
                    None => {
                        let name = r.rsplit('/').next().unwrap_or(r);
                        let unique = names.get(&name.to_lowercase()) == Some(&1);
                        let asset = input.join(format!("{r}.uasset"));
                        match tauri::async_runtime::block_on(reread_json(&map, &asset, &path, error.as_ref(), unique)) {
                            JsonRead::Decoded(json) => json,
                            JsonRead::Rejected => { result.read_with |= read_bit; return; }
                            JsonRead::Unavailable => { result.unavailable = true; return; }
                        }
                    }
                };
                result.read_with |= read_bit;
                let g = match read_json(&batch.game_json.join(format!("{r}.json"))) {
                    Ok(g) => g,
                    Err(e) => { result.outcome = Some(Err((e, true))); return }
                };
                let read = || -> Result<_, String> {
                    let (mb, _) = read_package(&batch.source.join(format!("{r}.uasset")))?;
                    let (gb, head) = read_package(&batch.game.join(format!("{r}.uasset")))?;
                    Ok((mb, gb, head))
                };
                let (mb, gb, head) = match read() {
                    Ok(package) => package,
                    Err(e) => { result.outcome = Some(Err((e, true))); return }
                };
                let attempt = carry(&m, &g, &mb, &gb, is_atlas(r));
                if attempt.as_ref().is_err_and(Reject::missing_export) {
                    result.outcome = Some(attempt.map(|(_, edits)| edits).map_err(|e| (e.why, false)));
                } else if let Some((bytes, edits)) = result.checked(attempt) {
                    let candidate = ProvenEffect { staged: stage.join(i.to_string()), build, head, edits };
                    if let Err(e) = result.consider(bytes, candidate) {
                        result.outcome = Some(Err((format!("Could not check the rebuilt effect ({e})"), true)));
                    }
                }
            });
            results
        }).await.map_err(|e| e.to_string())?;
        if let Some((schema, _)) = checked {
            tried.push((read_bit, schema));
        }
        if timed {
            let carry_secs = seconds(carry_started);
            eprintln!("[niagara mapping] {build:?} asked={asked} convert={converting} reused={reused} roots={} mapped={} refusal={refusal_secs:.3}s stage={stage_secs:.3}s json={convert_secs:.3}s carry={carry_secs:.3}s", roots.is_some(), read_bit != 0);
        }
    }
    for (rel, r) in rels.iter().zip(&mut results) {
        if r.outcome.is_some() { continue }
        if r.should_retry() {
            let why = if read_any { "Some game mappings could not be checked for this effect" } else { "No mappings for an older game build could be downloaded" };
            r.outcome = Some(Err((why.into(), true)));
        } else if let Some(c) = r.candidate.take() {
            let written = std::fs::read(c.staged).and_then(|b| write_effect(&dirs, rel, &b, c.head));
            if written.is_ok() { r.build = c.build; }
            r.outcome = Some(written.map(|()| c.edits).map_err(|e| (format!("Could not be written ({e})"), true)));
        } else {
            let why = r.refusal.take().map_or_else(|| "No known game mappings could read this effect".into(), |e| e.why);
            r.outcome = Some(Err((why, false)));
        }
    }
    Ok(results)
}

fn write_effect(dirs: &EffectFolders, rel: &str, bytes: &[u8], head: usize) -> std::io::Result<()> {
    let to = dirs.out.join(rel);
    std::fs::create_dir_all(to.parent().unwrap_or(&dirs.out))?;
    let bulk = dirs.game.join(rel).with_extension("ubulk");
    let written = std::fs::write(to.with_extension("uasset"), &bytes[..head])
        .and_then(|_| std::fs::write(to.with_extension("uexp"), &bytes[head..]))
        .and_then(|_| if bulk.exists() { std::fs::copy(&bulk, to.with_extension("ubulk")).map(|_| ()) } else { Ok(()) });
    if written.is_err() {
        ["uasset", "uexp", "ubulk"].iter().for_each(|x| { let _ = std::fs::remove_file(to.with_extension(x)); });
    }
    written
}

/// Carries the mod's edits of `files` (Niagara packages inside `mod_extract`, cooked for an older game build) onto the
/// game's new copies, and writes each carried one into `out`. `vanilla` caches the game's copies per build and USMAP.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn run(game_paks: &str, usmap: &str, mod_extract: &Path, files: &[String], out: &Path, work: &Path, vanilla: &Path, mod_utoc: Option<&Path>, progress: &dyn VfxProgressSink) -> Result<NiagaraRun, String> {
    let Some(build) = usmap_build(usmap) else {
        return Ok(NiagaraRun { why: Some("The USMAP's game build is not in its name".into()), ..Default::default() });
    };
    // a USMAP behind the game still reads the files no newer patch rewrote (xtra_broken.rs changed_since_usmap)
    let changed = crate::xtra_broken::changed_since_usmap(Path::new(game_paks), usmap, files).map_or(files.len().max(1), |c| c.len());
    if changed > 0 {
        let game = crate::xtra_vfx::game_cl(Path::new(game_paks)).unwrap_or(0);
        return Ok(NiagaraRun { why: Some(format!("The USMAP is for build {build} and the game is on {game}, whose update changed {changed} of these Niagara files")), ..Default::default() });
    }
    let rels: Vec<String> = files.iter().map(|f| rel_no_ext(f)).collect();
    let emit = |n: usize, msg: String| progress.emit(VfxPipelineProgress { stage: "Rebuilding Niagara effects".into(), step: 7, current: n, total: rels.len(), message: msg });

    let t = std::time::Instant::now();
    let lap = |what: &str, since: &mut std::time::Instant| { eprintln!("[niagara timing] {what} {:.1}s", since.elapsed().as_secs_f64()); *since = std::time::Instant::now(); };
    let mut since = std::time::Instant::now();
    // the game's copies, read with today's USMAP (kept for the next mod)
    emit(0, "Reading the game's Niagara files".into());
    let (gx, gj) = game_copies(game_paks, usmap, &rels, work, vanilla, progress).await?;
    lap("game copies", &mut since);
    let current = usmap_behind(usmap, Path::new(game_paks)).is_some().then_some(usmap);
    let candidates = match mappings_before(build).await {
        Some(all) => Some(older_among(&all, None, OLDER_DEPTH).await),
        None => None,
    };
    let native = mod_utoc.filter(|_| crate::xtra_native_route::enabled()).map(|p| (PathBuf::from(game_paks), PathBuf::from(usmap), p.to_path_buf()));
    let dirs = EffectFolders { source: mod_extract.into(), out: out.into(), work: work.into(), game: gx, game_json: gj };
    let done = rebuild_effects(&rels, dirs, current, candidates, native, &emit, progress).await?;
    let mut builds = done.iter().filter_map(|r| r.build);
    let old_build = builds.next().filter(|b| builds.all(|other| other == *b));
    let files = files.iter().cloned().zip(done).map(|(file, r)| match r.outcome.unwrap_or_else(|| Err(("The mod's copy could not be read".into(), true))) {
        Ok(edits) => NiagaraFile { file, edits, error: None, retry: false },
        Err((why, retry)) => NiagaraFile { file, edits: 0, error: Some(why), retry },
    }).collect::<Vec<_>>();
    let rebuilt = files.iter().filter(|f| f.error.is_none()).count();
    emit(rels.len(), format!("Rebuilt {rebuilt} of {}", rels.len()));
    lap("carry", &mut since);
    eprintln!("[niagara timing] step 7 total {:.1}s", t.elapsed().as_secs_f64());
    Ok(NiagaraRun { ready: true, why: None, old_build, files })
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn xtra_vfx_niagara(window: Window, game_paks: String, usmap_path: String, mod_extract: String, files: Vec<String>, final_uassets: String, stage_dir: String, vanilla_extract: String, mod_path: Option<String>, quiet: Option<bool>) -> Result<NiagaraRun, String> {
    let vanilla = Path::new(&vanilla_extract).parent().map(Path::to_path_buf).ok_or("No cache folder")?;
    for p in [Path::new(&final_uassets), Path::new(&stage_dir), &vanilla] { crate::xtra_lock::output(p).map_err(crate::xtra_lock::plain)? }
    let work = Path::new(&stage_dir).join("niagara");
    let _scan = SCANNING.lock().await; // as xtra_vfx_old_layout: never beside the background scan on the game cache
    // quiet: it runs beside the update's earlier steps (pipeline.ts), whose own progress the row shows
    let (shown, silent) = (TauriVfxProgressSink::new(&window), crate::vfx_updater::progress::NoOpProgressSink);
    let progress: &dyn VfxProgressSink = if quiet == Some(true) { &silent } else { &shown };
    run(&game_paks, &usmap_path, Path::new(&mod_extract), &files, Path::new(&final_uassets), &work, &vanilla, mod_path.as_deref().map(Path::new), progress).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn unavailable_mapping_list_is_not_a_completed_search() {
        let root = tempfile::tempdir().unwrap();
        let p = root.path();
        std::fs::write(p.join("effect.json"), "{}").unwrap();
        std::fs::write(p.join("effect.uasset"), "stock").unwrap();
        let dirs = EffectFolders { source: p.into(), out: p.join("out"), work: p.join("work"), game: p.into(), game_json: p.into() };
        let outcome = |r: Vec<EffectResult>| r.into_iter().next().unwrap().outcome.unwrap().unwrap_err().1;
        let progress = crate::vfx_updater::progress::NoOpProgressSink;
        let effects = ["effect".into()];
        assert!(outcome(rebuild_effects(&effects, dirs.clone(), None, None, None, &|_, _| {}, &progress).await.unwrap()));
        assert!(!outcome(rebuild_effects(&effects, dirs, None, Some(vec![]), None, &|_, _| {}, &progress).await.unwrap()));
    }

    #[test]
    fn only_a_whole_path_that_brought_nothing_is_asked_again_by_name() {
        let rels: Vec<String> = ["Marvel/Content/A/MI_X", "Marvel/Content/B/MI_Y", "MarvelGAS/Marvel/C/MI_Z"].map(String::from).to_vec();
        assert_eq!(by_name_again(&rels, |r| r.ends_with("MI_X")), vec!["B/MI_Y".to_string()], "a folder-and-name one already went by name");
        assert!(by_name_again(&rels, |_| true).is_empty());
        assert_eq!(filter_of(&rels[0]), "Marvel/Content/A/MI_X.uasset");
        assert_eq!(filter_of(&rels[2]), "C/MI_Z");
    }
    use serde_json::json;

    #[test]
    fn a_file_named_twice_is_linked_once() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        std::fs::create_dir_all(&from).unwrap();
        std::fs::write(from.join("MI_A.uasset"), b"asset").unwrap();
        // without the skip, the second pass copied the file onto its own hard link, which Windows refuses
        stage_links(&from, &to, &["MI_A".to_string(), "MI_A".to_string()]).unwrap();
        assert_eq!(std::fs::read(to.join("MI_A.uasset")).unwrap(), b"asset");
        assert_eq!(std::fs::read(from.join("MI_A.uasset")).unwrap(), b"asset", "the source is untouched");
    }

    #[test]
    fn stage_lists_only_existing_uassets() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        std::fs::create_dir_all(&from).unwrap();
        std::fs::write(from.join("MI_A.uasset"), b"asset").unwrap();
        stage(&from, &to, &["MI_A".to_string(), "Content/Missing".to_string()], true).unwrap();
        assert_eq!(std::fs::read_to_string(to.join("uasset_list.txt")).unwrap(), "MI_A");
    }

    #[test]
    fn a_current_answer_takes_the_same_files_earlier_ones_back() {
        let mut cache = HashMap::from([("c:/a.utoc|10|20|u1|b1".to_string(), true), ("c:/a.utoc|11|20|u1|b1".to_string(), true), ("c:/a2.utoc|10|20|u1|b1".to_string(), true)]);
        settle(&mut cache, "c:/a.utoc|10|20|u2|b2".into(), false);
        assert!(!cache.contains_key("c:/a.utoc|10|20|u1|b1") && cache.len() == 3, "{cache:?}");
        settle(&mut cache, "c:/a2.utoc|10|20|u2|b2".into(), true);
        assert_eq!(cache.len(), 4, "old stays old");
    }

    #[test]
    fn a_niagara_answer_holds_only_for_the_files_it_was_read_from() {
        let dir = tempfile::tempdir().unwrap();
        let at = |n: &str| dir.path().join(n);
        let m = at("A_9999999_P.utoc");
        let all = ["A_9999999_P.utoc", "A_9999999_P.ucas", "A_9999999_P_s1.ucas", "A_9999999_P.pak"];
        let day = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        let put = |n: &str, text: &str, t: std::time::SystemTime| {
            std::fs::write(at(n), text).unwrap();
            std::fs::File::options().write(true).open(at(n)).unwrap().set_modified(t).unwrap();
        };
        all.iter().for_each(|n| put(n, "one", day));
        let key = || layout_key_in(&m, "usmap1|build1").unwrap();
        let was = key();
        let known = Some(("usmap1|build1".to_string(), HashMap::from([(was.clone(), true)])));
        assert!(known_old_layout(&at("A_9999999_P.pak"), &known));
        for n in all {
            put(n, "one", day + std::time::Duration::from_millis(5));
            assert_ne!(key(), was, "{n} of the same size, written in the same second");
            assert!(!known_old_layout(&m, &known), "{n}");
            put(n, "other", day);
            assert_ne!(key(), was, "{n} of another size");
            put(n, "one", day);
            assert_eq!(key(), was);
        }
        std::fs::rename(at("A_9999999_P.pak"), at("A_9999999_P.bak_repak")).unwrap();
        assert_eq!(key(), was, "only turned off");
        // told by the .utoc alone, as this app once kept them
        let before = format!("{}|3|1700000000|usmap1|build1", m.to_string_lossy().to_lowercase().replace('\\', "/"));
        assert!(!known_old_layout(&m, &Some(("usmap1|build1".to_string(), HashMap::from([(before, true)])))), "read again once");
        let mut cache = HashMap::from([(was, true)]);
        settle(&mut cache, layout_key_in(&m, "usmap2|build2").unwrap(), false);
        assert_eq!(cache.len(), 1, "current takes the same files' earlier answer back: {cache:?}");
    }

    #[test]
    fn an_old_layout_found_under_an_earlier_build_still_holds() {
        let dir = tempfile::tempdir().unwrap();
        let m = dir.path().join("A_9999999_P.utoc");
        std::fs::write(&m, b"toc").unwrap();
        std::fs::write(m.with_extension("ucas"), b"cas").unwrap();
        let old = layout_key_in(&m, "usmap1|build1").unwrap();
        let known = |answers: Vec<(String, bool)>| Some(("usmap1|build2".to_string(), answers.into_iter().collect()));
        assert!(known_old_layout(&m, &known(vec![(old.clone(), true)])), "the game updated: still the old layout");
        assert!(!known_old_layout(&m, &known(vec![(old, false)])), "current then says nothing about the new build");
        let other = dir.path().join("B_9999999_P.utoc");
        std::fs::write(&other, b"toc").unwrap();
        std::fs::write(other.with_extension("ucas"), b"cas").unwrap();
        assert!(!known_old_layout(&m, &known(vec![(layout_key_in(&other, "usmap1|build1").unwrap(), true)])), "another mod's answer never counts");
        let was = layout_key_in(&m, "usmap1|build1").unwrap();
        std::fs::write(&m, b"toc, another version").unwrap();
        assert!(!known_old_layout(&m, &known(vec![(was, true)])), "a new version of the file is looked at again");
    }

    #[test]
    fn older_usmaps_go_newest_first_one_per_build_the_local_copy_kept() {
        let s = |b: u64, n: &str, url: bool| (b, n.to_string(), url.then(|| format!("https://x/{n}")));
        let all = vec![s(100, "100.usmap", true), s(300, "300+PY.usmap", true), s(300, "300.usmap", false), s(300, "300.usmap", true), s(200, "200.usmap", true)];
        let got = newest_per_build(all, |n| n == "300.usmap");
        let names: Vec<_> = got.iter().map(|(b, n, u)| (*b, n.as_str(), u.is_some())).collect();
        // of build 300 the copy already here wins, and of those two the depot entry (it has the URL)
        assert_eq!(names, [(300, "300.usmap", true), (200, "200.usmap", true), (100, "100.usmap", true)]);
    }

    #[test]
    fn the_known_depot_files_are_dated_in_build_order() {
        let all: Vec<(u64, &str)> = DEPOT_KNOWN.iter().map(|(n, t)| (usmap_build(n).unwrap_or_else(|| panic!("{n}")), *t)).collect();
        assert!(all.iter().all(|(_, t)| chrono::DateTime::parse_from_rfc3339(t).is_ok()), "as GitHub writes them");
        let mut by_build = all.clone();
        by_build.sort();
        // the depot adds builds in order, which mappings_before counts on
        assert!(by_build.windows(2).all(|w| w[0].1 <= w[1].1), "{by_build:?}");
        assert_eq!(known_time("5.3.2-4042190+++depot_marvel+S11.0_release-Marvel.usmap"), Some("2026-11-13T11:26:54Z"));
        assert_eq!(known_time("5.3.2-2103117+++depot_marvel+S3.0_release-Marvel+PY.usmap"), known_time("5.3.2-2103117+++depot_marvel+S3.0_release-Marvel.usmap"));
        assert_eq!(known_time("5.3.2-9999999+++depot_marvel+S99_release-Marvel.usmap"), None);
        // KNOWN_MOVES' dates (xtra_usmap_diff.rs) are these
        assert_eq!(known_time("5.3.2-4008108+++x.usmap").map(|t| chrono::DateTime::parse_from_rfc3339(t).unwrap().timestamp()), Some(1_793_895_778));
        assert_eq!(known_time("5.3.2-4042190+++x.usmap").map(|t| chrono::DateTime::parse_from_rfc3339(t).unwrap().timestamp()), Some(1_794_569_214));
    }

    /// Online: a game past 3984769 (the material layout change) and a mod made before the depot got 3984769's USMAP
    /// (2026-10-29): that one would read the mod as today's does, so the mod's first older USMAP is 3962284's.
    #[tokio::test]
    #[ignore]
    async fn a_mod_is_asked_with_usmaps_from_before_it_was_made() {
        let made = chrono::NaiveDate::from_ymd_opt(2026, 10, 25).unwrap().and_hms_opt(12, 0, 0).unwrap().and_utc().timestamp() as u64;
        let build = |c: &OlderUsmap| usmap_build(&c.path.to_string_lossy()).unwrap();
        let dated: Vec<u64> = older_usmaps(4_000_000, Some(made)).await.iter().map(build).collect();
        let any: Vec<u64> = older_usmaps(4_000_000, None).await.iter().map(build).collect();
        assert_eq!(any.first(), Some(&3984769), "{any:?}");
        assert_eq!(dated.first(), Some(&3962284), "{dated:?}");
        assert!(dated.windows(2).all(|w| w[0] > w[1]) && dated.len() == OLDER_DEPTH, "{dated:?}");
    }

    #[test]
    fn an_older_usmap_makes_updates_wait() {
        let paks = tempfile::tempdir().unwrap();
        for f in ["pakchunk0-Windows.utoc", "Patch_-Windows_1.1.3962284_P.utoc", "Patch_-Windows_1.1.3984769_P.utoc"] {
            std::fs::write(paks.path().join(f), b"").unwrap();
        }
        let usmap = |cl: u64| format!("C:/x/5.3.2-{cl}+++depot_marvel+S10.5_release-Marvel.usmap");
        assert_eq!(usmap_behind(&usmap(3962284), paks.path()), Some((3962284, 3984769)), "the patch from today is ahead");
        assert_eq!(usmap_behind(&usmap(3984769), paks.path()), None, "the same build");
        assert_eq!(usmap_behind(&usmap(3990000), paks.path()), None, "a newer USMAP");
        assert!(!usmap_matches(&usmap(3990000), paks.path()), "the scan needs mappings for the installed build");
        let wait = crate::xtra_broken::xtra_vfx_usmap_wait("copy.utoc".into(), paks.path().to_string_lossy().into(), usmap(3990000));
        assert_eq!(serde_json::to_value(wait).unwrap(), serde_json::json!({ "usmap": 3990000, "game": 3984769, "changed": 1 }), "the updater waits before it reads a file");
        assert_eq!(usmap_behind("C:/x/custom.usmap", paks.path()), None, "a chosen file without a build is not judged");
        let custom = paks.path().join("custom.usmap");
        let header = [&[0xc4, 0x30, 4][..], &1u32.to_le_bytes(), &[0; 12], &3990000u32.to_le_bytes()].concat();
        std::fs::write(&custom, header).unwrap();
        assert_eq!(usmap_mismatch(&custom.to_string_lossy(), paks.path()), Some((3990000, 3984769)));
    }

    fn floats(name: &str, v: &[f32]) -> Value {
        json!({ "$type": "UAssetAPI.PropertyTypes.Objects.ArrayPropertyData, UAssetAPI", "ArrayType": "FloatProperty", "Name": name,
            "Value": v.iter().map(|x| json!({ "$type": "UAssetAPI.PropertyTypes.Objects.FloatPropertyData, UAssetAPI", "Value": x })).collect::<Vec<_>>() })
    }
    fn export(at: usize, size: usize, data: Vec<Value>) -> Value {
        json!({ "$type": "UAssetAPI.ExportTypes.NormalExport, UAssetAPI", "ObjectName": "Curve", "OuterIndex": 0, "SerialOffset": at, "SerialSize": size, "Data": data, "Extras": "" })
    }
    fn bytes(v: &[f32]) -> Vec<u8> {
        v.iter().flat_map(|f| f.to_le_bytes()).collect()
    }

    #[test]
    fn effect_choices_need_the_same_values_at_the_same_destination() {
        let game = json!({"Exports": [export(0, 16, vec![floats("A", &[1.0, 2.0]), floats("B", &[3.0, 4.0])]) ]});
        let read_as = |name| json!({"Exports": [export(0, 8, vec![floats(name, &[5.0, 6.0])]) ]});
        let mod_bytes = bytes(&[5.0, 6.0]);
        let game_bytes = bytes(&[1.0, 2.0, 3.0, 4.0]);
        let a = carry(&read_as("A"), &game, &mod_bytes, &game_bytes, false).unwrap().0;
        let b = carry(&read_as("B"), &game, &mod_bytes, &game_bytes, false).unwrap().0;
        assert_eq!(a, bytes(&[5.0, 6.0, 3.0, 4.0]));
        assert_eq!(b, bytes(&[1.0, 2.0, 5.0, 6.0]));
        let dir = tempfile::tempdir().unwrap();
        let pick = |build| ProvenEffect { staged: dir.path().join("candidate"), build: Some(build), head: 0, edits: 1 };
        let mut r = EffectResult::default();
        r.consider(a.clone(), pick(4)).unwrap();
        r.consider(a, pick(3)).unwrap();
        assert!(r.outcome.is_none(), "equivalent readings agree");
        r.consider(b, pick(2)).unwrap();
        assert_eq!(r.outcome, Some(Err((AMBIGUOUS.into(), false))));
    }

    #[test]
    fn a_nested_field_missing_from_one_mapping_is_not_a_missing_export() {
        let (m, g) = (json!({"OnlyInThisReading":false}), json!({}));
        let mut c = Ctx { mod_raw: &[], game_raw: &[], game_at: 0, out: &mut [], edits: 0, written: &mut Vec::new(), same_program: false };
        assert!(!walk(&m, &g, "Emitter", &mut c).unwrap_err().missing_export());
        let m = json!({"Exports": [export(0, 0, vec![])]});
        let mut g = m.clone();
        g["Exports"][0]["ObjectName"] = json!("Other");
        assert!(carry(&m, &g, &[], &[], false).unwrap_err().missing_export());
    }

    fn effect_mapping(child: &str, type_name: &str, other_name: u32, storage: u8, enum_value: u64, unrelated: u8) -> Vec<u8> {
        let mut names = vec!["NiagaraTest", "Values", child, "Choice", "Choices", "One", "Other", "/Script/Niagara"];
        let field_type = if child == type_name { 2 } else {
            names.push(type_name);
            8
        };
        let mut body = (names.len() as u32).to_le_bytes().to_vec();
        for name in names {
            body.extend((name.len() as u16).to_le_bytes());
            body.extend(name.bytes());
        }
        body.extend([1u32, 4].into_iter().flat_map(u32::to_le_bytes));
        body.extend(1u16.to_le_bytes());
        body.extend(enum_value.to_le_bytes());
        body.extend([5u32, 3].into_iter().flat_map(u32::to_le_bytes));
        let mut row = |class: u32, property: u32, property_type: &[u8]| {
            body.extend([class, u32::MAX].into_iter().flat_map(u32::to_le_bytes));
            body.extend([1u16, 1, 0].into_iter().flat_map(u16::to_le_bytes));
            body.push(1);
            body.extend(property.to_le_bytes());
            body.extend(property_type);
        };
        row(0, 1, &[9, field_type, 0, 0, 0]);
        row(2, 3, &[26, storage, 4, 0, 0, 0]);
        row(6, other_name, &[unrelated]);
        body.extend(b"CEXT\0");
        body.extend(1u32.to_le_bytes());
        body.extend(b"GPKG");
        body.extend(29u32.to_le_bytes());
        body.push(0);
        body.extend([3u32, 7, u32::MAX, 7, u32::MAX, 7, u32::MAX].into_iter().flat_map(u32::to_le_bytes));
        let size = (body.len() as u32).to_le_bytes();
        [b"\xc4\x30\x04\0\0\0\0\0".as_slice(), &size, &size, &body].concat()
    }

    #[test]
    fn custom_effect_structs_cannot_prove_reads_under_another_spelling() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("custom.usmap");
        for (child, type_name) in [("instancedstruct", "InstancedStruct"), ("InstancedStruct", "instancedstruct")] {
            std::fs::write(&path, effect_mapping(child, type_name, 1, 0, 0, 2)).unwrap();
            let layout = crate::xtra_native_route::Schema::read_effect_layout(&path).unwrap();
            assert!(!layout.same_effect_read(&layout, &["NiagaraTest".into()]), "{child}, {type_name}");
        }
    }

    #[test]
    fn a_null_usmap_property_name_cannot_prove_effect_reads() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("null.usmap");
        std::fs::write(&path, effect_mapping("Child", "Child", u32::MAX, 0, 0, 2)).unwrap();
        assert!(crate::xtra_native_route::Schema::read_effect_layout(&path).is_err());
    }

    #[test]
    fn equal_effect_layouts_need_one_conversion_and_nested_changes_keep_conflicts() {
        let mapping = |storage, enum_value, unrelated| effect_mapping("Child", "Child", 1, storage, enum_value, unrelated);
        let temp = tempfile::tempdir().unwrap();
        let load = |name: &str, bytes: Vec<u8>| {
            let path = temp.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            crate::xtra_native_route::Schema::read_effect_layout(&path).unwrap()
        };
        let a = load("a.usmap", mapping(0, 0, 2));
        let same = load("same.usmap", mapping(0, 0, 3));
        let child = load("child.usmap", mapping(2, 0, 2));
        let named_enum = load("enum.usmap", mapping(0, 1, 2));
        let run = |next: &crate::xtra_native_route::Schema| {
            let path = temp.path().join("staged");
            let mut effect = EffectResult::default();
            let pick = || ProvenEffect { staged: path.clone(), build: None, head: 0, edits: 1 };
            effect.consider(vec![1], pick()).unwrap();
            if a.same_effect_read(next, &["NiagaraTest".into()]) {
                (1, effect.outcome)
            } else {
                effect.consider(vec![2], pick()).unwrap();
                (2, effect.outcome)
            }
        };
        assert_eq!(run(&same), (1, None));
        assert!(!a.same_effect_read(&same, &["UnknownEffect".into()]));
        for changed in [&child, &named_enum] {
            assert_eq!(run(changed), (2, Some(Err((AMBIGUOUS.into(), false)))));
        }
    }

    #[test]
    fn a_file_no_available_mapping_can_read_is_final_but_an_unavailable_mapping_may_pass() {
        let unread = EffectResult::default();
        assert!(!unread.should_retry());
        assert!(EffectResult { unavailable: true, ..unread }.should_retry());
    }

    #[test]
    fn each_effect_needs_a_mapping_that_carries_every_edit() {
        let package = |zero, colors: [f32; 2]| json!({ "Exports": [export(0, 8, vec![
            json!({ "Name": "bScaleSpawnCountTeammate", "IsZero": zero, "Value": false }),
            floats("Colors", &colors),
        ])] });
        let game = package(true, [1.0, 2.0]);
        let wrong = package(false, [3.0, 4.0]);
        let old = package(true, [3.0, 4.0]);
        let (mb, gb) = (bytes(&[3.0, 4.0]), bytes(&[1.0, 2.0]));
        let mut effect = EffectResult::default();
        let check = |m: &Value| carry(m, &game, &mb, &gb, false);
        assert!(effect.checked(check(&wrong)).is_none());
        assert!(effect.refusal.as_ref().unwrap().why.contains("IsZero"));
        assert!(effect.checked(check(&json!({"Exports":[]}))).is_none());
        assert_eq!(effect.checked(check(&old)), Some((mb.clone(), 1)));
        assert!(EffectResult::default().checked(check(&wrong)).is_none(), "a second file must prove its own mapping");
    }

    #[test]
    #[ignore = "reads extracted mod and game copies from REPAKXTRA_OLD_EFFECTS_FIXTURE"]
    fn old_effects_keep_the_mods_values() {
        let root = PathBuf::from(std::env::var_os("REPAKXTRA_OLD_EFFECTS_FIXTURE").expect("fixture directory"));
        let fixture = read_json(&root.join("manifest.json")).unwrap();
        let mapping = fixture["mapping"].as_str().unwrap();
        let now = usmap_build(mapping).unwrap();
        let mut mappings: Vec<_> = std::fs::read_dir(Path::new(mapping).parent().unwrap()).unwrap().flatten().filter_map(|e| {
            let path = e.path();
            Some((usmap_build(path.to_str()?)?, path))
        }).collect();
        mappings.sort_by_key(|(build, _)| std::cmp::Reverse(*build));
        let progress = crate::vfx_updater::progress::NoOpProgressSink;
        let (mut recovered, mut verified) = (0, 0);
        for m in fixture["mods"].as_array().unwrap() {
            let name = m["name"].as_str().unwrap();
            let folder = root.join("mods").join(name);
            let before = m["before"].as_array().unwrap();
            let rels: Vec<_> = before.iter().map(|f| rel_no_ext(f["file"].as_str().unwrap())).collect();
            let temp = tempfile::tempdir_in(&folder).unwrap();
            let dirs = EffectFolders { source: folder.join("extract"), out: temp.path().join("out"), work: temp.path().to_path_buf(),
                game: root.join("game"), game_json: root.join("game_json") };
            let candidates = mappings.iter().filter(|(build, _)| *build < now).take(OLDER_DEPTH)
                .map(|(_, path)| OlderUsmap { path: path.clone(), url: None }).collect();
            tauri::async_runtime::block_on(async {
                let results = rebuild_effects(&rels, dirs.clone(), None, Some(candidates), None, &|_, _| {}, &progress).await.unwrap();
                let mut by_build: std::collections::BTreeMap<u64, Vec<String>> = Default::default();
                let mut left: HashMap<&str, usize> = HashMap::new();
                let mut retry = 0;
                for ((r, rel), old) in results.iter().zip(&rels).zip(before) {
                    if let Some(build) = r.build {
                        by_build.entry(build).or_default().push(rel.clone());
                        recovered += usize::from(!old["error"].is_null());
                    } else if let Err((why, again)) = r.outcome.as_ref().unwrap() {
                        retry += usize::from(*again);
                        if why == AMBIGUOUS { println!("Conflicting mappings, left out: {name}/{rel}"); }
                        let reason = [GONE, "could not be found once in both files", "changed outside a value table"]
                            .into_iter().find(|suffix| why.ends_with(suffix)).unwrap_or(why);
                        *left.entry(reason).or_default() += 1;
                    }
                    if rel.ends_with("/NS_102631_Heal_01") && (name.starts_with("bp-electric-violet") || name.starts_with("JackedVoidPantherVfx")) && r.build.is_some() {
                        assert!(r.build.is_some_and(|b| b <= 4159728), "{name}: {:?}", r.outcome);
                        assert!(r.outcome.as_ref().unwrap().as_ref().is_ok_and(|edits| *edits > 0), "{name}: {:?}", r.outcome);
                    }
                }
                let after = results.iter().filter(|r| r.build.is_some()).count();
                let formerly = before.iter().filter(|f| f["error"].is_null()).count();
                println!("{name}: {} total, {formerly} rebuilt before, {after} carried, {} left out for good, {retry} to try again: {left:?}", rels.len(), rels.len() - after - retry);
                if after == 0 { return }
                let rebuilt = dirs.work.join("rebuilt_json");
                to_json(mapping, &dirs.out, &rebuilt, &progress).await.unwrap();
                for (build, rels) in by_build {
                    let old = mappings.iter().find(|(b, _)| *b == build).unwrap().1.to_str().unwrap();
                    let (input, decoded) = (dirs.work.join("check_input"), dirs.work.join("check_json"));
                    stage_links(&dirs.source, &input, &rels).unwrap();
                    to_json(old, &input, &decoded, &progress).await.unwrap();
                    for r in rels {
                        let m = read_json(&decoded.join(format!("{r}.json"))).unwrap();
                        let g = read_json(&rebuilt.join(format!("{r}.json"))).unwrap();
                        let (mb, _) = read_package(&dirs.source.join(format!("{r}.uasset"))).unwrap();
                        let (gb, _) = read_package(&dirs.out.join(format!("{r}.uasset"))).unwrap();
                        let (bytes, edits) = carry(&m, &g, &mb, &gb, is_atlas(&r)).unwrap_or_else(|e| panic!("{name}/{r}: {}", e.why));
                        assert_eq!(edits, 0, "{name}/{r} (build {build}) lost values");
                        assert!(bytes == gb, "{name}/{r} (build {build}) changed bytes on a second carry");
                        verified += 1;
                    }
                }
            });
        }
        println!("Recovered {recovered} and verified carried values in {verified} rebuilt effects");
        assert!(recovered >= 2 && verified >= recovered);
    }

    #[test]
    fn compile_records_ignore_only_numbering_in_both_directions() {
        let a = serde_json::json!([{"A": 1, "OriginalStructHeader": 2}]);
        let b = serde_json::json!([{"A": 1, "OriginalUnversionedHeader": 3}]);
        let c = serde_json::json!([{"A": 1, "extra": 4}]);
        assert!(same_fields(&a, &b) && same_fields(&b, &a));
        assert!(!same_fields(&a, &c) && !same_fields(&c, &a));
    }

    #[test]
    fn a_program_edit_is_carried_only_onto_a_script_compiled_the_same_way() {
        let table = |name: &str, v: &[u8]| json!({ "$type": "UAssetAPI.PropertyTypes.Objects.ArrayPropertyData, UAssetAPI", "ArrayType": "ByteProperty", "Name": name,
            "Value": v.iter().map(|x| json!({ "$type": "UAssetAPI.PropertyTypes.Objects.BytePropertyData, UAssetAPI", "Value": x })).collect::<Vec<_>>() });
        let vm = |code: &[u8], info: &[u8]| json!({ "$type": "UAssetAPI.PropertyTypes.Structs.StructPropertyData, UAssetAPI", "Name": "CachedScriptVM", "Value": [
            { "$type": "UAssetAPI.PropertyTypes.Structs.StructPropertyData, UAssetAPI", "Name": "ByteCode", "Value": [table("Data", code)] },
            table("DataInterfaceInfo", info),
        ] });
        // the game's program as it was; the mod repointed three operands (which literal R, G, and B read)
        let (game_code, mod_code) = ([10u8, 100, 11, 108, 12, 104, 13], [10u8, 64, 11, 64, 12, 64, 13]);
        let file = |code: &[u8], info: &[u8]| [&[1u8][..], code, info].concat();
        let (mb, m) = (file(&mod_code, &[7, 7]), json!({ "Exports": [export(1, 9, vec![vm(&mod_code, &[7, 7])])] }));
        let gb = file(&game_code, &[7, 7]);
        let (out, edits) = carry(&m, &json!({ "Exports": [export(1, 9, vec![vm(&game_code, &[7, 7])])] }), &mb, &gb, false).unwrap();
        assert_eq!((out, edits), (mb.clone(), 1), "the same compile record: the mod's program");
        // another compile record (a data interface the game numbered differently): its operands may mean something else
        let gb = file(&game_code, &[7, 8]);
        let (out, edits) = carry(&m, &json!({ "Exports": [export(1, 9, vec![vm(&game_code, &[7, 8])])] }), &mb, &gb, false).unwrap();
        assert_eq!(&out[1..8], &game_code, "the game's program stays");
        assert_eq!(edits, 1, "only the table itself was carried");
    }

    #[test]
    fn a_changed_value_table_moves_into_the_game_file_and_nothing_else_does() {
        let (old, new) = ([0.1f32, 0.2, 0.3], [0.9f32, 0.8, 0.7]);
        // the mod: header 4 bytes, then the table. The game's build moved the table 2 bytes on (a renumbered header)
        let mod_bytes = [vec![1, 2, 3, 4], bytes(&new)].concat();
        let game_bytes = [vec![9, 9, 9, 9, 7, 7], bytes(&old), vec![5]].concat();
        let m = json!({ "Exports": [export(4, 12, vec![floats("ShaderLUT", &new)])] });
        let g = json!({ "Exports": [export(4, 15, vec![floats("ShaderLUT", &old)])] });
        let (out, edits) = carry(&m, &g, &mod_bytes, &game_bytes, false).unwrap();
        assert_eq!(edits, 1);
        assert_eq!(out, [vec![9, 9, 9, 9, 7, 7], bytes(&new), vec![5]].concat(), "the game's bytes, with only the mod's table in them");
        assert_eq!(carry(&g, &g, &game_bytes, &game_bytes, false).unwrap(), (game_bytes.clone(), 0), "nothing changed, nothing carried");
    }

    #[test]
    fn a_file_whose_changes_cannot_all_be_placed_is_not_carried() {
        let m = json!({ "Exports": [export(0, 4, vec![json!({ "$type": "F", "Name": "Scale", "Value": 2.0 })])] });
        let g = json!({ "Exports": [export(0, 4, vec![json!({ "$type": "F", "Name": "Scale", "Value": 1.0 })])] });
        let e = carry(&m, &g, &2f32.to_le_bytes(), &1f32.to_le_bytes(), false).unwrap_err();
        assert_eq!(e.kind, RejectKind::Values, "a lone value is not a sign of the wrong USMAP");
        let other = json!({ "Exports": [export(0, 4, vec![json!({ "$type": "G", "Name": "Scale", "Value": 1.0 })])] });
        assert_eq!(carry(&other, &g, &[0; 4], &[0; 4], false).unwrap_err().kind, RejectKind::Layout, "decoded in another shape: the wrong USMAP");
        // the same table twice in the game's export: which one is the mod's cannot be told
        let twice = [bytes(&[0.1]), bytes(&[0.1])].concat();
        let m = json!({ "Exports": [export(0, 4, vec![floats("A", &[0.5])])] });
        let g = json!({ "Exports": [export(0, 8, vec![floats("A", &[0.1])])] });
        assert!(carry(&m, &g, &bytes(&[0.5]), &twice, false).is_err());
        // a table in another property's place (the properties moved between builds) is never carried into it
        let m = json!({ "Exports": [export(0, 4, vec![floats("A", &[0.5])])] });
        let g = json!({ "Exports": [export(0, 4, vec![floats("B", &[0.1])])] });
        assert_eq!(carry(&m, &g, &bytes(&[0.5]), &bytes(&[0.1]), false).unwrap_err().kind, RejectKind::Layout);
        // a GPU script neither build's can be decoded: a difference may be the mod's, so the file is not carried
        let raw = |at: usize| json!({ "Exports": [{ "$type": "UAssetAPI.ExportTypes.RawExport, UAssetAPI", "ObjectName": "GPUComputeScript", "OuterIndex": 0, "SerialOffset": at, "SerialSize": 4 }] });
        assert_eq!(carry(&raw(0), &raw(0), &[1, 2, 3, 4], &[1, 2, 3, 5], false).unwrap_err().kind, RejectKind::Values);
        assert!(carry(&raw(0), &raw(0), &[1, 2, 3, 4], &[1, 2, 3, 4], false).is_ok(), "the same bytes: nothing to carry");
    }

    #[test]
    fn exports_are_matched_by_their_outer_path_not_their_name() {
        let j = json!({ "Exports": [
            { "ObjectName": "NS_A", "OuterIndex": 0 }, { "ObjectName": "Emitter1", "OuterIndex": 1 }, { "ObjectName": "Curve_0", "OuterIndex": 2 },
            { "ObjectName": "Emitter2", "OuterIndex": 1 }, { "ObjectName": "Curve_0", "OuterIndex": 4 } ] });
        assert_eq!(export_paths(&j), ["NS_A", "NS_A/Emitter1", "NS_A/Emitter1/Curve_0", "NS_A/Emitter2", "NS_A/Emitter2/Curve_0"]);
        assert_eq!(usmap_build("C:/u/5.3.2-3962284+++depot_marvel+S10.5_release-Marvel.usmap"), Some(3962284));
    }

    /// A real mod's layout answer, and that a decode which fails is told from one that did not (nothing in the library is touched):
    ///   NIAGARA_GAME_PAKS=<Paks> NIAGARA_USMAP=<.usmap> NIAGARA_MOD_UTOC=<mod.utoc> cargo test -p repak-x --bin REPAK-X layout_answer -- --ignored --nocapture
    #[test]
    #[ignore]
    fn layout_answer_real() {
        let env = |k: &str| std::env::var(k).expect(k);
        let (game, usmap, utoc) = (env("NIAGARA_GAME_PAKS"), env("NIAGARA_USMAP"), PathBuf::from(env("NIAGARA_MOD_UTOC")));
        let work = std::env::temp_dir().join(format!("niagara-answer-{}", std::process::id()));
        let vanilla = work.join("vanilla");
        crate::xtra_vfx::tune_dotnet_gc();
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let files: Vec<String> = crate::utoc_utils::try_read_utoc(&utoc).unwrap().iter().map(|e| e.file_path.clone()).collect();
            let probes: Vec<String> = probe_files(Path::new(&game), &files).iter().map(|f| crate::xtra_unjudged::written_rel(&package_rel(f))).take(3).collect();
            println!("answer {:?} from {probes:?}", old_layout_of(&game, &usmap, &utoc, &probes, None, &work).await);
            assert!(!cannot_load(&game, &usmap, &probes, &work, &vanilla).await, "it decodes: nothing to keep");
            let cut = work.join("layout_extract").join(format!("{}.uasset", probes[0]));
            let whole = std::fs::read(&cut).unwrap();
            std::fs::write(&cut, &whole[..whole.len() / 3]).unwrap();
            assert!(cannot_load(&game, &usmap, &probes, &work, &vanilla).await, "a package cut short never decodes: kept");
            std::fs::write(&cut, &whole).unwrap();
            assert!(!cannot_load(&game, "C:/none.usmap", &probes, &work, &vanilla).await, "no USMAP: not the mod's fault");
        });
        let _ = std::fs::remove_dir_all(&work);
    }

    /// Real data: carries a mod's Niagara files onto the installed game's and compares with a reference port.
    ///   NIAGARA_SPIKE=<folder with mod_json, game_json, mod, game, ref> cargo test -p repak-x --bin REPAK-X niagara_real -- --ignored --nocapture
    #[test]
    #[ignore]
    fn niagara_real() {
        let base = PathBuf::from(std::env::var("NIAGARA_SPIKE").expect("NIAGARA_SPIKE"));
        let mut walk = vec![base.join("game_json")];
        let (mut same, mut total, mut carried) = (0, 0, 0);
        while let Some(d) = walk.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk.push(p);
                    continue;
                }
                if p.extension().is_none_or(|x| x != "json") {
                    continue;
                }
                let rel = p.strip_prefix(base.join("game_json")).unwrap().with_extension("");
                let r = |root: &str, x: &str| base.join(root).join(&rel).with_extension(x);
                if !r("mod_json", "json").exists() || !r("ref", "uasset").exists() {
                    continue;
                }
                total += 1;
                let (mb, _) = read_package(&r("mod", "uasset")).unwrap();
                let (gb, head) = read_package(&r("game", "uasset")).unwrap();
                match carry(&read_json(&r("mod_json", "json")).unwrap(), &read_json(&p).unwrap(), &mb, &gb, is_atlas(&rel.to_string_lossy().replace('\\', "/"))) {
                    Ok((out, edits)) => {
                        carried += 1;
                        let reference = std::fs::read(r("ref", "uexp")).unwrap();
                        if out[head..] == reference[..] {
                            same += 1;
                        } else {
                            println!("differs: {} ({edits} tables)", rel.display());
                        }
                    }
                    Err(e) => println!("not carried: {} ({})", rel.display(), e.why),
                }
            }
        }
        println!("{carried} of {total} carried, {same} identical to the reference");
        assert!(total > 0 && same == carried);
    }
}
