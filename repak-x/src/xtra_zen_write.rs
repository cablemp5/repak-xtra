//! Carried material instance edits written onto the game's zen package, only when the game's own JSON encodes to its exact values.

use std::collections::HashMap;

use serde_json::{json, Value};

use crate::xtra_mi_read::Schema;
use crate::xtra_zen::{cooked, export_hash, instance, name_hash, texts, Name, Names, Package, Prop, Props, Val, Values, TEXTS};

type Res<T> = Result<T, String>;
/// script objects by id: (name, module)
pub(crate) type Scripts = HashMap<u64, (String, String)>;

const MIC: &str = "MaterialInstanceConstant";
const NULL: u64 = u64::MAX;
const PACKAGE_IMPORT: u64 = 2 << 62;
/// an export's four dependency lists, in the order a zen package stores them
const DEPS: [&str; 4] = ["CreateBeforeCreateDependencies", "SerializationBeforeCreateDependencies", "CreateBeforeSerializationDependencies", "SerializationBeforeSerializationDependencies"];

fn ensure(ok: bool, why: &str) -> Res<()> {
    if ok { Ok(()) } else { Err(why.into()) }
}

/// "Base_N" as an FName keeps it: the base and N + 1, or the whole text and 0
fn fname_parts(text: &str) -> (&str, u32) {
    crate::xtra_layout_write::split(text).unwrap_or((text, 0))
}

pub(crate) fn joined(base: &str, num: u32) -> String {
    if num == 0 { base.to_string() } else { format!("{base}_{}", num - 1) }
}

#[allow(clippy::cast_possible_truncation)] // the tool stores a float as the double nearest it
fn float(v: &Value) -> Res<f32> {
    match v {
        Value::Number(n) => n.as_f64().map(|x| x as f32).ok_or_else(|| "a float".into()),
        Value::String(s) => match s.as_str() {
            "+0" => Ok(0.0),
            "-0" => Ok(-0.0),
            "NaN" => Ok(f32::NAN),
            "Infinity" | "+Infinity" => Ok(f32::INFINITY),
            "-Infinity" => Ok(f32::NEG_INFINITY),
            _ => Err(format!("a float spelled {s}")),
        },
        _ => Err("a float".into()),
    }
}

/// "{AAAAAAAA-BBBB-CCCC-DDDD-EEEEFFFFFFFF}" as the four words the reader spells it from
#[allow(clippy::string_slice)] // the hex is checked ASCII first
fn guid(v: &Value) -> Res<Vec<u8>> {
    let s = v.as_str().and_then(|s| s.strip_prefix('{')?.strip_suffix('}')).ok_or("a GUID")?;
    let hex: String = s.chars().filter(|c| *c != '-').collect();
    ensure(hex.len() == 32 && s.len() == 36 && hex.bytes().all(|c| c.is_ascii_hexdigit()), "a GUID")?;
    let word = |i: usize| u32::from_str_radix(&hex[8 * i..8 * i + 8], 16).map_err(|_| "a GUID".to_string());
    Ok((0..4).map(word).collect::<Res<Vec<u32>>>()?.into_iter().flat_map(u32::to_le_bytes).collect())
}

/// The one Nanite override the game's cook writes: no material, and its switch left at zero.
fn no_nanite(v: &Value) -> bool {
    let Some([o]) = v.as_array().map(Vec::as_slice) else { return false };
    let Some([on]) = o["Value"].as_array().map(Vec::as_slice) else { return false };
    let path = &o["OverrideMaterialRef"];
    o["bSerializeAsCookedData"] == true && o["OverrideMaterial"] == 0 && o["bEnableOverride"] == false
        && path["SubPathString"].is_null() && path["AssetPath"]["PackageName"].is_null() && path["AssetPath"]["AssetName"].is_null()
        && on["Name"] == "bEnableOverride" && on["IsZero"] == true && on["Value"] == false
}

/// the inner value of a one-field struct the tool wraps (Guid, LinearColor)
fn wrapped(v: &Value) -> Res<&Value> {
    v.as_array().and_then(|a| a.first()).and_then(|x| x.get("Value")).ok_or_else(|| "a struct's value".into())
}

/// the game lowercases only ASCII before hashing, which the hashes here match only when the two agree
fn ascii_case(text: &str) -> Res<()> {
    ensure(text.to_lowercase() == text.to_ascii_lowercase(), "a name with letters the game lowercases its own way")
}

/// the FNameHash algorithm name_hash makes, as a batch names it
pub(crate) const CITY_HASH: u64 = 0xC164_0000;

/// a name new to this batch, with the hash the game stores for it
pub(crate) fn add_name(batch: &mut Names, text: &str) -> Res<usize> {
    ensure(batch.version == CITY_HASH, "a name batch hashed another way")?;
    ensure(!text.contains('\0') && text.chars().count() < 1024, "a name the game cannot hold")?;
    ascii_case(text)?;
    let hash = name_hash(text);
    ensure(!batch.names.iter().any(|n| n.hash == hash && n.text != text), "a name whose hash another name has")?;
    batch.names.push(Name { text: text.into(), hash });
    Ok(batch.names.len() - 1)
}

/// each name's first index in the batch
fn index(b: &Names) -> HashMap<String, u32> {
    let mut at = HashMap::new();
    b.names.iter().zip(0u32..).for_each(|(n, i)| {
        at.entry(n.text.clone()).or_insert(i);
    });
    at
}

pub(crate) struct Writer<'a> {
    pub(crate) p: Package,
    s: &'a Schema,
    scripts: &'a Scripts,
    /// the legacy imports of the JSON being encoded
    imports: &'a [Value],
    names: HashMap<String, u32>,
    /// while the game's own JSON is encoded nothing may be added
    pub(crate) frozen: bool,
}

/// an import of another package's object by (object name, package path), as `respell` asks for it
pub(crate) type Named<'a> = dyn Fn(i32) -> Res<(String, String)> + 'a;

impl<'a> Writer<'a> {
    /// A writer of the game's package that adds nothing until unfrozen.
    pub(crate) fn new(p: Package, s: &'a Schema, scripts: &'a Scripts) -> Writer<'a> {
        let names = index(&p.names);
        Writer { p, s, scripts, imports: &[], names, frozen: true }
    }

    /// `v`, read in the package `from`, with each name and import spelled for this package as write() spells the carried JSON's
    pub(crate) fn respell(&mut self, v: &Props, from: &Package, named: &Named<'_>) -> Res<Props> {
        let props = v.props.iter().map(|x| Ok(Prop { val: x.val.as_ref().map(|val| self.respell_val(x.t, val, from, named)).transpose()?, index: x.index, name: x.name, t: x.t })).collect::<Res<_>>()?;
        Ok(Props { props, ty: v.ty, total: v.total })
    }

    #[allow(clippy::cast_sign_loss)] // a nonnegative index is an export's
    fn respell_val(&mut self, t: &str, v: &Val, from: &Package, named: &Named<'_>) -> Res<Val> {
        Ok(match v {
            Val::Raw(b) if t == "Name" => {
                let w = u64::from_le_bytes(b.as_slice().try_into().map_err(|_| "a name")?);
                Val::Raw(self.name(&from.name_of(w).ok_or("a name of another batch")?)?.to_vec())
            }
            Val::Raw(b) if t == "Object" => {
                let k = i32::from_le_bytes(b.as_slice().try_into().map_err(|_| "an object")?);
                if k >= 0 {
                    ensure(k as usize <= self.p.exports.len(), "an export index")?;
                    v.clone()
                } else {
                    let (name, pkg) = named(k)?;
                    Val::Raw(self.object_at(&name, &pkg)?.to_le_bytes().to_vec())
                }
            }
            Val::Raw(_) => v.clone(),
            Val::Struct(p) => Val::Struct(self.respell(p, from, named)?),
            Val::Array(items) => {
                let inner = t.strip_prefix("Array<").and_then(|r| r.strip_suffix('>')).ok_or("an array type")?;
                Val::Array(items.iter().map(|i| self.respell_val(inner, i, from, named)).collect::<Res<_>>()?)
            }
        })
    }

    fn name(&mut self, text: &str) -> Res<[u8; 8]> {
        let (base, num) = fname_parts(text);
        let i = if let Some(i) = self.names.get(base) {
            *i
        } else {
            ensure(!self.frozen, "a name the package lacks")?;
            let i = u32::try_from(add_name(&mut self.p.names, base)?).map_err(|_| "names")?;
            self.names.insert(base.into(), i);
            i
        };
        let mut b = [0u8; 8];
        b[..4].copy_from_slice(&i.to_le_bytes());
        b[4..].copy_from_slice(&num.to_le_bytes());
        Ok(b)
    }

    fn legacy(&self, k: i64) -> Res<&Value> {
        usize::try_from(-k - 1).ok().and_then(|i| self.imports.get(i)).ok_or_else(|| "an import index".into())
    }

    /// a legacy import's object name and the package it is in
    fn path(&self, k: i64) -> Res<(&str, &str)> {
        let imp = self.legacy(k)?;
        let s = |v: &Value, f: &str| v.get(f).and_then(Value::as_str).map(str::to_owned);
        ensure(s(imp, "ClassName").as_deref() != Some("Package"), "a package as an object")?;
        let outer = imp.get("OuterIndex").and_then(Value::as_i64).ok_or("an import's outer")?;
        ensure(outer < 0, "an import in no package")?;
        let o = self.legacy(outer)?;
        ensure(s(o, "ClassName").as_deref() == Some("Package") && o.get("OuterIndex").and_then(Value::as_i64) == Some(0), "an import inside another object")?;
        let name = imp.get("ObjectName").and_then(Value::as_str).ok_or("an import's name")?;
        Ok((name, o.get("ObjectName").and_then(Value::as_str).ok_or("a package's name")?))
    }

    fn imported_name(&self, i: usize) -> String {
        joined(&self.p.imported.names[i].text, self.p.imported_numbers[i])
    }

    /// a legacy object index as the zen package's own
    #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)] // tables are far under 2G entries
    fn object(&mut self, k: i64) -> Res<i32> {
        if k >= 0 {
            ensure(k <= self.p.exports.len() as i64, "an export index")?;
            return Ok(k as i32);
        }
        let (name, pkg) = self.path(k)?;
        let (name, pkg) = (name.to_string(), pkg.to_string());
        self.object_at(&name, &pkg)
    }

    /// the zen import of `name` in package `pkg`, added after the package's own when it has none
    #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)] // tables are far under 2G entries
    pub(crate) fn object_at(&mut self, name: &str, pkg: &str) -> Res<i32> {
        let (name, pkg) = (name.to_string(), pkg.to_string());
        ensure(pkg.starts_with("/Script/") || !pkg.get(..8).is_some_and(|x| x.eq_ignore_ascii_case("/script/")), "a script package spelled in another case")?;
        let found = if pkg.starts_with("/Script/") {
            self.p.imports.iter().position(|id| self.scripts.get(id).is_some_and(|(n, m)| *n == name && *m == pkg))
        } else {
            let hash = export_hash(&name);
            self.p.imports.iter().position(|&id| {
                id != NULL && id >> 62 == 2 && self.p.public_hashes.get((id & 0xffff_ffff) as usize) == Some(&hash) && {
                    let pi = ((id >> 32) & 0x3fff_ffff) as usize;
                    pi < self.p.imported.names.len() && self.imported_name(pi) == pkg
                }
            })
        };
        let at = match found {
            Some(at) => at,
            None => {
                ensure(!self.frozen, "an import the package lacks")?;
                if pkg.starts_with("/Script/") {
                    let id = self.scripts.iter().find(|(_, (n, m))| *n == name && *m == pkg).map(|(id, _)| *id).ok_or("a script object the game lacks")?;
                    self.p.imports.push(id);
                } else {
                    ascii_case(&name)?;
                    ensure(!(0..self.p.imported.names.len()).any(|i| self.imported_name(i) != pkg && self.imported_name(i).eq_ignore_ascii_case(&pkg)), "a package path spelled in another case")?;
                    let pi = match (0..self.p.imported.names.len()).find(|&i| self.imported_name(i) == pkg) {
                        Some(pi) => pi,
                        None => {
                            let (base, num) = fname_parts(&pkg);
                            // an empty batch stores no hash version, so a first entry takes the package's own
                            if self.p.imported.names.is_empty() {
                                self.p.imported.version = self.p.names.version;
                            }
                            add_name(&mut self.p.imported, base)?;
                            self.p.imported_numbers.push(num);
                            // as the cook lays it out: the package's own slot holds nothing
                            self.p.imports.push(NULL);
                            self.p.imported.names.len() - 1
                        }
                    };
                    self.p.public_hashes.push(export_hash(&name));
                    self.p.imports.push(PACKAGE_IMPORT | (pi as u64) << 32 | (self.p.public_hashes.len() - 1) as u64);
                }
                self.p.imports.len() - 1
            }
        };
        Ok(-(at as i32) - 1)
    }

    fn props(&mut self, ty: &str, data: &[Value], d: u32) -> Res<Props> {
        ensure(d < 32, "nesting")?;
        let s = self.s;
        let (ty, fields) = s.class_of(ty).ok_or_else(|| format!("{ty} is not written here"))?;
        let mut order: Vec<(u32, &'static str, &'static str)> = fields.iter().map(|(i, (n, t))| (*i, *n, *t)).collect();
        order.sort_unstable_by_key(|x| x.0);
        let (mut props, mut next) = (Vec::new(), 0u32);
        for e in data {
            let name = e.get("Name").and_then(Value::as_str).ok_or("a property without a name")?;
            ensure(e.get("ArrayIndex").and_then(Value::as_i64).unwrap_or(0) == 0, "a fixed-size array")?;
            let &(index, name, t) = order.iter().find(|(i, n, _)| *i >= next && *n == name).ok_or_else(|| format!("{ty} has no {name} after the last"))?;
            let zero = e.get("IsZero").and_then(Value::as_bool).ok_or("IsZero")?;
            let val = if zero {
                self.zero(t, e)?;
                None
            } else {
                Some(self.val(t, e, d).map_err(|x| format!("{x} in {ty}.{name}"))?)
            };
            props.push(Prop { index, name, t, val });
            next = index + 1;
        }
        #[allow(clippy::cast_possible_truncation)] // a class has far under 4G properties
        Ok(Props { ty, total: fields.len() as u32, props })
    }

    /// a property marked zero holds nothing, or only zero bytes
    fn zero(&mut self, t: &str, e: &Value) -> Res<()> {
        let v = e.get("Value");
        if v.is_none_or(|v| v.is_null() || v.as_array().is_some_and(Vec::is_empty)) || (t == "Name" && matches!(v.and_then(Value::as_str), Some("None" | ""))) {
            return Ok(());
        }
        // a zero name is None, whatever name sits first in the batch
        ensure(t != "Name", "a name marked zero with a value")?;
        let zero = matches!(self.val(t, e, 0)?, Val::Raw(b) if b.iter().all(|x| *x == 0));
        ensure(zero, "a property marked zero with a value")
    }

    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // each integer is range-checked first
    fn val(&mut self, t: &str, e: &Value, d: u32) -> Res<Val> {
        let v = e.get("Value").ok_or("a property without a value")?;
        let int = |lo: i128, hi: i128| -> Res<i128> {
            let n = v.as_i64().map(i128::from).or_else(|| v.as_u64().map(i128::from)).ok_or("an integer")?;
            ensure((lo..=hi).contains(&n), "an integer out of range")?;
            Ok(n)
        };
        Ok(Val::Raw(match t {
            "Bool" => vec![u8::from(v.as_bool().ok_or("a bool")?)],
            "Byte" => vec![int(0, 255)? as u8],
            "Int8" => (int(i8::MIN.into(), i8::MAX.into())? as i8).to_le_bytes().to_vec(),
            "Int16" => (int(i16::MIN.into(), i16::MAX.into())? as i16).to_le_bytes().to_vec(),
            "UInt16" => (int(0, u16::MAX.into())? as u16).to_le_bytes().to_vec(),
            "Int" => (int(i32::MIN.into(), i32::MAX.into())? as i32).to_le_bytes().to_vec(),
            "UInt32" => (int(0, u32::MAX.into())? as u32).to_le_bytes().to_vec(),
            "Int64" => (int(i64::MIN.into(), i64::MAX.into())? as i64).to_le_bytes().to_vec(),
            "UInt64" => (int(0, u64::MAX.into())? as u64).to_le_bytes().to_vec(),
            "Float" => float(v)?.to_le_bytes().to_vec(),
            "Object" => self.object(v.as_i64().ok_or("an object index")?)?.to_le_bytes().to_vec(),
            "Name" => self.name(v.as_str().ok_or("a name")?)?.to_vec(),
            "Struct<Guid>" => guid(wrapped(v)?)?,
            "Struct<LinearColor>" => {
                let c = wrapped(v)?;
                ["R", "G", "B", "A"].iter().map(|k| float(c.get(*k).ok_or("a color")?)).collect::<Res<Vec<f32>>>()?.into_iter().flat_map(f32::to_le_bytes).collect()
            }
            crate::xtra_zen::NANITE if self.s.nanite => {
                ensure(no_nanite(v), "a Nanite override")?;
                crate::xtra_zen::NO_NANITE.to_vec()
            }
            _ if t.starts_with("Enum<") && !t.contains(',') => {
                let en = t.strip_prefix("Enum<").and_then(|r| r.strip_suffix('>')).ok_or("an enum type")?;
                let members = self.s.enum_members(en).ok_or_else(|| format!("{en} is not known"))?;
                let m = v.as_str().ok_or("an enum member")?;
                let &(value, _) = members.iter().find(|(_, n)| **n == *m).ok_or_else(|| format!("{en} has no {m}"))?;
                // the reader names a value by its last member, so that one must be this
                ensure(value < 256 && members.iter().rfind(|(x, _)| *x == value).is_some_and(|(_, n)| **n == *m), "an enum member another shares")?;
                vec![value as u8]
            }
            _ => {
                if let Some(st) = t.strip_prefix("Struct<").and_then(|r| r.strip_suffix('>')) {
                    ensure(!crate::xtra_native_route::CUSTOM.contains(&st), "a struct read its own way")?;
                    return Ok(Val::Struct(self.props(st, v.as_array().ok_or("a struct's fields")?, d + 1)?));
                }
                if let Some(inner) = t.strip_prefix("Array<").and_then(|r| r.strip_suffix('>')) {
                    let items = v.as_array().ok_or("an array's items")?;
                    return Ok(Val::Array(items.iter().map(|i| self.val(inner, i, d + 1)).collect::<Res<_>>()?));
                }
                return Err(format!("{t} is not written here"));
            }
        }))
    }

    /// the zen dependency lists of these exports: a zen package lists no script object as one
    #[allow(clippy::cast_possible_truncation)] // far under 4G entries
    fn deps(&mut self, exports: &[Value]) -> Res<(Vec<[u32; 5]>, Vec<i32>)> {
        let (mut heads, mut entries) = (Vec::new(), Vec::new());
        for e in exports {
            let first = entries.len();
            let mut h = [0u32; 5];
            for (c, key) in DEPS.iter().enumerate() {
                for x in e.get(*key).and_then(Value::as_array).ok_or("dependencies")? {
                    let k = x.as_i64().ok_or("a dependency")?;
                    if k < 0 && self.path(k).is_ok_and(|(_, pkg)| pkg.starts_with("/Script/")) {
                        continue;
                    }
                    entries.push(self.object(k)?);
                    h[c + 1] += 1;
                }
            }
            h[0] = if entries.len() == first { u32::MAX } else { first as u32 };
            heads.push(h);
        }
        Ok((heads, entries))
    }
}

fn list<'a>(j: &'a Value, k: &str) -> Res<&'a [Value]> {
    j.get(k).and_then(Value::as_array).map(Vec::as_slice).ok_or_else(|| format!("no {k}"))
}

/// The game's package with the carried JSON's values, names, imports and dependencies, or why not.
pub(crate) fn write(game: &[u8], game_json: &Value, edited: &Value, s: &Schema, scripts: &Scripts) -> Res<Vec<u8>> {
    let p = Package::read(game)?;
    ensure(p.bulk == 0u64.to_le_bytes(), "bulk data")?;
    ensure(!p.names.names.is_empty() && p.names.version == CITY_HASH, "a name batch hashed another way")?;
    ensure(p.imported.names.is_empty() || p.imported.version == p.names.version, "name batches of two hash versions")?;
    cooked(p.flags)?;
    let (_, classes) = instance(&p, scripts)?;
    let (gx, ex) = (list(game_json, "Exports")?, list(edited, "Exports")?);
    ensure(gx.len() == p.exports.len() && ex.len() == gx.len(), "export count")?;
    ensure(p.exports.iter().zip(gx).all(|(e, g)| p.name_of(e.name).as_deref() == g.get("ObjectName").and_then(Value::as_str)), "exports named unlike the game's JSON")?;
    // imports keep their legacy indices, so the carry may only add after the game's
    let (gi, ei) = (list(game_json, "Imports")?, list(edited, "Imports")?);
    ensure(ei.starts_with(gi), "the carry changed the game's imports")?;
    for (g, e) in gx.iter().zip(ex) {
        for f in ["$type", "ClassIndex", "SuperIndex", "TemplateIndex", "OuterIndex", "ObjectName", "ObjectFlags", "ObjectGuid", "Extras"] {
            ensure(g.get(f) == e.get(f), &format!("the carry changed an export's {f}"))?;
        }
    }
    let names = index(&p.names);
    let mut w = Writer { p, s, scripts, imports: gi, names, frozen: true };
    let mut rests = Vec::new();
    for (k, e) in gx.iter().enumerate() {
        let have = Values::read(&w.p.exports[k].data, classes[k], s)?;
        if classes[k] != MIC {
            ensure(e.get("Data") == ex[k].get("Data"), "the carry changed the user data")?;
            rests.push(have.rest);
            continue;
        }
        ensure(w.props(MIC, list(e, "Data")?, 0)? == have.props, "the game's JSON does not encode to its own values")?;
        rests.push(have.rest);
    }
    ensure(w.deps(gx)? == (w.p.dep_headers.clone(), w.p.dep_entries.clone()), "the game's JSON does not encode to its own dependencies")?;
    w.frozen = false;
    w.imports = ei;
    for (k, e) in ex.iter().enumerate().filter(|(k, _)| classes[*k] == MIC) {
        let props = w.props(MIC, list(e, "Data")?, 0)?;
        w.p.exports[k].data = Values { props, rest: std::mem::take(&mut rests[k]) }.write();
    }
    (w.p.dep_headers, w.p.dep_entries) = w.deps(ex)?;
    let out = w.p.write()?;
    let back = Package::read(&out)?;
    for (e, class) in back.exports.iter().zip(&classes) {
        Values::read(&e.data, class, s)?;
    }
    Ok(out)
}

/// What a material instance package means, with nothing that depends on where its names and imports sit.
pub(crate) fn meaning(b: &[u8], s: &Schema, scripts: &Scripts) -> Res<Value> {
    let p = Package::read(b)?;
    let (_, classes) = instance(&p, scripts)?;
    let name = |w: u64| -> Res<String> { p.name_of(w).ok_or_else(|| "a name index".into()) };
    let id = |id: u64| -> String {
        match id >> 62 {
            _ if id == NULL => "null".into(),
            0 => format!("export {id}"),
            1 => scripts.get(&id).map_or_else(|| format!("script {id:x}"), |(n, m)| format!("{m}.{n}")),
            2 => {
                let (pi, hi) = (((id >> 32) & 0x3fff_ffff) as usize, (id & 0xffff_ffff) as usize);
                let pkg = p.imported.names.get(pi).map_or_else(|| "?".into(), |n| joined(&n.text, p.imported_numbers[pi]));
                format!("{pkg}#{:016x}", p.public_hashes.get(hi).copied().unwrap_or_default())
            }
            _ => format!("other {id:x}"),
        }
    };
    #[allow(clippy::cast_sign_loss)] // a negative index is an import's
    let index = |i: i32| -> String {
        match i {
            0 => "null".into(),
            i if i < 0 => p.imports.get((-i - 1) as usize).map_or_else(|| "bad".into(), |x| id(*x)),
            i => format!("export {}", i - 1),
        }
    };
    fn val(p: &Package, t: &str, v: &Val, name: &dyn Fn(u64) -> Res<String>, index: &dyn Fn(i32) -> String) -> Res<Value> {
        Ok(match v {
            Val::Raw(b) if t == TEXTS => json!(texts(p, b)?),
            Val::Raw(b) if t == "Name" => Value::from(name(u64::from_le_bytes(b[..8].try_into().map_err(|_| "a name")?))?),
            Val::Raw(b) if t == "Object" => Value::from(index(i32::from_le_bytes(b[..4].try_into().map_err(|_| "an object")?))),
            Val::Raw(b) => Value::from(b.iter().map(|x| format!("{x:02x}")).collect::<String>()),
            Val::Struct(x) => props(p, x, name, index)?,
            Val::Array(items) => {
                let inner = t.strip_prefix("Array<").and_then(|r| r.strip_suffix('>')).unwrap_or_default();
                Value::Array(items.iter().map(|i| val(p, inner, i, name, index)).collect::<Res<_>>()?)
            }
        })
    }
    fn props(p: &Package, of: &Props, name: &dyn Fn(u64) -> Res<String>, index: &dyn Fn(i32) -> String) -> Res<Value> {
        Ok(Value::Array(of.props.iter().map(|x| Ok(json!([x.name, x.val.as_ref().map(|v| val(p, x.t, v, name, index)).transpose()?]))).collect::<Res<_>>()?))
    }
    let mut exports = Vec::new();
    for (k, e) in p.exports.iter().enumerate() {
        let v = Values::read(&e.data, classes[k], s)?;
        let h = p.dep_headers.get(k).ok_or("dependency headers")?;
        let mut at = if h[0] == u32::MAX { 0 } else { h[0] as usize };
        let mut deps = Vec::new();
        for n in &h[1..] {
            let mut l: Vec<String> = p.dep_entries.get(at..at + *n as usize).ok_or("dependency entries")?.iter().map(|i| index(*i)).filter(|r| !r.starts_with("/Script/")).collect();
            l.sort();
            deps.push(l);
            at += *n as usize;
        }
        exports.push(json!({
            "name": name(e.name)?, "outer": id(e.outer), "class": id(e.class), "super": id(e.super_index), "template": id(e.template),
            "hash": format!("{:016x}", e.public_hash), "flags": e.flags, "filter": e.filter,
            "values": props(&p, &v.props, &name, &index)?, "rest": v.rest.iter().map(|x| format!("{x:02x}")).collect::<String>(), "deps": deps,
        }));
    }
    let hashes = |b: &Names| b.names.iter().map(|n| (n.text.clone(), Value::from(format!("{:016x}", n.hash)))).collect::<serde_json::Map<_, _>>();
    Ok(json!({
        "name": name(p.name)?, "flags": p.flags, "exports": exports,
        "name hashes": hashes(&p.names), "imported hashes": hashes(&p.imported), "versions": [p.names.version, p.imported.version],
    }))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn guids_and_floats_read_as_the_tool_spells_them() {
        assert_eq!(guid(&json!("{00000001-0002-0003-0004-000500000006}")).unwrap(), [1, 0, 0, 0, 3, 0, 2, 0, 5, 0, 4, 0, 6, 0, 0, 0]);
        assert!(guid(&json!("{0001-0002}")).is_err());
        assert_eq!(float(&json!("+0")).unwrap().to_bits(), 0);
        assert_eq!(float(&json!("-0")).unwrap().to_bits(), 0x8000_0000);
        assert_eq!(float(&json!(0.1)).unwrap(), 0.1f32);
        assert!(float(&json!("1.5")).is_err());
        // two hex digits swapped for one wide letter, and a sign the radix parse would take
        assert!(guid(&json!("{0000000\u{e9}-0002-0003-0004-000500000006}")).is_err());
        assert!(guid(&json!("{+0000001-0002-0003-0004-000500000006}")).is_err());
    }

    use crate::xtra_zen::tests::sample;

    fn writer<'a>(p: Package, s: &'a Schema, scripts: &'a Scripts, imports: &'a [Value]) -> Writer<'a> {
        Writer { names: index(&p.names), p, s, scripts, imports, frozen: false }
    }

    /// a texture's legacy imports: its package, then the texture in it
    fn texture(pkg: &str) -> Vec<Value> {
        vec![json!({ "ClassName": "Package", "OuterIndex": 0, "ObjectName": pkg }), json!({ "ClassName": "Texture2D", "OuterIndex": -1, "ObjectName": pkg.rsplit('/').next() })]
    }

    #[test]
    fn a_first_imported_package_takes_the_package_hash_version() {
        let mut p = sample();
        p.imported = Names::default();
        p.imported_numbers.clear();
        p.imports.retain(|id| id >> 62 != 2);
        let (s, scripts, imports) = (Schema::empty(), Scripts::new(), texture("/Game/T/T_New"));
        let mut w = writer(p, &s, &scripts, &imports);
        assert_eq!(w.object(-2), Ok(-3));
        let back = Package::read(&w.p.write().unwrap()).unwrap();
        assert_eq!(back.imported.names[0].text, "/Game/T/T_New");
        assert_eq!(back.imported.version, back.names.version);
    }

    #[test]
    fn new_names_decline_where_the_game_would_hash_them_otherwise() {
        let mut b = Names { version: 1, names: vec![] };
        assert_eq!(add_name(&mut b, "c"), Err("a name batch hashed another way".into()));
        b.version = CITY_HASH;
        assert!(add_name(&mut b, "a\0b").is_err() && add_name(&mut b, &"x".repeat(1024)).is_err(), "names past what an FName holds");
        assert!(add_name(&mut b, "MI_\u{c4}").is_err(), "a letter only Unicode lowercases");
        b.names.push(Name { text: "a".into(), hash: name_hash("b") });
        assert!(add_name(&mut b, "b").is_err(), "a hash another name has");
        assert_eq!(add_name(&mut b, "c"), Ok(1));
        let (s, scripts) = (Schema::empty(), Scripts::new());
        let imports = texture("/Game/T/T_\u{c4}");
        assert!(writer(sample(), &s, &scripts, &imports).object(-2).is_err(), "a texture named with such a letter");
        let imports = texture("/game/t/t_b");
        assert_eq!(writer(sample(), &s, &scripts, &imports).object(-2), Err("a package path spelled in another case".into()));
    }

    #[test]
    fn a_name_marked_zero_is_none() {
        let (s, scripts) = (Schema::empty(), Scripts::new());
        let mut w = writer(sample(), &s, &scripts, &[]);
        assert!(w.zero("Name", &json!({ "Value": "None" })).is_ok());
        assert!(w.zero("Name", &json!({ "Value": null })).is_ok());
        assert!(w.zero("Name", &json!({ "Value": "/Game/M/MI_A" })).is_err(), "the batch's first name encodes as zero bytes");
    }

    #[test]
    fn write_declines_what_it_cannot_carry_exactly() {
        let s = Schema::empty();
        let scripts = Scripts::from([((1u64 << 62) | 5, (MIC.to_string(), "/Script/Engine".to_string()))]);
        let export = json!({ "ObjectName": "MI_A", "ObjectGuid": "{00000000-0000-0000-0000-000000000000}", "Data": [] });
        let j = |imports: Vec<Value>, guid: &str| {
            let mut e = export.clone();
            e["ObjectGuid"] = json!(guid);
            json!({ "Imports": imports, "Exports": [e.clone(), e] })
        };
        let zero = "{00000000-0000-0000-0000-000000000000}";
        let game = j(texture("/Game/T/T_B"), zero);
        let run = |p: Package, edited: &Value| write(&p.write().unwrap(), &game, edited, &s, &scripts);
        let mut p = sample();
        p.bulk = [8u64.to_le_bytes(), [1; 8]].concat();
        assert_eq!(run(p, &game), Err("bulk data".into()));
        let mut p = sample();
        p.imported.version = 1;
        assert_eq!(run(p, &game), Err("name batches of two hash versions".into()));
        let mut p = sample();
        p.names.version = 1;
        p.imported.version = 1;
        assert_eq!(run(p, &game), Err("a name batch hashed another way".into()));
        let mut p = sample();
        p.flags = 0x8000_0000;
        assert_eq!(run(p, &game), Err("package flags 80000000".into()));
        let mut p = sample();
        p.exports[1].name = 0;
        assert_eq!(run(p, &game), Err("exports named unlike the game's JSON".into()));
        assert_eq!(run(sample(), &j(texture("/Game/T/T_C"), zero)), Err("the carry changed the game's imports".into()));
        assert_eq!(run(sample(), &j(texture("/Game/T/T_B"), "{00000000-0000-0000-0000-000000000001}")), Err("the carry changed an export's ObjectGuid".into()));
    }

    #[test]
    fn only_a_nanite_override_of_nothing_is_written() {
        let none = json!([{
            "OverrideMaterialRef": { "AssetPath": { "PackageName": null, "AssetName": null }, "SubPathString": null },
            "bEnableOverride": false, "OverrideMaterial": 0, "bSerializeAsCookedData": true,
            "Value": [{ "Name": "bEnableOverride", "ArrayIndex": 0, "IsZero": true, "Value": false }]
        }]);
        assert!(no_nanite(&none));
        for (at, other) in [
            ("/0/OverrideMaterial", json!(-3)), ("/0/bEnableOverride", json!(true)), ("/0/bSerializeAsCookedData", json!(false)), ("/0/Value/0/IsZero", json!(false)),
            ("/0/Value/0/Value", json!(true)), ("/0/OverrideMaterialRef/AssetPath/AssetName", json!("M")), ("/0/OverrideMaterialRef/SubPathString", json!("S")), ("/0/Value", json!([])),
        ] {
            let mut v = none.clone();
            *v.pointer_mut(at).unwrap() = other;
            assert!(!no_nanite(&v), "{at}");
        }
    }

    #[test]
    fn a_carried_value_writes_and_reads_back() {
        let s = Schema::of_class(MIC, &[(0, "P", "Int"), (1, "Q", "Int")]);
        let scripts = Scripts::from([((1u64 << 62) | 5, (MIC.to_string(), "/Script/Engine".to_string()))]);
        let mut p = sample();
        p.dep_headers = vec![[u32::MAX, 0, 0, 0, 0]; 2];
        p.dep_entries.clear();
        // no values of a two-field class: one last fragment skipping both
        p.exports[1].data = vec![2, 1, 0, 0, 0, 0];
        let export =|q: Option<i64>| {
            let data = q.map_or_else(Vec::new, |q| vec![json!({ "Name": "Q", "IsZero": false, "Value": q })]);
            json!({ "ObjectName": "MI_A", "Data": data, "CreateBeforeCreateDependencies": [], "SerializationBeforeCreateDependencies": [], "CreateBeforeSerializationDependencies": [], "SerializationBeforeSerializationDependencies": [] })
        };
        let j = |q: i64| json!({ "Imports": [], "Exports": [export(Some(q)), export(None)] });
        let out = write(&p.write().unwrap(), &j(5), &j(6), &s, &scripts).unwrap();
        let back = Package::read(&out).unwrap();
        assert_eq!(back.exports[0].data, [0x01, 0x03, 6, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(back.exports[1].data, p.exports[1].data);
        assert_eq!(write(&p.write().unwrap(), &j(5), &j(5), &s, &scripts).unwrap(), p.write().unwrap(), "nothing carried writes the game's bytes");
    }

    pub(crate) fn first_difference(a: &Value, b: &Value, at: &str) -> Option<String> {
        match (a, b) {
            // every key is looked at from both sides, which doubles with each level when nothing differs
            _ if a == b => None,
            (Value::Object(x), Value::Object(y)) => x.keys().chain(y.keys()).find_map(|k| first_difference(x.get(k).unwrap_or(&Value::Null), y.get(k).unwrap_or(&Value::Null), &format!("{at}.{k}"))),
            (Value::Array(x), Value::Array(y)) if x.len() == y.len() => x.iter().zip(y).enumerate().find_map(|(i, (p, q))| first_difference(p, q, &format!("{at}[{i}]"))),
            _ if a == b => None,
            _ => Some(format!("{at}: {} | {}", a.to_string().chars().take(160).collect::<String>(), b.to_string().chars().take(160).collect::<String>())),
        }
    }

    /// Every carried material instance of the RX_FIXTURES runs, written natively, against the package the tool route wrote.
    #[test]
    #[ignore = "reads the fixture runs and the game's containers (RX_FIXTURES, RX_PAKS, RX_GAME_JSON, RX_MI_USMAP)"]
    fn carried_materials_mean_what_the_tool_route_wrote() {
        const CARRIED_FLOOR: usize = 3000;
        use crate::xtra_iostore_read::{aes_key, Container, Index};
        use rayon::prelude::*;
        let var = |k: &str| std::path::PathBuf::from(std::env::var(k).expect(k));
        let paks = var("RX_PAKS");
        // the first of these folders that has a file's game JSON: the frozen copy, then RX_GAME_JSON_ALSO
        let more = std::env::var("RX_GAME_JSON_ALSO").unwrap_or_default();
        let game_json: Vec<std::path::PathBuf> = std::iter::once(var("RX_GAME_JSON")).chain(more.split(';').filter(|d| !d.is_empty()).map(Into::into)).collect();
        let s = Schema::of(&crate::xtra_usmap_diff::Mapping::load(&var("RX_MI_USMAP")).unwrap()).unwrap();
        let key = aes_key();
        let scripts = crate::xtra_native_route::classes(&paks, &key).unwrap();
        let stock = Index::stock(&paks, &key).unwrap();
        let mapped: std::collections::HashSet<u64> = stock.containers().iter().flat_map(|c| crate::xtra_container_write::shader_mapped(c, &key).unwrap()).collect();
        let shader_mapped = std::sync::Mutex::new(Vec::new());
        let mut work = Vec::new();
        for root in std::env::var("RX_FIXTURES").unwrap().split(';') {
            for m in std::fs::read_dir(root).unwrap().flatten().map(|e| e.path()) {
                // packed is the tool's own pack, fixed its copy after the names step, which older runs kept alone
                let stage = m.join("stage");
                let Ok(c) = Container::open(&stage.join("packed.utoc"), &key).or_else(|_| Container::open(&stage.join("fixed.utoc"), &key)) else { continue };
                for f in c.files().unwrap().into_iter().filter(|f| f.raw.to_ascii_lowercase().ends_with(".uasset")) {
                    let rel = f.raw.trim_start_matches("../").trim_end_matches(".uasset").to_string();
                    let edited = m.join("edited_json").join(format!("{rel}.json"));
                    if edited.exists() {
                        // a container mounted at Marvel/ names its files without that root
                        let gj = game_json.iter().flat_map(|d| [d.join(format!("{rel}.json")), d.join(format!("Marvel/{rel}.json"))]).find(|p| p.exists()).unwrap_or_default();
                        let legacy = std::fs::metadata(m.join("final_uassets").join(format!("{rel}.uasset"))).map(|x| x.len()).ok();
                        work.push((format!("{}:{rel}", m.file_name().unwrap().to_string_lossy()), c.read_entry(f.entry, &key).unwrap(), edited, gj, legacy));
                    }
                }
            }
        }
        let t = std::time::Instant::now();
        // (cooked header size differs from the tool's, the tool's is the legacy header's length, packages compared, name batches holding other texts)
        let sizes = std::sync::Mutex::new((0usize, 0usize, 0usize, 0usize));
        let differ = std::sync::Mutex::new(Vec::new());
        let outcomes: Vec<(String, String)> = work
            .par_iter()
            .map(|(at, tool, edited, gj, legacy)| {
                let go = || -> Res<String> {
                    let tp = Package::read(tool).map_err(|e| format!("tool package: {e}"))?;
                    let own = tp.own_name().ok_or("own name")?;
                    let game = stock.package(&own, &key).ok_or("no game copy")?;
                    if mapped.contains(&crate::xtra_container_write::package_id(&own)) { shader_mapped.lock().unwrap().push((game.len(), own.clone())); }
                    let (gj, ej) = (crate::xtra_niagara::read_json(gj).map_err(|_| "no game JSON")?, crate::xtra_niagara::read_json(edited)?);
                    let native = write(&game, &gj, &ej, &s, &scripts).map_err(|e| format!("declined: {e}"))?;
                    let np = Package::read(&native)?;
                    let mut z = sizes.lock().unwrap();
                    z.0 += usize::from(np.cooked_header_size != tp.cooked_header_size);
                    if np.cooked_header_size != tp.cooked_header_size { differ.lock().unwrap().push((native.len(), at.clone(), np.cooked_header_size, tp.cooked_header_size)); }
                    z.1 += usize::from(Some(u64::from(tp.cooked_header_size)) == *legacy);
                    z.2 += 1;
                    drop(z);
                    let (mut a, mut b) = (meaning(&native, &s, &scripts)?, meaning(tool, &s, &scripts).map_err(|e| format!("tool output unread: {e}"))?);
                    // the native write keeps the game's unused names and imported packages, which the tool drops: hashes are compared where both hold the text
                    for k in ["name hashes", "imported hashes"] {
                        let (x, y) = (a[k].as_object().cloned().unwrap_or_default(), b[k].as_object().cloned().unwrap_or_default());
                        sizes.lock().unwrap().3 += usize::from(x.keys().ne(y.keys()));
                        a[k] = Value::Object(x.iter().filter(|(t, _)| y.contains_key(*t)).map(|(t, h)| (t.clone(), h.clone())).collect());
                        b[k] = Value::Object(y.into_iter().filter(|(t, _)| x.contains_key(t)).collect());
                    }
                    Ok(first_difference(&a, &b, "").map_or_else(|| "same".into(), |d| format!("DIFFERS {d}")))
                };
                (at.clone(), go().unwrap_or_else(|e| e))
            })
            .collect();
        let mut tally = std::collections::BTreeMap::<String, (usize, String)>::new();
        for (at, k) in &outcomes {
            let kind = if k.starts_with("DIFFERS") { k.split(':').next().unwrap_or_default().to_string() } else { k.split(" in ").next().unwrap_or_default().to_string() };
            tally.entry(kind).or_insert((0, format!("{at} {k}"))).0 += 1;
        }
        let z = sizes.into_inner().unwrap();
        let mut differ = differ.into_inner().unwrap();
        differ.sort();
        let mut seen = std::collections::HashSet::new();
        differ.retain(|d| seen.insert(d.1.split_once(':').map(|x| x.1.to_string()).unwrap_or_default()));
        eprintln!("smallest packages whose cooked header size differs (bytes, package, native, tool): {:#?}", &differ[..differ.len().min(8)]);
        eprintln!("{} carried files in {:.2} s\n{tally:#?}\ncooked header size: native differs from the tool's in {} of {}, the tool's equals the legacy .uasset length in {}\nname batches holding other texts than the tool's: {}", outcomes.len(), t.elapsed().as_secs_f32(), z.0, z.2, z.1, z.3);
        let mut listed = shader_mapped.into_inner().unwrap();
        listed.sort();
        eprintln!("the game lists shader maps for {} of them", listed.len());
        listed.dedup();
        eprintln!("smallest of those packages (bytes, name): {:#?}", &listed[..listed.len().min(3)]);
        let same = outcomes.iter().filter(|(_, k)| k == "same").count();
        let differ = outcomes.iter().filter(|(_, k)| k.starts_with("DIFFERS")).count();
        assert!(outcomes.len() >= CARRIED_FLOOR && differ == 0 && same * 10 >= outcomes.len() * 9, "{same} same, {differ} differ of {}", outcomes.len());
    }
}
