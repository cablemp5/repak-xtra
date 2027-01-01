//! Reads a cooked 5.3 package's objects from container bytes with a USMAP. What is not known for sure is declined.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};


use crate::xtra_usmap_diff::{side_by_side, Enums, Structs};
use crate::xtra_zen::{city64, export_hash, CityEnd};

/// Why an object was not read whole.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Stop {
    /// Its bytes do not fit the layout: UAssetTool fails on it as well
    Raw(String),
    /// Not known for sure here: ask UAssetTool
    Unsure(String),
}

type Res<T> = Result<T, Stop>;

fn raw<T>(why: impl Into<String>) -> Res<T> {
    Err(Stop::Raw(why.into()))
}
fn unsure<T>(why: impl Into<String>) -> Res<T> {
    Err(Stop::Unsure(why.into()))
}

// ---- the package's header ----

const SUMMARY: usize = 52;
const NULL: u64 = u64::MAX;
/// PKG_UnversionedProperties
const UNVERSIONED: u32 = 0x2000;

fn bytes<const N: usize>(b: &[u8], o: usize) -> Option<[u8; N]> {
    b.get(o..o.checked_add(N)?)?.try_into().ok()
}
fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    bytes(b, o).map(u32::from_le_bytes)
}
fn u64_at(b: &[u8], o: usize) -> Option<u64> {
    bytes(b, o).map(u64::from_le_bytes)
}
fn at(b: &[u8], o: usize) -> Option<usize> {
    u32_at(b, o).map(|v| v as usize)
}

/// What an index in the header points at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Target {
    None,
    /// an export of this package
    Export(usize),
    /// a native object, by its id
    Script(u64),
    /// a native object the game does not have, under any module
    Gone(u64),
    /// (the imported package, the object's public hash)
    Package(usize, u64),
}

#[derive(Debug)]
pub(crate) struct Export<'a> {
    pub(crate) name: String,
    pub(crate) outer: Target,
    pub(crate) class: Target,
    pub(crate) super_struct: Target,
    pub(crate) template: Target,
    pub(crate) flags: u32,
    pub(crate) data: &'a [u8],
}

/// A package's header, its exports' data borrowed from the bytes.
#[derive(Debug)]
pub(crate) struct Pkg<'a> {
    pub(crate) name: String,
    pub(crate) flags: u32,
    pub(crate) names: Vec<Cow<'a, str>>,
    pub(crate) imports: Vec<Target>,
    pub(crate) exports: Vec<Export<'a>>,
    /// the packages it imports, as their paths
    pub(crate) imported: Vec<String>,
    /// how many bytes its exports hold together
    pub(crate) held: usize,
}

/// How much more may be written out in memory of a package: a few bytes can stand for a long name or a wide struct of zeros.
pub(crate) struct Room {
    left: usize,
    #[cfg(test)]
    all: usize,
}

/// A package's own share, split evenly between its exports. Each gets as well this many times its bytes, which end at the last for all of them.
const SPELLED: (usize, usize, usize) = (256 << 20, 64, 1 << 30);

impl Room {
    pub(crate) fn new(left: usize) -> Room {
        Room { left, #[cfg(test)] all: left }
    }
    /// For what is written of a whole package.
    pub(crate) fn of_package() -> Room {
        Room::new(SPELLED.0)
    }
    fn of(pkg: &Pkg, i: usize) -> Room {
        let times = SPELLED.1.min(SPELLED.2 / pkg.held.max(1));
        Room::new((SPELLED.0 / pkg.exports.len().max(1)).saturating_add(pkg.exports[i].data.len().saturating_mul(times)))
    }
    pub(crate) fn take(&mut self, n: usize) -> Result<(), &'static str> {
        self.left = self.left.checked_sub(n).ok_or("too large")?;
        Ok(())
    }
}

#[cfg(test)]
impl Drop for Room {
    fn drop(&mut self) {
        largest(0, self.all - self.left, self.all);
    }
}

/// Prints the most a limit was ever used, in bytes and as a part of it, so a gate over real mods shows how far the limit is.
#[cfg(test)]
pub(crate) fn largest(limit: usize, used: usize, all: usize) {
    static MOST: Mutex<[(usize, usize); 3]> = Mutex::new([(0, 0); 3]);
    let part = used.saturating_mul(1000) / all.max(1);
    let mut most = MOST.lock().unwrap_or_else(|e| e.into_inner());
    let (bytes, parts) = &mut most[limit];
    if used > *bytes + *bytes / 4 || part > *parts {
        (*bytes, *parts) = (used.max(*bytes), part.max(*parts));
        eprintln!("[room {limit}] {used} of {all}, most {bytes} bytes, {parts} of 1000");
    }
}

/// The longest name the engine takes: its NAME_SIZE less the end.
pub(crate) const NAME: usize = 1023;

#[cfg(test)]
pub(crate) fn longest_name(heads: &[u8]) {
    largest(2, heads.chunks_exact(2).map(|h| (usize::from(h[0] & 0x7f) << 8) | usize::from(h[1])).max().unwrap_or(0), NAME);
}

fn names<'a>(b: &'a [u8], o: &mut usize) -> Option<Vec<Cow<'a, str>>> {
    let count = at(b, *o)?;
    *o += 4;
    if count == 0 {
        return Some(Vec::new());
    }
    let size = at(b, *o)?;
    // each name has a hash and a two-byte header
    let heads = o.checked_add(12)?.checked_add(count.checked_mul(8)?)?;
    let strings = heads.checked_add(count.checked_mul(2)?)?;
    let end = strings.checked_add(size)?;
    let (heads, mut left) = (b.get(heads..strings)?, b.get(strings..end)?);
    #[cfg(test)]
    longest_name(heads);
    let mut out = Vec::with_capacity(count);
    for h in heads.chunks_exact(2) {
        let len = (usize::from(h[0] & 0x7f) << 8) | usize::from(h[1]);
        if len > NAME {
            return None;
        }
        let wide = h[0] & 0x80 != 0;
        let (text, rest) = left.split_at_checked(if wide { 2 * len } else { len })?;
        left = rest;
        out.push(if wide {
            let w: Vec<u16> = text.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            Cow::Owned(String::from_utf16(&w).ok()?)
        } else if text.is_ascii() {
            Cow::Borrowed(std::str::from_utf8(text).ok()?)
        } else {
            Cow::Owned(text.iter().map(|&c| char::from(c)).collect())
        });
    }
    *o = end;
    left.is_empty().then_some(out)
}

/// What may stand before a header's export hashes, which the game finds by offset: nothing, or the zeros of a corrected name (xtra_vfx_names::with_name).
pub(crate) fn is_pad(b: &[u8]) -> bool {
    b.len() < 8 && b.iter().all(|&x| x == 0)
}

fn numbered(names: &[Cow<str>], index: u32, number: u32) -> Option<String> {
    let n = names.get(index as usize)?;
    Some(match number {
        0 => n.to_string(),
        n1 if i32::try_from(n1).is_ok() => format!("{n}_{}", n1 - 1),
        _ => return None,
    })
}

/// UAssetTool's text for it: a place past the names is its own number, and a number below 0 goes unsaid.
fn numbered_as_tool(names: &[Cow<str>], index: u32, number: u32) -> Option<String> {
    let n = names.get(index as usize).map_or_else(|| i32::try_from(index).ok().map(|i| i.to_string()), |n| Some(n.to_string()))?;
    Some(if number as i32 > 0 { format!("{n}_{}", number - 1) } else { n })
}

impl<'a> Pkg<'a> {
    /// The package's header, or None when its parts do not follow each other exactly.
    pub(crate) fn read(b: &'a [u8]) -> Option<Pkg<'a>> {
        Pkg::parse(b, true)
    }

    /// The same from the start of a package that reaches past its header: its exports come without their data.
    pub(crate) fn head(b: &'a [u8]) -> Option<Pkg<'a>> {
        Pkg::parse(b, false)
    }

    #[allow(clippy::cast_possible_truncation)] // an FName is an index word then a number word
    fn parse(b: &'a [u8], whole: bool) -> Option<Pkg<'a>> {
        let header = at(b, 4)?;
        let mut offs = [0usize; 7];
        for (i, o) in offs.iter_mut().enumerate() {
            *o = at(b, 24 + 4 * i)?;
        }
        let [hashes, im, ex, bu, dh, de, pk] = offs;
        let sizes = [(im, hashes, 8), (ex, im, 8), (bu, ex, 72), (dh, bu, 8), (de, dh, 20), (pk, de, 4)];
        let versioned = u32_at(b, 0)?;
        if versioned > 1 || ![SUMMARY, hashes, im, ex, bu, dh, de, pk, header, b.len()].is_sorted() || sizes.iter().any(|(end, start, n)| (end - start) % n != 0) {
            return None;
        }
        let head = &b[..header];
        let mut o = SUMMARY;
        if versioned == 1 {
            // the engine's versions, then how many plugins' versions follow
            o += 16;
            o = o.checked_add(4)?.checked_add(at(head, o)?.checked_mul(20)?)?;
        }
        let texts = names(head, &mut o)?;
        let bulk = usize::try_from(u64_at(head, o)?).ok()?;
        if !is_pad(head.get(o.checked_add(8)?.checked_add(bulk)?..hashes)?) {
            return None;
        }
        let mut o = pk;
        let batch = names(head, &mut o)?;
        let imported = (0..batch.len()).map(|i| numbered(&batch, i as u32, u32_at(head, o + 4 * i)?)).collect::<Option<Vec<_>>>()?;
        if o + 4 * imported.len() != header {
            return None;
        }
        let public: Vec<u64> = (hashes..im).step_by(8).map(|i| u64_at(b, i)).collect::<Option<_>>()?;
        let count = (bu - ex) / 72;
        let target = |w: u64| -> Option<Target> {
            if w == NULL {
                return Some(Target::None);
            }
            let low = w & 0x3fff_ffff_ffff_ffff;
            match w >> 62 {
                0 => usize::try_from(low).ok().filter(|&i| i < count).map(Target::Export),
                1 => Some(Target::Script(w)),
                2 => {
                    let package = (low >> 32) as usize;
                    (package < imported.len()).then_some(Target::Package(package, *public.get(low as u32 as usize)?))
                }
                _ => None,
            }
        };
        let imports = (im..ex).step_by(8).map(|i| target(u64_at(b, i)?)).collect::<Option<_>>()?;
        let name = |w: u64| if (w as u32) >> 30 == 0 { numbered(&texts, w as u32, (w >> 32) as u32) } else { None };
        let mut exports = Vec::with_capacity(count);
        let mut cursor = header;
        for e in b[ex..bu].chunks_exact(72) {
            let w = |i: usize| u64_at(e, i);
            let end = cursor.checked_add(usize::try_from(w(8)?).ok()?)?;
            if usize::try_from(w(0)?).ok()? != cursor - header {
                return None;
            }
            exports.push(Export { name: name(w(16)?)?, outer: target(w(24)?)?, class: target(w(32)?)?, super_struct: target(w(40)?)?, template: target(w(48)?)?, flags: u32_at(e, 64)?, data: if whole { b.get(cursor..end)? } else { &[] } });
            cursor = end;
        }
        // the package tag, and nothing else, follows the data
        if whole && !matches!(&b[cursor..], [] | [0xc1, 0x83, 0x2a, 0x9e]) {
            return None;
        }
        Some(Pkg { name: name(u64_at(b, 8)?)?, flags: u32_at(b, 16)?, names: texts, imports, exports, imported, held: cursor - header })
    }

    /// Whether each property is saved with its name, type and size.
    pub(crate) fn tagged(&self) -> bool {
        self.flags & UNVERSIONED == 0
    }

    /// The native objects it refers to that the game does not have: Scripts::moved says where they went.
    pub(crate) fn lost(&self, scripts: &Scripts) -> Vec<u64> {
        let of = |t: &Target| match t {
            Target::Script(id) if !scripts.all.contains_key(id) => Some(*id),
            _ => None,
        };
        let mut all: Vec<u64> = self.imports.iter().chain(self.exports.iter().flat_map(|e| [&e.class, &e.super_struct, &e.template])).filter_map(of).collect();
        all.sort_unstable();
        all.dedup();
        all
    }

    /// Points those at where they are now, as an extract does. `moved` is Scripts::moved's answer for them.
    pub(crate) fn point(&mut self, moved: &HashMap<u64, Option<u64>>) {
        let exports = self.exports.iter_mut().flat_map(|e| [&mut e.class, &mut e.super_struct, &mut e.template]);
        for t in self.imports.iter_mut().chain(exports) {
            if let Target::Script(id) = t {
                match moved.get(id) {
                    Some(Some(now)) => *t = Target::Script(*now),
                    Some(None) => *t = Target::Gone(*id),
                    None => {}
                }
            }
        }
    }

    /// An object as an export's data refers to it: exports from 1 up, imports from -1 down.
    pub(crate) fn target(&self, i: i32) -> Option<Target> {
        match i {
            0 => Some(Target::None),
            i if i > 0 => Some(i as usize - 1).filter(|&i| i < self.exports.len()).map(Target::Export),
            i => self.imports.get(i.unsigned_abs() as usize - 1).copied(),
        }
    }

    /// An imported object's own name, known only for a package's main object and its Blueprint class. Others are a hash.
    fn imported_name(&self, package: usize, hash: u64) -> Option<String> {
        let own = self.imported.get(package)?.rsplit('/').next()?;
        [own.to_string(), format!("{own}_C"), format!("Default__{own}_C")].into_iter().find(|n| export_hash(n) == hash)
    }

    /// An object's own name.
    pub(crate) fn name_of<'s>(&'s self, t: Target, schema: &'s Schema) -> Option<Cow<'s, str>> {
        match t {
            Target::None => None,
            Target::Export(i) => self.exports.get(i).map(|e| Cow::Borrowed(e.name.as_str())),
            Target::Script(id) => schema.scripts.name(id).map(Cow::Borrowed),
            Target::Gone(_) => None,
            Target::Package(p, h) => self.imported_name(p, h).map(Cow::Owned),
        }
    }

    /// The package an object is in, "" for a native one.
    fn package_of(&self, t: Target) -> &str {
        match t {
            Target::Export(_) => &self.name,
            Target::Package(p, _) => &self.imported[p],
            _ => "",
        }
    }

    /// The same for an object in every package: its outer names for an export, its id or hash for an import.
    pub(crate) fn identity(&self, t: Target) -> String {
        match t {
            Target::None => String::new(),
            Target::Export(i) => self.path(i),
            Target::Script(id) | Target::Gone(id) => format!("#{id:x}"),
            Target::Package(p, h) => format!("{}#{h:x}", self.imported[p].to_ascii_lowercase()),
        }
    }

    /// An export's names from the package down, lowercase.
    pub(crate) fn path(&self, mut i: usize) -> String {
        let mut parts = Vec::new();
        // a cycle never ends: 64 levels is far deeper than any real package
        while let Some(e) = self.exports.get(i).filter(|_| parts.len() < 64) {
            parts.push(e.name.to_ascii_lowercase());
            match e.outer {
                Target::Export(o) => i = o,
                _ => break,
            }
        }
        parts.reverse();
        parts.join("/")
    }
}

// ---- the game's native objects ----

/// The game's native objects, from its global container.
pub(crate) struct Scripts {
    /// by id: name, the name's length without its number, and outer
    all: HashMap<u64, (String, usize, u64)>,
    /// each class by its default object, and every class
    defaults: HashMap<u64, u64>,
    classes: HashSet<u64>,
    /// what `moved` found, and the file and game it is kept for
    went: Mutex<Went>,
    file: Option<(PathBuf, String)>,
    /// asked for by whoever waits for the next search
    queue: Mutex<Vec<u64>>,
    /// every module's path, as ids are made from it
    modules: OnceLock<Vec<Vec<u8>>>,
}
/// Where each object asked for is now.
type Went = HashMap<u64, Option<u64>>;

/// A path as its id is made from it.
fn wide(s: &str) -> Vec<u8> {
    s.replace([':', '.'], "/").to_lowercase().encode_utf16().flat_map(u16::to_le_bytes).collect()
}

impl Scripts {
    fn from(all: HashMap<u64, (String, usize, u64)>) -> Scripts {
        Scripts { all, defaults: HashMap::new(), classes: HashSet::new(), went: Mutex::default(), file: None, queue: Mutex::default(), modules: OnceLock::new() }
    }

    pub(crate) fn read(b: &[u8]) -> Option<Scripts> {
        let mut o = 0;
        let texts = names(b, &mut o)?;
        let count = at(b, o)?;
        let records = b.get(o + 4..)?;
        if count.checked_mul(32)? != records.len() {
            return None;
        }
        let mut all = HashMap::with_capacity(count);
        let mut defaults = HashMap::new();
        for r in records.chunks_exact(32) {
            if let Some(class) = u64_at(r, 24).filter(|c| *c != NULL) {
                defaults.insert(u64_at(r, 8)?, class);
            }
            let index = u32_at(r, 0)? & 0x3fff_ffff;
            let name = numbered(&texts, index, u32_at(r, 4)?)?;
            if all.insert(u64_at(r, 8)?, (name, texts.get(index as usize)?.len(), u64_at(r, 16)?)).is_some() {
                return None;
            }
        }
        Some(Scripts { classes: defaults.values().copied().collect(), defaults, ..Scripts::from(all) })
    }

    pub(crate) fn name(&self, id: u64) -> Option<&str> {
        self.all.get(&id).map(|(n, ..)| n.as_str())
    }

    /// The object one is in, u64::MAX for a module.
    pub(crate) fn outer(&self, id: u64) -> Option<u64> {
        self.all.get(&id).map(|(.., outer)| *outer)
    }

    /// The class an object is the default of.
    pub(crate) fn class_of(&self, id: u64) -> Option<u64> {
        self.defaults.get(&id).copied()
    }

    pub(crate) fn is_class(&self, id: u64) -> bool {
        self.classes.contains(&id)
    }

    /// The module an object is in.
    pub(crate) fn module(&self, mut id: u64) -> Option<&str> {
        for _ in 0..21 {
            let (name, _, outer) = self.all.get(&id)?;
            if !self.all.contains_key(outer) {
                return Some(name);
            }
            id = *outer;
        }
        None
    }

    #[cfg(test)]
    pub(crate) fn of(all: &[(u64, &str, u64)]) -> Scripts {
        Scripts::from(all.iter().map(|&(id, n, outer)| (id, (n.to_string(), n.len(), outer))).collect())
    }

    /// With what an earlier start found for this same `game`, kept in `file` from now on.
    pub(crate) fn kept_in(mut self, file: PathBuf, game: String) -> Scripts {
        match Kept::load(&file) {
            Some((of, found)) if of == game => self.went = Mutex::new(found),
            // the mods still ask for these, and one search answers any number
            Some((_, found)) => self.queue = Mutex::new(found.into_keys().filter(|id| !self.all.contains_key(id)).collect()),
            None => {}
        }
        self.file = Some((file, game));
        self
    }

    /// An object's names from its module down.
    pub(crate) fn path(&self, mut id: u64) -> Option<Vec<&str>> {
        let mut parts = Vec::new();
        while parts.len() < 21 {
            let (name, _, outer) = self.all.get(&id)?;
            parts.push(name.as_str());
            if *outer == NULL {
                parts.reverse();
                return Some(parts);
            }
            id = *outer;
        }
        None
    }

    /// The one other module's object each id is now, if any. Slow for ids not asked before: ask for all at once. Ignores name numbers as UAssetTool does.
    pub(crate) fn moved(&self, missing: &[u64]) -> Went {
        self.moved_unless(missing, &|| false).expect("nothing stops it")
    }

    /// The same, None once `stop` said so.
    pub(crate) fn moved_unless(&self, missing: &[u64], stop: &(dyn Fn() -> bool + Sync)) -> Option<Went> {
        let stop = crate::xtra_scan_pass::latched(stop);
        let known = || self.went.lock().unwrap_or_else(|e| e.into_inner());
        let queue = || self.queue.lock().unwrap_or_else(|e| e.into_inner());
        let lacks = |known: &Went| missing.iter().copied().filter(|m| !known.contains_key(m)).collect::<Vec<u64>>();
        // files read side by side each ask for their own: those that wait for a search are all answered by the next one
        let new = lacks(&known());
        queue().extend(new);
        let mut known = known();
        // asked for again: a search that was stopped took this one's with it
        let own = lacks(&known);
        if !own.is_empty() {
            let mut new = std::mem::take(&mut *queue());
            new.extend(own);
            new.retain(|m| !known.contains_key(m));
            new.sort_unstable();
            new.dedup();
            known.extend(self.search(&new, |name, bare| name.get(..bare).unwrap_or(name), &stop)?);
            if let Some((file, game)) = &self.file {
                Kept::new(game, &known).save(file);
            }
        }
        (!stop()).then(|| missing.iter().map(|m| (*m, known[m])).collect())
    }

    /// What `moved` has found so far.
    pub(crate) fn known(&self) -> Went {
        self.went.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Whether what `moved` found for an id is so by whole names too, as the game's own ids are made. Two objects of one path never got this far.
    pub(crate) fn moved_by_name(&self, old: u64, now: u64) -> bool {
        const ID: u64 = u64::MAX >> 2;
        let Some(parts) = self.path(now).filter(|p| p.len() > 1) else { return false };
        let tail = wide(&format!("/{}", parts[1..].join("/")));
        let modules = self.modules.get_or_init(|| self.all.values().filter(|(name, _, outer)| !self.all.contains_key(outer) && name.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("/Script/"))).map(|(module, ..)| wide(module)).collect());
        modules.iter().any(|module| city64(&[&module[..], &tail].concat()) & ID == old & ID)
    }

    /// The same as `moved` by whole names. A `mark` that is another with these is a disputed one.
    #[cfg(test)]
    pub(crate) fn moved_in_full(&self, missing: &[u64]) -> Went {
        self.search(missing, |name, _| name, &|| false).expect("nothing stops it")
    }

    fn search(&self, missing: &[u64], part: fn(&str, usize) -> &str, stop: &(dyn Fn() -> bool + Sync)) -> Option<Went> {
        const ID: u64 = u64::MAX >> 2;
        if missing.is_empty() {
            return Some(HashMap::new());
        }
        let lap = crate::xtra_scan_pass::lap();
        // without their numbers many share a path: None where that path is of two objects
        let (mut modules, mut objects) = (HashSet::new(), HashMap::new());
        for (&id, (name, bare, outer)) in &self.all {
            let (mut parts, mut up) = (vec![part(name, *bare)], *outer);
            while let Some((n, bare, o)) = self.all.get(&up).filter(|_| parts.len() < 21) {
                parts.push(part(n, *bare));
                up = *o;
            }
            let Some(root) = parts.pop().filter(|r| r.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("/Script/"))) else { continue };
            if parts.is_empty() {
                modules.insert(wide(root));
            } else {
                parts.reverse();
                objects.entry(wide(&format!("/{}", parts.join("/")))).and_modify(|v| *v = None).or_insert(Some(id));
            }
        }
        let want: HashSet<u64> = missing.iter().map(|m| m & ID).collect();
        // hundreds of millions of paths, nearly none of them asked for: their low bits tell most apart
        let mut low = [0u64; 1024];
        want.iter().for_each(|h| low[(h >> 6 & 1023) as usize] |= 1 << (h & 63));
        let objects: Vec<_> = objects.into_iter().filter(|(t, _)| t.len() <= 1024).collect();
        // the modules in one piece and in the inner loop: they stay in the processor's cache where the objects do not
        let room = modules.iter().map(Vec::len).max().unwrap_or_default();
        let mut by_length = BTreeMap::<usize, Vec<u8>>::new();
        modules.into_iter().for_each(|m| by_length.entry(m.len()).or_default().extend(m));
        let by_length: Vec<Beginnings> = by_length.into_iter().map(|(length, plain)| Beginnings::new(length, plain)).collect();
        let under = |(tail, id): &(Vec<u8>, Option<u64>)| {
            let mut path = vec![0; room];
            path.extend_from_slice(tail);
            let mut hits = Vec::new();
            for modules in &by_length {
                modules.told(&mut path[room - modules.length..], |h| {
                    let h = h & ID;
                    if low[(h >> 6 & 1023) as usize] >> (h & 63) & 1 == 1 && want.contains(&h) {
                        hits.push((h, *id));
                    }
                });
            }
            hits
        };
        lap(&format!("moved: {} asked for, {} objects, {} modules, {} bytes a path, paths made", want.len(), objects.len(), by_length.iter().map(|m| m.plain.len() / m.length).sum::<usize>(), objects.iter().map(|o| o.0.len()).sum::<usize>() / objects.len().max(1)));
        // threads of its own: a pool's worker that waits here with the list locked could take up another file that asks for it
        let at = std::sync::atomic::AtomicUsize::new(0);
        let some = || std::iter::from_fn(|| objects.get(at.fetch_add(1, std::sync::atomic::Ordering::Relaxed))).take_while(|_| !stop()).flat_map(under).collect::<Vec<_>>();
        let hits: Vec<(u64, Option<u64>)> = std::thread::scope(|s| {
            let all: Vec<_> = (0..std::thread::available_parallelism().map_or(4, usize::from)).map(|_| s.spawn(some)).collect();
            all.into_iter().flat_map(|t| t.join().unwrap_or_else(|e| std::panic::resume_unwind(e))).collect()
        });
        lap("moved: paths hashed");
        let one = |m: &u64| {
            let mut at = hits.iter().filter(|(h, _)| *h == m & ID).map(|(_, id)| *id);
            let first = at.next()??;
            at.all(|id| id == Some(first)).then_some(first)
        };
        // an object passed over would be one the game no longer has
        (!stop()).then(|| missing.iter().map(|m| (*m, one(m))).collect())
    }
}

/// Every one of these beginnings, by length and four side by side.
pub(crate) struct Beginnings {
    length: usize,
    /// each as written, one after another
    plain: Vec<u8>,
    /// eight bytes from each place of each four, the place's odd bytes apart (texts here are two bytes a letter): zero past the end
    words: [Vec<[u64; 4]>; 4],
}

impl Beginnings {
    pub(crate) fn new(length: usize, plain: Vec<u8>) -> Beginnings {
        let one = |text: &[u8], from: usize| (0..8).fold(0, |n, i| n | u64::from(text.get(from + i).copied().unwrap_or(0)) << (8 * i));
        let texts: Vec<&[u8]> = plain.chunks_exact(length).collect();
        // the last four are filled up with one of them: found twice is still found
        let fours = || texts.chunks(4).map(|f| [0, 1, 2, 3].map(|i| *f.get(i).unwrap_or(&f[0])));
        let words = [0, 2, 4, 6].map(|odd| fours().flat_map(|four| (0..length.div_ceil(8)).map(move |w| four.map(|text| one(text, odd + 8 * w)))).collect());
        Beginnings { length, plain, words }
    }

    /// The hash of each with `tail` after it, `each` told of all of them. `path`: `tail` from `length` on, with nothing before it.
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    fn hashes(&self, path: &[u8], each: &mut impl FnMut([u64; 4])) {
        use crate::xtra_zen::city_four::{all, hash, End};
        use std::arch::x86_64::*;
        let wide = self.length.div_ceil(8);
        let end = (path.len() - self.length >= 64).then(|| End::shared(&CityEnd::new(path)));
        for from in (0..self.words[0].len()).step_by(wide) {
            let at = |o: usize| {
                let same = all(u64::from_le_bytes(path[o..o + 8].try_into().unwrap_or_default()));
                if o >= self.length {
                    return same;
                }
                let own = &self.words[o % 8 / 2][from + o / 8];
                _mm256_or_si256(same, _mm256_set_epi64x(own[3].cast_signed(), own[2].cast_signed(), own[1].cast_signed(), own[0].cast_signed()))
            };
            let h = hash(path.len(), end, at);
            each([_mm256_extract_epi64::<0>(h), _mm256_extract_epi64::<1>(h), _mm256_extract_epi64::<2>(h), _mm256_extract_epi64::<3>(h)].map(i64::cast_unsigned));
        }
    }

    /// `each` told of the hash of all of these with `tail` after them, in no order. `path`: room for one of them, zeroed, then the tail.
    pub(crate) fn told(&self, path: &mut [u8], mut each: impl FnMut(u64)) {
        #[cfg(target_arch = "x86_64")]
        if std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: the processor has AVX2
            return unsafe { self.hashes(path, &mut |four| four.into_iter().for_each(&mut each)) };
        }
        self.one_by_one(path, each);
    }

    pub(crate) fn one_by_one(&self, path: &mut [u8], mut each: impl FnMut(u64)) {
        // the last 64 bytes are the tail's own here, and what the hash makes of them is most of its work
        let end = (path.len() - self.length >= 64).then(|| CityEnd::new(path));
        for one in self.plain.chunks_exact(self.length) {
            path[..self.length].copy_from_slice(one);
            each(end.map_or_else(|| city64(path), |e| e.finish(path)));
        }
        path[..self.length].fill(0);
    }
}

/// What `moved` found, as it is kept for the next start.
#[derive(serde::Serialize, serde::Deserialize)]
struct Kept {
    /// the search's own version, and the game's script objects
    of: (u32, String),
    ids: BTreeMap<u64, Option<u64>>,
    /// of the rest: a damaged file is worked out again
    sum: String,
}

/// Raised when `search` can answer something else.
const SEARCH: u32 = 1;

impl Kept {
    fn new(game: &str, ids: &Went) -> Kept {
        let mut kept = Kept { of: (SEARCH, game.into()), ids: ids.iter().map(|(id, now)| (*id, *now)).collect(), sum: String::new() };
        kept.sum = kept.summed();
        kept
    }

    fn summed(&self) -> String {
        use sha2::{Digest, Sha256};
        format!("{:x}", Sha256::digest(format!("{:?}{:?}", self.of, self.ids)))
    }

    /// The game it is of, and what was found.
    fn load(file: &Path) -> Option<(String, Went)> {
        let kept = std::fs::read(file).ok().and_then(|b| serde_json::from_slice::<Kept>(&b).ok()).filter(|k| k.of.0 == SEARCH && k.sum == k.summed())?;
        Some((kept.of.1, kept.ids.into_iter().collect()))
    }

    fn save(&self, file: &Path) {
        let done = serde_json::to_string(self).map_err(std::io::Error::other).and_then(|t| crate::xtra_datadir::write_atomic(file, &t));
        done.unwrap_or_else(|e| log::warn!("[moved] {}: {e}", file.display()));
    }
}

// ---- the layouts a USMAP gives ----

/// How a value is stored.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Ty {
    Fixed(usize),
    Bool,
    /// a bool saved as a whole int
    IntBool,
    Name,
    Object,
    Str,
    Text,
    SoftPath,
    FieldPath,
    /// a count of bytes, then those bytes
    Sized,
    /// an enum's number, or its value's name inside a container
    Enum(usize),
    /// a struct's own properties: a native one, or one looked up by its lowercase name when read
    Native(usize),
    Named(Arc<str>),
    /// one after another
    Tuple(Arc<[Ty]>),
    /// a count, then that many
    Array(Arc<Ty>),
    /// those removed, then those added
    Set(Arc<Ty>),
    Map(Arc<Ty>, Arc<Ty>),
    /// a flag, then the value when it is set
    If(Arc<Ty>),
    Font,
    /// not read here
    Other(Arc<str>),
}

impl Ty {
    fn even(&self) -> bool {
        let run = |t: &Ty| matches!(t, Ty::Native(_) | Ty::Named(_));
        match self {
            Ty::Array(t) => run(t),
            Ty::Map(k, v) => matches!(**k, Ty::Fixed(_) | Ty::Bool | Ty::Name | Ty::Object | Ty::Str | Ty::Enum(_)) && run(v),
            t => run(t),
        }
    }
}

#[derive(Debug)]
struct Def {
    /// its place in the USMAP's list. None: a package declares it
    id: Option<usize>,
    parent: Option<Parent>,
    props: Vec<Option<(Arc<str>, Ty)>>,
}

#[derive(Clone, Debug)]
struct Parent {
    /// lowercase. "": not known
    name: Arc<str>,
    /// where it is, "" when that is not known
    package: Arc<str>,
    /// its child has the same name
    namesake: bool,
}

impl Def {
    fn same(&self, other: &Def) -> bool {
        let parent = |d: &Def| d.parent.as_ref().map(|p| p.name.clone());
        parent(self) == parent(other) && self.props == other.props
    }
}

/// One USMAP's classes and structs, and the game's native classes by id. Shared by every package read with it.
pub(crate) struct Schema {
    defs: Vec<Def>,
    /// their names as the USMAP spells them
    names: Vec<Arc<str>>,
    /// by lowercase name. None: two differ only by case
    by_name: HashMap<Arc<str>, Option<usize>>,
    enums: HashSet<String>,
    pub(crate) scripts: Arc<Scripts>,
}

fn inside<'a>(t: &'a str, open: &str) -> Option<&'a str> {
    t.strip_prefix(open)?.strip_suffix('>')
}

/// "K,V" at the first comma outside every <>
fn halves(t: &str) -> Option<(&str, &str)> {
    let mut depth = 0;
    for (i, c) in t.char_indices() {
        match c {
            '<' => depth += 1,
            '>' => depth -= 1,
            ',' if depth == 0 => return Some((t.get(..i)?, t.get(i + 1..)?)),
            _ => {}
        }
    }
    None
}

fn tuple(parts: impl Into<Arc<[Ty]>>) -> Ty {
    Ty::Tuple(parts.into())
}
fn array(t: Ty) -> Ty {
    Ty::Array(Arc::new(t))
}

/// The structs `custom` reads inside another without a property naming them.
pub(crate) const UNNAMED: [&str; 5] = ["niagaratypedefinition", "materialoverridenanite", "sectionevaluationdata", "moviescenewarpcounter", "sectionevaluationdatatree"];

/// A structure the engine saves with its own code instead of its properties. None: it has none.
fn custom(name: &str, fields: &dyn Fn(&str) -> Ty) -> Option<Ty> {
    use Ty::{Bool, Fixed, Font, IntBool, Name, Object, Other, SoftPath, Str};
    let four = || array(Fixed(4));
    let sampler = || tuple([four(), four(), Fixed(4)]);
    // a tree of frame ranges: its root, its nodes, then what each holds
    let tree = |t: Ty| tuple([Fixed(26), array(Fixed(12)), array(Fixed(26)), array(Fixed(12)), array(t)]);
    let channel = |value: usize, key: usize| tuple([Fixed(6), four(), Fixed(4), array(Fixed(key)), Fixed(value), IntBool, Fixed(8), IntBool]);
    let quality = || tuple([IntBool, Fixed(4), array(Fixed(8))]);
    let variable = || vec![Name, fields("niagaratypedefinition")];
    let with = |more: Ty| {
        let mut v = variable();
        v.push(more);
        tuple(v)
    };
    Some(match name {
        "Color" | "FrameNumber" | "NavAgentSelector" | "MovieSceneSegmentIdentifier" | "MovieSceneSequenceID" | "MovieSceneTrackIdentifier" => Fixed(4),
        "DateTime" | "Timespan" | "IntPoint" | "IntVector2" | "Vector2f" | "DeprecateSlateVector2D" => Fixed(8),
        "IntVector" | "Vector3f" | "MovieSceneEvaluationKey" => Fixed(12),
        "Guid" | "LinearColor" | "Vector2D" | "Quat4f" | "Plane4f" | "Vector4f" => Fixed(16),
        "Vector" | "Vector3d" | "Rotator" | "Vector_NetQuantize" | "Vector_NetQuantize10" | "Vector_NetQuantize100" | "Vector_NetQuantizeNormal" => Fixed(24),
        "Quat" | "Plane" | "Plane4d" | "Vector4" | "Vector4d" => Fixed(32),
        "Matrix" => Fixed(128),
        "Transform3f" => Fixed(40),
        "TwoVectors" => Fixed(48),
        "Box" => tuple([Fixed(48), Bool]),
        "Box2D" => tuple([Fixed(32), Bool]),
        "Box2f" => tuple([Fixed(16), Bool]),
        "RichCurveKey" => Fixed(27),
        "FontCharacter" => Fixed(21),
        "MovieSceneFrameRange" => Fixed(10),
        "MovieSceneFloatValue" => Fixed(28),
        "ViewTargetBlendParams" => tuple([Fixed(9), IntBool]),
        "SmartName" => Name,
        "GameplayTagContainer" => array(Name),
        "MovieSceneSequenceInstanceDataPtr" => Object,
        "SoftObjectPath" | "SoftClassPath" | "SoftAssetPath" | "StringAssetReference" | "StringClassReference" => SoftPath,
        "MarvelSoftObjectPath" => Str,
        "InstancedStruct" => tuple([Object, Ty::Sized]),
        "PerPlatformBool" => array(IntBool),
        "PerPlatformInt" | "PerPlatformFloat" => four(),
        "PerPlatformFrameRate" => array(Fixed(8)),
        "PerQualityLevelInt" | "PerQualityLevelFloat" => quality(),
        // its own properties follow, those it keeps when not cooked
        "MaterialOverrideNanite" => tuple([Ty::If(Arc::new(Object)), fields("materialoverridenanite")]),
        "FontData" => Font,
        "WeightedRandomSampler" | "SkeletalMeshAreaWeightedTriangleSampler" | "SkeletalMeshSamplingLODBuiltData" => sampler(),
        "SkeletalMeshSamplingRegionBuiltData" => tuple([four(), four(), sampler(), four()]),
        "NiagaraVariableBase" => tuple(variable()),
        "NiagaraVariable" => with(Ty::Sized),
        "NiagaraVariableWithOffset" => with(Fixed(4)),
        "MovieSceneFloatChannel" => channel(4, 28),
        "MovieSceneDoubleChannel" => channel(8, 32),
        "MovieSceneEventParameters" => tuple([SoftPath, Ty::Sized]),
        "MovieSceneSegment" => tuple([Fixed(14), IntBool, array(fields("sectionevaluationdata"))]),
        "MovieSceneTrackFieldData" => tree(Fixed(4)),
        "MovieSceneEvaluationFieldEntityTree" => tree(Fixed(8)),
        "MovieSceneSubSectionFieldData" => tree(tuple([Object, Fixed(17)])),
        "MovieSceneSubSequenceTree" => tree(tuple([Fixed(5), fields("moviescenewarpcounter")])),
        "SectionEvaluationDataTree" => tree(fields("sectionevaluationdatatree")),
        "ClothLODData" | "ClothLODDataCommon" | "ClothTetherData" | "ColorMaterialInput" | "ExpressionInput" | "KeyHandleMap" | "LevelSequenceObjectReferenceMap" | "MaterialAttributesInput"
        | "MovieSceneEvalTemplatePtr" | "MovieSceneGenerationLedger" | "MovieSceneTrackImplementationPtr" | "NameCurveKey" | "NiagaraDataInterfaceGPUParamInfo" | "RawStructProperty"
        | "ScalarMaterialInput" | "StringCurveKey" | "StructProperty" | "Vector2MaterialInput" | "VectorMaterialInput" => Other(name.into()),
        _ => return None,
    })
}

fn named(by_name: &HashMap<Arc<str>, Option<usize>>, lower: &str) -> Ty {
    match by_name.get(lower) {
        Some(Some(i)) => Ty::Native(*i),
        _ => Ty::Named(lower.into()),
    }
}

/// A property type that holds no other.
fn plain(t: &str) -> Option<Ty> {
    Some(match t {
        "Byte" | "Int8" => Ty::Fixed(1),
        "Int16" | "UInt16" => Ty::Fixed(2),
        "Int" | "UInt32" | "Float" => Ty::Fixed(4),
        "Int64" | "UInt64" | "Double" => Ty::Fixed(8),
        "Bool" => Ty::Bool,
        "Name" => Ty::Name,
        "Object" | "Interface" | "WeakObject" | "LazyObject" => Ty::Object,
        "SoftObject" | "AssetObject" => Ty::SoftPath,
        "Str" => Ty::Str,
        "Text" => Ty::Text,
        "Delegate" => tuple([Ty::Object, Ty::Name]),
        "MulticastDelegate" => array(tuple([Ty::Object, Ty::Name])),
        "FieldPath" => Ty::FieldPath,
        _ => return None,
    })
}

impl Schema {
    pub(crate) fn new(structs: &Structs, enums: &Enums, scripts: Arc<Scripts>) -> Schema {
        let mut by_name: HashMap<Arc<str>, Option<usize>> = HashMap::with_capacity(structs.len());
        let names: Vec<Arc<str>> = structs.keys().cloned().collect();
        for (i, n) in side_by_side(&names, 1024, |n| n.to_lowercase().into()).into_iter().enumerate() {
            by_name.entry(n).and_modify(|v| *v = None).or_insert(Some(i));
        }
        let fields = |n: &str| named(&by_name, n);
        fn compile(t: &str, fields: &dyn Fn(&str) -> Ty) -> Ty {
            let inner = |t: &str| Arc::new(compile(t, fields));
            if let Some(p) = plain(t) {
                p
            } else if let Some(e) = inside(t, "Enum<") {
                match compile(e.split_once(',').map_or("Byte", |(_, storage)| storage), fields) {
                    Ty::Fixed(n) => Ty::Enum(n),
                    _ => Ty::Other(t.into()),
                }
            } else if let Some(s) = inside(t, "Struct<") {
                custom(s, fields).unwrap_or_else(|| fields(&s.to_lowercase()))
            } else if let Some(a) = inside(t, "Array<") {
                Ty::Array(inner(a))
            } else if let Some(a) = inside(t, "Set<") {
                Ty::Set(inner(a))
            } else if let Some((k, v)) = inside(t, "Map<").and_then(halves) {
                Ty::Map(inner(k), inner(v))
            } else {
                Ty::Other(t.into())
            }
        }
        let all: Vec<_> = structs.values().enumerate().collect();
        let defs = side_by_side(&all.chunks(1024).collect::<Vec<_>>(), 1, |part| {
            // the same few types over and over
            let mut types: HashMap<&str, Ty> = HashMap::new();
            part.iter()
                .map(|(id, (parent, count, props))| {
                    let mut all = vec![None; usize::from(*count)];
                    for (idx, dim, name, t) in props {
                        let t = types.entry(t).or_insert_with(|| compile(t, &fields));
                        for slot in all.iter_mut().skip(usize::from(*idx)).take(usize::from(*dim).max(1)) {
                            *slot = Some((name.clone(), t.clone()));
                        }
                    }
                    Def { id: Some(*id), parent: parent.as_ref().map(|p| Parent { name: p.to_lowercase().into(), package: Arc::default(), namesake: false }), props: all }
                })
                .collect::<Vec<_>>()
        }).into_iter().flatten().collect();
        Schema { defs, names, by_name, enums: enums.keys().map(|e| e.to_lowercase()).collect(), scripts }
    }
}

impl Schema {
    /// How a struct of this name is stored.
    fn strukt(&self, name: &str) -> Ty {
        let fields = |l: &str| named(&self.by_name, l);
        custom(name, &fields).unwrap_or_else(|| fields(&name.to_lowercase()))
    }
}

/// The Blueprint classes and structs that packages declare, for the packages whose objects or subclasses use them.
#[derive(Default)]
pub(crate) struct Declared {
    /// by lowercase name, each with its package
    defs: HashMap<Arc<str>, Vec<(String, Arc<Def>)>>,
    packages: HashSet<String>,
    /// lowercase names of those that UAssetTool may read and we did not
    untold: HashSet<Arc<str>>,
}

impl Declared {
    /// Those of `pkg` as well.
    pub(crate) fn add(&mut self, pkg: &Pkg, schema: &Schema) {
        if !self.packages.insert(pkg.name.to_ascii_lowercase()) {
            return;
        }
        for i in 0..pkg.exports.len() {
            if !matches!(kind_of(pkg, i, schema), Kind::Class | Kind::Struct | Kind::UserStruct) {
                continue;
            }
            // read without the others: what declares a class needs only the engine's own
            let mut w = Walk { b: pkg.exports[i].data, o: 0, pkg, schema, more: self, odd: None, lenient: false, disputed: false, passed: false, blocks: None, marks: None, room: Room::of(pkg, i) };
            let held = w.normal(i, None).and_then(|()| w.structure());
            let key: Arc<str> = pkg.exports[i].name.to_lowercase().into();
            let held = match held {
                Ok(held) => held,
                Err(Stop::Raw(_)) if !pkg.tagged() => continue,
                Err(_) => {
                    self.untold.insert(key);
                    continue;
                }
            };
            if held.unknown_enum {
                continue;
            }
            let parent = (held.parent != Target::None).then(|| {
                let name: Arc<str> = pkg.name_of(held.parent, schema).map_or_else(Arc::default, |p| p.to_lowercase().into());
                Parent { namesake: name == key, name, package: pkg.package_of(held.parent).into() }
            });
            self.defs.entry(key).or_default().push((pkg.name.clone(), Arc::new(Def { id: None, parent, props: held.own() })));
        }
    }
}

// ---- reading an object ----

/// Why UAssetTool leaves a class or struct as the bytes it is.
pub(crate) const NO_ENUM: &str = "an enum the USMAP does not have";
pub(crate) const LONG_ZERO: &str = "a value longer than its type, all of it zero";

/// What reads an object, told by its class as UAssetTool tells it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Normal,
    Class,
    Struct,
    UserStruct,
    Function,
    Enum,
    Table,
    Strings,
    /// read no further than its properties here
    Other,
    /// UAssetTool never reads these
    Skipped,
    /// its class has no known name
    Unknown,
}

pub(crate) fn kind_of(pkg: &Pkg, i: usize, schema: &Schema) -> Kind {
    let Some(class) = pkg.name_of(pkg.exports[i].class, schema) else { return Kind::Unknown };
    match &*class {
        "MovieSceneCompiledData" | "NiagaraComponent" => Kind::Skipped,
        "Enum" | "UserDefinedEnum" => Kind::Enum,
        "Function" => Kind::Function,
        "UserDefinedStruct" => Kind::UserStruct,
        "ScriptStruct" => Kind::Struct,
        "Level" | "MetaData" | "Texture2D" | "LightMapTexture2D" | "ShadowMapTexture2D" | "TextureCube" | "VolumeTexture" | "Texture2DArray" | "TextureRenderTarget2D" | "TextureRenderTargetCube" => Kind::Other,
        c if c.ends_with("DataTable") => Kind::Table,
        c if c.ends_with("StringTable") => Kind::Strings,
        c if c.ends_with("BlueprintGeneratedClass") => Kind::Class,
        c if c.ends_with("Property") => Kind::Other,
        _ => Kind::Normal,
    }
}

/// A variable of a class or struct, or a function's parameter or local.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Member {
    pub(crate) name: String,
    /// its type and everything it is held to, lowercase
    pub(crate) held_to: String,
    pub(crate) flags: u64,
    ty: Ty,
}

/// CPF_Parm, CPF_OutParm, CPF_ReturnParm and CPF_ReferenceParm.
const PARM: u64 = 0x80;
const OUT: u64 = 0x100;
const RETURN: u64 = 0x400;
const REFERENCE: u64 = 0x800_0000;

/// What a class, struct or function declares.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Declares {
    pub(crate) parent: Target,
    pub(crate) members: Vec<Member>,
    /// a member is held to an enum the USMAP does not have
    unknown_enum: bool,
}

impl Declares {
    fn own(&self) -> Vec<Option<(Arc<str>, Ty)>> {
        self.members.iter().map(|m| Some((m.name.as_str().into(), m.ty.clone()))).collect()
    }
    /// A function's parameters as "name: type", with ref, out or return before those that are.
    pub(crate) fn params(&self) -> String {
        let role = |f: u64| match f {
            f if f & RETURN != 0 => "return ",
            f if f & REFERENCE != 0 => "ref ",
            f if f & OUT != 0 => "out ",
            _ => "",
        };
        self.members.iter().filter(|m| m.flags & PARM != 0).map(|m| format!("{}{}: {}", role(m.flags), m.name, m.held_to)).collect::<Vec<_>>().join(", ")
    }
}

/// What an object holds besides its properties.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Holds {
    Nothing,
    Declares(Declares),
    /// a DataTable's row struct and its rows' names
    Rows(Target, Vec<String>),
    /// a StringTable's keys
    Keys(Vec<String>),
}

/// An object read to its end.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Read {
    pub(crate) holds: Holds,
    /// where each of its class's own properties is in its data, by name. Empty: saved as zero
    pub(crate) props: Vec<(Arc<str>, Range<usize>)>,
    /// how many bytes follow what was read: data only its class understands, not looked at
    pub(crate) after: usize,
    /// a set of structs or a map of bytes is in it: read as the engine saves them, which UAssetTool does not
    pub(crate) disputed: bool,
    /// a name or object the package does not have, or a bool that is neither 0 nor 1, is in it, passed over
    pub(crate) passed: bool,
}

impl Read {
    /// The object a property refers to.
    pub(crate) fn object(&self, pkg: &Pkg, export: usize, prop: &str) -> Option<Target> {
        let (_, at) = self.props.iter().find(|(n, _)| n.eq_ignore_ascii_case(prop))?;
        match pkg.exports.get(export)?.data.get(at.clone())? {
            [] => Some(Target::None),
            b => pkg.target(i32::from_le_bytes(b.try_into().ok()?)),
        }
    }
}

struct Walk<'a> {
    b: &'a [u8],
    o: usize,
    pkg: &'a Pkg<'a>,
    schema: &'a Schema,
    more: &'a Declared,
    /// the first value no healthy file has: nothing read after it is trusted
    odd: Option<&'static str>,
    /// a wrong name or bool is passed over, as UAssetTool does
    lenient: bool,
    disputed: bool,
    passed: bool,
    /// the runs of unversioned properties passed, when asked for
    blocks: Option<Vec<Block>>,
    marks: Option<Marks>,
    room: Room,
}

/// What a place in an object's data holds that means something only in its own package, or says where a table's rows are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mark {
    Name,
    Object,
    Str,
    /// how many rows follow
    Count,
    /// a row whole, its name or key first
    Row,
}
pub(crate) type Marks = Vec<(Mark, Range<usize>)>;

/// A run of unversioned properties: its header, and each property that names.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Block {
    /// the USMAP's name of the class or struct. None: a package declares it
    pub(crate) of: Option<Arc<str>>,
    pub(crate) header: Range<usize>,
    pub(crate) items: Vec<Item>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Item {
    /// the native class it comes from, the block's own or the first above a declared one, and its place counted from there
    pub(crate) of: Option<Arc<str>>,
    pub(crate) index: usize,
    pub(crate) name: Arc<str>,
    pub(crate) zero: bool,
    /// a struct, a list of them, or a map to them: the runs inside follow its entries, one each
    pub(crate) even: bool,
    pub(crate) at: Range<usize>,
}

/// Structs inside structs: far deeper than any real one, and far from the end of a thread's stack.
const DEEP: u32 = 48;

pub(crate) type Props = Vec<(Arc<str>, Range<usize>)>;
const KEPT: usize = size_of::<(Arc<str>, Range<usize>)>();

impl<'a> Walk<'a> {
    fn take(&mut self, n: usize) -> Res<&'a [u8]> {
        match self.o.checked_add(n).and_then(|end| Some((self.b.get(self.o..end)?, end))) {
            Some((s, end)) => {
                self.o = end;
                Ok(s)
            }
            None => raw("its data ends early"),
        }
    }
    /// Before `n` bytes are written out of what was read.
    fn spell(&mut self, n: usize) -> Res<()> {
        self.room.take(n).or_else(unsure)
    }
    fn u8(&mut self) -> Res<u8> {
        self.take(1).map(|b| b[0])
    }
    fn u16(&mut self) -> Res<u16> {
        self.take(2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Res<u32> {
        self.take(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn i32(&mut self) -> Res<i32> {
        self.u32().map(u32::cast_signed)
    }
    fn u64(&mut self) -> Res<u64> {
        Ok(u64::from(self.u32()?) | u64::from(self.u32()?) << 32)
    }
    fn odd(&mut self, why: &'static str) {
        self.odd.get_or_insert(why);
    }
    /// As UAssetTool takes it, or odd.
    fn missing(&mut self, why: &'static str) {
        if self.lenient {
            self.passed = true;
        } else {
            self.odd(why);
        }
    }
    /// How many follow. Each takes at least a byte, so more than are left cannot be.
    fn count(&mut self) -> Res<usize> {
        match usize::try_from(self.i32()?) {
            Ok(n) if n <= self.b.len() - self.o => Ok(n),
            _ => raw("a count past its data"),
        }
    }
    fn int_bool(&mut self) -> Res<bool> {
        match self.u32()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => raw("a flag that is neither 0 nor 1"),
        }
    }
    fn name(&mut self) -> Res<(u32, u32)> {
        let (i, n) = (self.u32()?, self.u32()?);
        if i as usize >= self.pkg.names.len() || i32::try_from(n).is_err() {
            self.missing("a name the package does not have");
        }
        self.mark(Mark::Name, self.o - 8);
        Ok((i, n))
    }
    fn mark(&mut self, what: Mark, from: usize) {
        if let Some(m) = &mut self.marks {
            m.push((what, from..self.o));
        }
    }
    fn text_of(&mut self) -> Res<String> {
        let (i, n) = self.name()?;
        let told = if self.lenient { numbered_as_tool(&self.pkg.names, i, n) } else { numbered(&self.pkg.names, i, n) };
        told.map_or_else(|| unsure("a name the package does not have"), Ok)
    }
    fn object(&mut self) -> Res<i32> {
        let i = self.i32()?;
        if self.pkg.target(i).is_none() {
            self.missing("an object the package does not have");
        }
        self.mark(Mark::Object, self.o - 4);
        Ok(i)
    }
    fn target(&mut self) -> Res<Target> {
        let i = self.i32()?;
        self.pkg.target(i).map_or_else(|| unsure("an object the package does not have"), Ok)
    }
    fn string(&mut self) -> Res<(&'a [u8], bool)> {
        let from = self.o;
        let n = self.i32()?;
        let wide = n < 0;
        let step = if wide { 2 } else { 1 };
        let b = self.take((n.unsigned_abs() as usize).saturating_mul(step))?;
        if b.len() >= step && b[b.len() - step..].iter().any(|v| *v != 0) {
            self.odd("a text without its end");
        }
        self.mark(Mark::Str, from);
        Ok((&b[..b.len().saturating_sub(step)], wide))
    }
    fn string_of(&mut self) -> Res<Option<String>> {
        let start = self.o;
        let (b, wide) = self.string()?;
        if self.o == start + 4 {
            return Ok(None);
        }
        let text = if wide {
            String::from_utf16(&b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()).ok()
        } else {
            String::from_utf8(b.to_vec()).ok()
        };
        text.map_or_else(|| unsure("a text in no known encoding"), |t| Ok(Some(t)))
    }

    /// The text types UAssetTool reads. It fails on the others.
    fn text(&mut self, d: u32) -> Res<()> {
        if d > DEEP {
            return unsure("nested too deep");
        }
        self.take(4)?;
        match self.u8()? {
            255 => {
                if self.u32()? == 1 {
                    self.string()?;
                }
            }
            0 => {
                for _ in 0..3 {
                    self.string()?;
                }
            }
            2 => {
                self.text(d + 1)?;
                for _ in 0..self.count()? {
                    self.argument(d + 1)?;
                }
            }
            3 => {
                self.text(d + 1)?;
                for _ in 0..self.count()? {
                    self.string()?;
                    self.argument(d + 1)?;
                }
            }
            4 => {
                self.argument(d + 1)?;
                if self.int_bool()? {
                    self.int_bool()?;
                    self.int_bool()?;
                    self.take(17)?;
                }
                self.string()?;
            }
            10 => {
                self.text(d + 1)?;
                self.take(1)?;
            }
            11 => {
                self.name()?;
                self.string()?;
            }
            t => return raw(format!("a text of type {t}")),
        }
        Ok(())
    }
    fn argument(&mut self, d: u32) -> Res<()> {
        match self.u8()? {
            0 | 1 | 3 => self.take(8).map(|_| ()),
            2 => self.take(4).map(|_| ()),
            4 => self.text(d),
            _ => raw("a text argument of no known type"),
        }
    }

    /// `boxed`: inside an array, a set or a map.
    fn value(&mut self, t: &Ty, boxed: bool, d: u32) -> Res<()> {
        if d > DEEP {
            return unsure("nested too deep");
        }
        match t {
            Ty::Fixed(n) => {
                self.take(*n)?;
            }
            Ty::Bool => {
                if self.u8()? > 1 {
                    self.missing("a bool that is neither 0 nor 1");
                }
            }
            Ty::IntBool => {
                self.int_bool()?;
            }
            Ty::Name => {
                self.name()?;
            }
            Ty::Object => {
                self.object()?;
            }
            Ty::Str => {
                self.string()?;
            }
            Ty::Text => self.text(d)?,
            Ty::SoftPath => {
                self.name()?;
                self.name()?;
                self.string()?;
            }
            Ty::FieldPath => {
                for _ in 0..self.count()? {
                    self.name()?;
                }
                self.object()?;
            }
            Ty::Sized => {
                let n = self.count()?;
                self.take(n)?;
            }
            Ty::Enum(_) if boxed => {
                self.name()?;
            }
            Ty::Enum(n) => {
                self.take(*n)?;
            }
            Ty::Native(i) => {
                let s = self.schema;
                self.fields(&s.defs[*i], d, None)?;
            }
            Ty::Named(_) if self.pkg.tagged() => self.tags(None)?,
            Ty::Named(n) => match self.find(n, &self.pkg.name, false)? {
                Found::Native(def) => self.fields(def, d, None)?,
                Found::Declared(def) => self.fields(&def, d, None)?,
            },
            Ty::Tuple(ts) => {
                for t in ts.iter() {
                    self.value(t, false, d + 1)?;
                }
            }
            Ty::Array(t) => {
                let n = self.count()?;
                self.many(t, n, d)?;
            }
            Ty::Set(t) => {
                for _ in 0..2 {
                    let n = self.count()?;
                    self.disputed |= n > 0 && matches!(**t, Ty::Native(_) | Ty::Named(_) | Ty::Tuple(_));
                    self.many(t, n, d)?;
                }
            }
            Ty::Map(k, v) => {
                let n = self.count()?;
                self.many(k, n, d)?;
                for _ in 0..self.count()? {
                    self.disputed |= matches!(**k, Ty::Fixed(1)) || matches!(**v, Ty::Fixed(1));
                    self.value(k, true, d + 1)?;
                    self.value(v, true, d + 1)?;
                }
            }
            Ty::If(t) => {
                if self.int_bool()? {
                    self.value(t, false, d + 1)?;
                }
            }
            Ty::Font => {
                if self.int_bool()? && self.object()? == 0 {
                    self.string()?;
                    self.take(2)?;
                }
                self.take(4)?;
            }
            Ty::Other(t) => return unsure(format!("{t} is not read here")),
        }
        Ok(())
    }
    fn many(&mut self, t: &Ty, n: usize, d: u32) -> Res<()> {
        if let Ty::Fixed(w) = t {
            return self.take(n.saturating_mul(*w)).map(|_| ());
        }
        for _ in 0..n {
            self.value(t, true, d + 1)?;
        }
        Ok(())
    }

    /// The layout of that class in `package`. A USMAP can hold Blueprint classes by name alone, so a name can mean two.
    fn find(&self, lower: &str, package: &str, namesake: bool) -> Res<Found<'a>> {
        if lower.is_empty() {
            return unsure("a parent class known only by its hash");
        }
        let several = || unsure(format!("more than one class of a name ({lower})"));
        let all = self.more.defs.get(lower).map_or(&[][..], Vec::as_slice);
        let mut here = all.iter().filter(|(p, _)| p.eq_ignore_ascii_case(package)).map(|(_, d)| d);
        if let Some(d) = here.next() {
            return if here.all(|o| o.same(d)) { Ok(Found::Declared(d.clone())) } else { several() };
        }
        match (self.schema.by_name.get(lower), all.first()) {
            (Some(Some(i)), _) => {
                let native = &self.schema.defs[*i];
                // a child of the same name is at hand: the USMAP's is its parent when it is not the child itself
                let one = if namesake { !all.iter().any(|(_, d)| d.same(native)) } else { all.iter().all(|(_, d)| d.same(native)) };
                if one { Ok(Found::Native(native)) } else { several() }
            }
            (None, _) if self.more.untold.contains(lower) => unsure(format!("a class that was not read ({lower})")),
            (None, None) => raw(format!("no layout for {lower}")),
            (None, Some((_, d))) if !namesake && all.iter().all(|(_, o)| o.same(d)) => Ok(Found::Declared(d.clone())),
            _ => several(),
        }
    }

    /// Unversioned properties: which are there, which are zero, then the values.
    fn fields(&mut self, def: &Def, d: u32, mut keep: Option<&mut Props>) -> Res<()> {
        if d > DEEP {
            return unsure("nested too deep");
        }
        if self.pkg.tagged() {
            return self.tags(keep);
        }
        let start = self.o;
        let mut masked = 0usize;
        loop {
            let h = self.u16()?;
            if h & 128 != 0 {
                masked += usize::from(h >> 9);
            }
            if h & 256 != 0 {
                break;
            }
        }
        let frags = &self.b[start..self.o];
        let mask = self.take(match masked {
            0 => 0,
            1..=8 => 1,
            9..=16 => 2,
            n => 4 * n.div_ceil(32),
        })?;
        // where the first native class in the chain begins
        let native = |d: &Def, base: usize| d.id.map(|id| (id, base));
        let mut root = native(def, 0);
        if self.blocks.is_some() {
            self.spell(size_of::<Block>())?;
        }
        let block = self.blocks.as_mut().map(|b| {
            b.push(Block { of: def.id.map(|id| self.schema.names[id].clone()), header: start..self.o, items: Vec::new() });
            b.len() - 1
        });
        // the class whose own properties the index has reached, and where they begin
        let (mut above, mut base) = (None::<Found<'a>>, 0usize);
        let (mut index, mut bit) = (0usize, 0usize);
        for h in frags.chunks_exact(2).map(|h| u16::from_le_bytes([h[0], h[1]])) {
            index += usize::from(h & 127);
            for _ in 0..h >> 9 {
                let mut hops = 0;
                loop {
                    let at: &Def = above.as_ref().map_or(def, |f| f.def());
                    if index - base < at.props.len() {
                        break;
                    }
                    base += at.props.len();
                    hops += 1;
                    let Some(parent) = at.parent.clone().filter(|_| hops < 64) else { return raw("a property its class does not have") };
                    let found = self.find(&parent.name, &parent.package, parent.namesake)?;
                    root = root.or_else(|| native(found.def(), base));
                    above = Some(found);
                }
                let at: &Def = above.as_ref().map_or(def, |f| f.def());
                let Some((name, t)) = &at.props[index - base] else { return raw("a property the USMAP leaves out") };
                index += 1;
                let zero = h & 128 != 0 && {
                    bit += 1;
                    mask[(bit - 1) / 8] >> ((bit - 1) % 8) & 1 != 0
                };
                let from = self.o;
                if !zero {
                    self.value(t, false, d + 1).map_err(|e| match e {
                        Stop::Unsure(w) => Stop::Unsure(format!("{w} ({name})")),
                        e => e,
                    })?;
                }
                self.spell(if block.is_some() { size_of::<Item>() } else { 0 } + if keep.is_some() { KEPT } else { 0 })?;
                if let Some((b, at)) = self.blocks.as_mut().zip(block) {
                    b[at].items.push(Item { of: root.map(|(id, _)| self.schema.names[id].clone()), index: index - 1 - root.map_or(0, |(_, from)| from), name: name.clone(), zero, even: t.even(), at: from..self.o });
                }
                if let Some(k) = keep.as_deref_mut() {
                    k.push((name.clone(), from..self.o));
                }
            }
        }
        Ok(())
    }

    /// Properties with their own names, types and sizes, up to the one named None. Their values are passed over.
    fn tags(&mut self, mut keep: Option<&mut Props>) -> Res<()> {
        loop {
            let name = self.text_of()?;
            if name == "None" {
                return Ok(());
            }
            let kind = self.text_of()?;
            let size = self.count()?;
            // a size that lies leads into the middle of a value
            if !kind.ends_with("Property") {
                return raw(format!("a property of type {kind}"));
            }
            let want = match kind.strip_suffix("Property").filter(|k| *k != "Byte").and_then(plain) {
                Some(Ty::Fixed(n)) => n,
                Some(Ty::Object) => 4,
                Some(Ty::Name) => 8,
                _ => size,
            };
            if size != want {
                // behind its index and the byte that says no id follows
                if size > want && self.b.get(self.o + 4..self.o + 5 + size).is_some_and(|v| v.iter().all(|b| *b == 0)) {
                    return raw(LONG_ZERO);
                }
                return raw(format!("a {kind} of {size} bytes"));
            }
            // its index in a fixed-size array, then what its type is made of
            self.take(4)?;
            self.take(match kind.as_str() {
                "StructProperty" => 24,
                "MapProperty" => 16,
                "ByteProperty" | "EnumProperty" | "ArrayProperty" | "SetProperty" | "OptionalProperty" => 8,
                "BoolProperty" => 1,
                _ => 0,
            })?;
            match self.u8()? {
                0 => {}
                1 => drop(self.take(16)?),
                _ => return raw("a flag that is neither 0 nor 1"),
            }
            let from = self.o;
            self.take(size)?;
            if let Some(k) = keep.as_deref_mut() {
                self.spell(KEPT + name.len())?;
                k.push((name.into(), from..self.o));
            }
        }
    }

    /// The properties of the export's class, then its id.
    fn normal(&mut self, i: usize, keep: Option<&mut Props>) -> Res<()> {
        let e = &self.pkg.exports[i];
        let name = match (e.class, self.pkg.name_of(e.class, self.schema)) {
            (_, Some(n)) => n.to_lowercase(),
            (Target::Package(p, _), None) if self.more.packages.contains(&self.pkg.imported[p].to_ascii_lowercase()) => return unsure("a class known only by its hash"),
            (Target::Script(_), None) => return unsure("a class the game does not have, not looked for"),
            _ => return raw("a class of a package that is not at hand"),
        };
        if self.pkg.tagged() {
            self.tags(keep)?;
        } else {
            match self.find(&name, self.pkg.package_of(e.class), false)? {
                Found::Native(def) => self.fields(def, 0, keep)?,
                Found::Declared(def) => self.fields(&def, 0, keep)?,
            }
        }
        if e.flags & 0x10 == 0 && self.int_bool()? {
            self.take(16)?;
        }
        Ok(())
    }

    /// A class's, struct's or function's own part: its parent, what it declares and its script.
    fn structure(&mut self) -> Res<Declares> {
        let parent = self.target()?;
        for _ in 0..self.count()? {
            self.object()?;
        }
        let n = self.count()?;
        let mut held = Declares { parent, members: Vec::with_capacity(n.min(4096)), unknown_enum: false };
        for _ in 0..n {
            let m = self.member(0, &mut held.unknown_enum)?;
            held.members.push(m);
        }
        self.take(4)?;
        let script = self.count()?;
        self.take(script)?;
        Ok(held)
    }

    fn held(&mut self, to: &mut String) -> Res<Target> {
        let t = self.target()?;
        if t != Target::None {
            let of = self.pkg.identity(t);
            self.spell(of.len())?;
            to.push(' ');
            to.push_str(&of);
        }
        Ok(t)
    }

    fn member(&mut self, d: u32, unknown_enum: &mut bool) -> Res<Member> {
        if d > 8 {
            return unsure("nested too deep");
        }
        let kind = self.text_of()?;
        let name = self.text_of()?;
        self.spell(size_of::<Member>() + name.len())?;
        self.take(4)?;
        // the array size, the element size, then the flags
        if self.u32()? != 1 {
            self.odd("a Blueprint variable of a fixed-size array");
        }
        self.take(4)?;
        let flags = self.u64()?;
        self.take(2)?;
        self.name()?;
        self.take(1)?;
        let mut to = kind.to_ascii_lowercase();
        let known = |s: &Self, t: Target| match t {
            Target::None | Target::Export(_) => Ok(true),
            t => match s.pkg.name_of(t, s.schema) {
                Some(n) => Ok(s.schema.enums.contains(&n.to_lowercase())),
                // a native enum is no class, so its id alone does not name it
                None => unsure("an enum known only by its id"),
            },
        };
        let ty = match kind.as_str() {
            "EnumProperty" => {
                let e = self.held(&mut to)?;
                let of = self.member(d + 1, unknown_enum)?;
                *unknown_enum |= !known(self, e)?;
                match of.ty {
                    Ty::Fixed(n) => Ty::Enum(n),
                    _ => Ty::Other("an enum of no number".into()),
                }
            }
            "ByteProperty" => match self.held(&mut to)? {
                Target::None => Ty::Fixed(1),
                e => {
                    *unknown_enum |= !known(self, e)?;
                    Ty::Enum(1)
                }
            },
            "ArrayProperty" | "SetProperty" | "OptionalProperty" => {
                let of = self.member(d + 1, unknown_enum)?;
                to = format!("{to}<{}>", of.held_to);
                match kind.as_str() {
                    "ArrayProperty" => Ty::Array(Arc::new(of.ty)),
                    "SetProperty" => Ty::Set(Arc::new(of.ty)),
                    _ => Ty::Other(kind.as_str().into()),
                }
            }
            "MapProperty" => {
                let (k, v) = (self.member(d + 1, unknown_enum)?, self.member(d + 1, unknown_enum)?);
                to = format!("{to}<{}, {}>", k.held_to, v.held_to);
                Ty::Map(Arc::new(k.ty), Arc::new(v.ty))
            }
            "StructProperty" => {
                let t = self.held(&mut to)?;
                match self.pkg.name_of(t, self.schema) {
                    Some(n) => self.schema.strukt(&n),
                    None => Ty::Other("a struct known only by its id".into()),
                }
            }
            "BoolProperty" => {
                self.take(6)?;
                Ty::Bool
            }
            "ClassProperty" | "SoftClassProperty" => {
                self.held(&mut to)?;
                self.held(&mut to)?;
                if kind == "ClassProperty" { Ty::Object } else { Ty::SoftPath }
            }
            "ObjectProperty" | "WeakObjectProperty" | "LazyObjectProperty" | "InterfaceProperty" => {
                self.held(&mut to)?;
                Ty::Object
            }
            "SoftObjectProperty" => {
                self.held(&mut to)?;
                Ty::SoftPath
            }
            // what a delegate calls is not part of its type
            "DelegateProperty" => {
                self.object()?;
                tuple([Ty::Object, Ty::Name])
            }
            "MulticastDelegateProperty" | "MulticastInlineDelegateProperty" | "MulticastSparseDelegateProperty" => {
                self.object()?;
                array(tuple([Ty::Object, Ty::Name]))
            }
            k => match k.strip_suffix("Property").and_then(plain) {
                Some(Ty::FieldPath) | None => return unsure(format!("a {k} variable")),
                Some(t) => t,
            },
        };
        Ok(Member { name, held_to: to, flags, ty })
    }

    fn export(&mut self, i: usize, kind: Kind, props: &mut Props) -> Res<Holds> {
        if kind == Kind::Other {
            return unsure("a class not read here");
        }
        self.normal(i, Some(props))?;
        Ok(match kind {
            Kind::Normal => Holds::Nothing,
            Kind::Struct => Holds::Declares(self.structure()?),
            Kind::UserStruct => {
                let held = self.structure()?;
                if held.unknown_enum {
                    return raw(NO_ENUM);
                }
                if self.pkg.exports[i].flags & 0x10 == 0 {
                    self.take(4)?;
                    // its default values, in the layout it declares itself
                    self.fields(&Def { id: None, parent: None, props: held.own() }, 0, None)?;
                }
                Holds::Declares(held)
            }
            Kind::Function => {
                let held = self.structure()?;
                self.take(4)?;
                Holds::Declares(held)
            }
            Kind::Class => {
                let held = self.structure()?;
                for _ in 0..self.count()? {
                    self.name()?;
                    self.object()?;
                }
                self.take(4)?;
                self.object()?;
                self.name()?;
                self.object()?;
                for _ in 0..self.count()? {
                    self.object()?;
                    self.take(8)?;
                }
                self.take(16)?;
                self.object()?;
                if held.unknown_enum {
                    return raw(NO_ENUM);
                }
                Holds::Declares(held)
            }
            Kind::Enum => {
                for _ in 0..self.count()? {
                    self.name()?;
                    self.take(8)?;
                }
                self.take(1)?;
                Holds::Nothing
            }
            Kind::Table => {
                let row = match props.iter().find(|(n, _)| &**n == "RowStruct").map(|(_, at)| &self.b[at.clone()]) {
                    Some(&[a, b, c, d]) => self.pkg.target(i32::from_le_bytes([a, b, c, d])).unwrap_or(Target::None),
                    _ => Target::None,
                };
                let n = self.count()?;
                self.mark(Mark::Count, self.o - 4);
                let mut rows = Vec::with_capacity(n.min(1 << 16));
                if n > 0 {
                    let Some(name) = self.pkg.name_of(row, self.schema).map(|n| n.to_string()) else { return unsure("a row struct without a name") };
                    let t = self.schema.strukt(&name);
                    for _ in 0..n {
                        let from = self.o;
                        let row = self.text_of()?;
                        self.spell(size_of::<String>() + row.len())?;
                        rows.push(row);
                        self.value(&t, false, 1)?;
                        self.mark(Mark::Row, from);
                    }
                }
                Holds::Rows(row, rows)
            }
            Kind::Strings => {
                self.string()?;
                let n = self.count()?;
                self.mark(Mark::Count, self.o - 4);
                let (from, odd, marked) = (self.o, self.odd, self.marks.as_ref().map_or(0, Vec::len));
                // this game saves tags with each text. Only a table that then ends exactly here has them
                let mut keys = self.keys(n, true).ok().filter(|_| self.o == self.b.len());
                if keys.is_none() {
                    (self.o, self.odd) = (from, odd);
                    if let Some(m) = &mut self.marks {
                        m.truncate(marked);
                    }
                    keys = Some(self.keys(n, false)?);
                }
                Holds::Keys(keys.unwrap_or_default())
            }
            Kind::Skipped => return raw("a class UAssetTool leaves alone"),
            Kind::Other | Kind::Unknown => return unsure("a class without a name"),
        })
    }

    fn keys(&mut self, n: usize, tags: bool) -> Res<Vec<String>> {
        let mut keys = Vec::with_capacity(n.min(1 << 16));
        for _ in 0..n {
            let from = self.o;
            let key = self.string_of()?;
            self.spell(key.as_ref().map_or(0, |k| size_of::<String>() + k.len()))?;
            keys.extend(key);
            self.string()?;
            if tags {
                self.value(&array(Ty::Name), false, 1)?;
            }
            self.mark(Mark::Row, from);
        }
        if tags {
            self.value(&array(Ty::Name), false, 1)?;
        }
        Ok(keys)
    }
}

enum Found<'a> {
    Native(&'a Def),
    Declared(Arc<Def>),
}
impl Found<'_> {
    fn def(&self) -> &Def {
        match self {
            Found::Native(d) => d,
            Found::Declared(d) => d,
        }
    }
}

/// A native object's own properties, whatever its class saves after them: where each is, and how many bytes follow.
pub(crate) fn properties(pkg: &Pkg, i: usize, schema: &Schema) -> Result<(Props, usize), Stop> {
    let mut w = Walk { b: pkg.exports[i].data, o: 0, pkg, schema, more: &Declared::default(), odd: None, lenient: false, disputed: false, passed: false, blocks: None, marks: None, room: Room::of(pkg, i) };
    let mut props = Vec::new();
    w.normal(i, Some(&mut props))?;
    match w.odd {
        Some(odd) => unsure(odd),
        None if w.disputed => unsure("read another way by UAssetTool"),
        None => Ok((props, w.b.len() - w.o)),
    }
}

/// What export `i` is, and what it holds when its bytes fit. `more` has the classes of the packages at hand, this one's too.
pub(crate) fn export(pkg: &Pkg, i: usize, schema: &Schema, more: &Declared) -> (Kind, Result<Read, Stop>) {
    read_export(pkg, i, schema, more, false)
}

/// The same with a name or object the package does not have, or a bool that is neither 0 nor 1, taken as UAssetTool takes it: for its answers only.
pub(crate) fn export_as_tool(pkg: &Pkg, i: usize, schema: &Schema, more: &Declared) -> (Kind, Result<Read, Stop>) {
    read_export(pkg, i, schema, more, true)
}

fn read_export(pkg: &Pkg, i: usize, schema: &Schema, more: &Declared, lenient: bool) -> (Kind, Result<Read, Stop>) {
    let kind = kind_of(pkg, i, schema);
    if kind == Kind::Skipped {
        return (kind, raw("a class UAssetTool leaves alone"));
    }
    let w = Walk { b: pkg.exports[i].data, o: 0, pkg, schema, more, odd: None, lenient, disputed: false, passed: false, blocks: None, marks: None, room: Room::of(pkg, i) };
    let (read, ..) = ended(w, i, kind);
    (kind, read)
}

/// The same, with every run of unversioned properties in it, each before those inside it.
pub(crate) fn trace(pkg: &Pkg, i: usize, schema: &Schema, more: &Declared) -> (Kind, Result<Read, Stop>, Vec<Block>) {
    traced(pkg, i, schema, more, Room::of(pkg, i))
}

pub(crate) fn traced(pkg: &Pkg, i: usize, schema: &Schema, more: &Declared, room: Room) -> (Kind, Result<Read, Stop>, Vec<Block>) {
    let kind = kind_of(pkg, i, schema);
    if kind == Kind::Skipped {
        return (kind, raw("a class UAssetTool leaves alone"), Vec::new());
    }
    let w = Walk { b: pkg.exports[i].data, o: 0, pkg, schema, more, odd: None, lenient: false, disputed: false, passed: false, blocks: Some(Vec::new()), marks: None, room };
    let (read, blocks, _) = ended(w, i, kind);
    (kind, read, blocks)
}

/// The same, with every name, object, and text in it, by where it starts.
pub(crate) fn marked(pkg: &Pkg, i: usize, schema: &Schema, more: &Declared) -> Result<(Read, Vec<Block>, Marks), Stop> {
    let kind = kind_of(pkg, i, schema);
    if kind == Kind::Skipped {
        return raw("a class UAssetTool leaves alone");
    }
    let w = Walk { b: pkg.exports[i].data, o: 0, pkg, schema, more, odd: None, lenient: false, disputed: false, passed: false, blocks: Some(Vec::new()), marks: Some(Vec::new()), room: Room::of(pkg, i) };
    let (read, blocks, mut marks) = ended(w, i, kind);
    marks.sort_by_key(|m| m.1.start);
    Ok((read?, blocks, marks))
}

fn ended(mut w: Walk, i: usize, kind: Kind) -> (Result<Read, Stop>, Vec<Block>, Marks) {
    let mut props = Vec::new();
    let read = w.export(i, kind, &mut props);
    let (blocks, marks) = (w.blocks.take().unwrap_or_default(), w.marks.take().unwrap_or_default());
    let read = match (read, w.odd) {
        // UAssetTool takes a wrong name or object as it is and may still reach the end
        (Ok(_), Some(odd)) => unsure(odd),
        (Ok(holds), None) => Ok(Read { holds, props, after: w.b.len() - w.o, disputed: w.disputed, passed: w.passed }),
        // a tagged value's size carries the reader past what UAssetTool may stop at, and the other way round
        (Err(Stop::Raw(e)), _) if w.pkg.tagged() => Err(Stop::Unsure(e)),
        (Err(e), _) => Err(e),
    };
    (read, blocks, marks)
}
