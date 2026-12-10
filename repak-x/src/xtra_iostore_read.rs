//! repakxtra: reads IoStore containers directly, and anything it cannot prove gives None so a caller falls back to UAssetTool.
#![allow(dead_code)] // a reader whose callers come one feature at a time

use std::collections::HashMap;
use std::fs::File;
use std::hash::{Hash, Hasher};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};

use aes::cipher::{BlockDecrypt, KeyInit};

const NONE: u32 = u32::MAX;
/// The longest path a container's file list may build (Unreal's are far shorter).
const MAX_PATH: usize = 1024;
const MAGIC: &[u8; 16] = b"-==--==--==--==-";

/// A chunk id as stored: id (8), index (2), padding (1), type (1).
pub(crate) type ChunkId = [u8; 12];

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

/// Base containers first, then patches oldest first, so a later one wins a path or chunk, as in the game.
pub(crate) fn game_containers(paks: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(paks).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("utoc")) && p.with_extension("ucas").is_file())
        .collect();
    all.sort_by_key(|p| {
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
    ucas: PathBuf,
    entries: usize,
    ids_at: usize,
    offlen_at: usize,
    blocks_at: usize,
    block_count: usize,
    block_size: u64,
    partition_size: u64,
    encrypted: bool,
    methods: Vec<String>,
    /// The decrypted directory index, empty when the container has none.
    dir: Vec<u8>,
    /// The directory index had to be decrypted (it did not read as stored).
    dir_decrypted: bool,
    ids: OnceLock<HashMap<ChunkId, u32>>,
    /// The .utoc's size and time written when it was opened: its tables are read again only from that same file.
    stamp: (u64, Option<std::time::SystemTime>),
    /// The same for the .ucas, checked when a chunk is read from it.
    ucas_stamp: Option<(u64, Option<std::time::SystemTime>)>,
}

impl Container {
    pub(crate) fn open(utoc: &Path, key: &[u8; 32]) -> Result<Container, String> {
        // the .ucas is stamped first and the .utoc's stamp and bytes come from one handle, so a file swapped meanwhile fails its check
        let ucas_stamp = file_stamp(&utoc.with_extension("ucas"));
        let err = |e: std::io::Error| format!("{}: {e}", utoc.display());
        let mut f = File::open(utoc).map_err(err)?;
        let m = f.metadata().map_err(err)?;
        let mut buf = Vec::new();
        f.read_to_end(&mut buf).map_err(err)?;
        let mut c = Self::parse(utoc, &buf, key).ok_or_else(|| format!("{} could not be read", utoc.display()))?;
        c.stamp = (m.len(), m.modified().ok());
        c.ucas_stamp = ucas_stamp;
        Ok(c)
    }

    fn parse(utoc: &Path, buf: &[u8], key: &[u8; 32]) -> Option<Container> {
        if buf.len() < 144 || &buf[..16] != MAGIC {
            return None;
        }
        let version = buf[16];
        let g = |o: usize| u32_at(buf, o).map(|v| v as usize);
        let (header, entries, block_count, block_entry) = (g(20)?, g(24)?, g(28)?, g(32)?);
        let (method_count, method_len, block_size, dir_size) = (g(36)?, g(40)?, g(44)? as u64, g(48)?);
        let flags = buf[80];
        let (encrypted, signed, indexed) = (flags & 2 != 0, flags & 4 != 0, flags & 8 != 0);
        let partition_size = if version < 3 { u64::MAX } else { le(&buf[88..96]) };
        if !(1..=8).contains(&version) || header < 144 || block_entry != 12 || block_size == 0 || partition_size == 0 {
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
        let methods = buf.get(p..p.checked_add(method_count.checked_mul(method_len)?)?)?.chunks_exact(method_len.max(1))
            .map(|m| String::from_utf8_lossy(m.split(|&b| b == 0).next().unwrap_or_default()).to_string()).collect();
        p += method_count * method_len;
        if signed {
            let hash = g(p)?;
            p = p.checked_add(4 + hash.checked_mul(2)?)?.checked_add(block_count.checked_mul(20)?)?;
        }
        let dir = if indexed && dir_size > 0 { buf.get(p..p.checked_add(dir_size)?)?.to_vec() } else { Vec::new() };
        let stored = dir.len();
        let dir = plain_dir(dir, encrypted, key);
        let dir_decrypted = encrypted && stored > 0 && buf.get(p..p + stored) != Some(&dir[..]);
        // the tables before the directory are all inside the file
        buf.get(..blocks_at + block_count * 12)?;
        Some(Container {
            utoc: utoc.to_path_buf(), ucas: utoc.with_extension("ucas"), entries, ids_at, offlen_at, blocks_at, block_count,
            block_size, partition_size, encrypted, methods, dir, dir_decrypted, ids: OnceLock::new(), stamp: (buf.len() as u64, None), ucas_stamp: None,
        })
    }

    /// Bytes of the .utoc, None when it changed since it was opened (its offsets would point elsewhere now).
    fn toc_at(&self, at: u64, len: usize) -> Option<Vec<u8>> {
        // one handle for the check and the read, so a file swapped between them is not read
        let mut f = File::open(&self.utoc).ok()?;
        let m = f.metadata().ok()?;
        if (m.len(), m.modified().ok()) != self.stamp {
            return None;
        }
        f.seek(SeekFrom::Start(at)).ok()?;
        let mut out = vec![0u8; len];
        f.read_exact(&mut out).ok()?;
        Some(out)
    }

    pub(crate) fn utoc(&self) -> &Path {
        &self.utoc
    }

    /// The directory index as files() reads it (decrypted when it was), empty when there is none.
    pub(crate) fn directory_index(&self) -> &[u8] {
        &self.dir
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
        walk(&self.dir, &mut |raw, entry| out.push(ContainerFile { raw, entry }))?;
        Some(out)
    }

    /// The chunk id at a table entry.
    pub(crate) fn chunk_id(&self, entry: u32) -> Option<ChunkId> {
        if entry as usize >= self.entries {
            return None;
        }
        let at = self.ids_at + entry as usize * 12;
        self.toc_at(at as u64, 12)?.try_into().ok()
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

    /// The number of table entries when no two share a chunk id, None otherwise or when the table could not be read.
    pub(crate) fn unique_entries(&self) -> Option<usize> {
        (self.ids()?.len() == self.entries).then_some(self.entries)
    }

    /// The table entry of a chunk id.
    pub(crate) fn entry_of(&self, id: &ChunkId) -> Option<u32> {
        self.ids()?.get(id).copied()
    }

    /// The bytes of the chunk at a table entry, decrypted and decompressed.
    pub(crate) fn read_entry(&self, entry: u32, key: &[u8; 32]) -> Option<Vec<u8>> {
        if entry as usize >= self.entries {
            return None;
        }
        let r = self.toc_at((self.offlen_at + entry as usize * 10) as u64, 10)?;
        self.read(be(&r[..5]), be(&r[5..]), key)
    }

    pub(crate) fn read_chunk(&self, id: &ChunkId, key: &[u8; 32]) -> Option<Vec<u8>> {
        self.read_entry(self.entry_of(id)?, key)
    }

    #[allow(clippy::cast_possible_truncation)] // the app ships 64-bit only, and block and chunk sizes are capped first
    fn read(&self, offset: u64, len: u64, key: &[u8; 32]) -> Option<Vec<u8>> {
        if len == 0 {
            return None;
        }
        let (first, last) = (offset / self.block_size, (offset + len - 1) / self.block_size);
        // a damaged table entry, before anything is allocated for it
        if last as usize >= self.block_count || len > 512 << 20 || self.block_size > 64 << 20 {
            return None;
        }
        let table = self.toc_at((self.blocks_at as u64) + first * 12, ((last - first + 1) * 12) as usize)?;
        // grown block by block, each checked against its file first
        let mut out = Vec::new();
        let mut files: HashMap<u64, (File, u64, u64)> = HashMap::new();
        for e in table.as_chunks::<12>().0 {
            let (at, size, raw, method) = (le(&e[..5]), le(&e[5..8]) as usize, le(&e[8..11]) as usize, e[11]);
            // every block but the last is a whole block, so the chunk's offset inside them holds
            let last_block = out.len() as u64 + self.block_size >= (last - first + 1) * self.block_size;
            if raw as u64 > self.block_size || (!last_block && raw as u64 != self.block_size) {
                return None;
            }
            let part = if self.partition_size == u64::MAX { 0 } else { at / self.partition_size };
            let local = if part == 0 { at } else { at % self.partition_size };
            let (file, file_len, file_left) = match files.entry(part) {
                std::collections::hash_map::Entry::Occupied(f) => f.into_mut(),
                std::collections::hash_map::Entry::Vacant(v) => {
                    let path = if part == 0 { self.ucas.clone() } else {
                        self.ucas.with_file_name(format!("{}_s{part}.ucas", self.ucas.file_stem()?.to_string_lossy()))
                    };
                    let f = File::open(path).ok()?;
                    let m = f.metadata().ok()?;
                    // the .ucas the tables were opened with, not one written since
                    if part == 0 && self.ucas_stamp.is_some_and(|was| was != (m.len(), m.modified().ok())) {
                        return None;
                    }
                    v.insert((f, m.len(), m.len()))
                }
            };
            let stored = if self.encrypted { (size + 15) & !15 } else { size };
            // each block inside its file, and all of them together no more than the file holds
            if local.checked_add(stored as u64)? > *file_len {
                return None;
            }
            *file_left = file_left.checked_sub(stored as u64)?;
            let mut data = vec![0u8; stored];
            file.seek(SeekFrom::Start(local)).ok()?;
            file.read_exact(&mut data).ok()?;
            if self.encrypted {
                decrypt(key, &mut data);
            }
            data.truncate(size);
            if method == 0 {
                out.extend_from_slice(data.get(..raw)?);
            } else if self.methods.get(method as usize - 1)?.eq_ignore_ascii_case("oodle") {
                let start = out.len();
                out.resize(start + raw, 0);
                if oodle(&data, &mut out[start..])? != raw {
                    return None;
                }
            } else {
                return None;
            }
        }
        let skip = (offset - first * self.block_size) as usize;
        if out.len() < skip + len as usize {
            return None;
        }
        out.truncate(skip + len as usize);
        out.drain(..skip);
        Some(out)
    }
}

/// Some tools mark a container encrypted but leave its index plain, so a plain index that reads is kept, as UAssetTool does.
fn plain_dir(mut dir: Vec<u8>, encrypted: bool, key: &[u8; 32]) -> Vec<u8> {
    if encrypted && !dir.is_empty() && walk(&dir, &mut |_, _| {}).is_none() {
        let whole = dir.len() / 16 * 16;
        decrypt(key, &mut dir[..whole]);
    }
    dir
}

fn file_stamp(path: &Path) -> Option<(u64, Option<std::time::SystemTime>)> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.len(), m.modified().ok()))
}

fn fstring(b: &[u8], o: &mut usize) -> Option<String> {
    let n = i32::from_le_bytes(b.get(*o..*o + 4)?.try_into().ok()?);
    *o += 4;
    if n == 0 {
        return Some(String::new());
    }
    if n > 0 {
        let n = n as usize;
        let s = String::from_utf8_lossy(b.get(*o..*o + n - 1)?).to_string();
        *o += n;
        Some(s)
    } else {
        let n = n.unsigned_abs() as usize;
        let w: Vec<u16> = b.get(*o..*o + (n - 1) * 2)?.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        *o += n * 2;
        Some(String::from_utf16_lossy(&w))
    }
}

/// Walks a directory index, giving each file's raw path (see ContainerFile) and table entry.
fn walk(b: &[u8], each: &mut dyn FnMut(String, u32)) -> Option<()> {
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
    // (directory, its parent's path ending in a slash); a directory is marked when it is queued, so each is queued once
    let mut stack: Vec<(usize, Rc<str>)> = vec![(0, root.into())];
    let mut seen = vec![false; dirs.len()];
    seen[0] = true;
    let mut file_steps = 0usize;
    while let Some((d, path)) = stack.pop() {
        let [name, child, _, file] = dirs[d];
        let here: Rc<str> = if name == NONE || d == 0 { path } else {
            let here = format!("{path}{}/", strings.get(name as usize)?);
            spend(here.len())?;
            here.into()
        };
        let mut f = file;
        while f != NONE {
            let [fname, next, entry] = *files.get(f as usize)?;
            let full = format!("{here}{}", strings.get(fname as usize)?);
            spend(full.len())?;
            each(full, entry);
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
            stack.push((c as usize, here.clone()));
            c = dirs[c as usize][2];
        }
    }
    Some(())
}

/// Lowercase, Content as /game or /<plugin>, no extension. Also takes /Game paths and object paths (/Game/A/B.B).
pub(crate) fn lookup_key(path: &str) -> String {
    let lower = path.replace('\\', "/").to_lowercase();
    let mut parts: Vec<&str> = Vec::new();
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
    // an object path: the part after the last dot of the file name
    if let Some(slash) = out.rfind('/') {
        if let Some(dot) = out.get(slash..).and_then(|s| s.find('.')) {
            out.truncate(slash + dot);
        }
    }
    out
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
}

impl Index {
    /// The containers in the order given (later wins). A container that cannot be read is an error.
    #[allow(clippy::case_sensitive_file_extension_comparisons)] // the name is lowercased first
    pub(crate) fn open<P: AsRef<Path>>(utocs: impl IntoIterator<Item = P>, key: &[u8; 32]) -> Result<Index, String> {
        let mut index = Index { containers: Vec::new(), packages: HashMap::new() };
        for utoc in utocs {
            let utoc = utoc.as_ref();
            let c = Container::open(utoc, key)?;
            let at = u32::try_from(index.containers.len()).map_err(|_| "too many containers".to_string())?;
            let packages = &mut index.packages;
            if !c.dir.is_empty() {
                walk(&c.dir, &mut |raw, entry| {
                    let lower = raw.to_ascii_lowercase();
                    if lower.ends_with(".uasset") || lower.ends_with(".umap") {
                        packages.insert(hashed(&lookup_key(&raw)), (at, entry));
                    }
                }).ok_or_else(|| format!("{} has a damaged file list", utoc.display()))?;
            }
            index.containers.push(c);
        }
        Ok(index)
    }

    /// The game's containers (game_containers), indexed on first use and kept until a container changes.
    pub(crate) fn game(paks: &Path, key: &[u8; 32]) -> Result<Arc<Index>, String> {
        type Stamp = Vec<(PathBuf, u64, std::time::SystemTime)>;
        static GAME: Mutex<Option<(PathBuf, Stamp, Arc<Index>)>> = Mutex::new(None);
        let now: Stamp = game_containers(paks).into_iter().filter_map(|p| {
            let m = std::fs::metadata(&p).ok()?;
            Some((p, m.len(), m.modified().ok()?))
        }).collect();
        if now.is_empty() {
            return Err(format!("No game containers in {}", paks.display()));
        }
        let mut slot = GAME.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((dir, was, index)) = slot.as_ref() {
            if dir == paks && *was == now {
                return Ok(index.clone());
            }
        }
        let index = Arc::new(Index::open(now.iter().map(|(p, ..)| p), key)?);
        *slot = Some((paks.to_path_buf(), now, index.clone()));
        Ok(index)
    }

    pub(crate) fn containers(&self) -> &[Container] {
        &self.containers
    }

    /// Whether a package is in these containers (a /Game path, an object path, or a raw path).
    pub(crate) fn has(&self, path: &str) -> bool {
        self.packages.contains_key(&hashed(&lookup_key(path)))
    }

    /// The package's bytes (its package chunk), None when it is not there.
    pub(crate) fn package(&self, path: &str, key: &[u8; 32]) -> Option<Vec<u8>> {
        let &(at, entry) = self.packages.get(&hashed(&lookup_key(path)))?;
        self.containers.get(at as usize)?.read_entry(entry, key)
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
        package_imports(&self.package(path, key)?)
    }
}

/// A UE 5.3 zen package summary: five fields, then seven offsets, the last ImportedPackageNamesOffset.
const SUMMARY: usize = 52;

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
        let after = data + size;
        if u32_at(pkg, after)? as usize != w || u32_at(pkg, after + 4)? as usize != h || u32_at(pkg, after + 8)? != 1 {
            return None;
        }
        let src = &pkg[data..after];
        let mut px = vec![0u32; w * h];
        let ok = match name {
            "PF_BC7" => texture2ddecoder::decode_bc7(src, w, h, &mut px).is_ok(),
            "PF_DXT5" => texture2ddecoder::decode_bc3(src, w, h, &mut px).is_ok(),
            "PF_DXT1" => texture2ddecoder::decode_bc1(src, w, h, &mut px).is_ok(),
            _ => { px.iter_mut().zip(src.as_chunks::<4>().0).for_each(|(p, c)| *p = u32::from_le_bytes(*c)); true }
        };
        if !ok {
            return None;
        }
        // texture2ddecoder writes each pixel as a little-endian BGRA u32
        let rgba = px.iter().flat_map(|p| { let [b, g, r, a] = p.to_le_bytes(); [r, g, b, a] }).collect();
        return Some((w, h, rgba));
    }
    None
}

/// texture() as a PNG.
pub(crate) fn texture_png(pkg: &[u8]) -> Option<Vec<u8>> {
    let (w, h, rgba) = texture(pkg)?;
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

/// Where UAssetTool keeps its Oodle: beside this app, its per-user folder, and its own unpacked copy.
fn oodle_files() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join(OODLE_DLL))).into_iter().collect();
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        out.push(Path::new(&local).join("UAssetTool").join(OODLE_DLL));
    }
    let unpacked = std::env::temp_dir().join(".net").join("UAssetTool");
    out.extend(std::fs::read_dir(unpacked).into_iter().flatten().flatten().map(|e| e.path().join(OODLE_DLL)));
    out
}

fn known_oodle(path: &Path) -> bool {
    use sha2::{Digest, Sha256};
    let Ok(bytes) = std::fs::read(path) else { return false };
    let hash: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
    OODLE_SHA256.contains(&hash.as_str())
}

#[cfg(windows)]
fn load_oodle() -> Option<Decompress> {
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
    // SAFETY: GetProcAddress on a module whose file has a pinned hash, cast to the signature UAssetTool calls it by
    let export = |lib: *mut c_void| unsafe {
        let f = GetProcAddress(lib, c"OodleLZ_Decompress".as_ptr().cast());
        (!f.is_null()).then(|| std::mem::transmute::<*mut c_void, Decompress>(f))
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
fn load_oodle() -> Option<Decompress> {
    None
}

fn oodle(input: &[u8], output: &mut [u8]) -> Option<usize> {
    // only a found library is kept: UAssetTool unpacks its copy on first run, and the next read finds it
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
mod tests {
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
        walk(&b, &mut |raw, e| out.push((raw, e))).unwrap();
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
    struct Made {
        utoc: Vec<u8>,
        ucas: Vec<u8>,
    }

    const DATA_AT: usize = 144 + 12 + 10;
    type Damage = Box<dyn Fn(&mut Made)>;

    fn made(data: &[u8], bs: usize) -> Made {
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
        h[80] = 8;
        h[88..96].copy_from_slice(&u64::MAX.to_le_bytes());
        h.extend([1u8; 12]);
        h.extend(&0u64.to_be_bytes()[3..]);
        h.extend(&(data.len() as u64).to_be_bytes()[3..]);
        for i in 0..blocks {
            let n = bs.min(data.len() - i * bs) as u64;
            h.extend(&((i * bs) as u64).to_le_bytes()[..5]);
            h.extend(&n.to_le_bytes()[..3]);
            h.extend(&n.to_le_bytes()[..3]);
            h.push(0);
        }
        h.extend(dir);
        Made { utoc: h, ucas: data.to_vec() }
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
    fn real_game_lists_every_container() {
        let Some(index) = game() else { return };
        let start = std::time::Instant::now();
        let mut total = 0;
        for c in index.containers() {
            let files = c.files().expect("a readable file list");
            total += files.len();
            eprintln!("{}: {} files", c.utoc().file_name().unwrap().to_string_lossy(), files.len());
        }
        eprintln!("{} containers, {total} files, listed in {:?}", index.containers().len(), start.elapsed());
        assert!(index.containers().len() >= 25);
        assert!(total > 100_000);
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
