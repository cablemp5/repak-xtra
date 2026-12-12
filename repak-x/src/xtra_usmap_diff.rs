//! repakxtra: what each game patch moved, learned from the USMAPs on disk (scripts/usmap-diff.py does the same by hand).
//! Cooked unversioned files store properties by their index in the class, so a patch that inserts or removes one moves
//! every later index, and a file cooked before it is read wrong after it (3984769 inserted two material overrides at
//! index 40 and crashed the game on older materials). Each pair of neighbouring builds in the managed USMAP folder is
//! compared: a struct moved when an index its older layout had now holds another property, or none. Properties added
//! after the last one move nothing. Read from the files alone (zstd and parsing, no UAssetTool), kept in memory per
//! folder listing.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use sha2::{Digest, Sha256};

/// Each struct: its parent, its property count, and its serialized properties (index, array size, name, type).
pub(crate) type Structs = HashMap<String, (Option<String>, u16, Vec<(u16, u8, String, String)>)>;

const TYPES: [&str; 31] = [
    "Byte", "Bool", "Int", "Float", "Object", "Name", "Delegate", "Double", "Array", "Struct", "Str", "Text", "Interface", "MulticastDelegate", "WeakObject", "LazyObject",
    "AssetObject", "SoftObject", "UInt64", "UInt32", "UInt16", "Int64", "Int16", "Int8", "Map", "Set", "Enum", "FieldPath", "OptionalProperty", "Utf8Str", "AnsiStr",
];

struct Reader<'a> {
    b: &'a [u8],
    o: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let s = self.b.get(self.o..self.o + n).ok_or("the USMAP ends early")?;
        self.o += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
}

/// The body of a USMAP file, uncompressed, with its version.
fn body(raw: &[u8]) -> Result<(u8, Vec<u8>), String> {
    let mut r = Reader { b: raw, o: 0 };
    if r.u16()? != 0x30C4 {
        return Err("not a USMAP".into());
    }
    let ver = r.u8()?;
    if ver >= 1 && r.u32()? != 0 {
        // versioning: the UE4 and UE5 file versions, the custom versions (a GUID and a version each), the changelist
        r.take(8)?;
        let n = r.u32()? as usize;
        r.take(n * 20)?;
        r.take(4)?;
    }
    let (method, size, full) = (r.u8()?, r.u32()? as usize, r.u32()? as usize);
    let data = r.take(size)?;
    let out = match method {
        0 => data.to_vec(),
        3 => zstd::bulk::decompress(data, full).map_err(|e| format!("zstd: {e}"))?,
        m => return Err(format!("compression {m} is not read here")),
    };
    if out.len() != full {
        return Err("the USMAP's size does not match".into());
    }
    Ok((ver, out))
}

/// Each enum: its members in order, with their values where the file has them.
pub(crate) type Enums = HashMap<String, Vec<(u64, String)>>;

fn parse_all(raw: &[u8]) -> Result<(Structs, Enums), String> {
    let (ver, b) = body(raw)?;
    let mut r = Reader { b: &b, o: 0 };
    let n = r.u32()? as usize;
    let mut names = Vec::with_capacity(n);
    for _ in 0..n {
        let len = if ver >= 3 { r.u16()? as usize } else { r.u8()? as usize };
        names.push(String::from_utf8_lossy(r.take(len)?).to_string());
    }
    let name = |r: &mut Reader| -> Result<Option<String>, String> {
        let i = r.u32()?;
        Ok((i != u32::MAX).then(|| names.get(i as usize).cloned().unwrap_or_default()))
    };
    let mut enums = Enums::new();
    for _ in 0..r.u32()? {
        let e = name(&mut r)?.unwrap_or_default();
        let count = if ver >= 2 { r.u16()? as usize } else { r.u8()? as usize };
        let mut members = Vec::with_capacity(count);
        for i in 0..count {
            let value = if ver >= 4 { u64::from_le_bytes(r.take(8)?.try_into().unwrap()) } else { i as u64 };
            members.push((value, name(&mut r)?.unwrap_or_default()));
        }
        enums.insert(e, members);
    }
    fn ptype(r: &mut Reader, name: &dyn Fn(&mut Reader) -> Result<Option<String>, String>) -> Result<String, String> {
        let t = *TYPES.get(r.u8()? as usize).ok_or("an unknown property type")?;
        Ok(match t {
            "Enum" => {
                ptype(r, name)?;
                format!("Enum<{}>", name(r)?.unwrap_or_default())
            }
            "Struct" => format!("Struct<{}>", name(r)?.unwrap_or_default()),
            "Array" | "Set" | "OptionalProperty" => format!("{t}<{}>", ptype(r, name)?),
            "Map" => format!("Map<{},{}>", ptype(r, name)?, ptype(r, name)?),
            t => t.to_string(),
        })
    }
    let mut out = Structs::new();
    for _ in 0..r.u32()? {
        let s = name(&mut r)?.unwrap_or_default();
        let parent = name(&mut r)?;
        let (count, serial) = (r.u16()?, r.u16()?);
        let mut props = Vec::with_capacity(serial as usize);
        for _ in 0..serial {
            let (idx, arr) = (r.u16()?, r.u8()?);
            let p = name(&mut r)?.unwrap_or_default();
            props.push((idx, arr, p, ptype(&mut r, &name)?));
        }
        out.insert(s, (parent, count, props));
    }
    Ok((out, enums))
}

/// A struct's properties by their index in the whole chain, as unversioned files number them: its own first, then its
/// parent's, and so on (4042190 checked: an AnimSequence's own three come before AnimSequenceBase's SequenceLength).
fn flat(structs: &Structs, name: &str) -> HashMap<u32, (String, String)> {
    let mut chain = Vec::new();
    let mut at = Some(name.to_string());
    while let Some(n) = at.filter(|n| structs.contains_key(n) && !chain.contains(n)) {
        at = structs[&n].0.clone();
        chain.push(n);
    }
    let mut out = HashMap::new();
    let mut base = 0u32;
    for s in chain.iter() {
        let (_, count, props) = &structs[s];
        for (idx, arr, p, t) in props {
            for k in 0..*arr as u32 {
                out.insert(base + *idx as u32 + k, (if *arr == 1 { p.clone() } else { format!("{p}[{k}]") }, t.clone()));
            }
        }
        base += *count as u32;
    }
    out
}

/// The structs whose own layout moved: an index that held a property now holds another, or none. A struct that only
/// holds one of these keeps its header (its own indices did not move), and the tool's new one would be wrong for some.
fn moved_itself(old: &Structs, new: &Structs) -> std::collections::HashSet<String> {
    old.keys()
        .filter(|n| new.contains_key(*n))
        .filter(|n| {
            // Skip identical declarations and parents. Deep or cyclic chains fall back to comparing property indices.
            let mut name = n.as_str();
            for _ in 0..32 {
                let Some(def) = old.get(name) else { break };
                if new.get(name) != Some(def) {
                    break;
                }
                let Some(parent) = def.0.as_deref() else { return false };
                name = parent;
            }
            let (a, b) = (flat(old, n), flat(new, n));
            a.iter().any(|(i, p)| b.get(i) != Some(p))
        })
        .cloned()
        .collect()
}

/// The structs whose older layout `old` reads wrong in `new`: an index that held a property now holds another, or none,
/// and every struct that holds one of those (a property of its type, in an array, set, map, or optional), since a
/// file stores the inner struct's properties inside the outer one's.
fn moved(old: &Structs, new: &Structs) -> Vec<String> {
    let mut set = moved_itself(old, new);
    // who holds whom, in today's layout: the struct names inside each property type ("Array<Struct<X>>" holds X)
    let mut holders: HashMap<&str, Vec<&str>> = HashMap::new();
    for (name, (_, _, props)) in new.iter().filter(|(n, _)| old.contains_key(*n)) {
        for (_, _, _, t) in props {
            for inner in t.split("Struct<").skip(1).filter_map(|s| s.split(['>', ',']).next()) {
                holders.entry(inner).or_default().push(name);
            }
        }
    }
    // a child class reads its parent's properties first: flat() already moved it with the parent
    let mut todo: Vec<String> = set.iter().cloned().collect();
    while let Some(n) = todo.pop() {
        for h in holders.get(n.as_str()).into_iter().flatten() {
            if set.insert(h.to_string()) {
                todo.push(h.to_string());
            }
        }
    }
    let mut out: Vec<String> = set.into_iter().collect();
    out.sort();
    out
}

type Id = [u8; 32];

#[derive(Clone)]
pub(crate) struct Mapping {
    id: Id,
    bytes: Arc<Vec<u8>>,
}

impl Mapping {
    pub(crate) fn load(path: &Path) -> Result<Self, String> {
        // A replacement can preserve every file timestamp, including the change time on a fast rewrite.
        static RECENT: Mutex<Vec<Mapping>> = Mutex::new(Vec::new());
        use std::io::Read;
        let mut options = std::fs::File::options();
        options.read(true);
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 1);
        let mut bytes = Vec::new();
        options.open(path).and_then(|mut f| f.read_to_end(&mut bytes)).map_err(|e| e.to_string())?;
        let mut recent = RECENT.lock().unwrap();
        if let Some(i) = recent.iter().position(|m| *m.bytes == bytes) {
            let mapping = recent.remove(i);
            recent.push(mapping.clone());
            return Ok(mapping);
        }
        let mapping = Self { id: Sha256::digest(&bytes).into(), bytes: Arc::new(bytes) };
        if recent.len() >= 8 {
            recent.remove(0);
        }
        recent.push(mapping.clone());
        Ok(mapping)
    }
}

pub(crate) fn content_id(path: &Path) -> Option<Id> {
    Mapping::load(path).ok().map(|m| m.id)
}

type Kept = (Id, Arc<Structs>, Arc<Enums>);
static LAYOUTS: Mutex<Vec<Kept>> = Mutex::new(Vec::new());

fn layout_all(mapping: &Mapping) -> Result<(Arc<Structs>, Arc<Enums>), String> {
    let id = mapping.id;
    if let Some((_, s, e)) = LAYOUTS.lock().unwrap().iter().find(|(k, ..)| *k == id) {
        return Ok((s.clone(), e.clone()));
    }
    let (s, e) = parse_all(&mapping.bytes)?;
    let (s, e) = (Arc::new(s), Arc::new(e));
    let mut kept = LAYOUTS.lock().unwrap();
    kept.retain(|(k, ..)| *k != id);
    if kept.len() >= 3 {
        kept.remove(0);
    }
    kept.push((id, s.clone(), e.clone()));
    Ok((s, e))
}

pub(crate) fn layout(mapping: &Mapping) -> Result<Arc<Structs>, String> {
    layout_all(mapping).map(|(s, _)| s)
}

/// Whether `a` and `b` store every struct and enum `classes` reach the same way, so a search that asked one can skip the other.
pub(crate) fn reads_alike(a: &Mapping, b: &Mapping, classes: &[String]) -> bool {
    type Asked = (Id, Id, Vec<String>);
    static KNOWN: Mutex<Vec<(Asked, bool)>> = Mutex::new(Vec::new());
    let asked = (a.id, b.id, classes.to_vec());
    if let Some((_, alike)) = KNOWN.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(k, _)| *k == asked) {
        return *alike;
    }
    let alike = match (layout_all(a), layout_all(b)) {
        (Ok((sa, ea)), Ok((sb, eb))) => alike_in(&sa, &sb, &ea, &eb, &classes.iter().map(String::as_str).collect::<Vec<_>>()),
        _ => return false,
    };
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if known.len() >= 64 {
        known.remove(0);
    }
    known.push((asked, alike));
    alike
}

/// Proven alike only: a class, struct, parent, or enum either map lacks compares as nothing, so it proves nothing.
fn alike_in(a: &Structs, b: &Structs, ea: &Enums, eb: &Enums, names: &[&str]) -> bool {
    if names.is_empty() || any_moved_in(a, b, names) {
        return false;
    }
    if !names.iter().all(|s| a.keys().any(|n| n.starts_with(s)) && b.keys().any(|n| n.starts_with(s))) {
        return false;
    }
    // the struct and every parent it names are in the map (flat() stops quietly at a missing one)
    let whole = |m: &Structs, n: &str| {
        let mut chain = vec![n.to_string()];
        loop {
            match m.get(chain.last().unwrap()) {
                None => return false,
                Some((None, ..)) => return true,
                Some((Some(p), ..)) if chain.contains(p) => return false,
                Some((Some(p), ..)) => chain.push(p.clone()),
            }
        }
    };
    // the same structs as any_moved_in reaches, each the same in both: the enums their properties name
    let mut todo: Vec<String> = a.keys().chain(b.keys()).filter(|n| names.iter().any(|s| n.starts_with(s))).cloned().collect();
    let mut seen: std::collections::HashSet<String> = todo.iter().cloned().collect();
    while let Some(n) = todo.pop() {
        if !whole(a, &n) || !whole(b, &n) {
            return false;
        }
        for (_, t) in flat(b, &n).values() {
            if t.split("Enum<").skip(1).filter_map(|s| s.split(['>', ',']).next()).any(|e| ea.get(e).is_none() || ea.get(e) != eb.get(e)) {
                return false;
            }
            for inner in t.split("Struct<").skip(1).filter_map(|s| s.split(['>', ',']).next()) {
                if seen.insert(inner.to_string()) {
                    todo.push(inner.to_string());
                }
            }
        }
    }
    true
}

/// Whether any struct whose name starts with one of `names`, or a struct inside one, is stored another way in the USMAP at `new`
/// than at `old` (of these alone: all of them take about 2 s a pair). A property added last counts too: the newer one's files use it.
pub(crate) fn any_moved(a: &Mapping, b: &Mapping, names: &'static [&'static str]) -> Result<bool, String> {
    type Asked = (Id, Id, &'static [&'static str]);
    static KNOWN: Mutex<Vec<(Asked, bool)>> = Mutex::new(Vec::new());
    let asked = (a.id, b.id, names);
    if let Some((_, known)) = KNOWN.lock().unwrap().iter().find(|(k, _)| *k == asked) {
        return Ok(*known);
    }
    let any = any_moved_in(&layout_all(a)?.0, &layout_all(b)?.0, names);
    let mut known = KNOWN.lock().unwrap();
    if known.len() >= 256 {
        known.remove(0);
    }
    known.push((asked, any));
    Ok(any)
}

fn any_moved_in(a: &Structs, b: &Structs, names: &[&str]) -> bool {
    let mut todo: Vec<String> = a.keys().chain(b.keys()).filter(|n| names.iter().any(|s| n.starts_with(s))).cloned().collect();
    let mut seen: std::collections::HashSet<String> = todo.iter().cloned().collect();
    while let Some(n) = todo.pop() {
        let (was, now) = (flat(a, &n), flat(b, &n));
        if was != now {
            return true;
        }
        for inner in now.values().flat_map(|(_, t)| t.split("Struct<").skip(1).filter_map(|s| s.split(['>', ',']).next())) {
            if seen.insert(inner.to_string()) {
                todo.push(inner.to_string());
            }
        }
    }
    false
}

/// The structs whose own layout moved between the USMAPs at `old` and `new`: the ones a rewrite gives new headers.
pub(crate) fn moved_between(old: &Mapping, new: &Mapping) -> Result<std::collections::HashSet<String>, String> {
    type Pair = (Id, Id);
    static MOVED: Mutex<Vec<(Pair, std::collections::HashSet<String>)>> = Mutex::new(Vec::new());
    let pair = (old.id, new.id);
    if let Some((_, m)) = MOVED.lock().unwrap().iter().find(|(p, _)| *p == pair) {
        return Ok(m.clone());
    }
    let m = moved_itself(&layout_all(old)?.0, &layout_all(new)?.0);
    let mut kept = MOVED.lock().unwrap();
    if kept.len() >= 4 {
        kept.remove(0);
    }
    kept.push((pair, m.clone()));
    Ok(m)
}

/// Each export's own unversioned header (`OriginalUnversionedHeader`, the class's property indices the file was cooked
/// with), rewritten from `old`'s layout to `new`'s: each index is the property it named in `old` (its name, array slot,
/// and type), found again in `new`. Its zero bits go with it, and the fragments are built again (runs and skips of at
/// most 127). An export whose class is not a native one both layouts know, or whose layout did not move, keeps its
/// header. Letting the tool write a new header from the USMAP is wrong for some classes (2026-11-13: a material's
/// ScalarParameterValue stops reading), so the cooked one is carried. Err names the first property `new` lacks or
/// changed the type of, or an order the new indices do not keep: such a file is not rewritten. Ok: how many changed.
pub(crate) fn remap_headers(j: &mut serde_json::Value, old: &Structs, new: &Structs) -> Result<usize, String> {
    use serde_json::{json, Value};
    let imports: Vec<String> = j.get("Imports").and_then(Value::as_array).map_or_else(Vec::new, |a| a.iter().map(|i| i.get("ObjectName").and_then(Value::as_str).unwrap_or_default().to_string()).collect());
    let mut changed = 0;
    for e in j.get_mut("Exports").and_then(Value::as_array_mut).into_iter().flatten() {
        let class = match e.get("ClassIndex").and_then(Value::as_i64) {
            Some(i) if i < 0 => imports.get((-i - 1) as usize).cloned().unwrap_or_default(),
            _ => continue,
        };
        if !old.contains_key(&class) || !new.contains_key(&class) {
            continue;
        }
        let (a, b) = (flat(old, &class), flat(new, &class));
        if a == b {
            continue;
        }
        let Some(h) = e.get_mut("OriginalUnversionedHeader").filter(|h| h.is_object()) else { continue };
        let Some(frags) = h.get("Fragments").and_then(Value::as_array).filter(|f| !f.is_empty()) else { continue };
        let mask: Vec<bool> = h.get("ZeroMask").and_then(Value::as_array).map_or_else(Vec::new, |m| m.iter().map(|b| b.as_bool().unwrap_or(false)).collect());
        let (mut items, mut at, mut zi) = (Vec::new(), 0u32, 0usize);
        for f in frags {
            let n = |k: &str| f.get(k).and_then(Value::as_u64).unwrap_or(0) as u32;
            at += n("SkipNum");
            let zeroes = f.get("bHasAnyZeroes").and_then(Value::as_bool).unwrap_or(false);
            for k in 0..n("ValueNum") {
                let z = zeroes && mask.get(zi).copied().unwrap_or(false);
                zi += zeroes as usize;
                items.push((at + k, z));
            }
            at += n("ValueNum");
        }
        let inv: HashMap<&(String, String), u32> = b.iter().map(|(i, p)| (p, *i)).collect();
        let mut out = Vec::with_capacity(items.len());
        for (i, z) in &items {
            let p = a.get(i).ok_or_else(|| format!("{class} index {i} is not in the older layout"))?;
            let to = inv.get(p).ok_or_else(|| format!("{class}.{} is gone or changed type", p.0))?;
            out.push((*to, *z));
        }
        if out.windows(2).any(|w| w[0].0 >= w[1].0) {
            return Err(format!("{class}: its properties change order"));
        }
        if out.iter().map(|o| o.0).eq(items.iter().map(|i| i.0)) {
            continue;
        }
        let (mut frags, mut zero_mask, mut pos, mut k) = (Vec::new(), Vec::new(), 0u32, 0usize);
        let frag = |skip: u32, start: u32, n: u32, zeroes: bool| json!({ "$type": "UAssetAPI.Unversioned.FFragment, UAssetAPI", "SkipNum": skip, "ValueNum": n, "bIsLast": false, "FirstNum": start, "bHasAnyZeroes": zeroes, "LastNum": (start + n).saturating_sub(1) });
        while k < out.len() {
            let start = out[k].0;
            let mut n = 1;
            while k + n < out.len() && out[k + n].0 == start + n as u32 && n < 127 {
                n += 1;
            }
            let mut skip = start - pos;
            while skip > 127 {
                frags.push(frag(127, pos + 127, 0, false));
                pos += 127;
                skip -= 127;
            }
            let zs: Vec<bool> = out[k..k + n].iter().map(|o| o.1).collect();
            let zeroes = zs.iter().any(|z| *z);
            frags.push(frag(skip, start, n as u32, zeroes));
            if zeroes {
                zero_mask.extend(zs);
            }
            pos = start + n as u32;
            k += n;
        }
        if let Some(last) = frags.last_mut() {
            last["bIsLast"] = json!(true);
        }
        h["Fragments"] = json!(frags);
        h["ZeroMask"] = json!(zero_mask);
        changed += 1;
    }
    Ok(changed)
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Moved {
    /// the newer game build
    build: u64,
    /// the build it is compared with (the next older USMAP on disk)
    from: u64,
    structs: Vec<String>,
}

static SEEN: Mutex<Option<(Vec<(u64, Option<Id>)>, Vec<Moved>)>> = Mutex::new(None);

/// What each game build moved since the one before it, for the USMAPs in `dir`, oldest first.
fn moves_in(dir: &Path) -> Vec<Moved> {
    let mut have: Vec<(u64, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            Some((crate::xtra_niagara::usmap_build(&p.to_string_lossy())?, p))
        })
        .collect();
    have.sort();
    have.dedup_by(|a, b| a.0 == b.0);
    // the newest few: what moved long ago is in every update since (each file takes a moment to unpack and read)
    let skip = have.len().saturating_sub(4);
    have.drain(..skip);
    let mappings: Vec<_> = have.iter().map(|(_, p)| Mapping::load(p)).collect();
    let key = have.iter().zip(&mappings).map(|((b, _), m)| (*b, m.as_ref().ok().map(|m| m.id))).collect::<Vec<_>>();
    if let Some((k, m)) = SEEN.lock().unwrap().as_ref() {
        if *k == key {
            return m.clone();
        }
    }
    let mut out = Vec::new();
    let mut prev: Option<(u64, Arc<Structs>)> = None;
    let mut complete = true;
    for ((b, p), mapping) in have.iter().zip(mappings) {
        match mapping.and_then(|m| layout(&m)) {
            Ok(s) => {
                if let Some((pb, ps)) = &prev {
                    out.push(Moved { build: *b, from: *pb, structs: moved(ps, &s) });
                }
                prev = Some((*b, s));
            }
            Err(e) => {
                log::warn!("[usmap diff] {}: {e}", p.display());
                complete = false;
                prev = None; // a gap: the next one is not compared across it
            }
        }
    }
    if complete {
        *SEEN.lock().unwrap() = Some((key, out.clone()));
    }
    out
}

/// What each game build moved, from the managed USMAP folder.
pub(crate) fn moves() -> Vec<Moved> {
    moves_in(&crate::vfx_updater::commands::managed_usmap_dir())
}

/// Every layout the game builds on disk moved (moves(), the newest few USMAPs).
pub(crate) fn moved_lately() -> std::collections::HashSet<String> {
    moves().into_iter().flat_map(|m| m.structs).collect()
}

/// A move known for certain, for a PC that has no older mappings: the struct, the build, and when the build before it and the build
/// itself were out (Unix seconds, the depot's own commits of their USMAPs).
const KNOWN_MOVES: &[(&str, u64, u64, u64)] = &[
    ("MaterialInstanceBasePropertyOverrides", 4_042_190, 1_793_895_778, 1_794_569_214), // 2026-11-05, 2026-11-13
    ("MaterialInstance", 4_190_311, 1_796_297_564, 1_796_993_287),                      // 2026-12-03, 2026-12-11
];

/// Whether a file made at `made` (Unix seconds, 0 when not known) is from before a game build that moved one of `names`, or
/// from after the last one. Older only when it is a day or more older than the mappings of the build before that one, newer only when it
/// is a day or more newer than the mappings of each. Never by the game's files: a reinstall gives them all new dates. A
/// move whose date cannot be had leaves it unknown.
/// Also whether it is all there is to know: not while a date or mappings that could tell are missing (offline, an unreadable file).
pub(crate) async fn age(names: &[&str], made: u64) -> (crate::xtra_mi_layout::Age, bool) {
    // the newest few mappings first, so what moved is the same for every mod of a scan, whichever one's search downloaded them
    if let Some(n) = newest_on_disk() {
        crate::xtra_niagara::fetch_newest_before(n, 3).await;
    }
    // "nothing moved since" only where the mappings on disk reach back, one to the next, to a build the moves are known up to, or to one
    // from before the mod
    let seen = moves();
    let reach = seen.iter().map(|m| m.from).min();
    let newest = newest_on_disk();
    // a file that cannot be read is in no comparison: what it or a later one moved is not known
    let whole = chained(&seen) && seen.last().map(|m| m.build) == newest;
    let told = newest.is_some_and(|n| n <= KNOWN_UP_TO) || (whole && match reach {
        Some(r) if r <= KNOWN_UP_TO => true,
        Some(r) => crate::xtra_niagara::usmap_out(r).await.is_some_and(|at| at + 86_400 < made),
        None => false,
    });
    let mut builds: Vec<(Option<u64>, Option<u64>)> = KNOWN_MOVES.iter().filter(|(n, ..)| names.contains(n)).map(|(_, _, before, at)| (Some(*before), Some(*at))).collect();
    let known = |m: &Moved| KNOWN_MOVES.iter().any(|(n, b, ..)| names.contains(n) && *b == m.build);
    for m in seen.into_iter().filter(|m| m.structs.iter().any(|s| names.contains(&s.as_str())) && !known(m)) {
        builds.push((crate::xtra_niagara::usmap_out(m.from).await, crate::xtra_niagara::usmap_out(m.build).await));
    }
    use crate::xtra_mi_layout::Age;
    let dated = builds.iter().all(|(before, at)| before.is_some() && at.is_some());
    match age_among(made, &builds) {
        Age::Newer if !told => (Age::Unknown, false),
        Age::Unknown => (Age::Unknown, told && dated),
        age => (age, true),
    }
}

/// KNOWN_MOVES has every move up to this build (every mapping from 3006564 on was compared).
const KNOWN_UP_TO: u64 = 4_190_311;

/// Whether each comparison starts where the one before it ended: a mappings file that could not be read leaves a gap.
fn chained(moves: &[Moved]) -> bool {
    moves.windows(2).all(|w| w[0].build == w[1].from)
}

/// The newest build there are mappings of on disk.
fn newest_on_disk() -> Option<u64> {
    let dir = std::fs::read_dir(crate::vfx_updater::commands::managed_usmap_dir()).ok()?;
    dir.flatten().filter_map(|e| crate::xtra_niagara::usmap_build(&e.path().to_string_lossy())).max()
}

fn age_among(made: u64, builds: &[(Option<u64>, Option<u64>)]) -> crate::xtra_mi_layout::Age {
    use crate::xtra_mi_layout::Age;
    const DAY: u64 = 86_400;
    if made == 0 {
        Age::Unknown
    } else if builds.iter().any(|(before, _)| before.is_some_and(|b| made + DAY < b)) {
        Age::Older
    } else if builds.iter().all(|(_, at)| at.is_some_and(|a| made > a + DAY)) {
        Age::Newer
    } else {
        Age::Unknown
    }
}

/// The layouts the Mod Updater handles: every moved property layout is rewritten (remap_headers, xtra_mi_layout.rs),
/// and Animation Blueprints are left out and flagged (xtra_broken.rs). Kept as a list for a layout it ever cannot.
const NOT_HANDLED: &[&str] = &[];

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutNews {
    newest: Option<Moved>,
    /// of its structs, those the Mod Updater neither rewrites nor flags itself
    not_handled: Vec<String>,
}

/// The Mod Updater's USMAP section: what the newest game build on disk moved, and what of that it does not handle yet.
#[tauri::command(async)]
pub fn xtra_layout_moves() -> LayoutNews {
    let newest = moves().into_iter().max_by_key(|m| m.build);
    let not_handled = newest.as_ref().map_or_else(Vec::new, |m| m.structs.iter().filter(|s| NOT_HANDLED.contains(&s.as_str())).cloned().collect());
    LayoutNews { newest, not_handled }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn mapping(slot: u16) -> Vec<u8> {
        let mut body = b"\x02\0\0\0\x0bAnimMontage\x04Rate".to_vec();
        body.extend([0u32, 1, 0, u32::MAX].into_iter().flat_map(u32::to_le_bytes));
        body.extend([2u16, 1, slot].into_iter().flat_map(u16::to_le_bytes));
        body.extend([1, 1, 0, 0, 0, 2]);
        let size = (body.len() as u32).to_le_bytes();
        [b"\xc4\x30\0\0".as_slice(), &size, &size, &body].concat()
    }

    fn check_mapping_replacement(warm: bool) {
        use crate::xtra_iostore_read::tests::rewrite;
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("5.3.2-200001+++test.usmap");
        let b = dir.path().join("5.3.2-200002+++test.usmap");
        let class = "AnimMontage";
        let answers = || {
            let (a, b) = (Mapping::load(&a).unwrap(), Mapping::load(&b).unwrap());
            (layout(&b).unwrap()[class].2[0].0, reads_alike(&a, &b, &[class.to_string()]), moved_between(&a, &b).unwrap().contains(class), moves_in(dir.path()))
        };
        let expected = |structs| vec![Moved { from: 200001, build: 200002, structs }];
        rewrite(&a, &mapping(0), 100);
        if warm {
            rewrite(&b, &mapping(0), 100);
            assert_eq!(answers(), (0, true, false, expected(vec![])));
        }
        rewrite(&b, &mapping(1), 100);
        assert_eq!(answers(), (1, false, true, expected(vec![class.to_string()])));
        let mut invalid = mapping(1);
        invalid[0] = 0;
        rewrite(&b, &invalid, 100);
        let (first, bad) = (Mapping::load(&a).unwrap(), Mapping::load(&b).unwrap());
        assert!(layout(&bad).is_err());
        assert!(!reads_alike(&first, &bad, &[class.to_string()]));
        assert!(moved_between(&first, &bad).is_err());
        assert!(moves_in(dir.path()).is_empty());
        rewrite(&b, &mapping(0), 100);
        assert_eq!(answers(), (0, true, false, expected(vec![])));
    }

    #[test]
    fn same_size_mapping_replacement() {
        check_mapping_replacement(true);
    }

    #[test]
    fn cold_mapping_comparison() {
        check_mapping_replacement(false);
    }

    #[test]
    fn mappings_read_alike_only_with_every_struct_and_enum_the_classes_reach_the_same() {
        let mi = |overrides: &str, blend: &str| s(&[
            ("MaterialInstance", None, 2, &[(0, "BasePropertyOverrides", overrides), (1, "BlendMode", blend)]),
            ("MaterialInstanceConstant", Some("MaterialInstance"), 0, &[]),
            ("MaterialInstanceBasePropertyOverrides", None, 1, &[(0, "TwoSided", "Bool")]),
            ("Other", None, 1, &[(0, "X", "Int")]),
        ]);
        let base = mi("Struct<MaterialInstanceBasePropertyOverrides>", "Enum<EBlendMode>");
        let mut later = base.clone();
        later.insert("Other".into(), (None, 2, vec![(0, 1, "X".into(), "Int".into()), (1, 1, "Y".into(), "Int".into())]));
        let e = |m: &[&str]| -> Enums { [("EBlendMode".to_string(), m.iter().enumerate().map(|(i, n)| (i as u64, n.to_string())).collect())].into() };
        let (two, three) = (e(&["Opaque", "Masked"]), e(&["Opaque", "Translucent", "Masked"]));
        let mic = ["MaterialInstanceConstant"];
        assert!(alike_in(&base, &later, &two, &two, &mic), "a struct the materials do not reach moved");
        assert!(!alike_in(&base, &base, &two, &three, &mic), "an enum a material holds gained a member");
        let mut inner = base.clone();
        inner.insert("MaterialInstanceBasePropertyOverrides".into(), (None, 2, vec![(1, 1, "TwoSided".into(), "Bool".into())]));
        assert!(!alike_in(&base, &inner, &two, &two, &mic), "a struct inside the parent class moved");
        assert!(!alike_in(&base, &base, &two, &two, &[]), "no classes: nothing is known alike");
        assert!(!alike_in(&base, &later, &two, &two, &["MaterialInstanceConstant", "Absent"]), "a class neither map holds proves nothing");
        let none: Enums = Default::default();
        assert!(!alike_in(&base, &base, &none, &none, &mic), "an enum neither map holds proves nothing");
        let lost_inner = mi("Struct<Gone>", "Enum<EBlendMode>");
        assert!(!alike_in(&lost_inner, &lost_inner, &two, &two, &mic), "a struct inside it neither map holds proves nothing");
        let mut orphan = base.clone();
        orphan.remove("MaterialInstance");
        assert!(!alike_in(&orphan, &orphan, &two, &two, &mic), "a parent neither map holds proves nothing");
        let mut one_sided = base.clone();
        one_sided.insert("MaterialInstanceDynamic".into(), (None, 0, vec![]));
        assert!(!alike_in(&base, &one_sided, &two, &two, &["MaterialInstance"]), "an empty class only one map holds proves nothing");
    }

    /// Real mappings still read alike for materials (the skip still fires): the saved USMAPs, skipped where they are absent
    #[test]
    #[ignore]
    fn real_mappings_read_alike_for_materials() {
        let dir = Path::new(&std::env::var("APPDATA").unwrap_or_default()).join("repakxtra").join("Usmap");
        let usmap = |b: &str| dir.join(format!("5.3.2-{b}+++depot_marvel+S11.0_release-Marvel.usmap"));
        let mic = ["MaterialInstanceConstant".to_string()];
        for (a, b) in [("4117081", "4159728"), ("4066382", "4117081")].map(|(a, b)| (usmap(a), usmap(b))) {
            if !a.is_file() || !b.is_file() {
                println!("skipped: {} or {} absent", a.display(), b.display());
                continue;
            }
            assert!(reads_alike(&Mapping::load(&a).unwrap(), &Mapping::load(&b).unwrap(), &mic), "{} and {} should read materials alike", a.display(), b.display());
        }
    }

    fn s(entries: &[(&str, Option<&str>, u16, &[(u16, &str, &str)])]) -> Structs {
        entries
            .iter()
            .map(|(n, parent, count, props)| (n.to_string(), (parent.map(String::from), *count, props.iter().map(|(i, p, t)| (*i, 1, p.to_string(), t.to_string())).collect())))
            .collect()
    }

    #[test]
    fn a_mods_age_is_told_only_for_certain() {
        use crate::xtra_mi_layout::Age::{Newer, Older, Unknown};
        let (before, at, day) = (1_793_895_778, 1_794_569_214, 86_400);
        let moves = [(Some(before), Some(at))];
        assert_eq!(age_among(before - day - 1, &moves), Older);
        assert_eq!(age_among(before - 10, &moves), Unknown, "the same day");
        assert_eq!(age_among((before + at) / 2, &moves), Unknown, "between the two builds");
        assert_eq!(age_among(at + day + 1, &moves), Newer);
        assert_eq!(age_among(0, &moves), Unknown, "no date says nothing");
        assert_eq!(age_among(at + day + 1, &[moves[0], (None, None)]), Unknown, "another move, whose date is not known");
        assert_eq!(age_among(before - day - 1, &[moves[0], (None, None)]), Older);
        assert_eq!(age_among(at, &[]), Newer, "nothing moved");
        let m = |from, build| Moved { from, build, structs: Vec::new() };
        assert!(chained(&[m(1, 2), m(2, 3)]) && !chained(&[m(1, 2), m(3, 4)]) && chained(&[]));
    }

    #[test]
    fn an_inserted_property_moves_a_struct_and_its_children_one_added_last_does_not() {
        let old = s(&[
            ("Overrides", None, 3, &[(0, "bOverride_A", "Bool"), (1, "TwoSided", "Bool"), (2, "BlendMode", "Byte")]),
            ("Child", Some("Overrides"), 1, &[(0, "Extra", "Int")]),
            ("Tail", None, 1, &[(0, "A", "Int")]),
            ("Gone", None, 1, &[(0, "A", "Int")]),
        ]);
        let new = s(&[
            ("Overrides", None, 4, &[(0, "bOverride_A", "Bool"), (1, "bNew", "Bool"), (2, "TwoSided", "Bool"), (3, "BlendMode", "Byte")]),
            ("Child", Some("Overrides"), 1, &[(0, "Extra", "Int")]),
            ("Tail", None, 2, &[(0, "A", "Int"), (1, "B", "Int")]),
        ]);
        assert_eq!(moved(&old, &new), vec!["Child".to_string(), "Overrides".to_string()], "inserted, and through a parent; appended moves nothing; a removed struct is not compared");
    }

    #[test]
    fn unchanged_child_still_checks_new_parent_and_cycles() {
        let a = s(&[("Child", Some("Base"), 0, &[]), ("Loop", Some("Loop"), 1, &[(0, "A", "Int")])]);
        let mut b = a.clone();
        b.extend(s(&[("Base", None, 1, &[(0, "A", "Int")])]));
        assert_eq!(moved_itself(&b, &a), ["Child".to_string()].into_iter().collect());
        assert!(moved_itself(&a, &b).is_empty());
    }

    #[test]
    fn one_class_is_compared_without_the_rest() {
        let anim = |base: &[(u16, &str, &str)], event: &[(u16, &str, &str)]| s(&[("AnimSequenceBase", None, base.len() as u16, base), ("AnimMontage", Some("AnimSequenceBase"), 1, &[(0, "Events", "Array<Struct<AnimNotifyEvent>>")]), ("AnimNotifyEvent", None, event.len() as u16, event), ("Other", None, 1, &[(0, "A", "Int")])]);
        let old = anim(&[(0, "Notifies", "Array"), (1, "SequenceLength", "Float")], &[(0, "Trigger", "Float")]);
        let moved = anim(&[(0, "Notifies", "Array"), (1, "Layers", "Array"), (2, "SequenceLength", "Float")], &[(0, "Trigger", "Float")]);
        let inner = anim(&[(0, "Notifies", "Array"), (1, "SequenceLength", "Float")], &[(0, "Color", "Int"), (1, "Trigger", "Float")]);
        assert!(any_moved_in(&old, &moved, &["AnimMontage"]), "through its parent");
        assert!(any_moved_in(&old, &inner, &["AnimMontage"]), "a struct inside it");
        assert!(!any_moved_in(&old, &moved, &["Other"]) && !any_moved_in(&old, &old, &["Anim"]));
        assert!(!any_moved_in(&old, &moved, &["Niagara"]), "none of that name");
    }

    #[test]
    fn a_struct_holding_a_moved_one_moves_too() {
        let old = s(&[("Inner", None, 1, &[(0, "A", "Int")]), ("Outer", None, 1, &[(0, "Items", "Array<Struct<Inner>>")]), ("Other", None, 1, &[(0, "B", "Struct<InnerX>")])]);
        let new = s(&[("Inner", None, 2, &[(0, "N", "Int"), (1, "A", "Int")]), ("Outer", None, 1, &[(0, "Items", "Array<Struct<Inner>>")]), ("Other", None, 1, &[(0, "B", "Struct<InnerX>")])]);
        assert_eq!(moved(&old, &new), vec!["Inner".to_string(), "Outer".to_string()], "held in an array moves; a longer name does not match");
    }

    fn header(indices: &[(u32, bool)]) -> serde_json::Value {
        // one fragment per run, as the tool reads them
        let (mut frags, mut mask, mut pos, mut k) = (vec![], vec![], 0, 0);
        while k < indices.len() {
            let mut n = 1;
            while k + n < indices.len() && indices[k + n].0 == indices[k].0 + n as u32 {
                n += 1;
            }
            let zeroes = indices[k..k + n].iter().any(|i| i.1);
            if zeroes {
                mask.extend(indices[k..k + n].iter().map(|i| i.1));
            }
            frags.push(serde_json::json!({ "SkipNum": indices[k].0 - pos, "ValueNum": n, "bIsLast": k + n == indices.len(), "bHasAnyZeroes": zeroes }));
            pos = indices[k].0 + n as u32;
            k += n;
        }
        serde_json::json!({ "Fragments": frags, "ZeroMask": mask })
    }

    fn indices(h: &serde_json::Value) -> Vec<(u32, bool)> {
        let mask: Vec<bool> = h["ZeroMask"].as_array().unwrap().iter().map(|b| b.as_bool().unwrap()).collect();
        let (mut out, mut at, mut zi) = (vec![], 0, 0);
        for f in h["Fragments"].as_array().unwrap() {
            assert!(f["SkipNum"].as_u64().unwrap() <= 127 && f["ValueNum"].as_u64().unwrap() <= 127, "{f}");
            at += f["SkipNum"].as_u64().unwrap() as u32;
            for k in 0..f["ValueNum"].as_u64().unwrap() as u32 {
                let z = f["bHasAnyZeroes"].as_bool().unwrap() && mask[zi];
                zi += f["bHasAnyZeroes"].as_bool().unwrap() as usize;
                out.push((at + k, z));
            }
            at += f["ValueNum"].as_u64().unwrap() as u32;
        }
        assert!(h["Fragments"].as_array().unwrap().last().unwrap()["bIsLast"].as_bool().unwrap());
        out
    }

    #[test]
    fn an_export_header_follows_its_properties_to_their_new_indices() {
        // 4042190: MaterialInstance gained a property before StaticParametersRuntime, a child class reads the parent's first
        let old = s(&[("Base", None, 3, &[(0, "A", "Int"), (1, "B", "Int"), (2, "C", "Int")]), ("MIC", Some("Base"), 1, &[(0, "D", "Int")])]);
        let new = s(&[("Base", None, 4, &[(0, "A", "Int"), (1, "New", "Int"), (2, "B", "Int"), (3, "C", "Int")]), ("MIC", Some("Base"), 1, &[(0, "D", "Int")])]);
        let mut j = serde_json::json!({ "Imports": [{ "ObjectName": "MIC" }, { "ObjectName": "Unknown" }],
            "Exports": [{ "ClassIndex": -1, "OriginalUnversionedHeader": header(&[(0, false), (1, true), (3, false)]) },
                        { "ClassIndex": -2, "OriginalUnversionedHeader": header(&[(1, false)]) },
                        { "ClassIndex": 1, "OriginalUnversionedHeader": header(&[(1, false)]) }] });
        assert_eq!(remap_headers(&mut j, &old, &new), Ok(1));
        // the class's own D is 0, its parent's A, B, C follow: D, A and C remapped, the zero bit with A
        assert_eq!(indices(&j["Exports"][0]["OriginalUnversionedHeader"]), vec![(0, false), (1, true), (4, false)], "the zero bit goes with its property");
        assert_eq!(indices(&j["Exports"][1]["OriginalUnversionedHeader"]), vec![(1, false)], "a class neither layout has keeps its header");
        assert_eq!(indices(&j["Exports"][2]["OriginalUnversionedHeader"]), vec![(1, false)], "a class the package defines keeps its header");
        // a property gone or changed type: the file is refused
        let gone = s(&[("Base", None, 2, &[(0, "A", "Int"), (1, "C", "Int")]), ("MIC", Some("Base"), 1, &[(0, "D", "Int")])]);
        let mut k = serde_json::json!({ "Imports": [{ "ObjectName": "MIC" }], "Exports": [{ "ClassIndex": -1, "OriginalUnversionedHeader": header(&[(2, false)]) }] });
        assert!(remap_headers(&mut k, &old, &gone).unwrap_err().contains("B is gone"));
        let retyped = s(&[("Base", None, 4, &[(0, "A", "Int"), (1, "New", "Int"), (2, "B", "Float"), (3, "C", "Int")]), ("MIC", Some("Base"), 1, &[(0, "D", "Int")])]);
        assert!(remap_headers(&mut k, &old, &retyped).is_err());
    }

    #[test]
    fn a_remapped_header_splits_runs_and_skips_at_127() {
        let props = |n: u16, at: u16| (0..n).map(|i| (i + if i >= at { 1 } else { 0 }, format!("P{i}"), "Int".to_string())).collect::<Vec<_>>();
        let build = |n: u16, insert: Option<u16>| -> Structs {
            let mut p: Vec<(u16, u8, String, String)> = props(n, insert.unwrap_or(u16::MAX)).into_iter().map(|(i, name, t)| (i, 1, name, t)).collect();
            if let Some(at) = insert {
                p.push((at, 1, "New".into(), "Int".into()));
            }
            [("C".to_string(), (None, n + insert.is_some() as u16, p))].into_iter().collect()
        };
        let (old, new) = (build(300, None), build(300, Some(0)));
        let want: Vec<(u32, bool)> = (0..130).map(|i| (i, i % 2 == 0)).chain([(299, false)]).collect();
        let mut j = serde_json::json!({ "Imports": [{ "ObjectName": "C" }], "Exports": [{ "ClassIndex": -1, "OriginalUnversionedHeader": header(&want) }] });
        assert_eq!(remap_headers(&mut j, &old, &new), Ok(1));
        assert_eq!(indices(&j["Exports"][0]["OriginalUnversionedHeader"]), want.iter().map(|(i, z)| (i + 1, *z)).collect::<Vec<_>>());
    }

    /// The installed game's USMAPs (--ignored --nocapture): 3984769 must move the material overrides.
    #[test]
    #[ignore]
    fn real_usmaps() {
        let t = std::time::Instant::now();
        let m = moves();
        println!("{:?} in {:?}", m.iter().map(|m| (m.from, m.build, m.structs.len())).collect::<Vec<_>>(), t.elapsed());
        let at = m.iter().find(|m| m.build == 3984769).expect("3984769 on disk");
        println!("{:?}", at.structs);
        assert!(at.structs.iter().any(|s| s == "MaterialInstanceBasePropertyOverrides"));
    }
}
