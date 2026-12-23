//! Rivals keeps the view's width on a narrow screen, so a stretched picture shows people at normal width. Keeping the height instead makes them wider and cuts the sides.
use std::path::Path;

use serde_json::Value;

use crate::vfx_updater::progress::NoOpProgressSink;
use crate::vfx_updater::uasset_tool::{convert_uassets_to_json, pack_to_iostore};
use crate::xtra_iostore_read::{aes_key, Index};

pub(crate) const ID: &str = "stretched-view";
const CAMERA: &str = "FollowCamera";
/// Where UCameraComponent stores AspectRatioAxisConstraint and bOverrideAspectRatioAxisConstraint. `reads_wider` proves both against the mappings.
const AXIS: u16 = 8;
const OVERRIDE: u16 = 10;

/// Every hero in the installed game, so a new one needs no app update.
fn heroes(paks: &Path) -> Result<Vec<String>, String> {
    let game = Index::stock(paks, &aes_key())?;
    let found: Vec<String> = (1000..2000).map(|id| format!("Marvel/Content/Marvel/Characters/{id}/{id}_CharacterBP")).filter(|p| game.has(p)).collect();
    if found.is_empty() { return Err("The game's heroes were not found".into()); }
    Ok(found)
}

/// A camera's stored fields with "keep the height" put in front, None when it already stores one of the two or is laid out another way.
fn wider(camera: &[u8]) -> Option<Vec<u8>> {
    const ONE_VALUE: u16 = 1 << 9;
    const HAS_ZEROES: u16 = 1 << 7;
    const LAST: u16 = 1 << 8;
    let fragments: Vec<u16> = camera.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).scan(false, |done, f| {
        (!std::mem::replace(done, *done || f & LAST != 0)).then_some(f)
    }).collect();
    let first = *fragments.first()?;
    if fragments.last()? & LAST == 0 || fragments.iter().any(|f| f & HAS_ZEROES != 0) || first & 0x7F <= OVERRIDE { return None; }
    let mut out = Vec::with_capacity(camera.len() + 6);
    for fragment in [AXIS | ONE_VALUE, (OVERRIDE - AXIS - 1) | ONE_VALUE, first - (OVERRIDE + 1)].iter().chain(&fragments[1..]) {
        out.extend(fragment.to_le_bytes());
    }
    // AspectRatio_MaintainYFOV is 0, and the switch that makes the camera use it is on
    out.extend([0, 1]);
    out.extend(&camera[fragments.len() * 2..]);
    Some(out)
}

/// A cooked package's header, read only as far as the numbers that move when one export grows.
struct Header<'a>(&'a [u8]);

impl Header<'_> {
    fn i32(&self, at: usize) -> Option<usize> {
        usize::try_from(i32::from_le_bytes(self.0.get(at..at + 4)?.try_into().ok()?)).ok()
    }
    fn i64(&self, at: usize) -> Option<usize> {
        usize::try_from(i64::from_le_bytes(self.0.get(at..at + 8)?.try_into().ok()?)).ok()
    }
    /// The end of the text at `at`, and its bytes when it is plain.
    fn text(&self, at: usize) -> Option<(usize, &[u8])> {
        let len = i32::from_le_bytes(self.0.get(at..at + 4)?.try_into().ok()?);
        let end = at + 4 + if len < 0 { len.unsigned_abs() as usize * 2 } else { len as usize };
        Some((end, if len > 0 { self.0.get(at + 4..end - 1)? } else { &[] }))
    }
}

/// The hero's .uasset and .uexp with its camera keeping the height. Nothing else changes but the places after it.
fn edit(asset: &[u8], exports: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    const COUNTS: usize = 32;
    const EXPORT: usize = 96;
    const SIZE: usize = 28;
    const PLACE: usize = 36;
    let head = Header(asset);
    // no custom versions listed: what a cooked package has, and what puts the rest where it is read
    if head.i32(24)? != 0 || head.i32(28)? != asset.len() { return None; }
    let (at, _) = head.text(COUNTS)?;
    let (names, names_at) = (head.i32(at + 4)?, head.i32(at + 8)?);
    let (count, table, depends) = (head.i32(at + 28)?, head.i32(at + 32)?, head.i32(at + 44)?);
    if table + count * EXPORT != depends { return None; }

    let mut camera_name = None;
    let mut next = names_at;
    for i in 0..names {
        let (end, name) = head.text(next)?;
        if name == CAMERA.as_bytes() { camera_name = Some(i); }
        next = end + 4;
    }
    let camera_name = camera_name?;
    let rows: Vec<usize> = (0..count).map(|i| table + i * EXPORT).collect();
    let mut cameras = rows.iter().filter(|&&row| head.i32(row + 16) == Some(camera_name) && head.i32(row + 20) == Some(0));
    let (&row, None) = (cameras.next()?, cameras.next()) else { return None };
    let (size, place) = (head.i64(row + SIZE)?, head.i64(row + PLACE)?);
    let start = place.checked_sub(asset.len())?;
    let new = wider(exports.get(start..start + size)?)?;

    let grown = new.len() - size;
    let mut header = asset.to_vec();
    let mut put = |at: usize, value: usize| header[at..at + 8].copy_from_slice(&(value as u64).to_le_bytes());
    put(row + SIZE, new.len());
    for &row in &rows {
        let was = head.i64(row + PLACE)?;
        if was > place { put(row + PLACE, was + grown); }
    }
    let bulk = bulk_place(&head, at)?;
    let was = head.i64(bulk)?;
    if was < place + size { return None; }
    put(bulk, was + grown);
    Some((header, [&exports[..start], &new, &exports[start + size..]].concat()))
}

/// Where the header says the bulk data starts, past two engine versions of 10 bytes and a name each. `at`: the end of the folder name.
fn bulk_place(head: &Header, at: usize) -> Option<usize> {
    let generations = at + 80;
    let (engine, _) = head.text(generations + 4 + head.i32(generations)? * 8 + 10)?;
    let (compatible, _) = head.text(engine + 10)?;
    // compression flags, compressed chunks, package source, packages to cook, and the asset registry's place
    if head.i32(compatible + 4)? != 0 || head.i32(compatible + 12)? != 0 { return None; }
    Some(compatible + 20)
}

/// The rebuilt hero, read back with the game's own field names, has both fields and still hangs its camera where it was.
fn reads_wider(doc: &Value) -> bool {
    doc["Exports"].as_array().into_iter().flatten().find(|e| e["ObjectName"] == CAMERA).and_then(|e| e["Data"].as_array()).is_some_and(|fields| {
        let value = |name: &str| fields.iter().find(|f| f["Name"] == name).map(|f| &f["Value"]);
        value("AspectRatioAxisConstraint").and_then(Value::as_str).is_some_and(|v| v.ends_with("MaintainYFOV"))
            && value("bOverrideAspectRatioAxisConstraint") == Some(&Value::Bool(true))
            && value("AttachParent").is_some_and(|v| v.as_i64().is_some_and(|v| v > 0))
    })
}

/// Extracts every hero, changes its camera, checks, and packs into `out_base`. A hero laid out another way stays as the game ships it.
pub(crate) async fn make(tool: &Path, usmap: &str, paks: &Path, work: &Path, out_base: &Path) -> Result<String, String> {
    let s = |p: &Path| p.to_string_lossy().to_string();
    let [legacy, staged, json] = ["legacy", "mod", "json"].map(|d| work.join(d));
    let sink = NoOpProgressSink;
    let at = paks.to_path_buf();
    let heroes = tauri::async_runtime::spawn_blocking(move || heroes(&at)).await.map_err(|e| e.to_string())??;
    crate::xtra_builtins::usmap_ready(paks, usmap, &heroes)?;
    crate::xtra_ko::extract(paks, &legacy, heroes.clone(), false).await?;

    let mut made = Vec::new();
    for hero in &heroes {
        let read = |ext: &str| std::fs::read(legacy.join(format!("{hero}.{ext}"))).map_err(|e| format!("{hero}: {e}"));
        let Some((asset, exports)) = edit(&read("uasset")?, &read("uexp")?) else {
            log::warn!("[stretched-view] {hero} left as the game ships it: its camera is laid out another way");
            continue;
        };
        let to = staged.join(format!("{hero}.uasset"));
        std::fs::create_dir_all(to.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::write(&to, asset).and_then(|_| std::fs::write(to.with_extension("uexp"), exports)).map_err(|e| format!("{hero}: {e}"))?;
        made.push(hero);
    }
    if made.is_empty() { return Err("The game changed how its heroes store their camera".into()); }

    convert_uassets_to_json(tool, usmap, &s(&staged), &s(&json), &sink).await?;
    for hero in &made {
        if !reads_wider(&crate::xtra_builtins::read_json(&json.join(format!("{hero}.json")))?) {
            return Err("The game changed how its camera is stored, so nothing was installed".into());
        }
    }
    pack_to_iostore(tool, usmap, &s(&staged), &s(out_base), None, &sink).await?;
    let left = heroes.len() - made.len();
    Ok(if left == 0 { format!("Camera set for {} heroes", made.len()) } else { format!("Camera set for {} heroes, {left} left as the game ships them", made.len()) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_two_camera_fields_go_in_front_of_what_is_stored() {
        // field 18 (AttachParent) alone, then what follows every component
        let plain = [&[0x12, 0x03, 0x14, 0, 0, 0][..], &[0; 8]].concat();
        assert_eq!(wider(&plain).unwrap(), [&[0x08, 0x02, 0x01, 0x02, 0x07, 0x03, 0, 1, 0x14, 0, 0, 0][..], &[0; 8]].concat());
        // field 16 as well: only the first gap shrinks
        assert_eq!(wider(&[0x10, 0x02, 0x01, 0x03, 9, 8]).unwrap(), [0x08, 0x02, 0x01, 0x02, 0x05, 0x02, 0x01, 0x03, 0, 1, 9, 8]);
        // stored right after the new ones: no gap is left
        assert_eq!(wider(&[0x0B, 0x03, 7]).unwrap(), [0x08, 0x02, 0x01, 0x02, 0x00, 0x03, 0, 1, 7]);
        assert!(wider(&[0x0A, 0x03, 1]).is_none(), "the game sets it itself now");
        assert!(wider(&[0x92, 0x03, 1]).is_none(), "a zero mask is not one this edits");
        assert!(wider(&[0x12, 0x02]).is_none(), "cut short");
        assert!(wider(&[]).is_none());
    }

    /// A cooked package of two names and three exports, the camera in the middle.
    fn package(camera: &[u8]) -> (Vec<u8>, Vec<u8>) {
        let text = |s: &str| [&(s.len() as i32 + 1).to_le_bytes()[..], s.as_bytes(), &[0]].concat();
        let names: Vec<u8> = ["Mesh", CAMERA].iter().flat_map(|n| [text(n), vec![0; 4]].concat()).collect();
        let folder = text("/Game/Hero");
        let summary = 32 + folder.len() + 80 + 4 + 8 + 2 * 14 + 28;
        let table = summary + names.len();
        let total = table + 3 * 96;
        let bodies = [&[1u8, 2, 3][..], camera, &[4, 5][..]];
        let mut head = vec![0u8; 24];
        head.extend(0i32.to_le_bytes());
        head.extend((total as i32).to_le_bytes());
        head.extend(&folder);
        let at = head.len();
        head.resize(summary, 0);
        for (field, value) in [(4, 2), (8, summary), (28, 3), (32, table), (44, total), (80, 1)] {
            head[at + field..at + field + 4].copy_from_slice(&(value as i32).to_le_bytes());
        }
        let end = total + bodies.iter().map(|b| b.len()).sum::<usize>();
        let bulk = at + 80 + 4 + 8 + 28 + 20;
        head[bulk..bulk + 8].copy_from_slice(&(end as i64).to_le_bytes());
        head.extend(&names);
        let mut place = total;
        for (i, body) in bodies.iter().enumerate() {
            let mut row = vec![0u8; 96];
            row[16..20].copy_from_slice(&(i32::from(i == 1)).to_le_bytes());
            row[28..36].copy_from_slice(&(body.len() as i64).to_le_bytes());
            row[36..44].copy_from_slice(&(place as i64).to_le_bytes());
            head.extend(row);
            place += body.len();
        }
        (head, bodies.concat())
    }

    #[test]
    fn a_grown_camera_moves_only_what_comes_after_it() {
        let camera = [0x12, 0x03, 0x14, 0, 0, 0];
        let (asset, exports) = package(&camera);
        let (new_asset, new_exports) = edit(&asset, &exports).unwrap();
        // the same package built with the wider camera: the edit is exactly that and nothing else
        assert_eq!((new_asset, new_exports), package(&wider(&camera).unwrap()));

        assert!(edit(&package(&[0x0A, 0x03, 1]).0, &package(&[0x0A, 0x03, 1]).1).is_none());
        assert!(edit(&asset[..asset.len() - 1], &exports).is_none(), "a header cut short");
        assert!(edit(&asset, &exports[..4]).is_none(), "exports cut short");
        assert!(edit(&[], &[]).is_none());
    }

    #[test]
    fn a_rebuilt_hero_is_checked_by_field_name() {
        let hero = |axis: &str, on: bool| json!({ "Exports": [{ "ObjectName": CAMERA, "Data": [
            { "Name": "AspectRatioAxisConstraint", "Value": axis }, { "Name": "bOverrideAspectRatioAxisConstraint", "Value": on }, { "Name": "AttachParent", "Value": 20 }] }] });
        assert!(reads_wider(&hero("EAspectRatioAxisConstraint::AspectRatio_MaintainYFOV", true)));
        assert!(!reads_wider(&hero("EAspectRatioAxisConstraint::AspectRatio_MaintainXFOV", true)));
        assert!(!reads_wider(&hero("AspectRatio_MaintainYFOV", false)));
        assert!(!reads_wider(&json!({ "Exports": [] })), "the fields moved, so they read as something else");
    }
}
