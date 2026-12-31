//! A Blueprint's or widget's colors onto the game's current copy, as xtra_carry.rs does it with JSON.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use crate::xtra_asset_read::{trace, Declared, Pkg, Scripts, Stop, Target};
use crate::xtra_carry::{Carried, Filter, COLOR_NAMES, PARAM_LISTS};
use crate::xtra_update_types::Layouts;
use crate::xtra_zen::Package;

type Res<T> = Result<T, String>;

/// A color the filter picks.
pub(crate) struct Color {
    label: String,
    /// its object, then each property and list place down to it: what both copies call it
    pub(crate) path: String,
    /// its object, and where its four numbers are in it
    export: usize,
    at: usize,
    pub(crate) rgba: [f32; 4],
}

/// Whether the filter picks any color here: how a file with nothing to carry is told.
#[cfg(test)]
pub(crate) fn color(pkg: &Pkg, now: &Layouts, filter: &Filter) -> Res<Option<String>> {
    Ok(colors(pkg, now, filter)?.into_iter().next().map(|c| c.label))
}

/// The colors the filter picks, in the order they lie in. A zero one has no value in UAssetTool's JSON, so it is none.
pub(crate) fn colors(pkg: &Pkg, now: &Layouts, filter: &Filter) -> Res<Vec<Color>> {
    if pkg.tagged() {
        return Err("values that name themselves".into());
    }
    let mut more = Declared::default();
    more.add(pkg, &now.schema);
    let mut types: HashMap<Arc<str>, HashMap<u32, (String, String)>> = HashMap::new();
    let (mut out, mut names) = (Vec::new(), HashMap::<&str, usize>::new());
    for (i, e) in pkg.exports.iter().enumerate() {
        let nth = names.entry(&e.name).or_default();
        let owner = format!("{}#{nth}", e.name);
        *nth += 1;
        let mut blocks = match trace(pkg, i, &now.schema, &more) {
            (_, Ok(_), blocks) => blocks,
            // UAssetTool keeps it as bytes, in which it finds no color
            (_, Err(Stop::Raw(_)), _) => continue,
            (_, Err(Stop::Unsure(w)), _) => return Err(w),
        };
        if blocks.iter().flat_map(|b| &b.items).any(|x| PARAM_LISTS.contains(&&*x.name)) {
            return Err("a list of material parameters".into());
        }
        blocks.sort_by_key(|b| b.header.start);
        // the properties a later run can lie in, the nearest last, with the runs seen in each
        let mut open: Vec<Open> = Vec::new();
        for b in &blocks {
            while open.last().is_some_and(|o| o.end <= b.header.start) {
                open.pop();
            }
            let (above, holder, odd) = match open.last_mut() {
                Some(o) => {
                    o.runs += 1;
                    let at = match &mut o.grid {
                        None => o.runs.to_string(),
                        Some((from, row)) => {
                            let gap = b.header.start.checked_sub(*from).filter(|g| g % 4 == 0).ok_or("a list of lists of another shape")?;
                            if gap > 0 {
                                (*row, o.runs) = (*row + gap / 4, 1);
                            }
                            *from = b.items.last().map_or(b.header.end, |x| x.at.end);
                            format!("{row}.{}", o.runs)
                        }
                    };
                    (format!("{}/{at}", o.path), o.holder.clone(), o.odd.clone())
                }
                None => (owner.clone(), None, None),
            };
            let (mut inside, mut seen) = (Vec::new(), HashMap::<&str, usize>::new());
            for x in &b.items {
                let nth = seen.entry(&x.name).or_default();
                let path = format!("{above}/{}#{nth}", x.name);
                *nth += 1;
                let t = x.of.as_ref().and_then(|of| types.entry(of.clone()).or_insert_with(|| now.flat(of)).get(&u32::try_from(x.index).ok()?)).map(|p| p.1.as_str());
                let named = COLOR_NAMES.contains(&&*x.name);
                if t.is_none() && named && filter.matches(&format!("{} - {}", e.name, x.name)) {
                    return Err("a color of a class the mod declares".into());
                }
                let of_slate = holder.as_ref().filter(|_| &*x.name == "SpecifiedColor");
                if t == Some("Struct<LinearColor>") && named && !x.zero && filter.matches(of_slate.unwrap_or(&format!("{} - {}", e.name, x.name))) {
                    if let Some(t) = &odd {
                        return Err(format!("a color inside a {t}"));
                    }
                    let four = e.data.get(x.at.clone()).and_then(|b| <[u8; 16]>::try_from(b).ok()).ok_or("a color of another size")?;
                    let rgba = std::array::from_fn(|k| f32::from_le_bytes([four[4 * k], four[4 * k + 1], four[4 * k + 2], four[4 * k + 3]]));
                    out.push(Color { label: of_slate.cloned().unwrap_or_else(|| format!("{} - {}", e.name, x.name)), path: path.clone(), export: i, at: x.at.start, rgba });
                }
                let grid = t.is_some_and(|t| t.starts_with("Array<Array<Struct<")).then_some((x.at.start + 4, 0));
                inside.push(Open {
                    end: x.at.end,
                    path,
                    runs: 0,
                    holder: (named && t == Some("Struct<SlateColor>")).then(|| format!("{} - {}", e.name, x.name)),
                    odd: odd.clone().or_else(|| (!x.even && grid.is_none() && t.is_none_or(|t| !t.starts_with("Struct<") && !t.starts_with("Array<Struct<"))).then(|| t.unwrap_or("property the mod declares").to_string())),
                    grid,
                });
            }
            open.extend(inside.into_iter().rev());
        }
    }
    out.sort_by_key(|c| (c.export, c.at));
    Ok(out)
}

/// A property that later runs can lie in.
struct Open {
    end: usize,
    path: String,
    runs: usize,
    /// what a color's own color is called by: the outer one's name
    holder: Option<String>,
    /// in a list of lists, where the last run ended and which list it is in: the bytes between two runs are the lists' lengths, four each
    grid: Option<(usize, usize)>,
    /// the first type above it that is neither a struct, a list of them or of such lists, nor a map to them: only those have the same places in both copies
    odd: Option<String>,
}

/// Every package its imports and its objects' classes are in.
fn packages(pkg: &Pkg, scripts: &Scripts) -> Res<BTreeSet<String>> {
    let mut all: BTreeSet<String> = pkg.imported.iter().cloned().collect();
    for t in pkg.imports.iter().chain(pkg.exports.iter().flat_map(|e| [&e.class, &e.super_struct, &e.template])) {
        match t {
            Target::Script(id) => all.insert(scripts.module(*id).ok_or("an object of no module")?.to_string()),
            Target::Gone(_) => return Err("an object the game no longer has".into()),
            _ => continue,
        };
    }
    Ok(all)
}

/// `Swapped`: the mod's own stays. `Done`: the game's own is used, with the colors named in `changed` written into it. An error leaves the file to UAssetTool.
pub(crate) fn carry(key: &str, ours: &[u8], game: &[u8], now: &Layouts, filter: &Filter) -> Res<(Carried, Option<Vec<u8>>)> {
    let read = |b| Pkg::read(b).ok_or("a package header of no known shape");
    let (mine, theirs) = (read(ours)?, read(game)?);
    let have = packages(&theirs, &now.schema.scripts)?;
    let extra: Vec<String> = packages(&mine, &now.schema.scripts)?.into_iter().filter(|p| !have.contains(p)).collect();
    if !extra.is_empty() {
        return Ok((Carried::Swapped { key: key.into(), extra }, None));
    }
    let (mut changed, mut notes, mut edits) = (vec![], vec![], vec![]);
    let wanted = colors(&mine, now, filter)?;
    // each is picked by the same name in both, so the filter hides none of the game's
    let there: HashMap<String, Color> = if wanted.is_empty() { HashMap::new() } else { colors(&theirs, now, filter)?.into_iter().map(|c| (c.path.clone(), c)).collect() };
    for c in wanted {
        let Some(t) = there.get(&c.path) else {
            notes.push(format!("{} is no longer in the game's file", c.label));
            continue;
        };
        if !c.rgba.iter().chain(&t.rgba).all(|x| x.is_finite()) {
            return Err("a color that is not finite".into());
        }
        if c.rgba != t.rgba {
            edits.push((t.export, t.at, c.rgba));
            changed.push(c.label);
        }
    }
    let bytes = if edits.is_empty() { None } else {
        let mut p = Package::read(game)?;
        for (export, at, rgba) in edits {
            let to = p.exports.get_mut(export).and_then(|e| e.data.get_mut(at..at + 16)).ok_or("a color outside its object")?;
            // a JSON number has no negative zero
            to.copy_from_slice(&rgba.map(|x| (x + 0.0).to_le_bytes()).concat());
        }
        Some(p.write()?)
    };
    Ok((Carried::Done { key: key.into(), changed, notes }, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xtra_asset_answers::tests::Made;
    use crate::xtra_update_types::tests::built;

    fn file(tint: bool, imports: &[&str]) -> Vec<u8> {
        let mut m = Made::new("/Game/A");
        // the one before the tint is an int, and both are one run
        let mut b = if tint { vec![0x00, 0x05] } else { vec![0x00, 0x03] };
        b.extend([7, 0, 0, 0]);
        b.extend(vec![0; if tint { 16 } else { 0 } + 4]);
        m.add("Panel", "Actor", None, b);
        imports.iter().for_each(|_| { m.import(2 << 62); });
        m.write()
    }
    fn filter(word: &str) -> Filter {
        serde_json::from_value(serde_json::json!({ "includes": [word], "excludes": [] })).unwrap()
    }
    fn ask(ours: &[u8], word: &str) -> Res<(Carried, Option<Vec<u8>>)> {
        let now = built(&[("Actor", &[("Life", "Int"), ("TintColor", "Struct<LinearColor>")])], &[]);
        carry("a", ours, &file(false, &[]), &now, &filter(word))
    }

    #[test]
    fn a_blueprint_is_the_games_own_unless_it_has_a_color_to_carry() {
        assert!(matches!(ask(&file(false, &[]), "color"), Ok((Carried::Done { changed, notes, .. }, None)) if changed.is_empty() && notes.is_empty()));
        assert!(matches!(ask(&file(true, &[]), "color"), Ok((Carried::Done { changed, notes, .. }, None)) if changed.is_empty() && notes == ["Panel - TintColor is no longer in the game's file"]));
        assert!(ask(&file(true, &[]), "glow").is_ok(), "the filter picks which colors are carried");
    }

    #[test]
    fn a_color_is_written_where_the_games_copy_has_the_same_one() {
        let now = built(&[("Actor", &[("Life", "Int"), ("Rows", "Array<Struct<Row>>"), ("TextColor", "Struct<SlateColor>")]), ("Row", &[("Size", "Int"), ("TintColor", "Struct<LinearColor>")]), ("SlateColor", &[("SpecifiedColor", "Struct<LinearColor>")])], &[]);
        let four = |x: f32| [x, 0.5, 0.25, 1.0].map(f32::to_le_bytes).concat();
        // Life is only in some, so the same color lies elsewhere
        let file = |life: bool, rows: &[f32], text: f32| {
            let mut b = if life { vec![0x00, 0x07, 9, 0, 0, 0] } else { vec![0x01, 0x05] };
            b.extend((rows.len() as u32).to_le_bytes());
            rows.iter().for_each(|x| { b.extend([0x01, 0x03]); b.extend(four(*x)); });
            b.extend([0x00, 0x03]);
            b.extend(four(text));
            b.extend([0; 4]);
            let mut m = Made::new("/Game/A");
            m.add("Panel", "Actor", None, b);
            m.write()
        };
        let ask = |ours: &[u8], game: &[u8]| carry("a", ours, game, &now, &filter("color")).unwrap();
        let game = file(true, &[1.0, 2.0], 3.0);
        assert!(matches!(ask(&file(false, &[1.0, 2.0], 3.0), &game), (Carried::Done { changed, notes, .. }, None) if changed.is_empty() && notes.is_empty()));
        let (done, bytes) = ask(&file(false, &[1.0, 7.0, 8.0], 3.0), &game);
        assert!(matches!(done, Carried::Done { changed, notes, .. } if changed == ["Panel - TintColor"] && notes.len() == 1), "the third row is not in the game's");
        assert_eq!(bytes.unwrap(), file(true, &[1.0, 7.0], 3.0));
        let text = carry("a", &file(false, &[1.0, 2.0], -0.0), &game, &now, &filter("text")).unwrap();
        assert_eq!(text.1.unwrap(), file(true, &[1.0, 2.0], 0.0), "a text's color goes by the outer name");
    }

    #[test]
    fn a_color_in_a_list_of_lists_goes_by_the_list_it_is_in() {
        let now = built(&[("Actor", &[("Rows", "Array<Array<Struct<Row>>>")]), ("Row", &[("TintColor", "Struct<LinearColor>")])], &[]);
        let file = |lists: &[&[f32]]| {
            let mut b = [&[0x00, 0x03][..], &(lists.len() as u32).to_le_bytes()].concat();
            for l in lists {
                b.extend((l.len() as u32).to_le_bytes());
                l.iter().for_each(|x| { b.extend([0x00, 0x03]); b.extend([*x, 0.5, 0.25, 1.0].map(f32::to_le_bytes).concat()); });
            }
            b.extend([0; 4]);
            let mut m = Made::new("/Game/A");
            m.add("Panel", "Actor", None, b);
            m.write()
        };
        let (done, bytes) = carry("a", &file(&[&[1.0], &[], &[7.0, 8.0]]), &file(&[&[1.0, 2.0], &[], &[3.0]]), &now, &filter("color")).unwrap();
        assert!(matches!(done, Carried::Done { changed, notes, .. } if changed.len() == 1 && notes.len() == 1), "the third list's second is not in the game's");
        assert_eq!(bytes.unwrap(), file(&[&[1.0, 2.0], &[], &[7.0]]));
    }

    #[test]
    fn a_blueprint_with_a_list_of_material_parameters_is_left_to_uassettool() {
        let now = built(&[("Actor", &[("Life", "Int"), ("ScalarParameterValues", "Array<Int>")])], &[]);
        let mut m = Made::new("/Game/A");
        m.add("Panel", "Actor", None, [vec![0x00, 0x05], vec![0; 12]].concat());
        assert_eq!(carry("a", &m.write(), &file(false, &[]), &now, &filter("color")).unwrap_err(), "a list of material parameters");
    }

    #[test]
    fn a_blueprint_that_uses_a_package_the_games_does_not_stays_the_mods() {
        let own = Pkg::read(&file(false, &[])).unwrap().imported.len();
        assert_eq!(own, 1, "both name the same package");
        let mut p = crate::xtra_zen::Package::read(&file(false, &[])).unwrap();
        p.imported.names[0].text = "/Game/Mine".into();
        assert!(matches!(ask(&p.write().unwrap(), "color"), Ok((Carried::Swapped { extra, .. }, None)) if extra == ["/Game/Mine"]));
    }
}
