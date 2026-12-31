//! The scan pass's checks of Blueprints and tables, animations, and what each package is, over xtra_asset_answers.rs.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use crate::xtra_asset_answers::{built_for, class, layout, mark, Layout};
use crate::xtra_asset_read::{export, Declared, Pkg, Schema, Scripts, Stop, Target};
use crate::xtra_asset_shaders::{built_now, game_shader, older, shader, Built, Older as OlderCopies, Shader};
use crate::xtra_broken::is_package;
use crate::xtra_old_layout::ANIMATIONS;
use crate::xtra_scan_pass::{fold, spread, Answer, Check, Fact, Game, Loaded, Materials, Mod, Names, Sees};
use crate::xtra_usmap_diff::{any_moved, layout_all, unpacked, Mapping, Unpacked};

/// The mappings at `path` as the readers use them.
pub(crate) fn schema(mapping: &Mapping, scripts: &Arc<Scripts>) -> Result<Schema, String> {
    let (structs, enums) = layout_all(mapping)?;
    Ok(Schema::new(&structs, &enums, scripts.clone()))
}

fn listed(raw: &str) -> bool {
    raw.to_ascii_lowercase().ends_with(".uasset")
}

// ---- Blueprints and tables ----

/// What the game's copies of a mod's Blueprints and tables have that the mod's lack, by xtra_layout.rs's rules.
pub(crate) struct Blueprints<'a> {
    pub(crate) game: &'a Game,
    pub(crate) schema: Arc<Schema>,
    /// when an update last wrote one of the game's containers
    pub(crate) updated: u64,
    /// the older mappings on this PC, newest first
    pub(crate) older: Vec<PathBuf>,
    /// `older` with their builds, opened when a Blueprint first asks
    pub(crate) unpacked: OnceLock<Result<Vec<(u64, Unpacked)>, String>>,
    pub(crate) past: Mutex<HashMap<BTreeSet<String>, Arc<OnceLock<Past>>>>,
}

/// Each older game build with how it stored some classes. An error: one of the mappings could not be read.
type Past = Result<Vec<(u64, Arc<Schema>)>, String>;

/// Packages compared together: a class one of them declares is known to the others of its batch only, as in the current scan.
const BATCH: usize = 400;

impl Blueprints<'_> {
    /// The packages compared, in the batches they are compared in.
    fn compared(&self, m: &Mod) -> Result<Vec<Vec<usize>>, String> {
        // the current scan compares only a mod with a file named as a Blueprint: another gets no finding it would not get there
        if !(0..m.len()).any(|f| crate::named_as_blueprint(m.raw(f))) {
            return Ok(Vec::new());
        }
        let ours = (0..m.len()).filter(|&f| crate::xtra_layout::layout_package(m.raw(f)) && self.game.assets.get(m.key(f)).is_some_and(|at| *at > 0));
        // in the order the current scan reads them: of two packages with as many findings the later one is named
        let mut all: BTreeMap<String, usize> = BTreeMap::new();
        for f in ours {
            if all.insert(crate::xtra_niagara::package_rel(m.raw(f)), f).is_some() {
                return Err("two files of one package".into());
            }
        }
        Ok(all.into_values().collect::<Vec<_>>().chunks(BATCH).map(<[usize]>::to_vec).collect())
    }

    fn older_mappings(&self) -> &Result<Vec<(u64, Unpacked)>, String> {
        self.unpacked.get_or_init(|| {
            spread(&self.older, |path| Ok((crate::xtra_niagara::usmap_build(&path.to_string_lossy()).ok_or("the mappings' build is not in their name")?, unpacked(&Mapping::load(path)?)?))).into_iter().collect()
        })
    }

    /// How each older build stored what these packages are made of, worked out once for all mods made of the same.
    fn past(&self, ours: &[Result<Pkg, String>]) -> Arc<OnceLock<Past>> {
        let classes: BTreeSet<String> = ours.iter().flatten().flat_map(|p| p.exports.iter().flat_map(|e| [e.class, e.super_struct]).chain(p.imports.iter().copied()).filter(|t| matches!(t, Target::Script(_))).filter_map(|t| Some(p.name_of(t, &self.schema)?.into_owned()))).collect();
        let slot = self.past.lock().unwrap_or_else(|e| e.into_inner()).entry(classes.clone()).or_default().clone();
        slot.get_or_init(|| {
            let classes: Vec<&str> = classes.iter().map(String::as_str).collect();
            self.older_mappings().as_ref().map_err(Clone::clone)?.iter().map(|(build, u)| {
                let (structs, enums) = u.of(&classes)?;
                Ok((*build, Arc::new(Schema::new(&structs, &enums, self.schema.scripts.clone()))))
            })
            .collect()
        });
        slot
    }

    fn compare(&self, m: &Mod, seen: &[(usize, &Loaded)], names: &Names) -> Vec<Fact> {
        let theirs: Vec<_> = seen.iter().map(|(f, _)| self.game.read(self.game.place(m.raw(*f))?, true)).collect();
        let ours: Vec<Result<Pkg, String>> = seen.iter().map(|(_, p)| names.read(p.bytes())).collect();
        let theirs: Vec<Result<Pkg, String>> = theirs.iter().map(|b| names.read(b.as_ref().ok_or("the game's copy could not be read")?)).collect();
        let declared = |side: &[Result<Pkg, String>]| {
            let mut all = Declared::default();
            side.iter().flatten().for_each(|p| all.add(p, &self.schema));
            all
        };
        let (mine, games) = (declared(&ours), declared(&theirs));
        let past = OnceLock::new();
        let past = || past.get_or_init(|| {
            let of = |s: &Arc<Schema>| {
                let mut all = Declared::default();
                ours.iter().flatten().for_each(|p| all.add(p, s));
                all
            };
            self.past(&ours).get().and_then(|p| p.as_ref().ok()).map(|p| p.iter().map(|(build, s)| (*build, s.clone(), of(s))).collect::<Vec<_>>()).unwrap_or_default()
        });
        let pairs: Vec<_> = ours.iter().zip(&theirs).collect();
        spread(&pairs, |(ours, theirs)| {
            let told = || {
                let (theirs, ours) = (theirs.as_ref().map_err(Clone::clone)?, ours.as_ref().map_err(Clone::clone)?);
                let (told, passed) = layout((theirs, &games), (ours, &mine), &self.schema)?;
                let build = if passed.is_empty() || told != Layout::Found(Vec::new()) { None } else {
                    // mappings that do not read could be those of its build
                    self.older_mappings().as_ref().map_err(Clone::clone)?;
                    built_for((theirs, &games), ours, &passed, &self.schema, past())
                };
                Ok::<_, String>((told, build))
            };
            match told() {
                Ok((_, Some(build))) => Fact::Old(build),
                Ok((Layout::Nothing, _)) => Fact::Current,
                Ok((Layout::Unreadable, _)) => Fact::Unreadable,
                Ok((Layout::Found(found), _)) => Fact::Found(found),
                Err(why) => Fact::Ask(why),
            }
        })
    }
}

impl Check for Blueprints<'_> {
    fn name(&self) -> &'static str {
        "blueprints"
    }
    fn wants(&self, m: &Mod) -> Result<Vec<usize>, String> {
        Ok(self.compared(m)?.concat())
    }
    fn together(&self, m: &Mod) -> Vec<Vec<usize>> {
        self.compared(m).unwrap_or_default()
    }
    fn ahead(&self) {
        self.older_mappings();
    }
    fn look(&self, m: &Mod, seen: &[(usize, &Loaded)], names: &Names) -> Vec<Fact> {
        self.compare(m, seen, names)
    }
    fn fold(&self, m: &Mod, facts: &[(usize, Fact)]) -> Answer {
        let mut a = fold(facts);
        let name = |f: usize| crate::xtra_niagara::package_rel(m.raw(f)).rsplit('/').next().unwrap_or_default().to_string();
        let found: Vec<_> = facts.iter().filter_map(|(f, fact)| if let Fact::Found(v) = fact { Some((name(*f), v.clone())) } else { None }).collect();
        // the reason counts every package, so one not told leaves the whole of it to the current scan
        if facts.iter().any(|(_, f)| matches!(f, Fact::Ask(_))) {
            a.old = None;
            return a;
        }
        let before = crate::xtra_broken::file_stamp(&m.utoc).is_some_and(|(_, at)| at < self.updated);
        // what the game's copy has beyond the mod's says more, and is the shipped scan's own answer
        a.said = crate::xtra_layout::reason(&found, before).or_else(|| facts.iter().any(|(f, fact)| needs_its_author(&name(*f), fact)).then(|| crate::xtra_layout::OLDER_GAME.into()));
        a
    }
}

/// Whether a package is of an older game build and nothing here rebuilds it: the Mod Updater carries a KO prompt's changes onto the game's own copy.
fn needs_its_author(name: &str, fact: &Fact) -> bool {
    matches!(fact, Fact::Old(_)) && !crate::xtra_vfx::is_ko_prompt(&name.to_ascii_lowercase())
}

// ---- animations ----

/// Older mappings that store the animation classes another way than today's and than each other, found as far as asked.
#[derive(Default)]
struct Older {
    next: usize,
    found: Vec<(u64, Mapping, Arc<Schema>)>,
}

/// Whether a mod's animations are stored in an older build's layout, by xtra_old_layout.rs's rules.
pub(crate) struct Animations<'a> {
    pub(crate) game: &'a Game,
    today: (Mapping, Arc<Schema>),
    /// newest first, None: not on this PC
    paths: Vec<Option<PathBuf>>,
    older: Mutex<Older>,
    /// the mappings are of this game or an earlier one
    not_newer: bool,
}

/// The animation exports of a package, and those `schema` does not read.
fn read_animations(pkg: &Pkg, schema: &Schema) -> Result<(Vec<usize>, Vec<usize>), String> {
    let (classes, _) = ANIMATIONS.parts();
    let of = |i: &usize| {
        let c = pkg.exports[*i].class;
        !matches!(c, Target::Export(_)) && pkg.name_of(c, schema).is_some_and(|n| classes.iter().any(|c| n.starts_with(c)))
    };
    let all: Vec<usize> = (0..pkg.exports.len()).filter(of).collect();
    if all.is_empty() {
        return Err("an animation without its class's name".into());
    }
    let mut more = Declared::default();
    more.add(pkg, schema);
    let mut raw = Vec::new();
    for &i in &all {
        match export(pkg, i, schema, &more).1 {
            Ok(_) => {}
            Err(Stop::Raw(_)) => raw.push(i),
            Err(Stop::Unsure(why)) => return Err(why),
        }
    }
    Ok((all, raw))
}

/// The build whose mappings read whole what today's do not. `older`: each asked mappings' build and how many of those it leaves, newest first.
fn settled(mut older: impl Iterator<Item = Result<(u64, usize), String>>) -> Result<u64, String> {
    older.find(|o| !matches!(o, Ok((_, left)) if *left > 0)).ok_or("read by no mappings")?.map(|(build, _)| build)
}

impl<'a> Animations<'a> {
    pub(crate) fn new(game: &'a Game, paks: &Path, usmap: &Path, today: (Mapping, Arc<Schema>), paths: Vec<Option<PathBuf>>) -> Self {
        let build = crate::xtra_niagara::usmap_build(&usmap.to_string_lossy());
        let not_newer = crate::xtra_vfx::game_cl(paks).zip(build).is_some_and(|(g, u)| u <= g);
        Animations { game, today, paths, older: Mutex::default(), not_newer }
    }

    /// The `n`th older mappings worth asking.
    fn older(&self, n: usize) -> Result<Option<(u64, Arc<Schema>)>, String> {
        let mut o = self.older.lock().unwrap_or_else(|e| e.into_inner());
        while o.found.len() <= n {
            let Some(path) = self.paths.get(o.next) else { return Ok(None) };
            let path = path.as_ref().ok_or("older mappings not on this PC")?;
            let map = Mapping::load(path)?;
            let same = |other: &Mapping| any_moved(&map, other, ANIMATIONS.parts().0).is_ok_and(|moved| !moved);
            if !same(&self.today.0) && !o.found.iter().any(|(_, m, _)| same(m)) {
                let build = crate::xtra_niagara::usmap_build(&path.to_string_lossy()).ok_or("the mappings' build is not in their name")?;
                let schema = Arc::new(schema(&map, &self.today.1.scripts)?);
                o.found.push((build, map, schema));
            }
            o.next += 1;
        }
        Ok(o.found.get(n).map(|(build, _, s)| (*build, s.clone())))
    }

    /// Whether today's mappings read the game's own copy whole, or for a package only the mod has, the game's own of the same classes.
    fn proven(&self, path: &str, classes: &HashSet<String>, names: &Names) -> bool {
        let whole = |path: &str| -> Option<HashSet<String>> {
            let bytes = self.game.read(self.game.place(path)?, true)?;
            let pkg = names.read(&bytes).ok()?;
            let (all, raw) = read_animations(&pkg, &self.today.1).ok()?;
            raw.is_empty().then(|| all.iter().filter_map(|&i| Some(pkg.name_of(pkg.exports[i].class, &self.today.1)?.into_owned())).collect())
        };
        if self.game.place(path).is_some() {
            return whole(path).is_some();
        }
        let there = ANIMATIONS.parts().1.iter().map(|c| format!("{c}.uasset")).filter(|c| self.game.place(c).is_some());
        let held: Option<Vec<_>> = there.map(|c| whole(&c)).collect();
        self.not_newer && !classes.is_empty() && held.is_some_and(|h| classes.is_subset(&h.into_iter().flatten().collect()))
    }

    fn tell(&self, m: &Mod, file: usize, p: &Loaded, names: &Names) -> Result<Fact, String> {
        let pkg = names.read(p.bytes())?;
        let today = &self.today.1;
        let (_, raw) = read_animations(&pkg, today)?;
        if raw.is_empty() {
            return Ok(Fact::Current);
        }
        let older = (0..).map_while(|n| self.older(n).transpose()).map(|o| {
            let (build, schema) = o?;
            let left = read_animations(&pkg, &schema)?.1;
            Ok((build, raw.iter().filter(|i| left.contains(i)).count()))
        });
        let build = settled(older)?;
        let classes = raw.iter().filter_map(|&i| Some(pkg.name_of(pkg.exports[i].class, today)?.into_owned())).collect();
        if self.proven(m.raw(file), &classes, names) { Ok(Fact::Old(build)) } else { Err("today's mappings do not read the game's own copy".into()) }
    }
}

impl Check for Animations<'_> {
    fn name(&self) -> &'static str {
        "animations"
    }
    fn wants(&self, m: &Mod) -> Result<Vec<usize>, String> {
        // the current scan asks only a mod that names one, then goes by the class of every package
        let asked = (0..m.len()).any(|f| is_package(m.raw(f)) && crate::xtra_broken::is_animation(m.key(f)));
        Ok(if asked { (0..m.len()).filter(|&f| is_package(m.raw(f))).collect() } else { Vec::new() })
    }
    fn sees(&self, _: &Mod, _: usize, head: &Loaded) -> Result<Sees, String> {
        let pkg = Pkg::head(head.bytes()).ok_or("no header of the known shape")?;
        let class = class(&pkg, &self.today.1.scripts).ok_or("a class without a name")?;
        Ok(if ANIMATIONS.is(class) { Sees::Whole } else { Sees::Nothing })
    }
    fn look(&self, m: &Mod, seen: &[(usize, &Loaded)], names: &Names) -> Vec<Fact> {
        seen.iter().map(|(f, p)| self.tell(m, *f, p, names).unwrap_or_else(Fact::Ask)).collect()
    }
}

// ---- material shaders ----

type Copies = HashMap<(usize, u32), Arc<OnceLock<Result<Shader, String>>>>;

/// Whether a mod's materials hold the game's current shaders, an older copy's, or their maker's own, by xtra_vfx_check.rs's rules.
pub(crate) struct Shaders<'a> {
    materials: &'a Materials<'a>,
    paks: PathBuf,
    schema: Arc<Schema>,
    copies: Mutex<Copies>,
    /// the materials of all mods that only the game's older copies can place
    open: Mutex<HashSet<String>>,
    older: OnceLock<Result<OlderCopies, String>>,
}

/// A mod's answer from where each of its materials' shaders are from.
fn placed(all: Vec<(String, Result<Built, String>)>) -> Answer {
    let mut a = Answer { looked: all.len(), ..Answer::default() };
    let mut placed = Vec::new();
    for (path, built) in all {
        match built {
            Ok(b) => placed.push((path, b)),
            Err(why) => *a.asks.entry(why).or_default() += 1,
        }
    }
    let told = crate::xtra_asset_shaders::fold(placed);
    a.old_packages = told.outdated.len();
    // one material not told leaves the mod to the current scan, also with others outdated
    if a.asks.is_empty() {
        a.old = Some(!told.outdated.is_empty());
        a.kind = Some(match (told.outdated.is_empty(), told.elsewhere.is_empty(), told.current.is_empty()) {
            (false, ..) => "outdated",
            (_, false, _) => "custom",
            (.., false) => "current",
            _ => "none",
        });
    }
    a.shaders = told;
    a
}

impl<'a> Shaders<'a> {
    pub(crate) fn new(materials: &'a Materials<'a>, paks: &Path, schema: Arc<Schema>) -> Self {
        Shaders { materials, paks: paks.to_path_buf(), schema, copies: Mutex::default(), open: Mutex::default(), older: OnceLock::new() }
    }

    /// The shaders of the game's current copy, read once however many mods hold it.
    fn current(&self, path: &str) -> Result<Shader, String> {
        let at = self.materials.game.place(path).ok_or("the game has no such material")?;
        let slot = self.copies.lock().unwrap_or_else(|e| e.into_inner()).entry(at).or_default().clone();
        slot.get_or_init(|| {
            let bytes = self.materials.game.read(at, true).ok_or("the game's copy could not be read")?;
            game_shader(&Pkg::read(&bytes).ok_or("the game's copy has no header of the known shape")?, &self.schema)
        })
        .clone()
    }

    fn tell(&self, path: &str, p: &Loaded) -> Result<Fact, String> {
        let mine = shader(&Pkg::read(p.bytes()).ok_or("no header of the known shape")?, &self.schema)?;
        let built = built_now(&mine, &self.current(path)?).ok_or(mine);
        if built.is_err() {
            self.open.lock().unwrap_or_else(|e| e.into_inner()).insert(path.to_string());
        }
        Ok(Fact::Shaders(built))
    }
}

impl Check for Shaders<'_> {
    fn name(&self) -> &'static str {
        "shaders"
    }
    fn wants(&self, m: &Mod) -> Result<Vec<usize>, String> {
        // one only the mod has is its maker's own, whatever its shaders
        Ok(self.materials.wants(m)?.into_iter().filter(|&f| self.materials.game.place(m.raw(f)).is_some()).collect())
    }
    fn sees(&self, m: &Mod, file: usize, head: &Loaded) -> Result<Sees, String> {
        self.materials.sees(m, file, head)
    }
    fn look(&self, m: &Mod, seen: &[(usize, &Loaded)], _: &Names) -> Vec<Fact> {
        seen.iter().map(|(f, p)| self.tell(m.raw(*f), p).unwrap_or_else(Fact::Ask)).collect()
    }
    fn between(&self, stop: &(dyn Fn() -> bool + Sync)) {
        let open = std::mem::take(&mut *self.open.lock().unwrap_or_else(|e| e.into_inner()));
        let _ = self.older.set(older(&self.materials.game.index, &self.paks, &crate::xtra_iostore_read::aes_key(), &self.schema, &open, stop));
    }
    fn fold(&self, m: &Mod, facts: &[(usize, Fact)]) -> Answer {
        let all = facts.iter().map(|(f, fact)| {
            let built = match fact {
                Fact::Shaders(Ok(b)) => Ok(*b),
                Fact::Shaders(Err(mine)) => self.older.get().ok_or_else(|| "not looked for".to_string()).and_then(|o| o.as_ref().map_err(Clone::clone)?.built(m.raw(*f), mine)),
                Fact::Ask(why) => Err(why.clone()),
                _ => Err("not told".into()),
            };
            (crate::xtra_niagara::package_rel(m.raw(*f)), built)
        });
        placed(all.collect())
    }
}

// ---- what a package is, and whether the game can load it ----

/// Every package's class and mark, as the current scan lists them.
pub(crate) struct Marks<'a> {
    pub(crate) game: &'a Game,
    /// the game's script packages
    modules: Vec<String>,
}

impl<'a> Marks<'a> {
    pub(crate) fn new(game: &'a Game) -> Self {
        let modules: HashSet<&String> = game.scripts.values().map(|(_, module)| module).collect();
        Marks { game, modules: modules.into_iter().cloned().collect() }
    }

    fn tell(&self, p: &Loaded, names: &Names) -> Result<Fact, String> {
        let pkg = Pkg::head(p.bytes()).ok_or("no header of the known shape")?;
        let class = class(&pkg, names.scripts).unwrap_or("unknown").to_string();
        names.ask(&pkg);
        let mut theirs = None;
        let mark = mark(&pkg, names.scripts, names.moved, || {
            let Some(at) = self.game.holder(&p.chunk) else { return Ok(None) };
            theirs = Some(self.game.read(at, true).ok_or("the game's copy could not be read")?);
            Ok(theirs.as_ref().map(|b| b.to_vec()))
        })?;
        let disputed = mark == "stale" && theirs.is_some_and(|b| elsewhere(&self.modules, &pkg, &b, names));
        Ok(Fact::Marked { class, mark, disputed })
    }
}

/// Whether the game's own objects at the same paths have every class said to be gone, by its whole name in another script package.
fn elsewhere(modules: &[String], pkg: &Pkg, game: &[u8], names: &Names) -> bool {
    let Some(theirs) = Pkg::head(game) else { return false };
    // of two at one path neither is known to be the mod's, as mark() has it
    let mut at: HashMap<String, Option<usize>> = HashMap::new();
    for i in 0..theirs.exports.len() {
        at.entry(theirs.path(i)).and_modify(|t| *t = None).or_insert(Some(i));
    }
    let mut gone = pkg.exports.iter().enumerate().filter_map(|(i, e)| match e.class {
        Target::Script(id) if matches!(names.moved.get(&id), Some(None)) => Some((i, id)),
        _ => None,
    });
    gone.all(|(i, id)| {
        let Some(Target::Script(now)) = at.get(&pkg.path(i)).copied().flatten().map(|t| theirs.exports[t].class) else { return false };
        names.scripts.name(now).is_some_and(|name| modules.iter().any(|module| script_id(module, name) == id))
    })
}

/// The id of a script package's object, as the game makes it from its path.
fn script_id(module: &str, name: &str) -> u64 {
    let path: Vec<u8> = format!("{module}/{name}").replace([':', '.'], "/").to_lowercase().encode_utf16().flat_map(u16::to_le_bytes).collect();
    crate::xtra_zen::city64(&path) & (u64::MAX >> 2) | 1 << 62
}

impl Check for Marks<'_> {
    fn name(&self) -> &'static str {
        "marks"
    }
    fn wants(&self, m: &Mod) -> Result<Vec<usize>, String> {
        if !m.whole() {
            return Err("a map, or packages its list does not name".into());
        }
        Ok((0..m.len()).filter(|&f| listed(m.raw(f))).collect())
    }
    fn sees(&self, _: &Mod, _: usize, _: &Loaded) -> Result<Sees, String> {
        Ok(Sees::Head)
    }
    fn look(&self, _: &Mod, seen: &[(usize, &Loaded)], names: &Names) -> Vec<Fact> {
        seen.iter().map(|(_, p)| self.tell(p, names).unwrap_or_else(Fact::Ask)).collect()
    }
    fn fold(&self, m: &Mod, facts: &[(usize, Fact)]) -> Answer {
        let mut a = fold(facts);
        for (f, fact) in facts {
            let Fact::Marked { class, mark, disputed } = fact else { continue };
            a.classes.push((m.raw(*f).to_string(), class.clone(), mark));
            if !mark.is_empty() {
                (if *disputed { &mut a.disputed } else { &mut a.marked }).push(format!("{} {mark}", m.raw(*f)));
            }
        }
        a
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The library's mods of an older game build, by name: the shipped scan calls them fine, and this one is agreed to say so.
    pub(crate) fn of_an_older_game(path: &str) -> bool {
        let name = path.rsplit(['/', '\\']).next().unwrap_or_default().to_lowercase();
        name.starts_with("bp-panther-bots_meshcue_outline_nopg_v3") || name.starts_with("bp-reactive-flames_") && !name.starts_with("bp-reactive-flames_teamup-twins_v25_9")
    }

    #[test]
    fn a_ko_prompt_of_an_older_build_is_left_to_the_updater() {
        assert!(!needs_its_author("WBP_Battle_Kill_1026_V3", &Fact::Old(1)), "the updater rebuilds it");
        assert!(!needs_its_author("wbp_battle_kill_1026_v3.uasset", &Fact::Old(1)));
        assert!(needs_its_author("1026001_ChildBP", &Fact::Old(1)));
        assert!(needs_its_author("WBP_Battle_Hud", &Fact::Old(1)), "another widget");
        assert!(!needs_its_author("1026001_ChildBP", &Fact::Current));
    }

    #[test]
    fn an_animation_is_of_the_newest_older_build_that_reads_all_of_it() {
        assert_eq!(settled([Ok((9, 1)), Ok((8, 0)), Ok((7, 0))].into_iter()), Ok(8));
        assert_eq!(settled([Ok((9, 2)), Ok((8, 1))].into_iter()), Err("read by no mappings".into()), "one export left is not the file's layout");
        assert_eq!(settled([Ok((9, 1)), Err("not here".into()), Ok((7, 0))].into_iter()), Err("not here".into()), "never by an older one in its place");
        assert_eq!(settled([].into_iter()), Err("read by no mappings".into()));
    }

    #[test]
    fn a_mods_shaders_are_told_only_with_every_material_placed() {
        let of = |all: &[Result<Built, &str>]| {
            let a = placed(all.iter().enumerate().map(|(i, b)| (format!("MI_{i}"), b.map_err(String::from))).collect());
            (a.old, a.kind, a.old_packages)
        };
        assert_eq!(of(&[Ok(Built::Current), Ok(Built::Older), Ok(Built::Elsewhere)]), (Some(true), Some("outdated"), 1));
        assert_eq!(of(&[Ok(Built::Older), Err("unread")]), (None, None, 1), "an unread one leaves it to the current scan");
        assert_eq!(of(&[Ok(Built::Current), Ok(Built::Elsewhere)]), (Some(false), Some("custom"), 0));
        assert_eq!(of(&[Ok(Built::Current), Ok(Built::Empty)]), (Some(false), Some("current"), 0));
        assert_eq!((of(&[Ok(Built::Empty)]), of(&[])), ((Some(false), Some("none"), 0), (Some(false), Some("none"), 0)));
        let names = placed(vec![("A/MI_B".into(), Ok(Built::Older)), ("A/MI_A".into(), Ok(Built::Current))]).shaders;
        assert_eq!((names.outdated, names.current), (vec!["mi_b".to_string()], vec!["mi_a".to_string()]));
    }

    #[test]
    fn a_class_is_elsewhere_only_by_the_one_object_at_its_path() {
        use crate::xtra_asset_answers::tests::{schema, Made};
        let (scripts, modules) = (schema().scripts, vec!["/Script/Engine".to_string(), "/Script/UMG".to_string()]);
        let of = |objects: usize| {
            let mut m = Made::new("/Game/A");
            (0..objects).for_each(|_| {
                m.add("Notify", "DataTable", None, vec![0; 4]);
            });
            m.write()
        };
        // the class by the place it had before
        let old = script_id("/Script/UMG", "DataTable");
        let moved = HashMap::from([(old, None)]);
        let names = Names::new(&scripts, &moved);
        let mine = of(1);
        let mut pkg = Pkg::head(&mine).unwrap();
        pkg.exports[0].class = Target::Script(old);
        assert!(elsewhere(&modules, &pkg, &of(1), &names));
        assert!(!elsewhere(&modules, &pkg, &of(2), &names), "two at that path");
        assert!(!elsewhere(&modules[..1], &pkg, &of(1), &names), "no script package had it there");
    }

    #[test]
    fn a_script_id_is_of_the_whole_name_in_its_package() {
        assert_eq!(script_id("/Script/Engine", "Actor"), script_id("/script/engine", "ACTOR"));
        assert_ne!(script_id("/Script/Engine", "Notify_1056"), script_id("/Script/Engine", "Notify"));
        assert_eq!(script_id("/Script/Engine", "Actor") >> 62, 1);
    }
}
