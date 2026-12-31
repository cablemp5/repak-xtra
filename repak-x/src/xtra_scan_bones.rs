//! The scan pass's check of meshes against the game's skeletons, by the rules and with the history of the check above it.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use super::{checked, meshes_in, named, now, proven, record, said, stands, taken_before, unread_key, Done};
use crate::xtra_asset_answers::{bones, bones_of, Bones};
use crate::xtra_asset_read::Schema;
use crate::xtra_broken::{container_cl, match_key};
use crate::xtra_scan_pass::{fold, Answer, Check, Fact, Game, Loaded, Mod, Names};

type Place = (usize, u32);
type Known = Result<Arc<HashSet<String>>, String>;

pub(crate) struct Meshes<'a> {
    pub(crate) game: &'a Game,
    schema: Arc<Schema>,
    paks: PathBuf,
    /// every earlier reading, for the bones one saw in a copy since gone
    before: HashMap<String, Done>,
    known: Mutex<HashMap<Place, Arc<Mutex<Option<Known>>>>>,
}

/// The one mesh or skeleton of a package. Which of several the tool goes by is not proven.
fn only(mut all: Vec<Bones>) -> Result<Option<Bones>, String> {
    if all.len() > 1 { Err("more than one mesh or skeleton in it".into()) } else { Ok(all.pop()) }
}

/// A mesh's skeleton as the extract writes it, and its bones.
fn bound(pkg: &crate::xtra_asset_read::Pkg, schema: &Schema) -> Result<Option<(String, HashSet<String>)>, String> {
    let Some(first) = only(bones(pkg, schema)?)? else { return Ok(None) };
    let Some(skeleton) = first.skeleton else { return Ok(None) };
    let of = crate::xtra_unjudged::written_rel(skeleton.strip_prefix('/').ok_or("a skeleton without a path")?);
    Ok(Some((of, first.bones.iter().map(|b| b.to_lowercase()).collect())))
}

impl<'a> Meshes<'a> {
    pub(crate) fn new(game: &'a Game, paks: &Path, schema: Arc<Schema>) -> Self {
        Meshes { game, schema, paks: paks.to_path_buf(), before: super::load_done(), known: Mutex::default() }
    }

    /// The bones of the game's skeleton there, read once however many meshes are bound to it.
    fn skeleton(&self, at: Place, names: &Names) -> Known {
        let slot = self.known.lock().unwrap_or_else(|e| e.into_inner()).entry(at).or_default().clone();
        let mut slot = slot.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(b) = &*slot {
            return b.clone();
        }
        let read = || {
            let bytes = self.game.read(at, false).ok_or("the game's skeleton could not be read")?;
            let of = only(bones_of(&names.read(&bytes)?, &self.schema, true)?)?.filter(|b| b.skeleton.is_none() && !b.bones.is_empty()).ok_or("the game's skeleton has no bones")?;
            Ok(Arc::new(of.bones.iter().map(|b| b.to_lowercase()).collect::<HashSet<_>>()))
        };
        let b = read();
        // while an object is still to be looked for the answer is not final
        if names.told() {
            *slot = Some(b.clone());
        }
        b
    }

    /// Which of the bones an older copy of the skeleton has, with its container. An error when none does and one could not be read.
    fn had_once(&self, skeleton: &str, newest: Place, lacks: &HashSet<String>, names: &Names) -> Result<Vec<(String, String)>, String> {
        let all = self.game.index.containers();
        let id = all[newest.0].chunk_id(newest.1).ok_or("the game's skeleton has no id")?;
        let build = (self.game.builds)(&match_key(&format!("{skeleton}.uasset"))).ok_or("the game's file list has a gap")?;
        let mut older: Vec<usize> = (0..all.len()).filter(|&i| container_cl(all[i].utoc()).unwrap_or(0) < build).collect();
        older.sort_by_key(|&i| all[i].utoc());
        let mut unread = None;
        for i in older {
            let Some(entry) = all[i].entry_of(&id) else { continue };
            match self.skeleton((i, entry), names) {
                Ok(bones) => {
                    let took: Vec<_> = lacks.intersection(&bones).map(|b| (b.clone(), named(all[i].utoc()))).collect();
                    if !took.is_empty() {
                        return Ok(took);
                    }
                }
                Err(why) => unread = Some(why),
            }
        }
        unread.map_or(Ok(Vec::new()), Err)
    }

    fn tell(&self, m: &Mod, file: usize, p: &Loaded, names: &Names) -> Result<Fact, String> {
        let Some((skeleton, mine)) = bound(&names.read(p.bytes())?, &self.schema)? else { return Ok(Fact::Current) };
        let path = format!("{skeleton}.uasset");
        if m.has(&match_key(&path)) {
            return Ok(Fact::Current); // bound to the mod's own
        }
        let at = self.game.place(&path).ok_or("the game has no such skeleton")?;
        let have = self.skeleton(at, names)?;
        let lacks: HashSet<String> = mine.difference(&have).cloned().collect();
        if lacks.is_empty() {
            return Ok(Fact::Fits(skeleton));
        }
        let took = self.had_once(&skeleton, at, &lacks, names)?;
        let took = proven(took, &lacks, &skeleton, &taken_before(&self.before, &m.utoc), |c| stands(&self.paks, c));
        let name = crate::xtra_niagara::package_rel(m.raw(file));
        Ok(if took.is_empty() { Fact::Fits(skeleton) } else { Fact::Over(format!("{}: {} of its {} bones", name.rsplit('/').next().unwrap_or_default(), took.len(), mine.len())) })
    }
}

impl Check for Meshes<'_> {
    fn name(&self) -> &'static str {
        "meshes"
    }
    fn wants(&self, m: &Mod) -> Result<Vec<usize>, String> {
        Ok((0..m.len()).filter(|&f| !meshes_in(&[m.raw(f).to_string()]).is_empty()).collect())
    }
    fn look(&self, m: &Mod, seen: &[(usize, &Loaded)], names: &Names) -> Vec<Fact> {
        seen.iter().map(|(f, p)| self.tell(m, *f, p, names).unwrap_or_else(Fact::Ask)).collect()
    }
    fn fold(&self, _: &Mod, facts: &[(usize, Fact)]) -> Answer {
        let mut a = fold(facts);
        let over: Vec<String> = facts.iter().filter_map(|(_, f)| if let Fact::Over(o) = f { Some(o.clone()) } else { None }).collect();
        a.said = said(&over, 0).unwrap_or_default();
        a.skeletons = facts.iter().filter_map(|(_, f)| if let Fact::Fits(s) = f { Some(s.clone()) } else { None }).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
        a
    }
}

/// Whether the scan would read the mod's meshes: some, without a record of them or of a try that told nothing.
pub(crate) fn wanted((all, tried): (&HashMap<String, Done>, &HashMap<String, u32>), utoc: &Path, files: &[String], (build, mapping): (&str, &str)) -> bool {
    let told_nothing = || crate::xtra_vfx::files_id(utoc).is_none_or(|parts| tried.contains_key(&unread_key(utoc, crate::xtra_vfx::parser_id(), build, mapping, &parts)));
    !meshes_in(files).is_empty() && !checked(all, utoc, build) && !told_nothing()
}

/// Skeletons, each with where the game has it.
type Places = Vec<(String, (u64, u64))>;

/// Where the game has these skeletons, None when it has no place for one.
pub(crate) fn places(state: impl Fn(&str) -> Option<(u64, u64)>, skeletons: &[String]) -> Option<Places> {
    skeletons.iter().map(|s| Some((s.clone(), state(&crate::xtra_broken::match_key(&format!("{s}.uasset")))?))).collect()
}

/// Every record, with these mods' meshes all fitting: each by its files before they were read, and the skeletons they were compared with.
pub(crate) fn with_fitting(mods: Vec<(PathBuf, String, Places)>, game: u64, build: &str) -> HashMap<String, Done> {
    let (mut all, parser) = (super::load_done(), crate::xtra_vfx::parser_id());
    for (utoc, files, skeletons) in mods {
        all.insert(crate::xtra_broken::decoder_key(&utoc, parser), Done { game, files, build: build.into(), parser: parser.into(), reason: None, skeletons: Some(skeletons), taken: Vec::new(), read: now() });
    }
    all
}

/// What the current scan last found for the mod in this game: its reason, None when it was not told.
pub(crate) fn told(all: &HashMap<String, Done>, utoc: &Path, build: &str) -> Option<Option<String>> {
    record(all, utoc).filter(|d| d.build == build).map(|d| d.reason.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_package_of_more_than_one_mesh_is_left_to_the_tool() {
        let mesh = |bone: &str| Bones { skeleton: Some("/Game/SK_A_Skeleton".into()), bones: vec![bone.into()] };
        assert_eq!((only(vec![]), only(vec![mesh("Root")])), (Ok(None), Ok(Some(mesh("Root")))));
        assert!(only(vec![mesh("Root"), mesh("Tail")]).is_err(), "the second one's bones would go unsaid");
    }
}
