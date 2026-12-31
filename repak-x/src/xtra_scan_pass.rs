//! Off unless REPAKXTRA_SCAN_PASS=1: answers Library checks from one read of each mod, beside the scan, and changes none of its answers.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use crate::xtra_asset_read::{Pkg, Room, Scripts};
use crate::xtra_asset_shaders::{Built, Shader};
use crate::xtra_broken::{is_package, match_key};
use crate::xtra_iostore_read::{aes_key, ChunkId, Container, ContainerFile, Index};
use crate::xtra_mi_layout::Age;
use crate::xtra_native_route::Systems;
use crate::xtra_scan_checks::{Animations, Blueprints, Marks, Shaders};
use crate::xtra_usmap_diff::{flat, layout_all, Enums, Mapping, Structs};
use crate::xtra_zen::{Name, Package};

const SWITCH: &str = "REPAKXTRA_SCAN_PASS";
/// Raised whenever a reader or a rule here changes what it answers: part of every answer's key.
pub(crate) const READER: u32 = 7;
/// The most package bytes held at once, whatever the number of workers.
const BYTES: usize = 256 << 20;
/// The most bytes kept for later, of the game's packages and as much again of packages waiting for a name.
const KEPT: usize = 128 << 20;
/// Read first of every package: one compression block, which holds nearly every header and most whole packages.
const BLOCK: usize = 65536;
/// The longest header taken for one. A few are held at once beside the budget, which is given out before a header's length is known.
const HEADER: u64 = 4 << 20;
/// The most an export's values are spelled into: this, and this many times its bytes, up to the last. A few bytes can stand for a wide struct of zeros.
const SPELLED: (usize, usize, usize) = (1 << 20, 64, 256 << 20);

pub(crate) fn enabled() -> bool {
    std::env::var_os(SWITCH).is_some_and(|v| v == "1")
}

// ---- the pass ----

/// What one check says of one package.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Fact {
    Current,
    /// stored in the layout of this older game build
    Old(u64),
    /// what the game's copy has that the mod's lacks
    Found(Vec<crate::xtra_layout::Finding>),
    /// the game's copy shows none of what the mod's has: the current scan says nothing of it either
    Unreadable,
    /// a mesh the game's skeleton there has every bone of
    Fits(String),
    /// a mesh with bones an update took, as the reason names it
    Over(String),
    /// its class and mark. disputed: marked for a class the game still has
    Marked { class: String, mark: &'static str, disputed: bool },
    /// where a material's shaders are from, or the shaders when only the game's older copies can tell
    Shaders(Result<Built, Shader>),
    /// not told by this pass: the current scan answers, and why
    Ask(String),
}

/// How much of a package a check needs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Sees {
    Nothing,
    Head,
    Whole,
}

/// A check answered from the pass's one read of each package.
pub(crate) trait Check: Sync {
    fn name(&self) -> &'static str;
    /// The mod's packages it may have to see (places in the mod's list), or why the current scan answers for the whole mod.
    fn wants(&self, m: &Mod) -> Result<Vec<usize>, String>;
    /// Those it compares together, held in memory at once. No two checks may group the same package.
    fn together(&self, _: &Mod) -> Vec<Vec<usize>> {
        Vec::new()
    }
    /// What nearly every group waits for, begun beside the first looks.
    fn ahead(&self) {}
    /// How much of a package it needs, by its header. An error leaves the package to the current scan.
    fn sees(&self, _: &Mod, _: usize, _: &Loaded) -> Result<Sees, String> {
        Ok(Sees::Whole)
    }
    /// A fact for each package of `seen`, in its order. Taken again when `names` was asked something not looked for yet.
    fn look(&self, m: &Mod, seen: &[(usize, &Loaded)], names: &Names) -> Vec<Fact>;
    /// Once every package of every mod is looked at and before any fold: what is asked for all of them together.
    fn between(&self, _stop: &(dyn Fn() -> bool + Sync)) {}
    fn fold(&self, _: &Mod, facts: &[(usize, Fact)]) -> Answer {
        fold(facts)
    }
}

/// A mod's opened container and what the pass knows of it before reading a package.
pub(crate) struct Mod {
    pub(crate) utoc: PathBuf,
    container: Container,
    /// its files' sizes and times before any was read
    stamps: Vec<(u64, u64)>,
    files: Vec<ContainerFile>,
    /// match_key of each file
    keys: Vec<String>,
    dated: Dated,
    /// what its numbered packages call themselves, for the name check after the scan
    names: Mutex<crate::xtra_iostore_read::Names>,
}

impl Mod {
    pub(crate) fn len(&self) -> usize {
        self.files.len()
    }
    pub(crate) fn raw(&self, file: usize) -> &str {
        &self.files[file].raw
    }
    pub(crate) fn key(&self, file: usize) -> &str {
        &self.keys[file]
    }
    /// Whether its file list names every package it has.
    pub(crate) fn named(&self) -> bool {
        let listed: HashSet<u32> = self.files.iter().filter(|f| is_package(&f.raw)).map(|f| f.entry).collect();
        (0u32..).map_while(|i| Some((i, self.container.chunk_id(i)?))).all(|(i, id)| (id[11] == crate::xtra_container_write::PACKAGE_DATA) == listed.contains(&i))
    }
    /// `named`, and none of them is a map: no check tells the others.
    pub(crate) fn whole(&self) -> bool {
        self.named() && !self.files.iter().any(|f| f.raw.to_ascii_lowercase().ends_with(".umap"))
    }
    /// How long the container's bulk data of a kind is for the package of this chunk, by its table. None when the .ucas lacks any of it.
    pub(crate) fn bulk_len(&self, package: &ChunkId, kind: u8) -> Option<u64> {
        let mut id = *package;
        id[11] = kind;
        let entry = self.container.entry_of(&id)?;
        self.container.entry_len(entry).filter(|_| self.container.holds(entry))
    }
    pub(crate) fn has(&self, key: &str) -> bool {
        self.keys.iter().any(|k| k == key)
    }
}

/// When a mod was made against the layout moves, and the older mappings that date allows (None: not on this PC).
#[derive(Clone)]
pub(crate) struct Dated {
    age: Age,
    older: Vec<Option<usize>>,
}

/// One package as every check sees it: read once, its header first and the rest when a check needs it.
pub(crate) struct Loaded {
    pub(crate) chunk: ChunkId,
    bytes: Vec<u8>,
    whole: bool,
    package: OnceLock<Result<Package, String>>,
}

impl Loaded {
    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    fn package(&self) -> Result<&Package, String> {
        self.package.get_or_init(|| Package::read(&self.bytes)).as_ref().map_err(|e| format!("package: {e}"))
    }
    /// Its bulk data map as stored.
    pub(crate) fn bulk(&self) -> Result<&[u8], String> {
        Ok(&self.package()?.bulk)
    }
}

/// The game's native objects, and where the ones a package names that it no longer has went.
pub(crate) struct Names<'a> {
    pub(crate) scripts: &'a Scripts,
    pub(crate) moved: &'a HashMap<u64, Option<u64>>,
    /// asked for, and not looked for yet: looking takes as long for one as for all, so it waits for every package
    missing: Mutex<HashSet<u64>>,
}

impl<'a> Names<'a> {
    pub(crate) fn new(scripts: &'a Scripts, moved: &'a HashMap<u64, Option<u64>>) -> Self {
        Names { scripts, moved, missing: Mutex::default() }
    }
    /// A whole package, its lost objects pointed at where they are now.
    pub(crate) fn read<'b>(&self, bytes: &'b [u8]) -> Result<Pkg<'b>, String> {
        let mut p = Pkg::read(bytes).ok_or("no header of the known shape")?;
        self.ask(&p);
        p.point(self.moved);
        Ok(p)
    }
    pub(crate) fn ask(&self, p: &Pkg) {
        let lost = p.lost(self.scripts);
        if lost.iter().any(|id| !self.moved.contains_key(id)) {
            self.missing.lock().unwrap_or_else(|e| e.into_inner()).extend(lost.into_iter().filter(|id| !self.moved.contains_key(id)));
        }
    }
    /// Whether everything asked so far is known, so an answer made with it is final.
    pub(crate) fn told(&self) -> bool {
        self.missing.lock().unwrap_or_else(|e| e.into_inner()).is_empty()
    }
}

/// Asked again and again while a run reads: whether it may not go on.
pub(crate) type Halt = Arc<dyn Fn() -> bool + Send + Sync>;

/// Told of each mod a run comes to: its place, how many there are, and its .utoc.
pub(crate) type Progress = Arc<dyn Fn(usize, usize, &Path) + Send + Sync>;

/// Whether a mod (its .utoc) is asked of a check, by the check's name.
pub(crate) type Asked = Arc<dyn Fn(&Path, &str) -> bool + Send + Sync>;

/// What a run that was stopped ends with. It answers nothing.
pub(crate) const STOPPED: &str = "stopped";

/// `stop` for one pass: once it said so it stays on. What was passed over meanwhile is not read again, so a stop taken back cannot let the pass go on.
pub(crate) fn latched(stop: impl Fn() -> bool + Send + Sync) -> impl Fn() -> bool + Send + Sync {
    let seen = AtomicBool::new(false);
    move || {
        if !seen.load(Ordering::SeqCst) && stop() {
            seen.store(true, Ordering::SeqCst);
        }
        seen.load(Ordering::SeqCst)
    }
}

/// A check's answer for one mod.
#[derive(Debug, Default, serde::Serialize)]
pub(crate) struct Answer {
    /// Some(true): in an older layout. None: the current scan answers
    pub(crate) old: Option<bool>,
    pub(crate) looked: usize,
    pub(crate) old_packages: usize,
    /// each reason the current scan answers, with how many packages gave it
    pub(crate) asks: BTreeMap<String, usize>,
    /// the reason the Library would give
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) said: Option<String>,
    /// "outdated", "custom", "current", or "none": where its materials' shaders are from
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) kind: Option<&'static str>,
    /// the bare names behind `kind`, and those of the materials in an older layout
    #[serde(skip)]
    pub(crate) shaders: crate::xtra_asset_shaders::Shaders,
    #[serde(skip)]
    pub(crate) old_materials: Vec<String>,
    /// packages with a mark, and those marked for a class the game still has
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) marked: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) disputed: Vec<String>,
    /// the game's skeletons its meshes were compared with
    #[serde(skip)]
    pub(crate) skeletons: Vec<String>,
    /// every package's class and mark
    #[serde(skip)]
    pub(crate) classes: Vec<(String, String, &'static str)>,
}

pub(crate) fn fold(facts: &[(usize, Fact)]) -> Answer {
    let mut a = Answer { looked: facts.len(), ..Answer::default() };
    for (_, f) in facts {
        let (old, ask) = match f {
            Fact::Current | Fact::Fits(_) => (false, None),
            Fact::Old(_) | Fact::Over(_) => (true, None),
            Fact::Found(all) => (!all.is_empty(), None),
            Fact::Marked { mark, .. } => (matches!(*mark, "stale" | "damaged"), None),
            Fact::Shaders(built) => (*built == Ok(Built::Older), None),
            Fact::Unreadable => (false, Some("the game's copy shows none of it")),
            Fact::Ask(why) => (false, Some(why.as_str())),
        };
        a.old_packages += usize::from(old);
        if let Some(why) = ask {
            *a.asks.entry(why.to_string()).or_default() += 1;
        }
    }
    // one package told old makes the mod old whatever the others are, "current" needs every one of them
    a.old = if a.old_packages > 0 { Some(true) } else { a.asks.is_empty().then_some(false) };
    a
}

/// Bytes in flight: a package waits until it fits, one larger than the whole budget runs alone.
struct Budget {
    total: usize,
    used: Mutex<usize>,
    freed: Condvar,
}

struct Held<'a>(&'a Budget, usize);

impl Budget {
    fn new(total: usize) -> Budget {
        Budget { total, used: Mutex::new(0), freed: Condvar::new() }
    }
    fn take(&self, bytes: usize) -> Held<'_> {
        let n = bytes.min(self.total);
        let mut used = self.used.lock().unwrap_or_else(|e| e.into_inner());
        while *used + n > self.total {
            used = self.freed.wait(used).unwrap_or_else(|e| e.into_inner());
        }
        *used += n;
        Held(self, n)
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        *self.0.used.lock().unwrap_or_else(|e| e.into_inner()) -= self.1;
        self.0.freed.notify_all();
    }
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentThread() -> isize;
    fn SetThreadPriority(thread: isize, priority: i32) -> i32;
    #[cfg(test)]
    fn GetThreadPriority(thread: isize) -> i32;
}

/// This thread gives way to what the user does, as the tool's own processes do.
fn step_back() {
    #[cfg(windows)]
    // SAFETY: the pseudo handle of this very thread, and THREAD_PRIORITY_BELOW_NORMAL
    unsafe {
        SetThreadPriority(GetCurrentThread(), -1);
    }
}

/// `work`, and every parallel part of it, on threads that give way.
pub(crate) fn quietly<R: Send>(work: impl FnOnce() -> R + Send) -> Result<R, String> {
    let pool = rayon::ThreadPoolBuilder::new().start_handler(|_| step_back()).build().map_err(|e| e.to_string())?;
    Ok(pool.install(work))
}

fn workers(items: usize) -> usize {
    std::thread::available_parallelism().map_or(4, usize::from).min(16).min(items)
}

/// `f` of each item, on threads of its own: a rayon worker that waits for the budget could steal the job it waits for.
pub(crate) fn spread<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    fan(items, workers(items.len()), step_back, f)
}

/// `f` of each file, in order, for looks at the disk somebody waits on: past four threads they gain nothing.
pub(crate) fn look<T: Sync, R: Send>(files: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    fan(files, 4, || (), f)
}

fn fan<T: Sync, R: Send>(items: &[T], most: usize, begin: fn(), f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let workers = most.min(items.len());
    let mut done: Vec<(usize, R)> = std::thread::scope(|pool| {
        let run = || {
            begin();
            let mut out = Vec::new();
            loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(item) = items.get(i) else { return out };
                out.push((i, f(item)));
            }
        };
        let threads: Vec<_> = (0..workers).map(|_| pool.spawn(run)).collect();
        threads.into_iter().flat_map(|t| t.join().unwrap_or_else(|e| std::panic::resume_unwind(e))).collect()
    });
    done.sort_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, r)| r).collect()
}

const CHANGED: &str = "its files changed while they were read";

/// Why the current scan answers for a whole mod, before any of its packages is read.
fn open(utoc: &Path, dated: Dated) -> Result<Mod, String> {
    let main = crate::xtra_vfx_names::main_file(utoc)?;
    let listed = crate::xtra_details_direct::pak_list(&main)?;
    // packages in the .pak half are read by the tool only
    if listed.files.iter().any(|f| is_package(&f.path)) {
        return Err("packages in the .pak half".into());
    }
    let stamps = crate::xtra_iostore_read::generation(utoc)?;
    let container = Container::open(utoc, &aes_key())?;
    container.unique_entries().ok_or("two files share an id")?;
    let files = container.files().ok_or("a damaged file list")?;
    if files.is_empty() {
        return Err("no file list".into());
    }
    let keys = files.iter().map(|f| match_key(&f.raw)).collect();
    let container = container.keep_open().ok_or(CHANGED)?;
    Ok(Mod { utoc: utoc.to_path_buf(), container, stamps, files, keys, dated, names: Mutex::default() })
}

/// A unit of this many packages is looked at first: taken last, one thread would still be at it when the others are done.
const LONG: usize = 32;

/// Packages held and looked at together, of one mod. Most are of one package.
struct Unit {
    of: usize,
    files: Vec<usize>,
}

/// What a unit gave: each check's facts, the lost objects not looked for yet, and its packages when they are kept for the look after that.
struct Looked {
    facts: Vec<Vec<(usize, Fact)>>,
    missing: HashSet<u64>,
    kept: Mutex<Option<Vec<Option<Loaded>>>>,
}

/// One pass over a library: what each check wants of each mod, and what it read so far.
struct Pass<'a> {
    checks: &'a [&'a dyn Check],
    budget: Budget,
    key: [u8; 32],
    /// packages, those read whole, and bytes
    read: [AtomicUsize; 3],
    parked: AtomicUsize,
}

impl<'a> Pass<'a> {
    /// The first block of a package, more when its header is longer.
    fn head(&self, m: &Mod, file: usize) -> Option<Loaded> {
        let entry = m.files[file].entry;
        let len = m.container.entry_len(entry)?;
        let mut bytes = m.container.read_entry_range(entry, 0, len.min(BLOCK as u64), &self.key)?;
        let header = u64::from(u32::from_le_bytes(bytes.get(4..8)?.try_into().ok()?));
        let have = bytes.len() as u64;
        if header > HEADER {
            return None;
        }
        if header > have && header <= len {
            bytes.extend(m.container.read_entry_range(entry, have, header.next_multiple_of(BLOCK as u64).min(len) - have, &self.key)?);
        }
        if crate::xtra_iostore_read::numbered_package(&m.files[file].raw) {
            if let Some(name) = crate::xtra_iostore_read::package_name(&bytes) {
                m.names.lock().unwrap_or_else(|e| e.into_inner()).insert((0, entry), name);
            }
        }
        self.read[0].fetch_add(1, Ordering::Relaxed);
        self.read[2].fetch_add(bytes.len(), Ordering::Relaxed);
        Some(Loaded { chunk: m.container.chunk_id(entry)?, whole: bytes.len() as u64 == len, bytes, package: OnceLock::new() })
    }

    fn rest(&self, m: &Mod, file: usize, p: &mut Loaded) -> Option<()> {
        let entry = m.files[file].entry;
        let have = p.bytes.len() as u64;
        let more = m.container.read_entry_range(entry, have, m.container.entry_len(entry)? - have, &self.key)?;
        self.read[1].fetch_add(1, Ordering::Relaxed);
        self.read[2].fetch_add(more.len(), Ordering::Relaxed);
        p.bytes.extend(more);
        p.whole = true;
        Some(())
    }

    /// A unit's packages, each as far as a check needs it, and their share of the budget. None of a group past the whole budget: it cannot be read in parts, so the current scan answers.
    fn load(&self, m: &Mod, u: &Unit, wanted: &[HashSet<usize>]) -> (Vec<Option<Loaded>>, Held<'_>) {
        let len = |f: usize| m.container.entry_len(m.files[f].entry).and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
        if u.files.len() > 1 && u.files.iter().fold(0, |all: usize, &f| all.saturating_add(len(f).saturating_mul(3))) > self.budget.total {
            return (u.files.iter().map(|_| None).collect(), self.budget.take(0));
        }
        let held = self.budget.take(u.files.iter().map(|&f| len(f).min(BLOCK)).sum());
        let mut all: Vec<Option<Loaded>> = u.files.iter().map(|&f| self.head(m, f)).collect();
        let whole = |f: usize, p: &Loaded| self.checks.iter().zip(wanted).any(|(c, w)| w.contains(&f) && c.sees(m, f, p) == Ok(Sees::Whole));
        let needs: Vec<bool> = u.files.iter().zip(&all).map(|(&f, p)| p.as_ref().is_some_and(|p| whole(f, p))).collect();
        // given back before more is asked for, so two units never wait for each other
        drop(held);
        // the bytes, their parsed copy, and the readings of them
        let held = self.budget.take(u.files.iter().zip(&all).zip(&needs).map(|((&f, p), whole)| if *whole { len(f).saturating_mul(3) } else { p.as_ref().map_or(0, |p| p.bytes.len()) }).sum());
        for ((&f, p), needs) in u.files.iter().zip(&mut all).zip(needs) {
            if let Some(p) = p.as_mut().filter(|p| needs && !p.whole) {
                // cut short it stays a header, which no check takes for the whole
                let _ = self.rest(m, f, p);
            }
        }
        (all, held)
    }

    fn look(&self, m: &Mod, u: &Unit, wanted: &[HashSet<usize>], loaded: &[Option<Loaded>], names: &Names) -> Vec<Vec<(usize, Fact)>> {
        self.checks
            .iter()
            .zip(wanted)
            .map(|(check, wanted)| {
                let (mut slots, mut seen) = (Vec::new(), Vec::new());
                for (&f, p) in u.files.iter().zip(loaded).filter(|(f, _)| wanted.contains(f)) {
                    let sees = p.as_ref().ok_or_else(|| "could not be read".to_string()).and_then(|p| Ok((p, check.sees(m, f, p)?)));
                    match sees {
                        Ok((_, Sees::Nothing)) => {}
                        Ok((p, Sees::Whole)) if !p.whole => slots.push((f, Some(Fact::Ask("could not be read".into())))),
                        Ok((p, _)) => {
                            slots.push((f, None));
                            seen.push((f, p));
                        }
                        Err(why) => slots.push((f, Some(Fact::Ask(why)))),
                    }
                }
                let mut told = if seen.is_empty() { Vec::new() } else { check.look(m, &seen, names) }.into_iter();
                slots.into_iter().map(|(f, fact)| (f, fact.or_else(|| told.next()).unwrap_or_else(|| Fact::Ask("not told".into())))).collect()
            })
            .collect()
    }

    fn unit(&self, m: &Mod, u: &Unit, wanted: &[HashSet<usize>], kept: Option<Vec<Option<Loaded>>>, names: &Names) -> Looked {
        let size = |all: &[Option<Loaded>]| all.iter().flatten().map(|p| p.bytes.len()).sum::<usize>();
        let (loaded, _held) = match kept {
            Some(all) => {
                self.parked.fetch_sub(size(&all), Ordering::Relaxed);
                (all, None)
            }
            None => {
                let (all, held) = self.load(m, u, wanted);
                (all, Some(held))
            }
        };
        let facts = self.look(m, u, wanted, &loaded, names);
        let missing = std::mem::take(&mut *names.missing.lock().unwrap_or_else(|e| e.into_inner()));
        if missing.is_empty() {
            return Looked { facts, missing, kept: Mutex::default() };
        }
        let n = size(&loaded);
        let fits = self.parked.fetch_add(n, Ordering::Relaxed) + n <= KEPT;
        if !fits {
            self.parked.fetch_sub(n, Ordering::Relaxed);
        }
        Looked { facts: Vec::new(), missing, kept: Mutex::new(fits.then_some(loaded)) }
    }
}

/// Every check's answer for every mod, in the order given. An error: `stop` said so. One not `asked` reads nothing and tells nothing. `moved`: the lost objects looked for before, and then these too.
pub(crate) fn run(mods: &[(PathBuf, Dated)], checks: &[&dyn Check], asked: &Asked, scripts: &Scripts, moved: &mut HashMap<u64, Option<u64>>, stop: &Halt, reading: &Progress) -> Result<Vec<Result<Vec<Answer>, String>>, String> {
    let clock = std::time::Instant::now();
    let mut phases = Vec::new();
    let mut phase = |what: &str| phases.push(format!("{what} {:.2}", clock.elapsed().as_secs_f32()));
    let stop = latched(&**stop);
    let going = || if stop() { Err(STOPPED.to_string()) } else { Ok(()) };
    let mut opened = spread(mods, |(utoc, dated)| {
        going()?;
        let m = open(utoc, dated.clone())?;
        let wants: Vec<Result<HashSet<usize>, String>> = checks.iter().map(|c| if asked(utoc, c.name()) { Ok(c.wants(&m)?.into_iter().collect()) } else { Err("not asked".into()) }).collect();
        let groups: Vec<Vec<usize>> = checks.iter().zip(&wants).filter(|(_, w)| w.is_ok()).flat_map(|(c, _)| c.together(&m)).collect();
        Ok::<_, String>((m, wants, groups))
    });
    // every package any check wants, once, of all mods together so one large mod does not hold a worker while others idle
    let (mut units, mut wanted, mut grouped) = (Vec::new(), Vec::new(), 0);
    for (of, o) in opened.iter().enumerate() {
        let Ok((_, wants, groups)) = o else {
            wanted.push(Vec::new());
            continue;
        };
        let mut left: BTreeSet<usize> = wants.iter().flatten().flatten().copied().collect();
        grouped += groups.len();
        for files in groups {
            files.iter().for_each(|f| assert!(left.remove(f), "a package in two groups"));
            units.push(Unit { of, files: files.clone() });
        }
        units.extend(left.into_iter().map(|f| Unit { of, files: vec![f] }));
        wanted.push(wants.iter().map(|w| w.clone().unwrap_or_default()).collect());
    }
    going()?;
    phase("opened");
    let pass = Pass { checks, budget: Budget::new(BYTES), key: aes_key(), read: Default::default(), parked: AtomicUsize::new(0) };
    let mut facts: Vec<Vec<Vec<(usize, Fact)>>> = units.iter().map(|_| Vec::new()).collect();
    let mut left: Vec<(usize, Mutex<Option<Vec<Option<Loaded>>>>)> = (0..units.len()).map(|u| (u, Mutex::default())).collect();
    left.sort_by_key(|(u, _)| std::cmp::Reverse(Some(units[*u].files.len()).filter(|n| *n >= LONG)));
    let mut again = Vec::new();
    let (begun, told): (AtomicUsize, Vec<AtomicBool>) = (AtomicUsize::new(0), mods.iter().map(|_| AtomicBool::new(false)).collect());
    // a scan of a few new mods may ask for none of it
    let mut ahead = grouped > workers(usize::MAX);
    // a look that names an object the game lost waits here until all of those are known, and only those looks do
    while !left.is_empty() {
        let look = |(u, kept): &(usize, Mutex<Option<Vec<Option<Loaded>>>>)| {
            if stop() {
                return None;
            }
            let unit = &units[*u];
            let Ok((m, ..)) = &opened[unit.of] else { return None };
            if !told[unit.of].swap(true, Ordering::Relaxed) {
                reading(begun.fetch_add(1, Ordering::Relaxed), mods.len(), &m.utoc);
            }
            let kept = kept.lock().unwrap_or_else(|e| e.into_inner()).take();
            Some(pass.unit(m, unit, &wanted[unit.of], kept, &Names::new(scripts, moved)))
        };
        let looked = std::thread::scope(|s| {
            if std::mem::take(&mut ahead) {
                checks.iter().for_each(|c| drop(s.spawn(|| { step_back(); c.ahead() })));
            }
            spread(&left, look)
        });
        going()?;
        let mut missing = BTreeSet::new();
        let was = std::mem::take(&mut left);
        for ((u, _), l) in was.into_iter().zip(looked) {
            // one not read is told by nobody: without this it would count as nothing found
            let l = l.ok_or(STOPPED)?;
            if l.missing.is_empty() {
                facts[u] = l.facts;
            } else {
                missing.extend(l.missing);
                left.push((u, l.kept));
            }
        }
        again.push(left.len());
        phase("looked");
        moved.extend(scripts.moved_unless(&missing.into_iter().collect::<Vec<_>>(), &stop).ok_or(STOPPED)?);
        phase("lost classes");
    }
    // nothing more is read of them: they can be replaced again
    opened.iter_mut().flatten().for_each(|(m, ..)| m.container.close());
    checks.iter().for_each(|c| c.between(&stop));
    going()?;
    phase("older copies");
    let [packages, whole, bytes] = pass.read.map(AtomicUsize::into_inner);
    said(&format!("{packages} packages of mods read, {whole} past their first block, {} MB; looks taken again {again:?}", bytes >> 20));
    let mut by_mod: Vec<_> = opened.iter().map(|o| (o, checks.iter().map(|_| Vec::new()).collect::<Vec<Vec<(usize, Fact)>>>())).collect();
    for (unit, found) in units.iter().zip(facts) {
        for (all, more) in by_mod[unit.of].1.iter_mut().zip(found) {
            all.extend(more);
        }
    }
    let answers = spread(&by_mod, |(o, facts)| {
            let (m, wants, _) = o.as_ref().map_err(Clone::clone)?;
            // an answer is of the files as they were opened, never of ones put in their place since
            if crate::xtra_iostore_read::generation(&m.utoc).ok().as_ref() != Some(&m.stamps) {
                return Err(CHANGED.into());
            }
            crate::xtra_vfx_names::note(&m.utoc, &m.stamps, std::mem::take(&mut *m.names.lock().unwrap_or_else(|e| e.into_inner())));
            Ok(facts
                .iter()
                .zip(wants)
                .zip(checks)
                .map(|((facts, want), check)| match want {
                    Err(why) => Answer { asks: [(why.clone(), 1)].into(), ..Answer::default() },
                    Ok(_) => check.fold(m, facts),
                })
                .collect())
        });
    phase("folded");
    said(&format!("seconds at the end of each step: {}", phases.join(", ")));
    Ok(answers)
}

fn said(line: &str) {
    log::info!("[scan pass] {line}");
    #[cfg(test)]
    eprintln!("{line}");
}

// ---- what every mod shares ----

/// The game's own containers, script classes, and package list, opened once.
pub(crate) struct Game {
    pub(crate) index: Arc<Index>,
    /// its containers with their files open, for this pass only
    open: Vec<OnceLock<Option<Container>>>,
    /// (class, module) of each script class
    pub(crate) scripts: HashMap<u64, (String, String)>,
    pub(crate) names: Arc<Scripts>,
    pub(crate) assets: Arc<crate::xtra_broken::GameAssets>,
    /// the patch that last wrote a package
    pub(crate) builds: Box<dyn Fn(&str) -> Option<u64> + Send + Sync>,
    paks: PathBuf,
    /// global.utoc's files, which the names were read from
    global: Vec<(u64, u64)>,
    /// each container's files as they were opened: which container holds a package tells whether an update rewrote it
    stamps: Vec<Vec<(u64, u64)>>,
    /// the packages kept for the next check or mod that compares with them
    kept: Mutex<HashMap<(usize, u32), Kept>>,
    room: AtomicUsize,
    /// packages and bytes read
    read: [AtomicUsize; 2],
}

type Kept = Arc<Mutex<Option<Arc<Vec<u8>>>>>;


impl Game {
    pub(crate) fn open(paks: &Path) -> Result<Game, String> {
        let key = aes_key();
        // before anything is read of them: same() compares with it at the end
        let generation = crate::xtra_iostore_read::game_generation(paks, true)?;
        // it holds the names, and is not among the index's
        let global = generation.iter().find(|(p, _)| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("global.utoc"))).ok_or("the game's names have no container")?.1.clone();
        let at = lap();
        let told = |step: &'static str| at(step);
        // none of them needs another, and each is mostly one thread's work
        let ((index, scripts), (assets, names)) = rayon::join(
            || rayon::join(|| Index::stock(paks, &key).inspect(|_| told("game index")), || crate::xtra_native_route::classes(paks, &key).inspect(|_| told("game classes"))),
            || rayon::join(
                || {
                    let assets = crate::xtra_broken::game_assets(paks).filter(crate::xtra_broken::whole_list)?;
                    let builds = crate::xtra_broken::package_builds(paks)?;
                    told("game file list");
                    Some((assets, builds))
                },
                || crate::xtra_native_route::natives(paks, &key).inspect(|_| told("game names")),
            ),
        );
        let index = index?;
        // from here on a chunk no container names is one the game does not have, never one that could not be looked up
        if let Some(c) = index.containers().iter().find(|c| c.unique_entries().is_none()) {
            return Err(format!("{} could not be listed", c.utoc().display()));
        }
        let stamps: Vec<_> = index.containers().iter().map(|c| crate::xtra_iostore_read::generation(c.utoc())).collect::<Result<_, _>>()?;
        let scripts = scripts.ok_or("the game's class names could not be read")?;
        let (assets, builds) = assets.ok_or("the game's file list has a gap")?;
        let (names, builds) = (names?, Box::new(builds));
        let open = stamps.iter().map(|_| OnceLock::new()).collect();
        Ok(Game { index, open, scripts, names, assets, builds, paks: paks.to_path_buf(), global, stamps, kept: Mutex::default(), room: AtomicUsize::new(0), read: Default::default() })
    }

    /// Where the game has the package of this path.
    pub(crate) fn place(&self, path: &str) -> Option<(usize, u32)> {
        self.index.place(path)
    }

    /// A package of the game's. `keep`: others compare with it too, so it is read once while there is room for it.
    pub(crate) fn read(&self, at: (usize, u32), keep: bool) -> Option<Arc<Vec<u8>>> {
        let slot = self.kept.lock().unwrap_or_else(|e| e.into_inner()).entry(at).or_default().clone();
        let mut slot = slot.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(b) = &*slot {
            return Some(b.clone());
        }
        let container = self.open[at.0].get_or_init(|| self.index.containers()[at.0].keep_open()).as_ref()?;
        let bytes = Arc::new(container.read_entry(at.1, &aes_key())?);
        self.read[0].fetch_add(1, Ordering::Relaxed);
        self.read[1].fetch_add(bytes.len(), Ordering::Relaxed);
        if keep && self.room.fetch_add(bytes.len(), Ordering::Relaxed) < KEPT {
            *slot = Some(bytes.clone());
        }
        Some(bytes)
    }

    /// Whether the game's containers are still the files they were when it was opened.
    fn same(&self) -> bool {
        let index = self.index.containers().iter().zip(&self.stamps).all(|(c, s)| crate::xtra_iostore_read::generation(c.utoc()).ok().as_ref() == Some(s));
        index && crate::xtra_iostore_read::generation(&self.paks.join("global.utoc")).is_ok_and(|now| now == self.global)
    }

    /// The newest container that holds a chunk, and its place there.
    pub(crate) fn holder(&self, id: &ChunkId) -> Option<(usize, u32)> {
        self.index.containers().iter().enumerate().rev().find_map(|(i, c)| Some((i, c.entry_of(id)?)))
    }

}

fn short(key: &str) -> &str {
    key.rsplit('/').next().unwrap_or(key)
}

// ---- effects ----

/// Whether today's mappings read every Niagara system the game also has. A raw one only asks: older mappings have to tell what it is.
pub(crate) struct Effects<'a> {
    pub(crate) game: &'a Game,
    pub(crate) systems: Systems,
}

impl Check for Effects<'_> {
    fn name(&self) -> &'static str {
        "effects"
    }
    fn wants(&self, m: &Mod) -> Result<Vec<usize>, String> {
        Ok((0..m.files.len()).filter(|&i| short(&m.keys[i]).starts_with("ns_") && m.files[i].raw.to_ascii_lowercase().ends_with(".uasset") && self.game.assets.contains_key(&m.keys[i])).collect())
    }
    fn look(&self, _: &Mod, seen: &[(usize, &Loaded)], _: &Names) -> Vec<Fact> {
        let tell = |p: &Loaded| match self.systems.raw(&p.bytes, &self.game.scripts) {
            Ok((_, raw)) if raw.is_empty() => Fact::Current,
            Ok(_) => Fact::Ask("unread exports".into()),
            Err(e) => Fact::Ask(e),
        };
        seen.iter().map(|(_, p)| tell(p)).collect()
    }
}

// ---- how a material instance is stored ----

const MATERIAL: &str = "MaterialInstanceConstant";
const OVERRIDES: &str = "MaterialInstanceBasePropertyOverrides";
/// The one class found beside a material in its package: notes from an import, never overrides.
const USER_DATA: &str = "DatasmithAssetUserData";
/// Read by the tool as a flag, the material's index when it is set, then its fields.
const NANITE: &str = "MaterialOverrideNanite";
/// The package flag of values stored by the mappings' order. Without it each value names itself and its type.
const UNVERSIONED: u32 = 0x2000;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Ty {
    Bool,
    Byte,
    Word,
    Float,
    Double,
    Name,
    Object,
    Objects,
    Enum(Vec<(u64, Arc<str>)>),
    Guid,
    Color,
    Vector4,
    Struct(usize),
    Structs(usize),
    Nanite(usize),
    /// read by the tool in a way not proven here
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Prop {
    name: String,
    text: String,
    ty: Ty,
}

/// A struct's properties by their index, None where the mappings name none.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Shape {
    name: String,
    props: Vec<Option<Prop>>,
}

/// How a class and everything it holds is stored. Two mappings with equal layouts read every file the same.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Layout(Vec<Shape>);

fn inside<'a>(t: &'a str, open: &str, close: &str) -> Option<&'a str> {
    t.strip_prefix(open)?.strip_suffix(close)
}

impl Layout {
    fn of(class: &str, structs: &Structs, enums: &Enums) -> Result<Layout, String> {
        // the tool finds a struct by its name in any case, so one of two that differ only in case is not read here
        let mut cased: HashMap<String, usize> = HashMap::new();
        structs.keys().for_each(|k| *cased.entry(k.to_lowercase()).or_default() += 1);
        let mut names = vec![class.to_string()];
        let mut shapes = Vec::new();
        while let Some(name) = names.get(shapes.len()).cloned() {
            whole_chain(structs, &name)?;
            let fields = flat(structs, &name);
            let mut place = |s: &str| -> Option<usize> {
                if (s != NANITE && crate::xtra_native_route::CUSTOM.contains(&s)) || cased.get(&s.to_lowercase()) != Some(&1) || whole_chain(structs, s).is_err() {
                    return None;
                }
                Some(names.iter().position(|n| n == s).unwrap_or_else(|| {
                    names.push(s.to_string());
                    names.len() - 1
                }))
            };
            let mut props: Vec<Option<Prop>> = Vec::new();
            let mut order: Vec<(&u32, &(String, String))> = fields.iter().collect();
            order.sort_by_key(|(i, _)| **i);
            for (i, (name, t)) in order {
                let ty = match t.as_str() {
                    _ if name.ends_with(']') => Ty::Other,
                    "Bool" => Ty::Bool,
                    "Byte" => Ty::Byte,
                    "Int" | "UInt32" => Ty::Word,
                    "Float" => Ty::Float,
                    "Double" => Ty::Double,
                    "Name" => Ty::Name,
                    "Object" => Ty::Object,
                    "Array<Object>" => Ty::Objects,
                    "Struct<Guid>" => Ty::Guid,
                    "Struct<LinearColor>" => Ty::Color,
                    "Struct<Vector4d>" => Ty::Vector4,
                    t => {
                        if let Some(e) = inside(t, "Enum<", ">") {
                            enums.get(e).map_or(Ty::Other, |m| Ty::Enum(m.clone()))
                        } else if inside(t, "Struct<", ">") == Some(NANITE) {
                            place(NANITE).map_or(Ty::Other, Ty::Nanite)
                        } else if let Some(s) = inside(t, "Array<Struct<", ">>").filter(|s| *s != NANITE) {
                            place(s).map_or(Ty::Other, Ty::Structs)
                        } else if let Some(s) = inside(t, "Struct<", ">") {
                            place(s).map_or(Ty::Other, Ty::Struct)
                        } else {
                            Ty::Other
                        }
                    }
                };
                props.resize_with(*i as usize, || None);
                props.push(Some(Prop { name: name.clone(), text: t.clone(), ty }));
            }
            shapes.push(Shape { name, props });
        }
        Ok(Layout(shapes))
    }

}

/// The struct and every parent it names are in the mappings (flat() stops quietly at a missing one).
fn whole_chain(structs: &Structs, name: &str) -> Result<(), String> {
    let mut seen = HashSet::new();
    let mut at = Some(name);
    while let Some(n) = at {
        if !seen.insert(n) {
            return Err(format!("{name} is its own parent"));
        }
        at = structs.get(n).ok_or_else(|| format!("no {n} in the mappings"))?.0.as_deref();
    }
    Ok(())
}

// ---- reading one export ----

/// A stored value whose name and type lie beside it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Named {
    /// its bytes
    Raw(Vec<u8>),
    Name(String),
    /// its struct's name and what it holds
    Struct(String, Tags),
    List(Vec<Named>),
}

/// Each value's name, its type, and itself.
pub(crate) type Tags = Vec<(String, String, Named)>;

pub(crate) fn tag<'a>(tags: &'a Tags, name: &str) -> Option<&'a Named> {
    tags.iter().find(|t| t.0 == name).map(|t| &t.2)
}

/// Why an export was not read whole.
#[derive(Debug, PartialEq)]
enum Stop {
    /// the tool certainly gives up on it as well
    Raw,
    /// what the tool makes of it is not proven
    Unsure(&'static str),
}

/// The overrides a material holds, by property name and value: a zero-marked value equals a stored zero.
#[derive(Clone, Debug, Default, PartialEq)]
struct Overrides {
    values: Vec<(String, Vec<u8>)>,
    /// one of them is spelled by the tool in a way not proven here
    unsure: bool,
}

/// One export's values, each with its name, type, and zero mark, then where the bytes after them begin.
#[derive(Debug, PartialEq)]
struct Read {
    values: Vec<u8>,
    rest: usize,
    overrides: Option<Overrides>,
}

struct Cursor<'a> {
    b: &'a [u8],
    o: usize,
    names: &'a [Name],
    layout: &'a Layout,
    out: Vec<u8>,
    /// the first thing whose handling is not proven: a later certain stop still counts, since the bytes stay in step
    doubt: Option<&'static str>,
    overrides: Option<Overrides>,
    /// for the values that name themselves: a few bytes can stand for a long name
    room: Room,
}

impl<'a> Cursor<'a> {
    /// Before `n` bytes are copied out of the package.
    fn keep(&mut self, n: usize) -> Result<(), Stop> {
        self.room.take(n).map_err(Stop::Unsure)
    }

    fn spelled(&mut self, (text, n): (&str, u32)) -> Result<String, Stop> {
        self.keep(text.len() + 11)?; // and its number
        Ok(if n == 0 { text.to_string() } else { format!("{text}_{}", n - 1) })
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], Stop> {
        let s = self.o.checked_add(n).and_then(|e| self.b.get(self.o..e)).ok_or(Stop::Raw)?;
        self.o += n;
        Ok(s)
    }
    fn u16(&mut self) -> Result<u16, Stop> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Result<u32, Stop> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    /// An array's length: a negative one, or one larger than the bytes left, stops the tool.
    fn count(&mut self) -> Result<usize, Stop> {
        let n = self.u32()? as usize;
        if n > self.b.len() - self.o { Err(Stop::Raw) } else { Ok(n) }
    }
    fn text(&mut self, t: &str) {
        self.out.extend((t.len() as u64).to_le_bytes());
        self.out.extend(t.as_bytes());
    }
    fn float(&mut self, zero: bool) -> Result<(), Stop> {
        let v = if zero { 0 } else { self.u32()? };
        self.out.extend(if f32::from_bits(v).is_nan() { f32::NAN.to_bits() } else { v }.to_le_bytes());
        Ok(())
    }
    fn double(&mut self) -> Result<(), Stop> {
        let b = self.take(8)?;
        let v = f64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]);
        self.out.extend(if v.is_nan() { f64::NAN } else { v }.to_bits().to_le_bytes());
        Ok(())
    }

    /// A struct's properties by its own header. `each` gets every property's name and where its value is in `out`.
    fn shape(&mut self, at: usize, depth: u32, mut each: Option<&mut Vec<(String, std::ops::Range<usize>)>>) -> Result<(), Stop> {
        if depth > 32 {
            return Err(Stop::Unsure("nested too deep"));
        }
        let (mut frags, mut marks) = (Vec::new(), 0usize);
        loop {
            let h = self.u16()?;
            frags.push(h);
            if h & 128 != 0 {
                marks += usize::from(h >> 9);
            }
            if h & 256 != 0 {
                break;
            }
            if frags.len() > 4096 {
                return Err(Stop::Unsure("header fragments"));
            }
        }
        let mask = self.take(crate::xtra_layout_write::mask_len(marks))?;
        let layout = self.layout;
        let shape = &layout.0[at];
        let (mut index, mut mark) = (0usize, 0usize);
        for h in frags {
            index += usize::from(h & 127);
            for _ in 0..(h >> 9) {
                if self.out.len() > self.b.len().saturating_mul(SPELLED.1).saturating_add(SPELLED.0).min(SPELLED.2) {
                    return Err(Stop::Unsure("too large"));
                }
                // an index past the class, or one inside it the mappings do not name, stops the tool either way
                let prop = shape.props.get(index).and_then(Option::as_ref).ok_or(Stop::Raw)?;
                index += 1;
                let zero = h & 128 != 0 && {
                    mark += 1;
                    mask[(mark - 1) / 8] & (1 << ((mark - 1) % 8)) != 0
                };
                self.text(&prop.name);
                self.text(&prop.text);
                self.out.push(u8::from(zero));
                let from = self.out.len();
                let start = self.o;
                self.value(prop, zero, depth)?;
                if let Some(each) = each.as_deref_mut() {
                    // a struct inside the overrides with nothing stored is spelled its own way by the tool
                    if matches!(prop.ty, Ty::Struct(_)) && (zero || self.b.get(start..self.o) == Some(&[0, 1])) {
                        self.overrides.get_or_insert_default().unsure = true;
                    }
                    each.push((prop.name.clone(), from..self.out.len()));
                }
            }
        }
        self.out.extend(u64::MAX.to_le_bytes());
        Ok(())
    }

    fn value(&mut self, p: &Prop, zero: bool, depth: u32) -> Result<(), Stop> {
        match &p.ty {
            Ty::Other if zero => {}
            Ty::Other => return Err(Stop::Unsure("a value read only by the tool")),
            Ty::Bool => {
                let v = !zero && self.take(1)?[0] != 0;
                self.out.push(u8::from(v));
            }
            Ty::Byte => {
                let v = if zero { 0 } else { self.take(1)?[0] };
                self.out.push(v);
            }
            Ty::Word | Ty::Object => {
                let v = if zero { 0 } else { self.u32()? };
                self.out.extend(v.to_le_bytes());
            }
            Ty::Float => self.float(zero)?,
            Ty::Double if zero => self.out.extend([0; 8]),
            Ty::Double => self.double()?,
            Ty::Name if zero => {}
            Ty::Name => {
                let (k, n) = (self.u32()?, self.u32()?);
                match self.names.get(k as usize) {
                    Some(name) if n <= i32::MAX as u32 => {
                        let text = if n == 0 { name.text.clone() } else { format!("{}_{}", name.text, n - 1) };
                        self.text(&text);
                    }
                    _ => self.doubt = self.doubt.or(Some("a name out of range")),
                }
            }
            Ty::Enum(members) => {
                let v = if zero { 0 } else { u64::from(self.take(1)?[0]) };
                match members.iter().rfind(|(m, _)| *m == v) {
                    Some((_, name)) => self.text(name),
                    None if v < members.len() as u64 && v != 255 => return Err(Stop::Raw),
                    None => {
                        self.out.push(1);
                        self.out.extend(v.to_le_bytes());
                    }
                }
            }
            Ty::Guid | Ty::Color | Ty::Vector4 if zero => {}
            Ty::Guid => {
                let b = self.take(16)?;
                self.out.extend(b);
            }
            Ty::Color => (0..4).try_for_each(|_| self.float(false))?,
            Ty::Vector4 => (0..4).try_for_each(|_| self.double())?,
            Ty::Struct(s) if self.layout.0[*s].name == OVERRIDES && self.overrides.is_none() => {
                self.overrides = Some(Overrides { values: Vec::new(), unsure: zero });
                if !zero {
                    let mut each = Vec::new();
                    self.shape(*s, depth + 1, Some(&mut each))?;
                    let values = each.into_iter().map(|(n, r)| (n, self.out[r].to_vec())).collect();
                    self.overrides.get_or_insert_default().values = values;
                }
            }
            Ty::Struct(_) | Ty::Structs(_) | Ty::Objects | Ty::Nanite(_) if zero => {}
            Ty::Nanite(s) => {
                self.nanite()?;
                self.shape(*s, depth + 1, None)?;
            }
            Ty::Struct(s) => self.shape(*s, depth + 1, None)?,
            Ty::Objects => {
                let n = self.count()?;
                self.out.extend((n as u64).to_le_bytes());
                for _ in 0..n {
                    let v = self.u32()?;
                    self.out.extend(v.to_le_bytes());
                }
            }
            Ty::Structs(s) => {
                let n = self.count()?;
                self.out.extend((n as u64).to_le_bytes());
                for _ in 0..n {
                    self.shape(*s, depth + 1, None)?;
                }
            }
        }
        Ok(())
    }

    /// The flag before a Nanite override's fields, and the material it names when set.
    fn nanite(&mut self) -> Result<(), Stop> {
        let set = self.u32()?;
        self.out.extend(set.to_le_bytes());
        match set {
            0 => {}
            1 => {
                let v = self.u32()?;
                self.out.extend(v.to_le_bytes());
            }
            _ => return Err(Stop::Raw),
        }
        Ok(())
    }

    /// The flag after an export's values and the GUID it announces.
    fn end(&mut self) -> Result<(), Stop> {
        match self.u32()? {
            0 => Ok(()),
            1 => self.take(16).map(|_| ()),
            _ => Err(Stop::Raw),
        }
    }

    /// A name and its number.
    fn tag_word(&mut self) -> Result<(&'a str, u32), Stop> {
        let (k, n) = (self.u32()?, self.u32()?);
        self.names.get(k as usize).filter(|_| n <= i32::MAX as u32).map(|name| (name.text.as_str(), n)).ok_or(Stop::Unsure("a name out of range"))
    }

    fn tag_name(&mut self) -> Result<&'a str, Stop> {
        self.tag_word().map(|w| w.0)
    }

    fn tag_guid(&mut self) -> Result<(), Stop> {
        match self.take(1)?[0] {
            0 => Ok(()),
            1 => self.take(16).map(|_| ()),
            _ => Err(Stop::Unsure("a tag's GUID flag")),
        }
    }

    /// Values that name themselves, up to the name None. With every length the one its type takes, the tool reads them whole by any mappings.
    fn tags(&mut self, depth: u32) -> Result<Tags, Stop> {
        const LENGTH: Stop = Stop::Unsure("a tag's length");
        if depth > 32 {
            return Err(Stop::Unsure("nested too deep"));
        }
        let (mut out, mut flag) = (Tags::new(), 0);
        loop {
            let name = self.tag_word()?;
            if name.0 == "None" {
                return Ok(out);
            }
            let kind = self.tag_name()?;
            self.keep(size_of::<(String, String, Named)>() + kind.len() + 4)?; // no plain value is longer than 4 bytes
            let len = self.u32()? as usize;
            self.u32()?;
            let of = match kind {
                "StructProperty" => {
                    let of = self.tag_name()?;
                    self.take(16)?;
                    of
                }
                "ArrayProperty" | "ByteProperty" | "EnumProperty" => self.tag_name()?,
                "BoolProperty" => {
                    flag = self.take(1)?[0];
                    ""
                }
                _ => "",
            };
            self.tag_guid()?;
            let from = self.o;
            let value = match (kind, of) {
                ("StructProperty", of) => self.tagged(of, depth)?,
                ("BoolProperty", _) => Named::Raw(vec![flag]),
                ("ObjectProperty" | "FloatProperty" | "IntProperty", _) => Named::Raw(self.take(4)?.to_vec()),
                ("ByteProperty", _) if len == 1 => Named::Raw(self.take(1)?.to_vec()),
                ("ByteProperty" | "EnumProperty" | "NameProperty", _) => {
                    let word = self.tag_word()?;
                    Named::Name(self.spelled(word)?)
                }
                ("ArrayProperty", "ObjectProperty") => {
                    let n = self.count()?;
                    let all = self.take(n.saturating_mul(4))?;
                    self.keep(n * (size_of::<Named>() + 4))?;
                    Named::List(all.chunks(4).map(|b| Named::Raw(b.to_vec())).collect())
                }
                ("ArrayProperty", "StructProperty") => {
                    let n = self.count()?;
                    if self.tag_name()? == "None" || self.tag_name()? != "StructProperty" {
                        return Err(Stop::Unsure("an array's own tag"));
                    }
                    let (len, high) = (self.u32()? as usize, self.u32()?);
                    let of = self.tag_name()?;
                    self.take(16)?;
                    self.tag_guid()?;
                    let first = self.o;
                    let all = (0..n).map(|_| self.tagged(of, depth)).collect::<Result<_, _>>()?;
                    if high != 0 || self.o - first != len {
                        return Err(LENGTH);
                    }
                    Named::List(all)
                }
                _ => return Err(Stop::Unsure("a tag's type")),
            };
            if self.o - from != len {
                return Err(LENGTH);
            }
            out.push((self.spelled(name)?, kind.to_string(), value));
        }
    }

    fn tagged(&mut self, of: &str, depth: u32) -> Result<Named, Stop> {
        self.keep(size_of::<Named>() + of.len().max(16))?; // its name, or a value of up to 16 bytes
        let all = match of {
            "Guid" | "LinearColor" => return self.take(16).map(|b| Named::Raw(b.to_vec())),
            "IntPoint" => return self.take(8).map(|b| Named::Raw(b.to_vec())),
            NANITE => self.nanite().and_then(|()| self.tags(depth + 1)),
            of if crate::xtra_native_route::CUSTOM.contains(&of) => Err(Stop::Unsure("a tag's struct")),
            _ => self.tags(depth + 1),
        };
        all.map(|t| Named::Struct(of.to_string(), t))
    }
}

/// An export whose values name themselves, when the tool reads it whole.
pub(crate) fn read_tagged(data: &[u8], names: &[Name]) -> Result<Tags, String> {
    tagged_to(data, names).map(|t| t.0)
}

/// The same, and where its values end.
pub(crate) fn tagged_to(data: &[u8], names: &[Name]) -> Result<(Tags, usize), String> {
    tagged_in(data, names, Room::of_package())
}

fn tagged_in(data: &[u8], names: &[Name], room: Room) -> Result<(Tags, usize), String> {
    let mut c = Cursor { b: data, o: 0, names, layout: &Layout(Vec::new()), out: Vec::new(), doubt: None, overrides: None, room };
    c.tags(0).and_then(|t| c.end().map(|()| (t, c.o))).map_err(|e| match e {
        Stop::Raw => "values that name themselves, cut short".into(),
        Stop::Unsure(why) => format!("values that name themselves: {why}"),
    })
}

/// An export's data as the tool reads it with one layout.
fn read(data: &[u8], names: &[Name], layout: &Layout) -> Result<Read, Stop> {
    let mut c = Cursor { b: data, o: 0, names, layout, out: Vec::new(), doubt: None, overrides: None, room: Room::new(0) };
    c.shape(0, 0, None)?;
    c.end()?;
    #[cfg(test)]
    crate::xtra_asset_read::largest(1, c.out.len(), data.len().saturating_mul(SPELLED.1).saturating_add(SPELLED.0).min(SPELLED.2));
    match c.doubt {
        Some(why) => Err(Stop::Unsure(why)),
        None => Ok(Read { values: c.out, rest: c.o, overrides: c.overrides }),
    }
}

// ---- materials ----

/// A material package's reading with one layout, None when an export of it is unread.
type Reading = Option<Vec<Read>>;

/// Every material export of a package.
fn read_all(exports: &[&[u8]], names: &[Name], layout: &Layout) -> Result<Reading, String> {
    let mut out = Vec::new();
    let mut unsure = None;
    for data in exports {
        match read(data, names, layout) {
            Ok(r) => out.push(r),
            // one unread export leaves the package unread, whatever the others are
            Err(Stop::Raw) => return Ok(None),
            Err(Stop::Unsure(why)) => unsure = unsure.or(Some(why)),
        }
    }
    unsure.map_or(Ok(Some(out)), |why| Err(why.into()))
}

fn overrides(r: &[Read]) -> Option<&Overrides> {
    r.iter().find_map(|e| e.overrides.as_ref())
}

/// Whether two readings give the same values and the same bytes after them.
fn same(a: &[Read], b: &[Read], exports: &[&[u8]]) -> bool {
    a.len() == b.len() && a.iter().zip(b).zip(exports).all(|((a, b), data)| a.values == b.values && (a.rest == b.rest || data[a.rest..] == data[b.rest..]))
}

fn same_overrides(ours: Option<&Overrides>, game: &Overrides) -> Result<bool, String> {
    match ours {
        None => Ok(false),
        Some(o) if o.unsure || game.unsure => Err("an empty struct in the overrides".into()),
        Some(o) => Ok(o.values == game.values),
    }
}

/// The game's own copy of a package.
enum Copy {
    Absent,
    /// its overrides as today's mappings read them, None when it holds none
    Here(Option<Overrides>),
    Unsure(String),
}

/// The layout a material package is stored in, by xtra_mi_layout.rs's rules for a scan. `older`: newest first, asked only as far as needed.
fn judge(exports: &[&[u8]], today: Reading, copy: &Copy, age: Age, older: impl Iterator<Item = Result<(u64, Reading), String>>) -> Result<Fact, String> {
    let game = match copy {
        Copy::Absent => None,
        Copy::Here(o) => o.as_ref(),
        Copy::Unsure(why) => return Err(why.clone()),
    };
    if let (Some(t), Some(g)) = (&today, game) {
        if same_overrides(overrides(t), g)? {
            return Ok(Fact::Current);
        }
    }
    if today.is_some() && age == Age::Newer && matches!(copy, Copy::Absent) {
        return Ok(Fact::Current);
    }
    // an older layout read it whole with other values and nothing told which is right: whether one since held it so
    let mut two: Option<bool> = None;
    let mut older = older;
    loop {
        if two.is_some_and(|held| held || game.is_none()) {
            return Err("reads whole in two layouts".into());
        }
        let Some(next) = older.next() else { break };
        let (build, then) = next?;
        let Some(then) = then else {
            match (&today, two) {
                (None, _) => {}
                (Some(_), Some(_)) => two = Some(true),
                (Some(_), None) => return Ok(Fact::Current),
            }
            continue;
        };
        let Some(t) = &today else { return Ok(Fact::Old(build)) };
        if same(t, &then, exports) {
            if two.is_none() {
                return Ok(Fact::Current);
            }
            two = Some(true);
            continue;
        }
        // today's overrides are not the game's, or it was settled above
        if let Some(g) = game {
            if same_overrides(overrides(&then), g)? {
                return Ok(Fact::Old(build));
            }
        }
        match age {
            Age::Newer => return Ok(Fact::Current),
            Age::Older => return Err("dated before a move".into()),
            Age::Unknown => two = two.or(Some(false)),
        }
    }
    Err(if two.is_some() { "reads whole in two layouts" } else if today.is_none() { "read by no mappings" } else { "no older mappings to ask" }.into())
}

/// One mappings file the search may ask: its build, and its layout's place in `Mappings::layouts` (None: it has no material class).
struct Map {
    build: u64,
    layout: Option<usize>,
}

/// Today's mappings and every older one a mod's date allows, their material layouts kept once each.
pub(crate) struct Mappings {
    maps: Vec<Map>,
    layouts: Vec<Layout>,
    /// every one of the mappings stores USER_DATA the same, so what it holds says nothing of the layout
    steady: bool,
}

/// Whether a class is stored the same by all of these.
fn stored_alike(of: &[Option<Layout>]) -> bool {
    // a struct inside a map is not followed, so its own layout would go unseen
    let known = |l: &Layout| l.0.iter().flat_map(|s| s.props.iter().flatten()).all(|p| p.ty != Ty::Other || !p.text.contains("Struct<"));
    of.first().is_some_and(|first| first.as_ref().is_some_and(known) && of.iter().all(|l| l == first))
}

/// The place of today's mappings in `Mappings::maps`.
const TODAY: usize = 0;

/// How one mappings file stores a material, and what an importer leaves beside one. Kept by the file's bytes: parsing it takes far longer than reading it, and each mod of a list asks for the same files.
fn stored_by(path: &Path) -> Result<(Option<Layout>, Option<Layout>), String> {
    type Stored = ([u8; 32], (Option<Layout>, Option<Layout>));
    static KNOWN: Mutex<Vec<Stored>> = Mutex::new(Vec::new());
    let mapping = Mapping::load(path)?;
    let known = || KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, had)) = known().iter().find(|(id, _)| *id == mapping.id()) {
        return Ok(had.clone());
    }
    let (structs, enums) = crate::xtra_usmap_diff::unpacked(&mapping)?.of(&[MATERIAL, USER_DATA])?;
    let read = (Layout::of(MATERIAL, &structs, &enums).ok(), Layout::of(USER_DATA, &structs, &enums).ok());
    known().push((mapping.id(), read.clone()));
    Ok(read)
}

impl Mappings {
    /// `paths`: today's mappings first, then the older ones in any order.
    fn load(paths: &[PathBuf]) -> Result<Mappings, String> {
        let read = spread(paths, |p| stored_by(p));
        let (read, beside): (Vec<_>, Vec<_>) = read.into_iter().enumerate()
            .map(|(index, layout)| if index == TODAY { layout } else { Ok(layout.unwrap_or_default()) })
            .collect::<Result<Vec<_>, _>>()?.into_iter().unzip();
        let steady = stored_alike(&beside) && !crate::xtra_usmap_diff::moved_lately().contains(USER_DATA);
        let (mut maps, mut layouts) = (Vec::new(), Vec::<Layout>::new());
        for (path, read) in paths.iter().zip(read) {
            let layout = read.map(|l| layouts.iter().position(|k| *k == l).unwrap_or_else(|| {
                layouts.push(l);
                layouts.len() - 1
            }));
            let build = crate::xtra_niagara::usmap_build(&path.to_string_lossy()).ok_or("the mappings' build is not in their name")?;
            maps.push(Map { build, layout });
        }
        Ok(Mappings { maps, layouts, steady })
    }
}

pub(crate) struct Materials<'a> {
    pub(crate) game: &'a Game,
    pub(crate) mappings: Mappings,
    copies: Mutex<HashMap<ChunkId, Arc<OnceLock<Copy>>>>,
}

impl<'a> Materials<'a> {
    pub(crate) fn new(game: &'a Game, mappings: Mappings) -> Result<Option<Self>, String> {
        // the current scan counts an unread material as unread only while its class is among the moved ones
        if !crate::xtra_usmap_diff::moved_lately().contains(MATERIAL) {
            return Ok(None);
        }
        mappings.maps[TODAY].layout.ok_or("today's mappings have no material class")?;
        Ok(Some(Materials { game, mappings, copies: Mutex::default() }))
    }

    fn class(&self, id: u64) -> Option<&str> {
        self.game.scripts.get(&id).map(|c| c.0.as_str())
    }

    /// The game's copy of a chunk, read once however many mods hold it.
    fn with_copy<T>(&self, id: &ChunkId, f: impl FnOnce(&Copy) -> T) -> T {
        let slot = self.copies.lock().unwrap_or_else(|e| e.into_inner()).entry(*id).or_default().clone();
        f(slot.get_or_init(|| self.read_copy(id)))
    }

    fn read_copy(&self, id: &ChunkId) -> Copy {
        let Some(at) = self.game.holder(id) else { return Copy::Absent };
        // kept: its shaders are compared too
        let Some(bytes) = self.game.read(at, true) else { return Copy::Unsure("the game's copy could not be read".into()) };
        let Ok(p) = Package::read(&bytes) else { return Copy::Unsure("the game's copy has another shape".into()) };
        if p.flags & UNVERSIONED == 0 {
            return Copy::Unsure("the game's copy names its own values".into());
        }
        let today = self.mappings.maps[TODAY].layout.unwrap_or_default();
        for e in &p.exports {
            match self.class(e.class) {
                Some(MATERIAL) => {}
                Some(USER_DATA) => continue,
                c => return Copy::Unsure(format!("the game's copy holds another class: {}", c.unwrap_or("its own"))),
            }
            match read(&e.data, &p.names.names, &self.mappings.layouts[today]) {
                Ok(Read { overrides: Some(o), .. }) => return Copy::Here(Some(o)),
                Ok(_) => {}
                // the game's own fits the game's own layout: not reading it is a mistake made here
                Err(Stop::Raw) => return Copy::Unsure("the game's copy does not fit its layout".into()),
                Err(Stop::Unsure(why)) => return Copy::Unsure(format!("the game's copy: {why}")),
            }
        }
        Copy::Here(None)
    }

    fn tell(&self, m: &Mod, p: &Loaded) -> Result<Fact, String> {
        let package = p.package()?;
        let mut exports = Vec::new();
        for e in &package.exports {
            if e.flags & 16 != 0 {
                return Err("a class default object".into());
            }
            match self.class(e.class) {
                None => return Err("a class the package defines".into()),
                Some(MATERIAL) => exports.push(e.data.as_slice()),
                Some(USER_DATA) if self.mappings.steady => {}
                Some(c) => return Err(format!("another class: {c}")),
            }
        }
        let names = &package.names.names;
        if package.flags & UNVERSIONED == 0 {
            exports.iter().try_for_each(|data| read_tagged(data, names).map(|_| ()))?;
            // any older mappings read it as today's do, which is what the scan calls current
            let newer = || m.dated.age == Age::Newer && self.with_copy(&p.chunk, |c| matches!(c, Copy::Absent));
            return if m.dated.older.iter().any(Option::is_some) || newer() { Ok(Fact::Current) } else { Err("no older mappings to ask".into()) };
        }
        let maps = &self.mappings;
        let layout = |map: usize| maps.maps[map].layout.ok_or("mappings without the material class");
        let today = read_all(&exports, names, &maps.layouts[layout(TODAY)?])?;
        let mut asked: Vec<usize> = Vec::new();
        let older = m.dated.older.iter().filter_map(|map| {
            let next = || -> Result<Option<(u64, Reading)>, String> {
                let map = map.ok_or("older mappings not on this PC")?;
                let at = layout(map)?;
                if asked.contains(&at) {
                    return Ok(None); // reads it as one already asked does
                }
                Ok(Some((maps.maps[map].build, read_all(&exports, names, &maps.layouts[at])?)))
            };
            let found = next().transpose();
            if let (Some(Ok(_)), Some(at)) = (&found, map.and_then(|i| maps.maps[i].layout)) {
                asked.push(at);
            }
            found
        });
        self.with_copy(&p.chunk, |copy| judge(&exports, today, copy, m.dated.age, older))
    }

    /// Whether a package is a material instance, by its header alone.
    fn holds_material(&self, head: &[u8]) -> Result<bool, String> {
        let pkg = Pkg::head(head).ok_or("no header of the known shape")?;
        // the scan goes by the listing's class, and one without a name is not known to be none
        Ok(crate::xtra_asset_answers::class(&pkg, &self.game.names).ok_or("a class without a name")?.starts_with("MaterialInstance"))
    }
}

/// The game build that moved the overrides: xtra_broken.rs looks past the names only for a mod with a package rewritten since.
const LOOK_PAST_NAMES: u64 = 3_984_769;

pub(crate) fn material_name(key: &str) -> bool {
    short(key).starts_with("mi_")
}

impl Check for Materials<'_> {
    fn name(&self) -> &'static str {
        "materials"
    }
    fn wants(&self, m: &Mod) -> Result<Vec<usize>, String> {
        let packages: Vec<usize> = (0..m.files.len()).filter(|&i| is_package(&m.files[i].raw)).collect();
        let named = |i: &usize| material_name(&m.keys[*i]);
        let never = |i: &usize| ["t_", "sk_", "sm_", "ns_", "ne_"].iter().any(|p| short(&m.keys[*i]).starts_with(p));
        let look = packages.iter().any(|i| !named(i) && !never(i) && (self.game.builds)(&m.keys[*i]).is_some_and(|b| b >= LOOK_PAST_NAMES));
        Ok(packages.into_iter().filter(|i| look || named(i)).collect())
    }
    fn sees(&self, m: &Mod, file: usize, head: &Loaded) -> Result<Sees, String> {
        Ok(if material_name(&m.keys[file]) || self.holds_material(&head.bytes)? { Sees::Whole } else { Sees::Nothing })
    }
    fn look(&self, m: &Mod, seen: &[(usize, &Loaded)], _: &Names) -> Vec<Fact> {
        seen.iter().map(|(_, p)| self.tell(m, p).unwrap_or_else(Fact::Ask)).collect()
    }
    fn fold(&self, m: &Mod, facts: &[(usize, Fact)]) -> Answer {
        let old = facts.iter().filter(|(_, f)| matches!(f, Fact::Old(_))).map(|(i, _)| short(&m.keys[*i]).to_string()).collect();
        Answer { old_materials: old, ..fold(facts) }
    }
}

// ---- beside the scan ----

/// When each mod was made (Unix seconds), 0 when that is not known.
fn made_of(mods: &[PathBuf]) -> Vec<u64> {
    let stamps = crate::xtra_stamp::load_all();
    let made = |utoc: &PathBuf| {
        let written = std::fs::metadata(utoc).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
        crate::xtra_stamp::made_in(&stamps, utoc, written)
    };
    mods.iter().map(made).collect()
}

/// The older mappings mods of these dates are compared with, those of the newest mods first.
async fn older_for(build: u64, made: Vec<u64>) -> Vec<crate::xtra_niagara::OlderUsmap> {
    let all = crate::xtra_niagara::mappings_before(build).await.unwrap_or_default();
    let mut needed: Vec<crate::xtra_niagara::OlderUsmap> = Vec::new();
    for made in made.into_iter().collect::<BTreeSet<_>>().into_iter().rev() {
        for older in crate::xtra_niagara::older_among(&all, (made > 0).then_some(made), crate::xtra_niagara::OLDER_DEPTH).await {
            if needed.iter().all(|n| n.path() != older.path()) {
                needed.push(older);
            }
        }
    }
    needed
}

/// Downloads them before `mods` are read: the pass leaves a material without its older mappings to UAssetTool, minutes for a library of old mods. Ends at the first that fails.
pub(crate) async fn fetch_older(usmap: &str, mods: &[PathBuf]) {
    let Some(build) = crate::xtra_niagara::usmap_build(usmap).filter(|_| !mods.is_empty()) else { return };
    for older in older_for(build, made_of(mods)).await {
        if older.fetch().await.is_none() {
            return;
        }
    }
}

/// Each mod's date and the older mappings it allows, and every mappings file that takes: today's first.
async fn dates(usmap: &str, mods: &[PathBuf]) -> Result<(Vec<(PathBuf, Dated)>, Vec<PathBuf>), String> {
    let build = crate::xtra_niagara::usmap_build(usmap).ok_or("the mappings' build is not in their name")?;
    let made = made_of(mods);
    let dates = made.clone();
    let ages = crate::xtra_usmap_diff::ages(&[OVERRIDES, "MaterialInstance", MATERIAL]).await;
    let all = crate::xtra_niagara::mappings_before(build).await.unwrap_or_default();
    let ask = async move |made: u64| {
        let (age, _) = ages.of(made);
        // never downloaded from here: fetch_older came first, and what it could not get the scan beside this one asks for
        let older: Vec<Option<PathBuf>> = crate::xtra_niagara::older_among(&all, (made > 0).then_some(made), crate::xtra_niagara::OLDER_DEPTH).await.iter().map(|m| m.here().map(Path::to_path_buf)).collect();
        (age.for_scan(), older)
    };
    let told = tauri::async_runtime::spawn_blocking(move || stepped(&dates, |made| tauri::async_runtime::block_on(ask(made)))).await.map_err(|e| e.to_string())?;
    let mut paths = vec![PathBuf::from(usmap)];
    let mut known: HashMap<u64, Dated> = HashMap::new();
    for (made, (age, older)) in told {
        let mut place = |p: PathBuf| {
            paths.iter().position(|k| *k == p).unwrap_or_else(|| {
                paths.push(p);
                paths.len() - 1
            })
        };
        known.insert(made, Dated { age, older: older.into_iter().map(|p| p.map(&mut place)).collect() });
    }
    Ok((mods.iter().zip(&made).map(|(utoc, made)| (utoc.clone(), known[made].clone())).collect(), paths))
}

/// `ask` of every date (0: none, asked alone). Its answer only steps one way as dates rise, so all between two of one answer have it too.
fn stepped<T: Clone + PartialEq>(dates: &[u64], ask: impl Fn(u64) -> T) -> BTreeMap<u64, T> {
    let all: Vec<u64> = dates.iter().copied().collect::<BTreeSet<_>>().into_iter().collect();
    let mut told = BTreeMap::new();
    let first = all.iter().position(|d| *d > 0).unwrap_or(all.len());
    let ends = [0, first, all.len().saturating_sub(1)];
    for i in ends {
        let Some(&d) = all.get(i) else { continue };
        if !told.contains_key(&d) {
            told.insert(d, ask(d));
        }
    }
    let mut left = vec![(first, ends[2])];
    while let Some((from, to)) = left.pop() {
        if to <= from + 1 {
            continue;
        }
        let ends = (&told[&all[from]], &told[&all[to]]);
        if ends.0 == ends.1 {
            let same = ends.0.clone();
            told.extend(all[from + 1..to].iter().map(|d| (*d, same.clone())));
            continue;
        }
        let mid = usize::midpoint(from, to);
        told.insert(all[mid], ask(all[mid]));
        left.extend([(from, mid), (mid, to)]);
    }
    told
}

/// The pass over `mods` (their .utoc files): each check's name and answers.
pub(crate) async fn answers(paks: &Path, usmap: &str, mods: &[PathBuf], stop: Halt, reading: Progress) -> Result<Vec<(PathBuf, Result<Vec<(&'static str, Answer)>, String>)>, String> {
    answers_with(open_shared(paks, usmap), paks, usmap, mods, Arc::new(|_, _| true), stop, reading).await
}

/// What every mod shares, while it is being opened.
pub(crate) type Opening = tauri::async_runtime::JoinHandle<Result<(Game, crate::xtra_native_route::Systems, Mapping, Arc<crate::xtra_asset_read::Schema>, crate::xtra_scan_textures::Textures), String>>;

pub(crate) fn open_shared(paks: &Path, usmap: &str) -> Opening {
    let (folder, mappings) = (paks.to_path_buf(), PathBuf::from(usmap));
    tauri::async_runtime::spawn_blocking(move || quietly(|| {
        let at = lap();
        let (game, (today, systems)) = rayon::join(|| Game::open(&folder), || rayon::join(|| Mapping::load(&mappings), || Systems::read(&mappings)));
        let (game, today) = (game?, today?);
        at("the game and today's mappings");
        let schema = Arc::new(crate::xtra_scan_checks::schema(&today, &game.names)?);
        let textures = crate::xtra_scan_textures::Textures::new(schema.clone(), &layout_all(&today)?.0);
        at("today's classes");
        Ok((game, systems?, today, schema, textures))
    })?)
}

/// `answers` with `opening` from open_shared of the same game and mappings: it may have begun before the mods were known.
pub(crate) async fn answers_with(opening: Opening, paks: &Path, usmap: &str, mods: &[PathBuf], asked: Asked, stop: Halt, reading: Progress) -> Result<Vec<(PathBuf, Result<Vec<(&'static str, Answer)>, String>)>, String> {
    let clock = std::time::Instant::now();
    let at = lap();
    let (dated, paths) = dates(usmap, mods).await?;
    at("the mods' dates");
    if stop() {
        return Err(STOPPED.into());
    }
    let build = crate::xtra_niagara::usmap_build(usmap).ok_or("the mappings' build is not in their name")?;
    // as far back as xtra_old_layout.rs asks, whatever a mod's date
    let older = crate::xtra_niagara::older_usmaps_back(build, None, 60).await.iter().map(|m| m.here().map(Path::to_path_buf)).collect::<Vec<_>>();
    let (paks, usmap) = (paks.to_path_buf(), PathBuf::from(usmap));
    at("the older mappings found");
    let (game, systems, today, schema, textures) = opening.await.map_err(|e| e.to_string())??;
    tauri::async_runtime::spawn_blocking(move || quietly(|| {
        let effects = Effects { game: &game, systems };
        let updated = crate::xtra_broken::game_containers(&paks).iter().map(|c| c.2).max().unwrap_or(0);
        let materials = Materials::new(&game, Mappings::load(&paths)?)?;
        at("the older mappings read");
        let blueprints = Blueprints { game: &game, schema: schema.clone(), updated, older: older.iter().flatten().cloned().collect(), unpacked: Default::default(), past: Mutex::default() };
        let animations = Animations::new(&game, &paks, &usmap, (today, schema.clone()), older);
        let meshes = crate::xtra_mesh::scan_pass::Meshes::new(&game, &paks, schema.clone());
        let shaders = materials.as_ref().map(|materials| Shaders::new(materials, &paks, schema));
        let marks = Marks::new(&game);
        let mut checks: Vec<&dyn Check> = vec![&effects];
        if let (Some(materials), Some(shaders)) = (&materials, &shaders) {
            checks.extend([materials as &dyn Check, shaders]);
        }
        checks.extend([&blueprints as &dyn Check, &animations, &meshes, &marks, &textures]);
        let shared = clock.elapsed();
        let mut moved = game.names.known();
        let found = run(&dated, &checks, &asked, &game.names, &mut moved, &stop, &reading)?;
        if !game.same() {
            return Err("the game's files changed while they were read".into());
        }
        let [packages, bytes] = [0, 1].map(|i| game.read[i].load(Ordering::Relaxed));
        said(&format!("{packages} packages of the game read, {} of them again, {} MB", packages.saturating_sub(game.kept.lock().unwrap_or_else(|e| e.into_inner()).len()), bytes >> 20));
        said(&format!("{} mods in {:.1}s, after {:.1}s for what they share", dated.len(), clock.elapsed().saturating_sub(shared).as_secs_f32(), shared.as_secs_f32()));
        Ok(dated.into_iter().zip(found).map(|((utoc, _), a)| (utoc, a.map(|a| checks.iter().map(|c| c.name()).zip(a).collect()))).collect())
    })?)
    .await
    .map_err(|e| e.to_string())?
}

/// Whether the layout and the shaders of every one of a mod's `count` materials are told, so nothing is left to the full check. An error is why not.
pub(crate) fn all_told(materials: &Answer, shaders: &Answer, count: usize) -> Result<(), String> {
    let told = |ok: bool, why: &str| if ok { Ok(()) } else { Err(why.to_string()) };
    told(materials.looked == count, "another set of materials")?;
    told(materials.old.is_some() && materials.asks.is_empty(), &format!("a layout not told: old {:?}, {:?}", materials.old, materials.asks))?;
    told(shaders.kind.is_some() && shaders.asks.is_empty(), &format!("shaders not told: {:?}, {:?}", shaders.kind, shaders.asks))
}

/// What the check takes from the game, the same for every mod of a list.
pub(crate) struct GameSide {
    game: Game,
    schema: Arc<crate::xtra_asset_read::Schema>,
}

impl GameSide {
    pub(crate) fn open(paks: &Path, usmap: &Path) -> Result<GameSide, String> {
        let (game, mapping) = rayon::join(|| Game::open(paks), || Mapping::load(usmap));
        let game = game?;
        let schema = Arc::new(crate::xtra_scan_checks::schema(&mapping?, &game.names)?);
        Ok(GameSide { game, schema })
    }
}

pub(crate) fn lap() -> impl Fn(&str) + Sync {
    let start = std::env::var_os("REPAKXTRA_TIMING").map(|_| std::time::Instant::now());
    move |step| if let Some(at) = start { eprintln!("[clear timing] {step} done at {:?}", at.elapsed()) }
}

/// The material and the shader answer of each mod (its .utoc), in their order, all beside one opened game.
pub(crate) fn material_answers(paks: &Path, usmap: &str, mods: &[PathBuf], stop: &Halt, reading: &Progress) -> Result<Vec<Result<(Answer, Answer), String>>, String> {
    let lap = lap();
    let (dated, paths) = tauri::async_runtime::block_on(dates(usmap, mods))?;
    lap("dates");
    let (side, mappings) = rayon::join(|| crate::xtra_vfx_engine::game_side(paks, Path::new(usmap)), || Mappings::load(&paths));
    let side = side?;
    lap("game and mappings");
    let materials = Materials::new(&side.game, mappings?)?.ok_or("no recent update moved the material class")?;
    let shaders = Shaders::new(&materials, paks, side.schema.clone());
    let found = run(&dated, &[&materials, &shaders], &(Arc::new(|_: &Path, _: &str| true) as Asked), &side.game.names, &mut side.game.names.known(), stop, reading)?;
    lap("run");
    let pair = |mut a: Vec<Answer>| match (a.pop(), a.pop(), a.pop()) {
        (Some(s), Some(m), None) => Ok((m, s)),
        _ => Err("no answer".to_string()),
    };
    Ok(found.into_iter().map(|a| a.and_then(pair)).collect())
}

type Told<V> = Arc<std::sync::OnceLock<Result<V, String>>>;

/// The last answers, each found once however many ask at a time. An error is told to those waiting and asked again after.
struct Sure<K, V>(Mutex<Vec<(K, Told<V>)>>);

impl<K: PartialEq, V: Clone> Sure<K, V> {
    fn get(&self, key: K, find: impl FnOnce() -> Result<V, String>) -> Result<V, String> {
        let kept = || self.0.lock().unwrap_or_else(|e| e.into_inner());
        let slot = {
            let mut kept = kept();
            let known = kept.iter().find(|(k, _)| *k == key).map(|(_, s)| s.clone());
            known.unwrap_or_else(|| {
                if kept.len() >= 64 { kept.remove(0); }
                let slot = Told::default();
                kept.push((key, slot.clone()));
                slot
            })
        };
        let said = slot.get_or_init(find).clone();
        if said.is_err() { kept().retain(|(_, s)| !Arc::ptr_eq(s, &slot)); }
        said
    }
}

/// What the check says of a mod's materials and their shaders, kept only when all of them are told, for these files of the mod, game, and mappings: the updater's read-ahead asks before the check does.
pub(crate) fn materials_told(paks: &Path, usmap: &str, utoc: &Path) -> Result<Arc<(Answer, Answer)>, String> {
    type Of = (crate::xtra_uat_cli::Files, String, String);
    static KNOWN: Sure<Of, Arc<(Answer, Answer)>> = Sure(Mutex::new(Vec::new()));
    let of = || Some((crate::xtra_uat_cli::files_of(utoc)?, crate::xtra_vfx_names::stock_generation(paks)?, crate::xtra_vfx::usmap_hash(usmap)));
    let asked = of().ok_or("the mod or the game does not read")?;
    KNOWN.get(asked.clone(), || {
        let (stop, reading): (Halt, Progress) = (Arc::new(|| false), Arc::new(|_: usize, _: usize, _: &Path| {}));
        let (m, s) = material_answers(paks, usmap, &[utoc.to_path_buf()], &stop, &reading)?.pop().ok_or("no answer")??;
        all_told(&m, &s, m.looked)?;
        if of().as_ref() != Some(&asked) { return Err("the mod or the game changed while it was read".into()) }
        Ok(Arc::new((m, s)))
    })
}

/// Every store of the scan's answers, read once.
struct Stores {
    build: String,
    effects: Option<(String, HashMap<String, bool>)>,
    materials: serde_json::Value,
    blueprints: HashMap<String, crate::xtra_layout::Done>,
    /// when the game was last updated, and the mappings, as the Blueprint records name them
    of: (u64, String),
    animations: HashMap<String, crate::xtra_anims::Done>,
    meshes: HashMap<String, crate::xtra_mesh::Done>,
}

impl Stores {
    fn open(paks: &Path, usmap: &str) -> Stores {
        Stores {
            build: crate::xtra_vfx::build_hash(paks).unwrap_or_default(),
            effects: crate::xtra_niagara::known_layouts(paks),
            materials: std::fs::read(crate::app_dir().join("repakxtra-vfx-checked.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default(),
            blueprints: crate::xtra_layout::load_done(),
            of: (crate::xtra_broken::game_containers(paks).iter().map(|c| c.2).max().unwrap_or(0), crate::xtra_vfx::usmap_hash(usmap)),
            animations: crate::xtra_anims::load_done(),
            meshes: crate::xtra_mesh::load_done(),
        }
    }
}

/// What the scan itself has stored for a mod as it is now: per check, whether it is marked and the reason given.
fn stored(utoc: &Path, paks: &Path, of: &Stores) -> HashMap<&'static str, (bool, Option<String>)> {
    let Stores { build, effects, materials, .. } = of;
    let mut out = HashMap::new();
    if let Some(said) = crate::xtra_layout::found_now(&of.blueprints, utoc, of.of.0, &of.of.1, build) {
        out.insert("blueprints", (said.is_some(), said));
    }
    if let Some(old) = crate::xtra_anims::told(&of.animations, utoc, &crate::xtra_anims::scan_id_in(&of.of.1, build)) {
        out.insert("animations", (old, None));
    }
    if let Some(said) = crate::xtra_mesh::scan_pass::told(&of.meshes, utoc, build) {
        out.insert("meshes", (said.is_some(), said));
    }
    if let Some(listing) = crate::xtra_uat_cli::listing_saved(utoc, paks).filter(|l| !crate::xtra_uat_cli::unsure(l)) {
        out.insert("marks", (listing.iter().any(|(_, _, mark)| matches!(mark.as_str(), "stale" | "damaged")), None));
    }
    let Some((size, at)) = crate::xtra_broken::file_stamp(utoc) else { return out };
    if let Some(old) = effects.as_ref().and_then(|(rest, all)| all.get(&format!("{}|{size}|{at}|{rest}", crate::xtra_broken::checked_key(utoc)))) {
        out.insert("effects", (*old, None));
    }
    let record = &materials[crate::xtra_broken::decoder_key(utoc, crate::xtra_vfx::parser_id())];
    if record["generation"] == build.as_str() && record["unknown"].is_null() {
        out.extend(record["old_layout"].as_bool().map(|old| ("materials", (old, None))));
        // outdated by either: only without an older layout is it said of the shaders
        if record["old_layout"] == false {
            out.extend(record["outdated"].as_bool().map(|old| ("shaders", (old, None))));
        }
    }
    out
}

/// Runs the pass over the mods a scan just finished and writes both answers side by side to repakxtra-scan-pass.json: how many differ.
pub(crate) async fn shadow(paks: PathBuf, usmap: String, mod_paths: Vec<String>) -> Option<usize> {
    let mods: Vec<PathBuf> = mod_paths.iter().map(PathBuf::from).filter(|p| !crate::xtra_builtins::in_folder(p)).filter_map(|p| crate::xtra_vfx_check::selected_toc(&p).ok()).filter(|p| p.is_file()).collect();
    let found = match answers(&paks, &usmap, &mods, Arc::new(|| false), Arc::new(|_, _, _| {})).await {
        Ok(found) => found,
        Err(e) => {
            log::warn!("[scan pass] {e}");
            return None;
        }
    };
    let stores = Stores::open(&paks, &usmap);
    let store = crate::app_dir().join("repakxtra-scan-pass.json");
    let mut all: BTreeMap<String, serde_json::Value> = std::fs::read(&store).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let mut differ = 0;
    for (utoc, answer) in found {
        let theirs = stored(&utoc, &paks, &stores);
        let row = match answer {
            Err(why) => serde_json::json!({ "asks": why }),
            Ok(a) => a.into_iter().map(|(name, a)| {
                let scan = theirs.get(name);
                if a.old.is_some() && scan.is_some_and(|(old, said)| a.old != Some(*old) || a.said != *said) {
                    differ += 1;
                    log::warn!("[scan pass] {} {name}: {:?} here, {scan:?} by the scan", utoc.display(), (a.old, &a.said));
                }
                (name.to_string(), serde_json::json!({ "pass": a, "scan": scan.map(|s| s.0) }))
            }).collect::<serde_json::Map<_, _>>().into(),
        };
        all.insert(crate::xtra_broken::checked_key(&utoc), row);
    }
    said(&format!("{differ} answers differ from the scan's"));
    if let Err(e) = serde_json::to_string(&all).map_err(std::io::Error::other).and_then(|t| crate::xtra_datadir::write_atomic(&store, &t)) {
        log::warn!("[scan pass] {}: {e}", store.display());
    }
    Some(differ)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn mods_of_two_ages_need_the_older_mappings_of_both() {
        let at = |y, m, d| chrono::NaiveDate::from_ymd_opt(y, m, d).unwrap().and_hms_opt(12, 0, 0).unwrap().and_utc().timestamp() as u64;
        let builds = |made: Vec<u64>| async move { older_for(4_265_000, made).await.iter().map(|o| crate::xtra_niagara::usmap_build(&o.path().to_string_lossy()).unwrap()).collect::<Vec<_>>() };
        let (new, old) = (builds(vec![at(2026, 12, 20)]).await, builds(vec![at(2026, 10, 25)]).await);
        assert_eq!((new[0], old[0]), (4_228_930, 3_962_284), "the newest from before each was made");
        let both = builds(vec![at(2026, 10, 25), at(2026, 12, 20), at(2026, 10, 25)]).await;
        assert_eq!(both[0], new[0], "the newest mods' first");
        assert_eq!(both.iter().collect::<BTreeSet<_>>(), new.iter().chain(&old).collect(), "all of both");
        assert_eq!(both.iter().collect::<BTreeSet<_>>().len(), both.len(), "each once");
        assert!(builds(vec![]).await.is_empty(), "no mod needs none");
    }

    #[test]
    fn an_answer_asked_twice_at_once_is_found_once_and_an_error_is_asked_again() {
        let (sure, finds) = (Sure::<u8, usize>(Mutex::new(Vec::new())), AtomicUsize::new(0));
        let ask = |key, said: Result<usize, String>| sure.get(key, || { finds.fetch_add(1, Ordering::SeqCst); std::thread::sleep(std::time::Duration::from_millis(30)); said });
        std::thread::scope(|s| (0..4).map(|_| s.spawn(|| ask(1, Ok(2)))).collect::<Vec<_>>().into_iter().for_each(|t| assert_eq!(t.join().unwrap(), Ok(2))));
        assert_eq!(finds.swap(0, Ordering::SeqCst), 1);
        assert_eq!(ask(1, Ok(9)), Ok(2));
        assert!(ask(2, Err("unsure".into())).is_err());
        assert_eq!(ask(2, Ok(3)), Ok(3));
        assert_eq!(finds.load(Ordering::SeqCst), 2);
    }

    fn structs(list: &[(&str, Option<&str>, &[(u16, &str, &str)])]) -> Structs {
        list.iter().map(|(n, parent, props)| ((*n).into(), (parent.map(Arc::from), props.iter().map(|p| p.0 + 1).max().unwrap_or(0), props.iter().map(|(i, p, t)| (*i, 1, (*p).into(), (*t).into())).collect()))).collect()
    }

    fn enums() -> Enums {
        [("EBlend".into(), vec![(0, "Opaque".into()), (1, "Masked".into()), (4, "Max".into())])].into()
    }

    /// A material: Guid 0, Slot 1, Names 2, Overrides 3, Path 4 (read by the tool only). `moved`: the overrides gained a first property.
    fn layout(moved: bool) -> Layout {
        let overrides: &[(u16, &str, &str)] = if moved { &[(0, "New", "Bool"), (1, "Clip", "Float"), (2, "Blend", "Enum<EBlend>")] } else { &[(0, "Clip", "Float"), (1, "Blend", "Enum<EBlend>")] };
        let own: &[(u16, &str, &str)] = &[(0, "Id", "Struct<Guid>"), (1, "Slot", "Int"), (2, "Names", "Array<Struct<Entry>>"), (3, "Base", "Struct<MaterialInstanceBasePropertyOverrides>"), (4, "Path", "SoftObject"), (6, "Label", "Name")];
        Layout::of(MATERIAL, &structs(&[(MATERIAL, None, own), (OVERRIDES, None, overrides), ("Entry", None, &[(0, "Key", "Name"), (1, "On", "Bool")])]), &enums()).unwrap()
    }

    /// A header of one fragment: `skip`, `count` values, none marked zero.
    fn head(skip: u16, count: u16) -> Vec<u8> {
        (skip | 256 | count << 9).to_le_bytes().to_vec()
    }

    fn names() -> Vec<Name> {
        ["A", "B"].iter().map(|t| Name { text: (*t).into(), hash: 0 }).collect()
    }

    /// A material whose overrides are `clip` and blend mode `blend`, stored in the layout before the move.
    fn material(clip: f32, blend: u8) -> Vec<u8> {
        [head(3, 1), head(0, 2), clip.to_le_bytes().to_vec(), vec![blend], vec![0; 4]].concat()
    }

    fn reading(data: &[u8], moved: bool) -> Reading {
        read_all(&[data], &names(), &layout(moved)).unwrap()
    }

    #[test]
    fn a_material_reads_whole_by_its_own_layout_and_not_by_another() {
        let data = material(0.5, 1);
        let then = reading(&data, false).unwrap();
        assert_eq!(then[0].rest, data.len());
        assert_eq!(overrides(&then).unwrap().values.iter().map(|v| v.0.as_str()).collect::<Vec<_>>(), ["Clip", "Blend"]);
        assert_ne!(reading(&data, true).unwrap()[0].values, then[0].values, "a flag and a float take as much as a float and an enum");
        let clip = [head(3, 1), head(0, 1), 0.5f32.to_le_bytes().to_vec(), vec![0; 4]].concat();
        assert!(reading(&clip, false).is_some());
        assert_eq!(reading(&clip, true), None, "read as a flag, the rest of the float is no GUID flag");
    }

    #[test]
    fn what_stops_the_tool_is_raw_and_what_is_not_proven_is_unsure() {
        let (l, n) = (layout(false), names());
        let r = |parts: &[Vec<u8>]| read(&parts.concat(), &n, &l).map(|r| r.rest);
        let end = vec![0u8; 4];
        assert_eq!(r(&[head(1, 1), vec![7, 0, 0, 0], end.clone()]), Ok(10));
        assert_eq!(r(&[head(5, 1), vec![0; 8]]), Err(Stop::Raw), "an index the class does not name");
        assert_eq!(r(&[head(7, 1), vec![0; 8]]), Err(Stop::Raw), "an index past the class");
        assert_eq!(r(&[head(1, 1), vec![7, 0]]), Err(Stop::Raw), "too short");
        assert_eq!(r(&[head(1, 1), vec![7, 0, 0, 0], vec![2, 0, 0, 0]]), Err(Stop::Raw), "a GUID flag of 2");
        assert_eq!(r(&[head(1, 1), vec![7, 0, 0, 0], vec![1, 0, 0, 0], vec![9; 16]]), Ok(26), "a GUID");
        assert_eq!(r(&[head(2, 1), vec![255; 4], end.clone()]), Err(Stop::Raw), "a negative count");
        assert_eq!(r(&[head(2, 1), vec![90, 0, 0, 0], end.clone()]), Err(Stop::Raw), "a count past the end");
        assert_eq!(r(&[head(4, 1), vec![0; 8]]), Err(Stop::Unsure("a value read only by the tool")));
        assert_eq!(r(&[head(6, 1), vec![9, 0, 0, 0, 0, 0, 0, 0], end.clone()]), Err(Stop::Unsure("a name out of range")));
        // out of range and then certainly unread: the package is unread however the name is handled
        assert_eq!(r(&[head(6, 1), vec![9, 0, 0, 0, 0, 0, 0, 0], vec![2, 0, 0, 0]]), Err(Stop::Raw));
        let blend = |v: u8| r(&[head(3, 1), head(1, 1), vec![v], end.clone()]);
        assert_eq!((blend(1), blend(2), blend(9)), (Ok(9), Err(Stop::Raw), Ok(9)), "a value inside the enum with no member stops the tool, one past it does not");
    }

    #[test]
    fn a_zero_marked_value_reads_nothing_and_equals_a_stored_zero_only_in_the_overrides() {
        let (l, n) = (layout(false), names());
        // one fragment of two values with zero marks: the first is marked
        let marked = [head(3, 1), (128u16 | 256 | 2 << 9).to_le_bytes().to_vec(), vec![1], vec![1], vec![0; 4]].concat();
        let (a, b) = (read(&marked, &n, &l).unwrap(), read(&material(0.0, 1), &n, &l).unwrap());
        assert_eq!(a.overrides, b.overrides);
        assert_ne!(a.values, b.values, "the mark is part of what the tool compares elsewhere");
        assert_eq!(a.rest, marked.len());
    }

    #[test]
    fn layouts_are_equal_only_with_the_same_enum_members_and_order() {
        assert_eq!(layout(false), layout(false));
        assert_ne!(layout(false), layout(true));
        let own: &[(u16, &str, &str)] = &[(0, "Blend", "Enum<EBlend>")];
        let s = structs(&[(MATERIAL, None, own)]);
        let mut more = enums();
        more.get_mut("EBlend").unwrap().push((5, "New".into()));
        assert_ne!(Layout::of(MATERIAL, &s, &enums()).unwrap(), Layout::of(MATERIAL, &s, &more).unwrap());
        assert!(Layout::of(MATERIAL, &structs(&[(MATERIAL, Some("Gone"), own)]), &enums()).is_err(), "a parent the mappings lack");
        let cased = structs(&[(MATERIAL, None, &[(0, "E", "Struct<Entry>")]), ("Entry", None, &[]), ("ENTRY", None, &[])]);
        assert_eq!(Layout::of(MATERIAL, &cased, &enums()).unwrap().0[0].props[0].as_ref().unwrap().ty, Ty::Other, "a name two structs share");
    }

    /// Values that name themselves: names are places in `TAGS`.
    const TAGS: [&str; 12] = ["None", "Parent", "ObjectProperty", "Values", "ArrayProperty", "StructProperty", "ScalarParameterValue", "ParameterValue", "FloatProperty", "Vector4", "Mode", "ByteProperty"];
    fn tag(parts: &[(&str, usize)]) -> Vec<u8> {
        parts.iter().flat_map(|(kind, v)| match *kind {
            "name" => (*v as u64).to_le_bytes().to_vec(),
            "int" => (*v as u32).to_le_bytes().to_vec(),
            "zeros" => vec![0; *v],
            _ => vec![*v as u8],
        }).collect()
    }
    fn tagged(data: &[u8]) -> Result<(), String> {
        read_tagged(data, &TAGS.iter().map(|t| Name { text: (*t).into(), hash: 0 }).collect::<Vec<_>>()).map(|_| ())
    }

    #[test]
    fn values_that_name_themselves_are_read_only_with_every_length_right() {
        let float = |len: usize| tag(&[("name", 7), ("name", 8), ("int", len), ("int", 0), ("byte", 0), ("int", 0)]);
        let element = [float(4), tag(&[("name", 0)])].concat();
        let array = |of: usize, inner: usize| {
            let own = [tag(&[("int", 2), ("name", 3), ("name", 5), ("int", inner), ("int", 0), ("name", of), ("zeros", 16), ("byte", 0)]), element.repeat(2)].concat();
            [tag(&[("name", 3), ("name", 4), ("int", own.len()), ("int", 0), ("name", 5), ("byte", 0)]), own].concat()
        };
        let parent = tag(&[("name", 1), ("name", 2), ("int", 4), ("int", 0), ("byte", 0), ("int", 7)]);
        let mode = tag(&[("name", 10), ("name", 11), ("int", 1), ("int", 0), ("name", 0), ("byte", 0), ("byte", 3)]);
        let end = tag(&[("name", 0), ("int", 0)]);
        let all = |array: Vec<u8>| tagged(&[parent.clone(), array, mode.clone(), end.clone()].concat());
        assert_eq!(all(array(6, element.len() * 2)), Ok(()));
        assert!(all(array(6, element.len())).unwrap_err().contains("length"), "an array's own length");
        assert!(all(array(9, element.len() * 2)).unwrap_err().contains("struct"), "a struct the tool reads its own way");
        assert!(tagged(&[float(8), end.clone()].concat()).unwrap_err().contains("length"));
        assert!(tagged(&[parent.clone(), tag(&[("name", 0)])].concat()).unwrap_err().contains("cut short"), "no flag at the end");
        assert!(tagged(&tag(&[("name", 40), ("name", 8)])).unwrap_err().contains("out of range"));
        assert!(tagged(&tag(&[("name", 1), ("name", 9), ("int", 4), ("int", 0), ("byte", 0), ("int", 7)])).unwrap_err().contains("type"));
    }

    #[test]
    fn a_few_bytes_that_stand_for_many_long_names_are_not_copied_out() {
        let names: Vec<Name> = ["None", "Rows", "ArrayProperty", "StructProperty", "ObjectProperty", "NameProperty", &"s".repeat(1000)].iter().map(|t| Name { text: (*t).into(), hash: 0 }).collect();
        let array = |of: usize, own: Vec<u8>| [tag(&[("name", 1), ("name", 2), ("int", own.len()), ("int", 0), ("name", of), ("byte", 0)]), own].concat();
        // 50 structs that hold nothing, each 8 bytes in the file
        let structs = array(3, tag(&[("int", 50), ("name", 1), ("name", 3), ("int", 400), ("int", 0), ("name", 6), ("zeros", 17), ("zeros", 400)]));
        let objects = array(4, tag(&[("int", 1000), ("zeros", 4000)]));
        let words = tag(&[("name", 6), ("name", 5), ("int", 8), ("int", 0), ("byte", 0), ("name", 6)]).repeat(10);
        for (what, one) in [("structs", structs), ("objects", objects), ("names", words)] {
            let data = [one, tag(&[("name", 0), ("int", 0)])].concat();
            let read = |room: Room| tagged_in(&data, &names, room).map(|t| t.1);
            assert_eq!(read(Room::of_package()), Ok(data.len()), "{what}");
            assert_eq!(read(Room::new(20_000)), Err("values that name themselves: too large".into()), "{what}");
        }
    }

    #[test]
    fn a_nanite_override_is_a_flag_the_material_when_set_and_its_fields() {
        let s = structs(&[(MATERIAL, None, &[(0, "Nanite", "Struct<MaterialOverrideNanite>")]), (NANITE, None, &[(0, "Path", "SoftObject"), (1, "On", "Bool")])]);
        let l = Layout::of(MATERIAL, &s, &enums()).unwrap();
        let r = |parts: &[Vec<u8>]| read(&parts.concat(), &names(), &l);
        let zeros = [(128u16 | 256 | 2 << 9).to_le_bytes().to_vec(), vec![3], vec![0; 4]].concat();
        let word = |v: u32| v.to_le_bytes().to_vec();
        assert_eq!(r(&[head(0, 1), word(0), zeros.clone()]).unwrap().rest, 13);
        let (one, two) = (r(&[head(0, 1), word(1), word(5), zeros.clone()]).unwrap(), r(&[head(0, 1), word(1), word(6), zeros.clone()]).unwrap());
        assert_eq!(one.rest, 17);
        assert_ne!(one.values, two.values, "the material it names");
        assert_eq!(r(&[head(0, 1), word(2), zeros]), Err(Stop::Raw), "a flag of 2");
        assert_eq!(r(&[head(0, 1), word(0), head(0, 1), vec![0; 40]]), Err(Stop::Unsure("a value read only by the tool")), "a stored path");
    }

    #[test]
    fn a_cut_off_older_mapping_leaves_the_current_file_available() {
        let temp = tempfile::tempdir().unwrap();
        let current = temp.path().join("5.3.2-4300021+++x.usmap");
        let older = temp.path().join("5.3.2-4265000+++x.usmap");
        let minimal = [&[0xc4, 0x30, 0, 0][..], &12u32.to_le_bytes(), &12u32.to_le_bytes(), &[0; 12]].concat();
        std::fs::write(&current, minimal).unwrap();
        std::fs::write(&older, [0xc4, 0x30]).unwrap();
        let mappings = Mappings::load(&[current, older]).unwrap();
        assert_eq!(mappings.maps.len(), 2);
        assert_eq!(mappings.maps[0].build, 4300021);
        assert!(mappings.maps[1].layout.is_none());
    }

    #[test]
    fn a_class_beside_the_materials_is_passed_over_only_while_all_mappings_store_it_the_same() {
        let of = |fields: &[(u16, &str, &str)]| Layout::of(USER_DATA, &structs(&[(USER_DATA, None, fields)]), &enums()).ok();
        let notes = || of(&[(0, "MetaData", "Map<Name, Str>")]);
        assert!(stored_alike(&[notes(), notes()]));
        assert!(!stored_alike(&[notes(), of(&[(0, "New", "Bool"), (1, "MetaData", "Map<Name, Str>")])]));
        assert!(!stored_alike(&[notes(), None]) && !stored_alike(&[None, None]) && !stored_alike(&[]));
        assert!(!stored_alike(&[of(&[(0, "MetaData", "Map<Name, Struct<Entry>>")]), of(&[(0, "MetaData", "Map<Name, Struct<Entry>>")])]));
    }

    fn told(today: Reading, copy: &Copy, age: Age, older: Vec<(u64, Reading)>, data: &[u8]) -> Result<Fact, String> {
        judge(&[data], today, copy, age, older.into_iter().map(Ok))
    }

    #[test]
    fn a_material_is_told_by_the_games_copy_then_by_the_older_layout_that_reads_it() {
        let data = material(0.5, 1);
        let then = || reading(&data, false);
        let game = |data: &[u8]| Copy::Here(overrides(&reading(data, false).unwrap()).cloned());
        // another whole reading of the same bytes
        let other = || Some(vec![Read { values: vec![1], rest: data.len(), overrides: None }]);
        let two = Err("reads whole in two layouts".to_string());
        assert_eq!(told(None, &Copy::Absent, Age::Unknown, vec![(9, None), (8, then())], &data), Ok(Fact::Old(8)));
        assert_eq!(told(None, &Copy::Absent, Age::Unknown, vec![(9, None)], &data), Err("read by no mappings".into()));
        assert_eq!(told(then(), &Copy::Absent, Age::Newer, vec![], &data), Ok(Fact::Current), "made since the move");
        assert_eq!(told(then(), &Copy::Absent, Age::Unknown, vec![], &data), Err("no older mappings to ask".into()));
        assert_eq!(told(then(), &Copy::Absent, Age::Unknown, vec![(9, None)], &data), Ok(Fact::Current), "read whole today only");
        assert_eq!(told(then(), &Copy::Absent, Age::Unknown, vec![(9, then())], &data), Ok(Fact::Current), "the same in both");
        assert_eq!(told(other(), &Copy::Absent, Age::Unknown, vec![(9, then())], &data), two);
        assert_eq!(told(then(), &game(&data), Age::Unknown, vec![], &data), Ok(Fact::Current), "the game's overrides");
        assert_eq!(told(other(), &game(&data), Age::Unknown, vec![(9, then())], &data), Ok(Fact::Old(9)), "the game's overrides by the older reading");
        assert_eq!(told(other(), &game(&material(0.25, 1)), Age::Newer, vec![(9, then())], &data), Ok(Fact::Current));
        // held by an older one that reads it as today's do: no even older one makes it old
        assert_eq!(told(other(), &game(&material(0.25, 1)), Age::Unknown, vec![(9, then()), (8, other()), (7, then())], &data), two);
        assert_eq!(told(then(), &Copy::Unsure("why".into()), Age::Newer, vec![], &data), Err("why".into()));
    }

    #[test]
    fn the_full_check_is_skipped_only_with_every_material_told() {
        let materials = || Answer { old: Some(false), looked: 2, ..Answer::default() };
        let shaders = |kind| Answer { old: Some(false), kind, ..Answer::default() };
        let asks = || BTreeMap::from([("unsure".to_string(), 1)]);
        for kind in ["current", "custom", "none", "outdated"] { assert_eq!(all_told(&materials(), &shaders(Some(kind)), 2), Ok(())) }
        assert_eq!(all_told(&Answer { old: Some(true), ..materials() }, &shaders(Some("current")), 2), Ok(()));
        assert!(all_told(&materials(), &shaders(None), 2).is_err());
        assert!(all_told(&materials(), &shaders(Some("current")), 3).is_err(), "a material not looked at");
        assert!(all_told(&Answer { old: None, ..materials() }, &shaders(Some("current")), 2).is_err());
        for old in [Some(true), Some(false)] { assert!(all_told(&Answer { old, asks: asks(), ..materials() }, &shaders(Some("current")), 2).is_err()) }
        assert!(all_told(&materials(), &Answer { asks: asks(), ..shaders(Some("none")) }, 2).is_err());
    }

    #[test]
    fn a_mod_is_old_by_one_package_and_current_only_by_all() {
        let ask = || Fact::Ask("why".into());
        let fold = |all: &[Fact]| fold(&all.iter().cloned().enumerate().collect::<Vec<_>>());
        assert_eq!(fold(&[Fact::Current, ask(), Fact::Old(1)]).old, Some(true));
        assert_eq!(fold(&[Fact::Current, ask()]).old, None);
        assert_eq!(fold(&[Fact::Current, Fact::Current]).old, Some(false));
        assert_eq!(fold(&[ask(), ask()]).asks["why"], 2);
        assert_eq!(fold(&[Fact::Current, Fact::Unreadable]).old, None, "nothing to compare with is not a match");
        let marked = |mark| Fact::Marked { class: String::new(), mark, disputed: false };
        assert_eq!((fold(&[marked("")]).old, fold(&[marked("moved")]).old, fold(&[marked("stale")]).old), (Some(false), Some(false), Some(true)));
    }

    #[test]
    fn dates_between_two_of_one_answer_are_not_asked() {
        let asked = Mutex::new(Vec::new());
        let step = |d: u64| if d == 0 { 9 } else { usize::from(d >= 40) + usize::from(d >= 41) + usize::from(d >= 900) };
        let dates: Vec<u64> = (0..1000).rev().chain([5, 5]).collect();
        let told = stepped(&dates, |d| {
            asked.lock().unwrap().push(d);
            step(d)
        });
        assert!(told.len() == 1000 && told.iter().all(|(d, t)| *t == step(*d)));
        let mut asked = asked.into_inner().unwrap();
        let n = asked.len();
        asked.sort_unstable();
        asked.dedup();
        assert!(n < 40 && asked.len() == n, "{n} asked");
        for dates in [&[][..], &[0], &[7], &[0, 7], &[40, 39]] {
            assert!(stepped(dates, step).iter().all(|(d, t)| *t == step(*d) && dates.contains(d)));
        }
    }

    #[cfg(windows)]
    #[test]
    fn every_thread_of_the_work_gives_way() {
        // SAFETY: the pseudo handle of the thread that asks
        let mine = || unsafe { GetThreadPriority(GetCurrentThread()) };
        let was = mine();
        let all = quietly(|| {
            use rayon::prelude::*;
            let mut all: Vec<i32> = (0..64).into_par_iter().map(|_| mine()).collect();
            all.extend(spread(&[0; 64], |_| mine()));
            all.push(mine());
            all
        });
        assert!(all.unwrap().iter().all(|p| *p == -1));
        assert_eq!(mine(), was, "the caller's own stays");
    }

    #[test]
    fn a_mod_is_whole_only_with_every_package_listed_and_its_bulk_data_there() {
        use crate::xtra_container_write::{chunk_id, write, Chunk, PACKAGE_DATA};
        let dir = tempfile::tempdir().unwrap();
        let made = |name: &str, second: Option<&str>| {
            let utoc = dir.path().join(format!("{name}.utoc"));
            let chunk = |id, path: Option<&str>, len| Chunk { id, path: path.map(String::from), data: vec![7; len], store: None };
            write(&utoc, &[chunk(chunk_id(1, PACKAGE_DATA), Some("A/T_A.uasset"), 64), chunk(chunk_id(2, PACKAGE_DATA), second, 64), chunk(chunk_id(1, 2), Some("A/T_A.ubulk"), 200_000)], &|_| None).unwrap();
            std::fs::write(utoc.with_extension("pak"), crate::xtra_container_write::empty_pak(&aes_key())).unwrap();
            utoc
        };
        let read = |utoc: &Path| open(utoc, Dated { age: Age::Unknown, older: Vec::new() }).unwrap();
        assert!(read(&made("listed", Some("A/B.uasset"))).whole());
        assert!(!read(&made("map", Some("A/B.umap"))).whole() && !read(&made("unlisted", None)).whole());
        let textures = crate::xtra_scan_textures::Textures::new(Arc::new(crate::xtra_asset_answers::tests::schema()), &structs(&[]));
        let wants = |name: &str, second: Option<&str>| textures.wants(&read(&made(name, second)));
        assert_eq!((wants("both", Some("A/B.uasset")), wants("a_map", Some("A/B.umap"))), (Ok(vec![0]), Ok(vec![0])));
        assert!(wants("one_unnamed", None).is_err(), "the package without a name could be a texture that is not fine");
        // as many names as packages, and still one package without its own
        let utoc = dir.path().join("miscounted.utoc");
        let chunk = |id, path: Option<&str>| Chunk { id, path: path.map(String::from), data: vec![7; 64], store: None };
        write(&utoc, &[chunk(chunk_id(1, PACKAGE_DATA), Some("A/T_A.uasset")), chunk(chunk_id(2, PACKAGE_DATA), None), chunk(chunk_id(1, 2), Some("A/B.uasset"))], &|_| None).unwrap();
        std::fs::write(utoc.with_extension("pak"), crate::xtra_container_write::empty_pak(&aes_key())).unwrap();
        assert!(!read(&utoc).named());
        let utoc = made("cut", Some("A/B.uasset"));
        assert_eq!(read(&utoc).bulk_len(&chunk_id(1, PACKAGE_DATA), 2), Some(200_000));
        let ucas = utoc.with_extension("ucas");
        let bytes = std::fs::read(&ucas).unwrap();
        std::fs::write(&ucas, &bytes[..bytes.len() - 100_000]).unwrap();
        assert_eq!(read(&utoc).bulk_len(&chunk_id(1, PACKAGE_DATA), 2), None, "a mip that is not there is never told fine");
    }

    fn every() -> Asked {
        Arc::new(|_, _| true)
    }

    #[test]
    fn a_check_not_asked_of_a_mod_reads_none_of_it_and_never_says_it_is_fine() {
        struct Looks(AtomicUsize);
        impl Check for Looks {
            fn name(&self) -> &'static str {
                "looks"
            }
            fn wants(&self, m: &Mod) -> Result<Vec<usize>, String> {
                Ok((0..m.len()).collect())
            }
            fn look(&self, _: &Mod, seen: &[(usize, &Loaded)], _: &Names) -> Vec<Fact> {
                self.0.fetch_add(seen.len(), Ordering::SeqCst);
                seen.iter().map(|_| Fact::Current).collect()
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let mods = made_mods(dir.path(), &[("A", 3), ("B", 5)]);
        let scripts = crate::xtra_asset_answers::tests::schema().scripts;
        let told = |asked: Asked| {
            let looks = Looks(AtomicUsize::new(0));
            let found = run(&mods, &[&looks, &Counts], &asked, &scripts, &mut HashMap::new(), &(Arc::new(|| false) as Halt), &(Arc::new(|_: usize, _: usize, _: &Path| {}) as Progress)).unwrap();
            (looks.0.into_inner(), found.into_iter().map(|a| a.unwrap().into_iter().map(|a| (a.old, a.looked, a.asks.is_empty())).collect::<Vec<_>>()).collect::<Vec<_>>())
        };
        let (fine, untold) = (|n: usize| (Some(false), n, true), (None, 0, false));
        // its own first look, and the one after the lost objects are known
        assert_eq!(told(every()), (16, vec![vec![fine(3); 2], vec![fine(5); 2]]));
        assert_eq!(told(Arc::new(|u, check| check == "counts" || u.ends_with("A_9999999_P.utoc"))), (6, vec![vec![fine(3); 2], vec![untold, fine(5)]]));
        assert_eq!(told(Arc::new(|_, _| false)), (0, vec![vec![untold; 2]; 2]));
    }

    #[test]
    fn a_stopped_run_answers_nothing() {
        let scripts = crate::xtra_asset_answers::tests::schema().scripts;
        let run = |stop: bool| run(&[], &[], &every(), &scripts, &mut HashMap::new(), &(Arc::new(move || stop) as Halt), &(Arc::new(|_: usize, _: usize, _: &Path| {}) as Progress)).map(|a| a.len());
        assert_eq!((run(false), run(true)), (Ok(0), Err(STOPPED.to_string())));
        // told by the search as well: half of it would call objects lost that only were not reached
        assert_eq!((scripts.moved_unless(&[1], &|| true), scripts.moved_unless(&[1], &|| false)), (None, Some(HashMap::from([(1, None)]))));
    }

    /// Wants every package, asks for one lost object of each, and finds nothing wrong.
    struct Counts;

    impl Check for Counts {
        fn name(&self) -> &'static str {
            "counts"
        }
        fn wants(&self, m: &Mod) -> Result<Vec<usize>, String> {
            Ok((0..m.len()).collect())
        }
        fn look(&self, _: &Mod, seen: &[(usize, &Loaded)], names: &Names) -> Vec<Fact> {
            if !names.moved.contains_key(&7) {
                names.missing.lock().unwrap().insert(7);
            }
            seen.iter().map(|_| Fact::Current).collect()
        }
    }

    /// Every mod's packages in one group, each told by its own name.
    struct Whole;

    impl Check for Whole {
        fn name(&self) -> &'static str {
            "whole"
        }
        fn wants(&self, m: &Mod) -> Result<Vec<usize>, String> {
            Ok((0..m.len()).collect())
        }
        fn together(&self, m: &Mod) -> Vec<Vec<usize>> {
            vec![(0..m.len()).collect()]
        }
        fn look(&self, m: &Mod, seen: &[(usize, &Loaded)], _: &Names) -> Vec<Fact> {
            seen.iter().map(|(f, _)| Fact::Ask(m.raw(*f).to_string())).collect()
        }
    }

    #[test]
    fn a_long_group_taken_first_is_still_told_of_its_own_mod() {
        let dir = tempfile::tempdir().unwrap();
        let mods = made_mods(dir.path(), &[("A", 3), ("B", LONG), ("C", 2), ("D", LONG + 1)]);
        let told = Arc::new(Mutex::new(Vec::new()));
        let of = told.clone();
        let reading: Progress = Arc::new(move |at, _, p: &Path| of.lock().unwrap().push((at, p.to_path_buf())));
        let scripts = crate::xtra_asset_answers::tests::schema().scripts;
        let found = run(&mods, &[&Whole], &every(), &scripts, &mut HashMap::new(), &(Arc::new(|| false) as Halt), &reading).unwrap();
        for ((utoc, _), a) in mods.iter().zip(&found) {
            let (asks, name) = (&a.as_ref().unwrap()[0].asks, utoc.file_name().unwrap().to_string_lossy()[..1].to_string());
            assert!(asks.len() == [3, LONG, 2, LONG + 1][usize::from(name.as_bytes()[0] - b'A')] && asks.keys().all(|k| k.rsplit('/').next().unwrap().starts_with(&name)), "{name}: {asks:?}");
        }
        let mut told = std::mem::take(&mut *told.lock().unwrap());
        told.sort();
        assert_eq!(told.iter().map(|t| t.0).collect::<Vec<_>>(), [0, 1, 2, 3]);
        assert_eq!(told.into_iter().map(|t| t.1).collect::<BTreeSet<_>>().len(), 4, "each once");
    }

    #[test]
    fn a_group_past_the_whole_budget_is_left_to_the_current_scan_unread() {
        let dir = tempfile::tempdir().unwrap();
        let (utoc, dated) = made_mods(dir.path(), &[("A", 3)]).remove(0);
        let m = open(&utoc, dated).unwrap();
        let sizes: usize = (0..3).map(|f| m.container.entry_len(m.files[f].entry).unwrap() as usize * 3).sum();
        let read = |total: usize, files: Vec<usize>| {
            let pass = Pass { checks: &[&Whole], budget: Budget::new(total), key: aes_key(), read: Default::default(), parked: AtomicUsize::new(0) };
            let (loaded, _held) = pass.load(&m, &Unit { of: 0, files }, &[(0..3).collect()]);
            (loaded.iter().flatten().count(), pass.read[2].load(Ordering::Relaxed) > 0)
        };
        assert_eq!((read(sizes, vec![0, 1, 2]), read(sizes - 1, vec![0, 1, 2])), ((3, true), (0, false)));
        assert_eq!(read(1, vec![0]), (1, true), "one package alone still is");
    }

    fn made_mods(dir: &Path, of: &[(&str, usize)]) -> Vec<(PathBuf, Dated)> {
        of
            .iter()
            .map(|(n, count)| {
                let name = format!("{n}_9999999_P");
                let packages: Vec<String> = (0..*count).map(|i| format!("{n}_{i}")).collect();
                let bytes = crate::xtra_asset_shaders::tests::material(&[&[1; 60]]);
                crate::xtra_asset_shaders::tests::container(dir, &name, &packages.iter().map(|p| (p.as_str(), bytes.clone())).collect::<Vec<_>>());
                std::fs::write(dir.join(format!("{name}.pak")), crate::xtra_container_write::empty_pak(&aes_key())).unwrap();
                (dir.join(format!("{name}.utoc")), Dated { age: Age::Unknown, older: Vec::new() })
            })
            .collect()
    }

    #[test]
    fn a_stop_taken_back_never_leaves_a_mod_half_read() {
        let dir = tempfile::tempdir().unwrap();
        let mods = made_mods(dir.path(), &[("A", 6), ("B", 6)]);
        // on at one asking only: how often it was asked, and each mod's packages looked at
        let told = |at: usize| {
            let asked = Arc::new(AtomicUsize::new(0));
            let n = asked.clone();
            let stop: Halt = Arc::new(move || n.fetch_add(1, Ordering::SeqCst) == at);
            // of its own each time, since it remembers what it looked for
            let (mut moved, scripts) = (HashMap::new(), crate::xtra_asset_answers::tests::schema().scripts);
            let found = run(&mods, &[&Counts], &every(), &scripts, &mut moved, &stop, &(Arc::new(|_: usize, _: usize, _: &Path| {}) as Progress));
            (asked.load(Ordering::SeqCst), found.map(|all| all.into_iter().map(|a| a.map(|a| (a[0].looked, a[0].old))).collect::<Vec<_>>()))
        };
        let (asked, whole) = told(usize::MAX);
        assert_eq!(whole, Ok(vec![Ok((6, Some(false))); 2]));
        assert!(asked > 28, "{asked}");
        for at in 0..asked {
            assert_eq!(told(at).1, Err(STOPPED.to_string()), "on at asking {at} of {asked}");
        }
    }

    #[test]
    fn a_stop_taken_back_never_leaves_a_class_for_lost() {
        let search = |at: usize| {
            let n = AtomicUsize::new(0);
            let found = crate::xtra_asset_answers::tests::schema().scripts.moved_unless(&[1], &|| n.fetch_add(1, Ordering::SeqCst) == at);
            (n.into_inner(), found)
        };
        let (asked, whole) = search(usize::MAX);
        assert!(whole.is_some() && asked > 3);
        (0..asked).for_each(|at| assert_eq!(search(at).1, None, "on at asking {at} of {asked}"));
    }

    #[test]
    fn values_that_spell_out_to_far_more_than_they_are_stored_in_are_declined() {
        let wide: Vec<(u16, &str, &str)> = (0..100).map(|i| (i, "ALongNameForOneFlagOfMany", "Bool")).collect();
        let l = Layout::of(MATERIAL, &structs(&[(MATERIAL, None, &[(0, "All", "Array<Struct<Wide>>")]), ("Wide", None, &wide)]), &enums()).unwrap();
        let one = [(128u16 | 256 | 100 << 9).to_le_bytes().to_vec(), vec![255; crate::xtra_layout_write::mask_len(100)]].concat();
        let told = |n: u32| read(&[head(0, 1), n.to_le_bytes().to_vec(), one.repeat(n as usize), vec![0; 4]].concat(), &names(), &l).map(|r| r.values.len() > 100 * n as usize);
        assert_eq!((told(10), told(100_000)), (Ok(true), Err(Stop::Unsure("too large"))));
    }

    #[test]
    fn packages_never_hold_more_than_the_budget_and_come_back_in_order() {
        let (budget, now, most) = (Budget::new(100), Mutex::new(0usize), Mutex::new(0usize));
        let sizes: Vec<usize> = (0..200).map(|i| if i % 50 == 0 { 1000 } else { i % 60 }).collect();
        let out = spread(&sizes, |&n| {
            let _held = budget.take(n);
            {
                let mut u = now.lock().unwrap();
                *u += n.min(100);
                let mut m = most.lock().unwrap();
                *m = (*m).max(*u);
            }
            std::thread::yield_now();
            *now.lock().unwrap() -= n.min(100);
            n
        });
        assert_eq!(out, sizes);
        assert!(*most.lock().unwrap() <= 100);
        assert_eq!(*budget.used.lock().unwrap(), 0);
        assert!(spread(&[] as &[u8], |_| 1).is_empty());
    }

    /// How many game packages have the name of one of the mod's materials in another folder.
    fn namesakes(paks: &Path, utoc: &Path) -> usize {
        let bare = |k: &str| short(k).trim_end_matches(".uasset").trim_end_matches(".umap").to_string();
        let mine: HashSet<String> = Container::open(utoc, &aes_key()).unwrap().files().unwrap().iter().map(|f| match_key(&f.raw)).filter(|k| short(k).starts_with("mi_")).collect();
        let names: HashSet<String> = mine.iter().map(|k| bare(k)).collect();
        let index = Index::stock(paks, &aes_key()).unwrap();
        let theirs: HashSet<String> = index.containers().iter().flat_map(|c| c.files().unwrap_or_default()).filter(|f| is_package(&f.raw)).map(|f| match_key(&f.raw)).filter(|k| names.contains(&bare(k)) && !mine.contains(k)).collect();
        theirs.len()
    }

    fn newest_usmap() -> PathBuf {
        std::fs::read_dir(crate::vfx_updater::commands::managed_usmap_dir()).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "usmap")).max_by_key(|p| crate::xtra_niagara::usmap_build(&p.to_string_lossy())).expect("mappings")
    }

    /// SCAN_STORES: what a finished scan of the mods it names saved. SCAN_ALL: that scan's Paks, or a copy with the same file times. The app folder must be inside SCAN_BOX.
    #[tokio::test]
    #[ignore = "needs a mod library and the saved answers of a finished scan"]
    async fn the_run_beside_the_scan_finds_the_scans_own_answers() {
        use std::hash::{Hash, Hasher};
        let var = |n: &str| PathBuf::from(std::env::var(n).unwrap_or_else(|_| panic!("{n} is not set")));
        let (app, stores) = (crate::app_dir(), var("SCAN_STORES"));
        assert!(app.starts_with(var("SCAN_BOX")), "{}", app.display());
        let (parser, paks) = (crate::xtra_vfx::parser_id(), var("SCAN_ALL"));
        let (mut mods, mut was, mut scanned) = (Vec::new(), String::new(), PathBuf::new());
        std::fs::create_dir_all(app.join("mod-class-listings")).unwrap();
        for e in std::fs::read_dir(stores.join("mod-class-listings")).unwrap().flatten().filter(|e| e.path().is_file()) {
            let mut saved: serde_json::Value = serde_json::from_slice(&std::fs::read(e.path()).unwrap()).unwrap();
            let first = PathBuf::from(saved[0]["files"][0][0].as_str().unwrap());
            scanned = first.ancestors().find(|p| p.file_name().is_some_and(|n| n == "Paks")).unwrap().to_path_buf();
            let here = |p: &Path| paks.join(p.strip_prefix(&scanned).unwrap());
            let utoc = here(&first);
            for f in saved[0]["files"].as_array_mut().unwrap() {
                f[0] = here(Path::new(f[0].as_str().unwrap())).to_string_lossy().into();
            }
            was = saved[0]["parser"].as_str().unwrap().to_string();
            // the answers are of the same tool: only its id differs in a test build
            saved[0]["parser"] = parser.into();
            let mut name = std::collections::hash_map::DefaultHasher::new();
            utoc.hash(&mut name);
            parser.hash(&mut name);
            std::fs::write(app.join("mod-class-listings").join(format!("{:016x}.json", name.finish())), saved.to_string()).unwrap();
            mods.push(utoc.with_extension("pak").to_string_lossy().into_owned());
        }
        let key = |p: &Path| p.to_string_lossy().to_lowercase().replace('\\', "/");
        // the game's id is of its folder too, so the one saved is not this folder's
        let layouts: BTreeMap<String, serde_json::Value> = serde_json::from_slice(&std::fs::read(stores.join("repakxtra-layout-checked.json")).unwrap()).unwrap();
        let (first, build) = (layouts.values().next().unwrap(), crate::xtra_vfx::build_hash(&paks).unwrap());
        let old = first["generation"].as_str().unwrap();
        // the mappings' id is of their folder as well
        let usmap = newest_usmap().to_string_lossy().into_owned();
        let (read_with, mappings) = (first["usmap"].as_str().unwrap(), crate::xtra_vfx::usmap_hash(&usmap));
        for f in ["repakxtra-layout-checked.json", "repakxtra-anim-checked.json", "repakxtra-mesh-checked-v2.json", "repakxtra-vfx-checked.json", "repakxtra-vfx-layout-v2.json"] {
            std::fs::write(app.join(f), std::fs::read_to_string(stores.join(f)).unwrap().replace(&was, parser).replace(old, &build).replace(read_with, &mappings).replace(&key(&scanned), &key(&paks))).unwrap();
        }
        mods.sort();
        std::fs::write(app.join("vfx_settings.json"), serde_json::json!({ "usmapPath": usmap }).to_string()).unwrap();
        let differ = shadow(paks, usmap, mods.clone()).await;
        let rows: BTreeMap<String, serde_json::Value> = serde_json::from_slice(&std::fs::read(app.join("repakxtra-scan-pass.json")).unwrap()).unwrap();
        let mut both: BTreeMap<&str, [usize; 2]> = BTreeMap::new();
        for (name, a) in rows.values().filter_map(|r| r.as_object()).flatten().filter(|(_, a)| a["scan"].is_boolean()) {
            both.entry(name).or_default()[usize::from(a["pass"]["old"].is_null())] += 1;
        }
        // apart from "differ": the mods of an older game build, which the shipped scan does not tell
        let older: Vec<&String> = rows.iter().filter(|(_, r)| r["blueprints"]["pass"]["said"] == crate::xtra_layout::OLDER_GAME && r["blueprints"]["scan"] == false).map(|(k, _)| k).collect();
        eprintln!("{} mods, [answered by both, by the scan only] {both:?}, {differ:?} differ, {} of them of an older game build: {older:#?}", mods.len(), older.len());
        let named: Vec<&String> = older.iter().copied().filter(|k| !crate::xtra_scan_checks::tests::of_an_older_game(k)).collect();
        assert!(named.is_empty(), "not agreed: {named:#?}");
        assert_eq!(differ, Some(older.len()));
        // as many as today, by the scan only: more is a reader that got worse
        assert!(both.iter().all(|(c, b)| b[1] <= if *c == "blueprints" { 14 } else { 0 }), "too many left to the scan");
        assert!(["blueprints", "animations", "meshes", "marks", "materials", "effects", "shaders"].iter().all(|c| both.get(c).is_some_and(|b| b[0] >= 30)), "too few compared");
    }

    /// SCAN_LIB: the mods, SCAN_PAKS: the game's Paks, SCAN_ORACLE: the finished scan's answers, SCAN_OUT: written. The app folder holds the mappings.
    #[tokio::test]
    #[ignore = "needs a mod library and the answers of a finished scan"]
    async fn a_whole_library_is_answered_as_the_scan_does() {
        let var = |n: &str| std::env::var(n).unwrap_or_else(|_| panic!("{n} is not set"));
        let (lib, paks) = (PathBuf::from(var("SCAN_LIB")), PathBuf::from(var("SCAN_PAKS")));
        let oracle: BTreeMap<String, serde_json::Value> = serde_json::from_slice(&std::fs::read(var("SCAN_ORACLE")).unwrap()).unwrap();
        let saved: BTreeMap<String, serde_json::Value> = serde_json::from_slice(&std::fs::read(Path::new(&var("SCAN_STORES")).join("repakxtra-vfx-checked.json")).unwrap()).unwrap();
        // outdated or not, of the mods whose materials are in today's layout: of the others the scan does not say it of the shaders
        let shaders: HashMap<&str, bool> = saved.iter().filter(|(_, r)| r["old_layout"] == false).map(|(k, r)| (k.split('|').next().unwrap().split_once("/~mods/").unwrap().1, r["outdated"].as_bool().unwrap())).collect();
        let usmap = newest_usmap();
        let mods: Vec<PathBuf> = walkdir::WalkDir::new(&lib).sort_by_file_name().into_iter().flatten().map(walkdir::DirEntry::into_path).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("utoc")))
            // hidden folders hold another app's copies, which the saved answers leave out
            .filter(|p| !p.components().any(|c| c.as_os_str().to_string_lossy().starts_with('.'))).collect();
        let clock = std::time::Instant::now();
        let found = answers(&paks, &usmap.to_string_lossy(), &mods, Arc::new(|| false), Arc::new(|_, _, _| {})).await.unwrap();
        eprintln!("{} mods in {:.1}s (one run, profiling only)", mods.len(), clock.elapsed().as_secs_f32());
        let (mut wrong, mut out) = (Vec::new(), BTreeMap::new());
        // per check: answered, asked, old found, packages told old
        let mut sums: BTreeMap<&str, [usize; 4]> = BTreeMap::new();
        // answers compared with the scan's, those of mods it never asked, packages whose class and mark are the tool's, and marks
        let (mut compared, mut unasked, mut listed, mut disputed, mut marked) = (BTreeMap::<&str, usize>::new(), Vec::new(), 0, 0, Vec::new());
        let mut asks: BTreeMap<String, usize> = BTreeMap::new();
        let (mut listings, mut textures) = (0, 0);
        let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
        let mut older = Vec::new();
        for (utoc, answer) in &found {
            let rel = utoc.strip_prefix(&lib).unwrap().to_string_lossy().replace('\\', "/");
            let today = oracle.get(&rel);
            let answer = match answer {
                Err(why) => {
                    wrong.push(format!("{rel}: the whole mod was left: {why}"));
                    out.insert(rel, serde_json::json!({ "asks": why }));
                    continue;
                }
                Ok(a) => a,
            };
            for (name, a) in answer {
                if *name == "textures" && a.old == Some(false) {
                    textures += a.looked;
                }
                a.asks.iter().for_each(|(why, n)| *asks.entry(format!("{name}: {why}")).or_default() += n);
                if *name == "marks" && today.is_some_and(|t| t["classes"].as_object().is_some_and(|c| !c.is_empty())) {
                    listings += 1;
                    if a.looked == 0 || !a.asks.is_empty() {
                        wrong.push(format!("{rel}: classes the tool lists, and none or not all told here"));
                    }
                }
                if !matches!(*name, "effects" | "materials") {
                    if a.looked == 0 && a.asks.is_empty() {
                        if *name == "shaders" {
                            assert!(!shaders.contains_key(rel.to_lowercase().as_str()) && a.kind == Some("none"), "{rel}: no material of the game's here");
                        }
                        continue;
                    }
                    let s = sums.entry(name).or_default();
                    s[usize::from(a.old.is_none())] += 1;
                    s[2] += usize::from(a.old == Some(true));
                    s[3] += a.old_packages;
                    if *name == "marks" {
                        let theirs = today.map_or(&serde_json::Value::Null, |t| &t["classes"]);
                        for (file, class, mark) in &a.classes {
                            // the tool's list keeps the mount point's "../"
                            let theirs = &theirs[format!("../../../{file}")];
                            if theirs[0] == class.as_str() && theirs[1] == *mark {
                                listed += 1;
                            } else {
                                wrong.push(format!("{rel} {file}: {class:?} {mark:?} here, {theirs} by the tool"));
                            }
                        }
                        if theirs.as_object().is_none_or(|t| t.len() != a.looked) {
                            wrong.push(format!("{rel}: {} packages here, not as many by the tool", a.looked));
                        }
                        disputed += a.disputed.len();
                        marked.extend(a.marked.iter().map(|k| format!("{rel} {k}")));
                        continue;
                    }
                    let Some(old) = a.old else { continue };
                    if a.said.as_deref() == Some(crate::xtra_layout::OLDER_GAME) {
                        older.push(rel.clone());
                        let theirs = today.map(|t| &t[*name]);
                        if !crate::xtra_scan_checks::tests::of_an_older_game(&rel) || theirs.is_some_and(|t| t["old"] == true) {
                            wrong.push(format!("{rel} {name}: of an older game build here, {theirs:?} by the scan"));
                        }
                        continue;
                    }
                    if *name == "shaders" {
                        let kind = a.kind.unwrap();
                        *kinds.entry(kind).or_default() += 1;
                        assert!(!rel.starts_with("HumanTorch_") || kind == "none", "{rel}: {kind}, though its folders are none of the game's");
                        if let Some(&theirs) = shaders.get(rel.to_lowercase().as_str()) {
                            *compared.entry(name).or_default() += 1;
                            // what the scan saved as not outdated it saved for being current or its maker's own
                            if old != theirs || kind == "none" {
                                wrong.push(format!("{rel} shaders: {kind} here, outdated {theirs} by the scan"));
                            }
                        } else if old {
                            unasked.push(format!("{rel} shaders: {old} {kind}"));
                        }
                        continue;
                    }
                    match today.map(|t| &t[*name]).filter(|t| t.is_object()) {
                        Some(t) if t["partial"] == true && !old => {}
                        Some(t) => {
                            *compared.entry(name).or_default() += 1;
                            if t["old"] != old || t["said"].as_str() != a.said.as_deref() {
                                wrong.push(format!("{rel} {name}: {old} {:?} here, {t} by the scan", a.said));
                            }
                        }
                        None => unasked.push(format!("{rel} {name}: {old} {}", a.said.as_deref().unwrap_or_default())),
                    }
                    continue;
                }
                let scan = today.and_then(|t| if *name == "materials" { t["materials"].as_bool().or_else(|| t["complete"].as_bool().map(|_| false)) } else { t["effects"].as_bool() });
                let s = sums.entry(name).or_default();
                if scan.is_none() && a.looked == 0 {
                    continue; // nothing to answer, by either
                }
                s[usize::from(a.old.is_none())] += 1;
                s[2] += usize::from(a.old == Some(true));
                s[3] += a.old_packages;
                // the scan asks only mods of one category about their effects
                if *name == "effects" && scan.is_none() {
                    continue;
                }
                if a.old.is_some() && a.old != scan {
                    wrong.push(format!("{rel} {name}: {:?} here, {scan:?} by the scan", a.old));
                }
                let count = |k: &str| today.and_then(|t| t[k].as_u64()).unwrap_or(0) as usize;
                if *name == "materials" && a.looked != count("count") {
                    // the scan's extract goes by bare names, so it also counts the game's own packages of the same names
                    let also = namesakes(&paks, utoc);
                    if a.looked + also != count("count") {
                        wrong.push(format!("{rel}: {} materials here and {also} of the game's by the same names, {} by the scan", a.looked, count("count")));
                    }
                }
                if *name == "materials" && a.old.is_some() && a.asks.is_empty() && a.old_packages != count("rewritten") {
                    wrong.push(format!("{rel}: {} old materials here, {} by the scan", a.old_packages, count("rewritten")));
                }
            }
            out.insert(rel, answer.iter().map(|(n, a)| ((*n).to_string(), serde_json::json!(a))).collect::<serde_json::Map<_, _>>().into());
        }
        std::fs::write(var("SCAN_OUT"), serde_json::to_string_pretty(&out).unwrap()).unwrap();
        eprintln!("[answered, asked, old, old packages] {sums:?}");
        eprintln!("compared {compared:?}, {listed} packages with the tool's class and mark, {disputed} marks disputed, others {marked:?}");
        eprintln!("not asked by the scan: {} answers, those with a finding:", unasked.len());
        unasked.iter().filter(|u| !u.contains(": false ")).for_each(|u| eprintln!("  {u}"));
        eprintln!("shaders {kinds:?}");
        eprintln!("{} of an older game build, which the shipped scan does not tell: {older:#?}", older.len());
        // a game update can move a class they hold: then the scan tells them for that, and both say the same
        let told = |u: &Path| oracle.get(&u.strip_prefix(&lib).unwrap().to_string_lossy().replace('\\', "/")).is_some_and(|t| t["blueprints"]["old"] == true);
        let all = found.iter().filter(|(u, _)| crate::xtra_scan_checks::tests::of_an_older_game(&u.to_string_lossy()) && !told(u)).count();
        if older.len() != all {
            wrong.push(format!("{} of the {all} mods of an older game build told", older.len()));
        }
        eprintln!("asks: {asks:#?}");
        wrong.iter().take(40).for_each(|w| eprintln!("MISMATCH {w}"));
        assert!(wrong.is_empty(), "{} mismatches", wrong.len());
        assert!(found.len() >= 350 && oracle.len() >= 170, "{} mods, {} answers to compare", found.len(), oracle.len());
        let (m, e) = (sums["materials"], sums["effects"]);
        assert!(m[0] >= 150 && m[2] >= 30 && m[3] >= 9000, "too few materials answered: {m:?}");
        assert!(e[0] >= 40, "too few effects answered: {e:?}");
        assert!(sums["textures"][0] >= 91 && textures >= 1249, "too few textures told fine: {:?}, {textures}", sums["textures"]);
        assert!(compared["blueprints"] >= 34 && sums["blueprints"][2] >= 14, "too few Blueprint mods answered: {:?}", sums["blueprints"]);
        assert!(compared["animations"] >= 75, "too few animation mods answered");
        assert!(compared["meshes"] >= 88, "too few mesh mods answered");
        assert!(compared["shaders"] >= 93 && kinds["outdated"] >= 35, "too few mods' shaders compared: {kinds:?}");
        assert_eq!(listings, oracle.values().filter(|t| t["classes"].as_object().is_some_and(|c| !c.is_empty())).count() - oracle.keys().filter(|k| k.split('/').any(|c| c.starts_with('.'))).count(), "mods whose classes were compared");
        assert!(listed >= 38_602 && disputed >= 72, "too few packages listed");
    }
}
