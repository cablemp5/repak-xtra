//! A mod's skin copy from the packages' own bytes: each file it uses goes under a new name, and only the headers change.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use rayon::prelude::*;

use super::{changed_skins, game_card_path, manifest_line, mesh_of, own_materials, pick, rel_path, short, with_materials, Asset, Built, PortraitMode, AUTHOR};
use crate::xtra_container_write::{chunk_id, empty_pak, held, package_id, spelled, store_of, verify, write, Chunk, MOST_HELD, PACKAGE_DATA};
use crate::xtra_iostore_read::{aes_key, oodle_compress, Borrowed, Container, Index};
use crate::xtra_legacy::{material_tags, named, screen_sizes, script_id, NAMES_VERSION};
use crate::xtra_vfx_engine::timed;
use crate::xtra_zen::{export_hash, name_hash, Export, Name, Names, Package, TAGGED};

type Res<T> = Result<T, String>;

const NULL: u64 = u64::MAX;
const BULK: [(u8, &str); 3] = [(2, "ubulk"), (3, "uptnl"), (4, "m.ubulk")];

fn ensure(ok: bool, why: &str) -> Res<()> {
    if ok { Ok(()) } else { Err(why.into()) }
}

/// A package of the mod's or the game's: its header, and where the rest is.
struct File<'a> {
    path: String,
    head: Package,
    of: &'a Container,
    entry: u32,
    /// the game's bulk data can be in another container than the package
    game: Option<&'a Index>,
}

/// The place in the package's lists of an import's package and of its hash. None: a native object, or nothing.
#[allow(clippy::cast_possible_truncation)] // 30 and 32 bits
fn places(import: u64) -> Option<(usize, usize)> {
    (import >> 62 == 2).then_some(((import << 2 >> 34) as usize, (import & 0xffff_ffff) as usize))
}

fn package_at(p: &Package, at: usize) -> Res<String> {
    let (name, number) = p.imported.names.get(at).zip(p.imported_numbers.get(at)).ok_or("an import of no package")?;
    Ok(if *number == 0 { name.text.clone() } else { format!("{}_{}", name.text, number - 1) })
}

/// The packages it takes objects from, each once and in the order of its import list: two files of one short name are numbered in the order they are reached.
fn imported(p: &Package) -> Vec<String> {
    let mut seen = HashSet::new();
    p.imports.iter().filter_map(|w| places(*w)).filter(|(at, _)| seen.insert(*at)).filter_map(|(at, _)| package_at(p, at).ok()).collect()
}

impl Asset for File<'_> {
    fn path(&self) -> &str {
        &self.path
    }
    fn imports(&self) -> Vec<String> {
        imported(&self.head)
    }
    fn is(&self, class: &str) -> bool {
        let class = script_id(&format!("/Script/Engine.{class}"));
        self.head.exports.iter().any(|e| e.outer == NULL && e.class == class)
    }
}

impl<'a> File<'a> {
    /// `listed`: where the mod's container lists it. The game's is where its own name says.
    fn open(of: &'a Container, entry: u32, listed: Option<&str>, game: Option<&'a Index>) -> Res<File<'a>> {
        let (_, bytes) = Index::header_at(of, entry, &aes_key()).ok_or("could not be read")?;
        let (head, _) = Package::head(&bytes)?;
        let name = head.own_name().ok_or("a package with no name")?;
        ensure((0..head.imported.names.len()).all(|at| package_at(&head, at).is_ok()) && head.imports.iter().filter_map(|w| places(*w)).all(|(p, h)| p < head.imported.names.len() && h < head.public_hashes.len()), "an import of no object")?;
        let path = match listed {
            Some(listed) => super::game_path(&crate::xtra_unpack::place(listed, &name)?.with_extension("").to_string_lossy().replace('\\', "/")),
            None => name,
        };
        Ok(File { path, head, of, entry, game })
    }

    fn key(&self) -> String {
        self.path.to_lowercase()
    }

    /// Its bulk data: the kind, its file's ending, and where it is.
    fn bulk(&self) -> Res<Vec<(u8, &'static str, &'a Container, u32)>> {
        let id = self.of.chunk_id(self.entry).ok_or("a chunk id")?;
        let old = u64::from_le_bytes(id[..8].try_into().unwrap_or_default());
        Ok(BULK.iter().filter_map(|(kind, ext)| {
            let want = chunk_id(old, *kind);
            // the newest container that has it, as the game reads it: a patch can ship a mesh and leave its bulk data where it was
            let (c, entry) = match self.game {
                Some(game) => game.containers().iter().rev().find_map(|c| c.entry_of(&want).map(|e| (c, e))),
                None => self.of.entry_of(&want).map(|e| (self.of, e)),
            }?;
            (c.entry_len(entry) != Some(0)).then_some((*kind, *ext, c, entry))
        }).collect())
    }

    /// The package whole and its bulk data, under `new`.
    fn copy(&self, new: &str, moved: &HashMap<u64, Moved>) -> Res<Vec<Chunk>> {
        let key = aes_key();
        let mut p = Package::read(&self.of.read_entry(self.entry, &key).ok_or("could not be read")?)?;
        rename(&mut p, new, moved)?;
        // what UAssetTool gives a mesh when it packs one, which the game needs
        let (skeletal, still) = (script_id("/Script/Engine.SkeletalMesh"), script_id("/Script/Engine.StaticMesh"));
        for e in &mut p.exports {
            if e.class == skeletal {
                if let Some(data) = material_tags(&p.names.names, &e.data)? {
                    e.data = data;
                }
            }
            ensure(e.class != still || screen_sizes(&e.data).is_none(), "a static mesh without the game's screen sizes")?;
        }
        let rel = rel_path(new);
        let mut out = vec![Chunk { id: chunk_id(package_id(new), PACKAGE_DATA), path: Some(format!("{rel}.uasset")), store: Some(store_of(&p)?), data: p.write()? }];
        for (kind, ext, c, entry) in self.bulk()? {
            let data = c.read_entry(entry, &key).ok_or("its bulk data could not be read")?;
            out.push(Chunk { id: chunk_id(package_id(new), kind), path: Some(format!("{rel}.{ext}")), data, store: None });
        }
        Ok(out)
    }
}

/// What is left of `room` once a copy of each of these is held too.
fn room_after(files: &[(&File, &str)], room: u64) -> Res<u64> {
    files.iter().try_fold(room, |room, (f, _)| {
        held(room, std::iter::once(f.of.entry_len(f.entry)).chain(f.bulk()?.into_iter().map(|(_, _, c, entry)| c.entry_len(entry))))
    })
}

/// A package under its new name, and what its objects are found by there.
struct Moved {
    name: String,
    /// the old hash, then the new
    hashes: HashMap<u64, u64>,
    /// a package's only object is found whatever its hash
    only: Option<u64>,
}

impl Moved {
    fn of(p: &Package, new: &str) -> Res<Moved> {
        let now = hashes(p, new)?;
        let mut hashes: HashMap<u64, u64> = p.exports.iter().zip(&now).filter(|(e, _)| e.public_hash != 0).map(|(e, h)| (e.public_hash, *h)).collect();
        for (e, h) in p.exports.iter().zip(&now) {
            hashes.entry(export_hash(&p.name_of(e.name).ok_or("an object with no name")?)).or_insert(*h);
        }
        Ok(Moved { name: new.into(), hashes, only: (now.len() == 1).then(|| now[0]) })
    }
}

/// The top object named as its package is.
fn is_main(p: &Package, e: &Export) -> bool {
    e.outer == NULL && p.name_of(e.name).zip(p.own_name()).is_some_and(|(name, own)| name.eq_ignore_ascii_case(short(&own)))
}

/// Each object's hash once the package is `new`: only the main one and those in it change.
fn hashes(p: &Package, new: &str) -> Res<Vec<u64>> {
    p.exports.iter().map(|e| {
        let (mut parts, mut at) = (Vec::new(), e);
        loop {
            ensure(parts.len() < 32, "an object inside itself")?;
            if at.outer == NULL { break }
            parts.push(p.name_of(at.name).ok_or("an object with no name")?);
            at = usize::try_from(at.outer).ok().and_then(|o| p.exports.get(o)).ok_or("an object inside another package's")?;
        }
        if e.public_hash == 0 || !is_main(p, at) {
            return Ok(e.public_hash);
        }
        parts.push(short(new).into());
        parts.reverse();
        Ok(export_hash(&parts.join("/")))
    }).collect()
}

/// `p` as `new`, its imports of a moved package aimed at the object's new place. A package nothing is imported from leaves its list.
fn rename(p: &mut Package, new: &str, moved: &HashMap<u64, Moved>) -> Res<()> {
    let now = hashes(p, new)?;
    let main: Vec<bool> = p.exports.iter().map(|e| is_main(p, e)).collect();
    let mut name = |text: &str| {
        let all = &mut p.names.names;
        all.iter().position(|n| n.text == text).unwrap_or_else(|| { all.push(Name { text: text.into(), hash: name_hash(text) }); all.len() - 1 }) as u64
    };
    let (own, top) = (name(new), name(short(new)));
    p.name = own;
    for ((e, hash), main) in p.exports.iter_mut().zip(now).zip(main) {
        e.public_hash = hash;
        if main { e.name = top }
    }
    let (mut packages, mut numbers, mut found) = (Vec::<Name>::new(), Vec::new(), Vec::new());
    let (mut package_places, mut hash_places) = (HashMap::new(), HashMap::new());
    for i in 0..p.imports.len() {
        let Some((package, hash)) = places(p.imports[i]) else { continue };
        let spelled = package_at(p, package)?;
        let hash = *p.public_hashes.get(hash).ok_or("an import of no object")?;
        let (text, number, hash) = match moved.get(&package_id(&spelled)) {
            Some(to) => (to.name.clone(), 0, to.hashes.get(&hash).copied().or(to.only).filter(|h| *h != 0).ok_or_else(|| format!("an object {spelled} does not have"))?),
            None => (p.imported.names[package].text.clone(), p.imported_numbers[package], hash),
        };
        let at = *package_places.entry((text.to_ascii_lowercase(), number)).or_insert_with(|| {
            packages.push(Name { hash: name_hash(&text), text });
            numbers.push(number);
            packages.len() - 1
        });
        let hash = *hash_places.entry(hash).or_insert_with(|| { found.push(hash); found.len() - 1 });
        p.imports[i] = 2 << 62 | (at as u64) << 32 | hash as u64;
    }
    p.imported = if packages.is_empty() { Names::default() } else { Names { version: NAMES_VERSION, names: packages } };
    (p.imported_numbers, p.public_hashes) = (numbers, found);
    Ok(())
}

/// A GAL_ModSkinConfig asset: which skin it is for, and what it shows there.
struct Config<'a> {
    path: &'a str,
    hero: &'a str,
    skin: &'a str,
    title: &'a str,
    mesh: &'a str,
    lobby: Option<&'a str>,
    portrait: Option<&'a str>,
}

/// An object's properties saved with their names and types.
#[derive(Default)]
struct Tagged {
    names: Vec<Name>,
    data: Vec<u8>,
}

impl Tagged {
    fn name(&mut self, text: &str) -> u64 {
        self.names.iter().position(|n| n.text == text).unwrap_or_else(|| { self.names.push(Name { text: text.into(), hash: name_hash(text) }); self.names.len() - 1 }) as u64
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)] // a few dozen bytes each
    fn add(&mut self, name: &str, kind: &str, value: &[u8]) {
        let (name, kind) = (self.name(name), self.name(kind));
        self.data.extend([name, kind].iter().flat_map(|n| n.to_le_bytes()));
        self.data.extend((value.len() as i32).to_le_bytes());
        // the first of its array, and no id of its own
        self.data.extend([0; 5]);
        self.data.extend(value);
    }
    fn soft(&mut self, name: &str, to: Option<&str>) {
        let (package, asset) = to.map_or(("None", "None"), |p| (p, short(p)));
        // and no object inside it
        let value: Vec<u8> = [self.name(package), self.name(asset)].iter().flat_map(|n| n.to_le_bytes()).chain(text("")).collect();
        self.add(name, "SoftObjectProperty", &value);
    }
}

/// A text as Unreal saves one.
#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)] // a mod's name
fn text(s: &str) -> Vec<u8> {
    if s.is_ascii() {
        let mut out = (s.len() as i32 + 1).to_le_bytes().to_vec();
        out.extend(s.bytes().chain([0]));
        return out;
    }
    let wide: Vec<u16> = s.encode_utf16().chain([0]).collect();
    let mut out = (-(wide.len() as i32)).to_le_bytes().to_vec();
    out.extend(wide.iter().flat_map(|c| c.to_le_bytes()));
    out
}

fn config(c: &Config) -> Package {
    const CLASS: &str = "/Game/Marvel/ProjectGalacta/Blueprints/GAL_ModSkinConfig";
    let mut t = Tagged::default();
    let number = |s: &str| s.parse::<i32>().unwrap_or_default().to_le_bytes();
    t.add("TargetHeroID", "IntProperty", &number(c.hero));
    t.add("TargetSkinID", "IntProperty", &number(c.skin));
    t.add("SkinName", "StrProperty", &text(c.title));
    t.add("Author", "StrProperty", &text(AUTHOR));
    // the fifth import, the mesh
    t.add("MeshToSwap", "ObjectProperty", &(-5i32).to_le_bytes());
    t.soft("MeshToSwapLobby", c.lobby);
    t.soft("CustomPortrait", c.portrait);
    t.add("NativeClass", "ObjectProperty", &(-1i32).to_le_bytes());
    let none = t.name("None");
    t.data.extend(none.to_le_bytes());
    t.data.extend([0; 4]);
    let (name, own) = (t.name(short(c.path)), t.name(c.path));
    let (class, template) = (2 << 62, 2 << 62 | 1);
    let batch = |text: &str| Name { text: text.into(), hash: name_hash(text) };
    Package {
        versions: Vec::new(),
        name: own,
        flags: TAGGED,
        cooked_header_size: 1263,
        names: Names { version: NAMES_VERSION, names: t.names },
        bulk: vec![0; 8],
        pad: Vec::new(),
        public_hashes: vec![export_hash(&format!("{}_C", short(CLASS))), export_hash(&format!("Default__{}_C", short(CLASS))), export_hash(short(c.mesh))],
        imports: vec![class, template, NULL, NULL, 2 << 62 | 1 << 32 | 2],
        // public, standalone, and transactional
        exports: vec![Export { name, outer: NULL, class, super_index: NULL, template, public_hash: export_hash(short(c.path)), flags: 0xB, filter: [0; 4], data: t.data }],
        bundles: vec![[0, 0], [0, 1]],
        // made after its class and its class's defaults, filled after the mesh is made
        dep_headers: vec![[0, 0, 2, 1, 0]],
        dep_entries: vec![-1, -2, -5],
        imported: Names { version: NAMES_VERSION, names: vec![batch(CLASS), batch(c.mesh)] },
        imported_numbers: vec![0; 2],
        tail: 0x9E2A_83C1_u32.to_le_bytes().to_vec(),
    }
}

/// The mod's .uasset files by lowercase package path.
fn files_of(own: &Container) -> Res<HashMap<String, File<'_>>> {
    let count = own.unique_entries().and_then(|n| u32::try_from(n).ok()).ok_or("chunks that share an id")?;
    ensure((0..count).filter_map(|e| own.chunk_id(e)).all(|id| !BULK.iter().any(|(kind, _)| *kind == id[11]) || id[8..11] == [0; 3]), "bulk data in parts")?;
    let listed: Vec<_> = own.files().ok_or("its file list could not be read")?.into_iter().filter(|f| f.raw.to_ascii_lowercase().ends_with(".uasset")).collect();
    let files = listed.par_iter().map(|f| File::open(own, f.entry, Some(&f.raw), None).map_err(|e| format!("{}: {e}", f.raw))).collect::<Res<Vec<_>>>()?;
    let count = files.len();
    let files: HashMap<String, File> = files.into_iter().map(|f| (f.key(), f)).collect();
    ensure(files.len() == count, "two packages at one path")?;
    Ok(files)
}

fn game_file<'a>(game: &'a Index, path: &str, into: &mut HashMap<String, File<'a>>) -> Res<()> {
    if let Some((at, entry)) = game.place(path) {
        let f = File::open(&game.containers()[at], entry, None, Some(game)).map_err(|e| format!("{path}: {e}"))?;
        into.insert(f.key(), f);
    }
    Ok(())
}

/// Whether the game has a card texture for the skin or its hero (game_portrait_candidates, from the containers already open).
pub(super) fn has_card(game: &Index, hero: &str, skin: &str) -> Res<bool> {
    game.containers().par_iter().map(|c| {
        let files = c.files().ok_or("the game's file list could not be read")?;
        Ok(files.iter().any(|f| f.raw.ends_with(".uasset") && f.raw.contains("Marvel/Content/") && game_card_path(&f.raw, hero, skin)))
    }).try_reduce(|| false, |a, b| Ok(a || b))
}

/// What the copy is made from and where it goes.
pub(super) struct Job {
    pub(super) utoc: PathBuf,
    pub(super) paks: PathBuf,
    /// The copy without its extension
    pub(super) base: PathBuf,
    pub(super) name: String,
    pub(super) owner: String,
    pub(super) portraits: PortraitMode,
}

/// The copy, or inside why the mod has none. An error leaves it to UAssetTool.
pub(super) fn build(job: &Job) -> Res<Result<Built, String>> {
    let Job { utoc, paks, base, name, owner, portraits } = job;
    let portraits = *portraits;
    ensure(oodle_compress(&[0u8; 4096]).is_some(), "Oodle could not be loaded")?;
    let own = Container::open(utoc, &aes_key())?;
    ensure(!own.is_encrypted(), "a protected mod")?;
    let _open = Borrowed::new(std::slice::from_ref(&own));
    let mine = timed("the mod's headers", || files_of(&own))?;
    let skins = match changed_skins(mine.values().map(|f| f.path.as_str())) {
        Ok(skins) => skins,
        Err(none) => return Ok(Err(none)),
    };
    let game = timed("the game's index", || Index::stock(paks, &aes_key()))?;
    let _open = Borrowed::new(game.containers());
    let mut theirs = HashMap::new();
    for ((hero, skin), _) in skins.iter().filter(|(_, own)| !**own) {
        game_file(&game, &mesh_of(hero, skin), &mut theirs)?;
    }
    let single_skin = super::meshes(&skins, &mine, &theirs) == 1;
    let (mut used, mut made, mut kept) = (HashSet::new(), Vec::new(), HashSet::new());
    let (mut chunks, mut warnings, mut skipped_portraits) = (Vec::new(), Vec::new(), false);
    let mut room = MOST_HELD;
    for (hero, skin) in skins.keys() {
        let Some(mut p) = pick(hero, skin, portraits, &mine, &theirs) else { continue };
        let wanted = own_materials(&p, hero, skin, &mine, &theirs);
        for path in &wanted {
            game_file(&game, path, &mut theirs)?;
        }
        with_materials(&mut p, wanted, &mine, &theirs);
        if !p.set.iter().any(|k| mine.contains_key(k)) {
            continue;
        }
        kept.extend(p.set.iter().filter(|k| mine.contains_key(*k)).cloned());
        let (dir, map) = super::new_names(&p.set, hero, skin, owner, &mut used, &mine, &theirs)?;
        let files: Vec<(&File, &str)> = p.set.iter().map(|k| {
            let f = mine.get(k).or_else(|| theirs.get(k)).ok_or("a file went missing")?;
            ensure(f.head.own_name().is_some_and(|n| n.eq_ignore_ascii_case(&f.path)), &format!("{} is listed under another name", f.path))?;
            Ok((f, map[&f.path].as_str()))
        }).collect::<Res<_>>()?;
        let moved = files.iter().map(|(f, new)| Ok((package_id(&f.path), Moved::of(&f.head, new).map_err(|e| format!("{}: {e}", f.path))?))).collect::<Res<HashMap<_, _>>>()?;
        room = room_after(&files, room)?;
        let copies = files.par_iter().map(|(f, new)| f.copy(new, &moved).map_err(|e| format!("{}: {e}", f.path))).collect::<Res<Vec<_>>>()?;
        chunks.extend(copies.into_iter().flatten());
        // the config and the manifest name these by their package's name
        let named_as = |key: &String| -> Res<&str> {
            let f = mine.get(key).or_else(|| theirs.get(key)).ok_or("a file went missing")?;
            ensure(f.head.exports.iter().any(|e| is_main(&f.head, e)), &format!("{} has no object of its name", f.path))?;
            Ok(map[&f.path].as_str())
        };
        let mesh = named_as(&p.mesh)?;
        let lobby = p.lobby.as_ref().map(named_as).transpose()?;
        let portrait = p.portrait.as_ref().map(named_as).transpose()?;
        if portrait.is_none() && portraits == PortraitMode::On {
            if single_skin {
                ensure(!timed("looking for a card", || has_card(&game, hero, skin))?, "a skin card made from the game's")?;
                warnings.push(format!("Could not generate the skin card for {skin}: No suitable game skin card texture was found for {skin}."));
            } else {
                skipped_portraits = true;
            }
        }
        let path = format!("{dir}/DA_{owner}");
        let config = config(&Config { path: &path, hero, skin, title: name, mesh, lobby, portrait });
        chunks.push(Chunk { id: chunk_id(package_id(&path), PACKAGE_DATA), path: Some(format!("{}.uasset", rel_path(&path))), store: Some(store_of(&config)?), data: config.write()? });
        made.push(manifest_line(hero, skin, mesh, name, lobby, portrait));
    }
    if made.is_empty() {
        return Ok(Err(super::NOT_ON_A_MESH.into()));
    }
    spelled(chunks.iter().filter_map(|c| c.path.as_deref()))?;
    let mut ids = HashSet::new();
    ensure(chunks.iter().all(|c| ids.insert(c.id)), "two packages with one name")?;
    let file = named(base, ".utoc");
    std::fs::create_dir_all(base.parent().unwrap_or(Path::new("."))).map_err(|e| e.to_string())?;
    timed("the write", || write(&file, &chunks, &oodle_compress))?;
    timed("the read back", || verify(&file, &chunks))?;
    std::fs::write(named(base, ".pak"), empty_pak(&aes_key())).map_err(|e| format!("Could not write the .pak ({e})"))?;
    warnings.iter().for_each(|w| crate::ui_log::warn("Galacta", w.clone()));
    Ok(Ok((base.clone(), made, mine.len() - kept.len(), warnings.len(), skipped_portraits)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn batch(all: &[&str]) -> Names {
        Names { version: NAMES_VERSION, names: all.iter().map(|t| Name { text: (*t).into(), hash: name_hash(t) }).collect() }
    }
    fn export(name: u64, outer: u64, hash: &str) -> Export {
        Export { name, outer, class: NULL, super_index: NULL, template: NULL, public_hash: export_hash(hash), flags: 1, filter: [0; 4], data: vec![7; 5] }
    }
    fn package(names: &[&str], exports: Vec<Export>, imports: Vec<u64>, imported: &[&str], hashes: &[&str]) -> Package {
        Package {
            versions: Vec::new(), name: 0, flags: TAGGED, cooked_header_size: 9, names: batch(names), bulk: vec![0; 8], pad: Vec::new(),
            public_hashes: hashes.iter().map(|h| export_hash(h)).collect(), imports, bundles: Vec::new(), dep_headers: vec![[0; 5]; exports.len()], dep_entries: Vec::new(),
            exports, imported: batch(imported), imported_numbers: vec![0; imported.len()], tail: Vec::new(),
        }
    }

    #[test]
    fn a_renamed_package_and_its_imports_meet_at_the_new_name() {
        let texture = package(&["/Game/C/T_A", "t_a", "Inside", "Other"], vec![export(1, NULL, "T_A"), export(2, 0, "T_A/Inside"), export(3, NULL, "Other")], Vec::new(), &[], &[]);
        let to = |i: u64, h: u64| 2 << 62 | i << 32 | h;
        let native = script_id("/Script/Engine.Texture2D");
        // the first package is only asked to load early
        let mut mesh = package(&["/Game/C/SK", "SK"], vec![export(1, NULL, "SK")], vec![to(1, 1), native, to(2, 0), to(1, 2), NULL, to(1, 3)],
            &["/Game/Early", "/Game/c/T_A", "/Game/C/Keep"], &["Keep", "T_A", "T_A/Inside", "Other"]);
        let moved = HashMap::from([(package_id("/Game/C/T_A"), Moved::of(&texture, "/Game/G/T_A_G1").unwrap())]);
        rename(&mut mesh, "/Game/G/SK_G1", &moved).unwrap();
        let mut texture = texture;
        rename(&mut texture, "/Game/G/T_A_G1", &moved).unwrap();
        for p in [&mesh, &texture] {
            assert_eq!(&Package::read(&p.write().unwrap()).unwrap(), p);
        }
        assert_eq!(mesh.own_name().unwrap(), "/Game/G/SK_G1");
        assert_eq!((mesh.name_of(mesh.exports[0].name).unwrap(), mesh.exports[0].public_hash), ("SK_G1".into(), export_hash("SK_G1")));
        assert_eq!(texture.exports.iter().map(|e| (texture.name_of(e.name).unwrap(), e.public_hash)).collect::<Vec<_>>(),
            [("T_A_G1".into(), export_hash("T_A_G1")), ("Inside".into(), export_hash("T_A_G1/Inside")), ("Other".into(), export_hash("Other"))]);
        let named: Vec<_> = mesh.imports.iter().map(|w| places(*w).map(|(p, h)| (package_at(&mesh, p).unwrap(), mesh.public_hashes[h]))).collect();
        let t = |h: &str| Some(("/Game/G/T_A_G1".to_string(), export_hash(h)));
        assert_eq!(named, [t("T_A_G1"), None, Some(("/Game/C/Keep".into(), export_hash("Keep"))), t("T_A_G1/Inside"), None, t("Other")]);
        assert_eq!((mesh.imports[1], mesh.imports[4], mesh.imported.names.len()), (native, NULL, 2), "each import keeps its place, and the early package goes");
    }

    #[test]
    fn copies_past_the_limit_are_told_before_they_are_read() {
        let d = tempfile::tempdir().unwrap();
        let p = package(&["/Game/T_A", "T_A"], vec![export(1, NULL, "T_A")], Vec::new(), &[], &[]);
        let id = package_id("/Game/T_A");
        let chunks = [
            Chunk { id: chunk_id(id, PACKAGE_DATA), path: Some("Marvel/Content/T_A.uasset".into()), store: Some(store_of(&p).unwrap()), data: p.write().unwrap() },
            Chunk { id: chunk_id(id, 2), path: Some("Marvel/Content/T_A.ubulk".into()), store: None, data: vec![1; 5000] },
        ];
        let utoc = d.path().join("m.utoc");
        write(&utoc, &chunks, &oodle_compress).unwrap();
        let c = Container::open(&utoc, &aes_key()).unwrap();
        let _open = Borrowed::new(std::slice::from_ref(&c));
        let f = File::open(&c, c.entry_of(&chunks[0].id).unwrap(), None, None).unwrap();
        let one = chunks[0].data.len() as u64 + 5000;
        assert_eq!(room_after(&[(&f, "/Game/G1"), (&f, "/Game/G2")], 2 * one + 7), Ok(7), "each skin's copy counts, with its bulk data");
        assert!(room_after(&[(&f, "/Game/G1"), (&f, "/Game/G2")], 2 * one - 1).is_err());
    }

    #[test]
    fn imported_packages_come_in_the_order_of_the_import_list() {
        let to = |i: u64, h: u64| 2 << 62 | i << 32 | h;
        let p = package(&["/Game/M", "M"], vec![export(1, NULL, "M")], vec![to(3, 0), NULL, to(0, 0), to(3, 1), to(2, 0)],
            &["/Game/A/MI", "/Game/Early", "/Game/B/MI", "/Game/C/MI"], &["MI", "MI/Inside"]);
        assert_eq!(imported(&p), ["/Game/C/MI", "/Game/A/MI", "/Game/B/MI"]);
    }

    #[test]
    fn an_import_the_renamed_package_does_not_have_is_left_to_uassettool() {
        let two = package(&["/Game/A", "A", "B"], vec![export(1, NULL, "A"), export(2, NULL, "B")], Vec::new(), &[], &[]);
        let mut user = package(&["/Game/U", "U"], vec![export(1, NULL, "U")], vec![2 << 62], &["/Game/A"], &["Gone"]);
        let moved = HashMap::from([(package_id("/Game/A"), Moved::of(&two, "/Game/G/A").unwrap())]);
        assert!(rename(&mut user, "/Game/G/U", &moved).unwrap_err().contains("/Game/A"));
    }

    #[test]
    fn a_skins_settings_name_its_mesh_and_only_the_slots_it_has() {
        let mut c = Config { path: "/Game/G/DA_G1", hero: "1026", skin: "1026001", title: "Skîn", mesh: "/Game/G/SK_G1", lobby: None, portrait: Some("/Game/G/T_G1") };
        let p = config(&c);
        assert_eq!(Package::read(&p.write().unwrap()).unwrap(), p);
        assert_eq!(p.own_name().unwrap(), c.path);
        let has = |p: &Package, n: &str| p.names.names.iter().any(|x| x.text == n);
        assert!(has(&p, "/Game/G/T_G1") && has(&p, "T_G1") && has(&p, "MeshToSwapLobby"));
        assert_eq!(places(p.imports[4]).map(|(a, h)| (package_at(&p, a).unwrap(), p.public_hashes[h])), Some((c.mesh.to_string(), export_hash("SK_G1"))));
        let wide: Vec<u8> = "Skîn\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert!(p.exports[0].data.windows(wide.len()).any(|w| w == wide), "a name outside ASCII is saved wide");
        c.portrait = None;
        assert!(!has(&config(&c), "T_G1"));
    }
}
