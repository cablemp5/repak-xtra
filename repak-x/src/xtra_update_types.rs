//! The layout step of an update for files made of properties, on the mod's own bytes: only moved headers change, and UAssetTool does what is not sure.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

use crate::xtra_asset_read::{properties, trace, Block, Declared, LONG_ZERO, NO_ENUM, Pkg, Schema, Scripts, Stop, Target};
use crate::xtra_usmap_diff::{and_holders, flat, layout_all, moved_around, moved_between, moved_itself, side_by_side, Enums, Mapping, Structs};
use crate::xtra_zen::Package;

type Res<T> = Result<T, String>;

/// One build's mappings.
pub(crate) struct Layouts {
    pub(crate) build: Option<u64>,
    /// None for one no file has
    map: Option<Mapping>,
    structs: Arc<Structs>,
    enums: Arc<Enums>,
    pub(crate) schema: Schema,
}

impl Layouts {
    pub(crate) fn load(path: &Path, scripts: &Arc<Scripts>) -> Res<Layouts> {
        let map = Mapping::load(path)?;
        let (structs, enums) = layout_all(&map)?;
        Ok(Layouts { build: crate::xtra_niagara::usmap_build(&path.to_string_lossy()), map: Some(map), schema: Schema::new(&structs, &enums, scripts.clone()), structs, enums })
    }

    /// Only what the objects of these packages are made of, which reads far less of the mappings.
    pub(crate) fn of(path: &Path, scripts: &Arc<Scripts>, packages: &[Pkg]) -> Res<Layouts> {
        let map = Mapping::load(path)?;
        let bare = Schema::new(&Structs::new(), &Enums::new(), scripts.clone());
        let used = packages.iter().flat_map(|p| p.imports.iter().chain(p.exports.iter().flat_map(|e| [&e.class, &e.super_struct])).map(move |t| (p, *t)));
        let names: HashSet<String> = used.filter_map(|(p, t)| p.name_of(t, &bare).map(|n| n.into_owned())).collect();
        let (structs, enums) = crate::xtra_usmap_diff::unpacked(&map)?.of(&names.iter().map(String::as_str).chain(crate::xtra_asset_read::UNNAMED).collect::<Vec<_>>())?;
        Ok(Layouts { build: crate::xtra_niagara::usmap_build(&path.to_string_lossy()), schema: Schema::new(&structs, &enums, scripts.clone()), map: Some(map), structs: Arc::new(structs), enums: Arc::new(enums) })
    }

    /// The number an enum stores for the value of this name.
    pub(crate) fn number(&self, of: &str, value: &str) -> Option<u64> {
        self.enums.get(of)?.iter().find(|(_, n)| n.rsplit("::").next() == Some(value)).map(|(v, _)| *v)
    }

    pub(crate) fn flat(&self, name: &str) -> HashMap<u32, (String, String)> {
        flat(&self.structs, name)
    }
    pub(crate) fn total(&self, name: &str) -> u32 {
        total(&self.structs, name)
    }
}

/// A class's properties by index, before and now.
struct Move {
    was: HashMap<u32, (String, String)>,
    now: HashMap<u32, (String, String)>,
    /// where each is now
    to: HashMap<(String, String), u32>,
    total: u32,
}

/// An older build's mappings against today's.
pub(crate) struct Past {
    pub(crate) old: Layouts,
    now: Arc<Layouts>,
    /// structs whose own properties moved, and with them every struct that holds one
    itself: Arc<HashSet<String>>,
    around: Arc<HashSet<String>>,
    /// each map and set by name, and whether one of that name has a struct among `around`
    many: HashMap<String, bool>,
    moves: Mutex<HashMap<Arc<str>, Option<Arc<Move>>>>,
}

impl Past {
    pub(crate) fn new(old: Layouts, now: Arc<Layouts>) -> Past {
        // the list's own reader asks for the same two builds
        let kept = old.map.as_ref().zip(now.map.as_ref()).and_then(|(a, b)| Some((moved_between(a, b).ok()?, moved_around(a, b).ok()?)));
        let (itself, around) = kept.unwrap_or_else(|| {
            let itself = moved_itself(&old.structs, &now.structs);
            let around = and_holders(&itself, &old.structs, &now.structs);
            (Arc::new(itself), Arc::new(around))
        });
        let mut many = HashMap::new();
        let all: Vec<_> = old.structs.values().chain(now.structs.values()).collect();
        for (name, hit) in side_by_side(&all, 1024, |s| {
            s.2.iter()
                .filter(|p| p.3.ends_with('>') && (p.3.contains("Map<") || p.3.contains("Set<")))
                .map(|p| (p.2.to_lowercase(), p.3.split("Struct<").skip(1).filter_map(|s| s.split(['>', ',']).next()).any(|s| around.contains(s))))
                .collect::<Vec<_>>()
        }).into_iter().flatten() {
            *many.entry(name).or_default() |= hit;
        }
        Past { old, now, itself, around, many, moves: Mutex::default() }
    }

    #[cfg(test)]
    pub(crate) fn today(&self) -> &Layouts {
        &self.now
    }

    /// None when only one of the two has it.
    fn of(&self, name: &Arc<str>) -> Option<Arc<Move>> {
        let mut known = self.moves.lock().unwrap_or_else(|e| e.into_inner());
        known.entry(name.clone()).or_insert_with(|| {
            let (a, b) = (&self.old.structs, &self.now.structs);
            (a.contains_key(&**name) && b.contains_key(&**name)).then(|| {
                let (was, now) = (flat(a, name), flat(b, name));
                let to = now.iter().map(|(i, p)| (p.clone(), *i)).collect();
                Arc::new(Move { was, to, total: total(b, name), now })
            })
        }).clone()
    }

    /// Whether every value of the enums in this type still has its name.
    fn enums_kept(&self, t: &str) -> bool {
        t.split("Enum<").skip(1).filter_map(|s| s.split(['>', ',']).next()).all(|e| match (self.old.enums.get(e), self.now.enums.get(e)) {
            (Some(a), Some(b)) => a == b || a.iter().filter(|(_, n)| !n.ends_with("_MAX")).all(|m| b.contains(m)),
            (a, b) => a.is_none() && b.is_none(),
        })
    }
}

/// How many indices a class and its parents take.
fn total(all: &Structs, name: &str) -> u32 {
    let (mut n, mut at) = (0, Some(name));
    for _ in 0..64 {
        let Some((parent, count, _)) = at.and_then(|a| all.get(a)) else { break };
        n += u32::from(*count);
        at = parent.as_deref();
    }
    n
}

/// What the layout step makes of a file.
#[derive(Debug, PartialEq)]
pub(crate) enum Told {
    /// in today's layout, or in one that stores it the same way
    Same,
    /// rewritten, and the build it was made for
    Moved(Vec<u8>, Option<u64>),
    /// in an older layout and not rewritten, so the update stops with this reason
    Failed(String),
    /// in no layout there are mappings of, as far as is read here: UAssetTool may still read it
    Unread,
}

/// What the updater does with a file once its layout is today's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum After {
    /// the mod's own goes in
    Copy,
    /// its colors and parameters go onto the game's copy
    Carry,
    /// its rows go onto the game's table when it is older than that
    Table,
    /// left out when the game rebuilt it since
    Animation,
}

/// `class`: the package's first asset, as the updater names it. `game`: whether the game has a copy.
pub(crate) fn after(rel: &str, class: &str, game: bool) -> After {
    let name = rel.rsplit('/').next().unwrap_or(rel).to_ascii_lowercase();
    match crate::xtra_vfx::kind_of(class) {
        _ if !game => After::Copy,
        "blueprint" | "material_instance" | "maybe" => After::Carry,
        _ if name.starts_with("abp_") || class.to_ascii_lowercase().starts_with("animblueprint") => After::Animation,
        _ if ["DataTable", "CompositeDataTable", "StringTable"].iter().any(|t| class.eq_ignore_ascii_case(t)) => After::Table,
        _ => After::Copy,
    }
}

/// Whether the updater looks into a file at all. One named like a texture or mesh goes in as it is, unless it is of a class it rebuilds or merges (passes() in pipeline.ts). An effect by name has its own steps.
pub(crate) fn asked(rel: &str, class: &str) -> bool {
    let (name, class) = (rel.rsplit('/').next().unwrap_or(rel).to_ascii_lowercase(), class.to_ascii_lowercase());
    !["ns_", "ne_", "t_", "sk_", "sm_"].iter().any(|p| name.starts_with(p)) || class.starts_with("materialinstance") || class.ends_with("blueprintgeneratedclass") || class == "datatable" || class == "stringtable"
}

/// A mod's file as the layout step takes it.
pub(crate) struct File<'a> {
    pub(crate) bytes: &'a [u8],
    pub(crate) pkg: Pkg<'a>,
    /// the native objects it names that the game no longer has
    gone: HashMap<u64, Option<u64>>,
}

impl<'a> File<'a> {
    /// Declines what `pointed` changes: give it those bytes.
    pub(crate) fn new(bytes: &'a [u8], scripts: &Scripts) -> Res<File<'a>> {
        let mut pkg = Pkg::read(bytes).ok_or("a package header of no known shape")?;
        let moved = scripts.moved(&pkg.lost(scripts));
        if moved.values().any(Option::is_some) {
            return Err("a class the game has in another module now".into());
        }
        pkg.point(&moved);
        if pkg.exports.iter().any(|e| matches!(e.super_struct, Target::Gone(_))) {
            return Err("a class whose parent the game no longer has".into());
        }
        Ok(File { bytes, pkg, gone: moved })
    }
}

/// The same package with each native object the game has in another module now named there, as an extract names it. None: it names no such object.
pub(crate) fn pointed(bytes: &[u8], scripts: &Scripts) -> Res<Option<Vec<u8>>> {
    let lost = Pkg::read(bytes).ok_or("a package header of no known shape")?.lost(scripts);
    let moved: HashMap<u64, u64> = scripts.moved(&lost).into_iter().filter_map(|(old, now)| Some((old, now?))).collect();
    if moved.is_empty() {
        return Ok(None);
    }
    let mut p = Package::read(bytes)?;
    // named twice, an extract could count the imports otherwise
    if moved.iter().any(|(old, now)| p.imports.contains(now) || !scripts.moved_by_name(*old, *now)) {
        return Err("a class that is not surely the one in another module".into());
    }
    let exports = p.exports.iter_mut().flat_map(|e| [&mut e.class, &mut e.super_index, &mut e.template]);
    for id in p.imports.iter_mut().chain(exports) {
        *id = *moved.get(id).unwrap_or(id);
    }
    p.write().map(Some)
}

/// The classes the files of one mod declare, read by these mappings.
pub(crate) fn declared(files: &[&File], by: &Layouts) -> Declared {
    let mut more = Declared::default();
    files.iter().for_each(|f| more.add(&f.pkg, &by.schema));
    more
}

/// Whether an object kept as its bytes may have a moved struct among its values. A zero one is not stored.
fn stores_moved(pkg: &Pkg, i: usize, class: &str, by: &Layouts, around: &HashSet<String>) -> bool {
    let Ok((values, _)) = properties(pkg, i, &by.schema) else { return true };
    let types: HashMap<String, String> = by.flat(class).into_values().collect();
    values.iter().filter(|(_, at)| !at.is_empty()).any(|(name, _)| {
        types.get(&**name).is_none_or(|t| t.split("Struct<").skip(1).filter_map(|s| s.split(['>', ',']).next()).any(|s| around.contains(s)))
    })
}

/// Every export's runs of properties, or where these mappings stop reading the file.
fn runs(pkg: &Pkg, by: &Layouts, more: &Declared, itself: &HashSet<String>, around: &HashSet<String>) -> Res<Result<Vec<Vec<Block>>, String>> {
    let mut all = Vec::with_capacity(pkg.exports.len());
    let mut unsure = None;
    for (i, e) in pkg.exports.iter().enumerate() {
        // values that name themselves need no class to be kept
        let hidden = pkg.tagged() && matches!(e.class, Target::Package(..)) && pkg.name_of(e.class, &by.schema).is_none();
        // UAssetTool has no name for a class the game no longer has, and keeps its object as the bytes it is
        if hidden || matches!(e.class, Target::Gone(_)) {
            all.push(Vec::new());
            continue;
        }
        match trace(pkg, i, &by.schema, more) {
            (_, Ok(_), blocks) => all.push(blocks),
            // UAssetTool leaves such a class as its bytes, and values that name themselves are the same by any mappings
            (_, Err(Stop::Unsure(w)), _) if pkg.tagged() && [NO_ENUM, LONG_ZERO].contains(&&*w) => all.push(Vec::new()),
            (_, Err(Stop::Unsure(w)), _) => unsure = unsure.or(Some(w)),
            (_, Err(Stop::Raw(w)), _) => {
                // UAssetTool knows the class of an export by its import, so one the file itself declares has none
                let class = if matches!(e.class, Target::Export(_)) { None } else { pkg.name_of(e.class, &by.schema) };
                match class {
                    // kept as its bytes, which no update changed the meaning of
                    Some(c) if !around.contains(&*c) || !itself.contains(&*c) && matches!(e.class, Target::Script(_)) && !stores_moved(pkg, i, &c, by, around) => all.push(Vec::new()),
                    Some(c) if !itself.contains(&*c) || matches!(e.class, Target::Package(..)) => unsure = unsure.or(Some(format!("{w}, in a moved class or one that holds one"))),
                    c => return Ok(Err(format!("{} ({}): {w}", pkg.path(i), c.as_deref().unwrap_or("a class of a package")))),
                }
            }
        }
    }
    match unsure {
        Some(w) => Err(w),
        None => Ok(Ok(all)),
    }
}

/// The index of each property a header holds.
fn indices(header: &[u8]) -> Vec<usize> {
    let (mut all, mut at) = (Vec::new(), 0);
    for h in header.chunks_exact(2).map(|h| u16::from_le_bytes([h[0], h[1]])) {
        at += usize::from(h & 127);
        all.extend(at..at + usize::from(h >> 9));
        at += usize::from(h >> 9);
        if h & 256 != 0 {
            break;
        }
    }
    all
}

/// The new header of an object of a package's class. Its own properties come first, and its native parent's after them move with the parent.
fn under(b: &Block, data: &[u8], past: &Past) -> Res<Option<Vec<u8>>> {
    let Some(parent) = b.items.iter().find_map(|x| x.of.as_ref()) else { return Ok(None) };
    let m = past.of(parent).ok_or("an object of a package's class whose native parent only one of the mappings has")?;
    if m.was == m.now {
        return Ok(None);
    }
    let at = indices(data.get(b.header.clone()).ok_or("a header past its data")?);
    if at.len() != b.items.len() {
        return Err("a header read two ways".into());
    }
    let (mut marks, mut own) = (Vec::with_capacity(at.len()), 0);
    for (x, &i) in b.items.iter().zip(&at) {
        let to = if x.of.is_some() {
            own = i.checked_sub(x.index).ok_or("a header read two ways")?;
            let was = u32::try_from(x.index).ok().and_then(|i| m.was.get(&i));
            own + *was.and_then(|p| m.to.get(p)).ok_or("a property of a package's class's native parent is gone or changed type")? as usize
        } else {
            i
        };
        marks.push((u32::try_from(to).map_err(|_| "a property index")?, x.zero));
    }
    if marks.windows(2).any(|w| w[0].0 >= w[1].0) {
        return Err("the properties of a package's class's native parent change order".into());
    }
    let same = marks.iter().map(|m| m.0 as usize).eq(at);
    Ok(if same { None } else { Some(crate::xtra_zen::header(&marks, u32::try_from(own).map_err(|_| "a property index")? + m.total)) })
}

/// The new header of each run that gets one.
fn headers(runs: &[Block], data: &[u8], past: &Past) -> Res<Result<Vec<Option<Vec<u8>>>, String>> {
    let mut out = Vec::with_capacity(runs.len());
    for b in runs {
        let top = b.header.start == 0;
        if b.of.is_none() {
            out.push(under(b, data, past)?);
            continue;
        }
        let Some((name, m)) = b.of.as_ref().and_then(|n| Some((n, past.of(n)?))) else {
            out.push(None);
            continue;
        };
        if if top { m.was == m.now } else { !past.itself.contains(&**name) } {
            out.push(None);
            continue;
        }
        let mut marks: Vec<(u32, bool)> = Vec::with_capacity(b.items.len());
        for x in &b.items {
            let i = u32::try_from(x.index).map_err(|_| "a property index")?;
            let why = match m.was.get(&i) {
                None => format!("{name} index {i} is not in the older layout"),
                Some(p) => match m.to.get(p) {
                    Some(to) => {
                        marks.push((*to, x.zero));
                        continue;
                    }
                    None => format!("{name}.{} is gone or changed type", p.0),
                },
            };
            return if top { Ok(Err(why)) } else { Err(format!("{why}, inside another")) };
        }
        if marks.windows(2).any(|w| w[0].0 >= w[1].0) {
            return if top { Ok(Err(format!("{name}: its properties change order"))) } else { Err(format!("{name} inside another changes order")) };
        }
        let same = marks.iter().map(|m| m.0 as usize).eq(b.items.iter().map(|x| x.index));
        out.push(if same { None } else { Some(crate::xtra_zen::header(&marks, m.total)) });
    }
    Ok(Ok(out))
}

/// Whether two readings give the same properties, of the same types, in the same places.
fn alike(was: &[Block], now: &[Block], past: &Past) -> Res<bool> {
    if was.len() != now.len() {
        return Ok(false);
    }
    // where a value starts and ends with every header before it left out
    let ends = |all: &[Block]| {
        let mut sum = 0;
        let before: Vec<(usize, usize)> = all.iter().map(|b| { sum += b.header.len(); (b.header.start, sum) }).collect();
        move |at: usize| at - before.partition_point(|h| h.0 < at).checked_sub(1).map_or(0, |i| before[i].1)
    };
    let (place, placed) = (ends(was), ends(now));
    for (a, b) in was.iter().zip(now) {
        if a.of != b.of && a.header.start == 0 && b.header.start == 0 {
            // the mod's copy of a class in one reading, the mappings' in the other: UAssetTool's two may differ where these agree
            return Err("an object whose class is found in two places".into());
        }
        if a.of != b.of || a.items.len() != b.items.len() {
            return Ok(false);
        }
        for (x, y) in a.items.iter().zip(&b.items) {
            if x.name != y.name || x.zero != y.zero || x.of != y.of || place(x.at.start) != placed(y.at.start) || place(x.at.end) != placed(y.at.end) {
                return Ok(false);
            }
            let Some(of) = &x.of else { continue };
            let m = past.of(of).ok_or("a class only one of the mappings has")?;
            let ty = |all: &HashMap<u32, (String, String)>, i: usize| u32::try_from(i).ok().and_then(|i| all.get(&i).cloned());
            let (p, q) = (ty(&m.was, x.index), ty(&m.now, y.index));
            if p.is_none() || p != q {
                return Ok(false);
            }
            if !p.is_some_and(|(_, t)| past.enums_kept(&t)) {
                return Err(format!("an enum whose values changed, in {of}.{}", x.name));
            }
        }
    }
    Ok(true)
}

/// A file's exports with their new headers.
struct Draft {
    bytes: Vec<u8>,
    runs: Vec<Vec<Block>>,
}

/// Whether a moved struct, or one that holds one, is among these properties. A zero one has no run of its own.
fn holds_moved(runs: &[Block], past: &Past) -> bool {
    let moved = |t: &str| t.strip_prefix("Struct<").and_then(|t| t.strip_suffix('>')).is_some_and(|t| past.around.contains(t));
    runs.iter().any(|b| b.header.start > 0 && b.of.as_ref().is_some_and(|n| past.around.contains(&**n)))
        || runs.iter().flat_map(|b| &b.items).filter(|x| x.zero).any(|x| {
            let m = x.of.as_ref().and_then(|of| past.of(of));
            m.is_some_and(|m| u32::try_from(x.index).ok().and_then(|i| m.was.get(&i)).is_some_and(|p| moved(&p.1)))
        })
}

/// Whether a moved struct is among values that name themselves: its tag is the word StructProperty, a size, an index, and its type's name. A table's rows have no tag, and are of a struct it imports.
fn names_moved(pkg: &Pkg, past: &Past) -> Res<bool> {
    let named = |t: Target| pkg.name_of(t, &past.now.schema);
    if pkg.exports.iter().any(|e| named(e.class).is_some_and(|c| c.ends_with("DataTable"))) && pkg.imports.iter().any(|t| named(*t).is_some_and(|n| past.around.contains(&*n))) {
        return Ok(true);
    }
    let list = |is: &dyn Fn(&str) -> bool| -> HashSet<u32> { (0u32..).zip(&pkg.names).filter(|(_, n)| is(n)).map(|(i, _)| i).collect() };
    let (word, types, many) = (list(&|n| n == "StructProperty"), list(&|n| past.around.contains(n)), list(&|n| n == "MapProperty" || n == "SetProperty"));
    let ours = pkg.imports.iter().any(|t| named(*t).is_some_and(|n| past.around.contains(&*n)));
    let mut moved = false;
    for e in &pkg.exports {
        for o in 0..e.data.len().saturating_sub(23) {
            let is = |at: usize, of: &HashSet<u32>| e.data.get(o + at..o + at + 8).is_some_and(|b| b[4..] == [0; 4] && of.contains(&u32::from_le_bytes([b[0], b[1], b[2], b[3]])));
            if is(0, &many) && (is(16, &word) || is(24, &word)) {
                let name = o.checked_sub(8).and_then(|o| e.data.get(o..o + 4)).and_then(|b| pkg.names.get(u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)).ok_or("a map or a set without a name")?;
                // its tag does not name the struct: UAssetTool asks the mappings, then the package's own variables
                if past.many.get(&name.to_lowercase()).copied().unwrap_or(ours) {
                    return Err("a map or a set with a moved struct among values that name themselves".into());
                }
            }
            moved |= is(0, &word) && is(16, &types);
        }
    }
    Ok(moved)
}

enum First {
    Told(Told),
    Draft(Draft),
}

fn first(f: &File, past: &Past, more: &Declared) -> Res<First> {
    let runs = match runs(&f.pkg, &past.old, more, &past.itself, &past.around)? {
        Ok(r) => r,
        Err(why) => {
            log::debug!("[update types] {} by {:?}: {why}", f.pkg.name, past.old.build);
            #[cfg(test)]
            eprintln!("[update types] {} by {:?}: {why}", f.pkg.name, past.old.build);
            return Ok(First::Told(Told::Unread));
        }
    };
    if f.pkg.tagged() {
        // it reads the same by any mappings, but one holding a moved struct still counts as rewritten
        return Ok(First::Told(if names_moved(&f.pkg, past)? { Told::Moved(f.bytes.to_vec(), past.old.build) } else { Told::Same }));
    }
    let mut new = Vec::with_capacity(runs.len());
    for (r, e) in runs.iter().zip(&f.pkg.exports) {
        match headers(r, e.data, past)? {
            Ok(h) => new.push(h),
            Err(why) => return Ok(First::Told(Told::Failed(why))),
        }
    }
    // UAssetTool writes a new header for every moved struct, even one that comes out the same, and then reads the file back
    if new.iter().flatten().all(Option::is_none) && !runs.iter().any(|r| holds_moved(r, past)) {
        return Ok(First::Told(Told::Same));
    }
    let mut p = Package::read(f.bytes)?;
    if p.exports.len() != runs.len() {
        return Err("exports read two ways".into());
    }
    // UAssetTool's route rounds the largest float on its way through JSON, and then takes the rewrite for one with other values
    if p.exports.iter().any(|e| e.data.windows(4).any(|w| w[..3] == [0xff, 0xff, 0x7f] && w[3] & 0x7f == 0x7f)) {
        return Err("the largest float there is, in a file that is rewritten".into());
    }
    for ((e, r), h) in p.exports.iter_mut().zip(&runs).zip(&new) {
        let (mut out, mut from) = (Vec::with_capacity(e.data.len() + 8), 0);
        for (b, h) in r.iter().zip(h) {
            if let Some(h) = h {
                out.extend(e.data.get(from..b.header.start).ok_or("headers out of order")?);
                out.extend(h);
                from = b.header.end;
            }
        }
        out.extend(e.data.get(from..).ok_or("a header past its data")?);
        e.data = out;
    }
    Ok(First::Draft(Draft { bytes: p.write()?, runs }))
}

/// The classes whose moved layouts were told as UAssetTool tells them (xtra_update_gate.rs). Another is told only while nothing in it moved.
const PROVEN: [&str; 7] = ["AnimMontage", "AnimSequence", "BlueprintGeneratedClass", "MarvelHeroVoiceData", "Material", "MaterialInstanceConstant", "WidgetBlueprintGeneratedClass"];

/// One mod's files together, since they declare classes for each other. `newer`: made since the game's update. `past`: mappings from before the mod, newest first.
pub(crate) fn tell(files: &[File], now: &Layouts, newer: bool, past: &dyn Fn(usize) -> Res<Option<Arc<Past>>>) -> Vec<Res<Told>> {
    let told = if newer { tell_newer(files, now, past) } else { tell_any(files, now, past) };
    told.into_iter().zip(files).map(|(t, f)| match t {
        Ok(Told::Moved(..) | Told::Failed(_)) if !f.pkg.tagged() && !crate::xtra_asset_answers::class(&f.pkg, &now.schema.scripts).is_some_and(|c| PROVEN.contains(&c)) => Err("a moved class no rewrite was compared for".into()),
        t => t,
    }).collect()
}

/// A newer mod's file that reads whole today is in today's layout. Any other is old whatever its date, once older mappings read it.
fn tell_newer(files: &[File], now: &Layouts, past: &dyn Fn(usize) -> Res<Option<Arc<Past>>>) -> Vec<Res<Told>> {
    let last = match past(0).and_then(|p| p.ok_or_else(|| "no older mappings".into())) {
        Ok(p) => p,
        Err(e) => return files.iter().map(|_| Err(e.clone())).collect(),
    };
    let all: Vec<&File> = files.iter().collect();
    let (more, before) = (declared(&all, now), declared(&all, &last.old));
    let mut unread = false;
    let mut told: Vec<Res<Told>> = files.iter().map(|f| {
        let today = match runs(&f.pkg, now, &more, &last.itself, &last.around)? {
            Ok(today) => today,
            Err(_) => { unread = true; return Ok(Told::Unread) }
        };
        // the game's copy may still tell that a material instance is in the older layout
        if f.pkg.exports.iter().any(|e| f.pkg.name_of(e.class, &now.schema).is_some_and(|c| c.starts_with("MaterialInstance"))) {
            if let Ok(was) = runs(&f.pkg, &last.old, &before, &last.itself, &last.around)? {
                if !was.iter().zip(&today).try_fold(true, |all, (a, b)| Ok::<_, String>(all && alike(a, b, &last)?))? {
                    return Err("a material instance that reads whole in two layouts".into());
                }
            }
        }
        Ok(Told::Same)
    }).collect();
    if unread {
        for (t, older) in told.iter_mut().zip(tell_any(files, now, past)) {
            if matches!(t, Ok(Told::Unread)) {
                *t = older.and_then(|o| if matches!(o, Told::Moved(..) | Told::Failed(_)) { Ok(o) } else { Err("a mod newer than the game's update that no mappings read".into()) });
            }
        }
    }
    told
}

fn tell_any(files: &[File], now: &Layouts, past: &dyn Fn(usize) -> Res<Option<Arc<Past>>>) -> Vec<Res<Told>> {
    let mut out: Vec<Option<Res<Told>>> = files.iter().map(|_| None).collect();
    let all: Vec<&File> = files.iter().collect();
    let mut n = 0;
    let mut newest = None;
    loop {
        let left: Vec<usize> = (0..files.len()).filter(|&i| out[i].is_none()).collect();
        if left.is_empty() {
            break;
        }
        let p = match past(n) {
            Ok(Some(p)) => p,
            Ok(None) => break,
            Err(e) => {
                left.iter().for_each(|&i| out[i] = Some(Err(e.clone())));
                break;
            }
        };
        newest.get_or_insert_with(|| p.clone());
        n += 1;
        let more = declared(&all, &p.old);
        let mut drafts = Vec::new();
        for i in left {
            match first(&files[i], &p, &more) {
                Ok(First::Told(Told::Unread)) => {}
                Ok(First::Told(t)) => out[i] = Some(Ok(t)),
                Ok(First::Draft(d)) => drafts.push((i, d)),
                Err(e) => out[i] = Some(Err(e)),
            }
        }
        read_back(drafts, files, &p, &mut out);
    }
    let left: Vec<usize> = (0..files.len()).filter(|&i| out[i].is_none()).collect();
    if !left.is_empty() {
        let more = declared(&all, now);
        for i in left {
            out[i] = Some(match &newest {
                // with no older mappings, reading whole today proves nothing
                None => Err("no older mappings".into()),
                Some(p) => runs(&files[i].pkg, now, &more, &p.itself, &p.around).map(|r| if r.is_ok() { Told::Same } else { Told::Unread }),
            });
        }
    }
    out.into_iter().map(|t| t.unwrap_or_else(|| Err("not told".into()))).collect()
}

/// Each rewrite read with today's mappings beside the others, as the layout step reads its own.
fn read_back(drafts: Vec<(usize, Draft)>, files: &[File], past: &Past, out: &mut [Option<Res<Told>>]) {
    let pkgs: Vec<Option<Pkg>> = drafts.iter().map(|(i, d)| {
        let mut p = Pkg::read(&d.bytes)?;
        p.point(&files[*i].gone);
        Some(p)
    }).collect();
    let mut more = Declared::default();
    pkgs.iter().flatten().for_each(|p| more.add(p, &past.now.schema));
    // UAssetTool reads its rewrites without the mod's other files, and takes an object of a class one of those declares for a lost one
    files.iter().for_each(|f| more.add(&f.pkg, &past.now.schema));
    let told: Vec<Res<Option<&str>>> = drafts.iter().zip(&pkgs).map(|((_, d), p)| {
        let p = p.as_ref().ok_or("a rewrite with no header")?;
        let now = match runs(p, &past.now, &more, &past.itself, &past.around)? {
            Ok(now) => now,
            Err(why) => {
                log::warn!("[update types] {}: {why}", p.name);
                #[cfg(test)]
                eprintln!("[update types] {}: {why}", p.name);
                return Ok(Some("does not read back whole"));
            }
        };
        for (i, (a, b)) in d.runs.iter().zip(&now).enumerate() {
            if !alike(a, b, past)? {
                // UAssetTool may misread an object of a package's class the same way twice, and then keeps the rewrite
                if !matches!(p.exports[i].class, Target::Script(_)) {
                    return Err("an object of a package's class that reads otherwise today".into());
                }
                log::warn!("[update types] {}: {} reads back otherwise", p.name, p.path(i));
                #[cfg(test)]
                eprintln!("[update types] {}: {} reads back otherwise, {:?}", p.name, p.path(i), a.iter().zip(b).find(|(x, y)| x.of != y.of || x.items.len() != y.items.len() || x.items.iter().zip(&y.items).any(|(x, y)| x.name != y.name || x.zero != y.zero || x.of != y.of || x.at.len() != y.at.len())));
                return Ok(Some("reads back with other values"));
            }
        }
        Ok(None)
    }).collect();
    drop(pkgs);
    let more = declared(&files.iter().collect::<Vec<_>>(), &past.now);
    for ((i, d), t) in drafts.into_iter().zip(told) {
        out[i] = Some(t.and_then(|why| match why {
            None => Ok(Told::Moved(d.bytes, past.old.build)),
            // one that reads the same by today's mappings as it is was never in the older layout
            Some(why) => Ok(match runs(&files[i].pkg, &past.now, &more, &past.itself, &past.around)? {
                Ok(now) if d.runs.iter().zip(&now).try_fold(true, |all, (a, b)| Ok::<_, String>(all && alike(a, b, past)?))? => Told::Same,
                _ => Told::Failed(why.into()),
            }),
        }));
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::xtra_asset_answers::tests::{add_child, native, schema, Made};
    use crate::xtra_asset_read::Item;

    type Members<'a> = &'a [(&'a str, &'a str)];

    fn layouts(actor: Members, row: Members, enums: &[(u64, &str)]) -> Layouts {
        built(&[("Actor", actor), ("Row", row)], enums)
    }
    pub(crate) fn built(all: &[(&str, Members)], enums: &[(u64, &str)]) -> Layouts {
        built_with(all, enums, schema().scripts.clone())
    }
    pub(crate) fn built_with(all: &[(&str, Members)], enums: &[(u64, &str)], scripts: Arc<Scripts>) -> Layouts {
        let of = |m: Members| (None, m.len() as u16, m.iter().enumerate().map(|(i, (n, t))| (i as u16, 1, (*n).into(), (*t).into())).collect());
        let structs: Structs = all.iter().map(|(n, m)| ((*n).into(), of(m))).collect();
        let enums: Enums = [("EMode".into(), enums.iter().map(|(v, n)| (*v, (*n).into())).collect())].into();
        Layouts { build: Some(1), map: None, schema: Schema::new(&structs, &enums, scripts), structs: Arc::new(structs), enums: Arc::new(enums) }
    }
    fn plain(actor: Members) -> Layouts { layouts(actor, &[], &[]) }

    #[test]
    fn a_struct_only_the_reader_names_is_among_the_narrowed_layouts() {
        let text = include_str!("xtra_asset_read.rs");
        let asked: HashSet<&str> = text.split("fields(\"").skip(1).filter_map(|t| t.split('"').next()).collect();
        assert_eq!(asked, crate::xtra_asset_read::UNNAMED.into_iter().collect());
    }

    fn file(data: &[u8]) -> Vec<u8> {
        let mut m = Made::new("/Game/A");
        m.add("A", "Actor", None, data.to_vec());
        m.write()
    }

    /// What is told of an Actor saved as `data`, `olds` newest first.
    fn told(data: &[u8], olds: Vec<Layouts>, now: Layouts) -> Res<Told> {
        told_of(&file(data), olds, now)
    }
    fn told_of(bytes: &[u8], olds: Vec<Layouts>, now: Layouts) -> Res<Told> {
        let now = Arc::new(now);
        let pasts: Vec<Arc<Past>> = olds.into_iter().map(|o| Arc::new(Past::new(o, now.clone()))).collect();
        let f = File::new(bytes, &now.schema.scripts).unwrap();
        tell_any(&[f], &now, &|n| Ok(pasts.get(n).cloned())).pop().unwrap()
    }

    const TWO: Members = &[("Life", "Float"), ("Gain", "Float")];
    /// Life 7, Gain 9
    const DATA: [u8; 14] = [0x00, 0x05, 7, 0, 0, 0, 9, 0, 0, 0, 0, 0, 0, 0];

    #[test]
    fn a_moved_class_gets_a_new_header_and_keeps_its_values() {
        let now = || plain(&[("New", "Int"), ("Life", "Float"), ("Gain", "Float")]);
        let mut want = DATA;
        want[0] = 0x01;
        assert_eq!(told(&DATA, vec![plain(TWO)], now()), Ok(Told::Moved(file(&want), Some(1))));
        // Life is zero: only its mark says so, and the mark moves with it
        assert_eq!(told(&[0x80, 0x05, 0x01, 9, 0, 0, 0, 0, 0, 0, 0], vec![plain(TWO)], now()), Ok(Told::Moved(file(&[0x81, 0x05, 0x01, 9, 0, 0, 0, 0, 0, 0, 0]), Some(1))));
    }

    #[test]
    fn a_moved_class_no_rewrite_was_compared_for_is_left_to_uassettool() {
        let ask = |now: Members| {
            let (bytes, now) = (file(&DATA), Arc::new(plain(now)));
            let past = Arc::new(Past::new(plain(TWO), now.clone()));
            tell(&[File::new(&bytes, &now.schema.scripts).unwrap()], &now, false, &|n| Ok((n == 0).then(|| past.clone()))).pop().unwrap()
        };
        assert!(ask(THREE).unwrap_err().starts_with("a moved class no rewrite"));
        assert!(ask(&[("Life", "Float")]).unwrap_err().starts_with("a moved class no rewrite"));
        assert_eq!(ask(TWO), Ok(Told::Same));
    }

    #[test]
    fn a_mod_newer_than_the_update_is_asked_of_todays_layout_first() {
        let ask = |data: &[u8], now: Members| {
            let (bytes, now) = (file(data), Arc::new(plain(now)));
            let past = Arc::new(Past::new(plain(TWO), now.clone()));
            tell(&[File::new(&bytes, &now.schema.scripts).unwrap()], &now, true, &|n| Ok((n == 0).then(|| past.clone()))).pop().unwrap()
        };
        assert_eq!(ask(&DATA, &[("Rank", "Int"), ("Life", "Int"), ("Gain", "Float")]), Ok(Told::Same), "both read it whole, and the mod is newer");
        assert!(ask(&DATA, &[("Life", "Float")]).unwrap_err().starts_with("a moved class no rewrite"), "only the older one reads it");
    }

    #[test]
    fn a_newer_mods_file_only_older_mappings_read_is_rewritten() {
        let ask = |old: Members, now: Members| {
            let (bytes, now) = (file(&DATA), Arc::new(plain(now)));
            let past = Arc::new(Past::new(plain(old), now.clone()));
            tell_newer(&[File::new(&bytes, &now.schema.scripts).unwrap()], &now, &|n| Ok((n == 0).then(|| past.clone()))).pop().unwrap()
        };
        let mut want = DATA;
        want[0] = 0x01;
        assert_eq!(ask(TWO, &[("New", "Array<Int>"), ("Life", "Float"), ("Gain", "Float")]), Ok(Told::Moved(file(&want), Some(1))));
        assert!(ask(&[("Life", "Array<Int>")], &[("Life", "Float")]).unwrap_err().starts_with("a mod newer than"), "none reads it");
    }

    #[test]
    fn a_rewrite_with_the_largest_float_is_left_to_uassettool() {
        let mut data = DATA;
        data[2..6].copy_from_slice(&f32::MIN.to_le_bytes());
        assert!(told(&data, vec![plain(TWO)], plain(THREE)).unwrap_err().starts_with("the largest float"));
        assert_eq!(told(&data, vec![plain(TWO)], plain(TWO)), Ok(Told::Same));
    }

    #[test]
    fn a_class_that_did_not_move_is_left_as_it_is() {
        assert_eq!(told(&DATA, vec![plain(TWO)], plain(TWO)), Ok(Told::Same));
        assert_eq!(told(&DATA, vec![plain(TWO)], plain(&[("Life", "Float"), ("Gain", "Float"), ("New", "Int")])), Ok(Told::Same), "one added at the end moves nothing");
    }

    #[test]
    fn a_property_with_no_place_today_stops_the_update() {
        let why = |now: Members| told(&DATA, vec![plain(TWO)], plain(now));
        assert_eq!(why(&[("Life", "Float")]), Ok(Told::Failed("Actor.Gain is gone or changed type".into())));
        assert_eq!(why(&[("Life", "Float"), ("Gain", "Int")]), Ok(Told::Failed("Actor.Gain is gone or changed type".into())));
        assert_eq!(why(&[("Gain", "Float"), ("Life", "Float")]), Ok(Told::Failed("Actor: its properties change order".into())));
    }

    #[test]
    fn a_moved_struct_inside_an_unmoved_class_gets_its_own_header() {
        let of = |row| layouts(&[("Row", "Struct<Row>")], row, &[]);
        let data = |h: u8| [0x00, 0x03, h, 0x03, 7, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(told(&data(0), vec![of(&[("Life", "Float")])], of(&[("New", "Int"), ("Life", "Float")])), Ok(Told::Moved(file(&data(1)), Some(1))));
        assert!(told(&data(0), vec![of(&[("Life", "Float")])], of(&[("New", "Int")])).is_err(), "a struct's lost property is left to UAssetTool");
    }

    #[test]
    fn a_file_that_holds_a_moved_struct_is_read_back_even_when_no_header_changes() {
        let of = |row| layouts(&[("Row", "Struct<Row>")], row, &[]);
        let (was, now): (Members, Members) = (&[("Life", "Float"), ("Gain", "Int")], &[("Life", "Float"), ("New", "Int"), ("Gain", "Int")]);
        let data = [0x00, 0x03, 0x00, 0x03, 7, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(told(&data, vec![of(was)], of(now)), Ok(Told::Moved(file(&data), Some(1))));
        // zero as a whole: the mark for it is all there is
        let zero = [0x80, 0x03, 0x01, 0, 0, 0, 0];
        assert_eq!(told(&zero, vec![of(was)], of(now)), Ok(Told::Moved(file(&zero), Some(1))));
        assert_eq!(told(&data, vec![of(was)], of(was)), Ok(Told::Same));
    }

    #[test]
    fn a_rewrite_with_an_enum_whose_values_changed_is_not_sure() {
        let was: Members = &[("Mode", "Enum<EMode,Byte>")];
        let now: Members = &[("New", "Int"), ("Mode", "Enum<EMode,Byte>")];
        let data = [0x00, 0x03, 1, 0, 0, 0, 0];
        let tell = |values: &[(u64, &str)]| told(&data, vec![layouts(was, &[], &[(0, "Off"), (1, "On")])], layouts(now, &[], values));
        assert!(matches!(tell(&[(0, "Off"), (1, "On"), (2, "Auto")]), Ok(Told::Moved(..))));
        assert!(tell(&[(0, "Off"), (1, "Auto"), (2, "On")]).unwrap_err().starts_with("an enum whose values changed"));
    }

    #[test]
    fn the_newest_older_layout_that_reads_the_file_is_the_one_it_was_made_for() {
        let now = || plain(&[("New", "Int"), ("Life", "Float"), ("Gain", "Float")]);
        let mut newer = plain(&[("Life", "Double")]);
        newer.build = Some(2);
        assert!(matches!(told(&DATA, vec![newer, plain(TWO)], now()), Ok(Told::Moved(_, Some(1)))));
    }

    /// An Actor saved as `data`, beside an object of a class another package declares.
    fn with_theirs(data: &[u8]) -> Vec<u8> {
        let mut m = Made::new("/Game/A");
        m.add("A", "Actor", None, data.to_vec());
        m.add("B", "Actor", None, vec![0x00, 0x03, 7, 0, 0, 0, 0, 0, 0, 0]);
        let mut p = Package::read(&m.write()).unwrap();
        p.exports[1].class = 2 << 62;
        p.write().unwrap()
    }
    const THEIRS: &str = "SK_Test_Skeleton";
    const THREE: Members = &[("New", "Int"), ("Life", "Float"), ("Gain", "Float")];

    #[test]
    fn an_object_of_another_packages_class_no_mappings_have_keeps_its_bytes() {
        let mut want = DATA;
        want[0] = 0x01;
        assert_eq!(told_of(&with_theirs(&DATA), vec![plain(TWO)], plain(THREE)), Ok(Told::Moved(with_theirs(&want), Some(1))));
    }

    #[test]
    fn an_object_of_another_packages_class_that_reads_otherwise_today_is_not_called_a_failure() {
        let was = || built(&[("Actor", TWO), (THEIRS, &[("Life", "Float")])], &[]);
        assert!(told_of(&with_theirs(&DATA), vec![was()], plain(THREE)).unwrap_err().starts_with("an object of a package's class"));
        assert!(matches!(told_of(&with_theirs(&DATA), vec![was()], built(&[("Actor", THREE), (THEIRS, &[("Life", "Float")])], &[])), Ok(Told::Moved(..))));
    }

    #[test]
    fn an_object_of_a_class_the_game_no_longer_has_keeps_its_bytes() {
        let gone = |data: &[u8], parent: bool| {
            let mut m = Made::new("/Game/A");
            m.add("A", "Actor", None, data.to_vec());
            m.add("B", "Actor", None, vec![9, 9, 9]);
            let mut p = Package::read(&m.write()).unwrap();
            p.exports[1].class = 1 << 62 | 77;
            if parent {
                p.exports[1].super_index = 1 << 62 | 77;
            }
            p.write().unwrap()
        };
        let mut want = DATA;
        want[0] = 0x01;
        assert_eq!(told_of(&gone(&DATA, false), vec![plain(TWO)], plain(TWO)), Ok(Told::Same));
        assert_eq!(told_of(&gone(&DATA, false), vec![plain(TWO)], plain(THREE)), Ok(Told::Moved(gone(&want, false), Some(1))));
        assert!(File::new(&gone(&DATA, true), &plain(TWO).schema.scripts).is_err(), "what a parent declares is not known");
    }

    #[test]
    fn a_set_of_structs_moves_with_what_holds_it() {
        let of = |set: &'static str| layouts(&[("Life", "Float"), ("Rows", set)], &[("Life", "Float")], &[]);
        let data = |h: u8| [h, 0x05, 7, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0x00, 0x03, 7, 0, 0, 0, 0, 0, 0, 0];
        let with = |now: Members<'static>| told(&data(0), vec![of("Set<Struct<Row>>")], layouts(now, &[("Life", "Float")], &[]));
        assert_eq!(with(&[("Life", "Float"), ("Rows", "Set<Struct<Row>>")]), Ok(Told::Same));
        assert!(with(&[("New", "Int"), ("Life", "Float"), ("Rows", "Set<Struct<Row>>")]) == Ok(Told::Moved(file(&data(1)), Some(1))));
    }

    #[test]
    fn an_object_of_a_class_another_file_declares_moves_with_that_classs_parent() {
        let mut m = Made::new("/Game/SK_Test_Skeleton");
        add_child(&mut m, THEIRS, native("Actor"), &[("Mine", "FloatProperty", 0)]);
        let theirs = m.write();
        // Mine, then the Actor's Life
        let ours = |head: &[u8]| {
            let mut m = Made::new("/Game/A");
            m.add("B", "Actor", None, [head, &[7, 0, 0, 0, 9, 0, 0, 0, 0, 0, 0, 0]].concat());
            let mut p = Package::read(&m.write()).unwrap();
            p.exports[0].class = 2 << 62;
            p.write().unwrap()
        };
        let of = |actor| built(&[("Actor", actor), ("BlueprintGeneratedClass", &[])], &[]);
        let now = Arc::new(of(THREE));
        let past = Arc::new(Past::new(of(TWO), now.clone()));
        let old = ours(&[0x00, 0x05]);
        let files = [&old, &theirs].map(|b| File::new(b, &now.schema.scripts).unwrap());
        let told = tell_any(&files, &now, &|n| Ok((n == 0).then(|| past.clone())));
        assert_eq!(told, [Ok(Told::Moved(ours(&[0x00, 0x02, 0x01, 0x03]), Some(1))), Ok(Told::Same)]);
    }

    #[test]
    fn a_number_longer_than_its_type_is_kept_when_all_of_it_is_zero() {
        let of = |last: u8, size: u8| {
            let mut m = Made::new("/Game/A");
            m.add("None", "Actor", None, Vec::new());
            m.add("FloatProperty", "Actor", Some(0), vec![1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            let mut p = Package::read(&m.write()).unwrap();
            p.flags &= !0x2000;
            let b = p.write().unwrap();
            let names = Pkg::read(&b).unwrap().names;
            let name = |n: &str| [names.iter().position(|x| &**x == n).unwrap() as u32, 0].into_iter().flat_map(u32::to_le_bytes).collect::<Vec<u8>>();
            let none = [name("None"), vec![0; 4]].concat();
            p.exports[0].data = [name("FloatProperty"), name("FloatProperty"), vec![size, 0, 0, 0, 0, 0, 0, 0], vec![0; usize::from(size)], vec![last], none.clone()].concat();
            p.exports[1].data = none;
            let b = p.write().unwrap();
            told_of(&b, vec![built(&[("Actor", TWO)], &[])], built(&[("Actor", THREE)], &[]))
        };
        assert_eq!(of(0, 76), Ok(Told::Same));
        assert!(of(1, 76).is_err() && of(0, 2).is_err());
    }

    #[test]
    fn values_that_name_themselves_are_kept_unless_a_moved_struct_may_be_among_them() {
        // no property but the one named None, then no id
        let tagged = |names: &[&str]| {
            let mut m = Made::new("/Game/A");
            m.add("None", "Actor", None, vec![1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            for n in names {
                m.add(n, "Actor", Some(0), vec![1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            }
            let mut p = Package::read(&m.write()).unwrap();
            p.flags &= !0x2000;
            p.write().unwrap()
        };
        let of = |row| built(&[("Actor", TWO), ("Row", row), ("Kept", &[]), ("Other", &[("Rows", "Map<Name,Struct<Row>>"), ("Bits", "Set<Struct<Kept>>")])], &[]);
        let ask = |b: &[u8]| told_of(b, vec![of(&[("Life", "Float")])], of(&[("New", "Int"), ("Life", "Float")]));
        assert_eq!(ask(&tagged(&["B"])), Ok(Told::Same));
        assert_eq!(ask(&tagged(&["Row", "StructProperty"])), Ok(Told::Same), "a name nothing is of");
        let mut p = Package::read(&tagged(&["Row", "StructProperty"])).unwrap();
        // a Row named StructProperty that is empty
        let word = |n: &str| { let b = p.write().unwrap(); Pkg::read(&b).unwrap().names.iter().position(|x| &**x == n).unwrap() as u32 };
        let name = |n: &str| [word(n), 0].into_iter().flat_map(u32::to_le_bytes).collect::<Vec<u8>>();
        let row = [name("StructProperty"), name("StructProperty"), vec![8, 0, 0, 0, 0, 0, 0, 0], name("Row"), vec![0; 17], name("None"), name("None"), vec![0; 4]].concat();
        p.exports[0].data = row;
        let held = p.write().unwrap();
        assert_eq!(ask(&held), Ok(Told::Moved(held.clone(), Some(1))), "UAssetTool writes it anew, with the values it had");
        // a map or a set that is empty
        let of = |named: &str, kind: &str, inner: &[&str]| {
            let mut p = Package::read(&tagged(&["Rows", "Bits", "StructProperty", "MapProperty", "SetProperty", "IntProperty"])).unwrap();
            let names: Vec<String> = Pkg::read(&p.write().unwrap()).unwrap().names.iter().map(|n| n.to_string()).collect();
            let name = |n: &str| [names.iter().position(|x| x == n).unwrap() as u32, 0].into_iter().flat_map(u32::to_le_bytes).collect::<Vec<u8>>();
            p.exports[0].data = [name(named), name(kind), vec![8, 0, 0, 0, 0, 0, 0, 0], inner.iter().flat_map(|n| name(n)).collect(), vec![0; 9], name("None"), vec![0; 4]].concat();
            ask(&p.write().unwrap())
        };
        assert!(of("Rows", "MapProperty", &["IntProperty", "StructProperty"]).unwrap_err().starts_with("a map or a set with a moved struct"));
        assert_eq!(of("Rows", "MapProperty", &["IntProperty", "IntProperty"]), Ok(Told::Same));
        assert_eq!(of("Bits", "SetProperty", &["StructProperty"]), Ok(Told::Same));
    }

    #[test]
    fn a_file_named_like_a_mesh_goes_in_as_it_is_unless_it_is_rebuilt() {
        assert!(!asked("C/SK_1026_Skeleton.uasset", "Skeleton") && !asked("T/t_Body.uasset", "Texture2D"));
        assert!(asked("C/SK_1026.uasset", "MaterialInstanceConstant") && asked("C/SK_1026.uasset", "AnimBlueprintGeneratedClass") && asked("D/T_Rows.uasset", "DataTable"));
        assert!(asked("C/Rig.uasset", "Skeleton") && asked("SK_1026/Rig.uasset", "Skeleton"), "only the file's own name counts");
    }

    #[test]
    fn only_a_file_with_nothing_to_carry_is_copied() {
        let of = |rel, class| after(rel, class, true);
        assert_eq!((of("UI/WBP_Hud.uasset", "WidgetBlueprintGeneratedClass"), of("A/A_Run.uasset", "AnimMontage")), (After::Copy, After::Copy));
        assert_eq!((of("B/BP_X.uasset", "BlueprintGeneratedClass"), of("M/MI_X.uasset", "MaterialInstanceConstant")), (After::Carry, After::Carry));
        assert_eq!((of("A/abp_X.uasset", "Skeleton"), of("A/X.uasset", "AnimBlueprintGeneratedClass")), (After::Animation, After::Animation));
        assert_eq!((of("D/DT.uasset", "DataTable"), of("D/ST.uasset", "stringtable")), (After::Table, After::Table));
        assert_eq!(of("M/MI_X.uasset", "DatasmithAssetUserData"), After::Carry, "an importer's note listed before the material");
        assert_eq!(after("B/BP_X.uasset", "BlueprintGeneratedClass", false), After::Copy, "the game has nothing to carry onto");
    }

    #[test]
    fn an_object_of_a_packages_class_moves_with_its_native_parent() {
        let item = |of: Option<&str>, index, name: &str| Item { of: of.map(Into::into), index, name: name.into(), zero: false, even: false, at: 2..2 };
        // the second of three properties of its own, then the parent's Gain
        let one = Block { of: None, header: 0..4, items: vec![item(None, 1, "Mine"), item(Some("Actor"), 1, "Gain")] };
        let ask = |now: Members| under(&one, &[0x01, 0x02, 0x02, 0x03], &Past::new(plain(TWO), Arc::new(plain(now))));
        assert_eq!(ask(THREE), Ok(Some(vec![0x01, 0x02, 0x03, 0x03])));
        assert_eq!((ask(TWO), ask(&[("Life", "Float"), ("Gain", "Float"), ("New", "Int")])), (Ok(None), Ok(None)));
        assert!(ask(&[("Life", "Float")]).is_err() && ask(&[("Life", "Float"), ("Gain", "Int")]).is_err());
        assert_eq!(under(&Block { of: None, header: 0..2, items: vec![item(None, 0, "Mine")] }, &[0x00, 0x03], &Past::new(plain(TWO), Arc::new(plain(THREE)))), Ok(None), "nothing of the parent's is there");
    }

    #[test]
    fn an_object_whose_class_is_found_in_two_places_is_left_to_uassettool() {
        let block = |of: Option<&str>| Block { of: of.map(Into::into), header: 0..2, items: vec![] };
        let now = Arc::new(plain(THREE));
        let past = Past::new(plain(TWO), now);
        assert!(alike(&[block(None)], &[block(Some("Actor"))], &past).is_err());
        assert_eq!(alike(&[block(None)], &[block(None)], &past), Ok(true));
    }

    #[test]
    fn an_object_of_another_packages_moved_class_that_cannot_be_read_is_not_called_a_failure() {
        let theirs = |m: Members<'static>| built(&[("Actor", TWO), (THEIRS, m)], &[]);
        // a text runs past the end of these bytes
        assert!(told_of(&with_theirs(&DATA), vec![theirs(&[("Life", "Text")])], theirs(&[("New", "Int"), ("Life", "Text")])).unwrap_err().contains("in a moved class"));
    }

    #[test]
    fn an_object_kept_as_its_bytes_is_in_doubt_only_with_a_moved_struct_in_it() {
        let by = layouts(&[("Life", "Float"), ("Row", "Struct<Row>")], &[("Gain", "Float")], &[]);
        let around = HashSet::from(["Actor".to_string(), "Row".to_string()]);
        let doubt = |data: &[u8]| stores_moved(&Pkg::read(&file(data)).unwrap(), 0, "Actor", &by, &around);
        assert!(!doubt(&[0x00, 0x03, 7, 0, 0, 0, 0, 0, 0, 0]), "only its Life");
        assert!(!doubt(&[0x81, 0x03, 0x01, 0, 0, 0, 0]), "a zero Row has no bytes");
        assert!(doubt(&[0x01, 0x03, 0x00, 0x03, 7, 0, 0, 0, 0, 0, 0, 0]), "a Row");
        assert!(doubt(&[0x00, 0x03, 7]), "cut short");
    }

    #[test]
    fn a_file_no_layout_reads_is_unread_and_no_older_layout_proves_nothing() {
        let cut = [0x00, 0x05, 7];
        assert_eq!(told(&cut, vec![plain(TWO)], plain(&[("New", "Int"), ("Life", "Float"), ("Gain", "Float")])), Ok(Told::Unread));
        assert_eq!(told(&DATA, vec![], plain(TWO)), Err("no older mappings".into()));
    }
}
