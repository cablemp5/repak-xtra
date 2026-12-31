//! A Niagara system whose values name themselves, told as xtra_niagara.rs tells it from UAssetTool's JSON.

use std::collections::HashSet;

use crate::xtra_asset_read::{trace, Declared, Pkg, Room, Target};
use crate::xtra_update_types::Layouts;

type Res<T> = Result<T, String>;

/// Each object's path from the outermost one down.
fn paths(pkg: &Pkg, room: &mut Room) -> Res<Vec<String>> {
    let all = (0..pkg.exports.len()).map(|mut i| {
        let mut names = vec![pkg.exports[i].name.as_str()];
        for _ in 0..64 {
            match &pkg.exports[i].outer {
                Target::None => {
                    // asked before it is written: many objects of a small file can share one long chain
                    room.take(names.iter().map(|n| n.len() + 1).sum::<usize>() - 1)?;
                    names.reverse();
                    return Ok(names.join("/"));
                }
                Target::Export(o) => i = *o,
                _ => break,
            }
            names.push(&pkg.exports.get(i).ok_or("an outer object")?.name);
        }
        Err("an outer object".to_string())
    }).collect::<Res<Vec<_>>>()?;
    if all.iter().collect::<HashSet<_>>().len() != all.len() {
        return Err("two objects of one path".into());
    }
    Ok(all)
}

/// Why the update leaves the mod's file out: UAssetTool has the Usage of the first script both copies have as another kind of enum. An error leaves the file to it.
pub(crate) fn refused(mine: &[u8], game: &[u8], now: &Layouts) -> Res<String> {
    let read = |b| Pkg::read(b).ok_or("a package header of no known shape");
    let (m, g) = (read(mine)?, read(game)?);
    if !m.tagged() || g.tagged() {
        return Err("not values that name themselves beside the game's that do not".into());
    }
    let (ours, theirs) = (paths(&m, &mut Room::of_package())?, paths(&g, &mut Room::of_package())?);
    if ours.iter().any(|p| !theirs.contains(p)) {
        return Err("an object the game's file does not have".into());
    }
    let (at, i) = theirs.iter().enumerate().find_map(|(i, p)| Some((ours.iter().position(|o| o == p)?, i))).ok_or("no object of both")?;
    let usage = |pkg: &Pkg, i: usize| -> Res<usize> {
        let mut more = Declared::default();
        more.add(pkg, &now.schema);
        if pkg.name_of(pkg.exports[i].class, &now.schema).as_deref() != Some("NiagaraScript") {
            return Err("another class before any script".into());
        }
        let r = trace(pkg, i, &now.schema, &more).1.map_err(|e| format!("a script that does not read: {e:?}"))?;
        let first = r.props.first().is_some_and(|(n, at)| &**n == "Usage" && !at.is_empty());
        if first && r.after == 0 { Ok(r.props.len()) } else { Err("a script of another shape".into()) }
    };
    // of two lists of another length, the tool route compares by name or tells the lengths
    if usage(&m, at)? != usage(&g, i)? {
        return Err("a script of more or fewer properties than the game's".into());
    }
    // its first property's type, after that property's name
    let kind = m.exports[at].data.get(8..12).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    if kind.and_then(|k| m.names.get(k)).map(|n| &**n) != Some("EnumProperty") {
        return Err("a Usage that is no enum".into());
    }
    Ok(format!("{}[0].InnerType changed outside a value table", ours[at]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xtra_asset_answers::tests::Made;
    use crate::xtra_update_types::tests::built;
    use crate::xtra_zen::{Package, TAGGED};

    /// a system with one script, whose properties are these
    fn file(kind: Option<&str>, script: &str, more: bool) -> Vec<u8> {
        let mut m = Made::new("/Game/NS_A");
        let data = match kind {
            Some(kind) => {
                let mut b = Vec::new();
                let words = |m: &mut Made, all: &[&str], b: &mut Vec<u8>| all.iter().for_each(|w| b.extend(m.name(w).to_le_bytes()));
                words(&mut m, &["Usage", kind], &mut b);
                b.extend([8, 0, 0, 0, 0, 0, 0, 0]);
                words(&mut m, &["EUsage"], &mut b);
                b.push(0);
                words(&mut m, &["EUsage::Spawn"], &mut b);
                if more {
                    words(&mut m, &["Life", "IntProperty"], &mut b);
                    b.extend([4, 0, 0, 0, 0, 0, 0, 0, 0, 7, 0, 0, 0]);
                }
                words(&mut m, &["None"], &mut b);
                b.extend([0; 4]);
                b
            }
            None => [&[0x00, if more { 0x05 } else { 0x03 }, 1][..], if more { &[7, 0, 0, 0][..] } else { &[] }, &[0; 4]].concat(),
        };
        m.add("NS_A", "NiagaraSystem", None, vec![0, 1, 0, 0, 0, 0]);
        m.add(script, "NiagaraScript", Some(0), data);
        let mut p = Package::read(&m.write()).unwrap();
        if kind.is_some() {
            p.flags = TAGGED;
        }
        // the system is saved after its scripts
        p.exports.rotate_left(1);
        p.exports[0].outer = 1;
        p.write().unwrap()
    }

    #[test]
    fn paths_past_the_allowance_are_told_before_they_are_written() {
        let mut m = Made::new("/Game/NS_A");
        for i in 0..60 {
            m.add(&format!("{}_{i}x", "N".repeat(900)), "NiagaraScript", (i > 0).then(|| i - 1), vec![0; 4]);
        }
        let b = m.write();
        let p = Pkg::read(&b).unwrap();
        let long: usize = paths(&p, &mut Room::new(usize::MAX)).unwrap().iter().map(String::len).sum();
        assert!(long > 20 * b.len(), "a small file with {long} bytes of paths");
        assert_eq!(paths(&p, &mut Room::new(long)).unwrap().len(), 60);
        assert_eq!(paths(&p, &mut Room::new(long - 1)), Err("too large".into()));
    }

    #[test]
    fn a_system_whose_values_name_themselves_is_left_out_by_its_first_script() {
        let now = built(&[("NiagaraSystem", &[]), ("NiagaraScript", &[("Usage", "Enum<EMode>"), ("Life", "Int")])], &[(1, "Spawn")]);
        let game = file(None, "Spawn", false);
        let ask = |m: &[u8], g: &[u8]| refused(m, g, &now);
        assert_eq!(ask(&file(Some("EnumProperty"), "Spawn", false), &game).as_deref(), Ok("NS_A/Spawn[0].InnerType changed outside a value table"));
        assert_eq!(ask(&file(Some("EnumProperty"), "Spawn", true), &file(None, "Spawn", true)).as_deref(), Ok("NS_A/Spawn[0].InnerType changed outside a value table"));
        for (m, g) in [
            (file(None, "Spawn", false), game.clone()),
            (file(Some("EnumProperty"), "Update", false), game.clone()),
            (file(Some("EnumProperty"), "Spawn", true), game.clone()),
            (file(Some("NameProperty"), "Spawn", false), game.clone()),
            (file(Some("EnumProperty"), "Spawn", false), file(Some("EnumProperty"), "Spawn", false)),
        ] {
            assert!(ask(&m, &g).is_err());
        }
    }
}
