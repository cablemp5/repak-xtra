//! MVP scenes in full color, edited on bytes without mappings so a new MVP is covered as soon as a game update brings it.
use std::collections::HashSet;
use std::ops::Range;
use std::path::Path;

use rayon::prelude::*;

use crate::vfx_updater::progress::NoOpProgressSink;
use crate::vfx_updater::uasset_tool::pack_to_iostore;
use crate::xtra_attack_defend::{int, string};
use crate::xtra_iostore_read::{aes_key, package_imports, package_names, Index};

pub(crate) const ID: &str = "full-color-mvps";
const PACKAGE_TAG: [u8; 4] = [0xC1, 0x83, 0x2A, 0x9E];
const CHANGED: &str = "The game changed how it stores its MVP scenes, so they stay as the game ships them";
/// The game's own see-through material.
const HIDDEN: &str = "/Game/Marvel/Characters/Common/Materials/M_Hide";
const LAST_FRAME: &str = "M_MVPLastFrame";
/// What follows the properties of a material instance that has no shaders of its own.
const NO_SHADERS: [u8; 14] = [0, 0, 0, 0, 1, 0, 0, 0, 0, 3, 0, 0, 0, 0];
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

/// A last-frame material's header and body as a plain child of the game's hidden one, None when the game stores any part another way.
#[allow(clippy::cast_possible_truncation)] // offsets into a header read from 4 byte fields
fn hide(head: &Header, header: &[u8], raw: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let [export] = &head.exports[..] else { return None };
    if export.class != "MaterialInstanceConstant" || export.at != (0..raw.len().checked_sub(4)?) || !raw.ends_with(&PACKAGE_TAG) { return None; }
    if !raw.windows(NO_SHADERS.len()).any(|w| w == NO_SHADERS) { return None; }
    // The properties' index: two bytes a run, the last one flagged. The first run starts at Parent, the first value after the index.
    if raw[0] & 0x80 != 0 || raw[1] >> 1 != 1 { return None; }
    let runs = raw.chunks_exact(2).position(|run| run[1] & 1 == 1)? + 1;
    let parent = raw.get(runs * 2..runs * 2 + 4)?;
    let field = |at: usize| num(header, head.fields + at);
    let import = usize::try_from(-i64::from(int(parent, &mut 0)?) - 1).ok().filter(|i| Some(*i) < field(IMPORTS))?;
    let mut parents = 0;
    for i in 0..field(IMPORTS)? {
        let at = field(IMPORTS + 4)? + i * IMPORT_SIZE + 20;
        let ours = head.names.get(num(header, at)?)?.rsplit('/').next()?.starts_with(LAST_FRAME);
        // a numbered name would keep its number after the swap and point at a material that is not there
        if (i == import && !ours) || (ours && num(header, at + 4)? != 0) { return None; }
        parents += usize::from(ours);
    }
    if parents != 2 { return None; }
    let body = [&[raw[0], raw[1] | 1][..], parent, &NO_SHADERS, &PACKAGE_TAG].concat();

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

/// The MVP scenes that recolor the picture, the last-frame overlay's materials (extract paths without extension), and a count of unread files.
fn find(paks: &Path) -> Result<(Vec<String>, Vec<String>, usize), String> {
    let key = aes_key();
    let index = Index::stock(paks, &key)?;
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
    let checked: Vec<(bool, String, Option<bool>)> = files.into_par_iter().map(|(scene, path)| {
        let wanted = index.package(&path, &key).and_then(|package| Some(if scene {
            package_names(&package)?.iter().any(|n| effect(n) || setting(n).is_some())
        } else {
            package_imports(&package)?.iter().any(|i| i.rsplit('/').next().is_some_and(|n| n.starts_with(LAST_FRAME)))
        }));
        if wanted.is_none() { log::warn!("[full-color-mvps] {path} could not be read"); }
        (scene, path, wanted)
    }).collect();
    let paths = |scenes: bool| checked.iter().filter(|(scene, _, wanted)| *scene == scenes && *wanted == Some(true)).map(|(_, p, _)| p.clone()).collect::<Vec<_>>();
    Ok((paths(true), paths(false), checked.iter().filter(|(.., wanted)| wanted.is_none()).count()))
}

enum Done { Edited, Same, Unread }

/// Edits one extracted file into `staged`. One that does not read as expected stays as the game ships it.
fn edit(legacy: &Path, staged: &Path, path: &str, overlay: bool) -> Result<Done, String> {
    let from = |ext: &str| legacy.join(format!("{path}.{ext}"));
    let (Ok(head), Ok(raw)) = (std::fs::read(from("uasset")), std::fs::read(from("uexp"))) else { return Ok(Done::Unread) };
    let Some(parsed) = header(&head, raw.len()) else { return Ok(Done::Unread) };
    let (head, body) = if overlay {
        let Some(made) = hide(&parsed, &head, &raw) else { return Ok(Done::Unread) };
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
    let (scenes, overlays, unread) = tauri::async_runtime::spawn_blocking(move || find(&from)).await.map_err(|e| e.to_string())??;
    // an empty list would extract the whole game
    if scenes.is_empty() || overlays.is_empty() { return Err(CHANGED.into()); }
    crate::xtra_ko::extract(paks, &legacy, [&scenes[..], &overlays[..]].concat(), false).await?;

    let (dirs, lists) = ((legacy.clone(), staged.clone()), [(scenes, false), (overlays, true)]);
    let [(scenes, scenes_left, scenes_same), (overlays, overlays_left, _)] = tauri::async_runtime::spawn_blocking(move || {
        let run = |(paths, overlay): &(Vec<String>, bool)| -> Result<(usize, usize, usize), String> {
            let done = paths.par_iter().map(|path| edit(&dirs.0, &dirs.1, path, *overlay).map(|d| (path, d))).collect::<Result<Vec<_>, _>>()?;
            for (path, _) in done.iter().filter(|(_, d)| matches!(d, Done::Unread)) { log::warn!("[full-color-mvps] {path} left as the game ships it"); }
            let count = |want: fn(&Done) -> bool| done.iter().filter(|(_, d)| want(d)).count();
            Ok((count(|d| matches!(d, Done::Edited)), count(|d| matches!(d, Done::Unread)), count(|d| matches!(d, Done::Same))))
        };
        Ok::<_, String>([run(&lists[0])?, run(&lists[1])?])
    }).await.map_err(|e| e.to_string())??;
    let left = unread + scenes_left + overlays_left;
    if scenes_same > 0 { log::info!("[full-color-mvps] {scenes_same} scenes name an effect they do not use"); }
    // a few odd files are fine, most of them means the game stores its scenes another way now
    if scenes == 0 || overlays == 0 || left + scenes_same > (scenes + overlays) / 10 { return Err(CHANGED.into()); }
    let packed = work.join("packed");
    pack_to_iostore(tool, usmap, &s(&staged), &s(&packed), None, &NoOpProgressSink).await?;
    // the packer writes a numbered package name as plain text, which is another name to the game
    let (from, toc, out) = (paks.to_path_buf(), packed.with_extension("utoc"), out_base.with_extension("utoc"));
    tauri::async_runtime::spawn_blocking(move || crate::xtra_vfx_names::stage(&from, &toc, &out, false)).await.map_err(|e| e.to_string())??;
    let rest = if left == 0 { String::new() } else { format!(", {left} files left as the game ships them") };
    Ok(format!("{scenes} MVP scene files in full color, {overlays} last-frame overlays hidden{rest}"))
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
            if let Some(h) = header(&bad, raw.len()) { recolor(&h, &raw); hide(&h, &bad, &raw); }
        }
    }

    #[test]
    fn a_last_frame_material_becomes_a_plain_child_of_the_hidden_one() {
        let parent = "/Game/Marvel/VFX/Materials/Common/PostProcess/M_MVPLastFrame_PP";
        let names = ["BGTex", "MaterialInstanceConstant", parent, "M_MVPLastFrame_PP", "T_MVP"];
        let body = [&[0x0A, 2, 3, 3][..], &(-2i32).to_le_bytes(), &[8; 40], &NO_SHADERS, &[7; 300]].concat();
        let (head, raw) = package(&names, &[1, 3, 2, 4], &[(-1, 0, body.clone())]);
        let got = hide(&header(&head, raw.len()).unwrap(), &head, &raw).unwrap();
        let want = [&[0x0A, 3][..], &(-2i32).to_le_bytes(), &NO_SHADERS].concat();
        assert_eq!(got, package(&["BGTex", "MaterialInstanceConstant", HIDDEN, "M_Hide", "T_MVP"], &[1, 3, 2, 4], &[(-1, 0, want)]));

        let refused = |names: &[&str], body: Vec<u8>| { let (h, r) = package(names, &[1, 3, 2, 4], &[(-1, 0, body)]); hide(&header(&h, r.len()).unwrap(), &h, &r).is_none() };
        assert!(refused(&["BGTex", "MaterialInstanceConstant", "/Game/M_Other", "M_Other", "T_MVP"], body.clone()), "another parent");
        assert!(refused(&names, body[..body.len() - 300 - NO_SHADERS.len()].to_vec()), "no known end of its properties");
        assert!(refused(&names, [&[0x0A, 4], &body[2..]].concat()), "a first value that is not the parent alone");
        let read = header(&head, raw.len()).unwrap();
        let imports = num(&head, read.fields + IMPORTS + 4).unwrap();
        for import in [1, 2] {
            let mut numbered = head.clone();
            numbered[imports + import * IMPORT_SIZE + 24] = 3;
            assert!(hide(&read, &numbered, &raw).is_none(), "a numbered parent would become a numbered M_Hide");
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
}
