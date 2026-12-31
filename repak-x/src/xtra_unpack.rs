//! repakxtra: writes a container's packages as loose cooked files (.uasset, .uexp, and their bulk data), the layout asset editors open.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use rayon::prelude::*;

use crate::xtra_asset_read::Scripts;
use crate::xtra_container_write::{chunk_id, package_id, PACKAGE_DATA};
use crate::xtra_iostore_read::{Borrowed, Container, Index};
use crate::xtra_zen::{export_hash, Package};

type Res<T> = Result<T, String>;

const MAGIC: u32 = 0x9E2A_83C1;
const FILTER_EDITOR_ONLY: u32 = 0x8000_0000;
const NULL: u64 = u64::MAX;
const CORE: &str = "/Script/CoreUObject";
const PUBLIC: u32 = 1;
/// public, standalone, and transactional: what the editor lists as an asset
const ASSET: u32 = 1 | 2 | 8;
/// a package's bulk data chunks and the files they are
const BULK: [(u8, &str); 3] = [(2, "ubulk"), (3, "uptnl"), (4, "m.ubulk")];

fn ensure(ok: bool, why: &str) -> Res<()> {
    if ok { Ok(()) } else { Err(why.into()) }
}

fn numbered(text: &str, number: u32) -> String {
    if number == 0 { text.to_string() } else { format!("{text}_{}", number - 1) }
}

/// An object another package has, by name: its class, and what it is inside.
#[derive(Hash, PartialEq, Eq)]
struct Object {
    class_package: String,
    class: String,
    name: String,
    number: u32,
    outer: Option<Rc<Object>>,
}

impl Object {
    fn package(name: &str, number: u32) -> Rc<Object> {
        Rc::new(Object { class_package: CORE.into(), class: "Package".into(), name: name.into(), number, outer: None })
    }
    fn lost(name: &str, outer: Option<Rc<Object>>) -> Rc<Object> {
        Rc::new(Object { class_package: CORE.into(), class: "Object".into(), name: name.into(), number: 0, outer })
    }
    fn root(&self) -> &str {
        self.outer.as_ref().map_or(&self.name, |o| o.root())
    }
}

/// Where a package's imports are looked up: the mod first, then the game.
struct Library<'a> {
    own: &'a Container,
    game: Arc<Index>,
    scripts: Arc<Scripts>,
    /// where each native object the mod names and the game does not have there is now
    moved: HashMap<u64, Option<u64>>,
    key: [u8; 32],
    heads: Mutex<HashMap<u64, Option<Arc<Package>>>>,
}

impl Library<'_> {
    fn head(&self, id: u64) -> Option<Arc<Package>> {
        let known = || self.heads.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(had) = known().get(&id) {
            return had.clone();
        }
        let chunk = chunk_id(id, PACKAGE_DATA);
        let bytes = match self.own.entry_of(&chunk) {
            Some(e) => Index::header_at(self.own, e, &self.key),
            None => self.game.header_of(&chunk, &self.key).flatten(),
        };
        let head = bytes.and_then(|(_, b)| Package::head(&b).ok()).map(|(p, _)| Arc::new(p));
        known().insert(id, head.clone());
        head
    }

    fn script(&self, id: u64, depth: u8) -> Res<Rc<Object>> {
        ensure(depth < 32, "a native object inside itself")?;
        let id = self.moved.get(&id).copied().flatten().unwrap_or(id);
        let Some((name, outer)) = self.scripts.name(id).zip(self.scripts.outer(id)) else {
            // the game dropped it, and only its id is left to tell
            return Ok(Object::lost(&format!("__ScriptImport_{id:016X}__"), None));
        };
        if outer == NULL {
            return Ok(Object::package(name, 0));
        }
        let outer = self.script(outer, depth + 1)?;
        let (class_package, class) = match self.scripts.class_of(id).filter(|_| outer.outer.is_none() && name.starts_with("Default__")) {
            _ if self.scripts.is_class(id) => (CORE.into(), "Class".into()),
            Some(class) => self.script_class(class, depth + 1)?,
            None => (CORE.into(), "Object".into()),
        };
        Ok(Rc::new(Object { class_package, class, name: name.into(), number: 0, outer: Some(outer) }))
    }

    fn script_class(&self, id: u64, depth: u8) -> Res<(String, String)> {
        let class = self.script(id, depth)?;
        Ok((class.root().into(), class.name.clone()))
    }

    /// The export of `of` a public hash is of.
    fn find(of: &Package, hash: u64) -> Option<usize> {
        of.exports.iter().position(|e| e.public_hash == hash).or_else(|| of.exports.iter().position(|e| of.name_of(e.name).is_some_and(|n| export_hash(&n) == hash)))
    }

    /// The package an import of `of` is in, and the export it is there. None: the game or the mod has no such object now.
    fn target(&self, of: &Package, import: u64) -> Res<(String, u32, Option<(Arc<Package>, usize)>)> {
        let (package, hash) = ((import << 2 >> 34) as usize, (import & 0xffff_ffff) as usize);
        let name = of.imported.names.get(package).zip(of.imported_numbers.get(package)).ok_or("an import of no package")?;
        let (name, number) = (name.0.text.clone(), *name.1);
        let hash = of.public_hashes.get(hash).ok_or("an import of no object")?;
        let found = self.head(package_id(&numbered(&name, number))).and_then(|p| Self::find(&p, *hash).or_else(|| (p.exports.len() == 1).then_some(0)).map(|at| (p, at)));
        Ok((name, number, found))
    }

    fn class(&self, of: &Package, class: u64) -> Res<(String, String)> {
        if class == NULL {
            return Ok((CORE.into(), "Object".into()));
        }
        match class >> 62 {
            0 => {
                let name = of.exports.get(usize::try_from(class).map_err(|_| "a class")?).and_then(|e| of.name_of(e.name));
                of.own_name().zip(name).ok_or_else(|| "a class with no name".into())
            }
            1 => self.script_class(class, 0),
            _ => {
                let (package, number, found) = self.target(of, class)?;
                let name = found.map_or_else(|| Some(unnamed(class)), |(p, at)| p.name_of(p.exports[at].name)).ok_or("a class with no name")?;
                Ok((numbered(&package, number), name))
            }
        }
    }

    /// An export of another package, inside its outers.
    fn export(&self, of: &Package, at: usize, package: &Rc<Object>, depth: u8) -> Res<Rc<Object>> {
        let e = of.exports.get(at).filter(|_| depth < 32).ok_or("an object inside itself")?;
        let (class_package, class) = self.class(of, e.class)?;
        let name = of.names.names.get((e.name & 0x3fff_ffff) as usize).filter(|_| of.name_of(e.name).is_some()).ok_or("an object with no name")?;
        let outer = match e.outer {
            NULL => package.clone(),
            o if o >> 62 == 0 => self.export(of, usize::try_from(o).map_err(|_| "an outer")?, package, depth + 1)?,
            _ => return Err("an object inside another package's".into()),
        };
        Ok(Rc::new(Object { class_package, class, name: name.text.clone(), number: (e.name >> 32) as u32, outer: Some(outer) }))
    }

    fn import(&self, of: &Package, import: u64) -> Res<Rc<Object>> {
        if import >> 62 == 1 {
            return self.script(import, 0);
        }
        let (name, number, found) = self.target(of, import)?;
        let package = Object::package(&name, number);
        found.map_or_else(|| Ok(Object::lost(&unnamed(import), Some(package.clone()))), |(p, at)| self.export(&p, at, &package, 0))
    }
}

/// What stands for an object only its place in the package's own list of hashes tells.
fn unnamed(import: u64) -> String {
    format!("Export_{}", import & 0xffff_ffff)
}

#[derive(Clone, Copy)]
struct Import {
    class_package: i32,
    class: i32,
    outer: i32,
    name: i32,
    number: u32,
}

/// The names and imports a loose package lists, each once. An index is an export's from 1 up and an import's from -1 down.
#[derive(Default)]
struct Tables {
    names: Vec<String>,
    named: HashMap<String, i32>,
    imports: Vec<Import>,
    known: HashMap<Rc<Object>, i32>,
    at: HashMap<u64, i32>,
}

#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)] // tables of one package
impl Tables {
    fn of(names: impl Iterator<Item = String>) -> Tables {
        let mut t = Tables::default();
        for n in names {
            t.named.entry(n.clone()).or_insert(t.names.len() as i32);
            t.names.push(n);
        }
        t
    }

    fn name(&mut self, name: &str) -> i32 {
        if let Some(&at) = self.named.get(name) {
            return at;
        }
        let at = self.names.len() as i32;
        self.named.insert(name.into(), at);
        self.names.push(name.into());
        at
    }

    fn push(&mut self, class_package: &str, class: &str, outer: i32, name: &str, number: u32) -> i32 {
        let (class_package, class, name) = (self.name(class_package), self.name(class), self.name(name));
        self.imports.push(Import { class_package, class, outer, name, number });
        -(self.imports.len() as i32)
    }

    fn add(&mut self, o: &Rc<Object>) -> i32 {
        if let Some(&at) = self.known.get(o) {
            return at;
        }
        let outer = o.outer.as_ref().map_or(0, |o| self.add(o));
        let at = self.push(&o.class_package, &o.class, outer, &o.name, o.number);
        self.known.insert(o.clone(), at);
        at
    }

    fn index(&mut self, from: &Library, of: &Package, w: u64) -> Res<i32> {
        if w == NULL {
            return Ok(0);
        }
        if w >> 62 == 0 {
            return usize::try_from(w).ok().filter(|&i| i < of.exports.len()).map(|i| i as i32 + 1).ok_or_else(|| "an object past the exports".into());
        }
        if let Some(&at) = self.at.get(&w) {
            return Ok(at);
        }
        let at = self.add(&from.import(of, w)?);
        self.at.insert(w, at);
        Ok(at)
    }

    /// Puts the imports the exports' data counts on in their places and the rest in the gaps and after. Gives each one's new index by its old.
    fn settle(&mut self, places: &[Option<i32>]) -> Res<Vec<i32>> {
        // one the data knows at two places is written at both
        let held: HashSet<i32> = places.iter().flatten().copied().collect();
        let mut rest = (1..=self.imports.len() as i32).map(|i| -i).filter(|i| !held.contains(i)).collect::<Vec<_>>().into_iter();
        let twice = places.iter().flatten().count() - held.len();
        let count = (self.imports.len() + twice).max(places.len());
        let mut now = vec![0; self.imports.len()];
        let mut order = Vec::with_capacity(count);
        for i in 0..count {
            let old = places.get(i).copied().flatten().or_else(|| rest.next());
            if let Some(old) = old {
                now[old.unsigned_abs() as usize - 1] = -(i as i32 + 1);
            }
            order.push(old);
        }
        let old = self.imports.clone();
        let filler = if order.contains(&None) {
            self.push(CORE, "Package", 0, "/Engine/UnknownPackage", 0);
            self.imports.pop()
        } else {
            None
        };
        self.imports = order.iter().filter_map(|o| o.map_or(filler, |o| old.get(o.unsigned_abs() as usize - 1).copied())).collect();
        self.imports.iter_mut().for_each(|i| i.outer = moved(&now, i.outer));
        Ok(now)
    }
}

fn moved(now: &[i32], i: i32) -> i32 {
    if i < 0 { now[i.unsigned_abs() as usize - 1] } else { i }
}

struct Entry {
    /// class, super, template, and outer
    of: [i32; 4],
    first: i32,
    counts: [i32; 4],
}

#[derive(Default)]
struct Bytes(Vec<u8>);

#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)] // a header is far under 2 GB
impl Bytes {
    fn i(&mut self, v: i32) {
        self.0.extend(v.to_le_bytes());
    }
    fn u(&mut self, v: u32) {
        self.0.extend(v.to_le_bytes());
    }
    fn l(&mut self, v: i64) {
        self.0.extend(v.to_le_bytes());
    }
    fn zeros(&mut self, n: usize) {
        self.0.resize(self.0.len() + n, 0);
    }
    fn at(&self) -> i32 {
        self.0.len() as i32
    }
    /// A number told once it is known.
    fn later(&mut self) -> usize {
        self.i(0);
        self.0.len() - 4
    }
    fn tell(&mut self, place: usize, v: i32) {
        self.0[place..place + 4].copy_from_slice(&v.to_le_bytes());
    }
    fn string(&mut self, s: &str) {
        if s.is_ascii() {
            self.i(s.len() as i32 + 1);
            self.0.extend(s.as_bytes());
            self.0.push(0);
        } else {
            let wide: Vec<u16> = s.encode_utf16().chain([0]).collect();
            self.i(-(wide.len() as i32));
            wide.iter().for_each(|c| self.0.extend(c.to_le_bytes()));
        }
    }
}

/// The .uasset of a package whose exports' data has these sizes.
#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)] // tables of one package
fn header(from: &Library, zen: &Package, sizes: &[u64]) -> Res<Vec<u8>> {
    let name = zen.own_name().filter(|n| n.starts_with('/') && !n.contains("/../")).ok_or("a package with no plain name")?;
    ensure(zen.flags & FILTER_EDITOR_ONLY != 0, "a package with editor data")?;
    let mut t = Tables::of(zen.names.names.iter().map(|n| n.text.clone()));
    let mut places = Vec::with_capacity(zen.imports.len());
    for &w in &zen.imports {
        ensure(w == NULL || w >> 62 != 0, "an import that is an export")?;
        places.push(if w == NULL { None } else { Some(t.index(from, zen, w)?) });
    }
    let mut entries = Vec::with_capacity(zen.exports.len());
    for e in &zen.exports {
        ensure(zen.name_of(e.name).is_some() && e.filter[0] < 3, "an export of no known shape")?;
        let mut of = [0; 4];
        for (to, w) in of.iter_mut().zip([e.class, e.super_index, e.template, e.outer]) {
            *to = t.index(from, zen, w)?;
        }
        entries.push(Entry { of, first: -1, counts: [0; 4] });
    }
    // a package it only waits for has no object that names it
    let named: HashSet<u64> = t.imports.iter().filter(|i| i.outer == 0).map(|i| package_id(&numbered(&t.names[i.name as usize], i.number))).collect();
    for (n, &number) in zen.imported.names.iter().zip(&zen.imported_numbers) {
        if !named.contains(&package_id(&numbered(&n.text, number))) {
            t.push(CORE, "PrestreamPackage", 0, &n.text, number);
        }
    }
    let mut waits = Vec::new();
    ensure(zen.dep_headers.len() == zen.exports.len(), "exports without their dependencies")?;
    // each entry is one export's: a file whose exports share them could ask for more memory than there is
    let named: u64 = zen.dep_headers.iter().flat_map(|d| &d[1..]).map(|&n| u64::from(n)).sum();
    ensure(named <= zen.dep_entries.len() as u64, "more dependencies than their list holds")?;
    for (e, d) in entries.iter_mut().zip(&zen.dep_headers) {
        let mut next = d[0] as usize;
        let mut lists: [Vec<i32>; 4] = Default::default();
        for (list, &n) in lists.iter_mut().zip(&d[1..]) {
            if n == 0 {
                continue; // the place of an empty list is not looked at
            }
            for &i in zen.dep_entries.get(next..next.saturating_add(n as usize)).ok_or("dependencies past their list")? {
                list.push(if i < 0 { places.get(i.unsigned_abs() as usize - 1).copied().flatten().ok_or("a dependency on nothing")? } else { i });
            }
            next += n as usize;
        }
        let [cc, sc, cs, ss] = &mut lists;
        let [class, above, template, outer] = e.of;
        if outer != 0 && !cc.contains(&outer) {
            cc.push(outer);
        }
        if above != 0 && !cc.contains(&above) {
            ss.push(above);
        }
        for i in [class, template] {
            if i != 0 && !sc.contains(&i) {
                sc.push(i);
            }
        }
        let all = [&*ss, &*cs, &*sc, &*cc];
        if all.iter().any(|l| !l.is_empty()) {
            e.first = waits.len() as i32;
            e.counts = all.map(|l| l.len() as i32);
            all.iter().for_each(|l| waits.extend_from_slice(l));
        }
    }
    let now = t.settle(&places)?;
    waits.iter_mut().for_each(|i| *i = moved(&now, *i));

    let mut b = Bytes::default();
    b.u(MAGIC);
    b.i(-8);
    b.i(0);
    // the engine's versions, the licensee's, and the plugins', none when the cook left them out
    if zen.versions.is_empty() { b.zeros(16) } else { b.0.extend(&zen.versions[4..]) }
    let size = b.later();
    b.string(&name);
    b.u(zen.flags);
    b.i(t.names.len() as i32);
    let names = b.later();
    b.i(0);
    let soft = b.later();
    b.zeros(8);
    b.i(entries.len() as i32);
    let exports = b.later();
    b.i(t.imports.len() as i32);
    let imports = b.later();
    let depends = b.later();
    b.zeros(4 * 4 + 16);
    b.i(1);
    b.i(entries.len() as i32);
    b.i(t.names.len() as i32);
    b.zeros(2 * (10 + 4) + 4 * 4);
    let registry = b.later();
    let bulk_start = b.0.len();
    b.l(0);
    b.zeros(8);
    b.i(waits.len() as i32);
    let preload = b.later();
    b.i(zen.names.names.len() as i32);
    b.l(-1);
    let resources = b.later();
    b.tell(names, b.at());
    for n in &t.names {
        b.string(n);
        b.i(0);
    }
    b.tell(soft, b.at());
    b.tell(imports, b.at());
    for i in &t.imports {
        [i.class_package, 0, i.class, 0, i.outer, i.name, i.number as i32, 0].iter().for_each(|&v| b.i(v));
    }
    b.tell(exports, b.at());
    let mut at = i64::from(b.at()) + 100 * entries.len() as i64 + 4 + 4 * waits.len() as i64;
    let resource_count = (zen.bulk.len() - 8) / 32;
    ensure(zen.bulk.len() == 8 + 32 * resource_count, "a bulk data list of another shape")?;
    if resource_count > 0 {
        at += 8 + 44 * resource_count as i64;
    }
    let whole = at;
    for ((e, z), &size) in entries.iter().zip(&zen.exports).zip(sizes) {
        e.of.iter().for_each(|&i| b.i(moved(&now, i)));
        b.i((z.name & 0x3fff_ffff) as i32);
        b.u((z.name >> 32) as u32);
        b.u(z.flags);
        b.l(size as i64);
        b.l(at);
        at += size as i64;
        b.i(0);
        b.i(i32::from(z.filter[0] == 1));
        b.i(i32::from(z.filter[0] == 2));
        b.zeros(12);
        b.i(i32::from(z.outer == NULL && z.flags & ASSET == ASSET));
        b.i(i32::from(z.flags & PUBLIC == 0 && z.public_hash != 0));
        b.i(e.first);
        e.counts.iter().for_each(|&n| b.i(n));
    }
    b.tell(depends, b.at());
    b.zeros(4 * entries.len());
    b.tell(registry, b.at());
    b.i(0);
    b.tell(preload, b.at());
    waits.iter().for_each(|&i| b.i(i));
    if resource_count > 0 {
        b.tell(resources, b.at());
        b.i(0);
        b.i(resource_count as i32);
        for r in zen.bulk[8..].chunks_exact(32) {
            b.i(0);
            b.0.extend(&r[..24]);
            b.0.extend(&r[16..24]);
            b.i(0);
            b.0.extend(&r[24..28]);
        }
    } else {
        b.tell(resources, -1);
    }
    ensure(i64::from(b.at()) == whole, "a header of another size")?;
    b.tell(size, whole as i32);
    b.0[bulk_start..bulk_start + 8].copy_from_slice(&at.to_le_bytes());
    Ok(b.0)
}

/// A package ready to be written: its file, its header, and where its exports' data is.
struct Ready {
    path: PathBuf,
    entry: u32,
    header: Vec<u8>,
    data: (u64, u64),
    bulk: Vec<(&'static str, u32)>,
}

type Bulk = HashMap<[u8; 8], Vec<(&'static str, u32)>>;

/// A container's packages, and each one's bulk data files. An empty one is no file.
fn listed(own: &Container) -> Res<(Vec<(u32, [u8; 8])>, Bulk)> {
    /// the most one read gives
    const LARGEST: u64 = 512 << 20;
    let count = own.unique_entries().and_then(|n| u32::try_from(n).ok()).ok_or("its chunk list could not be read")?;
    let mut bulk = Bulk::new();
    let mut packages = Vec::new();
    for e in 0..count {
        let id = own.chunk_id(e).ok_or("its chunk list could not be read")?;
        let whose: [u8; 8] = id[..8].try_into().unwrap_or_default();
        if id[11] == PACKAGE_DATA {
            packages.push((e, whose));
        } else if let Some((_, ext)) = BULK.iter().find(|(kind, _)| *kind == id[11]) {
            ensure(id[8..11] == [0; 3], "bulk data in parts")?;
            let size = own.entry_len(e).filter(|n| *n <= LARGEST).ok_or("bulk data of no known size")?;
            let files = bulk.entry(whose).or_default();
            if size > 0 {
                files.push((*ext, e));
            }
        }
    }
    let known: HashSet<[u8; 8]> = packages.iter().map(|p| p.1).collect();
    ensure(bulk.keys().all(|id| known.contains(id)), "bulk data of a package it does not have")?;
    Ok((packages, bulk))
}

/// Every package of a container, its header made and nothing written yet.
fn plan(own: &Container, mut from: Library) -> Res<Vec<Ready>> {
    let paths: HashMap<u32, String> = own.files().ok_or("its file list could not be read")?.into_iter().map(|f| (f.entry, f.raw)).collect();
    let (packages, bulk) = listed(own)?;
    let heads = packages.par_iter().map(|(entry, id)| {
        let path = paths.get(entry).ok_or_else(|| format!("package {:016x} has no path", u64::from_le_bytes(*id)))?;
        let lower = path.to_ascii_lowercase();
        (|| {
            ensure(crate::xtra_extract::safe_entry(path) && Path::new(&lower).extension().is_some_and(|e| e == "uasset" || e == "umap"), "not a package's path")?;
            let (_, head) = Index::header_at(own, *entry, &from.key).ok_or("could not be read")?;
            let (zen, sizes) = Package::head(&head)?;
            Ok((path, *entry, *id, head.len() as u64, zen, sizes))
        })().map_err(|e: String| format!("{path}: {e}"))
    }).collect::<Res<Vec<_>>>()?;
    let lost = |zen: &Package| -> Vec<u64> { zen.imports.iter().chain(zen.exports.iter().flat_map(|e| [&e.class, &e.super_index, &e.template])).copied().filter(|&w| w >> 62 == 1 && from.scripts.name(w).is_none()).collect() };
    // one search answers them all
    let moved = from.scripts.moved(&heads.iter().flat_map(|h| lost(&h.4)).collect::<Vec<_>>());
    for (path, .., zen, _) in &heads {
        // named twice, an extract could count the imports otherwise
        let sure = |w: &u64| moved[w].is_none_or(|now| !zen.imports.contains(&now) && from.scripts.moved_by_name(*w, now));
        ensure(lost(zen).iter().all(sure), "a class that is not surely the one in another module").map_err(|e| format!("{path}: {e}"))?;
    }
    from.moved = moved;
    let from = &from;
    let ready = heads.par_iter().map(|(path, entry, id, start, zen, sizes)| {
        (|| {
            let data = sizes.iter().sum::<u64>();
            // the package tag, and nothing else, can follow the data
            ensure(data > 0 && own.entry_len(*entry).and_then(|n| n.checked_sub(start + data)).is_some_and(|n| n == 0 || n == 4), "data of another size")?;
            Ok(Ready { path: place(path, &zen.own_name().ok_or("no name")?)?, entry: *entry, header: header(from, zen, sizes)?, data: (*start, data), bulk: bulk.get(id).cloned().unwrap_or_default() })
        })().map_err(|e: String| format!("{path}: {e}"))
    }).collect::<Res<Vec<Ready>>>()?;
    alone(ready.iter().map(|r| r.path.as_path()))?;
    Ok(ready)
}

/// No two packages go to one file, which would leave only the last.
fn alone<'a>(mut paths: impl Iterator<Item = &'a Path>) -> Res<()> {
    let mut seen = HashSet::new();
    // a .uasset and a .umap of one name share their other files
    paths.find(|p| !seen.insert(p.with_extension("").to_string_lossy().replace('\\', "/").to_lowercase())).map_or(Ok(()), |p| Err(format!("{}: two packages go there", p.display())))
}

/// Where a package goes: where its container lists it, or where the game has one of its name when the list leaves the Content folder out.
pub(crate) fn place(listed: &str, name: &str) -> Res<PathBuf> {
    if listed.to_ascii_lowercase().contains("/content/") {
        return Ok(PathBuf::from(listed));
    }
    let (mount, tail) = name.strip_prefix('/').and_then(|n| n.split_once('/')).ok_or("a package name with no folder")?;
    let root = match mount.to_ascii_lowercase().as_str() {
        "game" => "Marvel/Content",
        "engine" => "Engine/Content",
        "marvelgas" => "Marvel/Plugins/MarvelGAS/Content",
        _ => return Err(format!("{name} is in a plugin whose folder its name does not tell")),
    };
    let ext = Path::new(listed).extension().and_then(|e| e.to_str()).unwrap_or("uasset");
    let path = format!("{root}/{tail}.{ext}");
    ensure(crate::xtra_extract::safe_entry(&path), "a package name that is no path")?;
    Ok(PathBuf::from(path))
}

const CHANGED: &str = "the mod changed while it was read";

/// Everything a container's packages need to be written, or why UAssetTool should: that names the file.
pub(crate) struct Plan {
    own: Container,
    ready: Vec<Ready>,
}

impl Plan {
    pub(crate) fn of(utoc: &Path, paks: &Path) -> Res<Plan> {
        let key = crate::xtra_iostore_read::aes_key();
        let mut own = Container::open(utoc, &key)?;
        ensure(!own.is_encrypted(), "a protected mod")?;
        own.hold_tables().ok_or(CHANGED)?;
        let scripts = crate::xtra_native_route::natives(paks, &key)?;
        let ready = {
            let _open = Borrowed::new(std::slice::from_ref(&own));
            plan(&own, Library { own: &own, game: Index::game(paks, &key)?, scripts, moved: HashMap::new(), key, heads: Mutex::default() })?
        };
        Ok(Plan { own, ready })
    }

    pub(crate) fn paths(&self) -> impl Iterator<Item = String> + '_ {
        self.ready.iter().map(|r| r.path.to_string_lossy().into_owned())
    }

    /// How many packages were written into `out`.
    pub(crate) fn write(&self, out: &Path) -> Res<usize> {
        let key = crate::xtra_iostore_read::aes_key();
        let _open = Borrowed::new(std::slice::from_ref(&self.own));
        self.ready.par_iter().try_for_each(|r| {
            let save = |ext: Option<&str>, b: &[u8]| {
                let to = out.join(&r.path);
                let to = ext.map_or_else(|| to.clone(), |e| to.with_extension(e));
                std::fs::write(&to, b).map_err(|e| format!("{} could not be written: {e}", to.display()))
            };
            let lost = || format!("{} could not be read", r.path.display());
            let dir = out.join(&r.path);
            let dir = dir.parent().ok_or_else(lost)?;
            std::fs::create_dir_all(dir).map_err(|e| format!("{} could not be made: {e}", dir.display()))?;
            let mut data = self.own.read_entry_range(r.entry, r.data.0, r.data.1, &key).ok_or_else(lost)?;
            data.extend(MAGIC.to_le_bytes());
            save(None, &r.header)?;
            save(Some("uexp"), &data)?;
            r.bulk.iter().try_for_each(|(ext, entry)| {
                save(Some(ext), &self.own.read_entry(*entry, &key).ok_or_else(lost)?)
            })
        })?;
        ensure(self.own.unchanged(), CHANGED)?;
        Ok(self.ready.len())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The .uasset of a package with an export for each header, whose dependencies are the part of `entries` it names.
    pub(crate) fn loose(dep_headers: Vec<[u32; 5]>, entries: Vec<i32>) -> Res<Vec<u8>> {
        use crate::xtra_container_write::{write, Chunk};
        let dir = tempfile::tempdir().unwrap();
        let utoc = dir.path().join("m.utoc");
        write(&utoc, &[Chunk { id: chunk_id(1, PACKAGE_DATA), path: None, data: b"p".to_vec(), store: None }], &|_| None).unwrap();
        let own = Container::open(&utoc, &[0; 32]).unwrap();
        let from = Library { own: &own, game: Arc::new(Index::open(Vec::<PathBuf>::new(), &[0; 32]).unwrap()), scripts: Arc::new(Scripts::of(&[])), moved: HashMap::new(), key: [0; 32], heads: Mutex::default() };
        let mut zen = crate::xtra_zen::tests::sample();
        zen.flags |= FILTER_EDITOR_ONLY;
        zen.imports.clear();
        let mut export = zen.exports.remove(0);
        (export.class, export.super_index, export.template, export.outer) = (NULL, NULL, NULL, NULL);
        zen.exports = vec![export; dep_headers.len()];
        let sizes = vec![10; dep_headers.len()];
        (zen.dep_headers, zen.dep_entries) = (dep_headers, entries);
        header(&from, &zen, &sizes)
    }

    #[test]
    fn exports_that_share_one_dependency_list_are_refused() {
        let one_each = (0..3).map(|i| [i, 1, 0, 0, 0]).collect();
        assert!(loose(one_each, vec![2, 3, 1]).is_ok());
        assert!(loose(vec![[0, 3, 0, 0, 0], [u32::MAX, 0, 0, 0, 0]], vec![2, 1, 2]).is_ok(), "an export without dependencies names no place in the list");
        assert_eq!(loose(vec![[0, 3, 0, 0, 0]; 3], vec![2, 3, 1]), Err("more dependencies than their list holds".into()));
        assert!(loose(vec![[0, u32::MAX, u32::MAX, u32::MAX, u32::MAX]; 3], vec![2, 3, 1]).is_err());
    }

    #[test]
    fn an_effect_class_import_with_an_instance_number_cannot_prove_reads() {
        use crate::xtra_asset_answers::tests::id;
        use crate::xtra_container_write::{write, Chunk};
        use crate::xtra_legacy::effect_classes;

        let dir = tempfile::tempdir().unwrap();
        let utoc = dir.path().join("m.utoc");
        let (module, class) = (id("/Script/Niagara"), id("/Script/Niagara/NiagaraEmitter"));
        let scripts = Scripts::of(&[(module, "/Script/Niagara", NULL), (class, "NiagaraEmitter", module)]);
        write(&utoc, &[Chunk { id: chunk_id(1, PACKAGE_DATA), path: None, data: b"p".to_vec(), store: None }], &|_| None).unwrap();
        let own = Container::open(&utoc, &[0; 32]).unwrap();
        let from = Library { own: &own, game: Arc::new(Index::open(Vec::<PathBuf>::new(), &[0; 32]).unwrap()), scripts: Arc::new(scripts), moved: HashMap::new(), key: [0; 32], heads: Mutex::default() };
        let mut zen = crate::xtra_zen::tests::sample();
        zen.names = crate::xtra_zen::tests::names(&["/Game/M/MI_A", "MI_A", "Class"]);
        zen.imports = vec![class];
        zen.dep_headers = vec![[0; 5]; zen.exports.len()];
        for e in &mut zen.exports {
            (e.class, e.super_index, e.template, e.outer) = (class, NULL, NULL, NULL);
        }
        let mut header = header(&from, &zen, &[10, 10]).unwrap();
        let read = |at| i32::from_le_bytes(header[at..at + 4].try_into().unwrap());
        let flags = 36 + read(32) as usize;
        let (exports, imports) = (read(flags + 32) as usize, read(flags + 40) as usize);
        let class_import = imports + (read(exports).unsigned_abs() as usize - 1) * 32;
        // Without a default object, the script fixture writes Object instead of Class.
        header[class_import + 8..class_import + 12].copy_from_slice(&2u32.to_le_bytes());
        assert_eq!(effect_classes(&header, &mut HashSet::new()), Some(vec!["NiagaraEmitter".into()]));
        let class_number = class_import + 24;
        header[class_number..class_number + 4].copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(effect_classes(&header, &mut HashSet::new()), None);
    }

    #[test]
    fn a_class_the_game_has_in_another_module_is_named_there() {
        use crate::xtra_asset_answers::tests::{id, native};
        use crate::xtra_container_write::{write, Chunk};
        let (old, now) = (id("/Script/UMG/Notify"), native("Notify"));
        let dir = tempfile::tempdir().unwrap();
        let header_of = |package_import: u64| {
            let utoc = dir.path().join(format!("{package_import}.utoc"));
            let mut zen = crate::xtra_zen::tests::sample();
            zen.flags |= FILTER_EDITOR_ONLY;
            zen.imports = vec![old, package_import];
            zen.dep_headers = vec![[0; 5]; 2];
            zen.exports.iter_mut().for_each(|e| e.class = old);
            write(&utoc, &[Chunk { id: chunk_id(package_id("/Game/M/MI_A"), PACKAGE_DATA), path: Some("Marvel/Content/M/MI_A.uasset".into()), data: zen.write().unwrap(), store: None }], &|_| None).unwrap();
            let own = Container::open(&utoc, &[0; 32]).unwrap();
            let scripts = Scripts::of(&[(id("/Script/Engine"), "/Script/Engine", NULL), (id("/Script/UMG"), "/Script/UMG", NULL), (now, "Notify", id("/Script/Engine"))]);
            plan(&own, Library { own: &own, game: Arc::new(Index::open(Vec::<PathBuf>::new(), &[0; 32]).unwrap()), scripts: Arc::new(scripts), moved: HashMap::new(), key: [0; 32], heads: Mutex::default() }).map(|r| String::from_utf8_lossy(&r[0].header).into_owned())
        };
        let header = header_of((2 << 62) | 1).unwrap();
        assert!(header.contains("Notify\0") && header.contains("/Script/Engine\0"));
        assert!(!header.contains(&format!("{old:016X}")) && header.contains("__ScriptImport_4000000000000006__"), "one the game has nowhere keeps its id");
        assert!(header_of(now).unwrap_err().ends_with("a class that is not surely the one in another module"));
    }

    #[test]
    fn a_mod_replaced_while_it_is_unpacked_is_an_error() {
        use crate::xtra_container_write::{write, Chunk};
        let dir = tempfile::tempdir().unwrap();
        let utoc = dir.path().join("m.utoc");
        let mut zen = crate::xtra_zen::tests::sample();
        zen.flags |= FILTER_EDITOR_ONLY;
        zen.dep_headers = vec![[0; 5]; 2];
        write(&utoc, &[Chunk { id: chunk_id(package_id("/Game/M/MI_A"), PACKAGE_DATA), path: Some("Marvel/Content/M/MI_A.uasset".into()), data: zen.write().unwrap(), store: None }], &|_| None).unwrap();
        let mut own = Container::open(&utoc, &[0; 32]).unwrap();
        own.hold_tables().unwrap();
        let ready = plan(&own, Library { own: &own, game: Arc::new(Index::open(Vec::<PathBuf>::new(), &[0; 32]).unwrap()), scripts: Arc::new(Scripts::of(&[])), moved: HashMap::new(), key: [0; 32], heads: Mutex::default() }).unwrap();
        let plan = Plan { own, ready };
        assert_eq!(plan.write(&dir.path().join("a")), Ok(1));
        std::fs::write(&utoc, [std::fs::read(&utoc).unwrap(), vec![0]].concat()).unwrap();
        assert_eq!(plan.write(&dir.path().join("b")), Err(CHANGED.into()));
    }

    fn tables(n: usize) -> Tables {
        let mut t = Tables::default();
        for i in 0..n {
            t.push(CORE, "Object", if i == 0 { 0 } else { -1 }, &format!("o{i}"), 0);
        }
        t
    }

    fn told(t: &Tables) -> Vec<(String, i32)> {
        t.imports.iter().map(|i| (t.names[i.name as usize].clone(), i.outer)).collect()
    }

    #[test]
    fn an_import_keeps_the_place_the_data_counts_on() {
        // the package (o0) was added first, for o1 and o2 that the data knows as its second and third import
        let mut t = tables(4);
        assert_eq!(t.settle(&[None, Some(-3), Some(-2)]), Ok(vec![-1, -3, -2, -4]));
        assert_eq!(told(&t), [("o0".into(), 0), ("o2".into(), -1), ("o1".into(), -1), ("o3".into(), -1)]);
        // and is still found when it moves
        let mut t = tables(2);
        assert_eq!(t.settle(&[Some(-2)]), Ok(vec![-2, -1]));
        assert_eq!(told(&t), [("o1".into(), -2), ("o0".into(), 0)]);
        // a place nothing is left for
        let mut t = tables(1);
        assert_eq!(t.settle(&[None, Some(-1), None]), Ok(vec![-2]));
        assert_eq!(told(&t).iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["/Engine/UnknownPackage", "o0", "/Engine/UnknownPackage"]);
        // one object at two places
        let mut t = tables(2);
        assert_eq!(t.settle(&[Some(-2), Some(-2)]), Ok(vec![-3, -2]));
        assert_eq!(told(&t), [("o1".into(), -3), ("o1".into(), -3), ("o0".into(), 0)]);
    }

    #[test]
    fn an_object_is_listed_once_after_what_it_is_in() {
        let mut t = Tables::of(["o".to_string(), "o".to_string()].into_iter());
        let package = Object::package("/Game/P", 0);
        let of = |number| Rc::new(Object { class_package: CORE.into(), class: "Object".into(), name: "o".into(), number, outer: Some(package.clone()) });
        assert_eq!((t.add(&of(0)), t.add(&of(1)), t.add(&of(0))), (-2, -3, -2));
        assert_eq!(t.names, ["o", "o", CORE, "Package", "/Game/P", "Object"]);
        assert_eq!(told(&t), [("/Game/P".into(), 0), ("o".into(), -1), ("o".into(), -1)]);
    }

    #[test]
    fn empty_bulk_data_is_no_file_and_a_lone_one_is_refused() {
        use crate::xtra_container_write::{write, Chunk};
        let dir = tempfile::tempdir().unwrap();
        let list = |name: &str, chunks: &[(u64, u8, &[u8])]| {
            let utoc = dir.path().join(name);
            let chunks: Vec<Chunk> = chunks.iter().map(|(id, kind, data)| Chunk { id: chunk_id(*id, *kind), path: None, data: data.to_vec(), store: None }).collect();
            write(&utoc, &chunks, &|_| None).unwrap();
            listed(&Container::open(&utoc, &[0; 32]).unwrap())
        };
        let (packages, bulk) = list("a.utoc", &[(1, PACKAGE_DATA, b"p"), (1, 2, b""), (1, 3, b"o")]).unwrap();
        assert_eq!((packages, bulk), (vec![(0, 1u64.to_le_bytes())], Bulk::from([(1u64.to_le_bytes(), vec![("uptnl", 2)])])));
        assert!(list("b.utoc", &[(1, PACKAGE_DATA, b"p"), (2, 2, b"b")]).is_err(), "bulk data of a package that is not there");
        assert!(list("c.utoc", &[(2, 2, b"b")]).is_err(), "and nothing else");
    }

    #[test]
    fn a_package_goes_where_the_game_has_it() {
        for (listed, name, to) in [
            ("Marvel/Content/Marvel/A/T.uasset", "/Game/Other/T", "Marvel/Content/Marvel/A/T.uasset"),
            ("MarvelGAS/Marvel/A/T.uasset", "/MarvelGAS/Marvel/A/T", "Marvel/Plugins/MarvelGAS/Content/Marvel/A/T.uasset"),
            ("Content/Marvel/M.umap", "/Game/Marvel/M", "Marvel/Content/Marvel/M.umap"),
        ] {
            assert_eq!(place(listed, name), Ok(PathBuf::from(to)));
        }
        assert!(alone(["A/T.uasset", "A/U.uasset"].map(Path::new).into_iter()).is_ok());
        assert_eq!(alone(["A/T.uasset", "a/t.uasset"].map(Path::new).into_iter()), Err("a/t.uasset: two packages go there".into()));
        assert!(alone(["A/T.uasset", "A/T.umap"].map(Path::new).into_iter()).is_err(), "both would write T.uexp");
        assert!(place("Niagara/T.uasset", "/Niagara/T").is_err());
        assert!(place("Game/T.uasset", "/Game/../../../../T").is_err());
    }

    /// Whether the tool's header is ours but for the outer of an import listed at two places, which it moves twice and so points at another object.
    fn moved_twice(theirs: &[u8], ours: &[u8]) -> bool {
        let (Ok(t), Ok(o)) = (crate::xtra_legacy::import_list(theirs), crate::xtra_legacy::import_list(ours)) else { return false };
        let apart: Vec<usize> = (0..o.len().min(t.len())).filter(|&i| o[i] != t[i]).collect();
        let (Some(&i), Some(p)) = (apart.first(), theirs.iter().zip(ours).position(|(a, b)| a != b)) else { return false };
        let k = t[i].1.to_le_bytes().iter().zip(o[i].1.to_le_bytes()).position(|(a, b)| *a != b).unwrap_or(0);
        let Some(table) = p.checked_sub(i * 32 + 16 + k) else { return false };
        let mut fixed = theirs.to_vec();
        apart.iter().for_each(|&i| fixed[table + i * 32 + 16..][..4].copy_from_slice(&o[i].1.to_le_bytes()));
        fixed == ours && apart.iter().all(|&i| o[i].0 == t[i].0 && o.iter().filter(|x| **x == o[i]).count() > 1)
    }

    fn files(dir: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
        walkdir::WalkDir::new(dir).into_iter().flatten().filter(|e| e.file_type().is_file())
            .map(|e| (e.path().strip_prefix(dir).unwrap().to_string_lossy().replace('\\', "/"), std::fs::read(e.path()).unwrap())).collect()
    }

    /// Every .utoc under REPAKXTRA_MODS (a ~mods folder beside the game's containers in RX_PAKS), here and by the tool. REPAKXTRA_ROUNDS times each that often.
    #[test]
    #[ignore = "needs mods, the game, and the tool"]
    fn an_extract_writes_what_the_tools_does() {
        let (Ok(mods), Ok(paks)) = (std::env::var("REPAKXTRA_MODS"), std::env::var("RX_PAKS")) else { return };
        let rounds: usize = std::env::var("REPAKXTRA_ROUNDS").ok().and_then(|n| n.parse().ok()).unwrap_or(1);
        let paks = Path::new(&paks);
        let (mut same, mut packages, mut wrong) = (0, 0, Vec::new());
        let mut refused = std::collections::BTreeMap::<String, usize>::new();
        let (mut twice, mut twice_files) = (0, 0);
        // a part of the list, as 2/3
        let part = std::env::var("REPAKXTRA_PART").unwrap_or_else(|_| "1/1".into());
        let (part, parts) = part.split_once('/').map(|(a, b)| (a.parse::<usize>().unwrap() - 1, b.parse::<usize>().unwrap())).unwrap();
        let mut list: Vec<PathBuf> = mods.split('|').flat_map(|m| walkdir::WalkDir::new(m).into_iter().flatten().map(walkdir::DirEntry::into_path).filter(|p| p.extension().is_some_and(|e| e == "utoc")).collect::<Vec<_>>()).collect();
        list.sort();
        let list: Vec<PathBuf> = list.into_iter().skip(part).step_by(parts).collect();
        for utoc in &list {
            let name = utoc.file_stem().unwrap().to_string_lossy().into_owned();
            let dir = tempfile::tempdir().unwrap();
            let (theirs, ours) = (dir.path().join("t"), dir.path().join("o"));
            let (mut tool, mut here) = (Vec::new(), Vec::new());
            let mut done = Ok(0);
            for _ in 0..rounds {
                let at = std::time::Instant::now();
                done = Plan::of(utoc, paks).and_then(|p| p.write(&ours));
                here.push(at.elapsed().as_secs_f64() * 1e3);
                if done.is_err() || rounds == 0 {
                    break;
                }
                let at = std::time::Instant::now();
                uasset_toolkit::extract_iostore(&utoc.to_string_lossy(), &theirs.to_string_lossy(), None).unwrap();
                tool.push(at.elapsed().as_secs_f64() * 1e3);
            }
            if let Err(e) = done {
                eprintln!("{name}: to the tool, {e}");
                *refused.entry(e.rsplit(": ").next().unwrap_or_default().into()).or_default() += 1;
                continue;
            }
            packages += done.unwrap_or_default();
            if rounds > 1 {
                let mid = |v: &mut Vec<f64>| { v.sort_by(f64::total_cmp); format!("{:.1} ms ({:.1} to {:.1})", v[v.len() / 2], v[0], v[v.len() - 1]) };
                eprintln!("{name}: tool {}, here {}", mid(&mut tool), mid(&mut here));
            }
            let (mut a, b) = (files(&theirs), files(&ours));
            // a container that lists "Content/..." is written there by the tool, outside the game's folder
            let astray: Vec<String> = a.keys().filter(|p| p.starts_with("Content/")).cloned().collect();
            for p in &astray {
                let file = a.remove(p).unwrap();
                let to = ["Marvel/", "Marvel/Plugins/MarvelGAS/"].map(|under| format!("{under}{p}")).into_iter().find(|to| b.contains_key(to)).unwrap_or_else(|| p.clone());
                assert!(a.insert(to, file).is_none(), "{p}");
            }
            if !astray.is_empty() {
                let lists: HashSet<String> = Index::stock(paks, &crate::xtra_iostore_read::aes_key()).unwrap().containers().iter().flat_map(|c| c.files().unwrap_or_default()).map(|f| f.raw.trim_start_matches("../").to_lowercase()).collect();
                let packages: Vec<&String> = astray.iter().filter(|p| p.ends_with(".uasset")).collect();
                let left = packages.iter().filter(|p| lists.contains(&p.to_lowercase())).count();
                let here = b.keys().filter(|p| p.ends_with(".uasset") && lists.contains(&p.to_lowercase())).count();
                eprintln!("{name}: the tool left {} files outside Marvel, {}. Of {} packages the game lists {here} where they are put here and {left} where the tool left them", astray.len(), astray[0], packages.len());
            }
            let double: Vec<&String> = a.iter().filter(|(p, d)| b.get(*p).is_some_and(|o| o != *d && moved_twice(d, o))).map(|(p, _)| p).collect();
            if !double.is_empty() {
                twice += 1;
                twice_files += double.len();
                eprintln!("{name}: the tool misplaced a repeated import's outer in {} files, {}", double.len(), double[0]);
            }
            let odd: Vec<String> = a.iter().filter(|(p, d)| b.get(*p) != Some(d) && !double.contains(p)).map(|(p, d)| format!("{p}: {} and {:?} bytes, first apart at {:?}", d.len(), b.get(p).map(Vec::len), b.get(p).and_then(|o| o.iter().zip(d).position(|(x, y)| x != y))))
                .chain(b.keys().filter(|p| !a.contains_key(*p)).map(|p| format!("{p}: only here"))).collect();
            if odd.is_empty() {
                same += 1;
            } else {
                eprintln!("{name}: {} of {} files differ", odd.len(), a.len());
                odd.iter().take(4).for_each(|o| eprintln!("    {o}"));
                wrong.push(name);
            }
        }
        eprintln!("{} mods, {packages} packages here, {same} the same but for {twice_files} files of {twice} with an outer the tool misplaced, {} differ, to the tool {refused:?}", list.len(), wrong.len());
        assert!(wrong.is_empty());
    }
}
