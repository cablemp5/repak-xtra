//! A clip as the preview kit writes it for the 3D view: each bone's keys, in the glb's axes.

use std::collections::HashSet;
use std::path::Path;

use serde_json::{json, Value};

use crate::xtra_preview_json::{no, Assets, Res, Walk};

type Turn = [f32; 4];
type Place = [f32; 3];

/// How a bone is turned, where it is, and how it is scaled. The unpacking library takes them as they lie here.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Pose {
    turn: Turn,
    place: Place,
    size: Place,
}

struct Skeleton {
    names: Vec<String>,
    parents: Vec<Option<usize>>,
    rest: Vec<Pose>,
    /// the poses clips can be made for, by name
    sources: Vec<(String, Vec<Pose>)>,
}

struct Clip {
    frames: usize,
    seconds: f32,
    /// the bone each track moves
    bones: Vec<i32>,
    /// the pose it is made for, when that is not the skeleton's
    source: Option<Vec<Pose>>,
    packed: Vec<u8>,
    /// how many offsets of tracks and of scales come before the keys, when each track has its own packing. None: ACL
    offsets: Option<(usize, usize)>,
}

struct Decoded {
    skeleton: Skeleton,
    clip: Clip,
    tracks: Vec<Track>,
}

/// What moves a bone. A list of times that is empty: its keys are spread evenly.
#[derive(Default)]
struct Track {
    turns: Vec<Turn>,
    turned_at: Vec<f32>,
    places: Vec<Place>,
    placed_at: Vec<f32>,
}

/// Bones of a person's body: a clip that moves too few of these is not for it.
fn core(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let numbered = |of: &str| name.strip_prefix(of).is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit());
    let sided = ["clavicle", "upperarm", "lowerarm", "hand", "thigh", "calf", "foot", "ball"];
    name == "pelvis" || name == "head" || numbered("spine_0") || numbered("neck_0") || name.strip_suffix("_l").or(name.strip_suffix("_r")).is_some_and(|n| sided.contains(&n))
}

#[allow(clippy::cast_possible_truncation)] // the kit keeps these as floats too
fn poses(w: &mut Walk) -> Res<Vec<Pose>> {
    (0..w.count()?)
        .map(|_| {
            let b = w.take(80)?;
            let v: [f32; 10] = std::array::from_fn(|i| f64::from_le_bytes(std::array::from_fn(|k| b[8 * i + k])) as f32);
            Ok(Pose { turn: [v[0], v[1], v[2], v[3]], place: [v[4], v[5], v[6]], size: [v[7], v[8], v[9]] })
        })
        .collect()
}

fn skeleton(of: &Assets, path: &str) -> Res<Skeleton> {
    let package = of.files.package(path).ok_or("a skeleton that is not there")?;
    let mut w = Walk::new(of, &package)?;
    let one = (0..w.pkg.exports.len()).find(|i| of.class(&w.me, *i).is_ok_and(|c| c == "Skeleton")).ok_or("a package without a skeleton")?;
    w.own(one, &mut String::new())?;
    let (mut names, mut parents) = (Vec::new(), Vec::new());
    for i in 0..w.count()? {
        names.push(w.name()?);
        let parent = usize::try_from(w.i32()?).ok();
        if parent.is_some_and(|p| p >= i) {
            return no("a bone before its parent");
        }
        parents.push(parent);
    }
    let rest = poses(&mut w)?;
    if rest.len() != names.len() {
        return no("bones without a place");
    }
    let named = w.count()?;
    w.take(named * 12)?;
    let sources = (0..w.count()?)
        .map(|_| {
            let name = w.name()?;
            w.name()?;
            Ok((name, poses(&mut w)?))
        })
        .collect::<Res<_>>()?;
    Ok(Skeleton { names, parents, rest, sources })
}

/// The most poses of a clip, all its bones' together: over ten minutes of a body.
const MOST: usize = 1 << 23;

/// None: a package without a clip, or with one the kit passes over: added onto another, or of one frame.
fn clip(of: &Assets, path: &str) -> Res<Option<(Skeleton, Clip)>> {
    let package = of.files.package(path).ok_or("not there")?;
    let mut w = Walk::new(of, &package)?;
    let Some(one) = (0..w.pkg.exports.len()).find(|i| of.class(&w.me, *i).is_ok_and(|c| c == "AnimSequence")) else { return Ok(None) };
    let mut text = String::new();
    w.loose = true;
    w.own(one, &mut text)?;
    let props: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    // the skeleton's own id, what was stripped, and whether the clip is stored
    w.take(16)?;
    if w.take(2)?[0] & 1 == 0 || !w.flag()? {
        return no("a clip that is not cooked");
    }
    w.take(4)?;
    let bones = (0..w.count()?).map(|_| w.i32()).collect::<Res<Vec<_>>>()?;
    for _ in 0..w.count()? {
        w.name()?;
    }
    let long = w.i32()?;
    let long = usize::try_from(long).map_err(|e| e.to_string())?;
    let packed = if w.flag()? {
        let chunk = w.chunk;
        w.stored()?.bytes(of, &chunk)?.ok_or("a clip whose keys are not there")?.into_owned()
    } else {
        w.take(long)?.to_vec()
    };
    if packed.len() != long {
        return no("a clip cut short");
    }
    let codec = w.string()?;
    w.string()?;
    let curves = w.count()?;
    w.take(curves)?;
    let frames = usize::try_from(w.i32()?).map_err(|e| e.to_string())?;
    if props.get("AdditiveAnimType").is_some_and(|t| t != "EAdditiveAnimationType::AAT_None") || frames < 2 {
        return Ok(None);
    }
    let offsets = if codec.starts_with("AnimCompress_PerTrackCompression") {
        // each track says how it is packed, so the clip does not
        if w.take(4)? != [2, 6, 6, 6] {
            return no("a clip packed as its codec does not");
        }
        w.take(4)?;
        let of = |w: &mut Walk| w.u32().map(|n| n as usize);
        Some((of(&mut w)?, of(&mut w)?))
    } else if codec.starts_with("AnimBoneCompressionCodec_ACL") && !codec.contains("Database") {
        None
    } else {
        return no(format!("a clip packed with {codec}"));
    };
    let Some(path) = props["Skeleton"]["ObjectPath"].as_str().and_then(|p| p.rsplit_once('.')) else { return Ok(None) };
    let skeleton = skeleton(of, path.0)?;
    if frames.saturating_mul(bones.len().max(skeleton.names.len())) > MOST {
        return no("a clip of far too many frames");
    }
    let source = match props["RetargetSource"].as_str() {
        None | Some("None") => match props["RetargetSourceAssetReferencePose"].as_array() {
            Some(all) if !all.is_empty() => Some(all.iter().map(pose_of).collect::<Option<Vec<_>>>().ok_or("a clip's own pose")?),
            _ => None,
        },
        Some(name) => skeleton.sources.iter().find(|s| s.0 == name).map(|s| s.1.clone()),
    };
    #[allow(clippy::cast_possible_truncation)] // it was a float
    let number = |k: &str, usual: f32| props[k].as_f64().map_or(usual, |v| v as f32);
    let rate = number("RateScale", 1.0);
    let seconds = number("SequenceLength", 0.0) / if rate > 0.0 { rate } else { 1.0 };
    Ok(Some((skeleton, Clip { frames, seconds, bones, source, packed, offsets })))
}

#[allow(clippy::cast_possible_truncation)] // they were floats
fn pose_of(v: &Value) -> Option<Pose> {
    let of = |v: &Value, k: &str| v[k].as_f64().map(|v| v as f32);
    let three = |v: &Value| Some([of(v, "X")?, of(v, "Y")?, of(v, "Z")?]);
    let q = &v["Rotation"];
    Some(Pose { turn: [of(q, "X")?, of(q, "Y")?, of(q, "Z")?, of(q, "W")?], place: three(&v["Translation"])?, size: three(&v["Scale3D"])? })
}

impl Decoded {
    fn of(of: &Assets, library: &Path, path: &str) -> Res<Option<Decoded>> {
        let Some((skeleton, clip)) = clip(of, path)? else { return Ok(None) };
        let base = clip.source.as_ref().unwrap_or(&skeleton.rest);
        if base.len() < skeleton.rest.len() || clip.bones.iter().any(|b| usize::try_from(*b).map_or(true, |b| b >= base.len())) {
            return no("a clip for bones the skeleton does not have");
        }
        let tracks = if let Some((tracks, scales)) = clip.offsets {
            own_packing(&clip.packed, tracks, scales, clip.bones.len(), clip.frames).ok_or("a clip whose tracks do not read")?
        } else {
            let (keys, each) = acl::keys(library, &clip.packed, base, &clip.bones)?;
            let track = |k: &[Pose]| Track { turns: k.iter().map(|k| k.turn).collect(), places: k.iter().map(|k| k.place).collect(), ..Track::default() };
            keys.chunks_exact(each).map(track).collect()
        };
        Ok(Some(Decoded { tracks, skeleton, clip }))
    }

    fn base(&self) -> &[Pose] {
        self.clip.source.as_ref().unwrap_or(&self.skeleton.rest)
    }

    /// The keys of a bone. None: the clip does not move it.
    fn track(&self, bone: usize) -> Option<&Track> {
        self.tracks.get(self.clip.bones.iter().position(|b| usize::try_from(*b) == Ok(bone))?)
    }

    /// How high a bone is in the first frame.
    fn height(&self, name: &str) -> Option<f32> {
        let mut at = self.skeleton.names.iter().position(|n| n.eq_ignore_ascii_case(name));
        let mut chain = Vec::new();
        while let Some(b) = at {
            chain.push(b);
            at = self.skeleton.parents[b];
        }
        if chain.is_empty() {
            return None;
        }
        let (mut place, mut turn) = ([0.0; 3], [0.0, 0.0, 0.0, 1.0]);
        for b in chain.into_iter().rev() {
            let (own_turn, own_place) = self.track(b).map_or((self.base()[b].turn, self.base()[b].place), |t| (t.turns[0], t.places[0]));
            let moved = turned(own_place, turn);
            place = std::array::from_fn(|i| place[i] + moved[i]);
            turn = after(turn, own_turn);
        }
        Some(place[2])
    }
}

fn turned(v: Place, [x, y, z, w]: Turn) -> Place {
    let cross = |a: Place, b: Place| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let t = cross([x, y, z], v).map(|v| 2.0 * v);
    let u = cross([x, y, z], t);
    std::array::from_fn(|i| v[i] + w * t[i] + u[i])
}

fn after(a: Turn, b: Turn) -> Turn {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

fn dot(a: &Turn, b: &Turn) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3]
}

/// A turn and a place in the glb's axes and meters.
#[allow(clippy::cast_possible_truncation)] // the kit adds as doubles and keeps a float
fn shown(turn: Turn, place: Place) -> (Turn, Place) {
    let q = [-turn[0], -turn[2], -turn[1], turn[3]];
    let n = f64::from(q.iter().map(|v| f64::from(v * v)).sum::<f64>() as f32).sqrt() as f32;
    (if n > 0.0 { q.map(|v| v / n) } else { [0.0, 0.0, 0.0, 1.0] }, [place[0] * 0.01, place[2] * 0.01, place[1] * 0.01])
}

/// The key a frame is after, and how far it is to the next.
#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation, clippy::cast_sign_loss)] // the kit's own rounding, of small counts
fn between(times: &[f32], keys: usize, frame: usize, frames: usize) -> (usize, f32) {
    if frame == 0 || keys == 1 {
        return (0, 0.0);
    }
    let (x, part) = if times.is_empty() {
        let place = frame as f32 / frames as f32 * keys as f32;
        (place.floor() as usize, place - place.floor())
    } else {
        let x = times.partition_point(|t| *t <= frame as f32).saturating_sub(1);
        (x, times.get(x + 1).map_or(0.0, |next| (frame as f32 - times[x]) / (next - times[x])))
    };
    if x + 1 >= keys { (keys - 1, 0.0) } else { (x, part.max(0.0)) }
}

fn mixed(a: &Turn, b: &Turn, f: f32) -> Turn {
    let raw = dot(a, b);
    let cos = raw.abs();
    let (from, to) = if cos < 0.9999 {
        let angle = cos.acos();
        let over = 1.0 / angle.sin();
        (((1.0 - f) * angle).sin() * over, (f * angle).sin() * over)
    } else {
        (1.0 - f, f)
    };
    let to = if raw >= 0.0 { to } else { -to };
    let q: Turn = std::array::from_fn(|i| from * a[i] + to * b[i]);
    let long = dot(&q, &q);
    let by = quick(long);
    q.map(|v| v * by)
}

/// The kit's quick 1 / sqrt, whose error shows in the third digit.
pub(crate) fn quick(long: f32) -> f32 {
    let guess = f32::from_bits(0x5f37_59df - (long.to_bits() >> 1));
    guess * (1.5 - 0.5 * long * guess * guess)
}

impl Track {
    /// The bone at a frame, between its keys when there are more or fewer of those than frames.
    fn at(&self, frame: usize, frames: usize) -> (Turn, Place) {
        let (x, f) = between(&self.turned_at, self.turns.len(), frame, frames);
        let turn = if f > 0.0 { mixed(&self.turns[x], &self.turns[x + 1], f) } else { self.turns[x] };
        let (x, f) = between(&self.placed_at, self.places.len(), frame, frames);
        let place = self.places[x];
        (turn, if f > 0.0 { std::array::from_fn(|i| place[i] + (self.places[x + 1][i] - place[i]) * f) } else { place })
    }
}

/// Tracks that each say how they are packed (the engine's own codec): where each one's places and turns start, where its scales do, then the keys.
fn own_packing(all: &[u8], tracks: usize, scales: usize, bones: usize, frames: usize) -> Option<Vec<Track>> {
    let (starts, rest) = all.split_at_checked(tracks.checked_mul(4)?)?;
    let keys = rest.get(scales.checked_mul(4)?..)?;
    let starts: Vec<i32> = starts.as_chunks::<4>().0.iter().map(|b| i32::from_le_bytes(*b)).collect();
    if starts.len() != 2 * bones {
        return None;
    }
    let one = |start: i32| (start != -1).then(|| Packed::new(keys, usize::try_from(start).ok()?));
    starts
        .as_chunks::<2>()
        .0
        .iter()
        .map(|[place, turn]| {
            let (places, placed_at) = one(*place).map_or(Some((vec![[0.0; 3]], Vec::new())), |p| p?.read(frames, Packed::place))?;
            let (turns, turned_at) = one(*turn).map_or(Some((vec![[0.0, 0.0, 0.0, 1.0]], Vec::new())), |p| p?.read(frames, Packed::turn))?;
            Some(Track { turns, turned_at, places, placed_at })
        })
        .collect()
}

/// One bone's places or turns.
struct Packed<'a> {
    b: &'a [u8],
    o: usize,
    kind: u32,
    /// which of x, y, and z are stored, and whether each key has its time
    has: u32,
    keys: usize,
    low: Place,
    span: Place,
}

impl<'a> Packed<'a> {
    fn new(b: &'a [u8], o: usize) -> Option<Packed<'a>> {
        let mut p = Packed { b, o, kind: 0, has: 0, keys: 0, low: [0.0; 3], span: [0.0; 3] };
        let head = p.word()?;
        (p.kind, p.has, p.keys) = (head >> 28, head >> 24 & 15, (head & 0xFF_FFFF) as usize);
        if p.kind == 3 {
            for i in (0..3).filter(|i| head >> (24 + i) & 1 == 1) {
                (p.low[i], p.span[i]) = (p.float()?, p.float()?);
            }
        }
        (p.keys > 0).then_some(p)
    }
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let b = self.b.get(self.o..self.o + N)?.try_into().ok()?;
        self.o += N;
        Some(b)
    }
    fn word(&mut self) -> Option<u32> {
        self.take().map(u32::from_le_bytes)
    }
    fn float(&mut self) -> Option<f32> {
        self.take().map(f32::from_le_bytes)
    }
    fn short(&mut self) -> Option<f32> {
        self.take().map(u16::from_le_bytes).map(f32::from)
    }
    fn stored(&self, i: usize) -> bool {
        self.has >> i & 1 == 1
    }

    fn read<T>(mut self, frames: usize, key: impl Fn(&mut Self) -> Option<T>) -> Option<(Vec<T>, Vec<f32>)> {
        if self.keys > frames {
            return None;
        }
        let keys = (0..self.keys).map(|_| key(&mut self)).collect::<Option<Vec<_>>>()?;
        self.o = self.o.next_multiple_of(4);
        let times = if self.has & 8 == 0 || self.keys < 2 {
            Vec::new()
        } else if frames < 256 {
            (0..self.keys).map(|_| self.take::<1>().map(|b| f32::from(b[0]))).collect::<Option<_>>()?
        } else {
            (0..self.keys).map(|_| self.short()).collect::<Option<_>>()?
        };
        Some((keys, times))
    }

    fn place(&mut self) -> Option<Place> {
        let mut v = [0.0; 3];
        match self.kind {
            0 | 1 => {
                for i in 0..3 {
                    if self.has & 7 == 0 || self.stored(i) {
                        v[i] = self.float()?;
                    }
                }
            }
            2 => {
                for i in 0..3 {
                    if self.stored(i) {
                        v[i] = self.short()? - 255.0;
                    }
                }
            }
            3 => {
                let w = self.word()?;
                v = self.within([w & 1023, w >> 10 & 2047, w >> 21], [511.0, 1023.0, 1023.0]);
            }
            6 => {}
            _ => return None,
        }
        Some(v)
    }

    #[allow(clippy::cast_precision_loss)] // eleven bits
    fn within(&self, parts: [u32; 3], middle: Place) -> Place {
        std::array::from_fn(|i| (parts[i] as f32 - middle[i]) / middle[i] * self.span[i] + self.low[i])
    }

    #[allow(clippy::cast_precision_loss)] // eleven bits
    fn turn(&mut self) -> Option<Turn> {
        let mut v = [0.0; 3];
        match self.kind {
            0 | 1 => v = [self.float()?, self.float()?, self.float()?],
            2 => {
                for i in 0..3 {
                    if self.stored(i) {
                        v[i] = (self.short()? - 32767.0) / 32767.0;
                    }
                }
            }
            3..=5 => {
                let w = self.word()?;
                let parts = [w >> 21, w >> 10 & 2047, w & 1023];
                v = match self.kind {
                    3 => self.within(parts, [1023.0, 1023.0, 511.0]),
                    4 => std::array::from_fn(|i| (parts[i] as f32 - [1023.0, 1023.0, 511.0][i]) / [1023.0, 1023.0, 511.0][i]),
                    // three bits of power and the rest a fraction, under a sign
                    _ => [(parts[0], 7), (parts[1], 7), (parts[2], 6)].map(|(p, n)| {
                        let sign = p >> (n + 3) << 31;
                        f32::from_bits(sign | (p >> n & 7) + 123 << 23 | (p & (1 << n) - 1) << (23 - n))
                    }),
                };
            }
            6 => {}
            _ => return None,
        }
        let left = 1.0 - v[0] * v[0] - v[1] * v[1] - v[2] * v[2];
        Some([v[0], v[1], v[2], if left > 0.0 { left.sqrt() } else { 0.0 }])
    }
}

/// The first of `paths` that moves enough of the glb's `joints` (lower case, any one for a `prop`), as the kit's idle.json and idle.bin.
pub(crate) fn idle(of: &Assets, library: &Path, paths: &[String], joints: &HashSet<String>, prop: bool, lobby: bool) -> Res<(Value, Vec<u8>)> {
    let mut wanted: HashSet<&str> = joints.iter().map(String::as_str).filter(|j| prop || core(j)).collect();
    if wanted.is_empty() {
        wanted = joints.iter().map(String::as_str).collect();
    }
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation, clippy::cast_sign_loss)] // a count of bones
    let need = if prop { 1 } else { wanted.len().min(((wanted.len() as f64 * 0.6).ceil() as usize).max(8)) };
    let mut hanging = None;
    for path in paths {
        if of.files.at(path).is_none() {
            continue;
        }
        let Some(all) = Decoded::of(of, library, path)? else { continue };
        let moved = (0..all.skeleton.names.len()).filter(|b| wanted.contains(all.skeleton.names[*b].to_lowercase().as_str()) && all.track(*b).is_some()).count();
        if moved < need {
            continue;
        }
        if !prop && all.height("head").zip(all.height("pelvis")).is_some_and(|(head, pelvis)| head <= pelvis) {
            hanging.get_or_insert((path, all));
            continue;
        }
        return Ok(written(path, &all, joints, lobby));
    }
    Ok(hanging.map_or_else(|| (json!({"v": 1, "none": "no_match"}), Vec::new()), |(path, all)| written(path, &all, joints, lobby)))
}

fn rounded(v: f64, by: f64) -> f64 {
    (v * by).round_ties_even() / by
}

fn written(path: &str, all: &Decoded, joints: &HashSet<String>, lobby: bool) -> (Value, Vec<u8>) {
    let frames = all.clip.frames;
    let (mut turns, mut places, mut tracks) = (Vec::<u8>::new(), Vec::<u8>::new(), Vec::new());
    for (i, name) in all.skeleton.names.iter().enumerate() {
        let (Some(_), Some(keys), true) = (all.skeleton.parents[i], all.track(i), joints.contains(&name.to_lowercase())) else { continue };
        let (rest_turn, rest_place) = shown(all.base()[i].turn, all.base()[i].place);
        let (mut q, mut t) = (Vec::with_capacity(frames), Vec::with_capacity(frames));
        for f in 0..frames {
            let (turn, place) = keys.at(f, frames);
            let (mut turn, place) = shown(turn, place);
            // the short way from the key before
            if q.last().is_some_and(|before| dot(&turn, before) < 0.0) {
                turn = turn.map(|v| -v);
            }
            q.push(turn);
            t.push(place);
        }
        let same_turn = |a: &Turn, b: &Turn| f64::from(1.0 - dot(a, b).abs()) < 1e-7;
        let same_place = |a: &Place, b: &Place| f64::from((0..3).map(|k| (a[k] - b[k]) * (a[k] - b[k])).sum::<f32>().sqrt()) < 1e-4;
        let count = |still: bool, rest: bool| if still && rest { 0 } else if still { 1 } else { frames };
        let turn_keys = count(q.iter().all(|v| same_turn(v, &q[0])), same_turn(&q[0], &rest_turn));
        let place_keys = count(t.iter().all(|v| same_place(v, &t[0])), same_place(&t[0], &rest_place));
        if turn_keys + place_keys == 0 {
            continue;
        }
        let round = |v: &[f32]| v.iter().map(|v| rounded(f64::from(*v), 1e6)).collect::<Vec<_>>();
        tracks.push(json!({
            "b": name, "m": u8::from(core(name)), "q": turn_keys, "qo": turns.len(), "t": place_keys, "to": places.len(),
            "rq": round(&rest_turn), "rt": round(&rest_place),
        }));
        #[allow(clippy::cast_possible_truncation)] // kept within 16 bits
        let short = |v: f32| f64::from(v * 32767.0).round_ties_even().clamp(-32767.0, 32767.0) as i16;
        turns.extend(q[..turn_keys].iter().flatten().flat_map(|v| short(*v).to_le_bytes()));
        places.extend(t[..place_keys].iter().flatten().flat_map(|v| v.to_le_bytes()));
    }
    if tracks.is_empty() {
        return (json!({"v": 1, "none": "no_motion"}), Vec::new());
    }
    turns.resize(turns.len().next_multiple_of(4), 0);
    for t in &mut tracks {
        t["to"] = json!(t["to"].as_u64().unwrap_or(0) + turns.len() as u64);
    }
    turns.append(&mut places);
    let seconds = rounded(f64::from(all.clip.seconds), 1e4);
    (json!({"v": 1, "anim": path, "frames": frames, "seconds": seconds, "mesh": if lobby { "lobby" } else { "battle" }, "bin": "idle.bin", "tracks": tracks}), turns)
}

/// shortcut: clips are unpacked by the kit's own small library, in this process. Read them here once the kit's reader is not shipped anymore.
mod acl {
    use super::{no, Path, Pose, Res, MOST};

    /// The library this was checked with. Another one is not loaded, and the kit's reader answers.
    const KNOWN: &str = "38d4100061c65d0215404f0198c66898405f35f39e868cdb9ff9e0ffec0ab6ba";

    #[cfg(not(windows))]
    pub(super) fn keys(_: &Path, _: &[u8], _: &[Pose], _: &[i32]) -> Res<(Vec<Pose>, usize)> {
        no("clips are read on Windows only")
    }

    /// Each track's keys one after the other, and how many each has. `bones`: each an index in `base`.
    #[cfg(windows)]
    pub(super) fn keys(library: &Path, packed: &[u8], base: &[Pose], bones: &[i32]) -> Res<(Vec<Pose>, usize)> {
        use std::ffi::{c_char, CStr};
        let word = |i: usize| packed.get(4 * i..4 * i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
        // its length, a hash, a mark, its version and kind, then how many tracks and samples there are
        let (Some(size), Some(tracks), Some(samples), Some(more)) = (word(0), word(4), word(5), word(7)) else { return no("a clip cut short") };
        if size != packed.len() || tracks != bones.len() || samples == 0 || tracks.saturating_mul(samples) > MOST || packed[15] != 12 {
            return no("a clip that is not what its tracks say");
        }
        let lib = lib(library).ok_or("the library that unpacks clips is not the one known here")?;
        // the library reads 16 bytes at a time, from a start that 16 divides
        let mut held = vec![0u128; size.div_ceil(16) + 4];
        // SAFETY: the library's hash is pinned, the clip is whole by its own, `held` is long and aligned enough, bones are within `base`, and `out` holds tracks times samples poses
        let out = unsafe {
            std::ptr::copy_nonoverlapping(packed.as_ptr(), held.as_mut_ptr().cast::<u8>(), size);
            let wrong: *const c_char = (lib.valid)(held.as_ptr().cast(), true);
            if wrong.is_null() || !CStr::from_ptr(wrong).is_empty() {
                return no("a damaged clip");
            }
            let mut out = vec![Pose::default(); tracks * samples];
            (lib.read)(held.as_ptr().cast(), base.as_ptr(), bones.as_ptr(), out.as_mut_ptr());
            out
        };
        if more >> 30 & 1 == 0 {
            return Ok((out, samples));
        }
        // the last key of one that repeats is its first, and is left out
        Ok((out.chunks_exact(samples).flat_map(|t| t.iter().chain(&t[..1])).copied().collect(), samples + 1))
    }

    #[cfg(windows)]
    struct Library {
        valid: unsafe extern "C" fn(*const std::ffi::c_void, bool) -> *const std::ffi::c_char,
        read: unsafe extern "C" fn(*const std::ffi::c_void, *const Pose, *const i32, *mut Pose),
    }

    #[cfg(windows)]
    fn lib(path: &Path) -> Option<&'static Library> {
        use sha2::{Digest, Sha256};
        use std::ffi::{c_void, CStr};
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        extern "system" {
            fn LoadLibraryW(name: *const u16) -> *mut c_void;
            fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
        }
        static LIBRARY: std::sync::OnceLock<Option<Library>> = std::sync::OnceLock::new();
        LIBRARY
            .get_or_init(|| {
                if format!("{:x}", Sha256::digest(std::fs::read(path).ok()?)) != KNOWN {
                    return None;
                }
                let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
                // SAFETY: a library with a pinned hash, and its functions as its source declares them
                unsafe {
                    let lib = LoadLibraryW(wide.as_ptr());
                    let find = |name: &CStr| Some(GetProcAddress(lib, name.as_ptr().cast())).filter(|f| !lib.is_null() && !f.is_null());
                    Some(Library { valid: std::mem::transmute::<*mut c_void, _>(find(c"nCompressedTracks_IsValid")?), read: std::mem::transmute::<*mut c_void, _>(find(c"nReadACLData")?) })
                }
            })
            .as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// RX_KIT_IDLES: a folder with the kit's idle.json and idle.bin anywhere in it, RX_KIT_NATIVE: its unpacking library.
    #[test]
    #[ignore = "needs the game's files and the kit's answers"]
    fn clips_the_same_as_the_kit() {
        let var = |n: &str| PathBuf::from(std::env::var(n).unwrap());
        let mods: Vec<_> = ["dance"].iter().map(|k| var("RX_KIT_MODS").join(k)).collect();
        let of = crate::xtra_preview_json::tests::assets(&var("RX_PAKS"), &var("RX_USMAP"), &mods);
        let (mut seen, mut wrong) = (0, 0);
        for f in walkdir::WalkDir::new(var("RX_KIT_IDLES")).into_iter().flatten().filter(|f| f.file_name() == "idle.json") {
            let kit: Value = serde_json::from_slice(&std::fs::read(f.path()).unwrap()).unwrap();
            let Some(path) = kit["anim"].as_str() else { continue };
            let bin = std::fs::read(f.path().with_file_name("idle.bin")).unwrap();
            let joints = kit["tracks"].as_array().unwrap().iter().map(|t| t["b"].as_str().unwrap().to_lowercase()).collect();
            let start = std::time::Instant::now();
            let ours = idle(&of, &var("RX_KIT_NATIVE"), &[path.to_string()], &joints, false, kit["mesh"] == "lobby");
            let took = start.elapsed();
            let said = match ours {
                Err(e) => format!("error {e}"),
                Ok((text, keys)) => {
                    let off = keys.iter().zip(&bin).filter(|(a, b)| a != b).count();
                    let track = |v: &Value| v["tracks"].as_array().map_or(0, Vec::len);
                    let first = text["tracks"].as_array().and_then(|a| a.iter().zip(kit["tracks"].as_array().unwrap()).find(|(a, b)| a != b).map(|(a, b)| format!("{a} | {b}")));
                    if text == kit && keys == bin {
                        "the same".into()
                    } else {
                        format!("{} tracks | {}, {} bytes | {}, {off} differ, {first:?} {:.200} | {:.200}", track(&text), track(&kit), keys.len(), bin.len(), text.to_string(), kit.to_string())
                    }
                }
            };
            seen += 1;
            wrong += usize::from(said != "the same");
            println!("{path} {took:?} {said}");
        }
        assert!(seen > 0 && wrong == 0);
    }

    #[test]
    fn the_bones_of_a_body() {
        for (name, is) in [("Pelvis", true), ("spine_03", true), ("spine_3", false), ("hand_l", true), ("hand_x", false), ("ik_hand_l", false), ("neck_01", true)] {
            assert_eq!(core(name), is, "{name}");
        }
    }

    #[test]
    fn keys_between_frames() {
        let mut two = Track { turns: vec![[0.0, 0.0, 0.0, 1.0]], places: vec![[0.0; 3], [4.0, 0.0, 0.0]], ..Track::default() };
        assert_eq!([0, 1, 2, 3].map(|f| two.at(f, 4).1[0]), [0.0, 2.0, 4.0, 4.0]);
        two.placed_at = vec![0.0, 3.0];
        assert_eq!([0, 1, 2, 3].map(|f| two.at(f, 4).1[0]), [0.0, 4.0 / 3.0, 8.0 / 3.0, 4.0]);
        assert_eq!(turned([1.0, 0.0, 0.0], after([0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 1.0, 0.0])), [1.0, 0.0, 0.0]);
    }

    #[test]
    fn tracks_with_their_own_packing() {
        let mut b = Vec::new();
        // no places, turns at 0, and one unused scale
        for i in [-1i32, 0, -1] {
            b.extend(i.to_le_bytes());
        }
        // two turns of 16 bits, only z, each with its time
        b.extend((2u32 << 28 | 12 << 24 | 2).to_le_bytes());
        b.extend([32767u16, 65534].iter().flat_map(|v| v.to_le_bytes()));
        b.extend([0, 9]);
        let all = own_packing(&b, 2, 1, 1, 10).unwrap();
        assert_eq!((&all[0].turns, &all[0].turned_at), (&vec![[0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 0.0]], &vec![0.0, 9.0]));
        assert_eq!(all[0].places, [[0.0; 3]]);
        assert!(own_packing(&b[..b.len() - 1], 2, 1, 1, 10).is_none() && own_packing(&b, 2, 1, 2, 10).is_none() && own_packing(&b, 2, 1, 1, 1).is_none());
    }
}
