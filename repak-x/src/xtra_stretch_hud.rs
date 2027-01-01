//! Rivals draws at most 2400 UI units tall: a 3200 wide canvas makes 4:3 exactly that, so no bars, and the menus are narrowed to fit.
use std::ops::Range;
use std::path::Path;

use serde_json::Value;

use crate::xtra_asset_read::{trace, Block, Declared, Pkg, Schema, Stop};
use crate::xtra_builtins::native::Game;
use crate::vfx_updater::progress::NoOpProgressSink;
use crate::vfx_updater::uasset_tool::{convert_json_to_uassets, convert_uassets_to_json, pack_to_iostore};

pub(crate) const ID: &str = "stretched-hud";
const RULE: &str = "MarvelDPIScalingRuleBP";
const ROOT: &str = "Marvel/Content/Marvel/UI/Blueprints/";

/// Widget, field, the game's value, the new value, and how many widgets of that name hold it.
type Edit = (&'static str, &'static [&'static str], f64, f64, usize);

const LEFT: &[&str] = &["LayoutData", "Offsets", "Left"];
const WIDTH: &[&str] = &["LayoutData", "Offsets", "Right"];
const HEIGHT: &[&str] = &["LayoutData", "Offsets", "Bottom"];
const ALIGN: &[&str] = &["LayoutData", "Alignment", "Alignment", "X"];
const PAD_LEFT: &[&str] = &["Padding", "Left"];
const PAD_RIGHT: &[&str] = &["Padding", "Right"];
const BOX_WIDTH: &[&str] = &["WidthOverride"];

const PACKAGES: &[(&str, &[Edit])] = &[
    (RULE, &[("Default__MarvelDPIScalingRuleBP_C", &["StandardSize", "StandardSize", "X"], 3840.0, 3200.0, 1)]),
    ("SelectHero/Corona/WBP_SelectHero_HeroCorona", &[
        ("CanvasPanelSlot_1", LEFT, 1746.0, 1534.0, 1),
        ("CanvasPanelSlot_2", LEFT, 1746.0, 1534.0, 1),
        ("CanvasPanelSlot_3", LEFT, 1854.0, 1642.0, 1),
        ("CanvasPanelSlot_4", ALIGN, 0.5, 0.55, 1),
        ("CanvasPanelSlot_5", LEFT, 1854.0, 1642.0, 1),
    ]),
    ("Career/Career_V2/WBP_Career_GameRecord", &[
        ("CanvasPanelSlot_1", WIDTH, 3200.0, 2976.0, 1),
        ("CanvasPanelSlot_1", HEIGHT, 1520.0, 1916.0, 1),
        ("CanvasPanelSlot_1", ALIGN, 0.5, 0.4625, 1),
        ("OverlaySlot_3", PAD_RIGHT, 120.0, 516.0, 1),
    ]),
    ("Career/Career_V2/WBP_Career_GameRecord_Item", &[
        ("OverlaySlot_12", PAD_LEFT, 1780.0, 1640.0, 1),
        ("OverlaySlot_3", PAD_LEFT, 2300.0, 2076.0, 1),
        ("SizeBox_GameMode", BOX_WIDTH, 560.0, 440.0, 1),
        ("WBP_ComList_Lvx", &["Size", "Size", "X"], 3200.0, 2976.0, 1),
    ]),
    ("Common/Common_Tab/WBP_Lobby_NavigationBar_Lv1", &[("OverlaySlot_4", PAD_LEFT, 120.0, -75.0, 1)]),
    ("Setting/WBP_Setting_Panel_R", &[("CanvasPanelSlot_2", WIDTH, 3520.0, 3200.0, 1)]),
    ("Setting/WBP_Setting_Window", &[("SizeBox_Right", BOX_WIDTH, 1280.0, 960.0, 1)]),
    ("Settlement/WBP_Settlement_EntrySlot", &[("OverlaySlot_20", PAD_LEFT, -224.0, 320.0, 1)]),
    ("Settlement/V2/WBP_Settlement_Standard_DataEntry", &[
        ("OverlaySlot_2", PAD_LEFT, 702.0, 690.0, 1),
        ("OverlaySlot_3", PAD_LEFT, 970.0, 946.0, 1),
        ("OverlaySlot_4", PAD_LEFT, 1220.0, 1180.0, 1),
        ("OverlaySlot_5", PAD_LEFT, 1478.0, 1390.0, 1),
        ("SizeBox_Player", BOX_WIDTH, 400.0, 320.0, 1),
        ("SizeBox_Player", &["MaxDesiredWidth"], 400.0, 320.0, 1),
    ]),
    ("Settlement/V2/WBP_Settlement_Standard_EntryList", &[
        ("CanvasPanelSlot_1", WIDTH, 3200.0, 3000.0, 1),
        ("CanvasPanelSlot_1", ALIGN, 0.5, 0.46875, 1),
        ("OverlaySlot_12", PAD_LEFT, 702.0, 690.0, 2),
        ("OverlaySlot_13", PAD_LEFT, 970.0, 946.0, 2),
        ("OverlaySlot_14", PAD_LEFT, 1220.0, 1180.0, 2),
        ("OverlaySlot_15", PAD_LEFT, 1478.0, 1390.0, 2),
        ("OverlaySlot_8", PAD_LEFT, 1910.0, 1810.0, 2),
    ]),
    ("Settlement/V2/WBP_Settlement_Standard_EntrySlot", &[
        ("CanvasPanelSlot_0", WIDTH, 3200.0, 3000.0, 1),
        ("OverlaySlot_1", PAD_LEFT, 1914.0, 1814.0, 1),
        ("OverlaySlot_12", PAD_RIGHT, 2708.0, 2508.0, 1),
    ]),
];

pub(crate) fn inputs() -> Vec<String> {
    PACKAGES.iter().map(|(package, _)| format!("{ROOT}{package}")).collect()
}

fn field<'a>(data: &'a mut Value, path: &[&str]) -> Option<&'a mut Value> {
    path.iter().try_fold(data, |at, name| match at {
        Value::Array(list) => list.iter_mut().find(|p| p["Name"] == *name)?.get_mut("Value"),
        other => other.get_mut(*name),
    })
}

/// All of a package's edits, or an error when the game no longer holds one of the values they start from.
fn edit(doc: &mut Value, edits: &[Edit]) -> Result<(), String> {
    for &(object, path, from, to, count) in edits {
        let mut done = 0;
        for export in doc["Exports"].as_array_mut().into_iter().flatten().filter(|e| e["ObjectName"] == object) {
            if let Some(value) = field(&mut export["Data"], path).filter(|v| v.as_f64() == Some(from)) {
                *value = to.into();
                done += 1;
            }
        }
        if done != count {
            return Err(misfit(object, path, done, count));
        }
    }
    Ok(())
}

/// Where the value at an edit's path is. None: not there, or saved as zero.
fn place(blocks: &[Block], path: &[&str]) -> Option<Range<usize>> {
    let (mut block, mut path) = (blocks.first()?, path);
    loop {
        let (name, rest) = path.split_first()?;
        let item = block.items.iter().find(|i| *i.name == **name && !i.zero)?;
        if rest.is_empty() {
            return Some(item.at.clone());
        }
        let Some(inside) = blocks.iter().find(|b| item.even && b.header.start == item.at.start) else {
            // a vector is its two numbers alone, and the path repeats its name as UAssetTool's JSON does
            return (*rest == [*name, "X"]).then(|| item.at.start..item.at.start + item.at.len() / 2);
        };
        (block, path) = (inside, rest);
    }
}

fn number(b: &[u8]) -> Option<f64> {
    b.try_into().map(|b| f64::from(f32::from_le_bytes(b))).or_else(|_| b.try_into().map(f64::from_le_bytes)).ok()
}

/// `edit` on the package itself. The inner error is the same misfit, the outer one leaves it to UAssetTool: also a value that could not be reached.
#[allow(clippy::cast_possible_truncation)] // the file stores some of these numbers as f32
fn edit_here(bytes: &[u8], pkg: &Pkg, schema: &Schema, edits: &[Edit]) -> Result<Result<Vec<u8>, String>, String> {
    if pkg.tagged() {
        return Err(format!("{} names its own properties", pkg.name));
    }
    let mut more = Declared::default();
    more.add(pkg, schema);
    let mut out = bytes.to_vec();
    for &(object, path, from, to, count) in edits {
        let (mut done, mut unread) = (0, None);
        for (i, e) in pkg.exports.iter().enumerate().filter(|(_, e)| e.name == object) {
            let blocks = match trace(pkg, i, schema, &more) {
                (_, Ok(read), blocks) if !read.disputed => blocks,
                (_, Err(Stop::Raw(why)), _) => {
                    unread = Some(why);
                    continue;
                }
                (_, Err(Stop::Unsure(why)), _) => return Err(format!("{object}: {why}")),
                _ => return Err(format!("{object} is read another way by UAssetTool")),
            };
            let Some((at, held)) = place(&blocks, path).and_then(|at| Some((at.clone(), number(&e.data[at])?))) else {
                unread = Some("it is not stored there".into());
                continue;
            };
            if held != from {
                continue;
            }
            let start = e.data.as_ptr() as usize - bytes.as_ptr() as usize + at.start;
            let new = if at.len() == 4 { (to as f32).to_le_bytes().to_vec() } else { to.to_le_bytes().to_vec() };
            out[start..start + at.len()].copy_from_slice(&new);
            done += 1;
        }
        if done != count {
            let what = misfit(object, path, done, count);
            // one not reached may be a fault of the reader: only a value that was read is the game's change
            return unread.map_or(Ok(Err(what.clone())), |why| Err(format!("{what}, {why}")));
        }
    }
    if !only_edits(bytes, &out, edits) {
        return Err(format!("{} changed in more than its edits", pkg.name));
    }
    Ok(Ok(out))
}

fn misfit(object: &str, path: &[&str], done: usize, count: usize) -> String {
    format!("{object} {}: {done} of {count} values match", path.join("."))
}

/// A package that did not fit: older mappings can be why, then wait for them. Without its scale rule there is no mod.
fn left_alone(paks: &Path, usmap: &str, package: &str, why: &str) -> Result<(), String> {
    crate::xtra_builtins::usmap_ready(paks, usmap, &inputs())?;
    if package == RULE { return Err(format!("The game changed how it scales the HUD ({why})")); }
    log::warn!("[stretched-hud] {package} left as the game ships it: {why}");
    Ok(())
}

fn summary(made: usize) -> String {
    let menus = PACKAGES.len() - 1;
    let left = PACKAGES.len() - made;
    if left == 0 { format!("HUD scale and {menus} menus fitted") } else { format!("HUD scale fitted, {left} of {menus} menus left as the game ships them") }
}

/// `make` without UAssetTool. The inner error is final, the outer one leaves it to UAssetTool.
pub(crate) fn make_here(paks: &Path, usmap: &str, out_base: &Path) -> Result<Result<String, String>, String> {
    let game = Game::open(paks, usmap)?;
    let files = PACKAGES.iter().map(|(package, _)| game.package(&format!("{ROOT}{package}"))).collect::<Result<Vec<_>, _>>()?;
    let packages = files.iter().flatten().map(|b| Pkg::read(b).ok_or("a package of no known shape")).collect::<Result<Vec<_>, _>>()?;
    let layouts = game.layouts(&packages)?;
    let mut packages = packages.iter();
    let mut made = Vec::new();
    for ((package, edits), bytes) in PACKAGES.iter().zip(&files) {
        let done = match bytes.as_deref().zip(bytes.as_ref().and_then(|_| packages.next())) {
            Some((bytes, pkg)) => edit_here(bytes, pkg, &layouts.schema, edits)?,
            None => Err("the game does not have it".to_string()),
        };
        match done {
            Ok(new) => made.push((format!("{ROOT}{package}.uasset"), new)),
            Err(why) => if let Err(e) = left_alone(paks, usmap, package, &why) { return Ok(Err(e)) },
        }
    }
    game.pack(&made, out_base)?;
    Ok(Ok(summary(made.len())))
}

/// Only the edited numbers may differ: proof on bytes, so mappings older than the game cannot spoil a build unnoticed.
#[allow(clippy::cast_possible_truncation)] // the file stores some of these numbers as f32
fn only_edits(old: &[u8], new: &[u8], edits: &[Edit]) -> bool {
    let width = |old: &[u8], new: &[u8], (from, to): (f64, f64)| {
        if old.starts_with(&from.to_le_bytes()) && new.starts_with(&to.to_le_bytes()) { return Some(8); }
        (old.starts_with(&(from as f32).to_le_bytes()) && new.starts_with(&(to as f32).to_le_bytes())).then_some(4)
    };
    let mut left: Vec<(f64, f64)> = edits.iter().flat_map(|e| std::iter::repeat_n((e.2, e.3), e.4)).collect();
    let mut at = 0;
    while let Some(step) = old.get(at..).and_then(|rest| rest.iter().zip(&new[at.min(new.len())..]).position(|(a, b)| a != b)) {
        let differs = at + step;
        let found = (at.max(differs.saturating_sub(7))..=differs).find_map(|start| {
            left.iter().enumerate().find_map(|(i, &edit)| Some((i, start + width(&old[start..], &new[start..], edit)?)))
        });
        let Some((i, end)) = found else { return false };
        left.swap_remove(i);
        at = end;
    }
    old.len() == new.len() && left.is_empty()
}

/// Extracts, edits, checks, and packs the HUD into `out_base`. A menu the game changed stays as the game ships it.
pub(crate) async fn make(tool: &Path, usmap: &str, paks: &Path, work: &Path, out_base: &Path) -> Result<String, String> {
    let s = |p: &Path| p.to_string_lossy().to_string();
    let [legacy, json, edited, rebuilt, staged] = ["legacy", "json", "edited", "rt", "mod"].map(|d| work.join(d));
    let sink = NoOpProgressSink;
    // Without their dependencies: every edited field is the engine's own, and those are 1,400 more files.
    crate::xtra_ko::extract(paks, &legacy, inputs(), false).await?;
    convert_uassets_to_json(tool, usmap, &s(&legacy), &s(&json), &sink).await?;

    let mut made = Vec::new();
    for (package, edits) in PACKAGES {
        let rel = format!("{ROOT}{package}");
        let file = json.join(format!("{rel}.json"));
        match crate::xtra_builtins::read_json(&file).and_then(|mut doc| edit(&mut doc, edits).map(|_| doc)) {
            Ok(doc) => {
                crate::xtra_builtins::write_json(&edited.join(format!("{rel}.json")), &doc)?;
                made.push((rel, *edits));
            }
            Err(e) => left_alone(paks, usmap, package, &e)?,
        }
    }

    convert_json_to_uassets(tool, usmap, &s(&edited), &s(&rebuilt), &sink).await?;
    for (rel, edits) in &made {
        let from = |dir: &Path, ext: &str| dir.join(format!("{rel}.{ext}"));
        let read = |dir: &Path| std::fs::read(from(dir, "uexp")).map_err(|e| format!("{rel}: {e}"));
        if !only_edits(&read(&legacy)?, &read(&rebuilt)?, edits) {
            crate::xtra_builtins::usmap_ready(paks, usmap, &inputs())?;
            return Err(format!("{} did not rebuild cleanly, so nothing was installed", rel.rsplit('/').next().unwrap_or(rel)));
        }
        // The values keep their size, so the game's own header still fits.
        let to = from(&staged, "uasset");
        std::fs::create_dir_all(to.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::copy(from(&legacy, "uasset"), &to).map_err(|e| format!("{rel}: {e}"))?;
        std::fs::copy(from(&rebuilt, "uexp"), from(&staged, "uexp")).map_err(|e| format!("{rel}: {e}"))?;
    }
    pack_to_iostore(tool, usmap, &s(&staged), &s(out_base), None, &sink).await?;
    Ok(summary(made.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn slot(name: &str, left: f64) -> Value {
        json!({ "ObjectName": name, "Data": [{ "Name": "Padding", "Value": [{ "Name": "Left", "Value": left }] }] })
    }

    #[test]
    fn edits_only_the_values_the_game_still_holds() {
        let edits: &[Edit] = &[("Slot", PAD_LEFT, 702.0, 690.0, 2)];
        let mut doc = json!({ "Exports": [slot("Slot", 702.0), slot("Slot", 5.0), slot("Slot", 702.0), slot("Other", 702.0)] });
        edit(&mut doc, edits).unwrap();
        let want = json!({ "Exports": [slot("Slot", 690.0), slot("Slot", 5.0), slot("Slot", 690.0), slot("Other", 702.0)] });
        assert_eq!(doc, want);
        assert!(edit(&mut doc, edits).is_err(), "a changed layout is left alone");
        assert!(edit(&mut json!({ "Exports": [] }), edits).is_err());

        let mut rule = json!({ "Exports": [{ "ObjectName": "Default__MarvelDPIScalingRuleBP_C", "Data": [
            { "Name": "StandardSize", "Value": [{ "Name": "StandardSize", "Value": { "X": 3840.0, "Y": 2160.0 } }] }] }] });
        edit(&mut rule, PACKAGES[0].1).unwrap();
        assert_eq!(rule["Exports"][0]["Data"][0]["Value"][0]["Value"], json!({ "X": 3200.0, "Y": 2160.0 }));
    }

    /// Two slots and a rule: a widget's offsets are single numbers, its alignment and the rule's size are doubles.
    fn menu(left: f32, align: f64, width: f64) -> Vec<u8> {
        use crate::xtra_zen::header;
        let floats = |all: &[f32]| all.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>();
        let two = |x: f64| [x.to_le_bytes(), 0.5f64.to_le_bytes()].concat();
        let mut m = crate::xtra_asset_answers::tests::Made::new("/Game/Menu");
        for (name, left, align) in [("Slot", left, align), ("Slot_Other", 702.0, 0.5)] {
            let layout = [header(&[(0, false), (1, false)], 2), header(&[(0, false), (2, false)], 3), floats(&[left, 702.0]), two(align)].concat();
            m.add(name, "Actor", None, [header(&[(1, false)], 3), layout, vec![0; 4]].concat());
        }
        m.add("Rule", "Actor", None, [header(&[(0, true), (2, false)], 3), two(width), vec![0; 4]].concat());
        m.write()
    }

    #[test]
    fn a_package_is_edited_only_where_the_game_still_holds_the_values() {
        let layouts = crate::xtra_update_types::tests::built(&[
            ("Actor", &[("WidthOverride", "Float"), ("LayoutData", "Struct<Layout>"), ("StandardSize", "Struct<Vector2D>")]),
            ("Layout", &[("Offsets", "Struct<Sides>"), ("Alignment", "Struct<Vector2D>")]),
            ("Sides", &[("Left", "Float"), ("Top", "Float"), ("Right", "Float")]),
        ], &[]);
        let edits: &[Edit] = &[("Slot", LEFT, 702.0, 690.0, 1), ("Slot", ALIGN, 0.5, 0.55, 1), ("Rule", &["StandardSize", "StandardSize", "X"], 3840.0, 3200.0, 1)];
        let done = |bytes: &[u8], edits| edit_here(bytes, &Pkg::read(bytes).unwrap(), &layouts.schema, edits).unwrap();
        let game = menu(702.0, 0.5, 3840.0);
        assert_eq!(done(&game, edits), Ok(menu(690.0, 0.55, 3200.0)));
        assert_eq!(done(&menu(5.0, 0.5, 3840.0), edits), Err("Slot LayoutData.Offsets.Left: 0 of 1 values match".into()));
        assert!(done(&game, &[("Gone", LEFT, 702.0, 690.0, 1)]).is_err());
        let asked = |edits, layouts: &crate::xtra_update_types::Layouts| edit_here(&game, &Pkg::read(&game).unwrap(), &layouts.schema, edits);
        assert!(asked(&[("Rule", BOX_WIDTH, 0.0, 690.0, 1)], &layouts).is_err(), "one saved as zero has no bytes to read");
        assert!(asked(&[("Slot", PAD_LEFT, 702.0, 690.0, 1)], &layouts).is_err(), "a value that is nowhere in it");
        let short = crate::xtra_update_types::tests::built(&[("Actor", &[("WidthOverride", "Float")])], &[]);
        assert!(asked(edits, &short).is_err(), "an object the layouts do not read");
    }

    #[test]
    fn a_rebuilt_file_may_differ_only_in_the_edited_numbers() {
        let file = |single: f32, double: f64, tail: u8| [&[7u8, 7][..], &single.to_le_bytes(), &double.to_le_bytes(), &[tail]].concat();
        let edits: &[Edit] = &[("A", LEFT, 702.0, 690.0, 1), ("B", ALIGN, 0.5, 0.55, 1)];
        let old = file(702.0, 0.5, 1);
        assert!(only_edits(&old, &file(690.0, 0.55, 1), edits));
        assert!(!only_edits(&old, &file(690.0, 0.55, 2), edits), "another byte changed");
        assert!(!only_edits(&old, &file(690.0, 0.5, 1), edits), "an edit is missing");
        assert!(!only_edits(&old, &file(691.0, 0.55, 1), edits), "a wrong value");
        let narrow = [&file(690.0, 0.0, 1)[..6], &0.55f32.to_le_bytes(), &0f32.to_le_bytes(), &[1]].concat();
        assert!(!only_edits(&old, &narrow, edits), "a number that changed width");
        assert!(!only_edits(&old, &[file(690.0, 0.55, 1), vec![0]].concat(), edits), "a longer file");
    }
}
