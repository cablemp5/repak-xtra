//! repakxtra: writes a container as UAssetTool's create_mod_iostore does, so packages written here are packed without the tool.
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use rayon::prelude::*;

use crate::xtra_iostore_read::{oodle_compress, Borrowed, Container, Index};
use crate::xtra_vfx_engine::timed;
use crate::xtra_zen::{city64, Package};

type Res<T> = Result<T, String>;

const BLOCK: usize = 0x20000;
pub(crate) const PACKAGE_DATA: u8 = 1;
const CONTAINER_HEADER: u8 = 6;
const SHADER_LIBRARY: u8 = 8;
/// the chunks that hold shader code: a library and one of its groups
pub(crate) const SHADERS: [u8; 2] = [SHADER_LIBRARY, 9];
pub(crate) const MOUNT: &str = "../../../";
/// FIoContainerHeader version NoExportInfo, the one the tool writes.
const HEADER_VERSION: u32 = 3;
const HEADER_MAGIC: u32 = 0x496f_436e;

/// A package's container store entry.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub(crate) struct Store {
    pub(crate) imported: Vec<u64>,
    pub(crate) shader_maps: Vec<[u8; 20]>,
}

/// One chunk to write: its id, its path below the mount point when it has one, its bytes, and its store entry when a package.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Chunk {
    pub(crate) id: [u8; 12],
    pub(crate) path: Option<String>,
    pub(crate) data: Vec<u8>,
    pub(crate) store: Option<Store>,
}

fn ensure(ok: bool, why: &str) -> Res<()> {
    if ok { Ok(()) } else { Err(why.into()) }
}

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// FPackageId: CityHash64 of the ASCII-lowercased name as UTF-16.
pub(crate) fn package_id(name: &str) -> u64 {
    city64(&utf16(&name.to_ascii_lowercase()))
}

pub(crate) fn chunk_id(id: u64, kind: u8) -> [u8; 12] {
    let mut c = [0u8; 12];
    c[..8].copy_from_slice(&id.to_le_bytes());
    c[11] = kind;
    c
}

/// The store entry of a package written here: an import's package index points into this list, so it is every imported name in the batch's order.
pub(crate) fn store_of(pkg: &Package) -> Res<Store> {
    ensure(pkg.imported.names.len() == pkg.imported_numbers.len(), "imported package numbers")?;
    let imported = pkg.imported.names.iter().zip(&pkg.imported_numbers)
        .map(|(n, &num)| package_id(&if num == 0 { n.text.clone() } else { format!("{}_{}", n.text, num - 1) }))
        .collect();
    Ok(Store { imported, shader_maps: Vec::new() })
}

/// The container header chunk's bytes, before the padding the container adds.
#[allow(clippy::cast_possible_truncation)] // counts and offsets of one mod's packages
fn header_bytes(container: u64, packages: &[(u64, &Store)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(HEADER_MAGIC.to_le_bytes());
    out.extend(HEADER_VERSION.to_le_bytes());
    out.extend(container.to_le_bytes());
    out.extend((packages.len() as u32).to_le_bytes());
    packages.iter().for_each(|(id, _)| out.extend(id.to_le_bytes()));
    // each entry is two array views (count, offset from the view), the arrays after all entries
    let (mut fixed, mut arrays) = (Vec::new(), Vec::new());
    let base = packages.len() * 16;
    for (i, (_, s)) in packages.iter().enumerate() {
        let at = i * 16;
        let view = |n: usize, data_at: usize, view_at: usize| -> [u32; 2] { if n == 0 { [0, 0] } else { [n as u32, (data_at - view_at) as u32] } };
        let imported_at = base + arrays.len();
        let shaders_at = imported_at + s.imported.len() * 8;
        for v in view(s.imported.len(), imported_at, at).into_iter().chain(view(s.shader_maps.len(), shaders_at, at + 8)) {
            fixed.extend(v.to_le_bytes());
        }
        s.imported.iter().for_each(|p| arrays.extend(p.to_le_bytes()));
        s.shader_maps.iter().for_each(|h| arrays.extend(h));
    }
    out.extend(((fixed.len() + arrays.len()) as u32).to_le_bytes());
    out.extend(fixed);
    out.extend(arrays);
    // optional segment ids and entries, redirect names, localized packages, redirects: all empty
    out.extend([0u8; 20]);
    out
}

/// The store entries of a container header chunk this writes, by package id, in its order.
fn read_header(b: &[u8]) -> Res<Vec<(u64, Store)>> {
    let (stores, rest) = header_stores(b)?;
    ensure(rest.len() >= 20 && rest.iter().all(|x| *x == 0), "container header parts this does not write")?;
    Ok(stores)
}

/// Package ids whose store entry in this game container lists shader map hashes; neither route writes them.
pub(crate) fn shader_mapped(c: &Container, key: &[u8; 32]) -> Res<std::collections::HashSet<u64>> {
    let Some(h) = (0u32..).map_while(|i| c.chunk_id(i).map(|id| (i, id))).find(|(_, id)| id[11] == CONTAINER_HEADER) else { return Ok(Default::default()) };
    let b = c.read_entry(h.0, key).ok_or("the game's container header")?;
    Ok(header_stores(&b)?.0.into_iter().filter(|(_, s)| !s.shader_maps.is_empty()).map(|(id, _)| id).collect())
}

/// A container header's store entries and the bytes after them.
fn header_stores(b: &[u8]) -> Res<(Vec<(u64, Store)>, &[u8])> {
    let u32_at = |o: usize| b.get(o..o + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]) as usize).ok_or("container header");
    let u64_at = |o: usize| b.get(o..o + 8).map(|x| u64::from_le_bytes(x.try_into().unwrap_or_default())).ok_or("container header");
    ensure(u32_at(0)? == HEADER_MAGIC as usize && u32_at(4)? == HEADER_VERSION as usize, "a container header of another version")?;
    let count = u32_at(16)?;
    ensure(count <= b.len() / 8, "container header count")?;
    let ids = (0..count).map(|i| u64_at(20 + i * 8)).collect::<Result<Vec<u64>, &str>>()?;
    let buf_at = 24 + count * 8;
    let len = u32_at(buf_at - 4)?;
    let buf = b.get(buf_at..buf_at + len).ok_or("container header entries")?;
    let rest = &b[buf_at + len..];
    let view = |at: usize| -> Res<(usize, usize)> {
        let w = |o: usize| buf.get(o..o + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]) as usize).ok_or("container header view");
        Ok((w(at)?, at + w(at + 4)?))
    };
    // entries that share one list could ask for more memory than there is
    let mut left = buf.len();
    let stores = ids.into_iter().enumerate().map(|(i, id)| {
        let ((n, at), (m, sat)) = (view(i * 16)?, view(i * 16 + 8)?);
        left = left.checked_sub(n * 8 + m * 20).ok_or("lists of more than the container header holds")?;
        let imported = (0..n).map(|k| buf.get(at + k * 8..at + k * 8 + 8).map(|x| u64::from_le_bytes(x.try_into().unwrap_or_default())).ok_or("imported packages")).collect::<Result<_, _>>()?;
        let shader_maps = (0..m).map(|k| buf.get(sat + k * 20..sat + k * 20 + 20).and_then(|x| x.try_into().ok()).ok_or("shader maps")).collect::<Result<_, _>>()?;
        Ok((id, Store { imported, shader_maps }))
    }).collect::<Res<_>>()?;
    Ok((stores, rest))
}

/// The directory index as the tool builds it: one folder entry per folder path below the root, in first-seen order.
#[allow(clippy::cast_possible_truncation)] // a mod's file and folder counts
fn directory(files: &[(String, u32)]) -> Vec<u8> {
    // folder path -> its files, in first-seen order
    let mut dirs: Vec<(&str, Vec<(&str, u32)>)> = Vec::new();
    let mut at = std::collections::HashMap::new();
    for (path, chunk) in files {
        let (dir, file) = path.rsplit_once('/').unwrap_or(("", path));
        let i = *at.entry(dir).or_insert(dirs.len());
        if i == dirs.len() { dirs.push((dir, Vec::new())) }
        dirs[i].1.push((file, *chunk));
    }
    let (mut table, mut known): (Vec<&str>, _) = (Vec::new(), std::collections::HashMap::new());
    let mut idx = |s| -> u32 {
        *known.entry(s).or_insert_with(|| { table.push(s); (table.len() - 1) as u32 })
    };
    let none = u32::MAX;
    let mut dir_entries = vec![[none, if dirs.is_empty() { none } else { 1 }, none, none]];
    let mut file_entries: Vec<[u32; 3]> = Vec::new();
    for (i, (dir, fs)) in dirs.iter().enumerate() {
        let name = idx(dir);
        let first = file_entries.len() as u32;
        for (k, (f, chunk)) in fs.iter().enumerate() {
            let next = if k + 1 < fs.len() { first + k as u32 + 1 } else { none };
            file_entries.push([idx(f), next, *chunk]);
        }
        let sibling = if i + 1 < dirs.len() { i as u32 + 2 } else { none };
        dir_entries.push([name, none, sibling, first]);
    }
    let mut out = Vec::new();
    let fstring = |out: &mut Vec<u8>, s: &str| {
        out.extend(((s.len() + 1) as i32).to_le_bytes());
        out.extend(s.as_bytes());
        out.push(0);
    };
    fstring(&mut out, MOUNT);
    out.extend((dir_entries.len() as u32).to_le_bytes());
    dir_entries.iter().flatten().for_each(|v| out.extend(v.to_le_bytes()));
    out.extend((file_entries.len() as u32).to_le_bytes());
    file_entries.iter().flatten().for_each(|v| out.extend(v.to_le_bytes()));
    out.extend((table.len() as u32).to_le_bytes());
    table.iter().for_each(|s| fstring(&mut out, s));
    out
}

fn be40(v: u64) -> [u8; 5] {
    let b = v.to_be_bytes();
    [b[3], b[4], b[5], b[6], b[7]]
}

/// The container id UAssetTool gives a file of this name.
pub(crate) fn named_id(stem: &str) -> u64 {
    city64(&utf16(&stem.to_ascii_lowercase()))
}

/// What a container holds, as its table's chunk hashes tell it (0: unread). Every mod UAssetTool packed has one id between them.
pub(crate) fn source_id(utoc: &Path) -> u64 {
    std::fs::read(utoc).map_or(0, |b| city64(&b))
}

/// The id of an update of the container `own` (its source_id). `apart` is the mod picked, its folder too, and how the update is named: one original can have two updates that are both on.
pub(crate) fn update_id(own: u64, apart: &str) -> u64 {
    named_id(&format!("{own:016x} {apart}_updated"))
}

/// The id a container was written with.
pub(crate) fn id_of(utoc: &Path) -> Res<u64> {
    use std::io::Read;
    let mut b = [0; 64];
    std::fs::File::open(utoc).and_then(|mut f| f.read_exact(&mut b)).map_err(|e| format!("a container without a header ({e})"))?;
    Ok(u64::from_le_bytes(b[56..].try_into().unwrap_or_default()))
}

/// Under the id of its file's name, as UAssetTool does: for a file named after its mod.
pub(crate) fn write(utoc: &Path, chunks: &[Chunk], compress: &(dyn Fn(&[u8]) -> Option<Vec<u8>> + Sync)) -> Res<()> {
    write_as(utoc, named_id(&utoc.file_stem().ok_or("no container name")?.to_string_lossy()), chunks, compress)
}

/// Writes `utoc` and its .ucas from these chunks under the id `container`, the container header chunk last, compressing each 128 KB block with `compress` where that makes it smaller.
pub(crate) fn write_as(utoc: &Path, container: u64, chunks: &[Chunk], compress: &(dyn Fn(&[u8]) -> Option<Vec<u8>> + Sync)) -> Res<()> {
    write_from(utoc, container, chunks, &[], &SavedBlocks::default(), compress, &|_, _| None)
}

/// The most bytes of blocks worked on at once.
const HELD: usize = 64 << 20;

/// Runs of these whose sizes together stay within `most`, one alone when it is larger.
fn batches<T>(all: &[T], most: usize, size: impl Fn(&T) -> usize) -> Vec<&[T]> {
    let (mut out, mut from, mut held) = (Vec::new(), 0, 0);
    for (i, one) in all.iter().enumerate() {
        let n = size(one);
        if i > from && held + n > most {
            out.push(&all[from..i]);
            (from, held) = (i, 0);
        }
        held += n;
    }
    if from < all.len() { out.push(&all[from..]) }
    out
}

/// Compressed bytes decoded in this pack. Only retained chunks qualify and replacing a chunk drops its bytes.
#[derive(Debug)]
struct SavedChunk {
    length: usize,
    blocks: Vec<(usize, Box<[u8]>)>,
}

#[derive(Debug, Default)]
struct SavedBlocks {
    chunks: BTreeMap<[u8; 12], SavedChunk>,
    bytes: usize,
}

impl SavedBlocks {
    fn get(&self, id: &[u8; 12], length: usize, k: usize) -> Option<&[u8]> {
        let blocks = &self.chunks.get(id).filter(|c| c.length == length)?.blocks;
        let i = blocks.binary_search_by_key(&k, |b| b.0).ok()?;
        Some(&blocks[i].1)
    }
}

/// write_as, a block that one of the containers `from` stores compressed copied as it is there when it unpacks to the same bytes.
#[allow(clippy::cast_possible_truncation)] // block sizes, counts and table lengths of one mod
fn write_from(utoc: &Path, container: u64, chunks: &[Chunk], from: &[&Path], saved: &SavedBlocks, compress: Pack, unpack: Unpack) -> Res<()> {
    use std::io::Write;
    let failed = |e: std::io::Error| format!("Could not write the .ucas ({e})");
    let stores: Vec<(u64, &Store)> = chunks.iter().filter_map(|c| c.store.as_ref().map(|s| (u64::from_le_bytes(c.id[..8].try_into().unwrap_or_default()), s))).collect();
    let mut header = (!stores.is_empty()).then(|| header_bytes(container, &stores));
    if let Some(h) = &mut header { h.resize(h.len().next_multiple_of(16), 0) }
    // (its bytes, its id, whether to compress it)
    let all: Vec<(&[u8], [u8; 12], bool)> = chunks.iter().map(|c| (&c.data[..], c.id, true)).chain(header.as_deref().map(|h| (h, chunk_id(container, CONTAINER_HEADER), false))).collect();
    let blocks: Vec<(usize, usize, &[u8])> = all.iter().enumerate().flat_map(|(i, (d, ..))| d.chunks(BLOCK).enumerate().map(move |(k, b)| (i, k, b))).collect();
    // one that cannot be read or is laid out another way only means its blocks are compressed again
    let mut room = HELD.saturating_sub(saved.bytes);
    let stored: Vec<Stored> = from.iter().filter_map(|p| Stored::open(p, chunks, saved, &mut room).ok()).collect();
    let kept = std::sync::atomic::AtomicUsize::new(0);
    let pack = |&(i, k, b): &(usize, usize, &[u8])| -> Option<Cow<'_, [u8]>> {
        let (data, id, z) = all[i];
        if !z { return None }
        if let Some(p) = saved.get(&id, data.len(), k).map(Cow::Borrowed)
            .or_else(|| stored.iter().find_map(|s| s.block(&id, data.len(), k, b, unpack))) {
            kept.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            return Some(p);
        }
        compress(b).filter(|p| p.len() < b.len()).map(Cow::Owned)
    };
    let hashes: Vec<[u8; 32]> = timed(&format!("hashing {} bytes", all.iter().map(|a| a.0.len()).sum::<usize>()), || all.par_iter().map(|(d, ..)| blake3(d)).collect());
    let (mut ids, mut offlens, mut table) = (Vec::<u8>::new(), Vec::<u8>::new(), Vec::<u8>::with_capacity(blocks.len() * 12));
    let (mut files, mut named): (Vec<(String, u32)>, _) = (Vec::new(), std::collections::HashMap::new());
    let mut first = 0usize;
    for (i, (data, id, _)) in all.iter().enumerate() {
        if let Some(p) = chunks.get(i).and_then(|c| c.path.as_ref()) {
            // a path written twice keeps its first place and names the last chunk, as the tool's dictionary does
            let at = *named.entry(p).or_insert(files.len());
            if at == files.len() { files.push((p.clone(), 0)) }
            files[at].1 = i as u32;
        }
        ids.extend(id);
        offlens.extend(be40((first * BLOCK) as u64));
        offlens.extend(be40(data.len() as u64));
        first += data.len().div_ceil(BLOCK);
    }
    let ucas = utoc.with_extension("ucas");
    let mut out = std::io::BufWriter::with_capacity(1 << 20, std::fs::File::create(&ucas).map_err(failed)?);
    let written = timed(&format!("packing {} blocks", blocks.len()), || -> std::io::Result<()> {
        let mut at = 0u64;
        for batch in batches(&blocks, HELD, |b| b.2.len()) {
            let packed: Vec<_> = batch.par_iter().map(pack).collect();
            for ((.., raw), packed) in batch.iter().zip(&packed) {
                let bytes = packed.as_deref().unwrap_or(raw);
                table.extend(&at.to_le_bytes()[..5]);
                table.extend(&(bytes.len() as u32).to_le_bytes()[..3]);
                table.extend(&(raw.len() as u32).to_le_bytes()[..3]);
                table.push(u8::from(packed.is_some()));
                out.write_all(bytes)?;
                at += bytes.len() as u64;
            }
        }
        out.flush()
    });
    drop(out);
    written.map_err(|e| { let _ = std::fs::remove_file(&ucas); failed(e) })?;
    if uasset_toolkit::trace::enabled() && !from.is_empty() { eprintln!("[engine timing] {} of {} blocks kept as stored", kept.into_inner(), blocks.len()); }
    let compressed = table.chunks_exact(12).any(|e| e[11] != 0);
    let dir = directory(&files);
    let mut toc = Vec::with_capacity(144 + ids.len() * 3 + table.len() + dir.len());
    toc.extend(b"-==--==--==--==-");
    toc.extend([5u8, 0, 0, 0]);
    for v in [144, all.len(), table.len() / 12, 12, usize::from(compressed), 32, BLOCK, dir.len(), 1] {
        toc.extend((v as u32).to_le_bytes());
    }
    toc.extend(container.to_le_bytes());
    toc.extend([0u8; 16]);
    toc.extend([8 | u8::from(compressed), 0, 0, 0]);
    toc.extend(0u32.to_le_bytes());
    toc.extend(u64::MAX.to_le_bytes());
    toc.extend([0u8; 48]);
    toc.extend(ids);
    toc.extend(offlens);
    toc.extend(table);
    if compressed {
        let mut name = [0u8; 32];
        name[..5].copy_from_slice(b"Oodle");
        toc.extend(name);
    }
    toc.extend(dir);
    for h in hashes {
        toc.extend(h);
        toc.push(0);
    }
    std::fs::write(utoc, toc).map_err(|e| { let _ = std::fs::remove_file(&ucas); format!("Could not write the .utoc ({e})") })
}

type Pack<'a> = &'a (dyn Fn(&[u8]) -> Option<Vec<u8>> + Sync);
type Unpack<'a> = &'a (dyn Fn(&[u8], &mut [u8]) -> Option<usize> + Sync);

const METHOD: usize = 32;

/// A .utoc with a block table this reads: one plain .ucas, blocks no larger than the container says.
struct Blocks {
    toc: Vec<u8>,
    /// where the block table starts and ends
    at: usize,
    end: usize,
    methods: usize,
    block_size: usize,
    /// Oodle's place among the methods
    oodle: Option<usize>,
}

impl Blocks {
    fn open(utoc: &Path) -> Res<Blocks> {
        let toc = std::fs::read(utoc).map_err(|e| format!("Could not read the .utoc ({e})"))?;
        let head = toc.get(..144).filter(|h| h.starts_with(b"-==--==--==--==-") && (3..=5).contains(&h[16])).ok_or("a .utoc of another version")?;
        let g = |o: usize| u32::from_le_bytes([head[o], head[o + 1], head[o + 2], head[o + 3]]) as usize;
        ensure(head[80] & 6 == 0, "an encrypted or signed container")?;
        ensure(g(52) <= 1, "a container in several parts")?;
        let (count, methods, block_size) = (g(28), g(36), g(44));
        ensure(g(20) >= head.len() && g(32) == 12 && g(40) == METHOD && (1..=1 << 23).contains(&block_size), "a block table of another shape")?;
        let seeds = if head[16] >= 4 { g(84) } else { 0 } + if head[16] >= 5 { g(96) } else { 0 };
        let at = g(20) + g(24) * 22 + seeds * 4;
        let end = at + count * 12;
        let names = toc.get(end..end + methods * METHOD).ok_or("a .utoc that ends early")?;
        let oodle = names.chunks_exact(METHOD).position(|n| n.split(|b| *b == 0).next().is_some_and(|n| n.eq_ignore_ascii_case(b"Oodle")));
        // the most Oodle can make of a block it cannot make smaller
        let room = block_size + 274 * block_size.div_ceil(0x4_0000);
        ensure(toc[at..end].chunks_exact(12).all(|e| place(e).1 <= room && place(e).2 <= block_size), "a block larger than the container's blocks")?;
        Ok(Blocks { at, end, methods, block_size, oodle, toc })
    }
}

/// A block's place in the .ucas, its size there, and its size unpacked.
fn place(e: &[u8]) -> (u64, usize, usize) {
    (u64::from_le_bytes([e[0], e[1], e[2], e[3], e[4], 0, 0, 0]), u32::from_le_bytes([e[5], e[6], e[7], 0]) as usize, u32::from_le_bytes([e[8], e[9], e[10], 0]) as usize)
}

/// A block's bytes as the .ucas stores them.
fn stored_block(f: &mut std::fs::File, e: &[u8]) -> Res<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let (at, len, _) = place(e);
    let mut b = vec![0; len];
    f.seek(SeekFrom::Start(at)).and_then(|_| f.read_exact(&mut b)).map_err(|e| format!("Could not read the .ucas ({e})"))?;
    Ok(b)
}

// Share a bounded read across workers and keep file access for large or sparse inputs.
enum StoredData {
    Bytes(Vec<u8>),
    File(Mutex<std::fs::File>),
}

impl StoredData {
    fn load(mut file: std::fs::File, room: &mut usize, useful: usize) -> Self {
        use std::io::Read;
        if let Some(n) = file.metadata().ok().and_then(|m| usize::try_from(m.len()).ok()).filter(|&n| n <= useful && n <= *room) {
            let mut bytes = Vec::new();
            if bytes.try_reserve_exact(n).is_ok() {
                bytes.resize(n, 0);
                if file.read_exact(&mut bytes).is_ok() {
                    *room -= n;
                    return Self::Bytes(bytes);
                }
            }
        }
        Self::File(Mutex::new(file))
    }

    fn get(&self, entry: &[u8]) -> Option<Cow<'_, [u8]>> {
        match self {
            Self::Bytes(bytes) => {
                let (at, size, _) = place(entry);
                let start = usize::try_from(at).ok()?;
                Some(Cow::Borrowed(bytes.get(start..start.checked_add(size)?)?))
            }
            Self::File(f) => stored_block(&mut f.lock().unwrap_or_else(|e| e.into_inner()), entry).ok().map(Cow::Owned),
        }
    }
}

/// A container whose compressed blocks can go into another as they are.
struct Stored {
    blocks: Blocks,
    method: u8,
    ucas: StoredData,
    /// each chunk's first block and length, for chunks that start on a block
    chunks: std::collections::HashMap<[u8; 12], (usize, u64)>,
}

impl Stored {
    fn open(utoc: &Path, wanted: &[Chunk], saved: &SavedBlocks, room: &mut usize) -> Res<Stored> {
        let blocks = Blocks::open(utoc)?;
        ensure(blocks.block_size == BLOCK, "blocks of another size")?;
        let method = blocks.oodle.and_then(|n| u8::try_from(n + 1).ok()).ok_or("no block Oodle packed")?;
        let word = |o: usize| u32::from_le_bytes([blocks.toc[o], blocks.toc[o + 1], blocks.toc[o + 2], blocks.toc[o + 3]]) as usize;
        let (ids, n) = (word(20), word(24));
        let be = |b: &[u8]| b.iter().fold(0u64, |v, x| v << 8 | u64::from(*x));
        let places = blocks.toc[ids + n * 12..ids + n * 22].chunks_exact(10).map(|p| (be(&p[..5]), be(&p[5..])));
        let chunks: std::collections::HashMap<_, _> = blocks.toc[ids..ids + n * 12].as_chunks::<12>().0.iter().copied().zip(places)
            .filter_map(|(id, (at, len))| Some((id, (usize::try_from(at).ok().filter(|at| at % BLOCK == 0)? / BLOCK, len)))).collect();
        // No reason to read the whole file into memory a second time for blocks we already hold.
        let useful = wanted.iter().filter(|c| chunks.get(&c.id).is_some_and(|(_, len)| *len == c.data.len() as u64))
            .map(|c| c.data.len().saturating_sub(saved.chunks.get(&c.id).map_or(0, |s| s.blocks.len() * BLOCK))).sum();
        let ucas = StoredData::load(std::fs::File::open(utoc.with_extension("ucas")).map_err(|e| e.to_string())?, room, useful);
        Ok(Stored { blocks, method, ucas, chunks })
    }

    /// Block `k` of a chunk of `len` bytes as stored, when it is compressed and unpacks to `raw`.
    fn block(&self, id: &[u8; 12], len: usize, k: usize, raw: &[u8], unpack: Unpack) -> Option<Cow<'_, [u8]>> {
        let (first, _) = self.chunks.get(id).filter(|(_, n)| *n == len as u64)?;
        let entry = self.blocks.toc[self.blocks.at..self.blocks.end].as_chunks::<12>().0.get(first + k)?;
        let (_, size, whole) = place(entry);
        if entry[11] != self.method || whole != raw.len() || size >= whole { return None }
        let packed = self.ucas.get(entry)?;
        let mut out = vec![0; whole];
        (unpack(&packed, &mut out) == Some(whole) && out == raw).then_some(packed)
    }
}

/// `from`'s container at `to` with every block that is stored as it is compressed, all else byte for byte the same, then every block read back from both. On an error nothing is at `to`.
pub(crate) fn squeeze(from: &Path, to: &Path, compress: Pack, unpack: Unpack) -> Res<()> {
    squeezed(from, to, compress, unpack).inspect_err(|_| [to.to_path_buf(), to.with_extension("ucas")].iter().for_each(|f| { let _ = std::fs::remove_file(f); }))
}

#[allow(clippy::cast_possible_truncation)] // block sizes the table holds in 3 bytes
fn squeezed(from: &Path, to: &Path, compress: Pack, unpack: Unpack) -> Res<()> {
    use std::io::Write;
    let failed = |e: std::io::Error| format!("Could not write the compressed copy ({e})");
    let Blocks { toc, at, end, methods, block_size: _, oodle: known } = Blocks::open(from)?;
    let names = &toc[end..end + methods * METHOD];
    let oodle = u8::try_from(known.unwrap_or(methods) + 1).map_err(|_| "too many compression methods")?;
    let entries: Vec<&[u8]> = toc[at..end].chunks_exact(12).collect();
    let open = |utoc: &Path| std::fs::File::open(utoc.with_extension("ucas")).map_err(|e| format!("Could not open the .ucas ({e})"));
    let (mut source, mut out, mut written) = (open(from)?, std::fs::File::create(to.with_extension("ucas")).map_err(failed)?, 0u64);
    let mut table = Vec::with_capacity(end - at);
    for part in batches(&entries, HELD, |e| place(e).1) {
        let raw = part.iter().map(|e| stored_block(&mut source, e)).collect::<Res<Vec<_>>>()?;
        let packed: Vec<Option<Vec<u8>>> = part.par_iter().zip(&raw).map(|(e, b)| (e[11] == 0).then(|| compress(b).filter(|p| p.len() < b.len())).flatten()).collect();
        for ((e, raw), packed) in part.iter().zip(&raw).zip(&packed) {
            let (bytes, method) = packed.as_ref().map_or((raw, e[11]), |p| (p, oodle));
            table.extend(&written.to_le_bytes()[..5]);
            table.extend(&(bytes.len() as u32).to_le_bytes()[..3]);
            table.extend(&e[8..11]);
            table.push(method);
            out.write_all(bytes).map_err(failed)?;
            written += bytes.len() as u64;
        }
    }
    ensure(written < 1 << 40, "a container too large")?;
    drop(out);

    let mut made = toc[..at].to_vec();
    made[80] |= 1;
    made.extend(&table);
    made.extend(names);
    if known.is_none() {
        made[36..40].copy_from_slice(&(methods as u32 + 1).to_le_bytes());
        let mut name = [0u8; METHOD];
        name[..5].copy_from_slice(b"Oodle");
        made.extend(name);
    }
    made.extend(&toc[end + names.len()..]);
    std::fs::write(to, &made).map_err(failed)?;
    ensure(std::fs::read(to).is_ok_and(|b| b == made), "the compressed copy does not read back")?;

    let pairs: Vec<(&[u8], &[u8])> = entries.iter().copied().zip(table.chunks_exact(12)).collect();
    let mut copy = open(to)?;
    for part in batches(&pairs, HELD, |(was, now)| place(was).1 + place(now).1) {
        let read = part.iter().map(|(was, now)| Ok((was[11] == now[11], place(now).2, stored_block(&mut source, was)?, stored_block(&mut copy, now)?))).collect::<Res<Vec<_>>>()?;
        let same = read.par_iter().all(|(as_it_was, size, a, b)| {
            if *as_it_was {
                return a == b;
            }
            let mut raw = vec![0; *size];
            unpack(b, &mut raw) == Some(raw.len()) && raw == *a
        });
        ensure(same, "the compressed copy does not read back the same")?;
    }
    Ok(())
}

/// Every chunk of a plain container as write() takes it: the container header's entries on their packages, the header itself left out.
pub(crate) fn read(utoc: &Path) -> Res<Vec<Chunk>> {
    read_checked(utoc).map_err(|e| match e { ReadError::Unread(s) | ReadError::Layout(s) => s })
}

pub(crate) enum ReadError {
    Unread(String),
    Layout(String),
}

impl From<String> for ReadError {
    fn from(message: String) -> Self { Self::Layout(message) }
}

impl From<&str> for ReadError {
    fn from(message: &str) -> Self { Self::Layout(message.into()) }
}

pub(crate) fn read_checked(utoc: &Path) -> Result<Vec<Chunk>, ReadError> {
    let key = crate::xtra_iostore_read::aes_key();
    let mut c = Container::open(utoc, &key).map_err(ReadError::Unread)?;
    // Read the chunk tables once for this pass. Recheck their source before accepting the result.
    c.hold_tables().ok_or_else(|| ReadError::Unread("a chunk table".into()))?;
    let _open = Borrowed::new(std::slice::from_ref(&c));
    let d = c.directory_index();
    ensure(d.get(..14) == Some(b"\x0a\0\0\0../../../\0".as_slice()), "a container mounted elsewhere")?;
    let n = c.checked_entries().ok_or_else(|| ReadError::Unread("a chunk table".into()))?.ok_or("a container whose chunks share an id")?;
    let mut paths = vec![None; n];
    for f in c.files().ok_or("its file list")? {
        let at = paths.get_mut(f.entry as usize).ok_or("a file of no chunk")?;
        ensure(at.is_none(), "a chunk named by two files")?;
        *at = Some(f.raw);
    }
    let mut out = Vec::with_capacity(n);
    let mut stores = Vec::new();
    #[allow(clippy::cast_possible_truncation)] // the table counts its chunks in 32 bits
    let all = paths.into_par_iter().enumerate().map(|(i, path)| {
        let i = i as u32;
        let id = c.chunk_id(i).ok_or_else(|| ReadError::Unread("a chunk id".into()))?;
        let data = if c.entry_len(i) == Some(0) { Vec::new() } else {
            c.read_entry(i, &key).ok_or_else(|| ReadError::Unread("a chunk that does not read".into()))?
        };
        Ok((id, path, data))
    }).collect::<Result<Vec<_>, ReadError>>()?;
    if !c.unchanged() { return Err(ReadError::Unread("the container changed while it was read".into())); }
    for (id, path, data) in all {
        if id[11] == CONTAINER_HEADER {
            ensure(path.is_none() && stores.is_empty(), "a second container header")?;
            stores = read_header(&data)?;
        } else {
            out.push(Chunk { id, path, data, store: None });
        }
    }
    let at: std::collections::HashMap<[u8; 12], usize> = out.iter().enumerate().map(|(i, c)| (c.id, i)).collect();
    for (pkg, s) in stores {
        out[*at.get(&chunk_id(pkg, PACKAGE_DATA)).ok_or("a store entry of no package")?].store = Some(s);
    }
    Ok(out)
}

/// The most unpacked bytes one pack holds, of all it is made from. A larger one is UAssetTool's.
pub(crate) const MOST_HELD: u64 = 2 << 30;

/// What is left of `room` once chunks of these sizes are held too.
pub(crate) fn held(room: u64, sizes: impl IntoIterator<Item = Option<u64>>) -> Res<u64> {
    sizes.into_iter().try_fold(room, |n, s| n.checked_sub(s?)).ok_or_else(|| "more than can be held in memory at once".into())
}

/// held() for a whole container.
fn holds(room: u64, utoc: &Path) -> Res<u64> {
    let mut c = Container::open(utoc, &crate::xtra_iostore_read::aes_key())?;
    c.hold_tables().ok_or("a chunk table")?;
    let _open = Borrowed::new(std::slice::from_ref(&c));
    let n = u32::try_from(c.unique_entries().ok_or("a container whose chunks share an id")?).map_err(|e| e.to_string())?;
    let left = held(room, (0..n).map(|i| c.entry_len(i)))?;
    ensure(c.unchanged(), "the container changed while it was measured")?;
    Ok(left)
}

/// Packages of a mod that go into its update as they are, with their bulk data, straight from its container, when they fit in `room`.
fn kept(source: &Path, rels: &[String], room: u64) -> Res<(Vec<Chunk>, SavedBlocks)> {
    let key = crate::xtra_iostore_read::aes_key();
    let mut c = Container::open(source, &key)?;
    c.hold_tables().ok_or("a chunk table")?;
    let _open = Borrowed::new(std::slice::from_ref(&c));
    let n = u32::try_from(c.unique_entries().ok_or("a container whose chunks share an id")?).map_err(|e| e.to_string())?;
    let want: std::collections::HashSet<&str> = rels.iter().map(String::as_str).collect();
    let package = |id: &[u8; 12]| u64::from_le_bytes(id[..8].try_into().unwrap_or_default());
    let (mut paths, mut ids) = (std::collections::HashMap::new(), std::collections::HashSet::new());
    for f in c.files().ok_or("its file list")? {
        let raw = crate::xtra_unjudged::written_rel(&f.raw);
        if want.contains(raw.as_str()) {
            let id = c.chunk_id(f.entry).filter(|id| id[11] == PACKAGE_DATA).ok_or("a path of no package")?;
            ensure(ids.insert(package(&id)), "a package listed twice")?;
        }
        ensure(paths.insert(f.entry, raw).is_none(), "a chunk named by two files")?;
    }
    ensure(ids.len() == want.len() && want.len() == rels.len(), "a package the mod does not hold")?;
    let chunks: Vec<(u32, [u8; 12])> = (0..n).filter_map(|i| c.chunk_id(i).map(|id| (i, id))).collect();
    let header = chunks.iter().find(|(_, id)| id[11] == CONTAINER_HEADER).ok_or("a container with no header")?;
    let mut stores: std::collections::HashMap<u64, Store> = header_stores(&c.read_entry(header.0, &key).ok_or("the container header")?)?.0.into_iter().collect();
    let mut out = Vec::new();
    for (i, id) in chunks.into_iter().filter(|(_, id)| id[11] != CONTAINER_HEADER && ids.contains(&package(id))) {
        let store = if id[11] == PACKAGE_DATA { Some(stores.remove(&package(&id)).ok_or("a package with no store entry")?) } else { None };
        out.push((i, Chunk { id, path: paths.remove(&i), data: Vec::new(), store }, Vec::new()));
    }
    held(room, out.iter().map(|(i, ..)| c.entry_len(*i)))?;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let left = AtomicUsize::new(HELD);
    out.par_iter_mut().try_for_each(|(i, chunk, blocks)| -> Res<()> {
        if c.entry_len(*i) != Some(0) {
            let mut save = |k, b: &[u8]| {
                // Charge the map entry as well as its payload against the same budget as StoredData.
                let cost = b.len() + if blocks.is_empty() { 256 } else { 64 };
                if left.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(cost)).is_ok() {
                    blocks.push((k, Box::<[u8]>::from(b)));
                }
            };
            chunk.data = c.read_entry_with(*i, &key, Some((BLOCK, &mut save))).ok_or("a chunk that does not read")?;
        }
        Ok(())
    })?;
    ensure(c.unchanged(), "the container changed while it was read")?;
    let mut saved = SavedBlocks { bytes: HELD - left.into_inner(), ..Default::default() };
    let chunks = out.into_iter().map(|(_, chunk, blocks)| {
        if !blocks.is_empty() { saved.chunks.insert(chunk.id, SavedChunk { length: chunk.data.len(), blocks }); }
        chunk
    }).collect();
    Ok((chunks, saved))
}

/// Refuses a path the container cannot list, or one listed twice: directory() spells them as UTF-8 FStrings, which the game reads as ASCII.
pub(crate) fn spelled<'a>(paths: impl IntoIterator<Item = &'a str>) -> Res<()> {
    let mut seen = std::collections::HashSet::new();
    for p in paths {
        ensure(p.is_ascii(), "a path that is not ASCII")?;
        ensure(p.contains('/'), "a file at the mount root")?;
        ensure(!p.starts_with('/') && !p.ends_with('/') && !p.contains("//") && p.bytes().all(|b| (0x20..0x7f).contains(&b) && b != b'\\'), "a path the directory index cannot spell")?;
        ensure(seen.insert(p.to_ascii_lowercase()), "two files at one path")?;
    }
    Ok(())
}

/// The most bytes of finished files that wait for their pack in memory. What does not fit waits in the run's folder.
const MOST_HANDED: usize = 256 << 20;

/// Finished files waiting for their pack, by the folder they are meant for and their path in it.
struct Handed {
    runs: BTreeMap<PathBuf, BTreeMap<String, Vec<u8>>>,
    bytes: usize,
}

static HANDED: Mutex<Handed> = Mutex::new(Handed { runs: BTreeMap::new(), bytes: 0 });

fn handed() -> MutexGuard<'static, Handed> {
    HANDED.lock().unwrap_or_else(|e| e.into_inner())
}

impl Handed {
    /// As the disk finds a file: either slash, any case.
    fn key(rel: &str) -> String {
        rel.replace('\\', "/").to_ascii_lowercase()
    }

    fn remove(&mut self, dir: &Path, rel: &str) {
        if let Some(bytes) = self.runs.get_mut(dir).and_then(|files| files.remove(&Self::key(rel))) {
            self.bytes -= bytes.len();
        }
    }

    fn take(&mut self, dir: &Path) -> BTreeMap<String, Vec<u8>> {
        let files = self.runs.remove(dir).unwrap_or_default();
        self.bytes -= files.values().map(Vec::len).sum::<usize>();
        files
    }

    fn remove_ended(&mut self) {
        self.runs.retain(|dir, files| {
            if dir.parent().is_some_and(Path::is_dir) { return true; }
            self.bytes -= files.values().map(Vec::len).sum::<usize>();
            false
        });
    }

    /// The bytes come back when they would pass `most`, and an earlier file of that path is gone either way.
    fn put(&mut self, most: usize, dir: &Path, rel: &str, bytes: Vec<u8>) -> Option<Vec<u8>> {
        self.remove(dir, rel);
        // A large mod can produce thousands of files. Count them once instead of scanning every run on each insert.
        if self.bytes.saturating_add(bytes.len()) > most { return Some(bytes); }
        self.bytes += bytes.len();
        self.runs.entry(dir.to_path_buf()).or_default().insert(Self::key(rel), bytes);
        None
    }
}

/// A finished file for the pack that is given `dir`.
pub(crate) fn hand(dir: &Path, rel: &str, bytes: Vec<u8>) -> Res<()> {
    let over = handed().put(MOST_HANDED, dir, rel, bytes);
    let Some(bytes) = over else { return Ok(()) };
    let to = dir.join(rel);
    std::fs::create_dir_all(to.parent().ok_or("a folder")?).and_then(|()| std::fs::write(&to, bytes)).map_err(|e| e.to_string())
}

/// What still waits for `dir` in memory, given up.
pub(crate) fn unhand(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    handed().take(dir)
}

/// Gives up what waits for runs that ended before their pack: a run takes its folder away.
pub(crate) fn unhand_ended() {
    handed().remove_ended();
}

/// The finished files `rels` of `dir`, from memory or its folder, when they fit in `room`, and the room left.
fn finished(dir: &Path, rels: &[String], room: u64) -> Res<(Vec<(String, Vec<u8>)>, u64)> {
    let mut ready = unhand(dir);
    let room = held(room, rels.iter().map(|r| ready.get(&Handed::key(r)).map(|b| b.len() as u64).or_else(|| std::fs::metadata(dir.join(r)).ok().map(|m| m.len()))))?;
    let files = rels.iter().map(|r| {
        let bytes = match ready.remove(&Handed::key(r)) { Some(b) => b, None => std::fs::read(dir.join(r)).map_err(|e| e.to_string())? };
        Ok((r.replace('\\', "/"), bytes))
    }).collect::<Res<_>>()?;
    Ok((files, room))
}

/// The tool's container (none when every package is native), the mod's own chunks, and native packages; a shader library or a package in both declines.
pub(crate) fn mix(tool: Option<&Path>, own: Vec<Chunk>, native: &[(String, Vec<u8>)]) -> Res<Vec<Chunk>> {
    mix_owned(tool, own, native.to_vec())
}

fn mix_owned(tool: Option<&Path>, own: Vec<Chunk>, native: Vec<(String, Vec<u8>)>) -> Res<Vec<Chunk>> {
    let out = match tool {
        Some(t) => { holds(MOST_HELD, t)?; read(t)? }
        None => Vec::new(),
    };
    mix_read(out, own, native)
}

pub(crate) fn mix_read(mut out: Vec<Chunk>, own: Vec<Chunk>, native: Vec<(String, Vec<u8>)>) -> Res<Vec<Chunk>> {
    let packed: std::collections::HashSet<[u8; 12]> = out.iter().map(|c| c.id).collect();
    ensure(own.iter().all(|c| !packed.contains(&c.id)), "a package the tool also packed")?;
    out.extend(own);
    ensure(!out.iter().any(|c| c.id[11] == SHADER_LIBRARY), "a shader library")?;
    // no tool container seen so far lists any, so their 20-byte entries are not proven to write back in place
    ensure(out.iter().all(|c| c.store.as_ref().is_none_or(|s| s.shader_maps.is_empty())), "a package with shader maps")?;
    spelled(out.iter().filter_map(|c| c.path.as_deref()).chain(native.iter().map(|(p, _)| p.as_str())))?;
    let own = native.into_par_iter().map(|(path, bytes)| {
        let pkg = Package::read(&bytes)?;
        let name = pkg.own_name().ok_or("a package with no name")?;
        ensure(path.to_ascii_lowercase().ends_with(".uasset"), "a package path")?;
        let id = chunk_id(package_id(&name), PACKAGE_DATA);
        let store = Some(store_of(&pkg)?);
        Ok(Chunk { id, path: Some(path), data: bytes, store })
    }).collect::<Res<Vec<_>>>()?;
    let mut ids: std::collections::HashSet<[u8; 12]> = out.iter().map(|c| c.id).collect();
    ensure(own.iter().all(|c| ids.insert(c.id)), "a package the tool also packed")?;
    out.extend(own);
    Ok(out)
}

/// The written container reads back as these chunks through the app's reader, and its blocks fit its .ucas.
pub(crate) fn verify(utoc: &Path, chunks: &[Chunk]) -> Res<()> {
    let toc = std::fs::read(utoc).map_err(|e| e.to_string())?;
    crate::xtra_container::check_payload(utoc, &toc)?;
    let back = read(utoc)?;
    ensure(back.len() == chunks.len(), "a chunk count")?;
    chunks.par_iter().zip(&back).try_for_each(|(a, b)| {
        ensure(a == b, &format!("chunk {} does not read back the same", a.path.as_deref().unwrap_or("without a name")))?;
        if let (Some(s), Ok(p)) = (&a.store, Package::read_any(&a.data)) {
            store_matches(&p, s)?;
        }
        Ok(())
    })
}

/// A package's store entry lists its imported packages exactly: another order or count aims its imports at other packages.
pub(crate) fn store_matches(pkg: &Package, s: &Store) -> Res<()> {
    ensure(store_of(pkg)?.imported == s.imported, "a store entry that is not its package's imported packages")
}

/// The companion .pak the tool writes beside a container with no raw files: an empty pak, version 11, its index encrypted.
pub(crate) fn empty_pak(key: &[u8; 32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(416);
    crate::xtra_pak_write::write(&mut out, MOUNT, 0, key, []).expect("nothing to refuse");
    out
}

/// Whether a material instance's data has the end all of the game's have: a few bytes less, and the game reads on past it and closes.
pub(crate) fn ends_whole(data: &[u8]) -> bool {
    const END: [u8; 19] = [1, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 3, 0, 0, 0, 0];
    // its own shaders follow the end
    data.windows(END.len()).any(|w| w == END)
}

/// What a package's import names: another package's object by name and hash, wherever its lists have them, or the id itself.
fn named(p: &Package, import: u64) -> Res<(String, u64)> {
    const OBJECT: u64 = 2;
    if import >> 62 != OBJECT { return Ok((String::new(), import)); }
    let (of, at) = ((import >> 32) as usize & 0x3fff_ffff, (import & 0xffff_ffff) as usize);
    let (Some(name), Some(number), Some(hash)) = (p.imported.names.get(of), p.imported_numbers.get(of), p.public_hashes.get(at)) else { return Err("an import that points nowhere".into()) };
    Ok((if *number == 0 { name.text.clone() } else { format!("{}_{}", name.text, number - 1) }, *hash))
}

/// `has` is None for a package the game lacks. Refuses a changed package that lacks one of its objects, asks for one the game does not have, or has a material instance cut short.
fn loads(package: &[u8], was: &[u8], has: impl Fn(&str, u64) -> Option<bool>) -> Res<()> {
    let (now, was) = (Package::read_any(package)?, Package::read_any(was)?);
    ensure(now.exports.len() == was.exports.len(), "another number of objects than the game's")?;
    for (a, b) in now.exports.iter().zip(&was.exports) {
        let same = (a.outer, a.public_hash, a.flags) == (b.outer, b.public_hash, b.flags)
            && named(&now, a.class)? == named(&was, b.class)? && named(&now, a.super_index)? == named(&was, b.super_index)? && named(&now, a.template)? == named(&was, b.template)?;
        ensure(same, "an object of another kind than the game's")?;
    }
    let asked = |p: &Package| p.imports.iter().map(|w| named(p, *w)).collect::<Res<std::collections::HashSet<_>>>();
    let before = asked(&was)?;
    // the game's own scenes name a few packages it never shipped: those are skipped whatever object they ask for
    let there = |i: &(String, u64)| has(&i.0, i.1).unwrap_or_else(|| before.iter().any(|b| b.0 == i.0));
    ensure(asked(&now)?.iter().all(|i| i.0.is_empty() || before.contains(i) || there(i)), "an object the game does not have")?;
    let material = (package_id("/Script/Engine/MaterialInstanceConstant") & (u64::MAX >> 2)) | (1 << 62);
    ensure(now.exports.iter().zip(&was.exports).all(|(a, b)| a.class != material || a.data == b.data || ends_whole(&a.data)), "a material instance that is cut short")
}

/// `loads` for each of these packages the game has.
pub(crate) fn all_load(chunks: &[Chunk], game: &Index, key: &[u8; 32]) -> Res<()> {
    let known = Mutex::new(std::collections::HashMap::<(String, u64), Option<bool>>::new());
    let has = |name: &str, hash: u64| {
        let mut known = known.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        *known.entry((name.to_string(), hash)).or_insert_with(|| {
            let there = || game.package(name, key).and_then(|b| Package::read_any(&b).ok()).is_some_and(|p| p.exports.iter().any(|e| e.public_hash == hash));
            game.has(name).then(there)
        })
    };
    chunks.par_iter().filter(|c| c.id[11] == PACKAGE_DATA).try_for_each(|c| {
        let Some(path) = c.path.as_deref().map(|p| p.strip_suffix(".uasset").unwrap_or(p)).filter(|p| game.has(p)) else { return Ok(()) };
        let was = game.package(path, key).ok_or_else(|| format!("{path} could not be read from the game"))?;
        loads(&c.data, &was, has).map_err(|e| format!("{path} would not load right in the game, so nothing was installed: {e}"))
    })
}

/// A mod of these packages at `base`.pak, .utoc, and .ucas, written and read back whole. An error leaves none of them.
pub(crate) fn pack_as_game(game: &Index, key: &[u8; 32], packages: &[(String, Vec<u8>)], base: &Path) -> Res<PathBuf> {
    ensure(oodle_compress(&[0u8; 4096]).is_some(), "Oodle could not be loaded")?;
    let mut chunks = mix(None, Vec::new(), packages)?;
    crate::xtra_vfx_names::name_as_game(&mut chunks, game, key)?;
    all_load(&chunks, game, key)?;
    let [utoc, ucas, pak] = [".utoc", ".ucas", ".pak"].map(|ext| {
        let mut p = base.as_os_str().to_owned();
        p.push(ext);
        PathBuf::from(p)
    });
    let done = write(&utoc, &chunks, &|b| oodle_compress(b))
        .and_then(|()| verify(&utoc, &chunks))
        .and_then(|()| std::fs::write(&pak, empty_pak(key)).map_err(|e| e.to_string()));
    if done.is_err() {
        for p in [&utoc, &ucas, &pak] {
            let _ = std::fs::remove_file(p);
        }
    }
    done.map(|()| pak)
}

/// The same 32-byte chunk hash as the tool, using the fastest implementation available on this CPU.
pub(crate) fn blake3(data: &[u8]) -> [u8; 32] {
    *blake3::hash(data).as_bytes()
}

/// A carried material instance to write here: its path in the mod, the game's JSON, and the carried JSON.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NativeItem {
    rel: String,
    game_json: String,
    edited: String,
}

/// What step 8 wrote here, and why each other item stays with the tool.
#[derive(serde::Serialize, Default)]
pub(crate) struct Written {
    written: Vec<String>,
    declined: Vec<(String, String)>,
}

/// Each item written onto the game's package into out, its carried JSON moved to json_out so the tool leaves it.
pub(crate) fn write_native(paks: &Path, usmap: &Path, items: &[NativeItem], out: &Path, json_out: &Path) -> Res<Written> {
    let key = crate::xtra_iostore_read::aes_key();
    let stock = crate::xtra_iostore_read::Index::stock(paks, &key)?;
    let s = crate::xtra_mi_read::Schema::of(&crate::xtra_usmap_diff::Mapping::load(usmap)?)?;
    let scripts = crate::xtra_native_route::classes(paks, &key).ok_or("the game's script classes")?;
    let mut listed = std::collections::HashMap::<String, usize>::new();
    items.iter().for_each(|it| *listed.entry(it.rel.to_ascii_lowercase()).or_default() += 1);
    let one = |it: &NativeItem| -> Res<()> {
        let low = it.rel.to_ascii_lowercase();
        ensure(listed.get(&low) == Some(&1), "a path listed twice")?;
        let rel = crate::xtra_unjudged::game_rel(&it.rel);
        ensure(rel.to_ascii_lowercase().starts_with("marvel/") && low.ends_with(".uasset") && !it.rel.contains(".."), "a path outside Marvel/")?;
        let game = stock.package(&rel, &key).ok_or("the game's package")?;
        let read = |p: &str| crate::xtra_niagara::read_json(Path::new(p));
        let bytes = crate::xtra_zen_write::write(&game, &read(&it.game_json)?, &read(&it.edited)?, &s, &scripts)?;
        let json = json_out.join(&it.rel).with_extension("json");
        std::fs::create_dir_all(json.parent().ok_or("a folder")?).map_err(|e| e.to_string())?;
        hand(out, &it.rel, bytes)?;
        std::fs::rename(&it.edited, &json).map_err(|e| { handed().remove(out, &it.rel); let _ = std::fs::remove_file(out.join(&it.rel)); e.to_string() })
    };
    let (ok, no): (Vec<_>, Vec<_>) = items.par_iter().map(|it| (it.rel.clone(), one(it))).collect::<Vec<_>>().into_iter().partition(|(_, r)| r.is_ok());
    Ok(Written { written: ok.into_iter().map(|(r, _)| r).collect(), declined: no.into_iter().map(|(r, e)| (r, e.err().unwrap_or_default())).collect() })
}

/// All packages were packed here. The only loose files we can carry separately are the original sound banks and media.
fn sound_companion(source: &Path, input: &Path, pak: &Path) -> Res<()> {
    let original = crate::xtra_vfx_names::main_file(source)?;
    let key = crate::xtra_iostore_read::aes_key();
    let list = crate::xtra_pak_index::list(&original, &key).ok_or("could not list the companion")?;
    ensure(list.mount_point == MOUNT && list.total_uncompressed_bytes <= MOST_HELD, "unsupported companion")?;
    let mut sounds = BTreeMap::new();
    for item in walkdir::WalkDir::new(input).follow_root_links(false) {
        let item = item.map_err(|e| e.to_string())?;
        if item.file_type().is_dir() { continue; }
        let rel = item.path().strip_prefix(input).ok().and_then(Path::to_str).ok_or("invalid companion path")?.replace('\\', "/");
        ensure(item.file_type().is_file() && crate::xtra_soundmerge::sound_key(&rel).is_some(), "files other than sounds left for the tool")?;
        sounds.insert(rel, item.into_path());
    }
    // The updater never carries the old packer's root manifests into a rebuilt mod.
    let files: Vec<_> = list.files.into_iter().filter(|f| {
        let path = f.path.trim_start_matches('/');
        !path.eq_ignore_ascii_case("chunknames") && !path.eq_ignore_ascii_case("patched_files")
    }).collect();
    ensure(!sounds.is_empty() && sounds.len() == files.len(), "unexpected companion contents")?;
    let entries = files.into_iter().map(|entry| {
        let path = sounds.get(&entry.path).ok_or("missing companion sound")?;
        let bytes = crate::xtra_pak_index::file(&original, &key, &entry.path).ok_or("unreadable companion sound")?;
        ensure(path.metadata().is_ok_and(|m| m.len() == entry.size) && std::fs::read(path).is_ok_and(|b| b == bytes), "companion sound changed")?;
        Ok((entry.path, bytes.into()))
    });
    crate::xtra_pak_write::save(pak, MOUNT, 0, entries).map(drop)
}

/// Step 9 with native packages: the tool packs any remaining packages, then one container holds both.
#[allow(clippy::too_many_arguments)] // the pack step's arguments plus the native packages
pub(crate) async fn pack_native(tool: &Path, usmap: &str, input_dir: &str, output_base: &str, allowed: &[String], native_dir: &Path, rels: &[String], source: &str, apart: &str, own: &[String], paks: &Path, progress: &dyn crate::vfx_updater::progress::VfxProgressSink) -> Res<String> {
    let low = |r: &str| r.replace('\\', "/").to_ascii_lowercase();
    let native: std::collections::HashSet<String> = rels.iter().chain(own).map(|r| low(r)).collect();
    let rest: Vec<String> = allowed.iter().filter(|r| !native.contains(&low(r))).cloned().collect();
    ensure(crate::xtra_iostore_read::oodle_compress(&[0u8; 4096]).is_some(), "Oodle could not be loaded")?;
    let utoc = std::path::PathBuf::from(format!("{output_base}.utoc"));
    crate::xtra_lock::output(&utoc).map_err(crate::xtra_lock::plain)?;
    // The manifest still names omitted packages, including ones that match the game.
    let mut has_files = false;
    let mut has_packages = false;
    for entry in walkdir::WalkDir::new(input_dir).follow_root_links(false) {
        let entry = entry.map_err(|e| e.to_string())?;
        if entry.file_type().is_dir() { continue; }
        has_files = true;
        if entry.file_type().is_file() && entry.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("uasset") || x.eq_ignore_ascii_case("umap")) {
            has_packages = true;
            break;
        }
    }
    let part = Path::new(output_base).with_file_name("toolpart");
    crate::xtra_lock::output(&part).map_err(crate::xtra_lock::plain)?;
    let done = async {
        let sounds = (has_files && !has_packages).then(|| PathBuf::from(input_dir));
        let tool_toc = if has_packages {
            // An empty manifest would tell the tool to pack the whole folder.
            ensure(!rest.is_empty(), "unexpected staged package")?;
            let base = part.join(Path::new(output_base).file_name().ok_or("no container name")?);
            std::fs::create_dir_all(&part).map_err(|e| e.to_string())?;
            Some(std::path::PathBuf::from(crate::vfx_updater::uasset_tool::pack_to_iostore(tool, usmap, input_dir, &base.to_string_lossy(), Some(&rest), progress).await?))
        } else {
            None
        };
        let (paks, source, apart, own) = (paks.to_path_buf(), source.to_string(), apart.to_string(), own.to_vec());
        let (natives, room) = finished(native_dir, rels, MOST_HELD)?;
        let room = match &tool_toc { Some(t) => holds(room, t)?, None => room };
        crate::blocking(move || {
            let pak = utoc.with_extension("pak");
            let done = (|| {
                if let Some(input) = &sounds { sound_companion(Path::new(&source), input, &pak)?; }
                let (own, mut saved) = if own.is_empty() { Default::default() } else { timed("the kept packages", || kept(Path::new(&source), &own, room))? };
                let mut chunks = timed("the mix", || mix_owned(tool_toc.as_deref(), own, natives))?;
                // the names step corrects what is left wrong, with its own reasons
                let key = crate::xtra_iostore_read::aes_key();
                let _ = timed("the names of the pack", || crate::xtra_iostore_read::Index::stock(&paks, &key).and_then(|stock| crate::xtra_vfx_names::name_with(&mut chunks, &stock, &key, |id| { saved.chunks.remove(&id); })));
                let from: Vec<&Path> = tool_toc.as_deref().into_iter().chain([Path::new(&source)]).collect();
                timed("the write", || write_from(&utoc, update_id(source_id(Path::new(&source)), &apart), &chunks, &from, &saved, &crate::xtra_iostore_read::oodle_compress, &crate::xtra_iostore_read::oodle))?;
                drop(saved);
                timed("the pack read back", || verify(&utoc, &chunks))?;
                match &tool_toc {
                    Some(t) => std::fs::copy(t.with_extension("pak"), &pak).map(drop),
                    None if sounds.is_some() => Ok(()),
                    None => std::fs::write(&pak, empty_pak(&crate::xtra_iostore_read::aes_key())),
                }.map_err(|e| e.to_string())
            })();
            if done.is_err() {
                for p in [&utoc, &utoc.with_extension("ucas"), &pak] { let _ = std::fs::remove_file(p); }
            }
            done.map(|()| utoc.to_string_lossy().to_string())
        }).await
    }.await;
    let _ = std::fs::remove_dir_all(&part);
    done
}

/// Step 8's native half; None when native-first is off.
#[tauri::command]
pub async fn xtra_vfx_native_write(game_paks: String, usmap_path: String, items: Vec<NativeItem>, out_dir: String, json_out: String) -> Res<Option<Written>> {
    if !crate::xtra_native_route::enabled() { return Ok(None) }
    for p in [&out_dir, &json_out] { crate::xtra_lock::output(Path::new(p)).map_err(crate::xtra_lock::plain)? }
    for it in &items { crate::xtra_lock::output(Path::new(&it.edited).parent().ok_or("a folder")?).map_err(crate::xtra_lock::plain)? }
    crate::blocking(move || write_native(Path::new(&game_paks), Path::new(&usmap_path), &items, Path::new(&out_dir), Path::new(&json_out)).map(Some)).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)] // the pack step's arguments plus the native packages
pub async fn xtra_vfx_native_pack(window: tauri::Window, app: tauri::AppHandle, usmap_path: String, input_dir: String, output_base: String, allowed_assets: Vec<String>, native_dir: String, rels: Vec<String>, source: String, apart: String, kept: Vec<String>, game_paks: String) -> Res<String> {
    ensure(crate::xtra_native_route::enabled(), "native packing is off")?;
    let tool = crate::vfx_updater::file_ops::get_uasset_tool_path(&app)?;
    let progress = crate::vfx_updater::progress::TauriVfxProgressSink::new(&window);
    pack_native(&tool, &usmap_path, &input_dir, &output_base, &allowed_assets, Path::new(&native_dir), &rels, &source, &apart, &kept, Path::new(&game_paks), &progress).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xtra_zen::tests::sample;

    #[test]
    fn a_package_the_game_would_crash_on_is_refused() {
        const END: [u8; 19] = [1, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 3, 0, 0, 0, 0];
        let made = |edit: &dyn Fn(&mut Package)| {
            let mut m = crate::xtra_asset_answers::tests::Made::new("/Game/MI_Mvp");
            m.import(2 << 62);
            m.add("MI_Mvp", "MaterialInstanceConstant", None, [&[0x0A, 3, 0xFF, 0xFF, 0xFF, 0xFF][..], &END, &[7; 30]].concat());
            let mut p = Package::read(&m.write()).unwrap();
            edit(&mut p);
            p.write().unwrap()
        };
        let game = made(&|_| {});
        let versioned = made(&|p| p.versions = vec![0; 20]);
        assert!(Package::read(&versioned).is_err());
        assert_eq!(loads(&versioned, &game, |_, _| None), Ok(()));
        assert_eq!(loads(&game, &versioned, |_, _| None), Ok(()));
        let check = |edit: &dyn Fn(&mut Package)| loads(&made(edit), &game, |name, hash| (name == "/Game/M_Hide").then_some(hash == 9));
        let point = |p: &mut Package, name: &str| { p.imported.names[0].text = name.into(); p.public_hashes[0] = 9; };
        assert_eq!(check(&|p| p.exports[0].data.truncate(25)), Ok(()), "without shaders of its own");
        assert_eq!(check(&|p| point(p, "/Game/M_Hide")), Ok(()));
        assert!(check(&|p| p.exports[0].data = [&[0x0A, 3, 0xFF, 0xFF, 0xFF, 0xFF][..], &END[5..]].concat()).is_err(), "four bytes short");
        assert!(check(&|p| point(p, "/Game/M_Gone")).is_err(), "a material the game does not have");
        assert!(check(&|p| { point(p, "/Game/M_Hide"); p.public_hashes[0] = 8; }).is_err(), "another object of a package the game has");
        assert_eq!(check(&|p| p.public_hashes[0] = 8), Ok(()), "a package the game names and never shipped");
        assert!(check(&|p| p.exports[0].public_hash = 5).is_err(), "an object others no longer find");
        assert!(check(&|p| p.exports[0].class = 1 << 62).is_err(), "another class");
        let elsewhere = |at: u64| made(&|p| { p.public_hashes = vec![9; 2]; p.public_hashes[at as usize] = 4; p.exports[0].class = (2 << 62) | at; p.imports = vec![(2 << 62) | at]; });
        assert_eq!(loads(&elsewhere(1), &elsewhere(0), |_, _| Some(false)), Ok(()), "the same class listed in another place");
        let versioned = made(&|p| p.versions = [&[7u8; 16][..], &1u32.to_le_bytes(), &[9; 20]].concat());
        for (mine, was) in [(&versioned, &game), (&game, &versioned), (&versioned, &versioned)] {
            assert_eq!(loads(mine, was, |_, _| None), Ok(()), "with version numbers");
        }
    }

    #[test]
    #[ignore = "needs the game and a container made from it: REPAKXTRA_PAKS, REPAKXTRA_BUILT (.utoc)"]
    fn a_built_container_loads() {
        let [paks, built] = ["REPAKXTRA_PAKS", "REPAKXTRA_BUILT"].map(|n| PathBuf::from(std::env::var(n).expect(n)));
        let key = crate::xtra_iostore_read::aes_key();
        let chunks = read(&built).unwrap();
        assert_eq!(all_load(&chunks, &Index::stock(&paks, &key).unwrap(), &key), Ok(()));
        println!("{} chunks the game loads", chunks.len());
    }

    #[test]
    fn a_package_the_game_would_crash_on_is_refused_even_with_versioned_dependencies() {
        let dir = tempfile::tempdir().unwrap();
        let utoc = dir.path().join("game.utoc");
        let chunk = |name: &str, p: &Package| Chunk {
            id: chunk_id(package_id(name), PACKAGE_DATA),
            path: Some(format!("Marvel/Content/{name}.uasset")),
            data: p.write().unwrap(),
            store: Some(store_of(p).unwrap()),
        };
        let mut game = sample();
        game.imports = vec![2 << 62];
        game.imported.names[0].text = "/Game/Old".into();
        let mut dep = game.clone();
        dep.versions = vec![0; 20];
        dep.exports[0].public_hash = 123;
        write(&utoc, &[chunk("Main", &game), chunk("Dep", &dep)], &|_| None).unwrap();
        let key = crate::xtra_iostore_read::aes_key();
        let index = Index::open([utoc], &key).unwrap();
        assert!(index.has("/Game/Dep") && index.has("/Game/Main"));
        game.imported.names[0].text = "/Game/Dep".into();
        game.public_hashes[0] = 123;
        assert_eq!(all_load(&[chunk("Main", &game)], &index, &key), Ok(()));
        game.public_hashes[0] = 124;
        assert!(all_load(&[chunk("Main", &game)], &index, &key).is_err());
    }

    #[test]
    fn chunks_past_the_most_a_pack_holds_are_refused() {
        assert_eq!(held(MOST_HELD, [Some(MOST_HELD - 3), Some(1)]), Ok(2), "what is left is the next part's");
        assert!(held(2, [Some(2), Some(1)]).is_err());
        assert!(held(MOST_HELD, [Some(1), None]).is_err(), "a size that does not read");
    }

    #[test]
    fn finished_files_wait_in_memory_up_to_the_limit_and_the_rest_on_disk() {
        let mut h = Handed { runs: BTreeMap::new(), bytes: 0 };
        let (a, b) = (Path::new("a/native"), Path::new("b/native"));
        assert_eq!(h.put(10, a, "M\\X.uasset", vec![1; 6]), None);
        assert_eq!(h.put(10, b, "M/X.uasset", vec![2; 5]), Some(vec![2; 5]), "the limit is all runs' together");
        assert_eq!(h.put(10, a, "m/x.uasset", vec![3; 10]), None, "a file written again takes the place of the first");
        assert_eq!(h.put(10, a, "M/X.uasset", vec![4; 11]), Some(vec![4; 11]));
        assert!(h.runs[a].is_empty(), "nor does an older copy hide the one on disk");
        assert_eq!(h.bytes, 0);
        assert!(h.put(10, a, "one", vec![1; 2]).is_none());
        assert!(h.put(10, a, "two", vec![2; 5]).is_none());
        assert!(h.put(10, b, "one", vec![3; 3]).is_none());
        assert_eq!(h.bytes, 10);
        assert_eq!(h.take(a).len(), 2);
        assert_eq!(h.bytes, 3);
        h.remove(b, "ONE");
        h.remove(b, "one");
        assert_eq!(h.bytes, 0);
        let ended = tempfile::tempdir().unwrap();
        let gone = ended.path().join("native");
        assert!(h.put(10, &gone, "old", vec![3; 6]).is_none());
        drop(ended);
        h.remove_ended();
        assert_eq!(h.bytes, 0);

        let dir = tempfile::tempdir().unwrap();
        let native = dir.path().join("native");
        hand(&native, "M/X.uasset", vec![5; 7]).unwrap();
        assert!(!native.exists(), "no file for what fits");
        std::fs::create_dir_all(native.join("M")).unwrap();
        std::fs::write(native.join("M/Y.uasset"), [6; 3]).unwrap();
        let rels = ["M\\X.uasset".to_string(), "M/Y.uasset".into()];
        assert_eq!(finished(&native, &rels, 12), Ok((vec![("M/X.uasset".into(), vec![5; 7]), ("M/Y.uasset".into(), vec![6; 3])], 2)));
        assert!(finished(&native, &rels, 12).is_err(), "handed over once");
        hand(&native, "M/X.uasset", vec![5; 7]).unwrap();
        assert!(finished(&native, &rels, 9).is_err(), "more than the pack has room for");
        assert!(!handed().runs.contains_key(&native), "a refused pack keeps nothing");
        hand(&native, "M/X.uasset", vec![5; 7]).unwrap();
        unhand_ended();
        assert!(handed().runs.contains_key(&native), "its run goes on");
        drop(dir);
        unhand_ended();
        assert!(!handed().runs.contains_key(&native), "nor does a run that is over");
    }

    #[test]
    fn a_container_past_the_most_is_refused_by_its_table_before_a_chunk_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let utoc = dir.path().join("m.utoc");
        let chunks: Vec<Chunk> = (0..5).map(|i| Chunk { id: chunk_id(i, 5), path: Some(format!("A/{i}.bin")), data: vec![1; 8], store: None }).collect();
        write(&utoc, &chunks, &|_| None).unwrap();
        assert_eq!(mix(Some(&utoc), vec![], &[]).unwrap().len(), 5);
        let mut toc = std::fs::read(&utoc).unwrap();
        let word = |at: usize| u32::from_le_bytes(toc[at..at + 4].try_into().unwrap()) as usize;
        let (ids, n) = (word(20), word(24));
        for i in 0..n {
            let len = ids + n * 12 + i * 10 + 5;
            toc[len..len + 5].copy_from_slice(&(500u64 << 20).to_be_bytes()[3..]);
        }
        std::fs::write(&utoc, toc).unwrap();
        assert_eq!(mix(Some(&utoc), vec![], &[]).unwrap_err(), "more than can be held in memory at once");
    }

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn blake3_matches_the_reference_vectors() {
        // the official test vectors' input: bytes 0..250 repeating
        let input: Vec<u8> = (0..5121usize).map(|i| (i % 251) as u8).collect();
        assert_eq!(hex(&blake3(&[])), "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262");
        assert_eq!(hex(&blake3(&input[..1])), "2d3adedff11b61f14c886e35afa036736dcd87a74d27b5c1510225d0f592e213");
        assert_eq!(hex(&blake3(&input[..1024])), "42214739f095a406f3fc83deb889744ac00df831c10daa55189b5d121c855af7");
        assert_eq!(hex(&blake3(&input[..1025])), "d00278ae47eb27b34faecf67b4fe263f82d5412916c1ffd97c8cb7fb814b8444");
    }

    #[test]
    fn only_the_blocks_of_a_squeezed_container_change() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("a.utoc"), dir.path().join("b.utoc"));
        let noise: Vec<u8> = (0..BLOCK + 9).map(|i| (i * 7 % 251) as u8).collect();
        let chunk = |n: u8, data| Chunk { id: chunk_id(u64::from(n), 5), path: Some(format!("A/{n}.bin")), data, store: None };
        let chunks = [chunk(1, vec![4; BLOCK + 100]), chunk(2, noise), chunk(3, Vec::new()), chunk(4, vec![9; 50])];
        write(&from, &chunks, &|_| None).unwrap();
        // a run of one byte packs to its length and that byte
        let pack = |b: &[u8]| b.iter().all(|x| *x == b[0]).then(|| [&(b.len() as u32).to_le_bytes()[..], &b[..1]].concat());
        let unpack = |b: &[u8], out: &mut [u8]| { out.fill(b[4]); Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize) };
        squeeze(&from, &to, &pack, &unpack).unwrap();
        let (a, b) = (std::fs::read(&from).unwrap(), std::fs::read(&to).unwrap());
        let blocks = 144 + chunks.len() * 22;
        assert_eq!(a[144..blocks], b[144..blocks], "ids, places, and lengths");
        assert_eq!(a[blocks + 5 * 12..], b[blocks + 5 * 12 + 32..], "the file list and the hashes");
        assert_eq!((b[36], b[80]), (1, 9), "one method, compressed and indexed");
        assert_eq!(std::fs::metadata(to.with_extension("ucas")).unwrap().len() as usize, 5 + 5 + BLOCK + 9 + 5);
        assert!(squeeze(&from, &to, &pack, &|_, out| Some(out.len())).unwrap_err().contains("read back"), "a block that unpacks to something else");
        assert!(!to.exists() && !to.with_extension("ucas").exists(), "no copy that failed its check stays");
        let mut cut = a.clone();
        cut[20..24].copy_from_slice(&40u32.to_le_bytes());
        std::fs::write(&from, cut).unwrap();
        assert!(squeeze(&from, &to, &pack, &unpack).unwrap_err().contains("another shape"));
        std::fs::write(&from, &a).unwrap();
        // again over a container that has the method: its packed blocks stay
        let again = dir.path().join("c.utoc");
        squeeze(&from, &to, &pack, &unpack).unwrap();
        squeeze(&to, &again, &|_| None, &unpack).unwrap();
        assert_eq!((std::fs::read(&to).unwrap(), std::fs::read(to.with_extension("ucas")).unwrap()), (std::fs::read(&again).unwrap(), std::fs::read(again.with_extension("ucas")).unwrap()));
        let mut huge = a.clone();
        huge[blocks + 5..blocks + 8].fill(255);
        std::fs::write(&from, huge).unwrap();
        assert!(squeeze(&from, &to, &pack, &unpack).unwrap_err().contains("larger than"), "refused before it is read");
        let mut locked = a;
        locked[80] |= 2;
        std::fs::write(&from, locked).unwrap();
        assert!(squeeze(&from, &to, &pack, &unpack).unwrap_err().contains("encrypted"));
    }

    #[test]
    fn blocks_are_worked_on_by_their_size_not_their_number() {
        let sizes = |all: &[usize]| batches(all, 10, |n| *n).into_iter().map(<[usize]>::to_vec).collect::<Vec<_>>();
        assert_eq!(sizes(&[4, 6, 1, 30, 2, 2]), [vec![4, 6], vec![1], vec![30], vec![2, 2]]);
        assert!(sizes(&[]).is_empty());
    }

    #[test]
    fn a_stored_block_is_kept_only_when_it_unpacks_to_the_same_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("a.utoc"), dir.path().join("b.utoc"));
        // a run of one byte packs to a mark, its length, and that byte
        let pack = |mark: u8| move |b: &[u8]| b.iter().all(|x| *x == b[0]).then(|| [&[mark][..], &(b.len() as u32).to_le_bytes(), &b[..1]].concat());
        let unpack = |b: &[u8], out: &mut [u8]| { out.fill(b[5]); Some(u32::from_le_bytes([b[1], b[2], b[3], b[4]]) as usize) };
        let chunk = |n: u8, data| Chunk { id: chunk_id(u64::from(n), 5), path: Some(format!("A/{n}.bin")), data, store: None };
        let two = |second: u8| [vec![4; BLOCK], vec![second; 100]].concat();
        let noise: Vec<u8> = (0..300).map(|i| (i * 7 % 251) as u8).collect();
        let was = [chunk(1, two(5)), chunk(2, two(5)), chunk(3, vec![8; 90]), chunk(4, noise.clone())];
        let now = [chunk(9, vec![1; 60]), chunk(1, two(5)), chunk(2, two(6)), chunk(3, vec![8; 91]), chunk(4, noise)];
        write_as(&from, 1, &was, &pack(1)).unwrap();
        let mut room = std::fs::metadata(from.with_extension("ucas")).unwrap().len() as usize;
        let few = Stored::open(&from, &now[..1], &SavedBlocks::default(), &mut room).unwrap();
        assert!(matches!(few.ucas, StoredData::File(_)));
        let loaded = Stored::open(&from, &now, &SavedBlocks::default(), &mut room).unwrap();
        assert_eq!(room, 0);
        let disk = Stored::open(&from, &now, &SavedBlocks::default(), &mut room).unwrap();
        let first = |s: &Stored| s.block(&was[0].id, was[0].data.len(), 0, &was[0].data[..BLOCK], &unpack).map(|b| (matches!(b, Cow::Borrowed(_)), b.into_owned()));
        let (borrowed, a) = first(&loaded).unwrap();
        let (disk_borrowed, b) = first(&disk).unwrap();
        assert!(borrowed && !disk_borrowed && a == b);
        let mut broken = [0u8; 12];
        broken[..5].fill(255);
        assert!(loaded.ucas.get(&broken).is_none());
        drop((few, loaded, disk));
        // each block's mark, 0 for one stored as it is
        let marks = |from: &Path| {
            write_from(&to, 2, &now, &[from], &SavedBlocks::default(), &pack(2), &unpack).unwrap();
            let (b, cas) = (Blocks::open(&to).unwrap(), std::fs::read(to.with_extension("ucas")).unwrap());
            for (was, e) in now.iter().flat_map(|c| c.data.chunks(BLOCK)).zip(b.toc[b.at..b.end].chunks_exact(12)) {
                let mut raw = vec![0; place(e).2];
                let (at, len, _) = place(e);
                let stored = &cas[at as usize..][..len];
                if e[11] == 0 { raw.copy_from_slice(stored) } else { assert_eq!(unpack(stored, &mut raw), Some(raw.len())); }
                assert!(raw == was);
            }
            b.toc[b.at..b.end].chunks_exact(12).map(|e| if e[11] == 0 { 0 } else { cas[place(e).0 as usize] }).collect::<Vec<_>>()
        };
        // new, the same twice, the same and a changed one, one of another length, one no packing helps
        assert_eq!(marks(&from), [2, 1, 1, 1, 2, 2, 0]);
        let again = [2, 2, 2, 2, 2, 2, 0];
        assert_eq!(marks(&dir.path().join("none.utoc")), again);
        let toc = std::fs::read(&from).unwrap();
        for (at, v) in [(80, toc[80] | 2), (46, 1), (52, 2), (16, 9)] {
            let mut other = toc.clone();
            other[at] = v;
            std::fs::write(&from, other).unwrap();
            assert_eq!(marks(&from), again, "encrypted, blocks of another size, in parts, or another version: byte {at}");
        }
        let mut shifted = toc;
        shifted[144 + 4 * 12 + 4] = 1;
        std::fs::write(&from, shifted).unwrap();
        assert_eq!(marks(&from), [2, 2, 2, 1, 2, 2, 0], "a chunk that starts inside a block");
    }

    /// REPAKXTRA_PACKED lists .utoc files split by `|`: each written again with every block compressed and with its own blocks kept, every chunk compared.
    #[test]
    #[ignore = "needs mods"]
    fn a_mod_with_its_blocks_kept_holds_what_one_packed_again_does() {
        use crate::xtra_iostore_read::{oodle, oodle_compress};
        let Ok(list) = std::env::var("REPAKXTRA_PACKED") else { return };
        assert!(oodle_compress(&[0; 4096]).is_some());
        for mod_ in list.split('|').map(Path::new) {
            let dir = tempfile::tempdir().unwrap();
            let [again, kept] = ["again.utoc", "kept.utoc"].map(|n| dir.path().join(n));
            let chunks = read(mod_).unwrap();
            let at = std::time::Instant::now();
            write_as(&again, 7, &chunks, &oodle_compress).unwrap();
            let first = at.elapsed();
            write_from(&kept, 7, &chunks, &[mod_], &SavedBlocks::default(), &oodle_compress, &oodle).unwrap();
            let second = at.elapsed() - first;
            verify(&kept, &chunks).unwrap();
            assert!(read(&again).unwrap() == read(&kept).unwrap(), "{}", mod_.display());
            let size = |p: &Path| std::fs::metadata(p.with_extension("ucas")).unwrap().len();
            eprintln!("{}: {} chunks, all packed {first:?} {} bytes, kept {second:?} {} bytes, the mod's {}", mod_.display(), chunks.len(), size(&again), size(&kept), size(mod_));
        }
    }

    /// REPAKXTRA_PLAIN lists .utoc files split by `|`: each stored without compression, then recompressed by today's route and here in turns, every chunk compared.
    #[test]
    #[ignore = "needs mods and the tool"]
    fn a_squeezed_mod_holds_what_the_tools_does() {
        use crate::xtra_iostore_read::{oodle, oodle_compress};
        let Ok(list) = std::env::var("REPAKXTRA_PLAIN") else { return };
        assert!(oodle_compress(&[0; 4096]).is_some());
        let unpack = crate::xtra_container::oodle().unwrap();
        for mod_ in list.split('|').map(Path::new) {
            let dir = tempfile::tempdir().unwrap();
            let (raw, to) = (dir.path().join("raw_9999999_P.utoc"), dir.path().join("to_9999999_P.utoc"));
            crate::xtra_container::store_raw(mod_, &raw, None, &unpack);
            let chunks = |p: &Path| crate::xtra_container::plain_chunks(p, &unpack).unwrap();
            let size = |p: &Path| std::fs::metadata(p.with_extension("ucas")).unwrap().len();
            let mut took = [Vec::new(), Vec::new()];
            for turn in 0..12 {
                let t = std::time::Instant::now();
                if turn % 2 == 0 {
                    std::fs::copy(&raw, &to).unwrap();
                    std::fs::copy(raw.with_extension("ucas"), to.with_extension("ucas")).unwrap();
                    uasset_toolkit::recompress_iostore(to.to_str().unwrap()).unwrap();
                    crate::xtra_container::same_chunks(&raw, &to, crate::install_mod::AES_KEY_HEX, &unpack).unwrap();
                } else {
                    squeeze(&raw, &to, &oodle_compress, &oodle).unwrap();
                }
                took[turn % 2].push(t.elapsed().as_secs_f64() * 1e3);
                if turn < 2 {
                    assert!(chunks(&to) == chunks(&raw), "{}", mod_.display());
                    eprintln!("{}: {} chunks, {} bytes, {} {}", mod_.display(), chunks(&raw).len(), size(&raw), ["today", "ours"][turn], size(&to));
                }
            }
            for (side, mut t) in ["today", "ours"].iter().zip(took) {
                t.sort_by(f64::total_cmp);
                eprintln!("  {side}: median {:.1} ms, {:.1} to {:.1}", (t[2] + t[3]) / 2.0, t[0], t[5]);
            }
        }
    }

    #[test]
    fn a_store_entry_lists_every_imported_package_in_the_batchs_order() {
        let mut p = sample();
        p.imported.names = ["/Game/A", "/Game/B", "/Game/C"].iter().map(|t| crate::xtra_zen::Name { text: (*t).into(), hash: 0 }).collect();
        p.imported_numbers = vec![0, 0, 3];
        let s = store_of(&p).unwrap();
        assert_eq!(s.imported, [package_id("/Game/A"), package_id("/Game/B"), package_id("/Game/C_2")]);
        assert_eq!(package_id("/Game/A"), package_id("/game/a"), "ASCII case is one id");
        let header = header_bytes(7, &[(1, &s)]);
        let back = read_header(&header).unwrap();
        assert_eq!(back, [(1, s.clone())]);
        assert_eq!(store_matches(&p, &s), Ok(()));
        let mut swapped = s.imported.clone();
        swapped.swap(0, 1);
        for wrong in [swapped, s.imported[..2].to_vec(), [s.imported.clone(), vec![9]].concat()] {
            assert!(store_matches(&p, &Store { imported: wrong, shader_maps: vec![] }).is_err());
        }
        p.imported_numbers.pop();
        assert!(store_of(&p).is_err(), "a number missing for a name");
    }

    #[test]
    fn a_path_the_directory_index_cannot_spell_declines() {
        let one = |p: &str| mix(None, vec![], &[(p.to_string(), vec![])]).err().unwrap_or_default();
        assert_eq!(one("Marvel/Content/Ünï/MI_A.uasset"), "a path that is not ASCII");
        assert_eq!(one("MI_A.uasset"), "a file at the mount root");
        for p in ["/Marvel/Content/MI_A.uasset", "Marvel/Content/", "Marvel//MI_A.uasset", "Marvel\\Content/MI_A.uasset", "Marvel/Con\ttent/MI_A.uasset", "Marvel/\0/MI_A.uasset"] {
            assert_eq!(one(p), "a path the directory index cannot spell", "{p:?}");
        }
        let two = mix(None, vec![], &[("Marvel/A/MI_A.uasset".into(), vec![]), ("marvel/a/mi_a.uasset".into(), vec![])]).unwrap_err();
        assert_eq!(two, "two files at one path");
    }

    #[test]
    fn mix_declines_what_one_container_cannot_hold() {
        let pkg = sample().write().unwrap();
        let one = |p: &str| (p.to_string(), pkg.clone());
        assert_eq!(mix(None, vec![], &[one("Marvel/Content/M/MI_A.uexp")]).unwrap_err(), "a package path");
        assert_eq!(mix(None, vec![], &[one("Marvel/Content/M/MI_A.uasset"), one("Marvel/Content/N/MI_A.uasset")]).unwrap_err(), "a package the tool also packed");
        assert_eq!(mix(None, vec![], &[one("Marvel/Content/M/MI_A.uasset")]).unwrap().len(), 1);
        let dir = std::env::temp_dir().join(format!("rx-mix-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let utoc = dir.join("packed.utoc");
        write(&utoc, &[Chunk { id: chunk_id(3, SHADER_LIBRARY), path: Some("Marvel/Content/S/Lib.ushaderbytecode".into()), data: vec![1; 8], store: None }], &|_| None).unwrap();
        let got = mix(Some(&utoc), vec![], &[]);
        assert_eq!(got.unwrap_err(), "a shader library");
        write(&utoc, &[Chunk { id: chunk_id(4, PACKAGE_DATA), path: Some("Marvel/Content/M/MI_B.uasset".into()), data: pkg.clone(), store: Some(Store { imported: vec![], shader_maps: vec![[1; 20]] }) }], &|_| None).unwrap();
        let got = mix(Some(&utoc), vec![], &[]);
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(got.unwrap_err(), "a package with shader maps");
    }

    #[test]
    fn a_kept_package_brings_its_bulk_data_and_no_other_package() {
        let dir = std::env::temp_dir().join(format!("rx-kept-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let utoc = dir.join("mod.utoc");
        let entry = |i| Some(Store { imported: vec![i], shader_maps: vec![] });
        let bulk = |i, kind, path: Option<&str>| Chunk { id: chunk_id(i, kind), path: path.map(Into::into), data: vec![kind; 40], store: None };
        let package = |i, path: &str| Chunk { store: entry(i), ..bulk(i, PACKAGE_DATA, Some(path)) };
        let (a, b) = ("Marvel/Plugins/P/Content/M/T_A.uasset", "Marvel/Content/M/T_B.uasset");
        let own = vec![package(5, a), bulk(5, 2, Some("Marvel/Plugins/P/Content/M/T_A.ubulk")), bulk(5, 3, None)];
        let by_mount = [package(5, "P/M/T_A.uasset"), bulk(5, 2, Some("P/M/T_A.ubulk")), bulk(5, 3, None)];
        write(&utoc, &[by_mount.to_vec(), vec![package(6, b), bulk(6, 2, Some("Marvel/Content/M/T_B.ubulk"))]].concat(), &|_| None).unwrap();
        let got = kept(&utoc, &[a.into()], MOST_HELD);
        let absent = kept(&utoc, &["Marvel/Content/M/T_C.uasset".into()], MOST_HELD);
        let twice = kept(&utoc, &[a.into(), a.into()], MOST_HELD);
        let no_package = kept(&utoc, &["Marvel/Plugins/P/Content/M/T_A.ubulk".into()], MOST_HELD);
        let packed = mix(Some(&utoc), own.clone(), &[]);
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(got.unwrap().0, own);
        assert_eq!(absent.unwrap_err(), "a package the mod does not hold");
        assert_eq!(twice.unwrap_err(), "a package the mod does not hold");
        assert_eq!(no_package.unwrap_err(), "a path of no package");
        assert_eq!(packed.unwrap_err(), "a package the tool also packed");
        assert_eq!(mix(None, own.clone(), &[]).unwrap(), own);
    }

    #[test]
    fn a_native_update_keeps_companion_sounds_without_rebuilding_the_packages() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let source = root.join("mod.utoc");
        let rel = "Marvel/Content/Effects/T_A.uasset";
        let chunk = Chunk { id: chunk_id(5, PACKAGE_DATA), path: Some(rel.into()), data: vec![7; 40], store: Some(Store::default()) };
        write(&source, std::slice::from_ref(&chunk), &|_| None).unwrap();
        let input = root.join("input");
        let bank = "Marvel/Content/WwiseAudio/One.bnk";
        let sound = "Marvel/Content/WwiseAudio/Two.wem";
        let files = [(bank, vec![1; 701]), (sound, vec![2; 533])];
        std::fs::create_dir_all(input.join("Marvel/Content/WwiseAudio")).unwrap();
        for (name, bytes) in &files { std::fs::write(input.join(name), bytes).unwrap(); }
        let entries = files.iter().map(|(name, b)| Ok((name.to_string(), b.as_slice().into())))
            .chain(["ChunkNames", "PATCHED_FILES"].map(|name| Ok((name.into(), vec![0].into()))));
        crate::xtra_pak_write::save(&source.with_extension("pak"), MOUNT, 0, entries).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let pack = |base: &str, allowed: &[String]| rt.block_on(pack_native(Path::new(""), "", input.to_str().unwrap(), root.join(base).to_str().unwrap(),
            allowed, root, &[], source.to_str().unwrap(), "update", &[rel.into()], root, &crate::vfx_updater::progress::NoOpProgressSink));
        let all = [rel.into(), "Marvel/Content/Effects/MI_MatchesGame.uasset".into()];
        let packed = PathBuf::from(pack("out", &all).unwrap());
        assert_eq!(read(&packed).unwrap(), [chunk]);
        let key = crate::xtra_iostore_read::aes_key();
        let pak = packed.with_extension("pak");
        assert_eq!(crate::xtra_pak_index::list(&pak, &key).unwrap().total_files, 2);
        for (name, bytes) in files { assert_eq!(crate::xtra_pak_index::file(&pak, &key, name), Some(bytes)); }
        std::fs::write(input.join(bank), [3; 701]).unwrap();
        assert_eq!(pack("changed", &all[..1]).unwrap_err(), "companion sound changed");
        std::fs::write(input.join(bank), [1; 701]).unwrap();
        std::fs::write(input.join("left.uexp"), b"not a sound").unwrap();
        assert_eq!(pack("mixed", &all).unwrap_err(), "files other than sounds left for the tool");
        assert!(["pak", "utoc", "ucas"].iter().all(|ext| !root.join("mixed").with_extension(ext).exists()));
        std::fs::write(input.join("unexpected.UMAP"), b"map").unwrap();
        assert_eq!(pack("unexpected", &all[..1]).unwrap_err(), "unexpected staged package");
    }

    #[test]
    fn store_entries_that_share_one_list_are_refused() {
        let header = |shared: bool| {
            let (stores, each) = (8u32, 20u32);
            let lists = if shared { 1 } else { stores };
            let words = |all: &[u32]| all.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>();
            let views = (0..stores).flat_map(|i| [each, (stores - i) * 16 + if shared { 0 } else { i * each * 8 }, 0, 0]).collect::<Vec<u32>>();
            let buf = [words(&views), vec![7; (lists * each * 8) as usize]].concat();
            [words(&[HEADER_MAGIC, HEADER_VERSION, 0, 0, stores]), vec![1; stores as usize * 8], words(&[buf.len() as u32]), buf, vec![0; 20]].concat()
        };
        assert_eq!(read_header(&header(false)).unwrap().len(), 8);
        assert!(read_header(&header(true)).is_err_and(|e| e.contains("more than the container header holds")));
    }

    #[test]
    fn a_retained_chunk_keeps_the_blocks_it_read_and_the_pack_is_still_verified() {
        let dir = tempfile::tempdir().unwrap();
        let (source, output) = (dir.path().join("a.utoc"), dir.path().join("b.utoc"));
        let rel = "Marvel/Content/M/T_A.uasset";
        let id = chunk_id(5, PACKAGE_DATA);
        let data = [vec![9; BLOCK], vec![4; 4096]].concat();
        let chunk = Chunk { id, path: Some(rel.into()), data, store: Some(Store::default()) };
        write_as(&source, 7, std::slice::from_ref(&chunk), &oodle_compress).unwrap();
        let (mut chunks, saved) = kept(&source, &[rel.into()], MOST_HELD).unwrap();
        assert_eq!(chunks, [chunk]);
        assert!(saved.bytes > 0 && saved.bytes <= HELD);
        assert!(saved.get(&id, BLOCK, 0).is_none());
        assert!(saved.get(&chunk_id(6, PACKAGE_DATA), BLOCK + 4096, 0).is_none());
        write_from(&output, 7, &chunks, &[], &saved, &|_| panic!("recompressed"), &|_, _| panic!("decoded twice")).unwrap();
        for ext in ["utoc", "ucas"] {
            assert_eq!(std::fs::read(source.with_extension(ext)).unwrap(), std::fs::read(output.with_extension(ext)).unwrap());
        }
        verify(&output, &chunks).unwrap();
        chunks[0].data[0] ^= 1;
        assert!(verify(&output, &chunks).is_err());
    }

    #[test]
    fn oodle_takes_one_block_at_most() {
        assert!(crate::xtra_iostore_read::oodle_compress(&[7; 4096]).is_some_and(|b| b.capacity() < 4096), "a block keeps its whole buffer");
        assert_eq!(crate::xtra_iostore_read::oodle_compress(&[]), None);
        assert_eq!(crate::xtra_iostore_read::oodle_compress(&vec![0; 0x20001]), None);
    }

    /// Packed blocks are stored as compress gave them and named Oodle, a block it cannot shrink stays as it was.
    #[test]
    fn a_compressed_container_lists_each_block_as_packed() {
        let dir = std::env::temp_dir().join(format!("rx-cz-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let utoc = dir.join("packed.utoc");
        let chunks = vec![
            Chunk { id: chunk_id(1, 2), path: Some("Marvel/Content/A/B.ubulk".into()), data: vec![7; 300_000], store: None },
            Chunk { id: chunk_id(1, 3), path: Some("Marvel/Content/A/B.uptnl".into()), data: vec![1, 2, 3], store: None },
        ];
        write(&utoc, &chunks, &|_| Some(vec![0xEE; 4])).unwrap();
        let (toc, cas) = (std::fs::read(&utoc).unwrap(), std::fs::read(utoc.with_extension("ucas")).unwrap());
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(toc[80], 9, "indexed and compressed");
        let table = &toc[144 + 2 * 22..];
        let methods: Vec<(u8, u32)> = table.chunks(12).take(4).map(|e| (e[11], u32::from_le_bytes([e[5], e[6], e[7], 0]))).collect();
        assert_eq!(methods, [(1, 4), (1, 4), (1, 4), (0, 3)]);
        assert_eq!(&table[48..53], b"Oodle");
        assert_eq!(cas, [vec![0xEE; 12], vec![1, 2, 3]].concat());
    }

    #[test]
    fn the_empty_companion_pak_has_the_tools_size_and_layout() {
        let pak = empty_pak(&[7; 32]);
        assert_eq!(pak.len(), 416);
        assert_eq!(&pak[pak.len() - 221 + 17..pak.len() - 221 + 21], &0x5A6F_12E1u32.to_le_bytes());
        assert_eq!(pak[..160], empty_pak(&[7; 32])[..160], "the same key writes the same pak");
    }

    /// A container written from chunks reads back as them: paths, bytes, and store entries.
    #[test]
    fn a_written_container_reads_back_as_written() {
        let dir = std::env::temp_dir().join(format!("rx-cw-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let utoc = dir.join("packed.utoc");
        let big: Vec<u8> = (0..300_000u32).map(|i| (i % 7) as u8).collect();
        let chunks = vec![
            Chunk { id: chunk_id(1, PACKAGE_DATA), path: Some("Marvel/Content/A/B.uasset".into()), data: big, store: Some(Store { imported: vec![5, 6], shader_maps: vec![] }) },
            Chunk { id: chunk_id(1, 2), path: Some("Marvel/Content/A/B.ubulk".into()), data: vec![1, 2, 3], store: None },
            Chunk { id: chunk_id(2, PACKAGE_DATA), path: Some("Marvel/Content/C/D.uasset".into()), data: vec![9; 10], store: Some(Store::default()) },
        ];
        // a stand-in for Oodle: any smaller stream marks the block packed, and the reader is not asked to unpack it here
        write(&utoc, &chunks, &|_| None).unwrap();
        verify(&utoc, &chunks).unwrap();
        let toc = std::fs::read(&utoc).unwrap();
        assert_eq!(toc[80], 8, "indexed, not compressed");
        // the ids UAssetTool's own packs carry, and one given
        assert_eq!((named_id("packed"), id_of(&utoc), named_id("checked")), (13022644084525239215, Ok(13022644084525239215), 12621742115516305410));
        write_as(&utoc, 77, &chunks, &|_| None).unwrap();
        verify(&utoc, &chunks).unwrap();
        let c = Container::open(&utoc, &crate::xtra_iostore_read::aes_key()).unwrap();
        assert_eq!((id_of(&utoc), c.chunk_id(3)), (Ok(77), Some(chunk_id(77, CONTAINER_HEADER))), "its table and its header chunk");
        drop(c);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn each_mods_update_has_an_id_of_its_own() {
        // three mods the tool packed: one id between them
        let packed = named_id("packed");
        let first = update_id(packed, "true false m/a/Sue_9999999_P.utoc");
        let all = [
            packed,
            first,
            update_id(packed, "true false m/b/Sue_9999999_P.utoc"),      // the same name in another folder
            update_id(packed, "true false m/a/Sue_BROKEN_9999999_P.utoc"),
            update_id(packed, "false false m/a/Sue_9999999_P.utoc"),     // from the same original, under an _UPDATED name
            update_id(first, "true false m/a/Sue_9999999_P.utoc"),       // an update of the update
        ];
        assert_eq!(all.iter().collect::<std::collections::HashSet<_>>().len(), all.len());
        assert_eq!(update_id(packed, "true false M/A/sue_9999999_p.utoc"), first, "made again it is the same");
        // two of them under one path, one after the other
        let dir = tempfile::tempdir().unwrap();
        let toc = dir.path().join("Sue_9999999_P.utoc");
        let made = |byte| { write_as(&toc, packed, &[Chunk { id: chunk_id(1, 2), path: None, data: vec![byte; 9], store: None }], &|_| None).unwrap(); (id_of(&toc), source_id(&toc)) };
        let (one, two) = (made(1), made(2));
        assert!(one.0 == two.0 && one.1 != two.1 && one == made(1));
    }

    /// R5-3 gate: each kept tool container written again from what it holds gives the same bytes, Oodle included.
    #[cfg(windows)]
    #[test]
    #[ignore = "needs RX_FIXTURES (kept runs with stage\\packed.utoc)"]
    fn tool_containers_write_again_byte_for_byte() {
        let pack = |b: &[u8]| crate::xtra_iostore_read::oodle_compress(b);
        let out = std::env::temp_dir().join(format!("rx-cw-gate-{}", std::process::id()));
        std::fs::create_dir_all(&out).unwrap();
        let (mut same, mut total, mut stores, mut shaders) = (0, 0, 0, 0);
        for root in std::env::var("RX_FIXTURES").unwrap().split(';') {
            for m in std::fs::read_dir(root).unwrap().flatten().map(|e| e.path()) {
                let src = m.join("stage").join("packed.utoc");
                if !src.exists() { continue }
                total += 1;
                let chunks = read(&src).unwrap();
                // the tool's store entry of each package is the one store_of gives
                for c in chunks.iter().filter(|c| c.store.is_some()) {
                    let p = Package::read(&c.data).unwrap_or_else(|e| panic!("{}: {e}", c.path.as_deref().unwrap_or_default()));
                    assert_eq!(c.store.as_ref().unwrap().imported, store_of(&p).unwrap().imported, "{}", c.path.as_deref().unwrap_or_default());
                    stores += 1;
                    shaders += c.store.as_ref().unwrap().shader_maps.len();
                }
                let to = out.join("packed.utoc");
                write(&to, &chunks, &pack).unwrap();
                verify(&to, &chunks).unwrap();
                let pak = m.join("stage").join("packed.pak");
                let raw_free = std::fs::metadata(&pak).is_ok_and(|x| x.len() == 416);
                if raw_free {
                    assert_eq!(std::fs::read(&pak).unwrap(), empty_pak(&crate::xtra_iostore_read::aes_key()), "{} companion", m.display());
                }
                let eq = |e: &str| std::fs::read(src.with_extension(e)).unwrap() == std::fs::read(to.with_extension(e)).unwrap();
                if eq("utoc") && eq("ucas") { same += 1 } else { eprintln!("{}: utoc {} ucas {}", m.display(), eq("utoc"), eq("ucas")) }
            }
        }
        std::fs::remove_dir_all(&out).ok();
        eprintln!("{same} of {total} containers written again byte for byte, {stores} store entries equal to their imported batches, {shaders} shader map hashes");
        assert!(total > 0 && same == total);
    }

    /// The game's store entries that carry shader map hashes, by their first export's class: a native package of such a class would drop them.
    #[test]
    #[ignore = "reads the game's containers (RX_PAKS)"]
    fn game_store_entries_with_shader_maps() {
        let paks = std::path::PathBuf::from(std::env::var("RX_PAKS").expect("RX_PAKS"));
        let key = crate::xtra_iostore_read::aes_key();
        let scripts = crate::xtra_native_route::classes(&paks, &key).unwrap();
        let stock = crate::xtra_iostore_read::Index::stock(&paks, &key).unwrap();
        let (mut entries, mut by_class) = (0usize, std::collections::BTreeMap::<String, (usize, usize)>::new());
        for c in stock.containers() {
            let Some(h) = (0u32..).map_while(|i| c.chunk_id(i).map(|id| (i, id))).find(|(_, id)| id[11] == CONTAINER_HEADER) else { continue };
            let b = c.read_entry(h.0, &key).unwrap();
            for (id, s) in header_stores(&b).unwrap().0 {
                entries += 1;
                if s.shader_maps.is_empty() { continue }
                let class = c.read_chunk(&chunk_id(id, PACKAGE_DATA), &key).and_then(|d| Package::read(&d).ok())
                    .and_then(|p| p.exports.first().and_then(|e| scripts.get(&e.class)).map(|x| x.0.clone())).unwrap_or_else(|| "unread".into());
                let k = by_class.entry(class).or_default();
                k.0 += 1;
                k.1 += s.shader_maps.len() % 2;
            }
        }
        eprintln!("{entries} game store entries, those with shader maps by class (entries, odd counts): {by_class:#?}");
        assert!(entries > 10_000);
    }

    /// Why each name on one side only is there. Err: a name no known habit of the tool explains.
    fn one_sided(native: &std::collections::BTreeSet<String>, tool: &std::collections::BTreeSet<String>) -> Result<Vec<(&'static str, String)>, String> {
        // the tool holds a numbered name whole (M_x_300) where the game splits it (M_x and a number)
        let numbered = |whole: &str, base: &str| whole.strip_prefix(base).and_then(|n| n.strip_prefix('_')).is_some_and(|n| n.parse::<u32>().is_ok());
        let theirs = tool.difference(native).map(|n| {
            let why = if n == "Export" { "tool only, Export" }
                else if native.iter().any(|b| numbered(n, b)) { "tool only, a numbered name whole" }
                else if native.iter().any(|b| numbered(b, n)) { "tool only, the unused base of a numbered name" }
                else { return Err(format!("only the tool's: {n:?}")) };
            Ok((why, n.clone()))
        });
        let ours = native.difference(tool).map(|b| if tool.iter().any(|n| numbered(n, b)) { Ok(("native only, the base of a name the tool holds whole", b.clone())) } else { Err(format!("only the native one's: {b:?}")) });
        theirs.chain(ours).collect()
    }

    /// A skin copy made by the tool holds every new name of the copy, needed or not. Drops from `tool` those `native` lacks and `said`, the tool's package without its name list, says nowhere, whole or before a number.
    fn drop_unsaid(native: &std::collections::BTreeSet<String>, tool: &mut std::collections::BTreeSet<String>, said: &serde_json::Value) -> usize {
        fn texts<'a>(v: &'a serde_json::Value, out: &mut std::collections::HashSet<&'a str>) {
            match v {
                serde_json::Value::String(s) => {
                    out.insert(s);
                    if let Some((base, _)) = s.rsplit_once('_').filter(|(_, n)| n.parse::<u32>().is_ok()) { out.insert(base); }
                }
                serde_json::Value::Array(l) => l.iter().for_each(|v| texts(v, out)),
                serde_json::Value::Object(o) => o.iter().for_each(|(k, v)| { out.insert(k); texts(v, out) }),
                _ => {}
            }
        }
        let mut all = Default::default();
        texts(said, &mut all);
        let before = tool.len();
        tool.retain(|n| native.contains(n) || all.contains(n.as_str()));
        before - tool.len()
    }

    #[test]
    fn a_name_is_dropped_only_when_the_package_never_says_it() {
        let set = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<std::collections::BTreeSet<_>>();
        let said = serde_json::json!({ "Imports": [{ "ObjectName": "MI_a" }, { "ObjectName": "MI_b_7" }], "Exports": [{ "Data": { "Key": ["Deep"] } }] });
        let mut tool = set(&["Both", "MI_a", "MI_b", "Deep", "Key", "Spare"]);
        assert_eq!(drop_unsaid(&set(&["Both"]), &mut tool, &said), 1);
        assert_eq!(tool, set(&["Both", "MI_a", "MI_b", "Deep", "Key"]));
    }

    /// UAssetTool can write one dependency again, which orders nothing more. Leaves the list as `ours` where such repeats are all it has more, and counts those lists.
    fn listed_once(ours: &serde_json::Value, theirs: &mut serde_json::Value) -> usize {
        let mut n = 0;
        let (Some(a), Some(b)) = (ours["Exports"].as_array(), theirs["Exports"].as_array_mut()) else { return 0 };
        for (a, b) in a.iter().zip(b) {
            for k in ["SerializationBeforeSerializationDependencies", "CreateBeforeSerializationDependencies", "SerializationBeforeCreateDependencies", "CreateBeforeCreateDependencies"] {
                let (Some(own), Some(l)) = (a[k].as_array(), b.get_mut(k).and_then(|l| l.as_array_mut())) else { continue };
                let mut rest = l.iter();
                if own.len() < l.len() && own.iter().all(|x| rest.any(|y| y == x)) && l.iter().all(|x| own.contains(x)) {
                    l.clone_from(own);
                    n += 1;
                }
            }
        }
        n
    }

    /// The same imports in another order say the same: puts `ours` in the order of `theirs`, every reference to one with it. False when they are in that order already, or are not the same imports.
    fn imports_in_order_of(theirs: &serde_json::Value, ours: &mut serde_json::Value) -> bool {
        use serde_json::Value;
        let whole = |j: &Value| -> Option<Vec<String>> {
            let all = j["Imports"].as_array()?;
            let up = |i: &Value| i["OuterIndex"].as_i64().filter(|o| *o < 0).and_then(|o| all.get(usize::try_from(-o - 1).ok()?));
            Some(all.iter().map(|i| {
                let mut said = i.clone();
                said.as_object_mut().map(|o| o.remove("OuterIndex"));
                format!("{said} in {}", std::iter::successors(up(i), |o| up(o)).take(8).map(|o| o["ObjectName"].to_string()).collect::<Vec<_>>().join(" in "))
            }).collect())
        };
        let (Some(a), Some(b)) = (whole(ours), whole(theirs)) else { return false };
        let to: Vec<Option<usize>> = a.iter().map(|x| b.iter().position(|y| x == y)).collect();
        let used: std::collections::BTreeSet<usize> = to.iter().flatten().copied().collect();
        if a == b || a.len() != b.len() || used.len() != a.len() { return false }
        fn renumber(v: &mut Value, to: &[Option<usize>], refers: bool) {
            match v {
                Value::Object(o) => {
                    let object = o.get("$type").and_then(Value::as_str).is_some_and(|t| t.contains(".ObjectPropertyData,"));
                    o.iter_mut().for_each(|(k, v)| renumber(v, to, k.ends_with("Index") || k.ends_with("Dependencies") || (object && k == "Value")));
                }
                Value::Array(l) => l.iter_mut().for_each(|v| renumber(v, to, refers)),
                Value::Number(n) if refers => if let Some(at) = n.as_i64().filter(|n| *n < 0).and_then(|n| *to.get(usize::try_from(-n - 1).ok()?)?) { *v = (-i64::try_from(at).unwrap() - 1).into() },
                _ => {}
            }
        }
        renumber(ours, &to, false);
        let list = ours["Imports"].as_array_mut().unwrap();
        let mut put = vec![Value::Null; list.len()];
        std::mem::take(list).into_iter().zip(&to).for_each(|(i, at)| put[at.unwrap()] = i);
        *list = put;
        true
    }

    #[test]
    fn imports_in_another_order_are_the_same_only_when_each_reference_follows() {
        let file = |imports: &[(&str, i64)], value: i64, deps: &[i64]| serde_json::json!({
            "Imports": imports.iter().map(|(n, o)| serde_json::json!({ "ObjectName": n, "OuterIndex": o })).collect::<Vec<_>>(),
            "Exports": [{ "ClassIndex": -1, "CreateBeforeSerializationDependencies": deps, "Data": [
                { "$type": "UAssetAPI.PropertyTypes.Objects.ObjectPropertyData, UAssetAPI", "Value": value }, { "$type": "UAssetAPI.PropertyTypes.Objects.IntPropertyData, UAssetAPI", "Value": -2 }] }] });
        let tool = file(&[("C", 0), ("/B", 0), ("B", -2), ("/A", 0), ("A", -4)], -5, &[-3, -5]);
        let check = |mut ours: serde_json::Value| (imports_in_order_of(&tool, &mut ours), ours == tool);
        assert_eq!(check(tool.clone()), (false, true));
        assert_eq!(check(file(&[("C", 0), ("/A", 0), ("A", -2), ("/B", 0), ("B", -4)], -3, &[-5, -3])), (true, true));
        assert_eq!(check(file(&[("C", 0), ("/A", 0), ("A", -2), ("/B", 0), ("B", -4)], -5, &[-5, -3])), (true, false), "the value names the other object");
        assert_eq!(check(file(&[("C", 0), ("/A", 0), ("A", -2), ("/B", 0), ("B", -2)], -3, &[-5, -3])), (false, false), "an object of another package");
    }

    #[test]
    fn only_a_dependency_the_tool_repeats_is_let_through() {
        let file = |l: &[i32]| serde_json::json!({ "Exports": [{ "CreateBeforeCreateDependencies": l }] });
        let after = |a: &[i32], b: &[i32]| { let (a, mut b) = (file(a), file(b)); (listed_once(&a, &mut b), a == b) };
        assert_eq!(after(&[-127, 3], &[-127, 3, -127]), (1, true));
        assert_eq!(after(&[3, -11, -11], &[3, -11, -11, -11]), (1, true));
        assert_eq!(after(&[3, -11], &[-11, 3, 3]), (0, false), "another order");
        assert_eq!(after(&[-127], &[-127, 3]), (0, false));
        assert_eq!(after(&[-127, -127], &[-127]), (0, false), "one only here is not let through");
    }

    #[test]
    fn only_the_tools_known_extra_names_are_let_through() {
        let set = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<std::collections::BTreeSet<_>>();
        let why = |a: &[&str], b: &[&str]| one_sided(&set(a), &set(b)).map(|l| l.len());
        assert_eq!(why(&["M_x", "Color"], &["M_x_300", "Color", "Export"]), Ok(3));
        assert_eq!(why(&["M_13"], &["M_13", "M"]), Ok(1));
        assert!(why(&["Color"], &["Color", "Bloom"]).is_err());
        assert!(why(&["Color", "Bloom"], &["Color", "Export"]).is_err());
        assert!(why(&["M_x"], &["M_x", "M_x_a"]).is_err());
    }

    /// The tool turns a function a Blueprint lists twice into an id the game does not have. Puts the name `ours` holds in each such place, and counts them.
    fn lost_names(ours: &serde_json::Value, theirs: &mut serde_json::Value, names: &mut std::collections::BTreeSet<String>) -> usize {
        let lost = |i: &serde_json::Value| i["ObjectName"].as_str().is_some_and(|n| n.starts_with("__ScriptImport_"));
        let (Some(a), Some(b)) = (ours["Imports"].as_array(), theirs["Imports"].as_array_mut()) else { return 0 };
        if a.len() != b.len() { return 0 }
        let mut n = 0;
        for (a, b) in a.iter().zip(b).filter(|(a, b)| lost(b) && !lost(a)) {
            names.remove(b["ObjectName"].as_str().unwrap());
            names.extend(a["ObjectName"].as_str().map(str::to_string));
            b.clone_from(a);
            n += 1;
        }
        n
    }

    /// The tool lost names in its copy and the two are alike in everything else.
    const LOST: &str = "names lost by the tool";

    /// A package the tool lost names in passes only as the mod's own file, unchanged.
    fn settled(with_tool: String, with_own: impl FnOnce() -> String) -> String {
        if with_tool != LOST { return with_tool }
        match with_own().as_str() {
            "same" => "same as the mod's own, the tool lost names".into(),
            d => format!("DIFFERS from the mod's own where the tool lost names: {d}"),
        }
    }

    /// Two decodes of one package: "same", `LOST`, or where they differ. `names_seen` counts the names one side only has.
    fn alike(mut a: serde_json::Value, mut b: serde_json::Value, names_seen: &mut std::collections::BTreeMap<&'static str, usize>) -> String {
        let names = |j: &mut serde_json::Value| -> std::collections::BTreeSet<String> {
            let o = j.as_object_mut().unwrap();
            for k in ["NamesReferencedFromExportDataCount", "SoftObjectPathsOffset", "Generations"] { o.remove(k); }
            // UAssetAPI counts a texture's skip from the start of the file with unversioned properties, and from the texture's own data without
            let from_file = o.get("PackageFlags").and_then(|f| f.as_str()).is_some_and(|f| f.contains("PKG_UnversionedProperties"));
            for e in o.get_mut("Exports").and_then(|e| e.as_array_mut()).into_iter().flatten().filter_map(|e| e.as_object_mut()) {
                let start = e.remove("SerialOffset").and_then(|v| v.as_i64()).unwrap_or_default();
                // a place in the file moves with the name list too
                if let Some(v) = e.get_mut("SkipOffset").filter(|_| from_file) { *v = v.as_i64().map(|at| at - start).into() }
                // a texture names its bulk file by the folder each side was unpacked to
                fn inside(o: &mut serde_json::Map<String, serde_json::Value>) {
                    for (k, v) in o {
                        if let (true, Some(at)) = (k.ends_with("BulkFilePath"), v.as_str().map(|p| p.replace('\\', "/"))) {
                            *v = ["/native-legacy/", "/tool-legacy/"].iter().find_map(|d| at.split_once(d)).map_or(at.as_str(), |s| s.1).into();
                        } else if let Some(o) = v.as_object_mut() { inside(o) } else { v.as_array_mut().into_iter().flatten().filter_map(|v| v.as_object_mut()).for_each(inside) }
                    }
                }
                inside(e);
            }
            // where the resources start moves with the name map, so the resources themselves must be there to compare
            if o.get("DataResources").is_some_and(|d| d.is_array()) { o.remove("DataResourceOffset"); }
            o.remove("NameMap").and_then(|n| serde_json::from_value(n).ok()).unwrap_or_default()
        };
        let (na, mut nb) = (names(&mut a), names(&mut b));
        if std::env::var_os("RX_SPARE_NAMES").is_some() {
            *names_seen.entry("names the tool adds and says nowhere").or_default() += drop_unsaid(&na, &mut nb, &b);
        }
        let lost = lost_names(&a, &mut b, &mut nb);
        *names_seen.entry("dependency lists the tool wrote an object twice in").or_default() += listed_once(&a, &mut b);
        match one_sided(&na, &nb) {
            Err(e) => format!("DIFFERS NameMap: {e}"),
            Ok(known) => {
                *names_seen.entry("packages").or_default() += 1;
                *names_seen.entry("packages with the same names").or_default() += usize::from(known.is_empty());
                if names_seen["packages"] % 100 == 1 { eprintln!("[names] {} here, {} the tool's, {known:?}", na.len(), nb.len()) }
                for (why, _) in known { *names_seen.entry(why).or_default() += 1; }
                *names_seen.entry("the same imports in another order").or_default() += usize::from(imports_in_order_of(&b, &mut a));
                crate::xtra_zen_write::tests::first_difference(&a, &b, "").map_or_else(|| if lost > 0 { LOST.to_string() } else { "same".to_string() }, |d| format!("DIFFERS {d}"))
            }
        }
    }

    #[test]
    fn a_package_the_tool_lost_names_in_passes_only_as_the_mods_own() {
        let file = |import: &str, value: i64| serde_json::json!({ "NameMap": ["Color", import], "Imports": [{ "ObjectName": "Color", "OuterIndex": 0 }, { "ObjectName": import, "OuterIndex": -1 }], "Exports": [{ "Data": [value] }] });
        let vs = |a: &serde_json::Value, b: &serde_json::Value| alike(a.clone(), b.clone(), &mut Default::default());
        let (ours, lost) = (file("IsValid", 1), file("__ScriptImport_63EB__", 1));
        let judged = |ours: &serde_json::Value, tool: &serde_json::Value, own: &serde_json::Value| settled(vs(ours, tool), || vs(ours, own));
        assert_eq!(judged(&ours, &lost, &ours), "same as the mod's own, the tool lost names");
        assert_eq!(judged(&ours, &ours, &file("IsValid", 2)), "same", "an updated package the tool agrees with");
        assert!(judged(&ours, &lost, &file("IsValid", 2)).starts_with("DIFFERS"), "the update changed it, so the mod's own proves nothing");
        assert!(judged(&file("IsValid", 2), &lost, &file("IsValid", 2)).starts_with("DIFFERS"), "the update was meant to change a value");
        assert!(judged(&lost, &ours, &lost).starts_with("DIFFERS"), "names lost here");
    }

    /// Each package decoded by the tool from both containers: "same", or where the values differ. `names` counts the names one side only has.
    #[cfg(windows)]
    fn decoded(tool: &dyn Fn(crate::vfx_updater::uasset_tool::VfxUatRequest), dir: &Path, paks: &Path, usmap: &str, rels: &[String], native: &Path, theirs: &Path, names_seen: &mut std::collections::BTreeMap<&'static str, usize>) -> Vec<String> {
        use crate::vfx_updater::uasset_tool::VfxUatRequest;
        let mut json = Vec::new();
        for (side, utoc) in [("native", native), ("tool", theirs)] {
            let legacy = dir.join(format!("{side}-legacy"));
            tool(VfxUatRequest { action: "extract_iostore_legacy", game_paks: Some(paks.to_string_lossy().to_string()), mod_path: Some(utoc.to_string_lossy().to_string()),
                output_path: Some(legacy.to_string_lossy().to_string()), with_deps: Some(false), ..Default::default() });
            let paths = rels.iter().map(|r| legacy.join(format!("{r}.uasset")).to_string_lossy().to_string()).collect();
            let to = dir.join(format!("{side}-json"));
            tool(VfxUatRequest { action: "batch_to_json", file_paths: Some(paths), usmap_path: Some(usmap), output_path: Some(to.to_string_lossy().to_string()), base_path: Some(legacy.to_string_lossy().to_string()), ..Default::default() });
            json.push(to);
        }
        rels.iter().map(|r| {
            let read = |d: &std::path::PathBuf| crate::xtra_niagara::read_json(&d.join(format!("{r}.json")));
            match (read(&json[0]), read(&json[1])) {
                (Ok(a), Ok(b)) => alike(a, b, names_seen),
                (a, b) => format!("unread: native {} tool {}", a.is_ok(), b.is_ok()),
            }
        }).collect()
    }

    /// The objects each export waits for, four sorted lists an export (create before create first), with or without the script ones.
    fn awaited(p: &Package, scripts: bool) -> Option<Vec<Vec<(String, u64)>>> {
        let object = |i: i32| -> Option<(String, u64)> {
            if i >= 0 { return Some(("export".into(), u64::try_from(i).ok()?)) }
            let id = *p.imports.get(usize::try_from(-(i64::from(i)) - 1).ok()?)?;
            if id >> 62 != 2 { return Some(("import".into(), id)) }
            let (package, hash) = (((id >> 32) & 0x3fff_ffff) as usize, (id & 0xffff_ffff) as usize);
            Some((crate::xtra_zen_write::joined(&p.imported.names.get(package)?.text, *p.imported_numbers.get(package)?).to_lowercase(), *p.public_hashes.get(hash)?))
        };
        let mut out = Vec::new();
        for h in &p.dep_headers {
            let mut at = if h[0] == u32::MAX { 0 } else { h[0] as usize };
            for n in &h[1..] {
                let l = p.dep_entries.get(at..at + *n as usize)?.iter().map(|i| object(*i)).collect::<Option<Vec<_>>>()?;
                at += *n as usize;
                let mut l: Vec<_> = l.into_iter().filter(|(of, id)| scripts || of != "import" || id >> 62 != 1).collect();
                l.sort();
                out.push(l);
            }
        }
        Some(out)
    }

    /// Whether two packages wait for the same objects before each export. UE's own packager leaves script objects out of these lists (PackageStoreOptimizer.cpp, IsScriptImport), as they are there before any package loads, and an object listed again is already there. The tool writes `Export_N` for one it could not find in its package, where ours has the object's name.
    fn dependencies_alike(ours: &Package, tools: &Package) -> &'static str {
        let lists = awaited;
        // the tool's lists with each stand-in as the only object ours has of that package
        let named = |ours: Option<Vec<Vec<(String, u64)>>>, tools: Option<Vec<Vec<(String, u64)>>>| -> Option<Vec<Vec<(String, u64)>>> {
            let stand_ins: Vec<u64> = (0..100).map(|n| crate::xtra_zen::export_hash(&format!("Export_{n}"))).collect();
            let mut tools = tools?;
            for (a, b) in ours?.iter().zip(&mut tools) {
                b.dedup();
                let packages: std::collections::BTreeSet<String> = b.iter().filter(|t| stand_ins.contains(&t.1)).map(|t| t.0.clone()).collect();
                for of in packages {
                    let all: std::collections::BTreeSet<_> = a.iter().filter(|o| o.0 == of).cloned().collect();
                    let at: Vec<usize> = (0..b.len()).filter(|i| b[*i].0 == of && stand_ins.contains(&b[*i].1)).collect();
                    // as many stand-ins as ours has objects the tool does not name
                    let lost: Vec<_> = all.into_iter().filter(|o| !b.contains(o)).collect();
                    if lost.len() == at.len() { at.iter().zip(lost).for_each(|(i, o)| b[*i] = o) }
                }
                b.sort();
            }
            Some(tools)
        };
        let once = |l: Option<Vec<Vec<(String, u64)>>>| l.map(|mut l| { l.iter_mut().for_each(Vec::dedup); l });
        if lists(ours, true).is_none() || lists(tools, true).is_none() { "DIFFERS: a dependency on nothing" }
        else if lists(ours, true) == lists(tools, true) { "same dependency lists" }
        else if lists(ours, false) == lists(tools, false) { "same dependency lists but for script objects" }
        else if once(lists(ours, false)) == once(lists(tools, false)) { "same dependency lists but for objects listed again" }
        else if once(named(lists(ours, false), lists(tools, false))) == once(lists(ours, false)) { "same dependency lists but for an object the tool could not find" }
        else { "DIFFERS dependency lists" }
    }

    #[test]
    fn a_dependency_left_out_is_told_from_one_that_orders_nothing() {
        // import 1 of the sample is a script object, import 2 another package's
        let with = |entries: &[i32]| { let mut p = sample(); p.dep_headers[0] = [0, entries.len() as u32, 0, 0, 0]; p.dep_entries = entries.to_vec(); p };
        assert_eq!(dependencies_alike(&with(&[-2, 1]), &with(&[1, -2])), "same dependency lists");
        assert_eq!(dependencies_alike(&with(&[-2]), &with(&[-1, -2])), "same dependency lists but for script objects");
        assert_eq!(dependencies_alike(&with(&[-2]), &with(&[-2, -1, -2])), "same dependency lists but for objects listed again");
        assert_eq!(dependencies_alike(&with(&[1]), &with(&[1, -2])), "DIFFERS dependency lists");
        assert_eq!(dependencies_alike(&with(&[-9]), &with(&[-9])), "DIFFERS: a dependency on nothing");
        let mut stood_in = with(&[-2]);
        stood_in.public_hashes[1] = crate::xtra_zen::export_hash("Export_1");
        assert_eq!(dependencies_alike(&with(&[-2]), &stood_in), "same dependency lists but for an object the tool could not find");
        assert_eq!(dependencies_alike(&stood_in, &with(&[-2])), "DIFFERS dependency lists", "ours names it");
        // two of one package it could not find, as in the settings file of a Galacta skin
        let two = |hashes: [&str; 2], entries: &[i32]| { let mut p = with(entries); p.imports.push((2 << 62) | 2); p.public_hashes = vec![11, crate::xtra_zen::export_hash(hashes[0]), crate::xtra_zen::export_hash(hashes[1])]; p };
        let ours = two(["GAL_C", "Default__GAL_C"], &[-2, -3]);
        assert_eq!(dependencies_alike(&ours, &two(["Export_2", "Export_1"], &[-2, -3])), "same dependency lists but for an object the tool could not find");
        assert_eq!(dependencies_alike(&ours, &two(["Export_1", "Other_C"], &[-2, -3])), "DIFFERS dependency lists", "one of the two is another object");
        assert_eq!(dependencies_alike(&ours, &two(["Export_1", "Export_2"], &[-2])), "DIFFERS dependency lists", "one of the two is not there");
        assert_eq!(dependencies_alike(&two(["GAL_C", "Default__GAL_C"], &[-2]), &two(["Export_1", "Export_2"], &[-2, -3])), "DIFFERS dependency lists", "one of the two is not ours");
        let mut moved = with(&[-2]);
        moved.dep_headers[0] = [0, 0, 1, 0, 0];
        assert_eq!(dependencies_alike(&with(&[-2]), &moved), "DIFFERS dependency lists");
    }

    /// Two runs' updates hold the same files: the same bytes, or packages the tool decodes alike.
    #[cfg(windows)]
    #[test]
    #[ignore = "reads two bench runs' updates (RX_LEFT the one written here, RX_RIGHT the tool's), RX_PAKS, RX_MI_USMAP, RX_CW_OUT, and needs UAssetTool"]
    fn two_runs_pack_the_same_files() {
        let var = |k: &str| std::path::PathBuf::from(std::env::var(k).expect(k));
        let (paks, usmap) = (var("RX_PAKS"), var("RX_MI_USMAP").to_string_lossy().to_string());
        let rt = tokio::runtime::Runtime::new().unwrap();
        let tool = |r: crate::vfx_updater::uasset_tool::VfxUatRequest| drop(rt.block_on(crate::xtra_ko::uat(r, "the tool")).unwrap());
        let runs = |d: std::path::PathBuf| -> std::collections::BTreeMap<String, std::path::PathBuf> {
            std::fs::read_dir(d).unwrap().flatten().filter_map(|r| Some((r.file_name().to_string_lossy().to_string(), std::fs::read_dir(r.path()).ok()?.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "utoc"))?))).collect()
        };
        let (mut left, right) = (runs(var("RX_LEFT")), runs(var("RX_RIGHT")));
        // a mod the tool is known to stop has nothing to compare with
        let stops: std::collections::BTreeMap<String, serde_json::Value> = std::env::var("RX_STOPS").map_or_else(|_| Default::default(), |p| serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap());
        left.retain(|name, _| right.contains_key(name) || !stops.contains_key(name.trim_end_matches("-run0")) || { eprintln!("only here, the tool stops it: {name}"); false });
        assert_eq!(left.keys().collect::<Vec<_>>(), right.keys().collect::<Vec<_>>(), "another set of updated mods");
        let mut tally = std::collections::BTreeMap::<String, (usize, String)>::new();
        let mut names_seen = Default::default();
        let mut ids = std::collections::HashMap::new();
        for (name, mine) in &left {
            let theirs = &right[name];
            let mut note = |k: String, at: &str| tally.entry(k).or_insert((0, format!("{name}:{at}"))).0 += 1;
            // a small .pak holds no raw file, and its padding is not the mod's
            let pak = |p: &Path| uasset_toolkit::list_pak_files(&p.with_extension("pak").to_string_lossy(), Some(crate::install_mod::AES_KEY_HEX)).map(|mut l| { l.sort(); l }).map_err(|e| e.to_string());
            note(if pak(mine) == pak(theirs) { "same pak".into() } else { "DIFFERS pak".into() }, "");
            // UAssetTool names every pack for its work file ("checked" after a names repair), and a repair of the names alone keeps the id of the mod it was made from
            let own = var("RX_MODS").join(format!("{}.utoc", name.trim_end_matches("-run0")));
            let made_from = id_of(&crate::xtra_vfx::original_of(&own).unwrap_or(own));
            let (id, tools) = (id_of(mine).unwrap(), id_of(theirs).unwrap());
            note(if ids.insert(id, name).is_some() { "DIFFERS: a container id two mods share" } else if id == tools { "same container id" } else if [named_id("packed"), named_id("checked")].contains(&tools) || made_from == Ok(tools) { "same but for a container id of its own" } else { "DIFFERS container id" }.into(), "");
            let (a, b) = (read(mine).unwrap(), read(theirs).unwrap());
            let other: std::collections::HashMap<_, _> = b.iter().map(|c| (c.id, c)).collect();
            if a.len() != b.len() { note("DIFFERS file count".into(), &format!("{} against {}", a.len(), b.len())) }
            let mut decode = Vec::new();
            for c in &a {
                let at = c.path.clone().unwrap_or_else(|| format!("{:02x?}", c.id));
                match other.get(&c.id) {
                    None => note("DIFFERS: only here".into(), &at),
                    Some(o) if o.path != c.path => note("DIFFERS path".into(), &at),
                    Some(o) if o.data == c.data => note(if o.store == c.store { "same bytes".into() } else { "DIFFERS store entry".into() }, &at),
                    Some(o) if c.id[11] == PACKAGE_DATA => {
                        // the order follows each package's own list, which its bytes are checked against when written
                        let of = |c: &Chunk| c.store.as_ref().map(|s| (s.imported.iter().copied().collect::<std::collections::BTreeSet<_>>(), s.shader_maps.clone()));
                        note(if o.store == c.store { "same imported packages" } else if of(o) == of(c) { "same imported packages, in another order" } else { "DIFFERS imported packages" }.into(), &at);
                        note(match (Package::read_any(&c.data), Package::read_any(&o.data)) {
                            (Ok(ours), Ok(tools)) => {
                                let said = dependencies_alike(&ours, &tools);
                                if said.starts_with("DIFFERS") { eprintln!("{at} waits for {:#?}\nthe tool's for {:#?}", awaited(&ours, false), awaited(&tools, false)) }
                                said
                            }
                            _ => "DIFFERS: a package that does not read",
                        }.into(), &at);
                        decode.push(at.trim_end_matches(".uasset").to_string());
                    }
                    Some(_) => note("DIFFERS bulk or raw chunk".into(), &at),
                }
            }
            if decode.is_empty() { continue }
            let dir = var("RX_CW_OUT").join(name);
            for (r, k) in decode.iter().zip(decoded(&tool, &dir, &paks, &usmap, &decode, mine, theirs, &mut names_seen)) {
                let k = settled(k, || {
                    let own = var("RX_MODS").join(format!("{}.utoc", name.trim_end_matches("-run0")));
                    decoded(&tool, &dir.join("own"), &paks, &usmap, std::slice::from_ref(r), mine, &own, &mut Default::default()).remove(0)
                });
                if k.starts_with("same as") { eprintln!("the tool lost names, ours is the mod's own: {name}: {r}") }
                note(if k == "same" { "same values".into() } else { k }, r)
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
        eprintln!("{} updates: {tally:#?}\nnames: {names_seen:#?}", left.len());
        assert!(tally.keys().all(|k| k.starts_with("same")), "{tally:#?}");
        assert!(left.len() >= std::env::var("RX_FLOOR").map_or(5, |n| n.parse().unwrap()), "too few updates to prove anything");
    }

    /// Native packages replace the tool's in each kept run's container, and the tool decodes both alike.
    #[cfg(windows)]
    #[test]
    #[ignore = "needs RX_FIXTURES, RX_PAKS, RX_GAME_JSON, RX_MI_USMAP, RX_CW_OUT and UAssetTool"]
    fn the_tool_reads_native_packages_as_the_tool_routes() {
        use crate::vfx_updater::uasset_tool::VfxUatRequest;
        let var = |k: &str| std::path::PathBuf::from(std::env::var(k).expect(k));
        let paks = var("RX_PAKS");
        let usmap = var("RX_MI_USMAP").to_string_lossy().to_string();
        let more = std::env::var("RX_GAME_JSON_ALSO").unwrap_or_default();
        let game_json: Vec<std::path::PathBuf> = std::iter::once(var("RX_GAME_JSON")).chain(more.split(';').filter(|d| !d.is_empty()).map(Into::into)).collect();
        let s = crate::xtra_mi_read::Schema::of(&crate::xtra_usmap_diff::Mapping::load(&var("RX_MI_USMAP")).unwrap()).unwrap();
        let key = crate::xtra_iostore_read::aes_key();
        let scripts = crate::xtra_native_route::classes(&paks, &key).unwrap();
        let stock = crate::xtra_iostore_read::Index::stock(&paks, &key).unwrap();
        let out = var("RX_CW_OUT");
        let rt = tokio::runtime::Runtime::new().unwrap();
        let tool = |r: VfxUatRequest| rt.block_on(crate::xtra_ko::uat(r, "the tool")).unwrap();
        let (mut tally, mut files, mut mods, mut declined) = (std::collections::BTreeMap::<String, (usize, String)>::new(), 0, 0, 0);
        for root in std::env::var("RX_FIXTURES").unwrap().split(';') {
            for m in std::fs::read_dir(root).unwrap().flatten().map(|e| e.path()) {
                let src = m.join("stage").join("packed.utoc");
                if !src.exists() { continue }
                let mut chunks = read(&src).unwrap();
                let mut native = Vec::new();
                for c in chunks.iter_mut().filter(|c| c.store.is_some()) {
                    let rel = c.path.clone().unwrap_or_default().trim_end_matches(".uasset").to_string();
                    let edited = m.join("edited_json").join(format!("{rel}.json"));
                    if !edited.exists() { continue }
                    let written = || -> Option<Vec<u8>> {
                        let own = Package::read(&c.data).ok()?.own_name()?;
                        let game = stock.package(&own, &key)?;
                        let gj = game_json.iter().flat_map(|d| [d.join(format!("{rel}.json")), d.join(format!("Marvel/{rel}.json"))]).find(|p| p.exists())?;
                        let (gj, ej) = (crate::xtra_niagara::read_json(&gj).ok()?, crate::xtra_niagara::read_json(&edited).ok()?);
                        crate::xtra_zen_write::write(&game, &gj, &ej, &s, &scripts).ok()
                    };
                    let Some(bytes) = written() else {
                        declined += 1;
                        continue;
                    };
                    c.store = Some(store_of(&Package::read(&bytes).unwrap()).unwrap());
                    c.data = bytes;
                    native.push(rel);
                }
                if native.is_empty() { continue }
                mods += 1;
                let name = m.file_name().unwrap().to_string_lossy().to_string();
                let dir = out.join(&name);
                let mine = dir.join("native").join("packed.utoc");
                std::fs::create_dir_all(mine.parent().unwrap()).unwrap();
                write(&mine, &chunks, &|b| crate::xtra_iostore_read::oodle_compress(b)).unwrap();
                verify(&mine, &chunks).unwrap();
                std::fs::copy(src.with_extension("pak"), mine.with_extension("pak")).unwrap();
                for (r, k) in native.iter().zip(decoded(&|r| drop(tool(r)), &dir, &paks, &usmap, &native, &mine, &src, &mut Default::default())) {
                    files += 1;
                    let kind = k.split([':', '[']).next().unwrap_or_default().to_string();
                    tally.entry(kind).or_insert((0, format!("{name}:{r} {k}"))).0 += 1;
                }
            }
        }
        eprintln!("{files} native packages in {mods} containers, decoded by the tool from both, {declined} carried files declined\n{tally:#?}");
        assert!(tally.keys().all(|k| k == "same"), "{tally:#?}");
        assert!(files >= 3000 && files * 10 >= (files + declined) * 9, "{files} written of {}", files + declined);
    }
}
