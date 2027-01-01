//! The Mod Updater's material instances, read from the mods' containers and carried onto the game's in memory. A file not proven here goes to UAssetTool alone.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use rayon::prelude::*;
use serde::Serialize;

use crate::xtra_carry::{Carried, Filter};
use crate::xtra_iostore_read::{aes_key, lookup_key, ContainerFile, Held, Index};
use crate::xtra_mi_read::Schema;
use crate::xtra_native_mod::{carry, count_params, Packages, Paint};
use crate::xtra_native_route::{Effect, Effects};
use crate::xtra_scan_pass::{read_tagged, Named, Tags};
use crate::xtra_unjudged::game_rel;
use crate::xtra_update_file::{finish, Finish};
use crate::xtra_update_types::{after, tell, After, File, Layouts, Past, Told as Layout};
use crate::xtra_usmap_diff::{moved_itself, Mapping, Structs};
use crate::xtra_zen::{cooked, instance, texts, Package, Prop, Props, Val, Values, TAGGED, TEXTS, USER_DATA};
use crate::xtra_zen_write::Scripts;

type Res<T> = Result<T, String>;

const MIC: &str = "MaterialInstanceConstant";
/// the largest package read as a material instance
const MOST: u64 = 1 << 20;
/// Parts of the names of classes some step rebuilds, or that declare what another file is read by.
const REBUILT: [&str; 7] = ["Blueprint", "GeneratedClass", "MaterialInstance", "UserDefined", "Table", "Niagara", "Widget"];

/// Whether every step passes a file of this class on as it is.
fn passed_on(class: &str) -> bool {
    crate::xtra_vfx::kind_of(class) == "other" && !REBUILT.iter().any(|r| class.contains(r))
}
const OVERRIDES: &str = "MaterialInstanceBasePropertyOverrides";

fn ensure(ok: bool, why: &str) -> Res<()> {
    if ok { Ok(()) } else { Err(why.into()) }
}

fn inside<'a>(t: &'a str, pre: &str) -> Option<&'a str> {
    t.strip_prefix(pre)?.strip_suffix('>')
}

/// Where today's mappings put one struct's older properties.
struct Moves {
    /// None: gone, of another type, or named twice
    to: HashMap<u32, Option<u32>>,
    total: u32,
    /// its own layout moved, so the relayout writes it a new header
    moved: bool,
}

/// An older build's mappings against today's.
pub(crate) struct Older {
    build: Option<u64>,
    schema: Schema,
    moves: HashMap<String, Moves>,
}

impl Older {
    fn load(path: &Path, now_structs: &Structs, now: &Schema) -> Res<Older> {
        let (schema, structs) = Schema::with_structs(&Mapping::load(path)?)?;
        let moved = moved_itself(&structs, now_structs);
        Ok(Older { build: crate::xtra_niagara::usmap_build(&path.to_string_lossy()), moves: moves(&schema, now, &moved), schema })
    }
}

#[allow(clippy::cast_possible_truncation)] // a class has far under 4G properties
fn moves(old: &Schema, now: &Schema, moved: &HashSet<String>) -> HashMap<String, Moves> {
    old.types()
        .filter_map(|(ty, fields)| {
            let to = now.fields_of(ty)?;
            let mut at: HashMap<&(&str, &str), Option<u32>> = HashMap::new();
            for (i, p) in to {
                at.entry(p).and_modify(|x| *x = None).or_insert(Some(*i));
            }
            let to_now = fields.iter().map(|(i, p)| (*i, at.get(p).copied().flatten())).collect();
            Some((ty.to_string(), Moves { to: to_now, total: to.len() as u32, moved: moved.contains(ty) }))
        })
        .collect()
}

/// One file's values put in today's layout, and whether the relayout would rewrite them.
struct Relay<'a> {
    old: &'a Older,
    now: &'a Schema,
    relaid: bool,
    /// an enum value today's mappings name another way
    renamed: bool,
}

impl Relay<'_> {
    fn props(&mut self, p: &Props, top: bool) -> Res<Props> {
        let old = self.old;
        let m = old.moves.get(p.ty).ok_or_else(|| format!("{} is not in today's mappings", p.ty))?;
        self.relaid |= !top && m.moved;
        let mut props: Vec<Prop> = Vec::with_capacity(p.props.len());
        for x in &p.props {
            let to = m.to.get(&x.index).copied().flatten().ok_or_else(|| format!("{}.{} is gone or changed type", p.ty, x.name))?;
            ensure(props.last().is_none_or(|l| l.index < to), "properties change order")?;
            self.relaid |= top && to != x.index;
            if let Some(e) = inside(x.t, "Enum<") {
                let v = first(&x.val);
                self.renamed |= member(&old.schema, e, v) != member(self.now, e, v);
            }
            let val = match &x.val {
                Some(Val::Struct(s)) => Some(Val::Struct(self.props(s, false)?)),
                Some(Val::Array(items)) => {
                    let mut out = Vec::with_capacity(items.len());
                    for i in items {
                        out.push(if let Val::Struct(s) = i { Val::Struct(self.props(s, false)?) } else { i.clone() });
                    }
                    Some(Val::Array(out))
                }
                v => v.clone(),
            };
            props.push(Prop { index: to, name: x.name, t: x.t, val });
        }
        Ok(Props { ty: p.ty, total: m.total, props })
    }
}

/// a one-byte value, zero when the header marks it so
fn first(v: &Option<Val>) -> u64 {
    match v {
        Some(Val::Raw(b)) => b.first().copied().map_or(0, u64::from),
        _ => 0,
    }
}

fn member<'a>(s: &'a Schema, e: &str, v: u64) -> Option<&'a str> {
    s.enum_members(e)?.iter().rfind(|(x, _)| *x == v).map(|(_, n)| &**n)
}

/// What xtra_mi_read takes of a reading, so a file read whole here is one it reads whole.
fn plausible(p: &Package, ps: &Props, s: &Schema) -> Res<()> {
    let object = |b: &[u8]| -> Res<()> {
        let v = i64::from(i32::from_le_bytes(b.try_into().map_err(|_| "an index")?));
        ensure(v >= -i64::try_from(p.imports.len()).unwrap_or(0) && v <= i64::try_from(p.exports.len()).unwrap_or(0), "an object index")
    };
    let floats = |b: &[u8]| ensure(b.chunks_exact(4).all(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]).is_finite()), "a float that is not finite");
    for x in &ps.props {
        let checked = match (x.t, &x.val) {
            ("Bool" | "Int" | "Float" | "Object" | "Struct<Guid>" | "Struct<LinearColor>", None) | ("Int" | "UInt32" | "Struct<Guid>" | crate::xtra_zen::NANITE, Some(Val::Raw(_))) => Ok(()),
            ("Bool", Some(Val::Raw(_))) => ensure(first(&x.val) <= 1, "a bool"),
            ("Float" | "Struct<LinearColor>", Some(Val::Raw(b))) => floats(b),
            ("Object", Some(Val::Raw(b))) => object(b),
            ("Name", Some(Val::Raw(b))) => ensure(b.as_slice().try_into().ok().and_then(|w| p.name_of(u64::from_le_bytes(w))).is_some(), "a name"),
            (TEXTS, Some(Val::Raw(b))) if ps.ty == USER_DATA => texts(p, b).map(|_| ()),
            ("Array<Object>", Some(Val::Array(items))) => items.iter().try_for_each(|i| if let Val::Raw(b) = i { object(b) } else { Err("an object".into()) }),
            (t, _) if t.starts_with("Enum<") && !t.contains(',') => ensure(inside(t, "Enum<").and_then(|e| member(s, e, first(&x.val))).is_some(), "an enum value without a member"),
            (t, Some(Val::Struct(inner))) if t.starts_with("Struct<") => plausible(p, inner, s),
            (t, Some(Val::Array(items))) if t.starts_with("Array<Struct<") => items.iter().try_for_each(|i| if let Val::Struct(inner) = i { plausible(p, inner, s) } else { Err("a struct".into()) }),
            (t, _) => Err(format!("{t} is not read here")),
        };
        checked.map_err(|e| format!("{e} in {}.{}", ps.ty, x.name))?;
    }
    Ok(())
}

/// Whether a number here is a negative zero. A color's parts do not count: they are stored whole either way.
fn signed_zero(ps: &Props) -> bool {
    fn of(v: &Val, t: &str) -> bool {
        match v {
            Val::Raw(b) => t == "Float" && b[..] == (-0.0f32).to_le_bytes(),
            Val::Struct(s) => signed_zero(s),
            Val::Array(items) => items.iter().any(|i| of(i, inside(t, "Array<").unwrap_or_default())),
        }
    }
    ps.props.iter().any(|x| x.val.as_ref().is_some_and(|v| of(v, &x.t)))
}

fn read_whole(p: &Package, s: &Schema, scripts: &Scripts) -> Res<Vec<Values>> {
    cooked(p.flags)?;
    p.exports
        .iter()
        .zip(instance(p, scripts)?.1)
        .map(|(e, class)| {
            ensure(e.flags & 0x10 == 0, "a class default object")?;
            let v = Values::read(&e.data, class, s)?;
            // every object ends its values with whether a GUID follows
            ensure(matches!(v.rest.get(..4), Some([0 | 1, 0, 0, 0])), NO_OBJECT)?;
            ensure(v.rest[0] == 0, "an object GUID")?;
            plausible(p, &v.props, s)?;
            Ok(v)
        })
        .collect()
}

/// How a file made before the game's last update stands in today's layout.
#[derive(Debug, PartialEq)]
enum Settled {
    Same,
    /// its bytes in today's layout, and the build it was in
    Moved(Vec<u8>, Option<u64>),
    /// none of the mappings asked can hold it
    Unread,
}

const NO_OBJECT: &str = "an end no object has";

/// A property past the end of its class, a list longer than the bytes left, or an end no object has, which no reader takes. Anything else this reader refuses may still read whole in the tool.
fn misfit(e: &str) -> bool {
    let what = e.split(" in ").next().unwrap_or(e);
    what == "count" || what == NO_OBJECT || what.split_once(" index ").is_some_and(|(ty, i)| !ty.contains(' ') && i.parse::<u32>().is_ok())
}

/// The newest mappings that hold the file tell its layout. With `all` asked and none holding it, it is in today's.
fn settle_older(p: &Package, olders: &[Arc<Older>], all: bool, now: &Schema, scripts: &Scripts) -> Res<Settled> {
    for old in olders {
        match read_whole(p, &old.schema, scripts) {
            Ok(values) => return relay(p, values, old, now, scripts),
            Err(e) if misfit(&e) => {}
            Err(e) => return Err(format!("with the older mappings, {e}")),
        }
    }
    if !all {
        return Ok(Settled::Unread);
    }
    read_whole(p, now, scripts).map(|_| Settled::Same)
}

fn relay(p: &Package, values: Vec<Values>, old: &Older, now: &Schema, scripts: &Scripts) -> Res<Settled> {
    let mut r = Relay { old, now, relaid: false, renamed: false };
    let relayed = values.into_iter().map(|v| Ok(Values { props: r.props(&v.props, true)?, rest: v.rest })).collect::<Res<Vec<_>>>()?;
    ensure(!r.renamed, "an enum value today's mappings name another way")?;
    if !r.relaid {
        return Ok(Settled::Same);
    }
    // the updater rewrites a relaid number that is zero as one only marked so
    ensure(!relayed.iter().any(|v| signed_zero(&v.props)), "a negative zero in a file to relay")?;
    let mut out = p.clone();
    out.exports.iter_mut().zip(&relayed).for_each(|(e, v)| e.data = v.write());
    ensure(read_whole(&out, now, scripts)? == relayed, "the rewrite reads back with other values")?;
    out.write().map(|b| Settled::Moved(b, old.build))
}

/// Every struct type these values hold.
fn struct_types<'a>(tags: &'a Tags, out: &mut HashSet<&'a str>) {
    for (_, _, v) in tags {
        let items = if let Named::List(items) = v { items.as_slice() } else { std::slice::from_ref(v) };
        for v in items {
            if let Named::Struct(ty, inner) = v {
                out.insert(ty);
                struct_types(inner, out);
            }
        }
    }
}

/// A file whose values name themselves reads the same by any mappings. The relayout still counts one holding a struct an update moved.
fn settle_tagged(p: &Package, old: Option<&Older>, scripts: &Scripts) -> Res<Settled> {
    let mut relaid = false;
    for (e, class) in p.exports.iter().zip(instance(p, scripts)?.1) {
        ensure(e.flags & 0x10 == 0, "a class default object")?;
        if class == USER_DATA {
            ensure(old.is_some_and(|o| o.moves.get(USER_DATA).is_some_and(|m| !m.moved)), "an importer's note beside values that name themselves")?;
            continue;
        }
        let tags = read_tagged(&e.data, &p.names.names)?;
        let mut types = HashSet::new();
        struct_types(&tags, &mut types);
        if let Some(old) = old {
            for ty in types {
                relaid |= old.moves.get(ty).ok_or("a struct today's mappings lack")?.moved;
            }
        }
    }
    Ok(match old {
        Some(old) if relaid => Settled::Moved(p.write()?, old.build),
        _ => Settled::Same,
    })
}

fn overrides(values: &[Values]) -> Option<Vec<(&'static str, Option<Val>)>> {
    fn find(p: &Props) -> Option<&Props> {
        if p.ty == OVERRIDES {
            return Some(p);
        }
        p.props.iter().find_map(|x| match &x.val {
            Some(Val::Struct(s)) => find(s),
            Some(Val::Array(a)) => a.iter().find_map(|i| if let Val::Struct(s) = i { find(s) } else { None }),
            _ => None,
        })
    }
    // a value the header marks zero is the same value as one stored as zero
    let plain = |v: &Option<Val>| v.clone().filter(|v| !matches!(v, Val::Raw(b) if b.iter().all(|x| *x == 0)));
    Some(values.iter().find_map(|v| find(&v.props))?.props.iter().map(|x| (x.name, plain(&x.val))).collect())
}

/// A file dated after the game's last update that today's mappings read as `values`. It is in an older layout only when the reading with the older mappings has the game's overrides and today's has not. Unread: only those can tell.
fn settle_newer(p: &Package, values: &[Values], now: &Schema, game: Option<&Package>, list_complete: bool, olders: Option<&[Arc<Older>]>, scripts: &Scripts) -> Res<Settled> {
    let Some(mine) = overrides(values) else { return Ok(Settled::Same) };
    let Some(game) = game else { return ensure(list_complete, "a game list with a gap").map(|()| Settled::Same) };
    let theirs = overrides(&read_whole(game, now, scripts)?);
    if theirs.as_ref().is_none_or(|t| *t == mine) {
        return Ok(Settled::Same);
    }
    let Some(olders) = olders else { return Ok(Settled::Unread) };
    let old = olders.first().ok_or("no older mappings")?;
    match read_whole(p, &old.schema, scripts) {
        Ok(then) if overrides(&then) == theirs => relay(p, then, old, now, scripts),
        Err(e) if !misfit(&e) => Err(format!("with the older mappings, {e}")),
        _ => Ok(Settled::Same),
    }
}

/// One material instance or Blueprint the tool need not see: what the route learns of it, and its package.
#[derive(Debug)]
pub(crate) struct Taken {
    /// its path in the container
    pub(crate) rel: String,
    pub(crate) class: String,
    pub(crate) relaid: bool,
    /// the build it was relaid from
    old: Option<u64>,
    pub(crate) params: usize,
    paint: Vec<Paint>,
    /// None when the game has no copy, so the mod's own file goes in
    pub(crate) carried: Option<Carried>,
    /// the game's package with the mod's edits when `written`, else the mod's own in today's layout
    pub(crate) bytes: Vec<u8>,
    pub(crate) written: bool,
}

/// A file no step reads or changes, by its name and class (passes() in pipeline.ts).
fn passes(raw: &str, class: &str) -> bool {
    let class = class.to_ascii_lowercase();
    by_name(raw) && !class.starts_with("materialinstance") && !class.ends_with("blueprintgeneratedclass") && class != "datatable" && class != "stringtable"
}

fn by_name(raw: &str) -> bool {
    let name = raw.rsplit('/').next().unwrap_or(raw).to_ascii_uppercase();
    ["T_", "SK_", "SM_"].iter().any(|p| name.starts_with(p))
}

/// Whether a file goes in as it is by its name, whichever of its assets the updater names it by. A mesh lists its parts first.
fn goes_in(raw: &str, p: &Package, scripts: &Scripts) -> bool {
    let roots: Vec<_> = p.exports.iter().filter(|e| e.outer == u64::MAX).collect();
    // a class the game dropped is none of those the updater rebuilds
    !roots.is_empty() && roots.iter().all(|e| scripts.get(&e.class).map_or(e.class >> 62 == 1 && by_name(raw), |c| passes(raw, &c.0)))
}

/// A path the engine may hand to the pack: game or plugin content as the tool's extract writes it.
fn content(raw: &str) -> bool {
    let plugin = || raw.strip_prefix("Marvel/Plugins/").and_then(|r| r.split_once('/')).is_some_and(|(_, r)| r.starts_with("Content/"));
    (raw.starts_with("Marvel/Content/") || raw.starts_with("Content/") || plugin()) && raw.ends_with(".uasset") && raw.is_ascii() && crate::xtra_extract::safe_entry(raw)
}

/// A path in a mod's own folder that holds a Content folder: no mount, so the pack keeps the path as it is.
fn own_folder(raw: &str) -> bool {
    raw.split_once('/').is_some_and(|(own, r)| !["marvel", "engine", "game"].contains(&own.to_ascii_lowercase().as_str()) && r.starts_with("Content/")) && raw.ends_with(".uasset") && raw.is_ascii() && crate::xtra_extract::safe_entry(raw)
}

/// A name the updater treats as a Niagara file (NIAGARA_BY_NAME in pipeline.ts).
fn is_effect(raw: &str) -> bool {
    let name = raw.rsplit('/').next().unwrap_or(raw).to_ascii_lowercase();
    ["ns_", "ne_", "curveatlas_"].iter().any(|p| name.starts_with(p))
}

/// A plugin's package a mod lists under Content/ alone, so the path no longer tells the plugin.
fn lost_its_mount(raw: &str, own: &str) -> bool {
    let rest = raw.strip_prefix("Content/").and_then(|r| r.strip_suffix(".uasset"));
    let named = own.strip_prefix('/').and_then(|n| n.split_once('/')).filter(|(mount, _)| !["game", "engine", "script"].contains(&mount.to_ascii_lowercase().as_str()));
    rest.zip(named).is_some_and(|(rest, (_, name))| rest.eq_ignore_ascii_case(name))
}

/// The game's copy of a package whose path does not tell its plugin, by its id. The name in it must be the same one.
fn game_named(stock: &Index, own: &str, key: &[u8; 32]) -> Res<Option<Vec<u8>>> {
    let id = crate::xtra_container_write::chunk_id(crate::xtra_container_write::package_id(own), crate::xtra_container_write::PACKAGE_DATA);
    if !stock.containers().iter().any(|c| c.entry_of(&id).is_some()) { return Ok(None) }
    let game = stock.chunk(&id, key).ok_or("the game's copy could not be read")?;
    ensure(Package::read(&game)?.own_name().is_some_and(|n| n.eq_ignore_ascii_case(own)), "a game package of another name")?;
    Ok(Some(game))
}

/// The mod's own package of this name, by its id as the tool looks it up: a mod can list its files under a shorter root.
fn own_package(c: &crate::xtra_iostore_read::Container, name: &str, key: &[u8; 32]) -> Option<Vec<u8>> {
    c.read_chunk(&crate::xtra_container_write::chunk_id(crate::xtra_container_write::package_id(name), crate::xtra_container_write::PACKAGE_DATA), key)
}

/// A package made anew is packed without the data a container keeps beside it.
fn no_bulk(c: &crate::xtra_iostore_read::Container, id: u64) -> Res<()> {
    ensure((2..=5).all(|k| c.entry_of(&crate::xtra_container_write::chunk_id(id, k)).is_none()), "bulk data")
}

/// Whether the relayout keeps such a file as it is: it rewrites only what moved. `moved`: each struct that did, and all that hold one.
fn stays(p: &Package, classes: &[String], scripts: &Scripts, moved: &HashSet<String>) -> Res<()> {
    ensure(!classes.iter().any(|c| moved.contains(c)), "a class a game update changed")?;
    // a value can hold a struct no class tells of, named by an import
    ensure(!p.imports.iter().filter_map(|i| scripts.get(i)).any(|s| moved.contains(&s.0)), "a struct a game update changed")?;
    if p.flags == TAGGED {
        // UAssetTool takes the struct type of a map or a set from the mappings, not from a file whose values name themselves
        let named = |n: &str| p.names.names.iter().any(|x| x.text == n);
        ensure(!named("MapProperty") && !named("SetProperty"), "a map or a set beside values that name themselves")?;
        ensure(!p.names.names.iter().any(|n| moved.contains(&n.text)), "a struct a game update changed")?;
    }
    Ok(())
}


/// The class the updater names a file by, and every class in it the game has, for a file no step rebuilds.
fn plain(p: &Package, scripts: &Scripts, effect: bool) -> Res<(String, bool, Vec<String>)> {
    // no layout is asked about a file named like an effect
    let niagara = |class: &str| effect && class.starts_with("Niagara");
    let (mut first, mut animation, mut classes) = (None, false, Vec::new());
    for e in &p.exports {
        // a class a package defines has a layout no mappings tell
        ensure(e.class >> 62 == 1, "a class a package defines")?;
        // one the game dropped is in no mappings, so no update moved it and UAssetTool keeps its bytes. It cannot name the file by one
        let Some((class, _)) = scripts.get(&e.class) else {
            ensure(first.is_some() && !effect, "unresolved class")?;
            continue;
        };
        ensure(niagara(class) || passed_on(class), &format!("a class not proven here, {class}"))?;
        animation |= e.outer == u64::MAX && class.starts_with("Anim");
        first.get_or_insert_with(|| class.clone());
        classes.push(class.clone());
    }
    classes.sort_unstable();
    classes.dedup();
    let told = (first.ok_or("no exports")?, animation, classes);
    if p.flags != TAGGED {
        cooked(p.flags)?;
    }
    Ok(told)
}

/// The class UAssetTool names a file by: that of the first export whose class another package has. None: known only by its id.
fn detected(f: &File, schema: &crate::xtra_asset_read::Schema, packs: &Packages<'_>) -> Res<String> {
    use crate::xtra_asset_read::Target;
    let at = f.pkg.exports.iter().position(|e| !matches!(e.class, Target::Export(_))).ok_or("no class of another package")?;
    if let Target::Package(..) = f.pkg.exports[at].class {
        let p = Package::read(f.bytes)?;
        return packs.class_name(&p, p.exports.get(at).ok_or("an export")?.class);
    }
    f.pkg.name_of(f.pkg.exports[at].class, schema).map(|c| c.into_owned()).ok_or_else(|| "a class known only by its id".into())
}

/// The `files` (imports, own name, whether it declares a class) the tool needs beside it to read the ones left to it.
fn needed(files: &[(Vec<String>, String, bool)], left: impl IntoIterator<Item = Vec<String>>) -> HashSet<usize> {
    let at: HashMap<&str, usize> = files.iter().enumerate().filter(|(_, f)| f.2).map(|(i, f)| (f.1.as_str(), i)).collect();
    let (mut out, mut ask): (HashSet<usize>, Vec<Vec<String>>) = (HashSet::new(), left.into_iter().collect());
    while let Some(imports) = ask.pop() {
        for i in imports.iter().filter_map(|n| at.get(n.to_ascii_lowercase().as_str())) {
            if out.insert(*i) {
                ask.push(files[*i].0.clone());
            }
        }
    }
    out
}

/// A file its classes alone do not settle, answered by its layout and then the step for its class.
struct Settles {
    class: String,
    /// the build it was relaid from, when it was
    relaid: Option<Option<u64>>,
    done: Finish,
}

/// What is asked about a file that is no material instance.
enum Ask {
    /// its class: no layout or later step changes it
    Keep(String),
    /// its layout, told beside the mod's other files, and why its classes alone do not
    Layout(String),
    No(String),
}

/// A kept file the update changes: its rewritten or merged package, if it has one.
#[derive(Debug)]
pub(crate) struct Remade {
    rel: String,
    relaid: bool,
    bytes: Option<Vec<u8>>,
    /// a merged table's values carried, rows added, references left as the game's, and values left out
    table: Option<[usize; 4]>,
}

/// A mod's old Niagara files, every one of them told: its package and edits, or why it is left out.
pub(crate) struct EffectsOut {
    old_build: Option<u64>,
    files: Vec<(String, Res<(Vec<u8>, usize)>)>,
}

/// A mod's Niagara files as told without the tool.
enum Told {
    Old(EffectsOut),
    /// none of them is old, by date or by layout
    Current,
    None,
}

/// Mappings are a system's own when they read every emitter in it.
fn reads_whole(told: Res<(usize, Vec<usize>)>) -> Res<()> {
    ensure(told?.1.is_empty(), "a Niagara emitter no mappings asked read")
}

pub(crate) struct ModOut {
    pub(crate) taken: Vec<Taken>,
    /// files that go into the update as the mod has them
    pub(crate) kept: Vec<String>,
    /// the same, by path and class: files whose names do not say so
    pub(crate) plain: Vec<(String, String)>,
    /// those of `plain` whose layout or rows changed
    pub(crate) remade: Vec<Remade>,
    /// each file in an older layout that cannot be rewritten, which stops the update
    pub(crate) stops: Vec<(String, String)>,
    /// each file left to the tool, and why
    pub(crate) rest: Vec<(String, String)>,
    pub(crate) old_build: Option<u64>,
    pub(crate) effects: Option<EffectsOut>,
    /// every Niagara file is in today's layout
    pub(crate) current: bool,
}

/// The mappings from before a mod made at this time, newest first, by number. None past the last.
type OlderPath = dyn Fn(u64, usize) -> Res<Option<PathBuf>> + Send + Sync;

/// the date that asks for the newest mappings before today's, whatever the mod's own
const NEWEST: u64 = u64::MAX;

/// A mapping-dependent refusal leaves the files for the rebuild to try older mappings.
fn effects_are_final(told: &[Effect]) -> Res<()> {
    ensure(!told.is_empty() && told.iter().all(|e| !matches!(e, Effect::Refused { try_older: true, .. })), "Niagara files may use older mappings")
}

/// The bytes every mod being read at once may hold together.
struct Room {
    most: u64,
    used: Mutex<u64>,
    freed: Condvar,
}

struct Reserved<'a>(&'a Room, u64);

impl Room {
    fn of(most: u64) -> Room {
        Room { most, used: Mutex::default(), freed: Condvar::new() }
    }

    /// Waits until these sizes fit beside what the others hold. An error when they never would.
    fn reserve(&self, sizes: impl IntoIterator<Item = Option<u64>>) -> Res<Reserved<'_>> {
        let need = self.most - crate::xtra_container_write::held(self.most, sizes)?;
        let mut used = self.freed.wait_while(locked(&self.used), |used| *used + need > self.most).unwrap_or_else(|e| e.into_inner());
        *used += need;
        Ok(Reserved(self, need))
    }
}

impl Drop for Reserved<'_> {
    fn drop(&mut self) {
        *locked(&self.0.used) -= self.1;
        self.0.freed.notify_all();
    }
}

/// What every mod of a list reads: the game's index, today's mappings, and each game package an import names, once.
pub(crate) struct Shared {
    key: [u8; 32],
    paks: PathBuf,
    stock: Arc<Index>,
    /// the game's files stay open while a list is read
    _open: Held,
    map: Mapping,
    now: Schema,
    /// today's structs behind `now`
    structs: Structs,
    scripts: Scripts,
    updated: u64,
    filter: Filter,
    older_path: Box<OlderPath>,
    older: Mutex<HashMap<PathBuf, Arc<OnceLock<Res<Arc<Older>>>>>>,
    named: Mutex<HashMap<String, Res<Option<Arc<Package>>>>>,
    /// the game's list when it has every container, asked once: the files stay open
    list: OnceLock<Option<Arc<crate::xtra_broken::GameAssets>>>,
    /// what moved since these mappings, or lately for a mod newer than the game's update
    moved: Mutex<HashMap<Option<PathBuf>, Arc<OnceLock<Res<Arc<HashSet<String>>>>>>>,
    usmap: PathBuf,
    effects: OnceLock<Res<(Effects, Option<u64>)>>,
    systems: OnceLock<Res<crate::xtra_native_route::Systems>>,
    /// today's mappings and the older ones as the reader of every class takes them
    layouts: OnceLock<Res<Arc<Layouts>>>,
    natives: OnceLock<Res<Arc<crate::xtra_asset_read::Scripts>>>,
    past: Mutex<HashMap<PathBuf, Arc<OnceLock<Res<Arc<Past>>>>>>,
    settling: Room,
}

impl Shared {
    fn list(&self) -> Option<&crate::xtra_broken::GameAssets> {
        self.list.get_or_init(|| crate::xtra_vfx::whole_list(&self.paks)).as_deref()
    }

    fn stale(&self, files: &[String], made: u64) -> Res<HashSet<String>> {
        Ok(crate::xtra_vfx::stale_in(self.list(), files, made)?.into_iter().collect())
    }

    fn layouts(&self) -> Res<&Arc<Layouts>> {
        self.layouts.get_or_init(|| {
            Layouts::load(&self.usmap, self.natives()?).map(Arc::new)
        }).as_ref().map_err(String::clone)
    }

    fn natives(&self) -> Res<&Arc<crate::xtra_asset_read::Scripts>> {
        self.natives.get_or_init(|| crate::xtra_native_route::natives(&self.paks, &self.key)).as_ref().map_err(String::clone)
    }

    fn past(&self, made: u64, n: usize) -> Res<Option<Arc<Past>>> {
        let Some(path) = (self.older_path)(made, n)? else { return Ok(None) };
        let now = self.layouts()?;
        let slot = locked(&self.past).entry(path.clone()).or_default().clone();
        slot.get_or_init(|| Ok(Arc::new(Past::new(Layouts::load(&path, &now.schema.scripts)?, now.clone())))).clone().map(Some)
    }

    /// The files of one mod by their layouts and the step for their class, by entry. `files`: each with whether its answer may be taken, `left`: what the tool reads anyway.
    fn settle(&self, made: u64, files: &[(&ContainerFile, bool)], c: &crate::xtra_iostore_read::Container, left: &[&ContainerFile], packs: &Packages<'_>) -> Res<HashMap<u32, Res<Settles>>> {
        let _room = self.settling.reserve(files.iter().map(|(f, _)| c.entry_len(f.entry)))?;
        let now = self.layouts()?;
        let read = |f: &ContainerFile| c.read_entry(f.entry, &self.key).ok_or_else(|| "a package that does not read".to_string());
        // each with whether it had to be named anew
        let bytes: Vec<Res<(Vec<u8>, bool)>> = timed("reading the files to settle", || files.par_iter().map(|(f, _)| {
            let b = read(f)?;
            Ok(match crate::xtra_update_types::pointed(&b, &now.schema.scripts)? { Some(b) => (b, true), None => (b, false) })
        }).collect());
        // told together, the ones not taken too: files declare classes for each other
        let parsed: Vec<Res<(File, bool)>> = bytes.par_iter().map(|b| b.as_ref().map_err(String::clone).and_then(|(b, anew)| Ok((File::new(b, &now.schema.scripts)?, *anew)))).collect();
        let (mut at, mut asked, mut out) = (Vec::new(), Vec::new(), HashMap::new());
        for ((f, may), p) in files.iter().zip(parsed) {
            match p {
                Ok((p, anew)) => { at.push((*f, *may, anew)); asked.push(p) }
                Err(e) => { out.insert(f.entry, Err(e)); }
            }
        }
        let told = timed("the layouts", || tell(&asked, now, made >= self.updated, &|n| self.past(made, n)));
        let rels: Vec<String> = at.iter().filter(|a| a.1).map(|a| a.0.raw.clone()).collect();
        let old = timed("the game's dates of them", || self.stale(&rels, made))?;
        let done: Vec<Res<Settles>> = timed("their steps", || at.par_iter().zip(&asked).zip(told).map(|(((file, may, anew), f), told)| {
            ensure(*may, "not asked")?;
            let told = told?;
            let class = detected(f, &now.schema, packs)?;
            ensure(!matches!(crate::xtra_vfx::kind_of(&class), "material_instance" | "maybe"), "a material's class")?;
            let relaid = if let Layout::Moved(_, build) = &told { Some(*build) } else { None };
            let home = game_rel(&file.raw);
            let has = self.stock.has(&home);
            ensure(has || self.list().is_some(), "a game list with a gap")?;
            let old = old.contains(&file.raw);
            // only these steps read the game's copy
            let game = match after(&file.raw, &class, has) {
                After::Carry => Some(self.stock.package(&home, &self.key).ok_or("the game's copy could not be read")?),
                After::Table if old => Some(self.stock.package(&home, &self.key).ok_or("the game's copy could not be read")?),
                _ => has.then(Vec::new),
            };
            let mut done = finish(&file.raw, &class, f.bytes, told, game.as_deref(), old, now, &self.filter)?;
            if let Finish::Own { bytes, extra } = &mut done {
                // left as it is, it would go in with the names the game no longer knows
                if *anew && bytes.is_none() {
                    *bytes = Some(f.bytes.to_vec());
                }
                if !extra.is_empty() {
                    *extra = packs.in_order(&Package::read(f.bytes)?, || Ok(&now.schema.scripts), std::mem::take(extra))?;
                }
            }
            // the pack writes these without the data beside them
            if crate::xtra_vfx::kind_of(&class) == "blueprint" || matches!(done, Finish::Table(_) | Finish::Own { bytes: Some(_), .. }) {
                let id = c.chunk_id(file.entry).and_then(|id| id[..8].try_into().ok()).map(u64::from_le_bytes).ok_or("a chunk with no id")?;
                no_bulk(c, id)?;
            }
            Ok(Settles { class, relaid, done })
        }).collect());
        // one whose package does not read here is not known to need nothing
        let mut rest: Vec<Vec<String>> = Vec::new();
        for f in left.iter().copied().chain(files.iter().map(|f| f.0).filter(|f| out.contains_key(&f.entry))) {
            rest.push(crate::xtra_asset_read::Pkg::head(&read(f)?).ok_or("a package header of no known shape")?.imported);
        }
        rest.extend(asked.iter().zip(&done).filter(|(_, d)| d.is_err()).map(|(f, _)| f.pkg.imported.clone()));
        let declares = |f: &File| f.pkg.exports.iter().any(|e| f.pkg.name_of(e.class, &now.schema).is_none_or(|c| REBUILT.iter().any(|r| c.contains(r)) || c.ends_with("Struct") || c.ends_with("Enum")));
        let of: Vec<_> = asked.iter().zip(&done).map(|(f, d)| (f.pkg.imported.clone(), f.pkg.name.to_ascii_lowercase(), d.is_ok() && declares(f))).collect();
        let kept = needed(&of, rest);
        for (i, ((file, ..), d)) in at.into_iter().zip(done).enumerate() {
            out.insert(file.entry, d.and_then(|d| if kept.contains(&i) { Err("a class another file the tool reads needs".into()) } else { Ok(d) }));
        }
        Ok(out)
    }

    pub(crate) fn new(paks: &Path, usmap: &Path, filter: Filter, older_path: Box<OlderPath>) -> Res<Shared> {
        let key = aes_key();
        // every mod asks for the game's list right after its mappings
        let game = paks.to_path_buf();
        std::thread::spawn(move || crate::xtra_broken::asset_list_complete(&game));
        let map = timed("today's mappings", || Mapping::load(usmap))?;
        let (stock, now, scripts) = std::thread::scope(|s| {
            let now = s.spawn(|| timed("today's layouts", || Schema::with_structs(&map)));
            let scripts = s.spawn(|| timed("the game's classes", || crate::xtra_native_route::classes(paks, &key)));
            (timed("the game's containers", || Index::stock(paks, &key)), now.join(), scripts.join())
        });
        let (stock, (now, structs)) = (stock?, now.map_err(|_| "today's mappings")??);
        let scripts = scripts.ok().flatten().ok_or("the game's script classes")?;
        let updated = timed("the game's dates", || crate::xtra_broken::game_containers(paks).iter().map(|c| c.2).max().unwrap_or(0));
        Ok(Shared {
            _open: Held::new(stock.clone()),
            stock, now, structs, map, scripts, updated,
            paks: paks.into(),
            key,
            filter,
            older_path,
            older: Mutex::default(),
            named: Mutex::default(),
            moved: Mutex::default(),
            usmap: usmap.into(),
            effects: OnceLock::new(),
            systems: OnceLock::new(),
            layouts: OnceLock::new(),
            natives: OnceLock::new(),
            list: OnceLock::new(),
            past: Mutex::default(),
            settling: Room::of(crate::xtra_container_write::MOST_HELD),
        })
    }

    /// Files dated newer than the game's update can still be in an older layout: every system the game has too is read to tell.
    fn old_effects(&self, files: &[ContainerFile], rels: &[String], c: &crate::xtra_iostore_read::Container) -> Res<bool> {
        ensure(crate::xtra_niagara::usmap_matches(&self.usmap.to_string_lossy(), &self.paks), "mappings older than the game")?;
        ensure(self.list().is_some(), "a game list with a gap")?;
        let probes: HashSet<String> = crate::xtra_niagara::probe_files(&self.paks, rels).into_iter().collect();
        let asked: Vec<&ContainerFile> = files.iter().filter(|f| probes.contains(&f.raw)).collect();
        ensure(asked.len() == probes.len(), "a path listed twice")?;
        if asked.is_empty() {
            return Ok(false);
        }
        use crate::xtra_native_route::Systems;
        let systems = self.systems.get_or_init(|| Systems::read(&self.usmap)).as_ref().map_err(String::clone)?;
        let read = |f: &ContainerFile| c.read_entry(f.entry, &self.key).ok_or("a package that does not read");
        let told: Vec<(&&ContainerFile, Res<()>)> = asked.par_iter().map(|f| Ok((f, reads_whole(systems.raw(&read(f)?, &self.scripts))))).collect::<Res<_>>()?;
        let odd: Vec<_> = told.into_iter().filter_map(|(f, t)| Some((f, t.err()?))).collect();
        let Some((_, why)) = odd.first() else { return Ok(false) };
        // one today's mappings do not read is old only when older ones read it whole, and today's the game's own copy
        let before = Systems::read(&(self.older_path)(NEWEST, 0)?.ok_or("no older mappings")?)?;
        let old = |f: &ContainerFile| -> Res<()> {
            reads_whole(before.raw(&read(f)?, &self.scripts))?;
            reads_whole(systems.raw(&self.stock.package(&game_rel(&f.raw), &self.key).ok_or("the game's copy could not be read")?, &self.scripts))
        };
        ensure(odd.par_iter().any(|(f, _)| old(f).is_ok()), why)?;
        Ok(true)
    }

    fn effects_of(&self) -> Res<&(Effects, Option<u64>)> {
        self.effects.get_or_init(|| {
            let path = (self.older_path)(NEWEST, 0)?.ok_or("no older mappings")?;
            Ok((timed("both mappings' effects", || Effects::load(&path, &self.usmap))?, crate::xtra_niagara::usmap_build(&path.to_string_lossy())))
        }).as_ref().map_err(String::clone)
    }

    /// The mod's Niagara files from before the game's update, or why the tool rebuilds them.
    fn effects(&self, made: u64, files: &[ContainerFile], c: &crate::xtra_iostore_read::Container) -> Res<Told> {
        let rels: Vec<String> = files.iter().filter(|f| is_effect(&f.raw)).map(|f| f.raw.clone()).collect();
        if rels.is_empty() {
            return Ok(Told::None);
        }
        let mut old = self.stale(&rels, made)?;
        if old.is_empty() {
            if !self.old_effects(files, &rels, c)? {
                return Ok(Told::Current);
            }
            // one in an older layout says the mod is that old, so each the game has too is rebuilt
            old = crate::xtra_broken::rewritten_since(&self.paks, &rels, 0).ok_or("no game list")?.into_iter().collect();
        }
        ensure(crate::xtra_broken::changed_since_usmap(&self.paks, &self.usmap.to_string_lossy(), &rels).is_some_and(|l| l.is_empty()), "mappings older than the game's Niagara files")?;
        let (told, build) = self.effects_of()?;
        let mut files: Vec<&ContainerFile> = files.iter().filter(|f| old.contains(&f.raw)).collect();
        files.sort_by(|a, b| a.raw.cmp(&b.raw));
        let told: Vec<Effect> = files.par_iter().map(|f| {
            ensure(content(&f.raw), "a path outside the game's content")?;
            let m = c.read_entry(f.entry, &self.key).ok_or("a package that does not read")?;
            ensure(Package::read(&m)?.own_name().is_some_and(|n| lookup_key(&n) == lookup_key(&game_rel(&f.raw))), "a package named unlike its path")?;
            let g = self.stock.package(&game_rel(&f.raw), &self.key).ok_or("the game's copy could not be read")?;
            let id = c.chunk_id(f.entry).and_then(|id| id[..8].try_into().ok()).map(u64::from_le_bytes).ok_or("a chunk with no id")?;
            no_bulk(c, id)?;
            let atlas = crate::xtra_niagara::is_atlas(&f.raw);
            if !atlas && Package::read(&m)?.flags == TAGGED {
                return crate::xtra_update_effect::refused(&m, &g, self.layouts()?).map(|why| Effect::Refused { why, try_older: false });
            }
            told.tell(atlas, &m, &g, &self.scripts)
        }).collect::<Res<_>>()?;
        effects_are_final(&told)?;
        let files = files.iter().zip(told).map(|(f, e)| (f.raw.clone(), match e {
            Effect::Refused { why, .. } => Err(why),
            Effect::Atlas { bytes, edits } => Ok((bytes, edits)),
        })).collect();
        Ok(Told::Old(EffectsOut { old_build: *build, files }))
    }

    fn older(&self, made: u64, n: usize) -> Res<Option<Arc<Older>>> {
        let Some(path) = (self.older_path)(made, n)? else { return Ok(None) };
        // the list is free while one loads, so mods from other builds load theirs beside it
        let slot = locked(&self.older).entry(path.clone()).or_default().clone();
        slot.get_or_init(|| Older::load(&path, &self.structs, &self.now).map(Arc::new)).clone().map(Some)
    }

    /// Every struct and class the relayout knows as moved when it first reads a mod of this date: it asks the newest older mappings, or only today's for a newer mod.
    fn moved_since(&self, made: u64) -> Res<Arc<HashSet<String>>> {
        let from = if made < self.updated { Some((self.older_path)(made, 0)?.ok_or("no older mappings")?) } else { None };
        let slot = locked(&self.moved).entry(from.clone()).or_default().clone();
        slot.get_or_init(|| {
            use crate::xtra_usmap_diff::{moved_around, moved_lately};
            let mut all = moved_lately();
            if let Some(path) = &from {
                all.extend(moved_around(&Mapping::load(path)?, &self.map)?.iter().cloned());
            }
            // a package keeps a name's number apart from its text
            let bare: Vec<String> = all.iter().filter_map(|n| n.rsplit_once('_')).filter(|(_, n)| n.bytes().all(|b| b.is_ascii_digit())).map(|(b, _)| b.to_string()).collect();
            all.extend(bare);
            Ok(Arc::new(all))
        }).clone()
    }

    /// a game package an import names, without its data
    fn game_named(&self, path: &str) -> Res<Option<Arc<Package>>> {
        if let Some(p) = self.named.lock().unwrap_or_else(|e| e.into_inner()).get(path) {
            return p.clone();
        }
        let p = if self.stock.has(path) {
            let bytes = self.stock.package(path, &self.key).ok_or_else(|| format!("{path} could not be read"));
            bytes.and_then(|b| Package::read(&b)).map(|p| Some(Arc::new(p.header_only())))
        } else {
            Ok(None)
        };
        self.named.lock().unwrap_or_else(|e| e.into_inner()).insert(path.into(), p.clone());
        p
    }

    /// A mod's packages: the material instances proven here, and the rest by path.
    pub(crate) fn read_mod(&self, source: &Path, stop: &AtomicBool) -> Res<ModOut> {
        let index = Arc::new(Index::open([source], &self.key)?.with_tables()?);
        let _open = Held::new(index.clone());
        let c = index.containers().first().ok_or("no container")?;
        // without its library in the mod, a listed shader map is the game's own, which the pack has never listed
        let library = (0u32..).map_while(|i| c.chunk_id(i)).any(|id| crate::xtra_container_write::SHADERS.contains(&id[11]));
        let mapped = if library { crate::xtra_container_write::shader_mapped(c, &self.key)? } else { HashSet::new() };
        let package = |raw: &str| raw.rsplit_once('.').is_some_and(|(_, x)| x.eq_ignore_ascii_case("uasset") || x.eq_ignore_ascii_case("umap"));
        // a mod can list plugin content by its mount alone, which the tool's extract and pack spell in full
        let files: Vec<ContainerFile> = c.files().ok_or("no file list")?.into_iter().filter(|f| package(&f.raw)).map(|f| ContainerFile { raw: crate::xtra_unjudged::written_rel(&f.raw), ..f }).collect();
        // one with no path is not in the list, so the tool must see the whole mod to keep it
        let packages = (0u32..).map_while(|i| c.chunk_id(i)).filter(|id| id[11] == crate::xtra_container_write::PACKAGE_DATA).count();
        ensure(packages == files.len(), "a package with no path")?;
        let mut listed: HashMap<String, usize> = HashMap::new();
        files.iter().for_each(|f| *listed.entry(lookup_key(&game_rel(&f.raw))).or_default() += 1);
        let written = std::fs::metadata(source).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
        let made = crate::xtra_stamp::made(source, written);
        // asked before the files are read side by side, since finding it may wait on a download
        let newest = if made < self.updated { Some(timed("the older mappings", || self.older(made, 0)).and_then(|o| Ok(vec![o.ok_or("no older mappings")?]))) } else { None };
        let complete = timed("the game's file list", || self.list().is_some());
        let find = |p: &str| own_package(c, p, &self.key);
        let game = |p: &str| self.game_named(p);
        let packs = Packages::over(&find, &game, &self.scripts);
        let kept = |f: &ContainerFile| -> Option<()> {
            let bytes = (content(&f.raw) && listed.get(&lookup_key(&game_rel(&f.raw))) == Some(&1) && passes(&f.raw, "Texture")).then(|| c.read_entry(f.entry, &self.key))??;
            let id = u64::from_le_bytes(c.chunk_id(f.entry)?[..8].try_into().ok()?);
            let p = Package::read_any(&bytes).ok()?;
            let own = p.own_name()?;
            (goes_in(&f.raw, &p, &self.scripts) && !mapped.contains(&id) && crate::xtra_container_write::package_id(&own) == id && lookup_key(&own) == lookup_key(&game_rel(&f.raw))).then_some(())
        };
        let own: HashSet<u32> = files.par_iter().filter(|f| kept(f).is_some()).map(|f| f.entry).collect();
        let (own, files): (Vec<_>, Vec<_>) = files.into_iter().partition(|f| own.contains(&f.entry));
        // None: only mappings older than the newest can tell it
        let one = |f: &ContainerFile, older: Option<&Res<Vec<Arc<Older>>>>, all: bool| -> Res<Option<Taken>> {
            ensure(!stop.load(Ordering::Relaxed), "stopped")?;
            ensure(content(&f.raw), "a path outside the game's content")?;
            let home = game_rel(&f.raw);
            let at = lookup_key(&home);
            ensure(listed.get(&at) == Some(&1), "a path listed twice")?;
            // a mesh or a texture is not read whole to learn it is no material
            ensure(c.entry_len(f.entry).is_some_and(|n| n <= MOST), "not a material instance")?;
            let bytes = c.read_entry(f.entry, &self.key).ok_or("a package that does not read")?;
            // told by the classes first: a blueprint or a mesh is not taken apart to learn it
            let classes = crate::xtra_native_route::class_ids(&bytes).ok_or("a package header")?;
            ensure(classes.iter().all(|id| self.scripts.get(id).is_some_and(|c| c.0 == MIC || c.0 == USER_DATA)), "not a material instance")?;
            let p = Package::read(&bytes)?;
            let own = p.own_name().ok_or("a package with no name")?;
            let lost = lookup_key(&own) != at;
            ensure(!lost || lost_its_mount(&f.raw, &own) && !self.stock.has(&home), "a package named unlike its path")?;
            let id = crate::xtra_container_write::package_id(&own);
            ensure(c.chunk_id(f.entry) == Some(crate::xtra_container_write::chunk_id(id, crate::xtra_container_write::PACKAGE_DATA)), "a package named unlike its path")?;
            ensure(!mapped.contains(&id), "a package with its own shaders")?;
            ensure(p.bulk == 0u64.to_le_bytes(), "bulk data")?;
            no_bulk(c, id)?;
            let game = if lost { game_named(&self.stock, &own, &self.key)? }
                else if self.stock.has(&home) { Some(self.stock.package(&home, &self.key).ok_or("the game's copy could not be read")?) } else { None };
            ensure(game.is_some() || complete, "a game list with a gap")?;
            let mut parsed = None;
            let settled = if p.flags == TAGGED {
                let old = older.map(|o| o.as_ref().map_err(String::clone)?.first().cloned().ok_or_else(|| "no older mappings".to_string())).transpose()?;
                // the relayout asks a newer file by the game's copy only with older mappings to read it
                ensure(old.is_some() || game.is_none() || (self.older_path)(made, 0)?.is_some(), "no older mappings")?;
                settle_tagged(&p, old.as_deref(), &self.scripts)?
            } else {
                let olders = older.map(|o| o.as_ref().map(Vec::as_slice).map_err(String::clone)).transpose()?;
                let today = if made < self.updated { None } else { Some(read_whole(&p, &self.now, &self.scripts)) };
                match (today, olders) {
                    (Some(Ok(values)), _) => {
                        parsed = game.as_deref().map(Package::read).transpose()?;
                        settle_newer(&p, &values, &self.now, parsed.as_ref(), complete, olders, &self.scripts)?
                    }
                    // an old mod packed or installed again has a new date and its old layout
                    (Some(Err(e)), _) if !misfit(&e) => return Err(e),
                    (_, Some(olders)) => settle_older(&p, olders, all, &self.now, &self.scripts)?,
                    (_, None) => Settled::Unread,
                }
            };
            let (moved, old, mine, p) = match settled {
                Settled::Same => (false, None, bytes, p),
                Settled::Moved(b, old) => {
                    let p = Package::read(&b)?;
                    (true, old, b, p)
                }
                Settled::Unread => return Ok(None),
            };
            let Some(game) = game else {
                let (params, paint) = count_params(&p, &self.now, &packs, &self.filter)?;
                return Ok(Some(Taken { rel: f.raw.clone(), class: MIC.into(), relaid: moved, old, params, paint, carried: None, bytes: mine, written: false }));
            };
            let game = parsed.map_or_else(|| Package::read(&game), Ok)?;
            let (mut carried, out, params, paint) = carry(&f.raw, &p, game, &self.now, &packs, &self.filter)?;
            if let Carried::Swapped { extra, .. } = &mut carried {
                *extra = packs.in_order(&p, || Ok(&self.layouts()?.schema.scripts), std::mem::take(extra))?;
            }
            let written = out.is_some();
            Ok(Some(Taken { rel: f.raw.clone(), class: MIC.into(), relaid: moved, old, params, paint, carried: Some(carried), bytes: out.unwrap_or(mine), written }))
        };
        // each file's own answer, in their order
        let settle = |files: &[&ContainerFile]| -> Vec<Res<Option<Taken>>> {
            let mut read: Vec<_> = files.par_iter().map(|f| one(f, newest.as_ref(), false)).collect();
            // the newest older mappings that hold a file tell its layout, so the next are loaded only for what is left
            let (mut n, mut next) = (usize::from(newest.is_some()), Vec::new().into_iter());
            while read.iter().any(|r| matches!(r, Ok(None))) {
                let older = next.next().unwrap_or_else(|| {
                    next = timed("older mappings again", || (n..n + 3).into_par_iter().map(|n| self.older(made, n)).collect::<Vec<_>>()).into_iter();
                    n += 3;
                    next.next().unwrap_or(Ok(None))
                }).map(|o| o.into_iter().collect::<Vec<_>>());
                // a mod dated before the update can hold files cooked for it, and only every older mapping refusing them tells
                let last = older.as_ref().is_ok_and(Vec::is_empty);
                read = files.par_iter().zip(read).map(|(f, r)| if matches!(r, Ok(None)) { one(f, Some(&older), last) } else { r }).collect();
            }
            read
        };
        let (by_effect, others): (Vec<&ContainerFile>, Vec<&ContainerFile>) = files.iter().partition(|f| is_effect(&f.raw));
        let (effects, read) = rayon::join(
            || if listed.values().all(|n| *n == 1) { timed("effects", || self.effects(made, &files, c)) } else { Err("a path listed twice".into()) },
            || timed("materials", || settle(&others)));
        let (effects, current, untold) = match effects {
            Ok(Told::Old(e)) => (Some(e), false, None),
            Ok(told) => (None, matches!(told, Told::Current), None),
            Err(e) => (None, false, Some(e)),
        };
        let told: HashSet<&str> = effects.iter().flat_map(|e| &e.files).map(|f| f.0.as_str()).collect();
        let by_effect: Vec<_> = by_effect.into_iter().filter(|f| !told.contains(f.raw.as_str())).collect();
        let mut read: HashMap<u32, _> = others.iter().map(|f| f.entry).zip(read).chain(by_effect.iter().map(|f| f.entry).zip(settle(&by_effect))).collect();
        let moved = OnceLock::new();
        let as_is = |f: &ContainerFile| -> Res<Ask> {
            let home = game_rel(&f.raw);
            ensure((content(&f.raw) || by_name(&f.raw) && own_folder(&f.raw)) && listed.get(&lookup_key(&home)) == Some(&1), "not a material instance")?;
            // these the updater dates against the game's copy by their names
            let effect = is_effect(&f.raw);
            ensure(current || effects.is_some() || !effect, "not a material instance")?;
            let bytes = c.read_entry(f.entry, &self.key).ok_or("a package that does not read")?;
            crate::xtra_native_route::class_ids(&bytes).ok_or("not a material instance")?;
            let p = Package::read_any(&bytes)?;
            let own = p.own_name().ok_or("a package with no name")?;
            let id = crate::xtra_container_write::package_id(&own);
            ensure(lookup_key(&own) == lookup_key(&home) && c.chunk_id(f.entry) == Some(crate::xtra_container_write::chunk_id(id, crate::xtra_container_write::PACKAGE_DATA)), "a package named unlike its path")?;
            ensure(!mapped.contains(&id), "a package with its own shaders")?;
            // asked first, so the files of a mod wait for one search together
            let named = crate::xtra_update_types::pointed(&bytes, self.natives()?).map(|b| b.is_none());
            let kept = plain(&p, &self.scripts, effect).and_then(|(class, animation, classes)| {
                // a Niagara file's layout is told already, and no layout step takes one
                if !effect {
                    stays(&p, &classes, &self.scripts, moved.get_or_init(|| self.moved_since(made)).as_ref().map_err(String::clone)?)?;
                }
                ensure(named?, "a class the game moved to another module")?;
                // a wrong name is corrected only once the layouts are told, which the tool may not do for an animation
                if animation && self.stock.has(&home) {
                    let (_, game) = self.stock.header(&home, &self.key).ok_or("the game's copy could not be read")?;
                    ensure(crate::xtra_vfx_names::named_as_game(&bytes, &game, id)?.is_none(), "a package name to correct")?;
                }
                Ok(class)
            });
            // the relayout takes neither an effect nor a texture or mesh by its name
            Ok(match kept {
                Ok(class) => Ask::Keep(class),
                Err(e) if effect || by_name(&f.raw) => Ask::No(e),

                Err(e) => Ask::Layout(e),
            })
        };
        let (mut taken, mut rest) = (Vec::new(), Vec::new());
        for f in &files {
            let Some(r) = read.remove(&f.entry) else { continue };
            match r {
                Ok(Some(t)) => taken.push(t),
                Ok(None) => rest.push((f, "no mappings tell its layout".to_string())),
                Err(e) => rest.push((f, untold.clone().filter(|_| is_effect(&f.raw)).unwrap_or(e))),
            }
        }
        // one search answers them all: asked file by file, a mod would wait for one after another
        timed("the moved classes", || {
            let Ok(natives) = self.natives() else { return };
            let lost: Vec<Vec<u64>> = rest.par_iter().filter_map(|(f, _)| Some(crate::xtra_asset_read::Pkg::head(&index.header(&f.raw, &self.key)?.1)?.lost(natives))).collect();
            natives.moved(&lost.concat());
        });
        let asked: Vec<_> = timed("the files kept as they are", || rest.into_par_iter().map(|(f, why)| (f, if why == "not a material instance" || own_folder(&f.raw) { as_is(f).unwrap_or_else(Ask::No) } else { Ask::No(why) })).collect());
        ensure(!stop.load(Ordering::Relaxed), "stopped")?;
        let mut settled = if asked.iter().any(|(_, r)| matches!(r, Ask::Layout(_))) {
            let (files, left): (Vec<_>, Vec<_>) = asked.iter().filter(|(_, r)| !matches!(r, Ask::Keep(_))).map(|(f, r)| (f, matches!(r, Ask::Layout(_)))).partition(|(f, may)| *may || !is_effect(&f.raw) && !by_name(&f.raw));
            let (files, left): (Vec<_>, Vec<_>) = (files.into_iter().map(|(f, may)| (*f, may)).collect(), left.into_iter().map(|(f, _)| *f).collect());
            timed("the settling", || self.settle(made, &files, c, &left, &packs))
        } else {
            Ok(HashMap::new())
        };
        let (mut plain, mut rest, mut remade, mut stops, mut old_build) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), None);
        for (f, r) in asked {
            let rel = f.raw.clone();
            let settled = match r {
                Ask::Keep(class) => { plain.push((rel, class)); continue }
                Ask::No(why) => { rest.push((rel, why)); continue }
                Ask::Layout(why) => settled.as_mut().map_err(|e| e.clone()).and_then(|s| s.remove(&f.entry).unwrap_or_else(|| Err("not told".into()))).map_err(|e| format!("{why}: {e}")),
            };
            let Settles { class, relaid, done } = match settled {
                Ok(s) => s,
                Err(e) => { rest.push((rel, e)); continue }
            };
            old_build = old_build.max(relaid.flatten());
            let blueprint = crate::xtra_vfx::kind_of(&class) == "blueprint";
            let relaid = relaid.is_some();
            let (bytes, table) = match done {
                Finish::Stops(why) => { stops.push((rel, why)); continue }
                Finish::Game => {
                    taken.push(Taken { carried: Some(Carried::Done { key: rel.clone(), changed: vec![], notes: vec![] }), rel, class, relaid, old: None, params: 0, paint: vec![], bytes: vec![], written: false });
                    continue;
                }
                Finish::Carried { bytes, written, changed, notes } => {
                    taken.push(Taken { carried: Some(Carried::Done { key: rel.clone(), changed, notes }), rel, class, relaid, old: None, params: 0, paint: vec![], bytes, written });
                    continue;
                }
                Finish::Own { bytes, extra } if blueprint => {
                    let bytes = match bytes { Some(b) => b, None => c.read_entry(f.entry, &self.key).ok_or("a package that does not read")? };
                    let carried = (!extra.is_empty()).then(|| Carried::Swapped { key: rel.clone(), extra });
                    taken.push(Taken { rel, class, relaid, old: None, params: 0, paint: vec![], carried, bytes, written: false });
                    continue;
                }
                Finish::Own { bytes, .. } => (bytes, None),
                Finish::Rebuilt => (None, None),
                Finish::Table(t) => (Some(t.bytes), Some([t.carried, t.added, t.kept, t.left_out])),
            };
            if relaid || bytes.is_some() {
                remade.push(Remade { rel: rel.clone(), relaid, bytes, table });
            }
            plain.push((rel, class));
        }
        ensure(!stop.load(Ordering::Relaxed), "stopped")?;
        let old_build = taken.iter().filter_map(|t| t.old).max().max(old_build);
        ensure(c.unchanged(), "the mod changed while it was read")?;
        Ok(ModOut { taken, kept: own.into_iter().map(|f| f.raw).collect(), plain, remade, stops, rest, old_build, effects, current })
    }
}

/// One row of the page's answer: what steps 1 to 8 learn of a file the tool never sees.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    rel: String,
    class: String,
    relaid: bool,
    params: usize,
    paint: Vec<Paint>,
    /// None when the game has no copy
    carried: Option<Carried>,
    /// its package lies in the folder given, for the pack
    packed: bool,
}

/// A kept file the pack takes from the folder given when `written`, else from the mod.
#[derive(Serialize)]
pub struct RemadeRow {
    rel: String,
    relaid: bool,
    written: bool,
    table: Option<[usize; 4]>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Answer {
    taken: Vec<Row>,
    /// textures and meshes the pack takes from the mod itself
    kept: Vec<String>,
    /// other files it takes so, each with its class
    plain: Vec<(String, String)>,
    remade: Vec<RemadeRow>,
    stops: Vec<(String, String)>,
    /// the files UAssetTool still reads
    rest: Vec<String>,
    why: Vec<String>,
    old_build: Option<u64>,
    /// its Niagara files are in today's layout, so the updater need not ask
    current: bool,
    /// the old Niagara files' whole answer. None when the tool rebuilds them
    effects: Option<crate::xtra_niagara::NiagaraRun>,
}

enum State {
    Waiting,
    Running,
    Done(Res<ModOut>),
    Taken,
}

struct Job {
    source: PathBuf,
    id: Option<String>,
    state: Mutex<State>,
}

/// What a list of mods was started with. Another game build, mappings, or filter is another batch.
#[derive(Clone, PartialEq)]
struct Asked {
    paks: PathBuf,
    usmap: PathBuf,
    /// the mappings file as it was: one can be replaced under its own name
    mappings: Option<crate::xtra_copy::FileStamp>,
    filter: Filter,
    generation: Option<String>,
}

/// A list of mods read ahead of the updater, which places them one at a time.
struct Batch {
    asked: Asked,
    shared: Arc<OnceLock<Res<Shared>>>,
    /// what the check of each finished update takes from the game
    side: Arc<OnceLock<Res<Arc<crate::xtra_scan_pass::GameSide>>>>,
    jobs: Vec<Job>,
    stop: Arc<AtomicBool>,
    /// bytes of finished mods not taken yet
    held: Mutex<usize>,
    turn: Condvar,
    /// some mod left files to UAssetTool, and whether it was started for them
    left: AtomicBool,
    readied: AtomicBool,
    /// the game started and no list took this one over: nothing more is made ready, and a mod being read from it is still finished
    quit: AtomicBool,
    /// the older mappings could not be had while the window was open, which every cache of `shared` would go on saying
    missed: AtomicBool,
}

/// mods read side by side: each spreads its files over every core, so more only adds memory
const DRIVERS: usize = 3;
/// finished mods waiting for the updater stop the next ones from starting past this
const HELD: usize = 512 << 20;

/// how long an open updater window keeps the game's side ready for a list that does not come
const IDLE: std::time::Duration = std::time::Duration::from_secs(600);

static BATCH: Mutex<Option<Arc<Batch>>> = Mutex::new(None);
/// a list still being set up: whoever asks for a mod of it, or stops it, waits for that first
static SETUP: Mutex<Option<std::thread::JoinHandle<()>>> = Mutex::new(None);

fn locked<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Answers that may take a download, each made once on a thread of its own: whoever asks for another key goes on, and a stop ends the wait and leaves the download to finish.
struct Shares<K, V> {
    had: Mutex<HashMap<K, Option<Res<V>>>>,
    turn: Condvar,
}

impl<K: Clone + Eq + std::hash::Hash + Send + 'static, V: Clone + Send + 'static> Shares<K, V> {
    fn new() -> Arc<Self> {
        Arc::new(Shares { had: Mutex::default(), turn: Condvar::new() })
    }

    fn get(self: &Arc<Self>, key: K, stop: &AtomicBool, make: impl FnOnce() -> Res<V> + Send + 'static) -> Res<V> {
        let mut make = Some(make);
        let mut had = locked(&self.had);
        loop {
            match had.get(&key) {
                Some(Some(v)) => return v.clone(),
                _ if stop.load(Ordering::Relaxed) => return Err("stopped".into()),
                Some(None) => {}
                None => {
                    let make = make.take().ok_or("asked twice")?;
                    had.insert(key.clone(), None);
                    let (all, key) = (self.clone(), key.clone());
                    std::thread::spawn(move || {
                        let v = std::panic::catch_unwind(std::panic::AssertUnwindSafe(make)).unwrap_or_else(|_| Err("the reader stopped".into()));
                        locked(&all.had).insert(key, Some(v));
                        all.turn.notify_all();
                    });
                }
            }
            had = self.turn.wait_timeout(had, std::time::Duration::from_millis(25)).unwrap_or_else(|e| e.into_inner()).0;
        }
    }
}

/// the newest mappings from before a mod, saved here or downloaded
fn older_path(usmap: &Path, stop: Arc<AtomicBool>) -> Box<OlderPath> {
    let build = crate::xtra_niagara::usmap_build(&usmap.to_string_lossy());
    let turn = Mutex::new(());
    let list = move |made: u64| {
        let build = build.ok_or("mappings with no build")?;
        // each list saves the dates it had to look up, so two at once would lose some
        let _turn = locked(&turn);
        Ok(tauri::async_runtime::block_on(crate::xtra_niagara::older_usmaps(build, (made != NEWEST).then_some(made))).into_iter().map(|o| (o.path().to_path_buf(), o)).collect())
    };
    older_by(stop, list, |one: &crate::xtra_niagara::OlderUsmap| tauri::async_runtime::block_on(one.fetch()).map(PathBuf::from))
}

fn older_by<T: Send + Sync + 'static>(stop: Arc<AtomicBool>, list: impl Fn(u64) -> Res<Vec<(PathBuf, T)>> + Send + Sync + 'static, fetch: impl Fn(&T) -> Option<PathBuf> + Send + Sync + 'static) -> Box<OlderPath> {
    let (lists, files, list, fetch) = (Shares::<u64, Arc<Vec<(PathBuf, T)>>>::new(), Shares::<PathBuf, PathBuf>::new(), Arc::new(list), Arc::new(fetch));
    Box::new(move |made, n| {
        ensure(made > 0, "a mod with no date")?;
        let list = list.clone();
        let all = lists.get(made, &stop, move || list(made).map(Arc::new))?;
        let Some((path, _)) = all.get(n) else { return Ok(None) };
        let (path, all, fetch) = (path.clone(), all.clone(), fetch.clone());
        files.get(path, &stop, move || fetch(&all[n].1).ok_or_else(|| "the older mappings could not be downloaded".into())).map(Some)
    })
}

/// Starts UAssetTool while the list is read, so the mod that left it files does not wait for the start.
fn ready_tool(a: &Asked) {
    let usmap = a.usmap.to_string_lossy().to_string();
    let none = std::env::temp_dir().join("repak-x").join("xvfx").join("no-such-file.uasset").to_string_lossy().to_string();
    // a file that is not there loads the mappings alone
    let request = crate::vfx_updater::uasset_tool::VfxUatRequest { action: "batch_to_json", file_paths: Some(vec![none.clone()]), usmap_path: Some(&usmap), output_path: Some(none), ..Default::default() };
    let ready = async { tokio::join!(crate::xtra_vfx::warm(a.paks.to_string_lossy().to_string()), crate::xtra_ko::uat(request, "Readying the converter")) };
    tauri::async_runtime::block_on(uasset_toolkit::trace::scan(Path::new("(readied for the list)"), "files-left-to-the-tool", ready)).1.ok();
}

pub(crate) fn timed<T>(what: &str, work: impl FnOnce() -> T) -> T {
    if !uasset_toolkit::trace::enabled() {
        return work();
    }
    let at = std::time::Instant::now();
    let out = work();
    eprintln!("[engine timing] {what} took {:?}", at.elapsed());
    out
}

/// A driver's own threads. `first`: for the mod the user waits on, else they yield to it.
fn threads(first: bool) -> Option<rayon::ThreadPool> {
    let yields = move |_| {
        if first {
            return;
        }
        #[cfg(windows)]
        // SAFETY: the handle is this thread's own pseudo handle, valid for the call
        unsafe {
            use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
            SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
        }
    };
    rayon::ThreadPoolBuilder::new().start_handler(yields).build().ok()
}

impl Batch {
    fn new(asked: Asked, sources: impl IntoIterator<Item = PathBuf>) -> Batch {
        let jobs = sources.into_iter().map(|source| Job { id: crate::xtra_vfx::files_id(&source), source, state: Mutex::new(State::Waiting) }).collect();
        Batch { asked, shared: Arc::default(), side: Arc::default(), jobs, stop: Arc::default(), held: Mutex::new(0), turn: Condvar::new(), left: AtomicBool::new(false), readied: AtomicBool::new(false), quit: AtomicBool::new(false), missed: AtomicBool::new(false) }
    }

    /// Goes on with what a batch of no mods made ready.
    fn after(mut self, idle: &Batch) -> Batch {
        // what failed then is tried again
        if !idle.missed.load(Ordering::SeqCst) && idle.shared.get().is_none_or(|s| s.is_ok()) {
            (self.shared, self.stop) = (idle.shared.clone(), idle.stop.clone());
        }
        if idle.side.get().is_none_or(|s| s.is_ok()) {
            self.side = idle.side.clone();
        }
        self
    }

    /// Whether UAssetTool should start now, said once: a mod left it files, and the first mod, which the updater waits for, needs the cores no more.
    fn tool_due(&self, left: bool) -> bool {
        if left {
            self.left.store(true, Ordering::SeqCst);
        }
        self.left.load(Ordering::SeqCst) && self.jobs.first().is_none_or(|j| !matches!(*locked(&j.state), State::Waiting | State::Running)) && !self.readied.swap(true, Ordering::SeqCst)
    }

    fn open(&self) -> Res<Shared> {
        let a = &self.asked;
        Shared::new(&a.paks, &a.usmap, a.filter.clone(), older_path(&a.usmap, self.stop.clone()))
    }

    fn side(&self) -> Res<Arc<crate::xtra_scan_pass::GameSide>> {
        self.side.get_or_init(|| timed("the game's side of the material check", || crate::xtra_scan_pass::GameSide::open(&self.asked.paks, &self.asked.usmap)).map(Arc::new)).clone()
    }

    /// No mods yet: what every mod asks of the game is read while the updater's window is open.
    fn ready(&self) {
        let wanted = || !self.stop.load(Ordering::Relaxed) && !self.quit.load(Ordering::Relaxed);
        if !wanted() {
            return;
        }
        if let Ok(s) = self.shared.get_or_init(|| self.open()) {
            if wanted() {
                // first: once they are here, the effects find them too
                self.missed.store(!matches!(s.older(NEWEST, 0), Ok(Some(_))), Ordering::SeqCst);
            }
            if wanted() {
                let _ = s.effects_of();
            }
        }
        if wanted() {
            let _ = self.side();
        }
    }

    fn read(&self, source: &Path) -> Res<ModOut> {
        self.read_with(source, || self.open())
    }

    fn read_with(&self, source: &Path, open: impl FnOnce() -> Res<Shared>) -> Res<ModOut> {
        ensure(!self.stop.load(Ordering::Relaxed), "stopped")?;
        // a panic on the game's files or one mod's bytes sends that mod to the tool and leaves no job running forever
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.shared.get_or_init(open).as_ref().map_err(String::clone)?.read_mod(source, &self.stop))).unwrap_or_else(|_| Err("the reader stopped".into()))
    }

    /// Marks a list's first mod as being read, so no other driver takes it up.
    fn claim_first(&self) -> bool {
        self.jobs.first().is_some_and(|j| {
            let mut s = locked(&j.state);
            let free = matches!(*s, State::Waiting);
            if free {
                *s = State::Running;
            }
            free
        })
    }

    /// one driver: each mod in list order, unless the updater got there first
    fn drive(&self) {
        for job in &self.jobs {
            let mut held = locked(&self.held);
            while *held > HELD && !self.stop.load(Ordering::Relaxed) {
                held = self.turn.wait(held).unwrap_or_else(|e| e.into_inner());
            }
            drop(held);
            if self.stop.load(Ordering::Relaxed) {
                return;
            }
            {
                let mut s = locked(&job.state);
                if !matches!(*s, State::Waiting) {
                    continue;
                }
                *s = State::Running;
            }
            self.work(job);
        }
    }

    fn work(&self, job: &Job) {
        let out = self.read(&job.source);
        let size = weight(&out);
        let left = out.as_ref().map_or_else(|e| e != "stopped", |o| !o.rest.is_empty());
        // its update is checked against the game once it is packed
        let checked = out.as_ref().is_ok_and(|o| !o.taken.is_empty());
        // one that only gets its package names corrected is asked for its materials next
        let whole = out.as_ref().is_ok_and(|o| o.taken.is_empty() && o.rest.is_empty() && o.stops.is_empty() && o.remade.is_empty() && o.effects.is_none());
        *locked(&self.held) += size;
        *locked(&job.state) = State::Done(out);
        {
            let _held = locked(&self.held);
            self.turn.notify_all();
        }
        if self.tool_due(left) && !self.stop.load(Ordering::Relaxed) {
            let asked = self.asked.clone();
            std::thread::spawn(move || ready_tool(&asked));
        }
        if checked && self.side.get().is_none() {
            let _ = self.side();
        }
        if whole && !self.stop.load(Ordering::Relaxed) && crate::xtra_vfx_names::verify(&self.asked.paks, &job.source).is_err() {
            let _ = crate::xtra_scan_pass::materials_told(&self.asked.paks, &self.asked.usmap.to_string_lossy(), &job.source);
        }
    }

    /// this mod's result, read now when no driver has begun it
    fn take(&self, source: &Path) -> Res<ModOut> {
        let id = crate::xtra_vfx::files_id(source);
        let Some(job) = self.jobs.iter().find(|j| j.source == source && id.is_some() && j.id == id && !matches!(*locked(&j.state), State::Taken)) else { return self.read(source) };
        loop {
            // held first, as the drivers do, so no notice falls between the look and the wait
            let held = locked(&self.held);
            let mut s = locked(&job.state);
            match std::mem::replace(&mut *s, State::Taken) {
                State::Running => {
                    *s = State::Running;
                    ensure(!self.stop.load(Ordering::Relaxed), "stopped")?;
                    drop(s);
                    drop(self.turn.wait(held).unwrap_or_else(|e| e.into_inner()));
                }
                State::Done(out) => {
                    drop(s);
                    let mut held = held;
                    *held = held.saturating_sub(weight(&out));
                    self.turn.notify_all();
                    return out;
                }
                State::Waiting | State::Taken => {
                    drop(s);
                    drop(held);
                    return self.read(source);
                }
            }
        }
    }

    fn halt(&self) {
        self.stop.store(true, Ordering::Relaxed);
        let _held = locked(&self.held);
        self.turn.notify_all();
    }
}

fn weight(out: &Res<ModOut>) -> usize {
    out.as_ref().map_or(0, |o| {
        o.taken.iter().map(|t| t.bytes.len()).chain(o.remade.iter().filter_map(|r| Some(r.bytes.as_ref()?.len()))).chain(o.effects.iter().flat_map(|e| &e.files).filter_map(|f| f.1.as_ref().ok()).map(|f| f.0.len())).sum()
    })
}

fn asked(paks: &str, usmap: &str, filter: Filter) -> Option<Asked> {
    let (paks, usmap) = (PathBuf::from(paks), PathBuf::from(usmap));
    // mappings for another build read the game's own files wrong
    let fits = crate::xtra_niagara::usmap_matches(&usmap.to_string_lossy(), &paks);
    let generation = crate::xtra_vfx_names::stock_generation(&paks);
    let mappings = crate::xtra_copy::stamp(&usmap);
    (fits && generation.is_some() && mappings.is_some()).then_some(Asked { paks, usmap, mappings, filter, generation })
}

/// Puts a list in the slot, over what an open window made ready for it. None when there is nothing to begin.
fn placed(slot: &Mutex<Option<Arc<Batch>>>, asked: Asked, sources: Vec<PathBuf>, playing: impl FnOnce() -> bool) -> Option<Arc<Batch>> {
    let mut slot = locked(slot);
    let same = slot.as_ref().is_some_and(|b| b.asked == asked);
    // a list being read is never dropped to make ready for one, and the game is asked for under the lock, so one that starts now finds the slot filled
    if sources.is_empty() && (slot.as_ref().is_some_and(|b| same || !b.jobs.is_empty()) || playing()) {
        return None;
    }
    let mut batch = Batch::new(asked, sources);
    match slot.take() {
        Some(old) if same && old.jobs.is_empty() => batch = batch.after(&old),
        Some(old) => old.halt(),
        None => {}
    }
    Some(slot.insert(Arc::new(batch)).clone())
}

/// Lets go of what an open window made ready and no list took over. The next update reads it again.
pub(crate) fn release() {
    release_from(&BATCH);
}

fn release_from(slot: &Mutex<Option<Arc<Batch>>>) {
    let idle = locked(slot).take_if(|b| b.jobs.is_empty());
    if let Some(b) = idle {
        b.quit.store(true, Ordering::Relaxed);
    }
}

/// Starts reading a list of mods and returns at once. The updater takes each when it gets to it. With no mods, only the game's side is made ready.
fn begin(asked: Asked, mods: Vec<String>) {
    let sources: Vec<PathBuf> = mods.into_iter().filter_map(|m| crate::xtra_vfx::source_of_mod(m).ok()).map(PathBuf::from).collect();
    let Some(batch) = placed(&BATCH, asked, sources, crate::xtra_vfx::game_running) else { return };
    if batch.jobs.is_empty() {
        let idle = Arc::downgrade(&batch);
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(IDLE).await;
            let mut slot = locked(&BATCH);
            if slot.as_ref().is_some_and(|b| std::ptr::eq(Arc::as_ptr(b), idle.as_ptr())) {
                *slot = None;
            }
        });
        std::thread::spawn(move || {
            match threads(false) {
                Some(pool) => pool.install(|| batch.ready()),
                None => batch.ready(),
            }
            let quit = batch.quit.load(Ordering::Relaxed);
            drop(batch);
            // it held the game's lists when the game started
            if quit {
                crate::xtra_idle::let_go();
            }
        });
        return;
    }
    let first = batch.claim_first();
    for n in 0..DRIVERS.min(batch.jobs.len()) {
        let batch = batch.clone();
        // one pool each: a thread waiting in one mod's read could pick up the next mod's and wait on itself
        std::thread::spawn(move || {
            if first && n == 0 {
                match threads(true) {
                    Some(pool) => pool.install(|| batch.work(&batch.jobs[0])),
                    None => batch.work(&batch.jobs[0]),
                }
            }
            match threads(false) {
                Some(pool) => pool.install(|| batch.drive()),
                None => batch.drive(),
            }
        });
    }
}

/// Sets a list up on a thread of its own, after the one before it.
fn set_up(work: impl FnOnce() + Send + 'static) {
    let mut slot = locked(&SETUP);
    let before = slot.take();
    *slot = Some(std::thread::spawn(move || {
        if let Some(b) = before {
            let _ = b.join();
        }
        work();
    }));
}

/// Waits until the last list asked for is the one being read.
fn once_set_up() {
    let mut slot = locked(&SETUP);
    if let Some(s) = slot.take() {
        let _ = s.join();
    }
}

/// What the check of a finished update takes from the game: the list's own while the game and the mappings are the ones it read, else read now.
pub(crate) fn game_side(paks: &Path, usmap: &Path) -> Res<Arc<crate::xtra_scan_pass::GameSide>> {
    let batch = locked(&BATCH).clone();
    let batch = batch.filter(|b| b.asked.paks == paks && b.asked.usmap == usmap && b.asked.mappings == crate::xtra_copy::stamp(usmap) && b.asked.generation == crate::xtra_vfx_names::stock_generation(paks));
    match batch {
        Some(b) => b.side(),
        None => crate::xtra_scan_pass::GameSide::open(paks, usmap).map(Arc::new),
    }
}

fn answer(source: &Path, asked: Asked, out_dir: &Path) -> Res<Answer> {
    once_set_up();
    let batch = locked(&BATCH).as_ref().filter(|b| b.asked == asked).cloned();
    let batch = batch.unwrap_or_else(|| Arc::new(Batch::new(asked, [])));
    let out = batch.take(source)?;
    crate::xtra_container_write::unhand(out_dir);
    crate::xtra_container_write::unhand_ended();
    let put = |rel: &str, bytes: Vec<u8>| crate::xtra_container_write::hand(out_dir, rel, bytes);
    let effects = out.effects.map(|e| {
        let files = e.files.into_iter().map(|(rel, r)| {
            let edits = match r {
                Ok((bytes, edits)) => { put(&rel, bytes)?; Ok(edits) }
                Err(why) => Err(why),
            };
            Ok((rel, edits))
        }).collect::<Res<Vec<_>>>()?;
        Ok::<_, String>(crate::xtra_niagara::NiagaraRun::told(e.old_build, files))
    }).transpose()?;
    let taken = out.taken.into_par_iter().map(|t| {
        // one that matches the game leaves the update, so the game's own is used
        let same = matches!(&t.carried, Some(Carried::Done { changed, notes, .. }) if changed.is_empty() && notes.is_empty());
        if !same {
            put(&t.rel, t.bytes)?;
        }
        Ok(Row { rel: t.rel, class: t.class, relaid: t.relaid, params: t.params, paint: t.paint, carried: t.carried, packed: !same })
    }).collect::<Res<Vec<_>>>()?;
    let remade = out.remade.into_par_iter().map(|r| {
        let written = r.bytes.is_some();
        if let Some(b) = r.bytes {
            put(&r.rel, b)?;
        }
        Ok(RemadeRow { rel: r.rel, relaid: r.relaid, written, table: r.table })
    }).collect::<Res<Vec<_>>>()?;
    let mut why: std::collections::BTreeMap<String, (usize, String)> = Default::default();
    for (rel, e) in &out.rest {
        why.entry(e.clone()).or_insert((0, rel.clone())).0 += 1;
    }
    let why = why.into_iter().map(|(e, (n, rel))| format!("{n}, first {}: {e}", rel.rsplit('/').next().unwrap_or(&rel))).collect();
    Ok(Answer { taken, kept: out.kept, plain: out.plain, remade, stops: out.stops, rest: out.rest.into_iter().map(|r| r.0).collect(), why, old_build: out.old_build, current: out.current, effects })
}

/// The list the updater is about to go through, read ahead side by side. False, with nothing done, when native-first is off.
#[tauri::command]
pub async fn xtra_vfx_engine_start(mod_paths: Vec<String>, game_paks: String, usmap_path: String, filter: Filter) -> Res<bool> {
    if !crate::xtra_native_route::enabled() { return Ok(false) }
    // the first mod waits for its own read alone, never for the list to be set up
    set_up(move || if let Some(a) = timed("asked", || asked(&game_paks, &usmap_path, filter)) { begin(a, mod_paths) });
    Ok(true)
}

/// One mod's material instances, their packages handed to the pack under a folder's name. None when native-first is off.
#[tauri::command]
pub async fn xtra_vfx_engine_take(mod_path: String, game_paks: String, usmap_path: String, filter: Filter, out_dir: String) -> Res<Option<Answer>> {
    uasset_toolkit::trace::working_on(Path::new(&mod_path));
    if !crate::xtra_native_route::enabled() { return Ok(None) }
    crate::xtra_lock::output(Path::new(&out_dir)).map_err(crate::xtra_lock::plain)?;
    crate::blocking(move || {
        let asked = timed("asked", || asked(&game_paks, &usmap_path, filter)).ok_or("mappings or game files that do not fit")?;
        answer(Path::new(&mod_path), asked, Path::new(&out_dir)).map(Some)
    }).await
}

/// The list is done or cancelled: what was read ahead is dropped.
#[tauri::command]
pub async fn xtra_vfx_engine_stop() -> Res<()> {
    crate::blocking(|| { stop(); Ok(()) }).await
}

pub(crate) fn stop() {
    once_set_up();
    crate::xtra_container_write::unhand_ended();
    if let Some(b) = locked(&BATCH).take() {
        b.halt();
        // giving back what a long list read takes a while, and nothing waits for it
        std::thread::spawn(move || drop(b));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xtra_native_mod::tests::{against_json, read_json};

    /// the mappings in RX_MI_USMAP's folder that a mod made at this time could not have had, by the depot's own dates
    fn before(usmap: PathBuf) -> Box<OlderPath> {
        // a build newer than the app's own list has its date in the store the updater keeps
        let kept: HashMap<String, String> = std::fs::read(usmap.with_file_name("repakxtra-usmap-times.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Box::new(move |made, n| {
            let build = |p: &Path| crate::xtra_niagara::usmap_build(&p.to_string_lossy());
            let made = i64::try_from(made).ok().and_then(|t| chrono::DateTime::from_timestamp(t, 0)).map(|t| t.format("%Y-%m-%dT%H:%M:%SZ").to_string());
            let mut all: Vec<PathBuf> = std::fs::read_dir(usmap.parent().unwrap()).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "usmap") && build(p) < build(&usmap)).collect();
            all.sort_by_key(|p| std::cmp::Reverse(build(p)));
            // asked for the newest of all, none is too new
            let from = made.map_or(Some(0), |made| all.iter().position(|p| {
                let name = p.file_name().unwrap().to_string_lossy().to_string();
                *crate::xtra_niagara::known_time(&name).or(kept.get(&name).map(String::as_str)).unwrap_or_else(|| panic!("{name} has no date")) < *made
            })).ok_or("no older mappings")?;
            Ok(all.into_iter().skip(from).take(crate::xtra_niagara::OLDER_DEPTH).nth(n))
        })
    }

    #[test]
    fn only_a_property_past_its_class_or_a_list_past_the_data_proves_the_layout_wrong() {
        for e in ["VectorParameterValue index 3 in MaterialInstanceConstant.VectorParameterValues", "MaterialInstanceConstant index 57", "count in MaterialInstanceConstant.DoubleVectorParameterValues"] {
            assert!(misfit(e), "{e}");
        }
        assert!(misfit(NO_OBJECT));
        for e in ["an object GUID", "a struct read its own way in MaterialInstanceConstant.NaniteOverrideMaterial", "an object index in A.B", "a float that is not finite in A.B", "an object index 5", "name count", ""] {
            assert!(!misfit(e), "{e}");
        }
    }

    /// a material instance needs a parameter list to be one with edits to count
    const LIST: &str = "ScalarParameterValues";
    const CLASS: u64 = (1 << 62) | 5;

    fn props(list: &[(u32, &str, &str)]) -> Schema {
        Schema::of_class(MIC, list)
    }

    /// a material instance of one export: the property at `index` set to `value`
    fn instance(name: &str, index: u8, value: u32) -> Package {
        let mut p = crate::xtra_zen::tests::sample();
        p.names.names[0].text = format!("/Game/M/{name}");
        p.names.names[1].text = name.into();
        p.imports.truncate(1);
        p.exports.truncate(1);
        p.exports[0].data = [&[index, 3][..], &value.to_le_bytes(), &[0; 4]].concat();
        p.public_hashes.clear();
        p.bundles = vec![[0, 0], [0, 1]];
        p.dep_headers = vec![[u32::MAX, 0, 0, 0, 0]];
        p.dep_entries.clear();
        p.imported.names.clear();
        p.imported_numbers.clear();
        p
    }

    fn older(build: u64, list: &[(u32, &str, &str)], now: &Schema) -> Arc<Older> {
        let schema = props(list);
        Arc::new(Older { build: Some(build), moves: moves(&schema, now, &HashSet::new()), schema })
    }

    fn scripts() -> Scripts {
        [(CLASS, MIC), (USER, USER_DATA), (9, "Texture2D")].map(|(id, c)| (id, (c.to_string(), "/Script/M".to_string()))).into()
    }

    fn settle_older(p: &Package, olders: &[Arc<Older>], all: bool, now: &Schema) -> Res<Settled> {
        super::settle_older(p, olders, all, now, &scripts())
    }

    const USER: u64 = (1 << 62) | 7;

    #[test]
    fn the_tool_is_started_once_and_only_after_a_mod_left_it_files() {
        let asked = || Asked { paks: "p".into(), usmap: "u".into(), mappings: None, filter: filter(), generation: None };
        let batch = Batch::new(asked(), ["a".into(), "b".into()]);
        *locked(&batch.jobs[0].state) = State::Running;
        assert!(!batch.tool_due(true), "the first mod is still being read");
        *locked(&batch.jobs[0].state) = State::Done(Err("x".into()));
        assert!(batch.tool_due(false), "the second mod's files wait for it");
        assert!(!batch.tool_due(true), "it is started already");
        let batch = Batch::new(asked(), ["a".into()]);
        *locked(&batch.jobs[0].state) = State::Taken;
        assert!(!batch.tool_due(false), "nothing was left to it");
    }

    #[test]
    fn a_list_goes_on_with_what_the_open_window_made_ready() {
        let asked = || Asked { paks: "p".into(), usmap: "u".into(), mappings: None, filter: filter(), generation: None };
        let idle = Batch::new(asked(), []);
        let batch = Batch::new(asked(), ["a".into()]).after(&idle);
        assert!(Arc::ptr_eq(&batch.shared, &idle.shared) && Arc::ptr_eq(&batch.side, &idle.side));
        // the shared part ends its waits by the flag it was made with
        assert!(Arc::ptr_eq(&batch.stop, &idle.stop));
        assert!(idle.shared.set(Err("no game".into())).is_ok());
        let batch = Batch::new(asked(), ["a".into()]).after(&idle);
        assert!(batch.shared.get().is_none(), "a failure is tried again");
    }

    #[test]
    fn a_game_that_starts_ends_only_what_no_update_uses() {
        let asked = || Asked { paks: "p".into(), usmap: "u".into(), mappings: None, filter: filter(), generation: None };
        let slot = Mutex::new(None);
        let empty = || placed(&slot, asked(), vec![], || false);
        assert!(placed(&slot, asked(), vec![], || true).is_none() && locked(&slot).is_none(), "nothing is made ready during a game");
        let dir = Dir::new("game-starts");
        let made = [chunk(&instance("Good", 0, 0))];
        let (stock, toc) = (dir.container("game", &made), dir.container("mod", &made));
        let looked = Arc::new(AtomicBool::new(false));
        let ready = || {
            let mut sh = shared(&[stock.clone()], props(&[(0, LIST, EMPTY)]), 0, vec![]);
            let looked = looked.clone();
            sh.older_path = Box::new(move |_, _| { looked.store(true, Ordering::SeqCst); Ok(None) });
            sh
        };
        let read = |b: &Batch| b.read_with(&toc, || Ok(ready())).unwrap().taken.into_iter().map(|t| (t.rel, t.bytes)).collect::<Vec<_>>();
        // a mod being read from it is finished, and nothing more is made ready
        let idle = empty().unwrap();
        assert!(idle.shared.set(Ok(ready())).is_ok());
        release_from(&slot);
        idle.ready();
        assert!(locked(&slot).is_none() && !looked.load(Ordering::SeqCst) && idle.side.get().is_none());
        let was = read(&idle);
        assert_eq!(was.len(), 1);
        // the game's files are let go with it, and the next update gives the same
        let held = Arc::downgrade(&idle);
        drop(idle);
        assert!(held.upgrade().is_none());
        assert_eq!(read(&Batch::new(asked(), [])), was);
        // an update that took it over goes on
        let idle = empty().unwrap();
        let list = placed(&slot, asked(), vec![toc.clone()], || true).unwrap();
        release_from(&slot);
        assert!(Arc::ptr_eq(&list.shared, &idle.shared) && locked(&slot).as_ref().is_some_and(|b| Arc::ptr_eq(b, &list)));
        assert!(!list.quit.load(Ordering::SeqCst) && !list.stop.load(Ordering::SeqCst));
    }

    #[test]
    fn older_mappings_that_failed_to_download_are_asked_for_again_by_the_next_list() {
        let kept = |older_path: Box<OlderPath>| {
            let idle = Batch::new(Asked { paks: "p".into(), usmap: "u".into(), mappings: None, filter: filter(), generation: None }, []);
            let now = props(&[(0, LIST, EMPTY)]);
            let mut sh = shared(&[], props(&[(0, LIST, EMPTY)]), 0, vec![older(1, &[(0, LIST, EMPTY)], &now)]);
            sh.older_path = older_path;
            assert!(idle.shared.set(Ok(sh)).is_ok());
            idle.ready();
            Arc::ptr_eq(&Batch::new(idle.asked.clone(), ["a".into()]).after(&idle).shared, &idle.shared)
        };
        assert!(kept(Box::new(|_, _| Ok(Some("0".into())))));
        assert!(!kept(Box::new(|_, _| Err("the older mappings could not be downloaded".into()))));
        assert!(!kept(Box::new(|_, _| Ok(None))), "the list of them could not be had");
    }

    /// a material instance whose first export is an importer's note: one text under the package's second name
    fn noted(index: u8, note: &[u8]) -> Package {
        let mut p = instance("A", index, 7);
        let mut user = p.exports[0].clone();
        user.class = USER;
        user.data = [&[0, 3, 0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0][..], &u32::try_from(note.len()).unwrap().to_le_bytes(), note, &[0; 4]].concat();
        p.exports.insert(0, user);
        p.bundles = vec![[0, 0], [0, 1], [1, 0], [1, 1]];
        p.dep_headers.push([u32::MAX, 0, 0, 0, 0]);
        p
    }

    #[test]
    fn an_importers_note_beside_a_material_instance_stays_as_it_is() {
        let with = |list: &[(u32, &str, &str)]| Schema::of_class(MIC, list).and_class(USER_DATA, &[(0, "MetaData", TEXTS)]);
        let now = with(&[(0, LIST, "Int")]);
        let old = with(&[(1, LIST, "Int")]);
        let olders = [Arc::new(Older { build: Some(2), moves: moves(&old, &now, &HashSet::new()), schema: old })];
        let p = noted(1, b"Note\0");
        assert_eq!(settle_older(&p, &olders, true, &now), Ok(Settled::Moved(noted(0, b"Note\0").write().unwrap(), Some(2))));
        for bad in [&b"Note"[..], b"No\xffe\0", b""] {
            assert!(settle_older(&noted(1, bad), &olders, true, &now).is_err(), "{bad:?}");
        }
        let mut nameless = noted(1, b"Note\0");
        nameless.exports[0].data[10] = 200;
        assert!(settle_older(&nameless, &olders, true, &now).is_err());
        let mut other = noted(1, b"Note\0");
        other.exports[0].class = 9;
        assert_eq!(settle_older(&other, &olders, true, &now), Err("with the older mappings, not a material instance".into()));
        let mut alone = noted(1, b"Note\0");
        alone.exports.truncate(1);
        assert!(settle_older(&alone, &olders, true, &now).is_err());
    }

    #[test]
    fn the_newest_older_mappings_that_hold_a_file_tell_its_layout() {
        let now = props(&[(0, LIST, "Int"), (3, "New", "Int")]);
        let (b, a) = (older(2, &[(1, LIST, "Int")], &now), older(1, &[(0, "Gone", "Int"), (2, LIST, "Int")], &now));
        let both = [b.clone(), a.clone()];
        let moved = |build| Settled::Moved(instance("A", 0, 7).write().unwrap(), Some(build));
        assert_eq!(settle_older(&instance("A", 1, 7), &both, true, &now), Ok(moved(2)));
        assert_eq!(settle_older(&instance("A", 2, 7), &both, true, &now), Ok(moved(1)));
        // held by no older mapping: today's, once all were asked
        assert_eq!(settle_older(&instance("A", 3, 7), &both[..1], false, &now), Ok(Settled::Unread));
        assert_eq!(settle_older(&instance("A", 3, 7), &both, true, &now), Ok(Settled::Same));
        assert!(settle_older(&instance("A", 4, 7), &both, true, &now).is_err(), "no mappings hold it");
        assert!(settle_older(&instance("A", 0, 7), &both, true, &now).is_err(), "its property is gone");
        // a value this reader will not take is no proof the layout is another
        let float = [older(2, &[(3, "F", "Float")], &now)];
        assert_eq!(settle_older(&instance("A", 3, 0x7fc0_0000), &float, true, &now).unwrap_err(), "with the older mappings, a float that is not finite in MaterialInstanceConstant.F");
    }

    #[test]
    fn a_number_that_is_negative_zero_stays_unless_the_file_is_relaid() {
        const ZERO: u32 = 0x8000_0000;
        let now = props(&[(3, "F", "Float")]);
        let (same, moves) = ([older(2, &[(3, "F", "Float")], &now)], [older(2, &[(1, "F", "Float")], &now)]);
        assert_eq!(settle_older(&instance("A", 3, ZERO), &same, true, &now), Ok(Settled::Same));
        assert_eq!(settle_older(&instance("A", 1, ZERO), &moves, true, &now).unwrap_err(), "a negative zero in a file to relay");
        assert!(matches!(settle_older(&instance("A", 1, 1.5f32.to_bits()), &moves, true, &now), Ok(Settled::Moved(..))));
    }

    #[test]
    fn a_mods_own_folder_that_holds_a_content_folder_is_no_mount() {
        assert!(own_folder("Skin_Bows/Content/Marvel/Bow/T_Bow_D.uasset"));
        for raw in ["Marvel/Content/T_Bow_D.uasset", "Engine/Content/T_Bow_D.uasset", "Skin_Bows/Marvel/T_Bow_D.uasset", "Skin_Bows/../Content/T_Bow_D.uasset", "C:/Content/T_Bow_D.uasset", "Skin/Bows/Content/T_Bow_D.uasset", "Skin_Bows/Content/T_Bow_D.umap", "Skin_Böws/Content/T_Bow_D.uasset", "T_Bow_D.uasset"] {
            assert!(!own_folder(raw), "{raw}");
        }
    }

    #[test]
    fn a_package_cooked_another_way_is_never_read_by_index() {
        let now = props(&[(0, LIST, "Int")]);
        let olders = [older(2, &[(1, LIST, "Int")], &now)];
        for flags in [0x8000_0201, 0x2200, 0x8000_2000, 0x8000_2201] {
            let mut p = instance("A", 1, 7);
            p.flags = flags;
            assert_eq!(settle_older(&p, &olders, true, &now).err(), Some(format!("with the older mappings, package flags {flags:x}")));
            assert!(read_whole(&p, &olders[0].schema, &scripts()).is_err());
            p.exports[0].class = (1 << 62) | 9;
            p.exports[0].outer = u64::MAX;
            let texture: Scripts = [((1 << 62) | 9, ("Texture2D".to_string(), "/Script/Engine".to_string()))].into();
            assert_eq!(plain(&p, &texture, false).err(), Some(format!("package flags {flags:x}")));
            p.flags = TAGGED;
            assert!(plain(&p, &texture, false).is_ok(), "its values are not read, only passed on");
        }
    }

    #[test]
    fn a_file_whose_values_name_themselves_is_counted_only_when_a_struct_it_holds_moved() {
        let mut p = instance("A", 0, 0);
        p.flags = TAGGED;
        p.names = crate::xtra_zen::tests::names(&["/Game/M/A", "A", "None", "Held", "StructProperty", "Info"]);
        let word = |i: u64| i.to_le_bytes().to_vec();
        let end = [word(2), vec![0; 4]].concat();
        p.exports[0].data = [word(3), word(4), word(8), word(5), vec![0; 17], word(2), end.clone()].concat();
        let now = props(&[(0, LIST, "Int")]);
        let old = |moved: Option<bool>| Older { build: Some(2), schema: props(&[(0, LIST, "Int")]), moves: moved.map(|moved| ("Info".to_string(), Moves { moved, to: HashMap::new(), total: 0 })).into_iter().collect() };
        let ask = |p: &Package, o: Option<&Older>| settle_tagged(p, o, &scripts());
        assert_eq!(ask(&p, None), Ok(Settled::Same));
        assert_eq!(ask(&p, Some(&old(Some(false)))), Ok(Settled::Same));
        assert_eq!(ask(&p, Some(&old(Some(true)))), Ok(Settled::Moved(p.write().unwrap(), Some(2))));
        assert_eq!(ask(&p, Some(&old(None))), Err("a struct today's mappings lack".into()));
        assert_eq!(read_whole(&p, &now, &scripts()).err(), Some("package flags 80000200".into()), "never read by index");
        let mut class_default = p.clone();
        class_default.exports[0].flags |= 0x10;
        assert_eq!(ask(&class_default, None), Err("a class default object".into()));
        let mut cut = p.clone();
        cut.exports[0].data = end[..8].to_vec();
        assert!(ask(&cut, None).is_err());
        let mut noted = p.clone();
        noted.exports.push(noted.exports[0].clone());
        noted.exports[1].class = USER;
        assert_eq!(ask(&noted, None), Err("an importer's note beside values that name themselves".into()));
    }

    #[test]
    fn a_mods_own_package_is_found_under_any_root() {
        let dir = Dir::new("own");
        let rooted = Chunk { path: Some("Content/M/Rooted.uasset".into()), ..chunk(&instance("Rooted", 0, 0)) };
        let toc = dir.container("mod", std::slice::from_ref(&rooted));
        let index = Index::open([&toc], &aes_key()).unwrap();
        assert_eq!(own_package(&index.containers()[0], "/Game/M/Rooted", &aes_key()), Some(rooted.data));
        assert_eq!(own_package(&index.containers()[0], "/Game/M/Other", &aes_key()), None);
    }

    #[test]
    fn an_enum_value_renamed_in_place_is_left_to_the_tool() {
        let schema = |member: &str| props(&[(1, "E", "Enum<EB>")]).with_enum("EB", 7, member);
        let mut p = instance("A", 1, 0);
        p.exports[0].data = vec![1, 3, 7, 0, 0, 0, 0];
        let settle = |name: &str| {
            let (old, now) = (schema("Seven"), schema(name));
            settle_older(&p, &[Arc::new(Older { build: None, moves: moves(&old, &now, &HashSet::new()), schema: old })], true, &now)
        };
        assert_eq!(settle("Seven"), Ok(Settled::Same));
        assert!(settle("Other").is_err());
    }

    #[test]
    fn a_relayout_that_renames_an_enum_value_is_left_to_the_tool() {
        let schema = |i: u32, member: &str| props(&[(i, "E", "Enum<EB>")]).with_enum("EB", 7, member);
        let mut p = instance("A", 1, 0);
        p.exports[0].data = vec![1, 3, 7, 0, 0, 0, 0];
        let settle = |name: &str| {
            let (old, now) = (schema(1, "Seven"), schema(0, name));
            settle_older(&p, &[Arc::new(Older { build: None, moves: moves(&old, &now, &HashSet::new()), schema: old })], true, &now)
        };
        assert!(matches!(settle("Seven"), Ok(Settled::Moved(..))));
        assert!(settle("Other").is_err());
    }

    /// a list read as one with nothing in it
    const EMPTY: &str = "Array<Object>";

    /// a folder of its own, removed when the test ends
    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Dir {
            let d = std::env::temp_dir().join(format!("rx-engine-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&d).unwrap();
            Dir(d)
        }

        fn container(&self, name: &str, chunks: &[Chunk]) -> PathBuf {
            let utoc = self.0.join(format!("{name}.utoc"));
            crate::xtra_container_write::write(&utoc, chunks, &|_| None).unwrap();
            std::fs::write(utoc.with_extension("pak"), b"pak").unwrap();
            utoc
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    use crate::xtra_container_write::{chunk_id, package_id, Chunk, Store, PACKAGE_DATA};

    /// `p` at the path its name gives
    fn chunk(p: &Package) -> Chunk {
        let name = p.own_name().unwrap();
        Chunk { id: chunk_id(package_id(&name), PACKAGE_DATA), path: Some(format!("{}.uasset", name.replace("/Game/", "Marvel/Content/"))), data: p.write().unwrap(), store: Some(Store::default()) }
    }

    fn shared(stock: &[PathBuf], now: Schema, updated: u64, olders: Vec<Arc<Older>>) -> Shared {
        let map = std::env::temp_dir().join(format!("rx-engine-{}-{:?}.usmap", std::process::id(), std::thread::current().id()));
        std::fs::write(&map, crate::xtra_usmap_diff::tests::mapping(0)).unwrap();
        let key = aes_key();
        let count = olders.len();
        let stock = Arc::new(Index::open(stock, &key).unwrap());
        let sh = Shared {
            key,
            paks: "no such folder".into(),
            _open: Held::new(stock.clone()),
            stock,
            map: Mapping::load(&map).unwrap(),
            now, structs: Structs::new(),
            scripts: [(CLASS, (MIC.to_string(), "/Script/Engine".to_string())), (9, ("Texture2D".into(), "/Script/Engine".into()))].into_iter().collect(),
            updated,
            filter: filter(),
            older_path: Box::new(move |_, n| Ok((n < count).then(|| PathBuf::from(n.to_string())))),
            older: Mutex::new(olders.into_iter().enumerate().map(|(n, o)| (PathBuf::from(n.to_string()), Arc::new(OnceLock::from(Ok(o))))).collect()),
            named: Mutex::default(),
            moved: Mutex::default(),
            usmap: PathBuf::new(),
            effects: OnceLock::new(),
            systems: OnceLock::new(),
            layouts: OnceLock::new(),
            natives: OnceLock::from(Ok(Arc::new(crate::xtra_asset_read::Scripts::of(&[])))),
            list: OnceLock::new(), past: Mutex::default(),
            settling: Room::of(crate::xtra_container_write::MOST_HELD),
        };
        std::fs::remove_file(map).ok();
        sh
    }

    #[test]
    fn a_file_not_proven_here_goes_to_the_tool_alone_and_says_why() {
        let dir = Dir::new("declines");
        let base = |n: &str| instance(n, 0, 0);
        let texture = { let mut p = base("Texture"); p.exports[0].class = 9; p };
        let bulky = { let mut p = base("Bulk"); p.bulk = [&40u64.to_le_bytes()[..], &[0; 40]].concat(); p };
        let shaded = Chunk { store: Some(Store { shader_maps: vec![[1; 20]], ..Default::default() }), ..chunk(&base("Shaded")) };
        let renamed = Chunk { path: Some("Marvel/Content/M/Elsewhere.uasset".into()), ..chunk(&base("Renamed")) };
        let rooted = Chunk { path: Some("Content/M/Rooted.uasset".into()), ..chunk(&base("Rooted")) };
        let of_plugin = |mut p: Package| { let n = p.names.names[0].text.replace("/Game/", "/Plug/"); p.names.names[0].text = n; p };
        let plugin = Chunk { path: Some("Plug/M/Plugin.uasset".into()), ..chunk(&of_plugin(base("Plugin"))) };
        let clash = Chunk { path: Some("Content/M/Other.uasset".into()), ..chunk(&of_plugin(base("Other"))) };
        let strayed = Chunk { path: Some("Content/M/Strayed.uasset".into()), ..chunk(&of_plugin(base("Strayed"))) };
        let game_plugin = Chunk { path: Some("Marvel/Plugins/Plug/Content/M/Plugin.uasset".into()), ..plugin.clone() };
        let image = |n: &str| { let mut p = base(n); (p.exports[0].class, p.exports[0].outer) = (9, u64::MAX); p };
        let named_t = image("T_Skin");
        let plugin_t = Chunk { path: Some("Plug/M/T_Plugin.uasset".into()), ..chunk(&of_plugin(image("T_Plugin"))) };
        let twice = Chunk { path: Some("Marvel/Content/M/TWICE.uasset".into()), ..chunk(&base("Other")) };
        let large = Chunk { data: vec![0; usize::try_from(MOST).unwrap() + 1], ..chunk(&base("Large")) };
        let broken = Chunk { data: vec![0xff; 200], ..chunk(&base("Broken")) };
        let sidecar = Chunk { id: chunk_id(package_id("/Game/M/Sidecar"), 2), path: None, data: vec![1], store: None };
        let outside = Chunk { path: Some("Engine/Content/M/Outside.uasset".into()), ..chunk(&base("Outside")) };
        let library = Chunk { id: chunk_id(3, crate::xtra_container_write::SHADERS[0]), path: None, data: vec![1; 8], store: None };
        let borrowed = dir.container("borrowed", &[shaded.clone()]);
        let stock = dir.container("game", &[&["Good", "Rooted", "Bulk", "Shaded", "Sidecar", "Other"].map(|n| chunk(&base(n)))[..], &[game_plugin]].concat());
        let mods = dir.container("mod", &[
            chunk(&base("Good")), chunk(&texture), chunk(&bulky), shaded, renamed, plugin, rooted, outside, chunk(&base("Twice")), twice, large, broken, chunk(&base("Sidecar")), sidecar, chunk(&base("Added")),
            chunk(&named_t), plugin_t, chunk(&base("T_Material")), clash, strayed, library,
        ]);
        let sh = shared(&[stock], props(&[(0, LIST, EMPTY)]), 0, vec![]);
        let out = sh.read_mod(&borrowed, &AtomicBool::new(false)).unwrap();
        assert_eq!((out.taken.len(), out.rest.len()), (1, 0), "shader maps with no library of their own: {:?}", out.rest);
        let out = sh.read_mod(&mods, &AtomicBool::new(false)).unwrap();
        assert_eq!(out.taken.iter().map(|t| (t.rel.as_str(), t.relaid, t.written)).collect::<Vec<_>>(), [("Content/M/Rooted.uasset", false, false), ("Marvel/Plugins/Plug/Content/M/Plugin.uasset", false, false), ("Marvel/Content/M/Good.uasset", false, false)], "{:?}", out.rest);
        let why: HashMap<&str, &str> = out.rest.iter().map(|(r, e)| (r.rsplit('/').next().unwrap().trim_end_matches(".uasset"), e.as_str())).collect();
        for (file, reason) in [
            ("Texture", "a class a package defines"), ("Bulk", "bulk data"), ("Shaded", "a package with its own shaders"), ("Elsewhere", "a package named unlike its path"),
            ("Outside", "a path outside the game's content"), ("Twice", "a path listed twice"), ("TWICE", "a path listed twice"), ("Large", "not a material instance"),
            ("Sidecar", "bulk data"), ("Added", "a game list with a gap"), ("T_Material", "a game list with a gap"),
            ("Other", "a package named unlike its path"), ("Strayed", "a game list with a gap"),
        ] {
            assert!(why.get(file).is_some_and(|w| w.starts_with(reason)), "{file}");
        }
        assert!(why.contains_key("Broken"));
        assert_eq!(out.rest.len(), 14);
        assert_eq!(out.kept, ["Marvel/Plugins/Plug/Content/M/T_Plugin.uasset", "Marvel/Content/M/T_Skin.uasset"]);
    }

    #[test]
    fn a_material_and_the_games_copy_of_it_are_each_parsed_once() {
        use crate::xtra_zen::tests::READS;
        let dir = Dir::new("parsed");
        let files = [chunk(&instance("Good", 0, 0))];
        let (stock, mods) = (dir.container("game", &files), dir.container("mod", &files));
        let sh = shared(&[stock], props(&[(0, LIST, EMPTY)]), 0, vec![]);
        // one thread, so its count is this mod's alone
        let (out, reads) = rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap().install(|| {
            READS.with(|n| n.set(0));
            (sh.read_mod(&mods, &AtomicBool::new(false)).unwrap(), READS.with(|n| n.get()))
        });
        assert!(out.taken.len() == 1 && out.taken[0].carried.is_some(), "{:?}", out.rest);
        assert_eq!(reads, 2);
    }

    #[test]
    fn a_plugin_file_under_a_bare_root_is_carried_onto_the_games_copy_by_its_id() {
        let dir = Dir::new("unmounted");
        let of_plugin = |n: &str, at: &str| {
            let mut p = instance(n, 0, 0);
            p.names.names[0].text = p.names.names[0].text.replace("/Game/", "/Plug/");
            Chunk { path: Some(format!("{at}/{n}.uasset")), ..chunk(&p) }
        };
        let other = Chunk { data: chunk(&instance("Other", 0, 0)).data, ..of_plugin("Clash", "Marvel/Plugins/Plug/Content/M") };
        let stock = dir.container("game", &[of_plugin("Moved", "Marvel/Plugins/Plug/Content/M"), other]);
        let mods = dir.container("mod", &["Moved", "Clash", "Gone"].map(|n| of_plugin(n, "Content/M")));
        let out = shared(&[stock], props(&[(0, LIST, EMPTY)]), 0, vec![]).read_mod(&mods, &AtomicBool::new(false)).unwrap();
        assert_eq!(out.taken.iter().map(|t| (t.rel.as_str(), t.carried.is_some())).collect::<Vec<_>>(), [("Content/M/Moved.uasset", true)]);
        let mut why: Vec<_> = out.rest.iter().map(|(r, e)| (r.as_str(), e.as_str())).collect();
        why.sort_unstable();
        assert_eq!(why, [("Content/M/Clash.uasset", "a game package of another name"), ("Content/M/Gone.uasset", "a game list with a gap")]);
    }

    #[test]
    fn a_plugin_file_under_a_bare_root_is_known_by_the_rest_of_its_path() {
        for (own, lost) in [("/Plug/M/MI_A", true), ("/plug/m/mi_a", true), ("/Game/M/MI_A", false), ("/Plug/M/MI_B", false), ("/Plug/Deep/M/MI_A", false), ("MI_A", false)] {
            assert_eq!(lost_its_mount("Content/M/MI_A.uasset", own), lost, "{own}");
        }
        assert!(!lost_its_mount("Marvel/Content/M/MI_A.uasset", "/Plug/M/MI_A"));
    }

    #[test]
    fn a_file_no_step_rebuilds_is_settled_only_when_no_update_changed_its_classes() {
        let dir = Dir::new("plain");
        let of = |n: &str, class: u64| { let mut p = instance(n, 0, 0); p.exports[0].class = 1 << 62 | class; p.exports[0].outer = u64::MAX; chunk(&p) };
        let stock = dir.container("game", &[chunk(&instance("Good", 0, 0))]);
        // an animation holding a notify of a class a package defines, which the game may have dropped
        let blueprint = {
            let mut p = instance("Blueprint", 0, 0);
            p.exports[0].class = 1 << 62 | 9;
            p.exports[0].outer = u64::MAX;
            p.exports.push(crate::xtra_zen::Export { class: 2 << 62, outer: 0, ..p.exports[0].clone() });
            p.imports.push(2 << 62);
            p.public_hashes = vec![5];
            (p.imported, p.imported_numbers) = (crate::xtra_zen::tests::sample().imported, vec![0]);
            p.bundles = vec![[0, 0], [0, 1], [1, 0], [1, 1]];
            p.dep_headers.push([u32::MAX, 0, 0, 0, 0]);
            chunk(&p)
        };
        let mods = dir.container("mod", &[of("Emote", 9), of("ABP_Emote", 9), of("NS_Emote", 9), of("Table", 10), of("Notify", 11), blueprint]);
        let read_in = |told: bool, room: u64| {
            let mut sh = shared(&[stock.clone()], props(&[(0, LIST, EMPTY)]), 0, vec![]);
            sh.settling = Room::of(room);
            for (id, c) in [(9, "AnimSequence"), (10, "DataTable"), (11, "NiagaraScript")] { sh.scripts.insert(1 << 62 | id, (c.into(), "/Script/Engine".into())); }
            let made = crate::xtra_stamp::made(&mods, std::fs::metadata(&mods).unwrap().modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs());
            sh.updated = u64::MAX;
            sh.older_path = Box::new(move |t, n| { assert_eq!((t, n), (made, 0)); Ok(Some("0".into())) });
            sh.older = Mutex::new([("0".into(), Arc::new(OnceLock::from(Ok(older(1, &[(0, LIST, EMPTY)], &sh.now)))))].into());
            locked(&sh.moved).insert(Some("0".into()), Arc::new(Ok(Arc::new(if told { HashSet::new() } else { HashSet::from(["AnimSequence".to_string()]) })).into()));
            sh.read_mod(&mods, &AtomicBool::new(false)).unwrap()
        };
        let read = |told| read_in(told, crate::xtra_container_write::MOST_HELD);
        let out = read(true);
        // the updater dates an animation Blueprint against the game's by its name or class
        assert_eq!(out.plain, ["Emote", "ABP_Emote"].map(|n| (format!("Marvel/Content/M/{n}.uasset"), "AnimSequence".to_string())), "{:?}", out.rest);
        assert_eq!(out.rest.len(), 4);
        assert!(out.rest.iter().any(|(r, e)| r.ends_with("/Blueprint.uasset") && e.starts_with("a class a package defines: ")), "{:?}", out.rest);
        let out = read(false);
        assert!(out.plain.is_empty() && out.rest.iter().any(|(r, e)| r.ends_with("/Emote.uasset") && e.starts_with("a class a game update changed: ")), "{:?}", out.rest);
        let out = read_in(true, 10);
        assert!(out.rest.iter().any(|(r, e)| r.ends_with("/Table.uasset") && e.ends_with("more than can be held in memory at once")), "past the room, the tool has it: {:?}", out.rest);
    }

    #[test]
    fn mods_read_at_once_hold_no_more_than_the_room_together() {
        let room = Room::of(100);
        assert!(room.reserve([Some(60), Some(41)]).is_err(), "it would wait forever");
        let first = room.reserve([Some(60)]).unwrap();
        let beside = room.reserve([Some(40)]).unwrap();
        let (told, hears) = std::sync::mpsc::channel();
        std::thread::scope(|s| {
            s.spawn(|| { let _held = room.reserve([Some(50)]).unwrap(); told.send(()).unwrap(); });
            drop(beside);
            assert!(hears.recv_timeout(std::time::Duration::from_millis(100)).is_err(), "read before there was room");
            drop(first);
            hears.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        });
        assert_eq!(*locked(&room.used), 0);
    }

    #[test]
    fn a_file_whose_class_is_in_another_module_now_is_never_kept_as_it_is() {
        let dir = Dir::new("module");
        let id = |path: &str| crate::xtra_zen::city64(&path.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>()) & (u64::MAX >> 2) | 1 << 62;
        let (engine, umg, class) = (id("/script/engine"), id("/script/umg"), id("/script/engine/animsequence"));
        let (was, now) = (id("/script/umg/notify"), id("/script/engine/notify"));
        let of = |n: &str, import: u64| {
            let mut p = instance(n, 0, 0);
            (p.exports[0].class, p.exports[0].outer, p.exports[0].data) = (class, u64::MAX, vec![0, 1, 0, 0, 0, 0]);
            p.imports = vec![import];
            p
        };
        let gone = id("/script/umg/gone");
        let mods = dir.container("mod", &[("Old", was), ("Today", now), ("Gone", gone)].map(|(n, i)| chunk(&of(n, i))));
        let game = Dir::new("module-game");
        let stock = game.container("pakchunk0-Windows", &["Old", "Today", "Gone"].map(|n| chunk(&of(n, now))));
        let mut sh = shared(&[stock], props(&[(0, LIST, EMPTY)]), 0, vec![]);
        sh.paks = game.0.clone();
        sh.scripts.insert(class, ("AnimSequence".into(), "/Script/Engine".into()));
        let scripts = Arc::new(crate::xtra_asset_read::Scripts::of(&[(engine, "/Script/Engine", u64::MAX), (umg, "/Script/UMG", u64::MAX), (class, "AnimSequence", engine), (now, "Notify", engine)]));
        let layouts = || { let mut l = crate::xtra_update_types::tests::built(&[("AnimSequence", &[])], &[]); l.schema.scripts = scripts.clone(); l };
        let today = Arc::new(layouts());
        sh.older_path = Box::new(|_, n| Ok((n == 0).then(|| "0".into())));
        locked(&sh.moved).insert(Some("0".into()), Arc::new(Ok(Arc::new(HashSet::new())).into()));
        locked(&sh.past).insert("0".into(), Arc::new(Ok(Arc::new(Past::new(layouts(), today.clone()))).into()));
        (sh.natives, sh.layouts) = (OnceLock::from(Ok(scripts.clone())), OnceLock::from(Ok(today)));
        let out = sh.read_mod(&mods, &AtomicBool::new(false)).unwrap();
        assert!(out.rest.is_empty() && out.plain.len() == 3, "{:?}", out.rest);
        let [one] = &out.remade[..] else { panic!("{} written", out.remade.len()) };
        assert!(one.rel.ends_with("/Old.uasset") && !one.relaid);
        assert_eq!(Package::read(one.bytes.as_ref().unwrap()).unwrap().imports, [now]);
    }

    #[test]
    fn a_class_the_tool_needs_to_read_another_file_stays_with_it() {
        let s = |l: &[&str]| l.iter().map(|x| (*x).to_string()).collect::<Vec<_>>();
        let files = [(s(&["/game/b"]), "/game/a".to_string(), true), (s(&[]), "/game/b".to_string(), true), (s(&[]), "/game/c".to_string(), true), (s(&["/game/a"]), "/game/d".to_string(), false)];
        assert_eq!(needed(&files, [s(&["/Game/A", "/Game/D"])]), HashSet::from([0, 1]), "and what that one needs");
        assert!(needed(&files, [s(&["/Game/D"]), s(&[])]).is_empty(), "one that declares nothing");
    }

    #[test]
    fn a_file_stays_as_it_is_only_when_nothing_it_can_hold_moved() {
        let (anim, dropped) = (1 << 62 | 9, 1 << 62 | 77);
        let known: Scripts = [(anim, "AnimMontage"), (1 << 62 | 10, "FloatRange")].map(|(id, n)| (id, (n.to_string(), "/Script/Engine".to_string()))).into();
        let mut p = instance("Emote", 0, 0);
        (p.exports[0].class, p.exports[0].outer) = (anim, u64::MAX);
        p.exports.push(crate::xtra_zen::Export { class: dropped, outer: 0, ..p.exports[0].clone() });
        let (class, animation, classes) = plain(&p, &known, false).unwrap();
        assert!(class == "AnimMontage" && animation && classes == ["AnimMontage"], "a notify the game dropped changes nothing");
        assert!(plain(&p, &known, true).is_err(), "a notify the game dropped in a file named like an effect");
        let moved = |n: &str| HashSet::from([n.to_string()]);
        let tells = |p: &Package, n: &str| stays(p, &classes, &known, &moved(n)).is_ok();
        assert!(tells(&p, "FloatRange") && !tells(&p, "AnimMontage"));
        p.imports.push(1 << 62 | 10);
        assert!(!tells(&p, "FloatRange") && tells(&p, "Vector"), "a struct an import names");
        p.names.names.push(crate::xtra_zen::Name { text: "Vector".into(), ..p.names.names[0].clone() });
        assert!(tells(&p, "Vector"), "a name says nothing where a header tells the properties");
        p.versions = [&[0u8; 20][..]].concat();
        assert!(tells(&p, "Vector") && !tells(&p, "AnimMontage"), "versions in the header change neither");
        p.flags = TAGGED;
        assert!(!tells(&p, "Vector") && tells(&p, "Other"));
        p.names.names.push(crate::xtra_zen::Name { text: "MapProperty".into(), ..p.names.names[0].clone() });
        assert!(!tells(&p, "Other"));
        p.exports.swap(0, 1);
        assert!(plain(&p, &known, false).is_err(), "a file the tool would name by the dropped class");
    }

    /// Files copied as they are, against what the tool's relayout said of each
    #[test]
    #[ignore = "reads recorded relayouts, one JSON a mod, and the mods (RX_TOLD, RX_LIBRARY, RX_PAKS, RX_MI_USMAP)"]
    fn files_copied_as_they_are_are_those_the_relayout_leaves() {
        let var = |k: &str| PathBuf::from(std::env::var(k).expect(k));
        let sh = Shared::new(&var("RX_PAKS"), &var("RX_MI_USMAP"), filter(), before(var("RX_MI_USMAP"))).unwrap();
        let (mut dirs, mut mods) = (vec![var("RX_LIBRARY")], Vec::new());
        while let Some(d) = dirs.pop() {
            for p in std::fs::read_dir(d).unwrap().flatten().map(|e| e.path()) {
                if p.is_dir() { dirs.push(p) } else if p.extension().is_some_and(|x| x == "utoc") { mods.push(crate::xtra_vfx::original_of(&p).unwrap_or(p)) }
            }
        }
        mods.sort();
        mods.dedup();
        let (mut same, mut unlike, mut kinds) = (0, Vec::new(), std::collections::BTreeMap::<String, usize>::new());
        // files with their own proof that the tool is the one that stops or leaves them, by mod and name
        let proven = |k: &str| -> HashMap<String, serde_json::Value> { serde_json::from_slice(&std::fs::read(var(k)).unwrap()).unwrap() };
        let (stops, rewritten) = (proven("RX_STOPS"), proven("RX_RELAID"));
        let known = |name: &str, r: &str, here: &str, there: &str| here == "files" && match there {
            "failed" => stops.get(name).is_some_and(|l| l.get(r).is_some()),
            "" => rewritten.get(name).and_then(|l| l.as_array()).is_some_and(|l| l.iter().any(|x| x == r)),
            _ => false,
        };
        let mut apart = 0;
        for m in mods {
            let name = m.file_stem().unwrap().to_string_lossy().to_string();
            let Ok(b) = std::fs::read(var("RX_TOLD").join(format!("{name}.json"))) else { continue };
            let said: serde_json::Value = serde_json::from_slice(&b).unwrap();
            let list = |v: &serde_json::Value| serde_json::from_value::<HashSet<String>>(v.clone()).unwrap_or_default();
            let (asked, l) = (list(&said["asked"]), &said["layout"]);
            let Ok(out) = sh.read_mod(&m, &AtomicBool::new(false)) else { continue };
            let relaid: HashSet<&str> = out.remade.iter().filter(|r| r.relaid).map(|r| r.rel.as_str()).collect();
            let told = out.plain.iter().map(|(rel, class)| (rel, class.as_str(), if relaid.contains(rel.as_str()) { "files" } else { "" }))
                .chain(out.taken.iter().filter(|t| t.class != MIC).map(|t| (&t.rel, t.class.as_str(), if t.relaid { "files" } else { "" })))
                .chain(out.stops.iter().map(|(rel, _)| (rel, "stopped", "failed")));
            for (rel, class, here) in told {
                let r = rel.trim_end_matches(".uasset");
                if !asked.contains(r) || !l["error"].is_null() { continue }
                let there = ["files", "failed", "unread", "untold"].into_iter().find(|k| list(&l[*k]).contains(r)).unwrap_or_default();
                if here == there { same += 1; *kinds.entry(format!("{class} {here}")).or_default() += 1 } else if known(&name, r, here, there) { apart += 1 } else { unlike.push(format!("{name}: {r} ({class}) is {here:?} here and {there:?} there")) }
            }
        }
        eprintln!("[told] {same} alike, {apart} rebuilt only here with proof, {} unlike, {kinds:?}", unlike.len());
        assert!(unlike.is_empty(), "{unlike:#?}");
        assert!(same >= std::env::var("RX_FLOOR").expect("RX_FLOOR").parse().unwrap(), "too few to prove anything");
    }

    #[test]
    fn a_file_named_like_a_mesh_goes_in_as_it_is_unless_one_of_its_assets_is_rebuilt() {
        let mut p = instance("SM_A", 0, 0);
        p.exports[0].outer = 1;
        p.exports.push(crate::xtra_zen::Export { class: USER, outer: u64::MAX, ..p.exports[0].clone() });
        let of = |p: &Package, first: &str, raw: &str| goes_in(raw, p, &[(CLASS, (first.into(), String::new())), (USER, ("StaticMesh".into(), String::new()))].into());
        let raw = "Marvel/Content/M/SM_A.uasset";
        assert!(of(&p, MIC, raw) && !of(&p, MIC, "Marvel/Content/M/A.uasset"), "a part is not its asset");
        p.exports[0].outer = u64::MAX;
        assert!(of(&p, "BodySetup", raw) && !of(&p, MIC, raw), "either could name it");
        p.exports[1].class = CLASS ^ 0xF0;
        assert!(of(&p, "BodySetup", raw), "a class the game dropped");
        p.exports[1].class = 2 << 62;
        assert!(!of(&p, "BodySetup", raw), "a class a package declares");
        assert!(passes("Marvel/Content/M/SK_A_PhysicsAsset.uasset", "PhysicsAsset") && !passes("Marvel/Content/M/SK_A.uasset", MIC) && !passes("Marvel/Content/M/Phys_A.uasset", "PhysicsAsset"));
        assert!(passes("Marvel/Content/M/SK_A_Skeleton.uasset", "Skeleton"), "the updater asks no other class of a file named so");
        for c in ["AnimBlueprintGeneratedClass", "MaterialInstanceDynamic", "DataTable", "StringTable"] { assert!(!passes("Marvel/Content/M/T_A.uasset", c), "{c}") }
    }

    #[test]
    fn a_niagara_file_goes_along_only_when_every_part_of_it_is_told() {
        assert!(reads_whole(Ok((3, vec![]))).is_ok());
        assert!(reads_whole(Ok((3, vec![1]))).is_err(), "an emitter left raw can be old");
        assert!(reads_whole(Err("flags".into())).is_err());
        let mut p = instance("NS_A", 0, 0);
        (p.exports[0].class, p.exports[0].outer) = (CLASS, u64::MAX);
        let of = |class: &str, effect| plain(&p, &[(CLASS, (class.to_string(), "/Script/M".to_string()))].into(), effect).map(|t| t.0);
        assert_eq!(of("NiagaraSystem", true).as_deref(), Ok("NiagaraSystem"));
        assert_eq!(of("CurveLinearColorAtlas", true).as_deref(), Ok("CurveLinearColorAtlas"));
        assert!(of("NiagaraSystem", false).is_err(), "its name does not have the updater date it");
        assert_eq!(of("MaterialParameterCollection", true).as_deref(), Ok("MaterialParameterCollection"), "no layout is asked of it");
        for c in ["DataTable", "WidgetBlueprintGeneratedClass", MIC, "UserDefinedStruct"] { assert!(of(c, true).is_err(), "{c}") }
    }

    #[test]
    fn an_atlas_cannot_vouch_for_a_later_emitters_layout() {
        let refused = |try_older| Effect::Refused { why: String::new(), try_older };
        let atlas = || Effect::Atlas { bytes: vec![], edits: 1 };
        assert!(effects_are_final(&[atlas(), refused(false)]).is_ok());
        assert!(effects_are_final(&[refused(false), refused(true)]).is_err());
        assert!(effects_are_final(&[atlas(), refused(true)]).is_err());
        assert!(effects_are_final(&[refused(true), refused(false)]).is_err());
        assert!(effects_are_final(&[]).is_err());
        for n in ["Marvel/Content/M/NS_A.uasset", "Marvel/Content/M/ne_b.uasset", "Marvel/Content/NS_M/CurveAtlas_1.uasset"] { assert!(is_effect(n), "{n}") }
        assert!(!is_effect("Marvel/Content/NS_M/MI_A.uasset"));
    }

    #[test]
    fn a_mod_holding_a_package_with_no_path_is_left_whole_to_the_tool() {
        let dir = Dir::new("no-path");
        let good = instance("Good", 0, 0);
        let unnamed = Chunk { path: None, ..chunk(&instance("Hidden", 0, 0)) };
        let stock = dir.container("game", &[chunk(&good)]);
        let mods = dir.container("mod", &[chunk(&good), unnamed]);
        let sh = shared(&[stock], props(&[(0, LIST, EMPTY)]), 0, vec![]);
        assert_eq!(sh.read_mod(&mods, &AtomicBool::new(false)).err().as_deref(), Some("a package with no path"));
        assert_eq!(sh.read_mod(&dir.0.join("game.utoc"), &AtomicBool::new(true)).err().as_deref(), Some("stopped"));
    }

    #[test]
    fn a_mod_replaced_while_it_is_read_gives_no_answer() {
        let dir = Dir::new("replaced");
        let now = props(&[(0, LIST, EMPTY)]);
        let made = [chunk(&instance("Good", 0, 0))];
        let (stock, mods) = (dir.container("game", &made), dir.container("mod", &made));
        let mut sh = shared(&[stock], props(&[(0, LIST, EMPTY)]), u64::MAX, vec![older(1, &[(0, LIST, EMPTY)], &now)]);
        assert!(sh.read_mod(&mods, &AtomicBool::new(false)).is_ok());
        let toc = mods.clone();
        // asked for after the mod is opened
        sh.older_path = Box::new(move |_, n| {
            std::fs::write(&toc, [std::fs::read(&toc).unwrap(), vec![0]].concat()).unwrap();
            Ok((n == 0).then(|| "0".into()))
        });
        assert_eq!(sh.read_mod(&mods, &AtomicBool::new(false)).err().as_deref(), Some("the mod changed while it was read"));
    }

    #[test]
    fn a_mod_older_than_the_update_can_mix_layouts() {
        let dir = Dir::new("mixed");
        let now = props(&[(0, LIST, EMPTY), (3, "TextureParameterValues", EMPTY)]);
        let olders = vec![older(20, &[(1, LIST, EMPTY)], &now), older(10, &[(2, LIST, EMPTY)], &now)];
        let names = ["Newest", "Oldest", "Today"];
        let stock = dir.container("game", &names.map(|n| chunk(&instance(n, 0, 0))));
        let mods = dir.container("mod", &[chunk(&instance("Newest", 1, 0)), chunk(&instance("Oldest", 2, 0)), chunk(&instance("Today", 3, 0))]);
        let read = |olders| shared(&[stock.clone()], props(&[(0, LIST, EMPTY), (3, "TextureParameterValues", EMPTY)]), u64::MAX, olders).read_mod(&mods, &AtomicBool::new(false)).unwrap();
        let out = read(olders);
        let mut got: Vec<_> = out.taken.iter().map(|t| (t.rel.rsplit('/').next().unwrap(), t.relaid, t.old)).collect();
        got.sort_unstable();
        assert_eq!(got, [("Newest.uasset", true, Some(20)), ("Oldest.uasset", true, Some(10)), ("Today.uasset", false, None)], "{:?}", out.rest);
        assert_eq!(out.old_build, Some(20));
        assert_eq!(read(vec![]).rest.len(), 3, "with no older mappings the tool tells");
    }

    #[test]
    fn an_old_mod_with_a_new_date_is_told_by_its_files() {
        let dir = Dir::new("redated");
        let now = props(&[(0, LIST, EMPTY)]);
        let list = |mut p: Package, n: u8| { p.exports[0].data[2] = n; p };
        let long = |i: u8| list(instance("Long", i, 0), 9);
        let olders = || vec![older(20, &[(1, LIST, EMPTY)], &now), older(10, &[(2, LIST, EMPTY)], &now)];
        let stock = dir.container("game", &["Old", "Older", "Today", "Long"].map(|n| chunk(&instance(n, 0, 0))));
        let mods = dir.container("mod", &[chunk(&instance("Old", 1, 0)), chunk(&instance("Older", 2, 0)), chunk(&instance("Today", 0, 0)), chunk(&long(0))]);
        let read = |olders| shared(&[stock.clone()], props(&[(0, LIST, EMPTY)]), 0, olders).read_mod(&mods, &AtomicBool::new(false)).unwrap();
        let out = read(olders());
        let mut got: Vec<_> = out.taken.iter().map(|t| (t.rel.rsplit('/').next().unwrap(), t.relaid, t.old)).collect();
        got.sort_unstable();
        assert_eq!(got, [("Old.uasset", true, Some(20)), ("Older.uasset", true, Some(10)), ("Today.uasset", false, None)], "{:?}", out.rest);
        assert_eq!(out.rest.len(), 1, "one no mappings read is left to the tool");
        assert_eq!(read(vec![]).rest.len(), 3, "with no older mappings the tool tells");
    }

    #[test]
    fn overrides_unlike_the_games_are_old_only_when_the_older_reading_has_the_games() {
        let of = |fields: &[(u32, &str, &str)]| props(&[(1, "O", "Struct<MaterialInstanceBasePropertyOverrides>")]).and_class(OVERRIDES, fields);
        let (old, now) = (of(&[(0, "Two", "Bool")]), of(&[(0, "New", "Bool"), (1, "Two", "Bool")]));
        let older = Arc::new(Older { build: Some(7), moves: moves(&old, &now, &HashSet::from([OVERRIDES.to_string()])), schema: old });
        let with = |i: u8, v: u8| { let mut p = instance("A", 1, 0); p.exports[0].data = vec![1, 3, i, 3, v, 0, 0, 0, 0]; p };
        let ask = |game: Option<&Package>, olders: Option<&[Arc<Older>]>| {
            let p = with(0, 1);
            settle_newer(&p, &read_whole(&p, &now, &scripts()).unwrap(), &now, game, true, olders, &scripts())
        };
        let older = Some(std::slice::from_ref(&older));
        assert_eq!(ask(Some(&with(1, 1)), older), Ok(Settled::Moved(with(1, 1).write().unwrap(), Some(7))), "the older reading has the game's");
        assert_eq!(ask(Some(&with(1, 1)), None), Ok(Settled::Unread), "the older mappings are asked for");
        assert_eq!(ask(Some(&with(0, 1)), None), Ok(Settled::Same), "today's has them, so no older one is asked");
        assert_eq!(ask(Some(&with(1, 0)), older), Ok(Settled::Same), "neither has them: the date counts");
        assert_eq!(ask(None, None), Ok(Settled::Same));
        assert!(ask(Some(&with(1, 1)), Some(&[])).is_err(), "nothing to ask");
    }

    #[test]
    fn a_batch_gives_each_mod_once_and_reads_a_changed_one_again() {
        let dir = Dir::new("batch");
        let made = [chunk(&instance("Good", 0, 0))];
        let stock = dir.container("game", &made);
        let mods: Vec<PathBuf> = (0..5).map(|i| dir.container(&format!("mod{i}"), &made)).collect();
        let asked = Asked { paks: "p".into(), usmap: "u".into(), mappings: None, filter: filter(), generation: None };
        let batch = Arc::new(Batch::new(asked, mods.clone()));
        assert!(batch.shared.set(Ok(shared(&[stock], props(&[(0, LIST, EMPTY)]), 0, vec![]))).is_ok());
        let rels = |out: Res<ModOut>| out.unwrap().taken.into_iter().map(|t| t.rel).collect::<Vec<_>>();
        // taken before any driver runs, then never read by one
        assert_eq!(rels(batch.take(&mods[4])).len(), 1);
        let drivers: Vec<_> = (0..DRIVERS).map(|_| { let b = batch.clone(); std::thread::spawn(move || b.drive()) }).collect();
        for m in &mods[..3] {
            assert_eq!(rels(batch.take(m)).len(), 1);
        }
        drivers.into_iter().for_each(|d| d.join().unwrap());
        assert!(matches!(*locked(&batch.jobs[3].state), State::Done(_)) && matches!(*locked(&batch.jobs[4].state), State::Taken));
        assert_ne!(*locked(&batch.held), 0);
        // saved again since the list started: what was read ahead is of the old file
        dir.container("mod3", &[chunk(&instance("Good", 0, 0)), chunk(&instance("More", 0, 0))]);
        assert_eq!(batch.take(&mods[3]).unwrap().rest.len(), 1);
        batch.halt();
        assert_eq!(batch.take(&mods[3]).err().as_deref(), Some("stopped"));
    }

    #[test]
    fn finished_mods_nobody_takes_hold_the_drivers_until_the_list_stops() {
        let asked = Asked { paks: "p".into(), usmap: "u".into(), mappings: None, filter: filter(), generation: None };
        let batch = Arc::new(Batch::new(asked, [PathBuf::from("never read")]));
        *locked(&batch.held) = HELD + 1;
        let b = batch.clone();
        let driver = std::thread::spawn(move || b.drive());
        batch.halt();
        driver.join().unwrap();
        assert!(matches!(*locked(&batch.jobs[0].state), State::Waiting));
    }

    #[test]
    fn a_reader_that_panics_or_is_stopped_never_leaves_the_updater_waiting() {
        let dir = Dir::new("stopped");
        let toc = dir.container("mod", &[chunk(&instance("Good", 0, 0))]);
        let batch = Batch::new(Asked { paks: "p".into(), usmap: "u".into(), mappings: None, filter: filter(), generation: None }, [toc.clone()]);
        assert_eq!(batch.read_with(&toc, || panic!("the game's files")).err().as_deref(), Some("the reader stopped"));
        // a driver is still at it when the list is cancelled
        *locked(&batch.jobs[0].state) = State::Running;
        batch.halt();
        assert_eq!(batch.take(&toc).err().as_deref(), Some("stopped"));
    }

    #[test]
    fn a_slow_download_is_shared_holds_up_no_other_mod_and_a_stop_does_not_wait_for_it() {
        let limit = std::time::Duration::from_secs(20);
        let (stop, fetched) = (Arc::new(AtomicBool::new(false)), Arc::new(std::sync::atomic::AtomicUsize::new(0)));
        let (begun, slow_begun) = std::sync::mpsc::channel();
        let (release, gate) = std::sync::mpsc::channel::<()>();
        let (begun, gate, count) = (Mutex::new(begun), Mutex::new(gate), fetched.clone());
        // two dates share the slow mappings, a third has its own
        let list = |made: u64| Ok(vec![(PathBuf::from(if made < 3 { "slow" } else { "quick" }), made < 3)]);
        let older: Arc<OlderPath> = older_by(stop.clone(), list, move |slow: &bool| {
            if *slow {
                count.fetch_add(1, Ordering::Relaxed);
                locked(&begun).send(()).unwrap();
                locked(&gate).recv().ok()?;
            }
            Some("here".into())
        }).into();
        let ask = |made: u64| {
            let (told, answer) = std::sync::mpsc::channel();
            let older = older.clone();
            std::thread::spawn(move || told.send(older(made, 0)));
            answer
        };
        let (first, second) = (ask(1), ask(2));
        slow_begun.recv_timeout(limit).unwrap();
        assert_eq!(ask(3).recv_timeout(limit).unwrap(), Ok(Some("here".into())), "another mod's mappings");
        stop.store(true, Ordering::Relaxed);
        for waiting in [first, second] {
            assert_eq!(waiting.recv_timeout(limit).unwrap(), Err("stopped".into()));
        }
        assert_eq!(ask(3).recv_timeout(limit).unwrap(), Ok(Some("here".into())), "one already here");
        stop.store(false, Ordering::Relaxed);
        release.send(()).unwrap();
        assert_eq!(ask(2).recv_timeout(limit).unwrap(), Ok(Some("here".into())));
        assert_eq!(fetched.load(Ordering::Relaxed), 1, "one download for every mod that needs it");
    }

    /// What the tool's extract and pack change in the chunks of files an update passes through, by class
    #[test]
    #[ignore = "reads finished updates (RX_OUT, one folder a run), the mods they came from, and the game's classes (RX_MODS, RX_PAKS)"]
    fn passed_chunks_against_the_mods_own() {
        let var = |k: &str| PathBuf::from(std::env::var(k).expect(k));
        let key = aes_key();
        let scripts = crate::xtra_native_route::classes(&var("RX_PAKS"), &key).unwrap();
        let mut tally: std::collections::BTreeMap<String, (usize, String)> = Default::default();
        for run in std::env::var("RX_OUT").expect("RX_OUT").split(';').flat_map(|d| std::fs::read_dir(d).unwrap().flatten()) {
            let name = run.file_name().to_string_lossy().trim_end_matches("-run0").to_string();
            let Some(out) = std::fs::read_dir(run.path()).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "utoc")) else { continue };
            let toc = var("RX_MODS").join(format!("{name}.utoc"));
            let source = crate::xtra_vfx::original_of(&toc).unwrap_or(toc);
            let mut note = |k: String, at: &str| tally.entry(k).or_insert((0, format!("{name}: {at}"))).0 += 1;
            let (from, to) = match (crate::xtra_container_write::read(&source), crate::xtra_container_write::read(&out)) {
                (Ok(a), Ok(b)) => (a, b),
                (a, b) => { note(format!("not read: {:?} {:?}", a.err(), b.err()), ""); continue }
            };
            let class = |c: &Chunk| crate::xtra_native_route::class_ids(&c.data).and_then(|ids| ids.iter().find_map(|i| scripts.get(i)).map(|s| s.0.clone())).unwrap_or_else(|| "?".into());
            let classes: HashMap<&[u8], String> = from.iter().filter(|c| c.id[11] == PACKAGE_DATA).map(|c| (&c.id[..8], class(c))).collect();
            let packed: HashMap<_, _> = to.iter().map(|c| (c.id, c)).collect();
            for c in &from {
                let (what, at) = (classes.get(&c.id[..8]).map_or("no package", String::as_str), c.path.as_deref().unwrap_or("no path"));
                let kind = if c.id[11] == PACKAGE_DATA { "package".into() } else { format!("chunk {}", c.id[11]) };
                let how = match packed.get(&c.id) {
                    None => "gone".to_string(),
                    Some(o) => {
                        let (data, store, path) = (o.data == c.data, o.store == c.store, o.path == c.path);
                        let size = if data { "same".into() } else if o.data.len() == c.data.len() { format!("{} bytes differ", o.data.iter().zip(&c.data).filter(|(a, b)| a != b).count().min(17)) } else { "another size".into() };
                        format!("{size}{}{}", if store { "" } else { ", store differs" }, if path { "" } else { ", path differs" })
                    }
                };
                note(format!("{what} {kind}: {how}"), at);
            }
        }
        eprintln!("{tally:#?}");
    }

    fn filter() -> Filter {
        serde_json::from_value(serde_json::json!({ "includes": ["color", "emissive", "glow", "tint", "Enemy", "Emiss", "Diff"], "excludes": ["Offset", "uv", "ColorMaskChannel", "MaskColor_Enemy"] })).unwrap()
    }

    /// What a whole mods folder still leaves to the tool, by reason: how many mods hold one, how many files, and the first
    #[test]
    #[ignore = "reads a mods folder and the game's containers (RX_LIBRARY, RX_PAKS, RX_MI_USMAP)"]
    fn what_a_library_leaves_to_the_tool() {
        let var = |k: &str| PathBuf::from(std::env::var(k).expect(k));
        let sh = Shared::new(&var("RX_PAKS"), &var("RX_MI_USMAP"), filter(), before(var("RX_MI_USMAP"))).unwrap();
        let mut mods: Vec<PathBuf> = std::fs::read_dir(var("RX_LIBRARY")).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "utoc")).collect();
        mods.sort();
        let mut why = std::collections::BTreeMap::<String, (HashSet<usize>, usize, String)>::new();
        let (mut whole, mut alone) = (0, std::collections::BTreeMap::<Vec<String>, usize>::new());
        for (i, m) in mods.iter().enumerate() {
            let source = crate::xtra_vfx::original_of(m).unwrap_or(m.clone());
            let name = m.file_stem().unwrap().to_string_lossy().to_string();
            let t = std::time::Instant::now();
            let rest = sh.read_mod(&source, &AtomicBool::new(false)).map_or_else(|e| vec![(String::new(), format!("the mod: {e}"))], |o| o.rest);
            if t.elapsed().as_millis() > 1000 { eprintln!("[slow] {name}: {:?}", t.elapsed()) }
            whole += usize::from(rest.is_empty());
            let mut kinds: Vec<String> = Vec::new();
            for (rel, e) in rest {
                let e: String = e.split(['#', '[']).next().unwrap_or_default().chars().take(110).collect();
                if !kinds.contains(&e) { kinds.push(e.clone()) }
                let at = why.entry(e).or_insert_with(|| (HashSet::new(), 0, format!("{name}:{rel}")));
                at.0.insert(i);
                at.1 += 1;
            }
            kinds.sort();
            if !kinds.is_empty() { *alone.entry(kinds).or_default() += 1 }
        }
        let mut why: Vec<_> = why.into_iter().map(|(e, (m, n, at))| (m.len(), n, e, at)).collect();
        why.sort_by(|a, b| b.cmp(a));
        for (m, n, e, at) in &why { eprintln!("[left] {m} mods, {n} files: {e} | {at}") }
        let mut alone: Vec<_> = alone.into_iter().map(|(k, n)| (n, k)).collect();
        alone.sort_by(|a, b| b.cmp(a));
        for (n, k) in alone.iter().take(40) { eprintln!("[together] {n} mods: {}", k.join(" + ")) }
        eprintln!("[whole] {whole} of {} mods need no tool to read", mods.len());
        assert!(!mods.is_empty());
    }

    /// Each kept mapping read for the material classes alone says what the whole mapping says of them
    #[test]
    #[ignore = "reads every kept mapping (RX_MI_USMAP)"]
    fn a_part_of_a_mapping_reads_as_the_whole_one() {
        let today = PathBuf::from(std::env::var("RX_MI_USMAP").expect("RX_MI_USMAP"));
        let map = Mapping::load(&today).unwrap();
        let (now, structs) = Schema::with_structs(&map).unwrap();
        let mut read = 0;
        for p in std::fs::read_dir(today.parent().unwrap()).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "usmap")) {
            let older = Older::load(&p, &structs, &now).unwrap();
            let m = Mapping::load(&p).unwrap();
            let whole = Schema::from_whole(&m).unwrap();
            assert!(older.schema.same(&whole), "{}", p.display());
            let moved = crate::xtra_usmap_diff::moved_between(&m, &map).unwrap();
            assert!(older.moves.len() > 10 && older.moves.iter().all(|(t, x)| x.moved == moved.contains(t)), "{}", p.display());
            read += 1;
        }
        eprintln!("[mappings] {read} read both ways");
        assert!(read > 8);
    }

    /// Every KO prompt of a mods folder comes out read whole, with each color the mod gave it
    #[test]
    #[ignore = "reads a mods folder and the game's containers (RX_LIBRARY, RX_PAKS, RX_MI_USMAP)"]
    fn ko_prompts_keep_their_colors() {
        let var = |k: &str| PathBuf::from(std::env::var(k).expect(k));
        let sh = Shared::new(&var("RX_PAKS"), &var("RX_MI_USMAP"), filter(), before(var("RX_MI_USMAP"))).unwrap();
        let ko = |rel: &str| crate::xtra_vfx::is_ko_prompt(&rel.rsplit('/').next().unwrap_or_default().to_lowercase());
        let colors = |b: &[u8]| crate::xtra_update_carry::colors(&crate::xtra_asset_read::Pkg::read(b).ok_or("a header")?, sh.layouts()?, &filter());
        let (mut mods, mut given, mut unread) = (0, 0, Vec::new());
        for m in std::fs::read_dir(var("RX_LIBRARY")).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "utoc")) {
            let source = crate::xtra_vfx::original_of(&m).unwrap_or(m.clone());
            let Ok(index) = Index::open([&source], &sh.key) else { continue };
            let Some(files) = index.containers()[0].files() else { continue };
            if !files.iter().any(|f| ko(&f.raw)) { continue }
            mods += 1;
            let name = m.file_stem().unwrap().to_string_lossy().to_string();
            let out = sh.read_mod(&source, &AtomicBool::new(false)).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(out.rest.iter().all(|r| !ko(&r.0)), "{name}: {:?}", out.rest);
            for t in out.taken.iter().filter(|t| ko(&t.rel) && !t.bytes.is_empty()) {
                let after: HashMap<String, [f32; 4]> = colors(&t.bytes).unwrap_or_else(|e| panic!("{name}:{}: {e}", t.rel)).into_iter().map(|c| (c.path, c.rgba)).collect();
                let mine = index.containers()[0].read_entry(files.iter().find(|f| f.raw == t.rel).unwrap().entry, &sh.key).unwrap();
                match colors(&mine) {
                    Ok(before) => for c in before {
                        let Some(now) = after.get(&c.path) else { continue };
                        assert!(*now == c.rgba, "{name}:{} {}: {now:?}, the mod's is {:?}", t.rel, c.path, c.rgba);
                        given += 1;
                    },
                    Err(e) => unread.push(format!("{name}:{}: {e}", t.rel)),
                }
            }
        }
        eprintln!("[ko] {mods} mods, {given} colors kept, mods of an older layout not compared: {unread:#?}");
        assert!(mods > 0 && given > 0);
    }

    /// Each kept run's mod read from the file its update starts from, against the JSON route's carry of the files the tool extracted and relaid
    #[test]
    #[ignore = "reads the kept runs, their mods' containers, and the game's (RX_FIXTURES, RX_MODS, RX_PAKS, RX_GAME_JSON, RX_MI_USMAP)"]
    fn originals_carry_as_the_tool_route_does() {
        type Tally = std::collections::BTreeMap<String, (usize, String)>;
        let var = |k: &str| PathBuf::from(std::env::var(k).expect(k));
        let (mods, paks, game_json) = (var("RX_MODS"), var("RX_PAKS"), var("RX_GAME_JSON"));
        let sh = Shared::new(&paks, &var("RX_MI_USMAP"), filter(), before(var("RX_MI_USMAP"))).unwrap();
        let stop = AtomicBool::new(false);
        let (mut all, mut from_original, mut relaid, mut plain, mut told) = (Tally::new(), 0, 0, 0, 0);
        for root in std::env::var("RX_FIXTURES").unwrap().split(';') {
            for run in std::fs::read_dir(root).unwrap().flatten() {
                let name = run.file_name().to_string_lossy().to_string();
                let (utoc, json) = (mods.join(format!("{name}.utoc")), run.path().join("mod_json"));
                if !utoc.exists() || !json.exists() {
                    continue;
                }
                let original = crate::xtra_vfx::original_of(&utoc);
                let source = original.clone().unwrap_or(utoc);
                let t = std::time::Instant::now();
                let out = match sh.read_mod(&source, &stop) {
                    Ok(o) => o,
                    Err(e) => { eprintln!("{name}: not read here: {e}"); continue }
                };
                let took = t.elapsed();
                let mut tally = Tally::new();
                let results: Vec<(String, String)> = out.taken.par_iter().filter(|t| t.class == MIC).map(|t| {
                    let rel = t.rel.replace(".uasset", ".json");
                    let Some(m) = read_json(&json.join(&rel)) else { return (rel, "taken: the kept run has no JSON of it".into()) };
                    let gj = read_json(&game_json.join(&rel)).or_else(|| std::env::var("RX_GAME_JSON_ALSO").ok().and_then(|d| read_json(&PathBuf::from(d).join(&rel))));
                    let Some(carried) = &t.carried else {
                        let same = t.params == crate::xtra_carry::param_count(&m, &sh.filter);
                        return (rel, if !same { "DIFFER: edits of its own file" } else if gj.is_some() { "DIFFER: the game has a copy" } else { "same, own" }.into());
                    };
                    let Some(mut gj) = gj else { return (rel, "taken: no game JSON".into()) };
                    let game = sh.stock.package(&game_rel(&t.rel), &sh.key).unwrap();
                    // Carried has no Clone: its JSON is what the route sees of it
                    let carried = match carried {
                        Carried::Done { key, changed, notes } => Carried::Done { key: key.clone(), changed: changed.clone(), notes: notes.clone() },
                        Carried::Swapped { key, extra } => Carried::Swapped { key: key.clone(), extra: extra.clone() },
                        Carried::GameUnread { key } => Carried::GameUnread { key: key.clone() },
                    };
                    let outcome = against_json(&t.rel, &m, &mut gj, &game, Ok((carried, t.written.then(|| t.bytes.clone()), t.params)), &sh.now, &sh.scripts, &sh.filter);
                    (rel, outcome)
                }).collect();
                let n = out.taken.iter().filter(|t| t.relaid).count();
                relaid += n;
                plain += out.plain.len();
                told += out.effects.as_ref().map_or(0, |e| e.files.len());
                let same = results.iter().filter(|r| r.1.starts_with("same")).count();
                from_original += if original.is_some() { same } else { 0 };
                for (rel, k) in results.into_iter().chain(out.rest.into_iter().map(|(r, e)| (r, format!("rest: {e}")))) {
                    for t in [&mut tally, &mut all] {
                        t.entry(k.clone()).or_insert((0, format!("{name}:{rel}"))).0 += 1;
                    }
                }
                eprintln!("{name}: from its original {}, {n} relaid, older build {:?}, {took:?} {tally:#?}", original.is_some(), out.old_build);
            }
        }
        eprintln!("all: {all:#?}");
        let count = |p: &str| all.iter().filter(|(k, _)| k.starts_with(p)).map(|(_, t)| t.0).sum::<usize>();
        eprintln!("same {}, from originals {from_original}, relaid {relaid}, plain {plain}, Niagara {told}, differ {}, rest {}", count("same"), count("DIFFER"), count("rest"));
        assert_eq!(count("DIFFER"), 0);
        // files with no kept JSON, such as those whose values name themselves, are compared by the finished packs alone
        assert!(count("taken") <= 1179, "{} files compared with nothing", count("taken"));
        // the tool route relaid what this did, over the runs that kept their relayout
        assert!(count("same") >= 3100 && from_original >= 2300 && relaid >= 2300 && plain >= 700 && told >= 500, "too few to prove the engine");
    }
}
