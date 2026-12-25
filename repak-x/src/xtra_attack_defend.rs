//! The objective reads ATTACK or DEFEND on maps with an attacking team. Which maps those are comes from the game's own mode table, so a new one needs no app update.
use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value;

use crate::vfx_updater::progress::NoOpProgressSink;
use crate::vfx_updater::uasset_tool::{convert_uassets_to_json, pack_to_iostore};

pub(crate) const ID: &str = "attack-or-defend";
const MODES: &str = "Marvel/Content/Marvel/Data/DataTable/MarvelModeTargetTable";
const TEXTS: &str = "Marvel/Content/Marvel/Data/StringTable/128_CustomGame_ST";
const NAMESPACE: &str = "128_CustomGame_ST";
const ATTACK: &str = "ATTACK";
const DEFEND: &str = "DEFEND";
const PACKAGE_TAG: [u8; 4] = [0xC1, 0x83, 0x2A, 0x9E];

struct Entry {
    key: String,
    text: String,
    /// Where the text sits in the file, its length field included.
    at: std::ops::Range<usize>,
}

pub(crate) fn int(raw: &[u8], at: &mut usize) -> Option<i32> {
    let v = i32::from_le_bytes(raw.get(*at..at.checked_add(4)?)?.try_into().ok()?);
    *at += 4;
    Some(v)
}

/// An Unreal string: a positive length is one byte a character, a negative one is UTF-16, both with a closing zero.
pub(crate) fn string(raw: &[u8], at: &mut usize) -> Option<String> {
    let len = int(raw, at)?;
    let size = usize::try_from(len.unsigned_abs()).ok()?.checked_mul(if len < 0 { 2 } else { 1 })?;
    let bytes = raw.get(*at..at.checked_add(size)?)?;
    *at += size;
    let mut text = if len < 0 {
        String::from_utf16(&bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()).ok()?
    } else {
        bytes.iter().map(|&b| char::from(b)).collect()
    };
    if len != 0 && text.pop() != Some('\0') { return None; }
    Some(text)
}

/// Read from the bytes: UAssetTool does not know the number Rivals stores after each text, and loses every second key.
#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)] // the length of a constant
fn entries(raw: &[u8]) -> Result<Vec<Entry>, String> {
    let parse = || {
        let name = [&(NAMESPACE.len() as i32 + 1).to_le_bytes()[..], NAMESPACE.as_bytes(), &[0]].concat();
        let mut at = raw.get(..64.min(raw.len()))?.windows(name.len()).position(|w| w == name)? + name.len();
        let count = int(raw, &mut at)?;
        let mut out = Vec::new();
        for _ in 0..count {
            let key = string(raw, &mut at)?;
            let from = at;
            let text = string(raw, &mut at)?;
            out.push(Entry { key, text, at: from..at });
            if int(raw, &mut at)? != 0 { return None; }
        }
        (count > 0 && raw.ends_with(&PACKAGE_TAG)).then_some(out)
    };
    parse().ok_or_else(|| "The game changed how it stores its objective texts, so they stay as the game ships them".to_string())
}

fn prop<'a>(props: &'a Value, name: &str) -> Option<&'a Value> {
    props["Value"].as_array()?.iter().find(|p| p["Name"] == name)
}

/// Each side's main goal by text key, Blue defending. A mode where both teams want the same thing shares its first step (the lion dance).
fn goals(modes: &Value, texts: &[Entry]) -> Result<BTreeMap<String, &'static str>, String> {
    let known: BTreeMap<&str, &str> = texts.iter().map(|e| (e.key.as_str(), e.text.as_str())).collect();
    let text = |p: &Value| -> Option<(String, String)> {
        let key = p["Value"].as_str()?;
        let ours = p["TableId"].as_str()?.ends_with(&format!(".{NAMESPACE}"));
        Some((key.to_string(), known.get(key).filter(|_| ours)?.to_string()))
    };
    let mut out: BTreeMap<String, &'static str> = BTreeMap::new();
    for row in modes["Exports"][0]["Table"]["Data"].as_array().ok_or("The game changed its list of map objectives")? {
        let sides = prop(row, "SideTargets").and_then(|p| p["Value"].as_array()).map(Vec::as_slice).unwrap_or_default();
        let side = |name: &str| sides.iter().find(|s| prop(s, "Side").is_some_and(|p| p["Value"] == name)).and_then(|s| {
            Some((text(prop(s, "MainTarget")?)?, text(prop(s, "SubTargets")?["Value"].as_array()?.first()?)?))
        });
        let (Some((blue, blue_step)), Some((red, red_step)), 2) = (side("Blue"), side("Red"), sides.len()) else { continue };
        if blue.1 == red.1 || blue_step.1 == red_step.1 { continue; }
        for (key, label, opposite) in [(blue.0, DEFEND, "attack"), (red.0, ATTACK, "defen")] {
            // the wrong label is worse than none: the game's own key names and earlier rows have to agree
            if key.to_lowercase().contains(opposite) || out.insert(key, label).is_some_and(|before| before != label) {
                return Err("The game changed which team attacks, so the objectives stay as the game ships them".into());
            }
        }
    }
    if out.is_empty() { return Err("The game changed its list of map objectives".into()); }
    Ok(out)
}

/// The file with the goals' texts replaced and every other byte kept.
#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)] // the length of a constant
fn relabel(raw: &[u8], texts: &[Entry], goals: &BTreeMap<String, &'static str>) -> Vec<u8> {
    let (mut out, mut from) = (Vec::with_capacity(raw.len()), 0);
    for e in texts {
        let Some(label) = goals.get(&e.key) else { continue };
        out.extend_from_slice(&raw[from..e.at.start]);
        out.extend_from_slice(&(label.len() as i32 + 1).to_le_bytes());
        out.extend_from_slice(label.as_bytes());
        out.push(0);
        from = e.at.end;
    }
    out.extend_from_slice(&raw[from..]);
    out
}

/// The header holds the size of the texts and where they end: each found exactly once, or nothing is built.
fn resize(header: &mut [u8], old: usize, new: usize) -> Result<(), String> {
    let (len, tag) = (header.len(), PACKAGE_TAG.len());
    let fields = [(old - tag, new - tag), (len + old - tag, len + new - tag)].map(|(from, to)| {
        let from = (from as u64).to_le_bytes();
        let found: Vec<usize> = header.windows(8).enumerate().filter(|(_, w)| *w == from).map(|(i, _)| i).collect();
        (found, to)
    });
    for (found, to) in fields {
        let [at] = found[..] else { return Err("The game changed how it stores its objective texts, so they stay as the game ships them".into()) };
        header[at..at + 8].copy_from_slice(&(to as u64).to_le_bytes());
    }
    Ok(())
}

/// Extracts, edits, checks, and packs the objective texts into `out_base`.
pub(crate) async fn make(tool: &Path, usmap: &str, paks: &Path, work: &Path, out_base: &Path) -> Result<String, String> {
    // Only the mode table is read with mappings, the texts are not.
    crate::xtra_builtins::usmap_ready(paks, usmap, &[MODES.to_string()])?;
    let s = |p: &Path| p.to_string_lossy().to_string();
    let [legacy, tables, json, staged] = ["legacy", "tables", "json", "mod"].map(|d| work.join(d));
    let sink = NoOpProgressSink;
    crate::xtra_ko::extract(paks, &legacy, vec![MODES.to_string(), TEXTS.to_string()], false).await?;
    for ext in ["uasset", "uexp"] {
        let to = tables.join(format!("{MODES}.{ext}"));
        std::fs::create_dir_all(to.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::rename(legacy.join(format!("{MODES}.{ext}")), to).map_err(|e| format!("The map objectives could not be read: {e}"))?;
    }
    convert_uassets_to_json(tool, usmap, &s(&tables), &s(&json), &sink).await?;
    let modes = crate::xtra_builtins::read_json(&json.join(format!("{MODES}.json")))?;

    let read = |ext: &str| std::fs::read(legacy.join(format!("{TEXTS}.{ext}"))).map_err(|e| format!("The objective texts could not be read: {e}"));
    let (mut header, raw) = (read("uasset")?, read("uexp")?);
    let texts = entries(&raw)?;
    let goals = goals(&modes, &texts)?;
    let edited = relabel(&raw, &texts, &goals);
    let clean = entries(&edited)?.iter().map(|e| (e.key.as_str(), e.text.as_str()))
        .eq(texts.iter().map(|e| (e.key.as_str(), goals.get(&e.key).copied().unwrap_or(&e.text))));
    if !clean { return Err("The objective texts did not rebuild cleanly, so nothing was installed".into()); }
    resize(&mut header, raw.len(), edited.len())?;

    for (ext, bytes) in [("uasset", &header), ("uexp", &edited)] {
        let to = staged.join(format!("{TEXTS}.{ext}"));
        std::fs::create_dir_all(to.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::write(&to, bytes).map_err(|e| format!("{}: {e}", to.display()))?;
    }
    pack_to_iostore(tool, usmap, &s(&staged), &s(out_base), None, &sink).await?;
    let count = |label: &str| goals.values().filter(|l| **l == label).count();
    Ok(format!("{} attack and {} defend objectives relabeled", count(ATTACK), count(DEFEND)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fstring(text: &str) -> Vec<u8> {
        if text.is_ascii() { return [&(text.len() as i32 + 1).to_le_bytes()[..], text.as_bytes(), &[0]].concat(); }
        let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
        [(-(wide.len() as i32)).to_le_bytes().to_vec(), wide.iter().flat_map(|c| c.to_le_bytes()).collect()].concat()
    }

    fn file(rows: &[(&str, &str)], after: i32) -> Vec<u8> {
        let mut out = [&[0, 1, 0, 0, 0, 0][..], &fstring(NAMESPACE), &(rows.len() as i32).to_le_bytes()].concat();
        for (key, text) in rows { out.extend([fstring(key), fstring(text), after.to_le_bytes().to_vec()].concat()); }
        [out, b"notes".to_vec(), PACKAGE_TAG.to_vec()].concat()
    }

    const ROWS: [(&str, &str); 11] = [
        ("New_#0", "阻止"), ("New_#1", "护送"), ("New_#0_Step", "stop"), ("New_#1_Step", "go"),
        ("Dance_#0", "one"), ("Dance_#1", "two"), ("Dance_Step", "score"),
        ("Same_#0", "占领"), ("Same_#1", "占领"), ("Old_Map_Defend", "hold"), ("Old_Map_Attack", "push"),
    ];

    fn mode(sides: &[(&str, &str, &str)]) -> Value {
        let text = |name: &str, key: &str| json!({ "Name": name, "TableId": "/Game/Marvel/Data/StringTable/128_CustomGame_ST.128_CustomGame_ST", "Value": key });
        json!({ "Value": [{ "Name": "SideTargets", "Value": sides.iter().map(|(side, main, step)| json!({ "Value": [
            { "Name": "Side", "Value": side }, text("MainTarget", main), { "Name": "SubTargets", "Value": [text("0", step)] }] })).collect::<Vec<_>>() }] })
    }

    fn table(rows: &[Value]) -> Value {
        json!({ "Exports": [{ "Table": { "Data": rows } }] })
    }

    #[test]
    fn a_map_the_app_never_heard_of_is_labeled_and_shared_goals_are_not() {
        let texts = entries(&file(&ROWS, 0)).unwrap();
        let modes = table(&[
            mode(&[("Red", "New_#1", "New_#1_Step"), ("Blue", "New_#0", "New_#0_Step")]),
            mode(&[("Red", "Dance_#0", "Dance_Step"), ("Blue", "Dance_#1", "Dance_Step")]),
            mode(&[("Blue", "Same_#0", "New_#0_Step"), ("Red", "Same_#1", "New_#1_Step")]),
            mode(&[("Blue", "Gone", "New_#0_Step"), ("Red", "New_#1", "New_#1_Step")]),
            mode(&[("Red", "Dance_#0", "New_#0_Step"), ("Blue", "Dance_#1", "New_#1_Step"), ("Third", "Dance_#1", "Dance_Step")]),
        ]);
        assert_eq!(goals(&modes, &texts).unwrap(), BTreeMap::from([("New_#0".into(), DEFEND), ("New_#1".into(), ATTACK)]));
    }

    #[test]
    fn swapped_or_missing_sides_build_nothing() {
        let texts = entries(&file(&ROWS, 0)).unwrap();
        let right = mode(&[("Blue", "New_#0", "New_#0_Step"), ("Red", "New_#1", "New_#1_Step")]);
        let flipped = mode(&[("Red", "New_#0", "New_#0_Step"), ("Blue", "New_#1", "New_#1_Step")]);
        assert!(goals(&table(&[right, flipped]), &texts).is_err(), "two rows disagree");
        let named = mode(&[("Red", "Old_Map_Defend", "New_#0_Step"), ("Blue", "Old_Map_Attack", "New_#1_Step")]);
        assert!(goals(&table(&[named]), &texts).is_err(), "the game's key names disagree");
        assert!(goals(&table(&[]), &texts).is_err() && goals(&json!({}), &texts).is_err());
    }

    #[test]
    fn only_the_goals_change_and_the_header_follows() {
        let raw = file(&ROWS, 0);
        let texts = entries(&raw).unwrap();
        let edited = relabel(&raw, &texts, &BTreeMap::from([("New_#0".into(), DEFEND), ("New_#1".into(), ATTACK)]));
        let mut want = ROWS;
        (want[0].1, want[1].1) = (DEFEND, ATTACK);
        assert_eq!(edited, file(&want, 0));
        assert_eq!(relabel(&raw, &texts, &BTreeMap::new()), raw);

        let head = |size: usize| [&[9u8; 5][..], &((29 + size - 4) as u64).to_le_bytes(), &((size - 4) as u64).to_le_bytes(), &[7; 8]].concat();
        let mut header = head(raw.len());
        resize(&mut header, raw.len(), edited.len()).unwrap();
        assert_eq!(header, head(edited.len()));
        assert!(resize(&mut [0; 29], raw.len(), edited.len()).is_err());
    }

    #[test]
    fn a_changed_or_cut_file_is_refused() {
        let raw = file(&ROWS, 0);
        assert!(entries(&file(&ROWS, 1)).is_err(), "a value nobody has seen after a text");
        assert!((0..raw.len()).all(|n| entries(&raw[..n]).is_err()), "cut short anywhere");
    }
}
