//! MVP scenes in full color, edited on bytes without mappings so a new MVP is covered as soon as a game update brings it.
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::Path;

use rayon::prelude::*;

use crate::vfx_updater::progress::NoOpProgressSink;
use crate::vfx_updater::uasset_tool::pack_to_iostore;
use crate::xtra_attack_defend::{int, string};
use crate::xtra_container_write::ends_whole;
use crate::xtra_asset_read::Scripts;
use crate::xtra_iostore_read::{aes_key, package_imports, package_names, Index};
use crate::xtra_zen::{export_hash, name_hash, Name, Package};

pub(crate) const ID: &str = "full-color-mvps";
const PACKAGE_TAG: [u8; 4] = [0xC1, 0x83, 0x2A, 0x9E];
const CHANGED: &str = "The game changed how it stores its MVP scenes, so they stay as the game ships them";
/// The game's own see-through material.
const HIDDEN: &str = "/Game/Marvel/Characters/Common/Materials/M_Hide";
const LAST_FRAME: &str = "M_MVPLastFrame";
type Rule = fn(f64) -> f64;
/// The ticks in a second of every scene.
const SECOND: i32 = 24_000;
/// How long before its final still a scene starts to flash white and take its set apart, which the still was to cover.
const LEAD: i32 = SECOND * 3 / 10;

/// The game's switches for the screen effects drawn over the hero. Their usual value in its own scenes is 0.
const SWITCHES: [&str; 10] = [
    "BlackWhiteSwitch", "VignetteSwitch", "CutOutFlashSwitch", "GradientDotSwitch", "HueSeparateSwitch",
    "NoiseSwitch", "PosterEdgeSwitch", "RimDotSwitch", "ShadowLineSwitch", "FlowNoiseSwitch",
];

fn effect(name: &str) -> bool {
    SWITCHES.contains(&name) || ["BlackWhite", "Vignette_", "SceneBlackWhite"].iter().any(|p| name.starts_with(p))
}

/// The neutral value of a camera setting that recolors the picture. Gamma and gain keep what lights the scene, not what washes it out.
fn neutral(setting: &str) -> Option<Rule> {
    let starts = |list: &[&str]| list.iter().any(|p| setting.starts_with(p));
    Some(match setting {
        "VignetteIntensity" | "EnableMVPExpandCharacterFillDepth" | "FilmGrainIntensity" | "SceneFringeIntensity" | "WhiteTint" => |_| 0.0,
        "WhiteTemp" => |_| 6500.0,
        "ColorGamma" | "ColorGain" => |v| v.clamp(1.0, 2.0),
        _ if starts(&["ColorSaturation", "ColorContrast", "ColorGamma", "ColorGain"]) => |_| 1.0,
        _ if starts(&["ColorOffset"]) => |_| 0.0,
        _ => return None,
    })
}

/// The camera setting a property path such as Settings.ColorGain names.
fn setting(path: &str) -> Option<(&str, Rule)> {
    let name = path.strip_prefix("Settings.").or_else(|| path.strip_prefix("PostProcessSettings."))?;
    Some((name, neutral(name)?))
}

fn num(raw: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(raw.get(at..at.checked_add(4)?)?.try_into().ok()?) as usize)
}

struct Export {
    class: String,
    /// The export it sits in, counted from 1, or 0.
    outer: usize,
    at: Range<usize>,
}

struct Header {
    names: Vec<String>,
    /// Where the field after the package name starts: every later field is a fixed distance from it.
    fields: usize,
    exports: Vec<Export>,
}

/// Offsets into the summary, from `Header::fields`.
const NAMES: usize = 4;
const EXPORTS: usize = 28;
const IMPORTS: usize = 36;
const IMPORT_SIZE: usize = 32;
const EXPORT_SIZE: usize = 96;
/// The offsets a cooked material's header keeps past its names, and the 8 byte one where its body ends.
const OFFSETS: [usize; 6] = [16, 32, 40, 44, 136, 160];
const BULK: usize = 140;

/// A cooked package's header, None unless its tables sit exactly where this layout puts them.
fn header(raw: &[u8], body: usize) -> Option<Header> {
    if !raw.starts_with(&PACKAGE_TAG) || num(raw, 24)? != 0 || num(raw, 28)? != raw.len() { return None; }
    let mut fields = 32;
    string(raw, &mut fields)?;
    let table = |at: usize| Some((num(raw, fields + at)?, num(raw, fields + at + 4)?));
    let ((name_count, mut at), (export_count, exports_at), (import_count, imports_at)) = (table(NAMES)?, table(EXPORTS)?, table(IMPORTS)?);
    if import_count.checked_mul(IMPORT_SIZE)?.checked_add(imports_at)? != exports_at { return None; }
    if export_count.checked_mul(EXPORT_SIZE)?.checked_add(exports_at)? > raw.len() { return None; }
    let mut names = Vec::new();
    for _ in 0..name_count {
        names.push(string(raw, &mut at)?);
        at += 4;
    }
    let mut exports = Vec::with_capacity(export_count);
    for entry in (0..export_count).map(|i| exports_at + i * EXPORT_SIZE) {
        let class = match int(raw, &mut { entry })? {
            c if c < 0 => names.get(num(raw, imports_at + (c.unsigned_abs() as usize - 1) * IMPORT_SIZE + 20)?)?.clone(),
            _ => String::new(),
        };
        let long = |at: usize| usize::try_from(u64::from_le_bytes(raw.get(at..at + 8)?.try_into().ok()?)).ok();
        let from = long(entry + 36)?.checked_sub(raw.len())?;
        let to = from.checked_add(long(entry + 28)?)?;
        if to > body { return None; }
        exports.push(Export { class, outer: usize::try_from(int(raw, &mut { entry + 12 })?).unwrap_or(0), at: from..to });
    }
    Some(Header { names, fields, exports })
}

/// An animated value: its keys, then the value it has without any.
struct Curve {
    wide: bool,
    first: usize,
    count: usize,
    default: usize,
    end: usize,
}

impl Curve {
    /// None unless every length and flag of a curve reads as one from `at`.
    fn read(raw: &[u8], at: usize, end: usize) -> Option<Curve> {
        let count = num(raw, at + 6)?;
        if *raw.get(at)? > 5 || *raw.get(at + 1)? > 5 || num(raw, at + 2)? != 4 || count > 100_000 { return None; }
        let values = at + 10 + 4 * count;
        let stride = num(raw, values)?;
        let wide = match stride { 28 => false, 32 => true, _ => return None };
        let default = values + 8 + stride * count;
        let after = default + if wide { 8 } else { 4 };
        let rate = |at: usize, most: usize| num(raw, at).is_some_and(|v| (1..=most).contains(&v));
        let good = num(raw, values + 4)? == count && num(raw, after)? <= 1 && rate(after + 4, 1_000_000) && rate(after + 8, 1001)
            && num(raw, after + 12)? <= 1 && after + 16 <= end;
        good.then_some(Curve { wide, first: values + 8, count, default, end: after + 16 })
    }

    /// Every curve between `at` and `end`, in order.
    fn all(raw: &[u8], span: &Range<usize>) -> Vec<(usize, Curve)> {
        let (mut out, mut at) = (Vec::new(), span.start);
        while at < span.end {
            if let Some(curve) = Curve::read(raw, at, span.end) {
                let next = curve.end;
                out.push((at, curve));
                at = next;
            } else {
                at += 1;
            }
        }
        out
    }

    fn value(&self, raw: &[u8], at: usize) -> f64 {
        if self.wide { f64::from_le_bytes(raw[at..at + 8].try_into().unwrap()) } else { f64::from(f32::from_le_bytes(raw[at..at + 4].try_into().unwrap())) }
    }

    /// Where each key's value is.
    fn keys(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.count).map(|k| self.first + if self.wide { 32 } else { 28 } * k)
    }

    fn steps(&self, raw: &[u8], key: usize) -> bool { raw[key + if self.wide { 28 } else { 24 }] == 1 }

    /// The first key of what the still was to cover: a jump past `from`. `least` is the smallest that counts.
    fn cut(&self, raw: &[u8], times: &[i32], from: i32, least: f64) -> Option<usize> {
        let keys: Vec<usize> = self.keys().collect();
        if !times.is_sorted() { return None; }
        let steps = |at: usize| self.steps(raw, at);
        let moved = |k: usize| (self.value(raw, keys[k]) - self.value(raw, keys[k - 1])).abs();
        let took = |k: usize| if steps(keys[k - 1]) { 1 } else { (i64::from(times[k]) - i64::from(times[k - 1])).max(1) };
        #[allow(clippy::cast_precision_loss)] // a difference of two 4 byte times
        let speed = |k: usize| moved(k) / took(k) as f64;
        // a move already under way goes on: a jump comes at once, out of rest, or much faster than the last few keys
        (1..times.len()).find(|&k| times[k] > from && moved(k) > least && (took(k) <= i64::from(SECOND / 10) || times[k - 1] >= from)
            && (steps(keys[k - 1]) || (k > 1 && moved(k - 1) <= least) || speed(k) > 4.0 * (k.saturating_sub(4).max(1)..k).map(speed).fold(0.0, f64::max)))
    }

    /// Whether a short fade that was under way at `from` is over for good at `first`. Held before that, the scene would stay dark.
    fn clears(&self, raw: &[u8], times: &[i32], from: i32, first: usize) -> bool {
        let keys: Vec<usize> = self.keys().collect();
        let over = |k: usize| self.value(raw, keys[k]) - self.value(raw, keys[first]);
        let Some(last) = (0..first).rev().find(|&k| over(k) <= 0.001) else { return false };
        let began = times[if self.steps(raw, keys[last]) { last + 1 } else { last }];
        over(last) >= -0.001 && last + 1 < first && began <= from && i64::from(times[first]) - i64::from(began) <= i64::from(LEAD)
            && (first..keys.len()).all(|k| over(k).abs() <= 0.001)
    }

    /// Every key from `first` on takes the value of the one before it. Whether one changed.
    fn hold(&self, raw: &mut [u8], first: usize) -> bool {
        let width = if self.wide { 8 } else { 4 };
        let before = self.first + (width + 24) * (first - 1);
        let value = raw[before..before + width].to_vec();
        let old = raw[before..self.default].to_vec();
        raw[before + width + 4..before + width + 8].fill(0);
        for at in self.keys().skip(first).collect::<Vec<_>>() {
            raw[at..at + width].copy_from_slice(&value);
            raw[at + width..at + width + 8].fill(0);
        }
        raw[before..self.default] != old[..]
    }

    /// Whether a value changed. A changed key, and every key of a curve that is now flat, loses its slope so nothing overshoots.
    #[allow(clippy::cast_possible_truncation, clippy::float_cmp)] // a narrow curve stores f32, and only an exact change counts
    fn set(&self, raw: &mut [u8], rule: Rule) -> bool {
        let width = if self.wide { 8 } else { 4 };
        let slots: Vec<usize> = self.keys().chain([self.default]).collect();
        let new: Vec<f64> = slots.iter().map(|&at| rule(self.value(raw, at))).collect();
        let flat = new.iter().all(|v| *v == new[0]);
        let mut changed = false;
        for (&at, &value) in slots.iter().zip(&new) {
            let moved = self.value(raw, at) != value;
            if moved {
                if self.wide { raw[at..at + 8].copy_from_slice(&value.to_le_bytes()); } else { raw[at..at + 4].copy_from_slice(&(value as f32).to_le_bytes()); }
                changed = true;
            }
            if at != self.default && (moved || flat) {
                let slopes = &mut raw[at + width..at + width + 8];
                changed |= slopes.iter().any(|&byte| byte != 0);
                slopes.fill(0);
            }
        }
        changed
    }
}

/// How a track names its setting: the places of two names in a row.
fn pair_of(leaf: usize, path: usize) -> Option<[u8; 16]> {
    let mut pair = [0; 16];
    pair[..4].copy_from_slice(&u32::try_from(leaf).ok()?.to_le_bytes());
    pair[8..12].copy_from_slice(&u32::try_from(path).ok()?.to_le_bytes());
    Some(pair)
}

/// The scene with its recoloring neutral and every other byte kept, None when it has none.
fn recolor(head: &Header, raw: &[u8]) -> Option<Vec<u8>> {
    let mut out = raw.to_vec();
    let index = |name: &str| head.names.iter().position(|n| n == name);
    // a track names its setting as two names in a row: ColorGain, Settings.ColorGain
    let settings: Vec<([u8; 16], Rule)> = head.names.iter().enumerate().filter_map(|(path, name)| {
        let (leaf, rule) = setting(name)?;
        Some((pair_of(index(leaf)?, path)?, rule))
    }).collect();
    let mut changed = false;
    for section in head.exports.iter().filter(|e| e.outer > 0 && e.class.ends_with("Section")) {
        let Some(track) = head.exports.get(section.outer - 1) else { continue };
        if track.class == "MovieSceneMaterialParameterCollectionTrack" {
            let (mut last, mut on) = (section.at.start, false);
            for (at, curve) in Curve::all(raw, &section.at) {
                // a color's four curves follow one another under one name
                if at != last || at == section.at.start {
                    on = at >= last + 8 && num(raw, at - 4) == Some(0) && num(raw, at - 8).and_then(|n| head.names.get(n)).is_some_and(|n| effect(n));
                }
                last = curve.end;
                changed |= on && curve.set(&mut out, |_| 0.0);
            }
        } else if track.class.starts_with("MovieScene") && track.class.ends_with("Track") && !settings.is_empty() {
            let bytes = &raw[track.at.clone()];
            let Some((_, rule)) = settings.iter().find(|(pair, _)| bytes.windows(16).any(|w| w == pair)) else { continue };
            for (_, curve) in Curve::all(raw, &section.at) { changed |= curve.set(&mut out, *rule); }
        }
    }
    changed.then_some(out)
}

fn times(raw: &[u8], at: usize, count: usize) -> Vec<i32> {
    raw[at..at + 4 * count].chunks_exact(4).map(|t| i32::from_le_bytes(t.try_into().unwrap())).collect()
}

/// The properties saved at `at`, each by its place in its class and whether it is zero and so has no value, and where the first value is.
fn saved(raw: &[u8], mut at: usize) -> Option<(Vec<(usize, bool)>, usize)> {
    /// Far more than a section or a channel has, of runs and of properties.
    const MOST: usize = 32;
    let mut runs: Vec<u16> = Vec::new();
    while runs.last().is_none_or(|run| run & 0x100 == 0) {
        if runs.len() == MOST { return None; }
        runs.push(u16::from_le_bytes(raw.get(at..at + 2)?.try_into().ok()?));
        at += 2;
    }
    if runs.iter().map(|run| usize::from(run >> 9)).sum::<usize>() > MOST { return None; }
    let masked = runs.iter().filter(|run| *run & 0x80 != 0).map(|run| usize::from(run >> 9)).sum();
    let mask = raw.get(at..at + crate::xtra_layout_write::mask_len(masked))?;
    let (mut all, mut place, mut bit) = (Vec::new(), 0, 0);
    for run in runs {
        place += usize::from(run & 0x7f);
        for _ in 0..run >> 9 {
            let zero = run & 0x80 != 0 && { bit += 1; mask[(bit - 1) / 8] >> ((bit - 1) % 8) & 1 == 1 };
            all.push((place, zero));
            place += 1;
        }
    }
    Some((all, at + mask.len()))
}

/// An on or off section's key times, and where their values are, a byte each. None unless every part of its channel is where the section says.
fn switch(raw: &[u8], span: &Range<usize>) -> Option<(Vec<i32>, Range<usize>)> {
    /// Where a section's class lists its channel, and the channel its key times, its two flags, and its values.
    const CHANNEL: usize = 1;
    const TIMES: usize = 0;
    const FLAGS: Range<usize> = 1..3;
    const VALUES: usize = 3;
    let raw = raw.get(..span.end)?;
    let (section, at) = saved(raw, span.start)?;
    let mut full = section.iter().filter(|p| !p.1);
    if full.next()?.0 != CHANNEL { return None; }
    let (channel, mut at) = saved(raw, at)?;
    let (mut keys, mut values) = (None, None);
    for (place, zero) in channel {
        if FLAGS.contains(&place) {
            if !zero {
                if *raw.get(at)? > 1 { return None; }
                at += 1;
            }
            continue;
        }
        let count = num(raw, at).filter(|c| !zero && (1..=100_000).contains(c))?;
        let from = at + 4;
        at = from + count * if place == TIMES { 4 } else { 1 };
        raw.get(from..at)?;
        match place { TIMES => keys = Some(times(raw, from, count)), VALUES => values = Some(from..at), _ => return None }
    }
    let (keys, values) = (keys?, values?);
    // every other property it lists takes a byte or more
    if raw.len() - at < full.count() { return None; }
    (keys.len() == values.len() && keys.is_sorted() && raw[values.clone()].iter().all(|v| *v < 2)).then_some((keys, values))
}

/// The number of the screen effect whose strength a property path sets. The first two are on in every scene.
fn slot(path: &str) -> Option<usize> {
    path.strip_prefix("Settings.WeightedBlendables.Array[")?.strip_suffix("].Weight")?.parse().ok().filter(|n| *n > 1)
}

/// When a scene's final still comes up: the last screen effect that turns on near its end and stays on.
fn still_at(head: &Header, raw: &[u8]) -> Option<i32> {
    /// How the scene's own rate, 24000 a second, follows the time it ends at.
    const RATE: [u8; 8] = [0, 3, 0xC0, 0x5D, 0, 0, 0, 3];
    let scene = &raw[head.exports.iter().find(|e| e.class == "MovieScene")?.at.clone()];
    let end = scene.windows(RATE.len()).position(|w| w == RATE)?.checked_sub(4)?;
    let end = int(scene, &mut { end })?;
    let leaf = head.names.iter().position(|n| n == "Weight")?;
    let pairs: Vec<[u8; 16]> = head.names.iter().enumerate().filter(|(_, n)| slot(n).is_some()).filter_map(|(i, _)| pair_of(leaf, i)).collect();
    head.exports.iter().filter(|e| e.outer > 0 && e.class == "MovieSceneFloatSection").filter_map(|section| {
        let track = &raw[head.exports.get(section.outer - 1)?.at.clone()];
        if !pairs.iter().any(|p| track.windows(16).any(|w| w == p)) { return None; }
        let (at, curve) = Curve::all(raw, &section.at).into_iter().next()?;
        let mut times = times(raw, at + 10, curve.count);
        if !times.is_sorted() { return None; }
        // what an effect does past the end is never seen
        times.truncate(times.partition_point(|t| *t < end));
        let on: Vec<bool> = curve.keys().take(times.len()).map(|k| curve.value(raw, k) > 0.02).collect();
        let up = on.iter().rposition(|on| !on)? + 1;
        times.get(up).copied().filter(|t| *t >= end / 10 * 7)
    }).max()
}

/// A scene and the parts it plays share the start of their names, such as LS_1014301307.
fn group(path: &str) -> String {
    path.rsplit('/').next().unwrap_or_default().to_ascii_lowercase().splitn(3, '_').take(2).collect::<Vec<_>>().join("_")
}

/// When the final still of each group of scenes comes up. The scene that plays the others has the say. None: one that cannot be read, so its group is not held.
fn stills(found: Vec<(&str, Option<Option<i32>>)>) -> HashMap<String, i32> {
    let mut all: HashMap<String, (bool, i32)> = HashMap::new();
    let lost: HashSet<String> = found.iter().filter(|(_, still)| still.is_none()).map(|(path, _)| group(path)).collect();
    for (path, at) in found.into_iter().filter_map(|(path, still)| Some((path, still??))) {
        let of = group(path);
        if lost.contains(&of) { continue; }
        let new = (path.to_ascii_lowercase().ends_with(&format!("/{of}_mvp")), at);
        let old = all.entry(of).or_insert(new);
        *old = (*old).max(new);
    }
    log::info!("[full-color-mvps] {} scenes end on a still picture", all.len());
    all.into_iter().map(|(of, (_, at))| (of, at)).collect()
}

/// Keeps the scene as it was just before its final still, which no longer covers what the game does under it. Time and sound go on.
fn hold(head: &Header, raw: &mut [u8], still: i32) -> bool {
    let from = still.saturating_sub(LEAD);
    let mut changed = false;
    for section in head.exports.iter().filter(|e| e.outer > 0 && e.class.ends_with("Section")) {
        let Some(track) = head.exports.get(section.outer - 1) else { continue };
        if ["Slomo", "Audio", "Ak"].iter().any(|skip| track.class.contains(skip)) { continue; }
        if ["MovieSceneBoolSection", "MovieSceneSpawnSection"].contains(&section.class.as_str()) {
            let Some((times, values)) = switch(raw, &section.at) else { continue };
            let Some(first) = (1..times.len()).find(|&k| times[k] > from && raw[values.start + k] != raw[values.start + k - 1]) else { continue };
            let value = raw[values.start + first - 1];
            raw[values.start + first..values.end].fill(value);
            changed = true;
            continue;
        }
        let curves: Vec<_> = Curve::all(raw, &section.at).into_iter().map(|(at, c)| (times(raw, at + 10, c.count), c)).collect();
        if track.class == "MovieScene3DTransformTrack" {
            // a place and a turn go together: units and degrees
            let starts = |t: &[i32], c: &Curve, k: usize| if c.keys().nth(k - 1).is_some_and(|key| c.steps(raw, key)) { t[k] } else { t[k - 1] };
            let Some(when) = curves.iter().filter_map(|(t, c)| c.cut(raw, t, from, 10.0).map(|k| starts(t, c, k))).min() else { continue };
            if curves.iter().any(|(t, _)| !t.is_sorted()) { continue; }
            for (t, c) in &curves {
                // a channel on its way to a key goes on to it, so nothing before the jump changes
                let next = t.partition_point(|t| *t < when);
                let first = if next > 0 && c.keys().nth(next - 1).is_some_and(|key| c.steps(raw, key)) { next } else { next + 1 };
                if first < t.len() { changed |= c.hold(raw, first); }
            }
        } else {
            for (t, c) in &curves {
                let Some(first) = c.cut(raw, t, from, 0.001) else { continue };
                if track.class != "MovieSceneFadeTrack" || !c.clears(raw, t, from, first) { changed |= c.hold(raw, first); }
            }
        }
    }
    changed
}

/// `recolor`, then `hold` for a scene with a final still.
fn edited(head: &Header, raw: &[u8], still: Option<i32>) -> Option<Vec<u8>> {
    let new = recolor(head, raw);
    let Some(still) = still else { return new };
    let same = new.is_none();
    let mut out = new.unwrap_or_else(|| raw.to_vec());
    (hold(head, &mut out, still) || !same).then_some(out)
}

/// Where a material instance's data names its parent, None unless that is its first value.
fn parent_at(raw: &[u8]) -> Option<usize> {
    // The properties' index: two bytes a run, the last one flagged. The first run starts at Parent, the first value after the index.
    if *raw.get(1)? >> 1 != 1 { return None; }
    let runs = raw.chunks_exact(2).position(|run| run[1] & 1 == 1)? + 1;
    // a run with zeroed values puts their mask before the first value
    if raw.chunks_exact(2).take(runs).any(|run| run[0] & 0x80 != 0) { return None; }
    raw.get(runs * 2..runs * 2 + 4).map(|_| runs * 2)
}

/// The parent a material instance's data names, and the data of the game's own `plain` child under it. None when the game stores any part another way.
fn child(raw: &[u8], plain: &[u8]) -> Option<(i32, Vec<u8>)> {
    let (from, to) = (parent_at(raw)?, parent_at(plain)?);
    if raw[0] != plain[0] { return None; }
    let mut out = plain.to_vec();
    out[to..to + 4].copy_from_slice(&raw[from..from + 4]);
    Some((int(raw, &mut { from })?, out))
}

/// The data of a child of the hidden material that names nothing but its parent, None for any other package.
fn plain_child(package: &[u8]) -> Option<Vec<u8>> {
    const OBJECT: u64 = 2;
    let p = Package::read(package).ok()?;
    let [export] = &p.exports[..] else { return None };
    let own = p.names.names.len() == 2 && matches!(&p.imported.names[..], [n] if n.text.eq_ignore_ascii_case(HIDDEN));
    let parent = int(&export.data, &mut { parent_at(&export.data)? })?;
    let named = p.imports.iter().position(|w| w >> 62 == OBJECT)?;
    (own && p.imports.iter().filter(|w| *w >> 62 == OBJECT).count() == 1 && i64::from(parent) == -(named as i64) - 1 && ends_whole(&export.data))
        .then(|| export.data.clone())
}

/// `plain_child` of the game's own: written by the game's cooker, so it is whole in today's layout.
fn hidden_child(index: &Index, key: &[u8; 32]) -> Result<Vec<u8>, String> {
    index.containers().iter().rev().flat_map(|c| c.files().unwrap_or_default())
        .filter(|f| f.raw.to_ascii_lowercase().ends_with("/mi_hide.uasset"))
        .find_map(|f| plain_child(&index.package(f.raw.get(..f.raw.len() - 7)?, key)?))
        .ok_or_else(|| "The game no longer has a plain copy of the material that hides the MVP overlay".into())
}

/// A last-frame material's header and body as a plain child of the game's hidden one, None when the game stores any part another way.
#[allow(clippy::cast_possible_truncation)] // offsets into a header read from 4 byte fields
fn hide(head: &Header, header: &[u8], raw: &[u8], plain: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let [export] = &head.exports[..] else { return None };
    if export.class != "MaterialInstanceConstant" || export.at != (0..raw.len().checked_sub(4)?) || !raw.ends_with(&PACKAGE_TAG) { return None; }
    let (parent, body) = child(raw, plain)?;
    let field = |at: usize| num(header, head.fields + at);
    let import = usize::try_from(-i64::from(parent) - 1).ok().filter(|i| Some(*i) < field(IMPORTS))?;
    let mut parents = 0;
    for i in 0..field(IMPORTS)? {
        let at = field(IMPORTS + 4)? + i * IMPORT_SIZE + 20;
        let ours = head.names.get(num(header, at)?)?.rsplit('/').next()?.starts_with(LAST_FRAME);
        // a numbered name would keep its number after the swap and point at a material that is not there
        if (i == import && !ours) || (ours && num(header, at + 4)? != 0) { return None; }
        parents += usize::from(ours);
    }
    if parents != 2 { return None; }
    let body = [&body[..], &PACKAGE_TAG].concat();

    let names_at = field(NAMES + 4)?;
    let (mut at, mut table, mut swapped) = (names_at, Vec::new(), 0);
    for name in &head.names {
        let from = at;
        string(header, &mut at)?;
        at += 4;
        let new = if name.starts_with(LAST_FRAME) { "M_Hide" } else if name.rsplit('/').next()?.starts_with(LAST_FRAME) { HIDDEN } else {
            table.extend_from_slice(header.get(from..at)?);
            continue;
        };
        swapped += 1;
        table.extend_from_slice(&(new.len() as u32 + 1).to_le_bytes());
        table.extend_from_slice(new.as_bytes());
        table.extend_from_slice(&[0; 5]);
    }
    if swapped != 2 { return None; }
    let mut out = [&header[..names_at], &table, &header[at..]].concat();
    let shifted = |v: usize| (v + out.len()).checked_sub(header.len());
    // every place the header keeps an offset past its names
    let mut moved = Vec::new();
    for field_at in OFFSETS.map(|o| head.fields + o) {
        let v = num(header, field_at)?;
        if v < at || v > header.len() { return None; }
        moved.push((field_at, shifted(v)?));
    }
    let long = |at: usize| Some(u64::from_le_bytes(header.get(at..at + 8)?.try_into().ok()?));
    let bulk = head.fields + BULK;
    let entry = field(EXPORTS + 4)?;
    let entry_now = shifted(entry)?;
    if long(bulk)? != (header.len() + raw.len() - 4) as u64 { return None; }
    let len = out.len();
    out[28..32].copy_from_slice(&(len as u32).to_le_bytes());
    for (at, v) in moved { out[at..at + 4].copy_from_slice(&(v as u32).to_le_bytes()); }
    let size = (body.len() - 4) as u64;
    out[bulk..bulk + 8].copy_from_slice(&(len as u64 + size).to_le_bytes());
    out[entry_now + 28..entry_now + 36].copy_from_slice(&size.to_le_bytes());
    out[entry_now + 36..entry_now + 44].copy_from_slice(&(len as u64).to_le_bytes());
    Some((out, body))
}

/// A game package's names, classes, and where each object's data is.
fn parts(p: &Package, scripts: &Scripts) -> Header {
    let mut end = 0;
    let exports = p.exports.iter().map(|e| {
        let from = end;
        end += e.data.len();
        let outer = usize::try_from(e.outer).ok().filter(|o| *o < p.exports.len()).map_or(0, |o| o + 1);
        Export { class: scripts.name(e.class).unwrap_or_default().into(), outer, at: from..end }
    }).collect();
    Header { names: p.names.names.iter().map(|n| n.text.clone()).collect(), fields: 0, exports }
}

/// `hide` on a package as the game stores it: the one place that names its parent names the hidden material.
fn hide_here(p: &mut Package, scripts: &Scripts, plain: &[u8]) -> Option<()> {
    const OBJECT: u64 = 2;
    let [export] = &p.exports[..] else { return None };
    if scripts.name(export.class) != Some("MaterialInstanceConstant") { return None; }
    let (parent, body) = child(&export.data, plain)?;
    let split = |w: u64| (w >> 62 == OBJECT).then_some(((w >> 32) as usize & 0x3fff_ffff, (w & 0xffff_ffff) as usize));
    let (package, hash) = split(*p.imports.get(usize::try_from(-i64::from(parent) - 1).ok()?)?)?;
    let base = |n: &Name| n.text.rsplit('/').next().unwrap_or_default().to_string();
    let ours: Vec<usize> = p.imported.names.iter().enumerate().filter(|(_, n)| base(n).starts_with(LAST_FRAME)).map(|(i, _)| i).collect();
    // a numbered name would keep its number after the swap and point at a material that is not there
    if ours != [package] || p.imported_numbers.get(package) != Some(&0) || p.imported.names.iter().any(|n| n.text.eq_ignore_ascii_case(HIDDEN)) { return None; }
    let shared = p.imports.iter().filter_map(|w| split(*w)).filter(|(of, at)| *of == package || *at == hash).count();
    if shared != 1 || p.public_hashes.get(hash) != Some(&export_hash(&base(&p.imported.names[package]))) { return None; }
    p.imported.names[package] = Name { text: HIDDEN.into(), hash: name_hash(HIDDEN) };
    p.public_hashes[hash] = export_hash("M_Hide");
    p.exports[0].data = body;
    Some(())
}

/// A package's parts and all its objects' data in a row.
fn opened(p: &Package, scripts: &Scripts) -> (Header, Vec<u8>) {
    (parts(p, scripts), p.exports.iter().flat_map(|e| &e.data).copied().collect())
}

/// A game package, None for one this leaves alone.
fn whole(bytes: &[u8]) -> Option<Package> { Package::read(bytes).ok().filter(|p| p.tail == PACKAGE_TAG) }

/// One game package edited, an overlay's material into `overlay`. One that does not read as expected stays as the game ships it.
fn edit_here(bytes: &[u8], scripts: &Scripts, overlay: Option<&[u8]>, still: Option<i32>) -> (Done, Option<Vec<u8>>) {
    let Some(mut p) = whole(bytes) else { return (Done::Unread, None) };
    if let Some(plain) = overlay {
        if hide_here(&mut p, scripts, plain).is_none() { return (Done::Unread, None); }
    } else {
        let (head, raw) = opened(&p, scripts);
        let Some(new) = edited(&head, &raw, still) else { return (unchanged(&head), None) };
        for (e, part) in p.exports.iter_mut().zip(&head.exports) { e.data.copy_from_slice(&new[part.at.clone()]); }
    }
    p.write().map_or((Done::Unread, None), |b| (Done::Edited, Some(b)))
}

/// `make` without UAssetTool or mappings.
pub(crate) fn make_here(paks: &Path, out_base: &Path) -> Result<String, String> {
    let key = aes_key();
    let game = Index::stock(paks, &key)?;
    let scripts = crate::xtra_native_route::natives(paks, &key)?;
    let plain = hidden_child(&game, &key)?;
    let files = listed(&game)?;
    let done = edit_all(&files, |path| game.package(path, &key), &scripts, &plain);
    let count = |want: fn(bool, &Done) -> bool| done.iter().filter(|(scene, d, _)| want(*scene, d)).count();
    let summary = settle(count(|s, d| s && matches!(d, Done::Edited)), count(|s, d| !s && matches!(d, Done::Edited)), count(|_, d| matches!(d, Done::Unread)), count(|_, d| matches!(d, Done::Same)))?;
    let made: Vec<_> = done.into_iter().filter_map(|(.., new)| new).collect();
    crate::xtra_container_write::pack_as_game(&game, &key, &made, out_base)?;
    Ok(summary)
}

/// Every listed scene (true) and overlay (false) edited, with its new bytes by file name. One this leaves alone for good is not in it.
fn edit_all(files: &[(bool, String)], read: impl Fn(&str) -> Option<Vec<u8>> + Sync, scripts: &Scripts, plain: &[u8]) -> Vec<(bool, Done, Option<(String, Vec<u8>)>)> {
    let found: Vec<_> = files.par_iter().filter(|(scene, _)| *scene).filter_map(|(_, path)| {
        let bytes = read(path);
        let (slot, p) = (bytes.as_deref().is_some_and(has_slot), bytes.as_deref().and_then(whole));
        let still = p.as_ref().map(|p| slot.then(|| opened(p, scripts)).and_then(|(head, raw)| still_at(&head, &raw)));
        (slot || still.is_none()).then_some((path.as_str(), slot, still))
    }).collect();
    let slots: HashSet<String> = found.iter().filter(|f| f.1).map(|f| group(f.0)).collect();
    let stills = stills(found.into_iter().map(|(path, _, still)| (path, still)).collect());
    files.par_iter().filter_map(|(scene, path)| {
        let (scene, of) = (*scene, group(path));
        let still = stills.get(&of).copied().filter(|_| scene);
        let package = read(path);
        let (done, new) = match package.as_deref().and_then(|p| wanted(scene, p)) {
            Some(false) if !scene || !slots.contains(&of) => return None,
            Some(_) => edit_here(package.as_deref()?, scripts, (!scene).then_some(plain), still),
            None => (Done::Unread, None),
        };
        if matches!(done, Done::Unread) { log::warn!("[full-color-mvps] {path} left as the game ships it"); }
        Some((scene, done, new.map(|b| (format!("{path}.uasset"), b))))
    }).collect()
}

/// Every MVP scene (true) and material (false) the game lists, as extract paths without extension.
fn listed(index: &Index) -> Result<Vec<(bool, String)>, String> {
    let mut seen = HashSet::new();
    let mut files = Vec::new();
    for container in index.containers() {
        for file in container.files().ok_or("The game's file list could not be read")? {
            let path = file.raw.to_ascii_lowercase();
            let Some((name, raw)) = path.strip_suffix(".uasset").and_then(|p| Some((p.rsplit('/').next()?, file.raw.get(..p.len())?))) else { continue };
            let scene = name.starts_with("ls_");
            if (scene || name.starts_with("mi_")) && path.contains("mvp") && seen.insert(path.clone()) {
                files.push((scene, raw.to_string()));
            }
        }
    }
    if !index.has(HIDDEN) { return Err("The game no longer has the material that hides the MVP overlay".into()); }
    Ok(files)
}

/// Whether a scene names a screen effect that may be its final still.
fn has_slot(package: &[u8]) -> bool {
    package_names(package).is_some_and(|names| names.iter().any(|n| slot(n).is_some()))
}

fn recolors(names: &[String]) -> bool { names.iter().any(|n| effect(n) || setting(n).is_some()) }

/// What a scene without an edit counts as: one that names an effect was expected to have one.
fn unchanged(head: &Header) -> Done { if recolors(&head.names) { Done::Same } else { Done::Plain } }

/// Whether a scene names an effect that recolors the picture, or a material is one of the last-frame overlay's.
fn wanted(scene: bool, package: &[u8]) -> Option<bool> {
    Some(if scene {
        recolors(&package_names(package)?)
    } else {
        package_imports(package)?.iter().any(|i| i.rsplit('/').next().is_some_and(|n| n.starts_with(LAST_FRAME)))
    })
}

/// The summary of a build, or an error when too little of it reads as expected.
fn settle(scenes: usize, overlays: usize, left: usize, same: usize) -> Result<String, String> {
    if same > 0 { log::info!("[full-color-mvps] {same} scenes name an effect they do not use"); }
    // a few odd files are fine, most of them means the game stores its scenes another way now
    if scenes == 0 || overlays == 0 || left + same > (scenes + overlays) / 10 { return Err(CHANGED.into()); }
    let rest = if left == 0 { String::new() } else { format!(", {left} files left as the game ships them") };
    Ok(format!("{scenes} MVP scene files in full color, {overlays} last-frame overlays hidden{rest}"))
}

/// What of the game this changes.
struct Found {
    /// the MVP scenes that recolor the picture or may end on a still, as extract paths without extension
    scenes: Vec<String>,
    /// the last-frame overlay's materials
    overlays: Vec<String>,
    unread: usize,
    /// `hidden_child`
    plain: Vec<u8>,
}

fn find(paks: &Path) -> Result<Found, String> {
    let key = aes_key();
    let index = Index::stock(paks, &key)?;
    let read: Vec<(bool, String, Option<bool>, bool)> = listed(&index)?.into_par_iter().map(|(scene, path)| {
        let package = index.package(&path, &key);
        let wanted = package.as_deref().and_then(|package| wanted(scene, package));
        if wanted.is_none() { log::warn!("[full-color-mvps] {path} could not be read"); }
        (scene, path, wanted, scene && package.is_some_and(|p| has_slot(&p)))
    }).collect();
    let stills: HashSet<String> = read.iter().filter(|(.., slot)| *slot).map(|(_, path, ..)| group(path)).collect();
    let checked: Vec<_> = read.into_iter().map(|(scene, path, wanted, _)| {
        let wanted = wanted.map(|w| w || (scene && stills.contains(&group(&path))));
        (scene, path, wanted)
    }).collect();
    let paths = |scenes: bool| checked.iter().filter(|(scene, _, wanted)| *scene == scenes && *wanted == Some(true)).map(|(_, p, _)| p.clone()).collect::<Vec<_>>();
    Ok(Found { scenes: paths(true), overlays: paths(false), unread: checked.iter().filter(|(.., wanted)| wanted.is_none()).count(), plain: hidden_child(&index, &key)? })
}

enum Done { Edited, Same, Plain, Unread }

/// An extracted file's header, body, and parts.
fn extracted(legacy: &Path, path: &str) -> Option<(Vec<u8>, Vec<u8>, Header)> {
    let read = |ext: &str| std::fs::read(legacy.join(format!("{path}.{ext}"))).ok();
    let (head, raw) = (read("uasset")?, read("uexp")?);
    let parsed = header(&head, raw.len())?;
    Some((head, raw, parsed))
}

/// Edits one extracted file into `staged`, an overlay's material into `overlay`. One that does not read as expected stays as the game ships it.
fn edit(legacy: &Path, staged: &Path, path: &str, overlay: Option<&[u8]>, still: Option<i32>) -> Result<Done, String> {
    let Some((head, raw, parsed)) = extracted(legacy, path) else { return Ok(Done::Unread) };
    let (head, body) = if let Some(plain) = overlay {
        let Some(made) = hide(&parsed, &head, &raw, plain) else { return Ok(Done::Unread) };
        made
    } else {
        let Some(body) = edited(&parsed, &raw, still) else { return Ok(unchanged(&parsed)) };
        (head, body)
    };
    for (ext, bytes) in [("uasset", head), ("uexp", body)] {
        let to = staged.join(format!("{path}.{ext}"));
        std::fs::create_dir_all(to.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::write(&to, bytes).map_err(|e| format!("{}: {e}", to.display()))?;
    }
    Ok(Done::Edited)
}

/// Extracts, edits, and packs every MVP scene the installed game has into `out_base`.
pub(crate) async fn make(tool: &Path, usmap: &str, paks: &Path, work: &Path, out_base: &Path) -> Result<String, String> {
    let s = |p: &Path| p.to_string_lossy().to_string();
    let [legacy, staged] = ["legacy", "mod"].map(|d| work.join(d));
    let from = paks.to_path_buf();
    let Found { scenes, overlays, unread, plain } = tauri::async_runtime::spawn_blocking(move || find(&from)).await.map_err(|e| e.to_string())??;
    // an empty list would extract the whole game
    if scenes.is_empty() || overlays.is_empty() { return Err(CHANGED.into()); }
    crate::xtra_ko::extract(paks, &legacy, [&scenes[..], &overlays[..]].concat(), false).await?;

    let (dirs, lists) = ((legacy.clone(), staged.clone()), [(scenes, false), (overlays, true)]);
    let [(scenes, scenes_left, scenes_same), (overlays, overlays_left, _)] = tauri::async_runtime::spawn_blocking(move || {
        let stills = stills(lists[0].0.par_iter().map(|path| (path.as_str(), extracted(&dirs.0, path).map(|(_, raw, head)| still_at(&head, &raw)))).collect());
        let run = |(paths, overlay): &(Vec<String>, bool)| -> Result<(usize, usize, usize), String> {
            let still = |path: &str| stills.get(&group(path)).copied().filter(|_| !overlay);
            let done = paths.par_iter().map(|path| edit(&dirs.0, &dirs.1, path, overlay.then_some(&plain[..]), still(path)).map(|d| (path, d))).collect::<Result<Vec<_>, _>>()?;
            for (path, _) in done.iter().filter(|(_, d)| matches!(d, Done::Unread)) { log::warn!("[full-color-mvps] {path} left as the game ships it"); }
            let count = |want: fn(&Done) -> bool| done.iter().filter(|(_, d)| want(d)).count();
            Ok((count(|d| matches!(d, Done::Edited)), count(|d| matches!(d, Done::Unread)), count(|d| matches!(d, Done::Same))))
        };
        Ok::<_, String>([run(&lists[0])?, run(&lists[1])?])
    }).await.map_err(|e| e.to_string())??;
    let summary = settle(scenes, overlays, unread + scenes_left + overlays_left, scenes_same)?;
    let packed = work.join("packed");
    pack_to_iostore(tool, usmap, &s(&staged), &s(&packed), None, &NoOpProgressSink).await?;
    // the packer writes a numbered package name as plain text, which is another name to the game
    let (from, toc, out) = (paks.to_path_buf(), packed.with_extension("utoc"), out_base.with_extension("utoc"));
    tauri::async_runtime::spawn_blocking(move || crate::xtra_vfx_names::stage(&from, &toc, &out, None)).await.map_err(|e| e.to_string())??;
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Vec<u8> {
        [&(s.len() as u32 + 1).to_le_bytes()[..], s.as_bytes(), &[0]].concat()
    }

    fn words(list: &[u32]) -> Vec<u8> {
        list.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    /// A curve whose keys all slope, on f64 when `wide`.
    fn curve(wide: bool, keys: &[f64], default: f64) -> Vec<u8> {
        let value = |v: f64| if wide { v.to_le_bytes().to_vec() } else { (v as f32).to_le_bytes().to_vec() };
        let mut out = [&[4, 4][..], &words(&[4, keys.len() as u32])].concat();
        for k in 0..keys.len() as u32 { out.extend(words(&[k * 800])); }
        out.extend(words(&[if wide { 32 } else { 28 }, keys.len() as u32]));
        for key in keys { out.extend([value(*key), 0.5f32.to_le_bytes().to_vec(), 0.5f32.to_le_bytes().to_vec(), vec![0; 16]].concat()); }
        [out, value(default), words(&[1, 24000, 1, 0])].concat()
    }

    fn pair(name: u32) -> Vec<u8> { words(&[name, 0]) }

    /// A cooked package: its names, its imports by name, and its exports as (import, outer, bytes).
    fn package(names: &[&str], imports: &[u32], exports: &[(i32, u32, Vec<u8>)]) -> (Vec<u8>, Vec<u8>) {
        let start = [&PACKAGE_TAG[..], &words(&[0; 7]), &text("/Game/P")].concat();
        let fields = start.len();
        let table: Vec<u8> = names.iter().flat_map(|n| [text(n), vec![0; 4]].concat()).collect();
        let names_at = fields + 172;
        let imports_at = names_at + table.len();
        let exports_at = imports_at + imports.len() * IMPORT_SIZE;
        let len = exports_at + exports.len() * EXPORT_SIZE + 8;
        let mut out = start;
        out.resize(names_at, 0);
        out.extend(table);
        for name in imports { out.extend([words(&[0; 5]), words(&[*name]), vec![0; 8]].concat()); }
        let mut body = Vec::new();
        for (class, outer, bytes) in exports {
            let mut entry = vec![0; EXPORT_SIZE];
            entry[..4].copy_from_slice(&class.to_le_bytes());
            entry[12..16].copy_from_slice(&outer.to_le_bytes());
            entry[28..36].copy_from_slice(&(bytes.len() as u64).to_le_bytes());
            entry[36..44].copy_from_slice(&((len + body.len()) as u64).to_le_bytes());
            out.extend(entry);
            body.extend(bytes);
        }
        out.resize(len, 0);
        let mut put = |at: usize, v: usize| out[at..at + 4].copy_from_slice(&(v as u32).to_le_bytes());
        put(28, len);
        for (at, v) in [(NAMES, names.len()), (NAMES + 4, names_at), (EXPORTS, exports.len()), (EXPORTS + 4, exports_at), (IMPORTS, imports.len()),
            (IMPORTS + 4, imports_at), (16, exports_at), (44, len - 8), (136, len - 4), (160, len), (BULK, len + body.len())] { put(fields + at, v); }
        body.extend(PACKAGE_TAG);
        (out, body)
    }

    const NAMES_USED: [&str; 9] = ["MovieSceneMaterialParameterCollectionTrack", "MovieSceneParameterSection", "BlackWhiteSwitch", "RadialBlur - Alpha",
        "BlackWhite - LightDirection", "ColorGain", "Settings.ColorGain", "MovieSceneDoubleVectorTrack", "MovieSceneDoubleVectorSection"];

    #[test]
    fn only_the_curves_that_recolor_a_scene_change() {
        let flat = |wide, n| curve(wide, &vec![0.0; n], 0.0);
        let params = |on: [Vec<u8>; 2]| [vec![5], pair(2), on[0].clone(), vec![0, 5], pair(3), curve(false, &[1.0], 1.0), vec![0, 5], pair(4), on[1].clone(), vec![9]].concat();
        let color = |keys: &[f64]| [vec![7], curve(true, keys, 1.0), vec![0; 3]].concat();
        let still = |bytes: Vec<u8>, slopes: usize| { // a key that moved, or a curve gone flat, has no slope
            let half = 0.5f32.to_le_bytes();
            let mut out = bytes;
            for _ in 0..slopes { let at = out.windows(4).position(|w| w == half).unwrap(); out[at..at + 4].fill(0); }
            out
        };
        let track = [vec![3], pair(5), pair(6)].concat();
        let four = |c: &dyn Fn() -> Vec<u8>| (0..4).flat_map(|_| c()).collect::<Vec<u8>>();
        let make = |a: Vec<u8>, b: Vec<u8>| package(&NAMES_USED, &[0, 1, 7, 8], &[(-1, 0, vec![1]), (-2, 1, a), (-3, 0, track.clone()), (-4, 3, b)]);
        let (head, raw) = make(params([curve(false, &[0.0, 1.0], 0.0), four(&|| curve(false, &[3.0], 2.0))]), color(&[0.25, 2.0]));
        let got = recolor(&header(&head, raw.len()).unwrap(), &raw).unwrap();
        let quiet = params([still(flat(false, 2), 4), four(&|| still(flat(false, 1), 2))]);
        let (_, want) = make(quiet, [vec![7], still(curve(true, &[1.0, 2.0], 1.0), 2), vec![0; 3]].concat());
        assert_eq!(got, want);
        assert!(recolor(&header(&head, want.len()).unwrap(), &want).is_none(), "a neutral scene is left alone");
        let (head, raw) = make(params([flat(false, 2), four(&|| flat(false, 1))]), color(&[1.0, 1.0]));
        let parsed = header(&head, raw.len()).unwrap();
        let flat = recolor(&parsed, &raw).expect("equal keys with slopes still change the scene between keys");
        assert!(recolor(&parsed, &flat).is_none());
    }

    #[test]
    fn a_damaged_or_changed_header_is_not_read() {
        let (head, raw) = package(&NAMES_USED, &[0], &[(-1, 0, vec![1; 40])]);
        assert!(header(&head, raw.len()).is_some());
        assert!(header(&head, 10).is_none(), "an export past the end");
        assert!(header(&head[..head.len() - 1], raw.len()).is_none(), "cut short");
        for at in 0..head.len() {
            let mut bad = head.clone();
            bad[at] = 0xFF;
            if let Some(h) = header(&bad, raw.len()) { recolor(&h, &raw); hide(&h, &bad, &raw, &PLAIN); still_at(&h, &raw); edited(&h, &raw, Some(16_000)); }
        }
    }

    /// The data of a child of the hidden material as the game itself ships it.
    const PLAIN: [u8; 54] = [
        0x0A, 2, 0x0C, 2, 4, 3, 0xFE, 0xFF, 0xFF, 0xFF, 0x17, 2, 0x0B, 2, 0x0D, 2, 5, 2, 0x83, 4, 4, 3, 1, 1, 1, 1, 1, 0x4C, 0xA6, 0xAA, 0x3E, 0x31, 0x13, 0, 0,
        1, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 3, 0, 0, 0, 0,
    ];

    #[test]
    fn a_last_frame_material_becomes_a_plain_child_of_the_hidden_one() {
        let parent = "/Game/Marvel/VFX/Materials/Common/PostProcess/M_MVPLastFrame_PP";
        let names = ["BGTex", "MaterialInstanceConstant", parent, "M_MVPLastFrame_PP", "T_MVP"];
        let body = [&[0x0A, 2, 3, 3][..], &(-3i32).to_le_bytes(), &[8; 40], &PLAIN[35..], &[7; 300]].concat();
        let (head, raw) = package(&names, &[1, 2, 3, 4], &[(-1, 0, body.clone())]);
        let got = hide(&header(&head, raw.len()).unwrap(), &head, &raw, &PLAIN).unwrap();
        let want = [&PLAIN[..6], &(-3i32).to_le_bytes(), &PLAIN[10..]].concat();
        assert!(ends_whole(&want));
        assert_eq!(got, package(&["BGTex", "MaterialInstanceConstant", HIDDEN, "M_Hide", "T_MVP"], &[1, 2, 3, 4], &[(-1, 0, want)]));

        let refused = |names: &[&str], body: Vec<u8>| { let (h, r) = package(names, &[1, 2, 3, 4], &[(-1, 0, body)]); hide(&header(&h, r.len()).unwrap(), &h, &r, &PLAIN).is_none() };
        assert!(refused(&["BGTex", "MaterialInstanceConstant", "/Game/M_Other", "M_Other", "T_MVP"], body.clone()), "another parent");
        assert!(refused(&names, [&[0x0B, 2], &body[2..]].concat()), "a first value the game's own child does not start with");
        assert!(refused(&names, [&[0x0A, 2, 0x83, 3], &body[4..]].concat()), "zeroed values before the parent");
        assert!(refused(&names, [&[0x0A, 4], &body[2..]].concat()), "a first value that is not the parent alone");
        let read = header(&head, raw.len()).unwrap();
        let imports = num(&head, read.fields + IMPORTS + 4).unwrap();
        for import in [1, 2] {
            let mut numbered = head.clone();
            numbered[imports + import * IMPORT_SIZE + 24] = 3;
            assert!(hide(&read, &numbered, &raw, &PLAIN).is_none(), "a numbered parent would become a numbered M_Hide");
        }
    }

    #[test]
    fn lights_blur_and_the_hero_s_own_materials_are_left_alone() {
        assert!(["BlackWhiteSwitch", "HueSeparateSwitch", "BlackWhite - Character Brightness", "Vignette_Scale"].iter().all(|n| effect(n)));
        assert!(!["RadialBlur - Alpha", "SpeedLineSwitch", "StylizedOutline - Color", "LobbyBG-ChangeColor", "FXLobby_Dissolve"].iter().any(|n| effect(n)));
        let value = |path: &str, v: f64| setting(path).map(|(_, rule)| rule(v));
        assert_eq!(value("Settings.ColorGain", 0.2), Some(1.0));
        assert_eq!(value("Settings.ColorGain", 1.4), Some(1.4));
        assert_eq!(value("Settings.ColorGainShadows", 1.4), Some(1.0));
        assert_eq!(value("PostProcessSettings.VignetteIntensity", 0.8), Some(0.0));
        assert_eq!(value("Settings.WhiteTemp", 30000.0), Some(6500.0));
        assert_eq!(value("Settings.ColorOffset", -0.1), Some(0.0));
        assert_eq!((value("Settings.ColorOffset", 50.0), value("Settings.ColorGain", 7.0), value("Settings.ColorGamma", 12.0)), (Some(0.0), Some(2.0), Some(2.0)), "a white flash");
        assert!(setting("Intensity").is_none() && setting("Settings.BloomIntensity").is_none() && setting("Settings.WeightedBlendables.Array[0].Weight").is_none());
    }

    /// A one second scene of 31 keys whose still comes up at key 28, unless `still` is off, with a track for each (class, section, data).
    fn ending(still: bool, tracks: &[(&str, &str, Vec<u8>)]) -> (Header, Vec<u8>) {
        let mut names = vec!["MovieScene", "Weight", "Settings.WeightedBlendables.Array[3].Weight", "MovieSceneFloatTrack", "MovieSceneFloatSection"];
        names.extend(tracks.iter().flat_map(|t| [t.0, t.1]));
        let range = [&[9, 1][..], &words(&[0]), &[0], &words(&[24_000]), &[0, 3], &words(&[24_000]), &[0, 3]].concat();
        let on: Vec<f64> = (0..31).map(|k| f64::from(u8::from(still && k >= 28))).collect();
        let mut exports = vec![(-1, 0, range), (-4, 0, [pair(1), pair(2)].concat()), (-5, 2, curve(false, &on, 0.0))];
        for (i, track) in tracks.iter().enumerate() {
            let class = -(6 + 2 * i as i32);
            exports.push((class, 0, vec![1]));
            exports.push((class - 1, exports.len() as u32, track.2.clone()));
        }
        let (head, raw) = package(&names, &(0..names.len() as u32).collect::<Vec<_>>(), &exports);
        (header(&head, raw.len()).unwrap(), raw)
    }

    /// A one second scene with a screen effect for each of these curves.
    fn with_stills(curves: &[Vec<u8>]) -> (Header, Vec<u8>) {
        let names = ["MovieScene", "Weight", "Settings.WeightedBlendables.Array[3].Weight", FLOAT.0, FLOAT.1];
        let mut exports = vec![(-1, 0, [&words(&[24_000])[..], &[0, 3], &words(&[24_000]), &[0, 3]].concat())];
        for c in curves {
            exports.push((-4, 0, [pair(1), pair(2)].concat()));
            exports.push((-5, exports.len() as u32, c.clone()));
        }
        let (head, raw) = package(&names, &(0..5).collect::<Vec<_>>(), &exports);
        (header(&head, raw.len()).unwrap(), raw)
    }

    /// The values of every curve and switch of a scene made by `ending`, past its still.
    fn shown(head: &Header, raw: &[u8]) -> Vec<Vec<f64>> {
        head.exports[4..].iter().step_by(2).flat_map(|e| match switch(raw, &e.at) {
            Some((_, at)) if e.class.contains("Bool") => vec![raw[at].iter().map(|v| f64::from(*v)).collect()],
            _ => Curve::all(raw, &e.at).iter().map(|(_, c)| c.keys().map(|k| c.value(raw, k)).collect()).collect(),
        }).collect()
    }

    fn keyed(value: impl Fn(u32) -> f64) -> Vec<f64> { (0..31).map(value).collect() }

    /// An on or off section as the game saves it: the properties it lists, then its channel's own, then the rest of it.
    fn switch_of(keys: &[(u32, u8)]) -> Vec<u8> {
        let count = words(&[keys.len() as u32]);
        [&[1, 5][..], &[0, 2, 1, 5], &count, &keys.iter().flat_map(|k| words(&[k.0])).collect::<Vec<_>>(), &[1], &count, &keys.iter().map(|k| k.1).collect::<Vec<_>>(), &words(&[2, 0, 1, 2]), &[0, 1]].concat()
    }

    fn switched(on: impl Fn(u32) -> bool) -> Vec<u8> {
        switch_of(&(0..31).map(|k| (k * 800, u8::from(on(k)))).collect::<Vec<_>>())
    }

    /// A curve with these times and values, each key kept until the next when `steps`.
    fn curve_of(wide: bool, keys: &[(u32, f64)], steps: bool) -> Vec<u8> {
        let mut out = curve(wide, &keys.iter().map(|k| k.1).collect::<Vec<_>>(), 0.0);
        let (first, size) = (18 + 4 * keys.len(), if wide { 32 } else { 28 });
        for (k, key) in keys.iter().enumerate() {
            out[10 + 4 * k..14 + 4 * k].copy_from_slice(&key.0.to_le_bytes());
            out[first + size * k + size - 4] = u8::from(steps);
        }
        out
    }

    const FLOAT: (&str, &str) = ("MovieSceneFloatTrack", "MovieSceneFloatSection");
    const PLACE: (&str, &str) = ("MovieScene3DTransformTrack", "MovieScene3DTransformSection");
    const FADE: (&str, &str) = ("MovieSceneFadeTrack", "MovieSceneFadeSection");
    const BOOL: (&str, &str) = ("MovieSceneBoolTrack", "MovieSceneBoolSection");

    /// The data of one track's section once the scene is held. Its still comes up at 22400, so what it covered starts past 15200.
    fn held(of: (&str, &str), data: &[u8]) -> Vec<u8> {
        let (head, mut raw) = ending(true, &[(of.0, of.1, data.to_vec())]);
        assert_eq!(still_at(&head, &raw), Some(22_400));
        hold(&head, &mut raw, 22_400);
        raw[head.exports[4].at.clone()].to_vec()
    }

    #[test]
    fn a_switch_is_read_only_where_its_section_keeps_it() {
        let real = switch_of(&[(1, 0), (128, 1)]);
        let odd = [words(&[2, 0, 20_000]), words(&[2, 1, 128, 2]), vec![0, 1]].concat();
        for bytes in [&odd, &real] { assert_eq!(&held(BOOL, bytes), bytes, "key times and early values stay"); }
        // times that look like a switch of their own
        let keys = [(2, 0), (3, 1), (20_000, 0), (20_001, 0)];
        assert_eq!(held(BOOL, &switch_of(&keys)), switch_of(&[(2, 0), (3, 1), (20_000, 1), (20_001, 1)]));
        let good = switch_of(&[(0, 0), (20_000, 1)]);
        assert_ne!(held(BOOL, &good), good);
        let values = 2 + 4 + 4 + 8 + 1 + 4;
        for (at, to, why) in [(10, 255, "times out of order"), (values - 4, 1, "another number of values"), (values, 2, "a value that is neither"), (18, 7, "a flag that is neither"), (3, 4, "a property it does not know")] {
            let mut bad = good.clone();
            bad[at] = to;
            if at == 10 { bad[at + 1] = 255; }
            assert_eq!(held(BOOL, &bad), bad, "{why}");
        }
        assert_eq!(held(BOOL, &good[..values + 1]), good[..values + 1], "one cut short");
    }

    #[test]
    fn a_camera_looks_the_same_up_to_its_jump() {
        let turn = |last: f64| curve_of(true, &[(0, 0.0), (19_200, 0.0), (20_000, last), (24_000, last)], false);
        let camera = |place: &[u8], last| [place, &turn(last)].concat();
        let held = |place: &[u8]| held(PLACE, &camera(place, 90.0));
        let values = |raw: &[u8]| Curve::all(raw, &(0..raw.len())).iter().map(|(_, c)| c.keys().map(|k| c.value(raw, k)).collect()).collect::<Vec<Vec<f64>>>();
        let far = curve_of(true, &[(0, 0.0), (24_000, 500.0)], false);
        let got = held(&far);
        assert_eq!(got[..far.len()], far, "a move with no key at the jump goes on");
        assert_eq!(values(&got)[1], [0.0; 4]);
        let near = [(0, 0.0), (14_000, 100.0), (20_800, 130.0), (22_400, 140.0), (24_000, 150.0)];
        assert_eq!(values(&held(&curve_of(true, &near, false)))[0], [0.0, 100.0, 130.0, 130.0, 130.0], "it stops at its first key past the jump");
        assert_eq!(values(&held(&curve_of(true, &near, true)))[0], [0.0, 100.0, 100.0, 100.0, 100.0], "one that stands until its next key never goes there");
    }

    #[test]
    fn what_changes_before_the_end_stays() {
        assert_eq!(held(BOOL, &switch_of(&[(0, 0), (15_000, 1), (20_000, 0)])), switch_of(&[(0, 0), (15_000, 1), (20_000, 1)]));
        let values = |of, keys: &[(u32, f64)]| { let raw = held(of, &curve_of(false, keys, true)); let c = Curve::read(&raw, 0, raw.len()).unwrap(); c.keys().map(|k| c.value(&raw, k)).collect::<Vec<_>>() };
        assert_eq!(values(FLOAT, &[(0, 0.0), (13_000, 5.0), (20_000, 9.0)]), [0.0, 5.0, 5.0]);
        for of in [FADE, FLOAT, PLACE] {
            let keys = [(0, 100.0), (12_000, 0.0), (22_400, 100.0), (23_200, 0.0)];
            assert_eq!(values(of, &keys), [100.0, 0.0, 0.0, 0.0], "an equal value from long ago proves nothing: {}", of.0);
            assert_eq!(values(of, &[(0, 0.0), (12_000, 500.0), (20_000, 0.0)]), [0.0, 500.0, 500.0], "{}", of.0);
        }
        let back = [(0, 0.0), (14_400, 1.0), (15_800, 0.0), (23_200, 0.0)];
        assert_eq!(values(FADE, &back), [0.0, 1.0, 0.0, 0.0], "a fade to black under way at the cut ends");
        assert_eq!(values(FLOAT, &back), [0.0, 1.0, 1.0, 1.0], "only for a fade");
        assert_eq!(values(FADE, &[(0, 1.0), (14_400, 0.0), (15_800, 1.0)]), [1.0, 0.0, 0.0], "only out of the dark");
        assert_eq!(values(FADE, &[(0, 0.0), (14_400, 1.0), (15_800, 0.0), (23_200, 1.0)]), [0.0, 1.0, 1.0, 1.0], "only one that is over");
    }

    #[test]
    fn a_damaged_list_or_time_is_left_alone() {
        assert!(saved(&[[0, 2].repeat(40), vec![0, 3]].concat(), 0).is_none(), "more runs than any section has");
        assert!(saved(&[0, 0xFE, 0, 0xFF], 0).is_none(), "more properties than any section has");
        let good = switch_of(&[(0, 0), (20_000, 1)]);
        assert_eq!(held(BOOL, &good[..25]), good[..25], "nothing left for its other properties");
        let first = curve_of(false, &[(i32::MIN as u32, 0.0), (20_000, 1.0)], false);
        assert_eq!(held(FLOAT, &first), first, "a move from the first time there is");
    }

    #[test]
    fn a_still_comes_up_while_the_scene_plays() {
        let still = |tracks: &[Vec<u8>]| {
            let (head, raw) = with_stills(tracks);
            still_at(&head, &raw)
        };
        let up = |at: u32| curve_of(false, &[(0, 0.0), (at, 1.0)], true);
        assert_eq!(still(&[up(20_000)]), Some(20_000));
        assert_eq!(still(&[up(20_000), up(30_000)]), Some(20_000), "one that turns on past the end");
        assert_eq!(still(&[curve_of(false, &[(0, 0.0), (20_000, 1.0), (30_000, 0.0)], true)]), Some(20_000), "what it does past the end is never seen");
        assert_eq!(still(&[curve_of(false, &[(21_000, 0.0), (20_000, 1.0)], true)]), None, "times out of order");
    }

    /// Every byte the edit may change, by where this builder put it: the values and slopes of keys, and a curve's value without any.
    #[test]
    fn nothing_but_values_and_slopes_changes() {
        let jump: Vec<(u32, f64)> = (0..31).map(|k| (k * 800, if k < 25 { 1.0 } else { 900.0 })).collect();
        let slots = |wide: bool, n: usize, from: usize| -> Vec<Range<usize>> { (0..n).map(|k| { let at = from + 18 + 4 * n + (if wide { 32 } else { 28 }) * k; at..at + if wide { 16 } else { 12 } }).collect() };
        let (narrow, wide, on) = (curve_of(false, &jump, false), curve_of(true, &jump, true), switched(|k| k < 25));
        let pad = vec![9, 2, 0, 0, 0, 7];
        let tracks = [
            (FLOAT.0, FLOAT.1, [&pad[..], &narrow, &pad].concat()),
            (PLACE.0, PLACE.1, [&wide[..], &curve_of(true, &[(0, 1.0), (24_000, 2.0)], false), &pad].concat()),
            (BOOL.0, BOOL.1, on.clone()),
        ];
        let values = on.len() - 18 - 31;
        let allowed = [slots(false, 31, pad.len()), slots(true, 31, 0), vec![values..values + 31]];
        let (head, raw) = ending(true, &tracks);
        let new = edited(&head, &raw, still_at(&head, &raw)).unwrap();
        let own: HashSet<usize> = head.exports[4..].iter().step_by(2).zip(&allowed).flat_map(|(e, a)| a.iter().flat_map(|r| r.clone().map(|b| e.at.start + b)).collect::<Vec<_>>()).collect();
        let weight = head.exports[2].at.clone();
        let moved: Vec<usize> = (0..raw.len()).filter(|&b| raw[b] != new[b] && !weight.contains(&b)).collect();
        assert!(moved.len() > 40);
        assert!(moved.iter().all(|b| own.contains(b)), "a key's time or something else changed");
        assert_eq!(new[head.exports[6].at.clone()][wide.len()..], tracks[1].2[wide.len()..], "a channel that does not jump");
    }

    #[test]
    fn a_scene_that_cannot_be_read_counts_as_left() {
        use crate::xtra_asset_answers::tests::Made;
        let scene = |slot: bool| { let mut m = Made::new("/Game/LS_1_MVP"); if slot { m.name("Settings.WeightedBlendables.Array[3].Weight"); } m.add("LS", "LevelSequence", None, vec![1, 2, 3]); m.write() };
        let scripts = natives(&["LevelSequence"]);
        let left = |bytes: &[(&str, Vec<u8>)]| {
            let files: Vec<_> = bytes.iter().map(|(p, _)| (true, p.to_string())).collect();
            edit_all(&files, |p| bytes.iter().find(|b| b.0 == p).map(|b| b.1.clone()), &scripts, &PLAIN).iter().filter(|(_, d, _)| matches!(d, Done::Unread)).count()
        };
        let broken = |slot| { let mut b = scene(slot); let n = b.len(); b[n - 4..].fill(0); b };
        assert!(package_names(&broken(true)).is_some());
        assert_eq!(left(&[("a/LS_1_MVP", scene(true)), ("a/LS_1_MVP_Light", scene(false))]), 0);
        assert_eq!(left(&[("a/LS_1_MVP", broken(true)), ("a/LS_1_MVP_Light", broken(false)), ("a/LS_2_MVP", scene(false))]), 2);
        assert_eq!(left(&[("a/LS_1_MVP", scene(true)), ("a/LS_1_MVP_Light", vec![1; 80])]), 1, "counted once");
        let found = || vec![("a/LS_1_MVP", None), ("a/LS_1_MVP_Light", Some(Some(9))), ("a/LS_2_MVP", Some(Some(7))), ("a/LS_2_MVP_Light", Some(None))];
        assert_eq!(stills(found()), HashMap::from([("ls_2".to_string(), 7)]), "a scene that stays as shipped keeps its parts so");
    }

    #[test]
    fn a_scene_stays_as_it_was_before_the_still_that_covered_its_end() {
        let float = |value: &dyn Fn(u32) -> f64| (FLOAT.0, FLOAT.1, curve(false, &keyed(value), 0.0));
        let flash = |k: u32| match k { 0..24 => 1.0, 24 => 1.5, _ => 50.0 };
        // a channel whose first key comes after the jump of another
        let mut late = curve(true, &[1.0, 300.0], 0.0);
        late[10..18].copy_from_slice(&words(&[20_400, 21_600]));
        let place = |by: f64| (PLACE.0, PLACE.1, [curve(true, &keyed(|k| if k < 25 { 1.0 } else { 1.0 + by }), 0.0), curve(true, &keyed(f64::from), 0.0)].concat());
        let with_late = (PLACE.0, PLACE.1, [place(500.0).2, late].concat());
        let tracks = [
            float(&flash),
            ("MovieSceneBoolTrack", "MovieSceneBoolSection", switched(|k| k < 24)),
            float(&|k| if (17..20).contains(&k) { 9.0 } else { 1.0 }),
            float(&f64::from),
            ("MovieSceneSlomoTrack", FLOAT.1, curve(false, &keyed(flash), 0.0)),
            float(&|k| if k < 10 { 1.0 } else { 9.0 }),
            with_late,
            place(5.0),
        ];
        let (head, raw) = ending(true, &tracks);
        assert_eq!(still_at(&head, &raw), Some(28 * 800));
        let new = edited(&head, &raw, Some(28 * 800)).expect("a flash under the still");
        assert_eq!(new.len(), raw.len());
        let got = shown(&head, &new);
        let want = [
            ("a flash", keyed(|_| 1.0)),
            ("a hero that goes away", keyed(|_| 1.0)),
            ("a short flash the scene was in when it is held", keyed(|k| if k < 17 { 1.0 } else { 9.0 })),
            ("a steady move", keyed(f64::from)),
            ("the speed of the scene", keyed(flash)),
            ("a change well before the end", keyed(|k| if k < 10 { 1.0 } else { 9.0 })),
            ("a camera that jumps", keyed(|_| 1.0)),
            ("the way it goes on from there", keyed(|k| f64::from(k.min(24)))),
            ("what would set off after it", vec![1.0; 2]),
            ("a small step", keyed(|k| if k < 25 { 1.0 } else { 6.0 })),
            ("what moves with it", keyed(f64::from)),
        ];
        assert_eq!(got.len(), want.len());
        for (got, (what, want)) in got.iter().zip(&want) { assert_eq!(got, want, "{what}"); }
        assert!(edited(&head, &new, Some(28 * 800)).is_none(), "a scene already held is left alone");
        let (head, raw) = ending(false, &tracks);
        assert_eq!(still_at(&head, &raw), None);
        assert!(edited(&head, &raw, None).is_none(), "a scene that ends without a still keeps its end");
    }

    #[test]
    fn the_parts_of_a_scene_share_its_still() {
        let dir = "Marvel/Content/Marvel/LevelSequences";
        let (main, light) = (format!("{dir}/LS_1014301307_MVP"), format!("{dir}/Sub/LS_1014301307_MVP_Light"));
        assert_eq!(group(&main), group(&light));
        assert_ne!(group(&main), group(&format!("{dir}/LS_1014301308_MVP")));
        assert_eq!(stills(vec![(&light, Some(Some(9))), (&main, Some(Some(7)))]).get(&group(&light)), Some(&7));
        assert_eq!(stills(vec![(&light, Some(Some(9)))]).get(&group(&main)), Some(&9));
    }

    fn natives(names: &[&str]) -> Scripts {
        use crate::xtra_asset_answers::tests::native;
        Scripts::of(&names.iter().map(|n| (native(n), *n, u64::MAX)).collect::<Vec<_>>())
    }

    #[test]
    fn a_scene_as_the_game_stores_it_is_recolored_in_place() {
        use crate::xtra_asset_answers::tests::Made;
        let scripts = natives(&["LevelSequence", "MovieSceneDoubleVectorTrack", "MovieSceneDoubleVectorSection"]);
        let scene = |keys: Vec<u8>| {
            let mut m = Made::new("/Game/LS_Mvp");
            let (leaf, path) = (m.name("ColorGain"), m.name("Settings.ColorGain"));
            m.add("LS_Mvp", "LevelSequence", None, vec![1, 2, 3]);
            m.add("Track", "MovieSceneDoubleVectorTrack", Some(0), [vec![3], leaf.to_le_bytes().to_vec(), path.to_le_bytes().to_vec()].concat());
            m.add("Section", "MovieSceneDoubleVectorSection", Some(1), [vec![7], keys, vec![0; 3]].concat());
            m.write()
        };
        // the key that moved loses its slope
        let mut want = curve(true, &[1.0, 2.0], 1.0);
        for _ in 0..2 { let at = want.windows(4).position(|w| w == 0.5f32.to_le_bytes()).unwrap(); want[at..at + 4].fill(0); }
        let (done, new) = edit_here(&scene(curve(true, &[0.25, 2.0], 1.0)), &scripts, None, None);
        assert!(matches!(done, Done::Edited) && new == Some(scene(want.clone())));
        assert!(matches!(edit_here(&scene(want), &scripts, None, None), (Done::Same, None)));
        assert!(matches!(edit_here(&[1; 80], &scripts, None, None), (Done::Unread, None)));
    }

    #[test]
    fn an_overlay_as_the_game_stores_it_points_at_the_hidden_material() {
        use crate::xtra_asset_answers::tests::Made;
        const PARENT: &str = "/Game/Marvel/VFX/M_MVPLastFrame_PP";
        let scripts = natives(&["MaterialInstanceConstant"]);
        let overlay = |parent: &str, number: u32, more: &[u64], data: Vec<u8>| {
            let mut m = Made::new("/Game/MI_Mvp");
            m.import(2 << 62);
            more.iter().for_each(|w| { m.import(*w); });
            m.add("MI_Mvp", "MaterialInstanceConstant", None, data);
            let mut p = Package::read(&m.write()).unwrap();
            p.imported.names[0] = Name { text: parent.into(), hash: name_hash(parent) };
            p.imported_numbers[0] = number;
            p.public_hashes[0] = export_hash(parent.rsplit('/').next().unwrap());
            p.write().unwrap()
        };
        let body = || [&[0x0A, 2, 3, 3][..], &(-1i32).to_le_bytes(), &[8; 40], &PLAIN[35..], &[7; 300]].concat();
        let plain = [&PLAIN[..6], &(-1i32).to_le_bytes(), &PLAIN[10..]].concat();
        assert_eq!(plain_child(&overlay(HIDDEN, 0, &[], plain.clone())).as_ref(), Some(&plain));
        assert_eq!(plain_child(&overlay(HIDDEN, 0, &[2 << 62], plain.clone())), None, "one that names another object");
        assert_eq!(plain_child(&overlay(HIDDEN, 0, &[], [&plain[..plain.len() - 18], &plain[plain.len() - 14..]].concat())), None, "one cut short");
        let (done, new) = edit_here(&overlay(PARENT, 0, &[], body()), &scripts, Some(&PLAIN), None);
        assert!(matches!(done, Done::Edited) && new == Some(overlay(HIDDEN, 0, &[], plain)));
        for (why, bytes) in [
            ("another parent", overlay("/Game/M_Other", 0, &[], body())),
            ("a numbered parent", overlay(PARENT, 4, &[], body())),
            ("a second object of the same package", overlay(PARENT, 0, &[2 << 62], body())),
        ] {
            assert!(matches!(edit_here(&bytes, &scripts, Some(&PLAIN), None), (Done::Unread, None)), "{why}");
        }
    }

    /// What differs between two copies of a package. An error: something the game would read another way.
    fn differs(tool: &[u8], own: &[u8], edges: &mut std::collections::BTreeMap<String, usize>) -> Result<Vec<&'static str>, String> {
        use crate::xtra_asset_read::{Pkg, Target};
        let ((a, b), (ta, tb)) = ((Package::read(tool)?, Package::read(own)?), (Pkg::read(tool).ok_or("the tool's")?, Pkg::read(own).ok_or("ours")?));
        let must = |ok: bool, why: &str| if ok { Ok(()) } else { Err(why.to_string()) };
        must(ta.name == tb.name && a.flags == b.flags && a.bulk == b.bulk && a.tail == b.tail, "its name, flags, bulk data, or end")?;
        must(a.exports.len() == b.exports.len(), "its number of objects")?;
        for (i, (x, y)) in ta.exports.iter().zip(&tb.exports).enumerate() {
            let who = |p: &Pkg, e: &crate::xtra_asset_read::Export| [e.outer, e.class, e.super_struct, e.template].map(|t: Target| p.identity(t));
            must(x.name == y.name && x.flags == y.flags && who(&ta, x) == who(&tb, y), "an object's name, flags, or class")?;
            must(a.exports[i].public_hash == b.exports[i].public_hash && a.exports[i].filter == b.exports[i].filter, "an object's public name")?;
            must(x.data == y.data, "an object's data")?;
        }
        let imports = |p: &Pkg| p.imports.iter().map(|t| p.identity(*t)).collect::<Vec<_>>();
        let (ia, ib) = (imports(&ta), imports(&tb));
        // the rest of the header is proven the game's own, so only the object's hash may be another
        let package = |i: &String| i.split('#').next().unwrap_or_default().to_string();
        must(ia.iter().map(package).eq(ib.iter().map(package)), "its imports")?;
        // the data points at names by their place: the shorter list has to be the start of the longer one
        let plain = b.exports.len() == 1 && b.imported.names.iter().any(|n| n.text == HIDDEN);
        must(plain || ta.names.iter().zip(&tb.names).all(|(x, y)| x == y), "its names")?;
        let sorted = |p: &Pkg| { let mut l: Vec<String> = p.imported.iter().map(|n| n.to_ascii_lowercase()).collect(); l.sort(); l };
        must(sorted(&ta) == sorted(&tb), "the packages it imports")?;
        // per object: what has to be made or read before it, in any order
        let waits = |p: &Package| p.dep_headers.iter().map(|h| {
            let mut at = h[0] as usize;
            [1, 2, 3, 4].map(|k| { let from = at; at += h[k] as usize; let mut l = p.dep_entries.get(from..at).unwrap_or_default().to_vec(); l.sort_unstable(); l })
        }).collect::<Vec<_>>();
        let kind = |p: &Pkg, i: i32| match p.target(i) { Some(Target::Script(_)) => "a native object", Some(Target::Package(..)) => "another package's object", Some(Target::Export(_)) => "an object of its own", Some(Target::None) => "nothing", _ => "unknown" };
        for (e, (x, y)) in waits(&a).iter().zip(&waits(&b)).enumerate() {
            for k in 0..4 {
                for (who, p, from, other) in [("the tool", &ta, &x[k], &y[k]), ("the game", &tb, &y[k], &x[k])] {
                    for i in from.iter().filter(|i| !other.contains(i)) { *edges.entry(format!("only {who}: {} {}", ["create before create", "serialize before create", "create before serialize", "serialize before serialize"][k], kind(p, *i))).or_default() += 1; }
                }
                if x[k].len() != y[k].len() && x[k].iter().all(|i| y[k].contains(i)) && y[k].iter().all(|i| x[k].contains(i)) { *edges.entry(format!("listed twice, object {}", e.min(1))).or_default() += 1; }
            }
        }
        let parts = [
            ("the size of the header it was cooked with", a.cooked_header_size == b.cooked_header_size),
            ("the hash of an object it imports", ia == ib),
            ("how many names are listed", a.names == b.names),
            ("the order of the packages it imports", ta.imported == tb.imported),
            ("the zeros before the export hashes", a.pad == b.pad),
            ("the order of the export hashes", a.public_hashes == b.public_hashes),
            ("the order its objects are made and read in", a.bundles == b.bundles),
            ("the order dependencies are listed in", waits(&a) != waits(&b) || (a.dep_headers == b.dep_headers && a.dep_entries == b.dep_entries)),
            ("what an object waits for", waits(&a) == waits(&b)),
        ];
        Ok(parts.into_iter().filter(|p| !p.1).map(|p| p.0).collect())
    }

    /// Whether a package is the game's own once its objects' data is, and an overlay's parent.
    fn undone(own: &[u8], game: &[u8]) -> bool {
        let (Ok(mut p), Ok(was)) = (Package::read(own), Package::read(game)) else { return false };
        if p.exports.len() != was.exports.len() { return false; }
        p.exports.iter_mut().zip(&was.exports).for_each(|(e, old)| e.data.clone_from(&old.data));
        if p.imported != was.imported {
            let swapped = p.imported.names.iter().zip(&was.imported.names).filter(|(a, b)| a != b).collect::<Vec<_>>();
            let hashes = p.public_hashes.iter().zip(&was.public_hashes).filter(|(a, b)| a != b).count();
            if !matches!(swapped[..], [(now, old)] if now.text == HIDDEN && old.text.contains(LAST_FRAME)) || hashes != 1 { return false; }
            (p.imported, p.public_hashes) = (was.imported.clone(), was.public_hashes.clone());
        }
        p == was && p.write().is_ok_and(|b| b == game)
    }

    /// builtins_real's files of both routes: REPAKXTRA_BUILT_TOOL and _NATIVE are the containers (.utoc) of one built-in.
    #[test]
    #[ignore = "needs the game and one built-in made by both routes: REPAKXTRA_PAKS, REPAKXTRA_BUILT_TOOL, REPAKXTRA_BUILT_NATIVE"]
    fn both_routes_make_the_same_packages() {
        let read = |name: &str| {
            let mut all = crate::xtra_container_write::read(Path::new(&std::env::var(name).expect(name))).unwrap();
            all.sort_by_key(|c| c.id);
            all
        };
        let (tool, own) = (read("REPAKXTRA_BUILT_TOOL"), read("REPAKXTRA_BUILT_NATIVE"));
        let listed = |all: &[crate::xtra_container_write::Chunk]| all.iter().map(|c| (c.id, c.path.as_ref().map(|p| p.to_ascii_lowercase()))).collect::<Vec<_>>();
        assert_eq!(listed(&tool), listed(&own));
        let key = aes_key();
        let game = Index::stock(Path::new(&std::env::var("REPAKXTRA_PAKS").expect("REPAKXTRA_PAKS")), &key).unwrap();
        let (mut same, mut kinds, mut wrong) = (0, std::collections::BTreeMap::<&str, (usize, String)>::new(), Vec::new());
        let mut edges = std::collections::BTreeMap::new();
        for (a, b) in tool.iter().zip(&own) {
            let path = b.path.clone().unwrap_or_default();
            if !game.package(path.trim_end_matches(".uasset"), &key).is_some_and(|was| undone(&b.data, &was)) { wrong.push(format!("{path}: more than its edit differs from the game's")); }
            if a == b { same += 1; continue; }
            use crate::xtra_asset_read::{Pkg, Target};
            let (ta, tb) = (Pkg::read(&a.data).unwrap(), Pkg::read(&b.data).unwrap());
            for (x, y) in ta.imports.iter().zip(&tb.imports).filter(|(x, y)| ta.identity(**x) != tb.identity(**y)) {
                let Target::Package(at, hash) = *y else { continue };
                let of = &tb.imported[at];
                let has = |hash: u64| game.package(of, &key).and_then(|p| Package::read(&p).ok()).map(|p| p.exports.iter().any(|e| e.public_hash == hash));
                let theirs = if let Target::Package(_, h) = *x { has(h) } else { None };
                println!("  {path} imports from {of}: the game's own hash is there {:?}, the tool's {theirs:?}", has(hash));
            }
            match differs(&a.data, &b.data, &mut edges) {
                Ok(parts) => for part in parts { let k = kinds.entry(part).or_insert((0, path.clone())); k.0 += 1; },
                Err(why) => wrong.push(format!("{path}: {why}")),
            }
        }
        println!("{} packages, {same} the same bytes", own.len());
        for (part, (n, first)) in &kinds { println!("  {n} differ in {part}, the first {first}"); }
        for (edge, n) in &edges { println!("  dependency {edge}: {n}"); }
        wrong.iter().take(20).for_each(|w| println!("  WRONG {w}"));
        assert!(wrong.is_empty(), "{} packages the game would read another way", wrong.len());
    }

    /// A curve's bytes that an edit may change, from the whole range its section gives it: each key's value and slopes, and the value without any.
    fn slots_of(data: &[u8], at: &Range<usize>) -> Option<(Vec<i32>, Vec<Range<usize>>)> {
        let n = num(data, at.start + 6)?;
        let size = num(data, at.start + 10 + 4 * n)?;
        let (width, first) = (size - 24, at.start + 18 + 4 * n);
        let default = first + size * n;
        if at.end != default + width + 16 { return None; }
        Some((times(data, at.start + 10, n), (0..n).map(|k| first + size * k..first + size * k + width + 8).chain([default..default + width]).collect()))
    }

    /// Every scene of the game against the mappings' own places, and with REPAKXTRA_BUILT (.utoc, split by ;) every byte the edit changed.
    #[test]
    #[ignore = "needs the game and its mappings: REPAKXTRA_PAKS, REPAKXTRA_USMAP"]
    fn every_change_is_at_a_place_the_mappings_give() {
        use crate::xtra_asset_read::{trace, Declared, Pkg};
        let var = |n: &str| std::env::var(n).expect(n);
        let (paks, key) = (var("REPAKXTRA_PAKS"), aes_key());
        let paks = Path::new(&paks);
        let game = Index::stock(paks, &key).unwrap();
        let scripts = crate::xtra_native_route::natives(paks, &key).unwrap();
        let scenes: Vec<(String, Vec<u8>)> = listed(&game).unwrap().into_par_iter().filter(|f| f.0).map(|f| { let b = game.package(&f.1, &key).unwrap(); (f.1, b) }).collect();
        let first: Vec<Pkg> = scenes.iter().map(|(_, b)| Pkg::read(b).unwrap()).collect();
        let layouts = crate::xtra_builtins::native::Game::open(paks, &var("REPAKXTRA_USMAP")).unwrap().layouts(&first).unwrap();
        let all: Vec<_> = scenes.par_iter().map(|(path, b)| { let (head, raw) = opened(&Package::read(b).unwrap(), &scripts); (path, head, raw, has_slot(b)) }).collect();
        let stills = stills(all.iter().filter(|a| a.3).map(|(p, h, r, _)| (p.as_str(), Some(still_at(h, r)))).collect());
        let built: Vec<HashMap<String, Vec<u8>>> = std::env::var("REPAKXTRA_BUILT").unwrap_or_default().split(';').filter(|b| !b.is_empty()).map(|b| {
            crate::xtra_container_write::read(Path::new(b)).unwrap().into_iter().filter_map(|c| Some((c.path?.trim_end_matches(".uasset").to_ascii_lowercase(), c.data))).collect()
        }).collect();
        let found: Vec<(String, String)> = all.par_iter().zip(&first).flat_map_iter(|((path, head, raw, _), pkg)| {
            let mut out: Vec<String> = Vec::new();
            let mut more = Declared::default();
            more.add(pkg, &layouts.schema);
            let still = stills.get(&group(path)).copied();
            let (mut curves, mut switches) = (Vec::new(), Vec::new());
            for (i, e) in head.exports.iter().enumerate().filter(|(_, e)| e.class.ends_with("Section")) {
                let data = &raw[e.at.clone()];
                let (_, read, blocks) = trace(pkg, i, &layouts.schema, &more);
                let on_off = ["MovieSceneBoolSection", "MovieSceneSpawnSection"].contains(&e.class.as_str());
                if read.is_err() { out.push(format!("{} the mappings do not read", e.class)); continue; }
                let mut real: Vec<Range<usize>> = blocks.iter().flat_map(|b| &b.items).filter(|i| !i.zero && Curve::read(data, i.at.start, i.at.end).is_some_and(|c| c.end == i.at.end)).map(|i| i.at.clone()).collect();
                real.sort_by_key(|r| r.start);
                real.dedup();
                if Curve::all(data, &(0..data.len())).iter().map(|(at, c)| *at..c.end).ne(real.iter().cloned()) { out.push(format!("WRONG curves of {}", e.class)); }
                curves.extend(real.into_iter().map(|r| (i, r)));
                if !on_off { continue; }
                let channel = blocks.iter().find_map(|b| { let of = |n: &str| b.items.iter().find(|i| &*i.name == n && !i.zero); Some((of("Times")?, of("Values")?)) });
                let real = channel.map(|(t, v)| (times(data, t.at.start + 4, num(data, t.at.start).unwrap()), v.at.start + 4..v.at.end));
                let ours = switch(raw, &e.at).map(|(t, v)| (t, v.start - e.at.start..v.end - e.at.start));
                out.push(match (&real, &ours) { (None, None) => "switch sections without keys", (Some(_), None) => "WRONG switch not read", _ if real == ours => "switch sections read where the mappings say", _ => "WRONG switch places" }.into());
                if let Some((t, v)) = real { switches.push((i, t, v)); }
            }
            if let Some(still) = still { if hold(head, &mut raw.clone(), still) { out.push("scenes that change suddenly under the still, as the game ships them".into()); } }
            for (b, made) in built.iter().enumerate() {
                let Some(new) = made.get(&path.to_ascii_lowercase()) else {
                    if still.is_some_and(|s| hold(head, &mut raw.clone(), s)) { out.push(format!("WRONG {b}: a scene to hold that is not in it")); }
                    continue;
                };
                let (_, new) = opened(&Package::read(new).unwrap(), &scripts);
                assert_eq!(new.len(), raw.len(), "{path}");
                let colors = recolor(head, raw).unwrap_or_else(|| raw.clone());
                let from = still.map_or(i32::MAX, |s| s - LEAD - SECOND / 10);
                let mut own = vec![false; raw.len()];
                let mut early = 0;
                for (i, r) in &curves {
                    let at = head.exports[*i].at.start;
                    let (times, slots) = slots_of(&raw[head.exports[*i].at.clone()], r).unwrap();
                    for (k, slot) in slots.iter().enumerate() {
                        let slot = at + slot.start..at + slot.end;
                        own[slot.clone()].fill(true);
                        // the slope out of the last key that stays is the only thing that changes at a key before the cut
                        let value = slot.start..slot.end - if k < times.len() { 8 } else { 0 };
                        early += usize::from(new[value.clone()] != colors[value] && times.get(k).is_none_or(|t| *t <= from));
                        early += usize::from(new[slot.clone()] != colors[slot] && times.get(k + 1).or(times.last()).is_none_or(|t| *t <= from));
                    }
                }
                for (i, times, values) in &switches {
                    let at = head.exports[*i].at.start + values.start;
                    own[at..at + times.len()].fill(true);
                    early += (0..times.len()).filter(|k| raw[at + k] != new[at + k] && times[*k] <= from + SECOND / 10).count();
                    if still.is_some() && !head.exports[head.exports[*i].outer.max(1) - 1].class.contains("Slomo") && (1..times.len()).any(|k| times[k] > from + SECOND / 10 && new[at + k] != new[at + k - 1]) { out.push(format!("WRONG {b}: a switch still changes under the still")); }
                }
                out.push(format!("{b}: scenes compared"));
                out.extend((0..raw.len()).filter(|&i| raw[i] != new[i]).map(|i| if own[i] { format!("{b}: bytes changed") } else { format!("WRONG {b}: a byte changed outside of a value or slope") }));
                if early > 0 { out.push(format!("WRONG {b}: a change before the cut")); }
                if let Some(still) = still { if hold(head, &mut new.clone(), still) { out.push(format!("LEFT {b}: scenes that still change suddenly under the still")); } }
                let Some(cut) = still.map(|s| s - LEAD) else { continue };
                for (i, r) in curves.iter().filter(|(i, _)| head.exports[head.exports[*i].outer.max(1) - 1].class == "MovieSceneFadeTrack") {
                    let at = head.exports[*i].at.start;
                    let (times, slots) = slots_of(&raw[head.exports[*i].at.clone()], r).unwrap();
                    let dark = |b: &[u8], k: usize| f64::from(f32::from_le_bytes(b[at + slots[k].start..at + slots[k].start + 4].try_into().unwrap()));
                    let next = times.partition_point(|t| *t <= cut);
                    if next == times.len() { out.push(format!("{b}: fades over before the cut")); continue; }
                    // as dark as the game's own scene is at the cut, a straight line between two keys
                    let before = if next == 0 { dark(raw, 0) } else {
                        let steps = raw[at + slots[next - 1].start + 24] == 1;
                        let part = if steps { 0.0 } else { f64::from(cut - times[next - 1]) / f64::from(times[next] - times[next - 1]) };
                        dark(raw, next - 1) + part * (dark(raw, next) - dark(raw, next - 1))
                    };
                    let darkest = (next..times.len()).map(|k| dark(&new, k)).fold(f64::MIN, f64::max);
                    out.push(if darkest > before + 0.001 { format!("WRONG {b}: a fade darker than before the cut, {before:.3} to {darkest:.3}") } else { format!("{b}: fades no darker than before the cut") });
                }
            }
            out.into_iter().map(|what| (what, path.to_string())).collect::<Vec<_>>()
        }).collect();
        println!("{} scenes, {} end on a still", scenes.len(), stills.len());
        let mut counts = std::collections::BTreeMap::<String, (usize, String)>::new();
        for (what, path) in found { counts.entry(what).or_insert((0, path)).0 += 1; }
        for (what, (n, path)) in &counts { println!("  {n} {what}, the first {path}"); }
        assert!(!counts.keys().any(|what| what.starts_with("WRONG") || what.starts_with("LEFT")));
    }
}
