//! The objective reads ATTACK or DEFEND on maps with an attacking team. Which maps those are comes from the game's own mode table, so a new one needs no app update.
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use serde_json::{json, Value};

use crate::vfx_updater::progress::NoOpProgressSink;
use crate::vfx_updater::uasset_tool::{convert_uassets_to_json, pack_to_iostore};
use crate::xtra_asset_read::{marked, Block, Declared, Item, Mark, Pkg};
use crate::xtra_iostore_read::{aes_key, Index};
use crate::xtra_update_types::Layouts;
use crate::xtra_zen::Package;

pub(crate) const ID: &str = "attack-or-defend";
pub(crate) const MODES: &str = "Marvel/Content/Marvel/Data/DataTable/MarvelModeTargetTable";
const TEXTS: &str = "Marvel/Content/Marvel/Data/StringTable/128_CustomGame_ST";
const NAMESPACE: &str = "128_CustomGame_ST";
const ATTACK: &str = "ATTACK";
const DEFEND: &str = "DEFEND";
const SWAPPED: &str = "The game changed which team attacks, so the objectives stay as the game ships them";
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

/// The entries of one of a row's or side's lists.
fn list<'a>(props: &'a Value, name: &str) -> &'a [Value] {
    prop(props, name).and_then(|p| p["Value"].as_array()).map(Vec::as_slice).unwrap_or_default()
}

/// What each text a team reads becomes, by its key.
#[derive(Debug, PartialEq)]
struct Goals {
    labels: BTreeMap<String, &'static str>,
    /// modes whose teams want different things while the table does not tell which one attacks
    unsure: usize,
}

/// One team's goal, its steps, and what is announced on the way, each its key and text.
struct Team {
    main: Option<(String, String)>,
    steps: Vec<(String, String)>,
    news: Vec<(String, String)>,
}

/// Each team's goal and steps by text key, Blue defending. A mode where both teams want the same thing shares its first step (the lion dance).
fn goals(modes: &Value, texts: &[Entry]) -> Result<Goals, String> {
    let known: BTreeMap<&str, &str> = texts.iter().map(|e| (e.key.as_str(), e.text.as_str())).collect();
    let text = |p: &Value| -> Option<(String, String)> {
        let key = p["Value"].as_str()?;
        let ours = p["TableId"].as_str()?.ends_with(&format!(".{NAMESPACE}"));
        Some((key.to_string(), known.get(key).filter(|_| ours)?.to_string()))
    };
    let mut out = Goals { labels: BTreeMap::new(), unsure: 0 };
    let mut uses = Vec::new();
    for row in modes["Exports"][0]["Table"]["Data"].as_array().ok_or("The game changed its list of map objectives")? {
        let sides = list(row, "SideTargets");
        let side = |name: &str| sides.iter().find(|s| prop(s, "Side").is_some_and(|p| p["Value"] == name));
        let team = |side: &Value| Team {
            main: prop(side, "MainTarget").and_then(text),
            steps: list(side, "SubTargets").iter().filter_map(text).collect(),
            news: list(side, "MiddleTargets").iter().filter_map(|m| text(prop(m, "MiddleTargetText")?)).collect(),
        };
        for s in sides {
            let label = match prop(s, "Side").and_then(|p| p["Value"].as_str()) { Some("Blue") => DEFEND, Some("Red") => ATTACK, _ => "" };
            let Team { main, steps, news } = team(s);
            uses.extend(main.into_iter().chain(steps).chain(news).map(|(key, _)| (key, label)));
        }
        let (Some(blue), Some(red), 2) = (side("Blue"), side("Red"), sides.len()) else { continue };
        let goal = |side| prop(side, "MainTarget").map(|p| (&p["TableId"], &p["Value"]));
        let same = goal(blue) == goal(red);
        let (blue, red) = (team(blue), team(red));
        if same || matches!((&blue.main, &red.main), (Some(b), Some(r)) if b.1 == r.1) { continue; }
        let (Some(_), Some(_), Some(blue_step), Some(red_step)) = (&blue.main, &red.main, blue.steps.first(), red.steps.first()) else {
            out.unsure += 1;
            continue;
        };
        if blue_step.1 == red_step.1 { continue; }
        for (own, other, label, opposite) in [(&blue, &red, DEFEND, "attack"), (&red, &blue, ATTACK, "defen")] {
            let shared = |text: &str| other.main.iter().chain(&other.steps).chain(&other.news).any(|(_, t)| t == text);
            // other news tells how far the match is, not what to do
            let news = own.news.iter().filter(|(_, t)| own.steps.iter().any(|(_, step)| step == t));
            for (key, _) in own.main.iter().chain(&own.steps).chain(news).filter(|(_, t)| !shared(t)) {
                if key.to_lowercase().contains(opposite) { return Err(SWAPPED.into()); }
                out.labels.insert(key.clone(), label);
            }
        }
    }
    if out.labels.is_empty() { return Err("The game changed its list of map objectives".into()); }
    // the wrong label is worse than none: every team that reads a labeled text has to be the one it is for
    if uses.iter().any(|(key, label)| out.labels.get(key).is_some_and(|l| l != label)) { return Err(SWAPPED.into()); }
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

/// The texts file with its goals relabeled and read back, and the summary of the build.
fn labeled(modes: &Value, raw: &[u8]) -> Result<(Vec<u8>, String), String> {
    let texts = entries(raw)?;
    let Goals { labels: goals, unsure } = goals(modes, &texts)?;
    let edited = relabel(raw, &texts, &goals);
    let clean = entries(&edited)?.iter().map(|e| (e.key.as_str(), e.text.as_str()))
        .eq(texts.iter().map(|e| (e.key.as_str(), goals.get(&e.key).copied().unwrap_or(&e.text))));
    if !clean { return Err("The objective texts did not rebuild cleanly, so nothing was installed".into()); }
    let count = |label: &str| goals.values().filter(|l| **l == label).count();
    let left = match unsure { 0 => String::new(), 1 => ", 1 mode left as the game ships it".into(), n => format!(", {n} modes left as the game ships them") };
    Ok((edited, format!("{} attack and {} defend objectives relabeled{left}", count(ATTACK), count(DEFEND))))
}

/// The mode table's sides, read from the game's own package in the shape `goals` reads.
struct Sides<'a> {
    b: &'a [u8],
    pkg: &'a Pkg<'a>,
    layouts: &'a Layouts,
    runs: HashMap<usize, &'a Block>,
}

impl Sides<'_> {
    /// The text at `at`, which moves past it. Null for one that names no string table.
    fn text(&self, at: &mut usize) -> Result<Value, String> {
        const CUT: &str = "a text cut short";
        const BLANK: u8 = 255;
        const PLAIN: u8 = 0;
        const FROM_TABLE: u8 = 11;
        let kind = *self.b.get(*at + 4).ok_or(CUT)?;
        *at += 5;
        let plain = match kind {
            BLANK => usize::from(int(self.b, at).ok_or(CUT)? == 1),
            PLAIN => 3,
            FROM_TABLE => {
                let (name, number) = (int(self.b, at).ok_or(CUT)?, int(self.b, at).ok_or(CUT)?);
                let table = usize::try_from(name).ok().and_then(|n| self.pkg.names.get(n)).filter(|_| number == 0).ok_or("a text whose table has no plain name")?;
                return Ok(json!({ "TableId": table, "Value": string(self.b, at).ok_or(CUT)? }));
            }
            _ => return Err("a text of another kind".into()),
        };
        for _ in 0..plain { string(self.b, at).ok_or(CUT)?; }
        Ok(Value::Null)
    }

    /// The side a target is for by its name, or its number when it is neither team's.
    fn team(&self, item: &Item) -> Result<Value, String> {
        let kind = item.of.as_ref().and_then(|of| self.layouts.flat(of).remove(&u32::try_from(item.index).ok()?)).map(|f| f.1);
        let of = kind.as_deref().and_then(|k| k.strip_prefix("Enum<")?.split([',', '>']).next()).ok_or("a side that is no enum")?;
        let value = if item.zero { 0 } else if let [v] = self.b[item.at.clone()] { u64::from(v) } else { return Err("a side of another size".into()) };
        let [blue, red] = ["Blue", "Red"].map(|side| self.layouts.number(of, side));
        if blue.is_none() || red.is_none() { return Err("the mappings do not name both sides".into()); }
        Ok(if blue == Some(value) { "Blue".into() } else if red == Some(value) { "Red".into() } else { value.into() })
    }

    /// Each struct of a list, as `read` tells it.
    fn structs(&self, list: &Item, read: impl Fn(&Block) -> Result<Value, String>) -> Result<Value, String> {
        let (mut at, mut out) = (list.at.start, Vec::new());
        for _ in 0..int(self.b, &mut at).ok_or("a list cut short")? {
            let run = self.runs.get(&at).ok_or("a list entry that is not where it should be")?;
            out.push(json!({ "Value": read(run)? }));
            at = run.items.iter().map(|i| i.at.end).fold(run.header.end, usize::max);
        }
        if at != list.at.end { return Err("a list that does not end where it should".into()); }
        Ok(json!({ "Value": out }))
    }

    /// The properties `goals` reads of a side or an announcement.
    fn props(&self, run: &Block) -> Result<Value, String> {
        let mut out = Vec::new();
        for item in &run.items {
            let value = match &*item.name {
                "Side" => json!({ "Value": self.team(item)? }),
                "MainTarget" | "MiddleTargetText" if !item.zero => self.text(&mut item.at.start.clone())?,
                "SubTargets" if !item.zero => {
                    let mut at = item.at.start;
                    let steps = (0..int(self.b, &mut at).ok_or("a list cut short")?).map(|_| self.text(&mut at)).collect::<Result<Vec<_>, _>>()?;
                    if at != item.at.end { return Err("a list that does not end where it should".into()); }
                    json!({ "Value": steps })
                }
                "MiddleTargets" if !item.zero => self.structs(item, |run| self.props(run))?,
                _ => continue,
            };
            if let Value::Object(mut told) = value {
                told.insert("Name".into(), json!(&*item.name));
                out.push(told);
            }
        }
        Ok(json!(out))
    }

    /// The side targets of one row.
    fn row(&self, at: usize) -> Result<Value, String> {
        let row = self.runs.get(&at).ok_or("a row that is not where it should be")?;
        let Some(list) = row.items.iter().find(|i| &*i.name == "SideTargets" && !i.zero) else { return Ok(json!({ "Value": [] })) };
        let mut sides = self.structs(list, |run| self.props(run))?;
        sides["Name"] = json!("SideTargets");
        Ok(json!({ "Value": [sides] }))
    }
}

/// The mode table as `goals` reads it.
fn modes_of(pkg: &Pkg, layouts: &Layouts) -> Result<Value, String> {
    let [table] = &pkg.exports[..] else { return Err("the mode table is not alone in its package".into()) };
    if pkg.tagged() { return Err("a mode table that names its own properties".into()); }
    let (read, blocks, marks) = marked(pkg, 0, &layouts.schema, &Declared::default()).map_err(|e| format!("the mode table: {e:?}"))?;
    if read.disputed || read.after != 0 { return Err("a mode table of another kind".into()); }
    let sides = Sides { b: table.data, pkg, layouts, runs: blocks.iter().map(|b| (b.header.start, b)).collect() };
    // a row is its name, then its properties
    let rows = marks.iter().filter(|(m, _)| *m == Mark::Row).map(|(_, at)| sides.row(at.start + 8)).collect::<Result<Vec<_>, _>>()?;
    Ok(json!({ "Exports": [{ "Table": { "Data": rows } }] }))
}

/// The texts' package with the goals relabeled, every other byte the game's.
fn relabeled(modes: &Value, texts: &[u8]) -> Result<(Vec<u8>, String), String> {
    let mut package = Package::read(texts)?;
    let [export] = &mut package.exports[..] else { return Err("the objective texts are not alone in their package".into()) };
    let (edited, summary) = labeled(modes, &[&export.data[..], &package.tail].concat())?;
    export.data = edited.strip_suffix(&package.tail[..]).ok_or("the objective texts lost their end")?.to_vec();
    Ok((package.write()?, summary))
}

/// `make` without UAssetTool.
pub(crate) fn make_here(paks: &Path, usmap: &str, out_base: &Path) -> Result<String, String> {
    let key = aes_key();
    let game = Index::stock(paks, &key)?;
    let package = |rel: &str| game.package(&crate::xtra_ko::game_path(rel), &key).ok_or_else(|| format!("{rel} could not be read from the game"));
    let (modes, texts) = (package(MODES)?, package(TEXTS)?);
    let pkg = Pkg::read(&modes).ok_or("a mode table of no known shape")?;
    let layouts = Layouts::of(Path::new(usmap), &crate::xtra_native_route::natives(paks, &key)?, std::slice::from_ref(&pkg))?;
    let (new, summary) = relabeled(&modes_of(&pkg, &layouts)?, &texts)?;
    crate::xtra_container_write::pack_as_game(&game, &key, &[(format!("{TEXTS}.uasset"), new)], out_base)?;
    Ok(summary)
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
    let (edited, summary) = labeled(&modes, &raw)?;
    resize(&mut header, raw.len(), edited.len())?;

    for (ext, bytes) in [("uasset", &header), ("uexp", &edited)] {
        let to = staged.join(format!("{TEXTS}.{ext}"));
        std::fs::create_dir_all(to.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::write(&to, bytes).map_err(|e| format!("{}: {e}", to.display()))?;
    }
    pack_to_iostore(tool, usmap, &s(&staged), &s(out_base), None, &sink).await?;
    Ok(summary)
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

    /// The game's Hall of Djalia: each team's goal, steps, and announcements, the last of them the same news for both.
    const DJALIA: [(&str, &str); 14] = [
        ("Dj_#0_Main", "阻止神像归位"), ("Dj_#0_Sub_#0", "阻止神像获救"), ("Dj_#0_Sub_#1", "阻止神像获救"), ("Dj_#0_Sub_#2", "阻止神像抵达静思室"),
        ("Dj_#0_Mid_#0", "阻止神像获救"), ("Dj_#0_Mid_#1", "阻止神像抵达静思室"), ("Dj_#0_Mid_#2", "已抵达大厅"),
        ("Dj_#1_Main", "帮助神像归位"), ("Dj_#1_Sub_#0", "解救神像"), ("Dj_#1_Sub_#1", "解救神像"), ("Dj_#1_Sub_#2", "护送神像抵达静思室"),
        ("Dj_#1_Mid_#0", "解救神像"), ("Dj_#1_Mid_#1", "护送神像抵达静思室"), ("Dj_#1_Mid_#2", "已抵达大厅前"),
    ];
    const DJALIA_SIDES: [Side; 2] = [
        ("Blue", "Dj_#0_Main", &["Dj_#0_Sub_#0", "Dj_#0_Sub_#1", "Dj_#0_Sub_#2"], &["Dj_#0_Mid_#0", "Dj_#0_Mid_#1", "Dj_#0_Mid_#2"]),
        ("Red", "Dj_#1_Main", &["Dj_#1_Sub_#0", "Dj_#1_Sub_#1", "Dj_#1_Sub_#2"], &["Dj_#1_Mid_#0", "Dj_#1_Mid_#1", "Dj_#1_Mid_#2"]),
    ];
    type Side = (&'static str, &'static str, &'static [&'static str], &'static [&'static str]);

    /// A row with every step and announcement. An empty key is a blank text.
    fn full(sides: &[Side]) -> Value {
        let text = |name: &str, key: &str| if key.is_empty() { json!({ "Name": name, "TableId": null, "Value": null }) } else {
            json!({ "Name": name, "TableId": "/Game/Marvel/Data/StringTable/128_CustomGame_ST.128_CustomGame_ST", "Value": key })
        };
        json!({ "Value": [{ "Name": "SideTargets", "Value": sides.iter().map(|(side, main, steps, news)| json!({ "Value": [
            { "Name": "Side", "Value": side }, text("MainTarget", main),
            { "Name": "SubTargets", "Value": steps.iter().map(|k| text("0", k)).collect::<Vec<_>>() },
            { "Name": "MiddleTargets", "Value": news.iter().map(|k| json!({ "Value": [text("MiddleTargetText", k), { "Name": "MiddleTargetTime", "Value": 3.0 }] })).collect::<Vec<_>>() },
        ] })).collect::<Vec<_>>() }] })
    }

    fn djalia_goals() -> BTreeMap<String, &'static str> {
        DJALIA.iter().filter(|(k, _)| !k.ends_with("Mid_#2")).map(|(k, _)| (k.to_string(), if k.starts_with("Dj_#0") { DEFEND } else { ATTACK })).collect()
    }

    #[test]
    fn every_step_and_its_announcement_is_labeled_and_shared_news_is_not() {
        let texts = entries(&file(&DJALIA, 0)).unwrap();
        assert_eq!(goals(&table(&[full(&DJALIA_SIDES)]), &texts).unwrap(), Goals { labels: djalia_goals(), unsure: 0 });
    }

    #[test]
    fn a_text_another_mode_gives_the_other_team_builds_nothing() {
        let texts = entries(&file(&DJALIA, 0)).unwrap();
        let both = full(&[("Blue", "Dj_#0_Main", &["Dj_#1_Sub_#2"], &[]), ("Red", "Dj_#0_Main", &["Dj_#1_Sub_#2"], &[])]);
        assert_eq!(goals(&table(&[full(&DJALIA_SIDES), both]), &texts), Err(SWAPPED.into()));
    }

    #[test]
    fn a_mode_with_blank_steps_is_left_alone_and_counted_when_its_teams_differ() {
        let texts = entries(&file(&DJALIA, 0)).unwrap();
        let blank = full(&[("Red", "Dj_#1_Main", &["Dj_#1_Sub_#0"], &[]), ("Blue", "Dj_#1_Main", &["", ""], &[""])]);
        let unclear = full(&[("Red", "Dj_#1_Main", &["", ""], &[]), ("Blue", "Dj_#0_Main", &["Dj_#0_Sub_#0"], &[])]);
        assert_eq!(goals(&table(&[full(&DJALIA_SIDES), unclear.clone()]), &texts).unwrap(), Goals { labels: djalia_goals(), unsure: 1 });
        assert_eq!(goals(&table(&[blank]), &texts).unwrap_err(), "The game changed its list of map objectives");
        assert!(labeled(&table(&[full(&DJALIA_SIDES), unclear]), &file(&DJALIA, 0)).unwrap().1.ends_with("relabeled, 1 mode left as the game ships it"));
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
            mode(&[("Red", "Dance_#0", "New_#1_Step"), ("Blue", "Dance_#1", "New_#0_Step"), ("Third", "Dance_#1", "Dance_Step")]),
        ]);
        assert_eq!(goals(&modes, &texts).unwrap(), Goals { labels: BTreeMap::from([("New_#0".into(), DEFEND), ("New_#0_Step".into(), DEFEND), ("New_#1".into(), ATTACK), ("New_#1_Step".into(), ATTACK)]), unsure: 1 });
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

    /// A mode table's package. `kind` is how its texts are kept, an empty key a blank one.
    fn game_modes(rows: &[&[(u8, Side)]], kind: u8) -> Vec<u8> {
        use crate::xtra_asset_answers::tests::{native, Made};
        use crate::xtra_zen::header;
        let mut m = Made::new("/Game/Modes");
        let row = m.import(native("ModeRow"));
        let table = m.name("/Game/Marvel/Data/StringTable/128_CustomGame_ST.128_CustomGame_ST");
        let text = |key: &str| if key.is_empty() { vec![0, 0, 0, 0, 255, 0, 0, 0, 0] } else { [&[0, 0, 0, 0, kind][..], &table.to_le_bytes(), &fstring(key)].concat() };
        let count = |n: usize| (n as i32).to_le_bytes();
        let mut data = [&header(&[(0, false)], 1)[..], &row.to_le_bytes(), &[0; 4], &count(rows.len())].concat();
        for (i, sides) in rows.iter().enumerate() {
            data.extend(m.name(&format!("Row{i}")).to_le_bytes());
            data.extend([&header(&[(1, false)], 2)[..], &count(sides.len())].concat());
            for (side, (_, main, steps, news)) in *sides {
                // the enum's first value is saved as a mark alone
                data.extend(header(&[(0, *side == 0), (1, false), (2, false), (3, false)], 4));
                if *side != 0 { data.push(*side); }
                data.extend([text(main), count(steps.len()).to_vec()].concat());
                for key in *steps { data.extend(text(key)); }
                data.extend(count(news.len()));
                for key in *news { data.extend([header(&[(0, false), (1, false)], 2), text(key), 3f32.to_le_bytes().to_vec()].concat()); }
            }
        }
        m.add("Modes", "DataTable", None, data);
        m.write()
    }

    fn mode_layouts(blue: &str) -> Layouts {
        use crate::xtra_asset_answers::tests::native;
        let all: [(&str, &[(&str, &str)]); 4] = [
            ("DataTable", &[("RowStruct", "Object")]),
            ("ModeRow", &[("Id", "Int"), ("SideTargets", "Array<Struct<SideTarget>>")]),
            ("SideTarget", &[("Side", "Enum<EMode,Byte>"), ("MainTarget", "Text"), ("SubTargets", "Array<Text>"), ("MiddleTargets", "Array<Struct<MiddleTarget>>")]),
            ("MiddleTarget", &[("MiddleTargetText", "Text"), ("MiddleTargetTime", "Float")]),
        ];
        let scripts = crate::xtra_asset_read::Scripts::of(&all.iter().map(|(n, _)| (native(n), *n, u64::MAX)).collect::<Vec<_>>());
        crate::xtra_update_types::tests::built_with(&all, &[(0, blue), (1, "EMode::Red"), (2, "EMode::Third")], std::sync::Arc::new(scripts))
    }

    #[test]
    fn the_games_own_mode_table_gives_the_same_goals() {
        let texts = entries(&file(&DJALIA, 0)).unwrap();
        let read = |bytes: &[u8], blue: &str| modes_of(&Pkg::read(bytes).unwrap(), &mode_layouts(blue));
        let [blue, red] = DJALIA_SIDES;
        let blank: Side = ("Blue", "Dj_#1_Main", &["", "Dj_#1_Sub_#0", ""], &[""]);
        let rows: [&[(u8, Side)]; 4] = [&[(1, red), (0, blue)], &[(1, red), (0, blank)], &[(1, red), (0, blue), (2, red)], &[]];
        let modes = read(&game_modes(&rows[..1], 11), "EMode::Blue").unwrap();
        assert_eq!(goals(&modes, &texts).unwrap(), Goals { labels: djalia_goals(), unsure: 0 });
        let modes = read(&game_modes(&rows, 11), "EMode::Blue").unwrap();
        assert_eq!(modes["Exports"][0]["Table"]["Data"].as_array().unwrap().len(), 4);
        assert_eq!(goals(&modes, &texts), Err(SWAPPED.into()), "a blank step does not lose the ones after it");
        assert!(read(&game_modes(&rows[..1], 11), "EMode::Green").is_err(), "an enum without both teams");
        // one kept as plain text names no key: its number words read as three empty strings
        let (plain, none) = ([0u8; 17], game_modes(&[], 11));
        let sides = Sides { b: &plain, pkg: &Pkg::read(&none).unwrap(), layouts: &mode_layouts("EMode::Blue"), runs: HashMap::new() };
        let mut at = 0;
        assert_eq!((sides.text(&mut at), at), (Ok(Value::Null), 17));
        assert!(sides.text(&mut 14).is_err(), "cut short");
    }

    #[test]
    fn the_games_own_texts_change_only_in_the_goals() {
        use crate::xtra_asset_answers::tests::Made;
        let package = |rows: &[(&str, &str)]| {
            let mut m = Made::new("/Game/Texts");
            m.add("128_CustomGame_ST", "StringTable", None, file(rows, 0).strip_suffix(&PACKAGE_TAG).unwrap().to_vec());
            m.write()
        };
        let modes = table(&[mode(&[("Red", "New_#1", "New_#1_Step"), ("Blue", "New_#0", "New_#0_Step")])]);
        let mut want = ROWS;
        (want[0].1, want[1].1, want[2].1, want[3].1) = (DEFEND, ATTACK, DEFEND, ATTACK);
        assert_eq!(relabeled(&modes, &package(&ROWS)), Ok((package(&want), "2 attack and 2 defend objectives relabeled".into())));
        assert!(relabeled(&table(&[]), &package(&ROWS)).is_err());
    }

    /// Builds from the installed game and reads the pack back. Every changed text is printed.
    #[test]
    #[ignore = "needs the game: REPAKXTRA_PAKS and REPAKXTRA_USMAP"]
    fn the_installed_games_teams_read_their_own_word_at_every_step() {
        let [paks, usmap] = ["REPAKXTRA_PAKS", "REPAKXTRA_USMAP"].map(|n| std::env::var(n).expect(n));
        let (paks, key) = (Path::new(&paks), aes_key());
        let out = tempfile::tempdir().unwrap();
        let base = out.path().join("goals_9999999_P");
        println!("{}", make_here(paks, &usmap, &base).unwrap());
        let game = Index::stock(paks, &key).unwrap();
        let built = Index::open([base.with_extension("utoc")], &key).unwrap();
        let texts = |from: &Index| {
            let package = Package::read(&from.package(&crate::xtra_ko::game_path(TEXTS), &key).unwrap()).unwrap();
            entries(&[&package.exports[0].data[..], &package.tail].concat()).unwrap().into_iter().map(|e| (e.key, e.text)).collect::<Vec<_>>()
        };
        let (before, after) = (texts(&game), texts(&built));
        for ((key, old), (_, new)) in before.iter().zip(&after).filter(|(b, a)| b != a) { println!("CHANGED\t{key}\t{old}\t{new}"); }
        assert_eq!(before.len(), after.len());

        let modes = game.package(&crate::xtra_ko::game_path(MODES), &key).unwrap();
        let pkg = Pkg::read(&modes).unwrap();
        let layouts = Layouts::of(Path::new(&usmap), &crate::xtra_native_route::natives(paks, &key).unwrap(), std::slice::from_ref(&pkg)).unwrap();
        let modes = modes_of(&pkg, &layouts).unwrap();
        let after: HashMap<_, _> = after.into_iter().collect();
        let mut checked = 0;
        for row in modes["Exports"][0]["Table"]["Data"].as_array().unwrap() {
            let sides = list(row, "SideTargets");
            let read = |p: &Value| p["Value"].as_str().and_then(|k| after.get(k)).cloned();
            let goal = |s| prop(s, "MainTarget").and_then(read);
            if !sides.iter().any(|s| goal(s).is_some_and(|t| [ATTACK, DEFEND].contains(&&*t))) { continue; }
            for s in sides {
                let word = if prop(s, "Side").unwrap()["Value"] == "Blue" { DEFEND } else { ATTACK };
                assert_eq!(goal(s).as_deref(), Some(word));
                for step in list(s, "SubTargets") { assert_eq!(read(step).as_deref(), Some(word), "{step}"); }
            }
            checked += 1;
        }
        println!("{checked} modes with an attacking team");
        assert!(checked >= 34, "game 4265000 has 34");
    }
}
