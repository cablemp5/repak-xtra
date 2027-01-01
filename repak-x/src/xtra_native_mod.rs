//! The Mod Updater's carry for material instances read straight from the mod's container and the game's, by xtra_carry.rs's rules.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::xtra_carry::{Carried, Filter};
use crate::xtra_mi_read::Schema;
use crate::xtra_scan_pass::{read_tagged, tag, Named, Tags};
use crate::xtra_zen::{cooked, export_hash, instance, Package, Prop, Props, Val, Values, TAGGED};
use crate::xtra_zen_write::{Scripts, Writer, CITY_HASH};

type Res<T> = Result<T, String>;

const MIC: &str = "MaterialInstanceConstant";
const LISTS: [&str; 3] = ["ScalarParameterValues", "VectorParameterValues", "TextureParameterValues"];
const NULL: u64 = u64::MAX;

fn ensure(ok: bool, why: &str) -> Res<()> {
    if ok { Ok(()) } else { Err(why.into()) }
}

/// An object another package exports: where it is, its name, and its class.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Obj {
    pub(crate) package: String,
    pub(crate) object: String,
    pub(crate) class: String,
}

enum Imp {
    Script(String, String),
    Object(Obj),
}

type Game<'a> = dyn Fn(&str) -> Res<Option<Arc<Package>>> + Sync + 'a;

/// The packages imports name, the mod's own first: each read once.
pub(crate) struct Packages<'a> {
    find: &'a (dyn Fn(&str) -> Option<Vec<u8>> + Sync),
    /// where a package the mod lacks is read, kept by whoever gives it
    game: Option<&'a Game<'a>>,
    pub(crate) scripts: &'a Scripts,
    kept: Mutex<HashMap<String, Res<Option<Arc<Package>>>>>,
}

fn imported_name(p: &Package, i: usize) -> Option<String> {
    let (n, num) = (p.imported.names.get(i)?, *p.imported_numbers.get(i)?);
    Some(if num == 0 { n.text.clone() } else { format!("{}_{}", n.text, num - 1) })
}

impl<'a> Packages<'a> {
    #[cfg(test)]
    pub(crate) fn new(find: &'a (dyn Fn(&str) -> Option<Vec<u8>> + Sync), scripts: &'a Scripts) -> Packages<'a> {
        Packages { find, game: None, scripts, kept: Mutex::new(HashMap::new()) }
    }

    /// The mod's packages, then the game's.
    pub(crate) fn over(find: &'a (dyn Fn(&str) -> Option<Vec<u8>> + Sync), game: &'a Game<'a>, scripts: &'a Scripts) -> Packages<'a> {
        Packages { find, game: Some(game), scripts, kept: Mutex::new(HashMap::new()) }
    }

    /// the package a path names, None when neither the mod nor the game has it
    fn package(&self, path: &str) -> Res<Option<Arc<Package>>> {
        if let Some(p) = self.kept.lock().unwrap_or_else(|e| e.into_inner()).get(path) {
            return p.clone();
        }
        let p = match ((self.find)(path), self.game) {
            (Some(b), _) => Package::read(&b).map(|p| Some(Arc::new(p.header_only()))).map_err(|e| format!("{path} could not be read: {e}")),
            (None, Some(game)) => game(path),
            (None, None) => Ok(None),
        };
        self.kept.lock().unwrap_or_else(|e| e.into_inner()).insert(path.into(), p.clone());
        p
    }

    /// what an import of `p` names, told from the package it imports
    #[allow(clippy::cast_possible_truncation)] // the index fields are 30 and 32 bits
    fn import(&self, p: &Package, k: i32) -> Res<Imp> {
        let id = usize::try_from(-i64::from(k) - 1).ok().and_then(|i| p.imports.get(i)).copied().ok_or("an import index")?;
        match id >> 62 {
            1 => self.scripts.get(&id).map(|(n, m)| Imp::Script(n.clone(), m.clone())).ok_or_else(|| "a script object the game lacks".into()),
            2 if id != NULL => {
                let pkg = imported_name(p, ((id >> 32) & 0x3fff_ffff) as usize).ok_or("an imported package")?;
                let at = (id & 0xffff_ffff) as usize;
                let hash = *p.public_hashes.get(at).ok_or("a public hash")?;
                // the tool's stand-ins for an object it cannot find, as ZenToLegacyConverter picks them
                let Some(t) = self.package(&pkg)? else {
                    return Ok(Imp::Object(Obj { package: pkg, object: format!("Export_{at}"), class: "Object".into() }));
                };
                let e = match t.exports.iter().find(|e| e.public_hash == hash) {
                    Some(e) => {
                        ensure(e.outer == NULL, "an import inside another object")?;
                        ensure(t.name_of(e.name).is_some_and(|n| export_hash(&n) == hash), "an export named unlike its hash")?;
                        e
                    }
                    None if t.exports.len() == 1 => &t.exports[0],
                    None => match t.exports.get(at) {
                        Some(e) => e,
                        None => return Ok(Imp::Object(Obj { package: pkg, object: format!("Export_{at}"), class: "Object".into() })),
                    },
                };
                let object = t.name_of(e.name).ok_or("an export's name")?;
                let (class, _) = self.scripts.get(&e.class).ok_or("an object of a class a package defines")?;
                Ok(Imp::Object(Obj { package: pkg, object, class: class.clone() }))
            }
            _ => Err("an import of nothing".into()),
        }
    }

    /// An imported object's package, each object that holds it, and itself, as their hashes.
    fn holders(&self, p: &Package, id: u64) -> Res<Vec<String>> {
        let pkg = imported_name(p, usize::try_from((id >> 32) & 0x3fff_ffff).map_err(|_| "an import index")?).ok_or("an imported package")?;
        let hash = *usize::try_from(id & 0xffff_ffff).ok().and_then(|i| p.public_hashes.get(i)).ok_or("a public hash")?;
        let mut path = vec![format!("#{hash:x}")];
        if let Some(t) = self.package(&pkg)? {
            let mut e = t.exports.iter().find(|e| e.public_hash == hash).ok_or("an object its package lacks")?;
            while e.outer != NULL {
                ensure(e.outer >> 62 == 0 && path.len() < 64, "an object held by another package's")?;
                e = usize::try_from(e.outer).ok().and_then(|i| t.exports.get(i)).ok_or("an object's holder")?;
                path.push(if e.public_hash == 0 { t.name_of(e.name).ok_or("an export's name")? } else { format!("#{:x}", e.public_hash) });
            }
        }
        path.push(pkg);
        path.reverse();
        Ok(path)
    }

    /// The packages `p` imports from in the order the tool's extract lists them: an import keeps its place, and what holds it fills the empty places as it is met.
    pub(crate) fn listed(&self, p: &Package, natives: &crate::xtra_asset_read::Scripts) -> Res<Vec<String>> {
        let mut rows: Vec<Vec<String>> = Vec::new();
        let mut at: HashMap<Vec<String>, usize> = HashMap::new();
        // an object's row, after those of all that hold it
        let mut row = |path: &[String]| {
            (1..=path.len()).map(|n| *at.entry(path[..n].to_vec()).or_insert_with_key(|k| { rows.push(k.clone()); rows.len() - 1 })).last()
        };
        let mut own: Vec<Option<usize>> = Vec::with_capacity(p.imports.len());
        for &id in &p.imports {
            let path = match id >> 62 {
                _ if id == NULL => { own.push(None); continue }
                1 => natives.path(id).ok_or("a script object the game lacks")?.into_iter().map(String::from).collect(),
                2 => self.holders(p, id)?,
                _ => return Err("an import of nothing".into()),
            };
            own.push(row(&path));
        }
        // a class, a parent, or a template outside the import table gets a row too
        let known: std::collections::HashSet<u64> = p.imports.iter().copied().collect();
        ensure(p.exports.iter().flat_map(|e| [e.class, e.super_index, e.template]).all(|id| id == NULL || id >> 62 == 0 || known.contains(&id)), "an object its imports do not list")?;
        let placed: std::collections::HashSet<usize> = own.iter().flatten().copied().collect();
        let mut free = (0..rows.len()).filter(|r| !placed.contains(r));
        let mut order: Vec<usize> = own.iter().filter_map(|o| o.or_else(|| free.next())).collect();
        order.extend(free);
        Ok(order.into_iter().filter(|r| rows[*r].len() == 1).map(|r| rows[r][0].clone()).collect())
    }

    /// `extra`, some of the packages `p` names, as the tool's extract lists them. One no import is in is only loaded early, which the tool does not count.
    pub(crate) fn in_order<'s>(&self, p: &Package, natives: impl FnOnce() -> Res<&'s crate::xtra_asset_read::Scripts>, mut extra: Vec<String>) -> Res<Vec<String>> {
        if let [one] = extra.as_slice() {
            let used = |id: &u64| *id != NULL && id >> 62 == 2 && usize::try_from((id >> 32) & 0x3fff_ffff).ok().and_then(|i| imported_name(p, i)).as_ref() == Some(one);
            ensure(one.starts_with("/Script/") || p.imports.iter().any(used), "a package only loaded early")?;
        } else if !extra.is_empty() {
            let listed = self.listed(p, natives()?)?;
            let at: HashMap<&str, usize> = listed.iter().enumerate().map(|(i, n)| (n.as_str(), i)).collect();
            ensure(extra.iter().all(|e| at.contains_key(e.as_str())), "a package only loaded early")?;
            extra.sort_by_key(|e| at[e.as_str()]);
        }
        Ok(extra)
    }

    /// The name the tool's extract gives a class of another package.
    pub(crate) fn class_name(&self, p: &Package, class: u64) -> Res<String> {
        let at = p.imports.iter().position(|id| *id == class).and_then(|i| i32::try_from(i).ok()).ok_or("an object its imports do not list")?;
        self.named(p, -at - 1).map(|n| n.0)
    }

    pub(crate) fn named(&self, p: &Package, k: i32) -> Res<(String, String)> {
        Ok(match self.import(p, k)? {
            Imp::Script(n, m) => (n, m),
            Imp::Object(o) => (o.object, o.package),
        })
    }

    /// every package `p` imports from, as its legacy imports list them
    fn imported(&self, p: &Package) -> Vec<String> {
        let mut out: Vec<String> = (0..p.imported.names.len()).filter_map(|i| imported_name(p, i)).collect();
        for m in p.imports.iter().filter(|id| **id >> 62 == 1).filter_map(|id| self.scripts.get(id)).map(|(_, m)| m) {
            if !out.contains(m) {
                out.push(m.clone());
            }
        }
        out
    }
}

fn field<'a>(ps: &'a Props, name: &str) -> Option<&'a Prop> {
    ps.props.iter().find(|p| p.name == name)
}

fn raw_i32(v: &Val) -> Res<i32> {
    match v {
        Val::Raw(b) => Ok(i32::from_le_bytes(b.as_slice().try_into().map_err(|_| "an int")?)),
        _ => Err("an int".into()),
    }
}

/// (name, association, index), defaulted as xtra_carry.rs compares them; `game`: the tool's spelling of a zero association is not known
fn param_id(p: &Package, e: &Props, s: &Schema, game: bool) -> Res<Option<(String, String, i64)>> {
    let Some(info) = field(e, "ParameterInfo") else { return Ok(None) };
    let Some(Val::Struct(info)) = &info.val else { return Err("a parameter without its info".into()) };
    let Some(n) = field(info, "Name") else { return Ok(None) };
    let Some(Val::Raw(b)) = &n.val else { return Err("a parameter named None".into()) };
    let name = p.name_of(u64::from_le_bytes(b.as_slice().try_into().map_err(|_| "a name")?)).ok_or("a parameter name")?;
    let association = match field(info, "Association") {
        None => "GlobalParameter".to_string(),
        Some(a) => {
            let v = match &a.val {
                Some(Val::Raw(b)) if b.len() == 1 => b[0],
                None if !game => 0,
                _ => return Err("an association the tool may spell another way".into()),
            };
            let en = a.t.strip_prefix("Enum<").and_then(|r| r.strip_suffix('>')).ok_or("an association type")?;
            s.enum_members(en).and_then(|m| m.iter().rfind(|(x, _)| *x == u64::from(v))).map(|(_, n)| n.to_string()).ok_or("an association member")?
        }
    };
    let index = match field(info, "Index") {
        None => -1,
        Some(Prop { val: None, .. }) => 0,
        Some(Prop { val: Some(v), .. }) => i64::from(raw_i32(v)?),
    };
    Ok(Some((name, association, index)))
}

/// What xtra_mi_read reads of a mod's file, so the JSON route had its decode and not the tool's
fn mi_readable(ps: &Props) -> Res<()> {
    for p in &ps.props {
        let t = p.t;
        let zero_ok = matches!(t, "Bool" | "Int" | "Float" | "Object" | "Struct<Guid>" | "Struct<LinearColor>") || t.starts_with("Enum<");
        ensure(p.val.is_some() || zero_ok, "a zero value xtra_mi_read declines")?;
        let ok = matches!(t, "Bool" | "Int" | "UInt32" | "Float" | "Object" | "Name" | "Struct<Guid>" | "Struct<LinearColor>" | "Array<Object>") || (t.starts_with("Enum<") && !t.contains(',')) || t.starts_with("Struct<") || t.starts_with("Array<Struct<");
        ensure(ok, "a type xtra_mi_read declines")?;
        if let Some(Val::Raw(b)) = &p.val {
            if t == "Float" {
                let f = f32::from_le_bytes(b.as_slice().try_into().map_err(|_| "a float")?);
                ensure(!f.is_nan() || f.to_bits() == f32::NAN.to_bits(), "a NaN the JSON spells another way")?;
            }
            if t == "Bool" {
                ensure(b.first().is_some_and(|x| *x <= 1), "a bool")?;
            }
        }
        match &p.val {
            Some(Val::Struct(inner)) if !matches!(t, "Struct<Guid>" | "Struct<LinearColor>") => mi_readable(inner)?,
            Some(Val::Array(items)) => {
                for i in items {
                    if let Val::Struct(inner) = i {
                        mi_readable(inner)?;
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

enum Tex {
    Plain,
    Unportable,
    Ref(Obj),
}

/// What a parameter of the mod puts in the game's list.
#[derive(Clone, PartialEq)]
enum Entry {
    /// all the mod stores of it
    Whole(Props),
    /// its value alone, from a file whose values name themselves. None: the game's stays
    Value(Option<Option<Val>>),
}

struct Param {
    list: &'static str,
    id: (String, String, i64),
    entry: Entry,
    tex: Tex,
    /// the mod's dependency lists its texture is in, in a zen package's order
    deps: [bool; 4],
}

/// an export's four dependency lists
fn dep_lists(p: &Package, e: usize) -> Res<[Vec<i32>; 4]> {
    let h = p.dep_headers.get(e).ok_or("dependencies")?;
    let mut at = if h[0] == u32::MAX { 0 } else { h[0] as usize };
    let mut out: [Vec<i32>; 4] = Default::default();
    for (c, list) in out.iter_mut().enumerate() {
        let n = h[c + 1] as usize;
        *list = p.dep_entries.get(at..at + n).ok_or("dependencies")?.to_vec();
        at += n;
    }
    Ok(out)
}

#[allow(clippy::cast_possible_truncation)] // far under 4G entries
fn set_deps(p: &mut Package, lists: &[[Vec<i32>; 4]]) {
    let (mut heads, mut entries) = (Vec::new(), Vec::new());
    for l in lists {
        let first = entries.len();
        let mut h = [0u32; 5];
        for (c, list) in l.iter().enumerate() {
            entries.extend(list);
            h[c + 1] = list.len() as u32;
        }
        h[0] = if entries.len() == first { u32::MAX } else { first as u32 };
        heads.push(h);
    }
    (p.dep_headers, p.dep_entries) = (heads, entries);
}

fn lists(main: &Props) -> HashMap<&'static str, Vec<Props>> {
    let mut out = HashMap::new();
    for l in LISTS {
        match field(main, l).map(|p| &p.val) {
            Some(Some(Val::Array(items))) => {
                out.insert(l, items.iter().filter_map(|i| if let Val::Struct(s) = i { Some(s.clone()) } else { None }).collect());
            }
            Some(None) => {
                out.insert(l, Vec::new());
            }
            _ => {}
        }
    }
    out
}

fn mod_params(m: &Package, at: usize, main: &Props, s: &Schema, filter: &Filter, packs: &Packages<'_>) -> Res<Vec<Param>> {
    let deps = dep_lists(m, at)?;
    let mut out = Vec::new();
    for list in LISTS {
        let Some(l) = field(main, list) else { continue };
        let Some(Val::Array(items)) = &l.val else { return Err("a zero parameter list".into()) };
        for item in items {
            let Val::Struct(entry) = item else { return Err("a parameter that is not a struct".into()) };
            let Some(id) = param_id(m, entry, s, false)? else { continue };
            if filter.excluded(&id.0) {
                continue;
            }
            let (mut tex, mut dep) = (Tex::Plain, [false; 4]);
            if list == "TextureParameterValues" {
                if let Some(Prop { val: Some(v), .. }) = field(entry, "ParameterValue") {
                    let k = raw_i32(v)?;
                    if k > 0 {
                        tex = Tex::Unportable;
                    } else if k < 0 {
                        let Imp::Object(o) = packs.import(m, k)? else { return Err("a texture that is a script object".into()) };
                        dep = [0, 1, 2, 3].map(|c| deps[c].contains(&k));
                        tex = Tex::Ref(o);
                    }
                }
            }
            ensure(!entry.props.is_empty(), "a parameter with nothing serialized")?;
            out.push(Param { list, id, entry: Entry::Whole(entry.clone()), tex, deps: dep });
        }
    }
    Ok(out)
}

/// Whether these values may hold a color: a struct kept as its bytes, or one that wraps it.
fn colored(tags: &Tags) -> bool {
    tags.iter().any(|(_, kind, v)| {
        let items = if let Named::List(items) = v { items.as_slice() } else { std::slice::from_ref(v) };
        items.iter().any(|v| match v {
            Named::Struct(ty, inner) => ty == "SlateColor" || colored(inner),
            Named::Raw(b) => kind == "StructProperty" || b.len() == 16,
            _ => false,
        })
    })
}

/// `mod_params` of a file whose values name themselves.
fn tagged_params(m: &Package, at: usize, tags: &Tags, filter: &Filter, packs: &Packages<'_>) -> Res<Vec<Param>> {
    let deps = dep_lists(m, at)?;
    let mut out = Vec::new();
    for list in LISTS {
        let items = match tag(tags, list) {
            None => continue,
            Some(Named::List(items)) => items,
            _ => return Err("a parameter list".into()),
        };
        for item in items {
            let Named::Struct(_, entry) = item else { return Err("a parameter that is not a struct".into()) };
            let info = match tag(entry, "ParameterInfo") {
                None => continue,
                Some(Named::Struct(_, info)) => info,
                _ => return Err("a parameter's info".into()),
            };
            let name = match tag(info, "Name") {
                None => continue,
                Some(Named::Name(name)) => name.clone(),
                _ => return Err("a parameter's name".into()),
            };
            // the tool gives a byte's member apart from its value, so the JSON carry takes any for the global one
            ensure(info.iter().all(|t| t.0 != "Association" || t.1 == "ByteProperty"), "an association the tool may spell another way")?;
            let index = match tag(info, "Index") {
                None => -1,
                Some(Named::Raw(b)) => i64::from(i32::from_le_bytes(b.as_slice().try_into().map_err(|_| "an index")?)),
                _ => return Err("a parameter's index".into()),
            };
            if filter.excluded(&name) {
                continue;
            }
            let id = (name, "GlobalParameter".to_string(), index);
            ensure(!out.iter().any(|p: &Param| p.list == list && p.id == id), "a parameter named twice")?;
            let (mut tex, mut dep) = (Tex::Plain, [false; 4]);
            let value = match (list, tag(entry, "ParameterValue")) {
                (_, None) => None,
                ("TextureParameterValues", Some(Named::Raw(b))) if b.len() == 4 => {
                    let k = raw_i32(&Val::Raw(b.clone()))?;
                    if k > 0 {
                        tex = Tex::Unportable;
                    } else if k < 0 {
                        let Imp::Object(o) = packs.import(m, k)? else { return Err("a texture that is a script object".into()) };
                        dep = [0, 1, 2, 3].map(|c| deps[c].contains(&k));
                        tex = Tex::Ref(o);
                    }
                    Some((k != 0).then(|| Val::Raw(b.clone())))
                }
                ("ScalarParameterValues" | "VectorParameterValues", Some(Named::Raw(b))) if b.len() == if list == "ScalarParameterValues" { 4 } else { 16 } => {
                    let floats: Vec<f32> = b.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
                    ensure(floats.iter().all(|f| f.is_finite() && (floats.len() > 1 || f.to_bits() != 0x8000_0000)), "a float that is not finite, or negative zero")?;
                    // a color of zeroes is stored whole, a zero number only marked
                    Some((floats.len() > 1 || floats[0] != 0.0).then(|| Val::Raw(b.clone())))
                }
                _ => return Err("a parameter's value".into()),
            };
            out.push(Param { list, id, entry: Entry::Value(value), tex, deps: dep });
        }
    }
    Ok(out)
}

/// where the carry puts an entry: the game's own, or a mod parameter's
#[derive(Clone)]
enum Slot {
    Game(Props, Option<(String, String, i64)>),
    /// the game's entry it goes into when the mod gives a value alone
    Mod(usize, Option<Props>),
}

/// Each export's values, with where the material instance is among them.
fn values(p: &Package, s: &Schema, packs: &Packages<'_>) -> Res<(usize, Vec<Values>)> {
    cooked(p.flags)?;
    let (main, classes) = instance(p, packs.scripts)?;
    Ok((main, p.exports.iter().zip(classes).map(|(e, class)| Values::read(&e.data, class, s)).collect::<Res<_>>()?))
}

fn edits(m: &Package, s: &Schema, packs: &Packages<'_>, filter: &Filter) -> Res<Vec<Param>> {
    if m.flags == TAGGED {
        let (at, classes) = instance(m, packs.scripts)?;
        ensure(classes.iter().filter(|c| **c == MIC).count() == 1, "two material instances")?;
        let tags = read_tagged(&m.exports[at].data, &m.names.names)?;
        // without a parameter list the JSON carry takes the file's colors instead
        ensure(LISTS.iter().any(|l| tag(&tags, l).is_some()) || !colored(&tags), "a color outside the parameter lists")?;
        return tagged_params(m, at, &tags, filter, packs);
    }
    let (at, values) = values(m, s, packs)?;
    values.iter().filter(|v| v.props.ty == MIC).try_for_each(|v| mi_readable(&v.props))?;
    let main = &values[at].props;
    ensure(LISTS.iter().any(|l| field(main, l).is_some()), "a material instance without parameters")?;
    mod_params(m, at, main, s, filter, packs)
}

/// A vector parameter's name and its red, green, and blue: the updater's row shows the ones that are colors.
pub(crate) type Paint = (String, [f32; 3]);

fn paints(params: &[Param]) -> Vec<Paint> {
    params.iter().filter(|p| p.list == "VectorParameterValues").filter_map(|p| {
        let value = match &p.entry {
            Entry::Whole(props) => field(props, "ParameterValue")?.val.as_ref()?,
            Entry::Value(v) => v.as_ref()?.as_ref()?,
        };
        let Val::Raw(b) = value else { return None };
        let at = |i: usize| Some(f32::from_le_bytes(b.get(i * 4..i * 4 + 4)?.try_into().ok()?));
        Some((p.id.0.clone(), [at(0)?, at(1)?, at(2)?]))
    }).collect()
}

/// How many edits `carry` would take from a file the game has no copy of, and its colors.
pub(crate) fn count_params(m: &Package, s: &Schema, packs: &Packages<'_>, filter: &Filter) -> Res<(usize, Vec<Paint>)> {
    edits(m, s, packs, filter).map(|p| (p.len(), paints(&p)))
}

/// The mod's material instance edits carried onto the game's package, the package when anything changed, how many edits it has, and its colors; Err when the JSON route may differ. The packages of a `Swapped` are in no order.
pub(crate) fn carry(key: &str, m: &Package, g: Package, s: &Schema, packs: &Packages<'_>, filter: &Filter) -> Res<(Carried, Option<Vec<u8>>, usize, Vec<Paint>)> {
    instance(&g, packs.scripts)?;
    let params = edits(m, s, packs, filter)?;
    let carried: Vec<&str> = params.iter().filter_map(|p| if let Tex::Ref(o) = &p.tex { Some(o.package.as_str()) } else { None }).collect();
    let have = packs.imported(&g);
    let extra: Vec<String> = packs.imported(m).into_iter().filter(|k| !have.contains(k) && !carried.contains(&k.as_str())).collect();
    if !extra.is_empty() {
        return Ok((Carried::Swapped { key: key.into(), extra }, None, params.len(), paints(&params)));
    }

    ensure(g.bulk == 0u64.to_le_bytes(), "bulk data")?;
    ensure(!g.names.names.is_empty() && g.names.version == CITY_HASH, "a name batch hashed another way")?;
    ensure(g.imported.names.is_empty() || g.imported.version == g.names.version, "name batches of two hash versions")?;
    let (main, game_values) = values(&g, s, packs)?;
    let mut deps: Vec<[Vec<i32>; 4]> = (0..g.exports.len()).map(|e| dep_lists(&g, e)).collect::<Res<_>>()?;
    let mut gc = g.clone();
    set_deps(&mut gc, &deps);
    ensure(gc.dep_headers == g.dep_headers && gc.dep_entries == g.dep_entries, "dependencies laid out unlike the writer lays them")?;
    let game_named = |k: i32| packs.named(&gc, k);
    let mod_named = |k: i32| packs.named(m, k);
    let mut w = Writer::new(g, s, packs.scripts);
    // the tool route declines a game file whose JSON does not encode to its own values
    for v in game_values.iter().filter(|v| v.props.ty == MIC) {
        ensure(w.respell(&v.props, &gc, &game_named)? == v.props, "the game's names or imports do not spell back")?;
    }

    let gmain = &game_values[main].props;
    let mut slots: HashMap<&'static str, Vec<Slot>> = HashMap::new();
    for (l, entries) in lists(gmain) {
        let mut v = Vec::new();
        for e in entries {
            let id = param_id(&gc, &e, s, true)?;
            v.push(Slot::Game(e, id));
        }
        slots.insert(l, v);
    }
    let (mut changed, mut notes, mut moved) = (vec![], vec![], vec![]);
    for (pi, p) in params.iter().enumerate() {
        let missing = || format!("{} is no longer in the game's material", p.id.0);
        let Some(list) = slots.get_mut(p.list) else {
            notes.push(missing());
            continue;
        };
        let named = |sl: &Slot| match sl {
            Slot::Game(_, id) => id.as_ref() == Some(&p.id),
            Slot::Mod(j, _) => params[*j].id == p.id,
        };
        let Some(i) = list.iter().position(named) else {
            notes.push(missing());
            continue;
        };
        if matches!(p.tex, Tex::Unportable) {
            notes.push(format!("{} points at a texture inside the mod's own file, which cannot be carried", p.id.0));
            continue;
        }
        if let Tex::Ref(o) = &p.tex {
            // the JSON finds the game's import by name and class, the writer by name alone: a class apart writes another way
            if let Ok(k) = w.object_at(&o.object, &o.package) {
                let Imp::Object(have) = packs.import(&gc, k)? else { return Err("a texture the game imports as a script object".into()) };
                ensure(have.class == o.class, "a texture the game imports with another class")?;
            }
        }
        let (same, onto) = match (&list[i], &p.entry) {
            (Slot::Game(e, _), Entry::Whole(x)) => (w.respell(x, m, &mod_named).is_ok_and(|x| x == *e), None),
            (Slot::Mod(j, _), Entry::Whole(_)) => (params[*j].entry == p.entry, None),
            // the JSON carry drops the entry's header, so one with the game's value counts as changed too
            (Slot::Game(e, _), Entry::Value(_)) => (false, Some(e.clone())),
            (Slot::Mod(..), Entry::Value(_)) => return Err("a parameter named twice".into()),
        };
        if same {
            continue;
        }
        list[i] = Slot::Mod(pi, onto);
        changed.push(p.id.0.clone());
        if let Tex::Ref(o) = &p.tex {
            moved.push((o.clone(), p.deps));
        }
    }
    let done = Carried::Done { key: key.into(), changed: changed.clone(), notes };
    if changed.is_empty() {
        return Ok((done, None, params.len(), paints(&params)));
    }

    w.frozen = false;
    let mut props = Vec::new();
    for prop in &gmain.props {
        let Some(list) = LISTS.iter().find(|l| **l == prop.name).and_then(|l| slots.get(l)).filter(|v| v.iter().any(|sl| matches!(sl, Slot::Mod(..)))) else {
            props.push(prop.clone());
            continue;
        };
        let mut items = Vec::new();
        for sl in list {
            items.push(Val::Struct(match sl {
                Slot::Game(e, _) => e.clone(),
                Slot::Mod(j, onto) => match (&params[*j].entry, onto) {
                    (Entry::Whole(x), _) => w.respell(x, m, &mod_named)?,
                    (Entry::Value(v), Some(e)) => {
                        let mut e = e.clone();
                        if let Some(v) = v {
                            let to = e.props.iter_mut().find(|x| x.name == "ParameterValue").ok_or("a game parameter without its value")?;
                            let one = Props { ty: "", total: 0, props: vec![Prop { val: v.clone(), index: to.index, name: to.name, t: to.t }] };
                            to.val = w.respell(&one, m, &mod_named)?.props.remove(0).val;
                        }
                        e
                    }
                    (Entry::Value(_), None) => return Err("a value with no entry to go in".into()),
                },
            }));
        }
        props.push(Prop { val: Some(Val::Array(items)), index: prop.index, name: prop.name, t: prop.t });
    }
    for (o, on) in &moved {
        let k = w.object_at(&o.object, &o.package)?;
        for c in 0..4 {
            if on[c] && !deps[main][c].contains(&k) {
                deps[main][c].push(k);
            }
        }
    }
    let rest = game_values[main].rest.clone();
    w.p.exports[main].data = Values { props: Props { props, ty: gmain.ty, total: gmain.total }, rest }.write();
    set_deps(&mut w.p, &deps);
    let out = w.p.write()?;
    values(&Package::read(&out)?, s, packs)?;
    Ok((done, Some(out), params.len(), paints(&params)))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::xtra_iostore_read::{aes_key, Index};
    use rayon::prelude::*;
    use serde_json::Value;
    use std::path::PathBuf;

    pub(crate) fn read_json(p: &std::path::Path) -> Option<Value> {
        let b = std::fs::read(p).ok()?;
        serde_json::from_slice(b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&b)).ok()
    }

    /// A carry here against xtra_carry.rs's of the same file's JSON and xtra_zen_write.rs's package: "same...", "declined...", or "DIFFER...".
    #[allow(clippy::too_many_arguments)] // the two routes' inputs
    pub(crate) fn against_json(rel: &str, m: &Value, gj: &mut Value, game_zen: &[u8], got: Res<(Carried, Option<Vec<u8>>, usize)>, s: &Schema, scripts: &Scripts, filter: &Filter) -> String {
        let gj0 = gj.clone();
        let want = crate::xtra_carry::carry_onto(rel, m, gj, filter);
        match (want, got) {
            (_, Err(e)) => format!("declined: {e}"),
            (Err(e), Ok(_)) => format!("DIFFER: the JSON carry failed ({e})"),
            (Ok(_), Ok((_, _, n))) if n != crate::xtra_carry::param_count(m, filter) => format!("DIFFER: {n} edits here"),
            (Ok(w), Ok((c, bytes, _))) => {
                let (wv, cv) = (serde_json::to_value(&w).unwrap(), serde_json::to_value(&c).unwrap());
                let wrote = matches!(&w, Carried::Done { changed, .. } if !changed.is_empty()).then(|| crate::xtra_zen_write::write(game_zen, &gj0, gj, s, scripts));
                if wv != cv {
                    format!("DIFFER: carried {wv} here {cv}")
                } else {
                    match (wrote, bytes) {
                        (None, None) => format!("same {}", wv["kind"].as_str().unwrap_or_default()),
                        (Some(Ok(a)), Some(b)) if a == b => "same, written".into(),
                        (Some(Ok(a)), Some(b)) => {
                            let (a, b) = (Package::read(&a).unwrap(), Package::read(&b).unwrap());
                            let part = [("names", a.names != b.names), ("public hashes", a.public_hashes != b.public_hashes), ("imports", a.imports != b.imports), ("exports", a.exports != b.exports), ("dependencies", a.dep_headers != b.dep_headers || a.dep_entries != b.dep_entries), ("imported", a.imported != b.imported || a.imported_numbers != b.imported_numbers)];
                            format!("DIFFER: written {:?}", part.iter().filter(|p| p.1).map(|p| p.0).collect::<Vec<_>>())
                        }
                        (Some(Err(e)), _) => format!("DIFFER: the JSON route's writer declined ({e})"),
                        (a, b) => format!("DIFFER: written {} here {}", a.is_some(), b.is_some()),
                    }
                }
            }
        }
    }

    #[test]
    fn an_edit_that_names_itself_is_taken_only_as_the_tool_reads_it() {
        let p = crate::xtra_zen::tests::sample();
        let filter: Filter = serde_json::from_value(serde_json::json!({ "includes": [], "excludes": ["Skip"] })).unwrap();
        let (find, game) = (|_: &str| None, |_: &str| Ok(None));
        let scripts = Scripts::new();
        let packs = Packages::over(&find, &game, &scripts);
        let t = |name: &str, kind: &str, v: Named| (name.to_string(), kind.to_string(), v);
        let info = |name: &str| vec![t("Name", "NameProperty", Named::Name(name.into()))];
        let param = |info: Tags, value: Vec<u8>| Named::Struct("ScalarParameterValue".into(), vec![t("ParameterInfo", "StructProperty", Named::Struct("MaterialParameterInfo".into(), info)), t("ParameterValue", "FloatProperty", Named::Raw(value))]);
        let ask = |list: &str, all: Vec<Named>| tagged_params(&p, 0, &vec![t(list, "ArrayProperty", Named::List(all))], &filter, &packs).map(|v| v.into_iter().map(|p| (p.id.0, p.id.2, p.entry == Entry::Value(Some(None)))).collect::<Vec<_>>());
        let one = |v: f32| v.to_le_bytes().to_vec();
        let held = |v: Named| colored(&vec![t("Base", "StructProperty", Named::Struct("Base".into(), vec![t("X", "StructProperty", v)]))]);
        assert!(held(Named::Raw(vec![0; 16])) && held(Named::Struct("SlateColor".into(), vec![])) && held(Named::List(vec![Named::Raw(vec![0; 16])])));
        assert!(!held(Named::Struct("Other".into(), vec![t("On", "BoolProperty", Named::Raw(vec![1])), t("Parent", "ObjectProperty", Named::Raw(vec![0; 4]))])));
        const S: &str = "ScalarParameterValues";
        assert_eq!(ask(S, vec![param(info("Glow"), one(2.0)), param(info("Skip"), one(1.0)), param(info("Off"), one(0.0))]), Ok(vec![("Glow".into(), -1, false), ("Off".into(), -1, true)]));
        assert_eq!(ask(S, vec![param([info("Glow"), vec![t("Index", "IntProperty", Named::Raw(3i32.to_le_bytes().to_vec()))]].concat(), one(2.0))]), Ok(vec![("Glow".into(), 3, false)]));
        let why = |list: &str, all: Vec<Named>| ask(list, all).unwrap_err();
        assert_eq!(why(S, vec![param(info("Glow"), one(1.0)), param(info("Glow"), one(2.0))]), "a parameter named twice");
        for v in [f32::NAN, f32::INFINITY, -0.0] {
            assert_eq!(why(S, vec![param(info("Glow"), one(v))]), "a float that is not finite, or negative zero");
        }
        assert_eq!(why("VectorParameterValues", vec![param(info("Glow"), one(1.0))]), "a parameter's value");
        assert_eq!(why("VectorParameterValues", vec![param(info("Glow"), one(f32::NAN).repeat(4))]), "a float that is not finite, or negative zero");
        assert_eq!(ask("VectorParameterValues", vec![param(info("Glow"), one(-0.0).repeat(4))]), Ok(vec![("Glow".into(), -1, false)]));
        let red = [1.5f32, 0.25, 0.0, 1.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        let took = tagged_params(&p, 0, &vec![t("VectorParameterValues", "ArrayProperty", Named::List(vec![param(info("Tint"), red), param(info("None"), one(0.0).repeat(4))])), t(S, "ArrayProperty", Named::List(vec![param(info("Glow"), one(2.0))]))], &filter, &packs).unwrap();
        assert_eq!(paints(&took).into_iter().filter(|c| c.1 != [0.0; 3]).collect::<Vec<_>>(), [("Tint".to_string(), [1.5, 0.25, 0.0])], "only vectors, by their first three values");
        assert_eq!(why(S, vec![Named::Raw(vec![])]), "a parameter that is not a struct");
        let spelled = vec![t("Association", "EnumProperty", Named::Name("LayerParameter".into()))];
        assert_eq!(why(S, vec![param([info("Glow"), spelled].concat(), one(1.0))]), "an association the tool may spell another way");
    }

    #[test]
    fn packages_are_listed_as_the_tool_lists_them() {
        const S: u64 = 1 << 62;
        let object = |package: u64, hash: u64| 2 << 62 | package << 32 | hash;
        let name = |t: &str| crate::xtra_zen::Name { text: t.into(), hash: 0 };
        let mut p = crate::xtra_zen::tests::sample();
        p.imported.names = ["/Game/A", "/Game/B", "/Game/Early"].map(name).into();
        p.imported_numbers = vec![0, 2, 0];
        p.public_hashes = vec![7, 8];
        p.imports = vec![NULL, object(1, 0), S | 2, NULL, object(0, 1), S | 3];
        p.exports.iter_mut().for_each(|e| (e.class, e.super_index, e.template) = (S | 2, NULL, NULL));
        let natives = crate::xtra_asset_read::Scripts::of(&[(S | 1, "/Script/Engine", NULL), (S | 2, "Foo", S | 1), (S | 3, "/Script/X", NULL)]);
        let (find, game, scripts) = (|_: &str| None, |_: &str| Ok(None), Scripts::new());
        let packs = Packages::over(&find, &game, &scripts);
        // an import holds its place, the packages fill the empty ones as the objects in them are met, and the last goes to the end
        assert_eq!(packs.listed(&p, &natives).unwrap(), ["/Game/B_1", "/Script/Engine", "/Script/X", "/Game/A"]);
        let order = |extra: &[&str]| packs.in_order(&p, || Ok(&natives), extra.iter().map(ToString::to_string).collect());
        assert_eq!(order(&["/Game/A", "/Game/B_1", "/Script/Engine"]).unwrap(), ["/Game/B_1", "/Script/Engine", "/Game/A"]);
        assert_eq!(order(&["/Game/A"]).unwrap(), ["/Game/A"]);
        assert!(order(&["/Game/Early"]).is_err() && order(&["/Game/A", "/Game/Early"]).is_err(), "no import is in it");
        assert_eq!(packs.class_name(&p, object(0, 1)).unwrap(), "Export_1", "a class of a package nobody has");
        p.exports[0].class = S | 1;
        assert!(packs.listed(&p, &natives).is_err(), "a class outside the import table");
        // an object inside another takes a second place, which moves a package past an import that has one
        let mut held = crate::xtra_zen::tests::sample();
        held.exports.truncate(2);
        held.exports[0].outer = NULL;
        (held.exports[1].public_hash, held.exports[1].outer) = (7, 0);
        let held = Arc::new(held);
        let game = move |n: &str| Ok((n == "/Game/B_1").then(|| held.clone()));
        let packs = Packages::over(&find, &game, &scripts);
        p.exports[0].class = NULL;
        assert_eq!(packs.listed(&p, &natives).unwrap(), ["/Game/B_1", "/Script/X", "/Script/Engine", "/Game/A"]);
    }

    /// Each kept run's mod JSON carried by xtra_carry.rs and written by xtra_zen_write.rs, against the carry here from the mod's container
    #[test]
    #[ignore = "reads the kept runs, their mods' containers, and the game's (RX_FIXTURES, RX_MODS, RX_PAKS, RX_GAME_JSON, RX_MI_USMAP)"]
    fn carries_as_the_json_route_does() {
        let var = |k: &str| PathBuf::from(std::env::var(k).expect(k));
        let (mods, paks, game_json) = (var("RX_MODS"), var("RX_PAKS"), var("RX_GAME_JSON"));
        let s = Schema::of(&crate::xtra_usmap_diff::Mapping::load(&var("RX_MI_USMAP")).unwrap()).unwrap();
        let key = aes_key();
        let scripts = crate::xtra_native_route::classes(&paks, &key).expect("script classes");
        let natives = crate::xtra_asset_read::Scripts::read(&crate::xtra_native_route::script_objects(&paks, &key).unwrap()).unwrap();
        let (in_order, unordered) = (std::sync::atomic::AtomicUsize::new(0), Mutex::new(HashMap::<String, usize>::new()));
        let stock = Index::stock(&paks, &key).unwrap();
        let filter: Filter = serde_json::from_value(serde_json::json!({ "includes": ["color", "emissive", "glow", "tint", "Enemy", "Emiss", "Diff"], "excludes": ["Offset", "uv", "ColorMaskChannel", "MaskColor_Enemy"] })).unwrap();
        let mut items = Vec::new();
        for root in std::env::var("RX_FIXTURES").unwrap().split(';') {
            for run in std::fs::read_dir(root).unwrap().flatten() {
                let utoc = mods.join(format!("{}.utoc", run.file_name().to_string_lossy()));
                let json = run.path().join("mod_json");
                if !utoc.exists() || !json.exists() {
                    continue;
                }
                for f in walkdir::WalkDir::new(&json).into_iter().flatten().filter(|f| f.path().extension().is_some_and(|x| x == "json")) {
                    let rel = f.path().strip_prefix(&json).unwrap().to_string_lossy().replace('\\', "/");
                    items.push((utoc.clone(), rel, f.path().to_path_buf()));
                }
            }
        }
        let opened: Mutex<HashMap<PathBuf, Arc<Index>>> = Mutex::new(HashMap::new());
        let open = |utoc: &PathBuf| opened.lock().unwrap().entry(utoc.clone()).or_insert_with(|| Arc::new(Index::open([utoc], &key).unwrap())).clone();
        let results: Vec<(String, String)> = items
            .par_iter()
            .map(|(utoc, rel, mod_json)| {
                let at = format!("{}:{rel}", utoc.file_stem().unwrap().to_string_lossy());
                let uasset = rel.replace(".json", ".uasset");
                let gj = read_json(&game_json.join(rel)).or_else(|| std::env::var("RX_GAME_JSON_ALSO").ok().and_then(|d| read_json(&PathBuf::from(d).join(rel))));
                let Some(m) = read_json(mod_json) else { return (at, "skipped: no mod JSON".into()) };
                // the fixture was read from the original or from the copy kept beside it as _BROKEN: the one whose imports it lists
                let listed: std::collections::BTreeSet<&str> = m["Imports"].as_array().into_iter().flatten().filter_map(|i| i["ObjectName"].as_str()).filter(|n| n.starts_with('/') && !n.starts_with("/Script/")).collect();
                let stem = utoc.file_stem().unwrap().to_string_lossy().to_string();
                let broken = stem.strip_suffix("_P").and_then(|s| s.rsplit_once('_')).map(|(base, nines)| utoc.with_file_name(format!("{base}_BROKEN_{nines}_P.utoc")));
                let read_from = [Some(utoc.clone()), broken].into_iter().flatten().filter(|u| u.exists()).find_map(|u| {
                    let index = open(&u);
                    let zen = index.package(&uasset, &key)?;
                    let p = Package::read(&zen).ok()?;
                    let names: Vec<String> = (0..p.imported.names.len()).filter_map(|i| imported_name(&p, i)).collect();
                    (names.iter().map(String::as_str).collect::<std::collections::BTreeSet<_>>() == listed).then_some((index, zen))
                });
                let Some((index, mod_zen)) = read_from else { return (at, "skipped: no container holds the file the fixture was read from".into()) };
                let find = |p: &str| index.package(p, &key).or_else(|| stock.package(p, &key));
                let packs = Packages::new(&find, &scripts);
                let mine = Package::read(&mod_zen).unwrap();
                let mut listed: Vec<&str> = Vec::new();
                for i in m["Imports"].as_array().into_iter().flatten().filter(|i| i["ClassName"] == "Package" && i["OuterIndex"] == 0) {
                    let n = i["ObjectName"].as_str().unwrap();
                    if !listed.contains(&n) { listed.push(n) }
                }
                match packs.listed(&mine, &natives) {
                    Ok(l) if l == listed => { in_order.fetch_add(1, std::sync::atomic::Ordering::Relaxed); }
                    Ok(l) => return (at, format!("DIFFER: packages listed as {l:?}, the tool lists {listed:?}")),
                    Err(e) => *unordered.lock().unwrap().entry(e).or_default() += 1,
                }
                let (Some(game_zen), Some(mut gj)) = (stock.package(&uasset, &key), gj) else { return (at, "skipped: no game copy or game JSON".into()) };
                let got = Package::read(&game_zen).and_then(|g| carry(rel, &mine, g, &s, &packs, &filter)).and_then(|(c, b, n, _)| Ok((match c {
                    Carried::Swapped { key, extra } => Carried::Swapped { key, extra: packs.in_order(&mine, || Ok(&natives), extra)? },
                    c => c,
                }, b, n)));
                (at, against_json(rel, &m, &mut gj, &game_zen, got, &s, &scripts, &filter))
            })
            .collect();
        let mut tally = std::collections::BTreeMap::<String, (usize, String)>::new();
        let mut per_mod = std::collections::BTreeMap::<String, std::collections::BTreeMap<&str, usize>>::new();
        for (at, k) in &results {
            let kind = if k.starts_with("same") { "same" } else if k.starts_with("skipped") { "skipped" } else { k.as_str() };
            *per_mod.entry(at.split(':').next().unwrap_or_default().to_string()).or_default().entry(kind).or_default() += 1;
        }
        eprintln!("{per_mod:#?}");
        for (at, k) in results {
            tally.entry(k).or_insert((0, at)).0 += 1;
        }
        eprintln!("{tally:#?}");
        let count = |p: &str| tally.iter().filter(|(k, _)| k.starts_with(p)).map(|(_, t)| t.0).sum::<usize>();
        let in_order = in_order.into_inner();
        eprintln!("packages in the tool's order in {in_order} files, not known in {:?}", unordered.into_inner().unwrap());
        assert!(in_order >= 500, "the order was compared in only {in_order} files");
        assert!(count("same") >= 500, "only {} carried the same", count("same"));
        assert_eq!(count("DIFFER"), 0);
    }
}
