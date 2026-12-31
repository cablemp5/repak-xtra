//! MVP scenes in full color, edited on bytes without mappings so a new MVP is covered as soon as a game update brings it.
use std::collections::HashSet;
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

/// The game's switches for the screen effects drawn over the hero. Their usual value in its own scenes is 0.
const SWITCHES: [&str; 10] = [
    "BlackWhiteSwitch", "VignetteSwitch", "CutOutFlashSwitch", "GradientDotSwitch", "HueSeparateSwitch",
    "NoiseSwitch", "PosterEdgeSwitch", "RimDotSwitch", "ShadowLineSwitch", "FlowNoiseSwitch",
];

fn effect(name: &str) -> bool {
    SWITCHES.contains(&name) || ["BlackWhite", "Vignette_", "SceneBlackWhite"].iter().any(|p| name.starts_with(p))
}

/// The neutral value of a camera setting that recolors the picture. Gamma, gain and offset only lose what darkens it.
fn neutral(setting: &str) -> Option<Rule> {
    let starts = |list: &[&str]| list.iter().any(|p| setting.starts_with(p));
    Some(match setting {
        "VignetteIntensity" | "EnableMVPExpandCharacterFillDepth" | "FilmGrainIntensity" | "SceneFringeIntensity" | "WhiteTint" => |_| 0.0,
        "WhiteTemp" => |_| 6500.0,
        "ColorGamma" | "ColorGain" => |v| v.max(1.0),
        _ if starts(&["ColorSaturation", "ColorContrast", "ColorGamma", "ColorGain"]) => |_| 1.0,
        _ if starts(&["ColorOffset"]) => |v| v.max(0.0),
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

    /// Whether a value changed. A changed key, and every key of a curve that is now flat, loses its slope so nothing overshoots.
    #[allow(clippy::cast_possible_truncation, clippy::float_cmp)] // a narrow curve stores f32, and only an exact change counts
    fn set(&self, raw: &mut [u8], rule: Rule) -> bool {
        let width = if self.wide { 8 } else { 4 };
        let get = |raw: &[u8], at: usize| if self.wide { f64::from_le_bytes(raw[at..at + 8].try_into().unwrap()) }
            else { f64::from(f32::from_le_bytes(raw[at..at + 4].try_into().unwrap())) };
        let stride = width + 24;
        let slots: Vec<usize> = (0..self.count).map(|k| self.first + stride * k).chain([self.default]).collect();
        let new: Vec<f64> = slots.iter().map(|&at| rule(get(raw, at))).collect();
        let flat = new.iter().all(|v| *v == new[0]);
        let mut changed = false;
        for (&at, &value) in slots.iter().zip(&new) {
            let moved = get(raw, at) != value;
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

/// The scene with its recoloring neutral and every other byte kept, None when it has none.
#[allow(clippy::cast_possible_truncation)] // positions in a name table counted by 4 bytes
fn recolor(head: &Header, raw: &[u8]) -> Option<Vec<u8>> {
    let mut out = raw.to_vec();
    let index = |name: &str| head.names.iter().position(|n| n == name);
    // a track names its setting as two names in a row: ColorGain, Settings.ColorGain
    let settings: Vec<([u8; 16], Rule)> = head.names.iter().enumerate().filter_map(|(path, name)| {
        let (leaf, rule) = setting(name)?;
        let mut pair = [0; 16];
        pair[..4].copy_from_slice(&(index(leaf)? as u32).to_le_bytes());
        pair[8..12].copy_from_slice(&(path as u32).to_le_bytes());
        Some((pair, rule))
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

/// One game package edited, an overlay's material into `overlay`. One that does not read as expected stays as the game ships it.
fn edit_here(bytes: &[u8], scripts: &Scripts, overlay: Option<&[u8]>) -> (Done, Option<Vec<u8>>) {
    let Some(mut p) = Package::read(bytes).ok().filter(|p| p.tail == PACKAGE_TAG) else { return (Done::Unread, None) };
    if let Some(plain) = overlay {
        if hide_here(&mut p, scripts, plain).is_none() { return (Done::Unread, None); }
    } else {
        let head = parts(&p, scripts);
        let raw: Vec<u8> = p.exports.iter().flat_map(|e| &e.data).copied().collect();
        let Some(new) = recolor(&head, &raw) else { return (Done::Same, None) };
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
    let done: Vec<_> = listed(&game)?.into_par_iter().filter_map(|(scene, path)| {
        let package = game.package(&path, &key);
        let (done, new) = match package.as_deref().and_then(|p| wanted(scene, p)) {
            Some(false) => return None,
            Some(true) => edit_here(package.as_deref()?, &scripts, (!scene).then_some(&plain[..])),
            None => (Done::Unread, None),
        };
        if matches!(done, Done::Unread) { log::warn!("[full-color-mvps] {path} left as the game ships it"); }
        Some((scene, done, new.map(|b| (format!("{path}.uasset"), b))))
    }).collect();
    let count = |want: fn(bool, &Done) -> bool| done.iter().filter(|(scene, d, _)| want(*scene, d)).count();
    let summary = settle(count(|s, d| s && matches!(d, Done::Edited)), count(|s, d| !s && matches!(d, Done::Edited)), count(|_, d| matches!(d, Done::Unread)), count(|_, d| matches!(d, Done::Same)))?;
    let made: Vec<_> = done.into_iter().filter_map(|(.., new)| new).collect();
    crate::xtra_container_write::pack_as_game(&game, &key, &made, out_base)?;
    Ok(summary)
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

/// Whether a scene names an effect that recolors the picture, or a material is one of the last-frame overlay's.
fn wanted(scene: bool, package: &[u8]) -> Option<bool> {
    Some(if scene {
        package_names(package)?.iter().any(|n| effect(n) || setting(n).is_some())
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
    /// the MVP scenes that recolor the picture, as extract paths without extension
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
    let checked: Vec<(bool, String, Option<bool>)> = listed(&index)?.into_par_iter().map(|(scene, path)| {
        let wanted = index.package(&path, &key).and_then(|package| wanted(scene, &package));
        if wanted.is_none() { log::warn!("[full-color-mvps] {path} could not be read"); }
        (scene, path, wanted)
    }).collect();
    let paths = |scenes: bool| checked.iter().filter(|(scene, _, wanted)| *scene == scenes && *wanted == Some(true)).map(|(_, p, _)| p.clone()).collect::<Vec<_>>();
    Ok(Found { scenes: paths(true), overlays: paths(false), unread: checked.iter().filter(|(.., wanted)| wanted.is_none()).count(), plain: hidden_child(&index, &key)? })
}

enum Done { Edited, Same, Unread }

/// Edits one extracted file into `staged`, an overlay's material into `overlay`. One that does not read as expected stays as the game ships it.
fn edit(legacy: &Path, staged: &Path, path: &str, overlay: Option<&[u8]>) -> Result<Done, String> {
    let from = |ext: &str| legacy.join(format!("{path}.{ext}"));
    let (Ok(head), Ok(raw)) = (std::fs::read(from("uasset")), std::fs::read(from("uexp"))) else { return Ok(Done::Unread) };
    let Some(parsed) = header(&head, raw.len()) else { return Ok(Done::Unread) };
    let (head, body) = if let Some(plain) = overlay {
        let Some(made) = hide(&parsed, &head, &raw, plain) else { return Ok(Done::Unread) };
        made
    } else {
        let Some(body) = recolor(&parsed, &raw) else { return Ok(Done::Same) };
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
        let run = |(paths, overlay): &(Vec<String>, bool)| -> Result<(usize, usize, usize), String> {
            let done = paths.par_iter().map(|path| edit(&dirs.0, &dirs.1, path, overlay.then_some(&plain[..])).map(|d| (path, d))).collect::<Result<Vec<_>, _>>()?;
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
            if let Some(h) = header(&bad, raw.len()) { recolor(&h, &raw); hide(&h, &bad, &raw, &PLAIN); }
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
        assert!(setting("Intensity").is_none() && setting("Settings.BloomIntensity").is_none() && setting("Settings.WeightedBlendables.Array[0].Weight").is_none());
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
        let (done, new) = edit_here(&scene(curve(true, &[0.25, 2.0], 1.0)), &scripts, None);
        assert!(matches!(done, Done::Edited) && new == Some(scene(want.clone())));
        assert!(matches!(edit_here(&scene(want), &scripts, None), (Done::Same, None)));
        assert!(matches!(edit_here(&[1; 80], &scripts, None), (Done::Unread, None)));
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
        let (done, new) = edit_here(&overlay(PARENT, 0, &[], body()), &scripts, Some(&PLAIN));
        assert!(matches!(done, Done::Edited) && new == Some(overlay(HIDDEN, 0, &[], plain)));
        for (why, bytes) in [
            ("another parent", overlay("/Game/M_Other", 0, &[], body())),
            ("a numbered parent", overlay(PARENT, 4, &[], body())),
            ("a second object of the same package", overlay(PARENT, 0, &[2 << 62], body())),
        ] {
            assert!(matches!(edit_here(&bytes, &scripts, Some(&PLAIN)), (Done::Unread, None)), "{why}");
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
}
