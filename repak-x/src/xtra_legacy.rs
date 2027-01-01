//! repakxtra: installs loose cooked files, a folder or a .pak of them, as a container: each package goes straight into the game's zen layout.

use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use rayon::prelude::*;

use crate::xtra_container_write::{chunk_id, held, package_id, store_of, Chunk, MOST_HELD, MOUNT, PACKAGE_DATA};
use crate::xtra_vfx_engine::timed;
use crate::xtra_zen::{city64, export_hash, name_hash, Export, Name, Names, Package};

type Res<T> = Result<T, String>;

const MAGIC: u32 = 0x9E2A_83C1;
/// the hash a zen name batch names as its own
pub(crate) const NAMES_VERSION: u64 = 0xC164_0000;
const FILTER_EDITOR_ONLY: u32 = 0x8000_0000;
const PUBLIC: u32 = 1;
const NULL: u64 = u64::MAX;

fn ensure(ok: bool, why: &str) -> Res<()> {
    if ok { Ok(()) } else { Err(why.into()) }
}

struct Reader<'a>(&'a [u8], usize);

impl<'a> Reader<'a> {
    fn at(b: &'a [u8], o: i32) -> Res<Reader<'a>> {
        usize::try_from(o).ok().filter(|o| *o <= b.len()).map(|o| Reader(b, o)).ok_or_else(|| "a table outside the file".into())
    }
    fn take(&mut self, n: usize) -> Res<&'a [u8]> {
        let s = self.1.checked_add(n).and_then(|end| self.0.get(self.1..end)).ok_or("the .uasset ends early")?;
        self.1 += n;
        Ok(s)
    }
    fn array<const N: usize>(&mut self) -> Res<[u8; N]> {
        Ok(self.take(N)?.try_into().unwrap_or([0; N]))
    }
    fn u32(&mut self) -> Res<u32> {
        self.array().map(u32::from_le_bytes)
    }
    fn i32(&mut self) -> Res<i32> {
        self.array().map(i32::from_le_bytes)
    }
    fn i64(&mut self) -> Res<i64> {
        self.array().map(i64::from_le_bytes)
    }
    /// A count of things of at least `size` bytes each, all of which the file must be able to hold.
    fn count(&mut self, size: usize) -> Res<usize> {
        let n = usize::try_from(self.i32()?).map_err(|_| "a count below zero")?;
        ensure(n.checked_mul(size).is_some_and(|b| b <= self.0.len()), "a count past the file")?;
        Ok(n)
    }
    fn string(&mut self) -> Res<String> {
        let n = self.i32()?;
        if n == 0 {
            return Ok(String::new());
        }
        if let Ok(n) = usize::try_from(n) {
            let Some((0, text)) = self.take(n)?.split_last() else { return Err("a text with no end".into()) };
            ensure(text.is_ascii(), "a text that is not ASCII")?;
            return Ok(String::from_utf8_lossy(text).into_owned());
        }
        let wide = self.take((n.unsigned_abs() as usize).checked_mul(2).ok_or("a text too long")?)?;
        let units: Vec<u16> = wide.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let Some((0, text)) = units.split_last() else { return Err("a text with no end".into()) };
        String::from_utf16(text).map_err(|_| "a text that is not Unicode".into())
    }
}

struct Import {
    outer: i32,
    name: String,
    native_class: bool,
}

/// Where bulk data lies.
struct Bulk {
    offset: i64,
    duplicate: i64,
    size: i64,
    flags: u32,
}

struct Legacy {
    folder: String,
    flags: u32,
    names: Vec<String>,
    /// how many of the first names the exports' data can point at, 0 when not told
    referenced: usize,
    imports: Vec<Import>,
    exports: Vec<Entry>,
    bulk: Vec<Bulk>,
}

struct Entry {
    class: i32,
    super_index: i32,
    template: i32,
    outer: i32,
    name: (usize, u32),
    flags: u32,
    size: i64,
    offset: i64,
    filter: [u8; 4],
    hashed: bool,
    /// create before create, serialize before create, create before serialize, serialize before serialize
    deps: [Vec<i32>; 4],
}

fn numbered(text: &str, number: u32) -> String {
    if number == 0 { text.to_string() } else { format!("{text}_{}", number - 1) }
}

impl Legacy {
    /// A .uasset cooked for 5.3 without editor data; any other shape is refused.
    fn read(b: &[u8]) -> Res<Legacy> {
        Self::read_tables(b, true)
    }

    fn read_tables(b: &[u8], read_bulk: bool) -> Res<Legacy> {
        let mut r = Reader(b, 0);
        ensure(r.u32()? == MAGIC, "not a .uasset")?;
        ensure(r.i32()? == -8, "a .uasset of another file version")?;
        r.i32()?;
        ensure(matches!((r.i32()?, r.i32()?), (0, 0) | (522, 1009)), "a .uasset saved by another engine version")?;
        r.i32()?;
        let custom = r.count(20)?;
        r.take(custom * 20)?;
        let header = r.i32()?;
        let folder = r.string()?;
        let flags = r.u32()?;
        ensure(flags & FILTER_EDITOR_ONLY != 0, "a .uasset with editor data")?;
        let (names_n, names_at) = (r.count(8)?, r.i32()?);
        ensure(r.i32()? == 0, "a list of soft paths")?;
        r.take(4 + 8)?; // where the soft paths are, and the texts to gather
        let (exports_n, exports_at) = (r.count(96)?, r.i32()?);
        let (imports_n, imports_at) = (r.count(32)?, r.i32()?);
        r.take(5 * 4 + 16)?; // depends, soft packages, searchable names, thumbnails, and the package's id
        let generations = r.count(8)?;
        r.take(generations * 8)?;
        for _ in 0..2 {
            r.take(10)?;
            r.string()?;
        }
        r.u32()?;
        ensure(r.i32()? == 0, "compressed chunks")?;
        r.u32()?;
        for _ in 0..r.count(4)? {
            r.string()?;
        }
        r.take(4 + 8 + 4)?; // asset registry, bulk data, world tile
        let chunks = r.count(4)?;
        r.take(chunks * 4)?;
        let (preload_n, preload_at) = (r.count(4)?, r.i32()?);
        let referenced = usize::try_from(r.i32()?).map_err(|_| "a name count below zero")?;
        r.i64()?;
        let bulk_at = r.i32()?;

        let mut r = Reader::at(b, names_at)?;
        let names = (0..names_n).map(|_| { let s = r.string()?; r.u32()?; Ok(s) }).collect::<Res<Vec<_>>>()?;
        let name = |r: &mut Reader| -> Res<(usize, u32)> {
            let (i, n) = (r.u32()? as usize, r.u32()?);
            ensure(i < names.len() && i32::try_from(n).is_ok(), "a name outside the list")?;
            Ok((i, n))
        };
        let mut r = Reader::at(b, imports_at)?;
        let imports = (0..imports_n).map(|_| {
            let [module, module_number, class, class_number] = [r.u32()?, r.u32()?, r.u32()?, r.u32()?];
            let outer = r.i32()?;
            let (i, n) = name(&mut r)?;
            let native_class = n == 0 && module_number == 0 && class_number == 0
                && names.get(module as usize).is_some_and(|n| n == "/Script/CoreUObject")
                && names.get(class as usize).is_some_and(|n| n == "Class");
            r.i32()?;
            Ok(Import { outer, name: numbered(&names[i], n), native_class })
        }).collect::<Res<Vec<_>>>()?;
        let mut r = Reader::at(b, preload_at.max(0))?;
        let preload = (0..preload_n).map(|_| r.i32()).collect::<Res<Vec<_>>>()?;
        let mut r = Reader::at(b, exports_at)?;
        let mut named = 0;
        let exports = (0..exports_n).map(|_| {
            let [class, super_index, template, outer] = [r.i32()?, r.i32()?, r.i32()?, r.i32()?];
            let (name, flags) = (name(&mut r)?, r.u32()?);
            let (size, offset) = (r.i64()?, r.i64()?);
            let [_, not_client, not_server, _] = [r.i32()?, r.i32()?, r.i32()?, r.i32()?];
            r.take(12)?; // package flags, not always loaded in the editor, is an asset
            let hashed = r.i32()? != 0;
            let mut at = r.i32()?;
            let mut counted = [0; 4];
            for c in &mut counted {
                *c = r.i32()?;
                named += usize::try_from(*c).unwrap_or(0);
            }
            // each entry is one export's: a file whose exports share them could ask for more memory than there is
            ensure(named <= preload.len(), "more dependencies than their list holds")?;
            let mut list = |n: i32| -> Res<Vec<i32>> {
                let from = at;
                at = at.saturating_add(n.max(0));
                if n <= 0 {
                    return Ok(Vec::new());
                }
                let range = usize::try_from(from).ok().zip(usize::try_from(at).ok());
                Ok(range.and_then(|(a, z)| preload.get(a..z)).ok_or("a dependency outside the list")?.to_vec())
            };
            // the file lists what comes before serializing first
            let (ss, cs, sc, cc) = (list(counted[0])?, list(counted[1])?, list(counted[2])?, list(counted[3])?);
            let filter = [if not_client != 0 { 1 } else if not_server != 0 { 2 } else { 0 }, 0, 0, 0];
            Ok(Entry { class, super_index, template, outer, name, flags, size, offset, filter, hashed, deps: [cc, sc, cs, ss] })
        }).collect::<Res<Vec<_>>>()?;
        ensure(!exports.is_empty(), "a package with nothing in it")?;
        ensure(header > 0 && exports.iter().map(|e| e.offset).min() == Some(i64::from(header)), "export data that does not start after the header")?;
        let mut bulk = Vec::new();
        if read_bulk && bulk_at > 0 {
            let mut r = Reader::at(b, bulk_at)?;
            ensure(r.u32()? == 1, "a bulk data list of another version")?;
            for _ in 0..r.count(44)? {
                ensure(r.u32()? == 0, "bulk data of an unknown kind")?;
                let (offset, duplicate, size) = (r.i64()?, r.i64()?, r.i64()?);
                r.take(12)?; // its unpacked size and its export
                bulk.push(Bulk { offset, duplicate, size, flags: r.u32()? });
            }
        }
        Ok(Legacy { folder, flags, names, referenced, imports, exports, bulk })
    }

    /// An import's place: itself and what holds it, outermost first.
    fn chain(&self, i: usize) -> Res<Vec<&str>> {
        let (mut out, mut at) = (Vec::new(), i);
        loop {
            let im = self.imports.get(at).ok_or("an import outside the list")?;
            out.push(im.name.as_str());
            ensure(out.len() <= 64 && im.outer <= 0, "an import held by no import")?;
            if im.outer == 0 {
                break;
            }
            at = (im.outer.unsigned_abs() - 1) as usize;
        }
        out.reverse();
        Ok(out)
    }

    /// An export's class by its own name.
    fn class(&self, e: &Entry) -> &str {
        let at = (e.class.unsigned_abs() as usize).wrapping_sub(1);
        if e.class < 0 { self.imports.get(at).map_or("", |i| &i.name) } else { self.exports.get(at).map_or("", |e| &self.names[e.name.0]) }
    }

    fn export_path(&self, i: usize) -> Res<String> {
        let (mut parts, mut at) = (Vec::new(), i);
        loop {
            let e = self.exports.get(at).ok_or("an outer outside the list")?;
            parts.push(numbered(&self.names[e.name.0], e.name.1));
            ensure(parts.len() <= 64, "exports that hold each other")?;
            if e.outer <= 0 {
                break;
            }
            at = (e.outer.unsigned_abs() - 1) as usize;
        }
        parts.reverse();
        Ok(parts.join("/"))
    }
}

/// Packages that can read the depot schemas without adding a class or enum to them.
pub(crate) fn effect_classes(header: &[u8], dependencies: &mut HashSet<String>) -> Option<Vec<String>> {
    let p = Legacy::read_tables(header, false).ok()?;
    if p.flags != 0x8000_2200 {
        return None;
    }
    let mut classes = Vec::new();
    for e in &p.exports {
        let index = usize::try_from(e.class.checked_neg()?.checked_sub(1)?).ok()?;
        let import = p.imports.get(index)?;
        let [module, class]: [&str; 2] = p.chain(index).ok()?.try_into().ok()?;
        let ordinary = match module {
            "/Script/Niagara" | "/Script/MarvelNiagaraDataInterface" => class.starts_with("Niagara")
                && !["DataTable", "StringTable", "BlueprintGeneratedClass"].iter().any(|suffix| class.ends_with(suffix))
                && (!class.ends_with("SkeletalMesh") || class == "NiagaraDataInterfaceSkeletalMesh"),
            "/Script/Engine" => matches!(class, "CurveLinearColorAtlas" | "CurveLinearColor" | "CurveFloat" | "Texture2D"),
            _ => false,
        };
        if !import.native_class || !ordinary {
            return None;
        }
        classes.push(class.to_owned());
    }
    dependencies.extend(p.imports.into_iter().map(|import| import.name)
        .filter(|name| name.starts_with('/') && !name.starts_with("/Script")));
    classes.sort_unstable();
    classes.dedup();
    Some(classes)
}

/// `..` steps taken; a path without any stays as it is.
fn plain_path(path: &str) -> String {
    if !path.contains("..") {
        return path.to_string();
    }
    let mut out: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            ".." => drop(out.pop()),
            "" | "." => {}
            p => out.push(p),
        }
    }
    format!("{}{}", if path.starts_with('/') { "/" } else { "" }, out.join("/"))
}

/// The package's name in the game, from the folder its header names and the file's name.
fn game_path(folder: &str, stem: &str) -> String {
    let path = plain_path(folder);
    let path = if path.starts_with("/Game/") {
        path
    } else if let Some(rest) = path.strip_prefix("/Marvel/Content/") {
        format!("/Game/{rest}")
    } else if path.contains('/') {
        path
    } else {
        format!("/Game/{stem}")
    };
    let named = path.to_lowercase().ends_with(&format!("/{}", stem.to_lowercase())) || path.ends_with(stem);
    if named { path } else { format!("{}/{stem}", path.trim_end_matches('/')) }
}

/// Where the container lists the package: its place on disk when that is the game's for this name, else the game's own.
fn listed_path(game: &str, on_disk: &str) -> Res<String> {
    let (mount, tail) = game.strip_prefix('/').and_then(|g| g.split_once('/')).filter(|(m, t)| !m.is_empty() && !t.is_empty()).ok_or("a package name with no folder")?;
    let split = on_disk.len().checked_sub(tail.len()).filter(|at| on_disk.is_char_boundary(*at)).map(|at| on_disk.split_at(at));
    if split.is_some_and(|(root, end)| end.eq_ignore_ascii_case(tail) && root.trim_end_matches('/').to_ascii_lowercase().ends_with("content")) {
        return Ok(on_disk.to_string());
    }
    Ok(match mount.to_ascii_lowercase().as_str() {
        "game" => format!("Marvel/Content/{tail}"),
        "engine" => format!("Engine/Content/{tail}"),
        _ => format!("Marvel/Plugins/{mount}/Content/{tail}"),
    })
}

/// The id of a script object, as the game makes it from its path.
pub(crate) fn script_id(path: &str) -> u64 {
    let wide: Vec<u8> = path.replace([':', '.'], "/").to_lowercase().encode_utf16().flat_map(u16::to_le_bytes).collect();
    city64(&wide) & (u64::MAX >> 2) | 1 << 62
}

/// Creates (by export) and serializes (after all creates) in an order that keeps every dependency, the lowest number first.
#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)] // an export count the header held in 32 bits
fn order(exports: &[Entry]) -> Vec<usize> {
    let n = exports.len();
    let mut waits = vec![0usize; 2 * n];
    let mut then: Vec<Vec<usize>> = vec![Vec::new(); 2 * n];
    let mut edge = |node: usize, dep: i32, serialized: bool| {
        if let Some(d) = usize::try_from(dep).ok().and_then(|d| d.checked_sub(1)).filter(|d| *d < n) {
            then[if serialized { n + d } else { d }].push(node);
            waits[node] += 1;
        }
    };
    for (i, e) in exports.iter().enumerate() {
        edge(i, e.outer, false);
        for (d, (node, serialized)) in e.deps.iter().zip([(i, false), (i, true), (n + i, false), (n + i, true)]) {
            d.iter().for_each(|d| edge(node, *d, serialized));
        }
        edge(n + i, i as i32 + 1, false);
    }
    let mut ready: BinaryHeap<Reverse<usize>> = (0..2 * n).filter(|i| waits[*i] == 0).map(Reverse).collect();
    let (mut out, mut done) = (Vec::with_capacity(2 * n), vec![false; 2 * n]);
    while let Some(Reverse(node)) = ready.pop() {
        out.push(node);
        done[node] = true;
        for &m in &then[node] {
            waits[m] -= 1;
            if waits[m] == 0 {
                ready.push(Reverse(m));
            }
        }
    }
    // what waits on itself through others comes last
    out.extend((0..2 * n).filter(|i| !done[*i]));
    out
}

#[allow(clippy::cast_possible_wrap)] // a file's length
fn bulk_map(listed: &[Bulk], ubulk: u64) -> Vec<u8> {
    const SEPARATE: u32 = 0x100;
    const OPTIONAL: u32 = 0x800;
    const INLINE: u32 = 0x40;
    let past = |r: &Bulk| r.flags & (SEPARATE | OPTIONAL | INLINE) == SEPARATE && r.offset.saturating_add(r.size) > ubulk as i64;
    let whole = [Bulk { offset: 0, duplicate: -1, size: ubulk as i64, flags: 0x0001_0501 }];
    let list = if ubulk > 0 && listed.iter().any(past) { &whole[..] } else { listed };
    let mut out = (list.len() as u64 * 32).to_le_bytes().to_vec();
    for r in list {
        [r.offset, r.duplicate, r.size].iter().for_each(|v| out.extend(v.to_le_bytes()));
        out.extend(r.flags.to_le_bytes());
        out.extend([0; 4]);
    }
    out
}

fn i32_at(b: &[u8], o: usize) -> Option<i32> {
    Some(i32::from_le_bytes(b.get(o..o.checked_add(4)?)?.try_into().ok()?))
}

/// A static mesh's eight screen sizes with the per-platform value the game also stores. None when they have it or are not found.
pub(crate) fn screen_sizes(b: &[u8]) -> Option<Vec<u8>> {
    const SIZES: usize = 8;
    const MATERIAL: usize = 36;
    let len = b.len();
    let at = |o: usize| i32_at(b, o);
    let materials = (len.saturating_sub(2000) + 1..=len.checked_sub(40)?).rev().find(|&i| {
        at(i).and_then(|n| usize::try_from(n).ok()).is_some_and(|n| (1..=50).contains(&n) && (i + 4 + n * MATERIAL).abs_diff(len) <= 4)
            && at(i + 4).is_some_and(|p| (-1000..=1000).contains(&p))
            && at(i + 8).is_some_and(|n| (0..=10_000).contains(&n))
    })?;
    let flag = |o: usize| matches!(at(o), Some(0 | 1));
    let end = materials.checked_sub(4).filter(|o| flag(*o))?;
    let sizes = |each: usize| end.checked_sub(SIZES * each).filter(|s| *s >= 4 && flag(s - 4) && (0..SIZES).all(|e| at(s + e * each) == Some(1)));
    if sizes(16).is_some_and(|s| (0..SIZES).all(|e| at(s + e * 16 + 8) == Some(1))) {
        return None;
    }
    let from = sizes(8)?;
    let mut out = b[..from].to_vec();
    for (e, size) in b[from..end].chunks_exact(8).enumerate() {
        out.extend(size);
        out.extend(1i32.to_le_bytes());
        // the first one's is none, the others' is left unset
        let none = e == 0 && f32::from_le_bytes([size[4], size[5], size[6], size[7]]) > 0.0;
        out.extend(if none { 0u32 } else { 0x5500_0000 }.to_le_bytes());
    }
    out.extend(&b[end..]);
    Some(out)
}

/// A skeletal mesh with a tag list after each material, which the game reads and stock Unreal does not write. None when they are there.
pub(crate) fn material_tags(names: &[Name], b: &[u8]) -> Res<Option<Vec<u8>>> {
    use crate::xtra_asset_answers::{materials_end, reference_skeleton};
    const MATERIAL: usize = 40;
    // names looked up: a mesh made to look like materials everywhere would keep a thread busy for hours
    let mut left = 10_000_000;
    let names = names.iter().map(|n| Cow::Borrowed(n.text.as_str())).collect();
    let pkg = crate::xtra_asset_read::Pkg { name: String::new(), flags: 0, names, imports: Vec::new(), exports: Vec::new(), imported: Vec::new(), held: 0 };
    let skeleton = |o: Option<usize>| o.is_some_and(|o| reference_skeleton(&pkg, b, o).is_some());
    for o in 0..b.len() {
        let Some(n) = i32_at(b, o).and_then(|n| usize::try_from(n).ok()).filter(|n| *n <= 1000) else { continue };
        if left == 0 {
            break;
        }
        if skeleton(materials_end(&pkg, b, o, true, &mut left)) {
            return Ok(None);
        }
        if skeleton(materials_end(&pkg, b, o, false, &mut left)) {
            let (first, end) = (o + 4, o + 4 + n * MATERIAL);
            let mut out = b[..first].to_vec();
            for m in b[first..end].chunks_exact(MATERIAL) {
                out.extend(m);
                out.extend([0; 4]);
            }
            out.extend(&b[end..]);
            return Ok(Some(out));
        }
    }
    Err("a skeletal mesh whose materials were not found".into())
}

/// What follows the last export: the package tag. Anything more is of an export larger than its header says.
fn tag(rest: &[u8]) -> Res<Vec<u8>> {
    ensure(rest == MAGIC.to_le_bytes(), "bytes after the last export that are not the package tag")?;
    Ok(rest.to_vec())
}

/// One package in the game's layout, and its name. `stem` is the file's name, `ubulk` how long its bulk data file is.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // indices the header held in 32 bits, checked where they are used
fn zen(stem: &str, uasset: &[u8], uexp: &[u8], ubulk: u64) -> Res<(Package, String)> {
    let old = Legacy::read(uasset)?;
    let game = game_path(&old.folder, stem);
    let kept = if (1..old.names.len()).contains(&old.referenced) { old.referenced } else { old.names.len() };
    let mut names: Vec<Name> = old.names[..kept].iter().map(|n| Name { text: n.clone(), hash: name_hash(n) }).collect();
    let mut known: HashMap<&str, usize> = old.names[..kept].iter().enumerate().map(|(i, n)| (n.as_str(), i)).collect();
    ensure(known.len() == kept, "a name listed twice")?;
    let mut name = |text| *known.entry(text).or_insert_with(|| {
        names.push(Name { text: String::from(text), hash: name_hash(text) });
        names.len() - 1
    }) as u64;
    let own = name(game.as_str());
    let words: Vec<u64> = old.exports.iter().map(|e| name(old.names[e.name.0].as_str()) | u64::from(e.name.1) << 32).collect();

    let folder = plain_path(&old.folder);
    let own_path = if folder.starts_with("/Game/") { folder.trim_end_matches('/').to_string() } else { format!("/Game/{}", folder.trim_matches('/')) };
    let (mut packages, mut hashes, mut imports) = (Vec::<String>::new(), Vec::<u64>::new(), Vec::with_capacity(old.imports.len()));
    let (mut package_at, mut hash_at) = (HashMap::new(), HashMap::new());
    for i in 0..old.imports.len() {
        let chain = old.chain(i)?;
        if chain[0].starts_with("/Script/") {
            // UAssetTool turns these plugins' notes into the game's own tags
            ensure(!["/MaterialTagPlugin", "/RivalsMeshMaterialManager"].iter().any(|p| chain[0].contains(p)), "a material tag plugin's notes")?;
            imports.push(script_id(&chain.join("/")));
            continue;
        }
        if chain.len() == 1 || chain[0].eq_ignore_ascii_case(&own_path) {
            imports.push(NULL);
            continue;
        }
        ensure(chain[0].is_ascii(), "an import whose package is not ASCII")?;
        let package = *package_at.entry(package_id(chain[0])).or_insert_with(|| { packages.push(chain[0].to_string()); packages.len() - 1 });
        let hash = export_hash(&chain[1..].join("/"));
        let hash = *hash_at.entry(hash).or_insert_with(|| { hashes.push(hash); hashes.len() - 1 });
        imports.push(2 << 62 | (package as u64) << 32 | hash as u64);
    }
    let index = |i: i32| match i {
        0 => Ok(NULL),
        i if i > 0 => (i as usize <= old.exports.len()).then_some(i as u64 - 1).ok_or("an export outside the list"),
        i => imports.get((i.unsigned_abs() - 1) as usize).copied().ok_or("an import outside the list"),
    };

    let start = old.exports[0].offset;
    ensure(old.exports.windows(2).all(|w| w[0].size >= 0 && w[0].offset.checked_add(w[0].size).is_some_and(|end| end <= w[1].offset)), "exports stored in another order than listed")?;
    let mut exports = Vec::with_capacity(old.exports.len());
    let mut end = 0;
    for (i, e) in old.exports.iter().enumerate() {
        let from = usize::try_from(e.offset - start).map_err(|_| "export data before the first")?;
        // what lies between two exports belongs to the first
        let next = old.exports.get(i + 1).map_or(e.offset.checked_add(e.size), |n| Some(n.offset));
        end = next.and_then(|o| usize::try_from(o - start).ok()).ok_or("an export's size")?;
        exports.push(Export {
            name: words[i],
            outer: index(e.outer)?,
            class: index(e.class)?,
            super_index: index(e.super_index)?,
            template: index(e.template)?,
            public_hash: if e.flags & PUBLIC != 0 || e.hashed { export_hash(&old.export_path(i)?) } else { 0 },
            flags: e.flags,
            filter: e.filter,
            data: uexp.get(from..end).ok_or("export data past the .uexp")?.to_vec(),
        });
    }
    let tail = tag(&uexp[end..])?;
    let classes: Vec<&str> = old.exports.iter().map(|e| old.class(e)).collect();
    ensure(!classes.iter().any(|c| c.ends_with("SkeletalMesh") && *c != "SkeletalMesh"), "a skeletal mesh of another class")?;
    let meshes: Vec<usize> = (0..classes.len()).filter(|i| classes[*i] == "SkeletalMesh").collect();
    ensure(meshes.len() < 2, "two skeletal meshes")?;
    if let Some(&i) = meshes.first() {
        if let Some(data) = material_tags(&names, &exports[i].data)? {
            exports[i].data = data;
        }
    } else if classes.contains(&"StaticMesh") {
        if let Some(mut data) = screen_sizes(uexp) {
            let last = exports.len() - 1;
            ensure(classes[last] == "StaticMesh", "a static mesh that is not stored last")?;
            data.truncate(data.len() - tail.len());
            exports[last].data = data.split_off(usize::try_from(old.exports[last].offset - start).map_err(|_| "a static mesh")?);
        }
    }
    let mut first = 0;
    let dep_headers = old.exports.iter().map(|e| {
        let [cc, sc, cs, ss] = [0, 1, 2, 3].map(|k| e.deps[k].len() as u32);
        let at = first;
        first += cc + sc + cs + ss;
        [at, cc, sc, cs, ss]
    }).collect();
    let n = old.exports.len();
    let batch = |list: Vec<Name>| if list.is_empty() { Names::default() } else { Names { version: NAMES_VERSION, names: list } };
    let (imported, imported_numbers) = packages.iter().map(|p| package_name(p)).unzip();
    let package = Package {
        versions: Vec::new(),
        name: own,
        flags: 0x8000_0200 | old.flags,
        cooked_header_size: u32::try_from(uasset.len()).map_err(|_| "a .uasset too large")?,
        names: batch(names),
        bulk: bulk_map(&old.bulk, ubulk),
        pad: Vec::new(),
        public_hashes: hashes,
        imports,
        exports,
        bundles: order(&old.exports).into_iter().map(|i| if i < n { [i as u32, 0] } else { [(i - n) as u32, 1] }).collect(),
        dep_headers,
        dep_entries: old.exports.iter().flat_map(|e| e.deps.iter().flatten().copied()).collect(),
        imported: batch(imported),
        imported_numbers,
        tail,
    };
    Ok((package, game))
}

/// An imported package as the game writes it: "MVP_1014001301" is "MVP" with the number after 1014001301, another name than the whole text.
fn package_name(path: &str) -> (Name, u32) {
    let (text, number) = crate::xtra_layout_write::split(path).unwrap_or((path, 0));
    (Name { hash: name_hash(text), text: text.to_string() }, number)
}

/// A mod's loose files: each path below its root, and its bytes.
type Files = Vec<(String, Vec<u8>)>;

/// Left by mesh and texture tools beside what they changed; no install packs them.
fn leftover(rel: &str) -> bool {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    name == "patched_files" || matches!(extension(name).as_str(), "bak" | "temp")
}

fn listing(dir: &Path) -> Res<Vec<String>> {
    let mut out = Vec::new();
    for e in walkdir::WalkDir::new(dir) {
        let e = e.map_err(|e| format!("Could not read the folder ({e})"))?;
        ensure(!e.file_type().is_symlink(), "a link in the folder")?;
        if e.file_type().is_file() {
            let rel = e.path().strip_prefix(dir).ok().and_then(Path::to_str).ok_or("a file name that is not Unicode")?.replace('\\', "/");
            if !leftover(&rel) {
                out.push(rel);
            }
        }
    }
    out.sort_unstable();
    Ok(out)
}

fn load(dir: &Path, rel: &str) -> Res<Vec<u8>> {
    std::fs::read(dir.join(rel)).map_err(|e| format!("Could not read {rel} ({e})"))
}

fn extension(rel: &str) -> String {
    rel.rsplit('/').next().unwrap_or(rel).rsplit_once('.').map_or(String::new(), |(_, e)| e.to_ascii_lowercase())
}

/// Every chunk of the container these files make, and the files only a .pak can hold.
fn chunks(files: Files) -> Res<(Vec<Chunk>, Files)> {
    let lower: HashMap<String, usize> = files.iter().enumerate().map(|(i, (rel, _))| (rel.to_ascii_lowercase(), i)).collect();
    ensure(lower.len() == files.len(), "two files with one name")?;
    if let Some((rel, _)) = files.iter().find(|(rel, _)| extension(rel) == "ushaderbytecode") {
        return Err(format!("{rel}: a shader library"));
    }
    let packages: Vec<(usize, String)> = files.iter().enumerate().map(|(i, (rel, _))| (i, extension(rel))).filter(|(_, e)| e == "uasset" || e == "umap").collect();
    let made: Vec<(Chunk, [Option<usize>; 3], String)> = packages.par_iter().map(|(i, ext)| {
        let (rel, uasset) = &files[*i];
        let one = || {
            let on_disk = rel.rsplit_once('.').map_or(rel.as_str(), |(stem, _)| stem);
            let beside = |e: &str| lower.get(&format!("{}.{e}", on_disk.to_ascii_lowercase())).copied();
            let uexp = beside("uexp").ok_or("its .uexp is missing")?;
            let bulk = ["ubulk", "uptnl", "m.ubulk"].map(beside);
            let ubulk = bulk[0].map_or(0, |b| files[b].1.len() as u64);
            let (package, game) = zen(on_disk.rsplit('/').next().unwrap_or(on_disk), uasset, &files[uexp].1, ubulk)?;
            let path = listed_path(&game, on_disk)?;
            let chunk = Chunk { id: chunk_id(package_id(&game), PACKAGE_DATA), path: Some(format!("{path}.{ext}")), store: Some(store_of(&package)?), data: package.write()? };
            Ok((chunk, bulk, path))
        };
        one().map_err(|e: String| format!("{rel}: {e}"))
    }).collect::<Res<_>>()?;
    let mut files: Vec<Option<(String, Vec<u8>)>> = files.into_iter().map(Some).collect();
    let mut out = Vec::with_capacity(made.len());
    for (chunk, bulk, path) in made {
        let id = u64::from_le_bytes(chunk.id[..8].try_into().unwrap_or_default());
        out.push(chunk);
        for (at, (kind, ext)) in bulk.into_iter().zip([(2, "ubulk"), (3, "uptnl"), (4, "m.ubulk")]) {
            if let Some((_, data)) = at.and_then(|at| files[at].take()) {
                out.push(Chunk { id: chunk_id(id, kind), path: Some(format!("{path}.{ext}")), data, store: None });
            }
        }
    }
    crate::xtra_container_write::spelled(out.iter().filter_map(|c| c.path.as_deref()))?;
    let mut ids = HashSet::new();
    ensure(out.iter().all(|c| ids.insert(c.id)), "two packages with one name")?;
    let raw = files.into_iter().flatten().filter(|(rel, _)| !["uasset", "umap", "uexp", "ubulk", "uptnl"].contains(&extension(rel).as_str())).collect();
    Ok((out, raw))
}

/// `base` with an extension added: a mod's name can hold dots.
pub(crate) fn named(base: &Path, ext: &str) -> PathBuf {
    let mut n = base.as_os_str().to_owned();
    n.push(ext);
    n.into()
}

/// Writes the container and its .pak at `base` and reads them back. Without `hybrid` the files only a .pak can hold are left out.
fn pack(files: Files, base: &Path, hybrid: bool) -> Res<()> {
    ensure(crate::xtra_iostore_read::oodle_compress(&[0u8; 4096]).is_some(), "Oodle could not be loaded")?;
    let (chunks, raw) = timed("the packages", || chunks(files))?;
    let raw = if hybrid { raw } else { Vec::new() };
    ensure(!chunks.is_empty() || !raw.is_empty(), "no .uasset files")?;
    let (utoc, pak) = (named(base, ".utoc"), named(base, ".pak"));
    let done = (|| {
        timed("the write", || crate::xtra_container_write::write(&utoc, &chunks, &|b| crate::xtra_iostore_read::oodle_compress(b)))?;
        timed("the read back", || crate::xtra_container_write::verify(&utoc, &chunks))?;
        crate::xtra_pak_write::save(&pak, MOUNT, 0, raw.iter().map(|(rel, data)| Ok((rel.clone(), Cow::Borrowed(&data[..])))))
    })();
    if done.is_err() {
        for p in [&utoc, &named(base, ".ucas"), &pak] {
            let _ = std::fs::remove_file(p);
        }
    }
    done.map(drop)
}

/// The .pak's files, when they fit in `room` unpacked.
fn from_pak(pak: &Path, room: u64) -> Res<Files> {
    let key = crate::xtra_iostore_read::aes_key();
    let unread = "the .pak could not be read";
    held(room, [Some(crate::xtra_pak_index::list(pak, &key).ok_or(unread)?.total_uncompressed_bytes)])?;
    let read = |path: &str, data: Vec<u8>| (crate::xtra_extract::safe_entry(path) && !path.contains('\\')).then(|| (path.to_string(), data));
    let (_, files) = crate::xtra_pak_index::each(pak, &key, read).ok_or(unread)?;
    Ok(files.into_iter().filter(|(rel, _)| !leftover(rel)).collect())
}

/// The folder's files, when they fit in `room`.
fn from_folder(dir: &Path, room: u64) -> Res<Files> {
    let files = listing(dir)?;
    held(room, files.iter().map(|rel| std::fs::metadata(dir.join(rel)).ok().map(|m| m.len())))?;
    files.into_par_iter().map(|rel| load(dir, &rel).map(|b| (rel, b))).collect()
}

/// The folder's files as they are in one .pak, for what the game does not read from a container.
fn plain_pak(dir: &Path, base: &Path, mount: &str, seed: u64) -> Res<usize> {
    let files = listing(dir)?;
    ensure(!files.is_empty(), "an empty folder")?;
    crate::xtra_pak_write::save(&named(base, ".pak"), mount, seed, files.iter().map(|rel| Ok((rel.clone(), Cow::Owned(load(dir, rel)?)))))
}

/// Installs a folder or .pak of loose files into `out`, and how many files it counts for. None when UAssetTool takes the mod instead.
#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)] // files of one mod
pub(crate) fn install(m: &crate::install_mod::InstallableMod, out: &Path) -> Res<Option<i32>> {
    if !crate::xtra_native_route::enabled() {
        return Ok(None);
    }
    let base = out.join(&m.mod_name);
    let done = if m.is_dir && (m.force_legacy_pak || m.mod_type == "Audio" || m.mod_type == "Movies") {
        plain_pak(&m.mod_path, &base, &m.mount_point, m.path_hash_seed.parse().unwrap_or(0))
    } else if m.obfuscate {
        Err("encrypted containers are not written here".into())
    } else if m.mount_point != MOUNT {
        Err(format!("the mount point {}", m.mount_point))
    } else {
        timed("the files", || if m.is_dir { from_folder(&m.mod_path, MOST_HELD) } else { from_pak(&m.mod_path, MOST_HELD) }).and_then(|files| pack(files, &base, m.hybrid)).map(|()| 1)
    };
    Ok(crate::xtra_native_route::or_tool(&m.mod_name, done)?.map(|n| n as i32))
}

/// Each import's name and outer.
#[cfg(test)]
pub(crate) fn import_list(uasset: &[u8]) -> Res<Vec<(String, i32)>> {
    Ok(Legacy::read(uasset)?.imports.into_iter().map(|i| (i.name, i.outer)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mod_that_unpacks_to_more_than_fits_is_refused_and_one_that_fits_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let (loose, pak) = (dir.path().join("mod"), dir.path().join("m.pak"));
        std::fs::create_dir(&loose).unwrap();
        let files: Files = vec![("a.bin".into(), vec![1; 60]), ("b.bin".into(), vec![2; 40])];
        for (rel, data) in &files {
            std::fs::write(loose.join(rel), data).unwrap();
        }
        crate::xtra_pak_write::save(&pak, MOUNT, 0, files.iter().map(|(rel, data)| Ok((rel.clone(), Cow::Borrowed(&data[..]))))).unwrap();
        for read in [|p: &Path, _: &Path, room| from_folder(p, room), |_: &Path, p: &Path, room| from_pak(p, room)] {
            assert_eq!(read(&loose, &pak, 99).unwrap_err(), "more than can be held in memory at once");
            let mut got = read(&loose, &pak, 100).unwrap();
            got.sort();
            assert_eq!(got, files);
        }
    }

    #[test]
    fn a_package_is_named_and_listed_as_the_game_has_it() {
        for (folder, stem, game) in [
            ("/Game/Marvel/A/T_X", "T_X", "/Game/Marvel/A/T_X"),
            ("/Game/Marvel/A", "T_X", "/Game/Marvel/A/T_X"),
            ("/Marvel/Content/Marvel/A/T_X", "T_X", "/Game/Marvel/A/T_X"),
            ("/Game/Marvel/B/../A/T_X", "t_x", "/Game/Marvel/A/T_X"),
            ("None", "T_X", "/Game/T_X"),
            ("/Engine/A/T_X", "T_X", "/Engine/A/T_X"),
        ] {
            assert_eq!(game_path(folder, stem), game, "{folder} {stem}");
        }
        for (game, disk, listed) in [
            ("/Game/Marvel/A/T_X", "Marvel/Content/marvel/a/T_X", "Marvel/Content/marvel/a/T_X"),
            ("/Game/Marvel/A/T_X", "loose/T_X", "Marvel/Content/Marvel/A/T_X"),
            ("/Engine/A/T_X", "x", "Engine/Content/A/T_X"),
            ("/Plug/A/T_X", "x", "Marvel/Plugins/Plug/Content/A/T_X"),
        ] {
            assert_eq!(listed_path(game, disk).unwrap(), listed);
        }
    }

    #[test]
    fn an_imported_package_is_a_base_name_and_a_number() {
        for (path, base, number) in [
            ("/Game/Marvel/MVP_1014001301", "/Game/Marvel/MVP", 1_014_001_302),
            ("/Game/Marvel/T_0", "/Game/Marvel/T", 1),
            ("/Game/Marvel/T_01", "/Game/Marvel/T_01", 0),
            ("/Game/Marvel/T_2147483647", "/Game/Marvel/T_2147483647", 0),
            ("/Game/Marvel/T_X", "/Game/Marvel/T_X", 0),
        ] {
            let (name, stored) = package_name(path);
            assert_eq!((name.text.as_str(), stored), (base, number));
            assert_eq!(name.hash, name_hash(base), "the hash is the base name's");
            assert_eq!(numbered(&name.text, stored), path);
        }
    }

    fn entry(outer: i32, deps: [Vec<i32>; 4]) -> Entry {
        Entry { class: 0, super_index: 0, template: 0, outer, name: (0, 0), flags: 0, size: 0, offset: 0, filter: [0; 4], hashed: false, deps }
    }

    #[test]
    fn an_export_comes_after_what_it_depends_on() {
        let none = || [vec![], vec![], vec![], vec![]];
        // the first sits in the second; the second serializes after the third did
        let exports = [entry(2, none()), entry(0, [vec![], vec![], vec![], vec![3]]), entry(0, none())];
        assert_eq!(order(&exports), [1, 0, 2, 3, 5, 4]);
        // two created before each other: both still come, in their own order
        let looped = [entry(2, none()), entry(1, none())];
        assert_eq!(order(&looped), [0, 1, 2, 3]);
    }

    #[test]
    fn bulk_data_past_its_file_is_listed_as_the_whole_file() {
        let listed = [Bulk { offset: 0, duplicate: -1, size: 100, flags: 0x501 }];
        assert_eq!(bulk_map(&listed, 100)[24..36], [100, 0, 0, 0, 0, 0, 0, 0, 1, 5, 0, 0]);
        assert_eq!(bulk_map(&listed, 40)[24..36], [40, 0, 0, 0, 0, 0, 0, 0, 1, 5, 1, 0]);
        assert_eq!(bulk_map(&[], 40), [0; 8]);
    }

    #[test]
    fn stock_screen_sizes_get_the_games_platform_value_once() {
        let mut mesh = vec![9u8; 40];
        mesh.extend(1i32.to_le_bytes());
        for i in 0..8 {
            mesh.extend(1i32.to_le_bytes());
            mesh.extend((1.0f32 / (i + 1) as f32).to_le_bytes());
        }
        mesh.extend(0i32.to_le_bytes());
        mesh.extend(1i32.to_le_bytes());
        mesh.extend((-3i32).to_le_bytes());
        mesh.extend(5i32.to_le_bytes());
        mesh.extend([0; 28]);
        mesh.extend(0x9E2A_83C1u32.to_le_bytes());
        let grown = screen_sizes(&mesh).unwrap();
        assert_eq!(grown.len(), mesh.len() + 64);
        assert_eq!(grown[44..60], [&1i32.to_le_bytes()[..], &1f32.to_le_bytes(), &1i32.to_le_bytes(), &[0; 4]].concat());
        assert_eq!(grown[72..76], 0x5500_0000u32.to_le_bytes());
        assert_eq!(screen_sizes(&grown), None);
    }

    #[test]
    fn only_the_package_tag_may_follow_the_last_export() {
        assert_eq!(tag(&MAGIC.to_le_bytes()), Ok(vec![0xC1, 0x83, 0x2A, 0x9E]));
        for rest in [&b""[..], &[0; 4], &[7, 0xC1, 0x83, 0x2A, 0x9E], &[0xC1, 0x83, 0x2A, 0x9E, 0]] {
            assert!(tag(rest).is_err(), "{rest:?}");
        }
    }

    #[test]
    fn exports_that_share_one_dependency_list_are_refused() {
        const ROW: usize = 96;
        let mut b = crate::xtra_unpack::tests::loose((0..3).map(|i| [i, 1, 0, 0, 0]).collect(), vec![2, 3, 1]).unwrap();
        assert_eq!(Legacy::read(&b).unwrap().exports.len(), 3);
        // after the rows: an int for each, the registry's, and the list
        let rows = b.len() - 4 * 3 - 4 - 4 * 3 - ROW * 3;
        for row in 0..3 {
            let first = rows + ROW * (row + 1) - 20;
            b[first..first + 4].fill(0);
            b[first + 4..first + 20].copy_from_slice(&[3i32, 0, 0, 0].map(i32::to_le_bytes).concat());
        }
        assert_eq!(Legacy::read(&b).err(), Some("more dependencies than their list holds".into()));
    }

    #[test]
    fn a_damaged_header_is_refused() {
        for b in [&b""[..], &[0xC1, 0x83, 0x2A, 0x9E, 0xF8, 0xFF, 0xFF, 0xFF], &[0; 400]] {
            assert!(zen("X", b, &[], 0).is_err());
        }
    }

    /// REPAKXTRA_LOOSE lists folders and .pak files split by `|`: each installed by the tool and here, every chunk compared.
    #[test]
    #[ignore = "needs mods and the tool"]
    fn an_install_holds_what_the_tools_does() {
        let Ok(list) = std::env::var("REPAKXTRA_LOOSE") else { return };
        let mut wrong = 0;
        for from in list.split('|').map(Path::new) {
            let dir = tempfile::tempdir().unwrap();
            let (theirs, ours) = (dir.path().join("t").join("m"), dir.path().join("o").join("m"));
            std::fs::create_dir_all(theirs.parent().unwrap()).unwrap();
            std::fs::create_dir_all(ours.parent().unwrap()).unwrap();
            let (to, src) = (theirs.to_str().unwrap(), from.to_str().unwrap());
            let made = if from.is_dir() {
                uasset_toolkit::create_mod_iostore(to, src, Some(MOUNT), Some(true), None, true, false, true).map(drop)
            } else {
                uasset_toolkit::create_mod_iostore_from_pak(to, src, Some(MOUNT), Some(true), Some(crate::install_mod::AES_KEY_HEX), true, false, true).map(drop)
            };
            let files = if from.is_dir() { from_folder(from, MOST_HELD) } else { from_pak(from, MOST_HELD) };
            let done = files.and_then(|f| pack(f, &ours, true));
            let (Ok(()), Ok(())) = (&made, &done) else {
                wrong += usize::from(made.is_ok() || done.is_ok());
                eprintln!("{}: tool {:?}, here {done:?}", from.display(), made.map_err(|e| e.to_string()));
                continue;
            };
            let read = |b: &Path| {
                let mut c = crate::xtra_container_write::read(&named(b, ".utoc")).unwrap();
                c.sort_by_key(|c| c.id);
                c
            };
            let (a, b) = (read(&theirs), read(&ours));
            let mut differ: Vec<String> = Vec::new();
            for t in &a {
                match b.iter().find(|o| o.id == t.id) {
                    None => differ.push(format!("only the tool's: {:?}", t.path)),
                    Some(o) if o != t => differ.push(format!("{:?}: {}", t.path, why(t, o))),
                    _ => {}
                }
            }
            differ.extend(b.iter().filter(|o| !a.iter().any(|t| t.id == o.id)).map(|o| format!("only ours: {:?}", o.path)));
            // the tool also packs what an older packer left in the mod
            let inside = |b: &Path| {
                let mut files = crate::xtra_pak_index::each(&named(b, ".pak"), &crate::xtra_iostore_read::aes_key(), |p, d| Some((p.to_string(), d))).unwrap().1;
                files.sort();
                files
            };
            let (left, theirs): (Vec<_>, Vec<_>) = inside(&theirs).into_iter().partition(|(p, _)| leftover(p));
            if theirs != inside(&ours) {
                differ.push("the .pak's files".into());
            }
            eprintln!("{}: {} chunks, {} files in the .pak, {} differ, left out: {:?}", from.display(), a.len(), theirs.len(), differ.len(), left.iter().map(|f| &f.0).collect::<Vec<_>>());
            differ.iter().take(8).for_each(|d| eprintln!("    {d}"));
            wrong += usize::from(!differ.is_empty());
        }
        assert_eq!(wrong, 0);
    }

    fn why(t: &Chunk, o: &Chunk) -> String {
        if t.path != o.path || t.store != o.store {
            return format!("path {:?}, store {}", o.path, t.store == o.store);
        }
        let (Ok(a), Ok(b)) = (Package::read_any(&t.data), Package::read_any(&o.data)) else { return format!("{} and {} bytes", t.data.len(), o.data.len()) };
        let parts = [
            ("name", a.name == b.name), ("flags", a.flags == b.flags), ("header size", a.cooked_header_size == b.cooked_header_size), ("names", a.names == b.names),
            ("bulk", a.bulk == b.bulk), ("hashes", a.public_hashes == b.public_hashes), ("imports", a.imports == b.imports), ("bundles", a.bundles == b.bundles),
            ("dependencies", a.dep_headers == b.dep_headers && a.dep_entries == b.dep_entries), ("imported", a.imported == b.imported), ("tail", a.tail == b.tail), ("exports", a.exports == b.exports),
        ];
        let sizes: Vec<_> = a.exports.iter().zip(&b.exports).filter(|(a, b)| a != b).take(3).map(|(a, b)| (a.data.len(), b.data.len(), a.data.iter().zip(&b.data).position(|(a, b)| a != b))).collect();
        format!("{:?} {sizes:?}", parts.iter().filter(|p| !p.1).map(|p| p.0).collect::<Vec<_>>())
    }
}
