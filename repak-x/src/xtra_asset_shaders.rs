//! Whether a material's shaders are the game's current ones, an older container's, or its maker's own. On an error ask UAssetTool.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use base64::{engine::general_purpose::STANDARD, Engine};
use rayon::prelude::*;

use crate::xtra_asset_read::{export, Declared, Pkg, Schema, Stop};
use crate::xtra_container_write::{chunk_id, package_id, PACKAGE_DATA};
use crate::xtra_iostore_read::{game_generation, generation_hash, lookup_key, Index};

type Answer<T> = Result<T, String>;

/// Less than this is a material without shaders of its own, the same in every version.
const LEAST: usize = 64;

/// What follows the properties of a package's objects: how long it is as UAssetTool's text, and that text's fingerprint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Shader {
    pub(crate) len: usize,
    pub(crate) print: u64,
}

/// A mod's copy.
pub(crate) fn shader(pkg: &Pkg, schema: &Schema) -> Answer<Shader> {
    read(pkg, schema).map(|(s, _)| s)
}

/// One of the game's own copies. It fits the game's layout, so one that does not is a mistake made here.
pub(crate) fn game_shader(pkg: &Pkg, schema: &Schema) -> Answer<Shader> {
    let (s, raw) = read(pkg, schema)?;
    if raw { Err("a copy of the game's does not fit its layout".into()) } else { Ok(s) }
}

/// Also whether an object does not fit the layout.
fn read(pkg: &Pkg, schema: &Schema) -> Answer<(Shader, bool)> {
    let mut more = Declared::default();
    more.add(pkg, schema);
    let (mut text, mut raw) = (String::new(), false);
    for (i, e) in pkg.exports.iter().enumerate() {
        match export(pkg, i, schema, &more).1 {
            Ok(r) if r.disputed => return Err("properties UAssetTool may read another way".into()),
            Ok(r) => STANDARD.encode_string(&e.data[e.data.len() - r.after..], &mut text),
            // UAssetTool keeps such an object whole and shows nothing after its properties
            Err(Stop::Raw(_)) => raw = true,
            Err(Stop::Unsure(w)) => return Err(w),
        }
    }
    Ok((Shader { len: text.len(), print: crate::xtra_broken::fingerprint(&text) }, raw))
}

/// Where a material's shaders come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Built {
    /// it has none of its own, which says nothing
    Empty,
    /// the game's current copy
    Current,
    /// another copy the game still holds
    Older,
    /// no copy of the game's
    Elsewhere,
}

/// A mod's material against the game's current copy (game_shader). None: only the older containers can tell.
pub(crate) fn built_now(mine: &Shader, game: &Shader) -> Option<Built> {
    if mine.len < LEAST {
        Some(Built::Empty)
    } else {
        (mine == game).then_some(Built::Current)
    }
}

#[derive(Debug, Default)]
struct Copies {
    prints: Vec<u64>,
    /// why the game may hold another copy
    gap: Option<String>,
}

/// The shaders of every copy the game holds of some materials, by lookup_key.
#[derive(Debug)]
pub(crate) struct Older(HashMap<String, Copies>);

impl Older {
    /// A material built_now could not place, by any spelling of its path.
    pub(crate) fn built(&self, path: &str, mine: &Shader) -> Answer<Built> {
        let c = self.0.get(&lookup_key(path)).ok_or("not looked for")?;
        if c.prints.contains(&mine.print) {
            return Ok(Built::Older);
        }
        c.gap.clone().map_or(Ok(Built::Elsewhere), Err)
    }

    #[cfg(test)]
    pub(crate) fn prints(&self, path: &str) -> Answer<&[u64]> {
        let c = self.0.get(&lookup_key(path)).ok_or("not looked for")?;
        c.gap.clone().map_or(Ok(&c.prints), Err)
    }
}

/// Looks for all mods' materials in one pass over the game's containers, `stock` being Index::stock(paks). An error if they changed since.
pub(crate) fn older(stock: &Index, paks: &Path, key: &[u8; 32], schema: &Schema, paths: &HashSet<String>, stop: &(dyn Fn() -> bool + Sync)) -> Answer<Older> {
    let mut all: HashMap<String, Copies> = paths.iter().map(|p| (lookup_key(p), Copies::default())).collect();
    // by package id, as the game finds them: a package the file list leaves out is found too
    let ids: Vec<(String, [u8; 12])> = all.keys().map(|k| (k.clone(), chunk_id(package_id(k), PACKAGE_DATA))).collect();
    let _open = crate::xtra_iostore_read::Borrowed::new(stock.containers());
    for c in stock.containers() {
        if stop() {
            return Err(crate::xtra_scan_pass::STOPPED.into());
        }
        let gap = |why: &str| format!("{}: {why}", c.utoc().file_name().unwrap_or_default().to_string_lossy());
        if c.unique_entries().is_none() {
            all.values_mut().for_each(|m| m.gap = Some(gap("its table could not be read")));
            continue;
        }
        let read = |entry| game_shader(&Pkg::read(&c.read_entry(entry, key).ok_or("a copy could not be read")?).ok_or("no header of the known shape")?, schema);
        let here: Vec<(&String, Answer<Shader>)> = ids.par_iter().filter_map(|(k, id)| Some((k, read(c.entry_of(id)?)))).collect();
        for (k, said) in here {
            let Some(m) = all.get_mut(k) else { continue };
            match said {
                Ok(s) => m.prints.push(s.print),
                Err(why) => m.gap = Some(gap(&why)),
            }
        }
    }
    for (k, m) in &mut all {
        if m.prints.is_empty() && m.gap.is_none() && stock.has(k) {
            m.gap = Some("the game lists it, but no container has it by its id".into());
        }
    }
    // containers replaced, added or taken away meanwhile: "in none of them" would be of neither state
    if generation_hash(&game_generation(paks, true)?) != stock.generation() {
        return Err("the game's files changed while they were read".into());
    }
    Ok(Older(all))
}

/// The names of one mod's materials by where their shaders come from, in the order of their paths, as xtra_vfx_check tells them.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Shaders {
    pub(crate) outdated: Vec<String>,
    pub(crate) current: Vec<String>,
    pub(crate) elsewhere: Vec<String>,
}

/// `materials`: the ones the game has as well, each with its path. The mod's own are not judged.
pub(crate) fn fold(materials: impl IntoIterator<Item = (String, Built)>) -> Shaders {
    let mut all: Vec<_> = materials.into_iter().map(|(p, b)| (p.to_lowercase(), b)).collect();
    all.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out = Shaders::default();
    for (path, b) in all {
        let to = match b {
            Built::Empty => continue,
            Built::Current => &mut out.current,
            Built::Older => &mut out.outdated,
            Built::Elsewhere => &mut out.elsewhere,
        };
        to.push(path.rsplit('/').next().unwrap_or(&path).to_string());
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::xtra_asset_answers::tests::{schema, Made};
    use crate::xtra_container_write::{write, Chunk};

    const KEY: [u8; 32] = [0; 32];

    /// A package whose objects have no properties, only these bytes after them.
    pub(crate) fn material(tails: &[&[u8]]) -> Vec<u8> {
        let mut m = Made::new("/Game/MI_A");
        for (i, t) in tails.iter().enumerate() {
            m.add(&format!("MI_{i}"), "Actor", None, [&0x0100u16.to_le_bytes()[..], &[0; 4], t].concat());
        }
        m.write()
    }

    fn unfit() -> Vec<u8> {
        let mut m = Made::new("/Game/MI_A");
        m.add("MI_A", "Actor", None, [&0x0302u16.to_le_bytes()[..], &[9; 90]].concat());
        m.write()
    }

    fn told(b: &[u8]) -> Shader {
        shader(&Pkg::read(b).unwrap(), &schema()).unwrap()
    }

    pub(crate) fn container(dir: &Path, name: &str, packages: &[(&str, Vec<u8>)]) {
        let chunks: Vec<Chunk> = packages
            .iter()
            .map(|(n, b)| Chunk { id: chunk_id(package_id(&format!("/Game/{n}")), PACKAGE_DATA), path: Some(format!("Marvel/Content/{n}.uasset")), data: b.clone(), store: None })
            .collect();
        write(&dir.join(format!("{name}.utoc")), &chunks, &|_| None).unwrap();
    }

    fn ask(dir: &Path, names: &[&str]) -> Answer<Older> {
        older(&Index::game(dir, &KEY).unwrap(), dir, &KEY, &schema(), &names.iter().map(|n| format!("Marvel/Content/{n}")).collect(), &|| false)
    }

    #[test]
    fn shaders_are_the_text_of_each_object_joined() {
        let text = format!("{}{}", STANDARD.encode([7; 50]), STANDARD.encode([8; 4]));
        assert_eq!(told(&material(&[&[7; 50], &[8; 4]])), Shader { len: text.len(), print: crate::xtra_broken::fingerprint(&text) });
        // an object its class does not fit adds nothing
        let b = unfit();
        assert_eq!(told(&b).len, 0);
        // in the game's own copy that is a mistake made here, not an answer
        assert!(game_shader(&Pkg::read(&b).unwrap(), &schema()).is_err());
    }

    #[test]
    fn a_material_is_placed_by_the_copy_it_matches() {
        let tmp = tempfile::tempdir().unwrap();
        let [old, current, own] = [1u8, 2, 3].map(|n| material(&[&[n; 60]]));
        container(tmp.path(), "pakchunk0-Windows", &[("MI_A", old.clone()), ("MI_B", old.clone())]);
        container(tmp.path(), "Patch_-Windows_1.1.4228930_P", &[("MI_A", current.clone())]);
        let (a, b, c) = (told(&old), told(&current), told(&own));
        assert_eq!((built_now(&b, &b), built_now(&a, &b)), (Some(Built::Current), None));
        assert_eq!(built_now(&told(&material(&[&[1; 20]])), &b), Some(Built::Empty));
        let o = ask(tmp.path(), &["MI_A", "MI_B", "MI_C"]).unwrap();
        assert_eq!((o.built("marvel/content/mi_a", &a), o.built("/Game/MI_A", &c)), (Ok(Built::Older), Ok(Built::Elsewhere)));
        assert_eq!((o.built("/Game/MI_B", &b), o.built("/Game/MI_C", &a)), (Ok(Built::Elsewhere), Ok(Built::Elsewhere)));
        assert!(o.built("/Game/MI_D", &a).is_err(), "never asked for");
    }

    #[test]
    fn a_copy_that_cannot_be_read_leaves_elsewhere_unsaid() {
        let tmp = tempfile::tempdir().unwrap();
        let old = material(&[&[1; 60]]);
        container(tmp.path(), "pakchunk0-Windows", &[("MI_A", old.clone()), ("MI_B", old.clone())]);
        container(tmp.path(), "pakchunk1-Windows", &[("MI_A", vec![9; 200]), ("MI_C", unfit())]);
        let o = ask(tmp.path(), &["MI_A", "MI_B", "MI_C"]).unwrap();
        let (own, old) = (told(&material(&[&[3; 60]])), told(&old));
        assert_eq!(o.built("/Game/MI_A", &old), Ok(Built::Older), "a match holds whatever the others are");
        assert!(o.built("/Game/MI_A", &own).is_err() && o.built("/Game/MI_C", &own).is_err());
        assert_eq!(o.built("/Game/MI_B", &own), Ok(Built::Elsewhere));
    }

    #[test]
    fn a_game_that_changed_gives_no_answer() {
        let tmp = tempfile::tempdir().unwrap();
        container(tmp.path(), "pakchunk0-Windows", &[("MI_A", material(&[&[1; 60]]))]);
        let stock = Index::game(tmp.path(), &KEY).unwrap();
        let asked = HashSet::from(["/Game/MI_B".to_string()]);
        assert!(older(&stock, tmp.path(), &KEY, &schema(), &asked, &|| false).is_ok());
        assert_eq!(older(&stock, tmp.path(), &KEY, &schema(), &asked, &|| true).err().as_deref(), Some("stopped"));
        container(tmp.path(), "pakchunk1-Windows", &[("MI_B", material(&[&[1; 60]]))]);
        assert!(older(&stock, tmp.path(), &KEY, &schema(), &asked, &|| false).is_err(), "a container came");
        std::fs::remove_file(tmp.path().join("pakchunk1-Windows.ucas")).unwrap();
        assert!(older(&stock, tmp.path(), &KEY, &schema(), &asked, &|| false).is_err(), "and lost its payload");
    }

    #[test]
    fn a_mods_materials_are_told_in_the_order_of_their_paths() {
        let all = [("Marvel/Content/B/MI_Z", Built::Older), ("Marvel/Content/A/MI_Y", Built::Older), ("Marvel/Content/A/MI_X", Built::Empty), ("Marvel/Content/C/MI_W", Built::Elsewhere)];
        let want = Shaders { outdated: vec!["mi_y".into(), "mi_z".into()], current: vec![], elsewhere: vec!["mi_w".into()] };
        assert_eq!(fold(all.map(|(p, b)| (p.to_string(), b))), want);
    }
}
