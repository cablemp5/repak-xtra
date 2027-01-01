//! The built-in mods made straight from the game's containers: the same edits UAssetTool's JSON gets, each on its own bytes.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::{check_flags, usmap_ready, LOGO, LOGO_FLAGS, SKIP_INTRO, VISIBILITY_AFTER_SLOT, WARN, WARN_LEAVES};
use crate::xtra_asset_read::{trace, Block, Declared, Holds, Item, Kind, Pkg, Read, Scripts, Stop, Target};
use crate::xtra_iostore_read::Index;
use crate::xtra_update_types::Layouts;
use crate::xtra_vfx_engine::timed;
use crate::xtra_zen::{header, Package};

type Res<T> = Result<T, String>;

fn ensure(ok: bool, why: &str) -> Res<()> {
    if ok { Ok(()) } else { Err(why.into()) }
}

/// The installed game's own files and the mappings that read them.
pub(crate) struct Game {
    index: Arc<Index>,
    key: [u8; 32],
    scripts: Arc<Scripts>,
    usmap: PathBuf,
}

impl Game {
    pub(crate) fn open(paks: &Path, usmap: &str) -> Res<Game> {
        let key = crate::xtra_iostore_read::aes_key();
        let index = timed("the game's file list", || Index::stock(paks, &key))?;
        let scripts = timed("the game's native objects", || crate::xtra_native_route::natives(paks, &key))?;
        Ok(Game { index, key, scripts, usmap: usmap.into() })
    }

    /// None when the game does not have it.
    pub(crate) fn package(&self, rel: &str) -> Res<Option<Vec<u8>>> {
        let path = crate::xtra_ko::game_path(rel);
        if !self.index.has(&path) {
            return Ok(None);
        }
        self.index.package(&path, &self.key).map(Some).ok_or_else(|| format!("{rel} could not be read from the game"))
    }

    pub(crate) fn layouts(&self, packages: &[Pkg]) -> Res<Layouts> {
        timed("the mappings", || Layouts::of(&self.usmap, &self.scripts, packages))
    }

    pub(crate) fn pack(&self, packages: &[(String, Vec<u8>)], base: &Path) -> Res<()> {
        timed("the pack", || crate::xtra_container_write::pack_as_game(&self.index, &self.key, packages, base)).map(|_| ())
    }
}

/// A built-in at `out_base`. The inner error is final, the outer one leaves it to UAssetTool.
pub(super) fn make(id: &str, no_warning: bool, paks: &Path, usmap: &str, out_base: &Path) -> Res<Res<String>> {
    match id {
        crate::xtra_attack_defend::ID => return match usmap_ready(paks, usmap, &[crate::xtra_attack_defend::MODES.to_string()]) {
            Err(wait) => Ok(Err(wait)),
            Ok(()) => crate::xtra_attack_defend::make_here(paks, usmap, out_base).map(Ok),
        },
        crate::xtra_mvp::ID => return crate::xtra_mvp::make_here(paks, out_base).map(Ok),
        crate::xtra_stretch_hud::ID => return crate::xtra_stretch_hud::make_here(paks, usmap, out_base),
        crate::xtra_stretch_view::ID => return crate::xtra_stretch_view::make_here(paks, usmap, out_base),
        SKIP_INTRO => {}
        _ => return Err("the app has no build of its own for it".into()),
    }
    if let Err(wait) = usmap_ready(paks, usmap, &super::intro_files(no_warning)) {
        return Ok(Err(wait));
    }
    let game = Game::open(paks, usmap)?;
    let logo = game.package(LOGO)?.ok_or("the game has no startup logo table")?;
    let warn = if no_warning { None } else { game.package(WARN)? };
    let packages = [Some(&logo), warn.as_ref()].into_iter().flatten().map(|b| Pkg::read(b).ok_or("a package of no known shape")).collect::<Result<Vec<_>, _>>()?;
    let layouts = game.layouts(&packages)?;

    let (new, flipped) = logos_off(&logo, &packages[0], &layouts)?;
    if flipped == 0 {
        return Ok(Err(NO_LOGO.to_string()));
    }
    let mut made = vec![(format!("{LOGO}.uasset"), new)];
    if let Some(warn) = &warn {
        made.push((format!("{WARN}.uasset"), warning_off(warn, &packages[1], &layouts)?));
    }
    game.pack(&made, out_base)?;
    Ok(Ok(super::intro_summary(flipped, warn.is_some())))
}

pub(super) const NO_LOGO: &str = "No startup logo video was on: the game changed how they are listed";

/// A package's objects as they were read, with the type of each property.
struct Traced<'a> {
    pkg: &'a Pkg<'a>,
    exports: Vec<(Kind, Result<Read, Stop>, Vec<Block>)>,
    types: HashMap<Arc<str>, HashMap<u32, (String, String)>>,
}

impl<'a> Traced<'a> {
    fn new(pkg: &'a Pkg<'a>, layouts: &Layouts) -> Res<Traced<'a>> {
        ensure(!pkg.tagged(), "a package that names its own properties")?;
        let mut more = Declared::default();
        more.add(pkg, &layouts.schema);
        let exports: Vec<_> = (0..pkg.exports.len()).map(|i| trace(pkg, i, &layouts.schema, &more)).collect();
        let mut types = HashMap::new();
        for of in exports.iter().flat_map(|e| &e.2).flat_map(|b| &b.items).filter_map(|i| i.of.as_ref()) {
            if !types.contains_key(of) {
                types.insert(of.clone(), layouts.flat(of));
            }
        }
        Ok(Traced { pkg, exports, types })
    }

    /// An object read to its end, as UAssetTool reads it too.
    fn whole(&self, i: usize) -> Res<(&Read, &[Block])> {
        let name = &self.pkg.exports[i].name;
        match &self.exports[i] {
            (_, Ok(read), blocks) if !read.disputed => Ok((read, blocks)),
            (_, Ok(_), _) => Err(format!("{name} is read another way by UAssetTool")),
            (_, Err(Stop::Raw(why) | Stop::Unsure(why)), _) => Err(format!("{name}: {why}")),
        }
    }

    fn type_of(&self, item: &Item) -> Option<&str> {
        self.types.get(item.of.as_ref()?)?.get(&u32::try_from(item.index).ok()?).map(|(_, t)| t.as_str())
    }
}

fn stored<'b>(block: &'b Block, name: &str) -> Option<&'b Item> {
    block.items.iter().find(|i| &*i.name == name && !i.zero)
}

/// The logo table with every region's flag off, and how many were on.
fn logos_off(bytes: &[u8], pkg: &Pkg, layouts: &Layouts) -> Res<(Vec<u8>, usize)> {
    let all = Traced::new(pkg, layouts)?;
    ensure(all.exports.first().is_some_and(|e| e.0 == Kind::Table), "the logo table is not its package's first object")?;
    let (read, blocks) = all.whole(0)?;
    let Holds::Rows(row, names) = &read.holds else { return Err("the logo table has no rows".into()) };
    let row = pkg.name_of(*row, &layouts.schema).ok_or("the logo table's rows have no known struct")?;
    let rows: Vec<&Block> = blocks.iter().filter(|b| b.of.as_deref() == Some(&*row)).collect();
    ensure(rows.len() == names.len(), "the logo table's rows are not all of its struct")?;
    let start = offset(bytes, pkg.exports[0].data);
    let (mut out, mut flipped) = (bytes.to_vec(), 0);
    for item in rows.iter().flat_map(|b| &b.items).filter(|i| LOGO_FLAGS.contains(&&*i.name) && !i.zero) {
        ensure(all.type_of(item) == Some("Bool"), "a logo flag that is no flag")?;
        flipped += usize::from(std::mem::take(&mut out[start + item.at.start]));
    }
    check_flags(bytes, &out, flipped)?;
    Ok((out, flipped))
}

/// Where `part` starts in the bytes it was cut from.
fn offset(bytes: &[u8], part: &[u8]) -> usize {
    part.as_ptr() as usize - bytes.as_ptr() as usize
}

fn i32_at(b: &[u8], at: usize) -> Option<i32> {
    Some(i32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

/// Where each frame number of a property is.
fn frames(data: &[u8], item: &Item, of: &str) -> Vec<usize> {
    let at = item.at.start;
    let list = |count: usize| {
        let n = i32_at(data, count).and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
        (0..n).map(|k| count + 4 + k * 4).take_while(|p| *p < item.at.end).collect()
    };
    match of {
        "Struct<FrameNumber>" => vec![at],
        "Array<Struct<FrameNumber>>" => list(at),
        // each bound's kind, then its frame
        "Struct<MovieSceneFrameRange>" => vec![at + 1, at + 6],
        // how it goes on before and after its keys, then their size
        "Struct<MovieSceneFloatChannel>" if i32_at(data, at + 2) == Some(4) => list(at + 6),
        _ => Vec::new(),
    }
}

/// The warning's objects with its bar's last frame at 1 and its end at 2. Any of those two numbers elsewhere declines.
fn shortened(all: &Traced) -> Res<Vec<Vec<u8>>> {
    let bar = (0..all.exports.len()).filter(|i| all.pkg.exports[*i].name == "Anim_ProgressBar")
        .find_map(|i| Some((i, stored(all.exports[i].2.first()?, "PlaybackRange")?)));
    let (i, range) = bar.ok_or("the warning has no Anim_ProgressBar playback range")?;
    all.whole(i)?;
    ensure(all.type_of(range) == Some("Struct<MovieSceneFrameRange>"), "the warning's playback range is of another type")?;
    let data = all.pkg.exports[i].data;
    let (from, end) = (i32_at(data, range.at.start + 1), i32_at(data, range.at.start + 6).unwrap_or(0));
    ensure(from == Some(0) && end >= 1000, "the warning's animation does not run from 0 to its end")?;
    let changes = [(end - 1, 1i32), (end, 2)];

    let (mut out, mut seen) = (Vec::new(), [0; 2]);
    for (e, (kind, read, blocks)) in all.pkg.exports.iter().zip(&all.exports) {
        let mut data = e.data.to_vec();
        // UAssetTool does not read this copy either: whatever spells one of the two in it is changed
        let compiled = *kind == Kind::Skipped && e.name == "CompiledData";
        let known: Vec<usize> = if read.is_ok() {
            blocks.iter().flat_map(|b| &b.items).filter(|i| !i.zero).flat_map(|i| all.type_of(i).map(|t| frames(e.data, i, t)).unwrap_or_default()).collect()
        } else {
            Vec::new()
        };
        for (k, (from, to)) in changes.iter().enumerate() {
            let mut at = 0;
            while let Some(step) = data.get(at..).and_then(|d| d.windows(4).position(|w| w == from.to_le_bytes())) {
                at += step;
                if !compiled {
                    ensure(known.contains(&at), "the warning's animation is laid out differently")?;
                    seen[k] += 1;
                }
                data[at..at + 4].copy_from_slice(&to.to_le_bytes());
                at += 4;
            }
        }
        out.push(data);
    }
    ensure(seen[0] > 0, "the warning's animation has no key at its last frame")?;
    Ok(out)
}

/// Every color in a stored property, each as four floats.
fn colors(item: &Item, of: &str) -> Res<Vec<Range<usize>>> {
    match of {
        _ if item.zero => Ok(Vec::new()),
        "Struct<LinearColor>" => Ok(vec![item.at.clone()]),
        "Array<Struct<LinearColor>>" => Ok((item.at.start + 4..item.at.end).step_by(16).map(|a| a..a + 16).collect()),
        t if t.contains("LinearColor") => Err(format!("{} holds its colors in a {t}", item.name)),
        _ => Ok(Vec::new()),
    }
}

/// An object's own properties as (index, value), and what follows them.
pub(crate) struct Fields {
    pub(crate) class: String,
    total: u32,
    pub(crate) values: Vec<(u32, Vec<u8>)>,
    pub(crate) after: Vec<u8>,
}

impl Fields {
    /// Declines one whose bytes are not these fields written back.
    pub(crate) fn read(data: &[u8], block: &Block, class: &str, layouts: &Layouts) -> Res<Fields> {
        ensure(block.of.as_deref() == Some(class) && block.items.iter().all(|i| !i.zero && i.of == block.of), "a warning widget with a field saved as zero")?;
        let end = block.items.last().ok_or("a warning widget with no fields")?.at.end;
        let values = block.items.iter().map(|i| Ok((u32::try_from(i.index).map_err(|_| "a field index")?, data[i.at.clone()].to_vec()))).collect::<Res<_>>()?;
        let it = Fields { class: class.into(), total: layouts.total(class), values, after: data[end..].to_vec() };
        ensure(it.write() == data, "a warning widget does not write back the same")?;
        Ok(it)
    }

    /// Replaces the field there, or adds it in order.
    pub(crate) fn put(&mut self, at: u32, value: Vec<u8>) {
        match self.values.binary_search_by_key(&at, |v| v.0) {
            Ok(k) => self.values[k].1 = value,
            Err(k) => self.values.insert(k, (at, value)),
        }
    }

    pub(crate) fn write(&self) -> Vec<u8> {
        let mut out = header(&self.values.iter().map(|v| (v.0, false)).collect::<Vec<_>>(), self.total);
        self.values.iter().for_each(|v| out.extend(&v.1));
        out.extend(&self.after);
        out
    }
}

/// The warning screen with its root hidden, its widgets black and collapsed, and its bar full at once.
fn warning_off(bytes: &[u8], pkg: &Pkg, layouts: &Layouts) -> Res<Vec<u8>> {
    let all = Traced::new(pkg, layouts)?;
    let mut data = shortened(&all)?;
    let mut package = Package::read(bytes)?;
    ensure(package.exports.iter().map(|e| &e.data[..]).eq(pkg.exports.iter().map(|e| e.data)), "the warning's objects are not where its header says")?;
    let class = |i: usize| pkg.name_of(pkg.exports[i].class, &layouts.schema).unwrap_or_default();
    let top = |i: usize| all.exports[i].2.first().ok_or("a warning widget with no fields");

    let places: HashMap<&str, HashMap<u32, (String, String)>> = WARN_LEAVES.iter().map(|c| (*c, layouts.flat(c))).collect();
    let color = |i: usize| all.exports[i].2.first().and_then(|b| stored(b, "ColorAndOpacity"));
    let mut hidden = Vec::new();
    for i in (0..data.len()).filter(|i| WARN_LEAVES.contains(&&*class(*i))) {
        let (class, (_, blocks)) = (class(i), all.whole(i)?);
        let mut black = data[i].clone();
        for item in blocks.iter().flat_map(|b| &b.items) {
            let of = all.type_of(item).ok_or("a warning widget with a field of no known type")?;
            for at in colors(item, of)? {
                black[at.start..at.start + 12].fill(0);
            }
        }
        let mut fields = Fields::read(&black, top(i)?, &class, layouts)?;
        // a backdrop is black already, and stays
        let dark = |c: &Item| all.type_of(c) == Some("Struct<LinearColor>") && data[i][c.at.start..c.at.start + 12].chunks_exact(4).all(|v| i32_at(v, 0).is_some_and(|v| v & i32::MAX == 0));
        if class == "MarvelImage" && color(i).is_some_and(dark) {
            continue;
        }
        if color(i).is_none() {
            // black, with the see-through part of the first of its class that has one
            if let Some((from, item)) = (0..data.len()).filter(|k| same_class(pkg, *k, i)).find_map(|k| Some((k, color(k)?))) {
                let mut value = pkg.exports[from].data[item.at.clone()].to_vec();
                for inside in all.exports[from].2.iter().flat_map(|b| &b.items).filter(|p| item.at.start <= p.at.start && p.at.end <= item.at.end) {
                    for at in colors(inside, all.type_of(inside).ok_or("a color of no known type")?)? {
                        value[at.start - item.at.start..][..12].fill(0);
                    }
                }
                fields.put(u32::try_from(item.index).map_err(|_| "a field index")?, value);
            }
        }
        let slot = stored(top(i)?, "Slot").ok_or("a warning widget has no slot")?.index;
        let at = u32::try_from(slot + VISIBILITY_AFTER_SLOT).map_err(|_| "a field index")?;
        let (name, of) = places[&*class].get(&at).ok_or("a warning widget has no visibility")?;
        let shown = of.strip_prefix("Enum<").and_then(|t| t.split([',', '>']).next()).filter(|_| name == "Visibility").and_then(|e| layouts.number(e, "Collapsed"));
        let collapsed = shown.and_then(|v| u8::try_from(v).ok()).ok_or("a warning widget's visibility is laid out differently")?;
        fields.put(at, vec![collapsed]);
        hidden.push((i, collapsed));
        data[i] = fields.write();
    }
    ensure(!hidden.is_empty(), "the warning has no widgets to black out")?;

    let tree = pkg.exports.iter().position(|e| e.name == "WidgetTree").ok_or("the warning has no widget tree")?;
    let Some(Target::Export(root)) = all.whole(tree)?.0.object(pkg, tree, "RootWidget") else { return Err("the warning has no local root widget".into()) };
    all.whole(root)?;
    let mut fields = Fields::read(&data[root], top(root)?, &class(root), layouts)?;
    let own = layouts.flat(&fields.class);
    let is = |at: u32, name: &str, of: Option<&str>| own.get(&at).is_some_and(|p| p.0 == name && of.is_none_or(|t| t == p.1));
    ensure(fields.values.len() == 1 && fields.values[0].0 == SLOTS && is(SLOTS, "Slots", None) && is(OPACITY, "RenderOpacity", Some("Float")), "the warning root layout changed")?;
    fields.put(OPACITY, 0f32.to_le_bytes().to_vec());
    data[root] = fields.write();

    package.exports.iter_mut().zip(data).for_each(|(e, d)| e.data = d);
    let out = package.write()?;
    check_warning(&out, &all, layouts, root, &hidden)?;
    Ok(out)
}

/// Where the root widget keeps its children and its opacity.
const SLOTS: u32 = 2;
const OPACITY: u32 = 28;

fn same_class(pkg: &Pkg, a: usize, b: usize) -> bool {
    pkg.exports[a].class == pkg.exports[b].class
}

/// The finished screen read back: hidden, black, and nothing else but its frames changed.
fn check_warning(out: &[u8], was: &Traced, layouts: &Layouts, root: usize, hidden: &[(usize, u8)]) -> Res<()> {
    let pkg = Pkg::read(out).ok_or("the hidden warning does not read back")?;
    let now = Traced::new(&pkg, layouts)?;
    ensure(pkg.exports.len() == was.pkg.exports.len(), "the hidden warning lost an object")?;
    for (i, (e, old)) in pkg.exports.iter().zip(&was.pkg.exports).enumerate() {
        ensure(e.name == old.name && e.class == old.class, "the hidden warning has another object")?;
        let value = |all: &Traced, name: &str| all.exports[i].2.first().and_then(|b| stored(b, name)).map(|p| all.pkg.exports[i].data[p.at.clone()].to_vec());
        let kept = |added: &[&str]| -> Res<bool> {
            let top = |all: &Traced| all.whole(i).map(|(_, b)| b[0].items.iter().map(|p| p.name.clone()).filter(|n| !added.contains(&&**n)).collect::<Vec<_>>());
            Ok(top(&now)? == top(was)? && now.whole(i)?.0.after == was.whole(i)?.0.after)
        };
        if i == root {
            ensure(kept(&["RenderOpacity"])? && value(&now, "RenderOpacity") == Some(vec![0; 4]) && value(&now, "Slots") == value(was, "Slots"), "the hidden warning did not rebuild correctly")?;
        } else if let Some((_, collapsed)) = hidden.iter().find(|h| h.0 == i) {
            let dark = now.whole(i)?.1.iter().flat_map(|b| &b.items).try_fold(true, |all, p| {
                Ok::<_, String>(all && colors(p, now.type_of(p).unwrap_or_default())?.iter().all(|at| e.data[at.start..at.start + 12] == [0; 12]))
            })?;
            ensure(dark && kept(&["Visibility", "ColorAndOpacity"])? && value(&now, "Visibility") == Some(vec![*collapsed]), &format!("the warning's {} did not rebuild blacked out", e.name))?;
        } else {
            ensure(e.data.len() == old.data.len() && now.exports[i].1 == was.exports[i].1, &format!("the warning's {} changed", e.name))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xtra_asset_answers::tests::{native, Made};
    use crate::xtra_update_types::tests::built_with;

    const END: i32 = 285_000;
    const LAST: i32 = END - 1;

    fn saved(total: u32, values: &[(u32, Vec<u8>)]) -> Vec<u8> {
        let mut b = header(&values.iter().map(|v| (v.0, false)).collect::<Vec<_>>(), total);
        values.iter().for_each(|v| b.extend(&v.1));
        b.extend([0; 4]);
        b
    }
    fn ints(all: &[i32]) -> Vec<u8> { all.iter().flat_map(|v| v.to_le_bytes()).collect() }
    fn floats(all: &[f32]) -> Vec<u8> { all.iter().flat_map(|v| v.to_le_bytes()).collect() }

    /// A class of `n` fields, these among them.
    fn class<'a>(n: usize, some: &[(usize, &'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
        (0..n).map(|i| some.iter().find(|s| s.0 == i).map_or(("Unused", "Int"), |s| (s.1, s.2))).collect()
    }

    fn layouts(opacity: usize) -> Layouts {
        const SHOWN: &str = "Enum<EMode,Byte>";
        let image = class(30, &[(3, "Slot", "Object"), (24, "Visibility", SHOWN), (27, "ColorAndOpacity", "Struct<LinearColor>"), (28, "Number", "Int")]);
        let text = class(30, &[(3, "Slot", "Object"), (24, "Visibility", SHOWN), (28, "ColorAndOpacity", "Struct<SlateColor>")]);
        let canvas = class(30, &[(2, "Slots", "Array<Object>"), (opacity, "RenderOpacity", "Float")]);
        let all: Vec<(&str, Vec<(&str, &str)>)> = vec![
            ("MovieScene", vec![("PlaybackRange", "Struct<MovieSceneFrameRange>"), ("Keys", "Struct<MovieSceneFloatChannel>"), ("Marks", "Array<Struct<FrameNumber>>")]),
            ("WidgetTree", vec![("RootWidget", "Object")]),
            ("Canvas", canvas),
            ("MarvelImage", image),
            ("MarvelTextBlock", text),
            ("SlateColor", vec![("SpecifiedColor", "Struct<LinearColor>"), ("ColorUseRule", "Byte")]),
            ("DataTable", vec![("RowStruct", "Object")]),
            ("LogoRow", vec![("bUsedInCn", "Bool"), ("bUsedInJpKr", "Bool"), ("bLoops", "Bool")]),
        ];
        let names = ["MovieSceneCompiledData"].into_iter().chain(all.iter().map(|c| c.0));
        let scripts = Arc::new(Scripts::of(&names.map(|n| (native(n), n, u64::MAX)).collect::<Vec<_>>()));
        built_with(&all.iter().map(|(n, m)| (*n, m.as_slice())).collect::<Vec<_>>(), &[(0, "EMode::Visible"), (1, "EMode::Collapsed")], scripts)
    }

    /// The warning as the game has it, or as it should come out. `number`: a value of the first picture that is no frame.
    fn warning(done: bool, number: i32) -> Vec<u8> {
        let (last, end) = if done { (1, 2) } else { (LAST, END) };
        let mut m = Made::new("/Game/Warn");
        let keys = [&[4, 4][..], &ints(&[4, 2, 0, last, 28, 2]), &[0; 56], &[0; 20]].concat();
        let range = [&[0][..], &ints(&[0]), &[0], &ints(&[end])].concat();
        m.add("Anim_ProgressBar", "MovieScene", None, saved(3, &[(0, range), (1, keys), (2, ints(&[2, end, last]))]));
        m.add("CompiledData", "MovieSceneCompiledData", None, [&[9][..], &ints(&[last, 7, end])].concat());
        m.add("WidgetTree", "WidgetTree", None, saved(1, &[(0, ints(&[4]))]));
        let mut root = vec![(2, ints(&[1, 5]))];
        root.extend(done.then(|| (28, floats(&[0.0]))));
        m.add("Root", "Canvas", None, saved(30, &root));

        let color = |rgb: f32, alpha: f32| floats(&[if done { 0.0 } else { rgb }, if done { 0.0 } else { rgb }, 0.0, alpha]);
        let leaf = |more: Vec<(u32, Vec<u8>)>| {
            let shown = done.then(|| (24, vec![1])).into_iter();
            saved(30, &[(3, ints(&[4]))].into_iter().chain(shown).chain(more).collect::<Vec<_>>())
        };
        m.add("Picture", "MarvelImage", None, leaf(vec![(27, color(0.5, 0.25)), (28, ints(&[number]))]));
        m.add("Plain", "MarvelImage", None, leaf(done.then(|| (27, floats(&[0.0, 0.0, 0.0, 0.25]))).into_iter().collect()));
        m.add("Backdrop", "MarvelImage", None, saved(30, &[(3, ints(&[4])), (27, floats(&[0.0, 0.0, 0.0, 1.0]))]));
        let slate = [header(&[(0, false), (1, false)], 2), color(0.75, 1.0), vec![3]].concat();
        m.add("Words", "MarvelTextBlock", None, leaf(vec![(28, slate)]));
        m.write()
    }

    fn warned(bytes: &[u8], layouts: &Layouts) -> Res<Vec<u8>> {
        warning_off(bytes, &Pkg::read(bytes).unwrap(), layouts)
    }

    #[test]
    fn the_warning_is_hidden_black_and_short_and_nothing_else_changes() {
        assert_eq!(warned(&warning(false, 5), &layouts(28)), Ok(warning(true, 5)));
    }

    #[test]
    fn a_warning_laid_out_another_way_is_declined() {
        let why = |bytes: &[u8], opacity| warned(bytes, &layouts(opacity)).unwrap_err();
        assert!(why(&warning(false, 5), 27).contains("root layout"), "its opacity is at another place");
        assert!(why(&warning(false, LAST), 28).contains("laid out differently"), "a number like its last frame that is none");
        assert!(why(&warning(true, 5), 28).contains("does not run"), "it is short already");
    }

    /// Two logos: the first in two regions, the second in none it lists.
    fn logos(on: u8, count: i32) -> Vec<u8> {
        let mut m = Made::new("/Game/Logo");
        let row = m.import(native("LogoRow"));
        let mut data = saved(1, &[(0, ints(&[row]))]);
        data.extend(ints(&[count]));
        for (name, flags) in [("One", [on, on, 1]), ("Two", [0, 0, 1])] {
            data.extend(m.name(name).to_le_bytes());
            data.extend(header(&[(0, false), (1, false), (2, false)], 3));
            data.extend(flags);
        }
        m.add("Logo", "DataTable", None, data);
        m.write()
    }

    #[test]
    fn only_the_region_flags_that_were_on_go_off() {
        let off = |bytes: &[u8]| logos_off(bytes, &Pkg::read(bytes).unwrap(), &layouts(28));
        assert_eq!(off(&logos(1, 2)), Ok((logos(0, 2), 2)));
        assert_eq!(off(&logos(0, 2)), Ok((logos(0, 2), 0)));
        assert!(off(&logos(1, 9)).is_err(), "more rows than it holds");
    }

    /// Each changed object and its properties that changed or are new, the innermost ones.
    fn changed_in(now: &Traced, was: &Traced) -> Vec<(String, String)> {
        let told = |all: &Traced, i: usize| -> Vec<(String, Vec<u8>)> {
            let blocks = &all.exports[i].2;
            let inner = blocks.iter().flat_map(|b| &b.items).filter(|p| !blocks.iter().any(|b| p.at.contains(&b.header.start)));
            inner.map(|p| (p.name.to_string(), all.pkg.exports[i].data[p.at.clone()].to_vec())).collect()
        };
        let short = |b: &[u8]| if b.len() <= 24 { format!("{b:02x?}") } else { format!("{} bytes", b.len()) };
        (0..now.pkg.exports.len()).filter(|i| now.pkg.exports[*i].data != was.pkg.exports[*i].data).map(|i| {
            let mut old = told(was, i);
            let changed = told(now, i).into_iter().filter_map(|n| {
                if let Some(k) = old.iter().position(|o| *o == n) { old.remove(k); return None; }
                let from = old.iter().position(|o| o.0 == n.0).map(|k| old.remove(k).1);
                Some(format!("{} {} -> {}", n.0, from.map_or("none".into(), |f| short(&f)), short(&n.1)))
            }).collect::<Vec<_>>();
            (now.pkg.exports[i].name.clone(), if changed.is_empty() { "raw bytes".into() } else { changed.join(", ") })
        }).collect()
    }

    /// builtins_real's files of both routes against each other and the game: REPAKXTRA_BUILT_TOOL and _NATIVE are their xbuiltin-test folders.
    #[test]
    #[ignore = "needs the game and both builds: REPAKXTRA_PAKS, REPAKXTRA_USMAP, REPAKXTRA_BUILT_TOOL, REPAKXTRA_BUILT_NATIVE"]
    fn both_routes_make_the_same_mods() {
        use crate::xtra_container_write::read;
        let var = |n: &str| std::env::var(n).expect(n);
        let game = Game::open(Path::new(&var("REPAKXTRA_PAKS")), &var("REPAKXTRA_USMAP")).unwrap();
        for id in super::super::IDS {
            let [tool, own] = ["TOOL", "NATIVE"].map(|r| Path::new(&var(&format!("REPAKXTRA_BUILT_{r}"))).join(id).join("out").join(super::super::stem(id)));
            let sorted = |p: &Path| {
                let mut all = read(&p.with_extension("utoc")).unwrap();
                all.sort_by(|a, b| a.path.cmp(&b.path));
                all
            };
            for ext in ["pak", "utoc", "ucas"] {
                let same = std::fs::read(tool.with_extension(ext)).unwrap() == std::fs::read(own.with_extension(ext)).unwrap();
                println!("{id}: .{ext} files {}", if same { "are the same" } else { "differ" });
            }
            let (tool, own) = (sorted(&tool), sorted(&own));
            assert_eq!(tool.iter().map(|c| (&c.path, c.id)).collect::<Vec<_>>(), own.iter().map(|c| (&c.path, c.id)).collect::<Vec<_>>());
            for (a, b) in tool.iter().zip(&own) {
                let path = b.path.as_deref().unwrap();
                let was = game.package(path.trim_end_matches(".uasset")).unwrap().unwrap();
                let [ta, tb, tw] = [&a.data, &b.data, &was].map(|d| Pkg::read(d).unwrap());
                let layouts = game.layouts(std::slice::from_ref(&tw)).unwrap();
                let edited: Vec<&str> = tb.exports.iter().zip(&tw.exports).filter(|(n, o)| n.data != o.data).map(|(n, _)| n.name.as_str()).collect();
                println!("{path}: {} the tool's, {} bytes, the game's is {}, {} of {} objects edited: {}", if a.data == b.data { "the same bytes as" } else { "not" }, b.data.len(), was.len(), edited.len(), tw.exports.len(), edited.join(", "));
                if a.data != b.data {
                    let (pa, pb) = (Package::read(&a.data).unwrap(), Package::read(&b.data).unwrap());
                    println!("  header size {} and {}, flags {:x} and {:x}", pa.cooked_header_size, pb.cooked_header_size, pa.flags, pb.flags);
                    println!("  names {} and {}, in the same order: {}", pa.names.names.len(), pb.names.names.len(), pa.names.names.iter().map(|n| &n.text).eq(pb.names.names.iter().map(|n| &n.text)));
                    // an import says its package by its place in the store entry's list, which the tool puts in another order
                    let imports = |p: &Pkg| p.imports.iter().map(|t| p.identity(*t)).collect::<Vec<_>>();
                    assert_eq!(imports(&ta), imports(&tb), "{path}");
                    let packages = |c: &crate::xtra_container_write::Chunk| c.store.as_ref().unwrap().imported.iter().copied().collect::<std::collections::BTreeSet<_>>();
                    assert_eq!(packages(a), packages(b), "{path}");
                    assert!(pa.names.names.iter().zip(&pb.names.names).all(|(x, y)| x.text == y.text), "{path}");
                    let game_side = Package::read(&was).unwrap();
                    println!("  names past the game's: {}, bundles in the game's order: {} and {}", pa.names.names[pb.names.names.len()..].iter().map(|n| n.text.as_str()).collect::<Vec<_>>().join(", "), pa.bundles == game_side.bundles, pb.bundles == game_side.bundles);
                    println!("  dependency entries {} and {}", pa.dep_entries.len(), pb.dep_entries.len());
                    println!("  public hashes the same: {}, bundles: {}, dependencies: {} {}, tail: {}", pa.public_hashes == pb.public_hashes, pa.bundles == pb.bundles, pa.dep_headers == pb.dep_headers, pa.dep_entries == pb.dep_entries, pa.tail == pb.tail);
                }
                let mut back = Package::read(&b.data).unwrap();
                back.exports.iter_mut().zip(&tw.exports).for_each(|(e, old)| e.data = old.data.to_vec());
                assert_eq!(back.write().unwrap(), was, "{path}: more than its objects' data changed");
                let old = Traced::new(&tw, &layouts).unwrap();
                for (n, o) in changed_in(&Traced::new(&tb, &layouts).unwrap(), &old) { println!("  {n}: {o}"); }
                // names and objects are told by their place in each package's own lists
                let (va, vb) = (Traced::new(&ta, &layouts).unwrap(), Traced::new(&tb, &layouts).unwrap());
                for i in 0..tb.exports.len() {
                    let (x, y) = (&ta.exports[i], &tb.exports[i]);
                    assert_eq!((&x.name, x.flags, ta.identity(x.class)), (&y.name, y.flags, tb.identity(y.class)), "{path}");
                    assert!(x.data == y.data && va.exports[i] == vb.exports[i], "{path}: {}", y.name);
                }
            }
        }
    }
}
