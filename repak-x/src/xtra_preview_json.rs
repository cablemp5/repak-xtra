//! A package's objects as the JSON the preview kit's reader writes. Anything not known for sure is an error, and that reader answers instead.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use crate::xtra_asset_read::{Pkg, Scripts, Target};
use crate::xtra_iostore_read::{ChunkId, Container, Index};
use crate::xtra_usmap_diff::{flat, Enums, Structs};

pub(crate) type Res<T> = Result<T, String>;

pub(crate) fn no<T>(why: impl Into<String>) -> Res<T> {
    Err(why.into())
}

// ---- the files ----

/// The game's containers and a mod's over them. Each package is read once.
pub(crate) struct Files {
    pub(crate) game: Arc<Index>,
    pub(crate) mods: Option<Index>,
    pub(crate) key: [u8; 32],
    read: Mutex<HashMap<String, Slot>>,
    heads: Mutex<HashMap<String, HeadSlot>>,
    /// bytes of packages and headers kept or being read
    held: AtomicU64,
}

/// More than the packages of any real preview, so one that needs more is left to the kit's own reader.
const HELD_MAX: u64 = 1 << 30;

type Slot = Arc<OnceLock<Option<Arc<Package>>>>;
type HeadSlot = Arc<OnceLock<Option<Arc<Head>>>>;

/// A package's bytes and the chunk they are.
pub(crate) struct Package {
    pub(crate) chunk: ChunkId,
    pub(crate) bytes: Vec<u8>,
}

/// What a package's header says of its objects, for those of other packages that refer to them.
pub(crate) struct Head {
    pub(crate) name: String,
    /// each one's name, class and outer
    pub(crate) exports: Vec<(String, Target, Target)>,
    hashes: Vec<u64>,
    pub(crate) imported: Vec<String>,
}

fn fits(held: &AtomicU64, more: u64) -> bool {
    held.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |h| h.checked_add(more).filter(|h| *h <= HELD_MAX)).is_ok()
}

fn key_of(path: &str) -> String {
    crate::xtra_iostore_read::lookup_key(path)
}

impl Files {
    pub(crate) fn new(game: Arc<Index>, mods: Option<Index>, key: [u8; 32]) -> Files {
        Files { game, mods, key, read: Mutex::default(), heads: Mutex::default(), held: AtomicU64::new(0) }
    }

    /// The container that has a package, the mod's before the game's.
    pub(crate) fn at(&self, path: &str) -> Option<(&Container, u32)> {
        self.mods.iter().chain([&*self.game]).find_map(|index| index.place(path).map(|(c, e)| (&index.containers()[c], e)))
    }

    pub(crate) fn package(&self, path: &str) -> Option<Arc<Package>> {
        let slot = self.read.lock().unwrap_or_else(|e| e.into_inner()).entry(key_of(path)).or_default().clone();
        slot.get_or_init(|| {
            let (c, e) = self.at(path)?;
            if !fits(&self.held, c.entry_len(e)?) {
                return None;
            }
            Some(Arc::new(Package { chunk: c.chunk_id(e)?, bytes: c.read_entry(e, &self.key)? }))
        })
        .clone()
    }

    /// The part of a package that is stored beside it: kind 2 its bulk data, 3 the optional part. None: it has none.
    pub(crate) fn beside(&self, chunk: &ChunkId, kind: u8, from: u64, len: u64) -> Res<Option<Vec<u8>>> {
        let mut id = *chunk;
        id[11] = kind;
        let all = self.game.containers().iter().chain(self.mods.iter().flat_map(|m| m.containers()));
        let Some((c, e)) = all.rev().find_map(|c| Some((c, c.entry_of(&id)?))) else { return Ok(None) };
        c.read_entry_range(e, from, len, &self.key).map(Some).ok_or_else(|| "data beside a package that does not read".into())
    }

    pub(crate) fn head(&self, path: &str) -> Option<Arc<Head>> {
        let slot = self.heads.lock().unwrap_or_else(|e| e.into_inner()).entry(key_of(path)).or_default().clone();
        slot.get_or_init(|| {
            let (c, e) = self.at(path)?;
            let mut b = c.read_entry_range(e, 0, c.entry_len(e)?.min(65536), &self.key)?;
            let len = crate::xtra_iostore_read::header_len(&b)?;
            if !fits(&self.held, len as u64) {
                return None;
            }
            if len > b.len() {
                b = c.read_entry_range(e, 0, len as u64, &self.key)?;
            }
            Head::of(&b).map(Arc::new)
        })
        .clone()
    }
}

impl Head {
    fn of(b: &[u8]) -> Option<Head> {
        let pkg = Pkg::head(b)?;
        let exports = u32::from_le_bytes(b.get(32..36)?.try_into().ok()?) as usize;
        // an export's own hash, by which other packages find it, is at 56 of its 72 bytes
        let hash = |i: usize| Some(u64::from_le_bytes(b.get(exports + i * 72 + 56..exports + i * 72 + 64)?.try_into().ok()?));
        let hashes = (0..pkg.exports.len()).map(hash).collect::<Option<_>>()?;
        Some(Head { exports: pkg.exports.iter().map(|e| (e.name.clone(), e.class, e.outer)).collect(), hashes, name: pkg.name, imported: pkg.imported })
    }

    fn with(&self, hash: u64) -> Option<usize> {
        self.hashes.iter().position(|h| *h == hash)
    }
}

// ---- what classes hold ----

/// A property's name as it is written, and its type as the mappings spell it.
type Prop = Option<(String, String)>;
type Props = Arc<Vec<Prop>>;

/// Today's mappings and the game's native objects.
pub(crate) struct Layouts {
    structs: Arc<Structs>,
    enums: Arc<Enums>,
    scripts: Arc<Scripts>,
    known: Mutex<HashMap<String, Option<Props>>>,
}

impl Layouts {
    pub(crate) fn new(structs: Arc<Structs>, enums: Arc<Enums>, scripts: Arc<Scripts>) -> Layouts {
        Layouts { structs, enums, scripts, known: Mutex::default() }
    }

    fn native(&self, name: &str) -> Res<Props> {
        let known = || self.known.lock().unwrap_or_else(|e| e.into_inner());
        let missing = || format!("{name} is not in the mappings");
        if let Some(had) = known().get(name) {
            return had.clone().ok_or_else(missing);
        }
        let found = self.structs.contains_key(name).then(|| {
            let mut all = Vec::new();
            for (i, (name, kind)) in flat(&self.structs, name) {
                let i = i as usize;
                if all.len() <= i {
                    all.resize(i + 1, None);
                }
                all[i] = Some((name.strip_suffix("[0]").map(str::to_string).unwrap_or(name), kind));
            }
            Arc::new(all)
        });
        known().insert(name.to_string(), found.clone());
        found.ok_or_else(missing)
    }
}

/// The files and the layouts: what reading any one package takes.
pub(crate) struct Assets {
    pub(crate) files: Files,
    pub(crate) layouts: Arc<Layouts>,
    /// what packages declare, by package and object
    declared: Mutex<HashMap<(String, usize), Props>>,
}

/// An object of a package, found by an index of another or its own.
pub(crate) struct Found {
    pub(crate) class: String,
    /// its names from the package down
    pub(crate) names: Vec<String>,
    pub(crate) package: String,
    /// None: a native object
    pub(crate) export: Option<usize>,
}

impl Found {
    /// "Class'Outer:Inner.Name'"
    fn full(&self) -> String {
        let mut s = format!("{}'", self.class);
        for (i, n) in self.names.iter().enumerate() {
            s.push_str(["", ":", "."][i.min(2)]);
            s.push_str(n);
        }
        s.push('\'');
        s
    }
}

impl Assets {
    pub(crate) fn new(files: Files, layouts: Arc<Layouts>) -> Assets {
        Assets { files, layouts, declared: Mutex::default() }
    }

    /// The game with a mod over it.
    pub(crate) fn over(game: &Arc<Index>, of_mod: Option<Index>, layouts: &Arc<Layouts>) -> Assets {
        Assets::new(Files::new(game.clone(), of_mod, crate::xtra_iostore_read::aes_key()), layouts.clone())
    }

    /// An object by where a header points. None: it points at nothing, or at what is not there.
    pub(crate) fn find(&self, head: &Head, t: Target) -> Res<Option<Found>> {
        match t {
            Target::None => Ok(None),
            Target::Gone(_) => no("a native object the game does not have"),
            Target::Script(id) => {
                let path = self.layouts.scripts.path(id).ok_or("a native object without a name")?;
                // the container does not tell a class from a struct or an enum. A default object is of the class it is named for
                let class = path.last().and_then(|n| n.strip_prefix("Default__")).unwrap_or("Class").to_string();
                Ok(Some(Found { class, names: path[1..].iter().map(ToString::to_string).collect(), package: path[0].to_string(), export: None }))
            }
            Target::Export(i) => self.export(head, i).map(Some),
            Target::Package(p, hash) => {
                let path = &head.imported[p];
                let Some(other) = self.files.head(path) else {
                    return if self.files.at(path).is_some() { no("a package that does not read") } else { Ok(None) };
                };
                other.with(hash).map(|i| self.export(&other, i)).transpose()
            }
        }
    }

    fn export(&self, head: &Head, i: usize) -> Res<Found> {
        let (mut names, mut at) = (Vec::new(), i);
        loop {
            let (name, _, outer) = &head.exports[at];
            names.push(name.clone());
            match outer {
                Target::Export(o) if names.len() < 64 => at = *o,
                Target::None => break,
                _ => return no("an object inside another package's"),
            }
        }
        names.reverse();
        Ok(Found { class: self.class(head, i)?, names, package: head.name.clone(), export: Some(i) })
    }

    /// The name of an export's class.
    pub(crate) fn class(&self, head: &Head, i: usize) -> Res<String> {
        match head.exports[i].1 {
            Target::Script(id) => self.layouts.scripts.name(id).map(str::to_string).ok_or_else(|| "a class without a name".into()),
            Target::Export(c) => Ok(head.exports[c].0.clone()),
            Target::Package(p, hash) => {
                let other = self.files.head(&head.imported[p]).ok_or("a class of a package that is not there")?;
                other.with(hash).map(|c| other.exports[c].0.clone()).ok_or_else(|| "a class its package does not have".into())
            }
            _ => no("an object without a class"),
        }
    }

    /// The properties of a class or struct, its own first and then its parents'.
    fn props(&self, head: &Head, t: Target, depth: u32) -> Res<Props> {
        let (path, i) = match t {
            Target::Script(id) => return self.layouts.native(self.layouts.scripts.name(id).ok_or("a class without a name")?),
            Target::Export(i) => (head.name.clone(), i),
            Target::Package(p, hash) => {
                let other = self.files.head(&head.imported[p]).ok_or("a class of a package that is not there")?;
                (head.imported[p].clone(), other.with(hash).ok_or("a class its package does not have")?)
            }
            _ => return no("a class that is nowhere"),
        };
        if depth > 8 {
            return no("classes above each other without end");
        }
        let declared = || self.declared.lock().unwrap_or_else(|e| e.into_inner());
        let key = (key_of(&path), i);
        if let Some(had) = declared().get(&key) {
            return Ok(had.clone());
        }
        let package = self.files.package(&path).ok_or("a class of a package that is not there")?;
        let mut w = Walk::new(self, &package)?;
        w.deep = depth + 1;
        let all = Arc::new(w.declared(i)?);
        declared().insert(key, all.clone());
        Ok(all)
    }

    /// Every object of a package.
    pub(crate) fn json(&self, path: &str) -> Res<String> {
        let package = self.files.package(path).ok_or("not there")?;
        let mut w = Walk::new(self, &package)?;
        let mut out = String::with_capacity(package.bytes.len());
        out.push('[');
        for i in 0..w.pkg.exports.len() {
            comma(&mut out, i);
            w.object(i, &mut out).map_err(|e| format!("{} at {}: {e}", w.pkg.exports[i].name, w.o))?;
            if out.len() > LONG {
                return no("too long");
            }
        }
        out.push(']');
        Ok(out)
    }

    /// Every object of a package for the app's own page, those of the `unseen` classes by name alone.
    pub(crate) fn page(&self, path: &str, unseen: &[&str]) -> Res<String> {
        let package = self.files.package(path).ok_or("not there")?;
        let mut w = Walk::new(self, &package)?;
        w.page = true;
        let mut out = String::from("{\"Package\":");
        quoted(&w.me.name, &mut out);
        out.push_str(",\"Objects\":[");
        for i in 0..w.pkg.exports.len() {
            comma(&mut out, i);
            let class = self.class(&w.me, i)?;
            field("Type", true, &mut out);
            quoted(&class, &mut out);
            field("Name", false, &mut out);
            quoted(&w.pkg.exports[i].name, &mut out);
            if let Target::Export(o) = w.me.exports[i].2 {
                field("Outer", false, &mut out);
                let _ = write!(out, "{o}");
            }
            if !unseen.contains(&&*class) {
                field("Properties", false, &mut out);
                w.own(i, &mut out).map_err(|e| format!("{} at {}: {e}", w.pkg.exports[i].name, w.o))?;
            }
            out.push('}');
            if out.len() > LONG {
                return no("too long");
            }
        }
        out.push_str("]}");
        Ok(out)
    }

    /// Whether a package has an object of a class with the package's own name, as the kit names its file by the object.
    pub(crate) fn one_of(&self, path: &str, class: &dyn Fn(&str) -> bool) -> Res<bool> {
        let head = self.files.head(path).ok_or("not there")?;
        let mut found = false;
        for i in 0..head.exports.len() {
            if class(&self.class(&head, i)?) {
                if found || !path.rsplit('/').next().is_some_and(|leaf| leaf.eq_ignore_ascii_case(&head.exports[i].0)) {
                    return no("a file named by its object");
                }
                found = true;
            }
        }
        Ok(found)
    }

    /// Only the vector parameters of each material instance in a package.
    pub(crate) fn vectors(&self, path: &str) -> Res<String> {
        let package = self.files.package(path).ok_or("not there")?;
        let mut w = Walk::new(self, &package)?;
        let mut out = String::from("[");
        for i in 0..w.pkg.exports.len() {
            if self.class(&w.me, i)? != "MaterialInstanceConstant" {
                continue;
            }
            w.start(i);
            let props = w.known(i)?;
            let mut found = None;
            w.run(&props, &mut |w, name, kind, zero| {
                let mut text = String::new();
                w.value(kind, zero, false, 0, &mut text)?;
                if name == "VectorParameterValues" {
                    found = Some(text);
                }
                Ok(())
            })?;
            let Some(found) = found else { continue };
            let first = out.len() - 1;
            comma(&mut out, first);
            field("Package", true, &mut out);
            quoted(&w.me.name, &mut out);
            field("Properties", false, &mut out);
            field("VectorParameterValues", true, &mut out);
            out.push_str(&found);
            out.push_str("}}");
        }
        out.push(']');
        Ok(out)
    }
}

// ---- writing ----

fn comma(out: &mut String, i: usize) {
    if i > 0 {
        out.push(',');
    }
}

fn quoted(s: &str, out: &mut String) {
    out.push_str(&serde_json::Value::from(s).to_string());
}

/// A field's name. The first one opens its object.
fn field(name: &str, first: bool, out: &mut String) {
    out.push(if first { '{' } else { ',' });
    quoted(name, out);
    out.push(':');
}

/// The shortest text that reads back as the same number.
fn float(v: impl Into<f64> + std::fmt::Debug + Copy, out: &mut String) {
    let wide: f64 = v.into();
    let _ = if wide.is_finite() { write!(out, "{v:?}") } else { write!(out, "\"{}\"", if wide.is_nan() { "NaN" } else if wide > 0.0 { "Infinity" } else { "-Infinity" }) };
}

/// The app's page gets every digit, as UAssetTool writes them. The kit's reader keeps a float and its fewest digits.
#[allow(clippy::cast_possible_truncation)]
fn decimal(v: f64, page: bool, out: &mut String) -> f32 {
    if page { float(v, out) } else { float(v as f32, out) }
    v as f32
}

fn inside<'a>(t: &'a str, open: &str) -> Option<&'a str> {
    t.strip_prefix(open)?.strip_suffix('>')
}

/// "K,V" at the first comma outside every <>
#[allow(clippy::string_slice)] // at a comma that was found in it
fn halves(t: &str) -> Option<(&str, &str)> {
    let mut depth = 0;
    for (i, c) in t.char_indices() {
        match c {
            '<' => depth += 1,
            '>' => depth -= 1,
            ',' if depth == 0 => return Some((&t[..i], &t[i + 1..])),
            _ => {}
        }
    }
    None
}

/// A structure the engine saves with its own code, as its fields in order: f a float, d a double, i an int, b a byte.
fn fixed(name: &str) -> Option<&'static [(&'static str, char)]> {
    Some(match name {
        "Vector" | "Vector_NetQuantize" | "Vector_NetQuantize10" | "Vector_NetQuantize100" | "Vector_NetQuantizeNormal" => &[("X", 'd'), ("Y", 'd'), ("Z", 'd')],
        "Vector3f" => &[("X", 'f'), ("Y", 'f'), ("Z", 'f')],
        "Vector2D" => &[("X", 'd'), ("Y", 'd')],
        "Vector2f" | "DeprecateSlateVector2D" => &[("X", 'f'), ("Y", 'f')],
        "Vector4" => &[("X", 'd'), ("Y", 'd'), ("Z", 'd'), ("W", 'd')],
        "Vector4f" => &[("X", 'f'), ("Y", 'f'), ("Z", 'f'), ("W", 'f')],
        "Rotator" => &[("Pitch", 'd'), ("Yaw", 'd'), ("Roll", 'd')],
        "IntPoint" | "IntVector2" => &[("X", 'i'), ("Y", 'i')],
        "IntVector" => &[("X", 'i'), ("Y", 'i'), ("Z", 'i')],
        "Color" => &[("B", 'b'), ("G", 'b'), ("R", 'b'), ("A", 'b')],
        "LinearColor" => &[("R", 'f'), ("G", 'f'), ("B", 'f'), ("A", 'f')],
        "FrameNumber" => &[("Value", 'i')],
        _ => return None,
    })
}

/// The others the engine saves with its own code, which are not read here.
const OWN: &str = " Box Box2D Box2f Box3f CapsuleShape ColorMaterialInput CompressedRichCurve DateTime ExpressionInput NavAgentSelector NameCurveKey StringCurveKey SimpleCurveKey ScalarMaterialInput \
VectorMaterialInput Vector2MaterialInput MaterialAttributesInput PerPlatformFrameRate PerPlatformFString PerQualityLevelInt \
PerQualityLevelFloat UintVector IntVector4 LevelSequenceObjectReferenceMap NiagaraVariableBase NiagaraDataChannelVariable NiagaraDataInterfaceGPUParamInfo \
MaterialLayersFunctionsTree MovieSceneEvalTemplatePtr MovieSceneEvaluationFieldEntityTree MovieSceneEvaluationKey MovieSceneEventParameters MovieSceneFloatChannel \
MovieSceneDoubleChannel MovieSceneFloatValue MovieSceneDoubleValue MovieSceneFrameRange MovieSceneSegment MovieSceneSegmentIdentifier MovieSceneSequenceID MovieSceneSequenceInstanceDataPtr \
MovieSceneSubSequenceTree MovieSceneSubSectionFieldData MovieSceneTimeWarpVariant MovieSceneTrackFieldData MovieSceneTrackIdentifier MovieSceneTrackImplementationPtr MidiEvent FontData FontCharacter \
Plane Plane4f Plane4d Quat4f Quat4d Rotator3f Rotator3d RawAnimSequenceTrack Spline Sphere Sphere3f Sphere3d SectionEvaluationDataTree Timespan Transform3f TwoVectors TypedParameter UniqueNetIdRepl \
Vector3d Vector4d ClothLODDataCommon ClothLODData ClothTetherData Matrix Matrix44f InstancedStruct InstancedStructContainer InstancedPropertyBag KeyHandleMap ShaderValueTypeHandle \
AnimationAttributeIdentifier AttributeCurve MarvelSoftObjectPath WeightedRandomSampler SkeletalMeshAreaWeightedTriangleSampler MovieSceneGenerationLedger ViewTargetBlendParams RawStructProperty ";

/// Structs inside structs: far deeper than any real one, and far from the end of a thread's stack.
const DEEP: u32 = 48;

/// The most text of an object: far more than any real one, as a few bytes of a package can stand for a lot of it.
const LONG: usize = 256 << 20;

/// Reads the objects of one package in turn.
pub(crate) struct Walk<'a> {
    of: &'a Assets,
    pub(crate) pkg: Pkg<'a>,
    pub(crate) me: Head,
    pub(crate) chunk: ChunkId,
    /// a turn is read as its four numbers, which is not how the kit writes one
    pub(crate) loose: bool,
    /// its objects are for the app's own page, which takes more than the kit's reader is known to write
    page: bool,
    /// how many packages' classes are being read to read this one
    deep: u32,
    bulk: &'a [u8],
    b: &'a [u8],
    o: usize,
}

/// Bytes a package keeps: in the object itself, or beside the package.
pub(crate) enum Stored<'a> {
    Here(&'a [u8]),
    Beside { kind: u8, from: u64, len: u64 },
}

impl<'a> Stored<'a> {
    /// None: the file that should have them does not.
    pub(crate) fn bytes(self, of: &Assets, chunk: &ChunkId) -> Res<Option<Cow<'a, [u8]>>> {
        Ok(match self {
            Stored::Here(b) => Some(b.into()),
            Stored::Beside { kind, from, len } => of.files.beside(chunk, kind, from, len)?.map(Cow::from),
        })
    }
}

/// A package's bulk data map, 32 bytes for each. It has its length in front and ends where the hashes of the exports start.
fn bulk_map(b: &[u8]) -> Option<&[u8]> {
    let end = u32::from_le_bytes(b.get(24..28)?.try_into().ok()?) as usize;
    let all = b.get(..end)?;
    (0..=all.len().checked_sub(8)? / 32).find_map(|n| {
        let from = all.len() - 32 * n;
        (u64::from_le_bytes(all.get(from.checked_sub(8)?..from)?.try_into().ok()?) == 32 * n as u64).then_some(&all[from..])
    })
}

type Each<'e, 'a> = dyn FnMut(&mut Walk<'a>, &str, &str, bool) -> Res<()> + 'e;

impl<'a> Walk<'a> {
    pub(crate) fn new(of: &'a Assets, package: &'a Package) -> Res<Walk<'a>> {
        let b = &package.bytes[..];
        let pkg = Pkg::read(b).ok_or("its header does not read")?;
        Ok(Walk { of, me: Head::of(b).ok_or("its header does not read")?, pkg, chunk: package.chunk, loose: false, page: false, deep: 0, bulk: bulk_map(b).unwrap_or_default(), b: &[], o: 0 })
    }

    pub(crate) fn start(&mut self, i: usize) {
        (self.b, self.o) = (self.pkg.exports[i].data, 0);
    }
    /// What is left of the object.
    pub(crate) fn rest(&self) -> &'a [u8] {
        &self.b[self.o..]
    }
    /// The bytes the next index stands for. Those in the object itself follow it.
    pub(crate) fn stored(&mut self) -> Res<Stored<'a>> {
        let i = self.u32()? as usize;
        let one = i.checked_mul(32).and_then(|at| self.bulk.get(at..at + 32)).ok_or("bulk data the package does not list")?;
        let word = |at: usize| u64::from_le_bytes([0, 1, 2, 3, 4, 5, 6, 7].map(|k| one[at + k]));
        let len = word(16);
        // the rest say nothing more of where it is: at the end of its file, used once, never inline, once more in the optional file
        Ok(match u32::from_le_bytes([one[24], one[25], one[26], one[27]]) & !0x1_2409 {
            0x40 => Stored::Here(self.take(usize::try_from(len).map_err(|e| e.to_string())?)?),
            0x100 => Stored::Beside { kind: 2, from: word(0), len },
            0x900 => Stored::Beside { kind: 3, from: word(0), len },
            f => return no(format!("bulk data kept in a way not known here: {f:x}")),
        })
    }
    pub(crate) fn left(&self) -> usize {
        self.b.len() - self.o
    }
    pub(crate) fn take(&mut self, n: usize) -> Res<&'a [u8]> {
        let end = self.o.checked_add(n).filter(|e| *e <= self.b.len()).ok_or("its data ends early")?;
        let s = &self.b[self.o..end];
        self.o = end;
        Ok(s)
    }
    fn arr<const N: usize>(&mut self) -> Res<[u8; N]> {
        self.take(N)?.try_into().map_err(|_| "its data ends early".into())
    }
    pub(crate) fn u8(&mut self) -> Res<u8> {
        self.arr::<1>().map(|b| b[0])
    }
    pub(crate) fn u16(&mut self) -> Res<u16> {
        self.arr().map(u16::from_le_bytes)
    }
    pub(crate) fn i32(&mut self) -> Res<i32> {
        self.arr().map(i32::from_le_bytes)
    }
    pub(crate) fn u32(&mut self) -> Res<u32> {
        self.arr().map(u32::from_le_bytes)
    }
    pub(crate) fn f32(&mut self) -> Res<f32> {
        self.arr().map(f32::from_le_bytes)
    }
    fn f64(&mut self) -> Res<f64> {
        self.arr().map(f64::from_le_bytes)
    }
    /// How many follow. Each takes at least a byte, so more than are left cannot be.
    pub(crate) fn count(&mut self) -> Res<usize> {
        usize::try_from(self.i32()?).ok().filter(|n| *n <= self.left()).ok_or_else(|| "a count past its data".into())
    }
    pub(crate) fn flag(&mut self) -> Res<bool> {
        match self.u32()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => no("a flag that is neither 0 nor 1"),
        }
    }
    pub(crate) fn name(&mut self) -> Res<String> {
        let (i, n) = (self.u32()? as usize, self.i32()?);
        let text = self.pkg.names.get(i).ok_or("a name the package does not have")?;
        match n {
            0 => Ok(text.to_string()),
            1.. => Ok(format!("{text}_{}", n - 1)),
            _ => no("a name's number below 0"),
        }
    }
    pub(crate) fn string(&mut self) -> Res<String> {
        let n = self.i32()?;
        let long = n.unsigned_abs() as usize;
        let text = if n < 0 {
            let w: Vec<u16> = self.take(long.checked_mul(2).ok_or("a text without end")?)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            String::from_utf16(&w[..long - 1]).ok()
        } else {
            String::from_utf8(self.take(long)?[..long.saturating_sub(1)].to_vec()).ok()
        };
        text.ok_or_else(|| "a text in no known encoding".into())
    }
    pub(crate) fn target(&mut self) -> Res<Target> {
        let i = self.i32()?;
        let at = (i.unsigned_abs() as usize).wrapping_sub(1);
        match i {
            0 => Some(Target::None),
            1.. => (at < self.pkg.exports.len()).then_some(Target::Export(at)),
            _ => self.pkg.imports.get(at).copied(),
        }
        .ok_or_else(|| "an object the package does not have".into())
    }

    fn object_at(&self, t: Target, out: &mut String) -> Res<()> {
        let Some(f) = self.of.find(&self.me, t)? else {
            // the kit writes null as well, but a prompt draws differently without the parent or sheet it names
            if self.page && t != Target::None {
                return no("an object that is not there");
            }
            out.push_str("null");
            return Ok(());
        };
        field("ObjectName", true, out);
        quoted(&f.full(), out);
        field("ObjectPath", false, out);
        quoted(&f.export.map_or_else(|| f.package.clone(), |i| format!("{}.{i}", f.package)), out);
        out.push('}');
        Ok(())
    }

    /// Each property that is stored, in order. `each` reads its value, unless it is told that it is zero.
    fn run(&mut self, props: &[Prop], each: &mut Each<'_, 'a>) -> Res<()> {
        if self.pkg.tagged() {
            while let Some((name, kind, size)) = self.tag()? {
                let end = self.o + size;
                each(self, &name, &kind, false)?;
                if self.o != end {
                    return no(format!("{name}, a {kind} of another size"));
                }
            }
            return Ok(());
        }
        let (mut runs, mut masked, mut at) = (Vec::new(), 0usize, 0usize);
        loop {
            let h = self.u16()?;
            let (count, zeros) = (usize::from(h >> 9), h & 128 != 0);
            at += usize::from(h & 127);
            runs.push((at, count, zeros));
            at += count;
            if zeros {
                masked += count;
            }
            if h & 256 != 0 {
                break;
            }
        }
        let mask = self.take(match masked {
            0 => 0,
            1..=8 => 1,
            9..=16 => 2,
            n => n.div_ceil(32) * 4,
        })?;
        let mut bit = 0;
        for (from, count, zeros) in runs {
            for i in from..from + count {
                let zero = zeros && mask[bit / 8] >> (bit % 8) & 1 == 1;
                bit += usize::from(zeros);
                let (name, kind) = props.get(i).and_then(Option::as_ref).ok_or("a property its class does not have")?;
                each(self, name, kind, zero)?;
            }
        }
        Ok(())
    }

    /// The next property of those saved with their names: its name, its type as the mappings would spell it, and its size.
    fn tag(&mut self) -> Res<Option<(String, String, usize)>> {
        let mut name = self.name()?;
        if name == "None" {
            return Ok(None);
        }
        let kind = self.name()?;
        let kind = kind.strip_suffix("Property").ok_or("a property of no known type")?;
        let (size, at) = (self.count()?, self.i32()?);
        if at > 0 {
            name = format!("{name}[{at}]");
        }
        let short = |w: &mut Self| w.name().map(|n| n.strip_suffix("Property").unwrap_or(&n).to_string());
        // a struct in a set or a map does not say which one it is
        let within = |t: String| match t.as_str() {
            "Struct" => "Struct<>".into(),
            "Enum" => "Enum<>".into(),
            "Class" => "Object".into(),
            "SoftClass" => "SoftObject".into(),
            _ => t,
        };
        let mut ty = match kind {
            "Struct" => {
                let of = self.name()?;
                self.take(16)?;
                format!("Struct<{of}>")
            }
            // its value is here, and nothing follows
            "Bool" => if self.u8()? == 0 { "false" } else { "true" }.into(),
            "Byte" | "Enum" => match self.name()?.as_str() {
                "None" if kind == "Byte" => "Byte".into(),
                e => format!("Enum<{e}>"),
            },
            "Array" => format!("Array<{}>", within(short(self)?)),
            "Set" => format!("Set<{}>", within(short(self)?)),
            "Map" => {
                let mut of = [within(short(self)?), within(short(self)?)];
                for (t, known) in of.iter_mut().zip(map_of(&name)).filter(|(t, known)| *t == "Struct<>" && !known.is_empty()) {
                    *t = format!("Struct<{known}>");
                }
                format!("Map<{}>", of.join(","))
            }
            _ => within(kind.to_string()),
        };
        if self.u8()? != 0 {
            self.take(16)?;
        }
        if size > self.left() {
            return no("a property past its data");
        }
        // bytes that are names take more than one each
        if ty == "Array<Byte>" && size > 4 && (size - 4) / usize::try_from(i32::from_le_bytes(std::array::from_fn(|k| self.b[self.o + k]))).unwrap_or(0).max(1) > 1 {
            ty = "Array<Enum<>>".into();
        }
        Ok(Some((name, ty, size)))
    }

    fn members(&mut self, props: &[Prop], depth: u32, out: &mut String) -> Res<()> {
        let from = out.len();
        self.run(props, &mut |w, name, kind, zero| {
            field(name, out.len() == from, out);
            w.value(kind, zero, false, depth + 1, out)
        })?;
        out.push_str(if out.len() == from { "{}" } else { "}" });
        Ok(())
    }

    /// What an object's class can hold. Nothing when the package says it itself.
    fn known(&self, i: usize) -> Res<Props> {
        if self.pkg.tagged() { Ok(Props::default()) } else { self.of.props(&self.me, self.pkg.exports[i].class, self.deep) }
    }

    /// An object's properties, and the id that can follow them. What is left is its class's own.
    pub(crate) fn own(&mut self, i: usize, out: &mut String) -> Res<()> {
        self.start(i);
        let props = self.known(i)?;
        self.members(&props, 0, out)?;
        // a class's default object has none
        if self.pkg.exports[i].flags & 0x10 == 0 && self.flag()? {
            self.take(16)?;
        }
        Ok(())
    }

    fn object(&mut self, i: usize, out: &mut String) -> Res<()> {
        let class = self.of.class(&self.me, i)?;
        field("Type", true, out);
        quoted(&class, out);
        field("Name", false, out);
        quoted(&self.pkg.exports[i].name, out);
        let mut props = String::new();
        self.own(i, &mut props)?;
        if props != "{}" {
            field("Properties", false, out);
            out.push_str(&props);
        }
        // of what else a class stores, only what a preview reads
        match class.as_str() {
            "Material" => {
                if self.flag()? {
                    field("CachedExpressionData", false, out);
                    self.strukt("MaterialCachedExpressionData", false, 0, out)?;
                }
            }
            "SkeletalMesh" => {
                field("SkeletalMaterials", false, out);
                self.take(BEFORE_MATERIALS)?;
                out.push('[');
                for (n, (slot, material)) in self.materials()?.into_iter().enumerate() {
                    comma(out, n);
                    field("MaterialSlotName", true, out);
                    quoted(&slot, out);
                    field("Material", false, out);
                    self.object_at(material, out)?;
                    out.push('}');
                }
                out.push(']');
            }
            c if c.ends_with("DataTable") => return no("a table's rows"),
            _ => {}
        }
        out.push('}');
        Ok(())
    }

    /// A mesh's materials from their count: each one's slot and object.
    pub(crate) fn materials(&mut self) -> Res<Vec<(String, Target)>> {
        let from = self.o;
        // meshes cooked without the game's own changes have no tags
        for tagged in [true, false] {
            self.o = from;
            if let Ok(all) = self.materials_of(tagged) {
                // a count of bones follows, and a first one without a parent
                let int = |o: usize| self.b.get(self.o + o..self.o + o + 4).and_then(|b| b.try_into().ok()).map(i32::from_le_bytes);
                if int(0).is_some_and(|n| (1..65536).contains(&n)) && int(12) == Some(-1) {
                    return Ok(all);
                }
            }
        }
        no("a mesh's materials")
    }

    fn materials_of(&mut self, tagged: bool) -> Res<Vec<(String, Target)>> {
        (0..self.count()?)
            .map(|_| {
                let (material, slot) = (self.target()?, self.name()?);
                if self.flag()? {
                    return no("a material's imported slot");
                }
                self.take(24)?;
                for _ in 0..if tagged { self.count()? } else { 0 } {
                    self.name()?;
                }
                Ok((slot, material))
            })
            .collect()
    }

    /// `boxed`: inside an array, a set or a map. `zero`: nothing is stored.
    fn value(&mut self, t: &str, zero: bool, boxed: bool, depth: u32, out: &mut String) -> Res<()> {
        if depth > DEEP || out.len() > LONG {
            return no("nested too deep, or too long");
        }
        macro_rules! number {
            ($t:ty) => {{
                let v = if zero { Default::default() } else { <$t>::from_le_bytes(self.arr()?) };
                let _ = write!(out, "{v}");
            }};
        }
        match t {
            "Bool" => out.push_str(if !zero && self.u8()? != 0 { "true" } else { "false" }),
            "true" | "false" => out.push_str(t),
            "Byte" => number!(u8),
            "Int8" => number!(i8),
            "Int16" => number!(i16),
            "UInt16" => number!(u16),
            "Int" => number!(i32),
            "UInt32" => number!(u32),
            "Int64" => number!(i64),
            "UInt64" => number!(u64),
            "Float" => self.single(zero, out)?,
            "Double" => float(if zero { 0.0 } else { self.f64()? }, out),
            "Name" => quoted(&if zero { "None".into() } else { self.name()? }, out),
            "Str" => quoted(&if zero { String::new() } else { self.string()? }, out),
            "Object" | "Interface" | "WeakObject" | "LazyObject" => {
                let t = if zero { Target::None } else { self.target()? };
                self.object_at(t, out)?;
            }
            "SoftObject" | "AssetObject" => self.soft(zero, out)?,
            "FieldPath" if self.page => {
                for _ in 0..if zero { 0 } else { self.count()? } {
                    self.name()?;
                }
                if !zero {
                    self.target()?;
                }
                out.push_str("null");
            }
            "Text" if zero => out.push_str("{\"CultureInvariantString\":null}"),
            "Text" => self.text(depth, out)?,
            _ => self.nested(t, zero, boxed, depth, out)?,
        }
        Ok(())
    }

    /// A type that holds others.
    fn nested(&mut self, t: &str, zero: bool, boxed: bool, depth: u32, out: &mut String) -> Res<()> {
        if let Some(e) = inside(t, "Enum<") {
            if boxed || self.pkg.tagged() {
                quoted(&self.name()?, out);
                return Ok(());
            }
            let (name, stored) = e.split_once(',').unwrap_or((e, "Byte"));
            let mut number = String::new();
            self.value(stored, zero, false, depth + 1, &mut number)?;
            // of two names for one number the kit knows the last
            let member = self.of.layouts.enums.get(name).and_then(|all| all.iter().rfind(|(v, _)| v.to_string() == number));
            quoted(&format!("{name}::{}", member.map_or(number.as_str(), |(_, m)| m)), out);
        } else if let Some(s) = inside(t, "Struct<") {
            self.strukt(s, zero, depth, out)?;
        } else if let Some(a) = inside(t, "Array<") {
            self.many(a, zero, depth, out)?;
        } else if let Some(a) = inside(t, "Set<") {
            if !zero && self.i32()? != 0 {
                return no("a set that takes some away");
            }
            self.many(a, zero, depth, out)?;
        } else if let Some((k, v)) = inside(t, "Map<").and_then(halves) {
            if !zero && self.i32()? != 0 {
                return no("a map that takes some away");
            }
            out.push('[');
            for i in 0..if zero { 0 } else { self.count()? } {
                comma(out, i);
                field("Key", true, out);
                let mut key = String::new();
                self.value(k, false, true, depth + 1, &mut key)?;
                // a number is written as text too
                if key.starts_with(['"', '{', '[']) {
                    out.push_str(&key);
                } else {
                    quoted(&key, out);
                }
                field("Value", false, out);
                self.value(v, false, true, depth + 1, out)?;
                out.push('}');
            }
            out.push(']');
        } else {
            return no(format!("a property of type {t}"));
        }
        Ok(())
    }

    fn many(&mut self, t: &str, zero: bool, depth: u32, out: &mut String) -> Res<()> {
        out.push('[');
        let n = if zero { 0 } else { self.count()? };
        let mut t = Cow::Borrowed(t);
        // an array saved with its name says of what struct it is, once for all of them
        if self.pkg.tagged() && t == "Struct<>" {
            let (_, of, _) = self.tag()?.ok_or("an array of structs without their type")?;
            t = of.into();
        }
        for i in 0..n {
            comma(out, i);
            self.value(&t, false, true, depth + 1, out)?;
        }
        out.push(']');
        Ok(())
    }

    fn soft(&mut self, zero: bool, out: &mut String) -> Res<()> {
        let (path, sub) = if zero {
            ("None".to_string(), String::new())
        } else {
            let (package, asset, sub) = (self.name()?, self.name()?, self.string()?);
            (if package == "None" { String::new() } else if asset == "None" { package } else { format!("{package}.{asset}") }, sub)
        };
        field("AssetPathName", true, out);
        quoted(&path, out);
        field("SubPathString", false, out);
        quoted(&sub, out);
        out.push('}');
        Ok(())
    }

    fn text(&mut self, depth: u32, out: &mut String) -> Res<()> {
        if depth > DEEP {
            return no("texts too deep");
        }
        self.take(4)?;
        match self.u8()? {
            255 => {
                field("CultureInvariantString", true, out);
                if self.flag()? {
                    quoted(&self.string()?, out);
                } else {
                    out.push_str("null");
                }
            }
            0 => {
                let (space, key, source) = (self.string()?, self.string()?, self.string()?);
                for (name, s) in [("Namespace", &space), ("Key", &key), ("SourceString", &source), ("LocalizedString", &source)] {
                    field(name, name == "Namespace", out);
                    quoted(s, out);
                }
            }
            10 => {
                field("SourceText", true, out);
                self.text(depth + 1, out)?;
                let how = ["ToLower", "ToUpper"].get(self.u8()? as usize).ok_or("an unknown text transform")?;
                field("TransformType", false, out);
                quoted(how, out);
            }
            t => return no(format!("a text of type {t}")),
        }
        out.push('}');
        Ok(())
    }

    fn strukt(&mut self, name: &str, zero: bool, depth: u32, out: &mut String) -> Res<()> {
        if let Some(fields) = fixed(name) {
            return self.numbers(name, fields, zero, out);
        }
        match name {
            "Guid" | "GUID" => {
                let words: [u8; 16] = if zero { [0; 16] } else { self.arr()? };
                let words: Vec<_> = words.as_chunks::<4>().0.iter().map(|c| format!("{:08X}", u32::from_le_bytes(*c))).collect();
                quoted(&words.join("-"), out);
            }
            "SoftObjectPath" | "SoftClassPath" | "StringAssetReference" | "StringClassReference" => self.soft(zero, out)?,
            "SmartName" => self.value("Name", zero, false, depth, out)?,
            "GameplayTagContainer" => self.value("Array<Name>", zero, false, depth, out)?,
            "PerPlatformBool" | "PerPlatformInt" | "PerPlatformFloat" if !zero => {
                if !self.flag()? {
                    return no("a value for more than one platform");
                }
                let mut v = String::new();
                match name {
                    "PerPlatformBool" => v.push_str(if self.flag()? { "true" } else { "false" }),
                    "PerPlatformInt" => self.value("Int", false, false, depth, &mut v)?,
                    _ => self.value("Float", false, false, depth, &mut v)?,
                }
                let _ = write!(out, "{{\"bCooked\":true,\"Default\":{v},\"PerPlatform\":null,\"Value\":{v}}}");
            }
            "RichCurveKey" if !zero => {
                let kind = |b: u8, all: [&'static str; 4]| all.get(usize::from(b)).copied().ok_or("a curve key of no known kind");
                let mode = kind(self.u8()?, ["RCIM_Linear", "RCIM_Constant", "RCIM_Cubic", "RCIM_None"])?;
                let tangent = kind(self.u8()?, ["RCTM_Auto", "RCTM_User", "RCTM_Break", "RCTM_None"])?;
                let weight = kind(self.u8()?, ["RCTWM_WeightedNone", "RCTWM_WeightedArrive", "RCTWM_WeightedLeave", "RCTWM_WeightedBoth"])?;
                let _ = write!(out, "{{\"InterpMode\":\"{mode}\",\"TangentMode\":\"{tangent}\",\"TangentWeightMode\":\"{weight}\"");
                for n in ["Time", "Value", "ArriveTangent", "ArriveTangentWeight", "LeaveTangent", "LeaveTangentWeight"] {
                    field(n, false, out);
                    self.single(false, out)?;
                }
                out.push('}');
            }
            "MovieSceneFrameRange" if self.page && !zero => {
                for (n, end) in ["LowerBound", "UpperBound"].into_iter().enumerate() {
                    field(end, n == 0, out);
                    let _ = write!(out, "{{\"Type\":{},\"Value\":{{\"Value\":{}}}}}", self.u8()?, self.i32()?);
                }
                out.push('}');
            }
            "MovieSceneFloatChannel" if self.page && !zero => self.channel(out)?,
            "Quat" if self.loose => self.numbers(name, &[("X", 'd'), ("Y", 'd'), ("Z", 'd'), ("W", 'd')], zero, out)?,
            // which triangles particles start from
            "SkeletalMeshSamplingLODBuiltData" if !zero => {
                field("AreaWeightedTriangleSampler", true, out);
                self.sampler(depth, out)?;
                out.push('}');
            }
            "SkeletalMeshSamplingRegionBuiltData" if !zero => {
                let (mut bones, mut sampler, mut points) = (String::new(), String::new(), String::new());
                field("TriangleIndices", true, out);
                self.value("Array<Int>", false, true, depth + 1, out)?;
                self.value("Array<Int>", false, true, depth + 1, &mut bones)?;
                self.sampler(depth, &mut sampler)?;
                self.value("Array<Int>", false, true, depth + 1, &mut points)?;
                for (n, text) in [("Vertices", points), ("BoneIndices", bones), ("AreaWeightedSampler", sampler)] {
                    field(n, false, out);
                    out.push_str(&text);
                }
                out.push('}');
            }
            "MaterialOverrideNanite" if !zero => {
                let mut other = String::new();
                if self.flag()? {
                    self.value("Object", false, true, depth + 1, &mut other)?;
                }
                let (mut path, mut on, props) = (None, None, if self.pkg.tagged() { Props::default() } else { self.of.layouts.native(name)? });
                self.run(&props, &mut |w, name, kind, zero| {
                    let mut text = String::new();
                    w.value(kind, zero, false, depth + 1, &mut text)?;
                    match name {
                        "OverrideMaterialRef" => path = Some(text),
                        "bEnableOverride" => on = Some(text),
                        _ => {}
                    }
                    Ok(())
                })?;
                field("OverrideMaterialRef", true, out);
                match path {
                    Some(path) => out.push_str(&path),
                    None => self.soft(true, out)?,
                }
                field("bEnableOverride", false, out);
                out.push_str(on.as_deref().unwrap_or("true"));
                field("OverrideMaterial", false, out);
                out.push_str(if other.is_empty() { "null" } else { &other });
                out.push('}');
            }
            "NiagaraVariableWithOffset" if !zero => {
                let (name, mut of) = (self.name()?, String::new());
                self.strukt("NiagaraTypeDefinition", false, depth + 1, &mut of)?;
                field("Offset", true, out);
                out.push_str(&self.i32()?.to_string());
                field("Name", false, out);
                quoted(&name, out);
                field("TypeDef", false, out);
                out.push_str(&of);
                out.push('}');
            }
            "NiagaraVariable" if !zero => {
                let (name, mut of) = (self.name()?, String::new());
                self.strukt("NiagaraTypeDefinition", false, depth + 1, &mut of)?;
                let n = self.count()?;
                field("VarData", true, out);
                quoted(&base64::Engine::encode(&base64::engine::general_purpose::STANDARD, self.take(n)?), out);
                field("Name", false, out);
                quoted(&name, out);
                field("TypeDef", false, out);
                out.push_str(&of);
                out.push('}');
            }
            "SkeletalMeshSamplingLODBuiltData" | "SkeletalMeshSamplingRegionBuiltData" | "MaterialOverrideNanite" | "NiagaraVariable" | "NiagaraVariableWithOffset" | "PerPlatformBool" | "PerPlatformInt" | "PerPlatformFloat" | "RichCurveKey" | "Quat" => return no(format!("a {name} of nothing, or not read here")),
            _ if OWN.contains(&format!(" {name} ")) => return no(format!("a {name}")),
            _ if zero => out.push_str("{}"),
            _ if self.pkg.tagged() => self.members(&[], depth, out)?,
            _ => {
                let props = match name.strip_prefix('@').and_then(|at| at.rsplit_once('#')) {
                    // one a package declares: its package, then its place there
                    Some((path, i)) => {
                        let head = self.of.files.head(path).ok_or("a struct of a package that is not there")?;
                        self.of.props(&head, Target::Export(i.parse().map_err(|_| "a struct that is nowhere")?), self.deep)?
                    }
                    None => self.of.layouts.native(name)?,
                };
                self.members(&props, depth, out)?;
            }
        }
        Ok(())
    }

    /// A curve of a prompt's animation.
    fn channel(&mut self, out: &mut String) -> Res<()> {
        self.take(2)?;
        if self.i32()? != 4 {
            return no("times of another size");
        }
        field("Times", true, out);
        let start = self.o;
        let times = self.count()?;
        self.o = start;
        self.value("Array<Struct<FrameNumber>>", false, true, 0, out)?;
        if self.i32()? != 28 {
            return no("keys of another size");
        }
        field("Values", false, out);
        out.push('[');
        let keys = self.count()?;
        if keys != times {
            return no("a curve with more or fewer keys than times");
        }
        for i in 0..keys {
            comma(out, i);
            field("Value", true, out);
            self.single(false, out)?;
            field("Tangent", false, out);
            field("ArriveTangent", true, out);
            self.single(false, out)?;
            field("LeaveTangent", false, out);
            self.single(false, out)?;
            self.take(12)?;
            let mode = ["RCIM_Linear", "RCIM_Constant", "RCIM_Cubic", "RCIM_None"].get(usize::from(self.u8()?)).ok_or("a key of no known kind")?;
            self.take(3)?;
            let _ = write!(out, "}},\"InterpMode\":\"{mode}\"}}");
        }
        out.push(']');
        field("DefaultValue", false, out);
        self.single(false, out)?;
        let (default, rate) = (self.flag()?, [self.i32()?, self.i32()?]);
        self.flag()?;
        let _ = write!(out, ",\"bHasDefaultValue\":{default},\"TickResolution\":{{\"Numerator\":{},\"Denominator\":{}}}}}", rate[0], rate[1]);
        Ok(())
    }

    /// How often particles pick each thing.
    fn sampler(&mut self, depth: u32, out: &mut String) -> Res<()> {
        for (n, t) in [("Prob", "Array<Float>"), ("Alias", "Array<Int>"), ("TotalWeight", "Float")] {
            field(n, n == "Prob", out);
            self.value(t, false, true, depth + 1, out)?;
        }
        out.push('}');
        Ok(())
    }

    fn single(&mut self, zero: bool, out: &mut String) -> Res<()> {
        decimal(if zero { 0.0 } else { self.f32()?.into() }, self.page, out);
        Ok(())
    }

    fn numbers(&mut self, name: &str, fields: &[(&str, char)], zero: bool, out: &mut String) -> Res<()> {
        let mut v = [0f32; 4];
        for (i, (n, kind)) in fields.iter().enumerate() {
            field(n, i == 0, out);
            match kind {
                'i' => self.value("Int", zero, false, 0, out)?,
                'b' => {
                    let x = if zero { 0 } else { self.u8()? };
                    v[i] = f32::from(x);
                    let _ = write!(out, "{x}");
                }
                _ => {
                    let x = if zero { 0.0 } else if *kind == 'f' { f64::from(self.f32()?) } else { self.f64()? };
                    v[i] = decimal(x, self.page, out);
                }
            }
        }
        let shown = match name {
            "Color" => Some([v[2], v[1], v[0], v[3]]),
            "LinearColor" => Some(srgb(v)),
            _ => None,
        };
        if let Some(c) = shown {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 0 to 255 each
            let [r, g, b, a] = c.map(|c| c as u8);
            field("Hex", false, out);
            let clear = if a == 0 || a == 255 { String::new() } else { format!("{a:02X}") };
            let _ = write!(out, "\"{clear}{r:02X}{g:02X}{b:02X}\"");
        }
        out.push('}');
        Ok(())
    }

    /// What a Blueprint class or a struct of a package declares, then its parents' properties.
    fn declared(&mut self, i: usize) -> Res<Vec<Prop>> {
        self.own(i, &mut String::new())?;
        let parent = self.target()?;
        for _ in 0..self.count()? {
            self.target()?;
        }
        let mut all = Vec::new();
        for _ in 0..self.count()? {
            let (name, kind, dim) = self.member(0)?;
            all.extend((0..dim).map(|k| Some((if k == 0 { name.clone() } else { format!("{name}[{k}]") }, kind.clone()))));
        }
        if parent != Target::None {
            all.extend(self.of.props(&self.me, parent, self.deep)?.iter().cloned());
        }
        Ok(all)
    }

    /// The struct or enum a variable is of. One of a package is told by its place there.
    fn held(&mut self) -> Res<Option<String>> {
        let t = self.target()?;
        if t == Target::None {
            return Ok(None);
        }
        let f = self.of.find(&self.me, t)?.ok_or("a type that is not there")?;
        Ok(Some(f.export.map_or_else(|| f.names.last().cloned().unwrap_or_default(), |i| format!("@{}#{i}", f.package))))
    }

    /// A variable's name, type and how many of it there are.
    fn member(&mut self, depth: u32) -> Res<(String, String, usize)> {
        if depth > 8 {
            return no("nested too deep");
        }
        let (kind, name) = (self.name()?, self.name()?);
        self.take(4)?;
        let dim = Some(self.u32()? as usize).filter(|d| (1..1024).contains(d)).ok_or("a variable of an odd size")?;
        // its size, its flags and where it is replicated
        self.take(4 + 8 + 2 + 8 + 1)?;
        let of = |w: &mut Self| w.member(depth + 1).map(|m| m.1);
        let ty = match kind.as_str() {
            "EnumProperty" => format!("Enum<{},{}>", self.held()?.unwrap_or_default(), of(self)?),
            "ByteProperty" => self.held()?.map_or_else(|| "Byte".into(), |e| format!("Enum<{e},Byte>")),
            "ArrayProperty" => format!("Array<{}>", of(self)?),
            "SetProperty" => format!("Set<{}>", of(self)?),
            "MapProperty" => format!("Map<{},{}>", of(self)?, of(self)?),
            "StructProperty" => format!("Struct<{}>", self.held()?.ok_or("a struct of no type")?),
            "BoolProperty" => {
                self.take(6)?;
                "Bool".into()
            }
            "ClassProperty" | "SoftClassProperty" => {
                self.take(8)?;
                if kind == "ClassProperty" { "Object" } else { "SoftObject" }.into()
            }
            "ObjectProperty" | "WeakObjectProperty" | "LazyObjectProperty" | "InterfaceProperty" | "SoftObjectProperty" | "DelegateProperty" | "MulticastInlineDelegateProperty" | "MulticastSparseDelegateProperty" => {
                self.take(4)?;
                kind.trim_end_matches("Property").into()
            }
            k => k.strip_suffix("Property").ok_or("a variable of no known type")?.to_string(),
        };
        Ok((name, ty, dim))
    }
}

/// Two stripped-data bytes, then a mesh's bounds as doubles.
pub(crate) const BEFORE_MATERIALS: usize = 2 + 7 * 8;

/// The structs in a map that is saved with its name, which does not say them.
fn map_of(name: &str) -> [&'static str; 2] {
    match name {
        "BindingIdToReferences" => ["Guid", ""],
        "UserParameterRedirects" => ["NiagaraVariable", "NiagaraVariable"],
        "Tracks" => ["MovieSceneTrackIdentifier", ""],
        "SubSequences" | "Hierarchy" => ["MovieSceneSequenceID", ""],
        "TrackSignatureToTrackIdentifier" => ["Guid", "MovieSceneTrackIdentifier"],
        _ => ["", ""],
    }
}

/// 0 to 255 each, brightened for a screen.
fn srgb([r, g, b, a]: [f32; 4]) -> [f32; 4] {
    let c = |v: f32| {
        let v = v.clamp(0.0, 1.0);
        ((if v <= 0.003_130_8 { v * 12.92 } else { v.powf(1.0 / 2.4) * 1.055 - 0.055 }) * 255.999).floor()
    };
    [c(r), c(g), c(b), (a.clamp(0.0, 1.0) * 255.999).floor()]
}

/// The mods' containers, all folders' together by file name as the kit orders them. An error: an encrypted one, or a package outside a container.
pub(crate) fn mods(dirs: &[PathBuf], key: &[u8; 32]) -> Res<Option<Index>> {
    let mut all = Vec::new();
    for dir in dirs {
        for e in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
            let p = e.map_err(|e| e.to_string())?.path();
            // a disabled mod is not one the kit mounts
            if !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("bak_repak")) {
                all.push(p);
            }
        }
    }
    mod_files(&all, key)
}

/// The containers among these files of a mod or more.
pub(crate) fn mod_files(all: &[PathBuf], key: &[u8; 32]) -> Res<Option<Index>> {
    let mut found = Vec::new();
    {
        for p in all.iter().cloned() {
            let ends = |x: &str| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(x));
            if ends("utoc") {
                found.push(p);
            } else if ends("pak") || ends("bak_repak") {
                let inside = crate::xtra_pak_index::list(&p, key).ok_or("a .pak that does not read")?;
                if !crate::xtra_bundle::companion(&p, "utoc").exists() || inside.files.iter().any(|f| [".uasset", ".umap"].iter().any(|x| f.path.to_ascii_lowercase().ends_with(x))) {
                    return no("a mod with packages outside its container");
                }
            }
        }
    }
    found.sort_by_cached_key(|p| p.file_name().unwrap_or_default().to_string_lossy().to_uppercase());
    if found.is_empty() {
        return Ok(None);
    }
    for utoc in &found {
        // the flags of a container's header: 2 is encrypted
        let mut head = [0; 81];
        std::fs::File::open(utoc).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut head)).map_err(|e| e.to_string())?;
        if head[80] & 2 != 0 {
            return no("an encrypted mod");
        }
    }
    let index = Index::open(&found, key)?;
    if index.containers().iter().any(|c| c.files().is_none_or(|f| f.is_empty())) {
        return no("a container without a list of its files");
    }
    Ok(Some(index))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::Value;

    pub(crate) fn assets(paks: &Path, usmap: &Path, dirs: &[PathBuf]) -> Assets {
        let key = crate::xtra_iostore_read::aes_key();
        let (structs, enums) = crate::xtra_usmap_diff::layout_all(&crate::xtra_usmap_diff::Mapping::load(usmap).unwrap()).unwrap();
        let layouts = Layouts::new(structs, enums, crate::xtra_native_route::natives(paks, &key).unwrap());
        Assets::new(Files::new(Index::game(paks, &key).unwrap(), mods(dirs, &key).unwrap(), key), Arc::new(layouts))
    }

    /// Keeps a package that did not read in RX_DUMP, with what is stored beside it, to look at.
    pub(crate) fn kept(of: &Assets, path: &str) {
        let (Ok(dir), Some(p)) = (std::env::var("RX_DUMP"), of.files.package(path)) else { return };
        let at = PathBuf::from(dir).join(path.rsplit('/').next().unwrap());
        std::fs::write(at.with_extension("pkg"), &p.bytes).unwrap();
        for (i, one) in bulk_map(&p.bytes).unwrap_or_default().chunks_exact(32).enumerate() {
            let word = |at: usize| u64::from_le_bytes(one[at..at + 8].try_into().unwrap());
            if let Some(b) = [2, 3].iter().find_map(|k| of.files.beside(&p.chunk, *k, word(0), word(16)).ok().flatten()) {
                std::fs::write(at.with_extension(format!("{i}.bulk")), b).unwrap();
            }
        }
    }

    /// Where two values differ first.
    fn differ(a: &Value, b: &Value, at: &str) -> Option<String> {
        match (a, b) {
            (Value::Object(x), Value::Object(y)) => x
                .keys()
                .chain(y.keys().filter(|k| !x.contains_key(*k)))
                .find_map(|k| differ(x.get(k).unwrap_or(&Value::Null), y.get(k).unwrap_or(&Value::from("(missing)")), &format!("{at}.{k}"))),
            (Value::Array(x), Value::Array(y)) if x.len() == y.len() => x.iter().zip(y).enumerate().find_map(|(i, (x, y))| differ(x, y, &format!("{at}[{i}]"))),
            (Value::Number(x), Value::Number(y)) if x.as_f64() == y.as_f64() => None,
            _ if a == b => None,
            _ => Some(format!("{at}: {:.200} | {:.200}", a.to_string(), b.to_string())),
        }
    }

    /// What the kit's reader wrote, only the parts a preview reads.
    fn wanted(kit: &Value) -> Value {
        const READ: [&str; 5] = ["Type", "Name", "Properties", "CachedExpressionData", "SkeletalMaterials"];
        let mut all = kit.clone();
        for o in all.as_array_mut().unwrap() {
            let o = o.as_object_mut().unwrap();
            o.retain(|k, _| READ.contains(&k.as_str()));
            for m in o.get_mut("SkeletalMaterials").and_then(Value::as_array_mut).into_iter().flatten() {
                m.as_object_mut().unwrap().retain(|k, _| k == "MaterialSlotName" || k == "Material");
            }
        }
        all
    }

    /// Each file of a kind the kit's reader wrote (RX_KIT_JSON/<kind>/files), with the package it is of (RX_KIT_MODS/<kind> over RX_PAKS).
    pub(crate) fn each_kind(ends: &str, each: &mut dyn FnMut(&Assets, &str, &Path)) {
        let var = |n: &str| PathBuf::from(std::env::var(n).unwrap());
        for kind in std::fs::read_dir(var("RX_KIT_JSON")).unwrap().map(|e| e.unwrap().file_name()) {
            let root = var("RX_KIT_JSON").join(&kind).join("files/Marvel/Content");
            let start = std::time::Instant::now();
            let all = assets(&var("RX_PAKS"), &var("RX_USMAP"), &[var("RX_KIT_MODS").join(&kind)]);
            println!("{kind:?} opened in {:?}", start.elapsed());
            for f in walkdir::WalkDir::new(&root).into_iter().flatten().filter(|f| f.path().extension().is_some_and(|x| x == ends)) {
                let rel = f.path().strip_prefix(&root).unwrap().with_extension("").to_string_lossy().replace('\\', "/");
                each(&all, &format!("/Game/{rel}"), f.path());
            }
        }
    }

    #[test]
    fn packages_past_the_most_a_preview_holds_are_refused() {
        let held = AtomicU64::new(0);
        assert!(fits(&held, HELD_MAX - 5) && !fits(&held, 6) && fits(&held, 5) && !fits(&held, u64::MAX));
    }

    #[test]
    #[ignore = "needs the game's files and the kit's answers"]
    fn the_same_as_the_kit() {
        // a run also asks for some of the game's own, which it wrote over a mod's
        let var = |n: &str| PathBuf::from(std::env::var(n).unwrap());
        let bare = assets(&var("RX_PAKS"), &var("RX_USMAP"), &[]);
        let (mut same, mut of_game, mut kinds, mut took) = (0, 0, HashMap::<String, (usize, String)>::new(), std::time::Duration::ZERO);
        each_kind("json", &mut |all, path, file| {
            let kit: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
            if kit.as_array().is_none_or(|a| a.iter().any(|o| o.get("Type").is_none())) {
                return;
            }
            let start = std::time::Instant::now();
            let ours = all.json(path);
            took += start.elapsed();
            let wrong = match ours {
                Err(e) => Some(format!("error {e}")),
                Ok(t) => serde_json::from_str(&t).map_or_else(|e| Some(format!("not JSON {e}")), |v| differ(&wanted(&kit), &v, "")),
            };
            match wrong {
                None => same += 1,
                Some(_) if bare.json(path).is_ok_and(|t| differ(&wanted(&kit), &serde_json::from_str(&t).unwrap(), "").is_none()) => of_game += 1,
                Some(w) => {
                    let short = w.split(|c: char| c.is_ascii_digit()).collect::<Vec<_>>().join("#");
                    kinds.entry(short.chars().take(90).collect()).or_insert((0, format!("{path} {w}"))).0 += 1;
                }
            }
        });
        println!("{same} the same and {of_game} the same as the game's own, read in {took:?}");
        for (n, first) in kinds.values() {
            println!("{n} x {first}");
        }
        assert!(kinds.is_empty());
    }

    #[test]
    fn the_page_gets_every_digit() {
        let mut s = String::new();
        for (v, page) in [(f64::from(1.15f32), true), (f64::from(1.15f32), false), (0.1, true), (0.1, false)] {
            decimal(v, page, &mut s);
            s.push(' ');
        }
        assert_eq!(s, "1.149999976158142 1.15 0.1 0.1 ");
    }

    #[test]
    fn text_as_the_kit_writes_it() {
        let mut s = String::new();
        for v in [0f32, 1.0, 0.1, -2.5] {
            float(v, &mut s);
            s.push(' ');
        }
        float(f64::NAN, &mut s);
        assert_eq!(s, "0.0 1.0 0.1 -2.5 \"NaN\"");
        assert_eq!(halves("Struct<A,B>,Int"), Some(("Struct<A,B>", "Int")));
        assert_eq!(srgb([0.0, 1.0, 0.5, 2.0]), [0.0, 255.0, 188.0, 255.0]);
    }
}
