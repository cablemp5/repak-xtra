//! The Library scan's and Mod Updater's questions about packages, answered from container bytes. On an error ask UAssetTool.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use crate::xtra_asset_read::{export, export_as_tool, Declared, Declares, Holds, Kind, Pkg, Read, Room, Schema, Scripts, Stop, Target};
use crate::xtra_layout::{Finding, Kind as Part};

type Answer<T> = Result<T, String>;

// ---- a mod's copy of a Blueprint or table package against the game's ----

/// What a mod's copy says beside the game's.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Layout {
    /// neither has a class, a function or a table
    Nothing,
    /// the mod's has one, the game's shows none
    Unreadable,
    /// what the game's copy has that the mod's lacks or holds differently: nothing when they match
    Found(Vec<Finding>),
}

struct Side<'a> {
    pkg: &'a Pkg<'a>,
    read: Vec<(Kind, Result<Read, Stop>)>,
}

/// The kinds whose contents are compared, by the UAssetTool type they share.
const fn held(k: Kind) -> bool {
    matches!(k, Kind::Class | Kind::Function | Kind::Table | Kind::Strings)
}

impl<'a> Side<'a> {
    fn new(pkg: &'a Pkg<'a>, schema: &Schema, more: &Declared) -> Side<'a> {
        Side { pkg, read: (0..pkg.exports.len()).map(|i| export_as_tool(pkg, i, schema, more)).collect() }
    }

    /// Whether it holds what the game's other code reaches into.
    fn holds(&self) -> Answer<bool> {
        if self.read.iter().any(|(k, r)| held(*k) && r.is_ok()) {
            return Ok(true);
        }
        match self.read.iter().find_map(|(k, r)| match r {
            Err(Stop::Unsure(w)) if held(*k) || *k == Kind::Unknown => Some(w),
            _ => None,
        }) {
            Some(w) => Err(w.clone()),
            None => Ok(false),
        }
    }

    fn declares(&self, i: usize) -> Option<&Declares> {
        match &self.read[i].1 {
            Ok(Read { holds: Holds::Declares(d), .. }) => Some(d),
            _ => None,
        }
    }

    /// The functions the class at `class` declares, by lowercase name.
    fn functions(&self, class: usize) -> Answer<HashMap<String, usize>> {
        let mut all = HashMap::new();
        for (i, e) in self.pkg.exports.iter().enumerate().filter(|(_, e)| e.outer == Target::Export(class)) {
            match &self.read[i] {
                (Kind::Function, Ok(_)) => {
                    all.insert(e.name.to_ascii_lowercase(), i);
                }
                (Kind::Function | Kind::Unknown, Err(Stop::Unsure(w))) => return Err(w.clone()),
                _ => {}
            }
        }
        Ok(all)
    }

    /// Whether what holds an object holds it by name: at the top, in a class, a struct, a default object or a widget tree.
    fn addressed(&self, i: usize, schema: &Schema) -> Answer<bool> {
        let o = match self.pkg.exports[i].outer {
            Target::None => return Ok(true),
            Target::Export(o) => o,
            _ => return Ok(false),
        };
        let holder = &self.pkg.exports[o];
        if holder.name.starts_with("Default__") || self.pkg.name_of(holder.class, schema).as_deref() == Some("WidgetTree") {
            return Ok(true);
        }
        match &self.read[o] {
            (Kind::Class | Kind::Struct | Kind::UserStruct, Ok(_)) => Ok(true),
            (Kind::Class | Kind::Struct | Kind::UserStruct | Kind::Unknown, Err(Stop::Unsure(w))) => Err(w.clone()),
            _ => Ok(false),
        }
    }
}

/// `items` of the game that `ours` lacks, without case.
fn lacking<'a>(items: &'a [String], ours: &[String], part: Part) -> impl Iterator<Item = Finding> + 'a {
    let ours: HashSet<String> = ours.iter().map(|s| s.to_ascii_lowercase()).collect();
    items.iter().filter(move |s| !ours.contains(&s.to_ascii_lowercase())).map(move |s| Finding { kind: part, what: s.clone(), changed: false })
}

fn variables(d: &Declares) -> HashMap<String, (&str, &str)> {
    d.members.iter().map(|m| (m.name.to_ascii_lowercase(), (m.name.as_str(), m.held_to.as_str()))).collect()
}

/// xtra_layout's comparison of one package, with each object whole in the game's copy and read here past a wrong name, object, or bool, by its place in both.
pub(crate) fn layout(game: (&Pkg, &Declared), ours: (&Pkg, &Declared), schema: &Schema) -> Answer<(Layout, Vec<(usize, usize)>)> {
    let (g, o) = (Side::new(game.0, schema, game.1), Side::new(ours.0, schema, ours.1));
    if !g.holds()? {
        return Ok((if o.holds()? { Layout::Unreadable } else { Layout::Nothing }, Vec::new()));
    }
    let mut room = Room::of_package();
    let paths = (0..o.pkg.exports.len()).map(|i| {
        let path = o.pkg.path(i);
        room.take(path.len())?;
        Ok((path, i))
    }).collect::<Answer<HashMap<String, usize>>>()?;
    let mut out = Vec::new();
    let mut found = |kind, what: &str, changed| out.push(Finding { kind, what: what.to_string(), changed });
    // functions a class finding names, so a missing one is not an object finding too
    let (mut named, mut missing, mut passed) = (HashSet::new(), Vec::new(), Vec::new());
    for (gi, e) in g.pkg.exports.iter().enumerate() {
        let Some(&oi) = paths.get(&g.pkg.path(gi)) else {
            missing.push(gi);
            continue;
        };
        let same = g.pkg.identity(e.class) == o.pkg.identity(o.pkg.exports[oi].class);
        let ((kind, mine), (theirs_kind, theirs)) = (&g.read[gi], &o.read[oi]);
        let (mine, theirs) = match (mine, theirs) {
            (Err(Stop::Raw(_)), _) => continue,
            (Ok(_), Err(Stop::Raw(_))) => {
                if same {
                    found(Part::Layout, &e.name, true);
                }
                continue;
            }
            (Err(Stop::Unsure(w)), Err(_)) | (Ok(_), Err(Stop::Unsure(w))) if same => return Err(w.clone()),
            (Err(Stop::Unsure(w)), _) | (_, Err(Stop::Unsure(w))) if *kind == Kind::Unknown || *theirs_kind == Kind::Unknown || (kind == theirs_kind && held(*kind)) => return Err(w.clone()),
            (Ok(a), Ok(b)) if kind == theirs_kind => (a, b),
            _ => continue,
        };
        if same && theirs.passed && !mine.passed {
            passed.push((gi, oi));
        }
        match (&mine.holds, &theirs.holds) {
            (Holds::Declares(a), Holds::Declares(b)) if *kind == Kind::Class => {
                if g.pkg.identity(a.parent) != o.pkg.identity(b.parent) {
                    found(Part::Parent, &e.name, true);
                }
                // an Animation Blueprint's nodes are variables the compiler names: a rebuilt one has others
                let anim = g.pkg.name_of(e.class, schema).as_deref() == Some("AnimBlueprintGeneratedClass");
                let compilers = |n: &str| anim && ["AnimGraphNode_", "AnimBlueprintExtension_", "UberGraphFrame", "ExecuteUbergraph_", "__"].iter().any(|p| n.starts_with(p));
                let have = variables(b);
                let mut all: Vec<_> = variables(a).into_values().filter(|(n, _)| !compilers(n)).collect();
                all.sort_unstable();
                for (n, t) in all {
                    match have.get(&n.to_ascii_lowercase()) {
                        None => found(Part::Variable, n, false),
                        Some((_, ot)) if *ot != t => found(Part::Variable, n, true),
                        _ => {}
                    }
                }
                let have = o.functions(oi)?;
                let mut all: Vec<usize> = g.functions(gi)?.into_values().collect();
                all.sort_unstable();
                for f in all {
                    let n = g.pkg.exports[f].name.as_str();
                    if compilers(n) {
                        named.insert(f);
                        continue;
                    }
                    match have.get(&n.to_ascii_lowercase()) {
                        None => {
                            named.insert(f);
                            found(Part::Function, n, false);
                        }
                        Some(&of) => {
                            if let (Some(a), Some(b)) = (g.declares(f), o.declares(of)) {
                                if !a.params().eq_ignore_ascii_case(&b.params()) {
                                    found(Part::Signature, n, true);
                                }
                            }
                        }
                    }
                }
            }
            (Holds::Rows(_, a), Holds::Rows(_, b)) => {
                if let (Some(was), Some(now)) = (mine.object(g.pkg, gi, "RowStruct"), theirs.object(o.pkg, oi, "RowStruct")) {
                    if g.pkg.identity(was) != o.pkg.identity(now) {
                        found(Part::RowStruct, "row struct", true);
                    }
                }
                lacking(a, b, Part::Row).for_each(|f| found(f.kind, &f.what, false));
            }
            (Holds::Keys(a), Holds::Keys(b)) => lacking(a, b, Part::Key).for_each(|f| found(f.kind, &f.what, false)),
            _ => {}
        }
    }
    for &gi in &missing {
        let e = &g.pkg.exports[gi];
        // a missing object's own objects go unsaid
        if named.contains(&gi) || matches!(e.outer, Target::Export(o) if missing.contains(&o)) {
            continue;
        }
        if g.addressed(gi, schema)? {
            found(Part::Export, &e.name, false);
        }
    }
    Ok((Layout::Found(out), passed))
}

/// The older game build one of these objects is of: every one of `older` that reads it whole finds the properties the game's own copy sets.
pub(crate) fn built_for(game: (&Pkg, &Declared), ours: &Pkg, passed: &[(usize, usize)], schema: &Schema, older: &[(u64, Arc<Schema>, Declared)]) -> Option<u64> {
    let set = |r: &Read| r.props.iter().map(|(n, _)| n.to_ascii_lowercase()).collect::<BTreeSet<_>>();
    passed.iter().find_map(|&(g, o)| {
        let theirs = export(game.0, g, schema, game.1).1.ok()?;
        let whole: Vec<(u64, bool)> = older
            .iter()
            .filter_map(|(build, s, more)| export(ours, o, s, more).1.ok().filter(|r| r.after == theirs.after).map(|r| (*build, set(&r) == set(&theirs))))
            .collect();
        whole.first().filter(|_| !theirs.props.is_empty() && whole.iter().all(|w| w.1)).map(|w| w.0)
    })
}

// ---- which exports do not fit a USMAP ----

/// The exports UAssetTool cannot read with `schema`'s mappings, the package read on its own. Empty: it is in that layout.
#[cfg(test)]
pub(crate) fn raw_exports(pkg: &Pkg, schema: &Schema) -> Answer<Vec<usize>> {
    let mut more = Declared::default();
    more.add(pkg, schema);
    let told = (0..pkg.exports.len()).filter_map(|i| match export_as_tool(pkg, i, schema, &more).1 {
        Ok(_) => None,
        Err(Stop::Raw(_)) => Some(Ok(i)),
        Err(Stop::Unsure(w)) => Some(Err(w)),
    });
    told.collect()
}

// ---- what a package is, and whether the game can load it ----

/// RF_Standalone and RF_ClassDefaultObject.
const STANDALONE: u32 = 2;
const DEFAULT_OBJECT: u32 = 0x10;

/// The class of the package's asset, None for one only another package names. Its header is enough.
pub(crate) fn class<'s>(pkg: &Pkg, scripts: &'s Scripts) -> Option<&'s str> {
    let native = |t: Target| match t {
        Target::Script(id) | Target::Gone(id) => Some(id),
        _ => None,
    };
    let mut top: Vec<_> = pkg.exports.iter().filter(|e| e.outer == Target::None).collect();
    if top.is_empty() {
        top.extend(pkg.exports.first());
    }
    let of: Vec<(u32, u64)> = top.iter().filter_map(|e| Some((e.flags, native(e.class)?))).collect();
    let main = of.iter().find(|(f, _)| f & STANDALONE != 0).or_else(|| of.iter().find(|(f, _)| f & DEFAULT_OBJECT == 0)).or(of.first()).map(|(_, id)| *id);
    // only default objects: the class of the class they are of
    let main = main.or_else(|| {
        top.iter().find_map(|e| match e.class {
            Target::Export(c) => native(pkg.exports[c].class),
            _ => None,
        })
    });
    scripts.name(main?)
}

/// "damaged", "stale", "moved" or "", from headers. `moved` answers for its `lost` ids, `game` reads the game's copy if needed.
pub(crate) fn mark(pkg: &Pkg, scripts: &Scripts, moved: &HashMap<u64, Option<u64>>, game: impl FnOnce() -> Answer<Option<Vec<u8>>>) -> Answer<&'static str> {
    if pkg.exports.iter().any(|e| e.class == Target::None) {
        return Ok("damaged");
    }
    if let Some(id) = pkg.lost(scripts).iter().find(|id| !moved.contains_key(id)) {
        return Err(format!("{id:x} was not looked for"));
    }
    let gone = |t: Target| matches!(t, Target::Script(id) if matches!(moved.get(&id), Some(None)));
    let went = |t: &Target| matches!(t, Target::Script(id) if matches!(moved.get(id), Some(Some(_))));
    if pkg.exports.iter().any(|e| gone(e.class)) {
        if let Some(b) = game()? {
            let theirs = Pkg::head(&b).ok_or("the game's copy has no header of the known shape")?;
            let mut at: HashMap<String, Option<usize>> = HashMap::new();
            for i in 0..theirs.exports.len() {
                at.entry(theirs.path(i)).and_modify(|v| *v = None).or_insert(Some(i));
            }
            let loads = |t: Target| match t {
                Target::Script(id) => scripts.name(id).is_some(),
                Target::Package(..) => true,
                _ => false,
            };
            if (0..pkg.exports.len()).any(|i| gone(pkg.exports[i].class) && at.get(&pkg.path(i)).copied().flatten().is_some_and(|t| loads(theirs.exports[t].class))) {
                return Ok("stale");
            }
        }
    }
    let here = pkg.exports.iter().any(|e| went(&e.class) || went(&e.super_struct) || went(&e.template)) || pkg.imports.iter().any(went);
    Ok(if here { "moved" } else { "" })
}

// ---- bones ----

/// The bones of a mesh or a skeleton, by name, a mesh's with the package of the skeleton it is bound to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Bones {
    pub(crate) skeleton: Option<String>,
    pub(crate) bones: Vec<String>,
}

fn i32_at(b: &[u8], o: usize) -> Option<i32> {
    Some(i32::from_le_bytes(b.get(o..o.checked_add(4)?)?.try_into().ok()?))
}

fn count_at(b: &[u8], o: usize) -> Option<usize> {
    usize::try_from(i32_at(b, o)?).ok()
}

fn name_at(pkg: &Pkg, b: &[u8], o: usize) -> Option<String> {
    let n = pkg.names.get(count_at(b, o)?)?;
    Some(match i32_at(b, o + 4)? {
        0 => n.to_string(),
        k if k > 0 => format!("{n}_{}", k - 1),
        _ => return None,
    })
}

/// A reference skeleton at `o`: each bone after its parent, as many poses, then every bone's name with its number.
pub(crate) fn reference_skeleton(pkg: &Pkg, b: &[u8], o: usize) -> Option<Vec<String>> {
    const BONE: usize = 12;
    const POSE: usize = 80;
    let n = count_at(b, o).filter(|n| *n > 0)?;
    let poses = o.checked_add(4)?.checked_add(n.checked_mul(BONE)?)?;
    let map = poses.checked_add(4)?.checked_add(n.checked_mul(POSE)?)?;
    let end = map.checked_add(4)?.checked_add(n.checked_mul(BONE)?)?;
    if end > b.len() || count_at(b, poses)? != n || count_at(b, map)? != n {
        return None;
    }
    let bones: Vec<String> = (0..n)
        .map(|i| {
            let at = o + 4 + i * BONE;
            let parent = i32_at(b, at + 8)?;
            let fits = if i == 0 { parent == -1 } else { usize::try_from(parent).is_ok_and(|p| p < i) };
            name_at(pkg, b, at).filter(|s| fits && !s.is_empty())
        })
        .collect::<Option<_>>()?;
    let mut seen = vec![false; n];
    for i in 0..n {
        let at = map + 4 + i * BONE;
        let bone = count_at(b, at + 8).filter(|b| *b < n && !seen[*b])?;
        seen[bone] = true;
        if !name_at(pkg, b, at)?.eq_ignore_ascii_case(&bones[bone]) {
            return None;
        }
    }
    Some(bones)
}

/// Where a mesh's materials end, from their count at `o`. `left`: how many names may still be looked up. Meshes cooked without the game's own changes have no tags.
pub(crate) fn materials_end(pkg: &Pkg, b: &[u8], mut o: usize, tagged: bool, left: &mut usize) -> Option<usize> {
    let mut name_at = |o| {
        *left = left.checked_sub(1)?;
        name_at(pkg, b, o)
    };
    let n = count_at(b, o).filter(|n| *n <= b.len() / 40)?;
    o += 4;
    for _ in 0..n {
        name_at(o.checked_add(4)?)?;
        if !tagged {
            o += 40;
            continue;
        }
        let tags = count_at(b, o + 40)?;
        for t in 0..tags.min(b.len()) {
            name_at((o + 44).checked_add(t.checked_mul(8)?)?)?;
        }
        o = (o + 44).checked_add(tags.checked_mul(8)?)?;
    }
    Some(o)
}

/// The bones of each skeletal mesh and skeleton in the package: none when it holds neither.
pub(crate) fn bones(pkg: &Pkg, schema: &Schema) -> Answer<Vec<Bones>> {
    bones_of(pkg, schema, false)
}

/// `uneven`: also of a skeleton whose BoneTree, which holds how each bone is retargeted, has more or fewer entries than it has bones.
pub(crate) fn bones_of(pkg: &Pkg, schema: &Schema, uneven: bool) -> Answer<Vec<Bones>> {
    // two stripped-data bytes, then the bounds as doubles
    const MATERIALS: usize = 2 + 7 * 8;
    let mut out = Vec::new();
    let more = Declared::default();
    for (i, e) in pkg.exports.iter().enumerate() {
        let class = pkg.name_of(e.class, schema).ok_or("a class without a name")?;
        if class != "SkeletalMesh" && class != "Skeleton" {
            // a class that only ends so is read as a mesh by UAssetTool
            if class.ends_with("SkeletalMesh") {
                return Err(format!("{class} is not read here"));
            }
            continue;
        }
        let read = export(pkg, i, schema, &more).1.map_err(|(Stop::Raw(w) | Stop::Unsure(w))| w)?;
        let native = &e.data[e.data.len() - read.after..];
        let none = || format!("the bones of {} are not where they should be", e.name);
        out.push(if class == "Skeleton" {
            let bones = reference_skeleton(pkg, native, 0).ok_or_else(none)?;
            // UAssetTool does not tell the bones of a skeleton whose BoneTree has more or fewer entries
            let tree = read.props.iter().find(|(n, _)| &**n == "BoneTree").and_then(|(_, at)| count_at(e.data.get(at.clone())?, 0));
            if tree != Some(bones.len()) && !uneven {
                return Err(format!("the BoneTree of {} has {} entries for {} bones", e.name, tree.unwrap_or(0), bones.len()));
            }
            Bones { skeleton: None, bones }
        } else {
            let bones = [true, false].iter().find_map(|tagged| reference_skeleton(pkg, native, materials_end(pkg, native, MATERIALS, *tagged, &mut { usize::MAX })?)).ok_or_else(none)?;
            let Some(Target::Package(p, _)) = read.object(pkg, i, "Skeleton") else { return Err(format!("{} names no skeleton of another package", e.name)) };
            Bones { skeleton: Some(pkg.imported[p].clone()), bones }
        });
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::xtra_usmap_diff::{Enums, Structs};
    use crate::xtra_zen::{city64, export_hash, name_hash, Export, Name, Names, Package};

    const SCRIPT: &[&str] = &["/Script/Engine", "BlueprintGeneratedClass", "Function", "DataTable", "StringTable", "Skeleton", "Actor", "FTestRow", "TestRow", "SkeletalMesh", "Texture2D", "NiagaraSystem", "NiagaraScript"];

    pub(crate) fn id(path: &str) -> u64 {
        let wide: Vec<u8> = path.to_lowercase().encode_utf16().flat_map(u16::to_le_bytes).collect();
        (city64(&wide) & (u64::MAX >> 2)) | (1 << 62)
    }
    pub(crate) fn native(name: &str) -> u64 {
        id(&format!("/script/engine/{name}"))
    }

    fn name_batch(list: &[&str]) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend((list.len() as u32).to_le_bytes());
        b.extend((list.iter().map(|n| n.len()).sum::<usize>() as u32).to_le_bytes());
        b.extend(0u64.to_le_bytes());
        list.iter().for_each(|_| b.extend(0u64.to_le_bytes()));
        list.iter().for_each(|n| b.extend((n.len() as u16).to_be_bytes()));
        list.iter().for_each(|n| b.extend(n.as_bytes()));
        b
    }

    /// A script objects chunk: each object's name, its number, its id and its outer's.
    fn chunk_of(names: &[&str], objects: &[(u32, u32, u64, u64)]) -> Vec<u8> {
        let mut b = name_batch(names);
        b.extend((objects.len() as u32).to_le_bytes());
        for (name, number, own, outer) in objects {
            b.extend(name.to_le_bytes());
            b.extend(number.to_le_bytes());
            [*own, *outer, u64::MAX].iter().for_each(|v| b.extend(v.to_le_bytes()));
        }
        b
    }

    /// That of a game with SCRIPT's classes.
    fn chunk() -> Vec<u8> {
        let all: Vec<_> = SCRIPT.iter().enumerate().map(|(i, n)| if i == 0 { (0, 0, id(n), u64::MAX) } else { (i as u32, 0, native(n), id(SCRIPT[0])) }).collect();
        chunk_of(SCRIPT, &all)
    }

    pub(crate) fn schema() -> Schema {
        schema_and(&[])
    }

    /// `more`: classes a USMAP made while the game ran has as well, each with one property.
    fn schema_and(more: &[(&str, &str, &str)]) -> Schema {
        let class = |parent: Option<&str>, props: Vec<(u16, u8, Arc<str>, Arc<str>)>| (parent.map(Arc::from), props.len() as u16, props);
        let p = |i: u16, n: &str, t: &str| (i, 1, n.into(), t.into());
        let structs: Structs = [
            ("Object", class(None, vec![])),
            ("BlueprintGeneratedClass", class(Some("Object"), vec![])),
            ("Function", class(Some("Object"), vec![])),
            ("StringTable", class(Some("Object"), vec![])),
            ("Skeleton", class(Some("Object"), vec![])),
            ("Texture2D", class(Some("Object"), vec![])),
            ("Actor", class(Some("Object"), vec![p(0, "Life", "Float")])),
            ("DataTable", class(Some("Object"), vec![p(0, "RowStruct", "Object")])),
            ("SkeletalMesh", class(Some("Object"), vec![p(0, "Skeleton", "Object")])),
            ("TestRow", class(None, vec![p(0, "Value", "Int"), p(1, "Names", "Array<Name>")])),
        ]
        .into_iter()
        .chain(more.iter().map(|(n, prop, t)| (*n, class(Some("Actor"), vec![p(0, prop, t)]))))
        .map(|(n, c)| (n.into(), c))
        .collect();
        Schema::new(&structs, &Enums::new(), Arc::new(Scripts::read(&chunk()).unwrap()))
    }

    /// Bytes of an object, its names kept for the package.
    #[derive(Default)]
    pub(crate) struct Made {
        names: Vec<String>,
        imports: Vec<u64>,
        exports: Vec<Export>,
        pub(crate) tagged: bool,
    }

    impl Made {
        pub(crate) fn new(package: &str) -> Made {
            Made { names: vec![package.into()], ..Default::default() }
        }
        pub(crate) fn name(&mut self, n: &str) -> u64 {
            let i = self.names.iter().position(|x| x == n).unwrap_or_else(|| {
                self.names.push(n.into());
                self.names.len() - 1
            });
            i as u64
        }
        pub(crate) fn import(&mut self, of: u64) -> i32 {
            self.imports.push(of);
            -(self.imports.len() as i32)
        }
        pub(crate) fn add(&mut self, name: &str, class: &str, outer: Option<usize>, data: Vec<u8>) -> usize {
            let e = Export { name: self.name(name), outer: outer.map_or(u64::MAX, |o| o as u64), class: native(class), super_index: u64::MAX, template: u64::MAX, public_hash: export_hash(name), flags: 2, filter: [0; 4], data };
            self.exports.push(e);
            self.exports.len() - 1
        }
        pub(crate) fn write(self) -> Vec<u8> {
            let names = |l: &[String]| Names { version: 0xC164_0000, names: l.iter().map(|t| Name { text: t.clone(), hash: name_hash(t) }).collect() };
            let n = self.exports.len() as u32;
            Package {
                versions: vec![],
                name: 0,
                flags: if self.tagged { 0 } else { 0x2000 },
                cooked_header_size: 0,
                names: names(&self.names),
                bulk: 0u64.to_le_bytes().to_vec(),
                pad: vec![],
                public_hashes: vec![export_hash("SK_Test_Skeleton")],
                imports: self.imports,
                exports: self.exports,
                bundles: (0..n).flat_map(|i| [[i, 0], [i, 1]]).collect(),
                dep_headers: vec![[0, 0, 0, 0, 0]; n as usize],
                dep_entries: vec![],
                imported: names(&["/Game/SK_Test_Skeleton".to_string()]),
                imported_numbers: vec![0],
                tail: vec![0xC1, 0x83, 0x2A, 0x9E],
            }
            .write()
            .unwrap()
        }
    }

    fn ints(b: &mut Vec<u8>, all: &[i32]) {
        all.iter().for_each(|v| b.extend(v.to_le_bytes()));
    }

    /// No properties and no id, then its parent and members, each an int or a float.
    fn structure(m: &mut Made, parent: i32, members: &[(&str, &str, u64)]) -> Vec<u8> {
        let mut b = 0x0100u16.to_le_bytes().to_vec();
        ints(&mut b, &[0, parent, 0, members.len() as i32]);
        for (name, kind, flags) in members {
            b.extend(m.name(kind).to_le_bytes());
            b.extend(m.name(name).to_le_bytes());
            ints(&mut b, &[0, 1, 4]);
            b.extend(flags.to_le_bytes());
            b.extend([0; 2]);
            b.extend(0u64.to_le_bytes());
            b.push(0);
        }
        ints(&mut b, &[0, 0]);
        b
    }

    /// BP_Test_C, an Actor with these variables.
    fn add_class(m: &mut Made, variables: &[(&str, &str, u64)]) -> usize {
        add_child(m, "BP_Test_C", native("Actor"), variables)
    }

    pub(crate) fn add_child(m: &mut Made, name: &str, parent: u64, variables: &[(&str, &str, u64)]) -> usize {
        let parent = m.import(parent);
        let mut b = structure(m, parent, variables);
        ints(&mut b, &[0, 0, 0]);
        b.extend(0u64.to_le_bytes());
        ints(&mut b, &[0, 0, 0, 0, 0, 0, 0]);
        m.add(name, "BlueprintGeneratedClass", None, b)
    }

    /// That class with one variable, and its default object, which sets it.
    fn with_default(package: &str, kind: &str, value: &[u8]) -> Vec<u8> {
        let mut m = Made::new(package);
        let class = add_class(&mut m, &[("Ammo", kind, 0)]);
        let object = m.add("Default__BP_Test_C", "Actor", None, [&0x0300u16.to_le_bytes()[..], value].concat());
        (m.exports[object].class, m.exports[object].flags) = (class as u64, 0x10);
        m.write()
    }

    fn blueprint(functions: &[&str], variables: &[(&str, &str, u64)], param: &str) -> Vec<u8> {
        let mut m = Made::new("/Game/BP_Test");
        let class = add_class(&mut m, variables);
        for f in functions {
            let mut b = structure(&mut m, 0, &[("In", param, 0x80)]);
            ints(&mut b, &[0]);
            m.add(f, "Function", Some(class), b);
        }
        m.write()
    }

    fn table(rows: &[&str]) -> Vec<u8> {
        let mut m = Made::new("/Game/DT_Test");
        let row = m.import(native("TestRow"));
        // one property, there
        let mut b = 0x0300u16.to_le_bytes().to_vec();
        ints(&mut b, &[row, 0, rows.len() as i32]);
        for r in rows {
            b.extend(m.name(r).to_le_bytes());
            b.extend(0x0500u16.to_le_bytes());
            ints(&mut b, &[7, 1]);
            b.extend(m.name(r).to_le_bytes());
        }
        m.add("DT_Test", "DataTable", None, b);
        m.write()
    }

    fn strings(keys: &[&str]) -> Vec<u8> {
        let mut m = Made::new("/Game/ST_Test");
        let mut b = 0x0100u16.to_le_bytes().to_vec();
        let text = |b: &mut Vec<u8>, t: &str| {
            ints(b, &[t.len() as i32 + 1]);
            b.extend(t.as_bytes());
            b.push(0);
        };
        ints(&mut b, &[0]);
        text(&mut b, "ST_Test");
        ints(&mut b, &[keys.len() as i32]);
        for k in keys {
            text(&mut b, k);
            text(&mut b, "said");
            ints(&mut b, &[0]);
        }
        ints(&mut b, &[0]);
        m.add("ST_Test", "StringTable", None, b);
        m.write()
    }

    fn skeleton_bytes(m: &mut Made, bones: &[&str]) -> Vec<u8> {
        let mut b = Vec::new();
        ints(&mut b, &[bones.len() as i32]);
        for (i, n) in bones.iter().enumerate() {
            b.extend(m.name(n).to_le_bytes());
            ints(&mut b, &[i as i32 - 1]);
        }
        ints(&mut b, &[bones.len() as i32]);
        b.extend(vec![0; 80 * bones.len()]);
        ints(&mut b, &[bones.len() as i32]);
        for (i, n) in bones.iter().enumerate() {
            b.extend(m.name(n).to_le_bytes());
            ints(&mut b, &[i as i32]);
        }
        b
    }

    fn mesh(bones: &[&str], tagged: bool, slot_tags: bool) -> Vec<u8> {
        let mut m = Made { tagged, ..Made::new("/Game/SK_Test") };
        let of = m.import(2 << 62);
        let mut b = Vec::new();
        if tagged {
            let mut tag = |b: &mut Vec<u8>, name: &str, kind: &str, size: i32, more: usize| {
                b.extend(m.name(name).to_le_bytes());
                b.extend(m.name(kind).to_le_bytes());
                ints(b, &[size, 0]);
                b.extend(vec![0; more + 1 + size as usize]);
            };
            tag(&mut b, "Bounds", "StructProperty", 48, 24);
            tag(&mut b, "Shadows", "BoolProperty", 0, 1);
            tag(&mut b, "Slots", "MapProperty", 8, 16);
            tag(&mut b, "Skeleton", "ObjectProperty", 4, 0);
            let at = b.len() - 4;
            b[at..].copy_from_slice(&of.to_le_bytes());
            b.extend(m.name("None").to_le_bytes());
        } else {
            b.extend(0x0300u16.to_le_bytes());
            ints(&mut b, &[of]);
        }
        ints(&mut b, &[0]);
        b.extend([0; 58]);
        ints(&mut b, &[1, 0]);
        b.extend(m.name("Body").to_le_bytes());
        b.extend([0; 28]);
        if slot_tags {
            ints(&mut b, &[0]);
        }
        b.extend(skeleton_bytes(&mut m, bones));
        m.add("SK_Test", "SkeletalMesh", None, b);
        m.write()
    }

    fn compared(game: &[u8], ours: &[u8], s: &Schema) -> Answer<Layout> {
        let (g, o) = (Pkg::read(game).ok_or("game")?, Pkg::read(ours).ok_or("ours")?);
        let (mut gm, mut om) = (Declared::default(), Declared::default());
        gm.add(&g, s);
        om.add(&o, s);
        layout((&g, &gm), (&o, &om), s).map(|l| l.0)
    }

    fn found(kind: Part, what: &str, changed: bool) -> Finding {
        Finding { kind, what: what.into(), changed }
    }

    #[test]
    fn a_blueprint_that_lacks_what_the_games_has_is_told() {
        let s = schema();
        let game = blueprint(&["Fire", "Stop"], &[("Ammo", "IntProperty", 0)], "IntProperty");
        assert_eq!(compared(&game, &game, &s), Ok(Layout::Found(vec![])));
        let ours = blueprint(&["Fire"], &[("Ammo", "FloatProperty", 0)], "FloatProperty");
        let all = vec![found(Part::Variable, "Ammo", true), found(Part::Signature, "Fire", true), found(Part::Function, "Stop", false)];
        assert_eq!(compared(&game, &ours, &s), Ok(Layout::Found(all)));
        assert_eq!(raw_exports(&Pkg::read(&game).unwrap(), &s), Ok(vec![]));
    }

    #[test]
    fn a_blueprint_of_an_older_build_is_told_by_the_mappings_that_read_it_as_the_games() {
        // the object is of an Actor class, whose first property an update put before Life
        let of = |prop: &str, kind: &str| schema_and(&[("NiagaraSystem", prop, kind)]);
        let object = |name: &str, data: &[u8]| {
            let mut m = Made::new("/Game/BP_Test");
            let class = add_class(&mut m, &[("Ammo", "IntProperty", 0)]);
            m.add(name, "NiagaraSystem", Some(class), [data, &[0; 4]].concat());
            m.write()
        };
        let set = |at: u16, value: &[u8]| [&(0x0300 | at).to_le_bytes()[..], value].concat();
        let told = |today: &Schema, game: &[u8], ours: &[u8], older: Vec<Schema>| {
            let (g, o) = (Pkg::read(game).unwrap(), Pkg::read(ours).unwrap());
            let (mut gm, mut om) = (Declared::default(), Declared::default());
            gm.add(&g, today);
            om.add(&o, today);
            let (found, passed) = layout((&g, &gm), (&o, &om), today).unwrap();
            assert_eq!(found, Layout::Found(vec![]), "nothing the shipped scan says");
            let older: Vec<_> = older.into_iter().zip([9, 8]).map(|(s, build)| {
                let mut more = Declared::default();
                more.add(&o, &s);
                (build, Arc::new(s), more)
            }).collect();
            built_for((&g, &gm), &o, &passed, today, &older)
        };
        let game = object("Mesh", &set(1, &[0; 4]));
        let (name, object_ref) = (of("PhysicsVolume", "Name"), of("PhysicsVolume", "Object"));
        // a number the name cannot have, and an object past the package's
        let (flames, cue) = (object("Mesh", &set(0, &(-1.5f64).to_le_bytes())), object("Mesh", &set(0, &99_999i32.to_le_bytes())));
        assert_eq!(told(&name, &game, &flames, vec![of("Life", "Double")]), Some(9));
        assert_eq!(told(&object_ref, &game, &cue, vec![of("Life", "Int")]), Some(9));
        assert_eq!(told(&of("bTicks", "Bool"), &game, &object("Mesh", &set(0, &[7])), vec![of("Life", "Byte")]), Some(9));
        assert_eq!(told(&name, &game, &flames, vec![of("Life", "Int"), of("Life", "Double")]), Some(8), "a build that does not read it whole says nothing");
        // two keys taken out and five kept, which are as many bytes as two names
        let map = object("Mesh", &set(0, &[&[2, 0, 0, 0, 9, 9, 5, 0, 0, 0][..], &[9; 10]].concat()));
        assert_eq!(told(&of("PhysicsVolume", "Array<Name>"), &game, &map, vec![of("Life", "Map<Byte,Byte>")]), Some(9), "what UAssetTool reads another way counts as well");

        assert_eq!(told(&name, &game, &game, vec![of("Life", "Double")]), None, "one repaired since");
        assert_eq!(told(&name, &game, &flames, vec![of("PhysicsVolume", "Name")]), None, "a wrong name alone");
        assert_eq!(told(&name, &game, &flames, vec![]), None, "no older mappings");
        assert_eq!(told(&name, &game, &flames, vec![of("Scale", "Double")]), None, "not what the game's sets");
        assert_eq!(told(&name, &game, &flames, vec![of("Life", "Double"), of("Scale", "Double")]), None, "two builds do not agree");
        let mine = object("Mine", &set(0, &(-1.5f64).to_le_bytes()));
        let o = Pkg::read(&mine).unwrap();
        let p = Pkg::read(&game).unwrap();
        let (mut gm, mut om) = (Declared::default(), Declared::default());
        gm.add(&p, &name);
        om.add(&o, &name);
        assert_eq!(layout((&p, &gm), (&o, &om), &name).unwrap().1, vec![], "the game has no such object");
    }

    #[test]
    fn a_packages_own_class_beats_the_mappings_and_two_of_a_name_are_not_told() {
        let s = schema_and(&[("BP_Test_C", "Ammo", "Double")]);
        let (own, other) = (with_default("/Game/BP_Test", "IntProperty", &[7, 0, 0, 0]), with_default("/Game/BP_Other", "Int64Property", &[7, 0, 0, 0, 0, 0, 0, 0]));
        let (own, other) = (Pkg::read(&own).unwrap(), Pkg::read(&other).unwrap());
        let mut more = Declared::default();
        more.add(&own, &s);
        let read = export(&own, 1, &s, &more).1.unwrap();
        assert_eq!((read.props, read.after), (vec![("Ammo".into(), 2..6)], 0));
        // the other package's objects of that name could be of either class
        assert!(matches!(export(&other, 1, &s, &more).1, Err(Stop::Unsure(_))));
        // undecided on both sides is not a match
        assert!(layout((&other, &more), (&other, &more), &s).is_err());
        // both at hand: each has its own
        more.add(&other, &s);
        assert_eq!(export(&own, 1, &s, &more).1.unwrap().props[0].1, 2..6);
        assert_eq!(export(&other, 1, &s, &more).1.unwrap().props[0].1, 2..10);
    }

    #[test]
    fn a_class_whose_parent_has_its_name_reads_both() {
        let mut m = Made::new("/Game/Other/SK_Test_Skeleton");
        let class = add_child(&mut m, "SK_Test_Skeleton", 2 << 62, &[("Ammo", "IntProperty", 0)]);
        let object = m.add("Default__SK_Test_Skeleton", "Actor", None, [&0x0500u16.to_le_bytes()[..], &[0; 12]].concat());
        (m.exports[object].class, m.exports[object].flags) = (class as u64, 0x10);
        let b = m.write();
        let p = Pkg::read(&b).unwrap();
        let s = schema_and(&[("SK_Test_Skeleton", "Health", "Double")]);
        let mut more = Declared::default();
        more.add(&p, &s);
        assert_eq!(export(&p, 1, &s, &more).1.unwrap().props, vec![("Ammo".into(), 2..6), ("Health".into(), 6..14)]);
    }

    fn alone(m: Made, s: &Schema) -> Result<Read, Stop> {
        let b = m.write();
        let p = Pkg::read(&b).unwrap();
        let mut more = Declared::default();
        more.add(&p, s);
        export(&p, p.exports.len() - 1, s, &more).1
    }

    #[test]
    fn a_name_longer_than_the_engine_takes_is_refused() {
        let of = |n: usize| {
            let mut m = Made::new("/Game/BP_Test");
            m.add(&"n".repeat(n), "Actor", None, vec![0, 1, 0, 0, 0, 0]);
            m.write()
        };
        assert!(Pkg::read(&of(1023)).is_some());
        assert!(Pkg::read(&of(1024)).is_none());
    }

    #[test]
    fn a_few_bytes_that_stand_for_many_properties_are_not_told() {
        let s = schema_and(&[("NiagaraSystem", "Rows", "Array<Struct<TestRow>>")]);
        let mut m = Made::new("/Game/BP_Test");
        // 50 rows of two properties each, all marked zero
        let mut b = 0x0300u16.to_le_bytes().to_vec();
        ints(&mut b, &[50]);
        b.extend([0x80, 0x05, 3].repeat(50));
        ints(&mut b, &[0]);
        m.add("Mesh", "NiagaraSystem", None, b);
        let b = m.write();
        let (pkg, none) = (Pkg::read(&b).unwrap(), Declared::default());
        let read = |room: usize| crate::xtra_asset_read::traced(&pkg, 0, &s, &none, Room::new(room));
        let (_, whole, blocks) = read(1 << 20);
        assert!(whole.is_ok() && blocks.iter().map(|b| b.items.len()).sum::<usize>() == 101, "{whole:?}");
        assert!(matches!(read(4096).1, Err(Stop::Unsure(w)) if w.starts_with("too large")));
        assert!(crate::xtra_asset_read::trace(&pkg, 0, &s, &none).1.is_ok());
    }

    #[test]
    fn an_object_of_a_class_that_was_not_told_is_not_told_either() {
        let s = schema();
        let of = |kind: &str| {
            let b = with_default("/Game/BP_Test", kind, &[0; 4]);
            let pkg = Pkg::read(&b).unwrap();
            let mut more = Declared::default();
            more.add(&pkg, &s);
            export(&pkg, 1, &s, &more).1
        };
        assert!(of("IntProperty").is_ok());
        let of = of("FieldPathProperty");
        assert!(matches!(&of, Err(Stop::Unsure(w)) if w.contains("bp_test_c")), "{of:?}");
    }

    #[test]
    fn a_walk_over_materials_ends_with_its_names() {
        let pkg = Pkg { name: String::new(), flags: 0, names: vec!["A".into(), "B".into()], imports: Vec::new(), exports: Vec::new(), imported: Vec::new(), held: 0 };
        // one material after another, each with one tag
        let b = 1i32.to_le_bytes().repeat(100);
        let walk = |mut left: usize| (materials_end(&pkg, &b, 0, true, &mut left), left);
        assert_eq!(walk(5), (Some(56), 3));
        assert_eq!(walk(2), (Some(56), 0));
        assert_eq!(walk(1), (None, 0));
    }

    #[test]
    fn an_enum_is_a_name_inside_a_map() {
        let mut m = Made::new("/Game/SK_Any");
        let mut b = 0x0300u16.to_le_bytes().to_vec();
        // none removed, one added: its key, its value, then no id
        ints(&mut b, &[0, 1, m.name("EKind::First") as i32, 0, 7, 0]);
        m.add("SK_Any", "Skeleton", None, b);
        let read = alone(m, &schema_and(&[("Skeleton", "Kinds", "Map<Enum<EKind,Byte>,Int>")])).unwrap();
        assert_eq!((read.props, read.after), (vec![("Kinds".into(), 2..22)], 0));
    }

    #[test]
    fn a_nanite_override_is_followed_by_its_own_properties() {
        let mut m = Made::new("/Game/SK_Any");
        let mut b = 0x0300u16.to_le_bytes().to_vec();
        // cooked, no object, then one property saved as zero
        ints(&mut b, &[1, 0]);
        b.extend([0x80, 0x03, 0x01, 0, 0, 0, 0, 7, 7]);
        m.add("SK_Any", "Skeleton", None, b);
        let read = alone(m, &schema_and(&[("Skeleton", "Nanite", "Struct<MaterialOverrideNanite>"), ("MaterialOverrideNanite", "bEnableOverride", "Bool")])).unwrap();
        assert_eq!((read.props, read.after), (vec![("Nanite".into(), 2..13)], 2));
    }

    #[test]
    fn a_tag_whose_size_lies_is_not_told() {
        let read = |kind: &str, size: usize| {
            let mut m = Made { tagged: true, ..Made::new("/Game/SK_Any") };
            let mut b = Vec::new();
            ints(&mut b, &[m.name("Event") as i32, 0, m.name(kind) as i32, 0, size as i32, 0]);
            b.extend(vec![0; 1 + size]);
            ints(&mut b, &[m.name("None") as i32, 0, 0]);
            m.add("SK_Any", "Skeleton", None, b);
            alone(m, &schema())
        };
        assert!(read("FloatProperty", 4).is_ok());
        assert!(matches!(read("FloatProperty", 76), Err(Stop::Unsure(_))));
        assert!(matches!(read("Ammo", 4), Err(Stop::Unsure(_))));
    }

    #[test]
    fn a_class_in_another_module_is_named_there() {
        use crate::xtra_update_types::pointed;
        let names = ["/Script/Engine", "/Script/UMG", "Notify"];
        let known = Scripts::read(&chunk_of(&names, &[(0, 0, id(names[0]), u64::MAX), (1, 0, id(names[1]), u64::MAX), (2, 0, native("Notify"), id(names[0]))])).unwrap();
        let old = id("/script/umg/notify");
        let file = |imports: &[u64]| {
            let mut m = Made::new("/Game/A");
            imports.iter().for_each(|i| { m.import(*i); });
            m.add("A", "Notify", None, vec![0; 6]);
            m.write()
        };
        assert_eq!(pointed(&file(&[old]), &known), Ok(Some(file(&[native("Notify")]))));
        assert_eq!(pointed(&file(&[native("Notify")]), &known), Ok(None));
        assert_eq!(pointed(&file(&[id("/script/umg/gone")]), &known), Ok(None), "the game has it nowhere");
        assert!(pointed(&file(&[old, native("Notify")]), &known).is_err());
    }

    #[test]
    fn a_native_name_keeps_its_number_but_not_when_it_is_looked_for() {
        let names = ["/Script/Engine", "/Script/UMG", "Notify"];
        let mut objects = vec![(0, 0, id(names[0]), u64::MAX), (1, 0, id(names[1]), u64::MAX), (2, 0, native("Notify"), id(names[0]))];
        let old = id("/script/umg/notify");
        let moved = |o: &[(u32, u32, u64, u64)]| Scripts::read(&chunk_of(&names, o)).unwrap().moved(&[old])[&old];
        assert_eq!(moved(&objects), Some(native("Notify")));
        objects.push((2, 1057, native("Notify_1056"), id(names[0])));
        assert_eq!(moved(&objects), None);
        let scripts = Scripts::read(&chunk_of(&names, &objects)).unwrap();
        assert_eq!(scripts.name(native("Notify_1056")), Some("Notify_1056"));
        assert_eq!(scripts.moved_in_full(&[old])[&old], Some(native("Notify")));
        assert!(scripts.moved_by_name(old, native("Notify")));
        assert!(!scripts.moved_by_name(old, native("Notify_1056")), "found by its name without the number alone");
        assert!(!scripts.moved_by_name(old, 7), "one the game does not have");
    }

    #[test]
    fn paths_hashed_four_at_a_time_have_the_plain_hash() {
        use crate::xtra_asset_read::Beginnings;
        // bytes with no order, the same on every run
        let mut seed = 88_172_645_463_325_252u64;
        let mut bytes = |n: usize| (0..n).map(|_| { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; seed as u8 }).collect::<Vec<u8>>();
        for length in (18..=100).step_by(2) {
            for tail in (2..=200).step_by(2) {
                let (plain, tail) = (bytes(length * 5), bytes(tail));
                let want: HashSet<u64> = plain.chunks_exact(length).map(|one| crate::xtra_zen::city64(&[one, &tail].concat())).collect();
                let (all, mut path) = (Beginnings::new(length, plain), [vec![0; length], tail].concat());
                let (mut got, mut one) = (HashSet::new(), HashSet::new());
                all.told(&mut path, |h| { got.insert(h); });
                all.one_by_one(&mut path, |h| { one.insert(h); });
                assert!(got == want && one == want, "{length} and {}", path.len() - length);
            }
        }
    }

    #[test]
    fn files_read_side_by_side_that_ask_where_an_object_went_never_wait_for_each_other() {
        use rayon::prelude::*;
        let modules: Vec<String> = (0..400).map(|i| format!("/Script/M{i}")).chain((0..400).map(|i| format!("Notify{i}"))).collect();
        let names: Vec<&str> = modules.iter().map(String::as_str).collect();
        let objects: Vec<_> = (0..800).map(|i| (i, 0, id(names[i as usize]), if i < 400 { u64::MAX } else { id(names[0]) })).collect();
        let scripts = Scripts::read(&chunk_of(&names, &objects)).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let pool = rayon::ThreadPoolBuilder::new().num_threads(8).build().unwrap();
            let asked: Vec<u64> = (0..400).collect();
            for some in asked.chunks(11) {
                tx.send(pool.install(|| some.par_iter().with_max_len(1).filter(|i| scripts.moved(&[**i])[*i].is_none()).count())).unwrap();
            }
        });
        // a busy PC is slow for the whole of it, one that waits forever says nothing at all
        let mut n = 0;
        while n < 400 { n += rx.recv_timeout(std::time::Duration::from_secs(60)).expect("no answer"); }
        assert_eq!(n, 400);
    }

    #[test]
    fn where_an_object_went_is_kept_for_the_next_start_with_the_same_game_only() {
        let (dir, names) = (tempfile::tempdir().unwrap(), ["/Script/Engine", "/Script/UMG", "Notify"]);
        let file = dir.path().join("moved.json");
        let objects = [(0, 0, id(names[0]), u64::MAX), (1, 0, id(names[1]), u64::MAX), (2, 0, native("Notify"), id(names[0]))];
        let old = id("/script/umg/notify");
        let start = |o: &[(u32, u32, u64, u64)], game: &str| Scripts::read(&chunk_of(&names, o)).unwrap().kept_in(file.clone(), game.into());
        assert_eq!(start(&objects, "a").moved(&[old, 7]), [(old, Some(native("Notify"))), (7, None)].into());
        // nothing to find it in, so the answer is the kept one
        assert_eq!(start(&objects[..2], "a").moved(&[old])[&old], Some(native("Notify")));
        assert_eq!(start(&objects[..2], "b").moved(&[old])[&old], None);
        assert_eq!(start(&objects, "c").moved(&[9]), [(9, None)].into());
        assert_eq!(start(&objects[..2], "c").moved(&[old])[&old], Some(native("Notify")), "asked along with the first one after an update");
        start(&objects, "a").moved(&[old, 7]);
        let text = std::fs::read_to_string(&file).unwrap();
        for bad in [text.replace("\"7\":null", "\"7\":3"), text.replace("null", "3"), text[..text.len() - 9].to_string(), String::new()] {
            assert_ne!(bad, text);
            std::fs::write(&file, bad).unwrap();
            assert!(start(&objects, "a").known().is_empty(), "a damaged file is none");
        }
    }

    #[test]
    fn tables_that_lack_rows_or_keys_are_told() {
        let s = schema();
        assert_eq!(compared(&table(&["A", "B"]), &table(&["A"]), &s), Ok(Layout::Found(vec![found(Part::Row, "B", false)])));
        assert_eq!(compared(&strings(&["A", "B"]), &strings(&["B"]), &s), Ok(Layout::Found(vec![found(Part::Key, "A", false)])));
    }

    #[test]
    fn a_meshs_bones_come_with_its_skeleton() {
        for (tagged, slot_tags) in [(false, true), (true, true), (true, false)] {
            let b = mesh(&["Root", "Hip", "Knee"], tagged, slot_tags);
            let want = Bones { skeleton: Some("/Game/SK_Test_Skeleton".into()), bones: ["Root", "Hip", "Knee"].map(String::from).to_vec() };
            assert_eq!(bones(&Pkg::read(&b).unwrap(), &schema()), Ok(vec![want]), "tagged: {tagged}, slots with tags: {slot_tags}");
        }
    }

    #[test]
    fn a_skeletons_bones_are_told_when_its_tree_has_as_many() {
        let s = schema_and(&[("Skeleton", "BoneTree", "Array<Int>")]);
        let read = |tree: i32| {
            let mut m = Made::new("/Game/SK_Any");
            let mut b = 0x0300u16.to_le_bytes().to_vec();
            ints(&mut b, &[tree]);
            (0..tree).for_each(|_| ints(&mut b, &[0]));
            ints(&mut b, &[0]);
            b.extend(skeleton_bytes(&mut m, &["Root", "Hip"]));
            m.add("SK_Any", "Skeleton", None, b);
            let b = m.write();
            let pkg = Pkg::read(&b).unwrap();
            (bones(&pkg, &s), bones_of(&pkg, &s, true))
        };
        let both = Ok(vec![Bones { skeleton: None, bones: vec!["Root".into(), "Hip".into()] }]);
        assert_eq!(read(2), (both.clone(), both.clone()));
        let (strict, uneven) = read(3);
        assert!(strict.is_err_and(|e| e.contains("3 entries for 2 bones")));
        assert_eq!(uneven, both);
    }

    #[test]
    fn a_wrong_bool_or_name_is_passed_over_only_as_the_tools_answer() {
        for (class, kind, wrong) in [("Skeleton", "Bool", vec![7]), ("SkeletalMesh", "Name", vec![0xff, 0xff, 0, 0, 0, 0, 0, 0]), ("SkeletalMesh", "Name", vec![0xff; 8]), ("SkeletalMesh", "Object", vec![0xff, 0xff, 0, 0])] {
            let s = schema_and(&[(class, "Any", kind)]);
            let mut m = Made::new("/Game/SK_Any");
            let mut b = 0x0300u16.to_le_bytes().to_vec();
            b.extend(wrong);
            ints(&mut b, &[0]);
            m.add("SK_Any", class, None, b);
            let b = m.write();
            let (pkg, more) = (Pkg::read(&b).unwrap(), Declared::default());
            assert!(matches!(export(&pkg, 0, &s, &more).1, Err(Stop::Unsure(_))), "{class}");
            assert!(export_as_tool(&pkg, 0, &s, &more).1.is_ok(), "{class}");
        }
    }

    #[test]
    fn a_header_with_its_versions_reads_the_same() {
        let b = table(&["A"]);
        // the engine's versions and one plugin's, 40 bytes after the summary
        let mut v = b.clone();
        let mut versions = vec![0; 16];
        ints(&mut versions, &[1]);
        versions.extend([0; 20]);
        v.splice(52..52, versions);
        v[0] = 1;
        for o in [4, 24, 28, 32, 36, 40, 44, 48] {
            let at = u32::from_le_bytes(v[o..o + 4].try_into().unwrap()) + 40;
            v[o..o + 4].copy_from_slice(&at.to_le_bytes());
        }
        let (b, v) = (Pkg::read(&b).unwrap(), Pkg::read(&v).unwrap());
        assert_eq!((&b.name, &b.names, &b.imports, b.exports[0].data), (&v.name, &v.names, &v.imports, v.exports[0].data));
    }

    #[test]
    fn a_class_and_what_became_of_it() {
        let scripts = Scripts::read(&chunk()).unwrap();
        let b = table(&["A"]);
        let mut p = Pkg::read(&b).unwrap();
        assert_eq!(class(&p, &scripts), Some("DataTable"));
        let none = || Ok(None);
        assert_eq!(mark(&p, &scripts, &HashMap::new(), none), Ok(""));
        // the class another module had before
        let old = id("/script/umg/datatable");
        p.exports[0].class = Target::Script(old);
        assert!(mark(&p, &scripts, &HashMap::new(), none).is_err(), "not looked for is not known");
        assert_eq!(mark(&p, &scripts, &HashMap::from([(old, Some(native("DataTable")))]), none), Ok("moved"));
        let gone = HashMap::from([(old, None)]);
        assert_eq!(mark(&p, &scripts, &gone, none), Ok(""));
        assert_eq!(mark(&p, &scripts, &gone, || Ok(Some(b.clone()))), Ok("stale"));
        p.exports[0].class = Target::None;
        assert_eq!(mark(&p, &scripts, &gone, none), Ok("damaged"));
    }

    #[test]
    fn no_byte_change_or_cut_panics() {
        let s = schema();
        for whole in [blueprint(&["Fire"], &[("Ammo", "IntProperty", 0)], "IntProperty"), table(&["A", "B"]), strings(&["A"]), mesh(&["Root", "Hip"], false, true), mesh(&["Root"], true, false)] {
            let all = |b: &[u8]| {
                let _ = (compared(&whole, b, &s), compared(b, &whole, &s));
                if let Some(p) = Pkg::read(b) {
                    let _ = (raw_exports(&p, &s), bones(&p, &s), class(&p, &s.scripts), mark(&p, &s.scripts, &HashMap::new(), || Ok(None)));
                }
                let _ = Pkg::head(b);
            };
            for o in 0..whole.len() {
                all(&whole[..o]);
                for v in [0x00, 0x01, 0x7f, 0x80, 0xff] {
                    let mut x = whole.clone();
                    x[o] = v;
                    all(&x);
                }
            }
        }
        let c = chunk();
        for o in 0..c.len() {
            let _ = Scripts::read(&c[..o]);
        }
    }
}
