//! A cooked 5.3 material instance read with a USMAP into the parts of UAssetTool's JSON the relayout reads, or why it declines.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use base64::Engine;
use serde_json::{json, Map, Value};

use crate::xtra_asset_read::Room;
use crate::xtra_layout_write::{ensure, fstring, i32_at, i64_at, mask_len, summary, u32_at, EXPORT, IMPORT};
use crate::xtra_usmap_diff::{flat, unpacked, Enums, Mapping, Structs};

type Res<T> = Result<T, String>;
pub(crate) type Fields = HashMap<u32, (&'static str, &'static str)>;

/// The one copy of a mapping's name or type, never freed: every value read names its own, over every core, and the mappings share the same few hundred.
pub(crate) fn kept(text: &str) -> &'static str {
    static KEPT: std::sync::Mutex<std::collections::BTreeSet<&'static str>> = std::sync::Mutex::new(std::collections::BTreeSet::new());
    let mut all = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(k) = all.get(text) {
        return k;
    }
    let k: &'static str = Box::leak(text.into());
    all.insert(k);
    k
}

/// The classes proven equal to the tool's reading, as their whole library came out the same
const CLASSES: &[&str] = &["MaterialInstanceConstant"];
/// read beside a material instance from a zen package alone
const BESIDE: &str = crate::xtra_zen::USER_DATA;
const OBJ: &str = "UAssetAPI.PropertyTypes.Objects.";
const STRUCTS: &str = "UAssetAPI.PropertyTypes.Structs.";
const ZERO_GUID: &str = "{00000000-0000-0000-0000-000000000000}";

/// What one USMAP stores of these classes and every struct they hold, each struct's properties by index.
pub(crate) struct Schema {
    fields: HashMap<&'static str, Fields>,
    enums: std::sync::Arc<Enums>,
    /// the Nanite override's first property is its flag, as xtra_zen.rs reads it
    pub(crate) nanite: bool,
}

impl Schema {
    pub(crate) fn of(m: &Mapping) -> Res<Schema> {
        Schema::with_structs(m).map(|(s, _)| s)
    }

    /// The same, with every struct it reaches: unpacking the whole mapping takes far longer.
    pub(crate) fn with_structs(m: &Mapping) -> Res<(Schema, Structs)> {
        let asked: Vec<&str> = CLASSES.iter().copied().chain([BESIDE, "MaterialOverrideNanite"]).collect();
        let (structs, enums) = unpacked(m)?.of(&asked)?;
        Ok((Schema::from_structs(&structs, enums.into()), structs))
    }

    fn from_structs(structs: &Structs, enums: std::sync::Arc<Enums>) -> Schema {
        // the tool finds a struct by its name in any case, so two that differ only in case are not read here
        let mut cased: HashMap<String, usize> = HashMap::new();
        structs.keys().for_each(|k| *cased.entry(k.to_lowercase()).or_default() += 1);
        let mut fields = HashMap::new();
        let mut todo: Vec<String> = CLASSES.iter().chain([&BESIDE]).map(|c| (*c).to_string()).collect();
        while let Some(n) = todo.pop() {
            if fields.contains_key(n.as_str()) || !structs.contains_key(&*n) || cased.get(&n.to_lowercase()) != Some(&1) || crate::xtra_native_route::CUSTOM.contains(&n.as_str()) {
                continue;
            }
            let f = flat(structs, &n);
            f.values().flat_map(|(_, t)| t.split("Struct<").skip(1).filter_map(|s| s.split(['>', ',']).next())).for_each(|s| todo.push(s.to_string()));
            fields.insert(kept(&n), f.into_iter().map(|(i, (n, t))| (i, (kept(&n), kept(&t)))).collect());
        }
        let nanite = flat(structs, "MaterialOverrideNanite").get(&0).is_some_and(|(n, t)| n == "bEnableOverride" && t == "Bool");
        Schema { fields, enums, nanite }
    }

    #[cfg(test)]
    pub(crate) fn from_whole(m: &Mapping) -> Res<Schema> {
        let (structs, enums) = crate::xtra_usmap_diff::layout_all(m)?;
        Ok(Schema::from_structs(&structs, enums))
    }

    /// Whether both store each class the same way, with the same members in each enum a class holds.
    #[cfg(test)]
    pub(crate) fn same(&self, other: &Schema) -> bool {
        let held = self.fields.values().flat_map(HashMap::values).flat_map(|p| p.1.split("Enum<").skip(1)).filter_map(|t| t.split(['>', ',']).next());
        self.fields == other.fields && self.nanite == other.nanite && self.enums.len() == other.enums.len() && held.into_iter().all(|e| self.enums.get(e) == other.enums.get(e))
    }

    #[cfg(test)]
    pub(crate) fn empty() -> Schema {
        Schema { fields: HashMap::new(), enums: std::sync::Arc::default(), nanite: false }
    }

    /// one class's properties as (index, name, type)
    #[cfg(test)]
    pub(crate) fn of_class(ty: &str, props: &[(u32, &str, &str)]) -> Schema {
        let fields = props.iter().map(|(i, n, t)| (*i, (kept(n), kept(t)))).collect();
        Schema { fields: [(kept(ty), fields)].into_iter().collect(), enums: std::sync::Arc::default(), nanite: false }
    }

    #[cfg(test)]
    pub(crate) fn and_class(mut self, ty: &str, props: &[(u32, &str, &str)]) -> Schema {
        self.fields.extend(Schema::of_class(ty, props).fields);
        self
    }

    #[cfg(test)]
    pub(crate) fn with_enum(mut self, name: &str, value: u64, member: &str) -> Schema {
        self.enums = std::sync::Arc::new([(name.into(), vec![(value, member.into())])].into_iter().collect());
        self
    }

    pub(crate) fn types(&self) -> impl Iterator<Item = (&'static str, &Fields)> {
        self.fields.iter().map(|(ty, f)| (*ty, f))
    }

    /// The same with the class's name.
    pub(crate) fn class_of(&self, ty: &str) -> Option<(&'static str, &Fields)> {
        self.fields.get_key_value(ty).map(|(ty, f)| (*ty, f))
    }

    pub(crate) fn fields_of(&self, ty: &str) -> Option<&Fields> {
        self.fields.get(ty)
    }

    pub(crate) fn enum_members(&self, e: &str) -> Option<&Vec<(u64, std::sync::Arc<str>)>> {
        self.enums.get(e)
    }
}

struct Cursor<'a> {
    b: &'a [u8],
    o: usize,
    s: &'a Schema,
    names: &'a [String],
    imports: i64,
    exports: i64,
    room: &'a mut Room,
}

/// About what one property takes as JSON in memory.
const OBJECT: usize = 2048;

fn inside<'a>(t: &'a str, pre: &str, post: &str) -> &'a str {
    t.strip_prefix(pre).and_then(|r| r.strip_suffix(post)).unwrap_or_default()
}

fn base(ty: &str, name: &str, zero: bool) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("$type".into(), Value::from(format!("{ty}, UAssetAPI")));
    m.insert("Name".into(), Value::from(name));
    m.insert("ArrayIndex".into(), Value::from(0));
    m.insert("IsZero".into(), Value::from(zero));
    m.insert("PropertyTagFlags".into(), Value::from("None"));
    m.insert("PropertyTagExtensions".into(), Value::from("NoExtension"));
    m
}

fn wrapper(struct_type: &str, name: &str, zero: bool, value: Vec<Value>) -> Value {
    let mut m = base(&format!("{STRUCTS}StructPropertyData"), name, zero);
    m.insert("StructType".into(), Value::from(struct_type));
    m.insert("SerializeNone".into(), Value::from(true));
    m.insert("StructGUID".into(), Value::from(ZERO_GUID));
    m.insert("SerializationControl".into(), Value::from("NoExtension"));
    m.insert("Operation".into(), Value::from("None"));
    m.insert("Value".into(), Value::Array(value));
    Value::Object(m)
}

/// a color's part as the tool's JSON spells it: stored whole, so its zero keeps the sign
fn part(v: f32) -> Res<Value> {
    if v.to_bits() == 0x8000_0000 { Ok(Value::from("-0")) } else { float(v) }
}

/// a float as the tool's JSON spells it: zero as "+0", anything it would spell another way declined
fn float(v: f32) -> Res<Value> {
    ensure(v.is_finite(), "a float that is not finite")?;
    if v == 0.0 {
        ensure(v.is_sign_positive(), "negative zero")?;
        return Ok(Value::from("+0"));
    }
    Ok(Value::from(f64::from(v)))
}

impl Cursor<'_> {
    fn take(&mut self, n: usize) -> Res<&[u8]> {
        let s = self.b.get(self.o..self.o.checked_add(n).ok_or("length")?).ok_or("export data ends early")?;
        self.o += n;
        Ok(s)
    }
    fn u8(&mut self) -> Res<u8> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Res<u16> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Res<u32> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn f32(&mut self) -> Res<f32> {
        self.u32().map(f32::from_bits)
    }
    fn fname(&mut self) -> Res<String> {
        let (k, num) = (self.u32()? as usize, self.u32()?);
        fname(self.names, k, num)
    }
    fn object(&mut self) -> Res<i64> {
        let v = i64::from(self.u32()? as i32);
        ensure(v >= -self.imports && v <= self.exports, "object index")?;
        Ok(v)
    }

    /// an unversioned header: its fragments (skip, zeroes, last, count) and the zero bit of each property it marks
    fn header(&mut self) -> Res<(Vec<u16>, Vec<u8>)> {
        let (mut frags, mut nz) = (Vec::new(), 0usize);
        loop {
            let h = self.u16()?;
            frags.push(h);
            if h & 128 != 0 {
                nz += (h >> 9) as usize;
            }
            if h & 256 != 0 {
                break;
            }
            ensure(frags.len() < 4096, "header fragments")?;
        }
        Ok((frags, self.take(mask_len(nz))?.to_vec()))
    }

    fn fields(&mut self, ty: &str, d: u32) -> Res<Vec<Value>> {
        ensure(d < 32, "nesting")?;
        let (frags, mask) = self.header()?;
        let s = self.s;
        let schema = s.fields.get(ty).ok_or_else(|| format!("{ty} is not read here"))?;
        let (mut out, mut index, mut z) = (Vec::new(), 0u32, 0usize);
        for h in frags {
            index += u32::from(h & 127);
            for _ in 0..(h >> 9) {
                let (name, t) = schema.get(&index).ok_or_else(|| format!("{ty} index {index}"))?;
                ensure(!name.ends_with(']'), "a fixed-size array")?;
                index += 1;
                let zero = h & 128 != 0 && {
                    z += 1;
                    mask[(z - 1) / 8] & (1 << ((z - 1) % 8)) != 0
                };
                out.push(self.property(name, t, zero, d).map_err(|e| format!("{e} in {ty}.{name}"))?);
            }
        }
        Ok(out)
    }

    fn property(&mut self, name: &str, t: &str, zero: bool, d: u32) -> Res<Value> {
        self.room.take(OBJECT)?;
        let put = |ty: &str, v: Value| simple(ty, name, zero, v);
        Ok(match t {
            "Bool" => {
                let v = !zero && {
                    let b = self.u8()?;
                    ensure(b <= 1, "bool")?;
                    b == 1
                };
                put("BoolPropertyData", Value::from(v))
            }
            "Int" => {
                let v = if zero { 0 } else { self.u32()? as i32 };
                put("IntPropertyData", Value::from(v))
            }
            "UInt32" if !zero => {
                let v = self.u32()?;
                put("UInt32PropertyData", Value::from(v))
            }
            "Float" => {
                let v = if zero { 0.0 } else { self.f32()? };
                put("FloatPropertyData", float(v)?)
            }
            "Object" => {
                let v = if zero { 0 } else { self.object()? };
                put("ObjectPropertyData", Value::from(v))
            }
            "Name" if !zero => {
                let v = self.fname()?;
                put("NamePropertyData", Value::from(v))
            }
            "Struct<Guid>" => {
                let inner = if zero { Vec::new() } else { vec![self.guid(name)?] };
                wrapper("Guid", name, zero, inner)
            }
            "Struct<LinearColor>" => {
                let inner = if zero { Vec::new() } else { vec![self.color(name)?] };
                wrapper("LinearColor", name, zero, inner)
            }
            _ if t.starts_with("Enum<") && !t.contains(',') => {
                let e = inside(t, "Enum<", ">");
                let b = if zero { 0 } else { u64::from(self.u8()?) };
                let member = self.s.enums.get(e).and_then(|m| m.iter().rfind(|(v, _)| *v == b)).ok_or_else(|| format!("{e} has no member {b}"))?;
                let mut m = base(&format!("{OBJ}EnumPropertyData"), name, zero);
                m.insert("EnumType".into(), Value::from(e));
                m.insert("InnerType".into(), Value::from("ByteProperty"));
                m.insert("Value".into(), Value::from(&*member.1));
                Value::Object(m)
            }
            _ if t.starts_with("Struct<") && !zero => {
                let st = inside(t, "Struct<", ">");
                wrapper(st, name, false, self.fields(st, d + 1)?)
            }
            "Array<Object>" if !zero => {
                let n = self.count()?;
                let v = (0..n).map(|i| self.room.take(OBJECT).map_err(String::from).and_then(|()| Ok(simple_named("ObjectPropertyData", &i.to_string(), self.object()?)))).collect::<Res<Vec<_>>>()?;
                array("ObjectProperty", name, v)
            }
            _ if t.starts_with("Array<Struct<") && !zero => {
                let st = inside(t, "Array<Struct<", ">>");
                ensure(!crate::xtra_native_route::CUSTOM.contains(&st), "an array of a struct the tool reads its own way")?;
                let n = self.count()?;
                let v = (0..n).map(|i| self.room.take(OBJECT).map_err(String::from).and_then(|()| Ok(wrapper(st, &i.to_string(), false, self.fields(st, d + 1)?)))).collect::<Res<Vec<_>>>()?;
                array("StructProperty", name, v)
            }
            _ => return Err(format!("{}{t} is not read here", if zero { "a zero " } else { "" })),
        })
    }

    fn count(&mut self) -> Res<usize> {
        let n = self.u32()? as usize;
        ensure(n <= self.b.len(), "count")?;
        Ok(n)
    }

    fn guid(&mut self, name: &str) -> Res<Value> {
        let (a, b, c, d) = (self.u32()?, self.u32()?, self.u32()?, self.u32()?);
        let mut m = base(&format!("{STRUCTS}GuidPropertyData"), name, false);
        m.insert("Value".into(), Value::from(format!("{{{a:08X}-{:04X}-{:04X}-{:04X}-{:04X}{d:08X}}}", b >> 16, b & 0xFFFF, c >> 16, c & 0xFFFF)));
        Ok(Value::Object(m))
    }

    fn color(&mut self, name: &str) -> Res<Value> {
        let mut m = base(&format!("{STRUCTS}LinearColorPropertyData"), name, false);
        let (r, g, b, a) = (self.f32()?, self.f32()?, self.f32()?, self.f32()?);
        m.insert("Value".into(), json!({ "$type": "UAssetAPI.UnrealTypes.FLinearColor, UAssetAPI", "R": part(r)?, "G": part(g)?, "B": part(b)?, "A": part(a)? }));
        Ok(Value::Object(m))
    }
}

fn simple(ty: &str, name: &str, zero: bool, v: Value) -> Value {
    let mut m = base(&format!("{OBJ}{ty}"), name, zero);
    m.insert("Value".into(), v);
    Value::Object(m)
}

fn simple_named(ty: &str, name: &str, v: i64) -> Value {
    simple(ty, name, false, Value::from(v))
}

fn array(kind: &str, name: &str, v: Vec<Value>) -> Value {
    let mut m = base(&format!("{OBJ}ArrayPropertyData"), name, false);
    m.insert("ArrayType".into(), Value::from(kind));
    m.insert("Value".into(), Value::Array(v));
    Value::Object(m)
}

/// FName.ToString: the base, then the number less one when it has one
fn fname(names: &[String], k: usize, num: u32) -> Res<String> {
    let n = names.get(k).ok_or("name index")?;
    ensure(i32::try_from(num).is_ok(), "name number")?;
    Ok(if num == 0 { n.clone() } else { format!("{n}_{}", num - 1) })
}

/// the header as the tool's JSON spells it, every bit of the zero mask's bytes included
fn header_json(frags: &[u16], mask: &[u8], any_value: bool) -> Value {
    let mut at = 0i64;
    let f: Vec<Value> = frags
        .iter()
        .map(|h| {
            let (skip, num) = (i64::from(h & 127), i64::from(h >> 9));
            let first = at + skip;
            at = first + num;
            json!({ "$type": "UAssetAPI.Unversioned.FFragment, UAssetAPI", "SkipNum": skip, "ValueNum": num, "bIsLast": h & 256 != 0, "FirstNum": first, "bHasAnyZeroes": h & 128 != 0, "LastNum": first + num - 1 })
        })
        .collect();
    let bits: Vec<bool> = (0..mask.len() * 8).map(|i| mask[i / 8] & (1 << (i % 8)) != 0).collect();
    json!({ "$type": "UAssetAPI.Unversioned.FUnversionedHeader, UAssetAPI", "Fragments": f, "ZeroMask": bits, "bHasNonZeroValues": any_value })
}

/// The package's names, import names, and exports as UAssetTool's JSON gives them, or why not.
#[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)] // counts and offsets are checked against the package's bytes as they are read
pub(crate) fn read(ua: &[u8], ue: &[u8], s: &Schema) -> Res<Value> {
    let h = summary(ua)?;
    let total = i32_at(ua, h.total)? as usize;
    ensure(total == ua.len(), "header size")?;
    let (nc, mut o) = (i32_at(ua, h.name_count)?, i32_at(ua, h.name_offset)? as usize);
    ensure((0..=65536).contains(&nc), "name count")?;
    let mut names = Vec::with_capacity(nc as usize);
    for _ in 0..nc {
        let (n, next) = fstring(ua, o)?;
        names.push(n);
        o = next + 4;
    }
    ensure(o <= total, "name map")?;
    let (ic, io, ec, eo) = (i32_at(ua, h.imports.0)?, i32_at(ua, h.imports.1)?, i32_at(ua, h.exports.0)?, i32_at(ua, h.exports.1)?);
    ensure(ic >= 0 && io >= 0 && ec > 0 && eo >= 0, "import and export maps")?;
    let fits = |n: i32, size: usize, from: i32| (n as usize).checked_mul(size).and_then(|s| s.checked_add(from as usize)).is_some_and(|e| e <= total);
    ensure(fits(ic, IMPORT, io), "import map")?;
    ensure(fits(ec, EXPORT, eo), "export map")?;
    let imports: Vec<String> = (0..ic as usize).map(|k| fname(&names, u32_at(ua, io as usize + IMPORT * k + 20)? as usize, u32_at(ua, io as usize + IMPORT * k + 24)?)).collect::<Res<_>>()?;
    let mut exports = Vec::with_capacity(ec as usize);
    let (mut room, mut held) = (Room::of_package(), 0);
    for k in 0..ec as usize {
        let entry = eo as usize + EXPORT * k;
        let ci = i32_at(ua, entry)?;
        let class = usize::try_from(-i64::from(ci) - 1).ok().and_then(|i| imports.get(i)).ok_or("a class the package defines")?;
        ensure(CLASSES.contains(&class.as_str()), "a class not read here")?;
        // the tool reads no object GUID flag after a class default object's values
        ensure(u32_at(ua, entry + 24)? & 0x10 == 0, "a class default object")?;
        let (size, off) = (i64_at(ua, entry + 28)?, i64_at(ua, entry + 36)?);
        let start = usize::try_from(off).ok().and_then(|o| o.checked_sub(total)).ok_or("export offset")?;
        let end = usize::try_from(size).ok().and_then(|n| start.checked_add(n)).ok_or("export size")?;
        let x = ue.get(start..end).ok_or("export data")?;
        held += x.len();
        ensure(held <= ue.len(), "exports that share their data")?;
        let mut c = Cursor { b: x, o: 0, s, names: &names, imports: i64::from(ic), exports: i64::from(ec), room: &mut room };
        let (frags, mask) = c.header()?;
        c.o = 0;
        let data = c.fields(class, 0)?;
        // NormalExport reads whether a GUID follows: none ever does in a cooked material
        ensure(c.u32()? == 0, "an object GUID")?;
        let any = data.iter().any(|p| p["IsZero"] == false);
        exports.push(json!({
            "$type": "UAssetAPI.ExportTypes.NormalExport, UAssetAPI",
            "ClassIndex": ci,
            "OriginalUnversionedHeader": header_json(&frags, &mask, any),
            "Data": data,
            "Extras": base64::engine::general_purpose::STANDARD.encode(&x[c.o..]),
        }));
    }
    Ok(json!({ "NameMap": names, "Imports": imports.iter().map(|n| json!({ "ObjectName": n })).collect::<Vec<_>>(), "Exports": exports }))
}

/// Reads `rels` from `from` into `out` as `<rel>.json`, several at a time: the ones read, and why each other one was not.
pub(crate) fn decode_all(usmap: &Mapping, from: &Path, rels: &[String], out: &Path) -> (HashSet<String>, Vec<(String, String)>) {
    use rayon::prelude::*;
    let s = match Schema::of(usmap) {
        Ok(s) => s,
        Err(e) => return (HashSet::new(), rels.iter().map(|r| (r.clone(), e.clone())).collect()),
    };
    let results: Vec<(String, Res<()>)> = rels
        .par_iter()
        .map(|r| {
            let go = || -> Res<()> {
                let file = |x: &str| std::fs::read(from.join(format!("{r}.{x}"))).map_err(|e| e.to_string());
                let j = read(&file("uasset")?, &file("uexp")?, &s)?;
                let to = out.join(format!("{r}.json"));
                std::fs::create_dir_all(to.parent().unwrap_or(out)).and_then(|_| std::fs::write(&to, serde_json::to_vec(&j).unwrap_or_default())).map_err(|e| e.to_string())
            };
            (r.clone(), go())
        })
        .collect();
    let mut done = HashSet::new();
    let mut declined = Vec::new();
    for (r, res) in results {
        match res {
            Ok(()) => {
                done.insert(r);
            }
            Err(e) => declined.push((r, e)),
        }
    }
    (done, declined)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// the parts of a tool decode the relayout reads, each nested header dropped as its compares drop them
    fn project(j: &Value) -> Value {
        fn bare(v: &mut Value) {
            match v {
                Value::Object(m) => {
                    m.remove("OriginalStructHeader");
                    m.values_mut().for_each(bare);
                }
                Value::Array(a) => a.iter_mut().for_each(bare),
                _ => {}
            }
        }
        let exports = j["Exports"].as_array().map(|a| a.iter().map(|e| {
            let mut d = e["Data"].clone();
            bare(&mut d);
            json!({ "$type": e["$type"], "ClassIndex": e["ClassIndex"], "OriginalUnversionedHeader": e["OriginalUnversionedHeader"], "Data": d, "Extras": e["Extras"] })
        }).collect::<Vec<_>>());
        let imports = j["Imports"].as_array().map(|a| a.iter().map(|i| json!({ "ObjectName": i["ObjectName"] })).collect::<Vec<_>>());
        json!({ "NameMap": j["NameMap"], "Imports": imports, "Exports": exports })
    }

    fn first_difference(a: &Value, b: &Value, at: &str) -> Option<String> {
        match (a, b) {
            (Value::Object(x), Value::Object(y)) => x.keys().chain(y.keys()).find_map(|k| first_difference(x.get(k).unwrap_or(&Value::Null), y.get(k).unwrap_or(&Value::Null), &format!("{at}.{k}"))),
            (Value::Array(x), Value::Array(y)) if x.len() == y.len() => x.iter().zip(y).enumerate().find_map(|(i, (p, q))| first_difference(p, q, &format!("{at}[{i}]"))),
            _ if a == b => None,
            _ => Some(format!("{at}: {} vs {}", a.to_string().chars().take(200).collect::<String>(), b.to_string().chars().take(200).collect::<String>())),
        }
    }


    // every type read here, in one export's values: (bytes, the schema they are read with)
    fn sample() -> (Vec<u8>, Schema) {
        let mut b = vec![0x00, 0x15];
        b.extend((-1i32).to_le_bytes());
        b.push(1);
        b.extend(7i32.to_le_bytes());
        b.extend(1.5f32.to_le_bytes());
        b.extend([0, 0, 0, 0, 2, 0, 0, 0]);
        b.push(2);
        [1u32, 0x0002_0003, 0x0004_0005, 6].iter().for_each(|v| b.extend(v.to_le_bytes()));
        [0.0f32, 1.0, 0.5, 2.0].iter().for_each(|v| b.extend(v.to_le_bytes()));
        b.extend(1u32.to_le_bytes());
        b.extend([0x80, 0x03, 0x01]);
        b.extend(1u32.to_le_bytes());
        b.extend(0u32.to_le_bytes());
        let props = ["Object", "Bool", "Int", "Float", "Name", "Enum<EB>", "Struct<Guid>", "Struct<LinearColor>", "Array<Struct<Inner>>", "Array<Object>"];
        let class: Fields = props.iter().enumerate().map(|(i, t)| (i as u32, (kept(&format!("P{i}")), kept(t)))).collect();
        let inner: Fields = [(0, ("V", "Int"))].into_iter().collect();
        let enums: Enums = [("EB".into(), vec![(0, "Z".into()), (2, "Two".into()), (2, "TwoAlias".into())])].into_iter().collect();
        (b, Schema { fields: [("C", class), ("Inner", inner)].into_iter().collect(), enums: std::sync::Arc::new(enums), nanite: false })
    }

    #[test]
    fn values_read_as_the_tool_spells_them() {
        let (b, s) = sample();
        let names = vec!["A".to_string()];
        let mut c = Cursor { b: &b, o: 0, s: &s, names: &names, imports: 1, exports: 1, room: &mut Room::of_package() };
        let v = c.fields("C", 0).unwrap();
        assert_eq!(c.o, b.len());
        let mut few = Cursor { b: &b, o: 0, s: &s, names: &names, imports: 1, exports: 1, room: &mut Room::new(5 * OBJECT) };
        assert!(few.fields("C", 0).unwrap_err().starts_with("too large"));
        let at = |i: usize| &v[i]["Value"];
        assert_eq!((at(0), at(1), at(2), at(3), at(4), at(5)), (&json!(-1), &json!(true), &json!(7), &json!(1.5), &json!("A_1"), &json!("TwoAlias")));
        assert_eq!(at(6)[0]["Value"], "{00000001-0002-0003-0004-000500000006}");
        assert_eq!(at(7)[0]["Value"]["R"], "+0");
        assert_eq!((&at(8)[0]["Name"], &at(8)[0]["Value"][0]["IsZero"], &at(8)[0]["Value"][0]["Value"]), (&json!("0"), &json!(true), &json!(0)));
        assert_eq!(at(9)[0]["Name"], "0");
        assert_eq!(float(-0.0).unwrap_err(), "negative zero");
        assert_eq!((part(-0.0).unwrap(), part(0.0).unwrap()), (json!("-0"), json!("+0")));
        assert!(float(f32::NAN).is_err() && part(f32::NAN).is_err());
    }

    fn props(v: &[Value]) -> Vec<(Value, Value)> {
        v.iter().map(|p| (p["Name"].clone(), p["$type"].clone())).collect()
    }

    /// a cut stream declines; a changed byte declines or reads the same properties and ends where the stream ends
    #[test]
    fn every_byte_change_or_cut_declines_or_reads_whole() {
        let (b, s) = sample();
        let names = vec!["A".to_string()];
        let mut c = Cursor { b: &b, o: 0, s: &s, names: &names, imports: 1, exports: 1, room: &mut Room::of_package() };
        let whole = props(&c.fields("C", 0).unwrap());
        assert_eq!(c.o, b.len(), "the sample is read to its end");
        for o in 0..b.len() {
            assert!(Cursor { b: &b[..o], o: 0, s: &s, names: &names, imports: 1, exports: 1, room: &mut Room::of_package() }.fields("C", 0).is_err(), "cut at {o}");
            for v in [0x00, 0x01, 0x7f, 0x80, 0xff] {
                let mut x = b.clone();
                x[o] = v;
                let mut c = Cursor { b: &x, o: 0, s: &s, names: &names, imports: 1, exports: 1, room: &mut Room::of_package() };
                // past the header the same properties are read, whatever their values, or it declines
                if let (Ok(got), true) = (c.fields("C", 0), o >= 2) {
                    assert_eq!(props(&got), whole, "byte {o} = {v:#x}");                }
            }
        }
    }

    fn one(t: &str, bytes: &[u8]) -> Res<Vec<Value>> {
        let class: Fields = [(0, ("P", kept(t)))].into_iter().collect();
        let fixed: Fields = [(0, ("F[0]", "Int"))].into_iter().collect();
        let enums: Enums = [("EB".into(), vec![(0, "Z".into())])].into_iter().collect();
        let s = Schema { fields: [("C", class), ("Fixed", fixed)].into_iter().collect(), enums: std::sync::Arc::new(enums), nanite: false };
        let names = vec!["A".to_string()];
        let mut b = vec![0x00, 0x03];
        b.extend_from_slice(bytes);
        Cursor { b: &b, o: 0, s: &s, names: &names, imports: 1, exports: 1, room: &mut Room::of_package() }.fields("C", 0)
    }

    #[test]
    fn each_decline_category_declines() {
        let custom = format!("Array<Struct<{}>>", crate::xtra_native_route::CUSTOM[0]);
        for (t, bytes, why) in [
            ("Enum<EB,Int8>", vec![0], "is not read here"),
            ("Enum<EB>", vec![5], "has no member 5"),
            ("Struct<Fixed>", vec![0x00, 0x03, 1, 0, 0, 0], "a fixed-size array"),
            ("Int", vec![], "export data ends early"),
            ("Double", vec![0; 8], "Double is not read here"),
            (custom.as_str(), vec![0; 4], "reads its own way"),
            ("Struct<Unknown>", vec![0x00, 0x03], "Unknown is not read here"),
            ("Object", 5i32.to_le_bytes().to_vec(), "object index"),
            ("Object", (-2i32).to_le_bytes().to_vec(), "object index"),
            ("Bool", vec![2], "bool"),
            ("Array<Object>", u32::MAX.to_le_bytes().to_vec(), "count"),
            ("Name", [vec![0; 4], 0x8000_0000u32.to_le_bytes().to_vec()].concat(), "name number"),
            ("Name", [vec![1, 0, 0, 0], vec![0; 4]].concat(), "name index"),
            ("Float", (-0.0f32).to_le_bytes().to_vec(), "negative zero"),
        ] {
            let e = one(t, &bytes).expect_err(t);
            assert!(e.contains(why), "{t}: {e}");
        }
        assert_eq!(one("UInt32", &7u32.to_le_bytes()).unwrap()[0]["Value"], 7);
        let skip_one = [0x01, 0x03, 1, 0, 0, 0];
        let empty = Schema { fields: [("C", Fields::new())].into_iter().collect(), enums: Default::default(), nanite: false };
        assert_eq!(Cursor { b: &skip_one, o: 0, s: &empty, names: &[], imports: 0, exports: 0, room: &mut Room::of_package() }.fields("C", 0).unwrap_err(), "C index 1");
        let deep = Schema { fields: [("C", [(0, ("P", "Struct<C>"))].into_iter().collect())].into_iter().collect(), enums: Default::default(), nanite: false };
        let nest = [0x00, 0x03].repeat(40);
        assert_eq!(Cursor { b: &nest, o: 0, s: &deep, names: &[], imports: 0, exports: 0, room: &mut Room::of_package() }.fields("C", 0).unwrap_err().split(" in ").next(), Some("nesting"));
    }

    const MIC: &str = "MaterialInstanceConstant";

    /// a minimal cooked package of one export of `MIC` holding one Int property, as `summary` lays a 5.3 legacy package out
    #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)] // a fixture of a few hundred bytes
    fn package(pkg_flags: u32, obj_flags: u32, export_count: i32, body: &[u8]) -> (Vec<u8>, Vec<u8>) {
        let i32s = |b: &mut Vec<u8>, v: &[i32]| v.iter().for_each(|x| b.extend(x.to_le_bytes()));
        let mut b = Vec::new();
        b.extend(0x9E2A_83C1u32.to_le_bytes());
        i32s(&mut b, &[-8, 0, 0, 0, 0, 0, 0]);
        i32s(&mut b, &[5]);
        b.extend(b"None\0");
        b.extend(pkg_flags.to_le_bytes());
        let fields = b.len();
        b.extend([0u8; 76]);
        i32s(&mut b, &[0]);
        for _ in 0..2 {
            b.extend([0u8; 10]);
            i32s(&mut b, &[0]);
        }
        b.extend([0u8; 4 + 8 + 4 + 20 + 24]);
        let name_offset = b.len();
        for n in [MIC, "A"] {
            i32s(&mut b, &[n.len() as i32 + 1]);
            b.extend(n.as_bytes());
            b.extend([0u8; 5]);
        }
        let io = b.len();
        b.extend([0u8; IMPORT]);
        let eo = b.len();
        let total = eo + EXPORT;
        let mut export = [0u8; EXPORT];
        export[0..4].copy_from_slice(&(-1i32).to_le_bytes());
        export[24..28].copy_from_slice(&obj_flags.to_le_bytes());
        export[28..36].copy_from_slice(&(body.len() as i64).to_le_bytes());
        export[36..44].copy_from_slice(&(total as i64).to_le_bytes());
        b.extend(export);
        let set = |b: &mut Vec<u8>, at: usize, v: usize| b[at..at + 4].copy_from_slice(&(v as i32).to_le_bytes());
        set(&mut b, 28, total);
        set(&mut b, fields, 2);
        set(&mut b, fields + 4, name_offset);
        b[fields + 24..fields + 28].copy_from_slice(&export_count.to_le_bytes());
        set(&mut b, fields + 28, eo);
        set(&mut b, fields + 32, 1);
        set(&mut b, fields + 36, io);
        (b, body.to_vec())
    }

    fn mic() -> Schema {
        Schema { fields: [(MIC, [(0, ("P", "Int"))].into_iter().collect())].into_iter().collect(), enums: Default::default(), nanite: false }
    }

    const BODY: [u8; 14] = [0x00, 0x03, 7, 0, 0, 0, 0, 0, 0, 0, 0xAB, 0xCD, 0xEF, 0x01];
    const COOKED: u32 = 0x8000_2000;

    #[test]
    fn a_package_reads_with_its_trailing_bytes() {
        let (ua, ue) = package(COOKED, 0, 1, &BODY);
        let j = read(&ua, &ue, &mic()).unwrap();
        assert_eq!((&j["NameMap"], &j["Imports"][0]["ObjectName"]), (&json!([MIC, "A"]), &json!(MIC)));
        let e = &j["Exports"][0];
        assert_eq!((&e["ClassIndex"], &e["Data"][0]["Value"], &e["Extras"]), (&json!(-1), &json!(7), &json!("q83vAQ==")));
    }

    #[test]
    fn a_package_declines_what_it_cannot_prove() {
        let s = mic();
        let why = |ua: Vec<u8>, ue: Vec<u8>| read(&ua, &ue, &s).unwrap_err();
        let (ua, ue) = package(COOKED, 0, i32::MAX, &BODY);
        assert_eq!(why(ua, ue), "export map");
        for flags in [0x2000, 0x8000_0000, 0] {
            let (ua, ue) = package(flags, 0, 1, &BODY);
            assert_eq!(why(ua, ue), "package flags", "{flags:#x}");
        }
        let (ua, ue) = package(COOKED, 0x10, 1, &BODY);
        assert_eq!(why(ua, ue), "a class default object");
        let (ua, ue) = package(COOKED, 0, 1, &BODY[..9]);
        assert_eq!(why(ua, ue), "export data ends early");
        let (ua, ue) = package(COOKED, 0, 1, &BODY);
        assert_eq!(why(ua, ue[..9].to_vec()), "export data");
        let (mut ua, ue) = package(COOKED, 0, 1, &BODY);
        let at = ua.len() - EXPORT - IMPORT + 20;
        ua[at] = 1;
        assert_eq!(why(ua, ue), "a class not read here");
        let (mut ua, ue) = package(COOKED, 0, 1, &BODY);
        let at = ua.len() - EXPORT;
        ua[at..at + 4].copy_from_slice(&1i32.to_le_bytes());
        assert_eq!(why(ua, ue), "a class the package defines");
        let (ua, mut ue) = package(COOKED, 0, 1, &BODY);
        ue[6] = 1;
        assert_eq!(why(ua, ue), "an object GUID");
        let (mut ua, ue) = package(COOKED, 0, 1, &BODY);
        ua[12] = 1;
        assert_eq!(why(ua, ue), "versioned");
    }

    #[test]
    fn no_byte_change_or_cut_of_a_package_panics() {
        let s = mic();
        let (ua, ue) = package(COOKED, 0, 1, &BODY);
        let whole = read(&ua, &ue, &s).unwrap();
        for o in 0..ua.len() {
            for v in [0x00, 0x01, 0x7f, 0x80, 0xff] {
                let mut x = ua.clone();
                x[o] = v;
                let _ = read(&x, &ue, &s);
            }
            assert!(read(&ua[..o], &ue, &s).is_err());
        }
        for o in 0..ue.len() {
            assert!(read(&ua, &ue[..o], &s).is_err());
        }
        assert_eq!(read(&ua, &ue, &s).unwrap(), whole);
    }

    /// RX_MI_USMAP, RX_MI_IN (packages), RX_MI_TOOL (the tool's JSON of them with that USMAP): every package read here must equal the tool's
    #[test]
    #[ignore = "reads a folder of real packages"]
    fn reads_as_the_tool_does() {
        let var = |k: &str| std::path::PathBuf::from(std::env::var(k).expect(k));
        let (usmap, input, tool) = (var("RX_MI_USMAP"), var("RX_MI_IN"), var("RX_MI_TOOL"));
        let s = Schema::of(&Mapping::load(&usmap).unwrap()).unwrap();
        let mut rels = Vec::new();
        let mut todo = vec![input.clone()];
        while let Some(d) = todo.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    todo.push(p);
                } else if p.extension().is_some_and(|x| x == "uasset") {
                    rels.push(p.strip_prefix(&input).unwrap().with_extension("").to_string_lossy().replace('\\', "/"));
                }
            }
        }
        rels.sort();
        let (mut same, mut differ, mut declined, mut why) = (0, 0, 0, std::collections::BTreeMap::<String, usize>::new());
        let t = std::time::Instant::now();
        for r in &rels {
            let file = |x: &str| std::fs::read(input.join(format!("{r}.{x}"))).unwrap();
            let Ok(want) = crate::xtra_niagara::read_json(&tool.join(format!("{r}.json"))) else { continue };
            match read(&file("uasset"), &file("uexp"), &s).map(|j| serde_json::from_slice::<Value>(&serde_json::to_vec(&j).unwrap()).unwrap()) {
                Ok(got) => match first_difference(&got, &project(&want), "") {
                    None => same += 1,
                    Some(d) => {
                        differ += 1;
                        if differ <= 5 {
                            eprintln!("DIFFER {r}: {d}");
                        }
                    }
                },
                Err(e) => {
                    declined += 1;
                    *why.entry(e.split(" in ").next().unwrap_or_default().to_string()).or_default() += 1;
                }
            }
        }
        eprintln!("{} packages: {same} same, {differ} differ, {declined} declined {why:?} in {:.2} s", rels.len(), t.elapsed().as_secs_f32());
        assert!(differ == 0 && same > 0, "{same} same, {differ} differ: an empty oracle proves nothing");
    }

    fn files(root: &std::path::Path, ext: &str) -> Vec<String> {
        let (mut rels, mut todo) = (Vec::new(), vec![root.to_path_buf()]);
        while let Some(d) = todo.pop() {
            for p in std::fs::read_dir(&d).into_iter().flatten().flatten().map(|e| e.path()) {
                if p.is_dir() {
                    todo.push(p);
                } else if p.extension().is_some_and(|x| x == ext) {
                    rels.push(p.strip_prefix(root).unwrap().with_extension("").to_string_lossy().replace('\\', "/"));
                }
            }
        }
        rels.sort();
        rels
    }

    #[test]
    #[ignore = "reads the kept tool outputs of the gate corpus"]
    fn reads_the_gate_corpus_as_the_tool_did() {
        use rayon::prelude::*;
        use std::collections::BTreeMap;
        let var = |k: &str| std::path::PathBuf::from(std::env::var(k).expect(k));
        let (usmap, gate) = (var("RX_MI_USMAP"), var("RX_GATE"));
        let s = Schema::of(&Mapping::load(&usmap).unwrap()).unwrap();
        let t = std::time::Instant::now();
        let mut dirs = vec![(gate.join("game").join("extract"), gate.join("game").join("json"))];
        let mut mods: Vec<_> = std::fs::read_dir(gate.join("runs")).unwrap().flatten().map(|e| e.path()).collect();
        mods.sort();
        dirs.extend(mods.into_iter().map(|m| (m.join("mod_extract"), m.join("mod_json"))));
        let jobs: Vec<_> = dirs.iter().flat_map(|(i, j)| files(i, "uasset").into_iter().map(move |r| (i, j, r))).collect();
        let outcomes: Vec<(String, String, Option<String>)> = jobs
            .par_iter()
            .filter_map(|(input, json, r)| {
                let Ok(want) = crate::xtra_niagara::read_json(&json.join(format!("{r}.json"))) else { return Some(("no oracle".into(), r.clone(), None)) };
                let file = |x: &str| std::fs::read(input.join(format!("{r}.{x}"))).ok();
                Some(match read(&file("uasset")?, &file("uexp")?, &s).map(|j| serde_json::from_slice::<Value>(&serde_json::to_vec(&j).unwrap()).unwrap()) {
                    Ok(got) => match first_difference(&got, &project(&want), "") {
                        None => ("same".into(), r.clone(), None),
                        Some(d) => ("differ".into(), r.clone(), Some(format!("{r}: {d}"))),
                    },
                    Err(e) => (format!("declined: {}", e.split(" in ").next().unwrap_or_default()), r.clone(), None),
                })
            })
            .collect();
        let mut tally = BTreeMap::<&str, (usize, &str)>::new();
        outcomes.iter().for_each(|(k, r, _)| tally.entry(k).or_insert((0, r)).0 += 1);
        let bad: Vec<_> = outcomes.iter().filter_map(|o| o.2.as_ref()).collect();
        eprintln!("{} packages in {:.2} s\n{tally:#?}", outcomes.len(), t.elapsed().as_secs_f32());
        assert!(bad.is_empty(), "{} differ: {:#?}", bad.len(), &bad[..bad.len().min(12)]);
        let count = |k: &str| tally.get(k).map_or(0, |t| t.0);
        let (same, read) = (count("same"), outcomes.len() - count("no oracle"));
        let kept: usize = dirs.iter().map(|(_, j)| files(j, "json").len()).sum();
        assert_eq!(read, kept, "kept readings without their package: the oracle folder does not match the corpus");
        assert!(read >= 2000 && same * 10 >= read * 9, "{same} of {read} read the same: the corpus or the reader shrank");
    }
}
