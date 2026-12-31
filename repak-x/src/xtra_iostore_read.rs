//! repakxtra: reads IoStore containers directly, and anything it cannot prove gives None so a caller falls back to UAssetTool.
#![allow(dead_code)] // a reader whose callers come one feature at a time

use std::collections::HashMap;
use std::fs::File;
use std::hash::{Hash, Hasher};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use aes::cipher::{BlockDecrypt, KeyInit};

const NONE: u32 = u32::MAX;
/// The longest path a container's file list may build (Unreal's are far shorter).
const MAX_PATH: usize = 1024;
const MAGIC: &[u8; 16] = b"-==--==--==--==-";

fn header_version(buf: &[u8], len: u64) -> Option<u8> {
    let version = *buf.get(16)?;
    let size = u64::from(u32_at(buf, 20)?);
    (buf.starts_with(MAGIC) && (1..=8).contains(&version) && (144..=len).contains(&size)).then_some(version)
}

/// A chunk id as stored: id (8), index (2), padding (1), type (1).
pub(crate) type ChunkId = [u8; 12];

type Remember<'a> = &'a mut dyn FnMut(usize, &[u8]);

/// The game's AES key (install_mod.rs).
pub(crate) fn aes_key() -> [u8; 32] {
    key_from_hex(crate::install_mod::AES_KEY_HEX).unwrap_or([0; 32])
}

pub(crate) fn key_from_hex(hex: &str) -> Option<[u8; 32]> {
    let hex = hex.trim().trim_start_matches("0x");
    if hex.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(hex.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

fn le(b: &[u8]) -> u64 {
    b.iter().rev().fold(0, |n, &x| n << 8 | x as u64)
}

fn be(b: &[u8]) -> u64 {
    b.iter().fold(0, |n, &x| n << 8 | x as u64)
}

fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(o..o.checked_add(4)?)?.try_into().ok()?))
}

fn decrypt(key: &[u8; 32], data: &mut [u8]) {
    let cipher = aes::Aes256::new(key.into());
    for block in data.as_chunks_mut::<16>().0 {
        cipher.decrypt_block(block.into());
    }
}

/// Base containers first, then patches oldest first (a later one wins), with or without a .ucas: game_generation refuses one without.
pub(crate) fn game_containers(paks: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(paks).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("utoc")))
        .collect();
    all.sort_by_cached_key(|p| {
        let name = p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        (name.ends_with("_p.utoc"), numbers_padded(&name))
    });
    all
}

/// Each run of digits padded, so a patch's build number sorts as a number (1.1.9999999 before 1.1.10000000).
fn numbers_padded(name: &str) -> String {
    let mut out = String::new();
    let mut digits = String::new();
    for c in name.chars().chain(['\0']) {
        if c.is_ascii_digit() {
            digits.push(c);
            continue;
        }
        if !digits.is_empty() {
            out.push_str(&format!("{digits:0>20}"));
            digits.clear();
        }
        out.push(c);
    }
    out
}

/// A file of a container's directory index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ContainerFile {
    /// The path as UAssetTool's utoc_utils::list_raw lists it: mount point without "../", in the container's own case.
    pub raw: String,
    /// The table entry of its chunk.
    pub entry: u32,
}

/// One container's tables. Block entries are read from the .utoc when a chunk is read, so an open container stays small.
pub(crate) struct Container {
    utoc: PathBuf,
    entries: usize,
    ids_at: usize,
    offlen_at: usize,
    blocks_at: usize,
    block_count: usize,
    block_size: u64,
    partition_size: u64,
    encrypted: bool,
    signed: bool,
    methods: Vec<String>,
    /// The decrypted directory index, empty when the container has none.
    dir: Vec<u8>,
    /// The directory index had to be decrypted (it did not read as stored).
    dir_decrypted: bool,
    ids: OnceLock<HashMap<ChunkId, u32>>,
    /// The .utoc's size and time written when it was opened: its tables are read again only from that same file.
    stamp: (u64, Option<std::time::SystemTime>),
    /// The same for the .ucas and each further part (_s1, _s2...), checked when a chunk is read from one: a part not there at open is never read.
    ucas_stamps: Vec<(u64, Option<std::time::SystemTime>)>,
    open: Mutex<Open>,
    /// From keep_open or hold_tables: the .utoc from the chunk ids to the end of the compression blocks.
    tables: Option<Vec<u8>>,
    /// From keep_open: a file is checked only when it is opened, and a chunk is decoded on its caller's thread alone.
    kept: bool,
}

/// Files kept open between reads while someone holds the container. Opening one takes longer than reading from it, and threads wait on each other for it.
#[derive(Default)]
struct Open {
    holders: usize,
    /// by part, None the .utoc
    idle: HashMap<Option<u64>, Vec<File>>,
}

/// Keeps an index's files open until dropped.
pub(crate) struct Held(Arc<Index>);

impl Held {
    pub(crate) fn new(index: Arc<Index>) -> Held {
        hold(&index.containers);
        Held(index)
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let_go(&self.0.containers);
    }
}

/// The same for containers borrowed.
pub(crate) struct Borrowed<'a>(&'a [Container]);

impl<'a> Borrowed<'a> {
    pub(crate) fn new(containers: &'a [Container]) -> Borrowed<'a> {
        hold(containers);
        Borrowed(containers)
    }
}

impl Drop for Borrowed<'_> {
    fn drop(&mut self) {
        let_go(self.0);
    }
}

fn hold(containers: &[Container]) {
    containers.iter().for_each(|c| c.open.lock().unwrap_or_else(|e| e.into_inner()).holders += 1);
}

fn let_go(containers: &[Container]) {
    for c in containers {
        let mut o = c.open.lock().unwrap_or_else(|e| e.into_inner());
        o.holders -= 1;
        if o.holders == 0 {
            o.idle.clear();
        }
    }
}

impl Container {
    /// The .utoc (None) or a part of the .ucas. Each thread gets a handle of its own, since one handle serves one read at a time.
    fn file(&self, part: Option<u64>) -> Option<File> {
        self.idle(part).or_else(|| match part {
            None => File::open(&self.utoc).ok(),
            Some(n) => File::open(ucas_parts(&self.utoc).nth(usize::try_from(n).ok()?)?).ok(),
        })
    }

    fn idle(&self, part: Option<u64>) -> Option<File> {
        self.open.lock().unwrap_or_else(|e| e.into_inner()).idle.get_mut(&part)?.pop()
    }

    fn give_back(&self, part: Option<u64>, f: File) {
        let mut o = self.open.lock().unwrap_or_else(|e| e.into_inner());
        if o.holders > 0 {
            o.idle.entry(part).or_default().push(f);
        }
    }

    /// Lets go of what keep_open holds.
    pub(crate) fn close(&mut self) {
        (self.open, self.tables, self.kept) = Default::default();
    }

    /// The same with its tables in memory and its files open for thousands of reads. Drop it soon, and compare `generation` at the end: the tables are not checked again, and a file only when it is opened.
    pub(crate) fn keep_open(&self) -> Option<Container> {
        let tables = self.toc_at(self.ids_at as u64, self.tables_len())?.into_owned();
        Some(Container {
            utoc: self.utoc.clone(), methods: self.methods.clone(), dir: Vec::new(), ids: OnceLock::new(), ucas_stamps: self.ucas_stamps.clone(),
            open: Mutex::new(Open { holders: 1, idle: HashMap::new() }), tables: Some(tables), kept: true,
            entries: self.entries, ids_at: self.ids_at, offlen_at: self.offlen_at, blocks_at: self.blocks_at, block_count: self.block_count, block_size: self.block_size,
            partition_size: self.partition_size, encrypted: self.encrypted, signed: self.signed, dir_decrypted: self.dir_decrypted, stamp: self.stamp,
        })
    }

    fn tables_len(&self) -> usize {
        self.blocks_at + self.block_count * 12 - self.ids_at
    }

    /// Reads its tables into memory, for work that asks them thousands of times. Very large ones stay in the file. None when the .utoc changed. Ask `unchanged` at the end: what is in memory is not checked again.
    pub(crate) fn hold_tables(&mut self) -> Option<()> {
        const MOST: usize = 64 << 20;
        if self.tables_len() <= MOST {
            self.tables = Some(self.toc_at(self.ids_at as u64, self.tables_len())?.into_owned());
        }
        Some(())
    }

    /// Whether the .utoc is still the file that was opened.
    pub(crate) fn unchanged(&self) -> bool {
        file_stamp(&self.utoc) == Some(self.stamp)
    }

    pub(crate) fn open(utoc: &Path, key: &[u8; 32]) -> Result<Container, String> {
        // the .ucas parts are stamped first and the .utoc's stamp and bytes come from one handle, so a file swapped meanwhile fails its check
        let ucas_stamps = ucas_parts(utoc).map_while(|p| file_stamp(&p)).collect();
        let mut f = File::open(utoc).map_err(|e| format!("{}: {e}", utoc.display()))?;
        let m = f.metadata().map_err(|e| format!("{}: {e}", utoc.display()))?;
        // only the header, the method names, and the directory index are read: the tables stay in the file until used
        let len = m.len();
        let mut read = |at: usize, n: usize| -> Option<Vec<u8>> {
            if (at as u64).checked_add(n as u64)? > len {
                return None;
            }
            f.seek(SeekFrom::Start(at as u64)).ok()?;
            let mut out = vec![0u8; n];
            f.read_exact(&mut out).ok()?;
            Some(out)
        };
        let mut c = Self::parse(utoc, len, &mut read, key).ok_or_else(|| format!("{} could not be read", utoc.display()))?;
        c.stamp = (len, m.modified().ok());
        c.ucas_stamps = ucas_stamps;
        Ok(c)
    }

    /// The tables of a .utoc of `len` bytes, `read(at, n)` giving its bytes (None past its end, before allocating).
    fn parse(utoc: &Path, len: u64, read: &mut dyn FnMut(usize, usize) -> Option<Vec<u8>>, key: &[u8; 32]) -> Option<Container> {
        let buf = read(0, 144)?;
        let version = header_version(&buf, len)?;
        let g = |o: usize| u32_at(&buf, o).map(|v| v as usize);
        let (header, entries, block_count, block_entry) = (g(20)?, g(24)?, g(28)?, g(32)?);
        let (method_count, method_len, block_size, dir_size) = (g(36)?, g(40)?, g(44)? as u64, g(48)?);
        let flags = buf[80];
        let (encrypted, signed, indexed) = (flags & 2 != 0, flags & 4 != 0, flags & 8 != 0);
        let partition_size = if version < 3 { u64::MAX } else { le(&buf[88..96]) };
        if block_entry != 12 || block_size == 0 || partition_size == 0 {
            return None;
        }
        let ids_at = header;
        let offlen_at = ids_at.checked_add(entries.checked_mul(12)?)?;
        let mut p = offlen_at.checked_add(entries.checked_mul(10)?)?;
        if version >= 4 {
            p = p.checked_add(g(84)?.checked_mul(4)?)?;
        }
        if version >= 5 {
            p = p.checked_add(g(96)?.checked_mul(4)?)?;
        }
        let blocks_at = p;
        p = p.checked_add(block_count.checked_mul(12)?)?;
        let methods = read(p, method_count.checked_mul(method_len)?)?.chunks_exact(method_len.max(1))
            .map(|m| String::from_utf8_lossy(m.split(|&b| b == 0).next().unwrap_or_default()).to_string()).collect();
        p += method_count * method_len;
        if signed {
            let hash = u32_at(&read(p, 4)?, 0)? as usize;
            p = p.checked_add(4 + hash.checked_mul(2)?)?.checked_add(block_count.checked_mul(20)?)?;
        }
        let raw = if indexed && dir_size > 0 { read(p, dir_size)? } else { Vec::new() };
        let dir = plain_dir(raw.clone(), encrypted, key);
        let dir_decrypted = encrypted && !raw.is_empty() && raw != dir;
        // the tables before the directory are all inside the file
        if (blocks_at + block_count * 12) as u64 > len {
            return None;
        }
        Some(Container {
            utoc: utoc.to_path_buf(), entries, ids_at, offlen_at, blocks_at, block_count,
            block_size, partition_size, encrypted, signed, methods, dir, dir_decrypted, ids: OnceLock::new(), stamp: (len, None), ucas_stamps: Vec::new(), open: Mutex::default(), tables: None, kept: false,
        })
    }

    /// Bytes of the .utoc, None when it changed since it was opened (its offsets would point elsewhere now).
    fn toc_at(&self, at: u64, len: usize) -> Option<std::borrow::Cow<'_, [u8]>> {
        if let Some(tables) = &self.tables {
            let from = usize::try_from(at).ok()?.checked_sub(self.ids_at)?;
            return tables.get(from..from.checked_add(len)?).map(std::borrow::Cow::Borrowed);
        }
        // one handle for the check and the read, so a file swapped between them is not read
        let mut f = self.file(None)?;
        let m = f.metadata().ok()?;
        if (m.len(), m.modified().ok()) != self.stamp {
            return None;
        }
        f.seek(SeekFrom::Start(at)).ok()?;
        let mut out = vec![0u8; len];
        f.read_exact(&mut out).ok()?;
        self.give_back(None, f);
        Some(std::borrow::Cow::Owned(out))
    }

    pub(crate) fn utoc(&self) -> &Path {
        &self.utoc
    }

    /// The directory index as files() reads it (decrypted when it was), empty when there is none.
    pub(crate) fn directory_index(&self) -> &[u8] {
        &self.dir
    }

    /// Whether a block is stored compressed, asked as UAssetTool asks it: of the first 100 blocks.
    pub(crate) fn compressed(&self) -> Option<bool> {
        let blocks = self.toc_at(self.blocks_at as u64, self.block_count.min(100) * 12)?;
        Some(blocks.chunks_exact(12).any(|b| b[11] != 0))
    }

    /// Whether the directory index was decrypted (stored encrypted), not kept as stored.
    pub(crate) fn directory_index_decrypted(&self) -> bool {
        self.dir_decrypted
    }

    /// Every file of the directory index. None when the index is damaged, empty when there is none.
    pub(crate) fn files(&self) -> Option<Vec<ContainerFile>> {
        if self.dir.is_empty() {
            return Some(Vec::new());
        }
        let mut out = Vec::new();
        walk(&self.dir, &mut |raw, entry| out.push(ContainerFile { raw: raw.to_string(), entry }))?;
        Some(out)
    }

    /// The chunk id at a table entry.
    pub(crate) fn chunk_id(&self, entry: u32) -> Option<ChunkId> {
        if entry as usize >= self.entries {
            return None;
        }
        let at = self.ids_at + entry as usize * 12;
        self.toc_at(at as u64, 12)?.as_ref().try_into().ok()
    }

    /// The id table, read on first use. None when it could not be read (not kept, so the next call reads again).
    fn ids(&self) -> Option<&HashMap<ChunkId, u32>> {
        if let Some(ids) = self.ids.get() {
            return Some(ids);
        }
        let raw = self.toc_at(self.ids_at as u64, self.entries * 12)?;
        let ids = raw.as_chunks::<12>().0.iter().zip(0u32..).map(|(c, i)| (*c, i)).collect();
        Some(self.ids.get_or_init(|| ids))
    }

    /// Whether its chunks or its file list are encrypted.
    pub(crate) fn is_encrypted(&self) -> bool {
        self.encrypted || self.dir_decrypted
    }

    /// The number of table entries when no two share a chunk id, None otherwise or when the table could not be read.
    pub(crate) fn unique_entries(&self) -> Option<usize> {
        self.checked_entries().flatten()
    }

    /// A read failure is retryable, a repeated chunk id is a property of the container.
    pub(crate) fn checked_entries(&self) -> Option<Option<usize>> {
        Some((self.ids()?.len() == self.entries).then_some(self.entries))
    }

    /// The table entry of a chunk id.
    pub(crate) fn entry_of(&self, id: &ChunkId) -> Option<u32> {
        self.ids()?.get(id).copied()
    }

    /// The bytes of the chunk at a table entry, decrypted and decompressed.
    pub(crate) fn read_entry(&self, entry: u32, key: &[u8; 32]) -> Option<Vec<u8>> {
        self.read_entry_with(entry, key, None)
    }

    /// A pack can keep the compressed bytes that yielded a complete block of this chunk. Valid only on success.
    pub(crate) fn read_entry_with(&self, entry: u32, key: &[u8; 32], save: Option<(usize, Remember<'_>)>) -> Option<Vec<u8>> {
        if entry as usize >= self.entries {
            return None;
        }
        let r = self.toc_at((self.offlen_at + entry as usize * 10) as u64, 10)?;
        let offset = be(&r[..5]);
        let keep = save.filter(|&(size, _)| !self.encrypted && size as u64 == self.block_size && offset % self.block_size == 0);
        self.read(offset, be(&r[5..]), key, keep.map(|(_, save)| save))
    }

    pub(crate) fn entry_count(&self) -> usize { self.entries } // stamp:skip
    pub(crate) fn methods(&self) -> &[String] { &self.methods } // stamp:skip
    /// The length of the chunk at a table entry.
    pub(crate) fn entry_len(&self, entry: u32) -> Option<u64> {
        if entry as usize >= self.entries {
            return None;
        }
        Some(be(&self.toc_at((self.offlen_at + entry as usize * 10) as u64, 10)?[5..]))
    }

    /// Bytes `start..start + len` of the chunk at a table entry: only those blocks are read, None past the chunk's end.
    pub(crate) fn read_entry_range(&self, entry: u32, start: u64, len: u64, key: &[u8; 32]) -> Option<Vec<u8>> {
        if entry as usize >= self.entries {
            return None;
        }
        let r = self.toc_at((self.offlen_at + entry as usize * 10) as u64, 10)?;
        if start.checked_add(len)? > be(&r[5..]) {
            return None;
        }
        self.read(be(&r[..5]) + start, len, key, None)
    }

    pub(crate) fn read_chunk(&self, id: &ChunkId, key: &[u8; 32]) -> Option<Vec<u8>> {
        self.read_entry(self.entry_of(id)?, key)
    }

    /// Whether every block of the chunk at a table entry lies in the .ucas. None of them is read.
    pub(crate) fn holds(&self, entry: u32) -> bool {
        let place = || self.toc_at((self.offlen_at + entry as usize * 10) as u64, 10).map(|r| (be(&r[..5]), be(&r[5..])));
        (entry as usize) < self.entries && place().is_some_and(|(at, len)| len == 0 || self.placed(at, len).map(|(_, files)| files.into_iter().for_each(|(part, (f, ..))| self.give_back(Some(part), f))).is_some())
    }

    /// The blocks `offset..offset + len` is in and the files they are in.
    #[allow(clippy::cast_possible_truncation, clippy::type_complexity)] // the app ships 64-bit only, and block and chunk sizes are capped first
    fn placed(&self, offset: u64, len: u64) -> Option<(Vec<Block>, HashMap<u64, (File, u64, u64)>)> {
        let (first, last) = (offset / self.block_size, (offset + len - 1) / self.block_size);
        // a damaged table entry, before anything is allocated for it
        if last as usize >= self.block_count || len > 512 << 20 || self.block_size > 64 << 20 {
            return None;
        }
        let table = self.toc_at((self.blocks_at as u64) + first * 12, ((last - first + 1) * 12) as usize)?;
        let count = table.len() / 12;
        // every block checked against its file before anything is read or allocated for it
        let mut blocks = Vec::with_capacity(count);
        let mut files: HashMap<u64, (File, u64, u64)> = HashMap::new();
        for (i, e) in table.as_chunks::<12>().0.iter().enumerate() {
            let (at, size, raw, method) = (le(&e[..5]), le(&e[5..8]) as usize, le(&e[8..11]) as usize, e[11]);
            // every block but the last is a whole block, so the chunk's offset inside them holds
            if raw as u64 > self.block_size || (i + 1 < count && raw as u64 != self.block_size) {
                return None;
            }
            if method != 0 && !self.methods.get(method as usize - 1)?.eq_ignore_ascii_case("oodle") {
                return None;
            }
            let part = if self.partition_size == u64::MAX { 0 } else { at / self.partition_size };
            let local = if part == 0 { at } else { at % self.partition_size };
            let (_, file_len, file_left) = match files.entry(part) {
                std::collections::hash_map::Entry::Occupied(f) => f.into_mut(),
                std::collections::hash_map::Entry::Vacant(v) => {
                    let stamp = self.ucas_stamps.get(usize::try_from(part).ok()?)?;
                    let checked = if self.kept { self.idle(Some(part)) } else { None };
                    let f = match checked {
                        Some(f) => f,
                        None => {
                            let f = self.file(Some(part))?;
                            let m = f.metadata().ok()?;
                            // the part the tables were opened with, not one written or added since
                            if *stamp != (m.len(), m.modified().ok()) {
                                return None;
                            }
                            f
                        }
                    };
                    v.insert((f, stamp.0, stamp.0))
                }
            };
            let stored = if self.encrypted { (size + 15) & !15 } else { size };
            // each block inside its file, and all of them together no more than the file holds
            if local.checked_add(stored as u64)? > *file_len {
                return None;
            }
            *file_left = file_left.checked_sub(stored as u64)?;
            // a stored block holds its raw bytes whole
            if method == 0 && size < raw {
                return None;
            }
            blocks.push(Block { part, local, size, stored, raw, method });
        }
        Some((blocks, files))
    }

    #[allow(clippy::cast_possible_truncation)] // placed() has capped them
    fn read(&self, offset: u64, len: u64, key: &[u8; 32], mut keep: Option<Remember<'_>>) -> Option<Vec<u8>> {
        if len == 0 {
            return None;
        }
        let (blocks, mut files) = self.placed(offset, len)?;
        let count = blocks.len();
        // batches of a few MB keep a damaged chunk from growing the output far before it fails
        let mut out = Vec::new();
        let mut i = 0;
        while i < count {
            let mut j = i + 1;
            let mut bytes = blocks[i].stored + blocks[i].raw;
            while j < count && bytes + blocks[j].stored + blocks[j].raw <= BATCH {
                bytes += blocks[j].stored + blocks[j].raw;
                j += 1;
            }
            let batch = &blocks[i..j];
            let mut input = vec![0u8; batch.iter().map(|b| b.stored).sum()];
            let (mut k, mut pos) = (0, 0);
            while k < batch.len() {
                let mut m = k + 1;
                let mut run = batch[k].stored;
                while m < batch.len() && batch[m].part == batch[k].part && batch[m].local == batch[m - 1].local + batch[m - 1].stored as u64 {
                    run += batch[m].stored;
                    m += 1;
                }
                let (file, ..) = files.get_mut(&batch[k].part)?;
                file.seek(SeekFrom::Start(batch[k].local)).ok()?;
                file.read_exact(&mut input[pos..pos + run]).ok()?;
                pos += run;
                k = m;
            }
            let start = out.len();
            out.resize(start + batch.iter().map(|b| b.raw).sum::<usize>(), 0);
            // each block with its own stored bytes and its own part of the output
            let mut work = Vec::with_capacity(batch.len());
            let (mut ins, mut outs) = (&mut input[..], &mut out[start..]);
            for (n, b) in batch.iter().enumerate() {
                let (one_in, rest_in) = std::mem::take(&mut ins).split_at_mut(b.stored);
                if let Some(remember) = keep.as_deref_mut() {
                    let end = (i + n) as u64 * self.block_size + b.raw as u64;
                    if b.method != 0 && b.size < b.raw && end <= len {
                        remember(i + n, &one_in[..b.size]);
                    }
                }
                let (one_out, rest_out) = std::mem::take(&mut outs).split_at_mut(b.raw);
                work.push((b, one_in, one_out));
                (ins, outs) = (rest_in, rest_out);
            }
            let one = |(b, data, dest): (&Block, &mut [u8], &mut [u8])| -> Option<()> {
                if self.encrypted {
                    decrypt(key, data);
                }
                let data = &data[..b.size];
                if b.method == 0 {
                    dest.copy_from_slice(&data[..b.raw]);
                } else if oodle(data, dest)? != b.raw {
                    return None;
                }
                Some(())
            };
            // whoever keeps one open reads many chunks at once already, on threads of its own
            if !self.kept && work.iter().filter(|(b, ..)| b.method != 0).count() >= 4 {
                use rayon::prelude::*;
                work.into_par_iter().map(one).collect::<Option<Vec<()>>>()?;
            } else {
                work.into_iter().map(one).collect::<Option<Vec<()>>>()?;
            }
            i = j;
        }
        files.into_iter().for_each(|(part, (f, ..))| self.give_back(Some(part), f));
        let skip = (offset % self.block_size) as usize;
        if out.len() < skip + len as usize {
            return None;
        }
        out.truncate(skip + len as usize);
        out.drain(..skip);
        Some(out)
    }
}

/// A chunk's block checked against its file. `stored` is padded when encrypted, `method` is 0 or 1 + a method name's index.
struct Block {
    part: u64,
    local: u64,
    size: usize,
    stored: usize,
    raw: usize,
    method: u8,
}

/// The bytes read and written per batch of blocks (more when one block alone is larger).
const BATCH: usize = 16 << 20;

/// Some tools mark a container encrypted but leave its index plain, so a plain index that reads is kept, as UAssetTool does.
fn plain_dir(mut dir: Vec<u8>, encrypted: bool, key: &[u8; 32]) -> Vec<u8> {
    if encrypted && !dir.is_empty() && walk(&dir, &mut |_, _| {}).is_none() {
        let whole = dir.len() / 16 * 16;
        decrypt(key, &mut dir[..whole]);
    }
    dir
}

/// How long a package says its header is. None past any real one: a damaged length asks for no memory.
pub(crate) fn header_len(package: &[u8]) -> Option<usize> {
    u32_at(package, 4).map(|n| n as usize).filter(|n| *n <= 32 << 20)
}

#[test]
fn a_header_length_past_any_real_one_is_none() {
    let of = |n: u32| header_len(&[[0; 4], n.to_le_bytes()].concat());
    assert_eq!((of(5 << 20), of(33 << 20), of(u32::MAX)), (Some(5 << 20), None, None));
}

fn file_stamp(path: &Path) -> Option<(u64, Option<std::time::SystemTime>)> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.len(), m.modified().ok()))
}

/// The paths a container's payload may take, in part order: its .ucas, then _s1.ucas, _s2.ucas...
fn ucas_parts(utoc: &Path) -> impl Iterator<Item = PathBuf> + '_ {
    let stem = utoc.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    (0u32..).map(move |n| if n == 0 { utoc.with_extension("ucas") } else { utoc.with_file_name(format!("{stem}_s{n}.ucas")) })
}

#[test]
fn a_missing_declared_partition_blocks_game_scans() {
    let dir = tempfile::tempdir().unwrap();
    let toc = dir.path().join("pakchunk0-Windows.utoc");
    let mut header = [0u8; 144];
    header[..16].copy_from_slice(MAGIC);
    header[16] = 5;
    header[20..24].copy_from_slice(&144u32.to_le_bytes());
    header[52..56].copy_from_slice(&2u32.to_le_bytes());
    std::fs::write(&toc, header).unwrap();
    std::fs::write(toc.with_extension("ucas"), b"primary").unwrap();
    let stock = || crate::xtra_vfx::build_hash(dir.path());
    assert!(stock().is_none(), "the header requires another partition");
    let part = dir.path().join("pakchunk0-Windows_s1.ucas");
    std::fs::write(&part, b"secondary").unwrap();
    assert!(stock().is_some());
    std::fs::remove_file(&part).unwrap();
    assert!(stock().is_none(), "a warm header lookup must still check the payloads");
    std::fs::create_dir(&part).unwrap();
    assert!(stock().is_none(), "a directory cannot supply a payload");
}

// Cache only the header count. Payload presence must be checked again even when the index stays the same.
fn required_parts(utoc: &Path, stamp: (u64, u64)) -> Result<usize, String> {
    static PARTS: OnceLock<Mutex<HashMap<PathBuf, ((u64, u64), usize)>>> = OnceLock::new();
    let cache = || PARTS.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, count)) = cache().get(utoc).filter(|(s, _)| *s == stamp) {
        return Ok(*count);
    }
    let mut header = [0u8; 56];
    let n = usize::try_from(stamp.0).unwrap_or(usize::MAX).min(header.len());
    File::open(utoc).and_then(|mut f| f.read_exact(&mut header[..n])).map_err(|e| e.to_string())?;
    let count = if header.starts_with(MAGIC) {
        let version = header_version(&header, stamp.0).ok_or("Invalid partition header")?;
        if version >= 3 { u32_at(&header, 52).unwrap().max(1) as usize } else { 1 }
    } else { 1 };
    cache().insert(utoc.to_owned(), (stamp, count));
    Ok(count)
}

/// Size and ns time of the .utoc and each .ucas part, the one identity rule for every game cache, an error without a .ucas.
pub(crate) fn generation(utoc: &Path) -> Result<Vec<(u64, u64)>, String> {
    let out = stamps(utoc);
    let name = utoc.file_name().unwrap_or_default().to_string_lossy();
    match out.len() {
        0 => Err(format!("{name} cannot be read")),
        1 => Err(format!("{name} has no .ucas beside it")),
        n if n - 1 < required_parts(utoc, out[0])? => Err(format!("{name} is missing a payload partition")),
        _ => Ok(out),
    }
}

/// generation without the check: whatever parts are there, empty when the .utoc cannot be read.
fn stamps(utoc: &Path) -> Vec<(u64, u64)> {
    let stamp = |p: &Path| -> Option<(u64, u64)> {
        let m = std::fs::metadata(p).ok()?;
        if !m.is_file() { return None; }
        Some((m.len(), u64::try_from(m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos()).ok()?))
    };
    std::iter::once(utoc.to_path_buf()).chain(ucas_parts(utoc)).map_while(|p| stamp(&p)).collect()
}

/// The generation of every container in `paks`, in game order. An error names a game container without its payload.
pub(crate) fn game_generation(paks: &Path, stock_only: bool) -> Result<Vec<(PathBuf, Vec<(u64, u64)>)>, String> {
    let of = |p: &PathBuf| {
        // a half-copied mod is not mounted, and its .ucas arriving adds it here, so the generation still moves
        (p.file_name().is_some_and(|n| crate::xtra_broken::is_game_container(&n.to_string_lossy()))
            || (!stock_only && p.with_extension("ucas").is_file()))
            .then(|| generation(p).map(|g| (p.clone(), g)))
    };
    crate::xtra_scan_pass::look(&game_containers(paks), of).into_iter().flatten().collect()
}

/// Every container's parts as they are, missing ones included: a cache key that moves with any file and never fails.
pub(crate) fn game_stamps(paks: &Path) -> Vec<(PathBuf, Vec<(u64, u64)>)> {
    crate::xtra_scan_pass::look(&game_containers(paks), |p| (p.clone(), stamps(p)))
}

/// game_generation as one number, for a cache folder's name.
pub(crate) fn generation_hash(generation: &[(PathBuf, Vec<(u64, u64)>)]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    generation.hash(&mut h);
    h.finish()
}

/// A string of the index, borrowed from it when it is valid UTF-8 (most are), so the walk allocates once per wide name.
fn fstring<'a>(b: &'a [u8], o: &mut usize) -> Option<std::borrow::Cow<'a, str>> {
    let n = i32::from_le_bytes(b.get(*o..*o + 4)?.try_into().ok()?);
    *o += 4;
    if n == 0 {
        return Some("".into());
    }
    if n > 0 {
        let n = n as usize;
        let s = String::from_utf8_lossy(b.get(*o..*o + n - 1)?);
        *o += n;
        Some(s)
    } else {
        let n = n.unsigned_abs() as usize;
        let w: Vec<u16> = b.get(*o..*o + (n - 1) * 2)?.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        *o += n * 2;
        Some(String::from_utf16_lossy(&w).into())
    }
}

/// Walks a directory index, giving each file's raw path and table entry, the path valid only during the call.
pub(crate) fn walk(b: &[u8], each: &mut dyn FnMut(&str, u32)) -> Option<()> {
    let mut o = 0usize;
    let mount = fstring(b, &mut o)?;
    let read_u32 = |o: &mut usize| { let v = u32_at(b, *o); *o += 4; v };
    let dir_count = read_u32(&mut o)? as usize;
    let mut dirs = Vec::with_capacity(dir_count.min(b.len() / 16));
    for _ in 0..dir_count {
        dirs.push([read_u32(&mut o)?, read_u32(&mut o)?, read_u32(&mut o)?, read_u32(&mut o)?]);
    }
    let file_count = read_u32(&mut o)? as usize;
    let mut files = Vec::with_capacity(file_count.min(b.len() / 12));
    for _ in 0..file_count {
        files.push([read_u32(&mut o)?, read_u32(&mut o)?, read_u32(&mut o)?]);
    }
    let string_count = read_u32(&mut o)? as usize;
    let mut strings = Vec::with_capacity(string_count.min(b.len() / 4));
    for _ in 0..string_count {
        strings.push(fstring(b, &mut o)?);
    }
    if dirs.is_empty() {
        return Some(());
    }
    let mount = mount.trim_start_matches("../").trim_start_matches('/');
    let root = if mount.is_empty() || mount.ends_with('/') { mount.to_string() } else { format!("{mount}/") };
    if root.len() > MAX_PATH {
        return None;
    }
    // all paths together stay a small multiple of the index, so a damaged one cannot run memory away
    let mut budget = b.len().saturating_mul(32).saturating_add(1 << 20);
    let mut spend = |n: usize| -> Option<()> {
        budget = budget.checked_sub(n).filter(|_| n <= MAX_PATH)?;
        Some(())
    };
    // (directory, parent path length): a popped directory sits below the last one walked, so its parent path is the buffer's start
    let mut path = String::with_capacity(MAX_PATH * 2);
    path.push_str(&root);
    let mut stack: Vec<(usize, usize)> = vec![(0, root.len())];
    let mut seen = vec![false; dirs.len()];
    seen[0] = true;
    let mut file_steps = 0usize;
    while let Some((d, parent)) = stack.pop() {
        let [name, child, _, file] = dirs[d];
        path.truncate(parent);
        if name != NONE && d != 0 {
            let name = strings.get(name as usize)?;
            spend(parent + name.len() + 1)?;
            path.push_str(name);
            path.push('/');
        }
        let here = path.len();
        let mut f = file;
        while f != NONE {
            let [fname, next, entry] = *files.get(f as usize)?;
            let fname = strings.get(fname as usize)?;
            spend(here + fname.len())?;
            path.push_str(fname);
            each(&path, entry);
            path.truncate(here);
            f = next;
            file_steps += 1;
            if file_steps > files.len() {
                return None;
            }
        }
        let mut c = child;
        while c != NONE {
            if *seen.get(c as usize)? {
                return None;
            }
            seen[c as usize] = true;
            stack.push((c as usize, here));
            c = dirs[c as usize][2];
        }
    }
    Some(())
}

/// Lowercase, Content as /game or /<plugin>, no extension. Also takes /Game paths and object paths (/Game/A/B.B).
pub(crate) fn lookup_key(path: &str) -> String {
    // Only plain ASCII game paths can skip the full package resolver.
    if let Some(rest) = path.strip_prefix("Marvel/Content/").or_else(|| path.strip_prefix("/Game/")) {
        let name = rest.strip_suffix(".uasset").or_else(|| rest.strip_suffix(".umap")).unwrap_or(rest);
        if !name.is_empty() && name.is_ascii() && !name.starts_with('/') && !name.ends_with('/')
            && !name.contains('.') && !name.contains('\\') && !name.contains("//") {
            let mut key = String::with_capacity(6 + name.len());
            key.push_str("/game/");
            key.push_str(name);
            key.make_ascii_lowercase();
            return key;
        }
    }
    // the same as path.replace('\\', "/").to_lowercase(), in one pass for the plain ASCII paths containers hold
    let lower = if path.is_ascii() {
        path.bytes().map(|b| if b == b'\\' { '/' } else { b.to_ascii_lowercase() as char }).collect()
    } else {
        path.replace('\\', "/").to_lowercase()
    };
    let mut parts: Vec<&str> = Vec::with_capacity(16);
    for part in lower.split('/') {
        match part {
            ".." => { parts.pop(); }
            "" | "." => {}
            p => parts.push(p),
        }
    }
    // a /Game or plugin path (starting with a slash) is already in this form; a raw path is <project>/Content/... or .../Plugins/.../<name>/Content/...
    let content = |from: usize| parts.iter().skip(from).position(|p| *p == "content").map(|c| c + from);
    let root = if path.starts_with('/') {
        None
    } else if parts.get(1) == Some(&"content") {
        Some((1, if parts[0] == "engine" { "engine" } else { "game" }))
    } else {
        parts.iter().position(|p| *p == "plugins").and_then(|p| content(p + 2)).map(|c| (c, parts[c - 1]))
    };
    let (first, rest) = match root {
        Some((c, root)) => (Some(root), &parts[c + 1..]),
        None => (None, &parts[..]),
    };
    let mut out = String::with_capacity(lower.len() + 8);
    // "/" and the parts joined by "/"
    for part in first.iter().chain(rest) {
        out.push('/');
        out.push_str(part);
    }
    if out.is_empty() {
        out.push('/');
    }
    for ext in [".uasset", ".umap"] {
        if out.ends_with(ext) {
            out.truncate(out.len() - ext.len());
            return out;
        }
    }
    // an object path: the part after the last dot of the file name
    if let Some(slash) = out.rfind('/') {
        if let Some(dot) = out.get(slash..).and_then(|s| s.find('.')) {
            out.truncate(slash + dot);
        }
    }
    out
}

/// The same as s.to_ascii_lowercase().ends_with(suffix) for a lowercase ASCII suffix, without the copy.
fn ends_with_ignore_case(s: &str, suffix: &str) -> bool {
    s.len() >= suffix.len() && s.as_bytes()[s.len() - suffix.len()..].eq_ignore_ascii_case(suffix.as_bytes())
}

fn hashed(key: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut h);
    h.finish()
}

/// A set of containers read as one: a later container wins a package path or chunk.
pub(crate) struct Index {
    containers: Vec<Container>,
    /// hashed lookup_key of a .uasset or .umap -> (container, table entry)
    packages: HashMap<u64, (u32, u32)>,
    /// generation_hash of the files the game index was opened from, 0 for one opened from a list
    generation: u64,
    /// the numbered packages' own names read so far: many mods change the same ones
    names: Mutex<Names>,
}

/// A package's own name, by its container and table entry.
pub(crate) type Names = HashMap<(u32, u32), (String, u32)>;

type Kept = Option<(PathBuf, Vec<(PathBuf, Vec<(u64, u64)>)>, [u8; 32], Result<Arc<Index>, String>, std::time::Instant)>;
/// The kept index, and the turn to open it.
type Slot = (Mutex<Kept>, Mutex<()>);
static GAME: Slot = (Mutex::new(None), Mutex::new(()));
static STOCK: Slot = (Mutex::new(None), Mutex::new(()));

/// Lets a kept index go that nobody holds (xtra_idle.rs). True when one is still held.
pub(crate) fn release() -> bool {
    [&GAME, &STOCK].map(let_go_kept).contains(&true)
}

fn let_go_kept(slot: &Slot) -> bool {
    let mut kept = slot.0.lock().unwrap_or_else(|e| e.into_inner());
    let held = matches!(&*kept, Some((_, _, _, Ok(index), _)) if Arc::strong_count(index) > 1);
    // freed after the lock is: a caller never waits on it
    let gone = if held { None } else { kept.take() };
    drop(kept);
    drop(gone);
    held
}

type Opener<'a> = dyn Fn(&[PathBuf], &[u8; 32]) -> Result<Index, String> + Sync + 'a;

impl Index {
    /// The containers in the order given (later wins). A container that cannot be read is an error.
    #[allow(clippy::case_sensitive_file_extension_comparisons)] // the name is lowercased first
    pub(crate) fn open<P: AsRef<Path>>(utocs: impl IntoIterator<Item = P>, key: &[u8; 32]) -> Result<Index, String> {
        use rayon::prelude::*;
        let utocs: Vec<PathBuf> = utocs.into_iter().map(|p| p.as_ref().to_path_buf()).collect();
        // each container read and its packages keyed on its own thread, then put together in the order given
        let read: Vec<Result<(Container, Vec<(u64, u32)>), String>> = utocs.par_iter().map(|utoc| {
            let c = Container::open(utoc, key)?;
            // all paths in one text: a copy each took longer than the rest of the open
            let (mut paths, mut packages) = (String::new(), Vec::new());
            if !c.dir.is_empty() {
                walk(&c.dir, &mut |raw, entry| {
                    if ends_with_ignore_case(raw, ".uasset") || ends_with_ignore_case(raw, ".umap") {
                        let from = paths.len();
                        paths.push_str(raw);
                        packages.push((from..paths.len(), entry));
                    }
                }).ok_or_else(|| format!("{} has a damaged file list", utoc.display()))?;
            }
            Ok((c, packages.into_par_iter().map(|(raw, entry)| (hashed(&lookup_key(paths.get(raw).unwrap_or_default())), entry)).collect()))
        }).collect();
        let mut index = Index { containers: Vec::with_capacity(read.len()), packages: HashMap::new(), generation: 0, names: Mutex::default() };
        // the first container in order that cannot be read is the error, as when they were read one by one
        let read = read.into_iter().collect::<Result<Vec<_>, String>>()?;
        index.packages.reserve(read.iter().map(|(_, p)| p.len()).sum());
        for (c, packages) in read {
            let at = u32::try_from(index.containers.len()).map_err(|_| "too many containers".to_string())?;
            // in walk order, so within a container and across them the later one wins, as before
            index.packages.extend(packages.into_iter().map(|(hash, entry)| (hash, (at, entry))));
            index.containers.push(c);
        }
        Ok(index)
    }

    /// The same with each container's tables in memory (Container::hold_tables).
    pub(crate) fn with_tables(mut self) -> Result<Index, String> {
        for c in &mut self.containers {
            c.hold_tables().ok_or_else(|| format!("{} changed while it was read", c.utoc.display()))?;
        }
        Ok(self)
    }

    /// The shared game index, opened without the lock held: a rayon thread waiting on the open could re-enter here.
    pub(crate) fn game(paks: &Path, key: &[u8; 32]) -> Result<Arc<Index>, String> {
        crate::xtra_idle::keep(|| Self::game_in(&GAME, paks, key, false, &|utocs, key| Index::open(utocs, key)))
    }

    /// A loose mod in Paks must never supply its own reference name.
    pub(crate) fn stock(paks: &Path, key: &[u8; 32]) -> Result<Arc<Index>, String> {
        crate::xtra_idle::keep(|| Self::game_in(&STOCK, paks, key, true, &|paths, key| {
            let index = Index::open(paths, key)?;
            if let Some(c) = index.containers.iter().find(|c| !c.signed) {
                return Err(format!("Cannot use an unsigned game container as a reference: {}", c.utoc.display()));
            }
            Ok(index)
        }))
    }

    /// Kept per game_generation: an index whose files changed while it was opened is neither kept nor handed out.
    fn game_in((slot, opening): &Slot, paks: &Path, key: &[u8; 32], stock_only: bool, open: &Opener<'_>) -> Result<Arc<Index>, String> {
        // a failure from a moment's lock on a file is tried again after this
        const RETRY: std::time::Duration = std::time::Duration::from_secs(60);
        let now = game_generation(paks, stock_only)?;
        if now.is_empty() {
            return Err(format!("No game containers in {}", paks.display()));
        }
        let kept = |slot: &Kept| -> Option<Result<Arc<Index>, String>> {
            let (dir, was, was_key, index, at) = slot.as_ref()?;
            (dir == paks && *was == now && was_key == key && (index.is_ok() || at.elapsed() < RETRY)).then(|| index.clone())
        };
        if let Some(index) = kept(&slot.lock().unwrap_or_else(|e| e.into_inner())) {
            return index;
        }
        // one open at a time so a second caller shares the first's index, except on rayon threads the open in progress may need
        let waited = rayon::current_thread_index().is_none().then(|| opening.lock().unwrap_or_else(|e| e.into_inner()));
        if waited.is_some() {
            if let Some(index) = kept(&slot.lock().unwrap_or_else(|e| e.into_inner())) {
                return index;
            }
        }
        let utocs: Vec<PathBuf> = now.iter().map(|(p, _)| p.clone()).collect();
        let index = open(&utocs, key).map(|mut i| {
            i.generation = generation_hash(&now);
            Arc::new(i)
        });
        // an older call that finishes after a newer one never replaces it
        if game_generation(paks, stock_only).as_ref() != Ok(&now) {
            return Err("The game's files changed while they were read".into());
        }
        let mut slot = slot.lock().unwrap_or_else(|e| e.into_inner());
        // a call that opened the same files meanwhile: its index is the one every caller shares
        if let Some(Ok(theirs)) = kept(&slot) {
            return Ok(theirs);
        }
        *slot = Some((paks.to_path_buf(), now, *key, index.clone(), std::time::Instant::now()));
        index
    }

    /// generation_hash of the files the game index was opened from (Index::game), 0 for Index::open.
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn containers(&self) -> &[Container] {
        &self.containers
    }

    /// Whether a package is in these containers (a /Game path, an object path, or a raw path).
    pub(crate) fn has(&self, path: &str) -> bool {
        self.packages.contains_key(&hashed(&lookup_key(path)))
    }

    pub(crate) fn place(&self, path: &str) -> Option<(usize, u32)> { self.packages.get(&hashed(&lookup_key(path))).map(|&(c, e)| (c as usize, e)) } // stamp:skip
    /// The container that holds a package (the last one that does), None when it is not there.
    pub(crate) fn container_of(&self, path: &str) -> Option<&Container> {
        let &(at, _) = self.packages.get(&hashed(&lookup_key(path)))?;
        self.containers.get(at as usize)
    }

    /// The package's bytes (its package chunk), None when it is not there.
    pub(crate) fn package(&self, path: &str, key: &[u8; 32]) -> Option<Vec<u8>> {
        let &(at, entry) = self.packages.get(&hashed(&lookup_key(path)))?;
        self.containers.get(at as usize)?.read_entry(entry, key)
    }

    /// A package's chunk id and its header, without the data after it.
    pub(crate) fn header(&self, path: &str, key: &[u8; 32]) -> Option<(ChunkId, Vec<u8>)> {
        let &(at, entry) = self.packages.get(&hashed(&lookup_key(path)))?;
        Self::header_at(self.containers.get(at as usize)?, entry, key)
    }

    /// The same by its chunk id: None when no container has it, Some(None) when the last one's cannot be read.
    pub(crate) fn header_of(&self, id: &ChunkId, key: &[u8; 32]) -> Option<Option<(ChunkId, Vec<u8>)>> {
        let (c, entry) = self.containers.iter().rev().find_map(|c| c.entry_of(id).map(|e| (c, e)))?;
        Some(Self::header_at(c, entry, key))
    }

    /// A package's id and its header alone.
    pub(crate) fn header_at(c: &Container, entry: u32, key: &[u8; 32]) -> Option<(ChunkId, Vec<u8>)> {
        Some((c.chunk_id(entry)?, Self::checked_header(c, entry, key)??))
    }

    /// None on a failed read, Some(None) if the bytes describe an unsupported header.
    pub(crate) fn checked_header(c: &Container, entry: u32, key: &[u8; 32]) -> Option<Option<Vec<u8>>> {
        let size = c.entry_len(entry)?;
        let mut b = c.read_entry_range(entry, 0, size.min(65536), key)?;
        let Some(len) = header_len(&b).filter(|&n| n as u64 <= size) else { return Some(None) };
        if len > b.len() { b = c.read_entry_range(entry, 0, len as u64, key)? }
        b.truncate(len);
        Some(Some(b))
    }

    /// Compare the cooked FNames, including the number hidden by the displayed suffix.
    pub(crate) fn wrong_package_name(&self, toc: &Path, key: &[u8; 32]) -> Result<bool, String> {
        self.wrong_among(toc, key, &Names::new())
    }

    /// The same with the names of the mod (as container 0) that were read from these very files before.
    pub(crate) fn wrong_among(&self, toc: &Path, key: &[u8; 32], known: &Names) -> Result<bool, String> {
        let mut packed = Container::open(toc, key)?;
        let files = packed.files().ok_or("Could not read the package list")?;
        packed.hold_tables().ok_or("Could not read the package tables")?;
        let _open = (Borrowed::new(&self.containers), Borrowed::new(std::slice::from_ref(&packed)));
        let wrong = |file: &ContainerFile| -> Result<bool, String> {
            let path = &file.raw;
            if !numbered_package(path) { return Ok(false); }
            let Some(&(at, entry)) = self.packages.get(&hashed(&lookup_key(path))) else { return Ok(false) };
            let game = &self.containers[at as usize];
            let bad = || format!("Could not check the package name of {path}");
            if game.chunk_id(entry).ok_or_else(bad)? != packed.chunk_id(file.entry).ok_or_else(bad)? {
                return Err(bad());
            }
            let name = |c: &Container, e| {
                let prefix = c.read_entry_range(e, 0, c.entry_len(e)?.min(65536), key)?;
                let len = header_len(&prefix)? as u64;
                if len <= prefix.len() as u64 { package_name(&prefix) }
                else { package_name(&c.read_entry_range(e, 0, len, key)?) }
            };
            let own = known.get(&(0, file.entry)).cloned().or_else(|| name(&packed, file.entry)).ok_or_else(bad)?;
            let names = || self.names.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(stock) = names().get(&(at, entry)) { return Ok(own != *stock); }
            let stock = name(game, entry).ok_or_else(bad)?;
            Ok(own != *names().entry((at, entry)).or_insert(stock))
        };
        use rayon::prelude::*;
        // the first in the list that is wrong or unread answers, whichever thread was done first
        let answer = files.par_iter().map(wrong).find_first(|r| !matches!(r, Ok(false))).unwrap_or(Ok(false));
        if !packed.unchanged() { return Err("The container changed while checking package names".into()); }
        answer
    }

    /// A chunk by id, from the last container that holds it.
    pub(crate) fn chunk(&self, id: &ChunkId, key: &[u8; 32]) -> Option<Vec<u8>> {
        for c in self.containers.iter().rev() {
            // a newer container whose ids cannot be read gives None, never an older copy of the chunk
            if let Some(&e) = c.ids()?.get(id) {
                return c.read_entry(e, key);
            }
        }
        None
    }

    /// A texture as a PNG, None when it is not there or its layout is not one texture() proves.
    pub(crate) fn png(&self, path: &str, key: &[u8; 32]) -> Option<Vec<u8>> {
        texture_png(&self.package(path, key)?)
    }

    /// The packages a package imports, as written (/Game/...), None when it is not there or not read.
    pub(crate) fn imports(&self, path: &str, key: &[u8; 32]) -> Option<Vec<String>> {
        // the whole package, so a package damaged past its header gives None here as it does to package()
        package_imports(&self.package(path, key)?)
    }
}

/// A UE 5.3 zen package summary: five fields, then seven offsets, the last ImportedPackageNamesOffset.
const SUMMARY: usize = 52;

pub(crate) fn numbered_package(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(stem, ext)| ext.eq_ignore_ascii_case("uasset")
        && stem.rsplit_once('_').is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())))
}

pub(crate) fn package_name(pkg: &[u8]) -> Option<(String, u32)> {
    let names = package_names(pkg)?;
    // A non-local map kind sets the high bits, so it cannot resolve in this map.
    Some((names.get(u32_at(pkg, 8)? as usize)?.to_ascii_lowercase(), u32_at(pkg, 12)?))
}

/// A zen package's name map, None when the header is not the one checked here.
pub(crate) fn package_names(pkg: &[u8]) -> Option<Vec<String>> {
    let header = u32_at(pkg, 4)? as usize;
    if u32_at(pkg, 0)? != 0 || header < SUMMARY || header > pkg.len() {
        return None; // versioning info is only written by uncooked packages
    }
    let mut o = SUMMARY;
    let names = name_batch(&pkg[..header], &mut o)?;
    // the package's own name is an entry of its name map (its top two bits are the name's kind)
    let own = (u32_at(pkg, 8)? & 0x3fff_ffff) as usize;
    (own < names.len()).then_some(names)
}

/// The packages a zen package imports, as written (/Game/... or /Script/...), None when the header is not the one checked.
pub(crate) fn package_imports(pkg: &[u8]) -> Option<Vec<String>> {
    package_names(pkg)?;
    let header = u32_at(pkg, 4)? as usize;
    let at = u32_at(pkg, 48)? as usize;
    if at < SUMMARY || at > header {
        return None;
    }
    let block = &pkg[..header];
    let mut o = at;
    let names = name_batch(block, &mut o)?;
    let mut out = Vec::with_capacity(names.len());
    for name in names {
        let number = u32_at(block, o)?;
        o += 4;
        out.push(if number == 0 { name } else { format!("{name}_{}", number - 1) });
    }
    Some(out)
}

/// A name batch: count, string bytes, hash version, hashes, big-endian headers (UTF-16 flag and length), strings.
fn name_batch(b: &[u8], o: &mut usize) -> Option<Vec<String>> {
    let count = u32_at(b, *o)? as usize;
    *o += 4;
    if count == 0 {
        return Some(Vec::new());
    }
    let bytes = u32_at(b, *o)? as usize;
    *o += 4 + 8; // and the hash version
    let headers_at = o.checked_add(count.checked_mul(8)?)?;
    let strings_at = headers_at.checked_add(count.checked_mul(2)?)?;
    let end = strings_at.checked_add(bytes)?;
    let headers = b.get(headers_at..strings_at)?;
    let strings = b.get(strings_at..end)?;
    let mut out = Vec::with_capacity(count);
    let mut s = 0usize;
    for h in headers.as_chunks::<2>().0 {
        let (wide, len) = (h[0] & 0x80 != 0, ((h[0] as usize & 0x7f) << 8) | h[1] as usize);
        if wide {
            let w: Vec<u16> = strings.get(s..s + len * 2)?.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
            out.push(String::from_utf16(&w).ok()?);
            s += len * 2;
        } else {
            out.push(strings.get(s..s + len)?.iter().map(|&b| b as char).collect()); // Latin-1
            s += len;
        }
    }
    *o = end;
    Some(out)
}

/// Width, height, and RGBA of an inline first mip, checked by the sizes repeated after it, so another layout gives None.
pub(crate) fn texture(pkg: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    streamed_texture(pkg, |_| None)
}

/// texture() of a first mip that may lie outside the package, which `bulk` then gives by its place in the bulk data map.
pub(crate) fn streamed_texture(pkg: &[u8], bulk: impl Fn(usize) -> Option<Vec<u8>>) -> Option<(usize, usize, Vec<u8>)> {
    // a package of more than one texture: which one is the picture is not proved here
    if pkg.windows(4).filter(|w| *w == b"\0PF_").count() > 1 {
        return None;
    }
    for (name, block) in [("PF_BC7", 16), ("PF_DXT5", 16), ("PF_DXT1", 8), ("PF_B8G8R8A8", 0)] {
        let mut tag = i32::try_from(name.len() + 1).ok()?.to_le_bytes().to_vec();
        tag.extend_from_slice(name.as_bytes());
        tag.push(0);
        let Some(p) = pkg.windows(tag.len()).position(|w| w == tag) else { continue };
        let (w, h, packed) = (u32_at(pkg, p.checked_sub(12)?)? as usize, u32_at(pkg, p - 8)? as usize, u32_at(pkg, p - 4)?);
        if w == 0 || h == 0 || w > 8192 || h > 8192 {
            return None;
        }
        let mut q = p + tag.len();
        if packed & (1 << 30) != 0 {
            q += 8; // its optional data: ExtData, NumMipsInTail
        }
        let (first, mips) = (u32_at(pkg, q)?, u32_at(pkg, q + 4)?);
        if first != 0 || mips == 0 {
            return None;
        }
        let size = if block == 0 { w * h * 4 } else { w.div_ceil(4) * h.div_ceil(4) * block };
        let data = q + 12; // past the mip's bulk data index
        let sizes = |at: usize| u32_at(pkg, at).is_some_and(|v| v as usize == w) && u32_at(pkg, at + 4).is_some_and(|v| v as usize == h) && u32_at(pkg, at + 8) == Some(1);
        if sizes(data + size) {
            return Some((w, h, decode(name, block, &pkg[data..data + size], w, h)?));
        }
        let src = sizes(data).then(|| bulk(u32_at(pkg, q + 8)? as usize)).flatten().filter(|b| b.len() == size)?;
        return Some((w, h, decode(name, block, &src, w, h)?));
    }
    None
}

/// Pixel rows per parallel decode task: 4-row block bands are independent, so the result matches a serial decode.
const BAND_ROWS: usize = 64;

/// A texture's first mip as RGBA, `block` bytes per 4x4 block or 0 for plain BGRA.
fn decode(format: &str, block: usize, src: &[u8], w: usize, h: usize) -> Option<Vec<u8>> {
    use rayon::prelude::*;
    let mut rgba = vec![0u8; w * h * 4];
    let band_src = if block == 0 { w * 4 * BAND_ROWS } else { w.div_ceil(4) * block * BAND_ROWS / 4 };
    let ok = rgba.par_chunks_mut(w * 4 * BAND_ROWS).zip(src.par_chunks(band_src)).all(|(dest, src)| {
        let rows = dest.len() / (w * 4);
        let mut px = vec![0u32; w * rows];
        let ok = match format {
            "PF_BC7" => texture2ddecoder::decode_bc7(src, w, rows, &mut px).is_ok(),
            "PF_DXT5" => texture2ddecoder::decode_bc3(src, w, rows, &mut px).is_ok(),
            "PF_DXT1" => texture2ddecoder::decode_bc1(src, w, rows, &mut px).is_ok(),
            _ => { px.iter_mut().zip(src.as_chunks::<4>().0).for_each(|(p, c)| *p = u32::from_le_bytes(*c)); true }
        };
        // texture2ddecoder writes each pixel as a little-endian BGRA u32
        for (d, p) in dest.as_chunks_mut::<4>().0.iter_mut().zip(&px) {
            let [b, g, r, a] = p.to_le_bytes();
            *d = [r, g, b, a];
        }
        ok
    });
    ok.then_some(rgba)
}

/// texture() as a PNG.
pub(crate) fn texture_png(pkg: &[u8]) -> Option<Vec<u8>> {
    png_of(texture(pkg)?)
}

pub(crate) fn png_of((w, h, rgba): (usize, usize, Vec<u8>)) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, u32::try_from(w).ok()?, u32::try_from(h).ok()?);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    enc.write_header().ok()?.write_image_data(&rgba).ok()?;
    Some(out)
}

/// The Oodle builds UAssetTool loads (uassettool-patches/0016): no other file is ever loaded.
const OODLE_SHA256: [&str; 2] = [
    "6f5d41a7892ea6b2db420f2458dad2f84a63901c9a93ce9497337b16c195f457", // go-oodle v0.2.3-files
    "19452ae1abae65e1305d3818354d4fae7b1200294322f0d9c6d5ddeb7bd9f978", // as FModel and the preview kit ship it
];
const OODLE_DLL: &str = "oo2core_9_win64.dll";

type Decompress = unsafe extern "system" fn(*const u8, usize, *mut u8, usize, u32, u32, u32, u64, usize, u64, u64, *mut u8, usize, u32) -> isize;

/// The per-user copy, where this app and UAssetTool each leave one they fetched.
pub(crate) fn oodle_home() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|local| Path::new(&local).join("UAssetTool").join(OODLE_DLL))
}

/// Where UAssetTool keeps its Oodle: beside this app, its per-user folder, and its own unpacked copy.
fn oodle_files() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join(OODLE_DLL))).into_iter().collect();
    out.extend(oodle_home());
    let unpacked = std::env::temp_dir().join(".net").join("UAssetTool");
    out.extend(std::fs::read_dir(unpacked).into_iter().flatten().flatten().map(|e| e.path().join(OODLE_DLL)));
    out
}

pub(crate) fn verified_oodle() -> Option<PathBuf> {
    oodle_files().into_iter().find(|path| known_oodle(path))
}

fn known_oodle(path: &Path) -> bool {
    std::fs::read(path).is_ok_and(|bytes| pinned_oodle(&bytes))
}

pub(crate) fn pinned_oodle(bytes: &[u8]) -> bool {
    use sha2::{Digest, Sha256};
    let hash: String = Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect();
    OODLE_SHA256.contains(&hash.as_str())
}

fn load_oodle() -> Option<Decompress> {
    // SAFETY: the export's signature as UAssetTool calls it
    oodle_export(c"OodleLZ_Decompress").map(|f| unsafe { std::mem::transmute::<*mut std::ffi::c_void, Decompress>(f) })
}

type Compress = unsafe extern "system" fn(i32, *const u8, isize, *mut u8, i32, usize, usize, usize, usize, isize) -> isize;

/// One block packed as the updater's containers are: Kraken at Normal. None when no pinned Oodle is found or it fails.
pub(crate) fn oodle_compress(raw: &[u8]) -> Option<Vec<u8>> {
    if raw.is_empty() || raw.len() > 0x20000 {
        return None;
    }
    static OODLE: OnceLock<Compress> = OnceLock::new();
    let f = match OODLE.get() {
        Some(f) => *f,
        None => {
            let f = oodle_export(c"OodleLZ_Compress")?;
            // SAFETY: the export's signature as UAssetTool declares it
            *OODLE.get_or_init(|| unsafe { std::mem::transmute::<*mut std::ffi::c_void, Compress>(f) })
        }
    };
    // a block is at most 128 KB, and Kraken never grows one by 64 KB
    let mut out = vec![0u8; raw.len() + 65536];
    // SAFETY: both buffers are live for the call, the output larger than Oodle writes for this input
    let n = unsafe { f(8, raw.as_ptr(), raw.len() as isize, out.as_mut_ptr(), 4, 0, 0, 0, 0, 0) };
    // a copy: callers keep every block of a pack at once, and each would hold on to its whole buffer
    out.get(..usize::try_from(n).ok().filter(|n| *n > 0)?).map(<[u8]>::to_vec)
}

fn oodle_export(name: &std::ffi::CStr) -> Option<*mut std::ffi::c_void> {
    loaded_export(name).or_else(|| crate::xtra_oodle::late().then(|| loaded_export(name)).flatten())
}

#[cfg(windows)]
fn loaded_export(name: &std::ffi::CStr) -> Option<*mut std::ffi::c_void> {
    use std::ffi::c_void;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(name: *const u16) -> *mut c_void;
        fn GetModuleFileNameW(module: *mut c_void, name: *mut u16, size: u32) -> u32;
        fn LoadLibraryW(name: *const u16) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    }
    let wide = |p: &std::ffi::OsStr| p.encode_wide().chain([0]).collect::<Vec<u16>>();
    // SAFETY: GetProcAddress on a module whose file has a pinned hash
    let export = |lib: *mut c_void| unsafe {
        let f = GetProcAddress(lib, name.as_ptr().cast());
        (!f.is_null()).then_some(f)
    };
    // SAFETY: a C wide string and a buffer of the size passed
    unsafe {
        let module = GetModuleHandleW(wide(OODLE_DLL.as_ref()).as_ptr()); // the copy UAssetTool loaded, if a pinned build
        if !module.is_null() {
            let mut name = vec![0u16; 1024];
            let n = GetModuleFileNameW(module, name.as_mut_ptr(), 1024) as usize;
            if n > 0 && n < name.len() && known_oodle(Path::new(&std::ffi::OsString::from_wide(&name[..n]))) {
                if let Some(f) = export(module) {
                    return Some(f);
                }
            }
        }
    }
    for path in oodle_files() {
        if !known_oodle(&path) {
            continue;
        }
        // SAFETY: a library with a pinned hash
        let lib = unsafe { LoadLibraryW(wide(path.as_os_str()).as_ptr()) };
        if lib.is_null() {
            continue;
        }
        if let Some(f) = export(lib) {
            return Some(f);
        }
    }
    None
}

#[cfg(not(windows))]
fn loaded_export(_: &std::ffi::CStr) -> Option<*mut std::ffi::c_void> {
    None
}

pub(crate) fn oodle(input: &[u8], output: &mut [u8]) -> Option<usize> {
    // only a found library is kept: UAssetTool can unpack its copy later, and the next read finds it
    static OODLE: OnceLock<Decompress> = OnceLock::new();
    let f = match OODLE.get() {
        Some(f) => *f,
        None => {
            let found = load_oodle()?;
            *OODLE.get_or_init(|| found)
        }
    };
    // SAFETY: both buffers are live for the call and their lengths are the ones passed
    let n = unsafe { f(input.as_ptr(), input.len(), output.as_mut_ptr(), output.len(), 1, 1, 0, 0, 0, 0, 0, std::ptr::null_mut(), 0, 3) };
    usize::try_from(n).ok()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn bc7_package(w: usize, h: usize, trailer_w: u32) -> Vec<u8> {
        let mut b = vec![0xAB; 20];
        b.extend((w as u32).to_le_bytes());
        b.extend((h as u32).to_le_bytes());
        b.extend(1u32.to_le_bytes());
        b.extend(7i32.to_le_bytes());
        b.extend(b"PF_BC7\0");
        b.extend([0u32, 1, 0].iter().flat_map(|v| v.to_le_bytes()));
        b.extend(std::iter::repeat_n(0u8, w.div_ceil(4) * h.div_ceil(4) * 16));
        b.extend([trailer_w, h as u32, 1].iter().flat_map(|v| v.to_le_bytes()));
        b
    }

    #[test]
    fn a_first_mip_outside_its_package_is_asked_for() {
        let whole = bc7_package(8, 4, 8);
        let (data, size) = (whole.len() - 12 - 32, 32);
        let mut b = whole.clone();
        b.drain(data..data + size);
        b[data - 4] = 3;
        let asked = std::cell::Cell::new(0);
        let give = |n: usize| { asked.set(n); Some(whole[data..data + size].to_vec()) };
        assert_eq!(streamed_texture(&b, give), texture(&whole));
        assert_eq!(asked.get(), 3);
        assert!(texture(&b).is_none() && streamed_texture(&b, |_| Some(vec![0; 16])).is_none());
    }

    #[test]
    fn a_container_kept_open_reads_the_same_and_a_replaced_one_is_told() {
        use crate::xtra_container_write::{chunk_id, write, Chunk, PACKAGE_DATA};
        let (tmp, key) = (tempfile::tempdir().unwrap(), [0; 32]);
        let toc = tmp.path().join("m_P.utoc");
        let data = |i: u64| (0..100_000 * (i % 3) + 50).map(|n| (n * (i + 3) % 251) as u8).collect::<Vec<u8>>();
        let put = |all: std::ops::Range<u64>| write(&toc, &all.map(|i| Chunk { id: chunk_id(i, PACKAGE_DATA), path: Some(format!("Marvel/Content/F{i}.uasset")), data: data(i), store: None }).collect::<Vec<_>>(), &|_| None).unwrap();
        put(0..40);
        let c = Container::open(&toc, &key).unwrap();
        let (was, open) = (generation(&toc).unwrap(), c.keep_open().unwrap());
        std::thread::scope(|s| {
            for _ in 0..11 {
                s.spawn(|| for e in 0..40 {
                    let whole = c.read_entry(e, &key).unwrap();
                    assert_eq!((open.read_entry(e, &key).as_ref(), open.entry_len(e), open.chunk_id(e)), (Some(&whole), c.entry_len(e), c.chunk_id(e)));
                    assert_eq!(open.read_entry_range(e, 7, 40, &key).unwrap(), whole[7..47]);
                });
            }
        });
        assert!(open.read_entry(40, &key).is_none() && open.read_entry_range(0, 40, 11, &key).is_none(), "past the end");
        // its handles do not keep another from taking its place
        drop(open);
        put(0..41);
        assert!(c.keep_open().is_none() && generation(&toc).unwrap() != was);
    }

    #[test]
    fn a_newer_patch_sorts_after_an_older_one_with_fewer_digits() {
        let older = numbers_padded("patch_-windows_1.1.9999999_p.utoc");
        assert!(older < numbers_padded("patch_-windows_1.1.10000000_p.utoc"));
        assert!(numbers_padded("pakchunk2-windows.utoc") < numbers_padded("pakchunk10-windows.utoc"));
    }

    #[test]
    fn a_texture_reads_only_when_its_repeated_size_matches() {
        assert!(texture(&bc7_package(8, 4, 8)).is_some_and(|(w, h, px)| w == 8 && h == 4 && px.len() == 8 * 4 * 4));
        assert!(texture(&bc7_package(8, 4, 9)).is_none(), "another layout: no picture rather than a wrong one");
        assert!(texture(b"no texture here").is_none());
        assert!(texture_png(&bc7_package(8, 4, 8)).is_some_and(|p| p.starts_with(b"\x89PNG")));
    }

    #[test]
    fn lookup_keys_match_game_object_and_raw_paths() {
        let raw = "../../../Marvel/Content/Marvel/UI/Textures/T_A.uasset";
        assert_eq!(lookup_key(raw), "/game/marvel/ui/textures/t_a");
        assert_eq!(lookup_key("/Game/Marvel/UI/Textures/T_A"), "/game/marvel/ui/textures/t_a");
        assert_eq!(lookup_key("/Game/Marvel/UI/Textures/T_A.T_A"), "/game/marvel/ui/textures/t_a");
        assert_eq!(lookup_key("../../../Marvel/Plugins/Fx/Content/N/NS_B.uasset"), "/fx/n/ns_b");
        assert_eq!(lookup_key("../../../Marvel/Content/Maps/M.umap"), "/game/maps/m");
        assert_eq!(lookup_key("Marvel/Content/Content/X.uasset"), lookup_key("/Game/Content/X"));
        assert_eq!(lookup_key("Marvel/Plugins/GameFeatures/Gf/Content/A.uasset"), "/gf/a");
        assert_eq!(lookup_key("Engine/Content/E.uasset"), "/engine/e");
        assert_eq!(lookup_key("/Fx/Content/A"), "/fx/content/a");
    }

    fn fstr(s: &str) -> Vec<u8> {
        let mut b = ((s.len() + 1) as i32).to_le_bytes().to_vec();
        b.extend(s.as_bytes());
        b.push(0);
        b
    }

    #[test]
    fn a_directory_index_lists_every_file_with_its_mount_point() {
        // root -> Marvel -> Content -> {a.uasset (entry 3)}, and Marvel -> b.ubulk (entry 5)
        let mut b = fstr("../../../");
        let dirs: [[u32; 4]; 3] = [[NONE, 1, NONE, NONE], [0, 2, NONE, 1], [1, NONE, NONE, 0]];
        b.extend(3u32.to_le_bytes());
        dirs.iter().flatten().for_each(|v| b.extend(v.to_le_bytes()));
        let files: [[u32; 3]; 2] = [[2, NONE, 3], [3, NONE, 5]];
        b.extend(2u32.to_le_bytes());
        files.iter().flatten().for_each(|v| b.extend(v.to_le_bytes()));
        b.extend(4u32.to_le_bytes());
        for s in ["Marvel", "Content", "a.uasset", "b.ubulk"] {
            b.extend(fstr(s));
        }
        let mut out = Vec::new();
        walk(&b, &mut |raw, e| out.push((raw.to_string(), e))).unwrap();
        out.sort();
        assert_eq!(out, [("Marvel/Content/a.uasset".to_string(), 3), ("Marvel/b.ubulk".to_string(), 5)]);
        // a directory listed as its own child is refused, not walked forever
        let mut looped = b.clone();
        looped[4 + 9 + 4 + 4..4 + 9 + 4 + 8].copy_from_slice(&0u32.to_le_bytes());
        assert!(walk(&looped, &mut |_, _| {}).is_none());

        // a plain index in a container marked encrypted is kept, an encrypted one is decrypted
        use aes::cipher::BlockEncrypt;
        let key = [7u8; 32];
        let mut padded = b.clone();
        padded.resize(b.len().div_ceil(16) * 16, 0);
        assert_eq!(plain_dir(padded.clone(), true, &key), padded);
        let mut sealed = padded.clone();
        let cipher = aes::Aes256::new((&key).into());
        sealed.as_chunks_mut::<16>().0.iter_mut().for_each(|c| cipher.encrypt_block(c.into()));
        assert_eq!(plain_dir(sealed, true, &key), padded);
    }

    fn batch(names: &[&str]) -> Vec<u8> {
        let mut b = (names.len() as u32).to_le_bytes().to_vec();
        b.extend((names.iter().map(|n| n.len()).sum::<usize>() as u32).to_le_bytes());
        b.extend(0xC1640000u64.to_le_bytes());
        names.iter().for_each(|_| b.extend(0u64.to_le_bytes()));
        names.iter().for_each(|n| b.extend((n.len() as u16).to_be_bytes()));
        names.iter().for_each(|n| b.extend(n.as_bytes()));
        b
    }

    #[test]
    fn displayed_suffix_does_not_identify_a_package_name() {
        let mut pkg = vec![0; SUMMARY];
        pkg.extend(batch(&["/Game/Curve_301", "/Game/Curve", "/game/CURVE"]));
        let len = pkg.len() as u32;
        pkg[4..8].copy_from_slice(&len.to_le_bytes());
        let mut name = |index: u32, number: u32| {
            pkg[8..12].copy_from_slice(&index.to_le_bytes());
            pkg[12..16].copy_from_slice(&number.to_le_bytes());
            package_name(&pkg)
        };
        assert_eq!(name(0, 0), Some(("/game/curve_301".into(), 0)));
        assert_ne!(name(0, 0), name(1, 302));
        assert_eq!(name(1, 302), name(2, 302));
        assert_eq!(name(1 | (1 << 30), 302), None);
        assert!(numbered_package("A/Curve_301.UASSET"));
        assert!(!numbered_package("A_1/Curve.uasset"));
    }

    #[test]
    fn a_zen_header_gives_its_names_and_imports() {
        let names = batch(&["/Game/A/NS_A", "NS_A"]);
        let imports_at = SUMMARY + names.len();
        let mut imports = batch(&["/Game/T/T_B", "/Script/Engine"]);
        imports.extend(0u32.to_le_bytes());
        imports.extend(3u32.to_le_bytes());
        let header = imports_at + imports.len();
        let mut pkg = vec![0u8; SUMMARY];
        pkg[4..8].copy_from_slice(&(header as u32).to_le_bytes());
        pkg[48..52].copy_from_slice(&(imports_at as u32).to_le_bytes());
        pkg.extend(names);
        pkg.extend(imports);
        pkg.extend([0xEE; 8]); // the exports
        assert_eq!(package_names(&pkg).unwrap(), ["/Game/A/NS_A", "NS_A"]);
        assert_eq!(package_imports(&pkg).unwrap(), ["/Game/T/T_B", "/Script/Engine_2"]);
        let mut versioned = pkg.clone();
        versioned[0] = 1;
        assert!(package_imports(&versioned).is_none(), "an uncooked header is not guessed at");
        assert!(package_imports(&pkg[..header - 3]).is_none());
    }

    #[test]
    fn a_hex_key_reads_only_at_full_length() {
        assert_eq!(key_from_hex(&"0a".repeat(32)), Some([10; 32]));
        assert!(key_from_hex("0a0b").is_none());
        assert!(key_from_hex(&"zz".repeat(32)).is_none());
    }

    /// A one-chunk container: the chunk stored (no compression) in blocks of `bs`, listed as Marvel/Content/a.uasset.
    pub(crate) struct Made {
        pub(crate) utoc: Vec<u8>,
        pub(crate) ucas: Vec<u8>,
    }

    const DATA_AT: usize = 144 + 12 + 10;
    type Damage = Box<dyn Fn(&mut Made)>;

    pub(crate) fn made(data: &[u8], bs: usize) -> Made {
        made_with(data, bs, None, 0)
    }

    /// made(), its blocks encrypted with `key` (each padded to 16 bytes) and `gap` bytes left between them.
    fn made_with(data: &[u8], bs: usize, key: Option<&[u8; 32]>, gap: usize) -> Made {
        let blocks = data.len().div_ceil(bs);
        let mut dir = fstr("../../../Marvel/Content/");
        dir.extend(1u32.to_le_bytes());
        [NONE, NONE, NONE, 0].iter().for_each(|v| dir.extend(v.to_le_bytes()));
        dir.extend(1u32.to_le_bytes());
        [0u32, NONE, 0].iter().for_each(|v| dir.extend(v.to_le_bytes()));
        dir.extend(1u32.to_le_bytes());
        dir.extend(fstr("a.uasset"));
        let mut h = vec![0u8; 144];
        h[..16].copy_from_slice(MAGIC);
        h[16] = 5;
        for (at, v) in [(20, 144u32), (24, 1), (28, blocks as u32), (32, 12), (44, bs as u32), (48, dir.len() as u32)] {
            h[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        h[80] = if key.is_some() { 8 | 2 } else { 8 };
        h[88..96].copy_from_slice(&u64::MAX.to_le_bytes());
        h.extend([1u8; 12]);
        h.extend(&0u64.to_be_bytes()[3..]);
        h.extend(&(data.len() as u64).to_be_bytes()[3..]);
        let mut ucas = Vec::new();
        for i in 0..blocks {
            let part = &data[i * bs..data.len().min((i + 1) * bs)];
            let n = part.len() as u64;
            h.extend(&(ucas.len() as u64).to_le_bytes()[..5]);
            h.extend(&n.to_le_bytes()[..3]);
            h.extend(&n.to_le_bytes()[..3]);
            h.push(0);
            let mut stored = part.to_vec();
            if let Some(key) = key {
                use aes::cipher::BlockEncrypt;
                stored.resize(part.len().div_ceil(16) * 16, 0);
                let cipher = aes::Aes256::new(key.into());
                stored.as_chunks_mut::<16>().0.iter_mut().for_each(|c| cipher.encrypt_block(c.into()));
            }
            ucas.extend(stored);
            ucas.extend(std::iter::repeat_n(0xEEu8, gap));
        }
        h.extend(dir);
        Made { utoc: h, ucas }
    }

    fn write(dir: &Path, m: &Made) -> PathBuf {
        let utoc = dir.join("t.utoc");
        std::fs::write(&utoc, &m.utoc).unwrap();
        std::fs::write(dir.join("t.ucas"), &m.ucas).unwrap();
        utoc
    }

    #[test]
    fn a_made_container_reads_by_path_entry_and_chunk() {
        let tmp = tempfile::tempdir().unwrap();
        let data: Vec<u8> = (0..150u8).collect();
        let utoc = write(tmp.path(), &made(&data, 64));
        let c = Container::open(&utoc, &[0; 32]).unwrap();
        assert_eq!(c.files().unwrap(), [ContainerFile { raw: "Marvel/Content/a.uasset".into(), entry: 0 }]);
        assert_eq!(c.read_entry(0, &[0; 32]).unwrap(), data);
        let index = Index::open([&utoc], &[0; 32]).unwrap();
        assert_eq!(index.package("/Game/a", &[0; 32]).unwrap(), data);
        assert_eq!(index.chunk(&[1; 12], &[0; 32]).unwrap(), data);
        assert!(index.chunk(&[2; 12], &[0; 32]).is_none());
    }

    #[test]
    fn tables_in_memory_give_the_same_chunks_without_the_file_and_a_replaced_one_is_told() {
        let data: Vec<u8> = (0..5000u32).map(|n| (n * 7 % 251) as u8).collect();
        for key in [None, Some([7u8; 32])] {
            let tmp = tempfile::tempdir().unwrap();
            let utoc = write(tmp.path(), &made_with(&data, 64, key.as_ref(), 3));
            let key = key.unwrap_or_default();
            let (plain, mut held) = (Container::open(&utoc, &key).unwrap(), Container::open(&utoc, &key).unwrap());
            held.hold_tables().unwrap();
            let id = held.toc_at(held.ids_at as u64, 12).unwrap();
            assert!(matches!(id, std::borrow::Cow::Borrowed(_)));
            assert_eq!(id.as_ref(), plain.toc_at(plain.ids_at as u64, 12).unwrap().as_ref());
            assert!(held.toc_at(held.ids_at as u64, usize::MAX).is_none());
            let _open = (Borrowed::new(std::slice::from_ref(&plain)), Borrowed::new(std::slice::from_ref(&held)));
            let all = |c: &Container| {
                let n = u32::try_from(c.unique_entries().unwrap()).unwrap();
                (0..=n).map(|e| (c.chunk_id(e), c.entry_len(e), c.holds(e), c.read_entry(e, &key), c.read_entry_range(e, 3, 40, &key))).collect::<Vec<_>>()
            };
            let was = all(&plain);
            assert!(was[0].3.is_some() && all(&held) == was);
            let toc_opened = |c: &Container| c.open.lock().unwrap().idle.contains_key(&None);
            assert_eq!((toc_opened(&plain), toc_opened(&held)), (true, false), "the tables come from memory");
            assert!(held.unchanged());
            rewrite(&utoc, &std::fs::read(&utoc).unwrap(), 5);
            assert!(!held.unchanged() && plain.read_entry(0, &key).is_none());
            // the .ucas is still checked at each read
            rewrite(&utoc.with_extension("ucas"), &std::fs::read(utoc.with_extension("ucas")).unwrap(), 5);
            assert!(held.read_entry(0, &key).is_none());
        }
    }

    #[test]
    fn files_stay_open_only_while_held_and_a_changed_one_is_still_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let data: Vec<u8> = (0..150u8).collect();
        let m = made(&data, 64);
        let utoc = write(tmp.path(), &m);
        let index = Arc::new(Index::open([&utoc], &[0; 32]).unwrap());
        let read = || index.package("/Game/a", &[0; 32]);
        let idle = || index.containers[0].open.lock().unwrap().idle.values().map(Vec::len).sum::<usize>();
        assert_eq!(read().unwrap(), data);
        assert_eq!(idle(), 0, "nobody holds it");
        let (first, second) = (Held::new(index.clone()), Held::new(index.clone()));
        assert_eq!(read().unwrap(), data);
        let kept = idle();
        assert!(kept > 0);
        assert_eq!(read().unwrap(), data);
        assert_eq!(idle(), kept, "the same handles serve the next read");
        drop(first);
        assert_eq!(idle(), kept, "one holder is left");
        rewrite(&tmp.path().join("t.ucas"), &m.ucas, 5);
        assert!(read().is_none(), "a part rewritten under an open handle");
        drop(second);
        assert_eq!(idle(), 0);
    }

    #[test]
    fn a_held_container_can_be_replaced_moved_and_deleted_and_the_new_one_is_another_generation() {
        let tmp = tempfile::tempdir().unwrap();
        let (old, new): (Vec<u8>, Vec<u8>) = ((0..150u8).collect(), (0..150u8).rev().collect());
        let utoc = write(tmp.path(), &made(&old, 64));
        let index = Arc::new(Index::open([&utoc], &[0; 32]).unwrap());
        let _held = Held::new(index.clone());
        let read = |i: &Index| i.package("/Game/a", &[0; 32]);
        assert_eq!(read(&index).unwrap(), old);
        assert!(index.containers[0].open.lock().unwrap().idle.len() > 1, "both files are open");
        let was = generation(&utoc).unwrap();
        let other = tmp.path().join("other");
        std::fs::create_dir(&other).unwrap();
        let next = write(&other, &made(&new, 64));
        // the same lengths, so only the time tells them apart
        for x in ["ucas", "utoc"] {
            rewrite(&next.with_extension(x), &std::fs::read(next.with_extension(x)).unwrap(), 5);
            std::fs::rename(next.with_extension(x), utoc.with_extension(x)).unwrap();
        }
        assert_ne!(generation(&utoc).unwrap(), was, "what is read ahead is asked for by the generation");
        assert_eq!(read(&Index::open([&utoc], &[0; 32]).unwrap()).unwrap(), new);
        let third = Arc::new(Index::open([&utoc], &[0; 32]).unwrap());
        let _third = Held::new(third.clone());
        assert_eq!(read(&third).unwrap(), new);
        std::fs::rename(&utoc, tmp.path().join("moved.utoc")).unwrap();
        std::fs::remove_file(utoc.with_extension("ucas")).unwrap();
        assert!(!utoc.exists() && !utoc.with_extension("ucas").exists());
    }

    #[test]
    fn many_blocks_read_whole_and_by_range_plain_encrypted_and_with_gaps() {
        let tmp = tempfile::tempdir().unwrap();
        let data: Vec<u8> = (0..5000u32).map(|i| (i * 7 % 251) as u8).collect();
        let key = [9u8; 32];
        for (k, gap) in [(None, 0), (None, 5), (Some(&key), 0), (Some(&key), 3)] {
            let m = made_with(&data, 64, k, gap);
            let utoc = write(tmp.path(), &m);
            let c = Container::open(&utoc, &key).unwrap();
            assert_eq!(c.read_entry(0, &key).unwrap(), data, "{gap}");
            assert_eq!(c.entry_len(0), Some(5000));
            assert_eq!(c.read_entry_range(0, 100, 1000, &key).unwrap(), &data[100..1100]);
            assert_eq!(c.read_entry_range(0, 4999, 1, &key).unwrap(), &data[4999..]);
            assert!(c.read_entry_range(0, 4999, 2, &key).is_none(), "past the end");
            assert!(c.read_entry_range(0, 0, 0, &key).is_none(), "empty");
            assert!(c.read_entry_range(1, 0, 1, &key).is_none(), "no such entry");
            // a damaged last block fails the whole read, but not a range that does not need it
            let mut damaged = Made { utoc: m.utoc.clone(), ucas: m.ucas.clone() };
            let last = DATA_AT + (data.len().div_ceil(64) - 1) * 12;
            damaged.utoc[last + 11] = 3;
            let c = Container::open(&write(tmp.path(), &damaged), &key).unwrap();
            assert!(c.read_entry(0, &key).is_none());
            assert_eq!(c.read_entry_range(0, 0, 640, &key).unwrap(), &data[..640]);
        }
    }

    #[test]
    fn imports_of_a_package_over_several_blocks_match_its_header() {
        let tmp = tempfile::tempdir().unwrap();
        let names = batch(&["/Game/A/NS_A", "NS_A"]);
        let imports_at = SUMMARY + names.len();
        let mut imports = batch(&["/Game/T/T_B", "/Script/Engine"]);
        imports.extend([0u8; 8]);
        let header = imports_at + imports.len();
        let mut pkg = vec![0u8; SUMMARY];
        pkg[4..8].copy_from_slice(&(header as u32).to_le_bytes());
        pkg[48..52].copy_from_slice(&(imports_at as u32).to_le_bytes());
        pkg.extend(names);
        pkg.extend(imports);
        pkg.extend((0..3000u32).map(|i| i as u8)); // the exports
        // a header longer than a block and shorter than one
        for bs in [64, 4096] {
            let utoc = write(tmp.path(), &made(&pkg, bs));
            let index = Index::open([&utoc], &[0; 32]).unwrap();
            assert_eq!(index.imports("/Game/a", &[0; 32]), package_imports(&pkg), "{bs}");
            assert_eq!(index.imports("/Game/a", &[0; 32]).unwrap(), ["/Game/T/T_B", "/Script/Engine"]);
        }
        // a header that claims more than the package holds
        let mut long = pkg.clone();
        long[4..8].copy_from_slice(&(pkg.len() as u32 + 1).to_le_bytes());
        let utoc = write(tmp.path(), &made(&long, 64));
        assert!(Index::open([&utoc], &[0; 32]).unwrap().imports("/Game/a", &[0; 32]).is_none());
    }

    #[test]
    fn the_game_index_opened_from_inside_rayon_work_is_one_shared_index() {
        use rayon::prelude::*;
        let tmp = tempfile::tempdir().unwrap();
        let data: Vec<u8> = (0..5000u32).map(|i| i as u8).collect();
        write(tmp.path(), &made(&data, 64));
        // its own slot: another test opening the shared game index from another folder would replace it midway
        let slot = (Mutex::new(None), Mutex::new(()));
        let game = || Index::game_in(&slot, tmp.path(), &[0; 32], false, &opened).unwrap();
        // many calls at once from rayon's own threads, while the index is opened on rayon too: none waits on itself
        let all: Vec<Arc<Index>> = (0..64).into_par_iter().map(|_| game()).collect();
        assert!(all.iter().all(|i| Arc::ptr_eq(i, &all[0])), "every caller holds the one index");
        assert!(Arc::ptr_eq(&game(), &all[0]), "and it is kept");
        assert_eq!(all[0].package("/Game/a", &[0; 32]).unwrap(), data);
    }

    #[test]
    fn callers_at_the_same_moment_share_one_open_of_the_game() {
        let tmp = tempfile::tempdir().unwrap();
        write(tmp.path(), &made(&[7; 300], 64));
        let (slot, opens) = ((Mutex::new(None), Mutex::new(())), std::sync::atomic::AtomicUsize::new(0));
        let slow = |utocs: &[PathBuf], key: &[u8; 32]| {
            opens.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(200));
            Index::open(utocs, key)
        };
        let all: Vec<Arc<Index>> = std::thread::scope(|s| {
            let calls: Vec<_> = (0..4).map(|_| s.spawn(|| Index::game_in(&slot, tmp.path(), &[0; 32], false, &slow).unwrap())).collect();
            calls.into_iter().map(|c| c.join().unwrap()).collect()
        });
        assert_eq!(opens.load(std::sync::atomic::Ordering::SeqCst), 1, "the others waited for the first open");
        assert!(all.iter().all(|i| Arc::ptr_eq(i, &all[0])));
    }

    /// Rewrites `path` with `bytes` and dates it `secs` seconds after the epoch, so a same-size rewrite is told apart.
    pub(crate) fn rewrite(path: &Path, bytes: &[u8], secs: u64) {
        std::fs::write(path, bytes).unwrap();
        let f = File::options().write(true).open(path).unwrap();
        f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs)).unwrap();
    }

    fn opened(utocs: &[PathBuf], key: &[u8; 32]) -> Result<Index, String> {
        Index::open(utocs, key)
    }

    #[test]
    fn a_loose_mod_cannot_supply_the_stock_reference() {
        let tmp = tempfile::tempdir().unwrap();
        for (stem, bytes) in [("Patch_-Windows_1_P", b"original"), ("zz_Mod_9999999_P", b"override")] {
            let mut fixture = made(bytes, 64);
            if bytes == b"original" {
                fixture.utoc[80] |= 4;
                // One signed block, empty signature fields followed by a 20-byte block hash.
                fixture.utoc.splice(DATA_AT + 12..DATA_AT + 12, [0; 24]);
            }
            let toc = write(tmp.path(), &fixture);
            for ext in ["utoc", "ucas"] {
                std::fs::rename(toc.with_extension(ext), tmp.path().join(format!("{stem}.{ext}"))).unwrap();
            }
        }
        assert_eq!(Index::game(tmp.path(), &[0; 32]).unwrap().package("/Game/a", &[0; 32]).unwrap(), b"override");
        let before = crate::xtra_vfx::build_hash(tmp.path()).unwrap();
        let loose = tmp.path().join("zz_Mod_9999999_P.utoc");
        let mut incomplete = std::fs::read(&loose).unwrap();
        incomplete[52..56].copy_from_slice(&2u32.to_le_bytes());
        incomplete.push(0);
        std::fs::write(&loose, incomplete).unwrap();
        assert!(game_generation(tmp.path(), false).is_err());
        assert_eq!(crate::xtra_vfx::build_hash(tmp.path()), Some(before));
        assert_eq!(Index::stock(tmp.path(), &[0; 32]).unwrap().package("/Game/a", &[0; 32]).unwrap(), b"original");
        std::fs::write(loose.with_file_name("Patch_-Windows_9999999_P_s1.ucas"), b"part").unwrap();
        for ext in ["utoc", "ucas"] {
            std::fs::rename(tmp.path().join(format!("zz_Mod_9999999_P.{ext}")), tmp.path().join(format!("Patch_-Windows_9999999_P.{ext}"))).unwrap();
        }
        assert!(Index::stock(tmp.path(), &[0; 32]).is_err_and(|e| e.contains("unsigned")));
    }

    #[test]
    fn a_game_index_follows_a_same_size_payload_or_part_change() {
        let tmp = tempfile::tempdir().unwrap();
        let slot = (Mutex::new(None), Mutex::new(()));
        let (one, two): (Vec<u8>, Vec<u8>) = ((0..150u8).collect(), (0..150u8).rev().collect());
        let utoc = write(tmp.path(), &made(&one, 64));
        let first = Index::game_in(&slot, tmp.path(), &[0; 32], false, &opened).unwrap();
        assert_eq!(first.package("/Game/a", &[0; 32]).unwrap(), one);
        assert!(Arc::ptr_eq(&first, &Index::game_in(&slot, tmp.path(), &[0; 32], false, &opened).unwrap()), "unchanged: kept");
        // the same .utoc, a .ucas of the same size with other bytes
        rewrite(&utoc.with_extension("ucas"), &made(&two, 64).ucas, 1_000_000);
        let second = Index::game_in(&slot, tmp.path(), &[0; 32], false, &opened).unwrap();
        assert!(!Arc::ptr_eq(&first, &second) && first.generation() != second.generation(), "a new payload is a new index");
        assert_eq!(second.package("/Game/a", &[0; 32]).unwrap(), two, "and reads the new bytes");
        assert!(first.package("/Game/a", &[0; 32]).is_none(), "the old one never reads the new payload as its own");
        rewrite(&tmp.path().join("t_s1.ucas"), b"part", 1_000_000);
        assert!(!Arc::ptr_eq(&second, &Index::game_in(&slot, tmp.path(), &[0; 32], false, &opened).unwrap()), "a part that came is a new index");
    }

    #[test]
    fn a_game_container_without_its_payload_fails_the_game_index() {
        let tmp = tempfile::tempdir().unwrap();
        let slot = (Mutex::new(None), Mutex::new(()));
        write(tmp.path(), &made(&[1, 2, 3], 64));
        std::fs::write(tmp.path().join("pakchunk9-Windows.utoc"), made(&[4, 5, 6], 64).utoc).unwrap();
        let e = Index::game_in(&slot, tmp.path(), &[0; 32], false, &opened).err().expect("never an index without pakchunk9");
        assert!(e.contains("pakchunk9-Windows.utoc"), "{e}");
        std::fs::write(tmp.path().join("pakchunk9-Windows.ucas"), made(&[4, 5, 6], 64).ucas).unwrap();
        assert_eq!(Index::game_in(&slot, tmp.path(), &[0; 32], false, &opened).unwrap().containers().len(), 2);
    }

    #[test]
    fn a_half_copied_mod_in_paks_neither_fails_the_game_index_nor_goes_unseen() {
        let tmp = tempfile::tempdir().unwrap();
        let slot = (Mutex::new(None), Mutex::new(()));
        write(tmp.path(), &made(&[1, 2, 3], 64));
        std::fs::write(tmp.path().join("z_mod_P.utoc"), made(&[4, 5, 6], 64).utoc).unwrap();
        let first = Index::game_in(&slot, tmp.path(), &[0; 32], false, &opened).unwrap();
        assert_eq!(first.containers().len(), 1);
        let key = generation_hash(&game_stamps(tmp.path()));
        std::fs::write(tmp.path().join("z_mod_P.ucas"), made(&[4, 5, 6], 64).ucas).unwrap();
        assert_ne!(generation_hash(&game_stamps(tmp.path())), key, "the KO cache key moves when its .ucas lands");
        assert_eq!(Index::game_in(&slot, tmp.path(), &[0; 32], false, &opened).unwrap().containers().len(), 2);
    }

    #[test]
    fn a_game_index_opened_while_its_files_changed_is_never_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let slot = (Mutex::new(None), Mutex::new(()));
        let (one, two): (Vec<u8>, Vec<u8>) = ((0..150u8).collect(), (0..150u8).rev().collect());
        let ucas = write(tmp.path(), &made(&one, 64)).with_extension("ucas");
        // an older call: the files change while it opens them, and it finishes after the newer call below
        let older = |utocs: &[PathBuf], key: &[u8; 32]| {
            let index = Index::open(utocs, key);
            rewrite(&ucas, &made(&two, 64).ucas, 2_000_000);
            index
        };
        assert!(Index::game_in(&slot, tmp.path(), &[0; 32], false, &older).is_err(), "not handed out");
        assert!(slot.0.lock().unwrap().is_none(), "nor kept");
        let newer = Index::game_in(&slot, tmp.path(), &[0; 32], false, &opened).unwrap();
        assert_eq!(newer.package("/Game/a", &[0; 32]).unwrap(), two);
        assert!(Arc::ptr_eq(&newer, &Index::game_in(&slot, tmp.path(), &[0; 32], false, &opened).unwrap()));
    }

    /// A fixed-seed xorshift, so the random tests run the same every time.
    fn next(s: &mut u64) -> u64 {
        *s ^= *s << 13;
        *s ^= *s >> 7;
        *s ^= *s << 17;
        *s
    }

    #[test]
    fn bands_decode_to_the_same_pixels_as_the_whole_picture() {
        let mut seed = 0x1234_5678_9abc_def0u64;
        for (w, h) in [(4usize, 4usize), (1, 1), (70, 133), (256, 64), (13, 300), (128, 65), (64, 128)] {
            for (name, block) in [("PF_BC7", 16), ("PF_DXT5", 16), ("PF_DXT1", 8), ("PF_B8G8R8A8", 0)] {
                let size = if block == 0 { w * h * 4 } else { w.div_ceil(4) * h.div_ceil(4) * block };
                let src: Vec<u8> = (0..size).map(|_| next(&mut seed) as u8).collect();
                let mut px = vec![0u32; w * h];
                let ok = match name {
                    "PF_BC7" => texture2ddecoder::decode_bc7(&src, w, h, &mut px).is_ok(),
                    "PF_DXT5" => texture2ddecoder::decode_bc3(&src, w, h, &mut px).is_ok(),
                    "PF_DXT1" => texture2ddecoder::decode_bc1(&src, w, h, &mut px).is_ok(),
                    _ => { px.iter_mut().zip(src.as_chunks::<4>().0).for_each(|(p, c)| *p = u32::from_le_bytes(*c)); true }
                };
                let whole: Option<Vec<u8>> = ok.then(|| px.iter().flat_map(|p| { let [b, g, r, a] = p.to_le_bytes(); [r, g, b, a] }).collect());
                assert_eq!(decode(name, block, &src, w, h), whole, "{name} {w}x{h}");
            }
        }
    }

    /// lookup_key as it was before it was made faster, to check the faster one gives the same keys.
    fn lookup_key_reference(path: &str) -> String {
        let lower = path.replace('\\', "/").to_lowercase();
        let mut parts: Vec<&str> = Vec::new();
        for part in lower.split('/') {
            match part {
                ".." => { parts.pop(); }
                "" | "." => {}
                p => parts.push(p),
            }
        }
        let content = |from: usize| parts.iter().skip(from).position(|p| *p == "content").map(|c| c + from);
        let root = if path.starts_with('/') {
            None
        } else if parts.get(1) == Some(&"content") {
            Some((1, if parts[0] == "engine" { "engine" } else { "game" }))
        } else {
            parts.iter().position(|p| *p == "plugins").and_then(|p| content(p + 2)).map(|c| (c, parts[c - 1]))
        };
        if let Some((c, root)) = root {
            parts.splice(..=c, [root]);
        }
        let mut out = format!("/{}", parts.join("/"));
        for ext in [".uasset", ".umap"] {
            if out.ends_with(ext) {
                out.truncate(out.len() - ext.len());
                return out;
            }
        }
        if let Some(slash) = out.rfind('/') {
            if let Some(dot) = out[slash..].find('.') {
                out.truncate(slash + dot);
            }
        }
        out
    }

    #[test]
    fn faster_lookup_keys_are_the_same_keys() {
        let tokens = ["/", "\\", "..", ".", "Marvel", "Content", "content", "Plugins", "Engine", "Game", "Fx", "A.B", ".uasset",
            ".UMAP", ".umap", "x", "É", "İ", "ß", "Ω", "../", "T_A", " ", "ǅ"];
        let mut seed = 0xdead_beef_cafe_f00du64;
        for _ in 0..20_000 {
            let n = 1 + next(&mut seed) as usize % 12;
            let path: String = (0..n).map(|_| tokens[next(&mut seed) as usize % tokens.len()]).collect();
            assert_eq!(lookup_key(&path), lookup_key_reference(&path), "{path:?}");
            for raw in [format!("Marvel/Content/{path}.uasset"), format!("/Game/{path}"), format!("Marvel/Content/{path}.umap")] {
                assert_eq!(lookup_key(&raw), lookup_key_reference(&raw), "{raw:?}");
            }
        }
        for path in ["", "/", "..", "Marvel/Content", "/Game/A/B.B", "Engine/Content/E.uasset", "a\\b\\Content\\c.umap"] {
            assert_eq!(lookup_key(path), lookup_key_reference(path), "{path:?}");
        }
    }

    /// One random change to some bytes: flipped bytes, a field set to an edge value, a cut, or bytes put in.
    fn mutate(b: &mut Vec<u8>, seed: &mut u64) {
        if b.is_empty() {
            b.push(next(seed) as u8);
            return;
        }
        let at = next(seed) as usize % b.len();
        match next(seed) % 6 {
            0 => (0..1 + next(seed) % 8).for_each(|_| { let i = next(seed) as usize % b.len(); b[i] ^= 1 << (next(seed) % 8) }),
            1 | 2 => {
                // the header's fields are where damage does most, so it is picked more often
                let at = if next(seed) % 2 == 0 { (next(seed) as usize % 40) * 4 } else { at & !3 };
                let v = [0, 1, 12, 0x7fff_ffff, 0x8000_0000, u32::MAX, next(seed) as u32][next(seed) as usize % 7];
                if at + 4 <= b.len() {
                    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
                }
            }
            3 => b.truncate(at),
            4 => { let n = next(seed) as usize % 64; b.splice(at..at, (0..n).map(|_| next(seed) as u8)); }
            _ => b[at] = next(seed) as u8,
        }
    }

    /// Everything the reader does with a container, on one that may be damaged: it may fail, but never panic.
    fn exercise(utoc: &Path, key: &[u8; 32], seed: &mut u64) {
        if let Ok(c) = Container::open(utoc, key) {
            let files = c.files();
            let mut entries: Vec<u32> = (0..c.entries.min(4) as u32).collect();
            entries.extend(files.iter().flatten().take(4).map(|f| f.entry));
            if c.entries > 0 {
                entries.extend((0..4).map(|_| (next(seed) % c.entries as u64) as u32));
            }
            for e in entries {
                let _ = c.read_entry(e, key);
                let _ = c.read_entry_range(e, next(seed) % 256, 1 + next(seed) % 256, key);
                let _ = c.chunk_id(e).map(|id| c.entry_of(&id));
            }
        }
        if let Ok(index) = Index::open([utoc], key) {
            let raws: Vec<String> = index.containers().iter().flat_map(|c| c.files().unwrap_or_default()).take(8).map(|f| f.raw).collect();
            for raw in raws.iter().map(String::as_str).chain(["/Game/a"]) {
                let _ = (index.has(raw), index.png(raw, key), index.imports(raw, key));
            }
            let _ = index.chunk(&[1; 12], key);
        }
    }

    #[test]
    fn mutated_containers_and_packages_fail_without_a_panic() {
        let tmp = tempfile::tempdir().unwrap();
        let key = [3u8; 32];
        let data: Vec<u8> = (0..3000u32).map(|i| (i * 13 % 256) as u8).collect();
        let bases = [made_with(&data, 64, None, 0), made_with(&data, 64, Some(&key), 7), made(&data, 1024)];
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        for round in 0..900 {
            let base = &bases[round % bases.len()];
            let mut m = Made { utoc: base.utoc.clone(), ucas: base.ucas.clone() };
            for _ in 0..1 + next(&mut seed) % 3 {
                mutate(&mut m.utoc, &mut seed);
            }
            if next(&mut seed) % 4 == 0 {
                mutate(&mut m.ucas, &mut seed);
            }
            exercise(&write(tmp.path(), &m), &key, &mut seed);
        }
        // the package readers, on damaged headers and textures
        let names = batch(&["/Game/A/NS_A", "NS_A"]);
        let mut pkg = vec![0u8; SUMMARY];
        let header = SUMMARY + names.len() + batch(&["/Game/T"]).len() + 4;
        pkg[4..8].copy_from_slice(&(header as u32).to_le_bytes());
        pkg[48..52].copy_from_slice(&((SUMMARY + names.len()) as u32).to_le_bytes());
        pkg.extend(names);
        pkg.extend(batch(&["/Game/T"]));
        pkg.extend([0u8; 4]);
        assert!(package_imports(&pkg).is_some());
        for base in [pkg, bc7_package(8, 8, 8), bc7_package(64, 4, 64)] {
            for _ in 0..2000 {
                let mut p = base.clone();
                for _ in 0..1 + next(&mut seed) % 3 {
                    mutate(&mut p, &mut seed);
                }
                let _ = (package_names(&p), package_imports(&p), texture_png(&p));
            }
        }
    }

    #[test]
    fn damaged_containers_give_none_or_an_error_never_a_panic() {
        let tmp = tempfile::tempdir().unwrap();
        let data: Vec<u8> = (0..150u8).collect();
        let good = made(&data, 64);
        let set = |m: &mut Made, at: usize, v: u32| m.utoc[at..at + 4].copy_from_slice(&v.to_le_bytes());
        // the tables themselves: open fails
        let cases: Vec<(&str, Damage)> = vec![
            ("cut-short header", Box::new(|m| m.utoc.truncate(100))),
            ("cut inside the block table", Box::new(|m| m.utoc.truncate(DATA_AT + 13))),
            ("wrong magic", Box::new(|m| m.utoc[0] = b'x')),
            ("version 0", Box::new(|m| m.utoc[16] = 0)),
            ("unknown version", Box::new(|m| m.utoc[16] = 99)),
            ("huge entry count", Box::new(move |m| set(m, 24, u32::MAX))),
            ("huge block count", Box::new(move |m| set(m, 28, u32::MAX))),
            ("huge directory", Box::new(move |m| set(m, 48, u32::MAX))),
            ("huge method table", Box::new(move |m| { set(m, 36, u32::MAX); set(m, 40, u32::MAX) })),
            ("zero block size", Box::new(move |m| set(m, 44, 0))),
        ];
        for (name, damage) in cases {
            let mut m = Made { utoc: good.utoc.clone(), ucas: good.ucas.clone() };
            damage(&mut m);
            assert!(Container::open(&write(tmp.path(), &m), &[0; 32]).is_err(), "{name}");
        }
        // the blocks: open works, the read gives None
        let block = |i: usize| DATA_AT + i * 12;
        let reads: Vec<(&str, Damage)> = vec![
            ("block larger than a block", Box::new(move |m| m.utoc[block(2) + 8..block(2) + 11].copy_from_slice(&[0xff, 0, 0]))),
            ("short middle block", Box::new(move |m| m.utoc[block(1) + 8..block(1) + 11].copy_from_slice(&[10, 0, 0]))),
            ("block past the .ucas end", Box::new(move |m| m.utoc[block(2)..block(2) + 5].copy_from_slice(&[0, 0, 0, 0, 8]))),
            ("cut-short .ucas", Box::new(|m| m.ucas.truncate(100))),
            ("stored size past the end", Box::new(move |m| m.utoc[block(2) + 5..block(2) + 8].copy_from_slice(&[0xff, 0xff, 0xff]))),
            ("unknown method", Box::new(move |m| m.utoc[block(0) + 11] = 3)),
            ("chunk longer than its blocks", Box::new(|m| m.utoc[144 + 12 + 5..144 + 12 + 10].copy_from_slice(&[0, 0, 0, 0x10, 0]))),
        ];
        for (name, damage) in reads {
            let mut m = Made { utoc: good.utoc.clone(), ucas: good.ucas.clone() };
            damage(&mut m);
            let c = Container::open(&write(tmp.path(), &m), &[0; 32]).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(c.read_entry(0, &[0; 32]).is_none(), "{name}");
        }
        // a container replaced after it was opened is not read at the old offsets
        let utoc = write(tmp.path(), &good);
        let c = Container::open(&utoc, &[0; 32]).unwrap();
        let mut longer = good.utoc.clone();
        longer.extend([0; 7]);
        std::fs::write(&utoc, longer).unwrap();
        assert!(c.read_entry(0, &[0; 32]).is_none(), "replaced file");
        assert!(c.read_entry(5, &[0; 32]).is_none(), "entry past the table");
        let utoc = write(tmp.path(), &good);
        let c = Container::open(&utoc, &[0; 32]).unwrap();
        std::fs::write(tmp.path().join("t.ucas"), [&good.ucas[..], &[0; 9]].concat()).unwrap();
        assert!(c.read_entry(0, &[0; 32]).is_none(), "replaced .ucas");
    }

    #[test]
    fn damaged_file_lists_are_refused_with_bounded_memory() {
        let index = |mount: &str, dirs: &[[u32; 4]], names: &[String]| {
            let mut b = fstr(mount);
            b.extend((dirs.len() as u32).to_le_bytes());
            dirs.iter().flatten().for_each(|v| b.extend(v.to_le_bytes()));
            b.extend(1u32.to_le_bytes());
            [0u32, NONE, 0].iter().for_each(|v| b.extend(v.to_le_bytes()));
            b.extend((names.len() as u32).to_le_bytes());
            names.iter().for_each(|n| b.extend(fstr(n)));
            b
        };
        let ok = |b: &[u8]| walk(b, &mut |_, _| {}).is_some();
        // a deep chain of folders builds a path past the limit
        let n = 400u32;
        let deep: Vec<[u32; 4]> = (0..n).map(|i| [if i == 0 { NONE } else { 0 }, if i + 1 < n { i + 1 } else { NONE }, NONE, if i + 1 == n { 0 } else { NONE }]).collect();
        assert!(!ok(&index("", &deep, &["folder".into()])), "deep chain");
        // many sibling folders with long names: the paths together pass the budget
        let wide: Vec<[u32; 4]> = (0..20_000u32).map(|i| match i {
            0 => [NONE, 1, NONE, NONE],
            _ => [0, NONE, if i + 1 < 20_000 { i + 1 } else { NONE }, NONE],
        }).collect();
        assert!(!ok(&index("", &wide, &["n".repeat(1000)])), "wide and long");
        // a folder listed twice, a child out of range, a long mount point, a string count past the end
        let twice = [[NONE, 1, NONE, NONE], [0, NONE, 1, NONE]];
        assert!(!ok(&index("", &twice, &["a".into()])), "folder listed twice");
        assert!(!ok(&index("", &[[NONE, 9, NONE, NONE]], &["a".into()])), "child out of range");
        assert!(!ok(&index(&"m/".repeat(600), &[[NONE, NONE, NONE, 0]], &["a".into()])), "long mount point");
        let mut cut = index("", &[[NONE, NONE, NONE, 0]], &["a".into()]);
        let at = cut.len() - fstr("a").len() - 4;
        cut[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(!ok(&cut), "string count past the end");
        assert!(ok(&index("", &[[NONE, NONE, NONE, 0]], &["a".into()])));
    }

    #[test]
    fn damaged_packages_give_none() {
        let mut huge = vec![0u8; SUMMARY];
        huge[4..8].copy_from_slice(&((SUMMARY + 8) as u32).to_le_bytes());
        huge.extend(u32::MAX.to_le_bytes());
        huge.extend(u32::MAX.to_le_bytes());
        assert!(package_names(&huge).is_none(), "huge name count");
        assert!(package_names(&[0u8; 10]).is_none(), "cut-short summary");
        let mut big = bc7_package(4, 4, 4);
        big[20..24].copy_from_slice(&8192u32.to_le_bytes());
        big[24..28].copy_from_slice(&8192u32.to_le_bytes());
        assert!(texture(&big).is_none(), "sizes past the data");
    }

    const PAKS: &str = r"C:\Program Files (x86)\Steam\steamapps\common\MarvelRivals\MarvelGame\Marvel\Content\Paks";

    fn game() -> Option<Arc<Index>> {
        if !Path::new(PAKS).is_dir() {
            eprintln!("no game at {PAKS}, skipped");
            return None;
        }
        Some(Index::game(Path::new(PAKS), &aes_key()).expect("the game's containers read"))
    }

    /// The first package under a folder whose name starts with a prefix, from the containers' own lists.
    fn first_package(index: &Index, under: &str, prefix: &str) -> Option<String> {
        index.containers().iter().rev().find_map(|c| c.files()?.into_iter().map(|f| f.raw).find(|r| {
            let k = lookup_key(r);
            k.starts_with(under) && k.rsplit('/').next().is_some_and(|n| n.starts_with(prefix)) && r.ends_with(".uasset")
        }))
    }

    #[test]
    #[ignore = "reads the installed game"]
    fn real_game_reads_a_texture_to_png() {
        let Some(index) = game() else { return };
        let mut done = 0;
        for c in index.containers().iter().rev() {
            for f in c.files().unwrap_or_default() {
                let k = lookup_key(&f.raw);
                if !k.starts_with("/game/marvel/ui/") || !k.rsplit('/').next().unwrap_or("").starts_with("t_") || !f.raw.ends_with(".uasset") {
                    continue;
                }
                if let Some(png) = index.png(&f.raw, &aes_key()) {
                    assert!(png.starts_with(b"\x89PNG"));
                    eprintln!("{k}: {} bytes of PNG", png.len());
                    done += 1;
                    if done == 3 {
                        return;
                    }
                }
            }
        }
        panic!("no UI texture read to PNG");
    }

    #[test]
    #[ignore = "reads the installed game"]
    fn real_game_reads_a_package_imports() {
        let Some(index) = game() else { return };
        let path = first_package(&index, "/game/marvel/vfx/", "ns_").expect("a Niagara system in the game");
        let pkg = index.package(&path, &aes_key()).expect("its package");
        let names = package_names(&pkg).expect("its name map");
        // the same bytes by chunk id
        let c = index.containers().iter().rev().find(|c| c.files().unwrap().iter().any(|f| f.raw == path)).unwrap();
        let entry = c.files().unwrap().into_iter().find(|f| f.raw == path).unwrap().entry;
        assert_eq!(index.chunk(&c.chunk_id(entry).unwrap(), &aes_key()).as_deref(), Some(&pkg[..]));
        let imports = index.imports(&path, &aes_key()).expect("its imports");
        eprintln!("{path}: {} names, imports {imports:?}", names.len());
        assert!(!names.is_empty());
        assert!(imports.iter().any(|i| i.starts_with("/Game/")) && imports.iter().all(|i| i.starts_with('/')));
        // every imported game package is one the containers hold, so the names and their numbers read right
        assert!(imports.iter().filter(|i| i.starts_with("/Game/")).all(|i| index.has(i)), "{imports:?}");
    }

    /// A UI texture's name (T_ or img_ under /Game/Marvel/UI).
    fn ui_texture(key: &str, raw: &str) -> bool {
        let name = key.rsplit('/').next().unwrap_or("");
        key.starts_with("/game/marvel/ui/") && (name.starts_with("t_") || name.starts_with("img_")) && raw.ends_with(".uasset")
    }

    /// Every container's file list in order and the PNG bytes of UI textures, as text: one line per file or picture.
    fn snapshot(index: &Index, pictures: usize) -> String {
        use sha2::{Digest, Sha256};
        let mut out = String::new();
        let mut ui = Vec::new();
        for c in index.containers() {
            out.push_str(&format!("# {}\n", c.utoc().file_name().unwrap().to_string_lossy()));
            for f in c.files().expect("a readable file list") {
                out.push_str(&format!("{}\t{}\n", f.raw, f.entry));
                let k = lookup_key(&f.raw);
                assert_eq!(k, lookup_key_reference(&f.raw), "{}", f.raw);
                if ui_texture(&k, &f.raw) {
                    ui.push(f.raw);
                }
            }
        }
        ui.sort();
        ui.dedup();
        let mut done = 0;
        for raw in ui {
            if let Some(png) = index.png(&raw, &aes_key()) {
                let hash: String = Sha256::digest(&png).iter().map(|b| format!("{b:02x}")).collect();
                out.push_str(&format!("png {raw}\t{}\t{hash}\n", png.len()));
                done += 1;
                if done == pictures {
                    break;
                }
            }
        }
        assert_eq!(done, pictures, "enough UI textures read to PNG");
        out
    }

    /// REPAKXTRA_SNAPSHOT_OUT writes the snapshot, REPAKXTRA_SNAPSHOT_BASE compares it with one written before.
    #[test]
    #[ignore = "reads the installed game"]
    fn real_game_lists_and_pictures_match_a_saved_snapshot() {
        let Some(index) = game() else { return };
        let now = snapshot(&index, 60);
        if let Some(out) = std::env::var_os("REPAKXTRA_SNAPSHOT_OUT") {
            std::fs::write(out, &now).unwrap();
        }
        if let Some(base) = std::env::var_os("REPAKXTRA_SNAPSHOT_BASE") {
            let was = std::fs::read_to_string(base).unwrap();
            let diff = was.lines().zip(now.lines()).find(|(a, b)| a != b);
            assert!(was == now, "{} lines before, {} now, first difference {diff:?}", was.lines().count(), now.lines().count());
        }
    }

    /// mutated_containers_and_packages_fail_without_a_panic on the game's own small containers, copied to a scratch folder.
    #[test]
    #[ignore = "reads the installed game"]
    fn real_game_mutated_containers_fail_without_a_panic() {
        if !Path::new(PAKS).is_dir() {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let key = aes_key();
        let mut seed = 0x0123_4567_89ab_cdefu64;
        for name in ["pakchunkMovies-Windows", "global", "pakchunkVFX-Windows"] {
            let utoc = std::fs::read(Path::new(PAKS).join(format!("{name}.utoc"))).unwrap();
            // the VFX container's .ucas is large: left out, so its reads fail at the file, and its tables are what is tried
            let ucas = if name.contains("VFX") { Vec::new() } else { std::fs::read(Path::new(PAKS).join(format!("{name}.ucas"))).unwrap() };
            let base = Made { utoc, ucas };
            assert!(Container::open(&write(tmp.path(), &base), &key).is_ok(), "{name} reads as copied");
            for _ in 0..150 {
                let mut m = Made { utoc: base.utoc.clone(), ucas: base.ucas.clone() };
                for _ in 0..1 + next(&mut seed) % 3 {
                    mutate(&mut m.utoc, &mut seed);
                }
                if next(&mut seed) % 4 == 0 {
                    mutate(&mut m.ucas, &mut seed);
                }
                exercise(&write(tmp.path(), &m), &key, &mut seed);
            }
        }
    }

    // benches print "BENCH <name> <ms>" for bench.ps1, each in a fresh process so the index opens cold
    fn bench_ms(name: &str, t: std::time::Instant) {
        eprintln!("BENCH {name} {:.3}", t.elapsed().as_secs_f64() * 1000.0);
    }

    /// UI textures that read to PNG, in a fixed order (the snapshot's).
    fn bench_ui(index: &Index) -> Vec<String> {
        let mut ui = Vec::new();
        for c in index.containers() {
            for f in c.files().unwrap() {
                let k = lookup_key(&f.raw);
                let name = k.rsplit('/').next().unwrap_or("");
                if k.starts_with("/game/marvel/ui/") && (name.starts_with("t_") || name.starts_with("img_")) && f.raw.ends_with(".uasset") {
                    ui.push(f.raw);
                }
            }
        }
        ui.sort();
        ui.dedup();
        ui
    }

    #[test]
    #[ignore = "bench: reads the installed game"]
    fn bench_game_open() {
        let t = std::time::Instant::now();
        let index = Index::game(Path::new(PAKS), &aes_key()).unwrap();
        bench_ms("game_open", t);
        assert!(index.containers().len() >= 25);
    }

    #[test]
    #[ignore = "bench: reads the installed game"]
    fn bench_list_files() {
        let index = Index::game(Path::new(PAKS), &aes_key()).unwrap();
        let t = std::time::Instant::now();
        let total: usize = index.containers().iter().map(|c| c.files().unwrap().len()).sum();
        bench_ms("list_files", t);
        assert!(total > 100_000);
    }

    #[test]
    #[ignore = "bench: reads the installed game"]
    fn bench_chunk_read() {
        // the largest package of the character container (tens of MB, about a thousand blocks)
        let index = Index::game(Path::new(PAKS), &aes_key()).unwrap();
        let c = index.containers().iter().find(|c| c.utoc().to_string_lossy().contains("pakchunkCharacter")).unwrap();
        let table = c.toc_at(c.offlen_at as u64, c.entries * 10).unwrap();
        let big = (0..c.entries).map(|e| (be(&table[e * 10 + 5..e * 10 + 10]), e)).filter(|(n, _)| *n <= 64 << 20).max().unwrap().1 as u32;
        let t = std::time::Instant::now();
        let data = c.read_entry(big, &aes_key()).unwrap();
        bench_ms("chunk_read", t);
        assert!(data.len() > 1 << 20);
    }

    #[test]
    #[ignore = "bench: reads the installed game"]
    fn bench_png_50() {
        let index = Index::game(Path::new(PAKS), &aes_key()).unwrap();
        let ui = bench_ui(&index);
        let t = std::time::Instant::now();
        let n = ui.iter().filter_map(|raw| index.png(raw, &aes_key())).take(50).count();
        bench_ms("png_50", t);
        assert_eq!(n, 50);
    }
    #[test]
    #[ignore = "reads the installed game, and UAssetTool"]
    fn real_game_lists_the_same_files_as_uasset_tool() {
        if !Path::new(PAKS).is_dir() {
            return;
        }
        for utoc in game_containers(Path::new(PAKS)) {
            let name = utoc.file_name().unwrap().to_string_lossy().to_string();
            let mut ours: Vec<String> = Container::open(&utoc, &aes_key()).unwrap().files().unwrap().into_iter().map(|f| f.raw).collect();
            let mut theirs = crate::utoc_utils::list_raw(&utoc).unwrap();
            ours.sort();
            theirs.sort();
            assert_eq!(ours.len(), theirs.len(), "{name}");
            assert!(ours == theirs, "{name}: first difference {:?}", ours.iter().zip(&theirs).find(|(a, b)| a != b));
        }
    }
}
