//! The Mod Updater's carry (steps 3 and 6) on the JSON files where they lie, by custom/vfx/assets.ts's rules, behind REPAKXTRA_NATIVE_FIRST (xtra_switches.rs).

use std::collections::HashSet;
use std::path::Path;

use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub(crate) const PARAM_LISTS: [&str; 3] = ["ScalarParameterValues", "VectorParameterValues", "TextureParameterValues"];
const DEP_LISTS: [&str; 4] = ["SerializationBeforeSerializationDependencies", "CreateBeforeSerializationDependencies", "SerializationBeforeCreateDependencies", "CreateBeforeCreateDependencies"];
pub(crate) const COLOR_NAMES: [&str; 19] = ["ColorAndOpacity", "SpecifiedColor", "BaseColor", "HighlightColor", "FontTopColor", "FontButtomColor", "VectorParameter",
    "ShadowColor", "ContentColor", "OutlineColor", "Color", "TextColor", "BackgroundColor", "Emissive", "ParameterValue",
    "TintColor", "SelectedBackgroundColor", "BrushColor", "FillColorAndOpacity"];

#[derive(Deserialize, Clone, PartialEq)]
pub struct Filter {
    includes: Vec<String>,
    excludes: Vec<String>,
}

fn hits(name: &str, list: &[String]) -> bool {
    let n = name.to_lowercase();
    list.iter().any(|w| n.contains(&w.to_lowercase()))
}

impl Filter {
    pub(crate) fn excluded(&self, name: &str) -> bool { hits(name, &self.excludes) }
    pub(crate) fn matches(&self, name: &str) -> bool { !hits(name, &self.excludes) && hits(name, &self.includes) }
}

#[derive(Clone, Debug, PartialEq)]
struct ObjectRef { package: String, object: String, class_name: String, class_package: String }

#[derive(Clone, Debug)]
enum Texture { Plain, Empty, Unportable, Ref(ObjectRef) }

struct ParamId { name: String, association: Option<String>, index: Option<f64> }

struct ModParam { list: &'static str, id: ParamId, entry: Value, texture: Texture, deps: Vec<&'static str> }

#[derive(Clone, Debug, PartialEq)]
enum Step { Key(String), Index(usize), Nth(String, usize) }

struct ColorProp { label: String, path: Vec<Step>, rgba: [f64; 4], name: String, struct_type: String }

#[derive(Debug, PartialEq)]
enum Port { Changed, Unchanged, Missing, Unportable }

fn named<'a>(arr: &'a [Value], name: &str) -> Option<&'a Value> { arr.iter().find(|p| p.get("Name").and_then(Value::as_str) == Some(name)) }
fn arr(v: Option<&Value>) -> Option<&Vec<Value>> { v.and_then(Value::as_array) }

fn read_param_id(info: Option<&Value>) -> Option<ParamId> {
    let empty = vec![];
    let fields = arr(info.and_then(|i| i.get("Value"))).unwrap_or(&empty);
    let name = named(fields, "Name")?.get("Value")?.as_str()?.to_string();
    let association = named(fields, "Association").and_then(|f| f.get("Value")).and_then(Value::as_str).map(String::from);
    let index = named(fields, "Index").and_then(|f| f.get("Value")).and_then(Value::as_f64);
    Some(ParamId { name, association, index })
}

fn entry_param_id(entry: &Value) -> Option<ParamId> { read_param_id(named(arr(entry.get("Value"))?, "ParameterInfo")) }

fn same_param_id(a: &ParamId, b: &ParamId) -> bool {
    a.name == b.name && a.association.as_deref().unwrap_or("GlobalParameter") == b.association.as_deref().unwrap_or("GlobalParameter") && a.index.unwrap_or(-1.0) == b.index.unwrap_or(-1.0)
}

fn import_at<'a>(json: &'a Value, index: Option<&Value>) -> Option<&'a Value> {
    let i = index?.as_f64()?;
    if i >= 0.0 || i.fract() != 0.0 { return None }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // a negative whole number, so its slot is positive
    let slot = (-i - 1.0) as usize;
    json.get("Imports")?.as_array()?.get(slot)
}

fn main_export_index(json: &Value) -> Option<usize> {
    let exps = json.get("Exports")?.as_array()?;
    let mi = |e: &Value| import_at(json, e.get("ClassIndex")).and_then(|i| i.get("ObjectName")).and_then(Value::as_str).is_some_and(|n| n.starts_with("MaterialInstance"));
    exps.iter().position(mi).or(if exps.is_empty() { None } else { Some(0) })
}

fn param_list<'a>(json: &'a Value, list: &str) -> Option<&'a Vec<Value>> {
    let data = arr(json.get("Exports")?.get(main_export_index(json)?)?.get("Data"))?;
    arr(named(data, list)?.get("Value"))
}

fn param_list_mut<'a>(json: &'a mut Value, list: &str) -> Option<&'a mut Vec<Value>> {
    let i = main_export_index(json)?;
    let data = json.get_mut("Exports")?.get_mut(i)?.get_mut("Data")?.as_array_mut()?;
    data.iter_mut().find(|p| p.get("Name").and_then(Value::as_str) == Some(list))?.get_mut("Value")?.as_array_mut()
}

fn is_material_instance(json: &Value) -> bool { PARAM_LISTS.iter().any(|l| param_list(json, l).is_some()) }

fn is_package(i: &Value) -> bool { i.get("ClassName").and_then(Value::as_str) == Some("Package") && i.get("OuterIndex").and_then(Value::as_f64) == Some(0.0) }

fn resolve_import(json: &Value, index: &Value) -> Option<ObjectRef> {
    let obj = import_at(json, Some(index))?;
    let pkg = import_at(json, obj.get("OuterIndex"))?;
    if !is_package(pkg) { return None }
    let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(String::from);
    Some(ObjectRef { package: s(pkg, "ObjectName")?, object: s(obj, "ObjectName")?, class_name: s(obj, "ClassName")?, class_package: s(obj, "ClassPackage")? })
}

/// a JSON value as JS's String() spells it, for the few names the frontend formats
fn js_string(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => js_number_text(n.as_f64().unwrap_or(0.0)),
        Some(Value::Object(_)) => "[object Object]".into(),
        Some(Value::Array(a)) => a.iter().map(|x| if x.is_null() { String::new() } else { js_string(Some(x)) }).collect::<Vec<_>>().join(","),
        Some(other) => other.to_string(),
    }
}

fn js_number_text(x: f64) -> String {
    if x.fract() == 0.0 && x.abs() < 1e21 { format!("{x:.0}") } else { x.to_string() }
}

/// a number as JS writes it: an integral value without a fraction
fn js_number(x: f64) -> Value {
    #[allow(clippy::cast_possible_truncation)] // only integral values below 2^53 take this path
    if x.fract() == 0.0 && x.abs() < 9_007_199_254_740_992.0 { Value::from(x as i64) } else { json!(x) }
}

fn package_imports(json: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for i in arr(json.get("Imports")).into_iter().flatten().filter(|i| is_package(i)) {
        let n = js_string(i.get("ObjectName"));
        if !out.contains(&n) { out.push(n) }
    }
    out
}

#[allow(clippy::string_slice)] // split at an underscore rfind found in the same string
fn name_base(value: &str) -> &str {
    let Some(at) = value.rfind('_') else { return value };
    let (base, digits) = (&value[..at], &value[at + 1..]);
    if base.is_empty() || digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) { return value }
    if digits.len() == 1 || !digits.starts_with('0') { base } else { value }
}

fn add_names(json: &mut Value, names: &[&str]) {
    if !json.get("NameMap").is_some_and(Value::is_array) { json["NameMap"] = json!([]) }
    let map = json["NameMap"].as_array_mut().unwrap();
    let mut have: HashSet<String> = map.iter().filter_map(Value::as_str).map(String::from).collect();
    for n in names.iter().map(|n| name_base(n)) {
        if have.insert(n.to_string()) { map.push(json!(n)) }
    }
}

fn new_import(object: &str, outer: i64, class_package: &str, class_name: &str) -> Value {
    json!({ "$type": "UAssetAPI.Import, UAssetAPI", "ObjectName": object, "OuterIndex": outer, "ClassPackage": class_package, "ClassName": class_name, "PackageName": null, "bImportOptional": false })
}

/// the import index of `r`, adding its package and object imports (and their names) when missing
#[allow(clippy::cast_possible_wrap, clippy::cast_precision_loss)] // import counts stay far below 2^53
fn ensure_import(json: &mut Value, r: &ObjectRef) -> i64 {
    if !json.get("Imports").is_some_and(Value::is_array) { json["Imports"] = json!([]) }
    let index = |i: usize| -(i as i64) - 1;
    let imports = json["Imports"].as_array().unwrap();
    let pkg = imports.iter().position(|im| is_package(im) && im.get("ObjectName").and_then(Value::as_str) == Some(&r.package));
    let found = pkg.and_then(|p| imports.iter().position(|im| im.get("OuterIndex").and_then(Value::as_f64) == Some(index(p) as f64)
        && im.get("ObjectName").and_then(Value::as_str) == Some(&r.object) && im.get("ClassName").and_then(Value::as_str) == Some(&r.class_name)));
    if let Some(f) = found { return index(f) }
    add_names(json, &[&r.package, &r.object, &r.class_name, &r.class_package, "Package", "/Script/CoreUObject"]);
    let imports = json["Imports"].as_array_mut().unwrap();
    let pkg = pkg.unwrap_or_else(|| { imports.push(new_import(&r.package, 0, "/Script/CoreUObject", "Package")); imports.len() - 1 });
    imports.push(new_import(&r.object, index(pkg), &r.class_package, &r.class_name));
    index(imports.len() - 1)
}

fn value_field_mut(entry: &mut Value) -> Option<&mut Value> {
    entry.get_mut("Value")?.as_array_mut()?.iter_mut().find(|p| p.get("Name").and_then(Value::as_str) == Some("ParameterValue"))
}

fn value_field(entry: &Value) -> Option<&Value> { named(arr(entry.get("Value"))?, "ParameterValue") }

fn versioned(entry: &Value) -> bool {
    entry.get("OriginalStructHeader").is_some_and(|h| !h.is_null() && h.get("Fragments").is_none_or(Value::is_null))
}

fn zero_value(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Number(n)) => n.as_f64() == Some(0.0),
        Some(Value::Bool(false)) | Some(Value::Null) => true,
        Some(Value::String(s)) => {
            let s = s.strip_prefix(['+', '-']).unwrap_or(s);
            let (int, frac) = s.split_once('.').map_or((s, None), |(a, b)| (a, Some(b)));
            !int.is_empty() && int.bytes().all(|b| b == b'0') && frac.is_none_or(|f| !f.is_empty() && f.bytes().all(|b| b == b'0'))
        }
        _ => false,
    }
}

fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|x| x != 0.0 && !x.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        _ => true,
    }
}

/// IsZero follows the carried value, since a kept zero flag on a nonzero value makes UAssetAPI skip writing it; objects keep theirs
fn rezero(p: &mut Value) -> bool {
    let Some(obj) = p.as_object_mut() else { return false };
    if let Some(Value::Array(items)) = obj.get_mut("Value") {
        #[allow(clippy::unnecessary_fold)] // every child is rezeroed, so no short circuit
        let zero = items.iter_mut().map(|c| if c.is_object() || c.is_array() { rezero(c) } else { zero_value(Some(c)) }).fold(true, |a, b| a && b);
        if obj.contains_key("OriginalStructHeader") { obj.insert("OriginalStructHeader".into(), Value::Null); }
        obj.insert("IsZero".into(), Value::Bool(zero));
        return zero;
    }
    if obj.get("Value").is_some_and(Value::is_object) { return truthy(obj.get("IsZero")) }
    let z = zero_value(obj.get("Value"));
    obj.insert("IsZero".into(), Value::Bool(z));
    z
}

/// copying a versioned entry whole breaks UAssetTool's write; the header is dropped so UAssetAPI rebuilds it from the value
fn carry_value(game: &Value, m: &Value) -> Value {
    let mut out = game.clone();
    if let (Some(to), Some(from)) = (value_field_mut(&mut out), value_field(m)) {
        if let Some(o) = to.as_object_mut() { o.insert("Value".into(), from.get("Value").cloned().unwrap_or(Value::Null)); }
        if from.get("Value").is_none() { to.as_object_mut().map(|o| o.remove("Value")); }
        rezero(to);
    }
    if let Some(o) = out.as_object_mut() { o.insert("OriginalStructHeader".into(), Value::Null); }
    out
}

fn read_mod_params(json: &Value, filter: &Filter) -> Vec<ModParam> {
    let mut out = Vec::new();
    let exp = main_export_index(json).and_then(|i| json["Exports"].get(i));
    for list in PARAM_LISTS {
        for entry in param_list(json, list).into_iter().flatten() {
            let Some(id) = entry_param_id(entry) else { continue };
            if filter.excluded(&id.name) { continue }
            let (mut texture, mut deps) = (Texture::Plain, vec![]);
            if list == "TextureParameterValues" {
                let v = value_field(entry).and_then(|f| f.get("Value"));
                texture = match v {
                    None | Some(Value::Null) => Texture::Empty,
                    Some(Value::Number(n)) if n.as_f64() == Some(0.0) => Texture::Empty,
                    Some(v @ Value::Number(_)) => match resolve_import(json, v) {
                        Some(r) => {
                            deps = DEP_LISTS.into_iter().filter(|d| exp.and_then(|e| arr(e.get(*d))).is_some_and(|a| a.iter().any(|x| x.as_f64() == v.as_f64()))).collect();
                            Texture::Ref(r)
                        }
                        None => Texture::Unportable,
                    },
                    Some(_) => Texture::Unportable,
                };
            }
            out.push(ModParam { list, id, entry: entry.clone(), texture, deps });
        }
    }
    out
}

/// numbers as JS holds them, so values compare as the frontend's JSON.stringify did (1 and 1.0 alike)
fn as_js(v: &Value) -> Value {
    match v {
        Value::Number(n) => n.as_f64().map_or_else(|| v.clone(), js_number),
        Value::Array(a) => Value::Array(a.iter().map(as_js).collect()),
        Value::Object(o) => Value::Object(o.iter().map(|(k, v)| (k.clone(), as_js(v))).collect()),
        v => v.clone(),
    }
}

/// copies the mod's whole entry, since UAssetAPI writes the struct header verbatim and a flipped zero flag would desync it
#[allow(clippy::cast_precision_loss)] // an import index, far below 2^53
fn port_param(json: &mut Value, p: &ModParam) -> Result<Port, String> {
    let Some(values) = param_list(json, p.list) else { return Ok(Port::Missing) };
    let Some(i) = values.iter().position(|e| entry_param_id(e).is_some_and(|id| same_param_id(&id, &p.id))) else { return Ok(Port::Missing) };
    if matches!(p.texture, Texture::Unportable) { return Ok(Port::Unportable) }
    let slot = values[i].clone();
    let mut next = if versioned(&p.entry) { carry_value(&slot, &p.entry) } else { p.entry.clone() };
    if let Some(o) = next.as_object_mut() {
        match slot.get("Name") { Some(n) => { o.insert("Name".into(), n.clone()); } None => { o.remove("Name"); } }
    }
    if let Texture::Ref(r) = &p.texture {
        let (was, names) = (json.get("Imports").cloned().unwrap_or(json!([])), arr(json.get("NameMap")).map_or(0, Vec::len));
        let index = ensure_import(json, r);
        value_field_mut(&mut next).and_then(Value::as_object_mut).ok_or("a texture parameter without its value")?.insert("Value".into(), Value::from(index));
        if as_js(&slot) == as_js(&next) {
            if json["Imports"] != was { json["Imports"] = was; json["NameMap"].as_array_mut().unwrap().truncate(names); }
            return Ok(Port::Unchanged);
        }
        let e = main_export_index(json).ok_or("no export")?;
        for d in &p.deps {
            if let Some(a) = json["Exports"][e].get_mut(*d).and_then(Value::as_array_mut) {
                if !a.iter().any(|x| x.as_f64() == Some(index as f64)) { a.push(Value::from(index)) }
            }
        }
    } else if as_js(&slot) == as_js(&next) {
        return Ok(Port::Unchanged);
    }
    param_list_mut(json, p.list).unwrap()[i] = next;
    Ok(Port::Changed)
}

fn name_of(el: &Value) -> Option<&str> { el.get("Name").and_then(Value::as_str).or_else(|| el.get("ObjectName").and_then(Value::as_str)) }

fn step_for(a: &[Value], i: usize) -> Step {
    match name_of(&a[i]) {
        None => Step::Index(i),
        Some(name) => Step::Nth(name.to_string(), a[..i].iter().filter(|e| name_of(e) == Some(name)).count()),
    }
}

fn walk<'a>(mut cur: &'a Value, path: &[Step]) -> Option<&'a Value> {
    for s in path {
        if !cur.is_object() && !cur.is_array() { return None }
        cur = match s {
            Step::Nth(name, nth) => cur.as_array()?.iter().filter(|e| name_of(e) == Some(name)).nth(*nth)?,
            Step::Key(k) => if cur.is_array() { cur.get(k.parse::<usize>().ok().filter(|i| i.to_string() == *k)?)? } else { cur.get(k)? },
            Step::Index(i) => if cur.is_array() { cur.get(i)? } else { cur.get(i.to_string())? },
        };
    }
    Some(cur)
}

fn walk_mut<'a>(mut cur: &'a mut Value, path: &[Step]) -> Option<&'a mut Value> {
    for s in path {
        cur = match s {
            Step::Nth(name, nth) => cur.as_array_mut()?.iter_mut().filter(|e| name_of(e) == Some(name)).nth(*nth)?,
            Step::Key(k) => if cur.is_array() { cur.get_mut(k.parse::<usize>().ok().filter(|i| i.to_string() == *k)?)? } else { cur.get_mut(k)? },
            Step::Index(i) => if cur.is_array() { cur.get_mut(i)? } else { cur.get_mut(i.to_string())? },
        };
    }
    Some(cur)
}

/// parseFloat(v) || 0
fn num(v: Option<&Value>) -> f64 {
    let x = match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) => js_parse_float(s),
        Some(Value::Array(_)) => js_parse_float(&js_string(v)),
        _ => f64::NAN,
    };
    if x.is_nan() || x == 0.0 { 0.0 } else { x }
}

#[allow(clippy::string_slice)] // cut after an ASCII sign and at ASCII digits counted in the same string
fn js_parse_float(s: &str) -> f64 {
    let t = s.trim_start();
    let (sign, body) = match t.as_bytes().first() { Some(b'-') => (-1.0, &t[1..]), Some(b'+') => (1.0, &t[1..]), _ => (1.0, t) };
    if body.starts_with("Infinity") { return sign * f64::INFINITY }
    let b = body.as_bytes();
    let mut end = 0;
    while end < b.len() && b[end].is_ascii_digit() { end += 1 }
    let int_end = end;
    if end < b.len() && b[end] == b'.' {
        let mut f = end + 1;
        while f < b.len() && b[f].is_ascii_digit() { f += 1 }
        if f > end + 1 || int_end > 0 { end = f }
    }
    if end == 0 || (end == 1 && b[0] == b'.') { return f64::NAN }
    if end < b.len() && (b[end] == b'e' || b[end] == b'E') {
        let mut e = end + 1;
        if e < b.len() && (b[e] == b'+' || b[e] == b'-') { e += 1 }
        let start = e;
        while e < b.len() && b[e].is_ascii_digit() { e += 1 }
        if e > start { end = e }
    }
    body[..end].parse::<f64>().map_or(f64::NAN, |x| sign * x)
}

fn rgba_of(c: &Value) -> [f64; 4] { ["R", "G", "B", "A"].map(|k| num(c.get(k))) }

fn has_r(v: Option<&Value>) -> bool { v.and_then(Value::as_object).is_some_and(|o| o.contains_key("R")) }

fn index_of(v: &Value, i: usize) -> Option<&Value> { if v.is_array() { v.get(i) } else { v.get(i.to_string()) } }

/// The LinearColor value inside a color property: LinearColor holds it at Value[0].Value, SlateColor in SpecifiedColor.
fn color_value_path(node: &Value) -> Option<Vec<Step>> {
    let value = node.get("Value");
    match node.get("StructType").and_then(Value::as_str) {
        Some("LinearColor") => has_r(value.and_then(|v| index_of(v, 0)).and_then(|f| f.get("Value")))
            .then(|| vec![Step::Key("Value".into()), Step::Index(0), Step::Key("Value".into())]),
        Some("SlateColor") => {
            let a = value?.as_array()?;
            let i = a.iter().position(|e| e.get("Name").and_then(Value::as_str) == Some("SpecifiedColor") && e.get("StructType").and_then(Value::as_str) == Some("LinearColor"))?;
            has_r(a[i].get("Value").and_then(|v| index_of(v, 0)).and_then(|f| f.get("Value")))
                .then(|| vec![Step::Key("Value".into()), step_for(a, i), Step::Key("Value".into()), Step::Index(0), Step::Key("Value".into())])
        }
        _ => None,
    }
}

fn find_colors(node: &Value, path: &mut Vec<Step>, owner: &str, filter: &Filter, out: &mut Vec<ColorProp>) {
    match node {
        Value::Object(o) => {
            let name = o.get("Name").and_then(Value::as_str);
            let st = o.get("StructType").and_then(Value::as_str);
            if let (Some(name), Some(st @ ("LinearColor" | "SlateColor"))) = (name, st) {
                if COLOR_NAMES.contains(&name) {
                    if let Some(inner) = color_value_path(node) {
                        let label = format!("{owner} - {name}");
                        if filter.matches(&label) {
                            let rgba = walk(node, &inner).map_or([0.0; 4], rgba_of);
                            out.push(ColorProp { label, path: path.iter().cloned().chain(inner).collect(), rgba, name: name.into(), struct_type: st.into() });
                        }
                        return;
                    }
                }
            }
            // shortcut: keys in sorted order, where JS takes them as written: only the order of the reported edits can differ
            for (k, v) in o {
                path.push(Step::Key(k.clone()));
                find_colors(v, path, owner, filter, out);
                path.pop();
            }
        }
        Value::Array(a) => for (i, el) in a.iter().enumerate() {
            path.push(step_for(a, i));
            find_colors(el, path, owner, filter, out);
            path.pop();
        },
        _ => {}
    }
}

/// a blueprint's or data table's color properties that the filter picks; material vectors travel as parameters instead
#[cfg(test)]
pub(crate) fn param_count(json: &Value, filter: &Filter) -> usize { read_mod_params(json, filter).len() }

#[cfg(test)]
pub(crate) fn color_count(json: &Value, filter: &Filter) -> usize { read_colors(json, filter).len() }

fn read_colors(json: &Value, filter: &Filter) -> Vec<ColorProp> {
    let mut out = Vec::new();
    let Some(exps) = arr(json.get("Exports")) else { return out };
    if is_material_instance(json) { return out }
    let first = exps.first();
    let data = first.and_then(|f| f.get("Table")).and_then(|t| arr(t.get("Data")));
    if let (Some(first), Some(data)) = (first, data) {
        if first.get("$type").and_then(Value::as_str) == Some("UAssetAPI.ExportTypes.DataTableExport, UAssetAPI") {
            for (i, row) in data.iter().enumerate() {
                if row.get("StructType").and_then(Value::as_str) == Some("RichTextStyleRow") {
                    let mut path = vec![Step::Key("Exports".into()), step_for(exps, 0), Step::Key("Table".into()), Step::Key("Data".into()), step_for(data, i), Step::Key("Value".into())];
                    if let Some(v) = row.get("Value") { find_colors(v, &mut path, &js_string(row.get("Name")), filter, &mut out) }
                }
            }
            return out;
        }
    }
    for (i, exp) in exps.iter().enumerate() {
        if let Some(d) = exp.get("Data").filter(|d| d.is_array()) {
            let owner = if truthy(exp.get("ObjectName")) { js_string(exp.get("ObjectName")) } else { format!("Export_{i}") };
            find_colors(d, &mut vec![Step::Key("Exports".into()), step_for(exps, i), Step::Key("Data".into())], &owner, filter, &mut out);
        }
    }
    out
}

/// Writes the mod's color into the game's JSON at the same property, when that property is there and differs.
fn apply_color(json: &mut Value, c: &ColorProp) -> Port {
    let up = if c.struct_type == "SlateColor" { 5 } else { 3 };
    let owner = c.path.len().checked_sub(up).and_then(|n| walk(json, &c.path[..n]));
    let owner_ok = owner.is_some_and(|o| o.get("Name").and_then(Value::as_str) == Some(&c.name) && o.get("StructType").and_then(Value::as_str) == Some(&c.struct_type));
    let Some(target) = walk(json, &c.path).filter(|t| has_r(Some(t))) else { return Port::Missing };
    if !owner_ok { return Port::Missing }
    if rgba_of(target) == c.rgba { return Port::Unchanged }
    let t = walk_mut(json, &c.path).and_then(Value::as_object_mut).unwrap();
    for (k, v) in ["R", "G", "B", "A"].into_iter().zip(c.rgba) { t.insert(k.into(), js_number(v)); }
    Port::Changed
}

/// packages the mod's copy names that the game's lacks, so the mod's copy stays. shortcut: only new references count, changed numbers are not seen
fn uncarried_packages(mod_packages: &[String], game: &Value, params: &[ModParam]) -> Vec<String> {
    let have = package_imports(game);
    let carried: Vec<&str> = params.iter().filter_map(|p| if let Texture::Ref(r) = &p.texture { Some(r.package.as_str()) } else { None }).collect();
    mod_packages.iter().filter(|k| !have.contains(k) && !carried.contains(&k.as_str())).cloned().collect()
}

fn read_json(path: &str) -> Result<Value, String> {
    let bytes = crate::vfx_updater::file_ops::read_json_file(path)?;
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ModRead { path: String, not_mine: bool, params: usize, colors: usize, paint: Vec<(String, [f64; 3])>, error: Option<String> }

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CarryItem { key: String, mod_json: String, game_json: String, write_to: String }

#[derive(Serialize, Debug)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Carried {
    GameUnread { key: String },
    Swapped { key: String, extra: Vec<String> },
    Done { key: String, changed: Vec<String>, notes: Vec<String> },
}

fn read_one(path: &str, maybe: bool, filter: &Filter) -> ModRead {
    match read_json(path) {
        Err(e) => ModRead { path: path.into(), error: Some(e), ..Default::default() },
        Ok(j) if maybe && !is_material_instance(&j) => ModRead { path: path.into(), not_mine: true, ..Default::default() },
        Ok(j) => {
            let (params, colors) = (read_mod_params(&j, filter), read_colors(&j, filter));
            let vectors = params.iter().filter(|p| p.list == "VectorParameterValues").filter_map(|p| {
                let v = &value_field(&p.entry)?["Value"][0]["Value"];
                Some((p.id.name.clone(), ["R", "G", "B"].map(|c| v[c].as_f64().unwrap_or_default())))
            });
            // a blueprint's color is one whatever its property is called
            let paint = vectors.chain(colors.iter().map(|c| ("Color".into(), [c.rgba[0], c.rgba[1], c.rgba[2]]))).collect();
            ModRead { path: path.into(), params: params.len(), colors: colors.len(), paint, ..Default::default() }
        }
    }
}

fn carry_one(it: &CarryItem, filter: &Filter) -> Result<Carried, String> {
    let m = read_json(&it.mod_json)?;
    let Ok(mut game) = read_json(&it.game_json) else { return Ok(Carried::GameUnread { key: it.key.clone() }) };
    let done = carry_onto(&it.key, &m, &mut game, filter)?;
    if matches!(&done, Carried::Done { changed, .. } if !changed.is_empty()) {
        if let Some(d) = Path::new(&it.write_to).parent() { std::fs::create_dir_all(d).map_err(|e| e.to_string())? }
        crate::xtra_json_bytes::write_checked(&it.write_to, &serde_json::to_vec(&game).map_err(|e| e.to_string())?)?;
    }
    Ok(done)
}

/// The mod JSON's edits carried onto the game's, in place
pub(crate) fn carry_onto(key: &str, m: &Value, game: &mut Value, filter: &Filter) -> Result<Carried, String> {
    let (params, colors, packages) = (read_mod_params(m, filter), read_colors(m, filter), package_imports(m));
    let extra = uncarried_packages(&packages, game, &params);
    if !extra.is_empty() { return Ok(Carried::Swapped { key: key.into(), extra }) }
    let (mut changed, mut notes) = (vec![], vec![]);
    for p in &params {
        match port_param(game, p)? {
            Port::Changed => changed.push(p.id.name.clone()),
            Port::Missing => notes.push(format!("{} is no longer in the game's material", p.id.name)),
            Port::Unportable => notes.push(format!("{} points at a texture inside the mod's own file, which cannot be carried", p.id.name)),
            Port::Unchanged => {}
        }
    }
    for c in &colors {
        match apply_color(game, c) {
            Port::Changed => changed.push(c.label.clone()),
            Port::Missing => notes.push(format!("{} is no longer in the game's file", c.label)),
            _ => {}
        }
    }
    Ok(Carried::Done { key: key.into(), changed, notes })
}

/// Step 3: each mod JSON read where it lies; None when native-first is off
#[tauri::command]
pub async fn xtra_vfx_read_edits(paths: Vec<String>, maybe: Vec<String>, filter: Filter) -> Result<Option<Vec<ModRead>>, String> {
    if !crate::xtra_native_route::enabled() { return Ok(None) }
    let maybe: HashSet<String> = maybe.into_iter().collect();
    crate::blocking(move || Ok(Some(paths.par_iter().map(|p| read_one(p, maybe.contains(p), &filter)).collect()))).await
}

/// Step 6: each edit carried onto the game's JSON where they lie, the edited copy written when anything changed; None when off
#[tauri::command]
pub async fn xtra_vfx_carry(items: Vec<CarryItem>, filter: Filter) -> Result<Option<Vec<Carried>>, String> {
    if !crate::xtra_native_route::enabled() { return Ok(None) }
    // a path in both halves of a mod is listed twice with the same inputs: one writer per file
    let mut seen = HashSet::new();
    let items: Vec<CarryItem> = items.into_iter().filter(|it| seen.insert(it.write_to.to_ascii_lowercase())).collect();
    crate::blocking(move || items.par_iter().map(|it| carry_one(it, &filter)).collect::<Result<Vec<_>, _>>().map(Some)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn imp(o: &str, outer: i64, class: &str, cp: &str) -> Value { json!({ "ObjectName": o, "OuterIndex": outer, "ClassName": class, "ClassPackage": cp }) }
    fn tex(name: &str, v: i64) -> Value { json!({ "Name": "0", "Value": [{ "Name": "ParameterInfo", "Value": [{ "Name": "Name", "Value": name }] }, { "Name": "ParameterValue", "Value": v }] }) }
    fn asset(imports: Vec<Value>, v: i64, names: &[&str]) -> Value {
        json!({ "NameMap": names, "Imports": imports, "Exports": [{ "ClassIndex": -1, "CreateBeforeSerializationDependencies": [-3], "Data": [{ "Name": "TextureParameterValues", "Value": [tex("BaseColor", v)] }] }] })
    }
    fn none() -> Filter { Filter { includes: vec![], excludes: vec![] } }
    fn engine(n: &str, outer: i64, class: &str) -> Value { imp(n, outer, class, "/Script/Engine") }

    #[test]
    fn a_number_keeps_its_last_digit_through_json() {
        let mut bits = 1u64;
        for _ in 0..20_000 {
            bits = bits.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            let n = f64::from_bits(bits);
            if !n.is_finite() { continue }
            let text = serde_json::to_string(&n).unwrap();
            let back: Value = serde_json::from_str(&text).unwrap();
            assert_eq!(back.as_f64().map(f64::to_bits), Some(bits), "{text}");
        }
    }

    #[test]
    fn a_new_texture_is_carried_with_its_imports_names_and_dependency() {
        let mut game = asset(vec![engine("MaterialInstanceConstant", -4, "Class"), imp("/Game/T/T_Old", 0, "Package", "/Script/CoreUObject"), engine("T_Old", -2, "Texture2D"), engine("/Script/Engine", 0, "Package")], -3, &["T_Old"]);
        let m = asset(vec![engine("MaterialInstanceConstant", -4, "Class"), imp("/Game/T/T_New_2", 0, "Package", "/Script/CoreUObject"), engine("T_New_2", -2, "Texture2D"), engine("/Script/Engine", 0, "Package")], -3, &["T_New"]);
        let ps = read_mod_params(&m, &none());
        assert!(matches!(&ps[0].texture, Texture::Ref(r) if r.object == "T_New_2") && ps[0].deps == ["CreateBeforeSerializationDependencies"]);
        assert_eq!(port_param(&mut game, &ps[0]), Ok(Port::Changed));
        let at = game["Exports"][0]["Data"][0]["Value"][0]["Value"][1]["Value"].clone();
        assert_eq!(resolve_import(&game, &at).unwrap().object, "T_New_2");
        assert_eq!(game["Imports"].as_array().unwrap().len(), 6);
        let names: Vec<&str> = game["NameMap"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        assert!(names.contains(&"T_New") && names.contains(&"/Game/T/T_New") && !names.contains(&"T_New_2"));
        assert!(game["Exports"][0]["CreateBeforeSerializationDependencies"].as_array().unwrap().contains(&at));
        assert_eq!(port_param(&mut game, &ps[0]), Ok(Port::Unchanged));
        assert_eq!(game["Imports"].as_array().unwrap().len(), 6, "a second port adds nothing");
        assert_eq!((name_base("T_X_02"), name_base("T_X_2"), name_base("T_X_0")), ("T_X_02", "T_X", "T_X"));
    }

    #[test]
    fn a_texture_is_matched_by_its_package_not_its_name_alone() {
        // the game has a T_Body in another package: the mod's must be imported anew, never pointed at the game's
        let mut game = asset(vec![engine("MaterialInstanceConstant", -4, "Class"), imp("/Game/Old/T_Body", 0, "Package", "/Script/CoreUObject"), engine("T_Body", -2, "Texture2D"), engine("/Script/Engine", 0, "Package")], -3, &[]);
        let m = asset(vec![engine("MaterialInstanceConstant", -4, "Class"), imp("/Game/New/T_Body", 0, "Package", "/Script/CoreUObject"), engine("T_Body", -2, "Texture2D"), engine("/Script/Engine", 0, "Package")], -3, &[]);
        let ps = read_mod_params(&m, &none());
        assert_eq!(port_param(&mut game, &ps[0]), Ok(Port::Changed));
        let at = game["Exports"][0]["Data"][0]["Value"][0]["Value"][1]["Value"].clone();
        assert_eq!(resolve_import(&game, &at).unwrap().package, "/Game/New/T_Body");
    }

    #[test]
    fn a_value_that_is_an_export_cannot_be_carried() {
        let mut game = asset(vec![engine("MaterialInstanceConstant", -2, "Class"), engine("/Script/Engine", 0, "Package")], 0, &[]);
        let m = asset(vec![engine("MaterialInstanceConstant", -2, "Class"), engine("/Script/Engine", 0, "Package")], 2, &[]);
        let ps = read_mod_params(&m, &none());
        assert!(matches!(ps[0].texture, Texture::Unportable));
        assert_eq!(port_param(&mut game, &ps[0]), Ok(Port::Unportable));
    }

    #[test]
    fn the_filter_given_is_the_one_applied() {
        let m = asset(vec![engine("MaterialInstanceConstant", -2, "Class"), engine("/Script/Engine", 0, "Package")], 0, &[]);
        assert_eq!(read_mod_params(&m, &none()).len(), 1);
        assert_eq!(read_mod_params(&m, &Filter { includes: vec![], excludes: vec!["basecol".into()] }).len(), 0);
    }

    #[test]
    fn versioned_values_rebuild_their_zero_flags_and_header() {
        let g = json!({ "Name": "0", "OriginalStructHeader": { "Fragments": [] }, "Value": [{ "Name": "ParameterInfo", "Value": [] }, { "Name": "ParameterValue", "Value": "+0", "IsZero": true }] });
        let m = json!({ "Name": "0", "OriginalStructHeader": {}, "Value": [{ "Name": "ParameterInfo", "Value": [] }, { "Name": "ParameterValue", "Value": 1, "IsZero": false }] });
        let c = carry_value(&g, &m);
        assert!(versioned(&m) && !versioned(&g));
        assert_eq!((value_field(&c).unwrap()["Value"].clone(), value_field(&c).unwrap()["IsZero"].clone(), c["OriginalStructHeader"].clone()), (json!(1), json!(false), Value::Null));
        let color = |r: i64| json!({ "Name": "ParameterValue", "OriginalStructHeader": { "Fragments": [] }, "IsZero": r == 0, "Value": [{ "Name": "R", "Value": r, "IsZero": r == 0 }, { "Name": "G", "Value": 0, "IsZero": true }] });
        let v = carry_value(&json!({ "Value": [color(0)] }), &json!({ "OriginalStructHeader": {}, "Value": [color(2)] }));
        let f = value_field(&v).unwrap();
        assert_eq!((f["IsZero"].clone(), f["OriginalStructHeader"].clone(), f["Value"][0]["IsZero"].clone(), f["Value"][1]["IsZero"].clone()), (json!(false), Value::Null, json!(false), json!(true)));
        let off = carry_value(&json!({ "Value": [color(2)] }), &json!({ "OriginalStructHeader": {}, "Value": [color(0)] }));
        assert_eq!((value_field(&off).unwrap()["IsZero"].clone(), value_field(&off).unwrap()["Value"][0]["IsZero"].clone()), (json!(true), json!(true)));
        assert!(zero_value(Some(&json!("-00.000"))) && !zero_value(Some(&json!("0."))) && !zero_value(Some(&json!("1"))));
    }

    #[test]
    fn a_swap_keeps_the_mods_copy_and_a_carried_texture_does_not_count() {
        let pkg = |n: &str| imp(n, 0, "Package", "/Script/CoreUObject");
        let game = json!({ "Imports": [pkg("/Game/M/M_Body"), pkg("/Game/T/T_Body")] });
        assert!(uncarried_packages(&package_imports(&json!({ "Imports": [pkg("/Game/M/M_Body"), pkg("/Game/T/T_Body")] })), &game, &[]).is_empty());
        let mine = ModParam { list: "TextureParameterValues", id: ParamId { name: "Base".into(), association: None, index: None }, entry: json!({}), deps: vec![],
            texture: Texture::Ref(ObjectRef { package: "/Game/T/T_Mine".into(), object: "T_Mine".into(), class_name: "Texture2D".into(), class_package: "/Script/Engine".into() }) };
        assert_eq!(uncarried_packages(&package_imports(&json!({ "Imports": [pkg("/Game/M/M_Glow"), pkg("/Game/T/T_Mine")] })), &game, &[mine]), ["/Game/M/M_Glow"]);
    }

    #[test]
    fn colors_are_found_by_name_and_carried_onto_the_same_property() {
        let lin = |r: f64| json!({ "Name": "ColorAndOpacity", "StructType": "LinearColor", "Value": [{ "Value": { "R": r, "G": 0, "B": 0, "A": 1 } }] });
        let bp = |r: f64| json!({ "Exports": [{ "ObjectName": "WBP_Hud", "Data": [{ "Name": "Brush", "Value": [lin(r)] }] }] });
        let f = Filter { includes: vec!["color".into()], excludes: vec![] };
        let cs = read_colors(&bp(0.5), &f);
        assert_eq!(cs.len(), 1);
        assert_eq!(cs[0].label, "WBP_Hud - ColorAndOpacity");
        let mut g = bp(0.25);
        assert_eq!(apply_color(&mut g, &cs[0]), Port::Changed);
        assert_eq!(walk(&g, &cs[0].path).unwrap()["R"], json!(0.5));
        assert_eq!(walk(&g, &cs[0].path).unwrap()["A"], json!(1), "a whole number is written as JS writes it");
        assert_eq!(apply_color(&mut g, &cs[0]), Port::Unchanged);
        let mut other = json!({ "Exports": [{ "ObjectName": "WBP_Hud", "Data": [{ "Name": "Brush", "Value": [] }] }] });
        assert_eq!(apply_color(&mut other, &cs[0]), Port::Missing);
        assert!(read_colors(&bp(0.5), &Filter { includes: vec!["color".into()], excludes: vec!["opacity".into()] }).is_empty());
    }

    /// every mod JSON of the kept batch carried here: what it writes must be what the frontend wrote (RX_BATCH: kept runs, RX_GAME_JSON: the game's JSON)
    #[test]
    #[ignore = "needs RX_BATCH and RX_GAME_JSON"]
    fn carries_the_batch_as_the_frontend_did() {
        let batch = std::path::PathBuf::from(std::env::var("RX_BATCH").unwrap());
        let game = std::path::PathBuf::from(std::env::var("RX_GAME_JSON").unwrap());
        let out = tempfile::tempdir().unwrap();
        let filter = Filter { includes: ["color", "emissive", "glow", "tint", "Enemy", "Emiss", "Diff"].map(String::from).to_vec(), excludes: ["Offset", "uv", "ColorMaskChannel", "MaskColor_Enemy"].map(String::from).to_vec() };
        let mut items = vec![];
        for m in std::fs::read_dir(&batch).unwrap().flatten() {
            let root = m.path().join("mod_json");
            for f in walkdir::WalkDir::new(&root).into_iter().flatten().filter(|f| f.path().extension().is_some_and(|x| x == "json")) {
                let rel = f.path().strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
                let g = game.join(&rel);
                if !g.exists() { continue }
                let key = format!("{}/{rel}", m.file_name().to_string_lossy());
                items.push((CarryItem { key, mod_json: f.path().to_string_lossy().into(), game_json: g.to_string_lossy().into(), write_to: out.path().join(m.file_name()).join(&rel).to_string_lossy().into() },
                    m.path().join("edited_json").join(&rel)));
            }
        }
        assert!(items.len() > 1000, "only {} files have a game copy", items.len());
        let t = std::time::Instant::now();
        let results: Vec<_> = items.par_iter().map(|(it, _)| carry_one(it, &filter)).collect();
        println!("{} files carried in {:.2} s", items.len(), t.elapsed().as_secs_f64());
        let (mut same, mut kinds, mut bad) = (0, std::collections::BTreeMap::<String, usize>::new(), vec![]);
        for ((it, want), r) in items.iter().zip(results) {
            let r = r.unwrap();
            let kind = match &r { Carried::GameUnread { .. } => "game unread", Carried::Swapped { .. } => "swapped", Carried::Done { changed, .. } if changed.is_empty() => "unchanged", Carried::Done { .. } => "changed" };
            *kinds.entry(kind.into()).or_default() += 1;
            let wrote = Path::new(&it.write_to).exists();
            match (wrote, want.exists()) {
                (true, true) => {
                    let (a, b) = (as_js(&read_json(&it.write_to).unwrap()), as_js(&read_json(&want.to_string_lossy()).unwrap()));
                    if a == b { same += 1 } else { bad.push(format!("{}: differs", it.key)) }
                }
                (false, false) => {}
                (w, _) => bad.push(format!("{}: {} here, {} by the frontend", it.key, if w { "written" } else { "not written" }, if w { "not written" } else { "written" })),
            }
        }
        println!("{kinds:?}, {same} edited copies the same, {} differ", bad.len());
        for b in bad.iter().take(20) { println!("{b}") }
        assert!(same > 500 && bad.is_empty());
    }

    #[test]
    fn numbers_parse_as_parse_float_does() {
        for (s, want) in [("+0", 0.0), ("1.5abc", 1.5), ("  -2e3x", -2000.0), (".5", 0.5), ("5.", 5.0), ("e5", f64::NAN), ("-", f64::NAN), ("1e", 1.0), ("Infinity", f64::INFINITY)] {
            let got = js_parse_float(s);
            assert!(got == want || (got.is_nan() && want.is_nan()), "{s}: {got}");
        }
        assert_eq!(num(Some(&json!("-0"))), 0.0);
        assert_eq!(js_string(Some(&json!(3.0))), "3");
    }
}
