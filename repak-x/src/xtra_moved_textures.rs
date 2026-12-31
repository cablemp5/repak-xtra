//! Repairs recolors whose texture a game update moved to a shared folder. The game's materials read the shared texture now, so nothing reads the mod's: each gets a copy that reads the mod's again.
use crate::xtra_container_write::{chunk_id, package_id, store_of, Chunk, PACKAGE_DATA};
use crate::xtra_iostore_read::{aes_key, lookup_key, Borrowed, Container, Index};
use crate::xtra_zen::{export_hash, name_hash, Name, Package};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

type Res<T> = Result<T, String>;

pub(crate) const REASON: &str = "A game update moved textures it replaces to a shared folder, so they no longer show. The Mod Updater points the game's materials back at them.";

/// Which texture each game material read before the move and which it reads now. By 0xSaturno (mods-no-worky), GPL-3.0.
const MOVED: &[u8] = include_bytes!("moved-textures.tsv.gz");

struct Row {
    material: String,
    old: String,
    new: String,
}

/// By the old path's key. shortcut: characters only, the list also has effects and maps. Take those in when a mod of one turns up
fn moves() -> &'static HashMap<String, Vec<Row>> {
    static ROWS: OnceLock<HashMap<String, Vec<Row>>> = OnceLock::new();
    ROWS.get_or_init(|| {
        let mut text = String::new();
        let read = std::io::Read::read_to_string(&mut flate2::read::GzDecoder::new(MOVED), &mut text);
        debug_assert!(read.is_ok());
        let mut out: HashMap<String, Vec<Row>> = HashMap::new();
        for line in text.lines() {
            let mut f = line.split('\t');
            let (Some(material), Some(old), Some(new), flag) = (f.next(), f.next(), f.next(), f.next()) else { continue };
            // flagged: two old textures are one import there now, so either would show in both places
            if flag != Some("0") || ![material, old].iter().all(|p| p.starts_with("/Game/Marvel/Characters/")) { continue }
            out.entry(lookup_key(old)).or_default().push(Row { material: material.into(), old: old.into(), new: new.into() });
        }
        out
    })
}

/// The moves a mod's files could need: it has the old texture, and neither the material nor the texture the material reads now.
fn candidates(files: &HashSet<String>) -> Vec<&'static Row> {
    files.iter().filter_map(|f| moves().get(f)).flatten().filter(|r| ![&r.material, &r.new].iter().any(|p| files.contains(&lookup_key(p)))).collect()
}

fn leaf(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

fn imported(p: &Package) -> Vec<String> {
    p.imported.names.iter().zip(&p.imported_numbers).map(|(n, &num)| crate::xtra_zen_write::joined(&n.text, num)).collect()
}

/// The package reads `to` where it read `from`: nothing else of it changes. Refused unless that import is the one texture and `to` is new to it.
fn repoint(p: &mut Package, from: &str, to: &str) -> Res<()> {
    let names = imported(p);
    if names.iter().any(|n| same(n, to)) { return Err("it reads both textures".into()); }
    let mut at = names.iter().enumerate().filter(|(_, n)| same(n, from)).map(|(i, _)| i);
    let (Some(at), None) = (at.next(), at.next()) else { return Err("it does not read the texture once".into()) };
    // top bits 2: an import of another package, that package's place above the public hash's
    let hashes: HashSet<usize> = p.imports.iter().filter(|&&id| id != u64::MAX && id >> 62 == 2 && ((id >> 32) & 0x3fff_ffff) as usize == at).map(|id| (id & 0xffff_ffff) as usize).collect();
    let (was, now) = (export_hash(leaf(from)), export_hash(leaf(to)));
    if hashes.is_empty() || hashes.iter().any(|&h| p.public_hashes.get(h) != Some(&was)) { return Err("it reads another object of the texture's file".into()); }
    if p.imports.iter().any(|&id| id != u64::MAX && id >> 62 == 2 && ((id >> 32) & 0x3fff_ffff) as usize != at && hashes.contains(&((id & 0xffff_ffff) as usize))) { return Err("another import shares its hash".into()); }
    if p.imported.version != crate::xtra_zen_write::CITY_HASH || !to.is_ascii() { return Err("names hashed another way".into()); }
    let (base, number) = crate::xtra_layout_write::split(to).unwrap_or((to, 0));
    p.imported.names[at] = Name { text: base.into(), hash: name_hash(base) };
    p.imported_numbers[at] = number;
    hashes.into_iter().for_each(|h| p.public_hashes[h] = now);
    Ok(())
}

/// A package's header alone, and the name it goes by when that is its id's.
fn head(id: [u8; 12], bytes: &[u8]) -> Option<(Package, String)> {
    let p = Package::head(bytes).ok()?.0;
    let name = p.own_name().filter(|n| chunk_id(package_id(n), PACKAGE_DATA) == id)?;
    Some((p, name))
}

fn has_object(p: &Package, name: &str) -> bool {
    p.exports.iter().any(|e| e.public_hash == export_hash(leaf(name)))
}

/// What a container needs: the game's materials to copy and the mod's own to correct, each with (reads now, is to read).
#[derive(Default, Debug, PartialEq)]
struct Plan {
    copies: BTreeMap<String, Vec<(String, String)>>,
    own: BTreeMap<u32, Vec<(String, String)>>,
    /// Installed mods that could not be read while a link hung on what they hold: that link was left as it is.
    unread: Vec<String>,
}

impl Plan {
    fn is_empty(&self) -> bool { self.copies.is_empty() && self.own.is_empty() }
}

/// A read of the game that a later one may answer: never taken for a mod with nothing to repair.
const UNREAD: &str = "The game's copy of a material could not be read. Try again.";
/// The same for the mod's own files.
const TORN: &str = "A file of the mod could not be read. Try again.";

/// An error of the mod's reader or of the writer: TORN when a file did not read, else as it is, which the next try gives again.
fn torn(e: String, toc: &Path) -> String {
    // Container::open names the file first when Windows would not give it
    let held = e.starts_with(&format!("{}: ", toc.display())) || ["a chunk that does not read", "a chunk id"].contains(&&*e);
    if held { TORN.into() } else { e }
}

/// A package's id and header. None when what it holds is no header, an error when it could not be read: only the first is an answer.
fn header(c: &Container, entry: u32, key: &[u8; 32], failed: &str) -> Res<Option<([u8; 12], Vec<u8>)>> {
    if let Some(h) = Index::header_at(c, entry, key) { return Ok(Some(h)) }
    let all = c.entry_len(entry).ok_or(failed)?;
    if all < 8 { return Ok(None) }
    let start = c.read_entry_range(entry, 0, 8, key).ok_or(failed)?;
    if crate::xtra_iostore_read::header_len(&start).is_some_and(|n| n as u64 <= all) { return Err(failed.into()) }
    Ok(None)
}

/// What a .pak and the container beside it may give a material.
struct Held {
    /// Keys of the moved textures it has at their old place.
    moved: Vec<&'static str>,
    /// Its .pak has a cooked file that is none of them, which could be a material.
    reader: bool,
}

/// Read once for each file as it is now, an empty answer too. A container is asked by package id, as the game asks: its file names can be missing.
fn held(pak: &Path, toc: Option<&Path>) -> Res<Arc<Held>> {
    type Stamp = (PathBuf, u64, std::time::SystemTime);
    // the .pak alone and with its container are two answers
    static CACHE: Mutex<Option<HashMap<(PathBuf, bool), (Vec<Stamp>, Arc<Held>)>>> = Mutex::new(None);
    static IDS: OnceLock<Vec<([u8; 12], &str)>> = OnceLock::new();
    // asked of Windows each time: the answers kept for one look would hide a change during a repair
    let stamp = |p: &Path| std::fs::metadata(p).and_then(|m| Ok((p.to_owned(), m.len(), m.modified()?))).map_err(|e| e.to_string());
    let now = std::iter::once(pak).chain(toc).map(stamp).collect::<Res<Vec<_>>>()?;
    let key = (pak.to_owned(), toc.is_some());
    let cache = || CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, told)) = cache().as_ref().and_then(|m| m.get(&key)).filter(|(of, _)| *of == now) { return Ok(told.clone()) }
    // the tool can keep a cut short pak open, and then the player cannot turn it off
    if !crate::xtra_pak_index::has_footer(pak) { return Err("Missing pak footer".into()) }
    let list = crate::xtra_details_direct::pak_list_first(pak)?;
    let mut told = Held { moved: Vec::new(), reader: false };
    for f in &list.files {
        let path = crate::xtra_pak_index::rooted(&list.mount_point, &f.path).to_ascii_lowercase();
        if ![".uasset", ".umap"].iter().any(|e| path.ends_with(e)) { continue }
        match moves().get_key_value(&lookup_key(&path)) {
            Some((key, _)) => told.moved.push(key),
            None => told.reader = true,
        }
    }
    if let Some(toc) = toc {
        let c = Container::open(toc, &aes_key())?;
        c.checked_entries().ok_or("Could not read the container's package list")?;
        let ids = IDS.get_or_init(|| moves().iter().map(|(key, rows)| (chunk_id(package_id(&rows[0].old), PACKAGE_DATA), key.as_str())).collect());
        told.moved.extend(ids.iter().filter(|(id, _)| c.entry_of(id).is_some()).map(|(_, key)| key));
    }
    let told = Arc::new(told);
    cache().get_or_insert_default().insert(key, (now, told.clone()));
    Ok(told)
}

/// The moved textures that may be at their old place beside `source`'s container, and the names of the mods that could not be read: a material may still find its texture there. Asked of the .pak a repair copies, on or off, and of the mods that are on.
fn installed(stock: &Index, source: &Path) -> Res<(HashSet<&'static str>, Vec<String>)> {
    let (mut found, mut unread) = (HashSet::new(), Vec::new());
    let file = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let own = crate::xtra_vfx_names::main_file(source);
    match own.as_ref().map(|pak| held(pak, None)) {
        Ok(Ok(h)) => found.extend(&h.moved),
        _ => unread.push(file(own.as_deref().unwrap_or(source))),
    }
    let Some(mods) = stock.containers().first().and_then(|c| c.utoc().parent()).map(|p| p.join("~mods")) else { return Ok((found, unread)) };
    if !mods.try_exists().map_err(|_| UNREAD)? { return Ok((found, unread)) }
    let named = |p: &Path| p.strip_prefix(&mods).unwrap_or(p).display().to_string();
    for entry in walkdir::WalkDir::new(&mods).into_iter().filter_entry(crate::xtra_bundle::library_walk) {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => { unread.push(named(e.path().unwrap_or(&mods))); continue }
        };
        let pak = entry.path();
        if !entry.file_type().is_file() || !pak.extension().is_some_and(|e| e.eq_ignore_ascii_case("pak")) { continue }
        let toc = crate::xtra_bundle::companion(pak, "utoc");
        // read above, and the caller reads its container
        if toc == source { continue }
        match toc.try_exists().map_err(|e| e.to_string()).and_then(|both| held(pak, both.then_some(&*toc))) {
            Ok(h) => found.extend(&h.moved),
            Err(_) => unread.push(named(pak)),
        }
    }
    Ok((found, unread))
}

/// `own_too`: everything an update corrects. Without it only what the Library may call broken: textures nothing reads at all.
fn plan(toc: &Path, stock: &Index, own_too: bool) -> Res<Plan> {
    let key = aes_key();
    let c = Container::open(toc, &key).map_err(|e| torn(e, toc))?;
    // the rewrite takes no container mounted elsewhere. shortcut: one that lists another packing than Oodle is left out even when it never uses it, ask each block once such a mod turns up
    if !c.directory_index().starts_with(b"\x0a\0\0\0../../../\0") || !c.methods().iter().all(|m| m.eq_ignore_ascii_case("Oodle")) { return Ok(Plan::default()) }
    let packed = std::iter::once(&c).chain(stock.containers()).any(|c| !c.methods().is_empty());
    if packed && crate::xtra_iostore_read::oodle_compress(&[0u8; 4096]).is_none() { return Err("Oodle could not be loaded".into()) }
    let entries = u32::try_from(c.entry_count()).map_err(|_| TORN)?;
    for e in 0..entries {
        // the materials in it may come with the mod's own shaders
        if crate::xtra_container_write::SHADERS.contains(&c.chunk_id(e).ok_or(TORN)?[11]) { return Ok(Plan::default()) }
    }
    let listed = c.files().ok_or("Could not read the mod's file list")?;
    let _open = (Borrowed::new(stock.containers()), Borrowed::new(std::slice::from_ref(&c)));
    let ends = |f: &str, e: &str| f.to_ascii_lowercase().ends_with(e);
    let at: HashMap<String, u32> = listed.iter().filter(|f| ends(&f.raw, ".uasset")).map(|f| (lookup_key(&f.raw), f.entry)).collect();
    let files: HashSet<String> = at.keys().cloned().collect();
    let mine = |entry: u32| header(&c, entry, &key, TORN);
    let game = |path: &str| -> Res<Option<(Package, String)>> {
        let Some((of, entry)) = stock.place(path) else { return Ok(None) };
        Ok(header(&stock.containers()[of], entry, &key, UNREAD)?.and_then(|(id, b)| head(id, &b)))
    };
    let mut out = Plan::default();
    let mut textures: HashMap<&str, Option<String>> = HashMap::new();
    for r in candidates(&files) {
        // still in the game at the old path: the material reads it there, or the mod replaces something else
        if stock.has(&r.old) || !stock.has(&r.material) || !stock.has(&r.new) { continue }
        if !textures.contains_key(&*r.old) {
            let read = mine(at[&lookup_key(&r.old)])?.and_then(|(id, b)| head(id, &b));
            textures.insert(&r.old, read.filter(|(p, n)| same(n, &r.old) && has_object(p, &r.old)).map(|(_, n)| n));
        }
        if let Some(own) = &textures[&*r.old] { out.copies.entry(r.material.clone()).or_default().push((r.new.clone(), own.clone())); }
    }
    for (material, mut links) in std::mem::take(&mut out.copies) {
        links.sort();
        links.dedup();
        let Some((mut p, _)) = game(&material)?.filter(|(p, n)| same(n, &material) && p.versions.is_empty() && p.bulk == 0u64.to_le_bytes()) else { continue };
        links.retain(|(new, own)| repoint(&mut p, new, own).is_ok());
        if !links.is_empty() { out.copies.insert(material, links); }
    }
    if !own_too {
        if out.is_empty() { return Ok(out) }
        // a material in the mod's own .pak may read the texture. A repair asks before its .pak is there
        if let Ok(pak) = crate::xtra_vfx_names::main_file(toc) {
            if held(&pak, None).map_err(|_| TORN)?.reader { return Ok(Plan::default()) }
        }
        let named: HashSet<u32> = listed.iter().map(|f| f.entry).collect();
        let mut read: HashSet<String> = HashSet::new();
        for e in 0..entries {
            if c.chunk_id(e).ok_or(TORN)?[11] != PACKAGE_DATA { continue }
            // an update refuses a mod with a package that has no name
            if !named.contains(&e) { return Ok(Plan::default()) }
            // read by a material the mod brings under another name, it still shows. One this cannot parse could be that material
            let Some((p, _)) = mine(e)?.and_then(|(_, b)| Package::head(&b).ok()) else { return Ok(Plan::default()) };
            read.extend(imported(&p).iter().map(|n| lookup_key(n)));
            // a soft reference is only a name, with the object after a dot. Its own name is no reader
            let own = p.own_name().map(|n| lookup_key(&n));
            read.extend(p.names.names.iter().filter(|n| n.text.starts_with('/')).map(|n| lookup_key(&n.text)).filter(|n| own.as_ref() != Some(n)));
        }
        out.copies.retain(|_, links| { links.retain(|(_, own)| !read.contains(&lookup_key(own))); !links.is_empty() });
        return Ok(out)
    }
    let mut others: Option<HashSet<&str>> = None;
    for (path, &entry) in &at {
        if !leaf(path).starts_with("mi_") { continue }
        let Some((mut p, name)) = mine(entry)?.and_then(|(id, b)| head(id, &b)).filter(|(p, _)| p.versions.is_empty()) else { continue };
        let mut links = Vec::new();
        for old in imported(&p) {
            let Some(rows) = moves().get(&lookup_key(&old)).filter(|_| !files.contains(&lookup_key(&old)) && !stock.has(&old)) else { continue };
            let exact = rows.iter().find(|r| same(&r.material, &name)).map(|r| &r.new);
            let Some(new) = exact.or_else(|| rows.first().map(|r| &r.new).filter(|n| rows.iter().all(|r| same(&r.new, n)))) else { continue };
            // the name the game spells it with, which its id is made from
            let Some((_, new)) = game(new)?.filter(|(p, n)| same(n, new) && has_object(p, new)) else { continue };
            if others.is_none() {
                let (found, unread) = installed(stock, toc)?;
                (others, out.unread) = (Some(found), unread);
            }
            if !out.unread.is_empty() || others.as_ref().is_some_and(|o| o.contains(&*lookup_key(&old))) { continue }
            if repoint(&mut p, &old, &new).is_ok() { links.push((old, new)); }
        }
        // one that does not write back the same stays as the mod has it
        if !links.is_empty() && edited(&c.read_entry(entry, &key).ok_or(TORN)?, &links).is_ok() { out.own.insert(entry, links); }
    }
    Ok(out)
}

fn edited(bytes: &[u8], links: &[(String, String)]) -> Res<(Package, Vec<u8>)> {
    let mut p = Package::read(bytes)?;
    for (from, to) in links { repoint(&mut p, from, to)?; }
    let bytes = p.write()?;
    Ok((p, bytes))
}

/// The container with its plan done, and the paths it gained.
fn relinked(toc: &Path, stock: &Index, plan: &Plan) -> Res<(Vec<Chunk>, Vec<String>)> {
    let key = aes_key();
    let own: HashMap<[u8; 12], &Vec<(String, String)>> = {
        let c = Container::open(toc, &key).map_err(|e| torn(e, toc))?;
        plan.own.iter().map(|(&e, links)| Ok((c.chunk_id(e).ok_or("a chunk id")?, links))).collect::<Res<_>>()?
    };
    let mut natives = Vec::new();
    for (material, links) in &plan.copies {
        let bytes = stock.package(material, &key).ok_or(UNREAD)?;
        let (p, bytes) = edited(&bytes, links)?;
        let name = p.own_name().ok_or("a package with no name")?;
        natives.push((format!("Marvel/Content/{}.uasset", name.strip_prefix("/Game/").ok_or("a material outside the game's content")?), bytes));
    }
    let added = natives.iter().map(|n| n.0.clone()).collect();
    let mut chunks = crate::xtra_container_write::mix(Some(toc), Vec::new(), &natives).map_err(|e| torn(e, toc))?;
    for chunk in &mut chunks {
        let Some(links) = own.get(&chunk.id) else { continue };
        let (p, bytes) = edited(&chunk.data, links)?;
        (chunk.store, chunk.data) = (Some(store_of(&p)?), bytes);
    }
    Ok((chunks, added))
}

/// Makes the bundle in a folder of its own, then moves it to `out`, where nothing may be yet.
fn staged(out: &Path, make: impl FnOnce(&Path) -> Res<()>) -> Res<()> {
    let dir = tempfile::tempdir_in(out.parent().ok_or("Missing output folder")?).map_err(|e| e.to_string())?;
    let at = dir.path().join("relinked.utoc");
    make(&at)?;
    crate::xtra_vfx_names::publish(&at, out)
}

/// An answer, and the installed mods that could not be read for it.
#[derive(serde::Serialize, Debug, PartialEq)]
pub struct TextureCheck<T> {
    value: Option<T>,
    unread: Vec<String>,
}

/// Writes the container again at `out` with its links, its .pak beside it. No value when it needs none.
fn relink(paks: &Path, source: &Path, out: &Path, apart: &str) -> Res<TextureCheck<Vec<String>>> {
    crate::xtra_lock::output(out).map_err(crate::xtra_ops::refusal)?;
    if ["utoc", "ucas", "pak"].iter().any(|e| out.with_extension(e).exists()) { return Err("The place for the update is taken".into()); }
    let toc = crate::xtra_vfx_check::selected_toc(source)?;
    let files = crate::xtra_vfx_names::checked_files(&toc)?;
    let stock = Index::stock(paks, &aes_key())?;
    let todo = plan(&toc, &stock, true)?;
    if todo.is_empty() { return Ok(TextureCheck { value: None, unread: todo.unread }) }
    if crate::xtra_iostore_read::oodle_compress(&[0u8; 4096]).is_none() { return Err("Oodle could not be loaded".into()); }
    let added = written(&toc, &files, &stock, &todo, out, apart, || ())?;
    Ok(TextureCheck { value: Some(added), unread: todo.unread })
}

fn changed() -> String {
    crate::xtra_ops::refused("Your mods changed during the update, so this mod was left as it is. Run the update again.")
}

/// `made` runs once the files are written and before they are checked and published.
fn written(toc: &Path, files: &crate::xtra_uat_cli::Files, stock: &Index, todo: &Plan, out: &Path, apart: &str, made: impl FnOnce()) -> Res<Vec<String>> {
    let (chunks, added) = relinked(toc, stock, todo)?;
    use crate::xtra_container_write::{source_id, update_id, verify, write_as};
    staged(out, |at| {
        write_as(at, update_id(source_id(toc), apart), &chunks, &|b| crate::xtra_iostore_read::oodle_compress(b))?;
        verify(at, &chunks)?;
        if !plan(at, stock, false)?.is_empty() { return Err("a texture is still not read".into()); }
        let pak = &files.last().ok_or("Missing companion .pak")?.0;
        std::fs::copy(pak, at.with_extension("pak")).map_err(|e| e.to_string())?;
        made();
        // another mod can be turned on, off, or replaced while this one is written
        if plan(toc, stock, true)? != *todo || crate::xtra_vfx_names::checked_files(toc)? != *files { return Err(changed()); }
        Ok(())
    })?;
    Ok(added)
}

/// Whether the Library should offer the repair: the mod has a texture that nothing in the game reads since it moved.
pub(crate) fn needs(stock: &dyn Fn() -> Res<Arc<Index>>, toc: &Path, files: &[String]) -> Res<bool> {
    type Seen = HashMap<PathBuf, (crate::xtra_uat_cli::Files, u64, bool)>;
    static CACHE: Mutex<Option<Seen>> = Mutex::new(None);
    if crate::xtra_never_touch::never_touch(files) { return Ok(false) }
    if candidates(&files.iter().map(|f| lookup_key(f)).collect()).is_empty() || !toc.is_file() { return Ok(false) }
    let before = crate::xtra_vfx_names::checked_files(toc)?;
    let game = stock()?;
    let cache = || CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((of, generation, told)) = cache().as_ref().and_then(|m| m.get(toc)) {
        if of == &before && *generation == game.generation() { return Ok(*told) }
    }
    let todo = plan(toc, &game, false)?;
    let told = !todo.is_empty();
    // offered only when the update can write it. Neither answer here is kept: the next look may read what this one could not
    match told.then(|| relinked(toc, &game, &todo)) {
        Some(Err(e)) if e == UNREAD || e == TORN => return Err(e),
        Some(Err(e)) => { log::info!("Moved textures left alone in {}: {e}", toc.display()); return Ok(false) }
        _ => {}
    }
    crate::xtra_look::again();
    if crate::xtra_vfx_names::checked_files(toc)? != before { return Err("The mod changed during its check".into()); }
    cache().get_or_insert_default().insert(toc.to_owned(), (before, game.generation(), told));
    Ok(told)
}

/// How many materials the update has to point at another texture. No value when the game's copies or the mod's files could not be read, an error when it could not write them.
fn count(toc: &Path, stock: Res<Arc<Index>>) -> Res<TextureCheck<usize>> {
    // a game folder with no containers or one that is a mod's gives the same error next time, any other passes
    let lasts = |e: &str| ["No game containers", "Cannot use an unsigned"].iter().any(|s| e.starts_with(s));
    let made = stock.map_err(|e| if lasts(&e) { e } else { UNREAD.into() }).and_then(|stock| {
        let p = plan(toc, &stock, true)?;
        if !p.is_empty() { relinked(toc, &stock, &p)?; }
        Ok(TextureCheck { value: Some(p.copies.len() + p.own.len()), unread: p.unread })
    });
    match made { Err(e) if e == UNREAD || e == TORN => Ok(TextureCheck { value: None, unread: Vec::new() }), r => r }
}

#[tauri::command]
pub async fn xtra_moved_count(game_paks: String, source: String) -> Res<TextureCheck<usize>> {
    crate::blocking(move || {
        let toc = crate::xtra_vfx_check::selected_toc(Path::new(&source))?;
        count(&toc, Index::stock(Path::new(&game_paks), &aes_key()))
    }).await
}

#[tauri::command]
pub async fn xtra_moved_relink(game_paks: String, source: String, output: String, apart: String) -> Res<TextureCheck<Vec<String>>> {
    crate::blocking(move || relink(Path::new(&game_paks), Path::new(&source), Path::new(&output), &apart)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xtra_asset_answers::tests::Made;

    const PACKAGE: u64 = 2 << 62;

    /// A package at `name` with one object of its own name, reading `reads` in order.
    fn package(name: &str, reads: &[&str]) -> Vec<u8> {
        let mut m = Made::new(name);
        for i in 0..reads.len() as u64 { m.import(PACKAGE | i << 32 | i); }
        m.add(leaf(name), if reads.is_empty() { "Texture2D" } else { "MaterialInstanceConstant" }, None, vec![7; 24]);
        let mut p = Package::read(&m.write()).unwrap();
        p.public_hashes = reads.iter().map(|r| export_hash(leaf(r))).collect();
        (p.imported.names, p.imported_numbers) = reads.iter().map(|r| {
            let (base, n) = crate::xtra_layout_write::split(r).unwrap_or((r, 0));
            (Name { text: base.into(), hash: name_hash(base) }, n)
        }).unzip();
        if reads.is_empty() { p.imported.version = 0; }
        p.write().unwrap()
    }

    fn container(utoc: &Path, packages: &[(&str, &[&str])]) {
        let natives: Vec<_> = packages.iter().map(|(n, reads)| (format!("Marvel/Content/{}.uasset", n.strip_prefix("/Game/").unwrap()), package(n, reads))).collect();
        let chunks = crate::xtra_container_write::mix(None, Vec::new(), &natives).unwrap();
        crate::xtra_container_write::write_as(utoc, 5, &chunks, &|_| None).unwrap();
        std::fs::write(utoc.with_extension("pak"), crate::xtra_container_write::empty_pak(&aes_key())).unwrap();
    }

    fn told(n: Option<usize>) -> Res<TextureCheck<usize>> {
        Ok(TextureCheck { value: n, unread: Vec::new() })
    }

    fn two_materials() -> (&'static Row, &'static Row) {
        moves().values().find(|r| r.len() > 1 && r[0].material != r[1].material && same(&r[0].new, &r[1].new)).map(|r| (&r[0], &r[1])).unwrap()
    }

    #[test]
    fn the_list_reads_and_holds_only_moves_that_can_be_told_apart() {
        let rows: Vec<&Row> = moves().values().flatten().collect();
        assert!(rows.len() > 11_000, "{}", rows.len());
        assert!(rows.iter().all(|r| !same(&r.old, &r.new) && r.old.starts_with("/Game/Marvel/Characters/")));
    }

    #[test]
    fn a_recolor_is_read_again_and_nothing_else_changes() {
        let dir = tempfile::tempdir().unwrap();
        let (game, own, out) = (dir.path().join("game.utoc"), dir.path().join("recolor.utoc"), dir.path().join("out.utoc"));
        let (a, b) = two_materials();
        const OTHER: &str = "/Game/Marvel/Characters/T_Other_02";
        container(&game, &[(&a.material, &[OTHER, &a.new]), (&b.material, &[OTHER]), (&a.new, &[]), (OTHER, &[])]);
        container(&own, &[(&a.old, &[])]);
        let stock = Index::open([&game], &aes_key()).unwrap();
        let todo = plan(&own, &stock, true).unwrap();
        assert_eq!(todo.copies, [(a.material.clone(), vec![(a.new.clone(), a.old.clone())])].into(), "not the material that reads another texture now");
        let (chunks, added) = relinked(&own, &stock, &todo).unwrap();
        assert_eq!(added.len(), 1);
        crate::xtra_container_write::write_as(&out, 6, &chunks, &|_| None).unwrap();
        crate::xtra_container_write::verify(&out, &chunks).unwrap();
        let now = Index::open([&out], &aes_key()).unwrap();
        assert_eq!(now.package(&a.old, &aes_key()), Some(package(&a.old, &[])), "the mod's texture, byte for byte");
        assert_eq!(now.package(&a.material, &aes_key()), Some(package(&a.material, &[OTHER, &a.old])));
        assert!(plan(&out, &stock, true).unwrap().is_empty(), "the repaired mod asks for nothing more");
    }

    #[test]
    fn a_mod_the_move_did_not_break_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let (game, own) = (dir.path().join("game.utoc"), dir.path().join("own.utoc"));
        let (a, _) = two_materials();
        let asks = |game_has: &[(&str, &[&str])], mod_has: &[(&str, &[&str])]| {
            container(&game, game_has);
            container(&own, mod_has);
            !plan(&own, &Index::open([&game], &aes_key()).unwrap(), true).unwrap().is_empty()
        };
        let moved: &[(&str, &[&str])] = &[(&a.material, &[&a.new]), (&a.new, &[])];
        assert!(asks(moved, &[(&a.old, &[])]));
        assert!(!asks(moved, &[(&a.old, &[]), (&a.material, &[&a.old])]), "it brings the material");
        assert!(!asks(moved, &[(&a.old, &[]), (&a.new, &[])]), "it brings the texture at its new place too");
        assert!(!asks(&[moved[0], moved[1], (&a.old, &[])], &[(&a.old, &[])]), "the game still has the old texture");
        assert!(!asks(&[(&a.material, &[&a.new, &a.old]), (&a.new, &[])], &[(&a.old, &[])]), "the material already reads it");
        assert!(!asks(&[(&a.new, &[])], &[(&a.old, &[])]), "the material is gone");
        assert!(asks(moved, &[(&a.material, &[&a.old])]), "its own material reads a texture that is nowhere");
        let told = || !plan(&own, &Index::open([&game], &aes_key()).unwrap(), false).unwrap().is_empty();
        assert!(asks(moved, &[(&a.old, &[])]) && told());
        assert!(asks(moved, &[(&a.old, &[]), ("/Game/Marvel/Characters/MI_Mine", &[&a.old])]) && !told(), "a material of its own shows the texture: no badge");
    }

    #[test]
    fn its_own_material_reads_the_new_place_and_the_rest_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let (game, own, out) = (dir.path().join("game.utoc"), dir.path().join("own.utoc"), dir.path().join("out.utoc"));
        let (a, _) = two_materials();
        const KEPT: &str = "/Game/Marvel/Characters/T_Kept";
        container(&game, &[(&a.material, &[&a.new]), (&a.new, &[])]);
        container(&own, &[(&a.material, &[KEPT, &a.old]), (KEPT, &[])]);
        let stock = Index::open([&game], &aes_key()).unwrap();
        let todo = plan(&own, &stock, true).unwrap();
        assert!(todo.copies.is_empty() && todo.own.len() == 1);
        let (chunks, added) = relinked(&own, &stock, &todo).unwrap();
        assert!(added.is_empty());
        crate::xtra_container_write::write_as(&out, 6, &chunks, &|_| None).unwrap();
        let now = Index::open([&out], &aes_key()).unwrap();
        assert_eq!(now.package(&a.material, &aes_key()), Some(package(&a.material, &[KEPT, &a.new])));
        assert_eq!(now.package(KEPT, &aes_key()), Some(package(KEPT, &[])));
        // its header reads and the whole does not: never counted as one the update corrects
        let mut chunks = crate::xtra_container_write::read(&own).unwrap();
        let torn = chunks.iter_mut().find(|c| c.path.as_deref().is_some_and(|p| p.contains(leaf(&a.material)))).unwrap();
        torn.data.truncate(torn.data.len() - 20);
        assert!(Package::head(&torn.data).is_ok() && Package::read(&torn.data).is_err());
        crate::xtra_container_write::write_as(&own, 5, &chunks, &|_| None).unwrap();
        assert!(plan(&own, &stock, true).unwrap().is_empty());
    }

    #[test]
    fn a_file_that_cannot_be_read_means_no_badge() {
        let dir = tempfile::tempdir().unwrap();
        let (game, own) = (dir.path().join("game.utoc"), dir.path().join("own.utoc"));
        let (a, _) = two_materials();
        container(&game, &[(&a.material, &[&a.new]), (&a.new, &[])]);
        let stock = Index::open([&game], &aes_key()).unwrap();
        const MINE: &str = "/Game/Marvel/Characters/MI_Mine";
        let told = |reads: &str, change: &dyn Fn(&mut Chunk)| {
            let natives = [(&*a.old, package(&a.old, &[])), (MINE, package(MINE, &[reads]))].map(|(n, b)| (format!("Marvel/Content/{}.uasset", n.strip_prefix("/Game/").unwrap()), b));
            let mut chunks = crate::xtra_container_write::mix(None, Vec::new(), &natives).unwrap();
            change(chunks.iter_mut().find(|c| c.path.as_deref().is_some_and(|p| p.ends_with("MI_Mine.uasset"))).unwrap());
            crate::xtra_container_write::write_as(&own, 5, &chunks, &|_| None).unwrap();
            !plan(&own, &stock, false).unwrap().is_empty()
        };
        assert!(told(&a.new, &|_| ()));
        assert!(!told(&a.old, &|c| c.path = c.path.take().map(|p| p.replace(".uasset", ".umap"))), "a map reads it");
        assert!(!told(&a.old, &|c| c.data[24..28].fill(1)), "it could read the texture");
        assert!(!told(&a.old, &|c| c.path = None), "a package with no name reads it");
    }

    #[test]
    fn a_repair_never_writes_over_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let (paks, own) = (dir.path().join("Paks"), dir.path().join("own.utoc"));
        std::fs::create_dir(&paks).unwrap();
        let (a, _) = two_materials();
        container(&own, &[(&a.old, &[])]);
        let before = std::fs::read(&own).unwrap();
        assert!(relink(&paks, &own, &own, "").unwrap_err().contains("taken"));
        assert_eq!(std::fs::read(&own).unwrap(), before);
        // whatever the output is called, and even when a file came while it was made
        let make = |at: &Path| { for e in ["utoc", "ucas", "pak"] { std::fs::write(at.with_extension(e), b"new").unwrap(); } Ok(()) };
        let (text, taken) = (dir.path().join("victim.txt"), dir.path().join("late.ucas"));
        std::fs::write(&text, b"kept").unwrap();
        staged(&text, make).unwrap();
        assert_eq!((std::fs::read(&text).unwrap(), std::fs::read(dir.path().join("victim.txt.utoc")).unwrap()), (b"kept".to_vec(), b"new".to_vec()));
        let late = |at: &Path| { std::fs::write(&taken, b"kept").unwrap(); make(at) };
        assert!(staged(&taken.with_extension("utoc"), late).is_err());
        assert_eq!(std::fs::read(&taken).unwrap(), b"kept");
        assert!(!taken.with_extension("utoc").exists() && !taken.with_extension("pak").exists());
    }

    #[test]
    fn a_failed_read_is_no_answer_and_is_asked_again() {
        let dir = tempfile::tempdir().unwrap();
        let (game, own) = (dir.path().join("game.utoc"), dir.path().join("own.utoc"));
        let (a, _) = two_materials();
        container(&game, &[(&a.material, &[&a.new]), (&a.new, &[])]);
        container(&own, &[(&a.old, &[])]);
        let files = [format!("Marvel/Content/{}.uasset", a.old.strip_prefix("/Game/").unwrap())];
        let ask = || needs(&|| Ok(Arc::new(Index::open([&game], &aes_key())?)), &own, &files);
        for of in [&game, &own] {
            let ucas = of.with_extension("ucas");
            let whole = std::fs::read(&ucas).unwrap();
            std::fs::write(&ucas, b"").unwrap();
            assert!(ask().is_err(), "{}", of.display());
            std::fs::write(&ucas, &whole).unwrap();
        }
        assert_eq!(ask(), Ok(true));
        // each file on its own: the game's texture for a material of the mod, and a second package of the mod
        let (mine, other) = (dir.path().join("mine.utoc"), "/Game/Marvel/Characters/MI_Other");
        for (at, packages, badge, torn, of) in [
            (&mine, vec![(&*a.material, &[&*a.old][..])], false, &*a.new, &game),
            (&mine, vec![(&*a.old, &[][..]), (other, &[&*a.new][..])], true, other, &mine),
        ] {
            container(at, &packages);
            let whole = std::fs::read(of.with_extension("ucas")).unwrap();
            let start = package(torn, &[&*a.new][..usize::from(torn == other)]);
            let from = whole.windows(start.len()).position(|w| w == start).unwrap();
            let stock = || Arc::new(Index::open([&game], &aes_key()).unwrap());
            let answer = || plan(at, &stock(), !badge).map(|p| p.is_empty());
            assert_eq!((answer(), count(at, Ok(stock()))), (Ok(false), told(Some(1))));
            std::fs::write(of.with_extension("ucas"), &whole[..from]).unwrap();
            assert!(answer().is_err(), "{torn}");
            assert_eq!(count(at, Ok(stock())), told(None), "{torn}");
            std::fs::write(of.with_extension("ucas"), whole).unwrap();
        }
        let stock = || Ok(Arc::new(Index::open([&game], &aes_key()).unwrap()));
        assert_eq!(count(&own, Err("The game's files changed while they were read".into())), told(None));
        assert_eq!(count(&own, Err("game.utoc could not be read".into())), told(None));
        assert!(count(&own, Err("No game containers in Paks".into())).is_err(), "asked again it would say the same");
        // headers that read and a chunk that does not, then no .utoc
        let whole = std::fs::read(mine.with_extension("ucas")).unwrap();
        std::fs::write(mine.with_extension("ucas"), &whole[..whole.len() - 1]).unwrap();
        assert_eq!(count(&mine, stock()), told(None));
        std::fs::remove_file(&mine).unwrap();
        assert_eq!(count(&mine, stock()), told(None));
        let kept = [files[0].clone(), "Marvel/Content/Marvel/AbilitySystem/1039/CameraShake_Hit.uasset".to_string()];
        assert_eq!(needs(&|| Err("never read".into()), &own, &kept), Ok(false), "the updater leaves such a mod alone");
    }

    /// What no other read changes is no failed read: the rest of such a mod's update goes on.
    #[test]
    fn an_empty_file_or_another_packing_stops_no_update() {
        let dir = tempfile::tempdir().unwrap();
        let (game, own) = (dir.path().join("game.utoc"), dir.path().join("own.utoc"));
        let (a, _) = two_materials();
        container(&game, &[(&a.material, &[&a.new]), (&a.new, &[])]);
        let stock = || Ok(Arc::new(Index::open([&game], &aes_key()).unwrap()));
        let natives = [(&*a.old, package(&a.old, &[])), ("/Game/Marvel/Characters/MI_Mine", package("/Game/Marvel/Characters/MI_Mine", &[&a.new]))]
            .map(|(n, b)| (format!("Marvel/Content/{}.uasset", n.strip_prefix("/Game/").unwrap()), b));
        let mut chunks = crate::xtra_container_write::mix(None, Vec::new(), &natives).unwrap();
        crate::xtra_container_write::write_as(&own, 5, &chunks, &|b| Some(vec![0; b.len() / 2])).unwrap();
        let mut toc = std::fs::read(&own).unwrap();
        let at = toc.windows(6).position(|w| w == b"Oodle\0").unwrap();
        toc[at..at + 5].copy_from_slice(b"Zlib\0");
        std::fs::write(&own, toc).unwrap();
        assert_eq!(count(&own, stock()), told(Some(0)));
        let mine = chunks.iter_mut().find(|c| c.path.as_deref().is_some_and(|p| p.ends_with("MI_Mine.uasset"))).unwrap();
        mine.data.clear();
        crate::xtra_container_write::write_as(&own, 5, &chunks, &|_| None).unwrap();
        assert_eq!(plan(&own, &stock().unwrap(), true).map(|p| (p.copies.len(), p.own.len())), Ok((1, 0)));
        assert_eq!(plan(&own, &stock().unwrap(), false), Ok(Plan::default()), "it could read the texture");
    }

    #[test]
    fn a_link_to_a_missing_texture_waits_for_the_other_mods() {
        let dir = tempfile::tempdir().unwrap();
        let mods = dir.path().join("~mods");
        std::fs::create_dir_all(mods.join("skin")).unwrap();
        let (game, own, other) = (dir.path().join("game.utoc"), mods.join("own.utoc"), mods.join("skin/other.utoc"));
        let a = two_materials().0;
        let b = moves().values().flatten().find(|r| ![&a.old, &a.new].iter().any(|t| same(t, &r.old) || same(t, &r.new)) && !same(&r.material, &a.material)).unwrap();
        container(&game, &[(&a.material, &[&a.new]), (&a.new, &[]), (&b.material, &[&b.new]), (&b.new, &[])]);
        // its own copy of one material, and the other one's texture
        container(&own, &[(&a.material, &[&a.old]), (&b.old, &[])]);
        let ask = || { let p = plan(&own, &Index::open([&game], &aes_key()).unwrap(), true).unwrap(); (p.copies.len(), p.own.len(), p.unread) };
        let whole = (1, 1, Vec::new());
        assert_eq!(ask(), whole);
        container(&other, &[(&a.old, &[])]);
        assert_eq!(ask(), (1, 0, Vec::new()), "the other mod supplies the texture");
        for off in ["bak_repak", "pak_disabled"] {
            std::fs::rename(other.with_extension("pak"), other.with_extension(off)).unwrap();
            assert_eq!(ask(), whole, "{off}");
            std::fs::rename(other.with_extension(off), other.with_extension("pak")).unwrap();
        }
        for e in ["pak", "utoc", "ucas"] { std::fs::remove_file(other.with_extension(e)).unwrap(); }
        std::fs::write(mods.join("Damaged.pak"), b"broken").unwrap();
        assert_eq!(ask(), (1, 0, vec!["Damaged.pak".to_string()]), "it may hold the texture");
        std::fs::rename(mods.join("Damaged.pak"), mods.join("Damaged.pak_disabled")).unwrap();
        assert_eq!(ask(), whole);
    }

    #[test]
    fn a_texture_only_a_hybrids_pak_holds_may_supply_the_link() {
        let dir = tempfile::tempdir().unwrap();
        let mods = dir.path().join("~mods");
        std::fs::create_dir_all(&mods).unwrap();
        let (game, own, other) = (dir.path().join("game.utoc"), mods.join("own.utoc"), mods.join("hybrid.utoc"));
        let a = two_materials().0;
        let b = moves().values().flatten().find(|r| ![&a.old, &a.new].iter().any(|t| same(t, &r.old) || same(t, &r.new)) && !same(&r.material, &a.material)).unwrap();
        container(&game, &[(&a.material, &[&a.new]), (&a.new, &[]), (&b.material, &[&b.new]), (&b.new, &[])]);
        container(&own, &[(&a.material, &[&a.old]), (&b.old, &[])]);
        let holds = |utoc: &Path, texture: &str| {
            let path = format!("Marvel/Content/{}.uasset", texture.strip_prefix("/Game/").unwrap());
            crate::xtra_pak_write::save(&utoc.with_extension("pak"), "../../../", 0, [Ok((path, vec![1; 40].into()))]).unwrap();
        };
        let ask = || { let p = plan(&own, &Index::open([&game], &aes_key()).unwrap(), true).unwrap(); (p.copies.len(), p.own.len(), p.unread) };
        assert_eq!(ask(), (1, 1, Vec::new()));
        container(&other, &[("/Game/Marvel/Characters/T_Apart", &[])]);
        holds(&other, &a.old);
        assert_eq!(ask(), (1, 0, Vec::new()), "the container does not list it, its .pak does");
        let shared = crate::clash_files(&other.with_extension("pak"), Some(&other)).unwrap();
        assert!(shared.iter().all(|f| lookup_key(f) != lookup_key(&a.old)), "Check Conflicts still leaves it out");
        std::fs::rename(other.with_extension("pak"), other.with_extension("bak_repak")).unwrap();
        assert_eq!(ask(), (1, 1, Vec::new()), "an off mod supplies nothing");
        holds(&own, &a.old);
        assert_eq!(ask(), (1, 0, Vec::new()), "nor does the mod lose a link its own .pak may answer");
    }

    /// The game's files, a mod that asks for a copy of one material and for its own link to `Row` a's old texture, and the mods folder.
    fn asking(dir: &Path) -> (&'static Row, Index, PathBuf, PathBuf) {
        let mods = dir.join("~mods");
        std::fs::create_dir_all(&mods).unwrap();
        let (game, own) = (dir.join("game.utoc"), mods.join("own.utoc"));
        let a = two_materials().0;
        let b = moves().values().flatten().find(|r| ![&a.old, &a.new].iter().any(|t| same(t, &r.old) || same(t, &r.new)) && !same(&r.material, &a.material)).unwrap();
        container(&game, &[(&a.material, &[&a.new]), (&a.new, &[]), (&b.material, &[&b.new]), (&b.new, &[])]);
        container(&own, &[(&a.material, &[&a.old]), (&b.old, &[])]);
        (a, Index::open([&game], &aes_key()).unwrap(), own, mods)
    }

    fn holds(pak: &Path, mount: &str, texture: &str) {
        let path = format!("Marvel/Content/{}.uasset", texture.strip_prefix("/Game/").unwrap());
        let path = path.strip_prefix(mount.trim_start_matches("../")).unwrap().to_string();
        crate::xtra_pak_write::save(pak, mount, 0, [Ok((path, vec![1; 40].into()))]).unwrap();
    }

    #[test]
    fn a_pak_mounted_deeper_may_supply_the_link() {
        let dir = tempfile::tempdir().unwrap();
        let (a, stock, own, mods) = asking(dir.path());
        assert_eq!(plan(&own, &stock, true).unwrap().own.len(), 1);
        holds(&mods.join("deep.pak"), "../../../Marvel/Content/Marvel/", &a.old);
        assert_eq!(plan(&own, &stock, true).unwrap().own.len(), 0);
    }

    #[test]
    fn a_container_without_names_supplies_what_its_ids_say() {
        let dir = tempfile::tempdir().unwrap();
        let (a, stock, own, mods) = asking(dir.path());
        let other = mods.join("other.utoc");
        for (texture, own_links) in [("/Game/Marvel/Characters/T_Apart", 1), (&*a.old, 0)] {
            container(&other, &[(texture, &[])]);
            let mut chunks = crate::xtra_container_write::read(&other).unwrap();
            chunks.iter_mut().for_each(|c| c.path = None);
            crate::xtra_container_write::write_as(&other, 5, &chunks, &|_| None).unwrap();
            assert!(Container::open(&other, &aes_key()).unwrap().files().unwrap().is_empty());
            let p = plan(&own, &stock, true).unwrap();
            assert_eq!((p.own.len(), p.unread.len()), (own_links, 0), "{texture}");
        }
    }

    #[test]
    fn the_pak_that_goes_beside_the_repair_is_read_wherever_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let (a, stock, own, mods) = asking(dir.path());
        let away = dir.path().join("update");
        std::fs::create_dir(&away).unwrap();
        for e in ["utoc", "ucas"] { std::fs::copy(own.with_extension(e), away.join("own").with_extension(e)).unwrap(); }
        holds(&away.join("own.pak"), "../../../", &a.old);
        assert_eq!(plan(&away.join("own.utoc"), &stock, true).unwrap().own.len(), 0, "outside the mods folder");
        std::fs::remove_file(own.with_extension("pak")).unwrap();
        holds(&mods.join("own.bak_repak"), "../../../", &a.old);
        assert_eq!(plan(&own, &stock, true).unwrap().own.len(), 0, "off");
        std::fs::write(mods.join("own.bak_repak"), b"broken").unwrap();
        assert_eq!(plan(&own, &stock, true).unwrap().unread, ["own.bak_repak"]);
    }

    #[test]
    fn two_mods_of_one_name_are_each_read() {
        let dir = tempfile::tempdir().unwrap();
        let (a, stock, own, mods) = asking(dir.path());
        let apart = format!("{}X", &a.old[..a.old.len() - 1]);
        assert!(!moves().contains_key(&lookup_key(&apart)));
        let time = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        for (folder, texture) in [("1", &apart), ("2", &a.old), ("3", &apart)] {
            let pak = mods.join(folder).join("skin.pak");
            std::fs::create_dir(pak.parent().unwrap()).unwrap();
            holds(&pak, "../../../", texture);
            std::fs::File::options().write(true).open(&pak).unwrap().set_modified(time).unwrap();
        }
        assert_eq!(plan(&own, &stock, true).unwrap().own.len(), 0);
        let none = mods.join("1").join("skin.pak");
        assert!(held(&none, None).unwrap().moved.is_empty() && Arc::ptr_eq(&held(&none, None).unwrap(), &held(&none, None).unwrap()), "nothing found is kept too");
        let pak = own.with_extension("pak");
        let (alone, both) = (held(&pak, None).unwrap(), held(&pak, Some(&own)).unwrap());
        assert!(alone.moved.len() < both.moved.len(), "its container has the texture");
        assert!(Arc::ptr_eq(&alone, &held(&pak, None).unwrap()) && Arc::ptr_eq(&both, &held(&pak, Some(&own)).unwrap()), "each answer is kept beside the other");
    }

    #[test]
    fn a_texture_that_comes_or_goes_during_the_repair_stops_it() {
        let dir = tempfile::tempdir().unwrap();
        let (a, stock, own, mods) = asking(dir.path());
        let (late, out) = (mods.join("late.pak"), dir.path().join("out.utoc"));
        let files = crate::xtra_vfx_names::checked_files(&own).unwrap();
        let repair = |made: &dyn Fn()| written(&own, &files, &stock, &plan(&own, &stock, true).unwrap(), &out, "", made);
        assert_eq!(repair(&|| holds(&late, "../../../", &a.old)).unwrap_err(), changed(), "a refusal, so the updater places nothing");
        assert!(!out.exists() && !out.with_extension("pak").exists());
        assert_eq!(repair(&|| std::fs::rename(&late, late.with_extension("bak_repak")).unwrap()).unwrap_err(), changed());
        assert!(!out.exists());
        let ucas = own.with_extension("ucas");
        let time = std::fs::metadata(&ucas).unwrap().modified().unwrap();
        assert_eq!(repair(&|| std::fs::File::options().write(true).open(&ucas).unwrap().set_modified(time + std::time::Duration::from_secs(5)).unwrap()).unwrap_err(), changed(), "the mod itself");
        assert!(!out.exists());
        let files = crate::xtra_vfx_names::checked_files(&own).unwrap();
        let repair = |made: &dyn Fn()| written(&own, &files, &stock, &plan(&own, &stock, true).unwrap(), &out, "", made);
        assert_eq!(repair(&|| ()).unwrap().len(), 1);
        assert!(out.exists());
    }

    #[test]
    fn a_cooked_file_in_the_mods_own_pak_means_no_badge() {
        let dir = tempfile::tempdir().unwrap();
        let (game, own) = (dir.path().join("game.utoc"), dir.path().join("own.utoc"));
        let a = two_materials().0;
        container(&game, &[(&a.material, &[&a.new]), (&a.new, &[])]);
        container(&own, &[(&a.old, &[])]);
        let files = [format!("Marvel/Content/{}.uasset", a.old.strip_prefix("/Game/").unwrap())];
        let ask = || needs(&|| Ok(Arc::new(Index::open([&game], &aes_key())?)), &own, &files);
        let pak = own.with_extension("pak");
        assert_eq!(ask(), Ok(true));
        holds(&pak, "../../../Marvel/Content/", "/Game/Marvel/Characters/MI_Mine");
        assert_eq!(ask(), Ok(false), "it may read the texture");
        holds(&pak, "../../../", &a.old);
        assert_eq!(ask(), Ok(true), "a texture reads nothing");
        std::fs::write(&pak, b"broken").unwrap();
        assert!(ask().is_err());
    }

    #[test]
    fn a_soft_reader_or_a_shader_library_means_no_badge() {
        let dir = tempfile::tempdir().unwrap();
        let (game, own) = (dir.path().join("game.utoc"), dir.path().join("own.utoc"));
        let a = two_materials().0;
        container(&game, &[(&a.material, &[&a.new]), (&a.new, &[])]);
        let stock = Index::open([&game], &aes_key()).unwrap();
        const MINE: &str = "/Game/Marvel/Characters/BP_Mine";
        let asks = |soft: &str, own_too: bool, change: &dyn Fn(&mut Vec<Chunk>)| {
            let mut p = Package::read(&package(MINE, &[&a.new])).unwrap();
            p.names.names.push(Name { text: soft.into(), hash: name_hash(soft) });
            let natives = [(&*a.old, package(&a.old, &[])), (MINE, p.write().unwrap())].map(|(n, b)| (format!("Marvel/Content/{}.uasset", n.strip_prefix("/Game/").unwrap()), b));
            let mut chunks = crate::xtra_container_write::mix(None, Vec::new(), &natives).unwrap();
            change(&mut chunks);
            crate::xtra_container_write::write_as(&own, 5, &chunks, &|_| None).unwrap();
            !plan(&own, &stock, own_too).unwrap().is_empty()
        };
        assert!(asks("/Game/Marvel/Other", false, &|_| ()));
        assert!(!asks(&format!("{}.{}", a.old, leaf(&a.old)), false, &|_| ()), "loaded by name when the game runs");
        for own_too in [false, true] {
            assert!(!asks("/Game/Marvel/Other", own_too, &|c| c.push(Chunk { id: chunk_id(17, crate::xtra_container_write::SHADERS[0]), path: None, data: vec![1; 12], store: None })));
        }
    }

    #[test]
    fn a_name_with_a_number_is_spelled_as_the_game_keeps_it() {
        let mut p = Package::read(&package("/Game/M/MI_A", &["/Game/T/T_B_2", "/Game/T/T_C"])).unwrap();
        repoint(&mut p, "/Game/T/T_B_2", "/Game/Old/T_D_07").unwrap();
        repoint(&mut p, "/Game/T/T_C", "/Game/Old/T_E_1").unwrap();
        assert_eq!(p, Package::read(&package("/Game/M/MI_A", &["/Game/Old/T_D_07", "/Game/Old/T_E_1"])).unwrap());
        assert!(repoint(&mut p, "/Game/Old/T_D_07", "/Game/Old/T_E_1").is_err(), "it would read one texture twice");
        assert!(repoint(&mut p, "/Game/T/T_C", "/Game/T/T_F").is_err(), "it does not read that one");
    }

    #[test]
    #[ignore = "reads the game and a mods folder, changes neither: REPAKXTRA_PAKS, REPAKXTRA_MODS"]
    fn which_mods_it_would_repair() {
        let [paks, mods] = ["REPAKXTRA_PAKS", "REPAKXTRA_MODS"].map(|n| PathBuf::from(std::env::var(n).expect(n)));
        let at = std::time::Instant::now();
        let stock = Index::stock(&paks, &aes_key()).unwrap();
        println!("the game's list: {} ms", at.elapsed().as_millis());
        for f in walkdir::WalkDir::new(mods).into_iter().flatten().filter(|f| f.path().extension().is_some_and(|e| e == "utoc")) {
            let at = std::time::Instant::now();
            match plan(f.path(), &stock, true) {
                Ok(p) if p.is_empty() => {}
                Ok(p) => {
                    let made = relinked(f.path(), &stock, &p).map(|(c, added)| format!("{} chunks, {} added", c.len(), added.len()));
                    let ms = at.elapsed().as_millis();
                    let badge = !plan(f.path(), &stock, false).unwrap().is_empty();
                    println!("{}: badge {badge}, {} materials to add, {} of its own, {made:?}, {ms} ms", f.path().display(), p.copies.len(), p.own.len());
                    p.copies.iter().take(3).for_each(|(m, l)| println!("    {m} {l:?}"));
                    // the repaired files, to compare two versions of the repair
                    if let Some(to) = std::env::var_os("REPAKXTRA_OUT") {
                        let done = relink(&paks, f.path(), &Path::new(&to).join(f.file_name()), "repaired").map(|c| (c.value.map(|v| v.len()), c.unread));
                        println!("    written: {done:?}");
                    }
                }
                Err(e) => println!("{}: {e}", f.path().display()),
            }
        }
    }
}
