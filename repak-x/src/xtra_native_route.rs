//! Behind REPAKXTRA_NATIVE_FIRST (xtra_switches.rs): proves from the original Zen packages which Niagara files the update refuses, and leaves every other file to UAssetTool.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::xtra_iostore_read::{aes_key, lookup_key, package_names, Container, Index};
use crate::xtra_niagara::GONE;
use crate::xtra_usmap_diff::{Enums, Structs};
use crate::xtra_zen::{Names, Package};
use crate::xtra_zen_write::joined;

pub(crate) const SWITCH: &str = "REPAKXTRA_NATIVE_FIRST";

pub(crate) fn enabled() -> bool {
    crate::xtra_switches::on(SWITCH)
}

/// What a record's decoder starts with when the native reader gave the answer.
pub(crate) const NATIVE: &str = "native-";
/// The decoder of the native reader's answers about materials: another one as soon as a file it reads with changes.
pub(crate) const MATERIALS: &str = concat!("native-", env!("REPAKXTRA_MATERIALS_LOGIC"));

/// Whose saved answers about materials are read here, the first one's before the next. A native answer of a changed reader, or while neither native route nor native scan is on, is nobody's.
pub(crate) fn readers() -> Vec<&'static str> {
    (enabled() || crate::xtra_scan_native::enabled()).then_some(MATERIALS).into_iter().chain([crate::xtra_vfx::parser_id()]).collect()
}

/// A native result, or None to ask UAssetTool. An error while UAssetTool may not take over.
pub(crate) fn or_tool<T>(what: &str, done: Result<T, String>) -> Result<Option<T>, String> {
    match done {
        Ok(v) => Ok(Some(v)),
        Err(why) if !crate::xtra_switches::fallback() => {
            log::warn!("{what} was left as it was: {why}");
            Err(crate::xtra_ops::refused(format!("{what} was left as it was. {}", crate::xtra_switches::OFF)))
        }
        Err(why) => {
            log::info!("{what} goes to UAssetTool: {why}");
            Ok(None)
        }
    }
}

/// The engine whose package layout (and the unparsed binary tails of three Niagara classes) was proven.
const ENGINE: &str = "5.3.2-";

type Res<T> = Result<T, String>;
type Fields = HashMap<u32, (String, String)>;


fn ensure(ok: bool, why: &str) -> Res<()> {
    if ok { Ok(()) } else { Err(why.into()) }
}

fn num(b: &[u8], i: usize) -> Res<usize> {
    Ok(u32::from_le_bytes(b.get(i..i + 4).ok_or("short")?.try_into().map_err(|_| "short")?) as usize)
}

fn word(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(at..at.checked_add(8)?)?.try_into().ok()?))
}

fn name_batch(b: &[u8], o: &mut usize) -> Option<Vec<String>> {
    let count = num(b, *o).ok()?;
    *o += 4;
    if count == 0 {
        return Some(Vec::new());
    }
    let bytes = num(b, *o).ok()?;
    *o += 4 + 8; // and the hash version
    let headers_at = o.checked_add(count.checked_mul(8)?)?;
    let strings_at = headers_at.checked_add(count.checked_mul(2)?)?;
    let end = strings_at.checked_add(bytes)?;
    let headers = b.get(headers_at..strings_at)?;
    let strings = b.get(strings_at..end)?;
    let mut out = Vec::with_capacity(count);
    let mut s = 0usize;
    for h in headers.chunks_exact(2) {
        let (wide, len) = (h[0] & 0x80 != 0, ((h[0] as usize & 0x7f) << 8) | h[1] as usize);
        if wide {
            let w: Vec<u16> = strings.get(s..s + len * 2)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            out.push(String::from_utf16(&w).ok()?);
            s += len * 2;
        } else {
            out.push(strings.get(s..s + len)?.iter().map(|&b| b as char).collect()); // Latin-1
            s += len;
        }
    }
    *o = end;
    Some(out)
}

// ---- the USMAP ----

const TYPES: [&str; 31] = [
    "Byte", "Bool", "Int", "Float", "Object", "Name", "Delegate", "Double", "Array", "Struct", "Str", "Text", "Interface", "MulticastDelegate", "WeakObject", "LazyObject",
    "AssetObject", "SoftObject", "UInt64", "UInt32", "UInt16", "Int64", "Int16", "Int8", "Map", "Set", "Enum", "FieldPath", "OptionalProperty", "Utf8Str", "AnsiStr",
];

struct Reader<'a> {
    b: &'a [u8],
    o: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Res<&'a [u8]> {
        let s = self.b.get(self.o..self.o.checked_add(n).ok_or("length")?).ok_or("ends early")?;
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
}

/// The body of a USMAP file, uncompressed, with its version.
fn body(raw: &[u8]) -> Res<(u8, Vec<u8>)> {
    let mut r = Reader { b: raw, o: 0 };
    ensure(r.u16()? == 0x30C4, "not a USMAP")?;
    let ver = r.u8()?;
    if ver >= 1 && r.u32()? != 0 {
        // versioning: the UE4 and UE5 file versions, the custom versions (a GUID and a version each), the changelist
        r.take(8)?;
        let n = r.u32()? as usize;
        r.take(n * 20)?;
        r.take(4)?;
    }
    let (method, size, full) = (r.u8()?, r.u32()? as usize, r.u32()? as usize);
    let data = r.take(size)?;
    // hundreds of times a mapping's size: a damaged one, before any memory is asked for
    ensure(full <= 1 << 30, "the USMAP's size is damaged")?;
    let out = match method {
        0 => data.to_vec(),
        3 => zstd::bulk::decompress(data, full).map_err(|e| format!("zstd: {e}"))?,
        m => return Err(format!("compression {m} is not read here")),
    };
    ensure(out.len() == full, "the USMAP's size does not match")?;
    Ok((ver, out))
}

/// Each struct's module, and the structs left out: a name two of them share (any case), or a parent from another module, as Usmap.GetSchemaFromName.
fn modules(raw: &[u8]) -> Res<(HashMap<String, String>, HashSet<String>, HashSet<String>)> {
    fn past(r: &mut Reader, name: &dyn Fn(&mut Reader) -> Res<Option<usize>>) -> Res<()> {
        match *TYPES.get(r.u8()? as usize).ok_or("an unknown property type")? {
            "Enum" => {
                past(r, name)?;
                name(r)?;
            }
            "Struct" => { name(r)?; }
            "Array" | "Set" | "OptionalProperty" => past(r, name)?,
            "Map" => {
                past(r, name)?;
                past(r, name)?;
            }
            _ => {}
        }
        Ok(())
    }
    let (ver, b) = body(raw)?;
    let mut r = Reader { b: &b, o: 0 };
    let n = r.u32()? as usize;
    let mut names = Vec::with_capacity(n.min(1 << 20));
    for _ in 0..n {
        let len = if ver >= 3 { r.u16()? as usize } else { r.u8()? as usize };
        names.push(r.take(len)?);
    }
    let name = |r: &mut Reader| -> Res<Option<usize>> {
        let i = r.u32()?;
        ensure(i == u32::MAX || (i as usize) < names.len(), "invalid name index")?;
        Ok((i != u32::MAX).then_some(i as usize))
    };
    let text = |i: Option<usize>| i.map_or_else(Default::default, |i| String::from_utf8_lossy(names[i]));
    let (mut enum_names, mut repeated_enums) = (HashSet::new(), HashSet::new());
    for _ in 0..r.u32()? {
        let key = text(name(&mut r)?).to_ascii_lowercase();
        if enum_names.contains(&key) {
            repeated_enums.insert(key);
        } else {
            enum_names.insert(key);
        }
        let count = if ver >= 2 { r.u16()? as usize } else { r.u8()? as usize };
        for _ in 0..count {
            if ver >= 4 {
                r.take(8)?;
            }
            name(&mut r)?;
        }
    }
    let (mut seen, mut dup) = (HashSet::new(), HashSet::new());
    let mut order = Vec::new();
    for _ in 0..r.u32()? {
        let s = text(name(&mut r)?);
        let parent = name(&mut r)?;
        r.take(2)?;
        for _ in 0..r.u16()? {
            r.take(3)?;
            ensure(name(&mut r)?.is_some(), "a property with no name")?;
            past(&mut r, &name)?;
        }
        let lower = s.to_lowercase();
        if seen.contains(&lower) {
            dup.insert(lower);
        } else {
            seen.insert(lower);
        }
        order.push((s, parent));
    }
    let mut gone: HashSet<String> = if dup.is_empty() { HashSet::new() } else { order.iter().filter(|(n, _)| dup.contains(&n.to_lowercase())).map(|(n, _)| n.to_string()).collect() };
    ensure(r.take(5)? == b"CEXT\0" && r.u32()? == 1 && r.take(4)? == b"GPKG", "unrecognized extension")?;
    let len = r.u32()? as usize;
    ensure(len == b.len() - r.o && r.u8()? == 0 && r.u32()? as usize == order.len(), "package count")?;
    let mut modules = HashMap::with_capacity(order.len());
    let mut parents = vec![];
    for (n, above) in &order {
        let module = name(&mut r)?;
        let parent = name(&mut r)?;
        if gone.contains(&**n) {
            continue;
        }
        if module.is_some() {
            modules.insert(n.to_string(), text(module).to_string());
        }
        if parent.is_some() {
            parents.push((n, *above, text(parent)));
        }
    }
    ensure(r.o == b.len(), "extra metadata")?;
    for (n, above, m) in parents {
        if above.and_then(|p| modules.get(&*text(Some(p)))).is_none_or(|p| *p != *m) {
            gone.insert(n.to_string());
        }
    }
    Ok((modules, gone, repeated_enums))
}

/// An enum's type by what stores it alone.
fn stored(t: &str) -> String {
    let mut parts = t.split("Enum<");
    let mut out = parts.next().unwrap_or_default().to_string();
    for p in parts {
        let (of, rest) = p.split_once('>').unwrap_or((p, ""));
        out.push_str("Enum<");
        out.push_str(of.split_once(',').map_or("Byte", |(_, storage)| storage));
        out.push('>');
        out.push_str(rest);
    }
    out
}

/// A struct's properties by their index across its parent chain, own first, as unversioned files number them.
fn flat(structs: &Structs, gone: &HashSet<String>, name: &str) -> Fields {
    let mut chain: Vec<&str> = Vec::new();
    let mut at = Some(name);
    let mut out = HashMap::new();
    let mut base = 0u32;
    while let Some((n, (parent, count, props))) = at.filter(|n| !gone.contains(*n)).and_then(|n| structs.get_key_value(n)).filter(|(n, _)| !chain.contains(&&***n)) {
        for (idx, arr, p, t) in props {
            for k in 0..u32::from(*arr) {
                out.insert(base + u32::from(*idx) + k, (if *arr == 1 { p.to_string() } else { format!("{p}[{k}]") }, stored(t)));
            }
        }
        base += u32::from(*count);
        chain.push(n);
        at = parent.as_deref();
    }
    out
}

pub(crate) struct Schema {
    structs: Arc<Structs>,
    /// those of `structs` UAssetTool would not find
    gone: HashSet<String>,
    modules: HashMap<String, String>,
    cache: HashMap<String, Fields>,
    ambiguous: std::collections::HashSet<String>,
    effect_names: Option<EffectSchemaNames>,
}

struct EffectSchemaNames {
    structs: HashMap<String, Arc<str>>,
    enums: HashMap<String, Arc<str>>,
    values: Arc<Enums>,
    repeated_enums: HashSet<String>,
}

fn effect_identifier(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

impl Schema {
    /// The mappings at `path`, kept while the file stays the same: a list of mods asks for the same few.
    fn kept(path: &Path) -> Res<Arc<Schema>> {
        static KEPT: Mutex<Vec<(PathBuf, crate::xtra_copy::FileStamp, Arc<Schema>)>> = Mutex::new(Vec::new());
        let now = crate::xtra_copy::stamp(path).ok_or("the mappings are not there")?;
        let found = |kept: &[(PathBuf, crate::xtra_copy::FileStamp, Arc<Schema>)]| kept.iter().find(|(p, at, _)| p == path && *at == now).map(|k| k.2.clone());
        if let Some(s) = found(&KEPT.lock().unwrap_or_else(std::sync::PoisonError::into_inner)) {
            return Ok(s);
        }
        // read with the list free, so two mappings read side by side
        let s = Arc::new(Schema::read(path)?);
        let mut kept = KEPT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        kept.retain(|(p, _, _)| p != path);
        if kept.len() > 3 {
            kept.remove(0);
        }
        kept.push((path.to_path_buf(), now, s.clone()));
        Ok(s)
    }

    fn read(path: &Path) -> Res<Schema> {
        Self::read_for(path, false)
    }

    pub(crate) fn read_effect_layout(path: &Path) -> Res<Schema> {
        Self::read_for(path, true)
    }

    fn read_for(path: &Path, prove_effects: bool) -> Res<Schema> {
        let map = crate::xtra_usmap_diff::Mapping::load(path)?;
        let (rest, structs) = std::thread::scope(|s| {
            let rest = s.spawn(|| modules(map.bytes()));
            let structs = crate::xtra_usmap_diff::layout_all(&map);
            (rest.join(), structs)
        });
        let ((modules, gone, repeated_enums), (structs, enums)) = (rest.map_err(|_| "the mappings' modules")??, structs?);
        // Custom versions can change UAssetTool's reads independently of the schemas.
        let versionless = map.bytes().get(2..7) == Some(&[4, 0, 0, 0, 0]);
        let effect_names = if prove_effects && versionless {
            let indexed = |names: Vec<&Arc<str>>| -> Option<_> {
                let mut index = HashMap::with_capacity(names.len());
                for name in names {
                    // These depot names cannot collate equal to a plain identifier in UAssetTool.
                    if !name.chars().all(|c| c.is_ascii_graphic() && c != '.' || matches!(c, '\u{2014}' | '\u{4e00}'..='\u{9fff}')) {
                        return None;
                    }
                    index.insert(name.to_ascii_lowercase(), name.clone());
                }
                Some(index)
            };
            indexed(structs.keys().collect()).zip(indexed(enums.keys().collect())).map(|(structs, members)| EffectSchemaNames {
                structs, enums: members, values: enums, repeated_enums,
            })
        } else {
            None
        };
        let mut cache = HashMap::new();
        let mut todo: Vec<String> = structs.keys().filter(|n| n.starts_with("Niagara") || [ATLAS, TEXTURE].contains(&&***n)).map(|n| n.to_string()).collect();
        while let Some(n) = todo.pop() {
            if cache.contains_key(&n) || gone.contains(&n) || !structs.contains_key(&*n) {
                continue;
            }
            let f = flat(&structs, &gone, &n);
            for (_, ty) in f.values() {
                for part in ty.split("Struct<").skip(1) {
                    if let Some((child, _)) = part.split_once('>') {
                        todo.push(child.to_owned());
                    }
                }
            }
            cache.insert(n, f);
        }
        let mut ambiguous = std::collections::HashSet::new();
        for (key, fields) in &cache {
            let mut visited = std::collections::HashSet::new();
            let mut at = Some(key.as_str());
            while let Some(name) = at {
                if !visited.insert(name) {
                    ambiguous.insert(key.clone());
                    break;
                }
                let Some((next, _, _)) = structs.get(name).filter(|_| !gone.contains(name)) else {
                    ambiguous.insert(key.clone());
                    break;
                };
                at = next.as_deref();
            }
            let mut names = HashMap::new();
            for (field, ty) in fields.values() {
                if names.insert(field.to_lowercase(), ty).is_some_and(|p| p != ty) {
                    ambiguous.insert(key.clone());
                }
            }
        }
        Ok(Schema { structs, gone, modules, cache, ambiguous, effect_names })
    }

    fn of(&self, name: &str) -> Option<&(Option<Arc<str>>, u16, Vec<(u16, u8, Arc<str>, Arc<str>)>)> {
        self.structs.get(name).filter(|_| !self.gone.contains(name))
    }

    fn matches_module(&self, name: &str, module: &str) -> bool {
        // Usmap.GetSchemaFromName tries a qualified entry then the bare name
        self.of(name).is_some() && self.modules.get(name).is_none_or(|m| m == module)
    }

    #[cfg(windows)]
    pub(crate) fn for_effects(path: &Path) -> Option<(Self, std::fs::File)> {
        use std::os::windows::fs::OpenOptionsExt;
        // UAssetTool opens the same path. Keep it from changing between proof and conversion.
        let held = std::fs::File::options().read(true).share_mode(1).open(path).ok()?;
        let schema = Self::read_effect_layout(path).ok()?;
        schema.effect_names.is_some().then_some((schema, held))
    }

    #[cfg(not(windows))]
    pub(crate) fn for_effects(_path: &Path) -> Option<(Self, std::fs::File)> {
        None
    }

    /// Same converter inputs for every schema lookup the package can make.
    pub(crate) fn same_effect_read(&self, other: &Self, classes: &[String]) -> bool {
        let (Some(a), Some(b)) = (&self.effect_names, &other.effect_names) else { return false };
        if classes.is_empty() {
            return false;
        }
        let mut next: Vec<_> = classes.iter().map(|c| (c.as_str(), true)).collect();
        next.push(("Generic", false));
        let mut seen = HashSet::new();
        while let Some((name, required)) = next.pop() {
            if !seen.insert((name, required)) {
                continue;
            }
            let lower = name.to_ascii_lowercase();
            let resolved = a.structs.get(&lower);
            if !effect_identifier(name) || resolved != b.structs.get(&lower) {
                return false;
            }
            let Some(class) = resolved else {
                if required { return false; }
                continue;
            };
            if self.modules.get(&**class) != other.modules.get(&**class)
                || self.ambiguous.contains(&**class) || other.ambiguous.contains(&**class) {
                return false;
            }
            let Some((parent, _, props)) = self.of(class).filter(|s| Some(*s) == other.of(class)) else { return false };
            next.extend(parent.as_deref().map(|p| (p, true)));
            if let Some(custom) = CUSTOM.iter().find(|custom| custom.eq_ignore_ascii_case(name) || custom.eq_ignore_ascii_case(class)) {
                // The few custom readers used by effects either read fixed data or the type definition below.
                match *custom {
                    "NiagaraVariable" | "NiagaraVariableBase" | "NiagaraVariableWithOffset" => next.push(("NiagaraTypeDefinition", true)),
                    "Box" | "Color" | "Guid" | "IntPoint" | "IntVector" | "IntVector2" | "KeyHandleMap" | "LinearColor"
                    | "MaterialOverrideNanite" | "NiagaraDataInterfaceGPUParamInfo" | "PerPlatformFloat" | "PerQualityLevelInt"
                    | "Quat" | "RichCurveKey" | "Rotator" | "SoftObjectPath" | "Vector" | "Vector2D" | "Vector2f" | "Vector3f"
                    | "Vector_NetQuantize" | "Vector_NetQuantize10" | "Vector_NetQuantize100" | "Vector_NetQuantizeNormal" => {}
                    _ => return false,
                }
            }
            for (_, _, field, ty) in props {
                // Container readers can ask for an ancestry name from the property as well as its struct.
                next.push((field, false));
                match field.as_ref() {
                    "UserParameterRedirects" => next.push(("NiagaraVariable", true)),
                    "Keys" => next.push(("RichCurveKey", false)),
                    "ColorDatabase" => next.push(("LinearColor", false)),
                    "PlayerCharacterIDs" | "m_PerConditionValueToNodeMap" | "BindingIdToReferences" | "ItemsToRefund" | "PlayerCharacterIDMap" | "Assets" => next.push(("Guid", false)),
                    "Tracks" | "TrackReferenceCounts" => next.push(("MovieSceneTrackIdentifier", false)),
                    "SubSequences" | "Hierarchy" => next.push(("MovieSceneSequenceID", false)),
                    "TrackSignatureToTrackIdentifier" => next.extend([("Guid", false), ("MovieSceneTrackIdentifier", false)]),
                    "SoftwareCursors" => next.extend([("Guid", false), ("SoftClassPath", false)]),
                    "RainChanceMinMaxPerWeatherState" => next.push(("FloatRange", false)),
                    "PlanetOffsets" => next.push(("Vector", false)),
                    _ => {}
                }
                let types = |kind| ty.split(kind).skip(1).filter_map(|t| t.split(['>', ',']).next());
                next.extend(types("Struct<").map(|s| (s, true)));
                for name in types("Enum<") {
                    let lower = name.to_ascii_lowercase();
                    let Some(key) = a.enums.get(&lower).filter(|e| Some(*e) == b.enums.get(&lower)) else { return false };
                    if !effect_identifier(name) || a.repeated_enums.contains(&lower) || b.repeated_enums.contains(&lower)
                        || a.values.get(key) != b.values.get(key) {
                        return false;
                    }
                }
            }
        }
        true
    }
}

struct Context<'a> {
    schema: &'a Schema,
    names: usize,
    imports: usize,
    exports: usize,
}

// ---- walking unversioned properties ----

impl<'a> Reader<'a> {
    fn skip(&mut self, n: usize) -> Res<()> {
        self.take(n).map(|_| ())
    }
    fn int(&mut self) -> Res<i32> {
        Ok(self.u32()? as i32)
    }
    fn long(&mut self) -> Res<usize> {
        let b = self.take(8)?;
        usize::try_from(u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])).map_err(|_| "offset".into())
    }
    fn count(&mut self) -> Res<usize> {
        let n = self.u32()? as usize;
        ensure(n <= 16 * 1024 * 1024, "count")?;
        Ok(n)
    }
    fn string(&mut self) -> Res<&'a [u8]> {
        let n = self.int()?;
        let step = if n < 0 { 2 } else { 1 };
        let b = self.take(n.unsigned_abs() as usize * step)?;
        ensure(b.is_empty() || b[b.len() - step..].iter().all(|v| *v == 0), "string terminator")?;
        Ok(b)
    }
    fn name(&mut self, c: &Context) -> Res<(usize, u32)> {
        let k = self.u32()? as usize;
        let num = self.u32()?;
        ensure(k < c.names && num <= i32::MAX as u32, "name index")?;
        Ok((k, num))
    }
    fn object(&mut self, c: &Context) -> Res<i32> {
        let v = self.int()?;
        ensure(i64::from(v) >= -(c.imports as i64) && i64::from(v) <= c.exports as i64, "object index")?;
        Ok(v)
    }
    fn fields(&mut self, c: &Context, ty: &str, d: u32) -> Res<()> {
        ensure(d < 48, "nesting")?;
        ensure(!c.schema.ambiguous.contains(ty), "ambiguous fields")?;
        let Some(schema) = c.schema.cache.get(ty) else { return Err(format!("no-schema:{ty}")) };
        let start = self.o;
        let mut nz = 0usize;
        loop {
            let h = self.u16()?;
            if h & 128 != 0 {
                nz += (h >> 9) as usize;
            }
            if h & 256 != 0 {
                break;
            }
            ensure(self.o - start <= 8192, "fragments")?;
        }
        let bits = self.b[start..self.o].chunks_exact(2);
        let mask = self.take(match nz {
            0 => 0,
            1..=8 => 1,
            9..=16 => 2,
            _ => 4 * nz.div_ceil(32),
        })?;
        let (mut index, mut z) = (0u32, 0usize);
        let mut ordinal = 0;
        for pair in bits {
            let h = u16::from_le_bytes([pair[0], pair[1]]);
            index += u32::from(h & 127);
            for _ in 0..(h >> 9) {
                let Some((name, t)) = schema.get(&index) else {
                    // MainSerializer.Read walks up to the next schema after PropCount: prove the chain has ended
                    if ty == "NiagaraEmitterShowModeSetting" {
                        let mut at = ty;
                        let mut left = index;
                        for _ in 0..32 {
                            let Some((parent, count, _)) = c.schema.of(at) else { break };
                            if left < u32::from(*count) {
                                break;
                            }
                            left -= u32::from(*count);
                            let Some(p) = parent.as_deref() else { return Err("outside-emitter-schema".into()) };
                            at = p;
                        }
                    }
                    return Err(format!("field:{ty}#{index}"));
                };
                index += 1;
                let zero = h & 128 != 0 && mask[z / 8] & (1 << (z % 8)) != 0;
                observe(d, ordinal, ty, name, zero, if !zero && t == "Bool" { self.b.get(self.o).copied() } else { None });
                ordinal += 1;
                if h & 128 != 0 {
                    z += 1;
                    if mask[(z - 1) / 8] & (1 << ((z - 1) % 8)) != 0 {
                        continue;
                    }
                }
                let begin = self.o;
                self.value(c, t, d + 1).map_err(|e| format!("{e}<-{ty}.{name}"))?;
                if d == 0 && t == "Array<Float>" && ty.ends_with("Curve") {
                    TABLES.with_borrow_mut(|ts| ts.push((ordinal - 1, name.clone(), begin + 4..self.o)));
                }
            }
        }
        Ok(())
    }
    fn value(&mut self, c: &Context, t: &str, d: u32) -> Res<()> {
        ensure(d < 48, "nesting")?;
        match t {
            "Bool" => ensure(self.u8()? <= 1, "bool")?,
            "Byte" | "Int8" => self.skip(1)?,
            "Int16" | "UInt16" => self.skip(2)?,
            "Int" | "UInt32" | "Float" => self.skip(4)?,
            "Int64" | "UInt64" | "Double" => self.skip(8)?,
            "Name" => {
                self.name(c)?;
            }
            "Object" => {
                self.object(c)?;
            }
            "Str" => {
                self.string()?;
            }
            "Text" => {
                self.skip(4)?;
                match self.u8()? {
                    255 => match self.u32()? {
                        1 => {
                            self.string()?;
                        }
                        0 => {}
                        _ => return Err("text flag".into()),
                    },
                    0 => {
                        for _ in 0..3 {
                            self.string()?;
                        }
                    }
                    _ => return Err("text mode".into()),
                }
            }
            "Struct<Guid>" | "Struct<LinearColor>" | "Struct<Vector2D>" => self.skip(16)?,
            "Struct<Vector2f>" | "Struct<IntPoint>" | "Struct<IntVector2>" => self.skip(8)?,
            "Struct<IntVector>" | "Struct<Vector3f>" => self.skip(12)?,
            "Struct<Vector>" | "Struct<Rotator>" => self.skip(24)?,
            "Struct<Box>" => self.skip(49)?,
            "Struct<NiagaraVariableBase>" | "Struct<NiagaraVariable>" | "Struct<NiagaraVariableWithOffset>" => {
                self.name(c)?;
                self.fields(c, "NiagaraTypeDefinition", d + 1)?;
                if t == "Struct<NiagaraVariable>" {
                    let n = self.count()?;
                    self.skip(n)?;
                }
                if t == "Struct<NiagaraVariableWithOffset>" {
                    self.skip(4)?;
                }
            }
            "Struct<NiagaraDataInterfaceGPUParamInfo>" => {
                self.string()?;
                self.string()?;
                for _ in 0..self.count()? {
                    self.name(c)?;
                    self.string()?;
                    for _ in 0..self.count()? {
                        self.name(c)?;
                        self.name(c)?;
                    }
                    for _ in 0..2 {
                        for _ in 0..self.count()? {
                            self.name(c)?;
                            self.object(c)?;
                        }
                    }
                }
            }
            _ if inner(t, "Enum<").is_some() => self.value(c, inner(t, "Enum<").unwrap_or_default(), d + 1)?,
            _ if inner(t, "Struct<").is_some() => {
                let ty = inner(t, "Struct<").unwrap_or_default();
                ensure(!CUSTOM.contains(&ty), "custom struct")?;
                self.fields(c, ty, d + 1)?;
            }
            _ if inner(t, "Array<").is_some() => {
                let a = inner(t, "Array<").unwrap_or_default();
                let n = self.count()?;
                ensure(!a.contains("Enum<"), "array enum")?;
                let w = match a {
                    "Byte" | "Int8" => 1,
                    "Int16" | "UInt16" => 2,
                    "Float" | "Int" | "UInt32" => 4,
                    _ => 0,
                };
                if w > 0 {
                    self.skip(n * w)?;
                } else {
                    for i in 0..n {
                        observe(d, i, "", "", false, None);
                        self.value(c, a, d + 1)?;
                    }
                }
            }
            _ if inner(t, "Map<").is_some() => {
                let (k, v) = inner(t, "Map<").unwrap_or_default().split_once(',').ok_or("map")?;
                ensure(!t.contains("Enum<") && !t.contains("Byte") && !k.starts_with("Map<"), "nested map")?;
                for _ in 0..self.count()? {
                    self.value(c, k, d + 1)?;
                }
                for _ in 0..self.count()? {
                    self.value(c, k, d + 1)?;
                    self.value(c, v, d + 1)?;
                }
            }
            _ => return Err(format!("unsupported:{t}")),
        }
        Ok(())
    }
}

fn inner<'a>(t: &'a str, open: &str) -> Option<&'a str> {
    t.strip_prefix(open)?.strip_suffix('>')
}

/// Structs UAssetTool reads with its own code instead of their USMAP fields: never walked here.
pub(crate) const CUSTOM: &[&str] = &["Box", "Box2D", "Box2f", "ClothLODData", "ClothLODDataCommon", "ClothTetherData", "Color", "ColorMaterialInput", "DateTime", "DeprecateSlateVector2D", "ExpressionInput", "FloatRange", "FontCharacter", "FontData", "FrameNumber", "GameplayTagContainer", "Guid", "InstancedStruct", "IntPoint", "IntVector", "IntVector2", "KeyHandleMap", "LevelSequenceObjectReferenceMap", "LinearColor", "MarvelSoftObjectPath", "MaterialAttributesInput", "MaterialOverrideNanite", "Matrix", "MovieSceneDoubleChannel", "MovieSceneEvalTemplatePtr", "MovieSceneEvaluationFieldEntityTree", "MovieSceneEvaluationKey", "MovieSceneEventParameters", "MovieSceneFloatChannel", "MovieSceneFloatValue", "MovieSceneFrameRange", "MovieSceneGenerationLedger", "MovieSceneSegment", "MovieSceneSegmentIdentifier", "MovieSceneSequenceID", "MovieSceneSequenceInstanceDataPtr", "MovieSceneSubSectionFieldData", "MovieSceneSubSequenceTree", "MovieSceneTrackFieldData", "MovieSceneTrackIdentifier", "MovieSceneTrackImplementationPtr", "NameCurveKey", "NavAgentSelector", "NiagaraDataInterfaceGPUParamInfo", "NiagaraVariable", "NiagaraVariableBase", "NiagaraVariableWithOffset", "PerPlatformBool", "PerPlatformFloat", "PerPlatformFrameRate", "PerPlatformInt", "PerQualityLevelFloat", "PerQualityLevelInt", "Plane", "Plane4d", "Plane4f", "Quat", "Quat4f", "RawStructProperty", "RichCurveKey", "Rotator", "ScalarMaterialInput", "SectionEvaluationDataTree", "SkeletalMeshAreaWeightedTriangleSampler", "SkeletalMeshSamplingLODBuiltData", "SkeletalMeshSamplingRegionBuiltData", "SmartName", "SoftAssetPath", "SoftClassPath", "SoftObjectPath", "StringAssetReference", "StringClassReference", "StringCurveKey", "StructProperty", "Timespan", "Transform3f", "TwoVectors", "Vector", "Vector2D", "Vector2MaterialInput", "Vector2f", "Vector3d", "Vector3f", "Vector4", "Vector4d", "Vector4f", "VectorMaterialInput", "Vector_NetQuantize", "Vector_NetQuantize10", "Vector_NetQuantize100", "Vector_NetQuantizeNormal", "ViewTargetBlendParams", "WeightedRandomSampler"];

// ---- what a Niagara file holds that a refusal turns on ----

type Flag = (String, bool, Option<u8>);
type Table = (usize, String, std::ops::Range<usize>);
struct Curve {
    order: usize,
    bytes: Vec<u8>,
    tables: Option<Vec<Table>>,
}
struct Observations {
    paths: Vec<String>,
    flags: Vec<(usize, Flag)>,
    curves: HashMap<String, Curve>,
}
thread_local! {
    static TABLES: std::cell::RefCell<Vec<Table>> = const { std::cell::RefCell::new(vec![]) };
    static WALK: std::cell::RefCell<Option<(Vec<(u32, String)>, Vec<Flag>)>> = const { std::cell::RefCell::new(None) };
}

fn observe(d: u32, index: usize, ty: &str, name: &str, zero: bool, value: Option<u8>) {
    WALK.with_borrow_mut(|state| {
        if let Some((path, flags)) = state {
            while path.last().is_some_and(|p| p.0 >= d) {
                path.pop();
            }
            if ty == "NiagaraEmitterShowModeSetting" && matches!(name, "bScaleSpawnCountEnemy" | "bScaleSpawnCountTeammate") {
                let mut p: String = path.iter().map(|(_, step)| step.as_str()).collect();
                p.push('.');
                p.push_str(name);
                flags.push((p, zero, value));
            }
            path.push((d, format!("[{index}].Value")));
        }
    });
}

/// The game's table of script objects, from its global container.
pub(crate) fn script_objects(paks: &Path, key: &[u8; 32]) -> Option<Vec<u8>> {
    let c = Container::open(&paks.join("global.utoc"), key).ok()?;
    let mut ids = (0..u32::try_from(c.unique_entries()?).ok()?).filter(|&i| c.chunk_id(i).is_some_and(|id| id[11] == 5));
    let bytes = c.read_entry(ids.next()?, key)?;
    ids.next().is_none().then_some(bytes)
}

/// The game's native objects, read once while its global container stays the same.
pub(crate) fn natives(paks: &Path, key: &[u8; 32]) -> Result<Arc<crate::xtra_asset_read::Scripts>, String> {
    use crate::xtra_asset_read::Scripts;
    static KEPT: Mutex<Option<(String, Arc<Scripts>)>> = Mutex::new(None);
    let stamp = crate::xtra_iostore_read::generation(&paks.join("global.utoc"))?;
    let of = format!("{} {stamp:?}", paks.display());
    let had = |kept: &Option<(String, Arc<Scripts>)>| kept.as_ref().filter(|(at, _)| *at == of).map(|(_, all)| all.clone());
    if let Some(all) = had(&KEPT.lock().unwrap_or_else(|e| e.into_inner())) {
        return Ok(all);
    }
    // read without the lock: a reader that waits for its own threads could take up another that asks for it
    let all = script_objects(paks, key).and_then(|b| Scripts::read(&b)).ok_or("the game's script objects could not be read")?;
    let all = Arc::new(match crate::xtra_datadir::saved("repakxtra-moved-objects.json") { Some(file) => all.kept_in(file, of.clone()), None => all });
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(first) = had(&kept) {
        return Ok(first);
    }
    *kept = Some((of, all.clone()));
    Ok(all)
}

/// The id of every script object the game has: classes, their functions, and their defaults.
pub(crate) fn script_ids(paks: &Path, key: &[u8; 32]) -> Option<HashSet<u64>> {
    let bytes = script_objects(paks, key)?;
    let mut pos = 0;
    name_batch(&bytes, &mut pos)?;
    let size = num(&bytes, pos).ok()?.checked_mul(32)?;
    let records = bytes.get(pos + 4..).filter(|r| r.len() == size)?;
    records.chunks_exact(32).map(|e| word(e, 8)).collect()
}

/// The script classes by object id: (class, module), from the game's global container.
pub(crate) fn classes(paks: &Path, key: &[u8; 32]) -> Option<HashMap<u64, (String, String)>> {
    let bytes = script_objects(paks, key)?;
    let mut pos = 0;
    let names = name_batch(&bytes, &mut pos)?;
    let count = num(&bytes, pos).ok()?;
    let records = bytes.get(pos + 4..)?;
    if count.checked_mul(32)? != records.len() {
        return None;
    }
    let mut scripts = HashMap::new();
    for e in records.chunks_exact(32) {
        let name = names.get(num(e, 0).ok()? & 0x3fff_ffff)?;
        let id = word(e, 8)?;
        if scripts.insert(id, (name, word(e, 16)?, num(e, 4).ok()?)).is_some() {
            return None;
        }
    }
    let mut found = HashMap::new();
    for (&id, &(name, owner, n)) in &scripts {
        if n != 0 || id >> 62 != 1 {
            continue;
        }
        if let Some((module, u64::MAX, 0)) = scripts.get(&owner) {
            if module.starts_with("/Script/") {
                found.insert(id, (name.clone(), module.to_string()));
            }
        }
    }
    Some(found)
}

fn dependencies(b: &[u8], c: &Context, bundle: usize, headers: usize, entries: usize, pkgs: usize) -> Res<()> {
    ensure(headers - bundle == c.exports * 16 && entries - headers == c.exports * 20 && (pkgs - entries) % 4 == 0, "dependency layout")?;
    let mut r = Reader { b, o: bundle };
    let mut states = vec![0; c.exports];
    for _ in 0..2 * c.exports {
        let i = r.count()?;
        let cmd = r.u32()?;
        ensure(i < c.exports && cmd < 2 && states[i] == cmd, "bundle order")?;
        states[i] += 1;
    }
    let n = (pkgs - entries) / 4;
    for _ in 0..c.exports {
        let first = r.int()?;
        let total = r.count()? + r.count()? + r.count()? + r.count()?;
        ensure((first == -1 && total == 0) || (first >= 0 && first as usize + total <= n), "dependency range")?;
    }
    for _ in 0..n {
        ensure(r.object(c)? != 0, "null dependency")?;
    }
    Ok(())
}

/// A Niagara-only package whose header, dependencies, exports and footer are the shape proven, then its observations.
fn validated(b: &[u8], s: &Schema, scripts: &HashMap<u64, (String, String)>) -> Res<Observations> {
    let mut r = Reader { b, o: 0 };
    ensure(r.u32()? == 0, "version")?;
    let pos = r.count()?;
    r.skip(8)?;
    ensure(r.u32()? == 0x8000_2200, "flags")?;
    r.skip(4)?;
    let [h, im, ex, bu, dh, de, pk] = [r.count()?, r.count()?, r.count()?, r.count()?, r.count()?, r.count()?, r.count()?];
    ensure([52, h, im, ex, bu, dh, de, pk, pos, b.len()].is_sorted() && ex < bu && (ex - im) % 8 == 0 && (bu - ex) % 72 == 0, "offsets")?;
    let c = Context { schema: s, names: package_names(b).ok_or("names")?.len(), imports: (ex - im) / 8, exports: (bu - ex) / 72 };
    dependencies(b, &c, bu, dh, de, pk)?;
    let mut cursor = pos;
    for e in b[ex..bu].chunks_exact(72) {
        let mut item = Reader { b: e, o: 0 };
        ensure(item.long()? == cursor - pos, "discontinuous export")?;
        let n = item.long()?;
        ensure(n >= 2 && n <= b.len() - cursor, "export size")?;
        cursor += n;
        let (class, _) = word(e, 32).and_then(|id| scripts.get(&id)).ok_or("unresolved class")?;
        ensure(class.starts_with("Niagara") && class != "NiagaraComponent", "other class")?;
        ensure(e[40..48] == [255; 8], "inherited")?;
        ensure(num(e, 64)? & 16 == 0, "CDO")?;
    }
    ensure(b[cursor..] == [193, 131, 42, 158], "trailing bytes")?;
    emitters(b, s, scripts)
}

fn emitters(b: &[u8], s: &Schema, scripts: &HashMap<u64, (String, String)>) -> Res<Observations> {
    let names = package_names(b).ok_or("names")?;
    let pos = num(b, 4).map_err(|_| "header")?;
    let ex = num(b, 32).map_err(|_| "exports")?;
    let im = num(b, 28).map_err(|_| "imports")?;
    let end = num(b, 36).map_err(|_| "bundles")?;
    ensure(im <= ex && ex < end && end <= pos && pos < b.len() && (end - ex) % 72 == 0, "order")?;
    let n = (end - ex) / 72;
    let c = Context { schema: s, names: names.len(), imports: (ex - im) / 8, exports: n };
    let rows: Vec<_> = b[ex..end].chunks_exact(72).collect();
    let mut found = vec![];
    let mut paths = vec![];
    let mut curves = HashMap::new();
    for (i, e) in rows.iter().enumerate() {
        let (class, md) = word(e, 32).and_then(|id| scripts.get(&id)).ok_or("unresolved class")?;
        let mut path = vec![];
        let mut at = *e;
        loop {
            ensure(path.len() < 64, "outer")?;
            let mut r = Reader { b: at, o: 16 };
            let name = names.get(r.count()?).ok_or("export name")?;
            let number = r.count()?;
            path.push(if number == 0 { name.clone() } else { format!("{name}_{}", number - 1) });
            let id = word(at, 24).ok_or("outer")?;
            if id == u64::MAX {
                break;
            }
            at = rows.get(usize::try_from(id).map_err(|_| "outer index")?).ok_or("outer index")?;
        }
        path.reverse();
        let p = path.join("/");
        paths.push(p.clone());
        if class != "NiagaraEmitter" && !class.ends_with("Curve") {
            continue;
        }
        ensure(md == "/Script/Niagara" && s.matches_module(class, md), "module")?;
        let mut r = Reader { b: e, o: 0 };
        let start = r.long()?.checked_add(pos).ok_or("start")?;
        let stop = r.long()?.checked_add(start).ok_or("stop")?;
        let mut cur = Reader { b: b.get(start..stop).ok_or("serial")?, o: 0 };
        if class != "NiagaraEmitter" {
            TABLES.take();
            let good = cur.fields(&c, class, 0).is_ok() && cur.u32() == Ok(0) && cur.o == cur.b.len();
            let ts = TABLES.take();
            let curve = Curve { order: i, bytes: cur.b.to_owned(), tables: good.then_some(ts) };
            ensure(curves.insert(p, curve).is_none(), "duplicate curve")?;
            continue;
        }
        WALK.set(Some((vec![], vec![])));
        let answer = cur.fields(&c, class, 0);
        let (_, flags) = WALK.take().ok_or("walk")?;
        answer?;
        ensure(cur.u32()? == 0 && cur.o == cur.b.len(), "emitter tail")?;
        for (suffix, zero, v) in flags {
            found.push((i, (format!("{p}{suffix}"), zero, v)));
        }
    }
    Ok(Observations { paths, flags: found, curves })
}

fn compare_curve(name: &str, m: &Curve, g: &Curve) -> Res<Option<String>> {
    let ts = m.tables.as_ref().ok_or("curve parse mod")?;
    ensure(Some(ts) == g.tables.as_ref() && !ts.is_empty(), "curve schema")?;
    let mut pos = 0;
    for (index, _, range) in ts {
        ensure(m.bytes.get(pos..range.start) == g.bytes.get(pos..range.start) && m.bytes.len() >= range.end && g.bytes.len() >= range.end, "curve intervening bytes")?;
        pos = range.end;
        let a = &m.bytes[range.clone()];
        let b = &g.bytes[range.clone()];
        if a == b {
            continue;
        }
        ensure(a.chunks_exact(4).chain(b.chunks_exact(4)).all(|v| f32::from_le_bytes([v[0], v[1], v[2], v[3]]).is_finite()), "curve float")?;
        let unique = |hay: &[u8], x: &[u8]| hay.windows(x.len()).filter(|v| *v == x).take(2).count() == 1;
        if !unique(&m.bytes, a) || !unique(&g.bytes, b) {
            return Ok(Some(format!("{name}[{index}] could not be found once in both files")));
        }
    }
    ensure(m.bytes.get(pos..) == g.bytes.get(pos..), "curve tail changed")?;
    Ok(None)
}

/// The update's first refusal of the mod's file against the game's, None when it would carry an edit (left to the tool).
fn mismatch(a: &Observations, b: &Observations) -> Res<Option<String>> {
    for rows in [a, b] {
        let keys: std::collections::HashSet<_> = rows.paths.iter().collect();
        ensure(keys.len() == rows.paths.len(), "duplicate path")?;
    }
    if let Some(p) = a.paths.iter().find(|p| !b.paths.contains(p)) {
        return Ok(Some(format!("{p}{GONE}")));
    }
    let left: HashMap<_, _> = a.flags.iter().map(|(_, (p, z, v))| (p, (*z, *v))).collect();
    ensure(left.len() == a.flags.len(), "duplicate emitter")?;
    for (i, (p, z, v)) in &b.flags {
        let Some(&(other, value)) = left.get(p) else { continue };
        if (other, value) == (*z, *v) {
            continue;
        }
        let field = if other == *z { "Value" } else { "IsZero" };
        let mut before: Vec<_> = b.curves.iter().filter(|(_, g)| g.order < *i).collect();
        before.sort_by_key(|(_, g)| g.order);
        for (name, curve) in before {
            let Some(m) = a.curves.get(name) else { continue };
            if m.bytes != curve.bytes {
                if let Some(reason) = compare_curve(name, m, curve)? {
                    return Ok(Some(reason));
                }
            }
        }
        return Ok(Some(format!("{p}.{field} changed outside a value table")));
    }
    Ok(None)
}

const ATLAS: &str = "CurveLinearColorAtlas";
const TEXTURE: &str = "Texture2D";
const NO_ATLAS: &str = "not a curve atlas";

/// What the update does with one Niagara file, told from the original packages.
#[derive(Debug, PartialEq)]
pub(crate) enum Effect {
    /// left out for this reason, unless other mappings might carry it
    Refused { why: String, try_older: bool },
    /// a curve atlas: the game's package with the mod's pixels, and whether any differ
    Atlas { bytes: Vec<u8>, edits: usize },
}

/// The mappings a list of mods has its Niagara files told with: the newest from before today's, and today's.
pub(crate) struct Effects {
    old: Arc<Schema>,
    now: Arc<Schema>,
}

impl Effects {
    pub(crate) fn load(old: &Path, now: &Path) -> Res<Effects> {
        ensure([old, now].iter().all(|p| proven(p)), "an engine not proven")?;
        let (old, now) = std::thread::scope(|s| {
            let old = s.spawn(|| Schema::kept(old));
            let now = Schema::kept(now);
            (old.join(), now)
        });
        Ok(Effects { old: old.map_err(|_| "the older mappings")??, now: now? })
    }

    pub(crate) fn tell(&self, atlas: bool, m: &[u8], g: &[u8], scripts: &HashMap<u64, (String, String)>) -> Res<Effect> {
        if atlas {
            return self.atlas(m, g, scripts);
        }
        let a = validated(m, &self.old, scripts)?;
        ensure(!a.flags.is_empty(), "no emitter")?;
        let why = mismatch(&a, &validated(g, &self.now, scripts)?)?.ok_or("an edit to carry")?;
        Ok(Effect::Refused { try_older: !why.ends_with(GONE), why })
    }

    /// Only an atlas whose properties are the game's: its pixels, the data after them, are the mod's colors.
    fn atlas(&self, m: &[u8], g: &[u8], scripts: &HashMap<u64, (String, String)>) -> Res<Effect> {
        type Import = (u64, String);
        let one = |b: &[u8], s: &Schema, ty: &str| -> Res<(Package, usize, Vec<Import>)> {
            let p = Package::read(b)?;
            let [e] = &p.exports[..] else { return Err("an atlas of more than one export".into()) };
            let (class, module) = scripts.get(&e.class).ok_or("unresolved class")?;
            ensure(class == ty && module == "/Script/Engine" && s.matches_module(class, module), NO_ATLAS)?;
            // a texture's values are never carried, so all to know of them is where they end
            let tagged = ty == TEXTURE && p.flags == crate::xtra_zen::TAGGED;
            ensure((tagged || p.flags == 0x8000_2200) && e.outer == u64::MAX && e.super_index == u64::MAX && e.flags & 16 == 0, "an atlas header")?;
            if tagged {
                let end = crate::xtra_scan_pass::tagged_to(&e.data, &p.names.names)?.1;
                ensure(end < e.data.len(), "an atlas's end")?;
                return Ok((p, end, vec![]));
            }
            // exactly the fields whose values were proven: any other could sit beside the pixels
            ensure(ty != ATLAS || e.data.starts_with(&ATLAS_FIELDS), "an atlas's fields")?;
            let mut r = Reader { b: &e.data, o: 0 };
            r.fields(&Context { schema: s, names: p.names.names.len(), imports: p.imports.len(), exports: 1 }, ty, 0)?;
            ensure(r.u32()? == 0 && r.o < e.data.len(), "an atlas's end")?;
            // a package's list can be in another order in the mod
            let imports = p.imports.iter().map(|&i| {
                if i >> 62 != 2 { return Ok((i, String::new())) }
                let at = (i >> 32) as usize & 0x3fff_ffff;
                let hash = p.public_hashes.get((i & 0xffff_ffff) as usize).ok_or("an import")?;
                // the tool writes C_1_701 whole where the game's cook keeps the 701 as a number
                let name = joined(&p.imported.names.get(at).ok_or("an import")?.text, *p.imported_numbers.get(at).ok_or("an import")?);
                Ok((*hash, name.to_ascii_lowercase()))
            }).collect::<Res<_>>()?;
            let end = r.o;
            Ok((p, end, imports))
        };
        let fields = |s: &Schema| s.cache.get(ATLAS).map(|f| [0u32, 1, 2, 3, 11, 12].map(|i| f.get(&i).cloned()));
        ensure(fields(&self.old).is_some_and(|f| f.iter().all(Option::is_some)) && fields(&self.old) == fields(&self.now), "an atlas's class changed")?;
        // the pixel format and the end of the list of formats, each a place in the package's own name map
        let format = |p: &Names, b: &[u8]| -> Option<[(String, u32); 2]> {
            let word = |at: usize| Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?));
            let name = |at: usize| Some((p.names.get(word(at)? as usize)?.text.clone(), word(at + 4)?));
            Some([name(12)?, name(b.len().checked_sub(8)?)?])
        };
        // a plain texture in an atlas's place: the tool takes its pixels apart, and an atlas's not, so the two never match
        if let Some((t, at, _)) = match one(m, &self.old, TEXTURE) { Err(e) if e == NO_ATLAS => None, told => Some(told.map_err(|e| format!("a texture in an atlas's place: {e}"))?) } {
            let (g, end, _) = one(g, &self.now, ATLAS)?;
            let named = |p: &Package| p.name_of(p.exports[0].name);
            let (a, b) = (&t.exports[0].data[at..], &g.exports[0].data[end..]);
            // one it cannot take apart is compared whole: of the atlas's length, only one laid out as the atlas is told
            let apart = a.len() != b.len() || a.len() > PIXELS_AT + 24 && a[..12] == b[..12] && a[20..PIXELS_AT] == b[20..PIXELS_AT] && a[a.len() - 24..a.len() - 8] == b[b.len() - 24..b.len() - 8] && format(&t.names, a).is_some_and(|f| Some(f) == format(&g.names, b));
            if let Some(name) = named(&t).filter(|n| apart && named(&g).as_ref() == Some(n)) {
                return Ok(Effect::Refused { why: format!("{name} has data UAssetTool does not read"), try_older: false });
            }
            return Err("a texture in an atlas's place, laid out unlike it".into());
        }
        let ((m, at, mine), (mut g, end, theirs)) = (one(m, &self.old, ATLAS)?, one(g, &self.now, ATLAS)?);
        ensure(m.own_name() == g.own_name(), "an atlas of another name")?;
        ensure(mine == theirs, "an atlas of other curves")?;
        // where the pixels lie: the game's list stays, so the mod's must say the same
        ensure(m.bulk == g.bulk, "an atlas whose bulk data lies elsewhere")?;
        let (from, to) = (&m.exports[0].data, &mut g.exports[0].data);
        ensure(from.len() == to.len() && at == end && from[..at] == to[..end], "an atlas with other properties")?;
        let mine = format(&m.names, &from[at..]).filter(|[format, end]| format.0.starts_with("PF_") && format.1 == 0 && *end == ("None".to_string(), 0)).ok_or("an atlas's pixel format")?;
        ensure(format(&g.names, &from[at..]).as_ref() == Some(&mine), "an atlas whose names lie elsewhere in the game's")?;
        let edits = usize::from(from[at..] != to[end..]);
        to.copy_from_slice(from);
        Ok(Effect::Atlas { bytes: g.write()?, edits })
    }
}

/// Where a texture's pixels begin after its properties, with a format named as long as an atlas's: flags, sizes, and the format's name.
const PIXELS_AT: usize = 85;

/// An unversioned header of fields 0 to 3, then 11 and 12.
const ATLAS_FIELDS: [u8; 4] = [0, 8, 7, 5];

fn proven(p: &Path) -> bool {
    p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(ENGINE))
}

// ---- which exports today's mappings do not read ----

/// Reads whole Niagara systems with one USMAP.
pub(crate) struct Systems {
    schema: Schema,
}

impl Systems {
    pub(crate) fn read(usmap: &Path) -> Res<Systems> {
        ensure(usmap.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(ENGINE)), "another engine's mappings")?;
        Ok(Systems { schema: Schema::read(usmap)? })
    }

    /// A system package's export count and the exports the tool leaves raw. An error: a shape not proven, left to the tool.
    pub(crate) fn raw(&self, b: &[u8], scripts: &HashMap<u64, (String, String)>) -> Res<(usize, Vec<usize>)> {
        let s = &self.schema;
        let mut r = Reader { b, o: 0 };
        ensure(r.u32()? == 0, "version")?;
        let begin = r.count()?;
        r.skip(8)?;
        ensure(r.u32()? == 0x8000_2200, "flags")?;
        r.skip(4)?;
        let [h, im, ex, bu, dh, de, pk] = [r.count()?, r.count()?, r.count()?, r.count()?, r.count()?, r.count()?, r.count()?];
        ensure([52, h, im, ex, bu, dh, de, pk, begin, b.len()].is_sorted() && ex < bu && (ex - im) % 8 == 0 && (bu - ex) % 72 == 0, "offsets")?;
        let c = Context { schema: s, names: package_names(b).ok_or("names")?.len(), imports: (ex - im) / 8, exports: (bu - ex) / 72 };
        dependencies(b, &c, bu, dh, de, pk)?;
        let (mut at, mut system, mut raw) = (begin, false, Vec::new());
        for (i, e) in b[ex..bu].chunks_exact(72).enumerate() {
            let mut item = Reader { b: e, o: 0 };
            ensure(item.long()? == at - begin, "discontinuous export")?;
            let size = item.long()?;
            item.name(&c)?;
            ensure(size >= 2 && size <= b.len() - at, "export size")?;
            let mut cur = Reader { b: &b[at..at + size], o: 0 };
            at += size;
            let (class, module) = word(e, 32).and_then(|id| scripts.get(&id)).ok_or("unresolved class")?;
            ensure(e[40..48] == [255; 8], "inherited")?;
            ensure(num(e, 64)? & 16 == 0, "CDO")?;
            ensure(class.starts_with("Niagara") && class != "NiagaraComponent", "other class")?;
            ensure(s.matches_module(class, module), "module")?;
            system |= class == "NiagaraSystem";
            let read = cur.fields(&c, class, 0);
            TABLES.take();
            match read {
                Ok(()) => match cur.u32()? {
                    0 => {}
                    1 => cur.skip(16)?,
                    _ => return Err("guid".into()),
                },
                Err(e) if class == "NiagaraEmitter" && e == "outside-emitter-schema<-VersionedNiagaraEmitterData.ShowModeSetting<-NiagaraEmitter.VersionData" => {
                    raw.push(i);
                    continue;
                }
                Err(e) => return Err(e),
            }
            ensure(cur.o == size || matches!(class.as_str(), "NiagaraScript" | "NiagaraSystem" | "NiagaraSpriteRendererProperties"), "unexplained tail")?;
        }
        ensure(b[at..] == [193, 131, 42, 158], "trailing bytes")?;
        ensure(system, "no system")?;
        Ok(((bu - ex) / 72, raw))
    }
}

// ---- the route ----

/// The mod's packages by their own path and by their header name (Content/... mounts), without keys two packages claim.
fn mod_packages(toc: &Path, key: &[u8; 32]) -> Res<(Container, HashMap<String, (u32, String)>)> {
    let c = Container::open(toc, key)?;
    let files = c.files().ok_or("no file list")?;
    let open = crate::xtra_iostore_read::Borrowed::new(std::slice::from_ref(&c));
    use rayon::prelude::*;
    let named: Vec<_> = files
        .par_iter()
        .filter(|f| f.raw.to_ascii_lowercase().ends_with(".uasset"))
        .filter_map(|f| Some((f, lookup_key(&own_name(&c.read_entry(f.entry, key)?)?))))
        .collect();
    drop(open);
    let mut by_key: HashMap<String, Option<(u32, String)>> = HashMap::new();
    for (f, target) in named {
        for k in [lookup_key(&f.raw), target.clone()] {
            let seen = by_key.entry(k).or_insert_with(|| Some((f.entry, target.clone())));
            if seen.as_ref().is_some_and(|(e, _)| *e != f.entry) {
                *seen = None;
            }
        }
    }
    Ok((c, by_key.into_iter().filter_map(|(k, v)| Some((k, v?))).collect()))
}

/// The class id of each export.
pub(crate) fn class_ids(b: &[u8]) -> Option<Vec<u64>> {
    let (ex, end) = (num(b, 32).ok()?, num(b, 36).ok()?);
    let rows = b.get(ex..end).filter(|r| !r.is_empty() && r.len() % 72 == 0)?;
    rows.chunks_exact(72).map(|e| word(e, 32)).collect()
}


/// Whether a Zen package imports a script object the game no longer has.
pub(crate) fn names_a_dropped_class(b: &[u8], scripts: &HashSet<u64>) -> Option<bool> {
    let (im, end) = (num(b, 28).ok()?, num(b, 32).ok()?);
    let rows = b.get(im..end).filter(|r| r.len() % 8 == 0)?;
    Some(rows.chunks_exact(8).filter_map(|e| word(e, 0)).any(|i| i >> 62 == 1 && !scripts.contains(&i)))
}

/// How many of a mod's packages, or of `only` these, name a script object the game no longer has. None when one does not read.
pub(crate) fn dropped(paks: &Path, source: &Path, only: Option<&[String]>) -> Option<usize> {
    let key = aes_key();
    let c = Container::open(source, &key).ok()?;
    let scripts = script_ids(paks, &key)?;
    let only: Option<HashSet<String>> = only.map(|o| o.iter().map(|r| r.to_ascii_lowercase()).collect());
    let mut n = 0;
    for f in c.files()? {
        let rel = crate::xtra_unjudged::written_rel(&f.raw).to_ascii_lowercase();
        if rel.ends_with(".uasset") && only.as_ref().is_none_or(|o| o.contains(&rel)) {
            n += usize::from(names_a_dropped_class(&c.read_entry(f.entry, &key)?, &scripts)?);
        }
    }
    Some(n)
}

/// A Zen package's own name (/Game/... or /<Plugin>/...), from its name map.
fn own_name(b: &[u8]) -> Option<String> {
    let names = package_names(b)?;
    let (index, number) = (num(b, 8).ok()?, num(b, 12).ok()?);
    // a name of another batch, or a number an FName cannot hold, is no name of this package
    if index >> 30 != 0 || number > i32::MAX as usize {
        return None;
    }
    let own = names.get(index)?;
    own.starts_with('/').then(|| if number == 0 { own.clone() } else { format!("{own}_{}", number - 1) })
}

/// Per rel, the refusal the update would give, proven from the original packages, or None for UAssetTool (all None when unreadable).
pub(crate) fn refusals(paks: &Path, old_usmap: &Path, now_usmap: &Path, mod_utoc: &Path, rels: &[String]) -> Vec<Option<String>> {
    if !proven(old_usmap) || !proven(now_usmap) {
        return vec![];
    }
    let key = aes_key();
    let setup = || -> Res<_> {
        let (old, now) = (Schema::kept(old_usmap)?, Schema::kept(now_usmap)?);
        let scripts = classes(paks, &key).ok_or("script classes")?;
        let stock = Index::stock(paks, &key)?;
        let (container, packages) = mod_packages(mod_utoc, &key)?;
        Ok((old, now, scripts, stock, container, packages))
    };
    let Ok((old, now, scripts, stock, container, packages)) = setup() else { return vec![] };
    use rayon::prelude::*;
    rels.par_iter()
        .map(|rel| {
            let name = rel.rsplit('/').next().unwrap_or("").to_ascii_lowercase();
            if name.starts_with("curveatlas_") {
                return None;
            }
            let (entry, target) = packages.get(&lookup_key(&format!("{rel}.uasset")))?;
            // the game's copy by the package's own name; a different game package at the mod's raw path is unsure
            let raw = lookup_key(&format!("{rel}.uasset"));
            if raw != *target && stock.has(&raw) {
                return None;
            }
            let m = container.read_entry(*entry, &key)?;
            let a = validated(&m, &old, &scripts).ok()?;
            if a.flags.is_empty() {
                return None;
            }
            let g = stock.package(target, &key)?;
            let b = validated(&g, &now, &scripts).ok()?;
            mismatch(&a, &b).ok()?
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_numbered_package_keeps_its_number() {
        let mut p = crate::xtra_zen::tests::sample();
        assert_eq!(own_name(&p.write().unwrap()).as_deref(), Some("/Game/M/MI_A"));
        p.name = 2 << 32;
        assert_eq!(own_name(&p.write().unwrap()).as_deref(), Some("/Game/M/MI_A_1"));
        p.name = 1 << 30;
        assert_eq!(own_name(&p.write().unwrap()), None, "a name of another batch");
        p.name = 0x8000_0001 << 32;
        assert_eq!(own_name(&p.write().unwrap()), None, "a number past an FName's");
    }

    #[test]
    fn names_are_read_with_their_lengths_and_latin1() {
        // count 2, 3 string bytes, hash version, two hashes, two headers, then the strings
        let mut b = vec![2, 0, 0, 0, 3, 0, 0, 0];
        b.extend([0u8; 8]);
        b.extend([0u8; 16]);
        b.extend([0, 1, 0, 2]);
        b.extend([b'A', 0xE9, b'C']);
        let mut o = 0;
        assert_eq!(name_batch(&b, &mut o), Some(vec!["A".to_string(), "\u{e9}C".to_string()]));
        assert_eq!(o, b.len());
        assert_eq!(name_batch(&b[..b.len() - 1], &mut 0), None, "a short string table is not read");
    }

    #[test]
    fn a_refusal_is_given_only_for_a_path_the_game_lost_or_a_flag_changed() {
        let obs = |paths: &[&str], flags: Vec<(usize, Flag)>| Observations { paths: paths.iter().map(|p| p.to_string()).collect(), flags, curves: HashMap::new() };
        let game = obs(&["Sys", "Sys/Emitter"], vec![(1, ("Sys/Emitter[0].Value.bScaleSpawnCountEnemy".into(), true, None))]);
        let gone = obs(&["Sys", "Sys/Emitter", "Sys/Extra"], vec![]);
        assert_eq!(mismatch(&gone, &game).unwrap().as_deref(), Some("Sys/Extra is gone from the game's file"));
        let flipped = obs(&["Sys", "Sys/Emitter"], vec![(1, ("Sys/Emitter[0].Value.bScaleSpawnCountEnemy".into(), false, Some(1)))]);
        assert_eq!(mismatch(&flipped, &game).unwrap().as_deref(), Some("Sys/Emitter[0].Value.bScaleSpawnCountEnemy.IsZero changed outside a value table"));
        let value = obs(&["Sys", "Sys/Emitter"], vec![(1, ("Sys/Emitter[0].Value.bScaleSpawnCountEnemy".into(), true, Some(1)))]);
        assert!(mismatch(&value, &game).unwrap().unwrap().ends_with(".Value changed outside a value table"));
        assert_eq!(mismatch(&game, &game).unwrap(), None, "the same flags: an edit the tool carries, not a refusal");
        let twice = obs(&["Sys", "Sys"], vec![]);
        assert!(mismatch(&twice, &game).is_err(), "a duplicate path declines");
    }

    #[test]
    fn an_atlas_takes_only_the_mods_pixels_onto_the_games_own_package() {
        let fields: Fields = [0, 1, 2, 3, 11, 12].map(|i| (i, (format!("F{i}"), if i == 1 { "Bool" } else { "UInt32" }.to_string()))).into();
        let schema = |fields: Fields| Arc::new(Schema {
            structs: Arc::new([(ATLAS.into(), (None, 13, vec![]))].into()), gone: HashSet::new(), modules: HashMap::new(), cache: [(ATLAS.to_string(), fields)].into(), ambiguous: Default::default(), effect_names: None,
        });
        let told = Effects { old: schema(fields.clone()), now: schema(fields.clone()) };
        let scripts: HashMap<u64, (String, String)> = [((1 << 62) | 5, (ATLAS.to_string(), "/Script/Engine".to_string())), ((1 << 62) | 7, ("Texture2D".to_string(), "/Script/Engine".to_string()))].into();
        let game = {
            let mut p = crate::xtra_zen::tests::sample();
            p.flags = 0x8000_2200;
            p.exports.truncate(1);
            p.exports[0].outer = u64::MAX;
            // four values, two more, no GUID, then the pixels
            p.names = crate::xtra_zen::tests::names(&["/Game/M/MI_A", "MI_A", "PF_B8G8R8A8", "None"]);
            let name = |i: u64| i.to_le_bytes();
            p.exports[0].data = [&ATLAS_FIELDS[..], &[1, 0, 0, 0, 1, 2, 0, 0, 0, 3, 0, 0, 0, 4, 0, 0, 0, 5, 0, 0, 0], &[0; 16], &name(2), &[9; 16], &name(3)].concat();
            p.bundles = vec![[0, 0], [0, 1]];
            p.dep_headers = vec![[0, 0, 0, 0, 1]];
            p
        };
        let with = |change: &dyn Fn(&mut Package)| { let mut p = game.clone(); change(&mut p); p };
        let tell = |m: &Package| told.tell(true, &m.write().unwrap(), &game.write().unwrap(), &scripts);
        assert_eq!(tell(&game), Ok(Effect::Atlas { bytes: game.write().unwrap(), edits: 0 }));
        let last = game.exports[0].data.len() - 9;
        let painted = with(&|p| p.exports[0].data[last] = 1);
        // the header of an older cook is not carried
        let older = with(&|p| { p.exports[0].data[last] = 1; p.cooked_header_size = 5 });
        assert_eq!(tell(&older), Ok(Effect::Atlas { bytes: painted.write().unwrap(), edits: 1 }));
        let numbered = with(&|p| { p.imported.names[0].text = "/Game/T/T_B".into(); p.imported_numbers[0] = 702 });
        let whole = with(&|p| p.imported.names[0].text = "/Game/T/T_B_701".into());
        let onto = |m: &Package| told.tell(true, &m.write().unwrap(), &numbered.write().unwrap(), &scripts);
        assert_eq!(onto(&whole), Ok(Effect::Atlas { bytes: numbered.write().unwrap(), edits: 0 }));
        assert_eq!(onto(&game), Err("an atlas of other curves".into()));
        for (why, bad) in [
            ("an atlas with other properties", with(&|p| p.exports[0].data[4] = 2)),
            ("an atlas with other properties", with(&|p| p.exports[0].data.push(0))),
            ("an atlas's end", with(&|p| p.exports[0].data[25] = 1)),
            ("an atlas's fields", with(&|p| p.exports[0].data[0] = 1)),
            ("not a curve atlas", with(&|p| p.exports[0].class = (1 << 62) | 7)),
            ("an atlas of other curves", with(&|p| p.imported.names[0].text = "/Game/T/T_C".into())),
            ("an atlas of other curves", with(&|p| p.public_hashes[1] = 13)),
            ("an atlas header", with(&|p| p.flags = 0x8000_2000)),
            ("an atlas whose bulk data lies elsewhere", with(&|p| p.bulk = [&40u64.to_le_bytes()[..], &[0; 40]].concat())),
            ("an atlas's pixel format", with(&|p| p.names.names.swap(2, 3))),
            ("an atlas whose names lie elsewhere in the game's", with(&|p| { p.names.names.swap(1, 2); p.exports[0].name = 2; p.exports[0].data[41] = 1 })),
        ] {
            assert_eq!(tell(&bad), Err(why.to_string()));
        }
        let mut both = Effects { old: schema(fields.clone()), now: told.now.clone() };
        let old = Arc::get_mut(&mut both.old).unwrap();
        Arc::get_mut(&mut old.structs).unwrap().insert(TEXTURE.into(), (None, 13, vec![]));
        old.cache.insert(TEXTURE.into(), fields.clone());
        let texture = |more: &[u8]| with(&|p| { p.exports[0].class = (1 << 62) | 7; p.exports[0].data.extend(more) });
        let plain = |m: &Package| both.tell(true, &m.write().unwrap(), &game.write().unwrap(), &scripts);
        assert_eq!(plain(&texture(&[0; 4])), Ok(Effect::Refused { why: "MI_A has data UAssetTool does not read".into(), try_older: false }));
        assert_eq!(plain(&texture(&[])), Err("a texture in an atlas's place, laid out unlike it".into()));
        // the same with values that name themselves: none here, then no GUID
        let tagged = |more: &[u8]| with(&|p| { p.flags = crate::xtra_zen::TAGGED; p.exports[0].class = (1 << 62) | 7; p.exports[0].data = [&3u64.to_le_bytes()[..], &[0; 4], more].concat() });
        assert_eq!(plain(&tagged(&[1; 9])), Ok(Effect::Refused { why: "MI_A has data UAssetTool does not read".into(), try_older: false }));
        assert_eq!(plain(&tagged(&[1; 44])), Err("a texture in an atlas's place, laid out unlike it".into()));
        let real = |p: &Package, format: u64, pixel: u8| [&[0; 12][..], &format.to_le_bytes(), &[7; PIXELS_AT - 20], &[pixel; 32], &[8; 16], &(p.names.names.iter().position(|n| n.text == "None").unwrap() as u64).to_le_bytes()].concat();
        let sized = with(&|p| { p.exports[0].data.truncate(25 + 4); p.exports[0].data.extend(real(&game, 2, 1)) });
        let onto = |m: &Package| both.tell(true, &m.write().unwrap(), &sized.write().unwrap(), &scripts);
        assert_eq!(onto(&tagged(&real(&game, 2, 5))), Ok(Effect::Refused { why: "MI_A has data UAssetTool does not read".into(), try_older: false }), "of one length");
        assert_eq!(onto(&tagged(&real(&game, 1, 5))), Err("a texture in an atlas's place, laid out unlike it".into()), "another format");
        assert_eq!(plain(&tagged(&[])), Err("a texture in an atlas's place: an atlas's end".into()));
        let mut other = fields;
        other.insert(12, ("F12".into(), "Float".into()));
        let changed = Effects { old: schema(other), now: told.now.clone() };
        assert_eq!(changed.tell(true, &game.write().unwrap(), &game.write().unwrap(), &scripts), Err("an atlas's class changed".into()));
    }

    #[test]
    fn a_damaged_or_foreign_package_is_declined() {
        let schema = Schema { structs: Arc::default(), gone: HashSet::new(), modules: HashMap::new(), cache: HashMap::new(), ambiguous: Default::default(), effect_names: None };
        let scripts = HashMap::new();
        assert!(validated(&[], &schema, &scripts).is_err());
        let mut versioned = vec![0u8; 64];
        versioned[0] = 1;
        assert_eq!(validated(&versioned, &schema, &scripts).err().as_deref(), Some("version"));
        let mut flags = vec![0u8; 64];
        flags[4] = 52;
        assert_eq!(validated(&flags, &schema, &scripts).err().as_deref(), Some("flags"));
    }
}
