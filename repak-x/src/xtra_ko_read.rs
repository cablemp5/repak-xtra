//! KO prompts read and recolored straight from the containers: the editor gets the JSON shape UAssetTool gives it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use rayon::prelude::*;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::xtra_asset_read::{kind_of, trace, Block, Declared, Kind, Pkg, Room, Schema, Scripts, Target};
use crate::xtra_container_write::{chunk_id, package_id};
use crate::xtra_iostore_read::{lookup_key, package_imports, png_of, streamed_texture, Container, Index};
use crate::xtra_usmap_diff::{flat, unpacked, Enums, Mapping, Structs};
use crate::xtra_zen::Package;

type Res<T> = Result<T, String>;
type Fields = HashMap<String, HashMap<u32, (String, String)>>;

/// The kind of a .ubulk's chunk.
const BULK: u8 = 2;

fn array<const N: usize>(b: &[u8], o: usize) -> Res<[u8; N]> {
    o.checked_add(N).and_then(|end| b.get(o..end)).and_then(|s| s.try_into().ok()).ok_or_else(|| "a value past its end".to_string())
}
fn i32_at(b: &[u8], o: usize) -> Res<i32> {
    array(b, o).map(i32::from_le_bytes)
}
fn float(v: f64) -> Res<Value> {
    // UAssetTool's spelling of a zero: the editor's `||` tells it from a plain 0
    if v == 0.0 {
        return Ok(json!(if v.is_sign_negative() { "-0" } else { "+0" }));
    }
    serde_json::Number::from_f64(v).map(Value::Number).ok_or_else(|| "a number that is not finite".to_string())
}
fn f32_at(b: &[u8], o: usize) -> Res<Value> {
    float(f64::from(f32::from_le_bytes(array(b, o)?)))
}
fn f64_at(b: &[u8], o: usize) -> Res<Value> {
    float(f64::from_le_bytes(array(b, o)?))
}

/// A color's place: its export, the property names down to it as the editor walks them, and where its bytes are in the package.
#[derive(Clone, Debug, PartialEq)]
struct Site {
    export: usize,
    object: String,
    path: Vec<String>,
    at: usize,
    rgb: [f32; 3],
}

/// The part of the mappings that some packages use.
struct Layouts {
    structs: Structs,
    enums: Enums,
    schema: Schema,
}

impl Layouts {
    fn of(mapping: &Mapping, scripts: &Arc<Scripts>, packages: &[Pkg]) -> Res<Layouts> {
        let used = packages.iter().flat_map(|p| p.imports.iter().chain(p.exports.iter().flat_map(|e| [&e.class, &e.super_struct])));
        let ids: HashSet<u64> = used.filter_map(|t| if let Target::Script(id) = t { Some(*id) } else { None }).collect();
        let names: Vec<&str> = ids.into_iter().filter_map(|id| scripts.name(id)).collect();
        let (structs, enums) = unpacked(mapping)?.of(&names)?;
        let schema = Schema::new(&structs, &enums, scripts.clone());
        Ok(Layouts { structs, enums, schema })
    }
}

/// One object's properties, written as the editor reads them. trace() has read the same bytes to their end before.
struct Write<'a> {
    b: &'a [u8],
    o: usize,
    pkg: &'a Pkg<'a>,
    l: &'a Layouts,
    known: &'a mut Fields,
    blocks: &'a [Block],
    next: usize,
    path: Vec<String>,
    colors: Vec<(Vec<String>, usize)>,
    room: &'a mut Room,
}

/// About what one property takes as JSON in memory.
const OBJECT: usize = 1024;

fn prop(kind: &str, name: &str, value: Value) -> Value {
    json!({ "$type": format!("{kind}PropertyData"), "Name": name, "Value": value })
}
fn structure(of: &str, name: &str, value: Vec<Value>) -> Value {
    json!({ "$type": "StructPropertyData", "StructType": of, "Name": name, "Value": value })
}

impl Write<'_> {
    fn take(&mut self, n: usize) -> Res<usize> {
        let at = self.o;
        self.o = at.checked_add(n).filter(|end| *end <= self.b.len()).ok_or("a value past its end")?;
        Ok(at)
    }
    fn count(&mut self) -> Res<usize> {
        let at = self.take(4)?;
        usize::try_from(i32_at(self.b, at)?).ok().filter(|n| *n <= self.b.len()).ok_or_else(|| "a count longer than its data".to_string())
    }
    fn name(&mut self) -> Res<String> {
        let at = self.take(8)?;
        let (i, n) = (i32_at(self.b, at)?, i32_at(self.b, at + 4)?);
        let text = usize::try_from(i).ok().and_then(|i| self.pkg.names.get(i)).ok_or("a name the package does not have")?;
        Ok(if n == 0 { text.to_string() } else { format!("{text}_{}", i64::from(n) - 1) })
    }

    /// The run of properties that starts here.
    fn fields(&mut self) -> Res<Vec<Value>> {
        let blocks = self.blocks;
        let block = blocks.get(self.next).filter(|b| b.header.start == self.o).ok_or("properties that do not start here")?;
        self.next += 1;
        self.o = block.header.end;
        let mut out = Vec::with_capacity(block.items.len());
        for item in &block.items {
            self.room.take(OBJECT + item.name.len())?;
            let of = item.of.as_deref().ok_or_else(|| format!("{} is of a class the mappings do not have", item.name))?;
            if !self.known.contains_key(of) {
                self.known.insert(of.to_string(), flat(&self.l.structs, of));
            }
            let (spelled, ty) = u32::try_from(item.index).ok().and_then(|i| self.known[of].get(&i)).cloned().ok_or_else(|| format!("{} is not in the mappings", item.name))?;
            let slot = spelled.strip_prefix(&*item.name).ok_or("a property at another's place")?;
            let slot: usize = if slot.is_empty() { 0 } else { slot.trim_matches(['[', ']']).parse().map_err(|_| "a property at another's place")? };
            self.path.push(item.name.to_string());
            let done = if item.zero {
                self.zero(&ty, &item.name)
            } else {
                self.o = item.at.start;
                self.value(&ty, &item.name, false)?.filter(|_| self.o == item.at.end)
            };
            self.path.pop();
            self.o = item.at.end;
            while blocks.get(self.next).is_some_and(|b| b.header.start < item.at.end) {
                self.next += 1;
            }
            let mut done = done.unwrap_or_else(|| prop("Unread", &item.name, Value::Null));
            if slot > 0 {
                done["ArrayIndex"] = slot.into();
            }
            out.push(done);
        }
        Ok(out)
    }

    fn enumerated(&self, of: &str, value: u64) -> Option<String> {
        self.l.enums.get(of)?.iter().find(|(v, _)| *v == value).map(|(_, n)| n.to_string())
    }

    /// A property saved as zero, without its bytes.
    fn zero(&self, ty: &str, name: &str) -> Option<Value> {
        let (kind, of) = ty.split_once('<').map_or((ty, ""), |(k, of)| (k, of.trim_end_matches('>')));
        Some(match kind {
            "Struct" => structure(of, name, Vec::new()),
            "Array" => prop("Array", name, json!([])),
            "Bool" => prop("Bool", name, json!(false)),
            "Float" | "Double" => prop("Float", name, json!("+0")),
            "Enum" => prop("Enum", name, json!(self.enumerated(of.split(',').next()?, 0)?)),
            "Name" => prop("Name", name, json!("None")),
            "Int" | "UInt32" | "Int64" | "UInt64" | "Int16" | "UInt16" | "Int8" | "Byte" | "Object" | "Interface" | "WeakObject" | "LazyObject" => prop("Int", name, json!(0)),
            _ => return None,
        })
    }

    /// None: a kind the editor never reads.
    fn value(&mut self, ty: &str, name: &str, boxed: bool) -> Res<Option<Value>> {
        let b = self.b;
        let inside = |open: &str| ty.strip_prefix(open).and_then(|t| t.strip_suffix('>'));
        if let Some(of) = inside("Array<") {
            let n = self.count()?;
            let mut all = Vec::with_capacity(n);
            for i in 0..n {
                self.room.take(OBJECT)?;
                let i = i.to_string();
                self.path.push(i.clone());
                let v = self.value(of, &i, true)?;
                self.path.pop();
                let Some(v) = v else { return Ok(None) };
                all.push(v);
            }
            return Ok(Some(prop("Array", name, Value::Array(all))));
        }
        if let Some(of) = inside("Struct<") {
            return self.strukt(of, name);
        }
        if let Some(of) = inside("Enum<") {
            let (of, storage) = of.split_once(',').unwrap_or((of, "Byte"));
            let text = if boxed {
                Some(self.name()?)
            } else {
                let width = match storage {
                    "Byte" | "Int8" => 1,
                    "Int16" | "UInt16" => 2,
                    "Int" | "UInt32" => 4,
                    "Int64" | "UInt64" => 8,
                    _ => return Ok(None),
                };
                let at = self.take(width)?;
                let mut value = [0; 8];
                value[..width].copy_from_slice(&b[at..at + width]);
                self.enumerated(of, u64::from_le_bytes(value))
            };
            return Ok(text.map(|t| prop("Enum", name, json!(t))));
        }
        let at = self.o;
        let (kind, width, value) = match ty {
            "Bool" => ("Bool", 1, json!(array::<1>(b, at)? != [0])),
            "Byte" => ("Int", 1, json!(u8::from_le_bytes(array(b, at)?))),
            "Int8" => ("Int", 1, json!(i8::from_le_bytes(array(b, at)?))),
            "Int16" => ("Int", 2, json!(i16::from_le_bytes(array(b, at)?))),
            "UInt16" => ("Int", 2, json!(u16::from_le_bytes(array(b, at)?))),
            "Int" => ("Int", 4, json!(i32_at(b, at)?)),
            "UInt32" => ("Int", 4, json!(u32::from_le_bytes(array(b, at)?))),
            "Int64" => ("Int", 8, json!(i64::from_le_bytes(array(b, at)?))),
            "UInt64" => ("Int", 8, json!(u64::from_le_bytes(array(b, at)?))),
            "Float" => ("Float", 4, f32_at(b, at)?),
            "Double" => ("Float", 8, f64_at(b, at)?),
            "Object" | "Interface" | "WeakObject" | "LazyObject" => ("Object", 4, json!(i32_at(b, at)?)),
            "Name" => ("Name", 0, json!(self.name()?)),
            "Str" => ("Str", 0, json!(self.text()?)),
            _ => return Ok(None),
        };
        self.take(width)?;
        Ok(Some(prop(kind, name, value)))
    }

    fn text(&mut self) -> Res<String> {
        let at = self.take(4)?;
        let n = i32_at(self.b, at)?;
        let bytes = n.unsigned_abs() as usize * if n < 0 { 2 } else { 1 };
        let at = self.take(bytes)?;
        let bytes = &self.b[at..self.o];
        let text = if n < 0 {
            String::from_utf16_lossy(&bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
        } else {
            String::from_utf8_lossy(bytes).into_owned()
        };
        Ok(text.trim_end_matches('\0').to_string())
    }

    fn strukt(&mut self, of: &str, name: &str) -> Res<Option<Value>> {
        let b = self.b;
        if self.blocks.get(self.next).is_some_and(|x| x.header.start == self.o) {
            return Ok(Some(structure(of, name, self.fields()?)));
        }
        let value = match of {
            "LinearColor" => {
                let at = self.take(16)?;
                let mut path = self.path.clone();
                path.push(name.to_string());
                self.colors.push((path, at));
                json!({ "R": f32_at(b, at)?, "G": f32_at(b, at + 4)?, "B": f32_at(b, at + 8)?, "A": f32_at(b, at + 12)? })
            }
            "Vector2D" => {
                let at = self.take(16)?;
                json!({ "X": f64_at(b, at)?, "Y": f64_at(b, at + 8)? })
            }
            "DeprecateSlateVector2D" | "Vector2f" => {
                let at = self.take(8)?;
                json!({ "X": f32_at(b, at)?, "Y": f32_at(b, at + 4)? })
            }
            "Guid" => {
                let at = self.take(16)?;
                let mut n = [0u32; 4];
                for (i, n) in n.iter_mut().enumerate() {
                    *n = u32::from_le_bytes(array(b, at + i * 4)?);
                }
                json!(format!("{{{:08X}-{:04X}-{:04X}-{:04X}-{:04X}{:08X}}}", n[0], n[1] >> 16, n[1] & 0xffff, n[2] >> 16, n[2] & 0xffff, n[3]))
            }
            "FrameNumber" => {
                let at = self.take(4)?;
                json!({ "Value": i32_at(b, at)? })
            }
            "MovieSceneFrameRange" => {
                let at = self.take(10)?;
                let bound = |o: usize| -> Res<Value> {
                    let kind = ["Exclusive", "Inclusive", "Open"].get(usize::from(b[o])).ok_or("a range of no known kind")?;
                    Ok(json!({ "Type": kind, "Value": { "Value": i32_at(b, o + 1)? } }))
                };
                json!({ "LowerBound": bound(at)?, "UpperBound": bound(at + 5)? })
            }
            "MovieSceneFloatChannel" => self.channel()?,
            _ => return Ok(None),
        };
        // a struct the engine saves with its own code holds one value of its own name
        Ok(Some(structure(of, name, vec![prop(of, name, value)])))
    }

    /// A curve: its keys' frames, then each key's value, tangents, and how it runs to the next.
    fn channel(&mut self) -> Res<Value> {
        let b = self.b;
        self.take(2)?;
        let width = self.count()?;
        let n = self.count()?;
        self.room.take(n.saturating_mul(2 * OBJECT))?;
        let at = self.take(n * 4)?;
        let times = (0..n).map(|i| Ok(json!({ "Value": i32_at(b, at + i * 4)? }))).collect::<Res<Vec<_>>>()?;
        let key = self.count()?;
        let n = self.count()?;
        if (width, key) != (4, 28) || n != times.len() {
            return Err("a curve of another build".into());
        }
        let at = self.take(n * key)?;
        let values = (0..n)
            .map(|i| {
                let k = at + i * key;
                let interp = ["RCIM_Linear", "RCIM_Constant", "RCIM_Cubic", "RCIM_None"].get(usize::from(b[k + 24])).ok_or("a key of no known kind")?;
                Ok(json!({ "Value": f32_at(b, k)?, "Tangent": { "ArriveTangent": f32_at(b, k + 4)?, "LeaveTangent": f32_at(b, k + 8)? }, "InterpMode": interp }))
            })
            .collect::<Res<Vec<_>>>()?;
        let at = self.take(20)?;
        Ok(json!({
            "Times": times, "Values": values, "DefaultValue": f32_at(b, at)?, "bHasDefaultValue": i32_at(b, at + 4)? != 0,
            "TickResolution": { "Numerator": i32_at(b, at + 8)?, "Denominator": i32_at(b, at + 12)? },
        }))
    }
}

/// The import table as the editor follows it: each object at the place data counts on, then what holds them.
struct Imports<'a> {
    list: Vec<Value>,
    at: HashMap<Target, i32>,
    packages: HashMap<String, i32>,
    pkg: &'a Pkg<'a>,
    schema: &'a Schema,
}

impl<'a> Imports<'a> {
    fn new(pkg: &'a Pkg<'a>, schema: &'a Schema) -> Self {
        let mut all = Imports { list: Vec::new(), at: HashMap::new(), packages: HashMap::new(), pkg, schema };
        for t in &pkg.imports {
            let at = all.push(&pkg.name_of(*t, schema).unwrap_or_default(), 0);
            all.at.entry(*t).or_insert(at);
        }
        for (i, t) in pkg.imports.iter().enumerate() {
            let outer = all.outer(*t);
            all.list[i]["OuterIndex"] = outer.into();
        }
        all
    }
    fn push(&mut self, name: &str, outer: i32) -> i32 {
        self.list.push(json!({ "ObjectName": name, "OuterIndex": outer, "ClassName": "" }));
        -i32::try_from(self.list.len()).unwrap_or(i32::MAX)
    }
    fn outer(&mut self, t: Target) -> i32 {
        match t {
            Target::Script(id) => {
                let scripts = &self.schema.scripts;
                scripts.outer(id).filter(|o| scripts.outer(*o).is_some()).map_or(0, |o| self.index(Target::Script(o)))
            }
            Target::Package(p, _) => {
                let name = &self.pkg.imported[p];
                if let Some(at) = self.packages.get(name) {
                    return *at;
                }
                let at = self.push(name, 0);
                self.packages.insert(name.clone(), at);
                at
            }
            _ => 0,
        }
    }
    /// An object as data refers to it: exports from 1 up, imports from -1 down.
    fn index(&mut self, t: Target) -> i32 {
        match t {
            Target::None => return 0,
            Target::Export(i) => return i32::try_from(i + 1).unwrap_or(0),
            _ => {}
        }
        if let Some(at) = self.at.get(&t) {
            return *at;
        }
        let outer = self.outer(t);
        let (pkg, schema) = (self.pkg, self.schema);
        let at = self.push(&pkg.name_of(t, schema).unwrap_or_default(), outer);
        self.at.insert(t, at);
        at
    }
}

/// A package in the editor's shape, and every color in it. An object that does not read to its end refuses it whole.
fn asset(bytes: &[u8], pkg: &Pkg, l: &Layouts) -> Res<(Value, Vec<Site>)> {
    if pkg.tagged() {
        return Err("saved with its property names".into());
    }
    let mut declared = Declared::default();
    declared.add(pkg, &l.schema);
    let mut imports = Imports::new(pkg, &l.schema);
    let mut room = Room::of_package();
    let (mut exports, mut sites, mut known) = (Vec::with_capacity(pkg.exports.len()), Vec::new(), Fields::new());
    for (i, e) in pkg.exports.iter().enumerate() {
        let mut data = Vec::new();
        match kind_of(pkg, i, &l.schema) {
            Kind::Normal => {
                let (_, read, blocks) = trace(pkg, i, &l.schema, &declared);
                read.map_err(|why| format!("{}: {why:?}", e.name))?;
                let mut w = Write { b: e.data, o: 0, pkg, l, known: &mut known, blocks: &blocks, next: 0, path: Vec::new(), colors: Vec::new(), room: &mut room };
                data = w.fields().map_err(|why| format!("{}: {why}", e.name))?;
                let base = e.data.as_ptr() as usize - bytes.as_ptr() as usize;
                for (path, at) in w.colors {
                    let c = |o: usize| array(e.data, at + o).map(f32::from_le_bytes);
                    sites.push(Site { export: i, object: e.name.clone(), path, at: base + at, rgb: [c(0)?, c(4)?, c(8)?] });
                }
            }
            Kind::Unknown => return Err(format!("{} is of an unknown class", e.name)),
            // a compiled animation and what a class declares are never drawn
            _ => {}
        }
        exports.push(json!({ "ObjectName": e.name, "ClassIndex": imports.index(e.class), "OuterIndex": imports.index(e.outer), "Data": data }));
    }
    Ok((json!({ "Imports": imports.list, "Exports": exports }), sites))
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Part {
    Json,
    Png,
}

/// What the editor needs of a package: a material instance's JSON or a picture, both of the game's UI.
fn part(path: &str) -> Option<Part> {
    let p = path.to_ascii_lowercase();
    if p.contains("/ui/materials/") && p.rsplit('/').next().is_some_and(|n| n.starts_with("mi_")) {
        Some(Part::Json)
    } else {
        p.contains("/ui/textures/").then_some(Part::Png)
    }
}

struct Found {
    /// extract-relative, no extension
    path: String,
    part: Part,
    /// the mod's, not the game's
    own: bool,
    bytes: Vec<u8>,
    /// the mod's .ubulk
    bulk: Option<Vec<u8>>,
}

/// What one read takes of a mod's own files at most, unpacked.
const MOST: u64 = 1 << 30;

/// A mod's own packages by lookup_key: extract-relative path without extension, and place in its container. One is read when it is asked for, so an unused texture costs nothing.
#[derive(Default)]
pub(super) struct Own {
    of: Option<(Container, [u8; 32])>,
    packages: HashMap<String, (String, u32)>,
    taken: AtomicU64,
}

impl Own {
    pub(super) fn paths(&self) -> impl Iterator<Item = &String> {
        self.packages.values().map(|(path, _)| path)
    }

    /// One package with its .ubulk. None: the mod has none of that name.
    fn take(&self, name: &str, part: Part) -> Res<Option<Found>> {
        let (Some((c, key)), Some((path, entry))) = (&self.of, self.packages.get(&lookup_key(name))) else { return Ok(None) };
        let mut id = c.chunk_id(*entry).ok_or("the mod's chunk list could not be read")?;
        id[11] = BULK;
        let bulk = c.entry_of(&id);
        let size: u64 = [Some(*entry), bulk].into_iter().flatten().filter_map(|e| c.entry_len(e)).sum();
        if self.taken.fetch_add(size, Ordering::Relaxed) + size > MOST {
            return Err("the mod's files are too large to read here".into());
        }
        let read = |entry: u32| c.read_entry(entry, key).ok_or_else(|| format!("{path} could not be read"));
        Ok(Some(Found { path: path.clone(), part, own: true, bytes: read(*entry)?, bulk: bulk.map(read).transpose()? }))
    }
}

pub(super) fn own(utoc: &Path) -> Res<Own> {
    let key = crate::xtra_iostore_read::aes_key();
    let c = Container::open(utoc, &key)?;
    if c.is_encrypted() {
        return Err("a protected mod".into());
    }
    let files = c.files().ok_or("the mod's file list could not be read")?;
    let packages = files
        .into_iter()
        .filter(|f| super::norm(&f.raw).ends_with(".uasset"))
        .map(|f| {
            // its files are written by this path
            let raw = crate::xtra_extract::unmounted(&f.raw);
            let path = raw.find("Marvel/Content/").filter(|_| crate::xtra_extract::safe_entry(raw)).and_then(|at| raw.get(at..raw.len() - ".uasset".len())).ok_or_else(|| format!("{} is outside the game's content", f.raw))?;
            Ok((lookup_key(&f.raw), (path.to_string(), f.entry)))
        })
        .collect::<Res<_>>()?;
    Ok(Own { of: Some((c, key)), packages, taken: AtomicU64::new(0) })
}

/// The widget, the materials and pictures it names, and the pictures those materials name. The editor draws nothing else.
fn gather(index: &Index, key: &[u8; 32], widget: &str, own: &Own) -> Res<Vec<Found>> {
    let read = |name: &str, part: Part| -> Res<Found> {
        if let Some(found) = own.take(name, part)? {
            return Ok(found);
        }
        let bytes = index.package(name, key).ok_or_else(|| format!("{name} could not be read from the game"))?;
        let path = name.strip_prefix("/Game/").map_or_else(|| name.to_string(), |r| format!("Marvel/Content/{r}"));
        if !crate::xtra_extract::safe_entry(&path) {
            return Err(format!("{name} is no path in the game"));
        }
        Ok(Found { path, part, own: false, bytes, bulk: None })
    };
    let mut seen = HashSet::from([lookup_key(widget)]);
    let mut out = vec![read(widget, Part::Json)?];
    let mut from = 0;
    while from < out.len() {
        let mut todo = Vec::new();
        for f in out[from..].iter().filter(|f| f.part == Part::Json) {
            for name in package_imports(&f.bytes).ok_or_else(|| format!("{} has another header", f.path))? {
                let Some(part) = part(&name).filter(|_| name.starts_with("/Game/")) else { continue };
                // of a material's parent only the name is used
                if (from == 0 || part == Part::Png) && seen.insert(lookup_key(&name)) {
                    todo.push((name, part));
                }
            }
        }
        from = out.len();
        out.extend(todo.into_par_iter().map(|(name, part)| read(&name, part)).collect::<Res<Vec<_>>>()?);
    }
    Ok(out)
}

/// The game's containers, its native objects, and the mappings one read uses.
pub(super) struct Source {
    index: Arc<Index>,
    scripts: Arc<Scripts>,
    mapping: Mapping,
    key: [u8; 32],
}

impl Source {
    pub(super) fn new(paks: &Path, usmap: &str) -> Res<Source> {
        let key = crate::xtra_iostore_read::aes_key();
        Ok(Source { index: Index::stock(paks, &key)?, scripts: crate::xtra_native_route::natives(paks, &key)?, mapping: Mapping::load(Path::new(usmap))?, key })
    }

    /// A texture's first mip as a PNG, from its package or the .ubulk beside it.
    fn picture(&self, f: &Found) -> Option<Vec<u8>> {
        /// in a file of its own, and not the optional or the memory-mapped one
        const APART: u32 = 0x100;
        const ELSEWHERE: u32 = 0x800 | 0x1000;
        png_of(streamed_texture(&f.bytes, |n| {
            let (package, _) = Package::head(&f.bytes).ok()?;
            let row = package.bulk.get(8 + n.checked_mul(32)?..)?.first_chunk::<32>()?;
            let (at, size, flags) = (u64::from_le_bytes(*row.first_chunk()?), u64::from_le_bytes(row[16..24].try_into().ok()?), u32::from_le_bytes(row[24..28].try_into().ok()?));
            if flags & (APART | ELSEWHERE) != APART {
                return None;
            }
            // a mod's package with no .ubulk of its own gets the game's
            let bulk = f.bulk.clone().or_else(|| self.index.chunk(&chunk_id(package_id(&package.own_name()?), BULK), &self.key))?;
            let at = usize::try_from(at).ok()?;
            bulk.get(at..at.checked_add(usize::try_from(size).ok()?)?).map(<[u8]>::to_vec)
        })?)
    }

    fn assets(&self, all: &[&Found]) -> Res<Vec<(Value, Vec<Site>)>> {
        let packages = all.iter().map(|f| Pkg::read(&f.bytes).ok_or_else(|| format!("{} is not a package read here", f.path))).collect::<Res<Vec<_>>>()?;
        let l = Layouts::of(&self.mapping, &self.scripts, &packages)?;
        all.par_iter().zip(&packages).map(|(f, p)| asset(&f.bytes, p, &l).map_err(|why| format!("{}: {why}", f.path))).collect()
    }

    /// Writes a prompt's JSON and PNGs under `base`, reusing pictures from `made`, and gives the game's own package paths.
    pub(super) fn prompt(&self, base: &Path, widget: &str, own: &Own, colors_only: bool, made: &[PathBuf]) -> Res<Vec<String>> {
        let all = if colors_only {
            vec![own.take(widget, Part::Json)?.ok_or("the mod has no widget")?]
        } else {
            gather(&self.index, &self.key, widget, own)?
        };
        let (json, png): (Vec<&Found>, Vec<&Found>) = all.iter().partition(|f| f.part == Part::Json);
        let save = |kind: &str, f: &Found, bytes: &[u8]| -> Res<()> {
            let to = base.join(kind).join(format!("{}.{kind}", f.path));
            std::fs::create_dir_all(to.parent().ok_or("a file with no folder")?).and_then(|()| std::fs::write(&to, bytes)).map_err(|e| e.to_string())
        };
        let (a, b) = rayon::join(
            || self.assets(&json)?.into_par_iter().zip(&json).try_for_each(|((v, _), f)| save("json", f, &serde_json::to_vec(&v).map_err(|e| e.to_string())?)),
            || {
                png.par_iter().try_for_each(|f| {
                    let file = Path::new("png").join(format!("{}.png", f.path));
                    if !f.own && made.iter().map(|m| m.join(&file)).any(|m| m.is_file() && super::link_or_copy(&m, &base.join(&file)).is_some()) {
                        return Ok(());
                    }
                    save("png", f, &self.picture(f).ok_or_else(|| format!("{} is a picture not read here", f.path))?)
                })
            },
        );
        a.and(b)?;
        Ok(all.iter().filter(|f| !f.own).map(|f| super::game_path(&f.path)).collect())
    }

    /// The game's own widget with those colors over its own, and nothing else changed.
    fn painted(&self, widget: &str, paint: &[Paint]) -> Res<Vec<u8>> {
        let mut bytes = self.index.package(&super::game_path(widget), &self.key).ok_or("the KO prompt could not be read from the game")?;
        let sites = |bytes: &[u8]| -> Res<Vec<Site>> {
            let found = Found { path: widget.to_string(), part: Part::Json, own: false, bytes: bytes.to_vec(), bulk: None };
            self.assets(&[&found])?.pop().map(|(_, s)| s).ok_or_else(|| "no widget".to_string())
        };
        let mut sites_now = sites(&bytes)?;
        for (i, rgb) in placed(&sites_now, paint)? {
            let site = &mut sites_now[i];
            site.rgb = rgb;
            for (k, v) in rgb.iter().enumerate() {
                bytes[site.at + k * 4..][..4].copy_from_slice(&v.to_le_bytes());
            }
        }
        if sites(&bytes)? != sites_now {
            return Err("the colors do not read back".into());
        }
        Ok(bytes)
    }

    /// A mod of one recolored widget at `base`.pak, .utoc, and .ucas, written and read back whole. An error leaves none of them.
    pub(super) fn export(&self, widget: &str, paint: &[Paint], base: &Path) -> Res<PathBuf> {
        crate::xtra_container_write::pack_as_game(&self.index, &self.key, &[(format!("{widget}.uasset"), self.painted(widget, paint)?)], base)
    }
}

/// One color the editor changed: its place as model.ts's ColorSite has it, that object's name, and the linear color.
#[derive(Deserialize, Clone, Debug)]
pub struct Paint {
    export: usize,
    object: String,
    path: Vec<String>,
    rgb: [f32; 3],
}

/// Which site each paint is on. One that is on none, or on two, refuses them all.
fn placed(sites: &[Site], paint: &[Paint]) -> Res<BTreeMap<usize, [f32; 3]>> {
    let mut out = BTreeMap::new();
    for p in paint {
        let mut at = sites.iter().enumerate().filter(|(_, s)| s.export == p.export && s.object == p.object && s.path == p.path);
        let (Some((i, _)), None) = (at.next(), at.next()) else { return Err(format!("{} has no one color at {}", p.object, p.path.join("."))) };
        if p.rgb.iter().any(|v| !v.is_finite()) || out.insert(i, p.rgb).is_some_and(|had| had != p.rgb) {
            return Err(format!("{} is given two colors", p.object));
        }
    }
    if out.is_empty() {
        return Err("no color was changed".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The last texture and the .ubulk of the first lie past the end of the .ucas, so whatever reads them fails.
    #[test]
    fn a_mods_widget_is_read_without_its_other_files() {
        use crate::xtra_container_write::{write, Chunk, PACKAGE_DATA};
        let d = tempfile::tempdir().unwrap();
        let utoc = d.path().join("Gold_9999999_P.utoc");
        let (widget, texture) = ("Marvel/Content/Marvel/UI/Blueprints/Battle/Custom/1026/WBP_Battle_Kill_1026", "Marvel/Content/Marvel/UI/Textures/Battle/Kill/T_Big");
        let chunk = |path: &str, kind: u8, named: bool, data: Vec<u8>| Chunk { id: chunk_id(package_id(&super::super::game_path(path)), kind), path: named.then(|| format!("{path}.uasset")), data, store: None };
        write(&utoc, &[chunk(widget, PACKAGE_DATA, true, vec![1; 100]), chunk(texture, PACKAGE_DATA, true, vec![2; 100]), chunk(texture, BULK, false, vec![3; 300_000]), chunk(&format!("{texture}ger"), PACKAGE_DATA, true, vec![4; 300_000])], &|_| None).unwrap();
        std::fs::File::options().write(true).open(utoc.with_extension("ucas")).unwrap().set_len(4096).unwrap();
        let own = own(&utoc).unwrap();
        assert_eq!(own.paths().count(), 3);
        let found = own.take(widget, Part::Json).unwrap().unwrap();
        assert_eq!((found.path.as_str(), found.bytes.len(), found.bulk), (widget, 100, None));
        assert!(own.take(texture, Part::Png).is_err(), "its own .ubulk cannot be read: never the game's in its place");
        assert!(own.take("/Game/Marvel/UI/Textures/T_Other", Part::Png).unwrap().is_none());
        own.taken.store(MOST, Ordering::Relaxed);
        assert!(own.take(widget, Part::Json).is_err(), "no more than MOST of one mod");
    }

    #[test]
    fn a_color_is_painted_only_where_one_place_has_it() {
        let words = |path: &[&str]| path.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let site = |export: usize, path: &[&str]| Site { export, object: format!("Img_{export}"), path: words(path), at: export * 100, rgb: [0.0; 3] };
        let sites = [site(1, &["Brush", "TintColor"]), site(2, &["ColorAndOpacity"]), site(3, &["Twice"]), site(3, &["Twice"])];
        let paint = |export: usize, path: &[&str], r| Paint { export, object: format!("Img_{export}"), path: words(path), rgb: [r, 0.0, 0.0] };
        assert_eq!(placed(&sites, &[paint(2, &["ColorAndOpacity"], 1.0)]).unwrap(), BTreeMap::from([(1, [1.0, 0.0, 0.0])]));
        assert!(placed(&sites, &[]).is_err(), "nothing changed");
        assert!(placed(&sites, &[paint(3, &["Twice"], 1.0)]).is_err(), "two places");
        assert!(placed(&sites, &[paint(2, &["Brush"], 1.0)]).is_err(), "no such place");
        assert!(placed(&sites, &[Paint { object: "Other".into(), ..paint(2, &["ColorAndOpacity"], 1.0) }]).is_err(), "another object");
        assert!(placed(&sites, &[paint(2, &["ColorAndOpacity"], f32::NAN)]).is_err());
        assert!(placed(&sites, &[paint(2, &["ColorAndOpacity"], 1.0), paint(2, &["ColorAndOpacity"], 0.5)]).is_err(), "two colors for one place");
    }

    #[test]
    fn a_curve_is_read_with_its_keys_and_tangents() {
        let mut b = vec![4u8, 4];
        for n in [4i32, 2, 0, 20000, 28, 2] {
            b.extend(n.to_le_bytes());
        }
        for (v, mode) in [(1.0f32, 1u8), (0.0, 2)] {
            for f in [v, 0.5, -0.5, 0.0, 0.0] {
                b.extend(f.to_le_bytes());
            }
            b.extend([0, 0, 0, 0, mode, 0, 0, 0]);
        }
        b.extend(0.25f32.to_le_bytes());
        for n in [1i32, 60000, 1, 0] {
            b.extend(n.to_le_bytes());
        }
        let pkg = Pkg { name: String::new(), flags: 0, names: vec![], imports: vec![], exports: vec![], imported: vec![], held: 0 };
        let l = Layouts { structs: Structs::new(), enums: Enums::new(), schema: Schema::new(&Structs::new(), &Enums::new(), Arc::new(Scripts::of(&[]))) };
        let read = |b: &[u8]| {
            let mut w = Write { b, o: 0, pkg: &pkg, l: &l, known: &mut Fields::new(), blocks: &[], next: 0, path: vec![], colors: vec![], room: &mut Room::of_package() };
            w.channel().map(|c| (c, w.o))
        };
        let (c, end) = read(&b).unwrap();
        assert_eq!(end, b.len(), "read to its end");
        assert_eq!(c["Times"][1]["Value"], 20000);
        assert_eq!((&c["Values"][0]["InterpMode"], &c["Values"][1]["InterpMode"]), (&json!("RCIM_Constant"), &json!("RCIM_Cubic")));
        assert_eq!((&c["Values"][1]["Value"], &c["Values"][1]["Tangent"]["LeaveTangent"]), (&json!("+0"), &json!(-0.5)));
        assert_eq!((&c["bHasDefaultValue"], &c["DefaultValue"], &c["TickResolution"]["Numerator"]), (&json!(true), &json!(0.25), &json!(60000)));
        b[2] = 8;
        assert!(read(&b).is_err(), "keys of another width");
    }

    #[test]
    fn only_ui_materials_and_pictures_are_kept() {
        assert_eq!(part("/Game/Marvel/UI/Materials/Battle/MI_X"), Some(Part::Json));
        assert_eq!(part("/Game/Marvel/UI/Materials/Battle/M_X"), None);
        assert_eq!(part("/Game/Marvel/UI/Textures/Battle/fb"), Some(Part::Png));
        assert_eq!(part("/Game/Marvel/Font/F"), None);
    }
}
